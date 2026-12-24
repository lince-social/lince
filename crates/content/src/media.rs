use crate::image::ImageFit;
use crate::rows::NodeIdx;
use lince_wire::media::StreamSource;
use rustc_hash::FxHashMap;
use std::sync::Arc;

pub const BACKDROP: u32 = crate::style::rgba(12, 14, 18, 255);

#[derive(Clone)]
pub struct MediaSource {
    size: [u32; 2],
    transparent: bool,
    attach: Arc<dyn Fn() -> Option<StreamSource> + Send + Sync>,
}

impl std::fmt::Debug for MediaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaSource")
            .field("size", &self.size)
            .field("transparent", &self.transparent)
            .finish_non_exhaustive()
    }
}

impl MediaSource {
    pub fn new(
        size: [u32; 2],
        attach: impl Fn() -> Option<StreamSource> + Send + Sync + 'static,
    ) -> MediaSource {
        MediaSource {
            size,
            transparent: false,
            attach: Arc::new(attach),
        }
    }

    pub fn transparent(mut self) -> MediaSource {
        self.transparent = true;
        self
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaNode {
    pub slot: Option<u32>,
    pub size: [u32; 2],
    pub fit: ImageFit,
    pub transparent: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaStats {
    pub attached: u64,
    pub dropped: u64,
}

#[derive(Debug, Default)]
pub struct Medias {
    pub nodes: FxHashMap<NodeIdx, MediaNode>,
    pub stats: MediaStats,
}

impl crate::world::World {
    pub fn media(
        &mut self,
        parent: NodeIdx,
        l: crate::style::LayoutStyle,
        v: crate::style::Visual,
        source: &MediaSource,
        fit: ImageFit,
    ) -> NodeIdx {
        let n = self.owner_node(parent, crate::rows::NodeKind::Box, l, v);
        let slot = (source.attach)().map(|stream| {
            let slot = self.images.alloc_slot();
            self.shell.push(lince_wire::ShellRequest::Stream {
                slot,
                source: stream,
            });
            self.media.stats.attached += 1;
            slot
        });
        self.media.nodes.insert(
            n,
            MediaNode {
                slot,
                size: source.size,
                fit,
                transparent: source.transparent,
            },
        );
        self.rows
            .semantics
            .entry(n)
            .or_insert(crate::rows::Semantics {
                role: crate::rows::Role::Image,
                ..Default::default()
            });
        n
    }

    pub(crate) fn media_node_released(&mut self, n: NodeIdx) {
        if self.media.nodes.is_empty() {
            return;
        }
        if let Some(MediaNode {
            slot: Some(slot), ..
        }) = self.media.nodes.remove(&n)
        {
            self.shell
                .push(lince_wire::ShellRequest::DropImage { slot });
            self.media.stats.dropped += 1;
        }
    }

    pub(crate) fn media_aspect(&self, n: NodeIdx) -> Option<f32> {
        let m = self.media.nodes.get(&n)?;
        Some(m.size[1].max(1) as f32 / m.size[0].max(1) as f32)
    }

    pub(crate) fn media_width(&self, n: NodeIdx) -> Option<f32> {
        Some(self.media.nodes.get(&n)?.size[0] as f32)
    }

    pub(crate) fn media_prims(
        &self,
        n: NodeIdx,
        pos: [f32; 2],
        size: [f32; 2],
        node: u32,
        clip: u32,
    ) -> Vec<lince_wire::Prim> {
        let mut out = Vec::new();
        let Some(m) = self.media.nodes.get(&n) else {
            return out;
        };
        let (x, y, w, h) = (pos[0], pos[1], size[0], size[1]);
        let rect = match m.fit {
            ImageFit::Contain => {
                let (pw, ph) = (m.size[0].max(1) as f32, m.size[1].max(1) as f32);
                let k = (w / pw).min(h / ph);
                [
                    x + (w - pw * k) * 0.5,
                    y + (h - ph * k) * 0.5,
                    pw * k,
                    ph * k,
                ]
            }
            ImageFit::Fill => [x, y, w, h],
        };
        if !m.transparent {
            out.push(lince_wire::Prim::rect(
                lince_wire::Kind::Rect,
                [x, y, w, h],
                BACKDROP,
                lince_wire::prim_flags::OPAQUE,
                lince_wire::StyleId(0),
                node,
                clip,
            ));
        }
        if let Some(slot) = m.slot {
            out.push(lince_wire::Prim::surface(
                lince_wire::Kind::Image,
                rect,
                slot,
                0xFFFF_FFFF,
                0,
                node,
                clip,
            ));
        }
        out
    }
}

pub use lince_wire::scale::{ScaleDeadline, ScaleView};

impl crate::world::World {
    pub fn scale_layer(&mut self, parent: NodeIdx, size: [u32; 2]) -> NodeIdx {
        use crate::style::{LayoutStyle, Sizing, Visual};
        let n = self.owner_node(
            parent,
            crate::rows::NodeKind::Box,
            LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fit),
            Visual::NONE,
        );
        self.media.nodes.insert(
            n,
            MediaNode {
                slot: None,
                size,
                fit: ImageFit::Fill,
                transparent: false,
            },
        );
        n
    }

    pub fn update_scale_view(&mut self, node: NodeIdx, view: Arc<ScaleView>) {
        self.update_timed_scale_view(node, view, None);
    }

    pub fn update_timed_scale_view(
        &mut self,
        node: NodeIdx,
        view: Arc<ScaleView>,
        timing: Option<Arc<ScaleDeadline>>,
    ) {
        let Some(media) = self.media.nodes.get_mut(&node) else {
            return;
        };
        let slot = match media.slot {
            Some(slot) => slot,
            None => {
                let slot = self.images.alloc_slot();
                media.slot = Some(slot);
                self.media.stats.attached += 1;
                self.paint_dirty.insert(self.rows.boundary[node as usize]);
                slot
            }
        };
        self.shell
            .push(lince_wire::ShellRequest::ScaleView { slot, view, timing });
    }

    pub fn on_scale_pick(&mut self, node: NodeIdx, pick: impl Fn(&mut Self, [f32; 2]) + 'static) {
        use crate::rows::ValueSpec;
        self.rows.handlers.entry(node).or_default().value = Some((
            ValueSpec {
                axes: [true; 2],
                steps: [0; 2],
                thumb: None,
            },
            std::rc::Rc::new(move |w, _, at, phase| {
                if matches!(phase, lince_wire::event::ValuePhase::Begin) {
                    pick(w, at);
                }
            }),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transparent_stream_draws_no_backdrop_and_an_opaque_one_keeps_it() {
        let mut w = crate::world::tests::world();
        let source = MediaSource::new([64, 64], || None);
        assert!(!source.transparent && source.clone().transparent().transparent);
        for (n, transparent) in [(1, false), (2, true)] {
            w.media.nodes.insert(
                n,
                MediaNode {
                    slot: Some(7),
                    size: [64, 64],
                    fit: ImageFit::Contain,
                    transparent,
                },
            );
        }
        let kinds = |n| {
            w.media_prims(n, [0.0, 0.0], [56.0, 56.0], 0, 0)
                .iter()
                .map(|p| (p.kind_bits(), p.colour))
                .collect::<Vec<_>>()
        };
        let rect = lince_wire::Kind::Rect as u32;
        let image = lince_wire::Kind::Image as u32;
        assert_eq!(kinds(1).iter().map(|k| k.0).collect::<Vec<_>>(), [rect, image]);
        assert_eq!(kinds(1)[0].1, BACKDROP);
        assert_eq!(kinds(2).iter().map(|k| k.0).collect::<Vec<_>>(), [image]);
    }
}
