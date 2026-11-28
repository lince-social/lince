//! Volume effects from their records (the old `shader_effects/mesh.rs`: an effect's volume mode
//! with its quality and density; stage DR-93).
//!
//! A Record's effect in volume mode (`nucleus::shader_effect::spatial::Mode::Volume`) carries a
//! quality — Low, Medium or High: 16, 32 or 64 steps of the march — and a density. The Stage
//! marches the user's function through the unit cube into the item's effect image
//! (`Stage::show_volume_effect`), so here a volume effect is an item effect like a surface one,
//! with two differences:
//!
//! - **The program the Stage checks** is `fn shade(p: vec3<f32>, t: f32) -> vec4<f32>`: colour
//!   and density at a point. The product's volume programs are
//!   `fn volume_sample(position: vec3<f32>, inputs: ShaderInputs) -> vec4<f32>`; such a text is
//!   kept as it is (its lines keep their numbers for the editor's marks) and a `shade(p, t)` is
//!   appended that calls it with the product's inputs as constants and multiplies its alpha by
//!   the effect's density. A text that already has the Stage's `shade(p, t)` goes as it is.
//! - **The steps travel with the program text**, as a last comment line ([`marked`],
//!   [`steps_of`]): what Content hands the Stage thread for an effect is its program's text
//!   (`effects::Change`), and the Stage thread shows a marked one as a volume. A comment after
//!   the last line changes no line number and nothing the check reads.
//!
//! **Gated.** The Stage marches volumes only behind its gate of unvalidated GPU paths
//! (`lince_wire::unvalidated`, path `volume-effect`). With the gate closed a volume effect is not
//! shown, as before.

use std::sync::Arc;

use nucleus::shader_effect::spatial::VolumeSettings;

use super::{Chosen, INPUTS_STRUCT, Inputs, Placing, float};

/// The comment that ends a volume program's text and carries its steps.
const MARK: &str = "\n// lince:volume steps=";

/// The largest density setting counted (the Stage counts a sample's density up to 64).
pub const DENSITY_MAX: f32 = 64.0;

/// Whether volume effects are shown in this process.
pub fn shown() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::VOLUME_EFFECT)
}

/// `program` with the mark that says it is a volume marched in `steps`.
pub fn marked(program: &str, steps: u32) -> String {
    format!("{program}{MARK}{steps}")
}

/// The steps of a program text that ends with the volume mark; `None` for any other text.
pub fn steps_of(program: &str) -> Option<u32> {
    let at = program.rfind(MARK)?;
    let digits = &program[at + MARK.len()..];
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|s| (1..=64).contains(s))
}

/// The program the Stage checks for a volume effect's text: unchanged when it has no
/// `volume_sample` (it is the Stage's `shade(p, t)` already, or the check will say what is
/// wrong); else the product's inputs and a `shade(p, t)` appended after the user's last line that
/// calls `volume_sample` and multiplies the density it returns by `density`.
pub fn program(text: &str, inputs: Inputs, density: f32) -> String {
    if !text.contains("fn volume_sample(") {
        // The Stage's own form: with its readings where its `shade` takes them.
        return if super::takes_readings(text) { super::with_readings(text.to_string(), inputs.readings()) } else { text.to_string() };
    }
    // The numeric readings as data where the Stage takes them (stage DR-113; gated), as the
    // surface form's (`super::program`); elsewhere zero vectors, as before.
    let readings = inputs.readings();
    let (params, args) = if readings.is_some() { (super::READINGS_PARAMS, super::READINGS_ARGS) } else { ("", super::NO_READINGS) };
    let density = if density.is_finite() { density.clamp(0.0, DENSITY_MAX) } else { 0.0 };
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

/// A volume effect as the Stage shows it: on the item, its program marked with the steps of its
/// quality. `None` where volume effects are not shown.
pub(super) fn chosen(name: &str, text: Arc<str>, settings: &VolumeSettings, inputs: Inputs) -> Option<Chosen> {
    if !shown() {
        return None;
    }
    let program = marked(&program(&text, inputs, settings.density), settings.quality.steps());
    Some(Chosen { name: Arc::from(name), program: Arc::from(program), text, placing: Placing::Item })
}

/// The program the Stage checks for `text` typed in an editor in place of a program of
/// `effect`: a volume effect's with its mark (where volume effects are shown), else the surface
/// form (`super::program`).
pub(super) fn edited(effect: &nucleus::shader_effect::Effect, text: &str, inputs: Inputs) -> String {
    match &effect.mode {
        nucleus::shader_effect::spatial::Mode::Volume(settings) if shown() => marked(&program(text, inputs, settings.density), settings.quality.steps()),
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
        for bad in ["x\n// lince:volume steps=", "x\n// lince:volume steps=0", "x\n// lince:volume steps=65", "x\n// lince:volume steps=3x", "x\n// lince:volume steps=32\nfn f() {}"] {
            assert_eq!(steps_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_product_volume_keeps_its_lines_and_gets_a_shade_with_its_density() {
        let text = nucleus::shader_effect::spatial::VOLUME_CLOUD;
        let p = program(text, Inputs::new([240.0, 160.0], Some(3.0)), 4.0);
        assert!(p.starts_with(text));
        assert!(p.contains("struct ShaderInputs") && p.contains("fn shade(p: vec3<f32>, t: f32) -> vec4<f32>"));
        assert!(p.contains("vec2<f32>(240.0, 160.0)") && p.contains("* 4.0); }"));
        // A density that is no number, or out of range, is brought in.
        assert!(program(text, Inputs::default(), f32::NAN).contains("* 0.0); }"));
        assert!(program(text, Inputs::default(), 1.0e9).contains("* 64.0); }"));
        // The Stage's own form goes as it is.
        let own = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(p, 1.0); }";
        assert_eq!(program(own, Inputs::default(), 4.0), own);
    }
}
