//! Physical joints driving an authored rig (stage 142; task 18.T06, D18.1, D11.4): a bounded
//! planar chain of revolute joints whose links are actual bodies with mass and inertia (each
//! with its provenance and unit), joint limits, motors with a torque limit and a contact with
//! the floor, mapped explicitly from the joints of an authored rig.
//!
//! - **The map.** [`map_rig`] takes the rig's joints as they stand at rest ([`RigJoint`]) and a
//!   correspondence from rig joint names to links. It is supported only when every link has one
//!   rig joint, the joints follow the chain's parent order, every hinge axis is the plane's
//!   normal within [`AXIS_TOLERANCE`] degrees, every joint lies in the plane and every link's
//!   length is the rig's distance to the next joint within [`LENGTH_TOLERANCE`] metres (so a rig
//!   authored in other units is refused, not rescaled). Anything else is refused with its reason
//!   ([`MapError`]); the chain keeps its last valid map and returns to its last valid pose.
//! - **One authority at a time** ([`Controller`]). Under `Animation` the authored pose drives the
//!   bodies kinematically and nothing integrates; under `Motors` the authored pose is only the
//!   motors' target and the solver alone writes the pose; under `Passive` the motors are off. A
//!   clip never overwrites a solver step. The root joint stays where its placement puts it: the
//!   chain moves no root, so root motion is applied once, by whoever owns the placement.
//! - **Handoff.** A switch takes effect at the next step boundary. Animation to physics carries
//!   the pose and the authored rate over exactly. Physics to animation keeps the physical pose
//!   and blends to the authored one over [`BLEND`] with a smoothstep weight. Each switch is
//!   recorded with its pose and rate jumps ([`Handoff`]).
//! - **Recovery.** A step that leaves the chain non-finite or outside its limits, or an authored
//!   pose outside the limits, is not taken: the chain holds its last valid pose and counts a
//!   recovery.
//! - **Kernel.** [`Articulation`] is a domain of the time and event kernel at the Dynamics step
//!   (1/120 s, [`SUBSTEPS`] substeps), with its controller, targets and observations as ports,
//!   snapshots and a state hash, so a capture can replay it.
//!
//! - **Loads out.** [`Articulation::reactions`] and [`Articulation::power_w`] put the chain's
//!   hinge reactions, their rates, their points and the tip's floor contact into the shape
//!   17 (the coupled experiment) and 07 (loads and heat) take them,
//!   [`crate::jointed::study::Reactions`], time-stamped at the chain's own clock (Ailuros 08
//!   "Expose power and reactions to 17 and 07").
//!
//! The planar reduced-coordinate model stands beside rapier's worlds, as the mechanical aggregate
//! does. It is a reduced model by choice, not for want of a spatial one: [`crate::jointed`] now
//! builds all six mate kinds as rapier joints, and a chain mapped here still goes through this
//! planar model because a planar chain's limits, motors and handoff are what stage 142 asks for.

use std::collections::BTreeMap;
use std::fmt;

use lince_wire::stepping::{
    Advanced, Clock, DYNAMICS, Dim, Port, PortId, Snapshot, StateBytes, StateHasher, StepError,
    Stepping, Time, Ty, Value,
};
use lince_wire::{DT, TICK_NS};

use crate::jointed::study;

/// Spatial assembly frames and the physical articulation behind Motion study.
pub mod spatial;

/// Gravity along −y, m/s².
pub const GRAVITY: f64 = 9.81;
/// Substeps of each 1/120 s step.
pub const SUBSTEPS: u32 = 10;
/// How long physics hands back to animation, ns.
pub const BLEND: Time = 250_000_000;
/// The most a hinge axis may stand from the plane's normal, degrees.
pub const AXIS_TOLERANCE: f64 = 1.0;
/// The most a link's length may differ from the rig's joint distance, metres.
pub const LENGTH_TOLERANCE: f64 = 1e-3;
/// The most links a chain holds.
pub const MAX_LINKS: usize = 8;
/// How far past a limit a state may stand and still be valid, radians.
const LIMIT_SLACK: f64 = 1e-9;
/// The floor contact: stiffness N/m, damping N·s/m, friction coefficient and the speed below
/// which friction is regularised, m/s.
const CONTACT_STIFFNESS: f64 = 20_000.0;
const CONTACT_DAMPING: f64 = 60.0;
const FRICTION: f64 = 0.6;
const SLIP: f64 = 0.01;
/// Joint damping when the motors are off, N·m·s/rad.
const PASSIVE_DAMPING: f64 = 0.05;
/// The finite-difference step of the mass matrix's derivative, radians.
const DIFF: f64 = 1e-6;
/// The most steps one advance takes (a minute of the Dynamics clock); the rest waits for the
/// next advance.
const MAX_STEPS: u32 = 120 * 60;
/// How many handoffs are kept for inspection.
const HANDOFFS: usize = 8;

/// Where a mass or an inertia comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provenance {
    /// Given by the author.
    Authored,
    /// Derived from the mass and length as a uniform rod about its centre: m·l²/12.
    UniformRod,
}

impl Provenance {
    pub fn name(self) -> &'static str {
        match self {
            Provenance::Authored => "authored",
            Provenance::UniformRod => "uniform rod",
        }
    }
}

/// A joint motor: a proportional–derivative drive with a torque limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motor {
    /// N·m/rad.
    pub stiffness: f64,
    /// N·m·s/rad.
    pub damping: f64,
    /// N·m.
    pub max_torque: f64,
}

/// A body between two joints: the hinge at its start turns it in its parent's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    /// Metres from its hinge to the next.
    pub length: f64,
    /// Kilograms.
    pub mass: f64,
    pub mass_from: Provenance,
    /// Where its centre of mass lies, as a fraction of its length from its hinge.
    pub com: f64,
    /// Its moment of inertia about its centre of mass and the plane's normal, kg·m².
    pub inertia: f64,
    pub inertia_from: Provenance,
    /// The hinge's lower and upper angles, radians.
    pub limits: [f64; 2],
    pub motor: Motor,
}

impl Link {
    /// A uniform rod of authored mass: its centre in the middle, its inertia m·l²/12.
    pub fn rod(name: &str, length: f64, mass: f64, limits: [f64; 2], motor: Motor) -> Link {
        Link {
            name: name.to_string(),
            length,
            mass,
            mass_from: Provenance::Authored,
            com: 0.5,
            inertia: mass * length * length / 12.0,
            inertia_from: Provenance::UniformRod,
            limits,
            motor,
        }
    }
}

/// The bodies of a planar serial chain hinged at the origin, and the floor beneath it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub links: Vec<Link>,
    /// The floor's height, metres (y up).
    pub floor: f64,
}

/// A rig joint as it stands at rest, in the rig's space (metres).
#[derive(Clone, Debug, PartialEq)]
pub struct RigJoint {
    pub name: String,
    pub parent: Option<usize>,
    pub origin: [f64; 3],
    /// The axis its bend coordinate turns about.
    pub axis: [f64; 3],
}

/// Why a chain or a map is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum MapError {
    /// The chain itself is not usable: what is wrong.
    Chain(&'static str),
    /// No rig joint is mapped to this link.
    Unmapped(String),
    /// A rig joint or a link is named twice.
    Duplicate(String),
    /// The rig has no joint of this name.
    Missing(String),
    /// The joint mapped to a link is not the child of the joint mapped to the link before.
    Hierarchy(String),
    /// The joint's axis stands this many degrees from the plane's normal.
    Axes(String, f64),
    /// The joint lies off the plane.
    Plane(String),
    /// The rig's distance from this joint to the next is not the link's length.
    Length { joint: String, rig: f64, link: f64 },
    /// The last mapped joint has no child to end its link.
    NoEnd(String),
    /// The pose carried over stands outside this link's limits, radians.
    Limits { link: String, angle: f64 },
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapError::Chain(what) => write!(f, "The chain is not usable: {what}."),
            MapError::Unmapped(link) => write!(f, "No rig joint drives the link {link}."),
            MapError::Duplicate(name) => write!(f, "{name} is mapped twice."),
            MapError::Missing(name) => write!(f, "The rig has no joint {name}."),
            MapError::Hierarchy(name) => {
                write!(f, "{name} is not the child of the joint before it.")
            }
            MapError::Axes(name, degrees) => write!(
                f,
                "{name}'s axis stands {degrees:.1}° from the hinge axis (at most {AXIS_TOLERANCE}°)."
            ),
            MapError::Plane(name) => write!(f, "{name} lies off the mechanism's plane."),
            MapError::Length { joint, rig, link } => write!(
                f,
                "From {joint} the rig measures {rig:.3} m and the link {link:.3} m."
            ),
            MapError::NoEnd(name) => write!(f, "{name} has no child joint to end its link."),
            MapError::Limits { link, angle } => write!(
                f,
                "The pose puts {link} at {:.1}°, outside its limits.",
                angle.to_degrees()
            ),
        }
    }
}

impl std::error::Error for MapError {}

impl Chain {
    /// One to [`MAX_LINKS`] links with positive finite lengths, masses and inertias, centres on
    /// the link, ordered finite limits and non-negative motors; a finite floor.
    pub fn validate(&self) -> Result<(), MapError> {
        if self.links.is_empty() || self.links.len() > MAX_LINKS {
            return Err(MapError::Chain("it holds one to eight links"));
        }
        if !self.floor.is_finite() {
            return Err(MapError::Chain("its floor is not finite"));
        }
        for l in &self.links {
            let positive = |v: f64| v.is_finite() && v > 0.0;
            if !positive(l.length) || !positive(l.mass) || !positive(l.inertia) {
                return Err(MapError::Chain(
                    "every link has a positive length, mass and inertia",
                ));
            }
            if !(0.0..=1.0).contains(&l.com) {
                return Err(MapError::Chain("every centre of mass lies on its link"));
            }
            let [lo, hi] = l.limits;
            if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                return Err(MapError::Chain("every hinge has ordered finite limits"));
            }
            let m = l.motor;
            if [m.stiffness, m.damping, m.max_torque]
                .iter()
                .any(|v| !v.is_finite() || *v < 0.0)
            {
                return Err(MapError::Chain("every motor is finite and non-negative"));
            }
        }
        Ok(())
    }

    fn physical_key(&self) -> u64 {
        let mut hash = StateHasher::new();
        hash.f64(self.floor);
        hash.u64(self.links.len() as u64);
        for l in &self.links {
            hash.u64(l.name.len() as u64);
            hash.bytes(l.name.as_bytes());
            hash.bytes(&[l.mass_from as u8, l.inertia_from as u8]);
            for v in [
                l.length,
                l.mass,
                l.com,
                l.inertia,
                l.limits[0],
                l.limits[1],
                l.motor.stiffness,
                l.motor.damping,
                l.motor.max_torque,
            ] {
                hash.f64(v);
            }
        }
        hash.finish()
    }

    fn len(&self) -> usize {
        self.links.len()
    }

    /// Each link's absolute angle.
    fn absolute(q: &[f64]) -> Vec<f64> {
        let mut sum = 0.0;
        q.iter()
            .map(|a| {
                sum += a;
                sum
            })
            .collect()
    }

    /// The hinges and the tip, metres.
    pub fn points(&self, q: &[f64]) -> Vec<[f64; 2]> {
        let theta = Chain::absolute(q);
        let mut at = [0.0, 0.0];
        let mut out = vec![at];
        for (l, t) in self.links.iter().zip(&theta) {
            at = [at[0] + l.length * t.cos(), at[1] + l.length * t.sin()];
            out.push(at);
        }
        out
    }

    /// The Jacobian of the point `along` metres down link `link`: one column per joint.
    fn jacobian(&self, q: &[f64], link: usize, along: f64) -> Vec<[f64; 2]> {
        let theta = Chain::absolute(q);
        (0..self.len())
            .map(|k| {
                self.links
                    .iter()
                    .zip(&theta)
                    .enumerate()
                    .take(link.saturating_add(1))
                    .skip(k)
                    .fold([0.0, 0.0], |mut col, (j, (l, t))| {
                        let reach = if j == link { along } else { l.length };
                        col[0] -= reach * t.sin();
                        col[1] += reach * t.cos();
                        col
                    })
            })
            .collect()
    }

    fn mass_matrix(&self, q: &[f64]) -> Vec<Vec<f64>> {
        let n = self.len();
        let mut m = vec![vec![0.0; n]; n];
        for (i, l) in self.links.iter().enumerate() {
            let jv = self.jacobian(q, i, l.com * l.length);
            for (a, row) in m.iter_mut().enumerate() {
                for (b, cell) in row.iter_mut().enumerate() {
                    let mut v = l.mass * (jv[a][0] * jv[b][0] + jv[a][1] * jv[b][1]);
                    if a <= i && b <= i {
                        v += l.inertia;
                    }
                    *cell += v;
                }
            }
        }
        m
    }

    /// The generalised gravity force: ∂V/∂q.
    fn gravity(&self, q: &[f64]) -> Vec<f64> {
        let mut g = vec![0.0; self.len()];
        for (i, l) in self.links.iter().enumerate() {
            let jv = self.jacobian(q, i, l.com * l.length);
            for (k, gk) in g.iter_mut().enumerate() {
                *gk += l.mass * GRAVITY * jv[k][1];
            }
        }
        g
    }

    /// The Coriolis and centrifugal force from the mass matrix's derivative.
    fn coriolis(&self, q: &[f64], qd: &[f64]) -> Vec<f64> {
        let n = self.len();
        let derivative: Vec<Vec<Vec<f64>>> = (0..n)
            .map(|b| {
                let mut up = q.to_vec();
                let mut down = q.to_vec();
                up[b] += DIFF;
                down[b] -= DIFF;
                let (mu, md) = (self.mass_matrix(&up), self.mass_matrix(&down));
                (0..n)
                    .map(|r| {
                        (0..n)
                            .map(|c| (mu[r][c] - md[r][c]) / (2.0 * DIFF))
                            .collect()
                    })
                    .collect()
            })
            .collect();
        (0..n)
            .map(|k| {
                let mut c = 0.0;
                for (a, ra) in qd.iter().enumerate() {
                    for (b, rb) in qd.iter().enumerate() {
                        c += (derivative[b][k][a] - 0.5 * derivative[k][a][b]) * ra * rb;
                    }
                }
                c
            })
            .collect()
    }

    /// The floor's force on the tip, N, and the tip's penetration, metres.
    fn floor_force(&self, q: &[f64], qd: &[f64]) -> ([f64; 2], f64) {
        let n = self.len();
        let tip = self.points(q)[n];
        let depth = self.floor - tip[1];
        if depth <= 0.0 {
            return ([0.0, 0.0], 0.0);
        }
        let last = &self.links[n - 1];
        let j = self.jacobian(q, n - 1, last.length);
        let v = j.iter().zip(qd).fold([0.0, 0.0], |acc, (c, r)| {
            [acc[0] + c[0] * r, acc[1] + c[1] * r]
        });
        let normal = (CONTACT_STIFFNESS * depth - CONTACT_DAMPING * v[1]).max(0.0);
        let tangent = -FRICTION * normal * (v[0] / SLIP).tanh();
        ([tangent, normal], depth)
    }

    /// One substep of `dt` seconds under joint torques `tau`; returns the floor's force and the
    /// penetration.
    fn substep(&self, s: &mut State, tau: &[f64], dt: f64) -> ([f64; 2], f64) {
        let n = self.len();
        let m = self.mass_matrix(&s.q);
        let g = self.gravity(&s.q);
        let c = self.coriolis(&s.q, &s.qd);
        let (force, depth) = self.floor_force(&s.q, &s.qd);
        let last = &self.links[n - 1];
        let j = self.jacobian(&s.q, n - 1, last.length);
        let rhs: Vec<f64> = (0..n)
            .map(|k| tau[k] - c[k] - g[k] + j[k][0] * force[0] + j[k][1] * force[1])
            .collect();
        let qdd = solve(m, rhs);
        for (((q, qd), acc), l) in
            s.q.iter_mut()
                .zip(s.qd.iter_mut())
                .zip(&qdd)
                .zip(&self.links)
        {
            *qd += acc * dt;
            *q += *qd * dt;
            let [lo, hi] = l.limits;
            if *q < lo {
                *q = lo;
                *qd = qd.max(0.0);
            } else if *q > hi {
                *q = hi;
                *qd = qd.min(0.0);
            }
        }
        (force, depth)
    }

    /// Whether `q` is finite and inside every limit.
    fn admits(&self, q: &[f64]) -> bool {
        q.len() == self.len() && q.iter().enumerate().all(|(k, a)| self.admits_one(k, *a))
    }

    /// Whether link `k`'s hinge admits angle `a`.
    fn admits_one(&self, k: usize, a: f64) -> bool {
        self.links.get(k).is_some_and(|l| {
            a.is_finite() && (l.limits[0] - LIMIT_SLACK..=l.limits[1] + LIMIT_SLACK).contains(&a)
        })
    }
}

/// Solves `m x = b` by Gaussian elimination with partial pivoting; a singular row gives zero.
fn solve(mut m: Vec<Vec<f64>>, mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&x, &y| m[x][col].abs().total_cmp(&m[y][col].abs()))
            .unwrap_or(col);
        m.swap(col, pivot);
        b.swap(col, pivot);
        let p = m[col][col];
        if p.abs() < 1e-300 {
            continue;
        }
        let (top, bottom) = m.split_at_mut(col + 1);
        let (b_top, b_bottom) = b.split_at_mut(col + 1);
        let (pivot_row, pivot_b) = (&top[col], b_top[col]);
        for (row, rb) in bottom.iter_mut().zip(b_bottom.iter_mut()) {
            let f = row[col] / p;
            for (x, y) in row.iter_mut().zip(pivot_row).skip(col) {
                *x -= f * y;
            }
            *rb -= f * pivot_b;
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let done: f64 = m[row]
            .iter()
            .zip(&x)
            .skip(row + 1)
            .map(|(a, v)| a * v)
            .sum();
        let p = m[row][row];
        x[row] = if p.abs() < 1e-300 {
            0.0
        } else {
            (b[row] - done) / p
        };
    }
    x
}

/// A supported map from rig joints to links.
#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    /// The rig joint driving each link, by name, in link order.
    pub joints: Vec<String>,
    /// Each link's rest angle in its parent's frame: a link's hinge angle is its rig bend plus
    /// this, radians.
    pub offsets: Vec<f64>,
}

impl Mapping {
    /// The hinge angles of rig bends given in degrees, in link order.
    pub fn to_physical(&self, bends: &[f64]) -> Vec<f64> {
        self.offsets
            .iter()
            .enumerate()
            .map(|(k, o)| bends.get(k).copied().unwrap_or(0.0).to_radians() + o)
            .collect()
    }

    /// The rig bends, degrees, of hinge angles.
    pub fn to_rig(&self, q: &[f64]) -> Vec<f64> {
        q.iter()
            .zip(&self.offsets)
            .map(|(a, o)| (a - o).to_degrees())
            .collect()
    }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Checks a correspondence from rig joint names to link indices against `rig` (at rest) and
/// `chain`; see the module's rules.
pub fn map_rig(
    rig: &[RigJoint],
    chain: &Chain,
    pairs: &[(&str, usize)],
) -> Result<Mapping, MapError> {
    chain.validate()?;
    let n = chain.len();
    let mut joint_of: Vec<Option<usize>> = vec![None; n];
    for (name, link) in pairs {
        let joint = rig
            .iter()
            .position(|j| j.name == *name)
            .ok_or_else(|| MapError::Missing((*name).to_string()))?;
        let slot = joint_of.get_mut(*link).ok_or(MapError::Chain(
            "a map names a link the chain does not have",
        ))?;
        if slot.is_some() || pairs.iter().filter(|(other, _)| other == name).count() > 1 {
            return Err(MapError::Duplicate((*name).to_string()));
        }
        *slot = Some(joint);
    }
    let mut joints = Vec::with_capacity(n);
    for (k, j) in joint_of.iter().enumerate() {
        match j {
            Some(j) => joints.push(*j),
            None => return Err(MapError::Unmapped(chain.links[k].name.clone())),
        }
    }
    for pair in joints.windows(2) {
        if rig[pair[1]].parent != Some(pair[0]) {
            return Err(MapError::Hierarchy(rig[pair[1]].name.clone()));
        }
    }
    for &j in &joints {
        let joint = &rig[j];
        let [x, y, z] = joint.axis;
        let length = (x * x + y * y + z * z).sqrt();
        let degrees = if length > 0.0 && length.is_finite() {
            (z / length).clamp(-1.0, 1.0).acos().to_degrees()
        } else {
            180.0
        };
        if degrees > AXIS_TOLERANCE {
            return Err(MapError::Axes(joint.name.clone(), degrees));
        }
        if !joint.origin.iter().all(|c| c.is_finite()) || joint.origin[2].abs() > LENGTH_TOLERANCE {
            return Err(MapError::Plane(joint.name.clone()));
        }
    }
    let last = joints[n - 1];
    let end = rig
        .iter()
        .position(|j| j.parent == Some(last))
        .ok_or_else(|| MapError::NoEnd(rig[last].name.clone()))?;
    if rig[end].origin[2].abs() > LENGTH_TOLERANCE {
        return Err(MapError::Plane(rig[end].name.clone()));
    }
    let mut offsets = Vec::with_capacity(n);
    let mut before = 0.0;
    for (k, (&joint, link)) in joints.iter().zip(&chain.links).enumerate() {
        let from = rig[joint].origin;
        let to = rig[joints.get(k + 1).copied().unwrap_or(end)].origin;
        let measured = dist(from, to);
        if (measured - link.length).abs() > LENGTH_TOLERANCE {
            return Err(MapError::Length {
                joint: rig[joint].name.clone(),
                rig: measured,
                link: link.length,
            });
        }
        let absolute = (to[1] - from[1]).atan2(to[0] - from[0]);
        offsets.push(absolute - before);
        before = absolute;
    }
    Ok(Mapping {
        joints: joints.iter().map(|&j| rig[j].name.clone()).collect(),
        offsets,
    })
}

/// Who writes the pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Controller {
    /// The authored pose, kinematically; nothing integrates.
    Animation,
    /// The joint motors track the authored pose; the solver writes the pose.
    Motors,
    /// The motors are off; the solver writes the pose.
    Passive,
}

impl Controller {
    pub fn name(self) -> &'static str {
        match self {
            Controller::Animation => "Animation",
            Controller::Motors => "Motors",
            Controller::Passive => "Passive",
        }
    }

    /// Its value on the controller port.
    pub fn code(self) -> i64 {
        match self {
            Controller::Animation => 0,
            Controller::Motors => 1,
            Controller::Passive => 2,
        }
    }

    pub fn from_code(code: i64) -> Option<Controller> {
        match code {
            0 => Some(Controller::Animation),
            1 => Some(Controller::Motors),
            2 => Some(Controller::Passive),
            _ => None,
        }
    }

    fn physical(self) -> bool {
        self != Controller::Animation
    }
}

/// The chain's coordinates: hinge angles (radians) and their rates (radians per second).
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub q: Vec<f64>,
    pub qd: Vec<f64>,
}

/// The tip's contact with the floor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contact {
    pub touching: bool,
    /// The floor's normal force, N (under animation, what it would push with: the pose is not
    /// corrected).
    pub normal: f64,
    /// How far the tip is below the floor, metres.
    pub depth: f64,
}

/// One switch of authority, as it happened at a step boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handoff {
    pub at: Time,
    pub from: Controller,
    pub to: Controller,
    /// The largest change of a hinge angle across the switch, radians.
    pub pose_jump: f64,
    /// The largest change of a hinge rate across the switch, radians per second.
    pub rate_jump: f64,
}

/// A physics-to-animation blend in progress.
#[derive(Clone, Debug, PartialEq)]
struct Blend {
    start: Time,
    /// The physical pose minus the authored one when the blend began.
    offset: Vec<f64>,
}

/// The input that chooses the controller ([`Controller::code`]).
pub const CONTROLLER: PortId = 0;
/// The output that says whether the tip touches the floor.
pub const TOUCHING: PortId = 1;
/// The output of the floor's normal force, N.
pub const NORMAL: PortId = 2;
/// The ports before the per-link ones.
const FIXED_PORTS: usize = 3;
/// Ports per link: target, target rate, angle, rate.
const LINK_PORTS: usize = 4;

/// What a link port carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkPort {
    /// Input: the authored hinge angle, radians.
    Target,
    /// Input: the authored hinge rate, radians per second.
    TargetRate,
    /// Output: the hinge angle.
    Angle,
    /// Output: the hinge rate.
    Rate,
}

/// The port of `kind` for link `link`.
pub fn link_port(link: usize, kind: LinkPort) -> PortId {
    let k = match kind {
        LinkPort::Target => 0,
        LinkPort::TargetRate => 1,
        LinkPort::Angle => 2,
        LinkPort::Rate => 3,
    };
    PortId::try_from(FIXED_PORTS + link * LINK_PORTS + k).unwrap_or(PortId::MAX)
}

/// Influence ports follow the legacy target and measurement ports so that a
/// stored capture keeps all of its original port numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Influence {
    Torque,
    AngularImpulse,
}

const MOMENT: Dim = Dim::MASS
    .times(Dim::LENGTH)
    .times(Dim::LENGTH)
    .per(Dim::TIME.times(Dim::TIME));

/// Signed work in joules, accumulated separately for motors and external
/// actions. Passive damping is not motor work.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Work {
    pub motor_j: f64,
    pub external_j: f64,
}

/// The mutable part of an articulation, as a snapshot holds it.
#[derive(Clone, Debug, PartialEq)]
struct Live {
    mapping: Mapping,
    controller: Controller,
    pending: Option<Controller>,
    targets: Vec<f64>,
    target_rates: Vec<f64>,
    external_nm: Vec<f64>,
    work: Work,
    state: State,
    last_valid: (Time, State),
    blend: Option<Blend>,
    contact: Contact,
    handoffs: Vec<Handoff>,
    recoveries: u32,
    now: Time,
    steps: u64,
}

/// A mapped chain on the kernel's Dynamics clock.
#[derive(Debug)]
pub struct Articulation {
    name: String,
    chain: Chain,
    ports: Vec<Port>,
    live: Live,
}

impl Articulation {
    /// The chain mapped from `rig` through `pairs`, at its rig's rest pose (every bend zero),
    /// under animation.
    pub fn new(
        name: &str,
        chain: Chain,
        rig: &[RigJoint],
        pairs: &[(&str, usize)],
    ) -> Result<Articulation, MapError> {
        let mapping = map_rig(rig, &chain, pairs)?;
        let n = chain.len();
        let q = mapping.to_physical(&vec![0.0; n]);
        if let Some(k) = (0..n).find(|&k| !chain.admits_one(k, q[k])) {
            return Err(MapError::Limits {
                link: chain.links[k].name.clone(),
                angle: q[k],
            });
        }
        let angle = Ty::real(Dim::NONE);
        let rate = Ty::real(Dim::NONE.per(Dim::TIME));
        let force = Ty::real(Dim::MASS.times(Dim::LENGTH).per(Dim::TIME.times(Dim::TIME)));
        let mut ports = vec![
            Port::input("controller", Ty::Int),
            Port::output("tip.touching", Ty::Bool),
            Port::output("tip.normal", force),
        ];
        for l in &chain.links {
            ports.push(Port::input(&format!("{}.target", l.name), angle));
            ports.push(Port::input(&format!("{}.target_rate", l.name), rate));
            ports.push(Port::output(&format!("{}.angle", l.name), angle));
            ports.push(Port::output(&format!("{}.rate", l.name), rate));
        }
        for l in &chain.links {
            ports.push(Port::input(&format!("{}.torque", l.name), Ty::real(MOMENT)));
            ports.push(Port::input(
                &format!("{}.angular_impulse", l.name),
                Ty::real(MOMENT.times(Dim::TIME)),
            ));
        }
        let state = State {
            q: q.clone(),
            qd: vec![0.0; n],
        };
        Ok(Articulation {
            name: name.to_string(),
            chain,
            ports,
            live: Live {
                mapping,
                controller: Controller::Animation,
                pending: None,
                targets: q,
                target_rates: vec![0.0; n],
                external_nm: vec![0.0; n],
                work: Work::default(),
                state: state.clone(),
                last_valid: (0, state),
                blend: None,
                contact: Contact::default(),
                handoffs: Vec::new(),
                recoveries: 0,
                now: 0,
                steps: 0,
            },
        })
    }

    pub fn influence_port(&self, link: usize, kind: Influence) -> Option<PortId> {
        if link >= self.chain.len() {
            return None;
        }
        let offset = usize::from(kind == Influence::AngularImpulse);
        PortId::try_from(FIXED_PORTS + self.chain.len() * LINK_PORTS + 2 * link + offset).ok()
    }

    pub fn work(&self) -> Work {
        self.live.work
    }

    /// The torque applied at each hinge as it stands, N·m: the external hold, plus the motor's
    /// bounded effort under [`Controller::Motors`] or the passive damping under
    /// [`Controller::Passive`]. Under [`Controller::Animation`] nothing is applied, because
    /// nothing integrates.
    pub fn joint_torques(&self) -> Vec<f64> {
        let s = &self.live.state;
        (0..self.chain.len())
            .map(|k| {
                let l = &self.chain.links[k];
                self.live.external_nm[k]
                    + match self.live.controller {
                        Controller::Motors => {
                            let raw = l.motor.stiffness * (self.live.targets[k] - s.q[k])
                                + l.motor.damping * (self.live.target_rates[k] - s.qd[k]);
                            raw.clamp(-l.motor.max_torque, l.motor.max_torque)
                        }
                        Controller::Passive => -PASSIVE_DAMPING * s.qd[k],
                        Controller::Animation => 0.0,
                    }
            })
            .collect()
    }

    /// The chain's reactions in the shape 17 (the coupled experiment) and 07 (loads and heat)
    /// take them, time-stamped at the chain's own clock.
    ///
    /// The chain is planar, so hinge `k`'s reaction is a moment about the plane's normal and its
    /// twist is the hinge rate about the same axis; its point is hinge `k`'s position, with zero
    /// on the normal. The tip's floor contact is reported with its normal force. The planar model
    /// does not retain the tangential contact force, so the contact's own friction loss is left
    /// at zero here and the losses this reports are the hinges'; what the floor dissipates is
    /// measured by the rigid world, not by this reduction.
    pub fn reactions(&self) -> study::Reactions {
        let points = self.points();
        let torques = self.joint_torques();
        let mut by_constraint = BTreeMap::new();
        let mut by_constraint_twist = BTreeMap::new();
        let mut by_constraint_at = BTreeMap::new();
        for (k, tau) in torques.iter().enumerate() {
            by_constraint.insert(k, [0.0, 0.0, 0.0, 0.0, 0.0, *tau]);
            by_constraint_twist.insert(
                k,
                [
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    self.live.state.qd.get(k).copied().unwrap_or(0.0),
                ],
            );
            let at = points.get(k).copied().unwrap_or([0.0; 2]);
            by_constraint_at.insert(k, [at[0], at[1], 0.0]);
        }
        let tip = points.last().copied().unwrap_or([0.0; 2]);
        let contact = self.live.contact;
        let by_contact = if contact.touching {
            vec![study::Contact {
                at_m: [tip[0], tip[1], 0.0],
                normal: [0.0, 1.0, 0.0],
                normal_n: contact.normal,
                friction_n: 0.0,
                slip_m_s: 0.0,
            }]
        } else {
            Vec::new()
        };
        study::Reactions {
            by_constraint,
            by_contact,
            by_constraint_twist,
            by_constraint_at,
            at_ns: self.live.now,
        }
    }

    /// The mechanical power crossing the chain's hinges and its floor contact, watts. Positive
    /// is power put into the chain.
    pub fn power_w(&self) -> f64 {
        self.reactions().power_w()
    }

    /// Apply an instantaneous generalized impulse at the current boundary.
    /// The coupled velocity jump solves M(q) Δv = J, including the finite
    /// inertia of every affected link. It changes no pose or target.
    pub fn angular_impulse(&mut self, link: usize, j_nm_s: f64) -> Result<f64, &'static str> {
        if link >= self.chain.len() || !self.live.controller.physical() || !j_nm_s.is_finite() {
            return Err("impulse requires an active physical hinge and a finite value");
        }
        let s = &self.live.state;
        let mut applied = vec![0.0; self.chain.len()];
        applied[link] = j_nm_s;
        let delta = solve(self.chain.mass_matrix(&s.q), applied);
        let added = j_nm_s * (s.qd[link] + 0.5 * delta[link]);
        if !(self.live.work.external_j + added).is_finite()
            || delta.iter().zip(&s.qd).any(|(a, b)| !(a + b).is_finite())
        {
            return Err("non-finite hinge response");
        }
        for (rate, dv) in self.live.state.qd.iter_mut().zip(delta) {
            *rate += dv;
        }
        self.live.work.external_j += added;
        Ok(added)
    }

    /// Set a generalized external load until the owner expires or releases
    /// the hold. Writing zero at release is allowed during handoff.
    pub fn external_torque(&mut self, link: usize, nm: f64) -> Result<(), &'static str> {
        if link >= self.chain.len()
            || !nm.is_finite()
            || nm != 0.0 && !self.live.controller.physical()
        {
            return Err("torque requires an active physical hinge and a finite value");
        }
        self.live.external_nm[link] = nm;
        Ok(())
    }

    pub fn chain(&self) -> &Chain {
        &self.chain
    }

    pub fn mapping(&self) -> &Mapping {
        &self.live.mapping
    }

    pub fn controller(&self) -> Controller {
        self.live.controller
    }

    pub fn state(&self) -> &State {
        &self.live.state
    }

    /// The hinge angles, degrees.
    pub fn angles(&self) -> Vec<f64> {
        self.live.state.q.iter().map(|a| a.to_degrees()).collect()
    }

    /// The pose as rig bends, degrees, through the current map.
    pub fn rig_bends(&self) -> Vec<f64> {
        self.live.mapping.to_rig(&self.live.state.q)
    }

    pub fn contact(&self) -> Contact {
        self.live.contact
    }

    /// The hinges and the tip, metres.
    pub fn points(&self) -> Vec<[f64; 2]> {
        self.chain.points(&self.live.state.q)
    }

    /// The switches so far, the latest last (at most eight).
    pub fn handoffs(&self) -> &[Handoff] {
        &self.live.handoffs
    }

    /// How often the chain returned to its last valid pose.
    pub fn recoveries(&self) -> u32 {
        self.live.recoveries
    }

    /// When the last valid pose was taken.
    pub fn last_valid_at(&self) -> Time {
        self.live.last_valid.0
    }

    /// Whether a blend from physics to animation is under way.
    pub fn blending(&self) -> bool {
        self.live.blend.is_some()
    }

    /// Asks for `to` from the next step boundary (the controller port does the same).
    pub fn switch(&mut self, to: Controller) {
        self.live.pending = Some(to);
    }

    /// Maps the chain from `rig` through `pairs` instead, keeping the bodies' pose. Refused when
    /// the map is not supported or the pose, read through it as rig bends, stands outside the
    /// limits: the chain then keeps its map and returns to its last valid pose.
    pub fn remap(&mut self, rig: &[RigJoint], pairs: &[(&str, usize)]) -> Result<(), MapError> {
        let result = map_rig(rig, &self.chain, pairs).and_then(|mapping| {
            let bends = self.live.mapping.to_rig(&self.live.state.q);
            let q = mapping.to_physical(&bends);
            match (0..q.len()).find(|&k| !self.chain.admits_one(k, q[k])) {
                Some(k) => Err(MapError::Limits {
                    link: self.chain.links[k].name.clone(),
                    angle: q[k],
                }),
                None => Ok((mapping, q)),
            }
        });
        match result {
            Ok((mapping, q)) => {
                self.live.external_nm.fill(0.0);
                self.live.mapping = mapping;
                self.live.state.q = q;
                self.live.targets = self.live.state.q.clone();
                self.live.last_valid = (self.live.now, self.live.state.clone());
                Ok(())
            }
            Err(e) => {
                self.recover();
                Err(e)
            }
        }
    }

    /// Returns to the last valid pose, at rest.
    fn recover(&mut self) {
        self.live.external_nm.fill(0.0);
        self.live.state = self.live.last_valid.1.clone();
        self.live.state.qd.iter_mut().for_each(|r| *r = 0.0);
        self.live.blend = None;
        self.live.recoveries = self.live.recoveries.saturating_add(1);
    }

    /// Sets the authored pose as rig bends and their rates, degrees and degrees per second, in
    /// link order, through the ports.
    pub fn set_rig_targets(&mut self, bends: &[f64], rates: &[f64]) -> Result<(), StepError> {
        let q = self.live.mapping.to_physical(bends);
        for (k, a) in q.iter().enumerate() {
            Self::real_input(link_port(k, LinkPort::Target), Value::Real(*a), Dim::NONE)?;
            let rate = rates.get(k).copied().unwrap_or_default().to_radians();
            Self::real_input(
                link_port(k, LinkPort::TargetRate),
                Value::Real(rate),
                Dim::NONE.per(Dim::TIME),
            )?;
        }
        for (k, a) in q.iter().enumerate() {
            self.set_input(link_port(k, LinkPort::Target), Value::Real(*a))?;
            let r = rates.get(k).copied().unwrap_or(0.0).to_radians();
            self.set_input(link_port(k, LinkPort::TargetRate), Value::Real(r))?;
        }
        Ok(())
    }

    fn step_once(&mut self) {
        let next = self.live.now.saturating_add(TICK_NS);
        if let Some(to) = self.live.pending.take() {
            self.hand_off(to);
        }
        let n = self.chain.len();
        match self.live.controller {
            Controller::Animation => {
                let wanted: Vec<f64> = match &self.live.blend {
                    Some(blend) => {
                        let s = next.saturating_sub(blend.start) as f64 / BLEND as f64;
                        let w = smoothstep(s);
                        (0..n)
                            .map(|k| self.live.targets[k] + blend.offset[k] * (1.0 - w))
                            .collect()
                    }
                    None => self.live.targets.clone(),
                };
                if self
                    .live
                    .blend
                    .as_ref()
                    .is_some_and(|b| next.saturating_sub(b.start) >= BLEND)
                {
                    self.live.blend = None;
                }
                if self.chain.admits(&wanted) {
                    let qd = if self.live.blend.is_some() {
                        (0..n)
                            .map(|k| (wanted[k] - self.live.state.q[k]) / DT)
                            .collect()
                    } else {
                        self.live.target_rates.clone()
                    };
                    self.live.state = State { q: wanted, qd };
                } else {
                    self.recover();
                }
                let (force, depth) = self
                    .chain
                    .floor_force(&self.live.state.q, &self.live.state.qd);
                self.live.contact = Contact {
                    touching: depth > 0.0,
                    normal: force[1],
                    depth,
                };
            }
            Controller::Motors | Controller::Passive => {
                let dt = DT / f64::from(SUBSTEPS);
                let mut contact = Contact::default();
                let mut s = self.live.state.clone();
                let mut work = self.live.work;
                for _ in 0..SUBSTEPS {
                    let mut before = [0.0; MAX_LINKS];
                    before[..n].copy_from_slice(&s.q);
                    let mut tau = [0.0; MAX_LINKS];
                    for (k, effort) in tau[..n].iter_mut().enumerate() {
                        let l = &self.chain.links[k];
                        *effort = self.live.external_nm[k]
                            + if self.live.controller == Controller::Motors {
                                let raw = l.motor.stiffness * (self.live.targets[k] - s.q[k])
                                    + l.motor.damping * (self.live.target_rates[k] - s.qd[k]);
                                raw.clamp(-l.motor.max_torque, l.motor.max_torque)
                            } else {
                                -PASSIVE_DAMPING * s.qd[k]
                            };
                    }
                    let (force, depth) = self.chain.substep(&mut s, &tau[..n], dt);
                    for k in 0..n {
                        let dq = s.q[k] - before[k];
                        work.external_j += self.live.external_nm[k] * dq;
                        if self.live.controller == Controller::Motors {
                            work.motor_j += (tau[k] - self.live.external_nm[k]) * dq;
                        }
                    }
                    if depth > 0.0 {
                        contact = Contact {
                            touching: true,
                            normal: force[1],
                            depth,
                        };
                    }
                }
                if self.chain.admits(&s.q)
                    && s.qd.iter().all(|r| r.is_finite())
                    && work.external_j.is_finite()
                    && work.motor_j.is_finite()
                {
                    self.live.work = work;
                    self.live.state = s;
                } else {
                    self.recover();
                }
                self.live.contact = contact;
            }
        }
        if self.chain.admits(&self.live.state.q) {
            self.live.last_valid = (next, self.live.state.clone());
        }
        self.live.now = next;
        self.live.steps = self.live.steps.saturating_add(1);
    }

    /// Changes the authority at a step boundary, carrying the state over.
    fn hand_off(&mut self, to: Controller) {
        let from = self.live.controller;
        if from == to {
            return;
        }
        let before = self.live.state.clone();
        match (from.physical(), to.physical()) {
            (true, false) => {
                self.live.external_nm.fill(0.0);
                let offset = before
                    .q
                    .iter()
                    .zip(&self.live.targets)
                    .map(|(q, t)| q - t)
                    .collect();
                self.live.blend = Some(Blend {
                    start: self.live.now,
                    offset,
                });
            }
            (false, true) => self.live.blend = None,
            _ => {}
        }
        self.live.controller = to;
        let after = &self.live.state;
        // The rate the new authority starts from: the authored rate under animation.
        let rate_after: &[f64] = if to.physical() {
            &after.qd
        } else {
            &self.live.target_rates
        };
        let handoff = Handoff {
            at: self.live.now,
            from,
            to,
            pose_jump: jump(&before.q, &after.q),
            rate_jump: jump(&before.qd, rate_after),
        };
        self.live.handoffs.push(handoff);
        if self.live.handoffs.len() > HANDOFFS {
            self.live.handoffs.remove(0);
        }
    }

    fn real_input(port: PortId, value: Value, dim: Dim) -> Result<f64, StepError> {
        match value {
            Value::Real(v) if v.is_finite() => Ok(v),
            _ => Err(StepError::WrongType {
                port,
                expected: Ty::real(dim),
            }),
        }
    }
}

/// The largest difference between two lists of numbers.
fn jump(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

fn smoothstep(s: f64) -> f64 {
    let s = s.clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

impl Stepping for Articulation {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        DYNAMICS
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        let mut pairs = Vec::new();
        for k in 0..self.chain.len() {
            if let Some(p) = self.influence_port(k, Influence::AngularImpulse) {
                for i in 0..self.chain.len() {
                    pairs.push((p, link_port(i, LinkPort::Rate)));
                }
            }
        }
        pairs
    }

    fn now(&self) -> Time {
        self.live.now
    }

    fn next_due(&self) -> Option<Time> {
        self.live.now.checked_add(TICK_NS)
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let index = usize::from(port);
        if port == CONTROLLER {
            let code = value.as_int().ok_or(StepError::WrongType {
                port,
                expected: Ty::Int,
            })?;
            let to = Controller::from_code(code).ok_or(StepError::WrongType {
                port,
                expected: Ty::Int,
            })?;
            self.switch(to);
            return Ok(());
        }
        if index >= self.ports.len() {
            return Err(StepError::NoSuchPort(port));
        }
        if index < FIXED_PORTS {
            return Err(StepError::NotAnInput(port));
        }
        let external = FIXED_PORTS + LINK_PORTS * self.chain.len();
        if index >= external {
            let offset = index - external;
            let expected = self.ports[index].ty;
            let invalid = StepError::WrongType { port, expected };
            let v = value.as_real().ok_or_else(|| invalid.clone())?;
            if offset.is_multiple_of(2) {
                self.external_torque(offset / 2, v).map_err(|_| invalid)?;
            } else {
                self.angular_impulse(offset / 2, v).map_err(|_| invalid)?;
            }
            return Ok(());
        }
        let link = (index - FIXED_PORTS) / LINK_PORTS;
        match (index - FIXED_PORTS) % LINK_PORTS {
            0 => {
                self.live.targets[link] = Articulation::real_input(port, value, Dim::NONE)?;
                Ok(())
            }
            1 => {
                self.live.target_rates[link] =
                    Articulation::real_input(port, value, Dim::NONE.per(Dim::TIME))?;
                Ok(())
            }
            _ => Err(StepError::NotAnInput(port)),
        }
    }

    fn output(&self, port: PortId) -> Option<Value> {
        let index = usize::from(port);
        match port {
            CONTROLLER => None,
            TOUCHING => Some(Value::Bool(self.live.contact.touching)),
            NORMAL => Some(Value::Real(self.live.contact.normal)),
            _ if index < self.ports.len() => {
                let link = (index - FIXED_PORTS) / LINK_PORTS;
                match (index - FIXED_PORTS) % LINK_PORTS {
                    2 => self.live.state.q.get(link).map(|a| Value::Real(*a)),
                    3 => self.live.state.qd.get(link).map(|r| Value::Real(*r)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0u32;
        while work < MAX_STEPS
            && self
                .live
                .now
                .checked_add(TICK_NS)
                .is_some_and(|next| next <= t)
        {
            self.step_once();
            work = work.saturating_add(1);
        }
        Advanced {
            reached: self.live.now,
            work,
        }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.live.now,
            hash: self.state_hash(),
            state: Box::new(Saved {
                physical_key: self.chain.physical_key(),
                live: self.live.clone(),
            }),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        if saved.physical_key != self.chain.physical_key() {
            return Err(StepError::ForeignSnapshot);
        }
        self.live = saved.live.clone();
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let l = &self.live;
        let mut h = StateHasher::new();
        h.u64(l.now);
        h.u64(l.steps);
        h.i64(l.controller.code());
        h.i64(l.pending.map_or(-1, Controller::code));
        for v in l
            .targets
            .iter()
            .chain(&l.target_rates)
            .chain(&l.state.q)
            .chain(&l.state.qd)
            .chain(&l.mapping.offsets)
        {
            h.f64(*v);
        }
        for name in &l.mapping.joints {
            h.bytes(name.as_bytes());
            h.bytes(&[0]);
        }
        h.u64(l.last_valid.0);
        for v in l.last_valid.1.q.iter().chain(&l.last_valid.1.qd) {
            h.f64(*v);
        }
        match &l.blend {
            None => h.bytes(&[0]),
            Some(b) => {
                h.bytes(&[1]);
                h.u64(b.start);
                for v in &b.offset {
                    h.f64(*v);
                }
            }
        }
        h.u32(l.recoveries);
        if l.work != Work::default() || l.external_nm.iter().any(|&t| t != 0.0) {
            h.bytes(b"influence-v1");
            for &t in &l.external_nm {
                h.f64(t);
            }
            h.f64(l.work.external_j);
            h.f64(l.work.motor_j);
        }
        h.finish()
    }
}

/// The tag a state's bytes begin with.
const STATE_MAGIC: &[u8; 5] = b"LART2";
const LEGACY_STATE: &[u8; 5] = b"LART1";
/// The longest joint name a state's bytes carry.
const MAX_STATE_NAME: usize = 256;

/// Little-endian writing of a state.
#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn reals(&mut self, v: &[f64]) {
        v.iter().for_each(|x| self.f64(*x));
    }

    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).unwrap_or(u32::MAX));
    }

    fn controller(&mut self, c: Controller) {
        self.u8(u8::try_from(c.code()).unwrap_or(u8::MAX));
    }
}

/// Reading a state back; every read checks the bytes are there.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], StepError> {
        let end = self.at.checked_add(n).ok_or(StepError::ForeignSnapshot)?;
        let out = self
            .bytes
            .get(self.at..end)
            .ok_or(StepError::ForeignSnapshot)?;
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, StepError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, StepError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, StepError> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }

    fn f64(&mut self) -> Result<f64, StepError> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn reals(&mut self, n: usize) -> Result<Vec<f64>, StepError> {
        (0..n).map(|_| self.f64()).collect()
    }

    fn len(&mut self) -> Result<usize, StepError> {
        usize::try_from(self.u32()?).map_err(|_| StepError::ForeignSnapshot)
    }

    fn controller(&mut self) -> Result<Controller, StepError> {
        Controller::from_code(i64::from(self.u8()?)).ok_or(StepError::ForeignSnapshot)
    }
}

impl StateBytes for Articulation {
    fn state_bytes(&self) -> Vec<u8> {
        let l = &self.live;
        let mut w = Writer::default();
        w.0.extend_from_slice(STATE_MAGIC);
        w.len(self.chain.len());
        for name in &l.mapping.joints {
            w.len(name.len());
            w.0.extend_from_slice(name.as_bytes());
        }
        w.reals(&l.mapping.offsets);
        w.controller(l.controller);
        match l.pending {
            None => w.u8(0),
            Some(c) => {
                w.u8(1);
                w.controller(c);
            }
        }
        w.reals(&l.targets);
        w.reals(&l.target_rates);
        w.reals(&l.state.q);
        w.reals(&l.state.qd);
        w.u64(l.last_valid.0);
        w.reals(&l.last_valid.1.q);
        w.reals(&l.last_valid.1.qd);
        match &l.blend {
            None => w.u8(0),
            Some(b) => {
                w.u8(1);
                w.u64(b.start);
                w.reals(&b.offset);
            }
        }
        w.u8(u8::from(l.contact.touching));
        w.f64(l.contact.normal);
        w.f64(l.contact.depth);
        w.len(l.handoffs.len());
        for h in &l.handoffs {
            w.u64(h.at);
            w.controller(h.from);
            w.controller(h.to);
            w.f64(h.pose_jump);
            w.f64(h.rate_jump);
        }
        w.u32(l.recoveries);
        w.u64(l.now);
        w.u64(l.steps);
        w.reals(&l.external_nm);
        w.f64(l.work.external_j);
        w.f64(l.work.motor_j);
        w.u64(self.chain.physical_key());
        w.0
    }

    fn set_state_bytes(&mut self, bytes: &[u8]) -> Result<(), StepError> {
        let mut r = Reader { bytes, at: 0 };
        let magic = r.take(STATE_MAGIC.len())?;
        let legacy = magic == LEGACY_STATE;
        if !legacy && magic != STATE_MAGIC {
            return Err(StepError::ForeignSnapshot);
        }
        let n = self.chain.len();
        if r.len()? != n {
            return Err(StepError::ForeignSnapshot);
        }
        let mut joints = Vec::with_capacity(n);
        for _ in 0..n {
            let len = r.len()?;
            if len > MAX_STATE_NAME {
                return Err(StepError::ForeignSnapshot);
            }
            let name = std::str::from_utf8(r.take(len)?)
                .map_err(|_| StepError::ForeignSnapshot)?
                .to_string();
            joints.push(name);
        }
        let offsets = r.reals(n)?;
        let controller = r.controller()?;
        let pending = match r.u8()? {
            0 => None,
            1 => Some(r.controller()?),
            _ => return Err(StepError::ForeignSnapshot),
        };
        let targets = r.reals(n)?;
        let target_rates = r.reals(n)?;
        let q = r.reals(n)?;
        let qd = r.reals(n)?;
        let valid_at = r.u64()?;
        let valid_q = r.reals(n)?;
        let valid_qd = r.reals(n)?;
        let blend = match r.u8()? {
            0 => None,
            1 => {
                let start = r.u64()?;
                let offset = r.reals(n)?;
                Some(Blend { start, offset })
            }
            _ => return Err(StepError::ForeignSnapshot),
        };
        let touching = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(StepError::ForeignSnapshot),
        };
        let normal = r.f64()?;
        let depth = r.f64()?;
        let count = r.len()?;
        if count > HANDOFFS {
            return Err(StepError::ForeignSnapshot);
        }
        let mut handoffs = Vec::with_capacity(count);
        for _ in 0..count {
            let at = r.u64()?;
            let from = r.controller()?;
            let to = r.controller()?;
            let pose_jump = r.f64()?;
            let rate_jump = r.f64()?;
            handoffs.push(Handoff {
                at,
                from,
                to,
                pose_jump,
                rate_jump,
            });
        }
        let recoveries = r.u32()?;
        let now = r.u64()?;
        let steps = r.u64()?;
        let (external_nm, work) = if legacy {
            (vec![0.0; n], Work::default())
        } else {
            (
                r.reals(n)?,
                Work {
                    external_j: r.f64()?,
                    motor_j: r.f64()?,
                },
            )
        };
        if !legacy && r.u64()? != self.chain.physical_key() {
            return Err(StepError::ForeignSnapshot);
        }
        if r.at != bytes.len()
            || steps.checked_mul(TICK_NS) != Some(now)
            || valid_at > now
            || !valid_at.is_multiple_of(TICK_NS)
            || !self.chain.admits(&q)
            || !self.chain.admits(&valid_q)
            || offsets
                .iter()
                .chain(&qd)
                .chain(&valid_qd)
                .chain(&targets)
                .chain(&target_rates)
                .any(|v| !v.is_finite())
            || joints
                .iter()
                .enumerate()
                .any(|(i, name)| joints[..i].contains(name))
            || blend.as_ref().is_some_and(|b| {
                controller.physical() || b.start > now || b.offset.iter().any(|v| !v.is_finite())
            })
            || handoffs
                .iter()
                .any(|h| h.at > now || !h.pose_jump.is_finite() || !h.rate_jump.is_finite())
            || !normal.is_finite()
            || !depth.is_finite()
            || normal < 0.0
            || depth < 0.0
            || !work.external_j.is_finite()
            || !work.motor_j.is_finite()
            || external_nm
                .iter()
                .any(|t| !t.is_finite() || !controller.physical() && *t != 0.0)
        {
            return Err(StepError::ForeignSnapshot);
        }
        self.live = Live {
            mapping: Mapping { joints, offsets },
            controller,
            pending,
            targets,
            target_rates,
            external_nm,
            work,
            state: State { q, qd },
            last_valid: (
                valid_at,
                State {
                    q: valid_q,
                    qd: valid_qd,
                },
            ),
            blend,
            contact: Contact {
                touching,
                normal,
                depth,
            },
            handoffs,
            recoveries,
            now,
            steps,
        };
        Ok(())
    }
}

/// An articulation's state inside a [`Snapshot`].
#[derive(Clone, Debug)]
struct Saved {
    physical_key: u64,
    live: Live,
}

/// The B41 mechanism's bodies (the rig of `lince_world::motion::fixture::mechanism`: Base at
/// the origin, Link 0.32 m along x, Tip 0.22 m further): an upper link of 1.2 kg and a lower one
/// of 0.6 kg, uniform rods, over a floor 0.5 m below the base.
pub fn mechanism_chain() -> Chain {
    Chain {
        links: vec![
            Link::rod(
                "upper",
                0.32,
                1.2,
                [-170f64.to_radians(), 10f64.to_radians()],
                Motor {
                    stiffness: 60.0,
                    damping: 4.0,
                    max_torque: 12.0,
                },
            ),
            Link::rod(
                "lower",
                0.22,
                0.6,
                [-5f64.to_radians(), 150f64.to_radians()],
                Motor {
                    stiffness: 25.0,
                    damping: 1.5,
                    max_torque: 5.0,
                },
            ),
        ],
        floor: -0.5,
    }
}

/// The mechanism's rig at rest, as [`RigJoint`]s: Base, Link and Tip along x, bending about z.
pub fn mechanism_rig() -> Vec<RigJoint> {
    let joint = |name: &str, parent: Option<usize>, x: f64| RigJoint {
        name: name.to_string(),
        parent,
        origin: [x, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
    };
    vec![
        joint("Base", None, 0.0),
        joint("Link", Some(0), 0.32),
        joint("Tip", Some(1), 0.54),
    ]
}

/// The supported map of the mechanism: Base drives the upper link, Link the lower.
pub const MECHANISM_MAP: [(&str, usize); 2] = [("Base", 0), ("Link", 1)];

#[cfg(test)]
mod tests;
