//! Frames (M3.R1–R4): a forest of frames, each with a parent, a unit given as exact metres per
//! unit, a rigid pose to its parent (a cell and an offset as in `lince_scene::WorldPos`, and an
//! `f64` quaternion) and a reach, the radius around its origin where its unit governs.
//!
//! A unit is authored as an exact decimal and kept beside its binary value, rounded once
//! (M3.R3). Relative poses are evaluated through the nearest common ancestor over at most
//! [`MAX_LEVELS`] levels (M3.R4); a request past that budget reports the limit instead of
//! answering. No consumer converts to one absolute origin (M3.R6): every relation is a
//! similarity (rotation, scale and translation) from one frame's units into another's.
//!
//! **The error budget** (M3.R4, D03.2, stage 007): each level of a relative pose rounds its
//! offset once and renormalises its quaternion. [`Frames::budget`] states what a point carried
//! through a path may be off by, in the measuring frame's units: [`LEVEL_ULPS`] units in the last
//! place, per level, of the magnitudes that level carries (the point there, the level's offset,
//! and the point's distance from either end's origin).

use crate::math::{DVec3, Quat};
use lince_scene::WorldPos;
use std::collections::HashMap;
use std::ops::Mul;

/// Levels a relative pose may climb and descend through its nearest common ancestor (M3.R4).
pub const MAX_LEVELS: usize = 16;

/// Units in the last place each level of a relative pose may add to a point it carries, of
/// the magnitudes it carries there: one for its offset, the rest for turning by a renormalised
/// quaternion and scaling (M3.R4, D03.2).
pub const LEVEL_ULPS: f64 = 8.0;

/// An exact decimal, `digits × 10^exp10`: a unit as a person typed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decimal {
    pub digits: i64,
    pub exp10: i32,
}

/// `10^k` for `0 ≤ k ≤ 22`, exact in `f64` (every power up to 10²² is representable).
fn pow10(k: i32) -> f64 {
    let mut p = 1.0f64;
    for _ in 0..k.clamp(0, 22) {
        p *= 10.0;
    }
    p
}

impl Decimal {
    pub const fn new(digits: i64, exp10: i32) -> Decimal {
        Decimal { digits, exp10 }
    }

    /// The nearest `f64`, rounded once: the digits and the power of ten are exact, so one
    /// multiplication or one division rounds (for `|exp10| ≤ 22` and digits below 2⁵³).
    pub fn to_f64(self) -> f64 {
        let d = self.digits as f64;
        if self.exp10 >= 0 {
            d * pow10(self.exp10)
        } else {
            d / pow10(-self.exp10)
        }
    }
}

/// A frame's unit: the authored decimal and its binary value in metres per unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub authored: Decimal,
    pub metres: f64,
}

impl Unit {
    pub fn new(authored: Decimal) -> Unit {
        Unit {
            authored,
            metres: authored.to_f64(),
        }
    }

    /// One metre per unit.
    pub fn metre() -> Unit {
        Unit::new(Decimal::new(1, 0))
    }
}

/// A rotation in double precision, a unit quaternion `x, y, z, w`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DQuat {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Default for DQuat {
    fn default() -> DQuat {
        DQuat::IDENTITY
    }
}

impl DQuat {
    pub const IDENTITY: DQuat = DQuat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// Rotation by `angle` radians about `axis`, in the sense of [`Quat::from_axis_angle`].
    pub fn from_axis_angle(axis: DVec3, angle: f64) -> DQuat {
        let a = axis.normalize_or_zero();
        let (s, c) = (angle * 0.5).sin_cos();
        DQuat {
            x: a.x * s,
            y: a.y * s,
            z: a.z * s,
            w: c,
        }
    }

    /// The rotation whose matrix has these orthonormal columns (`c0 × c1 = c2` by the formula),
    /// as [`Quat::from_basis`] in double precision.
    pub fn from_basis(c0: DVec3, c1: DVec3, c2: DVec3) -> DQuat {
        let (m00, m11, m22) = (c0.x, c1.y, c2.z);
        let trace = m00 + m11 + m22;
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            DQuat {
                w: 0.25 * s,
                x: (c1.z - c2.y) / s,
                y: (c2.x - c0.z) / s,
                z: (c0.y - c1.x) / s,
            }
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            DQuat {
                w: (c1.z - c2.y) / s,
                x: 0.25 * s,
                y: (c1.x + c0.y) / s,
                z: (c2.x + c0.z) / s,
            }
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            DQuat {
                w: (c2.x - c0.z) / s,
                x: (c1.x + c0.y) / s,
                y: 0.25 * s,
                z: (c2.y + c1.z) / s,
            }
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            DQuat {
                w: (c0.y - c1.x) / s,
                x: (c2.x + c0.z) / s,
                y: (c2.y + c1.z) / s,
                z: 0.25 * s,
            }
        };
        q.normalize()
    }

    pub fn length(self) -> f64 {
        (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt()
    }

    /// The unit quaternion; identity for a zero or non-finite input.
    pub fn normalize(self) -> DQuat {
        let l = self.length();
        if l > 0.0 && l.is_finite() {
            DQuat {
                x: self.x / l,
                y: self.y / l,
                z: self.z / l,
                w: self.w / l,
            }
        } else {
            DQuat::IDENTITY
        }
    }

    pub fn conjugate(self) -> DQuat {
        DQuat {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    /// `v` rotated: `q v q*`.
    pub fn rotate(self, v: DVec3) -> DVec3 {
        let u = DVec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    /// The same rotation in single precision, for the GPU.
    pub fn as_quat(self) -> Quat {
        Quat::from_xyzw(self.x as f32, self.y as f32, self.z as f32, self.w as f32)
    }
}

impl Mul for DQuat {
    type Output = DQuat;
    /// Composition: `(a * b).rotate(v) == a.rotate(b.rotate(v))`.
    fn mul(self, b: DQuat) -> DQuat {
        let a = self;
        DQuat {
            w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
            x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        }
    }
}

/// A similarity from one frame's units into another's: `p ↦ trans + scale · rot(p)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rel {
    pub rot: DQuat,
    pub scale: f64,
    pub trans: DVec3,
}

impl Rel {
    pub const IDENTITY: Rel = Rel {
        rot: DQuat::IDENTITY,
        scale: 1.0,
        trans: DVec3::ZERO,
    };

    /// A point of the source frame in the target frame's units.
    #[inline]
    pub fn apply(&self, p: DVec3) -> DVec3 {
        self.trans + self.rot.rotate(p) * self.scale
    }

    /// A direction (or a difference of points) of the source frame in the target frame.
    #[inline]
    pub fn apply_vector(&self, v: DVec3) -> DVec3 {
        self.rot.rotate(v) * self.scale
    }

    /// `self` after `inner`: `x ↦ self.apply(inner.apply(x))`.
    pub fn compose(&self, inner: &Rel) -> Rel {
        Rel {
            rot: (self.rot * inner.rot).normalize(),
            scale: self.scale * inner.scale,
            trans: self.apply(inner.trans),
        }
    }

    /// The inverse similarity.
    pub fn inverse(&self) -> Rel {
        let rot = self.rot.conjugate();
        let scale = 1.0 / self.scale;
        Rel {
            rot,
            scale,
            trans: -rot.rotate(self.trans) * scale,
        }
    }
}

/// A frame's pose to its parent, in the parent's units: a position as in `WorldPos` (cells of
/// 2²⁰ units and an `f64` offset), an `f64` rotation, and the uniform scale a model document's
/// pose may carry (one for every frame of fixture B48).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePose {
    pub at: WorldPos,
    pub rot: DQuat,
    pub scale: f64,
}

impl FramePose {
    pub fn at(p: DVec3) -> FramePose {
        FramePose {
            at: WorldPos::from_units([p.x, p.y, p.z]),
            rot: DQuat::IDENTITY,
            scale: 1.0,
        }
    }

    pub fn rotated(mut self, rot: DQuat) -> FramePose {
        self.rot = rot;
        self
    }

    pub fn scaled(mut self, scale: f64) -> FramePose {
        self.scale = scale;
        self
    }
}

/// A frame's dense row in its [`Frames`]: never saved or sent (M2.R2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameId(pub u32);

/// A frame's durable identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameKey(pub u64);

/// An element's durable identity: its frame's key and its index in that frame. Selections hold
/// these, never rows, so they stay the same however the view travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ElementKey {
    pub frame: FrameKey,
    pub index: u32,
}

/// What an element is, in its frame's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// An ellipsoid with these semi-axes, drawn from its formula by patches.
    Ellipsoid { radii: DVec3 },
    /// A box with these half extents, axis-aligned in its frame.
    Box { half: DVec3 },
    /// A ball of this radius.
    Ball { radius: f64 },
}

/// Something drawn in a frame: a shape centred at `centre`, in the frame's units.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub key: ElementKey,
    pub name: String,
    pub centre: DVec3,
    pub shape: Shape,
}

impl Element {
    /// The radius of its bounding sphere about `centre`, own units.
    pub fn radius(&self) -> f64 {
        match self.shape {
            Shape::Ellipsoid { radii } => radii.max_element(),
            Shape::Box { half } => half.length(),
            Shape::Ball { radius } => radius,
        }
    }

    /// Its size as a person measures it, own units: a ball's diameter, a box's shortest edge,
    /// an ellipsoid's shortest axis.
    pub fn size(&self) -> f64 {
        match self.shape {
            Shape::Ellipsoid { radii } => 2.0 * radii.min_element(),
            Shape::Box { half } => 2.0 * half.min_element(),
            Shape::Ball { radius } => 2.0 * radius,
        }
    }

    /// Points on its surface relative to `centre`, own units: a ball's six poles, a box's eight
    /// corners, an ellipsoid's six vertices.
    pub fn probes(&self) -> Vec<DVec3> {
        let axes = |r: DVec3| {
            vec![
                DVec3::new(r.x, 0.0, 0.0),
                DVec3::new(-r.x, 0.0, 0.0),
                DVec3::new(0.0, r.y, 0.0),
                DVec3::new(0.0, -r.y, 0.0),
                DVec3::new(0.0, 0.0, r.z),
                DVec3::new(0.0, 0.0, -r.z),
            ]
        };
        match self.shape {
            Shape::Ellipsoid { radii } => axes(radii),
            Shape::Ball { radius } => axes(DVec3::splat(radius)),
            Shape::Box { half } => (0..8)
                .map(|k| {
                    DVec3::new(
                        if k & 1 == 0 { -half.x } else { half.x },
                        if k & 2 == 0 { -half.y } else { half.y },
                        if k & 4 == 0 { -half.z } else { half.z },
                    )
                })
                .collect(),
        }
    }
}

/// One frame of the forest.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub key: FrameKey,
    pub name: String,
    pub parent: Option<FrameId>,
    pub unit: Unit,
    /// Pose to the parent, in the parent's units (ignored for a root).
    pub pose: FramePose,
    /// The radius around its origin where its unit governs, own units: a view whose camera is
    /// within it may take this frame as its root.
    pub reach: f64,
    pub children: Vec<FrameId>,
    pub elements: Vec<Element>,
    /// Levels below its root.
    pub depth: u32,
}

/// The stated error of a point carried from one frame into another (M3.R4): the levels of its
/// path and the bound, in the target frame's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    pub levels: usize,
    pub units: f64,
}

/// Why a relative pose was not evaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathError {
    /// The path through the nearest common ancestor has this many levels, more than
    /// [`MAX_LEVELS`].
    TooDeep(usize),
    /// The frames are in different trees (independent roots).
    Unrelated,
}

/// A forest of frames and their elements.
#[derive(Clone, Debug, Default)]
pub struct Frames {
    frames: Vec<Frame>,
    by_key: HashMap<FrameKey, FrameId>,
}

/// A point in a frame, own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub frame: FrameId,
    pub at: DVec3,
}

impl Frames {
    pub fn new() -> Frames {
        Frames::default()
    }

    /// Adds a frame under `parent` (a root when `None`).
    pub fn add(
        &mut self,
        key: FrameKey,
        name: &str,
        parent: Option<FrameId>,
        unit: Unit,
        pose: FramePose,
        reach: f64,
    ) -> FrameId {
        let id = FrameId(self.frames.len() as u32);
        let depth = parent.map_or(0, |p| self.get(p).depth + 1);
        self.frames.push(Frame {
            key,
            name: name.to_string(),
            parent,
            unit,
            pose,
            reach,
            children: Vec::new(),
            elements: Vec::new(),
            depth,
        });
        if let Some(p) = parent {
            self.frames[p.0 as usize].children.push(id);
        }
        self.by_key.insert(key, id);
        id
    }

    /// Adds an element to `frame`; its key is the frame's key and its index there.
    pub fn add_element(
        &mut self,
        frame: FrameId,
        name: &str,
        centre: DVec3,
        shape: Shape,
    ) -> ElementKey {
        let f = &mut self.frames[frame.0 as usize];
        let key = ElementKey {
            frame: f.key,
            index: f.elements.len() as u32,
        };
        f.elements.push(Element {
            key,
            name: name.to_string(),
            centre,
            shape,
        });
        key
    }

    #[inline]
    pub fn get(&self, id: FrameId) -> &Frame {
        &self.frames[id.0 as usize]
    }

    pub fn id(&self, key: FrameKey) -> Option<FrameId> {
        self.by_key.get(&key).copied()
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The element a key names, with its frame's row.
    pub fn element(&self, key: ElementKey) -> Option<(FrameId, &Element)> {
        let id = self.id(key.frame)?;
        self.get(id)
            .elements
            .get(key.index as usize)
            .map(|e| (id, e))
    }

    /// Changes a frame's reach (widening an empty outer extent).
    pub fn set_reach(&mut self, id: FrameId, reach: f64) {
        self.frames[id.0 as usize].reach = reach;
    }

    /// The frame's own units into its parent's (identity for a root).
    pub fn to_parent(&self, id: FrameId) -> Rel {
        let f = self.get(id);
        let Some(p) = f.parent else {
            return Rel::IDENTITY;
        };
        let t = f.pose.at.units_from([0; 3]);
        Rel {
            rot: f.pose.rot,
            scale: f.pose.scale * (f.unit.metres / self.get(p).unit.metres),
            trans: DVec3::new(t[0], t[1], t[2]),
        }
    }

    /// The stated error of `p` (in `from`'s units) carried into `to` through their nearest
    /// common ancestor, in `to`'s units (M3.R4, D03.2): per level, [`LEVEL_ULPS`] units in the
    /// last place of what the level carries — the point there and the level's offset, and the
    /// point's distance from `from`'s and from `to`'s origins. Past [`MAX_LEVELS`] levels it
    /// reports the limit, as [`Frames::rel`] does.
    pub fn budget(&self, from: FrameId, to: FrameId, p: DVec3) -> Result<Budget, PathError> {
        let whole = self.rel(from, to)?;
        let q = whole.apply(p);
        let ends = p.length() * whole.scale + q.length();
        let mut total = 0.0f64;
        let mut levels = 0usize;
        let (mut a, mut b) = (from, to);
        let mut x = p;
        let mut down = Vec::new();
        // Up from `from` to the common ancestor, carrying the point.
        while a != b {
            if self.get(a).depth >= self.get(b).depth {
                let parent = self.get(a).parent.ok_or(PathError::Unrelated)?;
                let up = self.to_parent(a);
                let carried = up.apply_vector(x).length() + up.trans.length();
                x = up.apply(x);
                total += carried * self.rel(parent, to)?.scale + ends;
                a = parent;
            } else {
                down.push(b);
                b = self.get(b).parent.ok_or(PathError::Unrelated)?;
            }
            levels += 1;
        }
        // Down from the common ancestor to `to`.
        for &c in down.iter().rev() {
            let parent = self.get(c).parent.ok_or(PathError::Unrelated)?;
            let up = self.to_parent(c);
            let carried = x.length() + up.trans.length();
            x = up.inverse().apply(x);
            total += carried * self.rel(parent, to)?.scale + ends;
        }
        total += q.length();
        Ok(Budget {
            levels,
            units: LEVEL_ULPS * f64::EPSILON * total,
        })
    }

    /// `from`'s units into `to`'s, through their nearest common ancestor (M3.R4): each level
    /// adds one rounding of its offset and one renormalised quaternion.
    pub fn rel(&self, from: FrameId, to: FrameId) -> Result<Rel, PathError> {
        let (mut a, mut b) = (from, to);
        let mut up_a = Rel::IDENTITY;
        let mut up_b = Rel::IDENTITY;
        let mut levels = 0usize;
        while a != b {
            let (da, db) = (self.get(a).depth, self.get(b).depth);
            if da >= db {
                let Some(p) = self.get(a).parent else {
                    return Err(PathError::Unrelated);
                };
                up_a = self.to_parent(a).compose(&up_a);
                a = p;
            } else {
                let Some(p) = self.get(b).parent else {
                    return Err(PathError::Unrelated);
                };
                up_b = self.to_parent(b).compose(&up_b);
                b = p;
            }
            levels += 1;
            if levels > MAX_LEVELS {
                // Count the whole path for the report.
                let rest = self.path_len(a, b).unwrap_or(0);
                return Err(PathError::TooDeep(levels + rest));
            }
        }
        Ok(up_b.inverse().compose(&up_a))
    }

    /// Levels between two frames through their nearest common ancestor.
    pub fn path_len(&self, from: FrameId, to: FrameId) -> Option<usize> {
        let (mut a, mut b) = (from, to);
        let mut n = 0;
        while a != b {
            if self.get(a).depth >= self.get(b).depth {
                a = self.get(a).parent?;
            } else {
                b = self.get(b).parent?;
            }
            n += 1;
        }
        Some(n)
    }

    /// The distance between two points, measured in `frame`: in its units and in metres. Each
    /// point goes into `frame` through the nearest common ancestor; nothing passes through an
    /// absolute origin or a view's render unit.
    pub fn measure(&self, a: Point, b: Point, frame: FrameId) -> Result<(f64, f64), PathError> {
        let pa = self.rel(a.frame, frame)?.apply(a.at);
        let pb = self.rel(b.frame, frame)?.apply(b.at);
        let units = (pa - pb).length();
        Ok((units, units * self.get(frame).unit.metres))
    }

    /// Every frame, by row.
    pub fn iter(&self) -> impl Iterator<Item = (FrameId, &Frame)> {
        self.frames
            .iter()
            .enumerate()
            .map(|(i, f)| (FrameId(i as u32), f))
    }
}
