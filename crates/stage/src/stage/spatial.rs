//! Spatial views (design: `04c` C9.1–C9.3, C10; `04d` §2; `05g` §10–12; this crate's DR-12–DR-15).
//!
//! A view becomes spatial when a world is attached to it: its camera is a perspective camera of
//! the World workstream's (`lince_world::camera::Camera`), its placements are faces in 3D, and
//! behind them lies the world layer, drawn in the same frame at the camera latched for it.
//!
//! ```text
//! compose, per spatial view:
//!   camera latched (a scripted path, or a camera the Program set)      moving: full damage
//!   world list: cull, detail per tier, triangles per tier              ≈ 5 µs for H2
//!   governor: the best tier whose predicted GPU time fits 60 % of the period
//!   faces: frustum test, far → near, levels by projected size, Demand
//!   layer stale (camera, world serials, tier)? → copies, opaque pass at scale s
//!   output pass: WorldBlit · faces through the spatial ubershader · (OverBlit)
//! after the frame: kappa ← measured / predicted; one tier down if over, up after 30 under
//! rest: 150 ms still and the layer drawn below the best tier that fits → one refinement frame
//! ```

use super::{OutputState, Stage};
use crate::gpu::world::{WorldBuffers, WorldLayerGpu};
use crate::host::Host;
use crate::scene::types::{NONE, ViewGpu, view_flags};
use crate::shell::placements::{ContentRef, Row};
use crate::shell::view::{Lod, VisRow};
use crate::time::Ns;
use lince_wire::UiEvent;
use lince_world::camera::Camera;
use lince_world::cull;
use lince_world::fixture::FlyPath;
use lince_world::gpu::DrawIndexed;
use crate::scene::statics::StaticSet;
use lince_world::collide::Colliders;
use lince_world::mesh::Meshes;
use lince_world::world::{Serials, ViewParams, World};
use std::sync::Arc;

/// The spatial tiers of C9.3: (world scale `s`, splat budget factor, `over` scale, shadow taps,
/// lights per object).
pub const SPATIAL_TIERS: [(f32, f32, f32, u32, u32); 5] = [(1.00, 1.00, 0.5, 4, 4), (0.85, 0.80, 0.5, 1, 4), (0.70, 0.60, 0.5, 1, 3), (0.60, 0.45, 0.35, 1, 2), (0.50, 0.30, 0.35, 0, 2)];

/// Unit costs of `04` §5, in ns per unit: U10 triangles (150,000 per ms), U9 lit world fragments
/// (0.7 Gpx/s with one shadow tap, 0.5 with four), U5 blits (2.5 Gpx/s).
const NS_PER_TRIANGLE: f64 = 1.0e6 / 150_000.0;
const NS_PER_FRAGMENT_1TAP: f64 = 1.0 / 0.7;
const NS_PER_FRAGMENT_4TAP: f64 = 1.0 / 0.5;
const NS_PER_BLIT_PX: f64 = 1.0 / 2.5;
/// A camera unchanged for this long is at rest (C6.4, C9.3).
const REST_NS: Ns = 150_000_000;

/// The governor of spatial frames (C9.3): a tier chosen before recording from a cost model that
/// measured GPU time corrects.
#[derive(Clone, Debug)]
pub struct SpatialGovernor {
    /// 0.60 × period × share.
    pub target_ns: f64,
    /// The tier the reactive rule allows at best (measured overruns push it down).
    pub floor: u8,
    pub kappa: f64,
    under: u16,
    /// Frames submitted and not yet measured: (serial, predicted ns).
    pending: Vec<(u64, f64)>,
}

impl SpatialGovernor {
    pub fn new(period_ns: u64) -> SpatialGovernor {
        SpatialGovernor { target_ns: 0.6 * period_ns as f64, floor: 0, kappa: 1.0, under: 0, pending: Vec::new() }
    }

    /// Predicted GPU time of `tier` (C9.3 `predict`): triangles, lit fill at the tier's scale
    /// (overdraw from the visible spheres' coverage), the composition of the view.
    pub fn predict(&self, tier: usize, triangles: &[u64; 5], view_px: f64, overdraw: f64) -> f64 {
        let (s, _, _, taps, _) = SPATIAL_TIERS[tier];
        let fill = if taps >= 4 { NS_PER_FRAGMENT_4TAP } else { NS_PER_FRAGMENT_1TAP };
        let s2 = (s * s) as f64;
        self.kappa * (triangles[tier] as f64 * NS_PER_TRIANGLE + view_px * s2 * overdraw * fill + view_px * NS_PER_BLIT_PX)
    }

    /// The best tier whose prediction fits the target, no better than the reactive floor unless
    /// `rest` (a refinement frame takes the best that fits).
    pub fn choose(&self, triangles: &[u64; 5], view_px: f64, overdraw: f64, rest: bool) -> usize {
        let first = if rest { 0 } else { self.floor as usize };
        (first..SPATIAL_TIERS.len()).find(|&t| self.predict(t, triangles, view_px, overdraw) <= self.target_ns).unwrap_or(SPATIAL_TIERS.len() - 1)
    }

    pub fn submitted(&mut self, serial: u64, predicted: f64) {
        self.pending.push((serial, predicted));
        if self.pending.len() > 16 {
            self.pending.remove(0);
        }
    }

    /// A frame's measured GPU time (timestamp queries, C9.3 "after the frame").
    pub fn observe(&mut self, serial: u64, measured_ns: f64) {
        let Some(k) = self.pending.iter().position(|p| p.0 == serial) else {
            return;
        };
        let (_, predicted) = self.pending.remove(k);
        if predicted > 0.0 {
            self.kappa = (0.8 * self.kappa + 0.2 * self.kappa * measured_ns / predicted).clamp(0.05, 20.0);
        }
        if measured_ns > 1.3 * self.target_ns {
            self.floor = (self.floor + 2).min(4);
            self.under = 0;
        } else if measured_ns > self.target_ns {
            self.floor = (self.floor + 1).min(4);
            self.under = 0;
        } else if measured_ns < 0.7 * self.target_ns {
            self.under += 1;
            if self.under >= 30 {
                self.floor = self.floor.saturating_sub(1);
                self.under = 0;
            }
        } else {
            self.under = 0;
        }
    }
}

/// A world the Stage draws: the World workstream's model and meshes, and their GPU buffers.
pub struct WorldScene {
    pub world: World,
    pub meshes: Meshes,
    pub(crate) gpu: Option<WorldBuffers>,
    scratch: cull::Scratch,
    pub(crate) culled: cull::Culled,
    pub(crate) cmds: Vec<DrawIndexed>,
    /// Counts the frames that handed mesh data to the GPU. A mesh is drawn from the frame after
    /// its last range was handed over (the cull runs before the frame's uploads), so a layer drawn
    /// at an older count may lack it.
    pub(crate) uploads: u64,
    /// The camera's snapshot of the world's static geometry, as its owner last replaced it.
    pub colliders: Option<Arc<Colliders>>,
    /// The statics each Dynamics world showing this World holds: (workspace, set).
    pub(crate) statics: Vec<(u8, StaticSet)>,
}

impl std::fmt::Debug for WorldScene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldScene").field("objects", &self.world.len()).finish_non_exhaustive()
    }
}

/// One spatial view.
pub struct SpatialView {
    pub view: u32,
    pub world: usize,
    pub camera: Camera,
    /// A scripted camera (the proof's H2 fly-through), started at this time.
    pub path: Option<(FlyPath, Ns)>,
    pub(crate) layer: Option<WorldLayerGpu>,
    /// What the layer shows: the camera, the tier, the world's serials, its uploads count.
    /// `None`: nothing yet.
    pub(crate) layer_shows: Option<(Camera, usize, Serials, u64)>,
    /// The world's uploads count the cull of this frame saw.
    pub(crate) culled_uploads: u64,
    /// The tier this frame draws at, and whether its layer must be drawn.
    pub(crate) tier: usize,
    pub(crate) redraw_layer: bool,
    pub governor: SpatialGovernor,
    pub(crate) last_move: Ns,
    /// The prediction of this frame, for the governor once it is measured.
    pub(crate) predicted: f64,
}

impl std::fmt::Debug for SpatialView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpatialView").field("view", &self.view).field("world", &self.world).field("tier", &self.tier).finish_non_exhaustive()
    }
}

/// The Stage's worlds and spatial views.
#[derive(Debug, Default)]
pub(crate) struct Spatial {
    pub(crate) worlds: Vec<WorldScene>,
    pub(crate) views: Vec<SpatialView>,
}

impl Spatial {
    pub(crate) fn view(&self, v: u32) -> Option<&SpatialView> {
        self.views.iter().find(|s| s.view == v)
    }

    pub(crate) fn view_mut(&mut self, v: u32) -> Option<&mut SpatialView> {
        self.views.iter_mut().find(|s| s.view == v)
    }

    /// Whether view `v` is spatial and its camera moves (a path is playing, or it moved within
    /// the rest time): its output composes every vblank.
    pub(crate) fn moving(&self, v: u32, now: Ns) -> bool {
        self.view(v).is_some_and(|s| s.path.is_some() || now.saturating_sub(s.last_move) < REST_NS)
    }
}

/// `true` when two cameras would draw the same picture.
fn same_camera(a: &Camera, b: &Camera) -> bool {
    a == b
}

impl<H: Host> Stage<H> {
    /// Adds a world the Stage can draw (the World workstream's model and meshes); its index.
    pub fn add_world(&mut self, world: World, meshes: Meshes) -> usize {
        self.spatial.worlds.push(WorldScene { world, meshes, gpu: None, scratch: Default::default(), culled: Default::default(), cmds: Vec::new(), uploads: 0, colliders: None, statics: Vec::new() });
        self.spatial.worlds.len() - 1
    }

    /// The colliders of world `world` (`lince_world::collide::Colliders`: the camera's snapshot of
    /// its static geometry), which its owner replaces, with a new `version`, whenever that geometry
    /// changes. A new version brings the Dynamics world of every workspace a spatial view shows it
    /// in to the World's statics (`scene::statics`): only what changed is sent.
    pub fn set_colliders(&mut self, world: usize, colliders: Arc<Colliders>) {
        let Some(scene) = self.spatial.worlds.get_mut(world) else {
            return;
        };
        scene.colliders = Some(colliders);
        self.sync_statics(world);
    }

    /// Brings the Dynamics worlds that show World `k` (the workspaces of its spatial views) to its
    /// statics, each once per colliders' version (the first time whatever the version): what
    /// appeared or changed is sent, what went is removed. Never per frame.
    fn sync_statics(&mut self, k: usize) {
        let mut shown: [Option<u8>; 8] = [None; 8];
        let mut n = 0;
        for sv in self.spatial.views.iter().filter(|s| s.world == k) {
            let Some(ws) = self.shell.views.get(sv.view as usize).map(|v| v.workspace) else {
                continue;
            };
            if n < shown.len() && !shown[..n].contains(&Some(ws)) {
                shown[n] = Some(ws);
                n += 1;
            }
        }
        for ws in shown[..n].iter().flatten().copied() {
            // Dynamics drops what is sent to a world it does not have.
            self.ensure_world(ws);
            let Some(scene) = self.spatial.worlds.get_mut(k) else {
                return;
            };
            // Before its owner gave any colliders: a version of its own, so the first ones re-check.
            let version = scene.colliders.as_ref().map_or(u64::MAX, |c| c.version);
            let at = match scene.statics.iter().position(|(w, _)| *w == ws) {
                Some(at) => at,
                None => {
                    scene.statics.push((ws, StaticSet::default()));
                    scene.statics.len() - 1
                }
            };
            let WorldScene { world, meshes, statics, .. } = scene;
            let set = &mut statics[at].1;
            if set.version == Some(version) {
                continue;
            }
            let tx = &mut self.links.dyn_cmd;
            set.sync(lince_wire::WorldId::from(ws), world, meshes, &mut |cmd| tx.send(cmd));
            set.version = Some(version);
        }
    }

    /// Makes view `view` spatial: it shows world `world` through `camera`, its placements as faces
    /// in 3D (C9).
    pub fn set_spatial(&mut self, view: u32, world: usize, camera: Camera) {
        let Some(v) = self.shell.views.get(view as usize) else {
            return;
        };
        let period = self.outputs[v.output as usize].desc.period_ns;
        let o = v.output as usize;
        self.spatial.views.retain(|s| s.view != view);
        self.spatial.views.push(SpatialView {
            view,
            world,
            camera,
            path: None,
            layer: None,
            layer_shows: None,
            culled_uploads: 0,
            tier: 0,
            redraw_layer: true,
            governor: SpatialGovernor::new(period),
            last_move: 0,
            predicted: 0.0,
        });
        self.shell.views[view as usize].list_dirty = true;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
        // Its workspace's Dynamics world gets the World's static colliders, once.
        self.sync_statics(world);
    }

    /// The camera of a spatial view (a camera the Program or the input integrated).
    pub fn set_spatial_camera(&mut self, view: u32, camera: Camera) {
        let now = crate::time::now_ns();
        if let Some(s) = self.spatial.view_mut(view)
            && !same_camera(&s.camera, &camera)
        {
            s.camera = camera;
            s.last_move = now;
        }
        if let Some(v) = self.shell.views.get(view as usize) {
            let o = v.output as usize;
            self.outputs[o].dirty = true;
        }
    }

    /// Plays a scripted camera path on a spatial view, looping, from now.
    pub fn fly(&mut self, view: u32, path: Option<FlyPath>) {
        self.fly_from(view, path, 0.0);
    }

    /// As [`Stage::fly`], from `start_s` seconds into the path.
    pub fn fly_from(&mut self, view: u32, path: Option<FlyPath>, start_s: f64) {
        let now = crate::time::now_ns();
        let t0 = now.saturating_sub((start_s.max(0.0) * 1e9) as u64);
        if let Some(s) = self.spatial.view_mut(view) {
            s.path = path.map(|p| (p, t0));
            s.last_move = now;
        }
        if let Some(v) = self.shell.views.get(view as usize) {
            let o = v.output as usize;
            self.outputs[o].dirty = true;
        }
    }

    /// The GPU objects of spatial view `k` (its index among the spatial views): its world's
    /// buffers and its layer, made on first use. Nothing on the null backend; after a device error
    /// the view draws no world this frame and tries again the next.
    fn ensure_world_gpu(&mut self, k: usize, target: crate::geom::IRect) {
        let super::gfx::Gfx::Vulkan(vk) = &mut self.gfx else {
            return;
        };
        let super::gfx::VulkanGfx { frames, bindings, pipelines, gpu } = &mut **vk;
        let Spatial { worlds, views } = &mut self.spatial;
        let sv = &mut views[k];
        let Some(scene) = worlds.get_mut(sv.world) else {
            return;
        };
        if scene.gpu.is_none()
            && let Some(world_pipelines) = pipelines.world.as_ref()
        {
            let m = &scene.meshes;
            let cap = |n: usize| (n as u64 * 3 / 2).max(1024);
            scene.gpu = WorldBuffers::new(gpu, world_pipelines, frames.staging_ring().buffer.handle, bindings.textures.empty_view(), cap(m.vertices.len()), cap(m.indices.len()), cap(scene.world.objects.len()), cap(scene.world.materials.len())).ok();
        }
        if sv.layer.is_none() {
            sv.layer = WorldLayerGpu::new(gpu, &mut bindings.textures, target.width() as u32, target.height() as u32).ok();
            sv.layer_shows = None;
        }
    }

    /// Whether view `v` is spatial.
    pub fn is_spatial(&self, v: u32) -> bool {
        self.spatial.view(v).is_some()
    }

    /// Compose steps 3–8 for spatial view `vi`: the camera, the world list, the governor's tier,
    /// the faces and their levels, the view uniform. Damages the output while the camera moves.
    pub(super) fn spatial_frame(&mut self, o: usize, vi: u32, t_present: Ns, now: Ns) -> Option<(ViewGpu, crate::geom::IRect)> {
        let (target, output, workspace, px_per_logical, label_ctx) = {
            let v = self.shell.views.get(vi as usize)?;
            (v.target, v.output as usize, v.workspace, v.px_per_logical, v.label_ctx)
        };
        let k = self.spatial.views.iter().position(|s| s.view == vi)?;
        // The camera latched for this frame (C9.2: as late as anything else).
        {
            let sv = &mut self.spatial.views[k];
            if let Some((path, t0)) = &sv.path {
                let t = (t_present.saturating_sub(*t0) as f64 * 1e-9) as f32;
                let t = t % path.duration().max(1e-3);
                let cam = path.camera(t, sv.camera.fov_y, target.width() as f32 / target.height().max(1) as f32);
                if !same_camera(&cam, &sv.camera) {
                    sv.camera = cam;
                    sv.last_move = now;
                }
            }
        }
        // The world's buffers and this view's layer, on first use: before the view's uniform names
        // the layer's depth.
        self.ensure_world_gpu(k, target);
        let moving = self.spatial.moving(vi, now);
        let resting = !moving;
        let (cam, world_i) = (self.spatial.views[k].camera, self.spatial.views[k].world);
        // The world list, every tier at once; the governor picks.
        let view_px = target.width() as f64 * target.height() as f64;
        let scene = self.spatial.worlds.get_mut(world_i)?;
        cull::cull_view(&scene.world, &scene.meshes, &cam, target.height() as f32, &mut scene.scratch, &mut scene.culled);
        let triangles = scene.culled.triangles;
        let overdraw = (scene.culled.covered_px / view_px.max(1.0)).clamp(1.0, 4.0);
        let serials = scene.world.serials;
        let uploads = scene.uploads;
        let sv = &mut self.spatial.views[k];
        sv.culled_uploads = uploads;
        let best = sv.governor.choose(&triangles, view_px, overdraw, false);
        let tier = if resting {
            // Rest refinement (C9.3): the best tier that fits, if the layer shows worse.
            let refined = sv.governor.choose(&triangles, view_px, overdraw, true);
            match sv.layer_shows {
                Some((c, t, _, _)) if same_camera(&c, &cam) && t <= refined => t,
                _ => refined,
            }
        } else {
            best
        };
        sv.tier = tier;
        sv.predicted = sv.governor.predict(tier, &triangles, view_px, overdraw);
        sv.redraw_layer = match sv.layer_shows {
            Some((c, t, s, u)) => !same_camera(&c, &cam) || t != tier || s != serials || u != uploads || sv.layer.as_ref().is_none_or(|l| !l.ready),
            None => true,
        };
        let redraw = sv.redraw_layer;
        let scale = SPATIAL_TIERS[tier].0;
        // The faces: frustum test, far → near, levels by projected size (C3 thresholds).
        self.spatial_faces(vi, workspace, &cam, target, px_per_logical);
        if redraw {
            self.outputs[output].damage.add_full();
        }
        let (cell, off) = cam.split();
        let sv = &self.spatial.views[k];
        let mut flags = view_flags::SPATIAL;
        if moving {
            flags |= view_flags::MOVING;
        }
        let focal = cam.focal_px(target.height() as f32);
        let mut gpu = ViewGpu {
            cell,
            flags,
            off,
            time: (t_present % 3_600_000_000_000) as f32 * 1e-9,
            rel_to_clip: cam.rel_to_clip(),
            viewport: [target.x0 as f32, target.y0 as f32, target.width() as f32, target.height() as f32],
            px_per_unit: focal / 1000.0,
            px_per_logical,
            exact_ctx: NONE,
            depth_tex: sv.layer.as_ref().map_or(0, |l| l.tex_depth),
            root_base: 0,
            label_ctx,
            text_mode: 0,
            _reserved: [0; 29],
        };
        gpu.set_world_scale(scale);
        let _ = o;
        Some((gpu, target))
    }

    /// The faces of a spatial view: every member of its workspace whose bounding sphere meets the
    /// frustum, far to near (C9.2), at the level its projected size gives (C3); Demand for what
    /// changed; the draw list rebuilt when the set or a level changed.
    fn spatial_faces(&mut self, vi: u32, workspace: u8, cam: &Camera, target: crate::geom::IRect, px_per_logical: f32) {
        let frustum = cam.frustum();
        let focal = cam.focal_px(target.height() as f32) as f64;
        let rows: Vec<Row> = self.shell.workspaces.get(workspace as usize).map(|w| w.z_list.clone()).unwrap_or_default();
        let pl = &self.shell.placements;
        let mut vis: Vec<(f64, VisRow)> = Vec::with_capacity(rows.len());
        let (cpos, fwd) = (cam.pos, cam.forward());
        for &r in &rows {
            let i = r as usize;
            if pl.flags[i] & crate::shell::placements::pl_flags::HIDDEN != 0 {
                continue;
            }
            let p = pl.resolved[i].pos;
            let h = pl.half_ext[i];
            let radius = ((h[0] * h[0] + h[1] * h[1]).sqrt() * pl.resolved[i].scale) as f64;
            let rel = [p[0] - cpos.x, p[1] - cpos.y, p[2] - cpos.z];
            if !frustum.sphere(lince_world::math::Vec3::new(rel[0] as f32, rel[1] as f32, rel[2] as f32), radius as f32) {
                continue;
            }
            let depth = rel[0] * fwd.x as f64 + rel[1] * fwd.y as f64 + rel[2] * fwd.z as f64;
            // Projected size in logical px of the box's smaller side, at its centre's depth.
            let side = 2.0 * (h[0].min(h[1]) * pl.resolved[i].scale) as f64 * focal / depth.max(1.0) / px_per_logical as f64;
            let lod = if side < 14.0 { Lod::Proxy } else if side < 60.0 { Lod::Summary } else { Lod::Live };
            vis.push((depth, VisRow { row: r, lod, occluded: false }));
        }
        vis.sort_by(|a, b| b.0.total_cmp(&a.0));
        let visible: Vec<VisRow> = vis.into_iter().map(|(_, v)| v).collect();
        let view = &mut self.shell.views[vi as usize];
        let changed = view.visible.len() != visible.len() || view.visible.iter().zip(&visible).any(|(a, b)| a.row != b.row || a.lod != b.lod);
        if !changed {
            return;
        }
        // Demand: the level over the views that show each row (W4), here this view's.
        for v in &visible {
            let slot = v.row as usize;
            if self.row_demand.len() <= slot {
                self.row_demand.resize(slot + 1, 0);
            }
            let level = v.lod;
            if self.row_demand[slot] != level as u8
                && let ContentRef::Native(item) = self.shell.placements.content[slot]
            {
                self.row_demand[slot] = level as u8;
                self.links.ui_tx.send(UiEvent::Demand { item, level, scale: 1.0, moving: false });
                self.counters.demand_events += 1;
            }
        }
        let view = &mut self.shell.views[vi as usize];
        view.visible = visible;
        view.list_dirty = true;
    }

    /// A spatial frame of output `o` was measured: its GPU time corrects the governor.
    pub(crate) fn spatial_observe(&mut self, o: usize, serial: u64, total_ns: u32) {
        for vi in self.outputs[o].views.clone() {
            if let Some(sv) = self.spatial.view_mut(vi) {
                sv.governor.observe(serial, total_ns as f64);
            }
        }
    }
}

/// Bytes of mesh uploads one frame copies at most (`lince_world::mesh::Meshes::take_uploads`).
pub const WORLD_UPLOAD_BYTES: u64 = 4 << 20;

/// The colour layer of spatial view `v` for WorldBlit: its texture and its scale.
pub(super) fn layer_blit(spatial: &Spatial, v: u32) -> Option<(u32, f32)> {
    let sv = spatial.view(v)?;
    let layer = sv.layer.as_ref().filter(|l| l.ready)?;
    Some((layer.tex_colour, SPATIAL_TIERS[sv.tier].0))
}

/// Compose step 10 for spatial view `v`, before the output pass: the world's staged copies (its
/// tables and its mesh uploads, G3) and, when the layer is stale, its opaque pass at the tier's
/// scale (C9.2).
pub(super) fn record_world(enc: &mut crate::gpu::FrameEncoder<'_>, spatial: &mut Spatial, v: u32, target: crate::geom::IRect) -> crate::gpu::GpuResult<()> {
    use crate::scene::table::StagingSink;
    let Some(sv) = spatial.views.iter_mut().find(|s| s.view == v) else {
        return Ok(());
    };
    let Some(scene) = spatial.worlds.get_mut(sv.world) else {
        return Ok(());
    };
    let Some(wb) = scene.gpu.as_mut() else {
        return Ok(());
    };
    let mut regions = Vec::new();
    for (range, bytes) in scene.world.objects.take_dirty() {
        let src = enc.staging().push_bytes(bytes, 16)?;
        regions.push(crate::gpu::CopyRegion { src, dst: range.start as u64 * size_of::<lince_world::gpu::ObjectGpu>() as u64, len: bytes.len() as u32 });
    }
    enc.copy_into(&wb.objects, &regions)?;
    regions.clear();
    for (range, bytes) in scene.world.materials.take_dirty() {
        let src = enc.staging().push_bytes(bytes, 16)?;
        regions.push(crate::gpu::CopyRegion { src, dst: range.start as u64 * size_of::<lince_world::gpu::MaterialGpu>() as u64, len: bytes.len() as u32 });
    }
    enc.copy_into(&wb.materials, &regions)?;
    let ups = scene.meshes.take_uploads(WORLD_UPLOAD_BYTES as usize);
    if !ups.is_empty() {
        scene.uploads += 1;
    }
    for up in ups {
        let (bytes, dst, stride) = match up.buffer {
            lince_world::mesh::Buffer::Vertices => (scene.meshes.vertex_bytes(&up.range), &wb.vertices, size_of::<lince_world::gpu::Vertex>() as u64),
            lince_world::mesh::Buffer::Indices => (scene.meshes.index_bytes(&up.range), &wb.indices, 4),
        };
        let src = enc.staging().push_bytes(bytes, 16)?;
        enc.copy_into(dst, &[crate::gpu::CopyRegion { src, dst: up.range.start as u64 * stride, len: bytes.len() as u32 }])?;
    }
    if !sv.redraw_layer {
        return Ok(());
    }
    let Some(layer) = sv.layer.as_mut() else {
        return Ok(());
    };
    let (s, _, _, taps, lights) = SPATIAL_TIERS[sv.tier];
    let extent = [((target.width() as f32 * s).round() as u32).max(1), ((target.height() as f32 * s).round() as u32).max(1)];
    let mut params = ViewParams::new(sv.camera, [0.0, 0.0, extent[0] as f32, extent[1] as f32]);
    params.lights_per_object = lights;
    params.shadow_taps = taps;
    // No shadow map is drawn yet: shadows off (the maps hold "lit everywhere").
    params.shadows_on = false;
    let block = scene.world.view_gpu(&params);
    let view_off = enc.staging().push_pod(std::slice::from_ref(&block), 256)?;
    scene.culled.commands(sv.tier, &scene.meshes, &mut scene.cmds);
    // Only draws inside the buffers reach the GPU: a range past them would read memory that
    // is not there and stall it (DR-22). The CPU test `spatial_null` checks the World's lists.
    let (index_cap, object_cap) = (wb.indices.size() / 4, wb.objects.size() / size_of::<lince_world::gpu::ObjectGpu>() as u64);
    scene.cmds.retain(|c| {
        let ok = c.instance_count == 1 && c.vertex_offset >= 0 && (c.first_index as u64 + c.index_count as u64) <= index_cap && (c.first_instance as u64) < object_cap;
        debug_assert!(ok, "a world draw past its buffers: {c:?}");
        ok
    });
    let cmds_off = if scene.cmds.is_empty() { 0 } else { enc.staging().push_pod(&scene.cmds, 4)? };
    enc.world_pass(wb, layer, view_off, cmds_off, scene.cmds.len() as u32, extent)
}

/// Whether output `out` must compose again for its spatial views although nothing moved: mesh
/// data still waits to be handed over, or the layer was drawn before the last of it was.
pub(super) fn wants_frame(spatial: &Spatial, out: &OutputState) -> bool {
    out.views.iter().any(|&v| {
        spatial.view(v).is_some_and(|sv| {
            spatial.worlds.get(sv.world).is_some_and(|w| w.meshes.pending_bytes() > 0 || sv.layer_shows.is_some_and(|l| l.3 != w.uploads))
        })
    })
}

/// The GPU time the clock should lead output `out`'s next frame by for its spatial views (C9.3,
/// the GPU-aware latch): the governor's prediction for the last frame, corrected by what frames
/// measured, with a quarter more for the tail; 0 for an output with none.
pub(super) fn gpu_hint_ns(spatial: &Spatial, out: &OutputState) -> u32 {
    out.views.iter().filter_map(|&v| spatial.view(v)).map(|sv| (sv.predicted * 1.25).clamp(0.0, u32::MAX as f64) as u32).max().unwrap_or(0)
}

/// Whether output `o` shows a spatial view.
pub(super) fn output_is_spatial(spatial: &Spatial, out: &OutputState) -> bool {
    out.views.iter().any(|&v| spatial.view(v).is_some())
}
