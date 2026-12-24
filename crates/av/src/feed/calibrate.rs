//! **Calibrate sensor** (Ailuros 16 "A Workspace on the table":
//! `institute/trails/final/ailuros/16-sensing.lingua`, the first Rust implementation checkbox): how far
//! a camera's mounting frame misses the reference points it sees.
//!
//! ```text
//!  a reference point surveyed in the base frame (metres)
//!      │  the camera's mounting frame from 05: camera-to-base, optical +Z forward,
//!      │  +X right, +Y down (super::CONVENTION)
//!      ▼
//!  the point in the camera frame ──► the lens (pinhole + k1, k2) ──► predicted pixel
//!                                                                        │
//!  the pixel the person marked in a frame of the feed ─────────── miss ──┘
//!      │
//!      ▼
//!  PointError: the miss in pixels, and in metres across the line of sight at the point's
//!  depth (the marked pixel's ray carried to that depth, against the point itself)
//! ```
//!
//! [`pose_error`] answers for one mounting frame and one lens. It refuses, naming the point,
//! rather than report a number that means nothing: fewer than [`MIN_POINTS`] points, base points
//! that are collinear (three points on one line cannot fix the roll about it), a point behind
//! the camera, a marked pixel outside its frame, a lens with no positive focal length or a frame
//! of no size.
//!
//! Nothing here captures, stores or decides freshness: the caller captures each point from a
//! frame it has already judged ([`super::observation`]) and keeps what it is permitted to keep.

use super::model::unrotate;
use super::{Intrinsics, Pose};

/// Reference points a pose error needs: three non-collinear points fix all six degrees of
/// freedom of a rigid pose, so fewer cannot show that a pose is wrong.
pub const MIN_POINTS: usize = 3;
/// The least area, in square metres, three base points must span to count as non-collinear.
pub const MIN_SPAN_M2: f64 = 1e-6;

/// One reference point as it was captured: where it was surveyed and where the camera saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sighting {
    /// The surveyed position, metres in the base frame.
    pub base: [f64; 3],
    /// The pixel the point was marked at, in a frame of `size`; (0, 0) is the top-left corner
    /// of the top-left pixel.
    pub pixel: [f64; 2],
    /// The frame's width and height in pixels.
    pub size: [u32; 2],
}

/// How far the mounting frame misses one reference point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointError {
    /// Where the mounting frame and the lens put the point in the frame, pixels.
    pub predicted: [f64; 2],
    /// The distance from the predicted to the marked pixel.
    pub px: f64,
    /// The same miss across the line of sight at the point's depth, metres.
    pub m: f64,
    /// The point's depth along the optical axis, metres.
    pub depth_m: f64,
}

/// How far a mounting frame misses its reference points, each and together.
#[derive(Clone, Debug, PartialEq)]
pub struct PoseError {
    /// One per sighting, in the order they were captured.
    pub points: Vec<PointError>,
    pub worst_px: f64,
    pub worst_m: f64,
    /// The root mean square of the pixel misses.
    pub rms_px: f64,
}

impl PoseError {
    /// The 1-based number of the point missed by the most pixels.
    pub fn worst_point(&self) -> usize {
        self.points
            .iter()
            .enumerate()
            .fold((0, f64::NEG_INFINITY), |(at, most), (i, p)| {
                if p.px > most { (i, p.px) } else { (at, most) }
            })
            .0
            + 1
    }
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Why `lens` cannot predict a pixel, or `None` when it can.
pub fn lens_refused(lens: &Intrinsics) -> Option<String> {
    let finite = lens
        .focal
        .iter()
        .chain(lens.centre.iter())
        .chain(lens.distortion.iter())
        .all(|v| v.is_finite());
    if !finite {
        return Some("the lens holds a value that is not a finite number".into());
    }
    if lens.focal.iter().any(|f| *f <= 0.0) {
        return Some("the lens needs a positive focal length in pixels on both axes".into());
    }
    if lens.at.contains(&0) {
        return Some("the lens names no frame size its calibration holds for".into());
    }
    None
}

/// `point`, metres in the base frame, in the frame of a camera standing at `camera`.
pub fn in_camera(camera: &Pose, point: [f64; 3]) -> [f64; 3] {
    unrotate(camera.rotation, minus(point, camera.at))
}

/// How far the camera mounting frame `camera` (camera-to-base) and `lens` miss each of
/// `sightings`, or why no such answer can be given.
pub fn pose_error(
    camera: &Pose,
    lens: &Intrinsics,
    sightings: &[Sighting],
) -> Result<PoseError, String> {
    if !camera.valid() {
        return Err("The mounting frame is not a finite rigid pose".into());
    }
    if let Some(why) = lens_refused(lens) {
        return Err(format!("The pose error cannot be computed: {why}"));
    }
    if sightings.len() < MIN_POINTS {
        return Err(format!(
            "A pose error needs at least {MIN_POINTS} reference points; {} captured",
            sightings.len()
        ));
    }
    let spans = sightings.iter().enumerate().any(|(i, a)| {
        sightings.iter().enumerate().skip(i + 1).any(|(j, b)| {
            sightings.iter().skip(j + 1).any(|c| {
                norm(cross(minus(b.base, a.base), minus(c.base, a.base))) / 2.0 > MIN_SPAN_M2
            })
        })
    });
    if !spans {
        return Err(
            "The reference points are collinear, so they cannot fix the turn about their line"
                .into(),
        );
    }
    let mut points = Vec::with_capacity(sightings.len());
    for (index, s) in sightings.iter().enumerate() {
        let number = index + 1;
        if s.size.contains(&0) {
            return Err(format!("Reference point {number} was marked in a frame of no size"));
        }
        let inside = s.pixel.iter().all(|v| v.is_finite())
            && (0.0..=f64::from(s.size[0])).contains(&s.pixel[0])
            && (0.0..=f64::from(s.size[1])).contains(&s.pixel[1]);
        if !inside {
            return Err(format!(
                "Reference point {number} is marked at ({:.1}, {:.1}) px, outside its {}×{} frame",
                s.pixel[0], s.pixel[1], s.size[0], s.size[1]
            ));
        }
        if s.base.iter().any(|v| !v.is_finite()) {
            return Err(format!("Reference point {number} is surveyed at no finite place"));
        }
        let k = lens.scaled_to(s.size);
        let seen = in_camera(camera, s.base);
        let Some(predicted) = k.project(seen) else {
            return Err(format!(
                "Reference point {number} lies behind the camera in this mounting frame, so the \
                 camera cannot have seen it there"
            ));
        };
        let px = ((predicted[0] - s.pixel[0]).powi(2) + (predicted[1] - s.pixel[1]).powi(2)).sqrt();
        // The marked pixel's line of sight, carried to the point's own depth.
        let ray = k.ray(s.pixel);
        let marked = [ray[0] * seen[2], ray[1] * seen[2], seen[2]];
        points.push(PointError {
            predicted,
            px,
            m: norm(minus(marked, seen)),
            depth_m: seen[2],
        });
    }
    let worst_px = points.iter().map(|p| p.px).fold(0.0, f64::max);
    let worst_m = points.iter().map(|p| p.m).fold(0.0, f64::max);
    let rms_px = (points.iter().map(|p| p.px * p.px).sum::<f64>() / points.len() as f64).sqrt();
    Ok(PoseError {
        points,
        worst_px,
        worst_m,
        rms_px,
    })
}

/// The most steps [`fit`] takes.
pub const FIT_STEPS: usize = 100;

/// A camera-to-base pose fitted to the reference points, and how it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// The fitted camera-to-base pose.
    pub camera: Pose,
    /// How far the fitted pose misses each reference point.
    pub error: PoseError,
    /// How far the fit moved the camera from the mounting frame it started from, metres.
    pub moved_m: f64,
    /// How far it turned it, degrees.
    pub turned_deg: f64,
}

/// The pixel misses of `camera` at `sightings`, two per point (u then v), or `None` when a point
/// lies behind the camera.
fn residuals(camera: &Pose, lens: &Intrinsics, sightings: &[Sighting]) -> Option<Vec<f64>> {
    let mut out = Vec::with_capacity(sightings.len() * 2);
    for s in sightings {
        let predicted = lens.scaled_to(s.size).project(in_camera(camera, s.base))?;
        out.push(predicted[0] - s.pixel[0]);
        out.push(predicted[1] - s.pixel[1]);
    }
    Some(out)
}

/// `camera` turned by the small rotation vector `step[0..3]` (radians, about the base axes) and
/// moved by `step[3..6]` (metres).
fn stepped(camera: &Pose, step: &[f64; 6]) -> Pose {
    let r = [step[0], step[1], step[2]];
    let angle = norm(r);
    let rotation = if angle > 0.0 {
        let turn = super::model::about(r.map(|v| v / angle), angle.to_degrees());
        super::model::normalized(super::model::multiply(turn, camera.rotation))
    } else {
        camera.rotation
    };
    Pose {
        at: [
            camera.at[0] + step[3],
            camera.at[1] + step[4],
            camera.at[2] + step[5],
        ],
        rotation,
    }
}

/// Solves the 6 × 6 system `a x = b` by elimination with partial pivoting; `None` when it is
/// singular.
fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let pivot = (col..6).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-300 || !a[pivot][col].is_finite() {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..6 {
            let k = a[row][col] / a[col][col];
            for c in col..6 {
                a[row][c] -= k * a[col][c];
            }
            b[row] -= k * b[col];
        }
    }
    let mut x = [0.0; 6];
    for row in (0..6).rev() {
        let rest: f64 = (row + 1..6).map(|c| a[row][c] * x[c]).sum();
        x[row] = (b[row] - rest) / a[row][row];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// Fits the camera-to-base pose to `sightings`, starting from the mounting frame `start`, by
/// damped least squares (Levenberg–Marquardt) on the pixel misses. The same refusals as
/// [`pose_error`] apply, and a fit that would carry a point behind the camera is not taken.
pub fn fit(start: &Pose, lens: &Intrinsics, sightings: &[Sighting]) -> Result<Fit, String> {
    pose_error(start, lens, sightings)?;
    let cost = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let mut pose = *start;
    let mut r0 = residuals(&pose, lens, sightings)
        .ok_or("A reference point lies behind the camera in its mounting frame")?;
    let mut damping = 1e-3;
    const H: f64 = 1e-7;
    for _ in 0..FIT_STEPS {
        let mut jacobian = vec![[0.0f64; 6]; r0.len()];
        for k in 0..6 {
            let mut step = [0.0; 6];
            step[k] = H;
            let Some(rk) = residuals(&stepped(&pose, &step), lens, sightings) else {
                return Err("The fit reached a pose that leaves a reference point behind it".into());
            };
            for (row, (a, b)) in jacobian.iter_mut().zip(rk.iter().zip(&r0)) {
                row[k] = (a - b) / H;
            }
        }
        let mut normal = [[0.0f64; 6]; 6];
        let mut gradient = [0.0f64; 6];
        for (row, r) in jacobian.iter().zip(&r0) {
            for i in 0..6 {
                gradient[i] -= row[i] * r;
                for j in 0..6 {
                    normal[i][j] += row[i] * row[j];
                }
            }
        }
        let mut taken = false;
        while damping < 1e12 {
            let mut damped = normal;
            for (i, line) in damped.iter_mut().enumerate() {
                line[i] += damping * (normal[i][i] + 1e-12);
            }
            let Some(step) = solve6(damped, gradient) else {
                damping *= 10.0;
                continue;
            };
            let candidate = stepped(&pose, &step);
            if let Some(r) = residuals(&candidate, lens, sightings)
                && cost(&r) < cost(&r0)
            {
                pose = candidate;
                r0 = r;
                damping = (damping / 10.0).max(1e-12);
                taken = !(norm([step[0], step[1], step[2]]) < 1e-12
                    && norm([step[3], step[4], step[5]]) < 1e-12);
                break;
            }
            damping *= 10.0;
        }
        if !taken {
            break;
        }
    }
    let error = pose_error(&pose, lens, sightings)?;
    let dot: f64 = (0..4).map(|i| pose.rotation[i] * start.rotation[i]).sum();
    Ok(Fit {
        camera: pose,
        error,
        moved_m: norm(minus(pose.at, start.at)),
        turned_deg: (2.0 * dot.abs().min(1.0).acos()).to_degrees(),
    })
}

/// The pose of `camera` in the frame `frame` places: what, composed after `frame`, gives
/// `camera`. A fitted camera-to-base pose read in the placement's frame is the installation's
/// pose calibration.
pub fn relative(frame: &Pose, camera: &Pose) -> Pose {
    let back = [
        -frame.rotation[0],
        -frame.rotation[1],
        -frame.rotation[2],
        frame.rotation[3],
    ];
    Pose {
        at: unrotate(frame.rotation, minus(camera.at, frame.at)),
        rotation: super::model::normalized(super::model::multiply(back, camera.rotation)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera 1 m above the base origin looking straight down: half a turn about +X, so its
    /// +Z (forward) is the base's −Z, its +X the base's +X and its +Y (down the picture) the
    /// base's −Y.
    fn overhead() -> Pose {
        Pose {
            at: [0.0, 0.0, 1.0],
            rotation: [1.0, 0.0, 0.0, 0.0],
        }
    }

    /// fx = fy = 800 px, centre (320, 240), calibrated at 640×480, no distortion.
    fn lens() -> Intrinsics {
        Intrinsics {
            focal: [800.0, 800.0],
            centre: [320.0, 240.0],
            at: [640, 480],
            distortion: [0.0, 0.0],
        }
    }

    fn seen(base: [f64; 3], pixel: [f64; 2]) -> Sighting {
        Sighting {
            base,
            pixel,
            size: [640, 480],
        }
    }

    /// By hand: (0.1, 0, 0) is 1 m in front of the camera and 0.1 m right: u = 320 + 800 × 0.1
    /// = 400. (0, 0.1, 0) is 0.1 m up the picture: v = 240 − 80 = 160. Marked 8 px right of
    /// 400, the miss is 8 px, and 8 / 800 × 1 m = 10 mm across the line of sight.
    #[test]
    fn an_overhead_camera_misses_a_point_marked_eight_pixels_off_by_ten_millimetres() {
        let exact = [
            seen([0.0, 0.0, 0.0], [320.0, 240.0]),
            seen([0.1, 0.0, 0.0], [400.0, 240.0]),
            seen([0.0, 0.1, 0.0], [320.0, 160.0]),
        ];
        let none = pose_error(&overhead(), &lens(), &exact).expect("three points");
        assert!(none.worst_px < 1e-9 && none.worst_m < 1e-12, "{none:?}");
        assert!((none.points[1].depth_m - 1.0).abs() < 1e-12);

        let mut off = exact;
        off[1].pixel = [408.0, 240.0];
        let e = pose_error(&overhead(), &lens(), &off).expect("three points");
        assert!((e.points[1].predicted[0] - 400.0).abs() < 1e-9);
        assert!((e.worst_px - 8.0).abs() < 1e-9, "{e:?}");
        assert!((e.worst_m - 0.010).abs() < 1e-12, "{e:?}");
        assert!((e.rms_px - (64.0f64 / 3.0).sqrt()).abs() < 1e-9);
        assert_eq!(e.worst_point(), 2);

        // The same marks in a half-size frame: the lens is scaled, so the miss halves in pixels
        // and stays 10 mm.
        let half: Vec<Sighting> = off
            .iter()
            .map(|s| Sighting {
                pixel: [s.pixel[0] / 2.0, s.pixel[1] / 2.0],
                size: [320, 240],
                ..*s
            })
            .collect();
        let h = pose_error(&overhead(), &lens(), &half).expect("three points");
        assert!((h.worst_px - 4.0).abs() < 1e-9 && (h.worst_m - 0.010).abs() < 1e-12);
    }

    #[test]
    fn too_few_collinear_behind_and_outside_are_each_refused_by_name() {
        let a = seen([0.0, 0.0, 0.0], [320.0, 240.0]);
        let b = seen([0.1, 0.0, 0.0], [400.0, 240.0]);
        let few = pose_error(&overhead(), &lens(), &[a, b]).unwrap_err();
        assert!(few.contains("at least 3"), "{few}");
        let line = pose_error(&overhead(), &lens(), &[a, b, seen([0.2, 0.0, 0.0], [480.0, 240.0])])
            .unwrap_err();
        assert!(line.contains("collinear"), "{line}");
        let behind = pose_error(
            &overhead(),
            &lens(),
            &[a, b, seen([0.0, 0.1, 2.0], [320.0, 160.0])],
        )
        .unwrap_err();
        assert!(behind.starts_with("Reference point 3 lies behind"), "{behind}");
        let outside = pose_error(
            &overhead(),
            &lens(),
            &[a, b, seen([0.0, 0.1, 0.0], [700.0, 160.0])],
        )
        .unwrap_err();
        assert!(outside.contains("outside its 640×480 frame"), "{outside}");
        let mut blind = lens();
        blind.focal[1] = 0.0;
        let refused = pose_error(&overhead(), &blind, &[a, b, a]).unwrap_err();
        assert!(refused.contains("positive focal length"), "{refused}");
    }

    /// By hand: the true camera stands 10 mm along +X of the mounting frame, still 1 m above the
    /// base looking down. Each point then shows 800 × 0.01 = 8 px left of where the mounting
    /// frame puts it: (0, 0, 0) at u = 312, (0.1, 0, 0) at 392, (0, 0.1, 0) at (312, 160) and
    /// (0.1, 0.1, 0) at (392, 160). The fit finds the 10 mm, misses nothing, and the
    /// installation's calibration read in the mounting frame is that 10 mm move.
    #[test]
    fn the_fit_finds_a_ten_millimetre_shift_from_four_marked_points() {
        let marks = [
            seen([0.0, 0.0, 0.0], [312.0, 240.0]),
            seen([0.1, 0.0, 0.0], [392.0, 240.0]),
            seen([0.0, 0.1, 0.0], [312.0, 160.0]),
            seen([0.1, 0.1, 0.0], [392.0, 160.0]),
        ];
        let before = pose_error(&overhead(), &lens(), &marks).expect("four points");
        assert!((before.worst_px - 8.0).abs() < 1e-9);
        let fitted = fit(&overhead(), &lens(), &marks).expect("a fit");
        assert!(fitted.error.worst_px < 1e-6, "{fitted:?}");
        let [x, y, z] = fitted.camera.at;
        assert!((x - 0.010).abs() < 1e-7 && y.abs() < 1e-7 && (z - 1.0).abs() < 1e-7, "{fitted:?}");
        assert!((fitted.moved_m - 0.010).abs() < 1e-7 && fitted.turned_deg < 1e-4);
        // Read in the mounting frame (camera +X is base +X), the calibration is 10 mm along +X.
        let calibration = relative(&overhead(), &fitted.camera);
        assert!((calibration.at[0] - 0.010).abs() < 1e-7, "{calibration:?}");
        assert!(calibration.at[1].abs() < 1e-7 && calibration.at[2].abs() < 1e-7);
        let back = overhead().compose(&calibration);
        assert!(norm(minus(back.at, fitted.camera.at)) < 1e-12);
    }
}
