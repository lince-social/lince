//! A bind against the rig and surface it is asked to deform, and the explicit repair after a
//! topology change.
//!
//! [`check`] says whether the bind is current. After a topology change it offers a
//! correspondence from every new vertex to the bound reference surface ([`Offer`]): the same
//! vertex, a place between old vertices (their influences blended), several equally near places
//! whose influences differ (ambiguous: a person chooses), or nothing within [`REACH`]. The offer
//! is only an offer: [`repair`] carries the bind over when a person accepts it, and refuses while
//! a vertex is ambiguous without a choice or out of reach. Nothing here remaps on its own.

use std::fmt;

use super::Revision;
use super::bind::{Bind, BindError, Influences, Morph, Surface, blend, same_influences};
use super::rig::Rig;
use crate::math::Vec3;

/// Positions closer than this (metres) are the same place.
pub const TOLERANCE: f32 = 1e-5;
/// Farther than this (metres) from the bound surface, no correspondence is offered.
pub const REACH: f32 = 0.05;
/// Influences that differ by less than this per joint are the same.
const SAME_WEIGHTS: f32 = 1e-3;

/// Where on the bound reference surface a new vertex corresponds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// An old vertex.
    Vertex(u32),
    /// A point of an old triangle, by barycentric coordinates.
    On { triangle: u32, at: [f32; 3] },
}

/// One equally near place an ambiguous vertex could take, with the influences there.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub place: Place,
    pub influences: Influences,
}

/// What the offer says of one new vertex.
#[derive(Clone, Debug, PartialEq)]
pub enum Match {
    /// It is this old vertex.
    Same(u32),
    /// It lies on the bound surface between old vertices.
    Between { triangle: u32, at: [f32; 3] },
    /// Equally near places whose influences differ: a person chooses one.
    Ambiguous(Vec<Candidate>),
    /// Farther than [`REACH`] from the bound surface.
    Far { distance: f32 },
}

/// The correspondence offered after a topology change, one match per new vertex.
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

    /// The ambiguous new vertices.
    pub fn ambiguous(&self) -> Vec<u32> {
        self.indices(|m| matches!(m, Match::Ambiguous(_)))
    }

    /// The new vertices out of reach.
    pub fn far(&self) -> Vec<u32> {
        self.indices(|m| matches!(m, Match::Far { .. }))
    }

    /// Whether [`repair`] can accept it without a choice.
    pub fn complete(&self) -> bool {
        self.ambiguous().is_empty() && self.far().is_empty()
    }

    /// Whether every new vertex is an old one: a reorder.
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

/// The bind's state for a rig and a surface.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Current,
    /// It breaks a rule.
    Invalid(BindError),
    /// The rig changed; [`Bind::rebound`] is offered.
    StaleRig {
        bound: Revision,
        now: Revision,
    },
    /// The topology changed; the correspondence is offered.
    StaleTopology {
        bound: Revision,
        now: Revision,
        offer: Offer,
    },
}

/// The bind's state for `rig` and `surface`.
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

/// The correspondence from every vertex of `surface` to the bind's reference surface. Brute
/// force over the reference's vertices and triangles (fine for a fixture; a BVH is the next
/// step for large surfaces).
pub fn correspond(bind: &Bind, surface: &Surface) -> Offer {
    let old = &bind.reference;
    let matches = surface
        .positions
        .iter()
        .map(|&p| {
            // The same place as one or more old vertices.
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
            // The nearest places on old triangles.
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

/// `first` when every candidate has the same influences; otherwise the distinct candidates.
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

/// The influences of the bind at a place of its reference surface.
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

/// A morph's offset at a place of the reference surface, from its dense offsets.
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

/// The barycentric coordinates of the point of triangle `a b c` closest to `p` (Ericson,
/// Real-Time Collision Detection, 5.1.5). A degenerate triangle gives its first corner.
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

/// Why a repair was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum RepairError {
    /// The offer is for another surface.
    Stale,
    /// These new vertices are ambiguous and have no choice.
    Ambiguous(Vec<u32>),
    /// These new vertices are out of reach.
    Far(Vec<u32>),
    /// A choice names a candidate the vertex lacks.
    Choice(u32),
    /// The carried bind breaks a rule.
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

/// The bind carried to `surface` through `offer`, as a person accepted it: `choices` gives, for
/// each ambiguous new vertex, the index of its chosen candidate. Influences and morph offsets
/// are copied from the same vertex or blended at the place; the bind frames, the rig revision
/// and the attachments stay. The result is validated against `rig`.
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
