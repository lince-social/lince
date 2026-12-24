use crate::scene::types::BLOCK_PRIMS;
use std::collections::{BTreeMap, BTreeSet};

pub use lince_wire::gpu::ArenaRange;

#[derive(Debug, Default)]
pub struct RangeAlloc {
    by_addr: BTreeMap<(u16, u32), u32>,
    by_size: BTreeSet<(u32, u16, u32)>,
    free_prims: u64,
    blocks: u32,
    capacity: u64,
}

impl RangeAlloc {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_block(&mut self, block: u16) {
        self.add_block_of(block, BLOCK_PRIMS);
    }

    pub fn add_block_of(&mut self, block: u16, prims: u32) {
        let prims = prims.min(BLOCK_PRIMS);
        if prims > 0 {
            self.insert(block, 0, prims);
        }
        self.blocks += 1;
        self.capacity += prims as u64;
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    pub fn free_prims(&self) -> u64 {
        self.free_prims
    }

    pub(crate) fn can_fit(&self, count: u32) -> bool {
        count == 0 || self.by_size.last().is_some_and(|&(len, ..)| len >= count)
    }

    fn insert(&mut self, block: u16, first: u32, count: u32) {
        self.by_addr.insert((block, first), count);
        self.by_size.insert((count, block, first));
        self.free_prims += count as u64;
    }

    fn remove(&mut self, block: u16, first: u32, count: u32) {
        self.by_addr.remove(&(block, first));
        self.by_size.remove(&(count, block, first));
        self.free_prims -= count as u64;
    }

    pub fn alloc(&mut self, count: u32) -> Option<ArenaRange> {
        if count == 0 {
            return Some(ArenaRange::EMPTY);
        }
        let &(len, block, first) = self.by_size.range((count, 0, 0)..).next()?;
        self.remove(block, first, len);
        if len > count {
            self.insert(block, first + count, len - count);
        }
        Some(ArenaRange {
            block,
            first,
            count,
        })
    }

    pub fn free(&mut self, r: ArenaRange) {
        if r.count == 0 {
            return;
        }
        let (mut first, mut count) = (r.first, r.count);
        if let Some((&(b, f), &c)) = self.by_addr.range(..(r.block, r.first)).next_back()
            && b == r.block
            && f + c == r.first
        {
            self.remove(b, f, c);
            first = f;
            count += c;
        }
        if let Some(&c) = self.by_addr.get(&(r.block, r.first + r.count)) {
            self.remove(r.block, r.first + r.count, c);
            count += c;
        }
        self.insert(r.block, first, count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_splits_and_merges_back() {
        let mut a = RangeAlloc::new();
        a.add_block(3);
        let x = a.alloc(100).unwrap();
        let y = a.alloc(50).unwrap();
        let z = a.alloc(25).unwrap();
        assert_eq!((x.block, x.first, x.count), (3, 0, 100));
        assert_eq!((y.first, z.first), (100, 150));
        assert_eq!(a.free_prims(), (BLOCK_PRIMS - 175) as u64);
        a.free(y);
        a.free(x);
        a.free(z);
        assert_eq!(a.free_prims(), BLOCK_PRIMS as u64);
        let whole = a.alloc(BLOCK_PRIMS).unwrap();
        assert_eq!((whole.first, whole.count), (0, BLOCK_PRIMS));
        assert!(a.alloc(1).is_none());
    }

    #[test]
    fn best_fit_prefers_the_smallest_hole() {
        let mut a = RangeAlloc::new();
        a.add_block(0);
        let big = a.alloc(1000).unwrap();
        let _keep1 = a.alloc(10).unwrap();
        let small = a.alloc(40).unwrap();
        let _keep2 = a.alloc(10).unwrap();
        a.free(big);
        a.free(small);
        let got = a.alloc(30).unwrap();
        assert_eq!(
            got.first, small.first,
            "the 40-prim hole, not the 1000-prim one"
        );
    }

    #[test]
    fn ranges_never_overlap_under_churn() {
        let mut a = RangeAlloc::new();
        a.add_block(0);
        a.add_block(1);
        let mut live: Vec<ArenaRange> = Vec::new();
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5000 {
            if next() % 3 != 0 || live.is_empty() {
                if let Some(r) = a.alloc(1 + (next() % 300) as u32) {
                    for o in &live {
                        let disjoint = o.block != r.block
                            || o.first + o.count <= r.first
                            || r.first + r.count <= o.first;
                        assert!(disjoint, "{o:?} overlaps {r:?}");
                    }
                    live.push(r);
                }
            } else {
                let i = (next() % live.len() as u64) as usize;
                a.free(live.swap_remove(i));
            }
        }
        let used: u64 = live.iter().map(|r| r.count as u64).sum();
        assert_eq!(a.free_prims() + used, 2 * BLOCK_PRIMS as u64);
    }

    #[test]
    fn does_not_merge_across_blocks() {
        let mut a = RangeAlloc::new();
        a.add_block(0);
        a.add_block(1);
        assert!(a.alloc(BLOCK_PRIMS + 1).is_none());
        assert!(a.alloc(BLOCK_PRIMS).is_some());
        assert!(a.alloc(BLOCK_PRIMS).is_some());
    }
}
