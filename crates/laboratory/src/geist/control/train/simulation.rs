//! A paired simultaneous-perturbation gradient estimate works for arbitrary
//! resettable simulators, including non-differentiable action decoders.
//! Candidates in one generation always face the same starting conditions.
use super::{Experiment, Job, Model, Split, State, Stream, Totals};

pub(super) struct Simulator<F>(pub F);

fn start(seed: u64, split: Split, epoch: usize, index: usize) -> u64 {
    // A bijection on distinct counters, so even a short run cannot accidentally
    // reuse one of the frozen validation, final or stress starts for training.
    let generation = if split == Split::Train {
        epoch as u64
    } else {
        0
    };
    let counter = (split as u64) << 48 | generation << 24 | index as u64;
    Stream(seed ^ counter).next()
}

fn direction(seed: u64, epoch: usize, pair: usize) -> impl Iterator<Item = f64> {
    let mut stream = Stream(seed ^ ((epoch as u64) << 32) ^ ((pair as u64) << 48));
    std::iter::repeat_with(move || if stream.next() & 1 == 1 { 1. } else { -1. })
}

impl<F> Experiment for Simulator<F>
where
    F: FnMut(&Model, u64, Split) -> Result<f64, String>,
{
    fn update(&mut self, job: &Job<'_>, state: &mut State) -> Result<bool, String> {
        if state.cursor == job.schedule.updates {
            return Ok(true);
        }
        let config = job.config;
        let epoch = state.epoch();
        let mut params = vec![0.; job.layout.size];
        while state.cursor < job.schedule.updates {
            let candidate = state.cursor / config.episodes;
            let first = state.cursor % config.episodes;
            let sign = if candidate.is_multiple_of(2) { 1. } else { -1. };
            let delta = direction(config.seed, epoch, candidate / 2);
            for ((dst, &param), d) in params.iter_mut().zip(&state.params).zip(delta) {
                *dst = param + sign * config.noise * d;
            }
            let perturbed = job.layout.export(&params, &job.scaling)?;
            for i in first..config.episodes {
                if (job.stop)() {
                    return Ok(false);
                }
                let seed = start(config.split_seed, Split::Train, epoch, i);
                let reward = match (self.0)(&perturbed, seed, Split::Train) {
                    Ok(value) => value,
                    Err(_) if (job.stop)() => return Ok(false),
                    Err(reason) => return Err(reason),
                };
                if i == 0 {
                    state.returns.push(0.);
                }
                state.returns[candidate] += reward / config.episodes as f64;
                if !state.returns[candidate].is_finite() {
                    return Err("Non-finite simulator return".into());
                }
                state.cursor += 1;
            }
        }
        // Regenerate each direction instead of retaining population × weights.
        // Adam minimizes, so the difference has the sign of negative reward.
        params.fill(0.);
        for (pair, rewards) in state.returns.chunks_exact(2).enumerate() {
            let slope = (rewards[1] - rewards[0]) / (2. * config.noise);
            for (g, d) in params.iter_mut().zip(direction(config.seed, epoch, pair)) {
                *g += slope * d;
            }
        }
        state.adam.apply(
            &mut state.params,
            &params,
            config.population / 2,
            config.learning_rate,
        )?;
        Ok(true)
    }

    fn measure(
        &mut self,
        job: &Job<'_>,
        model: &Model,
        split: Split,
        epoch: usize,
        totals: &mut Totals,
    ) -> Result<bool, String> {
        for i in totals.count..job.config.episodes {
            if (job.stop)() {
                return Ok(false);
            }
            let seed = start(job.config.split_seed, split, epoch, i);
            let reward = match (self.0)(model, seed, split) {
                Ok(value) => value,
                Err(_) if (job.stop)() => return Ok(false),
                Err(reason) => return Err(reason),
            };
            totals.add(seed, reward, false, true)?;
        }
        Ok(true)
    }
}
