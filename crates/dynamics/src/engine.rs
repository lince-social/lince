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
    CCDSolver, ImpulseJointSet, IntegrationParameters, IslandManager, LockedAxes,
    MultibodyJointSet, RigidBody, RigidBodyBuilder, RigidBodyHandle, RigidBodySet, RigidBodyType,
    SoftBodySet,
};
use rp::geometry::{
    Aabb, BroadPhaseBvh, Collider, ColliderBuilder, ColliderHandle, ColliderSet, HeightFieldFlags,
    NarrowPhase, SharedShape, SolverFlags, TriMeshFlags,
};
use rp::math::{Pose as RPose, Real, Rotation, Vector};
use rp::parry::bounding_volume::BoundingVolume;
use rp::parry::shape::ShapeType;
use rp::parry::utils::Array2;
use rp::pipeline::{ActiveHooks, PairFilterContext, PhysicsHooks, PhysicsPipeline, QueryFilter};

const LENGTH_UNIT: f64 = 100.0;
const LOCAL_FRAME: bool = cfg!(feature = "f32");
const OBSTACLE_DOMINANCE: i8 = 100;
pub const FRICTION: f64 = 0.3;
pub const FLAT_FRICTION: f64 = 0.5;
const LONE_ASLEEP: u128 = 1 << 64;
const STAND_IN: u128 = 1 << 127;
const WAKE_MARGIN: f64 = 1.0;
pub const LONE_WAKE_SPEED: f64 = 25.0;
pub const STILL_STEPS: u64 = 30;
const STILL_TURN: f64 = 0.052;
pub const SETTLE_STEPS: u64 = 240;
const SETTLE_REACH: f64 = 4.0;
const SETTLE_TURN: f64 = 0.26;
const MOVING_STEPS: u64 = 12;

pub const MOVER_REACH: f64 = 8.0;
pub const CORRECTIVE_SPEED: f64 = 300.0;
pub const CONTACT_HZ: f64 = 30.0;
pub const SPATIAL_CONTACT_HZ: f64 = 60.0;
pub const STATIC_HZ: f64 = 60.0;
pub const GRID_TOLERANCE: f64 = 2.0;
const GROUND_REACH: f64 = 1.0e10;
const GROUND_DEPTH: f64 = 1_000.0;
const FLOOR_GAP: f64 = 2.0;
const CATCH_RAY: f64 = 1.0e7;

#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoneSeen {
    pub movers: u32,
    pub woken: u64,
    pub slept: u64,
    pub asleep: u32,
    pub wake_ns: u64,
    pub sleep_ns: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContactWork {
    pub pairs: usize,
    pub tests: usize,
    pub touching: usize,
    pub points: usize,
}

#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Phases {
    pub step: f64,
    pub user_changes: f64,
    pub broad: f64,
    pub narrow: f64,
    pub islands: f64,
    pub constraints: f64,
    pub solver: f64,
    pub update: f64,
    pub ccd: f64,
    pub manifolds: usize,
    pub points: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Census {
    pub cards: ContactWork,
    pub boxes: ContactWork,
    pub meshes: ContactWork,
    pub grids: ContactWork,
}

#[derive(Clone, Copy, Debug)]
struct Anchor {
    pose: RPose,
    since: u64,
    moved: u64,
    wide: RPose,
    wide_since: u64,
    goes_from: RPose,
}

impl Anchor {
    fn at(pose: RPose, step: u64) -> Anchor {
        Anchor {
            pose,
            since: step,
            moved: u64::MAX,
            wide: pose,
            wide_since: step,
            goes_from: pose,
        }
    }
}

fn reach(colliders: &ColliderSet, rb: &RigidBody) -> f64 {
    rb.colliders()
        .first()
        .and_then(|c| colliders[*c].shape().as_cuboid())
        .map_or(0.0, |b| f(b.half_extents.length()))
}

#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
#[inline]
fn r(x: f64) -> Real {
    x as Real
}

#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
#[inline]
fn f(x: Real) -> f64 {
    x as f64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyHandle {
    slot: u32,
    generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Dynamic,
    Fixed,
    Kinematic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineSettings {
    pub spatial: bool,
    pub rotation: bool,
    pub slab: f64,
    pub damping: f64,
    pub sleep_speed: f64,
    pub iterations: u8,
    pub gravity: [f64; 3],
    pub friction: f64,
    pub lone_sleep: bool,
    pub wake_speed: f64,
    pub grid_tolerance: f64,
    pub ground: bool,
    pub mover_reach: f64,
    pub corrective_speed: f64,
    pub still_steps: u64,
    pub sleep_under_load: bool,
    pub contact_hz: f64,
    pub ccd: bool,
    pub static_hz: f64,
    pub settle_steps: u64,
}

impl EngineSettings {
    pub fn planar(&self) -> bool {
        cfg!(feature = "plane") && !self.spatial && !self.rotation
    }

    pub(crate) fn depth_half(&self, half: V2) -> f64 {
        if self.spatial {
            self.slab * 0.5
        } else {
            half[0].max(half[1]) + 1.0
        }
    }

    fn locks(&self) -> LockedAxes {
        if self.spatial {
            return LockedAxes::empty();
        }
        let mut l = LockedAxes::TRANSLATION_LOCKED_Z
            | LockedAxes::ROTATION_LOCKED_X
            | LockedAxes::ROTATION_LOCKED_Y;
        if !self.rotation {
            l |= LockedAxes::ROTATION_LOCKED_Z;
        }
        l
    }
}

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
    origin: [f64; 3],
    statics: BTreeMap<StaticId, ColliderHandle>,
    friction: f64,
    lone: bool,
    lone_asleep: usize,
    stand_ins: rustc_hash::FxHashMap<RigidBodyHandle, RigidBodyHandle>,
    anchors: rustc_hash::FxHashMap<RigidBodyHandle, Anchor>,
    steps: u64,
    #[cfg(feature = "measure")]
    seen: LoneSeen,
    swept: Vec<Aabb>,
    touched: Vec<RigidBodyHandle>,
    grid_tolerance: f64,
    ground: bool,
    ground_boxes: Vec<ColliderHandle>,
    footprints: BTreeMap<StaticId, [f64; 4]>,
    ground_stale: bool,
    lows: BTreeMap<StaticId, f64>,
    lifted: u64,
    still_steps: u64,
    under_load: bool,
    settle_steps: u64,
    up: Vector,
}

pub struct Planar {
    plane: Plane,
    rows: Vec<Row>,
}

pub enum Engine {
    Rapier(Box<Rapier>),
    Planar(Box<Planar>),
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Engine::Rapier(_) => {
                if LOCAL_FRAME {
                    "Engine::Rapier(f32)"
                } else {
                    "Engine::Rapier(f64)"
                }
            }
            Engine::Planar(_) => "Engine::Planar",
        })
    }
}

impl Rapier {
    fn h(b: BodyHandle) -> RigidBodyHandle {
        RigidBodyHandle::from_raw_parts(b.slot, b.generation)
    }

    fn point(&self, p: [f64; 3]) -> Vector {
        Vector::new(
            r(p[0] - self.origin[0]),
            r(p[1] - self.origin[1]),
            r(p[2] - self.origin[2]),
        )
    }

    fn static_collider(&self, shape: &StaticShape) -> Option<Collider> {
        if !shape.is_valid() {
            return None;
        }
        let (built, pose) = match shape {
            StaticShape::Box { centre, rot, half } => (
                SharedShape::cuboid(
                    r(f64::from(half[0])),
                    r(f64::from(half[1])),
                    r(f64::from(half[2])),
                ),
                Pose {
                    pos: *centre,
                    rot: *rot,
                    scale: 1.0,
                },
            ),
            StaticShape::Mesh {
                pose,
                vertices,
                triangles,
            } => {
                let s = f64::from(pose.scale);
                let v: Vec<Vector> = vertices
                    .iter()
                    .map(|p| {
                        Vector::new(
                            r(f64::from(p[0]) * s),
                            r(f64::from(p[1]) * s),
                            r(f64::from(p[2]) * s),
                        )
                    })
                    .collect();
                (
                    SharedShape::trimesh_with_flags(
                        v,
                        triangles.to_vec(),
                        TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED,
                    )
                    .ok()?,
                    Pose {
                        scale: 1.0,
                        ..*pose
                    },
                )
            }
            StaticShape::Heights {
                origin,
                step,
                columns,
                rows,
                heights,
            } => {
                let (nc0, nr0) = (*columns as usize, *rows as usize);
                let s = grid_stride(nc0, nr0, heights, self.grid_tolerance);
                let (nc, nr) = ((nc0 - 1) / s + 1, (nr0 - 1) / s + 1);
                let mut data: Vec<Real> = vec![r(0.0); nc * nr];
                for i in 0..nr {
                    for c in 0..nc {
                        data[i + c * nr] = r(f64::from(heights[(nr - 1 - i) * s * nc0 + c * s]));
                    }
                }
                let step = step * s as f64;
                let (sx, sy) = (step * (nc - 1) as f64, step * (nr - 1) as f64);
                let q = std::f32::consts::FRAC_1_SQRT_2;
                (
                    SharedShape::heightfield_with_flags(
                        Array2::new(nr, nc, data),
                        Vector::new(r(sx), r(1.0), r(sy)),
                        HeightFieldFlags::FIX_INTERNAL_EDGES,
                    ),
                    Pose {
                        pos: [origin[0] + sx * 0.5, origin[1] + sy * 0.5, origin[2]],
                        rot: [q, 0.0, 0.0, q],
                        scale: 1.0,
                    },
                )
            }
        };
        Some(
            ColliderBuilder::new(built)
                .position(self.to_engine(&pose))
                .friction(r(self.friction))
                .restitution(0.0)
                .user_data(u128::from(u32::MAX))
                .build(),
        )
    }

    fn rebuild_ground(&mut self) {
        {
            let Rapier {
                colliders,
                islands,
                bodies,
                soft,
                ground_boxes,
                ..
            } = self;
            for h in ground_boxes.drain(..) {
                colliders.remove(h, islands, bodies, soft, true);
            }
        }
        if !self.ground {
            return;
        }
        let feet: Vec<[f64; 4]> = self.footprints.values().copied().collect();
        for rect in ground_rects(&feet, GROUND_REACH) {
            let pose = Pose {
                pos: [
                    (rect[0] + rect[2]) * 0.5,
                    (rect[1] + rect[3]) * 0.5,
                    -GROUND_DEPTH * 0.5,
                ],
                rot: Pose::IDENTITY_ROT,
                scale: 1.0,
            };
            let co = ColliderBuilder::cuboid(
                r((rect[2] - rect[0]) * 0.5),
                r((rect[3] - rect[1]) * 0.5),
                r(GROUND_DEPTH * 0.5),
            )
            .position(self.to_engine(&pose))
            .friction(r(self.friction))
            .restitution(0.0)
            .user_data(u128::from(u32::MAX))
            .build();
            let h = self.colliders.insert(co);
            self.ground_boxes.push(h);
        }
    }

    fn to_engine(&self, p: &Pose) -> RPose {
        let q = Rotation::from_xyzw(
            r(p.rot[0] as f64),
            r(p.rot[1] as f64),
            r(p.rot[2] as f64),
            r(p.rot[3] as f64),
        );
        let l = f(q.length());
        let q = if l.is_finite() && l > 1e-9 {
            q / r(l)
        } else {
            Rotation::IDENTITY
        };
        RPose::from_parts(self.point(p.pos), q)
    }

    fn is_lone_asleep(rb: &RigidBody) -> bool {
        rb.user_data & LONE_ASLEEP != 0
    }

    fn lone_sleep(&mut self, h: RigidBodyHandle) {
        let Some(rb) = self.bodies.get_mut(h) else {
            return;
        };
        if !rb.is_dynamic() || Self::is_lone_asleep(rb) {
            return;
        }
        let Some(&c) = rb.colliders().first() else {
            return;
        };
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
        let sb = RigidBodyBuilder::fixed()
            .pose(pose)
            .user_data(STAND_IN | (u128::from(raw_gen) << 32) | u128::from(raw_slot))
            .build();
        let sh = self.bodies.insert(sb);
        self.colliders
            .insert_with_parent(stand_co, sh, &mut self.bodies);
        self.stand_ins.insert(h, sh);
        self.anchors.remove(&h);
        self.lone_asleep += 1;
        #[cfg(feature = "measure")]
        {
            self.seen.slept += 1;
        }
    }

    fn lone_wake(&mut self, h: RigidBodyHandle) -> bool {
        let Some(rb) = self.bodies.get_mut(h) else {
            return false;
        };
        if !Self::is_lone_asleep(rb) {
            return false;
        }
        rb.user_data &= !LONE_ASLEEP;
        rb.set_enabled(true);
        rb.wake_up(true);
        let pose = *rb.position();
        self.drop_stand_in(h);
        self.anchors.insert(h, Anchor::at(pose, self.steps));
        self.lone_asleep -= 1;
        #[cfg(feature = "measure")]
        {
            self.seen.woken += 1;
        }
        true
    }

    fn is_still(&self, h: RigidBodyHandle) -> bool {
        self.anchors.get(&h).is_some_and(|a| {
            self.steps - a.since >= self.still_steps
                || self.steps - a.wide_since >= self.settle_steps
        })
    }

    fn lone_track(&mut self, sleep_speed: f64, mover_reach: f64) {
        let still = sleep_speed;
        let Rapier {
            islands,
            bodies,
            anchors,
            steps,
            ..
        } = self;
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
                if went && mover_reach <= still {
                    a.moved = *steps;
                }
            }
            if mover_reach > still
                && f((pose.translation - a.goes_from.translation).length()) > mover_reach
            {
                (a.goes_from, a.moved) = (pose, *steps);
            }
            if f((pose.translation - a.wide.translation).length()) > SETTLE_REACH * still
                || f(pose.rotation.angle_between(a.wide.rotation)) > SETTLE_TURN
            {
                (a.wide, a.wide_since) = (pose, *steps);
            }
        }
    }

    fn catch_fallen(&mut self, slab: f64) {
        if !self.ground {
            return;
        }
        let floor =
            self.lows.values().copied().fold(0.0f64, f64::min) - self.origin[2] - 2.0 * slab;
        let mut fallen = std::mem::take(&mut self.touched);
        fallen.clear();
        fallen.extend(self.islands.active_bodies().filter(|&h| {
            let rb = &self.bodies[h];
            rb.is_dynamic() && !Self::is_lone_asleep(rb) && f(rb.translation().z) < floor
        }));
        fallen.sort_unstable_by_key(|h| h.into_raw_parts());
        for &h in &fallen {
            let (Some(aabb), Some(rb)) = (self.aabb(h), self.bodies.get(h)) else {
                continue;
            };
            let at = *rb.position();
            let height = f(aabb.maxs.z - aabb.mins.z);
            let top = {
                let q = self.broad.as_query_pipeline(
                    self.narrow.query_dispatcher(),
                    &self.bodies,
                    &self.colliders,
                    QueryFilter::default().exclude_rigid_body(h),
                );
                let from = Vector::new(at.translation.x, at.translation.y, r(CATCH_RAY));
                q.cast_ray(
                    &rp::geometry::Ray::new(from, Vector::new(0.0, 0.0, -1.0)),
                    r(2.0 * CATCH_RAY),
                    true,
                )
                .map(|(_, toi)| CATCH_RAY - f(toi))
            };
            let z = top.map_or(slab * 0.5, |t| t + height * 0.5 + WAKE_MARGIN);
            let pose = RPose::from_parts(
                Vector::new(at.translation.x, at.translation.y, r(z)),
                at.rotation,
            );
            let rb = &mut self.bodies[h];
            rb.set_position(pose, true);
            rb.set_linvel(Vector::ZERO, true);
            rb.set_angvel(Vector::ZERO, true);
            self.anchors.insert(h, Anchor::at(pose, self.steps));
            self.lifted += 1;
        }
        self.touched = fallen;
    }

    fn drop_stand_in(&mut self, h: RigidBodyHandle) {
        if let Some(sh) = self.stand_ins.remove(&h) {
            let Rapier {
                bodies,
                islands,
                colliders,
                impulse_joints,
                multibody_joints,
                soft,
                ..
            } = self;
            bodies.remove(
                sh,
                islands,
                colliders,
                impulse_joints,
                multibody_joints,
                soft,
                true,
            );
        }
    }

    fn owner(&self, co: &Collider) -> Option<RigidBodyHandle> {
        let p = co.parent()?;
        let d = self.bodies.get(p)?.user_data;
        if d & STAND_IN != 0 {
            Some(RigidBodyHandle::from_raw_parts(d as u32, (d >> 32) as u32))
        } else {
            Some(p)
        }
    }

    fn aabb(&self, h: RigidBodyHandle) -> Option<Aabb> {
        let c = *self.bodies.get(h)?.colliders().first()?;
        Some(self.colliders[c].compute_aabb())
    }

    fn lone_wake_in(&mut self, boxes: &[Aabb]) {
        if self.lone_asleep == 0 || boxes.is_empty() {
            return;
        }
        let mut touched = std::mem::take(&mut self.touched);
        touched.clear();
        {
            let q = self.broad.as_query_pipeline(
                self.narrow.query_dispatcher(),
                &self.bodies,
                &self.colliders,
                QueryFilter::default(),
            );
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

    fn lone_wake_around(&mut self, h: RigidBodyHandle) {
        if self.lone_asleep == 0 {
            return;
        }
        if let Some(b) = self.aabb(h) {
            self.lone_wake_in(&[b.loosened(r(WAKE_MARGIN))]);
        }
    }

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
            let Some(&c) = rb.colliders().first() else {
                continue;
            };
            let co = &self.colliders[c];
            let travel = if rb.is_kinematic() {
                f((rb.next_position().translation - rb.position().translation).length())
            } else if rb.is_dynamic() {
                let speed =
                    f(rb.linvel().length()) + f(rb.angvel().length()) * reach(&self.colliders, rb);
                let going = self
                    .anchors
                    .get(&h)
                    .is_some_and(|a| a.moved != u64::MAX && self.steps - a.moved < MOVING_STEPS);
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
        #[cfg(feature = "measure")]
        {
            self.seen.movers = swept.len() as u32;
        }
        self.lone_wake_in(&swept);
        self.swept = swept;
    }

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
                    let other = if pair.collider1 == c {
                        pair.collider2
                    } else {
                        pair.collider1
                    };
                    let Some(p) = self.colliders.get(other).and_then(|co| co.parent()) else {
                        continue;
                    };
                    let o = &self.bodies[p];
                    if !o.is_fixed()
                        && !Self::is_lone_asleep(o)
                        && !(o.is_dynamic() && self.is_still(p))
                    {
                        let above = |m: &rp::geometry::ContactManifold| {
                            let n = if pair.collider1 == c {
                                m.data.normal
                            } else {
                                -m.data.normal
                            };
                            f(n.dot(self.up)) > 0.5
                        };
                        if self.under_load
                            && !pair.manifolds().is_empty()
                            && pair.manifolds().iter().all(above)
                        {
                            continue;
                        }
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

fn up(gravity: [f64; 3]) -> Vector {
    let l = (gravity[0] * gravity[0] + gravity[1] * gravity[1] + gravity[2] * gravity[2]).sqrt();
    if l > 0.0 {
        Vector::new(r(-gravity[0] / l), r(-gravity[1] / l), r(-gravity[2] / l))
    } else {
        Vector::ZERO
    }
}

pub fn grid_stride(columns: usize, rows: usize, heights: &[f32], tolerance: f64) -> usize {
    let mut best = 1;
    let mut s = 2;
    while tolerance > 0.0
        && columns >= 2
        && rows >= 2
        && (columns - 1).is_multiple_of(s)
        && (rows - 1).is_multiple_of(s)
        && grid_error(columns, rows, heights, s) <= tolerance
    {
        best = s;
        s *= 2;
    }
    best
}

fn grid_error(columns: usize, rows: usize, heights: &[f32], s: usize) -> f64 {
    let h = |i: usize, j: usize| f64::from(heights[j * columns + i]);
    let mut worst = 0.0f64;
    for j0 in (0..rows - 1).step_by(s) {
        for i0 in (0..columns - 1).step_by(s) {
            let (i1, j1) = (i0 + s, j0 + s);
            let (h00, h10, h01, h11) = (h(i0, j0), h(i1, j0), h(i0, j1), h(i1, j1));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (fx, fy) = ((i - i0) as f64 / s as f64, (j - j0) as f64 / s as f64);
                    let a = if fx >= fy {
                        h00 + fx * (h10 - h00) + fy * (h11 - h10)
                    } else {
                        h00 + fy * (h01 - h00) + fx * (h11 - h01)
                    };
                    let b = if fx + fy <= 1.0 {
                        h00 + fx * (h10 - h00) + fy * (h01 - h00)
                    } else {
                        h11 + (1.0 - fx) * (h01 - h11) + (1.0 - fy) * (h10 - h11)
                    };
                    let v = h(i, j);
                    worst = worst.max((a - v).abs()).max((b - v).abs());
                }
            }
        }
    }
    worst
}

pub fn ground_rects(footprints: &[[f64; 4]], reach: f64) -> Vec<[f64; 4]> {
    let feet: Vec<[f64; 4]> = footprints
        .iter()
        .map(|f| {
            [
                f[0].clamp(-reach, reach),
                f[1].clamp(-reach, reach),
                f[2].clamp(-reach, reach),
                f[3].clamp(-reach, reach),
            ]
        })
        .filter(|f| f[2] > f[0] && f[3] > f[1])
        .collect();
    let mut xs: Vec<f64> = vec![-reach, reach];
    xs.extend(feet.iter().flat_map(|f| [f[0], f[2]]));
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let mut by_start: Vec<usize> = (0..feet.len()).collect();
    by_start.sort_by(|&a, &b| feet[a][0].total_cmp(&feet[b][0]));
    let (mut next, mut active) = (0usize, Vec::<usize>::new());
    let mut out = Vec::new();
    let mut run: Option<(f64, Vec<(f64, f64)>)> = None;
    let mut cover: Vec<(f64, f64)> = Vec::new();
    for w in xs.windows(2) {
        let (xa, xb) = (w[0], w[1]);
        while next < by_start.len() && feet[by_start[next]][0] <= xa {
            active.push(by_start[next]);
            next += 1;
        }
        active.retain(|&k| feet[k][2] >= xb);
        cover.clear();
        cover.extend(active.iter().map(|&k| (feet[k][1], feet[k][3])));
        cover.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut free = Vec::new();
        let mut y = -reach;
        for &(a, b) in &cover {
            if a > y {
                free.push((y, a));
            }
            y = y.max(b);
        }
        if y < reach {
            free.push((y, reach));
        }
        if run.as_ref().is_some_and(|r| r.1 == free) {
            continue;
        }
        if let Some((x0, intervals)) = run.take() {
            out.extend(intervals.into_iter().map(|(a, b)| [x0, a, xa, b]));
        }
        run = Some((xa, free));
    }
    if let Some((x0, intervals)) = run {
        out.extend(intervals.into_iter().map(|(a, b)| [x0, a, reach, b]));
    }
    out
}

impl Engine {
    pub fn new(s: &EngineSettings) -> Engine {
        if s.planar() {
            let mut plane = Plane::new(DT, s.damping, s.sleep_speed);
            plane.set_iterations(s.iterations);
            plane.set_friction(s.friction);
            return Engine::Planar(Box::new(Planar {
                plane,
                rows: Vec::new(),
            }));
        }
        let params = IntegrationParameters {
            dt: r(DT),
            length_unit: r(LENGTH_UNIT),
            num_solver_iterations: s.iterations.max(1) as usize,
            normalized_max_corrective_velocity: r(s.corrective_speed / LENGTH_UNIT),
            max_ccd_substeps: usize::from(s.ccd),
            ..IntegrationParameters::default()
        };
        let mut params = params;
        params.contact_softness.natural_frequency = r(s.contact_hz);
        params.static_contact_softness.natural_frequency = r(s.static_hz);
        let mut e = Box::new(Rapier {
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
            #[cfg(feature = "measure")]
            seen: LoneSeen::default(),
            swept: Vec::new(),
            touched: Vec::new(),
            grid_tolerance: s.grid_tolerance,
            ground: s.ground,
            ground_boxes: Vec::new(),
            footprints: BTreeMap::new(),
            ground_stale: false,
            lows: BTreeMap::new(),
            lifted: 0,
            still_steps: s.still_steps,
            under_load: s.sleep_under_load,
            settle_steps: s.settle_steps,
            up: up(s.gravity),
        });
        e.rebuild_ground();
        Engine::Rapier(e)
    }

    pub fn set_static(&mut self, id: StaticId, shape: Option<&StaticShape>) {
        let Engine::Rapier(e) = self else { return };
        if let Some(h) = e.statics.remove(&id) {
            let Rapier {
                colliders,
                islands,
                bodies,
                soft,
                ..
            } = &mut **e;
            colliders.remove(h, islands, bodies, soft, true);
        }
        if let Some(c) = shape.and_then(|s| e.static_collider(s)) {
            let h = e.colliders.insert(c);
            e.statics.insert(id, h);
        }
        let footprint = match shape {
            _ if !e.statics.contains_key(&id) => None,
            Some(StaticShape::Heights {
                origin,
                step,
                columns,
                rows,
                ..
            }) => Some([
                origin[0],
                origin[1],
                origin[0] + step * f64::from(columns - 1),
                origin[1] + step * f64::from(rows - 1),
            ]),
            Some(StaticShape::Box { centre, rot, half })
                if rot[3].abs() >= 1.0 - 1e-6
                    && (centre[2] + f64::from(half[2])).abs() <= FLOOR_GAP =>
            {
                let (hx, hy) = (f64::from(half[0]), f64::from(half[1]));
                Some([
                    centre[0] - hx,
                    centre[1] - hy,
                    centre[0] + hx,
                    centre[1] + hy,
                ])
            }
            _ => None,
        };
        let changed = match footprint {
            Some(f) => e.footprints.insert(id, f) != Some(f),
            None => e.footprints.remove(&id).is_some(),
        };
        let low = match shape {
            _ if footprint.is_none() => None,
            Some(StaticShape::Heights {
                origin, heights, ..
            }) => heights
                .iter()
                .copied()
                .reduce(f32::min)
                .map(|h| origin[2] + f64::from(h)),
            Some(StaticShape::Box { centre, half, .. }) => Some(centre[2] - f64::from(half[2])),
            _ => None,
        };
        match low {
            Some(z) => {
                e.lows.insert(id, z);
            }
            None => {
                e.lows.remove(&id);
            }
        }
        e.ground_stale |= changed && e.ground;
    }

    pub fn static_count(&self) -> usize {
        match self {
            Engine::Rapier(e) => e.statics.len(),
            Engine::Planar(_) => 0,
        }
    }

    pub fn is_planar(&self) -> bool {
        matches!(self, Engine::Planar(_))
    }

    #[allow(clippy::too_many_arguments, reason = "one body's whole description")]
    pub fn insert(
        &mut self,
        s: &EngineSettings,
        row: Row,
        motion: Motion,
        pose: &Pose,
        half: V2,
        group: Option<GroupId>,
        frozen: bool,
    ) -> BodyHandle {
        match self {
            Engine::Planar(p) => {
                let kind = match (motion, frozen) {
                    (_, true) | (Motion::Fixed, _) => plane::Kind::Fixed,
                    (Motion::Dynamic, false) => plane::Kind::Dynamic,
                    (Motion::Kinematic, false) => plane::Kind::Kinematic,
                };
                let h = p.plane.insert(
                    [pose.pos[0], pose.pos[1]],
                    half,
                    kind,
                    group.map_or(0, |g| g + 1),
                    frozen,
                );
                let slot = h.slot as usize;
                if p.rows.len() <= slot {
                    p.rows.resize(slot + 1, 0);
                }
                p.rows[slot] = row;
                BodyHandle {
                    slot: h.slot,
                    generation: h.generation,
                }
            }
            Engine::Rapier(e) => {
                if LOCAL_FRAME && e.bodies.is_empty() {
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
                    act.time_until_sleep = Real::MAX;
                }
                let co = ColliderBuilder::cuboid(r(half[0]), r(half[1]), r(s.depth_half(half)))
                    .density(1.0)
                    .friction(r(e.friction))
                    .restitution(0.0)
                    .user_data(collider_data(row, group))
                    .active_hooks(if group.is_some() {
                        ActiveHooks::FILTER_CONTACT_PAIRS
                    } else {
                        ActiveHooks::empty()
                    })
                    .build();
                let Rapier {
                    colliders, bodies, ..
                } = &mut **e;
                colliders.insert_with_parent(co, h, bodies);
                let (slot, generation) = h.into_raw_parts();
                BodyHandle { slot, generation }
            }
        }
    }

    pub fn remove(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.remove(plane::Handle {
                slot: h.slot,
                generation: h.generation,
            }),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                let asleep = e.bodies.get_mut(rh).is_some_and(|rb| {
                    let was = Rapier::is_lone_asleep(rb);
                    rb.user_data &= !LONE_ASLEEP;
                    was
                });
                e.anchors.remove(&rh);
                e.lone_wake_around(rh);
                if asleep {
                    e.lone_asleep -= 1;
                    e.drop_stand_in(rh);
                }
                let Rapier {
                    bodies,
                    islands,
                    colliders,
                    impulse_joints,
                    multibody_joints,
                    soft,
                    ..
                } = &mut **e;
                bodies.remove(
                    rh,
                    islands,
                    colliders,
                    impulse_joints,
                    multibody_joints,
                    soft,
                    true,
                );
            }
        }
    }

    #[inline]
    fn ph(h: BodyHandle) -> plane::Handle {
        plane::Handle {
            slot: h.slot,
            generation: h.generation,
        }
    }

    pub fn translation(&self, h: BodyHandle) -> [f64; 3] {
        match self {
            Engine::Planar(p) => {
                let x = p.plane.position(Self::ph(h));
                [x[0], x[1], 0.0]
            }
            Engine::Rapier(e) => {
                let t = e.bodies[Rapier::h(h)].translation();
                [
                    f(t.x) + e.origin[0],
                    f(t.y) + e.origin[1],
                    f(t.z) + e.origin[2],
                ]
            }
        }
    }

    pub fn pose(&self, h: BodyHandle, scale: f64) -> Pose {
        match self {
            Engine::Planar(_) => Pose {
                pos: self.translation(h),
                rot: Pose::IDENTITY_ROT,
                scale: scale as f32,
            },
            Engine::Rapier(e) => {
                let p = e.bodies[Rapier::h(h)].position();
                let t = p.translation;
                let q = p.rotation.to_array();
                Pose {
                    pos: [
                        f(t.x) + e.origin[0],
                        f(t.y) + e.origin[1],
                        f(t.z) + e.origin[2],
                    ],
                    rot: [
                        f(q[0]) as f32,
                        f(q[1]) as f32,
                        f(q[2]) as f32,
                        f(q[3]) as f32,
                    ],
                    scale: scale as f32,
                }
            }
        }
    }

    pub(crate) fn layout_velocity(&self, h: BodyHandle) -> [f64; 3] {
        if let Self::Planar(p) = self {
            let [x, y] = p.plane.velocity(Self::ph(h));
            [x, y, 0.]
        } else {
            self.vel(h).lin.map(f64::from)
        }
    }

    pub fn vel(&self, h: BodyHandle) -> Vel {
        match self {
            Engine::Planar(p) => {
                let v = p.plane.velocity(Self::ph(h));
                Vel {
                    lin: [v[0] as f32, v[1] as f32, 0.0],
                    ang: [0.0; 3],
                }
            }
            Engine::Rapier(e) => {
                let rb = &e.bodies[Rapier::h(h)];
                if rb.is_sleeping() || rb.is_fixed() || Rapier::is_lone_asleep(rb) {
                    return Vel::default();
                }
                let (l, a) = (rb.linvel(), rb.angvel());
                Vel {
                    lin: [f(l.x) as f32, f(l.y) as f32, f(l.z) as f32],
                    ang: [f(a.x) as f32, f(a.y) as f32, f(a.z) as f32],
                }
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

    pub fn half(&self, h: BodyHandle) -> V2 {
        match self {
            Engine::Planar(p) => p.plane.half(Self::ph(h)),
            Engine::Rapier(e) => {
                let rb = &e.bodies[Rapier::h(h)];
                let c = rb
                    .colliders()
                    .first()
                    .and_then(|c| e.colliders[*c].shape().as_cuboid().map(|c| c.half_extents));
                c.map_or([0.0, 0.0], |h| [f(h.x), f(h.y)])
            }
        }
    }

    pub(crate) fn planar_mass(&self, h: BodyHandle) -> Option<f64> {
        match self {
            Self::Planar(p) => Some(p.plane.mass(Self::ph(h))),
            Self::Rapier(_) => None,
        }
    }
    pub(crate) fn replace_planar_mass(&mut self, h: BodyHandle, mass: f64) {
        if let Self::Planar(p) = self {
            p.plane.set_mass(Self::ph(h), mass)
        }
    }

    pub fn set_pose(&mut self, h: BodyHandle, pose: &Pose, wake: bool) {
        match self {
            Engine::Planar(p) => {
                p.plane
                    .set_position(Self::ph(h), [pose.pos[0], pose.pos[1]], wake)
            }
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                if wake && e.lone {
                    e.lone_wake_around(rh);
                    e.lone_wake(rh);
                }
                let at = e.to_engine(pose);
                e.bodies[rh].set_position(at, wake);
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
                e.lone_wake(rh);
                e.bodies[rh].set_body_type(ty, true);
            }
        }
    }

    pub fn set_target(&mut self, h: BodyHandle, p: [f64; 3]) {
        match self {
            Engine::Planar(pl) => pl.plane.set_target(Self::ph(h), [p[0], p[1]]),
            Engine::Rapier(e) => {
                let at = e.point(p);
                e.bodies[Rapier::h(h)].set_next_kinematic_translation(at);
            }
        }
    }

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

    pub fn wake(&mut self, h: BodyHandle) {
        match self {
            Engine::Planar(p) => p.plane.wake(Self::ph(h)),
            Engine::Rapier(e) => {
                let rh = Rapier::h(h);
                e.lone_wake(rh);
                let Rapier {
                    islands, bodies, ..
                } = &mut **e;
                islands.wake_up(bodies, rh, true);
            }
        }
    }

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
                let Some(&c) = e.bodies[rh].colliders().first() else {
                    return;
                };
                let grew = e.colliders[c].shape().as_cuboid().is_some_and(|b| {
                    half[0] > f(b.half_extents.x) || half[1] > f(b.half_extents.y)
                });
                let shape = SharedShape::cuboid(r(half[0]), r(half[1]), r(s.depth_half(half)));
                let before = e.colliders[c].compute_aabb();
                if e.lone {
                    let after = shape.compute_aabb(e.colliders[c].position());
                    e.lone_wake_in(&[
                        before.loosened(r(WAKE_MARGIN)),
                        after.loosened(r(WAKE_MARGIN)),
                    ]);
                    e.lone_wake(rh);
                }
                let (friction, data, hooks) = {
                    let o = &e.colliders[c];
                    (o.friction(), o.user_data, o.active_hooks())
                };
                let Rapier {
                    islands,
                    bodies,
                    colliders,
                    soft,
                    ..
                } = &mut **e;
                colliders.remove(c, islands, bodies, soft, false);
                let fresh = ColliderBuilder::new(shape)
                    .density(1.0)
                    .friction(friction)
                    .restitution(0.0)
                    .user_data(data)
                    .active_hooks(hooks)
                    .build();
                let c = colliders.insert_with_parent(fresh, rh, bodies);
                islands.wake_up(bodies, rh, true);
                if grew {
                    let reach = colliders[c].compute_aabb().loosened(r(1.0));
                    let touched: Vec<RigidBodyHandle> = bodies
                        .iter()
                        .filter(|(bh, b)| {
                            *bh != rh
                                && b.is_sleeping()
                                && b.colliders().first().is_some_and(|o| {
                                    colliders[*o].compute_aabb().intersects(&reach)
                                })
                        })
                        .map(|(bh, _)| bh)
                        .collect();
                    for bh in touched {
                        islands.wake_up(bodies, bh, true);
                    }
                }
            }
        }
    }

    pub fn set_extra_damping(&mut self, s: &EngineSettings, h: BodyHandle, extra: f64) {
        match self {
            Engine::Planar(p) => p.plane.set_extra_damping(Self::ph(h), extra),
            Engine::Rapier(e) => {
                e.bodies[Rapier::h(h)].set_linear_damping(r(s.damping + extra.max(0.0)))
            }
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
                    co.set_active_hooks(if group.is_some() {
                        ActiveHooks::FILTER_CONTACT_PAIRS
                    } else {
                        ActiveHooks::empty()
                    });
                }
                e.lone_wake(rh);
                let Rapier {
                    islands, bodies, ..
                } = &mut **e;
                islands.wake_up(bodies, rh, true);
            }
        }
    }

    pub fn apply_settings(
        &mut self,
        old: &EngineSettings,
        s: &EngineSettings,
        handles: &[BodyHandle],
    ) {
        match self {
            Engine::Planar(p) => {
                p.plane.set_damping(s.damping);
                p.plane.set_sleep_speed(s.sleep_speed);
                p.plane.set_iterations(s.iterations);
            }
            Engine::Rapier(e) => {
                e.params.num_solver_iterations = s.iterations.max(1) as usize;
                e.params.contact_softness.natural_frequency = r(s.contact_hz);
                e.params.static_contact_softness.natural_frequency = r(s.static_hz);
                e.params.max_ccd_substeps = usize::from(s.ccd);
                (e.still_steps, e.under_load, e.up, e.settle_steps) = (
                    s.still_steps,
                    s.sleep_under_load,
                    up(s.gravity),
                    s.settle_steps,
                );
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
                            rb.activation_mut().normalized_linear_threshold =
                                r(s.sleep_speed / LENGTH_UNIT);
                        }
                    }
                }
            }
        }
    }

    pub fn active(&self, out: &mut Vec<(Row, BodyHandle)>) {
        out.clear();
        match self {
            Engine::Planar(p) => {
                for slot in p.plane.awake_slots() {
                    let h = p.plane.handle_of(slot);
                    out.push((
                        p.rows[slot as usize],
                        BodyHandle {
                            slot: h.slot,
                            generation: h.generation,
                        },
                    ));
                }
            }
            Engine::Rapier(e) => {
                for h in e.islands.active_bodies() {
                    let rb = &e.bodies[h];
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
            Engine::Rapier(e) if e.lone_asleep > 0 => e
                .islands
                .active_bodies()
                .filter(|h| !Rapier::is_lone_asleep(&e.bodies[*h]))
                .count(),
            Engine::Rapier(e) => e.islands.num_active_bodies(),
        }
    }

    pub fn active_islands(&self) -> Option<usize> {
        match self {
            Engine::Planar(_) => None,
            Engine::Rapier(e) => {
                let mut ids: Vec<u32> = e
                    .islands
                    .active_bodies()
                    .filter(|h| !Rapier::is_lone_asleep(&e.bodies[*h]))
                    .filter_map(|h| e.islands.persistent_island_of(&e.bodies, h))
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                Some(ids.len())
            }
        }
    }

    pub fn lone_asleep(&self) -> usize {
        match self {
            Engine::Planar(_) => 0,
            Engine::Rapier(e) => e.lone_asleep,
        }
    }

    pub fn lifted(&self) -> u64 {
        match self {
            Engine::Planar(_) => 0,
            Engine::Rapier(e) => e.lifted,
        }
    }

    #[cfg(feature = "measure")]
    pub fn lone_seen(&self) -> Option<LoneSeen> {
        match self {
            Engine::Planar(_) => None,
            Engine::Rapier(e) => e.lone.then_some(e.seen),
        }
    }

    pub fn contact_count(&self) -> usize {
        match self {
            Engine::Planar(p) => p.plane.contact_count(),
            Engine::Rapier(e) => e
                .narrow
                .contact_pairs()
                .filter(|p| p.has_any_active_contact())
                .count(),
        }
    }

    #[cfg(feature = "measure")]
    pub fn phases(&self) -> Option<Phases> {
        let Engine::Rapier(e) = self else { return None };
        if !cfg!(feature = "profile") {
            return None;
        }
        let c = &e.pipeline.counters;
        Some(Phases {
            step: c.step_time_ms(),
            user_changes: c.stages.user_changes.time_ms(),
            broad: c.cd.broad_phase_time.time_ms() + c.cd.final_broad_phase_time.time_ms(),
            narrow: c.cd.narrow_phase_time.time_ms(),
            islands: c.stages.island_construction_time.time_ms(),
            constraints: c.stages.island_constraints_collection_time.time_ms(),
            solver: c.stages.solver_time.time_ms(),
            update: c.stages.update_time.time_ms(),
            ccd: c.ccd.toi_computation_time.time_ms(),
            manifolds: c.solver.nconstraints,
            points: c.solver.ncontacts,
        })
    }

    pub fn census(&self) -> Option<Census> {
        let Engine::Rapier(e) = self else { return None };
        let mut c = Census::default();
        for pair in e.narrow.contact_pairs() {
            let (Some(c1), Some(c2)) = (
                e.colliders.get(pair.collider1),
                e.colliders.get(pair.collider2),
            ) else {
                continue;
            };
            let fixed = if c1.parent().is_none() {
                Some(c1)
            } else if c2.parent().is_none() {
                Some(c2)
            } else {
                None
            };
            let w = match fixed.map(|co| co.shape().shape_type()) {
                None => &mut c.cards,
                Some(ShapeType::TriMesh) => &mut c.meshes,
                Some(ShapeType::HeightField) => &mut c.grids,
                Some(_) => &mut c.boxes,
            };
            let m = pair.manifolds();
            w.pairs += 1;
            w.tests += m.len();
            w.touching += m.iter().filter(|m| !m.points.is_empty()).count();
            w.points += m.iter().map(|m| m.points.len()).sum::<usize>();
        }
        Some(c)
    }

    #[cfg(feature = "measure")]
    pub fn seen(&self) -> Option<crate::plane::Seen> {
        match self {
            Engine::Planar(p) => Some(p.plane.seen()),
            Engine::Rapier(_) => None,
        }
    }

    pub fn overlap(&self, h: BodyHandle) -> f64 {
        match self {
            Engine::Planar(p) => p.plane.overlap(Self::ph(h)),
            Engine::Rapier(e) => {
                let Some(rb) = e.bodies.get(Rapier::h(h)) else {
                    return 0.0;
                };
                let Some(&c) = rb.colliders().first() else {
                    return 0.0;
                };
                let deepest = e
                    .narrow
                    .contact_pairs_with(c)
                    .filter_map(|pair| pair.find_deepest_contact())
                    .fold(0.0f64, |d, (_, contact)| d.max(-f(contact.dist)));
                if deepest > plane::SLOP { deepest } else { 0.0 }
            }
        }
    }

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
                if e.ground_stale {
                    e.ground_stale = false;
                    e.rebuild_ground();
                }
                #[cfg(feature = "measure")]
                let t0 = std::time::Instant::now();
                if e.lone {
                    #[cfg(feature = "measure")]
                    {
                        e.seen.movers = 0;
                    }
                    e.lone_wake_near_movers(s.wake_speed);
                }
                #[cfg(feature = "measure")]
                let t1 = std::time::Instant::now();
                let g = Vector::new(r(s.gravity[0]), r(s.gravity[1]), r(s.gravity[2]));
                let Rapier {
                    params,
                    pipeline,
                    islands,
                    broad,
                    narrow,
                    bodies,
                    colliders,
                    impulse_joints,
                    multibody_joints,
                    soft,
                    ccd,
                    hooks,
                    ..
                } = &mut **e;
                pipeline.step(
                    g,
                    params,
                    islands,
                    broad,
                    narrow,
                    bodies,
                    colliders,
                    impulse_joints,
                    multibody_joints,
                    soft,
                    ccd,
                    &*hooks,
                    &(),
                );
                if s.spatial {
                    e.catch_fallen(s.slab);
                }
                if e.lone {
                    #[cfg(feature = "measure")]
                    let t2 = std::time::Instant::now();
                    e.steps += 1;
                    e.lone_track(s.sleep_speed, s.mover_reach);
                    e.lone_sleep_still();
                    #[cfg(feature = "measure")]
                    {
                        e.seen.asleep = e.lone_asleep as u32;
                        e.seen.wake_ns = (t1 - t0).as_nanos() as u64;
                        e.seen.sleep_ns = (std::time::Instant::now() - t2).as_nanos() as u64;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_is_sampled_as_coarsely_as_its_tolerance_allows() {
        let flat = vec![5.0f32; 65 * 65];
        assert_eq!(
            grid_stride(65, 65, &flat, 2.0),
            64,
            "a flat grid: its corners"
        );
        assert_eq!(
            grid_stride(65, 65, &flat, 0.0),
            1,
            "no tolerance: the full grid"
        );
        let mut bump = flat.clone();
        bump[32 * 65 + 33] = 15.0;
        assert_eq!(grid_stride(65, 65, &bump, 2.0), 1);
        assert_eq!(grid_stride(65, 65, &bump, 20.0), 64);
        let slope: Vec<f32> = (0..9)
            .flat_map(|j| (0..9).map(move |i| (3 * i + 2 * j) as f32))
            .collect();
        assert_eq!(grid_stride(9, 9, &slope, 0.1), 8);
        assert_eq!(grid_stride(10, 10, &vec![0.0; 100], 2.0), 1);
    }

    #[test]
    fn the_ground_covers_the_plane_once_except_under_the_grids() {
        let reach = 10_000.0;
        assert_eq!(
            ground_rects(&[], reach),
            vec![[-reach, -reach, reach, reach]]
        );
        let feet = [
            [0.0, 0.0, 512.0, 512.0],
            [512.0, 0.0, 1_024.0, 512.0],
            [-2_000.0, 3_000.0, -1_000.0, 3_512.0],
        ];
        let rects = ground_rects(&feet, reach);
        let area = |r: &[f64; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        let overlap = |a: &[f64; 4], b: &[f64; 4]| {
            (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0)
        };
        for (i, r) in rects.iter().enumerate() {
            assert!(r[2] > r[0] && r[3] > r[1], "{r:?}");
            for f in &feet {
                assert_eq!(overlap(r, f), 0.0, "{r:?} meets {f:?}");
            }
            for q in &rects[i + 1..] {
                assert_eq!(overlap(r, q), 0.0, "{r:?} meets {q:?}");
            }
        }
        let total: f64 = rects.iter().map(area).sum::<f64>() + feet.iter().map(area).sum::<f64>();
        assert!((total - 4.0 * reach * reach).abs() < 1e-3, "{total}");
        assert!(rects.len() <= 7, "slabs cut alike merge: {}", rects.len());
    }

    fn settings() -> EngineSettings {
        EngineSettings {
            spatial: false,
            rotation: false,
            slab: 16.0,
            damping: 4.0,
            sleep_speed: 2.0,
            iterations: 4,
            gravity: [0.0; 3],
            friction: FRICTION,
            lone_sleep: false,
            wake_speed: LONE_WAKE_SPEED,
            grid_tolerance: GRID_TOLERANCE,
            ground: false,
            mover_reach: 0.0,
            corrective_speed: CORRECTIVE_SPEED,
            still_steps: STILL_STEPS,
            sleep_under_load: false,
            contact_hz: CONTACT_HZ,
            ccd: true,
            static_hz: STATIC_HZ,
            settle_steps: SETTLE_STEPS,
        }
    }

    #[test]
    fn pose_round_trip() {
        let s = settings();
        let mut e = Engine::new(&EngineSettings {
            rotation: true,
            ..s
        });
        let p = Pose {
            pos: [1.5, -2.25, 0.0],
            rot: [0.0, 0.0, 0.38268343, 0.9238795],
            scale: 0.5,
        };
        let h = e.insert(
            &EngineSettings {
                rotation: true,
                ..s
            },
            1,
            Motion::Dynamic,
            &p,
            [10.0, 10.0],
            None,
            false,
        );
        let q = e.pose(h, 0.5);
        assert_eq!(q.pos, p.pos);
        for k in 0..4 {
            assert!((q.rot[k] - p.rot[k]).abs() < 1e-6);
        }
    }
}
