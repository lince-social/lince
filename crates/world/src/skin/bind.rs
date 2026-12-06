//! The bind: a reference surface bound to one rig revision and one topology revision, with at
//! most four influences per vertex, corrective morphs and rigid attachments.
//!
//! Influences are validated (joint indices, finite nonnegative weights summing to one, no joint
//! twice, at most [`MAX_INFLUENCES`]) before a bind is used. Weight edits keep every vertex
//! normalised. Deformation is linear blend skinning after the morphs; a bind that is not current
//! for the rig and surface it is given refuses ([`Refused`]).

use std::fmt;

use super::Revision;
use super::rig::{Pose, Rig, RigError, Xform, valid_name};
use crate::math::Vec3;

/// Influences per vertex (the admitted count, as glTF's `JOINTS_0`/`WEIGHTS_0`).
pub const MAX_INFLUENCES: usize = 4;
pub const MAX_VERTICES: usize = 1 << 20;
pub const MAX_TRIANGLES: usize = 1 << 21;
pub const MAX_MORPHS: usize = 64;
pub const MAX_ATTACHMENTS: usize = 64;
/// How far a vertex's weights may sum from one.
pub const WEIGHT_TOLERANCE: f32 = 1e-4;

/// One joint's share of a vertex.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Influence {
    pub joint: u16,
    pub weight: f32,
}

/// A vertex's influences; unused slots have weight zero (and joint zero).
pub type Influences = [Influence; MAX_INFLUENCES];

/// A triangle surface: positions in the rig's space and triangles by vertex index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl Surface {
    /// The topology revision: the vertex count and the triangles, not the positions. Moving a
    /// vertex keeps it; adding, removing or reordering vertices changes it.
    pub fn topology(&self) -> Revision {
        let mut bytes = Vec::with_capacity(8 + self.triangles.len() * 12);
        bytes.extend_from_slice(&(self.positions.len() as u64).to_le_bytes());
        for t in &self.triangles {
            for i in t {
                bytes.extend_from_slice(&i.to_le_bytes());
            }
        }
        Revision::of(&bytes)
    }

    /// Counts within bounds, every index a vertex, every position finite.
    pub fn validate(&self) -> Result<(), BindError> {
        if self.positions.len() > MAX_VERTICES || self.triangles.len() > MAX_TRIANGLES {
            return Err(BindError::Counts("too many vertices or triangles"));
        }
        if let Some(i) = self.positions.iter().position(|p| !p.is_finite()) {
            return Err(BindError::Position(i));
        }
        let n = self.positions.len();
        if let Some(t) = self
            .triangles
            .iter()
            .position(|t| t.iter().any(|&i| i as usize >= n))
        {
            return Err(BindError::Triangle(t));
        }
        Ok(())
    }
}

/// What drives a corrective morph: a joint's bend about an axis, full at `full_at` degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Driver {
    pub joint: u16,
    pub axis: Vec3,
    pub full_at: f32,
}

impl Driver {
    /// The morph's weight under `pose`: 0 to 1.
    pub fn weight(&self, pose: &Pose) -> f32 {
        let bend = pose.bend(usize::from(self.joint), self.axis);
        let w = bend / self.full_at;
        if w.is_finite() {
            w.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// A morph target: sparse offsets of the reference surface, by ascending vertex; a corrective
/// one is driven by a joint.
#[derive(Clone, Debug, PartialEq)]
pub struct Morph {
    pub name: String,
    pub deltas: Vec<(u32, Vec3)>,
    pub driver: Option<Driver>,
}

/// A rigid attachment: a frame carried by one joint (its offset in the joint's frame), with the
/// radius of what it carries for bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub joint: u16,
    pub offset: Xform,
    pub radius: f32,
}

/// Why a bind or surface cannot be used.
#[derive(Clone, Debug, PartialEq)]
pub enum BindError {
    Rig(RigError),
    Counts(&'static str),
    Position(usize),
    Triangle(usize),
    InverseBind,
    Joint {
        vertex: usize,
        joint: u16,
    },
    Weight {
        vertex: usize,
    },
    Sum {
        vertex: usize,
        sum: f32,
    },
    Repeated {
        vertex: usize,
        joint: u16,
    },
    Morph {
        morph: usize,
        why: &'static str,
    },
    Attachment {
        attachment: usize,
        why: &'static str,
    },
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BindError::Rig(e) => write!(f, "{e}"),
            BindError::Counts(why) => write!(f, "{why}"),
            BindError::Position(i) => write!(f, "vertex {i} is not finite"),
            BindError::Triangle(t) => write!(f, "triangle {t} names a missing vertex"),
            BindError::InverseBind => write!(
                f,
                "the bind frames must be one finite unit frame per joint of the rig"
            ),
            BindError::Joint { vertex, joint } => {
                write!(
                    f,
                    "vertex {vertex} names joint {joint}, which the rig lacks"
                )
            }
            BindError::Weight { vertex } => {
                write!(f, "vertex {vertex} has a negative or non-finite weight")
            }
            BindError::Sum { vertex, sum } => {
                write!(f, "vertex {vertex}'s weights sum to {sum}, not one")
            }
            BindError::Repeated { vertex, joint } => {
                write!(f, "vertex {vertex} names joint {joint} twice")
            }
            BindError::Morph { morph, why } => write!(f, "morph {morph}: {why}"),
            BindError::Attachment { attachment, why } => {
                write!(f, "attachment {attachment}: {why}")
            }
        }
    }
}

impl std::error::Error for BindError {}

/// Why a bind refused to deform.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    Invalid(BindError),
    /// Bound to another rig revision.
    Rig {
        bound: Revision,
        now: Revision,
    },
    /// Bound to another topology.
    Topology {
        bound: Revision,
        now: Revision,
    },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Invalid(e) => write!(f, "{e}"),
            Refused::Rig { bound, now } => {
                write!(f, "bound to rig {bound}, the rig is now {now}")
            }
            Refused::Topology { bound, now } => {
                write!(f, "bound to topology {bound}, the surface is now {now}")
            }
        }
    }
}

/// The surface deformed under a pose.
#[derive(Clone, Debug, PartialEq)]
pub struct Deformed {
    pub positions: Vec<Vec3>,
    /// Every joint's frame under the pose.
    pub joints: Vec<Xform>,
    /// Every attachment's frame under the pose.
    pub attachments: Vec<Xform>,
    /// Every morph's weight as applied.
    pub morph_weights: Vec<f32>,
}

impl Deformed {
    /// How far each vertex moved from `rest`: the vertices that moved more than `min`, the
    /// farthest one and its distance.
    pub fn moved(&self, rest: &[Vec3], min: f32) -> (usize, Option<usize>, f32) {
        let mut count = 0;
        let mut most = (None, 0.0f32);
        for (i, (p, r)) in self.positions.iter().zip(rest).enumerate() {
            let d = (*p - *r).length();
            if d > min {
                count += 1;
            }
            if d > most.1 {
                most = (Some(i), d);
            }
        }
        (count, most.0, most.1)
    }
}

/// The deformation bind.
#[derive(Clone, Debug, PartialEq)]
pub struct Bind {
    /// The rig revision it was bound to.
    pub rig: Revision,
    /// The topology revision of `reference`.
    pub topology: Revision,
    /// The surface as it was bound: what correspondence after a topology change starts from.
    pub reference: Surface,
    /// Per joint, the inverse of its rest frame at bind time.
    pub inverse_bind: Vec<Xform>,
    pub influences: Vec<Influences>,
    pub morphs: Vec<Morph>,
    pub attachments: Vec<Attachment>,
}

/// The influences sorted by weight, heaviest first, with empty slots cleared.
pub fn canonical(mut inf: Influences) -> Influences {
    for x in &mut inf {
        if x.weight <= 0.0 {
            *x = Influence::default();
        }
    }
    inf.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.joint.cmp(&b.joint))
    });
    inf
}

/// One joint's whole weight.
pub fn one(joint: u16) -> Influences {
    let mut inf = Influences::default();
    inf[0] = Influence { joint, weight: 1.0 };
    inf
}

/// Two joints sharing a vertex.
pub fn two(a: u16, wa: f32, b: u16, wb: f32) -> Influences {
    let mut inf = Influences::default();
    inf[0] = Influence {
        joint: a,
        weight: wa,
    };
    inf[1] = Influence {
        joint: b,
        weight: wb,
    };
    canonical(inf)
}

/// The weight of `joint` in `inf`.
pub fn weight_of(inf: &Influences, joint: u16) -> f32 {
    inf.iter()
        .filter(|x| x.joint == joint && x.weight > 0.0)
        .map(|x| x.weight)
        .sum()
}

/// A blend of several vertices' influences (fractions summing to one): the four heaviest
/// joints, normalised.
pub fn blend(parts: &[(f32, &Influences)]) -> Influences {
    let mut acc: Vec<(u16, f32)> = Vec::new();
    for (f, inf) in parts {
        for x in inf.iter().filter(|x| x.weight > 0.0) {
            let add = f * x.weight;
            match acc.iter_mut().find(|(j, _)| *j == x.joint) {
                Some(e) => e.1 += add,
                None => acc.push((x.joint, add)),
            }
        }
    }
    acc.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    acc.truncate(MAX_INFLUENCES);
    let total: f32 = acc.iter().map(|e| e.1.max(0.0)).sum();
    let mut out = Influences::default();
    if total > 0.0 {
        for (slot, (joint, w)) in out.iter_mut().zip(acc) {
            *slot = Influence {
                joint,
                weight: w.max(0.0) / total,
            };
        }
    }
    canonical(out)
}

/// Whether two vertices' influences agree within `tolerance` per joint.
pub fn same_influences(a: &Influences, b: &Influences, tolerance: f32) -> bool {
    a.iter()
        .chain(b.iter())
        .filter(|x| x.weight > 0.0)
        .all(|x| (weight_of(a, x.joint) - weight_of(b, x.joint)).abs() <= tolerance)
}

impl Bind {
    /// `surface` bound to `rig` at rest with `influences`, without morphs or attachments.
    pub fn new(
        rig: &Rig,
        surface: &Surface,
        influences: Vec<Influences>,
    ) -> Result<Bind, BindError> {
        rig.validate().map_err(BindError::Rig)?;
        let bind = Bind {
            rig: rig.revision(),
            topology: surface.topology(),
            reference: surface.clone(),
            inverse_bind: rig.rest_world().iter().map(Xform::inverse).collect(),
            influences: influences.into_iter().map(canonical).collect(),
            morphs: Vec::new(),
            attachments: Vec::new(),
        };
        bind.validate(rig)?;
        Ok(bind)
    }

    /// The bind's revision: of its text form.
    pub fn revision(&self) -> Revision {
        Revision::of(super::text::bind(self).as_bytes())
    }

    /// Every rule a bind keeps against `rig` (its revision is checked by
    /// [`super::topology::check`], not here).
    pub fn validate(&self, rig: &Rig) -> Result<(), BindError> {
        rig.validate().map_err(BindError::Rig)?;
        self.reference.validate()?;
        if self.topology != self.reference.topology() {
            return Err(BindError::Counts(
                "the bind's topology revision is not its reference surface's",
            ));
        }
        let n = self.reference.positions.len();
        if self.influences.len() != n {
            return Err(BindError::Counts("one set of influences per vertex"));
        }
        if self.inverse_bind.len() != rig.len()
            || self
                .inverse_bind
                .iter()
                .any(|x| !x.is_finite() || !x.is_unit())
        {
            return Err(BindError::InverseBind);
        }
        for (vertex, inf) in self.influences.iter().enumerate() {
            let mut sum = 0.0f32;
            for (k, x) in inf.iter().enumerate() {
                if !x.weight.is_finite() || x.weight < 0.0 {
                    return Err(BindError::Weight { vertex });
                }
                if x.weight == 0.0 {
                    continue;
                }
                if usize::from(x.joint) >= rig.len() {
                    return Err(BindError::Joint {
                        vertex,
                        joint: x.joint,
                    });
                }
                if inf[..k]
                    .iter()
                    .any(|o| o.weight > 0.0 && o.joint == x.joint)
                {
                    return Err(BindError::Repeated {
                        vertex,
                        joint: x.joint,
                    });
                }
                sum += x.weight;
            }
            if (sum - 1.0).abs() > WEIGHT_TOLERANCE {
                return Err(BindError::Sum { vertex, sum });
            }
        }
        if self.morphs.len() > MAX_MORPHS {
            return Err(BindError::Counts("too many morphs"));
        }
        for (morph, m) in self.morphs.iter().enumerate() {
            let bad = |why: &'static str| -> Result<(), BindError> {
                Err(BindError::Morph { morph, why })
            };
            if !valid_name(&m.name) || self.morphs[..morph].iter().any(|o| o.name == m.name) {
                return bad("needs a name of its own");
            }
            if m.deltas.len() > n {
                return bad("more offsets than vertices");
            }
            if m.deltas.windows(2).any(|w| w[0].0 >= w[1].0) {
                return bad("offsets must be in ascending vertex order");
            }
            if m.deltas
                .iter()
                .any(|(i, d)| *i as usize >= n || !d.is_finite())
            {
                return bad("an offset names a missing vertex or is not finite");
            }
            if let Some(d) = &m.driver
                && (usize::from(d.joint) >= rig.len()
                    || !d.axis.is_finite()
                    || d.axis.length() <= 0.0
                    || !d.full_at.is_finite()
                    || d.full_at == 0.0)
            {
                return bad("its driver needs a joint of the rig, an axis and a nonzero angle");
            }
        }
        if self.attachments.len() > MAX_ATTACHMENTS {
            return Err(BindError::Counts("too many attachments"));
        }
        for (attachment, a) in self.attachments.iter().enumerate() {
            let bad = |why: &'static str| -> Result<(), BindError> {
                Err(BindError::Attachment { attachment, why })
            };
            if !valid_name(&a.name)
                || self.attachments[..attachment]
                    .iter()
                    .any(|o| o.name == a.name)
            {
                return bad("needs a name of its own");
            }
            if usize::from(a.joint) >= rig.len() {
                return bad("names a joint the rig lacks");
            }
            if !a.offset.is_finite()
                || !a.offset.is_unit()
                || !a.radius.is_finite()
                || a.radius < 0.0
            {
                return bad("needs a finite unit frame and a nonnegative radius");
            }
        }
        Ok(())
    }

    /// The bind taken again from an edited rig with the same joints: the weights, morphs and
    /// attachments stay, the bind frames are the edited rig's rest frames. Only on request.
    pub fn rebound(&self, rig: &Rig) -> Result<Bind, BindError> {
        rig.validate().map_err(BindError::Rig)?;
        if rig.len() != self.inverse_bind.len() {
            return Err(BindError::Counts(
                "the edited rig has another number of joints: a joint map is needed",
            ));
        }
        let mut bind = self.clone();
        bind.rig = rig.revision();
        bind.inverse_bind = rig.rest_world().iter().map(Xform::inverse).collect();
        bind.validate(rig)?;
        Ok(bind)
    }

    /// Sets `joint`'s weight on every vertex of `region` to `weight` (0 to 1). The vertex's other
    /// influences are scaled so its weights still sum to one; with no other influence the rest
    /// goes to the joint's parent (a root joint keeps the whole weight). When `joint` is new to a
    /// vertex with four influences, it takes the lightest one's slot. Returns how many vertices
    /// changed.
    pub fn set_weight(
        &mut self,
        rig: &Rig,
        region: &[u32],
        joint: u16,
        weight: f32,
    ) -> Result<usize, BindError> {
        if usize::from(joint) >= rig.len() {
            return Err(BindError::Joint {
                vertex: region.first().map_or(0, |&v| v as usize),
                joint,
            });
        }
        if !weight.is_finite() {
            return Err(BindError::Weight {
                vertex: region.first().map_or(0, |&v| v as usize),
            });
        }
        let w = weight.clamp(0.0, 1.0);
        let parent = rig.joints.get(usize::from(joint)).and_then(|j| j.parent);
        let mut changed = 0;
        for &v in region {
            let Some(inf) = self.influences.get_mut(v as usize) else {
                continue;
            };
            let before = *inf;
            let slot = inf
                .iter()
                .position(|x| x.joint == joint && x.weight > 0.0)
                .or_else(|| {
                    inf.iter()
                        .enumerate()
                        .min_by(|a, b| a.1.weight.total_cmp(&b.1.weight))
                        .map(|(k, _)| k)
                })
                .unwrap_or(0);
            let others: f32 = inf
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != slot)
                .map(|(_, x)| x.weight)
                .sum();
            if others > 0.0 {
                let scale = (1.0 - w) / others;
                for (k, x) in inf.iter_mut().enumerate() {
                    if k != slot {
                        x.weight *= scale;
                    }
                }
                inf[slot] = Influence { joint, weight: w };
            } else if let Some(p) = parent
                && w < 1.0
            {
                inf[slot] = Influence { joint, weight: w };
                let free = (0..MAX_INFLUENCES).find(|&k| k != slot).unwrap_or(0);
                inf[free] = Influence {
                    joint: p,
                    weight: 1.0 - w,
                };
            } else {
                inf[slot] = Influence { joint, weight: 1.0 };
            }
            *inf = canonical(*inf);
            if *inf != before {
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Every morph's weight under `pose`: a driven morph's driver weight times its gain, an
    /// undriven one's gain (0 to 1; a missing gain is 1 for a driven morph and 0 otherwise).
    pub fn morph_weights(&self, pose: &Pose, gains: &[f32]) -> Vec<f32> {
        self.morphs
            .iter()
            .enumerate()
            .map(|(k, m)| {
                let gain =
                    gains
                        .get(k)
                        .copied()
                        .unwrap_or(if m.driver.is_some() { 1.0 } else { 0.0 });
                let gain = if gain.is_finite() {
                    gain.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                m.driver.map_or(gain, |d| d.weight(pose) * gain)
            })
            .collect()
    }

    /// Whether the bind is current for `rig` and `surface`: valid, of the rig's revision and
    /// of the surface's topology.
    pub fn usable(&self, rig: &Rig, surface: &Surface) -> Result<(), Refused> {
        let now = rig.revision();
        if self.rig != now {
            return Err(Refused::Rig {
                bound: self.rig,
                now,
            });
        }
        self.validate(rig).map_err(Refused::Invalid)?;
        surface.validate().map_err(Refused::Invalid)?;
        let now = surface.topology();
        if self.topology != now || surface.positions.len() != self.influences.len() {
            return Err(Refused::Topology {
                bound: self.topology,
                now,
            });
        }
        Ok(())
    }

    /// `surface` deformed under `pose`: the morphs at their weights, then linear blend skinning
    /// (each vertex's weights divided by their sum, so it stays inside its joints' spheres).
    /// Refuses unless the bind is current for `rig` and `surface`.
    pub fn deform(
        &self,
        rig: &Rig,
        surface: &Surface,
        pose: &Pose,
        gains: &[f32],
    ) -> Result<Deformed, Refused> {
        self.usable(rig, surface)?;
        let joints = rig.world(pose);
        let palette: Vec<Xform> = joints
            .iter()
            .zip(&self.inverse_bind)
            .map(|(w, ib)| w.compose(ib))
            .collect();
        let morph_weights = self.morph_weights(pose, gains);
        let rest = self.morphed(surface, &morph_weights);
        let positions = rest
            .iter()
            .zip(&self.influences)
            .map(|(p, inf)| skin_one(&palette, *p, inf))
            .collect();
        let attachments = self
            .attachments
            .iter()
            .map(|a| {
                joints
                    .get(usize::from(a.joint))
                    .map_or(a.offset, |j| j.compose(&a.offset))
            })
            .collect();
        Ok(Deformed {
            positions,
            joints,
            attachments,
            morph_weights,
        })
    }

    /// The surface's positions with the morphs applied at `weights`.
    pub fn morphed(&self, surface: &Surface, weights: &[f32]) -> Vec<Vec3> {
        let mut rest = surface.positions.clone();
        for (m, &mw) in self.morphs.iter().zip(weights) {
            if mw <= 0.0 {
                continue;
            }
            for &(i, d) in &m.deltas {
                if let Some(p) = rest.get_mut(i as usize) {
                    *p += d * mw;
                }
            }
        }
        rest
    }

    /// Influences held (nonzero weights) over all vertices.
    pub fn influence_count(&self) -> usize {
        self.influences
            .iter()
            .map(|inf| inf.iter().filter(|x| x.weight > 0.0).count())
            .sum()
    }
}

/// One vertex skinned by `palette` (each joint's posed frame after its inverse bind frame).
fn skin_one(palette: &[Xform], p: Vec3, inf: &Influences) -> Vec3 {
    let total: f32 = inf.iter().map(|x| x.weight.max(0.0)).sum();
    if total <= 0.0 {
        return p;
    }
    let mut out = Vec3::ZERO;
    for x in inf {
        if x.weight > 0.0
            && let Some(m) = palette.get(usize::from(x.joint))
        {
            out += m.apply(p) * (x.weight / total);
        }
    }
    out
}
