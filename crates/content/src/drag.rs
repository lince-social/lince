use crate::rows::NodeIdx;
use crate::world::{ShellEvent, World};
use lince_wire::{
    DragActions, DragBytes, DragData, DropAction, DropAt, ItemId, NodeRef, PreviewAt, ShellRequest,
};
use std::rc::Rc;
use std::sync::Arc;

pub const DRAG_TRAVEL: f32 = 5.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DragOffer {
    pub data: Vec<DragData>,
    pub actions: DragActions,
}

impl DragOffer {
    pub const TEXT: &'static str = "text/plain;charset=utf-8";
    pub const FILES: &'static str = "text/uri-list";

    pub fn text(text: &str) -> DragOffer {
        DragOffer::bytes(DragOffer::TEXT, Arc::from(text.as_bytes()))
    }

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

    pub fn moving(mut self) -> DragOffer {
        self.actions.move_ = true;
        self
    }

    pub fn and(mut self, other: DragOffer) -> DragOffer {
        self.data.extend(other.data);
        self.actions.copy |= other.actions.copy;
        self.actions.move_ |= other.actions.move_;
        self
    }

    pub fn text_of(data: &[DragData]) -> Option<&str> {
        data.iter().find_map(|d| match &d.data {
            DragBytes::Bytes(b) if d.mime.starts_with("text/plain") => std::str::from_utf8(b).ok(),
            _ => None,
        })
    }
}

pub type DragOutFn = Rc<dyn Fn(&mut World, NodeIdx) -> Option<DragOffer>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragEnd {
    Cancelled,
    Copied,
    Moved,
    Canvas(DropAt),
}

pub type DragEndFn = Rc<dyn Fn(&mut World, NodeIdx, DragEnd)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewDragStart {
    pub carry: ItemId,
    pub follower: Option<ItemId>,
}

pub type PreviewDragFn = Rc<dyn Fn(&mut World, NodeIdx) -> Option<PreviewDragStart>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewDragEvent {
    Over {
        over: Option<PreviewAt>,
        at: [f32; 2],
    },
    Ended {
        carry: ItemId,
        moved: Option<PreviewAt>,
    },
}

pub type PreviewHearFn = Rc<dyn Fn(&mut World, NodeIdx, PreviewDragEvent)>;

#[derive(Default)]
pub struct Drags {
    press: Option<(ItemId, NodeIdx, Option<[f32; 2]>)>,
    active: Option<(ItemId, NodeIdx, Vec<DragData>, DragActions)>,
    field_click: Option<(NodeIdx, [f32; 2])>,
    field_offer: Option<(NodeIdx, usize, String)>,
    preview: Option<(ItemId, NodeIdx)>,
    pub(crate) held: Option<crate::held::HeldPress>,
}

impl Drags {
    pub fn active(&self) -> bool {
        self.active.is_some()
    }
}

impl World {
    pub fn drag_out(&mut self, node: NodeIdx, offer: DragOutFn, end: Option<DragEndFn>) {
        let h = self.rows.handlers.entry(node).or_default();
        h.drag_out = Some(offer);
        h.drag_end = end;
        self.hit_dirty.insert(self.rows.item[node as usize]);
    }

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

    pub(crate) fn drag_press_over(&mut self) -> Option<(NodeIdx, [f32; 2])> {
        self.drags.press = None;
        self.drags.field_click.take()
    }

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

    fn take_drag(&mut self, item: ItemId) -> Option<(NodeIdx, Vec<DragData>, DragActions)> {
        match self.drags.active.take() {
            Some((ai, n, data, actions)) if ai == item => Some((n, data, actions)),
            other => {
                self.drags.active = other;
                None
            }
        }
    }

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
