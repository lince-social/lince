//! Fit action-conditioned dynamics in a frozen representation, and a separate
//! readout in physical coordinates. Validation and exam episodes are never used
//! to fit either network. A latent score alone cannot authorize an action.
use super::{Config, Digest, Example, Layout, Loss, Model, Split, fingerprint, fit};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub encoder: Model,
    pub rows: Vec<Example>,
    pub config: Config,
    pub resume: Option<Checkpoint>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    task: Digest,
    model: Digest,
    dynamics: super::Checkpoint,
    readout: super::Checkpoint,
    seal: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub model: Model,
    pub checkpoint: Checkpoint,
    pub epoch: u32,
    pub complete: bool,
    pub training_std: Vec<f64>,
    pub steps: u64,
    pub latent_validation: Option<f64>,
    pub readout_validation: Option<f64>,
    pub latent_test: Option<f64>,
    pub readout_test: Option<f64>,
}

/// Freeze the online encoder from a trained native Geist model. This
/// preserves its actual affine weights and tanh. It never converts a
/// representation directly into an action.
pub fn encoder<const O: usize, const L: usize, const A: usize>(
    world: &::geist::WorldModel<O, L, A>,
) -> Result<Model, String> {
    let (matrix, bias) = world.encoder_parameters();
    let affine = Model::dense(
        vec![O, L],
        vec![matrix.iter().flatten().copied().map(f64::from).collect()],
        vec![bias.iter().copied().map(f64::from).collect()],
    )?;
    let nonlinearity = (0..L)
        .map(|i| format!("tanh(x{i})"))
        .collect::<Vec<_>>()
        .join(",");
    Model::chain(vec![affine, Model::rule(&nonlinearity, L, L)?])
}

struct Projection {
    states: usize,
    inputs: usize,
    latent: usize,
    cost: u64,
    task: Digest,
}

impl Projection {
    fn new(encoder: &Model, rows: &[Example], config: &Config) -> Result<Self, String> {
        config.validate_examples(rows)?;
        let states = rows[0].target.len();
        let inputs = rows[0].input.len();
        let prepared = encoder.prepare()?;
        let (n, latent) = prepared.shape();
        if config.loss != Loss::Mse
            || n != states
            || n > inputs
            || prepared.requirements().registers != 0
            || prepared.requirements().period_ns.is_some()
            || latent + inputs - n > 4096
            || rows.len().saturating_mul(3 * latent + inputs) > 8 << 20
        {
            return Err(
                "Latent dynamics need a stateless state encoder, aligned transitions and MSE"
                    .into(),
            );
        }
        let dynamics = Layout::new(latent + inputs - n, latent, &config.hidden)?;
        let readout = Layout::new(latent, states, &config.hidden)?;
        let operations = prepared.requirements().work * 2 + (dynamics.size + readout.size) * 8;
        let cost = (rows.len() as u64).saturating_mul(operations as u64);
        if cost > 32_000_000_000 || dynamics.size + readout.size > 524_288 {
            return Err("Reduce the number of transitions, hidden layers or latent width".into());
        }
        let task = fingerprint(&("geist/latent/1", encoder, rows, config), 128 << 20)?.0;
        Ok(Self {
            states,
            inputs,
            latent,
            cost,
            task,
        })
    }

    fn compose(&self, encoder: Model, dynamics: Model, readout: Model) -> Result<Model, String> {
        let stages = if self.inputs == self.states {
            vec![encoder, dynamics, readout]
        } else {
            // Project only the observation columns into the frozen encoder.
            // Keep the applied action, events and elapsed time unchanged.
            let select = |range: std::ops::Range<usize>| {
                let n = range.len();
                let source = range.map(|i| format!("x{i}")).collect::<Vec<_>>().join(",");
                Model::rule(&source, self.inputs, n)
            };
            let combined = Model::prepend_projection(select(0..self.states)?, encoder)?;
            let features = Model::parallel(vec![combined, select(self.states..self.inputs)?])?;
            vec![features, dynamics, readout]
        };
        Model::chain(stages)
    }
}

impl Checkpoint {
    fn signature(&self) -> Result<Digest, String> {
        fingerprint(
            &(self.task, self.model, &self.dynamics, &self.readout),
            128 << 20,
        )
        .map(|p| p.0)
    }
    fn check(&self, task: Digest) -> Result<(), String> {
        if self.task != task
            || self.signature()? != self.seal
            || self.dynamics.epochs() != self.readout.epochs()
        {
            return Err("Latent dynamics, readout or feature coordinates changed".into());
        }
        Ok(())
    }

    pub fn verify(
        &self,
        encoder: &Model,
        rows: &[Example],
        config: &Config,
        model: &Model,
        epoch: u32,
    ) -> Result<(), String> {
        self.check(Projection::new(encoder, rows, config)?.task)?;
        if epoch != self.dynamics.epochs() || fingerprint(model, 32 << 20)?.0 != self.model {
            return Err("The saved decoder does not match the selected model".into());
        }
        Ok(())
    }
}

pub fn cost(encoder: &Model, rows: &[Example], config: &Config) -> Result<u64, String> {
    Ok(Projection::new(encoder, rows, config)?.cost)
}

impl Request {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Report, String> {
        let plan = Projection::new(&self.encoder, &self.rows, &self.config)?;
        if let Some(cp) = &self.resume {
            cp.check(plan.task)?;
        }
        let splits = self.config.partitions(&self.rows)?;
        self.encoder.verify_import()?;
        let mut encoder = self.encoder.prepare()?;
        let mut train = Vec::with_capacity(self.rows.len());
        let mut decode = Vec::with_capacity(self.rows.len());
        let mut mean = vec![0_f64; plan.latent];
        let mut variance = vec![0_f64; plan.latent];
        let mut count = 0_f64;
        for row in &self.rows {
            if stop() {
                return Err("Latent encoding cancelled".into());
            }
            let (state, applied) = row.input.split_at(plan.states);
            let mut input = vec![0.; plan.latent];
            let mut target = vec![0.; plan.latent];
            encoder.infer(state, &mut input)?;
            encoder.infer(&row.target, &mut target)?;
            if splits[&row.episode] == Split::Train {
                count += 1.;
                for ((m, s), &v) in mean.iter_mut().zip(&mut variance).zip(&target) {
                    let delta = v - *m;
                    *m += delta / count;
                    *s += delta * (v - *m);
                }
            }
            input.extend_from_slice(applied);
            decode.push(Example {
                episode: row.episode,
                input: target.clone(),
                target: row.target.clone(),
            });
            train.push(Example {
                episode: row.episode,
                input,
                target,
            });
        }
        let training_std = variance
            .into_iter()
            .map(|v| (v / count).max(0.).sqrt())
            .collect::<Vec<_>>();
        if count < 2.
            || training_std.iter().any(|v| !v.is_finite())
            || training_std.iter().all(|&v| v < 1e-12)
        {
            return Err("Encoder collapsed on the training episodes".into());
        }
        let dynamics = fit(
            &train,
            &self.config,
            None,
            self.resume.as_ref().map(|c| &c.dynamics),
            1,
            &stop,
        )?;
        let mut readout_config = self.config.clone();
        readout_config.seed ^= 0xa7ef_9102;
        let readout = fit(
            &decode,
            &readout_config,
            None,
            self.resume.as_ref().map(|c| &c.readout),
            1,
            &stop,
        )?;
        if stop()
            || dynamics.stopped
            || readout.stopped
            || dynamics.epochs != readout.epochs
            || dynamics.complete != readout.complete
        {
            return Err("Incomplete latent training generation".into());
        }
        let model = plan.compose(self.encoder, dynamics.model, readout.model)?;
        let mut checkpoint = Checkpoint {
            task: plan.task,
            model: fingerprint(&model, 32 << 20)?.0,
            dynamics: dynamics.checkpoint,
            readout: readout.checkpoint,
            seal: [0; 32],
        };
        checkpoint.seal = checkpoint.signature()?;
        Ok(Report {
            model,
            checkpoint,
            epoch: dynamics.epochs,
            complete: dynamics.complete,
            training_std,
            steps: dynamics.steps + readout.steps,
            latent_validation: dynamics.has_validation.then_some(dynamics.validation),
            readout_validation: readout.has_validation.then_some(readout.validation),
            latent_test: dynamics.test,
            readout_test: readout.test,
        })
    }
}
