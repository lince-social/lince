//! User shaders at their bound (`04c` C8, R34): a generated WGSL fragment program without loops whose
//! `shade` function has exactly N expressions in naga's intermediate form, N up to 4,096, the measure the
//! design's static check uses. Measured in the form the design runs it: tiles of 256 x 256 pixels written into
//! an RGBA8 effect image, unblended.
//!
//! One expression is not one unit of work, so four operation mixes are generated: what ordinary shader code
//! looks like, the cheapest possible program, scalar transcendental functions only, and four-component
//! transcendental functions only (the dearest program the count allows).

use super::{Blend, Gpu, Image, PipelineDesc, shader};
use crate::report::Cfg;
use crate::stats::fit_line;
use ash::vk;
use serde_json::{Value, json};

const TILE: u32 = 256;
const IMG_W: u32 = 2048;
const IMG_H: u32 = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mix {
    Typical,
    Cheap,
    Transcendental,
    Vec4Transcendental,
}

impl Mix {
    fn label(self) -> &'static str {
        match self {
            Mix::Typical => "typical",
            Mix::Cheap => "add_mul_only",
            Mix::Transcendental => "scalar_transcendental",
            Mix::Vec4Transcendental => "vec4_transcendental",
        }
    }
    fn note(self) -> &'static str {
        match self {
            Mix::Typical => "ordinary shader code: mostly multiply/add on scalars and vec3, some dot/length/normalize/mix/clamp, about one transcendental in eight operations",
            Mix::Cheap => "scalar add and multiply only: the cheapest program of this size",
            Mix::Transcendental => "every operation is a scalar sin, cos, exp, log, pow, sqrt, atan2 or division",
            Mix::Vec4Transcendental => "every operation is a four-component pow, atan2, exp, log, sin or cos: the dearest program the expression count allows",
        }
    }
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn lit(&mut self) -> String {
        format!("{:.3}", 0.11 + (self.below(1900) as f32) / 1000.0)
    }
}

/// One generated statement; `k` is its index. Scalars are s0, s1, …; vec3 are v0, …; vec4 are q0, ….
/// Every statement reads the results of earlier statements, so nothing is dead.
fn statement(mix: Mix, rng: &mut Lcg, k: usize) -> String {
    let s = |j: usize| format!("s{}", k.saturating_sub(j));
    let v = |j: usize| format!("v{}", k.saturating_sub(j));
    let q = |j: usize| format!("q{}", k.saturating_sub(j));
    let (l1, l2) = (rng.lit(), rng.lit());
    let (s1, s2, s3) = (s(1), s(2 + rng.below(5) as usize), s(3 + rng.below(9) as usize));
    let (v1, v2) = (v(1), v(2 + rng.below(5) as usize));
    let (q1, q2) = (q(1), q(2 + rng.below(5) as usize));
    let (sk, vk_, qk) = (format!("s{k}"), format!("v{k}"), format!("q{k}"));
    // Each arm defines all three of sK, vK, qK so later statements can read any of them; the carried-over
    // ones are plain renames and cost no expression.
    let keep_v = format!("let {vk_} = {v1}; let {qk} = {q1};");
    let keep_s = format!("let {sk} = {s1}; let {qk} = {q1};");
    let keep_sv = format!("let {sk} = {s1}; let {vk_} = {v1};");
    match mix {
        Mix::Cheap => match rng.below(3) {
            0 => format!("let {sk} = {s1} * {s2} + {s3}; {keep_v}"),
            1 => format!("let {sk} = ({s1} + {s2}) * {l1}; {keep_v}"),
            _ => format!("let {sk} = {s1} * {l1} + {s2} * {l2}; {keep_v}"),
        },
        Mix::Transcendental => match rng.below(8) {
            0 => format!("let {sk} = sin({s1} + {s2}); {keep_v}"),
            1 => format!("let {sk} = cos({s1} * {l1}); {keep_v}"),
            2 => format!("let {sk} = exp(-abs({s1})) + {s2}; {keep_v}"),
            3 => format!("let {sk} = log(abs({s1}) + {l1}); {keep_v}"),
            4 => format!("let {sk} = pow(abs({s1}) + {l1}, {l2}); {keep_v}"),
            5 => format!("let {sk} = sqrt(abs({s1} * {s2}) + {l1}); {keep_v}"),
            6 => format!("let {sk} = atan2({s1}, {s2} + {l1}); {keep_v}"),
            _ => format!("let {sk} = {s1} / (abs({s2}) + {l1}); {keep_v}"),
        },
        Mix::Vec4Transcendental => match rng.below(6) {
            0 => format!("let {qk} = pow(abs({q1}) + vec4<f32>({l1}), {q2} + vec4<f32>({l2})); {keep_sv}"),
            1 => format!("let {qk} = atan2({q1}, {q2} + vec4<f32>({l1})); {keep_sv}"),
            2 => format!("let {qk} = exp(-abs({q1})) + {q2}; {keep_sv}"),
            3 => format!("let {qk} = log(abs({q1}) + vec4<f32>({l1})); {keep_sv}"),
            4 => format!("let {qk} = sin({q1} + {q2}); {keep_sv}"),
            _ => format!("let {qk} = cos({q1} * {l1}); {keep_sv}"),
        },
        Mix::Typical => match rng.below(24) {
            0..=4 => format!("let {sk} = {s1} * {s2} + {s3}; {keep_v}"),
            5..=7 => format!("let {sk} = ({s1} - {s2}) * {l1} + uv.x; {keep_v}"),
            8..=10 => format!("let {vk_} = {v1} * {s1} + {v2}; {keep_s}"),
            11 | 12 => format!("let {vk_} = {v1} * {v2} - vec3<f32>({l1}); {keep_s}"),
            13 => format!("let {sk} = dot({v1}, {v2}) * {l1}; {keep_v}"),
            14 => format!("let {sk} = length({v1}.xy - uv) + {s2}; {keep_v}"),
            15 => format!("let {vk_} = normalize({v1} + vec3<f32>({l1}, {l2}, {s1})); {keep_s}"),
            16 => format!("let {vk_} = mix({v1}, {v2}, {l1}); {keep_s}"),
            17 => format!("let {sk} = clamp({s1} * {l1}, -{l2}, {l2}) + {s2}; {keep_v}"),
            18 => format!("let {sk} = smoothstep(-{l1}, {l2}, {s1}) - {s2} * {l1}; {keep_v}"),
            19 => format!("let {sk} = sin({s1} * {l1} + t); {keep_v}"),
            20 => format!("let {vk_} = cos({v1} * {l1} + vec3<f32>(t)); {keep_s}"),
            21 => format!("let {sk} = fract({s1} * {l1}) - abs({s2}); {keep_v}"),
            22 => format!("let {sk} = sqrt(abs({s1}) + {l1}) * {s2}; {keep_v}"),
            _ => format!("let {sk} = {s1} / (abs({s2}) + {l1}); {keep_v}"),
        },
    }
}

pub struct Program {
    pub source: String,
    pub expressions: u64,
    pub stats: shader::ExprStats,
    pub statements: usize,
    pub compiled: shader::Compiled,
}

/// Generate a program whose `shade` has exactly `target` naga expressions.
pub fn generate(mix: Mix, target: u64, volume_steps: u32) -> Program {
    let build = |statements: usize, pad: usize| -> String {
        let mut rng = Lcg(0xC0DE_0000 + mix as u64);
        let mut body = String::new();
        body += "    let s0 = uv.x * 1.7 + t * 0.1;\n    let v0 = vec3<f32>(uv, t * 0.05);\n    let q0 = vec4<f32>(uv, uv.yx) + vec4<f32>(t * 0.01);\n";
        for k in 1..=statements {
            body += "    ";
            body += &statement(mix, &mut rng, k);
            body += "\n";
        }
        // Single-expression statements to land exactly on the target.
        let mut last = format!("s{statements}");
        for p in 0..pad {
            body += &format!("    let p{p} = -{last};\n");
            last = format!("p{p}");
        }
        body += &format!("    return vec4<f32>(fract(v{statements}) * 0.5 + fract(q{statements}.xyz) * 0.25, fract({last}));\n");
        let main = if volume_steps == 0 {
            "    return shade(in.pos.xy * u.inv_res, u.time);".to_string()
        } else {
            // The engine's march loop: the user function is called once per step.
            format!(
                "    var acc = vec4<f32>(0.0);\n    for (var i = 0u; i < {volume_steps}u; i++) {{\n        acc += shade(in.pos.xy * u.inv_res + vec2<f32>(f32(i) * 0.003), u.time) * {:.5};\n    }}\n    return acc;",
                1.0 / volume_steps as f32
            )
        };
        format!(
            r#"
struct U {{ inv_res: vec2<f32>, time: f32, pad: f32 }}
@group(0) @binding(0) var<uniform> u: U;
struct VsOut {{ @builtin(position) pos: vec4<f32> }}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {{
    var out: VsOut;
    let q = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    out.pos = vec4<f32>(q * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
    return out;
}}

fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {{
{body}}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
{main}
}}
"#
        )
    };
    let count = |src: &str| -> (u64, shader::Compiled) {
        let c = shader::parse("user", src);
        let h = shader::find_function(&c.module, "shade").expect("shade");
        (shader::expression_bound(&c.module, h), c)
    };
    // Grow the statement count until the bound is reached, back off one statement, then pad.
    let (base, _) = count(&build(0, 0));
    assert!(base <= target, "target below the fixed part of the program");
    let (mut lo, mut hi) = (0usize, 1usize);
    while count(&build(hi, 0)).0 <= target {
        lo = hi;
        hi *= 2;
    }
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if count(&build(mid, 0)).0 <= target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let (have, _) = count(&build(lo, 0));
    let mut pad = (target - have) as usize;
    let mut source = build(lo, pad);
    let (mut expressions, mut compiled) = count(&source);
    // A padding statement is expected to add exactly one expression; correct if the front end counts otherwise.
    for _ in 0..4 {
        if expressions == target {
            break;
        }
        pad = (pad as i64 + target as i64 - expressions as i64).max(0) as usize;
        source = build(lo, pad);
        (expressions, compiled) = count(&source);
    }
    assert_eq!(expressions, target, "generator did not land on the expression target");
    let h = shader::find_function(&compiled.module, "shade").unwrap();
    let stats = shader::expr_stats(&compiled.module.functions[h]);
    Program { source, expressions, stats, statements: lo, compiled }
}

pub struct User<'g> {
    gpu: &'g Gpu,
    layout: vk::PipelineLayout,
    set: vk::DescriptorSet,
    target: Image,
}

impl<'g> User<'g> {
    pub fn new(gpu: &'g Gpu) -> Self {
        let d = &gpu.device;
        let target = gpu.image(IMG_W, IMG_H, vk::Format::R8G8B8A8_UNORM, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::SAMPLED, 1, 1);
        gpu.one_shot(|cmd| gpu.barrier(cmd, &target, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL));
        let params: [f32; 4] = [1.0 / IMG_W as f32, 1.0 / IMG_H as f32, 3.7, 0.0];
        let ubo = gpu.buffer_with(&params, vk::BufferUsageFlags::UNIFORM_BUFFER);
        unsafe {
            let bindings = [vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
            let dsl = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None).expect("user dsl");
            let sizes = [vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 1 }];
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None).expect("user pool");
            let layouts = [dsl];
            let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts)).expect("user set")[0];
            let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None).expect("user layout");
            let bi = [vk::DescriptorBufferInfo { buffer: ubo.buf, offset: 0, range: 16 }];
            d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&bi)], &[]);
            Self { gpu, layout, set, target }
        }
    }

    /// Translate and create the pipeline; returns it with the CPU times of each step (ms).
    fn build(&self, p: &Program) -> (vk::Pipeline, f64, f64, f64) {
        let gpu = self.gpu;
        let t0 = std::time::Instant::now();
        let _reparse = shader::parse("user", &p.source);
        let t_parse = t0.elapsed().as_secs_f64() * 1e3;
        let t0 = std::time::Instant::now();
        let vs_spv = shader::spirv("user", &p.compiled, naga::ShaderStage::Vertex, "vs_main");
        let fs_spv = shader::spirv("user", &p.compiled, naga::ShaderStage::Fragment, "fs_main");
        let t_spv = t0.elapsed().as_secs_f64() * 1e3;
        let t0 = std::time::Instant::now();
        let vs = gpu.shader_module(&vs_spv);
        let fs = gpu.shader_module(&fs_spv);
        let pipe = gpu.pipeline(&PipelineDesc {
            label: "user",
            vs,
            vs_entry: c"vs_main",
            fs: Some(fs),
            fs_entry: c"fs_main",
            layout: self.layout,
            colour_format: Some(vk::Format::R8G8B8A8_UNORM),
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
        let t_pipe = t0.elapsed().as_secs_f64() * 1e3;
        (pipe, t_parse, t_spv, t_pipe)
    }

    /// Draw `tiles` scissored tiles of `tile` x `tile` pixels (each its own draw, as a slice does).
    fn tiles(&self, cmd: vk::CommandBuffer, pipe: vk::Pipeline, tiles: u32, tile: u32) {
        let gpu = self.gpu;
        unsafe {
            gpu.begin_pass(cmd, Some((&self.target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, self.target.extent);
            gpu.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            gpu.device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.set], &[]);
            gpu.device.cmd_set_viewport(cmd, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: IMG_W as f32, height: IMG_H as f32, min_depth: 0.0, max_depth: 1.0 }]);
            let per_row = IMG_W / tile;
            let rows = IMG_H / tile;
            for i in 0..tiles {
                let (tx, ty) = ((i % per_row) * tile, ((i / per_row) % rows) * tile);
                gpu.device.cmd_set_scissor(cmd, 0, &[vk::Rect2D { offset: vk::Offset2D { x: tx as i32, y: ty as i32 }, extent: vk::Extent2D { width: tile, height: tile } }]);
                gpu.device.cmd_draw(cmd, 3, 1, 0, 0);
            }
            gpu.end_pass(cmd);
        }
    }

    /// Largest power-of-two tile up to `max` whose single draw is estimated to take at most 20 ms, from a pilot
    /// on 16 x 16 tiles (which also triggers any first-use compilation).
    fn safe_tile(&self, pipe: vk::Pipeline, max: u32) -> u32 {
        let gpu = self.gpu;
        gpu.one_shot(|cmd| self.tiles(cmd, pipe, 1, 16));
        let pilot = gpu.time(1, 3, false, &|_| {}, &|cmd| self.tiles(cmd, pipe, 16, 16));
        let ns_px = crate::stats::summarize(&pilot.gpu_ns).median / (16.0 * 16.0 * 16.0);
        let mut tile = max;
        while tile > 16 && (tile * tile) as f64 * ns_px > 20e6 {
            tile /= 2;
        }
        tile
    }

    pub fn run(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("user/") {
            return;
        }
        let gpu = self.gpu;
        for mix in [Mix::Typical, Mix::Cheap, Mix::Transcendental, Mix::Vec4Transcendental] {
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            let mut detail = Vec::new();
            let mut at_bound = (0.0, Value::Null);
            for &n in &[1024u64, 2048, 4096] {
                let name = format!("user/{}/{n}_expressions", mix.label());
                // The size sweep is taken with the typical mix; the other mixes bracket it at the bound.
                if (mix != Mix::Typical && n != 4096) || !cfg.wants(&name) {
                    continue;
                }
                let prog = generate(mix, n, 0);
                let (pipe, t_parse, t_spv, t_pipe) = self.build(&prog);
                // Warm up (first use) on a small tile, then size the tile so one draw stays short: a draw is not
                // preemptible, and a long one would stall every other GPU client of this machine.
                let tile = self.safe_tile(pipe, TILE);
                let body = |cmd: vk::CommandBuffer, tiles: u32| self.tiles(cmd, pipe, tiles, tile);
                let sizes = gpu.auto_sizes(cfg, 10, &|_| {}, &body);
                let series = gpu.sweep(cfg, &sizes, (tile * tile) as f64, &|_| {}, &body);
                let fit = series.gpu_fit();
                let ns_px = fit.slope;
                xs.push(n as f64);
                ys.push(ns_px);
                let s = &prog.stats;
                println!(
                    "  {name:<46} {:8.3} ns per px = {:.5} ns per expression per px ({:.2} ms per 256x256 tile) | {} statements; binary {} math {} | naga {:.0} ms, SPIR-V {:.0} ms, pipeline {:.0} ms",
                    ns_px, ns_px / n as f64, ns_px * (TILE * TILE) as f64 / 1e6, prog.statements, s.binary, s.math, t_parse, t_spv, t_pipe
                );
                let row = json!({
                    "name": name, "group": "user", "mix": mix.label(), "mix_note": mix.note(), "expressions": prog.expressions, "load_threads": cfg.load_threads,
                    "ns_per_px": ns_px, "ns_per_expression_per_px": ns_px / n as f64, "ms_per_256x256_tile": ns_px * (TILE * TILE) as f64 / 1e6,
                    "statements": prog.statements, "measured_tile_px": tile,
                    "expression_kinds": { "binary": s.binary, "unary": s.unary, "math": s.math, "compose_or_splat_or_cast": s.compose_or_splat, "swizzle_or_access": s.swizzle_or_access,
                                          "literal_or_constant": s.literal_or_constant, "load": s.load, "other": s.other },
                    "cpu_ms": { "naga_parse_and_validate": t_parse, "naga_spirv": t_spv, "vk_create_modules_and_pipeline": t_pipe },
                    "series": series.to_json("px"),
                });
                if n == 4096 {
                    at_bound = (ns_px, row.clone());
                }
                detail.push(row.clone());
                out.push(row);
            }
            if xs.len() >= 2 {
                let fit = fit_line(&xs, &ys);
                println!("  user/{}/slope                         {:.5} ns per expression per px over 1,024..4,096 expressions (intercept {:.2} ns per px)", mix.label(), fit.slope, fit.intercept);
                out.push(json!({
                    "name": format!("user/{}/slope", mix.label()), "group": "user_slope", "mix": mix.label(), "load_threads": cfg.load_threads,
                    "ns_per_expression_per_px_marginal": fit.slope, "ns_per_px_intercept": fit.intercept, "fit": fit.to_json(),
                    "ns_per_px_at_4096": at_bound.0,
                }));
            }
        }

        // The volume form: the engine's march loop calls the user function once per step.
        let name = "user/typical/volume_16_steps_4096_expressions";
        if cfg.wants(name) {
            let prog = generate(Mix::Typical, 4096, 16);
            let (pipe, _, _, t_pipe) = self.build(&prog);
            let tile = self.safe_tile(pipe, 64);
            let body = |cmd: vk::CommandBuffer, tiles: u32| self.tiles(cmd, pipe, tiles, tile);
            let sizes = gpu.auto_sizes(cfg, 10, &|_| {}, &body);
            let series = gpu.sweep(cfg, &sizes, (tile * tile) as f64, &|_| {}, &body);
            let ns_px = series.gpu_fit().slope;
            println!("  {name:<46} {:8.3} ns per px = {:.5} ns per expression per px per step (pipeline {:.0} ms)", ns_px, ns_px / 4096.0 / 16.0, t_pipe);
            out.push(json!({
                "name": name, "group": "user", "mix": "typical", "expressions": 4096, "steps": 16, "load_threads": cfg.load_threads,
                "ns_per_px": ns_px, "ns_per_expression_per_px_per_step": ns_px / 4096.0 / 16.0,
                "cpu_ms": { "vk_create_modules_and_pipeline": t_pipe },
                "series": series.to_json("px"),
            }));
        }
    }
}
