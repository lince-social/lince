//! The rows of a multi-line field (C-131; `02c` §6.2 "Virtual lists", `05e` §8).
//!
//! A multi-line field keeps its text as paragraphs ([`crate::text::area::Area`]). Each paragraph
//! the field shows is a row of its own: a chunk owner, so a key draws the paragraph it is in
//! again and nothing else, and the paragraphs after one that grew by a line are moved, never
//! drawn again. The field's own chunk holds its box and the selection, under the rows; the caret
//! is one more owner above them, so a caret that moves is a new transform and no drawing at all.
//!
//! Only the paragraphs near what can be seen of the field have rows: the part of the field
//! inside the boxes that clip it and the scroll containers that hold it (their offsets as the
//! Stage reports them), with a margin of one such window on each side. The rest hold a height,
//! estimated until they were laid out once; a height that changes above what a scroll container
//! shows is reported to it (`ScrollAdjust`), so what is read does not move. Rows that come in
//! are built within the step's budget, those in view first (C-123).

use crate::layout::set_pos;
use crate::reactive::{RtExt, ScopeId};
use crate::rows::{dirty, NodeIdx, NodeKind, NIL};
use crate::style::{LayoutStyle, Overflow, Visual};
use lince_wire::ItemId;
use crate::world::World;
use smallvec::SmallVec;
use std::collections::VecDeque;

/// Longest margin of rows beyond what can be seen, on each side, in logical px.
const MAX_OVERSCAN: f32 = 2000.0;
/// A change that brings more paragraphs than this lets go of the rows after it: they are far
/// away now, and are made again where they are seen.
const SPLICE_ROWS: usize = 256;
/// Room kept around the caret when it is brought into view.
const CARET_MARGIN: f32 = 6.0;

/// The rows of a multi-line field, kept with its [`crate::world::FieldState`].
pub struct FieldRows {
    /// The paragraph of `rows[0]`.
    pub first: u32,
    /// Each paragraph's row and the paragraph's stamp when the row last drew it; `NIL` for a
    /// paragraph that came between rows and has none yet.
    pub rows: VecDeque<(NodeIdx, u32)>,
    pool: Vec<NodeIdx>,
    /// The caret's node: the field's last child, drawn above the rows.
    pub caret: NodeIdx,
    /// The scope the field was built in: its rows are made in it and go with it.
    scope: ScopeId,
    /// Rows of the window are not built yet: the next steps build them (C-123).
    pub owed: bool,
    /// The caret is brought into view once it is placed.
    pub reveal: bool,
    /// The nearest scroll container above the field (`NIL`: none), and where the field's content
    /// begins in its content.
    scroller: NodeIdx,
    origin: f32,
}

impl FieldRows {
    /// The paragraphs that have rows, first and last; (1, 0) when none has.
    pub fn range(&self) -> (u32, u32) {
        if self.rows.is_empty() { (1, 0) } else { (self.first, self.first + self.rows.len() as u32 - 1) }
    }

    /// The paragraph row `n` shows.
    pub fn para_of(&self, n: NodeIdx) -> Option<u32> {
        self.rows.iter().position(|r| r.0 == n).map(|i| self.first + i as u32)
    }

    /// Paragraphs `at..at + removed` became `inserted`: the rows follow. The row of the first
    /// stays (the paragraph goes on, changed); those of the others go to `gone`; the paragraphs
    /// that came in get a place with no row yet.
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
            // It begins above the rows: those it reached go, the rest follow it.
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
    /// Gives a multi-line field (one that keeps its text as paragraphs) its rows: none yet, and
    /// the caret's node.
    pub(crate) fn init_field_rows(&mut self, n: NodeIdx) {
        // A single-line field is one paragraph, drawn by the field's own chunk.
        if !self.fields.get(&n).is_some_and(|fs| fs.field.multiline) {
            return;
        }
        let scope = self.current_scope();
        let caret = self.owner_node(n, NodeKind::Box, LayoutStyle::default(), Visual { fill: crate::encode::CARET, ..Visual::NONE });
        let item = self.rows.item[n as usize];
        self.area_fields.entry(item).or_default().push(n);
        if let Some(fs) = self.fields.get_mut(&n) {
            fs.rows = Some(FieldRows { first: 0, rows: VecDeque::new(), pool: Vec::new(), caret, scope, owed: false, reveal: false, scroller: NIL, origin: 0.0 });
        }
        self.touch_area(n);
    }

    /// Marks a multi-line field for this turn's look at its rows ([`materialise`]).
    pub(crate) fn touch_area(&mut self, n: NodeIdx) {
        if !self.area_touched.contains(&n) {
            self.area_touched.push(n);
        }
    }

    /// The caret of field `n` is brought into view once this turn has placed it (a key, a press,
    /// the input method moved it).
    pub(crate) fn reveal_caret(&mut self, n: NodeIdx) {
        let Some(fs) = self.fields.get_mut(&n) else {
            return;
        };
        // Select all leaves the view where it is.
        if fs.field.area_mut().take_quiet() {
            return;
        }
        if let Some(v) = fs.rows.as_mut() {
            v.reveal = true;
            self.touch_area(n);
        }
    }

    /// Whether a multi-line field owes rows to the next steps (C-123).
    pub fn fields_owe(&self) -> bool {
        !self.area_owed.is_empty()
    }

    /// The multi-line fields that owe rows are looked at again this turn.
    pub(crate) fn touch_owing_fields(&mut self) {
        for k in 0..self.area_owed.len() {
            let n = self.area_owed[k];
            self.touch_area(n);
        }
    }

    /// A scroll container of `item` moved: its multi-line fields look at their rows again.
    pub(crate) fn area_scrolled(&mut self, item: ItemId) {
        let fields: SmallVec<[NodeIdx; 4]> = self.area_fields.get(&item).map(|v| v.iter().copied().collect()).unwrap_or_default();
        for n in fields {
            self.touch_area(n);
        }
    }

    /// The offset of scroll container `n` as the Stage last reported it (a list's own, kept with
    /// its rows).
    fn scroll_offset_of(&self, n: NodeIdx) -> f32 {
        match self.lists.get(&n) {
            Some(l) => l.offset,
            None => self.scroll_offsets.get(&self.rows.inner[n as usize]).copied().unwrap_or(0.0),
        }
    }
}

/// What can be seen of field `n`, as a range of y of its content (0 at the content's top): the
/// part inside its own box, the boxes above it that clip, the scroll containers that hold it at
/// their offsets, and its item. With it, the nearest scroll container (`NIL`: none) and where the
/// field's content begins in that container's content.
fn window(w: &World, n: NodeIdx) -> (f32, f32, NodeIdx, f32) {
    let l = *w.styles.l(w.rows.lstyle[n as usize]);
    let b = w.rows.lbox[n as usize];
    let (mut lo, mut hi) = (0.0f32, (b.h - l.padding[1] - l.padding[3]).max(0.0));
    // The content's top in the space of the node looked at.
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
            // Above the container, its content stands where the offset puts it.
            off -= so;
        } else if w.styles.l(w.rows.lstyle[p as usize]).overflow[1] == Overflow::Clip || w.rows.parent[p as usize] == NIL {
            lo = lo.max(-off);
            hi = hi.min(pb.h - off);
        }
        child = p;
    }
    (lo, hi.max(lo), scroller, origin)
}

/// Places the caret's node where the field's caret is (hidden: no size), a transform and nothing
/// drawn while its size stays.
fn place_caret(w: &mut World, n: NodeIdx) {
    let l = *w.styles.l(w.rows.lstyle[n as usize]);
    let World { fields, text, .. } = &mut *w;
    let Some(fs) = fields.get_mut(&n) else {
        return;
    };
    let Some(caret) = fs.rows.as_ref().map(|v| v.caret) else {
        return;
    };
    let rect = if fs.field.focused { fs.field.caret(text) } else { None };
    let (x, y, cw, ch) = match rect {
        Some(c) => (l.padding[0] + c[0], l.padding[1] + c[1], (c[2] - c[0]).max(1.5), c[3] - c[1]),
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

/// Layout placed field `n` (pass 5): its rows go to their paragraphs' tops, its caret to its
/// place, and what can be seen of it is looked at again this turn.
pub(crate) fn place(w: &mut World, n: NodeIdx) {
    place_rows(w, n);
    w.touch_area(n);
}

/// Places the rows of field `n` at their paragraphs' tops, and its caret.
fn place_rows(w: &mut World, n: NodeIdx) {
    let l = *w.styles.l(w.rows.lstyle[n as usize]);
    let inner_w = (w.rows.lbox[n as usize].w - l.padding[0] - l.padding[2]).max(0.0);
    let mut at: SmallVec<[(NodeIdx, f32, f32); 64]> = SmallVec::new();
    {
        let Some(fs) = w.fields.get_mut(&n) else {
            return;
        };
        let Some(view) = fs.rows.as_ref() else {
            return;
        };
        let (first, rows) = (view.first, view.rows.iter().map(|r| r.0).collect::<SmallVec<[NodeIdx; 64]>>());
        fs.field.area_mut().tops(first, rows.len() as u32, |k, top, h| {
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

/// What the field's text reported since the last look ([`crate::text::area::Changes`]) is carried
/// to its rows: rows of paragraphs that went are let go, paragraphs that came get a place, rows
/// whose paragraph changed are drawn again, and a change of height asks for layout and tells the
/// scroll container above when it happened over what it shows.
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
            // A row whose paragraph changed is laid out now, so the heights the layout pass sees
            // are final, and drawn again.
            let s = a.para_stamp(i);
            if r.1 != s {
                a.ensure(text, i);
                r.1 = s;
                dirty_rows.push(r.0);
            }
        }
        // Laying those out may have changed heights again.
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
        // Above what the scroll container shows: its offset follows, so what is read stays put.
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
                        w.scroll_offsets.insert(slot, offset);
                    }
                }
                w.moved_owners.insert(scroller);
            }
        }
    }
    if marks {
        // The selection is drawn by the field's own chunk.
        w.paint_dirty.insert(n);
    }
}

/// The field's text, caret or selection changed (`World::field_changed`): its rows follow, and
/// its caret is placed.
pub(crate) fn sync(w: &mut World, n: NodeIdx) {
    // The caret's paragraph is laid out first: its height is final before layout.
    {
        let World { fields, text, .. } = &mut *w;
        if let Some(fs) = fields.get_mut(&n) {
            let _ = fs.field.caret(text);
        }
    }
    carry(w, n);
    // The field's own chunk — its box, the selection while it has the focus — is a few
    // primitives: drawn again at every change, as a single-line field is.
    w.paint_dirty.insert(n);
    // Rows may have moved (a paragraph above gained a line): layout places them; the caret is
    // placed now, from the tops as they are.
    place_caret(w, n);
    w.touch_area(n);
}

/// Brings the rows of field `n` near what can be seen into existence and lets the far ones go;
/// builds within the step's budget, the paragraphs in view first. Returns whether layout must run
/// again (heights were measured).
pub(crate) fn materialise(w: &mut World, n: NodeIdx) -> bool {
    if !w.rows.is_live(n) {
        return false;
    }
    let item = w.rows.item[n as usize];
    if !w.items.get(&item).is_some_and(|it| it.root != NIL && it.size[0] > 0.0) {
        return false;
    }
    let (lo, hi, scroller, origin) = window(w, n);
    let over = (hi - lo).clamp(0.0, MAX_OVERSCAN);
    let mut gone: SmallVec<[(NodeIdx, u32); 16]> = SmallVec::new();
    // What is wanted: the paragraphs in view, and the margin around them.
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
            (a.para_at(lo - over), a.para_at(hi + over).min(count - 1), a.para_at(lo), a.para_at(hi).min(count - 1))
        } else {
            // Nothing of it can be seen: no rows.
            (1, 0, 1, 0)
        };
        // Rows leaving.
        while let Some(r) = view.rows.front().copied() {
            if view.first >= first && first <= last {
                break;
            }
            view.rows.pop_front();
            gone.push((r.0, view.first));
            view.first += 1;
        }
        while !view.rows.is_empty() && (view.first + view.rows.len() as u32 - 1 > last || first > last) {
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
    // Rows entering: places without a row first (they stand between rows), then towards the
    // paragraphs in view, then the margin, below and above in turn.
    let l = *w.styles.l(w.rows.lstyle[n as usize]);
    let inner_w = (w.rows.lbox[n as usize].w - l.padding[0] - l.padding[2]).max(0.0);
    let mut built = false;
    let mut owed = false;
    let mut below = true;
    loop {
        // Nothing of the field can be seen: no rows.
        if first > last {
            break;
        }
        // The next paragraph to build, and where it goes among the rows.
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
                        if below { Some((vf + len, Place::Back)) } else { Some((vf - 1, Place::Front)) }
                    }
                }
            }
        };
        let Some((i, place)) = next else {
            break;
        };
        // Within the step's budget (at least one row a step, so the field always comes forward).
        let t = lince_wire::now_ns();
        if w.step_rows > 0 && w.step_started != 0 && t.saturating_sub(w.step_started) + (w.step_rows as u64 + 1) * w.row_post_ns > crate::list::STEP_NS {
            owed = true;
            break;
        }
        let pooled = w.fields.get_mut(&n).and_then(|fs| fs.rows.as_mut()).and_then(|v| v.pool.pop());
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
    // What still owes rows is looked at again by the next step.
    match (owed, w.area_owed.iter().position(|f| *f == n)) {
        (true, None) => w.area_owed.push(n),
        (false, Some(k)) => {
            w.area_owed.swap_remove(k);
        }
        _ => {}
    }
    // Rows laid out for the first time have their real heights now: the text below them moved.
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

/// Where a row that is built goes among the rows.
#[derive(Clone, Copy)]
enum Place {
    Only,
    Slot(usize),
    Back,
    Front,
}
