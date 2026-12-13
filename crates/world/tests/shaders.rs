//! Every world shader parses, validates and translates to SPIR-V with naga at the Stage's version
//! and options; every WGSL struct has the size and member offsets of its Rust twin; and every
//! pass's binding list is exactly what its entry points use.

use lince_world::{gpu, shaders};
use naga::back::spv;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use std::collections::BTreeSet;
use std::mem::{offset_of, size_of};

/// The capabilities the Stage enables (`crates/stage/src/gpu/shaders.rs`).
fn capabilities() -> Capabilities {
    Capabilities::STORAGE_BUFFER_BINDING_ARRAY
        | Capabilities::STORAGE_BUFFER_BINDING_ARRAY_NON_UNIFORM_INDEXING
        | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
        | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING
        | Capabilities::IMMEDIATES
}

fn check(source: &str, name: &str) -> (naga::Module, naga::valid::ModuleInfo) {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(source, name)));
    let info = Validator::new(ValidationFlags::all(), capabilities())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(source, name)));
    (module, info)
}

/// The Stage's SPIR-V options.
fn to_spirv(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    stage: naga::ShaderStage,
    entry: &str,
) -> Vec<u32> {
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
    spv::write_vec(module, info, &options, Some(&pipeline))
        .unwrap_or_else(|e| panic!("{entry}: {e}"))
}

#[test]
fn every_pass_validates_and_translates() {
    for pass in shaders::PASSES {
        let (module, info) = check(pass.source, pass.name);
        let vs = to_spirv(&module, &info, naga::ShaderStage::Vertex, pass.vertex);
        assert_eq!(vs[0], 0x0723_0203, "{}: SPIR-V magic", pass.name);
        if let Some(fs) = pass.fragment {
            let words = to_spirv(&module, &info, naga::ShaderStage::Fragment, fs);
            assert!(words.len() > 50, "{}", pass.name);
        }
    }
}

/// The bindings each pass declares are exactly the ones its entry points use.
#[test]
fn pass_bindings_are_the_ones_used() {
    for pass in shaders::PASSES {
        let (module, info) = check(pass.source, pass.name);
        let mut used = BTreeSet::new();
        for (index, ep) in module.entry_points.iter().enumerate() {
            if ep.name != pass.vertex && Some(ep.name.as_str()) != pass.fragment {
                continue;
            }
            let ep_info = info.get_entry_point(index);
            for (handle, var) in module.global_variables.iter() {
                if let Some(b) = &var.binding
                    && !ep_info[handle].is_empty()
                {
                    assert_eq!(b.group, 0, "{}: everything is in set 0", pass.name);
                    used.insert(b.binding);
                }
            }
        }
        let declared: BTreeSet<u32> = pass.bindings.iter().map(|b| b.binding).collect();
        assert_eq!(used, declared, "{}", pass.name);
    }
    for pass in [
        shaders::OPAQUE,
        shaders::SCALE_OPAQUE,
        shaders::ATOMS,
        shaders::GROUND,
    ] {
        for b in pass.bindings {
            assert!(shaders::WORLD_SET.contains(b), "{}: {b:?}", pass.name);
        }
    }
}

#[test]
fn ordered_atom_batch_matches_the_vertex_shader() {
    let declaration = format!(
        "const ATOMS_PER_INSTANCE: u32 = {}u;",
        shaders::ATOMS_PER_INSTANCE
    );
    assert!(shaders::WORLD_WGSL.contains(&declaration));
}

fn layout(module: &naga::Module, name: &str) -> (u32, Vec<(String, u32)>) {
    module
        .types
        .iter()
        .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
            (Some(n), naga::TypeInner::Struct { members, span }) if n == name => Some((
                *span,
                members
                    .iter()
                    .map(|m| (m.name.clone().unwrap_or_default(), m.offset))
                    .collect(),
            )),
            _ => None,
        })
        .unwrap_or_else(|| panic!("struct {name} not found"))
}

/// Compares a WGSL struct with its Rust twin: size, and the offset of every named member listed.
fn same(module: &naga::Module, name: &str, size: usize, members: &[(&str, usize)]) {
    let (span, wgsl) = layout(module, name);
    assert_eq!(span as usize, size, "size of {name}");
    for (member, offset) in members {
        let got = wgsl
            .iter()
            .find(|(n, _)| n == member)
            .map(|(_, o)| *o)
            .unwrap_or_else(|| panic!("{name}.{member} missing in WGSL"));
        assert_eq!(got as usize, *offset, "offset of {name}.{member}");
    }
    for (n, _) in &wgsl {
        assert!(
            n.starts_with("pad") || members.iter().any(|(m, _)| m == n),
            "{name}.{n} is not compared"
        );
    }
}

#[test]
fn reflected_layouts_match_rust() {
    let (world, _) = check(shaders::WORLD_WGSL, "world");
    let (splat, _) = check(shaders::SPLAT_WGSL, "splat");
    let (shadow, _) = check(shaders::SHADOW_WGSL, "shadow");
    use gpu::*;
    for m in [&world, &splat, &shadow] {
        same(
            m,
            "ObjectGpu",
            size_of::<ObjectGpu>(),
            &[
                ("model", offset_of!(ObjectGpu, model)),
                ("cell", offset_of!(ObjectGpu, cell)),
                ("material_flags", offset_of!(ObjectGpu, material_flags)),
                ("lights", offset_of!(ObjectGpu, lights)),
                ("tint", offset_of!(ObjectGpu, tint)),
            ],
        );
        same(
            m,
            "Vertex",
            size_of::<Vertex>(),
            &[
                ("pos", offset_of!(Vertex, pos)),
                ("normal", offset_of!(Vertex, normal)),
                ("uv", offset_of!(Vertex, uv)),
                ("colour", offset_of!(Vertex, colour)),
            ],
        );
    }
    same(
        &world,
        "MaterialGpu",
        size_of::<MaterialGpu>(),
        &[
            ("base", offset_of!(MaterialGpu, base)),
            ("emissive", offset_of!(MaterialGpu, emissive)),
            ("roughness", offset_of!(MaterialGpu, roughness)),
            ("repeat", offset_of!(MaterialGpu, repeat)),
            ("metallic", offset_of!(MaterialGpu, metallic)),
            ("flags", offset_of!(MaterialGpu, flags)),
            ("tex", offset_of!(MaterialGpu, tex)),
            ("pattern_colour", offset_of!(MaterialGpu, pattern_colour)),
            ("pattern_a", offset_of!(MaterialGpu, pattern_a)),
            ("pattern_b", offset_of!(MaterialGpu, pattern_b)),
        ],
    );
    same(
        &world,
        "LightGpu",
        size_of::<LightGpu>(),
        &[
            ("pos", offset_of!(LightGpu, pos)),
            ("kind", offset_of!(LightGpu, kind)),
            ("colour", offset_of!(LightGpu, colour)),
            ("range", offset_of!(LightGpu, range)),
            ("dir", offset_of!(LightGpu, dir)),
            ("cos_outer", offset_of!(LightGpu, cos_outer)),
            ("shadow", offset_of!(LightGpu, shadow)),
            ("cos_inner", offset_of!(LightGpu, cos_inner)),
        ],
    );
    same(
        &world,
        "ShadowGpu",
        size_of::<ShadowGpu>(),
        &[
            ("rel_to_clip", offset_of!(ShadowGpu, rel_to_clip)),
            ("texel", offset_of!(ShadowGpu, texel)),
            ("bias", offset_of!(ShadowGpu, bias)),
            ("normal_offset", offset_of!(ShadowGpu, normal_offset)),
            ("layer", offset_of!(ShadowGpu, layer)),
        ],
    );
    same(
        &world,
        "WorldViewGpu",
        size_of::<WorldViewGpu>(),
        &[
            ("cell", offset_of!(WorldViewGpu, cell)),
            ("flags", offset_of!(WorldViewGpu, flags)),
            ("off", offset_of!(WorldViewGpu, off)),
            ("time", offset_of!(WorldViewGpu, time)),
            ("rel_to_clip", offset_of!(WorldViewGpu, rel_to_clip)),
            ("viewport", offset_of!(WorldViewGpu, viewport)),
            ("ambient", offset_of!(WorldViewGpu, ambient)),
            ("ground", offset_of!(WorldViewGpu, ground)),
            ("params", offset_of!(WorldViewGpu, params)),
            ("holes", offset_of!(WorldViewGpu, holes)),
            ("lights", offset_of!(WorldViewGpu, lights)),
            ("shadows", offset_of!(WorldViewGpu, shadows)),
        ],
    );
    same(
        &shadow,
        "ShadowViewGpu",
        size_of::<ShadowViewGpu>(),
        &[
            ("cell", offset_of!(ShadowViewGpu, cell)),
            ("flags", offset_of!(ShadowViewGpu, flags)),
            ("off", offset_of!(ShadowViewGpu, off)),
            ("rel_to_clip", offset_of!(ShadowViewGpu, rel_to_clip)),
        ],
    );
    same(
        &splat,
        "SplatGpu",
        size_of::<SplatGpu>(),
        &[("w", offset_of!(SplatGpu, w))],
    );
    same(
        &splat,
        "SplatChunkGpu",
        size_of::<SplatChunkGpu>(),
        &[
            ("base", offset_of!(SplatChunkGpu, base)),
            ("blocks", offset_of!(SplatChunkGpu, blocks)),
            ("count", offset_of!(SplatChunkGpu, count)),
            ("object", offset_of!(SplatChunkGpu, object)),
            ("sh_base", offset_of!(SplatChunkGpu, sh_base)),
            ("sh_degree", offset_of!(SplatChunkGpu, sh_degree)),
        ],
    );
    same(
        &splat,
        "SplatViewGpu",
        size_of::<SplatViewGpu>(),
        &[
            ("cell", offset_of!(SplatViewGpu, cell)),
            ("flags", offset_of!(SplatViewGpu, flags)),
            ("off", offset_of!(SplatViewGpu, off)),
            ("near", offset_of!(SplatViewGpu, near)),
            ("rel_to_clip", offset_of!(SplatViewGpu, rel_to_clip)),
            ("right", offset_of!(SplatViewGpu, right)),
            ("down", offset_of!(SplatViewGpu, down)),
            ("forward", offset_of!(SplatViewGpu, forward)),
            ("focal", offset_of!(SplatViewGpu, focal)),
            ("target_px", offset_of!(SplatViewGpu, target_px)),
            ("depth_scale", offset_of!(SplatViewGpu, depth_scale)),
            ("alpha_min", offset_of!(SplatViewGpu, alpha_min)),
            ("max_radius", offset_of!(SplatViewGpu, max_radius)),
        ],
    );
}

/// The textual constants of the WGSL agree with the Rust ones.
#[test]
fn shader_constants_match_rust() {
    let src = shaders::WORLD_WGSL;
    use gpu::{light_kind as lk, material_flags as mf, object_flags as of};
    for (name, value) in [
        ("OF_HIDDEN", of::HIDDEN),
        ("OF_NO_CAST", of::NO_CAST),
        ("OF_NO_RECEIVE", of::NO_RECEIVE),
        ("OF_SPLATS", of::SPLATS),
        ("OF_TERRAIN", of::TERRAIN),
        ("MF_LIT", mf::LIT),
        ("MF_CAST", mf::CAST),
        ("MF_RECEIVE", mf::RECEIVE),
        ("MF_TEXTURED", mf::TEXTURED),
        ("MF_CUTOUT", mf::CUTOUT),
        ("PATTERN_SHIFT", mf::PATTERN_SHIFT),
        ("PATTERN_GRAIN", mf::PATTERN_GRAIN),
        ("PATTERN_TILES", mf::PATTERN_TILES),
        ("PATTERN_BRUSHED", mf::PATTERN_BRUSHED),
        ("PATTERN_GROUND", mf::PATTERN_GROUND),
        ("LK_DIRECTIONAL", lk::DIRECTIONAL),
        ("LK_POINT", lk::POINT),
        ("LK_SPOT", lk::SPOT),
        ("NO_LIGHT", gpu::NO_LIGHT as u32),
        ("INSTANCED", gpu::INSTANCED),
    ] {
        assert!(
            src.contains(&format!("const {name}: u32 = {value}u;")),
            "{name} = {value}"
        );
    }
    assert!(src.contains(&format!(
        "binding_array<texture_2d<f32>, {}>",
        gpu::MAX_WORLD_TEXTURES
    )));
    assert!(src.contains(&format!("array<LightGpu, {}>", gpu::MAX_LIGHTS)));
    assert!(src.contains(&format!("array<ShadowGpu, {}>", gpu::MAX_SHADOWS)));
    assert!(shaders::SPLAT_WGSL.contains(&format!(
        "(i / {}u) * {}u",
        gpu::SPLAT_BLOCK,
        gpu::BLOCK_HEADER_RECORDS
    )));
    for (name, value) in [
        ("SV_FLAT", gpu::splat_view_flags::FLAT),
        ("SV_SH", gpu::splat_view_flags::SH),
        ("NO_SH", gpu::NO_SH),
    ] {
        assert!(
            shaders::SPLAT_WGSL.contains(&format!("const {name}: u32 = {value}u;")),
            "{name}"
        );
    }
    assert!(
        src.contains(&format!("const HOLE_SIDE: i32 = {};", gpu::HOLE_WINDOW)),
        "HOLE_SIDE"
    );
    assert!(
        src.contains(&format!("const HOLE_WORDS: u32 = {}u;", gpu::HOLE_WORDS)),
        "HOLE_WORDS"
    );
    for (name, value) in [
        ("VF_NO_SHADOWS", gpu::world_view_flags::NO_SHADOWS),
        ("VF_NO_GROUND", gpu::world_view_flags::NO_GROUND),
    ] {
        assert!(
            src.contains(&format!("const {name}: u32 = {value}u;")),
            "{name}"
        );
    }
}

/// F5's tile program (`04c` C8): a user's flat effect with the engine's entry points validates with
/// the Stage's capabilities and translates to SPIR-V, and `LinceTile` is `EffectTileGpu`'s twin.
#[test]
fn an_effect_tile_program_translates_and_its_tile_block_matches_rust() {
    use lince_world::effect::{EffectMode, EffectTileGpu, TILE_FRAGMENT, TILE_VERTEX, program};
    let source = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv, 0.5 + 0.5 * sin(t), 1.0);\n}\n";
    for mode in [EffectMode::Flat, EffectMode::Albedo] {
        let p = program(source, mode).expect("a flat effect's program");
        assert!(
            p.ops_bound > 0 && p.ops_bound < 64 && p.uses_time,
            "{}",
            p.ops_bound
        );
        let (module, info) = check(&p.wgsl, "effect");
        let vs = to_spirv(&module, &info, naga::ShaderStage::Vertex, TILE_VERTEX);
        assert_eq!(vs[0], 0x0723_0203, "SPIR-V magic");
        assert!(to_spirv(&module, &info, naga::ShaderStage::Fragment, TILE_FRAGMENT).len() > 50);
        same(
            &module,
            "LinceTile",
            size_of::<EffectTileGpu>(),
            &[
                ("image", offset_of!(EffectTileGpu, image)),
                ("t", offset_of!(EffectTileGpu, t)),
            ],
        );
    }
}
