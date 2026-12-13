//! Native content dragged out of the canvas into programs (stage DS-43, the mirror of a drop on
//! the canvas, `05d` §11): a card's text, a file a component holds a grant for.
//!
//! A component says what a control can be dragged as ([`World::drag_out`]). When a press on it
//! has travelled 5 px (`01`: "content drags start after 5 px"), Content builds the offer — only
//! then — and asks the Stage ([`ShellRequest::DragOut`]); the Stage honours it while it still
//! holds the press's grab, ends the press for Content as a `Cancel`, and lets the pointer drive
//! the drag over programs as it drives theirs. How the drag ended comes back, once: cancelled,
//! refused or dropped on the canvas (`UiEvent::DragOutEnded`), or released over a program window
//! that then finished with it (`UiEvent::DragOutFinished`, stage DS-65). The control hears it
//! ([`DragEnd`]): a program that took the content away ([`DragEnd::Moved`], only when the offer
//! allowed it, [`DragOffer::moving`]) leaves the control to remove what it offered, as at a move's
//! end. A drag that ended on the canvas is a native drop every component hears
//! ([`ShellEvent::Dropped`]): the element under the release, or the canvas at a world point. A
//! file goes as its grant's source; only the Program turns it into a `file://` URI, on a drop onto
//! a program, and the path never comes back.

use crate::rows::NodeIdx;
use crate::world::{ShellEvent, World};
use lince_wire::{
    DragActions, DragBytes, DragData, DropAction, DropAt, ItemId, NodeRef, PreviewAt, ShellRequest,
};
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
        DragOffer {
            data: vec![DragData {
                mime: DragOffer::FILES.into(),
                data: DragBytes::Grant(source.into()),
            }],
            actions: DragActions {
                copy: true,
                move_: false,
            },
        }
    }

    /// Bytes of one MIME type (a picture's PNG), to copy.
    pub fn bytes(mime: &str, bytes: Arc<[u8]>) -> DragOffer {
        DragOffer {
            data: vec![DragData {
                mime: mime.into(),
                data: DragBytes::Bytes(bytes),
            }],
            actions: DragActions {
                copy: true,
                move_: false,
            },
        }
    }

    /// This offer, which a program may also take away (`DragActions::move_`): the control's
    /// [`DragEndFn`] then hears [`DragEnd::Moved`] and removes what it offered.
    pub fn moving(mut self) -> DragOffer {
        self.actions.move_ = true;
        self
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

/// How a drag out of a control ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragEnd {
    /// Nothing was taken: cancelled, refused, or the program it was released over gave it up.
    Cancelled,
    /// The program it was released over took a copy.
    Copied,
    /// The program it was released over took it away, which the offer allowed
    /// ([`DragOffer::moving`]): the control removes what it offered, as at a move's end.
    Moved,
    /// On the canvas: a native drop, at the element under the release or at a world point.
    Canvas(DropAt),
}

/// What a control does when its drag out ended.
pub type DragEndFn = Rc<dyn Fn(&mut World, NodeIdx, DragEnd)>;

/// What a drag onto a live preview moves, and the element that follows the pointer meanwhile —
/// the floating card, made by then (`World::preview_drag`, stage DS-81).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewDragStart {
    pub carry: ItemId,
    pub follower: Option<ItemId>,
}

/// Builds what a drag of control `node` onto a live preview moves, when its drag begins (a press
/// that travelled [`DRAG_TRAVEL`]); `None`: not now.
pub type PreviewDragFn = Rc<dyn Fn(&mut World, NodeIdx) -> Option<PreviewDragStart>>;

/// What a control hears of its drag onto a live preview (stage DS-81).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewDragEvent {
    /// The live preview under the pointer (none between them) and the pointer in the item's space
    /// (logical px): at the start and whenever either changes, at most once a Stage turn.
    Over {
        over: Option<PreviewAt>,
        at: [f32; 2],
    },
    /// The drag ended: released over this preview of another workspace, and the move of `carry`
    /// was asked of the Program — which may still refuse it (`ShellEvent::CommandRefused` with
    /// `command::PREVIEW_MOVE`) — or nothing moved (`None`: released elsewhere, cancelled by
    /// `Escape`, abandoned). The Stage has hidden the follower.
    Ended {
        carry: ItemId,
        moved: Option<PreviewAt>,
    },
}

/// What a control does as its drag onto a live preview goes on and ends.
pub type PreviewHearFn = Rc<dyn Fn(&mut World, NodeIdx, PreviewDragEvent)>;

/// A press that may become a drag out, and the drag out the Stage was asked for.
#[derive(Default)]
pub struct Drags {
    /// (item, control, where the travel is counted from in the item's space: the press's point
    /// when its region lies in the item's own space, else the first motion's).
    press: Option<(ItemId, NodeIdx, Option<[f32; 2]>)>,
    /// (item, control, what was offered, what a target may do), until the Stage says it ended.
    active: Option<(ItemId, NodeIdx, Vec<DragData>, DragActions)>,
    /// A press on a field's selection that has not travelled: the field and where its caret goes
    /// if the press stays a click (C-114).
    field_click: Option<(NodeIdx, [f32; 2])>,
    /// The field whose selection a drag out offers, the byte offset it started at and its text:
    /// what a move takes away.
    field_offer: Option<(NodeIdx, usize, String)>,
    /// (item, control) of the drag onto a live preview the Stage was asked for, until it ends.
    preview: Option<(ItemId, NodeIdx)>,
    /// The press held on a control that hears it (`held.rs`).
    pub(crate) held: Option<crate::held::HeldPress>,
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

    /// Control `node` can be dragged onto a live preview of a workspace (stage DS-81; Overview's
    /// item buttons, OV24): when a press on it has travelled [`DRAG_TRAVEL`], `start` says what
    /// moves and which element follows the pointer — called then, and only then, so the follower
    /// can be made on demand — and the Stage takes the press over: it shows the follower below
    /// and right of the pointer, `Escape` cancels the drag, and a release over a preview of
    /// another workspace asks the Program for the move. `hear` hears the preview under the pointer
    /// as it changes and the end ([`PreviewDragEvent`]). A press that does not travel stays a
    /// press (a click).
    pub fn preview_drag(
        &mut self,
        node: NodeIdx,
        start: PreviewDragFn,
        hear: Option<PreviewHearFn>,
    ) {
        let h = self.rows.handlers.entry(node).or_default();
        h.preview_drag = Some(start);
        h.preview_hear = hear;
        self.hit_dirty.insert(self.rows.item[node as usize]);
    }

    /// A reviewed native drop uses the normal lazy offer and the normal
    /// receiver. Never synthesize a program's acknowledgement or a move.
    pub fn drop_control(&mut self, n: NodeIdx, at: DropAt) -> Result<(), String> {
        if !self.control_permitted(n)
            || self.pressed.is_some()
            || self.drags.active.is_some()
            || self.drags.preview.is_some()
            || self.drags.press.is_some()
        {
            return Err("Finish the active interaction first".into());
        }
        if !at.world.iter().all(|x| x.is_finite())
            || at.over_item.is_some_and(|target| {
                !self.items.get(&target).is_some_and(|it| it.is_live()) || self.is_inert(target)
            })
        {
            return Err("Choose a live drop target".into());
        }
        let item = self.rows.item[n as usize];
        let build = self
            .rows
            .handlers
            .get(&n)
            .and_then(|h| h.drag_out.clone())
            .ok_or("No drag offer")?;
        let offer = build(self, n)
            .filter(|o| !o.data.is_empty())
            .ok_or("Drag unavailable")?;
        self.drags.active = Some((item, n, offer.data, offer.actions));
        self.drag_out_ended(item, Some(at));
        Ok(())
    }

    /// A press on `n` of `item` at `local` (in its region's space): the travel to a drag out is
    /// counted from it.
    pub(crate) fn drag_press(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        self.drags.press = None;
        if !self
            .rows
            .handlers
            .get(&n)
            .is_some_and(|h| h.drag_out.is_some() || h.preview_drag.is_some())
        {
            return;
        }
        let from = self.region_of(n).filter(|r| r.1 == 0).map(|_| local);
        self.drags.press = Some((item, n, from));
    }

    /// A press on field `n`'s selection at `local` (its region's space), at field point `at`: it
    /// drags the selection out once it travels, and puts the caret at `at` if it stays a click
    /// (C-114).
    pub(crate) fn field_drag_press(
        &mut self,
        item: ItemId,
        n: NodeIdx,
        local: [f32; 2],
        at: [f32; 2],
    ) {
        let from = self.region_of(n).filter(|r| r.1 == 0).map(|_| local);
        self.drags.press = Some((item, n, from));
        self.drags.field_click = Some((n, at));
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
        let scale = self
            .items
            .get(&item)
            .map_or(1.0, |i| if i.scale > 0.0 { i.scale } else { 1.0 });
        let (dx, dy) = ((local[0] - from[0]) * scale, (local[1] - from[1]) * scale);
        if dx * dx + dy * dy < DRAG_TRAVEL * DRAG_TRAVEL {
            return;
        }
        self.drags.press = None;
        if self.drags.field_click.is_none_or(|c| c.0 != n)
            && let Some(f) = self
                .rows
                .handlers
                .get(&n)
                .and_then(|h| h.preview_drag.clone())
        {
            if let Some(s) = f(self, n) {
                self.drags.preview = Some((item, n));
                self.shell.push(ShellRequest::PreviewDrag {
                    item,
                    node: NodeRef(n),
                    carry: s.carry,
                    follower: s.follower,
                });
            }
            return;
        }
        let offer = if self.drags.field_click.is_some_and(|c| c.0 == n) {
            self.drags.field_click = None;
            let sel = self.fields.get(&n).and_then(|fs| fs.field.selected());
            sel.map(|(at, text)| {
                let o = DragOffer::text(&text).moving();
                self.drags.field_offer = Some((n, at, text));
                o
            })
        } else {
            let Some(f) = self.rows.handlers.get(&n).and_then(|h| h.drag_out.clone()) else {
                return;
            };
            f(self, n)
        };
        let Some(offer) = offer.filter(|o| !o.data.is_empty()) else {
            return;
        };
        self.drags.active = Some((item, n, offer.data.clone(), offer.actions));
        self.shell.push(ShellRequest::DragOut {
            item,
            node: NodeRef(n),
            offer: offer.data,
            actions: offer.actions,
        });
    }

    /// The press ended (released, or cancelled because the drag began): no travel is counted.
    /// A press on a field's selection that never travelled is returned: a click, whose caret goes
    /// where it pressed.
    pub(crate) fn drag_press_over(&mut self) -> Option<(NodeIdx, [f32; 2])> {
        self.drags.press = None;
        self.drags.field_click.take()
    }

    /// Where the drag onto a live preview of `item` is (`UiEvent::PreviewDrag`, stage DS-81): its
    /// control hears it.
    pub(crate) fn preview_drag_over(
        &mut self,
        item: ItemId,
        over: Option<PreviewAt>,
        at: [f32; 2],
    ) {
        let Some((_, n)) = self.drags.preview.filter(|p| p.0 == item) else {
            return;
        };
        if self.rows.is_live(n)
            && let Some(h) = self
                .rows
                .handlers
                .get(&n)
                .and_then(|h| h.preview_hear.clone())
        {
            h(self, n, PreviewDragEvent::Over { over, at });
        }
    }

    /// The drag onto a live preview of `item` ended (`UiEvent::PreviewDragEnded`), once: its
    /// control hears whether the move of `carry` was asked for.
    pub(crate) fn preview_drag_ended(
        &mut self,
        item: ItemId,
        carry: ItemId,
        moved: Option<PreviewAt>,
    ) {
        let Some((_, n)) = self.drags.preview.take_if(|p| p.0 == item) else {
            return;
        };
        if self.rows.is_live(n)
            && let Some(h) = self
                .rows
                .handlers
                .get(&n)
                .and_then(|h| h.preview_hear.clone())
        {
            h(self, n, PreviewDragEvent::Ended { carry, moved });
        }
    }

    /// The drag out of `item` ended (`UiEvent::DragOutEnded`): cancelled or refused, or dropped
    /// on the canvas, which is a native drop every component hears. Its control hears which.
    pub(crate) fn drag_out_ended(&mut self, item: ItemId, dropped: Option<DropAt>) {
        let Some((n, data, _)) = self.take_drag(item) else {
            return;
        };
        self.drag_end_heard(item, n, dropped.map_or(DragEnd::Cancelled, DragEnd::Canvas));
        if let Some(at) = dropped {
            self.shell_event(&ShellEvent::Dropped {
                from: item,
                at,
                data,
            });
        }
    }

    /// The drag out of `item` was released over a program window, which finished with it
    /// (`UiEvent::DragOutFinished`, stage DS-65): its control hears whether the program took a
    /// copy, took it away, or gave it up. A move counts only when the offer allowed one; one
    /// that did not is a copy, and nothing is removed.
    pub(crate) fn drag_out_finished(&mut self, item: ItemId, action: Option<DropAction>) {
        let Some((n, _, actions)) = self.take_drag(item) else {
            return;
        };
        let end = match action {
            Some(DropAction::Move) if actions.move_ => DragEnd::Moved,
            Some(_) => DragEnd::Copied,
            None => DragEnd::Cancelled,
        };
        self.drag_end_heard(item, n, end);
    }

    /// Field `n`'s text `text` at byte `at` was moved into a program: it is removed, as a cut is
    /// (an edit of the field's session, so undo brings it back) — only if the text there is still
    /// what was offered, so nothing the user did not give away is lost.
    fn field_moved_out(&mut self, n: NodeIdx, at: usize, text: &str) {
        let edit = {
            let World {
                fields, text: sys, ..
            } = &mut *self;
            let Some(fs) = fields.get_mut(&n) else {
                return;
            };
            if fs.field.text().get(at..at + text.len()) != Some(text) {
                return;
            }
            fs.field.apply_splice(sys, at, text.len(), "")
        };
        if let crate::text::field::Edit::Text(sp) = edit {
            self.field_edited(n, &sp);
        }
        self.field_changed(n);
    }

    /// The drag out under way, if it is `item`'s: it ends now.
    fn take_drag(&mut self, item: ItemId) -> Option<(NodeIdx, Vec<DragData>, DragActions)> {
        match self.drags.active.take() {
            Some((ai, n, data, actions)) if ai == item => Some((n, data, actions)),
            other => {
                self.drags.active = other;
                None
            }
        }
    }

    /// Control `n` of `item` hears how its drag out ended, if it is still there.
    fn drag_end_heard(&mut self, item: ItemId, n: NodeIdx, end: DragEnd) {
        if let Some((f, at, text)) = self.drags.field_offer.take() {
            if f == n
                && end == DragEnd::Moved
                && self.rows.is_live(n)
                && self.rows.item[n as usize] == item
            {
                self.field_moved_out(n, at, &text);
            }
            return;
        }
        if self.rows.is_live(n)
            && self.rows.item[n as usize] == item
            && let Some(f) = self.rows.handlers.get(&n).and_then(|h| h.drag_end.clone())
        {
            f(self, n, end);
        }
    }
}
