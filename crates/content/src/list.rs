//! Virtualising lists (`02c` §6.1 `VirtualList`, §6.2 "Scrolling", "Virtual lists"; `05e` §8).
//!
//! Only the rows near the viewport exist: the viewport plus one viewport of overscan on each
//! side (at most 2,000 px). The scroll offset belongs to the Stage (L4): a wheel step is a write
//! to the list's content node and never wakes Content; Content hears the new offset
//! (`UiEvent::Scroll`) and brings rows into existence only when the viewport comes within half
//! the overscan of the painted edge. A row that leaves goes to a pool; a row that enters is a
//! pooled row rebound to its new index (its bindings re-run, and it gets a new binding
//! generation, so a press aimed at its old content cannot land on it, C12.3).
//!
//! Heights are uniform (arithmetic) or measured: unmeasured rows hold an estimate, and when a
//! row's real height differs from its estimate above the viewport, Content reports
//! `ScrollAdjust` so what the user reads does not move (anchoring). Content never sets an
//! absolute offset; it states intents and relative corrections.

use crate::layout::{nat_h, set_pos, set_w};
use crate::reactive::{RtExt, ScopeId, Signal};
use crate::rows::{NIL, NodeIdx, dirty};
use crate::world::World;
use lince_wire::PropPatch;
use rustc_hash::FxHashMap;
use std::rc::Rc;

/// Rows per leaf of the sum tree.
const LEAF: usize = 64;
/// How long a step may take (C-123; `05ai` §6, `05n` §4: steps of at most 0.5 ms, with a
/// margin): a list row is built (and laid out) only while the time the step has used, with the
/// encoding of the rows it built and of this one ([`World::row_post_ns`]), stays within it. A step
/// always builds one row, so a list always comes forward.
pub const STEP_NS: u64 = 350_000;
/// What a list row's encoding costs before any was measured (a cold one, with its glyphs' first
/// definitions), and the least it is taken to cost after (a warm one costs about 5 µs).
pub const ROW_POST_NS: u64 = 20_000;
pub const ROW_POST_MIN_NS: u64 = 8_000;
/// Longest overscan on each side, in logical px.
const MAX_OVERSCAN: f32 = 2000.0;

/// Heights of rows with prefix sums and inverse lookup in O(log n) (`02c` §6.1 `SumTree`):
/// leaves of 64 heights with per-leaf sums and a prefix over the leaves.
#[derive(Clone, Debug, Default)]
pub struct SumTree {
    vals: Vec<f32>,
    leaf_sum: Vec<f64>,
    prefix: Vec<f64>,
    /// First leaf whose prefix is stale.
    stale: usize,
}

impl SumTree {
    pub fn new(n: usize, h: f32) -> Self {
        let mut t = SumTree {
            vals: vec![h; n],
            ..Default::default()
        };
        t.rebuild_sums();
        t
    }

    fn rebuild_sums(&mut self) {
        self.leaf_sum = self
            .vals
            .chunks(LEAF)
            .map(|c| c.iter().map(|v| *v as f64).sum())
            .collect();
        self.stale = 0;
    }

    fn fresh(&mut self) {
        if self.stale >= self.leaf_sum.len() && self.prefix.len() == self.leaf_sum.len() + 1 {
            return;
        }
        self.prefix.resize(self.leaf_sum.len() + 1, 0.0);
        let from = self.stale.min(self.leaf_sum.len());
        for i in from..self.leaf_sum.len() {
            self.prefix[i + 1] = self.prefix[i] + self.leaf_sum[i];
        }
        self.stale = self.leaf_sum.len();
    }

    pub fn len(&self) -> usize {
        self.vals.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vals.is_empty()
    }

    pub fn get(&self, i: usize) -> f32 {
        self.vals.get(i).copied().unwrap_or(0.0)
    }

    /// Sets row `i`'s height; returns the change.
    pub fn set(&mut self, i: usize, h: f32) -> f32 {
        let Some(v) = self.vals.get_mut(i) else {
            return 0.0;
        };
        let d = h - *v;
        if d == 0.0 {
            return 0.0;
        }
        *v = h;
        self.leaf_sum[i / LEAF] += d as f64;
        self.stale = self.stale.min(i / LEAF);
        d
    }

    /// Top of row `i`.
    pub fn offset_of(&mut self, i: usize) -> f32 {
        self.fresh();
        let i = i.min(self.vals.len());
        let leaf = i / LEAF;
        let base = self.prefix.get(leaf).copied().unwrap_or(0.0);
        (base
            + self.vals[leaf * LEAF..i]
                .iter()
                .map(|v| *v as f64)
                .sum::<f64>()) as f32
    }

    /// The row at content position `y`.
    pub fn index_at(&mut self, y: f32) -> usize {
        self.fresh();
        if self.vals.is_empty() {
            return 0;
        }
        let y = y.max(0.0) as f64;
        let leaf = self
            .prefix
            .partition_point(|p| *p <= y)
            .saturating_sub(1)
            .min(self.leaf_sum.len() - 1);
        let mut acc = self.prefix[leaf];
        let end = ((leaf + 1) * LEAF).min(self.vals.len());
        for (k, v) in self.vals[leaf * LEAF..end].iter().enumerate() {
            acc += *v as f64;
            if acc > y {
                return leaf * LEAF + k;
            }
        }
        self.vals.len() - 1
    }

    pub fn total(&mut self) -> f32 {
        self.fresh();
        *self.prefix.last().unwrap_or(&0.0) as f32
    }

    pub fn insert(&mut self, i: usize, h: f32) {
        self.vals.insert(i.min(self.vals.len()), h);
        self.rebuild_sums();
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.vals.len() {
            self.vals.remove(i);
            self.rebuild_sums();
        }
    }

    /// Rows `at..at + removed` become `inserted`, with one pass over the sums (a body's blocks
    /// landing in a list that had none: 2,000 rows one by one cost 2.5 ms, C-123).
    pub fn splice(&mut self, at: usize, removed: usize, inserted: impl IntoIterator<Item = f32>) {
        let at = at.min(self.vals.len());
        let end = (at + removed).min(self.vals.len());
        self.vals.splice(at..end, inserted);
        self.rebuild_sums();
    }
}

/// Row heights.
#[derive(Clone, Debug)]
pub enum Extents {
    Uniform(f32),
    /// Measured rows; unmeasured ones hold their estimate.
    Measured {
        tree: SumTree,
        measured: Vec<bool>,
    },
}

/// Builds a row under the list node. `index` is the row the instance shows; setting it rebinds
/// the row.
pub type RowBuilder = Rc<dyn Fn(&mut World, NodeIdx, Signal<u32>) -> NodeIdx>;

/// One materialised row.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub root: NodeIdx,
    pub scope: ScopeId,
    pub index: Signal<u32>,
}

/// Counters (`05e` §8; the 20,000-row check counts blank strips and adjustments).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListStats {
    pub built: u64,
    pub rebound: u64,
    pub pooled: u64,
    pub adjusts: u64,
    pub materialisations: u64,
}

/// A virtual list.
pub struct ListState {
    pub node: NodeIdx,
    pub count: u32,
    pub extents: Extents,
    pub rows: FxHashMap<u32, Row>,
    pub pool: Vec<Row>,
    pub build: RowBuilder,
    /// The Stage's latest offset (y), with Content's own anchoring corrections applied.
    pub offset: f32,
    /// Content range that has rows.
    pub painted: (f32, f32),
    pub adjusts: Vec<(f32, f32)>,
    /// Painted range last sent.
    pub painted_sent: (f32, f32),
    pub stick_end: Option<bool>,
    pub scroll_to: Option<[f32; 4]>,
    pub scope: ScopeId,
    pub stats: ListStats,
    /// The height a row is estimated at until it is measured: the list's `row_h`, or what
    /// [`World::set_list_estimate`] gave, for rows added later too.
    pub estimate: Option<Rc<dyn Fn(u32) -> f32>>,
    pub row_h: f32,
    /// Rows of the wanted range not built yet, the next to build last (C-123): the visible ones
    /// top down, then the overscan nearest the viewport first. Built a few each step.
    pub owed: Vec<u32>,
}

impl ListState {
    /// Row slots are recycled in materialisation order. Keyboard navigation
    /// and text selection both need the visible document order instead.
    pub(crate) fn ordered_roots(&self) -> impl DoubleEndedIterator<Item = NodeIdx> {
        let mut rows: Vec<_> = self.rows.iter().map(|(&i, r)| (i, r.root)).collect();
        rows.sort_unstable_by_key(|&(i, _)| i);
        rows.into_iter().map(|(_, root)| root)
    }

    fn total(&mut self) -> f32 {
        match &mut self.extents {
            Extents::Uniform(h) => *h * self.count as f32,
            Extents::Measured { tree, .. } => tree.total(),
        }
    }

    fn offset_of(&mut self, i: u32) -> f32 {
        match &mut self.extents {
            Extents::Uniform(h) => *h * i as f32,
            Extents::Measured { tree, .. } => tree.offset_of(i as usize),
        }
    }

    fn height_of(&self, i: u32) -> f32 {
        match &self.extents {
            Extents::Uniform(h) => *h,
            Extents::Measured { tree, .. } => tree.get(i as usize),
        }
    }

    fn index_at(&mut self, y: f32) -> u32 {
        if self.count == 0 {
            return 0;
        }
        match &mut self.extents {
            Extents::Uniform(h) => ((y.max(0.0) / h.max(1e-3)) as u32).min(self.count - 1),
            Extents::Measured { tree, .. } => tree.index_at(y) as u32,
        }
    }
}

/// What a list holds: `count` rows; `estimate` gives a measured list's estimated row heights
/// (from the length of each row's text, `05b` §6); `None` makes the rows uniform at `row_h`.
pub struct ListDef<'a> {
    pub count: u32,
    pub row_h: f32,
    pub estimate: Option<&'a dyn Fn(u32) -> f32>,
}

impl World {
    /// A virtual list under `parent`.
    pub fn list(
        &mut self,
        parent: NodeIdx,
        l: crate::style::LayoutStyle,
        v: crate::style::Visual,
        def: ListDef<'_>,
        build: RowBuilder,
    ) -> NodeIdx {
        let ListDef {
            count,
            row_h,
            estimate,
        } = def;
        let n = self.node(parent, crate::rows::NodeKind::List, l, v);
        let extents = match estimate {
            None => Extents::Uniform(row_h),
            Some(f) => {
                let mut tree = SumTree::new(count as usize, row_h);
                for i in 0..count {
                    tree.set(i as usize, f(i));
                }
                Extents::Measured {
                    tree,
                    measured: vec![false; count as usize],
                }
            }
        };
        let scope = self.current_scope();
        let scope = self.new_scope_in(scope);
        self.lists.insert(
            n,
            ListState {
                node: n,
                count,
                extents,
                rows: FxHashMap::default(),
                pool: Vec::new(),
                build,
                offset: 0.0,
                painted: (0.0, 0.0),
                adjusts: Vec::new(),
                painted_sent: (-1.0, -1.0),
                stick_end: None,
                scroll_to: None,
                scope,
                stats: ListStats::default(),
                estimate: None,
                row_h,
                owed: Vec::new(),
            },
        );
        n
    }

    /// Changes a list's length (rows added or removed at the end; a measured list estimates the
    /// new rows as it estimates the others: its estimate, or its `row_h`).
    pub fn set_list_count(&mut self, list: NodeIdx, count: u32) {
        let Some(l) = self.lists.get_mut(&list) else {
            return;
        };
        if l.count == count {
            return;
        }
        l.count = count;
        let (estimate, row_h) = (l.estimate.clone(), l.row_h);
        if let Extents::Measured { tree, measured } = &mut l.extents {
            let (old, new) = (tree.len(), count as usize);
            if new > old {
                tree.splice(
                    old,
                    0,
                    (old..new).map(|i| estimate.as_ref().map_or(row_h, |f| f(i as u32))),
                );
            } else {
                tree.splice(new, old - new, std::iter::empty());
            }
            measured.resize(new, false);
        }
        let gone: Vec<u32> = l.rows.keys().copied().filter(|i| *i >= count).collect();
        let mut pooled = Vec::new();
        for i in gone {
            if let Some(r) = l.rows.remove(&i) {
                pooled.push(r);
            }
        }
        l.painted = (0.0, 0.0);
        for r in &pooled {
            self.rows.detach(r.root);
        }
        if let Some(l) = self.lists.get_mut(&list) {
            l.pool.extend(pooled);
        }
        let item = self.rows.item[list as usize];
        self.rows.mark(list, dirty::STRUCT | dirty::MEASURE);
        self.layout_dirty.insert(item);
        self.moved_owners.insert(list);
    }

    /// Rows `at..at + removed` of a list became `inserted` rows (lines typed into a code view, a
    /// message removed from a thread). The rows after them move — the same rows, at their new
    /// index; nothing is drawn again for them — and only the rows that came in are built or
    /// rebound.
    pub fn list_splice(&mut self, list: NodeIdx, at: u32, removed: u32, inserted: u32) {
        let Some(l) = self.lists.get_mut(&list) else {
            return;
        };
        let at = at.min(l.count);
        let removed = removed.min(l.count - at);
        if removed == 0 && inserted == 0 {
            return;
        }
        l.count = l.count - removed + inserted;
        let (estimate, row_h) = (l.estimate.clone(), l.row_h);
        if let Extents::Measured { tree, measured } = &mut l.extents {
            tree.splice(
                at as usize,
                removed as usize,
                (at..at + inserted).map(|i| estimate.as_ref().map_or(row_h, |f| f(i))),
            );
            let m = (at as usize).min(measured.len());
            let end = (m + removed as usize).min(measured.len());
            measured.splice(m..end, std::iter::repeat_n(false, inserted as usize));
        }
        let old: Vec<(u32, Row)> = l.rows.drain().collect();
        let mut pooled = Vec::new();
        let mut shifted: Vec<(Signal<u32>, u32)> = Vec::new();
        for (i, r) in old {
            if i < at {
                l.rows.insert(i, r);
            } else if i < at + removed {
                pooled.push(r);
            } else {
                let ni = i - removed + inserted;
                l.rows.insert(ni, r);
                shifted.push((r.index, ni));
            }
        }
        l.painted = (0.0, 0.0);
        for r in &pooled {
            self.rows.detach(r.root);
        }
        if let Some(l) = self.lists.get_mut(&list) {
            l.pool.extend(pooled);
        }
        for (s, ni) in shifted {
            self.set(s, ni);
        }
        let item = self.rows.item[list as usize];
        self.rows.mark(list, dirty::STRUCT | dirty::MEASURE);
        self.layout_dirty.insert(item);
        self.moved_owners.insert(list);
        self.hit_dirty.insert(item);
    }

    /// A lasting estimate of a measured list's row heights, for the rows it has not measured and
    /// for rows added later ([`World::set_list_count`]).
    pub fn set_list_estimate(&mut self, list: NodeIdx, f: Rc<dyn Fn(u32) -> f32>) {
        let Some(l) = self.lists.get_mut(&list) else {
            return;
        };
        if let Extents::Measured { tree, measured } = &mut l.extents {
            for (i, m) in measured.iter().enumerate() {
                if !m {
                    tree.set(i, f(i as u32));
                }
            }
        }
        l.estimate = Some(f);
        let item = self.rows.item[list as usize];
        self.rows.mark(list, dirty::MEASURE);
        self.layout_dirty.insert(item);
        self.moved_owners.insert(list);
    }

    /// Keeps a scroll container at its end while its content grows: a list (a chat, a log) or a
    /// plain scroll node (a stack of notices).
    pub fn scroll_stick_end(&mut self, n: NodeIdx, on: bool) {
        if self.lists.contains_key(&n) {
            return self.list_stick_end(n, on);
        }
        if self.rows.is_live(n) && self.rows.kind[n as usize] == crate::rows::NodeKind::Scroll {
            self.scroll_sticks.insert(n, on);
            self.moved_owners.insert(n);
        }
    }

    /// Keeps a list at its end while its content grows (a chat, a log).
    pub fn list_stick_end(&mut self, list: NodeIdx, on: bool) {
        if let Some(l) = self.lists.get_mut(&list) {
            l.stick_end = Some(on);
            self.moved_owners.insert(list);
        }
    }

    /// Asks the Stage to bring row `i` into view (an intent, never an absolute offset). A row
    /// that has no node yet is found by index (X3: scroll-into-view by name).
    pub fn list_scroll_to(&mut self, list: NodeIdx, i: u32) {
        let Some(l) = self.lists.get_mut(&list) else {
            return;
        };
        let y = l.offset_of(i);
        let h = l.height_of(i);
        let w = self.rows.lbox[list as usize].w;
        l.scroll_to = Some([0.0, y, w, h]);
        self.moved_owners.insert(list);
    }

    /// Brings node `n` into view in every scroll container of its item that holds it, with
    /// `margin` logical px around it: each container is asked (`PropPatch::ScrollTo`, an intent:
    /// the Stage makes the smallest move) for the rect of what it holds — `n` itself in the
    /// nearest, then the nearer container's viewport in the next one out, whose offset is the
    /// Stage's.
    pub fn scroll_into_view(&mut self, n: NodeIdx, margin: f32) {
        // A control can request its own margin immediately after moving
        // focus. Preserve that explicit request over the default reveal.
        if self.pending_reveal == Some(n) {
            self.pending_reveal = None;
        }
        if !self.rows.is_live(n) {
            return;
        }
        let item = self.rows.item[n as usize];
        let root = self.items.get(&item).map_or(crate::rows::NIL, |i| i.root);
        let mut target = n;
        let mut up = self.rows.parent[n as usize];
        while up != crate::rows::NIL {
            if matches!(
                self.rows.kind[up as usize],
                crate::rows::NodeKind::Scroll | crate::rows::NodeKind::List
            ) {
                let p = self.pos_in(target, up);
                let b = self.rows.lbox[target as usize];
                let r = [
                    p[0] - margin,
                    p[1] - margin,
                    b.w + 2.0 * margin,
                    b.h + 2.0 * margin,
                ];
                match self.scroll_groups.group_of(up) {
                    Some(g) => self.scroll_group_reveal(g, up, r),
                    None => {
                        self.scroll_tos.insert(up, r);
                        self.moved_owners.insert(up);
                    }
                }
                target = up;
            }
            if up == root {
                break;
            }
            up = self.rows.parent[up as usize];
        }
    }
}

/// Content size of a scroll owner (its list's total height).
pub fn content_size(w: &mut World, owner: NodeIdx) -> [f32; 2] {
    let width = w.rows.lbox[owner as usize].w;
    match w.lists.get_mut(&owner) {
        Some(l) => [width, l.total()],
        None => {
            let mut size = [width, 0.0f32];
            for c in w.rows.children(owner) {
                let b = w.rows.lbox[c as usize];
                size = [size[0].max(b.x + b.w), size[1].max(b.y + b.h)];
            }
            size
        }
    }
}

/// Root nodes of a list's materialised rows.
pub fn row_roots(w: &World, list: NodeIdx) -> Vec<NodeIdx> {
    w.lists
        .get(&list)
        .map(|l| l.rows.values().map(|r| r.root).collect())
        .unwrap_or_default()
}

/// The scroll patches a list owes the Stage, after its `Scroll` patch (the Stage's adjustment
/// only moves the offset, so the new content size goes first, in the same update).
pub fn take_scroll_props(w: &mut World, list: NodeIdx, slot: u32, out: &mut Vec<PropPatch>) {
    if let Some(on) = w.scroll_sticks.remove(&list) {
        out.push(PropPatch::ScrollStickEnd { slot, on });
    }
    if let Some(adjusts) = w.scroll_adjusts.remove(&list) {
        for (at, delta) in adjusts {
            out.push(PropPatch::ScrollAdjust { slot, at, delta });
        }
    }
    if let Some(rect) = w.scroll_tos.remove(&list) {
        out.push(PropPatch::ScrollTo { slot, rect });
    }
    if let Some(rect) = w.scroll_group_take(list) {
        out.push(PropPatch::ScrollTo { slot, rect });
    }
    let Some(l) = w.lists.get_mut(&list) else {
        return;
    };
    for (at, delta) in l.adjusts.drain(..) {
        out.push(PropPatch::ScrollAdjust { slot, at, delta });
    }
    if let Some(on) = l.stick_end.take() {
        out.push(PropPatch::ScrollStickEnd { slot, on });
    }
    if let Some(rect) = l.scroll_to.take() {
        out.push(PropPatch::ScrollTo { slot, rect });
    }
    let (a, b) = l.painted;
    if l.painted_sent != (a, b) {
        l.painted_sent = (a, b);
        let width = w.rows.lbox[list as usize].w;
        out.push(PropPatch::ScrollPainted {
            slot,
            rect: [0.0, a, width, b - a],
        });
    }
}

/// Brings the rows around the offset into existence and sends the far ones to the pool.
/// Returns whether rows changed. The rows that enter are built a few each step (C-123): those
/// in view first, top down, then the overscan nearest the view; what the step's budget leaves is
/// owed ([`ListState::owed`]) and built in the next steps.
pub fn materialise(w: &mut World, list: NodeIdx) -> bool {
    let viewport = w.rows.lbox[list as usize].h;
    let Some(l) = w.lists.get_mut(&list) else {
        return false;
    };
    if viewport <= 0.0 || l.count == 0 {
        l.owed.clear();
        return false;
    }
    let overscan = viewport.min(MAX_OVERSCAN);
    let half = overscan * 0.5;
    let (a, b) = l.painted;
    let top = l.offset;
    let total = l.total();
    let covered = l.owed.is_empty()
        && !l.rows.is_empty()
        && (top - half >= a || a <= 0.0)
        && (top + viewport + half <= b || b >= total - 0.5)
        && b > a;
    if covered {
        return false;
    }
    l.stats.materialisations += 1;
    let first = l.index_at(top - overscan);
    let last = l.index_at(top + viewport + overscan);
    let (seen_a, seen_b) = (l.index_at(top), l.index_at(top + viewport));
    let leaving: Vec<u32> = l
        .rows
        .keys()
        .copied()
        .filter(|i| *i < first || *i > last)
        .collect();
    let mut pooled = Vec::new();
    for i in leaving {
        if let Some(r) = l.rows.remove(&i) {
            pooled.push(r);
        }
    }
    l.stats.pooled += pooled.len() as u64;
    let mut order: Vec<u32> = (seen_a..=seen_b).collect();
    let (mut below, mut above) = (seen_b + 1, seen_a);
    while below <= last || above > first {
        if below <= last {
            order.push(below);
            below += 1;
        }
        if above > first {
            above -= 1;
            order.push(above);
        }
    }
    order.retain(|i| !l.rows.contains_key(i));
    order.reverse();
    l.owed = order;
    let changed = !pooled.is_empty();
    for r in &pooled {
        w.rows.detach(r.root);
    }
    if let Some(l) = w.lists.get_mut(&list) {
        l.pool.extend(pooled);
    }
    let built = build_owed(w, list, seen_a);
    if changed || built {
        let item = w.rows.item[list as usize];
        w.rows.mark(list, dirty::STRUCT | dirty::MEASURE);
        w.layout_dirty.insert(item);
        w.hit_dirty.insert(item);
        w.moved_owners.insert(list);
    }
    changed || built
}

/// Builds owed rows of `list` while the step's budget lasts ([`STEP_NS`]; at least one when the
/// step has built none), pooled rows first; then the painted range is the rows built without a gap
/// around row `seen` (the first in view). Returns whether it built any.
fn build_owed(w: &mut World, list: NodeIdx, seen: u32) -> bool {
    let Some(l) = w.lists.get_mut(&list) else {
        return false;
    };
    let (scope, build, count) = (l.scope, l.build.clone(), l.count);
    let mut pool = std::mem::take(&mut l.pool);
    let mut built = false;
    loop {
        let t = lince_wire::now_ns();
        if w.step_rows > 0
            && w.step_started != 0
            && t.saturating_sub(w.step_started) + (w.step_rows as u64 + 1) * w.row_post_ns > STEP_NS
        {
            break;
        }
        let Some(i) = w.lists.get_mut(&list).and_then(|l| l.owed.pop()) else {
            break;
        };
        if i >= count || w.lists.get(&list).is_some_and(|l| l.rows.contains_key(&i)) {
            continue;
        }
        let row = match pool.pop() {
            Some(r) => {
                w.set(r.index, i);
                w.rows.rebind(r.root);
                w.rows.append(list, r.root);
                w.rows.mark(r.root, dirty::MEASURE);
                w.paint_dirty.insert(r.root);
                w.moved_owners.insert(r.root);
                if let Some(l) = w.lists.get_mut(&list) {
                    l.stats.rebound += 1;
                }
                r
            }
            None => {
                let rs = w.new_scope_in(scope);
                let (index, root) = w.within(rs, |w| {
                    let index = w.signal(i);
                    let root = build(w, list, index);
                    (index, root)
                });
                if let Some(l) = w.lists.get_mut(&list) {
                    l.stats.built += 1;
                }
                Row {
                    root,
                    scope: rs,
                    index,
                }
            }
        };
        let fixed = match w.lists.get(&list).map(|l| &l.extents) {
            Some(Extents::Uniform(h)) => Some(*h),
            _ => None,
        };
        let width = w.rows.lbox[list as usize].w;
        crate::layout::layout_subtree(w, row.root, width, fixed);
        warm_glyphs(w, row.root);
        if let Some(l) = w.lists.get_mut(&list) {
            l.rows.insert(i, row);
        }
        w.step_rows += 1;
        w.step_build_ns += lince_wire::now_ns().saturating_sub(t);
        built = true;
    }
    if let Some(l) = w.lists.get_mut(&list) {
        l.pool = pool;
        let (mut a, mut b) = (seen, seen);
        if l.rows.contains_key(&seen) {
            while a > 0 && l.rows.contains_key(&(a - 1)) {
                a -= 1;
            }
            while b + 1 < count && l.rows.contains_key(&(b + 1)) {
                b += 1;
            }
            let (pa, pb) = (l.offset_of(a), l.offset_of(b + 1));
            l.painted = (pa, pb);
        } else {
            let y = l.offset_of(seen);
            l.painted = (y, y);
        }
    }
    built
}

/// Defines the glyphs a just-built row's text draws — their outlines' boxes in the glyph table,
/// the font instances at their sizes — while the step's clock runs, so a cold row's encoding
/// costs what a warm one does and the step's budget sees the difference (C-123).
fn warm_glyphs(w: &mut World, root: NodeIdx) {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(td) = w.rows.text.get(&n)
            && let Some(l) = td.layout.clone()
        {
            let size = w.styles.t(td.style).size;
            let mut face = None;
            for g in &l.glyphs {
                let _ = w.text.glyph_slot(g.face, g.gid);
                if face != Some(g.face) {
                    face = Some(g.face);
                    let _ = w.text.font_inst(g.face, size);
                }
            }
        }
        stack.extend(w.rows.children(n));
    }
}

impl World {
    /// Whether a list owes rows to the next steps (C-123).
    pub fn lists_owe(&self) -> bool {
        self.lists.values().any(|l| !l.owed.is_empty())
    }
}

/// Lays out a list's rows (from pass 4 of the list node): each row takes the list's width and
/// its own height (uniform, or measured); measured heights update the extents, and a change
/// above the offset becomes an anchoring adjustment.
pub fn layout_rows(w: &mut World, list: NodeIdx) {
    let width = w.rows.lbox[list as usize].w;
    let rows: Vec<(u32, Row)> = w
        .lists
        .get(&list)
        .map(|l| l.rows.iter().map(|(i, r)| (*i, *r)).collect())
        .unwrap_or_default();
    for (i, r) in rows {
        let uniform = matches!(
            w.lists.get(&list).map(|l| &l.extents),
            Some(Extents::Uniform(_))
        );
        set_w(w, r.root, width);
        let h = if uniform {
            w.lists.get(&list).map_or(0.0, |l| l.height_of(i))
        } else {
            nat_h(w, r.root)
        };
        crate::layout::set_h(w, r.root, h);
        crate::layout::place(w, r.root, true);
        if uniform {
            continue;
        }
        let Some(l) = w.lists.get_mut(&list) else {
            continue;
        };
        let top = l.offset_of(i);
        let offset = l.offset;
        if let Extents::Measured { tree, measured } = &mut l.extents {
            let index = i as usize;
            let was_measured = measured[index];
            let old_bottom = top + tree.get(index);
            let d = tree.set(index, h);
            measured[index] = true;
            // Replacing an estimate anchors the next row in view. Once the
            // row is measured, its own text can grow below the reader.
            if d != 0.0 && top < offset && (!was_measured || old_bottom <= offset) {
                l.adjusts.push((top, d));
                l.offset += d;
                l.stats.adjusts += 1;
            }
            if d != 0.0 {
                l.painted.1 += d;
            }
        }
    }
}

/// Places a list's rows at their offsets (pass 5 of the list node).
pub fn place_rows(w: &mut World, list: NodeIdx) {
    let rows: Vec<(u32, NodeIdx)> = w
        .lists
        .get(&list)
        .map(|l| l.rows.iter().map(|(i, r)| (*i, r.root)).collect())
        .unwrap_or_default();
    for (i, root) in rows {
        let y = w.lists.get_mut(&list).map_or(0.0, |l| l.offset_of(i));
        set_pos(w, root, 0.0, y);
    }
}

/// The Stage reported a new offset for a list's content node.
pub fn on_scroll(w: &mut World, list: NodeIdx, offset: f32) -> bool {
    if let Some(l) = w.lists.get_mut(&list) {
        l.offset = offset;
    }
    materialise(w, list)
}

/// A list node is going away: its rows' scopes go with the list's scope.
pub fn release(w: &mut World, l: ListState) {
    for r in l.pool {
        if w.rt.scope_alive(r.scope) {
            w.dispose(r.scope);
        }
    }
    let _ = NIL;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sum_tree_prefix_and_inverse() {
        let mut t = SumTree::new(1000, 20.0);
        assert_eq!(t.total(), 20_000.0);
        assert_eq!(t.offset_of(500), 10_000.0);
        assert_eq!(t.index_at(10_010.0), 500);
        assert_eq!(t.set(10, 54.0), 34.0);
        assert_eq!(t.offset_of(11), 11.0 * 20.0 + 34.0);
        assert_eq!(t.index_at(11.0 * 20.0 + 34.0), 11);
        assert_eq!(t.index_at(1e9), 999);
        t.insert(0, 100.0);
        assert_eq!(t.offset_of(1), 100.0);
        t.remove(0);
        assert_eq!(t.offset_of(1), 20.0);
    }
}
