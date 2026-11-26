//! Scroll containers that share one offset (C-113): two elements drawn as one list — Overview's
//! cards under its live previews and its buttons over them (stage DS-77) — must scroll as one,
//! in the same frame. The Stage scrolls each container on its own, so a group's offset is
//! Content's: the wheel over any member comes to Content (its region asks for the wheel instead
//! of scrolling by itself), and Content sends every member the same exact offset in one
//! transaction, which the Stage applies whole. Scrolling a member into view moves the group.
//!
//! Members are plain scroll nodes (`NodeKind::Scroll`) of any items. A group keeps its offset
//! while its members are rebuilt: a member that joins takes it. What the Stage reports back is
//! adopted only when it differs by more than its rounding to device pixels (a container whose
//! content shrank, clamped there), so a touchpad's fractions keep adding up.

use crate::rows::{NodeIdx, NodeKind};
use crate::world::World;
use rustc_hash::{FxHashMap, FxHashSet};

/// One group: its offset and its members.
#[derive(Clone, Debug, Default, PartialEq)]
struct Group {
    offset: [f32; 2],
    members: Vec<NodeIdx>,
}

/// The groups, by the key their tool chose.
#[derive(Debug, Default)]
pub struct ScrollGroups {
    groups: FxHashMap<u64, Group>,
    of: FxHashMap<NodeIdx, u64>,
    /// Members that follow the group's offset and take no wheel themselves
    /// ([`World::follow_scroll`]).
    followers: FxHashSet<NodeIdx>,
    /// Members whose offset is to be sent with their next update.
    pub(crate) sync: FxHashSet<NodeIdx>,
}

impl ScrollGroups {
    /// Whether no scroll node shares its offset.
    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }

    /// The member whose content node is inner slot `slot` (what the Stage names in a scroll
    /// report).
    pub(crate) fn member_with_slot(&self, rows: &crate::rows::Rows, slot: u32) -> Option<NodeIdx> {
        self.of.keys().copied().find(|&n| rows.inner[n as usize] == slot)
    }

    /// The group scroll node `n` belongs to.
    pub fn group_of(&self, n: NodeIdx) -> Option<u64> {
        self.of.get(&n).copied()
    }

    /// Whether member `n` only follows its group (it takes no wheel).
    pub fn follows(&self, n: NodeIdx) -> bool {
        self.followers.contains(&n)
    }

    /// The group's offset.
    pub fn offset(&self, group: u64) -> Option<[f32; 2]> {
        self.groups.get(&group).map(|g| g.offset)
    }

    /// A member's row went.
    pub(crate) fn released(&mut self, n: NodeIdx) {
        if let Some(g) = self.of.remove(&n)
            && let Some(grp) = self.groups.get_mut(&g)
        {
            grp.members.retain(|&m| m != n);
        }
        self.followers.remove(&n);
        self.sync.remove(&n);
    }
}

impl World {
    /// Scroll node `n` scrolls with every other member of `group` (a key its tool chooses): one
    /// offset, Content's, sent to all of them in the same transaction, so lists drawn by two
    /// elements stay aligned while they scroll (C-113). The wheel over a member comes to Content
    /// (its viewport is a `WHEEL` region, so it is opaque to presses between the member's own
    /// controls); a member that joins takes the group's offset. Only plain scroll nodes join.
    pub fn share_scroll(&mut self, group: u64, n: NodeIdx) {
        self.join_scroll(group, n, false);
    }

    /// Scroll node `n` shows group `group`'s offset and takes no wheel of its own: no region at
    /// all, so what lies below it gets the pointer (a list drawn under another member, as
    /// Overview's backdrop lies under Overview's buttons; C-113).
    pub fn follow_scroll(&mut self, group: u64, n: NodeIdx) {
        self.join_scroll(group, n, true);
    }

    fn join_scroll(&mut self, group: u64, n: NodeIdx, follows: bool) {
        if !self.rows.is_live(n) || self.rows.kind[n as usize] != NodeKind::Scroll {
            return;
        }
        if follows {
            self.scroll_groups.followers.insert(n);
        } else {
            self.scroll_groups.followers.remove(&n);
        }
        if let Some(old) = self.scroll_groups.of.insert(n, group)
            && old != group
            && let Some(g) = self.scroll_groups.groups.get_mut(&old)
        {
            g.members.retain(|&m| m != n);
        }
        let g = self.scroll_groups.groups.entry(group).or_default();
        if !g.members.contains(&n) {
            g.members.push(n);
        }
        self.scroll_groups.sync.insert(n);
        self.moved_owners.insert(n);
        self.hit_dirty.insert(self.rows.item[n as usize]);
    }

    /// Group `group`'s offset (`None`: no such group).
    pub fn scroll_group_offset(&self, group: u64) -> Option<[f32; 2]> {
        self.scroll_groups.offset(group)
    }

    /// The largest offset of group `group` along each axis: the smallest of its live members'
    /// (content less viewport), so no member is asked past its end.
    fn scroll_group_max(&mut self, group: u64) -> [f32; 2] {
        let members = self.scroll_groups.groups.get(&group).map(|g| g.members.clone()).unwrap_or_default();
        let mut max = [f32::INFINITY; 2];
        for m in members {
            if !self.rows.is_live(m) {
                continue;
            }
            let content = crate::list::content_size(self, m);
            let b = self.rows.lbox[m as usize];
            max[0] = max[0].min((content[0] - b.w).max(0.0));
            max[1] = max[1].min((content[1] - b.h).max(0.0));
        }
        max.map(|v| if v.is_finite() { v } else { 0.0 })
    }

    /// Moves group `group` to `offset`, clamped to its range: every member is sent the new
    /// offset with its next update. Returns whether it moved.
    pub fn scroll_group_to(&mut self, group: u64, offset: [f32; 2]) -> bool {
        let max = self.scroll_group_max(group);
        let to = [offset[0].clamp(0.0, max[0]), offset[1].clamp(0.0, max[1])];
        let Some(g) = self.scroll_groups.groups.get_mut(&group) else {
            return false;
        };
        if g.offset == to {
            return false;
        }
        g.offset = to;
        for &m in &g.members {
            self.scroll_groups.sync.insert(m);
            self.moved_owners.insert(m);
        }
        true
    }

    /// The wheel over a member of group `group`: `delta` logical px (the Stage's 24 px a line,
    /// a touchpad's own), added to the offset.
    pub(crate) fn scroll_group_by(&mut self, group: u64, delta: [f32; 2]) -> bool {
        let Some(o) = self.scroll_groups.offset(group) else {
            return false;
        };
        self.scroll_group_to(group, [o[0] + delta[0], o[1] + delta[1]])
    }

    /// The Stage reports member `n` at `offset`: adopted when it differs by more than its
    /// rounding to device pixels (the member was clamped: its content shrank).
    pub(crate) fn scroll_group_heard(&mut self, n: NodeIdx, offset: [f32; 2]) {
        let Some(group) = self.scroll_groups.group_of(n) else {
            return;
        };
        let Some(o) = self.scroll_groups.offset(group) else {
            return;
        };
        if (o[0] - offset[0]).abs() > 1.0 || (o[1] - offset[1]).abs() > 1.0 {
            self.scroll_group_to(group, offset);
        }
    }

    /// The exact offset a member owes the Stage, as a `ScrollTo` of its whole viewport at the
    /// group's offset (the Stage's smallest move to a rectangle as large as the viewport lands
    /// on it exactly).
    pub(crate) fn scroll_group_take(&mut self, n: NodeIdx) -> Option<[f32; 4]> {
        if !self.scroll_groups.sync.remove(&n) {
            return None;
        }
        let o = self.scroll_groups.group_of(n).and_then(|g| self.scroll_groups.offset(g))?;
        let b = self.rows.lbox[n as usize];
        Some([o[0], o[1], b.w, b.h])
    }

    /// Scrolls group `group` the least that shows content rectangle `r` (in member `n`'s
    /// content space), as the Stage moves a container for `ScrollTo`.
    pub(crate) fn scroll_group_reveal(&mut self, group: u64, n: NodeIdx, r: [f32; 4]) {
        let Some(mut o) = self.scroll_groups.offset(group) else {
            return;
        };
        let b = self.rows.lbox[n as usize];
        let view = [b.w, b.h];
        for k in 0..2 {
            let (lo, len) = (r[k], r[k + 2]);
            if lo < o[k] {
                o[k] = lo;
            } else if lo + len > o[k] + view[k] {
                o[k] = lo + len - view[k];
            }
        }
        self.scroll_group_to(group, o);
    }
}
