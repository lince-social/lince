//! Which chunks are on the GPU (`02e` §11.2: "chunks become resident by demand and are evicted
//! least-recently-used under the GPU budget"; C7: uploads under the per-frame budget).
//!
//! The Stage owns the splat arena (a storage buffer of 16-byte records) and the chunk-slot table.
//! This is the bookkeeping: a slot (≤ 65,535, the high half of an order key) and a record range
//! per resident chunk, the uploads to make this frame within a byte budget, and eviction of the
//! least recently used chunks when the arena is full. A chunk is usable by cuts from the frame
//! whose staged copies carry its records (G3); freed ranges are reused only after the frame that
//! last drew them has completed (G5).

use super::format::SplatCloud;
use crate::gpu::SplatChunkGpu;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

/// What a residency keeps on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    /// The chunks' splats, in the splat arena; each resident chunk has a slot.
    Splats,
    /// The chunks' view-dependent colour, in the SH arena: only for chunks whose splats are
    /// resident, only at tier 0 and in rest refinement (DECISIONS.md W-41).
    Colour,
}

/// One chunk to upload this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkUpload {
    pub chunk: u32,
    /// Splats: the chunk's new slot. Colour: unused (the slot is the splats' residency's).
    pub slot: u32,
    /// Bytes of the cloud file to copy ([`SplatCloud::chunk_byte_range`] or
    /// [`SplatCloud::chunk_sh_byte_range`]).
    pub src: Range<usize>,
    /// Destination in the arena, in 16-byte records.
    pub dst_record: u32,
    /// Splats: the slot table row to write. Colour: write `sh_base = dst_record` and `sh_degree`
    /// into the chunk's row instead ([`Residency::colour_patch`]).
    pub row: SplatChunkGpu,
}

#[derive(Clone, Debug)]
struct Entry {
    slot: u32,
    records: Range<u32>,
    last_used: u64,
}

/// The residency of one cloud's chunks in a shared arena.
#[derive(Clone, Debug)]
pub struct Residency {
    stream: Stream,
    evicted: Vec<u32>,
    capacity: u32,
    object: u32,
    resident: HashMap<u32, Entry>,
    free_ranges: Vec<Range<u32>>,
    free_slots: Vec<u32>,
    next_slot: u32,
    wanted: VecDeque<u32>,
    retiring: Vec<(u64, u32, Range<u32>)>,
    pinned: u32,
}

impl Default for Residency {
    /// A residency holding nothing, over an empty arena: what a released cloud keeps (the Stage's
    /// DW-13).
    fn default() -> Residency {
        Residency {
            stream: Stream::Splats,
            evicted: Vec::new(),
            capacity: 0,
            object: 0,
            resident: HashMap::new(),
            free_ranges: Vec::new(),
            free_slots: Vec::new(),
            next_slot: 0,
            wanted: VecDeque::new(),
            retiring: Vec::new(),
            pinned: super::format::NONE,
        }
    }
}

impl Residency {
    /// A residency over an arena of `capacity` records, for the cloud drawn through object slot
    /// `object`. The root chunk is never evicted.
    pub fn new(cloud: &SplatCloud, capacity_records: u32, object: u32) -> Residency {
        Residency::of(Stream::Splats, cloud, capacity_records, object)
    }

    /// The residency of the chunks' view-dependent colour.
    pub fn colour(cloud: &SplatCloud, capacity_records: u32, object: u32) -> Residency {
        Residency::of(Stream::Colour, cloud, capacity_records, object)
    }

    fn of(stream: Stream, cloud: &SplatCloud, capacity_records: u32, object: u32) -> Residency {
        Residency {
            stream,
            evicted: Vec::new(),
            capacity: capacity_records,
            object,
            resident: HashMap::new(),
            free_ranges: std::iter::once(0..capacity_records).collect(),
            free_slots: Vec::new(),
            next_slot: 0,
            wanted: VecDeque::new(),
            retiring: Vec::new(),
            pinned: if stream == Stream::Splats {
                cloud.root()
            } else {
                super::format::NONE
            },
        }
    }

    /// For a colour upload: the chunk's slot (from the splats' residency) and the fields to write
    /// into its row.
    pub fn colour_patch(
        splats: &Residency,
        up: &ChunkUpload,
        cloud: &SplatCloud,
    ) -> Option<(u32, u32, u32)> {
        Some((
            splats.slot(up.chunk)?,
            up.dst_record,
            cloud.chunk(up.chunk).sh_degree,
        ))
    }

    /// Chunks evicted since the last call. For colour: their rows' `sh_base` must be reset to
    /// `NO_SH` in this frame's table update.
    pub fn take_evicted(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.evicted)
    }

    pub fn is_resident(&self, chunk: u32) -> bool {
        self.resident.contains_key(&chunk)
    }

    pub fn slot(&self, chunk: u32) -> Option<u32> {
        self.resident.get(&chunk).map(|e| e.slot)
    }

    pub fn resident_count(&self) -> usize {
        self.resident.len()
    }

    /// Records in use.
    pub fn used_records(&self) -> u32 {
        self.resident
            .values()
            .map(|e| e.records.end - e.records.start)
            .sum()
    }

    /// The chunks of a cut were drawn at `frame`: they are recently used.
    pub fn touch(&mut self, chunks: &[u32], frame: u64) {
        for c in chunks {
            if let Some(e) = self.resident.get_mut(c) {
                e.last_used = frame;
            }
        }
    }

    /// Asks for chunks to be made resident, most wanted first.
    pub fn request(&mut self, chunks: &[u32]) {
        for &c in chunks {
            if !self.resident.contains_key(&c) && !self.wanted.contains(&c) {
                self.wanted.push_back(c);
            }
        }
    }

    /// The uploads of frame `frame`, at most `budget` bytes (the root always fits first). Evicts
    /// chunks unused for `keep_frames` frames when the arena is full.
    pub fn plan(
        &mut self,
        cloud: &SplatCloud,
        budget: usize,
        frame: u64,
        keep_frames: u64,
    ) -> Vec<ChunkUpload> {
        let mut out = Vec::new();
        let mut left = budget;
        if self.pinned != super::format::NONE
            && !self.resident.contains_key(&self.pinned)
            && !self.wanted.contains(&self.pinned)
        {
            self.wanted.push_front(self.pinned);
        }
        while let Some(&chunk) = self.wanted.front() {
            let rec = cloud.chunk(chunk);
            let need = match self.stream {
                Stream::Splats => rec.records(),
                Stream::Colour => rec.sh_records(),
            };
            if self.resident.contains_key(&chunk) || need == 0 {
                self.wanted.pop_front();
                continue;
            }
            let bytes = need as usize * 16;
            if bytes > left && !out.is_empty() {
                break;
            }
            let Some(start) = self.alloc(need, frame, keep_frames) else {
                break;
            };
            let Some(slot) = self.free_slots.pop().or_else(|| {
                (self.next_slot < 0xFFFF).then(|| {
                    self.next_slot += 1;
                    self.next_slot - 1
                })
            }) else {
                self.release_range(start..start + need);
                break;
            };
            self.wanted.pop_front();
            left = left.saturating_sub(bytes);
            self.resident.insert(
                chunk,
                Entry {
                    slot,
                    records: start..start + need,
                    last_used: frame,
                },
            );
            let src = match self.stream {
                Stream::Splats => cloud.chunk_byte_range(chunk),
                Stream::Colour => cloud.chunk_sh_byte_range(chunk),
            };
            out.push(ChunkUpload {
                chunk,
                slot,
                src,
                dst_record: start,
                row: SplatChunkGpu {
                    base: start,
                    blocks: rec.n_blocks,
                    count: rec.n_splats,
                    object: self.object,
                    sh_base: crate::gpu::NO_SH,
                    sh_degree: 0,
                    _pad: [0; 2],
                },
            });
        }
        out
    }

    fn alloc(&mut self, n: u32, frame: u64, keep_frames: u64) -> Option<u32> {
        loop {
            if let Some(i) = self.free_ranges.iter().position(|r| r.end - r.start >= n) {
                let start = self.free_ranges[i].start;
                self.free_ranges[i].start += n;
                if self.free_ranges[i].is_empty() {
                    self.free_ranges.remove(i);
                }
                return Some(start);
            }
            let victim = self
                .resident
                .iter()
                .filter(|(c, e)| **c != self.pinned && e.last_used + keep_frames < frame)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(c, _)| *c)?;
            let e = self.resident.remove(&victim)?;
            self.evicted.push(victim);
            self.retiring
                .push((e.last_used.max(frame), e.slot, e.records));
            if n > self.capacity {
                return None;
            }
        }
    }

    fn release_range(&mut self, r: Range<u32>) {
        let at = self.free_ranges.partition_point(|x| x.start < r.start);
        self.free_ranges.insert(at, r);
        let mut i = 0;
        while i + 1 < self.free_ranges.len() {
            if self.free_ranges[i].end == self.free_ranges[i + 1].start {
                self.free_ranges[i].end = self.free_ranges[i + 1].end;
                self.free_ranges.remove(i + 1);
            } else {
                i += 1;
            }
        }
    }

    /// Drops `chunk` now (its splats left the GPU, so its colour goes too): its slot and range are
    /// reusable once frame `frame` has completed. Not the pinned root.
    pub fn forget(&mut self, chunk: u32, frame: u64) {
        if chunk == self.pinned {
            return;
        }
        if let Some(e) = self.resident.remove(&chunk) {
            self.evicted.push(chunk);
            self.retiring
                .push((e.last_used.max(frame), e.slot, e.records));
        }
        self.wanted.retain(|&c| c != chunk);
    }

    /// Frames up to `serial` have completed: evicted chunks' slots and ranges are reusable.
    pub fn frames_completed(&mut self, serial: u64) {
        let mut done = Vec::new();
        self.retiring.retain(|(s, slot, r)| {
            if *s <= serial {
                done.push((*slot, r.clone()));
                false
            } else {
                true
            }
        });
        for (slot, r) in done {
            self.free_slots.push(slot);
            self.release_range(r);
        }
    }

    /// Chunks waiting for upload.
    pub fn waiting(&self) -> usize {
        self.wanted.len()
    }
}

#[cfg(test)]
mod tests {
    use super::super::build::{BuildOptions, build, tests::random_cloud};
    use super::*;

    #[test]
    fn uploads_respect_the_budget_and_eviction_waits_for_completion() {
        let cloud = SplatCloud::from_bytes(&build(
            random_cloud(20_000, 9),
            &BuildOptions {
                leaf_max: 512,
                max_depth: 21,
            },
        ))
        .unwrap();
        let root = cloud.root();
        let biggest = (0..cloud.header.n_chunks)
            .map(|c| cloud.chunk(c).records())
            .max()
            .unwrap();
        let mut r = Residency::new(&cloud, biggest * 4, 7);
        let first = r.plan(&cloud, 1, 1, 2);
        assert_eq!(first.len(), 1, "the root goes first, even over the budget");
        assert_eq!(first[0].chunk, root);
        assert_eq!(first[0].row.object, 7);
        assert_eq!(
            first[0].src.len(),
            cloud.chunk(root).records() as usize * 16
        );
        assert!(r.is_resident(root));
        let kids: Vec<u32> = cloud.chunk(root).children().collect();
        r.request(&kids);
        let ups = r.plan(&cloud, biggest as usize * 16 * 2, 2, 2);
        assert!(!ups.is_empty());
        let bytes: usize = ups.iter().map(|u| u.src.len()).sum();
        assert!(bytes <= biggest as usize * 16 * 2);
        let mut ranges: Vec<(u32, u32)> = ups
            .iter()
            .map(|u| (u.dst_record, u.dst_record + cloud.chunk(u.chunk).records()))
            .collect();
        ranges.push((
            first[0].dst_record,
            first[0].dst_record + cloud.chunk(root).records(),
        ));
        ranges.sort();
        assert!(ranges.windows(2).all(|w| w[0].1 <= w[1].0));
        for f in 3..20u64 {
            let _ = r.plan(&cloud, usize::MAX, f, 2);
        }
        assert!(r.used_records() <= biggest * 4);
        let evicted_before = r.resident_count();
        r.frames_completed(100);
        let more: Vec<u32> = (0..cloud.header.n_chunks)
            .filter(|&c| !r.is_resident(c))
            .take(3)
            .collect();
        r.request(&more);
        let _ = r.plan(&cloud, usize::MAX, 200, 2);
        assert!(r.is_resident(root), "the root is never evicted");
        assert!(r.resident_count() >= 1 && evicted_before >= 1);
    }

    #[test]
    fn a_forgotten_chunk_frees_its_slot_after_its_frame() {
        let cloud = SplatCloud::from_bytes(&build(
            random_cloud(20_000, 9),
            &BuildOptions {
                leaf_max: 512,
                max_depth: 21,
            },
        ))
        .unwrap();
        let root = cloud.root();
        let kids: Vec<u32> = cloud.chunk(root).children().collect();
        let mut r = Residency::new(&cloud, u32::MAX / 2, 3);
        r.request(&kids);
        let ups = r.plan(&cloud, usize::MAX, 1, 2);
        let first = ups.iter().find(|u| u.chunk != root).expect("a child").chunk;
        let slot = r.slot(first).unwrap();
        r.forget(first, 5);
        assert!(!r.is_resident(first));
        assert_eq!(r.take_evicted(), vec![first]);
        r.frames_completed(4);
        assert!(!r.free_slots.contains(&slot), "frame 5 may still read it");
        r.frames_completed(5);
        assert!(r.free_slots.contains(&slot));
        r.forget(root, 6);
        assert!(r.is_resident(root));
    }
}
