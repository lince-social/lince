//! A mesh effect's picture drawn by the GPU into an effect image (render's DR-117; gated:
//! `mesh-motion`): the program `lince_world::effect::mesh::gpu` makes of a recipe (the user's
//! stages, the engine's rules, a picture's entry points), made into a pipeline with a depth test,
//! and what a slice records for its tiles.
//!
//! ```text
//! per image a slice draws:   the ring's depth image UNDEFINED → DEPTH_ATTACHMENT (after the slice
//!                            before it, the one queue), cleared over the tiles' box
//! per tile:                  its pixels cleared transparent, then every triangle of the mesh
//!                            (the program's vertices, unindexed, no vertex buffer), the scissor
//!                            keeping the tile's pixels; nearest first (reversed Z, GREATER)
//! ```
//!
//! The pipeline has no descriptor set: the mesh is made by its vertex stage from the vertex index,
//! and its one immediate is the time (`LinceMesh`, 16 bytes, the vertex stage's). The image is
//! the effect path's own (premultiplied RGBA8; the picture is opaque where the mesh is, clear
//! elsewhere), its ring, scheduling, slot and swap as any effect view's.
//!
//! Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use.

use super::super::{LAYER_DEPTH, OVER_FORMAT, create_pass, layer_image, world_mapped};
use super::{EffectPipeline, EffectRing, LayerImage};
use crate::gpu::{Gpu, GpuResult};
use ash::vk;
use lince_world::effect::mesh::gpu::{PICTURE_FRAGMENT, PICTURE_VERTEX, Program};
use lince_world::shaders::{Blend, Compare, Cull, PassDesc, Topology};

/// The picture's immediates: the time, then padding (`LinceMesh`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct MeshTimeGpu {
    pub t: f32,
    pub pad: [f32; 3],
}

const DEPTH: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::DEPTH,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

/// A ring's depth image, `w × h`, made where its ring is (the effects worker).
pub(super) fn depth_image(gpu: &Gpu, w: u32, h: u32) -> GpuResult<LayerImage> {
    layer_image(
        gpu,
        w.max(1),
        h.max(1),
        1,
        LAYER_DEPTH,
        LAYER_DEPTH,
        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        world_mapped(gpu).1,
    )
}

impl EffectPipeline {
    /// The pipeline of a mesh picture's `program` (`Target::Picture`): its vertex and fragment
    /// entry points, the depth test of a ring made with a depth image, its immediates in the
    /// vertex stage. Made off the Stage thread (the effects worker).
    pub fn mesh(gpu: &Gpu, program: &Program) -> GpuResult<EffectPipeline> {
        use crate::gpu::shaders::{check, to_spirv};
        let checked = check(&program.wgsl, "mesh effect")?;
        let vs = to_spirv(&checked, naga::ShaderStage::Vertex, PICTURE_VERTEX)?;
        let fs = to_spirv(&checked, naga::ShaderStage::Fragment, PICTURE_FRAGMENT)?;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let range = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX,
            offset: 0,
            size: size_of::<MeshTimeGpu>() as u32,
        }];
        let li = vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&range);
        // SAFETY: valid create info; destroyed in Drop (the pipeline below with it).
        let layout = unsafe { dev.create_pipeline_layout(&li, None) }
            .map_err(|e| crate::gpu::GpuError::Vk(e, "vkCreatePipelineLayout (mesh effect)"))?;
        let mut this = EffectPipeline {
            shared: shared.clone(),
            layout,
            pipeline: vk::Pipeline::null(),
            ops_bound: program.ops_bound,
            inputs: false,
            mesh: Some(program.vertices),
        };
        let pass = PassDesc {
            name: "mesh-picture",
            source: "",
            vertex: PICTURE_VERTEX,
            fragment: Some(PICTURE_FRAGMENT),
            topology: Topology::TriangleList,
            cull: Cull::None,
            front_face_clockwise: true,
            depth_test: Some(Compare::Greater),
            depth_write: true,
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
            (Some(OVER_FORMAT), Some(LAYER_DEPTH)),
        )?;
        Ok(this)
    }
}

/// Tiles of image `i` of `ring` (in `COLOR_ATTACHMENT_OPTIMAL`) drawn by mesh pipeline `pipe` at
/// time `t`: one rendering instance over the tiles' box, the ring's depth image cleared over it;
/// per tile its pixels cleared transparent, then the mesh's every triangle within its scissor.
/// The image's other pixels are kept. A ring made without a depth image (a program that became a
/// mesh after its ring was asked) has its tiles cleared and nothing drawn: its next ring has one.
/// Outside any pass, into command buffer `cb`.
pub(crate) fn mesh_tiles(
    dev: &ash::Device,
    cb: vk::CommandBuffer,
    pipe: &EffectPipeline,
    ring: &EffectRing,
    i: usize,
    tiles: &[[u32; 4]],
    t: f32,
) {
    let size = ring.size;
    let inside = |tile: &[u32; 4]| {
        tile[2] > 0
            && tile[3] > 0
            && tile[0].checked_add(tile[2]).is_some_and(|x| x <= size[0])
            && tile[1].checked_add(tile[3]).is_some_and(|y| y <= size[1])
    };
    debug_assert!(
        tiles.iter().all(inside),
        "a mesh tile past its image: {tiles:?} of {size:?}"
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
        return;
    };
    let depth = ring.depth.as_ref();
    let vertices = pipe.mesh.unwrap_or(0);
    let colour = [vk::RenderingAttachmentInfo::default()
        .image_view(ring.attach(i))
        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::LOAD)
        .store_op(vk::AttachmentStoreOp::STORE)];
    let depth_info = depth.map(|d| {
        vk::RenderingAttachmentInfo::default()
            .image_view(d.attach)
            .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .clear_value(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 0.0,
                    stencil: 0,
                },
            })
            .store_op(vk::AttachmentStoreOp::DONT_CARE)
    });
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
    let mut info = vk::RenderingInfo::default()
        .render_area(area)
        .layer_count(1)
        .color_attachments(&colour);
    if let Some(d) = depth_info.as_ref() {
        info = info.depth_attachment(d);
    }
    let vp = [vk::Viewport {
        x: 0.0,
        y: 0.0,
        width: size[0] as f32,
        height: size[1] as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    }];
    let push = MeshTimeGpu { t, pad: [0.0; 3] };
    let clear = [vk::ClearAttachment {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        color_attachment: 0,
        clear_value: vk::ClearValue {
            color: vk::ClearColorValue { float32: [0.0; 4] },
        },
    }];
    // SAFETY: recording outside any pass into `cb`. The colour view belongs to a live image of the
    // ring in COLOR_ATTACHMENT_OPTIMAL (the slice started it, `effect_begin`) in the pipeline's
    // colour format; the depth image is the ring's own, of the ring's size, in the pipeline's depth
    // format, its contents discarded (UNDEFINED) after the depth writes of the slices before this
    // one on the queue; the render area, every scissor and clear rectangle lie inside both images
    // (checked); the immediates are the layout's one range, of the vertex stage; each draw is the
    // program's vertices of one instance, made by its vertex stage from the index (no buffer).
    unsafe {
        if let Some(d) = depth {
            use vk::AccessFlags2 as A;
            use vk::PipelineStageFlags2 as S;
            let b = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS)
                .src_access_mask(A::DEPTH_STENCIL_ATTACHMENT_WRITE)
                .dst_stage_mask(S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS)
                .dst_access_mask(
                    A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_READ,
                )
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
                .image(d.image)
                .subresource_range(DEPTH)];
            dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().image_memory_barriers(&b));
        }
        dev.cmd_begin_rendering(cb, &info);
        dev.cmd_set_viewport(cb, 0, &vp);
        if depth.is_some() {
            dev.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe.pipeline);
            dev.cmd_push_constants(
                cb,
                pipe.layout,
                vk::ShaderStageFlags::VERTEX,
                0,
                bytemuck::bytes_of(&push),
            );
        }
        for tile in tiles.iter().filter(|t| inside(t)) {
            let rect = vk::Rect2D {
                offset: vk::Offset2D {
                    x: tile[0] as i32,
                    y: tile[1] as i32,
                },
                extent: vk::Extent2D {
                    width: tile[2],
                    height: tile[3],
                },
            };
            dev.cmd_clear_attachments(
                cb,
                &clear,
                &[vk::ClearRect {
                    rect,
                    base_array_layer: 0,
                    layer_count: 1,
                }],
            );
            if depth.is_some() && vertices > 0 {
                dev.cmd_set_scissor(cb, 0, &[rect]);
                dev.cmd_draw(cb, vertices, 1, 0, 0);
            }
        }
        dev.cmd_end_rendering(cb);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{EffectRingMemory, effect_begin, effect_finish};
    use super::*;
    use crate::gpu::memory::{Buffer, MemoryKind};
    use lince_world::effect::mesh::gpu::{Target, program, recipe};
    use lince_world::effect::mesh::{Inputs, Recipe, Shape};

    const PRELUDE: &[(&str, &str)] = &[
        (
            "struct ShaderInputs",
            "struct ShaderInputs { size: vec2<f32>, time: f32, quantity: f32, quantity_present: u32, motion_allowed: u32 };",
        ),
        (
            "struct MeshVertex",
            "struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
        (
            "struct MeshPoint",
            "struct MeshPoint { local_position: vec3<f32>, world_position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
    ];
    /// Red on the sphere's near half (+z, towards the viewer), blue on its far half; green the
    /// time, a little.
    const SHADE: &str = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { let near = select(0.0, 1.0, point.local_position.z > 0.0); return vec4<f32>(near, fract(inputs.time) * 0.5, 1.0 - near, 1.0); }";

    /// The picture of `program` at time `t` drawn into image 1 of a ring of `size` with its depth
    /// image, in four tiles, on a device of its own: the image's RGBA8 bytes.
    fn render(gpu: &Gpu, program: &Program, size: [u32; 2], t: f32) -> Vec<u8> {
        let shared = &gpu.shared;
        let dev = &shared.device;
        let pipe = EffectPipeline::mesh(gpu, program).expect("pipeline");
        let mem = EffectRingMemory::new(gpu, size[0], size[1], false)
            .expect("ring")
            .with_depth(gpu)
            .expect("depth");
        let ring = EffectRing {
            images: mem.images,
            size: mem.size,
            tex: [0, 0],
            depth: mem.depth,
        };
        let bytes = size[0] as u64 * size[1] as u64 * 4;
        let out = Buffer::new(
            gpu,
            bytes,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::HostRead,
        )
        .expect("read-back");
        let (hw, hh) = (size[0] / 2, size[1] / 2);
        let tiles = [
            [0, 0, hw, hh],
            [hw, 0, size[0] - hw, hh],
            [0, hh, hw, size[1] - hh],
            [hw, hh, size[0] - hw, size[1] - hh],
        ];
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
            dev.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .expect("begin");
            effect_begin(dev, cb, &ring, 1, false);
            mesh_tiles(dev, cb, &pipe, &ring, 1, &tiles[..2], t);
            effect_finish(dev, cb, &ring, 1);
            effect_begin(dev, cb, &ring, 1, true);
            mesh_tiles(dev, cb, &pipe, &ring, 1, &tiles[2..], t);
            effect_finish(dev, cb, &ring, 1);
            assert!(
                super::super::effect_read(dev, cb, &ring, 1, &out),
                "the buffer holds the image"
            );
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
            dev.destroy_fence(fence, None);
            dev.destroy_command_pool(pool, None);
            let mut px = vec![0u8; bytes as usize];
            out.read_into(0, &mut px).expect("read");
            px
        }
    }

    /// A sphere's picture: covered and opaque within its outline in each of the four tiles, in
    /// its near half's colour only (the depth test keeps the nearest surface whatever the order
    /// of the triangles), clear outside it; at another time the colour stage reads that time
    /// (its colour encoded for the picture). Lavapipe with validation and GPU-assisted validation first, then the GPU
    /// under the hang watcher (`--ignored a_mesh_picture`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn a_mesh_picture_is_drawn_nearest_first_into_its_image() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let size = [96u32, 64];
        let focal = [5.0 * size[1] as f32 / size[0] as f32, 5.0];
        let r = Recipe {
            shape: Shape::Sphere,
            generate: None,
            deform: None,
            shade: Some(SHADE),
            prelude: PRELUDE,
        };
        let inputs = Inputs {
            size: [96.0, 64.0],
            motion: true,
            ..Inputs::default()
        };
        let p = program(&recipe(
            &r,
            &inputs,
            Target::Picture {
                eye: [0.0, 0.0, 4.0],
                focal,
            },
        ))
        .expect("a program");
        assert!(p.uses_time);
        let px = render(&gpu, &p, size, 0.0);
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * size[0] + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let (cx, cy) = (size[0] / 2, size[1] / 2);
        assert_eq!(at(0, 0), [0, 0, 0, 0], "a corner is clear");
        assert_eq!(
            at(size[0] - 1, size[1] - 1),
            [0, 0, 0, 0],
            "the far corner is clear"
        );
        for (x, y) in [
            (cx - 8, cy - 8),
            (cx + 8, cy - 8),
            (cx - 8, cy + 8),
            (cx + 8, cy + 8),
            (cx, cy),
        ] {
            let c = at(x, y);
            assert!(
                c[0] > 240 && c[2] < 16 && c[3] == 255,
                "the near half at ({x}, {y}), nothing of the far one: {c:?}"
            );
        }
        assert_eq!(at(cx - 30, cy)[3], 0, "left of the sphere");
        assert_eq!(at(cx + 30, cy)[3], 0, "right of the sphere");
        let later = render(&gpu, &p, size, 0.5);
        let g = later[((cy - 8) * size[0] + cx) as usize * 4 + 1];
        assert!(
            (125..=150).contains(&g),
            "the time reaches the colour stage: green {g}"
        );
    }
}
