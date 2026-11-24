//! Persistently mapped memory that threads other than the Stage write: prim arena blocks and
//! the append-only tables (design: `04c` C2.1, `02d` §8.2 "Publication without locks or tearing").
//!
//! The protocol that makes lock-free writing sound:
//!
//! - Each arena block has exactly one writer ([`BlockGrant`] is neither `Clone` nor `Copy`).
//! - A writer writes only ranges its own allocator handed out, and only ranges that no chunk
//!   references yet. The GPU reads a range only after the Stage has swapped it into a chunk, which
//!   happens after the writer pushed the transaction that names it (invariant G1).
//! - A freed range comes back to the writer only after the last frame that drew it has completed
//!   (invariant G5).
//!
//! The first point is enforced by types here. The other two are logic invariants of the callers;
//! breaking them tears a primitive on screen but cannot corrupt CPU memory, because the GPU's
//! reads are not Rust accesses.

use super::memory::{Buffer, MemoryKind};
use super::{Gpu, GpuError, GpuResult};
use crate::scene::types::{BLOCK_PRIMS, Prim};
use ash::vk;
use bytemuck::Pod;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::Arc;

/// Bytes per arena block: 4 MiB.
pub const BLOCK_BYTES: u64 = BLOCK_PRIMS as u64 * size_of::<Prim>() as u64;

/// One 4 MiB block of the prim arena, as the binding layer sees it.
#[derive(Clone, Debug)]
pub struct ArenaBlock {
    pub(crate) buffer: Arc<Buffer>,
}

impl ArenaBlock {
    /// Copies published prims `[first, first + out.len())` out of the block. The Stage uses
    /// this only for the packed-summary fallback, on ranges that a transaction has published.
    pub fn read(&self, first: u32, out: &mut [Prim]) -> GpuResult<()> {
        if first as u64 + out.len() as u64 > BLOCK_PRIMS as u64 {
            return Err(GpuError::Exhausted("arena read past the end of its block"));
        }
        let Some(base) = self.buffer.mapped() else {
            return Err(GpuError::Missing("arena block is not mapped".into()));
        };
        // SAFETY: the source range lies inside the block's mapping (checked above). The caller
        // reads only published ranges, which their writer no longer touches (invariant G1), so
        // no write races with this read. `Prim` is plain data and the mapping is page-aligned.
        unsafe {
            let src = base.as_ptr().cast::<Prim>().add(first as usize);
            std::ptr::copy_nonoverlapping(src, out.as_mut_ptr(), out.len());
        }
        Ok(())
    }
}

/// The exclusive right to write one arena block. Send it to the thread that owns the block.
#[derive(Debug)]
pub struct BlockGrant {
    buffer: Arc<Buffer>,
}

impl Gpu {
    /// Creates one arena block: a persistently mapped storage buffer of 131,072 prims.
    pub fn create_arena_block(&self) -> GpuResult<(ArenaBlock, BlockGrant)> {
        let buffer = Arc::new(Buffer::new(self, BLOCK_BYTES, vk::BufferUsageFlags::STORAGE_BUFFER, MemoryKind::HostWrite)?);
        Ok((ArenaBlock { buffer: buffer.clone() }, BlockGrant { buffer }))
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
    pub fn write(&mut self, block: u16, first: u32, prims: &[Prim]) -> GpuResult<()> {
        let Some(Some(grant)) = self.blocks.get(block as usize) else {
            return Err(GpuError::Exhausted("arena block not owned by this writer"));
        };
        let end = first as u64 + prims.len() as u64;
        if end > BLOCK_PRIMS as u64 {
            return Err(GpuError::Exhausted("arena write past the end of its block"));
        }
        let Some(base) = grant.buffer.mapped() else {
            return Err(GpuError::Missing("arena block is not mapped".into()));
        };
        // SAFETY: the destination range lies inside the block's mapping (bounds checked above,
        // and the mapping covers BLOCK_BYTES). `&mut self` plus the uniqueness of `BlockGrant`
        // make this the only CPU access to the block. `Prim` is plain data, and the mapping is
        // page-aligned, so the destination is aligned for `Prim`.
        unsafe {
            let dst = base.as_ptr().cast::<Prim>().add(first as usize);
            std::ptr::copy_nonoverlapping(prims.as_ptr(), dst, prims.len());
        }
        Ok(())
    }
}

/// An append-only table mapped directly (styles, font instances, glyph info): an entry is
/// written once, before anything that refers to it is published.
#[derive(Clone, Debug)]
pub struct MappedTable {
    pub(crate) buffer: Arc<Buffer>,
    pub capacity: u32,
}

/// The exclusive right to write the slots `range` of a mapped table.
#[derive(Debug)]
pub struct MappedTableWriter<T: Pod> {
    buffer: Arc<Buffer>,
    range: Range<u32>,
    _t: PhantomData<fn(T)>,
}

impl Gpu {
    /// Creates an append-only table of `capacity` entries of `T`, with the one writer for all of it.
    pub fn create_mapped_table<T: Pod>(&self, capacity: u32) -> GpuResult<(MappedTable, MappedTableWriter<T>)> {
        let bytes = capacity as u64 * size_of::<T>() as u64;
        let buffer = Arc::new(Buffer::new(self, bytes.max(16), vk::BufferUsageFlags::STORAGE_BUFFER, MemoryKind::HostWrite)?);
        Ok((MappedTable { buffer: buffer.clone(), capacity }, MappedTableWriter { buffer, range: 0..capacity, _t: PhantomData }))
    }
}

impl<T: Pod> MappedTableWriter<T> {
    /// Splits the slot range at `mid`: `[start, mid)` and `[mid, end)`. Used to give the Stage
    /// and Content disjoint parts of one table.
    pub fn split_at(self, mid: u32) -> (MappedTableWriter<T>, MappedTableWriter<T>) {
        let mid = mid.clamp(self.range.start, self.range.end);
        (
            MappedTableWriter { buffer: self.buffer.clone(), range: self.range.start..mid, _t: PhantomData },
            MappedTableWriter { buffer: self.buffer, range: mid..self.range.end, _t: PhantomData },
        )
    }

    pub fn range(&self) -> Range<u32> {
        self.range.clone()
    }

    /// Writes entry `slot`. The caller writes each slot once, before publishing a reference to it.
    pub fn write(&mut self, slot: u32, value: &T) -> GpuResult<()> {
        if !self.range.contains(&slot) {
            return Err(GpuError::Exhausted("mapped table slot outside this writer's range"));
        }
        let Some(base) = self.buffer.mapped() else {
            return Err(GpuError::Missing("table is not mapped".into()));
        };
        let bytes = bytemuck::bytes_of(value);
        // SAFETY: `slot` is inside this writer's range, which is inside the buffer (the range
        // was derived from the capacity the buffer was sized for). Writers of one table hold
        // disjoint ranges (`split_at` consumes its input), and `&mut self` serialises this
        // writer, so no two CPU writes overlap. Byte copy: no alignment requirement.
        unsafe {
            let dst = base.as_ptr().add(slot as usize * size_of::<T>());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_size_matches_design() {
        assert_eq!(BLOCK_BYTES, 4 << 20);
    }
}
