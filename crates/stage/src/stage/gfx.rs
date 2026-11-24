//! What the Stage draws with: a Vulkan device, or nothing at all (the null host).
//!
//! With no GPU the Stage runs exactly the same loop — transactions applied, poses sampled,
//! visibility, levels of detail, draw lists, damage, tables flushed, clocks armed, inputs routed —
//! and a frame "completes" the moment it is composed, at its virtual vblank. Content writes its
//! prims and tables into plain memory (`lince_wire::PlainBlock`, `PlainTable`), which the Stage
//! can read back to say what a frame would draw. That is what makes the Stage and Content
//! testable together without a device (DECISIONS.md D-60).

use crate::gpu::{BlockGrant, FramePool, FrameTimes, Gpu, GpuError, GpuResult, PipelineSet, SceneBindings};
use crate::scene::table::VecSink;
use crate::scene::types::{BLOCK_PRIMS, MAX_BLOCKS, Prim};
use lince_wire::{PlainBlock, PlainTable};
use std::sync::Arc;

/// The Vulkan objects of the Stage. Field order is drop order: the frame pool drains the queue
/// before the objects its frames use go away.
pub(crate) struct VulkanGfx {
    pub frames: FramePool,
    pub pipelines: PipelineSet,
    pub bindings: SceneBindings,
    pub gpu: Gpu,
}

/// No GPU: plain memory and a frame counter.
pub(crate) struct NullGfx {
    /// Arena blocks, by block number.
    pub blocks: Vec<Arc<PlainBlock>>,
    /// The append-only tables: styles, font instances, glyph info.
    pub tables: [Arc<PlainTable>; 3],
    pub last_submitted: u64,
    /// Stands in for the staging ring: table payloads and texture bytes go here and are
    /// dropped at the next frame.
    pub sink: VecSink,
}

pub(crate) enum Gfx {
    Vulkan(Box<VulkanGfx>),
    Null(NullGfx),
}

impl Gfx {
    /// Serial of the newest submitted frame; 0 before the first.
    pub fn last_submitted(&self) -> u64 {
        match self {
            Gfx::Vulkan(v) => v.frames.last_submitted(),
            Gfx::Null(n) => n.last_submitted,
        }
    }

    /// The frame `serial` in `slot` has completed: frees what it held, reads its GPU time.
    pub fn complete(&mut self, serial: u64, slot: usize) -> FrameTimes {
        match self {
            Gfx::Vulkan(v) => v.frames.complete(serial, slot),
            Gfx::Null(_) => FrameTimes { serial, ..Default::default() },
        }
    }

    /// Every frame up to `completed` has finished: retired GPU objects can go.
    pub fn reclaim(&mut self, completed: u64) {
        if let Gfx::Vulkan(v) = self {
            v.bindings.reclaim(completed);
        }
    }

    /// A further arena block: its number and the exclusive right to write it.
    pub fn new_block(&mut self) -> GpuResult<(u16, BlockGrant)> {
        match self {
            Gfx::Vulkan(v) => {
                let (block, grant) = v.gpu.create_arena_block()?;
                Ok((v.bindings.add_block(block)?, grant))
            }
            Gfx::Null(n) => {
                if n.blocks.len() >= MAX_BLOCKS as usize {
                    return Err(GpuError::Exhausted("arena blocks"));
                }
                let (block, grant) = PlainBlock::new(BLOCK_PRIMS);
                n.blocks.push(block);
                Ok(((n.blocks.len() - 1) as u16, grant))
            }
        }
    }

    /// Copies published prims out of an arena block. `false` if the block does not exist or the
    /// range lies outside it.
    pub fn read_prims(&self, block: u16, first: u32, out: &mut [Prim]) -> bool {
        match self {
            Gfx::Vulkan(v) => v.bindings.block(block).is_some_and(|b| b.read(first, out).is_ok()),
            Gfx::Null(n) => n.blocks.get(block as usize).is_some_and(|b| b.read(first, out).is_ok()),
        }
    }

    /// Waits for the GPU to finish everything submitted. Shutdown and tests only.
    pub fn wait_idle(&self) {
        if let Gfx::Vulkan(v) = self {
            let _ = v.gpu.wait_idle();
        }
    }

    pub fn gpu(&self) -> Option<&Gpu> {
        match self {
            Gfx::Vulkan(v) => Some(&v.gpu),
            Gfx::Null(_) => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Gfx::Null(_))
    }
}
