//! **Calibrate sensor** (Ailuros 16 "A Workspace on the table":
//! `institute/trails/ailuros/16-sensing.lingua`, the first Rust implementation checkbox): how far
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
}
