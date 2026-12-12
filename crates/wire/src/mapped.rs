//! Writers of memory the GPU (or a test) reads: arena blocks of prims and the append-only tables
//! (design: `04c` C2.1, `02d` §8.2 "Publication without locks or tearing"; DECISIONS.md D-45).
//!
//! The protocol that makes lock-free writing sound:
//!
//! - Each arena block has exactly one writer: a [`BlockGrant`] is neither `Clone` nor `Copy`,
//!   and an [`ArenaWriter`] holds the grants of one thread.
//! - A writer writes only ranges its own allocator handed out, and only ranges that no chunk
//!   references yet. A range is read (by the GPU, or by the Stage) only after the transaction that
//!   names it was pushed, which orders the write before the read (invariant G1).
//! - A freed range comes back to its writer only after the last frame that drew it has completed
//!   (invariant G5).
//! - The append-only tables are split into disjoint slot ranges, one [`TableWriter`] each
//!   (`split_at` consumes its input), and every slot is written once, before anything that refers
//!   to it is published.
//!
//! The memory behind a writer is either a persistently mapped GPU buffer (the Stage's GPU layer
//! implements [`BlockMemory`] and [`TableMemory`] for it) or plain memory ([`PlainBlock`],
//! [`PlainTable`]) for the null host and for tests. Plain memory is made of atomic words, so a
//! reader that breaks the protocol sees torn data but never undefined behaviour; this crate has
//! no `unsafe` code.

use crate::gpu::{BLOCK_PRIMS, Prim};
use bytemuck::Pod;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Why a write was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MappedError {
    /// The writer holds no grant for that block.
    NotOwned,
    /// The write reaches past the end of the block or table.
    OutOfBounds,
    /// The slot lies outside this writer's range.
    NotInRange,
    /// The memory is not mapped (a GPU buffer that could not be mapped).
    Unmapped,
}

impl fmt::Display for MappedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            MappedError::NotOwned => "arena block not owned by this writer",
            MappedError::OutOfBounds => "write past the end of the mapped memory",
            MappedError::NotInRange => "slot outside this writer's range",
            MappedError::Unmapped => "memory is not mapped",
        };
        f.write_str(s)
    }
}

impl std::error::Error for MappedError {}

/// Memory of one arena block, as its writer sees it. Implemented by the Stage's GPU layer for a
/// persistently mapped buffer, and by [`PlainBlock`] here.
///
/// Implementations may assume that `write` is never called concurrently for one block: the only
/// caller is the [`BlockGrant`] that owns the memory, through `&mut`.
pub trait BlockMemory: Send + Sync {
    /// Prims the block holds.
    fn capacity(&self) -> u32;
    /// Copies `prims` to `[first, first + prims.len())`. The caller has checked the bounds.
    fn write(&self, first: u32, prims: &[Prim]) -> Result<(), MappedError>;
}

/// The exclusive right to write one arena block. Send it to the thread that owns the block.
pub struct BlockGrant {
    mem: Arc<dyn BlockMemory>,
    written_bytes: u64,
}

impl fmt::Debug for BlockGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockGrant")
            .field("capacity", &self.mem.capacity())
            .finish()
    }
}

impl BlockGrant {
    /// Wraps block memory. The creator of the memory makes exactly one grant per block (the GPU
    /// layer does this when it creates a block); the grant is then the only writer.
    pub fn new(mem: Arc<dyn BlockMemory>) -> BlockGrant {
        BlockGrant {
            mem,
            written_bytes: 0,
        }
    }

    pub fn capacity(&self) -> u32 {
        self.mem.capacity()
    }

    /// Copies `prims` to `[first, first + prims.len())` of the block.
    pub fn write(&mut self, first: u32, prims: &[Prim]) -> Result<(), MappedError> {
        if first as u64 + prims.len() as u64 > self.mem.capacity() as u64 {
            return Err(MappedError::OutOfBounds);
        }
        if prims.is_empty() {
            return Ok(());
        }
        self.mem.write(first, prims)?;
        self.written_bytes = self
            .written_bytes
            .wrapping_add(std::mem::size_of_val(prims) as u64);
        Ok(())
    }

    /// Successful primitive writes, including overwrites, for this grant.
    pub fn written_bytes(&self) -> u64 {
        self.written_bytes
    }
}

/// Writes prims into the blocks it holds grants for. One per writing thread.
#[derive(Debug, Default)]
pub struct ArenaWriter {
    /// Indexed by block number; `None` for blocks this writer does not own.
    blocks: Vec<Option<BlockGrant>>,
}

impl ArenaWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes over block number `index`.
    pub fn attach(&mut self, index: u16, grant: BlockGrant) {
        let i = index as usize;
        if self.blocks.len() <= i {
            self.blocks.resize_with(i + 1, || None);
        }
        self.blocks[i] = Some(grant);
    }

    pub fn owns(&self, index: u16) -> bool {
        self.blocks.get(index as usize).is_some_and(|b| b.is_some())
    }

    /// Copies `prims` to `[first, first + prims.len())` of block `block`.
    pub fn write(&mut self, block: u16, first: u32, prims: &[Prim]) -> Result<(), MappedError> {
        match self.blocks.get_mut(block as usize) {
            Some(Some(grant)) => grant.write(first, prims),
            _ => Err(MappedError::NotOwned),
        }
    }
}

const PRIM_WORDS: usize = size_of::<Prim>() / 4;

/// An arena block in plain memory: for the null host and for tests. Shared between its grant
/// (the writer) and readers that see what was published.
pub struct PlainBlock {
    words: Box<[AtomicU32]>,
}

impl fmt::Debug for PlainBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlainBlock")
            .field("capacity", &self.capacity())
            .finish()
    }
}

impl PlainBlock {
    /// A zeroed block of `capacity` prims (at most [`BLOCK_PRIMS`]) and its one grant.
    pub fn new(capacity: u32) -> (Arc<PlainBlock>, BlockGrant) {
        let capacity = capacity.min(BLOCK_PRIMS);
        let words: Box<[AtomicU32]> = (0..capacity as usize * PRIM_WORDS)
            .map(|_| AtomicU32::new(0))
            .collect();
        let block = Arc::new(PlainBlock { words });
        let grant = BlockGrant::new(block.clone());
        (block, grant)
    }

    pub fn capacity(&self) -> u32 {
        (self.words.len() / PRIM_WORDS) as u32
    }

    /// Copies prims `[first, first + out.len())` out of the block. Readers read only published
    /// ranges; a range read while it is written comes out torn, never undefined.
    pub fn read(&self, first: u32, out: &mut [Prim]) -> Result<(), MappedError> {
        let start = first as usize * PRIM_WORDS;
        let end = start + out.len() * PRIM_WORDS;
        if end > self.words.len() {
            return Err(MappedError::OutOfBounds);
        }
        let dst: &mut [u32] = bytemuck::cast_slice_mut(out);
        for (d, s) in dst.iter_mut().zip(&self.words[start..end]) {
            *d = s.load(Ordering::Relaxed);
        }
        Ok(())
    }
}

impl BlockMemory for PlainBlock {
    fn capacity(&self) -> u32 {
        PlainBlock::capacity(self)
    }

    fn write(&self, first: u32, prims: &[Prim]) -> Result<(), MappedError> {
        let start = first as usize * PRIM_WORDS;
        let src: &[u32] = bytemuck::cast_slice(prims);
        let Some(dst) = self.words.get(start..start + src.len()) else {
            return Err(MappedError::OutOfBounds);
        };
        for (d, &s) in dst.iter().zip(src) {
            d.store(s, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// Memory of one append-only table. Implemented by the Stage's GPU layer for a persistently
/// mapped buffer, and by [`PlainTable`] here.
///
/// Several [`TableWriter`]s of one table write concurrently, always to disjoint byte ranges.
pub trait TableMemory: Send + Sync {
    /// Size in bytes.
    fn len_bytes(&self) -> usize;
    /// Copies `bytes` to `[offset, offset + bytes.len())`. The caller has checked the bounds and
    /// writes only its own slots. `offset` and the length are multiples of 4.
    fn write_bytes(&self, offset: usize, bytes: &[u8]) -> Result<(), MappedError>;
}

/// The exclusive right to write the slots `range` of an append-only table of `T`.
pub struct TableWriter<T: Pod> {
    mem: Arc<dyn TableMemory>,
    range: Range<u32>,
    _t: PhantomData<fn(T)>,
}

impl<T: Pod> fmt::Debug for TableWriter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TableWriter")
            .field("range", &self.range)
            .finish()
    }
}

impl<T: Pod> TableWriter<T> {
    /// The one writer of a whole table of `capacity` entries. The creator of the memory makes
    /// exactly one; further writers come only from [`TableWriter::split_at`].
    pub fn new(mem: Arc<dyn TableMemory>, capacity: u32) -> TableWriter<T> {
        assert!(
            size_of::<T>().is_multiple_of(4),
            "table entries are whole words"
        );
        let capacity = capacity.min((mem.len_bytes() / size_of::<T>().max(1)) as u32);
        TableWriter {
            mem,
            range: 0..capacity,
            _t: PhantomData,
        }
    }

    /// Splits the slot range at `mid`: `[start, mid)` and `[mid, end)`. Gives two threads (the
    /// Stage and Content) disjoint parts of one table.
    pub fn split_at(self, mid: u32) -> (TableWriter<T>, TableWriter<T>) {
        let mid = mid.clamp(self.range.start, self.range.end);
        (
            TableWriter {
                mem: self.mem.clone(),
                range: self.range.start..mid,
                _t: PhantomData,
            },
            TableWriter {
                mem: self.mem,
                range: mid..self.range.end,
                _t: PhantomData,
            },
        )
    }

    pub fn range(&self) -> Range<u32> {
        self.range.clone()
    }

    /// Writes entry `slot`. Each slot is written once, before a reference to it is published.
    pub fn write(&mut self, slot: u32, value: &T) -> Result<(), MappedError> {
        if !self.range.contains(&slot) {
            return Err(MappedError::NotInRange);
        }
        let offset = slot as usize * size_of::<T>();
        let bytes = bytemuck::bytes_of(value);
        if offset + bytes.len() > self.mem.len_bytes() {
            return Err(MappedError::OutOfBounds);
        }
        self.mem.write_bytes(offset, bytes)
    }
}

/// An append-only table in plain memory: for the null host and for tests.
pub struct PlainTable {
    words: Box<[AtomicU32]>,
}

impl fmt::Debug for PlainTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlainTable")
            .field("bytes", &(self.words.len() * 4))
            .finish()
    }
}

impl PlainTable {
    /// A zeroed table of `capacity` entries of `T` and its one writer.
    pub fn new<T: Pod>(capacity: u32) -> (Arc<PlainTable>, TableWriter<T>) {
        let words = (capacity as usize * size_of::<T>()).div_ceil(4);
        let table = Arc::new(PlainTable {
            words: (0..words).map(|_| AtomicU32::new(0)).collect(),
        });
        let writer = TableWriter::new(table.clone(), capacity);
        (table, writer)
    }

    /// Reads entry `slot` as `T`.
    pub fn read<T: Pod>(&self, slot: u32) -> Option<T> {
        let n = size_of::<T>() / 4;
        let start = slot as usize * n;
        let src = self.words.get(start..start + n)?;
        let mut out = T::zeroed();
        let dst: &mut [u32] = bytemuck::cast_slice_mut(bytemuck::bytes_of_mut(&mut out));
        for (d, s) in dst.iter_mut().zip(src) {
            *d = s.load(Ordering::Relaxed);
        }
        Some(out)
    }
}

impl TableMemory for PlainTable {
    fn len_bytes(&self) -> usize {
        self.words.len() * 4
    }

    fn write_bytes(&self, offset: usize, bytes: &[u8]) -> Result<(), MappedError> {
        if !offset.is_multiple_of(4) || !bytes.len().is_multiple_of(4) {
            return Err(MappedError::OutOfBounds);
        }
        let Some(dst) = self.words.get(offset / 4..(offset + bytes.len()) / 4) else {
            return Err(MappedError::OutOfBounds);
        };
        for (d, s) in dst.iter().zip(bytes.as_chunks::<4>().0) {
            d.store(u32::from_ne_bytes(*s), Ordering::Relaxed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{FontInstGpu, Kind, StyleId};

    fn prim(k: u32) -> Prim {
        Prim::rect(
            Kind::Rect,
            [k as f32, 1.0, 2.0, 3.0],
            k,
            0,
            StyleId(0),
            k,
            0,
        )
    }

    #[test]
    fn a_plain_block_reads_back_what_its_grant_wrote() {
        let (block, grant) = PlainBlock::new(1024);
        let mut w = ArenaWriter::new();
        w.attach(3, grant);
        assert!(w.owns(3) && !w.owns(0));
        let prims: Vec<Prim> = (0..10).map(prim).collect();
        w.write(3, 100, &prims).unwrap();
        let mut out = vec![prim(0); 10];
        block.read(100, &mut out).unwrap();
        assert_eq!(out, prims);
        assert_eq!(w.write(0, 0, &prims), Err(MappedError::NotOwned));
        assert_eq!(w.write(3, 1020, &prims), Err(MappedError::OutOfBounds));
        assert_eq!(block.read(1020, &mut out), Err(MappedError::OutOfBounds));
    }

    #[test]
    fn split_table_writers_own_disjoint_slots() {
        let (table, writer) = PlainTable::new::<FontInstGpu>(16);
        let (mut a, mut b) = writer.split_at(4);
        assert_eq!((a.range(), b.range()), (0..4, 4..16));
        let v = FontInstGpu {
            size: 11.0,
            inv_upem: 0.001,
            face: 2,
            flags: 0,
        };
        a.write(1, &v).unwrap();
        b.write(9, &FontInstGpu { size: 22.0, ..v }).unwrap();
        assert_eq!(a.write(9, &v), Err(MappedError::NotInRange));
        assert_eq!(b.write(16, &v), Err(MappedError::NotInRange));
        assert_eq!(table.read::<FontInstGpu>(1), Some(v));
        assert_eq!(table.read::<FontInstGpu>(9).unwrap().size, 22.0);
        assert_eq!(table.read::<FontInstGpu>(2), Some(FontInstGpu::default()));
    }
}
