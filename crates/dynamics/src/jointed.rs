pub mod assembly;
pub mod driven;
pub mod ground;
pub mod study;

#[cfg(feature = "f32")]
use rapier3d as rp;
#[cfg(not(feature = "f32"))]
use rapier3d_f64 as rp;
use rp::dynamics::{
    FixedJointBuilder, GenericJoint, GenericJointBuilder, IntegrationParameters, JointAxesMask,
    JointAxis, MassProperties, PrismaticJointBuilder, RevoluteJointBuilder, RigidBodyBuilder,
    RigidBodyHandle, SphericalJointBuilder,
};
use rp::geometry::ColliderBuilder;
use rp::math::{Real, Vector};
use rp::pipeline::PhysicsWorld;

#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
fn r(x: f64) -> Real {
    x as Real
}

#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
fn f(x: Real) -> f64 {
    x as f64
}

fn v(x: [f64; 3]) -> Vector {
    Vector::new(r(x[0]), r(x[1]), r(x[2]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dynamic,
    Kinematic,
    Fixed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mass {
    pub kilograms: f64,
    pub inertia: [f64; 3],
    pub provenance: String,
}

impl Mass {
    pub fn solid_box(size: [f64; 3], density: f64, provenance: String) -> Mass {
        let m = density * size[0] * size[1] * size[2];
        let [a, b, c] = size.map(|s| s * s);
        Mass {
            kilograms: m,
            inertia: [m * (b + c) / 12.0, m * (a + c) / 12.0, m * (a + b) / 12.0],
            provenance,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub friction: f64,
    pub restitution: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BodyDef {
    pub source: u128,
    pub name: String,
    pub mode: Mode,
    pub half: [f64; 3],
    pub at: [f64; 3],
    pub turn: f64,
    pub mass: Mass,
    pub contact: Contact,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HingeDef {
    pub name: String,
    pub bodies: [usize; 2],
    pub anchors: [[f64; 3]; 2],
    pub axis: [f64; 3],
    pub limits: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JointKind {
    Fixed,
    Revolute,
    Prismatic,
    Cylindrical,
    Planar,
    Spherical,
}

impl JointKind {
    pub fn name(self) -> &'static str {
        match self {
            JointKind::Fixed => "fixed",
            JointKind::Revolute => "revolute",
            JointKind::Prismatic => "prismatic",
            JointKind::Cylindrical => "cylindrical",
            JointKind::Planar => "planar",
            JointKind::Spherical => "spherical",
        }
    }

    fn locked_axes(self) -> JointAxesMask {
        let across = JointAxesMask::LIN_Y.union(JointAxesMask::LIN_Z);
        match self {
            JointKind::Fixed => JointAxesMask::LOCKED_FIXED_AXES,
            JointKind::Revolute => JointAxesMask::LOCKED_REVOLUTE_AXES,
            JointKind::Prismatic => JointAxesMask::LOCKED_PRISMATIC_AXES,
            JointKind::Spherical => JointAxesMask::LOCKED_SPHERICAL_AXES,
            JointKind::Cylindrical => {
                JointAxesMask::LOCKED_REVOLUTE_AXES.difference(JointAxesMask::LIN_X)
            }
            JointKind::Planar => JointAxesMask::LOCKED_REVOLUTE_AXES.difference(across),
        }
    }

    fn limited(self) -> &'static [JointAxis] {
        match self {
            JointKind::Fixed => &[],
            JointKind::Revolute | JointKind::Planar => &[JointAxis::AngX],
            JointKind::Prismatic | JointKind::Cylindrical => &[JointAxis::LinX],
            JointKind::Spherical => &[JointAxis::AngY, JointAxis::AngZ],
        }
    }

    pub fn freedoms(self) -> [bool; 6] {
        let locked = self.locked_axes();
        [
            JointAxesMask::LIN_X,
            JointAxesMask::LIN_Y,
            JointAxesMask::LIN_Z,
            JointAxesMask::ANG_X,
            JointAxesMask::ANG_Y,
            JointAxesMask::ANG_Z,
        ]
        .map(|axis| !locked.contains(axis))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MateDef {
    pub name: String,
    pub bodies: [usize; 2],
    pub kind: JointKind,
    pub anchors: [[f64; 3]; 2],
    pub axes: [[f64; 3]; 2],
    pub limits: Option<[f64; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub bodies: Vec<BodyDef>,
    pub hinges: Vec<HingeDef>,
    pub mates: Vec<MateDef>,
    pub gravity: [f64; 3],
    pub step: f64,
}

pub const MAX_BODIES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    TooMany,
    Invalid(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::TooMany => write!(f, "a rig takes at most {MAX_BODIES} bodies"),
            Refused::Invalid(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Refused {}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite())
}

pub fn check(fixture: &Fixture) -> Result<(), Refused> {
    if fixture.bodies.len() > MAX_BODIES {
        return Err(Refused::TooMany);
    }
    if !(fixture.step.is_finite() && fixture.step > 0.0 && fixture.step <= 0.1)
        || !finite(&fixture.gravity)
    {
        return Err(Refused::Invalid(
            "the step lies in (0, 0.1] s and gravity is finite".into(),
        ));
    }
    for b in &fixture.bodies {
        let positive = b.half.iter().all(|h| *h > 0.0)
            && b.mass.kilograms > 0.0
            && b.mass.inertia.iter().all(|i| *i > 0.0);
        if !positive
            || !finite(&b.half)
            || !finite(&b.at)
            || !b.turn.is_finite()
            || !finite(&b.mass.inertia)
            || !b.mass.kilograms.is_finite()
            || !(b.contact.friction >= 0.0 && b.contact.restitution >= 0.0)
        {
            return Err(Refused::Invalid(format!(
                "{}: sizes, mass and inertia are positive and finite, contact parameters not negative",
                b.name
            )));
        }
    }
    for h in &fixture.hinges {
        let named =
            h.bodies.iter().all(|i| *i < fixture.bodies.len()) && h.bodies[0] != h.bodies[1];
        let axis = h.axis.iter().map(|a| a * a).sum::<f64>().sqrt();
        let limits = h
            .limits
            .is_none_or(|[lo, hi]| lo.is_finite() && hi.is_finite() && lo <= hi);
        if !named || !axis.is_finite() || axis <= 0.0 || !finite(&h.anchors.concat()) || !limits {
            return Err(Refused::Invalid(format!(
                "{}: a hinge joins two bodies about a non-zero axis within ordered limits",
                h.name
            )));
        }
    }
    for m in &fixture.mates {
        let named =
            m.bodies.iter().all(|i| *i < fixture.bodies.len()) && m.bodies[0] != m.bodies[1];
        let axes = m.axes.iter().all(|axis| {
            let length = axis.iter().map(|c| c * c).sum::<f64>().sqrt();
            length.is_finite() && length > 0.0
        });
        let limits = m
            .limits
            .is_none_or(|[lo, hi]| lo.is_finite() && hi.is_finite() && lo <= hi);
        if !named || !axes || !finite(&m.anchors.concat()) || !limits {
            return Err(Refused::Invalid(format!(
                "{}: a {} mate joins two bodies about non-zero axes within ordered limits",
                m.name,
                m.kind.name()
            )));
        }
    }
    Ok(())
}

fn mate_joint(m: &MateDef) -> GenericJoint {
    let [axis1, axis2] = m.axes.map(|a| v(a).normalize());
    let mut joint: GenericJoint = match m.kind {
        JointKind::Fixed => FixedJointBuilder::new().into(),
        JointKind::Revolute => RevoluteJointBuilder::new(axis1).into(),
        JointKind::Prismatic => PrismaticJointBuilder::new(axis1).into(),
        JointKind::Spherical => SphericalJointBuilder::new().into(),
        JointKind::Cylindrical | JointKind::Planar => {
            GenericJointBuilder::new(m.kind.locked_axes()).build()
        }
    };
    joint
        .set_local_axis1(axis1)
        .set_local_axis2(axis2)
        .set_local_anchor1(v(m.anchors[0]))
        .set_local_anchor2(v(m.anchors[1]))
        .set_contacts_enabled(false);
    if let Some([lo, hi]) = m.limits {
        for &axis in m.kind.limited() {
            joint.set_limits(axis, [r(lo), r(hi)]);
        }
    }
    joint
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyState {
    pub at: [f64; 3],
    pub rotation: [f64; 4],
    pub velocity: [f64; 3],
    pub spin: [f64; 3],
}

pub struct Rig {
    fixture: Fixture,
    spheres: Vec<bool>,
    world: PhysicsWorld,
    handles: Vec<RigidBodyHandle>,
    before: Vec<Option<BodyState>>,
    tick: u64,
    paused: bool,
}

fn build(fixture: &Fixture, spheres: &[bool]) -> (PhysicsWorld, Vec<RigidBodyHandle>) {
    let mut world = PhysicsWorld {
        gravity: v(fixture.gravity),
        integration_parameters: IntegrationParameters {
            dt: r(fixture.step),
            ..IntegrationParameters::default()
        },
        ..PhysicsWorld::default()
    };
    let mut handles = Vec::with_capacity(fixture.bodies.len());
    for b in &fixture.bodies {
        let builder = match b.mode {
            Mode::Dynamic => RigidBodyBuilder::dynamic(),
            Mode::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            Mode::Fixed => RigidBodyBuilder::fixed(),
        };
        let body = builder
            .translation(v(b.at))
            .rotation(v([0.0, 0.0, b.turn]))
            .additional_mass_properties(MassProperties::new(
                Vector::ZERO,
                r(b.mass.kilograms),
                v(b.mass.inertia),
            ))
            .can_sleep(false)
            .build();
        let handle = world.bodies.insert(body);
        let collider = if spheres[handles.len()] {
            ColliderBuilder::ball(r(b.half[0]))
        } else {
            ColliderBuilder::cuboid(r(b.half[0]), r(b.half[1]), r(b.half[2]))
        }
        .density(r(0.0))
        .friction(r(b.contact.friction))
        .restitution(r(b.contact.restitution))
        .build();
        world
            .colliders
            .insert_with_parent(collider, handle, &mut world.bodies);
        if let Some(body) = world.bodies.get_mut(handle) {
            body.recompute_mass_properties_from_colliders(&world.colliders);
        }
        handles.push(handle);
    }
    for h in &fixture.hinges {
        let (Some(a), Some(b)) = (handles.get(h.bodies[0]), handles.get(h.bodies[1])) else {
            continue;
        };
        let mut joint = RevoluteJointBuilder::new(v(h.axis))
            .local_anchor1(v(h.anchors[0]))
            .local_anchor2(v(h.anchors[1]))
            .contacts_enabled(false);
        if let Some([lo, hi]) = h.limits {
            joint = joint.limits([r(lo), r(hi)]);
        }
        world.impulse_joints.insert(*a, *b, joint, true);
    }
    for m in &fixture.mates {
        let (Some(a), Some(b)) = (handles.get(m.bodies[0]), handles.get(m.bodies[1])) else {
            continue;
        };
        world.impulse_joints.insert(*a, *b, mate_joint(m), true);
    }
    (world, handles)
}

impl Rig {
    pub fn new(fixture: Fixture) -> Result<Rig, Refused> {
        Self::with_spheres(fixture, &[])
    }

    pub fn with_spheres(fixture: Fixture, indices: &[usize]) -> Result<Rig, Refused> {
        check(&fixture)?;
        let mut spheres = vec![false; fixture.bodies.len()];
        for &i in indices {
            let Some(body) = fixture.bodies.get(i) else {
                return Err(Refused::Invalid("Unknown sphere".into()));
            };
            if body.half != [body.half[0]; 3] {
                return Err(Refused::Invalid("Expected equal radii for a sphere".into()));
            }
            spheres[i] = true;
        }
        let (world, handles) = build(&fixture, &spheres);
        Ok(Rig {
            spheres,
            fixture,
            world,
            handles,
            before: Vec::new(),
            tick: 0,
            paused: true,
        })
    }

    pub fn fixture(&self) -> &Fixture {
        &self.fixture
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn reset(&mut self) {
        let (world, handles) = build(&self.fixture, &self.spheres);
        self.world = world;
        self.handles = handles;
        self.before.clear();
        self.tick = 0;
        self.paused = true;
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn step(&mut self) {
        self.before = (0..self.handles.len()).map(|i| self.state(i)).collect();
        self.world.step();
        self.tick = self.tick.saturating_add(1);
    }

    pub fn run(&mut self, steps: u32) -> u32 {
        if self.paused {
            return 0;
        }
        for _ in 0..steps {
            self.step();
        }
        steps
    }

    pub fn impulse(&mut self, body: usize, impulse: [f64; 3], point: [f64; 3]) {
        if let Some(rb) = self
            .handles
            .get(body)
            .and_then(|h| self.world.bodies.get_mut(*h))
        {
            rb.apply_impulse_at_point(v(impulse), v(point), true);
        }
    }

    pub fn angular_impulse(&mut self, body: usize, impulse_nm_s: [f64; 3]) -> Result<(), Refused> {
        let rb = self.handles.get(body).and_then(|h| self.world.bodies.get_mut(*h))
            .ok_or_else(|| Refused::Invalid("Missing torque target".into()))?;
        if !impulse_nm_s.iter().all(|&n| r(n).is_finite()) {
            return Err(Refused::Invalid("Torque impulse exceeds solver precision".into()));
        }
        rb.apply_torque_impulse(v(impulse_nm_s), true);
        Ok(())
    }

    pub fn hinge_impulse(
        &mut self,
        hinge: usize,
        source: u128,
        point: [f64; 3],
        j_nm_s: f64,
        limit_n_s: f64,
    ) -> Result<[f64; 3], Refused> {
        let h = self
            .fixture
            .hinges
            .get(hinge)
            .ok_or_else(|| Refused::Invalid("unavailable hinge".into()))?;
        let [base, body] = h.bodies;
        let fixed = &self.fixture.bodies[base];
        let load = &self.fixture.bodies[body];
        if fixed.mode != Mode::Fixed
            || load.mode != Mode::Dynamic
            || load.source != source
            || !finite(&point)
            || !j_nm_s.is_finite()
            || !limit_n_s.is_finite()
            || limit_n_s < 0.0
        {
            return Err(Refused::Invalid(
                "hinge mode, identity, point or impulse".into(),
            ));
        }
        let (s, c) = fixed.turn.sin_cos();
        let rotate = |[x, y, z]: [f64; 3]| [x * c - y * s, x * s + y * c, z];
        let anchor = rotate(h.anchors[0]);
        let [x, y, z] = std::array::from_fn(|i| point[i] - fixed.at[i] - anchor[i]);
        let norm = h.axis[0].hypot(h.axis[1]).hypot(h.axis[2]);
        let [a, b, d] = rotate(h.axis.map(|v| v / norm));
        let t = [b * z - d * y, d * x - a * z, a * y - b * x];
        let radius = t[0].hypot(t[1]).hypot(t[2]);
        if !radius.is_finite() || radius <= 1e-9 || j_nm_s.abs() / radius > limit_n_s {
            return Err(Refused::Invalid("lever arm or linear impulse limit".into()));
        }
        let p = t.map(|u| (j_nm_s / radius) * (u / radius));
        if point.into_iter().chain(p).any(|v| !r(v).is_finite()) {
            return Err(Refused::Invalid("outside solver precision".into()));
        }
        self.impulse(body, p, point);
        Ok(p)
    }

    pub fn state(&self, body: usize) -> Option<BodyState> {
        let rb = self.world.bodies.get(*self.handles.get(body)?)?;
        let t = rb.translation();
        let q = rb.rotation();
        let l = rb.linvel();
        let a = rb.angvel();
        Some(BodyState {
            at: [f(t.x), f(t.y), f(t.z)],
            rotation: [f(q.x), f(q.y), f(q.z), f(q.w)],
            velocity: [f(l.x), f(l.y), f(l.z)],
            spin: [f(a.x), f(a.y), f(a.z)],
        })
    }

    pub fn constraint_wrench(&self, body: usize) -> Option<[f64; 6]> {
        let def = self.fixture.bodies.get(body)?;
        if def.mode != Mode::Dynamic {
            return None;
        }
        let before = (*self.before.get(body)?)?;
        let after = self.state(body)?;
        let dt = self.fixture.step;
        let m = def.mass.kilograms;
        let force: [f64; 3] = std::array::from_fn(|k| {
            m * (after.velocity[k] - before.velocity[k]) / dt - m * self.fixture.gravity[k]
        });
        let momentum = |s: &BodyState| {
            let [x, y, z, w] = s.rotation;
            let r = [
                [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
                [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
                [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
            ];
            let local: [f64; 3] = std::array::from_fn(|i| {
                def.mass.inertia[i] * (0..3).map(|k| r[k][i] * s.spin[k]).sum::<f64>()
            });
            std::array::from_fn::<f64, 3, _>(|k| (0..3).map(|i| r[k][i] * local[i]).sum())
        };
        let (l0, l1) = (momentum(&before), momentum(&after));
        let about_centre: [f64; 3] = std::array::from_fn(|k| (l1[k] - l0[k]) / dt);
        let c: [f64; 3] = std::array::from_fn(|k| (before.at[k] + after.at[k]) / 2.0);
        Some([
            force[0],
            force[1],
            force[2],
            about_centre[0] + c[1] * force[2] - c[2] * force[1],
            about_centre[1] + c[2] * force[0] - c[0] * force[2],
            about_centre[2] + c[0] * force[1] - c[1] * force[0],
        ])
    }

    pub fn mate_wrench(&self, mate: usize) -> Option<[f64; 6]> {
        let m = self.fixture.mates.get(mate)?;
        let dynamic = |i: usize| self.fixture.bodies.get(i).map(|b| b.mode == Mode::Dynamic);
        let side = match (dynamic(m.bodies[0])?, dynamic(m.bodies[1])?) {
            (false, true) => m.bodies[1],
            (true, false) => m.bodies[0],
            _ => return None,
        };
        let joints = self
            .fixture
            .hinges
            .iter()
            .map(|h| h.bodies)
            .chain(self.fixture.mates.iter().map(|m| m.bodies))
            .filter(|pair| pair.contains(&side))
            .count();
        if joints != 1 || self.touching(side) {
            return None;
        }
        self.constraint_wrench(side)
    }

    fn touching(&self, body: usize) -> bool {
        let Some(rb) = self.handles.get(body).and_then(|h| self.world.bodies.get(*h)) else {
            return false;
        };
        rb.colliders().iter().any(|c| {
            self.world
                .narrow_phase
                .contact_pairs_with(*c)
                .any(|pair| pair.has_any_active_contact())
        })
    }

    pub fn turn(&self, body: usize) -> Option<f64> {
        let q = self.state(body)?.rotation;
        Some(2.0 * q[2].atan2(q[3]))
    }

    pub fn source(&self, body: usize) -> Option<u128> {
        self.fixture.bodies.get(body).map(|b| b.source)
    }

    pub fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bits: u64| {
            for byte in bits.to_le_bytes() {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        eat(self.tick);
        for i in 0..self.handles.len() {
            if let Some(s) = self.state(i) {
                for x in
                    s.at.iter()
                        .chain(&s.rotation)
                        .chain(&s.velocity)
                        .chain(&s.spin)
                {
                    eat(x.to_bits());
                }
            }
        }
        h
    }
}

pub fn step_cost(rig: &mut Rig, steps: u32) -> f64 {
    let started = std::time::Instant::now();
    for _ in 0..steps {
        rig.step();
    }
    started.elapsed().as_nanos() as f64 / f64::from(steps.max(1))
}

pub const ARM: [f64; 3] = [0.4, 0.05, 0.03];

pub fn hinged_arms(
    count: usize,
    mass: &Mass,
    limits: Option<[f64; 2]>,
    sources: [u128; 2],
) -> Fixture {
    let mut bodies = Vec::new();
    let mut hinges = Vec::new();
    let half = ARM.map(|s| s / 2.0);
    for k in 0..count {
        let y = k as f64;
        bodies.push(BodyDef {
            source: sources[0],
            name: "Base".into(),
            mode: Mode::Fixed,
            half: [0.05, 0.05, 0.05],
            at: [-0.05, y, 0.0],
            turn: 0.0,
            mass: Mass::solid_box([0.1; 3], 7850.0, "declared: the base is fixed".into()),
            contact: Contact {
                friction: 0.5,
                restitution: 0.0,
            },
        });
        bodies.push(BodyDef {
            source: sources[1],
            name: "Arm".into(),
            mode: Mode::Dynamic,
            half,
            at: [half[0], y, 0.0],
            turn: 0.0,
            mass: mass.clone(),
            contact: Contact {
                friction: 0.5,
                restitution: 0.0,
            },
        });
        let base = 2 * k;
        hinges.push(HingeDef {
            name: "Shoulder".into(),
            bodies: [base, base + 1],
            anchors: [[0.05, 0.0, 0.0], [-half[0], 0.0, 0.0]],
            axis: [0.0, 0.0, 1.0],
            limits,
        });
    }
    Fixture {
        bodies,
        hinges,
        mates: Vec::new(),
        gravity: [0.0, 0.0, -9.81],
        step: 1.0 / 120.0,
    }
}

pub fn pivot_inertia(mass: &Mass) -> f64 {
    mass.inertia[2] + mass.kilograms * (ARM[0] / 2.0) * (ARM[0] / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn steel() -> Mass {
        Mass::solid_box(ARM, 7850.0, "steel 7850 kg/m³".into())
    }

    fn rig(limits: Option<[f64; 2]>) -> Rig {
        Rig::new(hinged_arms(1, &steel(), limits, [1, 2])).expect("a rig")
    }

    #[test]
    fn signed_angular_impulse_resolves_at_the_selected_lever() {
        let mut rig = rig(None);
        let initial = rig.hash();
        assert!(rig.hinge_impulse(0, 2, [0.0; 3], 0.2, 100.0).is_err());
        assert!(rig.hinge_impulse(0, 3, ARM, 0.2, 100.0).is_err());
        assert!(rig.hinge_impulse(0, 2, ARM, 0.2, 0.0).is_err());
        assert_eq!(initial, rig.hash());
        let p = rig
            .hinge_impulse(0, 2, [ARM[0], 0.0, 0.0], -0.2, 100.0)
            .unwrap();
        assert!((p[1] * ARM[0] + 0.2).abs() < 1e-12);
        rig.step();
        let expected = -0.2 / pivot_inertia(&steel());
        let measured = rig.state(1).unwrap().spin[2];
        assert!((measured - expected).abs() < 0.04 * expected.abs());
    }

    #[test]
    fn the_load_turns_the_arm_at_the_reference_rate_and_the_limit_stops_it() {
        let mut rig = rig(Some([-FRAC_PI_2, FRAC_PI_2]));
        let initial = (rig.state(1), rig.hash());
        rig.impulse(1, [0.0, 1.0, 0.0], [ARM[0], 0.0, 0.0]);
        rig.resume();
        rig.run(60);
        let omega = ARM[0] / pivot_inertia(&steel());
        let turned = rig.turn(1).expect("the arm");
        let expected = omega * 60.0 / 120.0;
        assert!(
            (turned - expected).abs() <= 0.03 * expected,
            "{turned} vs {expected}"
        );
        let mut highest = turned;
        for _ in 0..240 {
            rig.run(1);
            highest = highest.max(rig.turn(1).unwrap_or(0.0));
        }
        assert!(highest <= FRAC_PI_2 + 0.08, "{highest}");
        assert!(rig.turn(1).unwrap_or(0.0) > FRAC_PI_2 - 0.15);
        assert_eq!(rig.source(1), Some(2));
        rig.reset();
        assert_eq!((rig.state(1), rig.hash()), initial);
        assert!(rig.paused() && rig.tick() == 0);
    }

    #[test]
    fn two_runs_from_a_reset_hash_alike() {
        let mut rig = rig(Some([-FRAC_PI_2, FRAC_PI_2]));
        let run = |rig: &mut Rig| {
            rig.reset();
            rig.impulse(1, [0.0, 1.0, 0.0], [ARM[0], 0.0, 0.0]);
            rig.resume();
            rig.run(180);
            rig.hash()
        };
        let first = run(&mut rig);
        let second = run(&mut rig);
        assert_eq!(first, second);
        assert_ne!(first, {
            rig.reset();
            rig.hash()
        });
        let mut ten = Rig::new(hinged_arms(10, &steel(), None, [1, 2])).expect("ten arms");
        let one = step_cost(&mut rig, 60);
        let tenfold = step_cost(&mut ten, 60);
        assert!(one > 0.0 && tenfold > 0.0);
    }

    #[test]
    fn pause_step_and_modes() {
        let mut rig = rig(None);
        assert_eq!(rig.run(10), 0, "paused");
        rig.step();
        assert_eq!(rig.tick(), 1, "a single step while paused");
        let mut fixture = hinged_arms(1, &steel(), None, [1, 2]);
        fixture.bodies[1].mode = Mode::Kinematic;
        let mut still = Rig::new(fixture).expect("a rig");
        still.impulse(1, [0.0, 1.0, 0.0], [ARM[0], 0.0, 0.0]);
        still.resume();
        still.run(30);
        assert_eq!(still.turn(1), Some(0.0), "a kinematic arm ignores the load");
        let mut bad = hinged_arms(1, &steel(), Some([1.0, -1.0]), [1, 2]);
        assert!(Rig::new(bad.clone()).is_err());
        bad.hinges.clear();
        bad.bodies[1].mass.kilograms = 0.0;
        assert!(Rig::new(bad).is_err());
    }
}

#[cfg(test)]
mod mate_tests {
    use super::*;

    const MATE_AXIS: [f64; 3] = [0.0, 0.0, 1.0];
    const CUBE: [f64; 3] = [0.1; 3];
    const STEEL_KG_M3: f64 = 7850.0;
    const PROBE_IMPULSE: [f64; 3] = [1.0, 1.0, 1.0];
    const PROBE_POINT: [f64; 3] = [0.1, 0.2, 0.3];
    const PART: f64 = 0.01;

    fn cube_mass() -> Mass {
        Mass::solid_box(CUBE, STEEL_KG_M3, "steel 7850 kg/m³".into())
    }

    fn mated(kind: JointKind, limits: Option<[f64; 2]>) -> Rig {
        let body = |name: &str, mode, at: [f64; 3], half: [f64; 3], mass: Mass| BodyDef {
            source: 1,
            name: name.into(),
            mode,
            half,
            at,
            turn: 0.0,
            mass,
            contact: Contact {
                friction: 0.0,
                restitution: 0.0,
            },
        };
        Rig::new(Fixture {
            bodies: vec![
                body(
                    "Base",
                    Mode::Fixed,
                    [-0.2, 0.0, 0.0],
                    [0.05; 3],
                    Mass::solid_box([0.1; 3], STEEL_KG_M3, "declared: the base is fixed".into()),
                ),
                body("Cube", Mode::Dynamic, [0.0; 3], [0.05; 3], cube_mass()),
            ],
            hinges: Vec::new(),
            mates: vec![MateDef {
                name: format!("{} mate", kind.name()),
                bodies: [0, 1],
                kind,
                anchors: [[0.2, 0.0, 0.0], [0.0; 3]],
                axes: [MATE_AXIS; 2],
                limits,
            }],
            gravity: [0.0; 3],
            step: 1.0 / 120.0,
        })
        .expect("a mated rig")
    }

    fn probe(rig: &mut Rig) -> [f64; 6] {
        rig.reset();
        rig.impulse(1, PROBE_IMPULSE, PROBE_POINT);
        rig.resume();
        rig.run(1);
        let s = rig.state(1).expect("the mated cube");
        [
            s.velocity[0],
            s.velocity[1],
            s.velocity[2],
            s.spin[0],
            s.spin[1],
            s.spin[2],
        ]
    }

    fn free_cube() -> [f64; 6] {
        let m = cube_mass();
        let [x, y, z] = PROBE_POINT;
        let [a, b, c] = PROBE_IMPULSE;
        let moment = [y * c - z * b, z * a - x * c, x * b - y * a];
        [
            a / m.kilograms,
            b / m.kilograms,
            c / m.kilograms,
            moment[0] / m.inertia[0],
            moment[1] / m.inertia[1],
            moment[2] / m.inertia[2],
        ]
    }

    fn world_freedoms(kind: JointKind) -> [bool; 6] {
        let [slide_along, slide_across, _, turn_about, turn_across, _] = kind.freedoms();
        [
            slide_across,
            slide_across,
            slide_along,
            turn_across,
            turn_across,
            turn_about,
        ]
    }

    fn assert_freedoms(kind: JointKind, measured: [f64; 6], free: [bool; 6]) {
        let whole = free_cube();
        let names = ["slide x", "slide y", "slide z", "turn x", "turn y", "turn z"];
        for (((&got, &unheld), &is_free), name) in
            measured.iter().zip(&whole).zip(&free).zip(names)
        {
            let span = PART * unheld.abs();
            if is_free {
                assert!(
                    (got - unheld).abs() <= span,
                    "a {} mate must leave {name} free: {got} against the free cube's {unheld}",
                    kind.name()
                );
            } else {
                assert!(
                    got.abs() <= span,
                    "a {} mate must remove {name}: {got} is left of the free cube's {unheld}",
                    kind.name()
                );
            }
        }
    }

    fn extremes(
        rig: &mut Rig,
        impulse: [f64; 3],
        point: [f64; 3],
        steps: u32,
        read: impl Fn(&Rig) -> f64,
    ) -> (f64, f64) {
        rig.reset();
        rig.impulse(1, impulse, point);
        rig.resume();
        let (mut low, mut high) = (0.0_f64, 0.0_f64);
        for _ in 0..steps {
            rig.run(1);
            let value = read(rig);
            low = low.min(value);
            high = high.max(value);
        }
        (low, high)
    }

    fn turn_x(rig: &Rig) -> f64 {
        let q = rig.state(1).expect("the mated cube").rotation;
        2.0 * q[0].atan2(q[3])
    }

    fn slide_z(rig: &Rig) -> f64 {
        rig.state(1).expect("the mated cube").at[2]
    }

    #[test]
    fn a_fixed_mate_removes_every_freedom() {
        assert_eq!(world_freedoms(JointKind::Fixed), [false; 6]);
        let mut rig = mated(JointKind::Fixed, None);
        assert_freedoms(JointKind::Fixed, probe(&mut rig), [false; 6]);
        let (low, high) = extremes(&mut rig, [0.0, 0.0, 2.0], [0.0; 3], 120, slide_z);
        assert!(
            high <= 1e-3 && low >= -1e-3,
            "a fixed mate holds its body still: {low} to {high} m"
        );
    }

    #[test]
    fn a_prismatic_mate_slides_along_its_axis_and_never_turns() {
        let kind = JointKind::Prismatic;
        assert_eq!(
            world_freedoms(kind),
            [false, false, true, false, false, false],
            "one slide along the axis and nothing else"
        );
        let mut rig = mated(kind, None);
        assert_freedoms(kind, probe(&mut rig), world_freedoms(kind));

        let mut limited = mated(kind, Some([-0.05, 0.05]));
        let (_, high) = extremes(&mut limited, [0.0, 0.0, 2.0], [0.0; 3], 120, slide_z);
        assert!((0.045..=0.058).contains(&high), "the far stop: {high} m");
        let (low, _) = extremes(&mut limited, [0.0, 0.0, -2.0], [0.0; 3], 120, slide_z);
        assert!((-0.058..=-0.045).contains(&low), "the near stop: {low} m");
    }

    #[test]
    fn a_cylindrical_mate_slides_and_turns_about_one_axis_alone() {
        let kind = JointKind::Cylindrical;
        assert_eq!(
            world_freedoms(kind),
            [false, false, true, false, false, true],
            "one slide along the axis and one turn about that same axis"
        );
        let mut rig = mated(kind, None);
        assert_freedoms(kind, probe(&mut rig), world_freedoms(kind));

        let mut limited = mated(kind, Some([-0.05, 0.05]));
        let (_, high) = extremes(&mut limited, [0.0, 0.0, 2.0], [0.0; 3], 120, slide_z);
        assert!((0.045..=0.058).contains(&high), "the far stop: {high} m");
        let (low, _) = extremes(&mut limited, [0.0, 0.0, -2.0], [0.0; 3], 120, slide_z);
        assert!((-0.058..=-0.045).contains(&low), "the near stop: {low} m");
        let read = |rig: &Rig| rig.turn(1).expect("the mated cube");
        let turned = extremes(&mut limited, [0.0, 0.2, 0.0], [0.1, 0.0, 0.0], 240, read);
        assert!(
            turned.0 < -0.5 || turned.1 > 0.5,
            "a slide stop must not bind the turn: {turned:?} rad"
        );
    }

    #[test]
    fn a_planar_mate_moves_in_its_plane_and_turns_about_its_normal() {
        let kind = JointKind::Planar;
        assert_eq!(
            world_freedoms(kind),
            [true, true, false, false, false, true],
            "two slides across the normal and one turn about it"
        );
        let mut rig = mated(kind, None);
        assert_freedoms(kind, probe(&mut rig), world_freedoms(kind));

        let mut limited = mated(kind, Some([-0.5, 0.5]));
        let spin = |sign: f64| [0.0, 0.1 * sign, 0.0];
        let read = |rig: &Rig| rig.turn(1).expect("the mated cube");
        let (_, high) = extremes(&mut limited, spin(1.0), [0.1, 0.0, 0.0], 240, read);
        assert!((0.47..=0.56).contains(&high), "the upper stop: {high} rad");
        let (low, _) = extremes(&mut limited, spin(-1.0), [0.1, 0.0, 0.0], 240, read);
        assert!((-0.56..=-0.47).contains(&low), "the lower stop: {low} rad");
    }

    #[test]
    fn a_spherical_mate_turns_about_three_axes_and_never_slides() {
        let kind = JointKind::Spherical;
        assert_eq!(
            world_freedoms(kind),
            [false, false, false, true, true, true],
            "three turns about the anchor and no slide at all"
        );
        let mut rig = mated(kind, None);
        assert_freedoms(kind, probe(&mut rig), world_freedoms(kind));

        let mut limited = mated(kind, Some([-0.5, 0.5]));
        let swing = |sign: f64| [0.0, 0.1 * sign, 0.0];
        let (_, high) = extremes(&mut limited, swing(-1.0), [0.0, 0.0, 0.1], 240, turn_x);
        assert!((0.47..=0.56).contains(&high), "one side: {high} rad");
        let (low, _) = extremes(&mut limited, swing(1.0), [0.0, 0.0, 0.1], 240, turn_x);
        assert!((-0.56..=-0.47).contains(&low), "the other: {low} rad");
    }

    #[test]
    fn a_mate_is_refused_before_a_world_is_built_from_it() {
        let mut zero = mated(JointKind::Revolute, None).fixture().clone();
        zero.mates[0].axes[1] = [0.0; 3];
        assert!(matches!(Rig::new(zero), Err(Refused::Invalid(_))));
        let mut crossed = mated(JointKind::Prismatic, None).fixture().clone();
        crossed.mates[0].limits = Some([0.05, -0.05]);
        assert!(matches!(Rig::new(crossed), Err(Refused::Invalid(_))));
        let mut absent = mated(JointKind::Spherical, None).fixture().clone();
        absent.mates[0].bodies = [0, 9];
        assert!(matches!(Rig::new(absent), Err(Refused::Invalid(_))));
    }

    #[test]
    fn a_revolute_mate_and_a_revolute_hinge_turn_alike() {
        let kind = JointKind::Revolute;
        assert_eq!(
            world_freedoms(kind),
            [false, false, false, false, false, true],
            "one turn about the axis and nothing else"
        );
        let mut rig = mated(kind, None);
        assert_freedoms(kind, probe(&mut rig), world_freedoms(kind));
        let mut limited = mated(kind, Some([-0.5, 0.5]));
        let read = |rig: &Rig| rig.turn(1).expect("the mated cube");
        let (_, high) = extremes(&mut limited, [0.0, 0.1, 0.0], [0.1, 0.0, 0.0], 240, read);
        assert!((0.47..=0.56).contains(&high), "the upper stop: {high} rad");
        let (low, _) = extremes(&mut limited, [0.0, -0.1, 0.0], [0.1, 0.0, 0.0], 240, read);
        assert!((-0.56..=-0.47).contains(&low), "the lower stop: {low} rad");
    }
}
