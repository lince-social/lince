//! Row identities and the keys derived from them.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::fingerprint::fingerprint;

/// Identity of one row inside a result: eight bytes, unchanged across revisions
/// for as long as the row's identity is.
///
/// A row that carries a `uid` (or, failing that, an `id`) string is identified by
/// it, so a Record keeps its key while its fields change. [`key_of`] gives the key
/// of an identity, so a holder of Record ids can test membership in a keys-only
/// result without any row data. A row without an identity is identified by its
/// content: changing it is a removal and an insertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RowKey(pub u64);

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
const IDENTITY_DOMAIN: u8 = 0x49;
const CONTENT_DOMAIN: u8 = 0x43;

/// Returns the key of the first row carrying `identity`.
///
/// The function is fixed (FNV-1a followed by the SplitMix64 finaliser): the same
/// identity has the same key in every process and every build, so keys may cross
/// the wire and a client may compute them itself.
pub fn key_of(identity: &str) -> RowKey {
    key(IDENTITY_DOMAIN, identity.as_bytes(), 0)
}

/// Returns the identity of a row: its `uid` string, else its `id` string.
pub fn identity(row: &Value) -> Option<&str> {
    let object = row.as_object()?;
    object
        .get("uid")
        .and_then(Value::as_str)
        .or_else(|| object.get("id").and_then(Value::as_str))
}

/// A fixed 64-bit hash of bytes under a domain byte.
pub(crate) fn hash_text(domain: u8, bytes: &[u8]) -> u64 {
    key(domain, bytes, 0).0
}

fn key(domain: u8, bytes: &[u8], occurrence: u32) -> RowKey {
    let mut state = FNV_OFFSET;
    let mut feed = |byte: u8| {
        state ^= u64::from(byte);
        state = state.wrapping_mul(FNV_PRIME);
    };
    feed(domain);
    for &byte in bytes {
        feed(byte);
    }
    if occurrence > 0 {
        feed(0xff);
        for byte in occurrence.to_le_bytes() {
            feed(byte);
        }
    }
    RowKey(mix(state))
}

/// The finaliser of SplitMix64: spreads every input bit over the whole word.
fn mix(mut value: u64) -> u64 {
    value ^= value >> 30;
    value = value.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// Keys for rows in order, and whether an identity lost its natural key.
pub(crate) struct Keyed {
    pub(crate) keys: Vec<RowKey>,
    pub(crate) displaced: bool,
}

/// Assigns a distinct key to every row.
///
/// The n-th row carrying an identity gets the key of occurrence n. A clash
/// between two different identities (a 64-bit hash collision) is resolved the
/// same way and reported as `displaced`, so that membership tests by identity
/// fall back to a scan instead of trusting [`key_of`].
pub(crate) fn keys_of(rows: &[Value]) -> Keyed {
    let mut keys = Vec::with_capacity(rows.len());
    let mut used = HashSet::with_capacity(rows.len());
    let mut owners: HashMap<RowKey, (Option<&str>, u32)> = HashMap::with_capacity(rows.len());
    let mut displaced = false;
    for row in rows {
        let identity = identity(row);
        let content;
        let (domain, bytes) = match identity {
            Some(identity) => (IDENTITY_DOMAIN, identity.as_bytes()),
            None => {
                content = fingerprint(row).to_le_bytes();
                (CONTENT_DOMAIN, &content[..])
            }
        };
        let first = key(domain, bytes, 0);
        let owner = owners.entry(first).or_insert((identity, 0));
        if owner.0 != identity {
            displaced |= identity.is_some();
        }
        let mut occurrence = owner.1;
        let mut candidate = key(domain, bytes, occurrence);
        while !used.insert(candidate) {
            displaced |= identity.is_some();
            occurrence += 1;
            candidate = key(domain, bytes, occurrence);
        }
        owner.1 = occurrence + 1;
        keys.push(candidate);
    }
    Keyed { keys, displaced }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identities_give_stable_keys_and_repetitions_stay_distinct() {
        let rows = vec![
            json!({"uid": "r_a", "head": "A"}),
            json!({"uid": "r_b"}),
            json!({"uid": "r_a", "head": "again"}),
            json!({"id": "plain"}),
            json!({"head": "no identity"}),
            json!({"head": "no identity"}),
        ];
        let keyed = keys_of(&rows);
        assert!(!keyed.displaced);
        assert_eq!(keyed.keys[0], key_of("r_a"));
        assert_eq!(keyed.keys[1], key_of("r_b"));
        assert_eq!(keyed.keys[3], key_of("plain"));
        let distinct: HashSet<_> = keyed.keys.iter().collect();
        assert_eq!(distinct.len(), rows.len());
        let again = keys_of(&[json!({"uid": "r_a", "head": "changed"})]);
        assert_eq!(again.keys[0], key_of("r_a"));
        assert_eq!(keys_of(&rows).keys, keyed.keys);
    }

    #[test]
    fn the_key_function_is_pinned() {
        assert_eq!(key_of("r_a"), key(IDENTITY_DOMAIN, b"r_a", 0));
        assert_ne!(key_of("r_a"), key_of("r_b"));
        assert_ne!(key(IDENTITY_DOMAIN, b"r_a", 1), key_of("r_a"));
        assert_ne!(key(CONTENT_DOMAIN, b"r_a", 0), key_of("r_a"));
        assert_eq!(mix(0), 0);
        assert_eq!(
            key_of("").0,
            mix((FNV_OFFSET ^ 0x49).wrapping_mul(FNV_PRIME))
        );
    }
}
