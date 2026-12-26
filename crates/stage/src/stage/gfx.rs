#[cfg(target_os = "linux")]
use crate::gpu::FrameFence;
use crate::gpu::{
    BlockGrant, FramePool, FrameTimes, Gpu, GpuError, GpuResult, PipelineSet, SceneBindings,
};
use crate::scene::table::VecSink;
use crate::scene::types::{BLOCK_PRIMS, MAX_BLOCKS, Prim};
use lince_wire::{PlainBlock, PlainTable};
use std::sync::Arc;

pub(crate) struct VulkanGfx {
    pub frames: FramePool,
    pub pipelines: PipelineSet,
    pub bindings: SceneBindings,
    pub gpu: Gpu,
}

#[derive(Debug, Default)]
pub(crate) struct NullGpu {
    #[cfg(target_os = "linux")]
    pub script: std::collections::VecDeque<u64>,
    #[cfg(target_os = "linux")]
    pub steady: u64,
    pub done_at: [u64; crate::gpu::frame::FRAME_SLOTS],
}

#[cfg(target_os = "linux")]
impl NullGpu {
    pub fn next(&mut self) -> u64 {
        self.script.pop_front().unwrap_or(self.steady)
    }
}

pub(crate) struct NullGfx {
    pub blocks: Vec<Arc<PlainBlock>>,
    pub tables: [Arc<PlainTable>; 3],
    pub last_submitted: u64,
    pub sink: VecSink,
    pub next_tex: u32,
    pub gpu: NullGpu,
}

pub(crate) enum Gfx {
    Vulkan(Box<VulkanGfx>),
    Null(NullGfx),
}

impl Gfx {
    pub(crate) fn fast_counts(&self) -> (u64, u64) {
        match self {
            Gfx::Vulkan(v) => v.frames.fast_counts(),
            Gfx::Null(_) => (0, 0),
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn fence_fd(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        match self {
            Gfx::Vulkan(v) => v.frames.fence_fd(),
            Gfx::Null(_) => None,
        }
    }

    pub(crate) fn timeline_reached(&mut self) -> u64 {
        match self {
            Gfx::Vulkan(v) => v.frames.timeline_reached(),
            Gfx::Null(_) => 0,
        }
    }

    #[cfg(target_os = "linux")]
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

    pub fn late_pipelines_ready(&mut self) -> bool {
        match self {
            Gfx::Vulkan(v) => v.pipelines.poll_late(),
            Gfx::Null(_) => true,
        }
    }

    pub fn want_world_pipelines(&mut self) {
        if let Gfx::Vulkan(v) = self {
            v.pipelines.want_world();
        }
    }

    pub fn want_capture_pipelines(&mut self) {
        if let Gfx::Vulkan(v) = self {
            v.pipelines.want_capture();
        }
    }

    pub fn world_pipelines_made(&self) -> bool {
        match self {
            Gfx::Vulkan(v) => v.pipelines.world_made(),
            Gfx::Null(_) => true,
        }
    }

    pub fn last_submitted(&self) -> u64 {
        match self {
            Gfx::Vulkan(v) => v.frames.last_submitted(),
            Gfx::Null(n) => n.last_submitted,
        }
    }

    pub fn complete(&mut self, serial: u64, slot: usize) -> FrameTimes {
        match self {
            Gfx::Vulkan(v) => v.frames.complete(serial, slot),
            Gfx::Null(_) => FrameTimes {
                serial,
                ..Default::default()
            },
        }
    }

    pub fn reclaim(&mut self, completed: u64) {
        if let Gfx::Vulkan(v) = self {
            v.bindings.reclaim(completed);
        }
    }

    pub(crate) fn can_add_block(&self) -> bool {
        let count = match self {
            Gfx::Vulkan(v) => v.bindings.block_count(),
            Gfx::Null(n) => n.blocks.len(),
        };
        count < MAX_BLOCKS as usize
    }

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

    pub fn place_image(&mut self, image: Option<crate::gpu::ImageTexture>) -> Option<u32> {
        match self {
            Gfx::Vulkan(v) => image.and_then(|i| v.bindings.textures.place_image(i).ok()),
            Gfx::Null(n) => {
                n.next_tex += 1;
                Some(n.next_tex)
            }
        }
    }

    pub fn drop_texture(&mut self, tex: u32) {
        if let Gfx::Vulkan(v) = self {
            let last = v.frames.last_submitted();
            v.bindings.textures.drop_texture(tex, last);
        }
    }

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
