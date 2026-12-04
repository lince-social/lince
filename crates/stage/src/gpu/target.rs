//! Render targets: what a host hands to `compose`, and the off-screen target of the headless host.

use super::memory::{Buffer, Image, MemoryKind};
use super::{Gpu, GpuResult, VkCtx};
use ash::vk;

/// Colour format of SDR targets: 8-bit, sRGB-encoded values, blended in encoded space.
pub const SDR_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;

/// Colour format of a host's targets, opaque outside the GPU layer. The pipeline set is
/// created for the formats the hosts name, before the first frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetFormat(pub(crate) vk::Format);

/// The format of off-screen SDR targets.
pub const SDR_TARGET: TargetFormat = TargetFormat(SDR_FORMAT);

/// The image one frame is composed into: a scan-out buffer, a swapchain image or an off-screen
/// image. Plain handles; the host that produced it keeps the image alive.
#[derive(Clone, Copy, Debug)]
pub struct TargetImage {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    pub(crate) format: vk::Format,
    /// Layout the image rests in between frames and is returned to after the pass.
    pub(crate) rest_layout: vk::ImageLayout,
    pub width: u32,
    pub height: u32,
    /// How many frames ago this image last held a complete frame of this output; 0 = its
    /// contents are undefined and the frame must redraw everything.
    pub age: u8,
    /// Index of the image within its host (swapchain image index; 0 for a single image).
    pub index: u32,
    /// A scan-out buffer the display owns between frames (`gpu::scanout`): each frame takes it
    /// from the foreign queue family before its pass and gives it back after, as program
    /// buffers are (D-68).
    pub(crate) foreign: bool,
}

impl TargetImage {
    /// A target with no image behind it, for the null host: the Stage composes into it without
    /// recording anything. `age` is what the host tracked, as for a real image.
    pub fn null(width: u32, height: u32, age: u8) -> TargetImage {
        TargetImage {
            image: vk::Image::null(),
            view: vk::ImageView::null(),
            format: vk::Format::UNDEFINED,
            rest_layout: vk::ImageLayout::UNDEFINED,
            width,
            height,
            age,
            index: 0,
            foreign: false,
        }
    }
}

/// An off-screen colour image the headless host renders into.
#[derive(Debug)]
pub struct OffscreenTarget {
    image: Image,
}

impl OffscreenTarget {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> GpuResult<OffscreenTarget> {
        let image = Image::new(
            gpu,
            width,
            height,
            1,
            false,
            SDR_FORMAT,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            super::ledger::Owner::Targets,
        )?;
        Ok(OffscreenTarget { image })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.image.width, self.image.height)
    }

    /// The target for the next frame. `age` is what the host tracked for this image.
    pub fn target(&self, age: u8) -> TargetImage {
        TargetImage {
            image: self.image.handle,
            view: self.image.view,
            format: self.image.format,
            rest_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            width: self.image.width,
            height: self.image.height,
            age,
            index: 0,
            foreign: false,
        }
    }

    /// Reads the image back as tightly packed BGRA8 rows. Blocks until the GPU is done: tests
    /// and image dumps only, never the frame path. The image must have been rendered at least
    /// once (it is then in its rest layout).
    pub fn read_bgra(&self, gpu: &Gpu) -> GpuResult<Vec<u8>> {
        let shared = &gpu.shared;
        let dev = &shared.device;
        let (w, h) = self.size();
        let bytes = w as u64 * h as u64 * 4;
        let buffer = Buffer::with_owner(
            gpu,
            bytes,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::HostRead,
            super::ledger::Owner::Other,
        )?;
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };

        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(shared.queue_family)
            .flags(vk::CommandPoolCreateFlags::TRANSIENT);
        // SAFETY: a private, short-lived command pool used only on this thread.
        let pool =
            unsafe { dev.create_command_pool(&pool_info, None) }.ctx("vkCreateCommandPool")?;
        let result = (|| {
            let alloc = vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1);
            // SAFETY: the pool is live and owned by this function.
            let cb =
                unsafe { dev.allocate_command_buffers(&alloc) }.ctx("vkAllocateCommandBuffers")?[0];
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            let to_src = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .image(self.image.handle)
                .subresource_range(range)];
            let back = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_READ)
                .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
                .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .image(self.image.handle)
                .subresource_range(range)];
            let region = [vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width: w,
                    height: h,
                    depth: 1,
                })];
            // SAFETY: the command buffer is recorded and submitted on this thread only; the
            // image is in COLOR_ATTACHMENT_OPTIMAL (precondition), the buffer is large enough
            // for w × h × 4 bytes, and the function waits for completion before reading it.
            unsafe {
                dev.begin_command_buffer(cb, &begin)
                    .ctx("vkBeginCommandBuffer")?;
                dev.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().image_memory_barriers(&to_src),
                );
                dev.cmd_copy_image_to_buffer(
                    cb,
                    self.image.handle,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer.handle,
                    &region,
                );
                dev.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().image_memory_barriers(&back),
                );
                dev.end_command_buffer(cb).ctx("vkEndCommandBuffer")?;
                let cbs = [vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
                let submit = [vk::SubmitInfo2::default().command_buffer_infos(&cbs)];
                let queue = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
                dev.queue_submit2(*queue, &submit, vk::Fence::null())
                    .ctx("vkQueueSubmit2")?;
                dev.queue_wait_idle(*queue).ctx("vkQueueWaitIdle")?;
            }
            let mut out = vec![0u8; bytes as usize];
            buffer.read_into(0, &mut out)?;
            Ok(out)
        })();
        // SAFETY: the queue was drained above (or the submit failed), so the pool's command
        // buffer is not in use.
        unsafe { dev.destroy_command_pool(pool, None) };
        result
    }
}
