//! Gaussian splats of the usual kind: one instanced quad per splat in a precomputed back-to-front order,
//! the 3D covariance projected in the vertex stage, a Gaussian falloff with premultiplied blending in the
//! fragment stage, into a half-size RGBA8 target (the design's `over` layer, `04c` C9). Each fragment also
//! compares against the world layer's depth, as C9.2 specifies.

use super::{Blend, Buffer, Gpu, H, Image, PipelineDesc, W, shader};
use crate::report::{Cfg, Series, SeriesPoint};
use crate::stats::{fit_plane, summarize};
use ash::vk;
use bytemuck::{Pod, Zeroable};
use serde_json::{Value, json};

const TW: u32 = W / 2;
const TH: u32 = H / 2;
const COUNTS: [u32; 3] = [100_000, 200_000, 400_000];
const SCALES: [f32; 3] = [0.5, 1.0, 2.0];
const VIEW_STRIDE: u64 = 256;

const SRC: &str = r#"
struct SplatView {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    focal: vec2<f32>,
    viewport: vec2<f32>,
    size_scale: f32,
    depth_ratio: f32,
    pad: vec2<f32>,
}
struct Splat { pos: vec3<f32>, colour: u32, cov_a: vec3<f32>, pad0: u32, cov_b: vec3<f32>, pad1: u32 }

@group(0) @binding(0) var<uniform> v: SplatView;
@group(0) @binding(1) var<storage, read> splats: array<Splat>;
@group(0) @binding(2) var<storage, read> order: array<u32>;
@group(0) @binding(3) var scene_depth: texture_depth_2d;

const DISCARD: bool = /*DISCARD*/true;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) colour: vec4<f32>,
    @location(2) @interpolate(flat) depth: f32,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    var out: VsOut;
    let s = splats[order[ii]];
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u)) * 2.0 - vec2<f32>(1.0);
    let cam = (v.view * vec4<f32>(s.pos, 1.0)).xyz;
    let clip = v.proj * vec4<f32>(cam, 1.0);
    if (cam.z > -0.1 || abs(clip.x) > clip.w * 1.3 || abs(clip.y) > clip.w * 1.3) {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    // Symmetric 3D covariance, rotated into camera space and projected with the Jacobian of the perspective map.
    let sig = mat3x3<f32>(
        vec3<f32>(s.cov_a.x, s.cov_a.y, s.cov_a.z),
        vec3<f32>(s.cov_a.y, s.cov_b.x, s.cov_b.y),
        vec3<f32>(s.cov_a.z, s.cov_b.y, s.cov_b.z));
    let w = mat3x3<f32>(v.view[0].xyz, v.view[1].xyz, v.view[2].xyz);
    let inv_z = 1.0 / -cam.z;
    let j = mat3x3<f32>(
        vec3<f32>(v.focal.x * inv_z, 0.0, 0.0),
        vec3<f32>(0.0, v.focal.y * inv_z, 0.0),
        vec3<f32>(v.focal.x * cam.x * inv_z * inv_z, v.focal.y * cam.y * inv_z * inv_z, 0.0));
    let t = j * w;
    let cov = t * sig * transpose(t);
    let k = v.size_scale * v.size_scale;
    let a = cov[0][0] * k + 0.3;
    let d = cov[1][1] * k + 0.3;
    let b = cov[0][1] * k;
    let mid = 0.5 * (a + d);
    let rad = length(vec2<f32>(0.5 * (a - d), b));
    let l1 = mid + rad;
    let l2 = max(mid - rad, 0.1);
    var diag = vec2<f32>(b, l1 - a);
    let dl = length(diag);
    diag = select(vec2<f32>(1.0, 0.0), diag / dl, dl > 1e-9);
    let v1 = min(sqrt(2.0 * l1), 1024.0) * diag;
    let v2 = min(sqrt(2.0 * l2), 1024.0) * vec2<f32>(diag.y, -diag.x);
    let centre = clip.xy / clip.w;
    let off_px = (corner.x * v1 + corner.y * v2) * 2.0;
    let z = clip.z / clip.w;
    out.pos = vec4<f32>(centre + off_px * 2.0 / v.viewport, z, 1.0);
    out.uv = corner * 2.0;
    out.colour = unpack4x8unorm(s.colour);
    out.depth = z;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let a = -dot(in.uv, in.uv);
    if (DISCARD && a < -4.0) {
        discard;
    }
    // The world layer's depth (reversed z): a splat fragment behind the scene is discarded.
    let scene = textureLoad(scene_depth, vec2<i32>(in.pos.xy * v.depth_ratio), 0);
    if (DISCARD && scene > in.depth) {
        discard;
    }
    let alpha = exp(a) * in.colour.a;
    return vec4<f32>(in.colour.rgb * alpha, alpha);
}

@vertex
fn vs_depth(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let q = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(q * 2.0 - vec2<f32>(1.0), 0.0004 + 0.0002 * q.x + 0.0001 * q.y, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SplatGpu {
    pos: [f32; 3],
    colour: u32,
    cov_a: [f32; 3],
    pad0: u32,
    cov_b: [f32; 3],
    pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SplatView {
    view: [[f32; 4]; 4],
    proj: [[f32; 4]; 4],
    focal: [f32; 2],
    viewport: [f32; 2],
    size_scale: f32,
    depth_ratio: f32,
    pad: [f32; 2],
    reserved: [f32; 24],
}

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }
    fn normal(&mut self) -> f32 {
        let (u1, u2) = (self.f(), self.f());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    }
}

pub struct Splats<'g> {
    gpu: &'g Gpu,
    layout: vk::PipelineLayout,
    sets: Vec<vk::DescriptorSet>,
    pipe: vk::Pipeline,
    pipe_no_discard: vk::Pipeline,
    target: Image,
    _keep: Vec<Buffer>,
}

impl<'g> Splats<'g> {
    pub fn new(gpu: &'g Gpu) -> Self {
        let d = &gpu.device;
        let near = 0.1f32;
        let f = 1.0 / (30.0f32).to_radians().tan(); // 60 degree vertical field of view
        let aspect = TW as f32 / TH as f32;
        let focal = [f / aspect * TW as f32 * 0.5, f * TH as f32 * 0.5];

        // The cloud: centres spread over the view between 3 and 20 units away (log-uniform in depth), anisotropic
        // Gaussians with random orientation whose projected standard deviation is log-normal around 1 target pixel.
        let n = *COUNTS.last().unwrap() as usize;
        let mut rng = Rng(0xA5A5_1234_5678_9ABC);
        let mut splats = Vec::with_capacity(n);
        let mut depth = Vec::with_capacity(n);
        for _ in 0..n {
            let dist = 3.0 * (20.0f32 / 3.0).powf(rng.f());
            let (sx, sy) = (rng.f() * 1.9 - 0.95, rng.f() * 1.9 - 0.95);
            let pos = [sx * dist * aspect / f, sy * dist / f, -dist];
            let sigma_px = (0.6 * rng.normal()).exp();
            let world = sigma_px * dist / focal[1];
            let scale = [world, world * (0.2 + 0.8 * rng.f()), world * (0.2 + 0.8 * rng.f())];
            // Random rotation from a normalised random quaternion.
            let mut q = [rng.normal(), rng.normal(), rng.normal(), rng.normal()];
            let ql = (q.iter().map(|v| v * v).sum::<f32>()).sqrt().max(1e-6);
            for v in q.iter_mut() {
                *v /= ql;
            }
            let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
            let r = [
                [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
                [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
                [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
            ];
            let mut cov = [[0.0f32; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    for k in 0..3 {
                        cov[i][j] += r[i][k] * scale[k] * scale[k] * r[j][k];
                    }
                }
            }
            let c = |v: f32| ((v.clamp(0.0, 1.0) * 255.0) as u32).min(255);
            let colour = c(0.2 + 0.8 * rng.f()) | (c(0.2 + 0.8 * rng.f()) << 8) | (c(0.2 + 0.8 * rng.f()) << 16) | (c(0.3 + 0.6 * rng.f()) << 24);
            splats.push(SplatGpu { pos, colour, cov_a: [cov[0][0], cov[0][1], cov[0][2]], pad0: 0, cov_b: [cov[1][1], cov[1][2], cov[2][2]], pad1: 0 });
            depth.push(dist);
        }
        let sb = vk::BufferUsageFlags::STORAGE_BUFFER;
        let splat_buf = gpu.buffer_with(&splats, sb);
        // One back-to-front order per count, over the first `count` splats.
        let mut order_bufs = Vec::new();
        for &count in &COUNTS {
            let mut idx: Vec<u32> = (0..count).collect();
            idx.sort_by(|a, b| depth[*b as usize].partial_cmp(&depth[*a as usize]).unwrap());
            order_bufs.push(gpu.buffer_with(&idx, sb));
        }

        // Views: one per size scale.
        let view_buf = gpu.buffer(VIEW_STRIDE * SCALES.len() as u64, vk::BufferUsageFlags::UNIFORM_BUFFER);
        for (i, &s) in SCALES.iter().enumerate() {
            let v = SplatView {
                view: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
                // Infinite far plane, reversed z: z_ndc = near / distance.
                proj: [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, 0.0, -1.0], [0.0, 0.0, near, 0.0]],
                focal,
                viewport: [TW as f32, TH as f32],
                size_scale: s,
                depth_ratio: (W / TW) as f32,
                pad: [0.0; 2],
                reserved: [0.0; 24],
            };
            view_buf.write(i as u64 * VIEW_STRIDE, std::slice::from_ref(&v));
        }

        let compile = |discard: bool| shader::parse("splat", &SRC.replace("/*DISCARD*/true", if discard { "true" } else { "false" }));
        let c = compile(true);
        let c_nd = compile(false);
        let vs = gpu.shader_module(&shader::spirv("splat", &c, naga::ShaderStage::Vertex, "vs_main"));
        let fs = gpu.shader_module(&shader::spirv("splat", &c, naga::ShaderStage::Fragment, "fs_main"));
        let fs_nd = gpu.shader_module(&shader::spirv("splat", &c_nd, naga::ShaderStage::Fragment, "fs_main"));
        let vs_depth = gpu.shader_module(&shader::spirv("splat", &c, naga::ShaderStage::Vertex, "vs_depth"));

        let target = gpu.image(TW, TH, vk::Format::R8G8B8A8_UNORM, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC, 1, 1);
        let scene_depth = gpu.image(W, H, vk::Format::D32_SFLOAT, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED, 1, 1);

        let (layout, sets);
        unsafe {
            let fv = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
            let bindings = [
                vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1).stage_flags(fv),
                vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(fv),
                vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(fv),
                vk::DescriptorSetLayoutBinding::default().binding(3).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(1).stage_flags(fv),
            ];
            let dsl = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None).expect("splat dsl");
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, descriptor_count: 4 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 8 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 4 },
            ];
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(4).pool_sizes(&sizes), None).expect("splat pool");
            let layouts = [dsl];
            layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None).expect("splat layout");

            // Scene depth with real (non-constant) content, far behind every splat, then read-only for sampling.
            let depth_pipe = gpu.pipeline(&PipelineDesc {
                label: "splat-depth",
                vs: vs_depth,
                vs_entry: c"vs_depth",
                fs: None,
                fs_entry: c"fs_main",
                layout,
                colour_format: None,
                depth_format: Some(vk::Format::D32_SFLOAT),
                blend: Blend::Opaque,
                topology: vk::PrimitiveTopology::TRIANGLE_LIST,
                cull: vk::CullModeFlags::NONE,
                depth_test: true,
                depth_write: true,
                depth_compare: vk::CompareOp::ALWAYS,
                vertex_bindings: &[],
                vertex_attributes: &[],
            });
            gpu.one_shot(|cmd| {
                gpu.barrier(cmd, &target, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                gpu.barrier(cmd, &scene_depth, vk::ImageLayout::UNDEFINED, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL);
                gpu.begin_pass(cmd, None, Some((scene_depth.view, vk::AttachmentLoadOp::CLEAR, 0.0)), scene_depth.extent);
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, depth_pipe);
                gpu.set_viewport_scissor(cmd, W, H, None);
                d.cmd_draw(cmd, 3, 1, 0, 0);
                gpu.end_pass(cmd);
                gpu.barrier(cmd, &scene_depth, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL);
            });

            let mut out_sets = Vec::new();
            for ob in &order_bufs {
                let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts)).expect("splat set")[0];
                let vi = [vk::DescriptorBufferInfo { buffer: view_buf.buf, offset: 0, range: 160 }];
                let si = [vk::DescriptorBufferInfo { buffer: splat_buf.buf, offset: 0, range: vk::WHOLE_SIZE }];
                let oi = [vk::DescriptorBufferInfo { buffer: ob.buf, offset: 0, range: vk::WHOLE_SIZE }];
                let di = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: scene_depth.view, image_layout: vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL }];
                d.update_descriptor_sets(
                    &[
                        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&vi),
                        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&si),
                        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&oi),
                        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(3).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&di),
                    ],
                    &[],
                );
                out_sets.push(set);
            }
            sets = out_sets;
        }
        let mk = |fs: vk::ShaderModule| {
            gpu.pipeline(&PipelineDesc {
                label: "splat",
                vs,
                vs_entry: c"vs_main",
                fs: Some(fs),
                fs_entry: c"fs_main",
                layout,
                colour_format: Some(vk::Format::R8G8B8A8_UNORM),
                depth_format: None,
                blend: Blend::PremulOver,
                topology: vk::PrimitiveTopology::TRIANGLE_STRIP,
                cull: vk::CullModeFlags::NONE,
                depth_test: false,
                depth_write: false,
                depth_compare: vk::CompareOp::ALWAYS,
                vertex_bindings: &[],
                vertex_attributes: &[],
            })
        };
        let pipe = mk(fs);
        let pipe_no_discard = mk(fs_nd);
        let mut keep = vec![splat_buf, view_buf];
        keep.extend(order_bufs);
        Self { gpu, layout, sets, pipe, pipe_no_discard, target, _keep: keep }
    }

    fn draw(&self, cmd: vk::CommandBuffer, pipe: vk::Pipeline, count_index: usize, scale_index: usize, scissored: bool, times: u32) {
        let gpu = self.gpu;
        unsafe {
            gpu.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            gpu.device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.sets[count_index]], &[(scale_index as u64 * VIEW_STRIDE) as u32]);
            let sc = if scissored { Some(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: 0, height: 0 } }) } else { None };
            gpu.set_viewport_scissor(cmd, TW, TH, sc);
            for _ in 0..times {
                gpu.device.cmd_draw(cmd, 4, COUNTS[count_index], 0, 0);
            }
        }
    }

    fn count(&self, pipe: vk::Pipeline, ci: usize, si: usize) -> u64 {
        let gpu = self.gpu;
        gpu.count_samples(&|cmd, begin, end| {
            gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::CLEAR, [0.0; 4])), None, self.target.extent);
            begin(cmd);
            self.draw(cmd, pipe, ci, si, false, 1);
            end(cmd);
            gpu.end_pass(cmd);
        })
    }

    /// One splat pass (200,000 splats at their authored size into the half-size target) as one frame, back to
    /// back and at 60 Hz.
    pub fn pacing(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        let name = "pacing/splat_pass_200k";
        if !cfg.wants(name) {
            return;
        }
        let gpu = self.gpu;
        let prologue = |cmd: vk::CommandBuffer| {
            gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::CLEAR, [0.0; 4])), None, self.target.extent);
            gpu.end_pass(cmd);
        };
        let frame = |cmd: vk::CommandBuffer| {
            gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, self.target.extent);
            self.draw(cmd, self.pipe, 1, 1, false, 1);
            gpu.end_pass(cmd);
        };
        let mut row = gpu.pace(cfg, name, "one pass of 200,000 splats at size scale 1 into the 960x540 target", false, &prologue, &frame);
        row["kind"] = json!("splats");
        out.push(row);
    }

    pub fn run(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("splat/") {
            return;
        }
        let gpu = self.gpu;
        let prologue = |cmd: vk::CommandBuffer| {
            gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::CLEAR, [0.0; 4])), None, self.target.extent);
            gpu.end_pass(cmd);
        };
        if let Some(dir) = &cfg.dump_dir {
            gpu.one_shot(|cmd| {
                gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::CLEAR, [0.0, 0.0, 0.0, 1.0])), None, self.target.extent);
                self.draw(cmd, self.pipe, 0, 1, false, 1);
                gpu.end_pass(cmd);
            });
            let mut rgba = gpu.readback(&self.target, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, 4);
            for p in rgba.chunks_exact_mut(4) {
                p[3] = 255;
            }
            let _ = std::fs::create_dir_all(dir);
            let _ = super::write_png(&dir.join("splat_100k_scale1.png"), TW, TH, &rgba);
        }

        // Vertex side: every fragment scissored away; one draw of n splats per pass, repeated to reach the
        // minimum pass time.
        let mut points = Vec::new();
        for ci in 0..COUNTS.len() {
            let body = |cmd: vk::CommandBuffer, times: u32| {
                gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, self.target.extent);
                self.draw(cmd, self.pipe, ci, 1, true, times);
                gpu.end_pass(cmd);
            };
            let samples = gpu.time(cfg.warmup, cfg.reps, true, &prologue, &|c| body(c, 4));
            points.push(SeriesPoint { n: COUNTS[ci] as f64, units: COUNTS[ci] as f64 * 4.0, samples });
        }
        let vertex = Series { points };
        let vfit = vertex.gpu_fit();
        println!("  splat/vertex                                 {:9.0} splats/ms ({:.2} ns per splat; fragments scissored away; intercept {:.0} us)", 1e6 / vfit.slope, vfit.slope, vfit.intercept / 1e3);
        out.push(json!({
            "name": "splat/vertex", "group": "splat", "load_threads": cfg.load_threads,
            "note": "covariance projection in the vertex stage, four vertices per splat, order buffer indirection; every fragment scissored away",
            "splats_per_ms": 1e6 / vfit.slope, "ns_per_splat": vfit.slope, "series": vertex.to_json("splats"),
        }));

        // Whole pass at three counts and three sizes: time = splats * a + quad fragments * b + c.
        let (mut xs_n, mut xs_px, mut ys) = (Vec::new(), Vec::new(), Vec::new());
        let mut detail = Vec::new();
        for (si, &scale) in SCALES.iter().enumerate() {
            for ci in 0..COUNTS.len() {
                let quad_px = self.count(self.pipe_no_discard, ci, si) as f64;
                let kept_px = self.count(self.pipe, ci, si) as f64;
                let body = |cmd: vk::CommandBuffer| {
                    gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, self.target.extent);
                    self.draw(cmd, self.pipe, ci, si, false, 1);
                    gpu.end_pass(cmd);
                };
                let samples = gpu.time(cfg.warmup, cfg.reps, true, &prologue, &body);
                let s = summarize(&samples.gpu_ns);
                let w = summarize(&samples.wall_ns);
                xs_n.push(COUNTS[ci] as f64);
                xs_px.push(quad_px);
                ys.push(s.median);
                println!(
                    "  splat/pass n={:6} scale={:3.1}                {:7.3} ms (p95 {:7.3}; wall {:7.3})  quad fragments {:6.2} M ({:5.1} per splat), kept {:6.2} M",
                    COUNTS[ci], scale, s.median / 1e6, s.p95 / 1e6, w.median / 1e6, quad_px / 1e6, quad_px / COUNTS[ci] as f64, kept_px / 1e6
                );
                detail.push(json!({
                    "splats": COUNTS[ci], "size_scale": scale, "quad_fragments": quad_px, "kept_fragments": kept_px,
                    "gpu_ns": s.to_json(), "wall_ns": w.to_json(), "raw_gpu_ns": samples.gpu_ns, "raw_wall_ns": samples.wall_ns,
                    "gt_act_mhz": summarize(&samples.gt_mhz.iter().map(|m| *m as f64).collect::<Vec<_>>()).to_json(),
                }));
            }
        }
        if let Some((per_splat, per_px, c)) = fit_plane(&xs_n, &xs_px, &ys) {
            let worst = xs_n.iter().zip(&xs_px).zip(&ys).map(|((n, p), y)| ((per_splat * n + per_px * p + c - y) / y).abs()).fold(0.0, f64::max);
            println!(
                "  splat/fit                                    {:.2} ns per splat ({:.0} splats/ms) + {:.4} ns per quad fragment ({:.2} G fragments/s) + {:.0} us; worst residual {:.1} %",
                per_splat, 1e6 / per_splat, per_px, 1.0 / per_px, c / 1e3, worst * 100.0
            );
            out.push(json!({
                "name": "splat/fit", "group": "splat", "load_threads": cfg.load_threads,
                "note": "least squares over 3 counts x 3 sizes: pass time = splats * a + quad fragments * b + c; target 960x540 RGBA8, premultiplied blend, back to front, depth comparison per fragment",
                "ns_per_splat": per_splat, "splats_per_ms": 1e6 / per_splat,
                "ns_per_quad_fragment": per_px, "g_quad_fragments_per_s": 1.0 / per_px,
                "constant_ns": c, "worst_relative_residual": worst, "points": detail,
            }));
        }
    }
}
