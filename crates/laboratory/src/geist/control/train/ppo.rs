//! Clipped actor–critic updates for any resettable numerical binding. Training
//! and export use the very same action table, feature mapping and masks.
//! A checkpoint is a complete generation. No partially sampled trajectory or
//! partially applied Adam update can become the source of another rollout.

use super::{
    Config, Digest, Layout, Model, Scaling, Split, Stream,
    dense::{Adam, Buffers, softmax},
    fingerprint,
};
use crate::geist::control::{
    Decision, Feature, Mode, Router,
    trial::{self, Problem, Simulation},
};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Raw model output per choice, including any apply/pass/release gate.
    pub choices: Vec<Vec<f64>>,
    /// A choice with Some(i) needs a positive reading at sense i. Choice 0
    /// is always available and wins ties.
    pub masks: Vec<Option<usize>>,
    pub episodes: usize,
    pub segment: usize,
    pub discount: f64,
    pub decay: f64,
    pub clip: f64,
    pub updates: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            choices: vec![vec![0., 0.], vec![-0.5, 1.], vec![0.5, 1.]],
            masks: vec![],
            episodes: 8,
            segment: 128,
            discount: 0.99,
            decay: 0.95,
            clip: 0.2,
            updates: 2,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub problem: Problem,
    pub config: Config,
    pub settings: Settings,
    pub resume: Option<Checkpoint>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    state: State,
    seal: Digest,
}

impl Checkpoint {
    pub fn epoch(&self) -> u32 {
        self.state.epoch
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    task: Digest,
    epoch: u32,
    random: u64,
    actor: Network,
    critic: Network,
    best: Vec<f64>,
    best_epoch: u32,
    validation: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Network {
    params: Vec<f64>,
    optimizer: Adam,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub model: Model,
    pub checkpoint: Checkpoint,
    pub epoch: u32,
    pub best_epoch: u32,
    pub complete: bool,
    pub training: f64,
    pub validation: f64,
    pub best_validation: f64,
    pub test: Option<f64>,
    pub stress: Option<f64>,
    pub steps: u64,
    pub surrogate: f64,
    pub first_trajectory: Vec<Sample>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub generation: u32,
    pub seed: u64,
    pub time_ns: u64,
    pub observation: Vec<f64>,
    pub allowed: Vec<bool>,
    pub chosen: usize,
    pub old_log_probability: f64,
    pub value: f64,
    pub decision: Decision,
    pub applied: Vec<f64>,
    pub reward: f64,
    pub violation: bool,
    pub horizon: bool,
    pub segment_end: bool,
    pub advantage: f64,
}

fn identity(layout: &Layout) -> Scaling {
    let (inputs, outputs) = layout.dimensions();
    Scaling::identity(inputs, outputs)
}

impl Network {
    fn new(layout: &Layout, seed: u64) -> Result<Self, String> {
        Ok(Self {
            params: layout.initialize(None, &identity(layout), seed)?,
            optimizer: Adam::new(layout.size),
        })
    }

    fn valid(&self, size: usize, count: u64) -> bool {
        self.params.len() == size
            && self.params.iter().all(|v| v.is_finite())
            && self.optimizer.valid(size, count)
    }
}

struct Plan {
    actor: Layout,
    critic: Layout,
    task: Digest,
    steps: u64,
    batch_steps: u64,
}

impl Settings {
    fn validate(&self, p: &Problem) -> Result<(), String> {
        let n = self.choices.len();
        let b = &p.binding;
        if !(2..=32).contains(&n)
            || b.actions.is_empty()
            || b.outputs.saturating_mul(n) > 2048
            || self
                .choices
                .iter()
                .any(|x| x.len() != b.outputs || !x.iter().all(|v| v.is_finite()))
            || !(1..=256).contains(&self.episodes)
            || !(1..=10_000).contains(&self.segment)
            || !(1..=16).contains(&self.updates)
            || !(0.0..=1.0).contains(&self.discount)
            || !(0.0..=1.0).contains(&self.decay)
            || !(1e-6..1.0).contains(&self.clip)
            || (!self.masks.is_empty()
                && (self.masks.len() != n
                    || self.masks[0].is_some()
                    || self.masks.iter().flatten().any(|&i| i >= b.senses.len())))
        {
            return Err("Check actor choices, mask senses and PPO settings".into());
        }
        let mut sim = Simulation::new(p, None)?;
        let schema = sim.schema()?;
        // Prove every choice goes through the ordinary owner decoder.
        for choice in &self.choices {
            let mut r = Router::new(schema.clone(), b.clone(), &sim, Mode::Shadow)?;
            if r.begin(&mut sim, 0)?.is_some() {
                return Err("Unavailable initial policy boundary".into());
            }
            r.finish(&mut sim, 0, choice)?;
        }
        Ok(())
    }

    fn allowed(&self, input: &[f64]) -> Vec<bool> {
        (0..self.choices.len())
            .map(|i| {
                self.masks
                    .get(i)
                    .copied()
                    .flatten()
                    .is_none_or(|p| input[p] > 0.)
            })
            .collect()
    }

    // Compile the greedy masked decoder as a normal portable composition.
    // No dependency on a trainer or environment at inference.
    fn policy(&self, actor: &Layout, weights: &[f64]) -> Result<Model, String> {
        let mut net = actor.export(weights, &identity(actor))?;
        let (inputs, n) = actor.dimensions();
        let mut index = n;
        let mut source = String::from("m0=x0;m1=0;");
        let mut mask = vec![];
        for i in 1..n {
            let condition = if let Some(&Some(p)) = self.masks.get(i) {
                mask.push(format!("x{p}"));
                index += 1;
                format!("x{}>0 && x{i}>m0", index - 1)
            } else {
                format!("x{i}>m0")
            };
            write!(
                &mut source,
                "m1=if({condition},{i},m1);m0=if({condition},x{i},m0);"
            )
            .map_err(|e| e.to_string())?;
        }
        if !mask.is_empty() {
            net = Model::parallel(vec![net, Model::rule(&mask.join(","), inputs, mask.len())?])?;
        }
        let outputs = self.choices[0].len();
        for (j, fallback) in self.choices[0].iter().enumerate() {
            if j > 0 {
                source.push(',');
            }
            for (i, row) in self.choices.iter().enumerate().skip(1) {
                write!(&mut source, "if(m1=={i},{:e},", row[j]).map_err(|e| e.to_string())?;
            }
            write!(&mut source, "{fallback:e}").map_err(|e| e.to_string())?;
            source.extend(std::iter::repeat_n(')', n - 1));
        }
        Model::chain(vec![net, Model::rule(&source, index, outputs)?])
    }
}

impl Request {
    fn plan(&self) -> Result<Plan, String> {
        let p = &self.problem;
        let c = &self.config;
        let s = &self.settings;
        c.validate()?;
        let snap = p.validate()?;
        s.validate(p)?;
        let inputs = p.binding.senses.len();
        let actor = Layout::new(inputs, s.choices.len(), &c.hidden)?;
        let critic = Layout::new(inputs, 1, &c.hidden)?;
        let n = s.episodes * p.goal.horizon as usize;
        let per_sample = inputs + s.choices.len() + snap.schema.outputs.len() + 32;
        if n > 131_072
            || n.saturating_mul(per_sample) > 8 << 20
            || actor.size + critic.size > 524_288
            || !c.splits.is_empty()
            || !c.masks.is_empty()
        {
            return Err(
                "Reduce rollout or network size. PPO uses its own episode seeds and masks".into(),
            );
        }
        let task = fingerprint(&("geist/ppo/1", p, s, c), 64 << 20)?.0;
        let batch_steps = (s.updates * n.div_ceil(c.batch)) as u64;
        let epoch = if let Some(previous) = &self.resume {
            let state = &previous.state;
            let updates = batch_steps * u64::from(state.epoch);
            if state.task != task
                || state.epoch == 0
                || state.epoch > c.epochs
                || previous.seal != fingerprint(state, 128 << 20)?.0
                || !state.actor.valid(actor.size, updates)
                || !state.critic.valid(critic.size, updates)
                || state.best.len() != actor.size
                || state.best.iter().any(|x| !x.is_finite())
                || !state.validation.is_finite()
                || state.best_epoch > state.epoch
            {
                return Err(
                    "PPO checkpoint differs from the task, optimizer or action table".into(),
                );
            }
            state.epoch
        } else {
            0
        };
        let tests = 1 + usize::from(epoch == 0) + 2 * usize::from(epoch + 1 == c.epochs);
        let steps = p.charge((s.episodes + tests * c.episodes) as u64)?;
        let work = n * (1 + 3 * s.updates) + tests * c.episodes * p.goal.horizon as usize;
        actor.admit(work as u64)?;
        critic.admit(work as u64)?;
        Ok(Plan {
            actor,
            critic,
            task,
            steps,
            batch_steps,
        })
    }

    pub fn cost(&self) -> Result<u64, String> {
        if self
            .resume
            .as_ref()
            .is_some_and(|cp| cp.state.epoch >= self.config.epochs)
        {
            return Err("PPO training already complete".into());
        }
        Ok(self.plan()?.steps)
    }

    pub fn verify(&self, model: &Model) -> Result<(), String> {
        let plan = self.plan()?;
        let cp = self.resume.as_ref().ok_or("Missing PPO checkpoint")?;
        if self.settings.policy(&plan.actor, &cp.state.best)?.bytes()? != model.bytes()? {
            return Err("Saved deployment differs from the selected actor".into());
        }
        Ok(())
    }

    fn evaluate(
        &self,
        model: &Model,
        split: Split,
        stop: &impl Fn() -> bool,
    ) -> Result<f64, String> {
        let mut seeds = Stream(
            self.config.split_seed
                ^ match split {
                    Split::Validation => 0xbe6b_d3c3,
                    Split::Test => 0xa310_b47d,
                    Split::Stress => 0x858b_22ed,
                    Split::Train => return Err("No held-out training split".into()),
                },
        );
        let mut runner = trial::Runner::new(&self.problem)?;
        let mut score = 0.;
        for _ in 0..self.config.episodes {
            score += runner.score(model, seeds.next(), split, stop)?;
        }
        if !score.is_finite() {
            return Err("PPO validation return overflowed".into());
        }
        Ok(score / self.config.episodes as f64)
    }

    fn collect(
        &self,
        plan: &Plan,
        state: &State,
        rng: &mut Stream,
        stop: &impl Fn() -> bool,
    ) -> Result<Vec<Sample>, String> {
        let p = &self.problem;
        let settings = &self.settings;
        let mut actor = plan
            .actor
            .export(&state.actor.params, &identity(&plan.actor))?
            .prepare()?;
        let mut critic = plan
            .critic
            .export(&state.critic.params, &identity(&plan.critic))?
            .prepare()?;
        let mut logits = vec![0.; settings.choices.len()];
        let mut probabilities = vec![0.; logits.len()];
        let mut rows = Vec::with_capacity(p.goal.horizon as usize * settings.episodes);
        let mut sim = Simulation::new(p, None)?;
        for _ in 0..settings.episodes {
            let seed = rng.next();
            sim.restart(&p.goal, Some((seed, Split::Train)))?;
            let mut router = Router::new(sim.schema()?, p.binding.clone(), &sim, Mode::Live)?;
            let begin = rows.len();
            for i in 0..p.goal.horizon {
                if stop() {
                    return Err("PPO rollout cancelled".into());
                }
                let time_ns = sim.now();
                if router.begin(&mut sim, time_ns)?.is_some() {
                    return Err("Simulation missed a policy boundary".into());
                }
                let observation = router.input().to_vec();
                let allowed = settings.allowed(&observation);
                actor.infer(&observation, &mut logits)?;
                let mut value = [0.];
                critic.infer(&observation, &mut value)?;
                softmax(&logits, Some(&allowed), &mut probabilities)?;
                let u = (rng.next() >> 11) as f64 / 9_007_199_254_740_992.;
                let mut cumulative = 0.;
                let mut chosen = 0;
                for (index, &mass) in probabilities.iter().enumerate() {
                    if mass > 0. {
                        chosen = index;
                        cumulative += mass;
                        if u < cumulative {
                            break;
                        }
                    }
                }
                let decision = router.finish(&mut sim, time_ns, &settings.choices[chosen])?;
                sim.advance_until(stop)?;
                // Integration resolves the shared force limit, masks an
                // out-of-scope role and consumes each impulse only once.
                // Preserve the sampled index separately for the surrogate.
                let applied = sim.levels().to_vec();
                let horizon = i + 1 == p.goal.horizon;
                let (cost, violation) = trial::penalty(&mut sim, &p.goal, horizon)?;
                let reward = -cost;
                if !reward.is_finite() {
                    return Err("PPO reward overflow".into());
                }
                rows.push(Sample {
                    generation: state.epoch,
                    seed,
                    time_ns,
                    observation,
                    allowed,
                    chosen,
                    decision,
                    applied,
                    reward,
                    violation,
                    horizon,
                    segment_end: horizon || (i as usize + 1).is_multiple_of(settings.segment),
                    old_log_probability: probabilities[chosen].ln(),
                    value: value[0],
                    advantage: 0.,
                });
            }
            // A segment end bootstraps the next value but never carries the
            // next segment's advantage. A scored endpoint has no continuation.
            let (mut next, mut trace) = (0., 0.);
            for row in rows[begin..].iter_mut().rev() {
                if row.segment_end {
                    trace = 0.;
                }
                let delta = row.reward + settings.discount * next - row.value;
                trace = delta + settings.discount * settings.decay * trace;
                if !trace.is_finite() {
                    return Err("Invalid advantage".into());
                }
                row.advantage = trace;
                next = row.value;
            }
        }
        Ok(rows)
    }

    pub fn run(mut self, stop: impl Fn() -> bool) -> Result<Report, String> {
        let plan = self.plan()?;
        if self
            .resume
            .as_ref()
            .is_some_and(|cp| cp.state.epoch >= self.config.epochs)
        {
            return Err("PPO training already complete".into());
        }
        let s = &self.settings;
        let mut state = if let Some(cp) = self.resume.take() {
            cp.state
        } else {
            let actor = Network::new(&plan.actor, self.config.seed)?;
            let best = actor.params.clone();
            let model = s.policy(&plan.actor, &best)?;
            State {
                task: plan.task,
                epoch: 0,
                random: self.config.seed ^ 0x5689_ac3b,
                actor,
                critic: Network::new(&plan.critic, self.config.seed ^ 0x7f7a_9fb9)?,
                best,
                best_epoch: 0,
                validation: self.evaluate(&model, Split::Validation, &stop)?,
            }
        };
        let mut rng = Stream(state.random);
        let mut rows = self.collect(&plan, &state, &mut rng, &stop)?;
        let mut actor = Buffers::new(&plan.actor);
        let mut critic = Buffers::new(&plan.critic);
        let mut order: Vec<usize> = (0..rows.len()).collect();
        let mut objective = 0.;
        let mut updates = 0;
        for _ in 0..s.updates {
            for i in (1..order.len()).rev() {
                order.swap(i, (rng.next() % (i as u64 + 1)) as usize);
            }
            for batch in order.chunks(self.config.batch) {
                if stop() {
                    return Err("PPO update cancelled".into());
                }
                actor.gradient.fill(0.);
                critic.gradient.fill(0.);
                for &i in batch {
                    let row = &rows[i];
                    actor.accumulate_with(
                        &plan.actor,
                        &state.actor.params,
                        &row.observation,
                        |z, d| {
                            let (winner, log_sum) = softmax(z, Some(&row.allowed), d)?;
                            let log_p = z[row.chosen] - z[winner] - log_sum;
                            let ratio = (log_p - row.old_log_probability).exp();
                            let plain = ratio * row.advantage;
                            let clipped = ratio.clamp(1. - s.clip, 1. + s.clip) * row.advantage;
                            if !plain.is_finite() || !clipped.is_finite() {
                                return Err("PPO probability ratio overflow".into());
                            }
                            objective += plain.min(clipped);
                            d[row.chosen] -= 1.;
                            let scale = if plain <= clipped { plain } else { 0. };
                            for x in d {
                                *x *= scale;
                            }
                            Ok(())
                        },
                    )?;
                    critic.accumulate_with(
                        &plan.critic,
                        &state.critic.params,
                        &row.observation,
                        |z, d| {
                            d[0] = z[0] - (row.value + row.advantage);
                            Ok(())
                        },
                    )?;
                }
                state.actor.optimizer.apply(
                    &mut state.actor.params,
                    &actor.gradient,
                    batch.len(),
                    self.config.learning_rate,
                )?;
                state.critic.optimizer.apply(
                    &mut state.critic.params,
                    &critic.gradient,
                    batch.len(),
                    self.config.learning_rate,
                )?;
                updates += 1;
            }
        }
        if updates != plan.batch_steps || !objective.is_finite() {
            return Err("PPO update count or return differs from reservation".into());
        }
        state.epoch += 1;
        state.random = rng.0;
        let candidate = s.policy(&plan.actor, &state.actor.params)?;
        let validation = self.evaluate(&candidate, Split::Validation, &stop)?;
        if validation > state.validation {
            state.validation = validation;
            state.best_epoch = state.epoch;
            state.best.clone_from(&state.actor.params);
        }
        let model = s.policy(&plan.actor, &state.best)?;
        let complete = state.epoch == self.config.epochs;
        let test = complete
            .then(|| self.evaluate(&model, Split::Test, &stop))
            .transpose()?;
        let stress = complete
            .then(|| self.evaluate(&model, Split::Stress, &stop))
            .transpose()?;
        let seal = fingerprint(&state, 128 << 20)?.0;
        let training = rows.iter().map(|r| r.reward).sum::<f64>() / rows.len() as f64;
        if !training.is_finite() {
            return Err("PPO return overflow".into());
        }
        let surrogate = objective / (rows.len() * s.updates) as f64;
        rows.truncate(self.problem.goal.horizon as usize);
        Ok(Report {
            model,
            complete,
            training,
            validation,
            test,
            stress,
            surrogate,
            best_validation: state.validation,
            best_epoch: state.best_epoch,
            epoch: state.epoch,
            steps: plan.steps,
            checkpoint: Checkpoint { state, seal },
            first_trajectory: rows,
        })
    }
}
