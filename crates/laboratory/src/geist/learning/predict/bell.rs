//! Two seconds of the local pendulum at 50 Hz. A strike is the outward
//! crossing of the positive clapper. The neighboring bell is on the
//! negative side. Both are measured by the owner at physics resolution.
use super::{Model, Readout, Report, Row, latent_readout};
use crate::geist::runtime::{Motion, Pendulum};
use ::geist::Config;
use serde::{Deserialize, Serialize};

const DEADLINE: u8 = 100;
const INDICES: [u8; 3] = [0, 10, 25];
const STRIKE: f64 = 0.05;
const NEIGHBOR: f64 = -0.08;
const IMPULSE: f64 = 0.20;
const COOLDOWN: u8 = 10;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Bell {
    pub motion: Motion,
    pub tick: u8,
    pub first_strike_ms: Option<u16>,
    pub strikes: u8,
    pub contact: bool,
    pub last_push: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BellPlan {
    pub id: usize,
    pub pushes: [i8; 3],
}

impl BellPlan {
    fn at(self, offset: u8) -> i8 {
        match offset {
            0 => self.pushes[0],
            10 => self.pushes[1],
            25 => self.pushes[2],
            _ => 0,
        }
    }

    fn legal(self, start: Bell) -> bool {
        if self.id >= 19 || self.pushes.iter().all(|&p| p != 0) {
            return false;
        }
        let mut last = start.last_push;
        for (sign, when) in self.pushes.into_iter().zip(INDICES) {
            if sign == 0 {
                continue;
            }
            let tick = start.tick.saturating_add(when);
            if !(-1..=1).contains(&sign)
                || tick >= DEADLINE
                || last.is_some_and(|t| tick.saturating_sub(t) < COOLDOWN)
            {
                return false;
            }
            last = Some(tick);
        }
        true
    }
}

pub fn plans() -> Vec<BellPlan> {
    let mut result = Vec::with_capacity(19);
    for count in 0..=2 {
        for a in [0, -1, 1] {
            for b in [0, -1, 1] {
                for c in [0, -1, 1] {
                    let pushes = [a, b, c];
                    if pushes.iter().filter(|&&s| s != 0).count() == count {
                        result.push(BellPlan {
                            id: result.len(),
                            pushes,
                        });
                    }
                }
            }
        }
    }
    result
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct BellScore {
    pub plan: BellPlan,
    pub strikes: u8,
    pub contact: bool,
    pub first_strike_ms: Option<u16>,
    pub clearance_rad: f64,
    pub effort_nm_s: f64,
}

impl BellScore {
    pub fn feasible(self) -> bool {
        self.strikes == 1 && !self.contact && self.clearance_rad > 0.0
    }

    fn rank(self) -> (bool, u8, u16, usize) {
        (
            !self.feasible(),
            self.plan.pushes.iter().filter(|&&p| p != 0).count() as u8,
            self.first_strike_ms.unwrap_or(u16::MAX),
            self.plan.id,
        )
    }
}

impl Bell {
    fn observed(self) -> [f32; 2] {
        [
            (self.motion.angle / 0.1) as f32,
            (self.motion.rate / 0.5) as f32,
        ]
    }

    fn record(&mut self, before: f64, ms: u16) {
        if before < STRIKE && self.motion.angle >= STRIKE {
            self.strikes = self.strikes.saturating_add(1);
            self.first_strike_ms.get_or_insert(ms);
        }
        self.contact |= self.motion.angle <= NEIGHBOR;
    }

    fn step(&mut self, sign: i8, clearance: &mut f64) -> Result<Row, String> {
        let observation = self.observed();
        if self.tick >= DEADLINE || !(-1..=1).contains(&sign) {
            return Err("invalid bell action or elapsed deadline".into());
        }
        let p = Pendulum::default();
        if sign != 0 {
            if self
                .last_push
                .is_some_and(|k| self.tick.saturating_sub(k) < COOLDOWN)
            {
                return Err("bell impulse cooling down".into());
            }
            p.impulse(&mut self.motion, f64::from(sign) * IMPULSE)?;
            self.last_push = Some(self.tick);
        }
        for ms in 1..=20 {
            let before = self.motion.angle;
            p.step(&mut self.motion, 0.0, 1_000_000)?;
            self.record(before, u16::from(self.tick) * 20 + ms);
            *clearance = clearance.min(self.motion.angle - NEIGHBOR);
        }
        self.tick += 1;
        Ok(Row {
            observation,
            action: [f32::from(sign)],
            next_observation: self.observed(),
        })
    }

    fn score(self, plan: BellPlan, clearance: f64) -> BellScore {
        BellScore {
            plan,
            strikes: self.strikes,
            contact: self.contact,
            first_strike_ms: self.first_strike_ms,
            clearance_rad: clearance,
            effort_nm_s: plan.pushes.iter().filter(|&&x| x != 0).count() as f64 * IMPULSE,
        }
    }
}

fn trajectory(
    start: Bell,
    plan: BellPlan,
    mut record: impl FnMut(Row),
) -> Result<BellScore, String> {
    if start.tick >= DEADLINE
        || !plan.legal(start)
        || (start.strikes > 0) != start.first_strike_ms.is_some()
        || start
            .first_strike_ms
            .is_some_and(|ms| ms == 0 || ms > u16::from(start.tick) * 20)
        || start
            .last_push
            .is_some_and(|previous| previous >= start.tick)
        || !start.motion.angle.is_finite()
        || !start.motion.rate.is_finite()
        || start.motion.angle.abs() > 1.0
        || start.motion.rate.abs() > 2.0
    {
        return Err("invalid bell continuation".into());
    }
    let mut state = start;
    state.contact |= state.motion.angle <= NEIGHBOR;
    let mut clearance = state.motion.angle - NEIGHBOR;
    while state.tick < DEADLINE {
        let offset = state.tick - start.tick;
        record(state.step(plan.at(offset), &mut clearance)?);
    }
    Ok(state.score(plan, clearance))
}

pub fn simulate(start: Bell, plan: BellPlan) -> Result<BellScore, String> {
    trajectory(start, plan, |_| {})
}

fn fixture(id: u8) -> Bell {
    let phase = f64::from(id) * 1.37;
    Bell {
        motion: Motion {
            angle: phase.sin() * 0.018,
            rate: phase.cos() * 0.027,
        },
        ..Bell::default()
    }
}

struct Shadow {
    model: Model,
    readout: Readout,
}

impl Shadow {
    fn train(plans: &[BellPlan], stop: &impl Fn() -> bool) -> Result<(Self, u64), String> {
        let mut train = Vec::new();
        for seed in 0..6 {
            for &plan in plans {
                if stop() {
                    return Err("bell training cancelled".into());
                }
                trajectory(fixture(seed), plan, |row| train.push(row))?;
            }
        }
        let mut rng = super::super::Random(super::MODEL_SEED);
        let mut model =
            Model::new(Config::default(), super::MODEL_SEED).map_err(|e| e.to_string())?;
        let mut batch = [train[0]; 128];
        for _ in 0..600 {
            if stop() {
                return Err("bell training cancelled".into());
            }
            for row in &mut batch {
                *row = train[(rng.next() % train.len() as u64) as usize];
            }
            model.train_step(&batch).map_err(|e| e.to_string())?;
        }
        let readout = latent_readout(&model, &train)?;
        Ok((Self { model, readout }, train.len() as u64 * 20))
    }

    fn rank(
        &self,
        start: Bell,
        plans: &[BellPlan],
        out: &mut Vec<BellScore>,
    ) -> Result<(), String> {
        out.clear();
        let root = self
            .model
            .encode(&start.observed())
            .map_err(|e| e.to_string())?;
        for &plan in plans {
            if !plan.legal(start) {
                continue;
            }
            let mut latent = root;
            let mut clearance = start.motion.angle - NEIGHBOR;
            let mut state = start;
            state.contact |= state.motion.angle <= NEIGHBOR;
            while state.tick < DEADLINE {
                let sign = plan.at(state.tick - start.tick);
                latent = self
                    .model
                    .predict(&latent, &[f32::from(sign)])
                    .map_err(|e| e.to_string())?;
                let [angle, rate] = self.readout.state(latent);
                let old = state.motion.angle;
                state.motion = Motion {
                    angle: f64::from(angle) * 0.1,
                    rate: f64::from(rate) * 0.5,
                };
                state.tick += 1;
                state.record(old, u16::from(state.tick) * 20);
                clearance = clearance.min(state.motion.angle - NEIGHBOR);
            }
            out.push(state.score(plan, clearance));
        }
        out.sort_unstable_by_key(|s| s.rank());
        Ok(())
    }
}

#[derive(Default, Serialize)]
struct Calibration {
    counts: [u32; 2],
    actual_success: [u32; 2],
    clearance_error: f64,
    false_safe: u32,
    missed: u32,
    worst: Option<(Bell, BellScore, BellScore)>,
}

impl Calibration {
    /// Fit a smoothed probability in each predicted-success bin on validation
    /// only. Score the frozen probabilities against independent owner outcomes.
    fn evaluate(&self, held: &Self) -> serde_json::Value {
        let probabilities: [f64; 2] = std::array::from_fn(|i| {
            f64::from(self.actual_success[i] + 1) / f64::from(self.counts[i] + 2)
        });
        let total = f64::from(held.counts.iter().sum::<u32>());
        let possible = held.actual_success.iter().sum::<u32>();
        let loss = probabilities
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                f64::from(held.actual_success[i]) * (1.0 - p).powi(2)
                    + f64::from(held.counts[i] - held.actual_success[i]) * p.powi(2)
            })
            .sum::<f64>();
        serde_json::json!({
            "validation_success_probabilities": probabilities,
            "held_brier_score":(total>0.0).then(||loss/total),
            "held_clearance_mae_rad":(total>0.0).then(||held.clearance_error/total),
            "held_recall":(possible>0).then(||f64::from(held.actual_success[1])/f64::from(possible)),
        })
    }

    fn record(&mut self, start: Bell, predicted: BellScore, actual: BellScore) {
        let bin = usize::from(predicted.feasible());
        self.counts[bin] += 1;
        self.actual_success[bin] += u32::from(actual.feasible());
        self.clearance_error += (predicted.clearance_rad - actual.clearance_rad).abs();
        if predicted.feasible() && !actual.feasible() {
            self.false_safe += 1;
            if self
                .worst
                .as_ref()
                .is_none_or(|(_, _, previous)| actual.clearance_rad < previous.clearance_rad)
            {
                self.worst = Some((start, predicted, actual));
            }
        } else if !predicted.feasible() && actual.feasible() {
            self.missed += 1;
        }
    }
}

/// A diagnostic for the information lost at the observation boundary. Learn
/// one transition by exact lookup on (observation, action), then ask for a
/// continuation on the opposite side of the owner's contact threshold. This
/// probe is separate from the fitted ranking and its held-out statistics.
fn contact_probe(model: &Model) -> Result<(serde_json::Value, u64), String> {
    let plan = BellPlan {
        id: 0,
        pushes: [0; 3],
    };
    let start = |angle| Bell {
        motion: Motion {
            angle,
            rate: -0.125,
        },
        tick: DEADLINE - 1,
        first_strike_ms: Some(500),
        strikes: 1,
        ..Default::default()
    };
    // Bracket a grazing contact over the last 20 ms. Both continuations
    // start clear of the neighbour and use the same pulse history.
    let (mut hit, mut clear) = (NEIGHBOR + 0.0001, NEIGHBOR + 0.005);
    const REFINEMENTS: u64 = 48;
    for _ in 0..REFINEMENTS {
        let mid = (hit + clear) * 0.5;
        if simulate(start(mid), plan)?.contact {
            hit = mid;
        } else {
            clear = mid;
        }
    }
    let continuation = |angle| -> Result<_, String> {
        let mut state = start(angle);
        let mut clearance = angle - NEIGHBOR;
        let row = state.step(0, &mut clearance)?;
        Ok((row, state.score(plan, clearance)))
    };
    let (stored, predicted) = continuation(clear)?;
    let (query, owner) = continuation(hit)?;
    if stored.observation != query.observation
        || stored.action != query.action
        || !predicted.feasible()
        || !owner.contact
    {
        return Err("could not isolate a contact at the observation boundary".into());
    }
    let encode = |row: Row| {
        model
            .target(&row.next_observation)
            .map_err(|e| e.to_string())
    };
    let latent_mse = super::mse(encode(stored)?, encode(query)?);
    let evidence = serde_json::json!({
        "predictor": "exact transition lookup", "reference": start(clear),
        "query": start(hit), "observation": query.observation, "action": query.action,
        "predicted": predicted, "owner": owner, "latent_mse": latent_mse,
    });
    Ok((evidence, (REFINEMENTS + 2) * 20))
}

pub fn bell(stop: &impl Fn() -> bool) -> Result<Report, String> {
    let plans = plans();
    let (shadow, mut steps) = Shadow::train(&plans, stop)?;
    let mut ranked = Vec::with_capacity(19);
    let mut validation = Calibration::default();
    let mut held = Calibration::default();
    for id in 6..14 {
        let start = fixture(id);
        shadow.rank(start, &plans, &mut ranked)?;
        let report = if id < 10 { &mut validation } else { &mut held };
        for &prediction in &ranked {
            if stop() {
                return Err("bell comparison cancelled".into());
            }
            report.record(start, prediction, simulate(start, prediction.plan)?);
            steps += 2_000;
        }
    }
    let mut live = Bell::default();
    let calibration = validation.evaluate(&held);
    let (probe, probe_steps) = contact_probe(&shadow.model)?;
    steps += probe_steps;
    let worst = if let Some((start, prediction, owner)) = held.worst {
        // Replay only after validation and evaluation have both been frozen.
        let mut trace = Vec::with_capacity(DEADLINE as usize);
        trajectory(start, prediction.plan, |row| trace.push(row))?;
        steps += trace.len() as u64 * 20;
        let mut z = shadow
            .model
            .encode(&start.observed())
            .map_err(|e| e.to_string())?;
        let mut points = Vec::with_capacity(trace.len());
        for (i, row) in trace.iter().enumerate() {
            z = shadow
                .model
                .predict(&z, &row.action)
                .map_err(|e| e.to_string())?;
            let target = shadow
                .model
                .target(&row.next_observation)
                .map_err(|e| e.to_string())?;
            points.push((
                (i + 1) * 20,
                row.action[0],
                shadow.readout.state(z)[0] * 0.1,
                row.next_observation[0] * 0.1,
                super::mse(z, target),
            ));
        }
        Some(
            serde_json::json!({"start":start, "predicted":prediction,"owner":owner,
            "ms_sign_predicted_rad_observed_rad_latent_mse":points}),
        )
    } else {
        None
    };
    let passive = simulate(live, plans[0])?;
    steps += 2_000;
    let mut clearance = live.motion.angle - NEIGHBOR;
    let mut applied = Vec::with_capacity(DEADLINE as usize);
    let mut comparisons = Vec::new();
    let mut full_searches = 0;
    let mut regret_ms = 0;
    let mut lost = 0;
    let mut owner_search_steps = 0_u64;
    let mut shortlist_verification_steps = 0_u64;
    while live.tick < DEADLINE {
        if stop() {
            return Err("bell comparison cancelled".into());
        }
        // The shortlist is measured in shadow. Keep exhaustive control
        // until a speedup and the required event recall are established.
        shadow.rank(live, &plans, &mut ranked)?;
        let mut full: Option<BellScore> = None;
        let mut short: Option<BellScore> = None;
        for (rank, prediction) in ranked.iter().enumerate() {
            let checked = simulate(live, prediction.plan)?;
            let cost = u64::from(DEADLINE - live.tick) * 20;
            steps += cost;
            owner_search_steps += cost;
            if rank < 3 || checked.plan.id == 0 {
                shortlist_verification_steps += cost;
            }
            if live.tick == 0 {
                comparisons.push((*prediction, checked));
            }
            if !checked.feasible() {
                continue;
            }
            if full.is_none_or(|old| checked.rank() < old.rank()) {
                full = Some(checked);
            }
            if (rank < 3 || checked.plan.id == 0)
                && short.is_none_or(|old| checked.rank() < old.rank())
            {
                short = Some(checked);
            }
        }
        if full.is_some() && short.is_none() {
            lost += 1;
        }
        if let (Some(a), Some(b)) = (full, short) {
            regret_ms += u32::from(
                b.first_strike_ms
                    .unwrap_or_default()
                    .saturating_sub(a.first_strike_ms.unwrap_or_default()),
            );
        }
        full_searches += 1;
        let sign = full.map_or(0, |s| s.plan.at(0));
        applied.push(sign);
        live.step(sign, &mut clearance)?;
        steps += 20;
    }
    Ok(Report {
        summary: format!(
            "Bell rang {} times, minimum clearance {:.4} rad",
            live.strikes, clearance
        ),
        feasible: live.strikes == 1 && !live.contact && clearance > 0.0,
        simulated_steps: steps,
        evidence: serde_json::json!({
            "passive": passive, "owner":live, "applied":applied,
            "calibration":validation, "held_out":held, "predicted_and_checked":comparisons,
            "event_calibration":calibration,"worst_false_safe":worst,
            "contact_probe":probe,
            "owner_search_steps":owner_search_steps, "shortlist_verification_steps":shortlist_verification_steps,
            "full_searches":full_searches, "shortlist_missed":lost, "shortlist_regret_ms":regret_ms,
            "authority":"exhaustive simulator", "learned":"shadow only",
        }),
        artifact: None,
        checkpoint: None,
    })
}

#[cfg(test)]
#[test]
fn identical_latent_targets_can_disagree_on_a_bell_contact() {
    let model = Model::new(Config::default(), super::MODEL_SEED).unwrap();
    let (probe, _) = contact_probe(&model).unwrap();
    assert_eq!(probe["latent_mse"], 0.);
    assert_eq!(probe["predicted"]["contact"], false);
    assert_eq!(probe["owner"]["contact"], true);
}
