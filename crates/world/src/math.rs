//! Small vector, quaternion and matrix types: exactly what the world's jobs need, no more.
//!
//! `Vec3` is single precision (object-local and camera-relative quantities), `DVec3` double
//! precision (world positions, `02e` §11.2 G2). Matrices are column-major `[[f32; 4]; 4]`, the
//! layout WGSL's `mat4x4<f32>` reads.

use std::ops::{Add, AddAssign, Div, Index, Mul, MulAssign, Neg, Sub, SubAssign};

macro_rules! vec3_type {
    ($name:ident, $t:ty) => {
        /// A three-component vector.
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name {
            pub x: $t,
            pub y: $t,
            pub z: $t,
        }

        impl $name {
            pub const ZERO: $name = $name {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            pub const X: $name = $name {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            };
            pub const Y: $name = $name {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            };
            pub const Z: $name = $name {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            };

            #[inline]
            pub const fn new(x: $t, y: $t, z: $t) -> $name {
                $name { x, y, z }
            }
            #[inline]
            pub const fn splat(v: $t) -> $name {
                $name { x: v, y: v, z: v }
            }
            #[inline]
            pub fn from_array(a: [$t; 3]) -> $name {
                $name {
                    x: a[0],
                    y: a[1],
                    z: a[2],
                }
            }
            #[inline]
            pub fn to_array(self) -> [$t; 3] {
                [self.x, self.y, self.z]
            }
            #[inline]
            pub fn dot(self, o: $name) -> $t {
                self.x * o.x + self.y * o.y + self.z * o.z
            }
            /// The cross product by its formula. The world's coordinates are left-handed
            /// (DECISIONS.md W-02); every winding and normal rule is stated in terms of this formula.
            #[inline]
            pub fn cross(self, o: $name) -> $name {
                $name {
                    x: self.y * o.z - self.z * o.y,
                    y: self.z * o.x - self.x * o.z,
                    z: self.x * o.y - self.y * o.x,
                }
            }
            #[inline]
            pub fn length_squared(self) -> $t {
                self.dot(self)
            }
            #[inline]
            pub fn length(self) -> $t {
                self.dot(self).sqrt()
            }
            /// The unit vector, or zero for a zero vector.
            #[inline]
            pub fn normalize_or_zero(self) -> $name {
                let l = self.length();
                if l > 0.0 {
                    self * (1.0 / l)
                } else {
                    $name::ZERO
                }
            }
            #[inline]
            pub fn min(self, o: $name) -> $name {
                $name {
                    x: self.x.min(o.x),
                    y: self.y.min(o.y),
                    z: self.z.min(o.z),
                }
            }
            #[inline]
            pub fn max(self, o: $name) -> $name {
                $name {
                    x: self.x.max(o.x),
                    y: self.y.max(o.y),
                    z: self.z.max(o.z),
                }
            }
            #[inline]
            pub fn abs(self) -> $name {
                $name {
                    x: self.x.abs(),
                    y: self.y.abs(),
                    z: self.z.abs(),
                }
            }
            #[inline]
            pub fn max_element(self) -> $t {
                self.x.max(self.y).max(self.z)
            }
            #[inline]
            pub fn min_element(self) -> $t {
                self.x.min(self.y).min(self.z)
            }
            #[inline]
            pub fn mul_elem(self, o: $name) -> $name {
                $name {
                    x: self.x * o.x,
                    y: self.y * o.y,
                    z: self.z * o.z,
                }
            }
            #[inline]
            pub fn is_finite(self) -> bool {
                self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
            }
            #[inline]
            pub fn lerp(self, o: $name, t: $t) -> $name {
                self + (o - self) * t
            }
        }

        impl Add for $name {
            type Output = $name;
            #[inline]
            fn add(self, o: $name) -> $name {
                $name {
                    x: self.x + o.x,
                    y: self.y + o.y,
                    z: self.z + o.z,
                }
            }
        }
        impl AddAssign for $name {
            #[inline]
            fn add_assign(&mut self, o: $name) {
                *self = *self + o;
            }
        }
        impl Sub for $name {
            type Output = $name;
            #[inline]
            fn sub(self, o: $name) -> $name {
                $name {
                    x: self.x - o.x,
                    y: self.y - o.y,
                    z: self.z - o.z,
                }
            }
        }
        impl SubAssign for $name {
            #[inline]
            fn sub_assign(&mut self, o: $name) {
                *self = *self - o;
            }
        }
        impl Mul<$t> for $name {
            type Output = $name;
            #[inline]
            fn mul(self, s: $t) -> $name {
                $name {
                    x: self.x * s,
                    y: self.y * s,
                    z: self.z * s,
                }
            }
        }
        impl MulAssign<$t> for $name {
            #[inline]
            fn mul_assign(&mut self, s: $t) {
                *self = *self * s;
            }
        }
        impl Div<$t> for $name {
            type Output = $name;
            #[inline]
            fn div(self, s: $t) -> $name {
                $name {
                    x: self.x / s,
                    y: self.y / s,
                    z: self.z / s,
                }
            }
        }
        impl Neg for $name {
            type Output = $name;
            #[inline]
            fn neg(self) -> $name {
                $name {
                    x: -self.x,
                    y: -self.y,
                    z: -self.z,
                }
            }
        }
        impl Index<usize> for $name {
            type Output = $t;
            #[inline]
            fn index(&self, i: usize) -> &$t {
                match i {
                    0 => &self.x,
                    1 => &self.y,
                    _ => &self.z,
                }
            }
        }
    };
}

vec3_type!(Vec3, f32);
vec3_type!(DVec3, f64);

impl Vec3 {
    #[inline]
    pub fn as_dvec3(self) -> DVec3 {
        DVec3::new(self.x as f64, self.y as f64, self.z as f64)
    }
}

impl DVec3 {
    #[inline]
    pub fn as_vec3(self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }
}

/// A rotation as a unit quaternion `x, y, z, w`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Quat {
        Quat::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Quat = Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    #[inline]
    pub const fn from_xyzw(x: f32, y: f32, z: f32, w: f32) -> Quat {
        Quat { x, y, z, w }
    }
    #[inline]
    pub fn from_array(a: [f32; 4]) -> Quat {
        Quat {
            x: a[0],
            y: a[1],
            z: a[2],
            w: a[3],
        }
    }
    #[inline]
    pub fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }

    /// Rotation by `angle` radians about the unit `axis`, in the sense of the formulas of
    /// [`Quat::rotate`].
    pub fn from_axis_angle(axis: Vec3, angle: f32) -> Quat {
        let (s, c) = (angle * 0.5).sin_cos();
        let a = axis.normalize_or_zero();
        Quat {
            x: a.x * s,
            y: a.y * s,
            z: a.z * s,
            w: c,
        }
    }

    /// The rotation whose matrix has the given columns (images of the unit axes). The columns
    /// must be orthonormal with `c0 × c1 = c2` by the formula.
    pub fn from_basis(c0: Vec3, c1: Vec3, c2: Vec3) -> Quat {
        let (m00, m11, m22) = (c0.x, c1.y, c2.z);
        let trace = m00 + m11 + m22;
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            Quat {
                w: 0.25 * s,
                x: (c1.z - c2.y) / s,
                y: (c2.x - c0.z) / s,
                z: (c0.y - c1.x) / s,
            }
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            Quat {
                w: (c1.z - c2.y) / s,
                x: 0.25 * s,
                y: (c1.x + c0.y) / s,
                z: (c2.x + c0.z) / s,
            }
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            Quat {
                w: (c2.x - c0.z) / s,
                x: (c1.x + c0.y) / s,
                y: 0.25 * s,
                z: (c2.y + c1.z) / s,
            }
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            Quat {
                w: (c0.y - c1.x) / s,
                x: (c2.x + c0.z) / s,
                y: (c2.y + c1.z) / s,
                z: 0.25 * s,
            }
        };
        q.normalize()
    }

    #[inline]
    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt()
    }

    /// The unit quaternion; identity for a zero or non-finite input.
    pub fn normalize(self) -> Quat {
        let l = self.length();
        if l > 0.0 && l.is_finite() {
            Quat {
                x: self.x / l,
                y: self.y / l,
                z: self.z / l,
                w: self.w / l,
            }
        } else {
            Quat::IDENTITY
        }
    }

    #[inline]
    pub fn conjugate(self) -> Quat {
        Quat {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    /// `v` rotated: `q v q*`.
    #[inline]
    pub fn rotate(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    /// The same rotation in double precision.
    #[inline]
    pub fn rotate_d(self, v: DVec3) -> DVec3 {
        let u = DVec3::new(self.x as f64, self.y as f64, self.z as f64);
        let t = u.cross(v) * 2.0;
        v + t * self.w as f64 + u.cross(t)
    }

    /// The three columns of the rotation matrix.
    pub fn to_basis(self) -> [Vec3; 3] {
        [
            self.rotate(Vec3::X),
            self.rotate(Vec3::Y),
            self.rotate(Vec3::Z),
        ]
    }
}

impl Mul for Quat {
    type Output = Quat;
    /// Composition: `(a * b).rotate(v) == a.rotate(b.rotate(v))`.
    #[inline]
    fn mul(self, b: Quat) -> Quat {
        let a = self;
        Quat {
            w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
            x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        }
    }
}

/// Column-major 4×4 matrix, `m[column][row]`.
pub type Mat4 = [[f32; 4]; 4];

/// `m · v` for a column-major matrix.
#[inline]
pub fn mat4_mul_vec4(m: &Mat4, v: [f32; 4]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (r, o) in out.iter_mut().enumerate() {
        *o = m[0][r] * v[0] + m[1][r] * v[1] + m[2][r] * v[2] + m[3][r] * v[3];
    }
    out
}

/// `a · b` for column-major matrices.
pub fn mat4_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [[0.0; 4]; 4];
    for (c, col) in out.iter_mut().enumerate() {
        *col = mat4_mul_vec4(a, b[c]);
    }
    out
}

/// The same product in double precision, rounded once at the end.
pub fn mat4_mul_d(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for (c, col) in out.iter_mut().enumerate() {
        for (r, o) in col.iter_mut().enumerate() {
            *o = a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

/// A double-precision matrix rounded to single precision.
pub fn mat4_to_f32(m: &[[f64; 4]; 4]) -> Mat4 {
    let mut out = [[0.0; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] = m[c][r] as f32;
        }
    }
    out
}

/// sRGB8 → linear, per channel.
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear → sRGB8, per channel.
#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Packs `[0, 1]` RGBA as RGBA8 with red in the low byte (`unpack4x8unorm` order).
#[inline]
pub fn pack_rgba8(c: [f32; 4]) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    q(c[0]) | (q(c[1]) << 8) | (q(c[2]) << 16) | (q(c[3]) << 24)
}

/// Unpacks RGBA8 as written by [`pack_rgba8`].
#[inline]
pub fn unpack_rgba8(v: u32) -> [f32; 4] {
    [
        (v & 255) as f32 / 255.0,
        ((v >> 8) & 255) as f32 / 255.0,
        ((v >> 16) & 255) as f32 / 255.0,
        (v >> 24) as f32 / 255.0,
    ]
}

/// Octahedral encoding of a unit normal into two signed 16-bit components packed in one word
/// (x in the low half), decoded by `oct_decode` in the world shader.
pub fn oct_encode(n: Vec3) -> u32 {
    let n = n.normalize_or_zero();
    let l1 = n.x.abs() + n.y.abs() + n.z.abs();
    let (mut x, mut y) = if l1 > 0.0 {
        (n.x / l1, n.y / l1)
    } else {
        (0.0, 0.0)
    };
    if n.z < 0.0 {
        let (ox, oy) = (x, y);
        x = (1.0 - oy.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        y = (1.0 - ox.abs()) * if oy >= 0.0 { 1.0 } else { -1.0 };
    }
    let q = |v: f32| ((v.clamp(-1.0, 1.0) * 32767.0).round() as i32 as i16) as u16 as u32;
    q(x) | (q(y) << 16)
}

/// Inverse of [`oct_encode`].
pub fn oct_decode(v: u32) -> Vec3 {
    let x = ((v & 0xFFFF) as u16 as i16) as f32 / 32767.0;
    let y = ((v >> 16) as u16 as i16) as f32 / 32767.0;
    let z = 1.0 - x.abs() - y.abs();
    let (mut nx, mut ny) = (x, y);
    if z < 0.0 {
        nx = (1.0 - y.abs()) * if x >= 0.0 { 1.0 } else { -1.0 };
        ny = (1.0 - x.abs()) * if y >= 0.0 { 1.0 } else { -1.0 };
    }
    Vec3::new(nx, ny, z).normalize_or_zero()
}

/// A small, fast, seeded generator (SplitMix64): fixtures and procedural content must be
/// reproducible from a seed with no dependency.
#[derive(Clone, Debug)]
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in `[0, 1)`.
    #[inline]
    pub fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// Uniform in `[lo, hi)`.
    #[inline]
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
    /// Uniform in `0..n`.
    #[inline]
    pub fn below(&mut self, n: u32) -> u32 {
        (((self.next_u64() >> 32) * n as u64) >> 32) as u32
    }
    /// Standard normal (Box–Muller).
    pub fn normal(&mut self) -> f32 {
        let u = self.f32().max(1e-7);
        let v = self.f32();
        (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
    }
    /// A uniformly distributed unit quaternion.
    pub fn quat(&mut self) -> Quat {
        let (u1, u2, u3) = (self.f32(), self.f32(), self.f32());
        let (a, b) = ((1.0 - u1).sqrt(), u1.sqrt());
        let (t2, t3) = (std::f32::consts::TAU * u2, std::f32::consts::TAU * u3);
        Quat {
            x: a * t2.sin(),
            y: a * t2.cos(),
            z: b * t3.sin(),
            w: b * t3.cos(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).abs().max_element() <= eps
    }

    #[test]
    fn quaternion_rotation_and_composition() {
        let q = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2);
        assert!(close(q.rotate(Vec3::X), Vec3::Y, 1e-6));
        let r = Quat::from_axis_angle(Vec3::X, 0.7);
        let v = Vec3::new(0.3, -1.2, 2.0);
        assert!(close((q * r).rotate(v), q.rotate(r.rotate(v)), 1e-5));
        let [c0, c1, c2] = (q * r).to_basis();
        let back = Quat::from_basis(c0, c1, c2);
        assert!(close(back.rotate(v), (q * r).rotate(v), 1e-5));
    }

    #[test]
    fn octahedral_normals_round_trip() {
        let mut rng = Rng::new(3);
        for _ in 0..2_000 {
            let n = Vec3::new(rng.normal(), rng.normal(), rng.normal()).normalize_or_zero();
            let back = oct_decode(oct_encode(n));
            assert!(close(n, back, 2e-4), "{n:?} → {back:?}");
        }
        for n in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
            assert!(close(oct_decode(oct_encode(n)), n, 1e-4));
        }
    }

    #[test]
    fn colour_packing() {
        let c = [0.0, 0.5, 1.0, 0.25];
        let u = unpack_rgba8(pack_rgba8(c));
        for i in 0..4 {
            assert!((u[i] - c[i]).abs() < 1.0 / 255.0);
        }
        for v in [0.0, 0.01, 0.2, 0.5, 0.9, 1.0] {
            assert!((srgb_to_linear(linear_to_srgb(v)) - v).abs() < 1e-5);
        }
    }

    #[test]
    fn rng_is_reproducible_and_uniform() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let xs: Vec<f32> = (0..10_000).map(|_| a.f32()).collect();
        let ys: Vec<f32> = (0..10_000).map(|_| b.f32()).collect();
        assert_eq!(xs, ys);
        assert!(xs.iter().all(|&x| (0.0..1.0).contains(&x)));
        let mean = xs.iter().sum::<f32>() / xs.len() as f32;
        assert!((mean - 0.5).abs() < 0.02);
        assert!((0..1000).all(|_| a.below(7) < 7));
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    }
}
