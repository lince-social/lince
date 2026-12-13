//! Horizontal drag at the actual lever arm. Air speed is imposed in the fixed frame.
//! The optional porous enclosure is a lumped pressure-loss model. Neither
//! relative bob velocity nor spatial wake interactions are inferred from geometry.
mod revision;
mod search;
pub use revision::Change;
pub use search::{Campaign, Proposal, compare};
use serde::{Deserialize, Serialize};

use super::goals::{Constraint, Score, Unit, Verdict};
use super::runtime::{Motion, Pendulum};
use super::{Digest, digest};

const MS: u64 = 1_000_000;
const DT: f64 = 0.001;
const ANGLE: f64 = 3.0_f64.to_radians();
const RATE: f64 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gust {
    Reference,
    Reversed,
    Shifted,
}

impl Gust {
    pub fn speed(self, ms: u64) -> f64 {
        let shift = if self == Self::Shifted { 310 } else { 0 };
        let u = if ms >= 10_000 {
            0.0
        } else if ms < 4000 + shift {
            8.0
        } else if ms < 6000 + shift {
            10.0
        } else {
            6.0
        };
        if self == Self::Reversed { -u } else { u }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Design {
    pub model: Pendulum,
    pub area_m2: f64,
    pub drag: f64,
    pub pivot_m: [f64; 2],
    /// Bidirectional screen in a fixed support, independent of the moving bob.
    /// The total pressure drop is K times the dynamic pressure inside.
    #[serde(default)]
    pub screen_loss: f64,
}

impl Default for Design {
    fn default() -> Self {
        Self {
            model: Pendulum::default(),
            area_m2: 0.01,
            drag: 1.0,
            pivot_m: [0.; 2],
            screen_loss: 0.,
        }
    }
}

impl Design {
    fn validate(self) -> Result<(), String> {
        let p = self.model;
        if !(0.0005..=0.1).contains(&self.area_m2)
            || !(0.0..=9.0).contains(&self.screen_loss)
            || !(0.1..=2.0).contains(&self.drag)
            || !(0.25..=4.0).contains(&p.mass_kg)
            || !(0.3..=2.0).contains(&p.length_m)
            || !(0.0..=1.0).contains(&p.damping)
            || p.gravity != 9.81
            || !(0.0..=0.1).contains(&self.pivot_m[0].hypot(self.pivot_m[1]))
        {
            return Err("unsupported bob, reference direction or anchor".into());
        }
        Ok(())
    }

    // The declared projected area belongs to a spherical bob. The projection is invariant
    // to rotation. Torque still changes with the angle of the lever arm.
    pub fn force(self, u: f64) -> f64 {
        // Equate the upstream head to the local head plus the screen loss.
        // This model is only for a fully enclosed path with no bypass.
        0.6 * self.drag * self.area_m2 * u * u.abs() / (1. + self.screen_loss)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Passive,
    Motion,
    Design,
    Open,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Metrics {
    pub angle_rad: f64,
    pub angle_at_ns: u64,
    pub rate_rad_s: f64,
    pub rate_at_ns: u64,
    pub angle_bound: f64,
    pub rate_bound: f64,
    pub work_j: f64,
    pub free: bool,
    pub feasible: bool,
    pub interventions: u32,
    pub last: Motion,
    pub swap_ns: Option<u64>,
    pub change: Option<Change>,
    pub trace: Vec<(u64, f64, f64, f64)>,
}

pub fn simulate(
    design: Design,
    gust: Gust,
    torque: impl FnMut(f64, f64, f64) -> f64,
) -> Result<Metrics, String> {
    let mut command = torque;
    trial(design, None, gust, |_, a, v, u| command(a, v, u), false)
}

fn trial(
    mut d: Design,
    swap: Option<(revision::Prepared, Digest, u64)>,
    gust: Gust,
    mut torque: impl FnMut(Design, f64, f64, f64) -> f64,
    trace: bool,
) -> Result<Metrics, String> {
    d.validate()?;
    let mut state = Motion::default();
    let mut m = Metrics {
        angle_rad: 0.,
        angle_at_ns: 0,
        rate_rad_s: 0.,
        rate_at_ns: 0,
        angle_bound: 0.,
        rate_bound: 0.,
        work_j: 0.,
        free: false,
        feasible: false,
        interventions: 0,
        last: state,
        swap_ns: None,
        change: None,
        trace: Vec::with_capacity(if trace { 100 } else { 0 }),
    };
    let mut applied = 0.;
    for i in 0..10_000_u64 {
        if let Some((prepared, grant, step)) = swap
            && i == step
        {
            let change = prepared.apply(&mut d, &mut state, grant, i)?;
            m.swap_ns = Some(change.at_ns);
            m.work_j += change.work_j.abs();
            m.change = Some(change);
            // Include both limits of an instantaneous velocity change.
            if i >= 2000 && state.rate.abs() > m.rate_rad_s {
                m.rate_at_ns = i * MS;
                m.rate_rad_s = state.rate.abs();
            }
        }
        let u = gust.speed(i);
        if i % 20 == 0 {
            let raw = torque(d, state.angle, state.rate, u);
            if !raw.is_finite() {
                return Err("nonfinite torque".into());
            }
            applied = raw.clamp(-0.5, 0.5);
            m.interventions += u32::from(applied != 0.);
        }
        let p = d.model;
        let before = state;
        let force = d.force(u);
        let wind = force * p.length_m * state.angle.cos();
        m.work_j += p.step_metered(&mut state, wind + applied, applied, MS)?;
        if i >= 1999 {
            let ns = (i + 1) * MS;
            if i == 1999 || state.angle.abs() > m.angle_rad {
                m.angle_rad = state.angle.abs();
                m.angle_at_ns = ns;
            }
            if i == 1999 || state.rate.abs() > m.rate_rad_s {
                m.rate_rad_s = state.rate.abs();
                m.rate_at_ns = ns;
            }
            if i >= 2000 {
                // Dissipative damping cannot increase speed. Bound acceleration throughout
                // this step, then use the nearer endpoint to enclose unsampled extrema.
                let inertia = p.mass_kg * p.length_m.powi(2);
                let a =
                    (p.mass_kg * p.gravity * p.length_m + force.abs() * p.length_m + applied.abs())
                        / inertia;
                let v = before.rate.abs() + a * DT;
                m.angle_bound = m.angle_bound.max(v * DT * 0.5);
                m.rate_bound = m.rate_bound.max((a + p.damping * v / inertia) * DT * 0.5);
            }
        }
        if trace && i % 100 == 99 {
            m.trace
                .push(((i + 1) * MS, state.angle, state.rate, applied));
        }
    }
    m.last = state;
    d.model.impulse(&mut state, 0.20)?;
    let mut moved = false;
    for _ in 0..5000 {
        let prev = state;
        d.model.step(&mut state, 0., MS)?;
        moved |= (state.angle - m.last.angle).abs() > 1e-4;
        m.free |= moved && prev.rate * state.rate <= 0. && prev.rate != state.rate;
    }
    m.feasible =
        m.angle_rad + m.angle_bound < ANGLE && m.rate_rad_s + m.rate_bound < RATE && m.free;
    Ok(m)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Alternative {
    pub mode: Mode,
    pub design: Design,
    pub gains: [f64; 2],
    pub results: Vec<Metrics>,
    pub score: Score,
    /// Number of reference runs before freezing this pair.
    pub evaluated: u32,
}

fn grade(task: Digest, mode: Mode, d: Design, results: &[Metrics]) -> Score {
    let mut checks = Vec::new();
    let mut error = 0_f64;
    let mut work = 0.;
    for (i, m) in results.iter().enumerate() {
        for (name, unit, worst, at_ns, uncertainty, limit) in [
            (
                "deflection",
                Unit::Radian,
                m.angle_rad,
                m.angle_at_ns,
                m.angle_bound,
                ANGLE,
            ),
            (
                "speed",
                Unit::RadianPerSecond,
                m.rate_rad_s,
                m.rate_at_ns,
                m.rate_bound,
                RATE,
            ),
            (
                "locked",
                Unit::Count,
                if m.free { 0. } else { 1. },
                15_000 * MS,
                0.,
                1.,
            ),
        ] {
            let verdict = if worst >= limit {
                Verdict::Fail
            } else if worst + uncertainty >= limit {
                Verdict::Unresolved
            } else {
                Verdict::Pass
            };
            checks.push(Constraint {
                name: name.into(),
                unit,
                worst: Some(worst),
                at_ns,
                verdict,
                source: format!("fixed gravity observer / gust {i}"),
            });
        }
        error = error.max(m.angle_rad + m.angle_bound);
        work += m.work_j;
    }
    Score {
        task,
        checks,
        objectives: [
            error,
            work,
            d.model.mass_kg,
            f64::from(u8::from(d != Design::default())) + f64::from(u8::from(d.screen_loss > 0.)),
            f64::from(u8::from(matches!(mode, Mode::Motion | Mode::Open))),
        ],
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub candidates: Vec<Alternative>,
    pub frontier: Vec<usize>,
    pub simulated_steps: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clock {
    pub period_s: f64,
    pub amplitude_rad: f64,
    pub periods: Vec<f64>,
    pub peaks: Vec<f64>,
    pub drift_s: f64,
    pub frame_peak_rad: f64,
    pub frame_peak_rate: f64,
    pub frame_angle_bound: f64,
    pub frame_rate_bound: f64,
    pub simulated_steps: u64,
    /// Sampled for viewing only. Tick, frame, bob and calibrated no-wind bob.
    pub trace: Vec<(u64, f64, f64, f64)>,
    pub working: bool,
}

fn crossings(samples: &[f64]) -> Vec<f64> {
    samples
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| {
            (w[0] <= 0.0 && w[1] > 0.0).then(|| (i as f64 - w[0] / (w[1] - w[0])) * DT)
        })
        .collect()
}

/// Calibrated escapement cancels viscous loss. The frame is suspended separately, with a
/// 50 mm offset from its pivot to the clock suspension. The clock measures relative angle.
pub fn clock(locked: bool) -> Result<Clock, String> {
    clock_at(locked, None)
}

/// Add an exact, already integrated observation for a synchronized study.
/// Sampling must never perturb calibration, forces or step count.
pub(super) fn clock_at(locked: bool, marker_ns: Option<u64>) -> Result<Clock, String> {
    let pendulum = Pendulum {
        damping: 0.,
        ..Pendulum::default()
    };
    let start = Motion {
        angle: 0.2,
        rate: 0.,
    };
    let mut bob = start;
    let mut still = Vec::with_capacity(7000);
    for _ in 0..7000 {
        still.push(bob.angle);
        pendulum.step(&mut bob, 0., MS)?;
    }
    let calibration = crossings(&still);
    if calibration.len() < 2 {
        return Err("uncalibrated clock".into());
    }
    let period_s = calibration[1] - calibration[0];
    let mut frame = Motion::default();
    let mut samples = Vec::new();
    let mut frame_peak_rad = 0_f64;
    let mut frame_peak_rate = 0_f64;
    let mut frame_angle_bound = 0_f64;
    let mut frame_rate_bound = 0_f64;
    let design = Design {
        area_m2: 0.001,
        ..Design::default()
    };
    bob = start;
    let mut baseline = start;
    let mut trace = Vec::with_capacity(224);
    let end = 2000 + (period_s * 10. / DT).ceil() as u64;
    if marker_ns.is_some_and(|t| !t.is_multiple_of(MS) || t > end * MS) {
        return Err("Clock marker is outside the integration grid".into());
    }
    for i in 0..=end {
        if i % 100 == 0 || i == end || marker_ns == Some(i * MS) {
            trace.push((i * MS, frame.angle, bob.angle, baseline.angle));
        }
        if i >= 2000 {
            samples.push(bob.angle - frame.angle);
            frame_peak_rad = frame_peak_rad.max(frame.angle.abs());
            frame_peak_rate = frame_peak_rate.max(frame.rate.abs());
        }
        if i == end {
            break;
        }
        pendulum.step(&mut baseline, 0., MS)?;
        let speed = Gust::Reference.speed(i);
        let prev = frame.rate;
        let moment = design.force(speed) * frame.angle.cos() - 2.0 * prev;
        if i >= 2000 {
            let p = design.model;
            let a = (p.gravity * p.mass_kg * p.length_m + moment.abs()) / p.inertia();
            let v = prev.abs() + a * DT;
            frame_angle_bound = frame_angle_bound.max(0.5 * v * DT);
            frame_rate_bound = frame_rate_bound.max(0.5 * (a + p.damping * v / p.inertia()) * DT);
        }
        design.model.step(&mut frame, moment, MS)?;
        if !locked {
            let accel = 0.05 * (frame.rate - prev) / DT;
            let moment = -accel * bob.angle.cos();
            pendulum.step(&mut bob, moment, MS)?;
        } else {
            bob = frame;
        }
    }
    let times = crossings(&samples);
    let periods: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let mut peaks = Vec::new();
    for t in times.windows(2) {
        let slice = &samples[(t[0] / DT).ceil() as usize..=(t[1] / DT).floor() as usize];
        peaks.push(slice.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        peaks.push(slice.iter().copied().fold(f64::INFINITY, f64::min));
    }
    let drift_s = (periods.iter().sum::<f64>() - periods.len() as f64 * period_s).abs();
    let working = periods.len() >= 9
        && periods.iter().all(|p| (p / period_s - 1.).abs() <= 0.01)
        && peaks.iter().enumerate().all(|(i, p)| {
            (p - if i % 2 == 0 {
                start.angle
            } else {
                -start.angle
            })
            .abs()
                <= 0.05 * start.angle
        })
        && drift_s < 0.05 * period_s
        && frame_peak_rad + frame_angle_bound < ANGLE
        && frame_peak_rate + frame_rate_bound < RATE;
    Ok(Clock {
        period_s,
        amplitude_rad: start.angle,
        periods,
        peaks,
        drift_s,
        frame_peak_rad,
        frame_peak_rate,
        frame_angle_bound,
        frame_rate_bound,
        // Calibration plus independent still-air reference, driven frame and bob.
        simulated_steps: 7000 + end * if locked { 2 } else { 3 },
        trace,
        working,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bidirectional_screen_reduces_dynamic_pressure_without_changing_the_gust() {
        let bare = Design::default();
        let screen = Design {
            screen_loss: 3.,
            ..bare
        };
        for gust in [Gust::Reference, Gust::Shifted, Gust::Reversed] {
            let speed = gust.speed(4200);
            assert_eq!(screen.force(speed), bare.force(speed) * 0.25);
            let m = simulate(screen, gust, |_, _, _| 0.).unwrap();
            assert_eq!(m.work_j, 0.);
            assert!(m.free);
        }
        assert!(
            simulate(
                Design {
                    screen_loss: -1.,
                    ..bare
                },
                Gust::Reference,
                |_, _, _| 0.
            )
            .is_err()
        );
    }

    #[test]
    fn gusts_and_withdrawal_use_the_original_axis() {
        let d = Design::default();
        for (t, f) in [(3999, 0.384), (4000, 0.600), (6000, 0.216), (10000, 0.)] {
            assert!((d.force(Gust::Reference.speed(t)) - f).abs() < 1e-12);
        }
        let c = compare(&[Mode::Passive, Mode::Motion, Mode::Design, Mode::Open]).unwrap();
        assert!(!c.candidates[0].score.feasible());
        assert!(c.candidates[2].score.feasible());
        assert_eq!(c.candidates[3].results[0].swap_ns, Some(4_000_000_000));
        assert!(
            c.candidates
                .iter()
                .all(|a| a.results.iter().all(|r| r.free))
        );
        assert!(!clock(true).unwrap().working);
    }
}
