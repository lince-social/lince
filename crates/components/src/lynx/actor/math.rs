use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct V(pub f32, pub f32, pub f32);

impl Add for V {
    type Output = Self;
    fn add(self, v: Self) -> Self {
        V(self.0 + v.0, self.1 + v.1, self.2 + v.2)
    }
}

impl Sub for V {
    type Output = Self;
    fn sub(self, v: Self) -> Self {
        V(self.0 - v.0, self.1 - v.1, self.2 - v.2)
    }
}

impl Mul<f32> for V {
    type Output = Self;
    fn mul(self, v: f32) -> Self {
        V(self.0 * v, self.1 * v, self.2 * v)
    }
}

impl Mul for V {
    type Output = Self;
    fn mul(self, v: Self) -> Self {
        V(self.0 * v.0, self.1 * v.1, self.2 * v.2)
    }
}

impl V {
    pub fn array(self) -> [f32; 3] {
        [self.0, self.1, self.2]
    }
    pub fn map(self, f: impl Fn(f32) -> f32) -> Self {
        V(f(self.0), f(self.1), f(self.2))
    }
    pub fn dot(self, v: V) -> f32 {
        self.0 * v.0 + self.1 * v.1 + self.2 * v.2
    }
    pub fn cross(self, v: V) -> V {
        V(
            self.1 * v.2 - self.2 * v.1,
            self.2 * v.0 - self.0 * v.2,
            self.0 * v.1 - self.1 * v.0,
        )
    }
    pub fn unit(self) -> Self {
        self * (1. / self.dot(self).max(1e-12).sqrt())
    }
    pub fn mix(self, b: V, t: f32) -> V {
        self + (b - self) * t
    }
    pub fn rgb(p: &[u8]) -> Self {
        V(p[0] as f32, p[1] as f32, p[2] as f32)
    }
    pub fn bytes(self) -> [u8; 4] {
        [self.0 as u8, self.1 as u8, self.2 as u8, 255]
    }
    pub fn packed(p: &[u8], scale: f32) -> Self {
        let component = |i| i16::from_le_bytes([p[i], p[i + 1]]) as f32;
        V(component(0), component(2), component(4)) * scale
    }
    pub fn oct(x: u8, y: u8) -> Self {
        let x = x as i8 as f32;
        let y = y as i8 as f32;
        let z = 127. - x.abs() - y.abs();
        let t = (-z).max(0.);
        V(x - t.copysign(x), y - t.copysign(y), z).unit()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Transform {
    pub rows: [V; 3],
    pub offset: V,
}

impl Transform {
    pub fn apply(self, p: V) -> V {
        self.vector(p) + self.offset
    }
    pub fn vector(self, p: V) -> V {
        V(
            self.rows[0].dot(p),
            self.rows[1].dot(p),
            self.rows[2].dot(p),
        )
    }
}

pub(super) fn ramp(x: f32, start: f32, end: f32) -> f32 {
    ((x - start) / (end - start)).clamp(0., 1.)
}
pub(super) fn smooth(x: f32, start: f32, end: f32) -> f32 {
    let t = ramp(x, start, end);
    t * t * (3. - 2. * t)
}
