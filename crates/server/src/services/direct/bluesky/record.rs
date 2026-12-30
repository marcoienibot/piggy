//! The records in the repository of an account: the keys that Piggy gives them, and the hashes that hold a
//! thread together.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::id::Id;

const TID_LETTERS: &[u8; 32] = b"234567abcdefghijklmnopqrstuvwxyz";
const BASE32_LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
/// A CID of version 1, for a record, with a SHA-256 hash of 32 bytes.
const CID_START: [u8; 4] = [0x01, 0x71, 0x12, 0x20];

/// A key for each part of a thread, in its order. They only depend on the id of the post in Piggy. So whatever Piggy has
/// forgotten, Bluesky refuses a post that it has already, and Piggy knows where to look for it.
///
/// Their time is the one when somebody began to write the post. Nobody takes that for the time of the post, because an
/// account can choose any key: <https://atproto.com/specs/record-key>
pub fn keys(post: Id, amount: usize) -> Vec<String> {
    let bytes = post.as_bytes();
    let number = |bytes: &[u8]| {
        bytes
            .iter()
            .fold(0, |number, byte| number << 8 | u64::from(*byte))
    };
    // It starts with a time in milliseconds, and ends with random bits.
    let micros = number(&bytes[..6]) * 1000 + number(&bytes[12..14]) % 1000;
    let clock = number(&bytes[14..]);
    (0..amount as u64)
        .map(|index| tid(micros + index, clock))
        .collect()
}

/// The time in microseconds, and a number that keeps two writers apart: <https://atproto.com/specs/tid>
fn tid(micros: u64, clock: u64) -> String {
    let number = (micros & ((1 << 53) - 1)) << 10 | clock & 1023;
    let letters = (0..13).rev().map(|place| number >> (place * 5) & 31);
    letters
        .map(|letter| char::from(TID_LETTERS[letter as usize]))
        .collect()
}

/// The hash that Bluesky is going to give the record: <https://atproto.com/specs/data-model>. `None` if something in
/// it cannot be in a record.
pub fn cid(record: &Value) -> Option<String> {
    let mut bytes = Vec::new();
    encode(record, &mut bytes)?;
    let hash = Sha256::digest(&bytes);
    Some(to_base32(&[&CID_START[..], &hash[..]].concat()))
}

/// Writes it as CBOR, which has exactly one form here.
fn encode(value: &Value, to: &mut Vec<u8>) -> Option<()> {
    match value {
        Value::Bool(value) => to.push(if *value { 0xF5 } else { 0xF4 }),
        Value::Number(number) => head(0, number.as_u64()?, to),
        Value::String(text) => {
            head(3, text.len() as u64, to);
            to.extend(text.as_bytes());
        }
        Value::Array(items) => {
            head(4, items.len() as u64, to);
            for item in items {
                encode(item, to)?;
            }
        }
        Value::Object(object) => {
            if let (Some(link), 1) = (object.get("$link"), object.len()) {
                let cid = from_base32(link.as_str()?)?;
                head(6, 42, to);
                head(2, cid.len() as u64 + 1, to);
                to.push(0);
                to.extend(cid);
                return Some(());
            }
            let mut fields: Vec<_> = object.iter().collect();
            fields.sort_by_key(|(name, _)| (name.len(), *name));
            head(5, fields.len() as u64, to);
            for (name, value) in fields {
                encode(&Value::String(name.clone()), to)?;
                encode(value, to)?;
            }
        }
        Value::Null => return None,
    }
    Some(())
}

/// What comes next, and its length or value in as few bytes as possible.
fn head(kind: u8, number: u64, to: &mut Vec<u8>) {
    let bytes = number.to_be_bytes();
    let (more, length) = match number {
        0..=23 => (number as u8, 0),
        24..=0xFF => (24, 1),
        0x100..=0xFFFF => (25, 2),
        0x1_0000..=0xFFFF_FFFF => (26, 4),
        _ => (27, 8),
    };
    to.push(kind << 5 | more);
    to.extend(&bytes[8 - length..]);
}

/// With the `b` that says which letters these are.
fn to_base32(bytes: &[u8]) -> String {
    let mut text = String::from("b");
    let (mut rest, mut bits) = (0_u32, 0);
    for byte in bytes {
        rest = rest << 8 | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            text.push(char::from(BASE32_LETTERS[(rest >> bits & 31) as usize]));
        }
        rest &= (1 << bits) - 1;
    }
    if bits > 0 {
        text.push(char::from(
            BASE32_LETTERS[(rest << (5 - bits) & 31) as usize],
        ));
    }
    text
}

fn from_base32(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let (mut rest, mut bits) = (0_u32, 0);
    for letter in text.strip_prefix('b')?.bytes() {
        let value = BASE32_LETTERS.iter().position(|one| *one == letter)?;
        rest = rest << 5 | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((rest >> bits) as u8);
            rest &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn keys_are_times() {
        // 2026-12-30T12:00:00Z
        let micros = 1_798_632_000_000_000;
        assert_eq!(tid(micros, 0), "3n5v4mr462222");
        assert_eq!(tid(micros, 1023), "3n5v4mr4622zz");
        assert_eq!(tid(micros + 1, 0), "3n5v4mr462322");
        // Whatever a browser sends as an id, it is a key that Bluesky takes.
        assert_eq!(tid(u64::MAX, u64::MAX), "bzzzzzzzzzzzz");
        assert_eq!(tid(0, 0), "2222222222222");
    }

    #[test]
    fn the_same_post_always_has_the_same_keys() {
        let id = |text| Id::parse(text).unwrap();
        let first = id("019b6f2e-5000-7abc-8def-0123456789ab");
        let thread = keys(first, 3);
        assert_eq!(thread, keys(first, 3));
        // They have the order of the thread, and a longer one starts with the same.
        assert!(thread.is_sorted());
        assert_eq!(thread[0], keys(first, 1)[0]);
        assert_ne!(thread[0], thread[1]);
        // The same millisecond.
        let second = id("019b6f2e-5000-7abc-8def-0123456789ac");
        assert_ne!(keys(second, 1), keys(first, 1));
        let shared: Vec<_> = keys(Id::new(), 100);
        assert!(shared.iter().all(|key| key.len() == 13));
    }

    /// The hashes come from the server of Bluesky.
    #[test]
    fn records_have_the_hash_that_bluesky_gives_them() {
        let first = json!({
            "$type": "app.bsky.feed.post", "text": "Hello, world", "langs": ["en"],
            "createdAt": "2026-12-30T12:00:00.000Z",
        });
        let hash = "bafyreifjrylhmqt4nssidjzqvoasl2nrdf3jerzkx2wkhg4gyuf23izxbm";
        assert_eq!(cid(&first).as_deref(), Some(hash));
        assert_eq!(cid(&json!({ "a": null })), None);
        assert_eq!(cid(&json!({ "a": 0.5 })), None);
    }

    #[test]
    fn hashes_are_written_and_read() {
        for length in 0..40 {
            let bytes: Vec<u8> = (0..length).map(|byte: u8| byte.wrapping_mul(77)).collect();
            assert_eq!(from_base32(&to_base32(&bytes)), Some(bytes));
        }
        assert_eq!(from_base32("QmAbc"), None);
        assert_eq!(from_base32("b1"), None);
    }
}
