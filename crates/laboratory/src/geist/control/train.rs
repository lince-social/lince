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
    CrossEntropy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub episode: u64,
    pub input: Vec<f64>,
    pub target: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub seed: u64,
    pub split_seed: u64,
    pub epochs: u32,
    pub hidden: Vec<usize>,
    pub batch: usize,
    pub learning_rate: f64,
    pub loss: Loss,
    pub masks: Vec<Vec<bool>>,
    pub splits: BTreeMap<u64, Split>,
    pub population: usize,
    pub episodes: usize,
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

    pub(super) fn validate_examples(&self, rows: &[Example]) -> Result<(), String> {
        Dataset::new(rows, self).map(|_| ())
    }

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
    pub model: Model,
    pub checkpoint: Checkpoint,
    pub complete: bool,
    pub stopped: bool,
    pub epochs: u32,
    pub best_epoch: u32,
    pub training: f64,
    pub validation: f64,
    pub has_validation: bool,
    pub test: Option<f64>,
    pub stress: Option<f64>,
    pub steps: u64,
    pub split_counts: [usize; 4],
    pub synthetic_stress: bool,
    pub class_histogram: Vec<usize>,
    pub summary: String,
}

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
