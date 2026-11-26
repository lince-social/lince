//! The engine under a world: one set of operations, two implementations.
//!
//! - **Rapier** — rapier3d-f64 (the design's engine, `04c` C10), or rapier3d in single precision
//!   in a workspace-local frame with the feature `f32` (`04d` §8 #7, first fallback). Spatial
//!   worlds, and flat worlds whose cards may turn, always use it: rooms, models, rotation.
//! - **Planar** — [`crate::plane`], for flat worlds of unturned cards (`04d` §8 #7, second
//!   fallback), with the feature `plane`.
//!
//! Nothing outside a world knows which runs: commands, events and snapshots are the same
//! (DECISIONS.md D-27).
//!
//! In spatial worlds a card at rest sleeps on its own (D-49): rapier sleeps whole islands only,
//! and a pile of cards touching each other is one island that one restless card keeps awake. A
//! card still for half a second, with its touching neighbours as still, leaves rapier's
//! simulation — its body disabled, a fixed stand-in collider in its place, which joins no
//! island and costs nothing — until a body really moving comes within reach of it, or a command
//! touches it or what it rests on.

use crate::geom::V2;
use crate::plane::{self, Plane};
use crate::statics::{StaticId, StaticShape};
use lince_wire::{DT, GroupId, Pose, Row, Vel};
use std::collections::BTreeMap;

#[cfg(feature = "f32")]
use rapier3d as rp;
#[cfg(not(feature = "f32"))]
use rapier3d_f64 as rp;
use rp::dynamics::{
    CCDSolver, ImpulseJointSet, IntegrationParameters, IslandManager, LockedAxes, MultibodyJointSet, RigidBody, RigidBodyBuilder,
    RigidBodyHandle, RigidBodySet, RigidBodyType, SoftBodySet,
};
use rp::geometry::{Aabb, BroadPhaseBvh, Collider, ColliderBuilder, ColliderHandle, ColliderSet, HeightFieldFlags, NarrowPhase, SharedShape, SolverFlags, TriMeshFlags};
use rp::parry::bounding_volume::BoundingVolume;
use rp::parry::utils::Array2;
use rp::math::{Pose as RPose, Real, Rotation, Vector};
use rp::pipeline::{ActiveHooks, PairFilterContext, PhysicsHooks, PhysicsPipeline, QueryFilter};

/// Rapier scales its tolerances for objects about this many units across (cards are hundreds).
const LENGTH_UNIT: f64 = 100.0;
/// Single precision works in a frame centred near the world's bodies.
const LOCAL_FRAME: bool = cfg!(feature = "f32");
const OBSTACLE_DOMINANCE: i8 = 100;
/// The friction of cards and static colliders (rapier averages a pair's two).
pub const FRICTION: f64 = 0.3;
/// A body's mark (in its user data, beside its row) while it sleeps on its own (D-49).
const LONE_ASLEEP: u128 = 1 << 64;
/// A stand-in's mark: its user data holds this and the raw handle of the body it stands for.
const STAND_IN: u128 = 1 << 127;
/// A body sleeping on its own wakes when a moving body comes this close to its box, units,
/// beyond what that body moves in the step (D-49).
const WAKE_MARGIN: f64 = 1.0;
/// A dynamic body wakes the sleepers within its reach only when its farthest point moves at
/// least this fast, units/s (D-49): a card falling, thrown, pushed or sliding, not the few
/// units per second a pile's contacts stir when a neighbour falls asleep or wakes.
pub const LONE_WAKE_SPEED: f64 = 25.0;
/// A body is still once its centre has stayed within the still distance (the sleep speed times a
/// second) of one place, and its turn within `STILL_TURN` of one orientation, for this many
/// steps, half a second (D-49): its net motion, so a card vibrating in a jam or rocking a little
/// on a pile counts as still, as the planar engine leaves jams (D-33).
const STILL_STEPS: u64 = 60;
/// How far a still body may turn from its still orientation, radians (3°).
const STILL_TURN: f64 = 0.052;
/// The wider test, for jams that tremble more (D-49): a body whose centre stays within
/// `SETTLE_REACH` still distances of one place and whose turn stays within `SETTLE_TURN` of one
/// orientation for this many steps, two seconds, is at rest however much it trembles. Without
/// it, a few cards leaning on each other on a slope rocked for ten seconds after the rest of a
/// 2,000-card pile had come to rest.
const SETTLE_STEPS: u64 = 240;
const SETTLE_REACH: f64 = 4.0;
/// Radians (15°).
const SETTLE_TURN: f64 = 0.26;
/// A dynamic body wakes sleepers only while it really goes somewhere: its centre left its still
/// place within this many steps (D-49). Turning in place is not going, nor is waking: a sleeper
/// woken in a jam vibrates where it is and wakes nothing, or the wake would run through the whole
/// jammed pile.
const MOVING_STEPS: u64 = 12;

/// What lone sleep did (D-49): for benches and traces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoneSeen {
    /// Bodies that really moved in the last step, looking for sleepers within their reach.
    pub movers: u32,
    /// Sleepers woken since the engine began: by movers, by commands, around a body that went.
    pub woken: u64,
    /// Bodies that fell asleep on their own since the engine began.
    pub slept: u64,
    /// Bodies sleeping on their own after the step.
    pub asleep: u32,
    /// Time looking for sleepers near movers, ns.
    pub wake_ns: u64,
    /// Time tracking still places and putting still bodies to sleep, ns.
    pub sleep_ns: u64,
}

/// Where a body last held still, the step it got there, and the last step its centre left a
/// still place (`u64::MAX`: not since it woke); the same for the wider test (D-49).
#[derive(Clone, Copy, Debug)]
struct Anchor {
    pose: RPose,
    since: u64,
    moved: u64,
    wide: RPose,
    wide_since: u64,
}

impl Anchor {
    fn at(pose: RPose, step: u64) -> Anchor {
        Anchor { pose, since: step, moved: u64::MAX, wide: pose, wide_since: step }
    }
}

/// How far a body's farthest point lies from its centre: its box's half-diagonal.
fn reach(colliders: &ColliderSet, rb: &RigidBody) -> f64 {
    rb.colliders().first().and_then(|c| colliders[*c].shape().as_cuboid()).map_or(0.0, |b| f(b.half_extents.length()))
}

/// A value into rapier's precision.
#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
#[inline]
fn r(x: f64) -> Real {
    x as Real
}

/// A value out of rapier's precision.
#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
#[inline]
fn f(x: Real) -> f64 {
    x as f64
}

/// A body in whichever engine runs the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyHandle {
    slot: u32,
    generation: u32,
}

/// How a body moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Dynamic,
    Fixed,
    /// Follows a target each step (a held card).
    Kinematic,
}

/// What an engine reads of the world's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineSettings {
    pub spatial: bool,
    pub rotation: bool,
    pub slab: f64,
    pub damping: f64,
    pub sleep_speed: f64,
    pub iterations: u8,
    pub gravity: [f64; 3],
    /// Rapier: the friction of cards and static colliders.
    pub friction: f64,
    /// Rapier: a card at rest sleeps on its own instead of with its whole island (D-49).
    pub lone_sleep: bool,
    /// With `lone_sleep`: how fast a dynamic body must move to wake the sleepers it reaches.
    pub wake_speed: f64,
}

impl EngineSettings {
    /// Whether the planar engine can run this world: flat, cards that do not turn.
    pub fn planar(&self) -> bool {
        cfg!(feature = "plane") && !self.spatial && !self.rotation
    }

    /// Half the collider's depth. Spatial: the slab. Flat: deeper than the card is wide, so two
    /// overlapping cards always separate in the plane — with translation along z locked, a
    /// contact whose shallowest axis is z could never be resolved (DECISIONS.md D-08).
    pub(crate) fn depth_half(&self, half: V2) -> f64 {
        if self.spatial { self.slab * 0.5 } else { half[0].max(half[1]) + 1.0 }
    }

    fn locks(&self) -> LockedAxes {
        if self.spatial {
            return LockedAxes::empty();
        }
        let mut l = LockedAxes::TRANSLATION_LOCKED_Z | LockedAxes::ROTATION_LOCKED_X | LockedAxes::ROTATION_LOCKED_Y;
        if !self.rotation {
            l |= LockedAxes::ROTATION_LOCKED_Z;
        }
        l
    }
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

/// The rapier engine.
pub struct Rapier {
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
    hooks: GroupFilter,
    /// The engine frame's origin in world units (zero in double precision).
    origin: [f64; 3],
    /// Static colliders: room proxies, models, terrain (no body; rapier's fixed colliders).
    statics: BTreeMap<StaticId, ColliderHandle>,
    friction: f64,
    /// Cards at rest sleep on their own (D-49), and how many do; each sleeper's fixed stand-in.
    lone: bool,
    lone_asleep: usize,
    stand_ins: rustc_hash::FxHashMap<RigidBodyHandle, RigidBodyHandle>,
    /// Each awake dynamic body's last still place, and the steps taken (D-49).
    anchors: rustc_hash::FxHashMap<RigidBodyHandle, Anchor>,
    steps: u64,
    /// What lone sleep did since the last step began.
    seen: LoneSeen,
    /// Scratch: the boxes moving bodies sweep this step; the bodies to wake or put to sleep.
    swept: Vec<Aabb>,
    touched: Vec<RigidBodyHandle>,
}

/// The planar engine, with the row of each slot.
pub struct Planar {
    plane: Plane,
    rows: Vec<Row>,
}

/// The engine of one world.
pub enum Engine {
    Rapier(Box<Rapier>),
    Planar(Box<Planar>),
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Engine::Rapier(_) => if LOCAL_FRAME { "Engine::Rapier(f32)" } else { "Engine::Rapier(f64)" },
            Engine::Planar(_) => "Engine::Planar",
        })
    }
}

impl Rapier {
    fn h(b: BodyHandle) -> RigidBodyHandle {
        RigidBodyHandle::from_raw_parts(b.slot, b.generation)
    }

    fn point(&self, p: [f64; 3]) -> Vector {
        Vector::new(r(p[0] - self.origin[0]), r(p[1] - self.origin[1]), r(p[2] - self.origin[2]))
    }

    /// A static shape as a rapier collider without a body (fixed). `None`: not buildable.
    fn static_collider(&self, shape: &StaticShape) -> Option<Collider> {
        if !shape.is_valid() {
            return None;
        }
        let (built, pose) = match shape {
            StaticShape::Box { centre, rot, half } => (SharedShape::cuboid(r(f64::from(half[0])), r(f64::from(half[1])), r(f64::from(half[2]))), Pose { pos: *centre, rot: *rot, scale: 1.0 }),
            StaticShape::Mesh { pose, vertices, triangles } => {
                let s = f64::from(pose.scale);
                let v: Vec<Vector> = vertices.iter().map(|p| Vector::new(r(f64::from(p[0]) * s), r(f64::from(p[1]) * s), r(f64::from(p[2]) * s))).collect();
                // Contacts take the neighbouring triangles' normals into account, so a card does
                // not catch on the edges between flat triangles (D-49); two-sided, as a model's
                // winding is not known.
                (SharedShape::trimesh_with_flags(v, triangles.to_vec(), TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED).ok()?, Pose { scale: 1.0, ..*pose })
            }
            StaticShape::Heights { origin, step, columns, rows, heights } => {
                // Rapier's grid lies in its x-z plane with heights along y, rows along z, columns
                // along x, centred on its origin. A quarter turn about x takes its y to our z and
                // its z to our −y, so its first row is our last (greatest y).
                let (nc, nr) = (*columns as usize, *rows as usize);
                let mut data: Vec<Real> = vec![r(0.0); nc * nr];
                for i in 0..nr {
                    for c in 0..nc {
                        data[i + c * nr] = r(f64::from(heights[(nr - 1 - i) * nc + c]));
                    }
                }
                let (sx, sy) = (step * (nc - 1) as f64, step * (nr - 1) as f64);
                let q = std::f32::consts::FRAC_1_SQRT_2;
                // Cards lying on a grid rocked on the edges between its triangles and never slept
                // (D-49): contacts take the neighbouring triangles' normals into account.
                (SharedShape::heightfield_with_flags(Array2::new(nr, nc, data), Vector::new(r(sx), r(1.0), r(sy)), HeightFieldFlags::FIX_INTERNAL_EDGES), Pose { pos: [origin[0] + sx * 0.5, origin[1] + sy * 0.5, origin[2]], rot: [q, 0.0, 0.0, q], scale: 1.0 })
            }
        };
        Some(ColliderBuilder::new(built).position(self.to_engine(&pose)).friction(r(self.friction)).restitution(0.0).user_data(u128::from(u32::MAX)).build())
    }

    fn to_engine(&self, p: &Pose) -> RPose {
        let q = Rotation::from_xyzw(r(p.rot[0] as f64), r(p.rot[1] as f64), r(p.rot[2] as f64), r(p.rot[3] as f64));
        let l = f(q.length());
        let q = if l.is_finite() && l > 1e-9 { q / r(l) } else { Rotation::IDENTITY };
        RPose::from_parts(self.point(p.pos), q)
    }

    fn is_lone_asleep(rb: &RigidBody) -> bool {
        rb.user_data & LONE_ASLEEP != 0
    }

    /// Puts an awake dynamic body to sleep on its own (D-49): its body disabled, at rest, and a
    /// fixed stand-in with the same collider in its place. Rapier keeps a body turned fixed in
    /// its awake list, stepped with every awake body; a disabled one leaves it, and a fixed body
    /// inserted as fixed never enters it, so a sleeper costs nothing per step.
    fn lone_sleep(&mut self, h: RigidBodyHandle) {
        let Some(rb) = self.bodies.get_mut(h) else { return };
        if !rb.is_dynamic() || Self::is_lone_asleep(rb) {
            return;
        }
        let Some(&c) = rb.colliders().first() else { return };
        rb.user_data |= LONE_ASLEEP;
        rb.set_linvel(Vector::ZERO, false);
        rb.set_angvel(Vector::ZERO, false);
        rb.set_enabled(false);
        let pose = *rb.position();
        let (raw_slot, raw_gen) = h.into_raw_parts();
        let co = &self.colliders[c];
        let stand_co = ColliderBuilder::new(co.shared_shape().clone())
            .density(1.0)
            .friction(co.friction())
            .restitution(0.0)
            .user_data(co.user_data)
            .active_hooks(co.active_hooks())
            .build();
        let sb = RigidBodyBuilder::fixed().pose(pose).user_data(STAND_IN | (u128::from(raw_gen) << 32) | u128::from(raw_slot)).build();
        let sh = self.bodies.insert(sb);
        self.colliders.insert_with_parent(stand_co, sh, &mut self.bodies);
        self.stand_ins.insert(h, sh);
        self.anchors.remove(&h);
        self.lone_asleep += 1;
        self.seen.slept += 1;
    }

    /// A body sleeping on its own takes its place back from its stand-in: dynamic, at rest, and
    /// awake for at least the time a body must stay still to sleep. False if it was not
    /// sleeping on its own.
    fn lone_wake(&mut self, h: RigidBodyHandle) -> bool {
        let Some(rb) = self.bodies.get_mut(h) else { return false };
        if !Self::is_lone_asleep(rb) {
            return false;
        }
        rb.user_data &= !LONE_ASLEEP;
        rb.set_enabled(true);
        rb.wake_up(true);
        let pose = *rb.position();
        self.drop_stand_in(h);
        // Still only once it has held still again, from where it woke; going nowhere yet.
        self.anchors.insert(h, Anchor::at(pose, self.steps));
        self.lone_asleep -= 1;
        self.seen.woken += 1;
        true
    }

    /// Whether the body has held still long enough to sleep (D-49).
    fn is_still(&self, h: RigidBodyHandle) -> bool {
        self.anchors.get(&h).is_some_and(|a| self.steps - a.since >= STILL_STEPS || self.steps - a.wide_since >= SETTLE_STEPS)
    }

    /// After a step (D-49): each awake dynamic body whose centre left its still place by more
    /// than the still distance, or which turned from its still orientation by more than
    /// `STILL_TURN`, takes its new pose as the still one, from this step; the same for the wider
    /// test.
    fn lone_track(&mut self, sleep_speed: f64) {
        let still = sleep_speed;
        let Rapier { islands, bodies, anchors, steps, .. } = self;
        for h in islands.active_bodies() {
            let rb = &bodies[h];
            if !rb.is_dynamic() || Self::is_lone_asleep(rb) {
                continue;
            }
            let pose = *rb.position();
            let Some(a) = anchors.get_mut(&h) else {
                anchors.insert(h, Anchor::at(pose, *steps));
                continue;
            };
            let went = f((pose.translation - a.pose.translation).length()) > still;
            if went || f(pose.rotation.angle_between(a.pose.rotation)) > STILL_TURN {
                (a.pose, a.since) = (pose, *steps);
                if went {
                    a.moved = *steps;
                }
            }
            if f((pose.translation - a.wide.translation).length()) > SETTLE_REACH * still || f(pose.rotation.angle_between(a.wide.rotation)) > SETTLE_TURN {
                (a.wide, a.wide_since) = (pose, *steps);
            }
        }
    }

    fn drop_stand_in(&mut self, h: RigidBodyHandle) {
        if let Some(sh) = self.stand_ins.remove(&h) {
            let Rapier { bodies, islands, colliders, impulse_joints, multibody_joints, soft, .. } = self;
            // With its collider (the last argument), or the collider would stay as a static one.
            bodies.remove(sh, islands, colliders, impulse_joints, multibody_joints, soft, true);
        }
    }

    /// The body a collider belongs to, a stand-in's sleeper for a stand-in's collider.
    fn owner(&self, co: &Collider) -> Option<RigidBodyHandle> {
        let p = co.parent()?;
        let d = self.bodies.get(p)?.user_data;
        if d & STAND_IN != 0 { Some(RigidBodyHandle::from_raw_parts(d as u32, (d >> 32) as u32)) } else { Some(p) }
    }

    /// The body's collider's box now, if it has one.
    fn aabb(&self, h: RigidBodyHandle) -> Option<Aabb> {
        let c = *self.bodies.get(h)?.colliders().first()?;
        Some(self.colliders[c].compute_aabb())
    }

    /// Wakes the bodies sleeping on their own whose boxes meet one of `boxes` (D-49), in
    /// ascending handles so the order never depends on the tree's.
    fn lone_wake_in(&mut self, boxes: &[Aabb]) {
        if self.lone_asleep == 0 || boxes.is_empty() {
            return;
        }
        let mut touched = std::mem::take(&mut self.touched);
        touched.clear();
        {
            let q = self.broad.as_query_pipeline(self.narrow.query_dispatcher(), &self.bodies, &self.colliders, QueryFilter::default());
            for b in boxes {
                for (_, co) in q.intersect_aabb_conservative(*b) {
                    if let Some(p) = self.owner(co)
                        && self.bodies.get(p).is_some_and(Self::is_lone_asleep)
                    {
                        touched.push(p);
                    }
                }
            }
        }
        touched.sort_unstable_by_key(|h| h.into_raw_parts());
        touched.dedup();
        for &h in &touched {
            self.lone_wake(h);
        }
        self.touched = touched;
    }

    /// What rested on or against a body that goes, shrinks or is moved away may lose its support:
    /// the bodies sleeping on their own around its box wake (D-49).
    fn lone_wake_around(&mut self, h: RigidBodyHandle) {
        if self.lone_asleep == 0 {
            return;
        }
        if let Some(b) = self.aabb(h) {
            self.lone_wake_in(&[b.loosened(r(WAKE_MARGIN))]);
        }
    }

    /// Before a step (D-49): every body that really moves — a held one toward its target, an
    /// awake dynamic one whose farthest point is faster than `wake_speed` and has left its still
    /// place within the last tenth of a second — wakes the bodies
    /// sleeping on their own within reach of what it sweeps in the step, so they take part in
    /// the contact from its first step instead of meeting it as fixed bodies.
    fn lone_wake_near_movers(&mut self, wake_speed: f64) {
        if self.lone_asleep == 0 {
            return;
        }
        let mut swept = std::mem::take(&mut self.swept);
        swept.clear();
        for h in self.islands.active_bodies() {
            let rb = &self.bodies[h];
            if Self::is_lone_asleep(rb) {
                continue;
            }
            let Some(&c) = rb.colliders().first() else { continue };
            let co = &self.colliders[c];
            let travel = if rb.is_kinematic() {
                f((rb.next_position().translation - rb.position().translation).length())
            } else if rb.is_dynamic() {
                let speed = f(rb.linvel().length()) + f(rb.angvel().length()) * reach(&self.colliders, rb);
                // Fast, and going somewhere: a card vibrating in place wakes nothing.
                let going = self.anchors.get(&h).is_some_and(|a| a.moved != u64::MAX && self.steps - a.moved < MOVING_STEPS);
                if speed < wake_speed || !going {
                    continue;
                }
                speed * DT
            } else {
                continue;
            };
            if travel <= 0.0 {
                continue;
            }
            swept.push(co.compute_aabb().loosened(r(travel + WAKE_MARGIN)));
        }
        self.seen.movers = swept.len() as u32;
        self.lone_wake_in(&swept);
        self.swept = swept;
    }

    /// After a step (D-49): every awake dynamic body that has held still for half a second, whose
    /// awake partners in touch have too, sleeps on its own, in ascending handles.
    /// Still neighbours fall asleep together: a contact whose partner becomes fixed changes its
    /// balance (another effective mass, rapier's stiffer contacts against fixed bodies), and
    /// the card left awake on a sleeper would spring a little and start its wait again.
    fn lone_sleep_still(&mut self) {
        let mut still = std::mem::take(&mut self.touched);
        still.clear();
        'bodies: for h in self.islands.active_bodies() {
            let rb = &self.bodies[h];
            if !rb.is_dynamic() || Self::is_lone_asleep(rb) || !self.is_still(h) {
                continue;
            }
            for &c in rb.colliders() {
                for pair in self.narrow.contact_pairs_with(c) {
                    if !pair.has_any_active_contact() {
                        continue;
                    }
                    let other = if pair.collider1 == c { pair.collider2 } else { pair.collider1 };
                    // Static colliders, pinned cards and sleepers wait for nothing.
                    let Some(p) = self.colliders.get(other).and_then(|co| co.parent()) else { continue };
                    let o = &self.bodies[p];
                    if !o.is_fixed() && !Self::is_lone_asleep(o) && !(o.is_dynamic() && self.is_still(p)) {
                        continue 'bodies;
                    }
                }
            }
            still.push(h);
        }
        still.sort_unstable_by_key(|h| h.into_raw_parts());
        for &h in &still {
            self.lone_sleep(h);
        }
        self.touched = still;
    }
}

impl Engine {
    pub fn new(s: &EngineSettings) -> Engine {
        if s.planar() {
            let mut plane = Plane::new(DT, s.damping, s.sleep_speed);
            plane.set_iterations(s.iterations);
            return Engine::Planar(Box::new(Planar { plane, rows: Vec::new() }));
        }
        let params = IntegrationParameters { dt: r(DT), length_unit: r(LENGTH_UNIT), num_solver_iterations: s.iterations.max(1) as usize, ..IntegrationParameters::default() };
        Engine::Rapier(Box::new(Rapier {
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
            hooks: GroupFilter,
            origin: [0.0; 3],
            statics: BTreeMap::new(),
            friction: s.friction,
            lone: s.lone_sleep,
            lone_asleep: 0,
            stand_ins: rustc_hash::FxHashMap::default(),
            anchors: rustc_hash::FxHashMap::default(),
            steps: 0,
            seen: LoneSeen::default(),
            swept: Vec::new(),
            touched: Vec::new(),
        }))
    }

    /// Sets, replaces or (with `None`) removes a static collider. Only rapier runs them: the
    /// planar engine serves flat workspaces, which have no rooms, models or terrain.
    pub fn set_static(&mut self, id: StaticId, shape: Option<&StaticShape>) {
        let Engine::Rapier(e) = self else { return };
        if let Some(h) = e.statics.remove(&id) {
            let Rapier { colliders, islands, bodies, soft, .. } = &mut **e;
            colliders.remove(h, islands, bodies, soft, true);
        }
        if let Some(c) = shape.and_then(|s| e.static_collider(s)) {
            let h = e.colliders.insert(c);
            e.statics.insert(id, h);
        }
    }

    /// Static colliders the engine runs.
    pub fn static_count(&self) -> usize {
        match self {
            Engine::Rapier(e) => e.statics.len(),
            Engine::Planar(_) => 0,
        }
    }

    pub fn is_planar(&self) -> bool {
        matches!(self, Engine::Planar(_))
    }

    /// A new body. `frozen`: a batch's obstacle — never moved by the batch's cards.
    #[allow(clippy::too_many_arguments, reason = "one body's whole description")]
    pub fn insert(&mut self, s: &EngineSettings, row: Row, motion: Motion, pose: &Pose, half: V2, group: Option<GroupId>, frozen: bool) -> BodyHandle {
        match self {
            Engine::Planar(p) => {
                let kind = match (motion, frozen) {
                    (_, true) | (Motion::Fixed, _) => plane::Kind::Fixed,
                    (Motion::Dynamic, false) => plane::Kind::Dynamic,
                    (Motion::Kinematic, false) => plane::Kind::Kinematic,
                };
                let h = p.plane.insert([pose.pos[0], pose.pos[1]], half, kind, group.map_or(0, |g| g + 1), frozen);
                let slot = h.slot as usize;
                if p.rows.len() <= slot {
                    p.rows.resize(slot + 1, 0);
                }
                p.rows[slot] = row;
                BodyHandle { slot: h.slot, generation: h.generation }
            }
            Engine::Rapier(e) => {
                if LOCAL_FRAME && e.bodies.is_empty() {
                    // Centred where the world's first body appears, on a whole multiple of 1,024
                    // units so the shift itself is exact.
                    e.origin = pose.pos.map(|v| (v / 1_024.0).round() * 1_024.0);
                }
                let builder = match motion {
                    Motion::Dynamic => RigidBodyBuilder::dynamic(),
                    Motion::Fixed => RigidBodyBuilder::fixed(),
                    Motion::Kinematic => RigidBodyBuilder::kinematic_position_based(),
                };
                let rb = builder
                    .pose(e.to_engine(pose))
                    .linear_damping(r(s.damping))
                    .angular_damping(r(s.damping))
                    .locked_axes(s.locks())
                    .user_data(row as u128)
                    .dominance_group(if frozen { OBSTACLE_DOMINANCE } else { 0 })
                    .sleeping(frozen)
                    .build();
                let h = e.bodies.insert(rb);
                let act = e.bodies[h].activation_mut();
                act.normalized_linear_threshold = r(s.sleep_speed / LENGTH_UNIT);
                if e.lone {
                    // Rapier never puts a whole island to sleep: each body sleeps on its own
                    // once still for the usual time (D-49).
                    act.time_until_sleep = Real::MAX;
                }
                let co = ColliderBuilder::cuboid(r(half[0]), r(half[1]), r(s.depth_half(half)))
                    .density(1.0)
                    .friction(r(e.friction))
                    .restitution(0.0)
                    .user_data(collider_data(row, group))
                    .active_hooks(if group.is_some() { ActiveHooks::FILTER_CONTACT_PAIRS } else { ActiveHooks::empty() })
                    .build();
                let Rapier { colliders, bodies, .. } = &mut **e;
                colliders.insert_with_parent(co, h, bodies);
                let (slot, generation) = h.into_raw_parts();
                BodyHandle { slot, generation }
            }
        }
    }

    pub fn remove(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.remove(plane::Handle { slot: h.slot, generation: h.generation }),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                let asleep = e.bodies.get_mut(rh).is_some_and(|rb| {
                    let was = Rapier::is_lone_asleep(rb);
                    rb.user_data &= !LONE_ASLEEP;
                    was
                });
                // What rested on it wakes; then its stand-in goes with it.
                e.anchors.remove(&rh);
                e.lone_wake_around(rh);
                if asleep {
                    e.lone_asleep -= 1;
                    e.drop_stand_in(rh);
                }
                let Rapier { bodies, islands, colliders, impulse_joints, multibody_joints, soft, .. } = &mut **e;
                bodies.remove(rh, islands, colliders, impulse_joints, multibody_joints, soft, true);
            }
        }
    }

    #[inline]
    fn ph(h: BodyHandle) -> plane::Handle {
        plane::Handle { slot: h.slot, generation: h.generation }
    }

    /// A body's centre in world units.
    pub fn translation(&self, h: BodyHandle) -> [f64; 3] {
        match self {
            Engine::Planar(p) => {
                let x = p.plane.position(Self::ph(h));
                [x[0], x[1], 0.0]
            }
            Engine::Rapier(e) => {
                let t = e.bodies[Rapier::h(h)].translation();
                [f(t.x) + e.origin[0], f(t.y) + e.origin[1], f(t.z) + e.origin[2]]
            }
        }
    }

    pub fn pose(&self, h: BodyHandle, scale: f64) -> Pose {
        match self {
            Engine::Planar(_) => Pose { pos: self.translation(h), rot: Pose::IDENTITY_ROT, scale: scale as f32 },
            Engine::Rapier(e) => {
                let p = e.bodies[Rapier::h(h)].position();
                let t = p.translation;
                let q = p.rotation.to_array();
                Pose {
                    pos: [f(t.x) + e.origin[0], f(t.y) + e.origin[1], f(t.z) + e.origin[2]],
                    rot: [f(q[0]) as f32, f(q[1]) as f32, f(q[2]) as f32, f(q[3]) as f32],
                    scale: scale as f32,
                }
            }
        }
    }

    /// Velocity; zero for a sleeping or fixed body.
    pub fn vel(&self, h: BodyHandle) -> Vel {
        match self {
            Engine::Planar(p) => {
                let v = p.plane.velocity(Self::ph(h));
                Vel { lin: [v[0] as f32, v[1] as f32, 0.0], ang: [0.0; 3] }
            }
            Engine::Rapier(e) => {
                let rb = &e.bodies[Rapier::h(h)];
                if rb.is_sleeping() || rb.is_fixed() || Rapier::is_lone_asleep(rb) {
                    return Vel::default();
                }
                let (l, a) = (rb.linvel(), rb.angvel());
                Vel { lin: [f(l.x) as f32, f(l.y) as f32, f(l.z) as f32], ang: [f(a.x) as f32, f(a.y) as f32, f(a.z) as f32] }
            }
        }
    }

    pub fn is_sleeping(&self, h: BodyHandle) -> bool {
        match self {
            Engine::Planar(p) => p.plane.is_sleeping(Self::ph(h)),
            Engine::Rapier(e) => {
                let rb = &e.bodies[Rapier::h(h)];
                rb.is_sleeping() || Rapier::is_lone_asleep(rb)
            }
        }
    }

    /// The collider's half-sizes in the plane.
    pub fn half(&self, h: BodyHandle) -> V2 {
        match self {
            Engine::Planar(p) => p.plane.half(Self::ph(h)),
            Engine::Rapier(e) => {
                let rb = &e.bodies[Rapier::h(h)];
                let c = rb.colliders().first().and_then(|c| e.colliders[*c].shape().as_cuboid().map(|c| c.half_extents));
                c.map_or([0.0, 0.0], |h| [f(h.x), f(h.y)])
            }
        }
    }

    /// Places the body; zero velocity is the caller's to set.
    pub fn set_pose(&mut self, h: BodyHandle, pose: &Pose, wake: bool) {
        match self {
            Engine::Planar(p) => p.plane.set_position(Self::ph(h), [pose.pos[0], pose.pos[1]], wake),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                if wake && e.lone {
                    // What rested on it where it was may fall.
                    e.lone_wake_around(rh);
                    e.lone_wake(rh);
                }
                let at = e.to_engine(pose);
                e.bodies[rh].set_position(at, wake);
                // A sleeper placed without waking: its stand-in goes with it.
                if let Some(&sh) = e.stand_ins.get(&rh) {
                    e.bodies[sh].set_position(at, false);
                }
            }
        }
    }

    pub fn set_linvel(&mut self, h: BodyHandle, v: [f64; 3], wake: bool) {
        match self {
            Engine::Planar(p) => p.plane.set_velocity(Self::ph(h), [v[0], v[1]], wake),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                if wake {
                    e.lone_wake(rh);
                }
                e.bodies[rh].set_linvel(Vector::new(r(v[0]), r(v[1]), r(v[2])), wake);
            }
        }
    }

    pub fn stop_turning(&mut self, h: BodyHandle) {
        if let Engine::Rapier(e) = self {
            let rb = &mut e.bodies[Rapier::h(h)];
            if !Rapier::is_lone_asleep(rb) {
                rb.set_angvel(Vector::ZERO, true);
            }
        }
    }

    pub fn set_motion(&mut self, h: BodyHandle, m: Motion) {
        match self {
            Engine::Planar(p) => p.plane.set_kind(
                Self::ph(h),
                match m {
                    Motion::Dynamic => plane::Kind::Dynamic,
                    Motion::Fixed => plane::Kind::Fixed,
                    Motion::Kinematic => plane::Kind::Kinematic,
                },
            ),
            Engine::Rapier(e) => {
                let ty = match m {
                    Motion::Dynamic => RigidBodyType::Dynamic,
                    Motion::Fixed => RigidBodyType::Fixed,
                    Motion::Kinematic => RigidBodyType::KinematicPositionBased,
                };
                let rh = Rapier::h(h);
                // Sleeping on its own is a dynamic body's rest, not a motion of its own.
                e.lone_wake(rh);
                e.bodies[rh].set_body_type(ty, true);
            }
        }
    }

    /// A kinematic body's position at the end of the next step.
    pub fn set_target(&mut self, h: BodyHandle, p: [f64; 3]) {
        match self {
            Engine::Planar(pl) => pl.plane.set_target(Self::ph(h), [p[0], p[1]]),
            Engine::Rapier(e) => {
                let at = e.point(p);
                e.bodies[Rapier::h(h)].set_next_kinematic_translation(at);
            }
        }
    }

    /// Adds an acceleration (applied as mass × acceleration). Without `wake`, a sleeping body
    /// ignores it.
    pub fn add_acc(&mut self, h: BodyHandle, a: V2, wake: bool) {
        match self {
            Engine::Planar(p) => {
                let m = p.plane.mass(Self::ph(h));
                p.plane.add_force(Self::ph(h), [a[0] * m, a[1] * m], wake);
            }
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                if wake {
                    e.lone_wake(rh);
                }
                let rb = &mut e.bodies[rh];
                let m = f(rb.mass());
                rb.add_force(Vector::new(r(a[0] * m), r(a[1] * m), 0.0), wake);
            }
        }
    }

    pub fn reset_force(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.reset_force(Self::ph(h)),
            Engine::Rapier(e) => {
                if let Some(rb) = e.bodies.get_mut(Rapier::h(h)) {
                    rb.reset_forces(false);
                }
            }
        }
    }

    /// Wakes the body (rapier: its whole island).
    pub fn wake(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.wake(Self::ph(h)),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                e.lone_wake(rh);
                let Rapier { islands, bodies, .. } = &mut **e;
                islands.wake_up(bodies, rh, true);
            }
        }
    }

    /// Puts a dynamic body to rest; it sleeps at the next step.
    pub fn sleep(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.sleep(Self::ph(h)),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                if e.lone {
                    e.lone_sleep(rh);
                } else {
                    e.bodies[rh].sleep();
                }
            }
        }
    }

    pub fn set_half(&mut self, s: &EngineSettings, h: BodyHandle, half: V2) {
        match self {
            Engine::Planar(p) => p.plane.set_half(Self::ph(h), half),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                let Some(&c) = e.bodies[rh].colliders().first() else { return };
                let grew = e.colliders[c].shape().as_cuboid().is_some_and(|b| half[0] > f(b.half_extents.x) || half[1] > f(b.half_extents.y));
                let shape = SharedShape::cuboid(r(half[0]), r(half[1]), r(s.depth_half(half)));
                let before = e.colliders[c].compute_aabb();
                if e.lone {
                    // What it rested against where it shrank, and what it grows into (D-49).
                    let after = shape.compute_aabb(e.colliders[c].position());
                    e.lone_wake_in(&[before.loosened(r(WAKE_MARGIN)), after.loosened(r(WAKE_MARGIN))]);
                    e.lone_wake(rh);
                }
                // A new collider with the new shape, not the old one reshaped: rapier kept the
                // contacts of a reshaped collider's pairs as they were, so a box that grew into a
                // card never pushed it (D-50).
                let (friction, data, hooks) = {
                    let o = &e.colliders[c];
                    (o.friction(), o.user_data, o.active_hooks())
                };
                let Rapier { islands, bodies, colliders, soft, .. } = &mut **e;
                colliders.remove(c, islands, bodies, soft, false);
                let fresh = ColliderBuilder::new(shape).density(1.0).friction(friction).restitution(0.0).user_data(data).active_hooks(hooks).build();
                let c = colliders.insert_with_parent(fresh, rh, bodies);
                islands.wake_up(bodies, rh, true);
                if grew {
                    // A box that grows pushes what it meets: the sleeping bodies it now touches
                    // wake (a fixed body's new shape wakes nothing by itself: D-40).
                    let reach = colliders[c].compute_aabb().loosened(r(1.0));
                    let touched: Vec<RigidBodyHandle> = bodies
                        .iter()
                        .filter(|(bh, b)| *bh != rh && b.is_sleeping() && b.colliders().first().is_some_and(|o| colliders[*o].compute_aabb().intersects(&reach)))
                        .map(|(bh, _)| bh)
                        .collect();
                    for bh in touched {
                        islands.wake_up(bodies, bh, true);
                    }
                }
            }
        }
    }

    /// Damping added to the world's for this body, per second (DECISIONS.md D-41). Does not wake
    /// it.
    pub fn set_extra_damping(&mut self, s: &EngineSettings, h: BodyHandle, extra: f64) {
        match self {
            Engine::Planar(p) => p.plane.set_extra_damping(Self::ph(h), extra),
            Engine::Rapier(e) => e.bodies[Rapier::h(h)].set_linear_damping(r(s.damping + extra.max(0.0))),
        }
    }

    pub fn set_group(&mut self, h: BodyHandle, row: Row, group: Option<GroupId>) {
        match self {
            Engine::Planar(p) => p.plane.set_group(Self::ph(h), group.map_or(0, |g| g + 1)),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                if let Some(&c) = e.bodies[rh].colliders().first() {
                    let co = &mut e.colliders[c];
                    co.user_data = collider_data(row, group);
                    co.set_active_hooks(if group.is_some() { ActiveHooks::FILTER_CONTACT_PAIRS } else { ActiveHooks::empty() });
                }
                e.lone_wake(rh);
                let Rapier { islands, bodies, .. } = &mut **e;
                islands.wake_up(bodies, rh, true);
            }
        }
    }

    /// Applies changed settings to every body. Changing between flat and spatial, or the
    /// rotation switch, rebuilds the engine instead (the world does it).
    pub fn apply_settings(&mut self, old: &EngineSettings, s: &EngineSettings, handles: &[BodyHandle]) {
        match self {
            Engine::Planar(p) => {
                p.plane.set_damping(s.damping);
                p.plane.set_sleep_speed(s.sleep_speed);
                p.plane.set_iterations(s.iterations);
            }
            Engine::Rapier(e) => {
                e.params.num_solver_iterations = s.iterations.max(1) as usize;
                let damp = old.damping != s.damping;
                let sleep = old.sleep_speed != s.sleep_speed;
                if damp || sleep {
                    for &h in handles {
                        let rb = &mut e.bodies[Rapier::h(h)];
                        if damp {
                            rb.set_linear_damping(r(s.damping));
                            rb.set_angular_damping(r(s.damping));
                        }
                        if sleep {
                            rb.activation_mut().normalized_linear_threshold = r(s.sleep_speed / LENGTH_UNIT);
                        }
                    }
                }
            }
        }
    }

    /// The bodies that move this step (awake dynamic and kinematic), with their rows, unordered.
    pub fn active(&self, out: &mut Vec<(Row, BodyHandle)>) {
        out.clear();
        match self {
            Engine::Planar(p) => {
                for slot in p.plane.awake_slots() {
                    let h = p.plane.handle_of(slot);
                    out.push((p.rows[slot as usize], BodyHandle { slot: h.slot, generation: h.generation }));
                }
            }
            Engine::Rapier(e) => {
                for h in e.islands.active_bodies() {
                    let rb = &e.bodies[h];
                    // A body put to sleep on its own leaves rapier's active set at its next step.
                    if Rapier::is_lone_asleep(rb) {
                        continue;
                    }
                    let (slot, generation) = h.into_raw_parts();
                    out.push((rb.user_data as Row, BodyHandle { slot, generation }));
                }
            }
        }
    }

    pub fn num_active(&self) -> usize {
        match self {
            Engine::Planar(p) => p.plane.num_awake(),
            Engine::Rapier(e) if e.lone_asleep > 0 => e.islands.active_bodies().filter(|h| !Rapier::is_lone_asleep(&e.bodies[*h])).count(),
            Engine::Rapier(e) => e.islands.num_active_bodies(),
        }
    }

    /// Bodies sleeping on their own (D-49; the planar engine: none).
    pub fn lone_asleep(&self) -> usize {
        match self {
            Engine::Planar(_) => 0,
            Engine::Rapier(e) => e.lone_asleep,
        }
    }

    /// What lone sleep did in the last step (D-49; the planar engine: none).
    pub fn lone_seen(&self) -> Option<LoneSeen> {
        match self {
            Engine::Planar(_) => None,
            Engine::Rapier(e) => e.lone.then_some(e.seen),
        }
    }

    /// Contact pairs with at least one active contact (O(pairs): for measurements).
    pub fn contact_count(&self) -> usize {
        match self {
            Engine::Planar(p) => p.plane.contact_count(),
            Engine::Rapier(e) => e.narrow.contact_pairs().filter(|p| p.has_any_active_contact()).count(),
        }
    }

    /// What the planar engine's last step saw (rapier: none).
    pub fn seen(&self) -> Option<crate::plane::Seen> {
        match self {
            Engine::Planar(p) => Some(p.plane.seen()),
            Engine::Rapier(_) => None,
        }
    }

    /// The body's deepest overlap with a partner at the end of the last step, units; 0 when
    /// none goes beyond the planar engine's slop. Rapier: the deepest penetration among its
    /// collider's contact manifolds (D-43 on both engines, D-47).
    pub fn overlap(&self, h: BodyHandle) -> f64 {
        match self {
            Engine::Planar(p) => p.plane.overlap(Self::ph(h)),
            Engine::Rapier(e) => {
                let Some(rb) = e.bodies.get(Rapier::h(h)) else { return 0.0 };
                let Some(&c) = rb.colliders().first() else { return 0.0 };
                let deepest = e.narrow.contact_pairs_with(c).filter_map(|pair| pair.find_deepest_contact()).fold(0.0f64, |d, (_, contact)| d.max(-f(contact.dist)));
                if deepest > plane::SLOP { deepest } else { 0.0 }
            }
        }
    }

    /// The planar engine's broad phase: pairs listed and times built (rapier: none).
    pub fn broad_phase(&self) -> Option<(usize, u64)> {
        match self {
            Engine::Planar(p) => Some(p.plane.broad_phase()),
            Engine::Rapier(_) => None,
        }
    }

    pub fn step(&mut self, s: &EngineSettings) {
        match self {
            Engine::Planar(p) => p.plane.step(),
            Engine::Rapier(e) => {
                let t0 = std::time::Instant::now();
                if e.lone {
                    e.seen.movers = 0;
                    e.lone_wake_near_movers(s.wake_speed);
                }
                let t1 = std::time::Instant::now();
                let g = Vector::new(r(s.gravity[0]), r(s.gravity[1]), r(s.gravity[2]));
                let Rapier { params, pipeline, islands, broad, narrow, bodies, colliders, impulse_joints, multibody_joints, soft, ccd, hooks, .. } = &mut **e;
                pipeline.step(g, params, islands, broad, narrow, bodies, colliders, impulse_joints, multibody_joints, soft, ccd, &*hooks, &());
                if e.lone {
                    let t2 = std::time::Instant::now();
                    e.steps += 1;
                    e.lone_track(s.sleep_speed);
                    e.lone_sleep_still();
                    e.seen.asleep = e.lone_asleep as u32;
                    e.seen.wake_ns = (t1 - t0).as_nanos() as u64;
                    e.seen.sleep_ns = (std::time::Instant::now() - t2).as_nanos() as u64;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> EngineSettings {
        EngineSettings { spatial: false, rotation: false, slab: 16.0, damping: 4.0, sleep_speed: 2.0, iterations: 4, gravity: [0.0; 3], friction: FRICTION, lone_sleep: false, wake_speed: LONE_WAKE_SPEED }
    }

    #[test]
    fn pose_round_trip() {
        let s = settings();
        let mut e = Engine::new(&EngineSettings { rotation: true, ..s });
        let p = Pose { pos: [1.5, -2.25, 0.0], rot: [0.0, 0.0, 0.38268343, 0.9238795], scale: 0.5 };
        let h = e.insert(&EngineSettings { rotation: true, ..s }, 1, Motion::Dynamic, &p, [10.0, 10.0], None, false);
        let q = e.pose(h, 0.5);
        assert_eq!(q.pos, p.pos);
        for k in 0..4 {
            assert!((q.rot[k] - p.rot[k]).abs() < 1e-6);
        }
    }
}
