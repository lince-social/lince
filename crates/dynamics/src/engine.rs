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
    CCDSolver, ImpulseJointSet, IntegrationParameters, IslandManager, LockedAxes, MultibodyJointSet, RigidBodyBuilder, RigidBodyHandle, RigidBodySet,
    RigidBodyType, SoftBodySet,
};
use rp::geometry::{BroadPhaseBvh, Collider, ColliderBuilder, ColliderHandle, ColliderSet, NarrowPhase, SharedShape, SolverFlags};
use rp::parry::bounding_volume::BoundingVolume;
use rp::parry::utils::Array2;
use rp::math::{Pose as RPose, Real, Rotation, Vector};
use rp::pipeline::{ActiveHooks, PairFilterContext, PhysicsHooks, PhysicsPipeline};

/// Rapier scales its tolerances for objects about this many units across (cards are hundreds).
const LENGTH_UNIT: f64 = 100.0;
/// Single precision works in a frame centred near the world's bodies.
const LOCAL_FRAME: bool = cfg!(feature = "f32");
const OBSTACLE_DOMINANCE: i8 = 100;
const FRICTION: f64 = 0.3;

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
                (SharedShape::trimesh(v, triangles.to_vec()).ok()?, Pose { scale: 1.0, ..*pose })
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
                (SharedShape::heightfield(Array2::new(nr, nc, data), Vector::new(r(sx), r(1.0), r(sy))), Pose { pos: [origin[0] + sx * 0.5, origin[1] + sy * 0.5, origin[2]], rot: [q, 0.0, 0.0, q], scale: 1.0 })
            }
        };
        Some(ColliderBuilder::new(built).position(self.to_engine(&pose)).friction(r(FRICTION)).restitution(0.0).user_data(u128::from(u32::MAX)).build())
    }

    fn to_engine(&self, p: &Pose) -> RPose {
        let q = Rotation::from_xyzw(r(p.rot[0] as f64), r(p.rot[1] as f64), r(p.rot[2] as f64), r(p.rot[3] as f64));
        let l = f(q.length());
        let q = if l.is_finite() && l > 1e-9 { q / r(l) } else { Rotation::IDENTITY };
        RPose::from_parts(self.point(p.pos), q)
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
                e.bodies[h].activation_mut().normalized_linear_threshold = r(s.sleep_speed / LENGTH_UNIT);
                let co = ColliderBuilder::cuboid(r(half[0]), r(half[1]), r(s.depth_half(half)))
                    .density(1.0)
                    .friction(r(FRICTION))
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
                let Rapier { bodies, islands, colliders, impulse_joints, multibody_joints, soft, .. } = &mut **e;
                bodies.remove(Rapier::h(h), islands, colliders, impulse_joints, multibody_joints, soft, true);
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
                if rb.is_sleeping() || rb.is_fixed() {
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
            Engine::Rapier(e) => e.bodies[Rapier::h(h)].is_sleeping(),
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
                let at = e.to_engine(pose);
                e.bodies[Rapier::h(h)].set_position(at, wake);
            }
        }
    }

    pub fn set_linvel(&mut self, h: BodyHandle, v: [f64; 3], wake: bool) {
        match self {
            Engine::Planar(p) => p.plane.set_velocity(Self::ph(h), [v[0], v[1]], wake),
            Engine::Rapier(e) => e.bodies[Rapier::h(h)].set_linvel(Vector::new(r(v[0]), r(v[1]), r(v[2])), wake),
        }
    }

    pub fn stop_turning(&mut self, h: BodyHandle) {
        if let Engine::Rapier(e) = self {
            e.bodies[Rapier::h(h)].set_angvel(Vector::ZERO, true);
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
                e.bodies[Rapier::h(h)].set_body_type(ty, true);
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
                let rb = &mut e.bodies[Rapier::h(h)];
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
                let Rapier { islands, bodies, .. } = &mut **e;
                islands.wake_up(bodies, Rapier::h(h), true);
            }
        }
    }

    /// Puts a dynamic body to rest; it sleeps at the next step.
    pub fn sleep(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.sleep(Self::ph(h)),
            Engine::Rapier(e) => e.bodies[Rapier::h(h)].sleep(),
        }
    }

    pub fn set_half(&mut self, s: &EngineSettings, h: BodyHandle, half: V2) {
        match self {
            Engine::Planar(p) => p.plane.set_half(Self::ph(h), half),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                let Some(&c) = e.bodies[rh].colliders().first() else { return };
                let grew = e.colliders[c].shape().as_cuboid().is_some_and(|b| half[0] > f(b.half_extents.x) || half[1] > f(b.half_extents.y));
                e.colliders[c].set_shape(SharedShape::cuboid(r(half[0]), r(half[1]), r(s.depth_half(half))));
                let Rapier { islands, bodies, colliders, .. } = &mut **e;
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
                    let (slot, generation) = h.into_raw_parts();
                    out.push((e.bodies[h].user_data as Row, BodyHandle { slot, generation }));
                }
            }
        }
    }

    pub fn num_active(&self) -> usize {
        match self {
            Engine::Planar(p) => p.plane.num_awake(),
            Engine::Rapier(e) => e.islands.num_active_bodies(),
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
                let g = Vector::new(r(s.gravity[0]), r(s.gravity[1]), r(s.gravity[2]));
                let Rapier { params, pipeline, islands, broad, narrow, bodies, colliders, impulse_joints, multibody_joints, soft, ccd, hooks, .. } = &mut **e;
                pipeline.step(g, params, islands, broad, narrow, bodies, colliders, impulse_joints, multibody_joints, soft, ccd, &*hooks, &());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> EngineSettings {
        EngineSettings { spatial: false, rotation: false, slab: 16.0, damping: 4.0, sleep_speed: 2.0, iterations: 4, gravity: [0.0; 3] }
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
