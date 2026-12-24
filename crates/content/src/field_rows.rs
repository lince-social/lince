use crate::layout::set_pos;
use crate::reactive::{RtExt, ScopeId};
use crate::rows::{NIL, NodeIdx, NodeKind, dirty};
use crate::style::{LayoutStyle, Overflow, Visual};
use crate::world::World;
use lince_wire::ItemId;
use smallvec::SmallVec;
use std::collections::VecDeque;

const MAX_OVERSCAN: f32 = 2000.0;
const SPLICE_ROWS: usize = 256;
const CARET_MARGIN: f32 = 6.0;

pub struct FieldRows {
    pub first: u32,
    pub rows: VecDeque<(NodeIdx, u32)>,
    pool: Vec<NodeIdx>,
    pub caret: NodeIdx,
    scope: ScopeId,
    pub owed: bool,
    pub reveal: bool,
    scroller: NodeIdx,
    origin: f32,
}

impl FieldRows {
    pub fn range(&self) -> (u32, u32) {
        if self.rows.is_empty() {
            (1, 0)
        } else {
            (self.first, self.first + self.rows.len() as u32 - 1)
        }
    }

    pub fn para_of(&self, n: NodeIdx) -> Option<u32> {
        self.rows
            .iter()
            .position(|r| r.0 == n)
            .map(|i| self.first + i as u32)
    }

    fn splice(&mut self, at: u32, removed: u32, inserted: u32, gone: &mut SmallVec<[NodeIdx; 8]>) {
        let (lo, hi) = (self.first, self.first + self.rows.len() as u32);
        let end = at + removed;
        if self.rows.is_empty() || at >= hi {
            return;
        }
        if end <= lo {
            self.first = lo - removed + inserted;
            return;
        }
        if at < lo {
            for _ in lo..end.min(hi) {
                if let Some(r) = self.rows.pop_front() {
                    gone.push(r.0);
                }
            }
            self.first = at + inserted;
            return;
        }
        let pos = (at - lo) as usize;
        let lost = (end.min(hi) - at - 1) as usize;
        gone.extend(self.rows.drain(pos + 1..pos + 1 + lost).map(|r| r.0));
        let add = (inserted - 1) as usize;
        if add > SPLICE_ROWS {
            gone.extend(self.rows.drain(pos + 1..).map(|r| r.0));
        } else {
            for _ in 0..add {
                self.rows.insert(pos + 1, (NIL, 0));
            }
        }
    }
}

impl World {
    pub(crate) fn init_field_rows(&mut self, n: NodeIdx) {
        if !self.fields.get(&n).is_some_and(|fs| fs.field.multiline) {
            return;
        }
        let scope = self.current_scope();
        let caret = self.owner_node(
            n,
            NodeKind::Box,
            LayoutStyle::default(),
            Visual {
                fill: crate::encode::CARET,
                ..Visual::NONE
            },
        );
        let item = self.rows.item[n as usize];
        self.area_fields.entry(item).or_default().push(n);
        if let Some(fs) = self.fields.get_mut(&n) {
            fs.rows = Some(FieldRows {
                first: 0,
                rows: VecDeque::new(),
                pool: Vec::new(),
                caret,
                scope,
                owed: false,
                reveal: false,
                scroller: NIL,
                origin: 0.0,
            });
        }
        self.touch_area(n);
    }

    pub(crate) fn touch_area(&mut self, n: NodeIdx) {
        if !self.area_touched.contains(&n) {
            self.area_touched.push(n);
        }
    }

    pub(crate) fn reveal_caret(&mut self, n: NodeIdx) {
        let Some(fs) = self.fields.get_mut(&n) else {
            return;
        };
        if fs.field.area_mut().take_quiet() {
            return;
        }
        if let Some(v) = fs.rows.as_mut() {
            v.reveal = true;
            self.touch_area(n);
        }
    }

    pub fn fields_owe(&self) -> bool {
        !self.area_owed.is_empty()
    }

    pub(crate) fn touch_owing_fields(&mut self) {
        for k in 0..self.area_owed.len() {
            let n = self.area_owed[k];
            self.touch_area(n);
        }
    }

    pub(crate) fn area_scrolled(&mut self, item: ItemId) {
        let fields: SmallVec<[NodeIdx; 4]> = self
            .area_fields
            .get(&item)
            .map(|v| v.iter().copied().collect())
            .unwrap_or_default();
        for n in fields {
            self.touch_area(n);
        }
    }

    fn scroll_offset_of(&self, n: NodeIdx) -> f32 {
        match self.lists.get(&n) {
            Some(l) => l.offset,
            None => self
                .scroll_offsets
                .get(&self.rows.inner[n as usize])
                .map_or(0.0, |offset| offset[1]),
        }
    }
}

fn window(w: &World, n: NodeIdx) -> (f32, f32, NodeIdx, f32) {
    let l = w.layout_of(n);
    let b = w.rows.lbox[n as usize];
    let (mut lo, mut hi) = (0.0f32, (b.h - l.padding[1] - l.padding[3]).max(0.0));
    let mut off = l.padding[1];
    let (mut scroller, mut origin) = (NIL, 0.0);
    let mut child = n;
    loop {
        let p = w.rows.parent[child as usize];
        if p == NIL {
            break;
        }
        off += w.rows.lbox[child as usize].y;
        let pb = w.rows.lbox[p as usize];
        if matches!(w.rows.kind[p as usize], NodeKind::Scroll | NodeKind::List) {
            let so = w.scroll_offset_of(p);
            lo = lo.max(so - off);
            hi = hi.min(so + pb.h - off);
            if scroller == NIL {
                scroller = p;
                origin = off;
            }
            off -= so;
        } else if w.styles.l(w.rows.lstyle[p as usize]).overflow[1] == Overflow::Clip
            || w.rows.parent[p as usize] == NIL
        {
            lo = lo.max(-off);
            hi = hi.min(pb.h - off);
        }
        child = p;
    }
    (lo, hi.max(lo), scroller, origin)
}

fn place_caret(w: &mut World, n: NodeIdx) {
    let l = w.layout_of(n);
    let World { fields, text, .. } = &mut *w;
    let Some(fs) = fields.get_mut(&n) else {
        return;
    };
    let Some(caret) = fs.rows.as_ref().map(|v| v.caret) else {
        return;
    };
    let rect = if fs.field.focused {
        fs.field.caret(text)
    } else {
        None
    };
    let (x, y, cw, ch) = match rect {
        Some(c) => (
            l.padding[0] + c[0],
            l.padding[1] + c[1],
            (c[2] - c[0]).max(1.5),
            c[3] - c[1],
        ),
        None => (0.0, 0.0, 0.0, 0.0),
    };
    if !w.rows.is_live(caret) {
        return;
    }
    let b = w.rows.lbox[caret as usize];
    if rect.is_some() || b.w != 0.0 {
        set_pos(w, caret, x, y);
    }
    if b.w != cw || b.h != ch {
        let b = &mut w.rows.lbox[caret as usize];
        b.w = cw;
        b.h = ch;
        w.paint_dirty.insert(caret);
    }
}

pub(crate) fn place(w: &mut World, n: NodeIdx) {
    place_rows(w, n);
    w.touch_area(n);
}

fn place_rows(w: &mut World, n: NodeIdx) {
    let l = w.layout_of(n);
    let inner_w = (w.rows.lbox[n as usize].w - l.padding[0] - l.padding[2]).max(0.0);
    let mut at: SmallVec<[(NodeIdx, f32, f32); 64]> = SmallVec::new();
    {
        let Some(fs) = w.fields.get_mut(&n) else {
            return;
        };
        let Some(view) = fs.rows.as_ref() else {
            return;
        };
        let (first, rows) = (
            view.first,
            view.rows
                .iter()
                .map(|r| r.0)
                .collect::<SmallVec<[NodeIdx; 64]>>(),
        );
        fs.field
            .area_mut()
            .tops(first, rows.len() as u32, |k, top, h| {
                if rows[k as usize] != NIL {
                    at.push((rows[k as usize], top, h));
                }
            });
    }
    for (r, top, h) in at {
        if !w.rows.is_live(r) {
            continue;
        }
        set_pos(w, r, l.padding[0], l.padding[1] + top);
        let b = &mut w.rows.lbox[r as usize];
        b.w = inner_w;
        b.h = h;
    }
    place_caret(w, n);
}

fn carry(w: &mut World, n: NodeIdx) {
    let item = w.rows.item[n as usize];
    let mut gone: SmallVec<[NodeIdx; 8]> = SmallVec::new();
    let mut dirty_rows: SmallVec<[NodeIdx; 8]> = SmallVec::new();
    let (moved, marks, scroller, origin) = {
        let World { fields, text, .. } = &mut *w;
        let Some(fs) = fields.get_mut(&n) else {
            return;
        };
        let Some(view) = fs.rows.as_mut() else {
            return;
        };
        let a = fs.field.area_mut();
        if !a.changed() {
            return;
        }
        let ch = a.take_changes();
        if ch.reset {
            gone.extend(view.rows.drain(..).map(|r| r.0));
            view.first = 0;
        }
        for (at, removed, inserted) in ch.splices {
            view.splice(at, removed, inserted, &mut gone);
        }
        for (k, r) in view.rows.iter_mut().enumerate() {
            let i = view.first + k as u32;
            if r.0 == NIL {
                continue;
            }
            let s = a.para_stamp(i);
            if r.1 != s {
                a.ensure(text, i);
                r.1 = s;
                dirty_rows.push(r.0);
            }
        }
        let mut moved = ch.moved;
        let more = a.take_changes();
        moved.extend(more.moved);
        view.pool.extend(gone.iter().copied().filter(|r| *r != NIL));
        (moved, ch.marks || more.marks, view.scroller, view.origin)
    };
    for r in gone {
        if r != NIL && w.rows.is_live(r) {
            w.rows.detach(r);
        }
    }
    for r in dirty_rows {
        w.paint_dirty.insert(r);
    }
    if !moved.is_empty() {
        w.rows.mark(n, dirty::MEASURE | dirty::STRUCT);
        w.layout_dirty.insert(item);
        if scroller != NIL && w.rows.is_live(scroller) {
            let slot = w.rows.inner[scroller as usize];
            let mut offset = w.scroll_offset_of(scroller);
            for (at, d) in moved {
                let y = origin + at;
                if y < offset {
                    w.scroll_adjusts.entry(scroller).or_default().push((y, d));
                    offset += d;
                }
            }
            if w.scroll_offset_of(scroller) != offset {
                match w.lists.get_mut(&scroller) {
                    Some(l) => l.offset = offset,
                    None => {
                        w.scroll_offsets.entry(slot).or_default()[1] = offset;
                    }
                }
                w.moved_owners.insert(scroller);
            }
        }
    }
    if marks {
        w.paint_dirty.insert(n);
    }
}

pub(crate) fn sync(w: &mut World, n: NodeIdx) {
    {
        let World { fields, text, .. } = &mut *w;
        if let Some(fs) = fields.get_mut(&n) {
            let _ = fs.field.caret(text);
        }
    }
    carry(w, n);
    w.paint_dirty.insert(n);
    place_caret(w, n);
    w.touch_area(n);
}

pub(crate) fn materialise(w: &mut World, n: NodeIdx) -> bool {
    if !w.rows.is_live(n) {
        return false;
    }
    let item = w.rows.item[n as usize];
    if !w
        .items
        .get(&item)
        .is_some_and(|it| it.root != NIL && it.size[0] > 0.0)
    {
        return false;
    }
    let (lo, hi, scroller, origin) = window(w, n);
    let over = (hi - lo).clamp(0.0, MAX_OVERSCAN);
    let mut gone: SmallVec<[(NodeIdx, u32); 16]> = SmallVec::new();
    let (first, last, seen_a, seen_b, scope, caret) = {
        let Some(fs) = w.fields.get_mut(&n) else {
            return false;
        };
        let Some(view) = fs.rows.as_mut() else {
            return false;
        };
        let a = fs.field.area_mut();
        view.scroller = scroller;
        view.origin = origin;
        let count = a.para_count();
        let (first, last, seen_a, seen_b) = if hi > lo {
            (
                a.para_at(lo - over),
                a.para_at(hi + over).min(count - 1),
                a.para_at(lo),
                a.para_at(hi).min(count - 1),
            )
        } else {
            (1, 0, 1, 0)
        };
        while let Some(r) = view.rows.front().copied() {
            if view.first >= first && first <= last {
                break;
            }
            view.rows.pop_front();
            gone.push((r.0, view.first));
            view.first += 1;
        }
        while !view.rows.is_empty()
            && (view.first + view.rows.len() as u32 - 1 > last || first > last)
        {
            if let Some(r) = view.rows.pop_back() {
                gone.push((r.0, view.first + view.rows.len() as u32));
            }
        }
        for (r, i) in &gone {
            a.release(*i);
            if *r != NIL {
                view.pool.push(*r);
            }
        }
        (first, last, seen_a, seen_b, view.scope, view.caret)
    };
    for (r, _) in &gone {
        if *r != NIL && w.rows.is_live(*r) {
            w.rows.detach(*r);
        }
    }
    let l = w.layout_of(n);
    let inner_w = (w.rows.lbox[n as usize].w - l.padding[0] - l.padding[2]).max(0.0);
    let mut built = false;
    let mut owed = false;
    let mut below = true;
    loop {
        if first > last {
            break;
        }
        let next = {
            let Some(view) = w.fields.get(&n).and_then(|fs| fs.rows.as_ref()) else {
                break;
            };
            let (vf, len) = (view.first, view.rows.len() as u32);
            if len == 0 {
                Some((seen_a.max(first), Place::Only))
            } else if let Some(k) = view.rows.iter().position(|r| r.0 == NIL) {
                Some((vf + k as u32, Place::Slot(k)))
            } else if vf + len - 1 < seen_b {
                Some((vf + len, Place::Back))
            } else if vf > seen_a {
                Some((vf - 1, Place::Front))
            } else {
                let (can_back, can_front) = (vf + len - 1 < last, vf > first);
                match (can_back, can_front) {
                    (false, false) => None,
                    (true, false) => Some((vf + len, Place::Back)),
                    (false, true) => Some((vf - 1, Place::Front)),
                    (true, true) => {
                        below = !below;
                        if below {
                            Some((vf + len, Place::Back))
                        } else {
                            Some((vf - 1, Place::Front))
                        }
                    }
                }
            }
        };
        let Some((i, place)) = next else {
            break;
        };
        let t = lince_wire::now_ns();
        if w.step_rows > 0
            && w.step_started != 0
            && t.saturating_sub(w.step_started) + (w.step_rows as u64 + 1) * w.row_post_ns
                > crate::list::STEP_NS
        {
            owed = true;
            break;
        }
        let pooled = w
            .fields
            .get_mut(&n)
            .and_then(|fs| fs.rows.as_mut())
            .and_then(|v| v.pool.pop());
        let row = match pooled.filter(|r| w.rows.is_live(*r)) {
            Some(r) => {
                w.rows.insert_before(n, r, caret);
                w.rows.mark(n, dirty::STRUCT);
                w.moved_owners.insert(r);
                r
            }
            None => w.owner_node_before(n, caret, NodeKind::Para, scope),
        };
        w.paint_dirty.insert(row);
        let top = {
            let World { fields, text, .. } = &mut *w;
            let Some(fs) = fields.get_mut(&n) else {
                break;
            };
            let stamp = {
                let a = fs.field.area_mut();
                a.ensure(text, i);
                a.para_stamp(i)
            };
            if let Some(view) = fs.rows.as_mut() {
                match place {
                    Place::Only => {
                        view.first = i;
                        view.rows.push_back((row, stamp));
                    }
                    Place::Slot(k) => view.rows[k] = (row, stamp),
                    Place::Back => view.rows.push_back((row, stamp)),
                    Place::Front => {
                        view.rows.push_front((row, stamp));
                        view.first = i;
                    }
                }
            }
            let a = fs.field.area_mut();
            let top = a.top(i);
            (top, a.top(i + 1) - top)
        };
        set_pos(w, row, l.padding[0], l.padding[1] + top.0);
        let b = &mut w.rows.lbox[row as usize];
        b.w = inner_w;
        b.h = top.1;
        w.step_rows += 1;
        w.step_build_ns += lince_wire::now_ns().saturating_sub(t);
        built = true;
    }
    let reveal = {
        let Some(view) = w.fields.get_mut(&n).and_then(|fs| fs.rows.as_mut()) else {
            return false;
        };
        view.owed = owed;
        std::mem::take(&mut view.reveal)
    };
    match (owed, w.area_owed.iter().position(|f| *f == n)) {
        (true, None) => w.area_owed.push(n),
        (false, Some(k)) => {
            w.area_owed.swap_remove(k);
        }
        _ => {}
    }
    let again = w.fields.get(&n).is_some_and(|fs| fs.field.area().changed());
    carry(w, n);
    if again || built {
        place_rows(w, n);
    }
    if reveal && w.rows.is_live(caret) {
        place_caret(w, n);
        w.scroll_into_view(caret, CARET_MARGIN);
    }
    again
}

#[derive(Clone, Copy)]
enum Place {
    Only,
    Slot(usize),
    Back,
    Front,
}
