//! A sampled servo. Specified effort and free speed are motor-side limits.
//! The output moves only through the spatial solve, even at a travel stop.
use super::{MateKind, Reading};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub mate: usize,
    pub target: f64,
    pub effort: f64,
    pub speed: f64,
    pub reduction: f64,
    pub backlash: f64,
    pub damping: f64,
    pub stiffness: f64,
    pub efficiency: f64,
    pub off_ns: u64,
}
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shaft {
    pub mate: usize,
    pub powered: bool,
    pub engaged: bool,
    pub limited: bool,
    /// Output-side position of the input gear, before lash.
    pub input: f64,
    pub dragged: f64,
    pub motor_effort: f64,
    pub motor_speed: f64,
    pub output_effort: f64,
    pub damping_effort: f64,
    pub power_w: f64,
    pub work_j: f64,
    pub loss_w: f64,
    pub loss_j: f64,
}
impl Drive {
    pub fn check(
        &self,
        kind: MateKind,
        limits: Option<(f64, f64)>,
        step_ns: u64,
    ) -> Result<(), String> {
        if !matches!(kind, MateKind::Revolute | MateKind::Prismatic) {
            return Err("Drive only a hinge or slide".into());
        }
        if ![
            self.effort,
            self.speed,
            self.backlash,
            self.damping,
            self.stiffness,
        ]
        .iter()
        .all(|v| (0.0..=1e8).contains(v))
            || !(1e-6..=1e6).contains(&self.reduction)
            || !(1e-6..=1.).contains(&self.efficiency)
            || self.effort > 0. && (self.speed <= 0. || self.stiffness <= 0.)
            || !self.target.is_finite()
            || step_ns == 0
            || self.off_ns % step_ns != 0
        {
            return Err("Check effort, speed, gear ratio, play, damping, stiffness, efficiency (0–1] and switch-off tick".into());
        }
        if limits.is_some_and(|(lo, hi)| self.target < lo || self.target > hi) {
            return Err("The drag comparison must fit between the stops".into());
        }
        Ok(())
    }
    pub fn initial(&self) -> Shaft {
        Shaft {
            mate: self.mate,
            dragged: self.target,
            ..Default::default()
        }
    }
    /// Advance the unloaded side no faster than its free speed. Lash has a
    /// history because this gear remains where it was on a reversal. Spring
    /// force is zero between flanks. A resisting load can back-drive the shaft.
    pub fn command(&self, previous: &Shaft, j: &Reading, at_ns: u64, dt: f64) -> Shaft {
        let powered = at_ns < self.off_ns && self.effort > 0.;
        let mut now = Shaft {
            powered,
            input: previous.input,
            work_j: previous.work_j,
            loss_j: previous.loss_j,
            ..self.initial()
        };
        now.damping_effort = -j.rate * self.damping;
        if powered {
            let span = self.speed * dt / self.reduction;
            let requested = self.target - j.q;
            let target = self.target + requested.signum() * self.backlash * 0.5;
            let move_by = (target - previous.input).clamp(-span, span);
            now.input += move_by;
            let delta = now.input - j.q;
            let spring = (delta.abs() - 0.5 * self.backlash).max(0.) * delta.signum();
            now.engaged = spring != 0.;
            let raw = spring * self.stiffness;
            let along = j.rate * raw.signum() * self.reduction;
            let factor = if along >= 0. {
                self.efficiency
            } else {
                1. / self.efficiency
            };
            let available =
                self.effort * (1. - along / self.speed).clamp(0., 1.) * self.reduction * factor;
            now.output_effort = raw.clamp(-available, available);
            now.motor_effort = now.output_effort / self.reduction / factor;
            now.motor_speed = if now.engaged {
                j.rate * self.reduction
            } else {
                move_by * self.reduction / dt
            };
            now.limited = raw.abs() > available || (target - previous.input).abs() > span;
        }
        now
    }
    /// Power delivered at the joint is signed. Reverse power is available
    /// to the electrical model only after gear losses. Viscous heat is local.
    pub fn finish(
        &self,
        now: &mut Shaft,
        before: &Reading,
        after: &Reading,
        dt: f64,
    ) -> Result<(), String> {
        let speed = (before.rate + after.rate) * 0.5;
        let power = now.output_effort * speed;
        let gear = if power >= 0. {
            power * (1. / self.efficiency - 1.)
        } else {
            -power * (1. - self.efficiency)
        };
        now.power_w = power;
        now.loss_w = gear + self.damping * speed * speed;
        now.loss_j += now.loss_w * dt;
        now.work_j += power * dt;
        if [
            now.input,
            now.output_effort,
            now.loss_j,
            now.work_j,
            now.motor_speed,
        ]
        .iter()
        .any(|v| !v.is_finite())
        {
            return Err(format!(
                "Mate {} exceeds finite drive range. Reduce the time step",
                self.mate + 1
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_has_a_dead_band_and_load_line() {
        let mut d = Drive {
            mate: 0,
            target: 1.,
            effort: 0.4,
            speed: 10.,
            reduction: 5.,
            backlash: 0.1,
            damping: 0.2,
            stiffness: 200.,
            efficiency: 0.8,
            off_ns: 1_000_000_000,
        };
        let mut j = Reading {
            mate: 0,
            q: 0.,
            rate: 0.,
            limit: false,
            axis: [0., 0., 1.],
            point_m: [0.; 3],
            free_translation_m: [0.; 3],
            free_rotation_rad: 0.,
            force_n: [0.; 3],
            moment_nm: [0.; 3],
            joint_power_w: 0.,
        };
        let a = d.command(&d.initial(), &j, 0, 0.01);
        assert!(!a.engaged);
        let b = d.command(&a, &j, 10_000_000, 0.05);
        assert!((b.output_effort - 1.6).abs() < 1e-10);
        j.rate = 1.;
        let mut c = d.command(&b, &j, 60_000_000, 0.05);
        d.finish(&mut c, &j, &j, 0.05).unwrap();
        assert!((c.power_w - 0.8).abs() < 1e-10);
        assert!((c.loss_w - 0.4).abs() < 1e-10);
        d.target = -1.;
        let reverse = d.command(&c, &j, 110_000_000, 0.01);
        assert!(reverse.output_effort > 0.);
        let off = d.command(&c, &j, d.off_ns, 0.05);
        assert_eq!(off.output_effort, 0.);
        assert_eq!(off.damping_effort, -0.2);
    }
}
