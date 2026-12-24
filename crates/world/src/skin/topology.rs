use std::fmt;

use super::Revision;
use super::bind::{Bind, BindError, Influences, Morph, Surface, blend, same_influences};
use super::rig::Rig;
use crate::math::Vec3;

pub const TOLERANCE: f32 = 1e-5;
pub const REACH: f32 = 0.05;
const SAME_WEIGHTS: f32 = 1e-3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Vertex(u32),
    On { triangle: u32, at: [f32; 3] },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub place: Place,
    pub influences: Influences,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Match {
    Same(u32),
    Between { triangle: u32, at: [f32; 3] },
    Ambiguous(Vec<Candidate>),
    Far { distance: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub matches: Vec<Match>,
}

impl Offer {
    pub fn same(&self) -> usize {
        self.matches
            .iter()
            .filter(|m| matches!(m, Match::Same(_)))
            .count()
    }

    pub fn between(&self) -> usize {
        self.matches
            .iter()
            .filter(|m| matches!(m, Match::Between { .. }))
            .count()
    }

    pub fn ambiguous(&self) -> Vec<u32> {
        self.indices(|m| matches!(m, Match::Ambiguous(_)))
    }

    pub fn far(&self) -> Vec<u32> {
        self.indices(|m| matches!(m, Match::Far { .. }))
    }

    pub fn complete(&self) -> bool {
        self.ambiguous().is_empty() && self.far().is_empty()
    }

    pub fn reorder_only(&self) -> bool {
        self.matches.iter().all(|m| matches!(m, Match::Same(_)))
    }

    fn indices(&self, f: impl Fn(&Match) -> bool) -> Vec<u32> {
        self.matches
            .iter()
            .enumerate()
            .filter(|(_, m)| f(m))
            .filter_map(|(i, _)| u32::try_from(i).ok())
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Current,
    Invalid(BindError),
    StaleRig {
        bound: Revision,
        now: Revision,
    },
    StaleTopology {
        bound: Revision,
        now: Revision,
        offer: Offer,
    },
}

pub fn check(bind: &Bind, rig: &Rig, surface: &Surface) -> State {
    let now = rig.revision();
    if bind.rig != now {
        return State::StaleRig {
            bound: bind.rig,
            now,
        };
    }
    if let Err(e) = bind.validate(rig) {
        return State::Invalid(e);
    }
    if let Err(e) = surface.validate() {
        return State::Invalid(e);
    }
    let now = surface.topology();
    if bind.topology != now || surface.positions.len() != bind.influences.len() {
        return State::StaleTopology {
            bound: bind.topology,
            now,
            offer: correspond(bind, surface),
        };
    }
    State::Current
}

pub fn correspond(bind: &Bind, surface: &Surface) -> Offer {
    let old = &bind.reference;
    let matches = surface
        .positions
        .iter()
        .map(|&p| {
            let same: Vec<u32> = old
                .positions
                .iter()
                .enumerate()
                .filter(|(_, q)| (**q - p).length() <= TOLERANCE)
                .filter_map(|(i, _)| u32::try_from(i).ok())
                .collect();
            if let Some(&first) = same.first() {
                let candidates: Vec<Candidate> = same
                    .iter()
                    .filter_map(|&v| {
                        bind.influences.get(v as usize).map(|inf| Candidate {
                            place: Place::Vertex(v),
                            influences: *inf,
                        })
                    })
                    .collect();
                return settle(candidates, Match::Same(first));
            }
            let mut near: Vec<(f32, u32, [f32; 3])> = Vec::new();
            for (t, tri) in old.triangles.iter().enumerate() {
                let Some([a, b, c]) = corners(old, tri) else {
                    continue;
                };
                let at = closest(p, a, b, c);
                let q = a * at[0] + b * at[1] + c * at[2];
                if let Ok(t) = u32::try_from(t) {
                    near.push(((q - p).length(), t, at));
                }
            }
            let Some(nearest) = near.iter().map(|n| n.0).min_by(f32::total_cmp) else {
                return Match::Far {
                    distance: f32::INFINITY,
                };
            };
            if nearest > REACH {
                return Match::Far { distance: nearest };
            }
            let slack = TOLERANCE.max(nearest * 1e-3);
            let candidates: Vec<Candidate> = near
                .iter()
                .filter(|n| n.0 <= nearest + slack)
                .map(|&(_, triangle, at)| Candidate {
                    place: Place::On { triangle, at },
                    influences: influences_at(bind, Place::On { triangle, at }),
                })
                .collect();
            let first = match candidates.first() {
                Some(Candidate {
                    place: Place::On { triangle, at },
                    ..
                }) => Match::Between {
                    triangle: *triangle,
                    at: *at,
                },
                _ => Match::Far { distance: nearest },
            };
            settle(candidates, first)
        })
        .collect();
    Offer { matches }
}

fn settle(candidates: Vec<Candidate>, first: Match) -> Match {
    let mut distinct: Vec<Candidate> = Vec::new();
    for c in candidates {
        if !distinct
            .iter()
            .any(|d| same_influences(&d.influences, &c.influences, SAME_WEIGHTS))
        {
            distinct.push(c);
        }
    }
    if distinct.len() > 1 {
        Match::Ambiguous(distinct)
    } else {
        first
    }
}

fn corners(s: &Surface, tri: &[u32; 3]) -> Option<[Vec3; 3]> {
    Some([
        *s.positions.get(tri[0] as usize)?,
        *s.positions.get(tri[1] as usize)?,
        *s.positions.get(tri[2] as usize)?,
    ])
}

pub fn influences_at(bind: &Bind, place: Place) -> Influences {
    match place {
        Place::Vertex(v) => bind.influences.get(v as usize).copied().unwrap_or_default(),
        Place::On { triangle, at } => {
            let Some(tri) = bind.reference.triangles.get(triangle as usize) else {
                return Influences::default();
            };
            let parts: Vec<(f32, &Influences)> = tri
                .iter()
                .zip(at)
                .filter_map(|(&v, f)| bind.influences.get(v as usize).map(|inf| (f, inf)))
                .collect();
            blend(&parts)
        }
    }
}

fn delta_at(bind: &Bind, dense: &[Vec3], place: Place) -> Vec3 {
    match place {
        Place::Vertex(v) => dense.get(v as usize).copied().unwrap_or(Vec3::ZERO),
        Place::On { triangle, at } => {
            let Some(tri) = bind.reference.triangles.get(triangle as usize) else {
                return Vec3::ZERO;
            };
            tri.iter().zip(at).fold(Vec3::ZERO, |acc, (&v, f)| {
                acc + dense.get(v as usize).copied().unwrap_or(Vec3::ZERO) * f
            })
        }
    }
}

pub fn closest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f32; 3] {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    let at = [1.0 - v - w, v, w];
    if at.iter().all(|x| x.is_finite()) {
        at
    } else {
        [1.0, 0.0, 0.0]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RepairError {
    Stale,
    Ambiguous(Vec<u32>),
    Far(Vec<u32>),
    Choice(u32),
    Invalid(BindError),
}

impl fmt::Display for RepairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RepairError::Stale => write!(f, "the offer is for another surface"),
            RepairError::Ambiguous(v) => {
                write!(f, "{} ambiguous vertices have no choice", v.len())
            }
            RepairError::Far(v) => write!(
                f,
                "{} vertices are farther than {} cm from the bound surface",
                v.len(),
                REACH * 100.0
            ),
            RepairError::Choice(v) => write!(f, "vertex {v}'s choice names no candidate"),
            RepairError::Invalid(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RepairError {}

pub fn repair(
    bind: &Bind,
    rig: &Rig,
    surface: &Surface,
    offer: &Offer,
    choices: &[(u32, usize)],
) -> Result<Bind, RepairError> {
    if offer.matches.len() != surface.positions.len() {
        return Err(RepairError::Stale);
    }
    let far = offer.far();
    if !far.is_empty() {
        return Err(RepairError::Far(far));
    }
    let mut places = Vec::with_capacity(offer.matches.len());
    let mut missing = Vec::new();
    for (i, m) in offer.matches.iter().enumerate() {
        let i = u32::try_from(i).map_err(|_| RepairError::Stale)?;
        let place = match m {
            Match::Same(v) => Some(Place::Vertex(*v)),
            Match::Between { triangle, at } => Some(Place::On {
                triangle: *triangle,
                at: *at,
            }),
            Match::Ambiguous(candidates) => match choices.iter().find(|(v, _)| *v == i) {
                Some((_, k)) => Some(candidates.get(*k).ok_or(RepairError::Choice(i))?.place),
                None => {
                    missing.push(i);
                    None
                }
            },
            Match::Far { .. } => None,
        };
        if let Some(place) = place {
            places.push(place);
        }
    }
    if !missing.is_empty() {
        return Err(RepairError::Ambiguous(missing));
    }
    let n_old = bind.reference.positions.len();
    let mut out = bind.clone();
    out.reference = surface.clone();
    out.topology = surface.topology();
    out.influences = places.iter().map(|&p| influences_at(bind, p)).collect();
    out.morphs = bind
        .morphs
        .iter()
        .map(|m| {
            let mut dense = vec![Vec3::ZERO; n_old];
            for &(v, d) in &m.deltas {
                if let Some(slot) = dense.get_mut(v as usize) {
                    *slot = d;
                }
            }
            let deltas = places
                .iter()
                .enumerate()
                .filter_map(|(i, &p)| {
                    let d = delta_at(bind, &dense, p);
                    let i = u32::try_from(i).ok()?;
                    (d.length() > 1e-9).then_some((i, d))
                })
                .collect();
            Morph {
                name: m.name.clone(),
                deltas,
                driver: m.driver,
            }
        })
        .collect();
    out.validate(rig).map_err(RepairError::Invalid)?;
    Ok(out)
}
