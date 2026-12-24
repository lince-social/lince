//! A motion study of an edited assembly (Ailuros 08 "The moving computer":
//! `institute/trails/final/ailuros/08-dynamics.lingua`), on the Rapier integration this module
//! already carries.
//!
//! ```text
//!  an assembly's occurrences (05) with mass properties from 04 and 06
//!      │  one occurrence → one body            one mate → one constraint
//!      ▼
//!  to_frame(..)  ── mass and inertia into the study's reference frame, ONCE ──► Transformed
//!      │
//!      ├── to_fixture(..) ──► jointed::Fixture ──► jointed::Rig (Rapier), stepped at step_ns
//!      ├── statics(..) ─────► Reactions, solved without the integrator: the oracle a test needs
//!      └── RollingBase ────► the ideal rolling kinematics the two travel limits are checked on
//!             │
//!             ▼
//!  Reactions::power_w / losses_by_location ──► 17 (coupled experiment) and 07 (loads and heat)
//! ```
//!
//! What this module deliberately does **not** have: a drive command. [`Input`] is a prescribed
//! joint motion or a joint torque against a clock, so the first coupled run needs no controller
//! (08: "Use prescribed drive inputs until 17 and 18 connect the electronics and controller").
//! No physical drive command exists in this crate, and nothing here can reach a device: a value
//! computed here is a prediction, and a prediction is not an output.
//!
//! Three guards worth naming:
//!
//! - **One transform, once.** [`to_frame`] moves every body's centre and inertia tensor into the
//!   study's reference frame and stamps the frame onto each body. Running it again on the same
//!   bodies is refused with [`Error::AlreadyInFrame`] — the bug it guards against is a second
//!   pass that rotates the inertia twice and translates the centre twice, which no later check
//!   would catch because the result is still a plausible inertia.
//! - **A checkpoint is keyed.** [`Checkpoint::accepts`] compares the assembly hash, the solver
//!   and the inputs hash, and names which one differs. Swapping a pod changes the assembly hash,
//!   so the old checkpoint is rejected rather than silently reused on a different machine.
//! - **A loss is sent once.** [`Reactions::losses_by_location`] merges losses at the same point,
//!   so 07 cannot be handed the same heat twice.
//!
//! Lengths are metres, masses kilograms, inertias kg·m², forces newtons, moments N·m, angles
//! radians, power watts, and time is integer nanoseconds.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use lince_scene::ids::SlotId;
use serde::{Deserialize, Serialize};

use super::{BodyDef, Contact as BodyContact, Fixture, JointKind, Mass, MateDef, Mode};

/// The version this module writes into `experiments/`.
pub const SCHEMA: &str = "lince.motion-study/1";
/// The package directory a study is saved in.
pub const EXPERIMENTS: &str = "experiments";
/// How far a basis may stand from orthonormal and still be taken as a frame.
pub const ORTHONORMAL_TOLERANCE: f64 = 1e-9;
/// How large an off-diagonal inertia term may be, relative to the trace, for the tensor to be
/// taken as principal about the body's own axes.
pub const PRINCIPAL_TOLERANCE: f64 = 1e-9;
/// The most reaction unknowns a static solve takes.
pub const MAX_UNKNOWNS: usize = 64;

/// A reference frame: an origin and three axes in the common frame the assembly is read in.
///
/// `basis[i]` is the frame's i-th axis expressed in the common frame, so a point `p` of this
/// frame stands at `origin_m + Σ basis[i] · p[i]` in the common one.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub name: String,
    pub origin_m: [f64; 3],
    pub basis: [[f64; 3]; 3],
}

impl Frame {
    /// The common frame itself: the origin and the axes everything else is read against.
    pub fn common(name: &str) -> Frame {
        Frame {
            name: name.into(),
            origin_m: [0.0; 3],
            basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        }
    }

    /// The same axes, moved to `origin_m`.
    pub fn at(name: &str, origin_m: [f64; 3]) -> Frame {
        Frame {
            origin_m,
            ..Frame::common(name)
        }
    }

    /// Whether the axes are orthonormal within [`ORTHONORMAL_TOLERANCE`]. A frame that is not
    /// cannot carry an inertia tensor across without changing it.
    pub fn orthonormal(&self) -> bool {
        if self.origin_m.iter().any(|v| !v.is_finite()) {
            return false;
        }
        for i in 0..3 {
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                let got = dot(self.basis[i], self.basis[j]);
                if !got.is_finite() || (got - want).abs() > ORTHONORMAL_TOLERANCE {
                    return false;
                }
            }
        }
        true
    }

    /// `point`, read in this frame, as a point of the common frame.
    pub fn to_common(&self, point: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| {
            self.origin_m[k]
                + self.basis[0][k] * point[0]
                + self.basis[1][k] * point[1]
                + self.basis[2][k] * point[2]
        })
    }

    /// `point`, read in the common frame, as a point of this frame.
    pub fn from_common(&self, point: [f64; 3]) -> [f64; 3] {
        let d: [f64; 3] = std::array::from_fn(|k| point[k] - self.origin_m[k]);
        std::array::from_fn(|i| dot(self.basis[i], d))
    }

    /// This frame's `axis`-th direction in the common frame.
    pub fn axis(&self, axis: usize) -> [f64; 3] {
        self.basis[axis.min(2)]
    }
}

/// One rigid body of a motion study, and the occurrence it stands for.
///
/// `occurrence` is the placement path from the document's root to the part, so a body is traced
/// back to the thing a person edited, and two instances of the same definition are two bodies.
/// `centre_m` and `inertia_kg_m2` are read in [`BodySpec::frame`]; the inertia is about the
/// centre of mass, along that frame's axes.
///
/// A body of zero mass is the study's **ground**: the floor, the bench, the world. It never
/// moves, carries no weight of its own, and a mate to it is a support whose reaction
/// [`statics`] solves for.
#[derive(Clone, Debug, PartialEq)]
pub struct BodySpec {
    pub occurrence: Vec<SlotId>,
    pub mass_kg: f64,
    pub inertia_kg_m2: [[f64; 3]; 3],
    pub centre_m: [f64; 3],
    pub frame: Frame,
}

impl BodySpec {
    /// A point mass at `centre_m` in `frame`, with no inertia of its own: the simplest body a
    /// synthetic check needs.
    pub fn point(occurrence: Vec<SlotId>, mass_kg: f64, centre_m: [f64; 3], frame: Frame) -> BodySpec {
        BodySpec {
            occurrence,
            mass_kg,
            inertia_kg_m2: [[0.0; 3]; 3],
            centre_m,
            frame,
        }
    }

    /// The study's ground: a massless occurrence that never moves.
    pub fn ground(occurrence: Vec<SlotId>, frame: Frame) -> BodySpec {
        BodySpec {
            occurrence,
            mass_kg: 0.0,
            inertia_kg_m2: [[0.0; 3]; 3],
            centre_m: [0.0; 3],
            frame,
        }
    }

    /// Whether this body is the study's ground.
    pub fn is_ground(&self) -> bool {
        self.mass_kg == 0.0
    }

    /// The occurrence as one number, for the body's `source` in a [`Fixture`].
    pub fn source(&self) -> u128 {
        let mut h: u128 = 0x6c5d_f4f0_1b6b_8e73_9f3a_2c41_5d8e_0b17;
        for slot in &self.occurrence {
            h ^= slot.pid().0;
            h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
        h
    }

    /// Why this body's mass properties cannot be used, if they cannot.
    pub fn invalid(&self) -> Option<&'static str> {
        if !self.mass_kg.is_finite() || self.mass_kg < 0.0 {
            return Some("mass is finite and not negative");
        }
        if self.centre_m.iter().any(|v| !v.is_finite())
            || self.inertia_kg_m2.iter().flatten().any(|v| !v.is_finite())
        {
            return Some("centre and inertia are finite");
        }
        if self.inertia_kg_m2.iter().enumerate().any(|(i, row)| row[i] < 0.0) {
            return Some("the principal moments are not negative");
        }
        None
    }

    /// The largest off-diagonal inertia term relative to the trace: zero when the tensor is
    /// principal about the body's own axes.
    pub fn off_principal(&self) -> f64 {
        let trace: f64 = (0..3).map(|i| self.inertia_kg_m2[i][i].abs()).sum();
        let worst = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .filter(|(i, j)| i != j)
            .map(|(i, j)| self.inertia_kg_m2[i][j].abs())
            .fold(0.0f64, f64::max);
        if trace > 0.0 { worst / trace } else { worst }
    }
}

/// What a mate is, as a constraint.
///
/// [`MateKind::carries`] is the mapping that matters for loads: which reaction components cross
/// the mate, in its anchor's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MateKind {
    Fixed,
    Revolute,
    Prismatic,
    Cylindrical,
    Planar,
    Spherical,
}

impl MateKind {
    pub fn name(self) -> &'static str {
        match self {
            MateKind::Fixed => "fixed",
            MateKind::Revolute => "revolute",
            MateKind::Prismatic => "prismatic",
            MateKind::Cylindrical => "cylindrical",
            MateKind::Planar => "planar",
            MateKind::Spherical => "spherical",
        }
    }

    /// Which reaction components the mate carries at its anchor, in the anchor's frame:
    /// `[fx, fy, fz, mx, my, mz]`. The free axis of the one-degree mates is the anchor's z.
    ///
    /// [`MateKind::Planar`] is the **resting contact** reading: an occurrence lying on the
    /// anchor's plane may slide in it and turn about its normal, and the plane pushes along that
    /// normal alone. A contact patch carries no moment, so the two tilts are borne by the
    /// assembly's own rigidity and not by the floor. That is what makes three wheel contacts a
    /// determinate support rather than nine unknowns for six equations.
    pub fn carries(self) -> [bool; 6] {
        match self {
            MateKind::Fixed => [true; 6],
            MateKind::Revolute => [true, true, true, true, true, false],
            MateKind::Prismatic => [true, true, false, true, true, true],
            MateKind::Cylindrical => [true, true, false, true, true, false],
            MateKind::Planar => [false, false, true, false, false, false],
            MateKind::Spherical => [true, true, true, false, false, false],
        }
    }

    /// Which motions the mate leaves free, in the same order: the complement of
    /// [`MateKind::carries`], for the Inspector.
    pub fn freedoms(self) -> [bool; 6] {
        self.carries().map(|held| !held)
    }

    /// The joint of the rigid world this mate is, one for one.
    ///
    /// The two name the same six things and differ only in which axis they read freedoms
    /// against: a study reads them against the anchor's z, a [`JointKind`] against the mate's
    /// first axis, and [`to_fixture`] hands the one over as the other.
    pub fn joint(self) -> JointKind {
        match self {
            MateKind::Fixed => JointKind::Fixed,
            MateKind::Revolute => JointKind::Revolute,
            MateKind::Prismatic => JointKind::Prismatic,
            MateKind::Cylindrical => JointKind::Cylindrical,
            MateKind::Planar => JointKind::Planar,
            MateKind::Spherical => JointKind::Spherical,
        }
    }
}

/// One constraint of a motion study, and the mate it stands for.
///
/// `a` and `b` index the study's bodies. Both anchors are read in the study's **reference**
/// frame, the one [`to_frame`] put the bodies in; `anchor.origin_m` is where the mate acts and
/// `anchor.basis` gives the axes [`MateKind::carries`] is read against. `limits` are the free
/// axis's travel stops: radians for a turn, metres for a slide.
#[derive(Clone, Debug, PartialEq)]
pub struct ConstraintSpec {
    pub a: usize,
    pub b: usize,
    pub kind: MateKind,
    pub anchor_a: Frame,
    pub anchor_b: Frame,
    pub limits: Option<(f64, f64)>,
}

impl ConstraintSpec {
    /// A mate of `kind` between `a` and `b`, both anchored at `at_m` with the reference frame's
    /// axes.
    pub fn at(a: usize, b: usize, kind: MateKind, at_m: [f64; 3]) -> ConstraintSpec {
        ConstraintSpec {
            a,
            b,
            kind,
            anchor_a: Frame::at("anchor a", at_m),
            anchor_b: Frame::at("anchor b", at_m),
            limits: None,
        }
    }
}

/// What a transform into a reference frame did, kept so that the study can say the mass
/// properties were moved and say it once.
#[derive(Clone, Debug, PartialEq)]
pub struct Transformed {
    /// The frame everything is now read in.
    pub into: String,
    /// How many bodies were moved.
    pub bodies: usize,
    /// The assembly's mass, kilograms.
    pub total_mass_kg: f64,
    /// The combined centre of mass, in the target frame.
    pub centre_m: [f64; 3],
    /// The combined inertia about that centre, in the target frame.
    pub inertia_kg_m2: [[f64; 3]; 3],
}

/// Why a study, a transform or a solve was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The body is already read in the target frame: transforming it again would rotate its
    /// inertia twice and translate its centre twice.
    AlreadyInFrame { body: usize, frame: String },
    NotOrthonormal { frame: String },
    InvalidInertia { body: usize, why: &'static str },
    /// The inertia tensor is not principal about the body's axes, so it cannot be handed to the
    /// rigid world, which carries principal moments alone.
    NotPrincipal { body: usize, off_diagonal: f64 },
    NoBodies,
    /// A constraint names a body that is not in the study.
    UnknownBody { constraint: usize, body: usize },
    /// Nothing holds the assembly up.
    NoSupport,
    /// The supports cannot be solved for: redundant constraints, or a mechanism.
    Indeterminate { unknowns: usize },
    /// The supports cannot carry the applied load: the residual is what is left over.
    Unbalanced { residual: f64 },
    /// A mate whose stops the rigid world cannot carry, because the kind has no travel for
    /// them to bind. Its reaction is still solved by [`statics`], which reads no stops.
    Unsupported { kind: MateKind, why: &'static str },
    /// A saved study of another schema.
    Schema { found: String },
    /// A saved study whose units are not the ones written here: the unit the file holds and
    /// the one this version writes.
    Units {
        field: &'static str,
        found: String,
        expected: String,
    },
    Malformed(String),
    /// A study could not be read or written.
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::AlreadyInFrame { body, frame } => write!(
                f,
                "body {body} is already read in {frame}: transform the mass properties once"
            ),
            Error::NotOrthonormal { frame } => {
                write!(f, "{frame} is not an orthonormal frame")
            }
            Error::InvalidInertia { body, why } => write!(f, "body {body}: {why}"),
            Error::NotPrincipal { body, off_diagonal } => write!(
                f,
                "body {body}: the inertia is not principal about its axes ({off_diagonal:.3e} off \
                 the diagonal)"
            ),
            Error::NoBodies => f.write_str("a study has at least one body"),
            Error::UnknownBody { constraint, body } => {
                write!(f, "constraint {constraint} names body {body}, which is not here")
            }
            Error::NoSupport => f.write_str("nothing holds the assembly up"),
            Error::Indeterminate { unknowns } => write!(
                f,
                "the {unknowns} support reactions are not determinate: redundant constraints or a \
                 mechanism"
            ),
            Error::Unbalanced { residual } => {
                write!(f, "the supports cannot carry the load ({residual:.4} left over)")
            }
            Error::Unsupported { kind, why } => write!(f, "a {} mate: {why}", kind.name()),
            Error::Schema { found } => write!(f, "expected schema {SCHEMA}, found {found}"),
            Error::Units {
                field,
                found,
                expected,
            } => write!(f, "{field} is in {found}, not in {expected}"),
            Error::Malformed(why) | Error::Io(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Moves every body's mass properties into `frame`, **once**, and records what was done.
///
/// The centre of mass goes through the frames and the inertia tensor is rotated with
/// `I' = M I Mᵀ`, where `M[i][j]` is the target axis `i` against the body's axis `j`. The mass
/// itself is a scalar and does not move; what moves is where it is and how it is spread.
///
/// Running this twice is the bug it guards against: the second pass would rotate the inertia
/// again and subtract the target origin again, and the result would still look like a plausible
/// centre and a plausible inertia. Every body therefore carries the frame it is read in, and a
/// body already in the target frame is refused with [`Error::AlreadyInFrame`]. The refusal is
/// taken before anything is written, so a refused call leaves every body exactly as it was.
pub fn to_frame(bodies: &mut [BodySpec], frame: &Frame) -> Result<Transformed, Error> {
    if bodies.is_empty() {
        return Err(Error::NoBodies);
    }
    if !frame.orthonormal() {
        return Err(Error::NotOrthonormal {
            frame: frame.name.clone(),
        });
    }
    for (i, body) in bodies.iter().enumerate() {
        if body.frame.name == frame.name {
            return Err(Error::AlreadyInFrame {
                body: i,
                frame: frame.name.clone(),
            });
        }
        if !body.frame.orthonormal() {
            return Err(Error::NotOrthonormal {
                frame: body.frame.name.clone(),
            });
        }
        if let Some(why) = body.invalid() {
            return Err(Error::InvalidInertia { body: i, why });
        }
    }
    for body in bodies.iter_mut() {
        let world = body.frame.to_common(body.centre_m);
        let centre = frame.from_common(world);
        // M[i][j]: the target's axis i against the body frame's axis j.
        let m: [[f64; 3]; 3] =
            std::array::from_fn(|i| std::array::from_fn(|j| dot(frame.basis[i], body.frame.basis[j])));
        let mut rotated = [[0.0f64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                let mut sum = 0.0;
                for p in 0..3 {
                    for q in 0..3 {
                        sum += m[i][p] * body.inertia_kg_m2[p][q] * m[j][q];
                    }
                }
                rotated[i][j] = sum;
            }
        }
        body.centre_m = centre;
        body.inertia_kg_m2 = rotated;
        body.frame = frame.clone();
    }
    let total_mass_kg = bodies.iter().map(|b| b.mass_kg).sum::<f64>();
    let centre_m: [f64; 3] = if total_mass_kg > 0.0 {
        std::array::from_fn(|k| {
            bodies.iter().map(|b| b.mass_kg * b.centre_m[k]).sum::<f64>() / total_mass_kg
        })
    } else {
        [0.0; 3]
    };
    // The assembly's inertia about the combined centre: each body's own, plus its parallel-axis
    // term about that centre.
    let mut inertia = [[0.0f64; 3]; 3];
    for body in bodies.iter() {
        let d: [f64; 3] = std::array::from_fn(|k| body.centre_m[k] - centre_m[k]);
        let dd = dot(d, d);
        for i in 0..3 {
            for j in 0..3 {
                let delta = if i == j { 1.0 } else { 0.0 };
                inertia[i][j] +=
                    body.inertia_kg_m2[i][j] + body.mass_kg * (delta * dd - d[i] * d[j]);
            }
        }
    }
    Ok(Transformed {
        into: frame.name.clone(),
        bodies: bodies.len(),
        total_mass_kg,
        centre_m,
        inertia_kg_m2: inertia,
    })
}

/// Contact parameters of the study's floor and wheels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactParameters {
    /// Coulomb friction coefficient, dimensionless.
    pub friction: f64,
    /// Restitution, dimensionless.
    pub restitution: f64,
    /// The sliding speed below which friction is regularised, metres a second.
    #[serde(rename = "slip_tolerance_m_s")]
    pub slip_tolerance: f64,
}

impl Default for ContactParameters {
    /// A dry rubber wheel on a hard floor, no bounce.
    fn default() -> ContactParameters {
        ContactParameters {
            friction: 0.8,
            restitution: 0.0,
            slip_tolerance: 1e-3,
        }
    }
}

/// One body's state at the start of a run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialBody {
    pub centre_m: [f64; 3],
    pub rotation_xyzw: [f64; 4],
    pub velocity_m_s: [f64; 3],
    pub spin_rad_s: [f64; 3],
}

impl Default for InitialBody {
    fn default() -> InitialBody {
        InitialBody {
            centre_m: [0.0; 3],
            rotation_xyzw: [0.0, 0.0, 0.0, 1.0],
            velocity_m_s: [0.0; 3],
            spin_rad_s: [0.0; 3],
        }
    }
}

/// Where the study starts: the pose every body is placed at, and when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialState {
    pub at_ns: u64,
    pub bodies: Vec<InitialBody>,
}

/// The units a saved study is written in, stated rather than assumed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Units {
    pub time: String,
    pub length: String,
    pub mass: String,
    pub force: String,
    pub angle: String,
}

impl Default for Units {
    fn default() -> Units {
        Units {
            time: "ns".into(),
            length: "m".into(),
            mass: "kg".into(),
            force: "N".into(),
            angle: "rad".into(),
        }
    }
}

/// What a motion study is run with: the time step, the contact parameters and the initial state.
/// This is what lives under `experiments/`.
#[derive(Clone, Debug, PartialEq)]
pub struct StudySettings {
    pub step_ns: u64,
    pub contact: ContactParameters,
    pub initial: InitialState,
}

impl Default for StudySettings {
    /// The Dynamics step, 1/120 s.
    fn default() -> StudySettings {
        StudySettings {
            step_ns: 8_333_333,
            contact: ContactParameters::default(),
            initial: InitialState::default(),
        }
    }
}

/// The byte form of a saved study: versioned, with its units written out, and refusing any field
/// it does not know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyFile {
    pub schema: String,
    pub units: Units,
    pub step_ns: u64,
    pub contact: ContactParameters,
    pub initial: InitialState,
}

impl StudySettings {
    /// The study as it is saved under `experiments/`.
    pub fn to_file(&self) -> StudyFile {
        StudyFile {
            schema: SCHEMA.into(),
            units: Units::default(),
            step_ns: self.step_ns,
            contact: self.contact,
            initial: self.initial.clone(),
        }
    }

    /// The saved JSON.
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string_pretty(&self.to_file()).map_err(|e| Error::Malformed(e.to_string()))
    }

    /// A study read back from `experiments/`. The schema and every unit must be the ones written
    /// here: a file of another version or another unit is refused, never reinterpreted.
    pub fn from_json(text: &str) -> Result<StudySettings, Error> {
        let file: StudyFile =
            serde_json::from_str(text).map_err(|e| Error::Malformed(e.to_string()))?;
        if file.schema != SCHEMA {
            return Err(Error::Schema { found: file.schema });
        }
        let want = Units::default();
        for (field, found, expected) in [
            ("time", &file.units.time, &want.time),
            ("length", &file.units.length, &want.length),
            ("mass", &file.units.mass, &want.mass),
            ("force", &file.units.force, &want.force),
            ("angle", &file.units.angle, &want.angle),
        ] {
            if found != expected {
                return Err(Error::Units {
                    field,
                    found: found.clone(),
                    expected: expected.clone(),
                });
            }
        }
        if file.step_ns == 0 {
            return Err(Error::Malformed("the step is longer than zero".into()));
        }
        Ok(StudySettings {
            step_ns: file.step_ns,
            contact: file.contact,
            initial: file.initial,
        })
    }

    /// The step in seconds, for the rigid world.
    pub fn step_s(&self) -> f64 {
        self.step_ns as f64 / 1e9
    }

    /// Where a study named `name` lives in the project package at `root`:
    /// `experiments/<name>.json`. A name is lower-case letters, digits and dashes, so it can
    /// never leave `experiments/`.
    pub fn path(root: &Path, name: &str) -> Result<PathBuf, Error> {
        let plain = !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !name.starts_with('-');
        if !plain {
            return Err(Error::Malformed(format!(
                "a study's name is lower-case letters, digits and dashes, not {name:?}"
            )));
        }
        Ok(root.join(EXPERIMENTS).join(format!("{name}.json")))
    }

    /// Saves the study as `experiments/<name>.json` under the package at `root`, and returns
    /// where it went. The file is written beside its final name and renamed over it, so a
    /// reader never meets half a study.
    pub fn save(&self, root: &Path, name: &str) -> Result<PathBuf, Error> {
        let path = StudySettings::path(root, name)?;
        let text = self.to_json()?;
        let io = |e: std::io::Error| Error::Io(format!("{}: {e}", path.display()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, text.as_bytes()).map_err(io)?;
        std::fs::rename(&partial, &path).map_err(io)?;
        Ok(path)
    }

    /// The study `experiments/<name>.json` under the package at `root`, as [`StudySettings::from_json`]
    /// reads it.
    pub fn open(root: &Path, name: &str) -> Result<StudySettings, Error> {
        let path = StudySettings::path(root, name)?;
        let text = std::fs::read_to_string(&path)
            .map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
        StudySettings::from_json(&text)
    }
}

/// Which key of a checkpoint does not match the run asking for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mismatch {
    Assembly { expected: String, found: String },
    Solver { expected: String, found: String },
    Inputs { expected: String, found: String },
}

impl Mismatch {
    /// The key that differs, named.
    pub fn key(&self) -> &'static str {
        match self {
            Mismatch::Assembly { .. } => "assembly hash",
            Mismatch::Solver { .. } => "solver",
            Mismatch::Inputs { .. } => "inputs hash",
        }
    }
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (expected, found) = match self {
            Mismatch::Assembly { expected, found }
            | Mismatch::Solver { expected, found }
            | Mismatch::Inputs { expected, found } => (expected, found),
        };
        write!(
            f,
            "this checkpoint's {} is {expected}, the run's is {found}",
            self.key()
        )
    }
}

impl std::error::Error for Mismatch {}

/// A run's state at one instant, keyed to the assembly, the solver and the inputs it came from.
///
/// A checkpoint is not a file you may restore anywhere. Swapping a pod changes the assembly
/// hash, and restoring across that change would carry the old pod's mass into a run reported as
/// the new one's: [`Checkpoint::accepts`] refuses it and names the key that differs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub assembly_hash: String,
    pub solver: String,
    pub inputs_hash: String,
    pub at_ns: u64,
    pub state: Vec<u8>,
}

impl Checkpoint {
    /// Whether this checkpoint belongs to a run of `assembly`, `solver` and `inputs`. The
    /// assembly is checked first, so a pod exchange is reported as what it is.
    pub fn accepts(&self, assembly: &str, solver: &str, inputs: &str) -> Result<(), Mismatch> {
        if self.assembly_hash != assembly {
            return Err(Mismatch::Assembly {
                expected: self.assembly_hash.clone(),
                found: assembly.into(),
            });
        }
        if self.solver != solver {
            return Err(Mismatch::Solver {
                expected: self.solver.clone(),
                found: solver.into(),
            });
        }
        if self.inputs_hash != inputs {
            return Err(Mismatch::Inputs {
                expected: self.inputs_hash.clone(),
                found: inputs.into(),
            });
        }
        Ok(())
    }
}

/// FNV-1a over bytes, as sixteen lowercase hex digits.
fn digest(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        h ^= u64::from(*byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The assembly's hash: every occurrence, mass property and mate, in order. Exchanging a pod for
/// a heavier one changes it, which is what makes a stale checkpoint visible.
pub fn assembly_hash(bodies: &[BodySpec], constraints: &[ConstraintSpec]) -> String {
    let mut bytes: Vec<u8> = Vec::new();
    for body in bodies {
        for slot in &body.occurrence {
            bytes.extend_from_slice(&slot.pid().0.to_le_bytes());
        }
        bytes.extend_from_slice(&body.mass_kg.to_bits().to_le_bytes());
        for value in body.inertia_kg_m2.iter().flatten().chain(&body.centre_m) {
            bytes.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        bytes.extend_from_slice(body.frame.name.as_bytes());
    }
    for c in constraints {
        bytes.extend_from_slice(&(c.a as u64).to_le_bytes());
        bytes.extend_from_slice(&(c.b as u64).to_le_bytes());
        bytes.extend_from_slice(c.kind.name().as_bytes());
        for anchor in [&c.anchor_a, &c.anchor_b] {
            for value in anchor.origin_m.iter().chain(anchor.basis.iter().flatten()) {
                bytes.extend_from_slice(&value.to_bits().to_le_bytes());
            }
        }
        if let Some((lo, hi)) = c.limits {
            bytes.extend_from_slice(&lo.to_bits().to_le_bytes());
            bytes.extend_from_slice(&hi.to_bits().to_le_bytes());
        }
    }
    digest(&bytes)
}

/// What drives a joint in this study. Neither variant is a drive command: a prescribed motion is
/// a motion the study is told to assume, and a torque is a load. **No physical drive command
/// exists in this crate**, and no value computed here can reach a device.
///
/// A prescribed series on a wheel joint is its **angle** in radians against the clock; a torque
/// series is N·m against the clock. Both are read with linear interpolation between samples and
/// held at the ends, so a step that falls between samples is exact for a constant rate.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Prescribed { joint: usize, series: Vec<(u64, f64)> },
    Torque { joint: usize, series: Vec<(u64, f64)> },
}

impl Input {
    pub fn joint(&self) -> usize {
        match self {
            Input::Prescribed { joint, .. } | Input::Torque { joint, .. } => *joint,
        }
    }

    fn series(&self) -> &[(u64, f64)] {
        match self {
            Input::Prescribed { series, .. } | Input::Torque { series, .. } => series,
        }
    }

    /// The value at `at_ns`: linear between the samples around it, held outside them. `None`
    /// when the series is empty.
    pub fn at_ns(&self, at_ns: u64) -> Option<f64> {
        let series = self.series();
        let (first_t, first_v) = *series.first()?;
        let (last_t, last_v) = *series.last()?;
        if at_ns <= first_t {
            return Some(first_v);
        }
        if at_ns >= last_t {
            return Some(last_v);
        }
        if series.len() < 2 {
            return Some(last_v);
        }
        let i = series
            .partition_point(|(t, _)| *t <= at_ns)
            .clamp(1, series.len() - 1);
        let (t0, v0) = series[i - 1];
        let (t1, v1) = series[i];
        if t1 <= t0 {
            return Some(v1);
        }
        let span = t1.saturating_sub(t0) as f64;
        Some(v0 + (v1 - v0) * (at_ns.saturating_sub(t0) as f64 / span))
    }

    /// A constant rate on a wheel joint: `rate_rad_s` radians a second from zero, sampled at
    /// `0` and `until_ns`.
    pub fn at_rate(joint: usize, rate_rad_s: f64, until_ns: u64) -> Input {
        Input::Prescribed {
            joint,
            series: vec![(0, 0.0), (until_ns, rate_rad_s * (until_ns as f64 / 1e9))],
        }
    }
}

/// The inputs' hash, for keying a checkpoint. The order of the inputs is part of it: 17 journals
/// the input sequence, and a different sequence is a different run.
pub fn inputs_hash(inputs: &[Input]) -> String {
    let mut bytes: Vec<u8> = Vec::new();
    for input in inputs {
        bytes.extend_from_slice(match input {
            Input::Prescribed { .. } => b"prescribed",
            Input::Torque { .. } => b"torque",
        });
        bytes.extend_from_slice(&(input.joint() as u64).to_le_bytes());
        for (t, v) in input.series() {
            bytes.extend_from_slice(&t.to_le_bytes());
            bytes.extend_from_slice(&v.to_bits().to_le_bytes());
        }
    }
    digest(&bytes)
}

/// One contact's load, as 07 and 17 take it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Where it acts, in the study's reference frame.
    pub at_m: [f64; 3],
    /// The surface normal it pushes along, a unit vector in the same frame.
    pub normal: [f64; 3],
    /// The normal force, newtons. Zero or below is a loss of contact.
    pub normal_n: f64,
    /// The tangential friction force, newtons.
    pub friction_n: f64,
    /// How fast the surfaces slide, metres a second.
    pub slip_m_s: f64,
}

impl Contact {
    /// The power lost in friction here, watts.
    pub fn loss_w(&self) -> f64 {
        self.friction_n.abs() * self.slip_m_s.abs()
    }

    /// Whether the surfaces have come apart: a contact pushes, it never pulls.
    pub fn separated(&self) -> bool {
        self.normal_n <= 0.0
    }
}

/// What the study hands to 17 (the coupled experiment) and 07 (loads and heat): the reaction at
/// every constraint and contact, time-stamped, with the rates the reactions act against so that
/// power is a quantity and not a guess.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reactions {
    /// Each constraint's reaction wrench in the study's reference frame:
    /// `[fx, fy, fz, mx, my, mz]`, newtons and newton-metres, keyed by its index.
    pub by_constraint: BTreeMap<usize, [f64; 6]>,
    pub by_contact: Vec<Contact>,
    /// The relative twist each constraint's wrench acts against: `[vx, vy, vz, wx, wy, wz]`,
    /// metres a second and radians a second. Without it a wrench has no power; a static solve
    /// has no rates, so these are empty and [`Reactions::power_w`] is zero.
    pub by_constraint_twist: BTreeMap<usize, [f64; 6]>,
    /// Where each constraint acts, in the study's reference frame. 07 needs the point a loss
    /// happens at, not only how much it is.
    pub by_constraint_at: BTreeMap<usize, [f64; 3]>,
    /// When these loads hold, on the study's clock. 07 takes its reactions time-stamped.
    pub at_ns: u64,
}

impl Reactions {
    /// The mechanical power crossing the study's constraints and contacts, watts: each reaction
    /// wrench against the twist it acts on, plus the friction lost at each contact.
    pub fn power_w(&self) -> f64 {
        let joints: f64 = self
            .by_constraint
            .iter()
            .map(|(k, w)| {
                let t = self.by_constraint_twist.get(k).copied().unwrap_or([0.0; 6]);
                w.iter().zip(t).map(|(a, b)| a * b).sum::<f64>()
            })
            .sum();
        joints + self.by_contact.iter().map(Contact::loss_w).sum::<f64>()
    }

    /// The total force the constraints carry, newtons, for a force balance against the load.
    pub fn total_force_n(&self) -> [f64; 3] {
        std::array::from_fn(|k| self.by_constraint.values().map(|w| w[k]).sum())
    }

    /// The total moment the constraints carry about the reference frame's origin, N·m.
    pub fn total_moment_nm(&self) -> [f64; 3] {
        std::array::from_fn(|k| self.by_constraint.values().map(|w| w[3 + k]).sum())
    }

    /// Losses by location, in the shape stage 07 takes them: the point in the study's reference
    /// frame and the power **lost** there, watts.
    ///
    /// Dissipation only, never transmitted power: a contact's friction loss, and a constraint
    /// whose reaction wrench does negative work against its twist (a damper, a brake, a rubbing
    /// joint). Losses at the same point are summed, so a location appears exactly once. 07 adds
    /// these to its heat sources, and a location sent twice would be heated twice.
    pub fn losses_by_location(&self) -> Vec<([f64; 3], f64)> {
        let key = |p: [f64; 3]| p.map(|v| (v * 1e6).round() as i64);
        let mut merged: BTreeMap<[i64; 3], ([f64; 3], f64)> = BTreeMap::new();
        for contact in &self.by_contact {
            let entry = merged
                .entry(key(contact.at_m))
                .or_insert((contact.at_m, 0.0));
            entry.1 += contact.loss_w();
        }
        for (k, wrench) in &self.by_constraint {
            let Some(at) = self.by_constraint_at.get(k).copied() else {
                continue;
            };
            let twist = self.by_constraint_twist.get(k).copied().unwrap_or([0.0; 6]);
            let power: f64 = wrench.iter().zip(twist).map(|(a, b)| a * b).sum();
            if power >= 0.0 {
                continue;
            }
            let entry = merged.entry(key(at)).or_insert((at, 0.0));
            entry.1 += -power;
        }
        merged.into_values().collect()
    }
}

/// Solves `AᵀA x = Aᵀ b` by Gaussian elimination with partial pivoting. `None` when the system
/// is singular within `scale`.
fn least_squares(columns: &[[f64; 6]], rhs: [f64; 6]) -> Option<Vec<f64>> {
    let n = columns.len();
    let mut m = vec![vec![0.0f64; n + 1]; n];
    let mut biggest = 0.0f64;
    for i in 0..n {
        for j in 0..n {
            let v = columns[i]
                .iter()
                .zip(columns[j])
                .map(|(a, b)| a * b)
                .sum::<f64>();
            m[i][j] = v;
            biggest = biggest.max(v.abs());
        }
        m[i][n] = columns[i].iter().zip(rhs).map(|(a, b)| a * b).sum::<f64>();
    }
    let floor = biggest.max(1.0) * 1e-12;
    for col in 0..n {
        let pivot = (col..n).max_by(|a, b| m[*a][col].abs().total_cmp(&m[*b][col].abs()))?;
        if m[pivot][col].abs() <= floor {
            return None;
        }
        m.swap(col, pivot);
        let head = m[col].clone();
        for row in (col + 1)..n {
            let factor = m[row][col] / head[col];
            if factor == 0.0 {
                continue;
            }
            for k in col..=n {
                m[row][k] -= factor * head[k];
            }
        }
    }
    let mut x = vec![0.0f64; n];
    for row in (0..n).rev() {
        let mut sum = m[row][n];
        for k in (row + 1)..n {
            sum -= m[row][k] * x[k];
        }
        x[row] = sum / m[row][row];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// The static reactions of a supported assembly under `gravity`, solved **without the time
/// integrator**, so a test has an oracle the integrator cannot bias.
///
/// A body of zero mass is ground. A constraint with exactly one ground end is a support, and
/// contributes one unknown for each component [`MateKind::carries`] says crosses it, taken along
/// the ground side's anchor axes: the floor's normal is what a wheel pushes against. Equilibrium
/// is written about the reference frame's origin, with the moment rows scaled by the assembly's
/// own size so the system is well conditioned, and solved in the least-squares sense.
///
/// Refused rather than guessed: [`Error::NoSupport`] when nothing holds the assembly up,
/// [`Error::Indeterminate`] when the supports are redundant or form a mechanism, and
/// [`Error::Unbalanced`] when the solution cannot carry the load.
pub fn statics(
    bodies: &[BodySpec],
    constraints: &[ConstraintSpec],
    gravity: [f64; 3],
) -> Result<Reactions, Error> {
    if bodies.is_empty() {
        return Err(Error::NoBodies);
    }
    if gravity.iter().any(|v| !v.is_finite()) {
        return Err(Error::Malformed("gravity is finite".into()));
    }
    for (i, body) in bodies.iter().enumerate() {
        if let Some(why) = body.invalid() {
            return Err(Error::InvalidInertia { body: i, why });
        }
    }
    for (i, c) in constraints.iter().enumerate() {
        for body in [c.a, c.b] {
            if body >= bodies.len() {
                return Err(Error::UnknownBody {
                    constraint: i,
                    body,
                });
            }
        }
    }
    // The applied wrench about the reference origin: every loaded body's weight at its centre.
    let mut force = [0.0f64; 3];
    let mut moment = [0.0f64; 3];
    let mut span = 0.0f64;
    for body in bodies.iter().filter(|b| !b.is_ground()) {
        let w: [f64; 3] = gravity.map(|g| g * body.mass_kg);
        let m = cross(body.centre_m, w);
        for k in 0..3 {
            force[k] += w[k];
            moment[k] += m[k];
        }
        span = span.max(body.centre_m.iter().fold(0.0f64, |a, v| a.max(v.abs())));
    }
    // Each support's unknowns, as a column of the 6 × n equilibrium matrix.
    let mut columns: Vec<[f64; 6]> = Vec::new();
    let mut owners: Vec<(usize, usize)> = Vec::new();
    for (i, c) in constraints.iter().enumerate() {
        // A support is a mate with exactly one ground end; the ground side's anchor gives the
        // direction, because the floor's normal is what a wheel pushes against.
        let (a_is_ground, b_is_ground) = (bodies[c.a].is_ground(), bodies[c.b].is_ground());
        if a_is_ground == b_is_ground {
            continue;
        }
        let anchor = if b_is_ground {
            &c.anchor_b
        } else {
            &c.anchor_a
        };
        if !anchor.orthonormal() {
            return Err(Error::NotOrthonormal {
                frame: anchor.name.clone(),
            });
        }
        span = span.max(anchor.origin_m.iter().fold(0.0f64, |a, v| a.max(v.abs())));
        for (k, carried) in c.kind.carries().into_iter().enumerate() {
            if !carried {
                continue;
            }
            let axis = anchor.axis(k % 3);
            let column = if k < 3 {
                let m = cross(anchor.origin_m, axis);
                [axis[0], axis[1], axis[2], m[0], m[1], m[2]]
            } else {
                [0.0, 0.0, 0.0, axis[0], axis[1], axis[2]]
            };
            columns.push(column);
            owners.push((i, k));
        }
    }
    if columns.is_empty() {
        return Err(Error::NoSupport);
    }
    if columns.len() > MAX_UNKNOWNS {
        return Err(Error::Indeterminate {
            unknowns: columns.len(),
        });
    }
    // Non-dimensionalise the moment rows by the assembly's own size: a moment row in N·m beside a
    // force row in N is what makes this system look nearly singular when it is not.
    let length = if span > 1e-9 { span } else { 1.0 };
    let scaled: Vec<[f64; 6]> = columns
        .iter()
        .map(|c| {
            let mut s = *c;
            for row in s.iter_mut().skip(3) {
                *row /= length;
            }
            s
        })
        .collect();
    let rhs = [
        -force[0],
        -force[1],
        -force[2],
        -moment[0] / length,
        -moment[1] / length,
        -moment[2] / length,
    ];
    let x = least_squares(&scaled, rhs).ok_or(Error::Indeterminate {
        unknowns: columns.len(),
    })?;
    // The residual, in the original units, against the load it has to carry.
    let load = force
        .iter()
        .chain(&moment)
        .fold(0.0f64, |a, v| a.max(v.abs()));
    let mut residual = 0.0f64;
    for row in 0..6 {
        let got: f64 = scaled.iter().zip(&x).map(|(c, v)| c[row] * v).sum();
        let want = rhs[row];
        let back = if row < 3 { 1.0 } else { length };
        residual = residual.max(((got - want) * back).abs());
    }
    if residual > load.max(1.0) * 1e-6 {
        return Err(Error::Unbalanced { residual });
    }
    let mut by_constraint: BTreeMap<usize, [f64; 6]> = BTreeMap::new();
    for ((constraint, component), value) in owners.iter().zip(&x) {
        let axis = {
            let c = &constraints[*constraint];
            let anchor = if bodies[c.b].is_ground() {
                &c.anchor_b
            } else {
                &c.anchor_a
            };
            anchor.axis(component % 3)
        };
        let wrench = by_constraint.entry(*constraint).or_insert([0.0; 6]);
        if *component < 3 {
            let at = {
                let c = &constraints[*constraint];
                if bodies[c.b].is_ground() {
                    c.anchor_b.origin_m
                } else {
                    c.anchor_a.origin_m
                }
            };
            let m = cross(at, axis.map(|u| u * value));
            for k in 0..3 {
                wrench[k] += axis[k] * value;
                wrench[3 + k] += m[k];
            }
        } else {
            for k in 0..3 {
                wrench[3 + k] += axis[k] * value;
            }
        }
    }
    let mut by_contact = Vec::new();
    for (constraint, wrench) in &by_constraint {
        let c = &constraints[*constraint];
        if c.kind != MateKind::Planar {
            continue;
        }
        let anchor = if bodies[c.b].is_ground() {
            &c.anchor_b
        } else {
            &c.anchor_a
        };
        let normal = anchor.axis(2);
        by_contact.push(Contact {
            at_m: anchor.origin_m,
            normal,
            normal_n: dot([wrench[0], wrench[1], wrench[2]], normal),
            friction_n: 0.0,
            slip_m_s: 0.0,
        });
    }
    let by_constraint_at = by_constraint
        .keys()
        .map(|k| {
            let c = &constraints[*k];
            let anchor = if bodies[c.b].is_ground() {
                &c.anchor_b
            } else {
                &c.anchor_a
            };
            (*k, anchor.origin_m)
        })
        .collect();
    Ok(Reactions {
        by_constraint,
        by_contact,
        by_constraint_twist: BTreeMap::new(),
        by_constraint_at,
        at_ns: 0,
    })
}

/// The floor's loads on a supported assembly that accelerates, quasi-statically: each body's
/// weight and its inertia (`m (g − a)`, d'Alembert) carried by the floor contacts (08 "Track
/// wheel loads … traction … Report loss of contact and the onset of tipping").
#[derive(Clone, Debug, PartialEq)]
pub struct FloorLoads {
    /// Each floor contact's normal load, newtons, by constraint index. Zero or below is a
    /// contact that lifts.
    pub normal_n: BTreeMap<usize, f64>,
    /// The horizontal force the floor must supply in total, newtons, `[x, y]` in the reference
    /// frame: traction and side grip together.
    pub traction_n: [f64; 2],
    /// The contacts whose load is at or below zero: the base is leaving them.
    pub lifting: Vec<usize>,
}

/// The floor contacts of a study: planar constraints with exactly one ground end, by index,
/// with their points in the reference frame.
fn floor_contacts(
    bodies: &[BodySpec],
    constraints: &[ConstraintSpec],
) -> Result<Vec<(usize, [f64; 3])>, Error> {
    let mut out = Vec::new();
    for (i, c) in constraints.iter().enumerate() {
        for body in [c.a, c.b] {
            if body >= bodies.len() {
                return Err(Error::UnknownBody {
                    constraint: i,
                    body,
                });
            }
        }
        let (a, b) = (bodies[c.a].is_ground(), bodies[c.b].is_ground());
        if c.kind != MateKind::Planar || a == b {
            continue;
        }
        let floor = if a { &c.anchor_a } else { &c.anchor_b };
        // Horizontal grip acts in the floor plane; with a contact off `z = 0`, or a floor that is
        // not the reference frame's, it would turn the base too, which this reading leaves out.
        let up = floor.axis(2);
        if floor.origin_m[2].abs() > 1e-9 || (up[2] - 1.0).abs() > 1e-9 {
            return Err(Error::Malformed(format!(
                "floor contact {i} is not on the reference frame's z = 0 floor"
            )));
        }
        out.push((i, floor.origin_m));
    }
    if out.is_empty() {
        return Err(Error::NoSupport);
    }
    Ok(out)
}

/// The floor loads of the assembly under `gravity` while it accelerates at `acceleration`,
/// both in the reference frame, m/s².
///
/// The normal loads come from the vertical force and the two tilting moments alone, so exactly
/// three contacts that are not in one line are a determinate support whatever grip the floor
/// gives; the grip is the horizontal remainder. More contacts are refused as
/// [`Error::Indeterminate`] rather than shared out by a guess.
pub fn floor_loads(
    bodies: &[BodySpec],
    constraints: &[ConstraintSpec],
    gravity: [f64; 3],
    acceleration: [f64; 3],
) -> Result<FloorLoads, Error> {
    if gravity.iter().chain(&acceleration).any(|v| !v.is_finite()) {
        return Err(Error::Malformed("gravity and acceleration are finite".into()));
    }
    for (i, body) in bodies.iter().enumerate() {
        if let Some(why) = body.invalid() {
            return Err(Error::InvalidInertia { body: i, why });
        }
    }
    let contacts = floor_contacts(bodies, constraints)?;
    let mut force = [0.0f64; 3];
    let mut moment = [0.0f64; 3];
    let mut span = 0.0f64;
    for body in bodies.iter().filter(|b| !b.is_ground()) {
        let w: [f64; 3] = std::array::from_fn(|k| body.mass_kg * (gravity[k] - acceleration[k]));
        let m = cross(body.centre_m, w);
        for k in 0..3 {
            force[k] += w[k];
            moment[k] += m[k];
        }
        span = span.max(body.centre_m.iter().fold(0.0f64, |a, v| a.max(v.abs())));
    }
    for (_, p) in &contacts {
        span = span.max(p.iter().fold(0.0f64, |a, v| a.max(v.abs())));
    }
    let length = if span > 1e-9 { span } else { 1.0 };
    // One column per contact: its normal load's vertical force and its two tilting moments,
    // the moment rows scaled by the assembly's size as in [`statics`].
    let columns: Vec<[f64; 6]> = contacts
        .iter()
        .map(|(_, p)| [0.0, 0.0, 1.0, p[1] / length, -p[0] / length, 0.0])
        .collect();
    let rhs = [
        0.0,
        0.0,
        -force[2],
        -moment[0] / length,
        -moment[1] / length,
        0.0,
    ];
    if columns.len() != 3 {
        return Err(Error::Indeterminate {
            unknowns: columns.len(),
        });
    }
    let x = least_squares(&columns, rhs).ok_or(Error::Indeterminate {
        unknowns: columns.len(),
    })?;
    let normal_n: BTreeMap<usize, f64> = contacts.iter().map(|(i, _)| *i).zip(x).collect();
    let lifting = normal_n
        .iter()
        .filter(|(_, n)| **n <= 0.0)
        .map(|(i, _)| *i)
        .collect();
    Ok(FloorLoads {
        normal_n,
        traction_n: [-force[0], -force[1]],
        lifting,
    })
}

/// Where the base starts to tip: the smallest acceleration along `direction` (a unit vector in
/// the reference frame) at which a floor contact's load reaches zero, m/s², and that contact.
/// `None` when no acceleration that way unloads any contact.
pub fn tipping_onset(
    bodies: &[BodySpec],
    constraints: &[ConstraintSpec],
    gravity: [f64; 3],
    direction: [f64; 3],
) -> Result<Option<(f64, usize)>, Error> {
    let at_rest = floor_loads(bodies, constraints, gravity, [0.0; 3])?;
    let unit = floor_loads(bodies, constraints, gravity, direction)?;
    let mut onset: Option<(f64, usize)> = None;
    for (k, n0) in &at_rest.normal_n {
        // The loads are affine in the acceleration: n(a) = n0 + a dn.
        let dn = unit.normal_n[k] - n0;
        if *n0 > 0.0 && dn < 0.0 {
            let a = n0 / -dn;
            if onset.is_none_or(|(best, _)| a < best) {
                onset = Some((a, *k));
            }
        }
    }
    Ok(onset)
}

/// How a moving base stops: the deceleration it can reach and the distance it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// m/s².
    pub deceleration_m_s2: f64,
    pub distance_m: f64,
    /// What limits it: the braked contacts' grip, or the onset of tipping.
    pub limited_by: &'static str,
}

/// The shortest stop from `speed_m_s` along the reference frame's `+x`, braking on the floor
/// contacts `braked` with friction coefficient `friction`.
///
/// Braking moves load between the contacts, so the grip is solved with it: the deceleration `a`
/// satisfies `m a = μ Σ N_k(a)` over the braked contacts. The base never decelerates harder than
/// the tipping onset towards `−x` allows.
pub fn stopping(
    bodies: &[BodySpec],
    constraints: &[ConstraintSpec],
    gravity: [f64; 3],
    speed_m_s: f64,
    friction: f64,
    braked: &[usize],
) -> Result<Stop, Error> {
    if !(speed_m_s.is_finite() && friction.is_finite() && friction > 0.0) {
        return Err(Error::Malformed("a finite speed and a positive friction".into()));
    }
    let mass: f64 = bodies.iter().map(|b| b.mass_kg).sum();
    let back = [-1.0, 0.0, 0.0];
    let at_rest = floor_loads(bodies, constraints, gravity, [0.0; 3])?;
    let unit = floor_loads(bodies, constraints, gravity, back)?;
    let mut n0 = 0.0;
    let mut dn = 0.0;
    for k in braked {
        let (Some(a), Some(b)) = (at_rest.normal_n.get(k), unit.normal_n.get(k)) else {
            return Err(Error::Malformed(format!("constraint {k} is not a floor contact")));
        };
        n0 += a;
        dn += b - a;
    }
    let grip = friction * n0 / (mass - friction * dn);
    if !(grip.is_finite() && grip > 0.0) {
        return Err(Error::Malformed("the braked contacts give no grip".into()));
    }
    let (deceleration_m_s2, limited_by) =
        match tipping_onset(bodies, constraints, gravity, back)? {
            Some((tip, _)) if tip < grip => (tip, "tipping"),
            _ => (grip, "traction"),
        };
    Ok(Stop {
        deceleration_m_s2,
        distance_m: speed_m_s * speed_m_s / (2.0 * deceleration_m_s2),
        limited_by,
    })
}

/// The study's occurrences and mates as a [`Fixture`] of this module's rigid world: one body per
/// occurrence, one constraint per mate, on the Rapier integration already here.
///
/// `half_m` gives each body's collider half-lengths, in the same order as `bodies`. A ground body
/// becomes [`Mode::Fixed`] with a nominal mass the solver never uses; every other body is
/// [`Mode::Dynamic`].
///
/// The rigid world carries principal moments about a body's own axes, so a tensor with
/// off-diagonal terms is refused with [`Error::NotPrincipal`] rather than silently truncated.
///
/// All six mate kinds become joints: each becomes the [`JointKind`] of the same name, and the
/// rigid world builds it. The one translation between the two conventions happens here. A
/// study reads a mate's free axis as **the anchor's z** ([`MateKind::carries`]), while a
/// [`MateDef`] states its **first axis**, so `anchor_a.axis(2)` and `anchor_b.axis(2)` are what
/// is handed over — as a pair, one per body, because the two anchors are a pair. The bodies go
/// into the world unturned, so an anchor's axes in the study's reference frame are already that
/// body's own axes.
///
/// Gravity is the study frame's −z at 9.81 m/s², the one the floor contact of 08 is written
/// against; a study in another orientation puts its own gravity on the returned fixture.
pub fn to_fixture(
    bodies: &[BodySpec],
    constraints: &[ConstraintSpec],
    settings: &StudySettings,
    half_m: &[[f64; 3]],
) -> Result<Fixture, Error> {
    if bodies.is_empty() {
        return Err(Error::NoBodies);
    }
    if half_m.len() != bodies.len() {
        return Err(Error::Malformed(
            "one set of collider half-lengths for each body".into(),
        ));
    }
    let contact = BodyContact {
        friction: settings.contact.friction,
        restitution: settings.contact.restitution,
    };
    let mut out = Vec::with_capacity(bodies.len());
    for (i, body) in bodies.iter().enumerate() {
        if let Some(why) = body.invalid() {
            return Err(Error::InvalidInertia { body: i, why });
        }
        let off = body.off_principal();
        if off > PRINCIPAL_TOLERANCE {
            return Err(Error::NotPrincipal {
                body: i,
                off_diagonal: off,
            });
        }
        let ground = body.is_ground();
        let inertia: [f64; 3] = std::array::from_fn(|k| {
            let own = body.inertia_kg_m2[k][k];
            if own > 0.0 { own } else { 1e-6 }
        });
        out.push(BodyDef {
            source: body.source(),
            name: body
                .occurrence
                .last()
                .map_or_else(|| format!("body {i}"), |slot| slot.to_string()),
            mode: if ground { Mode::Fixed } else { Mode::Dynamic },
            half: half_m[i],
            at: body.centre_m,
            turn: 0.0,
            mass: Mass {
                kilograms: if ground { 1.0 } else { body.mass_kg },
                inertia,
                provenance: if ground {
                    "declared: ground never moves, so its mass never enters the solve".into()
                } else {
                    format!("motion study, frame {}", body.frame.name)
                },
            },
            contact,
        });
    }
    let mut mates = Vec::with_capacity(constraints.len());
    for (i, c) in constraints.iter().enumerate() {
        for body in [c.a, c.b] {
            if body >= bodies.len() {
                return Err(Error::UnknownBody {
                    constraint: i,
                    body,
                });
            }
        }
        // A fixed mate holds all six degrees: it has no travel for a stop to bind, so stops on
        // one are an authoring mistake and are named rather than quietly dropped.
        if c.kind == MateKind::Fixed && c.limits.is_some() {
            return Err(Error::Unsupported {
                kind: c.kind,
                why: "it holds every degree of freedom, so it has no travel for stops to bind",
            });
        }
        mates.push(MateDef {
            name: format!("{} {i}", c.kind.name()),
            bodies: [c.a, c.b],
            kind: c.kind.joint(),
            anchors: [
                std::array::from_fn(|k| c.anchor_a.origin_m[k] - bodies[c.a].centre_m[k]),
                std::array::from_fn(|k| c.anchor_b.origin_m[k] - bodies[c.b].centre_m[k]),
            ],
            axes: [c.anchor_a.axis(2), c.anchor_b.axis(2)],
            limits: c.limits.map(|(lo, hi)| [lo, hi]),
        });
    }
    Ok(Fixture {
        bodies: out,
        hinges: Vec::new(),
        mates,
        gravity: [0.0, 0.0, -9.81],
        step: settings.step_s(),
    })
}

/// Which prediction a trace is: an ideal rolling run and a slipping one are different
/// predictions and are never compared as if they were the same (08: "Treat a slipping contact
/// run as a separate prediction").
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prediction {
    Ideal,
    Slipping { traction: f64 },
}

impl Prediction {
    /// How much of the commanded surface travel reaches the floor.
    pub fn traction(self) -> f64 {
        match self {
            Prediction::Ideal => 1.0,
            Prediction::Slipping { traction } => traction.clamp(0.0, 1.0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Prediction::Ideal => "ideal rolling",
            Prediction::Slipping { .. } => "slipping contact",
        }
    }
}

/// Where the base stands and how far its wheels and its body have gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Travel {
    /// The axle midpoint, metres, in the floor plane.
    pub at_m: [f64; 2],
    /// The heading, radians, accumulated and never wrapped: positive turns left.
    pub heading_rad: f64,
    /// Each wheel's turned angle, radians: `[left, right]`.
    pub wheel_angle_rad: [f64; 2],
    /// How far the wheels say the midpoint went, metres: the path they rolled out.
    pub wheel_travel_m: f64,
    /// How far it went, metres: the path the midpoint actually followed.
    pub body_travel_m: f64,
}

impl Travel {
    /// The seven numbers, little-endian, for a checkpoint's `state`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(56);
        for value in [
            self.at_m[0],
            self.at_m[1],
            self.heading_rad,
            self.wheel_angle_rad[0],
            self.wheel_angle_rad[1],
            self.wheel_travel_m,
            self.body_travel_m,
        ] {
            out.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        out
    }

    /// A travel read back from a checkpoint's `state`.
    pub fn decode(bytes: &[u8]) -> Result<Travel, Error> {
        if bytes.len() != 56 {
            return Err(Error::Malformed("a travel is 56 bytes".into()));
        }
        let read = |k: usize| {
            let mut eight = [0u8; 8];
            eight.copy_from_slice(&bytes[k * 8..k * 8 + 8]);
            f64::from_bits(u64::from_le_bytes(eight))
        };
        Ok(Travel {
            at_m: [read(0), read(1)],
            heading_rad: read(2),
            wheel_angle_rad: [read(3), read(4)],
            wheel_travel_m: read(5),
            body_travel_m: read(6),
        })
    }
}

/// One sample of a trace.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub at_ns: u64,
    pub travel: Travel,
}

impl Sample {
    /// The start of a run: at rest, at the origin, at time zero.
    pub fn start() -> Sample {
        Sample::default()
    }

    /// The sample a checkpoint's `state` holds, at the checkpoint's instant.
    pub fn restored(checkpoint: &Checkpoint) -> Result<Sample, Error> {
        Ok(Sample {
            at_ns: checkpoint.at_ns,
            travel: Travel::decode(&checkpoint.state)?,
        })
    }
}

/// The wheeled base of 08, reduced to its rolling kinematics: two drive wheels on one axle and a
/// freely aligning passive caster.
///
/// This is the oracle the two travel limits are checked against, not a substitute for the rigid
/// world: it integrates each step as the exact arc a constant pair of wheel rates traces, so a
/// run at the original step and at half the step give the same answer, and the limits
/// (0.1 mm of position, 0.001 rad of heading) are met by the mathematics rather than by luck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RollingBase {
    pub wheel_radius_m: f64,
    pub track_m: f64,
}

impl RollingBase {
    /// 08's synthetic base: 50 mm wheel radius, 200 mm track width.
    pub const AILUROS: RollingBase = RollingBase {
        wheel_radius_m: 0.05,
        track_m: 0.2,
    };

    /// One step: the wheels turn `d_left_rad` and `d_right_rad`, and `traction` of that reaches
    /// the floor.
    pub fn advance(
        &self,
        from: &Travel,
        d_left_rad: f64,
        d_right_rad: f64,
        traction: f64,
    ) -> Travel {
        let commanded = self.wheel_radius_m * (d_left_rad + d_right_rad) / 2.0;
        let left = self.wheel_radius_m * d_left_rad * traction;
        let right = self.wheel_radius_m * d_right_rad * traction;
        let ds = (left + right) / 2.0;
        let turn = (right - left) / self.track_m;
        let h = from.heading_rad;
        let at = if turn.abs() < 1e-12 {
            [from.at_m[0] + ds * h.cos(), from.at_m[1] + ds * h.sin()]
        } else {
            // The exact arc of the midpoint over the step: radius ds/turn about the instantaneous
            // centre. Reduces to the straight case as `turn` goes to zero.
            let radius = ds / turn;
            [
                from.at_m[0] + radius * ((h + turn).sin() - h.sin()),
                from.at_m[1] - radius * ((h + turn).cos() - h.cos()),
            ]
        };
        Travel {
            at_m: at,
            heading_rad: h + turn,
            wheel_angle_rad: [
                from.wheel_angle_rad[0] + d_left_rad,
                from.wheel_angle_rad[1] + d_right_rad,
            ],
            wheel_travel_m: from.wheel_travel_m + commanded.abs(),
            body_travel_m: from.body_travel_m + ds.abs(),
        }
    }

    /// The trace of a run: the two wheels' prescribed **angles** against the clock, stepped at
    /// `step_ns` from `from` until `until_ns`, under one prediction. `from` is the first sample.
    ///
    /// Restoring is `from` carrying a restored sample: because each step reads the prescribed
    /// angles at the same two instants as the uninterrupted run, a resumed trace lands on the
    /// same instants and the same numbers, and the ordered samples can be compared exactly.
    pub fn trace(
        &self,
        left: &Input,
        right: &Input,
        step_ns: u64,
        until_ns: u64,
        prediction: Prediction,
        from: Sample,
    ) -> Result<Vec<Sample>, Error> {
        if step_ns == 0 {
            return Err(Error::Malformed("the step is longer than zero".into()));
        }
        if !(self.wheel_radius_m > 0.0 && self.track_m > 0.0) {
            return Err(Error::Malformed(
                "the wheel radius and the track are positive".into(),
            ));
        }
        let traction = prediction.traction();
        let mut travel = from.travel;
        let mut out = vec![from];
        let mut at_ns = from.at_ns;
        while at_ns < until_ns {
            let next = at_ns.saturating_add(step_ns).min(until_ns);
            let d = |input: &Input| -> Result<f64, Error> {
                let a = input
                    .at_ns(at_ns)
                    .ok_or_else(|| Error::Malformed("a prescribed input has no samples".into()))?;
                let b = input
                    .at_ns(next)
                    .ok_or_else(|| Error::Malformed("a prescribed input has no samples".into()))?;
                Ok(b - a)
            };
            travel = self.advance(&travel, d(left)?, d(right)?, traction);
            at_ns = next;
            out.push(Sample { at_ns, travel });
        }
        Ok(out)
    }

    /// The wheel rates, radians a second, for a requested forward speed and yaw rate.
    ///
    /// 18's convention: positive wheel speed rolls forward, positive yaw turns left, forward
    /// speed at the axle midpoint is the mean of the two wheel surface speeds, and the yaw rate
    /// is `(right surface speed − left surface speed) / track`.
    pub fn wheel_rates(&self, forward_m_s: f64, yaw_rad_s: f64) -> [f64; 2] {
        let half = yaw_rad_s * self.track_m / 2.0;
        [
            (forward_m_s - half) / self.wheel_radius_m,
            (forward_m_s + half) / self.wheel_radius_m,
        ]
    }

    /// The forward speed and yaw rate two wheel rates produce: `(m/s, rad/s)`.
    pub fn body_rates(&self, left_rad_s: f64, right_rad_s: f64) -> (f64, f64) {
        let left = left_rad_s * self.wheel_radius_m;
        let right = right_rad_s * self.wheel_radius_m;
        ((left + right) / 2.0, (right - left) / self.track_m)
    }
}

/// A run kept for comparison: which prediction it is, the keys a checkpoint of it carries, its
/// step and its ordered samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub prediction: Prediction,
    pub assembly_hash: String,
    pub solver: String,
    pub inputs_hash: String,
    pub step_ns: u64,
    pub samples: Vec<Sample>,
}

impl Run {
    /// The sample of step `step`: the one a person steps to on the timeline.
    pub fn sample(&self, step: usize) -> Option<&Sample> {
        self.samples.get(step)
    }

    /// The checkpoint of the sample taken at `at_ns`, keyed to this run's assembly, solver and
    /// inputs; `None` when no sample was taken at that instant.
    pub fn checkpoint(&self, at_ns: u64) -> Option<Checkpoint> {
        let sample = self.samples.iter().find(|s| s.at_ns == at_ns)?;
        Some(Checkpoint {
            assembly_hash: self.assembly_hash.clone(),
            solver: self.solver.clone(),
            inputs_hash: self.inputs_hash.clone(),
            at_ns,
            state: sample.travel.encode(),
        })
    }

    /// How far this run's last sample stands from `other`'s, when both are the same prediction
    /// and end at the same instant. An ideal and a slipping run are different predictions, and
    /// comparing them as if they were one is refused.
    pub fn difference(&self, other: &Run) -> Result<Difference, Error> {
        if self.prediction.name() != other.prediction.name() {
            return Err(Error::Malformed(format!(
                "{} and {} are separate predictions",
                self.prediction.name(),
                other.prediction.name()
            )));
        }
        let (Some(a), Some(b)) = (self.samples.last(), other.samples.last()) else {
            return Err(Error::Malformed("a run has at least one sample".into()));
        };
        if a.at_ns != b.at_ns {
            return Err(Error::Malformed(format!(
                "the runs end at {} ns and {} ns",
                a.at_ns, b.at_ns
            )));
        }
        Ok(Difference {
            position_m: (a.travel.at_m[0] - b.travel.at_m[0])
                .hypot(a.travel.at_m[1] - b.travel.at_m[1]),
            heading_rad: (a.travel.heading_rad - b.travel.heading_rad).abs(),
            body_travel_m: a.travel.body_travel_m - b.travel.body_travel_m,
        })
    }
}

/// How far apart two runs of the same prediction end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    /// The distance between the two end positions, metres.
    pub position_m: f64,
    /// The difference in heading, radians, never negative.
    pub heading_rad: f64,
    /// The first run's body travel less the second's, metres.
    pub body_travel_m: f64,
}

/// Why a checkpoint could not be restored.
#[derive(Clone, Debug, PartialEq)]
pub enum Restore {
    /// It belongs to another assembly, solver or input sequence.
    Stale(Mismatch),
    /// Its state is not a travel.
    Damaged(Error),
}

impl Checkpoint {
    /// The sample this checkpoint holds, for a run of `assembly`, `solver` and `inputs`. The keys
    /// are checked before the state is read, so a stale checkpoint can never seed a run.
    pub fn restore(&self, assembly: &str, solver: &str, inputs: &str) -> Result<Sample, Restore> {
        self.accepts(assembly, solver, inputs)
            .map_err(Restore::Stale)?;
        Sample::restored(self).map_err(Restore::Damaged)
    }
}

/// The runs of one motion study, in the order they were made. A run is never replaced: a changed
/// assembly makes a new run beside the old one, and the old one stays for the comparison 20
/// makes with the physical base.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runs {
    runs: Vec<Run>,
}

impl Runs {
    /// Keeps `run` and returns its index.
    pub fn record(&mut self, run: Run) -> usize {
        self.runs.push(run);
        self.runs.len() - 1
    }

    pub fn get(&self, index: usize) -> Option<&Run> {
        self.runs.get(index)
    }

    pub fn len(&self) -> usize {
        self.runs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// The runs made on assembly `hash`, by index.
    pub fn of_assembly(&self, hash: &str) -> Vec<usize> {
        (0..self.runs.len())
            .filter(|i| self.runs[*i].assembly_hash == hash)
            .collect()
    }

    /// Where a branch of run `run` starts when the assembly is changed at `at_ns` with the power
    /// off: a pod swapped while the base stood still (08 "branch at rest for a powered-down pod
    /// swap").
    ///
    /// The base must be at rest there, and the change must be one: the branch is keyed to
    /// `assembly_hash`, not the run's, and starts from the pose the run held. The run and every
    /// checkpoint of it stay as they were, and a checkpoint of it is still refused for the new
    /// assembly: what carries over is where the base stands, never the old assembly's state.
    pub fn branch_at_rest(
        &self,
        run: usize,
        at_ns: u64,
        assembly_hash: &str,
    ) -> Result<Sample, Branch> {
        let held = self.runs.get(run).ok_or(Branch::NoRun { run })?;
        if held.assembly_hash == assembly_hash {
            return Err(Branch::SameAssembly);
        }
        let step = held
            .samples
            .iter()
            .position(|s| s.at_ns == at_ns)
            .ok_or(Branch::NoSample { at_ns })?;
        if !held.at_rest(step) {
            return Err(Branch::Moving { at_ns });
        }
        Ok(held.samples[step])
    }
}

/// Why a branch could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Branch {
    NoRun { run: usize },
    /// The run took no sample at that instant.
    NoSample { at_ns: u64 },
    /// The base was moving there: a swap needs it standing still with the power off.
    Moving { at_ns: u64 },
    /// Nothing was changed, so there is nothing to branch for.
    SameAssembly,
}

impl fmt::Display for Branch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Branch::NoRun { run } => write!(f, "there is no run {run}"),
            Branch::NoSample { at_ns } => write!(f, "the run took no sample at {at_ns} ns"),
            Branch::Moving { at_ns } => write!(
                f,
                "the base is moving at {at_ns} ns: stop it and power it down before a swap"
            ),
            Branch::SameAssembly => f.write_str("the assembly is unchanged, so nothing branches"),
        }
    }
}

impl std::error::Error for Branch {}

impl Run {
    /// Whether the base stood still into step `step`: the sample before it and this one hold the
    /// same place, heading and wheel angles. The first sample has no step before it, so it is
    /// never taken as at rest.
    pub fn at_rest(&self, step: usize) -> bool {
        let (Some(before), Some(now)) = (
            step.checked_sub(1).and_then(|s| self.samples.get(s)),
            self.samples.get(step),
        ) else {
            return false;
        };
        before.travel.at_m == now.travel.at_m
            && before.travel.heading_rad == now.travel.heading_rad
            && before.travel.wheel_angle_rad == now.travel.wheel_angle_rad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot() -> SlotId {
        SlotId::generate()
    }

    #[test]
    fn a_frame_carries_a_point_there_and_back() {
        let frame = Frame::at("base", [1.0, 2.0, 3.0]);
        assert!(frame.orthonormal());
        let there = frame.to_common([0.5, 0.0, -0.25]);
        assert_eq!(there, [1.5, 2.0, 2.75]);
        let back = frame.from_common(there);
        assert!(back.iter().zip([0.5, 0.0, -0.25]).all(|(a, b)| (a - b).abs() < 1e-12));
    }

    /// The guard this module exists for: a second transform would move the mass properties twice.
    #[test]
    fn transforming_into_the_same_frame_twice_is_refused() {
        let base = Frame::at("base", [1.0, 0.0, 0.0]);
        let mut bodies = vec![BodySpec::point(
            vec![slot()],
            2.0,
            [1.0, 0.0, 0.0],
            Frame::common("assembly"),
        )];
        let moved = to_frame(&mut bodies, &base).expect("the first transform");
        assert_eq!(moved.bodies, 1);
        assert_eq!(bodies[0].centre_m, [0.0, 0.0, 0.0]);
        let again = to_frame(&mut bodies, &base);
        assert_eq!(
            again,
            Err(Error::AlreadyInFrame {
                body: 0,
                frame: "base".into()
            })
        );
        assert_eq!(bodies[0].centre_m, [0.0, 0.0, 0.0], "nothing moved twice");
    }

    #[test]
    fn a_saved_study_refuses_another_schema_and_an_unknown_field() {
        let settings = StudySettings::default();
        let text = settings.to_json().expect("a study encodes");
        assert!(text.contains("lince.motion-study/1"));
        assert_eq!(StudySettings::from_json(&text), Ok(settings));
        assert!(matches!(
            StudySettings::from_json(&text.replace("motion-study/1", "motion-study/2")),
            Err(Error::Schema { .. })
        ));
        assert!(StudySettings::from_json(r#"{"schema":"lince.motion-study/1","wheels":2}"#).is_err());
    }

    #[test]
    fn a_checkpoint_names_the_key_that_differs() {
        let checkpoint = Checkpoint {
            assembly_hash: "aaaa".into(),
            solver: "rolling/1".into(),
            inputs_hash: "cccc".into(),
            at_ns: 500_000_000,
            state: Vec::new(),
        };
        assert_eq!(checkpoint.accepts("aaaa", "rolling/1", "cccc"), Ok(()));
        let refused = checkpoint
            .accepts("bbbb", "rolling/1", "cccc")
            .expect_err("a different assembly");
        assert_eq!(refused.key(), "assembly hash");
    }
}
