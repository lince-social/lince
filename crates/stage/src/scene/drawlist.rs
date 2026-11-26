//! The cached draw list of a view (design: `04c` C4).
//!
//! A frame is a cached list of draw ranges over immutable prims, replayed under a damage
//! scissor. The list depends only on which chunks are visible, never on where they are (K4):
//! it is rebuilt only when the view's `list_dirty` flag is set, patched in O(1) when a chunk of
//! a visible item is replaced, and otherwise valid without any per-frame check.

use super::chunk::{ItemContent, Span};
use super::damage::Region;
use super::types::DrawCmd;
use crate::geom::{DRect, Rect};
use crate::shell::placements::{ContentRef, Placements};
use crate::shell::view::{Lod, View, VisRow};
use crate::shell::{Stream, Workspace};

/// Owner marker of a command that spans many roots (edge, proxy and mark streams): it cannot
/// be bounded by one placement and is never filtered out.
pub const OWNER_MANY: u32 = u32::MAX;

/// A run of the list drawn the same way. Only `Prims` exists in this package; meshes,
/// backdrops, groups, portals and world blits end a segment in later ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Prims { first: u32, count: u32 },
}

/// CPU side of a view's draw list.
#[derive(Debug, Default)]
pub struct DrawList {
    /// 16 bytes each: exactly what the multi-draw reads.
    pub cmds: Vec<DrawCmd>,
    /// Item-local bounds per command, for damage filtering.
    pub bounds: Vec<Rect>,
    /// Root slot per command, to map `bounds` to device space; `OWNER_MANY` for streams.
    pub owner: Vec<u32>,
    pub segments: Vec<Segment>,
    /// Prims the full list draws.
    pub prims: u64,
    /// How many times this list was rebuilt (for the counters).
    pub rebuilds: u64,
    /// Proxy runs cover only consecutive stacking ranks, in the order the rows are listed: a
    /// spatial view's rows come far to near and each must be drawn once, in that order (DR-22).
    /// Off, a run spans the ranks between its rows (cheap: they lie outside the fat bounds).
    pub contiguous_runs: bool,
}

/// A command the GPU can run in bounded time: four vertices per instance from 0 (or the edge
/// strip's ten from its first, DR-28), its instances inside their arena block. Anything else is a
/// bug upstream; it draws nothing rather than asking the GPU for billions of instances (DR-22).
#[inline]
fn sane(cmd: DrawCmd) -> DrawCmd {
    use crate::scene::types::{CLASS_FIRST_RECTS, EDGE_STRIP_FIRST, EDGE_STRIP_VERTICES};
    let first = cmd.first_instance & (lince_wire::gpu::BLOCK_PRIMS - 1);
    let shape = (cmd.vertex_count <= 4 && (cmd.first_vertex == 0 || cmd.first_vertex == CLASS_FIRST_RECTS)) || (cmd.vertex_count == EDGE_STRIP_VERTICES && cmd.first_vertex == EDGE_STRIP_FIRST);
    let ok = shape && first as u64 + cmd.instance_count as u64 <= lince_wire::gpu::BLOCK_PRIMS as u64;
    debug_assert!(ok, "a draw command past its block: {cmd:?}");
    if ok { cmd } else { DrawCmd { instance_count: 0, ..cmd } }
}

impl DrawList {
    fn clear(&mut self) {
        self.cmds.clear();
        self.bounds.clear();
        self.owner.clear();
        self.segments.clear();
        self.prims = 0;
    }

    #[inline]
    fn push(&mut self, cmd: DrawCmd, bounds: Rect, owner: u32) {
        let cmd = sane(cmd);
        self.prims += cmd.instance_count as u64;
        self.cmds.push(cmd);
        self.bounds.push(bounds);
        self.owner.push(owner);
    }

    fn push_stream(&mut self, s: &Stream) {
        if !s.range.is_empty() {
            self.push(DrawCmd::quads(s.range.block, s.range.first, s.range.count), Rect::EMPTY, OWNER_MANY);
        }
    }

    /// The edge stream: each arrow as its shaft and its head (DR-28).
    fn push_edges(&mut self, s: &Stream) {
        if !s.range.is_empty() {
            self.push(DrawCmd::edges(s.range.block, s.range.first, s.range.count), Rect::EMPTY, OWNER_MANY);
        }
    }

    /// Construction (C4): O(visible elements + their chunks). Bottom → top:
    /// the edge stream (relation arrows lie under the items), then the visible rows in
    /// stacking order — consecutive proxies extend one command over the proxy stream, a Summary
    /// item is one command for its summary chunk, a Live item one command per chunk — then the
    /// mark stream. Records the span of every item that got commands of its own. A program
    /// window is one command for its Stage-encoded Surface prims (`window` gives its range and
    /// bounds), at any level but hidden.
    pub fn build(&mut self, view_id: u32, visible: &[VisRow], pl: &Placements, ws: &Workspace, items: &mut [ItemContent], window: &dyn Fn(u32) -> Option<(crate::scene::alloc::ArenaRange, Rect)>) {
        self.clear();
        self.rebuilds += 1;
        self.push_edges(&ws.edge_stream);

        // Open run of proxies: stream indices [first, last], which are stacking ranks. A run only
        // grows upwards: a spatial view lists its rows far to near, not in stacking order, and a
        // row ranked below the run's last starts a new run (DR-22; a run that wrapped below its
        // first rank asked the GPU for four billion instances and hung it).
        let mut run: Option<(u32, u32)> = None;
        let proxies = ws.proxies.range;
        let close = |list: &mut DrawList, run: &mut Option<(u32, u32)>| {
            // Checked arithmetic: measurements run optimised, where a wrap goes unnoticed.
            if let Some((first, last)) = run.take()
                && !proxies.is_empty()
                && last < proxies.count
                && let Some(count) = last.checked_sub(first).and_then(|d| d.checked_add(1))
                && let Some(at) = proxies.first.checked_add(first)
            {
                list.push(DrawCmd::rects(proxies.block, at, count), Rect::EMPTY, OWNER_MANY);
            }
        };

        for v in visible {
            if v.occluded {
                continue;
            }
            let row = v.row as usize;
            let item = match pl.content[row] {
                ContentRef::Native(i) => items.get_mut(i as usize),
                ContentRef::Window(w) => {
                    if v.lod != Lod::Hidden
                        && let Some((range, bounds)) = window(w)
                        && !range.is_empty()
                    {
                        close(self, &mut run);
                        self.push(DrawCmd::quads(range.block, range.first, range.count), bounds, v.row);
                    }
                    continue;
                }
                ContentRef::None => None,
            };
            let drawn = item.as_ref().map_or(if v.lod == Lod::Hidden { Lod::Hidden } else { Lod::Proxy }, |it| it.drawn_level(v.lod));
            match (drawn, item) {
                (Lod::Summary, Some(item)) => {
                    close(self, &mut run);
                    if let Some(chunk) = &item.summary_chunk {
                        let first = self.cmds.len() as u32;
                        self.push(DrawCmd::quads(chunk.range.block, chunk.range.first, chunk.range.count), chunk.bounds, v.row);
                        item.set_span(Span { view: view_id, first, count: 1, level: Lod::Summary });
                    }
                }
                (Lod::Live, Some(item)) => {
                    close(self, &mut run);
                    let first = self.cmds.len() as u32;
                    for chunk in &item.chunks {
                        self.push(DrawCmd::quads(chunk.range.block, chunk.range.first, chunk.range.count), chunk.bounds, v.row);
                    }
                    item.set_span(Span { view: view_id, first, count: item.chunks.len() as u32, level: Lod::Live });
                }
                (Lod::Hidden, _) => {}
                (_, item) => {
                    // Proxy: contiguous in the proxy stream, which is in stacking order. Rows
                    // between two proxies that are not in view lie outside the fat bounds, so
                    // extending the run over them draws nothing on screen.
                    let z = pl.z_rank[row];
                    let contiguous = self.contiguous_runs;
                    run = Some(match run {
                        Some((first, last)) if z > last && (!contiguous || z == last + 1) => (first, z),
                        Some(_) => {
                            close(self, &mut run);
                            (z, z)
                        }
                        None => (z, z),
                    });
                    if let Some(item) = item {
                        item.clear_span(view_id);
                    }
                }
            }
        }
        close(self, &mut run);
        self.push_stream(&ws.marks);
        if !self.cmds.is_empty() {
            self.segments.push(Segment::Prims { first: 0, count: self.cmds.len() as u32 });
        }
    }

    /// Patching (C4): a transaction replaced chunk `index` of an item whose chunk count is
    /// unchanged. Overwrites that one command through the item's span. Returns `false` when the
    /// span does not cover it (the caller then sets `list_dirty`).
    pub fn patch(&mut self, span: Span, index: u32, cmd: DrawCmd, bounds: Rect) -> bool {
        if index >= span.count {
            return false;
        }
        let i = (span.first + index) as usize;
        if i >= self.cmds.len() {
            return false;
        }
        let cmd = sane(cmd);
        self.prims = self.prims.saturating_sub(self.cmds[i].instance_count as u64) + cmd.instance_count as u64;
        self.cmds[i] = cmd;
        self.bounds[i] = bounds;
        true
    }

    /// The damage-filtered subset (C4 step 9): commands whose device bounds meet the damage,
    /// in list order. Stream commands are always kept; the scissor bounds their fill.
    /// O(commands). Returns the number of commands written to `out`.
    pub fn filter_into(&self, damage: &Region, view: &View, pl: &Placements, out: &mut [DrawCmd]) -> usize {
        self.filter_each(damage, view, pl, out, |_, _| {})
    }

    /// As [`DrawList::filter_into`], telling `kept(k, owner)` the owner of each command kept, `k`
    /// its place in `out` (DR-40: where a window lies in the subset).
    pub fn filter_each(&self, damage: &Region, view: &View, pl: &Placements, out: &mut [DrawCmd], mut kept: impl FnMut(usize, u32)) -> usize {
        let mut n = 0;
        for (i, cmd) in self.cmds.iter().enumerate() {
            let owner = self.owner[i];
            let keep = owner == OWNER_MANY || {
                let world = owner_world_rect(pl, owner, &self.bounds[i]);
                damage.intersects(&view.device_rect(&world, 2))
            };
            if keep {
                if n >= out.len() {
                    break;
                }
                out[n] = *cmd;
                kept(n, owner);
                n += 1;
            }
        }
        n
    }
}

/// World rectangle that bounds a chunk of the placement `row`: the placement's box, grown by
/// however far the chunk's item-local bounds reach beyond it (shadow extents). Conservative
/// for rotated placements.
pub fn owner_world_rect(pl: &Placements, row: u32, bounds: &Rect) -> DRect {
    let i = row as usize;
    let h = pl.half_ext[i];
    let (w, hgt) = (2.0 * h[0], 2.0 * h[1]);
    let over = if bounds.is_empty() { 0.0 } else { (-bounds.x0).max(-bounds.y0).max(bounds.x1 - w).max(bounds.y1 - hgt).max(0.0) };
    let grow = (over * pl.resolved[i].scale) as f64;
    DRect { x0: pl.bx0[i] - grow, y0: pl.by0[i] - grow, x1: pl.bx1[i] + grow, y1: pl.by1[i] + grow }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::IRect;
    use crate::scene::alloc::ArenaRange;
    use crate::scene::chunk::Chunk;
    use crate::shell::Shell;
    use crate::shell::placements::{Authority, Pose};

    /// Six placements in a row; `levels[k]` is what the view classified row k as.
    fn fixture(levels: &[Lod]) -> (Shell, Vec<ItemContent>, Vec<VisRow>) {
        let mut shell = Shell::default();
        let ws = shell.add_workspace();
        let mut view = View::new(ws, 0, IRect::from_size(1920, 1080), 1.0);
        view.camera.centre = [750.0, 0.0];
        shell.add_view(view);
        let mut items = Vec::new();
        let mut visible = Vec::new();
        for (k, &lod) in levels.iter().enumerate() {
            let row = shell.add_placement(ws, Pose::flat(k as f64 * 300.0, 0.0), [140.0, 56.0, 0.0], 0, Authority::Authored).unwrap();
            shell.placements.content[row as usize] = ContentRef::Native(k as u32);
            let mut item = ItemContent { row, ..Default::default() };
            item.summary_chunk = Some(Chunk { range: ArenaRange { block: 1, first: 100 * k as u32, count: 12 }, bounds: Rect::from_xywh(0.0, 0.0, 280.0, 112.0), ..Default::default() });
            if lod == Lod::Live {
                for c in 0..2u32 {
                    item.chunks.push(Chunk { range: ArenaRange { block: 1, first: 5000 + 100 * k as u32 + 50 * c, count: 40 }, bounds: Rect::from_xywh(0.0, 0.0, 280.0, 112.0), ..Default::default() });
                }
            }
            items.push(item);
            visible.push(VisRow { row, lod, occluded: false });
        }
        // Streams as the Stage would have encoded them.
        shell.workspaces[0].proxies = Stream { range: ArenaRange { block: 0, first: 1000, count: levels.len() as u32 }, dirty: false };
        shell.workspaces[0].edge_stream = Stream { range: ArenaRange { block: 0, first: 0, count: 7 }, dirty: false };
        (shell, items, visible)
    }

    #[test]
    fn edges_first_then_items_in_stacking_order() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Proxy, Proxy, Summary, Proxy, Live, Proxy]);
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        let firsts: Vec<(u32, u32)> = list.cmds.iter().map(|c| (c.first_instance, c.instance_count)).collect();
        assert_eq!(
            firsts,
            vec![
                (0, 7),                    // edge stream, block 0
                (1000, 2),                 // proxies of rows 0 and 1 as one command
                ((1 << 17) | 200, 12),     // summary chunk of row 2
                (1003, 1),                 // proxy of row 3
                ((1 << 17) | 5400, 40),    // two Live chunks of row 4
                ((1 << 17) | 5450, 40),
                (1005, 1),                 // proxy of row 5
            ]
        );
        // The edge stream is drawn as shaft-and-head strips (DR-28); everything else as quads.
        assert_eq!((list.cmds[0].vertex_count, list.cmds[0].first_vertex), (crate::scene::types::EDGE_STRIP_VERTICES, crate::scene::types::EDGE_STRIP_FIRST));
        // Proxy runs are the boxes' class (DR-30); chunks are drawn by the general pipeline.
        let firsts_by_owner: Vec<(u32, u32)> = list.cmds[1..].iter().map(|c| (c.vertex_count, c.first_vertex)).collect();
        assert_eq!(firsts_by_owner, vec![(4, crate::scene::types::CLASS_FIRST_RECTS), (4, 0), (4, crate::scene::types::CLASS_FIRST_RECTS), (4, 0), (4, 0), (4, crate::scene::types::CLASS_FIRST_RECTS)]);
        assert_eq!(list.owner, vec![OWNER_MANY, OWNER_MANY, 2, OWNER_MANY, 4, 4, OWNER_MANY]);
        assert_eq!(list.prims, 7 + 2 + 12 + 1 + 80 + 1);
        assert_eq!(list.segments, vec![Segment::Prims { first: 0, count: 7 }]);
        assert_eq!(items[2].span_for(0), Some(Span { view: 0, first: 2, count: 1, level: Summary }));
        assert_eq!(items[4].span_for(0), Some(Span { view: 0, first: 4, count: 2, level: Live }));
        assert!(items[0].span_for(0).is_none());
    }

    #[test]
    fn all_proxies_make_one_command_whatever_their_number() {
        let (shell, mut items, visible) = fixture(&[Lod::Proxy; 6]);
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        assert_eq!(list.cmds.len(), 2, "edge stream + one proxy command");
        assert_eq!((list.cmds[1].first_instance, list.cmds[1].instance_count), (1000, 6));
    }

    #[test]
    fn proxies_listed_far_to_near_make_runs_that_only_grow_upwards() {
        // A spatial view lists rows by depth, so stacking ranks come in any order (DR-22).
        let (shell, mut items, mut visible) = fixture(&[Lod::Proxy; 6]);
        let order = [3usize, 1, 2, 5, 0, 4];
        visible = order.iter().map(|&k| visible[k]).collect();
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        let runs: Vec<(u32, u32)> = list.cmds[1..].iter().map(|c| (c.first_instance - 1000, c.instance_count)).collect();
        // Ranks 3 | 1 2 5 | 0 4: a new run whenever a rank is not above the run's last.
        assert_eq!(runs, vec![(3, 1), (1, 5), (0, 5)]);
        assert!(list.cmds[1..].iter().all(|c| c.instance_count <= 6), "no run wraps: {:?}", list.cmds);
        // A spatial view's runs: consecutive ranks only, each row once, far to near.
        list.contiguous_runs = true;
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        let runs: Vec<(u32, u32)> = list.cmds[1..].iter().map(|c| (c.first_instance - 1000, c.instance_count)).collect();
        assert_eq!(runs, vec![(3, 1), (1, 2), (5, 1), (0, 1), (4, 1)]);
    }

    #[test]
    fn content_that_has_not_arrived_is_drawn_one_level_down() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Summary, Summary]);
        items[1].summary_chunk = None; // not built yet
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        let firsts: Vec<u32> = list.cmds.iter().map(|c| c.first_instance).collect();
        assert_eq!(firsts, vec![0, (1 << 17), 1001], "row 1 falls back to its proxy");
    }

    #[test]
    fn occluded_rows_are_left_out() {
        use Lod::*;
        let (shell, mut items, mut visible) = fixture(&[Summary, Summary, Summary]);
        visible[1].occluded = true;
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        assert_eq!(list.owner, vec![OWNER_MANY, 0, 2]);
    }

    #[test]
    fn patching_overwrites_one_command_and_keeps_the_rest() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Summary, Summary, Summary]);
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        let before = list.cmds.clone();
        let rebuilds = list.rebuilds;
        let span = items[1].span_for(0).unwrap();
        let new = DrawCmd::quads(1, 9000, 14);
        assert!(list.patch(span, 0, new, Rect::from_xywh(0.0, 0.0, 280.0, 112.0)));
        assert_eq!(list.cmds[span.first as usize], new);
        for (i, c) in list.cmds.iter().enumerate() {
            if i != span.first as usize {
                assert_eq!(*c, before[i]);
            }
        }
        assert_eq!(list.rebuilds, rebuilds, "a patch is not a rebuild");
        assert_eq!(list.prims, 7 + 12 + 14 + 12);
        assert!(!list.patch(span, 1, new, Rect::EMPTY), "index beyond the span: the caller must rebuild");
    }

    #[test]
    fn damage_filter_keeps_streams_and_touched_items_only() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Summary, Summary, Summary, Summary, Summary, Summary]);
        let mut list = DrawList::default();
        list.build(0, &visible, &shell.placements, &shell.workspaces[0], &mut items, &|_| None);
        let view = &shell.views[0];
        // Damage exactly over row 3's box (zoom 1, centre x = 750: row 3 sits at x = 900).
        let out_rect = IRect::from_size(1920, 1080);
        let mut damage = Region::default();
        damage.add(view.device_rect(&shell.placements.bounds(3), 0), 0, out_rect);
        let mut out = [DrawCmd::default(); 16];
        let n = list.filter_into(&damage, view, &shell.placements, &mut out);
        let kept: Vec<u32> = out[..n].iter().map(|c| c.first_instance).collect();
        assert_eq!(kept, vec![0, (1 << 17) | 300], "the edge stream and row 3 only");
        // Full damage keeps everything.
        damage.set_full();
        assert_eq!(list.filter_into(&damage, view, &shell.placements, &mut out), list.cmds.len());
    }

    #[test]
    fn chunk_bounds_beyond_the_box_grow_the_owner_rect() {
        let (shell, _, _) = fixture(&[Lod::Summary]);
        let tight = owner_world_rect(&shell.placements, 0, &Rect::from_xywh(0.0, 0.0, 280.0, 112.0));
        assert_eq!(tight, shell.placements.bounds(0));
        // A shadow reaching 24 units beyond the box.
        let grown = owner_world_rect(&shell.placements, 0, &Rect::from_xywh(-24.0, -24.0, 328.0, 160.0));
        assert_eq!(grown.x0, tight.x0 - 24.0);
        assert_eq!(grown.y1, tight.y1 + 24.0);
    }
}
