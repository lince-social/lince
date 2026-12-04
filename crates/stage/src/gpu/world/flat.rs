//! A splat cloud's cached image in a flat view on the GPU (C9.5; this crate's DW-3): one image per
//! (cloud, flat view), rendered tile by tile with the flat splat pipeline into a second image while
//! the first stays on screen, then drawn as one quad over its region.

use super::{LayerImage, OVER_FORMAT, SplatBuffers, WorldBuffers, WorldPipelines, layer_image};
use crate::gpu::frame::WorldRecorder;
use crate::gpu::memory::{Buffer, MemoryKind};
use crate::gpu::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use lince_world::gpu::SplatViewGpu;

/// One cached image (premultiplied, display-referred, World W-44) and where the scene's texture
/// array names it.
pub struct FlatImageGpu {
    image: LayerImage,
    pub size: [u32; 2],
    pub tex: u32,
    /// Cleared to transparent by the refresh's first tile.
    pub(crate) started: bool,
    /// Left readable (`SHADER_READ_ONLY_OPTIMAL`) by the refresh's last tile.
    pub(crate) readable: bool,
}

impl std::fmt::Debug for FlatImageGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlatImageGpu")
            .field("size", &self.size)
            .field("tex", &self.tex)
            .finish()
    }
}

impl FlatImageGpu {
    /// A `w × h` image placed in the scene's texture array.
    pub fn new(
        gpu: &Gpu,
        textures: &mut crate::gpu::TextureSet,
        w: u32,
        h: u32,
    ) -> GpuResult<FlatImageGpu> {
        let image = layer_image(
            gpu,
            w.max(1),
            h.max(1),
            1,
            OVER_FORMAT,
            OVER_FORMAT,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            false,
        )?;
        let tex = textures
            .place_external(image.sample, [w.max(1), h.max(1)])
            .ok_or(GpuError::Exhausted("texture slots"))?;
        Ok(FlatImageGpu {
            image,
            size: [w.max(1), h.max(1)],
            tex,
            started: false,
            readable: false,
        })
    }
}

/// The order buffer of a refresh (its tiles' keys one after another) and the set of its passes.
pub struct FlatDraw {
    shared: std::sync::Arc<crate::gpu::device::DeviceShared>,
    pub(crate) order: Buffer,
    pub(crate) capacity: u32,
    pool: vk::DescriptorPool,
    pub(crate) set: vk::DescriptorSet,
    /// The world's growable buffers its set names ([`WorldBuffers::arrays`]).
    pub(crate) arrays: u64,
}

impl std::fmt::Debug for FlatDraw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlatDraw")
            .field("capacity", &self.capacity)
            .finish_non_exhaustive()
    }
}

impl FlatDraw {
    /// An order buffer of `capacity` keys and the set naming the tiles' view blocks in `staging`,
    /// the world's objects and the cloud's buffers.
    pub fn new(
        gpu: &Gpu,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        world: &WorldBuffers,
        cloud: &SplatBuffers,
        capacity: u32,
    ) -> GpuResult<FlatDraw> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let capacity = capacity.max(1);
        let order = Buffer::new(
            gpu,
            capacity as u64 * 4,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::DeviceOnly,
        )?;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                descriptor_count: 1,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 4,
            },
        ];
        let pi = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&sizes);
        // SAFETY: valid create info; destroyed in Drop.
        let pool = unsafe { dev.create_descriptor_pool(&pi, None) }
            .ctx("vkCreateDescriptorPool (flat splats)")?;
        let mut this = FlatDraw {
            shared: shared.clone(),
            order,
            capacity,
            pool,
            set: vk::DescriptorSet::null(),
            arrays: world.arrays,
        };
        let layouts = [pipes.flat_set_layout];
        let ai = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&layouts);
        // SAFETY: the pool has room for this one set.
        this.set = unsafe { dev.allocate_descriptor_sets(&ai) }
            .ctx("vkAllocateDescriptorSets (flat splats)")?[0];
        let whole = |b: &Buffer| {
            [vk::DescriptorBufferInfo {
                buffer: b.handle,
                offset: 0,
                range: vk::WHOLE_SIZE,
            }]
        };
        let view = [vk::DescriptorBufferInfo {
            buffer: staging,
            offset: 0,
            range: size_of::<SplatViewGpu>() as u64,
        }];
        let (objects, chunks, arena, order) = (
            whole(&world.objects),
            whole(&cloud.chunks),
            whole(&cloud.arena),
            whole(&this.order),
        );
        let set = this.set;
        let w = |binding: u32, ty: vk::DescriptorType| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(ty)
        };
        let writes = [
            w(0, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&view),
            w(1, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&objects),
            w(2, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&chunks),
            w(3, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&arena),
            w(4, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&order),
        ];
        // SAFETY: the set is fresh and bound nowhere; the buffers outlive it (the owner drops this
        // past its last frame, before the world's and the cloud's buffers).
        unsafe { dev.update_descriptor_sets(&writes, &[]) };
        Ok(this)
    }
}

impl Drop for FlatDraw {
    fn drop(&mut self) {
        // SAFETY: dropped past the last frame that used it; destroying the pool frees its set.
        unsafe { self.shared.device.destroy_descriptor_pool(self.pool, None) };
    }
}

/// One tile of a refresh: the keys `first .. first + count` of `draw`'s order into the pixel
/// rectangle `px = [x, y, w, h]` of `img`, its view block at `view_off`. The refresh's first tile
/// clears the image to transparent. A tile outside the image or a range past the order buffer
/// draws nothing (DR-22).
#[allow(clippy::too_many_arguments, reason = "the parts of one tile")]
pub(crate) fn flat_tile(
    rec: &WorldRecorder<'_>,
    img: &mut FlatImageGpu,
    px: [u32; 4],
    draw: &FlatDraw,
    view_off: u32,
    first: u32,
    count: u32,
) {
    use vk::AccessFlags2 as A;
    use vk::ImageLayout as L;
    use vk::PipelineStageFlags2 as S;
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let full = vk::Rect2D {
        offset: vk::Offset2D { x: 0, y: 0 },
        extent: vk::Extent2D {
            width: img.size[0],
            height: img.size[1],
        },
    };
    if !img.started {
        let b = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(S::NONE)
            .dst_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ)
            .old_layout(L::UNDEFINED)
            .new_layout(L::COLOR_ATTACHMENT_OPTIMAL)
            .image(img.image.image)
            .subresource_range(range)];
        let clear = [vk::RenderingAttachmentInfo::default()
            .image_view(img.image.attach)
            .image_layout(L::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue { float32: [0.0; 4] },
            })
            .store_op(vk::AttachmentStoreOp::STORE)];
        let info = vk::RenderingInfo::default()
            .render_area(full)
            .layer_count(1)
            .color_attachments(&clear);
        // SAFETY: recording outside any pass; the image is fresh (UNDEFINED) and in the layout the
        // barrier names before the rendering instance that clears it.
        unsafe {
            rec.dev.cmd_pipeline_barrier2(
                rec.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            );
            rec.dev.cmd_begin_rendering(rec.cb, &info);
            rec.dev.cmd_end_rendering(rec.cb);
        }
        img.started = true;
    }
    let inside_image = px[2] > 0
        && px[3] > 0
        && px[0].checked_add(px[2]).is_some_and(|x| x <= img.size[0])
        && px[1].checked_add(px[3]).is_some_and(|y| y <= img.size[1]);
    let inside_order = first
        .checked_add(count)
        .is_some_and(|end| end <= draw.capacity);
    debug_assert!(
        inside_image && inside_order,
        "a flat tile past its image or its order: {px:?} {first} {count}"
    );
    if !inside_image || !inside_order || count == 0 {
        return;
    }
    let b = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(A::COLOR_ATTACHMENT_WRITE)
        .dst_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
        .dst_access_mask(A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ)];
    let colour = [vk::RenderingAttachmentInfo::default()
        .image_view(img.image.attach)
        .image_layout(L::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::LOAD)
        .store_op(vk::AttachmentStoreOp::STORE)];
    let area = vk::Rect2D {
        offset: vk::Offset2D {
            x: px[0] as i32,
            y: px[1] as i32,
        },
        extent: vk::Extent2D {
            width: px[2],
            height: px[3],
        },
    };
    let info = vk::RenderingInfo::default()
        .render_area(area)
        .layer_count(1)
        .color_attachments(&colour);
    let vp = [vk::Viewport {
        x: px[0] as f32,
        y: px[1] as f32,
        width: px[2] as f32,
        height: px[3] as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    }];
    // SAFETY: the image is in COLOR_ATTACHMENT_OPTIMAL (cleared above or by an earlier tile of this
    // refresh); the pipeline was made for its format; the set names live buffers; the view block
    // lies in this frame's staging slice; the instance range was checked against the order buffer.
    unsafe {
        let dev = rec.dev;
        dev.cmd_pipeline_barrier2(rec.cb, &vk::DependencyInfo::default().memory_barriers(&b));
        dev.cmd_begin_rendering(rec.cb, &info);
        dev.cmd_set_viewport(rec.cb, 0, &vp);
        dev.cmd_set_scissor(rec.cb, 0, &[area]);
        dev.cmd_bind_pipeline(rec.cb, vk::PipelineBindPoint::GRAPHICS, rec.pipelines.flat);
        dev.cmd_bind_descriptor_sets(
            rec.cb,
            vk::PipelineBindPoint::GRAPHICS,
            rec.pipelines.flat_layout,
            0,
            &[draw.set],
            &[view_off],
        );
        dev.cmd_draw(rec.cb, 4, count, 0, first);
        dev.cmd_end_rendering(rec.cb);
    }
}

/// The refresh's last tile is drawn: the image becomes readable by the output pass's blit.
pub(crate) fn flat_finish(rec: &WorldRecorder<'_>, img: &mut FlatImageGpu) {
    use vk::AccessFlags2 as A;
    use vk::ImageLayout as L;
    use vk::PipelineStageFlags2 as S;
    if !img.started || img.readable {
        return;
    }
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let b = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(A::COLOR_ATTACHMENT_WRITE)
        .dst_stage_mask(S::FRAGMENT_SHADER)
        .dst_access_mask(A::SHADER_SAMPLED_READ)
        .old_layout(L::COLOR_ATTACHMENT_OPTIMAL)
        .new_layout(L::SHADER_READ_ONLY_OPTIMAL)
        .image(img.image.image)
        .subresource_range(range)];
    // SAFETY: recording outside any pass; the image was rendered in COLOR_ATTACHMENT_OPTIMAL.
    unsafe {
        rec.dev.cmd_pipeline_barrier2(
            rec.cb,
            &vk::DependencyInfo::default().image_memory_barriers(&b),
        )
    };
    img.readable = true;
}
