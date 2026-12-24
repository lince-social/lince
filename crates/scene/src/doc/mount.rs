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

pub const MAX_REACH: f64 = 1_000_000.0;
pub const MAX_MATES: usize = 64;
pub const MAX_HARNESS_ENDS: usize = 256;
pub const MAX_RATINGS: usize = 8;
pub const MAX_EARLIER: usize = 256;
pub const MAX_WEAR: usize = 1024;
pub const MAX_RATING_READINGS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
}

impl Side {
    pub fn word(self) -> &'static str {
        match self {
            Side::Front => "front",
            Side::Back => "back",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mount {
    pub support: SlotId,
    pub face: FaceId,
    pub chart: Chart,
    pub at: [f64; 2],
    pub offset: f64,
    pub side: Side,
    pub turn: f64,
    pub revision: u64,
    pub last: Pose,
    pub attached: bool,
}

const HALF_TURN_Y: Rotation = [0.0, 1.0, 0.0, 0.0];

fn side_rotation(chart: &Chart, side: Side) -> Rotation {
    match side {
        Side::Front => chart.rotation(),
        Side::Back => normalized(multiply(chart.rotation(), HALF_TURN_Y)),
    }
}

fn conjugate(q: Rotation) -> Rotation {
    [-q[0], -q[1], -q[2], q[3]]
}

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

pub fn unapply(pose: &Pose, point: [f64; 3]) -> [f64; 3] {
    let at = pose.metres();
    let d = [point[0] - at[0], point[1] - at[1], point[2] - at[2]];
    rotate(conjugate(pose.rotation), d).map(|v| v / pose.scale)
}

impl Mount {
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

    pub fn support_pose(&self) -> Pose {
        let local = self.local();
        let back = conjugate(local.rotation);
        let undo = rotate(back, local.metres()).map(|v| -v);
        let inverse = Pose::IDENTITY
            .moved_to(undo.map(Coordinate::binary))
            .turned_to(back);
        self.last.compose(&inverse)
    }

    pub fn detached(self, last: Pose) -> Mount {
        Mount {
            attached: false,
            last,
            ..self
        }
    }
}

impl Document {
    pub fn mounted_pose(&self, mount: &Mount) -> Result<Pose, DocError> {
        if mount.attached {
            Ok(self.frame(mount.support)?.compose(&mount.local()))
        } else {
            Ok(mount.last)
        }
    }

    pub fn mounted_on(&self, support: SlotId) -> Vec<SlotId> {
        self.placements
            .iter()
            .filter(|(_, p)| p.mount.is_some_and(|m| m.attached && m.support == support))
            .map(|(slot, _)| *slot)
            .collect()
    }
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub name: Text,
    pub pose: Pose,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Envelope {
    Measured {
        min: [Decimal; 3],
        max: [Decimal; 3],
        source: Text,
    },
    Modelled(RevisionId),
}

impl Envelope {
    pub fn measured(&self) -> bool {
        matches!(self, Envelope::Measured { .. })
    }

    pub fn source(&self) -> Option<&Text> {
        match self {
            Envelope::Measured { source, .. } => Some(source),
            Envelope::Modelled(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub path: SlotPath,
    pub frame: Frame,
    pub envelope: Option<Envelope>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MateKind {
    Fixed,
    Revolute,
    Prismatic,
    Cylindrical,
    Planar,
    Spherical,
    Keyed,
}

impl MateKind {
    pub const ALL: [MateKind; 7] = [
        MateKind::Fixed,
        MateKind::Revolute,
        MateKind::Prismatic,
        MateKind::Cylindrical,
        MateKind::Planar,
        MateKind::Spherical,
        MateKind::Keyed,
    ];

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

    pub fn travels(self) -> bool {
        matches!(
            self,
            MateKind::Revolute | MateKind::Prismatic | MateKind::Cylindrical
        )
    }

    pub fn travel_unit(self) -> Option<&'static str> {
        match self {
            MateKind::Revolute => Some("degrees"),
            MateKind::Prismatic | MateKind::Cylindrical => Some("metres"),
            _ => None,
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tolerance {
    pub linear: Decimal,
    pub angular: Decimal,
}

impl Tolerance {
    pub const EXACT: Tolerance = Tolerance {
        linear: ZERO,
        angular: ZERO,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub lower: Decimal,
    pub upper: Decimal,
}

impl Limits {
    pub const NONE: Limits = Limits {
        lower: ZERO,
        upper: ZERO,
    };

    pub fn holds(&self, value: Decimal) -> bool {
        compare(self.lower, value) != Ordering::Greater
            && compare(value, self.upper) != Ordering::Greater
    }

    pub fn empty(&self) -> bool {
        compare(self.lower, self.upper) == Ordering::Equal
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bounded {
    pub value: Decimal,
    pub unit: Text,
    pub source: Text,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mate {
    pub a: Attachment,
    pub b: Attachment,
    pub kind: MateKind,
    pub tolerance: Tolerance,
    pub limits: Limits,
    pub ratings: Vec<Bounded>,
}

impl Mate {
    pub fn key(&self) -> (&[SlotId], &[SlotId]) {
        (&self.a.path, &self.b.path)
    }

    pub fn fit_open(&self) -> bool {
        [&self.a, &self.b]
            .into_iter()
            .any(|side| side.envelope.as_ref().is_some_and(Envelope::measured))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HarnessEnd {
    pub path: SlotPath,
    pub port: PortId,
    pub cavity: Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Harness {
    pub ends: Vec<[HarnessEnd; 2]>,
    pub length: Decimal,
    pub shield: bool,
    pub rating: Option<Bounded>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installation {
    pub unit: Text,
    pub from: u64,
    pub to: Option<u64>,
    pub calibration: Option<Pose>,
}

impl Installation {
    pub fn active(&self) -> bool {
        self.to.is_none()
    }

    pub fn ended(&self, at: u64) -> Installation {
        Installation {
            to: Some(at),
            ..self.clone()
        }
    }

    pub fn holds(&self, at: u64) -> bool {
        self.from <= at && self.to.is_none_or(|to| at <= to)
    }

    pub fn overlaps(&self, other: &Installation) -> bool {
        self.from < other.to.unwrap_or(u64::MAX) && other.from < self.to.unwrap_or(u64::MAX)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wear {
    pub unit: Text,
    pub at: u64,
    pub quantity: Text,
    pub value: Decimal,
    pub symbol: Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RatingReading {
    pub unit: Text,
    pub at: u64,
    pub quantity: Text,
    pub value: Decimal,
    pub symbol: Text,
    pub source: Text,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Service {
    pub earlier: Vec<Installation>,
    pub wear: Vec<Wear>,
    pub ratings: Vec<RatingReading>,
}

impl Service {
    pub fn is_empty(&self) -> bool {
        self.earlier.is_empty() && self.wear.is_empty() && self.ratings.is_empty()
    }
}

const ZERO: Decimal = Decimal {
    mantissa: 0,
    scale: 0,
};

fn exact(d: Decimal) -> bool {
    d.scale <= MAX_SCALE
}

fn not_negative(d: Decimal) -> bool {
    exact(d) && compare(d, ZERO) != Ordering::Less
}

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

const TWO_PLACES: &str = "a physical unit is installed in one place at a time";

fn clashes_elsewhere(doc: &Document, slot: SlotId, interval: &Installation) -> bool {
    doc.placements
        .iter()
        .filter(|(other, _)| **other != slot)
        .flat_map(|(_, p)| p.installation.iter().chain(&p.service.earlier))
        .any(|held| held.unit == interval.unit && held.overlaps(interval))
}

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
    pub fn mate_of(&self, key: (&[SlotId], &[SlotId])) -> Option<&Mate> {
        self.mates
            .binary_search_by(|m| m.key().cmp(&key))
            .ok()
            .map(|i| &self.mates[i])
    }

    pub fn installed(&self) -> Option<&Installation> {
        self.installation.as_ref().filter(|i| i.active())
    }
}

impl Document {
    pub fn installed_at(&self, unit: &str) -> Option<SlotId> {
        self.placements
            .iter()
            .find(|(_, p)| p.installed().is_some_and(|i| &*i.unit == unit))
            .map(|(slot, _)| *slot)
    }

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

pub const WALL_SIZE: [f64; 3] = [2.0, 1.5, 0.1];
pub const WALL_AT: [f64; 3] = [0.0, 1.0, -2.0];
pub const SAND_AT: [f64; 3] = [0.3, 1.2, -1.94];
const CUTS: [u32; 4] = [1, 4, 3, 2];

pub fn wall_surface(revision: u64) -> Surface {
    let revision = revision.max(1);
    let i = (revision - 1) % CUTS.len() as u64;
    wall(WALL_SIZE, CUTS[i as usize], revision)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WallAndSand {
    pub wall_part: RevisionId,
    pub sand_part: RevisionId,
    pub wall: SlotId,
    pub sand: SlotId,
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
