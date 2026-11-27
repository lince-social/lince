//! F5's effect slices on the GPU (`04c` C8; the 3D workstream's DW-27): a program's pipeline — the
//! World's tile program (`lince_world::effect::program`, W-77) for an effect image in
//! [`OVER_FORMAT`], its tile's inputs as immediates, no descriptor set — and one tile of a slice
//! recorded into an effect image. The scheduler, the effect views' rings and the modes' consumers
//! run on render's slice submission (agreed: a slice takes a frame slot and a serial).

use super::{OVER_FORMAT, create_pass};
use crate::gpu::device::DeviceShared;
use crate::gpu::{Gpu, GpuResult, VkCtx};
use ash::vk;
use lince_world::effect::{EffectTileGpu, TILE_FRAGMENT, TILE_VERTEX};
use lince_world::shaders::{Blend, Cull, PassDesc, Topology};
use std::sync::Arc;

/// An effect program's pipeline (flat and albedo programs: a tile writes its pixels of the image,
/// premultiplied, replacing what was there). Made off the Stage thread; dropped past its last
/// slice.
pub struct EffectPipeline {
    shared: Arc<DeviceShared>,
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) pipeline: vk::Pipeline,
    /// The program's expression bound (W-76): a tile's worst case is its pixels × this × U13.
    pub ops_bound: u32,
}

impl std::fmt::Debug for EffectPipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectPipeline").field("ops_bound", &self.ops_bound).finish_non_exhaustive()
    }
}

impl EffectPipeline {
    /// The pipeline of `program`, the WGSL `effect::program` made of a checked source (the user's
    /// functions and the engine's entry points), translated with the Stage's naga and options.
    pub fn new(gpu: &Gpu, program: &str, ops_bound: u32) -> GpuResult<EffectPipeline> {
        use crate::gpu::shaders::{check, to_spirv};
        let checked = check(program, "effect")?;
        let vs = to_spirv(&checked, naga::ShaderStage::Vertex, TILE_VERTEX)?;
        let fs = to_spirv(&checked, naga::ShaderStage::Fragment, TILE_FRAGMENT)?;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let range = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::FRAGMENT, offset: 0, size: size_of::<EffectTileGpu>() as u32 }];
        let li = vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&range);
        // SAFETY: valid create info; destroyed in Drop (the pipeline below with it).
        let layout = unsafe { dev.create_pipeline_layout(&li, None) }.ctx("vkCreatePipelineLayout (effect)")?;
        let mut this = EffectPipeline { shared: shared.clone(), layout, pipeline: vk::Pipeline::null(), ops_bound };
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
        this.pipeline = create_pass(dev, vk::PipelineCache::null(), layout, &pass, &vs, Some(&fs), (Some(OVER_FORMAT), None))?;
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

/// One tile of a slice (`04c` C8): `pipe`'s program over the pixels `tile = [x, y, w, h]` of the
/// effect image `view` (`size` px, in `COLOR_ATTACHMENT_OPTIMAL`), its other pixels kept, at time
/// `t`. Outside any pass, into command buffer `cb`. A tile outside the image draws nothing.
#[cfg_attr(not(test), expect(dead_code, reason = "the Stage's slices record it once render's slice submission lands (agreed 26 November)"))]
pub(crate) fn effect_tile(dev: &ash::Device, cb: vk::CommandBuffer, pipe: &EffectPipeline, view: vk::ImageView, size: [u32; 2], tile: [u32; 4], t: f32) {
    let inside = tile[2] > 0 && tile[3] > 0 && tile[0].checked_add(tile[2]).is_some_and(|x| x <= size[0]) && tile[1].checked_add(tile[3]).is_some_and(|y| y <= size[1]);
    debug_assert!(inside, "an effect tile past its image: {tile:?} of {size:?}");
    if !inside {
        return;
    }
    let colour = [vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE)];
    let area = vk::Rect2D { offset: vk::Offset2D { x: tile[0] as i32, y: tile[1] as i32 }, extent: vk::Extent2D { width: tile[2], height: tile[3] } };
    let info = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&colour);
    // The whole image is the viewport, so a pixel's coordinates are the image's; the scissor keeps
    // the tile's pixels alone (W-77).
    let vp = [vk::Viewport { x: 0.0, y: 0.0, width: size[0] as f32, height: size[1] as f32, min_depth: 0.0, max_depth: 1.0 }];
    let push = EffectTileGpu { image: [size[0] as f32, size[1] as f32], t, _pad: 0.0 };
    // SAFETY: recording outside any pass into `cb`; the view belongs to a live image in
    // COLOR_ATTACHMENT_OPTIMAL of the pipeline's format; the render area lies inside it (checked);
    // the immediates are the pipeline layout's one range.
    unsafe {
        dev.cmd_begin_rendering(cb, &info);
        dev.cmd_set_viewport(cb, 0, &vp);
        dev.cmd_set_scissor(cb, 0, &[area]);
        dev.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe.pipeline);
        dev.cmd_push_constants(cb, pipe.layout, vk::ShaderStageFlags::FRAGMENT, 0, bytemuck::bytes_of(&push));
        dev.cmd_draw(cb, 3, 1, 0, 0);
        dev.cmd_end_rendering(cb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::memory::{Buffer, MemoryKind};
    use lince_world::effect::{EffectMode, program, tile_px};

    /// Renders `program`'s tiles over a `size` image on a device of its own, one submission: the
    /// image's bytes (BGRA order as stored: RGBA8 UNORM) and the GPU time of the tiles, ns.
    fn render(gpu: &Gpu, pipe: &EffectPipeline, size: [u32; 2], tiles: &[[u32; 4]], t: f32) -> (Vec<u8>, f64) {
        let shared = &gpu.shared;
        let dev = &shared.device;
        let img = super::super::layer_image(gpu, size[0], size[1], 1, OVER_FORMAT, OVER_FORMAT, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC, false).expect("image");
        let bytes = size[0] as u64 * size[1] as u64 * 4;
        let out = Buffer::new(gpu, bytes, vk::BufferUsageFlags::TRANSFER_DST, MemoryKind::HostRead).expect("read-back");
        // SAFETY: test scaffolding on a device of its own: every object below is made, used by one
        // submission that is waited for, and destroyed in order.
        unsafe {
            let pool = dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(shared.queue_family), None).expect("pool");
            let cb = dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).expect("cb")[0];
            let queries = dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(2), None).expect("queries");
            dev.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).expect("begin");
            dev.cmd_reset_query_pool(cb, queries, 0, 2);
            let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
            let to_attach = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::NONE)
                .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE | vk::AccessFlags2::COLOR_ATTACHMENT_READ)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .image(img.image)
                .subresource_range(range)];
            dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().image_memory_barriers(&to_attach));
            dev.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::ALL_COMMANDS, queries, 0);
            for &tile in tiles {
                effect_tile(dev, cb, pipe, img.attach, size, tile, t);
            }
            dev.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::ALL_COMMANDS, queries, 1);
            let to_copy = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .image(img.image)
                .subresource_range(range)];
            dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().image_memory_barriers(&to_copy));
            let region = vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 },
                image_offset: vk::Offset3D::default(),
                image_extent: vk::Extent3D { width: size[0], height: size[1], depth: 1 },
            };
            dev.cmd_copy_image_to_buffer(cb, img.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, out.handle, &[region]);
            dev.end_command_buffer(cb).expect("end");
            let fence = dev.create_fence(&vk::FenceCreateInfo::default(), None).expect("fence");
            let cbs = [cb];
            let submit = vk::SubmitInfo::default().command_buffers(&cbs);
            {
                let queue = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
                dev.queue_submit(*queue, &[submit], fence).expect("submit");
            }
            dev.wait_for_fences(&[fence], true, 10_000_000_000).expect("the tiles completed");
            let mut stamps = [0u64; 2];
            dev.get_query_pool_results(queries, 0, &mut stamps, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT).expect("timestamps");
            dev.destroy_fence(fence, None);
            dev.destroy_query_pool(queries, None);
            dev.destroy_command_pool(pool, None);
            let mut px = vec![0u8; bytes as usize];
            out.read_into(0, &mut px).expect("read");
            (px, stamps[1].saturating_sub(stamps[0]) as f64 * f64::from(shared.info.timestamp_period_ns))
        }
    }

    /// A flat effect's tiles write `shade`'s colour premultiplied at each pixel's centre, a tile
    /// at a time, the others' pixels kept (lavapipe with validation first, then the GPU under the
    /// hang watcher: `--ignored an_effect_tile`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn an_effect_tile_writes_shade_premultiplied_and_keeps_the_rest() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        // Red rising with x, green with y, half transparent: premultiplied, the colour halves.
        let source = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, uv.y, t, 0.5);\n}\n";
        let (wgsl, ops) = program(source, EffectMode::Flat).expect("program");
        let pipe = EffectPipeline::new(&gpu, &wgsl, ops).expect("pipeline");
        let size = [64, 32];
        let (px, _) = render(&gpu, &pipe, size, &[[0, 0, 32, 32], [32, 0, 32, 32]], 1.0);
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * size[0] + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // RGBA8 UNORM in memory order: r, g, b, a.
        let near = |a: u8, b: f32| (f32::from(a) - b * 255.0).abs() <= 2.0;
        for (x, y) in [(0u32, 0u32), (63, 31), (40, 10), (10, 20)] {
            let [r, g, b, a] = at(x, y);
            let (u, v) = ((x as f32 + 0.5) / 64.0, (y as f32 + 0.5) / 32.0);
            assert!(near(r, u * 0.5) && near(g, v * 0.5) && near(b, 0.5) && near(a, 0.5), "pixel ({x}, {y}) = {:?}, wanted {:?}", [r, g, b, a], [u * 0.5, v * 0.5, 0.5, 0.5]);
        }
        // One tile alone touches its pixels only (the image starts undefined: the second tile's
        // half is not checked).
        let (px, _) = render(&gpu, &pipe, size, &[[0, 0, 32, 32]], 1.0);
        assert!(near(px[0], 0.5 / 64.0 * 0.5), "the first tile's pixels: {:?}", &px[..4]);
    }

    /// U13 (`04c` C8: the time of one evaluated expression per pixel) on this device at its clock
    /// now: a program of a known bound over 256 × 256 tiles, timed by timestamps; then the tile
    /// `effect::tile_px` gives the program for a 2 ms worst case at that U13, timed against 2 ms. A
    /// measurement (`--ignored --nocapture measure_u13`): lavapipe first, then the GPU under the
    /// hang watcher, at rest (the GPU's lowest clock) and busy.
    #[test]
    #[ignore = "a measurement"]
    fn measure_u13() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        // A long chain without a loop: each line a few expressions on the running value.
        let mut body = String::from("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var c = vec4<f32>(uv, t, 1.0);\n");
        for k in 0..400 {
            body.push_str(&format!("    c = fract(c * 1.0{k:03} + vec4<f32>(0.{k:03}));\n"));
        }
        body.push_str("    return c;\n}\n");
        let (wgsl, ops) = program(&body, EffectMode::Flat).expect("program");
        let pipe = EffectPipeline::new(&gpu, &wgsl, ops).expect("pipeline");
        let size = [1024, 1024];
        let tiles: Vec<[u32; 4]> = (0..16).map(|i| [(i % 4) * 256, (i / 4) * 256, 256, 256]).collect();
        let mut u13 = Vec::new();
        for _ in 0..5 {
            let (_, ns) = render(&gpu, &pipe, size, &tiles, 0.5);
            u13.push(ns / (size[0] as f64 * size[1] as f64 * ops as f64));
        }
        u13.sort_by(f64::total_cmp);
        let u = u13[u13.len() / 2];
        let px = tile_px(ops, EffectMode::Flat, u);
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
