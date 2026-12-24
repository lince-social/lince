use std::fmt;

use super::clip::{Clip, ClipError};
use crate::skin::rig::{Rig, RigError};

pub const AXIS_TOLERANCE: f32 = 1.0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Map {
    pub pairs: Vec<(String, String)>,
}

impl Map {
    pub fn by_name(source: &Rig, target: &Rig) -> Map {
        Map {
            pairs: source
                .joints
                .iter()
                .filter(|j| target.find(&j.name).is_some())
                .map(|j| (j.name.clone(), j.name.clone()))
                .collect(),
        }
    }

    pub fn of(pairs: &[(&str, &str)]) -> Map {
        Map {
            pairs: pairs
                .iter()
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .collect(),
        }
    }

    pub fn target_of(&self, source: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(a, _)| a == source)
            .map(|(_, b)| b.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RetargetError {
    Source(ClipError),
    Target(RigError),
    Unmapped { joint: String },
    Missing { joint: String, target: String },
    Duplicate { target: String },
    Hierarchy { joint: String, ancestor: String },
    Axes { joint: String, degrees: f32 },
}

impl fmt::Display for RetargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RetargetError::Source(e) => write!(f, "the clip does not fit its rig: {e}"),
            RetargetError::Target(e) => write!(f, "the target rig is not usable: {e}"),
            RetargetError::Unmapped { joint } => write!(
                f,
                "the clip drives {joint}, and the target rig has no joint for it"
            ),
            RetargetError::Missing { joint, target } => write!(
                f,
                "the clip drives {joint}, mapped to {target}, which the target rig does not have"
            ),
            RetargetError::Duplicate { target } => {
                write!(f, "two joints the clip drives both map to {target}")
            }
            RetargetError::Hierarchy { joint, ancestor } => write!(
                f,
                "{ancestor} is above {joint} on one rig and not on the other"
            ),
            RetargetError::Axes { joint, degrees } => write!(
                f,
                "{joint}'s rest axes are turned {degrees:.0}° from the source's, so its channels would turn it about other axes"
            ),
        }
    }
}

impl std::error::Error for RetargetError {}

pub fn is_ancestor(rig: &Rig, a: usize, b: usize) -> bool {
    let mut p = rig.joints.get(b).and_then(|j| j.parent);
    while let Some(x) = p {
        let x = usize::from(x);
        if x == a {
            return true;
        }
        if x >= b {
            return false;
        }
        p = rig.joints.get(x).and_then(|j| j.parent);
    }
    false
}

pub fn retarget(clip: &Clip, source: &Rig, target: &Rig, map: &Map) -> Result<Clip, RetargetError> {
    clip.validate(source).map_err(RetargetError::Source)?;
    target.validate().map_err(RetargetError::Target)?;
    let mut driven: Vec<usize> = clip.channels.iter().map(|c| usize::from(c.joint)).collect();
    driven.sort_unstable();
    driven.dedup();

    let name = |j: usize| {
        source
            .joints
            .get(j)
            .map_or_else(|| format!("joint {j}"), |x| x.name.clone())
    };
    let mut counterpart: Vec<(usize, usize)> = Vec::with_capacity(driven.len());
    for &j in &driven {
        let joint = name(j);
        let Some(to) = map.target_of(&joint) else {
            return Err(RetargetError::Unmapped { joint });
        };
        let Some(t) = target.find(to) else {
            return Err(RetargetError::Missing {
                joint,
                target: to.to_string(),
            });
        };
        let t = usize::from(t);
        if counterpart.iter().any(|&(_, u)| u == t) {
            return Err(RetargetError::Duplicate {
                target: to.to_string(),
            });
        }
        counterpart.push((j, t));
    }
    for &(a, ta) in &counterpart {
        for &(b, tb) in &counterpart {
            if a != b && is_ancestor(source, a, b) != is_ancestor(target, ta, tb) {
                return Err(RetargetError::Hierarchy {
                    joint: name(b),
                    ancestor: name(a),
                });
            }
        }
    }
    let (sw, tw) = (source.rest_world(), target.rest_world());
    for &(j, t) in &counterpart {
        let (Some(a), Some(b)) = (sw.get(j), tw.get(t)) else {
            continue;
        };
        let (p, q) = (a.rotation, b.rotation);
        let dot = (p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w)
            .abs()
            .min(1.0);
        let degrees = (2.0 * dot.acos()).to_degrees();
        if degrees > AXIS_TOLERANCE {
            return Err(RetargetError::Axes {
                joint: name(j),
                degrees,
            });
        }
    }

    let mut out = clip.clone();
    for ch in &mut out.channels {
        if let Some(&(_, t)) = counterpart
            .iter()
            .find(|&&(j, _)| j == usize::from(ch.joint))
        {
            ch.joint = u16::try_from(t).unwrap_or(ch.joint);
        }
    }
    out.lineage.push(format!(
        "{} on rig {}",
        clip.name,
        source.revision().short()
    ));
    out.validate(target).map_err(RetargetError::Source)?;
    Ok(out)
}
