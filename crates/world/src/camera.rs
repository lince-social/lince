use crate::coords::{self, split3};
use crate::math::{DVec3, Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub pos: DVec3,
    pub orient: Quat,
    pub fov_y: f32,
    pub near: f32,
    pub aspect: f32,
}

impl Camera {
    pub fn from_yaw_pitch(
        pos: DVec3,
        yaw: f32,
        pitch: f32,
        fov_y: f32,
        near: f32,
        aspect: f32,
    ) -> Camera {
        Camera {
            pos,
            orient: yaw_pitch_orient(yaw, pitch),
            fov_y,
            near,
            aspect,
        }
    }

    #[inline]
    pub fn right(&self) -> Vec3 {
        self.orient.rotate(Vec3::X)
    }
    #[inline]
    pub fn down(&self) -> Vec3 {
        self.orient.rotate(Vec3::Y)
    }
    #[inline]
    pub fn back(&self) -> Vec3 {
        self.orient.rotate(Vec3::Z)
    }
    #[inline]
    pub fn forward(&self) -> Vec3 {
        -self.back()
    }

    pub fn view_rows(&self) -> [Vec3; 3] {
        [self.right(), self.down(), self.forward()]
    }

    #[inline]
    pub fn focal(&self) -> f32 {
        1.0 / (self.fov_y * 0.5).tan()
    }

    #[inline]
    pub fn focal_px(&self, height_px: f32) -> f32 {
        0.5 * height_px * self.focal()
    }

    pub fn split(&self) -> ([i32; 3], [f32; 3]) {
        split3(self.pos)
    }

    pub fn rel_to_clip(&self) -> Mat4 {
        let [r, d, f] = self.view_rows();
        let fy = self.focal();
        let fx = fy / self.aspect;
        [
            [fx * r.x, fy * d.x, 0.0, f.x],
            [fx * r.y, fy * d.y, 0.0, f.y],
            [fx * r.z, fy * d.z, 0.0, f.z],
            [0.0, 0.0, self.near, 0.0],
        ]
    }

    #[inline]
    pub fn to_view(&self, rel: Vec3) -> Vec3 {
        let [r, d, f] = self.view_rows();
        Vec3::new(r.dot(rel), d.dot(rel), f.dot(rel))
    }

    pub fn frustum(&self) -> Frustum {
        let [r, d, f] = self.view_rows();
        let ty = (self.fov_y * 0.5).tan();
        let tx = ty * self.aspect;
        let mut planes = [[0.0; 4]; 6];
        let side = |n: Vec3| {
            let n = n.normalize_or_zero();
            [n.x, n.y, n.z, 0.0]
        };
        planes[0] = side(f * tx - r);
        planes[1] = side(f * tx + r);
        planes[2] = side(f * ty - d);
        planes[3] = side(f * ty + d);
        planes[4] = [f.x, f.y, f.z, -self.near];
        Frustum { planes, n: 5 }
    }

    pub fn angle_to(&self, other: &Camera) -> f32 {
        self.forward().dot(other.forward()).clamp(-1.0, 1.0).acos()
    }

    pub fn project(&self, rel: Vec3) -> Option<[f32; 3]> {
        let c = crate::math::mat4_mul_vec4(&self.rel_to_clip(), [rel.x, rel.y, rel.z, 1.0]);
        if c[3] < self.near {
            return None;
        }
        Some([c[0] / c[3], c[1] / c[3], c[2] / c[3]])
    }
}

pub fn yaw_pitch_orient(yaw: f32, pitch: f32) -> Quat {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let forward = Vec3::new(sy * cp, -cy * cp, sp);
    let right = Vec3::new(cy, sy, 0.0);
    let back = -forward;
    let down = back.cross(right);
    Quat::from_basis(right, down, back)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrthoCamera {
    pub centre: DVec3,
    pub orient: Quat,
    pub half: [f32; 2],
    pub depth: [f32; 2],
}

impl OrthoCamera {
    pub fn top_down(rect: [f64; 4], z_range: [f64; 2]) -> OrthoCamera {
        let centre = DVec3::new(
            (rect[0] + rect[2]) * 0.5,
            (rect[1] + rect[3]) * 0.5,
            z_range[1] + 1.0,
        );
        let half = [
            ((rect[2] - rect[0]) * 0.5) as f32,
            ((rect[3] - rect[1]) * 0.5) as f32,
        ];
        OrthoCamera {
            centre,
            orient: Quat::IDENTITY,
            half,
            depth: [0.0, (z_range[1] - z_range[0] + 2.0) as f32],
        }
    }

    pub fn view_rows(&self) -> [Vec3; 3] {
        [
            self.orient.rotate(Vec3::X),
            self.orient.rotate(Vec3::Y),
            -self.orient.rotate(Vec3::Z),
        ]
    }

    pub fn rel_to_clip(&self) -> Mat4 {
        let [r, d, f] = self.view_rows();
        let (sx, sy) = (1.0 / self.half[0], 1.0 / self.half[1]);
        let (zn, zf) = (self.depth[0], self.depth[1]);
        let k = 1.0 / (zf - zn);
        [
            [sx * r.x, sy * d.x, -k * f.x, 0.0],
            [sx * r.y, sy * d.y, -k * f.y, 0.0],
            [sx * r.z, sy * d.z, -k * f.z, 0.0],
            [0.0, 0.0, zf * k, 1.0],
        ]
    }

    pub fn frustum(&self) -> Frustum {
        let [r, d, f] = self.view_rows();
        let p = |n: Vec3, w: f32| [n.x, n.y, n.z, w];
        Frustum {
            planes: [
                p(-r, self.half[0]),
                p(r, self.half[0]),
                p(-d, self.half[1]),
                p(d, self.half[1]),
                p(f, -self.depth[0]),
                p(-f, self.depth[1]),
            ],
            n: 6,
        }
    }

    pub fn split(&self) -> ([i32; 3], [f32; 3]) {
        coords::split3(self.centre)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    pub planes: [[f32; 4]; 6],
    pub n: usize,
}

impl Frustum {
    #[inline]
    pub fn sphere(&self, c: Vec3, r: f32) -> bool {
        self.planes[..self.n]
            .iter()
            .all(|p| p[0] * c.x + p[1] * c.y + p[2] * c.z + p[3] >= -r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-5
    }

    #[test]
    fn identity_looks_down_like_the_flat_view() {
        let c = Camera {
            pos: DVec3::new(0.0, 0.0, 1000.0),
            orient: Quat::IDENTITY,
            fov_y: 1.0,
            near: 0.5,
            aspect: 1.5,
        };
        assert!(close(c.forward(), -Vec3::Z));
        assert!(close(c.right(), Vec3::X));
        assert!(close(c.down(), Vec3::Y));
        let ndc = c.project(Vec3::new(10.0, 10.0, -1000.0)).unwrap();
        assert!(ndc[0] > 0.0 && ndc[1] > 0.0);
    }

    #[test]
    fn yaw_pitch_axes() {
        let c = Camera::from_yaw_pitch(DVec3::ZERO, 0.0, 0.0, 1.0, 0.5, 1.0);
        assert!(close(c.forward(), -Vec3::Y), "level, heading north");
        assert!(close(c.right(), Vec3::X));
        assert!(close(c.down(), -Vec3::Z), "screen down is world down");
        let c =
            Camera::from_yaw_pitch(DVec3::ZERO, std::f32::consts::FRAC_PI_2, 0.0, 1.0, 0.5, 1.0);
        assert!(close(c.forward(), Vec3::X), "heading east");
        let c = Camera::from_yaw_pitch(DVec3::ZERO, 0.3, 0.4, 1.0, 0.5, 1.0);
        assert!(c.forward().z > 0.0, "positive pitch looks up");
        assert!(close(c.right().cross(c.down()), c.back()));
    }

    #[test]
    fn reversed_depth_with_infinite_far() {
        let c = Camera::from_yaw_pitch(DVec3::ZERO, 0.0, 0.0, 1.0, 0.5, 16.0 / 9.0);
        let at = |d: f32| c.project(c.forward() * d).unwrap()[2];
        assert!((at(0.5) - 1.0).abs() < 1e-6);
        assert!((at(1.0) - 0.5).abs() < 1e-6);
        assert!(at(1e6) > 0.0 && at(1e6) < 1e-6);
        assert!(at(10.0) > at(11.0), "nearer is larger");
        assert!(c.project(c.back() * 3.0).is_none());
    }

    #[test]
    fn frustum_agrees_with_projection() {
        let c = Camera::from_yaw_pitch(DVec3::ZERO, 0.7, -0.2, 1.1, 0.5, 1.6);
        let f = c.frustum();
        let mut rng = crate::math::Rng::new(9);
        for _ in 0..5_000 {
            let p = Vec3::new(
                rng.range(-500.0, 500.0),
                rng.range(-500.0, 500.0),
                rng.range(-500.0, 500.0),
            );
            let inside = c
                .project(p)
                .is_some_and(|n| n[0].abs() <= 1.0 && n[1].abs() <= 1.0);
            let margin_in = c
                .project(p)
                .is_some_and(|n| n[0].abs() <= 0.98 && n[1].abs() <= 0.98);
            if margin_in {
                assert!(f.sphere(p, 0.0), "{p:?} projects inside");
            }
            if !inside && f.sphere(p, 0.0) {
                let worst = f.planes[..f.n]
                    .iter()
                    .map(|q| q[0] * p.x + q[1] * p.y + q[2] * p.z + q[3])
                    .fold(f32::MAX, f32::min);
                assert!(worst > -1e-3, "{p:?} outside but accepted");
            }
        }
    }

    #[test]
    fn ortho_top_down_covers_its_rect() {
        let o = OrthoCamera::top_down([100.0, 200.0, 300.0, 600.0], [-50.0, 80.0]);
        let m = o.rel_to_clip();
        let clip = |p: DVec3| {
            let r = (p - o.centre).as_vec3();
            crate::math::mat4_mul_vec4(&m, [r.x, r.y, r.z, 1.0])
        };
        let a = clip(DVec3::new(100.0, 200.0, 0.0));
        let b = clip(DVec3::new(300.0, 600.0, 0.0));
        assert!(
            (a[0] + 1.0).abs() < 1e-5 && (a[1] + 1.0).abs() < 1e-5,
            "{a:?}"
        );
        assert!(
            (b[0] - 1.0).abs() < 1e-5 && (b[1] - 1.0).abs() < 1e-5,
            "{b:?}"
        );
        let hi = clip(DVec3::new(200.0, 400.0, 80.0))[2];
        let lo = clip(DVec3::new(200.0, 400.0, -50.0))[2];
        assert!(
            hi > lo && (0.0..=1.0).contains(&hi) && (0.0..=1.0).contains(&lo),
            "higher is nearer: {hi} {lo}"
        );
        assert!(o.frustum().sphere(
            DVec3::new(200.0, 400.0, 0.0).as_vec3() - o.centre.as_vec3(),
            1.0
        ));
        assert!(
            !o.frustum()
                .sphere((DVec3::new(500.0, 400.0, 0.0) - o.centre).as_vec3(), 1.0)
        );
    }
}
