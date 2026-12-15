//! General numerical policy fitting for the bounded Laboratory worker.
//!
//! Supervised labels are in the model's output coordinates. A reward search
//! scores the actual deployment model through the caller's resettable simulator.
//! Neither route owns a binding or has any way to issue Workspace operations.
//! Only the selected model is needed for inference. Checkpoints remain private
//! training data and must be paired with the original rows or frozen simulator.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::model::Model;
use crate::geist::{Digest, fingerprint};

mod data;
mod dense;
pub mod latent;
pub mod ppo;
pub mod settle;
mod session;
mod simulation;

use data::Dataset;
pub use data::{evaluate, teacher_examples, teacher_target};
pub(in crate::geist::control) use dense::winner;
use dense::{Layout, Scaling};
pub use session::{Checkpoint, Epoch};
use session::{Experiment, Job, Schedule, State, Totals};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Split {
    Train,
    Validation,
    Test,
    Stress,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Loss {
    #[default]
    Mse,
    /// The label is a distribution over the legal classes in output order.
    /// Inference produces linear logits, with the first class winning ties.
    CrossEntropy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    /// Recoveries and augmentations share the original trajectory's ID.
    pub episode: u64,
    pub input: Vec<f64>,
    pub target: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub seed: u64,
    /// A separate seed keeps examples and simulator starts comparable when
    /// repeating an experiment with different optimizer seeds.
    pub split_seed: u64,
    pub epochs: u32,
    /// Empty for a linear readout. Otherwise each hidden layer uses tanh.
    pub hidden: Vec<usize>,
    pub batch: usize,
    pub learning_rate: f64,
    pub loss: Loss,
    /// Optional legal-choice mask per demonstration. False labels must carry
    /// no mass. A refused action must never be recorded as an intentional pass.
    pub masks: Vec<Vec<bool>>,
    /// Optional complete assignment, e.g. to freeze an existing exam cohort
    /// while adding recoveries, or to provide real stress episodes.
    pub splits: BTreeMap<u64, Split>,
    /// Even number of paired perturbations evaluated per search generation.
    pub population: usize,
    /// Rollouts per search candidate and per evaluation partition.
    pub episodes: usize,
    /// Perturbation magnitude in parameter coordinates.
    pub noise: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            seed: 7,
            split_seed: 0x6d92_c7b1_f973_c15a,
            epochs: 20,
            hidden: vec![32, 32],
            batch: 128,
            learning_rate: 0.001,
            loss: Loss::Mse,
            masks: vec![],
            splits: BTreeMap::new(),
            population: 16,
            episodes: 4,
            noise: 0.05,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=4096).contains(&self.epochs)
            || !(1..=4096).contains(&self.batch)
            || self.hidden.len() > 15
            || self.hidden.iter().any(|w| !(1..=4096).contains(w))
            || !self.learning_rate.is_finite()
            || !(1e-12..=1.0).contains(&self.learning_rate)
        {
            return Err(
                "Invalid training horizon, batch size, hidden widths or learning rate".into(),
            );
        }
        if !(2..=1024).contains(&self.population)
            || !self.population.is_multiple_of(2)
            || !(1..=4096).contains(&self.episodes)
            || !self.noise.is_finite()
            || !(1e-12..=10.0).contains(&self.noise)
        {
            return Err(
                "Choose an even search population, positive rollout count and finite noise".into(),
            );
        }
        Ok(())
    }

    /// External trainers consume the same validated examples but need not
    /// use the CPU trainer's dense topology or parameter budget.
    pub(super) fn validate_examples(&self, rows: &[Example]) -> Result<(), String> {
        Dataset::new(rows, self).map(|_| ())
    }

    /// Count examples processed, including baseline, validation and final
    /// evaluation, before allocating optimizer buffers or dispatching a worker.
    pub fn fit_steps(
        &self,
        rows: &[Example],
        resume: Option<&Checkpoint>,
        epochs: u32,
    ) -> Result<u64, String> {
        let data = Dataset::new(rows, self)?;
        if resume.is_some_and(|cp| cp.task() != data.digest) {
            return Err(
                "The demonstration set changed. Start a new fit or fine-tune from weights".into(),
            );
        }
        let layout = Layout::new(data.inputs(), data.outputs(), &self.hidden)?;
        let steps = data.schedule().reserve(self, resume, epochs)?;
        layout.admit(steps)?;
        Ok(steps)
    }

    pub(super) fn admit_decisions(
        &self,
        inputs: usize,
        outputs: usize,
        count: u64,
    ) -> Result<(), String> {
        Layout::new(inputs, outputs, &self.hidden)?.admit(count)
    }

    /// Count whole rollouts. The caller converts this to solver steps using
    /// its fixed horizon and reserves that cost before worker dispatch.
    pub fn search_steps(&self, resume: Option<&Checkpoint>, epochs: u32) -> Result<u64, String> {
        Schedule::search(self)?.reserve(self, resume, epochs)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Score {
    pub rows: usize,
    pub loss: f64,
    pub accuracy: Option<f64>,
    /// ID of the trajectory containing the largest individual loss.
    pub worst_episode: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub summary: String,
    pub training: Score,
    pub validation: Option<Score>,
    pub test: Option<Score>,
    pub stress: Option<Score>,
    pub synthetic_stress: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Best frozen model seen so far, with normalization already folded in.
    /// On a stop before baseline evaluation this is the unscored initializer.
    pub model: Model,
    pub checkpoint: Checkpoint,
    pub complete: bool,
    pub stopped: bool,
    pub epochs: u32,
    pub best_epoch: u32,
    pub training: f64,
    /// Falls back to training loss when no validation episode exists.
    /// Never claim held-out performance unless has_validation is true.
    pub validation: f64,
    pub has_validation: bool,
    pub test: Option<f64>,
    pub stress: Option<f64>,
    /// Row evaluations or complete simulator rollouts in this dispatch.
    pub steps: u64,
    /// Sizes in Train, Validation, Test, Stress order.
    pub split_counts: [usize; 4],
    pub synthetic_stress: bool,
    pub class_histogram: Vec<usize>,
    pub summary: String,
}

/// Run up to `epochs` additional epochs, including the remainder of any
/// interrupted epoch. A supplied initial model starts a fresh Adam optimizer.
/// Resume restores the exact optimizer, partial scores and deterministic order.
pub fn fit(
    rows: &[Example],
    config: &Config,
    initial: Option<&Model>,
    resume: Option<&Checkpoint>,
    epochs: u32,
    stop: impl Fn() -> bool,
) -> Result<Report, String> {
    let mut data = Dataset::new(rows, config)?;
    let job = Job {
        layout: Layout::new(data.inputs(), data.outputs(), &config.hidden)?,
        config,
        schedule: data.schedule(),
        scaling: data.scaling()?,
        task: data.digest,
        stop: &stop,
    };
    job.run(&mut data, initial, resume, epochs)
}

/// Maximize return with paired, two-sided parameter perturbations. `task`
/// identifies the frozen binding, evaluation contract and simulator revision.
/// Every callback must reset to the supplied seed. It receives an inert model
/// and a named split, never a live controller or mutable training state.
#[expect(
    clippy::too_many_arguments,
    reason = "The worker supplies a frozen task, its two dimensions, run state and callbacks independently"
)]
pub fn search(
    inputs: usize,
    outputs: usize,
    task: Digest,
    config: &Config,
    initial: Option<&Model>,
    resume: Option<&Checkpoint>,
    epochs: u32,
    rollout: impl FnMut(&Model, u64, Split) -> Result<f64, String>,
    stop: impl Fn() -> bool,
) -> Result<Report, String> {
    let schedule = Schedule::search(config)?;
    let job = Job {
        layout: Layout::new(inputs, outputs, &config.hidden)?,
        config,
        schedule,
        scaling: Scaling::identity(inputs, outputs),
        task,
        stop: &stop,
    };
    job.run(&mut simulation::Simulator(rollout), initial, resume, epochs)
}

// SplitMix64 indexed by independent streams. Reconstructing a permutation or
// direction from its epoch is cheaper than serializing a whole training batch.
struct Stream(u64);

impl Stream {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    fn signed(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (2.0 / (1u64 << 53) as f64) - 1.0
    }
}
