//! What the Stage draws with: a Vulkan device, or nothing at all (the null host).
//!
//! With no GPU the Stage runs exactly the same loop — transactions applied, poses sampled,
//! visibility, levels of detail, draw lists, damage, tables flushed, clocks armed, inputs routed —
//! and a frame "completes" the moment it is composed, at its virtual vblank. Content writes its
//! prims and tables into plain memory (`lince_wire::PlainBlock`, `PlainTable`), which the Stage
//! can read back to say what a frame would draw. That is what makes the Stage and Content
//! testable together without a device (DECISIONS.md D-60).

use crate::gpu::{
    BlockGrant, FrameFence, FramePool, FrameTimes, Gpu, GpuError, GpuResult, PipelineSet,
    SceneBindings,
};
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

/// Simulated GPU times of the null backend's frames (tests of the clock against a slow or late
/// GPU): the script's times in order, then `steady` for every later frame; 0 completes a frame at
/// once, as before. A frame with a time completes when the Stage thread's clock reaches it — a
/// test's virtual clock when one is installed (shell's DS-79, render's DR-77) — and a timer that
/// fires then stands in for its sync file (render's DR-62's test).
#[derive(Debug, Default)]
pub(crate) struct NullGpu {
    pub script: std::collections::VecDeque<u64>,
    pub steady: u64,
    /// When the simulated frame in each slot completes, on the Stage thread's clock; 0: none.
    pub done_at: [u64; crate::gpu::frame::FRAME_SLOTS],
}

impl NullGpu {
    /// The GPU time of the next frame, ns.
    pub fn next(&mut self) -> u64 {
        self.script.pop_front().unwrap_or(self.steady)
    }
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
    /// Texture ids handed out so far (no textures exist: surfaces are tested for their logic).
    pub next_tex: u32,
    /// Simulated GPU times (tests).
    pub gpu: NullGpu,
}

pub(crate) enum Gfx {
    Vulkan(Box<VulkanGfx>),
    Null(NullGfx),
}

impl Gfx {
    /// Frames submitted through the fast path (render's DR-58): replayed, and recorded for it.
    pub(crate) fn fast_counts(&self) -> (u64, u64) {
        match self {
            Gfx::Vulkan(v) => v.frames.fast_counts(),
            Gfx::Null(_) => (0, 0),
        }
    }

    /// The frames' timeline's eventfd, for the Stage's `epoll` set, edge-triggered (render's
    /// DR-60); `None` with no GPU or where every frame exports a sync file.
    pub(crate) fn fence_fd(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        match self {
            Gfx::Vulkan(v) => v.frames.fence_fd(),
            Gfx::Null(_) => None,
        }
    }

    /// The highest serial whose frame is done, of those watched on the timeline (DR-60).
    pub(crate) fn timeline_reached(&mut self) -> u64 {
        match self {
            Gfx::Vulkan(v) => v.frames.timeline_reached(),
            Gfx::Null(_) => 0,
        }
    }

    /// Frame `serial` is needed by `deadline_ns`, its vblank (DR-25): set on its sync file or its
    /// timeline point, where the driver uses deadlines.
    pub(crate) fn fence_deadline(&self, fence: &FrameFence, serial: u64, deadline_ns: u64) {
        let Gfx::Vulkan(v) = self else {
            return;
        };
        match fence {
            FrameFence::SyncFile(fd) if v.frames.fence_deadlines() => {
                let _ = crate::gpu::syncobj::set_fence_deadline(
                    std::os::fd::AsFd::as_fd(fd),
                    deadline_ns,
                );
            }
            FrameFence::Timeline => v.frames.fence_deadline(serial, deadline_ns),
            _ => {}
        }
    }

    /// Whether every step asked for is done: what a step made is taken over once it is done, and
    /// the next step asked for starts (DR-24, DR-82). Always with no GPU.
    pub fn late_pipelines_ready(&mut self) -> bool {
        match self {
            Gfx::Vulkan(v) => v.pipelines.poll_late(),
            Gfx::Null(_) => true,
        }
    }

    /// The World's pipelines are wanted (render's DR-82): made on first use.
    pub fn want_world_pipelines(&mut self) {
        if let Gfx::Vulkan(v) = self {
            v.pipelines.want_world();
        }
    }

    /// The capture formats' pipelines are wanted (DR-82).
    pub fn want_capture_pipelines(&mut self) {
        if let Gfx::Vulkan(v) = self {
            v.pipelines.want_capture();
        }
    }

    /// Whether the World's pipelines' step is done (made, or failed). Always with no GPU.
    pub fn world_pipelines_made(&self) -> bool {
        match self {
            Gfx::Vulkan(v) => v.pipelines.world_made(),
            Gfx::Null(_) => true,
        }
    }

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
            Gfx::Null(_) => FrameTimes {
                serial,
                ..Default::default()
            },
        }
    }

    /// Every frame up to `completed` has finished: retired GPU objects can go.
    pub fn reclaim(&mut self, completed: u64) {
        if let Gfx::Vulkan(v) = self {
            v.bindings.reclaim(completed);
        }
    }

    /// Stage and Content share the fixed set of arena bindings.
    pub(crate) fn can_add_block(&self) -> bool {
        let count = match self {
            Gfx::Vulkan(v) => v.bindings.block_count(),
            Gfx::Null(n) => n.blocks.len(),
        };
        count < MAX_BLOCKS as usize
    }

    /// A further arena block: its number and the exclusive right to write it.
    pub fn new_block(&mut self) -> GpuResult<(u16, BlockGrant)> {
        if !self.can_add_block() {
            return Err(GpuError::Exhausted("arena blocks"));
        }
        match self {
            Gfx::Vulkan(v) => {
                let (block, grant) = v.gpu.create_arena_block()?;
                Ok((v.bindings.add_block(block)?, grant))
            }
            Gfx::Null(n) => {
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
            Gfx::Vulkan(v) => v
                .bindings
                .block(block)
                .is_some_and(|b| b.read(first, out).is_ok()),
            Gfx::Null(n) => n
                .blocks
                .get(block as usize)
                .is_some_and(|b| b.read(first, out).is_ok()),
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

    /// The dmabuf formats this backend samples. With no GPU: the linear 8-bit RGB formats, so
    /// that surface logic can be tested.
    pub fn dmabuf_formats(&self) -> crate::surfaces::DmabufFormats {
        match self {
            Gfx::Vulkan(v) => v.bindings.textures.dmabuf_formats(),
            Gfx::Null(_) => {
                use crate::surfaces::drm_format as f;
                crate::surfaces::DmabufFormats {
                    main_device: 0,
                    formats: [f::ARGB8888, f::XRGB8888]
                        .into_iter()
                        .map(|c| (c, vec![f::MOD_LINEAR]))
                        .collect(),
                }
            }
        }
    }

    /// Imports a program's dmabuf; its texture index.
    pub fn import_dmabuf(
        &mut self,
        desc: &crate::surfaces::DmabufDesc,
    ) -> Result<u32, crate::surfaces::ImportError> {
        match self {
            Gfx::Vulkan(v) => v.bindings.textures.import_dmabuf(desc),
            Gfx::Null(n) => {
                if crate::surfaces::drm_format::info(desc.fourcc).is_none()
                    || desc.planes.is_empty()
                {
                    return Err(crate::surfaces::ImportError::Unsupported {
                        fourcc: desc.fourcc,
                        modifier: desc.modifier,
                    });
                }
                n.next_tex += 1;
                Ok(n.next_tex)
            }
        }
    }

    /// A texture the Stage writes by copies (a shared-memory window, an image).
    pub fn create_owned(&mut self, width: u32, height: u32, fourcc: u32) -> GpuResult<u32> {
        match self {
            Gfx::Vulkan(v) => {
                let VulkanGfx { bindings, gpu, .. } = &mut **v;
                bindings.textures.create_owned(gpu, width, height, fourcc)
            }
            Gfx::Null(n) => {
                n.next_tex += 1;
                Ok(n.next_tex)
            }
        }
    }

    /// Places one of Content's pictures (made on the image worker) into the texture array: its
    /// index, or `None` when every element is taken. With no GPU there is no picture to place
    /// and an index is handed out all the same.
    pub fn place_image(&mut self, image: Option<crate::gpu::ImageTexture>) -> Option<u32> {
        match self {
            Gfx::Vulkan(v) => image.and_then(|i| v.bindings.textures.place_image(i).ok()),
            Gfx::Null(n) => {
                n.next_tex += 1;
                Some(n.next_tex)
            }
        }
    }

    /// Drops a texture once the frames that may sample it have completed.
    pub fn drop_texture(&mut self, tex: u32) {
        if let Gfx::Vulkan(v) = self {
            let last = v.frames.last_submitted();
            v.bindings.textures.drop_texture(tex, last);
        }
    }

    /// Host memory for a shared-memory window's rows.
    pub fn upload_mem(&self, len: usize) -> GpuResult<super::windows::UploadMem> {
        match self {
            Gfx::Vulkan(v) => Ok(super::windows::UploadMem::Gpu(
                crate::gpu::UploadBuffer::new(
                    &v.gpu,
                    len,
                    crate::gpu::ledger::Owner::WindowUploads,
                )?,
            )),
            Gfx::Null(_) => Ok(super::windows::UploadMem::Plain(vec![0; len])),
        }
    }
}
