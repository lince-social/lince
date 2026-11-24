//! One physics world: a workspace's bodies, Areas, links and graph layouts, stepped at exactly
//! 1/120 s (`02f` Part 12, `04c` C10 and C13, `05g` §1–6, `05z`).
//!
//! The world is plain single-threaded state: commands go in through [`World::apply`] at a tick
//! boundary, [`World::step`] advances one tick, events come out through an [`Outbox`]. The
//! physics thread owns the worlds; tests drive them directly.
//!
//! Determinism (Y2): the same binary, given the same `(tick, command)` log, produces the same
//! states bit for bit. Nothing in a step reads the clock (the timings in [`StepStats`] are only
//! reported); every iteration that feeds a sum runs in a fixed order (rows ascending, Areas by
//! id, grid cells by key); the solver runs on one thread. [`World::record_log`] keeps the log.

use crate::areas::{Areas, Effect, SortItem, Who, affects};
use crate::contract::{
    AreaChange, AreaId, AreaRules, AreaSpec, BatchId, BodyChange, BodyKind, BodySpec, DT, DynContentEvent, DynEvent, Edge, GroupId, Pose, RecordKey,
    Row, Vel, WorldId, WorldSettings, body_flags,
};
use crate::geom::V2;
use crate::graph::{Graph, LayoutScratch, layout_acc};
use crate::triggers::{Decision, RecordMove, RuleBook, TriggerSettings, TriggerState, decide};
use rapier3d_f64::dynamics::{
    CCDSolver, ImpulseJointSet, IntegrationParameters, IslandManager, LockedAxes, MultibodyJointSet, RigidBodyBuilder, RigidBodyHandle, RigidBodySet,
    RigidBodyType, SoftBodySet,
};
use rapier3d_f64::geometry::{BroadPhaseBvh, ColliderBuilder, ColliderHandle, ColliderSet, NarrowPhase, SharedShape, SolverFlags};
use rapier3d_f64::math::{Pose as RPose, Rotation, Vector};
use rapier3d_f64::pipeline::{ActiveHooks, PairFilterContext, PhysicsHooks, PhysicsPipeline};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;
use std::time::Instant;

/// Rapier scales its tolerances for objects about this many units across (cards are hundreds).
const LENGTH_UNIT: f64 = 100.0;
/// The physics thread's own flag: an obstacle of a batch settle — dominant over the batch's
/// cards, given no force (DECISIONS.md D-13).
const FROZEN: u32 = 1 << 31;
const OBSTACLE_DOMINANCE: i8 = 100;
const FRICTION: f64 = 0.3;
/// "Initial physics steps": 120 by default, up to 600 (`05g` §5).
pub const MAX_BATCH_TICKS: u32 = 600;
/// A held card whose pointer has not moved for this many steps is dropped without a throw.
const THROW_STALE_TICKS: u64 = 3;

/// A command to one world, as the world applies and logs it. The physics thread translates the
/// wire's [`crate::contract::DynCmd`] into these.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldCmd {
    Settings(WorldSettings),
    AddBody { row: Row, spec: BodySpec },
    RemoveBody { row: Row },
    Resize { row: Row, size: [f64; 2] },
    SetBody { row: Row, change: BodyChange },
    /// Moved by the user or a layout: placed there at rest.
    Move { row: Row, pose: Pose },
    /// Picked up, or the pointer's newest position for a held body.
    Hold { row: Row, target: Pose },
    /// Dropped. `vel`: given, or `None` for the velocity of the drag; `cancel` (Escape): back
    /// to where it was picked up, nothing written.
    Release { row: Row, vel: Option<[f64; 3]>, cancel: bool },
    SetArea { area: AreaId, spec: Box<AreaSpec> },
    RemoveArea { area: AreaId },
    SetRules { area: AreaId, rules: Option<Box<AreaRules>> },
    SetLinks { links: Arc<[(Row, Row)]> },
    SettleBatch { batch: BatchId, bodies: Vec<(Row, BodySpec)>, ticks: u32 },
    CancelBatch { batch: BatchId },
    /// A batch's result joins the world at this tick (recorded so that replay applies it at the
    /// same tick as the live run).
    ApplyBatch { batch: BatchId },
    Explain { row: Row, query: u32 },
    Receipt { record: RecordKey, accepted: bool },
    Resume { area: AreaId },
    /// Wake every body.
    Wake,
    /// Stop everything now: layouts cool, bodies sleep at the next step.
    Settle,
}

/// Events produced while applying commands and stepping.
#[derive(Debug, Default)]
pub struct Outbox {
    pub stage: Vec<DynEvent>,
    pub content: Vec<DynContentEvent>,
}

impl Outbox {
    pub fn clear(&mut self) {
        self.stage.clear();
        self.content.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.stage.is_empty() && self.content.is_empty()
    }
}

/// What the last step cost and touched.
#[derive(Clone, Copy, Debug, Default)]
pub struct StepStats {
    /// Pending resizes, held bodies, Area and layout forces.
    pub forces_ns: u64,
    /// The rigid-body solver.
    pub solver_ns: u64,
    /// Membership, events, caches.
    pub after_ns: u64,
    /// Bodies awake during the step.
    pub awake: u32,
    /// Layout pairs within repulsion reach.
    pub pairs: u64,
    /// Layout members receiving forces.
    pub layout_members: u32,
}

/// No contacts inside a group (`05al` §1); and, since a filter replaces rapier's default, none
/// between two bodies that are not dynamic.
struct GroupFilter;

impl PhysicsHooks for GroupFilter {
    fn filter_contact_pair(&self, ctx: &PairFilterContext) -> Option<SolverFlags> {
        let g1 = ctx.colliders[ctx.collider1].user_data >> 32;
        let g2 = ctx.colliders[ctx.collider2].user_data >> 32;
        if g1 != 0 && g1 == g2 {
            return None;
        }
        let dynamic = |h: Option<RigidBodyHandle>| h.is_some_and(|h| ctx.bodies[h].is_dynamic());
        if !dynamic(ctx.rigid_body1) && !dynamic(ctx.rigid_body2) {
            return None;
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }
}

fn collider_data(row: Row, group: Option<GroupId>) -> u128 {
    (group.map_or(0, |g| g as u128 + 1) << 32) | row as u128
}

struct Phys {
    params: IntegrationParameters,
    pipeline: PhysicsPipeline,
    islands: IslandManager,
    broad: BroadPhaseBvh,
    narrow: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    soft: SoftBodySet,
    ccd: CCDSolver,
}

impl Phys {
    fn new(iterations: u8) -> Phys {
        let params = IntegrationParameters { dt: DT, length_unit: LENGTH_UNIT, num_solver_iterations: iterations.max(1) as usize, ..IntegrationParameters::default() };
        Phys {
            params,
            pipeline: PhysicsPipeline::new(),
            islands: IslandManager::new(),
            broad: BroadPhaseBvh::new(),
            narrow: NarrowPhase::new(),
            bodies: RigidBodySet::new(),
            colliders: ColliderSet::new(),
            impulse_joints: ImpulseJointSet::new(),
            multibody_joints: MultibodyJointSet::new(),
            soft: SoftBodySet::new(),
            ccd: CCDSolver::new(),
        }
    }

    fn step(&mut self, gravity: Vector, hooks: &GroupFilter) {
        self.pipeline.step(
            gravity,
            &self.params,
            &mut self.islands,
            &mut self.broad,
            &mut self.narrow,
            &mut self.bodies,
            &mut self.colliders,
            &mut self.impulse_joints,
            &mut self.multibody_joints,
            &mut self.soft,
            &mut self.ccd,
            hooks,
            &(),
        );
    }

    fn translation(&self, h: RigidBodyHandle) -> [f64; 3] {
        let t = self.bodies[h].translation();
        [t.x, t.y, t.z]
    }

    fn wake(&mut self, h: RigidBodyHandle) {
        self.islands.wake_up(&mut self.bodies, h, true);
    }

    fn remove(&mut self, h: RigidBodyHandle) {
        self.bodies.remove(h, &mut self.islands, &mut self.colliders, &mut self.impulse_joints, &mut self.multibody_joints, &mut self.soft, true);
    }
}

fn to_rpose(p: &Pose) -> RPose {
    let q = Rotation::from_xyzw(p.rot[0] as f64, p.rot[1] as f64, p.rot[2] as f64, p.rot[3] as f64);
    let l = q.length();
    let q = if l.is_finite() && l > 1e-9 { q / l } else { Rotation::IDENTITY };
    RPose::from_parts(Vector::new(p.pos[0], p.pos[1], p.pos[2]), q)
}

fn from_rpose(p: &RPose, scale: f64) -> Pose {
    let t = p.translation;
    let r = p.rotation.to_array();
    Pose { pos: [t.x, t.y, t.z], rot: [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32], scale: scale as f32 }
}

#[derive(Clone, Debug)]
struct Held {
    target: [f64; 3],
    target_tick: u64,
    prev_target: [f64; 3],
    prev_tick: u64,
    pickup: Pose,
    /// Membership where the card was picked up: the card's membership for the rules until the
    /// release (R43).
    pickup_inside: Vec<AreaId>,
}

#[derive(Clone, Debug)]
struct Body {
    row: Row,
    handle: RigidBodyHandle,
    collider: ColliderHandle,
    size: [f64; 2],
    scale: f64,
    kind: BodyKind,
    flags: u32,
    record: Option<RecordKey>,
    group: Option<GroupId>,
    source: Option<AreaId>,
    /// Drawn shapes containing the centre, sorted.
    inside: Vec<AreaId>,
    /// Areas whose reach contains the centre, sorted.
    reach: Vec<AreaId>,
    held: Option<Held>,
    changed: bool,
    resize: bool,
}

impl Body {
    fn exempt(&self) -> bool {
        self.flags & body_flags::AREA_EXEMPT != 0
    }

    fn half(&self) -> V2 {
        [self.size[0] * self.scale * 0.5, self.size[1] * self.scale * 0.5]
    }

    fn who(&self) -> Who<'_> {
        Who { row: self.row, record: self.record, exempt: self.exempt(), inside: &self.inside }
    }

    fn receives_area(&self) -> bool {
        self.kind == BodyKind::Dynamic && self.held.is_none() && self.flags & FROZEN == 0 && !self.exempt()
    }

    fn receives_layout(&self) -> bool {
        self.kind == BodyKind::Dynamic && self.held.is_none() && self.flags & (FROZEN | body_flags::LAYOUT_HOLD) == 0
    }

    fn rapier_type(&self) -> RigidBodyType {
        match self.kind {
            BodyKind::Dynamic => RigidBodyType::Dynamic,
            BodyKind::Pinned => RigidBodyType::Fixed,
        }
    }
}

/// Cards placed "after physics steps": simulated in a world of their own until done.
struct Batch {
    id: BatchId,
    world: Box<World>,
    specs: Vec<(Row, BodySpec)>,
    ticks_left: u32,
}

#[derive(Default)]
struct Scratch {
    inside: Vec<AreaId>,
    reach: Vec<AreaId>,
    cand: Vec<u16>,
    entered: Vec<AreaId>,
    left: Vec<AreaId>,
    active: Vec<(Row, RigidBodyHandle)>,
    moved: Vec<Row>,
    pos: Vec<V2>,
    half: Vec<V2>,
    acc: Vec<V2>,
    layout: LayoutScratch,
    sort_items: Vec<SortItem>,
}

/// What the trigger decision looks up in a world.
struct Book<'a> {
    rules: &'a FxHashMap<AreaId, AreaRules>,
    eligible_inside: &'a FxHashSet<(AreaId, RecordKey)>,
}

impl RuleBook for Book<'_> {
    fn rules(&self, area: AreaId) -> Option<&AreaRules> {
        self.rules.get(&area)
    }

    fn eligible(&self, area: AreaId, record: RecordKey, edge: Edge) -> bool {
        let now = self.rules.get(&area).and_then(|r| r.filter.as_ref()).is_none_or(|f| f.contains(record));
        match edge {
            Edge::Enter => now,
            // Whether it was eligible while inside (R43).
            Edge::Exit => now || self.eligible_inside.contains(&(area, record)),
        }
    }
}

/// Sorted-set difference: what is in `new` and not in `old` → `entered`; the reverse → `left`.
fn diff_sorted(old: &[AreaId], new: &[AreaId], entered: &mut Vec<AreaId>, left: &mut Vec<AreaId>) {
    entered.clear();
    left.clear();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) if a == b => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a < b => {
                left.push(*a);
                i += 1;
            }
            (Some(_), Some(b)) => {
                entered.push(*b);
                j += 1;
            }
            (Some(a), None) => {
                left.push(*a);
                i += 1;
            }
            (None, Some(b)) => {
                entered.push(*b);
                j += 1;
            }
            (None, None) => break,
        }
    }
}

fn sorted_insert<T: Ord + Copy>(v: &mut Vec<T>, x: T) {
    if let Err(i) = v.binary_search(&x) {
        v.insert(i, x);
    }
}

fn sorted_remove<T: Ord + Copy>(v: &mut Vec<T>, x: T) {
    if let Ok(i) = v.binary_search(&x) {
        v.remove(i);
    }
}

fn finite_or(v: f64, d: f64) -> f64 {
    if v.is_finite() { v } else { d }
}

fn sanitize_settings(s: WorldSettings) -> WorldSettings {
    let d = WorldSettings::default();
    WorldSettings {
        physics: s.physics,
        spatial: s.spatial,
        rotation: s.rotation,
        slab: finite_or(s.slab, d.slab).clamp(1.0, 10_000.0),
        damping: finite_or(s.damping, d.damping).clamp(0.0, 100.0),
        gravity: if s.spatial { s.gravity.map(|g| finite_or(g, 0.0)) } else { [0.0; 3] },
        sleep_speed: finite_or(s.sleep_speed, d.sleep_speed).clamp(0.01, 1_000.0),
        solver_iterations: s.solver_iterations.clamp(1, 16),
        rules_paused: s.rules_paused,
        max_drag_speed: finite_or(s.max_drag_speed, d.max_drag_speed).clamp(100.0, 1.0e7),
        cycle_limit: s.cycle_limit.clamp(2, 16),
        pending_limit: s.pending_limit.clamp(1, 64),
    }
}

/// One world.
pub struct World {
    id: WorldId,
    settings: WorldSettings,
    tick: u64,
    phys: Phys,
    hooks: GroupFilter,
    slots: Vec<Option<Body>>,
    free: Vec<u32>,
    rows: FxHashMap<Row, u32>,
    areas: Areas,
    /// Sorted by Area id.
    graphs: Vec<Graph>,
    /// (min, max), sorted, each once.
    links: Vec<(Row, Row)>,
    links_changed: bool,
    /// Per Record: how many of its cards are inside each Area (R43), sorted by Area.
    record_areas: FxHashMap<RecordKey, Vec<(AreaId, u32)>>,
    rules: FxHashMap<AreaId, AreaRules>,
    /// (Area, Record) pairs that entered while eligible (R43: what counts on leaving).
    eligible_inside: FxHashSet<(AreaId, RecordKey)>,
    trig: TriggerState,
    /// Held rows, sorted.
    held: Vec<Row>,
    changed: Vec<Row>,
    forced: Vec<RigidBodyHandle>,
    pending_resize: Vec<Row>,
    batches: Vec<Batch>,
    log: Option<Vec<(u64, WorldCmd)>>,
    /// A command arrived since the last step: rapier learns of new and changed bodies only when
    /// it steps, so the world is not at rest before one more step.
    fresh: bool,
    scr: Scratch,
    stats: StepStats,
}

impl std::fmt::Debug for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("World").field("id", &self.id).field("tick", &self.tick).field("bodies", &self.rows.len()).finish_non_exhaustive()
    }
}

impl World {
    pub fn new(id: WorldId, settings: WorldSettings) -> World {
        let settings = sanitize_settings(settings);
        World {
            id,
            phys: Phys::new(settings.solver_iterations),
            settings,
            tick: 0,
            hooks: GroupFilter,
            slots: Vec::new(),
            free: Vec::new(),
            rows: FxHashMap::default(),
            areas: Areas::default(),
            graphs: Vec::new(),
            links: Vec::new(),
            links_changed: false,
            record_areas: FxHashMap::default(),
            rules: FxHashMap::default(),
            eligible_inside: FxHashSet::default(),
            trig: TriggerState::default(),
            held: Vec::new(),
            changed: Vec::new(),
            forced: Vec::new(),
            pending_resize: Vec::new(),
            batches: Vec::new(),
            log: None,
            fresh: false,
            scr: Scratch::default(),
            stats: StepStats::default(),
        }
    }

    pub fn id(&self) -> WorldId {
        self.id
    }

    /// Steps taken.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn settings(&self) -> &WorldSettings {
        &self.settings
    }

    /// Starts or stops keeping the `(tick, command)` log.
    pub fn record_log(&mut self, on: bool) {
        self.log = if on { Some(self.log.take().unwrap_or_default()) } else { None };
    }

    pub fn take_log(&mut self) -> Vec<(u64, WorldCmd)> {
        self.log.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub fn stats(&self) -> &StepStats {
        &self.stats
    }

    // ── inspection ───────────────────────────────────────────────────────────────────────────

    fn body(&self, row: Row) -> Option<&Body> {
        self.rows.get(&row).and_then(|&s| self.slots[s as usize].as_ref())
    }

    fn slot_of(&self, row: Row) -> Option<usize> {
        self.rows.get(&row).map(|&s| s as usize)
    }

    pub fn contains(&self, row: Row) -> bool {
        self.rows.contains_key(&row)
    }

    pub fn body_count(&self) -> usize {
        self.rows.len()
    }

    /// Rows of every body, ascending.
    pub fn rows(&self) -> Vec<Row> {
        let mut v: Vec<Row> = self.rows.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn pose(&self, row: Row) -> Option<Pose> {
        self.body(row).map(|b| from_rpose(self.phys.bodies[b.handle].position(), b.scale))
    }

    pub fn vel(&self, row: Row) -> Option<Vel> {
        self.body(row).map(|b| self.vel_of(b.handle))
    }

    fn vel_of(&self, h: RigidBodyHandle) -> Vel {
        let rb = &self.phys.bodies[h];
        if rb.is_sleeping() || rb.is_fixed() {
            return Vel::default();
        }
        let (l, a) = (rb.linvel(), rb.angvel());
        Vel { lin: [l.x as f32, l.y as f32, l.z as f32], ang: [a.x as f32, a.y as f32, a.z as f32] }
    }

    pub fn is_sleeping(&self, row: Row) -> Option<bool> {
        self.body(row).map(|b| self.phys.bodies[b.handle].is_sleeping())
    }

    /// Rows of the bodies the solver is moving, ascending.
    pub fn awake_rows(&self) -> Vec<Row> {
        let mut v: Vec<Row> = self.phys.islands.active_bodies().map(|h| self.phys.bodies[h].user_data as Row).collect();
        v.sort_unstable();
        v
    }

    /// The drawn shapes that contain the body's centre.
    pub fn inside(&self, row: Row) -> Option<&[AreaId]> {
        self.body(row).map(|b| b.inside.as_slice())
    }

    /// The Areas whose reach contains the body's centre.
    pub fn in_reach(&self, row: Row) -> Option<&[AreaId]> {
        self.body(row).map(|b| b.reach.as_slice())
    }

    pub fn scale(&self, row: Row) -> Option<f64> {
        self.body(row).map(|b| b.scale)
    }

    /// The collider's half-sizes in the plane.
    pub fn collider_half(&self, row: Row) -> Option<V2> {
        self.body(row).map(|b| {
            let c = self.phys.colliders[b.collider].shape().as_cuboid().map(|c| c.half_extents);
            c.map_or([0.0, 0.0], |h| [h.x, h.y])
        })
    }

    pub fn heat(&self, area: AreaId) -> Option<f64> {
        self.graph_index(area).map(|g| self.graphs[g].heat)
    }

    pub fn graph_members(&self, area: AreaId) -> Option<&[Row]> {
        self.graph_index(area).map(|g| self.graphs[g].members.as_slice())
    }

    /// The sorted place of a body in a sorting Area.
    pub fn sort_place(&self, area: AreaId, row: Row) -> Option<V2> {
        self.areas.get(area).and_then(|a| a.place_of(row))
    }

    /// The Areas the Record is inside (R43: while any of its cards is).
    pub fn record_inside(&self, record: RecordKey) -> Vec<AreaId> {
        self.record_areas.get(&record).map(|v| v.iter().map(|e| e.0).collect()).unwrap_or_default()
    }

    pub fn area_paused(&self, area: AreaId) -> bool {
        self.areas.get(area).is_some_and(|a| a.paused)
    }

    pub fn triggers(&self) -> &TriggerState {
        &self.trig
    }

    /// Every body's pose and velocity, ascending rows.
    pub fn all_poses(&self, out: &mut Vec<(Row, Pose, Vel)>) {
        out.clear();
        for row in self.rows() {
            let b = self.body(row).expect("row map");
            out.push((row, from_rpose(self.phys.bodies[b.handle].position(), b.scale), self.vel_of(b.handle)));
        }
    }

    /// Nothing moves and nothing will until a command arrives: no awake body, no held body,
    /// no warm layout, no pending resize (Y3). Batches run apart from the world's own steps.
    pub fn at_rest(&self) -> bool {
        !self.settings.physics
            || (!self.fresh
                && self.held.is_empty()
                && self.pending_resize.is_empty()
                && self.graphs.iter().all(|g| !g.is_warm() || !self.graph_running(g))
                && self.phys.islands.num_active_bodies() == 0)
    }

    pub fn has_batches(&self) -> bool {
        !self.batches.is_empty()
    }

    /// Bodies whose pose changed since the last call to [`Self::drain_changed`].
    pub fn has_changes(&self) -> bool {
        !self.changed.is_empty()
    }

    fn graph_index(&self, area: AreaId) -> Option<usize> {
        self.graphs.binary_search_by_key(&area, |g| g.area).ok()
    }

    fn graph_running(&self, g: &Graph) -> bool {
        !self.settings.rules_paused && self.areas.get(g.area).is_some_and(|a| a.is_active())
    }

    fn trigger_settings(&self) -> TriggerSettings {
        TriggerSettings { cycle_limit: self.settings.cycle_limit as u32, pending_limit: self.settings.pending_limit as u32, paused: self.settings.rules_paused, ..TriggerSettings::default() }
    }

    // ── commands ─────────────────────────────────────────────────────────────────────────────

    /// Applies one command. Call at a tick boundary, before [`Self::step`].
    pub fn apply(&mut self, cmd: WorldCmd, out: &mut Outbox) {
        if let Some(log) = &mut self.log {
            log.push((self.tick, cmd.clone()));
        }
        self.fresh = true;
        match cmd {
            WorldCmd::Settings(s) => self.set_settings(s, out),
            WorldCmd::AddBody { row, spec } => self.add_body(row, spec, 0, out),
            WorldCmd::RemoveBody { row } => self.remove_body(row),
            WorldCmd::Resize { row, size } => self.resize(row, size),
            WorldCmd::SetBody { row, change } => match change {
                BodyChange::Record(r) => self.set_record(row, r, out),
                BodyChange::Group(g) => self.set_group(row, g),
                BodyChange::Kind(k) => self.set_kind(row, k),
                BodyChange::Flags(f) => self.set_flags(row, f, out),
            },
            WorldCmd::Move { row, pose } => self.move_body(row, pose, out),
            WorldCmd::Hold { row, target } => self.hold(row, target, out),
            WorldCmd::Release { row, vel, cancel } => self.release(row, vel, cancel, out),
            WorldCmd::SetArea { area, spec } => self.set_area(area, *spec, out),
            WorldCmd::RemoveArea { area } => self.remove_area(area, out),
            WorldCmd::SetRules { area, rules } => self.set_rules(area, rules),
            WorldCmd::SetLinks { links } => self.set_links(&links),
            WorldCmd::SettleBatch { batch, bodies, ticks } => self.settle_batch(batch, bodies, ticks),
            WorldCmd::CancelBatch { batch } => self.cancel_batch(batch, out),
            WorldCmd::ApplyBatch { batch } => self.apply_batch(batch, out),
            WorldCmd::Explain { row, query } => self.explain(row, query, out),
            WorldCmd::Receipt { record, accepted } => self.receipt(record, accepted, out),
            WorldCmd::Resume { area } => self.resume(area, out),
            WorldCmd::Wake => self.wake_all(),
            WorldCmd::Settle => self.settle_now(),
        }
    }

    fn locks(&self) -> LockedAxes {
        if self.settings.spatial {
            return LockedAxes::empty();
        }
        let mut l = LockedAxes::TRANSLATION_LOCKED_Z | LockedAxes::ROTATION_LOCKED_X | LockedAxes::ROTATION_LOCKED_Y;
        if !self.settings.rotation {
            l |= LockedAxes::ROTATION_LOCKED_Z;
        }
        l
    }

    fn sanitize_pose(&self, mut p: Pose) -> Pose {
        for v in &mut p.pos {
            *v = finite_or(*v, 0.0);
        }
        if !self.settings.spatial {
            p.pos[2] = 0.0;
            if !self.settings.rotation {
                p.rot = Pose::IDENTITY_ROT;
            }
        }
        p
    }

    fn set_settings(&mut self, s: WorldSettings, out: &mut Outbox) {
        let s = sanitize_settings(s);
        let old = std::mem::replace(&mut self.settings, s);
        self.phys.params.num_solver_iterations = self.settings.solver_iterations as usize;
        let locks = self.locks();
        let relock = old.spatial != self.settings.spatial || old.rotation != self.settings.rotation;
        let damp = old.damping != self.settings.damping;
        let sleep = old.sleep_speed != self.settings.sleep_speed;
        if relock || damp || sleep {
            for b in self.slots.iter().flatten() {
                let rb = &mut self.phys.bodies[b.handle];
                if relock {
                    rb.set_locked_axes(locks, true);
                }
                if damp {
                    rb.set_linear_damping(self.settings.damping);
                    rb.set_angular_damping(self.settings.damping);
                }
                if sleep {
                    rb.activation_mut().normalized_linear_threshold = self.settings.sleep_speed / LENGTH_UNIT;
                }
            }
        }
        if old.slab != self.settings.slab || old.spatial != self.settings.spatial {
            for row in self.rows() {
                self.schedule_resize(row);
            }
        }
        if old.rules_paused != self.settings.rules_paused || old.spatial != self.settings.spatial {
            self.reevaluate_all(out);
            self.wake_all();
            for g in 0..self.graphs.len() {
                self.restart_graph(g);
            }
        }
    }

    fn insert_rapier(&mut self, row: Row, spec: &BodySpec, flags: u32) -> (RigidBodyHandle, ColliderHandle) {
        let frozen = flags & FROZEN != 0;
        let builder = match spec.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
            BodyKind::Pinned => RigidBodyBuilder::fixed(),
        };
        let rb = builder
            .pose(to_rpose(&spec.pose))
            .linear_damping(self.settings.damping)
            .angular_damping(self.settings.damping)
            .locked_axes(self.locks())
            .user_data(row as u128)
            .dominance_group(if frozen { OBSTACLE_DOMINANCE } else { 0 })
            .sleeping(frozen)
            .build();
        let h = self.phys.bodies.insert(rb);
        self.phys.bodies[h].activation_mut().normalized_linear_threshold = self.settings.sleep_speed / LENGTH_UNIT;
        let co = ColliderBuilder::cuboid(spec.size[0] * 0.5, spec.size[1] * 0.5, self.depth_half([spec.size[0] * 0.5, spec.size[1] * 0.5]))
            .density(1.0)
            .friction(FRICTION)
            .restitution(0.0)
            .user_data(collider_data(row, spec.group))
            .active_hooks(if spec.group.is_some() { ActiveHooks::FILTER_CONTACT_PAIRS } else { ActiveHooks::empty() })
            .build();
        let c = self.phys.colliders.insert_with_parent(co, h, &mut self.phys.bodies);
        (h, c)
    }

    fn add_body(&mut self, row: Row, spec: BodySpec, internal_flags: u32, out: &mut Outbox) {
        if self.rows.contains_key(&row) {
            self.remove_body(row);
        }
        let mut spec = spec;
        spec.pose = self.sanitize_pose(spec.pose);
        spec.size = spec.size.map(|v| finite_or(v, 1.0).clamp(1.0, 100_000.0));
        let flags = (spec.flags & body_flags::PUBLIC) | internal_flags;
        let (handle, collider) = self.insert_rapier(row, &spec, flags);
        let body = Body {
            row,
            handle,
            collider,
            size: spec.size,
            scale: 1.0,
            kind: spec.kind,
            flags,
            record: spec.record,
            group: spec.group,
            source: spec.source,
            inside: Vec::new(),
            reach: Vec::new(),
            held: None,
            changed: false,
            resize: false,
        };
        let slot = match self.free.pop() {
            Some(s) => {
                self.slots[s as usize] = Some(body);
                s
            }
            None => {
                self.slots.push(Some(body));
                (self.slots.len() - 1) as u32
            }
        };
        self.rows.insert(row, slot);
        // A card that appears inside an Area has not crossed into it.
        self.update_membership(slot as usize, false, out);
        self.mark_changed(row);
    }

    fn remove_body(&mut self, row: Row) {
        let Some(slot) = self.rows.remove(&row) else { return };
        let b = self.slots[slot as usize].take().expect("row map");
        self.free.push(slot);
        if let Some(rec) = b.record {
            let eff = b.held.as_ref().map_or(&b.inside, |h| &h.pickup_inside);
            for &a in eff {
                self.record_sub(rec, a);
            }
        }
        for &a in &b.reach {
            if let Some(ar) = self.areas.get_mut(a) {
                sorted_remove(&mut ar.reach_members, row);
                ar.sort_dirty = true;
            }
            if let Some(g) = self.graph_index(a) {
                self.graphs[g].dirty = true;
            }
        }
        sorted_remove(&mut self.held, row);
        self.forced.retain(|h| *h != b.handle);
        self.pending_resize.retain(|r| *r != row);
        self.phys.remove(b.handle);
    }

    fn schedule_resize(&mut self, row: Row) {
        if let Some(s) = self.slot_of(row) {
            let b = self.slots[s].as_mut().expect("row map");
            if !b.resize {
                b.resize = true;
                self.pending_resize.push(row);
            }
        }
    }

    fn resize(&mut self, row: Row, size: [f64; 2]) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        b.size = size.map(|v| finite_or(v, 1.0).clamp(1.0, 100_000.0));
        let reach = b.reach.clone();
        self.schedule_resize(row);
        self.mark_dirty_around(&reach);
        self.restart_graphs_of(row);
    }

    fn set_record(&mut self, row: Row, record: Option<RecordKey>, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        if b.record == record {
            return;
        }
        let old = std::mem::replace(&mut b.record, record);
        let eff: Vec<AreaId> = b.held.as_ref().map_or(&b.inside, |h| &h.pickup_inside).clone();
        let (reach, h) = (b.reach.clone(), b.handle);
        for &a in &eff {
            if let Some(o) = old {
                self.record_sub(o, a);
            }
            if let Some(n) = record {
                self.record_add(n, a);
            }
        }
        self.update_scale(s, out);
        self.mark_dirty_around(&reach);
        self.restart_graphs_of(row);
        self.phys.wake(h);
    }

    fn set_group(&mut self, row: Row, group: Option<GroupId>) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        if b.group == group {
            return;
        }
        b.group = group;
        let (c, h) = (b.collider, b.handle);
        let co = &mut self.phys.colliders[c];
        co.user_data = collider_data(row, group);
        co.set_active_hooks(if group.is_some() { ActiveHooks::FILTER_CONTACT_PAIRS } else { ActiveHooks::empty() });
        self.phys.wake(h);
    }

    fn set_kind(&mut self, row: Row, kind: BodyKind) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        if b.kind == kind {
            return;
        }
        b.kind = kind;
        let (h, held, ty, reach) = (b.handle, b.held.is_some(), b.rapier_type(), b.reach.clone());
        if !held {
            self.phys.bodies[h].set_body_type(ty, true);
        }
        self.mark_dirty_around(&reach);
    }

    fn set_flags(&mut self, row: Row, flags: u32, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        let new = (flags & body_flags::PUBLIC) | (b.flags & !body_flags::PUBLIC);
        if new == b.flags {
            return;
        }
        b.flags = new;
        let (h, reach) = (b.handle, b.reach.clone());
        self.update_membership(s, false, out);
        self.mark_dirty_around(&reach);
        self.phys.wake(h);
    }

    fn move_body(&mut self, row: Row, pose: Pose, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        if self.slots[s].as_ref().expect("row map").held.is_some() {
            // A held card goes where the pointer is.
            self.hold(row, pose, out);
            return;
        }
        let pose = self.sanitize_pose(pose);
        let h = self.slots[s].as_ref().expect("row map").handle;
        let rb = &mut self.phys.bodies[h];
        rb.set_position(to_rpose(&pose), true);
        rb.set_linvel(Vector::ZERO, true);
        rb.set_angvel(Vector::ZERO, true);
        self.mark_changed(row);
        self.update_membership(s, true, out);
        self.restart_graphs_of(row);
    }

    /// Picks the body up, or moves its target. A held body is kinematic: it follows the pointer
    /// at the next steps and receives no force (R27).
    fn hold(&mut self, row: Row, target: Pose, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        let t = self.sanitize_pose(target).pos;
        let tick = self.tick;
        let pose = self.pose(row).expect("row map");
        let b = self.slots[s].as_mut().expect("row map");
        let h = b.handle;
        match &mut b.held {
            Some(held) => {
                if held.target != t {
                    held.prev_target = held.target;
                    held.prev_tick = held.target_tick;
                    held.target = t;
                    held.target_tick = tick;
                }
            }
            None => {
                b.held = Some(Held { target: t, target_tick: tick, prev_target: pose.pos, prev_tick: tick, pickup: pose, pickup_inside: b.inside.clone() });
                self.phys.bodies[h].set_body_type(RigidBodyType::KinematicPositionBased, true);
                sorted_insert(&mut self.held, row);
                self.mark_changed(row);
            }
        }
        if !self.settings.physics {
            // No stepping: the body is where the Stage puts the card; membership follows it.
            let mut p = self.pose(row).expect("row map");
            p.pos = t;
            self.phys.bodies[h].set_position(to_rpose(&p), false);
            self.update_membership(s, true, out);
        }
        self.restart_graphs_of(row);
    }

    fn release(&mut self, row: Row, vel: Option<[f64; 3]>, cancel: bool, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_ref().expect("row map");
        let Some(held) = b.held.clone() else { return };
        let (h, ty, dynamic) = (b.handle, b.rapier_type(), b.kind == BodyKind::Dynamic);
        // The throw: the velocity of the drag's last movement, unless the pointer had stopped.
        let v = vel.map(|v| v.map(|x| finite_or(x, 0.0))).unwrap_or_else(|| {
            if self.tick.saturating_sub(held.target_tick) > THROW_STALE_TICKS || held.target_tick == held.prev_tick {
                [0.0; 3]
            } else {
                let dt = (held.target_tick - held.prev_tick) as f64 * DT;
                [0, 1, 2].map(|k| (held.target[k] - held.prev_target[k]) / dt)
            }
        });
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let v = if speed > self.settings.max_drag_speed { v.map(|x| x * self.settings.max_drag_speed / speed) } else { v };
        let spatial = self.settings.spatial;
        let rb = &mut self.phys.bodies[h];
        rb.set_body_type(ty, true);
        if cancel {
            rb.set_position(to_rpose(&held.pickup), true);
            rb.set_linvel(Vector::ZERO, true);
        } else if dynamic {
            rb.set_linvel(Vector::new(v[0], v[1], if spatial { v[2] } else { 0.0 }), true);
        }
        if dynamic {
            rb.set_angvel(Vector::ZERO, true);
        }
        // Geometry first, while the card still counts as where it was picked up.
        self.update_membership(s, false, out);
        let b = self.slots[s].as_mut().expect("row map");
        b.held = None;
        let (record, inside) = (b.record, b.inside.clone());
        sorted_remove(&mut self.held, row);
        // The settled change, once, on release (R43).
        let (mut entered, mut left) = (Vec::new(), Vec::new());
        diff_sorted(&held.pickup_inside, &inside, &mut entered, &mut left);
        if !cancel && (!entered.is_empty() || !left.is_empty()) {
            out.stage.push(DynEvent::Area(AreaChange { tick: self.tick, row, left: left.clone().into(), entered: entered.clone().into(), held: false }));
        }
        if let Some(rec) = record {
            let (rec_left, rec_entered) = self.apply_record_diff(rec, &held.pickup_inside, &inside);
            if !cancel && (!rec_left.is_empty() || !rec_entered.is_empty()) {
                self.record_moved(rec, row, rec_left, rec_entered, true, out);
            }
        }
        self.mark_changed(row);
        self.restart_graphs_of(row);
    }

    fn set_area(&mut self, id: AreaId, spec: AreaSpec, out: &mut Outbox) {
        let old_reach: Vec<Row> = self.areas.get(id).map(|a| a.reach_members.clone()).unwrap_or_default();
        let graph = spec.graph;
        let old = self.areas.upsert(id, spec);
        let moved = old.as_ref().is_none_or(|o| {
            let n = &self.areas.get(id).expect("just set").spec;
            o.centre != n.centre || o.angle != n.angle || o.plane != n.plane
        });
        match (graph, self.graph_index(id)) {
            (Some(s), Some(g)) => {
                let s = crate::graph::sanitize(s);
                if self.graphs[g].settings != s {
                    self.graphs[g].settings = s;
                    self.restart_graph(g);
                } else if moved {
                    self.restart_graph(g);
                }
                self.graphs[g].dirty = true;
            }
            (Some(s), None) => {
                let i = self.graphs.partition_point(|g| g.area < id);
                self.graphs.insert(i, Graph::new(id, s));
            }
            (None, Some(g)) => {
                self.graphs.remove(g);
            }
            (None, None) => {}
        }
        // Membership changes caused by the Area itself are not crossings (DECISIONS.md D-12).
        self.reevaluate_all(out);
        let new_reach: Vec<Row> = self.areas.get(id).map(|a| a.reach_members.clone()).unwrap_or_default();
        self.wake_rows(old_reach.into_iter().chain(new_reach));
    }

    fn remove_area(&mut self, id: AreaId, out: &mut Outbox) {
        let Some(old) = self.areas.remove(id) else { return };
        if let Some(g) = self.graph_index(id) {
            self.graphs.remove(g);
        }
        self.rules.remove(&id);
        self.eligible_inside.retain(|e| e.0 != id);
        self.reevaluate_all(out);
        self.wake_rows(old.reach_members.into_iter());
    }

    fn set_rules(&mut self, area: AreaId, rules: Option<Box<AreaRules>>) {
        match rules {
            Some(r) => {
                self.rules.insert(area, *r);
            }
            None => {
                self.rules.remove(&area);
            }
        }
    }

    fn set_links(&mut self, links: &[(Row, Row)]) {
        let mut v: Vec<(Row, Row)> = links.iter().filter(|l| l.0 != l.1).map(|&(a, b)| (a.min(b), a.max(b))).collect();
        v.sort_unstable();
        v.dedup();
        if v != self.links {
            self.links = v;
            self.links_changed = true;
        }
    }

    fn explain(&mut self, row: Row, query: u32, out: &mut Outbox) {
        let lines = match self.body(row) {
            Some(b) => {
                let p = self.phys.translation(b.handle);
                self.areas.explain(&b.who(), p, self.settings.spatial, self.settings.rules_paused)
            }
            None => Vec::new(),
        };
        out.content.push(DynContentEvent::Influence { row, query, lines: lines.into() });
    }

    fn settle_batch(&mut self, batch: BatchId, bodies: Vec<(Row, BodySpec)>, ticks: u32) {
        if self.batches.iter().any(|b| b.id == batch) {
            return;
        }
        let mut w = World::new(self.id, WorldSettings { physics: true, ..self.settings.clone() });
        let mut sink = Outbox::default();
        for a in &self.areas.list {
            w.areas.upsert(a.id, a.spec.clone());
            if let Some(s) = a.spec.graph {
                let i = w.graphs.partition_point(|g| g.area < a.id);
                w.graphs.insert(i, Graph::new(a.id, s));
            }
        }
        // The world's other bodies hold still: obstacles the batch collides with and sorts among.
        for row in self.rows() {
            let b = self.body(row).expect("row map");
            let pose = from_rpose(self.phys.bodies[b.handle].position(), 1.0);
            let spec = BodySpec { pose, size: b.size, kind: b.kind, group: b.group, record: b.record, source: b.source, flags: b.flags & body_flags::PUBLIC };
            w.add_body(row, spec, FROZEN, &mut sink);
        }
        w.links = self.links.clone();
        w.links_changed = true;
        for (row, spec) in &bodies {
            w.add_body(*row, spec.clone(), 0, &mut sink);
        }
        self.batches.push(Batch { id: batch, world: Box::new(w), specs: bodies, ticks_left: ticks.clamp(1, MAX_BATCH_TICKS) });
    }

    /// Advances the batches by at most `max_ticks` steps in all. Returns the batches that have
    /// just finished: the caller applies each with [`WorldCmd::ApplyBatch`] at a tick boundary.
    pub fn run_batches(&mut self, max_ticks: u32) -> Vec<BatchId> {
        let mut done = Vec::new();
        let mut budget = max_ticks;
        let mut sink = Outbox::default();
        for b in &mut self.batches {
            if b.ticks_left == 0 {
                continue;
            }
            let n = b.ticks_left.min(budget);
            for _ in 0..n {
                b.world.step(&mut sink);
                sink.clear();
            }
            b.ticks_left -= n;
            budget -= n;
            if b.ticks_left == 0 {
                done.push(b.id);
            }
            if budget == 0 {
                break;
            }
        }
        done
    }

    fn apply_batch(&mut self, batch: BatchId, out: &mut Outbox) {
        let Some(i) = self.batches.iter().position(|b| b.id == batch) else { return };
        let mut b = self.batches.remove(i);
        let mut sink = Outbox::default();
        while b.ticks_left > 0 {
            b.world.step(&mut sink);
            sink.clear();
            b.ticks_left -= 1;
        }
        let mut rows = Vec::with_capacity(b.specs.len());
        for (row, mut spec) in b.specs {
            if let Some(p) = b.world.pose(row) {
                spec.pose = Pose { pos: p.pos, rot: p.rot, scale: 1.0 };
            }
            self.add_body(row, spec, 0, out);
            rows.push(row);
        }
        out.stage.push(DynEvent::Placed { batch, rows: rows.into() });
        out.content.push(DynContentEvent::BatchPlaced { world: self.id, batch });
    }

    fn cancel_batch(&mut self, batch: BatchId, out: &mut Outbox) {
        if let Some(i) = self.batches.iter().position(|b| b.id == batch) {
            self.batches.remove(i);
            out.content.push(DynContentEvent::BatchCancelled { world: self.id, batch });
        }
    }

    fn receipt(&mut self, record: RecordKey, accepted: bool, out: &mut Outbox) {
        let refused = self.trig.completed(record, accepted);
        if !refused.is_empty() {
            out.content.push(DynContentEvent::Suspended { world: self.id, areas: refused.into(), conflict: crate::contract::Conflict::Refused });
        }
        let settings = self.trigger_settings();
        for mv in self.trig.take_ready(&settings) {
            self.decide_and_emit(mv, out);
        }
    }

    fn resume(&mut self, area: AreaId, out: &mut Outbox) {
        self.trig.resume(area);
        let was_paused = self.areas.get_mut(area).is_some_and(|a| std::mem::replace(&mut a.paused, false));
        if was_paused {
            self.reevaluate_all(out);
            let reach: Vec<Row> = self.areas.get(area).map(|a| a.reach_members.clone()).unwrap_or_default();
            self.wake_rows(reach.into_iter());
        }
    }

    fn settle_now(&mut self) {
        for g in &mut self.graphs {
            g.heat = 0.0;
        }
        for b in self.slots.iter().flatten() {
            if b.held.is_none() && b.kind == BodyKind::Dynamic {
                self.phys.bodies[b.handle].sleep();
            }
        }
    }

    // ── membership, Records, triggers, scale ─────────────────────────────────────────────────

    fn record_add(&mut self, rec: RecordKey, area: AreaId) -> bool {
        let v = self.record_areas.entry(rec).or_default();
        match v.binary_search_by_key(&area, |e| e.0) {
            Ok(i) => {
                v[i].1 += 1;
                false
            }
            Err(i) => {
                v.insert(i, (area, 1));
                true
            }
        }
    }

    fn record_sub(&mut self, rec: RecordKey, area: AreaId) -> bool {
        let Some(v) = self.record_areas.get_mut(&rec) else { return false };
        let Ok(i) = v.binary_search_by_key(&area, |e| e.0) else { return false };
        v[i].1 -= 1;
        if v[i].1 > 0 {
            return false;
        }
        v.remove(i);
        if v.is_empty() {
            self.record_areas.remove(&rec);
        }
        true
    }

    /// Moves a Record's counts from one card membership to another. Returns the Areas the
    /// Record as a whole left and entered.
    fn apply_record_diff(&mut self, rec: RecordKey, before: &[AreaId], after: &[AreaId]) -> (Vec<AreaId>, Vec<AreaId>) {
        let (mut entered, mut left) = (Vec::new(), Vec::new());
        diff_sorted(before, after, &mut entered, &mut left);
        let rec_left: Vec<AreaId> = left.into_iter().filter(|&a| self.record_sub(rec, a)).collect();
        let rec_entered: Vec<AreaId> = entered.into_iter().filter(|&a| self.record_add(rec, a)).collect();
        (rec_left, rec_entered)
    }

    /// A Record left and entered Areas in one move: the triggers decide (R41–R43).
    fn record_moved(&mut self, rec: RecordKey, row: Row, left: Vec<AreaId>, entered: Vec<AreaId>, released: bool, out: &mut Outbox) {
        for &a in &entered {
            let ok = self.rules.get(&a).and_then(|r| r.filter.as_ref()).is_none_or(|f| f.contains(rec));
            if ok {
                self.eligible_inside.insert((a, rec));
            }
        }
        if !self.rules.is_empty() {
            let mv = RecordMove { tick: self.tick, record: rec, row, left: left.clone(), entered, inside: self.record_inside(rec), released };
            self.decide_and_emit(mv, out);
        }
        for &a in &left {
            self.eligible_inside.remove(&(a, rec));
        }
    }

    fn decide_and_emit(&mut self, mv: RecordMove, out: &mut Outbox) {
        let settings = self.trigger_settings();
        let d = decide(&self.trig, &mv, &Book { rules: &self.rules, eligible_inside: &self.eligible_inside }, &settings);
        self.trig.commit(&mv, &d, &settings);
        match d {
            Decision::Write(change) => out.content.push(DynContentEvent::Write { world: self.id, tick: mv.tick, row: mv.row, change }),
            Decision::Suspend { areas, conflict } => out.content.push(DynContentEvent::Suspended { world: self.id, areas: areas.into(), conflict }),
            Decision::Pause { area, reason } => {
                // A paused Area's forces stop too: the cycle ends (R42).
                if let Some(a) = self.areas.get_mut(area) {
                    a.paused = true;
                }
                self.reevaluate_all(out);
                out.content.push(DynContentEvent::Paused { world: self.id, area, reason });
            }
            Decision::Defer | Decision::Nothing => {}
        }
    }

    /// Recomputes which drawn shapes and reaches contain the body. With `emit`, crossings become
    /// events: a placement's change for the Stage (a preview while held), and one combined
    /// change per Record for the triggers; without, only the counts move (a body added, an Area
    /// changed).
    fn update_membership(&mut self, slot: usize, emit: bool, out: &mut Outbox) {
        let spatial = self.settings.spatial;
        let (row, h, exempt) = {
            let b = self.slots[slot].as_ref().expect("slot");
            (b.row, b.handle, b.exempt())
        };
        let p = self.phys.translation(h);
        let mut inside = std::mem::take(&mut self.scr.inside);
        let mut reach = std::mem::take(&mut self.scr.reach);
        if exempt {
            inside.clear();
            reach.clear();
        } else {
            self.areas.membership(p, spatial, &mut inside, &mut reach, &mut self.scr.cand);
        }
        let b = self.slots[slot].as_ref().expect("slot");
        let inside_changed = inside != b.inside;
        let reach_changed = reach != b.reach;

        if inside_changed {
            let (mut entered, mut left) = (std::mem::take(&mut self.scr.entered), std::mem::take(&mut self.scr.left));
            diff_sorted(&b.inside, &inside, &mut entered, &mut left);
            let (held, record) = (b.held.is_some(), b.record);
            if emit {
                out.stage.push(DynEvent::Area(AreaChange { tick: self.tick, row, left: left.as_slice().into(), entered: entered.as_slice().into(), held }));
            }
            if !held && let Some(rec) = record {
                let rec_left: Vec<AreaId> = left.iter().copied().filter(|&a| self.record_sub(rec, a)).collect();
                let rec_entered: Vec<AreaId> = entered.iter().copied().filter(|&a| self.record_add(rec, a)).collect();
                if emit && (!rec_left.is_empty() || !rec_entered.is_empty()) {
                    self.record_moved(rec, row, rec_left, rec_entered, false, out);
                }
            }
            self.scr.entered = entered;
            self.scr.left = left;
            let b = self.slots[slot].as_mut().expect("slot");
            std::mem::swap(&mut b.inside, &mut inside);
            // Shields depend on what the body is inside: the rows and layouts around it may change.
            let around = b.reach.clone();
            self.mark_dirty_around(&around);
            self.update_scale(slot, out);
        }
        if reach_changed {
            let (mut entered, mut left) = (std::mem::take(&mut self.scr.entered), std::mem::take(&mut self.scr.left));
            let b = self.slots[slot].as_ref().expect("slot");
            diff_sorted(&b.reach, &reach, &mut entered, &mut left);
            for &a in &left {
                if let Some(ar) = self.areas.get_mut(a) {
                    sorted_remove(&mut ar.reach_members, row);
                }
            }
            for &a in &entered {
                if let Some(ar) = self.areas.get_mut(a) {
                    sorted_insert(&mut ar.reach_members, row);
                }
            }
            self.mark_dirty_around(&left);
            self.mark_dirty_around(&entered);
            self.mark_dirty_around(&reach);
            self.scr.entered = entered;
            self.scr.left = left;
            let b = self.slots[slot].as_mut().expect("slot");
            std::mem::swap(&mut b.reach, &mut reach);
        }
        self.scr.inside = inside;
        self.scr.reach = reach;
    }

    fn update_scale(&mut self, slot: usize, out: &mut Outbox) {
        let b = self.slots[slot].as_ref().expect("slot");
        let s = self.areas.scale_of(&b.who(), self.settings.rules_paused);
        if (s - b.scale).abs() <= 1e-12 {
            return;
        }
        let (row, reach) = (b.row, b.reach.clone());
        self.slots[slot].as_mut().expect("slot").scale = s;
        out.stage.push(DynEvent::Scale { row, scale: s as f32 });
        self.schedule_resize(row);
        self.mark_changed(row);
        self.mark_dirty_around(&reach);
        self.restart_graphs_of(row);
    }

    /// Every body's membership again, without crossings (an Area or a setting changed).
    fn reevaluate_all(&mut self, out: &mut Outbox) {
        for slot in 0..self.slots.len() {
            if self.slots[slot].is_some() {
                self.update_membership(slot, false, out);
                self.update_scale(slot, out);
            }
        }
        for a in &mut self.areas.list {
            a.sort_dirty = true;
        }
        for g in &mut self.graphs {
            g.dirty = true;
        }
    }

    fn mark_dirty_around(&mut self, areas: &[AreaId]) {
        for &id in areas {
            if let Some(a) = self.areas.get_mut(id) {
                a.sort_dirty = true;
            }
            if let Some(g) = self.graph_index(id) {
                self.graphs[g].dirty = true;
            }
        }
    }

    fn mark_changed(&mut self, row: Row) {
        if let Some(s) = self.slot_of(row) {
            let b = self.slots[s].as_mut().expect("row map");
            if !b.changed {
                b.changed = true;
                self.changed.push(row);
            }
        }
    }

    fn wake_all(&mut self) {
        let hs: Vec<RigidBodyHandle> = self.slots.iter().flatten().map(|b| b.handle).collect();
        for h in hs {
            self.phys.wake(h);
        }
    }

    fn wake_rows(&mut self, rows: impl Iterator<Item = Row>) {
        for row in rows {
            if let Some(b) = self.body(row) {
                let h = b.handle;
                self.phys.wake(h);
            }
        }
    }

    // ── layouts and sorted rows ──────────────────────────────────────────────────────────────

    fn restart_graph(&mut self, g: usize) {
        let cold = !self.graphs[g].is_warm();
        self.graphs[g].restart();
        if cold {
            let hs: Vec<RigidBodyHandle> = self.graphs[g].members.iter().filter_map(|&r| self.body(r).map(|b| b.handle)).collect();
            for h in hs {
                self.phys.wake(h);
            }
        }
    }

    /// A member moved by anything but the layout, resized, rescaled or given another Record:
    /// its layouts start again (R49).
    fn restart_graphs_of(&mut self, row: Row) {
        for g in 0..self.graphs.len() {
            if self.graphs[g].members.binary_search(&row).is_ok() {
                self.restart_graph(g);
            }
        }
    }

    fn is_layout_member(&self, ai: usize, row: Row) -> bool {
        let a = &self.areas.list[ai];
        let Some(b) = self.body(row) else { return false };
        if b.exempt() || b.flags & body_flags::NOT_IN_LAYOUT != 0 {
            return false;
        }
        let who = b.who();
        if !affects(a, &who, Effect::Layout) || self.areas.shield_of(ai, &who, true).is_some() {
            return false;
        }
        if a.spec.own_cards_only && b.source != Some(a.id) {
            return false;
        }
        !matches!((a.spec.source_group, b.group), (Some(sg), Some(g)) if sg == g)
    }

    /// Sorted rows and layout memberships whose inputs changed.
    fn refresh(&mut self) {
        for ai in 0..self.areas.list.len() {
            if !self.areas.list[ai].sort_dirty {
                continue;
            }
            if self.areas.list[ai].spec.sort.is_none() {
                self.areas.list[ai].sort_places.clear();
                self.areas.list[ai].sort_dirty = false;
                continue;
            }
            self.recompute_sort(ai);
        }
        let links_changed = std::mem::take(&mut self.links_changed);
        for g in 0..self.graphs.len() {
            if !self.graphs[g].dirty && !links_changed {
                continue;
            }
            let Some(ai) = self.areas.index(self.graphs[g].area) else { continue };
            let members: Vec<Row> = self.areas.list[ai].reach_members.iter().copied().filter(|&r| self.is_layout_member(ai, r)).collect();
            let joined_or_left = self.graphs[g].set_members(members);
            let relinked = (joined_or_left || links_changed) && self.graphs[g].rebuild_links(&self.links);
            if joined_or_left || relinked {
                self.restart_graph(g);
            }
        }
    }

    fn recompute_sort(&mut self, ai: usize) {
        let mut items = std::mem::take(&mut self.scr.sort_items);
        items.clear();
        {
            let a = &self.areas.list[ai];
            let axis = a.spec.sort.expect("sorting Area").axis;
            for &row in &a.reach_members {
                let Some(b) = self.body(row) else { continue };
                if b.kind == BodyKind::Pinned {
                    continue;
                }
                let who = b.who();
                if !affects(a, &who, Effect::Sort) || self.areas.shield_of(ai, &who, false).is_some() {
                    continue;
                }
                let key = match (&a.spec.selector, b.record) {
                    (Some(set), Some(r)) => (0u8, set.rank(r).unwrap_or(u32::MAX) as u64, row),
                    (None, Some(r)) => (0, r, row),
                    (_, None) => (1, 0, row),
                };
                items.push(SortItem { row, key, len: a.length_along_axis(b.half(), axis) });
            }
        }
        let before = std::mem::take(&mut self.areas.list[ai].sort_places);
        self.areas.list[ai].set_sort_places(&mut items);
        if before != self.areas.list[ai].sort_places {
            // Places moved: the items go to their new places.
            let rows: Vec<Row> = self.areas.list[ai].sort_places.iter().map(|e| e.0).collect();
            self.wake_rows(rows.into_iter());
        }
        self.scr.sort_items = items;
    }

    // ── the step ─────────────────────────────────────────────────────────────────────────────

    /// Brings derived state up to date after commands, without stepping. The physics thread
    /// calls it for a world with physics off; [`Self::step`] calls it itself.
    pub fn settle_commands(&mut self) {
        self.refresh();
    }

    /// One fixed step of 1/120 s (`05g` §1).
    pub fn step(&mut self, out: &mut Outbox) {
        self.refresh();
        if !self.settings.physics {
            return;
        }
        let t0 = Instant::now();
        self.apply_resizes();
        self.drive_held();
        for h in self.forced.drain(..) {
            if let Some(rb) = self.phys.bodies.get_mut(h) {
                rb.reset_forces(false);
            }
        }
        // The bodies the solver will move, ascending rows.
        self.scr.active.clear();
        {
            let Phys { islands, bodies, .. } = &self.phys;
            for h in islands.active_bodies() {
                self.scr.active.push((bodies[h].user_data as Row, h));
            }
        }
        self.scr.active.sort_unstable_by_key(|e| e.0);
        self.stats.awake = self.scr.active.len() as u32;
        self.apply_area_forces();
        self.apply_layout_forces();
        let t1 = Instant::now();
        let g = self.settings.gravity;
        self.phys.step(Vector::new(g[0], g[1], g[2]), &self.hooks);
        let t2 = Instant::now();
        for gi in 0..self.graphs.len() {
            if self.graph_running(&self.graphs[gi]) {
                self.graphs[gi].cool(DT);
            }
        }
        // Moved: awake before the step, or woken during it.
        let mut moved = std::mem::take(&mut self.scr.moved);
        moved.clear();
        moved.extend(self.scr.active.iter().map(|e| e.0));
        {
            let Phys { islands, bodies, .. } = &self.phys;
            moved.extend(islands.active_bodies().map(|h| bodies[h].user_data as Row));
        }
        moved.sort_unstable();
        moved.dedup();
        for &row in &moved {
            if let Some(s) = self.slot_of(row) {
                self.mark_changed(row);
                self.update_membership(s, true, out);
            }
        }
        self.scr.moved = moved;
        self.refresh();
        self.tick += 1;
        self.fresh = false;
        let t3 = Instant::now();
        self.stats.forces_ns = (t1 - t0).as_nanos() as u64;
        self.stats.solver_ns = (t2 - t1).as_nanos() as u64;
        self.stats.after_ns = (t3 - t2).as_nanos() as u64;
    }

    fn apply_resizes(&mut self) {
        let rows = std::mem::take(&mut self.pending_resize);
        for row in rows {
            let Some(s) = self.slot_of(row) else { continue };
            let b = self.slots[s].as_mut().expect("row map");
            b.resize = false;
            let half = b.half();
            let (c, h) = (b.collider, b.handle);
            let hz = self.depth_half(half);
            self.phys.colliders[c].set_shape(SharedShape::cuboid(half[0], half[1], hz));
            self.phys.wake(h);
        }
    }

    /// Half the collider's depth. Spatial: the slab. Flat: deeper than the card is wide, so
    /// that two overlapping cards always separate in the plane — with translation along z
    /// locked, a contact whose shallowest axis is z could never be resolved (DECISIONS.md D-09).
    fn depth_half(&self, half: V2) -> f64 {
        if self.settings.spatial { self.settings.slab * 0.5 } else { half[0].max(half[1]) + 1.0 }
    }

    /// A held body moves toward the pointer, at most `max_drag_speed` (`02f` §12.2).
    fn drive_held(&mut self) {
        let max_step = self.settings.max_drag_speed * DT;
        let spatial = self.settings.spatial;
        for &row in &self.held {
            let Some(&s) = self.rows.get(&row) else { continue };
            let b = self.slots[s as usize].as_ref().expect("row map");
            let Some(held) = &b.held else { continue };
            let rb = &mut self.phys.bodies[b.handle];
            let cur = rb.translation();
            let mut d = [held.target[0] - cur.x, held.target[1] - cur.y, if spatial { held.target[2] - cur.z } else { 0.0 }];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > max_step {
                let k = max_step / l;
                d = d.map(|v| v * k);
            }
            rb.set_next_kinematic_translation(Vector::new(cur.x + d[0], cur.y + d[1], cur.z + d[2]));
        }
    }

    fn apply_area_forces(&mut self) {
        if self.areas.is_empty() || self.settings.rules_paused {
            return;
        }
        for k in 0..self.scr.active.len() {
            let (row, h) = self.scr.active[k];
            let Some(&s) = self.rows.get(&row) else { continue };
            let b = self.slots[s as usize].as_ref().expect("row map");
            if !b.receives_area() {
                continue;
            }
            let t = self.phys.bodies[h].translation();
            let acc = self.areas.area_acc(&b.who(), &b.reach, [t.x, t.y], false);
            if acc != [0.0, 0.0] {
                let rb = &mut self.phys.bodies[h];
                let m = rb.mass();
                rb.add_force(Vector::new(acc[0] * m, acc[1] * m, 0.0), false);
                self.forced.push(h);
            }
        }
    }

    fn apply_layout_forces(&mut self) {
        self.stats.pairs = 0;
        self.stats.layout_members = 0;
        for gi in 0..self.graphs.len() {
            let g = &self.graphs[gi];
            if !g.is_warm() || g.members.is_empty() || !self.graph_running(g) {
                continue;
            }
            let Some(area) = self.areas.get(g.area) else { continue };
            let target = area.target();
            let (mut pos, mut half, mut acc) = (std::mem::take(&mut self.scr.pos), std::mem::take(&mut self.scr.half), std::mem::take(&mut self.scr.acc));
            pos.clear();
            half.clear();
            for &row in &g.members {
                let b = self.body(row).expect("layout member");
                let t = self.phys.bodies[b.handle].translation();
                pos.push([t.x - target[0], t.y - target[1]]);
                half.push(b.half());
            }
            layout_acc(&g.settings, g.heat, &pos, &half, &g.links, &mut acc, &mut self.scr.layout);
            self.stats.pairs += self.scr.layout.pairs;
            for (k, &row) in self.graphs[gi].members.iter().enumerate() {
                let b = self.slots[self.rows[&row] as usize].as_ref().expect("layout member");
                if !b.receives_layout() {
                    continue;
                }
                self.stats.layout_members += 1;
                let a = acc[k];
                if a == [0.0, 0.0] {
                    continue;
                }
                let rb = &mut self.phys.bodies[b.handle];
                let m = rb.mass();
                // A warm layout keeps its members awake (R26: it rests once it has cooled).
                rb.add_force(Vector::new(a[0] * m, a[1] * m, 0.0), true);
                self.forced.push(b.handle);
            }
            self.scr.pos = pos;
            self.scr.half = half;
            self.scr.acc = acc;
        }
    }

    /// Moves the poses of every body changed since the last call into `poses`, ascending rows:
    /// awake bodies, bodies that fell asleep (zero velocity), bodies moved by commands.
    pub fn drain_changed(&mut self, poses: &mut Vec<(Row, Pose, Vel)>) {
        let mut changed = std::mem::take(&mut self.changed);
        changed.sort_unstable();
        changed.dedup();
        for &row in &changed {
            let Some(&s) = self.rows.get(&row) else { continue };
            let b = self.slots[s as usize].as_mut().expect("row map");
            b.changed = false;
            let (h, scale) = (b.handle, b.scale);
            poses.push((row, from_rpose(self.phys.bodies[h].position(), scale), self.vel_of(h)));
        }
        changed.clear();
        self.changed = changed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_difference() {
        let (mut e, mut l) = (Vec::new(), Vec::new());
        diff_sorted(&[1, 3, 5], &[2, 3, 6], &mut e, &mut l);
        assert_eq!(e, vec![2, 6]);
        assert_eq!(l, vec![1, 5]);
    }

    #[test]
    fn pose_round_trip() {
        let p = Pose { pos: [1.5, -2.25, 0.0], rot: [0.0, 0.0, 0.38268343, 0.9238795], scale: 0.5 };
        let q = from_rpose(&to_rpose(&p), 0.5);
        assert_eq!(q.pos, p.pos);
        for k in 0..4 {
            assert!((q.rot[k] - p.rot[k]).abs() < 1e-6);
        }
    }
}
