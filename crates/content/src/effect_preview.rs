//! A live shader effect in a node (the old `description/shader*`: the `wgsl` fence's preview
//! inside a description; stage DR-94).
//!
//! Content does not see a single image. The node is a media node whose pictures come from the
//! Stage's effects instead of a stream: it allocates an image slot, asks the Stage to draw the
//! effect into it (`ShellRequest::EffectPreview`) and draws one `Image` prim that names the slot,
//! in a chunk of its own, stretched over its box; the Stage damages that chunk alone at each new
//! image. When the node goes its slot is dropped (`media_node_released`) and the effect with it.
//! Nothing here runs per frame.
//!
//! - **The program** the Stage checks is the Stage's subset (`fn shade(uv: vec2<f32>, t: f32)`,
//!   or a volume's `fn shade(p: vec3<f32>, t: f32)`). A component gives the user's text; the Program
//!   turns it into that program with an [`Adapt`] it installs (`World::set_ext`): the product's
//!   inputs as constants, a volume's steps. With none installed the text goes as it is, flat.
//! - **The check's findings** come back as `ShellEvent::EffectChecked { effect, revision, .. }`
//!   with the node's [`Preview::report`]: `effect` is the id the component gave, `revision` the
//!   revision of the user's text (`lince_wire::source_revision`).
//!
//! **Gated.** The Stage draws embedded effects only behind its gate of unvalidated GPU paths
//! (`lince_wire::unvalidated`, path `embedded-effect`). With the gate closed
//! [`World::effect_preview`] builds nothing and returns `None`: the component shows what it showed
//! before (a description shows the fence's source).

use crate::image::ImageFit;
use crate::media::MediaNode;
use crate::rows::NodeIdx;
use crate::style::{LayoutStyle, Visual};
use crate::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// The largest side of a preview's box, logical px.
pub const BOX_MAX: u32 = 4096;
/// The longest text asked of the Stage, bytes: the effect check's own limit (64 KiB) with room
/// for what an [`Adapt`] appends.
pub const SOURCE_MAX: usize = 80 << 10;

/// The program the Stage checks for a user's text, and how it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapted {
    /// The Stage's subset of WGSL: the user's lines first, so findings name the user's lines.
    pub program: Arc<str>,
    /// A volume's march: 16, 32 or 64; 0 for a flat effect.
    pub steps: u32,
    /// One image and no more, whatever the component asked (reduced motion).
    pub frozen: bool,
}

/// Turns a user's effect text into the program the Stage checks, for a preview of `size` logical
/// px: found in the World (`World::set_ext`), installed by the Program. `None`: the text is not
/// previewed (a mode the Stage does not draw, effects switched off), and the component shows its
/// source.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct Adapt(pub Rc<dyn Fn(&mut World, &str, [f32; 2]) -> Option<Adapted>>);

/// Builds the preview of a text the Stage draws no effect for — a mesh program: its shape,
/// generated triangles and deformation as a picture, with its own controls — under a parent,
/// for a box of the given size in logical px (stage DR-104). Found in the World
/// (`World::set_ext`), installed by the Program where mesh effects are made into geometry (the
/// gate `mesh-effect`). `None`: the text is not one it previews, and the component shows its source.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct MeshPreview(pub Rc<dyn Fn(&mut World, NodeIdx, &Arc<str>, [u32; 2]) -> Option<NodeIdx>>);

/// North-side space reserved in a Record presentation for a separate, placed
/// effect. The host returns its current height including the authored gap.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct RecordInset(pub Rc<dyn Fn(&mut World, crate::vocab::ItemId) -> f32>);

/// What a preview node is asked to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// The user's text.
    pub text: Arc<str>,
    /// The node's box, logical px: the image's shape and, at the view's scale, its size.
    pub size: [u32; 2],
    /// One image and no more (a snapshot).
    pub frozen: bool,
    /// The id the check's findings come back with (`ShellEvent::EffectChecked::effect`).
    pub effect: u64,
}

impl Preview {
    /// What `ShellEvent::EffectChecked` carries for this preview's text: `(effect, revision)`.
    pub fn report(&self) -> (u64, u64) {
        (self.effect, lince_wire::source_revision(&self.text))
    }
}

/// Whether effect previews are built in this process.
pub fn available() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::EMBEDDED_EFFECT)
}

impl World {
    /// A node showing the live effect `preview` over its box, laid out like a media node (a
    /// fixed size, or the box's shape at the width it gets). `None`, and nothing built, where
    /// previews are not available ([`available`]), for a box with an empty side, for a text
    /// longer than the Stage takes, and for a text the installed [`Adapt`] cannot turn into a
    /// program. The effect is shown for as long as the node lives.
    pub fn effect_preview(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        preview: &Preview,
    ) -> Option<NodeIdx> {
        self.build_effect_preview(parent, l, v, preview, |world, box_px| {
            match world.ext::<Adapt>() {
                Some(adapt) => (adapt.0)(world, &preview.text, box_px),
                None => Some(Adapted {
                    program: preview.text.clone(),
                    steps: 0,
                    frozen: false,
                }),
            }
        })
    }

    /// Show a Record's prepared program while reporting findings against its authored text.
    /// The caller supplies its Record-specific inputs and volume settings.
    pub fn effect_preview_adapted(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        preview: &Preview,
        adapted: &Adapted,
    ) -> Option<NodeIdx> {
        if adapted.steps > 0
            && !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::VOLUME_EFFECT)
        {
            return None;
        }
        self.build_effect_preview(parent, l, v, preview, |_, _| Some(adapted.clone()))
    }

    fn build_effect_preview(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        preview: &Preview,
        adapt: impl FnOnce(&mut World, [f32; 2]) -> Option<Adapted>,
    ) -> Option<NodeIdx> {
        if !available()
            || preview.size[0] == 0
            || preview.size[1] == 0
            || preview.text.len() > SOURCE_MAX
        {
            return None;
        }
        let size = [preview.size[0].min(BOX_MAX), preview.size[1].min(BOX_MAX)];
        let box_px = [size[0] as f32, size[1] as f32];
        let adapted = adapt(self, box_px)?;
        if adapted.program.len() > SOURCE_MAX {
            return None;
        }
        let n = self.owner_node(parent, crate::rows::NodeKind::Box, l, v);
        let item = self.rows.item[n as usize];
        let slot = self.images.alloc_slot();
        self.shell.push(lince_wire::ShellRequest::EffectPreview {
            slot,
            item,
            source: adapted.program.as_ref().into(),
            steps: adapted.steps,
            size: box_px,
            frozen: preview.frozen || adapted.frozen,
            report: Some(preview.report()),
        });
        self.media.nodes.insert(
            n,
            MediaNode {
                slot: Some(slot),
                size,
                fit: ImageFit::Fill,
                transparent: false,
            },
        );
        self.rows
            .semantics
            .entry(n)
            .or_insert(crate::rows::Semantics {
                role: crate::rows::Role::Image,
                ..Default::default()
            });
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_previews_report_names_its_effect_and_its_texts_revision() {
        let p = Preview {
            text: Arc::from(
                "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }",
            ),
            size: [320, 180],
            frozen: false,
            effect: 7,
        };
        assert_eq!(p.report(), (7, lince_wire::source_revision(&p.text)));
        let edited = Preview {
            text: Arc::from(
                "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }",
            ),
            ..p.clone()
        };
        assert_ne!(edited.report().1, p.report().1);
    }
}
