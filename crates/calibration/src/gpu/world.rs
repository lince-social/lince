//! The 3D world layer (`04c` C9): one opaque pipeline with the reduced lit shader (up to four lights per
//! object out of a table of eight, one or four comparison taps per shadowed light), reversed-z depth, object
//! and material tables; and a depth-only pipeline for shadow maps.
//!
//! Measured: shaded pixels per second for each light and tap count (the governor's U9(lights, taps)), and
//! triangles per millisecond for an opaque mesh pass with depth.

use super::{Blend, Buffer, Gpu, H, Image, PipelineDesc, W, shader};
use crate::report::{Cfg, Series, SeriesPoint};
use crate::stats::{fit_plane, summarize};
use ash::vk;
use bytemuck::{Pod, Zeroable};
use serde_json::{Value, json};
use std::collections::HashMap;

const SRC: &str = r#"
struct LightGpu { v: vec3<f32>, packed: u32 }
struct WorldView {
    rel_to_clip: mat4x4<f32>,
    cam_cell: vec3<i32>,
    pad0: u32,
    cam_off: vec3<f32>,
    time: f32,
    shadow: array<mat4x4<f32>, 2>,
    lights: array<LightGpu, 8>,
    ambient: vec4<f32>,
}
struct ObjectGpu { model: array<f32, 12>, cx: i32, cy: i32, cz: i32, mat_flags: u32, lights: u32, pad: u32 }
struct MaterialGpu { base: vec4<f32>, emissive: vec3<f32>, roughness: f32, metallic: f32, tex: u32, flags: u32, pad: u32 }

@group(0) @binding(0) var<uniform> view: WorldView;
@group(0) @binding(1) var<storage, read> objects: array<ObjectGpu>;
@group(0) @binding(2) var<storage, read> materials: array<MaterialGpu>;
@group(0) @binding(3) var base_tex: texture_2d<f32>;
@group(0) @binding(4) var base_samp: sampler;
@group(0) @binding(5) var shadow_map: texture_depth_2d_array;
@group(0) @binding(6) var shadow_samp: sampler_comparison;

const TAPS: u32 = /*TAPS*/1u;
const PI: f32 = 3.14159265;
const SHADOW_TEXEL: f32 = 1.0 / 1024.0;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
}
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) rel: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // material, the four light indices, flags (light count in the low three bits)
    @location(3) @interpolate(flat) obj: vec3<u32>,
}

fn object_rel(slot: u32, pos: vec3<f32>) -> vec3<f32> {
    let o = objects[slot];
    let p = vec4<f32>(pos, 1.0);
    let local = vec3<f32>(
        dot(vec4<f32>(o.model[0], o.model[1], o.model[2], o.model[3]), p),
        dot(vec4<f32>(o.model[4], o.model[5], o.model[6], o.model[7]), p),
        dot(vec4<f32>(o.model[8], o.model[9], o.model[10], o.model[11]), p));
    return vec3<f32>(vec3<i32>(o.cx, o.cy, o.cz) - view.cam_cell) * 64.0 + (local - view.cam_off);
}

@vertex
fn vs_main(in: VsIn, @builtin(instance_index) slot: u32) -> VsOut {
    var out: VsOut;
    let o = objects[slot];
    let rel = object_rel(slot, in.pos);
    out.clip = view.rel_to_clip * vec4<f32>(rel, 1.0);
    out.rel = rel;
    out.normal = vec3<f32>(
        dot(vec3<f32>(o.model[0], o.model[1], o.model[2]), in.normal),
        dot(vec3<f32>(o.model[4], o.model[5], o.model[6]), in.normal),
        dot(vec3<f32>(o.model[8], o.model[9], o.model[10]), in.normal));
    out.uv = in.uv;
    out.obj = vec3<u32>(o.mat_flags & 0xFFFFu, o.lights, o.mat_flags >> 16u);
    return out;
}

@vertex
fn vs_shadow(in: VsIn, @builtin(instance_index) slot: u32) -> @builtin(position) vec4<f32> {
    return view.shadow[0] * vec4<f32>(object_rel(slot, in.pos), 1.0);
}

fn shadow_term(slot: u32, rel: vec3<f32>) -> f32 {
    let sc = view.shadow[slot] * vec4<f32>(rel, 1.0);
    let ndc = sc.xyz / sc.w;
    let uv = ndc.xy * 0.5 + vec2<f32>(0.5);
    let ref_z = ndc.z + 0.002;
    if (TAPS == 4u) {
        // Four hardware comparison taps (each a 2x2 bilinear comparison) on a rotated square.
        var s = textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(-0.75, -0.25) * SHADOW_TEXEL, slot, ref_z);
        s += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(0.25, -0.75) * SHADOW_TEXEL, slot, ref_z);
        s += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(0.75, 0.25) * SHADOW_TEXEL, slot, ref_z);
        s += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(-0.25, 0.75) * SHADOW_TEXEL, slot, ref_z);
        return s * 0.25;
    }
    return textureSampleCompareLevel(shadow_map, shadow_samp, uv, slot, ref_z);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let mat = materials[in.obj.x];
    let base = mat.base * textureSample(base_tex, base_samp, in.uv);
    let n = normalize(in.normal);
    let v = normalize(-in.rel);
    let rough = mat.roughness;
    let a2 = rough * rough * rough * rough;
    let f0 = mix(vec3<f32>(0.04), base.rgb, mat.metallic);
    let diffuse = base.rgb * ((1.0 - mat.metallic) / PI);
    let ndv = max(dot(n, v), 1e-4);
    let kk = (rough + 1.0) * (rough + 1.0) * 0.125;
    var colour = mat.emissive + base.rgb * view.ambient.rgb;
    let count = in.obj.z & 7u;
    for (var i = 0u; i < count; i++) {
        let light = view.lights[(in.obj.y >> (i * 8u)) & 0xFFu];
        let packed = light.packed;
        // Colour: 8 bits per channel and a 5-bit exponent.
        let lc = vec3<f32>(f32(packed & 0xFFu), f32((packed >> 8u) & 0xFFu), f32((packed >> 16u) & 0xFFu))
            * (exp2(f32((packed >> 24u) & 31u)) * (1.0 / 65280.0));
        var l = light.v;
        var atten = 1.0;
        if ((packed & 0x20000000u) != 0u) {
            let dv = light.v - in.rel;
            let d2 = dot(dv, dv);
            l = dv * inverseSqrt(d2);
            atten = 1.0 / (1.0 + d2);
        }
        let ndl = saturate(dot(n, l));
        var shadow = 1.0;
        let slot = packed >> 30u;
        if (slot != 0u && TAPS != 0u) {
            shadow = shadow_term(slot - 1u, in.rel);
        }
        // Lambert + GGX (Trowbridge-Reitz distribution, Schlick-GGX visibility, Schlick Fresnel).
        let h = normalize(l + v);
        let ndh = saturate(dot(n, h));
        let vdh = saturate(dot(v, h));
        let dn = ndh * ndh * (a2 - 1.0) + 1.0;
        let dterm = a2 / (PI * dn * dn);
        let vis = 0.25 / ((ndl * (1.0 - kk) + kk) * (ndv * (1.0 - kk) + kk));
        let fr = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdh, 5.0);
        colour += (diffuse + fr * (dterm * vis)) * lc * (ndl * atten * shadow);
    }
    return vec4<f32>(colour, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct ObjectGpu {
    model: [f32; 12],
    cell: [i32; 3],
    /// material in the low 16 bits, flags (light count in the low three bits) in the high 16 bits
    mat_flags: u32,
    lights: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct MaterialGpu {
    base: [f32; 4],
    emissive: [f32; 3],
    roughness: f32,
    metallic: f32,
    tex: u32,
    flags: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightGpu {
    v: [f32; 3],
    packed: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WorldView {
    rel_to_clip: [[f32; 4]; 4],
    cam_cell: [i32; 3],
    pad0: u32,
    cam_off: [f32; 3],
    time: f32,
    shadow: [[[f32; 4]; 4]; 2],
    lights: [LightGpu; 8],
    ambient: [f32; 4],
}

const _: () = {
    assert!(std::mem::size_of::<ObjectGpu>() == 72);
    assert!(std::mem::size_of::<MaterialGpu>() == 48);
    assert!(std::mem::size_of::<LightGpu>() == 16);
    assert!(std::mem::size_of::<WorldView>() == 368);
};

struct Variant {
    name: &'static str,
    lights: [u8; 4],
    count: u32,
    taps_per_shadowed: u32,
    /// Comparison taps actually executed per fragment.
    taps_total: u32,
    note: &'static str,
}

const WALLS: u32 = 48;
const SPHERES_PER_LAYER: u32 = 15;
const SPHERE_LAYERS: u32 = 3;
/// Shadow passes per timed command buffer (so one is a few milliseconds of GPU work).
const SHADOW_REPEATS: u32 = 6;
const SEG: u32 = 160;
const RINGS: u32 = 64;

// Light table: 0 directional shadowed (slot 1) · 1 point shadowed (slot 2) · 2, 3, 5 point · 4 directional.
const VARIANTS: &[Variant] = &[
    Variant { name: "4_lights_1_tap", lights: [0, 2, 3, 5], count: 4, taps_per_shadowed: 1, taps_total: 1, note: "four lights, one of them shadowed with one comparison tap (U9, first figure)" },
    Variant { name: "4_lights_4_taps", lights: [0, 2, 3, 5], count: 4, taps_per_shadowed: 4, taps_total: 4, note: "four lights, one of them shadowed with four comparison taps (U9, second figure)" },
    Variant { name: "4_lights_2_shadowed_1_tap_each", lights: [0, 1, 2, 3], count: 4, taps_per_shadowed: 1, taps_total: 2, note: "four lights, two shadowed, one tap each (the H2 scene at tiers 1-3)" },
    Variant { name: "4_lights_2_shadowed_4_taps_each", lights: [0, 1, 2, 3], count: 4, taps_per_shadowed: 4, taps_total: 8, note: "four lights, two shadowed, four taps each (the H2 scene at tier 0)" },
    Variant { name: "4_lights_no_shadow", lights: [4, 2, 3, 5], count: 4, taps_per_shadowed: 1, taps_total: 0, note: "four lights, none shadowed" },
    Variant { name: "3_lights_1_tap", lights: [0, 2, 3, 0], count: 3, taps_per_shadowed: 1, taps_total: 1, note: "three lights, one tap (tier 2)" },
    Variant { name: "2_lights_1_tap", lights: [0, 2, 0, 0], count: 2, taps_per_shadowed: 1, taps_total: 1, note: "two lights, one tap (tier 3)" },
    Variant { name: "2_lights_no_shadow", lights: [4, 2, 0, 0], count: 2, taps_per_shadowed: 1, taps_total: 0, note: "two lights, no shadow (tier 4)" },
    Variant { name: "1_light_no_shadow", lights: [4, 0, 0, 0], count: 1, taps_per_shadowed: 1, taps_total: 0, note: "one directional light" },
    Variant { name: "0_lights", lights: [0, 0, 0, 0], count: 0, taps_per_shadowed: 1, taps_total: 0, note: "base colour texture, ambient and emissive only" },
];

pub struct World<'g> {
    gpu: &'g Gpu,
    layout: vk::PipelineLayout,
    set: vk::DescriptorSet,
    vs: vk::ShaderModule,
    fs: HashMap<u32, vk::ShaderModule>,
    pipelines: HashMap<(vk::Format, u32, bool), vk::Pipeline>,
    shadow_pipe: vk::Pipeline,
    depth: Image,
    shadow: Image,
    shadow_layers: [vk::ImageView; 2],
    targets: HashMap<vk::Format, Image>,
    vbuf: Buffer,
    ibuf: Buffer,
    indirect: Buffer,
    sphere_tris: u32,
    sphere_verts: u32,
    /// (first indirect command, triangles per sphere) of the 15 first-layer spheres at each tessellation level.
    lod_cmds: Vec<(u32, u32)>,
    _keep: Vec<Buffer>,
}

fn mat_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    // Column-major: result = a * b.
    let mut r = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for row in 0..4 {
            r[c][row] = (0..4).map(|k| a[k][row] * b[c][k]).sum();
        }
    }
    r
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Orthographic shadow projection looking against `to_light`, covering a box around `centre`, reversed z.
fn shadow_matrix(to_light: [f32; 3], centre: [f32; 3], half: f32, depth: f32) -> [[f32; 4]; 4] {
    let z = normalize(to_light);
    let x = normalize(cross([0.0, 1.0, 0.0], z));
    let y = cross(z, x);
    let t = [-dot(x, centre), -dot(y, centre), -dot(z, centre)];
    // Light view (rows x, y, z), then scale: xy to [-1, 1], z from [-depth, depth] to [0, 1] with nearer-to-light = 1.
    let view = [[x[0], y[0], z[0], 0.0], [x[1], y[1], z[1], 0.0], [x[2], y[2], z[2], 0.0], [t[0], t[1], t[2], 1.0]];
    let proj = [[1.0 / half, 0.0, 0.0, 0.0], [0.0, 1.0 / half, 0.0, 0.0], [0.0, 0.0, 0.5 / depth, 0.0], [0.0, 0.0, 0.5, 1.0]];
    mat_mul(proj, view)
}

fn pack_light(rgb: [f32; 3], exponent: u32, point: bool, shadow_slot: u32) -> u32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    c(rgb[0]) | (c(rgb[1]) << 8) | (c(rgb[2]) << 16) | ((exponent & 31) << 24) | ((point as u32) << 29) | (shadow_slot << 30)
}

impl<'g> World<'g> {
    pub fn new(gpu: &'g Gpu) -> Self {
        let d = &gpu.device;
        let fov_f = 1.0 / (30.0f32).to_radians().tan();
        let aspect = W as f32 / H as f32;
        let near = 0.1f32;
        // Reversed z with an infinite far plane; y flipped so the world's up is the screen's up.
        let rel_to_clip = [[fov_f / aspect, 0.0, 0.0, 0.0], [0.0, -fov_f, 0.0, 0.0], [0.0, 0.0, 0.0, -1.0], [0.0, 0.0, near, 0.0]];

        // ── meshes: a UV sphere of 20,480 triangles and a 16 x 16 wall ─────────────────────────────────
        let mut verts: Vec<Vertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        for j in 0..=RINGS {
            let theta = std::f32::consts::PI * j as f32 / RINGS as f32;
            for i in 0..=SEG {
                let phi = std::f32::consts::TAU * i as f32 / SEG as f32;
                let p = [theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()];
                verts.push(Vertex { pos: p, normal: p, uv: [i as f32 / SEG as f32 * 4.0, j as f32 / RINGS as f32 * 2.0] });
            }
        }
        for j in 0..RINGS {
            for i in 0..SEG {
                let a = j * (SEG + 1) + i;
                let (b, c, e) = (a + 1, a + SEG + 1, a + SEG + 2);
                indices.extend_from_slice(&[a, b, c, b, e, c]);
            }
        }
        let sphere_verts = verts.len() as u32;
        let sphere_indices = indices.len() as u32;
        let wall_vertex_base = verts.len() as u32;
        let grid = 16u32;
        for j in 0..=grid {
            for i in 0..=grid {
                let (u, v) = (i as f32 / grid as f32, j as f32 / grid as f32);
                verts.push(Vertex { pos: [u * 2.0 - 1.0, v * 2.0 - 1.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [u * 6.0, v * 3.5] });
            }
        }
        let wall_first_index = indices.len() as u32;
        for j in 0..grid {
            for i in 0..grid {
                let a = j * (grid + 1) + i;
                let (b, c, e) = (a + 1, a + grid + 1, a + grid + 2);
                indices.extend_from_slice(&[a, b, c, b, e, c]);
            }
        }
        let wall_indices = indices.len() as u32 - wall_first_index;
        // The same sphere at lower tessellation (5,120 and 1,280 triangles), for the visible-triangle sweep.
        let mut lod_meshes: Vec<(u32, u32, i32)> = vec![(0, sphere_indices, 0)];
        for (seg, rings) in [(SEG / 2, RINGS / 2), (SEG / 4, RINGS / 4)] {
            let vertex_base = verts.len() as u32;
            for j in 0..=rings {
                let theta = std::f32::consts::PI * j as f32 / rings as f32;
                for i in 0..=seg {
                    let phi = std::f32::consts::TAU * i as f32 / seg as f32;
                    let p = [theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()];
                    verts.push(Vertex { pos: p, normal: p, uv: [i as f32 / seg as f32 * 4.0, j as f32 / rings as f32 * 2.0] });
                }
            }
            let first_index = indices.len() as u32;
            for j in 0..rings {
                for i in 0..seg {
                    let a = j * (seg + 1) + i;
                    let (b, c, e) = (a + 1, a + seg + 1, a + seg + 2);
                    indices.extend_from_slice(&[a, b, c, b, e, c]);
                }
            }
            lod_meshes.push((first_index, indices.len() as u32 - first_index, vertex_base as i32));
        }
        let vbuf = gpu.buffer_with(&verts, vk::BufferUsageFlags::VERTEX_BUFFER);
        let ibuf = gpu.buffer_with(&indices, vk::BufferUsageFlags::INDEX_BUFFER);

        // ── objects ────────────────────────────────────────────────────────────────────────────────────
        let cell = [3, 1, -2];
        let mut objects: Vec<ObjectGpu> = Vec::new();
        let mut commands: Vec<vk::DrawIndexedIndirectCommand> = Vec::new();
        // Walls: one group of WALLS per variant, each wall a little nearer than the one before, so every
        // fragment of every layer passes the depth test and is shaded.
        let tilt = 15.0f32.to_radians();
        for v in VARIANTS {
            for i in 0..WALLS {
                let dist = 12.0 - i as f32 * 0.05;
                let half_h = dist * (30.0f32).to_radians().tan() * 2.2;
                let half_w = half_h * aspect;
                let (s, c) = tilt.sin_cos();
                let model = [c * half_w, 0.0, s, 0.0, 0.0, half_h, 0.0, 0.0, -s * half_w, 0.0, c, -dist];
                let lights = u32::from_le_bytes(v.lights);
                objects.push(ObjectGpu { model, cell, mat_flags: (v.count << 16), lights, pad: 0 });
                commands.push(vk::DrawIndexedIndirectCommand {
                    index_count: wall_indices,
                    instance_count: 1,
                    first_index: wall_first_index,
                    vertex_offset: wall_vertex_base as i32,
                    first_instance: objects.len() as u32 - 1,
                });
            }
        }
        // Spheres: 5 x 3 per layer; later layers are scaled copies exactly behind the first.
        let sphere_cmd_base = commands.len() as u32;
        let variant0 = &VARIANTS[0];
        for layer in 0..SPHERE_LAYERS {
            let k = 1.0 + layer as f32 * 0.6;
            for j in 0..3 {
                for i in 0..5 {
                    let r = 2.05 * k;
                    let pos = [(i as f32 - 2.0) * 4.1 * k, (j as f32 - 1.0) * 4.1 * k, -10.0 * k];
                    let model = [r, 0.0, 0.0, pos[0], 0.0, r, 0.0, pos[1], 0.0, 0.0, r, pos[2]];
                    objects.push(ObjectGpu { model, cell, mat_flags: 1 | (variant0.count << 16), lights: u32::from_le_bytes(variant0.lights), pad: 0 });
                    commands.push(vk::DrawIndexedIndirectCommand { index_count: sphere_indices, instance_count: 1, first_index: 0, vertex_offset: 0, first_instance: objects.len() as u32 - 1 });
                }
            }
        }
        // The 15 first-layer spheres again, once per tessellation level (same objects, other index ranges).
        let first_sphere_object = objects.len() as u32 - SPHERES_PER_LAYER * SPHERE_LAYERS;
        let mut lod_cmds: Vec<(u32, u32)> = Vec::new();
        for &(first_index, index_count, vertex_offset) in &lod_meshes {
            lod_cmds.push((commands.len() as u32, index_count / 3));
            for i in 0..SPHERES_PER_LAYER {
                commands.push(vk::DrawIndexedIndirectCommand { index_count, instance_count: 1, first_index, vertex_offset, first_instance: first_sphere_object + i });
            }
        }
        let objects_buf = gpu.buffer_with(&objects, vk::BufferUsageFlags::STORAGE_BUFFER);
        let materials = [
            MaterialGpu { base: [0.9, 0.85, 0.8, 1.0], emissive: [0.01, 0.01, 0.015], roughness: 0.55, metallic: 0.1, ..Default::default() },
            MaterialGpu { base: [0.6, 0.7, 0.9, 1.0], emissive: [0.0, 0.0, 0.0], roughness: 0.35, metallic: 0.6, ..Default::default() },
        ];
        let materials_buf = gpu.buffer_with(&materials, vk::BufferUsageFlags::STORAGE_BUFFER);
        let cmd_bytes: &[u8] = unsafe { std::slice::from_raw_parts(commands.as_ptr() as *const u8, commands.len() * 20) };
        let indirect = gpu.buffer_with(cmd_bytes, vk::BufferUsageFlags::INDIRECT_BUFFER);

        // ── view, lights, shadow matrices ──────────────────────────────────────────────────────────────
        let to_light0 = normalize([0.4, 0.8, 0.45]);
        let to_light1 = normalize([-0.5, 0.7, 0.5]);
        let lights = [
            LightGpu { v: to_light0, packed: pack_light([1.0, 0.95, 0.9], 9, false, 1) },
            LightGpu { v: [-3.0, 2.0, -6.0], packed: pack_light([0.9, 0.6, 0.4], 13, true, 2) },
            LightGpu { v: [4.0, 1.0, -7.0], packed: pack_light([0.4, 0.6, 1.0], 13, true, 0) },
            LightGpu { v: [0.0, -2.0, -5.0], packed: pack_light([0.5, 1.0, 0.6], 12, true, 0) },
            LightGpu { v: normalize([-0.3, 0.9, 0.2]), packed: pack_light([1.0, 1.0, 1.0], 9, false, 0) },
            LightGpu { v: [2.0, 3.0, -8.0], packed: pack_light([1.0, 0.8, 0.5], 13, true, 0) },
            LightGpu { v: [0.0, 1.0, 0.0], packed: 0 },
            LightGpu { v: [0.0, 1.0, 0.0], packed: 0 },
        ];
        let view = WorldView {
            rel_to_clip,
            cam_cell: cell,
            pad0: 0,
            cam_off: [0.0; 3],
            time: 0.0,
            shadow: [shadow_matrix(to_light0, [0.0, 0.0, -11.0], 18.0, 40.0), shadow_matrix(to_light1, [0.0, 0.0, -11.0], 18.0, 40.0)],
            lights,
            ambient: [0.03, 0.035, 0.045, 0.0],
        };
        let view_buf = gpu.buffer_with(std::slice::from_ref(&view), vk::BufferUsageFlags::UNIFORM_BUFFER);

        // ── textures ───────────────────────────────────────────────────────────────────────────────────
        let tex_size = 512u32;
        let mips = 10u32;
        let base_tex = gpu.image(tex_size, tex_size, vk::Format::R8G8B8A8_SRGB, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST, mips, 1);
        for m in 0..mips {
            let s = (tex_size >> m).max(1);
            gpu.upload(&base_tex, 0, m, s, s, &albedo_pixels(s), m == 0, m == mips - 1);
        }
        let base_samp = gpu.sampler(vk::Filter::LINEAR, vk::SamplerMipmapMode::LINEAR, vk::SamplerAddressMode::REPEAT, None, 1.0);
        let shadow = gpu.image(1024, 1024, vk::Format::D32_SFLOAT, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED, 1, 2);
        let shadow_layers = [gpu.layer_view(&shadow, 0), gpu.layer_view(&shadow, 1)];
        let shadow_samp = gpu.sampler(vk::Filter::LINEAR, vk::SamplerMipmapMode::NEAREST, vk::SamplerAddressMode::CLAMP_TO_EDGE, Some(vk::CompareOp::GREATER_OR_EQUAL), 1.0);
        let depth = gpu.image(W, H, vk::Format::D32_SFLOAT, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT, 1, 1);

        // ── shaders, layout, descriptor set ────────────────────────────────────────────────────────────
        let compile = |taps: u32| shader::parse("world", &SRC.replace("/*TAPS*/1u", &format!("{taps}u")));
        let c1 = compile(1);
        let c4 = compile(4);
        let vs = gpu.shader_module(&shader::spirv("world", &c1, naga::ShaderStage::Vertex, "vs_main"));
        let vs_shadow = gpu.shader_module(&shader::spirv("world", &c1, naga::ShaderStage::Vertex, "vs_shadow"));
        let mut fs = HashMap::new();
        fs.insert(1u32, gpu.shader_module(&shader::spirv("world", &c1, naga::ShaderStage::Fragment, "fs_main")));
        fs.insert(4u32, gpu.shader_module(&shader::spirv("world", &c4, naga::ShaderStage::Fragment, "fs_main")));

        let (layout, set);
        unsafe {
            let fv = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
            let b = |i: u32, t: vk::DescriptorType| vk::DescriptorSetLayoutBinding::default().binding(i).descriptor_type(t).descriptor_count(1).stage_flags(fv);
            let bindings = [
                b(0, vk::DescriptorType::UNIFORM_BUFFER),
                b(1, vk::DescriptorType::STORAGE_BUFFER),
                b(2, vk::DescriptorType::STORAGE_BUFFER),
                b(3, vk::DescriptorType::SAMPLED_IMAGE),
                b(4, vk::DescriptorType::SAMPLER),
                b(5, vk::DescriptorType::SAMPLED_IMAGE),
                b(6, vk::DescriptorType::SAMPLER),
            ];
            let dsl = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None).expect("world dsl");
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 1 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 2 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 2 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 2 },
            ];
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None).expect("world pool");
            let layouts = [dsl];
            set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts)).expect("world set")[0];
            layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None).expect("world layout");
            let vi = [vk::DescriptorBufferInfo { buffer: view_buf.buf, offset: 0, range: 368 }];
            let oi = [vk::DescriptorBufferInfo { buffer: objects_buf.buf, offset: 0, range: vk::WHOLE_SIZE }];
            let mi = [vk::DescriptorBufferInfo { buffer: materials_buf.buf, offset: 0, range: vk::WHOLE_SIZE }];
            let ti = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: base_tex.view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
            let si = [vk::DescriptorImageInfo { sampler: base_samp, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            let shi = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: shadow.view, image_layout: vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL }];
            let ssi = [vk::DescriptorImageInfo { sampler: shadow_samp, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            d.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&vi),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&oi),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&mi),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(3).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&ti),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(4).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&si),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(5).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&shi),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(6).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&ssi),
                ],
                &[],
            );
        }
        let vbind = [vk::VertexInputBindingDescription { binding: 0, stride: 32, input_rate: vk::VertexInputRate::VERTEX }];
        let vattr = [
            vk::VertexInputAttributeDescription { location: 0, binding: 0, format: vk::Format::R32G32B32_SFLOAT, offset: 0 },
            vk::VertexInputAttributeDescription { location: 1, binding: 0, format: vk::Format::R32G32B32_SFLOAT, offset: 12 },
            vk::VertexInputAttributeDescription { location: 2, binding: 0, format: vk::Format::R32G32_SFLOAT, offset: 24 },
        ];
        let shadow_pipe = gpu.pipeline(&PipelineDesc {
            label: "world-shadow",
            vs: vs_shadow,
            vs_entry: c"vs_shadow",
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
            depth_compare: vk::CompareOp::GREATER,
            vertex_bindings: &vbind,
            vertex_attributes: &vattr,
        });
        let mut pipelines = HashMap::new();
        let mut targets = HashMap::new();
        for format in [vk::Format::B8G8R8A8_UNORM, vk::Format::R16G16B16A16_SFLOAT] {
            let t = gpu.image(W, H, format, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC, 1, 1);
            targets.insert(format, t);
            for taps in [1u32, 4] {
                for cull in [false, true] {
                    let p = gpu.pipeline(&PipelineDesc {
                        label: "world",
                        vs,
                        vs_entry: c"vs_main",
                        fs: Some(fs[&taps]),
                        fs_entry: c"fs_main",
                        layout,
                        colour_format: Some(format),
                        depth_format: Some(vk::Format::D32_SFLOAT),
                        blend: Blend::Opaque,
                        topology: vk::PrimitiveTopology::TRIANGLE_LIST,
                        cull: if cull { vk::CullModeFlags::BACK } else { vk::CullModeFlags::NONE },
                        depth_test: true,
                        depth_write: true,
                        depth_compare: vk::CompareOp::GREATER,
                        vertex_bindings: &vbind,
                        vertex_attributes: &vattr,
                    });
                    pipelines.insert((format, taps, cull), p);
                }
            }
        }

        let world = Self {
            gpu,
            layout,
            set,
            vs,
            fs,
            pipelines,
            shadow_pipe,
            depth,
            shadow,
            shadow_layers,
            targets,
            vbuf,
            ibuf,
            indirect,
            sphere_tris: sphere_indices / 3,
            sphere_verts,
            lod_cmds,
            _keep: vec![objects_buf, materials_buf, view_buf],
        };
        // Layouts, then both shadow maps drawn once from the first sphere layer so the lit shader samples real depth.
        gpu.one_shot(|cmd| {
            for t in world.targets.values() {
                gpu.barrier(cmd, t, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
            gpu.barrier(cmd, &world.depth, vk::ImageLayout::UNDEFINED, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL);
            gpu.barrier(cmd, &world.shadow, vk::ImageLayout::UNDEFINED, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL);
            for layer in 0..2 {
                world.shadow_pass(cmd, layer, sphere_cmd_base, SPHERES_PER_LAYER);
            }
            gpu.barrier(cmd, &world.shadow, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL);
        });
        world
    }

    fn bind_geometry(&self, cmd: vk::CommandBuffer, pipe: vk::Pipeline) {
        let d = &self.gpu.device;
        unsafe {
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.set], &[]);
            d.cmd_bind_vertex_buffers(cmd, 0, &[self.vbuf.buf], &[0]);
            d.cmd_bind_index_buffer(cmd, self.ibuf.buf, 0, vk::IndexType::UINT32);
        }
    }

    fn shadow_pass(&self, cmd: vk::CommandBuffer, layer: usize, first_cmd: u32, count: u32) {
        let gpu = self.gpu;
        let extent = vk::Extent2D { width: 1024, height: 1024 };
        gpu.begin_pass(cmd, None, Some((self.shadow_layers[layer], vk::AttachmentLoadOp::CLEAR, 0.0)), extent);
        self.bind_geometry(cmd, self.shadow_pipe);
        gpu.set_viewport_scissor(cmd, 1024, 1024, None);
        unsafe { gpu.device.cmd_draw_indexed_indirect(cmd, self.indirect.buf, first_cmd as u64 * 20, count, 20) };
        gpu.end_pass(cmd);
    }

    /// One opaque pass: clear depth, draw `count` commands starting at `first_cmd`.
    fn opaque_pass(&self, cmd: vk::CommandBuffer, format: vk::Format, taps: u32, cull: bool, first_cmd: u32, count: u32, scissored: bool, query: Option<(&dyn Fn(vk::CommandBuffer), &dyn Fn(vk::CommandBuffer))>) {
        let gpu = self.gpu;
        let target = &self.targets[&format];
        gpu.begin_pass(cmd, Some((target, vk::AttachmentLoadOp::CLEAR, [0.0, 0.0, 0.0, 1.0])), Some((self.depth.view, vk::AttachmentLoadOp::CLEAR, 0.0)), target.extent);
        self.bind_geometry(cmd, self.pipelines[&(format, taps, cull)]);
        let sc = if scissored { Some(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: 0, height: 0 } }) } else { None };
        gpu.set_viewport_scissor(cmd, W, H, sc);
        if let Some((begin, _)) = query {
            begin(cmd);
        }
        unsafe { gpu.device.cmd_draw_indexed_indirect(cmd, self.indirect.buf, first_cmd as u64 * 20, count, 20) };
        if let Some((_, end)) = query {
            end(cmd);
        }
        gpu.end_pass(cmd);
    }

    /// Two world frames back to back and at 60 Hz: one full-screen lit layer, and the lit pass over 15 spheres.
    pub fn pacing(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        let gpu = self.gpu;
        let format = vk::Format::B8G8R8A8_UNORM;
        let sphere_cmd = VARIANTS.len() as u32 * WALLS;
        let cases: [(&str, String, bool, u32, u32); 2] = [
            ("pacing/world_lit_layer_4_lights_1_tap", "one full-screen lit layer (4 lights, 1 comparison tap), 1080p, with depth".to_string(), false, 0, 1),
            (
                "pacing/world_pass_15_spheres",
                format!("lit pass (4 lights, 1 tap) over 15 spheres of {} triangles each, 1080p, with depth", self.sphere_tris),
                true,
                sphere_cmd,
                SPHERES_PER_LAYER,
            ),
        ];
        for (name, content, cull, first, count) in cases {
            if !cfg.wants(name) {
                continue;
            }
            let frame = |cmd: vk::CommandBuffer| self.opaque_pass(cmd, format, 1, cull, first, count, false, None);
            let mut row = gpu.pace(cfg, name, &content, false, &|_| {}, &frame);
            row["kind"] = json!("world");
            out.push(row);
        }
    }

    pub fn run(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("world/") {
            return;
        }
        let gpu = self.gpu;
        let _ = (self.vs, &self.fs);

        // ── shaded pixels per second for each light and tap count ──────────────────────────────────────
        let (mut xl, mut xt, mut ys) = (Vec::new(), Vec::new(), Vec::new());
        for (vi, v) in VARIANTS.iter().enumerate() {
            for format in [vk::Format::B8G8R8A8_UNORM, vk::Format::R16G16B16A16_SFLOAT] {
                // The half-float target only for the two reference variants: the fragment work is the same.
                if format == vk::Format::R16G16B16A16_SFLOAT && vi > 1 {
                    continue;
                }
                let fl = super::ui::format_label(format);
                let name = format!("world/fill/{}/{fl}", v.name);
                if !cfg.wants(&name) {
                    continue;
                }
                let first = vi as u32 * WALLS;
                let px = gpu.count_samples(&|cmd, begin, end| self.opaque_pass(cmd, format, v.taps_per_shadowed, false, first, 1, false, Some((begin, end)))) as f64;
                if vi == 0 && format == vk::Format::B8G8R8A8_UNORM {
                    self.dump(cfg, "world_wall_4_lights_1_tap", format, v.taps_per_shadowed, false, first, 1);
                }
                let body = |cmd: vk::CommandBuffer, layers: u32| self.opaque_pass(cmd, format, v.taps_per_shadowed, false, first, layers, false, None);
                let sizes = gpu.auto_sizes(cfg, WALLS / 3, &|_| {}, &body);
                let series = gpu.sweep(cfg, &sizes, px, &|_| {}, &body);
                let fit = series.gpu_fit();
                println!(
                    "  {name:<58} {:6.3} Gpx/s  ({:.3} ms per 1080p layer, {:.2} ns per px; px per layer {px:.0}; wall/gpu {:.3})",
                    1.0 / fit.slope, fit.slope * 2_073_600.0 / 1e6, fit.slope, series.wall_fit().slope / fit.slope
                );
                if format == vk::Format::B8G8R8A8_UNORM {
                    xl.push(v.count as f64);
                    xt.push(v.taps_total as f64);
                    ys.push(fit.slope);
                }
                out.push(json!({
                    "name": name, "group": "world_fill", "variant": v.name, "format": fl, "note": v.note, "load_threads": cfg.load_threads,
                    "lights": v.count, "comparison_taps_per_fragment": v.taps_total,
                    "gpx_per_s": 1.0 / fit.slope, "ns_per_px": fit.slope, "ms_per_1080p_layer": fit.slope * 2_073_600.0 / 1e6,
                    "shaded_px_per_layer": px, "series": series.to_json("px"),
                }));
            }
        }
        if ys.len() >= 4 {
            if let Some((per_light, per_tap, base)) = fit_plane(&xl, &xt, &ys) {
                let worst = xl.iter().zip(&xt).zip(&ys).map(|((l, t), y)| ((per_light * l + per_tap * t + base - y) / y).abs()).fold(0.0, f64::max);
                println!("  world/fill/model                                           ns per px = {base:.3} + {per_light:.3} per light + {per_tap:.3} per comparison tap (worst residual {:.1} %)", worst * 100.0);
                out.push(json!({
                    "name": "world/fill/model", "group": "world_fill_model", "load_threads": cfg.load_threads,
                    "note": "least squares over the variants on the 8-bit target: ns per shaded pixel = base + lights * a + comparison taps * b",
                    "ns_per_px_base": base, "ns_per_px_per_light": per_light, "ns_per_px_per_comparison_tap": per_tap, "worst_relative_residual": worst,
                }));
            }
        }

        // ── triangles ──────────────────────────────────────────────────────────────────────────────────
        if cfg.wants_group("world/triangles") {
            let format = vk::Format::B8G8R8A8_UNORM;
            let sphere_cmd = VARIANTS.len() as u32 * WALLS;
            let tris = self.sphere_tris as f64;
            let visible_px = gpu.count_samples(&|cmd, begin, end| self.opaque_pass(cmd, format, 1, true, sphere_cmd, SPHERES_PER_LAYER, false, Some((begin, end)))) as f64;
            let all_px = gpu.count_samples(&|cmd, begin, end| self.opaque_pass(cmd, format, 1, true, sphere_cmd, SPHERES_PER_LAYER * SPHERE_LAYERS, false, Some((begin, end)))) as f64;
            assert!(visible_px > 100_000.0, "the sphere scene drew {visible_px} pixels: wrong winding or projection");
            self.dump(cfg, "world_spheres", format, 1, true, sphere_cmd, SPHERES_PER_LAYER);

            // (a) vertex side only: every fragment scissored away; sweep over the number of spheres.
            let counts = [SPHERES_PER_LAYER, SPHERES_PER_LAYER * 2, SPHERES_PER_LAYER * 3];
            let run = |scissored: bool, cull: bool, reps_of_pass: u32| -> Series {
                let mut points = Vec::new();
                for &n in &counts {
                    let body = |cmd: vk::CommandBuffer| {
                        for _ in 0..reps_of_pass {
                            self.opaque_pass(cmd, format, 1, cull, sphere_cmd, n, scissored, None);
                        }
                    };
                    let samples = gpu.time(cfg.warmup, cfg.reps, true, &|_| {}, &body);
                    points.push(SeriesPoint { n: n as f64, units: n as f64 * tris * reps_of_pass as f64, samples });
                }
                Series { points }
            };
            let s_vertex = run(true, true, 12);
            let f = s_vertex.gpu_fit();
            println!("  world/triangles/vertex_only                                {:8.0} triangles/ms ({:.2} ns per triangle; {} triangles and {} vertices per sphere)", 1e6 / f.slope, f.slope, self.sphere_tris, self.sphere_verts);
            out.push(json!({
                "name": "world/triangles/vertex_only", "group": "world_triangles", "load_threads": cfg.load_threads,
                "note": "indexed spheres of 20,480 triangles through the opaque pipeline with back-face culling; every fragment scissored away",
                "triangles_per_ms": 1e6 / f.slope, "ns_per_triangle": f.slope, "triangles_per_sphere": self.sphere_tris, "vertices_per_sphere": self.sphere_verts,
                "series": s_vertex.to_json("triangles"),
            }));

            // (b) the full opaque pass: the first 15 spheres are visible, the further layers lie exactly behind
            //     them (drawn after them, so early depth rejects their fragments).
            let s_full = run(false, true, 1);
            let f = s_full.gpu_fit();
            let first = s_full.median_gpu_ns(0);
            println!(
                "  world/triangles/opaque_pass                                first layer {:.3} ms for {:.0} triangles and {:.2} Mpx shaded; each hidden triangle adds {:.2} ns ({:.0} per ms); px with all layers {:.2} M",
                first / 1e6, counts[0] as f64 * tris, visible_px / 1e6, f.slope, 1e6 / f.slope, all_px / 1e6
            );
            out.push(json!({
                "name": "world/triangles/opaque_pass", "group": "world_triangles", "load_threads": cfg.load_threads,
                "note": "lit pass (4 lights, 1 tap) with depth; 15 visible spheres, then 15 and 30 more exactly behind them",
                "first_layer_ns": first, "first_layer_triangles": counts[0] as f64 * tris, "first_layer_shaded_px": visible_px, "shaded_px_all_layers": all_px,
                "ns_per_hidden_triangle": f.slope, "hidden_triangles_per_ms": 1e6 / f.slope,
                "series": s_full.to_json("triangles"),
            }));

            // (b2) Visible triangles: the same 15 spheres, the same pixels, at three tessellation levels. The slope
            //      over the triangle count is the cost of one more triangle in a lit pass (vertex work, set-up,
            //      and the loss of fragment efficiency as triangles shrink); the intercept is the shading.
            let mut points = Vec::new();
            let mut detail = Vec::new();
            for &(first_cmd, tris_per_sphere) in &self.lod_cmds {
                let px = gpu.count_samples(&|cmd, begin, end| self.opaque_pass(cmd, format, 1, true, first_cmd, SPHERES_PER_LAYER, false, Some((begin, end)))) as f64;
                let body = |cmd: vk::CommandBuffer| {
                    for _ in 0..2 {
                        self.opaque_pass(cmd, format, 1, true, first_cmd, SPHERES_PER_LAYER, false, None);
                    }
                };
                let samples = gpu.time(cfg.warmup, cfg.reps, true, &|_| {}, &body);
                let total_tris = (tris_per_sphere * SPHERES_PER_LAYER) as f64;
                let med = summarize(&samples.gpu_ns).median / 2.0;
                detail.push(json!({ "triangles": total_tris, "shaded_px": px, "px_per_front_facing_triangle": px / (total_tris * 0.5), "ns_per_pass": med }));
                points.push(SeriesPoint { n: total_tris, units: total_tris * 2.0, samples });
            }
            let s_lod = Series { points };
            let f = s_lod.gpu_fit();
            // The fit is over two passes per submission: the intercept is two passes of shading and fixed cost.
            println!(
                "  world/triangles/visible_tessellation_sweep                 {:8.0} triangles/ms ({:.2} ns per triangle of a visible object); shading and fixed cost {:.3} ms per pass; worst residual {:.1} %",
                1e6 / f.slope, f.slope, f.intercept / 2.0 / 1e6, f.max_rel_residual * 100.0
            );
            out.push(json!({
                "name": "world/triangles/visible_tessellation_sweep", "group": "world_triangles", "load_threads": cfg.load_threads,
                "note": "the same 15 lit spheres covering the same pixels at 20,480, 5,120 and 1,280 triangles each (back faces culled): the slope is the cost of one more triangle of a visible object",
                "triangles_per_ms": 1e6 / f.slope, "ns_per_triangle": f.slope, "ns_shading_and_fixed_per_pass": f.intercept / 2.0, "fit": f.to_json(),
                "levels": detail, "series": s_lod.to_json("triangles"),
            }));

            // (c) depth-only pass into one 1024 x 1024 shadow map.
            let mut points = Vec::new();
            for &n in &counts {
                let body = |cmd: vk::CommandBuffer| {
                    gpu.barrier(cmd, &self.shadow, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL);
                    for _ in 0..SHADOW_REPEATS {
                        self.shadow_pass(cmd, 0, sphere_cmd, n);
                    }
                    gpu.barrier(cmd, &self.shadow, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL);
                };
                let samples = gpu.time(cfg.warmup, cfg.reps, true, &|_| {}, &body);
                points.push(SeriesPoint { n: n as f64, units: n as f64 * tris * SHADOW_REPEATS as f64, samples });
            }
            let s_shadow = Series { points };
            let f = s_shadow.gpu_fit();
            let one = summarize(&s_shadow.points[0].samples.gpu_ns).median / SHADOW_REPEATS as f64;
            println!("  world/triangles/depth_only_shadow_pass                     {:8.0} triangles/ms ({:.2} ns per triangle); one 1024x1024 map of 15 spheres {:.3} ms", 1e6 / f.slope, f.slope, one / 1e6);
            out.push(json!({
                "name": "world/triangles/depth_only_shadow_pass", "group": "world_triangles", "load_threads": cfg.load_threads,
                "note": "depth-only pipeline into one layer of a 1024x1024 D32F shadow map, no culling; includes the layout transitions",
                "triangles_per_ms": 1e6 / f.slope, "ns_per_triangle": f.slope, "ns_one_map_15_spheres": one,
                "series": s_shadow.to_json("triangles"),
            }));
            // Restore the maps the lit shader samples (the last timed pass drew 45 spheres into layer 0).
            gpu.one_shot(|cmd| {
                gpu.barrier(cmd, &self.shadow, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL);
                self.shadow_pass(cmd, 0, sphere_cmd, SPHERES_PER_LAYER);
                gpu.barrier(cmd, &self.shadow, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL);
            });
        }
    }

    fn dump(&self, cfg: &Cfg, name: &str, format: vk::Format, taps: u32, cull: bool, first: u32, count: u32) {
        let Some(dir) = &cfg.dump_dir else { return };
        let gpu = self.gpu;
        gpu.one_shot(|cmd| self.opaque_pass(cmd, format, taps, cull, first, count, false, None));
        let bgra = gpu.readback(&self.targets[&format], vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, 4);
        let rgba = super::bgra_to_rgba_opaque(&bgra);
        let (small, w, h) = super::downscale(&rgba, W, H, 2);
        let _ = std::fs::create_dir_all(dir);
        let _ = super::write_png(&dir.join(format!("{name}.png")), w, h, &small);
    }
}

/// Base-colour texture: tiles with grout lines and per-tile tint (one mip level of size `s`).
fn albedo_pixels(s: u32) -> Vec<u8> {
    let mut out = vec![0u8; (s * s * 4) as usize];
    let scale = 512 / s.max(1);
    for y in 0..s {
        for x in 0..s {
            let (fx, fy) = (x * scale, y * scale);
            let tile = ((fx / 64) * 7 + (fy / 64) * 13) % 5;
            let grout = fx % 64 < 3 || fy % 64 < 3;
            let v = if grout { 70 } else { 150 + tile * 20 };
            let i = ((y * s + x) * 4) as usize;
            out[i] = v as u8;
            out[i + 1] = (v as f32 * 0.92) as u8;
            out[i + 2] = (v as f32 * 0.85) as u8;
            out[i + 3] = 255;
        }
    }
    out
}
