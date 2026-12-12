use super::{Dataset, Digest, Horizon, accepts};
use crate::geist::control::model::Prepared;
use crate::geist::fingerprint;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// Explicit effective levels in owner order, after limits and arbitration.
    pub action: Vec<f64>,
    pub events: Vec<f64>,
    pub duration_ns: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub label: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub port: usize,
    pub target: f64,
    /// Hard limits for every state including calibration residuals.
    pub min: f64,
    pub max: f64,
    pub weight: f64,
    pub terminal_weight: f64,
    pub max_error: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub generation: Digest,
    pub start_id: Digest,
    pub start: Vec<f64>,
    /// Recurrent predictors need the actual history at this root. The host
    /// supplies model memory for exactly this policy revision and observation.
    pub memory: Vec<f64>,
    pub goals: Vec<Goal>,
    pub effort: f64,
    pub minimum_validation_episodes: usize,
    /// Candidate zero is ordinary behavior. All alternatives share forcing,
    /// timing, start, objective and conditions.
    pub candidates: Vec<Candidate>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Score {
    pub index: usize,
    pub cost: Option<f64>,
    pub declined: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ranking {
    pub task: Digest,
    pub scores: Vec<Score>,
    pub best: Option<usize>,
    pub best_trajectory: Vec<Vec<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Verified {
    pub scores: Vec<Score>,
    pub selected: Option<usize>,
    /// None means leave the owner alone. Recheck all authority, time, state
    /// and command limits even for this single selected first proposal.
    pub proposal: Option<Step>,
    pub false_safe: u32,
    pub missed_feasible: u32,
    pub exhaustive: bool,
    /// Most confidently ranked candidate the owner refused.
    pub worst_false_safe: Option<usize>,
    /// Measured cost of the predicted winner minus the owner's optimum.
    /// This is only known after exhaustive search and a feasible winner.
    pub regret: Option<f64>,
}

/// Evaluate from the exact same private starting point every time. An owner
/// may refuse any step. The result is never authority for a live write.
pub trait Preview {
    fn root(&self) -> Result<(Digest, Digest), String>;
    fn trial(&mut self, steps: &[Step]) -> Result<Vec<Vec<f64>>, String>;
}

impl Plan {
    fn validate(&self, data: &Dataset, horizon: usize) -> Result<(), String> {
        let ports = &data.schema.inputs;
        if self.generation != data.schema.digest()?
            || self.start_id == [0; 32]
            || !accepts(ports, &self.start)
            || self.goals.is_empty()
            || self.goals.len() > 256
            || self.minimum_validation_episodes == 0
            || !self.effort.is_finite()
            || self.effort < 0.
            || !(1..=4096).contains(&self.candidates.len())
            || !(1..=1024).contains(&horizon)
            || self
                .candidates
                .len()
                .saturating_mul(horizon)
                .saturating_mul(ports.len() + data.width() + self.goals.len())
                > 8 << 20
        {
            return Err("Stale starting state or oversized planning problem".into());
        }
        for g in &self.goals {
            let c = ports.get(g.port).ok_or("Missing goal port")?;
            if !c.accepts(g.min)
                || !c.accepts(g.max)
                || !c.accepts(g.target)
                || !(g.min..=g.max).contains(&g.target)
                || [g.weight, g.terminal_weight, g.max_error]
                    .iter()
                    .any(|&v| !v.is_finite() || v < 0.)
            {
                return Err("Incompatible limit, weight, target or uncertainty budget".into());
            }
        }
        for (i, candidate) in self.candidates.iter().enumerate() {
            if candidate.steps.len() != horizon
                || candidate.label.trim().is_empty()
                || candidate.label.len() > 256
            {
                return Err("Every named plan must use the same horizon".into());
            }
            for (k, step) in candidate.steps.iter().enumerate() {
                data.check_action(&step.action, &step.events, step.duration_ns)?;
                let reference = &self.candidates[0].steps[k];
                if reference.action != data.ordinary
                    || step.events != reference.events
                    || step.duration_ns != reference.duration_ns
                {
                    return Err(format!(
                        "Candidate {i} needs the same ordinary baseline, clock and disturbances"
                    ));
                }
            }
        }
        Ok(())
    }

    fn cost(
        &self,
        data: &Dataset,
        steps: &[Step],
        states: &[Vec<f64>],
        calibration: Option<&[Horizon]>,
    ) -> Result<f64, String> {
        if states.len() != steps.len() {
            return Err("Incomplete private trajectory".into());
        }
        let mut total = 0.;
        for (k, (step, state)) in steps.iter().zip(states).enumerate() {
            if !accepts(&data.schema.inputs, state) {
                return Err("Predicted or measured state left the declared domain".into());
            }
            let dt = step.duration_ns as f64 * 1e-9;
            let effort = step
                .action
                .iter()
                .zip(&data.ordinary)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>();
            total += self.effort * dt * effort;
            for goal in &self.goals {
                let value = state[goal.port];
                let radius = if let Some(curve) = calibration {
                    let estimates = &curve[k];
                    if estimates.validation_episodes < self.minimum_validation_episodes {
                        return Err(format!(
                            "Insufficient validation episodes at step {}",
                            k + 1
                        ));
                    }
                    estimates.radius.as_ref().ok_or("No validation range")?[goal.port]
                } else {
                    0.
                };
                if radius > goal.max_error || value - radius < goal.min || value + radius > goal.max
                {
                    return Err(format!(
                        "Goal {} exceeded its limits at step {}",
                        goal.port,
                        k + 1
                    ));
                }
                let terminal = if k + 1 == states.len() {
                    goal.terminal_weight
                } else {
                    0.
                };
                total += (value - goal.target).powi(2) * (goal.weight * dt + terminal);
            }
            if !total.is_finite() {
                return Err("Invalid plan cost".into());
            }
        }
        Ok(total)
    }

    pub(super) fn rank(
        &self,
        data: &Dataset,
        horizons: &[Horizon],
        domain: &[(f64, f64)],
        machine: &mut Prepared,
        stop: &impl Fn() -> bool,
    ) -> Result<Ranking, String> {
        self.validate(data, horizons.len())?;
        let mut input = Vec::with_capacity(domain.len());
        let mut states = vec![vec![0.; self.start.len()]; horizons.len()];
        let mut best_trajectory = vec![];
        let mut scores = Vec::with_capacity(self.candidates.len());
        let mut best = None;
        let mut lowest = f64::INFINITY;
        for (index, candidate) in self.candidates.iter().enumerate() {
            if stop() {
                return Err("Planning cancelled".into());
            }
            machine.restore(&self.memory)?;
            let mut prediction = || -> Result<f64, String> {
                for (k, step) in candidate.steps.iter().enumerate() {
                    if k.is_multiple_of(32) && stop() {
                        return Err("Planning cancelled".into());
                    }
                    input.clear();
                    input.extend_from_slice(if k == 0 { &self.start } else { &states[k - 1] });
                    data.append(&mut input, &step.action, &step.events, step.duration_ns);
                    if input
                        .iter()
                        .zip(domain)
                        .any(|(x, (lo, hi))| x < lo || x > hi)
                    {
                        return Err(format!("Unfamiliar state or action at step {}", k + 1));
                    }
                    machine.infer(&input, &mut states[k])?;
                }
                self.cost(data, &candidate.steps, &states, Some(horizons))
            };
            let cost = prediction();
            if stop() {
                return Err("Planning cancelled".into());
            }
            if let Ok(value) = cost
                && value < lowest
            {
                lowest = value;
                best = Some(index);
                best_trajectory.clone_from(&states);
            }
            scores.push(Score {
                index,
                cost: cost.as_ref().ok().copied(),
                declined: cost.err(),
            });
        }
        Ok(Ranking {
            task: fingerprint(self, 64 << 20)?.0,
            scores,
            best,
            best_trajectory,
        })
    }

    /// Run without a learned predictor, or screen the highest-ranked plans
    /// and the ordinary baseline. The budget is a hard cap on owner trials.
    pub fn verify(
        &self,
        data: &Dataset,
        ranking: Option<&Ranking>,
        budget: usize,
        owner: &mut dyn Preview,
        stop: impl Fn() -> bool,
    ) -> Result<Verified, String> {
        data.contract()?;
        let horizon = self.candidates.first().ok_or("No candidates")?.steps.len();
        self.validate(data, horizon)?;
        let count = self.candidates.len();
        if budget == 0 || budget > 4096 {
            return Err("Choose a positive private trial budget".into());
        }
        let mut order: Vec<_> = (1..count).collect();
        if let Some(r) = ranking {
            if r.task != fingerprint(self, 64 << 20)?.0
                || r.scores.len() != count
                || r.scores
                    .iter()
                    .enumerate()
                    .any(|(i, s)| s.index != i || s.cost.is_some_and(|v| !v.is_finite() || v < 0.))
            {
                return Err("Stale ranking".into());
            }
            order.sort_by(|&a, &b| {
                let cost = |i: usize| r.scores[i].cost.unwrap_or(f64::INFINITY);
                cost(a).total_cmp(&cost(b)).then(a.cmp(&b))
            });
        }
        let (mut false_safe, mut missed_feasible) = (0, 0);
        let mut worst_false_safe = None;
        let mut best_mistake = f64::INFINITY;
        let mut scores = Vec::new();
        let mut selected = None;
        let mut lowest = f64::INFINITY;
        let root = (self.generation, self.start_id);
        for index in std::iter::once(0).chain(order).take(budget) {
            if stop() || owner.root()? != root {
                return Err("Planning stopped or the owner changed".into());
            }
            let steps = &self.candidates[index].steps;
            let result = owner
                .trial(steps)
                .and_then(|states| self.cost(data, steps, &states, None));
            if let Some(r) = ranking {
                let predicted = r.scores[index].cost.is_some();
                if let Some(estimated) = r.scores[index].cost
                    && result.is_err()
                    && estimated < best_mistake
                {
                    best_mistake = estimated;
                    worst_false_safe = Some(index);
                }
                false_safe += u32::from(predicted && result.is_err());
                missed_feasible += u32::from(!predicted && result.is_ok());
            }
            if let Ok(value) = result
                && (value < lowest || (value == lowest && selected.is_some_and(|s| index < s)))
            {
                selected = Some(index);
                lowest = value;
            }
            scores.push(Score {
                index,
                cost: result.as_ref().ok().copied(),
                declined: result.err(),
            });
        }
        if stop() || owner.root()? != root {
            return Err("Withdrawn plan after preview".into());
        }
        let proposal = selected
            .and_then(|i| self.candidates[i].steps.first())
            .filter(|s| s.action != data.ordinary)
            .cloned();
        let exhaustive = scores.len() == count;
        let regret = ranking
            .filter(|_| exhaustive)
            .and_then(|r| r.best)
            .and_then(|id| {
                scores
                    .iter()
                    .find(|s| s.index == id)?
                    .cost
                    .map(|cost| cost - lowest)
            });
        Ok(Verified {
            worst_false_safe,
            regret,
            exhaustive,
            scores,
            selected,
            proposal,
            false_safe,
            missed_feasible,
        })
    }
}
