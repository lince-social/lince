//! `Kind::Gradient` in the ubershader (render's DR-89; the colour picker's channel tracks, CP4).
//!
//! **Gated** (`lince_wire::unvalidated`, path `gradient`): validate on lavapipe (validation and
//! GPU-assisted validation) before first real-GPU use. With the gate off `prim.wgsl` is
//! translated exactly as it is in the file, where a gradient prim is culled in the vertex stage.
//!
//! The gradient's code is not in `prim.wgsl`: it is spliced into the source here, at translation
//! time, so a run with the gate off produces the same SPIR-V, byte for byte, as before this file
//! existed. Each splice names a line of `prim.wgsl` by its exact text and the number of times it
//! occurs; when any of them no longer matches, nothing is spliced and gradients stay culled
//! ([`spliced`] is `None`), so an edit of the shader can turn the gradient off but never make a
//! half-spliced source.
//!
//! What is drawn: a rectangle with the Rect's corners, clips and anti-aliasing whose colour goes
//! from the prim's `colour` to its style's `colour2` along the style's angle (`params.x`,
//! radians: 0 from left to right, π/2 from top to bottom), both premultiplied and mixed as
//! encoded, as everything blends. The ends lie on the box's two corners farthest along the
//! direction. A style's borders are not drawn on a gradient.

/// The gradient kind's number (`lince_wire::Kind::Gradient`).
pub const KIND_GRADIENT: u32 = 7;
/// The fragment mode the splice adds (the file's modes end at 6, `MODE_PICKER`).
pub const MODE_GRADIENT: u32 = 7;

/// One splice: the exact text it finds, how many times that text must occur, and its replacement.
struct Splice {
    find: &'static str,
    times: usize,
    with: &'static str,
}

const RECT_BRANCH: &str = "} else if kind == KIND_RECT || kind == KIND_SHADOW || kind == KIND_SCRIM || kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {";
const PICKER_VARYINGS: &str = "        if kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {\n            picker_varyings(&out, prim, opacity);\n        }";

const SPLICES: &[Splice] = &[
    // The kind's and the mode's numbers.
    Splice { find: "const KIND_SCRIM: u32 = 10u;", times: 1, with: "const KIND_SCRIM: u32 = 10u;\nconst KIND_GRADIENT: u32 = 7u;" },
    Splice { find: "const MODE_PICKER: u32 = 6u;", times: 1, with: "const MODE_GRADIENT: u32 = 7u;\nconst MODE_PICKER: u32 = 6u;" },
    // Both vertex paths (spatial and flat) take a gradient through the rectangle's branch.
    Splice {
        find: RECT_BRANCH,
        times: 2,
        with: "} else if kind == KIND_RECT || kind == KIND_SHADOW || kind == KIND_SCRIM || kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE || kind == KIND_GRADIENT {",
    },
    // … and there, after the rectangle's varyings, the gradient's own.
    Splice {
        find: PICKER_VARYINGS,
        times: 2,
        with: "        if kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {\n            picker_varyings(&out, prim, opacity);\n        }\n        if kind == KIND_GRADIENT {\n            gradient_varyings(&out, style);\n        }",
    },
    // The varyings: the direction in `border` (a gradient draws no border), the mode. An angle
    // that is not a finite, moderate number is 0 (NaN fails the comparison).
    Splice {
        find: "fn hsv_to_rgb(h: f32, s: f32, v: f32) -> vec3<f32> {",
        times: 1,
        with: "fn gradient_varyings(out: ptr<function, VsOut>, style: Style) {\n    let a = select(0.0, style.params.x, abs(style.params.x) < 1.0e6);\n    (*out).border = vec4<f32>(cos(a), sin(a), 0.0, 0.0);\n    (*out).info.y = MODE_GRADIENT;\n}\n\nfn hsv_to_rgb(h: f32, s: f32, v: f32) -> vec3<f32> {",
    },
    // The fragment mode: the rectangle's coverage; the colour by how far along the direction the
    // fragment lies between the box's two extreme corners.
    Splice {
        find: "    } else if mode == MODE_TEXTURE {",
        times: 1,
        with: "    } else if mode == MODE_GRADIENT {\n        let d = sd_rrect(in.local, in.shape.xy, in.radii);\n        cov = coverage(d * k);\n        let dir = in.border.xy;\n        let reach = max(abs(dir.x) * in.shape.x + abs(dir.y) * in.shape.y, 1e-6);\n        let along = clamp(dot(in.local, dir) / (2.0 * reach) + 0.5, 0.0, 1.0);\n        colour = mix(in.colour, in.colour2, along);\n    } else if mode == MODE_TEXTURE {",
    },
];

/// `source` (`prim.wgsl`, before or after its constants are set) with the gradient spliced in;
/// `None` when a line a splice names is not there the expected number of times.
pub fn spliced(source: &str) -> Option<String> {
    let mut out = source.to_string();
    for s in SPLICES {
        if out.matches(s.find).count() != s.times {
            return None;
        }
        out = out.replace(s.find, s.with);
    }
    Some(out)
}

/// Whether gradients are drawn in this run: the gate is open and the splice fits the shader.
pub fn drawn() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::GRADIENT) && spliced(super::shaders::PRIM_WGSL).is_some()
}

/// `source` as this run translates it: with the gradient when [`drawn`], else unchanged.
pub fn applied(source: String) -> String {
    if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::GRADIENT) {
        return source;
    }
    spliced(&source).unwrap_or(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_splice_fits_the_shader_and_leaves_the_rest_as_it_is() {
        let src = super::super::shaders::PRIM_WGSL;
        let out = spliced(src).expect("every splice finds its line in prim.wgsl");
        assert!(out.contains("const KIND_GRADIENT: u32 = 7u;") && out.contains("const MODE_GRADIENT: u32 = 7u;"));
        assert_eq!(out.matches("kind == KIND_GRADIENT").count(), 4, "two branches, two varyings");
        assert_eq!(out.matches("fn gradient_varyings(").count(), 1);
        assert_eq!(out.matches("mode == MODE_GRADIENT").count(), 1);
        // Nothing of the file is lost: every line of it is still there, in order.
        let mut rest = out.as_str();
        for line in src.lines().filter(|l| !l.trim().is_empty() && !l.contains("KIND_PICKER_HUE {")) {
            let at = rest.find(line).unwrap_or_else(|| panic!("the splice lost `{line}`"));
            rest = &rest[at + line.len()..];
        }
        assert_eq!(lince_wire::Kind::Gradient as u32, KIND_GRADIENT);
    }

    #[test]
    fn a_shader_the_splice_does_not_fit_is_left_alone() {
        let src = super::super::shaders::PRIM_WGSL.replacen("const KIND_SCRIM: u32 = 10u;", "const KIND_SCRIM: u32 = 10u; ", 1).replacen("} else if mode == MODE_TEXTURE {", "} else if mode == MODE_TEXTURE  {", 1);
        assert!(spliced(&src).is_none());
    }

    /// The spliced source passes naga's check and translates for both stages, flat and spatial.
    #[test]
    fn the_spliced_shader_translates() {
        for spatial in [false, true] {
            let src = spliced(&super::super::shaders::prim_source_for_file(spatial, super::super::shaders::prim_class::ALL)).expect("fits");
            let checked = super::super::shaders::check(&src, "prim.wgsl (gradient)").expect("valid WGSL");
            super::super::shaders::to_spirv(&checked, naga::ShaderStage::Vertex, "vs_main").expect("vertex");
            super::super::shaders::to_spirv(&checked, naga::ShaderStage::Fragment, "fs_main").expect("fragment");
        }
    }
}
