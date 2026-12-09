//! Assembly relations and joints between placed parts (Workspace 11.T01a, D10.5, D11.6, stage
//! 034).
//!
//! A part placed in another part's frame (its frame parent) may hold relations to it: each
//! connects a stable local port on the part ([`Relation::port`], a frame in the part) to a port
//! on its parent ([`Relation::base`]) and says how the two ports may move ([`Motion`]). A joint
//! (revolute or prismatic) exposes one typed coordinate (radians or metres) with optional limits
//! and the one writer that set it ([`Writer`]); mates (coincident, concentric, parallel, a
//! distance, an angle) remove fewer motions. The relations are a field of the placement, so they
//! are saved, reopened, accepted and undone as one field ([`super::Field::Relations`],
//! [`DocOp::Relate`]).
//!
//! **One least-squares core.** A part's pose in its parent's frame is solved from its relations
//! on [`crate::lsq`]: six coordinates (a translation and a turn, from where it stands), one group
//! of equations per relation. Structural analysis comes first ([`crate::lsq::overdetermined`]),
//! the numeric rank second; a part whose equations are dependent is over-constrained and its
//! diagnostic names the smallest conflicting set of relations ([`diagnose`]). The free motions
//! left are six less the rank. Parts are solved parents first (the order of the frame tree), so
//! a chain is block-triangular and nothing is solved twice.
//!
//! **What is not supported**, and said so: a relation to a part other than the frame parent
//! closes a loop through the frame tree ([`Diagnostic::Loop`] names it); a relation on a part
//! whose frame declares its own unit, or scaled, or with limits that do not hold together, is
//! incompatible ([`Diagnostic::Incompatible`]). Lengths are in the parent frame's unit (metres
//! unless declared), angles in radians.

use std::f64::consts::{PI, TAU};
use std::ops::Range;

use super::{
    Coordinate, Definition, DefinitionKind, DocError, DocOp, Document, MAX_DEPTH, NO_ROTATION,
    Placement, Pose, Rotation, from_degrees, multiply, normalized, rotate, valid_text,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::lsq::{self, Options, Residuals};
use crate::model::Text;

/// The most relations one placement holds.
pub const MAX_RELATIONS: usize = 16;
/// The widest turn a revolute joint's limits reach, radians either way.
pub const MAX_TURN: f64 = TAU;
/// The farthest a prismatic joint's limits or a distance reach, either way, in frame units.
pub const MAX_TRAVEL: f64 = 1e6;
/// The largest residual of a solved part: frame units and radians.
pub const TOLERANCE: f64 = 1e-9;

/// How two ports may move: what a relation leaves free between them, about and along the base
/// port's z axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Motion {
    /// The ports coincide: nothing moves.
    Fixed,
    /// A joint turning about the z axis by its coordinate (radians).
    Revolute,
    /// A joint sliding along the z axis by its coordinate (frame units).
    Prismatic,
    /// The origins coincide; the part may turn freely about it.
    Coincident,
    /// The z axes are one line; the part may slide along it and turn about it.
    Concentric,
    /// The z axes are parallel; the part may slide anywhere and turn about z.
    Parallel,
    /// The part's port stands at the value along the base's z axis (frame units).
    Distance,
    /// The part's port is turned by the value about the base's z axis (radians).
    Angle,
}

impl Motion {
    /// Every motion, in tag order.
    pub const ALL: [Motion; 8] = [
        Motion::Fixed,
        Motion::Revolute,
        Motion::Prismatic,
        Motion::Coincident,
        Motion::Concentric,
        Motion::Parallel,
        Motion::Distance,
        Motion::Angle,
    ];

    /// How many equations the relation gives.
    pub fn equations(self) -> usize {
        match self {
            Motion::Fixed | Motion::Revolute | Motion::Prismatic => 6,
            Motion::Concentric => 4,
            Motion::Coincident => 3,
            Motion::Parallel => 2,
            Motion::Distance | Motion::Angle => 1,
        }
    }

    /// A joint: one coordinate that may have limits.
    pub fn is_joint(self) -> bool {
        matches!(self, Motion::Revolute | Motion::Prismatic)
    }

    /// The relation takes a value: a joint's coordinate, a distance or an angle.
    pub fn has_value(self) -> bool {
        matches!(
            self,
            Motion::Revolute | Motion::Prismatic | Motion::Distance | Motion::Angle
        )
    }

    /// Its value is an angle (radians), not a length.
    pub fn is_angular(self) -> bool {
        matches!(self, Motion::Revolute | Motion::Angle)
    }

    /// Its name, in lower case.
    pub fn name(self) -> &'static str {
        match self {
            Motion::Fixed => "fixed",
            Motion::Revolute => "revolute",
            Motion::Prismatic => "prismatic",
            Motion::Coincident => "coincident",
            Motion::Concentric => "concentric",
            Motion::Parallel => "parallel",
            Motion::Distance => "distance",
            Motion::Angle => "angle",
        }
    }

    /// The motion it permits, in words.
    pub fn permits(self) -> &'static str {
        match self {
            Motion::Fixed => "no motion",
            Motion::Revolute => "turns about the port's z axis by its coordinate",
            Motion::Prismatic => "slides along the port's z axis by its coordinate",
            Motion::Coincident => "turns freely about the common origin",
            Motion::Concentric => "slides along and turns about the common axis",
            Motion::Parallel => "slides freely and turns about z",
            Motion::Distance => "keeps its port at the distance along z",
            Motion::Angle => "keeps its port turned by the angle about z",
        }
    }
}

/// A joint coordinate's limits, in its unit (radians or frame units), `lower ≤ upper`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub lower: f64,
    pub upper: f64,
}

impl Limits {
    /// Whether `value` lies within them.
    pub fn holds(&self, value: f64) -> bool {
        (self.lower..=self.upper).contains(&value)
    }
}

/// Who writes a joint's coordinate: one writer at a time (one pose owner).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Writer {
    /// A person, through the native controls (or an agent through the same command path).
    Author,
    /// An articulated model's pose solve (inverse kinematics, stage 037).
    Rig,
    /// A running rigid-body simulation (stage 126).
    Dynamics,
}

impl Writer {
    pub fn name(self) -> &'static str {
        match self {
            Writer::Author => "the author",
            Writer::Rig => "the rig's pose solve",
            Writer::Dynamics => "the rigid-body simulation",
        }
    }
}

/// One relation of a part to its frame parent.
#[derive(Clone, Debug, PartialEq)]
pub struct Relation {
    /// Its name, unique among the part's relations.
    pub name: Text,
    /// The part it relates to: the frame parent of the part that holds it.
    pub with: SlotId,
    /// The part's port: a frame in the part.
    pub port: Pose,
    /// The parent's port: a frame in the parent.
    pub base: Pose,
    pub motion: Motion,
    /// A joint's coordinate, a distance or an angle; zero for a motion without a value.
    pub value: f64,
    /// A joint's limits.
    pub limits: Option<Limits>,
    /// Who set the value.
    pub writer: Writer,
}

/// Why relations cannot stand, named for the person who asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Diagnostic {
    /// A relation that cannot apply as written.
    Incompatible {
        part: SlotId,
        relation: Text,
        why: &'static str,
    },
    /// A relation to a part other than the frame parent: it closes the loop `path` (from the
    /// part through the frame tree to the part it names), which is not supported.
    Loop {
        part: SlotId,
        relation: Text,
        path: Vec<SlotId>,
    },
    /// The part's relations are dependent: `set` is the smallest conflicting set (of `of`
    /// relations), repeating `excess` equations.
    OverConstrained {
        part: SlotId,
        set: Vec<Text>,
        of: usize,
        excess: usize,
    },
    /// A joint posed outside its limits.
    Limit {
        part: SlotId,
        relation: Text,
        value: f64,
        limits: Limits,
    },
    /// The solve did not reach its tolerance (an unreachable configuration).
    Unsolved { part: SlotId, residual: f64 },
}

/// The name of the part placed in `slot`: its definition's.
pub fn part_name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map_or_else(|| slot.to_string(), |d| d.name.to_string())
}

/// A joint coordinate as a person reads it: degrees for an angle, else frame units.
pub fn shown(motion: Motion, value: f64) -> String {
    let (number, unit) = if motion.is_angular() {
        (value.to_degrees(), "°")
    } else {
        (value, " m")
    };
    let text = format!("{number:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    format!("{text}{unit}")
}

impl Diagnostic {
    /// The diagnostic in words, parts by name.
    pub fn describe(&self, doc: &Document) -> String {
        match self {
            Diagnostic::Incompatible {
                part,
                relation,
                why,
            } => format!(
                "Incompatible relation: {relation} on {}: {why}.",
                part_name(doc, *part)
            ),
            Diagnostic::Loop {
                part,
                relation,
                path,
            } => {
                let mut names: Vec<String> = path.iter().map(|s| part_name(doc, *s)).collect();
                names.push(part_name(doc, *part));
                format!(
                    "Unsupported loop: {relation} on {} closes {}.",
                    part_name(doc, *part),
                    names.join(" → ")
                )
            }
            Diagnostic::OverConstrained {
                part,
                set,
                of,
                excess,
            } => format!(
                "Over-constrained: {} on {} repeat {excess} equation{}; the smallest conflicting set of its {of} relations.",
                set.join(", "),
                part_name(doc, *part),
                if *excess == 1 { "" } else { "s" },
            ),
            Diagnostic::Limit {
                part,
                relation,
                value,
                limits,
            } => {
                let motion = doc
                    .placements
                    .get(part)
                    .and_then(|p| p.relations.iter().find(|r| &r.name == relation))
                    .map_or(Motion::Prismatic, |r| r.motion);
                format!(
                    "Outside its limits: {relation} on {} takes {} to {}, not {}.",
                    part_name(doc, *part),
                    shown(motion, limits.lower),
                    shown(motion, limits.upper),
                    shown(motion, *value)
                )
            }
            Diagnostic::Unsolved { part, residual } => format!(
                "Unreachable: the relations of {} leave a residual of {residual:.3e}.",
                part_name(doc, *part)
            ),
        }
    }

    /// The static message of the document error this diagnostic refuses an op with.
    fn refusal(&self) -> &'static str {
        match self {
            Diagnostic::Incompatible { why, .. } => *why,
            Diagnostic::Loop { .. } => {
                "a relation names a part other than its frame parent: an unsupported loop"
            }
            Diagnostic::OverConstrained { .. } => "the relations over-constrain the part",
            Diagnostic::Limit { .. } => "a joint's coordinate lies outside its limits",
            Diagnostic::Unsolved { .. } => "the relations cannot be satisfied",
        }
    }
}

/// A rigid frame: a unit rotation and a translation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rigid {
    r: Rotation,
    t: [f64; 3],
}

fn sum(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn conjugate(q: Rotation) -> Rotation {
    [-q[0], -q[1], -q[2], q[3]]
}

fn rigid(p: &Pose) -> Rigid {
    Rigid {
        r: normalized(p.rotation),
        t: p.metres(),
    }
}

fn compose(a: Rigid, b: Rigid) -> Rigid {
    Rigid {
        r: normalized(multiply(a.r, b.r)),
        t: sum(a.t, rotate(a.r, b.t)),
    }
}

fn inverse(a: Rigid) -> Rigid {
    let r = conjugate(a.r);
    let t = rotate(r, a.t);
    Rigid {
        r,
        t: [-t[0], -t[1], -t[2]],
    }
}

fn to_pose(a: Rigid) -> Pose {
    Pose::at(a.t.map(Coordinate::binary)).turned_to(a.r)
}

/// The rotation of turning `|w|` radians about `w`.
fn exp(w: [f64; 3]) -> Rotation {
    let angle = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
    if angle < 1e-12 {
        return normalized([w[0] / 2.0, w[1] / 2.0, w[2] / 2.0, 1.0]);
    }
    let s = (angle / 2.0).sin() / angle;
    [w[0] * s, w[1] * s, w[2] * s, (angle / 2.0).cos()]
}

/// The turn vector of `q`: its axis scaled by its angle (at most π).
fn log(q: Rotation) -> [f64; 3] {
    let q = normalized(q);
    let q = if q[3] < 0.0 { q.map(|v| -v) } else { q };
    let s = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
    if s < 1e-12 {
        return [2.0 * q[0], 2.0 * q[1], 2.0 * q[2]];
    }
    let scale = 2.0 * s.atan2(q[3]) / s;
    [q[0] * scale, q[1] * scale, q[2] * scale]
}

/// The pose of a part held by the joint `relation` alone at `value`, in its parent's frame: the
/// parent's port, the joint's motion along or about its z axis, then back from the part's port
/// (stage 037's forward kinematics). A relation that is not a joint gives its ports alone.
pub fn joint_pose(relation: &Relation, value: f64) -> Pose {
    let motion = match relation.motion {
        Motion::Revolute => Rigid {
            r: exp([0.0, 0.0, value]),
            t: [0.0; 3],
        },
        Motion::Prismatic => Rigid {
            r: NO_ROTATION,
            t: [0.0, 0.0, value],
        },
        _ => Rigid {
            r: NO_ROTATION,
            t: [0.0; 3],
        },
    };
    to_pose(compose(
        compose(rigid(&relation.base), motion),
        inverse(rigid(&relation.port)),
    ))
}

/// The rigid inverse of `pose` (its scale is not inverted: poses here keep scale one).
pub fn inverted(pose: &Pose) -> Pose {
    to_pose(inverse(rigid(pose)))
}

/// `angle` within (−π, π].
fn wrap(angle: f64) -> f64 {
    let a = angle - TAU * (angle / TAU).round();
    if a <= -PI { a + TAU } else { a }
}

/// The equations of `relation` given `t`, the part's port in the frame of the parent's port.
fn equations(relation: &Relation, t: Rigid, out: &mut Vec<f64>) {
    let ex = rotate(t.r, [1.0, 0.0, 0.0]);
    let ez = rotate(t.r, [0.0, 0.0, 1.0]);
    let turn = wrap(ex[1].atan2(ex[0]) - relation.value);
    let p = t.t;
    match relation.motion {
        Motion::Fixed => {
            out.extend(p);
            out.extend(log(t.r));
        }
        Motion::Revolute => out.extend([p[0], p[1], p[2], ez[0], ez[1], turn]),
        Motion::Prismatic => {
            out.extend([p[0], p[1], p[2] - relation.value]);
            out.extend(log(t.r));
        }
        Motion::Coincident => out.extend(p),
        Motion::Concentric => out.extend([p[0], p[1], ez[0], ez[1]]),
        Motion::Parallel => out.extend([ez[0], ez[1]]),
        Motion::Distance => out.push(p[2] - relation.value),
        Motion::Angle => out.push(turn),
    }
}

/// One part's relations as a least-squares problem in six coordinates: a translation in the
/// parent's frame, then a turn vector about the part's origin, both from `start`.
struct Part<'a> {
    start: Rigid,
    relations: &'a [Relation],
    rows: usize,
}

impl<'a> Part<'a> {
    fn new(start: Rigid, relations: &'a [Relation]) -> Part<'a> {
        Part {
            start,
            relations,
            rows: relations.iter().map(|r| r.motion.equations()).sum(),
        }
    }

    fn at(&self, x: &[f64]) -> Rigid {
        let v = |i: usize| x.get(i).copied().unwrap_or(0.0);
        Rigid {
            r: normalized(multiply(exp([v(3), v(4), v(5)]), self.start.r)),
            t: sum(self.start.t, [v(0), v(1), v(2)]),
        }
    }

    /// The rows of each relation.
    fn groups(&self) -> Vec<Range<usize>> {
        let mut at = 0usize;
        self.relations
            .iter()
            .map(|r| {
                let end = at.saturating_add(r.motion.equations());
                let range = at..end;
                at = end;
                range
            })
            .collect()
    }
}

impl Residuals for Part<'_> {
    fn variables(&self) -> usize {
        6
    }

    fn equations(&self) -> usize {
        self.rows
    }

    fn residuals(&self, x: &[f64], out: &mut [f64]) {
        let p = self.at(x);
        let mut all = Vec::with_capacity(self.rows);
        for relation in self.relations {
            let t = compose(
                compose(inverse(rigid(&relation.base)), p),
                rigid(&relation.port),
            );
            equations(relation, t, &mut all);
        }
        for (o, v) in out.iter_mut().zip(all) {
            *o = v;
        }
    }
}

fn unit_pose(p: &Pose) -> bool {
    p.valid() && p.scale == 1.0
}

/// Why `relation` on the part `placement` cannot apply as written, if it cannot; its target is
/// checked apart ([`diagnose`]).
pub fn incompatible(
    doc: &Document,
    placement: &Placement,
    relation: &Relation,
) -> Option<&'static str> {
    if !valid_text(&relation.name) {
        return Some("a relation needs a name of 1 to 128 bytes");
    }
    if !unit_pose(&relation.port) || !unit_pose(&relation.base) {
        return Some("a port is a finite frame with a unit rotation and no scale");
    }
    if !relation.value.is_finite() {
        return Some("its value is not finite");
    }
    if !relation.motion.has_value() && relation.value != 0.0 {
        return Some("a relation of this motion takes no value");
    }
    if !relation.motion.is_angular() && relation.value.abs() > MAX_TRAVEL {
        return Some("its value lies beyond a million frame units");
    }
    if let Some(limits) = relation.limits {
        if !relation.motion.is_joint() {
            return Some("only a revolute or prismatic joint takes limits");
        }
        if !limits.lower.is_finite() || !limits.upper.is_finite() {
            return Some("its limits are not finite");
        }
        if limits.lower > limits.upper {
            return Some("its lower limit is above its upper");
        }
        let reach = if relation.motion.is_angular() {
            MAX_TURN
        } else {
            MAX_TRAVEL
        };
        if limits.lower < -reach || limits.upper > reach {
            return Some("its limits reach beyond the widest supported range");
        }
    }
    if placement.pose.scale != 1.0 {
        return Some("a related part keeps scale one");
    }
    if placement.unit.is_some()
        && placement.unit
            != placement
                .parent
                .and_then(|p| doc.placements.get(&p))
                .and_then(|p| p.unit)
    {
        return Some("a related part's frame takes its parent's unit");
    }
    None
}

/// The frame chain of `slot`: itself, its parent, and so on to a root (bounded).
fn chain(doc: &Document, slot: SlotId) -> Vec<SlotId> {
    let mut out = vec![slot];
    let mut at = doc.placements.get(&slot).and_then(|p| p.parent);
    while let Some(s) = at {
        if out.len() > MAX_DEPTH || out.contains(&s) {
            break;
        }
        out.push(s);
        at = doc.placements.get(&s).and_then(|p| p.parent);
    }
    out
}

/// The path through the frame tree from `from` to `to` (both included), when they share a
/// frame ancestor.
fn path(doc: &Document, from: SlotId, to: SlotId) -> Option<Vec<SlotId>> {
    let up = chain(doc, from);
    let other = chain(doc, to);
    let (i, common) = up.iter().enumerate().find(|(_, s)| other.contains(*s))?;
    let j = other.iter().position(|s| s == common)?;
    let mut out: Vec<SlotId> = up.iter().take(i.saturating_add(1)).copied().collect();
    out.extend(other.iter().take(j).rev().copied());
    Some(out)
}

/// Everything wrong with `relations` held by the part placed in `slot` as `placement`, before
/// any is accepted: incompatible relations, loops, then whether they over-constrain the part
/// (with the smallest conflicting set, preferring one that holds relation `focus`). Empty when
/// they stand.
pub fn diagnose(
    doc: &Document,
    slot: SlotId,
    placement: &Placement,
    relations: &[Relation],
    focus: Option<usize>,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let incompatible_with = |relation: &Relation, why: &'static str| Diagnostic::Incompatible {
        part: slot,
        relation: relation.name.clone(),
        why,
    };
    if relations.len() > MAX_RELATIONS {
        if let Some(first) = relations.first() {
            out.push(incompatible_with(
                first,
                "a part holds at most 16 relations",
            ));
        }
        return out;
    }
    for (i, relation) in relations.iter().enumerate() {
        if relations
            .iter()
            .take(i)
            .any(|other| other.name == relation.name)
        {
            out.push(incompatible_with(
                relation,
                "another relation of the part has its name",
            ));
        } else if let Some(why) = incompatible(doc, placement, relation) {
            out.push(incompatible_with(relation, why));
        } else if relation.with == slot {
            out.push(incompatible_with(
                relation,
                "a part cannot relate to itself",
            ));
        } else if !doc.placements.contains_key(&relation.with) {
            out.push(incompatible_with(
                relation,
                "the part it names is not in the document",
            ));
        } else if Some(relation.with) != placement.parent {
            match path(doc, slot, relation.with) {
                Some(path) => out.push(Diagnostic::Loop {
                    part: slot,
                    relation: relation.name.clone(),
                    path,
                }),
                None => out.push(incompatible_with(
                    relation,
                    "it names a part outside the part's assembly",
                )),
            }
        } else if let Some(limits) = relation.limits
            && !limits.holds(relation.value)
        {
            out.push(Diagnostic::Limit {
                part: slot,
                relation: relation.name.clone(),
                value: relation.value,
                limits,
            });
        }
    }
    if out.is_empty()
        && let Some(over) = over_constrained(slot, placement, relations, focus)
    {
        out.push(over);
    }
    out
}

/// The over-constraint of the part's relations at its current pose, if they over-constrain it:
/// the structurally over-determined equations first, the numeric rank second, then the
/// smallest conflicting set.
fn over_constrained(
    slot: SlotId,
    placement: &Placement,
    relations: &[Relation],
    focus: Option<usize>,
) -> Option<Diagnostic> {
    let part = Part::new(rigid(&placement.pose), relations);
    if part.rows == 0 {
        return None;
    }
    let j = lsq::jacobian(&part, &[0.0; 6], lsq::DIFFERENCE);
    if lsq::rank(&j, lsq::RANK_TOLERANCE) >= part.rows {
        return None;
    }
    let groups = part.groups();
    let all: Vec<usize> = (0..relations.len()).collect();
    let over = lsq::overdetermined(&lsq::pattern(&j, lsq::PATTERN_TOLERANCE), 6);
    let structural: Vec<usize> = groups
        .iter()
        .enumerate()
        .filter(|(_, rows)| (rows.start..rows.end).any(|r| over.get(r).copied().unwrap_or(false)))
        .map(|(i, _)| i)
        .collect();
    let candidates = if lsq::dependent(&j, &groups, &structural, lsq::RANK_TOLERANCE) {
        structural
    } else {
        all
    };
    let set = lsq::smallest_dependent(&j, &groups, &candidates, focus, lsq::RANK_TOLERANCE)?;
    Some(Diagnostic::OverConstrained {
        part: slot,
        excess: lsq::excess(&j, &groups, &set, lsq::RANK_TOLERANCE),
        set: set
            .iter()
            .filter_map(|i| relations.get(*i))
            .map(|r| r.name.clone())
            .collect(),
        of: relations.len(),
    })
}

/// Checks `relations` for the part placed in `slot` as `placement`: what [`DocOp::apply`] and
/// [`Document::validate`] keep.
pub(super) fn check(
    doc: &Document,
    slot: SlotId,
    placement: &Placement,
    relations: &[Relation],
) -> Result<(), DocError> {
    if relations.is_empty() {
        return Ok(());
    }
    match diagnose(doc, slot, placement, relations, None).first() {
        None => Ok(()),
        Some(d) => Err(DocError::Invalid(d.refusal())),
    }
}

/// A part's pose solved from its relations.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    /// Its pose in its parent's frame.
    pub pose: Pose,
    /// The largest residual.
    pub residual: f64,
    /// The motions the relations leave free: six less their rank.
    pub free: usize,
    pub iterations: usize,
}

/// Solves the pose of the part placed in `slot` from `relations`, starting where it stands.
pub fn solve(doc: &Document, slot: SlotId, relations: &[Relation]) -> Result<Solution, Diagnostic> {
    let placement = doc.placements.get(&slot).ok_or(Diagnostic::Unsolved {
        part: slot,
        residual: f64::INFINITY,
    })?;
    let part = Part::new(rigid(&placement.pose), relations);
    let options = Options {
        tolerance: TOLERANCE * 1e-2,
        ..Options::DEFAULT
    };
    let solved = lsq::solve(&part, vec![0.0; 6], &[], &options);
    if solved.residual > TOLERANCE {
        return Err(Diagnostic::Unsolved {
            part: slot,
            residual: solved.residual,
        });
    }
    let j = lsq::jacobian(&part, &solved.x, lsq::DIFFERENCE);
    let rank = if part.rows == 0 {
        0
    } else {
        lsq::rank(&j, lsq::RANK_TOLERANCE)
    };
    Ok(Solution {
        pose: to_pose(part.at(&solved.x)),
        residual: solved.residual,
        free: 6usize.saturating_sub(rank),
        iterations: solved.iterations,
    })
}

/// The ops that give the part placed in `slot` the relations `to` and the pose they solve to:
/// one `Relate`, then a `Move` when the pose changes. Refused, with what is wrong, before any
/// op is made; `focus` is the relation a smallest conflicting set should hold.
pub fn edit(
    doc: &Document,
    slot: SlotId,
    to: Vec<Relation>,
    focus: Option<usize>,
) -> Result<Vec<DocOp>, Diagnostic> {
    let placement = doc.placements.get(&slot).ok_or(Diagnostic::Unsolved {
        part: slot,
        residual: f64::INFINITY,
    })?;
    if let Some(first) = diagnose(doc, slot, placement, &to, focus)
        .into_iter()
        .next()
    {
        return Err(first);
    }
    let solution = solve(doc, slot, &to)?;
    let mut ops = vec![DocOp::Relate {
        slot,
        from: placement.relations.clone(),
        to,
    }];
    if solution.pose != placement.pose {
        ops.push(DocOp::Move {
            slot,
            from: placement.pose,
            to: solution.pose,
        });
    }
    Ok(ops)
}

/// The ops that pose the relation `name` of the part in `slot` to `value`, written by `writer`.
pub fn pose(
    doc: &Document,
    slot: SlotId,
    name: &str,
    value: f64,
    writer: Writer,
) -> Result<Vec<DocOp>, Diagnostic> {
    let placement = doc.placements.get(&slot).ok_or(Diagnostic::Unsolved {
        part: slot,
        residual: f64::INFINITY,
    })?;
    let mut to = placement.relations.clone();
    let at = to.iter().position(|r| &*r.name == name);
    let Some(relation) = at.and_then(|i| to.get_mut(i)) else {
        return Err(Diagnostic::Incompatible {
            part: slot,
            relation: Text::from(name),
            why: "the part holds no relation of this name",
        });
    };
    if !relation.motion.has_value() {
        return Err(Diagnostic::Incompatible {
            part: slot,
            relation: relation.name.clone(),
            why: "a relation of this motion takes no value",
        });
    }
    relation.value = value;
    relation.writer = writer;
    edit(doc, slot, to, at)
}

/// The ops that add `relation` to the part in `slot`.
pub fn add(doc: &Document, slot: SlotId, relation: Relation) -> Result<Vec<DocOp>, Diagnostic> {
    let mut to = doc
        .placements
        .get(&slot)
        .map(|p| p.relations.clone())
        .unwrap_or_default();
    to.push(relation);
    let focus = to.len().checked_sub(1);
    edit(doc, slot, to, focus)
}

/// Every joint of the document: the part holding it and the relation.
pub fn joints(doc: &Document) -> Vec<(SlotId, &Relation)> {
    doc.placements
        .iter()
        .flat_map(|(slot, p)| p.relations.iter().map(move |r| (*slot, r)))
        .filter(|(_, r)| r.motion.is_joint())
        .collect()
}

/// The motions the relations of the part in `slot` leave free at its pose (six without any).
pub fn freedom(doc: &Document, slot: SlotId) -> usize {
    let Some(placement) = doc.placements.get(&slot) else {
        return 0;
    };
    let part = Part::new(rigid(&placement.pose), &placement.relations);
    if part.rows == 0 {
        return 6;
    }
    let j = lsq::jacobian(&part, &[0.0; 6], lsq::DIFFERENCE);
    6usize.saturating_sub(lsq::rank(&j, lsq::RANK_TOLERANCE))
}

/// The largest residual of the relations of the part in `slot` at its pose: zero while they
/// hold.
pub fn residual(doc: &Document, slot: SlotId) -> f64 {
    let Some(placement) = doc.placements.get(&slot) else {
        return 0.0;
    };
    let part = Part::new(rigid(&placement.pose), &placement.relations);
    let mut r = vec![0.0; part.rows];
    part.residuals(&[0.0; 6], &mut r);
    r.iter().map(|v| v.abs()).fold(0.0, f64::max)
}

/// The identities of the arm mechanism (fixture B41's differently structured mechanism, its
/// small nonhuman chain).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmMechanism {
    pub base: SlotId,
    pub arm: SlotId,
    pub carriage: SlotId,
}

/// The shoulder's limits: a quarter turn either way.
pub const SHOULDER_LIMITS: Limits = Limits {
    lower: -PI / 2.0,
    upper: PI / 2.0,
};
/// How far along the arm the carriage stands, metres.
pub const CARRIAGE_STOP: f64 = 0.2;
/// The height of the shoulder above the base's origin, metres.
pub const SHOULDER_HEIGHT: f64 = 0.1;

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: std::collections::BTreeMap::new(),
    }
}

fn metres(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([x, y, z].map(Coordinate::binary))
}

/// A relation of the part to `with`, named `name`, at value zero, written by the author.
pub fn relation(name: &str, with: SlotId, motion: Motion, port: Pose, base: Pose) -> Relation {
    Relation {
        name: Text::from(name),
        with,
        port,
        base,
        motion,
        value: 0.0,
        limits: None,
        writer: Writer::Author,
    }
}

/// The rail's frame on the arm: along the arm's x axis (its z turned onto x).
pub fn rail_frame() -> Pose {
    Pose::IDENTITY.turned_to(from_degrees([0.0, 90.0, 0.0]))
}

/// A base, an arm on a revolute shoulder ("Shoulder", a quarter turn either way) 10 cm above
/// it, and a carriage held on the arm by three mates along the arm's rail: "Rail" (concentric),
/// "Stop" (20 cm along it) and "Key" (no turn about it). Every pose is the one its relations
/// solve to.
pub fn arm_mechanism() -> (Document, ArmMechanism) {
    let ids = ArmMechanism {
        base: SlotId::generate(),
        arm: SlotId::generate(),
        carriage: SlotId::generate(),
    };
    let (base_key, arm_key, carriage_key) = (
        RevisionId::generate(),
        RevisionId::generate(),
        RevisionId::generate(),
    );
    let mut doc = Document::new();
    doc.definitions.insert(base_key, part("Base"));
    doc.definitions.insert(arm_key, part("Arm"));
    doc.definitions.insert(carriage_key, part("Carriage"));
    doc.placements
        .insert(ids.base, Placement::new(base_key, Pose::IDENTITY));
    let shoulder = Relation {
        limits: Some(SHOULDER_LIMITS),
        ..relation(
            "Shoulder",
            ids.base,
            Motion::Revolute,
            Pose::IDENTITY,
            metres(0.0, 0.0, SHOULDER_HEIGHT),
        )
    };
    doc.placements.insert(
        ids.arm,
        Placement {
            parent: Some(ids.base),
            relations: vec![shoulder],
            ..Placement::new(arm_key, metres(0.0, 0.0, SHOULDER_HEIGHT))
        },
    );
    let rail = rail_frame();
    let mates = vec![
        relation("Rail", ids.arm, Motion::Concentric, Pose::IDENTITY, rail),
        Relation {
            value: CARRIAGE_STOP,
            ..relation("Stop", ids.arm, Motion::Distance, Pose::IDENTITY, rail)
        },
        relation("Key", ids.arm, Motion::Angle, Pose::IDENTITY, rail),
    ];
    doc.placements.insert(
        ids.carriage,
        Placement {
            parent: Some(ids.arm),
            relations: mates,
            ..Placement::new(
                carriage_key,
                metres(CARRIAGE_STOP, 0.0, 0.0).turned_to(rail.rotation),
            )
        },
    );
    (doc, ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::apply_all;
    use crate::lsq::Matrix;

    fn rows(matrix: &Matrix) -> Vec<Vec<f64>> {
        (0..matrix.rows())
            .map(|r| (0..matrix.cols()).map(|c| matrix.get(r, c)).collect())
            .collect()
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn the_mechanism_is_valid_and_solved_with_no_free_motion() {
        let (doc, ids) = arm_mechanism();
        assert_eq!(doc.validate(), Ok(()));
        for slot in [ids.arm, ids.carriage] {
            assert!(
                residual(&doc, slot) < TOLERANCE,
                "{}",
                part_name(&doc, slot)
            );
            assert_eq!(freedom(&doc, slot), 0);
            let s = solve(&doc, slot, &doc.placements[&slot].relations).expect("solves");
            assert!(near(s.pose.metres(), doc.placements[&slot].pose.metres()));
        }
        assert_eq!(freedom(&doc, ids.base), 6);
        let joints = joints(&doc);
        assert_eq!(joints.len(), 1);
        assert_eq!(
            joints[0].1.motion.permits(),
            "turns about the port's z axis by its coordinate"
        );
        assert_eq!(joints[0].1.writer, Writer::Author);
    }

    /// Completion check 1, on the document: the shoulder posed to its upper limit turns the arm
    /// a quarter and carries the carriage with it; past the limit it is refused.
    #[test]
    fn a_joint_posed_to_its_limit_moves_its_part_and_past_it_is_refused() {
        let (mut doc, ids) = arm_mechanism();
        let ops = pose(
            &doc,
            ids.arm,
            "Shoulder",
            SHOULDER_LIMITS.upper,
            Writer::Author,
        )
        .expect("at the limit");
        assert!(matches!(ops[0], DocOp::Relate { .. }));
        assert!(matches!(ops[1], DocOp::Move { .. }));
        apply_all(&mut doc, &ops).expect("applies");
        assert_eq!(
            doc.placements[&ids.arm].relations[0].value,
            SHOULDER_LIMITS.upper
        );
        assert!(residual(&doc, ids.arm) < TOLERANCE);
        let carriage = doc.frame(ids.carriage).expect("framed").metres();
        assert!(
            near(carriage, [0.0, CARRIAGE_STOP, SHOULDER_HEIGHT]),
            "{carriage:?}"
        );
        let refused = pose(&doc, ids.arm, "Shoulder", 2.0, Writer::Author);
        assert!(
            matches!(refused, Err(Diagnostic::Limit { .. })),
            "{refused:?}"
        );
        let said = refused.err().map(|d| d.describe(&doc)).unwrap_or_default();
        assert_eq!(
            said,
            "Outside its limits: Shoulder on Arm takes -90° to 90°, not 114.592°."
        );
    }

    /// Completion check 1: a relation to a part that is not the frame parent closes a loop; a
    /// joint whose limits do not hold together is incompatible; neither is accepted.
    #[test]
    fn a_loop_and_an_incompatible_relation_are_named_before_acceptance() {
        let (mut doc, ids) = arm_mechanism();
        let tie = relation(
            "Tie",
            ids.base,
            Motion::Coincident,
            Pose::IDENTITY,
            Pose::IDENTITY,
        );
        let refused = add(&doc, ids.carriage, tie.clone()).expect_err("a loop");
        assert_eq!(
            refused,
            Diagnostic::Loop {
                part: ids.carriage,
                relation: Text::from("Tie"),
                path: vec![ids.carriage, ids.arm, ids.base],
            }
        );
        assert_eq!(
            refused.describe(&doc),
            "Unsupported loop: Tie on Carriage closes Carriage → Arm → Base → Carriage."
        );
        let backwards = Relation {
            limits: Some(Limits {
                lower: 0.5,
                upper: -0.5,
            }),
            ..relation(
                "Hinge 2",
                ids.base,
                Motion::Revolute,
                Pose::IDENTITY,
                Pose::IDENTITY,
            )
        };
        let refused = add(&doc, ids.arm, backwards).expect_err("incompatible");
        assert_eq!(
            refused.describe(&doc),
            "Incompatible relation: Hinge 2 on Arm: its lower limit is above its upper."
        );
        // The store's own check refuses the same edits made by hand.
        let mut held = doc.placements[&ids.carriage].relations.clone();
        held.push(tie);
        let by_hand = DocOp::Relate {
            slot: ids.carriage,
            from: doc.placements[&ids.carriage].relations.clone(),
            to: held,
        };
        let before = doc.clone();
        assert!(matches!(by_hand.apply(&mut doc), Err(DocError::Invalid(_))));
        assert_eq!(doc, before);
    }

    /// Completion check 2: one relation too many on the carriage; the diagnostic names the
    /// smallest conflicting set (the rail and the pin repeat the axis), not the stop or the key.
    #[test]
    fn one_relation_too_many_names_the_smallest_conflicting_set() {
        let (doc, ids) = arm_mechanism();
        let pin = relation(
            "Pin",
            ids.arm,
            Motion::Coincident,
            Pose::IDENTITY,
            rail_frame(),
        );
        let refused = add(&doc, ids.carriage, pin).expect_err("over-constrained");
        assert_eq!(
            refused,
            Diagnostic::OverConstrained {
                part: ids.carriage,
                set: vec![Text::from("Rail"), Text::from("Pin")],
                of: 4,
                excess: 2,
            }
        );
        assert_eq!(
            refused.describe(&doc),
            "Over-constrained: Rail, Pin on Carriage repeat 2 equations; the smallest conflicting set of its 4 relations."
        );
        // A weld on the arm beside its shoulder: the two of them.
        let weld = relation(
            "Weld",
            ids.base,
            Motion::Fixed,
            Pose::IDENTITY,
            metres(0.0, 0.0, SHOULDER_HEIGHT),
        );
        let refused = add(&doc, ids.arm, weld).expect_err("over-constrained");
        assert!(
            matches!(&refused, Diagnostic::OverConstrained { set, .. } if set.len() == 2),
            "{refused:?}"
        );
    }

    #[test]
    fn mates_leave_their_free_motions_and_solve_from_afar() {
        let (mut doc, ids) = arm_mechanism();
        // Only the rail: the carriage may slide along it and turn about it.
        let rail = doc.placements[&ids.carriage].relations[0].clone();
        let ops = edit(&doc, ids.carriage, vec![rail.clone()], None).expect("relates");
        apply_all(&mut doc, &ops).expect("applies");
        assert_eq!(freedom(&doc, ids.carriage), 2);
        // Moved off the rail by hand, the stop and key solve it back.
        let off = DocOp::Move {
            slot: ids.carriage,
            from: doc.placements[&ids.carriage].pose,
            to: metres(0.05, 0.03, -0.02).turned_to(multiply(
                from_degrees([0.0, 0.0, 10.0]),
                rail_frame().rotation,
            )),
        };
        off.apply(&mut doc).expect("moved");
        let stop = Relation {
            value: 0.1,
            ..relation(
                "Stop",
                ids.arm,
                Motion::Distance,
                Pose::IDENTITY,
                rail_frame(),
            )
        };
        let key = relation("Key", ids.arm, Motion::Angle, Pose::IDENTITY, rail_frame());
        let ops = edit(&doc, ids.carriage, vec![rail, stop, key], None).expect("solves");
        apply_all(&mut doc, &ops).expect("applies");
        assert!(residual(&doc, ids.carriage) < TOLERANCE);
        assert_eq!(freedom(&doc, ids.carriage), 0);
        assert!(near(
            doc.placements[&ids.carriage].pose.metres(),
            [0.1, 0.0, 0.0]
        ));
    }

    #[test]
    fn the_core_sees_a_joint_as_six_independent_equations() {
        let (doc, ids) = arm_mechanism();
        let placement = &doc.placements[&ids.arm];
        let part = Part::new(rigid(&placement.pose), &placement.relations);
        let j = lsq::jacobian(&part, &[0.0; 6], lsq::DIFFERENCE);
        assert_eq!(rows(&j).len(), 6);
        assert_eq!(lsq::rank(&j, lsq::RANK_TOLERANCE), 6);
        assert!(
            log(exp([0.1, -0.2, 0.3]))
                .iter()
                .zip([0.1, -0.2, 0.3])
                .all(|(a, b)| (a - b).abs() < 1e-12)
        );
        assert!((wrap(3.0 * PI) - PI).abs() < 1e-12);
    }
}
