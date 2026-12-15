//! Continuous braking is a different task from the three-choice swing policy.
//! The exported model accepts physical readings in SI units. Preprocessing,
//! normalization and the signed torque decoder travel with its weights.
use super::{
    Config, Digest, Layout, Model, Scaling, Stream,
    dense::{Adam, Buffers},
    fingerprint,
};
use crate::geist::control::{
    Binding, Channel, Schema, model::Prepared, project::Project, store::Snapshot, trial::World,
};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

mod solver;
pub use solver::{Assessment, Comparison, Evaluation, Failure, Interval, Scenario, Trial};
pub(crate) use solver::description;
#[cfg(test)]
mod tests;

pub const PERIOD_NS: u64 = 20_000_000;
pub const SEEDS: [u64; 3] = [7, 17, 27];
pub const STEPS: u64 = (64 + 16) * 10_000;
const CONTRACT: &str = "pendulum/down/+z/settle/verlet-ms/v1";
const VALIDATION: u64 = 0xbe3a_d39b;
const TORQUE: f64 = 0.5;
const DECISIONS: usize = 500;
const BATCH: usize = 128;
const ROWS: usize = 64 * DECISIONS;

/// A source stamp belongs to the host. Text messages supply only the payload.
/// The positive axis is the normal of the planar fixture at its bound origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub hinge: u64,
    pub generation: u64,
    pub positive_axis: [i8; 3],
    pub origin: u64,
    pub time_ns: u64,
}

pub enum Sample<'a> {
    Joint { angle_rad: f64, speed_rad_s: f64 },
    Text(&'a [u8]),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Degrees {
    angle_deg: f64,
    speed_deg_s: f64,
}

/// Reject a stale sample before parsing. A rejected or missing sample grants
/// no new interval. Applying a numerical zero is a separate valid request.
pub fn decode(expected: Stamp, observed: Stamp, sample: Sample<'_>) -> Result<[f64; 2], String> {
    if observed != expected
        || observed.generation == 0 || observed.hinge == 0 || observed.origin == 0
        || observed.positive_axis != [0, 0, 1]
        || !observed.time_ns.is_multiple_of(PERIOD_NS)
    {
        return Err("Wrong hinge, generation, signed axis, origin or decision time".into());
    }
    let state = match sample {
        Sample::Joint { angle_rad, speed_rad_s } => [angle_rad, speed_rad_s],
        Sample::Text(bytes) => {
            if bytes.len() > 256 || bytes.iter().copied().find(|c| !c.is_ascii_whitespace()) != Some(b'{') {
                return Err("Expected a small JSON object with angle_deg and speed_deg_s".into());
            }
            let d: Degrees = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            [d.angle_deg.to_radians(), d.speed_deg_s.to_radians()]
        }
    };
    if !(-PI..=PI).contains(&state[0]) || !(-8.0..=8.0).contains(&state[1]) {
        return Err("Pendulum reading outside the declared physical domain".into());
    }
    Ok(state)
}

pub fn project(seed: u64, epochs: u32) -> Result<Project, String> {
    if !SEEDS.contains(&seed) || !(1..=20).contains(&epochs) {
        return Err("Choose settling seed 7, 17 or 27 and between 1 and 20 epochs".into());
    }
    let schema = Schema {
        identity: CONTRACT.into(),
        revision: 1,
        inputs: vec![
            Channel::real("angle_from_down", "rad", -PI, PI),
            Channel::real("speed_about_positive_z", "rad/s", -8., 8.),
        ],
        outputs: vec![Channel::real("hinge_torque", "N·m", -TORQUE, TORQUE)],
    };
    let binding = Binding::direct(&schema, PERIOD_NS);
    let mut p = Project::new(World::Selection(Snapshot {
        schema,
        values: vec![Some(10_f64.to_radians()), Some(-PI / 6.)],
    }))?;
    p.rebind(binding)?;
    p.assign(Config {
        seed,
        split_seed: VALIDATION,
        epochs,
        hidden: vec![16],
        batch: BATCH,
        ..Config::default()
    })?;
    Ok(p)
}

pub(crate) fn validate(p: &Project) -> Result<(), String> {
    let expected = project(p.config.seed, p.config.epochs)?;
    if p.config != expected.config
        || fingerprint(&p.problem, 1 << 20)? != fingerprint(&expected.problem, 1 << 20)?
        || !p.rows.is_empty()
        || !p.sources.is_empty()
    {
        return Err("Use the settling fixture with its original physical contract and optimizer".into());
    }
    Ok(())
}

fn features([q, w]: [f64; 2]) -> [f64; 3] {
    [q.sin(), q.cos(), w / 2.]
}

fn export(params: &[f64]) -> Result<Model, String> {
    let layout = Layout::new(3, 1, &[16])?;
    if params.len() != layout.size || !params.iter().all(|v| v.is_finite()) {
        return Err("Invalid settling weights".into());
    }
    Model::chain(vec![
        Model::rule("sin(x0), cos(x0), x1/2", 2, 3)?,
        layout.export(params, &Scaling::identity(3, 1))?,
        Model::rule("0.5*tanh(x0)", 1, 1)?,
    ])
}

/// Compare the deployment pipeline to the training kernel on fixed rows.
fn golden(model: &Model, params: &[f64]) -> Result<(), String> {
    let layout = Layout::new(3, 1, &[16])?;
    let mut buffers = Buffers::new(&layout);
    let mut deployed = model.prepare()?;
    for x in [[0., 0.], [10_f64.to_radians(), -PI / 6.], [-0.12, 0.72]] {
        let mut out = [0.];
        deployed.infer(&x, &mut out)?;
        buffers.accumulate_with(&layout, params, &features(x), |raw, gradient| {
            gradient[0] = 0.;
            if (out[0] / TORQUE - raw[0].tanh()).abs() > 1e-6 {
                return Err("Settling package differs from its training pipeline".into());
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Score {
    pub successes: u32,
    pub absolute_work_j: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    seed: u64,
    epochs: u32,
    epoch: u32,
    best_epoch: u32,
    best: Score,
    params: Vec<f64>,
    selected: Vec<f64>,
    optimizer: Adam,
    seal: Digest,
}

impl Checkpoint {
    fn digest(&self) -> Result<Digest, String> {
        fingerprint(
            &(CONTRACT, self.seed, self.epochs, self.epoch, self.best_epoch, self.best,
              &self.params, &self.selected, &self.optimizer),
            1 << 20,
        ).map(|v| v.0)
    }

    fn validate(&self, seed: u64, epochs: u32) -> Result<(), String> {
        let n = Layout::new(3, 1, &[16])?.size;
        if self.seed != seed || self.epochs != epochs
            || !(1..=epochs).contains(&self.epoch)
            || !(1..=self.epoch).contains(&self.best_epoch)
            || self.best.successes > 16
            || !self.best.absolute_work_j.is_finite() || self.best.absolute_work_j < 0.
            || self.params.len() != n || self.selected.len() != n
            || !self.params.iter().chain(&self.selected).all(|v| v.is_finite())
            || !self.optimizer.valid(n, u64::from(self.epoch) * (ROWS / BATCH) as u64)
            || self.digest()? != self.seal
        {
            return Err("Invalid settling optimizer or scenario revision".into());
        }
        Ok(())
    }

    pub(crate) fn verify(&self, project: &Project, epoch: u32) -> Result<(), String> {
        validate(project)?;
        self.validate(project.config.seed, project.config.epochs)?;
        if epoch != self.epoch || export(&self.selected)?.bytes()? != project.model()?.bytes()? {
            return Err("Saved settling weights differ from the selected checkpoint".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub seed: u64,
    pub epochs: u32,
    pub resume: Option<Checkpoint>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub model: Model,
    pub checkpoint: Checkpoint,
    pub epoch: u32,
    pub complete: bool,
    pub best_epoch: u32,
    pub validation: Score,
    pub best: Score,
    pub mean_squared_error: f64,
}

/// One dispatch is one bounded epoch. Interrupted work replays from the last
/// completed epoch, including its Adam moments and deterministic shuffle.
impl Request {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Report, String> {
        let Self { seed, epochs, resume } = self;
        let config = project(seed, epochs)?.config;
        let layout = Layout::new(3, 1, &config.hidden)?;
        let mut cp = if let Some(cp) = resume {
            cp.validate(seed, epochs)?;
            if cp.epoch >= epochs {
                return Err("The settling policy is frozen".into());
            }
            cp
        } else {
            let params = layout.initialize(None, &Scaling::identity(3, 1), seed)?;
            golden(&export(&params)?, &params)?;
            Checkpoint {
                seed, epochs, epoch: 0, best_epoch: 0, best: Score::default(),
                params, selected: vec![], optimizer: Adam::new(layout.size),
                seal: [0; 32],
            }
        };
        let mut rows = Vec::with_capacity(ROWS);
        let mut validation = Vec::with_capacity(16);
        // Reserve exams and shared validation states before drawing the seed's
        // training states. Reconstruct with constant memory per simulation.
        let mut seen = solver::reserved();
        for (root, count) in [(VALIDATION, 16_u64), (seed, 64_u64)] {
            for i in 0..count {
                let mut rng = Stream(root ^ (i << 32));
                let start = loop {
                    let candidate = [(rng.signed() * 15.).to_radians(), rng.signed() * 0.8];
                    if !seen.contains(&candidate) {
                        seen.push(candidate);
                        break candidate;
                    }
                };
                if root == VALIDATION {
                    validation.push(start);
                } else {
                    solver::demonstrate(start, &mut rows, &stop)?;
                }
            }
        }
        let mut indices: Vec<_> = (0..rows.len()).collect();
        let mut rng = Stream(seed ^ (u64::from(cp.epoch) << 32) ^ 0x5194_b4c7);
        for i in (1..indices.len()).rev() {
            indices.swap(i, (rng.next() % (i as u64 + 1)) as usize);
        }
        let mut loss = 0.;
        let mut buffers = Buffers::new(&layout);
        for batch in indices.chunks(BATCH) {
            if stop() {
                return Err("Settling fit cancelled at a batch boundary".into());
            }
            buffers.gradient.fill(0.);
            for &i in batch {
                let (x, target) = rows[i];
                buffers.accumulate_with(&layout, &cp.params, &x, |raw, gradient| {
                    let y = raw[0].tanh();
                    let residual = y - target;
                    loss += residual * residual;
                    gradient[0] = 2. * residual * (1. - y * y);
                    Ok(())
                })?;
            }
            cp.optimizer.apply(&mut cp.params, &buffers.gradient, batch.len(), config.learning_rate)?;
        }
        cp.epoch += 1;
        let candidate = export(&cp.params)?;
        let mut prepared = candidate.prepare()?;
        let mut score = Score::default();
        for start in validation {
            let trial = solver::validation(start, &mut prepared, &stop)?;
            score.successes += u32::from(trial.passed);
            score.absolute_work_j += trial.absolute_work_j;
        }
        if cp.best_epoch == 0 || score.successes > cp.best.successes
            || (score.successes == cp.best.successes && score.absolute_work_j < cp.best.absolute_work_j)
        {
            cp.best_epoch = cp.epoch;
            cp.best = score;
            cp.selected.clone_from(&cp.params);
        }
        cp.seal = cp.digest()?;
        let model = export(&cp.selected)?;
        golden(&model, &cp.selected)?;
        Ok(Report {
            model, epoch: cp.epoch, complete: cp.epoch == epochs,
            best_epoch: cp.best_epoch, validation: score, best: cp.best,
            mean_squared_error: loss / rows.len() as f64,
            checkpoint: cp,
        })
    }
}
