use std::fmt;

use super::Revision;
use crate::math::{Mat4, Quat, Vec3};

pub const MAX_JOINTS: usize = 256;
pub const MAX_NAME: usize = 64;
const UNIT: f32 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Default for Xform {
    fn default() -> Self {
        Xform::IDENTITY
    }
}

impl Xform {
    pub const IDENTITY: Xform = Xform {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };

    pub const fn at(translation: Vec3) -> Xform {
        Xform {
            translation,
            rotation: Quat::IDENTITY,
        }
    }

    #[inline]
    pub fn apply(&self, p: Vec3) -> Vec3 {
        self.rotation.rotate(p) + self.translation
    }

    pub fn compose(&self, child: &Xform) -> Xform {
        Xform {
            translation: self.apply(child.translation),
            rotation: (self.rotation * child.rotation).normalize(),
        }
    }

    pub fn inverse(&self) -> Xform {
        let r = self.rotation.conjugate();
        Xform {
            translation: -r.rotate(self.translation),
            rotation: r,
        }
    }

    pub fn is_finite(&self) -> bool {
        self.translation.is_finite() && self.rotation.to_array().iter().all(|v| v.is_finite())
    }

    pub fn is_unit(&self) -> bool {
        (self.rotation.length() - 1.0).abs() <= UNIT
    }

    pub fn to_mat4(&self) -> Mat4 {
        let [c0, c1, c2] = self.rotation.to_basis();
        let t = self.translation;
        [
            [c0.x, c0.y, c0.z, 0.0],
            [c1.x, c1.y, c1.z, 0.0],
            [c2.x, c2.y, c2.z, 0.0],
            [t.x, t.y, t.z, 1.0],
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<u16>,
    pub rest: Xform,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RigError {
    Empty,
    TooMany(usize),
    Name(usize),
    Duplicate(usize),
    Parent(usize),
    Transform(usize),
}

impl fmt::Display for RigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RigError::Empty => write!(f, "a rig needs at least one joint"),
            RigError::TooMany(n) => write!(f, "a rig holds at most {MAX_JOINTS} joints, not {n}"),
            RigError::Name(j) => write!(
                f,
                "joint {j} needs a name of 1 to {MAX_NAME} letters, digits, '-' or '_'"
            ),
            RigError::Duplicate(j) => write!(f, "joint {j}'s name is used by an earlier joint"),
            RigError::Parent(j) => write!(f, "joint {j}'s parent must be an earlier joint"),
            RigError::Transform(j) => write!(
                f,
                "joint {j}'s rest frame must be finite with a unit rotation"
            ),
        }
    }
}

impl std::error::Error for RigError {}

pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rig {
    pub joints: Vec<Joint>,
}

impl Rig {
    pub fn validate(&self) -> Result<(), RigError> {
        if self.joints.is_empty() {
            return Err(RigError::Empty);
        }
        if self.joints.len() > MAX_JOINTS {
            return Err(RigError::TooMany(self.joints.len()));
        }
        for (j, joint) in self.joints.iter().enumerate() {
            if !valid_name(&joint.name) {
                return Err(RigError::Name(j));
            }
            if self.joints[..j].iter().any(|o| o.name == joint.name) {
                return Err(RigError::Duplicate(j));
            }
            if joint.parent.is_some_and(|p| usize::from(p) >= j) {
                return Err(RigError::Parent(j));
            }
            if !joint.rest.is_finite() || !joint.rest.is_unit() {
                return Err(RigError::Transform(j));
            }
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.joints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    pub fn find(&self, name: &str) -> Option<u16> {
        self.joints
            .iter()
            .position(|j| j.name == name)
            .and_then(|i| u16::try_from(i).ok())
    }

    pub fn revision(&self) -> Revision {
        Revision::of(super::text::rig(self).as_bytes())
    }

    pub fn rest_world(&self) -> Vec<Xform> {
        self.world(&Pose::rest(self.joints.len()))
    }

    pub fn world(&self, pose: &Pose) -> Vec<Xform> {
        let mut out: Vec<Xform> = Vec::with_capacity(self.joints.len());
        for (j, joint) in self.joints.iter().enumerate() {
            let turn = pose.rotations.get(j).copied().unwrap_or(Quat::IDENTITY);
            let local = Xform {
                translation: joint.rest.translation,
                rotation: (joint.rest.rotation * turn).normalize(),
            };
            let world = match joint.parent.and_then(|p| out.get(usize::from(p))) {
                Some(parent) => parent.compose(&local),
                None => local,
            };
            out.push(world);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub rotations: Vec<Quat>,
}

impl Pose {
    pub fn rest(joints: usize) -> Pose {
        Pose {
            rotations: vec![Quat::IDENTITY; joints],
        }
    }

    pub fn set_bend(&mut self, joint: usize, axis: Vec3, degrees: f32) {
        if let Some(r) = self.rotations.get_mut(joint) {
            *r = Quat::from_axis_angle(axis, degrees.to_radians());
        }
    }

    pub fn bend(&self, joint: usize, axis: Vec3) -> f32 {
        let Some(q) = self.rotations.get(joint) else {
            return 0.0;
        };
        let along = Vec3::new(q.x, q.y, q.z).dot(axis.normalize_or_zero());
        let (s, c) = if q.w < 0.0 {
            (-along, -q.w)
        } else {
            (along, q.w)
        };
        (2.0 * s.atan2(c)).to_degrees()
    }
}
