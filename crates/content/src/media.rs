//! Moving pictures in a node (`05l` §2, §3, §11; `crates/av`'s MD-29; written by the Media
//! workstream under main's one-off): a component shows a stream — a playing file, a camera, a call's
//! participant — with [`World::media`].
//!
//! Content does not see a single frame. The node allocates an image slot, hands the stream's
//! consumer end to the Stage (`ShellRequest::Stream`) and draws one `Image` prim that names the
//! slot, in a chunk of its own; the Stage latches the frame due at each of its own frames and
//! damages that chunk alone. When the node goes, the slot is dropped and the stream with it.
//! Nothing here runs per frame, and a component that shows a stream never takes a turn for it
//! (`05aa`: "It never makes Content run per frame").
//!
//! A [`MediaSource`] is how a stream reaches a component: the Program makes it around what gives the
//! frames (`lince-av`'s `Player::stream`, `Camera::preview`), and a component holds it as plain data
//! and gives it to the node. Each node made asks it for a consumer end of its own, so an item
//! that is released and built again shows the stream again while the source plays on.

use crate::image::ImageFit;
use crate::rows::NodeIdx;
use lince_wire::media::StreamSource;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// What a media node shows before its first frame, and around a picture that does not fill it;
/// a [`MediaSource::transparent`] stream's node shows nothing there.
pub const BACKDROP: u32 = crate::style::rgba(12, 14, 18, 255);

/// A stream a node can show. Cheap to clone; made by the Program, held by a component.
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
    /// A stream whose pictures are `size` (their shape is what a node fits; frames may be
    /// decoded smaller). `attach` gives a consumer end for a node that shows it, each time one
    /// is made; `None`: the stream is over, and the node shows its backdrop. It runs on the
    /// Content thread and must not block.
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

    /// The same stream, whose pictures have a transparent ground (a character, a sticker): its
    /// node draws no backdrop, so what is behind the node shows through the picture's alpha.
    pub fn transparent(mut self) -> MediaSource {
        self.transparent = true;
        self
    }

    /// The size of its pictures.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
}

/// A node that shows a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaNode {
    /// The Stage's image slot the stream's frames go to; `None`: the source gave no stream.
    pub slot: Option<u32>,
    pub size: [u32; 2],
    pub fit: ImageFit,
    /// The node draws no [`BACKDROP`]: its stream's pictures have a transparent ground.
    pub transparent: bool,
}

/// Counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaStats {
    /// Streams handed to the Stage, and slots dropped.
    pub attached: u64,
    pub dropped: u64,
}

/// Content's media nodes.
#[derive(Debug, Default)]
pub struct Medias {
    pub nodes: FxHashMap<NodeIdx, MediaNode>,
    pub stats: MediaStats,
}

impl crate::world::World {
    /// A node showing the stream `source`: laid out like a box (a fixed size, or the pictures'
    /// shape at the width it gets, with `Sizing::Fit` height) and drawn over a dark backdrop,
    /// the picture fitted as `fit` says. It is a chunk of its own, so a frame draws this
    /// picture again and nothing around it, and the size the Stage tells the decoder is this
    /// node's. The stream is shown for as long as the node lives; give the node a name for
    /// assistive technology with `Semantics { role: Role::Image, name: Some(..) }`.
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

    /// The node `n` went (its scope was disposed): its stream ends with its slot.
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

    /// Height over width of the stream a node shows.
    pub(crate) fn media_aspect(&self, n: NodeIdx) -> Option<f32> {
        let m = self.media.nodes.get(&n)?;
        Some(m.size[1].max(1) as f32 / m.size[0].max(1) as f32)
    }

    /// The width of the stream a node shows, in logical px.
    pub(crate) fn media_width(&self, n: NodeIdx) -> Option<f32> {
        Some(self.media.nodes.get(&n)?.size[0] as f32)
    }

    /// Prims of a media node: the backdrop over its box (none for a transparent stream), then the
    /// picture fitted into it.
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
    /// Keep layout and input in place while a World camera moves. Until the
    /// first view arrives, draw only the backdrop, without an unbound image.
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

    /// A full-bleed image, so the value track's fractions map directly to clip space.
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

    /// A transparent stream's node draws its picture alone, so its alpha shows what is behind the
    /// node (the Fiote portrait sat on an opaque near-black square); any other keeps its backdrop.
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
