use super::model::unrotate;
use super::{Intrinsics, Pose};

pub const MIN_POINTS: usize = 3;
pub const MIN_SPAN_M2: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sighting {
    pub base: [f64; 3],
    pub pixel: [f64; 2],
    pub size: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointError {
    pub predicted: [f64; 2],
    pub px: f64,
    pub m: f64,
    pub depth_m: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoseError {
    pub points: Vec<PointError>,
    pub worst_px: f64,
    pub worst_m: f64,
    pub rms_px: f64,
}

impl PoseError {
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

pub fn in_camera(camera: &Pose, point: [f64; 3]) -> [f64; 3] {
    unrotate(camera.rotation, minus(point, camera.at))
}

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

pub const FIT_STEPS: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub camera: Pose,
    pub error: PoseError,
    pub moved_m: f64,
    pub turned_deg: f64,
}

fn residuals(camera: &Pose, lens: &Intrinsics, sightings: &[Sighting]) -> Option<Vec<f64>> {
    let mut out = Vec::with_capacity(sightings.len() * 2);
    for s in sightings {
        let predicted = lens.scaled_to(s.size).project(in_camera(camera, s.base))?;
        out.push(predicted[0] - s.pixel[0]);
        out.push(predicted[1] - s.pixel[1]);
    }
    Some(out)
}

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

    fn overhead() -> Pose {
        Pose {
            at: [0.0, 0.0, 1.0],
            rotation: [1.0, 0.0, 0.0, 0.0],
        }
    }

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
        let calibration = relative(&overhead(), &fitted.camera);
        assert!((calibration.at[0] - 0.010).abs() < 1e-7, "{calibration:?}");
        assert!(calibration.at[1].abs() < 1e-7 && calibration.at[2].abs() < 1e-7);
        let back = overhead().compose(&calibration);
        assert!(norm(minus(back.at, fitted.camera.at)) < 1e-12);
    }
}
