//! A bounded rigid world with joints (Workspace 18.T01, D18.1, D18.3, D18.4, D18.8, stage 126):
//! bodies with an explicit mode, mass and inertia with their provenance, contact parameters, and
//! revolute joints with limits, on the Rapier engine of this crate, at a fixed step.
//!
//! A [`Rig`] is built from a [`Fixture`] (plain data: each body names the source it came from, so
//! a running body is traced back to its placement) and runs, pauses, steps once and resets.
//! Reset rebuilds the world from the fixture, so the initial state comes back exactly and two runs
//! of the same commands from a reset end in the same state ([`Rig::hash`]): a world is a function
//! of its fixture and its command log at a fixed step (D18.3). Rapier's enhanced determinism is
//! off, so the same state is claimed on one machine and build, not across machines.
//!
//! Lengths are metres, masses kilograms, inertias kg·m², angles radians, impulses N·s.

pub mod driven;

#[cfg(feature = "f32")]
use rapier3d as rp;
#[cfg(not(feature = "f32"))]
use rapier3d_f64 as rp;
use rp::dynamics::{
    IntegrationParameters, MassProperties, RevoluteJointBuilder, RigidBodyBuilder, RigidBodyHandle,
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

/// What a rig is built from.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub bodies: Vec<BodyDef>,
    pub hinges: Vec<HingeDef>,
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
    Ok(())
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
