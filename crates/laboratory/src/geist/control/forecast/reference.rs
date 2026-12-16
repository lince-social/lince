//! Exhaustive and ranked searches use the same private physical integrator.
//! A learned transition must not serve as proof of its own forecast.
use super::{Dataset, Digest, Plan, Preview, Ranking, Step, Verified};
use crate::geist::{
    control::{
        Binding, Command, Feature,
        trial::{self, Objective, Problem, Simulation, World},
    },
    fingerprint,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub problem: Problem,
    pub plan: Plan,
    pub ranking: Option<Ranking>,
    pub trials: usize,
}

struct Branch<'a> {
    snapshot: Simulation,
    binding: &'a Binding,
    goal: &'a Objective,
    version: (Digest, Digest),
    stop: &'a dyn Fn() -> bool,
}

impl Reference {
    pub fn start_id(problem: &Problem) -> Result<Digest, String> {
        Ok(fingerprint(&problem.world, 64 << 20)?.0)
    }

    pub fn run(self, stop: impl Fn() -> bool) -> Result<Verified, String> {
        if !matches!(
            self.problem.world,
            World::Hinge { .. } | World::Hover { .. } | World::Physical(_)
        ) {
            return Err("Use independent owner dynamics to verify this forecast".into());
        }
        if self
            .plan
            .candidates
            .first()
            .is_none_or(|c| c.steps.len() != self.problem.goal.horizon as usize)
        {
            return Err("The owner and plan must share a horizon".into());
        }
        self.problem.charge(self.trials as u64)?;
        let snapshot = Simulation::new(&self.problem, None)?;
        if snapshot.state() != self.plan.start {
            return Err("Reference start differs from forecast".into());
        }
        let data = Dataset {
            schema: snapshot.schema()?,
            invariant_inputs: Dataset::native_invariants(&self.problem.world).to_vec(),
            ordinary: snapshot.levels().to_vec(),
            event_channels: vec![],
            period_ns: Some(self.problem.binding.period_ns),
            rows: vec![],
        };
        let mut branch = Branch {
            snapshot,
            binding: &self.problem.binding,
            goal: &self.problem.goal,
            version: (data.schema.digest()?, Self::start_id(&self.problem)?),
            stop: &stop,
        };
        self.plan.verify(
            &data,
            self.ranking.as_ref(),
            self.trials,
            &mut branch,
            &stop,
        )
    }
}

impl Preview for Branch<'_> {
    fn root(&self) -> Result<(Digest, Digest), String> {
        Ok(self.version)
    }

    fn trial(&mut self, steps: &[Step]) -> Result<Vec<Vec<f64>>, String> {
        let mut sim = self.snapshot.clone();
        let mut states = Vec::with_capacity(steps.len());
        let mut commands = Vec::with_capacity(self.binding.actions.len());
        for (index, step) in steps.iter().enumerate() {
            if (self.stop)() {
                return Err("Reference trial cancelled".into());
            }
            commands.clear();
            for (port, &value) in step.action.iter().enumerate() {
                if value == self.snapshot.levels()[port] {
                    continue;
                }
                let route = self
                    .binding
                    .actions
                    .iter()
                    .find(|r| r.port == port)
                    .ok_or("Unbound action in private trial")?;
                if !(route.min..=route.max).contains(&value) {
                    return Err("Planned action exceeds its binding".into());
                }
                commands.push(Command { port, value });
            }
            sim.apply(&commands)?;
            if sim.levels() != step.action {
                return Err("Owner changed the planned action".into());
            }
            sim.advance_until(self.stop)?;
            if sim
                .levels()
                .iter()
                .zip(&step.action)
                .any(|(actual, expected)| (actual - expected).abs() > 1e-12 * (1. + expected.abs()))
            {
                return Err("Effective action changed during the reference interval".into());
            }
            if trial::penalty(&mut sim, self.goal, index + 1 == steps.len())?.1 {
                return Err(format!("Owner objective refused step {}", index + 1));
            }
            states.push(sim.state().to_vec());
        }
        Ok(states)
    }
}
