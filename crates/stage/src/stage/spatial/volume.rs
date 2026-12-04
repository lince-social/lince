//! F5's volume mode on the Stage, first form (render's DR-93; `04c` C8 "Volume"; the old
//! `shader_effects/mesh.rs`: "the mesh and volume modes of an effect with their presets, volume
//! quality and density").
//!
//! A volume effect is an effect whose program is the user's `shade(p: vec3<f32>, t: f32)` inside
//! the engine's march (`lince_world::effect::volume`): 16, 32 or 64 steps through the unit cube
//! for each pixel of the effect's image. Everything else is the flat effect's — the worker's
//! check and pipeline, the ring of two images, the slices and their budget (a pixel's worst case
//! is the steps × the program's bound, which `TileCost::per_px` counts and `effect::fits`
//! refuses when one tile cannot fit a slice), the Surface prim at the item's row. The picture is
//! of the cube from a fixed camera; marching for a spatial view's camera against the world
//! layer's depth is not built.
//!
//! - **Quality** is the steps: 16, 32 or 64 ([`Stage::show_volume_effect`]'s `steps`, brought to
//!   one of the three).
//! - **Density** is the program's: `shade`'s alpha is the density per unit of length, 0 to 64.
//!   The Program multiplies the product's density setting into it when it adapts a Record's
//!   volume program (`crates/interface/src/effects/volume.rs`), so a changed density is a new program.
//! - **Presets and the mesh mode** need nothing here: a preset is a program's text (the Shader
//!   Castle writes it), and a mesh effect is the albedo mode (`show_effect_on_material`) or, with
//!   no material, the flat one.
//!
//! **Gated** (`lince_wire::unvalidated`, path `volume-effect`): the march program has never been
//! compiled, translated or run. Validate on lavapipe (validation and GPU-assisted validation)
//! before first real-GPU use. With the gate closed [`Stage::show_volume_effect`] shows nothing
//! and the worker refuses a volume as it always did ("Volume effects are not available yet.").

use super::effect::{Cadence, EffectStats};
use crate::host::Host;
use crate::stage::Stage;
use lince_wire::ItemId;
use lince_world::effect::{Diagnostic, EffectMode, Program};
use std::sync::Arc;

/// Whether volume effects run in this process: the gate of unvalidated GPU paths is open.
pub fn volume_effects() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::VOLUME_EFFECT)
}

/// The tile program of `source` in `mode`, on the effects worker: the World's, and for a volume
/// its march — only behind the gate; without it the World's own answer for a volume, a refusal.
///
/// A source whose `shade` takes the effect's numeric readings (render's DR-113) gets the program
/// that hands them to it (`lince_world::effect::inputs::program`: an 80-byte tile block) — only
/// behind that path's gate (`effect-inputs`), and as a volume only behind both; without it such
/// a `shade` fails the check as it always did.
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
    /// Shows a volume effect on placement `item` in view `view`: `source` is the user's WGSL
    /// (`fn shade(p: vec3<f32>, t: f32) -> vec4<f32>`: colour, and density per unit of length, at
    /// a point of the unit cube centred on the origin), marched in `steps` (16, 32 or 64: the
    /// quality) into the effect's image. Everything else as [`Stage::show_effect`]: the check on
    /// the worker, `report`, the statistics, showing it again to change its program, and
    /// [`Stage::hide_effect`] to take it away. `None` for an unknown view or item, and wherever
    /// volume effects do not run ([`volume_effects`]): then nothing is shown.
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

    /// Shows the fixed-camera volume image on a World material, using the same
    /// march and scheduling as the item's image. A floating sphere uses this
    /// image when the World cannot place a camera-relative volume.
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
