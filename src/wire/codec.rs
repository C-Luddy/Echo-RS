// Contains code modified from nevr-server-rs (Apache-2.0). See NOTICE.

//! The message codec inside a transport frame.
//!
//! A frame body is either *raw* (until compression is switched on) or
//! *encoded*.
//!
//! Raw: per message `[type u64][mailbox key u64, mailbox channel only]
//! [len u64][data]`, each record padded to 8 bytes.
//!
//! Encoded: one bit stream (LSB first in little-endian 64-bit words). A frame
//! header gives the message count and the min/max of each record field, so a
//! record field takes only the bits its range needs. Each record names a
//! message id (the sender's handle for a `(type, mailbox key)` pair, sent in
//! full only the first time), a frame number, the size, the payload's bit
//! length and four mode bits. The payload is a list of 32-bit words, each
//! written as the bit positions that differ from the previous payload of the
//! same id (or from zero), optionally skipping unchanged runs (`partial`) or
//! as an offset from a minimum (`smode`).
//!
//! As native, we send only what changed in a message since the last one of the
//! same type and key. The peer names the ids it could not decode (a frame was
//! lost), and those go whole again.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, Ordering};

/// The mailbox key of reliable-channel messages.
pub const RELIABLE_KEY: u64 = u64::MAX;

/// Most messages in one frame.
const MAX_MESSAGES: usize = 256;
/// Largest single message payload we accept.
const MAX_MESSAGE_BYTES: usize = 65_536;
/// Message ids remembered per decoder (twice this across both generations).
const ID_CAP: usize = 4_096;
/// Bytes of previous payloads remembered per decoder (per generation).
const BASE_BYTES_CAP: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedMessage {
    pub size_bytes: u32,
    pub type_: u64,
    pub mailbox: u64,
    pub data: Vec<u8>,
}

const fn width(n: u64) -> usize {
    (64 - n.leading_zeros()) as usize
}

// ─── Bits ───────────────────────────────────────────────────────────────────

#[derive(Default)]
struct BitWriter {
    words: Vec<u64>,
    len: usize,
}

impl BitWriter {
    fn bits(&mut self, v: u64, n: usize) {
        if n == 0 {
            return;
        }
        let v = if n < 64 { v & ((1 << n) - 1) } else { v };
        let (w, b) = (self.len / 64, self.len % 64);
        while self.words.len() <= (self.len + n) / 64 {
            self.words.push(0);
        }
        self.words[w] |= v << b;
        if b + n > 64 {
            self.words[w + 1] |= v >> (64 - b);
        }
        self.len += n;
    }

    fn bit(&mut self, v: bool) {
        self.bits(u64::from(v), 1);
    }

    /// `v` in `[base, limit]`: no bits for an empty range, the plain offset
    /// for a range of up to 5 bits, else a width prefix and the offset.
    fn ranged(&mut self, v: u64, base: u64, limit: u64) {
        let delta = v.wrapping_sub(base);
        let mut n = width(limit.wrapping_sub(base));
        if n > 5 {
            let dw = width(delta);
            self.bits(dw as u64, width(n as u64));
            n = dw;
        }
        self.bits(delta, n);
    }

    fn ranged_i32(&mut self, v: i32, base: i32, limit: i32) {
        let range = (i64::from(limit) - i64::from(base)) as u32;
        let delta = (i64::from(v) - i64::from(base)) as u32;
        let mut n = width(u64::from(range));
        if n > 5 {
            let dw = width(u64::from(delta));
            self.bits(dw as u64, width(n as u64));
            n = dw;
        }
        self.bits(u64::from(delta), n);
    }

    fn append(&mut self, other: &BitWriter) {
        let mut left = other.len;
        for &w in &other.words {
            if left == 0 {
                break;
            }
            let n = left.min(64);
            self.bits(w, n);
            left -= n;
        }
    }

    fn into_bytes(self) -> Vec<u8> {
        let mut out: Vec<u8> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        out.truncate(self.len.div_ceil(8));
        out
    }
}

struct BitReader<'a> {
    words: &'a [u64],
    pos: usize,
    end: usize,
}

impl BitReader<'_> {
    /// Up to `n` bits; past the end reads as zeros (and stops there).
    fn bits(&mut self, n: usize) -> u64 {
        let n = n.min(self.end.saturating_sub(self.pos));
        if n == 0 {
            return 0;
        }
        let (w, b) = (self.pos / 64, self.pos % 64);
        let mut v = self.words[w] >> b;
        if b > 0 && b + n > 64 && w + 1 < self.words.len() {
            v |= self.words[w + 1] << (64 - b);
        }
        if n < 64 {
            v &= (1 << n) - 1;
        }
        self.pos += n;
        v
    }

    fn bit(&mut self) -> bool {
        self.bits(1) != 0
    }

    fn ranged(&mut self, base: u64, limit: u64) -> u64 {
        let mut n = width(limit.wrapping_sub(base));
        if n > 5 {
            n = self.bits(width(n as u64)) as usize;
        }
        base.wrapping_add(self.bits(n))
    }

    fn ranged_i32(&mut self, base: i32, limit: i32) -> i32 {
        let mut n = width(u64::from((i64::from(limit) - i64::from(base)) as u32));
        if n > 5 {
            n = self.bits(width(n as u64)) as usize;
        }
        base.wrapping_add(self.bits(n) as u32 as i32)
    }

    fn skip(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.end);
    }
}

// ─── Frame and record headers ───────────────────────────────────────────────

/// Field ranges of one encoded frame.
#[derive(Default)]
struct Ranges {
    count: u32,
    id: (u64, u64),
    frame: (u32, u32),
    size: (u32, u32),
    bits: (u32, u32),
    sub_min: (i32, i32),
    sub_off: (u32, u32),
    mailbox: bool,
}

/// Upper limits the header's max fields are measured against.
const FRAME_LIMIT: u64 = 0x3f;
const SIZE_LIMIT: u64 = 0xf_ffff;
const BITS_LIMIT: u64 = 0x7f_fff8;

impl Ranges {
    fn sub_off_limit(&self) -> u64 {
        (i64::from(i32::MAX) - i64::from(self.sub_min.0)) as u64
    }

    fn write(&self, w: &mut BitWriter) {
        let count = u64::from(self.count).saturating_sub(1);
        w.bits(width(count) as u64, 4);
        w.bits(count, width(count));
        w.bits(width(self.id.0) as u64, 7);
        w.bits(self.id.0, width(self.id.0));
        w.ranged(self.id.1, self.id.0, u64::MAX);
        let f = u64::from(self.frame.0);
        w.bits(width(f) as u64, 3);
        w.bits(f, width(f));
        w.ranged(u64::from(self.frame.1), f, FRAME_LIMIT);
        let s = u64::from(self.size.0);
        w.bits(width(s) as u64, 5);
        w.bits(s, width(s));
        w.ranged(u64::from(self.size.1), s, SIZE_LIMIT);
        let b = u64::from(self.bits.0);
        w.bits(width(b) as u64, 5);
        w.bits(b, width(b));
        w.ranged(u64::from(self.bits.1), b, BITS_LIMIT);
        let sm = u64::from((self.sub_min.0 as u32) ^ 0x8000_0000);
        w.bits(width(sm) as u64, 6);
        w.bits(sm, width(sm));
        w.ranged_i32(self.sub_min.1, self.sub_min.0, i32::MAX);
        let limit = self.sub_off_limit();
        if limit != 0 {
            let mut n = width(limit);
            if n > 5 {
                let vw = width(u64::from(self.sub_off.0));
                w.bits(vw as u64, width(n as u64));
                n = vw;
            }
            w.bits(u64::from(self.sub_off.0), n);
        }
        w.ranged(u64::from(self.sub_off.1), u64::from(self.sub_off.0), limit);
    }

    fn read(r: &mut BitReader<'_>, mailbox: bool) -> Self {
        let n = r.bits(4) as usize;
        let count = r.bits(n) as u32 + 1;
        let n = r.bits(7) as usize;
        let id_min = r.bits(n);
        let id_max = r.ranged(id_min, u64::MAX);
        let n = r.bits(3) as usize;
        let frame_min = r.bits(n);
        let frame_max = r.ranged(frame_min, FRAME_LIMIT);
        let n = r.bits(5) as usize;
        let size_min = r.bits(n);
        let size_max = r.ranged(size_min, SIZE_LIMIT);
        let n = r.bits(5) as usize;
        let bits_min = r.bits(n);
        let bits_max = r.ranged(bits_min, BITS_LIMIT);
        let n = r.bits(6) as usize;
        let sub_min_lo = ((r.bits(n) as u32) ^ 0x8000_0000) as i32;
        let sub_min_hi = r.ranged_i32(sub_min_lo, i32::MAX);
        let mut h = Self {
            count,
            id: (id_min, id_max),
            frame: (frame_min as u32, frame_max as u32),
            size: (size_min as u32, size_max as u32),
            bits: (bits_min as u32, bits_max as u32),
            sub_min: (sub_min_lo, sub_min_hi),
            sub_off: (0, 0),
            mailbox,
        };
        let limit = h.sub_off_limit();
        let off_lo = if limit == 0 {
            0
        } else {
            let mut n = width(limit);
            if n > 5 {
                n = r.bits(width(n as u64)) as usize;
            }
            r.bits(n) as u32
        };
        h.sub_off = (off_lo, r.ranged(u64::from(off_lo), limit) as u32);
        h
    }
}

/// One message record of an encoded frame.
struct Record {
    id: u64,
    /// Type and key are sent (first use of this id).
    fresh: bool,
    type_: u64,
    key: u64,
    frame: u32,
    size: u32,
    bits: u32,
    /// Payload is relative to this id's previous payload.
    relative: bool,
    /// Each word is preceded by a changed bit; unchanged words come in runs.
    partial: bool,
    smode: bool,
    xmode: bool,
    sub_min: i32,
    sub_off: u32,
}

impl Record {
    fn write(&self, w: &mut BitWriter, h: &Ranges) {
        w.ranged(self.id, h.id.0, h.id.1);
        w.bit(self.fresh);
        if self.fresh {
            w.bits(width(self.type_) as u64, 7);
            w.bits(self.type_, width(self.type_));
            if h.mailbox {
                w.bits(width(self.key) as u64, 7);
                w.bits(self.key, width(self.key));
            }
        }
        w.ranged(u64::from(self.frame), u64::from(h.frame.0), u64::from(h.frame.1));
        w.ranged(u64::from(self.size), u64::from(h.size.0), u64::from(h.size.1));
        w.ranged(u64::from(self.bits), u64::from(h.bits.0), u64::from(h.bits.1));
        w.bit(self.relative);
        w.bit(self.partial);
        w.bit(self.smode);
        w.bit(self.xmode);
        if self.smode {
            w.ranged_i32(self.sub_min, h.sub_min.0, h.sub_min.1);
            w.ranged(u64::from(self.sub_off), u64::from(h.sub_off.0), u64::from(h.sub_off.1));
        }
    }

    fn read(r: &mut BitReader<'_>, h: &Ranges) -> Self {
        let id = r.ranged(h.id.0, h.id.1);
        let fresh = r.bit();
        let (type_, key) = if fresh {
            let n = r.bits(7) as usize;
            let t = r.bits(n);
            let k = if h.mailbox {
                let n = r.bits(7) as usize;
                r.bits(n)
            } else {
                RELIABLE_KEY
            };
            (t, k)
        } else {
            (0, RELIABLE_KEY)
        };
        let frame = r.ranged(u64::from(h.frame.0), u64::from(h.frame.1)) as u32;
        let size = r.ranged(u64::from(h.size.0), u64::from(h.size.1)) as u32;
        let bits = r.ranged(u64::from(h.bits.0), u64::from(h.bits.1)) as u32;
        let relative = r.bit();
        let partial = r.bit();
        let smode = r.bit();
        let xmode = r.bit();
        let (sub_min, sub_off) = if smode {
            (r.ranged_i32(h.sub_min.0, h.sub_min.1), r.ranged(u64::from(h.sub_off.0), u64::from(h.sub_off.1)) as u32)
        } else {
            (0, 0)
        };
        Self { id, fresh, type_, key, frame, size, bits, relative, partial, smode, xmode, sub_min, sub_off }
    }
}

/// Width of the next step's bit-position delta once `pos` bits are passed.
fn step_width(pos: u32) -> usize {
    if pos >= 31 { 0 } else { width(u64::from(31 - pos)) }
}

/// One payload word as the positions of its set bits (it is XORed onto the
/// previous word, here zero): each a delta from the last, then a more-follows
/// bit. Zero is written as bit 31 twice (which cancels).
fn write_word(w: &mut BitWriter, mut v: u32) {
    if v == 0 {
        w.bits(31, 5);
        w.bit(true);
        w.bit(false);
        return;
    }
    let mut pos = 0u32;
    let mut n = 5;
    let mut any = false;
    while v != 0 {
        let at = v.trailing_zeros();
        w.bits(u64::from(at - pos), n);
        if at == 31 && any {
            break;
        }
        v ^= 1 << at;
        w.bit(v != 0);
        if at == 31 {
            pos = 31;
        } else {
            pos = at + 1;
            any = true;
        }
        n = step_width(pos);
    }
}

fn read_word(r: &mut BitReader<'_>, prev: u32) -> u32 {
    let mut cur = prev;
    let mut pos = 0u32;
    let mut n = 5;
    let mut any = false;
    for _ in 0..=32 {
        let at = pos + r.bits(n) as u32;
        if at > 31 {
            break;
        }
        cur ^= 1 << at;
        if at == 31 {
            if any {
                break;
            }
            pos = 31;
            n = 0;
        } else {
            any = true;
            pos = at + 1;
            n = step_width(pos);
        }
        if !r.bit() {
            break;
        }
    }
    cur
}

// ─── Two-generation map ─────────────────────────────────────────────────────

/// A map bounded in entries and bytes: when the hot generation fills, the
/// cold one is dropped and the hot one becomes cold. A hit in the cold
/// generation moves back to the hot one.
struct TwoGen<K, V> {
    hot: HashMap<K, V>,
    cold: HashMap<K, V>,
    hot_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    weigh: fn(&V) -> usize,
}

impl<K: Eq + Hash, V> TwoGen<K, V> {
    fn new(max_entries: usize, max_bytes: usize, weigh: fn(&V) -> usize) -> Self {
        Self { hot: HashMap::new(), cold: HashMap::new(), hot_bytes: 0, max_entries, max_bytes, weigh }
    }

    fn get(&mut self, k: &K) -> Option<&V> {
        if !self.hot.contains_key(k) {
            let (k, v) = self.cold.remove_entry(k)?;
            self.insert(k, v);
        }
        self.hot.get(k)
    }

    fn insert(&mut self, k: K, v: V) {
        self.cold.remove(&k);
        if let Some(old) = self.hot.remove(&k) {
            self.hot_bytes -= (self.weigh)(&old);
        }
        let cost = (self.weigh)(&v);
        if self.hot.len() + 1 > self.max_entries || self.hot_bytes + cost > self.max_bytes {
            self.cold = std::mem::take(&mut self.hot);
            self.hot_bytes = 0;
        }
        self.hot_bytes += cost;
        self.hot.insert(k, v);
    }

    fn take(&mut self, k: &K) -> Option<V> {
        if let Some(v) = self.hot.remove(k) {
            self.hot_bytes -= (self.weigh)(&v);
            return Some(v);
        }
        self.cold.remove(k)
    }
}

// ─── Encoder ────────────────────────────────────────────────────────────────

/// Every message whole, as before 0.8.8 (`--whole-updates`).
static WHOLE_UPDATES: AtomicBool = AtomicBool::new(false);

pub fn set_whole_updates(on: bool) {
    WHOLE_UPDATES.store(on, Ordering::Relaxed);
}

/// Message ids both ends remember; the one announced first goes first
/// (native, 0x00f8c230).
const MAX_IDS: usize = 0x3ff;
/// After this frame a message takes a new id (native, 0x00f750d0).
const LAST_FRAME: u32 = 62;

/// What the encoder remembers of an id.
struct Sent {
    type_: u64,
    key: u64,
    /// The next frame number, and the payload of the last one: `None` when
    /// the next goes whole.
    frame: u32,
    last: Option<Vec<u32>>,
}

pub struct MessageEncoder {
    encoded: bool,
    encode_next: bool,
    mailbox: bool,
    next_id: u64,
    ids: HashMap<u64, Sent>,
    /// Type + key -> id: the game tells two pairs apart by their sum alone.
    sums: HashMap<u64, u64>,
    /// Announced ids in FIFO order, including ones already forgotten on this
    /// side. The client's decoder (`0x00f8c230`) holds the last `MAX_IDS`
    /// announced ids without learning when the sender expired an older one, so
    /// eviction must track `order.len()`, not `ids.len()`.
    order: VecDeque<u64>,
    /// Raw frames: `(type, key, data)`.
    raw: Vec<(u64, u64, Vec<u8>)>,
    staged: Vec<(Record, BitWriter)>,
    /// About how many bits the frame has so far.
    staged_bits: usize,
}

impl MessageEncoder {
    /// A reliable-channel (`false`) or mailbox-channel (`true`) encoder.
    pub fn new(mailbox: bool) -> Self {
        Self {
            encoded: false,
            encode_next: false,
            mailbox,
            next_id: 0,
            ids: HashMap::new(),
            sums: HashMap::new(),
            order: VecDeque::new(),
            raw: Vec::new(),
            staged: Vec::new(),
            staged_bits: 0,
        }
    }

    /// Encode from the next frame on (the frame announcing it goes raw).
    pub fn enable_ece(&mut self) {
        self.encode_next = true;
    }

    pub fn begin_frame(&mut self) {
        if std::mem::take(&mut self.encode_next) {
            self.encoded = true;
        }
        self.raw.clear();
        self.staged.clear();
        self.staged_bits = 0;
    }

    /// The peer could not use a message with this id
    /// (`SBroadcasterMsgEncodingFailEvent`): the next goes whole, under a new id.
    pub fn forget(&mut self, id: u64) {
        if let Some(s) = self.ids.remove(&id) {
            self.sums.remove(&s.type_.wrapping_add(s.key));
        }
    }

    /// Everything goes whole again, under new ids. Returns the first of them.
    pub fn reset(&mut self) -> u64 {
        self.ids.clear();
        self.sums.clear();
        self.order.clear();
        self.next_id
    }

    /// The id this message goes under, and whether it is a new one.
    fn id_for(&mut self, type_: u64, key: u64) -> (u64, bool) {
        let sum = type_.wrapping_add(key);
        if let Some(&id) = self.sums.get(&sum) {
            if !WHOLE_UPDATES.load(Ordering::Relaxed) && self.ids.get(&id).is_some_and(|s| s.type_ == type_ && s.key == key && s.frame <= LAST_FRAME) {
                return (id, false);
            }
            self.forget(id);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.ids.insert(id, Sent { type_, key, frame: 0, last: None });
        self.sums.insert(sum, id);
        self.order.push_back(id);
        while self.order.len() > MAX_IDS {
            let Some(old) = self.order.pop_front() else { break };
            self.forget(old);
        }
        (id, true)
    }

    /// Stage one message; `false` once the frame holds 256.
    pub fn encode(&mut self, type_: u64, key: u64, data: &[u8]) -> bool {
        self.encode_inner(type_, key, data, false)
    }

    /// Stage one message encoded against zero (`relative = false`) while still
    /// reusing its id. If an earlier frame on this id was lost, this record
    /// still decodes immediately instead of stalling a full round trip for
    /// `ENCODING_FAIL`.
    pub fn encode_self_contained(&mut self, type_: u64, key: u64, data: &[u8]) -> bool {
        self.encode_inner(type_, key, data, true)
    }

    fn encode_inner(&mut self, type_: u64, key: u64, data: &[u8], self_contained: bool) -> bool {
        if self.raw.len() + self.staged.len() >= MAX_MESSAGES {
            return false;
        }
        let key = if self.mailbox { key } else { RELIABLE_KEY };
        if !self.encoded {
            self.staged_bits += (data.len() + 32) * 8;
            self.raw.push((type_, key, data.to_vec()));
            return true;
        }
        let (id, fresh) = self.id_for(type_, key);
        let words: Vec<u32> = data
            .chunks(4)
            .map(|c| {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                u32::from_le_bytes(w)
            })
            .collect();
        let sent = self.ids.get_mut(&id).expect("just looked up");
        let (frame, prev) = (sent.frame, if self_contained { Vec::new() } else { sent.last.take().unwrap_or_default() });
        let form = Form::cheapest(&words, &prev);
        let mut payload = BitWriter::default();
        form.write(&mut payload, &words, &prev);
        let (sub_min, sub_off) = form.sub.unwrap_or((0, 0));
        let rec = Record {
            id,
            fresh,
            type_,
            key,
            frame,
            size: data.len() as u32,
            bits: payload.len as u32,
            relative: !prev.is_empty(),
            partial: form.runs,
            smode: form.sub.is_some(),
            xmode: form.flips,
            sub_min,
            sub_off,
        };
        sent.frame += 1;
        // Native: after a message of zeros the next one stands alone.
        sent.last = words.iter().any(|&w| w != 0).then_some(words);
        self.staged_bits += payload.len + if fresh { 26 * 8 } else { 10 * 8 };
        self.staged.push((rec, payload));
        true
    }

    pub fn end_frame(&mut self) -> Vec<u8> {
        if !self.encoded {
            let mut out = Vec::new();
            for (type_, key, data) in self.raw.drain(..) {
                out.extend_from_slice(&type_.to_le_bytes());
                if key != RELIABLE_KEY {
                    out.extend_from_slice(&key.to_le_bytes());
                }
                out.extend_from_slice(&(data.len() as u64).to_le_bytes());
                out.extend_from_slice(&data);
                out.resize(out.len().div_ceil(8) * 8, 0);
            }
            return out;
        }
        let staged = std::mem::take(&mut self.staged);
        if staged.is_empty() {
            return Vec::new();
        }
        fn range<T: Ord + Copy + Default>(v: impl Iterator<Item = T> + Clone) -> (T, T) {
            (v.clone().min().unwrap_or_default(), v.max().unwrap_or_default())
        }
        let recs = staged.iter().map(|(r, _)| r);
        let h = Ranges {
            count: staged.len() as u32,
            id: range(recs.clone().map(|r| r.id)),
            frame: range(recs.clone().map(|r| r.frame)),
            size: range(recs.clone().map(|r| r.size)),
            bits: range(recs.clone().map(|r| r.bits)),
            sub_min: range(recs.clone().filter(|r| r.smode).map(|r| r.sub_min)),
            sub_off: range(recs.filter(|r| r.smode).map(|r| r.sub_off)),
            mailbox: self.mailbox,
        };
        let mut w = BitWriter::default();
        h.write(&mut w);
        for (rec, payload) in &staged {
            rec.write(&mut w, &h);
            w.append(payload);
        }
        w.into_bytes()
    }
}

/// How a payload's words are written against the ones before (native's six
/// forms, `EchoDecomp` `transport/blocks.rs`).
struct Form {
    /// Unchanged words are counted, not written.
    runs: bool,
    /// Changed bits are named (with `sub`: a bit per word says which).
    flips: bool,
    /// The difference is written, as an offset (up to the second) from the first.
    sub: Option<(i32, u32)>,
}

/// Differences written as an offset in a range that grows with them.
#[derive(Clone, Copy)]
struct Span {
    low: i32,
    high: i32,
    count: usize,
}

impl Span {
    const EMPTY: Self = Self { low: i32::MAX, high: i32::MIN, count: 0 };

    fn with(self, d: i32) -> Self {
        Self { low: self.low.min(d), high: self.high.max(d), count: self.count + 1 }
    }

    /// Bits of one offset, its length prefix included.
    fn width(self) -> usize {
        let n = width(u64::from(self.high.wrapping_sub(self.low) as u32));
        if n > 5 { n + width(n as u64) } else { n }
    }

    fn cost(self) -> usize {
        if self.count == 0 { 0 } else { self.count * self.width() }
    }

    fn sub(self) -> Option<(i32, u32)> {
        (self.count > 0).then(|| (self.low, self.high.wrapping_sub(self.low) as u32))
    }
}

/// Bits [`write_word`] takes for these changed bits.
fn word_cost(mut v: u32) -> usize {
    if v == 0 {
        return 7;
    }
    let (mut cost, mut n, mut any) = (0, 5, false);
    while v != 0 {
        let at = v.trailing_zeros();
        v &= v - 1;
        cost += n;
        if at == 31 && any {
            break;
        }
        cost += 1;
        any = true;
        n = step_width(at + 1);
    }
    cost
}

impl Form {
    fn mixed_as_sub((low, off): (i32, u32), prev: u32, cur: u32) -> bool {
        let d = cur.wrapping_sub(prev) as i32;
        let v = i64::from(d) - i64::from(low);
        let n = width(u64::from(off));
        let bits = if n > 5 { width(n as u64) + width(v.max(0) as u64) } else { n };
        (0..=i64::from(off)).contains(&v) && bits < word_cost(prev ^ cur)
    }

    /// The form with the fewest bits, counted as native counts them (one bit
    /// a word for the runs), the price of its range in the headers included.
    fn cheapest(cur: &[u32], prev: &[u32]) -> Self {
        const RANGE_BITS: usize = 24;
        let (mut all, mut changed, mut mixed) = (Span::EMPTY, Span::EMPTY, Span::EMPTY);
        // Bits of the words named by their changed bits: all changed ones, and
        // those the mixed form leaves to it.
        let (mut flips, mut rest) = (0, 0);
        for (i, &c) in cur.iter().enumerate() {
            let p = prev.get(i).copied().unwrap_or(0);
            let d = c.wrapping_sub(p) as i32;
            all = all.with(d);
            if c != p {
                changed = changed.with(d);
                let cost = word_cost(c ^ p);
                flips += cost;
                let wider = mixed.with(d);
                if wider.width() < cost {
                    mixed = wider;
                } else {
                    rest += cost;
                }
            }
        }
        let same = cur.len() - changed.count;
        let mut best = (usize::MAX, Self { runs: true, flips: true, sub: None });
        for runs in [true, false] {
            let (span, over) = if runs { (changed, cur.len()) } else { (all, 0) };
            let unchanged = if runs { 0 } else { same * 7 };
            let words = if runs { changed.count } else { cur.len() };
            let forms = [
                (over + unchanged + flips, true, None),
                (over + RANGE_BITS + span.cost(), false, span.sub()),
                (over + RANGE_BITS + unchanged + words + rest + mixed.cost(), true, mixed.sub()),
            ];
            for (k, (cost, flips, sub)) in forms.into_iter().enumerate() {
                if cost < best.0 && (k == 0 || sub.is_some()) {
                    best = (cost, Self { runs, flips, sub });
                }
            }
        }
        best.1
    }

    fn write(&self, w: &mut BitWriter, cur: &[u32], prev: &[u32]) {
        let n = cur.len();
        let before = |i: usize| prev.get(i).copied().unwrap_or(0);
        let mut i = 0;
        while i < n {
            let (c, p) = (cur[i], before(i));
            if self.runs {
                if c == p {
                    let run = (i..n).take_while(|&j| cur[j] == before(j)).count();
                    w.bit(false);
                    let rest = n - i - 1;
                    let more = (run - 1) as u64;
                    w.bits(width(more) as u64, if rest > 0 { width(width(rest as u64) as u64) } else { 0 });
                    w.bits(more, width(more));
                    i += run;
                    continue;
                }
                w.bit(true);
            }
            let as_sub = self.sub.filter(|&s| {
                if !self.flips {
                    return true;
                }
                let yes = Self::mixed_as_sub(s, p, c);
                w.bit(yes);
                yes
            });
            match as_sub {
                Some((low, off)) => w.ranged(u64::from(c.wrapping_sub(p).wrapping_sub(low as u32)), 0, u64::from(off)),
                None => write_word(w, c ^ p),
            }
            i += 1;
        }
    }
}

// ─── Decoder ────────────────────────────────────────────────────────────────

pub struct MessageDecoder {
    pub encoded: bool,
    mailbox: bool,
    /// Message id → (type, mailbox key).
    ids: TwoGen<u64, (u64, u64)>,
    /// Message id → (frame, payload words) of its last payload.
    prev: TwoGen<u64, (u32, Vec<u32>)>,
    /// Records skipped: an id never seen in full, or a delta on a payload
    /// this decoder doesn't have (the frame before was lost or dropped).
    pub undecoded: u64,
    /// The ids of those records since they were last taken, newest first,
    /// for the sender to be told (`SBroadcasterMsgEncodingFailEvent`).
    pub failed: Vec<u64>,
}

/// Most ids waiting in `MessageDecoder::failed`.
const FAILED_CAP: usize = 64;

impl MessageDecoder {
    fn fail(&mut self, id: u64) {
        self.undecoded += 1;
        if self.mailbox && self.failed.len() < FAILED_CAP && !self.failed.contains(&id) {
            self.failed.insert(0, id);
        }
    }

    /// A reliable-channel (`false`) or mailbox-channel (`true`) decoder:
    /// mailbox records carry a key after the type.
    pub fn new(mailbox: bool) -> Self {
        Self {
            encoded: false,
            mailbox,
            ids: TwoGen::new(ID_CAP, usize::MAX, |_| 0),
            prev: TwoGen::new(ID_CAP, BASE_BYTES_CAP, |(_, w)| w.len() * 4),
            undecoded: 0,
            failed: Vec::new(),
        }
    }

    /// Decode one frame body into `out`. On a malformed frame, `out` keeps
    /// the messages read before the fault.
    pub fn decode(&mut self, data: &[u8], out: &mut Vec<DecodedMessage>) {
        if data.is_empty() {
            return;
        }
        if self.encoded { self.decode_encoded(data, out) } else { self.decode_raw(data, out) }
    }

    fn decode_raw(&self, data: &[u8], out: &mut Vec<DecodedMessage>) {
        let word = |at: usize| data.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes")));
        let mut at = 0;
        while at + 16 <= data.len() {
            let Some(type_) = word(at) else { return };
            at += 8;
            let mailbox = if self.mailbox {
                let Some(k) = word(at) else { return };
                at += 8;
                k
            } else {
                RELIABLE_KEY
            };
            let Some(size) = word(at) else { return };
            at += 8;
            if size > (data.len() - at) as u64 {
                return;
            }
            let size = size as usize;
            out.push(DecodedMessage { size_bytes: size as u32, type_, mailbox, data: data[at..at + size].to_vec() });
            at = (at + size).div_ceil(8) * 8;
        }
    }

    fn decode_encoded(&mut self, data: &[u8], out: &mut Vec<DecodedMessage>) {
        let words: Vec<u64> = data
            .chunks(8)
            .map(|c| {
                let mut b = [0u8; 8];
                b[..c.len()].copy_from_slice(c);
                u64::from_le_bytes(b)
            })
            .collect();
        let mut r = BitReader { words: &words, pos: 0, end: words.len() * 64 };
        let h = Ranges::read(&mut r, self.mailbox);
        // Bounds from the frame's own size: at least a byte per message, and
        // at most 64 bytes out per byte in, or 64 KB: a long message with
        // nothing changed takes a few bytes.
        let max_msgs = (data.len()).clamp(1, 4_096);
        let max_total = data.len().saturating_mul(64).clamp(1 << 16, 1 << 20);
        if h.count as usize > max_msgs {
            return;
        }
        let mut total = 0usize;
        for _ in 0..h.count {
            let mut rec = Record::read(&mut r, &h);
            if rec.size as usize > MAX_MESSAGE_BYTES {
                return;
            }
            total = total.saturating_add(rec.size as usize);
            if total > max_total {
                return;
            }
            if !rec.fresh {
                let Some(&(t, k)) = self.ids.get(&rec.id) else {
                    self.fail(rec.id);
                    r.skip(rec.bits as usize);
                    continue;
                };
                (rec.type_, rec.key) = (t, k);
            }
            self.ids.insert(rec.id, (rec.type_, rec.key));

            let n_words = (rec.size as usize).div_ceil(4);
            // A relative payload needs this id's payload of the frame before
            // (mod 64). One that doesn't match frees the base, as the game's
            // own decoder does: the frame number wraps every 64 frames, so a
            // base kept past a miss could match a later delta and decode
            // wrong bytes.
            let mut words = match (self.prev.take(&rec.id), rec.relative) {
                (Some((f, w)), true) if (f.wrapping_add(1) & 0x3f) == (rec.frame & 0x3f) => w,
                (_, true) => {
                    self.fail(rec.id);
                    r.skip(rec.bits as usize);
                    continue;
                }
                (Some((_, mut w)), false) => {
                    w.clear();
                    w
                }
                (None, false) => Vec::new(),
            };
            words.resize(n_words, 0);

            let mut p = BitReader { words: r.words, pos: r.pos, end: r.end };
            let sub = rec.smode && !rec.xmode;
            let sub_or_xor = rec.smode && rec.xmode;
            let mut run = 0usize;
            for i in 0..n_words {
                let prev = words[i];
                if run > 0 {
                    run -= 1;
                    continue;
                }
                if rec.partial && !p.bit() {
                    // Unchanged: this word and a run of the ones after it.
                    let rest = n_words - i - 1;
                    let meta = if rest > 0 { width(width(rest as u64) as u64) } else { 0 };
                    let n = p.bits(meta) as usize;
                    run = p.bits(n) as usize;
                    continue;
                }
                words[i] = if sub || (sub_or_xor && p.bit()) {
                    let d = p.ranged(0, u64::from(rec.sub_off));
                    (i64::from(prev).wrapping_add(d as i64).wrapping_add(i64::from(rec.sub_min))) as u32
                } else {
                    read_word(&mut p, prev)
                };
            }

            let mut payload: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            payload.truncate(rec.size as usize);
            self.prev.insert(rec.id, (rec.frame, words));
            out.push(DecodedMessage { size_bytes: rec.size, type_: rec.type_, mailbox: rec.key, data: payload });
            r.skip(rec.bits as usize);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One encoded mailbox frame with a single record of id 1: its 32-bit
    /// words given as bit differences from the base (or from zero).
    pub(crate) fn one_record(fresh: bool, frame: u32, relative: bool, diffs: &[u32]) -> Vec<u8> {
        let mut payload = BitWriter::default();
        for d in diffs {
            write_word(&mut payload, *d);
        }
        let rec = Record {
            id: 1,
            fresh,
            type_: 7,
            key: 3,
            frame,
            size: diffs.len() as u32 * 4,
            bits: payload.len as u32,
            relative,
            partial: false,
            smode: false,
            xmode: false,
            sub_min: 0,
            sub_off: 0,
        };
        let h = Ranges { count: 1, id: (1, 1), frame: (frame, frame), size: (rec.size, rec.size), bits: (rec.bits, rec.bits), mailbox: true, ..Ranges::default() };
        let mut w = BitWriter::default();
        h.write(&mut w);
        rec.write(&mut w, &h);
        w.append(&payload);
        w.into_bytes()
    }

    fn word_of(dec: &mut MessageDecoder, data: &[u8]) -> Option<u32> {
        let mut out = Vec::new();
        dec.decode(data, &mut out);
        out.first().map(|m| u32::from_le_bytes(m.data[..4].try_into().unwrap()))
    }

    /// A delta whose base frame is missing is skipped and counted, and the
    /// base is freed (as the game's decoder does): the next delta fails too
    /// until a whole payload comes.
    #[test]
    fn a_delta_on_a_missing_frame_frees_the_base() {
        let mut dec = MessageDecoder::new(true);
        dec.encoded = true;
        assert_eq!(word_of(&mut dec, &one_record(true, 1, false, &[10])), Some(10));
        assert_eq!(word_of(&mut dec, &one_record(false, 2, true, &[10 ^ 20])), Some(20));
        // Frame 3 never came: frame 4's delta has no base.
        assert_eq!(word_of(&mut dec, &one_record(false, 4, true, &[30 ^ 40])), None);
        assert_eq!(word_of(&mut dec, &one_record(false, 5, true, &[40 ^ 50])), None);
        assert_eq!(dec.undecoded, 2);
        assert_eq!(word_of(&mut dec, &one_record(false, 6, false, &[60])), Some(60));
        assert_eq!(word_of(&mut dec, &one_record(false, 7, true, &[60 ^ 70])), Some(70));
    }

    /// A base 64 frames old is never matched again, though its frame
    /// number does (mod 64).
    #[test]
    fn a_freed_base_cannot_match_when_the_frame_number_wraps() {
        let mut dec = MessageDecoder::new(true);
        dec.encoded = true;
        assert_eq!(word_of(&mut dec, &one_record(true, 1, false, &[10])), Some(10));
        assert_eq!(word_of(&mut dec, &one_record(false, 9, true, &[1])), None);
        // 65 frames on: (1 + 1) & 0x3f again.
        assert_eq!(word_of(&mut dec, &one_record(false, 2, true, &[1])), None);
    }

    fn round_trip(mailbox: bool, encoded: bool) {
        let mut enc = MessageEncoder::new(mailbox);
        let mut dec = MessageDecoder::new(mailbox);
        if encoded {
            enc.enable_ece();
            dec.encoded = true;
        }
        for frame in 0..4u8 {
            enc.begin_frame();
            let msgs: Vec<(u64, u64, Vec<u8>)> = (0..5u8)
                .map(|i| (0x1234_5678_9abc_def0 ^ u64::from(i), u64::from(i) * 7, (0..(i * 3 + frame)).map(|b| b.wrapping_mul(37) ^ i).collect()))
                .collect();
            for (t, k, d) in &msgs {
                enc.encode(*t, *k, d);
            }
            let body = enc.end_frame();
            let mut out = Vec::new();
            dec.decode(&body, &mut out);
            assert_eq!(out.len(), msgs.len());
            for (m, (t, k, d)) in out.iter().zip(&msgs) {
                assert_eq!((m.type_, &m.data), (*t, d));
                assert_eq!(m.mailbox, if mailbox { *k } else { RELIABLE_KEY });
            }
        }
    }

    fn frame(enc: &mut MessageEncoder, msgs: &[(u64, u64, &[u8])]) -> Vec<u8> {
        enc.begin_frame();
        for (t, k, d) in msgs {
            assert!(enc.encode(*t, *k, d));
        }
        enc.end_frame()
    }

    fn encoded_pair() -> (MessageEncoder, MessageDecoder) {
        let (mut enc, mut dec) = (MessageEncoder::new(true), MessageDecoder::new(true));
        enc.enable_ece();
        dec.encoded = true;
        (enc, dec)
    }

    /// Every form comes back as it went in: small and large steps, single
    /// bits, zeros, sizes that change, extreme values, well past the 63
    /// frames of one id and the 1,023 ids remembered.
    #[test]
    fn changes_only_round_trip() {
        let (mut enc, mut dec) = encoded_pair();
        let mut seed = 0x9e37_79b9_u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut state: Vec<Vec<u32>> = (0..1_100).map(|_| (0..16).map(|_| rnd()).collect()).collect();
        for round in 0..400usize {
            let mut msgs = Vec::new();
            for i in 0..12usize {
                let k = if i < 6 { i } else { (round * 6 + i) % state.len() };
                if msgs.iter().any(|(j, _)| *j == k) {
                    continue;
                }
                for w in 0..16 {
                    let r = rnd();
                    let v = state[k][w];
                    state[k][w] = match r % 9 {
                        0 => v.wrapping_add(r >> 24),
                        1 => v.wrapping_sub(r >> 20),
                        2 => v ^ (1 << (r >> 27)),
                        3 => r,
                        4 => 0,
                        5 => [0x7fff_ffff, 0x8000_0000, u32::MAX][(r >> 8) as usize % 3],
                        _ => v,
                    };
                }
                if round % 50 == 49 {
                    state[k].iter_mut().for_each(|v| *v = 0);
                }
                let mut d: Vec<u8> = state[k].iter().flat_map(|w| w.to_le_bytes()).collect();
                d.truncate(64 - (rnd() as usize % 4) * (round % 3) * 5);
                msgs.push((k, d));
            }
            let refs: Vec<(u64, u64, &[u8])> = msgs.iter().map(|(k, d)| (0x1234, *k as u64, d.as_slice())).collect();
            let mut out = Vec::new();
            dec.decode(&frame(&mut enc, &refs), &mut out);
            let got: Vec<(u64, &[u8])> = out.iter().map(|m| (m.mailbox, m.data.as_slice())).collect();
            let want: Vec<(u64, &[u8])> = msgs.iter().map(|(k, d)| (*k as u64, d.as_slice())).collect();
            assert_eq!(got, want, "round {round}");
        }
        assert_eq!(dec.undecoded, 0);
    }

    /// A lost frame costs the next update of the same message too; the peer
    /// names it, and the one after goes whole.
    #[test]
    fn a_lost_change_is_sent_whole_again_once_the_peer_says_so() {
        let (mut enc, mut dec) = encoded_pair();
        let take = |dec: &mut MessageDecoder, body: Vec<u8>| {
            let mut out = Vec::new();
            dec.decode(&body, &mut out);
            out.first().map(|m| m.data[0])
        };
        let first = frame(&mut enc, &[(7, 3, &[1; 64])]);
        assert_eq!(take(&mut dec, first), Some(1));
        let _lost = frame(&mut enc, &[(7, 3, &[2; 64])]);
        let third = frame(&mut enc, &[(7, 3, &[3; 64])]);
        assert_eq!(take(&mut dec, third), None);
        for id in std::mem::take(&mut dec.failed) {
            enc.forget(id);
        }
        let fourth = frame(&mut enc, &[(7, 3, &[4; 64])]);
        assert_eq!(take(&mut dec, fourth), Some(4));
        // The same after a reset, which the peer asks for when it lost a lot.
        let _lost = frame(&mut enc, &[(7, 3, &[5; 64])]);
        enc.reset();
        let whole = frame(&mut enc, &[(7, 3, &[6; 64])]);
        assert_eq!(take(&mut dec, whole), Some(6));
    }

    /// Two messages whose type and key add up the same: the game keeps one
    /// id for both, so each goes whole under a new one.
    #[test]
    fn equal_sums_of_type_and_key_are_not_mixed_up() {
        let (mut enc, mut dec) = encoded_pair();
        for i in 1..5u8 {
            let mut out = Vec::new();
            dec.decode(&frame(&mut enc, &[(10, 5, &[i; 8]), (11, 4, &[i + 100; 8])]), &mut out);
            let got: Vec<_> = out.iter().map(|m| (m.type_, m.mailbox, m.data[0])).collect();
            assert_eq!(got, [(10, 5, i), (11, 4, i + 100)]);
        }
    }

    /// Native's own traffic (`ERS_CAPTURE=<msgs.csv>`), whole and as changes:
    /// it comes back the same, and how many bytes each takes; then with 1% of
    /// the frames lost, and the peer's reports 100 ms late.
    #[test]
    #[ignore = "needs a capture"]
    fn native_traffic_as_changes() {
        let text = std::fs::read_to_string(std::env::var("ERS_CAPTURE").expect("ERS_CAPTURE")).expect("capture");
        let mut frames: Vec<(f64, Vec<(u64, u64, Vec<u8>)>)> = Vec::new();
        // A server's recording holds every player's stream: one is taken.
        let mut peer = None;
        for l in text.lines().skip(1) {
            let f: Vec<&str> = l.split(',').collect();
            if f[0] != "s2c" || f[2] == "rel" {
                continue;
            }
            if *peer.get_or_insert(f[8]) != f[8] {
                continue;
            }
            let t: f64 = f[1].parse().unwrap();
            let hex = |s: &str| u64::from_str_radix(s.trim_start_matches("0x"), 16).unwrap();
            let data = (0..f[7].len() / 2).map(|i| u8::from_str_radix(&f[7][i * 2..i * 2 + 2], 16).unwrap()).collect();
            if frames.last().is_none_or(|(at, m)| t - at > 0.002 || m.len() >= 200) {
                frames.push((t, Vec::new()));
            }
            frames.last_mut().unwrap().1.push((hex(f[3]), hex(f[5]), data));
        }
        for loss in [0usize, 100] {
            let (mut enc, mut dec) = encoded_pair();
            let (mut whole, mut changes, mut lost, mut sent) = (0, 0, 0, 0);
            let mut spent = std::time::Duration::ZERO;
            let mut told: VecDeque<(f64, Vec<u64>)> = VecDeque::new();
            for (i, (t, msgs)) in frames.iter().enumerate() {
                while told.front().is_some_and(|(at, _)| at <= t) {
                    told.pop_front().unwrap().1.into_iter().for_each(|id| enc.forget(id));
                }
                let refs: Vec<_> = msgs.iter().map(|(t, k, d)| (*t, *k, d.as_slice())).collect();
                let (mut alone, _) = encoded_pair();
                whole += frame(&mut alone, &refs).len();
                let began = std::time::Instant::now();
                let body = frame(&mut enc, &refs);
                spent += began.elapsed();
                changes += body.len();
                sent += msgs.len();
                if loss > 0 && i * 7919 % loss == 0 {
                    lost += msgs.len();
                    continue;
                }
                let mut out = Vec::new();
                dec.decode(&body, &mut out);
                if !dec.failed.is_empty() {
                    told.push_back((t + 0.1, std::mem::take(&mut dec.failed)));
                }
                if loss == 0 {
                    assert!(out.iter().map(|m| (m.type_, m.mailbox, &m.data)).eq(msgs.iter().map(|(t, k, d)| (*t, *k, d))));
                }
            }
            println!("frames {} messages {sent}: whole {whole} B, changes {changes} B ({:.0}%); lost with their frame {lost}, not decodable after {}; {:.2} us a message", frames.len(), changes as f64 * 100.0 / whole as f64, dec.undecoded, spent.as_secs_f64() * 1e6 / sent as f64);
        }
    }

    /// Against a strict `MAX_IDS` FIFO client decoder (like `echovr.exe`
    /// `0x00f8c230`), expiring hot ids at `LAST_FRAME` must not leave older
    /// ids alive past the client's 1,023-entry window.
    #[test]
    fn strict_fifo_client_never_evicts_a_live_id() {
        let mut enc = MessageEncoder::new(true);
        enc.enable_ece();
        let mut cli_ids: HashMap<u64, (u64, u64)> = HashMap::new();
        let mut cli_fifo: VecDeque<u64> = VecDeque::new();
        // 8-player Arena mix: 90-bucket server frame / repvars, 8*90 ping ests,
        // and fast per-slot player states that expire past LAST_FRAME every ~1 s.
        for f in 0..4_000u64 {
            enc.begin_frame();
            assert!(enc.encode(0xc57e_c389_13be_8582, f % 90, &f.to_le_bytes()));
            assert!(enc.encode(0x2ded_551b_abc4_6dbf, 0x1cd4 + (f % 90) * 16, &f.to_le_bytes()));
            for slot in 0..8u64 {
                if (f + slot).is_multiple_of(2) {
                    assert!(enc.encode(0xf85f_d729_6f26_8b1b, 0x05fa + (f % 90) * 16 + slot, &f.to_le_bytes()));
                }
            }
            for slot in 1..8u64 {
                assert!(enc.encode(0xc6bb_60e8_d9e9_a3d3, 0x100 + slot, &f.to_le_bytes()));
            }
            let body = enc.end_frame();
            // Decode headers directly against a strict MAX_IDS FIFO table.
            let words: Vec<u64> = body
                .chunks(8)
                .map(|c| {
                    let mut b = [0u8; 8];
                    b[..c.len()].copy_from_slice(c);
                    u64::from_le_bytes(b)
                })
                .collect();
            let mut r = BitReader { words: &words, pos: 0, end: words.len() * 64 };
            let h = Ranges::read(&mut r, true);
            for _ in 0..h.count {
                let rec = Record::read(&mut r, &h);
                if rec.fresh {
                    if cli_ids.insert(rec.id, (rec.type_, rec.key)).is_none() {
                        cli_fifo.push_back(rec.id);
                        while cli_ids.len() > MAX_IDS {
                            let old = cli_fifo.pop_front().expect("non-empty");
                            cli_ids.remove(&old);
                        }
                    }
                } else {
                    assert!(cli_ids.contains_key(&rec.id), "frame {f}: id {} was evicted by strict {MAX_IDS}-entry FIFO", rec.id);
                }
                r.skip(rec.bits as usize);
            }
        }
    }

    /// A self-contained (`relative = false`) record reuses its existing id and
    /// decodes immediately even when the previous frame on that id was lost,
    /// and the next normal delta decodes cleanly against it.
    #[test]
    fn self_contained_record_decodes_after_a_lost_frame() {
        let (mut enc, mut dec) = encoded_pair();
        let take = |dec: &mut MessageDecoder, body: Vec<u8>| {
            let mut out = Vec::new();
            dec.decode(&body, &mut out);
            out.first().map(|m| m.data[0])
        };
        let first = frame(&mut enc, &[(7, 3, &[10; 64])]);
        assert_eq!(take(&mut dec, first), Some(10));
        let _lost = frame(&mut enc, &[(7, 3, &[20; 64])]);
        // Frame 2 goes self-contained on the same id (no extra id allocated).
        let ids_before = enc.next_id;
        enc.begin_frame();
        assert!(enc.encode_self_contained(7, 3, &[30; 64]));
        let recovered = enc.end_frame();
        assert_eq!(enc.next_id, ids_before, "reuses existing id");
        assert_eq!(take(&mut dec, recovered), Some(30));
        assert_eq!(dec.undecoded, 0);
        // Frame 3 goes back to normal delta encoding against frame 2.
        let delta = frame(&mut enc, &[(7, 3, &[40; 64])]);
        assert_eq!(take(&mut dec, delta), Some(40));
        assert_eq!(dec.undecoded, 0);
    }

    #[test]
    fn raw_and_encoded_round_trip() {
        for mailbox in [false, true] {
            for encoded in [false, true] {
                round_trip(mailbox, encoded);
            }
        }
    }
}
