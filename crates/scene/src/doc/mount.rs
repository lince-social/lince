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

use std::collections::BTreeMap;

use super::pose::{Rotation, from_degrees, multiply, normalized, rotate};
use super::surface::{
    Chart, Correspondence, FaceId, Surface, Unresolved, cross, dot, successors, wall,
};
use super::{Coordinate, Definition, DefinitionKind, DocError, Document, Placement, Pose};
use crate::ids::{ObjectId, RecordId, RevisionId, SlotId};
use crate::model::Text;

/// The farthest a mount's coordinates and offset reach, in metres.
pub const MAX_REACH: f64 = 1_000_000.0;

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
