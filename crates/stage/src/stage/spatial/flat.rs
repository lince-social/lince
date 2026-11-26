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
//! output pass: the image as one quad over its region, above the grid (DW-3: a backdrop)
//! ```

use super::{JobKind, NO_SLOT, SplatJob, Spatial, splat_log};
use crate::geom::{DRect, IRect};
use crate::gpu::world::flat::{FlatDraw, FlatImageGpu};
use crate::host::Host;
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

/// One cloud shown in one flat view.
pub(crate) struct FlatLayer {
    pub(crate) view: u32,
    pub(crate) world: usize,
    pub(crate) cloud: usize,
    /// The image on screen, its region, its scale; and its device rectangle this frame.
    front: Option<(FlatImageGpu, [f64; 4], f64)>,
    front_rect: Option<IRect>,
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

fn inside(inner: [f64; 4], outer: [f64; 4]) -> bool {
    inner[0] >= outer[0] && inner[1] >= outer[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

impl<H: Host> Stage<H> {
    /// Shows splat cloud `cloud` of world `world` in flat view `view` as a cached top-down image
    /// (C9.5). Its statistics, for measurements; `None` for an unknown cloud or a spatial view.
    pub fn show_splats_flat(&mut self, view: u32, world: usize, cloud: usize) -> Option<Arc<FlatSplatStats>> {
        if self.spatial.view(view).is_some() || self.spatial.worlds.get(world).is_none_or(|w| w.clouds.get(cloud).is_none()) {
            return None;
        }
        if let Some(f) = self.spatial.flat.iter().find(|f| f.view == view && f.world == world && f.cloud == cloud) {
            // Already shown (its images may be in flight: the layer stays).
            return Some(f.stats.clone());
        }
        let stats = Arc::new(FlatSplatStats::default());
        self.spatial.flat.push(FlatLayer { view, world, cloud, front: None, front_rect: None, refresh: None, scale: 0.0, scale_since: 0, in_flight: None, generation: 0, refine: false, retired: Vec::new(), stats: stats.clone() });
        if let Some(o) = self.shell.views.get(view as usize).map(|v| v.output as usize) {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
        Some(stats)
    }

    /// Compose step 3 for flat view `vi`, its camera final: each of its clouds' layers sees the
    /// view's rectangle and scale, starts a refresh when stale, swaps in a finished one (damaging
    /// the view), and knows its image's device rectangle for the output pass.
    pub(crate) fn flat_splats_frame(&mut self, vi: u32, now: Ns) {
        if !self.spatial.flat.iter().any(|f| f.view == vi) {
            return;
        }
        let Some(view) = self.shell.views.get(vi as usize) else {
            return;
        };
        let (rect, ppu, o, rotated) = (view.world_rect(), view.px_per_unit(), view.output as usize, view.camera.rot != 0.0);
        let viewport = [rect.x0, rect.y0, rect.x1, rect.y1];
        self.ensure_flat_gpu(vi);
        let (submitted, completed) = (self.serial, self.last_completed);
        let Spatial { worlds, flat, worker, .. } = &mut self.spatial;
        let mut damage = false;
        // Texture slots of images that left the screen: dropped below, at the last submitted frame.
        let mut drop_tex: Vec<u32> = Vec::new();
        for layer in flat.iter_mut().filter(|f| f.view == vi) {
            layer.retired.retain(|r| r.0 > completed);
            if layer.scale != ppu {
                layer.scale = ppu;
                layer.scale_since = now;
            }
            // What the last frame drew counts once it is known to be submitted.
            if let Some(r) = layer.refresh.as_mut()
                && let Some((serial, before)) = r.pending.take()
                && serial > submitted
            {
                r.next = before;
                r.done_at = None;
            }
            // A finished refresh swaps in.
            if layer.refresh.as_ref().is_some_and(|r| r.done_at.is_some_and(|d| d <= submitted))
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
                s.last_tiles.store(r.offsets.len() as u64, Ordering::Relaxed);
                if splat_log() {
                    eprintln!("splats: flat view {vi}: a refresh of {} tiles in {} frames swapped in after {:.1} ms", r.offsets.len(), r.frames, ns as f64 * 1e-6);
                }
                layer.front = Some((image, r.region, r.wanted));
                damage = true;
            }
            let Some(scene) = worlds.get_mut(layer.world) else {
                continue;
            };
            let Some(cloud) = scene.clouds.get(layer.cloud) else {
                continue;
            };
            let Some(pose) = scene.world.get(cloud.object).map(|ob| ob.pose) else {
                continue;
            };
            // The footprint: the root chunk's sphere (it bounds every splat's quad), on the canvas.
            let root = cloud.cloud.chunk(cloud.cloud.root());
            let (c, r) = (pose.apply(root.centre()), (root.radius * pose.scale.abs().max_element()) as f64);
            let foot = [c.x - r, c.y - r, c.x + r, c.y + r];
            layer.front_rect = match &layer.front {
                Some((_, r, _)) if !rotated => Some(view_device_rect(&self.shell.views[vi as usize], *r)),
                _ => None,
            };
            // Stale: no image; another scale, steady for a while; or the view left the region.
            let stale = match &layer.front {
                None => true,
                Some((_, r, s)) => (*s != ppu && now.saturating_sub(layer.scale_since) >= STEADY_NS) || region(foot, viewport).is_some_and(|need| !inside(need_view(need, viewport), *r)),
            } || (layer.refine && cloud.residency.waiting() == 0);
            let busy = layer.refresh.is_some() || layer.in_flight.is_some();
            if !stale || busy || rotated || (now.saturating_sub(layer.scale_since) < STEADY_NS && layer.front.is_some()) {
                continue;
            }
            let Some(reg) = region(foot, viewport) else {
                continue;
            };
            // The image: the region at the view's scale, at most MAX_IMAGE_PX (the scale lowered).
            let (w, h) = (reg[2] - reg[0], reg[3] - reg[1]);
            let mut scale = ppu;
            if w * h * scale * scale > MAX_IMAGE_PX as f64 {
                scale = (MAX_IMAGE_PX as f64 / (w * h)).sqrt();
            }
            let size = [((w * scale).ceil() as u32).max(1), ((h * scale).ceil() as u32).max(1)];
            let Some(tx) = worker.as_ref().and_then(|w| w.tx.as_ref()) else {
                continue;
            };
            let n_chunks = cloud.cloud.header.n_chunks as usize;
            let slots: Vec<u32> = (0..n_chunks as u32).map(|i| cloud.residency.slot(i).unwrap_or(NO_SLOT)).collect();
            layer.generation += 1;
            let job = SplatJob { view: vi, world: layer.world, cloud: layer.cloud, generation: layer.generation, data: cloud.cloud.clone(), pose, kind: JobKind::Flat { region: reg, size, scale }, slots };
            if tx.send(super::WorkerJob::Splat(job)).is_ok() {
                layer.in_flight = Some(layer.generation);
                layer.refine = false;
                layer.refresh = Some(Refresh { region: reg, wanted: ppu, size, since: now, tiles: None, offsets: Vec::new(), next: 0, image: None, draw: None, frames: 0, done_at: None, pending: None });
            }
        }
        if let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx {
            for tex in drop_tex {
                vk.bindings.textures.drop_texture(tex, submitted);
            }
        }
        if damage {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }

    /// The GPU objects flat view `vi`'s layers need: the world's buffers and the clouds' (as a
    /// spatial view makes them), each refresh's image and order buffer once its tiles are known.
    fn ensure_flat_gpu(&mut self, vi: u32) {
        let super::super::gfx::Gfx::Vulkan(vk) = &mut self.gfx else {
            return;
        };
        let super::super::gfx::VulkanGfx { frames, bindings, pipelines, gpu } = &mut **vk;
        let Some(world_pipelines) = pipelines.world.as_ref() else {
            return;
        };
        let staging = frames.staging_ring().buffer.handle;
        let Spatial { worlds, flat, .. } = &mut self.spatial;
        for layer in flat.iter_mut().filter(|f| f.view == vi) {
            let Some(scene) = worlds.get_mut(layer.world) else {
                continue;
            };
            scene.ensure_gpu(gpu, world_pipelines, staging, bindings.textures.empty_view());
            let (Some(wb), Some(cloud)) = (scene.gpu.as_ref(), scene.clouds.get(layer.cloud)) else {
                continue;
            };
            let Some(cb) = cloud.gpu.as_ref() else {
                continue;
            };
            let Some(r) = layer.refresh.as_mut() else {
                continue;
            };
            if r.tiles.is_some() && r.image.is_none() {
                r.image = FlatImageGpu::new(gpu, &mut bindings.textures, r.size[0], r.size[1]).ok();
            }
            if r.tiles.is_some() && r.draw.is_none() {
                let keys = r.offsets.last().copied().unwrap_or(0) + r.tiles.as_ref().and_then(|t| t.last()).map_or(0, |t| t.order.len() as u32);
                r.draw = FlatDraw::new(gpu, world_pipelines, staging, wb, cb, keys.max(1)).ok();
            }
        }
    }

    /// A flat job's result: the refresh's tiles, if the chunks are still where it cut them.
    pub(crate) fn flat_result(&mut self, view: u32, world: usize, cloud: usize, generation: u64, result: FlatResult, slots: &[u32]) {
        let Spatial { worlds, flat, .. } = &mut self.spatial;
        let Some(layer) = flat.iter_mut().find(|f| f.view == view && f.world == world && f.cloud == cloud) else {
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
        let intact = result.cut.iter().all(|&ch| c.residency.slot(ch) == slots.get(ch as usize).copied().filter(|&s| s != NO_SLOT));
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
        // Frames draw the tiles: the view composes (its region is damaged when the image swaps).
        if let Some(o) = self.shell.views.get(view as usize).map(|v| v.output as usize) {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }
}

/// The view-sized part of `need` that must lie inside an image's region before it is reused: the
/// cloud's part of the viewport itself (not the 25 % margin the refresh adds).
fn need_view(need: [f64; 4], viewport: [f64; 4]) -> [f64; 4] {
    [need[0].max(viewport[0]), need[1].max(viewport[1]), need[2].min(viewport[2]), need[3].min(viewport[3])]
}

fn view_device_rect(v: &crate::shell::view::View, r: [f64; 4]) -> IRect {
    v.device_rect(&DRect { x0: r[0], y0: r[1], x1: r[2], y1: r[3] }, 0)
}

/// What a frame with refresh tiles adds to the clock's lead (DW-6): half again the tiles' share,
/// for the estimate's error.
pub(super) const TILE_HINT_NS: u32 = (TILE_BUDGET_NS * 1.5) as u32;

/// Whether these views' flat layers have refresh tiles left to draw (`LINCE_STAGE_FLAT_HINT=off`:
/// never, for before-and-after runs).
pub(super) fn tiles_pending(spatial: &Spatial, views: &[u32]) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_FLAT_HINT").map_or(true, |v| v != "off")) && spatial.flat.iter().any(|f| views.contains(&f.view) && f.refresh.as_ref().is_some_and(|r| r.tiles.is_some() && r.done_at.is_none()))
}

/// Whether output `out`'s flat views need a frame: a refresh with tiles to draw or an image to swap
/// in; a cut to make again now that its chunks may land; or an image at another scale than the
/// view's, which a frame refreshes once the scale has been steady (only with GPU buffers).
pub(super) fn flat_wants_frame(spatial: &Spatial, views: &[u32]) -> bool {
    spatial.flat.iter().any(|f| {
        let gpu = spatial.worlds.get(f.world).and_then(|w| w.clouds.get(f.cloud)).is_some_and(|c| c.gpu.is_some());
        views.contains(&f.view) && (f.refresh.as_ref().is_some_and(|r| r.tiles.is_some()) || (gpu && (f.refine || f.front.as_ref().is_some_and(|i| i.2 != f.scale))))
    })
}

/// The cached images flat view `v` draws over the grid, each as (texture, scissor inside `clip`,
/// the image's device rectangle).
pub(crate) fn flat_splat_blits(spatial: &Spatial, v: u32, clip: IRect) -> Vec<(u32, IRect, IRect)> {
    spatial
        .flat
        .iter()
        .filter(|f| f.view == v)
        .filter_map(|f| {
            let (img, _, _) = f.front.as_ref().filter(|i| i.0.readable)?;
            let rect = f.front_rect?;
            let scissor = rect.intersect(&clip);
            (!scissor.is_empty()).then_some((img.tex, scissor, rect))
        })
        .collect()
}

/// Record step for flat view `v` (inside `record_world`): its clouds' chunks, then as many tiles
/// of each refresh as fit this frame's share, the last one leaving the image readable.
pub(super) fn record_flat(enc: &mut crate::gpu::FrameEncoder<'_>, spatial: &mut Spatial, v: u32) -> crate::gpu::GpuResult<()> {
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
        let (Some(tiles), Some(image), Some(draw)) = (r.tiles.as_ref(), r.image.as_mut(), r.draw.as_ref()) else {
            continue;
        };
        if r.done_at.is_some() || r.next >= tiles.len() {
            continue;
        }
        let Some(cloud) = scene.clouds.get(layer.cloud) else {
            continue;
        };
        if cloud.residency.waiting() > 0 {
            // The cut's chunks are still on their way.
            continue;
        }
        // This frame's tiles: within the share, at least one.
        let before = r.next;
        let mut spent = 0.0;
        let mut batch: Vec<(usize, u32)> = Vec::new();
        while r.next < tiles.len() {
            let t = &tiles[r.next];
            let cost = t.order.len() as f64 * (NS_PER_KEY + PX_PER_KEY * NS_PER_PX) + (t.px[2] as f64 * t.px[3] as f64) * NS_PER_PX;
            if !batch.is_empty() && spent + cost > TILE_BUDGET_NS {
                break;
            }
            spent += cost;
            let first = r.offsets.get(r.next).copied().unwrap_or(0);
            let n = t.order.len() as u32;
            if n > 0 && first.checked_add(n).is_some_and(|end| end <= draw.capacity) {
                let src = enc.staging().push_pod(&t.order, 4)?;
                enc.copy_into(&draw.order, &[crate::gpu::CopyRegion { src, dst: first as u64 * 4, len: n * 4 }])?;
            }
            batch.push((r.next, enc.staging().push_pod(std::slice::from_ref(&tile_view(t)), 256)?));
            r.next += 1;
        }
        let rec = enc.world_recorder()?;
        for (i, view_off) in batch {
            let t = &tiles[i];
            crate::gpu::world::flat::flat_tile(&rec, image, t.px, draw, view_off, r.offsets.get(i).copied().unwrap_or(0), t.order.len() as u32);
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
    let ppu = [t.px[2] as f32 / (2.0 * t.camera.half[0]).max(1e-6), t.px[3] as f32 / (2.0 * t.camera.half[1]).max(1e-6)];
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
