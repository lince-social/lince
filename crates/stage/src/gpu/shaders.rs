//! Shader translation: WGSL → SPIR-V with `naga`, off the frame path (design: `02` §4, G6).
//!
//! The WGSL sources are compiled into the binary; translation runs once at start-up on the Prep
//! thread, together with pipeline creation. Besides translating, this module checks that the
//! WGSL structs have exactly the sizes of their `#[repr(C)]` mirrors in `scene::types`.

use super::{GpuError, GpuResult};
use crate::scene::types as t;
use naga::back::spv;
use naga::valid::{Capabilities, ValidationFlags, Validator};

pub const PRIM_WGSL: &str = include_str!("../../shaders/prim.wgsl");
pub const GRID_WGSL: &str = include_str!("../../shaders/grid.wgsl");
pub const BLIT_WGSL: &str = include_str!("../../shaders/blit.wgsl");

/// Classes of prims a flat pipeline may be specialised to (`PRIM_CLASS` in `prim.wgsl`, DR-30).
pub mod prim_class {
    /// Every prim: the ubershader.
    pub const ALL: u32 = 0;
    /// The edge stream's arrows.
    pub const EDGES: u32 = 1;
    /// The proxy stream's boxes.
    pub const RECTS: u32 = 2;
}

/// The ubershader for flat views (`spatial == false`) or for spatial ones: `prim.wgsl` with its
/// `SPATIAL` constant set (C5: "a pipeline specialisation"), for every prim.
pub fn prim_source(spatial: bool) -> String {
    prim_source_for(spatial, prim_class::ALL)
}

/// `prim.wgsl` with its `SPATIAL` and `PRIM_CLASS` constants set, as this run translates it: with
/// the gradient kind spliced in when the gate of unvalidated GPU paths is open (render's DR-89,
/// `super::gradient`), else exactly the file.
pub fn prim_source_for(spatial: bool, class: u32) -> String {
    super::gradient::applied(preview_lines(prim_source_for_file(spatial, class)))
}

/// The store miniatures' minimum line width (`PREVIEW_LINES` in `prim.wgsl`) switched on while its
/// gate allows it (render's DR-89); the source as it is otherwise.
fn preview_lines(src: String) -> String {
    let src = if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PREVIEW_LINES) {
        src.replacen(
            "const PREVIEW_LINES: bool = false;",
            "const PREVIEW_LINES: bool = true;",
            1,
        )
    } else {
        src
    };
    let src = if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PREVIEW_TEXT) {
        src.replacen(
            "const PREVIEW_TEXT: bool = false;",
            "const PREVIEW_TEXT: bool = true;",
            1,
        )
    } else {
        src
    };
    if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::CLIP_CHAIN) {
        src.replacen(
            "const CLIP_CHAIN: bool = false;",
            "const CLIP_CHAIN: bool = true;",
            1,
        )
    } else {
        src
    }
}

/// `prim.wgsl` as it is in the file, with its `SPATIAL` and `PRIM_CLASS` constants set.
pub fn prim_source_for_file(spatial: bool, class: u32) -> String {
    let weight = lince_wire::unvalidated::allows(lince_wire::unvalidated::path::GLYPH_WEIGHT);
    PRIM_WGSL.replacen("enable wgpu_binding_array;", &format!("enable wgpu_binding_array;\nconst SPATIAL: bool = {spatial};\nconst PRIM_CLASS: u32 = {class}u;\nconst GLYPH_WEIGHT: bool = {weight};"), 1)
}

/// SPIR-V of the pipelines the first frame needs: the flat ubershader and the background. The
/// rest ([`LateShaders`]) is translated by the late Prep step while the first frames are drawn.
#[derive(Clone, Debug)]
pub struct ShaderSet {
    pub prim_vs: Vec<u32>,
    pub prim_fs: Vec<u32>,
    pub grid_vs: Vec<u32>,
    pub grid_fs: Vec<u32>,
}

/// SPIR-V of the pipelines no first frame needs: spatial views, world layers, blits, and the flat
/// ubershader specialised to the edge stream and to the proxy stream (DR-30; until they exist the
/// general one draws those too).
#[derive(Clone, Debug)]
pub struct LateShaders {
    /// The ubershader of spatial views.
    pub spatial_vs: Vec<u32>,
    pub spatial_fs: Vec<u32>,
    pub edges_vs: Vec<u32>,
    pub edges_fs: Vec<u32>,
    pub rects_vs: Vec<u32>,
    pub rects_fs: Vec<u32>,
    /// WorldBlit and OverBlit.
    pub blit_vs: Vec<u32>,
    pub blit_fs: Vec<u32>,
    /// The World workstream's passes (`lince_world::shaders`); `None` when not asked for.
    pub world: Option<super::world::WorldShaders>,
}

/// A parsed and validated module.
#[derive(Debug)]
pub struct Checked {
    pub module: naga::Module,
    pub info: naga::valid::ModuleInfo,
}

/// Capabilities the engine's own shaders use.
fn capabilities() -> Capabilities {
    Capabilities::STORAGE_BUFFER_BINDING_ARRAY
        | Capabilities::STORAGE_BUFFER_BINDING_ARRAY_NON_UNIFORM_INDEXING
        | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
        | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING
        | Capabilities::IMMEDIATES
}

/// Parses and validates WGSL. Errors carry the source excerpt.
pub fn check(source: &str, name: &str) -> GpuResult<Checked> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| GpuError::Shader(e.emit_to_string_with_path(source, name)))?;
    let info = Validator::new(ValidationFlags::all(), capabilities())
        .validate(&module)
        .map_err(|e| GpuError::Shader(e.emit_to_string_with_path(source, name)))?;
    Ok(Checked { module, info })
}

/// Writes one entry point as SPIR-V 1.5 (Vulkan 1.2+), Vulkan clip space (no Y flip: the
/// shaders compute device coordinates with y down).
pub fn to_spirv(checked: &Checked, stage: naga::ShaderStage, entry: &str) -> GpuResult<Vec<u32>> {
    let mut options = spv::Options {
        lang_version: (1, 5),
        flags: spv::WriterFlags::LABEL_VARYINGS | spv::WriterFlags::CLAMP_FRAG_DEPTH,
        bounds_check_policies: naga::proc::BoundsCheckPolicies {
            index: naga::proc::BoundsCheckPolicy::Restrict,
            buffer: naga::proc::BoundsCheckPolicy::Restrict,
            image_load: naga::proc::BoundsCheckPolicy::Restrict,
            binding_array: naga::proc::BoundsCheckPolicy::Restrict,
        },
        ..Default::default()
    };
    options.fake_missing_bindings = true;
    let pipeline = spv::PipelineOptions {
        shader_stage: stage,
        entry_point: entry.to_owned(),
    };
    spv::write_vec(&checked.module, &checked.info, &options, Some(&pipeline))
        .map_err(|e| GpuError::Shader(format!("{entry}: {e}")))
}

fn struct_span(module: &naga::Module, name: &str) -> Option<u32> {
    module
        .types
        .iter()
        .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
            (Some(n), naga::TypeInner::Struct { span, .. }) if n == name => Some(*span),
            _ => None,
        })
}

fn member_offset(module: &naga::Module, strukt: &str, member: &str) -> Option<u32> {
    module
        .types
        .iter()
        .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
            (Some(n), naga::TypeInner::Struct { members, .. }) if n == strukt => members
                .iter()
                .find(|m| m.name.as_deref() == Some(member))
                .map(|m| m.offset),
            _ => None,
        })
}

/// Asserts that WGSL and Rust agree on every shared layout.
pub fn check_layouts(prim: &naga::Module, grid: &naga::Module) -> GpuResult<()> {
    let sizes: [(&str, usize); 9] = [
        ("Prim", size_of::<t::Prim>()),
        ("RootGpu", size_of::<t::RootGpu>()),
        ("InnerGpu", size_of::<t::InnerGpu>()),
        ("ClipGpu", size_of::<t::ClipGpu>()),
        ("Style", size_of::<t::Style>()),
        ("SurfaceGpu", size_of::<t::SurfaceGpu>()),
        ("FontInstGpu", size_of::<t::FontInstGpu>()),
        ("GlyphInfo", size_of::<t::GlyphInfo>()),
        ("RasterEntry", size_of::<t::RasterEntry>()),
    ];
    for (name, want) in sizes {
        match struct_span(prim, name) {
            Some(span) if span as usize == want => {}
            got => {
                return Err(GpuError::Shader(format!(
                    "layout of {name}: WGSL {got:?} bytes, Rust {want}"
                )));
            }
        }
    }
    let offsets: [(&str, &str, usize); 10] = [
        ("ViewGpu", "flags", 12),
        ("ViewGpu", "off", 16),
        ("ViewGpu", "rel_to_clip", 32),
        ("ViewGpu", "viewport", 96),
        ("ViewGpu", "px_per_unit", 112),
        ("ViewGpu", "exact_ctx", 120),
        ("ViewGpu", "root_base", 128),
        ("ViewGpu", "label_ctx", 132),
        ("ViewGpu", "text_mode", 136),
        ("ViewGpu", "world_scale", 140),
    ];
    for (s, m, want) in offsets {
        match member_offset(prim, s, m) {
            Some(off) if off as usize == want => {}
            got => {
                return Err(GpuError::Shader(format!(
                    "offset of {s}.{m}: WGSL {got:?}, Rust {want}"
                )));
            }
        }
    }
    match struct_span(prim, "ViewGpu") {
        Some(span) if span as usize <= size_of::<t::ViewGpu>() => {}
        got => {
            return Err(GpuError::Shader(format!(
                "ViewGpu: WGSL {got:?} bytes exceed the 256-byte uniform"
            )));
        }
    }
    match struct_span(grid, "GridParams") {
        Some(span) if span as usize == size_of::<super::frame::GridParams>() => {}
        got => {
            return Err(GpuError::Shader(format!(
                "GridParams: WGSL {got:?} bytes, Rust {}",
                size_of::<super::frame::GridParams>()
            )));
        }
    }
    Ok(())
}

/// What the first frame's SPIR-V depends on: the sources, naga's version and the Rust mirrors'
/// sizes (`check_layouts` compares them), so a cached translation is one that passed the check.
fn first_frame_key() -> u64 {
    let mut bytes = Vec::with_capacity(PRIM_WGSL.len() + GRID_WGSL.len() + 64);
    bytes.extend_from_slice(PRIM_WGSL.as_bytes());
    bytes.extend_from_slice(GRID_WGSL.as_bytes());
    if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PREVIEW_LINES) {
        bytes.extend_from_slice(b"preview-lines");
    }
    if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PREVIEW_TEXT) {
        bytes.extend_from_slice(b"preview-text");
    }
    if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::CLIP_CHAIN) {
        bytes.extend_from_slice(b"clip-chain");
    }
    bytes.extend_from_slice(b"naga =30.0.2");
    if super::gradient::drawn() {
        bytes.extend_from_slice(b"gradient");
    }
    if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::GLYPH_WEIGHT) {
        bytes.extend_from_slice(b"glyph-weight");
    }
    for size in [
        size_of::<t::Prim>(),
        size_of::<t::Style>(),
        size_of::<t::ViewGpu>(),
        size_of::<t::RootGpu>(),
        size_of::<t::InnerGpu>(),
        size_of::<t::ClipGpu>(),
        size_of::<t::GlyphInfo>(),
        size_of::<t::FontInstGpu>(),
        size_of::<t::SurfaceGpu>(),
    ] {
        bytes.extend_from_slice(&(size as u64).to_le_bytes());
    }
    super::cache_file::fnv1a(&bytes)
}

/// Magic of the first frame's SPIR-V cache file.
const SPIRV_MAGIC: &[u8; 8] = b"LNCSTSP1";

/// The first frame's SPIR-V: four arrays of words, each its length first, after a magic and the
/// key; then the sum of all of it.
fn encode_spirv(key: u64, set: &ShaderSet) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(SPIRV_MAGIC);
    out.extend_from_slice(&key.to_le_bytes());
    for words in [&set.prim_vs, &set.prim_fs, &set.grid_vs, &set.grid_fs] {
        out.extend_from_slice(&(words.len() as u32).to_le_bytes());
        for w in words.iter() {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    let sum = super::cache_file::fnv1a(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// The first frame's SPIR-V of a file written for `key`, when its sum and shape hold.
fn decode_spirv(file: &[u8], key: u64) -> Option<ShaderSet> {
    let body = file.len().checked_sub(8).map(|n| &file[..n])?;
    if file.len() < 24
        || &file[..8] != SPIRV_MAGIC
        || u64::from_le_bytes(file[8..16].try_into().ok()?) != key
        || u64::from_le_bytes(file[body.len()..].try_into().ok()?) != super::cache_file::fnv1a(body)
    {
        return None;
    }
    let mut at = 16;
    let mut next = || -> Option<Vec<u32>> {
        let n = u32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?) as usize;
        at += 4;
        let bytes = body.get(at..at.checked_add(n.checked_mul(4)?)?)?;
        at += n * 4;
        let words: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect();
        (words.first() == Some(&0x0723_0203)).then_some(words)
    };
    let set = ShaderSet {
        prim_vs: next()?,
        prim_fs: next()?,
        grid_vs: next()?,
        grid_fs: next()?,
    };
    (at == body.len()).then_some(set)
}

/// Translates the shaders of the first frame, or reads them from their cache file (render's
/// DR-74: naga took about 7 ms of every start). Runs on the Prep thread, before the first frame;
/// `LINCE_STAGE_SHADER_CACHE=off` always translates.
pub fn translate_first_frame() -> GpuResult<ShaderSet> {
    let t0 = std::time::Instant::now();
    let key = first_frame_key();
    let path = std::env::var_os("LINCE_STAGE_SHADER_CACHE")
        .filter(|v| v == "off")
        .map_or_else(
            || {
                super::cache_file::cache_dir(None)
                    .map(|d| d.join(format!("stage-shaders-{key:016x}.bin")))
            },
            |_| None,
        );
    if let Some(set) = path
        .as_ref()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|f| decode_spirv(&f, key))
    {
        super::cache::STARTUP
            .shaders_cached
            .store(1, std::sync::atomic::Ordering::Relaxed);
        super::cache::STARTUP.translate_ns.store(
            t0.elapsed().as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        return Ok(set);
    }
    let set = translate_first_frame_uncached()?;
    if let Some(p) = &path {
        let _ = super::cache_file::write_atomically(p, &encode_spirv(key, &set));
    }
    super::cache::STARTUP.translate_ns.store(
        t0.elapsed().as_nanos() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
    Ok(set)
}

/// Translates the shaders of the first frame with naga.
fn translate_first_frame_uncached() -> GpuResult<ShaderSet> {
    let prim = check(&prim_source(false), "prim.wgsl")?;
    let grid = check(GRID_WGSL, "grid.wgsl")?;
    check_layouts(&prim.module, &grid.module)?;
    let set = ShaderSet {
        prim_vs: to_spirv(&prim, naga::ShaderStage::Vertex, "vs_main")?,
        prim_fs: to_spirv(&prim, naga::ShaderStage::Fragment, "fs_main")?,
        grid_vs: to_spirv(&grid, naga::ShaderStage::Vertex, "vs_main")?,
        grid_fs: to_spirv(&grid, naga::ShaderStage::Fragment, "fs_main")?,
    };
    Ok(set)
}

/// Translates the shaders no first frame needs. Runs on the late Prep step.
pub fn translate_late() -> GpuResult<LateShaders> {
    translate_late_for(true, true, true)
}

/// The late SPIR-V a step needs (render's DR-82): the flat ubershader's edge and rect
/// specialisations (`flat`), the spatial ubershader and the blit (`spatial`), the World's passes
/// (`world`). What is not asked for is left empty.
pub fn translate_late_for(flat: bool, spatial: bool, world: bool) -> GpuResult<LateShaders> {
    let pair = |src: &str, what: &str| -> GpuResult<(Vec<u32>, Vec<u32>)> {
        let m = check(src, what)?;
        Ok((
            to_spirv(&m, naga::ShaderStage::Vertex, "vs_main")?,
            to_spirv(&m, naga::ShaderStage::Fragment, "fs_main")?,
        ))
    };
    let none = || (Vec::new(), Vec::new());
    let (edges_vs, edges_fs) = if flat {
        pair(
            &prim_source_for(false, prim_class::EDGES),
            "prim.wgsl (edges)",
        )?
    } else {
        none()
    };
    let (rects_vs, rects_fs) = if flat {
        pair(
            &prim_source_for(false, prim_class::RECTS),
            "prim.wgsl (rects)",
        )?
    } else {
        none()
    };
    let (spatial_vs, spatial_fs) = if spatial {
        pair(&prim_source(true), "prim.wgsl (spatial)")?
    } else {
        none()
    };
    let (blit_vs, blit_fs) = if spatial {
        pair(BLIT_WGSL, "blit.wgsl")?
    } else {
        none()
    };
    let world = if world {
        Some(super::world::translate_world()?)
    } else {
        None
    };
    Ok(LateShaders {
        spatial_vs,
        spatial_fs,
        edges_vs,
        edges_fs,
        rects_vs,
        rects_fs,
        blit_vs,
        blit_fs,
        world,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_frames_spirv_round_trips_its_cache_file() {
        let set = translate_first_frame_uncached().unwrap_or_else(|e| panic!("{e}"));
        let key = first_frame_key();
        let file = encode_spirv(key, &set);
        let back = decode_spirv(&file, key).expect("decoded");
        assert_eq!(
            (back.prim_vs, back.prim_fs, back.grid_vs, back.grid_fs),
            (
                set.prim_vs.clone(),
                set.prim_fs.clone(),
                set.grid_vs.clone(),
                set.grid_fs.clone()
            )
        );
        assert!(
            decode_spirv(&file, key ^ 1).is_none(),
            "another source's file"
        );
        let mut damaged = file.clone();
        damaged[40] ^= 1;
        assert!(decode_spirv(&damaged, key).is_none(), "a damaged file");
        assert!(
            decode_spirv(&file[..file.len() - 9], key).is_none(),
            "a truncated file"
        );
        assert!(decode_spirv(&[], key).is_none());
    }

    #[test]
    fn shaders_translate_and_layouts_agree() {
        let set = translate_first_frame().unwrap_or_else(|e| panic!("{e}"));
        let late = translate_late().unwrap_or_else(|e| panic!("{e}"));
        for words in [
            &set.prim_vs,
            &set.prim_fs,
            &late.spatial_vs,
            &late.spatial_fs,
            &set.grid_vs,
            &set.grid_fs,
            &late.blit_vs,
            &late.blit_fs,
            &late.edges_vs,
            &late.edges_fs,
            &late.rects_vs,
            &late.rects_fs,
        ] {
            assert_eq!(words[0], 0x0723_0203, "SPIR-V magic");
            assert!(words.len() > 50);
        }
    }

    #[test]
    fn store_miniatures_raise_a_coloured_zero_width_border_to_the_minimum() {
        let src = prim_source_for(false, prim_class::ALL);
        assert!(
            src.contains("const PREVIEW_LINES: bool = true;"),
            "preview-lines is validated"
        );
        let rule = src
            .find("if PREVIEW_LINES && (view.flags & VF_PREVIEW_LINES) != 0u {")
            .expect("the miniature's rule");
        let body = &src[rule..];
        let body = &body[..body.find("\n            }\n").expect("the rule's end")];
        assert!(
            body.contains("all(style.border == vec4<f32>(0.0)) && (style.colour2 >> 24u) != 0u"),
            "a zero-width border with a colour"
        );
        assert!(
            body.contains("style.border > vec4<f32>(0.0) | vec4<bool>(bare)"),
            "and every border with a width, as before"
        );
    }

    #[test]
    fn shader_constants_match_rust() {
        let src = PRIM_WGSL;
        assert!(src.contains(&format!("binding_array<PrimBlock, {}>", t::MAX_BLOCKS)));
        assert!(src.contains(&format!(
            "const MAX_FONT_INST: u32 = {}u;",
            t::MAX_FONT_INST
        )));
        assert!(src.contains(&format!("ii >> {}u", t::BLOCK_SHIFT)));
        assert!(src.contains(&format!("0x{:X}u", t::BLOCK_PRIMS - 1)));
        assert!(src.contains(&format!(
            "binding_array<texture_2d<f32>, {}>",
            super::super::textures::MAX_TEXTURES
        )));
        assert!(src.contains(&format!(
            "const SURF_SRGB: u32 = {}u;",
            t::surface_flags::SRGB
        )));
        assert!(src.contains(&format!(
            "const SURF_OPAQUE: u32 = {}u;",
            t::surface_flags::OPAQUE
        )));
        assert!(src.contains(&format!(
            "const EDGE_STRIP_FIRST: u32 = {}u;",
            t::EDGE_STRIP_FIRST
        )));
        assert!(src.contains(&format!(
            "const CLASS_FIRST_RECTS: u32 = {}u;",
            t::CLASS_FIRST_RECTS
        )));
        assert!(src.contains(&format!(
            "const RING_STRIP_FIRST: u32 = {}u;",
            t::RING_STRIP_FIRST
        )));
        assert!(src.contains(&format!(
            "const PREVIEW_MIN_PPEM: f32 = {:.1};",
            crate::text::exact::PREVIEW_MIN_PPEM
        )));
        assert!(src.contains(&format!("const CLASS_EDGES: u32 = {}u;", prim_class::EDGES)));
        assert!(src.contains(&format!("const CLASS_RECTS: u32 = {}u;", prim_class::RECTS)));
        let kinds = [
            ("RECT", t::Kind::Rect),
            ("SHADOW", t::Kind::Shadow),
            ("GLYPH", t::Kind::Glyph),
            ("IMAGE", t::Kind::Image),
            ("SURFACE", t::Kind::Surface),
            ("LINE", t::Kind::Line),
            ("EDGE", t::Kind::Edge),
            ("PICKER_HSV", t::Kind::PickerHsv),
            ("PICKER_HUE", t::Kind::PickerHue),
            ("SCRIM", t::Kind::Scrim),
        ];
        for (name, kind) in kinds {
            assert!(
                src.contains(&format!("const KIND_{name}: u32 = {}u;", kind as u32)),
                "KIND_{name}"
            );
        }
        let flags = [
            ("RF_VIEW_FRACTION", t::root_flags::SPACE_VIEW_FRACTION),
            ("RF_HIDDEN", t::root_flags::HIDDEN),
            ("RF_CAPTURE_OK", t::root_flags::CAPTURE_OK),
            ("RF_SCALED", t::root_flags::SCALED),
            ("RF_ROTATED", t::root_flags::ROTATED),
            ("RF_PROJECTIVE", t::root_flags::PROJECTIVE),
            ("RF_GLIDE", t::root_flags::GLIDE),
            ("RF_SCALING", t::root_flags::SCALING),
            ("IF_SCREEN_SIZED", t::inner_flags::SCREEN_SIZED),
            ("VF_AXIS_ALIGNED", t::view_flags::AXIS_ALIGNED),
            ("VF_CAPTURE", t::view_flags::CAPTURE),
            ("VF_SCALING", t::view_flags::SCALING),
            ("VF_MOVING", t::view_flags::MOVING),
            ("VF_NO_SHADOW", t::view_flags::NO_SHADOW),
            ("VF_PREVIEW_LINES", t::view_flags::PREVIEW_LINES),
            ("VF_PREVIEW_TEXT", t::view_flags::PREVIEW_TEXT),
            ("PF_ROOT_DIRECT", t::prim_flags::ROOT_DIRECT),
            ("PF_ARROW_A", t::prim_flags::ARROW_A),
            ("PF_ARROW_B", t::prim_flags::ARROW_B),
            ("PF_SCREEN_SIZED", t::stage_prim_flags::SCREEN_SIZED),
            (
                "PF_ROOT_SCREEN",
                t::prim_flags::ROOT_DIRECT | t::stage_prim_flags::SCREEN_SIZED,
            ),
        ];
        for (name, value) in flags {
            assert!(
                src.contains(&format!("const {name}: u32 = {value}u;")),
                "{name}"
            );
        }
    }
}
