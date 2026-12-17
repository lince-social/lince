//! Spatial views (design: `04c` C9.1–C9.4, C10; `04d` §2; `05g` §10–13; this crate's DR-12–DR-15,
//! DR-21–DR-23, DR-43 and the 3D workstream's DW-n).
//!
//! A view becomes spatial when a world is attached to it: its camera is a perspective camera of
//! the World workstream's (`lince_world::camera::Camera`), its placements are faces in 3D, and
//! behind them lies the world layer, drawn in the same frame at the camera latched for it.
//!
//! ```text
//! compose, per spatial view:
//!   camera latched (a scripted path, or a camera the Program set)      moving: full damage
//!   world list: cull, detail per tier, triangles per tier              ≈ 5 µs for H2
//!   governor: the best tier whose predicted GPU time fits 60 % of the period, the splats of
//!             the latest cut included (U11)
//!   splats: a new cut and sort on the worker when the camera turned 2° or moved 5 % (never awaited)
//!   faces: frustum test, far → near, levels by projected size, Demand
//!   layer stale (camera, world serials, tier)? → copies, opaque pass at scale s
//!   over stale (camera, tier, a newer order)?  → order and chunk copies, over pass at s · over_scale
//!   output pass: WorldBlit · faces through the spatial ubershader · OverBlit
//! after the frame: kappa ← measured / predicted; one tier down if over, up after 30 under
//! rest: 150 ms still and the layer drawn below the best tier that fits → one refinement frame
//! ```

use super::{OutputState, Stage};
use crate::gpu::world::{
    OldArrays, OverDraw, SplatBuffers, SplatDraw, WorldBuffers, WorldLayerGpu,
};
use crate::host::Host;
use crate::scene::statics::StaticSet;
use crate::scene::types::{NONE, ViewGpu, view_flags};
use crate::shell::placements::{ContentRef, Row};
use crate::shell::view::{Lod, VisRow};
use crate::sync::{Receiver, Sender, mailbox};
use crate::time::Ns;
use lince_wire::UiEvent;
use lince_world::camera::Camera;
use lince_world::collide::Colliders;
use lince_world::cull;
use lince_world::fixture::FlyPath;
use lince_world::gpu::{
    DrawIndexed, MAX_SHADOWS, NO_SH, ShadowViewGpu, SplatChunkGpu, SplatViewGpu, splat_view_flags,
};
use lince_world::instances;
use lince_world::mesh::Meshes;
use lince_world::shadow::{ShadowPlan, ShadowSettings};
use lince_world::splat::SplatFrame;
use lince_world::splat::cut::{CutParams, DEFAULT_BUDGET, SortTrigger};
use lince_world::splat::format::SplatCloud;
use lince_world::splat::resident::Residency;
use lince_world::splat::sort::SortScratch;
use lince_world::world::{ObjectId, ObjectKind, Pose, Serials, ViewParams, World};
use std::collections::HashMap;
use std::sync::Arc;

mod camera;
mod clock;
mod effect;
mod flat;
mod install;
mod memory;
/// Mesh effects that move, drawn again by the GPU (render's DR-117; gated: `mesh-motion`).
mod motion;
/// Orbit, Fly and Walk in a standalone room (Workspace stage 023).
pub mod navigate;
pub(crate) mod pick;
pub(super) mod scale;
mod volume;
pub use camera::CameraProbe;
pub use effect::readback::{EffectPixels, SIDE_MAX as EFFECT_READBACK_SIDE, effect_readbacks};
pub use effect::{Cadence, EffectStats, EffectsProbe, EmbeddedCounters};
pub use flat::FlatSplatStats;
pub(super) use flat::flat_prims;
pub use install::{WorldCtl, WorldProbe};
pub use memory::MemoryStats;
pub use motion::{MotionStats, mesh_motion};

/// The spatial tiers of C9.3: (world scale `s`, splat budget factor, `over` scale, shadow taps,
/// lights per object).
pub const SPATIAL_TIERS: [(f32, f32, f32, u32, u32); 5] = [
    (1.00, 1.00, 0.5, 4, 4),
    (0.85, 0.80, 0.5, 1, 4),
    (0.70, 0.60, 0.5, 1, 3),
    (0.60, 0.45, 0.35, 1, 2),
    (0.50, 0.30, 0.35, 0, 2),
];

/// Unit costs in ns per unit, calibrated on this GPU (Iris Xe, DW-21: a fit of 6,505 H2 flight
/// frames' copies-and-world GPU time against the governor's terms; `04` §5's design values in
/// brackets): world triangles 43,700 per ms [150,000], lit fragments 3.0 Gpx/s with four shadow
/// taps [0.5] and 7.5 with one [0.7], splats 49,800 per ms [125,000] and their fragments 8.7 G/s
/// [2.5], shadow casters (depth only) 256,000 triangles per ms [the colour pass's 150,000] and
/// 3.8 Gtexel/s [an estimate of 10], a world frame's fixed part 0.76 ms [none]. The output pass
/// keeps U5's 2.5 Gpx/s, which its measured 0.87 ms at 1080p confirms. κ corrects what drifts.
const NS_PER_TRIANGLE: f64 = 22.9;
const NS_PER_FRAGMENT_1TAP: f64 = 0.134;
const NS_PER_FRAGMENT_4TAP: f64 = 0.335;
const NS_PER_BLIT_PX: f64 = 1.0 / 2.5;
const NS_PER_SPLAT: f64 = 20.1;
const NS_PER_SPLAT_FRAGMENT: f64 = 0.115;
const NS_PER_CASTER_TRIANGLE: f64 = 3.9;
const NS_PER_SHADOW_TEXEL: f64 = 0.263;
const NS_PER_WORLD_FRAME: f64 = 760_000.0;
/// A camera unchanged for this long is at rest (C6.4, C9.3).
const REST_NS: Ns = 150_000_000;

/// Object rows handed to the GPU a frame at most (Workspace stage 019): a population's rows reach
/// it over several frames rather than filling the staging ring at once.
const OBJECT_FLUSH_BYTES: usize = 4 << 20;

/// Bytes of one cloud's splat arena at most (`04d` §2.3: resident splat chunks ≤ 40 MiB).
pub const SPLAT_ARENA_BYTES: u64 = 40 << 20;
/// Bytes of one cloud's view-dependent colour on the GPU at most: a tier-0 cut's (World W-41).
pub const SH_ARENA_BYTES: u64 = 16 << 20;
/// Keys a view's order buffer holds: tier 0's budget and a whole chunk over it (a cut may pass
/// its budget by the root alone).
pub const ORDER_CAPACITY: u32 = DEFAULT_BUDGET + 65_536;
/// Frames a chunk stays resident after it was last drawn before it may be evicted.
const KEEP_FRAMES: u64 = 120;
/// No GPU slot (a chunk not resident), in the worker's snapshot of the residency.
const NO_SLOT: u32 = u32::MAX;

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
    /// The cost of this frame's start clock against the usual one (DW-22, `clock::cost_ratio`),
    /// and the clocks spatial frames usually start at.
    clock_ratio: f64,
    usual_clock: clock::UsualClock,
    /// Frames submitted and not yet measured: (serial, predicted ns, the clock factor the
    /// prediction used over the clock's cost ratio, which κ's correction takes out).
    pending: Vec<(u64, f64, f64)>,
    /// The last frame submitted: (serial, predicted ns, when).
    last: Option<(u64, f64, Ns)>,
    /// With `LINCE_STAGE_GOVERNOR_LOG=1`: the terms of the frame being composed, and those of the
    /// frames submitted (the last 32,768), measured once their times arrive.
    pub(crate) next_terms: Option<FrameTerms>,
    pub(crate) terms: Vec<FrameTerms>,
}

/// What a tier's `over` pass draws, from the latest cut of each cloud in view: splats, and
/// predicted fragments at tier 0's device resolution (C9.3 `splats(tier)`, `pred_fragments`).
pub type SplatLoad = [(f64, f64); 5];

impl SpatialGovernor {
    pub fn new(period_ns: u64) -> SpatialGovernor {
        SpatialGovernor {
            target_ns: 0.6 * period_ns as f64,
            floor: 0,
            kappa: 1.0,
            under: 0,
            clock_ratio: 1.0,
            usual_clock: clock::UsualClock::default(),
            pending: Vec::new(),
            last: None,
            next_terms: None,
            terms: Vec::new(),
        }
    }

    /// The clock the GPU's driver requests as this frame's tier is chosen, MHz (0 when unknown):
    /// the prediction scales by its cost against the clock frames usually start at (DW-22).
    pub fn set_clock(&mut self, mhz: u32) {
        self.clock_ratio = clock::cost_ratio(mhz, self.usual_clock.mhz());
        self.usual_clock.add(mhz);
    }

    /// What the prediction and the choice multiply by for the clock (DW-22): its cost ratio, never
    /// below 1 — a boost lasts a few frames, and chasing it with better tiers would flicker them.
    fn clock_factor(&self) -> f64 {
        self.clock_ratio.max(1.0)
    }

    /// `ns` of GPU work at the usual clock, as this frame will take it: κ and the clock applied
    /// (the shadow maps' cost beside [`SpatialGovernor::predict`]).
    pub fn scaled(&self, ns: f64) -> f64 {
        self.kappa * self.clock_factor() * ns
    }

    /// Predicted GPU time of `tier` (C9.3 `predict`): triangles, lit fill at the tier's scale
    /// (overdraw from the visible spheres' coverage), the splats and their fragments at the
    /// tier's `over` scale, the composition of the view.
    pub fn predict(
        &self,
        tier: usize,
        triangles: &[u64; 5],
        view_px: f64,
        overdraw: f64,
        splats: &SplatLoad,
    ) -> f64 {
        let (s, _, over_scale, taps, _) = SPATIAL_TIERS[tier];
        let fill = if taps >= 4 {
            NS_PER_FRAGMENT_4TAP
        } else {
            NS_PER_FRAGMENT_1TAP
        };
        let s2 = (s * s) as f64;
        let o2 = ((s * over_scale) * (s * over_scale)) as f64;
        let (n, fragments) = splats[tier];
        self.scaled(
            NS_PER_WORLD_FRAME
                + triangles[tier] as f64 * NS_PER_TRIANGLE
                + view_px * s2 * overdraw * fill
                + n * NS_PER_SPLAT
                + fragments * o2 * NS_PER_SPLAT_FRAGMENT
                + view_px * NS_PER_BLIT_PX,
        )
    }

    /// The best tier whose prediction, with `extra` ns of its own (the shadow maps it would draw,
    /// DW-10), fits the target, no better than the reactive floor unless `rest` (a refinement frame
    /// takes the best that fits).
    pub fn choose(
        &self,
        triangles: &[u64; 5],
        view_px: f64,
        overdraw: f64,
        splats: &SplatLoad,
        extra: &[f64; 5],
        rest: bool,
    ) -> usize {
        let first = if rest { 0 } else { self.floor as usize };
        (first..SPATIAL_TIERS.len())
            .find(|&t| {
                self.predict(t, triangles, view_px, overdraw, splats) + self.scaled(extra[t])
                    <= self.target_ns
            })
            .unwrap_or(SPATIAL_TIERS.len() - 1)
    }

    pub fn submitted(&mut self, serial: u64, predicted: f64) {
        if let Some(mut t) = self.next_terms.take() {
            (t.serial, t.predicted, t.kappa) = (serial, predicted, self.kappa);
            if self.terms.len() >= 1 << 15 {
                self.terms.drain(..1 << 12);
            }
            self.terms.push(t);
        }
        self.last = Some((serial, predicted, crate::time::now_ns()));
        self.pending
            .push((serial, predicted, self.clock_factor() / self.clock_ratio));
        if self.pending.len() > 16 {
            self.pending.remove(0);
        }
    }

    /// Tiers this frame steps down because the last frame submitted is still running at this latch,
    /// past its prediction and the target (DW-5): its timestamps come only once it completes, too
    /// late for this frame, and a GPU still busy with it delays this one too. 0, 1 or 2 (past 1.3 ×).
    pub fn overrun_steps(&self, now: Ns, completed: u64) -> usize {
        let Some((serial, predicted, t)) = self.last else {
            return 0;
        };
        if serial <= completed || !overrun_rule() {
            return 0;
        }
        let elapsed = now.saturating_sub(t) as f64;
        let limit = self.target_ns.max(predicted);
        if elapsed > 1.3 * limit {
            2
        } else if elapsed > limit {
            1
        } else {
            0
        }
    }

    /// A frame's measured GPU time (timestamp queries, C9.3 "after the frame").
    pub fn observe(&mut self, serial: u64, measured_ns: f64) {
        if let Some(t) = self
            .terms
            .iter_mut()
            .rev()
            .take(64)
            .find(|t| t.serial == serial)
        {
            t.measured = measured_ns;
        }
        let Some(k) = self.pending.iter().position(|p| p.0 == serial) else {
            return;
        };
        let (_, predicted, correction) = self.pending.remove(k);
        if predicted > 0.0 {
            self.kappa = (0.8 * self.kappa
                + 0.2 * self.kappa * correction * measured_ns / predicted)
                .clamp(0.05, 20.0);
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

/// A splat cloud of a world (C9.4): its file, its frame in the object table, which of its chunks
/// and colour records are on the GPU, and the chunk table's rows as the GPU will hold them.
pub(crate) struct CloudScene {
    /// Its file; `None` once released (DW-13).
    pub(crate) cloud: Option<Arc<SplatCloud>>,
    pub(crate) object: ObjectId,
    pub(crate) residency: Residency,
    pub(crate) colour: Residency,
    /// Arena capacities, in 16-byte records: splats and colour.
    records: u64,
    sh_records: u64,
    /// Rows of the chunk table by slot, and the slots to copy in the next frame.
    rows: HashMap<u32, SplatChunkGpu>,
    dirty: Vec<u32>,
    pub(crate) gpu: Option<SplatBuffers>,
    /// Its buffers on the 3D worker (DW-26).
    mem_wait: Option<memory::Wait>,
    /// Chunks planned by a frame not yet known to be submitted: (frame serial, splat chunks,
    /// colour chunks). A frame that failed takes them back.
    planned: Option<(u64, Vec<u32>, Vec<u32>)>,
    /// Frames that carried uploads of this cloud, and the bytes they carried; frames that carried
    /// its colour.
    pub(crate) upload_frames: u64,
    colour_frames: u64,
    pub(crate) upload_bytes: u64,
    /// Its frame object went (a record cleared, DW-9) and it was released (DW-13): nothing of it is
    /// drawn, sorted or uploaded again, and it holds no memory beyond this record.
    gone: bool,
}

impl CloudScene {
    /// Its frame object went (DW-13): its buffers retire past frame `serial`; its residency, chunk
    /// rows and hold on the file go.
    fn release(&mut self, serial: u64, retired: &mut Vec<(u64, Box<dyn std::any::Any>)>) {
        if let Some(b) = self.gpu.take() {
            retired.push((serial, Box::new(b)));
        }
        self.cloud = None;
        self.residency = Residency::default();
        self.colour = Residency::default();
        self.rows = HashMap::new();
        self.dirty = Vec::new();
        self.planned = None;
        (self.records, self.sh_records) = (0, 0);
        self.gone = true;
    }
}

/// What one spatial view does with one cloud of its world: the sort trigger, the job in flight,
/// the newest result and the order its buffer holds.
#[derive(Default)]
pub(crate) struct ViewCloud {
    trigger: SortTrigger,
    /// The generation of the job in flight.
    in_flight: Option<u64>,
    generation: u64,
    /// The newest result taken, and how many results were taken.
    latest: Option<SplatFrame>,
    latest_serial: u64,
    /// The tier the newest cut was made for.
    cut_tier: usize,
    /// The newest cut asked for chunks: cut again once they are on the GPU.
    refine: bool,
    /// The result whose order the buffer holds, and how many keys of it (the nearest).
    uploaded_serial: u64,
    uploaded_n: u32,
    /// An order copied by a frame not yet known to be submitted: (frame serial, result serial, n).
    upload_pending: Option<(u64, u64, u32)>,
    pub(crate) gpu: Option<SplatDraw>,
    /// Its order buffer on the 3D worker (DW-26).
    order_wait: Option<memory::Wait>,
}

/// What one shadow map holds: the plan that drew it, and the world's caster and light serials
/// then.
#[derive(Clone, Debug)]
pub(crate) struct MapHolds {
    plan: ShadowPlan,
    casters: u64,
    light: u64,
}

impl MapHolds {
    /// Whether this map still serves `plan` (DW-2): the same light, unchanged casters and light; a
    /// directional map's region moved by at most a quarter of its radius, a perspective map not at
    /// all. Whichever view drew it (DW-24: views whose plans agree share a map — a spot or point
    /// light's always does — and views whose plans differ each draw their own).
    fn serves(&self, plan: &ShadowPlan, serials: &Serials) -> bool {
        let tol = 0.25 * plan.radius as f64;
        self.plan.light == plan.light
            && self.casters == serials.casters
            && serials.lights.get(plan.light) == Some(&self.light)
            && self.plan.radius == plan.radius
            && self.plan.view.rel_to_clip == plan.view.rel_to_clip
            && (self.plan.list.origin - plan.list.origin).length() <= tol
    }
}

/// Layers of a world's shadow maps at most: two per shadowed light, for two views whose plans
/// differ (DW-24); a third such view shares.
pub const SHADOW_LAYERS_MAX: usize = 2 * MAX_SHADOWS;

/// The layer view `view` may draw its plan for shadow slot `home` into (DW-24): the one it read
/// last (`prev`), its home layer, or any other — not one it already uses this frame for another
/// light (`claimed`), nor one another view drew or read in the last two frames (`users`: per
/// layer, the last view and frame). `None`: every layer is taken.
fn pick_shadow_layer(
    users: &[(u32, u64)],
    view: u32,
    prev: Option<usize>,
    home: usize,
    frame: u64,
    claimed: &[usize],
) -> Option<usize> {
    let free = |l: usize| {
        !claimed.contains(&l)
            && users
                .get(l)
                .is_some_and(|&(v, f)| v == view || v == u32::MAX || frame.saturating_sub(f) > 2)
    };
    prev.into_iter()
        .chain(std::iter::once(home))
        .chain(0..users.len())
        .find(|&l| l < users.len() && free(l))
}

/// Whether the shadow maps' cost counts in the tier chosen (DW-10). Off by default until the maps'
/// charge is calibrated: measured, it lowered the tiers without fewer late frames; the cost is then
/// added after the choice, as before DW-10. `LINCE_STAGE_SHADOWS_IN_CHOOSE=on` counts it.
fn shadows_in_choose() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_SHADOWS_IN_CHOOSE").is_ok_and(|v| v == "on"))
}

/// `LINCE_STAGE_GOVERNOR_LOG=1` keeps each spatial frame's prediction terms with its serial and
/// measured GPU time (the governor's calibration, DW-21).
fn governor_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_GOVERNOR_LOG").is_ok_and(|v| v == "1"))
}

/// The terms of one spatial frame's prediction at the tier it drew (`LINCE_STAGE_GOVERNOR_LOG=1`;
/// the governor's calibration, DW-21): what it drew and the units each rate multiplies.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameTerms {
    pub serial: u64,
    pub tier: u8,
    /// The opaque layer and `over` were drawn.
    pub layer: bool,
    pub over: bool,
    /// World triangles at the tier; lit fragments (view px · s² · overdraw) and the shadow taps.
    pub triangles: f64,
    pub fill_px: f64,
    pub taps: u8,
    /// Splats drawn and their predicted fragments at the tier's `over` scale.
    pub splats: f64,
    pub splat_px: f64,
    /// Shadow maps drawn, their casters' triangles and their texels.
    pub maps: u8,
    pub caster_triangles: f64,
    pub map_texels: f64,
    pub view_px: f64,
    /// The prediction (κ included), κ, and the frame's measured GPU time once known (ns).
    pub predicted: f64,
    pub kappa: f64,
    pub measured: f64,
}

/// `LINCE_STAGE_WORLD_LOG=1` reports, with the time, each world's buffers made or grown and each
/// cloud's buffers made, on standard error (diagnostics).
pub(crate) fn world_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_WORLD_LOG").is_ok_and(|v| v == "1"))
}

/// `LINCE_STAGE_SHADOWS=off` draws no shadow map (before-and-after runs).
fn shadows_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_SHADOWS").map_or(true, |v| v != "off"))
}

#[cfg(feature = "measure")]
mod population;

/// A world the Stage draws: the World workstream's model and meshes, and their GPU buffers.
pub struct WorldScene {
    #[cfg(feature = "measure")]
    pub(crate) population: Option<Box<population::Population>>,
    pub world: World,
    pub meshes: Meshes,
    pub(crate) gpu: Option<WorldBuffers>,
    /// What the world set's texture slots name (`MAX_WORLD_TEXTURES`, null: the empty view): albedo
    /// effects' images (DW-31), applied to the buffers as they land.
    pub(crate) textures: Vec<ash::vk::ImageView>,
    scratch: cull::Scratch,
    pub(crate) culled: cull::Culled,
    pub(crate) cmds: Vec<DrawIndexed>,
    /// Its populations as the view composing it sees them (Workspace stage 019): the instance
    /// cull, the instance list and its draws (one per mesh and level).
    inst_scratch: instances::Scratch,
    pub(crate) inst_culled: instances::InstanceCulled,
    inst_list: Vec<u32>,
    inst_cmds: Vec<DrawIndexed>,
    /// Object rows were left for a later frame's flush (a population larger than a frame's
    /// share): the layer is drawn again once they are all handed over.
    objects_backlog: bool,
    /// Counts the frames that handed mesh data to the GPU. A mesh is drawn from the frame after
    /// its last range was handed over (the cull runs before the frame's uploads), so a layer drawn
    /// at an older count may lack it.
    pub(crate) uploads: u64,
    /// The camera's snapshot of the world's static geometry, as its owner last replaced it.
    pub colliders: Option<Arc<Colliders>>,
    /// The statics each Dynamics world showing this World holds: (workspace, set).
    pub(crate) statics: Vec<(u8, StaticSet)>,
    /// Its splat clouds.
    pub(crate) clouds: Vec<CloudScene>,
    /// What each layer of the shadow maps holds, and what frames not yet known to be submitted
    /// drew into them: (frame serial, layer, what).
    shadow_holds: Vec<Option<MapHolds>>,
    shadow_pending: Vec<(u64, usize, MapHolds)>,
    /// Per layer, the view that last drew or read it and the frame (DW-24: a layer another view
    /// uses is not taken from it), and the layers wanted (more once two views' plans disagree).
    shadow_users: Vec<(u32, u64)>,
    shadow_layers_wanted: usize,
    /// Shadow maps drawn so far (measurements, DW-24).
    pub(crate) shadow_redraws: u64,
    /// The caster lists of the maps drawn this frame (by layer), and their commands.
    shadow_culled: Vec<cull::Culled>,
    shadow_cmds: Vec<DrawIndexed>,
    /// Built from a spatial workspace's saved records (DW-9): what keeps it in step with them.
    pub(crate) records: Option<Box<install::FromRecords>>,
    /// Buffers the world outgrew (DW-12): the old ones, which the next frame recording the world
    /// copies into the new; then, until that frame is known submitted, the frame and the old ones.
    grow_from: Option<OldArrays>,
    grow_pending: Option<(u64, OldArrays)>,
    /// What the world needed when growing its buffers last failed: not tried again until it
    /// needs more.
    grow_failed: Option<[u64; 4]>,
    /// Its first buffers or a growth on the 3D worker (DW-26), one at a time; a growth of its
    /// shadow maps; when the worker last failed to make its first buffers (asked again
    /// `memory::RETRY_NS` later).
    mem_wait: Option<memory::Wait>,
    shadow_wait: Option<memory::Wait>,
    mem_failed_at: Option<Ns>,
    /// How many times its buffers grew, and the longest landing of its buffers on the Stage thread
    /// (their sets and samplers; the memory is the worker's since DW-26), ns (measurements).
    pub(crate) grows: u32,
    pub(crate) buffers_ns_max: u64,
    /// What the ground-hole buffer (binding 6) holds: `None` before its first copy.
    holes_shown: [Option<[u32; lince_world::gpu::HOLE_WORDS]>; lince_world::gpu::HOLE_SLOTS],
}

impl WorldScene {
    pub(crate) fn new(world: World, meshes: Meshes) -> WorldScene {
        WorldScene {
            world,
            meshes,
            gpu: None,
            textures: vec![
                ash::vk::ImageView::null();
                lince_world::gpu::MAX_WORLD_TEXTURES as usize
            ],
            scratch: Default::default(),
            culled: Default::default(),
            cmds: Vec::new(),
            inst_scratch: Default::default(),
            inst_culled: Default::default(),
            inst_list: Vec::new(),
            inst_cmds: Vec::new(),
            objects_backlog: false,
            #[cfg(feature = "measure")]
            population: None,
            uploads: 0,
            colliders: None,
            statics: Vec::new(),
            clouds: Vec::new(),
            shadow_holds: vec![None; MAX_SHADOWS],
            shadow_pending: Vec::new(),
            shadow_users: vec![(u32::MAX, 0); MAX_SHADOWS],
            shadow_layers_wanted: MAX_SHADOWS,
            shadow_redraws: 0,
            shadow_culled: (0..MAX_SHADOWS).map(|_| cull::Culled::default()).collect(),
            shadow_cmds: Vec::new(),
            records: None,
            grow_from: None,
            grow_pending: None,
            grow_failed: None,
            mem_wait: None,
            shadow_wait: None,
            mem_failed_at: None,
            grows: 0,
            buffers_ns_max: 0,
            holes_shown: [None; lince_world::gpu::HOLE_SLOTS],
        }
    }

    /// Elements the world's buffers must hold: vertices, indices, objects, materials.
    fn needs(&self) -> [u64; 4] {
        [
            self.meshes.vertices.len() as u64,
            self.meshes.indices.len() as u64,
            self.world.objects.len() as u64,
            self.world.materials.len() as u64,
        ]
    }

    /// The copy into grown buffers counts once its frame is known submitted (frames up to
    /// `submitted` were, DW-12): the old buffers are handed back, to retire past that frame. A frame
    /// that failed leaves the copy to the next.
    fn settle_growth(&mut self, submitted: u64) -> Option<(u64, OldArrays)> {
        let (frame, old) = self.grow_pending.take()?;
        if frame <= submitted {
            return Some((frame, old));
        }
        self.grow_from = Some(old);
        None
    }

    /// Asks the 3D worker for what the world's GPU side lacks (DW-26): its buffers on first use (by
    /// its first spatial or flat view), bigger ones once it outgrew them (DW-12; one growth at a
    /// time, the old ones kept for the next frame to copy from), its clouds' buffers. A records
    /// World is sized at once for what its records say it will hold — every tile its field reaches
    /// (DW-20) — and grows by a quarter of what it needs when a model lands past that; another world
    /// doubles. `reserve`: a spatial view draws it; a flat view showing its clouds (DW-23) needs only
    /// what it holds, and the reservation waits for a spatial view (the growth it then makes). On
    /// i915 fresh memory costs its first submission time in proportion to its size unless it was
    /// given its pages where it was made: the worker gives them.
    pub(crate) fn want_gpu(&mut self, mem: &mut memory::Memory, reserve: bool, now: Ns) {
        let need = self.needs();
        let expect = if reserve {
            self.records
                .as_deref()
                .map(|r| r.expected_needs(&self.meshes, need))
        } else {
            None
        };
        match self.gpu.as_ref() {
            None if self.mem_wait.is_none()
                && self
                    .mem_failed_at
                    .is_none_or(|t| now.saturating_sub(t) >= memory::RETRY_NS) =>
            {
                let cap = [0, 1, 2, 3].map(|i| {
                    (need[i] * 3 / 2)
                        .max(expect.map_or(0, |e| e[i] + e[i] / 8))
                        .max(1024)
                });
                self.mem_wait = Some(mem.ask(memory::Job::World(cap), now));
                if world_log() {
                    eprintln!("world-log {now} buffers asked for {need:?}: {cap:?}");
                }
            }
            Some(wb)
                if self.mem_wait.is_none()
                    && self.grow_from.is_none()
                    && self.grow_pending.is_none()
                    && self
                        .grow_failed
                        .is_none_or(|f| (0..4).any(|i| need[i] > f[i])) =>
            {
                let have = wb.capacity();
                if (0..4).any(|i| need[i] > have[i]) {
                    let want = [0, 1, 2, 3].map(|i| match expect {
                        _ if need[i] <= have[i] => have[i],
                        Some(e) => (need[i] + need[i] / 4).max(e[i] + e[i] / 8),
                        None => (need[i] * 3 / 2).max(have[i] * 2),
                    });
                    self.mem_wait = Some(mem.ask(
                        memory::Job::Grow {
                            have,
                            capacity: want,
                        },
                        now,
                    ));
                    if world_log() {
                        eprintln!("world-log {now} buffers' growth asked for {need:?}: {want:?}");
                    }
                }
            }
            _ => {}
        }
        for c in &mut self.clouds {
            if c.gpu.is_none() && !c.gone && c.mem_wait.is_none() {
                c.mem_wait = Some(mem.ask(
                    memory::Job::Cloud {
                        records: c.records,
                        sh_records: c.sh_records,
                    },
                    now,
                ));
                if world_log() {
                    eprintln!(
                        "world-log {now} cloud buffers asked for {} records",
                        c.records
                    );
                }
            }
        }
    }
}

/// What a spatial view's frame draws with, as far as its memory goes (DW-26).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMemory {
    /// Its World's buffers and a layer of its size are there (or the worker failed to make them:
    /// nothing to wait for).
    Ready,
    /// On their way from the 3D worker: its output waits (compose's DR-24 deferral).
    Waiting,
    /// Waited [`memory::WAIT_MAX_NS`]: what is still missing is made on the Stage thread.
    Overdue,
}

impl std::fmt::Debug for WorldScene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldScene")
            .field("objects", &self.world.len())
            .field("clouds", &self.clouds.len())
            .finish_non_exhaustive()
    }
}

/// What `over` was drawn with: it is stale when any of it changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OverKey {
    camera: Camera,
    tier: usize,
    /// Σ of the view's clouds' result serials.
    results: u64,
    /// Σ of its clouds' frames that carried colour (view-dependent colour lands after the order).
    colour: u64,
    /// Drawn with view-dependent colour (tier 0 or at rest).
    sh: bool,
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
    /// The last frame drew the camera in motion, so the frame at rest (its refined tier, the
    /// faces' scale demands) is still to come.
    pub(crate) drew_moving: bool,
    /// The prediction of this frame, for the governor once it is measured.
    pub(crate) predicted: f64,
    /// Per cloud of its world.
    pub(crate) clouds: Vec<ViewCloud>,
    /// What `over` shows: the camera, the tier, the sum of the clouds' result serials, whether it
    /// holds any splat. `None`: nothing yet.
    pub(crate) over_shows: Option<(OverKey, bool)>,
    /// What a frame not yet known to be submitted drew into `over`: (frame serial, what).
    over_pending: Option<(u64, (OverKey, bool))>,
    pub(crate) redraw_over: bool,
    /// This frame's `over` would draw view-dependent colour (tier 0 or at rest, W-41).
    sh: bool,
    /// The shadow maps this frame draws (their plans and the layers they go into), and the turn
    /// among stale maps while the camera moves (one map a frame, C9.2).
    shadow_draw: Vec<(ShadowPlan, usize)>,
    shadow_turn: usize,
    /// The layer each of its shadowed lights reads (DW-24): one that serves its plan, or the one it
    /// last drew while that map lags its camera (DW-2).
    shadow_layer: [Option<usize>; MAX_SHADOWS],
    /// The camera's controller: input, collision, follow (DW-18).
    pub(crate) ctl: camera::Controller,
    /// Its window of terrain tiles in the world's holes buffer (DW-24: each spatial view of a world
    /// has its own, up to `HOLE_SLOTS`).
    hole_slot: usize,
    /// Its layer's images on the 3D worker (DW-26); when the worker last failed to make them; since
    /// when its output has waited for memory before composing.
    layer_wait: Option<memory::Wait>,
    layer_failed_at: Option<Ns>,
    waiting_since: Option<Ns>,
}

impl std::fmt::Debug for SpatialView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpatialView")
            .field("view", &self.view)
            .field("world", &self.world)
            .field("tier", &self.tier)
            .finish_non_exhaustive()
    }
}

/// A job for the splat worker: the cut for a view's tier and its sort (C9.2 "any: worker").
struct SplatJob {
    view: u32,
    world: usize,
    cloud: usize,
    generation: u64,
    data: Arc<SplatCloud>,
    pose: Pose,
    kind: JobKind,
    /// Each chunk's GPU slot as the residency stood when the job was sent, `NO_SLOT` if absent.
    slots: Vec<u32>,
}

/// What the splat worker is sent: a splat job, or a terrain tile of a World built from records
/// (W-30's tiles, built on the worker, DW-9).
enum WorkerJob {
    Splat(SplatJob),
    Tile {
        world: usize,
        key: (i32, i32),
        version: u64,
        field: Arc<lince_world::terrain::Field>,
    },
    /// Physics' heights of these tiles, from the field of version `version` (DW-16).
    Heights {
        world: usize,
        keys: Vec<(i32, i32)>,
        version: u64,
        field: Arc<lince_world::terrain::Field>,
    },
}

/// What a job makes: a spatial view's cut and sort, or a flat view's refresh (C9.5).
enum JobKind {
    Cut(CutParams),
    Flat {
        region: [f64; 4],
        size: [u32; 2],
        scale: f64,
    },
}

/// What a job made.
enum JobResult {
    Frame(SplatFrame),
    Flat(flat::FlatResult),
    /// A terrain tile built from the field of version `version`.
    Tile {
        key: (i32, i32),
        version: u64,
        tile: Box<lince_world::terrain::Tile>,
    },
    /// Physics' heights of tiles, from the field of version `version` (DW-16).
    Heights {
        version: u64,
        tiles: crate::scene::statics::GivenTiles,
    },
}

/// What the worker made of a job.
struct SplatDone {
    view: u32,
    world: usize,
    cloud: usize,
    generation: u64,
    result: JobResult,
    slots: Vec<u32>,
    elapsed_ns: u64,
}

/// The splat worker thread: one job at a time, never awaited by a frame.
struct SplatWorker {
    tx: Option<std::sync::mpsc::Sender<WorkerJob>>,
    rx: Receiver<SplatDone>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for SplatWorker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn splat_worker(rx: std::sync::mpsc::Receiver<WorkerJob>, mut tx: Sender<SplatDone>) {
    use lince_world::tileset::pool::{self, Kind};
    let mut scratch = SortScratch::default();
    while let Ok(job) = rx.recv() {
        let (kind, bytes) = match &job {
            WorkerJob::Splat(job) => {
                let count = match &job.kind {
                    JobKind::Cut(cut) => cut.budgets[cut.tier],
                    JobKind::Flat { .. } => lince_world::splat::flat::FLAT_BUDGET,
                };
                (Kind::Other, count as usize * 12 + job.slots.len() * 4)
            }
            WorkerJob::Tile { .. } => (
                Kind::Height,
                65 * 65 * size_of::<lince_world::gpu::Vertex>(),
            ),
            WorkerJob::Heights { keys, .. } => (Kind::Height, keys.len() * 65 * 65 * 4),
        };
        let Some((done, returned)) = pool::support(kind, bytes, move || {
            (run_spatial_job(job, &mut scratch), scratch)
        }) else {
            break;
        };
        scratch = returned;
        tx.send(done);
        tx.flush();
        while tx.spilled() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

fn run_spatial_job(job: WorkerJob, scratch: &mut SortScratch) -> SplatDone {
    let t0 = crate::time::now_ns();
    let job = match job {
        WorkerJob::Splat(job) => job,
        WorkerJob::Tile {
            world,
            key,
            version,
            field,
        } => {
            lince_world::terrain::stitched_index_sets_shared();
            let tile = lince_world::terrain::build_tile(&field, key);
            return SplatDone {
                view: 0,
                world,
                cloud: 0,
                generation: 0,
                result: JobResult::Tile {
                    key,
                    version,
                    tile: Box::new(tile),
                },
                slots: Vec::new(),
                elapsed_ns: crate::time::now_ns().saturating_sub(t0),
            };
        }
        WorkerJob::Heights {
            world,
            keys,
            version,
            field,
        } => {
            let tiles = keys
                .into_iter()
                .map(|k| (k, lince_world::terrain::tile_heights(&field, k)))
                .collect();
            return SplatDone {
                view: 0,
                world,
                cloud: 0,
                generation: 0,
                result: JobResult::Heights { version, tiles },
                slots: Vec::new(),
                elapsed_ns: crate::time::now_ns().saturating_sub(t0),
            };
        }
    };
    let slots = &job.slots;
    let resident = |c: u32| slots.get(c as usize).is_some_and(|&s| s != NO_SLOT);
    let slot_of = |c: u32| slots.get(c as usize).copied().unwrap_or(0);
    let result = match &job.kind {
        JobKind::Cut(params) => JobResult::Frame(lince_world::splat::splat_frame(
            &job.data, &job.pose, params, resident, slot_of, scratch,
        )),
        JobKind::Flat {
            region,
            size,
            scale,
        } => {
            use lince_world::splat::flat::{FLAT_BUDGET, flat_cut, flat_order, flat_tiles};
            let k = flat_cut(
                &job.data,
                &job.pose,
                *region,
                *scale as f32,
                FLAT_BUDGET,
                resident,
            );
            let mut order = Vec::new();
            flat_order(&job.data, &k.chunks, slot_of, &mut order);
            let mut chunk_of = vec![u32::MAX; 1 << 16];
            for (c, &s) in slots.iter().enumerate() {
                if let Some(e) = chunk_of.get_mut(s as usize) {
                    *e = c as u32;
                }
            }
            let tiles = flat_tiles(
                &job.data,
                &job.pose,
                *region,
                *size,
                flat::TILE_PX,
                &order,
                |s| chunk_of.get(s as usize).copied().unwrap_or(0),
            );
            JobResult::Flat(flat::FlatResult {
                tiles,
                cut: k.chunks,
                missing: k.missing,
            })
        }
    };

    SplatDone {
        view: job.view,
        world: job.world,
        cloud: job.cloud,
        generation: job.generation,
        result,
        slots: job.slots,
        elapsed_ns: crate::time::now_ns().saturating_sub(t0),
    }
}

/// Whether the governor reads the GPU's clock (DW-22): `LINCE_STAGE_GOVERNOR_CLOCK=off` leaves it
/// out (before-and-after runs).
fn clock_rule() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_GOVERNOR_CLOCK").map_or(true, |v| v != "off"))
}

/// `LINCE_STAGE_GOVERNOR_OVERRUN=off` leaves out DW-5's step down at a latch that finds the last
/// frame still running (before-and-after runs).
fn overrun_rule() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_GOVERNOR_OVERRUN").map_or(true, |v| v != "off"))
}

/// Whether splats are drawn: `LINCE_STAGE_SPLATS=off` leaves clouds out (before-and-after runs).
fn splats_enabled() -> bool {
    std::env::var("LINCE_STAGE_SPLATS").map_or(true, |v| v != "off")
}

/// `LINCE_STAGE_SPLAT_LOG=1` reports the residency's fill and the worker's jobs on standard error
/// (measurements only).
fn splat_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_SPLAT_LOG").is_ok_and(|v| v == "1"))
}

/// The Stage's worlds and spatial views.
#[derive(Default)]
pub(crate) struct Spatial {
    pub(crate) scale: scale::Layers,
    pub(crate) worlds: Vec<WorldScene>,
    pub(crate) views: Vec<SpatialView>,
    area_jumps: Vec<camera::AreaJump>,
    /// Per row, the scale its face's demand last carried, in eighth octaves (round(8·log2), 1/8 to
    /// 8): the device px per logical px it is shown at, sent at the camera's rest when it changes
    /// (render's round 12, main's one-off: Content decodes pictures and measures drags with it).
    pub(crate) row_scale: Vec<i8>,
    worker: Option<SplatWorker>,
    /// Clouds shown in flat views (C9.5).
    pub(crate) flat: Vec<flat::FlatLayer>,
    /// GPU objects frames may still use (a resized view's layer, its order buffers): dropped once
    /// the frame that last could has completed.
    retired: Vec<(u64, Box<dyn std::any::Any>)>,
    /// Imported models and clouds by asset id, and the imports worker (DW-9).
    pub(crate) assets: install::Assets,
    /// Surface slots of removed flat layers, given back once the frame given has completed.
    pub(crate) retired_slots: Vec<(u64, u32)>,
    /// What picking in 3D has measured (DW-19).
    pub(crate) picks: std::cell::Cell<pick::PickStats>,
    /// The GPU's requested clock, read as each spatial frame chooses its tier (DW-22); opened at the
    /// first spatial frame on a GPU (`None` where the driver has no such file).
    clock: Option<clock::GpuClock>,
    clock_opened: bool,
    /// The worlds' GPU memory made on the 3D worker (DW-26).
    pub(crate) memory: memory::Memory,
    /// User effects: their views, programs, worker and the slice in flight (F5, DW-28).
    pub(crate) effects: effect::Effects,
    /// Mesh effects' bodies that move, drawn again by the GPU (render's DR-117; gated).
    pub(crate) motion: motion::Motions,
}

impl std::fmt::Debug for Spatial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spatial")
            .field("worlds", &self.worlds)
            .field("views", &self.views)
            .finish_non_exhaustive()
    }
}

impl Spatial {
    pub(crate) fn view(&self, v: u32) -> Option<&SpatialView> {
        self.views.iter().find(|s| s.view == v)
    }

    pub(crate) fn view_mut(&mut self, v: u32) -> Option<&mut SpatialView> {
        self.views.iter_mut().find(|s| s.view == v)
    }

    /// GPU objects retired and not yet dropped (measurements).
    pub(crate) fn retired_count(&self) -> usize {
        self.retired.len()
    }

    /// Bytes of device memory world `k` holds: its buffers, its clouds' and the order buffers of
    /// the spatial views showing it (measurements; layers and flat images not included).
    pub(crate) fn world_gpu_bytes(&self, k: usize) -> u64 {
        let Some(w) = self.worlds.get(k) else {
            return 0;
        };
        let own = w.gpu.as_ref().map_or(0, |b| b.bytes())
            + w.clouds
                .iter()
                .filter_map(|c| c.gpu.as_ref())
                .map(|b| b.bytes())
                .sum::<u64>();
        let orders: u64 = self
            .views
            .iter()
            .filter(|v| v.world == k)
            .flat_map(|v| v.clouds.iter())
            .filter_map(|c| c.gpu.as_ref())
            .map(|d| d.bytes())
            .sum();
        own + orders
    }

    /// Whether view `v` is spatial and its camera moves (a path is playing, or it moved within
    /// the rest time): its output composes every vblank.
    pub(crate) fn moving(&self, v: u32, now: Ns) -> bool {
        self.view(v)
            .is_some_and(|s| s.path.is_some() || now.saturating_sub(s.last_move) < REST_NS)
    }

    /// Whether view `v`'s last frame drew its camera in motion: one frame at rest is still owed.
    /// The flip after that frame may come once the rest time has passed, when `moving` is
    /// already false; without this the output went idle and the frame at rest never came.
    pub(crate) fn rest_pending(&self, v: u32) -> bool {
        self.view(v).is_some_and(|s| s.drew_moving)
    }

    /// The splat worker finished a job the Stage has not taken yet. The Stage's loop checks this
    /// after it arms its wake, as it checks every ring that wakes it.
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
            || self.assets.has_mail()
            || self.memory.has_mail()
            || self.effects.has_mail()
            || self.motion.has_mail()
    }
}

/// `true` when two cameras would draw the same picture.
fn same_camera(a: &Camera, b: &Camera) -> bool {
    a == b
}

impl<H: Host> Stage<H> {
    /// Actual shared World allocation and camera targets, accounted separately.
    /// Returns (sets allocated, WorldMemory bytes, cameras, camera target bytes).
    pub fn scale_geometry_memory(&self) -> (u64, u64, usize, u64) {
        let s = &self.spatial.scale;
        let targets = s.views.values().map(|e| e.target_bytes).sum();
        (s.allocations, s.bytes, s.views.len(), targets)
    }

    /// Adds a world the Stage can draw (the World workstream's model and meshes); its index.
    pub fn add_world(&mut self, world: World, meshes: Meshes) -> usize {
        self.spatial.worlds.push(WorldScene::new(world, meshes));
        self.spatial.worlds.len() - 1
    }

    /// Adds splat cloud `cloud` to world `world`, drawn through its object `object` (an
    /// `ObjectKind::Splats` frame: pose and cell): its index among the world's clouds. Nothing
    /// with `LINCE_STAGE_SPLATS=off` or an unknown world.
    pub fn add_splats(
        &mut self,
        world: usize,
        cloud: SplatCloud,
        object: ObjectId,
    ) -> Option<usize> {
        self.add_splats_shared(world, Arc::new(cloud), object)
    }

    /// As [`Stage::add_splats`], for a cloud shared with other placements or worlds (an imported
    /// asset, DW-9).
    pub(crate) fn add_splats_shared(
        &mut self,
        world: usize,
        cloud: Arc<SplatCloud>,
        object: ObjectId,
    ) -> Option<usize> {
        if !splats_enabled() {
            return None;
        }
        let scene = self.spatial.worlds.get_mut(world)?;
        let records = cloud.header.n_records.min(SPLAT_ARENA_BYTES / 16);
        let sh_records = (cloud.sh_records().len() as u64).min(SH_ARENA_BYTES / 16);
        let residency = Residency::new(&cloud, records as u32, object.0);
        let colour = Residency::colour(&cloud, sh_records as u32, object.0);
        scene.clouds.push(CloudScene {
            cloud: Some(cloud),
            object,
            residency,
            colour,
            records,
            sh_records,
            rows: HashMap::new(),
            dirty: Vec::new(),
            gpu: None,
            mem_wait: None,
            planned: None,
            upload_frames: 0,
            upload_bytes: 0,
            colour_frames: 0,
            gone: false,
        });
        let k = scene.clouds.len() - 1;
        self.ensure_splat_worker();
        Some(k)
    }

    /// The splat worker, started at first use (a cloud, a terrain tile).
    pub(super) fn ensure_splat_worker(&mut self) {
        if self.spatial.worker.is_none() {
            let wake = self.links.wake.clone();
            let (job_tx, job_rx) = std::sync::mpsc::channel::<WorkerJob>();
            let (done_tx, done_rx) = mailbox::<SplatDone>(16, Some(wake));
            if let Ok(join) = std::thread::Builder::new()
                .name("splats".into())
                .spawn(move || splat_worker(job_rx, done_tx))
            {
                self.spatial.worker = Some(SplatWorker {
                    tx: Some(job_tx),
                    rx: done_rx,
                    join: Some(join),
                });
            }
        }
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
            self.ensure_world(ws);
            let Some(scene) = self.spatial.worlds.get_mut(k) else {
                return;
            };
            let version = scene.colliders.as_ref().map_or(u64::MAX, |c| c.version);
            let at = match scene.statics.iter().position(|(w, _)| *w == ws) {
                Some(at) => at,
                None => {
                    scene.statics.push((ws, StaticSet::default()));
                    scene.statics.len() - 1
                }
            };
            let WorldScene {
                world,
                meshes,
                statics,
                records,
                ..
            } = scene;
            let set = &mut statics[at].1;
            if set.version == Some(version) {
                continue;
            }
            if let Some(rec) = records.as_deref() {
                rec.seed(set, meshes);
            }
            let tx = &mut self.links.dyn_cmd;
            set.sync(lince_wire::WorldId::from(ws), world, meshes, &mut |cmd| {
                tx.send(cmd)
            });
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
        let hole_slot = (0..lince_world::gpu::HOLE_SLOTS)
            .find(|&k| {
                !self
                    .spatial
                    .views
                    .iter()
                    .any(|s| s.world == world && s.hole_slot == k)
            })
            .unwrap_or(lince_world::gpu::HOLE_SLOTS - 1);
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
            drew_moving: false,
            predicted: 0.0,
            clouds: Vec::new(),
            over_shows: None,
            over_pending: None,
            redraw_over: false,
            sh: false,
            shadow_draw: Vec::new(),
            shadow_turn: 0,
            shadow_layer: [None; MAX_SHADOWS],
            ctl: Default::default(),
            hole_slot,
            layer_wait: None,
            layer_failed_at: None,
            waiting_since: None,
        });
        self.shell.views[view as usize].list_dirty = true;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
        if matches!(self.gfx, super::gfx::Gfx::Vulkan(_)) && memory::worker_on() {
            let k = self.spatial.views.len() - 1;
            let target = self.shell.views[view as usize].target;
            self.view_memory(
                k,
                [target.width() as u32, target.height() as u32],
                crate::time::now_ns(),
                false,
            );
        }
        self.sync_statics(world);
    }

    /// Makes spatial view `view` flat again (the Program leaves 3D on a view, to switch its
    /// workspace or to show it flat): its spatial state goes — the layer's textures and images and
    /// its order buffers retire past their frames — and its placements are drawn flat from the next
    /// frame. The World stays, for the next `set_spatial`.
    pub fn set_flat(&mut self, view: u32) {
        let Some(i) = self.spatial.views.iter().position(|s| s.view == view) else {
            return;
        };
        let mut sv = self.spatial.views.remove(i);
        let serial = self.serial;
        if let super::gfx::Gfx::Vulkan(vk) = &mut self.gfx
            && let Some(old) = sv.layer.take()
        {
            for tex in [old.tex_colour, old.tex_depth, old.tex_over] {
                vk.bindings.textures.drop_texture(tex, serial);
            }
            self.spatial.retired.push((serial, Box::new(old)));
        }
        for vc in sv.clouds.drain(..) {
            if let Some(d) = vc.gpu {
                self.spatial.retired.push((serial, Box::new(d)));
            }
        }
        if let Some(v) = self.shell.views.get_mut(view as usize) {
            v.list_dirty = true;
            v.placements_changed = true;
            let o = v.output as usize;
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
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

    /// The GPU objects of spatial view `k` (its index among the spatial views), asked of the 3D
    /// worker on first use and as they grow (DW-26): its world's buffers, its clouds', its layer,
    /// its order buffers. A view that waited `memory::WAIT_MAX_NS` for them gets what is still
    /// missing made here, as before DW-26. Order buffers whose sets name buffers the world has
    /// outgrown get new sets over the same order buffers (DW-12). Nothing on the null backend.
    fn ensure_world_gpu(&mut self, k: usize, target: crate::geom::IRect) {
        let now = crate::time::now_ns();
        let (serial, completed) = (self.serial, self.last_completed);
        {
            let Stage { gfx, spatial, .. } = self;
            let super::gfx::Gfx::Vulkan(vk) = gfx else {
                return;
            };
            let Spatial {
                worlds,
                views,
                retired,
                clock,
                clock_opened,
                ..
            } = spatial;
            if !*clock_opened {
                *clock = clock::GpuClock::open(vk.gpu.info().drm_primary);
                *clock_opened = true;
            }
            retired.retain(|(s, _)| *s > completed);
            if let Some(scene) = worlds.get_mut(views[k].world)
                && let Some((f, old)) = scene.settle_growth(serial)
            {
                retired.push((f, Box::new(old)));
            }
        }
        let size = [target.width() as u32, target.height() as u32];
        if self.view_memory(k, size, now, true) == ViewMemory::Overdue {
            self.make_view_memory_now(k);
        }
        if !memory::worker_on() {
            self.make_queued_now();
        }
        let Stage { gfx, spatial, .. } = self;
        let super::gfx::Gfx::Vulkan(vk) = gfx else {
            return;
        };
        let super::gfx::VulkanGfx {
            frames,
            bindings,
            pipelines,
            ..
        } = &mut **vk;
        let Some(world_pipelines) = pipelines.world.as_ref() else {
            return;
        };
        let staging = frames.staging_ring().buffer.handle;
        let Spatial {
            worlds,
            views,
            retired,
            memory,
            ..
        } = spatial;
        let sv = &mut views[k];
        let Some(scene) = worlds.get_mut(sv.world) else {
            return;
        };
        if sv.layer.as_ref().is_some_and(|l| l.size != size)
            && let Some(old) = sv.layer.take()
        {
            for tex in [old.tex_colour, old.tex_depth, old.tex_over] {
                bindings.textures.drop_texture(tex, serial);
            }
            retired.push((serial, Box::new(old)));
            for vc in sv.clouds.iter_mut() {
                if let Some(d) = vc.gpu.take() {
                    retired.push((serial, Box::new(d)));
                }
                (vc.uploaded_serial, vc.uploaded_n, vc.upload_pending) = (0, 0, None);
            }
            (sv.layer_shows, sv.over_shows, sv.over_pending) = (None, None, None);
        }
        if let Some(wb) = scene.gpu.as_ref()
            && scene.shadow_layers_wanted > wb.shadow_layers()
            && scene.shadow_wait.is_none()
        {
            scene.shadow_wait =
                Some(memory.ask(memory::Job::Shadows(scene.shadow_layers_wanted as u32), now));
        }
        sv.clouds
            .resize_with(scene.clouds.len(), ViewCloud::default);
        let arrays = scene.gpu.as_ref().map(|w| w.arrays);
        for (c, vc) in scene.clouds.iter().zip(sv.clouds.iter_mut()) {
            let Some(d) = vc.gpu.as_mut() else {
                continue;
            };
            if Some(d.arrays) == arrays {
                continue;
            }
            let rebound = match (scene.gpu.as_ref(), c.gpu.as_ref(), sv.layer.as_ref()) {
                (Some(wb), Some(cb), Some(layer)) => {
                    d.rebind(world_pipelines, staging, wb, cb, layer)
                }
                _ => Err(crate::gpu::GpuError::Missing(
                    "a world, a cloud or a layer".into(),
                )),
            };
            match rebound {
                Ok(old) => retired.push((serial, Box::new(old))),
                Err(_) => {
                    if let Some(d) = vc.gpu.take() {
                        retired.push((serial, Box::new(d)));
                    }
                }
            }
            (vc.uploaded_serial, vc.uploaded_n, vc.upload_pending) = (0, 0, None);
        }
        let mut asked = false;
        for (c, vc) in scene.clouds.iter().zip(sv.clouds.iter_mut()) {
            if vc.gpu.is_none()
                && vc.order_wait.is_none()
                && !c.gone
                && c.gpu.is_some()
                && scene.gpu.is_some()
                && sv.layer.is_some()
            {
                vc.order_wait = Some(memory.ask(memory::Job::Order(ORDER_CAPACITY), now));
                asked = true;
            }
        }
        if asked && !memory::worker_on() {
            self.make_queued_now();
        }
    }

    /// `LINCE_STAGE_WORLD_WORKER=off` (before-and-after runs): the jobs asked so far, made here and
    /// now and landed, as before DW-26 — in the frame that asks.
    pub(super) fn make_queued_now(&mut self) {
        let super::gfx::Gfx::Vulkan(vk) = &self.gfx else {
            return;
        };
        let gpu = vk.gpu.clone();
        for (ticket, job) in self.spatial.memory.take_queue() {
            let t0 = crate::time::now_ns();
            let made = memory::make(&gpu, job);
            self.land_memory(memory::Done {
                ticket,
                job,
                made,
                ns: crate::time::now_ns().saturating_sub(t0),
            });
        }
    }

    /// Whether spatial view `k`, of `size` device px, has what its frame draws with — its World's
    /// buffers and a layer of its size — asking the 3D worker for what it lacks (DW-26). Nothing is
    /// waited for after the worker failed to make it (asked again `memory::RETRY_NS` later).
    /// `holding`: its output would be held back for it (a compose), so the wait counts towards
    /// `memory::WAIT_MAX_NS`; an early ask (`set_spatial`) only asks.
    fn view_memory(&mut self, k: usize, size: [u32; 2], now: Ns, holding: bool) -> ViewMemory {
        let Spatial {
            worlds,
            views,
            memory,
            ..
        } = &mut self.spatial;
        let Some(sv) = views.get_mut(k) else {
            return ViewMemory::Ready;
        };
        let Some(scene) = worlds.get_mut(sv.world) else {
            return ViewMemory::Ready;
        };
        scene.want_gpu(memory, true, now);
        let fits = sv.layer.as_ref().is_some_and(|l| l.size == size);
        if !fits
            && sv.layer_wait.is_none()
            && sv
                .layer_failed_at
                .is_none_or(|t| now.saturating_sub(t) >= memory::RETRY_NS)
        {
            sv.layer_wait = Some(memory.ask(memory::Job::Layer(size), now));
        }
        let world_ok = scene.gpu.is_some() || scene.mem_wait.is_none();
        let layer_ok = fits || sv.layer_wait.is_none();
        if world_ok && layer_ok {
            if let Some(t0) = sv.waiting_since.take() {
                memory.stats.waited_ns_max = memory.stats.waited_ns_max.max(now.saturating_sub(t0));
            }
            return ViewMemory::Ready;
        }
        if !holding {
            return ViewMemory::Waiting;
        }
        let since = *sv.waiting_since.get_or_insert(now);
        if now.saturating_sub(since) >= memory::WAIT_MAX_NS {
            ViewMemory::Overdue
        } else {
            ViewMemory::Waiting
        }
    }

    /// What spatial view `k` still waits for after `memory::WAIT_MAX_NS` — its World's first
    /// buffers, its layer — made here on the Stage thread and landed as the worker's would be (the
    /// path before DW-26; the worker's own result, when it comes, finds nobody waiting).
    fn make_view_memory_now(&mut self, k: usize) {
        let super::gfx::Gfx::Vulkan(vk) = &self.gfx else {
            return;
        };
        let gpu = vk.gpu.clone();
        let Some(sv) = self.spatial.views.get(k) else {
            return;
        };
        let world = self
            .spatial
            .worlds
            .get(sv.world)
            .and_then(|w| w.mem_wait)
            .filter(|w| matches!(w.job, memory::Job::World(_)));
        for w in world.into_iter().chain(sv.layer_wait) {
            let t0 = crate::time::now_ns();
            let made = memory::make(&gpu, w.job);
            self.spatial.memory.stats.fallbacks += 1;
            self.land_memory(memory::Done {
                ticket: w.ticket,
                job: w.job,
                made,
                ns: crate::time::now_ns().saturating_sub(t0),
            });
        }
    }

    /// Whether output `o` may compose (render's compose asks it before composing an output with a
    /// spatial view, beside the late pipelines: DR-24, DW-26): the 3D worker's results landed
    /// first, what its spatial views lack asked for. True at once with no GPU, and once a view has
    /// waited `memory::WAIT_MAX_NS` (its frame then makes what is missing itself).
    pub(crate) fn spatial_memory_ready(&mut self, o: usize) -> bool {
        if !matches!(self.gfx, super::gfx::Gfx::Vulkan(_)) || !memory::worker_on() {
            return true;
        }
        self.on_memory_results();
        let now = crate::time::now_ns();
        let mut ready = true;
        for i in 0..self.outputs[o].views.len() {
            let vi = self.outputs[o].views[i];
            let Some(k) = self.spatial.views.iter().position(|s| s.view == vi) else {
                continue;
            };
            let Some(target) = self.shell.views.get(vi as usize).map(|v| v.target) else {
                continue;
            };
            if self.view_memory(
                k,
                [target.width() as u32, target.height() as u32],
                now,
                true,
            ) == ViewMemory::Waiting
            {
                ready = false;
            }
        }
        if !ready {
            self.spatial.memory.stats.deferred += 1;
        }
        ready
    }

    /// The 3D worker's results, each landed where its ticket waits (DW-26). Whether anything
    /// landed (results waiting for the world pipelines do not count).
    pub(crate) fn on_memory_results(&mut self) -> bool {
        let mut any = false;
        for d in self.spatial.memory.take_done() {
            any |= self.land_memory(d);
        }
        any
    }

    /// One result of the 3D worker, landed where its ticket waits (DW-26): a World's buffers with
    /// their samplers and sets, a growth (the next frame copies the old contents in, DW-12), the
    /// grown shadow maps (DW-24), a view's layer with its texture slots (the old one retired, the
    /// view's order buffers given sets over its depth), a cloud's buffers, an order buffer with its
    /// set. A result nobody waits for any more is dropped: no frame named it. One that needs the
    /// world pipelines before the late Prep step made them waits for them (DR-24). Whether it
    /// landed.
    fn land_memory(&mut self, d: memory::Done) -> bool {
        let now = crate::time::now_ns();
        let serial = self.serial;
        let (damage_world, damage_view) = {
            let Stage {
                gfx,
                spatial,
                shell,
                ..
            } = self;
            let super::gfx::Gfx::Vulkan(vk) = gfx else {
                return false;
            };
            let super::gfx::VulkanGfx {
                frames,
                bindings,
                pipelines,
                gpu,
            } = &mut **vk;
            let d = match d.made {
                Ok(memory::Made::Ring(ring)) => {
                    frames.pin_staging_with(ring, bindings);
                    if world_log() {
                        eprintln!(
                            "world-log {now} staging ring landed: {} µs on the worker",
                            d.ns / 1000
                        );
                    }
                    return true;
                }
                made => memory::Done { made, ..d },
            };
            if matches!(d.job, memory::Job::Ring(_)) {
                eprintln!(
                    "lince-stage: the 3D worker could not make the staging ring: {}",
                    d.made
                        .as_ref()
                        .err()
                        .map_or(String::new(), |e| e.to_string())
                );
                return false;
            }
            let Some(pipes) = pipelines.world.as_ref() else {
                spatial.memory.parked.push(d);
                return false;
            };
            // The ring usually arrived first on the worker. With the
            // worker disabled, or after an allocation failure there,
            // pin it now. A failed fallback cannot publish a descriptor
            // naming a ring that can still move. Retire its ticket via
            // the same failure handling as a failed memory job.
            let d = if d.made.is_ok()
                && let Err(error) =
                    frames.pin_staging(super::compose::WORLD_STAGING_BYTES, bindings)
            {
                spatial.memory.stats.failed += 1;
                memory::Done {
                    made: Err(error),
                    ..d
                }
            } else {
                d
            };
            let staging = frames.staging_ring().buffer.handle;
            let empty = bindings.textures.empty_view();
            if spatial.scale.wait.is_some_and(|w| w.ticket == d.ticket) {
                spatial.scale.wait = None;
                if let Ok(memory::Made::World(m)) = d.made {
                    spatial.scale.bytes = m.bytes();
                    spatial.scale.allocations += 1;
                    spatial.scale.gpu =
                        WorldBuffers::from_memory(gpu, pipes, staging, empty, m).ok();
                }
                self.damage_new_scale_layers();
                return true;
            }
            if let Some(entry) = spatial
                .scale
                .views
                .values_mut()
                .find(|e| e.wait.is_some_and(|w| w.ticket == d.ticket))
            {
                entry.wait = None;
                if let Ok(memory::Made::Layer(m)) = d.made {
                    entry.target_bytes = m.bytes();
                    entry.layer = WorldLayerGpu::from_memory(&mut bindings.textures, m).ok();
                }
                self.damage_new_scale_layers();
                return true;
            }
            let Spatial {
                worlds,
                views,
                memory,
                retired,
                ..
            } = spatial;
            let ticket = d.ticket;
            let waits = |w: &Option<memory::Wait>| w.is_some_and(|w| w.ticket == ticket);
            let (mut damage_world, mut damage_view, mut stale) = (None, None, false);
            match d.made {
                Err(e) => {
                    eprintln!("lince-stage: the 3D worker could not make {:?}: {e}", d.job);
                    match d.job {
                        memory::Job::World(_) => {
                            if let Some(s) = worlds.iter_mut().find(|w| waits(&w.mem_wait)) {
                                (s.mem_wait, s.mem_failed_at) = (None, Some(now));
                            }
                        }
                        memory::Job::Grow { .. } => {
                            if let Some(s) = worlds.iter_mut().find(|w| waits(&w.mem_wait)) {
                                s.mem_wait = None;
                                s.grow_failed = Some(s.needs());
                            }
                        }
                        memory::Job::Shadows(_) => {
                            if let Some(s) = worlds.iter_mut().find(|w| waits(&w.shadow_wait)) {
                                s.shadow_wait = None;
                                s.shadow_layers_wanted =
                                    s.gpu.as_ref().map_or(MAX_SHADOWS, |b| b.shadow_layers());
                            }
                        }
                        memory::Job::Layer(_) => {
                            if let Some(v) = views.iter_mut().find(|v| waits(&v.layer_wait)) {
                                (v.layer_wait, v.layer_failed_at) = (None, Some(now));
                            }
                        }
                        memory::Job::Cloud { .. } => {
                            for c in worlds
                                .iter_mut()
                                .flat_map(|w| w.clouds.iter_mut())
                                .filter(|c| waits(&c.mem_wait))
                            {
                                c.mem_wait = None;
                            }
                        }
                        memory::Job::Order(_) => {
                            for vc in views
                                .iter_mut()
                                .flat_map(|v| v.clouds.iter_mut())
                                .filter(|vc| waits(&vc.order_wait))
                            {
                                vc.order_wait = None;
                            }
                        }
                        memory::Job::Ring(_) => {}
                    }
                }
                Ok(memory::Made::Ring(_)) => {}
                Ok(memory::Made::World(m)) => {
                    match worlds.iter().position(|w| waits(&w.mem_wait)) {
                        Some(k) => {
                            let scene = &mut worlds[k];
                            scene.mem_wait = None;
                            if scene.gpu.is_some() {
                                stale = true;
                            } else {
                                let bytes = m.bytes();
                                match WorldBuffers::from_memory(gpu, pipes, staging, empty, m) {
                                    Ok(mut wb) => {
                                        if scene
                                            .textures
                                            .iter()
                                            .any(|t| *t != ash::vk::ImageView::null())
                                            && let Ok(old) = wb.set_textures(
                                                pipes,
                                                staging,
                                                empty,
                                                &scene.textures,
                                            )
                                        {
                                            retired.push((serial, Box::new(old)));
                                        }
                                        scene.gpu = Some(wb);
                                    }
                                    Err(e) => {
                                        eprintln!(
                                            "lince-stage: a world's buffers could not be set up: {e}"
                                        );
                                        scene.mem_failed_at = Some(now);
                                    }
                                }
                                let here = crate::time::now_ns().saturating_sub(now);
                                scene.buffers_ns_max = scene.buffers_ns_max.max(here);
                                if world_log() {
                                    eprintln!(
                                        "world-log {now} buffers landed: {:.1} MB, {} µs on the worker, {} µs here",
                                        bytes as f64 / 1e6,
                                        d.ns / 1000,
                                        here / 1000
                                    );
                                }
                                damage_world = Some(k);
                            }
                        }
                        None => stale = true,
                    }
                }
                Ok(memory::Made::Grow(fresh)) => {
                    match worlds.iter().position(|w| waits(&w.mem_wait)) {
                        Some(k) => {
                            let scene = &mut worlds[k];
                            scene.mem_wait = None;
                            let need = scene.needs();
                            let bytes: u64 = fresh.iter().flatten().map(|b| b.size()).sum();
                            match scene
                                .gpu
                                .as_mut()
                                .map(|wb| wb.grow_with(pipes, staging, empty, fresh))
                            {
                                Some(Ok(old)) => {
                                    (scene.grow_from, scene.grow_failed) = (Some(old), None);
                                    scene.grows += 1;
                                    let here = crate::time::now_ns().saturating_sub(now);
                                    scene.buffers_ns_max = scene.buffers_ns_max.max(here);
                                    if world_log() {
                                        eprintln!(
                                            "world-log {now} buffers grown: {:.1} MB, {} µs on the worker, {} µs here",
                                            bytes as f64 / 1e6,
                                            d.ns / 1000,
                                            here / 1000
                                        );
                                    }
                                    damage_world = Some(k);
                                }
                                Some(Err(e)) => {
                                    eprintln!("lince-stage: a world's buffers could not grow: {e}");
                                    scene.grow_failed = Some(need);
                                }
                                None => stale = true,
                            }
                        }
                        None => stale = true,
                    }
                }
                Ok(memory::Made::Shadows(img)) => match worlds
                    .iter()
                    .position(|w| waits(&w.shadow_wait))
                {
                    Some(k) => {
                        let scene = &mut worlds[k];
                        scene.shadow_wait = None;
                        match scene
                            .gpu
                            .as_mut()
                            .map(|wb| wb.grow_shadows_with(pipes, staging, empty, img))
                        {
                            Some(Ok(old)) => {
                                retired.push((serial, Box::new(old)));
                                let n = scene
                                    .gpu
                                    .as_ref()
                                    .map_or(MAX_SHADOWS, |wb| wb.shadow_layers());
                                scene.shadow_holds = vec![None; n];
                                scene.shadow_users = vec![(u32::MAX, 0); n];
                                scene.shadow_culled.resize_with(n, cull::Culled::default);
                                scene.shadow_pending.clear();
                                for other in views.iter_mut().filter(|v| v.world == k) {
                                    other.shadow_layer = [None; MAX_SHADOWS];
                                }
                                if world_log() {
                                    eprintln!("world-log {now} shadow maps grown to {n} layers");
                                }
                                damage_world = Some(k);
                            }
                            Some(Err(e)) => {
                                eprintln!("lince-stage: a world's shadow maps could not grow: {e}");
                                scene.shadow_layers_wanted = scene
                                    .gpu
                                    .as_ref()
                                    .map_or(MAX_SHADOWS, |b| b.shadow_layers());
                            }
                            None => stale = true,
                        }
                    }
                    None => stale = true,
                },
                Ok(memory::Made::Layer(m)) => match views.iter().position(|v| waits(&v.layer_wait))
                {
                    Some(k) => {
                        let sv = &mut views[k];
                        sv.layer_wait = None;
                        let want = shell
                            .views
                            .get(sv.view as usize)
                            .map(|v| [v.target.width() as u32, v.target.height() as u32]);
                        if want != Some(m.size()) {
                            stale = true;
                        } else {
                            if let Some(old) = sv.layer.take() {
                                for tex in [old.tex_colour, old.tex_depth, old.tex_over] {
                                    bindings.textures.drop_texture(tex, serial);
                                }
                                retired.push((serial, Box::new(old)));
                            }
                            match WorldLayerGpu::from_memory(&mut bindings.textures, m) {
                                Ok(layer) => sv.layer = Some(layer),
                                Err(e) => {
                                    eprintln!(
                                        "lince-stage: a world layer could not be set up: {e}"
                                    );
                                    sv.layer_failed_at = Some(now);
                                }
                            }
                            (sv.layer_shows, sv.over_shows, sv.over_pending) = (None, None, None);
                            let scene = worlds.get(sv.world);
                            for (c, vc) in sv.clouds.iter_mut().enumerate() {
                                let Some(dr) = vc.gpu.as_mut() else {
                                    continue;
                                };
                                let rebound = match (
                                    scene.and_then(|s| s.gpu.as_ref()),
                                    scene
                                        .and_then(|s| s.clouds.get(c))
                                        .and_then(|c| c.gpu.as_ref()),
                                    sv.layer.as_ref(),
                                ) {
                                    (Some(wb), Some(cb), Some(layer)) => {
                                        dr.rebind(pipes, staging, wb, cb, layer)
                                    }
                                    _ => Err(crate::gpu::GpuError::Missing(
                                        "a world, a cloud or a layer".into(),
                                    )),
                                };
                                match rebound {
                                    Ok(old) => retired.push((serial, Box::new(old))),
                                    Err(_) => {
                                        if let Some(dr) = vc.gpu.take() {
                                            retired.push((serial, Box::new(dr)));
                                        }
                                    }
                                }
                                (vc.uploaded_serial, vc.uploaded_n, vc.upload_pending) =
                                    (0, 0, None);
                            }
                            damage_view = Some(sv.view);
                        }
                    }
                    None => stale = true,
                },
                Ok(memory::Made::Cloud(b)) => {
                    let mut b = Some(b);
                    let at = worlds.iter().enumerate().find_map(|(k, w)| {
                        w.clouds
                            .iter()
                            .position(|c| waits(&c.mem_wait))
                            .map(|c| (k, c))
                    });
                    match at {
                        Some((k, c)) => {
                            let cloud = &mut worlds[k].clouds[c];
                            cloud.mem_wait = None;
                            if cloud.gone || cloud.gpu.is_some() {
                                stale = true;
                            } else {
                                cloud.gpu = b.take();
                                damage_world = Some(k);
                            }
                        }
                        None => stale = true,
                    }
                }
                Ok(memory::Made::Order(b)) => {
                    let at = views.iter().enumerate().find_map(|(k, v)| {
                        v.clouds
                            .iter()
                            .position(|vc| waits(&vc.order_wait))
                            .map(|c| (k, c))
                    });
                    match at {
                        Some((k, c)) => {
                            let sv = &mut views[k];
                            let scene = worlds.get(sv.world);
                            let (wb, cb) = (
                                scene.and_then(|s| s.gpu.as_ref()),
                                scene
                                    .and_then(|s| s.clouds.get(c))
                                    .and_then(|c| c.gpu.as_ref()),
                            );
                            let vc = &mut sv.clouds[c];
                            vc.order_wait = None;
                            match (vc.gpu.is_none(), wb, cb, sv.layer.as_ref()) {
                                (true, Some(wb), Some(cb), Some(layer)) => {
                                    match SplatDraw::with_order(
                                        gpu, pipes, staging, wb, cb, layer, b,
                                    ) {
                                        Ok(draw) => {
                                            vc.gpu = Some(draw);
                                            (
                                                vc.uploaded_serial,
                                                vc.uploaded_n,
                                                vc.upload_pending,
                                            ) = (0, 0, None);
                                            damage_view = Some(sv.view);
                                        }
                                        Err(e) => {
                                            if splat_log() {
                                                eprintln!(
                                                    "splats: no order buffer for view {}: {e}",
                                                    sv.view
                                                );
                                            }
                                        }
                                    }
                                }
                                _ => stale = true,
                            }
                        }
                        None => stale = true,
                    }
                }
            }
            if stale {
                memory.stats.stale += 1;
            }
            (damage_world, damage_view)
        };
        if let Some(k) = damage_world {
            self.damage_world(k);
            self.damage_flat_views_of(k);
        }
        if let Some(v) = damage_view
            && let Some(o) = self.shell.views.get(v as usize).map(|v| v.output as usize)
        {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
        true
    }

    /// Whether view `v` is spatial.
    pub fn is_spatial(&self, v: u32) -> bool {
        self.spatial.view(v).is_some()
    }

    /// Compose steps 3–8 for spatial view `vi`: the camera, the world list, the governor's tier,
    /// the splat jobs, the faces and their levels, the view uniform. Damages the output while the
    /// camera moves.
    pub(super) fn spatial_frame(
        &mut self,
        o: usize,
        vi: u32,
        t_present: Ns,
        now: Ns,
    ) -> Option<(ViewGpu, crate::geom::IRect)> {
        let (target, output, workspace, px_per_logical, label_ctx) = {
            let v = self.shell.views.get(vi as usize)?;
            (
                v.target,
                v.output as usize,
                v.workspace,
                v.px_per_logical,
                v.label_ctx,
            )
        };
        let k = self.spatial.views.iter().position(|s| s.view == vi)?;
        {
            let sv = &mut self.spatial.views[k];
            if let Some((path, t0)) = &sv.path {
                let t = (t_present.saturating_sub(*t0) as f64 * 1e-9) as f32;
                let t = t % path.duration().max(1e-3);
                let cam = path.camera(
                    t,
                    sv.camera.fov_y,
                    target.width() as f32 / target.height().max(1) as f32,
                );
                if !same_camera(&cam, &sv.camera) {
                    sv.camera = cam;
                    sv.last_move = now;
                }
            }
        }
        let (cam_now, world_now) = (self.spatial.views[k].camera, self.spatial.views[k].world);
        self.records_frame(world_now, &cam_now, now);
        if self.spatial.views[k].path.is_none() {
            self.camera_frame(
                k,
                vi,
                t_present,
                now,
                px_per_logical,
                [target.width() as f32, target.height() as f32],
            );
        }
        self.ensure_world_gpu(k, target);
        let submitted = self.serial;
        self.splats_settle(k, submitted);
        let moving = self.spatial.moving(vi, now);
        self.spatial.views[k].drew_moving = moving;
        let resting = !moving;
        let (cam, world_i) = (self.spatial.views[k].camera, self.spatial.views[k].world);
        let view_px = target.width() as f64 * target.height() as f64;
        let Spatial {
            worlds,
            views,
            worker,
            clock,
            ..
        } = &mut self.spatial;
        let scene = worlds.get_mut(world_i)?;
        cull::cull_view(
            &scene.world,
            &scene.meshes,
            &cam,
            target.height() as f32,
            &mut scene.scratch,
            &mut scene.culled,
        );
        instances::cull_view(
            &scene.world,
            &scene.meshes,
            &cam,
            target.height() as f32,
            &mut scene.inst_scratch,
            &mut scene.inst_culled,
        );
        let mut triangles = scene.culled.triangles;
        for (t, i) in triangles.iter_mut().zip(scene.inst_culled.triangles) {
            *t += i;
        }
        let covered = scene.culled.covered_px + scene.inst_culled.covered_px;
        let overdraw = (covered / view_px.max(1.0)).clamp(1.0, 4.0);
        let serials = scene.world.serials;
        let uploads = scene.uploads;
        let sv = &mut views[k];
        let mut load: SplatLoad = [(0.0, 0.0); 5];
        for vc in &sv.clouds {
            if let Some(f) = &vc.latest {
                for (l, t) in load.iter_mut().zip(f.per_tier.iter()) {
                    l.0 += t.splats as f64;
                    l.1 += t.fragments as f64;
                }
            }
        }
        sv.culled_uploads = uploads;
        sv.shadow_draw.clear();
        let mut stale: Vec<(ShadowPlan, usize)> = Vec::new();
        let mut shadow_ns = 0.0;
        let (mut caster_triangles, mut map_texels) = (0.0f64, 0.0f64);
        let frame = self.serial + 1;
        if shadows_enabled() && scene.gpu.is_some() {
            let plans = lince_world::shadow::plan(&scene.world, &cam, &ShadowSettings::default());
            let mut planned = [false; MAX_SHADOWS];
            let mut claimed: Vec<usize> = Vec::with_capacity(MAX_SHADOWS);
            for p in plans {
                let slot = (p.layer as usize).min(MAX_SHADOWS - 1);
                planned[slot] = true;
                if let Some(l) = (0..scene.shadow_holds.len()).find(|&l| {
                    !claimed.contains(&l)
                        && scene.shadow_holds[l]
                            .as_ref()
                            .is_some_and(|h| h.serves(&p, &serials))
                }) {
                    sv.shadow_layer[slot] = Some(l);
                    scene.shadow_users[l] = (vi, frame);
                    claimed.push(l);
                    continue;
                }
                let l = match pick_shadow_layer(
                    &scene.shadow_users,
                    vi,
                    sv.shadow_layer[slot],
                    slot,
                    frame,
                    &claimed,
                ) {
                    Some(l) => {
                        scene.shadow_users[l] = (vi, frame);
                        l
                    }
                    None => {
                        scene.shadow_layers_wanted = SHADOW_LAYERS_MAX;
                        slot
                    }
                };
                claimed.push(l);
                stale.push((p, l));
            }
            for (slot, on) in planned.iter().enumerate() {
                if !on {
                    sv.shadow_layer[slot] = None;
                }
            }
            if moving && stale.len() > 1 {
                let pick = sv.shadow_turn % stale.len();
                sv.shadow_turn = sv.shadow_turn.wrapping_add(1);
                stale = vec![stale.swap_remove(pick)];
            }
            for (p, l) in &stale {
                if let Some(out) = scene.shadow_culled.get_mut(*l) {
                    cull::cull(
                        &scene.world,
                        &scene.meshes,
                        &p.list,
                        cull::Purpose::Shadow,
                        &mut scene.scratch,
                        out,
                    );
                    shadow_ns += out.triangles[0] as f64 * NS_PER_CASTER_TRIANGLE
                        + (p.size as f64).powi(2) * NS_PER_SHADOW_TEXEL;
                    caster_triangles += out.triangles[0] as f64;
                    map_texels += (p.size as f64).powi(2);
                }
            }
        }
        let with_maps: [f64; 5] = SPATIAL_TIERS.map(|t| if t.3 > 0 { shadow_ns } else { 0.0 });
        let extra = if shadows_in_choose() {
            with_maps
        } else {
            [0.0; 5]
        };
        sv.governor.set_clock(if clock_rule() {
            clock.as_ref().map_or(0, |c| c.requested_mhz())
        } else {
            0
        });
        let best = (sv
            .governor
            .choose(&triangles, view_px, overdraw, &load, &extra, false)
            + sv.governor.overrun_steps(now, self.last_completed))
        .min(SPATIAL_TIERS.len() - 1);
        let tier = if resting {
            let refined = sv
                .governor
                .choose(&triangles, view_px, overdraw, &load, &extra, true);
            match sv.layer_shows {
                Some((c, t, _, _)) if same_camera(&c, &cam) && t <= refined => t,
                _ => refined,
            }
        } else {
            best
        };
        sv.tier = tier;
        sv.predicted = sv
            .governor
            .predict(tier, &triangles, view_px, overdraw, &load)
            + sv.governor.scaled(with_maps[tier]);
        sv.redraw_layer = match sv.layer_shows {
            Some((c, t, s, u)) => {
                !same_camera(&c, &cam)
                    || t != tier
                    || s != serials
                    || u != uploads
                    || sv.layer.as_ref().is_none_or(|l| !l.ready)
            }
            None => true,
        };
        if SPATIAL_TIERS[tier].3 > 0 {
            for (p, l) in &stale {
                sv.shadow_layer[(p.layer as usize).min(MAX_SHADOWS - 1)] = Some(*l);
                if let Some(u) = scene.shadow_users.get_mut(*l) {
                    *u = (vi, frame);
                }
            }
            sv.shadow_draw = stale;
        }
        if !sv.shadow_draw.is_empty() {
            sv.redraw_layer = true;
        }
        sv.sh = tier == 0 || resting;
        let mut serial_sum = 0u64;
        let mut colour_sum = 0u64;
        let mut any_order = false;
        for (c, (cloud, vc)) in scene
            .clouds
            .iter_mut()
            .zip(sv.clouds.iter_mut())
            .enumerate()
        {
            if cloud.gone
                || scene
                    .world
                    .get(cloud.object)
                    .is_none_or(|o| o.kind != ObjectKind::Splats)
            {
                (vc.latest, vc.in_flight, vc.uploaded_n, vc.upload_pending) = (None, None, 0, None);
                serial_sum += vc.latest_serial;
                colour_sum += cloud.colour_frames;
                continue;
            }
            cloud.residency.frames_completed(self.last_completed);
            cloud.colour.frames_completed(self.last_completed);
            if vc.refine && cloud.residency.waiting() == 0 {
                vc.trigger.invalidate();
                vc.refine = false;
            }
            let due = vc.trigger.due(&cam) || (resting && vc.cut_tier > tier);
            if due
                && vc.in_flight.is_none()
                && let Some(w) = worker.as_ref()
                && let Some(tx) = w.tx.as_ref()
                && let Some(pose) = scene.world.get(cloud.object).map(|o| o.pose)
                && let Some(data) = cloud.cloud.clone()
            {
                let n_chunks = data.header.n_chunks as usize;
                let slots: Vec<u32> = (0..n_chunks as u32)
                    .map(|i| cloud.residency.slot(i).unwrap_or(NO_SLOT))
                    .collect();
                let params = CutParams::new(cam, target.height() as f32, DEFAULT_BUDGET, tier);
                vc.generation += 1;
                let job = SplatJob {
                    view: vi,
                    world: world_i,
                    cloud: c,
                    generation: vc.generation,
                    data,
                    pose,
                    kind: JobKind::Cut(params),
                    slots,
                };
                if tx.send(WorkerJob::Splat(job)).is_ok() {
                    vc.in_flight = Some(vc.generation);
                    let dist = vc
                        .latest
                        .as_ref()
                        .map_or_else(|| (pose.pos - cam.pos).length() as f32, |f| f.depth_ref);
                    vc.trigger.started(&cam, dist);
                    vc.cut_tier = tier;
                }
            }
            if let Some(f) = &vc.latest {
                cloud.residency.touch(&f.cut, self.serial + 1);
                if sv.sh {
                    cloud.colour.request(&f.cut);
                    cloud.colour.touch(&f.cut, self.serial + 1);
                }
                any_order |= f.n > 0;
            }
            serial_sum += vc.latest_serial;
            colour_sum += cloud.colour_frames;
        }
        let key = OverKey {
            camera: cam,
            tier,
            results: serial_sum,
            colour: colour_sum,
            sh: sv.sh,
        };
        sv.redraw_over = any_order
            && (sv.over_shows.is_none_or(|(k, _)| k != key)
                || sv.layer.as_ref().is_none_or(|l| !l.over_ready));
        if governor_log() {
            let (s, _, over_scale, taps, _) = SPATIAL_TIERS[tier];
            let maps = sv.shadow_draw.len();
            sv.governor.next_terms = Some(FrameTerms {
                tier: tier as u8,
                layer: sv.redraw_layer,
                over: sv.redraw_over,
                triangles: triangles[tier] as f64,
                fill_px: view_px * (s * s) as f64 * overdraw,
                taps: taps as u8,
                splats: load[tier].0,
                splat_px: load[tier].1 * ((s * over_scale) * (s * over_scale)) as f64,
                maps: maps as u8,
                caster_triangles: if maps > 0 { caster_triangles } else { 0.0 },
                map_texels: if maps > 0 { map_texels } else { 0.0 },
                view_px,
                ..FrameTerms::default()
            });
        }
        if !any_order && sv.over_shows.is_some_and(|s| s.1) {
            sv.over_shows = None;
            sv.redraw_over = false;
            self.outputs[output].damage.add_full();
        }
        let redraw = sv.redraw_layer || sv.redraw_over;
        let scale = SPATIAL_TIERS[tier].0;
        self.spatial_faces(vi, workspace, &cam, target, px_per_logical);
        self.effects_frame(vi, now);
        self.effects_material_frame(world_i, vi);
        let moved = !self.spatial.motion.is_empty() && self.motion_frame(k, world_i, vi, t_present);
        if redraw || moved {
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
            viewport: [
                target.x0 as f32,
                target.y0 as f32,
                target.width() as f32,
                target.height() as f32,
            ],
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

    /// Once a turn, whether or not a view still composes a world (DW-12): copies into grown buffers
    /// settled; the object slots and mesh ranges that completed frames freed made reusable; and
    /// the GPU objects no frame can read any more dropped (a flat view's, a removed world's).
    fn spatial_turn(&mut self) {
        for k in 0..self.spatial.worlds.len() {
            self.release_gone_clouds(k);
        }
        let (submitted, completed) = (self.serial, self.last_completed);
        let Spatial {
            worlds,
            retired,
            assets,
            ..
        } = &mut self.spatial;
        for scene in worlds.iter_mut() {
            if let Some((f, old)) = scene.settle_growth(submitted) {
                retired.push((f, Box::new(old)));
            }
            scene.world.frames_completed(completed);
            scene.meshes.frames_completed(completed);
        }
        retired.retain(|(s, _)| *s > completed);
        assets.release_unused();
        let Stage {
            gfx,
            spatial,
            links,
            ..
        } = self;
        if let super::gfx::Gfx::Vulkan(vk) = gfx {
            spatial.memory.flush(&vk.gpu, &links.wake);
        }
        spatial.effects.flush(gfx.gpu(), &links.wake);
    }

    /// Clouds of world `k` whose frame object went (their record cleared or replaced, DW-13): their
    /// memory goes now, not with the World. The cloud's buffers and each view's order buffer for it
    /// retire past the last submitted frame, the flat layers showing it go, its residency, chunk
    /// rows and hold on the imported file are dropped (the file itself once nothing holds it,
    /// `Assets::release_unused`). Its index stays, holding nothing, so no other cloud's index moves.
    /// Whether any went.
    pub(super) fn release_gone_clouds(&mut self, k: usize) -> bool {
        let serial = self.serial;
        let Spatial {
            worlds,
            views,
            retired,
            flat,
            ..
        } = &mut self.spatial;
        let Some(scene) = worlds.get_mut(k) else {
            return false;
        };
        let mut gone = Vec::new();
        for (c, cloud) in scene.clouds.iter_mut().enumerate() {
            if !cloud.gone
                && scene
                    .world
                    .get(cloud.object)
                    .is_none_or(|o| o.kind != ObjectKind::Splats)
            {
                cloud.release(serial, retired);
                gone.push(c);
            }
        }
        if gone.is_empty() {
            return false;
        }
        for sv in views.iter_mut().filter(|v| v.world == k) {
            for &c in &gone {
                if let Some(vc) = sv.clouds.get_mut(c) {
                    if let Some(d) = vc.gpu.take() {
                        retired.push((serial, Box::new(d)));
                    }
                    let generation = vc.generation;
                    *vc = ViewCloud {
                        generation,
                        ..ViewCloud::default()
                    };
                }
            }
        }
        let layers: Vec<usize> = flat
            .iter()
            .enumerate()
            .filter(|(_, f)| f.world == k && gone.contains(&f.cloud))
            .map(|(i, _)| i)
            .collect();
        for li in layers.into_iter().rev() {
            self.remove_flat_layer(li);
        }
        self.damage_world(k);
        true
    }

    /// What frames recorded for spatial view `k` holds only if they were submitted: frames up to
    /// `submitted` were. An `over` drawn, an order copied or chunks planned by a frame that failed
    /// are taken back, so the next frame does them again.
    fn splats_settle(&mut self, k: usize, submitted: u64) {
        let Spatial { worlds, views, .. } = &mut self.spatial;
        let sv = &mut views[k];
        if let Some((serial, shows)) = sv.over_pending.take() {
            sv.over_shows = (serial <= submitted).then_some(shows);
        }
        for vc in &mut sv.clouds {
            if let Some((serial, result, n)) = vc.upload_pending.take()
                && serial <= submitted
            {
                vc.uploaded_serial = result;
                vc.uploaded_n = n;
            }
        }
        let Some(scene) = worlds.get_mut(sv.world) else {
            return;
        };
        for (serial, layer, holds) in std::mem::take(&mut scene.shadow_pending) {
            if let Some(slot) = scene.shadow_holds.get_mut(layer) {
                *slot = (serial <= submitted).then_some(holds);
            }
        }
        for cloud in &mut scene.clouds {
            if let Some((serial, splats, colour)) = cloud.planned.take()
                && serial > submitted
            {
                for c in splats {
                    cloud.residency.forget(c, serial);
                }
                for c in colour {
                    cloud.colour.forget(c, serial);
                }
            }
        }
    }

    /// The splat worker's results: each newest result whose chunks are still where it was sorted
    /// becomes its view's latest (its order goes up in the next frame). Returns whether anything
    /// arrived. Called with the other mail of a turn.
    pub(crate) fn on_splat_results(&mut self) -> bool {
        // Take over the prepared pipelines before retrying parked memory
        // jobs. Landing the last job damages the previously blank image.
        if !self.spatial.scale.views.is_empty() && !self.gfx.world_pipelines_made() {
            let _ = self.gfx.late_pipelines_ready();
        }
        let landed = self.on_memory_results();
        let effects = self.on_effect_results() | self.on_motion_results();
        self.spatial_turn();
        let effects = self.effects_turn(crate::time::now_ns()) || effects;
        let imported = self.on_import_results() || landed || effects;
        let mut done = Vec::new();
        if let Some(w) = self.spatial.worker.as_mut() {
            while let Some(d) = w.rx.recv() {
                done.push(d);
            }
        }
        if done.is_empty() {
            return imported;
        }
        for d in done {
            let frame = match d.result {
                JobResult::Frame(f) => f,
                JobResult::Flat(r) => {
                    self.flat_result(d.view, d.world, d.cloud, d.generation, r, &d.slots);
                    continue;
                }
                JobResult::Tile { key, version, tile } => {
                    self.tile_landed(d.world, key, version, *tile);
                    continue;
                }
                JobResult::Heights { version, tiles } => {
                    self.heights_landed(d.world, version, tiles);
                    continue;
                }
            };
            let Spatial { worlds, views, .. } = &mut self.spatial;
            let Some(sv) = views
                .iter_mut()
                .find(|s| s.view == d.view && s.world == d.world)
            else {
                continue;
            };
            let (Some(vc), Some(cloud)) = (
                sv.clouds.get_mut(d.cloud),
                worlds
                    .get_mut(d.world)
                    .and_then(|w| w.clouds.get_mut(d.cloud)),
            ) else {
                continue;
            };
            if vc.in_flight != Some(d.generation) {
                continue;
            }
            vc.in_flight = None;
            let intact = frame.cut.iter().all(|&c| {
                cloud.residency.slot(c)
                    == d.slots.get(c as usize).copied().filter(|&s| s != NO_SLOT)
            });
            if !intact {
                vc.trigger.invalidate();
                continue;
            }
            cloud.residency.request(&frame.missing);
            vc.refine = !frame.missing.is_empty();
            if splat_log() {
                eprintln!(
                    "splats: view {} cloud {} result {}: {} splats in {} chunks, {} missing, {:.0} fragments at tier 0, {:.2} ms on the worker; resident {} chunks ({} records), {} uploads in {} frames ({} bytes)",
                    d.view,
                    d.cloud,
                    vc.latest_serial + 1,
                    frame.n,
                    frame.cut.len(),
                    frame.missing.len(),
                    frame.pred_fragments,
                    d.elapsed_ns as f64 * 1e-6,
                    cloud.residency.resident_count(),
                    cloud.residency.used_records(),
                    cloud.upload_frames,
                    cloud.upload_frames,
                    cloud.upload_bytes
                );
            }
            vc.latest = Some(frame);
            vc.latest_serial += 1;
            if let Some(o) = self
                .shell
                .views
                .get(d.view as usize)
                .map(|v| v.output as usize)
                && let Some(out) = self.outputs.get_mut(o)
            {
                out.damage.add_full();
                out.dirty = true;
            }
        }
        true
    }

    /// The faces of a spatial view: every member of its workspace whose bounding sphere meets the
    /// frustum, far to near (C9.2), at the level its projected size gives (C3); Demand for what
    /// changed; the draw list rebuilt when the set or a level changed.
    fn spatial_faces(
        &mut self,
        vi: u32,
        workspace: u8,
        cam: &Camera,
        target: crate::geom::IRect,
        px_per_logical: f32,
    ) {
        let frustum = cam.frustum();
        let focal = cam.focal_px(target.height() as f32) as f64;
        let rows: Vec<Row> = self
            .shell
            .workspaces
            .get(workspace as usize)
            .map(|w| w.z_list.clone())
            .unwrap_or_default();
        let pl = &self.shell.placements;
        let mut vis: Vec<(f64, bool, VisRow, i8)> = Vec::with_capacity(rows.len());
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
            if !frustum.sphere(
                lince_world::math::Vec3::new(rel[0] as f32, rel[1] as f32, rel[2] as f32),
                radius as f32,
            ) {
                continue;
            }
            let depth = rel[0] * fwd.x as f64 + rel[1] * fwd.y as f64 + rel[2] * fwd.z as f64;
            let side = 2.0 * (h[0].min(h[1]) * pl.resolved[i].scale) as f64 * focal
                / depth.max(1.0)
                / px_per_logical as f64;
            let lod = if side < 14.0 {
                Lod::Proxy
            } else if side < 60.0 {
                Lod::Summary
            } else {
                Lod::Live
            };
            let scale = (side / (2.0 * h[0].min(h[1]).max(1e-3) as f64)).clamp(0.125, 8.0);
            let parent = match pl.content[i] {
                ContentRef::Native(item) => self.plane_parent_row(item),
                _ => None,
            };
            let order_depth = parent.map_or(depth, |p| {
                let at = pl.resolved[p as usize].pos;
                depth.min(
                    (at[0] - cpos.x) * f64::from(fwd.x)
                        + (at[1] - cpos.y) * f64::from(fwd.y)
                        + (at[2] - cpos.z) * f64::from(fwd.z),
                )
            });
            vis.push((
                order_depth,
                parent.is_some(),
                VisRow {
                    row: r,
                    lod,
                    occluded: false,
                },
                (8.0 * scale.log2()).round() as i8,
            ));
        }
        vis.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        if !self.spatial.moving(vi, crate::time::now_ns()) {
            for &(_, _, v, q) in &vis {
                let slot = v.row as usize;
                if self.spatial.row_scale.len() <= slot {
                    self.spatial.row_scale.resize(slot + 1, 0);
                }
                if self.spatial.row_scale[slot] != q
                    && v.lod >= Lod::Summary
                    && let ContentRef::Native(item) = self.shell.placements.content[slot]
                {
                    self.spatial.row_scale[slot] = q;
                    if self.row_demand.len() <= slot {
                        self.row_demand.resize(slot + 1, 0);
                    }
                    self.row_demand[slot] = v.lod as u8;
                    self.links.ui_tx.send(UiEvent::Demand {
                        item,
                        level: v.lod,
                        scale: (f32::from(q) / 8.0).exp2(),
                        moving: false,
                    });
                    self.counters.demand_events += 1;
                }
            }
        }
        let visible: Vec<VisRow> = vis.into_iter().map(|(_, _, v, _)| v).collect();
        let view = &mut self.shell.views[vi as usize];
        let changed = view.visible.len() != visible.len()
            || view
                .visible
                .iter()
                .zip(&visible)
                .any(|(a, b)| a.row != b.row || a.lod != b.lod);
        if !changed {
            // The same faces at the same levels, but the camera may have gone round to the back
            // of a program's panel (or come back to its front): no list to rebuild, so which
            // windows face the camera is noted here.
            let visible = std::mem::take(&mut self.shell.views[vi as usize].visible);
            self.note_window_facing(vi, &visible);
            self.shell.views[vi as usize].visible = visible;
            return;
        }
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
                let scale = self
                    .spatial
                    .row_scale
                    .get(slot)
                    .map_or(1.0, |&q| (f32::from(q) / 8.0).exp2());
                self.links.ui_tx.send(UiEvent::Demand {
                    item,
                    level,
                    scale,
                    moving: false,
                });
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

/// Bytes of uploads one frame copies at most for a spatial view: mesh data, splat chunks and
/// colour, and the splat order, in that order of priority after the order
/// (`lince_world::mesh::Meshes::take_uploads`, `Residency::plan`; C7's upload budget).
pub const WORLD_UPLOAD_BYTES: u64 = 4 << 20;

/// The colour layer of spatial view `v` for WorldBlit: its texture and its scale.
pub(super) fn layer_blit(spatial: &Spatial, v: u32) -> Option<(u32, f32)> {
    let sv = spatial.view(v)?;
    let layer = sv.layer.as_ref().filter(|l| l.ready)?;
    Some((layer.tex_colour, SPATIAL_TIERS[sv.tier].0))
}

/// The `over` layer of spatial view `v` for OverBlit: its texture and the far corner of the
/// sub-rectangle its pass rendered, in texture coordinates. `None` while it holds no splat.
pub(super) fn over_blit(spatial: &Spatial, v: u32) -> Option<(u32, [f32; 2])> {
    let sv = spatial.view(v)?;
    let layer = sv.layer.as_ref().filter(|l| l.over_ready)?;
    let (key, any) = sv.over_pending.map(|p| p.1).or(sv.over_shows)?;
    if !any {
        return None;
    }
    let (s, _, over_scale, _, _) = SPATIAL_TIERS[key.tier];
    let e = layer.over_extent(s * over_scale);
    Some((
        layer.tex_over,
        [
            e[0] as f32 / layer.over_size[0] as f32,
            e[1] as f32 / layer.over_size[1] as f32,
        ],
    ))
}

/// Compose step 10 for spatial view `v`, before the output pass: the world's staged copies (its
/// tables, its mesh uploads, its splat chunks and the view's splat orders, G3) and, when stale,
/// the layer's opaque pass at the tier's scale and its `over` pass at `s · over_scale` (C9.2).
pub(super) fn record_world(
    enc: &mut crate::gpu::FrameEncoder<'_>,
    spatial: &mut Spatial,
    v: u32,
    target: crate::geom::IRect,
) -> crate::gpu::GpuResult<()> {
    if spatial.view(v).is_none() {
        return flat::record_flat(enc, spatial, v);
    }
    let Spatial {
        worlds,
        views,
        motion,
        ..
    } = spatial;
    let Some(sv) = views.iter_mut().find(|s| s.view == v) else {
        return Ok(());
    };
    let Some(scene) = worlds.get_mut(sv.world) else {
        return Ok(());
    };
    if scene.gpu.is_none() {
        return Ok(());
    }
    let frame = enc.serial();
    let world_k = sv.world;
    let mut left = WORLD_UPLOAD_BYTES;
    for vc in sv.clouds.iter_mut() {
        let (Some(f), Some(draw)) = (vc.latest.as_ref(), vc.gpu.as_ref()) else {
            continue;
        };
        if vc.latest_serial == vc.uploaded_serial
            || vc.upload_pending.is_some_and(|p| p.1 == vc.latest_serial)
        {
            continue;
        }
        let n = (f.order.len() as u64).min(draw.capacity as u64) as usize;
        let bytes = n as u64 * 4;
        if bytes > left {
            continue;
        }
        if n > 0 {
            let src = enc.staging().push_pod(&f.order[f.order.len() - n..], 4)?;
            enc.copy_into(
                &draw.order,
                &[crate::gpu::CopyRegion {
                    src,
                    dst: 0,
                    len: bytes as u32,
                }],
            )?;
        }
        left -= bytes;
        vc.upload_pending = Some((frame, vc.latest_serial, n as u32));
    }
    record_world_data(enc, scene, frame, left)?;
    if sv.redraw_layer {
        motion::record_motion(enc, motion, world_k, scene)?;
    }
    let mut holes = scene.records.as_deref().map(|r| r.holes(sv.camera.pos));
    let slot = sv.hole_slot.min(lince_world::gpu::HOLE_SLOTS - 1);
    let bits = holes.map_or([0; lince_world::gpu::HOLE_WORDS], |h| h.0);
    if scene.holes_shown[slot] != Some(bits)
        && let Some(wb) = scene.gpu.as_ref()
    {
        let src = enc.staging().push_pod(&bits[..], 16)?;
        let dst = (slot * lince_world::gpu::HOLE_WORDS * 4) as u64;
        enc.copy_into(
            &wb.holes,
            &[crate::gpu::CopyRegion {
                src,
                dst,
                len: (bits.len() * 4) as u32,
            }],
        )?;
        scene.holes_shown[slot] = Some(bits);
    }
    if let Some((_, window)) = holes.as_mut() {
        window[2] = slot as f32;
    }
    let Some(wb) = scene.gpu.as_mut() else {
        return Ok(());
    };
    if sv.redraw_layer
        && let Some(layer) = sv.layer.as_mut()
    {
        if !sv.shadow_draw.is_empty() {
            let (index_cap, object_cap) = (
                wb.indices.size() / 4,
                wb.objects.size() / size_of::<lince_world::gpu::ObjectGpu>() as u64,
            );
            let mut maps: Vec<(u32, u32, u32, u32)> = Vec::with_capacity(sv.shadow_draw.len());
            for (p, l) in &sv.shadow_draw {
                let l = *l;
                let Some(culled) = scene.shadow_culled.get(l) else {
                    continue;
                };
                culled.commands(0, &scene.meshes, &mut scene.shadow_cmds);
                scene.shadow_cmds.retain(|c| {
                    let ok = c.instance_count == 1
                        && c.vertex_offset >= 0
                        && (c.first_index as u64 + c.index_count as u64) <= index_cap
                        && (c.first_instance as u64) < object_cap;
                    debug_assert!(ok, "a shadow draw past its buffers: {c:?}");
                    ok
                });
                let view_off = enc
                    .staging()
                    .push_pod(std::slice::from_ref::<ShadowViewGpu>(&p.view), 256)?;
                let cmds_off = if scene.shadow_cmds.is_empty() {
                    0
                } else {
                    enc.staging().push_pod(&scene.shadow_cmds, 4)?
                };
                maps.push((l as u32, view_off, cmds_off, scene.shadow_cmds.len() as u32));
                let light = scene
                    .world
                    .serials
                    .lights
                    .get(p.light)
                    .copied()
                    .unwrap_or(0);
                scene.shadow_pending.push((
                    frame,
                    l,
                    MapHolds {
                        plan: p.clone(),
                        casters: scene.world.serials.casters,
                        light,
                    },
                ));
            }
            let rec = enc.world_recorder()?;
            crate::gpu::world::shadow_maps_init(&rec, wb);
            scene.shadow_redraws += maps.len() as u64;
            for (l, view_off, cmds_off, count) in maps {
                crate::gpu::world::shadow_pass(&rec, wb, l, view_off, cmds_off, count);
            }
        }
        let (s, _, _, taps, lights) = SPATIAL_TIERS[sv.tier];
        let extent = [
            ((target.width() as f32 * s).round() as u32).max(1),
            ((target.height() as f32 * s).round() as u32).max(1),
        ];
        let mut params = ViewParams::new(sv.camera, [0.0, 0.0, extent[0] as f32, extent[1] as f32]);
        params.lights_per_object = lights;
        params.shadow_taps = taps;
        let mut any_map = false;
        if taps > 0 && shadows_enabled() {
            for (slot, layer) in sv.shadow_layer.iter().enumerate() {
                let Some(l) = *layer else {
                    continue;
                };
                let held = scene
                    .shadow_pending
                    .iter()
                    .rev()
                    .find(|p| p.0 == frame && p.1 == l)
                    .map(|p| &p.2)
                    .or(scene.shadow_holds.get(l).and_then(Option::as_ref));
                if let Some(h) = held {
                    params.shadow_layers[slot] = Some(h.plan.light);
                    params.shadows[slot] = h.plan.receiver_at(sv.camera.pos);
                    params.shadows[slot].layer = l as u32;
                    any_map = true;
                }
            }
        }
        params.shadows_on = any_map;
        if let Some((_, window)) = holes {
            params.holes = window;
        }
        let block = scene.world.view_gpu(&params);
        let view_off = enc.staging().push_pod(std::slice::from_ref(&block), 256)?;
        scene
            .culled
            .commands(sv.tier, &scene.meshes, &mut scene.cmds);
        let (index_cap, object_cap) = (
            wb.indices.size() / 4,
            wb.objects.size() / size_of::<lince_world::gpu::ObjectGpu>() as u64,
        );
        scene.cmds.retain(|c| {
            let ok = c.instance_count == 1
                && c.vertex_offset >= 0
                && (c.first_index as u64 + c.index_count as u64) <= index_cap
                && (c.first_instance as u64) < object_cap;
            debug_assert!(ok, "a world draw past its buffers: {c:?}");
            ok
        });
        // Populations: the instance list (object rows within the buffer only) copied before the
        // pass, then one draw per mesh and level after the objects' draws.
        scene.inst_culled.commands(
            sv.tier,
            &scene.meshes,
            object_cap.min(u32::MAX as u64) as u32,
            lince_world::gpu::INSTANCE_LIST_CAPACITY,
            &mut scene.inst_list,
            &mut scene.inst_cmds,
        );
        scene.inst_cmds.retain(|c| {
            let ok =
                c.vertex_offset >= 0 && (c.first_index as u64 + c.index_count as u64) <= index_cap;
            debug_assert!(ok, "an instance draw past its buffers: {c:?}");
            ok
        });
        #[cfg(feature = "measure")]
        if let Some(p) = &mut scene.population {
            p.draw(
                scene.inst_culled.visible,
                scene.inst_cmds.iter().map(|c| c.instance_count).sum(),
            );
        }
        if !scene.inst_cmds.is_empty() {
            let src = enc.staging().push_pod(&scene.inst_list, 16)?;
            enc.copy_into(
                &wb.instances,
                &[crate::gpu::CopyRegion {
                    src,
                    dst: 0,
                    len: (scene.inst_list.len() * 4) as u32,
                }],
            )?;
            scene.cmds.extend_from_slice(&scene.inst_cmds);
        }
        let cmds_off = if scene.cmds.is_empty() {
            0
        } else {
            enc.staging().push_pod(&scene.cmds, 4)?
        };
        if !wb.shadows_ready {
            let rec = enc.world_recorder()?;
            crate::gpu::world::shadow_maps_init(&rec, wb);
        }
        enc.world_pass(
            wb,
            layer,
            view_off,
            cmds_off,
            scene.cmds.len() as u32,
            extent,
        )?;
    }
    if !sv.redraw_over {
        return Ok(());
    }
    let Some(layer) = sv.layer.as_mut().filter(|l| l.ready) else {
        return Ok(());
    };
    let cam = sv.camera;
    let (s, budget, over_scale, _, _) = SPATIAL_TIERS[sv.tier];
    let ext = layer.over_extent(s * over_scale);
    let depth_ext = [
        ((target.width() as f32 * s).round()).max(1.0),
        ((target.height() as f32 * s).round()).max(1.0),
    ];
    let (cell, off) = cam.split();
    let [r, d, fw] = cam.view_rows();
    let fy = cam.focal();
    let block = SplatViewGpu {
        cell,
        flags: if sv.sh { splat_view_flags::SH } else { 0 },
        off,
        near: cam.near,
        rel_to_clip: cam.rel_to_clip(),
        right: [r.x, r.y, r.z, 0.0],
        down: [d.x, d.y, d.z, 0.0],
        forward: [fw.x, fw.y, fw.z, 0.0],
        focal: [
            0.5 * ext[0] as f32 * fy / cam.aspect.max(1e-6),
            0.5 * ext[1] as f32 * fy,
        ],
        target_px: [ext[0] as f32, ext[1] as f32],
        depth_scale: [depth_ext[0] / ext[0] as f32, depth_ext[1] / ext[1] as f32],
        alpha_min: 1.0 / 255.0,
        max_radius: 512.0 * s * over_scale,
    };
    let tier_budget = (DEFAULT_BUDGET as f32 * budget) as u32;
    let mut draws: Vec<(f64, OverDraw)> = Vec::new();
    let mut serial_sum = 0u64;
    let mut colour_sum = 0u64;
    for (vc, cloud) in sv.clouds.iter().zip(scene.clouds.iter()) {
        serial_sum += vc.latest_serial;
        colour_sum += cloud.colour_frames;
        let Some(draw) = vc.gpu.as_ref() else {
            continue;
        };
        let n = match vc.upload_pending {
            Some((f, _, n)) if f == frame => n,
            _ => vc.uploaded_n,
        };
        let count = n.min(tier_budget.max(1)).min(draw.capacity);
        let Some(first) = n.checked_sub(count) else {
            continue;
        };
        if count == 0 {
            continue;
        }
        let view_off = enc.staging().push_pod(std::slice::from_ref(&block), 256)?;
        let dist = scene
            .world
            .get(cloud.object)
            .map_or(0.0, |o| (o.pose.pos - cam.pos).length());
        draws.push((
            dist,
            OverDraw {
                set: draw.set,
                view_off,
                first,
                count,
                capacity: draw.capacity,
            },
        ));
    }
    draws.sort_by(|a, b| b.0.total_cmp(&a.0));
    let any = !draws.is_empty();
    if splat_log() {
        eprintln!(
            "splats: frame {frame}: over pass of view {v} at tier {}, {} draws, {:?} splats, extent {ext:?}",
            sv.tier,
            draws.len(),
            draws.iter().map(|d| d.1.count).collect::<Vec<_>>()
        );
    }
    if any {
        let list: Vec<OverDraw> = draws.into_iter().map(|d| d.1).collect();
        let rec = enc.world_recorder()?;
        crate::gpu::world::over_pass(&rec, layer, ext, &list);
    }
    sv.over_pending = Some((
        frame,
        (
            OverKey {
                camera: cam,
                tier: sv.tier,
                results: serial_sum,
                colour: colour_sum,
                sh: sv.sh,
            },
            any,
        ),
    ));
    Ok(())
}

/// A world's staged copies (G3): its object and material tables, then mesh data and its clouds'
/// chunks within `left` bytes. What is left of the allowance.
pub(super) fn record_world_data(
    enc: &mut crate::gpu::FrameEncoder<'_>,
    scene: &mut WorldScene,
    frame: u64,
    mut left: u64,
) -> crate::gpu::GpuResult<u64> {
    use crate::scene::table::StagingSink;
    use lince_world::gpu::{MaterialGpu, ObjectGpu, Vertex};
    let need = scene.needs();
    let Some(wb) = scene.gpu.as_mut() else {
        return Ok(left);
    };
    if scene.grow_from.is_some() {
        let rec = enc.world_recorder()?;
        if let Some(old) = scene.grow_from.take() {
            let used = [
                need[0] * size_of::<Vertex>() as u64,
                need[1] * 4,
                need[2] * size_of::<ObjectGpu>() as u64,
                need[3] * size_of::<MaterialGpu>() as u64,
            ];
            crate::gpu::world::copy_grown(&rec, &old, wb, used);
            scene.grow_pending = Some((frame, old));
        }
    }
    let cap = wb.capacity();
    let (tables_fit, meshes_fit) = (
        need[2] <= cap[2] && need[3] <= cap[3],
        need[0] <= cap[0] && need[1] <= cap[1],
    );
    if tables_fit {
        let mut regions = Vec::new();
        for (range, bytes) in scene.world.objects.take_dirty_budget(OBJECT_FLUSH_BYTES) {
            #[cfg(feature = "measure")]
            if let Some(p) = &mut scene.population {
                p.copy(range.clone());
            }
            let src = enc.staging().push_bytes(bytes, 16)?;
            regions.push(crate::gpu::CopyRegion {
                src,
                dst: range.start as u64 * size_of::<ObjectGpu>() as u64,
                len: bytes.len() as u32,
            });
        }
        enc.copy_into(&wb.objects, &regions)?;
        regions.clear();
        let backlog = !scene.world.objects.dirty().is_empty();
        if backlog || scene.objects_backlog {
            scene.uploads += 1;
        }
        scene.objects_backlog = backlog;
        for (range, bytes) in scene.world.materials.take_dirty() {
            let src = enc.staging().push_bytes(bytes, 16)?;
            regions.push(crate::gpu::CopyRegion {
                src,
                dst: range.start as u64 * size_of::<MaterialGpu>() as u64,
                len: bytes.len() as u32,
            });
        }
        enc.copy_into(&wb.materials, &regions)?;
    }
    let ups = if meshes_fit {
        scene.meshes.take_uploads(left as usize)
    } else {
        Vec::new()
    };
    if !ups.is_empty() {
        scene.uploads += 1;
    }
    for up in ups {
        let (bytes, dst, stride) = match up.buffer {
            lince_world::mesh::Buffer::Vertices => (
                scene.meshes.vertex_bytes(&up.range),
                &wb.vertices,
                size_of::<lince_world::gpu::Vertex>() as u64,
            ),
            lince_world::mesh::Buffer::Indices => {
                (scene.meshes.index_bytes(&up.range), &wb.indices, 4)
            }
        };
        left = left.saturating_sub(bytes.len() as u64);
        let src = enc.staging().push_bytes(bytes, 16)?;
        enc.copy_into(
            dst,
            &[crate::gpu::CopyRegion {
                src,
                dst: up.range.start as u64 * stride,
                len: bytes.len() as u32,
            }],
        )?;
    }
    for cloud in scene.clouds.iter_mut() {
        left = upload_cloud(enc, cloud, frame, left)?;
    }
    Ok(left)
}

/// One cloud's chunk and colour uploads within `left` bytes, and the chunk table's changed rows:
/// what is left of the allowance.
fn upload_cloud(
    enc: &mut crate::gpu::FrameEncoder<'_>,
    cloud: &mut CloudScene,
    frame: u64,
    mut left: u64,
) -> crate::gpu::GpuResult<u64> {
    use crate::scene::table::StagingSink;
    let Some(gpu) = cloud.gpu.as_mut() else {
        return Ok(left);
    };
    if !gpu.cleared {
        let rec = enc.world_recorder()?;
        crate::gpu::world::clear_chunks(&rec, gpu);
    }
    let mut planned_splats = Vec::new();
    let mut planned_colour = Vec::new();
    let mut bytes_total = 0u64;
    for c in cloud.residency.take_evicted() {
        cloud.colour.forget(c, frame);
    }
    let Some(data) = cloud.cloud.clone() else {
        return Ok(left);
    };
    let ups = cloud
        .residency
        .plan(&data, left as usize, frame, KEEP_FRAMES);
    for up in ups {
        let bytes = &data.bytes()[up.src.clone()];
        let dst = up.dst_record as u64 * 16;
        if dst + bytes.len() as u64 > gpu.arena.size() {
            debug_assert!(false, "a chunk past the splat arena");
            continue;
        }
        let src = enc.staging().push_bytes(bytes, 16)?;
        enc.copy_into(
            &gpu.arena,
            &[crate::gpu::CopyRegion {
                src,
                dst,
                len: bytes.len() as u32,
            }],
        )?;
        left = left.saturating_sub(bytes.len() as u64);
        bytes_total += bytes.len() as u64;
        cloud.rows.insert(up.slot, up.row);
        cloud.dirty.push(up.slot);
        planned_splats.push(up.chunk);
    }
    for c in cloud.colour.take_evicted() {
        if let Some(slot) = cloud.residency.slot(c)
            && let Some(row) = cloud.rows.get_mut(&slot)
        {
            row.sh_base = NO_SH;
            row.sh_degree = 0;
            cloud.dirty.push(slot);
        }
    }
    if left > 0 {
        let ups = cloud.colour.plan(&data, left as usize, frame, KEEP_FRAMES);
        for up in ups {
            let Some((slot, sh_base, degree)) =
                Residency::colour_patch(&cloud.residency, &up, &data)
            else {
                cloud.colour.forget(up.chunk, frame);
                continue;
            };
            let bytes = &data.bytes()[up.src.clone()];
            let dst = up.dst_record as u64 * 16;
            if dst + bytes.len() as u64 > gpu.sh.size() {
                debug_assert!(false, "colour past the colour arena");
                continue;
            }
            let src = enc.staging().push_bytes(bytes, 16)?;
            enc.copy_into(
                &gpu.sh,
                &[crate::gpu::CopyRegion {
                    src,
                    dst,
                    len: bytes.len() as u32,
                }],
            )?;
            left = left.saturating_sub(bytes.len() as u64);
            bytes_total += bytes.len() as u64;
            if let Some(row) = cloud.rows.get_mut(&slot) {
                row.sh_base = sh_base;
                row.sh_degree = degree;
                cloud.dirty.push(slot);
            }
            planned_colour.push(up.chunk);
        }
    }
    cloud.dirty.sort_unstable();
    cloud.dirty.dedup();
    let mut regions = Vec::with_capacity(cloud.dirty.len());
    for &slot in &cloud.dirty {
        let Some(row) = cloud.rows.get(&slot) else {
            continue;
        };
        let src = enc.staging().push_pod(std::slice::from_ref(row), 16)?;
        regions.push(crate::gpu::CopyRegion {
            src,
            dst: slot as u64 * size_of::<SplatChunkGpu>() as u64,
            len: size_of::<SplatChunkGpu>() as u32,
        });
    }
    enc.copy_into(&gpu.chunks, &regions)?;
    cloud.dirty.clear();
    if !planned_colour.is_empty() {
        cloud.colour_frames += 1;
    }
    if bytes_total > 0 {
        cloud.upload_frames += 1;
        cloud.upload_bytes += bytes_total;
        if splat_log() && cloud.residency.waiting() == 0 && cloud.colour.waiting() == 0 {
            eprintln!(
                "splats: frame {frame}: the residency holds what was asked for: {} chunks, {} records, after {} frames of uploads ({} bytes)",
                cloud.residency.resident_count(),
                cloud.residency.used_records(),
                cloud.upload_frames,
                cloud.upload_bytes
            );
        }
    }
    if !planned_splats.is_empty() || !planned_colour.is_empty() {
        cloud.planned = Some((frame, planned_splats, planned_colour));
    }
    Ok(left)
}

/// Whether output `out` must compose again for its spatial views although nothing moved: mesh
/// data or splat chunks still wait to be handed over, a cut waits for the chunks that landed, or
/// the layer was drawn before the last of the meshes was.
pub(super) fn wants_frame(spatial: &Spatial, out: &OutputState) -> bool {
    out.views.iter().any(|&v| {
        spatial.view(v).is_some_and(|sv| {
            spatial.worlds.get(sv.world).is_some_and(|w| {
                (w.meshes.pending_bytes() > 0 && w.mem_wait.is_none())
                    || (w.objects_backlog && w.mem_wait.is_none())
                    || sv.layer_shows.is_some_and(|l| l.3 != w.uploads)
                    || w.clouds.iter().zip(sv.clouds.iter()).any(|(c, vc)| {
                        c.gpu.is_some()
                            && (c.residency.waiting() > 0
                                || (sv.sh && c.colour.waiting() > 0)
                                || vc.refine)
                    })
            })
        })
    }) || flat::flat_wants_frame(spatial, &out.views)
}

/// The GPU time the clock should lead output `out`'s next frame by for its spatial views (C9.3,
/// the GPU-aware latch): the governor's prediction for the last frame, corrected by what frames
/// measured, with a quarter more for the tail; 0 for an output with none.
///
/// An output whose flat views have refresh tiles left leads by its flat frames' own estimate plus
/// the tiles' share (DW-6, beside render's DR-51). A dirty scale image adds a world pass even
/// when only a small rectangle of the flat canvas changed. Its pipeline and fence cost
/// are absent from the flat history. Use the spatial prior for that pass, bounded by
/// the same half-period allowance as the flat GPU tail.
pub(super) fn gpu_hint_ns(spatial: &Spatial, out: &OutputState, o: usize) -> u32 {
    let spatial_hint = out
        .views
        .iter()
        .filter_map(|&v| spatial.view(v))
        .map(|sv| (sv.predicted * 1.25).clamp(0.0, u32::MAX as f64) as u32)
        .max()
        .unwrap_or(0);
    let flat_hint = if flat::tiles_pending(spatial, &out.views) {
        out.clock
            .lead
            .gpu_estimate(crate::present::clock::FrameClass::FullFlat, 0)
            .saturating_add(flat::TILE_HINT_NS)
    } else {
        0
    };
    let scale_hint = if spatial.scale.needs_pass(o) {
        (out.clock.period_ns / 2).min(u64::from(crate::present::clock::SPATIAL_GPU_PRIOR_NS)) as u32
    } else {
        0
    };
    spatial_hint.max(flat_hint).max(scale_hint)
}

/// Whether output `o` shows a spatial view.
pub(super) fn output_is_spatial(spatial: &Spatial, out: &OutputState) -> bool {
    out.views.iter().any(|&v| spatial.view(v).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_latch_that_finds_the_last_frame_still_running_steps_down() {
        let mut g = SpatialGovernor::new(16_666_667);
        assert_eq!(g.overrun_steps(1_000_000_000, 0), 0, "nothing submitted");
        g.submitted(7, 6.0e6);
        let t = g.last.map(|l| l.2).unwrap();
        assert_eq!(g.overrun_steps(t + 9_000_000, 6), 0);
        assert_eq!(g.overrun_steps(t + 11_000_000, 6), 1);
        assert_eq!(g.overrun_steps(t + 14_000_000, 6), 2);
        assert_eq!(g.overrun_steps(t + 30_000_000, 7), 0);
    }

    /// DW-10: a frame that redraws a shadow map pays for it in every tier that samples one, so the
    /// tier is chosen with it; tier 4, which draws and samples none, is never charged.
    #[test]
    fn a_shadow_maps_cost_counts_in_the_tier_chosen() {
        let g = SpatialGovernor::new(16_666_667);
        let (px, none) = (1920.0 * 1080.0, [(0.0, 0.0); 5]);
        let fixed = g.predict(0, &[0; 5], px, 1.0, &none);
        let t0 = ((0.8 * g.target_ns - fixed) / NS_PER_TRIANGLE) as u64;
        let tris = [t0, t0 * 6 / 10, t0 * 4 / 10, t0 * 3 / 10, t0 / 5];
        assert_eq!(g.choose(&tris, px, 1.0, &none, &[0.0; 5], false), 0);
        let map = 0.3 * g.target_ns;
        let with = SPATIAL_TIERS.map(|t| if t.3 > 0 { map } else { 0.0 });
        assert_eq!(
            g.choose(&tris, px, 1.0, &none, &with, false),
            1,
            "tier 0 with the map is over the target"
        );
        let huge = SPATIAL_TIERS.map(|t| if t.3 > 0 { 20.0e6 } else { 0.0 });
        assert_eq!(g.choose(&tris, px, 1.0, &none, &huge, false), 4);
        assert!(g.predict(4, &tris, px, 1.0, &none) + huge[4] <= g.target_ns);
    }

    /// DW-24: a view draws its map into the layer it read last or its home layer, never into one
    /// another view used in the last two frames; with every layer another view's, none.
    #[test]
    fn a_view_never_takes_a_shadow_layer_another_view_uses() {
        let free = (u32::MAX, 0);
        assert_eq!(
            pick_shadow_layer(&[free, free], 7, None, 1, 10, &[]),
            Some(1)
        );
        assert_eq!(
            pick_shadow_layer(&[free, (8, 10)], 7, None, 1, 10, &[]),
            Some(0)
        );
        assert_eq!(
            pick_shadow_layer(&[(8, 10), (8, 9)], 7, None, 1, 10, &[]),
            None
        );
        assert_eq!(
            pick_shadow_layer(&[(8, 7), (8, 7)], 7, None, 1, 10, &[]),
            Some(1)
        );
        assert_eq!(
            pick_shadow_layer(&[free, (7, 9), free, free], 7, Some(1), 0, 10, &[]),
            Some(1)
        );
        assert_eq!(
            pick_shadow_layer(&[(7, 10), free], 7, None, 0, 10, &[0]),
            Some(1)
        );
        assert_eq!(
            pick_shadow_layer(&[(7, 10), (8, 10)], 7, None, 1, 10, &[0]),
            None
        );
        assert_eq!(pick_shadow_layer(&[(8, 10)], 7, Some(3), 2, 10, &[]), None);
    }

    /// DW-22: a frame the GPU will start at a low clock is predicted slower and gets a cheaper tier;
    /// a boosted clock never gets a better tier than the usual clock would.
    #[test]
    fn the_clock_a_frame_starts_at_scales_its_prediction() {
        let mut g = SpatialGovernor::new(16_666_667);
        let (px, none) = (1920.0 * 1080.0, [(0.0, 0.0); 5]);
        let fixed = g.predict(0, &[0; 5], px, 1.0, &none);
        let t0 = ((0.8 * g.target_ns - fixed) / NS_PER_TRIANGLE) as u64;
        let tris = [t0, t0 * 6 / 10, t0 * 4 / 10, t0 * 3 / 10, t0 / 5];
        for _ in 0..40 {
            g.set_clock(350);
        }
        let usual = g.predict(0, &tris, px, 1.0, &none);
        assert_eq!(
            g.choose(&tris, px, 1.0, &none, &[0.0; 5], false),
            0,
            "tier 0 at the usual clock"
        );
        g.set_clock(100);
        let slow = g.predict(0, &tris, px, 1.0, &none);
        assert!(
            (slow / usual - clock::cost_ratio(100, 350)).abs() < 1e-9,
            "{}",
            slow / usual
        );
        let tier = g.choose(&tris, px, 1.0, &none, &[0.0; 5], false);
        assert!(
            tier >= 2 && g.predict(tier, &tris, px, 1.0, &none) <= g.target_ns,
            "a tier that fits at 100 MHz: {tier}"
        );
        g.set_clock(1300);
        assert_eq!(
            g.predict(0, &tris, px, 1.0, &none),
            usual,
            "no gain from a boost in the choice"
        );
        let mut h = SpatialGovernor::new(16_666_667);
        h.set_clock(0);
        assert_eq!(h.predict(0, &tris, px, 1.0, &none), usual);
    }

    /// DW-22: κ learns at the usual clock — boosted frames' speed and a slow clock's cost are the
    /// clock's, so neither moves κ when the frames take what the clock says.
    #[test]
    fn kappa_learns_at_the_usual_clock() {
        let mut g = SpatialGovernor::new(16_666_667);
        for _ in 0..40 {
            g.set_clock(350);
        }
        let raw = 5.0e6;
        for (serial, mhz) in [(1u64, 1250u32), (2, 1250), (3, 1250), (4, 100), (5, 350)] {
            g.set_clock(mhz);
            let predicted = g.scaled(raw);
            g.submitted(serial, predicted);
            g.observe(serial, raw * clock::cost_ratio(mhz, 350));
            assert!(
                (g.kappa - 1.0).abs() < 1e-9,
                "κ after a frame at {mhz} MHz: {}",
                g.kappa
            );
        }
        g.set_clock(350);
        g.submitted(6, g.scaled(raw));
        g.observe(6, 1.5 * raw);
        assert!((g.kappa - 1.1).abs() < 1e-9, "{}", g.kappa);
    }

    #[test]
    fn splats_count_in_the_prediction_at_the_tiers_over_scale() {
        let g = SpatialGovernor::new(16_666_667);
        let tris = [0u64; 5];
        let none: SplatLoad = [(0.0, 0.0); 5];
        let load: SplatLoad = [(150_000.0, 3.0e6); 5];
        for (t, &(s, _, os, _, _)) in SPATIAL_TIERS.iter().enumerate() {
            let extra = g.predict(t, &tris, 1.0, 1.0, &load) - g.predict(t, &tris, 1.0, 1.0, &none);
            let want = 150_000.0 * NS_PER_SPLAT
                + 3.0e6 * ((s * os) as f64).powi(2) * NS_PER_SPLAT_FRAGMENT;
            assert!(
                (extra - want).abs() < 1e-6 * want,
                "tier {t}: {extra} vs {want}"
            );
        }
        let px = 1920.0 * 1080.0;
        let light = g.choose(&[50_000; 5], px, 1.0, &none, &[0.0; 5], false);
        let n0 = 0.7 * g.target_ns / NS_PER_SPLAT;
        let heavy: SplatLoad = SPATIAL_TIERS.map(|t| (n0 * t.1 as f64, 20.0 * n0 * t.1 as f64));
        let pushed = g.choose(&[50_000; 5], px, 1.0, &heavy, &[0.0; 5], false);
        assert!(light == 0 && pushed > 0 && pushed < 4, "{light} {pushed}");
    }
}
