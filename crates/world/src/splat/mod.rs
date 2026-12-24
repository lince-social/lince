pub mod build;
pub mod cut;
pub mod flat;
pub mod format;
pub mod import;
pub mod resident;
pub mod sort;

use crate::math::{Quat, Vec3};

#[derive(Clone, Debug)]
pub struct SplatFrame {
    pub cut: Vec<u32>,
    pub order: Vec<u32>,
    pub n: u32,
    pub pred_fragments: f32,
    pub per_tier: [cut::TierSplats; crate::cull::TIERS],
    pub missing: Vec<u32>,
    pub camera: Option<crate::camera::Camera>,
    pub depth_ref: f32,
}

pub fn splat_frame(
    cloud: &format::SplatCloud,
    pose: &crate::world::Pose,
    params: &cut::CutParams,
    resident: impl Fn(u32) -> bool,
    slot_of: impl Fn(u32) -> u32,
    scratch: &mut sort::SortScratch,
) -> SplatFrame {
    let k = cut::cut(cloud, pose, params, resident);
    let mut order = Vec::new();
    let camera = match params.view {
        cut::CutView::Perspective { camera, .. } => Some(camera),
        cut::CutView::Ortho { .. } => None,
    };
    let n = match camera {
        Some(cam) => sort::sort(cloud, pose, &k.chunks, slot_of, &cam, &mut order, scratch).n,
        None => {
            flat::flat_order(cloud, &k.chunks, slot_of, &mut order);
            order.len() as u32
        }
    };
    SplatFrame {
        cut: k.chunks,
        order,
        n,
        pred_fragments: k.pred_fragments,
        per_tier: k.per_tier,
        missing: k.missing,
        camera,
        depth_ref: k.depth_ref,
    }
}

pub const SH_REST: usize = 45;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShCoeffs {
    pub degree: u8,
    pub scale: f32,
    pub q: [i8; SH_REST],
}

impl ShCoeffs {
    pub const NONE: ShCoeffs = ShCoeffs {
        degree: 0,
        scale: 0.0,
        q: [0; SH_REST],
    };

    pub fn count(degree: u8) -> usize {
        let d = degree.min(3) as usize;
        3 * ((d + 1) * (d + 1) - 1)
    }

    pub fn from_f32(degree: u8, v: &[f32; SH_REST]) -> ShCoeffs {
        let n = ShCoeffs::count(degree);
        let max = v[..n].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        if degree == 0 || max == 0.0 || !max.is_finite() {
            return ShCoeffs::NONE;
        }
        let mut q = [0i8; SH_REST];
        for j in 0..n {
            q[j] = (v[j] / max * 127.0).round().clamp(-127.0, 127.0) as i8;
        }
        ShCoeffs {
            degree: degree.min(3),
            scale: max,
            q,
        }
    }

    #[inline]
    pub fn get(&self, j: usize) -> f32 {
        self.q[j] as f32 / 127.0 * self.scale
    }

    pub fn to_f32(&self) -> [f32; SH_REST] {
        let mut v = [0.0; SH_REST];
        for (j, x) in v.iter_mut().enumerate() {
            *x = self.get(j);
        }
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaussian {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
    pub colour: [f32; 3],
    pub opacity: f32,
    pub sh: ShCoeffs,
}

pub fn sh_basis(d: Vec3) -> [f32; 15] {
    let (x, y, z) = (d.x, d.y, d.z);
    let (xx, yy, zz, xy, yz, xz) = (x * x, y * y, z * z, x * y, y * z, x * z);
    const C1: f32 = 0.488_602_5;
    const C2: [f32; 5] = [
        1.092_548_4,
        -1.092_548_4,
        0.315_391_57,
        -1.092_548_4,
        0.546_274_2,
    ];
    const C3: [f32; 7] = [
        -0.590_043_6,
        2.890_611_4,
        -0.457_045_8,
        0.373_176_33,
        -0.457_045_8,
        1.445_305_7,
        -0.590_043_6,
    ];
    [
        -C1 * y,
        C1 * z,
        -C1 * x,
        C2[0] * xy,
        C2[1] * yz,
        C2[2] * (2.0 * zz - xx - yy),
        C2[3] * xz,
        C2[4] * (xx - yy),
        C3[0] * y * (3.0 * xx - yy),
        C3[1] * xy * z,
        C3[2] * y * (4.0 * zz - xx - yy),
        C3[3] * z * (2.0 * zz - 3.0 * xx - 3.0 * yy),
        C3[4] * x * (4.0 * zz - xx - yy),
        C3[5] * z * (xx - yy),
        C3[6] * x * (xx - 3.0 * yy),
    ]
}

impl Gaussian {
    pub fn colour_towards(&self, d: Vec3) -> [f32; 3] {
        let mut c = self.colour;
        if self.sh.degree > 0 {
            let basis = sh_basis(Vec3::new(d.x, d.z, d.y));
            let n = ShCoeffs::count(self.sh.degree) / 3;
            for (k, b) in basis.iter().enumerate().take(n) {
                for (ch, v) in c.iter_mut().enumerate() {
                    *v += b * self.sh.get(k * 3 + ch);
                }
            }
        }
        c.map(|v| v.max(0.0))
    }
}

impl Gaussian {
    pub fn is_valid(&self) -> bool {
        self.pos.is_finite()
            && self.scale.is_finite()
            && self.scale.min_element() > 0.0
            && self.opacity.is_finite()
            && self.opacity > 0.0
            && self.colour.iter().all(|c| c.is_finite())
            && self.rot.length().is_finite()
            && self.rot.length() > 0.0
    }

    pub fn area_unit(&self) -> f32 {
        let (a, b, c) = (self.scale.x, self.scale.y, self.scale.z);
        12.0 * (a * b + b * c + c * a)
    }
}

pub fn y_up_to_z_up(g: Gaussian) -> Gaussian {
    Gaussian {
        pos: Vec3::new(g.pos.x, g.pos.z, g.pos.y),
        rot: Quat {
            x: -g.rot.x,
            y: -g.rot.z,
            z: -g.rot.y,
            w: g.rot.w,
        },
        scale: Vec3::new(g.scale.x, g.scale.z, g.scale.y),
        ..g
    }
}

pub fn covariance(rot: Quat, scale: Vec3) -> [f32; 6] {
    let [c0, c1, c2] = rot.normalize().to_basis();
    let (s0, s1, s2) = (scale.x * scale.x, scale.y * scale.y, scale.z * scale.z);
    let m = |i: usize, j: usize| c0[i] * c0[j] * s0 + c1[i] * c1[j] * s1 + c2[i] * c2[j] * s2;
    [m(0, 0), m(0, 1), m(0, 2), m(1, 1), m(1, 2), m(2, 2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_gives_the_frame() {
        let cloud = format::SplatCloud::from_bytes(&build::build(
            build::tests::random_cloud(20_000, 6),
            &build::BuildOptions {
                leaf_max: 1024,
                max_depth: 21,
            },
        ))
        .unwrap();
        let cam = crate::camera::Camera::from_yaw_pitch(
            crate::math::DVec3::new(0.0, 2500.0, 400.0),
            0.0,
            -0.25,
            1.0,
            0.5,
            1.6,
        );
        let params = cut::CutParams::new(cam, 1080.0, 8_000, 1);
        let f = splat_frame(
            &cloud,
            &crate::world::Pose::IDENTITY,
            &params,
            |_| true,
            |c| c,
            &mut sort::SortScratch::default(),
        );
        assert!(f.n > 0 && f.n as usize == f.order.len());
        assert!(f.n <= params.budgets[1]);
        assert_eq!(
            f.per_tier[1].splats,
            f.cut.iter().map(|&c| cloud.chunk(c).n_splats).sum::<u32>()
        );
        assert!(f.camera.is_some() && f.depth_ref > 0.0);
    }

    #[test]
    fn axis_change_keeps_the_covariance_physical() {
        let mut rng = crate::math::Rng::new(11);
        for _ in 0..200 {
            let g = Gaussian {
                pos: Vec3::new(1.0, 2.0, 3.0),
                rot: rng.quat(),
                scale: Vec3::new(0.5, 2.0, 7.0),
                colour: [0.5; 3],
                opacity: 0.8,
                sh: ShCoeffs::NONE,
            };
            let h = y_up_to_z_up(g);
            let a = covariance(g.rot, g.scale);
            let b = covariance(h.rot, h.scale);
            let swapped = [a[0], a[2], a[1], a[5], a[4], a[3]];
            for k in 0..6 {
                assert!((b[k] - swapped[k]).abs() < 1e-3, "{a:?} {b:?}");
            }
            assert_eq!(h.pos, Vec3::new(1.0, 3.0, 2.0));
        }
    }
}
