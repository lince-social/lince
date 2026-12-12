//! F5's effect slices on the GPU (`04c` C8; the 3D workstream's DW-27, DW-28): a program's
//! pipeline — the World's tile program (`lince_world::effect::program`, W-77) for an effect image
//! in [`OVER_FORMAT`], its tile's inputs as immediates, no descriptor set —, an effect view's ring
//! of two images (made on the effects worker, placed in the scene's texture array on the Stage
//! thread), and what a slice records into an image: its start, its tiles, its finish. The Stage's
//! scheduler (`stage/spatial/effect.rs`) submits slices on render's DR-80.
//!
//! ```text
//! a slice (its own submission, after a frame's or alone):
//!   per image it starts:   UNDEFINED → COLOR_ATTACHMENT (after the frames that sampled it as
//!                          the front image, earlier on the one queue)
//!   per tile:              the program over the tile's pixels (the scissor), the rest kept
//!   per image it finishes: COLOR_ATTACHMENT → SHADER_READ_ONLY (the frames after it sample it)
//! ```

use super::{LayerImage, OVER_FORMAT, create_pass, layer_image, world_mapped};
use crate::gpu::device::DeviceShared;
use crate::gpu::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use lince_world::effect::inputs::EffectInputsTileGpu;
use lince_world::effect::{EffectTileGpu, TILE_FRAGMENT, TILE_VERTEX};
use lince_world::shaders::{Blend, Cull, PassDesc, Topology};
use std::sync::Arc;

/// A mesh effect's picture drawn by the GPU (render's DR-117; gated: `mesh-motion`).
mod mesh;
pub(crate) use mesh::mesh_tiles;

/// The two images of an effect view's ring (`04c` C8), made on the effects worker: mapped and given
/// their pages there on an integrated GPU (DW-26's reason), device-only on a discrete one.
pub struct EffectRingMemory {
    images: [LayerImage; 2],
    size: [u32; 2],
    /// The depth image a mesh picture's tiles test against (`with_depth`; DR-117).
    depth: Option<LayerImage>,
}

impl std::fmt::Debug for EffectRingMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectRingMemory")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl EffectRingMemory {
    /// Two `w × h` images in the `over` format (premultiplied RGBA8), rendered by tiles and sampled:
    /// as written by a Surface prim (the scene blends in encoded space), or decoded from sRGB for a
    /// world material (`srgb`: the world's lighting is linear, DW-31).
    pub fn new(gpu: &Gpu, w: u32, h: u32, srgb: bool) -> GpuResult<EffectRingMemory> {
        let (w, h) = (w.max(1), h.max(1));
        let mapped = world_mapped(gpu).1;
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_SRC;
        let sample = if srgb {
            vk::Format::R8G8B8A8_SRGB
        } else {
            OVER_FORMAT
        };
        let a = layer_image(gpu, w, h, 1, OVER_FORMAT, sample, usage, mapped)?;
        let b = layer_image(gpu, w, h, 1, OVER_FORMAT, sample, usage, mapped)?;
        Ok(EffectRingMemory {
            images: [a, b],
            size: [w, h],
            depth: None,
        })
    }

    /// The ring with a depth image of its size, for a mesh picture's tiles (DR-117; gated:
    /// `mesh-motion`): one for both images, slices drawing one at a time.
    pub fn with_depth(mut self, gpu: &Gpu) -> GpuResult<EffectRingMemory> {
        self.depth = Some(mesh::depth_image(gpu, self.size[0], self.size[1])?);
        Ok(self)
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Bytes of the two images, about (measurements).
    pub fn bytes(&self) -> u64 {
        2 * u64::from(self.size[0]) * u64::from(self.size[1]) * 4
    }
}

/// An effect view's ring on the Stage thread: its two images, each named by a slot of the scene's
/// texture array. Retired past the last frame that sampled it and the last slice that drew it.
pub struct EffectRing {
    images: [LayerImage; 2],
    pub size: [u32; 2],
    pub tex: [u32; 2],
    /// A mesh picture's depth image (DR-117), sampled by nothing.
    depth: Option<LayerImage>,
}

impl std::fmt::Debug for EffectRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectRing")
            .field("size", &self.size)
            .field("tex", &self.tex)
            .finish_non_exhaustive()
    }
}

impl EffectRing {
    /// The ring whose images the worker made, placed in the scene's texture array.
    pub fn from_memory(
        textures: &mut crate::gpu::TextureSet,
        mem: EffectRingMemory,
    ) -> GpuResult<EffectRing> {
        let EffectRingMemory {
            images,
            size,
            depth,
        } = mem;
        let a = textures
            .place_external(images[0].sample, size)
            .ok_or(GpuError::Exhausted("texture slots"))?;
        let Some(b) = textures.place_external(images[1].sample, size) else {
            textures.drop_texture(a, 0);
            return Err(GpuError::Exhausted("texture slots"));
        };
        Ok(EffectRing {
            images,
            size,
            tex: [a, b],
            depth,
        })
    }

    /// The view tiles render image `i` through.
    pub(crate) fn attach(&self, i: usize) -> vk::ImageView {
        self.images[i & 1].attach
    }

    /// The view frames sample image `i` through (a world material's texture slot, DW-31).
    pub(crate) fn sample(&self, i: usize) -> vk::ImageView {
        self.images[i & 1].sample
    }

    /// Image `i` (tests read it back).
    pub(crate) fn image(&self, i: usize) -> vk::Image {
        self.images[i & 1].image
    }

    /// Bytes of the two images, about (measurements).
    pub fn bytes(&self) -> u64 {
        2 * u64::from(self.size[0]) * u64::from(self.size[1]) * 4
    }
}

const COLOUR: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

/// A slice starts drawing into image `i` of `ring`: it becomes a colour attachment, after the
/// frames earlier on the queue that sampled it — what it held kept (`keep`: an image whose earlier
/// tiles an earlier slice drew, left shader-readable) or discarded (its first tile: every tile is
/// drawn again).
pub(crate) fn effect_begin(
    dev: &ash::Device,
    cb: vk::CommandBuffer,
    ring: &EffectRing,
    i: usize,
    keep: bool,
) {
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as S;
    let b = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::FRAGMENT_SHADER)
        .dst_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
        .dst_access_mask(A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ)
        .old_layout(if keep {
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
        } else {
            vk::ImageLayout::UNDEFINED
        })
        .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .image(ring.image(i))
        .subresource_range(COLOUR)];
    // SAFETY: recording outside any pass into `cb`; the image is live (its ring is retired only
    // past the last submission that names it); its old contents are not needed.
    unsafe {
        dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().image_memory_barriers(&b))
    };
}

/// A slice is done with image `i` of `ring` (every slice that drew into an image leaves it so, its
/// last tile or not: a set that names it — a world material's texture slot — finds it
/// shader-readable whenever a frame runs): the frames after it may sample it.
pub(crate) fn effect_finish(dev: &ash::Device, cb: vk::CommandBuffer, ring: &EffectRing, i: usize) {
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as S;
    let b = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(A::COLOR_ATTACHMENT_WRITE)
        .dst_stage_mask(S::FRAGMENT_SHADER)
        .dst_access_mask(A::SHADER_SAMPLED_READ)
        .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        .image(ring.image(i))
        .subresource_range(COLOUR)];
    // SAFETY: recording outside any pass into `cb`; the image was started by this slice or an
    // earlier one (`effect_begin`) and is a colour attachment since.
    unsafe {
        dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().image_memory_barriers(&b))
    };
}

/// The bytes of a ring image of `size` px read out as RGBA8, rows without padding; `None` when
/// the product does not fit a `u64` (no image the Stage makes comes near).
pub(crate) fn effect_read_bytes(size: [u32; 2]) -> Option<u64> {
    u64::from(size[0])
        .checked_mul(u64::from(size[1]))?
        .checked_mul(4)
}

/// A slice copies image `i` of `ring` — finished, left shader-readable by the slice that drew
/// its last tile — into `buffer` for the CPU (render's DR-114; gated: `effect-readback`): the
/// image becomes a transfer source, its pixels are copied whole from the buffer's start, and it
/// is shader-readable again when the slice ends, as every slice leaves an image; the buffer is
/// then the host's to read once the slice has completed. Outside any pass, into command buffer
/// `cb`. Whether anything was recorded: nothing for a buffer smaller than the image's bytes
/// ([`effect_read_bytes`]) or an image with no pixels.
///
/// Never run or validated: validate on lavapipe (validation and GPU-assisted validation) before
/// first real-GPU use.
pub(crate) fn effect_read(
    dev: &ash::Device,
    cb: vk::CommandBuffer,
    ring: &EffectRing,
    i: usize,
    buffer: &crate::gpu::memory::Buffer,
) -> bool {
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as S;
    if effect_read_bytes(ring.size).is_none_or(|b| b == 0 || b > buffer.size()) {
        return false;
    }
    let to_source = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::FRAGMENT_SHADER)
        .dst_stage_mask(S::COPY)
        .dst_access_mask(A::TRANSFER_READ)
        .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
        .image(ring.image(i))
        .subresource_range(COLOUR)];
    let region = [vk::BufferImageCopy::default()
        .buffer_offset(0)
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        })
        .image_extent(vk::Extent3D {
            width: ring.size[0],
            height: ring.size[1],
            depth: 1,
        })];
    let to_sampled = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::COPY)
        .src_access_mask(A::TRANSFER_READ)
        .dst_stage_mask(S::FRAGMENT_SHADER)
        .dst_access_mask(A::SHADER_SAMPLED_READ)
        .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        .image(ring.image(i))
        .subresource_range(COLOUR)];
    let to_host = [vk::BufferMemoryBarrier2::default()
        .src_stage_mask(S::COPY)
        .src_access_mask(A::TRANSFER_WRITE)
        .dst_stage_mask(S::HOST)
        .dst_access_mask(A::HOST_READ)
        .buffer(buffer.handle)
        .offset(0)
        .size(vk::WHOLE_SIZE)];
    // SAFETY: recording outside any pass into `cb`. The image is live (its ring is retired only
    // past the last submission that names it), was made with `TRANSFER_SRC` usage
    // (`EffectRingMemory::new`) and is in SHADER_READ_ONLY_OPTIMAL: the slice that drew its last
    // tile left it so (`effect_finish`) and has completed, and no slice has started it again
    // (the caller copies only a view's front image, with no other slice in flight). The buffer
    // was made with `TRANSFER_DST` usage and holds the image's width × height × 4 bytes from
    // offset 0 (checked above); the caller reads it only after this slice has completed and
    // records no other copy into it before then.
    unsafe {
        dev.cmd_pipeline_barrier2(
            cb,
            &vk::DependencyInfo::default().image_memory_barriers(&to_source),
        );
        dev.cmd_copy_image_to_buffer(
            cb,
            ring.image(i),
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            buffer.handle,
            &region,
        );
        dev.cmd_pipeline_barrier2(
            cb,
            &vk::DependencyInfo::default()
                .image_memory_barriers(&to_sampled)
                .buffer_memory_barriers(&to_host),
        );
    }
    true
}

/// An effect program's pipeline (flat and albedo programs: a tile writes its pixels of the image,
/// premultiplied, replacing what was there). Made off the Stage thread; dropped past its last
/// slice.
pub struct EffectPipeline {
    shared: Arc<DeviceShared>,
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) pipeline: vk::Pipeline,
    /// The program's expression bound (W-76): a tile's worst case is its pixels × this × U13.
    pub ops_bound: u32,
    /// Whether its tile's immediates are the 80 bytes of `EffectInputsTileGpu` (a program whose
    /// `shade` takes the effect's numeric readings, render's DR-113; gated) instead of
    /// `EffectTileGpu`'s 16: the size of the layout's one range, and of what [`effect_tiles`]
    /// pushes for it.
    pub(crate) inputs: bool,
    /// A mesh picture's pipeline (DR-117; gated: `mesh-motion`): the vertices one draw takes. Its
    /// tiles are recorded by [`mesh_tiles`], into a ring with a depth image.
    pub(crate) mesh: Option<u32>,
}

impl std::fmt::Debug for EffectPipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectPipeline")
            .field("ops_bound", &self.ops_bound)
            .finish_non_exhaustive()
    }
}

impl EffectPipeline {
    /// The pipeline of `program`, the WGSL `effect::program` made of a checked source (the user's
    /// functions and the engine's entry points), translated with the Stage's naga and options.
    pub fn new(gpu: &Gpu, program: &str, ops_bound: u32) -> GpuResult<EffectPipeline> {
        Self::with_block(gpu, program, ops_bound, false)
    }

    /// [`EffectPipeline::new`] for a program whose tile block is `EffectInputsTileGpu` when
    /// `inputs` (`lince_world::effect::inputs::program`, render's DR-113): the layout's range is
    /// that block's 80 bytes, refused on a device whose immediates are smaller. Called with
    /// `inputs` only behind the gate of unvalidated GPU paths (`effect-inputs`): validate on
    /// lavapipe (validation and GPU-assisted validation) before first real-GPU use.
    pub fn with_block(
        gpu: &Gpu,
        program: &str,
        ops_bound: u32,
        inputs: bool,
    ) -> GpuResult<EffectPipeline> {
        use crate::gpu::shaders::{check, to_spirv};
        let block = if inputs {
            size_of::<EffectInputsTileGpu>() as u32
        } else {
            size_of::<EffectTileGpu>() as u32
        };
        if inputs && block > gpu.shared.info.max_push_constants_size {
            return Err(GpuError::Missing(format!(
                "{block} bytes of immediates for an effect's inputs"
            )));
        }
        let checked = check(program, "effect")?;
        let vs = to_spirv(&checked, naga::ShaderStage::Vertex, TILE_VERTEX)?;
        let fs = to_spirv(&checked, naga::ShaderStage::Fragment, TILE_FRAGMENT)?;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let range = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::FRAGMENT,
            offset: 0,
            size: block,
        }];
        let li = vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&range);
        // SAFETY: valid create info; destroyed in Drop (the pipeline below with it).
        let layout = unsafe { dev.create_pipeline_layout(&li, None) }
            .ctx("vkCreatePipelineLayout (effect)")?;
        let mut this = EffectPipeline {
            shared: shared.clone(),
            layout,
            pipeline: vk::Pipeline::null(),
            ops_bound,
            inputs,
            mesh: None,
        };
        let pass = PassDesc {
            name: "effect-tile",
            source: "",
            vertex: TILE_VERTEX,
            fragment: Some(TILE_FRAGMENT),
            topology: Topology::TriangleList,
            cull: Cull::None,
            front_face_clockwise: true,
            depth_test: None,
            depth_write: false,
            depth_bias: None,
            blend: Blend::Opaque,
            colour: true,
            bindings: &[],
        };
        this.pipeline = create_pass(
            dev,
            vk::PipelineCache::null(),
            layout,
            &pass,
            &vs,
            Some(&fs),
            (Some(OVER_FORMAT), None),
        )?;
        Ok(this)
    }
}

impl Drop for EffectPipeline {
    fn drop(&mut self) {
        // SAFETY: dropped past the last slice that used it (or with the queue idle); null handles
        // are skipped.
        unsafe {
            let dev = &self.shared.device;
            if self.pipeline != vk::Pipeline::null() {
                dev.destroy_pipeline(self.pipeline, None);
            }
            dev.destroy_pipeline_layout(self.layout, None);
        }
    }
}

/// Tiles of one image in one slice (`04c` C8): `pipe`'s program over each tile's pixels `[x, y, w,
/// h]` of the effect image `view` (`size` px, in `COLOR_ATTACHMENT_OPTIMAL`), the image's other
/// pixels kept, at time `t`. One rendering instance over the tiles' bounding box (its other pixels
/// loaded and stored as they were), then a scissor and one three-vertex draw per tile. Outside any
/// pass, into command buffer `cb`. A tile outside the image draws nothing.
///
/// `inputs` are the effect's numeric readings and their presence flags: pushed after the image's
/// size and the time for a pipeline whose block holds them ([`EffectPipeline::with_block`],
/// render's DR-113; gated), not looked at for any other.
#[allow(
    clippy::too_many_arguments,
    reason = "the recording's device, command buffer, pipeline, target and the effect's inputs"
)]
pub(crate) fn effect_tiles(
    dev: &ash::Device,
    cb: vk::CommandBuffer,
    pipe: &EffectPipeline,
    view: vk::ImageView,
    size: [u32; 2],
    tiles: &[[u32; 4]],
    t: f32,
    inputs: &lince_wire::effect_inputs::EffectInputs,
) -> bool {
    let inside = |tile: &[u32; 4]| {
        tile[2] > 0
            && tile[3] > 0
            && tile[0].checked_add(tile[2]).is_some_and(|x| x <= size[0])
            && tile[1].checked_add(tile[3]).is_some_and(|y| y <= size[1])
    };
    debug_assert!(
        tiles.iter().all(inside),
        "an effect tile past its image: {tiles:?} of {size:?}"
    );
    let Some([x0, y0, x1, y1]) =
        tiles
            .iter()
            .filter(|t| inside(t))
            .fold(None, |b: Option<[u32; 4]>, t| {
                let (tx1, ty1) = (t[0] + t[2], t[1] + t[3]);
                Some(b.map_or([t[0], t[1], tx1, ty1], |b| {
                    [b[0].min(t[0]), b[1].min(t[1]), b[2].max(tx1), b[3].max(ty1)]
                }))
            })
    else {
        return false;
    };
    let colour = [vk::RenderingAttachmentInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::LOAD)
        .store_op(vk::AttachmentStoreOp::STORE)];
    let area = vk::Rect2D {
        offset: vk::Offset2D {
            x: x0 as i32,
            y: y0 as i32,
        },
        extent: vk::Extent2D {
            width: x1 - x0,
            height: y1 - y0,
        },
    };
    let info = vk::RenderingInfo::default()
        .render_area(area)
        .layer_count(1)
        .color_attachments(&colour);
    let vp = [vk::Viewport {
        x: 0.0,
        y: 0.0,
        width: size[0] as f32,
        height: size[1] as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    }];
    let push = EffectTileGpu {
        image: [size[0] as f32, size[1] as f32],
        t,
        _pad: 0.0,
    };
    let push_inputs = EffectInputsTileGpu::new(push.image, t, inputs.numeric, inputs.present);
    let pushed: &[u8] = if pipe.inputs {
        bytemuck::bytes_of(&push_inputs)
    } else {
        bytemuck::bytes_of(&push)
    };
    // SAFETY: recording outside any pass into `cb`; the view belongs to a live image in
    // COLOR_ATTACHMENT_OPTIMAL of the pipeline's format; the render area and every scissor lie
    // inside it (checked); the immediates are the pipeline layout's one range; each draw is three
    // vertices of one instance.
    unsafe {
        dev.cmd_begin_rendering(cb, &info);
        dev.cmd_set_viewport(cb, 0, &vp);
        dev.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe.pipeline);
        dev.cmd_push_constants(cb, pipe.layout, vk::ShaderStageFlags::FRAGMENT, 0, pushed);
        for tile in tiles.iter().filter(|t| inside(t)) {
            let scissor = vk::Rect2D {
                offset: vk::Offset2D {
                    x: tile[0] as i32,
                    y: tile[1] as i32,
                },
                extent: vk::Extent2D {
                    width: tile[2],
                    height: tile[3],
                },
            };
            dev.cmd_set_scissor(cb, 0, &[scissor]);
            dev.cmd_draw(cb, 3, 1, 0, 0);
        }
        dev.cmd_end_rendering(cb);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::memory::{Buffer, MemoryKind};
    use lince_world::effect::{EffectMode, program};
    #[cfg(feature = "measure")]
    use lince_world::effect::{TileCost, tile_px};

    /// Renders `program`'s tiles over image 1 of a `size` ring on a device of its own, one
    /// submission, started and finished as a slice does: the image's bytes (RGBA8 UNORM in memory
    /// order) and the GPU time of the tiles, ns.
    fn render(
        gpu: &Gpu,
        pipe: &EffectPipeline,
        size: [u32; 2],
        tiles: &[[u32; 4]],
        t: f32,
    ) -> (Vec<u8>, f64) {
        render_with(
            gpu,
            pipe,
            size,
            tiles,
            t,
            &lince_wire::effect_inputs::EffectInputs::default(),
            false,
        )
    }

    /// [`render`] with the effect's numeric readings `inputs` (read by a pipeline made with their
    /// block, DR-113), and, with `slice_copy`, the image copied out as a readback slice copies
    /// it ([`effect_read`], DR-114) instead of by this scaffolding's own barrier and copy.
    fn render_with(
        gpu: &Gpu,
        pipe: &EffectPipeline,
        size: [u32; 2],
        tiles: &[[u32; 4]],
        t: f32,
        inputs: &lince_wire::effect_inputs::EffectInputs,
        slice_copy: bool,
    ) -> (Vec<u8>, f64) {
        let shared = &gpu.shared;
        let dev = &shared.device;
        let mem = EffectRingMemory::new(gpu, size[0], size[1], false).expect("ring");
        let ring = EffectRing {
            images: mem.images,
            size: mem.size,
            tex: [0, 0],
            depth: None,
        };
        let bytes = size[0] as u64 * size[1] as u64 * 4;
        let out = Buffer::new(
            gpu,
            bytes,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::HostRead,
        )
        .expect("read-back");
        // SAFETY: test scaffolding on a device of its own: every object below is made, used by one
        // submission that is waited for, and destroyed in order.
        unsafe {
            let pool = dev
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(shared.queue_family),
                    None,
                )
                .expect("pool");
            let cb = dev
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(pool)
                        .command_buffer_count(1),
                )
                .expect("cb")[0];
            let queries = dev
                .create_query_pool(
                    &vk::QueryPoolCreateInfo::default()
                        .query_type(vk::QueryType::TIMESTAMP)
                        .query_count(2),
                    None,
                )
                .expect("queries");
            dev.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .expect("begin");
            dev.cmd_reset_query_pool(cb, queries, 0, 2);
            dev.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::ALL_COMMANDS, queries, 0);
            effect_begin(dev, cb, &ring, 1, false);
            effect_tiles(dev, cb, pipe, ring.attach(1), size, tiles, t, inputs);
            effect_finish(dev, cb, &ring, 1);
            dev.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::ALL_COMMANDS, queries, 1);
            if slice_copy {
                assert!(
                    effect_read(dev, cb, &ring, 1, &out),
                    "the buffer holds the image"
                );
            } else {
                let to_copy = [vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                    .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
                    .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                    .image(ring.image(1))
                    .subresource_range(COLOUR)];
                dev.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().image_memory_barriers(&to_copy),
                );
                let region = vk::BufferImageCopy {
                    buffer_offset: 0,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    image_offset: vk::Offset3D::default(),
                    image_extent: vk::Extent3D {
                        width: size[0],
                        height: size[1],
                        depth: 1,
                    },
                };
                dev.cmd_copy_image_to_buffer(
                    cb,
                    ring.image(1),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    out.handle,
                    &[region],
                );
            }
            dev.end_command_buffer(cb).expect("end");
            let fence = dev
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .expect("fence");
            let cbs = [cb];
            let submit = vk::SubmitInfo::default().command_buffers(&cbs);
            {
                let queue = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
                dev.queue_submit(*queue, &[submit], fence).expect("submit");
            }
            dev.wait_for_fences(&[fence], true, 10_000_000_000)
                .expect("the tiles completed");
            let mut stamps = [0u64; 2];
            dev.get_query_pool_results(
                queries,
                0,
                &mut stamps,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            )
            .expect("timestamps");
            dev.destroy_fence(fence, None);
            dev.destroy_query_pool(queries, None);
            dev.destroy_command_pool(pool, None);
            let mut px = vec![0u8; bytes as usize];
            out.read_into(0, &mut px).expect("read");
            (
                px,
                stamps[1].saturating_sub(stamps[0]) as f64
                    * f64::from(shared.info.timestamp_period_ns),
            )
        }
    }

    /// A flat effect's tiles write `shade`'s colour premultiplied at each pixel's centre, a tile
    /// at a time, the others' pixels kept (lavapipe with validation first, then the GPU under the
    /// hang watcher: `--ignored an_effect_tile`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn an_effect_tile_writes_shade_premultiplied_and_keeps_the_rest() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let source = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, uv.y, t, 0.5);\n}\n";
        let p = program(source, EffectMode::Flat).expect("program");
        let pipe = EffectPipeline::new(&gpu, &p.wgsl, p.ops_bound).expect("pipeline");
        let size = [64, 32];
        let (px, _) = render(&gpu, &pipe, size, &[[0, 0, 32, 32], [32, 0, 32, 32]], 1.0);
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * size[0] + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let near = |a: u8, b: f32| (f32::from(a) - b * 255.0).abs() <= 2.0;
        for (x, y) in [(0u32, 0u32), (63, 31), (40, 10), (10, 20)] {
            let [r, g, b, a] = at(x, y);
            let (u, v) = ((x as f32 + 0.5) / 64.0, (y as f32 + 0.5) / 32.0);
            assert!(
                near(r, u * 0.5) && near(g, v * 0.5) && near(b, 0.5) && near(a, 0.5),
                "pixel ({x}, {y}) = {:?}, wanted {:?}",
                [r, g, b, a],
                [u * 0.5, v * 0.5, 0.5, 0.5]
            );
        }
        let (px, _) = render(&gpu, &pipe, size, &[[0, 0, 32, 32]], 1.0);
        assert!(
            near(px[0], 0.5 / 64.0 * 0.5),
            "the first tile's pixels: {:?}",
            &px[..4]
        );
    }

    /// A `shade` that takes the effect's numeric readings reads them from its tile's block, flat
    /// and as a volume: a value from each of the two value vectors and a flag from each of the
    /// two flag vectors, at the block's offsets 16, 32, 48 and 64 (DR-113). A pipeline with the
    /// plain block still draws beside it. Never run: lavapipe with validation and GPU-assisted
    /// validation first, then the GPU under the hang watcher (`--ignored an_effect_reads`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn an_effect_reads_its_numeric_readings_from_its_tiles_block() {
        use lince_wire::effect_inputs::EffectInputs;
        use lince_world::effect::inputs;
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let source = "fn shade(uv: vec2<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32> {\n    return vec4<f32>(numeric0.y, numeric1.z, f32(present0.w + present1.x) * 0.5, 1.0);\n}\n";
        let p = inputs::program(source, EffectMode::Flat).expect("program");
        assert!(p.inputs);
        let pipe = EffectPipeline::with_block(&gpu, &p.wgsl, p.ops_bound, true).expect("pipeline");
        let size = [32, 32];
        let near = |a: u8, b: f32| (f32::from(a) - b * 255.0).abs() <= 2.0;
        let readings = EffectInputs::new(
            [9.0, 0.25, 9.0, 9.0, 9.0, 9.0, 0.75, 9.0],
            [1, 1, 1, 1, 0, 1, 1, 1],
        );
        let (px, _) = render_with(&gpu, &pipe, size, &[[0, 0, 32, 32]], 0.0, &readings, false);
        assert!(
            near(px[0], 0.25) && near(px[1], 0.75) && near(px[2], 0.5) && px[3] == 255,
            "the first pixel: {:?}",
            &px[..4]
        );
        let readings = EffectInputs::new(
            [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.75, 0.0],
            [0, 1, 0, 1, 1, 0, 0, 0],
        );
        let (px, _) = render_with(&gpu, &pipe, size, &[[0, 0, 32, 32]], 0.0, &readings, false);
        assert!(
            near(px[0], 1.0) && near(px[1], 0.0) && near(px[2], 1.0),
            "the first pixel: {:?}",
            &px[..4]
        );
        let cloud = "fn shade(p: vec3<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32> {\n    return vec4<f32>(1.0, 1.0, 1.0, numeric0.x * f32(present0.x));\n}\n";
        let p = inputs::program(cloud, EffectMode::Volume { steps: 16 }).expect("a volume program");
        let pipe = EffectPipeline::with_block(&gpu, &p.wgsl, p.ops_bound, true).expect("pipeline");
        let middle = ((16 * size[0] + 16) * 4) as usize;
        let (px, _) = render_with(
            &gpu,
            &pipe,
            size,
            &[[0, 0, 32, 32]],
            0.0,
            &EffectInputs::new([0.0; 8], [1; 8]),
            false,
        );
        assert_eq!(px[middle + 3], 0, "an empty cube");
        let (px, _) = render_with(
            &gpu,
            &pipe,
            size,
            &[[0, 0, 32, 32]],
            0.0,
            &EffectInputs::new([32.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], [1; 8]),
            false,
        );
        assert!(
            px[middle + 3] > 200,
            "a dense cube covers its middle: {:?}",
            &px[middle..middle + 4]
        );
        let plain = program("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, uv.y, 0.0, 1.0);\n}\n", EffectMode::Flat).expect("program");
        let pipe = EffectPipeline::new(&gpu, &plain.wgsl, plain.ops_bound).expect("pipeline");
        let (px, _) = render_with(&gpu, &pipe, size, &[[0, 0, 32, 32]], 0.0, &readings, false);
        assert!(
            near(px[0], 0.5 / 32.0) && near(px[1], 0.5 / 32.0),
            "the first pixel: {:?}",
            &px[..4]
        );
    }

    /// A finished image copied out as a readback slice copies it is the image this scaffolding's
    /// own copy reads (DR-114): the same bytes, and the validation layers accept the image's way
    /// to a transfer source and back and the buffer's way to the host. Never run: lavapipe with
    /// validation and GPU-assisted validation first, then the GPU under the hang watcher
    /// (`--ignored an_effect_image_is_copied_out`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn an_effect_image_is_copied_out_whole_for_the_cpu() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let source = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, uv.y, 0.25, 1.0);\n}\n";
        let p = program(source, EffectMode::Flat).expect("program");
        let pipe = EffectPipeline::new(&gpu, &p.wgsl, p.ops_bound).expect("pipeline");
        let none = lince_wire::effect_inputs::EffectInputs::default();
        let size = [120, 48];
        assert_eq!(effect_read_bytes(size), Some(120 * 48 * 4));
        let whole = [[0, 0, 120, 48]];
        let (own, _) = render_with(&gpu, &pipe, size, &whole, 0.0, &none, false);
        let (copied, _) = render_with(&gpu, &pipe, size, &whole, 0.0, &none, true);
        assert_eq!(own.len(), 120 * 48 * 4);
        assert_eq!(own, copied);
        let last = own.len() - 4;
        assert!(
            copied[0] < 4 && copied[last] > 250 && copied[last + 1] > 250,
            "the first and last pixels: {:?} {:?}",
            &copied[..4],
            &copied[last..]
        );
    }

    /// What a slice's parts cost at the GPU's lowest clock (DW-28: the calibration of `TileCost`).
    /// Rounds of four renders, each after the GPU has idled 400 ms (its clock falls to its floor
    /// unless another client raises it), timed by timestamps around the image's start, tiles and
    /// finish, the requested clock read before and the actual after:
    /// - `draw`: a light program's one 1-pixel tile (an image's start and finish and one rendering
    ///   instance: the fixed cost of an image in a slice);
    /// - `tile`: 64 such tiles in that instance (each tile's own cost, less `draw`);
    /// - `px`: the light program over 1024² in 16 tiles (a pixel's own cost);
    /// - `op`: a heavy program's one 256² tile (U13, its pixels' own cost taken off).
    ///
    /// Prints each render and the worst of each part at the lowest clock seen. A measurement
    /// (`--ignored --nocapture measure_cost_at_the_lowest_clock`, `LINCE_U13_ROUNDS`, 6): lavapipe
    /// first, then the GPU under the hang watcher.
    #[test]
    #[cfg(feature = "measure")]
    #[ignore = "a measurement on the GPU: build with --features measure"]
    fn measure_cost_at_the_lowest_clock() {
        crate::gpu::freq::record_per_frame(true);
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let freq = crate::gpu::freq::GpuFreq::open_if_recording(gpu.shared.info.drm_primary);
        let mut heavy = String::from(
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var c = vec4<f32>(uv, t, 1.0);\n",
        );
        for k in 0..400 {
            heavy.push_str(&format!(
                "    c = fract(c * 1.0{k:03} + vec4<f32>(0.{k:03}));\n"
            ));
        }
        heavy.push_str("    return c;\n}\n");
        let light = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv, t, 1.0);\n}\n";
        let (ph, pl) = (
            program(&heavy, EffectMode::Flat).expect("heavy"),
            program(light, EffectMode::Flat).expect("light"),
        );
        let (pipe_h, pipe_l) = (
            EffectPipeline::new(&gpu, &ph.wgsl, ph.ops_bound).expect("pipeline"),
            EffectPipeline::new(&gpu, &pl.wgsl, pl.ops_bound).expect("pipeline"),
        );
        let rounds: usize = std::env::var("LINCE_U13_ROUNDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(6);
        let one = [[0u32, 0, 1, 1]];
        let ones: Vec<[u32; 4]> = (0..64)
            .map(|i| [(i % 16) * 16, (i / 16) * 16, 1, 1])
            .collect();
        let big: Vec<[u32; 4]> = (0..16)
            .map(|i| [(i % 4) * 256, (i / 4) * 256, 256, 256])
            .collect();
        let mut seen: [Vec<(u16, u16, f64)>; 4] = Default::default();
        let names = ["draw", "tile", "px", "op"];
        for r in 0..rounds {
            for (k, name) in names.iter().enumerate() {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let req = freq.as_ref().map_or(0, |f| f.requested());
                let (_, ns) = match k {
                    0 => render(&gpu, &pipe_l, [256, 256], &one, 0.5),
                    1 => render(&gpu, &pipe_l, [256, 256], &ones, 0.5),
                    2 => render(&gpu, &pipe_l, [1024, 1024], &big, 0.5),
                    _ => render(&gpu, &pipe_h, [256, 256], &[[0, 0, 256, 256]], 0.5),
                };
                let act = freq.as_ref().map_or(0, |f| f.actual());
                println!(
                    "u13-cal: round {r} {name}: requested {req} MHz before, actual {act} after: {:.1} µs",
                    ns * 1e-3
                );
                seen[k].push((req, act, ns));
            }
        }
        let lowest = seen
            .iter()
            .flatten()
            .map(|x| x.0)
            .filter(|&m| m > 0)
            .min()
            .unwrap_or(0);
        let worst = |k: usize| {
            seen[k]
                .iter()
                .filter(|x| lowest == 0 || x.0 == lowest)
                .map(|x| x.2)
                .fold(0.0f64, f64::max)
        };
        let all = |k: usize| seen[k].iter().map(|x| x.2).fold(0.0f64, f64::max);
        let draw = worst(0);
        let tile = ((worst(1) - draw) / 63.0).max(0.0);
        let px = ((worst(2) - draw - 15.0 * tile) / (1024.0 * 1024.0)).max(0.0);
        let op = ((worst(3) - draw - 65536.0 * px) / (65536.0 * f64::from(ph.ops_bound))).max(0.0);
        println!(
            "u13-cal: {} on {}: at the lowest requested clock seen ({lowest} MHz): an image in a slice {:.1} µs, a tile {:.2} µs, a pixel {px:.3e} ns, an operation and pixel {op:.3e} ns (U13); the worst renders of all: draw {:.1} µs, 64 tiles {:.1} µs, 1024² {:.1} µs, the heavy tile {:.1} µs; programs of {} and {} operations",
            gpu.shared.info.name,
            gpu.shared.info.device_type,
            draw * 1e-3,
            tile * 1e-3,
            all(0) * 1e-3,
            all(1) * 1e-3,
            all(2) * 1e-3,
            all(3) * 1e-3,
            pl.ops_bound,
            ph.ops_bound
        );
    }

    /// U13 (`04c` C8: the time of one evaluated expression per pixel) on this device at its clock
    /// now: a program of a known bound over 256 × 256 tiles, timed by timestamps; then the tile
    /// `effect::tile_px` gives the program for a 2 ms worst case at that U13, timed against 2 ms. A
    /// measurement (`--ignored --nocapture measure_u13`): lavapipe first, then the GPU under the
    /// hang watcher, at rest (the GPU's lowest clock) and busy.
    #[test]
    #[cfg(feature = "measure")]
    #[ignore = "a measurement on the GPU: build with --features measure"]
    fn measure_u13() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let mut body = String::from(
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var c = vec4<f32>(uv, t, 1.0);\n",
        );
        for k in 0..400 {
            body.push_str(&format!(
                "    c = fract(c * 1.0{k:03} + vec4<f32>(0.{k:03}));\n"
            ));
        }
        body.push_str("    return c;\n}\n");
        let p = program(&body, EffectMode::Flat).expect("program");
        let (ops, pipe) = (
            p.ops_bound,
            EffectPipeline::new(&gpu, &p.wgsl, p.ops_bound).expect("pipeline"),
        );
        let size = [1024, 1024];
        let tiles: Vec<[u32; 4]> = (0..16)
            .map(|i| [(i % 4) * 256, (i / 4) * 256, 256, 256])
            .collect();
        let mut u13 = Vec::new();
        for _ in 0..5 {
            let (_, ns) = render(&gpu, &pipe, size, &tiles, 0.5);
            u13.push(ns / (size[0] as f64 * size[1] as f64 * ops as f64));
        }
        u13.sort_by(f64::total_cmp);
        let u = u13[u13.len() / 2];
        let px = tile_px(
            ops,
            EffectMode::Flat,
            TileCost {
                ns_per_op: u,
                ns_per_px: 0.0,
                ns_per_tile: 0.0,
                ns_per_draw: 0.0,
                min_px: 0.0,
            },
        );
        let side = (px as f64).sqrt().floor().max(1.0) as u32;
        let mut tile_ns = Vec::new();
        for _ in 0..5 {
            tile_ns.push(render(&gpu, &pipe, [side, side], &[[0, 0, side, side]], 0.5).1);
        }
        tile_ns.sort_by(f64::total_cmp);
        println!(
            "u13: {} on {}: a program of {ops} ops over 1024² in 16 tiles: U13 {:.3e} ns [{:.3e}–{:.3e}] an op and px (5 runs); the tile for 2 ms at that U13 is {side}² px, timed {:.3} ms [{:.3}–{:.3}]",
            gpu.shared.info.name,
            gpu.shared.info.device_type,
            u,
            u13[0],
            u13[u13.len() - 1],
            tile_ns[2] * 1e-6,
            tile_ns[0] * 1e-6,
            tile_ns[4] * 1e-6
        );
    }
}
