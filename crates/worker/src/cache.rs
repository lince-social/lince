//! A worker's cache (M8.R4, D10.3): products kept under the hash of what made them, within a cap
//! of bytes, the least recently used given up first.
//!
//! **Never a second document head** (R0441). An entry is a product of inputs, keyed by their
//! hash; it is not a source, holds no revision of a document and is never written back to one.
//! A consumer asks for a product by the key of the inputs it holds now; losing the cache costs
//! only the time to make the product again.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The BLAKE3 hash of a product's inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key([u8; 32]);

impl Key {
    /// The key of `parts` in order (each length-prefixed, so no two lists share a key).
    pub fn of(parts: &[&[u8]]) -> Key {
        let mut hasher = blake3::Hasher::new();
        for part in parts {
            hasher.update(&(part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        Key(*hasher.finalize().as_bytes())
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// What the cache did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    /// Products larger than the whole cap, not kept.
    pub refused: u64,
}

#[derive(Debug)]
struct Entry {
    value: Arc<[u8]>,
    used: u64,
}

/// Products under their inputs' key, within `cap` bytes.
#[derive(Debug)]
pub struct WorkerCache {
    cap: u64,
    held: u64,
    clock: u64,
    entries: HashMap<Key, Entry>,
    /// Entries by last use, oldest first.
    order: BTreeMap<u64, Key>,
    stats: CacheStats,
}

impl WorkerCache {
    pub fn new(cap: u64) -> WorkerCache {
        WorkerCache {
            cap,
            held: 0,
            clock: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
            stats: CacheStats::default(),
        }
    }

    /// The product under `key`, if kept.
    pub fn get(&mut self, key: &Key) -> Option<Arc<[u8]>> {
        let Some(entry) = self.entries.get_mut(key) else {
            self.stats.misses += 1;
            return None;
        };
        self.order.remove(&entry.used);
        self.clock += 1;
        entry.used = self.clock;
        self.order.insert(self.clock, *key);
        self.stats.hits += 1;
        Some(Arc::clone(&entry.value))
    }

    /// Keeps `value` under `key`, giving up the least recently used products to stay within the
    /// cap; false when `value` alone is larger than the cap.
    pub fn put(&mut self, key: Key, value: Arc<[u8]>) -> bool {
        let size = value.len() as u64;
        if size > self.cap {
            self.stats.refused += 1;
            return false;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.order.remove(&old.used);
            self.held -= old.value.len() as u64;
        }
        while self.held + size > self.cap {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some(gone) = self.entries.remove(&oldest) {
                self.held -= gone.value.len() as u64;
                self.stats.evictions += 1;
            }
        }
        self.clock += 1;
        self.order.insert(self.clock, key);
        self.entries.insert(
            key,
            Entry {
                value,
                used: self.clock,
            },
        );
        self.held += size;
        true
    }

    /// Bytes held.
    pub fn held(&self) -> u64 {
        self.held
    }

    pub fn cap(&self) -> u64 {
        self.cap
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn stats(&self) -> CacheStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(n: usize) -> Arc<[u8]> {
        Arc::from(vec![7u8; n])
    }

    #[test]
    fn the_cache_stays_within_its_cap_and_gives_up_the_least_recently_used() {
        let mut cache = WorkerCache::new(100);
        let (a, b, c) = (
            Key::of(&[b"a".as_slice()]),
            Key::of(&[b"b".as_slice()]),
            Key::of(&[b"c".as_slice()]),
        );
        assert!(cache.put(a, bytes(40)));
        assert!(cache.put(b, bytes(40)));
        assert!(cache.get(&a).is_some(), "a is now the most recent");
        assert!(cache.put(c, bytes(40)));
        assert!(cache.get(&b).is_none(), "b was given up");
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&c).is_some());
        assert_eq!(cache.held(), 80);
        assert!(!cache.put(Key::of(&[b"huge".as_slice()]), bytes(101)));
        assert_eq!(
            cache.stats(),
            CacheStats {
                hits: 3,
                misses: 1,
                evictions: 1,
                refused: 1
            }
        );
    }

    #[test]
    fn keys_do_not_collide_across_part_boundaries() {
        assert_ne!(
            Key::of(&[b"ab".as_slice(), b"c".as_slice()]),
            Key::of(&[b"a".as_slice(), b"bc".as_slice()])
        );
        assert_eq!(
            Key::of(&[b"ab".as_slice(), b"c".as_slice()]),
            Key::of(&[b"ab".as_slice(), b"c".as_slice()])
        );
    }
}
