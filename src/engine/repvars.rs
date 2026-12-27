//! Which replicated vars go to a player this frame, native's rule
//! (`CReplicatedVariables`: the setters at 0x00c87840.., the test at
//! 0x00f8c8c0, the sender at 0x00d6cde0, the ack at 0x00f74590).
//!
//! A var goes to every player in the frame it changes. Until that player has
//! confirmed that very frame it goes again: after two of their round trips,
//! 60 ms at the latest, and for numbers and flags never within 100 ms of the
//! last time. A frame with nothing to send sends nothing, except to a player
//! who never confirmed anything: they get the empty header, so their game
//! knows the component is there.
//!
//! Checked against native's server recordings (Dyson, Gauss, Fission,
//! Combustion, lobby and arena, 2026-11): symbols again after 8 frames at
//! 120 Hz, everything else after 13, and no empty update after the first ack.
use std::collections::HashSet;
use std::time::Duration;

/// The vars that hold a 64-bit symbol or handle: their setter (0x00c87f00)
/// asks for no pause between two sends. In the recordings these alone went
/// out again after 60 ms.
const NO_PAUSE: [u64; 13] = [
    0x8ba9_857e_5c38_d27d,
    0x9de6_06e4_96ce_e8a3,
    0xa8fc_5db5_1329_d7ad,
    0xb299_6ad3_99fd_c0ff,
    0xc38d_974a_13fe_06a6,
    0xc78a_fe76_b073_4e3a,
    0xda94_6bf1_f8f1_e205,
    0xe919_2a0c_cdcc_f498,
    0x1b10_bdc9_62b4_7fcc,
    0x24ee_4033_c210_54ed,
    0x34f3_a75d_bb96_c0b3,
    0x4f9f_8acc_c2c7_85e6,
    0x70ab_e536_3113_cdf7,
];
/// The pause the other setters ask for.
const PAUSE: Duration = Duration::from_millis(100);
/// Frames of the first full set remembered until it has all arrived.
const LOADING_FRAMES: usize = 64;

struct Sent {
    name: u64,
    value: u64,
    /// The number and the server frame it last went out with.
    seq: u32,
    frame: u64,
    acked: bool,
}

/// One var component of one player.
#[derive(Default)]
struct Stream {
    /// Sorted as native's table: by name, as signed numbers.
    vars: Vec<Sent>,
    /// The player confirmed something of it.
    heard: bool,
    started: bool,
    /// The first set's vars that have not arrived yet, and what of them went
    /// out with which number.
    missing: HashSet<u64>,
    loading: Vec<(u32, Vec<u64>)>,
}

/// What one player has been sent and has confirmed.
#[derive(Default)]
pub struct RepVars {
    streams: Vec<Stream>,
}

impl RepVars {
    /// `want`: the component's vars now, each once, in table order
    /// (`sort`). `resend`: two round trips, 60 ms at most. The vars to send
    /// as `seq`; `None`: no message this frame.
    pub fn due(&mut self, stream: usize, want: &[(u64, u64)], seq: u32, frame: u64, hz: u64, resend: Duration) -> Option<Vec<(u64, u64)>> {
        while self.streams.len() <= stream {
            self.streams.push(Stream::default());
        }
        let s = &mut self.streams[stream];
        if !s.started {
            s.started = true;
            s.missing = want.iter().map(|v| v.0).collect();
        }
        let mut out = Vec::new();
        let mut at = 0;
        for &(name, value) in want {
            while s.vars.get(at).is_some_and(|v| (v.name as i64) < name as i64) {
                at += 1;
            }
            match s.vars.get_mut(at).filter(|v| v.name == name) {
                Some(v) => {
                    if v.value == value {
                        // Native adds up its frames' times and compares strictly.
                        let since = Duration::from_micros(frame.saturating_sub(v.frame) * 1_000_000 / hz.max(1));
                        let pause = !NO_PAUSE.contains(&name) && since <= PAUSE;
                        if v.acked || pause || since <= resend {
                            continue;
                        }
                    }
                    (v.value, v.seq, v.frame, v.acked) = (value, seq, frame, false);
                }
                None => s.vars.insert(at, Sent { name, value, seq, frame, acked: false }),
            }
            out.push((name, value));
        }
        if !s.missing.is_empty() {
            let names: Vec<u64> = out.iter().map(|v| v.0).filter(|n| s.missing.contains(n)).collect();
            if !names.is_empty() {
                if s.loading.len() >= LOADING_FRAMES {
                    s.loading.remove(0);
                }
                s.loading.push((seq, names));
            }
        }
        (!out.is_empty() || !s.heard).then_some(out)
    }

    /// The player confirmed the update `seq` of `stream`: what last went out
    /// with it has arrived. (A var sent again since is still open, as in native.)
    pub fn ack(&mut self, stream: usize, seq: u32) {
        let Some(s) = self.streams.get_mut(stream) else { return };
        s.heard = true;
        for v in s.vars.iter_mut().filter(|v| v.seq == seq) {
            v.acked = true;
        }
        if let Some((_, names)) = s.loading.iter().find(|l| l.0 == seq) {
            for n in names {
                s.missing.remove(n);
            }
            if s.missing.is_empty() {
                s.loading = Vec::new();
            }
        }
    }

    /// Everything the player was first sent has arrived.
    pub fn loaded(&self) -> bool {
        !self.streams.is_empty() && self.streams.iter().all(|s| s.started && s.heard && s.missing.is_empty())
    }

    /// Something was sent since the start (or `clear`).
    #[cfg(test)]
    pub fn started(&self) -> bool {
        !self.streams.is_empty()
    }

    /// Their game loads the level again: from the start.
    pub fn clear(&mut self) {
        self.streams.clear();
    }
}

/// `vars` in native's table order, each name once: the last one given counts.
pub fn sort(vars: &mut Vec<(u64, u64)>) {
    vars.reverse();
    vars.sort_by_key(|v| v.0 as i64); // stable: the last given comes first
    vars.dedup_by_key(|v| v.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: u64 = 0xb299_6ad3_99fd_c0ff;
    const NUMBER: u64 = 0x800a_3d35_3586_8758;
    const FAR: Duration = Duration::from_millis(60);

    /// Frames (from 1) in which each var went out, with `acks` as (frame, seq).
    fn sends(ack_after: Option<u64>, resend: Duration) -> (Vec<u64>, Vec<u64>, Vec<u64>) {
        let mut r = RepVars::default();
        let (mut state, mut number, mut empty) = (vec![], vec![], vec![]);
        let mut open: Vec<(u64, u32)> = vec![];
        for f in 1..=40u64 {
            open.retain(|&(at, seq)| {
                if at <= f {
                    r.ack(0, seq);
                }
                at > f
            });
            if let Some(v) = r.due(0, &[(NUMBER, 5), (STATE, 7)], f as u32, f, 120, resend) {
                if v.is_empty() {
                    empty.push(f);
                }
                for (n, _) in v {
                    if n == STATE { state.push(f) } else { number.push(f) }
                }
                if let Some(a) = ack_after {
                    open.push((f + a, f as u32));
                }
            }
        }
        (state, number, empty)
    }

    /// Native's recorded gaps at 120 Hz: 8 frames for a symbol, 13 for the
    /// rest, until the frame it last went out with is confirmed.
    #[test]
    fn unconfirmed_vars_go_again_at_natives_pace() {
        let (state, number, empty) = sends(None, FAR);
        assert_eq!(state, [1, 9, 17, 25, 33]);
        assert_eq!(number, [1, 14, 27, 40]);
        assert_eq!(empty.len(), 40 - 8, "never confirmed: the empty header");
        // Confirmed within the pause: once, and then silence.
        assert_eq!(sends(Some(6), FAR), (vec![1], vec![1], (2..7).collect()));
        // A round trip of 10 ms: a symbol again after 20 ms.
        assert_eq!(sends(None, Duration::from_millis(20)).0[..3], [1, 4, 7]);
        // The first send's ack after the second send does not count (native).
        assert!(sends(Some(10), FAR).0.len() > 3);
    }

    #[test]
    fn a_change_goes_at_once() {
        let mut r = RepVars::default();
        let all = |v: u64| vec![(NUMBER, v), (STATE, 7)];
        assert_eq!(r.due(0, &all(1), 1, 1, 120, FAR), Some(all(1)));
        r.ack(0, 1);
        assert!(r.loaded());
        assert_eq!(r.due(0, &all(1), 2, 2, 120, FAR), None, "nothing due: nothing sent");
        assert_eq!(r.due(0, &all(2), 3, 3, 120, FAR), Some(vec![(NUMBER, 2)]));
        assert_eq!(r.due(0, &all(3), 4, 4, 120, FAR), Some(vec![(NUMBER, 3)]));
        r.ack(0, 3);
        assert_eq!(r.due(0, &all(3), 17, 17, 120, FAR), Some(vec![(NUMBER, 3)]), "the older value's ack is not this one's");
    }

    /// A value that changes every frame is there once any of its frames is.
    #[test]
    fn a_running_clock_does_not_hold_up_loading() {
        let mut r = RepVars::default();
        for f in 1..=30u32 {
            r.due(0, &[(NUMBER, u64::from(f))], f, u64::from(f), 120, FAR);
            assert!(!r.loaded());
        }
        r.ack(0, 12);
        assert!(r.loaded());
    }

    #[test]
    fn the_last_value_given_counts() {
        let mut v = vec![(1, 1), (STATE, 2), (1, 3)];
        sort(&mut v);
        assert_eq!(v, [(STATE, 2), (1, 3)]);
    }
}
