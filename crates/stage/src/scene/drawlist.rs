//! The cached draw list of a view (design: `04c` C4).
//!
//! A frame is a cached list of draw ranges over immutable prims, replayed under a damage
//! scissor. The list depends only on which chunks are visible, never on where they are (K4):
//! it is rebuilt only when the view's `list_dirty` flag is set, patched in O(1) when a chunk of
//! a visible item is replaced, and otherwise valid without any per-frame check.

use super::chunk::{ItemContent, Span};
use super::damage::Region;
use super::types::{CmdClass, DrawCmd};
use crate::geom::{DRect, Rect};
use crate::shell::placements::{ContentRef, Placements, Row};
use crate::shell::view::{Lod, View, VisRow};
use crate::shell::{Stream, Workspace};

/// Owner marker of a command that spans many roots (edge, proxy and mark streams): it cannot
/// be bounded by one placement; a damage-filtered frame culls the edge and proxy streams by their
/// instances instead (`filter_culled`).
pub const OWNER_MANY: u32 = u32::MAX;

/// The most commands one stream becomes when it is culled to the damage.
pub const MAX_STREAM_RUNS: usize = 16;
/// Kept instances this close are drawn as one run: a few skipped instances cost less than
/// another indirect draw.
const RUN_GAP: u32 = 8;
/// The widest arrow style the culling allows for, node units: an arrow's shaft and head reach
/// beyond the line between its ends by at most what this width gives (the shader's
/// `segment_vertex`: half the width, or 0.45 of a head of four widths, at least 7 px, plus 1 px).
const EDGE_WIDTH_BOUND: f64 = 8.0;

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
    /// Large live items and the first command of each. Replacements leave
    /// the span intact. Inserts, removals and reorders rebuild the list.
    pub(crate) live_spans: Vec<(u32, usize)>,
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
/// strip's ten from its first, DR-28, or the ring's ten from its first, DR-56), its instances
/// inside their arena block. Anything else is a bug upstream; it draws nothing rather than asking
/// the GPU for billions of instances (DR-22).
#[inline]
fn sane(cmd: DrawCmd) -> DrawCmd {
    use crate::scene::types::{
        CLASS_FIRST_RECTS, EDGE_STRIP_FIRST, EDGE_STRIP_VERTICES, RING_STRIP_FIRST,
        RING_STRIP_VERTICES,
    };
    let first = cmd.first_instance & (lince_wire::gpu::BLOCK_PRIMS - 1);
    let shape = (cmd.vertex_count <= 4
        && (cmd.first_vertex == 0 || cmd.first_vertex == CLASS_FIRST_RECTS))
        || (cmd.vertex_count == EDGE_STRIP_VERTICES && cmd.first_vertex == EDGE_STRIP_FIRST)
        || (cmd.vertex_count == RING_STRIP_VERTICES && cmd.first_vertex == RING_STRIP_FIRST);
    let ok =
        shape && first as u64 + cmd.instance_count as u64 <= lince_wire::gpu::BLOCK_PRIMS as u64;
    debug_assert!(ok, "a draw command past its block: {cmd:?}");
    if ok {
        cmd
    } else {
        DrawCmd {
            instance_count: 0,
            ..cmd
        }
    }
}

impl DrawList {
    fn clear(&mut self) {
        self.cmds.clear();
        self.bounds.clear();
        self.owner.clear();
        self.segments.clear();
        self.live_spans.clear();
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

    /// The marks stream: each outline as its ring of device px (DR-56).
    fn push_rings(&mut self, s: &Stream) {
        if !s.range.is_empty() {
            self.push(
                DrawCmd::rings(s.range.block, s.range.first, s.range.count),
                Rect::EMPTY,
                OWNER_MANY,
            );
        }
    }

    /// The edge stream: each arrow as its shaft and its head (DR-28).
    fn push_edges(&mut self, s: &Stream) {
        if !s.range.is_empty() {
            self.push(
                DrawCmd::edges(s.range.block, s.range.first, s.range.count),
                Rect::EMPTY,
                OWNER_MANY,
            );
        }
    }

    /// An overlay stream (render's DR-101): Stage-encoded lines and labels, drawn by the general
    /// pipeline like a stand-in's prims. It spans many roots, so a damage-filtered frame keeps it
    /// whole.
    fn push_overlay(&mut self, s: &Stream) {
        if !s.range.is_empty() {
            self.push(
                DrawCmd::quads(s.range.block, s.range.first, s.range.count),
                Rect::EMPTY,
                OWNER_MANY,
            );
        }
    }

    /// Construction (C4): O(visible elements + their chunks). Bottom → top:
    /// the edge stream (relation arrows lie under the items), then the visible rows in
    /// stacking order — consecutive proxies extend one command over the proxy stream, a Summary
    /// item is one command for its summary chunk, a Live item one command per chunk — then the
    /// mark stream. Records the span of every item that got commands of its own. A program
    /// window is one command for its Stage-encoded Surface prims (`window` gives its range and
    /// bounds), at any level but hidden.
    ///
    /// A native row whose picture the Stage draws itself (`stage_row`: a splat cloud's cached flat
    /// image, DW-11) is one command for its Stage-encoded prims, like a window.
    ///
    /// A row drawn at Summary or Live that Content has built nothing for, whose list would draw
    /// its proxy, draws its stand-in summary instead when `standin` gives one (the Stage's summary
    /// of a dormant card, render's DR-63): one command at its stacking rank, as a summary chunk.
    #[expect(
        clippy::too_many_arguments,
        reason = "a view's rows, their content, and the three kinds of Stage-encoded prims"
    )]
    pub fn build(
        &mut self,
        view_id: u32,
        visible: &[VisRow],
        pl: &Placements,
        ws: &Workspace,
        items: &mut [ItemContent],
        window: &dyn Fn(u32) -> Option<(crate::scene::alloc::ArenaRange, Rect)>,
        stage_row: &dyn Fn(Row) -> Option<(crate::scene::alloc::ArenaRange, Rect)>,
        standin: &mut dyn FnMut(Row) -> Option<(crate::scene::alloc::ArenaRange, Rect)>,
    ) {
        self.clear();
        self.rebuilds += 1;
        let over_effect =
            lince_wire::unvalidated::allows(lince_wire::unvalidated::path::OVER_EFFECT);
        self.push_edges(&ws.edge_stream);
        self.push_overlay(&ws.overlay.under);

        let mut run: Option<(u32, u32)> = None;
        let proxies = ws.proxies.range;
        let close = |list: &mut DrawList, run: &mut Option<(u32, u32)>| {
            if let Some((first, last)) = run.take()
                && !proxies.is_empty()
                && last < proxies.count
                && let Some(count) = last.checked_sub(first).and_then(|d| d.checked_add(1))
                && let Some(at) = proxies.first.checked_add(first)
            {
                list.push(
                    DrawCmd::rects(proxies.block, at, count),
                    Rect::EMPTY,
                    OWNER_MANY,
                );
            }
        };
        let shadows = ws.overlay.shadows.range;
        let reach = ws.overlay.shadow_extent;
        let shadow = |list: &mut DrawList, row: Row| {
            if shadows.is_empty() {
                return;
            }
            let i = row as usize;
            if let (Some(&z), Some(h)) = (pl.z_rank.get(i), pl.half_ext.get(i))
                && z < shadows.count
                && let Some(at) = shadows.first.checked_add(z)
            {
                list.push(
                    DrawCmd::quads(shadows.block, at, 1),
                    Rect::from_xywh(
                        -reach,
                        -reach,
                        2.0 * h[0] + 2.0 * reach,
                        2.0 * h[1] + 2.0 * reach,
                    ),
                    row,
                );
            }
        };

        for v in visible {
            if v.occluded {
                continue;
            }
            let row = v.row as usize;
            let item = match pl.content[row] {
                ContentRef::Native(i) => {
                    if let Some((range, bounds)) = stage_row(v.row) {
                        if v.lod != Lod::Hidden && !range.is_empty() {
                            close(self, &mut run);
                            shadow(self, v.row);
                            self.push(
                                DrawCmd::quads(range.block, range.first, range.count),
                                bounds,
                                v.row,
                            );
                        }
                        let over = over_effect
                            && items.get(i as usize).is_some_and(|it| {
                                it.drawn_level(v.lod) == Lod::Live
                                    && it.chunks.iter().all(|c| {
                                        c.flags & super::chunk::chunk_flags::OVER_EFFECT != 0
                                    })
                            });
                        if !over {
                            if let Some(it) = items.get_mut(i as usize) {
                                it.clear_span(view_id);
                            }
                            continue;
                        }
                    }
                    items.get_mut(i as usize)
                }
                ContentRef::Window(w) => {
                    if v.lod != Lod::Hidden
                        && let Some((range, bounds)) = window(w)
                        && !range.is_empty()
                    {
                        close(self, &mut run);
                        shadow(self, v.row);
                        self.push(
                            DrawCmd::quads(range.block, range.first, range.count),
                            bounds,
                            v.row,
                        );
                    }
                    continue;
                }
                ContentRef::None => None,
            };
            let drawn = item.as_ref().map_or(
                if v.lod == Lod::Hidden {
                    Lod::Hidden
                } else {
                    Lod::Proxy
                },
                |it| it.drawn_level(v.lod),
            );
            match (drawn, item) {
                (Lod::Summary, Some(item)) => {
                    close(self, &mut run);
                    if let Some(chunk) = &item.summary_chunk {
                        shadow(self, v.row);
                        let first = self.cmds.len() as u32;
                        self.push(
                            DrawCmd::quads(chunk.range.block, chunk.range.first, chunk.range.count),
                            chunk.bounds,
                            v.row,
                        );
                        item.set_span(Span {
                            view: view_id,
                            first,
                            count: 1,
                            level: Lod::Summary,
                        });
                    }
                }
                (Lod::Live, Some(item)) => {
                    close(self, &mut run);
                    shadow(self, v.row);
                    let first = self.cmds.len() as u32;
                    if item.chunks.len() >= 16
                        && let ContentRef::Native(id) = pl.content[row]
                    {
                        self.live_spans.push((id, first as usize));
                    }
                    for chunk in &item.chunks {
                        self.push(
                            DrawCmd::quads(chunk.range.block, chunk.range.first, chunk.range.count),
                            chunk.bounds,
                            v.row,
                        );
                    }
                    item.set_span(Span {
                        view: view_id,
                        first,
                        count: item.chunks.len() as u32,
                        level: Lod::Live,
                    });
                }
                (Lod::Hidden, _) => {}
                (_, item) => {
                    if let Some(item) = item {
                        item.clear_span(view_id);
                    }
                    if v.lod >= Lod::Summary
                        && let Some((range, bounds)) = standin(v.row)
                        && !range.is_empty()
                    {
                        close(self, &mut run);
                        shadow(self, v.row);
                        self.push(
                            DrawCmd::quads(range.block, range.first, range.count),
                            bounds,
                            v.row,
                        );
                        continue;
                    }
                    let z = pl.z_rank[row];
                    let contiguous = self.contiguous_runs;
                    run = Some(match run {
                        Some((first, last)) if z > last && (!contiguous || z == last + 1) => {
                            (first, z)
                        }
                        Some(_) => {
                            close(self, &mut run);
                            (z, z)
                        }
                        None => (z, z),
                    });
                }
            }
        }
        close(self, &mut run);
        self.push_rings(&ws.marks);
        self.push_overlay(&ws.overlay.over);
        if !self.cmds.is_empty() {
            self.segments.push(Segment::Prims {
                first: 0,
                count: self.cmds.len() as u32,
            });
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
        self.prims = self
            .prims
            .saturating_sub(self.cmds[i].instance_count as u64)
            + cmd.instance_count as u64;
        self.cmds[i] = cmd;
        self.bounds[i] = bounds;
        true
    }

    /// Scroll changes only the node table. Resolve both sides of the clip
    /// against this frame's composed transforms. Do not change the cached
    /// commands, the order of the list or any of its pipeline boundaries.
    pub(crate) fn clip_live_rows(
        &self,
        view: &super::types::ViewGpu,
        items: &[ItemContent],
        tables: &super::Tables,
        staged: &mut [DrawCmd],
    ) {
        use super::types::{InnerGpu, root_flags, view_flags};
        if view.flags
            & (view_flags::AXIS_ALIGNED
                | view_flags::SPATIAL
                | view_flags::SCALING
                | view_flags::CAPTURE)
            != view_flags::AXIS_ALIGNED
            || view.root_base != 0
        {
            return;
        }
        for &(id, first) in &self.live_spans {
            let Some(item) = items.get(id as usize) else {
                continue;
            };
            let row = item.row;
            let root = tables.roots.get(row);
            if root.flags & !(root_flags::CAPTURE_OK | root_flags::SPACE_VIEW_FRACTION) != 0
                || root.m0[..2] != [1.0, 0.0]
                || root.m1[..2] != [0.0, 1.0]
            {
                continue;
            }
            let scale = if root.flags & root_flags::SPACE_VIEW_FRACTION != 0 {
                view.px_per_logical
            } else {
                if root.cell[1].abs_diff(view.cell[1]) > 2048
                    || view.rel_to_clip[0][1] != 0.0
                    || view.rel_to_clip[1][0] != 0.0
                {
                    continue;
                }
                view.rel_to_clip[1][1] * 0.5 * view.viewport[3]
            };
            if !(0.25..=8.0).contains(&scale) {
                continue;
            }
            let Some(cmds) = staged.get_mut(first..first + item.chunks.len()) else {
                continue;
            };
            for (offset, (chunk, cmd)) in item.chunks.iter().zip(cmds).enumerate() {
                let Some(band) = chunk.band else { continue };
                let r = band.range;
                if self.owner[first + offset] != row
                    || r != chunk.range
                    || *cmd != DrawCmd::quads(r.block, r.first, r.count)
                {
                    continue;
                }
                let ink = tables.inners.get(band.node);
                let clip = tables.clips.get(band.clip);
                let frame = tables.inners.get(clip.node);
                let plain = |n: &InnerGpu| {
                    n.root == row
                        && n.flags == 0
                        && n.xf[..4] == InnerGpu::IDENTITY_XF[..4]
                        && n.xf[5].abs() <= 131072.0
                };
                if !plain(&ink)
                    || !plain(&frame)
                    || !(clip.rect[1].abs() <= 131072.0
                        && (0.0..=131072.0).contains(&clip.rect[3])
                        && band.top.abs() <= 131072.0
                        && band.bottom.abs() <= 131072.0)
                {
                    continue;
                }
                let top = frame.xf[5] + clip.rect[1];
                let bottom = top + clip.rect[3];
                // prim.wgsl expands glyph outlines by 2 px, boxes by 1 px
                // and the clip by half a pixel. Keep 8 px for these and
                // float rounding in the bounded coordinates above.
                if (ink.xf[5] + band.bottom - top) * scale < -8.0
                    || (ink.xf[5] + band.top - bottom) * scale > 8.0
                {
                    cmd.instance_count = 0;
                }
            }
        }
    }

    /// The visibility cache extends beyond the view so that a pan can reuse it.
    /// A full redraw of a dense view need not run every offscreen label through
    /// the vertex shader. Only edit the staged copy. Streams span multiple
    /// owners, and the cache, command indices and pipeline runs must stay intact.
    pub(crate) fn clip_pan_summaries(
        &self,
        view: &View,
        pl: &Placements,
        items: &[ItemContent],
        tables: &super::Tables,
        tails: Option<&super::summary::SummaryTails>,
        staged: &mut [DrawCmd],
    ) {
        use super::chunk::chunk_flags;
        use crate::geom::CELL;
        // Leave room for root and label snapping, antialiasing and rounding.
        // Keep both cell indices in half range so GPU subtraction cannot wrap.
        const LIMIT: f64 = (i32::MAX / 2) as f64 * CELL;
        let ppu = view.px_per_unit();
        if view.camera.rot != 0.0
            || !(ppu > 0.0 && ppu.is_finite())
            || !view.camera.centre.iter().all(|c| c.abs() <= LIMIT)
        {
            return;
        }
        let visible = view.world_rect();
        let pad = 4.0 / ppu;
        let padded = DRect {
            x0: visible.x0 - pad,
            y0: visible.y0 - pad,
            x1: visible.x1 + pad,
            y1: visible.y1 + pad,
        };
        for (i, cmd) in staged.iter_mut().enumerate() {
            let row = self.owner[i];
            if row == OWNER_MANY || cmd.instance_count < 32 {
                continue;
            }
            let k = row as usize;
            let pose = &pl.resolved[k];
            if pl.motion_flags[k] != 0
                || pose.scale != 1.0
                || pose.is_rotated()
                || pose.pos[2] != 0.0
            {
                continue;
            }
            let ContentRef::Native(item) = pl.content[k] else {
                continue;
            };
            let Some(summary) = items
                .get(item as usize)
                .filter(|it| it.row == row)
                .and_then(|it| it.summary_chunk.as_ref())
            else {
                continue;
            };
            let range = summary.range;
            if summary.flags & (chunk_flags::HAS_TEXT | chunk_flags::OVER_EFFECT)
                != chunk_flags::HAS_TEXT
                || summary.bounds.is_empty()
                || summary.bounds != self.bounds[i]
                || *cmd != DrawCmd::quads(range.block, range.first, range.count)
            {
                continue;
            }
            // As in partial damage, include the entire chunk's overhang.
            let world = owner_world_rect(pl, row, &summary.bounds);
            // Avoid cancelling very large opposing offsets at device precision.
            let extent = (world.x1 - world.x0).max(world.y1 - world.y0);
            if world.x0 >= -LIMIT
                && extent * ppu <= 1_048_576.0
                && world.y0 >= -LIMIT
                && world.x1 <= LIMIT
                && world.y1 <= LIMIT
            {
                if !padded.intersects(&world) {
                    cmd.instance_count = 0;
                } else if let Some(tails) = tails
                    && extent * ppu <= 65536.0
                {
                    cmd.instance_count = tails.kept(item, row, range, tables, view);
                }
            }
        }
    }

    /// The damage-filtered subset (C4 step 9): commands whose device bounds meet the damage,
    /// in list order. Stream commands are always kept; the scissor bounds their fill.
    /// O(commands). Returns the number of commands written to `out`.
    pub fn filter_into(
        &self,
        damage: &Region,
        view: &View,
        pl: &Placements,
        out: &mut [DrawCmd],
    ) -> usize {
        self.filter_each(damage, view, pl, out, |_, _| {})
    }

    /// As `filter_each`, with the edge and proxy streams culled to the damage as well (render's
    /// queue, the coordinator's choice): each becomes the runs of its instances whose boxes meet
    /// the damage — an arrow's box is its two ends' boxes together, grown by how far its shaft and
    /// head reach (`edge_reach_px`), a proxy's its row's box grown by 2 px — at most
    /// `MAX_STREAM_RUNS` commands each; a stream none of whose instances meets it is left out.
    /// Other streams (marks) are kept whole. With `from_owner`, nothing before that owner's first
    /// command is looked at (an opaque window that holds the damage: nothing below it shows; the
    /// caller makes sure the owner is in the list). `out` needs at least `cmds.len()` entries;
    /// what it has beyond that is the streams' room to split (each stream as one run when there is
    /// none). O(commands + the streams' instances).
    #[allow(
        clippy::too_many_arguments,
        reason = "the filter's inputs: the damage, the view and the workspace's streams"
    )]
    pub fn filter_culled(
        &self,
        damage: &Region,
        view: &View,
        pl: &Placements,
        ws: &Workspace,
        from_owner: Option<u32>,
        out: &mut [DrawCmd],
        mut kept: impl FnMut(usize, u32),
    ) -> usize {
        let mask = lince_wire::gpu::BLOCK_PRIMS - 1;
        let reach = edge_reach_px(view.px_per_unit());
        let mut n = 0;
        let mut started = from_owner.is_none();
        for (i, cmd) in self.cmds.iter().enumerate() {
            let owner = self.owner[i];
            if !started {
                if Some(owner) != from_owner {
                    continue;
                }
                started = true;
            }
            if owner == OWNER_MANY {
                let after = self.cmds.len() - i - 1;
                let room = out.len().saturating_sub(n + after).min(MAX_STREAM_RUNS);
                let (range, class) = (
                    match cmd.class() {
                        CmdClass::Edges => Some(ws.edge_stream.range),
                        CmdClass::Rects => Some(ws.proxies.range),
                        CmdClass::Rings => Some(ws.marks.range),
                        CmdClass::All => None,
                    },
                    cmd.class(),
                );
                let base = range.and_then(|r| (cmd.first_instance & mask).checked_sub(r.first));
                let m = match (base, class) {
                    (Some(base), CmdClass::Edges) => cull_runs(
                        cmd,
                        base,
                        |k| {
                            let Some(e) = ws.edges.get(k as usize) else {
                                return true;
                            };
                            match (row_box(pl, e.a), row_box(pl, e.b)) {
                                (Some(a), Some(b)) => damage.intersects(&view.device_rect(
                                    &DRect {
                                        x0: a.x0.min(b.x0),
                                        y0: a.y0.min(b.y0),
                                        x1: a.x1.max(b.x1),
                                        y1: a.y1.max(b.y1),
                                    },
                                    reach,
                                )),
                                _ => true,
                            }
                        },
                        &mut out[n..n + room],
                    ),
                    (Some(base), CmdClass::Rects) => cull_runs(
                        cmd,
                        base,
                        |k| {
                            ws.z_list
                                .get(k as usize)
                                .and_then(|&row| row_box(pl, row))
                                .is_none_or(|b| damage.intersects(&view.device_rect(&b, 2)))
                        },
                        &mut out[n..n + room],
                    ),
                    (Some(base), CmdClass::Rings) => {
                        let src = &ws.marks_src;
                        let outlines = src.outlines.len() as u32;
                        let current = ws.marks.range.count == outlines + src.rect.is_some() as u32;
                        cull_runs(
                            cmd,
                            base,
                            |k| {
                                if !current {
                                    return true;
                                }
                                let world = if k < outlines {
                                    src.outlines
                                        .get(k as usize)
                                        .and_then(|&row| row_box(pl, row))
                                } else {
                                    src.rect.map(|[x0, y0, x1, y1]| DRect {
                                        x0: x0.min(x1),
                                        y0: y0.min(y1),
                                        x1: x0.max(x1),
                                        y1: y0.max(y1),
                                    })
                                };
                                world.is_none_or(|b| damage.intersects(&view.device_rect(&b, 2)))
                            },
                            &mut out[n..n + room],
                        )
                    }
                    _ if room > 0 => {
                        out[n] = *cmd;
                        1
                    }
                    _ => break,
                };
                for j in n..n + m {
                    kept(j, OWNER_MANY);
                }
                n += m;
                continue;
            }
            let world = owner_world_rect(pl, owner, &self.bounds[i]);
            if damage.intersects(&view.device_rect(&world, 2)) {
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

    /// As [`DrawList::filter_into`], telling `kept(k, owner)` the owner of each command kept, `k`
    /// its place in `out` (DR-40: where a window lies in the subset).
    pub fn filter_each(
        &self,
        damage: &Region,
        view: &View,
        pl: &Placements,
        out: &mut [DrawCmd],
        mut kept: impl FnMut(usize, u32),
    ) -> usize {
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

/// How far an arrow's pixels reach beyond the line between its ends, device px, at `ppu` px per
/// unit (for the widest style `EDGE_WIDTH_BOUND`).
fn edge_reach_px(ppu: f64) -> i32 {
    let w = (EDGE_WIDTH_BOUND * ppu).max(1.0);
    let head = (4.0 * w).max(7.0);
    ((w * 0.5).max(head * 0.45) + 2.0).ceil().min(4096.0) as i32
}

/// The world box of placement `row` (`None` past the table).
fn row_box(pl: &Placements, row: u32) -> Option<DRect> {
    let i = row as usize;
    Some(DRect {
        x0: *pl.bx0.get(i)?,
        y0: *pl.by0.get(i)?,
        x1: *pl.bx1.get(i)?,
        y1: *pl.by1.get(i)?,
    })
}

/// Splits a stream command into the runs of its instances that `meets` (by the instance's index in
/// the stream: the command's first instance is `base`), into `out`: at most `out.len()` commands,
/// runs closer than `RUN_GAP` merged, and past the cap the last run reaching to the last instance
/// kept. Every command lies inside the one it came from (checked arithmetic: never more instances
/// than the stream's command had). Returns how many.
fn cull_runs(
    cmd: &DrawCmd,
    base: u32,
    mut meets: impl FnMut(u32) -> bool,
    out: &mut [DrawCmd],
) -> usize {
    let mask = lince_wire::gpu::BLOCK_PRIMS - 1;
    let (block_bits, first) = (cmd.first_instance & !mask, cmd.first_instance & mask);
    let sub = |s: u32, e: u32| -> Option<DrawCmd> {
        let count = e
            .checked_sub(s)
            .filter(|&c| c > 0 && e <= cmd.instance_count)?;
        Some(DrawCmd {
            instance_count: count,
            first_instance: block_bits | first.checked_add(s).filter(|&f| f <= mask)?,
            ..*cmd
        })
    };
    if out.is_empty() {
        return 0;
    }
    let mut n = 0;
    let mut open: Option<(u32, u32)> = None;
    for j in 0..cmd.instance_count {
        if !meets(base.saturating_add(j)) {
            continue;
        }
        open = match open {
            Some((s, e)) if j - e < RUN_GAP || n + 1 == out.len() => Some((s, j + 1)),
            Some((s, e)) => {
                if let Some(c) = sub(s, e) {
                    out[n] = c;
                    n += 1;
                }
                Some((j, j + 1))
            }
            None => Some((j, j + 1)),
        };
    }
    if let Some((s, e)) = open
        && let Some(c) = sub(s, e)
    {
        out[n] = c;
        n += 1;
    }
    n
}

/// World rectangle that bounds a chunk of the placement `row`: the placement's box, grown by
/// however far the chunk's item-local bounds reach beyond it (shadow extents). Conservative
/// for rotated placements.
pub fn owner_world_rect(pl: &Placements, row: u32, bounds: &Rect) -> DRect {
    let i = row as usize;
    let h = pl.half_ext[i];
    let (w, hgt) = (2.0 * h[0], 2.0 * h[1]);
    let over = if bounds.is_empty() {
        0.0
    } else {
        (-bounds.x0)
            .max(-bounds.y0)
            .max(bounds.x1 - w)
            .max(bounds.y1 - hgt)
            .max(0.0)
    };
    let grow = (over * pl.resolved[i].scale) as f64;
    DRect {
        x0: pl.bx0[i] - grow,
        y0: pl.by0[i] - grow,
        x1: pl.bx1[i] + grow,
        y1: pl.by1[i] + grow,
    }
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
            let row = shell
                .add_placement(
                    ws,
                    Pose::flat(k as f64 * 300.0, 0.0),
                    [140.0, 56.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            shell.placements.content[row as usize] = ContentRef::Native(k as u32);
            let mut item = ItemContent {
                row,
                ..Default::default()
            };
            item.summary_chunk = Some(Chunk {
                range: ArenaRange {
                    block: 1,
                    first: 100 * k as u32,
                    count: 12,
                },
                bounds: Rect::from_xywh(0.0, 0.0, 280.0, 112.0),
                ..Default::default()
            });
            if lod == Lod::Live {
                for c in 0..2u32 {
                    item.chunks.push(Chunk {
                        range: ArenaRange {
                            block: 1,
                            first: 5000 + 100 * k as u32 + 50 * c,
                            count: 40,
                        },
                        bounds: Rect::from_xywh(0.0, 0.0, 280.0, 112.0),
                        ..Default::default()
                    });
                }
            }
            items.push(item);
            visible.push(VisRow {
                row,
                lod,
                occluded: false,
            });
        }
        shell.workspaces[0].proxies = Stream {
            range: ArenaRange {
                block: 0,
                first: 1000,
                count: levels.len() as u32,
            },
            dirty: false,
        };
        shell.workspaces[0].edge_stream = Stream {
            range: ArenaRange {
                block: 0,
                first: 0,
                count: 7,
            },
            dirty: false,
        };
        (shell, items, visible)
    }

    #[test]
    fn chunk_band_follows_the_scroll_and_never_changes_cached_commands() {
        use super::super::types::{ClipGpu, InnerGpu, RootGpu, ViewGpu, root_flags, view_flags};
        use lince_wire::txn::ChunkBand;
        let (shell, mut items, visible) = fixture(&[Lod::Live]);
        let row = items[0].row;
        let mut tables = super::super::Tables::new();
        tables.roots.write(
            row,
            RootGpu {
                m0: [1., 0., 0., 0.],
                m1: [0., 1., 0., 1.],
                flags: root_flags::SPACE_VIEW_FRACTION,
                ..Default::default()
            },
        );
        let mut frame = InnerGpu::identity(row);
        frame.xf[5] = 40.;
        tables.inners.write(9, frame);
        tables.clips.write(
            1,
            ClipGpu {
                rect: [0., 10., 320., 100.],
                node: 9,
                ..Default::default()
            },
        );
        let view = ViewGpu {
            px_per_logical: 1.,
            flags: view_flags::AXIS_ALIGNED,
            ..Default::default()
        };
        let mut ink = InnerGpu::identity(row);
        tables.inners.write(7, ink);
        items[0].chunks = (0..16)
            .map(|slot| {
                let range = ArenaRange {
                    block: 1,
                    first: 256 * slot,
                    count: 256,
                };
                let top = 20. * slot as f32;
                Chunk {
                    range,
                    band: Some(ChunkBand {
                        slot,
                        range,
                        node: 7,
                        clip: 1,
                        top,
                        bottom: top + 12.,
                    }),
                    ..Default::default()
                }
            })
            .collect();
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let cache = list.cmds.clone();
        let drawn = |v: &ViewGpu, ts: &super::super::Tables, its: &[ItemContent]| {
            let mut staged = list.cmds.clone();
            list.clip_live_rows(v, its, ts, &mut staged);
            assert_eq!(staged[0], cache[0], "the shared edge stream stays in place");
            staged[1..]
                .iter()
                .enumerate()
                .filter(|(_, c)| c.instance_count > 0)
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn(&view, &tables, &items), (2..=7).collect::<Vec<_>>());
        ink.xf[5] = -100.;
        tables.inners.write(7, ink);
        assert_eq!(drawn(&view, &tables, &items), (7..=12).collect::<Vec<_>>());
        // Moving the clip with the row restores the first set. A replaced
        // range or an unsupported frame has to fall back to the shader.
        frame.xf[5] -= 100.;
        tables.inners.write(9, frame);
        items[0].chunks[0].range.first += 1;
        items[0].chunks[1].band = None;
        assert_eq!(drawn(&view, &tables, &items), (0..=7).collect::<Vec<_>>());
        let mut spatial = view;
        spatial.flags |= view_flags::SPATIAL;
        assert_eq!(drawn(&spatial, &tables, &items).len(), 16);
        ink.xf[1] = 0.25;
        tables.inners.write(7, ink);
        assert_eq!(drawn(&view, &tables, &items).len(), 16);
        assert_eq!(list.cmds, cache);
    }

    #[test]
    fn full_pan_clips_only_offscreen_summary_ranges_in_the_staged_copy() {
        use super::super::chunk::chunk_flags;
        use super::super::types::root_flags;
        use Lod::*;
        let (mut shell, mut items, visible) = fixture(&[
            Summary, Summary, Summary, Summary, Summary, Live, Proxy, Summary,
        ]);
        for item in &mut items {
            let summary = item.summary_chunk.as_mut().unwrap();
            summary.range.count = 48;
            summary.flags = chunk_flags::HAS_TEXT;
        }
        // The box at x = 600 lies outside, but its shadow reaches x = 150.
        items[2].summary_chunk.as_mut().unwrap().bounds.x0 = -310.0;
        shell.placements.motion_flags[4] = root_flags::SPACE_VIEW_FRACTION;
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        // Treat a replaced range conservatively until the cached command matches.
        items[3].summary_chunk.as_mut().unwrap().range.first += 1;
        let view = &mut shell.views[0];
        view.target = IRect::from_size(310, 180);
        view.camera.zoom = 1.0;
        let original = list.cmds.clone();
        let tables = super::super::Tables::new();
        let staged = |view: &View| {
            let mut copy = list.cmds.clone();
            list.clip_pan_summaries(view, &shell.placements, &items, &tables, None, &mut copy);
            copy
        };
        view.camera.centre = [0.0, 0.0];
        let mut expected = original.clone();
        // Preserve the edge stream, overhang, replaced range, viewport-relative
        // row, both Live commands, and the proxy run in their exact positions.
        assert_eq!(list.owner, [OWNER_MANY, 0, 1, 2, 3, 4, 5, 5, OWNER_MANY, 7]);
        expected[2].instance_count = 0;
        expected[9].instance_count = 0;
        assert_eq!(staged(view), expected);
        view.camera.centre[0] = 1.0;
        expected[2] = original[2]; // exactly on the four-pixel guard
        assert_eq!(staged(view), expected);
        view.camera.centre[0] = 300.0;
        expected[1].instance_count = 0;
        assert_eq!(staged(view), expected);
        view.camera.rot = 0.2;
        assert_eq!(staged(view), original);
        assert_eq!(list.cmds, original);
    }

    #[test]
    fn edges_first_then_items_in_stacking_order() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Proxy, Proxy, Summary, Proxy, Live, Proxy]);
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let firsts: Vec<(u32, u32)> = list
            .cmds
            .iter()
            .map(|c| (c.first_instance, c.instance_count))
            .collect();
        assert_eq!(
            firsts,
            vec![
                (0, 7),
                (1000, 2),
                ((1 << 17) | 200, 12),
                (1003, 1),
                ((1 << 17) | 5400, 40),
                ((1 << 17) | 5450, 40),
                (1005, 1),
            ]
        );
        assert_eq!(
            (list.cmds[0].vertex_count, list.cmds[0].first_vertex),
            (
                crate::scene::types::EDGE_STRIP_VERTICES,
                crate::scene::types::EDGE_STRIP_FIRST
            )
        );
        let firsts_by_owner: Vec<(u32, u32)> = list.cmds[1..]
            .iter()
            .map(|c| (c.vertex_count, c.first_vertex))
            .collect();
        assert_eq!(
            firsts_by_owner,
            vec![
                (4, crate::scene::types::CLASS_FIRST_RECTS),
                (4, 0),
                (4, crate::scene::types::CLASS_FIRST_RECTS),
                (4, 0),
                (4, 0),
                (4, crate::scene::types::CLASS_FIRST_RECTS)
            ]
        );
        assert_eq!(
            list.owner,
            vec![OWNER_MANY, OWNER_MANY, 2, OWNER_MANY, 4, 4, OWNER_MANY]
        );
        assert_eq!(list.prims, 7 + 2 + 12 + 1 + 80 + 1);
        assert_eq!(list.segments, vec![Segment::Prims { first: 0, count: 7 }]);
        assert_eq!(
            items[2].span_for(0),
            Some(Span {
                view: 0,
                first: 2,
                count: 1,
                level: Summary
            })
        );
        assert_eq!(
            items[4].span_for(0),
            Some(Span {
                view: 0,
                first: 4,
                count: 2,
                level: Live
            })
        );
        assert!(items[0].span_for(0).is_none());
    }

    /// A damage of one card's box on the fixture's view: device x = world x − 750 + 960.
    fn damage_over(shell: &Shell, row: u32) -> Region {
        let pl = &shell.placements;
        let view = &shell.views[0];
        let r = view.device_rect(
            &DRect {
                x0: pl.bx0[row as usize],
                y0: pl.by0[row as usize],
                x1: pl.bx1[row as usize],
                y1: pl.by1[row as usize],
            },
            0,
        );
        let mut d = Region::default();
        d.add(r, 0, view.target);
        d
    }

    #[test]
    fn a_damage_filtered_frame_draws_only_the_stream_instances_that_meet_the_damage() {
        let (mut shell, mut items, visible) = fixture(&[Lod::Proxy; 6]);
        let rows: Vec<u32> = visible.iter().map(|v| v.row).collect();
        let e = |a: usize, b: usize| crate::shell::EdgeRec {
            a: rows[a],
            b: rows[b],
            style: crate::scene::types::StyleId(1),
            colour: 0,
            flags: 0,
        };
        shell.workspaces[0].edges = vec![
            e(0, 1),
            e(1, 2),
            e(2, 3),
            e(3, 4),
            e(4, 5),
            e(5, 0),
            e(0, 1),
        ];
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let damage = damage_over(&shell, rows[3]);
        let mut out = vec![DrawCmd::default(); list.cmds.len() + 2 * MAX_STREAM_RUNS];
        let mut owners = Vec::new();
        let n = list.filter_culled(
            &damage,
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut out,
            |_, o| owners.push(o),
        );
        let got: Vec<(u32, u32, u32)> = out[..n]
            .iter()
            .map(|c| (c.first_vertex, c.first_instance, c.instance_count))
            .collect();
        let edges = crate::scene::types::EDGE_STRIP_FIRST;
        let rects = crate::scene::types::CLASS_FIRST_RECTS;
        assert_eq!(
            got,
            vec![(edges, 2, 4), (rects, 1003, 1)],
            "{:?}",
            &out[..n]
        );
        assert_eq!(owners, vec![OWNER_MANY, OWNER_MANY]);
        let mut far = Region::default();
        far.add(
            IRect {
                x0: 0,
                y0: 1000,
                x1: 10,
                y1: 1010,
            },
            0,
            shell.views[0].target,
        );
        let n = list.filter_culled(
            &far,
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut out,
            |_, _| {},
        );
        assert_eq!(n, 0, "{:?}", &out[..n]);
        let mut tight = vec![DrawCmd::default(); list.cmds.len()];
        let mut d2 = damage_over(&shell, rows[0]);
        d2.add(
            damage_over(&shell, rows[5]).rects()[0].rect,
            0,
            shell.views[0].target,
        );
        let n = list.filter_culled(
            &d2,
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut tight,
            |_, _| {},
        );
        let row = rows[4];
        let mut from = Vec::new();
        let n2 = list.filter_culled(
            &damage_over(&shell, row),
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            Some(row),
            &mut out,
            |_, o| from.push(o),
        );
        assert!(
            n2 <= 1 && from.iter().all(|&o| o == OWNER_MANY || o == row),
            "{from:?}"
        );
        assert!(n <= tight.len());
        assert!(tight[..n].iter().all(
            |c| c.instance_count >= 1 && (c.first_instance & 0xFFFF) + c.instance_count <= 1006
        ));
    }

    #[test]
    fn the_marks_stream_is_drawn_last_as_rings_and_culled_by_its_rows_boxes() {
        let (mut shell, mut items, visible) = fixture(&[Lod::Proxy; 6]);
        let rows: Vec<u32> = visible.iter().map(|v| v.row).collect();
        shell.workspaces[0].marks_src = crate::shell::MarksSrc {
            outlines: vec![rows[1], rows[3]],
            rect: Some([-2000.0, -50.0, -1900.0, 50.0]),
        };
        shell.workspaces[0].marks = Stream {
            range: ArenaRange {
                block: 0,
                first: 2000,
                count: 3,
            },
            dirty: false,
        };
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let last = *list.cmds.last().expect("commands");
        assert_eq!(
            last,
            DrawCmd::rings(0, 2000, 3),
            "the marks stream, last, in the ring form"
        );
        assert_eq!(last.class(), CmdClass::Rings);
        let damage = damage_over(&shell, rows[3]);
        let mut out = vec![DrawCmd::default(); list.cmds.len() + 3 * MAX_STREAM_RUNS];
        let n = list.filter_culled(
            &damage,
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut out,
            |_, _| {},
        );
        let rings: Vec<(u32, u32)> = out[..n]
            .iter()
            .filter(|c| c.class() == CmdClass::Rings)
            .map(|c| (c.first_instance, c.instance_count))
            .collect();
        assert_eq!(rings, vec![(2001, 1)], "{:?}", &out[..n]);
        shell.workspaces[0].marks_src.outlines.push(rows[5]);
        let n = list.filter_culled(
            &damage,
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut out,
            |_, _| {},
        );
        let rings: Vec<(u32, u32)> = out[..n]
            .iter()
            .filter(|c| c.class() == CmdClass::Rings)
            .map(|c| (c.first_instance, c.instance_count))
            .collect();
        assert_eq!(rings, vec![(2000, 3)]);
        let n = list.filter_culled(
            &damage_over(&shell, rows[4]),
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut out,
            |_, _| {},
        );
        shell.workspaces[0].marks_src.outlines.pop();
        let n2 = list.filter_culled(
            &damage_over(&shell, rows[4]),
            &shell.views[0],
            &shell.placements,
            &shell.workspaces[0],
            None,
            &mut out,
            |_, _| {},
        );
        assert!(n >= n2);
        assert!(
            out[..n2].iter().all(|c| c.class() != CmdClass::Rings),
            "{:?}",
            &out[..n2]
        );
    }

    #[test]
    fn culled_runs_stay_inside_their_command_and_respect_the_cap() {
        let cmd = DrawCmd::edges(2, 100, 1000);
        let mut out = [DrawCmd::default(); 4];
        let n = cull_runs(&cmd, 0, |k| k % 50 == 0, &mut out);
        assert_eq!(n, 4);
        let block = 2u32 << crate::scene::types::BLOCK_SHIFT;
        assert_eq!(
            out[0],
            DrawCmd {
                first_instance: block | 100,
                instance_count: 1,
                ..cmd
            }
        );
        assert_eq!(out[3].first_instance, block | 250);
        assert_eq!(
            out[3].instance_count,
            951 - 150,
            "the last run reaches the last kept instance"
        );
        for c in &out[..n] {
            let first = c.first_instance & 0xFFFF;
            assert!(first >= 100 && first + c.instance_count <= 1100, "{c:?}");
        }
        assert_eq!(cull_runs(&cmd, 0, |_| false, &mut out), 0);
        assert_eq!(cull_runs(&cmd, 0, |_| true, &mut out), 1);
        assert_eq!(out[0], cmd);
    }

    #[test]
    fn all_proxies_make_one_command_whatever_their_number() {
        let (shell, mut items, visible) = fixture(&[Lod::Proxy; 6]);
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        assert_eq!(list.cmds.len(), 2, "edge stream + one proxy command");
        assert_eq!(
            (list.cmds[1].first_instance, list.cmds[1].instance_count),
            (1000, 6)
        );
    }

    #[test]
    fn proxies_listed_far_to_near_make_runs_that_only_grow_upwards() {
        let (shell, mut items, mut visible) = fixture(&[Lod::Proxy; 6]);
        let order = [3usize, 1, 2, 5, 0, 4];
        visible = order.iter().map(|&k| visible[k]).collect();
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let runs: Vec<(u32, u32)> = list.cmds[1..]
            .iter()
            .map(|c| (c.first_instance - 1000, c.instance_count))
            .collect();
        assert_eq!(runs, vec![(3, 1), (1, 5), (0, 5)]);
        assert!(
            list.cmds[1..].iter().all(|c| c.instance_count <= 6),
            "no run wraps: {:?}",
            list.cmds
        );
        list.contiguous_runs = true;
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let runs: Vec<(u32, u32)> = list.cmds[1..]
            .iter()
            .map(|c| (c.first_instance - 1000, c.instance_count))
            .collect();
        assert_eq!(runs, vec![(3, 1), (1, 2), (5, 1), (0, 1), (4, 1)]);
    }

    #[test]
    fn content_that_has_not_arrived_is_drawn_one_level_down() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Summary, Summary]);
        items[1].summary_chunk = None;
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let firsts: Vec<u32> = list.cmds.iter().map(|c| c.first_instance).collect();
        assert_eq!(
            firsts,
            vec![0, (1 << 17), 1001],
            "row 1 falls back to its proxy"
        );
    }

    #[test]
    fn occluded_rows_are_left_out() {
        use Lod::*;
        let (shell, mut items, mut visible) = fixture(&[Summary, Summary, Summary]);
        visible[1].occluded = true;
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        assert_eq!(list.owner, vec![OWNER_MANY, 0, 2]);
    }

    #[test]
    fn patching_overwrites_one_command_and_keeps_the_rest() {
        use Lod::*;
        let (shell, mut items, visible) = fixture(&[Summary, Summary, Summary]);
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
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
        assert!(
            !list.patch(span, 1, new, Rect::EMPTY),
            "index beyond the span: the caller must rebuild"
        );
    }

    #[test]
    fn damage_filter_keeps_streams_and_touched_items_only() {
        use Lod::*;
        let (shell, mut items, visible) =
            fixture(&[Summary, Summary, Summary, Summary, Summary, Summary]);
        let mut list = DrawList::default();
        list.build(
            0,
            &visible,
            &shell.placements,
            &shell.workspaces[0],
            &mut items,
            &|_| None,
            &|_| None,
            &mut |_| None,
        );
        let view = &shell.views[0];
        let out_rect = IRect::from_size(1920, 1080);
        let mut damage = Region::default();
        damage.add(
            view.device_rect(&shell.placements.bounds(3), 0),
            0,
            out_rect,
        );
        let mut out = [DrawCmd::default(); 16];
        let n = list.filter_into(&damage, view, &shell.placements, &mut out);
        let kept: Vec<u32> = out[..n].iter().map(|c| c.first_instance).collect();
        assert_eq!(
            kept,
            vec![0, (1 << 17) | 300],
            "the edge stream and row 3 only"
        );
        damage.set_full();
        assert_eq!(
            list.filter_into(&damage, view, &shell.placements, &mut out),
            list.cmds.len()
        );
    }

    #[test]
    fn chunk_bounds_beyond_the_box_grow_the_owner_rect() {
        let (shell, _, _) = fixture(&[Lod::Summary]);
        let tight = owner_world_rect(
            &shell.placements,
            0,
            &Rect::from_xywh(0.0, 0.0, 280.0, 112.0),
        );
        assert_eq!(tight, shell.placements.bounds(0));
        let grown = owner_world_rect(
            &shell.placements,
            0,
            &Rect::from_xywh(-24.0, -24.0, 328.0, 160.0),
        );
        assert_eq!(grown.x0, tight.x0 - 24.0);
        assert_eq!(grown.y1, tight.y1 + 24.0);
    }
}
