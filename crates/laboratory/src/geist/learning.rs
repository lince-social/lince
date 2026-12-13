//! Numerical studies run in the Laboratory worker. A result contains *proposals*
//! and immutable evidence. Loading a result never starts a controller.
use serde::{Deserialize, Serialize};

pub mod feedback;
pub mod karma;
pub mod network;
pub mod package;
pub mod performance;
pub mod predict;
pub mod skills;
pub mod swing;
pub mod teaching;
pub mod training;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Study {
    Demonstrate {
        target_degrees: u8,
    },
    Swing {
        seed: u64,
        epochs: u8,
        reinforcement: bool,
    },
    Resume {
        checkpoint: Vec<u8>,
    },
    Replay {
        artifact: Vec<u8>,
        target_degrees: u8,
    },
    Wind,
    Forecast {
        updates: u16,
    },
    Bell,
    ImportExample,
    Import {
        manifest: package::Manifest,
        payload: Vec<u8>,
    },
}

impl Study {
    /// Resolve the seed before sealing an experiment. Reading an optimizer
    /// checkpoint or policy envelope cannot activate the model or run a trial.
    pub fn seed(&self) -> Result<u64, String> {
        const DEFAULT_SEED: u64 = 7;
        match self {
            Self::Swing { seed, .. } => Ok(*seed),
            Self::Resume { checkpoint } => Ok(training::Trainer::resume(checkpoint)?.seed()),
            Self::Replay { artifact, .. } => Ok(package::seed(artifact)?.unwrap_or(DEFAULT_SEED)),
            Self::Forecast { .. } | Self::Bell => Ok(predict::MODEL_SEED),
            Self::Demonstrate { .. } | Self::Wind | Self::ImportExample | Self::Import { .. } => {
                Ok(DEFAULT_SEED)
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub summary: String,
    pub feasible: bool,
    pub simulated_steps: u64,
    pub evidence: serde_json::Value,
    pub artifact: Option<Vec<u8>>,
    pub checkpoint: Option<Vec<u8>>,
}

pub fn run(study: Study, stop: impl Fn() -> bool) -> Result<Report, String> {
    if stop() && !matches!(&study, Study::Resume { .. } | Study::Swing { .. }) {
        return Err("study cancelled".into());
    }
    match study {
        Study::Demonstrate { target_degrees } => swing::demonstrate(target_degrees),
        Study::Swing {
            seed,
            epochs,
            reinforcement,
        } => training::Trainer::new(seed, epochs, reinforcement)?.run(&stop),
        Study::Resume { checkpoint } => training::Trainer::resume(&checkpoint)?.run(&stop),
        Study::Replay {
            artifact,
            target_degrees,
        } => package::replay(&artifact, target_degrees, &stop),
        Study::Wind => karma::search(&stop),
        Study::Forecast { updates } => predict::forecast(updates, &stop),
        Study::Bell => predict::bell(&stop),
        Study::ImportExample => {
            let (manifest, payload) = package::affine_example();
            package::import(manifest, payload)
        }
        Study::Import { manifest, payload } => package::import(manifest, payload),
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }

    fn uniform(&mut self) -> f32 {
        (self.next() >> 40) as f32 * (1.0 / 16_777_216.0)
    }

    fn shuffle<T>(&mut self, rows: &mut [T]) {
        for i in (1..rows.len()).rev() {
            rows.swap(i, (self.next() % (i as u64 + 1)) as usize);
        }
    }
}

#[cfg(test)]
mod tests;
