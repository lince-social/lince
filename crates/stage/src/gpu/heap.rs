//! Small allocations share blocks (render's DR-69).
//!
//! ANV gives an allocation of 1 MiB or less a slot of a power-of-two size class in slabs of 2 MiB
//! and more, one slab set per class, kept after a free (DR-66): a 4 KiB table cost 2 MiB, a
//! 341 KiB picture a 512 KiB slot, every table that grew through a new class a new slab. Buffers
//! and images of at most [`SHARED_MAX`] therefore take a range of a block of [`BLOCK_BYTES`]
//! allocated by the Stage, which the driver gives a buffer object of its own, exact: each object
//! keeps its own `VkBuffer` or `VkImage`, bound at its offset, so nothing that records, copies or
//! writes descriptors changes. A frame's submission also names far fewer buffer objects.
//!
//! First fit with alignment over each block's sorted free ranges; a freed range merges with its
//! neighbours. Heaps are kept apart by memory type, by buffers against images (no
//! `bufferImageGranularity` question), by mapping, and transient objects (upload buffers, freed
//! once copied) from lasting ones, so a table made during a burst of uploads does not hold a block
//! of freed upload space. A block that empties is freed, except one per heap kept for the next
//! allocation. A mapped block is mapped once, for its whole life.

use super::{GpuError, GpuResult, VkCtx};
use ash::vk;
use std::ptr::NonNull;

/// Allocations of at most this size share blocks.
pub const SHARED_MAX: u64 = 1 << 20;
/// Images under this size keep allocations of their own: the empty texture alone would open a
/// 2 MiB block of images in a session with no picture or window, where the driver has room for it
/// in a slab it keeps for its own small objects anyway.
pub const SHARED_MIN_IMAGE: u64 = 64 << 10;
/// Size of a heap's first shared block: above ANV's slab sizes (it allocates 1.5 MiB and more
/// exactly), and small, since every heap (memory type, buffers or images, mapped or not,
/// transient or not) has at least one. Each further block of a heap is twice its last, up to
/// [`MAX_BLOCK_BYTES`]: a block's tail, too small for one more object, is then a small part of it
/// (pictures of 256 px with their mips take 448 KiB with their 64 KiB alignment: four in 2 MiB,
/// eighteen in 8 MiB).
pub const BLOCK_BYTES: u64 = 2 << 20;
/// The largest shared block.
pub const MAX_BLOCK_BYTES: u64 = 8 << 20;

/// A range of a shared block: given back with [`Heaps::free`] when its object is destroyed.
#[derive(Debug)]
pub(crate) struct Slot {
    heap: usize,
    block: usize,
    pub(crate) offset: u64,
    len: u64,
}

struct Block {
    memory: vk::DeviceMemory,
    size: u64,
    base: Option<NonNull<u8>>,
    /// Free ranges `(offset, len)`, sorted, never touching.
    free: Vec<(u64, u64)>,
    used: u64,
}

struct Heap {
    type_index: u32,
    image: bool,
    mapped: bool,
    transient: bool,
    blocks: Vec<Option<Block>>,
    /// The size of its next block.
    next_block: u64,
}

impl Heap {
    /// Which of the ledger's free-space owners its blocks count under.
    fn kind_of(image: bool, transient: bool) -> super::ledger::Owner {
        use super::ledger::Owner;
        if transient {
            Owner::BlockFreeUploads
        } else if image {
            Owner::BlockFreeImages
        } else {
            Owner::BlockFree
        }
    }

    fn kind(&self) -> super::ledger::Owner {
        Self::kind_of(self.image, self.transient)
    }
}

/// Every heap of shared blocks of one device.
#[derive(Default)]
pub(crate) struct Heaps {
    heaps: Vec<Heap>,
}

// SAFETY: the block mappings are plain addresses; the heaps hand out disjoint ranges of them, and
// each range is then accessed only through the object that owns it (see `Buffer`). The heaps
// themselves are used only under the device's mutex.
unsafe impl Send for Heaps {}

impl std::fmt::Debug for Heaps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Heaps")
            .field(
                "blocks",
                &self
                    .heaps
                    .iter()
                    .map(|h| h.blocks.iter().flatten().count())
                    .sum::<usize>(),
            )
            .finish()
    }
}

/// Writes one byte per page of a fresh mapping, so the kernel gives the memory its pages here,
/// on the thread that allocates, and not in the first submission that names it (render's DR-76:
/// on i915 that submission allocates and clears every page of a new buffer object: 6–10 ms for
/// tens of MiB inside a frame's submit).
///
/// # Safety
/// `base` maps at least `len` bytes that nothing uses yet.
pub(crate) unsafe fn prefault(base: NonNull<u8>, len: u64) {
    let mut off = 0u64;
    while off < len {
        // SAFETY: inside the mapping (`off < len`); nothing else reads or writes it yet.
        unsafe { base.as_ptr().add(off as usize).write_volatile(0) };
        off += 4096;
    }
}

/// The first offset at or after `at` aligned to `align` (a power of two, or 0 or 1 for none).
fn align_up(at: u64, align: u64) -> u64 {
    let a = align.max(1);
    at.div_ceil(a) * a
}

/// Carves `size` bytes aligned to `align` out of a sorted free list. Returns the offset.
fn carve(free: &mut Vec<(u64, u64)>, size: u64, align: u64) -> Option<u64> {
    let (i, start) = free.iter().enumerate().find_map(|(i, &(off, len))| {
        let start = align_up(off, align);
        (start.checked_add(size)? <= off + len).then_some((i, start))
    })?;
    let (off, len) = free[i];
    let tail = (start + size, off + len - (start + size));
    match (start > off, tail.1 > 0) {
        (true, true) => {
            free[i] = (off, start - off);
            free.insert(i + 1, tail);
        }
        (true, false) => free[i] = (off, start - off),
        (false, true) => free[i] = tail,
        (false, false) => {
            free.remove(i);
        }
    }
    Some(start)
}

/// Gives `(offset, len)` back to a sorted free list, merged with the ranges it touches.
fn give_back(free: &mut Vec<(u64, u64)>, offset: u64, len: u64) {
    let i = free.partition_point(|&(o, _)| o < offset);
    free.insert(i, (offset, len));
    if i + 1 < free.len() && free[i].0 + free[i].1 == free[i + 1].0 {
        free[i].1 += free[i + 1].1;
        free.remove(i + 1);
    }
    if i > 0 && free[i - 1].0 + free[i - 1].1 == free[i].0 {
        free[i - 1].1 += free[i].1;
        free.remove(i);
    }
}

impl Heaps {
    /// `size` bytes aligned to `align` of memory type `type_index`, for an image or a buffer,
    /// mapped or not, transient or lasting: the slot, the block's memory to bind at
    /// `slot.offset`, and the mapping of the slot's first byte when the block is mapped. A new
    /// block when none has room.
    #[allow(
        clippy::too_many_arguments,
        reason = "the heap's key and the range's size and alignment"
    )]
    pub(crate) fn alloc(
        &mut self,
        dev: &ash::Device,
        type_index: u32,
        image: bool,
        mapped: bool,
        transient: bool,
        size: u64,
        align: u64,
    ) -> GpuResult<(Slot, vk::DeviceMemory, Option<NonNull<u8>>)> {
        if size == 0 || size > SHARED_MAX {
            return Err(GpuError::Exhausted("a shared block's range"));
        }
        let h = match self.heaps.iter().position(|h| {
            h.type_index == type_index
                && h.image == image
                && h.mapped == mapped
                && h.transient == transient
        }) {
            Some(h) => h,
            None => {
                self.heaps.push(Heap {
                    type_index,
                    image,
                    mapped,
                    transient,
                    blocks: Vec::new(),
                    next_block: BLOCK_BYTES,
                });
                self.heaps.len() - 1
            }
        };
        let heap = &mut self.heaps[h];
        let found = heap.blocks.iter_mut().enumerate().find_map(|(b, block)| {
            let block = block.as_mut()?;
            carve(&mut block.free, size, align).map(|offset| (b, offset))
        });
        let (b, offset) = match found {
            Some(f) => f,
            None => {
                let block_bytes = heap.next_block;
                let info = vk::MemoryAllocateInfo::default()
                    .allocation_size(block_bytes)
                    .memory_type_index(type_index);
                // SAFETY: valid allocate info for this device; freed by `free` or `destroy`.
                let memory = unsafe { dev.allocate_memory(&info, None) }
                    .ctx("vkAllocateMemory (shared block)")?;
                let base = if mapped {
                    // SAFETY: host-visible memory (the heap's type was chosen so), mapped once
                    // for the block's whole life and never mapped again.
                    match unsafe {
                        dev.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                    } {
                        Ok(p) => NonNull::new(p.cast::<u8>()).inspect(|&base| {
                            // SAFETY: the whole fresh block is mapped and nothing is bound to it.
                            unsafe { prefault(base, block_bytes) }
                        }),
                        Err(e) => {
                            // SAFETY: the memory is bound to nothing.
                            unsafe { dev.free_memory(memory, None) };
                            return Err(GpuError::Vk(e, "vkMapMemory (shared block)"));
                        }
                    }
                } else {
                    None
                };
                super::ledger::block_free(heap.kind(), block_bytes as i64);
                heap.next_block = (block_bytes * 2).min(MAX_BLOCK_BYTES);
                let mut block = Block {
                    memory,
                    size: block_bytes,
                    base,
                    free: vec![(0, block_bytes)],
                    used: 0,
                };
                let offset = carve(&mut block.free, size, align)
                    .ok_or(GpuError::Exhausted("a shared block's range"))?;
                let b = match heap.blocks.iter().position(Option::is_none) {
                    Some(b) => {
                        heap.blocks[b] = Some(block);
                        b
                    }
                    None => {
                        heap.blocks.push(Some(block));
                        heap.blocks.len() - 1
                    }
                };
                (b, offset)
            }
        };
        let kind = heap.kind();
        let Some(block) = heap.blocks[b].as_mut() else {
            return Err(GpuError::Exhausted("a shared block"));
        };
        block.used += size;
        super::ledger::block_free(kind, -(size as i64));
        // SAFETY: `offset + size <= block.size`, inside the block's mapping.
        let at = block
            .base
            .map(|p| unsafe { NonNull::new_unchecked(p.as_ptr().add(offset as usize)) });
        Ok((
            Slot {
                heap: h,
                block: b,
                offset,
                len: size,
            },
            block.memory,
            at,
        ))
    }

    /// Gives a slot back. Its object is destroyed and no submitted frame uses it (G5). A block
    /// left empty is freed unless it is its heap's only empty one.
    pub(crate) fn free(&mut self, dev: &ash::Device, slot: Slot) {
        let Some(heap) = self.heaps.get_mut(slot.heap) else {
            return;
        };
        let Some(block) = heap.blocks.get_mut(slot.block).and_then(Option::as_mut) else {
            return;
        };
        give_back(&mut block.free, slot.offset, slot.len);
        block.used = block.used.saturating_sub(slot.len);
        let kind = Heap::kind_of(heap.image, heap.transient);
        super::ledger::block_free(kind, slot.len as i64);
        if block.used == 0 {
            let size = block.size;
            let other = heap
                .blocks
                .iter()
                .enumerate()
                .find(|(i, b)| *i != slot.block && b.as_ref().is_some_and(|b| b.used == 0))
                .map(|(i, b)| (i, b.as_ref().map_or(0, |b| b.size)));
            if let Some((j, other_size)) = other {
                let goes = if other_size <= size { slot.block } else { j };
                if let Some(block) = heap.blocks[goes].take() {
                    // SAFETY: nothing is bound to the block any more (every range is free), and no
                    // submitted frame uses it: each object's range was given back past its last
                    // frame.
                    unsafe { dev.free_memory(block.memory, None) };
                    super::ledger::block_free(kind, -(block.size as i64));
                }
            }
        }
    }

    /// Frees every block: the device is being destroyed and every object of it is gone.
    pub(crate) fn destroy(&mut self, dev: &ash::Device) {
        for heap in &mut self.heaps {
            let kind = heap.kind();
            for block in heap.blocks.drain(..).flatten() {
                // SAFETY: as in `free`; called only from the device's own destruction.
                unsafe { dev.free_memory(block.memory, None) };
                super::ledger::block_free(kind, -((block.size - block.used) as i64));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carves_aligned_ranges_and_merges_them_back() {
        let mut free = vec![(0, 1000)];
        assert_eq!(carve(&mut free, 100, 64), Some(0));
        assert_eq!(free, vec![(100, 900)]);
        assert_eq!(
            carve(&mut free, 100, 64),
            Some(128),
            "aligned past the first"
        );
        assert_eq!(free, vec![(100, 28), (228, 772)]);
        assert_eq!(
            carve(&mut free, 20, 4),
            Some(100),
            "the gap serves a small one"
        );
        assert_eq!(free, vec![(120, 8), (228, 772)]);
        assert_eq!(carve(&mut free, 800, 1), None, "no room");
        give_back(&mut free, 100, 20);
        assert_eq!(free, vec![(100, 28), (228, 772)]);
        give_back(&mut free, 128, 100);
        assert_eq!(free, vec![(100, 900)], "merged on both sides");
        give_back(&mut free, 0, 100);
        assert_eq!(free, vec![(0, 1000)]);
        let mut whole = vec![(0, 64)];
        assert_eq!(carve(&mut whole, 64, 64), Some(0));
        assert!(whole.is_empty());
        assert_eq!(align_up(65, 0), 65);
        assert_eq!(align_up(65, 64), 128);
    }
}
