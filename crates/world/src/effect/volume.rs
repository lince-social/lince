//! The volume mode's tile program (`04c` C8 "Volume", first form; the Stage's DR-93).
//!
//! A volume effect's `shade(p: vec3<f32>, t: f32) -> vec4<f32>` gives the colour (rgb, 0–1) and
//! the density (a, per unit of length, 0–[`DENSITY_MAX`]) at a point of the volume: the unit cube
//! centred on the origin, −0.5 to 0.5 on each axis. The march is the engine's: for each pixel of
//! the effect's image a ray from a fixed camera in front of the cube, turned a little so the cube
//! shows three faces, is cut to the cube and sampled at `steps` points (16, 32 or 64), front to
//! back; each sample hides what lies behind it by `1 − exp(−density × step length)`. The user's
//! function is called once a step and passes the same check as any effect (no loop of its own, the
//! expression bound), so a pixel costs at most `steps × ops_bound` — the bound `TileCost::per_px`
//! already multiplies by [`EffectMode::steps`].
//!
//! **This is the flat form of the mode:** the volume is drawn as a picture of the cube into the
//! effect's image, shown where a flat effect's is. Marching it for a spatial view's camera against
//! the world layer's depth (C8's second attachment and the scene's occlusion) is not built.
//!
//! **Never compiled, run or validated** (28 November, code only). The Stage calls [`program`] only
//! behind its gate of unvalidated GPU paths (`lince_wire::unvalidated`, path `volume-effect`):
//! validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use.
//! [`super::program`] still refuses a volume, so nothing reaches this file by the old way.

use super::{Diagnostic, EffectMode, Program, check};

/// The steps a volume may be marched in (the product's Low, Medium and High quality).
pub const STEPS: [u32; 3] = [16, 32, 64];
/// The largest density a sample counts with, per unit of length.
pub const DENSITY_MAX: f32 = 64.0;
/// Expressions the march itself evaluates per step, added to the program's bound.
pub const MARCH_OPS: u32 = 48;

/// `steps` brought to one of [`STEPS`]: the nearest not below it, 64 past the last.
pub fn steps_of(steps: u32) -> u32 {
    STEPS.into_iter().find(|s| *s >= steps).unwrap_or(64)
}

/// The engine's part of a volume program marched in `steps`, after the user's functions: the same
/// full-image triangle and 16 bytes of immediates as a flat tile ([`super::TILE_WGSL`]), and a
/// fragment entry that marches the cube. Its names start with `lince_`/`Lince`.
pub fn tile_wgsl(steps: u32) -> String {
    let steps = steps_of(steps);
    format!(
        r#"
// ── the engine's (04c C8): one tile of a volume effect's slice ──
struct LinceTile {{
    image: vec2<f32>,
    t: f32,
    pad: f32,
}}

var<immediate> lince_tile: LinceTile;

const LINCE_STEPS: u32 = {steps}u;
const LINCE_DENSITY_MAX: f32 = {DENSITY_MAX:?};

@vertex
fn lince_vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {{
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}}

// The camera's frame to the volume's: a turn of 0.6 rad about y, then of 0.35 rad about x.
fn lince_turn(v: vec3<f32>) -> vec3<f32> {{
    let a = vec3<f32>(v.x * 0.8253356 + v.z * 0.5646425, v.y, v.z * 0.8253356 - v.x * 0.5646425);
    return vec3<f32>(a.x, a.y * 0.9393727 - a.z * 0.3428978, a.y * 0.3428978 + a.z * 0.9393727);
}}

@fragment
fn lince_fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let uv = frag.xy / lince_tile.image;
    // The cube fits the image's shorter side with a margin.
    let aspect = lince_tile.image.x / max(lince_tile.image.y, 1.0);
    let half = vec2<f32>(max(aspect, 1.0), max(1.0 / max(aspect, 1e-6), 1.0)) * 0.95;
    let eye = vec3<f32>(0.0, 0.0, 3.0);
    let through = vec3<f32>((uv.x - 0.5) * 2.0 * half.x, (0.5 - uv.y) * 2.0 * half.y, 0.0);
    let origin = lince_turn(eye);
    let aim = lince_turn(normalize(through - eye));
    // No component of the direction is zero: the slabs below divide by it.
    let dir = select(aim, vec3<f32>(1e-6), abs(aim) < vec3<f32>(1e-6));
    let a = (vec3<f32>(-0.5) - origin) / dir;
    let b = (vec3<f32>(0.5) - origin) / dir;
    let lo = min(a, b);
    let hi = max(a, b);
    let near = max(max(lo.x, lo.y), max(lo.z, 0.0));
    let far = min(min(hi.x, hi.y), hi.z);
    var colour = vec3<f32>(0.0);
    var alpha = 0.0;
    if far > near {{
        let dt = (far - near) / f32(LINCE_STEPS);
        for (var i = 0u; i < LINCE_STEPS; i++) {{
            let p = origin + dir * (near + (f32(i) + 0.5) * dt);
            let raw = shade(p, lince_tile.t);
            let s = select(vec4<f32>(0.0), raw, raw == raw);
            let density = clamp(s.a, 0.0, LINCE_DENSITY_MAX);
            let cover = (1.0 - exp(-density * dt)) * (1.0 - alpha);
            colour += clamp(s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * cover;
            alpha += cover;
        }}
    }}
    let out_alpha = clamp(alpha, 0.0, 1.0);
    return vec4<f32>(min(colour, vec3<f32>(out_alpha)), out_alpha);
}}
"#
    )
}

/// The program the engine runs for a volume effect's `source`, marched in `steps`: the user's
/// functions, checked for the volume mode ([`check`]), then the engine's march ([`tile_wgsl`]),
/// validated whole with immediates. Diagnostics as [`super::program`]'s; the user's lines keep
/// their numbers. Its bound counts the march's own expressions with the user's, per step.
pub fn program(source: &str, steps: u32) -> Result<Program, Vec<Diagnostic>> {
    let steps = steps_of(steps);
    let checked = check(source, EffectMode::Volume { steps })?;
    let wrapped = format!("{source}\n{}", tile_wgsl(steps));
    let module = naga::front::wgsl::parse_str(&wrapped).map_err(|e| {
        let at = e
            .location(&wrapped)
            .filter(|l| l.line_number as usize <= source.lines().count());
        vec![Diagnostic {
            line: at.map(|l| l.line_number),
            column: at.map(|l| l.line_position),
            message: format!(
                "{} (names starting with `lince_` or `Lince` are the engine's)",
                e.message()
            ),
        }]
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::IMMEDIATES,
    )
    .validate(&module)
    .map_err(|e| {
        vec![Diagnostic::plain(format!(
            "The program with the engine's march does not validate: {}",
            e.as_inner()
        ))]
    })?;
    Ok(Program {
        wgsl: wrapped,
        ops_bound: checked.ops_bound.saturating_add(MARCH_OPS),
        uses_time: checked.uses_time,
        inputs: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOUD: &str = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(0.2, 0.65, 1.0, clamp((0.3 - length(p)) * 6.0, 0.0, 1.0) * 8.0); }";

    #[test]
    fn steps_are_the_three_qualities() {
        assert_eq!(
            [
                steps_of(0),
                steps_of(16),
                steps_of(17),
                steps_of(32),
                steps_of(33),
                steps_of(64),
                steps_of(1000)
            ],
            [16, 16, 32, 32, 64, 64, 64]
        );
    }

    #[test]
    fn a_volume_program_is_the_users_function_and_the_engines_march() {
        for steps in STEPS {
            let p = program(CLOUD, steps)
                .expect("a cloud passes the check and validates with the march");
            assert!(
                p.wgsl.starts_with(CLOUD)
                    && p.wgsl
                        .contains(&format!("const LINCE_STEPS: u32 = {steps}u;"))
            );
            assert!(p.wgsl.contains("fn lince_vs(") && p.wgsl.contains("fn lince_fs("));
            assert!(!p.uses_time);
            assert!(p.ops_bound > MARCH_OPS);
        }
    }

    #[test]
    fn a_flat_function_is_refused_as_a_volume_and_the_old_way_still_refuses_volumes() {
        let flat =
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }";
        assert!(
            program(flat, 32).is_err_and(|e| e.iter().any(|d| d.message.contains("vec3<f32>")))
        );
        assert!(super::super::program(CLOUD, EffectMode::Volume { steps: 32 }).is_err());
    }

    #[test]
    fn a_users_loop_is_refused_though_the_engine_marches_in_one() {
        let looping = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { var a = 0.0; for (var i = 0; i < 4; i++) { a += 0.1; } return vec4<f32>(p, a); }";
        assert!(program(looping, 16).is_err());
    }
}
