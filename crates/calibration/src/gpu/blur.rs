//! Blur: the cost of one tap, and a full separable Gaussian blur of a 1080p layer at radius 12 and 24.
//!
//! "Radius R" here means the kernel reaches R texels to each side (2R + 1 texels per pass, sigma = R / 2).
//! With the usual linear-sampling pairing that is R + 1 bilinear fetches per pass. A "tap" is one such fetch
//! with its multiply-add.

use super::{Blend, Gpu, H, Image, PipelineDesc, W, shader};
use crate::report::Cfg;
use crate::stats::fit_line;
use ash::vk;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Weights and offsets (in texels) of a Gaussian of half-width `radius`, with texel pairs merged into single
/// bilinear fetches. Returns (centre weight, [(offset, weight)]) for one side.
pub fn kernel(radius: u32) -> (f32, Vec<(f32, f32)>) {
    let sigma = (radius as f32 / 2.0).max(0.5);
    let w: Vec<f32> = (0..=radius).map(|i| (-(i as f32 * i as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let total: f32 = w[0] + 2.0 * w[1..].iter().sum::<f32>();
    let w: Vec<f32> = w.iter().map(|x| x / total).collect();
    let mut pairs = Vec::new();
    let mut i = 1;
    while i <= radius as usize {
        if i + 1 <= radius as usize {
            let ws = w[i] + w[i + 1];
            pairs.push(((i as f32 * w[i] + (i + 1) as f32 * w[i + 1]) / ws, ws));
            i += 2;
        } else {
            pairs.push((i as f32, w[i]));
            i += 1;
        }
    }
    (w[0], pairs)
}

fn wgsl(radius: u32) -> (String, u32) {
    let (w0, pairs) = kernel(radius);
    let mut body = format!("    var acc = textureSampleLevel(src, samp, uv, 0.0) * {w0:?};\n");
    for (off, w) in &pairs {
        body += &format!(
            "    acc += (textureSampleLevel(src, samp, uv + p.dir * {off:?}, 0.0) + textureSampleLevel(src, samp, uv - p.dir * {off:?}, 0.0)) * {w:?};\n"
        );
    }
    let taps = 1 + 2 * pairs.len() as u32;
    let src = format!(
        r#"
struct Params {{ dir: vec2<f32>, inv_size: vec2<f32> }}
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> p: Params;

struct VsOut {{ @builtin(position) pos: vec4<f32> }}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {{
    var out: VsOut;
    let q = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    out.pos = vec4<f32>(q * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
    return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
    let uv = in.pos.xy * p.inv_size;
{body}    return acc;
}}
"#
    );
    (src, taps)
}

struct Chain {
    /// Sampled by the horizontal pass.
    set_h: vk::DescriptorSet,
    /// Sampled by the vertical pass (the intermediate image).
    set_v: vk::DescriptorSet,
    tmp: Image,
    dst: Image,
}

pub struct Blur<'g> {
    gpu: &'g Gpu,
    layout: vk::PipelineLayout,
    chains: HashMap<vk::Format, Chain>,
    pipelines: HashMap<(vk::Format, u32), (vk::Pipeline, u32)>,
    dsl: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    sampler: vk::Sampler,
    source: HashMap<vk::Format, Image>,
}

const RADII: [u32; 5] = [0, 2, 6, 12, 24];

impl<'g> Blur<'g> {
    pub fn new(gpu: &'g Gpu) -> Self {
        let d = &gpu.device;
        unsafe {
            let bindings = [
                vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
            ];
            let dsl = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None).expect("blur dsl");
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 32 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 32 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 32 },
            ];
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(32).pool_sizes(&sizes), None).expect("blur pool");
            let layouts = [dsl];
            let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None).expect("blur layout");
            let sampler = gpu.sampler(vk::Filter::LINEAR, vk::SamplerMipmapMode::NEAREST, vk::SamplerAddressMode::CLAMP_TO_EDGE, None, 1.0);
            Self { gpu, layout, chains: HashMap::new(), pipelines: HashMap::new(), dsl, pool, sampler, source: HashMap::new() }
        }
    }

    fn set(&self, image: &Image, dir: [f32; 2], size: (u32, u32)) -> vk::DescriptorSet {
        let d = &self.gpu.device;
        unsafe {
            let layouts = [self.dsl];
            let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.pool).set_layouts(&layouts)).expect("blur set")[0];
            let params: [f32; 4] = [dir[0] / size.0 as f32, dir[1] / size.1 as f32, 1.0 / size.0 as f32, 1.0 / size.1 as f32];
            let ubo = self.gpu.buffer_with(&params, vk::BufferUsageFlags::UNIFORM_BUFFER);
            let ii = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: image.view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
            let si = [vk::DescriptorImageInfo { sampler: self.sampler, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            let bi = [vk::DescriptorBufferInfo { buffer: ubo.buf, offset: 0, range: 16 }];
            d.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&ii),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&si),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&bi),
                ],
                &[],
            );
            set
        }
    }

    /// A 1080p source with real content in `format`: drawn once by a blit from generated pixels.
    fn prepare(&mut self, format: vk::Format) {
        if self.chains.contains_key(&format) {
            return;
        }
        let gpu = self.gpu;
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        // Source content is uploaded as RGBA8 and blitted into the test format so both formats hold the same picture.
        let upload = gpu.image(W, H, vk::Format::R8G8B8A8_UNORM, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC, 1, 1);
        gpu.upload(&upload, 0, 0, W, H, &scene_pixels(W, H), true, false);
        let src = gpu.image(W, H, format, usage, 1, 1);
        let tmp = gpu.image(W, H, format, usage, 1, 1);
        let dst = gpu.image(W, H, format, usage, 1, 1);
        gpu.one_shot(|cmd| unsafe {
            gpu.barrier(cmd, &upload, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
            gpu.barrier(cmd, &src, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            let sub = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
            let full = [vk::Offset3D { x: 0, y: 0, z: 0 }, vk::Offset3D { x: W as i32, y: H as i32, z: 1 }];
            let blit = vk::ImageBlit { src_subresource: sub, src_offsets: full, dst_subresource: sub, dst_offsets: full };
            gpu.device.cmd_blit_image(cmd, upload.img, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, src.img, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::NEAREST);
            gpu.barrier(cmd, &src, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            for img in [&tmp, &dst] {
                gpu.barrier(cmd, img, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
        });
        let chain = Chain {
            set_h: self.set(&src, [1.0, 0.0], (W, H)),
            set_v: self.set(&tmp, [0.0, 1.0], (W, H)),
            tmp,
            dst,
        };
        self.source.insert(format, src);
        self.chains.insert(format, chain);
        for radius in RADII {
            let (src, taps) = wgsl(radius);
            let c = shader::parse("blur", &src);
            let vs = gpu.shader_module(&shader::spirv("blur", &c, naga::ShaderStage::Vertex, "vs_main"));
            let fs = gpu.shader_module(&shader::spirv("blur", &c, naga::ShaderStage::Fragment, "fs_main"));
            let p = gpu.pipeline(&PipelineDesc {
                label: "blur",
                vs,
                vs_entry: c"vs_main",
                fs: Some(fs),
                fs_entry: c"fs_main",
                layout: self.layout,
                colour_format: Some(format),
                depth_format: None,
                blend: Blend::Opaque,
                topology: vk::PrimitiveTopology::TRIANGLE_LIST,
                cull: vk::CullModeFlags::NONE,
                depth_test: false,
                depth_write: false,
                depth_compare: vk::CompareOp::ALWAYS,
                vertex_bindings: &[],
                vertex_attributes: &[],
            });
            self.pipelines.insert((format, radius), (p, taps));
        }
    }

    fn pass(&self, cmd: vk::CommandBuffer, pipeline: vk::Pipeline, set: vk::DescriptorSet, target: &Image) {
        let gpu = self.gpu;
        unsafe {
            gpu.begin_pass(cmd, Some((target, vk::AttachmentLoadOp::DONT_CARE, [0.0; 4])), None, target.extent);
            gpu.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            gpu.device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[set], &[]);
            gpu.set_viewport_scissor(cmd, target.extent.width, target.extent.height, None);
            gpu.device.cmd_draw(cmd, 3, 1, 0, 0);
            gpu.end_pass(cmd);
        }
    }

    /// The full separable blur of a 1080p layer as one frame, back to back and at 60 Hz.
    pub fn pacing(&mut self, cfg: &Cfg, out: &mut Vec<Value>) {
        let gpu = self.gpu;
        let format = vk::Format::B8G8R8A8_UNORM;
        self.prepare(format);
        let chain = &self.chains[&format];
        for radius in [12u32, 24] {
            let name = format!("pacing/blur_separable_radius{radius}");
            if !cfg.wants(&name) {
                continue;
            }
            let (pipe, _) = self.pipelines[&(format, radius)];
            let frame = |cmd: vk::CommandBuffer| {
                self.pass(cmd, pipe, chain.set_h, &chain.tmp);
                gpu.barrier(cmd, &chain.tmp, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                self.pass(cmd, pipe, chain.set_v, &chain.dst);
                gpu.barrier(cmd, &chain.tmp, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            };
            let mut row = gpu.pace(cfg, &name, &format!("full separable blur of one 1080p layer, radius {radius}, 8-bit"), false, &|_| {}, &frame);
            row["kind"] = json!("blur");
            out.push(row);
        }
    }

    pub fn run(&mut self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("blur/") {
            return;
        }
        let gpu = self.gpu;
        for format in [vk::Format::B8G8R8A8_UNORM, vk::Format::R16G16B16A16_SFLOAT] {
            self.prepare(format);
            let fl = super::ui::format_label(format);
            let chain = &self.chains[&format];

            // (a) One tap: single horizontal passes over 1080p with 1, 3, 7, 13 and 25 fetches.
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            let mut detail = Vec::new();
            for radius in [0u32, 2, 6, 12, 24] {
                let (pipe, taps) = self.pipelines[&(format, radius)];
                let body = |cmd: vk::CommandBuffer, n: u32| {
                    for _ in 0..n {
                        self.pass(cmd, pipe, chain.set_h, &chain.dst);
                    }
                };
                let sizes = gpu.auto_sizes(cfg, 64, &|_| {}, &body);
                let series = gpu.sweep(cfg, &sizes, (W * H) as f64, &|_| {}, &body);
                let ns_px = series.gpu_fit().slope;
                xs.push(taps as f64);
                ys.push(ns_px);
                detail.push(json!({ "taps": taps, "ns_per_px": ns_px, "series": series.to_json("px") }));
            }
            let fit = fit_line(&xs, &ys);
            println!(
                "  blur/tap/{fl:<40} {:.4} ns per tap per px = {:.2} G taps/s; pass overhead {:.3} ns per px (r2 {:.4})",
                fit.slope, 1.0 / fit.slope, fit.intercept, fit.r2
            );
            out.push(json!({
                "name": format!("blur/tap/{fl}"), "group": "blur", "format": fl, "load_threads": cfg.load_threads,
                "note": "single full-screen passes with 1, 5, 13, 25 and 49 texels covered by 1, 3, 7, 13 and 25 bilinear fetches; slope over the fetch count",
                "ns_per_tap_per_px": fit.slope, "gtaps_per_s": 1.0 / fit.slope, "ns_per_px_pass_overhead": fit.intercept, "fit": fit.to_json(), "points": detail,
            }));

            // (b) Full separable blur of the 1080p layer: horizontal into a temporary, vertical into the result,
            //     with the two layout transitions a render-to-texture chain needs.
            for radius in [12u32, 24] {
                let (pipe, taps) = self.pipelines[&(format, radius)];
                let body = |cmd: vk::CommandBuffer, n: u32| {
                    for _ in 0..n {
                        self.pass(cmd, pipe, chain.set_h, &chain.tmp);
                        gpu.barrier(cmd, &chain.tmp, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                        self.pass(cmd, pipe, chain.set_v, &chain.dst);
                        gpu.barrier(cmd, &chain.tmp, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                    }
                };
                let sizes = gpu.auto_sizes(cfg, 32, &|_| {}, &body);
                let series = gpu.sweep(cfg, &sizes, 1.0, &|_| {}, &body);
                let ns = series.gpu_fit().slope;
                println!("  blur/separable_full_res/radius{radius}/{fl:<22} {:.3} ms per 1080p layer ({taps} fetches per pass, two passes)", ns / 1e6);
                out.push(json!({
                    "name": format!("blur/separable_full_res/radius{radius}/{fl}"), "group": "blur", "format": fl, "radius": radius, "load_threads": cfg.load_threads,
                    "fetches_per_pass": taps, "ms_per_1080p_layer": ns / 1e6, "ns_per_blur": ns,
                    "note": "horizontal + vertical pass at 1920x1080, including the two layout transitions of the intermediate image",
                    "series": series.to_json("blurs"),
                }));
            }
        }
    }
}

/// A picture with edges, gradients and noise (what a backdrop looks like), RGBA8.
fn scene_pixels(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let mut seed = 0xC0FF_EE11u32;
    for y in 0..h {
        for x in 0..w {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 24) & 0x3F) as u32;
            let card = ((x / 240) + (y / 108)) % 2 == 0;
            let stripe = (x % 16 < 2) || (y % 24 < 2);
            let base = if card { 60 } else { 150 };
            let i = ((y * w + x) * 4) as usize;
            out[i] = (base + n + if stripe { 60 } else { 0 }).min(255) as u8;
            out[i + 1] = (base / 2 + (x * 200 / w) + n / 2).min(255) as u8;
            out[i + 2] = (40 + (y * 200 / h) + n).min(255) as u8;
            out[i + 3] = 255;
        }
    }
    out
}
