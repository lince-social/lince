//! The camera model (DCV.4): pinhole intrinsics scaled to the delivered picture, the view volume,
//! the rolling shutter's row times at the exposure midpoint, luma normalised for the auto
//! exposure's gain and bias, a pixel's uncertainty carried to an ellipse on the ground, and a ray
//! cast against the scene that tells a place the camera cannot see from one it sees empty.

use super::{Intrinsics, Pose, Shutter};

/// `q` scaled to unit length; no rotation for a zero or non-finite `q`.
pub fn normalized(q: [f64; 4]) -> [f64; 4] {
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !n.is_finite() || n == 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    q.map(|v| v / n)
}

/// The rotation `b` then `a` (the Hamilton product `a·b`).
pub fn multiply(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add_scaled(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [a[0] + b[0] * t, a[1] + b[1] * t, a[2] + b[2] * t]
}

/// `v` turned by the unit rotation `q`.
pub fn rotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let u = [q[0], q[1], q[2]];
    let w = q[3];
    let uv = cross(u, v);
    let uuv = cross(u, uv);
    [
        v[0] + 2.0 * (w * uv[0] + uuv[0]),
        v[1] + 2.0 * (w * uv[1] + uuv[1]),
        v[2] + 2.0 * (w * uv[2] + uuv[2]),
    ]
}

/// `v` turned back by the unit rotation `q`.
pub fn unrotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    rotate([-q[0], -q[1], -q[2], q[3]], v)
}

/// The rotation of `degrees` about the unit `axis`.
pub fn about(axis: [f64; 3], degrees: f64) -> [f64; 4] {
    let half = degrees.to_radians() / 2.0;
    let s = half.sin();
    normalized([axis[0] * s, axis[1] * s, axis[2] * s, half.cos()])
}

impl Intrinsics {
    /// The same lens for a picture of `size`: focal lengths and principal point scaled from the
    /// resolution the calibration holds for (a resize of the whole picture; a crop would also
    /// move the principal point).
    pub fn scaled_to(&self, size: [u32; 2]) -> Intrinsics {
        let sx = f64::from(size[0]) / f64::from(self.at[0].max(1));
        let sy = f64::from(size[1]) / f64::from(self.at[1].max(1));
        Intrinsics {
            focal: [self.focal[0] * sx, self.focal[1] * sy],
            centre: [self.centre[0] * sx, self.centre[1] * sy],
            at: size,
            distortion: self.distortion,
        }
    }

    /// The direction through `pixel` in the camera's frame (+Z forward), with z = 1: the radial
    /// distortion undone by a few fixed-point steps.
    pub fn ray(&self, pixel: [f64; 2]) -> [f64; 3] {
        let xd = (pixel[0] - self.centre[0]) / self.focal[0];
        let yd = (pixel[1] - self.centre[1]) / self.focal[1];
        let (mut x, mut y) = (xd, yd);
        for _ in 0..5 {
            let r2 = x * x + y * y;
            let f = 1.0 + self.distortion[0] * r2 + self.distortion[1] * r2 * r2;
            x = xd / f;
            y = yd / f;
        }
        [x, y, 1.0]
    }

    /// The pixel a point of the camera's frame falls on, if it is in front of the camera.
    pub fn project(&self, p: [f64; 3]) -> Option<[f64; 2]> {
        if p[2] <= 1e-9 {
            return None;
        }
        let (x, y) = (p[0] / p[2], p[1] / p[2]);
        let r2 = x * x + y * y;
        let f = 1.0 + self.distortion[0] * r2 + self.distortion[1] * r2 * r2;
        Some([
            self.centre[0] + self.focal[0] * x * f,
            self.centre[1] + self.focal[1] * y * f,
        ])
    }
}

/// A camera's view volume: its optical centre and the four corners of the picture at `far`
/// metres, in the frame the camera's pose was composed into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    pub apex: [f64; 3],
    /// Top left, top right, bottom right, bottom left.
    pub corners: [[f64; 3]; 4],
    pub forward: [f64; 3],
}

/// The view volume of a camera standing at `world` (its pose composed with its parents').
pub fn frustum(world: &Pose, k: &Intrinsics, size: [u32; 2], far: f64) -> Frustum {
    let (w, h) = (f64::from(size[0]), f64::from(size[1]));
    let corner = |px: [f64; 2]| {
        let r = k.ray(px);
        world
            .compose(&Pose {
                at: [r[0] * far, r[1] * far, r[2] * far],
                rotation: [0.0, 0.0, 0.0, 1.0],
            })
            .at
    };
    Frustum {
        apex: world.at,
        corners: [
            corner([0.0, 0.0]),
            corner([w, 0.0]),
            corner([w, h]),
            corner([0.0, h]),
        ],
        forward: rotate(world.rotation, [0.0, 0.0, 1.0]),
    }
}

/// When row `row` of a frame whose first row started exposing at `start_ns` was seen: its start
/// plus `row` line times plus half the exposure (the exposure midpoint). `None` on overflow.
pub fn row_time_ns(start_ns: u64, row: u32, shutter: &Shutter) -> Option<u64> {
    let lines = u64::from(row).checked_mul(u64::from(shutter.line_ns))?;
    start_ns
        .checked_add(lines)?
        .checked_add(u64::from(shutter.exposure_ns / 2))
}

/// Luma with zero mean and unit deviation: the same scene under another auto-exposure gain and
/// bias gives the same values, so an exposure step is not taken for a change of the scene.
pub fn normalised_luma(luma: &[u8]) -> Vec<f32> {
    if luma.is_empty() {
        return Vec::new();
    }
    let n = luma.len() as f64;
    let mean = luma.iter().map(|v| f64::from(*v)).sum::<f64>() / n;
    let var = luma
        .iter()
        .map(|v| (f64::from(*v) - mean).powi(2))
        .sum::<f64>()
        / n;
    let sd = var.sqrt().max(1.0);
    luma.iter()
        .map(|v| ((f64::from(*v) - mean) / sd) as f32)
        .collect()
}

/// An uncertainty ellipse on the ground: centre, one-sigma semi-axes (major first, metres) and
/// the major axis's angle from world +X, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    pub centre: [f64; 3],
    pub axes: [f64; 2],
    pub angle: f64,
}

fn hit_ground(world: &Pose, k: &Intrinsics, pixel: [f64; 2], ground_z: f64) -> Option<[f64; 3]> {
    let d = rotate(world.rotation, k.ray(pixel));
    if d[2].abs() < 1e-12 {
        return None;
    }
    let t = (ground_z - world.at[2]) / d[2];
    (t > 0.0).then(|| add_scaled(world.at, d, t))
}

/// Where `pixel` meets the horizontal ground at height `ground_z`, with the pixel's deviation
/// `sigma_px` carried through the ray-to-plane Jacobian (by central differences) and, when given,
/// the pose's horizontal position covariance added. `None` when the ray misses the ground.
pub fn ground_ellipse(
    world: &Pose,
    k: &Intrinsics,
    pixel: [f64; 2],
    sigma_px: f64,
    ground_z: f64,
    pose_covariance: Option<&[f64; 36]>,
) -> Option<Ellipse> {
    let centre = hit_ground(world, k, pixel, ground_z)?;
    let h = 0.5;
    let du = sub(
        hit_ground(world, k, [pixel[0] + h, pixel[1]], ground_z)?,
        hit_ground(world, k, [pixel[0] - h, pixel[1]], ground_z)?,
    )
    .map(|v| v / (2.0 * h));
    let dv = sub(
        hit_ground(world, k, [pixel[0], pixel[1] + h], ground_z)?,
        hit_ground(world, k, [pixel[0], pixel[1] - h], ground_z)?,
    )
    .map(|v| v / (2.0 * h));
    let s2 = sigma_px * sigma_px;
    let mut a = s2 * (du[0] * du[0] + dv[0] * dv[0]);
    let mut b = s2 * (du[0] * du[1] + dv[0] * dv[1]);
    let mut c = s2 * (du[1] * du[1] + dv[1] * dv[1]);
    if let Some(p) = pose_covariance {
        a += p[0];
        b += p[1];
        c += p[7];
    }
    let mid = (a + c) / 2.0;
    let r = (((a - c) / 2.0).powi(2) + b * b).sqrt();
    Some(Ellipse {
        centre,
        axes: [(mid + r).max(0.0).sqrt(), (mid - r).max(0.0).sqrt()],
        angle: 0.5 * (2.0 * b).atan2(a - c),
    })
}

/// A box of the scene that blocks the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box3 {
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

/// Whether the camera covers a point (DCV.4): only an observed point's emptiness is evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// In the picture and not hidden: what is (or is not) there is observed.
    Observed,
    /// In the picture's direction, behind something of the scene: unobservable.
    Occluded,
    /// Outside the picture or behind the camera: unobservable.
    OutsideView,
    /// The pose or the intrinsics are unknown: nothing can be said.
    Unknown,
}

fn segment_hits(from: [f64; 3], to: [f64; 3], b: &Box3) -> bool {
    let d = sub(to, from);
    let (mut lo, mut hi) = (1e-6_f64, 1.0_f64 - 1e-6);
    for i in 0..3 {
        if d[i].abs() < 1e-12 {
            if from[i] < b.lo[i] || from[i] > b.hi[i] {
                return false;
            }
            continue;
        }
        let t1 = (b.lo[i] - from[i]) / d[i];
        let t2 = (b.hi[i] - from[i]) / d[i];
        lo = lo.max(t1.min(t2));
        hi = hi.min(t1.max(t2));
        if lo > hi {
            return false;
        }
    }
    true
}

/// Whether a camera at `world` with intrinsics `k` and picture `size` covers `target`, the scene's
/// boxes being cast against.
pub fn coverage(
    world: Option<&Pose>,
    k: Option<&Intrinsics>,
    size: [u32; 2],
    target: [f64; 3],
    scene: &[Box3],
) -> Coverage {
    let (Some(world), Some(k)) = (world, k) else {
        return Coverage::Unknown;
    };
    let local = unrotate(world.rotation, sub(target, world.at));
    let Some(px) = k.project(local) else {
        return Coverage::OutsideView;
    };
    let inside =
        px[0] >= 0.0 && px[1] >= 0.0 && px[0] < f64::from(size[0]) && px[1] < f64::from(size[1]);
    if !inside {
        return Coverage::OutsideView;
    }
    if scene.iter().any(|b| segment_hits(world.at, target, b)) {
        Coverage::Occluded
    } else {
        Coverage::Observed
    }
}
