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
//! **Not here** (DS-123): overflow. The rules carry Clip and Scroll, and the Stage shows every
//! member whole: cutting a placement by another's box is a placement-level clip nobody has
//! drawn with yet (render's path), and a scroll offset comes with it. Program windows are not
//! members.

mod rows;

use std::collections::HashMap;

use crate::host::Host;
use crate::stage::Stage;
use lince_wire::ItemId;
use lince_wire::container::{Flow, LayoutRules, MAX_DEPTH, Sizing};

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
        Node { rules, parent, children: Vec::new(), own, natural: own, offset: [0.0, 0.0], size: own }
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
    // A grid's column and row starts.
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
            Flow::Free => [nodes[child].offset[0].max(pad), nodes[child].offset[1].max(pad)],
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
        extent = [extent[0].max(offset[0] + size[0] + pad), extent[1].max(offset[1] + size[1] + pad)];
    }
    [extent[0].max(2.0 * pad), extent[1].max(2.0 * pad)]
}

/// Solves a layout tree: every node's `size`, and every member's `offset` in its container.
/// `order` lists the tree with each container before its members, the root first. The root's
/// Fill is its own box (nothing contains it).
pub fn solve(nodes: &mut [Node], order: &[usize]) {
    // Inside out: what each node would be with nothing to fill.
    for &i in order.iter().rev() {
        let content = if nodes[i].children.is_empty() { nodes[i].natural } else { arrange(nodes, i) };
        for axis in 0..2 {
            let rule = nodes[i].rules.axes[axis];
            let available = if nodes[i].parent.is_none() { nodes[i].own[axis] } else { rule.min };
            nodes[i].size[axis] = rule.resolve(nodes[i].own[axis], content[axis], available);
        }
    }
    // Outside in: the room each container leaves goes to its members that fill.
    for &i in order {
        let rules = nodes[i].rules;
        let count = nodes[i].children.len();
        if count == 0 {
            continue;
        }
        let available = [(nodes[i].size[0] - 2.0 * rules.padding).max(0.0), (nodes[i].size[1] - 2.0 * rules.padding).max(0.0)];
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
                    // A container that fits its members gives a filling one only its minimum.
                    rule.min
                } else if main == Some(axis) {
                    ((available[axis] - fixed - rules.gap * (count - 1) as f32) / filling as f32).max(0.0)
                } else if rules.flow == Flow::Grid {
                    let cells = if axis == 0 { cols } else { count.div_ceil(cols).max(1) };
                    ((available[axis] - rules.gap * (cells - 1) as f32) / cells as f32).max(0.0)
                } else if rules.flow == Flow::Free {
                    (nodes[i].size[axis] - nodes[c].offset[axis].max(rules.padding) - rules.padding).max(0.0)
                } else {
                    available[axis]
                };
                nodes[c].size[axis] = rule.resolve(nodes[c].own[axis], 0.0, space);
            }
        }
        arrange(nodes, i);
    }
    // Inside out again: a container that fits takes its members' final extent.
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
    // The members of a container whose size the last pass changed keep their offsets: they are
    // measured from its top-left, which stays.
}

/// The layouts the Stage holds.
#[derive(Debug, Default)]
pub(crate) struct Layouts {
    rules: HashMap<ItemId, LayoutRules>,
    /// Member → container.
    parent: HashMap<ItemId, ItemId>,
    /// Container → members, in flow order.
    members: HashMap<ItemId, Vec<ItemId>>,
    /// Each member's top-left in its container as last placed, px of the container.
    offset: HashMap<ItemId, [f32; 2]>,
    /// A solve is placing members: what their moves report is not a change.
    placing: bool,
    /// Trees solved so far.
    pub solved: u64,
}

impl Layouts {
    fn concerns(&self, item: ItemId) -> bool {
        self.parent.contains_key(&item) || self.members.contains_key(&item)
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
        self.members.get(&item).map_or(0, |m| 1 + m.iter().map(|&c| self.height(c, guard + 1)).max().unwrap_or(0))
    }

    fn detach(&mut self, item: ItemId) {
        if let Some(p) = self.parent.remove(&item) {
            if let Some(m) = self.members.get_mut(&p) {
                m.retain(|&c| c != item);
                if m.is_empty() {
                    self.members.remove(&p);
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
        Some(([p.pos[0] - f64::from(h[0]) * s, p.pos[1] - f64::from(h[1]) * s], [2.0 * h[0], 2.0 * h[1]], s))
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
    pub fn set_layout_parent(&mut self, item: ItemId, container: Option<ItemId>) -> Result<(), &'static str> {
        let Some(container) = container else {
            let (root, _) = self.shell.layouts.root_of(item);
            self.shell.layouts.detach(item);
            if root != item {
                self.layout_solve(root);
            }
            return Ok(());
        };
        if self.shell.layouts.parent.get(&item) == Some(&container) {
            return Ok(());
        }
        let (Some(row), Some(crow)) = (self.item_row(item), self.item_row(container)) else {
            return Err("This item is no longer available.");
        };
        if self.shell.placements.workspace[row as usize] != self.shell.placements.workspace[crow as usize] {
            return Err("An item goes inside a Sand of its own workspace.");
        }
        let (root, depth) = self.shell.layouts.root_of(container);
        if container == item || root == item {
            return Err("An item cannot go inside itself.");
        }
        // `item` is not above `container` (its root is another): the whole chain is clear of it
        // unless it lies in the middle of it.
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
        // The layout places both from now on: neither is a body a drawn Area moves (DS-130).
        self.area_body_leave_item(item);
        self.area_body_leave_item(container);
        let old_root = self.shell.layouts.root_of(item).0;
        self.shell.layouts.detach(item);
        // Where it is now, measured from the container's corner.
        let offset = match (self.layout_frame(item), self.layout_frame(container)) {
            (Some((tl, _, _)), Some((ctl, _, s))) => [((tl[0] - ctl[0]) / s.max(1e-9)) as f32, ((tl[1] - ctl[1]) / s.max(1e-9)) as f32],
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
        (l.rules.get(&item).copied(), l.parent.get(&item).copied(), l.members.get(&item).cloned().unwrap_or_default())
    }

    /// The element `item` could be put inside: the topmost other element of its workspace whose
    /// box holds `item`'s centre and that is not inside `item` itself. Hidden and removed
    /// elements, program windows and elements pinned to the screen are passed over.
    pub fn layout_under(&self, item: ItemId) -> Option<ItemId> {
        use crate::shell::placements::{ContentRef, pl_flags};
        let row = self.item_row(item)?;
        let pl = &self.shell.placements;
        let centre = pl.resolved[row as usize].pos;
        let ws = self.shell.workspaces.get(pl.workspace[row as usize] as usize)?;
        ws.z_list.iter().rev().find_map(|&r| {
            let i = r as usize;
            if r == row || pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED | pl_flags::PINNED) != 0 {
                return None;
            }
            let ContentRef::Native(other) = pl.content[i] else { return None };
            let (p, h, s) = (pl.resolved[i].pos, pl.half_ext[i], f64::from(pl.resolved[i].scale));
            let inside = (centre[0] - p[0]).abs() <= f64::from(h[0]) * s && (centre[1] - p[1]).abs() <= f64::from(h[1]) * s;
            // Not one of `item`'s own members, however deep.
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
        for c in self.shell.layouts.members.remove(&item).unwrap_or_default() {
            self.shell.layouts.parent.remove(&c);
            self.shell.layouts.offset.remove(&c);
        }
        if root != item {
            self.layout_solve(root);
        }
    }

    /// The user dropped or resized `item` (or an undo put it back): a member takes the place it
    /// was dropped at — its offset in a free container, its turn in a flow — and its tree is
    /// solved again.
    pub(crate) fn layout_moved(&mut self, item: ItemId) {
        if self.shell.layouts.placing || !self.shell.layouts.concerns(item) {
            return;
        }
        if let Some(&container) = self.shell.layouts.parent.get(&item)
            && let (Some((tl, size, _)), Some((ctl, _, s))) = (self.layout_frame(item), self.layout_frame(container))
        {
            let s = s.max(1e-9);
            let offset = [((tl[0] - ctl[0]) / s) as f32, ((tl[1] - ctl[1]) / s) as f32];
            let flow = self.shell.layouts.rules.get(&container).map_or(Flow::Free, |r| r.flow);
            let centre = [offset[0] + size[0] * 0.5, offset[1] + size[1] * 0.5];
            // Its turn: before the first other member whose centre lies past its own.
            let others: Vec<(ItemId, [f32; 2])> = self.shell.layouts.members.get(&container).map_or(Vec::new(), |m| {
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
                // Row by row: a member on a later row, or further along this one.
                Flow::Grid => c[1] > centre[1] + size[1] * 0.5 || ((c[1] - centre[1]).abs() <= size[1] * 0.5 && c[0] > centre[0]),
                Flow::Free => false,
            };
            let l = &mut self.shell.layouts;
            l.offset.insert(item, offset);
            if flow != Flow::Free
                && let Some(m) = l.members.get_mut(&container)
            {
                let before = others.iter().find(|(_, c)| past(c)).map(|(c, _)| *c);
                m.retain(|&c| c != item);
                let at = before.and_then(|b| m.iter().position(|&c| c == b)).unwrap_or(m.len());
                m.insert(at, item);
            }
        }
        self.layout_solve(item);
    }

    /// `item` moves under the pointer: what is inside it goes with it, each member at its offset
    /// from its container's corner. No solving. One map lookup for an element with no members.
    pub(crate) fn layout_ride(&mut self, item: ItemId) {
        if self.shell.layouts.placing || !self.shell.layouts.members.contains_key(&item) {
            return;
        }
        self.shell.layouts.placing = true;
        let mut stack = vec![(item, 0usize)];
        while let Some((container, depth)) = stack.pop() {
            let Some((ctl, _, s)) = self.layout_frame(container) else { continue };
            for member in self.shell.layouts.members.get(&container).cloned().unwrap_or_default() {
                let (Some(o), Some((_, size, _))) = (self.shell.layouts.offset.get(&member).copied(), self.layout_frame(member)) else { continue };
                let centre = [ctl[0] + (f64::from(o[0]) + f64::from(size[0]) * 0.5) * s, ctl[1] + (f64::from(o[1]) + f64::from(size[1]) * 0.5) * s];
                self.move_item(member, centre[0], centre[1]);
                // What rests beside the member's own points goes with it too (DS-93).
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
        if self.shell.layouts.rules.get(&item).is_some_and(|r| r.axes.iter().any(|a| a.sizing == Sizing::Fit)) {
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
        // The tree, containers before their members; members whose element is gone are left out.
        let mut items: Vec<ItemId> = Vec::new();
        let mut nodes: Vec<Node> = Vec::new();
        let mut corners: Vec<[f64; 2]> = Vec::new();
        let mut depths: Vec<usize> = Vec::new();
        let Some((tl, own, s)) = self.layout_frame(root) else { return };
        let rules_of = |l: &Layouts, i: ItemId| l.rules.get(&i).copied().unwrap_or_default();
        items.push(root);
        nodes.push(Node::new(rules_of(&self.shell.layouts, root), None, own));
        corners.push(tl);
        depths.push(0);
        let mut k = 0;
        while k < nodes.len() {
            if depths[k] < MAX_DEPTH {
                for member in self.shell.layouts.members.get(&items[k]).cloned().unwrap_or_default() {
                    let Some((_, own, _)) = self.layout_frame(member) else { continue };
                    let mut node = Node::new(rules_of(&self.shell.layouts, member), Some(k), own);
                    node.offset = self.shell.layouts.offset.get(&member).copied().unwrap_or([0.0, 0.0]);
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
            return;
        }
        let order: Vec<usize> = (0..nodes.len()).collect();
        solve(&mut nodes, &order);
        self.shell.layouts.solved += 1;
        self.shell.layouts.placing = true;
        for i in 0..nodes.len() {
            let (size, own) = (nodes[i].size, nodes[i].own);
            let corner = match nodes[i].parent {
                None => corners[0],
                Some(p) => [corners[p][0] + f64::from(nodes[i].offset[0]) * s, corners[p][1] + f64::from(nodes[i].offset[1]) * s],
            };
            corners[i] = corner;
            if nodes[i].parent.is_some() {
                self.shell.layouts.offset.insert(items[i], nodes[i].offset);
            }
            let Some(row) = self.item_row(items[i]) else { continue };
            let resized = (size[0] - own[0]).abs() > 0.01 || (size[1] - own[1]).abs() > 0.01;
            let centre = [corner[0] + f64::from(size[0]) * 0.5 * s, corner[1] + f64::from(size[1]) * 0.5 * s];
            let at = self.shell.placements.resolved[row as usize].pos;
            let moved = (at[0] - centre[0]).abs() > 1e-6 || (at[1] - centre[1]).abs() > 1e-6;
            if resized && size[0] > 0.0 && size[1] > 0.0 {
                self.resize_item(items[i], size);
            }
            if moved || resized {
                self.stop_row_slide(row);
                self.move_item(items[i], centre[0], centre[1]);
                // Its own Areas and cards follow it, as after a move by the user (`placing`
                // keeps this from solving again).
                self.owner_moved(items[i]);
            }
        }
        self.shell.layouts.placing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::container::AxisRule;

    fn rules(flow: Flow, w: Sizing, h: Sizing) -> LayoutRules {
        LayoutRules { axes: [AxisRule { sizing: w, ..AxisRule::default() }, AxisRule { sizing: h, ..AxisRule::default() }], flow, columns: 2, padding: 10.0, gap: 5.0, ..LayoutRules::default() }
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
        let n = solved(tree(rules(Flow::Row, Sizing::Fixed, Sizing::Fixed), [400.0, 100.0], &[(fixed, [100.0, 40.0]), (fill, [50.0, 50.0]), (fixed, [60.0, 30.0])]));
        assert_eq!(n[0].size, [400.0, 100.0]);
        assert_eq!((n[1].offset, n[1].size), ([10.0, 10.0], [100.0, 40.0]));
        // 400 − 2 × 10 padding − 160 fixed − 2 × 5 gap = 210 wide; the whole 80 across.
        assert_eq!((n[2].offset, n[2].size), ([115.0, 10.0], [210.0, 80.0]));
        assert_eq!((n[3].offset, n[3].size), ([330.0, 10.0], [60.0, 30.0]));
    }

    #[test]
    fn a_container_that_fits_is_as_large_as_its_members() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let n = solved(tree(rules(Flow::Column, Sizing::Fit, Sizing::Fit), [999.0, 999.0], &[(fixed, [100.0, 40.0]), (fixed, [60.0, 30.0])]));
        assert_eq!(n[0].size, [120.0, 95.0]);
        assert_eq!((n[1].offset, n[2].offset), ([10.0, 10.0], [10.0, 55.0]));
    }

    #[test]
    fn a_grid_gives_each_column_its_widest_member_and_each_row_its_tallest() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let n = solved(tree(rules(Flow::Grid, Sizing::Fit, Sizing::Fit), [1.0, 1.0], &[(fixed, [100.0, 40.0]), (fixed, [60.0, 70.0]), (fixed, [30.0, 20.0])]));
        assert_eq!((n[1].offset, n[2].offset, n[3].offset), ([10.0, 10.0], [115.0, 10.0], [10.0, 85.0]));
        assert_eq!(n[0].size, [185.0, 115.0]);
    }

    #[test]
    fn a_free_container_keeps_members_where_they_are_past_its_padding() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let mut nodes = tree(rules(Flow::Free, Sizing::Fixed, Sizing::Fixed), [300.0, 200.0], &[(fixed, [50.0, 50.0]), (fixed, [50.0, 50.0])]);
        nodes[1].offset = [120.0, 80.0];
        nodes[2].offset = [-40.0, 3.0];
        let n = solved(nodes);
        assert_eq!((n[1].offset, n[2].offset), ([120.0, 80.0], [10.0, 10.0]));
        assert_eq!(n[0].size, [300.0, 200.0]);
    }

    #[test]
    fn a_nested_container_is_a_member_and_lays_out_its_own() {
        let fixed = rules(Flow::Free, Sizing::Fixed, Sizing::Fixed);
        let mut nodes = tree(rules(Flow::Row, Sizing::Fit, Sizing::Fit), [1.0, 1.0], &[(rules(Flow::Column, Sizing::Fit, Sizing::Fit), [1.0, 1.0]), (fixed, [40.0, 40.0])]);
        for own in [[30.0, 20.0], [50.0, 10.0]] {
            let at = nodes.len();
            nodes.push(Node::new(fixed, Some(1), own));
            nodes[1].children.push(at);
        }
        let n = solved(nodes);
        // The inner column: 50 wide + padding, 20 + 5 + 10 tall + padding.
        assert_eq!(n[1].size, [70.0, 55.0]);
        assert_eq!((n[3].offset, n[4].offset), ([10.0, 10.0], [10.0, 35.0]));
        assert_eq!((n[1].offset, n[2].offset), ([10.0, 10.0], [85.0, 10.0]));
        assert_eq!(n[0].size, [135.0, 75.0]);
    }
}
