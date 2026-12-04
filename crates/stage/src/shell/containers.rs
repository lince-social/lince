//! Containers of authored placements (the product's `layout/engine.rs`: a Sand that lays out the
//! canvas items inside it; DECISIONS.md DS-123; rules: `lince_wire::container`).
//!
//! An element may be put *inside* another ([`Stage::set_layout_parent`]), and every element in
//! such a tree has rules ([`Stage::set_layout_rules`]; the default: a fixed box that keeps its
//! members where they are). The Stage then decides the members' boxes:
//!
//! - **Flow.** Free: a member stays where the user put it inside the container, at least the
//!   padding from its top-left. Row, Column: one after the other, the gap between. Grid: row by
//!   row in `columns` columns, each column as wide as its widest member and each row as tall as
//!   its tallest.
//! - **Size, per axis.** Fixed: the element's own box. Fit: a container is as large as its
//!   members with the padding round them; any other element takes the size its content reports
//!   (`ItemUpdate::natural`). Fill: the room the container leaves — an equal share along a row
//!   or a column, the whole across it, a cell of a grid, what is left to the right and below in
//!   a free one. Always inside the axis's minimum and maximum.
//! - **Nesting**, [`MAX_DEPTH`] deep: a container inside a container is laid out as a member and
//!   lays out its own; the whole tree is solved together, inside out and back.
//!
//! **When it runs.** Only when something changed: rules or membership, an element of the tree
//! dropped or resized by the user (`owner_moved`), a member's content reporting a new size. The
//! solver ([`solve`]) is arithmetic over the tree's boxes; placing writes one root per member
//! that moved. While a container is dragged its members ride with it ([`Stage::layout_ride`]:
//! their offsets added to its corner, no solving). Nothing runs at rest.
//!
//! **Order.** Members flow in the order they were put in; dropping a member inside a row, a
//! column or a grid puts it where it was dropped (before the first member whose centre lies
//! past its own). The Stage saves nothing of this: the rules and the membership are the
//! Program's to keep (a setting of each placement).
//!
//! **Overflow** (DS-134), per axis. Visible: members show past the container's box.
//! - **Scroll:** the container keeps an offset ([`Layouts`]' `scroll`), taken from every
//!   member's place when it is placed, inside what the members' extent leaves ([`scroll_max`],
//!   found at each solve). The wheel over the container or over a member that takes none moves
//!   it ([`Stage::layout_scroll_by`], [`Stage::layout_wheel_in`]): the members are carried to
//!   their new places as when the container is dragged, with no solving. Placement work only.
//!   The offset is not saved: a container starts unscrolled.
//! - **Clip** (and the cut of Scroll): every element inside a container that clips or scrolls
//!   on an axis is cut by that container's box on that axis — by all such boxes above it,
//!   which is one rectangle ([`clip_rect`], in the element's own space) in a clip record of
//!   the Stage's own that the element's root names ([`Stage::layout_clips`]). The records
//!   change at a solve and at a scroll, never while a container is dragged (the members ride
//!   with it, so their cuts stay where they are in their own space). A member under the
//!   pointer is lifted out of its cut until it is dropped; a cut member is hit only where it
//!   shows ([`Stage::layout_shows`]). **This is the root-level clip of `prim.wgsl`, which no
//!   frame has drawn with: it runs only behind `lince_wire::unvalidated`
//!   (`path::PLACEMENT_CLIP`). With the gate off no record is written and no root names one:
//!   members show whole, scrolled or not.** An element standing turned is never cut.
//!
//! Program windows are not members.

mod rows;

use std::collections::HashMap;

use crate::host::Host;
use crate::scene::types::ClipGpu;
use crate::stage::Stage;
use lince_wire::ItemId;
use lince_wire::container::{Flow, LayoutRules, MAX_DEPTH, Overflow, Sizing};

/// One element of a layout tree, for [`solve`].
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub rules: LayoutRules,
    pub parent: Option<usize>,
    /// In flow order.
    pub children: Vec<usize>,
    /// Its own box now (what Fixed keeps).
    pub own: [f32; 2],
    /// What its content asks for (a member that is no container; what Fit takes).
    pub natural: [f32; 2],
    /// Its top-left in its container, from the container's top-left: read for a free flow,
    /// written by every flow.
    pub offset: [f32; 2],
    /// Solved.
    pub size: [f32; 2],
}

impl Node {
    pub fn new(rules: LayoutRules, parent: Option<usize>, own: [f32; 2]) -> Node {
        Node {
            rules,
            parent,
            children: Vec::new(),
            own,
            natural: own,
            offset: [0.0, 0.0],
            size: own,
        }
    }
}

/// Places `index`'s children by its flow, at their solved sizes; returns the extent they take
/// with the padding round them.
fn arrange(nodes: &mut [Node], index: usize) -> [f32; 2] {
    let rules = nodes[index].rules;
    let count = nodes[index].children.len();
    let pad = rules.padding;
    let cols = usize::from(rules.columns.max(1));
    let mut extent = [0.0f32, 0.0];
    let mut cursor = [pad, pad];
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    if rules.flow == Flow::Grid && count > 0 {
        xs.resize(cols, 0.0f32);
        ys.resize(count.div_ceil(cols), 0.0f32);
        for n in 0..count {
            let size = nodes[nodes[index].children[n]].size;
            xs[n % cols] = xs[n % cols].max(size[0]);
            ys[n / cols] = ys[n / cols].max(size[1]);
        }
        for lengths in [&mut xs, &mut ys] {
            let mut at = pad;
            for length in lengths.iter_mut() {
                let next = at + *length + rules.gap;
                *length = at;
                at = next;
            }
        }
    }
    for n in 0..count {
        let child = nodes[index].children[n];
        let size = nodes[child].size;
        let offset = match rules.flow {
            Flow::Free => [
                nodes[child].offset[0].max(pad),
                nodes[child].offset[1].max(pad),
            ],
            Flow::Row => {
                let at = cursor;
                cursor[0] += size[0] + rules.gap;
                at
            }
            Flow::Column => {
                let at = cursor;
                cursor[1] += size[1] + rules.gap;
                at
            }
            Flow::Grid => [xs[n % cols], ys[n / cols]],
        };
        nodes[child].offset = offset;
        extent = [
            extent[0].max(offset[0] + size[0] + pad),
            extent[1].max(offset[1] + size[1] + pad),
        ];
    }
    [extent[0].max(2.0 * pad), extent[1].max(2.0 * pad)]
}

/// Solves a layout tree: every node's `size`, and every member's `offset` in its container.
/// `order` lists the tree with each container before its members, the root first. The root's
/// Fill is its own box (nothing contains it).
pub fn solve(nodes: &mut [Node], order: &[usize]) {
    for &i in order.iter().rev() {
        let content = if nodes[i].children.is_empty() {
            nodes[i].natural
        } else {
            arrange(nodes, i)
        };
        for axis in 0..2 {
            let rule = nodes[i].rules.axes[axis];
            let available = if nodes[i].parent.is_none() {
                nodes[i].own[axis]
            } else {
                rule.min
            };
            nodes[i].size[axis] = rule.resolve(nodes[i].own[axis], content[axis], available);
        }
    }
    for &i in order {
        let rules = nodes[i].rules;
        let count = nodes[i].children.len();
        if count == 0 {
            continue;
        }
        let available = [
            (nodes[i].size[0] - 2.0 * rules.padding).max(0.0),
            (nodes[i].size[1] - 2.0 * rules.padding).max(0.0),
        ];
        let main = match rules.flow {
            Flow::Row => Some(0),
            Flow::Column => Some(1),
            _ => None,
        };
        let cols = usize::from(rules.columns.max(1));
        for axis in 0..2 {
            let (mut filling, mut fixed) = (0usize, 0.0f32);
            for &c in &nodes[i].children {
                if nodes[c].rules.axes[axis].sizing == Sizing::Fill {
                    filling += 1;
                } else {
                    fixed += nodes[c].size[axis];
                }
            }
            if filling == 0 {
                continue;
            }
            for n in 0..count {
                let c = nodes[i].children[n];
                let rule = nodes[c].rules.axes[axis];
                if rule.sizing != Sizing::Fill {
                    continue;
                }
                let space = if rules.axes[axis].sizing == Sizing::Fit {
                    rule.min
                } else if main == Some(axis) {
                    ((available[axis] - fixed - rules.gap * (count - 1) as f32) / filling as f32)
                        .max(0.0)
                } else if rules.flow == Flow::Grid {
                    let cells = if axis == 0 {
                        cols
                    } else {
                        count.div_ceil(cols).max(1)
                    };
                    ((available[axis] - rules.gap * (cells - 1) as f32) / cells as f32).max(0.0)
                } else if rules.flow == Flow::Free {
                    (nodes[i].size[axis] - nodes[c].offset[axis].max(rules.padding) - rules.padding)
                        .max(0.0)
                } else {
                    available[axis]
                };
                nodes[c].size[axis] = rule.resolve(nodes[c].own[axis], 0.0, space);
            }
        }
        arrange(nodes, i);
    }
    for &i in order.iter().rev() {
        if nodes[i].children.is_empty() {
            continue;
        }
        let content = arrange(nodes, i);
        for axis in 0..2 {
            let rule = nodes[i].rules.axes[axis];
            if rule.sizing == Sizing::Fit {
                nodes[i].size[axis] = rule.resolve(nodes[i].own[axis], content[axis], rule.min);
            }
        }
    }
}

/// The extent `index`'s members take where they are placed now, with the padding round them
/// (what [`arrange`] returns, with nothing placed again).
pub fn extent_of(nodes: &[Node], index: usize) -> [f32; 2] {
    let pad = nodes[index].rules.padding;
    let mut extent = [2.0 * pad, 2.0 * pad];
    for &c in &nodes[index].children {
        for axis in 0..2 {
            extent[axis] = extent[axis].max(nodes[c].offset[axis] + nodes[c].size[axis] + pad);
        }
    }
    extent
}

/// How far a container's members can be scrolled on each axis, px: what their extent (with the
/// padding round them) has past the container's own size, on the axes whose overflow is Scroll;
/// 0 on the others.
pub fn scroll_max(rules: &LayoutRules, size: [f32; 2], extent: [f32; 2]) -> [f32; 2] {
    let axis = |a: usize| {
        if rules.overflow[a] == Overflow::Scroll && extent[a].is_finite() && size[a].is_finite() {
            (extent[a] - size[a]).max(0.0)
        } else {
            0.0
        }
    };
    [axis(0), axis(1)]
}

/// A scroll offset moved by `delta` inside `0..=max`, per axis.
pub fn scrolled(at: [f32; 2], delta: [f32; 2], max: [f32; 2]) -> [f32; 2] {
    let axis = |a: usize| {
        let to = at[a] + delta[a];
        if to.is_finite() {
            to.clamp(0.0, max[a].max(0.0))
        } else {
            at[a].clamp(0.0, max[a].max(0.0))
        }
    };
    [axis(0), axis(1)]
}

/// How far past an element's own box its clip reaches on an axis nothing cuts, px of the element:
/// more than any size a rule may name ([`lince_wire::container::LIMIT`]), and small enough for the
/// rectangle's centre to stay exact to a sixteenth of a px in `f32`.
pub const CLIP_FREE: f64 = 1.0e6;

/// The placement-level clip of an element, in its own space (its top-left the origin, its own
/// px): `[x, y, w, h]`. `cut` is the world interval that cuts it on each axis (`None`: nothing
/// cuts it there); `tl` is the element's top-left in the world, `size` its box, `scale` its
/// scale. `None` when nothing cuts it on either axis, or a number is not finite: no clip.
pub fn clip_rect(
    cut: [Option<[f64; 2]>; 2],
    tl: [f64; 2],
    size: [f32; 2],
    scale: f64,
) -> Option<[f32; 4]> {
    if cut[0].is_none() && cut[1].is_none() {
        return None;
    }
    if !(scale.is_finite() && scale > 1e-9) {
        return None;
    }
    let mut rect = [0.0f32; 4];
    for axis in 0..2 {
        let (lo, hi) = match cut[axis] {
            Some([a, b]) => ((a - tl[axis]) / scale, (b - tl[axis]) / scale),
            None => (-CLIP_FREE, f64::from(size[axis]) + CLIP_FREE),
        };
        if !(lo.is_finite() && hi.is_finite()) {
            return None;
        }
        let lo = lo.clamp(-CLIP_FREE, 2.0 * CLIP_FREE);
        let hi = hi.clamp(lo, 2.0 * CLIP_FREE);
        rect[axis] = lo as f32;
        rect[axis + 2] = (hi - lo) as f32;
    }
    Some(rect)
}

/// What cuts the members of a container whose box is the world interval `own` on each axis and
/// whose rules are `rules`, itself cut by `above`: on an axis the container clips or scrolls,
/// its own interval met with what cuts it; on the others, what cuts it.
pub fn cut_below(
    above: [Option<[f64; 2]>; 2],
    own: [[f64; 2]; 2],
    rules: &LayoutRules,
) -> [Option<[f64; 2]>; 2] {
    let mut cut = above;
    for axis in 0..2 {
        if rules.overflow[axis] == Overflow::Visible {
            continue;
        }
        let [lo, hi] = own[axis];
        cut[axis] = Some(match above[axis] {
            Some([a, b]) => {
                let lo = lo.max(a);
                [lo, hi.min(b).max(lo)]
            }
            None => [lo, hi],
        });
    }
    cut
}

/// The layouts the Stage holds.
#[derive(Debug, Default)]
pub(crate) struct Layouts {
    rules: HashMap<ItemId, LayoutRules>,
    /// Member → container.
    parent: HashMap<ItemId, ItemId>,
    /// Container → members, in flow order.
    members: HashMap<ItemId, Vec<ItemId>>,
    /// Each member's top-left in its container as last placed, px of the container, before the
    /// container's scroll is taken from it.
    offset: HashMap<ItemId, [f32; 2]>,
    /// Container → how far its members are scrolled, px of the container (absent: not at all).
    scroll: HashMap<ItemId, [f32; 2]>,
    /// Container → how far they can be, from its last solve (absent: it does not scroll).
    scroll_max: HashMap<ItemId, [f32; 2]>,
    /// Element → the clip record its root names (the gated placement clip; empty with the gate
    /// off).
    clips: HashMap<ItemId, u32>,
    /// The member under the pointer: not cut by what is above it until it is dropped.
    lifted: Option<ItemId>,
    /// A solve is placing members: what their moves report is not a change.
    placing: bool,
    /// Trees solved so far.
    pub solved: u64,
    /// Scroll steps that moved a container's members.
    pub scrolls: u64,
    /// Clip records written (the gated placement clip).
    pub clip_writes: u64,
}

impl Layouts {
    fn concerns(&self, item: ItemId) -> bool {
        self.parent.contains_key(&item) || self.members.contains_key(&item)
    }

    /// How far `container`'s members are scrolled.
    fn scroll_of(&self, container: ItemId) -> [f32; 2] {
        self.scroll.get(&container).copied().unwrap_or([0.0, 0.0])
    }

    /// The nearest container from `item` outward (itself first) that scrolls its members.
    fn scroller_of(&self, item: ItemId) -> Option<ItemId> {
        if self.scroll_max.is_empty() {
            return None;
        }
        let mut at = item;
        for _ in 0..=MAX_DEPTH {
            if self.scroll_max.contains_key(&at) {
                return Some(at);
            }
            at = *self.parent.get(&at)?;
        }
        None
    }

    /// The outermost container `item` is inside (itself when nothing contains it), and how deep
    /// `item` lies in it.
    fn root_of(&self, item: ItemId) -> (ItemId, usize) {
        let (mut at, mut depth) = (item, 0);
        while let Some(&p) = self.parent.get(&at) {
            at = p;
            depth += 1;
            if depth > MAX_DEPTH {
                break;
            }
        }
        (at, depth)
    }

    /// How deep the tree under `item` goes (0: no members).
    fn height(&self, item: ItemId, guard: usize) -> usize {
        if guard > MAX_DEPTH {
            return guard;
        }
        self.members.get(&item).map_or(0, |m| {
            1 + m
                .iter()
                .map(|&c| self.height(c, guard + 1))
                .max()
                .unwrap_or(0)
        })
    }

    fn detach(&mut self, item: ItemId) {
        if let Some(p) = self.parent.remove(&item) {
            if let Some(m) = self.members.get_mut(&p) {
                m.retain(|&c| c != item);
                if m.is_empty() {
                    self.members.remove(&p);
                    self.scroll.remove(&p);
                    self.scroll_max.remove(&p);
                }
            }
            self.offset.remove(&item);
        }
    }
}

impl<H: Host> Stage<H> {
    /// An element's top-left corner (world units), its box (its own px) and its scale.
    fn layout_frame(&self, item: ItemId) -> Option<([f64; 2], [f32; 2], f64)> {
        let row = self.item_row(item)?;
        let p = self.shell.placements.resolved[row as usize];
        let h = self.shell.placements.half_ext[row as usize];
        let s = f64::from(p.scale);
        Some((
            [
                p.pos[0] - f64::from(h[0]) * s,
                p.pos[1] - f64::from(h[1]) * s,
            ],
            [2.0 * h[0], 2.0 * h[1]],
            s,
        ))
    }

    /// `item`'s layout rules (`None`: the default — a fixed box whose members stay where they
    /// are). The tree it belongs to is solved again. Rules that are not valid are not taken.
    pub fn set_layout_rules(&mut self, item: ItemId, rules: Option<LayoutRules>) {
        let l = &mut self.shell.layouts;
        let changed = match rules {
            Some(r) if r.valid() => l.rules.insert(item, r) != Some(r),
            Some(_) => {
                self.counters.requests_ignored += 1;
                false
            }
            None => l.rules.remove(&item).is_some(),
        };
        if changed && self.shell.layouts.concerns(item) {
            self.layout_solve(item);
        }
    }

    /// Puts `item` inside `container` (`None`: takes it out). It keeps where it is, as its place
    /// in a free container; in a row, a column or a grid it goes last. Refused — the reason
    /// comes back — when the two are not both elements of one workspace, when it would put an
    /// element inside itself, or nest deeper than [`MAX_DEPTH`].
    pub fn set_layout_parent(
        &mut self,
        item: ItemId,
        container: Option<ItemId>,
    ) -> Result<(), &'static str> {
        let Some(container) = container else {
            let (root, _) = self.shell.layouts.root_of(item);
            self.shell.layouts.detach(item);
            if root != item {
                self.layout_solve(root);
                self.layout_clips(item);
            }
            return Ok(());
        };
        if self.shell.layouts.parent.get(&item) == Some(&container) {
            return Ok(());
        }
        let (Some(row), Some(crow)) = (self.item_row(item), self.item_row(container)) else {
            return Err("This item is no longer available.");
        };
        if self.shell.placements.workspace[row as usize]
            != self.shell.placements.workspace[crow as usize]
        {
            return Err("An item goes inside a Sand of its own workspace.");
        }
        let (root, depth) = self.shell.layouts.root_of(container);
        if container == item || root == item {
            return Err("An item cannot go inside itself.");
        }
        let mut at = container;
        while let Some(&p) = self.shell.layouts.parent.get(&at) {
            if p == item {
                return Err("An item cannot go inside itself.");
            }
            at = p;
        }
        if depth + 1 + self.shell.layouts.height(item, 0) > MAX_DEPTH {
            return Err("Sands nest eight deep at most.");
        }
        self.area_body_leave_item(item);
        self.area_body_leave_item(container);
        let old_root = self.shell.layouts.root_of(item).0;
        self.shell.layouts.detach(item);
        let scroll = self.shell.layouts.scroll_of(container);
        let offset = match (self.layout_frame(item), self.layout_frame(container)) {
            (Some((tl, _, _)), Some((ctl, _, s))) => [
                ((tl[0] - ctl[0]) / s.max(1e-9)) as f32 + scroll[0],
                ((tl[1] - ctl[1]) / s.max(1e-9)) as f32 + scroll[1],
            ],
            _ => [0.0, 0.0],
        };
        let l = &mut self.shell.layouts;
        l.parent.insert(item, container);
        l.members.entry(container).or_default().push(item);
        l.offset.insert(item, offset);
        if old_root != item {
            self.layout_solve(old_root);
        }
        self.layout_solve(container);
        Ok(())
    }

    /// `item`'s rules as the Stage holds them, the container it is inside, and its members in
    /// flow order.
    pub fn layout_of(&self, item: ItemId) -> (Option<LayoutRules>, Option<ItemId>, Vec<ItemId>) {
        let l = &self.shell.layouts;
        (
            l.rules.get(&item).copied(),
            l.parent.get(&item).copied(),
            l.members.get(&item).cloned().unwrap_or_default(),
        )
    }

    /// The element `item` could be put inside: the topmost other element of its workspace whose
    /// box holds `item`'s centre and that is not inside `item` itself. Hidden and removed
    /// elements, program windows and elements pinned to the screen are passed over.
    pub fn layout_under(&self, item: ItemId) -> Option<ItemId> {
        use crate::shell::placements::{ContentRef, pl_flags};
        let row = self.item_row(item)?;
        let pl = &self.shell.placements;
        let centre = pl.resolved[row as usize].pos;
        let ws = self
            .shell
            .workspaces
            .get(pl.workspace[row as usize] as usize)?;
        ws.z_list.iter().rev().find_map(|&r| {
            let i = r as usize;
            if r == row
                || pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED | pl_flags::PINNED) != 0
            {
                return None;
            }
            let ContentRef::Native(other) = pl.content[i] else {
                return None;
            };
            let (p, h, s) = (
                pl.resolved[i].pos,
                pl.half_ext[i],
                f64::from(pl.resolved[i].scale),
            );
            let inside = (centre[0] - p[0]).abs() <= f64::from(h[0]) * s
                && (centre[1] - p[1]).abs() <= f64::from(h[1]) * s;
            let mut at = other;
            let mut mine = false;
            for _ in 0..=MAX_DEPTH {
                match self.shell.layouts.parent.get(&at) {
                    Some(&p) if p == item => {
                        mine = true;
                        break;
                    }
                    Some(&p) => at = p,
                    None => break,
                }
            }
            (inside && !mine).then_some(other)
        })
    }

    /// Whether `item` is a container with members, or a member.
    pub(crate) fn in_layout(&self, item: ItemId) -> bool {
        self.shell.layouts.concerns(item)
    }

    /// `item` went (removed for good): it is in no layout any more, and its members are free.
    pub(crate) fn layout_forget(&mut self, item: ItemId) {
        if !self.shell.layouts.concerns(item) && !self.shell.layouts.rules.contains_key(&item) {
            return;
        }
        let root = self.shell.layouts.root_of(item).0;
        self.shell.layouts.detach(item);
        self.shell.layouts.rules.remove(&item);
        self.shell.layouts.scroll.remove(&item);
        self.shell.layouts.scroll_max.remove(&item);
        if self.shell.layouts.lifted == Some(item) {
            self.shell.layouts.lifted = None;
        }
        let freed = self.shell.layouts.members.remove(&item).unwrap_or_default();
        for c in &freed {
            self.shell.layouts.parent.remove(c);
            self.shell.layouts.offset.remove(c);
        }
        if root != item {
            self.layout_solve(root);
        }
        self.layout_clips(item);
        for c in freed {
            self.layout_clips(c);
        }
    }

    /// The user dropped or resized `item` (or an undo put it back): a member takes the place it
    /// was dropped at — its offset in a free container, its turn in a flow — and its tree is
    /// solved again.
    pub(crate) fn layout_moved(&mut self, item: ItemId) {
        if self.shell.layouts.placing
            || !self.shell.layouts.concerns(item)
            || self.holds_kanban_layout(item)
        {
            return;
        }
        if self.shell.layouts.lifted == Some(item) {
            self.shell.layouts.lifted = None;
        }
        if let Some(&container) = self.shell.layouts.parent.get(&item)
            && let (Some((tl, size, _)), Some((ctl, _, s))) =
                (self.layout_frame(item), self.layout_frame(container))
        {
            let s = s.max(1e-9);
            let scroll = self.shell.layouts.scroll_of(container);
            let local = self
                .plane_offset(container, item)
                .unwrap_or([((tl[0] - ctl[0]) / s) as f32, ((tl[1] - ctl[1]) / s) as f32]);
            let offset = [local[0] + scroll[0], local[1] + scroll[1]];
            let flow = self
                .shell
                .layouts
                .rules
                .get(&container)
                .map_or(Flow::Free, |r| r.flow);
            let centre = [offset[0] + size[0] * 0.5, offset[1] + size[1] * 0.5];
            let others: Vec<(ItemId, [f32; 2])> = self
                .shell
                .layouts
                .members
                .get(&container)
                .map_or(Vec::new(), |m| {
                    m.iter()
                        .filter(|&&c| c != item)
                        .filter_map(|&c| {
                            let o = self.shell.layouts.offset.get(&c).copied()?;
                            let (_, size, _) = self.layout_frame(c)?;
                            Some((c, [o[0] + size[0] * 0.5, o[1] + size[1] * 0.5]))
                        })
                        .collect()
                });
            let past = |c: &[f32; 2]| match flow {
                Flow::Row => c[0] > centre[0],
                Flow::Column => c[1] > centre[1],
                Flow::Grid => {
                    c[1] > centre[1] + size[1] * 0.5
                        || ((c[1] - centre[1]).abs() <= size[1] * 0.5 && c[0] > centre[0])
                }
                Flow::Free => false,
            };
            let l = &mut self.shell.layouts;
            l.offset.insert(item, offset);
            if flow != Flow::Free
                && let Some(m) = l.members.get_mut(&container)
            {
                let before = others.iter().find(|(_, c)| past(c)).map(|(c, _)| *c);
                m.retain(|&c| c != item);
                let at = before
                    .and_then(|b| m.iter().position(|&c| c == b))
                    .unwrap_or(m.len());
                m.insert(at, item);
            }
        }
        self.layout_solve(item);
    }

    /// `item` moves under the pointer: what is inside it goes with it (`layout_carry`). No
    /// solving. Two map lookups for an element with no members and no cut.
    pub(crate) fn layout_ride(&mut self, item: ItemId) {
        if self.shell.layouts.placing {
            return;
        }
        if self.shell.layouts.clips.contains_key(&item) && self.shell.layouts.lifted != Some(item) {
            self.shell.layouts.lifted = Some(item);
            self.layout_clips(item);
        }
        self.layout_carry(item);
    }

    /// Carries what is inside `item` to where `item` is now: each member at its offset from its
    /// container's corner, less what the container is scrolled by. No solving.
    pub(crate) fn layout_carry(&mut self, item: ItemId) {
        if self.shell.layouts.placing || !self.shell.layouts.members.contains_key(&item) {
            return;
        }
        self.shell.layouts.placing = true;
        let mut stack = vec![(item, 0usize)];
        while let Some((container, depth)) = stack.pop() {
            let Some((ctl, _, s)) = self.layout_frame(container) else {
                continue;
            };
            let scroll = self.shell.layouts.scroll_of(container);
            for member in self
                .shell
                .layouts
                .members
                .get(&container)
                .cloned()
                .unwrap_or_default()
            {
                if self.holds_kanban_layout(member) {
                    continue;
                }
                let (Some(o), Some((_, size, _))) = (
                    self.shell.layouts.offset.get(&member).copied(),
                    self.layout_frame(member),
                ) else {
                    continue;
                };
                let o = [o[0] - scroll[0], o[1] - scroll[1]];
                if self.place_plane_card(container, member, o, size) {
                    continue;
                }
                let centre = [
                    ctl[0] + (f64::from(o[0]) + f64::from(size[0]) * 0.5) * s,
                    ctl[1] + (f64::from(o[1]) + f64::from(size[1]) * 0.5) * s,
                ];
                self.move_item(member, centre[0], centre[1]);
                self.anchors_ride(member);
                if depth < MAX_DEPTH && self.shell.layouts.members.contains_key(&member) {
                    stack.push((member, depth + 1));
                }
            }
        }
        self.shell.layouts.placing = false;
    }

    /// `item`'s content reported a new size: a member that fits its content may take it.
    pub(crate) fn layout_natural(&mut self, item: ItemId) {
        if self.shell.layouts.placing || !self.shell.layouts.parent.contains_key(&item) {
            return;
        }
        if self
            .shell
            .layouts
            .rules
            .get(&item)
            .is_some_and(|r| r.axes.iter().any(|a| a.sizing == Sizing::Fit))
        {
            self.layout_solve(item);
        }
    }

    /// Solves the tree `item` belongs to and places its members: each takes its solved size
    /// (an element is told with a `Configure`, as for any resize) and its place from its
    /// container's top-left; a root that fits its members is resized from its top-left corner.
    pub(crate) fn layout_solve(&mut self, item: ItemId) {
        if self.shell.layouts.placing {
            return;
        }
        let (root, _) = self.shell.layouts.root_of(item);
        let mut items: Vec<ItemId> = Vec::new();
        let mut nodes: Vec<Node> = Vec::new();
        let mut corners: Vec<[f64; 2]> = Vec::new();
        let mut depths: Vec<usize> = Vec::new();
        let Some((tl, own, s)) = self.layout_frame(root) else {
            return;
        };
        let rules_of = |l: &Layouts, i: ItemId| l.rules.get(&i).copied().unwrap_or_default();
        items.push(root);
        nodes.push(Node::new(rules_of(&self.shell.layouts, root), None, own));
        corners.push(tl);
        depths.push(0);
        let mut k = 0;
        while k < nodes.len() {
            if depths[k] < MAX_DEPTH {
                for member in self
                    .shell
                    .layouts
                    .members
                    .get(&items[k])
                    .cloned()
                    .unwrap_or_default()
                {
                    let Some((_, own, _)) = self.layout_frame(member) else {
                        continue;
                    };
                    let mut node = Node::new(rules_of(&self.shell.layouts, member), Some(k), own);
                    node.offset = self
                        .shell
                        .layouts
                        .offset
                        .get(&member)
                        .copied()
                        .unwrap_or([0.0, 0.0]);
                    if let Some(n) = self.items.get(member as usize).and_then(|it| it.natural) {
                        node.natural = n;
                    }
                    let at = nodes.len();
                    nodes[k].children.push(at);
                    items.push(member);
                    nodes.push(node);
                    corners.push([0.0, 0.0]);
                    depths.push(depths[k] + 1);
                }
            }
            k += 1;
        }
        if nodes.len() == 1 {
            self.shell.layouts.scroll.remove(&root);
            self.shell.layouts.scroll_max.remove(&root);
            return;
        }
        let order: Vec<usize> = (0..nodes.len()).collect();
        solve(&mut nodes, &order);
        self.shell.layouts.solved += 1;
        let mut shift: Vec<[f32; 2]> = vec![[0.0, 0.0]; nodes.len()];
        for i in 0..nodes.len() {
            if nodes[i].children.is_empty() {
                continue;
            }
            let max = scroll_max(&nodes[i].rules, nodes[i].size, extent_of(&nodes, i));
            let l = &mut self.shell.layouts;
            if max == [0.0, 0.0] {
                l.scroll.remove(&items[i]);
                l.scroll_max.remove(&items[i]);
                continue;
            }
            l.scroll_max.insert(items[i], max);
            let at = scrolled(l.scroll_of(items[i]), [0.0, 0.0], max);
            if at == [0.0, 0.0] {
                l.scroll.remove(&items[i]);
            } else {
                l.scroll.insert(items[i], at);
            }
            shift[i] = at;
        }
        self.shell.layouts.placing = true;
        for i in 0..nodes.len() {
            let (size, own) = (nodes[i].size, nodes[i].own);
            let corner = match nodes[i].parent {
                None => corners[0],
                Some(p) => [
                    corners[p][0] + f64::from(nodes[i].offset[0] - shift[p][0]) * s,
                    corners[p][1] + f64::from(nodes[i].offset[1] - shift[p][1]) * s,
                ],
            };
            corners[i] = corner;
            if nodes[i].parent.is_some() {
                self.shell.layouts.offset.insert(items[i], nodes[i].offset);
            }
            if self.holds_kanban_layout(items[i]) {
                continue;
            }
            let Some(row) = self.item_row(items[i]) else {
                continue;
            };
            let resized = (size[0] - own[0]).abs() > 0.01 || (size[1] - own[1]).abs() > 0.01;
            let centre = [
                corner[0] + f64::from(size[0]) * 0.5 * s,
                corner[1] + f64::from(size[1]) * 0.5 * s,
            ];
            let at = self.shell.placements.resolved[row as usize].pos;
            let moved = (at[0] - centre[0]).abs() > 1e-6 || (at[1] - centre[1]).abs() > 1e-6;
            if resized && size[0] > 0.0 && size[1] > 0.0 {
                let root_plane = if nodes[i].parent.is_none() {
                    self.resized_plane(items[i], size)
                } else {
                    None
                };
                self.resize_item(items[i], size);
                if let Some((frame, half)) = root_plane {
                    self.place_row_box(row, frame, half);
                    continue;
                }
            }
            if let Some(p) = nodes[i].parent {
                let offset = [
                    nodes[i].offset[0] - shift[p][0],
                    nodes[i].offset[1] - shift[p][1],
                ];
                if self.place_plane_card(items[p], items[i], offset, size) {
                    continue;
                }
            }
            if moved || resized {
                self.stop_row_slide(row);
                self.move_item(items[i], centre[0], centre[1]);
                self.owner_moved(items[i]);
            }
        }
        self.shell.layouts.placing = false;
        self.layout_clips(root);
    }

    /// Trees solved, scroll steps that moved members, and clip records written, so far.
    pub fn layout_counts(&self) -> (u64, u64, u64) {
        let l = &self.shell.layouts;
        (l.solved, l.scrolls, l.clip_writes)
    }

    /// Whether any container scrolls its members: the wheel's test before it looks further.
    pub(crate) fn layout_has_scrollers(&self) -> bool {
        !self.shell.layouts.scroll_max.is_empty()
    }

    /// Whether the wheel over `item` belongs to a container that scrolls its members: `item`
    /// itself or one it is inside.
    pub(crate) fn layout_scrolls(&self, item: ItemId) -> bool {
        self.shell.layouts.scroller_of(item).is_some()
    }

    /// How far `container`'s members are scrolled and how far they can be, px of the container
    /// (`None`: it does not scroll).
    pub fn layout_scroll(&self, container: ItemId) -> Option<([f32; 2], [f32; 2])> {
        let l = &self.shell.layouts;
        l.scroll_max
            .get(&container)
            .map(|&max| (l.scroll_of(container), max))
    }

    /// A wheel step of `delta` px over `item`: from `item` outward, the nearest container that
    /// scrolls its members and can still move by it takes the step (as scrollers inside an
    /// element do). Its members are carried to their new places and, with the gated clip, cut
    /// again. `true` when something moved; at every limit nothing does.
    pub(crate) fn layout_scroll_by(&mut self, item: ItemId, delta: [f32; 2]) -> bool {
        if self.shell.layouts.placing {
            return false;
        }
        let mut from = item;
        for _ in 0..=MAX_DEPTH {
            let Some(container) = self.shell.layouts.scroller_of(from) else {
                return false;
            };
            let l = &mut self.shell.layouts;
            let max = l.scroll_max.get(&container).copied().unwrap_or([0.0, 0.0]);
            let at = l.scroll_of(container);
            let to = scrolled(at, delta, max);
            if to != at {
                if to == [0.0, 0.0] {
                    l.scroll.remove(&container);
                } else {
                    l.scroll.insert(container, to);
                }
                l.scrolls += 1;
                self.layout_carry(container);
                self.layout_clips(container);
                return true;
            }
            let Some(&outer) = self.shell.layouts.parent.get(&container) else {
                return false;
            };
            from = outer;
        }
        false
    }

    /// A wheel step at world point `world` of view `view`, where no element took it (a
    /// container's own box may let the pointer through): the topmost container there that
    /// scrolls its members and that the view draws at Live takes it. `None` when no such
    /// container is under the point (the wheel is the canvas's); `Some(moved)` otherwise.
    pub(crate) fn layout_wheel_in(
        &mut self,
        view: u32,
        world: [f64; 2],
        delta: [f32; 2],
    ) -> Option<bool> {
        use crate::shell::placements::pl_flags;
        let v = self.shell.views.get(view as usize)?;
        let pl = &self.shell.placements;
        let mut top: Option<(u32, ItemId)> = None;
        for &container in self.shell.layouts.scroll_max.keys() {
            let Some(row) = self.item_row(container) else {
                continue;
            };
            let i = row as usize;
            if pl.workspace[i] != v.workspace
                || pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0
                || v.level_of(row) < lince_wire::Lod::Live
            {
                continue;
            }
            if world[0] < pl.bx0[i]
                || world[0] > pl.bx1[i]
                || world[1] < pl.by0[i]
                || world[1] > pl.by1[i]
            {
                continue;
            }
            if top.is_none_or(|(rank, _)| pl.z_rank[i] > rank) {
                top = Some((pl.z_rank[i], container));
            }
        }
        let (_, container) = top?;
        Some(self.layout_scroll_by(container, delta))
    }

    /// Whether item-space point `local` of row `row` shows through the row's placement clip
    /// (a row with none shows everywhere): a cut member is hit only where it shows.
    pub(crate) fn layout_shows(&self, row: crate::shell::placements::Row, local: [f32; 2]) -> bool {
        let slot = self
            .shell
            .placements
            .clip
            .get(row as usize)
            .copied()
            .unwrap_or(0);
        if slot == 0 {
            return true;
        }
        let r = self.tables.clips.get(slot).rect;
        local[0] >= r[0] && local[1] >= r[1] && local[0] <= r[0] + r[2] && local[1] <= r[1] + r[3]
    }

    /// Writes the placement clip of every element of the tree `item` belongs to: each is cut,
    /// on every axis, by the boxes of the containers above it that clip or scroll on that axis
    /// ([`cut_below`], [`clip_rect`]); the member under the pointer and what nothing cuts have
    /// no clip. One record and one root write per element whose cut changed; nothing for one
    /// whose cut is what it was.
    ///
    /// **Gated** (`lince_wire::unvalidated`, `path::PLACEMENT_CLIP`): the root-level clip of
    /// `prim.wgsl` has never been drawn with. With the gate off this returns at once, no record
    /// exists and every root's clip slot stays 0.
    pub(crate) fn layout_clips(&mut self, item: ItemId) {
        if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PLACEMENT_CLIP) {
            return;
        }
        let (root, _) = self.shell.layouts.root_of(item);
        #[allow(
            clippy::type_complexity,
            reason = "an element, the clip above it on each axis and its depth"
        )]
        let mut stack: Vec<(ItemId, [Option<[f64; 2]>; 2], usize)> = vec![(root, [None, None], 0)];
        while let Some((at, above, depth)) = stack.pop() {
            let above = if self.shell.layouts.lifted == Some(at) || self.holds_kanban_layout(at) {
                [None, None]
            } else {
                above
            };
            self.layout_clip_set(at, above);
            if depth >= MAX_DEPTH {
                continue;
            }
            let Some(members) = self.shell.layouts.members.get(&at).cloned() else {
                continue;
            };
            let below = match self.layout_frame(at) {
                Some((tl, size, s)) => {
                    let rules = self
                        .shell
                        .layouts
                        .rules
                        .get(&at)
                        .copied()
                        .unwrap_or_default();
                    let own = [
                        [tl[0], tl[0] + f64::from(size[0]) * s],
                        [tl[1], tl[1] + f64::from(size[1]) * s],
                    ];
                    cut_below(above, own, &rules)
                }
                None => above,
            };
            for member in members {
                stack.push((member, below, depth + 1));
            }
        }
    }

    /// Gives `item`'s placement the clip that `cut` leaves of it, or takes its clip away when
    /// nothing cuts it (or it stands turned, or no clip slot is left: it shows whole). Called
    /// only behind the gate ([`Stage::layout_clips`]).
    fn layout_clip_set(&mut self, item: ItemId, cut: [Option<[f64; 2]>; 2]) {
        let had = self.shell.layouts.clips.get(&item).copied();
        let Some(row) = self.item_row(item) else {
            if let Some(slot) = had {
                self.shell.layouts.clips.remove(&item);
                let last = self.gfx.last_submitted();
                self.tables.clips.free(slot, last);
            }
            return;
        };
        let i = row as usize;
        let plane = self
            .shell
            .layouts
            .parent
            .get(&item)
            .copied()
            .filter(|_| self.plane_parent_row(item).is_some());
        let rect = if self.shell.layouts.lifted == Some(item) || self.holds_kanban_layout(item) {
            None
        } else if let Some(parent) = plane {
            let (_, box_size, _) = self.layout_frame(parent).expect("the plane of this card");
            let (_, size, _) = self.layout_frame(item).expect("the card row");
            let rules = self
                .shell
                .layouts
                .rules
                .get(&parent)
                .copied()
                .unwrap_or_default();
            let offset = self.shell.layouts.offset[&item];
            let scroll = self.shell.layouts.scroll_of(parent);
            let tl = [
                f64::from(offset[0] - scroll[0]),
                f64::from(offset[1] - scroll[1]),
            ];
            let cut = cut_below(
                [None, None],
                [[0., f64::from(box_size[0])], [0., f64::from(box_size[1])]],
                &rules,
            );
            clip_rect(cut, tl, size, 1.)
        } else {
            match self.layout_frame(item) {
                Some((tl, size, s)) if !self.shell.placements.resolved[i].is_rotated() => {
                    clip_rect(cut, tl, size, s)
                }
                _ => None,
            }
        };
        let slot = match (rect, had) {
            (None, None) => return,
            (None, Some(slot)) => {
                self.shell.layouts.clips.remove(&item);
                let last = self.gfx.last_submitted();
                self.tables.clips.free(slot, last);
                0
            }
            (Some(rect), _) => {
                let record = ClipGpu {
                    rect,
                    ..Default::default()
                };
                let slot = match had {
                    Some(slot) => {
                        if self.tables.clips.get(slot) == record
                            && self.shell.placements.clip[i] == slot
                        {
                            return;
                        }
                        slot
                    }
                    None => {
                        let Some(slot) = self.tables.clips.alloc() else {
                            self.counters.requests_ignored += 1;
                            return;
                        };
                        self.shell.layouts.clips.insert(item, slot);
                        slot
                    }
                };
                self.tables.clips.write(slot, record);
                self.shell.layouts.clip_writes += 1;
                slot
            }
        };
        let h = self.shell.placements.half_ext[i];
        let bounds = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
        self.shell.placements.clip[i] = slot;
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[i]);
        self.damage_row(row, &bounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::container::AxisRule;

    fn rules(flow: Flow, w: Sizing, h: Sizing) -> LayoutRules {
        LayoutRules {
            axes: [
                AxisRule {
                    sizing: w,
                    ..AxisRule::default()
                },
                AxisRule {
                    sizing: h,
                    ..AxisRule::default()
                },
            ],
            flow,
            columns: 2,
            padding: 10.0,
            gap: 5.0,
            ..LayoutRules::default()
        }
    }

    fn tree(root: LayoutRules, own: [f32; 2], members: &[(LayoutRules, [f32; 2])]) -> Vec<Node> {
        let mut nodes = vec![Node::new(root, None, own)];
        for (k, (r, own)) in members.iter().enumerate() {
            nodes.push(Node::new(*r, Some(0), *own));
            nodes[0].children.push(k + 1);
        }
        nodes
    }

    fn solved(mut nodes: Vec<Node>) -> Vec<Node> {
        let order: Vec<usize> = (0..nodes.len()).collect();
        solve(&mut nodes, &order);
        nodes
    }

    #[test]
    fn a_row_puts_members_side_by_side_and_a_filling_one_takes_the_rest() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let fill = rules(Flow::Free, Sizing::Fill, Sizing::Fill);
        let n = solved(tree(
            rules(Flow::Row, Sizing::Fixed, Sizing::Fixed),
            [400.0, 100.0],
            &[
                (fixed, [100.0, 40.0]),
                (fill, [50.0, 50.0]),
                (fixed, [60.0, 30.0]),
            ],
        ));
        assert_eq!(n[0].size, [400.0, 100.0]);
        assert_eq!((n[1].offset, n[1].size), ([10.0, 10.0], [100.0, 40.0]));
        assert_eq!((n[2].offset, n[2].size), ([115.0, 10.0], [210.0, 80.0]));
        assert_eq!((n[3].offset, n[3].size), ([330.0, 10.0], [60.0, 30.0]));
    }

    #[test]
    fn a_container_that_fits_is_as_large_as_its_members() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let n = solved(tree(
            rules(Flow::Column, Sizing::Fit, Sizing::Fit),
            [999.0, 999.0],
            &[(fixed, [100.0, 40.0]), (fixed, [60.0, 30.0])],
        ));
        assert_eq!(n[0].size, [120.0, 95.0]);
        assert_eq!((n[1].offset, n[2].offset), ([10.0, 10.0], [10.0, 55.0]));
    }

    #[test]
    fn a_grid_gives_each_column_its_widest_member_and_each_row_its_tallest() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let n = solved(tree(
            rules(Flow::Grid, Sizing::Fit, Sizing::Fit),
            [1.0, 1.0],
            &[
                (fixed, [100.0, 40.0]),
                (fixed, [60.0, 70.0]),
                (fixed, [30.0, 20.0]),
            ],
        ));
        assert_eq!(
            (n[1].offset, n[2].offset, n[3].offset),
            ([10.0, 10.0], [115.0, 10.0], [10.0, 85.0])
        );
        assert_eq!(n[0].size, [185.0, 115.0]);
    }

    #[test]
    fn a_free_container_keeps_members_where_they_are_past_its_padding() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let mut nodes = tree(
            rules(Flow::Free, Sizing::Fixed, Sizing::Fixed),
            [300.0, 200.0],
            &[(fixed, [50.0, 50.0]), (fixed, [50.0, 50.0])],
        );
        nodes[1].offset = [120.0, 80.0];
        nodes[2].offset = [-40.0, 3.0];
        let n = solved(nodes);
        assert_eq!((n[1].offset, n[2].offset), ([120.0, 80.0], [10.0, 10.0]));
        assert_eq!(n[0].size, [300.0, 200.0]);
    }

    #[test]
    fn a_container_scrolls_by_what_its_members_have_past_its_box_on_its_scrolling_axes() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let mut column = rules(Flow::Column, Sizing::Fixed, Sizing::Fixed);
        column.overflow = [Overflow::Clip, Overflow::Scroll];
        let n = solved(tree(
            column,
            [150.0, 200.0],
            &[
                (fixed, [100.0, 80.0]),
                (fixed, [100.0, 80.0]),
                (fixed, [100.0, 80.0]),
            ],
        ));
        let extent = extent_of(&n, 0);
        assert_eq!(extent, [120.0, 270.0]);
        assert_eq!(scroll_max(&n[0].rules, n[0].size, extent), [0.0, 70.0]);
        assert_eq!(scroll_max(&n[0].rules, [150.0, 300.0], extent), [0.0, 0.0]);
        assert_eq!(extent_of(&n, 1), [20.0, 20.0]);
        assert_eq!(scrolled([0.0, 0.0], [5.0, 30.0], [0.0, 70.0]), [0.0, 30.0]);
        assert_eq!(
            scrolled([0.0, 30.0], [0.0, 100.0], [0.0, 70.0]),
            [0.0, 70.0]
        );
        assert_eq!(
            scrolled([0.0, 30.0], [0.0, -100.0], [0.0, 70.0]),
            [0.0, 0.0]
        );
        assert_eq!(
            scrolled([0.0, 30.0], [0.0, f32::NAN], [0.0, 70.0]),
            [0.0, 30.0]
        );
    }

    #[test]
    fn a_member_is_cut_by_the_boxes_above_it_on_the_axes_they_clip() {
        let mut clip_y = rules(Flow::Column, Sizing::Fixed, Sizing::Fixed);
        clip_y.overflow = [Overflow::Visible, Overflow::Scroll];
        let mut clip_both = clip_y;
        clip_both.overflow = [Overflow::Clip, Overflow::Clip];
        let outer = cut_below([None, None], [[100.0, 300.0], [50.0, 350.0]], &clip_y);
        assert_eq!(outer, [None, Some([50.0, 350.0])]);
        let rect = clip_rect(outer, [110.0, 20.0], [100.0, 80.0], 1.0).expect("cut on y");
        assert_eq!((rect[1], rect[3]), (30.0, 300.0));
        assert!(
            rect[0] <= -1.0e5 && rect[0] + rect[2] >= 100.0 + 1.0e5,
            "free on x: {rect:?}"
        );
        let rect = clip_rect(outer, [110.0, 20.0], [100.0, 80.0], 2.0).expect("cut on y");
        assert_eq!((rect[1], rect[3]), (15.0, 150.0));
        let inner = cut_below(outer, [[120.0, 220.0], [300.0, 400.0]], &clip_both);
        assert_eq!(inner, [Some([120.0, 220.0]), Some([300.0, 350.0])]);
        let none = cut_below(outer, [[0.0, 10.0], [400.0, 500.0]], &clip_both);
        assert_eq!(none[1], Some([400.0, 400.0]));
        assert_eq!(
            clip_rect(none, [0.0, 400.0], [10.0, 100.0], 1.0).map(|r| r[3]),
            Some(0.0)
        );
        assert_eq!(clip_rect([None, None], [0.0, 0.0], [10.0, 10.0], 1.0), None);
        assert_eq!(clip_rect(outer, [0.0, 0.0], [10.0, 10.0], 0.0), None);
        assert_eq!(
            clip_rect(outer, [f64::NAN, 0.0], [10.0, 10.0], 1.0).map(|r| r[1]),
            Some(50.0)
        );
        assert_eq!(clip_rect(outer, [0.0, f64::NAN], [10.0, 10.0], 1.0), None);
        let visible = rules(Flow::Row, Sizing::Fixed, Sizing::Fixed);
        assert_eq!(cut_below(outer, [[0.0, 1.0], [0.0, 1.0]], &visible), outer);
    }

    #[test]
    fn a_nested_container_is_a_member_and_lays_out_its_own() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let mut nodes = tree(
            rules(Flow::Row, Sizing::Fit, Sizing::Fit),
            [1.0, 1.0],
            &[
                (rules(Flow::Column, Sizing::Fit, Sizing::Fit), [1.0, 1.0]),
                (fixed, [40.0, 40.0]),
            ],
        );
        for own in [[30.0, 20.0], [50.0, 10.0]] {
            let at = nodes.len();
            nodes.push(Node::new(fixed, Some(1), own));
            nodes[1].children.push(at);
        }
        let n = solved(nodes);
        assert_eq!(n[1].size, [70.0, 55.0]);
        assert_eq!((n[3].offset, n[4].offset), ([10.0, 10.0], [10.0, 35.0]));
        assert_eq!((n[1].offset, n[2].offset), ([10.0, 10.0], [85.0, 10.0]));
        assert_eq!(n[0].size, [135.0, 75.0]);
    }
}
