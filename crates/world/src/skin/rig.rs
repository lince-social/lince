//! The rig: joints in parent order, each with a rest frame relative to its parent; a pose turns
//! joints about their own origins; forward kinematics gives every joint's frame in the rig's
//! space. Joint limits, couplings and inverse kinematics belong to stage 037.

use std::fmt;

use super::Revision;
use crate::math::{Mat4, Quat, Vec3};

/// The most joints a rig holds (joint indices fit one byte on the GPU).
pub const MAX_JOINTS: usize = 256;
/// The longest joint, morph or attachment name, in bytes.
pub const MAX_NAME: usize = 64;
/// How far a stored rotation's length may be from one.
const UNIT: f32 = 1e-4;

/// A rigid frame: a rotation, then a translation. No scale, so a sphere keeps its radius.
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

    /// A frame moved to `translation`, not turned.
    pub const fn at(translation: Vec3) -> Xform {
        Xform {
            translation,
            rotation: Quat::IDENTITY,
        }
    }

    /// `p` taken from this frame to its parent's.
    #[inline]
    pub fn apply(&self, p: Vec3) -> Vec3 {
        self.rotation.rotate(p) + self.translation
    }

    /// `self ∘ child`: the child's frame expressed in this frame's parent.
    pub fn compose(&self, child: &Xform) -> Xform {
        Xform {
            translation: self.apply(child.translation),
            rotation: (self.rotation * child.rotation).normalize(),
        }
    }

    /// The frame that undoes this one.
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

    /// Whether its rotation is a unit quaternion.
    pub fn is_unit(&self) -> bool {
        (self.rotation.length() - 1.0).abs() <= UNIT
    }

    /// The column-major matrix WGSL's `mat4x4<f32>` reads.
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

/// One joint: its name, its parent (an earlier joint) and its rest frame in the parent's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<u16>,
    pub rest: Xform,
}

/// Why a rig cannot be used.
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

/// Whether `s` is a name a rig, a morph or an attachment may use.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The authored structure: joints in parent order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rig {
    pub joints: Vec<Joint>,
}

impl Rig {
    /// Every joint named once, every parent earlier, every rest frame finite and unit.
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

    /// The index of the joint named `name`.
    pub fn find(&self, name: &str) -> Option<u16> {
        self.joints
            .iter()
            .position(|j| j.name == name)
            .and_then(|i| u16::try_from(i).ok())
    }

    /// The rig's revision: of its text form.
    pub fn revision(&self) -> Revision {
        Revision::of(super::text::rig(self).as_bytes())
    }

    /// Every joint's frame in the rig's space at rest.
    pub fn rest_world(&self) -> Vec<Xform> {
        self.world(&Pose::rest(self.joints.len()))
    }

    /// Every joint's frame in the rig's space under `pose`: its rest frame turned by the pose's
    /// rotation for it, after its parent's frame. A pose shorter than the rig leaves the rest
    /// joints at rest.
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

/// A pose: each joint's rotation about its own origin, in its rest frame. Runtime state: it
/// never rewrites the rig or the bind.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub rotations: Vec<Quat>,
}

impl Pose {
    /// Every joint at rest.
    pub fn rest(joints: usize) -> Pose {
        Pose {
            rotations: vec![Quat::IDENTITY; joints],
        }
    }

    /// Joint `joint` turned `degrees` about `axis` of its rest frame (replacing its rotation).
    pub fn set_bend(&mut self, joint: usize, axis: Vec3, degrees: f32) {
        if let Some(r) = self.rotations.get_mut(joint) {
            *r = Quat::from_axis_angle(axis, degrees.to_radians());
        }
    }

    /// The signed angle in degrees, −180 to 180, by which joint `joint` turns about `axis` (the
    /// twist part of its rotation about that axis).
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
