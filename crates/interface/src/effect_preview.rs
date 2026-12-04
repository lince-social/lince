//! The program of an effect preview inside an item (the old `description/shader*`; stage
//! DR-94): the `wgsl` fence of a description, drawn live by the Stage in a node of Content's
//! (`lince_content::effect_preview`).
//!
//! Content asks the Stage for a preview with the program the Stage checks; a fence holds the
//! product's WGSL. This installs what turns the one into the other
//! (`lince_content::effect_preview::Adapt`), by the functions the text defines:
//!
//! | The text defines | Shown as | The program |
//! | --- | --- | --- |
//! | `fn shade(…)` over a surface | a flat effect | `effects::program`: the product's inputs as constants, the box's size, no quantity |
//! | `fn volume_sample(…)`, or a `shade` of a `vec3<f32>` point | a volume, where volumes run | `effects::volume::program` at the product's default quality and density |
//! | `fn shade_mesh(…)`, `fn generate_vertex(…)`, `fn deform_vertex(…)` | its geometry as a picture, where mesh effects are made into geometry (the gate `mesh-effect`); else its source | — (no Stage program: `effects::mesh::preview`, installed below as `MeshPreview`) |
//!
//! The edit panel's switches apply (`lince_workspace::model::Settings`): with shader effects
//! switched off nothing is previewed (the fence shows its source), and with reduced motion a
//! preview is one image, a snapshot.
//!
//! Nothing is installed where previews are not available (the Stage's gate of unvalidated GPU
//! paths, `embedded-effect`): a fence then shows its source, as before.

use std::rc::Rc;
use std::sync::Arc;

use lince_content::effect_preview::{Adapt, Adapted};
use lince_content::reactive::{RtExt, Signal};
use lince_content::world::World;
use lince_workspace::model::Settings;

use crate::effects::{self, Inputs};

/// What a text is previewed as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Surface,
    Volume,
    /// A mesh program: not previewed.
    Mesh,
}

/// The kind of preview a fence's text asks for, by the functions it defines.
pub fn kind(text: &str) -> Kind {
    if ["fn shade_mesh(", "fn generate_vertex(", "fn deform_vertex("]
        .iter()
        .any(|f| text.contains(f))
    {
        return Kind::Mesh;
    }
    if text.contains("fn volume_sample(") {
        return Kind::Volume;
    }
    if let Some(at) = text.find("fn shade(") {
        let params = &text[at..];
        let params = &params[..params.find(')').unwrap_or(params.len())];
        if params.contains("vec3<f32>") {
            return Kind::Volume;
        }
    }
    Kind::Surface
}

/// The program the Stage checks for a fence's `text` previewed in a box of `size` logical px,
/// and its march; one image when `frozen`. `None` for a text that is not previewed.
pub fn adapt(text: &str, size: [f32; 2], frozen: bool) -> Option<Adapted> {
    let inputs = Inputs::new(size, None);
    match kind(text) {
        Kind::Mesh => None,
        Kind::Volume => {
            if !effects::volume::shown() {
                return None;
            }
            let settings = nucleus::shader_effect::spatial::VolumeSettings::default();
            Some(Adapted {
                program: Arc::from(effects::volume::program(text, inputs, settings.density)),
                steps: settings.quality.steps(),
                frozen,
            })
        }
        Kind::Surface => Some(Adapted {
            program: Arc::from(effects::program(text, inputs)),
            steps: 0,
            frozen,
        }),
    }
}

/// Installs the adapter, once, over the workspace model's settings. Nothing where previews are
/// not available.
pub fn install(w: &mut World, settings: Signal<Settings>) {
    if effects::mesh::shown() {
        w.set_ext(Rc::new(lince_content::effect_preview::MeshPreview(
            Rc::new(
                move |w: &mut World,
                      parent: lince_content::rows::NodeIdx,
                      text: &Arc<str>,
                      size: [u32; 2]| {
                    if kind(text) != Kind::Mesh
                        || !w.peek(settings).is_none_or(|s| s.shader_effects)
                    {
                        return None;
                    }
                    let inputs = Inputs {
                        size: [size[0] as f32, size[1] as f32],
                        quantity: None,
                        still: w.peek(settings).is_some_and(|s| s.reduced_motion),
                        ..Default::default()
                    };
                    effects::mesh::preview(
                        w,
                        parent,
                        effects::mesh::Plan::of_text(text, inputs),
                        size,
                    )
                },
            ),
        )));
    }
    if !lince_content::effect_preview::available() {
        return;
    }
    w.set_ext(Rc::new(Adapt(Rc::new(
        move |w: &mut World, text: &str, size: [f32; 2]| {
            let (effects, reduced) = w
                .peek(settings)
                .map_or((true, false), |s| (s.shader_effects, s.reduced_motion));
            if !effects {
                return None;
            }
            adapt(text, size, reduced)
        },
    ))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_previewed_by_the_functions_it_defines() {
        assert_eq!(
            kind(
                "fn shade(uv: vec2<f32>, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }"
            ),
            Kind::Surface
        );
        assert_eq!(
            kind(
                "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }"
            ),
            Kind::Surface
        );
        assert_eq!(
            kind(nucleus::shader_effect::spatial::VOLUME_CLOUD),
            Kind::Volume
        );
        assert_eq!(
            kind("fn shade(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(p, 1.0); }"),
            Kind::Volume
        );
        assert_eq!(
            kind(nucleus::shader_effect::spatial::MESH_SHADE),
            Kind::Mesh
        );
        assert_eq!(
            kind(nucleus::shader_effect::spatial::GENERATED_TRIANGLE),
            Kind::Mesh
        );
        assert_eq!(kind(""), Kind::Surface);
    }

    #[test]
    fn a_surface_text_gets_the_boxs_size_and_a_mesh_text_no_program() {
        let text = "fn shade(uv: vec2<f32>, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(uv, inputs.time, 1.0); }";
        let a = adapt(text, [640.0, 280.0], false).expect("a surface program");
        assert_eq!((a.steps, a.frozen), (0, false));
        assert!(adapt(text, [640.0, 280.0], true).is_some_and(|a| a.frozen));
        assert!(
            a.program.contains("vec2<f32>(640.0, 280.0)")
                && a.program.contains("fn shade(uv: vec2<f32>, t: f32)")
        );
        assert!(
            adapt(
                nucleus::shader_effect::spatial::MESH_SHADE,
                [640.0, 280.0],
                false
            )
            .is_none()
        );
    }
}
