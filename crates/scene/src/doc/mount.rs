//! Mounts (stage 022, D04.4, R0149): a placement held against a face of another, by the face's
//! plane chart.
//!
//! A [`Mount`] records the supporting placement, the face group (its named selection), the
//! face's plane chart as resolved from the support's surface, two coordinates on that plane, an
//! offset along the normal, a side, a turn about the normal, the surface revision the chart came
//! from, and the last pose it resolved to. While attached, the mounted placement's frame is the
//! support's frame composed with the chart and the local offset ([`Mount::local`]), so turning or
//! moving the support carries it. Unattached, it stands at its last pose in the root frame and
//! waits for repair: the support was removed, or a remesh left its face no verified successor.
//!
//! A remesh is followed through face correspondence ([`remap`]), never through triangle indices:
//! the mount's point is looked for on the successor faces, and only a unique face that holds it,
//! with the same plane, takes it. A repair ([`mount_at`]) places the mount on a chosen face from
//! the retained pose; [`nearest_face`] only suggests the face (R0147).
//!
//! **Mates** (05.T02, stage 05): a placement also holds the mates between the occurrences below
//! it ([`Mate`], [`super::DocOp::Mate`]): two paired local frames ([`Attachment`], one occurrence
//! and a named [`Frame`] in it), the kind of connection ([`MateKind`]), the tolerances the fit
//! admits ([`Tolerance`]) and the travel it permits ([`Limits`]), with the loads it is rated for
//! ([`Bounded`]: a value with its unit, the source that states it and that source's revision).
//! A mate is named in its placement by the two occurrences it pairs ([`Mate::key`]), so the
//! placement keeps them in that order and holds at most [`MAX_MATES`].
//!
//! **A purchased module** may expose a measured envelope while its interior stays unknown
//! ([`Envelope::Measured`]: a box and the source that measured it). A mate against one is
//! allowed, and the fit claim stays open ([`Mate::fit_open`]): the interval of a measured box
//! cannot establish clearance or interference by itself.
//!
//! **Harnesses** ([`Harness`], [`super::DocOp::Harness`]): the conductors of a cable, each from
//! one contact to another ([`HarnessEnd`]: an occurrence, its port and the cavity of the
//! connector), with the cable's length and whether it is shielded, at most
//! [`MAX_HARNESS_ENDS`] conductors.
//!
//! **Installations** ([`Installation`], [`super::DocOp::Install`]): which serialized physical
//! unit is fitted at a placement, from when until when, and the pose calibration that belongs to
//! that interval. Three things stay apart: a **design revision** (a [`Definition`], shared by
//! every copy), a **placement** of it in this configuration (a slot of the document) and a
//! **serialized physical unit** (an [`Installation`]'s serial). Two identical pods share a design
//! and keep separate histories.
//!
//! **A unit's history is kept in the document** ([`Service`], [`super::DocOp::Service`]): the
//! intervals that ended at a placement before its current one, and the wear readings taken there
//! ([`Wear`]), each inside an interval of its unit at that placement. Moving a unit ends its
//! previous interval and begins another; fitting another unit where one stood moves the ended
//! interval into the placement's earlier ones, so nothing a unit lived through is overwritten
//! ([`Document::history_of`], [`Document::wear_of`]). **A unit is installed in one place at a
//! time**: no two of its intervals overlap anywhere in the document, checked when an op applies
//! and over the whole document. Cloning a design creates no physical stock: a new placement
//! carries no installation and no history.
//!
//! **Inert.** Nothing here solves a placement, meshes a part or measures a gap: a mate is the
//! description a solver and the interference checker read.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use super::behavior::compare;
use super::pose::{Rotation, from_degrees, multiply, normalized, rotate};
use super::surface::{
    Chart, Correspondence, FaceId, Surface, Unresolved, cross, dot, successors, wall,
};
use super::{
    Coordinate, Decimal, Definition, DefinitionKind, DocError, Document, MAX_SCALE, Placement,
    Pose, SlotPath, slot_at, valid_text,
};
use crate::ids::{ObjectId, PortId, RecordId, RevisionId, SlotId};
use crate::model::Text;

/// The farthest a mount's coordinates and offset reach, in metres.
pub const MAX_REACH: f64 = 1_000_000.0;
/// The most mates one placement holds: as many as it holds overrides, one per pair of its
/// occurrences.
pub const MAX_MATES: usize = 64;
/// The most conductors one harness carries: a 256-way connector set is the largest a person
/// edits by hand here.
pub const MAX_HARNESS_ENDS: usize = 256;
/// The most ratings one mate or harness carries, as a model takes parameters.
pub const MAX_RATINGS: usize = 8;
/// The most ended intervals one placement keeps: a unit swapped every week for five years.
pub const MAX_EARLIER: usize = 256;
/// The most wear readings one placement keeps: a reading every day for nearly three years.
pub const MAX_WEAR: usize = 1024;
/// The most measured ratings one placement keeps, as many as its wear readings.
pub const MAX_RATING_READINGS: usize = 1024;

/// Which side of its face a mounted item stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Along the face's outward normal, facing out.
    Front,
    /// Against the normal, facing in.
    Back,
}

impl Side {
    /// "front" or "back".
    pub fn word(self) -> &'static str {
        match self {
            Side::Front => "front",
            Side::Back => "back",
        }
    }
}

/// A placement's attachment to a face of another placement (R0149).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mount {
    /// The supporting placement.
    pub support: SlotId,
    /// The face group of the support's surface: the named selection the mount anchors to.
    pub face: FaceId,
    /// The face's plane chart in the support's frame, as resolved at `revision`.
    pub chart: Chart,
    /// Metres along the chart's `u` and `v`.
    pub at: [f64; 2],
    /// Metres from the face along its normal, on `side`.
    pub offset: f64,
    pub side: Side,
    /// Degrees about the normal.
    pub turn: f64,
    /// The support surface's revision the chart was resolved from.
    pub revision: u64,
    /// The last pose it resolved to, in the document's root frame.
    pub last: Pose,
    /// It follows its support; `false`: it stands at `last` and waits for repair.
    pub attached: bool,
}

/// The rotation of half a turn about Y: what puts an item on the back of its face.
const HALF_TURN_Y: Rotation = [0.0, 1.0, 0.0, 0.0];

/// The rotation of the chart's frame for an item on `side`.
fn side_rotation(chart: &Chart, side: Side) -> Rotation {
    match side {
        Side::Front => chart.rotation(),
        Side::Back => normalized(multiply(chart.rotation(), HALF_TURN_Y)),
    }
}

fn conjugate(q: Rotation) -> Rotation {
    [-q[0], -q[1], -q[2], q[3]]
}

/// Degrees within (−180, 180].
fn wrap(degrees: f64) -> f64 {
    let d = degrees % 360.0;
    if d > 180.0 {
        d - 360.0
    } else if d <= -180.0 {
        d + 360.0
    } else {
        d
    }
}

/// `point` (metres in `pose`'s parent frame) in the frame `pose` places.
pub fn unapply(pose: &Pose, point: [f64; 3]) -> [f64; 3] {
    let at = pose.metres();
    let d = [point[0] - at[0], point[1] - at[1], point[2] - at[2]];
    rotate(conjugate(pose.rotation), d).map(|v| v / pose.scale)
}

impl Mount {
    /// Finite, a valid chart and last pose, coordinates and offset within [`MAX_REACH`], an offset
    /// that is not negative and a turn within a full turn.
    pub fn valid(&self) -> bool {
        self.chart.valid()
            && self
                .at
                .iter()
                .all(|v| v.is_finite() && v.abs() <= MAX_REACH)
            && self.offset.is_finite()
            && (0.0..=MAX_REACH).contains(&self.offset)
            && self.turn.is_finite()
            && self.turn.abs() <= 360.0
            && self.last.valid()
    }

    /// The mounted item's pose in its support's frame: on the chart at `at`, `offset` along the
    /// normal on its side, turned `turn` degrees about the normal.
    pub fn local(&self) -> Pose {
        let sign = match self.side {
            Side::Front => 1.0,
            Side::Back => -1.0,
        };
        let point = self.chart.point(self.at, sign * self.offset);
        let rotation = multiply(
            side_rotation(&self.chart, self.side),
            from_degrees([0.0, 0.0, self.turn]),
        );
        Pose::IDENTITY
            .moved_to(point.map(Coordinate::binary))
            .turned_to(rotation)
    }

    /// Where its support stood when it last resolved (root frame): its last pose without the
    /// local attachment. A support put back there takes the mount at the same place on the face.
    pub fn support_pose(&self) -> Pose {
        let local = self.local();
        let back = conjugate(local.rotation);
        let undo = rotate(back, local.metres()).map(|v| -v);
        let inverse = Pose::IDENTITY
            .moved_to(undo.map(Coordinate::binary))
            .turned_to(back);
        self.last.compose(&inverse)
    }

    /// The same mount, no longer attached, standing at `last`.
    pub fn detached(self, last: Pose) -> Mount {
        Mount {
            attached: false,
            last,
            ..self
        }
    }
}

impl Document {
    /// The pose `mount` gives its item in the root frame: through its support while attached,
    /// else its last pose.
    pub fn mounted_pose(&self, mount: &Mount) -> Result<Pose, DocError> {
        if mount.attached {
            Ok(self.frame(mount.support)?.compose(&mount.local()))
        } else {
            Ok(mount.last)
        }
    }

    /// The placements attached to `support`.
    pub fn mounted_on(&self, support: SlotId) -> Vec<SlotId> {
        self.placements
            .iter()
            .filter(|(_, p)| p.mount.is_some_and(|m| m.attached && m.support == support))
            .map(|(slot, _)| *slot)
            .collect()
    }
}

/// `mount` after its support's surface was remeshed into `new`: its point is looked for on the
/// faces `correspondence` gives as successors of its face; the one face that holds it, with the
/// same plane normal, takes it, with coordinates and turn in that face's chart. The point stays
/// where it was on the support; `last` is the caller's to refresh.
pub fn remap(
    mount: &Mount,
    new: &Surface,
    correspondence: &Correspondence,
) -> Result<Mount, Unresolved> {
    let point = mount.chart.point(mount.at, 0.0);
    let held: Vec<FaceId> = successors(mount.face, new, correspondence)?
        .into_iter()
        .filter(|f| new.contains(*f, point))
        .collect();
    let face = match held.as_slice() {
        [one] => *one,
        [] => return Err(Unresolved::NotOnFace),
        _ => return Err(Unresolved::Ambiguous),
    };
    let chart = new.chart(face)?;
    let (old_n, new_n) = (mount.chart.normal(), chart.normal());
    if 1.0 - dot(old_n, new_n) > 1e-9 {
        return Err(Unresolved::NotOnFace);
    }
    let (at, _) = chart.coordinates(point);
    // The new chart's `u` is the old one's turned by `delta` about the normal.
    let delta = dot(cross(mount.chart.u, chart.u), new_n)
        .atan2(dot(mount.chart.u, chart.u))
        .to_degrees();
    let turn = match mount.side {
        Side::Front => mount.turn - delta,
        Side::Back => mount.turn + delta,
    };
    Ok(Mount {
        face,
        chart,
        at,
        turn: wrap(turn),
        revision: new.revision,
        ..*mount
    })
}

/// A mount on face `face` of placement `support` (whose surface is `surface`) that puts its
/// item where `pose` stands (root frame): the point projected onto the face's chart, its side
/// and offset from its height above the face, its turn from `pose`'s rotation about the normal
/// (none when `pose` is tilted off the face). The point's foot must be on the face.
pub fn mount_at(
    doc: &Document,
    pose: &Pose,
    support: SlotId,
    surface: &Surface,
    face: FaceId,
) -> Result<Mount, MountError> {
    let chart = surface.chart(face).map_err(MountError::Unresolved)?;
    let frame = doc.frame(support).map_err(MountError::Doc)?;
    let local = unapply(&frame, pose.metres());
    let (at, height) = chart.coordinates(local);
    if !surface.contains(face, chart.point(at, 0.0)) {
        return Err(MountError::Unresolved(Unresolved::NotOnFace));
    }
    let side = if height >= 0.0 {
        Side::Front
    } else {
        Side::Back
    };
    let base = multiply(frame.rotation, side_rotation(&chart, side));
    let [x, y, z, w] = normalized(multiply(conjugate(base), pose.rotation));
    let turn = if x.abs() + y.abs() < 1e-6 {
        wrap((2.0 * z.atan2(w)).to_degrees())
    } else {
        0.0
    };
    let mount = Mount {
        support,
        face,
        chart,
        at,
        offset: height.abs(),
        side,
        turn,
        revision: surface.revision,
        last: *pose,
        attached: true,
    };
    if !mount.valid() {
        return Err(MountError::Doc(DocError::Invalid(
            "a mount needs finite coordinates within reach",
        )));
    }
    Ok(mount)
}

/// The face of one of `supports` (each a placement and its surface) whose plane is nearest the
/// point of `pose` and whose extent holds that point's foot: a suggested repair, never applied
/// by itself (R0147).
pub fn nearest_face(
    doc: &Document,
    pose: &Pose,
    supports: &[(SlotId, &Surface)],
) -> Option<(SlotId, FaceId)> {
    let mut best: Option<(f64, SlotId, FaceId)> = None;
    for (support, surface) in supports {
        let Ok(frame) = doc.frame(*support) else {
            continue;
        };
        let local = unapply(&frame, pose.metres());
        for face in surface.faces() {
            let Ok(chart) = surface.chart(face) else {
                continue;
            };
            let (at, height) = chart.coordinates(local);
            if !surface.contains(face, chart.point(at, 0.0)) {
                continue;
            }
            if best.is_none_or(|(d, _, _)| height.abs() < d) {
                best = Some((height.abs(), *support, face));
            }
        }
    }
    best.map(|(_, support, face)| (support, face))
}

/// Why a mount could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MountError {
    Doc(DocError),
    Unresolved(Unresolved),
}

impl std::fmt::Display for MountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MountError::Doc(e) => std::fmt::Display::fmt(e, f),
            MountError::Unresolved(e) => std::fmt::Display::fmt(e, f),
        }
    }
}

impl std::error::Error for MountError {}

/// A frame local to an occurrence: the feature it stands on, by the name the part gives it, and
/// its pose in the occurrence's own frame. "board-top" on the head's board.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// What the part calls it: "board-top", "shaft", "contact 1".
    pub name: Text,
    /// Its pose in the occurrence's own frame.
    pub pose: Pose,
}

/// What is known of a module's outside. A purchased module may expose a measured envelope while
/// its interior stays unknown.
#[derive(Clone, Debug, PartialEq)]
pub enum Envelope {
    /// A box measured on a real unit, in the occurrence's own frame and metres, with the source
    /// that measured it. A fit against it is an interval, never an exact claim.
    Measured {
        min: [Decimal; 3],
        max: [Decimal; 3],
        /// Who measured it: "supplier drawing 4b", "calliper, bench 2".
        source: Text,
    },
    /// A modelled solid: the revision of the definition that holds its geometry.
    Modelled(RevisionId),
}

impl Envelope {
    /// A measured box leaves a fit claim open: its interval may span zero.
    pub fn measured(&self) -> bool {
        matches!(self, Envelope::Measured { .. })
    }

    /// Who measured it, when it was measured.
    pub fn source(&self) -> Option<&Text> {
        match self {
            Envelope::Measured { source, .. } => Some(source),
            Envelope::Modelled(_) => None,
        }
    }
}

/// One side of a mate: an occurrence below the placement that holds the mate (the empty path:
/// the placement itself), a frame local to it, and what is known of its outside.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub path: SlotPath,
    pub frame: Frame,
    /// What is known of the part's outside there; `None`: nothing is claimed.
    pub envelope: Option<Envelope>,
}

/// What a mate joins, and what it leaves free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MateKind {
    /// The frames coincide: nothing moves.
    Fixed,
    /// Turns about the frames' z axis.
    Revolute,
    /// Slides along the frames' z axis.
    Prismatic,
    /// Slides along and turns about the frames' z axis.
    Cylindrical,
    /// Stays on the frames' common plane.
    Planar,
    /// Turns freely about the common origin.
    Spherical,
    /// Fixed, and one way round only: a key admits one orientation.
    Keyed,
}

impl MateKind {
    /// Every kind, in tag order.
    pub const ALL: [MateKind; 7] = [
        MateKind::Fixed,
        MateKind::Revolute,
        MateKind::Prismatic,
        MateKind::Cylindrical,
        MateKind::Planar,
        MateKind::Spherical,
        MateKind::Keyed,
    ];

    /// Its name, in lower case.
    pub fn word(self) -> &'static str {
        match self {
            MateKind::Fixed => "fixed",
            MateKind::Revolute => "revolute",
            MateKind::Prismatic => "prismatic",
            MateKind::Cylindrical => "cylindrical",
            MateKind::Planar => "planar",
            MateKind::Spherical => "spherical",
            MateKind::Keyed => "keyed",
        }
    }

    /// A joint: it travels along one coordinate, which its limits bound.
    pub fn travels(self) -> bool {
        matches!(
            self,
            MateKind::Revolute | MateKind::Prismatic | MateKind::Cylindrical
        )
    }

    /// The unit its travel is in; `None`: it travels along no coordinate of its own.
    pub fn travel_unit(self) -> Option<&'static str> {
        match self {
            MateKind::Revolute => Some("degrees"),
            MateKind::Prismatic | MateKind::Cylindrical => Some("metres"),
            _ => None,
        }
    }

    /// The motion it permits, in words.
    pub fn permits(self) -> &'static str {
        match self {
            MateKind::Fixed => "no motion",
            MateKind::Revolute => "turns about the frames' z axis",
            MateKind::Prismatic => "slides along the frames' z axis",
            MateKind::Cylindrical => "slides along and turns about the frames' z axis",
            MateKind::Planar => "stays on the frames' common plane",
            MateKind::Spherical => "turns freely about the common origin",
            MateKind::Keyed => "no motion, one way round",
        }
    }
}

/// What the fit admits, each in its own unit: metres across the joint, degrees about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tolerance {
    /// Metres of play across the frames.
    pub linear: Decimal,
    /// Degrees of play about them.
    pub angular: Decimal,
}

impl Tolerance {
    /// No play admitted: a nominal fit.
    pub const EXACT: Tolerance = Tolerance {
        linear: ZERO,
        angular: ZERO,
    };
}

/// The travel a joint permits, in its own quantity ([`MateKind::travel_unit`]), from `lower` to
/// `upper`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub lower: Decimal,
    pub upper: Decimal,
}

impl Limits {
    /// No travel: what every mate that is no joint carries.
    pub const NONE: Limits = Limits {
        lower: ZERO,
        upper: ZERO,
    };

    /// Whether `value` lies within them, by exact decimal comparison.
    pub fn holds(&self, value: Decimal) -> bool {
        compare(self.lower, value) != Ordering::Greater
            && compare(value, self.upper) != Ordering::Greater
    }

    /// They permit no travel at all.
    pub fn empty(&self) -> bool {
        compare(self.lower, self.upper) == Ordering::Equal
    }
}

/// A limit with its unit, the source that states it and that source's revision: what 02 requires
/// of every rating, so a number is never read without knowing what states it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bounded {
    pub value: Decimal,
    /// Its unit: "A", "N·m", "°C".
    pub unit: Text,
    /// Who states it: "supplier datasheet 7a", "bench measurement 2026-11-04".
    pub source: Text,
    /// The revision of that source, from 1.
    pub revision: u32,
}

/// A mate: the two local frames it pairs, its type, the tolerances it admits, the motion it
/// permits and the loads it is rated for.
#[derive(Clone, Debug, PartialEq)]
pub struct Mate {
    pub a: Attachment,
    pub b: Attachment,
    pub kind: MateKind,
    pub tolerance: Tolerance,
    /// The travel the joint permits; [`Limits::NONE`] for a kind that travels along no
    /// coordinate.
    pub limits: Limits,
    /// What the fit is rated for, by unit: a load, a torque, a temperature.
    pub ratings: Vec<Bounded>,
}

impl Mate {
    /// What names a mate in its placement: the two occurrences it pairs, in that order.
    pub fn key(&self) -> (&[SlotId], &[SlotId]) {
        (&self.a.path, &self.b.path)
    }

    /// The fit claim stays open: a side mates against a measured envelope, whose interval can
    /// establish neither clearance nor interference by itself.
    pub fn fit_open(&self) -> bool {
        [&self.a, &self.b]
            .into_iter()
            .any(|side| side.envelope.as_ref().is_some_and(Envelope::measured))
    }
}

/// A conductor of a harness, from one contact to another: the occurrence, the port on it and the
/// cavity of the connector the contact sits in.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessEnd {
    pub path: SlotPath,
    pub port: PortId,
    /// The cavity the contact sits in: "A3", "12".
    pub cavity: Text,
}

/// A harness: its conductors, each from one contact to another, its length and whether it is
/// shielded.
#[derive(Clone, Debug, PartialEq)]
pub struct Harness {
    pub ends: Vec<[HarnessEnd; 2]>,
    /// Metres of cable.
    pub length: Decimal,
    pub shield: bool,
    /// What the conductors are rated for: a current, a voltage.
    pub rating: Option<Bounded>,
}

/// The serialized physical unit fitted at a placement, over one interval: a design revision and a
/// placement say what should be there; this says what is.
#[derive(Clone, Debug, PartialEq)]
pub struct Installation {
    /// The unit's serial: what tells two identical pods apart.
    pub unit: Text,
    /// The instant it was fitted, from 1.
    pub from: u64,
    /// The instant it was taken out; `None`: it is fitted now.
    pub to: Option<u64>,
    /// The pose calibration of this installation: the measured pose of the fitted unit in the
    /// placement's frame, where the design pose says it should stand. It belongs to the
    /// interval, not to the design and not to the unit, so a unit moved elsewhere is calibrated
    /// again there and this one stays in its history.
    pub calibration: Option<Pose>,
}

impl Installation {
    /// The unit is fitted now: the interval has no end.
    pub fn active(&self) -> bool {
        self.to.is_none()
    }

    /// The same installation ended at `at`: what moving the unit writes where it was, so its
    /// history is kept and the interval closes.
    pub fn ended(&self, at: u64) -> Installation {
        Installation {
            to: Some(at),
            ..self.clone()
        }
    }

    /// Whether the instant `at` falls inside this interval, its ends included.
    pub fn holds(&self, at: u64) -> bool {
        self.from <= at && self.to.is_none_or(|to| at <= to)
    }

    /// Whether this interval and `other` share an instant: `[from, to)`, an open end reaching
    /// forever.
    pub fn overlaps(&self, other: &Installation) -> bool {
        self.from < other.to.unwrap_or(u64::MAX) && other.from < self.to.unwrap_or(u64::MAX)
    }
}

/// One wear reading of a serialized unit, taken while it was installed at a placement: a
/// quantity (running hours, load cycles, travel), its value and the symbol of its unit, at an
/// instant inside one of that unit's intervals there. It belongs to the unit: two identical pods
/// keep separate readings because each names its own serial.
#[derive(Clone, Debug, PartialEq)]
pub struct Wear {
    /// The serial of the unit that wore.
    pub unit: Text,
    /// The instant the reading was taken, in the same count as an installation's.
    pub at: u64,
    /// What was read: `running hours`, `load cycles`.
    pub quantity: Text,
    /// The reading, exact as typed.
    pub value: Decimal,
    /// The unit symbol of the reading: `h`, `cycles`.
    pub symbol: Text,
}

/// One measured rating of a serialized unit, taken while it was installed at a placement: what
/// the unit itself measures (a resistance, a forward voltage, a torque constant), the exact value,
/// the symbol of its unit and the source it was read with (an instrument, a fixture, a test
/// report). It belongs to the unit, as its wear does; unlike wear, a rating may be negative.
#[derive(Clone, Debug, PartialEq)]
pub struct RatingReading {
    /// The serial of the unit measured.
    pub unit: Text,
    /// The instant it was measured, in the same count as an installation's.
    pub at: u64,
    /// What was measured: `resistance`, `forward voltage`.
    pub quantity: Text,
    /// The measured value, exact as typed.
    pub value: Decimal,
    /// The unit symbol of the value: `Ω`, `V`.
    pub symbol: Text,
    /// What it was measured with or read from.
    pub source: Text,
}

/// What a placement keeps of the physical units that stood there: the intervals that ended
/// before its current installation, by when they began, and the wear readings and measured
/// ratings taken there, each by instant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Service {
    /// Ended intervals, ascending and not overlapping, all before the current one.
    pub earlier: Vec<Installation>,
    /// Wear readings, ascending by instant.
    pub wear: Vec<Wear>,
    /// Measured ratings, ascending by instant.
    pub ratings: Vec<RatingReading>,
}

impl Service {
    /// Nothing kept: what a new placement, and a copy of a design, starts with.
    pub fn is_empty(&self) -> bool {
        self.earlier.is_empty() && self.wear.is_empty() && self.ratings.is_empty()
    }
}

/// The decimal zero, which a tolerance and a travel are compared against.
const ZERO: Decimal = Decimal {
    mantissa: 0,
    scale: 0,
};

/// An exact decimal the store keeps: no more digits than [`MAX_SCALE`].
fn exact(d: Decimal) -> bool {
    d.scale <= MAX_SCALE
}

/// An exact decimal that is not negative.
fn not_negative(d: Decimal) -> bool {
    exact(d) && compare(d, ZERO) != Ordering::Less
}

/// Whether `path` names an occurrence below `placement` (the empty path: the placement itself).
fn below(doc: &Document, placement: &Placement, path: &[SlotId]) -> bool {
    path.is_empty() || slot_at(doc, placement.definition, path).is_some()
}

fn check_frame(frame: &Frame) -> Result<(), DocError> {
    if valid_text(&frame.name) && frame.pose.valid() {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "a local frame needs a name of 1 to 128 bytes and a finite pose",
        ))
    }
}

fn check_envelope(envelope: &Envelope) -> Result<(), DocError> {
    match envelope {
        Envelope::Modelled(revision) if revision.is_nil() => Err(DocError::Invalid(
            "a modelled envelope names the revision that holds its geometry",
        )),
        Envelope::Modelled(_) => Ok(()),
        Envelope::Measured { min, max, source } => {
            let box_ok = min
                .iter()
                .zip(max)
                .all(|(a, b)| exact(*a) && exact(*b) && compare(*a, *b) != Ordering::Greater);
            if box_ok && valid_text(source) {
                Ok(())
            } else {
                Err(DocError::Invalid(
                    "a measured envelope names its source and a box its minimum does not exceed",
                ))
            }
        }
    }
}

fn check_rating(rating: &Bounded) -> Result<(), DocError> {
    if exact(rating.value)
        && valid_text(&rating.unit)
        && valid_text(&rating.source)
        && rating.revision >= 1
    {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "a rating names its value, unit, source and the revision that states it",
        ))
    }
}

fn check_attachment(
    doc: &Document,
    placement: &Placement,
    attachment: &Attachment,
) -> Result<(), DocError> {
    if !below(doc, placement, &attachment.path) {
        return Err(DocError::Invalid(
            "a mate names two occurrences below its placement",
        ));
    }
    check_frame(&attachment.frame)?;
    match &attachment.envelope {
        Some(envelope) => check_envelope(envelope),
        None => Ok(()),
    }
}

/// Checks one mate of `placement` (see the module's notes), always, so an inverse can never be
/// refused. A mate against a measured envelope is admitted: the fit claim stays open
/// ([`Mate::fit_open`]), it is not refused.
pub(super) fn check_mate(
    doc: &Document,
    placement: &Placement,
    mate: &Mate,
) -> Result<(), DocError> {
    check_attachment(doc, placement, &mate.a)?;
    check_attachment(doc, placement, &mate.b)?;
    if mate.a.path == mate.b.path {
        return Err(DocError::Invalid("a mate pairs two different occurrences"));
    }
    if !not_negative(mate.tolerance.linear) || !not_negative(mate.tolerance.angular) {
        return Err(DocError::Invalid(
            "a fit tolerance is an exact decimal that is not negative",
        ));
    }
    if !exact(mate.limits.lower)
        || !exact(mate.limits.upper)
        || compare(mate.limits.lower, mate.limits.upper) == Ordering::Greater
    {
        return Err(DocError::Invalid(
            "a mate's travel runs from its lower bound to its upper",
        ));
    }
    if !mate.kind.travels() && !mate.limits.empty() {
        return Err(DocError::Invalid(
            "only a joint mate names the travel it permits",
        ));
    }
    if mate.ratings.len() > MAX_RATINGS {
        return Err(DocError::Invalid("a mate carries at most eight ratings"));
    }
    for rating in &mate.ratings {
        check_rating(rating)?;
    }
    Ok(())
}

/// Checks a placement's mates: at most [`MAX_MATES`], in the order of the occurrences they pair,
/// each pair once, each valid.
pub(super) fn check_mates(doc: &Document, placement: &Placement) -> Result<(), DocError> {
    if placement.mates.len() > MAX_MATES
        || placement.mates.windows(2).any(|w| w[0].key() >= w[1].key())
    {
        return Err(DocError::Invalid(
            "a placement holds at most 64 mates, in occurrence order",
        ));
    }
    for mate in &placement.mates {
        check_mate(doc, placement, mate)?;
    }
    Ok(())
}

/// Checks a placement's harness: 1 to [`MAX_HARNESS_ENDS`] conductors, each joining two contacts
/// below the placement, with a length that is not negative.
pub(super) fn check_harness(
    doc: &Document,
    placement: &Placement,
    harness: &Harness,
) -> Result<(), DocError> {
    if harness.ends.is_empty() || harness.ends.len() > MAX_HARNESS_ENDS {
        return Err(DocError::Invalid("a harness holds 1 to 256 conductors"));
    }
    for conductor in &harness.ends {
        for end in conductor {
            if !below(doc, placement, &end.path) {
                return Err(DocError::Invalid(
                    "a harness conductor names contacts below its placement",
                ));
            }
            if end.port.is_nil() || !valid_text(&end.cavity) {
                return Err(DocError::Invalid(
                    "a harness contact names its port and its cavity",
                ));
            }
        }
        if conductor[0].path == conductor[1].path && conductor[0].port == conductor[1].port {
            return Err(DocError::Invalid(
                "a conductor joins two different contacts",
            ));
        }
    }
    if !not_negative(harness.length) {
        return Err(DocError::Invalid(
            "a harness length is an exact decimal that is not negative",
        ));
    }
    match &harness.rating {
        Some(rating) => check_rating(rating),
        None => Ok(()),
    }
}

/// Checks one installation on its own: its unit, its interval and its calibration.
pub(super) fn check_installation(installation: &Installation) -> Result<(), DocError> {
    if !valid_text(&installation.unit) || installation.from < 1 {
        return Err(DocError::Invalid(
            "an installation names its unit and the instant it began",
        ));
    }
    if installation.to.is_some_and(|to| to < installation.from) {
        return Err(DocError::Invalid(
            "an installation ends no earlier than it began",
        ));
    }
    if installation.calibration.is_some_and(|pose| !pose.valid()) {
        return Err(DocError::Invalid(
            "an installation's pose calibration is a finite pose",
        ));
    }
    Ok(())
}

/// What a unit installed in two places at once is refused with.
const TWO_PLACES: &str = "a physical unit is installed in one place at a time";

/// Whether `interval` shares an instant with another interval of its unit held at any placement
/// but `slot`, current or earlier.
fn clashes_elsewhere(doc: &Document, slot: SlotId, interval: &Installation) -> bool {
    doc.placements
        .iter()
        .filter(|(other, _)| **other != slot)
        .flat_map(|(_, p)| p.installation.iter().chain(&p.service.earlier))
        .any(|held| held.unit == interval.unit && held.overlaps(interval))
}

/// Checks that installing `installation` in `slot` leaves every unit in one place: no interval
/// of the same unit anywhere else shares an instant with it. Moving a unit ends its previous
/// interval ([`Installation::ended`]) in the same edit, before the new one begins, so the move
/// is admitted and the history is kept.
pub(super) fn check_install(
    doc: &Document,
    slot: SlotId,
    installation: &Installation,
) -> Result<(), DocError> {
    check_installation(installation)?;
    if clashes_elsewhere(doc, slot, installation) {
        return Err(DocError::Invalid(TWO_PLACES));
    }
    Ok(())
}

/// Checks what one placement keeps of its units against its current installation: earlier
/// intervals ended, in order, not overlapping and all before the current one; wear readings well
/// formed and in order.
///
/// Whether each reading was taken while its unit was installed there is a rule of the document
/// as an edit leaves it ([`check_installations`]), not of each op: fitting another unit moves
/// the ended interval into the earlier ones in a second op of the same edit, and between the two
/// its readings stand for a moment beside no interval.
pub(super) fn check_service(
    current: Option<&Installation>,
    service: &Service,
) -> Result<(), DocError> {
    if service.earlier.len() > MAX_EARLIER
        || service.wear.len() > MAX_WEAR
        || service.ratings.len() > MAX_RATING_READINGS
    {
        return Err(DocError::Invalid(
            "a placement keeps at most 256 earlier intervals, 1024 wear readings and 1024 \
             measured ratings",
        ));
    }
    for interval in &service.earlier {
        check_installation(interval)?;
    }
    let ordered = service.earlier.iter().all(|i| i.to.is_some())
        && service
            .earlier
            .windows(2)
            .all(|w| w[0].to.is_some_and(|to| to <= w[1].from))
        && match (service.earlier.last(), current) {
            (Some(last), Some(now)) => last.to.is_some_and(|to| to <= now.from),
            _ => true,
        };
    if !ordered {
        return Err(DocError::Invalid(
            "a placement's earlier intervals have ended, stand in order without overlapping and \
             all end before its current one",
        ));
    }
    let readable = service.wear.windows(2).all(|w| w[0].at <= w[1].at)
        && service.wear.iter().all(|w| {
            valid_text(&w.unit)
                && valid_text(&w.quantity)
                && valid_text(&w.symbol)
                && not_negative(w.value)
        });
    if !readable {
        return Err(DocError::Invalid(
            "a wear reading names its unit, its quantity and its symbol, reads an exact value \
             that is not negative, and stands in order of its instant",
        ));
    }
    let mut keys = BTreeSet::new();
    let rated = service.ratings.windows(2).all(|r| r[0].at <= r[1].at)
        && service.ratings.iter().all(|r| {
            valid_text(&r.unit)
                && valid_text(&r.quantity)
                && valid_text(&r.symbol)
                && valid_text(&r.source)
                && keys.insert((&*r.unit, r.at, &*r.quantity))
        });
    if !rated {
        return Err(DocError::Invalid(
            "a measured rating names its unit, its quantity, its symbol and its source, and \
             stands in order with one reading per unit, instant and quantity",
        ));
    }
    Ok(())
}

/// Checks that every wear reading and measured rating a placement keeps was taken while its
/// unit was installed there: inside one of that unit's intervals at the placement, earlier or
/// current.
fn check_wear_inside(current: Option<&Installation>, service: &Service) -> Result<(), DocError> {
    let inside = service.wear.iter().all(|w| {
        service
            .earlier
            .iter()
            .chain(current)
            .any(|i| i.unit == w.unit && i.holds(w.at))
    });
    if !inside {
        return Err(DocError::Invalid(
            "a wear reading is taken while its unit was installed at that placement",
        ));
    }
    let rated_inside = service.ratings.iter().all(|r| {
        service
            .earlier
            .iter()
            .chain(current)
            .any(|i| i.unit == r.unit && i.holds(r.at))
    });
    if !rated_inside {
        return Err(DocError::Invalid(
            "a measured rating is taken while its unit was installed at that placement",
        ));
    }
    Ok(())
}

/// Checks a placement's new history against every other placement: none of its earlier
/// intervals shares an instant with an interval of the same unit elsewhere.
pub(super) fn check_service_elsewhere(
    doc: &Document,
    slot: SlotId,
    service: &Service,
) -> Result<(), DocError> {
    if service
        .earlier
        .iter()
        .any(|interval| clashes_elsewhere(doc, slot, interval))
    {
        return Err(DocError::Invalid(TWO_PLACES));
    }
    Ok(())
}

/// Checks the installations of the whole document: each one well formed, and every serialized
/// unit installed in one place at a time (01: "Reject simultaneous active installation of a unit
/// in two places"): no two of its intervals, current or earlier, anywhere, share an instant.
pub(super) fn check_installations(doc: &Document) -> Result<(), DocError> {
    let mut by_unit: BTreeMap<&str, Vec<&Installation>> = BTreeMap::new();
    for placement in doc.placements.values() {
        if let Some(installation) = &placement.installation {
            check_installation(installation)?;
        }
        check_service(placement.installation.as_ref(), &placement.service)?;
        check_wear_inside(placement.installation.as_ref(), &placement.service)?;
        for interval in placement
            .installation
            .iter()
            .chain(&placement.service.earlier)
        {
            by_unit.entry(&*interval.unit).or_default().push(interval);
        }
    }
    for intervals in by_unit.values_mut() {
        intervals.sort_by_key(|i| i.from);
        if intervals.windows(2).any(|w| w[0].overlaps(w[1])) {
            return Err(DocError::Invalid(TWO_PLACES));
        }
    }
    Ok(())
}

impl Placement {
    /// The mate of this placement that pairs the occurrences `key` names.
    pub fn mate_of(&self, key: (&[SlotId], &[SlotId])) -> Option<&Mate> {
        self.mates
            .binary_search_by(|m| m.key().cmp(&key))
            .ok()
            .map(|i| &self.mates[i])
    }

    /// The unit fitted here now, if one is.
    pub fn installed(&self) -> Option<&Installation> {
        self.installation.as_ref().filter(|i| i.active())
    }
}

impl Document {
    /// Where the serialized unit `unit` is fitted now, if anywhere.
    pub fn installed_at(&self, unit: &str) -> Option<SlotId> {
        self.placements
            .iter()
            .find(|(_, p)| p.installed().is_some_and(|i| &*i.unit == unit))
            .map(|(slot, _)| *slot)
    }

    /// Every interval of the serialized unit `unit`, wherever it stood, by when it began: the
    /// placement, and the interval with its pose calibration.
    pub fn history_of(&self, unit: &str) -> Vec<(SlotId, &Installation)> {
        let mut out: Vec<(SlotId, &Installation)> = self
            .placements
            .iter()
            .flat_map(|(slot, p)| {
                p.installation
                    .iter()
                    .chain(&p.service.earlier)
                    .map(move |i| (*slot, i))
            })
            .filter(|(_, i)| &*i.unit == unit)
            .collect();
        out.sort_by_key(|(slot, i)| (i.from, *slot));
        out
    }

    /// Every wear reading of the serialized unit `unit`, wherever it was taken, by instant.
    pub fn wear_of(&self, unit: &str) -> Vec<(SlotId, &Wear)> {
        let mut out: Vec<(SlotId, &Wear)> = self
            .placements
            .iter()
            .flat_map(|(slot, p)| p.service.wear.iter().map(move |w| (*slot, w)))
            .filter(|(_, w)| &*w.unit == unit)
            .collect();
        out.sort_by_key(|(slot, w)| (w.at, *slot));
        out
    }

    /// Every measured rating of the serialized unit `unit`, wherever it was taken, by instant.
    pub fn ratings_of(&self, unit: &str) -> Vec<(SlotId, &RatingReading)> {
        let mut out: Vec<(SlotId, &RatingReading)> = self
            .placements
            .iter()
            .flat_map(|(slot, p)| p.service.ratings.iter().map(move |r| (*slot, r)))
            .filter(|(_, r)| &*r.unit == unit)
            .collect();
        out.sort_by_key(|(slot, r)| (r.at, *slot));
        out
    }
}

/// The wall of stage 022's fixture: 2 m wide, 1.5 m high, 10 cm thick.
pub const WALL_SIZE: [f64; 3] = [2.0, 1.5, 0.1];
/// Where the wall's centre stands, in metres.
pub const WALL_AT: [f64; 3] = [0.0, 1.0, -2.0];
/// Where the Sand stands before it is mounted: 1 cm in front of the wall's front face, 30 cm
/// right of its centre and 20 cm above it.
pub const SAND_AT: [f64; 3] = [0.3, 1.2, -1.94];
/// How many cells a side each triangulation of the wall cuts its faces into, by revision.
const CUTS: [u32; 4] = [1, 4, 3, 2];

/// The wall's surface at triangulation `revision` (from 1): each face cut 1, 4, 3, then 2 cells
/// a side, again and again, its triangles written in an order that turns with the revision.
pub fn wall_surface(revision: u64) -> Surface {
    let revision = revision.max(1);
    let i = (revision - 1) % CUTS.len() as u64;
    wall(WALL_SIZE, CUTS[i as usize], revision)
}

/// The identities of stage 022's fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WallAndSand {
    pub wall_part: RevisionId,
    pub sand_part: RevisionId,
    pub wall: SlotId,
    pub sand: SlotId,
    /// The Record the Sand shows: its content's identity.
    pub content: RecordId,
}

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

/// A new document of stage 022's fixture: a "Wall" placed at [`WALL_AT`] and a "Sand", bound to
/// its Record, standing free at [`SAND_AT`].
pub fn wall_and_sand() -> (Document, WallAndSand) {
    let ids = WallAndSand {
        wall_part: RevisionId::generate(),
        sand_part: RevisionId::generate(),
        wall: SlotId::generate(),
        sand: SlotId::generate(),
        content: RecordId::generate(),
    };
    let mut doc = Document::new();
    doc.definitions.insert(ids.wall_part, part("Wall"));
    doc.definitions.insert(ids.sand_part, part("Sand"));
    doc.placements.insert(
        ids.wall,
        Placement::new(ids.wall_part, Pose::at(WALL_AT.map(Coordinate::binary))),
    );
    doc.placements.insert(
        ids.sand,
        Placement {
            record: Some(ids.content),
            ..Placement::new(ids.sand_part, Pose::at(SAND_AT.map(Coordinate::binary)))
        },
    );
    (doc, ids)
}

#[cfg(test)]
mod tests;
