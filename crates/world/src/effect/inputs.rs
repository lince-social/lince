//! An effect's numeric readings as data (the Stage's DR-113; the old
//! `shader_effects/numeric.rs`: "the eight resolved binding values and presence flags").
//!
//! A shader effect binds up to eight numbers to slots; the product's programs read them as
//! `numeric0`, `numeric1` (the values, four a vector) and `present0`, `present1` (1 where a slot
//! has a reading, 0 where it is missing: a present zero is a reading). The subset's `shade` takes
//! no resources, so the readings are arguments: a program that wants them writes
//!
//! ```wgsl
//! fn shade(uv: vec2<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>,
//!          present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32>
//! ```
//!
//! (a volume's first argument is its point, `p: vec3<f32>`), and the engine's entry point calls
//! it with the tile's immediates: [`EffectInputsTileGpu`], the 16 bytes of
//! [`super::EffectTileGpu`] followed by the four vectors, 80 bytes. Nothing else differs from a
//! plain tile program: the same check (no loop, the expression bound), the same triangle, the
//! same march for a volume. A reading that changes is other immediates for the same pipeline.
//!
//! The engine's part is the plain tile program's text with two places changed ([`with_inputs`]:
//! the block's fields and the call), so the march is written once.
//!
//! **Never run or validated** (28 November, code only). The Stage calls [`program`] only behind
//! its gate of unvalidated GPU paths (`lince_wire::unvalidated`, path `effect-inputs`): validate
//! on lavapipe (validation and GPU-assisted validation) before first real-GPU use.
//! [`super::check`], [`super::program`] and [`super::volume::program`] still refuse a `shade`
//! of this shape, so nothing reaches this file by the old way.

use super::{Diagnostic, EffectMode, Program, TILE_WGSL, check_shade, volume};
use naga::{Function, Handle, Type, TypeInner};

/// The numeric slots of an effect.
pub const SLOTS: usize = 8;

/// A flat or albedo `shade` that takes the readings, and a volume's.
pub const SIGNATURE_FLAT: &str = "fn shade(uv: vec2<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32>";
pub const SIGNATURE_VOLUME: &str = "fn shade(p: vec3<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32>";

/// The engine's inputs to one tile of an effect whose `shade` takes the readings, pushed as
/// immediates (80 bytes): [`super::EffectTileGpu`]'s 16, then the eight values and the eight
/// presence flags. Its WGSL twin is `LinceTile` as [`with_inputs`] writes it: `image` at 0, `t`
/// at 8, `pad` at 12, `numeric0` at 16, `numeric1` at 32, `present0` at 48, `present1` at 64.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EffectInputsTileGpu {
    /// The effect image's size, px.
    pub image: [f32; 2],
    /// Seconds since the effect view started, wrapped by the Stage.
    pub t: f32,
    pub _pad: f32,
    /// Slots 0 to 3 and 4 to 7: a missing slot's value is 0.
    pub numeric0: [f32; 4],
    pub numeric1: [f32; 4],
    /// 1 where the slot has a reading, 0 where it is missing.
    pub present0: [u32; 4],
    pub present1: [u32; 4],
}

impl EffectInputsTileGpu {
    /// The block for an image of `image` px at time `t` with the readings `numeric` and their
    /// flags `present`, in slot order: a value that is no finite number is 0, a flag is 0 or 1.
    pub fn new(
        image: [f32; 2],
        t: f32,
        numeric: [f32; SLOTS],
        present: [u32; SLOTS],
    ) -> EffectInputsTileGpu {
        let value = |i: usize| {
            if present[i] != 0 && numeric[i].is_finite() {
                numeric[i]
            } else {
                0.0
            }
        };
        let flag = |i: usize| u32::from(present[i] != 0);
        EffectInputsTileGpu {
            image,
            t,
            _pad: 0.0,
            numeric0: std::array::from_fn(value),
            numeric1: std::array::from_fn(|i| value(4 + i)),
            present0: std::array::from_fn(flag),
            present1: std::array::from_fn(|i| flag(4 + i)),
        }
    }
}

/// The last field of the plain tile block with its closing brace, and the same with the readings
/// after it.
const BLOCK_END: &str = "    pad: f32,\n}";
const BLOCK_END_WITH: &str = "    pad: f32,\n    numeric0: vec4<f32>,\n    numeric1: vec4<f32>,\n    present0: vec4<u32>,\n    present1: vec4<u32>,\n}";
/// The plain tile programs' calls of the user's function.
const CALL_FLAT: &str = "shade(frag.xy / lince_tile.image, lince_tile.t)";
const CALL_VOLUME: &str = "shade(p, lince_tile.t)";
/// What a call passes after the time.
const CALL_MORE: &str =
    ", lince_tile.numeric0, lince_tile.numeric1, lince_tile.present0, lince_tile.present1)";

/// The engine's part `tile` of a plain tile program (flat: [`TILE_WGSL`]; a volume's:
/// [`volume::tile_wgsl`]) for a `shade` that takes the readings: its block with the four
/// vectors, and its one `call` of `shade` passing them. `None` unless each of the two places is
/// there exactly once.
pub fn with_inputs(tile: &str, call: &str) -> Option<String> {
    if tile.matches(BLOCK_END).count() != 1
        || tile.matches(call).count() != 1
        || !call.ends_with(')')
    {
        return None;
    }
    let with = format!("{}{CALL_MORE}", &call[..call.len() - 1]);
    Some(
        tile.replacen(BLOCK_END, BLOCK_END_WITH, 1)
            .replacen(call, &with, 1),
    )
}

/// Whether `f` is a `shade` that takes the readings: a point of `point` components, the time,
/// two `vec4<f32>` and two `vec4<u32>`, returning a `vec4<f32>`.
pub(super) fn signature(types: &naga::UniqueArena<Type>, f: &Function, point: u8) -> bool {
    use naga::Scalar as S;
    let is = |ty: Handle<Type>, size: Option<u8>, scalar: S| match types[ty].inner {
        TypeInner::Scalar(s) => size.is_none() && s == scalar,
        TypeInner::Vector { size: n, scalar: s } => size == Some(n as u8) && s == scalar,
        _ => false,
    };
    let want = [
        (Some(point), S::F32),
        (None, S::F32),
        (Some(4), S::F32),
        (Some(4), S::F32),
        (Some(4), S::U32),
        (Some(4), S::U32),
    ];
    f.arguments.len() == want.len()
        && f.arguments
            .iter()
            .zip(want)
            .all(|(a, (size, scalar))| is(a.ty, size, scalar))
        && f.result.as_ref().is_some_and(|r| is(r.ty, Some(4), S::F32))
}

/// Whether `source` looks as if its `shade` takes the readings: a `fn shade(` whose parameters
/// name a `vec4<u32>`. A look at the text only, for whoever chooses between this file's
/// [`program`] and the plain ones; [`program`] itself decides by the checked function, and gives
/// the plain program for a text this look took wrongly.
pub fn asked(source: &str) -> bool {
    source.match_indices("fn shade(").any(|(at, _)| {
        let params = &source[at..];
        params[..params.find(')').unwrap_or(params.len())].contains("vec4<u32>")
    })
}

/// [`super::check`] for a source whose `shade` may take the readings: `takes_inputs` says
/// whether it does.
pub fn check(source: &str, mode: EffectMode) -> Result<super::Checked, Vec<Diagnostic>> {
    check_shade(source, mode, true)
}

/// The program the engine runs for `source` in `mode` when its `shade` takes the readings: the
/// user's functions, checked, then the engine's entry points with the readings in the tile's
/// block ([`with_inputs`]), validated whole with immediates; for a volume, marched in the mode's
/// steps, its bound counting the march's own expressions. A source whose `shade` is the plain one
/// gives the plain program ([`super::program`], [`volume::program`]). Diagnostics as theirs; the
/// user's lines keep their numbers.
pub fn program(source: &str, mode: EffectMode) -> Result<Program, Vec<Diagnostic>> {
    let (mode, tile, call, march) = match mode {
        EffectMode::Volume { steps } => {
            let steps = volume::steps_of(steps);
            (
                EffectMode::Volume { steps },
                volume::tile_wgsl(steps),
                CALL_VOLUME,
                volume::MARCH_OPS,
            )
        }
        other => (other, TILE_WGSL.to_string(), CALL_FLAT, 0),
    };
    let checked = check_shade(source, mode, true)?;
    if !checked.takes_inputs {
        return match mode {
            EffectMode::Volume { steps } => volume::program(source, steps),
            _ => super::program(source, mode),
        };
    }
    let Some(tile) = with_inputs(&tile, call) else {
        return Err(vec![Diagnostic::plain(
            "The engine's tile program has no place for an effect's inputs.",
        )]);
    };
    let wrapped = format!("{source}\n{tile}");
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
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::IMMEDIATES)
        .validate(&module)
        .map_err(|e| vec![Diagnostic::plain(format!("The program with the engine's entry points and an effect's inputs does not validate: {}", e.as_inner()))])?;
    Ok(Program {
        wgsl: wrapped,
        ops_bound: checked.ops_bound.saturating_add(march),
        uses_time: checked.uses_time,
        inputs: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAT: &str = "fn shade(uv: vec2<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32> { return vec4<f32>(uv * numeric0.x, numeric1.w + f32(present0.y + present1.z), 1.0); }";
    const CLOUD: &str = "fn shade(p: vec3<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32> { return vec4<f32>(p * numeric0.x, clamp((0.3 - length(p)) * 6.0, 0.0, 1.0) * f32(present0.x) * 8.0); }";
    const PLAIN: &str =
        "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";

    #[test]
    fn the_block_is_eighty_bytes_with_the_readings_after_the_plain_tiles() {
        assert_eq!(size_of::<EffectInputsTileGpu>(), 80);
        assert_eq!(size_of::<super::super::EffectTileGpu>(), 16);
        let b = EffectInputsTileGpu::new(
            [64.0, 32.0],
            1.5,
            [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, f32::NAN, 8.0],
            [1, 1, 1, 1, 1, 0, 1, 9],
        );
        let bytes = bytemuck::bytes_of(&b);
        let f = |at: usize| {
            f32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let u = |at: usize| {
            u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        assert_eq!([f(0), f(4), f(8), f(12)], [64.0, 32.0, 1.5, 0.0]);
        assert_eq!([f(16), f(20), f(24), f(28)], [1.0, 2.0, 3.0, 4.0]);
        assert_eq!([f(32), f(36), f(40), f(44)], [5.0, 0.0, 0.0, 8.0]);
        assert_eq!([u(48), u(52), u(56), u(60)], [1, 1, 1, 1]);
        assert_eq!([u(64), u(68), u(72), u(76)], [1, 0, 1, 1]);
    }

    #[test]
    fn the_engines_part_changes_in_two_places_only() {
        let flat = with_inputs(TILE_WGSL, CALL_FLAT).expect("the flat tile has both places");
        assert!(flat.contains("present1: vec4<u32>,\n}") && flat.contains("lince_tile.t, lince_tile.numeric0, lince_tile.numeric1, lince_tile.present0, lince_tile.present1)"));
        assert_eq!(
            flat.len(),
            TILE_WGSL.len() + (BLOCK_END_WITH.len() - BLOCK_END.len()) + CALL_MORE.len() - 1
        );
        for steps in volume::STEPS {
            let plain = volume::tile_wgsl(steps);
            let with = with_inputs(&plain, CALL_VOLUME).expect("the march has both places");
            assert!(
                with.contains("shade(p, lince_tile.t, lince_tile.numeric0,")
                    && with.contains(&format!("const LINCE_STEPS: u32 = {steps}u;"))
            );
            assert_eq!(
                with.len(),
                plain.len() + (BLOCK_END_WITH.len() - BLOCK_END.len()) + CALL_MORE.len() - 1
            );
        }
        assert_eq!(with_inputs("struct T { pad: f32 }", CALL_FLAT), None);
        assert_eq!(
            with_inputs(TILE_WGSL, CALL_VOLUME),
            None,
            "the flat tile has no march"
        );
    }

    #[test]
    fn a_shade_with_the_readings_is_wrapped_and_validates_flat_and_as_a_volume() {
        let p = program(FLAT, EffectMode::Flat).expect("a flat program with the readings");
        assert!(p.inputs && p.wgsl.starts_with(FLAT) && p.wgsl.contains("numeric0: vec4<f32>,"));
        assert!(!p.uses_time);
        assert_eq!(
            p.ops_bound,
            check(FLAT, EffectMode::Flat).expect("checks").ops_bound
        );
        for steps in volume::STEPS {
            let p =
                program(CLOUD, EffectMode::Volume { steps }).expect("a volume with the readings");
            assert!(
                p.inputs
                    && p.wgsl
                        .contains("shade(p, lince_tile.t, lince_tile.numeric0,")
            );
            assert!(p.ops_bound > volume::MARCH_OPS);
        }
        assert!(program(FLAT, EffectMode::Volume { steps: 32 }).is_err());
        let looping = FLAT.replace(
            "{ return",
            "{ var a = 0.0; for (var i = 0; i < 4; i++) { a += 0.1; } return",
        );
        assert!(program(&looping, EffectMode::Flat).is_err());
    }

    #[test]
    fn a_plain_shade_gives_the_plain_program_and_the_old_way_refuses_the_readings() {
        let p = program(PLAIN, EffectMode::Flat).expect("the plain program");
        assert!(!p.inputs);
        assert_eq!(
            p.wgsl,
            super::super::program(PLAIN, EffectMode::Flat)
                .expect("plain")
                .wgsl
        );
        assert!(!check(PLAIN, EffectMode::Flat).expect("checks").takes_inputs);
        assert!(check(FLAT, EffectMode::Flat).expect("checks").takes_inputs);
        assert!(super::super::check(FLAT, EffectMode::Flat).is_err());
        assert!(super::super::program(FLAT, EffectMode::Flat).is_err());
        assert!(volume::program(CLOUD, 32).is_err());
        assert!(
            asked(FLAT) && asked(CLOUD) && !asked(PLAIN) && !asked("fn other(a: vec4<u32>) {}")
        );
    }
}
