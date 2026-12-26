//! Accounts as they are kept in memory: packed, unpacked for each use.
//!
//! As JSON trees an account with both profiles takes about 27 KB, and every
//! account that ever logged in stays in memory. The packed form is the tree
//! in a small binary form (JSON text would lose the last digit of some
//! numbers each time it is read back), compressed against a new account's.

use serde_json::{Map, Value, json};
use zstd::bulk::{Compressor, Decompressor};

use crate::store::Account;

pub struct Packed {
    /// Bytes before compression.
    size: u32,
    data: Box<[u8]>,
}

pub struct Packer {
    pack: Compressor<'static>,
    unpack: Decompressor<'static>,
}

impl Packer {
    /// `sample`: an account most others look like.
    pub fn new(sample: &Account) -> std::io::Result<Self> {
        let sample = encode(sample);
        Ok(Self { pack: Compressor::with_dictionary(3, &sample)?, unpack: Decompressor::with_dictionary(&sample)? })
    }

    pub fn pack(&mut self, a: &Account) -> Packed {
        let raw = encode(a);
        let data = self.pack.compress(&raw).expect("memory for an account");
        Packed { size: raw.len() as u32, data: data.into() }
    }

    pub fn unpack(&mut self, p: &Packed) -> Account {
        let raw = self.unpack.decompress(&p.data, p.size as usize).expect("packed by this packer");
        decode(&mut raw.as_slice()).expect("packed by this packer")
    }
}

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const UNSIGNED: u8 = 3;
const SIGNED: u8 = 4;
const FLOAT: u8 = 5;
const STRING: u8 = 6;
const ARRAY: u8 = 7;
const OBJECT: u8 = 8;

fn encode(a: &Account) -> Vec<u8> {
    let Account { xpid, display_name, auth_hash, client_profile, server_profile, banned_until } = a;
    let mut out = Vec::with_capacity(4096);
    put(&mut out, &json!([xpid, display_name, auth_hash, banned_until]));
    put(&mut out, client_profile);
    put(&mut out, server_profile);
    out
}

fn decode(b: &mut &[u8]) -> Option<Account> {
    let (xpid, display_name, auth_hash, banned_until) = serde_json::from_value(take(b)?).ok()?;
    Some(Account { xpid, display_name, auth_hash, client_profile: take(b)?, server_profile: take(b)?, banned_until })
}

fn put(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Null => out.push(NULL),
        Value::Bool(b) => out.push(if *b { TRUE } else { FALSE }),
        Value::Number(n) => {
            let (kind, bits) = match (n.as_u64(), n.as_i64()) {
                (Some(u), _) => (UNSIGNED, u),
                (None, Some(i)) => (SIGNED, i as u64),
                (None, None) => (FLOAT, n.as_f64().expect("a JSON number").to_bits()),
            };
            out.push(kind);
            out.extend(bits.to_le_bytes());
        }
        Value::String(s) => {
            out.push(STRING);
            put_text(out, s);
        }
        Value::Array(items) => {
            out.push(ARRAY);
            put_len(out, items.len());
            items.iter().for_each(|v| put(out, v));
        }
        Value::Object(fields) => {
            out.push(OBJECT);
            put_len(out, fields.len());
            for (k, v) in fields {
                put_text(out, k);
                put(out, v);
            }
        }
    }
}

fn put_len(out: &mut Vec<u8>, n: usize) {
    out.extend((n as u32).to_le_bytes());
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    put_len(out, s.len());
    out.extend(s.as_bytes());
}

fn take(b: &mut &[u8]) -> Option<Value> {
    let (&kind, rest) = b.split_first()?;
    *b = rest;
    Some(match kind {
        NULL => Value::Null,
        FALSE => false.into(),
        TRUE => true.into(),
        UNSIGNED => u64::from_le_bytes(take_array(b)?).into(),
        SIGNED => i64::from_le_bytes(take_array(b)?).into(),
        FLOAT => f64::from_le_bytes(take_array(b)?).into(),
        STRING => take_text(b)?.into(),
        ARRAY => (0..take_len(b)?).map(|_| take(b)).collect::<Option<Vec<_>>>()?.into(),
        OBJECT => (0..take_len(b)?).map(|_| Some((take_text(b)?, take(b)?))).collect::<Option<Map<_, _>>>()?.into(),
        _ => return None,
    })
}

fn take_array<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
    let (head, rest) = b.split_first_chunk()?;
    *b = rest;
    Some(*head)
}

fn take_len(b: &mut &[u8]) -> Option<usize> {
    take_array(b).map(|n| u32::from_le_bytes(n) as usize)
}

fn take_text(b: &mut &[u8]) -> Option<String> {
    let n = take_len(b)?;
    let (text, rest) = b.split_at_checked(n)?;
    *b = rest;
    String::from_utf8(text.to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_comes_back_exactly_and_small() {
        let mut a = Account::new("OVR_ORG-77".into());
        let mut packer = Packer::new(&a).expect("packer");
        a.display_name = "Zoë".into();
        a.auth_hash = Some(crate::store::hash_secret("pw"));
        a.banned_until = Some(u64::MAX);
        let small = packer.pack(&a).data.len();
        assert!(small < 512, "{small} bytes");
        a.client_profile = json!({
            "z": 1, "a": [null, true, false, [], {}], "m": {"": "", "long": "x".repeat(70_000)},
            "n": [0, -1, i64::MIN, u64::MAX, 0.1 + 0.2, 1.0, -0.0, 0.30000001192092896, 5e-324, f64::MAX],
        });
        let mut back = a.clone();
        for _ in 0..50 {
            let packed = packer.pack(&back);
            back = packer.unpack(&packed);
        }
        // The text, not the trees: these are equal with their keys in another order.
        assert_eq!(serde_json::to_string(&back).unwrap(), serde_json::to_string(&a).unwrap());
    }
}
