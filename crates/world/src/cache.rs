//! The encoded cache's admission (Workspace stage 019; contract 05 D05.5; architecture RP.R4):
//! S3-FIFO, which admits by frequency as well as recency, so one fly-through of new places does
//! not evict the home region.
//!
//! Three queues (Yang et al., SOSP 2023): new entries enter a small FIFO of a tenth of the
//! capacity; an entry leaving it that was read again since it entered moves to the main FIFO,
//! others leave and are remembered in a ghost queue (keys only), from which a re-insertion goes
//! straight to main. Main is a FIFO with reinsertion: an entry at its tail that was read since it
//! passed last goes round again with one read fewer (counts saturate at three). A scan of
//! one-time reads passes through the small queue only.
//!
//! The policy holds the entries' values (here the encoded bytes of products); stage 020's package
//! store backs them with files. Sizes are in bytes and the capacity is fixed.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;

/// Reads counted per entry at most.
const MAX_FREQ: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queue {
    Small,
    Main,
}

#[derive(Clone, Debug)]
struct Entry<V> {
    value: V,
    bytes: usize,
    freq: u8,
    queue: Queue,
}

/// Counters since the cache was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub inserted: u64,
    /// Inserted straight into main because the ghost queue remembered the key.
    pub from_ghost: u64,
    /// Moved from small to main.
    pub promoted: u64,
    pub evicted: u64,
    pub evicted_bytes: u64,
    /// Entries larger than the whole capacity: not admitted.
    pub refused: u64,
}

/// An S3-FIFO cache of `V` by `K`, within a byte capacity.
#[derive(Clone, Debug)]
pub struct S3Fifo<K, V> {
    entries: HashMap<K, Entry<V>>,
    small: VecDeque<K>,
    main: VecDeque<K>,
    ghost: VecDeque<K>,
    ghost_set: HashSet<K>,
    capacity: usize,
    small_bytes: usize,
    main_bytes: usize,
    pub stats: CacheStats,
}

impl<K: Copy + Eq + Hash, V> S3Fifo<K, V> {
    pub fn new(capacity: usize) -> S3Fifo<K, V> {
        S3Fifo {
            entries: HashMap::new(),
            small: VecDeque::new(),
            main: VecDeque::new(),
            ghost: VecDeque::new(),
            ghost_set: HashSet::new(),
            capacity,
            small_bytes: 0,
            main_bytes: 0,
            stats: CacheStats::default(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        self.small_bytes + self.main_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Reads `key`: a hit counts towards keeping it.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        match self.entries.get_mut(key) {
            Some(e) => {
                e.freq = (e.freq + 1).min(MAX_FREQ);
                self.stats.hits += 1;
                Some(&e.value)
            }
            None => {
                self.stats.misses += 1;
                None
            }
        }
    }

    /// Looks without counting a read.
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|e| &e.value)
    }

    /// Keeps `value` of `bytes` under `key` (replacing what it held), evicting as the policy says.
    /// Whether it was admitted.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) -> bool {
        if bytes > self.capacity {
            self.stats.refused += 1;
            return false;
        }
        if let Some(e) = self.entries.get_mut(&key) {
            let held = match e.queue {
                Queue::Small => &mut self.small_bytes,
                Queue::Main => &mut self.main_bytes,
            };
            *held -= e.bytes;
            *held += bytes;
            e.value = value;
            e.bytes = bytes;
        } else {
            let queue = if self.ghost_set.remove(&key) {
                self.ghost.retain(|k| *k != key);
                self.stats.from_ghost += 1;
                self.main.push_back(key);
                self.main_bytes += bytes;
                Queue::Main
            } else {
                self.small.push_back(key);
                self.small_bytes += bytes;
                Queue::Small
            };
            self.entries.insert(
                key,
                Entry {
                    value,
                    bytes,
                    freq: 0,
                    queue,
                },
            );
            self.stats.inserted += 1;
        }
        while self.bytes() > self.capacity {
            if !self.evict() {
                break;
            }
        }
        true
    }

    /// Removes `key` (its source was edited, say).
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let e = self.entries.remove(key)?;
        match e.queue {
            Queue::Small => {
                self.small.retain(|k| k != key);
                self.small_bytes -= e.bytes;
            }
            Queue::Main => {
                self.main.retain(|k| k != key);
                self.main_bytes -= e.bytes;
            }
        }
        Some(e.value)
    }

    /// One eviction step: from small while it holds a tenth or more (or main is empty), else from
    /// main. Whether anything moved or left.
    fn evict(&mut self) -> bool {
        if self.small_bytes >= self.capacity / 10 || self.main.is_empty() {
            self.evict_small()
        } else {
            self.evict_main()
        }
    }

    fn evict_small(&mut self) -> bool {
        let Some(key) = self.small.pop_front() else {
            return self.evict_main();
        };
        let Some(e) = self.entries.get_mut(&key) else {
            return true;
        };
        self.small_bytes -= e.bytes;
        if e.freq > 0 {
            e.freq = 0;
            e.queue = Queue::Main;
            self.main_bytes += e.bytes;
            self.main.push_back(key);
            self.stats.promoted += 1;
        } else {
            let bytes = e.bytes;
            self.entries.remove(&key);
            self.stats.evicted += 1;
            self.stats.evicted_bytes += bytes as u64;
            self.remember(key);
        }
        true
    }

    fn evict_main(&mut self) -> bool {
        // Each pass lowers a count, so this ends within MAX_FREQ + 1 rounds of main.
        while let Some(key) = self.main.pop_front() {
            let Some(e) = self.entries.get_mut(&key) else {
                continue;
            };
            if e.freq > 0 {
                e.freq -= 1;
                self.main.push_back(key);
                continue;
            }
            let bytes = e.bytes;
            self.entries.remove(&key);
            self.main_bytes -= bytes;
            self.stats.evicted += 1;
            self.stats.evicted_bytes += bytes as u64;
            return true;
        }
        false
    }

    /// Remembers an evicted key, keeping about as many ghosts as entries.
    fn remember(&mut self, key: K) {
        if self.ghost_set.insert(key) {
            self.ghost.push_back(key);
        }
        let limit = self.entries.len().max(64);
        while self.ghost.len() > limit {
            if let Some(old) = self.ghost.pop_front() {
                self.ghost_set.remove(&old);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fly_through_does_not_evict_the_home_region() {
        // The home region: 50 tiles of 10 units read often. Capacity 1000 units.
        let mut c: S3Fifo<u32, ()> = S3Fifo::new(1000);
        for round in 0..4 {
            for k in 0..50 {
                if c.get(&k).is_none() {
                    assert!(c.insert(k, (), 10), "round {round}");
                }
            }
        }
        assert!((0..50).all(|k| c.contains(&k)));
        // A fly-through: 2,000 new tiles, each read once.
        for k in 1000..3000 {
            if c.get(&k).is_none() {
                c.insert(k, (), 10);
            }
        }
        let kept = (0..50).filter(|k| c.contains(k)).count();
        assert_eq!(kept, 50, "the home region stays");
        assert!(c.bytes() <= c.capacity());
        assert!(c.stats.evicted >= 1900);
    }

    #[test]
    fn plain_recency_would_have_evicted_it() {
        // The same trace through a FIFO of the same capacity keeps none of the home region: what
        // S3-FIFO's frequency admission buys.
        let mut fifo: VecDeque<u32> = VecDeque::new();
        let mut held: HashSet<u32> = HashSet::new();
        let mut put = |k: u32| {
            if held.insert(k) {
                fifo.push_back(k);
                while fifo.len() > 100 {
                    if let Some(o) = fifo.pop_front() {
                        held.remove(&o);
                    }
                }
            }
        };
        for _ in 0..4 {
            (0..50).for_each(&mut put);
        }
        (1000..3000).for_each(&mut put);
        assert!((0..50).all(|k| !held.contains(&k)));
    }

    #[test]
    fn a_key_remembered_by_the_ghost_queue_returns_to_main() {
        let mut c: S3Fifo<u32, u32> = S3Fifo::new(100);
        for k in 0..20 {
            c.insert(k, k, 10);
        }
        assert!(!c.contains(&0), "evicted from small, read never");
        c.insert(0, 0, 10);
        assert_eq!(c.stats.from_ghost, 1);
        assert_eq!(c.peek(&0), Some(&0));
        assert!(c.bytes() <= 100);
    }

    #[test]
    fn replacing_and_removing_keep_the_byte_count() {
        let mut c: S3Fifo<u32, u32> = S3Fifo::new(100);
        c.insert(1, 1, 30);
        c.insert(1, 2, 50);
        assert_eq!(c.bytes(), 50);
        assert_eq!(c.remove(&1), Some(2));
        assert_eq!(c.bytes(), 0);
        assert!(!c.insert(2, 2, 101), "larger than the capacity");
        assert!(c.is_empty());
    }
}
