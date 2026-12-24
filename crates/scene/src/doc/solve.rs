use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use super::mount::{Mate, MateKind};
use super::nest::Occurrence;
use super::pose::{Rotation, multiply, normalized, rotate};
use super::{Coordinate, Document, Pose, SlotPath};
use crate::ids::SlotId;

pub type MateKey = (SlotPath, SlotPath);

#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    pub poses: BTreeMap<SlotPath, Pose>,
    pub chain_freedoms: BTreeMap<SlotPath, u32>,
    pub unreached: Vec<SlotPath>,
    pub mobility: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub occurrence: SlotPath,
    pub mates: Vec<MateKey>,
    pub distance_m: f64,
    pub angle_deg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SolveError {
    Missing(String),
    Scaled(SlotPath),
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

pub fn freedoms(kind: MateKind) -> u32 {
    match kind {
        MateKind::Fixed | MateKind::Keyed => 0,
        MateKind::Revolute | MateKind::Prismatic => 1,
        MateKind::Cylindrical => 2,
        MateKind::Planar | MateKind::Spherical => 3,
    }
}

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
                if via.get(there).is_some_and(|(_, m)| *m == i)
                    || via.get(&here).is_some_and(|(_, m)| *m == i)
                    || !closed.insert(i)
                {
                    continue;
                }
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

fn inverse(pose: &Pose) -> Pose {
    let q = pose.rotation;
    let back: Rotation = [-q[0], -q[1], -q[2], q[3]];
    let t = rotate(back, pose.metres());
    Pose::at([-t[0], -t[1], -t[2]].map(Coordinate::binary)).turned_to(normalized(back))
}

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
