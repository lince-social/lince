use super::effect::{Cadence, EffectStats};
use crate::host::Host;
use crate::stage::Stage;
use lince_wire::ItemId;
use lince_world::effect::{Diagnostic, EffectMode, Program};
use std::sync::Arc;

pub fn volume_effects() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::VOLUME_EFFECT)
}

pub(super) fn tile_program(source: &str, mode: EffectMode) -> Result<Program, Vec<Diagnostic>> {
    let with_inputs =
        lince_wire::effect_inputs::enabled() && lince_world::effect::inputs::asked(source);
    match mode {
        EffectMode::Volume { .. } if volume_effects() && with_inputs => {
            lince_world::effect::inputs::program(source, mode)
        }
        EffectMode::Volume { steps } if volume_effects() => {
            lince_world::effect::volume::program(source, steps)
        }
        EffectMode::Volume { .. } => lince_world::effect::program(source, mode),
        _ if with_inputs => lince_world::effect::inputs::program(source, mode),
        _ => lince_world::effect::program(source, mode),
    }
}

impl<H: Host> Stage<H> {
    pub fn show_volume_effect(
        &mut self,
        view: u32,
        item: ItemId,
        source: &str,
        steps: u32,
        cadence: Cadence,
        report: Option<(u64, u64)>,
    ) -> Option<Arc<EffectStats>> {
        self.with_volume_mode(steps, |stage| {
            stage.show_effect(view, item, source, cadence, report)
        })
    }

    pub fn show_volume_effect_on_material(
        &mut self,
        world: usize,
        material: u16,
        source: &str,
        steps: u32,
        cadence: Cadence,
        report: Option<(u64, u64)>,
    ) -> Option<Arc<EffectStats>> {
        self.with_volume_mode(steps, |stage| {
            stage.show_effect_on_material(world, material, source, cadence, report)
        })
    }

    fn with_volume_mode<T>(
        &mut self,
        steps: u32,
        show: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        if !volume_effects() {
            return None;
        }
        let steps = lince_world::effect::volume::steps_of(steps);
        let previous = self
            .spatial
            .effects
            .next_mode
            .replace(EffectMode::Volume { steps });
        let shown = show(self);
        self.spatial.effects.next_mode = previous;
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_gate_a_volume_is_refused_as_ever() {
        if volume_effects() {
            return;
        }
        let cloud = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(p, 1.0); }";
        let refused = tile_program(cloud, EffectMode::Volume { steps: 32 }).expect_err("refused");
        assert!(refused.iter().any(|d| d.message.contains("not available")));
        let flat =
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }";
        assert!(tile_program(flat, EffectMode::Flat).is_ok());
    }
}
