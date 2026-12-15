//! The policy only sees the pre-decision observation. The scorer, which
//! sees each RK4 step, cannot change either the observation or the action.
use crate::geist::runtime::{Decision, Motion, Pendulum, Policy, Torque};
use serde::{Deserialize, Serialize};

use super::Report;

pub const PERIOD_NS: u64 = 20_000_000;
pub const DECISIONS: usize = 1_000;
pub const TARGETS: [u8; 3] = [10, 20, 30];
const LIMIT: f64 = std::f64::consts::FRAC_PI_4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Pulse {
    Pass,
    Negative,
    Positive,
}

impl Pulse {
    pub const ALL: [Self; 3] = [Self::Pass, Self::Negative, Self::Positive];

    pub fn torque(self) -> f64 {
        [0.0, -0.5, 0.5][self as usize]
    }

    pub fn decision(self) -> Decision<Torque> {
        match self {
            Self::Pass => Decision::Pass,
            _ => Decision::Apply(Torque(self.torque())),
        }
    }
}

pub fn decode(scores: [f32; 3], mask: [bool; 3]) -> Result<Pulse, &'static str> {
    if !mask[0] || !scores.iter().all(|s| s.is_finite()) {
        return Err("non-finite logits or missing Pass");
    }
    let mut best = 0;
    for i in 1..3 {
        if mask[i] && scores[i] > scores[best] {
            best = i;
        }
    }
    Ok(Pulse::ALL[best])
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Observation {
    pub motion: Motion,
    pub target_rad: f64,
    pub elapsed_ns: Option<u64>,
    pub mask: [bool; 3],
}

impl Observation {
    /// The first four entries are also the entire four-input schema.
    pub fn features(self) -> [f32; 6] {
        let (s, c) = self.motion.angle.sin_cos();
        [
            s as f32,
            c as f32,
            (self.motion.rate * 0.5) as f32,
            (self.target_rad / std::f64::consts::FRAC_PI_6) as f32,
            self.elapsed_ns.unwrap_or(u64::MAX).min(5_000_000_000) as f32 / 5e9,
            u8::from(self.mask[1] || self.mask[2]) as f32,
        ]
    }
}

pub fn teacher(o: Observation) -> Pulse {
    let deficit = 9.81 * (o.motion.angle.cos() - o.target_rad.cos()) - 0.5 * o.motion.rate.powi(2);
    let choice = if o.motion.rate < 0.0 {
        Pulse::Negative
    } else {
        Pulse::Positive
    };
    if deficit > 0.0 && o.mask[choice as usize] {
        choice
    } else {
        Pulse::Pass
    }
}

pub struct Energy;
impl Policy<Observation, Torque> for Energy {
    type Memory = ();
    type Error = &'static str;

    fn decide(&self, o: &Observation, _: &mut ()) -> Result<Decision<Torque>, Self::Error> {
        if !o.mask[0] || !o.features().iter().all(|x| x.is_finite()) {
            return Err("invalid hinge observation");
        }
        Ok(teacher(*o).decision())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Split {
    Train,
    Validation,
    Final,
    Regression,
    Stress,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Start {
    pub seed: u64,
    pub split: Split,
    pub motion: Motion,
    pub target_degrees: u8,
}

impl Start {
    pub fn rest(target_degrees: u8) -> Self {
        Self {
            seed: 0,
            split: Split::Regression,
            motion: Motion::default(),
            target_degrees,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub enum Conditions {
    #[default]
    Nominal,
    Delayed,
    Heavy,
    Damped,
    Gust,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Frame {
    pub at_ns: u64,
    pub duration_ns: u64,
    pub observation: Observation,
    pub requested: Pulse,
    pub accepted: bool,
    pub applied_nm: f64,
    pub before: Motion,
    pub after: Motion,
    pub work_j: f64,
    pub reward: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Episode {
    pub start: Start,
    pub conditions: Conditions,
    pub frames: Vec<Frame>,
    pub score: Score,
}

impl Episode {
    /// Validate a complete fixed-cadence capture before either trainer
    /// converts it to f32. Compare the original solver readings first so
    /// rounding cannot hide a gap, reset or misaligned observation.
    pub(super) fn validate_capture(&self) -> Result<(), String> {
        let count = self.frames.len();
        if !TARGETS.contains(&self.start.target_degrees)
            || !(1..=DECISIONS).contains(&count)
            || count != usize::from(self.score.decisions)
            || (!self.score.terminal_failure && count != DECISIONS)
            || !self.start.motion.rate.is_finite()
            || !self.start.motion.angle.is_finite()
        {
            return Err("incomplete swing capture".into());
        }
        let mut state = self.start.motion;
        let mut previous = state;
        let mut last_active = None;
        for (i, f) in self.frames.iter().enumerate() {
            let at = i as u64 * PERIOD_NS;
            let observed = if matches!(self.conditions, Conditions::Delayed) { previous } else { state };
            let partial_end = self.score.terminal_failure && i + 1 == count;
            if f.at_ns != at
                || (!partial_end && f.duration_ns != PERIOD_NS)
                || !(1..=PERIOD_NS).contains(&f.duration_ns)
                || f.before != state
                || !f.after.angle.is_finite()
                || !f.after.rate.is_finite()
                || f.observation.motion != observed
                || f.observation.target_rad != f64::from(self.start.target_degrees).to_radians()
                || f.observation.elapsed_ns != last_active.map(|t: u64| at - t)
                || !f.observation.mask[0]
                || !f.applied_nm.is_finite()
                || f.applied_nm.abs() > Pulse::Positive.torque()
                || (f.accepted && (!f.observation.mask[f.requested as usize]
                    || f.applied_nm != f.requested.torque()))
                || !f.work_j.is_finite()
                || f.work_j < 0.
                || !f.reward.is_finite()
            {
                return Err(format!("invalid swing capture at decision {i}"));
            }
            if f.applied_nm != 0. {
                last_active = Some(at);
            }
            previous = state;
            state = f.after;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Peak {
    pub at_s: f64,
    pub angle_deg: f64,
    pub crossed_center: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Score {
    pub feasible: bool,
    pub active_ms: u32,
    pub work_j: f64,
    pub max_deg: f64,
    pub overshoot_deg: f64,
    pub settled_at_s: Option<f64>,
    pub peaks: Vec<Peak>,
    pub steps: u32,
    pub decisions: u16,
    pub rejected: u16,
    pub terminal_failure: bool,
}

struct Scorer {
    last_moving: Option<(f64, Motion)>,
    last_side: f64,
    crossed: bool,
    target: f64,
    settled: Option<f64>,
    score: Score,
}

impl Scorer {
    fn new(m: Motion, target: u8) -> Self {
        Self {
            last_moving: (m.rate.abs() > 1e-6).then_some((0.0, m)),
            last_side: m.angle.signum(),
            crossed: false,
            target: target.into(),
            settled: None,
            score: Score {
                max_deg: m.angle.abs().to_degrees(),
                ..Score::default()
            },
        }
    }

    fn observe(&mut self, t: f64, m: Motion) {
        self.score.steps += 1;
        self.score.max_deg = self.score.max_deg.max(m.angle.abs().to_degrees());
        if m.angle != 0.0 {
            if self.last_side != m.angle.signum() {
                self.crossed = true;
            }
            self.last_side = m.angle.signum();
        }
        if m.rate.abs() <= 1e-6 {
            return;
        }
        if let Some((prev_t, prev)) = self.last_moving.replace((t, m))
            && prev.rate.signum() != m.rate.signum()
        {
            let span = t - prev_t;
            let w = prev.rate / (prev.rate - m.rate);
            // A plateau crossing the evaluation boundary cannot turn
            // into multiple peaks. Use its midpoint, not a long parabola.
            let (at_s, angle) = if span > 0.0021 {
                (prev_t + 0.5 * span, 0.5 * (prev.angle + m.angle))
            } else {
                (prev_t + span * w, prev.angle + 0.5 * prev.rate * span * w)
            };
            let angle_deg = angle.to_degrees();
            self.score.max_deg = self.score.max_deg.max(angle_deg.abs());
            if (angle_deg.abs() - self.target).abs() <= 2.0 {
                self.settled.get_or_insert(at_s);
            } else {
                self.settled = None;
            }
            if (12.0..=20.0).contains(&at_s) {
                self.score.peaks.push(Peak {
                    at_s,
                    angle_deg,
                    crossed_center: self.crossed,
                });
            }
            self.crossed = false;
        }
    }

    fn finish(mut self, expected_decisions: usize) -> Score {
        let peaks = &self.score.peaks;
        self.score.overshoot_deg = (self.score.max_deg - self.target).max(0.0);
        self.score.feasible = !self.score.terminal_failure
            && self.score.decisions as usize == expected_decisions
            && self.score.max_deg <= 45.0
            && peaks.len() >= 4
            && peaks
                .iter()
                .all(|p| (p.angle_deg.abs() - self.target).abs() <= 2.0)
            && peaks
                .windows(2)
                .all(|p| p[0].angle_deg * p[1].angle_deg < 0.0 && p[1].crossed_center);
        self.score.settled_at_s = self.settled;
        self.score
    }
}

/// Set capture only for demonstration, rollout or replay. Scoring retains
/// O(reversals) data even for long training batches.
pub fn trial(
    start: Start,
    conditions: Conditions,
    step_ns: u64,
    capture: bool,
    choose: impl FnMut(Observation) -> Result<Pulse, String>,
) -> Result<Episode, String> {
    trial_at_period(start, conditions, step_ns, PERIOD_NS, capture, choose)
}

/// A foreign controller retains its own cadence. The fixed twenty-second
/// horizon, solver resolutions and peak criteria are common to all policies.
pub(super) fn trial_at_period(
    start: Start,
    conditions: Conditions,
    step_ns: u64,
    period_ns: u64,
    capture: bool,
    mut choose: impl FnMut(Observation) -> Result<Pulse, String>,
) -> Result<Episode, String> {
    if !TARGETS.contains(&start.target_degrees)
        || !matches!(step_ns, 500_000 | 1_000_000)
        || !(1_000_000..=1_000_000_000).contains(&period_ns)
        || !period_ns.is_multiple_of(step_ns)
        || !start.motion.angle.is_finite()
        || start.motion.angle.abs() > LIMIT
        || !start.motion.rate.is_finite()
        || start.motion.rate.abs() > 4.0
    {
        return Err("invalid swing target, solver or initial state".into());
    }
    let model = Pendulum {
        mass_kg: if matches!(conditions, Conditions::Heavy) {
            1.4
        } else {
            1.0
        },
        damping: if matches!(conditions, Conditions::Damped) {
            0.12
        } else {
            0.05
        },
        ..Pendulum::default()
    };
    let target_rad = f64::from(start.target_degrees).to_radians();
    let target_energy = model.energy(Motion {
        angle: target_rad,
        rate: 0.0,
    });
    let mut motion = start.motion;
    let mut previous = motion;
    let mut last_active = None;
    let mut scorer = Scorer::new(motion, start.target_degrees);
    let horizon = DECISIONS as u64 * PERIOD_NS;
    let decisions = horizon.div_ceil(period_ns) as usize;
    let mut frames = Vec::with_capacity(if capture { decisions } else { 0 });
    for k in 0..decisions {
        let at_ns = k as u64 * period_ns;
        let before = motion;
        let observation = Observation {
            motion: if matches!(conditions, Conditions::Delayed) {
                previous
            } else {
                before
            },
            elapsed_ns: last_active.map(|t: u64| at_ns - t),
            target_rad,
            mask: [true; 3],
        };
        previous = before;
        let requested = choose(observation)?;
        let accepted = observation.mask[requested as usize];
        let applied = if accepted { requested } else { Pulse::Pass };
        let torque = applied.torque();
        if !accepted {
            scorer.score.rejected += 1;
        }
        if applied != Pulse::Pass {
            last_active = Some(at_ns);
        }
        let mut work = 0.0;
        let mut elapsed = 0;
        for i in 1..=period_ns.min(horizon - at_ns) / step_ns {
            let wind = if matches!(conditions, Conditions::Gust)
                && (13_500_000_000..14_000_000_000).contains(&(at_ns + elapsed))
            {
                -0.3
            } else {
                0.0
            };
            work += model.step_metered(&mut motion, torque + wind, torque, step_ns)?;
            elapsed = i * step_ns;
            scorer.observe((at_ns + elapsed) as f64 * 1e-9, motion);
            if scorer.score.max_deg > 45.0 {
                scorer.score.terminal_failure = true;
                break;
            }
        }
        let active_s = if applied == Pulse::Pass {
            0.0
        } else {
            elapsed as f64 * 1e-9
        };
        scorer.score.active_ms += if applied == Pulse::Pass {
            0
        } else {
            (elapsed / 1_000_000) as u32
        };
        scorer.score.work_j += work;
        scorer.score.decisions += 1;
        if capture {
            let error = (model.energy(motion) - target_energy).abs();
            let reward = -error * (elapsed as f64 * 1e-9)
                - 0.01 * (work + active_s)
                - if scorer.score.terminal_failure {
                    10.0
                } else {
                    0.0
                };
            frames.push(Frame {
                at_ns,
                duration_ns: elapsed,
                observation,
                requested,
                accepted,
                applied_nm: torque,
                before,
                after: motion,
                work_j: work,
                reward: reward as f32,
            });
        }
        if scorer.score.terminal_failure {
            break;
        }
    }
    let score = scorer.finish(decisions);
    if score.feasible
        && let Some(last) = frames.last_mut()
    {
        last.reward += 1.0;
    }
    Ok(Episode {
        start,
        conditions,
        frames,
        score,
    })
}

/// Manual demonstrations use exactly the same decoder and 20 ms cadence.
/// A truncated recording is never silently padded with Pass.
pub fn record(start: Start, choices: &[Pulse]) -> Result<Episode, String> {
    let mut sequence = choices.iter();
    let episode = trial(start, Conditions::Nominal, 1_000_000, true, |_| {
        sequence
            .next()
            .copied()
            .ok_or_else(|| "incomplete demonstration".into())
    })?;
    if sequence.next().is_some() {
        return Err("demonstration continues after termination".into());
    }
    Ok(episode)
}

pub(super) fn demonstrate(target: u8) -> Result<Report, String> {
    let start = Start::rest(target);
    let passive = trial(start, Conditions::Nominal, 1_000_000, false, |_| {
        Ok(Pulse::Pass)
    })?;
    let reference = trial(start, Conditions::Nominal, 1_000_000, true, |o| {
        Ok(teacher(o))
    })?;
    let mut actions = reference.frames.iter();
    let refined = trial(start, Conditions::Nominal, 500_000, false, |_| {
        actions
            .next()
            .map(|f| f.requested)
            .ok_or_else(|| "incomplete replay".into())
    })?;
    let samples: Vec<_> = reference.frames.iter().step_by(10).collect();
    Ok(Report {
        summary: format!(
            "Energy control at {target}° produced {} peaks and {:.3} J of work",
            reference.score.peaks.len(),
            reference.score.work_j,
        ),
        feasible: reference.score.feasible && refined.score.feasible,
        simulated_steps: u64::from(
            passive.score.steps + reference.score.steps + refined.score.steps,
        ),
        evidence: serde_json::json!({
            "passive": passive.score, "reference": reference.score, "half_step_replay": refined.score,
            "sample_period_ms": 200, "samples": samples,
            "actions": reference.frames.iter().map(|f| f.requested).collect::<Vec<_>>(),
        }),
        artifact: None,
        checkpoint: None,
    })
}
