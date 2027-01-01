pub(crate) mod area_bodies;
pub mod arrange;
pub mod clipboard;
pub mod containers;
pub(crate) mod declare;
pub mod ease;
pub(crate) mod effects;
pub mod files;
pub(crate) mod focus;
pub(crate) mod frames;
pub mod holes;
pub(crate) mod monitors;
pub mod moves;
pub mod placements;
pub(crate) mod placing;
pub(crate) mod preview_drag;
pub(crate) mod previews;
pub(crate) mod program_asks;
pub(crate) mod recycle;
pub(crate) mod remove;
pub(crate) mod saved;
pub use saved::{BoxEdit, Gesture, LayoutEdit};
pub(crate) mod scratch;
pub(crate) mod screen;
pub(crate) mod select;
pub mod sizing;
pub mod slides;
pub mod spin;
pub(crate) mod switcher;
pub(crate) mod tabs;
pub(crate) mod tiling;
pub(crate) mod traverse;
pub mod undo;
pub mod view;
pub mod workspaces;

use crate::scene::alloc::ArenaRange;
use crate::scene::types::StyleId;
use placements::{Authority, Placements, Pose, Row};
use view::{FlatCamera, View};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeRec {
    pub a: Row,
    pub b: Row,
    pub style: StyleId,
    pub colour: u32,
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stream {
    pub range: ArenaRange,
    pub dirty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DynState {
    #[default]
    Off,
    Settled,
    Awake,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    pub spacing: f64,
    pub thickness: f32,
    pub bg: [f32; 4],
    pub line: [f32; 4],
    pub strength: f32,
}

impl Default for Background {
    fn default() -> Self {
        Background {
            spacing: 64.0,
            thickness: 1.0,
            bg: [0.075, 0.08, 0.095, 1.0],
            line: [0.14, 0.15, 0.18, 1.0],
            strength: 1.0,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct MarksSrc {
    pub outlines: Vec<Row>,
    pub rect: Option<[f64; 4]>,
}

#[derive(Debug, Default)]
pub struct Workspace {
    pub(crate) mode: crate::input::gesture::Mode,
    pub view3d: lince_scene::View3d,
    pub z_list: Vec<Row>,
    pub members: Vec<u64>,
    pub edges: Vec<EdgeRec>,
    pub edge_sets: Vec<(Option<u32>, Vec<EdgeRec>)>,
    pub incident: Vec<(Row, Row)>,
    incident_offsets: Vec<usize>,
    pub proxies: Stream,
    pub edge_stream: Stream,
    pub(crate) merged_endpoints: Vec<(Row, Row)>,
    pub marks: Stream,
    pub(crate) marks_src: MarksSrc,
    pub overlay: crate::scene::overlay::Overlay,
    pub dynamics: DynState,
    pub background: Background,
    pub shown_by: Vec<u32>,
    pub(crate) camera: Option<FlatCamera>,
    pub(crate) spatial: Option<workspaces::SpatialEntry>,
}

impl Workspace {
    pub(crate) fn published_edges(&mut self, prims: &[crate::scene::types::Prim]) {
        self.merged_endpoints.clear();
        if prims.len() != self.edges.len() {
            self.merged_endpoints
                .extend(prims.iter().map(|p| (p.node, p.clip)));
        }
    }

    pub(crate) fn edge_endpoints(&self, index: usize) -> Option<(Row, Row)> {
        if self.edge_stream.dirty {
            return None;
        }
        if self.merged_endpoints.is_empty() {
            self.edges.get(index).map(|e| (e.a, e.b))
        } else {
            self.merged_endpoints.get(index).copied()
        }
    }

    fn rebuild_edges(&mut self) {
        self.edges.clear();
        for (_, set) in &self.edge_sets {
            self.edges.extend_from_slice(set);
        }
        self.incident.clear();
        self.incident.reserve(self.edges.len() * 2);
        for e in &self.edges {
            self.incident.push((e.a, e.b));
            self.incident.push((e.b, e.a));
        }
        self.incident.sort_unstable();
        self.incident_offsets.clear();
        if let (Some(&(first, _)), Some(&(last, _))) = (self.incident.first(), self.incident.last())
        {
            let span = (last - first) as usize;
            if span < self.incident.len() {
                self.incident_offsets.resize(span + 2, 0);
                for &(r, _) in &self.incident {
                    self.incident_offsets[(r - first) as usize + 1] += 1;
                }
                let mut start = 0;
                for count in &mut self.incident_offsets {
                    start += *count;
                    *count = start;
                }
            }
        }
        self.edge_stream.dirty = true;
    }

    #[inline]
    pub fn incident_of(&self, row: Row) -> &[(Row, Row)] {
        if !self.incident_offsets.is_empty() {
            let i = row.wrapping_sub(self.incident[0].0) as usize;
            if i >= self.incident_offsets.len() - 1 {
                return &[];
            }
            return &self.incident[self.incident_offsets[i]..self.incident_offsets[i + 1]];
        }
        let start = self.incident.partition_point(|&(a, _)| a < row);
        let end = start + self.incident[start..].partition_point(|&(a, _)| a == row);
        &self.incident[start..end]
    }
}

#[derive(Debug, Default)]
pub struct Shell {
    pub placements: Placements,
    pub workspaces: Vec<Workspace>,
    pub views: Vec<View>,
    pub(crate) groups: select::Groups,
    pub(crate) switching: workspaces::Switching,
    pub(crate) recycle: Vec<(Row, u32)>,
    pub(crate) awaiting_removal: Vec<(Row, u32)>,
    pub(crate) previews: previews::Previews,
    pub(crate) holes: holes::Holes,
    pub(crate) moves: Vec<moves::WorkspaceMove>,
    pub(crate) undo: Vec<undo::UndoRequest>,
    pub(crate) tiling: tiling::Tiling,
    pub(crate) clipboard: clipboard::Clipboard,
    pub(crate) scratch: scratch::Scratch,
    pub(crate) recent: switcher::Recent,
    pub(crate) sizing: sizing::Sizing,
    pub(crate) spins: spin::Spins,
    pub(crate) focus: focus::FocusRules,
    pub(crate) slides: slides::RowSlides,
    pub(crate) layouts: containers::Layouts,
    pub(crate) area_bodies: area_bodies::AreaBodies,
    pub(crate) eases: ease::Eases,
    pub(crate) subject: placing::Subject,
    pub(crate) camera_bound: placing::CameraBound,
}

impl Shell {
    pub fn add_workspace(&mut self) -> u8 {
        self.workspaces.push(Workspace::default());
        (self.workspaces.len() - 1) as u8
    }

    pub fn add_view(&mut self, view: View) -> u32 {
        let id = self.views.len() as u32;
        if let Some(ws) = self.workspaces.get_mut(view.workspace as usize) {
            ws.shown_by.push(id);
        }
        self.switching.shown(view.workspace);
        self.views.push(view);
        id
    }

    pub fn add_placement(
        &mut self,
        workspace: u8,
        pose: Pose,
        half_ext: [f32; 3],
        colour: u32,
        authority: Authority,
    ) -> Option<Row> {
        let row = self
            .placements
            .push(workspace, pose, half_ext, colour, authority)?;
        let ws = self.workspaces.get_mut(workspace as usize)?;
        self.placements.z_rank[row as usize] = ws.z_list.len() as u32;
        ws.z_list.push(row);
        let w = (row >> 6) as usize;
        if ws.members.len() <= w {
            ws.members.resize(w + 1, 0);
        }
        ws.members[w] |= 1u64 << (row & 63);
        ws.proxies.dirty = true;
        self.mark_placements_changed(workspace);
        self.tiling.touch(workspace);
        Some(row)
    }

    pub fn place_in_stack(&mut self, row: Row, at: usize) {
        let wsi = self.placements.workspace[row as usize];
        let Some(ws) = self.workspaces.get_mut(wsi as usize) else {
            return;
        };
        let from = self.placements.z_rank[row as usize] as usize;
        if ws.z_list.get(from) != Some(&row) {
            return;
        }
        ws.z_list.remove(from);
        let at = at.min(ws.z_list.len());
        ws.z_list.insert(at, row);
        for (k, &r) in ws.z_list.iter().enumerate().skip(from.min(at)) {
            self.placements.z_rank[r as usize] = k as u32;
        }
        ws.proxies.dirty = true;
        self.mark_placements_changed(wsi);
    }

    pub(crate) fn stack_appended_children(
        &mut self,
        owner: Row,
        count: usize,
        is_child: impl Fn(placements::ContentRef) -> bool,
    ) {
        let wsi = self.placements.workspace[owner as usize];
        let ws = &mut self.workspaces[wsi as usize];
        let owner_rank = self.placements.z_rank[owner as usize] as usize;
        let first = ws.z_list.len().saturating_sub(count);
        if count == 0 || owner_rank >= first || ws.z_list[owner_rank] != owner {
            return;
        }
        let mut at = owner_rank + 1;
        while at < first && is_child(self.placements.content[ws.z_list[at] as usize]) {
            at += 1;
        }
        if at == first {
            return;
        }
        ws.z_list[at..].rotate_right(count);
        for (k, &row) in ws.z_list.iter().enumerate().skip(at) {
            self.placements.z_rank[row as usize] = k as u32;
        }
        ws.proxies.dirty = true;
        self.mark_placements_changed(wsi);
    }

    pub fn raise(&mut self, row: Row) {
        let wsi = self.placements.workspace[row as usize];
        let Some(ws) = self.workspaces.get_mut(wsi as usize) else {
            return;
        };
        let from = self.placements.z_rank[row as usize] as usize;
        if from + 1 == ws.z_list.len() || ws.z_list.get(from) != Some(&row) {
            return;
        }
        ws.z_list.remove(from);
        ws.z_list.push(row);
        for (k, &r) in ws.z_list.iter().enumerate().skip(from) {
            self.placements.z_rank[r as usize] = k as u32;
        }
        ws.proxies.dirty = true;
        self.mark_placements_changed(wsi);
    }

    pub fn move_to_workspace(&mut self, row: Row, to: u8) -> bool {
        let Some(&from) = self.placements.workspace.get(row as usize) else {
            return false;
        };
        if from == to || to as usize >= self.workspaces.len() {
            return false;
        }
        let rank = self.placements.z_rank[row as usize] as usize;
        if let Some(ws) = self.workspaces.get_mut(from as usize) {
            if ws.z_list.get(rank) == Some(&row) {
                ws.z_list.remove(rank);
                for (k, &r) in ws.z_list.iter().enumerate().skip(rank) {
                    self.placements.z_rank[r as usize] = k as u32;
                }
            }
            if let Some(w) = ws.members.get_mut((row >> 6) as usize) {
                *w &= !(1u64 << (row & 63));
            }
            ws.proxies.dirty = true;
        }
        self.mark_placements_changed(from);
        let ws = &mut self.workspaces[to as usize];
        self.placements.z_rank[row as usize] = ws.z_list.len() as u32;
        ws.z_list.push(row);
        let w = (row >> 6) as usize;
        if ws.members.len() <= w {
            ws.members.resize(w + 1, 0);
        }
        ws.members[w] |= 1u64 << (row & 63);
        ws.proxies.dirty = true;
        self.placements.workspace[row as usize] = to;
        self.mark_placements_changed(to);
        self.tiling.touch(from);
        self.tiling.touch(to);
        true
    }

    pub(crate) fn free_row(&mut self, row: Row) {
        let Some(&wsi) = self.placements.workspace.get(row as usize) else {
            return;
        };
        if let Some(ws) = self.workspaces.get_mut(wsi as usize) {
            let rank = self.placements.z_rank[row as usize] as usize;
            let at = if ws.z_list.get(rank) == Some(&row) {
                Some(rank)
            } else {
                ws.z_list.iter().position(|&r| r == row)
            };
            if let Some(at) = at {
                ws.z_list.remove(at);
                for (k, &r) in ws.z_list.iter().enumerate().skip(at) {
                    self.placements.z_rank[r as usize] = k as u32;
                }
            }
            if let Some(w) = ws.members.get_mut((row >> 6) as usize) {
                *w &= !(1u64 << (row & 63));
            }
            if ws.marks_src.outlines.contains(&row) {
                ws.marks_src.outlines.retain(|&r| r != row);
                ws.marks.dirty = true;
            }
            ws.proxies.dirty = true;
            for &v in &ws.shown_by {
                self.views[v as usize].list_dirty = true;
            }
        }
        self.mark_placements_changed(wsi);
        self.tiling.touch(wsi);
        self.placements.give_back(row);
    }

    pub fn set_edges(&mut self, workspace: u8, edges: Vec<EdgeRec>) {
        if let Some(ws) = self.workspaces.get_mut(workspace as usize) {
            ws.edge_sets.clear();
        }
        self.set_edge_set(workspace, None, edges);
    }

    pub fn set_edge_set(&mut self, workspace: u8, owner: Option<u32>, edges: Vec<EdgeRec>) {
        let Some(ws) = self.workspaces.get_mut(workspace as usize) else {
            return;
        };
        match ws.edge_sets.iter().position(|(o, _)| *o == owner) {
            Some(i) if edges.is_empty() => {
                ws.edge_sets.remove(i);
            }
            Some(i) => ws.edge_sets[i].1 = edges,
            None if edges.is_empty() => {}
            None => ws.edge_sets.push((owner, edges)),
        }
        ws.rebuild_edges();
    }

    pub fn forget_edges_of(&mut self, row: Row) -> bool {
        let Some(&w) = self.placements.workspace.get(row as usize) else {
            return false;
        };
        let Some(ws) = self.workspaces.get_mut(w as usize) else {
            return false;
        };
        if ws.incident_of(row).is_empty() {
            return false;
        }
        for (_, set) in ws.edge_sets.iter_mut() {
            set.retain(|e| e.a != row && e.b != row);
        }
        ws.edge_sets.retain(|(_, set)| !set.is_empty());
        ws.rebuild_edges();
        true
    }

    #[inline]
    pub fn mark_placements_changed(&mut self, workspace: u8) {
        if let Some(ws) = self.workspaces.get(workspace as usize) {
            for &v in &ws.shown_by {
                self.views[v as usize].placements_changed = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::IRect;

    fn shell_with(n: usize) -> (Shell, Vec<Row>) {
        let mut s = Shell::default();
        let ws = s.add_workspace();
        s.add_view(View::new(ws, 0, IRect::from_size(100, 100), 1.0));
        let rows = (0..n)
            .map(|k| {
                s.add_placement(
                    ws,
                    Pose::flat(k as f64, 0.0),
                    [1.0, 1.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap()
            })
            .collect();
        (s, rows)
    }

    #[test]
    fn z_rank_is_the_inverse_of_z_list() {
        let (mut s, rows) = shell_with(6);
        s.raise(rows[2]);
        s.raise(rows[0]);
        let ws = &s.workspaces[0];
        assert_eq!(
            ws.z_list,
            vec![rows[1], rows[3], rows[4], rows[5], rows[2], rows[0]]
        );
        for (k, &r) in ws.z_list.iter().enumerate() {
            assert_eq!(s.placements.z_rank[r as usize], k as u32);
        }
    }

    #[test]
    fn appended_children_stop_at_the_first_unrelated_placement() {
        use placements::ContentRef;

        let (mut s, rows) = shell_with(7);
        let [below, owner, first, editor, raised, second, third]: [Row; 7] =
            rows.try_into().unwrap();
        for r in [first, raised, second, third] {
            s.placements.content[r as usize] = ContentRef::Native(r);
        }
        s.workspaces[0].proxies.dirty = false;
        s.views[0].placements_changed = false;
        s.stack_appended_children(owner, 2, |c| matches!(c, ContentRef::Native(_)));
        let expected = [below, owner, first, second, third, editor, raised];
        assert_eq!(s.workspaces[0].z_list, expected);
        for (k, row) in expected.into_iter().enumerate() {
            assert_eq!(s.placements.z_rank[row as usize], k as u32);
        }
        assert!(s.workspaces[0].proxies.dirty && s.views[0].placements_changed);
    }

    #[test]
    fn structural_changes_dirty_the_right_things() {
        let (mut s, rows) = shell_with(3);
        s.workspaces[0].proxies.dirty = false;
        s.views[0].placements_changed = false;
        s.raise(rows[0]);
        assert!(
            s.workspaces[0].proxies.dirty,
            "z order changed: the proxy stream is re-encoded"
        );
        assert!(s.views[0].placements_changed);
        s.workspaces[0].proxies.dirty = false;
        s.views[0].placements_changed = false;
        s.raise(rows[0]);
        assert!(!s.workspaces[0].proxies.dirty && !s.views[0].placements_changed);
        s.set_edges(
            0,
            vec![EdgeRec {
                a: rows[0],
                b: rows[1],
                style: StyleId(1),
                colour: 0,
                flags: 0,
            }],
        );
        assert!(s.workspaces[0].edge_stream.dirty && !s.workspaces[0].proxies.dirty);
    }

    #[test]
    fn incidence_lists_both_ends_of_every_edge() {
        let (mut s, rows) = shell_with(5);
        let e = |a: usize, b: usize| EdgeRec {
            a: rows[a],
            b: rows[b],
            style: StyleId(1),
            colour: 0,
            flags: 0,
        };
        s.set_edges(0, vec![e(0, 1), e(0, 2), e(3, 0), e(1, 2)]);
        let ws = &s.workspaces[0];
        let others = |r: usize| {
            ws.incident_of(rows[r])
                .iter()
                .map(|&(_, o)| o)
                .collect::<Vec<_>>()
        };
        assert_eq!(others(0), vec![rows[1], rows[2], rows[3]]);
        assert_eq!(others(1), vec![rows[0], rows[2]]);
        assert_eq!(others(3), vec![rows[0]]);
        assert!(others(4).is_empty());
    }

    #[test]
    fn dense_incidence_matches_sorted_pairs_across_replacements_and_removals() {
        let (mut s, r) = shell_with(64);
        let edge = |a: usize, b: usize| EdgeRec {
            a: r[a],
            b: r[b],
            style: StyleId(1),
            colour: 0,
            flags: 0,
        };
        let check = |ws: &Workspace, dense: bool| {
            assert_eq!(!ws.incident_offsets.is_empty(), dense);
            for &row in &r {
                let expected: Vec<_> = ws
                    .incident
                    .iter()
                    .copied()
                    .filter(|&(a, _)| a == row)
                    .collect();
                assert_eq!(ws.incident_of(row), expected.as_slice());
            }
        };
        s.set_edges(0, vec![edge(5, 7), edge(7, 5), edge(8, 8)]);
        check(&s.workspaces[0], true);
        s.set_edge_set(0, Some(9), vec![edge(6, 63)]);
        check(&s.workspaces[0], false);
        assert!(s.forget_edges_of(r[63]));
        check(&s.workspaces[0], true);
        s.set_edges(0, vec![]);
        check(&s.workspaces[0], false);
    }
}
