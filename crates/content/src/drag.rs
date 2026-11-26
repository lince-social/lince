//! Native content dragged out of the canvas into programs (stage DS-43, the mirror of a drop on
//! the canvas, `05d` §11): a card's text, a file a component holds a grant for.
//!
//! A component says what a control can be dragged as ([`World::drag_out`]). When a press on it
//! has travelled 5 px (`01`: "content drags start after 5 px"), Content builds the offer — only
//! then — and asks the Stage ([`ShellRequest::DragOut`]); the Stage honours it while it still
//! holds the press's grab, ends the press for Content as a `Cancel`, and lets the pointer drive
//! the drag over programs as it drives theirs. Where the drag ended comes back
//! (`UiEvent::DragOutEnded`): the control hears it ([`DragEnd`]), and a drag that ended on the
//! canvas is a native drop every tool hears ([`ShellEvent::Dropped`]): the element under the
//! release, or the canvas at a world point. A file goes as its grant's source; only the Program
//! turns it into a `file://` URI, on a drop onto a program, and the path never comes back.

use crate::rows::NodeIdx;
use crate::world::{ShellEvent, World};
use lince_wire::{DragActions, DragBytes, DragData, DropAt, ItemId, NodeRef, ShellRequest};
use std::rc::Rc;
use std::sync::Arc;

/// The travel, in logical px on the screen, after which a press on a control that can be dragged
/// out becomes a drag.
pub const DRAG_TRAVEL: f32 = 5.0;

/// What a drag out of the canvas offers programs: kinds of data, and what a target may do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DragOffer {
    pub data: Vec<DragData>,
    pub actions: DragActions,
}

impl DragOffer {
    /// The MIME type of plain text.
    pub const TEXT: &'static str = "text/plain;charset=utf-8";
    /// The MIME type of files, as a list of URIs.
    pub const FILES: &'static str = "text/uri-list";

    /// Text, to copy.
    pub fn text(text: &str) -> DragOffer {
        DragOffer::bytes(DragOffer::TEXT, Arc::from(text.as_bytes()))
    }

    /// A file a component holds a grant for, by the grant's source (`file:<token>[/<path>]`), to
    /// copy: the Program offers its `file://` URI on a drop onto a program.
    pub fn file(source: &str) -> DragOffer {
        DragOffer { data: vec![DragData { mime: DragOffer::FILES.into(), data: DragBytes::Grant(source.into()) }], actions: DragActions { copy: true, move_: false } }
    }

    /// Bytes of one MIME type (a picture's PNG), to copy.
    pub fn bytes(mime: &str, bytes: Arc<[u8]>) -> DragOffer {
        DragOffer { data: vec![DragData { mime: mime.into(), data: DragBytes::Bytes(bytes) }], actions: DragActions { copy: true, move_: false } }
    }

    /// This offer and `other`'s kinds of data too (a card as text and as a file).
    pub fn and(mut self, other: DragOffer) -> DragOffer {
        self.data.extend(other.data);
        self.actions.copy |= other.actions.copy;
        self.actions.move_ |= other.actions.move_;
        self
    }

    /// The text this offer carries, if any (a native drop's reader).
    pub fn text_of(data: &[DragData]) -> Option<&str> {
        data.iter().find_map(|d| match &d.data {
            DragBytes::Bytes(b) if d.mime.starts_with("text/plain") => std::str::from_utf8(b).ok(),
            _ => None,
        })
    }
}

/// Builds what control `node` is dragged as, when its drag begins; `None`: not now.
pub type DragOutFn = Rc<dyn Fn(&mut World, NodeIdx) -> Option<DragOffer>>;

/// Where a drag out of a control ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragEnd {
    /// Over a program (it took the data or refused it), or cancelled.
    Elsewhere,
    /// On the canvas: a native drop, at the element under the release or at a world point.
    Canvas(DropAt),
}

/// What a control does when its drag out ended.
pub type DragEndFn = Rc<dyn Fn(&mut World, NodeIdx, DragEnd)>;

/// A press that may become a drag out, and the drag out the Stage was asked for.
#[derive(Default)]
pub struct Drags {
    /// (item, control, where the travel is counted from in the item's space: the press's point
    /// when its region lies in the item's own space, else the first motion's).
    press: Option<(ItemId, NodeIdx, Option<[f32; 2]>)>,
    /// (item, control, what was offered), until the Stage says it ended.
    active: Option<(ItemId, NodeIdx, Vec<DragData>)>,
}

impl Drags {
    /// Whether a drag out is under way.
    pub fn active(&self) -> bool {
        self.active.is_some()
    }
}

impl World {
    /// Control `node` can be dragged out of the canvas into programs as what `offer` builds when
    /// its drag begins (a press that travelled [`DRAG_TRAVEL`]); `end` hears where it ended. A
    /// press that does not travel stays a press (a click, a caret).
    pub fn drag_out(&mut self, node: NodeIdx, offer: DragOutFn, end: Option<DragEndFn>) {
        let h = self.rows.handlers.entry(node).or_default();
        h.drag_out = Some(offer);
        h.drag_end = end;
        self.hit_dirty.insert(self.rows.item[node as usize]);
    }

    /// A press on `n` of `item` at `local` (in its region's space): the travel to a drag out is
    /// counted from it.
    pub(crate) fn drag_press(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        self.drags.press = None;
        if !self.rows.handlers.get(&n).is_some_and(|h| h.drag_out.is_some()) {
            return;
        }
        // Motion comes in the item's space; the press's point is in its region's, which is the
        // item's own when the region lies in slot 0.
        let from = self.region_of(n).filter(|r| r.1 == 0).map(|_| local);
        self.drags.press = Some((item, n, from));
    }

    /// The pointer moved while the press on `n` is held (`local` in the item's space): past the
    /// travel, the drag out begins.
    pub(crate) fn drag_motion(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        let Some((pi, pn, from)) = self.drags.press else {
            return;
        };
        if (pi, pn) != (item, n) || !self.rows.is_live(n) {
            return;
        }
        let Some(from) = from else {
            self.drags.press = Some((pi, pn, Some(local)));
            return;
        };
        let scale = self.items.get(&item).map_or(1.0, |i| if i.scale > 0.0 { i.scale } else { 1.0 });
        let (dx, dy) = ((local[0] - from[0]) * scale, (local[1] - from[1]) * scale);
        if dx * dx + dy * dy < DRAG_TRAVEL * DRAG_TRAVEL {
            return;
        }
        // One try per press: the offer is built now, and only now.
        self.drags.press = None;
        let Some(f) = self.rows.handlers.get(&n).and_then(|h| h.drag_out.clone()) else {
            return;
        };
        let Some(offer) = f(self, n).filter(|o| !o.data.is_empty()) else {
            return;
        };
        self.drags.active = Some((item, n, offer.data.clone()));
        self.shell.push(ShellRequest::DragOut { item, node: NodeRef(n), offer: offer.data, actions: offer.actions });
    }

    /// The press ended (released, or cancelled because the drag began): no travel is counted.
    pub(crate) fn drag_press_over(&mut self) {
        self.drags.press = None;
    }

    /// The drag out of `item` ended (`UiEvent::DragOutEnded`): its control hears where, and a
    /// drop on the canvas is a native drop every tool hears.
    pub(crate) fn drag_out_ended(&mut self, item: ItemId, dropped: Option<DropAt>) {
        let Some((ai, n, data)) = self.drags.active.take() else {
            return;
        };
        if ai != item {
            self.drags.active = Some((ai, n, data));
            return;
        }
        let end = dropped.map_or(DragEnd::Elsewhere, DragEnd::Canvas);
        if self.rows.is_live(n)
            && self.rows.item[n as usize] == item
            && let Some(f) = self.rows.handlers.get(&n).and_then(|h| h.drag_end.clone())
        {
            f(self, n, end);
        }
        if let Some(at) = dropped {
            self.shell_event(&ShellEvent::Dropped { from: item, at, data });
        }
    }
}
