use crate::math::{DVec3, Quat};
use lince_scene::WorldPos;
use std::collections::HashMap;
use std::ops::Mul;

pub const MAX_LEVELS: usize = 16;

pub const LEVEL_ULPS: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decimal {
    pub digits: i64,
    pub exp10: i32,
}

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

    pub fn to_f64(self) -> f64 {
        let d = self.digits as f64;
        if self.exp10 >= 0 {
            d * pow10(self.exp10)
        } else {
            d / pow10(-self.exp10)
        }
    }
}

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

    pub fn metre() -> Unit {
        Unit::new(Decimal::new(1, 0))
    }
}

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

    pub fn rotate(self, v: DVec3) -> DVec3 {
        let u = DVec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    pub fn as_quat(self) -> Quat {
        Quat::from_xyzw(self.x as f32, self.y as f32, self.z as f32, self.w as f32)
    }
}

impl Mul for DQuat {
    type Output = DQuat;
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

    #[inline]
    pub fn apply(&self, p: DVec3) -> DVec3 {
        self.trans + self.rot.rotate(p) * self.scale
    }

    #[inline]
    pub fn apply_vector(&self, v: DVec3) -> DVec3 {
        self.rot.rotate(v) * self.scale
    }

    pub fn compose(&self, inner: &Rel) -> Rel {
        Rel {
            rot: (self.rot * inner.rot).normalize(),
            scale: self.scale * inner.scale,
            trans: self.apply(inner.trans),
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameKey(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ElementKey {
    pub frame: FrameKey,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Ellipsoid { radii: DVec3 },
    Box { half: DVec3 },
    Ball { radius: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub key: ElementKey,
    pub name: String,
    pub centre: DVec3,
    pub shape: Shape,
}

impl Element {
    pub fn radius(&self) -> f64 {
        match self.shape {
            Shape::Ellipsoid { radii } => radii.max_element(),
            Shape::Box { half } => half.length(),
            Shape::Ball { radius } => radius,
        }
    }

    pub fn size(&self) -> f64 {
        match self.shape {
            Shape::Ellipsoid { radii } => 2.0 * radii.min_element(),
            Shape::Box { half } => 2.0 * half.min_element(),
            Shape::Ball { radius } => 2.0 * radius,
        }
    }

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

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub key: FrameKey,
    pub name: String,
    pub parent: Option<FrameId>,
    pub unit: Unit,
    pub pose: FramePose,
    pub reach: f64,
    pub children: Vec<FrameId>,
    pub elements: Vec<Element>,
    pub depth: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    pub levels: usize,
    pub units: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathError {
    TooDeep(usize),
    Unrelated,
}

#[derive(Clone, Debug, Default)]
pub struct Frames {
    frames: Vec<Frame>,
    by_key: HashMap<FrameKey, FrameId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub frame: FrameId,
    pub at: DVec3,
}

impl Frames {
    pub fn new() -> Frames {
        Frames::default()
    }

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

    pub fn element(&self, key: ElementKey) -> Option<(FrameId, &Element)> {
        let id = self.id(key.frame)?;
        self.get(id)
            .elements
            .get(key.index as usize)
            .map(|e| (id, e))
    }

    pub fn set_reach(&mut self, id: FrameId, reach: f64) {
        self.frames[id.0 as usize].reach = reach;
    }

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

    pub fn budget(&self, from: FrameId, to: FrameId, p: DVec3) -> Result<Budget, PathError> {
        let whole = self.rel(from, to)?;
        let q = whole.apply(p);
        let ends = p.length() * whole.scale + q.length();
        let mut total = 0.0f64;
        let mut levels = 0usize;
        let (mut a, mut b) = (from, to);
        let mut x = p;
        let mut down = Vec::new();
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
                let rest = self.path_len(a, b).unwrap_or(0);
                return Err(PathError::TooDeep(levels + rest));
            }
        }
        Ok(up_b.inverse().compose(&up_a))
    }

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

    pub fn measure(&self, a: Point, b: Point, frame: FrameId) -> Result<(f64, f64), PathError> {
        let pa = self.rel(a.frame, frame)?.apply(a.at);
        let pb = self.rel(b.frame, frame)?.apply(b.at);
        let units = (pa - pb).length();
        Ok((units, units * self.get(frame).unit.metres))
    }

    pub fn iter(&self) -> impl Iterator<Item = (FrameId, &Frame)> {
        self.frames
            .iter()
            .enumerate()
            .map(|(i, f)| (FrameId(i as u32), f))
    }
}
