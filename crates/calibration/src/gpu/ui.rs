//! The 2D side: fill rate per fragment class, the three text paths over a page of real text, vertex rate
//! with table loads, multi-draw indirect, and staged table copies.

use super::text::{AtlasPage, FontInstGpu, GlyphSet, LADDER_PPEM, NONE, RasterEntryGpu, fill_raster_set};
use super::{Blend, Buffer, Gpu, H, Image, PipelineDesc, W, shader};
use crate::font::{FontData, Hint, PageGlyph, layout_page};
use crate::report::{Cfg, Series, SeriesPoint};
use crate::stats::{fit_line, summarize};
use ash::vk;
use bytemuck::{Pod, Zeroable};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;

const SRC: &str = include_str!("shaders/ui.wgsl");

pub const KIND_RECT: u32 = 0;
pub const KIND_SHADOW: u32 = 1;
pub const KIND_GLYPH: u32 = 2;
pub const KIND_SURFACE: u32 = 4;
pub const KIND_EDGE: u32 = 6;
pub const PF_ROOT_DIRECT: u32 = 0x20;
pub const PF_ARROW_B: u32 = 0x200;

const VF_AXIS_ALIGNED: u32 = 1;
const VF_SCALING: u32 = 8;

const BLOCK_PRIMS: u32 = 131_072;
const BLOCKS: usize = 16;
const TEXTURES: u32 = 64;
const VIEW_STRIDE: u64 = 256;

pub const TEXT_PPEMS: [f32; 4] = [8.0, 14.0, 28.0, 56.0];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Prim {
    pub a: [f32; 4],
    pub colour: u32,
    pub style: u32,
    pub node: u32,
    pub clip: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct RootGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub opacity: f32,
    pub m0: [f32; 4],
    pub m1: [f32; 4],
    pub m2: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct InnerGpu {
    pub xf: [f32; 6],
    pub opacity: f32,
    pub flags: u32,
    pub root: u32,
    pub pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct ClipGpu {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct StyleGpu {
    pub radii: [f32; 4],
    pub border_colour: u32,
    pub border_width: f32,
    pub shadow_sigma: f32,
    pub flags: u32,
    pub shadow_box: [f32; 4],
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct SurfaceGpu {
    pub tex: u32,
    pub flags: u32,
    pub pad: [u32; 2],
    pub uv: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ViewGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub time: f32,
    pub rel_to_clip: [[f32; 4]; 4],
    pub viewport: [f32; 4],
    pub px_per_unit: f32,
    pub px_per_logical: f32,
    pub exact_ctx: u32,
    pub depth_tex: u32,
    pub root_base: u32,
    pub reserved: [u32; 31],
}

const _: () = {
    assert!(std::mem::size_of::<Prim>() == 32);
    assert!(std::mem::size_of::<RootGpu>() == 80);
    assert!(std::mem::size_of::<InnerGpu>() == 40);
    assert!(std::mem::size_of::<ClipGpu>() == 48);
    assert!(std::mem::size_of::<StyleGpu>() == 64);
    assert!(std::mem::size_of::<SurfaceGpu>() == 32);
    assert!(std::mem::size_of::<ViewGpu>() == 256);
};

fn root_at(x: f32, y: f32, clip_slot: u32) -> RootGpu {
    let (cx, cy) = ((x / 64.0).floor(), (y / 64.0).floor());
    RootGpu {
        cell: [cx as i32, cy as i32, 0],
        flags: 0,
        off: [x - cx * 64.0, y - cy * 64.0, 0.0],
        opacity: 1.0,
        m0: [1.0, 0.0, 0.0, f32::from_bits(clip_slot)],
        m1: [0.0, 1.0, 0.0, 1.0],
        m2: [0.0, 0.0, 1.0, 0.0],
    }
}

fn inner_identity(root: u32) -> InnerGpu {
    InnerGpu { xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], opacity: 1.0, flags: 0, root, pad: 0 }
}

/// Premultiplied sRGB8 literal as the design stores it (r in the low byte).
fn premul(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let q = |v: f32| ((v * a).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    q(r) | (q(g) << 8) | (q(b) << 16) | (((a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << 24)
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / (1u64 << 24) as f32
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Frag {
    /// The ubershader fragment program.
    Uber,
    /// Shadow fragments under the item's box are not discarded (to price the discard).
    UberNoShadowDiscard,
    /// Fragments with zero coverage are discarded (only to count covered pixels with an occlusion query).
    UberDiscardEmpty,
    /// Constant colour (baseline).
    Flat,
}

#[derive(Clone)]
struct Range {
    first: u32,
    count: u32,
}

pub struct TextPage {
    pub ppem: f32,
    pub glyphs: Vec<PageGlyph>,
    range: Range,
    pub font_inst: u32,
}

pub struct Ui<'g> {
    gpu: &'g Gpu,
    layout: vk::PipelineLayout,
    set: vk::DescriptorSet,
    tex_set: vk::DescriptorSet,
    vs: vk::ShaderModule,
    fs: HashMap<Frag, vk::ShaderModule>,
    grid_vs: vk::ShaderModule,
    grid_fs: vk::ShaderModule,
    pipelines: RefCell<HashMap<(vk::Format, Blend, Frag), vk::Pipeline>>,
    grid_pipelines: RefCell<HashMap<(vk::Format, Blend), vk::Pipeline>>,
    targets: RefCell<HashMap<(vk::Format, Tiling), Option<Image>>>,
    roots: Buffer,
    staging: Buffer,
    indirect: Buffer,
    ranges: HashMap<&'static str, Range>,
    pub pages: Vec<TextPage>,
    pub glyphs: GlyphSet,
    pub fragment_ops: Value,
    font: FontData,
    views: HashMap<&'static str, u32>,
    root_count: u32,
}

pub fn format_label(f: vk::Format) -> &'static str {
    match f {
        vk::Format::B8G8R8A8_UNORM => "bgra8_unorm",
        vk::Format::B8G8R8A8_SRGB => "bgra8_srgb",
        vk::Format::R16G16B16A16_SFLOAT => "rgba16f",
        vk::Format::R8G8B8A8_UNORM => "rgba8_unorm",
        _ => "other",
    }
}

/// How a colour target is laid out in memory. `Default` is what the driver picks for a private image (on this
/// GPU: Y-tiled with lossless colour compression); a modifier forces the layout a scan-out buffer would have.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tiling {
    Default,
    Modifier(u64),
}

pub const MOD_LINEAR: u64 = 0;
pub const MOD_Y_TILED: u64 = 0x0100_0000_0000_0002;
pub const MOD_Y_TILED_CCS_CC: u64 = 0x0100_0000_0000_0008;

pub fn target_label(format: vk::Format, tiling: Tiling) -> String {
    let f = format_label(format);
    match tiling {
        Tiling::Default => f.to_string(),
        Tiling::Modifier(MOD_LINEAR) => format!("{f}+mod_linear"),
        Tiling::Modifier(MOD_Y_TILED) => format!("{f}+mod_y_tiled"),
        Tiling::Modifier(MOD_Y_TILED_CCS_CC) => format!("{f}+mod_y_tiled_ccs"),
        Tiling::Modifier(m) => format!("{f}+mod_{m:#x}"),
    }
}

/// Targets of the fill tests: the reference (8-bit, driver's choice), the same format in the layouts a scan-out
/// buffer can have, the sRGB-attachment variant, and half-float.
pub const FILL_TARGETS: [(vk::Format, Tiling); 6] = [
    (vk::Format::B8G8R8A8_UNORM, Tiling::Default),
    (vk::Format::B8G8R8A8_UNORM, Tiling::Modifier(MOD_Y_TILED)),
    (vk::Format::B8G8R8A8_UNORM, Tiling::Modifier(MOD_Y_TILED_CCS_CC)),
    (vk::Format::B8G8R8A8_UNORM, Tiling::Modifier(MOD_LINEAR)),
    (vk::Format::B8G8R8A8_SRGB, Tiling::Default),
    (vk::Format::R16G16B16A16_SFLOAT, Tiling::Default),
];

impl<'g> Ui<'g> {
    pub fn new(gpu: &'g Gpu, cfg: &Cfg) -> Result<Self, String> {
        let font = FontData::load(&cfg.font_path)?;
        let dev = &gpu.device;

        // ── shaders ────────────────────────────────────────────────────────────────────────────────────
        let variant = |shadow_discard: bool, discard_empty: bool| -> shader::Compiled {
            let src = SRC
                .replace("/*SHADOW_DISCARD*/true", if shadow_discard { "true" } else { "false" })
                .replace("/*DISCARD_EMPTY*/false", if discard_empty { "true" } else { "false" });
            shader::parse("ui.wgsl", &src)
        };
        let base = variant(true, false);
        let vs = gpu.shader_module(&shader::spirv("ui", &base, naga::ShaderStage::Vertex, "vs_main"));
        let mut fs = HashMap::new();
        fs.insert(Frag::Uber, gpu.shader_module(&shader::spirv("ui", &base, naga::ShaderStage::Fragment, "fs_main")));
        fs.insert(Frag::Flat, gpu.shader_module(&shader::spirv("ui", &base, naga::ShaderStage::Fragment, "fs_flat")));
        let v1 = variant(false, false);
        fs.insert(Frag::UberNoShadowDiscard, gpu.shader_module(&shader::spirv("ui", &v1, naga::ShaderStage::Fragment, "fs_main")));
        let v2 = variant(true, true);
        fs.insert(Frag::UberDiscardEmpty, gpu.shader_module(&shader::spirv("ui", &v2, naga::ShaderStage::Fragment, "fs_main")));
        let grid_vs = gpu.shader_module(&shader::spirv("ui", &base, naga::ShaderStage::Vertex, "vs_grid"));
        let grid_fs = gpu.shader_module(&shader::spirv("ui", &base, naga::ShaderStage::Fragment, "fs_grid"));

        // Size of each engine function in the design's own cost measure (naga expressions), for the report.
        let mut ops = serde_json::Map::new();
        for name in ["sd_round_box", "erf2", "shadow_x", "gauss", "shadow_cov", "curve_cov"] {
            if let Some(h) = shader::find_function(&base.module, name) {
                let st = shader::expr_stats(&base.module.functions[h]);
                ops.insert(
                    name.to_string(),
                    json!({ "expressions_with_callees": shader::expression_bound(&base.module, h), "own_expressions": st.total,
                            "binary": st.binary, "math": st.math, "unary": st.unary, "select": st.select, "load": st.load, "literal_or_constant": st.literal_or_constant }),
                );
            }
        }
        for ep in &base.module.entry_points {
            let st = shader::expr_stats(&ep.function);
            ops.insert(format!("entry:{}", ep.name), json!({ "own_expressions": st.total, "binary": st.binary, "math": st.math, "select": st.select, "load": st.load }));
        }

        // ── descriptor set ─────────────────────────────────────────────────────────────────────────────
        let all = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
        let mut bindings = vec![
            vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1).stage_flags(all),
            vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(BLOCKS as u32).stage_flags(all),
        ];
        for b in 2..=13 {
            bindings.push(vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(all));
        }
        // Set 1: the texture table, bindless as in the design (partially bound, updatable after bind), and samplers.
        let tex_bindings = [
            vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(TEXTURES).stage_flags(all),
            vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(1).stage_flags(all),
            vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(1).stage_flags(all),
        ];
        let tex_flags = [
            vk::DescriptorBindingFlags::PARTIALLY_BOUND | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND,
            vk::DescriptorBindingFlags::empty(),
            vk::DescriptorBindingFlags::empty(),
        ];
        let (set, tex_set, layout);
        unsafe {
            let dsl = dev
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
                .map_err(|e| format!("ui descriptor layout: {e}"))?;
            let mut flags_ci = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&tex_flags);
            let tex_dsl = dev
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default()
                        .bindings(&tex_bindings)
                        .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
                        .push_next(&mut flags_ci),
                    None,
                )
                .map_err(|e| format!("ui texture-table layout: {e}"))?;
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, descriptor_count: 1 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: BLOCKS as u32 + 12 },
            ];
            let pool = dev
                .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None)
                .map_err(|e| format!("ui descriptor pool: {e}"))?;
            let tex_sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: TEXTURES },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 2 },
            ];
            let tex_pool = dev
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&tex_sizes).flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND),
                    None,
                )
                .map_err(|e| format!("ui texture-table pool: {e}"))?;
            let layouts = [dsl, tex_dsl];
            set = dev
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts[..1]))
                .map_err(|e| format!("ui descriptor set: {e}"))?[0];
            tex_set = dev
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(tex_pool).set_layouts(&layouts[1..]))
                .map_err(|e| format!("ui texture-table set: {e}"))?[0];
            layout = dev
                .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None)
                .map_err(|e| format!("ui pipeline layout: {e}"))?;
        }

        // ── text: pages, glyph set, curve data, atlases ────────────────────────────────────────────────
        let page_glyphs: Vec<Vec<PageGlyph>> = TEXT_PPEMS.iter().map(|&p| layout_page(&font, p, W as f32, H as f32, 8.0)).collect();
        let refs: Vec<&[PageGlyph]> = page_glyphs.iter().map(|v| v.as_slice()).collect();
        let glyphs = GlyphSet::build(&font, &refs, 8);
        let mut entries: Vec<RasterEntryGpu> = Vec::new();
        let mut exact_page = AtlasPage::new();
        let mut ladder_page = AtlasPage::new();
        let mut exact_base = vec![NONE; 64];
        let mut ladder_base = vec![NONE; 8];
        let mut font_insts = Vec::new();
        for (i, &ppem) in TEXT_PPEMS.iter().enumerate() {
            font_insts.push(FontInstGpu { size: ppem, inv_upem: 1.0, face: 0, pad: 0 });
            exact_base[i] = fill_raster_set(&font, &glyphs, ppem, 4, Hint::Vertical, &mut exact_page, 0, &mut entries);
            let j = ((2.0 * (ppem / LADDER_PPEM[0]).log2()).round().clamp(0.0, 7.0)) as usize;
            if ladder_base[j] == NONE {
                ladder_base[j] = fill_raster_set(&font, &glyphs, LADDER_PPEM[j], 1, Hint::None, &mut ladder_page, 1, &mut entries);
            }
        }

        // ── tables ─────────────────────────────────────────────────────────────────────────────────────
        let mut rng = Lcg(0x5DEECE66D);
        let mut roots = vec![root_at(0.0, 0.0, 0); 2048];
        let mut inners = vec![inner_identity(0); 8192];
        // Cards: 8 × 10 tiling of 240 × 108 (covers the target exactly once per layer).
        for i in 0..80u32 {
            let (cx, cy) = ((i % 8) as f32 * 240.0, (i / 8) as f32 * 108.0);
            roots[1 + i as usize] = root_at(cx, cy, 0);
            inners[1 + i as usize] = inner_identity(1 + i);
            roots[81 + i as usize] = root_at(cx, cy, 2);
            inners[81 + i as usize] = inner_identity(81 + i);
        }
        // Shadowed cards of 280 × 112, 6 × 7 on a 320 × 154 pitch.
        for i in 0..42u32 {
            let (cx, cy) = (20.0 + (i % 6) as f32 * 320.0, 20.0 + (i / 6) as f32 * 154.0);
            roots[161 + i as usize] = root_at(cx, cy, 0);
            inners[161 + i as usize] = inner_identity(161 + i);
        }
        // 1,024 roots and 4,096 inner nodes for the vertex tests.
        for i in 0..1024usize {
            roots[256 + i] = root_at((rng.next() * (W as f32 - 64.0)).floor(), (rng.next() * (H as f32 - 32.0)).floor(), 0);
        }
        for k in 0..4096usize {
            let mut inner = inner_identity(256 + (k as u32 / 4));
            inner.xf[4] = (k % 4) as f32 * 12.0;
            inner.xf[5] = 0.0;
            inners[256 + k] = inner;
        }
        let root_count = roots.len() as u32;
        let mut clips = vec![ClipGpu::default(); 16];
        clips[1] = ClipGpu { rect: [4.0, 4.0, 232.0, 100.0], radii: [6.0; 4], extra: [0.0; 4] };
        clips[2] = ClipGpu { rect: [0.0, 0.0, 240.0, 108.0], radii: [8.0; 4], extra: [0.0; 4] };
        let mut styles = vec![StyleGpu::default(); 16];
        styles[1] = StyleGpu { radii: [8.0; 4], border_colour: premul(0.55, 0.60, 0.70, 0.9), border_width: 1.5, flags: 1, ..Default::default() };
        styles[2] = StyleGpu { radii: [8.0; 4], shadow_sigma: 8.0, shadow_box: [0.0, 0.0, 280.0, 112.0], extra: [0.0, 4.0, 0.0, 0.0], ..Default::default() };
        styles[3] = StyleGpu { border_width: 1.5, extra: [10.0, 4.0, 0.0, 0.0], ..Default::default() };
        let surfaces = vec![
            SurfaceGpu { tex: 2, uv: [0.0, 0.0, 1.0, 1.0], ..Default::default() },
            SurfaceGpu { tex: 3, uv: [0.0, 0.0, 1.0, 1.0], ..Default::default() },
            SurfaceGpu { tex: 4, uv: [0.0, 0.0, 1.0, 1.0], ..Default::default() },
        ];

        // ── prims ──────────────────────────────────────────────────────────────────────────────────────
        let mut prims: Vec<Prim> = Vec::new();
        let mut ranges: HashMap<&'static str, Range> = HashMap::new();
        let begin = |prims: &Vec<Prim>| prims.len() as u32;
        let rect = |style_id: u32| KIND_RECT | (style_id << 12);

        let f = begin(&prims);
        for i in 0..80u32 {
            let t = i as f32 / 80.0;
            prims.push(Prim { a: [0.0, 0.0, 240.0, 108.0], colour: premul(0.15 + 0.5 * t, 0.35, 0.75 - 0.5 * t, 0.6), style: rect(0), node: 1 + i, clip: 0 });
        }
        ranges.insert("cards_solid", Range { first: f, count: 80 });
        let f = begin(&prims);
        for i in 0..80u32 {
            let t = i as f32 / 80.0;
            prims.push(Prim { a: [0.0, 0.0, 240.0, 108.0], colour: premul(0.2, 0.25 + 0.4 * t, 0.3, 0.6), style: rect(1), node: 1 + i, clip: 0 });
        }
        ranges.insert("cards_round", Range { first: f, count: 80 });
        let f = begin(&prims);
        for i in 0..80u32 {
            prims.push(Prim { a: [0.0, 0.0, 240.0, 108.0], colour: premul(0.3, 0.3, 0.35, 0.6), style: rect(1), node: 81 + i, clip: 1 });
        }
        ranges.insert("cards_round_clipped", Range { first: f, count: 80 });
        let f = begin(&prims);
        for i in 0..42u32 {
            // The shadow quad covers the box inflated by 3 sigma, shifted down by 4 units.
            prims.push(Prim { a: [-24.0, -20.0, 328.0, 160.0], colour: premul(0.0, 0.0, 0.0, 0.45), style: KIND_SHADOW | (2 << 12), node: 161 + i, clip: 0 });
        }
        ranges.insert("shadows", Range { first: f, count: 42 });
        let f = begin(&prims);
        prims.push(Prim { a: [0.0, 0.0, W as f32, H as f32], colour: premul(0.2, 0.5, 0.3, 0.6), style: rect(0), node: 0, clip: 0 });
        ranges.insert("full_rect", Range { first: f, count: 1 });
        for (name, slot) in [("surface_opaque", 0u32), ("surface_alpha", 1), ("surface_half", 2)] {
            let f = begin(&prims);
            prims.push(Prim { a: [0.0, 0.0, W as f32, H as f32], colour: premul(1.0, 1.0, 1.0, 1.0), style: KIND_SURFACE | (slot << 12), node: 0, clip: 0 });
            ranges.insert(name, Range { first: f, count: 1 });
        }
        // Edges between shadowed cards, as the arrows of a relation graph: ROOT_DIRECT, end B in `clip`.
        let f = begin(&prims);
        for i in 0..2000u32 {
            let a = 161 + (i * 7 + 3) % 42;
            let mut b = 161 + (i * 13 + 11) % 42;
            if a == b {
                b = 161 + (b - 161 + 1) % 42;
            }
            prims.push(Prim { a: [140.0, 56.0, 140.0, 56.0], colour: premul(0.6, 0.65, 0.7, 0.8), style: KIND_EDGE | PF_ROOT_DIRECT | PF_ARROW_B | (3 << 12), node: a, clip: b });
        }
        ranges.insert("edges", Range { first: f, count: 2000 });
        // Text pages.
        let mut pages = Vec::new();
        for (i, glyphs_of_page) in page_glyphs.into_iter().enumerate() {
            let f = begin(&prims);
            for g in &glyphs_of_page {
                let slot = glyphs.slot_of[&g.gid];
                prims.push(Prim { a: [g.x, g.y, f32::from_bits(slot), f32::from_bits(i as u32)], colour: premul(0.92, 0.93, 0.95, 1.0), style: KIND_GLYPH, node: 0, clip: 0 });
            }
            let count = glyphs_of_page.len() as u32;
            pages.push(TextPage { ppem: TEXT_PPEMS[i], glyphs: glyphs_of_page, range: Range { first: f, count }, font_inst: i as u32 });
        }
        // Vertex-rate prims: small rects through inner nodes and roots; and the same through roots only.
        let f = begin(&prims);
        for i in 0..BLOCK_PRIMS {
            prims.push(Prim {
                a: [(i % 16) as f32 * 3.0, ((i / 16) % 8) as f32 * 3.0, 2.0, 2.0],
                colour: premul(0.8, 0.8, 0.3, 0.5),
                style: rect(i % 2),
                node: 256 + (i / 16) % 4096,
                clip: 0,
            });
        }
        ranges.insert("vertex_inner", Range { first: f, count: BLOCK_PRIMS });
        let f = begin(&prims);
        for i in 0..BLOCK_PRIMS {
            prims.push(Prim {
                a: [(i % 16) as f32 * 3.0, ((i / 16) % 8) as f32 * 3.0, 2.0, 2.0],
                colour: premul(0.3, 0.8, 0.8, 0.5),
                style: rect(0) | PF_ROOT_DIRECT,
                node: 256 + (i / 64) % 1024,
                clip: 0,
            });
        }
        ranges.insert("vertex_root_direct", Range { first: f, count: BLOCK_PRIMS });
        assert!(prims.len() <= BLOCKS * BLOCK_PRIMS as usize, "prim arena too small");

        // ── buffers ────────────────────────────────────────────────────────────────────────────────────
        let sb = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC;
        let block_bytes = BLOCK_PRIMS as u64 * 32;
        let mut blocks = Vec::new();
        for b in 0..BLOCKS {
            let buf = gpu.buffer(block_bytes, sb);
            let lo = b * BLOCK_PRIMS as usize;
            if lo < prims.len() {
                let hi = (lo + BLOCK_PRIMS as usize).min(prims.len());
                buf.write(0, &prims[lo..hi]);
            }
            blocks.push(buf);
        }
        let roots_buf = gpu.buffer_with(&roots, sb);
        let inners_buf = gpu.buffer_with(&inners, sb);
        let clips_buf = gpu.buffer_with(&clips, sb);
        let styles_buf = gpu.buffer_with(&styles, sb);
        let surfaces_buf = gpu.buffer_with(&surfaces, sb);
        let font_insts_buf = gpu.buffer_with(&font_insts, sb);
        let glyph_info_buf = gpu.buffer_with(&glyphs.info, sb);
        let exact_base_buf = gpu.buffer_with(&exact_base, sb);
        let ladder_base_buf = gpu.buffer_with(&ladder_base, sb);
        let entries_buf = gpu.buffer_with(&entries, sb);
        let curves_buf = gpu.buffer_with(&glyphs.curves, sb);
        let bands_buf = gpu.buffer_with(&glyphs.bands, sb);
        // Staging holds a copy of the root table at matching offsets, so the copy tests rewrite the live table
        // with the values it already has.
        let staging = gpu.buffer(8 << 20, vk::BufferUsageFlags::TRANSFER_SRC);
        staging.write(0, &roots);
        let indirect = gpu.buffer(16 * 16384, vk::BufferUsageFlags::INDIRECT_BUFFER);

        // Views (dynamic offsets into one uniform buffer).
        let mut views: HashMap<&'static str, u32> = HashMap::new();
        let mk_view = |flags: u32, w: f32, h: f32, ppu: f32| ViewGpu {
            // Camera centre in the middle of the viewport, so that world units map to device pixels (times
            // `ppu`) with the origin top-left.
            cell: [((w * 0.5 / ppu) / 64.0).floor() as i32, ((h * 0.5 / ppu) / 64.0).floor() as i32, 0],
            flags,
            off: [(w * 0.5 / ppu) % 64.0, (h * 0.5 / ppu) % 64.0, 0.0],
            time: 0.0,
            rel_to_clip: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            viewport: [0.0, 0.0, w, h],
            px_per_unit: ppu,
            px_per_logical: 1.0,
            exact_ctx: 0,
            depth_tex: 0,
            root_base: 0,
            reserved: [0; 31],
        };
        let view_list = [
            ("exact", mk_view(VF_AXIS_ALIGNED, W as f32, H as f32, 1.0)),
            ("ladder", mk_view(VF_AXIS_ALIGNED | VF_SCALING, W as f32, H as f32, 1.0)),
            ("curve", mk_view(0, W as f32, H as f32, 1.0)),
            // The 1080p layouts magnified twice onto a 3840 x 2160 target.
            ("exact_4k", mk_view(VF_AXIS_ALIGNED, 2.0 * W as f32, 2.0 * H as f32, 2.0)),
        ];
        let view_buf = gpu.buffer(VIEW_STRIDE * 8, vk::BufferUsageFlags::UNIFORM_BUFFER);
        for (i, (name, v)) in view_list.iter().enumerate() {
            view_buf.write(i as u64 * VIEW_STRIDE, std::slice::from_ref(v));
            views.insert(*name, i as u32);
        }

        // ── textures: atlas pages and surfaces ─────────────────────────────────────────────────────────
        let tex_usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        let atlas0 = gpu.image(2048, 2048, vk::Format::R8_UNORM, tex_usage, 1, 1);
        gpu.upload(&atlas0, 0, 0, 2048, 2048, &exact_page.pixels, true, true);
        let atlas1 = gpu.image(2048, 2048, vk::Format::R8_UNORM, tex_usage, 1, 1);
        gpu.upload(&atlas1, 0, 0, 2048, 2048, &ladder_page.pixels, true, true);
        let surf_opaque = gpu.image(W, H, vk::Format::R8G8B8A8_UNORM, tex_usage, 1, 1);
        gpu.upload(&surf_opaque, 0, 0, W, H, &surface_pixels(W, H, false), true, true);
        let surf_alpha = gpu.image(W, H, vk::Format::R8G8B8A8_UNORM, tex_usage, 1, 1);
        gpu.upload(&surf_alpha, 0, 0, W, H, &surface_pixels(W, H, true), true, true);
        let surf_half = gpu.image(W / 2, H / 2, vk::Format::R8G8B8A8_UNORM, tex_usage, 1, 1);
        gpu.upload(&surf_half, 0, 0, W / 2, H / 2, &surface_pixels(W / 2, H / 2, true), true, true);
        let textures = [atlas0, atlas1, surf_opaque, surf_alpha, surf_half];
        let samp_linear = gpu.sampler(vk::Filter::LINEAR, vk::SamplerMipmapMode::NEAREST, vk::SamplerAddressMode::CLAMP_TO_EDGE, None, 1.0);
        let samp_nearest = gpu.sampler(vk::Filter::NEAREST, vk::SamplerMipmapMode::NEAREST, vk::SamplerAddressMode::CLAMP_TO_EDGE, None, 1.0);

        // ── descriptor writes ──────────────────────────────────────────────────────────────────────────
        unsafe {
            let view_info = [vk::DescriptorBufferInfo { buffer: view_buf.buf, offset: 0, range: VIEW_STRIDE }];
            let block_infos: Vec<vk::DescriptorBufferInfo> = blocks.iter().map(|b| vk::DescriptorBufferInfo { buffer: b.buf, offset: 0, range: vk::WHOLE_SIZE }).collect();
            let singles = [
                &roots_buf, &inners_buf, &clips_buf, &styles_buf, &surfaces_buf, &font_insts_buf, &glyph_info_buf, &exact_base_buf, &ladder_base_buf, &entries_buf,
                &curves_buf, &bands_buf,
            ];
            let single_infos: Vec<[vk::DescriptorBufferInfo; 1]> =
                singles.iter().map(|b| [vk::DescriptorBufferInfo { buffer: b.buf, offset: 0, range: vk::WHOLE_SIZE }]).collect();
            let image_infos: Vec<vk::DescriptorImageInfo> = textures
                .iter()
                .map(|t| vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: t.view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL })
                .collect();
            let s0 = [vk::DescriptorImageInfo { sampler: samp_linear, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            let s1 = [vk::DescriptorImageInfo { sampler: samp_nearest, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            let mut writes = vec![
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&view_info),
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&block_infos),
                vk::WriteDescriptorSet::default().dst_set(tex_set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&image_infos),
                vk::WriteDescriptorSet::default().dst_set(tex_set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&s0),
                vk::WriteDescriptorSet::default().dst_set(tex_set).dst_binding(2).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&s1),
            ];
            for (i, info) in single_infos.iter().enumerate() {
                writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2 + i as u32).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(info));
            }
            dev.update_descriptor_sets(&writes, &[]);
        }

        Ok(Self {
            gpu,
            layout,
            set,
            tex_set,
            vs,
            fs,
            grid_vs,
            grid_fs,
            pipelines: RefCell::new(HashMap::new()),
            grid_pipelines: RefCell::new(HashMap::new()),
            targets: RefCell::new(HashMap::new()),
            roots: roots_buf,
            staging,
            indirect,
            ranges,
            pages,
            glyphs,
            fragment_ops: Value::Object(ops),
            font,
            views,
            root_count,
        })
    }

    fn target(&self, format: vk::Format) -> Image {
        self.target_with(format, Tiling::Default).expect("default target")
    }

    /// A 1920 x 1080 colour target; None when the driver does not offer the modifier for rendering.
    fn target_with(&self, format: vk::Format, tiling: Tiling) -> Option<Image> {
        if let Some(t) = self.targets.borrow().get(&(format, tiling)) {
            return *t;
        }
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::SAMPLED;
        let img = match tiling {
            Tiling::Default => Some(self.gpu.image(W, H, format, usage, 1, 1)),
            Tiling::Modifier(m) => {
                let need = vk::FormatFeatureFlags::COLOR_ATTACHMENT | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND | vk::FormatFeatureFlags::SAMPLED_IMAGE;
                let offered = super::platform::drm_modifiers(self.gpu, format).iter().any(|(mm, _, feats)| *mm == m && feats.contains(need));
                if offered { Some(self.gpu.image_with_modifier(W, H, format, usage, 1, 1, Some(m))) } else { None }
            }
        };
        if let Some(img) = &img {
            self.gpu.one_shot(|cmd| self.gpu.barrier(cmd, img, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL));
        }
        self.targets.borrow_mut().insert((format, tiling), img);
        img
    }

    fn pipeline(&self, format: vk::Format, blend: Blend, frag: Frag) -> vk::Pipeline {
        if let Some(p) = self.pipelines.borrow().get(&(format, blend, frag)) {
            return *p;
        }
        let p = self.gpu.pipeline(&PipelineDesc {
            label: "ui",
            vs: self.vs,
            vs_entry: c"vs_main",
            fs: Some(self.fs[&frag]),
            fs_entry: if frag == Frag::Flat { c"fs_flat" } else { c"fs_main" },
            layout: self.layout,
            colour_format: Some(format),
            depth_format: None,
            blend,
            topology: vk::PrimitiveTopology::TRIANGLE_STRIP,
            cull: vk::CullModeFlags::NONE,
            depth_test: false,
            depth_write: false,
            depth_compare: vk::CompareOp::ALWAYS,
            vertex_bindings: &[],
            vertex_attributes: &[],
        });
        self.pipelines.borrow_mut().insert((format, blend, frag), p);
        p
    }

    fn grid_pipeline(&self, format: vk::Format, blend: Blend) -> vk::Pipeline {
        if let Some(p) = self.grid_pipelines.borrow().get(&(format, blend)) {
            return *p;
        }
        let p = self.gpu.pipeline(&PipelineDesc {
            label: "grid",
            vs: self.grid_vs,
            vs_entry: c"vs_grid",
            fs: Some(self.grid_fs),
            fs_entry: c"fs_grid",
            layout: self.layout,
            colour_format: Some(format),
            depth_format: None,
            blend,
            topology: vk::PrimitiveTopology::TRIANGLE_LIST,
            cull: vk::CullModeFlags::NONE,
            depth_test: false,
            depth_write: false,
            depth_compare: vk::CompareOp::ALWAYS,
            vertex_bindings: &[],
            vertex_attributes: &[],
        });
        self.grid_pipelines.borrow_mut().insert((format, blend), p);
        p
    }

    fn bind(&self, cmd: vk::CommandBuffer, pipeline: vk::Pipeline, view: &str, scissor: Option<vk::Rect2D>) {
        self.bind_sized(cmd, pipeline, view, vk::Extent2D { width: W, height: H }, scissor);
    }

    fn bind_sized(&self, cmd: vk::CommandBuffer, pipeline: vk::Pipeline, view: &str, extent: vk::Extent2D, scissor: Option<vk::Rect2D>) {
        unsafe {
            let d = &self.gpu.device;
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.set, self.tex_set], &[self.views[view] * VIEW_STRIDE as u32]);
            self.gpu.set_viewport_scissor(cmd, extent.width, extent.height, scissor);
        }
    }

    fn draw(&self, cmd: vk::CommandBuffer, r: &Range) {
        unsafe { self.gpu.device.cmd_draw(cmd, 4, r.count, 0, r.first) };
    }

    /// Untimed prologue: clear the target so every repetition starts from the same content.
    fn clear(&self, cmd: vk::CommandBuffer, target: &Image) {
        self.gpu.begin_pass(cmd, Some((target, vk::AttachmentLoadOp::CLEAR, [0.02, 0.02, 0.03, 1.0])), None, target.extent);
        self.gpu.end_pass(cmd);
    }

    fn empty_scissor() -> vk::Rect2D {
        vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: 0, height: 0 } }
    }

    /// Samples passing in one layer of `range` with the given fragment variant (exact pixel count).
    fn count(&self, target: &Image, frag: Frag, view: &str, range: &Range) -> u64 {
        let target = *target;
        let pipe = self.pipeline(target.format, Blend::PremulOver, frag);
        self.gpu.count_samples(&|cmd, begin, end| {
            self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::CLEAR, [0.0; 4])), None, target.extent);
            self.bind_sized(cmd, pipe, view, target.extent, None);
            begin(cmd);
            self.draw(cmd, range);
            end(cmd);
            self.gpu.end_pass(cmd);
        })
    }

    /// Layer sweep of one prim range through one pipeline. Returns the series (x = pixels drawn).
    fn layer_sweep(&self, cfg: &Cfg, target: &Image, blend: Blend, frag: Frag, view: &str, range: &Range, px_per_layer: f64, scissored: bool) -> Series {
        let target = *target;
        let pipe = self.pipeline(target.format, blend, frag);
        let scissor = if scissored { Some(Self::empty_scissor()) } else { None };
        let prologue = |cmd: vk::CommandBuffer| self.clear(cmd, &target);
        let body = |cmd: vk::CommandBuffer, layers: u32| {
            self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
            self.bind_sized(cmd, pipe, view, target.extent, scissor);
            for _ in 0..layers {
                self.draw(cmd, range);
            }
            self.gpu.end_pass(cmd);
        };
        let sizes = self.gpu.auto_sizes(cfg, 256, &prologue, &body);
        self.gpu.sweep(cfg, &sizes, px_per_layer, &prologue, &body)
    }

    fn dump(&self, cfg: &Cfg, name: &str, blend: Blend, frag: Frag, view: &str, range: &Range, crop: Option<(u32, u32, u32, u32)>) {
        let Some(dir) = &cfg.dump_dir else { return };
        let format = vk::Format::B8G8R8A8_UNORM;
        let target = self.target(format);
        let pipe = self.pipeline(format, blend, frag);
        self.gpu.one_shot(|cmd| {
            self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::CLEAR, [0.02, 0.02, 0.03, 1.0])), None, target.extent);
            self.bind(cmd, pipe, view, None);
            self.draw(cmd, range);
            self.gpu.end_pass(cmd);
        });
        let bgra = self.gpu.readback(&target, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, 4);
        let rgba = super::bgra_to_rgba_opaque(&bgra);
        let _ = std::fs::create_dir_all(dir);
        let (data, w, h) = match crop {
            Some((x, y, cw, ch)) => (super::crop(&rgba, W, x, y, cw, ch), cw, ch),
            None => super::downscale(&rgba, W, H, 2),
        };
        let _ = super::write_png(&dir.join(format!("{name}.png")), w, h, &data);
    }

    // ── fill rate per fragment class ───────────────────────────────────────────────────────────────────────

    pub fn fill_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        struct Class {
            name: &'static str,
            range: &'static str,
            blend: Blend,
            frag: Frag,
            note: &'static str,
        }
        // The classes the brief lists run on the reference target and on the sRGB and half-float targets.
        // The remaining classes (a baseline and variants that help read the others) run on the reference
        // target only; a forced scan-out tiling is checked with one flat and one textured class.
        const LISTED: [&str; 6] = ["rect_solid", "rect_rounded_border", "shadow_ring", "surface_opaque", "surface_blended", "grid_opaque"];
        const TILING_CHECK: [&str; 2] = ["rect_solid", "surface_blended"];
        let classes = [
            Class { name: "flat_fill_baseline", range: "cards_solid", blend: Blend::PremulOver, frag: Frag::Flat, note: "constant colour through the ubershader vertex stage: write and blend cost alone" },
            Class { name: "rect_solid", range: "cards_solid", blend: Blend::PremulOver, frag: Frag::Uber, note: "ubershader Rect, radius 0, no border, 80 cards of 240x108" },
            Class { name: "rect_rounded_border", range: "cards_round", blend: Blend::PremulOver, frag: Frag::Uber, note: "ubershader Rect, radius 8, border 1.5, 80 cards" },
            Class { name: "rect_rounded_border_two_clips", range: "cards_round_clipped", blend: Blend::PremulOver, frag: Frag::Uber, note: "as above with the prim's clip and the placement-level clip both active" },
            Class { name: "shadow_ring", range: "shadows", blend: Blend::PremulOver, frag: Frag::Uber, note: "analytic shadow of 42 cards of 280x112, sigma 8; fragments under the box are discarded (as designed)" },
            Class { name: "shadow_no_discard", range: "shadows", blend: Blend::PremulOver, frag: Frag::UberNoShadowDiscard, note: "the same shadows with every quad fragment shaded" },
            Class { name: "surface_blended", range: "surface_alpha", blend: Blend::PremulOver, frag: Frag::Uber, note: "1920x1080 RGBA8 texture with alpha, sampled 1:1 through the bindless table, blended" },
            Class { name: "surface_opaque", range: "surface_opaque", blend: Blend::Opaque, frag: Frag::Uber, note: "1920x1080 RGBA8 texture sampled 1:1, blending disabled" },
            Class { name: "surface_opaque_source_blend_on", range: "surface_opaque", blend: Blend::PremulOver, frag: Frag::Uber, note: "the same opaque texture drawn with blending enabled (alpha is 1 everywhere): separates the blend state from the texture" },
            Class { name: "surface_half_res_magnified_blended", range: "surface_half", blend: Blend::PremulOver, frag: Frag::Uber, note: "960x540 texture magnified 2x (the `over` layer blit), blended" },
            Class { name: "edge", range: "edges", blend: Blend::PremulOver, frag: Frag::Uber, note: "2,000 Edge prims between 42 roots, width 1.5, arrow at end B" },
        ];
        for (format, tiling) in FILL_TARGETS {
            let fl = target_label(format, tiling);
            let fl = fl.as_str();
            let Some(target) = self.target_with(format, tiling) else {
                println!("  fill/*/{fl}: the driver does not offer this modifier for rendering; skipped");
                out.push(json!({ "name": format!("fill/skipped/{fl}"), "group": "fill_skipped", "format": fl, "load_threads": cfg.load_threads, "reason": "modifier not offered for colour attachment + blend + sampling" }));
                continue;
            };
            let reference = format == vk::Format::B8G8R8A8_UNORM && tiling == Tiling::Default;
            for c in &classes {
                let name = format!("fill/{}/{}", c.name, fl);
                let in_scope = match tiling {
                    Tiling::Default => reference || LISTED.contains(&c.name),
                    Tiling::Modifier(_) => TILING_CHECK.contains(&c.name),
                };
                if !in_scope || !cfg.wants(&name) {
                    continue;
                }
                let range = self.ranges[c.range].clone();
                // Pixels: what the rasteriser produces per layer (occlusion query; discards are excluded).
                let shaded = self.count(&target, c.frag, "exact", &range) as f64;
                let mut extra = json!({ "shaded_px_per_layer": shaded });
                if c.name == "shadow_ring" {
                    let quad = self.count(&target, Frag::UberNoShadowDiscard, "exact", &range) as f64;
                    extra["quad_px_per_layer"] = json!(quad);
                    extra["discarded_fraction"] = json!(1.0 - shaded / quad);
                }
                if c.name == "edge" {
                    extra["covered_px_per_layer"] = json!(self.count(&target, Frag::UberDiscardEmpty, "exact", &range));
                }
                if tiling == Tiling::Default && format == vk::Format::B8G8R8A8_UNORM {
                    self.dump(cfg, &format!("fill_{}", c.name), c.blend, c.frag, "exact", &range, None);
                }
                let series = self.layer_sweep(cfg, &target, c.blend, c.frag, "exact", &range, shaded, false);
                let fit = series.gpu_fit();
                let gpx = 1.0 / fit.slope;
                println!("  {name:<58} {gpx:7.3} Gpx/s  ({:.3} ms per 1080p layer; intercept {:.0} us; wall/gpu slope {:.3})", fit.slope * 2_073_600.0 / 1e6, fit.intercept / 1e3, series.wall_fit().slope / fit.slope);
                out.push(json!({
                    "name": name, "group": "fill", "class": c.name, "format": fl, "pixel_format": format_label(format), "note": c.note,
                    "blend": format!("{:?}", c.blend), "load_threads": cfg.load_threads,
                    "gpx_per_s": gpx, "ns_per_px": fit.slope, "ms_per_1080p_layer": fit.slope * 2_073_600.0 / 1e6,
                    "counts": extra, "series": series.to_json("px"),
                }));
            }
            // Background grid: one full-view triangle, opaque as the design draws it, and blended for comparison.
            for (label, blend) in [("grid_opaque", Blend::Opaque)] {
                let name = format!("fill/{label}/{fl}");
                if tiling != Tiling::Default || !cfg.wants(&name) {
                    continue;
                }
                let pipe = self.grid_pipeline(format, blend);
                let prologue = |cmd: vk::CommandBuffer| self.clear(cmd, &target);
                let body = |cmd: vk::CommandBuffer, layers: u32| {
                    self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
                    self.bind(cmd, pipe, "exact", None);
                    for _ in 0..layers {
                        unsafe { self.gpu.device.cmd_draw(cmd, 3, 1, 0, 0) };
                    }
                    self.gpu.end_pass(cmd);
                };
                if let (Some(dir), true) = (&cfg.dump_dir, format == vk::Format::B8G8R8A8_UNORM && tiling == Tiling::Default && blend == Blend::Opaque) {
                    self.gpu.one_shot(|cmd| {
                        self.clear(cmd, &target);
                        body(cmd, 1);
                    });
                    let rgba = super::bgra_to_rgba_opaque(&self.gpu.readback(&target, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, 4));
                    let _ = std::fs::create_dir_all(dir);
                    let _ = super::write_png(&dir.join("fill_grid.png"), 640, 360, &super::crop(&rgba, W, 0, 0, 640, 360));
                }
                let sizes = self.gpu.auto_sizes(cfg, 256, &prologue, &body);
                let series = self.gpu.sweep(cfg, &sizes, (W * H) as f64, &prologue, &body);
                let fit = series.gpu_fit();
                println!("  {name:<58} {:7.3} Gpx/s  ({:.3} ms per 1080p layer)", 1.0 / fit.slope, fit.slope * 2_073_600.0 / 1e6);
                out.push(json!({
                    "name": name, "group": "fill", "class": label, "format": fl, "pixel_format": format_label(format), "blend": format!("{blend:?}"), "load_threads": cfg.load_threads,
                    "note": "procedural two-level line grid, one full-view triangle",
                    "gpx_per_s": 1.0 / fit.slope, "ns_per_px": fit.slope, "ms_per_1080p_layer": fit.slope * 2_073_600.0 / 1e6,
                    "series": series.to_json("px"),
                }));
            }
        }
    }

    /// A few classes on a 3840 x 2160 target (33 MiB at 8 bits per channel, more than the 12 MiB last-level
    /// cache this GPU shares with the CPU): the per-pixel cost when the target no longer stays in cache.
    pub fn large_target_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("fill_4k/") {
            return;
        }
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::SAMPLED;
        for format in [vk::Format::B8G8R8A8_UNORM, vk::Format::R16G16B16A16_SFLOAT] {
            let key = (format, Tiling::Modifier(u64::MAX));
            let cached = self.targets.borrow().get(&key).copied();
            let target = match cached {
                Some(t) => t.unwrap(),
                None => {
                    let img = self.gpu.image(2 * W, 2 * H, format, usage, 1, 1);
                    self.gpu.one_shot(|cmd| self.gpu.barrier(cmd, &img, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL));
                    self.targets.borrow_mut().insert(key, Some(img));
                    img
                }
            };
            let fl = format_label(format);
            for (class, range, blend, frag) in [("rect_solid", "cards_solid", Blend::PremulOver, Frag::Uber), ("surface_blended", "surface_alpha", Blend::PremulOver, Frag::Uber)] {
                let name = format!("fill_4k/{class}/{fl}_3840x2160");
                if !cfg.wants(&name) {
                    continue;
                }
                let range = self.ranges[range].clone();
                let shaded = self.count(&target, frag, "exact_4k", &range) as f64;
                let series = self.layer_sweep(cfg, &target, blend, frag, "exact_4k", &range, shaded, false);
                let fit = series.gpu_fit();
                println!("  {name:<58} {:7.3} Gpx/s  ({:.3} ms per 3840x2160 layer of {:.2} Mpx)", 1.0 / fit.slope, fit.slope * shaded / 1e6, shaded / 1e6);
                out.push(json!({
                    "name": name, "group": "fill_4k", "class": class, "format": fl, "load_threads": cfg.load_threads,
                    "note": "the 1080p layout magnified twice onto a 3840x2160 target",
                    "gpx_per_s": 1.0 / fit.slope, "ns_per_px": fit.slope, "shaded_px_per_layer": shaded, "series": series.to_json("px"),
                }));
            }
        }
    }

    // ── text: exact atlas, ladder atlas, curves, over the same page ────────────────────────────────────────

    /// Compare one layer of curve text drawn by the GPU with the CPU reference, and report the fragment mix.
    fn verify_curve_page(&self, cfg: &Cfg, page: &TextPage) -> Value {
        let format = vk::Format::B8G8R8A8_UNORM;
        let target = self.target(format);
        let pipe = self.pipeline(format, Blend::PremulOver, Frag::Uber);
        self.gpu.one_shot(|cmd| {
            self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::CLEAR, [0.0, 0.0, 0.0, 0.0])), None, target.extent);
            self.bind(cmd, pipe, "curve", None);
            self.draw(cmd, &page.range);
            self.gpu.end_pass(cmd);
        });
        let bgra = self.gpu.readback(&target, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, 4);

        // CPU reference: the same quads, the same order, premultiplied source-over of alpha.
        let mut alpha = vec![0.0f32; (W * H) as usize];
        let (mut frags, mut it_h, mut it_v) = (0u64, 0u64, 0u64);
        let (mut empty, mut inside, mut edge) = (0u64, 0u64, 0u64);
        let mut hist = [0u64; 33];
        let ppem = page.ppem;
        let text_alpha = ((1.0f32 * 255.0 + 0.5) as u32) as f32 / 255.0;
        for g in &page.glyphs {
            let slot = self.glyphs.slot_of[&g.gid];
            let gi = &self.glyphs.info[slot as usize];
            let pad = 1.0 / ppem;
            let (x0, x1) = (g.x + (gi.bbox[0] - pad) * ppem, g.x + (gi.bbox[2] + pad) * ppem);
            let (y0, y1) = (g.y + (gi.bbox[1] - pad) * ppem, g.y + (gi.bbox[3] + pad) * ppem);
            // Pixel centres inside the quad (top-left rule).
            let (ix0, ix1) = ((x0 - 0.5).ceil().max(0.0) as i32, ((x1 - 0.5).ceil() as i32).min(W as i32));
            let (iy0, iy1) = ((y0 - 0.5).ceil().max(0.0) as i32, ((y1 - 0.5).ceil() as i32).min(H as i32));
            for py in iy0..iy1 {
                for px in ix0..ix1 {
                    let em = [(px as f32 + 0.5 - g.x) / ppem, (py as f32 + 0.5 - g.y) / ppem];
                    let (cov, h, v) = self.glyphs.coverage_ref(slot, em, [ppem, ppem]);
                    frags += 1;
                    it_h += h as u64;
                    it_v += v as u64;
                    hist[((h + v) as usize).min(32)] += 1;
                    if cov <= 0.0 {
                        empty += 1;
                    } else if cov >= 0.999 {
                        inside += 1;
                    } else {
                        edge += 1;
                    }
                    let a = cov * text_alpha;
                    let i = (py as u32 * W + px as u32) as usize;
                    alpha[i] = a + alpha[i] * (1.0 - a);
                }
            }
        }
        let (mut max_diff, mut sum_diff, mut over2, mut lit) = (0i32, 0u64, 0u64, 0u64);
        for i in 0..(W * H) as usize {
            let gpu_a = bgra[i * 4 + 3] as i32;
            let ref_a = (alpha[i].clamp(0.0, 1.0) * 255.0 + 0.5) as i32;
            let d = (gpu_a - ref_a).abs();
            max_diff = max_diff.max(d);
            sum_diff += d as u64;
            if d > 2 {
                over2 += 1;
            }
            if gpu_a > 0 {
                lit += 1;
            }
        }
        if let Some(dir) = &cfg.dump_dir {
            let rgba = super::bgra_to_rgba_opaque(&bgra);
            let _ = std::fs::create_dir_all(dir);
            let _ = super::write_png(&dir.join(format!("text_curve_{}ppem_crop.png", ppem as u32)), 640, 240, &super::crop(&rgba, W, 0, 0, 640, 240));
        }
        json!({
            "reference_fragments": frags,
            "mean_iterations_horizontal_ray": it_h as f64 / frags.max(1) as f64,
            "mean_iterations_vertical_ray": it_v as f64 / frags.max(1) as f64,
            "mean_iterations_total": (it_h + it_v) as f64 / frags.max(1) as f64,
            "iterations_histogram_0_to_32plus": hist.to_vec(),
            "fragment_mix": { "empty": empty as f64 / frags.max(1) as f64, "edge": edge as f64 / frags.max(1) as f64, "inside": inside as f64 / frags.max(1) as f64 },
            "gpu_vs_cpu_reference_alpha8": { "max_abs_diff": max_diff, "mean_abs_diff": sum_diff as f64 / (W * H) as f64, "pixels_differing_by_more_than_2": over2, "pixels_lit_gpu": lit },
        })
    }

    pub fn text_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        let specs = [(vk::Format::B8G8R8A8_UNORM, Tiling::Default), (vk::Format::R16G16B16A16_SFLOAT, Tiling::Default)];
        let mut verified: HashMap<u32, Value> = HashMap::new();
        for (format, tiling) in specs {
            let fl = target_label(format, tiling);
            let fl = fl.as_str();
            let Some(target) = self.target_with(format, tiling) else { continue };
            let reference = format == vk::Format::B8G8R8A8_UNORM && tiling == Tiling::Default;
            for page in &self.pages {
                let ppem = page.ppem as u32;
                let mut per_mode: HashMap<&str, (f64, f64, f64, f64)> = HashMap::new();
                for (mode, view) in [("atlas_exact", "exact"), ("atlas_ladder", "ladder"), ("curve", "curve")] {
                    let name = format!("text/{mode}/{ppem}ppem/{fl}");
                    // The ladder path (the design's third text path) is measured on the reference target only.
                    if (mode == "atlas_ladder" && !reference) || !cfg.wants(&name) {
                        continue;
                    }
                    let quad_px = self.count(&target, Frag::Uber, view, &page.range) as f64;
                    let covered_px = self.count(&target, Frag::UberDiscardEmpty, view, &page.range) as f64;
                    let n_glyphs = page.range.count as f64;
                    if reference {
                        self.dump(cfg, &format!("text_{mode}_{ppem}ppem"), Blend::PremulOver, Frag::Uber, view, &page.range, Some((0, 0, 640, 240)));
                    }
                    let verification = if mode == "curve" && reference {
                        Some(verified.entry(ppem).or_insert_with(|| self.verify_curve_page(cfg, page)).clone())
                    } else {
                        None
                    };
                    // Whole page (vertex + fragment), then the same draws with every fragment scissored away.
                    let full = self.layer_sweep(cfg, &target, Blend::PremulOver, Frag::Uber, view, &page.range, quad_px, false);
                    let vertex = self.layer_sweep(cfg, &target, Blend::PremulOver, Frag::Uber, view, &page.range, n_glyphs, true);
                    let t_layer = full.gpu_fit().slope * quad_px; // ns per page layer
                    let t_vertex = vertex.gpu_fit().slope * n_glyphs; // ns per page layer, vertex side only
                    let t_frag = (t_layer - t_vertex).max(0.0);
                    per_mode.insert(mode, (t_layer, t_vertex, quad_px, covered_px));
                    println!(
                        "  {name:<44} page {:7.3} ms  vertex {:6.3} ms  frag {:7.3} ms  | {:6.3} G quad-px/s  {:6.3} G covered-px/s  | {:5.0} glyphs, {:4.0} px/quad",
                        t_layer / 1e6, t_vertex / 1e6, t_frag / 1e6, quad_px / t_frag, covered_px / t_frag, n_glyphs, quad_px / n_glyphs
                    );
                    out.push(json!({
                        "name": name, "group": "text", "mode": mode, "ppem": page.ppem, "format": fl, "load_threads": cfg.load_threads,
                        "glyphs": n_glyphs, "quad_px": quad_px, "covered_px": covered_px,
                        "ns_per_page_layer": t_layer, "ns_per_page_layer_vertex_only": t_vertex, "ns_per_page_layer_fragment": t_frag,
                        "ns_per_quad_px_fragment_only": t_frag / quad_px, "ns_per_covered_px_fragment_only": t_frag / covered_px,
                        "ns_per_quad_px_total": t_layer / quad_px, "ns_per_covered_px_total": t_layer / covered_px,
                        "gpx_per_s_quad_fragment_only": quad_px / t_frag, "gpx_per_s_covered_fragment_only": covered_px / t_frag,
                        "ns_per_glyph_vertex_only": t_vertex / n_glyphs,
                        "verification": verification,
                        "series_full": full.to_json("quad_px"), "series_vertex_only": vertex.to_json("glyphs"),
                    }));
                }
                if let (Some(c), Some(a)) = (per_mode.get("curve"), per_mode.get("atlas_exact")) {
                    let name = format!("text/ratio_curve_to_atlas/{ppem}ppem/{fl}");
                    let ratio_page = c.0 / a.0;
                    let ratio_frag = (c.0 - c.1) / (a.0 - a.1).max(1.0);
                    println!("  {name:<44} curve / exact atlas: whole page {ratio_page:5.2}x, fragment stage only {ratio_frag:5.2}x");
                    out.push(json!({
                        "name": name, "group": "text", "mode": "ratio", "ppem": page.ppem, "format": fl, "load_threads": cfg.load_threads,
                        "ratio_whole_page": ratio_page, "ratio_fragment_stage": ratio_frag,
                        "curve_quad_px": c.2, "atlas_quad_px": a.2,
                    }));
                }
            }
        }
    }

    // ── vertex side ────────────────────────────────────────────────────────────────────────────────────────

    pub fn vertex_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        let format = vk::Format::B8G8R8A8_UNORM;
        let page14 = &self.pages[1];
        let cases: [(&str, &str, Range, bool, &str); 6] = [
            ("vertex/rect_inner_root_style", "exact", self.ranges["vertex_inner"].clone(), true, "prim, inner, root and style loads (four tables) per vertex; fragments scissored away"),
            ("vertex/rect_root_direct", "exact", self.ranges["vertex_root_direct"].clone(), true, "prim, root and style loads (ROOT_DIRECT, as proxies); fragments scissored away"),
            ("vertex/glyph_exact", "exact", page14.range.clone(), true, "glyph prims on the exact path: prim, inner, root, font instance, glyph info, exact base and raster entry (seven loads)"),
            ("vertex/glyph_curve", "curve", page14.range.clone(), true, "glyph prims on the curve path: prim, inner, root, font instance, glyph info"),
            ("vertex/edge", "exact", self.ranges["edges"].clone(), true, "Edge prims: prim, two roots, style; ray-box exits computed per vertex"),
            ("vertex/rect_inner_visible_2x2px", "exact", self.ranges["vertex_inner"].clone(), false, "the same four-table prims drawn as visible 2x2 px quads: adds set-up and one fragment dispatch per quad"),
        ];
        for (name, view, range, scissored, note) in cases {
            if !cfg.wants(name) {
                continue;
            }
            let series = self.layer_sweep(cfg, &self.target(format), Blend::PremulOver, Frag::Uber, view, &range, range.count as f64, scissored);
            let fit = series.gpu_fit();
            let per_ms = 1e6 / fit.slope;
            println!("  {name:<44} {per_ms:10.0} prims/ms  ({:.1} ns per prim; intercept {:.0} us)", fit.slope, fit.intercept / 1e3);
            out.push(json!({
                "name": name, "group": "vertex", "note": note, "load_threads": cfg.load_threads,
                "prims_per_ms": per_ms, "ns_per_prim": fit.slope, "prims_per_draw": range.count,
                "series": series.to_json("prims"),
            }));
        }
    }

    // ── multi-draw indirect ────────────────────────────────────────────────────────────────────────────────

    pub fn mdi_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("mdi/") {
            return;
        }
        let format = vk::Format::B8G8R8A8_UNORM;
        let target = self.target(format);
        let pipe = self.pipeline(format, Blend::PremulOver, Frag::Uber);
        let base = self.ranges["vertex_inner"].first;
        let scissor = Some(Self::empty_scissor());
        let prologue = |cmd: vk::CommandBuffer| self.clear(cmd, &target);
        // Indirect commands: sub-draws of `k` prims each, at non-adjacent arena offsets.
        let write_cmds = |count: u32, k: u32, stride_prims: u32| {
            let cmds: Vec<vk::DrawIndirectCommand> =
                (0..count).map(|i| vk::DrawIndirectCommand { vertex_count: 4, instance_count: k, first_vertex: 0, first_instance: base + i * stride_prims }).collect();
            let bytes: &[u8] = unsafe { std::slice::from_raw_parts(cmds.as_ptr() as *const u8, cmds.len() * 16) };
            self.indirect.write(0, bytes);
        };
        let run = |label: &str, draw_count: u32, k: u32, calls: &[u32], scissored: bool| -> (Series, f64) {
            write_cmds(draw_count, k, if draw_count == 1 { 0 } else { (BLOCK_PRIMS / draw_count).max(k) });
            let body = |cmd: vk::CommandBuffer, n: u32| {
                self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
                self.bind(cmd, pipe, "exact", if scissored { scissor } else { None });
                for _ in 0..n {
                    unsafe { self.gpu.device.cmd_draw_indirect(cmd, self.indirect.buf, 0, draw_count, 16) };
                }
                self.gpu.end_pass(cmd);
            };
            let mut points = Vec::new();
            for &n in calls {
                let samples = self.gpu.time(cfg.warmup, cfg.reps, true, &prologue, &|c| body(c, n));
                points.push(SeriesPoint { n: n as f64, units: n as f64, samples });
            }
            let series = Series { points };
            let slope = series.gpu_fit().slope;
            let _ = label;
            (series, slope)
        };

        // (a) 4,000 sub-draws of 16 prims per call, against one draw of the same 64,000 prims. Several calls
        //     per pass, so that a pass is a few milliseconds of GPU work.
        let calls = [4u32, 8, 12];
        let (s_multi, per_call_multi) = run("4000x16", 4000, 16, &calls, true);
        let (s_single, per_call_single) = run("1x64000", 1, 64_000, &calls, true);
        let per_sub = (per_call_multi - per_call_single) / 3999.0;
        println!(
            "  mdi/4000_subdraws_of_16_prims                call of 4,000 sub-draws {:.3} ms, one draw of the same prims {:.3} ms  → {:.1} ns per sub-draw",
            per_call_multi / 1e6, per_call_single / 1e6, per_sub
        );
        out.push(json!({
            "name": "mdi/4000_subdraws_of_16_prims", "group": "mdi", "load_threads": cfg.load_threads,
            "note": "one vkCmdDrawIndirect with drawCount 4,000 (16 prims each, non-adjacent first instances) against one draw of the same 64,000 prims; fragments scissored away; sweep over the number of such calls in the pass",
            "ns_per_call_4000_subdraws": per_call_multi, "ns_per_call_single_draw": per_call_single,
            "ns_per_subdraw": per_sub,
            "series_multi": s_multi.to_json("calls"), "series_single": s_single.to_json("calls"),
        }));

        // (b) Sub-draw count sweep inside one call at a fixed total of 64,000 prims.
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        let mut detail = Vec::new();
        for &dc in &[500u32, 1000, 2000, 4000, 8000] {
            let k = 64_000 / dc;
            let (s, per_call) = run("sweep", dc, k, &[4, 8], true);
            xs.push(dc as f64);
            ys.push(per_call);
            detail.push(json!({ "draw_count": dc, "prims_per_subdraw": k, "ns_per_call": per_call, "series": s.to_json("calls") }));
        }
        let fit = fit_line(&xs, &ys);
        println!("  mdi/subdraw_count_sweep_64000_prims          {:.1} ns per sub-draw (slope over 500..8,000 sub-draws, r2 {:.4}); {:.3} ms for the prims themselves", fit.slope, fit.r2, fit.intercept / 1e6);
        out.push(json!({
            "name": "mdi/subdraw_count_sweep_64000_prims", "group": "mdi", "load_threads": cfg.load_threads,
            "note": "per-call GPU time against drawCount at a constant 64,000 prims: the slope is the cost of one more sub-draw",
            "ns_per_subdraw": fit.slope, "fit": fit.to_json(), "points": detail,
        }));

        // (c) The same with visible content (Summary-like: 16 small quads per sub-draw), to see the cost in a real pass.
        let (s_vis, per_call_vis) = run("4000x16_visible", 4000, 16, &calls, false);
        let (s_vis1, per_call_vis1) = run("1x64000_visible", 1, 64_000, &calls, false);
        println!(
            "  mdi/4000_subdraws_visible                    {:.3} ms against {:.3} ms as one draw → {:.1} ns per sub-draw",
            per_call_vis / 1e6, per_call_vis1 / 1e6, (per_call_vis - per_call_vis1) / 3999.0
        );
        // Check that the sub-draws really draw: samples passed by one multi-draw call and by the single draw.
        let count_call = |draw_count: u32, k: u32| -> u64 {
            write_cmds(draw_count, k, if draw_count == 1 { 0 } else { (BLOCK_PRIMS / draw_count).max(k) });
            self.gpu.count_samples(&|cmd, begin, end| {
                self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::CLEAR, [0.0; 4])), None, target.extent);
                self.bind(cmd, pipe, "exact", None);
                begin(cmd);
                unsafe { self.gpu.device.cmd_draw_indirect(cmd, self.indirect.buf, 0, draw_count, 16) };
                end(cmd);
                self.gpu.end_pass(cmd);
            })
        };
        let (px_multi, px_single) = (count_call(4000, 16), count_call(1, 64_000));
        out.push(json!({
            "name": "mdi/4000_subdraws_visible", "group": "mdi", "load_threads": cfg.load_threads,
            "samples_passed_multi_draw": px_multi, "samples_passed_single_draw": px_single,
            "note": "as mdi/4000_subdraws_of_16_prims but with the 2x2 px quads rasterised",
            "ns_per_call_4000_subdraws": per_call_vis, "ns_per_call_single_draw": per_call_vis1,
            "ns_per_subdraw": (per_call_vis - per_call_vis1) / 3999.0,
            "series_multi": s_vis.to_json("calls"), "series_single": s_vis1.to_json("calls"),
        }));

        // (d) CPU cost of recording: one multi-draw of 4,000 against 4,000 direct draws.
        let d = &self.gpu.device;
        let mut rec_multi = Vec::new();
        let mut rec_direct = Vec::new();
        write_cmds(4000, 16, BLOCK_PRIMS / 4000);
        for _ in 0..(cfg.reps + cfg.warmup) {
            unsafe {
                let cmd = self.gpu.aux_cmd;
                d.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty()).unwrap();
                d.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default()).unwrap();
                self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
                self.bind(cmd, pipe, "exact", scissor);
                let t0 = std::time::Instant::now();
                d.cmd_draw_indirect(cmd, self.indirect.buf, 0, 4000, 16);
                rec_multi.push(t0.elapsed().as_nanos() as f64);
                let t0 = std::time::Instant::now();
                for i in 0..4000u32 {
                    d.cmd_draw(cmd, 4, 16, 0, base + i * (BLOCK_PRIMS / 4000));
                }
                rec_direct.push(t0.elapsed().as_nanos() as f64);
                self.gpu.end_pass(cmd);
                d.end_command_buffer(cmd).unwrap();
            }
        }
        let (rm, rd) = (summarize(&rec_multi[cfg.warmup..]), summarize(&rec_direct[cfg.warmup..]));
        // GPU time of 4,000 direct draws for comparison.
        let body_direct = |cmd: vk::CommandBuffer, n: u32| {
            self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
            self.bind(cmd, pipe, "exact", scissor);
            for _ in 0..n {
                for i in 0..4000u32 {
                    unsafe { d.cmd_draw(cmd, 4, 16, 0, base + i * (BLOCK_PRIMS / 4000)) };
                }
            }
            self.gpu.end_pass(cmd);
        };
        let s_direct = self.gpu.sweep(cfg, &calls, 1.0, &prologue, &body_direct);
        let per_call_direct = s_direct.gpu_fit().slope;
        println!(
            "  mdi/record_cpu                               record: multi-draw of 4,000 {:.2} us; 4,000 direct draws {:.1} us ({:.0} ns each); GPU for 4,000 direct draws {:.3} ms ({:.1} ns per draw over one draw)",
            rm.median / 1e3, rd.median / 1e3, rd.median / 4000.0, per_call_direct / 1e6, (per_call_direct - per_call_single) / 3999.0
        );
        out.push(json!({
            "name": "mdi/record_cpu_and_direct_draws", "group": "mdi", "load_threads": cfg.load_threads,
            "record_ns_multi_draw_4000": rm.to_json(), "record_ns_4000_direct_draws": rd.to_json(),
            "record_ns_per_direct_draw": rd.median / 4000.0,
            "gpu_ns_per_4000_direct_draws": per_call_direct,
            "gpu_ns_per_direct_draw_over_single": (per_call_direct - per_call_single) / 3999.0,
            "series_direct": s_direct.to_json("calls"),
        }));
    }

    // ── staged table copies ────────────────────────────────────────────────────────────────────────────────

    pub fn copy_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("copy/") {
            return;
        }
        let d = &self.gpu.device;
        let format = vk::Format::B8G8R8A8_UNORM;
        let target = self.target(format);
        let pipe = self.pipeline(format, Blend::PremulOver, Frag::Uber);
        let table_bytes = self.root_count as u64 * 80;
        // (label, regions, bytes per region)
        let shapes: [(&str, u32, u64); 4] =
            [("1_region_80KiB", 1, 80 * 1024), ("8_regions_10KiB", 8, 10 * 1024), ("1_region_640KiB", 1, 640 * 1024), ("8_regions_80KiB", 8, 80 * 1024)];
        // A larger destination for the 640 KiB shapes.
        let big = self.gpu.buffer(1 << 20, vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST);
        for (label, regions, bytes) in shapes {
            let total = regions as u64 * bytes;
            let dst = if total <= table_bytes { self.roots.buf } else { big.buf };
            let dst_size = if total <= table_bytes { table_bytes } else { 1 << 20 };
            // Disjoint destination ranges spread over the table, as dirty slot ranges are.
            let spacing = (dst_size / regions as u64) / 80 * 80;
            let region_list: Vec<vk::BufferCopy> =
                (0..regions as u64).map(|r| vk::BufferCopy { src_offset: r * spacing, dst_offset: r * spacing, size: bytes.min(spacing) }).collect();
            let copy = |cmd: vk::CommandBuffer| unsafe { d.cmd_copy_buffer(cmd, self.staging.buf, dst, &region_list) };

            // (a) Marginal cost: k copy commands back to back, k swept.
            let ks: [u32; 3] = if cfg.quick { [8, 16, 32] } else { [64, 128, 256] };
            let mut points = Vec::new();
            for &k in &ks {
                let samples = self.gpu.time(cfg.warmup, cfg.reps, false, &|_| {}, &|cmd| {
                    for _ in 0..k {
                        copy(cmd);
                    }
                });
                points.push(SeriesPoint { n: k as f64, units: k as f64, samples });
            }
            let marginal = Series { points };
            let m_fit = marginal.gpu_fit();

            // (b) As in a frame: one copy command at the head of the command buffer, then a small pass.
            //     Timed three ways: the copy alone, the pass alone, and copy + pass.
            let pass = |cmd: vk::CommandBuffer| {
                self.gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
                self.bind(cmd, pipe, "exact", None);
                self.draw(cmd, &self.ranges["cards_solid"]);
                self.gpu.end_pass(cmd);
            };
            let alone = self.gpu.time(cfg.warmup, cfg.reps, false, &|_| {}, &|cmd| copy(cmd));
            let pass_only = self.gpu.time(cfg.warmup, cfg.reps, false, &|_| {}, &|cmd| pass(cmd));
            let both = self.gpu.time(cfg.warmup, cfg.reps, false, &|_| {}, &|cmd| {
                copy(cmd);
                pass(cmd);
            });
            // Seven tables, as a frame that touched every mutable table would issue.
            let seven = self.gpu.time(cfg.warmup, cfg.reps, false, &|_| {}, &|cmd| {
                for _ in 0..7 {
                    copy(cmd);
                }
                pass(cmd);
            });
            let (a, p, b, s7) = (summarize(&alone.gpu_ns), summarize(&pass_only.gpu_ns), summarize(&both.gpu_ns), summarize(&seven.gpu_ns));
            let (aw, pw, bw) = (summarize(&alone.wall_ns), summarize(&pass_only.wall_ns), summarize(&both.wall_ns));

            // CPU time to record the command.
            let mut rec = Vec::new();
            for _ in 0..(cfg.reps + cfg.warmup) {
                unsafe {
                    let cmd = self.gpu.aux_cmd;
                    d.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty()).unwrap();
                    d.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default()).unwrap();
                    let t0 = std::time::Instant::now();
                    copy(cmd);
                    rec.push(t0.elapsed().as_nanos() as f64);
                    d.end_command_buffer(cmd).unwrap();
                }
            }
            let r = summarize(&rec[cfg.warmup..]);
            println!(
                "  copy/{label:<18} marginal {:7.2} us per command | alone {:7.2} us (p95 {:7.2}) | copy+pass − pass {:7.2} us | 7 copies + pass − pass {:7.2} us | record {:5.2} us | wall: copy+pass − pass {:7.2} us",
                m_fit.slope / 1e3, a.median / 1e3, a.p95 / 1e3, (b.median - p.median) / 1e3, (s7.median - p.median) / 1e3, r.median / 1e3, (bw.median - pw.median) / 1e3
            );
            out.push(json!({
                "name": format!("copy/{label}"), "group": "copy", "load_threads": cfg.load_threads,
                "regions": regions, "bytes_per_region": bytes.min(spacing), "total_bytes": regions as u64 * bytes.min(spacing),
                "note": "vkCmdCopyBuffer from a host-visible staging buffer into a storage buffer",
                "gpu_ns_marginal_per_command": m_fit.slope, "marginal_fit": m_fit.to_json(),
                "gpu_ns_single_command_alone": a.to_json(),
                "gpu_ns_pass_only": p.to_json(), "gpu_ns_copy_then_pass": b.to_json(), "gpu_ns_seven_copies_then_pass": s7.to_json(),
                "gpu_ns_added_to_frame_by_one_copy": b.median - p.median,
                "gpu_ns_added_to_frame_by_seven_copies": s7.median - p.median,
                "wall_ns_single_command_alone": aw.to_json(), "wall_ns_pass_only": pw.to_json(), "wall_ns_copy_then_pass": bw.to_json(),
                "wall_ns_added_to_frame_by_one_copy": bw.median - pw.median,
                "record_cpu_ns": r.to_json(),
                "series_marginal": marginal.to_json("copy_commands"),
            }));
        }
        // CPU side of the staged flush: memcpy into the mapped staging buffer (beyond the mirrored root table).
        let src = vec![0x5Au8; 640 * 1024];
        let scratch = 4u64 << 20;
        let mut t = Vec::new();
        for _ in 0..200 {
            let t0 = std::time::Instant::now();
            self.staging.write(scratch, &src[..80 * 1024]);
            t.push(t0.elapsed().as_nanos() as f64);
        }
        let mut t2 = Vec::new();
        for _ in 0..200 {
            let t0 = std::time::Instant::now();
            self.staging.write(scratch, &src[..]);
            t2.push(t0.elapsed().as_nanos() as f64);
        }
        let (s80, s640) = (summarize(&t[20..]), summarize(&t2[20..]));
        println!("  copy/memcpy_to_staging     80 KiB {:.2} us, 640 KiB {:.2} us ({:.1} GB/s)", s80.median / 1e3, s640.median / 1e3, 640.0 * 1024.0 / s640.median);
        out.push(json!({
            "name": "copy/memcpy_to_staging", "group": "copy", "load_threads": cfg.load_threads,
            "ns_80KiB": s80.to_json(), "ns_640KiB": s640.to_json(), "gigabytes_per_s_640KiB": 640.0 * 1024.0 / s640.median,
        }));
        self.gpu.destroy_buffer(big);
    }

    // ── the same pass at 60 Hz with idle gaps ──────────────────────────────────────────────────────────────

    /// A frame's worth of work submitted once per 16.67 ms, the way a compositor runs, instead of back to back.
    /// The GPU's clock is governed by its load, so a pass can take longer when the GPU is mostly idle. This
    /// measures by how much, with a blocking fence wait and with polling only (no wait system call).
    pub fn pacing_tests(&self, cfg: &Cfg, out: &mut Vec<Value>) {
        if !cfg.wants_group("pacing/") {
            return;
        }
        let gpu = self.gpu;
        let format = vk::Format::B8G8R8A8_UNORM;
        let target = self.target(format);
        let pipe = self.pipeline(format, Blend::PremulOver, Frag::Uber);
        let range = self.ranges["cards_solid"].clone();
        let prologue = |cmd: vk::CommandBuffer| self.clear(cmd, &target);
        let body = |cmd: vk::CommandBuffer, layers: u32| {
            gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
            self.bind(cmd, pipe, "exact", None);
            for _ in 0..layers {
                self.draw(cmd, &range);
            }
            gpu.end_pass(cmd);
        };
        // Per-layer time back to back, to size the frames. Bounded on both sides: a noisy estimate must never
        // turn into a pass of thousands of layers (a pass that long would be taken for a hung GPU).
        let t8 = summarize(&gpu.time(4, 12, false, &prologue, &|c| body(c, 8)).gpu_ns).median;
        let t24 = summarize(&gpu.time(4, 12, false, &prologue, &|c| body(c, 24)).gpu_ns).median;
        let per_layer = ((t24 - t8) / 16.0).clamp(40_000.0, 4_000_000.0);
        // A frame with the mix of an ordinary flat view, to check that unit costs add up and to see a realistic
        // frame at 60 Hz: background grid, one opaque full-screen surface (a program window), 80 rounded cards
        // with borders, the shadows of 42 cards, and a full page of 14 ppem text from the exact atlas.
        let grid_pipe = self.grid_pipeline(format, Blend::Opaque);
        let opaque_pipe = self.pipeline(format, Blend::Opaque, Frag::Uber);
        let (r_surface, r_cards, r_shadows, r_text) =
            (self.ranges["surface_opaque"].clone(), self.ranges["cards_round"].clone(), self.ranges["shadows"].clone(), self.pages[1].range.clone());
        let synthetic = |cmd: vk::CommandBuffer| {
            gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
            self.bind(cmd, grid_pipe, "exact", None);
            unsafe { gpu.device.cmd_draw(cmd, 3, 1, 0, 0) };
            self.bind(cmd, opaque_pipe, "exact", None);
            self.draw(cmd, &r_surface);
            self.bind(cmd, pipe, "exact", None);
            self.draw(cmd, &r_shadows);
            self.draw(cmd, &r_cards);
            self.draw(cmd, &r_text);
            gpu.end_pass(cmd);
        };
        // (frame time aimed at in ms, or None for the synthetic frame)
        for kind in [Some(1.0f64), Some(2.0), Some(3.0), Some(5.0), Some(9.0), None] {
            let layers = kind.map(|ms| ((ms * 1e6 / per_layer).round() as u32).clamp(1, 240)).unwrap_or(0);
            let frame = |c: vk::CommandBuffer| match kind {
                Some(_) => body(c, layers),
                None => synthetic(c),
            };
            let (name, content) = match kind {
                Some(ms) => (format!("pacing/rect_fill_{ms}ms_frame"), "layers of 80 solid cards".to_string()),
                None => (
                    "pacing/synthetic_frame".to_string(),
                    "grid (opaque) + one opaque 1080p surface + shadows of 42 cards + 80 rounded cards with borders + a 1080p page of 14 ppem exact-atlas text".to_string(),
                ),
            };
            if !cfg.wants(&name) {
                continue;
            }
            // The blocking fence wait is kept for two frames, to show that it makes no difference to the GPU clock.
            let both_modes = kind.is_none() || kind == Some(3.0);
            let mut row = gpu.pace(cfg, &name, &content, both_modes, &prologue, &frame);
            row["layers"] = json!(layers);
            row["synthetic"] = json!(kind.is_none());
            row["kind"] = json!(if kind.is_none() { "synthetic" } else { "cards" });
            out.push(row);
        }
        // One 1080p page of 14 ppem text, from the exact atlas and from curves.
        for (mode, view) in [("atlas_exact", "exact"), ("curve", "curve")] {
            let name = format!("pacing/text_page_{mode}_14ppem");
            if !cfg.wants(&name) {
                continue;
            }
            let frame = |cmd: vk::CommandBuffer| {
                gpu.begin_pass(cmd, Some((&target, vk::AttachmentLoadOp::LOAD, [0.0; 4])), None, target.extent);
                self.bind(cmd, pipe, view, None);
                self.draw(cmd, &r_text);
                gpu.end_pass(cmd);
            };
            let mut row = gpu.pace(cfg, &name, &format!("one 1080p page of 14 ppem text, {mode} path ({} glyphs)", r_text.count), false, &prologue, &frame);
            row["kind"] = json!("text_page");
            out.push(row);
        }
    }

    pub fn describe(&self) -> Value {
        let pages: Vec<Value> = self
            .pages
            .iter()
            .map(|p| json!({ "ppem": p.ppem, "glyphs": p.glyphs.len(), "font_inst": p.font_inst }))
            .collect();
        let curves_per_glyph: Vec<usize> = self.glyphs.outlines.iter().map(|o| o.curve_count()).collect();
        let total_curves: usize = curves_per_glyph.iter().sum();
        json!({
            "font": self.font.path,
            "font_has_truetype_instructions": self.font.has_tt_instructions(),
            "distinct_glyphs": self.glyphs.gids.len(),
            "curve_strip_entries": self.glyphs.curves.len(),
            "band_words": self.glyphs.bands.len(),
            "curves_total": total_curves,
            "curves_per_glyph_mean": total_curves as f64 / curves_per_glyph.len().max(1) as f64,
            "curves_per_glyph_max": curves_per_glyph.iter().max(),
            "max_bands_per_axis": self.glyphs.max_bands,
            "pages": pages,
            "engine_function_sizes_in_naga_expressions": self.fragment_ops,
        })
    }
}

/// Deterministic test image: gradients, a fine checker and noise, so that neither the sampler nor any
/// lossless render-target compression sees a trivial surface. Premultiplied when `translucent`.
fn surface_pixels(w: u32, h: u32, translucent: bool) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let mut seed = 0x1234_5678u32;
    for y in 0..h {
        for x in 0..w {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = ((seed >> 24) & 0x1F) as f32 / 255.0;
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;
            let checker = if ((x / 3) + (y / 3)) % 2 == 0 { 0.08 } else { 0.0 };
            let r = (0.15 + 0.6 * fx + checker + noise).min(1.0);
            let g = (0.2 + 0.5 * fy + noise).min(1.0);
            let b = (0.35 + 0.3 * (1.0 - fx) + checker).min(1.0);
            let a = if translucent { 0.35 + 0.5 * ((x / 64 + y / 64) % 3) as f32 / 2.0 * 0.6 } else { 1.0 };
            let i = ((y * w + x) * 4) as usize;
            out[i] = (r * a * 255.0) as u8;
            out[i + 1] = (g * a * 255.0) as u8;
            out[i + 2] = (b * a * 255.0) as u8;
            out[i + 3] = (a * 255.0) as u8;
        }
    }
    out
}
