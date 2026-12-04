//! A splat cloud in a flat view (C9.5, R32; this crate's DW-3): a cached top-down image.
//!
//! ```text
//! each compose of the flat view (flat_splats_frame):
//!   the view's world rectangle and scale as this frame shows them
//!   stale? (no image; the scale differs and has been steady 150 ms; the view left the region)
//!     → a refresh job on the splat worker: the cut by projected size, the stored height order
//!       filtered to it (no sort), tiles by footprint
//!   the last tile drawn by a submitted frame? → the images swap; the view is damaged
//! record (record_flat, inside record_world): the cloud's chunks, then as many tiles as fit
//! output pass: the image as a Surface prim at the cloud placement's stacking rank (DW-11): a
//! Stage surface slot names the image, a prim in the Stage's arena covers its region, and the
//! placement's box is the cloud's footprint (its cull, hits and outlines)
//! ```

use super::{JobKind, NO_SLOT, Spatial, SplatJob, splat_log};
use crate::geom::Rect;
use crate::gpu::world::flat::{FlatDraw, FlatImageGpu};
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::scene::types::{Kind, Prim, SurfaceGpu, prim_flags};
use crate::shell::placements::Row;
use crate::stage::Stage;
use crate::time::Ns;
use lince_world::gpu::{SplatViewGpu, splat_view_flags};
use lince_world::splat::flat::{FlatTile, MAX_IMAGE_PX, region};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A view's scale must stay this long before a zoomed image is refreshed (C9.5 "the view's
/// scale is steady").
const STEADY_NS: Ns = 150_000_000;
/// Side of a refresh's tiles, pixels.
pub const TILE_PX: u32 = 512;
/// GPU time one frame spends on a refresh's tiles at most (the governor's target less the frame's
/// own, C9.5; a fixed share of 2.5 ms here: DW-3), and at least one tile.
const TILE_BUDGET_NS: f64 = 2.5e6;
/// U11's splat rates for a tile's cost, and the pixels a splat covers in the image (an estimate:
/// the cut refines to about a pixel of error, so most quads are a few pixels across).
const NS_PER_KEY: f64 = 1.0e6 / 125_000.0;
const NS_PER_PX: f64 = 1.0 / 2.5;
const PX_PER_KEY: f64 = 64.0;

/// What a flat layer tells whoever asked for it (the proof): refreshes, and the last refresh's
/// time from the moment it was found stale to the frame that swapped its image in.
#[derive(Debug, Default)]
pub struct FlatSplatStats {
    pub refreshes: AtomicU64,
    pub last_refresh_ns: AtomicU64,
    pub max_refresh_ns: AtomicU64,
    /// Frames that drew tiles of the last refresh, and its tiles.
    pub last_tile_frames: AtomicU64,
    pub last_tiles: AtomicU64,
}

/// A refresh under way: its region and scale, the worker's tiles, the next tile to draw and the
/// image they go into.
struct Refresh {
    region: [f64; 4],
    /// The view's scale it was made for (the image's may be lower, to fit 4 Mpx).
    wanted: f64,
    size: [u32; 2],
    /// When the layer was found stale.
    since: Ns,
    tiles: Option<Vec<FlatTile>>,
    /// Each tile's first key in the order buffer.
    offsets: Vec<u32>,
    next: usize,
    image: Option<FlatImageGpu>,
    draw: Option<FlatDraw>,
    frames: u64,
    /// The frame that drew the last tile, once known.
    done_at: Option<u64>,
    /// Tiles a frame not yet known to be submitted drew: (frame serial, next tile before it).
    pending: Option<(u64, usize)>,
}

/// One cloud shown in one flat view, at the stacking rank of its placement `row` (DW-11).
pub(crate) struct FlatLayer {
    pub(crate) view: u32,
    pub(crate) world: usize,
    pub(crate) cloud: usize,
    /// Made for a records World's cloud by the view's workspace (DW-23), not by
    /// `Stage::show_splats_flat`: it follows the records (and the view's workspace).
    from_records: bool,
    row: Row,
    /// The image on screen, its region, its scale.
    front: Option<(FlatImageGpu, [f64; 4], f64)>,
    /// The surface slot that names the front image, and the prim over its region (local to the
    /// row's frame) with its bounds.
    slot: Option<u32>,
    prims: ArenaRange,
    prim_bounds: Rect,
    /// The footprint's half extents last given to the row's box.
    foot_half: [f32; 2],
    refresh: Option<Refresh>,
    /// The scale this view had last frame, and since when.
    scale: f64,
    scale_since: Ns,
    pub(crate) in_flight: Option<u64>,
    pub(crate) generation: u64,
    /// The last cut asked for chunks: refresh again once they are on the GPU.
    refine: bool,
    /// Images and order buffers frames may still read: (last frame that may, what).
    retired: Vec<(u64, Option<FlatImageGpu>, Option<FlatDraw>)>,
    pub(crate) stats: Arc<FlatSplatStats>,
}

/// What the worker made of a flat job: the cut's tiles (with their keys), and the chunks the cut
/// would refine into.
pub(crate) struct FlatResult {
    pub(crate) tiles: Vec<FlatTile>,
    pub(crate) cut: Vec<u32>,
    pub(crate) missing: Vec<u32>,
}

impl FlatLayer {
    /// The row whose placement shows the cloud.
    pub(crate) fn row(&self) -> Row {
        self.row
    }
}

fn inside(inner: [f64; 4], outer: [f64; 4]) -> bool {
    inner[0] >= outer[0] && inner[1] >= outer[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

impl<H: Host> Stage<H> {
    /// Shows splat cloud `cloud` of world `world` in flat view `view` as a cached top-down image
    /// (C9.5), at the stacking rank of placement `item` (DW-11: a cloud among cards stacks like
    /// them; the item's box becomes the cloud's footprint). Its statistics, for measurements;
    /// `None` for an unknown cloud or item, or a spatial view.
    pub fn show_splats_flat(
        &mut self,
        view: u32,
        world: usize,
        cloud: usize,
        item: lince_wire::ItemId,
    ) -> Option<Arc<FlatSplatStats>> {
        if self.spatial.view(view).is_some()
            || self
                .spatial
                .worlds
                .get(world)
                .is_none_or(|w| w.clouds.get(cloud).is_none())
        {
            return None;
        }
        let row = self.item_row(item)?;
        if let Some(f) = self
            .spatial
            .flat
            .iter()
            .find(|f| f.view == view && f.world == world && f.cloud == cloud)
        {
            return Some(f.stats.clone());
        }
        let stats = Arc::new(FlatSplatStats::default());
        self.add_flat_layer(view, world, cloud, row, false, stats.clone());
        Some(stats)
    }

    /// A new layer for `cloud` of `world` in flat view `view`, at row `row`; the view is damaged so
    /// that its next compose starts the first image.
    fn add_flat_layer(
        &mut self,
        view: u32,
        world: usize,
        cloud: usize,
        row: Row,
        from_records: bool,
        stats: Arc<FlatSplatStats>,
    ) {
        if matches!(self.gfx, super::super::gfx::Gfx::Vulkan(_)) {
            self.spatial.memory.want_ring();
        }
        self.spatial.flat.push(FlatLayer {
            view,
            world,
            cloud,
            from_records,
            row,
            front: None,
            slot: None,
            prims: ArenaRange::EMPTY,
            prim_bounds: Rect::EMPTY,
            foot_half: [0.0; 2],
            refresh: None,
            scale: 0.0,
            scale_since: 0,
            in_flight: None,
            generation: 0,
            refine: false,
            retired: Vec::new(),
            stats,
        });
        if let Some(o) = self
            .shell
            .views
            .get(view as usize)
            .map(|v| v.output as usize)
        {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }

    /// A records World's clouds in the flat views of its workspace (C9.5, DW-23): each cloud placed
    /// in the view's workspace gets a layer at its placement's row (made again on another row if
    /// the placement's row changed); a records layer whose world is no longer the view's
    /// workspace's (a switch, a removed World) goes. O(worlds + the World's clouds) a flat frame.
    fn records_flat_sync(&mut self, vi: u32) {
        if self.spatial.view(vi).is_some() {
            return;
        }
        let Some(ws) = self.shell.views.get(vi as usize).map(|v| v.workspace) else {
            return;
        };
        let k = self.records_world(ws);
        let mut wanted: Vec<(usize, Row)> = Vec::new();
        if let Some(k) = k
            && let Some(scene) = self.spatial.worlds.get(k)
            && let Some(rec) = scene.records.as_ref()
        {
            for (pid, object) in rec.sync.cloud_placements() {
                let (Some(c), Some(row)) = (
                    scene
                        .clouds
                        .iter()
                        .position(|cs| cs.object == object && !cs.gone && cs.cloud.is_some()),
                    rec.row_of(pid),
                ) else {
                    continue;
                };
                wanted.push((c, row));
            }
        }
        let stale: Vec<usize> = (0..self.spatial.flat.len())
            .rev()
            .filter(|&li| {
                let f = &self.spatial.flat[li];
                f.view == vi
                    && f.from_records
                    && (Some(f.world) != k || !wanted.contains(&(f.cloud, f.row)))
            })
            .collect();
        for li in stale {
            self.remove_flat_layer(li);
        }
        let Some(k) = k else {
            return;
        };
        for (c, row) in wanted {
            if !self
                .spatial
                .flat
                .iter()
                .any(|f| f.view == vi && f.world == k && f.cloud == c)
            {
                self.add_flat_layer(vi, k, c, row, true, Arc::new(FlatSplatStats::default()));
            }
        }
    }

    /// Compose step 3 for flat view `vi`, its camera final: each of its clouds' layers sees the
    /// view's rectangle and scale, starts a refresh when stale, swaps in a finished one (damaging
    /// the view), and knows its image's device rectangle for the output pass.
    pub(crate) fn flat_splats_frame(&mut self, vi: u32, now: Ns) {
        self.effects_frame(vi, now);
        self.records_flat_sync(vi);
        if !self.spatial.flat.iter().any(|f| f.view == vi) {
            return;
        }
        let Some(view) = self.shell.views.get(vi as usize) else {
            return;
        };
        let (rect, ppu, o, rotated) = (
            view.world_rect(),
            view.px_per_unit(),
            view.output as usize,
            view.camera.rot != 0.0,
        );
        let viewport = [rect.x0, rect.y0, rect.x1, rect.y1];
        self.ensure_flat_gpu(vi);
        let (submitted, completed) = (self.serial, self.last_completed);
        let surfaces = &mut self.surfaces;
        self.spatial.retired_slots.retain(|&(s, slot)| {
            let keep = s > completed;
            if !keep {
                surfaces.release_slot(slot);
            }
            keep
        });
        let Spatial {
            worlds,
            flat,
            worker,
            ..
        } = &mut self.spatial;
        let mut damage = false;
        let mut drop_tex: Vec<u32> = Vec::new();
        let mut placed: Vec<(usize, [f32; 2])> = Vec::new();
        let mut gone: Vec<usize> = Vec::new();
        for (li, layer) in flat.iter_mut().enumerate().filter(|(_, f)| f.view == vi) {
            layer.retired.retain(|r| r.0 > completed);
            if layer.scale != ppu {
                layer.scale = ppu;
                layer.scale_since = now;
            }
            if let Some(r) = layer.refresh.as_mut()
                && let Some((serial, before)) = r.pending.take()
                && serial > submitted
            {
                r.next = before;
                r.done_at = None;
            }
            if layer
                .refresh
                .as_ref()
                .is_some_and(|r| r.done_at.is_some_and(|d| d <= submitted))
                && let Some(mut r) = layer.refresh.take()
                && let Some(image) = r.image.take()
            {
                if let Some((old, _, _)) = layer.front.take() {
                    drop_tex.push(old.tex);
                    layer.retired.push((submitted, Some(old), None));
                }
                layer.retired.push((submitted, None, r.draw.take()));
                let ns = now.saturating_sub(r.since);
                let s = &layer.stats;
                s.refreshes.fetch_add(1, Ordering::Relaxed);
                s.last_refresh_ns.store(ns, Ordering::Relaxed);
                s.max_refresh_ns.fetch_max(ns, Ordering::Relaxed);
                s.last_tile_frames.store(r.frames, Ordering::Relaxed);
                s.last_tiles
                    .store(r.offsets.len() as u64, Ordering::Relaxed);
                if splat_log() {
                    eprintln!(
                        "splats: flat view {vi}: a refresh of {} tiles in {} frames swapped in after {:.1} ms",
                        r.offsets.len(),
                        r.frames,
                        ns as f64 * 1e-6
                    );
                }
                layer.front = Some((image, r.region, r.wanted));
                damage = true;
                placed.push((li, layer.foot_half));
            }
            let Some(scene) = worlds.get_mut(layer.world) else {
                continue;
            };
            let Some(cloud) = scene.clouds.get(layer.cloud) else {
                continue;
            };
            let Some(pose) = scene
                .world
                .get(cloud.object)
                .filter(|ob| ob.kind == lince_world::world::ObjectKind::Splats)
                .map(|ob| ob.pose)
            else {
                gone.push(li);
                continue;
            };
            let Some(data) = cloud.cloud.clone() else {
                continue;
            };
            let root = data.chunk(data.root());
            let (c, r) = (
                pose.apply(root.centre()),
                (root.radius * pose.scale.abs().max_element()) as f64,
            );
            let foot = [c.x - r, c.y - r, c.x + r, c.y + r];
            let at = self
                .shell
                .placements
                .resolved
                .get(layer.row as usize)
                .map_or([c.x, c.y], |p| [p.pos[0], p.pos[1]]);
            let half = [
                (foot[0] - at[0]).abs().max((foot[2] - at[0]).abs()) as f32,
                (foot[1] - at[1]).abs().max((foot[3] - at[1]).abs()) as f32,
            ];
            if half != layer.foot_half && !placed.iter().any(|p| p.0 == li) {
                placed.push((li, half));
            } else if let Some(p) = placed.iter_mut().find(|p| p.0 == li) {
                p.1 = half;
            }
            let stale = match &layer.front {
                None => true,
                Some((_, r, s)) => {
                    (*s != ppu && now.saturating_sub(layer.scale_since) >= STEADY_NS)
                        || region(foot, viewport)
                            .is_some_and(|need| !inside(need_view(need, viewport), *r))
                }
            } || (layer.refine && cloud.residency.waiting() == 0);
            let busy = layer.refresh.is_some() || layer.in_flight.is_some();
            if !stale
                || busy
                || rotated
                || (now.saturating_sub(layer.scale_since) < STEADY_NS && layer.front.is_some())
            {
                continue;
            }
            let Some(reg) = region(foot, viewport) else {
                continue;
            };
            let (w, h) = (reg[2] - reg[0], reg[3] - reg[1]);
            let mut scale = ppu;
            if w * h * scale * scale > MAX_IMAGE_PX as f64 {
                scale = (MAX_IMAGE_PX as f64 / (w * h)).sqrt();
            }
            let size = [
                ((w * scale).ceil() as u32).max(1),
                ((h * scale).ceil() as u32).max(1),
            ];
            let Some(tx) = worker.as_ref().and_then(|w| w.tx.as_ref()) else {
                continue;
            };
            let n_chunks = data.header.n_chunks as usize;
            let slots: Vec<u32> = (0..n_chunks as u32)
                .map(|i| cloud.residency.slot(i).unwrap_or(NO_SLOT))
                .collect();
            layer.generation += 1;
            let job = SplatJob {
                view: vi,
                world: layer.world,
                cloud: layer.cloud,
                generation: layer.generation,
                data,
                pose,
                kind: JobKind::Flat {
                    region: reg,
                    size,
                    scale,
                },
                slots,
            };
            if tx.send(super::WorkerJob::Splat(job)).is_ok() {
                layer.in_flight = Some(layer.generation);
                layer.refine = false;
                layer.refresh = Some(Refresh {
                    region: reg,
                    wanted: ppu,
                    size,
                    since: now,
                    tiles: None,
                    offsets: Vec::new(),
                    next: 0,
                    image: None,
                    draw: None,
                    frames: 0,
                    done_at: None,
                    pending: None,
                });
            }
        }
        if let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx {
            for tex in drop_tex {
                vk.bindings.textures.drop_texture(tex, submitted);
            }
        }
        for (li, half) in placed {
            self.place_flat_layer(li, half);
        }
        for li in gone.into_iter().rev() {
            self.remove_flat_layer(li);
            damage = true;
        }
        if damage {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }

    /// Flat layer `li`'s row box becomes the cloud's footprint (half extents `half` about its
    /// centre), and its front image is named by its surface slot and drawn by one Surface prim over
    /// the image's region, in the row's frame (DW-11).
    fn place_flat_layer(&mut self, li: usize, half: [f32; 2]) {
        let Some(layer) = self.spatial.flat.get(li) else {
            return;
        };
        let row = layer.row;
        let i = row as usize;
        if i >= self.shell.placements.half_ext.len() {
            return;
        }
        if layer.foot_half != half {
            let pl = &mut self.shell.placements;
            pl.half_ext[i] = [half[0], half[1], 0.0];
            pl.refresh_bounds(row);
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
            let ws = self.shell.placements.workspace[i];
            self.shell.mark_placements_changed(ws);
        }
        let slot = match self.spatial.flat[li]
            .slot
            .or_else(|| self.surfaces.alloc_slot())
        {
            Some(s) => s,
            None => return,
        };
        let layer = &mut self.spatial.flat[li];
        layer.foot_half = half;
        layer.slot = Some(slot);
        let Some((image, region, _)) = layer.front.as_ref() else {
            return;
        };
        self.tables.surfaces.write(
            slot,
            SurfaceGpu::new(image.tex, 0, image.size, 1, SurfaceGpu::UV_IDENTITY),
        );
        let pose = self.shell.placements.resolved[i];
        let (origin, _, _) =
            crate::shell::placements::frame_of(&pose, self.shell.placements.half_ext[i]);
        let s = f64::from(pose.scale.max(1e-6));
        let local = [
            ((region[0] - origin[0]) / s) as f32,
            ((region[1] - origin[1]) / s) as f32,
            ((region[2] - region[0]) / s) as f32,
            ((region[3] - region[1]) / s) as f32,
        ];
        let prim = Prim::surface(
            Kind::Surface,
            local,
            slot,
            0xFFFF_FFFF,
            prim_flags::ROOT_DIRECT,
            row,
            0,
        );
        let range = match self.arena_alloc.alloc(1) {
            Some(range)
                if self
                    .arena
                    .write(range.block, range.first, std::slice::from_ref(&prim))
                    .is_ok() =>
            {
                range
            }
            Some(range) => {
                self.arena_alloc.free(range);
                ArenaRange::EMPTY
            }
            None => ArenaRange::EMPTY,
        };
        let layer = &mut self.spatial.flat[li];
        let old = std::mem::replace(&mut layer.prims, range);
        layer.prim_bounds = Rect::from_xywh(local[0], local[1], local[2], local[3]);
        if !old.is_empty() {
            self.retire_stage_range(old);
        }
        let ws = self.shell.placements.workspace[i];
        if let Some(view) = self
            .shell
            .views
            .get_mut(self.spatial.flat[li].view as usize)
        {
            view.list_dirty = true;
        }
        self.shell.mark_placements_changed(ws);
    }

    /// Removes flat layer `li` (its cloud went): its prim, slot and images retire past the frames
    /// that may read them, and its row draws as itself again.
    pub(super) fn remove_flat_layer(&mut self, li: usize) {
        if li >= self.spatial.flat.len() {
            return;
        }
        let mut layer = self.spatial.flat.remove(li);
        let serial = self.serial;
        if !layer.prims.is_empty() {
            self.retire_stage_range(layer.prims);
        }
        if let Some(slot) = layer.slot {
            self.tables.surfaces.write(slot, SurfaceGpu::default());
            self.spatial.retired_slots.push((serial, slot));
        }
        if let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx {
            let front = layer.front.as_ref().map(|f| f.0.tex);
            let refreshing = layer
                .refresh
                .as_ref()
                .and_then(|r| r.image.as_ref())
                .map(|i| i.tex);
            for tex in front.into_iter().chain(refreshing) {
                vk.bindings.textures.drop_texture(tex, serial);
            }
        }
        self.spatial.retired.push((
            serial,
            Box::new((
                layer.front.take(),
                layer
                    .refresh
                    .take()
                    .map(|mut r| (r.image.take(), r.draw.take())),
                std::mem::take(&mut layer.retired),
            )),
        ));
        if let Some(view) = self.shell.views.get_mut(layer.view as usize) {
            view.list_dirty = true;
        }
    }

    /// The GPU objects flat view `vi`'s layers need: the world's buffers and the clouds' (asked of
    /// the 3D worker as a spatial view asks them, DW-26), each refresh's image and order buffer once
    /// its tiles are known.
    fn ensure_flat_gpu(&mut self, vi: u32) {
        if !super::memory::worker_on() {
            self.make_queued_now();
        }
        let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx else {
            return;
        };
        let super::super::gfx::VulkanGfx {
            frames,
            bindings,
            pipelines,
            gpu,
        } = &mut **vk;
        let Some(world_pipelines) = pipelines.world.as_ref() else {
            return;
        };
        let staging = frames.staging_ring().buffer.handle;
        let (serial, now) = (self.serial, crate::time::now_ns());
        let Spatial {
            worlds,
            flat,
            retired,
            memory,
            ..
        } = &mut self.spatial;
        for layer in flat.iter_mut().filter(|f| f.view == vi) {
            let Some(scene) = worlds.get_mut(layer.world) else {
                continue;
            };
            if let Some((f, old)) = scene.settle_growth(serial) {
                retired.push((f, Box::new(old)));
            }
            scene.want_gpu(memory, false, now);
            let (Some(wb), Some(cloud)) = (scene.gpu.as_ref(), scene.clouds.get(layer.cloud))
            else {
                continue;
            };
            let Some(cb) = cloud.gpu.as_ref() else {
                continue;
            };
            let Some(r) = layer.refresh.as_mut() else {
                continue;
            };
            if r.draw.as_ref().is_some_and(|d| d.arrays != wb.arrays) {
                layer.retired.push((serial, None, r.draw.take()));
            }
            if r.tiles.is_some() && r.image.is_none() {
                r.image = FlatImageGpu::new(gpu, &mut bindings.textures, r.size[0], r.size[1]).ok();
            }
            if r.tiles.is_some() && r.draw.is_none() {
                let keys = r.offsets.last().copied().unwrap_or(0)
                    + r.tiles
                        .as_ref()
                        .and_then(|t| t.last())
                        .map_or(0, |t| t.order.len() as u32);
                r.draw = FlatDraw::new(gpu, world_pipelines, staging, wb, cb, keys.max(1)).ok();
            }
        }
    }

    /// A flat job's result: the refresh's tiles, if the chunks are still where it cut them.
    pub(crate) fn flat_result(
        &mut self,
        view: u32,
        world: usize,
        cloud: usize,
        generation: u64,
        result: FlatResult,
        slots: &[u32],
    ) {
        let Spatial { worlds, flat, .. } = &mut self.spatial;
        let Some(layer) = flat
            .iter_mut()
            .find(|f| f.view == view && f.world == world && f.cloud == cloud)
        else {
            return;
        };
        if layer.in_flight != Some(generation) {
            return;
        }
        layer.in_flight = None;
        let Some(c) = worlds.get_mut(world).and_then(|w| w.clouds.get_mut(cloud)) else {
            layer.refresh = None;
            return;
        };
        let intact = result.cut.iter().all(|&ch| {
            c.residency.slot(ch) == slots.get(ch as usize).copied().filter(|&s| s != NO_SLOT)
        });
        c.residency.request(&result.missing);
        layer.refine = !result.missing.is_empty();
        if !intact || layer.refresh.is_none() {
            layer.refresh = None;
            return;
        }
        if let Some(r) = layer.refresh.as_mut() {
            let mut offsets = Vec::with_capacity(result.tiles.len());
            let mut at = 0u32;
            for t in &result.tiles {
                offsets.push(at);
                at = at.saturating_add(t.order.len() as u32);
            }
            r.offsets = offsets;
            r.tiles = Some(result.tiles);
        }
        if let Some(o) = self
            .shell
            .views
            .get(view as usize)
            .map(|v| v.output as usize)
        {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }
}

/// The view-sized part of `need` that must lie inside an image's region before it is reused: the
/// cloud's part of the viewport itself (not the 25 % margin the refresh adds).
fn need_view(need: [f64; 4], viewport: [f64; 4]) -> [f64; 4] {
    [
        need[0].max(viewport[0]),
        need[1].max(viewport[1]),
        need[2].min(viewport[2]),
        need[3].min(viewport[3]),
    ]
}

/// What a frame with refresh tiles adds to the clock's lead (DW-6): half again the tiles' share,
/// for the estimate's error.
pub(super) const TILE_HINT_NS: u32 = (TILE_BUDGET_NS * 1.5) as u32;

/// Whether these views' flat layers have refresh tiles left to draw (`LINCE_STAGE_FLAT_HINT=off`:
/// never, for before-and-after runs).
pub(super) fn tiles_pending(spatial: &Spatial, views: &[u32]) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_FLAT_HINT").map_or(true, |v| v != "off"))
        && spatial.flat.iter().any(|f| {
            views.contains(&f.view)
                && f.refresh
                    .as_ref()
                    .is_some_and(|r| r.tiles.is_some() && r.done_at.is_none())
        })
}

/// Whether output `out`'s flat views need a frame: a refresh with tiles to draw or an image to swap
/// in; a cut to make again now that its chunks may land; or an image at another scale than the
/// view's, which a frame refreshes once the scale has been steady (only with GPU buffers).
pub(super) fn flat_wants_frame(spatial: &Spatial, views: &[u32]) -> bool {
    spatial.flat.iter().any(|f| {
        let gpu = spatial
            .worlds
            .get(f.world)
            .and_then(|w| w.clouds.get(f.cloud))
            .is_some_and(|c| c.gpu.is_some());
        views.contains(&f.view)
            && (f.refresh.as_ref().is_some_and(|r| r.tiles.is_some())
                || (gpu && (f.refine || f.front.as_ref().is_some_and(|i| i.2 != f.scale))))
    })
}

/// The Stage-encoded prims view `v` draws for placement `row` (its cloud's cached image, DW-11, in a
/// flat view; an effect's image, DW-28, in any view), for the draw list: a readable front image's
/// prim and its bounds in the row's frame.
pub(crate) fn flat_prims(spatial: &Spatial, v: u32, row: Row) -> Option<(ArenaRange, Rect)> {
    if let Some(p) = super::effect::effect_prims(spatial, v, row) {
        return Some(p);
    }
    let f = spatial.flat.iter().find(|f| f.view == v && f.row == row)?;
    f.front.as_ref().filter(|i| i.0.readable)?;
    (!f.prims.is_empty()).then_some((f.prims, f.prim_bounds))
}

/// Record step for flat view `v` (inside `record_world`): its clouds' chunks, then as many tiles
/// of each refresh as fit this frame's share, the last one leaving the image readable.
pub(super) fn record_flat(
    enc: &mut crate::gpu::FrameEncoder<'_>,
    spatial: &mut Spatial,
    v: u32,
) -> crate::gpu::GpuResult<()> {
    let frame = enc.serial();
    let Spatial { worlds, flat, .. } = spatial;
    for layer in flat.iter_mut().filter(|f| f.view == v) {
        let Some(scene) = worlds.get_mut(layer.world) else {
            continue;
        };
        super::record_world_data(enc, scene, frame, super::WORLD_UPLOAD_BYTES / 2)?;
        let Some(r) = layer.refresh.as_mut() else {
            continue;
        };
        let (Some(tiles), Some(image), Some(draw)) =
            (r.tiles.as_ref(), r.image.as_mut(), r.draw.as_ref())
        else {
            continue;
        };
        if r.done_at.is_some() || r.next >= tiles.len() {
            continue;
        }
        let Some(cloud) = scene.clouds.get(layer.cloud) else {
            continue;
        };
        if cloud.residency.waiting() > 0 {
            continue;
        }
        let before = r.next;
        let mut spent = 0.0;
        let mut batch: Vec<(usize, u32)> = Vec::new();
        while r.next < tiles.len() {
            let t = &tiles[r.next];
            let cost = t.order.len() as f64 * (NS_PER_KEY + PX_PER_KEY * NS_PER_PX)
                + (t.px[2] as f64 * t.px[3] as f64) * NS_PER_PX;
            if !batch.is_empty() && spent + cost > TILE_BUDGET_NS {
                break;
            }
            spent += cost;
            let first = r.offsets.get(r.next).copied().unwrap_or(0);
            let n = t.order.len() as u32;
            if n > 0 && first.checked_add(n).is_some_and(|end| end <= draw.capacity) {
                let src = enc.staging().push_pod(&t.order, 4)?;
                enc.copy_into(
                    &draw.order,
                    &[crate::gpu::CopyRegion {
                        src,
                        dst: first as u64 * 4,
                        len: n * 4,
                    }],
                )?;
            }
            batch.push((
                r.next,
                enc.staging()
                    .push_pod(std::slice::from_ref(&tile_view(t)), 256)?,
            ));
            r.next += 1;
        }
        let rec = enc.world_recorder()?;
        for (i, view_off) in batch {
            let t = &tiles[i];
            crate::gpu::world::flat::flat_tile(
                &rec,
                image,
                t.px,
                draw,
                view_off,
                r.offsets.get(i).copied().unwrap_or(0),
                t.order.len() as u32,
            );
        }
        r.frames += 1;
        r.pending = Some((frame, before));
        if r.next >= tiles.len() {
            crate::gpu::world::flat::flat_finish(&rec, image);
            r.done_at = Some(frame);
        }
    }
    Ok(())
}

/// The view block of one tile: its orthographic camera over its pixels (C9.5).
fn tile_view(t: &FlatTile) -> SplatViewGpu {
    let (cell, off) = t.camera.split();
    let [r, d, f] = t.camera.view_rows();
    let ppu = [
        t.px[2] as f32 / (2.0 * t.camera.half[0]).max(1e-6),
        t.px[3] as f32 / (2.0 * t.camera.half[1]).max(1e-6),
    ];
    SplatViewGpu {
        cell,
        flags: splat_view_flags::FLAT,
        off,
        near: 0.0,
        rel_to_clip: t.camera.rel_to_clip(),
        right: [r.x, r.y, r.z, 0.0],
        down: [d.x, d.y, d.z, 0.0],
        forward: [f.x, f.y, f.z, 0.0],
        focal: ppu,
        target_px: [t.px[2] as f32, t.px[3] as f32],
        depth_scale: [1.0, 1.0],
        alpha_min: 1.0 / 255.0,
        max_radius: 512.0,
    }
}
