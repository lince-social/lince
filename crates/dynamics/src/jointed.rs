//! A bounded rigid world with joints (Workspace 18.T01, D18.1, D18.3, D18.4, D18.8, stage 126):
//! bodies with an explicit mode, mass and inertia with their provenance, contact parameters, and
//! joints with limits, on the Rapier engine of this crate, at a fixed step.
//!
//! A fixture carries its joints in two lists, because they answer two different questions. A
//! [`HingeDef`] is the revolute pin this module was built on and the one [`driven`] drives, and
//! it is what [`hinged_arms`] puts up. A [`MateDef`] is an assembly mate of any of the six
//! [`JointKind`]s, which is what a motion study's mates become. Both end up as impulse joints of
//! the same world, the hinges first.
//!
//! A [`Rig`] is built from a [`Fixture`] (plain data: each body names the source it came from, so
//! a running body is traced back to its placement) and runs, pauses, steps once and resets.
//! Reset rebuilds the world from the fixture, so the initial state comes back exactly and two runs
//! of the same commands from a reset end in the same state ([`Rig::hash`]): a world is a function
//! of its fixture and its command log at a fixed step (D18.3). Rapier's enhanced determinism is
//! off, so the same state is claimed on one machine and build, not across machines.
//!
//! [`study`] extends this to a motion study of an edited assembly (Ailuros 08): one body per
//! occurrence, one constraint per mate, mass and inertia moved into the study's reference frame
//! once, the time step and contact parameters saved for `experiments/`, checkpoints keyed to the
//! assembly, solver and inputs, and the reactions and power 17 and 07 take. It commands nothing:
//! its inputs are prescribed motions and torques, never a drive.
//!
//! Lengths are metres, masses kilograms, inertias kg·m², angles radians, impulses N·s.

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

/// A value into rapier's precision.
#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
fn r(x: f64) -> Real {
    x as Real
}

/// A value out of rapier's precision.
#[allow(clippy::unnecessary_cast, reason = "Real is f64 or f32, by feature")]
fn f(x: Real) -> f64 {
    x as f64
}

fn v(x: [f64; 3]) -> Vector {
    Vector::new(r(x[0]), r(x[1]), r(x[2]))
}

/// How a body moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Moved by forces, contacts and joints.
    Dynamic,
    /// Moved only by its owner (forces and impulses do nothing).
    Kinematic,
    /// Never moves.
    Fixed,
}

/// A body's mass and inertia, with where they came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Mass {
    pub kilograms: f64,
    /// Principal moments about the centre of mass, along the body's axes.
    pub inertia: [f64; 3],
    /// Where the numbers came from (a material's evidence, a declaration).
    pub provenance: String,
}

impl Mass {
    /// A solid box of `size` (full lengths) at `density` kg/m³.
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

/// Contact parameters of a body's collider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub friction: f64,
    pub restitution: f64,
}

/// One body of a fixture: a box.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyDef {
    /// The source it came from (a placement's id), traced back while it runs.
    pub source: u128,
    pub name: String,
    pub mode: Mode,
    /// Half its lengths.
    pub half: [f64; 3],
    /// Its centre, and its turn about z, at the start.
    pub at: [f64; 3],
    pub turn: f64,
    pub mass: Mass,
    pub contact: Contact,
}

/// A revolute joint between two bodies of a fixture.
#[derive(Clone, Debug, PartialEq)]
pub struct HingeDef {
    pub name: String,
    /// The bodies, by index: the first is the base.
    pub bodies: [usize; 2],
    /// The hinge's point in each body's frame.
    pub anchors: [[f64; 3]; 2],
    /// Its axis, the same in both frames.
    pub axis: [f64; 3],
    /// Its limits, radians.
    pub limits: Option<[f64; 2]>,
}

/// What a mate removes between two bodies.
///
/// Every kind reads its freedoms against the mate's **first axis**, the one [`MateDef::axes`]
/// states in each body's own frame: a revolute mate turns about it, a prismatic mate slides
/// along it, a cylindrical mate does both, a planar mate takes it as the plane's normal — so
/// the two free slides lie across it and the free turn is about it — and a fixed and a
/// spherical mate do not use it except to orient their stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
    /// Nothing is free: all six degrees of freedom are removed.
    Fixed,
    /// One turn about the axis.
    Revolute,
    /// One slide along the axis.
    Prismatic,
    /// One slide along the axis and one turn about the same axis.
    Cylindrical,
    /// Two slides across the axis and one turn about it: a body lying on a plane whose normal
    /// is the axis.
    Planar,
    /// Three turns about the anchor and no slide: a ball joint.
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

    /// The degrees of freedom the kind removes, in the solver's joint frame, where the mate's
    /// first axis is the local **x**: rapier leaves `ANG_X` free for a revolute joint
    /// (`FREE_REVOLUTE_AXES`) and `LIN_X` for a prismatic one (`FREE_PRISMATIC_AXES`), so one
    /// axis per body is all a mate has to state.
    ///
    /// Four of the six are rapier's own named sets. Rapier has no cylindrical or planar
    /// builder, so both are written from the revolute set: a cylindrical mate is a revolute
    /// mate with the slide along its axis freed, and a planar mate is a revolute mate about the
    /// plane's normal with the two slides across that normal freed.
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

    /// The axes one pair of travel stops binds, in the same joint frame. See
    /// [`MateDef::limits`] for why each kind takes the ones it does.
    fn limited(self) -> &'static [JointAxis] {
        match self {
            JointKind::Fixed => &[],
            JointKind::Revolute | JointKind::Planar => &[JointAxis::AngX],
            JointKind::Prismatic | JointKind::Cylindrical => &[JointAxis::LinX],
            JointKind::Spherical => &[JointAxis::AngY, JointAxis::AngZ],
        }
    }

    /// Which motions the kind leaves free, as
    /// `[slide along the axis, slide across it, slide across it, turn about the axis, turn
    /// across it, turn across it]`, read in the mate's own axes: the complement of the solver
    /// axes it locks, so the two can never say different things.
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

/// One mate of a fixture: a joint of a named kind between two bodies, in the paired local frames
/// the mate acts in.
#[derive(Clone, Debug, PartialEq)]
pub struct MateDef {
    pub name: String,
    /// The bodies, by index: the first is the base.
    pub bodies: [usize; 2],
    pub kind: JointKind,
    /// The mate's point in each body's own frame.
    pub anchors: [[f64; 3]; 2],
    /// The mate's first axis in each body's own frame. The pair is what makes the two frames a
    /// pair: each body states the axis in its own terms and the joint holds the two together.
    pub axes: [[f64; 3]; 2],
    /// The travel stops of the one axis the kind puts them on, or none. Radians for a turn,
    /// metres for a slide:
    ///
    /// - [`JointKind::Revolute`]: the turn, radians. A range wider than a full turn is no
    ///   limit at all, because the angle is read from the bodies' relative rotation and does
    ///   not count revolutions.
    /// - [`JointKind::Prismatic`]: the slide, metres.
    /// - [`JointKind::Cylindrical`]: the slide, metres. A pin in a bore has an end stop at each
    ///   end of its travel and turns without one.
    /// - [`JointKind::Planar`]: the turn about the normal, radians. The two free slides are
    ///   bounded by how far the plane itself reaches, not by the mate, and one pair of stops
    ///   could not say which of the two it binds.
    /// - [`JointKind::Spherical`]: the swing across the axis, radians, on both of the axes
    ///   across it — a cone about the mate's axis, with the twist about it left free. One pair
    ///   of stops cannot describe three independent turns, and what a ball joint states is its
    ///   cone.
    /// - [`JointKind::Fixed`]: nothing. Nothing is free, so stops have nothing to bind and are
    ///   ignored.
    pub limits: Option<[f64; 2]>,
}

/// What a rig is built from.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub bodies: Vec<BodyDef>,
    /// The revolute pins: the shorthand this module was built on, which [`driven`] drives.
    pub hinges: Vec<HingeDef>,
    /// The assembly mates, of any [`JointKind`]. They enter the world after the hinges, so a
    /// caller that walks the world's joints beside `hinges` still meets its own pins first.
    pub mates: Vec<MateDef>,
    pub gravity: [f64; 3],
    /// The fixed step, seconds.
    pub step: f64,
}

/// The most bodies a rig takes.
pub const MAX_BODIES: usize = 4096;

/// Why a fixture is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    TooMany,
    /// A body or hinge whose numbers are not finite, positive where they must be, or that names
    /// a body that is not there.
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

/// Checks a fixture before a world is built from it.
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
        // Each body states the axis in its own frame, and each must be a direction: the frames
        // are completed from it, so a zero or non-finite axis has no frame to complete.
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

/// The rapier joint one mate becomes.
///
/// Four kinds have a builder of their own. A cylindrical and a planar mate have none in rapier,
/// so they are [`GenericJointBuilder`]s locking exactly the axes
/// [`JointKind::locked_axes`] names. The stops go on afterwards through the one call every
/// dedicated builder's own `limits` makes, so the two can never drift apart.
///
/// The anchors stay the paired local points they were given, and the two axes stay a pair: each
/// body's frame is completed from its own axis, so a mate whose two bodies state the axis
/// differently is held the way it was authored rather than the way the first body sees it.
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

/// One body's state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyState {
    pub at: [f64; 3],
    /// Its rotation, `[x, y, z, w]`.
    pub rotation: [f64; 4],
    pub velocity: [f64; 3],
    pub spin: [f64; 3],
}

/// A running rigid world.
pub struct Rig {
    fixture: Fixture,
    world: PhysicsWorld,
    handles: Vec<RigidBodyHandle>,
    /// Each body's state before the last step: what [`Rig::constraint_wrench`] balances against.
    before: Vec<Option<BodyState>>,
    tick: u64,
    paused: bool,
}

fn build(fixture: &Fixture) -> (PhysicsWorld, Vec<RigidBodyHandle>) {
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
        let collider = ColliderBuilder::cuboid(r(b.half[0]), r(b.half[1]), r(b.half[2]))
            .density(r(0.0))
            .friction(r(b.contact.friction))
            .restitution(r(b.contact.restitution))
            .build();
        world
            .colliders
            .insert_with_parent(collider, handle, &mut world.bodies);
        // Rapier derives a body's effective mass, inertia and world centre of mass only at the
        // next step or on request: without this, the fixture's load at tick zero (an impulse
        // before any step) would meet a zero inverse mass and turn nothing.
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
    // The mates follow the hinges, so a caller that walks the world's joints beside `hinges`
    // meets its own pins in their own order first.
    for m in &fixture.mates {
        let (Some(a), Some(b)) = (handles.get(m.bodies[0]), handles.get(m.bodies[1])) else {
            continue;
        };
        world.impulse_joints.insert(*a, *b, mate_joint(m), true);
    }
    (world, handles)
}

impl Rig {
    /// A world built from `fixture`, at tick zero, paused.
    pub fn new(fixture: Fixture) -> Result<Rig, Refused> {
        check(&fixture)?;
        let (world, handles) = build(&fixture);
        Ok(Rig {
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

    /// Steps taken since the build or the last reset.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Back to the fixture's initial state, tick zero, paused.
    pub fn reset(&mut self) {
        let (world, handles) = build(&self.fixture);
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

    /// One fixed step, paused or not (a single step).
    pub fn step(&mut self) {
        self.before = (0..self.handles.len()).map(|i| self.state(i)).collect();
        self.world.step();
        self.tick = self.tick.saturating_add(1);
    }

    /// `steps` fixed steps while running; nothing while paused. How many were taken.
    pub fn run(&mut self, steps: u32) -> u32 {
        if self.paused {
            return 0;
        }
        for _ in 0..steps {
            self.step();
        }
        steps
    }

    /// The fixture's load: an impulse on body `body` at `point` (in the root frame).
    pub fn impulse(&mut self, body: usize, impulse: [f64; 3], point: [f64; 3]) {
        if let Some(rb) = self
            .handles
            .get(body)
            .and_then(|h| self.world.bodies.get_mut(*h))
        {
            rb.apply_impulse_at_point(v(impulse), v(point), true);
        }
    }

    /// An external angular impulse about a fixed hinge. Return the applied
    /// root-frame linear impulse, N·s. The resulting motion must be measured
    /// after constraint resolution. Floating bases require a distinct couple
    /// or actuator model.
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

    /// Body `body`'s state.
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

    /// The wrench every joint and contact together applied to body `body` over the last step,
    /// read in the root frame: `[fx, fy, fz, mx, my, mz]`, newtons and newton-metres, the moment
    /// taken about the root frame's origin. `None` before the first step and for a body that is
    /// not dynamic.
    ///
    /// It is the body's own Newton–Euler balance over the step, not a re-reading of the
    /// solver's internal impulses (rapier orthogonalises a joint's rows before it solves them,
    /// so a row's impulse is not the force along that row's axis): the change of momentum less
    /// what gravity gave, and the change of angular momentum about the centre of mass, both over
    /// the step. It is exact for the step's average, whatever the solver did inside it.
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
            // The body's principal inertia turned into the root frame: R diag(I) Rᵀ ω.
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
        // The centre over the step, where the average force acted.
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

    /// The reaction mate `mate` applied over the last step to its one dynamic side, read like
    /// [`Rig::constraint_wrench`]: the support reaction a static solve reports, from the moving
    /// world.
    ///
    /// `None` when it cannot be told apart from the rest: before the first step, when neither or
    /// both sides are dynamic, or when the dynamic side is also held by another joint or touches
    /// another collider. A reaction is then never guessed by splitting a total.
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

    /// Whether body `body`'s collider touches another one now.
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

    /// Body `body`'s turn about z, radians in (−π, π].
    pub fn turn(&self, body: usize) -> Option<f64> {
        let q = self.state(body)?.rotation;
        Some(2.0 * q[2].atan2(q[3]))
    }

    /// The source body `body` came from.
    pub fn source(&self, body: usize) -> Option<u128> {
        self.fixture.bodies.get(body).map(|b| b.source)
    }

    /// A hash of every body's state and the tick (FNV-1a over their bits).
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

/// The step cost of a rig: mean nanoseconds over `steps` steps from its current state.
pub fn step_cost(rig: &mut Rig, steps: u32) -> f64 {
    let started = std::time::Instant::now();
    for _ in 0..steps {
        rig.step();
    }
    started.elapsed().as_nanos() as f64 / f64::from(steps.max(1))
}

/// The hinged arm fixture's bar: 400 × 50 × 30 mm.
pub const ARM: [f64; 3] = [0.4, 0.05, 0.03];

/// `count` copies of a hinged arm, a metre apart along y: a fixed base and an arm on a revolute
/// joint about z at its end, its limits `limits`, its mass `mass`. Body `2k` is base `k`, body
/// `2k + 1` its arm. `sources` are the base's and the arm's.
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

/// The arm's moment of inertia about its hinge (the reference): its own about z plus the parallel
/// axis term of its centre half its length away.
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

    /// Completion check 1: the fixture load (1 N·s at the arm's tip) turns the arm at the
    /// reference rate about its hinge, and its limit stops it; reset recovers the initial state.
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

    /// Completion check 2: two runs from a reset give the same state hash.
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
        // The step cost at the fixture's size and at ten times its bodies.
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

/// The six mate kinds as rapier joints, each checked by what it lets a body do and by what it
/// takes away.
///
/// One cube, one mate, one probe. The cube is a 100 mm steel block in free space — no gravity,
/// no contact — held to a fixed base by the mate alone, and the mate acts **at the cube's own
/// centre of mass**: every constraint impulse then passes through the centre, so it changes no
/// angular momentum, and the motion a free body would have can be written down exactly instead
/// of being approximated. The probe is one newton-second along each axis applied 100, 200 and
/// 300 mm from that centre, which excites all three slides and all three turns at once, so one
/// step answers the whole six-component question: what the mate frees must match the free
/// body's own answer, and what it holds must be gone.
#[cfg(test)]
mod mate_tests {
    use super::*;

    /// The mate's first axis throughout: the world's z, so [`Rig::turn`] reads the turn about
    /// it directly.
    const MATE_AXIS: [f64; 3] = [0.0, 0.0, 1.0];
    /// The cube: 100 mm of steel, so 7.850 kg and 0.013083 kg·m² about each of its own axes.
    const CUBE: [f64; 3] = [0.1; 3];
    const STEEL_KG_M3: f64 = 7850.0;
    /// One newton-second along each axis, applied at this point of the cube's own frame.
    const PROBE_IMPULSE: [f64; 3] = [1.0, 1.0, 1.0];
    const PROBE_POINT: [f64; 3] = [0.1, 0.2, 0.3];
    /// How far a held component may stand from zero, and a free one from the free body's own
    /// answer: one part in a hundred of that answer.
    const PART: f64 = 0.01;

    fn cube_mass() -> Mass {
        Mass::solid_box(CUBE, STEEL_KG_M3, "steel 7850 kg/m³".into())
    }

    /// A cube on one mate to a fixed base, in free space. The base stands 200 mm along −x and
    /// the mate acts at the world origin, which is the cube's centre.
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

    /// The cube's six velocity components one step after the probe, from a reset.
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

    /// The same six components for a cube nothing holds: the probe's impulse over the mass, and
    /// its moment about the centre over each principal moment.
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

    /// The kind's freedoms as world axes, for a mate whose first axis is [`MATE_AXIS`]: the
    /// mate's first axis is the world's z and its other two are the world's x and y, which no
    /// kind here tells apart.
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

    /// Asserts the mate answered the probe with exactly the freedoms `free` claims: every free
    /// component within [`PART`] of the free cube's own answer, every held one below [`PART`]
    /// of it.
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

    /// The cube's least and greatest reading of `read` over `steps` steps, from a reset, after
    /// one `impulse` at the cube's centre or at `point`.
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

    /// The cube's turn about the world's x, radians, for a rotation that stays on that axis.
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
        // It is held by its own builder's six locks, not by a hinge pinched to zero width: a
        // zero-width turn limit still leaves the solver an axis to drift along, and this does
        // not. A second of pushing moves it nowhere.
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

        // Its stops are metres of travel, and they hold at both ends. The push is 2 N·s, so
        // 0.255 m/s, which would run 0.255 m in a second against a 0.050 m stop.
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

        // Its stops are the slide's, at both ends; the turn keeps none, as a pin in a bore
        // turns without end.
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

        // Its stops are radians about the normal, and they hold at both ends. The couple is
        // 0.01 N·m·s, so 0.76 rad/s, which would turn 1.5 rad in two seconds against 0.5 rad.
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

        // Its stops are the swing across the mate's axis — a cone about it — and they hold on
        // both sides. The couple is 0.01 N·m·s about the world's x, a pure swing.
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
