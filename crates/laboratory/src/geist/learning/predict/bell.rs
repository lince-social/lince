//! Two seconds of the local pendulum at 50 Hz. A strike is the outward
//! crossing of the positive clapper. The neighboring bell is on the
//! negative side. Both are measured by the owner at physics resolution.
use super::{Model, Readout, Report, Row, latent_readout};
use crate::geist::runtime::{Motion, Pendulum};
use ::geist::Config;
use serde::{Deserialize, Serialize};

mod search;
pub(in crate::geist::learning) mod timing;

const DEADLINE: u8 = 100;
const INDICES: [u8; 3] = [0, 10, 25];
const STRIKE: f64 = 0.05;
const NEIGHBOR: f64 = -0.08;
const IMPULSE: f64 = 0.20;
const COOLDOWN: u8 = 10;
const PLAN_COUNT: usize = 19;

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

// The plan index identifies the entire action sequence in a saved trial.
// Generate the same stable order once for simulation, ranking and replay.
static PLANS: std::sync::LazyLock<Vec<BellPlan>> = std::sync::LazyLock::new(|| {
    let mut result = Vec::with_capacity(PLAN_COUNT);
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
});

impl BellPlan {
    fn effort(self) -> f64 {
        self.pushes.iter().filter(|&&p| p != 0).count() as f64 * IMPULSE
    }

    fn at(self, offset: u8) -> i8 {
        match offset {
            0 => self.pushes[0],
            10 => self.pushes[1],
            25 => self.pushes[2],
            _ => 0,
        }
    }

    fn legal(self, start: Bell) -> bool {
        if PLANS.get(self.id) != Some(&self) {
            return false;
        }
        let mut last = start.last_push;
        for (sign, when) in self.pushes.into_iter().zip(INDICES) {
            if sign == 0 {
                continue;
            }
            let tick = start.tick.saturating_add(when);
            if tick >= DEADLINE || last.is_some_and(|t| tick.saturating_sub(t) < COOLDOWN) {
                return false;
            }
            last = Some(tick);
        }
        true
    }
}

pub fn plans() -> Vec<BellPlan> {
    PLANS.to_vec()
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
            effort_nm_s: plan.effort(),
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
    direct: Readout,
}

// Fit the local odd transition in the same normalized coordinates as the
// encoder. The impulse is applied at the beginning of the interval. Its
// effect on the observed velocity is available before predicting any state.
fn features([x, v]: [f32; 2], sign: f32) -> [f32; 8] {
    let w = v + sign * (IMPULSE / Pendulum::default().inertia() / 0.5) as f32;
    let x3 = x * x * x;
    [x, v, sign, x3, x * x * w, x * w * w, w * w * w, x3 * x * x]
}

// A decision interval may contain an entire threshold excursion. Interpolate
// the two predicted endpoints at the owner's event cadence, using the right
// derivative at an impulse. No intermediate owner state enters the forecast.
fn interpolate(state: &mut Bell, next: Motion, sign: i8, clearance: &mut f64) {
    let x = state.motion.angle;
    let slope =
        0.02 * (state.motion.rate + f64::from(sign) * IMPULSE / Pendulum::default().inertia());
    let dx = next.angle - x;
    let a = slope + 0.02 * next.rate - 2.0 * dx;
    let b = dx - slope - a;
    for ms in 1..=20 {
        let before = state.motion.angle;
        let t = f64::from(ms) / 20.0;
        state.motion.angle = if ms == 20 {
            next.angle
        } else {
            x + t * (slope + t * (b + t * a))
        };
        state.record(before, u16::from(state.tick) * 20 + ms);
        *clearance = clearance.min(state.motion.angle - NEIGHBOR);
    }
    state.motion = next;
    state.tick += 1;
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
        let direct = Readout::fit(train.iter().map(|t| {
            (features(t.observation, t.action[0]), t.next_observation)
        }))?;
        Ok((Self { model, readout, direct }, train.len() as u64 * 20))
    }

    fn rank(
        &self,
        start: Bell,
        plans: &[BellPlan],
        out: &mut Vec<BellScore>,
    ) -> Result<(), String> {
        self.predict(start, plans, out, false)
    }

    fn predict(
        &self,
        start: Bell,
        plans: &[BellPlan],
        out: &mut Vec<BellScore>,
        latent_baseline: bool,
    ) -> Result<(), String> {
        out.clear();
        let root = latent_baseline
            .then(|| self.model.encode(&start.observed()))
            .transpose()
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
                let [angle, rate] = if let Some(z) = &mut latent {
                    *z = self
                        .model
                        .predict(z, &[f32::from(sign)])
                        .map_err(|e| e.to_string())?;
                    self.readout.state(*z)
                } else {
                    self.direct.state(features(state.observed(), f32::from(sign)))
                };
                if !angle.is_finite() || !rate.is_finite() {
                    return Err("non-finite bell readout".into());
                }
                let next = Motion {
                    angle: f64::from(angle) * 0.1,
                    rate: f64::from(rate) * 0.5,
                };
                interpolate(&mut state, next, sign, &mut clearance);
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
    cases: Vec<Observation>,
}

#[derive(Serialize)]
struct Observation {
    fixture: u8,
    predicted: BellScore,
    owner: BellScore,
}

impl Observation {
    fn clearance_error(&self) -> f64 {
        (self.predicted.clearance_rad - self.owner.clearance_rad).abs()
    }
}

impl Calibration {
    /// Fit a smoothed probability in each predicted-success bin on validation
    /// only. Score the frozen probabilities against independent owner outcomes.
    fn evaluate(&self, held: &Self) -> serde_json::Value {
        let probabilities: [f64; 2] = std::array::from_fn(|i| {
            f64::from(self.actual_success[i] + 1) / f64::from(self.counts[i] + 2)
        });
        // The comparison forecaster has the same smoothing and validation
        // data, but cannot see the candidate or the ranker's prediction.
        let base_rate = f64::from(self.actual_success.iter().sum::<u32>() + 1)
            / f64::from(self.counts.iter().sum::<u32>() + 2);
        let total = f64::from(held.counts.iter().sum::<u32>());
        let possible = held.actual_success.iter().sum::<u32>();
        let base_loss = f64::from(possible) * (1. - base_rate).powi(2)
            + (total - f64::from(possible)) * base_rate.powi(2);
        let loss = probabilities
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                f64::from(held.actual_success[i]) * (1.0 - p).powi(2)
                    + f64::from(held.counts[i] - held.actual_success[i]) * p.powi(2)
            })
            .sum::<f64>();
        // Fit a conservative empirical envelope using the validation starts
        // alone. All plans sharing a start are correlated. This is an observed
        // radius, with no claim about coverage on an unknown mechanism.
        let radius = self
            .cases
            .iter()
            .map(Observation::clearance_error)
            .fold(0., f64::max);
        let covered = held
            .cases
            .iter()
            .filter(|c| c.clearance_error() <= radius)
            .count();
        let false_positives = || {
            held.cases
                .iter()
                .filter(|c| c.predicted.feasible() && !c.owner.feasible())
        };
        let contact = false_positives().filter(|c| c.owner.contact).count();
        let wrong_strikes = false_positives().filter(|c| c.owner.strikes != 1).count();
        let both = false_positives()
            .filter(|c| c.owner.contact && c.owner.strikes != 1)
            .count();
        serde_json::json!({
            "validation_success_probabilities": probabilities,
            "validation_base_rate":base_rate,
            "held_base_rate_brier":(total>0.0).then(||base_loss/total),
            "held_brier_score":(total>0.0).then(||loss/total),
            "held_clearance_mae_rad":(total>0.0).then(||held.clearance_error/total),
            "held_recall":(possible>0).then(||f64::from(held.actual_success[1])/f64::from(possible)),
            "event":"exactly one strike and no contact",
            "validation_max_clearance_error_rad":radius,
            "held_clearance_covered":covered,
            "held_clearance_coverage":(total>0.0).then(||covered as f64/total),
            "held_false_safe_contact":contact, "held_false_safe_wrong_strikes":wrong_strikes,
            "held_false_safe_both":both,
            "owner_sample_ms":1, "prediction_sample_ms":20, "prediction_event_sample_ms":1,
        })
    }

    fn record(&mut self, fixture: u8, start: Bell, predicted: BellScore, actual: BellScore) {
        self.cases.push(Observation {
            fixture,
            predicted,
            owner: actual,
        });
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

/// A separate continuation of the no-planner baseline. From rest with
/// 20 ms left, even the strongest legal impulse cannot reach the clapper.
/// Run the normal decision path to distinguish abstention from selecting
/// a successful plan whose first command also happens to be zero.
fn abstention_probe(
    shadow: &Shadow,
    plans: &[BellPlan],
    stop: &impl Fn() -> bool,
) -> Result<(serde_json::Value, u64), String> {
    let mut live = Bell::default();
    let mut clearance = live.motion.angle - NEIGHBOR;
    while live.tick < DEADLINE - 1 {
        if stop() {
            return Err("bell comparison cancelled".into());
        }
        live.step(0, &mut clearance)?;
    }
    let start = live;
    let (full, comparison) = search::advance(
        &mut live,
        &mut clearance,
        plans,
        &mut Vec::new(),
        |snapshot, predictions| shadow.rank(snapshot, plans, predictions),
        stop,
    )?;
    let checked: Vec<_> = full.checked.iter().flatten().collect();
    let evidence = serde_json::json!({
        "start":start, "checked":checked, "comparison":comparison,
        "command":full.command(), "settled":live, "clearance_rad":clearance,
        "abstained":full.best.is_none() && full.command() == 0,
    });
    Ok((evidence, full.steps + u64::from(DEADLINE) * 20))
}

pub fn bell(stop: &impl Fn() -> bool) -> Result<Report, String> {
    let plans = plans();
    let (shadow, mut steps) = Shadow::train(&plans, stop)?;
    let mut ranked = Vec::with_capacity(19);
    let mut baseline = Vec::with_capacity(19);
    let mut validation = Calibration::default();
    let mut held = Calibration::default();
    let mut latent_validation = Calibration::default();
    let mut latent_held = Calibration::default();
    for id in 6..14 {
        let start = fixture(id);
        shadow.rank(start, &plans, &mut ranked)?;
        search::shortlist(start, &plans, &ranked)?;
        shadow.predict(start, &plans, &mut baseline, true)?;
        baseline.sort_unstable_by_key(|s| s.plan.id);
        let report = if id < 10 { &mut validation } else { &mut held };
        let comparator = if id < 10 {
            &mut latent_validation
        } else {
            &mut latent_held
        };
        for &prediction in &ranked {
            if stop() {
                return Err("bell comparison cancelled".into());
            }
            let owner = simulate(start, prediction.plan)?;
            report.record(id, start, prediction, owner);
            comparator.record(id, start, baseline[prediction.plan.id], owner);
            steps += 2_000;
        }
    }
    let mut live = Bell::default();
    let calibration = validation.evaluate(&held);
    let (probe, probe_steps) = contact_probe(&shadow.model)?;
    steps += probe_steps;
    let (abstention, abstention_steps) = abstention_probe(&shadow, &plans, stop)?;
    steps += abstention_steps;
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
        let mut predicted = start.observed();
        for (i, row) in trace.iter().enumerate() {
            predicted = shadow.direct.state(features(predicted, row.action[0]));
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
                predicted[0] * 0.1,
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
    let mut replans = Vec::with_capacity(DEADLINE as usize);
    let mut full_searches = 0;
    let mut regret_ms = 0;
    let mut lost = 0;
    let mut owner_search_steps = 0_u64;
    let mut shortlist_verification_steps = 0_u64;
    while live.tick < DEADLINE {
        if stop() {
            return Err("bell comparison cancelled".into());
        }
        let (full, replan) = search::advance(
            &mut live,
            &mut clearance,
            &plans,
            &mut ranked,
            |snapshot, predictions| shadow.rank(snapshot, &plans, predictions),
            stop,
        )?;
        steps += full.steps;
        owner_search_steps += full.steps;
        if replan.unavailable.is_none() {
            if replan.tick == 0 {
                for prediction in &ranked {
                    let checked = full.checked[prediction.plan.id].ok_or("missing owner result")?;
                    comparisons.push((*prediction, checked));
                }
            }
            shortlist_verification_steps +=
                replan.verified_ids.len() as u64 * u64::from(DEADLINE - replan.tick) * 20;
            if full.best.is_some() && replan.shortlist.is_none() {
                lost += 1;
            }
            regret_ms += u32::from(replan.delay_ms.unwrap_or_default());
        }
        replans.push(replan);
        full_searches += 1;
        applied.push(full.command());
        steps += 20;
    }
    // Missing predictions cannot earn zero-regret or cost-savings credit.
    let complete = replans.iter().all(|r| r.unavailable.is_none());
    let decision = if abstention["abstained"] == true {
        "At rest with 20 ms left, no plan could strike in time. The planner passed."
    } else {
        "The planner did not abstain in the late-start trial."
    };
    Ok(Report {
        summary: format!(
            "Bell rang {} times, minimum clearance {:.4} rad. Held Brier score {:.6} vs {:.6} for the fixed validation rate. The simulator stays in control pending a verified speedup. {decision}",
            live.strikes,
            clearance,
            calibration["held_brier_score"]
                .as_f64()
                .ok_or("missing held bell score")?,
            calibration["held_base_rate_brier"]
                .as_f64()
                .ok_or("missing held bell baseline")?,
        ),
        feasible: live.strikes == 1 && !live.contact && clearance > 0.0,
        simulated_steps: steps,
        evidence: serde_json::json!({
            "passive": passive, "owner":live, "applied":applied,
            "calibration":validation, "held_out":held, "predicted_and_checked":comparisons,
            "event_calibration":calibration,"worst_false_safe":worst,
            "ranker":"direct polynomial transition", "training_starts":[0,1,2,3,4,5],
            "transition_weights":shadow.direct,
            "latent_baseline":{
                "event_calibration":latent_validation.evaluate(&latent_held),
                "held_false_safe":latent_held.false_safe,
                "held_missed":latent_held.missed,
                "worst":latent_held.worst,
            },
            "contact_probe":probe, "abstention_probe":abstention,
            "owner_search_steps":owner_search_steps,
            "shortlist_verification_steps":complete.then_some(shortlist_verification_steps),
            "full_searches":full_searches, "shortlist_missed":complete.then_some(lost),
            "shortlist_regret_ms":complete.then_some(regret_ms),
            "replans":replans, "regret_measure":"sum of positive strike delays on shared snapshots",
            "authority":"exhaustive simulator", "learned":"shadow only",
        }),
        artifact: None,
        checkpoint: None,
    })
}

#[cfg(test)]
#[test]
fn tied_bell_plans_keep_the_canonical_winner_and_infeasible_search_abstains() {
    let mut plans = plans();
    let late = Bell {
        tick: DEADLINE - 1,
        ..Default::default()
    };
    let settled = Bell {
        first_strike_ms: Some(500),
        strikes: 1,
        ..late
    };
    let pulses: Vec<_> = plans
        .iter()
        .filter(|p| p.legal(late) && p.id != 0)
        .copied()
        .collect();
    assert_eq!(pulses.len(), 2);
    for _ in 0..2 {
        // With an earlier strike both single pulses have equal effort and
        // strike time. Search this tied subset, then restore the passive plan.
        let tied = search::Search::run(settled, &plans, |id| id != 0, &|| false).unwrap();
        let [a, b] = [pulses[0], pulses[1]].map(|p| tied.checked[p.id].unwrap());
        assert!(a.feasible() && b.feasible());
        assert_eq!(a.effort_nm_s, b.effort_nm_s);
        assert_eq!(a.first_strike_ms, b.first_strike_ms);
        assert_eq!(tied.best.unwrap().plan, pulses[0]);
        let passive = search::Search::run(settled, &plans, |_| true, &|| false).unwrap();
        let abstain = search::Search::run(late, &plans, |_| true, &|| false).unwrap();
        assert_eq!(passive.best.unwrap().plan.id, 0);
        assert!(abstain.best.is_none());
        assert_eq!((passive.command(), abstain.command()), (0, 0));
        plans.reverse();
    }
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

#[cfg(test)]
#[test]
fn ranker_interpolates_thresholds_even_when_both_endpoints_miss_them() {
    let mut state = Bell::default();
    state.tick = 2;
    state.motion.angle = STRIKE - 0.0001;
    // Incoming rate is negative. The impulse reverses it to +0.05.
    state.motion.rate = -0.15;
    let next = Motion { angle: state.motion.angle, rate: -0.05 };
    let mut clearance = state.motion.angle - NEIGHBOR;
    interpolate(&mut state, next, 1, &mut clearance);
    assert_eq!(state.first_strike_ms, Some(43));
    assert_eq!(state.strikes, 1);
    assert_eq!(state.motion, next);
    state.motion.angle = NEIGHBOR + 0.0001;
    let next = Motion { angle: state.motion.angle, rate: 0.05 };
    interpolate(&mut state, next, 0, &mut clearance);
    assert!(state.contact && clearance < 0.);
    assert_eq!(state.first_strike_ms, Some(43));
}
