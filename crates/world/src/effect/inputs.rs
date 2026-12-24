use super::{Diagnostic, EffectMode, Program, TILE_WGSL, check_shade, volume};
use naga::{Function, Handle, Type, TypeInner};

pub const SLOTS: usize = 8;

pub const SIGNATURE_FLAT: &str = "fn shade(uv: vec2<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32>";
pub const SIGNATURE_VOLUME: &str = "fn shade(p: vec3<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32>";

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EffectInputsTileGpu {
    pub image: [f32; 2],
    pub t: f32,
    pub _pad: f32,
    pub numeric0: [f32; 4],
    pub numeric1: [f32; 4],
    pub present0: [u32; 4],
    pub present1: [u32; 4],
}

impl EffectInputsTileGpu {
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

const BLOCK_END: &str = "    pad: f32,\n}";
const BLOCK_END_WITH: &str = "    pad: f32,\n    numeric0: vec4<f32>,\n    numeric1: vec4<f32>,\n    present0: vec4<u32>,\n    present1: vec4<u32>,\n}";
const CALL_FLAT: &str = "shade(frag.xy / lince_tile.image, lince_tile.t)";
const CALL_VOLUME: &str = "shade(p, lince_tile.t)";
const CALL_MORE: &str =
    ", lince_tile.numeric0, lince_tile.numeric1, lince_tile.present0, lince_tile.present1)";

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

pub fn asked(source: &str) -> bool {
    source.match_indices("fn shade(").any(|(at, _)| {
        let params = &source[at..];
        params[..params.find(')').unwrap_or(params.len())].contains("vec4<u32>")
    })
}

pub fn check(source: &str, mode: EffectMode) -> Result<super::Checked, Vec<Diagnostic>> {
    check_shade(source, mode, true)
}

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
