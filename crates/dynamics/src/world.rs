pub mod mechanism;
mod review;
use lince_wire::dynamics::CrossingReview;

use crate::areas::{Areas, Effect, SortItem, Who, affects};
use crate::engine::{BodyHandle, Engine, EngineSettings, Motion};
use crate::geom::V2;
use crate::graph::{Graph, HEAT_FLOOR, LayoutScratch, layout_acc};
use crate::prelayout::Prelayout;
use crate::statics::{StaticId, StaticShape};
use crate::support::{SUPPORT_TOLERANCE, SupportReport, SupportState, support_moved};
use crate::triggers::{Decision, RecordMove, RuleBook, TriggerSettings, TriggerState, decide};
use lince_wire::{
    AreaChange, AreaId, AreaRules, AreaSpec, BatchId, BodyChange, BodyKind, BodySpec, DT,
    DynContentEvent, DynEvent, Edge, GroupId, Pose, RecordKey, Row, Vel, WorldId, WorldSettings,
    body_flags,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(feature = "measure")]
use std::time::Instant;

const FROZEN: u32 = 1 << 31;
pub const MAX_BATCH_TICKS: u32 = 600;
const THROW_STALE_TICKS: u64 = 3;
pub const LAYOUT_MAX_ACC: f64 = 4_000.0;
pub const LAYOUT_MAX_SPEED: f64 = 1_000.0;
pub const GROW_SPEED: f64 = 240.0;
const GROW_GATE: f64 = 0.75;
pub const FADE_DAMPING: f64 = 16.0;
pub const OVERLAP_HOLDS: f64 = 2.0;
pub const PRELAYOUT_ITERATIONS: u32 = 100;
pub const PRELAYOUT_HEAT: f64 = 1.0;
pub const BATCH_STILL_STEPS: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub layout_max_acc: f64,
    pub layout_max_speed: f64,
    pub grow_speed: f64,
    pub fade_damping: f64,
    pub size_hold: f64,
    pub prelayout_iterations: u32,
    pub prelayout_heat: f64,
    pub prelayout_coarse_work: f64,
    pub spatial_friction: f64,
    pub flat_friction: f64,
    pub lone_sleep: bool,
    pub lone_wake_speed: f64,
    pub grid_tolerance: f64,
    pub spatial_ground: bool,
    pub mover_reach: f64,
    pub corrective_speed: f64,
    pub still_time: f64,
    pub sleep_under_load: bool,
    pub contact_hz: f64,
    pub ccd: bool,
    pub static_hz: f64,
    pub settle_time: f64,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            layout_max_acc: LAYOUT_MAX_ACC,
            layout_max_speed: LAYOUT_MAX_SPEED,
            grow_speed: GROW_SPEED,
            fade_damping: FADE_DAMPING,
            size_hold: crate::graph::SIZE_HOLD,
            prelayout_iterations: PRELAYOUT_ITERATIONS,
            prelayout_heat: PRELAYOUT_HEAT,
            prelayout_coarse_work: crate::prelayout::COARSE_WORK,
            spatial_friction: crate::engine::FRICTION,
            flat_friction: crate::engine::FLAT_FRICTION,
            lone_sleep: true,
            lone_wake_speed: crate::engine::LONE_WAKE_SPEED,
            grid_tolerance: crate::engine::GRID_TOLERANCE,
            spatial_ground: true,
            mover_reach: crate::engine::MOVER_REACH,
            corrective_speed: crate::engine::CORRECTIVE_SPEED,
            still_time: crate::engine::STILL_STEPS as f64 * DT,
            sleep_under_load: false,
            contact_hz: crate::engine::SPATIAL_CONTACT_HZ,
            ccd: true,
            static_hz: crate::engine::STATIC_HZ,
            settle_time: crate::engine::SETTLE_STEPS as f64 * DT,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WorldCmd {
    ReviseMaterial {
        row: Row,
        revision: u64,
    },
    AdoptMaterial {
        row: Row,
        revision: u64,
        mass: f64,
        policy: crate::material_transition::Policy,
    },
    Settings(WorldSettings),
    AddBody {
        row: Row,
        spec: BodySpec,
    },
    RemoveBody {
        row: Row,
    },
    Resize {
        row: Row,
        size: [f64; 2],
    },
    SetBody {
        row: Row,
        change: BodyChange,
    },
    Move {
        row: Row,
        pose: Pose,
    },
    Restore {
        row: Row,
        pose: Pose,
    },
    Hold {
        row: Row,
        target: Pose,
    },
    Review {
        row: Row,
        record: RecordKey,
        review: CrossingReview,
    },
    Release {
        row: Row,
        vel: Option<[f64; 3]>,
        cancel: bool,
    },
    SetCardPlane {
        area: AreaId,
        frame: Pose,
        spec: Box<AreaSpec>,
    },
    SetArea {
        area: AreaId,
        spec: Box<AreaSpec>,
    },
    RemoveArea {
        area: AreaId,
    },
    SetRules {
        area: AreaId,
        rules: Option<Box<AreaRules>>,
    },
    PlanarDrop(Box<lince_wire::dynamics::PlanarDrop>),
    SetLinks {
        links: Arc<[(Row, Row)]>,
    },
    OrbitPage {
        area: AreaId,
        added: usize,
        duration_ms: u16,
    },
    SettleBatch {
        batch: BatchId,
        bodies: Vec<(Row, BodySpec)>,
        ticks: u32,
    },
    CancelBatch {
        batch: BatchId,
    },
    ApplyBatch {
        batch: BatchId,
    },
    Explain {
        row: Row,
        query: u32,
    },
    Receipt {
        record: RecordKey,
        accepted: bool,
    },
    Resume {
        area: AreaId,
    },
    Wake,
    Settle,
    SetStatic {
        id: StaticId,
        shape: Option<Arc<StaticShape>>,
    },
    ReviseSupport {
        id: StaticId,
        revision: u64,
    },
    SetSupport {
        id: StaticId,
        revision: u64,
        shape: Option<Arc<StaticShape>>,
    },
}

impl WorldCmd {
    pub fn kind(&self) -> &'static str {
        match self {
            WorldCmd::Settings(_) => "settings",
            WorldCmd::AddBody { .. } => "add",
            WorldCmd::RemoveBody { .. } => "remove",
            WorldCmd::Resize { .. } => "resize",
            WorldCmd::SetBody { .. } => "set-body",
            WorldCmd::Move { .. } => "move",
            WorldCmd::Restore { .. } => "restore",
            WorldCmd::Hold { .. } => "hold",
            WorldCmd::Review { .. } => "review",
            WorldCmd::Release { .. } => "release",
            WorldCmd::SetCardPlane { .. } => "card-plane",
            WorldCmd::SetArea { .. } => "set-area",
            WorldCmd::RemoveArea { .. } => "remove-area",
            WorldCmd::SetRules { .. } => "set-rules",
            WorldCmd::PlanarDrop(_) => "planar-drop",
            WorldCmd::SetLinks { .. } => "set-links",
            WorldCmd::OrbitPage { .. } => "orbit-page",
            WorldCmd::SettleBatch { .. } => "settle-batch",
            WorldCmd::CancelBatch { .. } => "cancel-batch",
            WorldCmd::ApplyBatch { .. } => "apply-batch",
            WorldCmd::Explain { .. } => "explain",
            WorldCmd::Receipt { .. } => "receipt",
            WorldCmd::Resume { .. } => "resume",
            WorldCmd::Wake => "wake",
            WorldCmd::Settle => "settle",
            WorldCmd::SetStatic { .. } => "set-static",
            WorldCmd::ReviseSupport { .. } => "revise-support",
            WorldCmd::SetSupport { .. } => "set-support",
            WorldCmd::ReviseMaterial { .. } => "revise-material",
            WorldCmd::AdoptMaterial { .. } => "adopt-material",
        }
    }
}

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

#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug, Default)]
pub struct StepStats {
    pub forces_ns: u64,
    pub solver_ns: u64,
    pub after_ns: u64,
    pub awake: u32,
    pub pairs: u64,
    pub listed: u64,
    pub list_builds: u32,
    pub layout_members: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    Members,
    Links,
    Settings,
    AreaMoved,
    Size,
    Scale,
    Record,
    Moved,
    Held,
    Released,
}

impl Restart {
    pub fn is_local(self) -> bool {
        matches!(
            self,
            Restart::Size
                | Restart::Scale
                | Restart::Record
                | Restart::Moved
                | Restart::Held
                | Restart::Released
        )
    }

    pub fn holds(self) -> bool {
        matches!(self, Restart::Size | Restart::Scale | Restart::Record)
    }

    pub const COUNT: usize = 10;
    pub const ALL: [Restart; Restart::COUNT] = [
        Restart::Members,
        Restart::Links,
        Restart::Settings,
        Restart::AreaMoved,
        Restart::Size,
        Restart::Scale,
        Restart::Record,
        Restart::Moved,
        Restart::Held,
        Restart::Released,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Restart::Members => "members",
            Restart::Links => "links",
            Restart::Settings => "settings",
            Restart::AreaMoved => "area",
            Restart::Size => "size",
            Restart::Scale => "scale",
            Restart::Record => "record",
            Restart::Moved => "moved",
            Restart::Held => "held",
            Restart::Released => "released",
        }
    }
}

#[derive(Clone, Debug)]
struct Held {
    target: [f64; 3],
    target_tick: u64,
    prev_target: [f64; 3],
    prev_tick: u64,
    pickup: Pose,
    pickup_inside: Vec<AreaId>,
    review: Option<review::HeldReview>,
}

#[derive(Clone, Debug)]
struct Body {
    material: crate::material_transition::Status,
    authored_pose: Pose,
    adopted_planar_density: Option<f64>,
    row: Row,
    handle: BodyHandle,
    size: [f64; 2],
    scale: f64,
    kind: BodyKind,
    flags: u32,
    record: Option<RecordKey>,
    group: Option<GroupId>,
    source: Option<AreaId>,
    inside: Vec<AreaId>,
    reach: Vec<AreaId>,
    held: Option<Held>,
    changed: bool,
    resize: bool,
    grown: V2,
    extra_damping: f64,
}

impl Body {
    fn exempt(&self) -> bool {
        self.flags & body_flags::AREA_EXEMPT != 0
    }

    fn half(&self) -> V2 {
        [
            self.size[0] * self.scale * 0.5,
            self.size[1] * self.scale * 0.5,
        ]
    }

    fn who(&self) -> Who<'_> {
        Who {
            row: self.row,
            record: self.record,
            exempt: self.exempt(),
            inside: &self.inside,
        }
    }

    fn receives_area(&self) -> bool {
        self.kind == BodyKind::Dynamic
            && self.held.is_none()
            && self.flags & FROZEN == 0
            && !self.exempt()
    }

    fn receives_layout(&self) -> bool {
        self.kind == BodyKind::Dynamic
            && self.held.is_none()
            && self.flags & (FROZEN | body_flags::LAYOUT_HOLD) == 0
    }

    fn motion(&self) -> Motion {
        match self.kind {
            BodyKind::Dynamic => Motion::Dynamic,
            BodyKind::Pinned => Motion::Fixed,
        }
    }
}

struct Batch {
    id: BatchId,
    world: Box<World>,
    specs: Vec<(Row, BodySpec)>,
    ticks_left: u32,
    prelayout: bool,
    still: u32,
    settled: bool,
    report: BatchReport,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatchReport {
    pub cards: usize,
    pub prelayout_iterations: Vec<Vec<u32>>,
    pub projection: Vec<(u32, f64)>,
    #[cfg(feature = "measure")]
    pub prelayout_ns: u64,
    #[cfg(feature = "measure")]
    pub steps_ns: u64,
    pub steps: u32,
    pub settled: bool,
}

impl Batch {
    fn advance(&mut self, budget: u32, sink: &mut Outbox) -> u32 {
        let start = budget;
        let mut budget = budget;
        while self.prelayout && budget > 0 {
            #[cfg(feature = "measure")]
            let t = Instant::now();
            for _ in 0..2 {
                if self.prelayout && self.world.prelayout_iteration(&mut self.report) {
                    self.prelayout = false;
                }
            }
            #[cfg(feature = "measure")]
            {
                self.report.prelayout_ns += t.elapsed().as_nanos() as u64;
            }
            budget -= 1;
        }
        while !self.prelayout && self.ticks_left > 0 && budget > 0 {
            #[cfg(feature = "measure")]
            let t = Instant::now();
            self.world.step(sink);
            sink.clear();
            #[cfg(feature = "measure")]
            {
                self.report.steps_ns += t.elapsed().as_nanos() as u64;
            }
            self.report.steps += 1;
            self.ticks_left -= 1;
            budget -= 1;
            self.still = if self.world.cards_still(&self.specs) {
                self.still + 1
            } else {
                0
            };
            if self.still >= BATCH_STILL_STEPS {
                self.settled = true;
                self.ticks_left = 0;
            }
        }
        start - budget
    }

    fn finished(&self) -> bool {
        !self.prelayout && self.ticks_left == 0
    }
}

#[derive(Clone, Debug, Default)]
struct Joined {
    rows: Vec<Row>,
    heats: Vec<(AreaId, f64)>,
}

#[derive(Default)]
struct Scratch {
    inside: Vec<AreaId>,
    reach: Vec<AreaId>,
    cand: Vec<u16>,
    entered: Vec<AreaId>,
    left: Vec<AreaId>,
    active: Vec<(Row, BodyHandle)>,
    active_after: Vec<(Row, BodyHandle)>,
    moved: Vec<Row>,
    pos: Vec<V2>,
    half: Vec<V2>,
    acc: Vec<V2>,
    overlapped: Vec<bool>,
    layout: LayoutScratch,
    sort_items: Vec<SortItem>,
}

struct Book<'a> {
    rules: &'a FxHashMap<AreaId, AreaRules>,
    eligible_inside: &'a FxHashSet<(AreaId, RecordKey)>,
}

impl RuleBook for Book<'_> {
    fn rules(&self, area: AreaId) -> Option<&AreaRules> {
        self.rules.get(&area)
    }

    fn eligible(&self, area: AreaId, record: RecordKey, edge: Edge) -> bool {
        let now = self
            .rules
            .get(&area)
            .and_then(|r| r.filter.as_ref())
            .is_none_or(|f| f.contains(record));
        match edge {
            Edge::Enter => now,
            Edge::Exit => now || self.eligible_inside.contains(&(area, record)),
        }
    }
}

fn only_added_from(old: &[Row], new: &[Row], from: &[Row]) -> bool {
    let mut i = 0;
    for &r in new {
        if i < old.len() && old[i] == r {
            i += 1;
        } else if from.binary_search(&r).is_err() {
            return false;
        }
    }
    i == old.len()
}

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
        gravity: if s.spatial {
            s.gravity.map(|g| finite_or(g, 0.0))
        } else {
            [0.0; 3]
        },
        sleep_speed: finite_or(s.sleep_speed, d.sleep_speed).clamp(0.01, 1_000.0),
        solver_iterations: s.solver_iterations.clamp(1, 16),
        rules_paused: s.rules_paused,
        max_drag_speed: finite_or(s.max_drag_speed, d.max_drag_speed).clamp(100.0, 1.0e7),
        cycle_limit: s.cycle_limit.clamp(2, 16),
        pending_limit: s.pending_limit.clamp(1, 64),
    }
}

pub fn limit_layout_acc(a: V2, v: V2, max_acc: f64, max_speed: f64) -> V2 {
    let m = (a[0] * a[0] + a[1] * a[1]).sqrt();
    let a = if m > max_acc {
        [a[0] * max_acc / m, a[1] * max_acc / m]
    } else {
        a
    };
    let w = [v[0] + a[0] * DT, v[1] + a[1] * DT];
    let limit = max_speed.max((v[0] * v[0] + v[1] * v[1]).sqrt());
    let ww = w[0] * w[0] + w[1] * w[1];
    if ww <= limit * limit {
        return a;
    }
    let s = limit / ww.sqrt();
    [(w[0] * s - v[0]) / DT, (w[1] * s - v[1]) / DT]
}

fn engine_settings(s: &WorldSettings, t: &Tuning) -> EngineSettings {
    EngineSettings {
        spatial: s.spatial,
        rotation: s.rotation,
        slab: s.slab,
        damping: s.damping,
        sleep_speed: s.sleep_speed,
        iterations: s.solver_iterations,
        gravity: s.gravity,
        friction: if s.spatial {
            t.spatial_friction
        } else {
            t.flat_friction
        },
        lone_sleep: s.spatial && t.lone_sleep,
        wake_speed: t.lone_wake_speed,
        grid_tolerance: t.grid_tolerance,
        ground: s.spatial && t.spatial_ground,
        mover_reach: t.mover_reach,
        corrective_speed: if s.spatial {
            t.corrective_speed
        } else {
            crate::engine::CORRECTIVE_SPEED
        },
        still_steps: if s.spatial {
            (t.still_time / DT).round().max(1.0) as u64
        } else {
            crate::engine::STILL_STEPS
        },
        sleep_under_load: s.spatial && t.sleep_under_load,
        contact_hz: if s.spatial {
            t.contact_hz
        } else {
            crate::engine::CONTACT_HZ
        },
        ccd: !s.spatial || t.ccd,
        static_hz: if s.spatial {
            t.static_hz
        } else {
            crate::engine::STATIC_HZ
        },
        settle_steps: if s.spatial {
            (t.settle_time / DT).round().max(1.0) as u64
        } else {
            crate::engine::SETTLE_STEPS
        },
    }
}

pub struct World {
    id: WorldId,
    settings: WorldSettings,
    tick: u64,
    eng: Engine,
    slots: Vec<Option<Body>>,
    free: Vec<u32>,
    rows: FxHashMap<Row, u32>,
    areas: Areas,
    card_planes: FxHashMap<AreaId, (Pose, crate::areas::AreaRt)>,
    graphs: Vec<Graph>,
    links: Vec<(Row, Row)>,
    links_changed: bool,
    record_areas: FxHashMap<RecordKey, Vec<(AreaId, u32)>>,
    rules: FxHashMap<AreaId, AreaRules>,
    eligible_inside: FxHashSet<(AreaId, RecordKey)>,
    trig: TriggerState,
    held: Vec<Row>,
    changed: Vec<Row>,
    forced: Vec<BodyHandle>,
    pending_resize: Vec<Row>,
    batches: Vec<Batch>,
    log: Option<Vec<(u64, WorldCmd)>>,
    fresh: bool,
    scr: Scratch,
    #[cfg(feature = "measure")]
    stats: StepStats,
    restarts: [u64; Restart::COUNT],
    joined: Option<Joined>,
    statics: BTreeMap<StaticId, Arc<StaticShape>>,
    supports: BTreeMap<StaticId, SupportState>,
    support_reports: Vec<SupportReport>,
    support_tick: u64,
    anneal: bool,
    anneal_heat: f64,
    pre: Vec<Option<Prelayout>>,
    tuning: Tuning,
    last_batch: Option<BatchReport>,
}

impl std::fmt::Debug for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("World")
            .field("id", &self.id)
            .field("tick", &self.tick)
            .field("bodies", &self.rows.len())
            .finish_non_exhaustive()
    }
}

impl World {
    pub fn new(id: WorldId, settings: WorldSettings) -> World {
        let settings = sanitize_settings(settings);
        World {
            id,
            eng: Engine::new(&engine_settings(&settings, &Tuning::default())),
            settings,
            tick: 0,
            slots: Vec::new(),
            free: Vec::new(),
            rows: FxHashMap::default(),
            areas: Areas::default(),
            card_planes: FxHashMap::default(),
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
            #[cfg(feature = "measure")]
            stats: StepStats::default(),
            restarts: [0; Restart::COUNT],
            joined: None,
            statics: BTreeMap::new(),
            supports: BTreeMap::new(),
            support_reports: Vec::new(),
            support_tick: 0,
            anneal: false,
            anneal_heat: 1.0,
            pre: Vec::new(),
            tuning: Tuning::default(),
            last_batch: None,
        }
    }

    pub fn tuning(&self) -> Tuning {
        self.tuning
    }

    pub fn set_tuning(&mut self, t: Tuning) {
        let before = self.engine_settings();
        self.tuning = t;
        if self.engine_settings() != before {
            self.rebuild_engine();
        }
    }

    pub fn last_batch(&self) -> Option<&BatchReport> {
        self.last_batch.as_ref()
    }

    pub fn id(&self) -> WorldId {
        self.id
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn settings(&self) -> &WorldSettings {
        &self.settings
    }

    pub fn record_log(&mut self, on: bool) {
        self.log = if on {
            Some(self.log.take().unwrap_or_default())
        } else {
            None
        };
    }

    pub fn take_log(&mut self) -> Vec<(u64, WorldCmd)> {
        self.log.as_mut().map(std::mem::take).unwrap_or_default()
    }

    #[cfg(feature = "measure")]
    pub fn stats(&self) -> &StepStats {
        &self.stats
    }

    pub fn restarts(&self) -> [u64; Restart::COUNT] {
        self.restarts
    }

    pub fn heats(&self) -> impl Iterator<Item = (AreaId, f64, usize)> + '_ {
        self.graphs
            .iter()
            .map(|g| (g.area, g.max_heat(), g.warm_members()))
    }

    fn body(&self, row: Row) -> Option<&Body> {
        self.rows
            .get(&row)
            .and_then(|&s| self.slots[s as usize].as_ref())
    }

    fn slot_of(&self, row: Row) -> Option<usize> {
        self.rows.get(&row).map(|&s| s as usize)
    }

    pub fn contains(&self, row: Row) -> bool {
        self.rows.contains_key(&row)
    }

    pub fn material_state(&self, row: Row) -> Option<(crate::material_transition::Status, f64)> {
        let b = self.body(row)?;
        Some((b.material, self.eng.planar_mass(b.handle)?))
    }
    fn adopt_material(
        &mut self,
        row: Row,
        revision: u64,
        mass: f64,
        policy: crate::material_transition::Policy,
    ) {
        use crate::material_transition::{Decision, Policy};
        let Some(i) = self.slot_of(row) else { return };
        let Some(b) = self.slots[i].as_mut() else {
            return;
        };
        if revision != b.material.requested || revision <= b.material.active {
            b.material.decision = Decision::Stale;
            return;
        }
        if policy == Policy::Pin || policy == Policy::Defer {
            b.material.decision = if policy == Policy::Pin {
                Decision::Pinned
            } else {
                Decision::Deferred
            };
            return;
        }
        let Some(old) = self.eng.planar_mass(b.handle) else {
            b.material.decision = Decision::Unsupported;
            return;
        };
        if !mass.is_finite()
            || !(1e-9..=1e12).contains(&mass)
            || b.kind != BodyKind::Dynamic
            || b.held.is_some()
            || b.flags & FROZEN != 0
        {
            b.material.decision = Decision::Unsupported;
            return;
        }
        let v = self
            .eng
            .vel(b.handle)
            .lin
            .map(|x| f64::from(x) * old / mass);
        if v.iter()
            .any(|v| !v.is_finite() || v.abs() > f32::MAX as f64)
        {
            b.material.decision = Decision::Unsupported;
            return;
        }
        self.eng.replace_planar_mass(b.handle, mass);
        b.adopted_planar_density = Some(mass / (4. * b.grown[0] * b.grown[1]).max(1e-9));
        match policy {
            Policy::PreserveMomentum => {
                self.eng.set_linvel(b.handle, v, true);
                b.material.decision = Decision::Transferred;
            }
            Policy::Restart => {
                self.eng.set_pose(b.handle, &b.authored_pose, true);
                self.eng.set_linvel(b.handle, [0.; 3], true);
                b.material.decision = Decision::Restarted;
            }
            _ => unreachable!(),
        }
        b.material.active = revision;
        b.material.epoch += 1;
        b.changed = true;
    }
    pub fn body_count(&self) -> usize {
        self.rows.len()
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut v: Vec<Row> = self.rows.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn pose(&self, row: Row) -> Option<Pose> {
        self.body(row).map(|b| self.eng.pose(b.handle, b.scale))
    }

    pub fn vel(&self, row: Row) -> Option<Vel> {
        self.body(row).map(|b| self.vel_of(b.handle))
    }

    fn vel_of(&self, h: BodyHandle) -> Vel {
        self.eng.vel(h)
    }

    pub fn is_sleeping(&self, row: Row) -> Option<bool> {
        self.body(row).map(|b| self.eng.is_sleeping(b.handle))
    }

    pub fn awake_rows(&self) -> Vec<Row> {
        let mut a = Vec::new();
        self.eng.active(&mut a);
        let mut v: Vec<Row> = a.into_iter().map(|e| e.0).collect();
        v.sort_unstable();
        v
    }

    pub fn active_bodies(&self) -> usize {
        self.eng.num_active()
    }

    pub fn active_islands(&self) -> Option<usize> {
        self.eng.active_islands()
    }

    pub fn inside(&self, row: Row) -> Option<&[AreaId]> {
        self.body(row).map(|b| b.inside.as_slice())
    }

    pub fn in_reach(&self, row: Row) -> Option<&[AreaId]> {
        self.body(row).map(|b| b.reach.as_slice())
    }

    pub fn scale(&self, row: Row) -> Option<f64> {
        self.body(row).map(|b| b.scale)
    }

    pub fn collider_half(&self, row: Row) -> Option<V2> {
        self.body(row).map(|b| self.eng.half(b.handle))
    }

    pub fn extra_damping(&self, row: Row) -> Option<f64> {
        self.body(row).map(|b| b.extra_damping)
    }

    pub fn heat(&self, area: AreaId) -> Option<f64> {
        self.graph_index(area).map(|g| self.graphs[g].max_heat())
    }

    pub fn graph_members(&self, area: AreaId) -> Option<&[Row]> {
        self.graph_index(area)
            .map(|g| self.graphs[g].members.as_slice())
    }

    pub fn contact_count(&self) -> usize {
        self.eng.contact_count()
    }

    #[cfg(feature = "measure")]
    pub fn phases(&self) -> Option<crate::engine::Phases> {
        self.eng.phases()
    }

    pub fn census(&self) -> Option<crate::engine::Census> {
        self.eng.census()
    }

    pub fn lifted(&self) -> u64 {
        self.eng.lifted()
    }

    pub fn broad_phase(&self) -> Option<(usize, u64)> {
        self.eng.broad_phase()
    }

    #[cfg(feature = "measure")]
    pub fn seen(&self) -> Option<crate::plane::Seen> {
        self.eng.seen()
    }

    #[cfg(feature = "measure")]
    pub fn lone_seen(&self) -> Option<crate::engine::LoneSeen> {
        self.eng.lone_seen()
    }

    pub fn sort_place(&self, area: AreaId, row: Row) -> Option<V2> {
        self.areas.get(area).and_then(|a| a.place_of(row))
    }

    pub fn record_inside(&self, record: RecordKey) -> Vec<AreaId> {
        self.record_areas
            .get(&record)
            .map(|v| v.iter().map(|e| e.0).collect())
            .unwrap_or_default()
    }

    pub fn area_paused(&self, area: AreaId) -> bool {
        self.areas.get(area).is_some_and(|a| a.paused)
    }

    pub fn triggers(&self) -> &TriggerState {
        &self.trig
    }

    pub fn all_poses(&self, out: &mut Vec<(Row, Pose, Vel)>) {
        out.clear();
        for row in self.rows() {
            let b = self.body(row).expect("row map");
            out.push((row, self.eng.pose(b.handle, b.scale), self.vel_of(b.handle)));
        }
    }

    pub fn at_rest(&self) -> bool {
        !self.settings.physics
            || (!self.fresh
                && self.held.is_empty()
                && self.pending_resize.is_empty()
                && self
                    .graphs
                    .iter()
                    .all(|g| !g.is_warm() || !self.graph_running(g))
                && self.eng.num_active() == 0)
    }

    pub fn has_batches(&self) -> bool {
        !self.batches.is_empty()
    }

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
        TriggerSettings {
            cycle_limit: self.settings.cycle_limit as u32,
            pending_limit: self.settings.pending_limit as u32,
            paused: self.settings.rules_paused,
            ..TriggerSettings::default()
        }
    }

    pub fn apply(&mut self, cmd: WorldCmd, out: &mut Outbox) {
        if let Some(log) = &mut self.log {
            log.push((self.tick, cmd.clone()));
        }
        self.fresh = true;
        match cmd {
            WorldCmd::Settings(s) => self.set_settings(s, out),
            WorldCmd::PlanarDrop(drop) => self.planar_drop(*drop, out),
            WorldCmd::AddBody { row, spec } => self.add_body(row, spec, 0, out),
            WorldCmd::RemoveBody { row } => {
                if !self.batch_command(row, None, out) {
                    self.remove_body(row, out);
                }
            }
            WorldCmd::Resize { row, size } => {
                if !self.batch_command(row, Some(size), out) {
                    self.resize(row, size);
                }
            }
            WorldCmd::SetBody { row, change } => match change {
                BodyChange::Record(r) => self.set_record(row, r, out),
                BodyChange::Group(g) => self.set_group(row, g),
                BodyChange::Kind(k) => self.set_kind(row, k),
                BodyChange::Flags(f) => self.set_flags(row, f, out),
            },
            WorldCmd::Move { row, pose } => self.move_body(row, pose, true, out),
            WorldCmd::Restore { row, pose } => self.move_body(row, pose, false, out),
            WorldCmd::Hold { row, target } => self.hold(row, target, out),
            WorldCmd::Review {
                row,
                record,
                review,
            } => self.review(row, record, review, out),
            WorldCmd::Release { row, vel, cancel } => self.release(row, vel, cancel, out),
            WorldCmd::SetCardPlane { area, frame, spec } => {
                self.card_planes
                    .insert(area, (frame, crate::areas::AreaRt::new(area, *spec)));
            }
            WorldCmd::SetArea { area, spec } => self.set_area(area, *spec, out),
            WorldCmd::RemoveArea { area } => self.remove_area(area, out),
            WorldCmd::SetRules { area, rules } => self.set_rules(area, rules),
            WorldCmd::SetLinks { links } => self.set_links(&links),
            WorldCmd::OrbitPage {
                area,
                added,
                duration_ms,
            } => self.begin_orbit_page(area, added, duration_ms),
            WorldCmd::SettleBatch {
                batch,
                bodies,
                ticks,
            } => self.settle_batch(batch, bodies, ticks),
            WorldCmd::CancelBatch { batch } => self.cancel_batch(batch, out),
            WorldCmd::ApplyBatch { batch } => self.apply_batch(batch, out),
            WorldCmd::Explain { row, query } => self.explain(row, query, out),
            WorldCmd::Receipt { record, accepted } => self.receipt(record, accepted, out),
            WorldCmd::Resume { area } => self.resume(area, out),
            WorldCmd::Wake => self.wake_all(),
            WorldCmd::Settle => self.settle_now(),
            WorldCmd::SetStatic { id, shape } => {
                self.set_static(id, shape);
            }
            WorldCmd::ReviseMaterial { row, revision } => {
                if let Some(i) = self.slot_of(row)
                    && let Some(b) = self.slots[i].as_mut()
                    && revision > b.material.requested
                {
                    b.material.requested = revision;
                    b.material.decision = crate::material_transition::Decision::Pending;
                }
            }
            WorldCmd::AdoptMaterial {
                row,
                revision,
                mass,
                policy,
            } => self.adopt_material(row, revision, mass, policy),
            WorldCmd::ReviseSupport { id, revision } => {
                let s = self.supports.entry(id).or_default();
                s.source = s.source.max(revision);
            }
            WorldCmd::SetSupport {
                id,
                revision,
                shape,
            } => self.set_support(id, revision, shape),
        }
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

    fn engine_settings(&self) -> EngineSettings {
        engine_settings(&self.settings, &self.tuning)
    }

    fn set_settings(&mut self, s: WorldSettings, out: &mut Outbox) {
        let s = sanitize_settings(s);
        if self.settings != s {
            self.invalidate_reviews();
        }
        let old = std::mem::replace(&mut self.settings, s);
        let (old_es, es) = (engine_settings(&old, &self.tuning), self.engine_settings());
        if old.spatial != self.settings.spatial || old.rotation != self.settings.rotation {
            self.rebuild_engine();
        } else {
            let handles: Vec<BodyHandle> = self.slots.iter().flatten().map(|b| b.handle).collect();
            self.eng.apply_settings(&old_es, &es, &handles);
            let extra: Vec<(BodyHandle, f64)> = self
                .slots
                .iter()
                .flatten()
                .filter(|b| b.extra_damping != 0.0)
                .map(|b| (b.handle, b.extra_damping))
                .collect();
            for (h, x) in extra {
                self.eng.set_extra_damping(&es, h, x);
            }
            if old.slab != self.settings.slab {
                for row in self.rows() {
                    self.schedule_resize(row);
                }
            }
        }
        if old.rules_paused != self.settings.rules_paused || old.spatial != self.settings.spatial {
            self.reevaluate_all(out);
            self.wake_all();
            self.refresh_if_stale();
            for g in 0..self.graphs.len() {
                self.restart_graph(g, Restart::Settings);
            }
        }
    }

    fn rebuild_engine(&mut self) {
        let es = self.engine_settings();
        let mut eng = Engine::new(&es);
        for slot in 0..self.slots.len() {
            let Some(b) = &self.slots[slot] else { continue };
            let pose = self.sanitize_pose(self.eng.pose(b.handle, 1.0));
            let vel = self.eng.vel(b.handle);
            let sleeping = self.eng.is_sleeping(b.handle);
            let motion = if b.held.is_some() {
                Motion::Kinematic
            } else {
                b.motion()
            };
            let h = eng.insert(
                &es,
                b.row,
                motion,
                &pose,
                b.grown,
                b.group,
                b.flags & FROZEN != 0,
            );
            if let Some(density) = b.adopted_planar_density {
                eng.replace_planar_mass(h, density * (4. * b.grown[0] * b.grown[1]).max(1e-9));
            }
            if motion == Motion::Dynamic {
                eng.set_linvel(h, vel.lin.map(|v| v as f64), false);
                if sleeping {
                    eng.sleep(h);
                }
            }
            if b.extra_damping != 0.0 {
                eng.set_extra_damping(&es, h, b.extra_damping);
            }
            self.slots[slot].as_mut().expect("slot").handle = h;
        }
        for (id, shape) in &self.statics {
            eng.set_static(*id, Some(shape));
        }
        self.eng = eng;
        self.forced.clear();
        self.fresh = true;
    }

    fn set_static(
        &mut self,
        id: StaticId,
        shape: Option<Arc<StaticShape>>,
    ) -> (Vec<Row>, Vec<Row>, f64) {
        let shape = shape.filter(|s| s.is_valid());
        let old = self.statics.get(&id).cloned();
        let mut regions: Vec<([f64; 3], [f64; 3])> = Vec::with_capacity(2);
        if let Some(o) = &old {
            regions.push(o.bounds());
        }
        if let Some(new) = &shape {
            regions.push(new.bounds());
        }
        match &shape {
            Some(s) => {
                self.eng.set_static(id, Some(&**s));
                self.statics.insert(id, s.clone());
            }
            None => {
                self.eng.set_static(id, None);
                self.statics.remove(&id);
            }
        }
        let es = self.engine_settings();
        let margin = 1.0;
        let supported = !self.eng.is_planar();
        let mut wake = Vec::new();
        let (mut woke, mut kept) = (Vec::new(), Vec::new());
        let mut moved_most = 0.0f64;
        for b in self.slots.iter().flatten() {
            let p = self.eng.translation(b.handle);
            let h = b.half();
            let r = h[0].max(h[1]).max(es.depth_half(h));
            if !regions.iter().any(|(lo, hi)| {
                (0..3).all(|k| p[k] + r + margin >= lo[k] && p[k] - r - margin <= hi[k])
            }) {
                continue;
            }
            if supported && self.eng.is_sleeping(b.handle) {
                let (points, bottom, below) = self.footprint(b, &es);
                let moved = support_moved(old.as_deref(), shape.as_deref(), &points, bottom, below);
                moved_most = moved_most.max(moved);
                if moved < SUPPORT_TOLERANCE {
                    kept.push(b.row);
                    continue;
                }
                woke.push(b.row);
            }
            wake.push(b.handle);
        }
        for h in wake {
            self.eng.wake(h);
        }
        if let Some(s) = &shape {
            self.lift_onto_grid(s);
        }
        woke.sort_unstable();
        kept.sort_unstable();
        (woke, kept, moved_most)
    }

    fn footprint(&self, b: &Body, es: &EngineSettings) -> ([[f64; 2]; 9], f64, f64) {
        let pose = self.eng.pose(b.handle, b.scale);
        let m = lince_wire::dynamics::rotation_matrix(pose.rot);
        let h = b.half();
        let d = es.depth_half(h);
        let mut points = [[0.0f64; 2]; 9];
        let mut bottom = f64::INFINITY;
        for (n, point) in points.iter_mut().enumerate() {
            let sx = (n % 3) as f64 - 1.0;
            let sy = (n / 3) as f64 - 1.0;
            let local = [sx * h[0], sy * h[1], -d];
            let w: [f64; 3] = std::array::from_fn(|i| {
                pose.pos[i] + m[i][0] * local[0] + m[i][1] * local[1] + m[i][2] * local[2]
            });
            *point = [w[0], w[1]];
            bottom = bottom.min(w[2]);
        }
        (points, bottom, pose.pos[2])
    }

    fn set_support(&mut self, id: StaticId, revision: u64, shape: Option<Arc<StaticShape>>) {
        if self.support_tick != self.tick || self.support_reports.is_empty() {
            self.support_reports.clear();
            self.support_tick = self.tick;
        }
        let state = self.supports.entry(id).or_default();
        let mut report = SupportReport {
            id,
            revision,
            accepted: false,
            tick: self.tick,
            ..SupportReport::default()
        };
        if state.obsolete(revision) {
            state.refused = state.refused.saturating_add(1);
            self.support_reports.push(report);
            return;
        }
        state.source = revision;
        state.active = Some(revision);
        let (woke, kept, moved) = self.set_static(id, shape);
        report.accepted = true;
        report.woke = woke;
        report.kept = kept;
        report.moved = moved;
        self.support_reports.push(report);
    }

    pub fn support(&self, id: StaticId) -> Option<SupportState> {
        self.supports.get(&id).copied()
    }

    pub fn support_reports(&self) -> &[SupportReport] {
        &self.support_reports
    }

    fn lift_onto_grid(&mut self, grid: &StaticShape) {
        let StaticShape::Heights {
            origin,
            step,
            columns,
            rows,
            heights,
        } = grid
        else {
            return;
        };
        if !self.settings.spatial {
            return;
        }
        let es = self.engine_settings();
        let (nc, nr) = (*columns as usize, *rows as usize);
        let surface = |x: f64, y: f64| -> Option<f64> {
            let (gx, gy) = ((x - origin[0]) / step, (y - origin[1]) / step);
            if !(0.0..=(nc - 1) as f64).contains(&gx) || !(0.0..=(nr - 1) as f64).contains(&gy) {
                return None;
            }
            let (i, j) = (
                (gx.floor() as usize).min(nc - 2),
                (gy.floor() as usize).min(nr - 2),
            );
            let (fx, fy) = (gx - i as f64, gy - j as f64);
            let h = |i: usize, j: usize| f64::from(heights[j * nc + i]);
            Some(
                origin[2]
                    + (h(i, j) * (1.0 - fx) + h(i + 1, j) * fx) * (1.0 - fy)
                    + (h(i, j + 1) * (1.0 - fx) + h(i + 1, j + 1) * fx) * fy,
            )
        };
        let mut lift = Vec::new();
        for b in self
            .slots
            .iter()
            .flatten()
            .filter(|b| b.held.is_none() && b.motion() == Motion::Dynamic)
        {
            let p = self.eng.translation(b.handle);
            let rest = es.depth_half(b.half());
            if let Some(h) = surface(p[0], p[1])
                && p[2] < h + rest - 1.0
            {
                lift.push((b.handle, h + rest));
            }
        }
        for (handle, z) in lift {
            let mut pose = self.eng.pose(handle, 1.0);
            pose.pos[2] = z;
            self.eng.set_pose(handle, &pose, true);
            self.eng.set_linvel(handle, [0.0; 3], true);
        }
    }

    pub fn static_counts(&self) -> (usize, usize) {
        (self.statics.len(), self.eng.static_count())
    }

    fn add_body(&mut self, row: Row, spec: BodySpec, internal_flags: u32, out: &mut Outbox) {
        if self.rows.contains_key(&row) {
            self.remove_body(row, out);
        }
        let mut spec = spec;
        spec.pose = self.sanitize_pose(spec.pose);
        spec.size = spec.size.map(|v| finite_or(v, 1.0).clamp(1.0, 100_000.0));
        let flags = (spec.flags & body_flags::PUBLIC) | internal_flags;
        let es = self.engine_settings();
        let motion = match spec.kind {
            BodyKind::Dynamic => Motion::Dynamic,
            BodyKind::Pinned => Motion::Fixed,
        };
        let handle = self.eng.insert(
            &es,
            row,
            motion,
            &spec.pose,
            [spec.size[0] * 0.5, spec.size[1] * 0.5],
            spec.group,
            flags & FROZEN != 0,
        );
        let body = Body {
            material: Default::default(),
            authored_pose: spec.pose,
            adopted_planar_density: None,
            row,
            handle,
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
            grown: [spec.size[0] * 0.5, spec.size[1] * 0.5],
            extra_damping: 0.0,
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
        self.update_membership(slot as usize, false, out);
        self.mark_changed(row);
    }

    fn remove_body(&mut self, row: Row, out: &mut Outbox) {
        let Some(slot) = self.rows.remove(&row) else {
            return;
        };
        let mut b = self.slots[slot as usize].take().expect("row map");
        if let Some(review) = b.held.as_mut().and_then(|h| h.review.take()) {
            review.finish(row, false, out);
        }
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
        self.eng.remove(b.handle);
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
        let size = size.map(|v| finite_or(v, 1.0).clamp(1.0, 100_000.0));
        if size == b.size {
            return;
        }
        b.size = size;
        let reach = b.reach.clone();
        self.schedule_resize(row);
        self.mark_dirty_around(&reach);
        self.restart_graphs_of(row, Restart::Size);
    }

    fn set_record(&mut self, row: Row, record: Option<RecordKey>, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        if b.record == record {
            return;
        }
        if let Some(check) = b.held.as_ref().and_then(|h| h.review.as_ref()) {
            check.token.revoke();
        }
        let old = std::mem::replace(&mut b.record, record);
        let eff: Vec<AreaId> = b
            .held
            .as_ref()
            .map_or(&b.inside, |h| &h.pickup_inside)
            .clone();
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
        self.restart_graphs_of(row, Restart::Record);
        self.eng.wake(h);
    }

    fn set_group(&mut self, row: Row, group: Option<GroupId>) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        if b.group == group {
            return;
        }
        b.group = group;
        let h = b.handle;
        self.eng.set_group(h, row, group);
    }

    fn set_kind(&mut self, row: Row, kind: BodyKind) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_mut().expect("row map");
        if b.kind == kind {
            return;
        }
        b.kind = kind;
        let (h, held, m, reach) = (b.handle, b.held.is_some(), b.motion(), b.reach.clone());
        if !held {
            self.eng.set_motion(h, m);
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
        self.eng.wake(h);
    }

    fn move_body(&mut self, row: Row, pose: Pose, emit: bool, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        if self.slots[s].as_ref().expect("row map").held.is_some() {
            self.hold(row, pose, out);
            return;
        }
        let pose = self.sanitize_pose(pose);
        let h = self.slots[s].as_ref().expect("row map").handle;
        self.restart_graphs_of(row, Restart::Moved);
        self.eng.set_pose(h, &pose, true);
        self.eng.set_linvel(h, [0.0; 3], true);
        self.eng.stop_turning(h);
        self.mark_changed(row);
        self.update_membership(s, emit, out);
        self.restart_graphs_of(row, Restart::Moved);
    }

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
                    if let Some(check) = &held.review {
                        check.token.revoke();
                    }
                    held.prev_target = held.target;
                    held.prev_tick = held.target_tick;
                    held.target = t;
                    held.target_tick = tick;
                }
            }
            None => {
                b.held = Some(Held {
                    target: t,
                    target_tick: tick,
                    prev_target: pose.pos,
                    prev_tick: tick,
                    pickup: pose,
                    pickup_inside: b.inside.clone(),
                    review: None,
                });
                self.eng.set_motion(h, Motion::Kinematic);
                sorted_insert(&mut self.held, row);
                self.mark_changed(row);
            }
        }
        if !self.settings.physics {
            let mut p = self.pose(row).expect("row map");
            p.pos = t;
            self.eng.set_pose(h, &p, false);
            self.update_membership(s, true, out);
        }
        self.restart_graphs_of(row, Restart::Held);
    }

    fn release(&mut self, row: Row, vel: Option<[f64; 3]>, cancel: bool, out: &mut Outbox) {
        let Some(s) = self.slot_of(row) else { return };
        let b = self.slots[s].as_ref().expect("row map");
        let Some(held) = b.held.clone() else { return };
        let (h, m, dynamic) = (b.handle, b.motion(), b.kind == BodyKind::Dynamic);
        let orbit = self
            .graphs
            .iter()
            .any(|g| g.settings.orbit.is_some() && g.members.binary_search(&row).is_ok());
        let vel = if orbit { Some([0.; 3]) } else { vel };
        let v = vel
            .map(|v| v.map(|x| finite_or(x, 0.0)))
            .unwrap_or_else(|| {
                if self.tick.saturating_sub(held.target_tick) > THROW_STALE_TICKS
                    || held.target_tick == held.prev_tick
                {
                    [0.0; 3]
                } else {
                    let dt = (held.target_tick - held.prev_tick) as f64 * DT;
                    [0, 1, 2].map(|k| (held.target[k] - held.prev_target[k]) / dt)
                }
            });
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let v = if speed > self.settings.max_drag_speed {
            v.map(|x| x * self.settings.max_drag_speed / speed)
        } else {
            v
        };
        let spatial = self.settings.spatial;
        self.eng.set_motion(h, m);
        if !cancel && (held.review.is_some() || vel == Some([0.0; 3])) {
            let mut pose = self.pose(row).expect("held body");
            pose.pos = held.target;
            self.eng.set_pose(h, &pose, true);
        }
        if cancel {
            self.eng.set_pose(h, &held.pickup, true);
            self.eng.set_linvel(h, [0.0; 3], true);
        } else if dynamic {
            self.eng
                .set_linvel(h, [v[0], v[1], if spatial { v[2] } else { 0.0 }], true);
        }
        if dynamic {
            self.eng.stop_turning(h);
        }
        self.update_membership(s, false, out);
        let b = self.slots[s].as_mut().expect("row map");
        b.held = None;
        let (record, inside) = (b.record, b.inside.clone());
        sorted_remove(&mut self.held, row);
        let (mut entered, mut left) = (Vec::new(), Vec::new());
        diff_sorted(&held.pickup_inside, &inside, &mut entered, &mut left);
        if !cancel && (!entered.is_empty() || !left.is_empty()) {
            out.stage.push(DynEvent::Area(AreaChange {
                tick: self.tick,
                row,
                left: left.clone().into(),
                entered: entered.clone().into(),
                held: false,
            }));
        }
        let (rec_left, rec_entered) = record
            .map(|rec| self.apply_record_diff(rec, &held.pickup_inside, &inside))
            .unwrap_or_default();
        if let Some(review) = held.review {
            let emitted = !cancel
                && record == Some(review.record)
                && self.reviewed_release(
                    RecordMove {
                        tick: self.tick,
                        record: review.record,
                        row,
                        left: rec_left,
                        entered: rec_entered,
                        inside: self.record_inside(review.record),
                        released: true,
                    },
                    &review,
                    out,
                );
            review.finish(row, emitted, out);
        } else if let Some(rec) = record
            && !cancel
        {
            if !rec_left.is_empty() || !rec_entered.is_empty() {
                self.record_moved(rec, row, rec_left, rec_entered, true, out);
            }
            out.content
                .push(DynContentEvent::Released { row, record: rec });
        }
        self.mark_changed(row);
        self.restart_graphs_of(row, Restart::Released);
    }

    fn set_area(&mut self, id: AreaId, spec: AreaSpec, out: &mut Outbox) {
        if self.areas.get(id).is_none_or(|a| a.spec != spec) {
            self.invalidate_reviews();
        }
        if let Some(layout) = spec.graph.filter(|s| s.orbit.is_some())
            && let Some(g) = self.graph_index(id)
            && self.graphs[g].settings.orbit.is_some()
            && let Some(a) = self.areas.get_mut(id)
            && a.spec
                == (AreaSpec {
                    graph: a.spec.graph,
                    ..spec.clone()
                })
        {
            a.spec.graph = Some(layout);
            let settings = crate::graph::sanitize(layout);
            if self.graphs[g].settings != settings {
                if self.graphs[g].settings.orbit.map(|cfg| cfg.values())
                    == settings.orbit.map(|cfg| cfg.values())
                {
                    self.graphs[g].settings = settings;
                    return;
                }
                self.refresh_if_stale();
                self.graphs[g].settings = settings;
                self.restart_graph(g, Restart::Settings);
                for batch in &mut self.batches {
                    batch.world.drop_prelayout();
                    batch.world.set_area(id, spec.clone(), out);
                }
            }
            return;
        }
        let old_reach: Vec<Row> = self
            .areas
            .get(id)
            .map(|a| a.reach_members.clone())
            .unwrap_or_default();
        let graph = spec.graph;
        let old = self.areas.upsert(id, spec);
        let moved = old.as_ref().is_none_or(|o| {
            let n = &self.areas.get(id).expect("just set").spec;
            o.centre != n.centre || o.angle != n.angle || o.plane != n.plane
        });
        match (graph, self.graph_index(id)) {
            (Some(s), Some(g)) => {
                let s = crate::graph::sanitize(s);
                if self.graphs[g].settings != s || moved {
                    self.refresh_if_stale();
                }
                if self.graphs[g].settings != s {
                    if self.graphs[g].settings.orbit.is_some() != s.orbit.is_some() {
                        self.clear_orbit_damping(g, false);
                        self.graphs[g].settings = s;
                        self.graphs[g].rebuild_links(&self.links);
                    } else {
                        self.graphs[g].settings = s;
                    }
                    self.restart_graph(g, Restart::Settings);
                } else if moved {
                    self.restart_graph(g, Restart::AreaMoved);
                }
                self.graphs[g].dirty = true;
            }
            (Some(s), None) => {
                let i = self.graphs.partition_point(|g| g.area < id);
                self.graphs.insert(i, Graph::new(id, s));
            }
            (None, Some(g)) => {
                self.clear_orbit_damping(g, false);
                self.graphs.remove(g);
            }
            (None, None) => {}
        }
        self.reevaluate_all(out);
        let new_reach: Vec<Row> = self
            .areas
            .get(id)
            .map(|a| a.reach_members.clone())
            .unwrap_or_default();
        self.wake_rows(old_reach.into_iter().chain(new_reach));
    }

    fn remove_area(&mut self, id: AreaId, out: &mut Outbox) {
        self.invalidate_reviews();
        if self.card_planes.remove(&id).is_some() {
            self.rules.remove(&id);
            self.eligible_inside.retain(|e| e.0 != id);
            return;
        }
        let Some(old) = self.areas.remove(id) else {
            return;
        };
        if let Some(g) = self.graph_index(id) {
            self.clear_orbit_damping(g, false);
            self.graphs.remove(g);
        }
        self.rules.remove(&id);
        self.eligible_inside.retain(|e| e.0 != id);
        self.reevaluate_all(out);
        self.wake_rows(old.reach_members.into_iter());
    }

    fn set_rules(&mut self, area: AreaId, rules: Option<Box<AreaRules>>) {
        if self.rules.get(&area) != rules.as_deref() {
            self.invalidate_reviews();
        }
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
        let v: Vec<_> = links.iter().copied().filter(|l| l.0 != l.1).collect();
        if v != self.links {
            for b in &mut self.batches {
                b.world.drop_prelayout();
                b.world.set_links(&v);
            }
            self.links = v;
            self.links_changed = true;
        }
    }

    fn explain(&mut self, row: Row, query: u32, out: &mut Outbox) {
        let lines = match self.body(row) {
            Some(b) => {
                let p = self.eng.translation(b.handle);
                self.areas.explain(
                    &b.who(),
                    p,
                    self.settings.spatial,
                    self.settings.rules_paused,
                )
            }
            None => Vec::new(),
        };
        out.content.push(DynContentEvent::Influence {
            row,
            query,
            lines: lines.into(),
        });
    }

    fn settle_batch(&mut self, batch: BatchId, bodies: Vec<(Row, BodySpec)>, ticks: u32) {
        if self.batches.iter().any(|b| b.id == batch) {
            return;
        }
        let mut w = World::new(
            self.id,
            WorldSettings {
                physics: true,
                ..self.settings.clone()
            },
        );
        w.set_tuning(self.tuning);
        let mut sink = Outbox::default();
        for a in &self.areas.list {
            w.areas.upsert(a.id, a.spec.clone());
            if let Some(s) = a.spec.graph {
                let i = w.graphs.partition_point(|g| g.area < a.id);
                w.graphs.insert(i, Graph::new(a.id, s));
            }
        }
        for row in self.rows() {
            let b = self.body(row).expect("row map");
            let pose = self.eng.pose(b.handle, 1.0);
            let spec = BodySpec {
                pose,
                size: b.size,
                kind: b.kind,
                group: b.group,
                record: b.record,
                source: b.source,
                flags: b.flags & body_flags::PUBLIC,
            };
            w.add_body(row, spec, FROZEN, &mut sink);
        }
        w.links = self.links.clone();
        w.links_changed = true;
        for (row, spec) in &bodies {
            w.add_body(*row, spec.clone(), 0, &mut sink);
        }
        w.anneal = true;
        let prelayout = !w.graphs.is_empty() && self.tuning.prelayout_iterations > 0;
        w.anneal_heat = if prelayout { 0.0 } else { 1.0 };
        let ticks = ticks.clamp(1, MAX_BATCH_TICKS);
        if !prelayout {
            let fitted = (w.anneal_heat / HEAT_FLOOR).ln() / (f64::from(ticks) * DT) * 1.001;
            for g in &mut w.graphs {
                g.settings.cooling = g.settings.cooling.max(fitted);
            }
        }
        let report = BatchReport {
            cards: bodies.len(),
            ..BatchReport::default()
        };
        self.batches.push(Batch {
            id: batch,
            world: Box::new(w),
            specs: bodies,
            ticks_left: ticks,
            prelayout,
            still: 0,
            settled: false,
            report,
        });
    }

    fn batch_of(&self, row: Row) -> Option<usize> {
        self.batches
            .iter()
            .position(|b| b.specs.iter().any(|(r, _)| *r == row))
    }

    fn batch_command(&mut self, row: Row, size: Option<[f64; 2]>, out: &mut Outbox) -> bool {
        let Some(i) = self.batch_of(row) else {
            return false;
        };
        let b = &mut self.batches[i];
        match size {
            Some(size) => {
                if let Some(spec) = b.specs.iter_mut().find(|(r, _)| *r == row) {
                    spec.1.size = size;
                }
                b.world.resize(row, size);
                let half = size.map(|v| finite_or(v, 1.0).clamp(1.0, 100_000.0) * 0.5);
                for p in b.world.pre.iter_mut().flatten() {
                    p.resize(row, half);
                }
            }
            None => {
                b.world.drop_prelayout();
                b.specs.retain(|(r, _)| *r != row);
                b.world.remove_body(row, out);
            }
        }
        true
    }

    pub fn run_batches(&mut self, max_ticks: u32) -> Vec<BatchId> {
        let mut done = Vec::new();
        let mut sink = Outbox::default();
        let mut budget = max_ticks;
        for b in &mut self.batches {
            if b.finished() {
                continue;
            }
            budget -= b.advance(budget, &mut sink);
            if b.finished() {
                done.push(b.id);
            }
            if budget == 0 {
                break;
            }
        }
        done
    }

    fn apply_batch(&mut self, batch: BatchId, out: &mut Outbox) {
        let Some(i) = self.batches.iter().position(|b| b.id == batch) else {
            return;
        };
        let mut b = self.batches.remove(i);
        let mut sink = Outbox::default();
        while !b.finished() {
            b.advance(u32::MAX, &mut sink);
        }
        let mut rows = Vec::with_capacity(b.specs.len());
        for (row, mut spec) in b.specs {
            if let Some(p) = b.world.pose(row) {
                spec.pose = Pose {
                    pos: p.pos,
                    rot: p.rot,
                    scale: 1.0,
                };
            }
            self.add_body(row, spec, 0, out);
            if b.settled
                && let Some(body) = self.body(row)
                && body.kind == BodyKind::Dynamic
            {
                let h = body.handle;
                self.eng.sleep(h);
            }
            rows.push(row);
        }
        b.report.settled = b.settled;
        self.last_batch = Some(b.report);
        let joined = self.joined.get_or_insert_with(Joined::default);
        joined.rows.extend_from_slice(&rows);
        joined.rows.sort_unstable();
        for (area, heat, _) in b.world.heats() {
            match joined.heats.iter_mut().find(|e| e.0 == area) {
                Some(e) => e.1 = e.1.max(heat),
                None => joined.heats.push((area, heat)),
            }
        }
        out.stage.push(DynEvent::Placed {
            batch,
            rows: rows.into(),
        });
        out.content.push(DynContentEvent::BatchPlaced {
            world: self.id,
            batch,
        });
    }

    fn cancel_batch(&mut self, batch: BatchId, out: &mut Outbox) {
        if let Some(i) = self.batches.iter().position(|b| b.id == batch) {
            self.batches.remove(i);
            out.content.push(DynContentEvent::BatchCancelled {
                world: self.id,
                batch,
            });
        }
    }

    fn receipt(&mut self, record: RecordKey, accepted: bool, out: &mut Outbox) {
        let refused = self.trig.completed(record, accepted);
        if !refused.is_empty() {
            out.content.push(DynContentEvent::Suspended {
                world: self.id,
                areas: refused.into(),
                conflict: lince_wire::Conflict::Refused,
            });
        }
        let settings = self.trigger_settings();
        for mv in self.trig.take_ready(&settings) {
            self.decide_and_emit(mv, out);
        }
    }

    fn resume(&mut self, area: AreaId, out: &mut Outbox) {
        self.trig.resume(area);
        let was_paused = self
            .areas
            .get_mut(area)
            .is_some_and(|a| std::mem::replace(&mut a.paused, false));
        if was_paused {
            self.reevaluate_all(out);
            let reach: Vec<Row> = self
                .areas
                .get(area)
                .map(|a| a.reach_members.clone())
                .unwrap_or_default();
            self.wake_rows(reach.into_iter());
        }
    }

    fn settle_now(&mut self) {
        for gi in 0..self.graphs.len() {
            self.clear_orbit_damping(gi, false);
            let g = &mut self.graphs[gi];
            g.orbit.reset();
            g.heat.fill(0.0);
        }
        for b in self.slots.iter().flatten() {
            if b.held.is_none() && b.kind == BodyKind::Dynamic {
                self.eng.sleep(b.handle);
            }
        }
    }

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
        let Some(v) = self.record_areas.get_mut(&rec) else {
            return false;
        };
        let Ok(i) = v.binary_search_by_key(&area, |e| e.0) else {
            return false;
        };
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

    fn apply_record_diff(
        &mut self,
        rec: RecordKey,
        before: &[AreaId],
        after: &[AreaId],
    ) -> (Vec<AreaId>, Vec<AreaId>) {
        let (mut entered, mut left) = (Vec::new(), Vec::new());
        diff_sorted(before, after, &mut entered, &mut left);
        let rec_left: Vec<AreaId> = left
            .into_iter()
            .filter(|&a| self.record_sub(rec, a))
            .collect();
        let rec_entered: Vec<AreaId> = entered
            .into_iter()
            .filter(|&a| self.record_add(rec, a))
            .collect();
        (rec_left, rec_entered)
    }

    fn update_eligibility(&mut self, rec: RecordKey, entered: &[AreaId]) {
        for &a in entered {
            let ok = self
                .rules
                .get(&a)
                .and_then(|r| r.filter.as_ref())
                .is_none_or(|f| f.contains(rec));
            if ok {
                self.eligible_inside.insert((a, rec));
            }
        }
    }

    fn record_moved(
        &mut self,
        rec: RecordKey,
        row: Row,
        left: Vec<AreaId>,
        entered: Vec<AreaId>,
        released: bool,
        out: &mut Outbox,
    ) {
        self.update_eligibility(rec, &entered);
        if !self.rules.is_empty() {
            let mv = RecordMove {
                tick: self.tick,
                record: rec,
                row,
                left: left.clone(),
                entered,
                inside: self.record_inside(rec),
                released,
            };
            self.decide_and_emit(mv, out);
        }
        for &a in &left {
            self.eligible_inside.remove(&(a, rec));
        }
    }

    fn planar_drop(&mut self, drop: lince_wire::dynamics::PlanarDrop, out: &mut Outbox) {
        let source = drop.source.0;
        let destination = drop.destination.0;
        if source == destination
            || (drop.planes.is_none() && self.settings.spatial)
            || self.settings.rules_paused
            || self.slot_of(drop.row).is_some()
            || !self.record_inside(drop.record).is_empty()
        {
            return;
        }
        for (index, (id, spec, rules)) in [&drop.source, &drop.destination].into_iter().enumerate()
        {
            let area = match drop.planes {
                Some(faces) if faces[index].oriented => self
                    .card_planes
                    .get(id)
                    .filter(|(f, _)| *f == faces[index].frame)
                    .map(|(_, a)| a),
                Some(faces)
                    if !drop
                        .flat_faces
                        .iter()
                        .any(|(a, f, s)| a == id && *f == faces[index].frame && s == spec) =>
                {
                    return;
                }
                _ => self.areas.get(*id),
            };
            if area.is_none_or(|a| !a.is_active() || a.spec != *spec)
                || self.rules.get(id) != rules.as_ref()
                || rules.as_ref().is_some_and(|r| {
                    !r.enabled || r.filter.as_ref().is_some_and(|f| !f.contains(drop.record))
                })
                || self.trig.paused(*id).is_some()
                || self.trig.suspended(*id).is_some()
            {
                return;
            }
        }
        if drop.flat_faces.iter().any(|(id, frame, spec)| {
            frame.is_rotated()
                || frame.pos[2] != 0.
                || self.areas.get(*id).is_none_or(|a| a.spec != *spec)
        }) {
            return;
        }
        let armed_at =
            |point| {
                let mut inside = Vec::new();
                self.areas.membership(
                    point,
                    drop.planes.is_some(),
                    &mut inside,
                    &mut Vec::new(),
                    &mut Vec::new(),
                );
                if drop.planes.is_some() {
                    for (id, frame, _) in &drop.flat_faces {
                        inside.retain(|a| a != id);
                        if self.areas.get(*id).is_some_and(|a| {
                            a.is_active() && a.contains_flat_card_point(*frame, point)
                        }) {
                            inside.push(*id);
                        }
                    }
                    inside.extend(self.card_planes.iter().filter_map(|(id, (pose, area))| {
                        (area.is_active() && area.contains_card_point(*pose, point)).then_some(*id)
                    }));
                }
                inside.retain(|id| {
                    *id == source
                        || *id == destination
                        || self.rules.get(id).is_some_and(|r| {
                            r.enabled && (r.entry.is_some() || r.leaving.is_some())
                        })
                });
                inside
            };
        if armed_at(drop.from) != [source] || armed_at(drop.to) != [destination] {
            return;
        }
        let mv = RecordMove {
            tick: self.tick,
            record: drop.record,
            row: drop.row,
            left: vec![source],
            entered: vec![destination],
            inside: vec![destination],
            released: true,
        };
        self.emit_move(mv, Some(drop.press), out);
    }

    fn decide_and_emit(&mut self, mv: RecordMove, out: &mut Outbox) {
        self.emit_move(mv, None, out);
    }

    fn emit_move(&mut self, mv: RecordMove, press: Option<u64>, out: &mut Outbox) {
        let settings = self.trigger_settings();
        let d = self.decision(&mv);
        if press.is_some() && matches!(d, Decision::Defer) {
            return;
        }
        self.trig.commit(&mv, &d, &settings);
        match d {
            Decision::Write(change) => out.content.push(match press {
                Some(press) => DynContentEvent::PlanarWrite {
                    world: self.id,
                    press,
                    change,
                },
                None => DynContentEvent::Write {
                    world: self.id,
                    tick: mv.tick,
                    row: mv.row,
                    change,
                },
            }),
            Decision::Suspend { areas, conflict } => out.content.push(DynContentEvent::Suspended {
                world: self.id,
                areas: areas.into(),
                conflict,
            }),
            Decision::Pause { area, reason } => {
                if let Some(a) = self.areas.get_mut(area) {
                    a.paused = true;
                }
                self.reevaluate_all(out);
                out.content.push(DynContentEvent::Paused {
                    world: self.id,
                    area,
                    reason,
                });
            }
            Decision::Defer | Decision::Nothing => {}
        }
    }

    fn update_membership(&mut self, slot: usize, emit: bool, out: &mut Outbox) {
        let spatial = self.settings.spatial;
        let (row, h, exempt) = {
            let b = self.slots[slot].as_ref().expect("slot");
            (b.row, b.handle, b.exempt())
        };
        let p = self.eng.translation(h);
        let mut inside = std::mem::take(&mut self.scr.inside);
        let mut reach = std::mem::take(&mut self.scr.reach);
        if exempt {
            inside.clear();
            reach.clear();
        } else {
            self.areas
                .membership(p, spatial, &mut inside, &mut reach, &mut self.scr.cand);
        }
        let b = self.slots[slot].as_ref().expect("slot");
        let inside_changed = inside != b.inside;
        let reach_changed = reach != b.reach;

        if inside_changed {
            let (mut entered, mut left) = (
                std::mem::take(&mut self.scr.entered),
                std::mem::take(&mut self.scr.left),
            );
            diff_sorted(&b.inside, &inside, &mut entered, &mut left);
            let (held, record) = (b.held.is_some(), b.record);
            if emit {
                out.stage.push(DynEvent::Area(AreaChange {
                    tick: self.tick,
                    row,
                    left: left.as_slice().into(),
                    entered: entered.as_slice().into(),
                    held,
                }));
            } else if !held {
                out.stage.push(DynEvent::Membership(AreaChange {
                    tick: self.tick,
                    row,
                    left: left.as_slice().into(),
                    entered: entered.as_slice().into(),
                    held: false,
                }));
            }
            if !held && let Some(rec) = record {
                let rec_left: Vec<AreaId> = left
                    .iter()
                    .copied()
                    .filter(|&a| self.record_sub(rec, a))
                    .collect();
                let rec_entered: Vec<AreaId> = entered
                    .iter()
                    .copied()
                    .filter(|&a| self.record_add(rec, a))
                    .collect();
                if emit && (!rec_left.is_empty() || !rec_entered.is_empty()) {
                    self.record_moved(rec, row, rec_left, rec_entered, false, out);
                }
            }
            self.scr.entered = entered;
            self.scr.left = left;
            let b = self.slots[slot].as_mut().expect("slot");
            std::mem::swap(&mut b.inside, &mut inside);
            let around = b.reach.clone();
            self.mark_dirty_around(&around);
            self.update_scale(slot, out);
        }
        if reach_changed {
            let (mut entered, mut left) = (
                std::mem::take(&mut self.scr.entered),
                std::mem::take(&mut self.scr.left),
            );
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
        out.stage.push(DynEvent::Scale {
            row,
            scale: s as f32,
        });
        self.schedule_resize(row);
        self.mark_changed(row);
        self.mark_dirty_around(&reach);
        self.restart_graphs_of(row, Restart::Scale);
    }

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
        let hs: Vec<BodyHandle> = self.slots.iter().flatten().map(|b| b.handle).collect();
        for h in hs {
            self.eng.wake(h);
        }
    }

    fn wake_rows(&mut self, rows: impl Iterator<Item = Row>) {
        for row in rows {
            if let Some(b) = self.body(row) {
                let h = b.handle;
                self.eng.wake(h);
            }
        }
    }

    fn refresh_if_stale(&mut self) {
        if self.joined.is_some() || self.links_changed || self.graphs.iter().any(|g| g.dirty) {
            self.refresh();
        }
    }

    fn restart_graph(&mut self, g: usize, cause: Restart) {
        if self.anneal {
            return;
        }
        let cold = !self.graphs[g].is_warm();
        if self.graphs[g].settings.orbit.is_some() && cause == Restart::Settings {
            let heat = self.graphs[g].max_heat().max(0.08);
            self.graphs[g].restart_at(heat);
        } else {
            self.graphs[g].restart();
        }
        self.restarts[cause as usize] += 1;
        if cold {
            self.wake_graph(g);
        }
    }

    fn restart_around(&mut self, g: usize, k: usize, cause: Restart) {
        if self.anneal {
            return;
        }
        if let Some(cfg) = self.graphs[g].settings.orbit {
            let row = self.graphs[g].members[k];
            if cause == Restart::Held && self.graphs[g].orbit.drag == Some(row) {
                return;
            }
            if cause != Restart::Released || self.graphs[g].orbit.drag != Some(row) {
                let mut pos = std::mem::take(&mut self.scr.pos);
                pos.clear();
                for &member in &self.graphs[g].members {
                    let p = self
                        .eng
                        .translation(self.body(member).expect("orbit member").handle);
                    pos.push([p[0], p[1]]);
                }
                let graph = &mut self.graphs[g];
                graph
                    .orbit
                    .select(cfg, &pos, &graph.links, &mut graph.heat, k);
                self.scr.pos = pos;
            }
            let graph = &mut self.graphs[g];
            graph.orbit.drag = (cause == Restart::Held).then_some(row);
            if cause != Restart::Held {
                for heat in &mut graph.heat {
                    if *heat > 0. {
                        *heat = heat.max(0.16);
                    }
                }
            }
            for (&member, &heat) in graph.members.iter().zip(&graph.heat) {
                if heat > 0. {
                    let h = self.slots[self.rows[&member] as usize]
                        .as_ref()
                        .expect("orbit member")
                        .handle;
                    self.eng.wake(h);
                }
            }
            self.restarts[cause as usize] += 1;
            return;
        }
        let gr = &self.graphs[g];
        let Some(bk) = self.body(gr.members[k]) else {
            return;
        };
        let (pk, hk) = (self.eng.translation(bk.handle), bk.half());
        let growth =
            (hk[0] - bk.grown[0]).max(hk[1] - bk.grown[1]).max(0.0) / self.tuning.grow_speed;
        let hold = if cause.holds() {
            self.tuning.size_hold + growth
        } else {
            0.0
        };
        let clearance = gr.settings.clearance;
        let mut warm = Vec::new();
        for (j, &row) in gr.members.iter().enumerate() {
            let Some(b) = self.body(row) else { continue };
            let (p, h) = (self.eng.translation(b.handle), b.half());
            let reach =
                crate::graph::REPULSION_REACH * ((hk[0] + h[0]).max(hk[1] + h[1]) + clearance);
            let (dx, dy) = (p[0] - pk[0], p[1] - pk[1]);
            if j == k || dx * dx + dy * dy < reach * reach {
                warm.push(j);
            }
        }
        for &(i, j) in &gr.links {
            if i as usize == k {
                warm.push(j as usize);
            } else if j as usize == k {
                warm.push(i as usize);
            }
        }
        let wake: Vec<BodyHandle> = warm
            .iter()
            .filter(|&&j| self.graphs[g].heat[j] <= 0.0)
            .filter_map(|&j| self.body(self.graphs[g].members[j]).map(|b| b.handle))
            .collect();
        self.graphs[g].restart_members(&warm, hold);
        self.restarts[cause as usize] += 1;
        for h in wake {
            self.eng.wake(h);
        }
    }

    fn wake_graph(&mut self, g: usize) {
        let hs: Vec<BodyHandle> = self.graphs[g]
            .members
            .iter()
            .filter_map(|&r| self.body(r).map(|b| b.handle))
            .collect();
        for h in hs {
            self.eng.wake(h);
        }
    }

    fn restart_graphs_of(&mut self, row: Row, cause: Restart) {
        self.refresh_if_stale();
        for g in 0..self.graphs.len() {
            if let Ok(k) = self.graphs[g].members.binary_search(&row) {
                if cause.is_local() {
                    self.restart_around(g, k, cause);
                } else {
                    self.restart_graph(g, cause);
                }
            }
        }
    }

    fn is_layout_member(&self, ai: usize, row: Row) -> bool {
        let a = &self.areas.list[ai];
        let Some(b) = self.body(row) else {
            return false;
        };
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
        let joined = self.joined.take();
        for g in 0..self.graphs.len() {
            if !self.graphs[g].dirty && !links_changed && joined.is_none() {
                continue;
            }
            let Some(ai) = self.areas.index(self.graphs[g].area) else {
                continue;
            };
            let members: Vec<Row> = self.areas.list[ai]
                .reach_members
                .iter()
                .copied()
                .filter(|&r| self.is_layout_member(ai, r))
                .collect();
            let from_batch = joined
                .as_ref()
                .filter(|j| only_added_from(&self.graphs[g].members, &members, &j.rows))
                .map(|j| {
                    j.heats
                        .iter()
                        .find(|e| e.0 == self.graphs[g].area)
                        .map_or(0.0, |e| e.1)
                });
            let had_members = !self.graphs[g].members.is_empty();
            if self.graphs[g].orbit.damped && self.graphs[g].members != members {
                self.clear_orbit_damping(g, false);
            }
            let joined_or_left = self.graphs[g].set_members(members);
            let relinked =
                (joined_or_left || links_changed) && self.graphs[g].rebuild_links(&self.links);
            match from_batch {
                Some(heat) if joined_or_left => {
                    let cold = !self.graphs[g].is_warm();
                    let rows = &joined.as_ref().expect("from a batch").rows;
                    let gr = &mut self.graphs[g];
                    for (i, r) in gr.members.iter().enumerate() {
                        if rows.binary_search(r).is_ok() {
                            gr.heat[i] = heat;
                            gr.fade[i] = crate::graph::Fade::Area;
                            gr.hold[i] = 0.0;
                        }
                    }
                    if cold && heat > 0.0 {
                        self.wake_graph(g);
                    }
                }
                _ if self.anneal && joined_or_left && !had_members => {
                    self.graphs[g].restart_at(self.anneal_heat)
                }
                _ if joined_or_left || relinked => self.restart_graph(
                    g,
                    if joined_or_left {
                        Restart::Members
                    } else {
                        Restart::Links
                    },
                ),
                _ => {}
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
                if !affects(a, &who, Effect::Sort)
                    || self.areas.shield_of(ai, &who, false).is_some()
                {
                    continue;
                }
                let key = match (&a.spec.selector, b.record) {
                    (Some(set), Some(r)) => (0u8, set.rank(r).unwrap_or(u32::MAX) as u64, row),
                    (None, Some(r)) => (0, r, row),
                    (_, None) => (1, 0, row),
                };
                items.push(SortItem {
                    row,
                    key,
                    len: a.length_along_axis(b.half(), axis),
                });
            }
        }
        let before = std::mem::take(&mut self.areas.list[ai].sort_places);
        self.areas.list[ai].set_sort_places(&mut items);
        if before != self.areas.list[ai].sort_places {
            let rows: Vec<Row> = self.areas.list[ai]
                .sort_places
                .iter()
                .map(|e| e.0)
                .collect();
            self.wake_rows(rows.into_iter());
        }
        self.scr.sort_items = items;
    }

    fn prelayout_iteration(&mut self, report: &mut BatchReport) -> bool {
        self.refresh();
        if self.pre.len() != self.graphs.len() {
            self.drop_prelayout();
            self.pre.resize_with(self.graphs.len(), || None);
        }
        let heat = self.tuning.prelayout_heat.clamp(HEAT_FLOOR, 1.0);
        let mut all_done = true;
        for gi in 0..self.graphs.len() {
            let Some(target) = self.areas.get(self.graphs[gi].area).map(|a| a.target()) else {
                continue;
            };
            if self.graphs[gi].members.is_empty() {
                continue;
            }
            if self.pre[gi].is_none() {
                let g = &self.graphs[gi];
                let n = g.members.len();
                let (mut pos, mut half, mut movable) = (
                    Vec::with_capacity(n),
                    Vec::with_capacity(n),
                    Vec::with_capacity(n),
                );
                for &row in &g.members {
                    let b = self.body(row).expect("layout member");
                    let t = self.eng.translation(b.handle);
                    pos.push([t[0] - target[0], t[1] - target[1]]);
                    half.push(b.half());
                    movable.push(
                        b.flags & FROZEN == 0 && b.kind == BodyKind::Dynamic && b.held.is_none(),
                    );
                }
                self.pre[gi] = Some(Prelayout::new(
                    g.members.clone(),
                    pos,
                    half,
                    movable,
                    g.links.clone(),
                    g.settings.clearance,
                    self.tuning.prelayout_iterations,
                    if g.settings.orbit.is_some() {
                        0.
                    } else {
                        self.tuning.prelayout_coarse_work
                    },
                ));
            }
            let settings = self.graphs[gi].settings;
            let p = self.pre[gi].as_mut().expect("made above");
            if p.done() {
                continue;
            }
            if !p.iterate(&settings, heat, &mut self.scr.layout) {
                all_done = false;
                continue;
            }
            if report.prelayout_iterations.len() <= gi {
                report.prelayout_iterations.resize(gi + 1, Vec::new());
                report.projection.resize(gi + 1, (0, 0.0));
            }
            report.prelayout_iterations[gi] = p.ran.clone();
            report.projection[gi] = p.projected;
            self.place_prelayout(gi, target);
        }
        all_done
    }

    fn place_prelayout(&mut self, gi: usize, target: V2) {
        let Some(p) = self.pre.get(gi).and_then(Option::as_ref) else {
            return;
        };
        for (k, &row) in p.rows().iter().enumerate() {
            if !p.movable()[k] {
                continue;
            }
            let Some(&s) = self.rows.get(&row) else {
                continue;
            };
            let h = self.slots[s as usize].as_ref().expect("row map").handle;
            let q = p.positions()[k];
            let mut pose = self.eng.pose(h, 1.0);
            pose.pos[0] = q[0] + target[0];
            pose.pos[1] = q[1] + target[1];
            self.eng.set_pose(h, &pose, false);
        }
    }

    fn drop_prelayout(&mut self) {
        for gi in 0..self.pre.len() {
            if self.pre[gi].as_ref().is_some_and(|p| !p.done()) {
                let target = self
                    .graphs
                    .get(gi)
                    .and_then(|g| self.areas.get(g.area))
                    .map(|a| a.target());
                if let Some(t) = target {
                    self.place_prelayout(gi, t);
                }
            }
        }
        self.pre.clear();
    }

    fn cards_still(&self, cards: &[(Row, BodySpec)]) -> bool {
        if self
            .graphs
            .iter()
            .any(|g| g.is_warm() && self.graph_running(g))
        {
            return false;
        }
        let v2 = self.settings.sleep_speed * self.settings.sleep_speed;
        cards.iter().all(|(row, _)| {
            self.body(*row).is_none_or(|b| {
                let v = self.eng.vel(b.handle).lin.map(f64::from);
                v[0] * v[0] + v[1] * v[1] + v[2] * v[2] < v2
                    && self.eng.overlap(b.handle) <= OVERLAP_HOLDS
            })
        })
    }

    pub fn settle_commands(&mut self) {
        self.refresh();
    }

    pub fn step(&mut self, out: &mut Outbox) {
        self.refresh();
        if !self.settings.physics {
            return;
        }
        #[cfg(feature = "measure")]
        let t0 = Instant::now();
        self.apply_resizes();
        self.drive_held();
        for h in self.forced.drain(..) {
            self.eng.reset_force(h);
        }
        self.eng.active(&mut self.scr.active);
        self.scr.active.sort_unstable_by_key(|e| e.0);
        #[cfg(feature = "measure")]
        {
            self.stats.awake = self.scr.active.len() as u32;
        }
        self.apply_area_forces();
        self.apply_layout_forces();
        #[cfg(feature = "measure")]
        let t1 = Instant::now();
        let es = self.engine_settings();
        self.eng.step(&es);
        #[cfg(feature = "measure")]
        let t2 = Instant::now();
        for gi in 0..self.graphs.len() {
            if self.graph_running(&self.graphs[gi]) {
                if self.graphs[gi].settings.orbit.is_some() {
                    let g = &mut self.graphs[gi];
                    if g.is_warm() && g.orbit.page.is_none() {
                        g.orbit.half_step = !g.orbit.half_step;
                        if !g.orbit.half_step && g.orbit.drag.is_none() && g.max_heat() < 0.001 {
                            g.heat.fill(0.);
                        }
                    }
                    continue;
                }
                self.mark_overlapped(gi);
                let overlapped = std::mem::take(&mut self.scr.overlapped);
                self.graphs[gi].cool(DT, &overlapped);
                self.scr.overlapped = overlapped;
            }
        }
        self.update_damping();
        let mut moved = std::mem::take(&mut self.scr.moved);
        moved.clear();
        moved.extend(self.scr.active.iter().map(|e| e.0));
        self.eng.active(&mut self.scr.active_after);
        moved.extend(self.scr.active_after.iter().map(|e| e.0));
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
        #[cfg(feature = "measure")]
        {
            let t3 = Instant::now();
            self.stats.forces_ns = (t1 - t0).as_nanos() as u64;
            self.stats.solver_ns = (t2 - t1).as_nanos() as u64;
            self.stats.after_ns = (t3 - t2).as_nanos() as u64;
        }
    }

    fn apply_resizes(&mut self) {
        let rows = std::mem::take(&mut self.pending_resize);
        let es = self.engine_settings();
        let spatial = self.settings.spatial && !self.eng.is_planar();
        for row in rows {
            let Some(s) = self.slot_of(row) else { continue };
            let h = self.slots[s].as_ref().expect("row map").handle;
            let most = self.tuning.grow_speed
                * DT
                * if spatial {
                    (1.0 - self.eng.overlap(h) / (GROW_GATE * es.slab)).clamp(0.2, 1.0)
                } else {
                    1.0
                };
            let b = self.slots[s].as_mut().expect("row map");
            let target = b.half();
            let next = [0, 1].map(|k| {
                if target[k] <= b.grown[k] {
                    target[k]
                } else {
                    (b.grown[k] + most).min(target[k])
                }
            });
            let done = next == target;
            b.grown = next;
            b.resize = !done;
            self.eng.set_half(&es, h, next);
            if !done {
                self.pending_resize.push(row);
            }
        }
    }

    fn mark_overlapped(&mut self, gi: usize) {
        let g = &self.graphs[gi];
        self.scr.overlapped.clear();
        self.scr.overlapped.resize(g.members.len(), false);
        if !g.any_local() {
            return;
        }
        for k in 0..g.members.len() {
            if g.fade[k] == crate::graph::Fade::Local
                && g.heat[k] > 0.0
                && let Some(b) = self.body(g.members[k])
            {
                self.scr.overlapped[k] = self.eng.overlap(b.handle) > OVERLAP_HOLDS;
            }
        }
    }

    fn clear_orbit_damping(&mut self, gi: usize, sleeping_only: bool) {
        if !self.graphs[gi].orbit.damped {
            return;
        }
        let es = self.engine_settings();
        let g = &mut self.graphs[gi];
        g.orbit.damped = false;
        for row in &g.members {
            let Some(&slot) = self.rows.get(row) else {
                continue;
            };
            let b = self.slots[slot as usize].as_mut().expect("orbit member");
            if b.extra_damping != 0. {
                if sleeping_only && !self.eng.is_sleeping(b.handle) {
                    g.orbit.damped = true;
                } else {
                    self.eng.set_extra_damping(&es, b.handle, 0.);
                    b.extra_damping = 0.;
                }
            }
        }
    }

    fn update_damping(&mut self) {
        let es = self.engine_settings();
        for gi in 0..self.graphs.len() {
            if self.graphs[gi].settings.orbit.is_some() {
                if self.graphs[gi].orbit.damped && !self.graphs[gi].is_warm() {
                    self.clear_orbit_damping(gi, true);
                }
                continue;
            }
            if !self.graphs[gi].any_local() {
                continue;
            }
            self.mark_overlapped(gi);
            for k in 0..self.graphs[gi].members.len() {
                let row = self.graphs[gi].members[k];
                let Some(&s) = self.rows.get(&row) else {
                    continue;
                };
                let b = self.slots[s as usize].as_mut().expect("layout member");
                let h = b.handle;
                let sleeping = self.eng.is_sleeping(h);
                if sleeping {
                    self.graphs[gi].forget_fade(k);
                }
                let overlapped = self.scr.overlapped[k];
                let want = if b.held.is_some() {
                    0.0
                } else {
                    self.graphs[gi].fade_damping(k, self.tuning.fade_damping, overlapped)
                };
                if want != b.extra_damping {
                    b.extra_damping = want;
                    self.eng.set_extra_damping(&es, h, want);
                }
            }
        }
    }

    fn drive_held(&mut self) {
        let max_step = self.settings.max_drag_speed * DT;
        let spatial = self.settings.spatial;
        for &row in &self.held {
            let Some(&s) = self.rows.get(&row) else {
                continue;
            };
            let b = self.slots[s as usize].as_ref().expect("row map");
            let Some(held) = &b.held else { continue };
            let cur = self.eng.translation(b.handle);
            let mut d = [
                held.target[0] - cur[0],
                held.target[1] - cur[1],
                if spatial {
                    held.target[2] - cur[2]
                } else {
                    0.0
                },
            ];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > max_step {
                let k = max_step / l;
                d = d.map(|v| v * k);
            }
            let h = b.handle;
            self.eng
                .set_target(h, [cur[0] + d[0], cur[1] + d[1], cur[2] + d[2]]);
        }
    }

    fn apply_area_forces(&mut self) {
        if self.areas.is_empty() || self.settings.rules_paused {
            return;
        }
        for k in 0..self.scr.active.len() {
            let (row, h) = self.scr.active[k];
            let Some(&s) = self.rows.get(&row) else {
                continue;
            };
            let b = self.slots[s as usize].as_ref().expect("row map");
            if !b.receives_area() {
                continue;
            }
            let t = self.eng.translation(h);
            let acc = self.areas.area_acc(&b.who(), &b.reach, [t[0], t[1]], false);
            let field = self.areas.physical_acc(&b.who(), &b.inside);
            if field != [0.0; 2] {
                self.eng.add_acc(h, field, false);
                self.forced.push(h);
            }
            if acc != [0.0, 0.0] {
                let v = self.eng.vel(h).lin;
                let acc = limit_layout_acc(
                    acc,
                    [f64::from(v[0]), f64::from(v[1])],
                    f64::INFINITY,
                    self.tuning.layout_max_speed,
                );
                if acc != [0.0, 0.0] {
                    self.eng.add_acc(h, acc, false);
                    self.forced.push(h);
                }
            }
        }
    }

    fn begin_orbit_page(&mut self, area: AreaId, added: usize, duration_ms: u16) {
        let Some(gi) = self.graph_index(area) else {
            return;
        };
        let Some(cfg) = self.graphs[gi].settings.orbit else {
            return;
        };
        if !self.settings.physics || !self.graph_running(&self.graphs[gi]) {
            return;
        }
        let mut carry = FxHashMap::default();
        if let Some(page) = self.graphs[gi].orbit.page.take() {
            carry.extend(self.graphs[gi].members.iter().copied().zip(page.velocity));
        }
        self.refresh_if_stale();
        let target = self.areas.get(area).expect("orbit area").target();
        let es = self.engine_settings();
        let (scale, _) = crate::orbit::integration(cfg.velocity_decay, es.iterations, DT);
        let g = &mut self.graphs[gi];
        let n = g.members.len();
        if n == 0 {
            return;
        }
        let heat = (0.1 + 0.5 * added as f64 / n as f64).min(0.4);
        let mut pos = Vec::with_capacity(n);
        let mut velocity = Vec::with_capacity(n);
        let mut movable = Vec::with_capacity(n);
        for &row in &g.members {
            let b = self.slots[self.rows[&row] as usize]
                .as_ref()
                .expect("orbit member");
            let p = self.eng.translation(b.handle);
            pos.push([p[0] - target[0], p[1] - target[1]]);
            movable.push(b.receives_layout());
            let [x, y, z] = self.eng.layout_velocity(b.handle);
            velocity.push(carry.get(&row).copied().unwrap_or([x / scale, y / scale]));
            if b.receives_layout() {
                self.eng.set_linvel(b.handle, [0., 0., z], true);
            }
        }
        g.restart_at(heat);
        g.orbit.page = Some(Box::new(crate::orbit::Page::new(
            pos,
            velocity,
            movable,
            heat,
            duration_ms,
        )));
    }

    fn apply_orbit(&mut self, gi: usize, target: V2, cfg: lince_wire::dynamics::OrbitForces) {
        let es = self.engine_settings();
        let (scale, damping) = crate::orbit::integration(cfg.velocity_decay, es.iterations, DT);
        let extra = (damping - es.damping).max(0.);
        let g = &mut self.graphs[gi];
        if let Some(page) = g.orbit.page.as_mut() {
            let (fraction, finished) = page.advance(&mut g.orbit.forces, cfg, &g.links);
            for (i, &row) in g.members.iter().enumerate() {
                let b = self.slots[self.rows[&row] as usize]
                    .as_ref()
                    .expect("orbit member");
                if b.receives_layout() {
                    let delta = page.displacement(i, fraction);
                    let mut pose = self.eng.pose(b.handle, 1.);
                    pose.pos[0] += delta[0];
                    pose.pos[1] += delta[1];
                    self.eng.set_pose(b.handle, &pose, true);
                }
            }
            if finished {
                g.orbit.page = None;
                g.heat.fill(0.);
            }
            return;
        }
        if g.orbit.half_step {
            return;
        }
        let pos = &mut self.scr.pos;
        let v = &mut g.orbit.velocity;
        pos.clear();
        v.clear();
        let mut held = None;
        for &row in &g.members {
            let b = self.slots[self.rows[&row] as usize]
                .as_ref()
                .expect("orbit member");
            let (p, vel) = if let Some(grab) = &b.held {
                held = Some(row);
                (grab.target, [0., 0.])
            } else {
                let [x, y, _] = self.eng.layout_velocity(b.handle);
                (self.eng.translation(b.handle), [x / scale, y / scale])
            };
            pos.push([p[0] - target[0], p[1] - target[1]]);
            v.push(vel);
        }
        g.orbit.drag = held;
        let goal = if held.is_some() { 0.2 } else { 0. };
        for h in &mut g.heat {
            if *h > 0. {
                *h += (goal - *h) * cfg.cooling_rate;
            }
        }
        g.orbit.forces.apply(cfg, &g.links, pos, v, &g.heat);
        for (i, &row) in g.members.iter().enumerate() {
            if g.heat[i] <= 0. {
                continue;
            }
            let b = self.slots[self.rows[&row] as usize]
                .as_mut()
                .expect("orbit member");
            if !b.receives_layout() {
                continue;
            }
            let h = b.handle;
            if extra != b.extra_damping {
                self.eng.set_extra_damping(&es, h, extra);
                b.extra_damping = extra;
                g.orbit.damped = true;
            }
            let z = self.eng.layout_velocity(h)[2];
            self.eng
                .set_linvel(h, [v[i][0] * scale, v[i][1] * scale, z], true);
            #[cfg(feature = "measure")]
            {
                self.stats.layout_members += 1;
            }
        }
    }

    fn apply_layout_forces(&mut self) {
        #[cfg(feature = "measure")]
        {
            self.stats.pairs = 0;
            self.stats.listed = 0;
            self.stats.list_builds = 0;
            self.stats.layout_members = 0;
        }
        for gi in 0..self.graphs.len() {
            let g = &self.graphs[gi];
            if !g.is_warm() || g.members.is_empty() || !self.graph_running(g) {
                continue;
            }
            let Some(area) = self.areas.get(g.area) else {
                continue;
            };
            let target = area.target();
            if let Some(cfg) = g.settings.orbit {
                self.apply_orbit(gi, target, cfg);
                continue;
            }
            let (mut pos, mut half, mut acc) = (
                std::mem::take(&mut self.scr.pos),
                std::mem::take(&mut self.scr.half),
                std::mem::take(&mut self.scr.acc),
            );
            pos.clear();
            half.clear();
            for &row in &g.members {
                let b = self.body(row).expect("layout member");
                let t = self.eng.translation(b.handle);
                pos.push([t[0] - target[0], t[1] - target[1]]);
                half.push(b.grown);
            }
            let g = &mut self.graphs[gi];
            layout_acc(
                &g.settings,
                &g.heat,
                &pos,
                &half,
                &g.links,
                &mut acc,
                &mut self.scr.layout,
                &mut g.near,
            );
            #[cfg(feature = "measure")]
            {
                self.stats.pairs += self.scr.layout.pairs;
                self.stats.listed += self.scr.layout.candidates;
                self.stats.list_builds += u32::from(self.scr.layout.built);
            }
            for (k, &row) in self.graphs[gi].members.iter().enumerate() {
                let b = self.slots[self.rows[&row] as usize]
                    .as_ref()
                    .expect("layout member");
                if !b.receives_layout() {
                    continue;
                }
                #[cfg(feature = "measure")]
                {
                    self.stats.layout_members += 1;
                }
                if acc[k] == [0.0, 0.0] {
                    continue;
                }
                let h = b.handle;
                let v = self.eng.vel(h).lin;
                let a = limit_layout_acc(
                    acc[k],
                    [f64::from(v[0]), f64::from(v[1])],
                    self.tuning.layout_max_acc,
                    self.tuning.layout_max_speed,
                );
                if a == [0.0, 0.0] {
                    continue;
                }
                self.eng.add_acc(h, a, true);
                self.forced.push(h);
            }
            self.scr.pos = pos;
            self.scr.half = half;
            self.scr.acc = acc;
        }
    }

    pub fn drain_changed(&mut self, poses: &mut Vec<(Row, Pose, Vel)>) {
        let mut changed = std::mem::take(&mut self.changed);
        changed.sort_unstable();
        changed.dedup();
        for &row in &changed {
            let Some(&s) = self.rows.get(&row) else {
                continue;
            };
            let b = self.slots[s as usize].as_mut().expect("row map");
            b.changed = false;
            let (h, scale) = (b.handle, b.scale);
            poses.push((row, self.eng.pose(h, scale), self.vel_of(h)));
        }
        changed.clear();
        self.changed = changed;
    }

    pub fn area_forces(&self, area: AreaId, out: &mut Vec<(Row, [f32; 2])>) {
        let Some(a) = self.areas.get(area) else {
            return;
        };
        if self.settings.rules_paused {
            return;
        }
        for &row in &a.reach_members {
            let Some(b) = self.body(row) else { continue };
            if !b.receives_area() {
                continue;
            }
            let t = self.eng.translation(b.handle);
            let acc =
                self.areas
                    .area_acc(&b.who(), std::slice::from_ref(&area), [t[0], t[1]], false);
            let field = self
                .areas
                .physical_acc(&b.who(), std::slice::from_ref(&area));
            let acc = [acc[0] + field[0], acc[1] + field[1]];
            if acc != [0.0, 0.0] && acc.iter().all(|v| v.is_finite()) {
                out.push((row, [acc[0] as f32, acc[1] as f32]));
            }
        }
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

    fn len(v: V2) -> f64 {
        (v[0] * v[0] + v[1] * v[1]).sqrt()
    }

    fn limit(a: V2, v: V2) -> V2 {
        limit_layout_acc(a, v, LAYOUT_MAX_ACC, LAYOUT_MAX_SPEED)
    }

    fn after(a: V2, v: V2) -> V2 {
        let l = limit(a, v);
        [v[0] + l[0] * DT, v[1] + l[1] * DT]
    }

    #[test]
    fn the_layout_is_integrated_within_its_limits() {
        assert_eq!(limit([1_200.0, -500.0], [10.0, 0.0]), [1_200.0, -500.0]);
        let a = limit([60_000.0, 80_000.0], [0.0, 0.0]);
        assert!(
            (len(a) - LAYOUT_MAX_ACC).abs() < 1e-6 && (a[0] / a[1] - 0.75).abs() < 1e-12,
            "{a:?}"
        );
        let v = [LAYOUT_MAX_SPEED, 0.0];
        assert!((len(after([3_000.0, 0.0], v)) - LAYOUT_MAX_SPEED).abs() < 1e-9);
        let w = after([0.0, 3_000.0], v);
        assert!(
            w[1] > 0.0 && (len(w) - LAYOUT_MAX_SPEED).abs() < 1e-9,
            "{w:?}"
        );
        assert_eq!(limit([-3_000.0, 0.0], v), [-3_000.0, 0.0]);
        let thrown = [3_000.0, 0.0];
        assert!((len(after([3_000.0, 0.0], thrown)) - 3_000.0).abs() < 1e-9);
        assert!(len(after([-3_000.0, 1_000.0], thrown)) < 3_000.0);
        assert_eq!(limit([-3_000.0, 0.0], thrown), [-3_000.0, 0.0]);
    }
}
