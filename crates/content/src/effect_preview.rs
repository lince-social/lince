use crate::image::ImageFit;
use crate::media::MediaNode;
use crate::rows::NodeIdx;
use crate::style::{LayoutStyle, Visual};
use crate::world::World;
use std::rc::Rc;
use std::sync::Arc;

pub const BOX_MAX: u32 = 4096;
pub const SOURCE_MAX: usize = 80 << 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Adapted {
    pub program: Arc<str>,
    pub steps: u32,
    pub frozen: bool,
}

#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct Adapt(pub Rc<dyn Fn(&mut World, &str, [f32; 2]) -> Option<Adapted>>);

#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct MeshPreview(pub Rc<dyn Fn(&mut World, NodeIdx, &Arc<str>, [u32; 2]) -> Option<NodeIdx>>);

#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct RecordInset(pub Rc<dyn Fn(&mut World, crate::vocab::ItemId) -> f32>);

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub text: Arc<str>,
    pub size: [u32; 2],
    pub frozen: bool,
    pub effect: u64,
}

impl Preview {
    pub fn report(&self) -> (u64, u64) {
        (self.effect, lince_wire::source_revision(&self.text))
    }
}

pub fn available() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::EMBEDDED_EFFECT)
}

impl World {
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
