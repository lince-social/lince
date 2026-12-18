//! Placements solved from mates (Ailuros 05 "Solve placements from these inputs", "Show
//! remaining freedoms and trace a conflict to its mates. Derive solved poses … from this
//! definition").
//!
//! [`solve`] reads one placement's mates ([`super::mount::Mate`]) and, from one grounded
//! occurrence, carries poses across them: the other side of a mate stands where its local frame
//! meets this side's, turned or slid by the joint's travel,
//!
//! `pose_b = pose_a ∘ frame_a ∘ J(travel) ∘ frame_b⁻¹`,
//!
//! with `J` a turn about the frames' z axis for a revolute mate (degrees), a slide along it for a
//! prismatic or cylindrical one (metres) and nothing for any other kind. Every pose is in the
//! document's root frame. The document is only read: the solved poses are what an edit would
//! write, and an exploded view is another set of poses, never these.
//!
//! **A closed loop is checked, not averaged.** A mate whose two sides are both solved already
//! must agree within the play of every mate around the loop (their [`super::mount::Tolerance`]s
//! summed); otherwise the solve stops with a [`Conflict`] naming the mates of the loop — the two
//! chains from the ground and the closing mate, without the mates the chains share.
//!
//! **Remaining freedoms.** Each solved occurrence carries the freedoms of the mates on its chain
//! from the ground ([`Solved::chain_freedoms`]); the assembly as a whole has the Kutzbach count
//! `6 (n − 1) − Σ (6 − f)` over its `n` mated occurrences ([`Solved::mobility`]), so a closed
//! loop's constraint is counted, and a negative count is an over-constrained assembly.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use super::mount::{Mate, MateKind};
use super::nest::Occurrence;
use super::pose::{Rotation, multiply, normalized, rotate};
use super::{Coordinate, Document, Pose, SlotPath};
use crate::ids::SlotId;

/// A mate named by the two occurrences it pairs, as [`Mate::key`] names it.
pub type MateKey = (SlotPath, SlotPath);

/// What a solve found.
#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    /// Each mated occurrence reached from the ground, and the ground itself: its pose in the
    /// document's root frame.
    pub poses: BTreeMap<SlotPath, Pose>,
    /// The freedoms of the mates on each occurrence's chain from the ground.
    pub chain_freedoms: BTreeMap<SlotPath, u32>,
    /// Occurrences that mates name but no chain from the ground reaches: they float.
    pub unreached: Vec<SlotPath>,
    /// The Kutzbach count over the mated occurrences: the freedoms the assembly keeps.
    pub mobility: i64,
}

/// A loop of mates that does not close within its tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    /// The occurrence the two chains place apart.
    pub occurrence: SlotPath,
    /// The mates of the loop, the closing one last.
    pub mates: Vec<MateKey>,
    /// How far apart the two chains place it, metres and degrees.
    pub distance_m: f64,
    pub angle_deg: f64,
}

/// Why a solve stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum SolveError {
    /// The placement, or an occurrence a mate or the ground names, is not in the document.
    Missing(String),
    /// A scaled occurrence: a mate's frames are rigid.
    Scaled(SlotPath),
    /// A travel for a mate that has none, outside its limits, or not finite.
    Travel {
        mate: MateKey,
        value: f64,
    },
    Conflict(Conflict),
}

impl fmt::Display for SolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SolveError::Missing(what) => write!(f, "{what} is not in the document"),
            SolveError::Scaled(path) => write!(f, "occurrence {path:?} is scaled"),
            SolveError::Travel { mate, value } => {
                write!(f, "the mate {mate:?} cannot travel to {value}")
            }
            SolveError::Conflict(c) => write!(
                f,
                "{} mates place occurrence {:?} {:.6} m and {:.4}° apart",
                c.mates.len(),
                c.occurrence,
                c.distance_m,
                c.angle_deg
            ),
        }
    }
}

impl std::error::Error for SolveError {}

/// The freedoms a mate of `kind` leaves between its two sides.
pub fn freedoms(kind: MateKind) -> u32 {
    match kind {
        MateKind::Fixed | MateKind::Keyed => 0,
        MateKind::Revolute | MateKind::Prismatic => 1,
        MateKind::Cylindrical => 2,
        MateKind::Planar | MateKind::Spherical => 3,
    }
}

/// Solves the mates of `placement` from the occurrence `ground` (the empty path: the placement
/// itself), which stays where the document puts it. `travel` gives a joint's position by its
/// mate; a joint not named stands at zero.
pub fn solve(
    doc: &Document,
    placement: SlotId,
    ground: &SlotPath,
    travel: &BTreeMap<MateKey, f64>,
) -> Result<Solved, SolveError> {
    let held = doc
        .placements
        .get(&placement)
        .ok_or_else(|| SolveError::Missing(format!("placement {placement:?}")))?;
    let mates = &held.mates;
    for (key, value) in travel {
        let mate = mates
            .iter()
            .find(|m| (m.a.path.clone(), m.b.path.clone()) == *key)
            .ok_or_else(|| SolveError::Missing(format!("the mate {key:?}")))?;
        let (lower, upper) = (mate.limits.lower.to_f64(), mate.limits.upper.to_f64());
        if !mate.kind.travels() || !value.is_finite() || *value < lower || *value > upper {
            return Err(SolveError::Travel {
                mate: key.clone(),
                value: *value,
            });
        }
    }
    let start = resolved(doc, placement, ground)?;

    // Breadth first from the ground: each occurrence keeps the mate it was reached by.
    let mut poses: BTreeMap<SlotPath, Pose> = BTreeMap::from([(ground.clone(), start)]);
    let mut chain_freedoms = BTreeMap::from([(ground.clone(), 0u32)]);
    let mut via: BTreeMap<SlotPath, (SlotPath, usize)> = BTreeMap::new();
    let mut queue = VecDeque::from([ground.clone()]);
    let mut closed: BTreeSet<usize> = BTreeSet::new();
    while let Some(here) = queue.pop_front() {
        for (i, mate) in mates.iter().enumerate() {
            let forward = mate.a.path == here;
            if !forward && mate.b.path != here {
                continue;
            }
            let there = if forward { &mate.b.path } else { &mate.a.path };
            let value = travel
                .get(&(mate.a.path.clone(), mate.b.path.clone()))
                .copied()
                .unwrap_or(0.0);
            let carried = across(&poses[&here], mate, value, forward);
            if let Some(known) = poses.get(there) {
                // The mate a chain came across is no loop; a loop is checked from one side.
                if via.get(there).is_some_and(|(_, m)| *m == i)
                    || via.get(&here).is_some_and(|(_, m)| *m == i)
                    || !closed.insert(i)
                {
                    continue;
                }
                // The loop may open by the play of every mate around it, and no more.
                let (distance_m, angle_deg) = apart(known, &carried);
                let around = loop_of(&via, &here, there, i);
                let linear: f64 = around
                    .iter()
                    .map(|&m| mates[m].tolerance.linear.to_f64())
                    .sum();
                let angular: f64 = around
                    .iter()
                    .map(|&m| mates[m].tolerance.angular.to_f64())
                    .sum();
                if distance_m > linear + 1e-9 || angle_deg > angular + 1e-6 {
                    return Err(SolveError::Conflict(Conflict {
                        occurrence: there.clone(),
                        mates: around
                            .iter()
                            .map(|&m| (mates[m].a.path.clone(), mates[m].b.path.clone()))
                            .collect(),
                        distance_m,
                        angle_deg,
                    }));
                }
                continue;
            }
            resolved(doc, placement, there)?;
            poses.insert(there.clone(), carried);
            chain_freedoms.insert(there.clone(), chain_freedoms[&here] + freedoms(mate.kind));
            via.insert(there.clone(), (here.clone(), i));
            queue.push_back(there.clone());
        }
    }

    let named: BTreeSet<&SlotPath> = mates.iter().flat_map(|m| [&m.a.path, &m.b.path]).collect();
    let unreached = named
        .iter()
        .filter(|p| !poses.contains_key(**p))
        .map(|p| (*p).clone())
        .collect();
    let bodies = named.len().max(1) as i64;
    let mobility = 6 * (bodies - 1)
        - mates
            .iter()
            .map(|m| 6 - i64::from(freedoms(m.kind)))
            .sum::<i64>();
    Ok(Solved {
        poses,
        chain_freedoms,
        unreached,
        mobility,
    })
}

/// The occurrence's pose in the root frame, refusing a scaled one.
fn resolved(doc: &Document, placement: SlotId, path: &SlotPath) -> Result<Pose, SolveError> {
    let pose = doc
        .resolve(&Occurrence {
            placement,
            path: path.clone(),
        })
        .map_err(|_| SolveError::Missing(format!("occurrence {path:?}")))?
        .pose;
    if (pose.scale - 1.0).abs() > 1e-12 {
        return Err(SolveError::Scaled(path.clone()));
    }
    Ok(pose)
}

/// Where the far side of `mate` stands, from the near side's pose.
fn across(near: &Pose, mate: &Mate, value: f64, forward: bool) -> Pose {
    let joint = joint(mate.kind, value);
    if forward {
        near.compose(&mate.a.frame.pose)
            .compose(&joint)
            .compose(&inverse(&mate.b.frame.pose))
    } else {
        near.compose(&mate.b.frame.pose)
            .compose(&inverse(&joint))
            .compose(&inverse(&mate.a.frame.pose))
    }
}

fn joint(kind: MateKind, value: f64) -> Pose {
    match kind {
        MateKind::Revolute => {
            let half = value.to_radians() / 2.0;
            Pose::IDENTITY.turned_to([0.0, 0.0, half.sin(), half.cos()])
        }
        MateKind::Prismatic | MateKind::Cylindrical => {
            Pose::at([0.0, 0.0, value].map(Coordinate::binary))
        }
        _ => Pose::IDENTITY,
    }
}

/// The inverse of a rigid pose.
fn inverse(pose: &Pose) -> Pose {
    let q = pose.rotation;
    let back: Rotation = [-q[0], -q[1], -q[2], q[3]];
    let t = rotate(back, pose.metres());
    Pose::at([-t[0], -t[1], -t[2]].map(Coordinate::binary)).turned_to(normalized(back))
}

/// How far apart two poses stand: metres between origins and degrees between orientations.
fn apart(a: &Pose, b: &Pose) -> (f64, f64) {
    let (pa, pb) = (a.metres(), b.metres());
    let distance = (0..3).map(|k| (pa[k] - pb[k]).powi(2)).sum::<f64>().sqrt();
    let q = multiply(
        [
            -a.rotation[0],
            -a.rotation[1],
            -a.rotation[2],
            a.rotation[3],
        ],
        b.rotation,
    );
    let angle = 2.0 * q[3].abs().min(1.0).acos();
    (distance, angle.to_degrees())
}

/// The mates of the loop closed by mate `closing` between `here` and `there`, by index: each
/// side's chain to the ground, without the mates both chains share, then the closing mate.
fn loop_of(
    via: &BTreeMap<SlotPath, (SlotPath, usize)>,
    here: &SlotPath,
    there: &SlotPath,
    closing: usize,
) -> Vec<usize> {
    let chain = |from: &SlotPath| {
        let mut out = Vec::new();
        let mut at = from.clone();
        while let Some((parent, mate)) = via.get(&at) {
            out.push(*mate);
            at = parent.clone();
        }
        out
    };
    let (a, b) = (chain(here), chain(there));
    let shared: BTreeSet<usize> = a.iter().filter(|m| b.contains(m)).copied().collect();
    a.iter()
        .chain(b.iter())
        .filter(|m| !shared.contains(m))
        .chain(std::iter::once(&closing))
        .copied()
        .collect()
}
