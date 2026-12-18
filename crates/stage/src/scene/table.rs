//! Mutable tables: one copy each, updated by staged copies (design: `04c` C2.1, C2.3).
//!
//! ```text
//! write(table, slot, value):  table.shadow[slot] = value; table.dirty.add(slot)      // Stage, any time
//! flush(table, frame):        for r in table.dirty: p = staging.alloc(r.len · size);  // compose step 9
//!                                 memcpy(p, &table.shadow[r]); copies.push(p → r)
//!                             table.dirty.clear()
//! record(frame):              one vkCmdCopyBuffer per table with its regions, before the first pass
//! ```
//!
//! The shadow is the Stage's authority. Its changes reach the GPU buffer by staged copies, or —
//! when the buffer is mapped (device-local and host-visible memory, as on an integrated GPU) and
//! no submitted frame can read it — by writing them straight into the mapping before the frame is
//! submitted ([`Table::flush_into`], render's DR-57: a deviation from invariant G3, which assumed a
//! copy is cheap). Cost is O(changed bytes): at most eight regions per table per frame.
//!
//! The fallback named by the design, should a buffer copy prove too slow (`04d` §7 P0: "buffer
//! copy > 0.1 ms → property ring"), replaces only [`Table::flush`] and the copy command: callers
//! use `write`, `alloc`, `free` and `flush` and never see how the bytes reach the GPU.

use crate::gpu::bindings::TableId;
use crate::gpu::{CopyRegion, GpuResult, StagingSlice};
use bytemuck::Pod;
use std::collections::VecDeque;
use std::ops::ControlFlow;

/// At most this many disjoint dirty ranges per table.
pub const MAX_DIRTY_RANGES: usize = 8;
/// Ranges closer than this many slots are merged.
pub const MERGE_GAP: u32 = 64;

/// Up to eight disjoint, sorted slot ranges `[start, end)`.
///
/// Invariants: ranges are sorted by start; consecutive ranges are at least `MERGE_GAP` slots
/// apart, except where the cap of eight forced the two closest to merge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirtyRanges {
    r: [(u32, u32); MAX_DIRTY_RANGES],
    n: usize,
    /// Index of the range touched last: sequential writes extend it without a search.
    hint: usize,
}

impl DirtyRanges {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    #[inline]
    pub fn clear(&mut self) {
        self.n = 0;
        self.hint = 0;
    }

    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.r[..self.n]
    }

    /// Total slots covered.
    pub fn slots(&self) -> u32 {
        self.ranges().iter().map(|(s, e)| e - s).sum()
    }

    /// Marks one slot.
    #[inline]
    pub fn add(&mut self, slot: u32) {
        if self.n > 0 {
            let (s, e) = self.r[self.hint];
            if slot >= s && slot < e {
                return;
            }
            if slot == e
                && (self.hint + 1 == self.n || self.r[self.hint + 1].0 >= slot + 1 + MERGE_GAP)
            {
                self.r[self.hint].1 = e + 1;
                return;
            }
        }
        self.add_range(slot, slot + 1);
    }

    /// A sequence of single writes in ascending order. At capacity the
    /// first slot can force an early merge, so preserve that decision before
    /// coalescing the rest. Extending an existing range cannot force a ninth.
    #[inline]
    fn add_sequence(&mut self, start: u32, end: u32) {
        if start < end {
            if self.n == MAX_DIRTY_RANGES {
                self.add(start);
            }
            self.add_range(start, end);
        }
    }

    /// Marks `[a, b)`.
    pub fn add_range(&mut self, a: u32, b: u32) {
        if b <= a {
            return;
        }
        let (mut lo, mut hi) = (a, b);
        let mut tmp = [(0u32, 0u32); MAX_DIRTY_RANGES + 1];
        let mut n = 0;
        let mut placed: Option<usize> = None;
        for &(s, e) in &self.r[..self.n] {
            if e.saturating_add(MERGE_GAP) <= lo {
                tmp[n] = (s, e);
                n += 1;
            } else if hi.saturating_add(MERGE_GAP) <= s {
                if placed.is_none() {
                    tmp[n] = (lo, hi);
                    placed = Some(n);
                    n += 1;
                }
                tmp[n] = (s, e);
                n += 1;
            } else {
                lo = lo.min(s);
                hi = hi.max(e);
            }
        }
        let mut at = match placed {
            Some(i) => i,
            None => {
                tmp[n] = (lo, hi);
                n += 1;
                n - 1
            }
        };
        if n > MAX_DIRTY_RANGES {
            let mut best = 0;
            let mut best_gap = u32::MAX;
            for k in 0..n - 1 {
                let gap = tmp[k + 1].0 - tmp[k].1;
                if gap < best_gap {
                    best_gap = gap;
                    best = k;
                }
            }
            tmp[best].1 = tmp[best + 1].1;
            for k in best + 1..n - 1 {
                tmp[k] = tmp[k + 1];
            }
            n -= 1;
            if at > best {
                at -= 1;
            }
        }
        self.r[..n].copy_from_slice(&tmp[..n]);
        self.n = n;
        self.hint = at;
    }
}

/// Where a flushed table's bytes go. The staging ring implements it; tests use a `Vec`.
pub trait StagingSink {
    /// Reserves `len` bytes of transient frame storage; returns their offset and the bytes.
    fn alloc_bytes(&mut self, len: u32, align: u32) -> GpuResult<(u32, &mut [u8])>;

    /// Copies `data` into transient frame storage and returns its offset there.
    #[inline]
    fn push_bytes(&mut self, data: &[u8], align: u32) -> GpuResult<u32> {
        let (off, dst) = self.alloc_bytes(data.len() as u32, align)?;
        dst.copy_from_slice(data);
        Ok(off)
    }
}

impl StagingSink for StagingSlice<'_> {
    #[inline]
    fn alloc_bytes(&mut self, len: u32, align: u32) -> GpuResult<(u32, &mut [u8])> {
        self.alloc(len, align)
    }
}

/// A `Vec`-backed sink for tests and components.
#[derive(Debug, Default)]
pub struct VecSink(pub Vec<u8>);

impl StagingSink for VecSink {
    fn alloc_bytes(&mut self, len: u32, align: u32) -> GpuResult<(u32, &mut [u8])> {
        while !self.0.len().is_multiple_of(align.max(1) as usize) {
            self.0.push(0);
        }
        let off = self.0.len();
        self.0.resize(off + len as usize, 0);
        Ok((off as u32, &mut self.0[off..]))
    }
}

/// Copy regions of one table for one frame.
#[derive(Clone, Copy, Debug)]
pub struct Regions {
    r: [CopyRegion; MAX_DIRTY_RANGES],
    n: usize,
}

impl Default for Regions {
    fn default() -> Self {
        Regions {
            r: [CopyRegion {
                src: 0,
                dst: 0,
                len: 0,
            }; MAX_DIRTY_RANGES],
            n: 0,
        }
    }
}

impl Regions {
    pub fn as_slice(&self) -> &[CopyRegion] {
        &self.r[..self.n]
    }

    pub fn bytes(&self) -> u64 {
        self.as_slice().iter().map(|r| r.len as u64).sum()
    }
}

/// One mutable table.
#[derive(Debug)]
pub struct Table<T: Pod> {
    id: TableId,
    /// CPU copy, the Stage's authority.
    shadow: Vec<T>,
    fill: T,
    dirty: DirtyRanges,
    /// Slots below this are handed out by `alloc`; slots at or above it are addressed directly
    /// by their owner (C2.3 "Inner and clip slots": the fixed boundary).
    alloc_limit: u32,
    /// First slot `alloc` may hand out (slot 0 is "none" in some tables).
    alloc_base: u32,
    next: u32,
    free: Vec<u32>,
    /// Freed slots, reusable once the frame with that serial has completed (invariant G5).
    retire: VecDeque<(u64, u32)>,
}

impl<T: Pod> Table<T> {
    /// `fill` is the value of never-written slots. `alloc` hands out slots in
    /// `[alloc_base, alloc_limit)`.
    pub fn new(id: TableId, fill: T, alloc_base: u32, alloc_limit: u32) -> Self {
        Table {
            id,
            shadow: Vec::new(),
            fill,
            dirty: DirtyRanges::default(),
            alloc_limit,
            alloc_base,
            next: alloc_base,
            free: Vec::new(),
            retire: VecDeque::new(),
        }
    }

    pub fn id(&self) -> TableId {
        self.id
    }

    /// Number of slots the shadow holds (highest written slot + 1).
    #[inline]
    pub fn len(&self) -> u32 {
        self.shadow.len() as u32
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.shadow.is_empty()
    }

    /// Bytes the GPU buffer must hold.
    pub fn required_bytes(&self) -> u64 {
        self.shadow.len() as u64 * size_of::<T>() as u64
    }

    /// Reads the shadow. Never-written slots read as the fill value.
    #[inline]
    pub fn get(&self, slot: u32) -> T {
        self.shadow.get(slot as usize).copied().unwrap_or(self.fill)
    }

    /// Reserves shadow capacity so that writes up to `slots` do not reallocate.
    pub fn reserve(&mut self, slots: u32) {
        self.shadow
            .reserve((slots as usize).saturating_sub(self.shadow.len()));
    }

    /// `table.shadow[slot] = value; table.dirty.add(slot)`.
    #[inline]
    pub fn write(&mut self, slot: u32, value: T) {
        let i = slot as usize;
        if i >= self.shadow.len() {
            let old = self.shadow.len() as u32;
            self.shadow.resize(i + 1, self.fill);
            self.dirty.add_range(old, slot + 1);
        }
        self.shadow[i] = value;
        self.dirty.add(slot);
    }

    /// Update a contiguous run in place. The callback writes a slot only when
    /// returning Continue(true). Skips keep their previous contents and dirty
    /// state. Stop before the first break or absent slot.
    /// Returns the number of consumed slots and the number actually written.
    #[inline(always)]
    pub(crate) fn update_run(
        &mut self,
        first: u32,
        count: usize,
        mut update: impl FnMut(u32, &mut T) -> ControlFlow<(), bool>,
    ) -> (usize, u32) {
        let Some(slots) = self.shadow.get_mut(first as usize..) else {
            return (0, 0);
        };
        let len = slots.len().min(count);
        let mut start = first;
        let mut at = first;
        let mut changed = 0;
        for slot in &mut slots[..len] {
            match update(at, slot) {
                ControlFlow::Break(()) => break,
                ControlFlow::Continue(false) => {
                    self.dirty.add_sequence(start, at);
                    start = at + 1;
                }
                ControlFlow::Continue(true) => changed += 1,
            }
            at += 1;
        }
        self.dirty.add_sequence(start, at);
        ((at - first) as usize, changed)
    }

    /// Takes a free slot from the Stage's region.
    pub fn alloc(&mut self) -> Option<u32> {
        if let Some(s) = self.free.pop() {
            return Some(s);
        }
        if self.next < self.alloc_limit {
            self.next += 1;
            return Some(self.next - 1);
        }
        None
    }

    /// Frees a slot. `last_frame` is the serial of the newest frame that may still read it.
    pub fn free(&mut self, slot: u32, last_frame: u64) {
        self.retire.push_back((last_frame, slot));
    }

    /// Every frame up to `completed` has finished: its freed slots become reusable.
    pub fn reclaim(&mut self, completed: u64) {
        while let Some(&(serial, slot)) = self.retire.front() {
            if serial > completed {
                break;
            }
            self.retire.pop_front();
            if slot >= self.alloc_base && slot < self.alloc_limit {
                self.free.push(slot);
            }
        }
    }

    /// After the GPU buffer was replaced: everything must be copied again.
    pub fn mark_all_dirty(&mut self) {
        self.dirty.clear();
        self.dirty.add_range(0, self.shadow.len() as u32);
    }

    pub fn dirty(&self) -> &DirtyRanges {
        &self.dirty
    }

    /// Writes every dirty range straight into the table's own memory `dst` (its whole buffer, at
    /// least [`Table::required_bytes`] long) and returns the slots written: the path of a table
    /// whose buffer is mapped while no submitted frame can read it (render's DR-57). O(changed
    /// bytes). `None`, with nothing written, when `dst` is too short.
    pub fn flush_into(&mut self, dst: &mut [u8]) -> Option<u32> {
        let size = size_of::<T>();
        if dst.len() < self.shadow.len() * size {
            return None;
        }
        let mut slots = 0;
        for &(s, e) in self.dirty.ranges() {
            let bytes = bytemuck::cast_slice::<T, u8>(&self.shadow[s as usize..e as usize]);
            dst[s as usize * size..e as usize * size].copy_from_slice(bytes);
            slots += e - s;
        }
        self.dirty.clear();
        Some(slots)
    }

    /// Writes the whole table into its own memory `dst` (its whole buffer, just made or never
    /// written): the shadow, then the fill value in every slot past it. A buffer's new memory
    /// holds whatever it held before, and the shaders read slots past the last one written (a
    /// font instance's exact cell in a context that has not prepared it yet), so they must read
    /// the fill value there, never stale bytes. Returns the slots written; `None`, with nothing
    /// written, when `dst` is shorter than the shadow.
    pub fn flush_whole_into(&mut self, dst: &mut [u8]) -> Option<u32> {
        let size = size_of::<T>();
        let len = self.shadow.len() * size;
        if dst.len() < len {
            return None;
        }
        dst[..len].copy_from_slice(bytemuck::cast_slice::<T, u8>(&self.shadow));
        let slots = dst.len() / size;
        for slot in dst[len..slots * size].chunks_exact_mut(size) {
            slot.copy_from_slice(bytemuck::bytes_of(&self.fill));
        }
        self.dirty.clear();
        Some(slots as u32)
    }

    /// [`Table::flush_whole_into`] by a staged copy: the shadow and the fill value up to `bytes`,
    /// the size of the table's buffer, as one region.
    pub fn flush_whole(&mut self, sink: &mut impl StagingSink, bytes: u64) -> GpuResult<Regions> {
        let size = size_of::<T>();
        let slots = (bytes as usize / size).max(self.shadow.len());
        let mut out = Regions::default();
        if slots > 0 {
            let (src, dst) = sink.alloc_bytes((slots * size) as u32, 16)?;
            let len = self.shadow.len() * size;
            dst[..len].copy_from_slice(bytemuck::cast_slice::<T, u8>(&self.shadow));
            for slot in dst[len..].chunks_exact_mut(size) {
                slot.copy_from_slice(bytemuck::bytes_of(&self.fill));
            }
            out.r[0] = CopyRegion {
                src,
                dst: 0,
                len: (slots * size) as u32,
            };
            out.n = 1;
        }
        self.dirty.clear();
        Ok(out)
    }

    /// Stages every dirty range and returns the copy regions for this frame. O(changed bytes).
    pub fn flush(&mut self, sink: &mut impl StagingSink) -> GpuResult<Regions> {
        let mut out = Regions::default();
        let size = size_of::<T>();
        for &(s, e) in self.dirty.ranges() {
            let bytes = bytemuck::cast_slice::<T, u8>(&self.shadow[s as usize..e as usize]);
            let src = sink.push_bytes(bytes, 16)?;
            out.r[out.n] = CopyRegion {
                src,
                dst: s as u64 * size as u64,
                len: bytes.len() as u32,
            };
            out.n += 1;
        }
        self.dirty.clear();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_invariants(d: &DirtyRanges) {
        let r = d.ranges();
        assert!(r.len() <= MAX_DIRTY_RANGES);
        for w in r.windows(2) {
            assert!(w[0].1 < w[1].0, "sorted and disjoint: {r:?}");
        }
        for &(s, e) in r {
            assert!(s < e);
        }
    }

    #[test]
    fn a_direct_flush_writes_the_dirty_slots_in_place_and_clears_them() {
        let mut t: Table<u32> = Table::new(TableId::Curves, 0, 0, 0);
        t.write(200, 9);
        let mut dst = vec![0xAAu8; t.required_bytes() as usize];
        assert_eq!(
            t.flush_into(&mut dst),
            Some(201),
            "the growth: every slot up to 200, filled"
        );
        dst.fill(0xAA);
        t.write(2, 7);
        t.write(199, 5);
        assert_eq!(
            t.flush_into(&mut dst),
            Some(2),
            "two far apart ranges, one slot each"
        );
        let words: &[u32] = bytemuck::cast_slice(&dst);
        assert_eq!((words[2], words[199]), (7, 5));
        assert_eq!(
            (words[0], words[100], words[200]),
            (0xAAAA_AAAA, 0xAAAA_AAAA, 0xAAAA_AAAA),
            "slots not written since the last flush keep what the buffer held"
        );
        assert!(t.dirty().is_empty());
        t.write(3, 1);
        assert_eq!(
            t.flush_into(&mut dst[..8]),
            None,
            "too short: nothing written"
        );
        assert!(!t.dirty().is_empty(), "still dirty");
    }

    #[test]
    fn contiguous_updates_match_single_writes_with_gaps_breaks_and_full_ranges() {
        fn initial() -> Table<u32> {
            let mut t = Table::new(TableId::Curves, 3, 0, 0);
            t.write(2000, 4);
            t.dirty.clear();
            for k in 0..8 {
                t.write(k * 250, 20);
            }
            t
        }
        for (first, stop) in [
            (0u32, 0u32),
            (1, 500),
            (100, 999),
            (1700, 2100),
            (2300, 2400),
        ] {
            let mut expected = initial();
            let mut grouped = initial();
            let end = stop.min(expected.len()).max(first);
            let mut changed = 0;
            for k in first..end {
                if k % 400 < 300 {
                    expected.write(k, expected.get(k) + 1);
                    changed += 1;
                }
            }
            let actual = grouped.update_run(first, 2500, |k, slot| {
                if k == stop {
                    ControlFlow::Break(())
                } else if k % 400 < 300 {
                    *slot += 1;
                    ControlFlow::Continue(true)
                } else {
                    ControlFlow::Continue(false)
                }
            });
            assert_eq!(actual, ((end - first) as usize, changed));
            assert_eq!(grouped.shadow, expected.shadow);
            assert_eq!(grouped.dirty.ranges(), expected.dirty.ranges());
        }
    }

    #[test]
    fn sequential_writes_make_one_range() {
        let mut d = DirtyRanges::default();
        for s in 0..1000 {
            d.add(s);
        }
        assert_eq!(d.ranges(), &[(0, 1000)]);
    }

    #[test]
    fn close_ranges_merge_and_far_ranges_stay() {
        let mut d = DirtyRanges::default();
        d.add(10);
        d.add(10 + 63);
        assert_eq!(d.ranges(), &[(10, 74)]);
        d.add(74 + 64);
        assert_eq!(d.ranges(), &[(10, 74), (138, 139)]);
        d.add(100);
        assert_eq!(d.ranges(), &[(10, 139)]);
        check_invariants(&d);
    }

    #[test]
    fn never_more_than_eight_ranges() {
        let mut d = DirtyRanges::default();
        for k in 0..20u32 {
            d.add(k * 1000);
            check_invariants(&d);
        }
        assert_eq!(d.ranges().len(), MAX_DIRTY_RANGES);
        for k in 0..20u32 {
            assert!(
                d.ranges()
                    .iter()
                    .any(|&(s, e)| k * 1000 >= s && k * 1000 < e)
            );
        }
    }

    #[test]
    fn every_marked_slot_is_covered_random() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _round in 0..50 {
            let mut d = DirtyRanges::default();
            let mut marked = vec![false; 4096];
            for _ in 0..(next() % 60) {
                let a = (next() % 4000) as u32;
                let len = 1 + (next() % 40) as u32;
                if next() % 3 == 0 {
                    d.add(a);
                    marked[a as usize] = true;
                } else {
                    d.add_range(a, a + len);
                    for s in a..a + len {
                        marked[s as usize] = true;
                    }
                }
                check_invariants(&d);
            }
            for (s, &m) in marked.iter().enumerate() {
                if m {
                    assert!(
                        d.ranges()
                            .iter()
                            .any(|&(a, b)| (s as u32) >= a && (s as u32) < b),
                        "slot {s} lost"
                    );
                }
            }
        }
    }

    #[test]
    fn write_then_flush_stages_exactly_the_changed_bytes() {
        let mut t: Table<u32> = Table::new(TableId::ExactBase, u32::MAX, 0, 1024);
        for s in 0..100 {
            t.write(s, s * 2);
        }
        let mut sink = VecSink::default();
        let regions = t.flush(&mut sink).unwrap();
        assert_eq!(regions.as_slice().len(), 1);
        assert_eq!(regions.bytes(), 400);
        assert!(t.dirty().is_empty());

        t.write(40, 7);
        t.write(41, 8);
        let regions = t.flush(&mut sink).unwrap();
        let r = regions.as_slice();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].dst, r[0].len), (160, 8));
        let staged = &sink.0[r[0].src as usize..r[0].src as usize + 8];
        assert_eq!(bytemuck::cast_slice::<u8, u32>(staged), &[7, 8]);

        let before = sink.0.len();
        assert_eq!(t.flush(&mut sink).unwrap().as_slice().len(), 0);
        assert_eq!(sink.0.len(), before);
    }

    #[test]
    fn growth_fills_and_stages_the_gap() {
        let mut t: Table<u32> = Table::new(TableId::ExactBase, u32::MAX, 0, 1024);
        t.write(2, 5);
        assert_eq!(t.len(), 3);
        assert_eq!(
            (t.get(0), t.get(1), t.get(2), t.get(99)),
            (u32::MAX, u32::MAX, 5, u32::MAX)
        );
        let mut sink = VecSink::default();
        let regions = t.flush(&mut sink).unwrap();
        assert_eq!(
            regions.bytes(),
            12,
            "the fill values of slots 0 and 1 must reach the GPU"
        );
    }

    #[test]
    fn a_whole_flush_fills_the_buffer_past_the_shadow() {
        // A buffer just made holds stale bytes; after its first flush every slot past the last
        // one written reads the fill value (NONE for the exact cells), staged or written in place.
        fn words(b: &[u8]) -> Vec<u32> {
            b.chunks_exact(4)
                .map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
                .collect()
        }
        let mut t: Table<u32> = Table::new(TableId::ExactBase, u32::MAX, 0, 1024);
        t.write(1, 7);
        let mut sink = VecSink::default();
        let regions = t.flush_whole(&mut sink, 64).unwrap();
        let r = regions.as_slice();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].dst, r[0].len), (0, 64));
        let staged = words(&sink.0[r[0].src as usize..][..64]);
        assert_eq!(&staged[..2], &[u32::MAX, 7]);
        assert!(staged[2..].iter().all(|&v| v == u32::MAX));
        assert!(t.dirty().is_empty());

        let mut buffer = vec![0xAB_u8; 64];
        t.write(3, 9);
        assert_eq!(t.flush_whole_into(&mut buffer), Some(16));
        let cells = words(&buffer);
        assert_eq!(&cells[..4], &[u32::MAX, 7, u32::MAX, 9]);
        assert!(
            cells[4..].iter().all(|&v| v == u32::MAX),
            "stale bytes left: {cells:x?}"
        );
        assert!(t.dirty().is_empty());
        assert_eq!(
            t.flush_whole_into(&mut [0_u8; 8]),
            None,
            "a buffer shorter than the shadow"
        );

        // A never-written table still fills its whole buffer.
        let mut empty: Table<u32> = Table::new(TableId::ExactBase, u32::MAX, 0, 1024);
        let mut sink = VecSink::default();
        let regions = empty.flush_whole(&mut sink, 1024).unwrap();
        assert_eq!(regions.bytes(), 1024);
        let staged = words(&sink.0[regions.as_slice()[0].src as usize..][..1024]);
        assert!(staged.iter().all(|&v| v == u32::MAX));
    }

    #[test]
    fn freed_slots_wait_for_their_frame() {
        let mut t: Table<u32> = Table::new(TableId::Clips, 0, 1, 4);
        let a = t.alloc().unwrap();
        let b = t.alloc().unwrap();
        let c = t.alloc().unwrap();
        assert_eq!((a, b, c), (1, 2, 3));
        assert_eq!(t.alloc(), None, "region exhausted");
        t.free(b, 10);
        assert_eq!(t.alloc(), None, "frame 10 has not completed");
        t.reclaim(9);
        assert_eq!(t.alloc(), None);
        t.reclaim(10);
        assert_eq!(t.alloc(), Some(2));
    }

    #[test]
    fn mark_all_dirty_covers_the_whole_shadow() {
        let mut t: Table<u32> = Table::new(TableId::Roots, 0, 0, 16);
        for s in 0..300 {
            t.write(s, s);
        }
        let mut sink = VecSink::default();
        t.flush(&mut sink).unwrap();
        t.mark_all_dirty();
        assert_eq!(t.flush(&mut sink).unwrap().bytes(), 1200);
    }
}
