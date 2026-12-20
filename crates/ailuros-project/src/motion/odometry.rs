//! Planar path integration with synchronized encoder counters, gyro rate
//! and an independent position reference. All lengths in mm and angles
//! in radians. Positive motion is forward and positive yaw turns left.
use super::RoutePoint;
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pod {
    pub serial: String,
    pub sign: i8,
    pub gear: f64,
    pub radius: f64,
    pub ticks: u32,
    pub tolerance: f64,
    pub revision: String,
}
impl Pod {
    pub fn check(&self) -> Result<(), String> {
        if !matches!(self.sign, -1 | 1)
            || !(1e-5..=1e5).contains(&self.gear)
            || !(0.01..=10000.).contains(&self.radius)
            || self.ticks == 0
            || !(0.0..self.radius).contains(&self.tolerance)
            || [&self.serial, &self.revision]
                .iter()
                .any(|v| v.trim().is_empty() || v.len() > 128 || v.chars().any(char::is_whitespace))
        {
            return Err("Give a serial and controller revision, sign -1 or 1, positive gearing, effective radius and encoder count with a bounded radius error.".into());
        }
        Ok(())
    }
    pub fn counts_per_rad(&self) -> f64 {
        f64::from(self.sign) * self.gear * f64::from(self.ticks) / TAU
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub ns: u64,
    pub counts: [i64; 2],
    pub rate: f64,
    pub position: [f64; 3],
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fix {
    pub sample: Reading,
    pub requested: [f64; 3],
    pub estimated: [f64; 3],
    pub drift: [f64; 2],
    pub slip_mm_s: [f64; 2],
    pub bound: [f64; 2],
}
impl Fix {
    pub fn text(&self) -> String {
        format!(
            "{} ns · counts {:?} · gyro {:.6} rad/s\nRequested {:.6?} · measured/reference {:.6?} · estimated {:.6?} (mm, mm, rad)\nDrift {:.6} mm and {:.7} rad · signed slip {:.6?} mm/s · propagated errors ±{:.6} mm and ±{:.7} rad",
            self.sample.ns,
            self.sample.counts,
            self.sample.rate,
            self.requested,
            self.sample.position,
            self.estimated,
            self.drift[0],
            self.drift[1],
            self.slip_mm_s,
            self.bound[0],
            self.bound[1]
        )
    }
}
fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-8 { 1. } else { x.sin() / x }
}
fn advance(mut pose: [f64; 3], d: f64, yaw: f64) -> [f64; 3] {
    let (s, c) = (pose[2] + yaw * 0.5).sin_cos();
    let len = d * sinc(yaw * 0.5);
    pose[0] += c * len;
    pose[1] += s * len;
    pose[2] += yaw;
    pose
}
fn requested(mut pose: [f64; 3], route: &[RoutePoint], from: u64, to: u64) -> [f64; 3] {
    for (i, p) in route.iter().enumerate() {
        let lower = from.max(p.delivered).max(p.issued);
        let upper = to
            .min(p.until)
            .min(route.get(i + 1).map_or(to, |v| v.delivered));
        if upper > lower {
            let dt = (upper - lower) as f64 * 1e-9;
            pose = advance(pose, p.forward_mm_s * dt, p.yaw_rad_s * dt);
        }
    }
    pose
}
fn signed_angle(x: f64) -> f64 {
    x.sin().atan2(x.cos())
}
pub fn estimate(
    pods: &[Pod; 2],
    track: f64,
    series: &[Reading],
    route: &[RoutePoint],
    gyro_weight: f64,
    errors: [f64; 3],
    max_gap: u64,
) -> Result<Vec<Fix>, String> {
    for pod in pods {
        pod.check()?
    }
    if pods[0].serial == pods[1].serial
        || !(track > 0. && track.is_finite())
        || !(0.0..=1.).contains(&gyro_weight)
        || errors.iter().any(|&v| v < 0. || !v.is_finite())
        || !(2..=10001).contains(&series.len())
        || series[0].ns != 0
        || series
            .iter()
            .any(|s| !s.rate.is_finite() || s.position.iter().any(|v| !v.is_finite()))
        || series
            .windows(2)
            .any(|w| w[0].ns >= w[1].ns || w[1].ns - w[0].ns > max_gap)
    {
        return Err("Use distinct calibrated pods, positive track, gyro weight in 0 to 1, nonnegative uncertainty and a continuous time series from zero.".into());
    }
    let [gyro_error, position_error, yaw_error] = errors;
    let mut result = Vec::new();
    let mut fix = Fix {
        sample: series[0],
        estimated: series[0].position,
        requested: series[0].position,
        drift: [0.; 2],
        slip_mm_s: [0.; 2],
        bound: [position_error, yaw_error],
    };
    result.push(fix);
    for &s in &series[1..] {
        let prev = fix.sample;
        let dt = (s.ns - prev.ns) as f64 * 1e-9;
        let mut travel = [0.; 2];
        let mut uncertainty = [0.; 2];
        for i in 0..2 {
            let diff = s.counts[i]
                .checked_sub(prev.counts[i])
                .ok_or("Counter overflow.")?;
            if diff.unsigned_abs() > 1 << 48 {
                return Err("Resolve wheel counter rollover before integration.".into());
            }
            let pod = &pods[i];
            let delta = diff as f64 / pod.counts_per_rad();
            travel[i] = delta * pod.radius;
            uncertainty[i] = (pod.radius + pod.tolerance) / pod.counts_per_rad().abs()
                + delta.abs() * pod.tolerance;
        }
        let distance = 0.5 * (travel[0] + travel[1]);
        let wheel_turn = (travel[1] - travel[0]) / track;
        let gyro_turn = 0.5 * (s.rate + prev.rate) * dt;
        let yaw = gyro_weight * gyro_turn + (1. - gyro_weight) * wheel_turn;
        let observed = signed_angle(s.position[2] - prev.position[2]);
        if [wheel_turn, gyro_turn, observed]
            .iter()
            .any(|v| v.abs() >= std::f64::consts::PI)
        {
            return Err(format!(
                "Heading change ambiguous at {} ns. Sample more often.",
                s.ns
            ));
        }
        let (sn, cs) = (prev.position[2] + 0.5 * observed).sin_cos();
        let along = ((s.position[0] - prev.position[0]) * cs
            + (s.position[1] - prev.position[1]) * sn)
            / sinc(observed * 0.5);
        let displacement = [
            along - 0.5 * track * observed,
            along + 0.5 * track * observed,
        ];
        fix.slip_mm_s = [0, 1].map(|i| (travel[i] - displacement[i]) / dt);
        fix.estimated = advance(fix.estimated, distance, yaw);
        fix.requested = requested(fix.requested, route, prev.ns, s.ns);
        fix.sample = s;
        fix.drift = [
            (fix.estimated[0] - s.position[0]).hypot(fix.estimated[1] - s.position[1]),
            signed_angle(fix.estimated[2] - s.position[2]),
        ];
        let span = uncertainty[0] + uncertainty[1];
        fix.bound[1] += gyro_weight * gyro_error * dt + (1. - gyro_weight) * span / track;
        fix.bound[0] += 0.5 * span + distance.abs() * fix.bound[1];
        if fix
            .bound
            .iter()
            .chain(&fix.drift)
            .chain(&fix.slip_mm_s)
            .chain(&fix.estimated)
            .chain(&fix.requested)
            .any(|x| !x.is_finite())
        {
            return Err("Path or uncertainty overflow.".into());
        }
        result.push(fix)
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirrored_encoders_and_gyro_turn_in_place() {
        let pods = [-1, 1].map(|sign| Pod {
            serial: sign.to_string(),
            sign,
            gear: 2.,
            radius: 50.,
            ticks: 500,
            tolerance: 0.,
            revision: "test".into(),
        });
        // A quarter wheel turn each way gives a quarter-pi yaw.
        let yaw = TAU / 8.;
        let rows = [
            Reading {
                ns: 0,
                counts: [0; 2],
                rate: yaw,
                position: [0.; 3],
            },
            Reading {
                ns: 1_000_000_000,
                counts: [250, 250],
                rate: yaw,
                position: [0., 0., yaw],
            },
        ];
        let f = estimate(&pods, 200., &rows, &[], 0.5, [0.; 3], 1_000_000_000).unwrap()[1];
        assert!(f.drift[0] < 1e-10 && f.drift[1].abs() < 1e-10);
        assert!(f.slip_mm_s.iter().all(|v| v.abs() < 1e-9));
        assert!(f.bound[0] > 0.);
        assert!(estimate(&pods, 200., &rows, &[], 0.5, [0.; 3], 100).is_err());
    }
}
