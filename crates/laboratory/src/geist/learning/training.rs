//! Whole-episode splits, supervised fitting and clipped policy updates.
//! A checkpoint can be regenerated at a batch boundary without serializing
//! 192,000 observations or changing their order.
use super::network::{Adam, Network, Schema, distribution};
use super::swing::{self, Conditions, Episode, Observation, Pulse, Split, Start, TARGETS};
use super::{Random, Report, package};
use crate::geist::runtime::Motion;
use crate::geist::{Digest, digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

mod checkpoint;
mod trace;
use trace::Batch;
pub use trace::RolloutEvidence;

const BATCH: usize = 128;
const RUNS: usize = 8;
const TRAIN: usize = 64 * 3;
const ENGINE: &str = "hinge-rk4-1ms/energy-1/adam-1/phase-1/critic-2/splits-3/checkpoint-3";
const CHECKPOINT_LIMIT: usize = 2_000_000;
const DATA_SEED: u64 = 0x6d92_c7b1_f973_c15a;

const SOLVER_STEPS: u64 = swing::DECISIONS as u64 * (swing::PERIOD_NS / 1_000_000);
const VALIDATION_STEPS: u64 = 48 * SOLVER_STEPS;
// Three nominal policies, four stress conditions, three rest regressions
// and one fixed-control replay at twice the solver resolution.
const EXAM_STEPS: u64 = 7 * VALIDATION_STEPS + 5 * SOLVER_STEPS;

fn reservation(remaining: u8, reinforcement: bool, cursor: usize, one_epoch: bool) -> u64 {
    let count = if one_epoch {
        remaining.min(1)
    } else {
        remaining
    };
    let exam = if count == remaining { EXAM_STEPS } else { 0 };
    let episodes = if reinforcement {
        (TRAIN * usize::from(count)).saturating_sub(cursor)
    } else if count > 0 {
        // A single set of regenerated demonstrations serves every supervised
        // epoch in the dispatch, even when resuming part way through one.
        TRAIN
    } else {
        0
    };
    episodes as u64 * SOLVER_STEPS + u64::from(count) * VALIDATION_STEPS + exam
}

/// Solver-step ceiling for a new training dispatch, before model allocation.
pub fn reservation_steps(epochs: u8, reinforcement: bool, one_epoch: bool) -> u64 {
    reservation(epochs, reinforcement, 0, one_epoch)
}

/// Same starts for every candidate and every optimizer seed. The seed in
/// each record is sufficient to regenerate that episode independently.
pub fn starts(split: Split) -> Vec<Start> {
    let mut generator = Random(DATA_SEED);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for target_degrees in TARGETS {
        for partition in [Split::Train, Split::Validation, Split::Final, Split::Stress] {
            let count = if partition == Split::Train { 64 } else { 16 };
            for _ in 0..count {
                let (seed, motion) = loop {
                    let seed = generator.next();
                    let mut rng = Random(seed);
                    let angle = (10.0 * f64::from(rng.uniform()) - 5.0).to_radians();
                    let rate = 0.2 * f64::from(rng.uniform()) - 0.1;
                    if (angle != 0.0 || rate != 0.0)
                        && seen.insert((angle.to_bits(), rate.to_bits()))
                    {
                        break (seed, Motion { angle, rate });
                    }
                };
                if partition == split {
                    out.push(Start {
                        seed,
                        split,
                        motion,
                        target_degrees,
                    });
                }
            }
        }
        if split == Split::Regression {
            out.push(Start::rest(target_degrees));
        }
    }
    out
}

/// A new training horizon gets a new frozen exam. Keep matched starts across
/// optimization seeds and methods for the same horizon. Quarter-grid starts
/// exclude training, validation, stress, regression and both earlier exams
/// (the original grid and the half-grid fit).
pub fn final_starts(epochs: u8) -> Result<Vec<Start>, String> {
    if !(1..=20).contains(&epochs) {
        return Err("choose 1 to 20 epochs".into());
    }
    let mut generator = Random(DATA_SEED ^ (u64::from(epochs) << 48) ^ 0x3691_5fbe_44af_fa79);
    let mut out = Vec::with_capacity(48);
    for target_degrees in TARGETS {
        for _ in 0..16 {
            let seed = generator.next();
            let mut rng = Random(seed);
            let mut uniform = || f64::from(rng.uniform()) + 0.25 / 16_777_216.0;
            let motion = Motion {
                angle: (10.0 * uniform() - 5.0).to_radians(),
                rate: 0.2 * uniform() - 0.1,
            };
            if out.iter().any(|s: &Start| s.motion == motion) {
                return Err("duplicate final start".into());
            }
            out.push(Start {
                seed,
                split: Split::Final,
                motion,
                target_degrees,
            });
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug)]
struct Label {
    x: [f32; 6],
    mask: [bool; 3],
    choice: Pulse,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Comparison {
    pub trials: u32,
    pub successes: [u32; 3],
    pub work_j: f64,
    pub active_ms: u64,
    pub settled_total_s: f64,
    pub max_overshoot_deg: f64,
    pub all_work_j: f64,
    pub all_active_ms: u64,
    pub peak_error_deg: f64,
    pub steps: u64,
    pub worst: Option<(Start, swing::Score)>,
}

impl Comparison {
    pub fn passed(&self) -> u32 {
        self.successes.iter().sum()
    }

    pub fn better_than(&self, other: &Self) -> bool {
        self.passed() > other.passed()
            || (self.passed() == other.passed()
                && (self.active_ms, self.work_j) < (other.active_ms, other.work_j))
    }

    fn replaces(&self, prior: &Self) -> bool {
        self.better_than(prior)
            || (self.passed() == 0
                && prior.passed() == 0
                && self.peak_error_deg < prior.peak_error_deg)
    }

    fn add(&mut self, episode: Episode) {
        let score = episode.score;
        let error = |s: &swing::Score, target: u8| {
            let t = f64::from(target);
            let missing = 4usize.saturating_sub(s.peaks.len());
            let total = s
                .peaks
                .iter()
                .map(|p| (p.angle_deg.abs() - t).abs())
                .sum::<f64>();
            (total + missing as f64 * t) / s.peaks.len().max(4) as f64
                + if s.terminal_failure { 45.0 } else { 0.0 }
        };
        let deviation = error(&score, episode.start.target_degrees);
        self.peak_error_deg += deviation;
        self.max_overshoot_deg = self.max_overshoot_deg.max(score.overshoot_deg);
        self.all_work_j += score.work_j;
        self.all_active_ms += u64::from(score.active_ms);
        self.trials += 1;
        self.steps += u64::from(score.steps);
        if score.feasible {
            self.settled_total_s += score.settled_at_s.unwrap_or(20.0);
            self.active_ms += u64::from(score.active_ms);
            self.work_j += score.work_j;
            self.successes[usize::from(episode.start.target_degrees / 10 - 1)] += 1;
        } else if self
            .worst
            .as_ref()
            .is_none_or(|(start, s)| deviation > error(s, start.target_degrees))
        {
            self.worst = Some((episode.start, score));
        }
    }
}

// Physical work belongs to one dispatch. Keeping it outside the serialized
// trainer leaves model selection and checkpoint bytes independent of slicing.
#[derive(Default)]
struct BlockCost {
    simulated_steps: u64,
    regenerated_steps: u64,
}

fn compare(
    cases: &[Start],
    conditions: Conditions,
    mut policy: impl FnMut(Observation) -> Result<Pulse, String>,
    stop: &impl Fn() -> bool,
    block: &mut BlockCost,
) -> Result<Option<Comparison>, String> {
    let mut result = Comparison::default();
    for &start in cases {
        if stop() {
            return Ok(None);
        }
        let trial = swing::trial(start, conditions, 1_000_000, false, &mut policy)?;
        block.simulated_steps += u64::from(trial.score.steps);
        result.add(trial);
    }
    Ok(Some(result))
}

fn labels(episode: &Episode, out: &mut Vec<Label>, histogram: &mut [u32; 3]) -> Result<(), String> {
    if episode.start.split != Split::Train
        || episode.frames.is_empty()
        || episode.frames.len() != usize::from(episode.score.decisions)
        || episode.frames.len() > swing::DECISIONS
        || (!episode.score.terminal_failure && episode.frames.len() != swing::DECISIONS)
    {
        return Err("only complete training episodes can teach a policy".into());
    }
    for (i, f) in episode.frames.iter().enumerate() {
        let x = f.observation.features();
        let partial_end = episode.score.terminal_failure && i + 1 == episode.frames.len();
        if f.at_ns != i as u64 * swing::PERIOD_NS
            || !f.observation.mask[0]
            || f.observation.target_rad != f64::from(episode.start.target_degrees).to_radians()
            || (i == 0 && f.before != episode.start.motion)
            || !f.applied_nm.is_finite()
            || (f.accepted && f.applied_nm != f.requested.torque())
            || (!partial_end && f.duration_ns != swing::PERIOD_NS)
            || !(1..=swing::PERIOD_NS).contains(&f.duration_ns)
            || (i > 0 && episode.frames[i - 1].after != f.before)
            || !x.iter().all(|s| s.is_finite())
        {
            return Err("invalid demonstration chronology or features".into());
        }
        if f.accepted && f.observation.mask[f.requested as usize] {
            out.push(Label {
                x,
                mask: f.observation.mask,
                choice: f.requested,
            });
            histogram[f.requested as usize] += 1;
        }
    }
    Ok(())
}

fn supervised(
    actor: &mut Network,
    adam: &mut Adam,
    grad: &mut [f32],
    data: &[Label],
    indices: &[usize],
) -> Result<f64, String> {
    grad.fill(0.0);
    let mut loss = 0.0;
    for &i in indices {
        let label = data[i];
        let cache = actor.forward(&label.x);
        let (mut derivative, log) = distribution(cache.logits, label.mask)?;
        loss -= f64::from(log[label.choice as usize]);
        derivative[label.choice as usize] -= 1.0;
        actor.backward(&label.x, &cache, derivative, grad);
    }
    adam.apply(actor, grad, indices.len())?;
    Ok(loss)
}

/// Fine tuning deliberately starts a new optimizer. A caller can include
/// recorded recoveries here without changing immutable evaluation episodes.
pub fn fine_tune(
    mut policy: Network,
    demonstrations: &[Episode],
    seed: u64,
    epochs: u8,
    stop: impl Fn() -> bool,
) -> Result<(Network, [u32; 3]), String> {
    policy.validate()?;
    if !(1..=20).contains(&epochs) || demonstrations.len() > 512 {
        return Err("demonstration budget exceeded".into());
    }
    let mut data = Vec::new();
    let mut histogram = [0; 3];
    for episode in demonstrations {
        labels(episode, &mut data, &mut histogram)?;
    }
    if data.is_empty() {
        return Err("no accepted labels".into());
    }
    let mut adam = Adam::new(policy.schema());
    let mut gradient = vec![0.0; policy.schema().parameters()];
    let mut order: Vec<_> = (0..data.len()).collect();
    let mut rng = Random(seed);
    for _ in 0..epochs {
        rng.shuffle(&mut order);
        for batch in order.chunks(BATCH) {
            if stop() {
                return Err("fine tuning cancelled".into());
            }
            supervised(&mut policy, &mut adam, &mut gradient, &data, batch)?;
        }
    }
    Ok((policy, histogram))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rollout {
    pub version: u32,
    /// Seed used to construct the starting motion.
    pub seed: u64,
    /// Independent stream for the sampled actions of this episode.
    pub sampling_seed: u64,
    pub at_ns: u64,
    pub x: [f32; 6],
    pub mask: [bool; 3],
    pub chosen: Pulse,
    pub old_log_p: f32,
    pub value: f32,
    pub applied_nm: f64,
    pub reward: f32,
    pub failure: bool,
    pub horizon: bool,
    pub segment_end: bool,
    pub advantage: f32,
}

/// The critic starts from the discounted cost of maintaining the current
/// energy error until the scored horizon. This is action independent. The
/// coefficients learn from actual rewards, including work and failures.
/// With only linear angle and signed rate features, equal and opposite rates
/// would cancel and a stationary pendulum could have the same estimated value
/// as a successful swing.
fn critic_features(x: &[f32; 6], decision: usize) -> [f32; 5] {
    let target = x[3] * std::f32::consts::FRAC_PI_6;
    let gap = (9.81 * (x[1] - target.cos()) - 2.0 * x[2].powi(2)).abs();
    let remaining = swing::DECISIONS.saturating_sub(decision);
    let seconds = (swing::PERIOD_NS as f32 * 1e-9) * (1. - 0.99_f32.powi(remaining as i32))
        / (1. - 0.99);
    [gap * seconds, gap * gap, x[2].abs(), x[3], 1.]
}

fn value(critic: &[f32; 5], features: &[f32; 5]) -> f32 {
    critic.iter().zip(features).map(|(a, b)| a * b).sum()
}

fn sample(
    actor: &Network,
    x: [f32; 6],
    mask: [bool; 3],
    rng: &mut Random,
) -> Result<(Pulse, f32), String> {
    let (p, log) = distribution(actor.scores(x)?, mask)?;
    let draw = rng.uniform();
    let mut through = 0.;
    // Round-off can leave the cumulative mass just below one. Never
    // assign the remainder to a masked or zero-probability choice.
    let mut last = None;
    for (i, probability) in p.into_iter().enumerate() {
        if probability > 0. {
            last = Some((Pulse::ALL[i], log[i]));
            through += probability;
            if draw < through {
                break;
            }
        }
    }
    last.ok_or_else(|| "no available swing control".into())
}

/// Collect complete trajectories under a frozen policy before any update.
/// Generalized advantage estimation never crosses an episode or segment.
pub fn rollout(
    actor: &Network,
    critic: &[f32; 5],
    version: u32,
    start: Start,
    seed: u64,
) -> Result<(Vec<Rollout>, u32), String> {
    actor.validate()?;
    if !critic.iter().all(|v| v.is_finite()) {
        return Err("invalid critic weights".into());
    }
    let mut rng = Random(seed);
    let mut rows = Vec::with_capacity(swing::DECISIONS);
    let episode = swing::trial(start, Conditions::Nominal, 1_000_000, true, |o| {
        let x = o.features();
        let (chosen, old_log_p) = sample(actor, x, o.mask, &mut rng)?;
        rows.push(Rollout {
            version,
            seed: start.seed,
            sampling_seed: seed,
            at_ns: rows.len() as u64 * swing::PERIOD_NS,
            x,
            mask: o.mask,
            chosen,
            old_log_p,
            value: value(critic, &critic_features(&x, rows.len())),
            applied_nm: 0.0,
            reward: 0.0,
            failure: false,
            horizon: false,
            segment_end: false,
            advantage: 0.0,
        });
        Ok(chosen)
    })?;
    let mut gae = 0.0;
    let mut next = 0.0;
    let len = rows.len();
    for i in (0..len).rev() {
        let r = &mut rows[i];
        let frame = episode.frames[i];
        r.reward = frame.reward;
        r.applied_nm = frame.applied_nm;
        r.failure = i + 1 == len && episode.score.terminal_failure;
        r.horizon = i + 1 == len && !r.failure;
        r.segment_end = (i + 1) % BATCH == 0 || r.failure || r.horizon;
        if r.segment_end {
            gae = 0.0;
        }
        gae = r.reward + 0.99 * next - r.value + 0.99 * 0.95 * gae;
        r.advantage = gae;
        next = r.value;
    }
    Ok((rows, episode.score.steps))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Epoch {
    pub validation: Comparison,
    pub objective: f64,
    pub updates: u32,
    pub steps: u64,
    pub policy: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trainer {
    engine: String,
    seed: u64,
    epochs: u8,
    reinforcement: bool,
    actor: Network,
    adam: Adam,
    critic: [f32; 5],
    history: Vec<Epoch>,
    best: Option<(Network, usize)>,
    cursor: usize,
    steps: u64,
    objective: f64,
    seen: u64,
    histogram: [u32; 3],
    batches: Vec<Batch>,
    rollout: Option<RolloutEvidence>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot<T> {
    digest: Digest,
    state: T,
}

impl Trainer {
    /// Upper bound on new work. An interrupted validation or final comparison
    /// restarts from the saved policy. Completed PPO batches are never debited
    /// twice. Settlement refunds any early physical terminations.
    pub fn reservation_steps(&self, one_epoch: bool) -> u64 {
        reservation(
            self.epochs.saturating_sub(self.history.len() as u8),
            self.reinforcement,
            self.cursor,
            one_epoch,
        )
    }

    pub(super) fn seed(&self) -> u64 {
        self.seed
    }

    pub(crate) fn settings(&self) -> (u8, bool) {
        (self.epochs, self.reinforcement)
    }

    fn epoch_seed(&self, index: usize) -> u64 {
        self.seed ^ ((index as u64 + 1) << 48)
    }

    pub fn new(seed: u64, epochs: u8, reinforcement: bool) -> Result<Self, String> {
        if !(1..=20).contains(&epochs) {
            return Err("choose 1 to 20 epochs".into());
        }
        let schema = Schema::AngleRateTarget;
        Ok(Self {
            engine: ENGINE.into(),
            seed,
            epochs,
            reinforcement,
            actor: Network::swing(seed),
            adam: Adam::new(schema),
            critic: if reinforcement {
                [-1., 0., 0., 0., 0.]
            } else {
                [0.; 5]
            },
            history: Vec::new(),
            best: None,
            cursor: 0,
            steps: 0,
            objective: 0.0,
            seen: 0,
            histogram: [0; 3],
            batches: Vec::new(),
            rollout: None,
        })
    }

    pub fn resume(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > CHECKPOINT_LIMIT {
            return Err("checkpoint too large".into());
        }
        let snapshot: Snapshot<Self> = serde_json::from_slice(bytes)
            .map_err(|e| format!("Expected a swing checkpoint for {ENGINE}. {e}"))?;
        let state = snapshot.state;
        if state.engine != ENGINE {
            return Err(format!("Incompatible swing checkpoint. Expected {ENGINE}."));
        }
        if snapshot.digest != state.digest()? {
            return Err("damaged optimizer checkpoint".into());
        }
        state.validate()?;
        Ok(state)
    }

    fn digest(&self) -> Result<Digest, String> {
        Ok(digest(
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        ))
    }

    fn checkpoint(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let bytes = serde_json::to_vec(&Snapshot {
            digest: self.digest()?,
            state: self,
        })
        .map_err(|e| e.to_string())?;
        if bytes.len() > CHECKPOINT_LIMIT {
            return Err("checkpoint too large".into());
        }
        Ok(bytes)
    }

    /// A PPO batch is transactional. A stop during collection or an update
    /// discards just this batch and its random stream can be reconstructed.
    fn reinforce(
        &mut self,
        starts: &[Start],
        seed: u64,
        grad: &mut [f32],
        stop: &impl Fn() -> bool,
        block: &mut BlockCost,
    ) -> Result<bool, String> {
        let mut rng = Random(seed);
        let mut data = Vec::with_capacity(RUNS * swing::DECISIONS);
        let mut batch = Batch::default();
        let mut retained = None;
        for &start in starts {
            if stop() {
                return Ok(false);
            }
            let sampling_seed = rng.next();
            let (rows, count) = rollout(
                &self.actor,
                &self.critic,
                self.adam.updates,
                start,
                sampling_seed,
            )?;
            // Save one chronological trajectory before optimization shuffles the
            // rows. Publish it only if the entire transaction below commits.
            if retained.is_none() {
                retained = Some(RolloutEvidence {
                    start,
                    sampling_seed,
                    version: self.adam.updates,
                    actor: self.actor.clone(),
                    critic: self.critic,
                    steps: count,
                    rows: rows.clone(),
                });
            }
            batch.add(&rows, count);
            data.extend(rows);
            block.simulated_steps += u64::from(count);
        }
        let mut actor = self.actor.clone();
        let mut adam = self.adam.clone();
        let mut critic = self.critic;
        let mut cost = 0.0;
        // One frozen scale per rollout batch, before either optimizer pass.
        // Keep the raw advantages in the replay and the value targets.
        let mean = data.iter().map(|r| r.advantage).sum::<f32>() / data.len() as f32;
        let variance = data
            .iter()
            .map(|r| (r.advantage - mean).powi(2))
            .sum::<f32>() / data.len() as f32;
        let scale = (variance + 1e-8).sqrt().recip();
        for _ in 0..2 {
            rng.shuffle(&mut data);
            for batch in data.chunks(BATCH) {
                if stop() {
                    return Ok(false);
                }
                grad.fill(0.0);
                let mut critic_grad = [0.0; 5];
                for r in batch {
                    let cache = actor.forward(&r.x);
                    let (mut p, log) = distribution(cache.logits, r.mask)?;
                    let i = r.chosen as usize;
                    let ratio = (log[i] - r.old_log_p).exp();
                    let advantage = (r.advantage - mean) * scale;
                    let unclipped = ratio * advantage;
                    let clipped = ratio.clamp(0.8, 1.2) * advantage;
                    cost -= f64::from(unclipped.min(clipped));
                    if unclipped <= clipped {
                        p[i] -= 1.0;
                        actor.backward(&r.x, &cache, p.map(|d| d * unclipped), grad);
                    }
                    let index = (r.at_ns / swing::PERIOD_NS) as usize;
                    let basis = critic_features(&r.x, index);
                    let error = value(&critic, &basis) - (r.advantage + r.value);
                    for (g, x) in critic_grad.iter_mut().zip(basis) {
                        *g += error * x;
                    }
                }
                adam.apply(&mut actor, grad, batch.len())?;
                for (v, g) in critic.iter_mut().zip(critic_grad) {
                    *v -= 0.001 * g / batch.len() as f32;
                }
            }
        }
        self.actor = actor;
        self.critic = critic;
        self.adam = adam;
        self.steps += u64::from(batch.steps);
        self.objective += cost;
        self.seen += 2 * data.len() as u64;
        for (count, n) in self.histogram.iter_mut().zip(batch.histogram) {
            *count += u32::from(n);
        }
        self.batches.push(batch);
        self.rollout = retained;
        Ok(true)
    }

    fn paused(&self) -> Result<Report, String> {
        Ok(Report {
            summary: format!("Training stopped after {} updates", self.adam.updates),
            feasible: false,
            simulated_steps: self.steps,
            evidence: serde_json::json!({
                "epochs":self.history, "cursor":self.cursor, "stopped": true,
                "seed":self.seed, "reinforcement":self.reinforcement,
                "rollout":self.rollout,
            }),
            artifact: None,
            checkpoint: Some(self.checkpoint()?),
        })
    }

    pub fn run(self, stop: &impl Fn() -> bool) -> Result<Report, String> {
        let count = self.epochs;
        self.run_epochs(count, stop)
    }

    /// Complete at most `count` additional epochs, counting a partially trained
    /// epoch when its validation finishes. Intermediate reports have a checkpoint
    /// and no artifact. Only the final block opens the test and stress splits.
    ///
    /// Both entry points charge the dispatch for all actual solver
    /// steps, including regenerated labels and discarded work on interruption.
    /// Logical cumulative work and replay costs are in evidence.block_cost.
    pub fn run_epochs(mut self, count: u8, stop: &impl Fn() -> bool) -> Result<Report, String> {
        if count == 0 {
            return Err("a training block needs at least one epoch".into());
        }
        self.validate()?;
        let end = (self.history.len() + usize::from(count)).min(usize::from(self.epochs));
        let mut block = BlockCost::default();
        let mut report = self.run_to(end, stop, &mut block)?;
        let completed = self.history.len();
        report.evidence["block_cost"] = serde_json::json!({
            "cumulative_steps": report.simulated_steps,
            "regenerated_steps": block.regenerated_steps,
            "completed_epochs": completed,
            "epochs_remaining": usize::from(self.epochs) - completed,
            "complete": report.artifact.is_some(),
        });
        report.simulated_steps = block.simulated_steps;
        Ok(report)
    }

    fn run_to(
        &mut self,
        end_epoch: usize,
        stop: &impl Fn() -> bool,
        block: &mut BlockCost,
    ) -> Result<Report, String> {
        let train = starts(Split::Train);
        let mut data = Vec::new();
        if !self.reinforcement && self.history.len() < end_epoch {
            let regenerating = self.steps != 0;
            let mut histogram = [0; 3];
            data.reserve(TRAIN * swing::DECISIONS);
            for &start in &train {
                if stop() {
                    return self.paused();
                }
                let episode = swing::trial(start, Conditions::Nominal, 1_000_000, true, |o| {
                    Ok(swing::teacher(o))
                })?;
                block.simulated_steps += u64::from(episode.score.steps);
                if regenerating {
                    block.regenerated_steps += u64::from(episode.score.steps);
                }
                labels(&episode, &mut data, &mut histogram)?;
            }
            if data.len() != TRAIN * swing::DECISIONS {
                return Err("incomplete energy demonstrations".into());
            }
            self.histogram = histogram;
            self.steps = self.steps.max(data.len() as u64 * 20);
        }
        let mut grad = vec![0.0; self.actor.schema().parameters()];
        let validation_starts = starts(Split::Validation);
        while self.history.len() < end_epoch {
            let epoch_seed = self.epoch_seed(self.history.len());
            let mut rng = Random(epoch_seed);
            if self.reinforcement {
                let mut order = train.clone();
                rng.shuffle(&mut order);
                while self.cursor < order.len() {
                    let start = self.cursor;
                    if !self.reinforce(
                        &order[start..start + RUNS],
                        epoch_seed ^ start as u64,
                        &mut grad,
                        stop,
                        block,
                    )? {
                        return self.paused();
                    }
                    self.cursor += RUNS;
                }
            } else {
                let mut order: Vec<_> = (0..data.len()).collect();
                rng.shuffle(&mut order);
                while self.cursor < order.len() {
                    if stop() {
                        return self.paused();
                    }
                    let end = (self.cursor + BATCH).min(order.len());
                    self.objective += supervised(
                        &mut self.actor,
                        &mut self.adam,
                        &mut grad,
                        &data,
                        &order[self.cursor..end],
                    )?;
                    self.seen += (end - self.cursor) as u64;
                    self.cursor = end;
                }
            }
            let Some(validation) = compare(
                &validation_starts,
                Conditions::Nominal,
                |o| self.actor.choose(o).map_err(Into::into),
                stop,
                block,
            )?
            else {
                return self.paused();
            };
            self.steps += validation.steps;
            if self
                .best
                .as_ref()
                .is_none_or(|(_, i)| validation.replaces(&self.history[*i].validation))
            {
                self.best = Some((self.actor.clone(), self.history.len()));
            }
            self.history.push(Epoch {
                validation,
                objective: self.objective / self.seen.max(1) as f64,
                updates: self.adam.updates,
                steps: self.steps,
                policy: checkpoint::policy_digest(&self.actor)?,
            });
            self.cursor = 0;
            self.objective = 0.0;
            self.seen = 0;
        }
        if self.history.len() < usize::from(self.epochs) {
            let mut report = self.paused()?;
            report.summary = format!(
                "Completed {} of {} epochs. Ready to continue from the saved checkpoint",
                self.history.len(),
                self.epochs,
            );
            report.evidence["epoch_boundary"] = true.into();
            return Ok(report);
        }
        let (best, index) = self.best.as_ref().ok_or("no validated policy")?;
        let mut steps = self.steps;
        let final_cases = final_starts(self.epochs)?;
        let Some(passive) = compare(
            &final_cases,
            Conditions::Nominal,
            |_| Ok(Pulse::Pass),
            stop,
            block,
        )?
        else {
            return self.paused();
        };
        let Some(reference) = compare(
            &final_cases,
            Conditions::Nominal,
            |o| Ok(swing::teacher(o)),
            stop,
            block,
        )?
        else {
            return self.paused();
        };
        let policy = |o| best.choose(o).map_err(String::from);
        let Some(learned) = compare(&final_cases, Conditions::Nominal, policy, stop, block)? else {
            return self.paused();
        };
        steps += passive.steps + reference.steps + learned.steps;
        let mut stress = Vec::new();
        let stress_cases = starts(Split::Stress);
        for condition in [
            Conditions::Delayed,
            Conditions::Heavy,
            Conditions::Gust,
            Conditions::Damped,
        ] {
            let Some(result) = compare(&stress_cases, condition, policy, stop, block)? else {
                return self.paused();
            };
            steps += result.steps;
            stress.push((condition, result));
        }
        // Rest is a published regression, kept outside the fresh exam. Keep
        // one complete autonomous trace for inspection and repeat its exact
        // commands with a smaller step to isolate solver sensitivity.
        let mut regression = Vec::with_capacity(TARGETS.len());
        let mut actions = Vec::new();
        let mut samples = Vec::new();
        for target in TARGETS {
            if stop() {
                return self.paused();
            }
            let run = swing::trial(
                Start::rest(target),
                Conditions::Nominal,
                1_000_000,
                target == 20,
                policy,
            )?;
            if target == 20 {
                actions.extend(run.frames.iter().map(|f| f.requested));
                samples.extend(run.frames.iter().step_by(10).copied());
            }
            steps += u64::from(run.score.steps);
            block.simulated_steps += u64::from(run.score.steps);
            regression.push((target, run.score));
        }
        let refined = if actions.len() == swing::DECISIONS {
            if stop() {
                return self.paused();
            }
            let mut inputs = actions.iter().copied();
            let replay =
                swing::trial(Start::rest(20), Conditions::Nominal, 500_000, false, |_| {
                    inputs
                        .next()
                        .ok_or_else(|| "incomplete frozen policy replay".into())
                })?;
            steps += u64::from(replay.score.steps);
            block.simulated_steps += u64::from(replay.score.steps);
            Some(replay.score)
        } else {
            None
        };
        let regression_ok = regression.iter().all(|(_, s)| s.feasible)
            && refined.as_ref().is_some_and(|s| s.feasible);
        let recommended = if regression_ok && learned.better_than(&reference) {
            "learned"
        } else {
            "energy"
        };
        let artifact = package::export_network(best, self.seed, self.reinforcement, *index + 1)?;
        Ok(Report {
            summary: format!(
                "Learned policy passed {}/48 trials, energy control passed {}/48. Prefer {recommended}",
                learned.passed(),
                reference.passed(),
            ),
            feasible: regression_ok && learned.passed() == learned.trials,
            simulated_steps: steps,
            evidence: serde_json::json!({
                "engine": ENGINE, "seed": self.seed, "split_seed": DATA_SEED, "epochs":self.history,
                "selected_epoch": *index + 1, "histogram":self.histogram, "reinforcement":self.reinforcement,
                "rollout":self.rollout,
                "passive":passive, "reference":reference, "learned":learned, "stress":stress,
                "final_starts":final_cases, "regression":regression, "half_step_replay":refined,
                "trace_start":Start::rest(20), "actions":actions, "samples":samples,
                "period_ns":swing::PERIOD_NS, "sample_stride":10,
                "recommended":recommended, "targets_deg":TARGETS,
            }),
            artifact: Some(artifact),
            checkpoint: Some(self.checkpoint()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critic_distinguishes_motion_from_rest_and_discounts_to_the_horizon() {
        let trainer = Trainer::new(7, 4, true).unwrap();
        let target = std::f32::consts::FRAC_PI_6;
        let rest = [0., 1., 0., 1., 1., 1.];
        let mut moving = rest;
        moving[2] = (9.81 * (1. - target.cos()) / 2.).sqrt();
        let advantage = |x, i| value(&trainer.critic, &critic_features(&x, i));
        assert!(advantage(rest, 0) < -2.);
        assert!(advantage(moving, 0).abs() < 1e-5);
        moving[2] *= -1.;
        assert!(advantage(moving, 0).abs() < 1e-5);
        let last = advantage(rest, swing::DECISIONS - 1);
        assert!((last + 0.02 * 9.81 * (1. - target.cos())).abs() < 1e-6);
        assert_eq!(advantage(rest, swing::DECISIONS), 0.);
    }

    fn rejects_before_and_after_serialization(state: &Trainer) {
        assert!(state.checkpoint().is_err());
        // A valid checksum over malformed input must not bypass validation.
        let bytes = serde_json::to_vec(&Snapshot {
            digest: state.digest().unwrap(),
            state,
        })
        .unwrap();
        assert!(Trainer::resume(&bytes).is_err());
    }

    #[test]
    fn epoch_pause_and_manual_stop_at_the_same_boundary_have_identical_checkpoints() {
        // Skip the first 23 batches, then collect and commit the last one
        // for real. Its stochastic episode must survive both kinds of stop.
        let mut start = Trainer::new(17, 2, true).unwrap();
        let prior = Batch {
            steps: (RUNS as u64 * SOLVER_STEPS) as u32,
            histogram: [(RUNS * swing::DECISIONS) as u16, 0, 0],
        };
        start.cursor = TRAIN - RUNS;
        start.histogram[0] = (start.cursor * swing::DECISIONS) as u32;
        start.seen = 2 * u64::from(start.histogram[0]);
        start.adam.updates = (start.cursor / RUNS) as u32 * prior.updates();
        start.batches = vec![prior; start.cursor / RUNS];
        start.steps = u64::from(start.histogram[0]) * 20;
        let seed = start.epoch_seed(0);
        let mut order = starts(Split::Train);
        Random(seed).shuffle(&mut order);
        let mut gradient = vec![0.; start.actor.schema().parameters()];
        assert!(
            start
                .reinforce(
                    &order[start.cursor..],
                    seed ^ start.cursor as u64,
                    &mut gradient,
                    &|| false,
                    &mut BlockCost::default(),
                )
                .unwrap()
        );
        start.cursor += RUNS;
        let prior_steps = start.steps;
        let bounded = start.clone().run_epochs(1, &|| false).unwrap();
        assert!(bounded.artifact.is_none());
        assert_eq!(bounded.evidence["epoch_boundary"], true);
        let cost = &bounded.evidence["block_cost"];
        assert_eq!(cost["completed_epochs"], 1);
        assert_eq!(cost["epochs_remaining"], 1);
        assert_eq!(cost["regenerated_steps"], 0);
        assert_eq!(
            cost["cumulative_steps"],
            prior_steps + bounded.simulated_steps
        );
        assert!(bounded.simulated_steps > 0);

        let validations = starts(Split::Validation).len();
        let polls = std::cell::Cell::new(0);
        let manual = start
            .run(&|| {
                polls.set(polls.get() + 1);
                polls.get() > validations
            })
            .unwrap();
        assert_eq!(manual.checkpoint, bounded.checkpoint);
        let resumed = Trainer::resume(bounded.checkpoint.as_deref().unwrap()).unwrap();
        assert_eq!(resumed.cursor, 0);
        assert_eq!(resumed.history.len(), 1);
        let trace = resumed.rollout.as_ref().unwrap();
        assert_eq!(trace.replay().unwrap(), trace.steps);
        assert!(
            trace
                .rows
                .iter()
                .all(|r| { r.seed == trace.start.seed && r.sampling_seed == trace.sampling_seed })
        );
        let mut changed = resumed.clone();
        changed.rollout.as_mut().unwrap().sampling_seed ^= 1;
        rejects_before_and_after_serialization(&changed);
        let mut changed = resumed.clone();
        changed.rollout.as_mut().unwrap().rows[0].old_log_p -= 0.1;
        rejects_before_and_after_serialization(&changed);
        let mut changed = resumed.clone();
        changed.rollout.as_mut().unwrap().actor = Network::new(Schema::AngleRateTarget, 19);
        rejects_before_and_after_serialization(&changed);
        let mut changed = resumed.clone();
        changed.batches[0].steps -= 1;
        rejects_before_and_after_serialization(&changed);
        let mut changed = resumed.clone();
        changed.best.as_mut().unwrap().0 = Network::new(Schema::AngleRateTarget, 3);
        rejects_before_and_after_serialization(&changed);
        let cancelled = resumed.run_epochs(1, &|| true).unwrap();
        assert_eq!(cancelled.checkpoint, bounded.checkpoint);
        assert_eq!(cancelled.simulated_steps, 0);
        assert_eq!(
            cancelled.evidence["block_cost"]["cumulative_steps"],
            prior_steps + bounded.simulated_steps
        );
    }

    #[test]
    fn interrupted_regeneration_charges_the_block_without_advancing_the_trainer() {
        let mut trainer = Trainer::new(7, 2, false).unwrap();
        assert!(trainer.clone().run_epochs(0, &|| false).is_err());
        // A resumed supervised trainer has already generated one complete set.
        trainer.steps = (TRAIN * swing::DECISIONS * 20) as u64;
        trainer.histogram[0] = (TRAIN * swing::DECISIONS) as u32;
        let checkpoint = trainer.paused().unwrap().checkpoint;
        let poll = std::cell::Cell::new(false);
        let report = trainer.run_epochs(1, &|| poll.replace(true)).unwrap();
        assert_eq!(report.checkpoint, checkpoint);
        assert_eq!(report.simulated_steps, 20_000);
        assert_eq!(report.evidence["block_cost"]["regenerated_steps"], 20_000);
        assert_eq!(report.evidence["block_cost"]["cumulative_steps"], 3_840_000);
        assert_eq!(report.evidence["block_cost"]["complete"], false);
    }

    #[test]
    fn batch_boundary_checkpoint_restores_parameters_optimizer_and_cursor() {
        let mut live = Trainer::new(17, 2, false).unwrap();
        live.histogram[0] = (TRAIN * swing::DECISIONS) as u32;
        live.steps = u64::from(live.histogram[0]) * 20;
        let mut gradient = vec![0.0; live.actor.schema().parameters()];
        let mut histogram = [0; 3];
        let mut data = Vec::new();
        let demo = swing::trial(
            starts(Split::Train)[0],
            Conditions::Nominal,
            1_000_000,
            true,
            |o| Ok(swing::teacher(o)),
        )
        .unwrap();
        labels(&demo, &mut data, &mut histogram).unwrap();
        let mut order: Vec<usize> = (0..data.len()).collect();
        Random(live.seed ^ (1 << 48)).shuffle(&mut order);
        let mut step = |s: &mut Trainer| {
            let next = s.cursor + BATCH;
            s.objective += supervised(
                &mut s.actor,
                &mut s.adam,
                &mut gradient,
                &data,
                &order[s.cursor..next],
            )
            .unwrap();
            s.seen += BATCH as u64;
            s.cursor = next;
        };
        step(&mut live);
        let checkpoint = live.paused().unwrap().checkpoint.unwrap();
        let mut restored = Trainer::resume(&checkpoint).unwrap();
        step(&mut live);
        step(&mut restored);
        assert_eq!(restored.adam.updates, 2);
        assert_eq!(restored.cursor, 2 * BATCH);
        assert_eq!(
            live.paused().unwrap().checkpoint,
            restored.paused().unwrap().checkpoint
        );
        restored.cursor += 1;
        rejects_before_and_after_serialization(&restored);
        restored.cursor += BATCH - 1;
        rejects_before_and_after_serialization(&restored);
    }
}
