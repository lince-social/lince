//! A native simulator can teach a predictor before any policy exists.
//! The forecast worker accepts the very same Dataset as owner or log imports.
use super::{Dataset, Digest, Model, Source, Split, Transition, World, fingerprint};
use crate::geist::control::{
    Controller, Decision, Feature, Mode,
    trial::{Problem, Simulation},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub problem: Problem,
    /// None leaves the ordinary owner behavior in effect.
    pub teacher: Option<Model>,
    pub episodes: u32,
    pub seed: u64,
}

fn reading(task: Digest, episode: u64, at: u64, values: &[f64]) -> Digest {
    let mut hash = blake3::Hasher::new();
    hash.update(&task);
    hash.update(&episode.to_le_bytes());
    hash.update(&at.to_le_bytes());
    for v in values {
        hash.update(&v.to_bits().to_le_bytes());
    }
    *hash.finalize().as_bytes()
}

impl Capture {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Dataset, String> {
        let p = &self.problem;
        if !matches!(
            p.world,
            World::Hinge { .. } | World::Hover { .. } | World::Physical(_)
        ) {
            return Err("Use independent owner measurements for this selection. A learned prediction cannot validate itself".into());
        }
        p.charge(self.episodes.into())?;
        let count = u64::from(self.episodes) * u64::from(p.goal.horizon);
        if count > 65_536 {
            return Err("Select up to 65536 transitions per capture".into());
        }
        let task = fingerprint(&("geist/native-measure/1", p, &self.teacher), 96 << 20)?.0;
        let mut sim = Simulation::new(p, None)?;
        let schema = sim.schema()?;
        let width = schema.inputs.len() + schema.outputs.len();
        if width > 4096 || count.saturating_mul(width as u64) > 4 << 20 {
            return Err("Choose fewer observations or shorter measurement episodes".into());
        }
        let generation = schema.digest()?;
        let mut controller = if let Some(model) = &self.teacher {
            model.verify_import()?;
            if count.saturating_mul(model.prepare()?.requirements().work as u64) > 32_000_000_000 {
                return Err("Teacher exceeds the capture work budget".into());
            }
            Some(Controller::attach(
                &schema,
                &p.binding,
                model,
                &sim,
                Mode::Live,
            )?)
        } else {
            None
        };
        let ordinary = sim.levels().to_vec();
        let mut rows = Vec::with_capacity(count as usize);
        let duration_ns = p.binding.period_ns;
        for i in 0..self.episodes {
            let episode = self.seed.checked_add(i.into()).ok_or("Episode overflow")?;
            let hash = crate::geist::digest(&episode.to_le_bytes());
            let random = u64::from_le_bytes(hash[..8].try_into().map_err(|_| "Invalid seed")?);
            sim.restart(&p.goal, Some((random, Split::Train)))?;
            if let Some(c) = &mut controller {
                c.reset_trial();
            }
            let mut before_id = reading(task, episode, 0, sim.state());
            let mut leased_until = 0;
            for _ in 0..p.goal.horizon {
                if stop() {
                    return Err("Transition capture cancelled".into());
                }
                let at_ns = sim.now();
                let before = sim.state().to_vec();
                let mut proposed = None;
                let decision = if let Some(c) = &mut controller {
                    c.tick(&mut sim, at_ns)?
                } else {
                    Decision::Pass
                };
                let source = match decision {
                    Decision::Applied => {
                        leased_until = at_ns
                            .checked_add(p.binding.hold_ns)
                            .ok_or("Lease overflow")?;
                        if let Some(c) = &controller {
                            let mut attempt = ordinary.clone();
                            for route in &p.binding.actions {
                                attempt[route.port] = route.proposal(c.output());
                            }
                            proposed = Some(attempt);
                        }
                        Source::Applied
                    }
                    Decision::Expired => {
                        leased_until = 0;
                        Source::Released
                    }
                    Decision::Pass | Decision::Waiting if at_ns < leased_until => Source::Held,
                    Decision::Pass | Decision::Waiting if leased_until != 0 => {
                        // The router expires an old hold before a same-time
                        // decision. A new Pass must retain that release edge.
                        leased_until = 0;
                        Source::Released
                    }
                    _ => Source::Passive,
                };
                sim.advance_until(&stop)?;
                // Held impulses, scope changes and per-body effort bounds
                // only become effective while integrating the interval.
                let applied = sim.levels().to_vec();
                let after_id = reading(task, episode, sim.now(), sim.state());
                let receipt = fingerprint(
                    &(before_id, after_id, decision, source, &applied, &proposed),
                    1 << 20,
                )?
                .0;
                rows.push(Transition {
                    episode,
                    generation,
                    before_id,
                    after_id,
                    at_ns,
                    duration_ns,
                    uncertainty_ns: 0,
                    before,
                    after: sim.state().to_vec(),
                    proposed,
                    applied,
                    events: vec![],
                    source,
                    receipts: vec![receipt],
                });
                before_id = after_id;
            }
            if let Some(c) = &mut controller {
                c.release(&mut sim)?;
            }
        }
        let data = Dataset {
            schema,
            invariant_inputs: Dataset::native_invariants(&p.world).to_vec(),
            event_channels: vec![],
            period_ns: Some(duration_ns),
            ordinary,
            rows,
        };
        data.validate()?;
        Ok(data)
    }
}
