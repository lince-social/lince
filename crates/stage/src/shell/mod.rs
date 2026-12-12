//! The Stage-owned world model: placements, workspaces, views (design: `02a` Part 2, `04c` C3).
//!
//! Three levels stay apart: content (identity and state, Content thread), presentation (a
//! placement with a size, here), and view (a camera on a workspace; any number, they own
//! nothing).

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

/// A relation arrow or force arrow between two placements (C3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeRec {
    pub a: Row,
    pub b: Row,
    pub style: StyleId,
    /// Premultiplied literal.
    pub colour: u32,
    /// `prim_flags::ARROW_A | ARROW_B`.
    pub flags: u32,
}

/// One Stage-encoded stream: an arena range of `ROOT_DIRECT` prims, re-encoded only when its
/// inputs change (C3 table: proxies, edges, marks).
#[derive(Clone, Copy, Debug, Default)]
pub struct Stream {
    pub range: ArenaRange,
    /// The inputs changed since the range was encoded.
    pub dirty: bool,
}

/// Simulation state of a workspace's dynamics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DynState {
    #[default]
    Off,
    Settled,
    Awake,
}

/// The canvas background of a workspace: a procedural grid, colours as literals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    /// Grid spacing in world units, doubled while a cell would be under 16 logical px on the
    /// screen (the old canvas's steps, `stage/compose.rs`).
    pub spacing: f64,
    /// Line thickness in logical px, the same at every zoom (the old `GridThickness`); never drawn
    /// thinner than one device px.
    pub thickness: f32,
    /// Opaque background colour, RGBA in [0, 1].
    pub bg: [f32; 4],
    /// Line colour, premultiplied RGBA.
    pub line: [f32; 4],
    /// How much of the grid shows, 0 (none) to 1 (the old `CanvasPattern` token ÷ 100): how much
    /// of each cell's edge is drawn around every crossing — 1 the full lines, less the crosses of
    /// the old Comfy Pink (0.25) and Moss (0.4), 0 no grid (`stage/compose.rs`, `grid.wgsl`).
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

/// What the Stage marks on a workspace (`05al` §2, §4; DS-49): a 1 px outline in the accent colour
/// ([`crate::shell::select::OUTLINE_COLOUR`]) around each selected row of the workspace, drawn
/// through the row's placement record so it follows the row with nothing re-encoded, and around
/// the live rectangle while one is drawn. The shell keeps it and sets `marks.dirty` when the
/// selection changes, a selected row is resized, or the rectangle moves; the damage of a change is
/// the shell's too (a row's box, the rectangle's border).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct MarksSrc {
    /// The selected rows of this workspace, in the order selected.
    pub outlines: Vec<Row>,
    /// The live rectangle, world units of this workspace (x0, y0, x1, y1).
    pub rect: Option<[f64; 4]>,
}

/// A workspace: a stacking order over some rows of the placement table, plus its streams.
#[derive(Debug, Default)]
pub struct Workspace {
    pub view3d: lince_scene::View3d,
    /// Bottom → top. `z_rank` is its inverse (invariant W2).
    pub z_list: Vec<Row>,
    /// Bitmap over rows: member of this workspace.
    pub members: Vec<u64>,
    /// Every edge drawn in the workspace: the concatenation of `edge_sets`.
    pub edges: Vec<EdgeRec>,
    /// Edge sets by owner: `None` for the Stage's own, `Some(item)` for a relation view's.
    pub edge_sets: Vec<(Option<u32>, Vec<EdgeRec>)>,
    /// Incidence of the edge list: (row, row at the other end), sorted by the first row. An
    /// `Edge` prim needs no CPU work when an end moves, but the arrow's old and new extent
    /// must still be damaged; this index finds the arrows of a row. Rebuilt with the edge set.
    pub incident: Vec<(Row, Row)>,
    /// Offsets in `incident` starting at its lowest row, plus a sentinel.
    /// Sparse workspaces keep only the sorted pairs.
    incident_offsets: Vec<usize>,
    pub proxies: Stream,
    pub edge_stream: Stream,
    pub marks: Stream,
    /// What the marks stream shows (`05al` §2, DS-49): render's `encode_streams` writes `marks`
    /// from it when `marks.dirty` is set, and its cull reads it.
    pub(crate) marks_src: MarksSrc,
    /// What items asked the Stage to draw around this workspace's items (render's DR-101: arrow
    /// labels, Inspection's marks), with its two streams. Render's, as the streams above.
    pub overlay: crate::scene::overlay::Overlay,
    pub dynamics: DynState,
    pub background: Background,
    /// Views currently looking at it.
    pub shown_by: Vec<u32>,
    /// The flat camera a view takes when it comes to this workspace while no canvas shows it: the
    /// one it was last seen with, or the saved one the Program gave (`05m` §1; DS-54).
    pub(crate) camera: Option<FlatCamera>,
    /// While the workspace shows in 3D: its World and the 3D camera a view takes when it comes to
    /// it — the one it was last seen with, or the saved one the Program gave (DS-63).
    pub(crate) spatial: Option<workspaces::SpatialEntry>,
}

impl Workspace {
    /// The edge list and its incidence, from the sets.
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
            // Bound the auxiliary index by the number of endpoints. One
            // arrow across a large gap must not allocate for the whole gap.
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

    /// Moving a row asks twice, for old and new damage. Dense graphs have
    /// a direct slice. Sparse graphs use the sorted incidence list.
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

/// Placements, workspaces and views.
#[derive(Debug, Default)]
pub struct Shell {
    pub placements: Placements,
    pub workspaces: Vec<Workspace>,
    pub views: Vec<View>,
    /// The groups of placements (`05al` §7, DS-50).
    pub(crate) groups: select::Groups,
    /// The user's order of workspaces, what each output's canvas was last reported to show, and
    /// the three-finger slide (DS-54, DS-55).
    pub(crate) switching: workspaces::Switching,
    /// Rows of elements removed or despawned, with their item, given back at the next input tick
    /// (DS-60).
    pub(crate) recycle: Vec<(Row, u32)>,
    /// Rows of Dynamics bodies whose cards went, with their item, given back once Dynamics says no
    /// snapshot names them any more (`DynEvent::Removed`, DS-67).
    pub(crate) awaiting_removal: Vec<(Row, u32)>,
    /// Live previews of workspaces in elements' rectangles, and the views kept for them (DS-76).
    pub(crate) previews: previews::Previews,
    /// Workspace holes: Areas that show the workspace behind theirs, and the views kept for them
    /// (render's DR-110).
    pub(crate) holes: holes::Holes,
    /// Moves to another workspace the user asked for, waiting for the Program (DS-78).
    pub(crate) moves: Vec<moves::WorkspaceMove>,
    /// Undos and redos the user asked for, waiting for the Program (DS-84).
    pub(crate) undo: Vec<undo::UndoRequest>,
    /// Each workspace's arrangement: Free or tiled (DS-85).
    pub(crate) tiling: tiling::Tiling,
    /// Who holds the clipboard and the primary selection, and what waits on them (DS-90).
    pub(crate) clipboard: clipboard::Clipboard,
    /// The scratch items: parked, or called (DS-88).
    pub(crate) scratch: scratch::Scratch,
    /// The order in which rows last had the keyboard, and the switcher's session (DS-89).
    pub(crate) recent: switcher::Recent,
    /// The sizes asked of programs, and the layouts that wait for them (DS-91).
    pub(crate) sizing: sizing::Sizing,
    /// The nodes the Stage turns at a constant rate (DS-94).
    pub(crate) spins: spin::Spins,
    /// The focus policy and what it waits for (DS-113).
    pub(crate) focus: focus::FocusRules,
    /// The placements sliding to their places (DS-122).
    pub(crate) slides: slides::RowSlides,
    /// The containers of authored placements: rules, membership, the members' places (DS-123).
    pub(crate) layouts: containers::Layouts,
    /// The elements drawn Areas made bodies of their workspace's world (DS-130).
    pub(crate) area_bodies: area_bodies::AreaBodies,
    /// The nodes the Stage eases to their places (DS-131).
    pub(crate) eases: ease::Eases,
    /// The element whose placement Content follows, and what it was told of it.
    pub(crate) subject: placing::Subject,
    /// The drawn Areas bound to the camera, and their offsets.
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

    /// Adds a placement on top of its workspace's stacking order.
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

    /// Moves a row to index `at` of its workspace's stacking order (0: the bottom), renumbering
    /// the span between; O(n) with a 4-byte element, on shell requests only.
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

    /// Insert a just-appended batch above the owner and its contiguous children.
    /// Keep the order within both spans and update their inverse ranks once.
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

    /// Raises a row to the top of its workspace: remove and insert in `z_list`, renumber the
    /// affected span, mirror in the proxy stream (02a §2.2 "Stacking"). O(n) with a 4-byte
    /// element; happens on selection, never per frame.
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

    /// Moves a row to the top of another workspace's stacking order (an element pinned to the
    /// screen or let go of it, a declared element placed anew). Returns whether it moved. O(n)
    /// in the two stacking orders, on requests and gestures only.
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

    /// Takes row `row` out of its workspace's stacking order, membership and marks, and gives it
    /// back to the table (DS-60). O(n) in the stacking order, once per recycled row.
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

    /// Replaces the whole edge list of a workspace with one Stage-owned set.
    pub fn set_edges(&mut self, workspace: u8, edges: Vec<EdgeRec>) {
        if let Some(ws) = self.workspaces.get_mut(workspace as usize) {
            ws.edge_sets.clear();
        }
        self.set_edge_set(workspace, None, edges);
    }

    /// Replaces the edge set of one owner (`ShellRequest::SetEdges`); the workspace draws the
    /// union of its sets. An empty set removes the owner's entry.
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

    /// Row `row` was removed (DS-36): the arrows that end at it leave every edge set of its
    /// workspace. Returns whether any did.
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

    /// A placement of `workspace` moved, resized or was reordered: its views must re-check
    /// visibility at their next frame.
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
