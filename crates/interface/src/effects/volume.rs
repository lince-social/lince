use std::sync::Arc;

use nucleus::shader_effect::spatial::VolumeSettings;

use super::{Chosen, INPUTS_STRUCT, Inputs, Placing, float};

const MARK: &str = "\n// lince:volume steps=";

pub const DENSITY_MAX: f32 = 64.0;

pub fn shown() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::VOLUME_EFFECT)
}

pub fn marked(program: &str, steps: u32) -> String {
    format!("{program}{MARK}{steps}")
}

pub fn steps_of(program: &str) -> Option<u32> {
    let at = program.rfind(MARK)?;
    let digits = &program[at + MARK.len()..];
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|s| (1..=64).contains(s))
}

pub fn program(text: &str, inputs: Inputs, density: f32) -> String {
    if !text.contains("fn volume_sample(") {
        return if super::takes_readings(text) {
            super::with_readings(text.to_string(), inputs.readings())
        } else {
            text.to_string()
        };
    }
    let readings = inputs.readings();
    let (params, args) = if readings.is_some() {
        (super::READINGS_PARAMS, super::READINGS_ARGS)
    } else {
        ("", super::NO_READINGS)
    };
    let density = if density.is_finite() {
        density.clamp(0.0, DENSITY_MAX)
    } else {
        0.0
    };
    let mut out = String::with_capacity(text.len() + 760);
    out.push_str(text);
    out.push('\n');
    if !text.contains("struct ShaderInputs") {
        out.push_str(INPUTS_STRUCT);
        out.push('\n');
    }
    let (q, present) = inputs.quantity.map_or((0.0, 0), |q| (q, 1));
    out.push_str(&format!(
        "fn shade(p: vec3<f32>, t: f32{params}) -> vec4<f32> {{ let lince_sample = volume_sample(p, ShaderInputs(vec2<f32>({}, {}), t, 0.016, vec4<f32>(0.0), {}, {present}u, 0u, 1.0, 1u, 0.0, 0u, 0u, {args})); return vec4<f32>(lince_sample.rgb, max(lince_sample.a, 0.0) * {}); }}",
        float(inputs.size[0]),
        float(inputs.size[1]),
        float(q),
        float(density)
    ));
    super::with_readings(out, readings)
}

pub(super) fn chosen(
    name: &str,
    text: Arc<str>,
    settings: &VolumeSettings,
    inputs: Inputs,
) -> Option<Chosen> {
    if !shown() {
        return None;
    }
    let program = marked(
        &program(&text, inputs, settings.density),
        settings.quality.steps(),
    );
    Some(Chosen {
        name: Arc::from(name),
        program: Arc::from(program),
        text,
        placing: Placing::Item,
    })
}

pub(super) fn edited(
    effect: &nucleus::shader_effect::Effect,
    text: &str,
    inputs: Inputs,
) -> String {
    match &effect.mode {
        nucleus::shader_effect::spatial::Mode::Volume(settings) if shown() => marked(
            &program(text, inputs, settings.density),
            settings.quality.steps(),
        ),
        _ => super::program(text, inputs),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_travel_as_the_texts_last_comment() {
        let text = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(p, 1.0); }";
        let m = marked(text, 32);
        assert!(m.starts_with(text) && m.lines().count() == text.lines().count() + 1);
        assert_eq!(steps_of(&m), Some(32));
        assert_eq!(steps_of(text), None);
        for bad in [
            "x\n// lince:volume steps=",
            "x\n// lince:volume steps=0",
            "x\n// lince:volume steps=65",
            "x\n// lince:volume steps=3x",
            "x\n// lince:volume steps=32\nfn f() {}",
        ] {
            assert_eq!(steps_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_product_volume_keeps_its_lines_and_gets_a_shade_with_its_density() {
        let text = nucleus::shader_effect::spatial::VOLUME_CLOUD;
        let p = program(text, Inputs::new([240.0, 160.0], Some(3.0)), 4.0);
        assert!(p.starts_with(text));
        assert!(
            p.contains("struct ShaderInputs")
                && p.contains("fn shade(p: vec3<f32>, t: f32) -> vec4<f32>")
        );
        assert!(p.contains("vec2<f32>(240.0, 160.0)") && p.contains("* 4.0); }"));
        assert!(program(text, Inputs::default(), f32::NAN).contains("* 0.0); }"));
        assert!(program(text, Inputs::default(), 1.0e9).contains("* 64.0); }"));
        let own = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(p, 1.0); }";
        assert_eq!(program(own, Inputs::default(), 4.0), own);
    }
}
