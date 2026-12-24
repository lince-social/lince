use crate::rows::{NodeIdx, NodeKind};
use crate::world::World;
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Clone, Debug, Default, PartialEq)]
struct Group {
    offset: [f32; 2],
    members: Vec<NodeIdx>,
}

#[derive(Debug, Default)]
pub struct ScrollGroups {
    groups: FxHashMap<u64, Group>,
    of: FxHashMap<NodeIdx, u64>,
    followers: FxHashSet<NodeIdx>,
    pub(crate) sync: FxHashSet<NodeIdx>,
    edges: FxHashMap<u64, Edge>,
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    member: NodeIdx,
    speed: f32,
    last: u64,
    timer: crate::world::TimerId,
}

const EDGE_STEP_NS: u64 = 16_666_667;
const EDGE_MAX_DT: f32 = 0.1;

pub fn edge_depth(y: f32, height: f32) -> f32 {
    let band = (height * 0.1).min(32.0);
    if band <= 0.0 || height <= 0.0 {
        return 0.0;
    }
    if y < band {
        -((band - y.max(0.0)) / band).min(1.0)
    } else if y > height - band {
        ((y.min(height) - (height - band)) / band).min(1.0)
    } else {
        0.0
    }
}

impl ScrollGroups {
    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }

    pub(crate) fn member_with_slot(&self, rows: &crate::rows::Rows, slot: u32) -> Option<NodeIdx> {
        self.of
            .keys()
            .copied()
            .find(|&n| rows.inner[n as usize] == slot)
    }

    pub fn group_of(&self, n: NodeIdx) -> Option<u64> {
        self.of.get(&n).copied()
    }

    pub fn follows(&self, n: NodeIdx) -> bool {
        self.followers.contains(&n)
    }

    pub fn offset(&self, group: u64) -> Option<[f32; 2]> {
        self.groups.get(&group).map(|g| g.offset)
    }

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
    pub fn share_scroll(&mut self, group: u64, n: NodeIdx) {
        self.join_scroll(group, n, false);
    }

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

    pub fn scroll_group_offset(&self, group: u64) -> Option<[f32; 2]> {
        self.scroll_groups.offset(group)
    }

    fn scroll_group_max(&mut self, group: u64) -> [f32; 2] {
        let members = self
            .scroll_groups
            .groups
            .get(&group)
            .map(|g| g.members.clone())
            .unwrap_or_default();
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

    pub fn edge_scroll(&mut self, group: u64, n: NodeIdx, depth: f32, speed: f32) {
        let px = depth.clamp(-1.0, 1.0) * speed.max(0.0) * self.rows.lbox[n as usize].h;
        if px == 0.0 || self.scroll_groups.offset(group).is_none() {
            if let Some(e) = self.scroll_groups.edges.remove(&group) {
                self.cancel_timer(e.timer);
            }
            return;
        }
        match self.scroll_groups.edges.get_mut(&group) {
            Some(e) => {
                e.speed = px;
                e.member = n;
            }
            None => {
                let timer = self.after(EDGE_STEP_NS, move |w| w.edge_step(group));
                self.scroll_groups.edges.insert(
                    group,
                    Edge {
                        member: n,
                        speed: px,
                        last: lince_wire::now_ns(),
                        timer,
                    },
                );
            }
        }
    }

    pub fn edge_scrolling(&self, group: u64) -> bool {
        self.scroll_groups.edges.contains_key(&group)
    }

    fn edge_step(&mut self, group: u64) {
        let Some(e) = self.scroll_groups.edges.get(&group).copied() else {
            return;
        };
        let now = lince_wire::now_ns();
        let dt = ((now.saturating_sub(e.last)) as f32 / 1e9).min(EDGE_MAX_DT);
        let moved = self.rows.is_live(e.member) && self.scroll_group_by(group, [0.0, e.speed * dt]);
        if !moved {
            self.scroll_groups.edges.remove(&group);
            return;
        }
        let timer = self.after(EDGE_STEP_NS, move |w| w.edge_step(group));
        if let Some(e) = self.scroll_groups.edges.get_mut(&group) {
            e.last = now;
            e.timer = timer;
        }
    }

    pub(crate) fn scroll_group_by(&mut self, group: u64, delta: [f32; 2]) -> bool {
        let Some(o) = self.scroll_groups.offset(group) else {
            return false;
        };
        self.scroll_group_to(group, [o[0] + delta[0], o[1] + delta[1]])
    }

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

    pub(crate) fn scroll_group_take(&mut self, n: NodeIdx) -> Option<[f32; 4]> {
        if !self.scroll_groups.sync.remove(&n) {
            return None;
        }
        let o = self
            .scroll_groups
            .group_of(n)
            .and_then(|g| self.scroll_groups.offset(g))?;
        let b = self.rows.lbox[n as usize];
        Some([o[0], o[1], b.w, b.h])
    }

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
