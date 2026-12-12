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
//! The first point is enforced by types (the grant and the writers are `lince-wire` types; this
//! module implements their memory for mapped GPU buffers). The other two are logic invariants of
//! the callers; breaking them tears a primitive on screen but cannot corrupt CPU memory, because
//! the GPU's reads are not Rust accesses.

use super::memory::{Buffer, MemoryKind};
use super::{Gpu, GpuError, GpuResult};
use crate::scene::types::{BLOCK_PRIMS, Prim};
use ash::vk;
use bytemuck::Pod;
use lince_wire::{BlockGrant, BlockMemory, MappedError, PlainTable, TableMemory, TableWriter};
use std::sync::Arc;

pub use lince_wire::ArenaWriter;

/// Bytes of a whole arena block: 4 MiB.
pub const BLOCK_BYTES: u64 = BLOCK_PRIMS as u64 * size_of::<Prim>() as u64;
/// Prims of the Stage's own first block (render's DR-71): 1 MiB, against the 4 MiB it had; the
/// Stage adds whole blocks once three quarters are taken (`Stage::ensure_stage_arena`).
pub const STAGE_FIRST_BLOCK_PRIMS: u32 = 32_768;
/// Prims of Content's first block: 2 MiB; Content asks for whole ones when it fills (DR-71).
pub const CONTENT_FIRST_BLOCK_PRIMS: u32 = 65_536;

/// Prims a block buffer of `bytes` holds.
fn capacity_of(buffer: &Buffer) -> u32 {
    (buffer.size() / size_of::<Prim>() as u64).min(BLOCK_PRIMS as u64) as u32
}

/// One block of the prim arena (4 MiB whole, smaller for the first ones), as the binding layer
/// sees it.
#[derive(Clone, Debug)]
pub struct ArenaBlock {
    pub(crate) buffer: Arc<Buffer>,
}

impl ArenaBlock {
    /// Copies transaction-published prims (packing, image slots, Summary glyph bounds).
    pub fn read(&self, first: u32, out: &mut [Prim]) -> GpuResult<()> {
        if first as u64 + out.len() as u64 > capacity_of(&self.buffer) as u64 {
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

/// The memory of an arena block behind its one [`BlockGrant`].
struct GpuBlockMemory {
    buffer: Arc<Buffer>,
}

impl BlockMemory for GpuBlockMemory {
    fn capacity(&self) -> u32 {
        capacity_of(&self.buffer)
    }

    fn write(&self, first: u32, prims: &[Prim]) -> Result<(), MappedError> {
        if first as u64 + prims.len() as u64 > capacity_of(&self.buffer) as u64 {
            return Err(MappedError::OutOfBounds);
        }
        let Some(base) = self.buffer.mapped() else {
            return Err(MappedError::Unmapped);
        };
        // SAFETY: the destination range lies inside the block's mapping (bounds checked above;
        // the mapping covers the buffer's size, of which the capacity is the whole prims). This object is reachable only through the one
        // `BlockGrant` made for it in `create_arena_block`, which writes through `&mut`, so this is
        // the only CPU write to the block and no two writes overlap in time. The ranges written
        // are not yet referenced by any chunk (G1), so neither the GPU nor the Stage reads them
        // meanwhile. `Prim` is plain data and the mapping is page-aligned.
        unsafe {
            let dst = base.as_ptr().cast::<Prim>().add(first as usize);
            std::ptr::copy_nonoverlapping(prims.as_ptr(), dst, prims.len());
        }
        Ok(())
    }
}

impl Gpu {
    /// Creates one whole arena block: a persistently mapped storage buffer of 131,072 prims, and
    /// the exclusive right to write it.
    pub fn create_arena_block(&self) -> GpuResult<(ArenaBlock, BlockGrant)> {
        self.create_arena_block_of(BLOCK_PRIMS)
    }

    /// An arena block of `prims` prims (at most a whole block's): its grant says so, and its
    /// writer allocates within it (DR-71).
    pub fn create_arena_block_of(&self, prims: u32) -> GpuResult<(ArenaBlock, BlockGrant)> {
        let bytes = prims.clamp(1, BLOCK_PRIMS) as u64 * size_of::<Prim>() as u64;
        let buffer = Arc::new(Buffer::with_owner(
            self,
            bytes,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryKind::HostWrite,
            super::ledger::Owner::Arena,
        )?);
        Ok((
            ArenaBlock {
                buffer: buffer.clone(),
            },
            BlockGrant::new(Arc::new(GpuBlockMemory { buffer })),
        ))
    }
}

/// An append-only table mapped directly (styles, font instances, glyph info): an entry is
/// written once, before anything that refers to it is published.
#[derive(Clone, Debug)]
pub struct MappedTable {
    pub(crate) buffer: Arc<Buffer>,
    pub capacity: u32,
}

/// The memory of an append-only table behind its writers.
struct GpuTableMemory {
    buffer: Arc<Buffer>,
    copy: Option<Arc<PlainTable>>,
}

impl TableMemory for GpuTableMemory {
    fn len_bytes(&self) -> usize {
        self.buffer.size() as usize
    }

    fn write_bytes(&self, offset: usize, bytes: &[u8]) -> Result<(), MappedError> {
        if offset + bytes.len() > self.buffer.size() as usize {
            return Err(MappedError::OutOfBounds);
        }
        let Some(base) = self.buffer.mapped() else {
            return Err(MappedError::Unmapped);
        };
        // Mirror append-only text entries on the CPU at publication. No GPU reads.
        if let Some(copy) = &self.copy {
            copy.write_bytes(offset, bytes)?;
        }
        // SAFETY: the range lies inside the mapping (checked above). This object is reachable
        // only through the `TableWriter`s made from the one writer `create_mapped_table` returns;
        // `split_at` gives them disjoint slot ranges and each writes only its own slots, so no two
        // CPU writes overlap. A slot is written before any reference to it is published, so the
        // GPU does not read it meanwhile. Byte copy: no alignment requirement.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), base.as_ptr().add(offset), bytes.len());
        }
        Ok(())
    }
}

impl Gpu {
    /// Creates an append-only table of `capacity` entries of `T`, with the one writer for all of
    /// it.
    pub fn create_mapped_table<T: Pod>(
        &self,
        capacity: u32,
    ) -> GpuResult<(MappedTable, TableWriter<T>)> {
        self.create_table_with_copy(capacity, None)
    }

    pub(crate) fn create_table_with_copy<T: Pod>(
        &self,
        capacity: u32,
        copy: Option<Arc<PlainTable>>,
    ) -> GpuResult<(MappedTable, TableWriter<T>)> {
        let bytes = capacity as u64 * size_of::<T>() as u64;
        let buffer = Arc::new(Buffer::with_owner(
            self,
            bytes.max(16),
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryKind::HostWrite,
            super::ledger::Owner::AppendTables,
        )?);
        let writer = TableWriter::new(
            Arc::new(GpuTableMemory {
                buffer: buffer.clone(),
                copy,
            }),
            capacity,
        );
        Ok((MappedTable { buffer, capacity }, writer))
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
