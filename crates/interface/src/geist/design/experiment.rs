//! Edit a simulation, collect complete training episodes and compare an
//! artifact in the same private environment. The owner never infers with a
//! submitted model. Every episode runs in a registered Laboratory worker.
use super::*;
use lince_laboratory::geist::{
    control::{Channel, Decode, Schema, train::Example},
    scenarios::portable::{self, Drawing, Driver, Experiment, Report},
};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Course {
    cases: Vec<Drawing>,
    role: Option<String>,
    variant: Option<String>,
    model: Option<String>,
    gated: Option<bool>,
    #[serde(default)]
    collect: bool,
}

struct Dataset {
    snapshot: Snapshot,
    period_ns: u64,
    rows: Vec<Example>,
}

impl Dataset {
    fn from_report(
        e: &Experiment,
        report: &Report,
        episode: u64,
        teacher: Option<(&str, &str)>,
    ) -> Result<Self, String> {
        let (inputs, outputs, rows, identity) = if let Some((variant, actor)) = teacher {
            let role = e
                .variants
                .iter()
                .find(|v| v.name == variant)
                .and_then(|v| v.roles.iter().find(|r| r.name == actor))
                .ok_or("Choose a teacher and one of its roles")?;
            let run = report
                .comparisons
                .iter()
                .find(|b| b.name == variant && b.withdrew_at.is_none())
                .ok_or("Missing selected episode")?;
            let mut schema = role.schema(&e.start.schema)?;
            let mut rows = Vec::with_capacity(run.frames.len());
            for frame in &run.frames {
                let a = frame
                    .actions
                    .iter()
                    .find(|a| a.actor == actor)
                    .ok_or("Missing actor")?;
                // A negative gate relinquishes a lease. It must stay
                // distinguishable from actively commanding zero.
                let active = !a.commands.is_empty();
                if active && a.commands.len() != schema.outputs.len() {
                    return Err("Choose a role which controls its selected outputs together".into());
                }
                let mut target = if active {
                    a.commands.iter().map(|c| c.value).collect::<Vec<_>>()
                } else {
                    schema
                        .outputs
                        .iter()
                        .map(|c| 0_f64.clamp(c.min, c.max))
                        .collect()
                };
                target.push(if active { 1. } else { -1. });
                rows.push(Example {
                    episode,
                    input: a.readings.clone(),
                    target,
                });
            }
            schema
                .outputs
                .push(Channel::real("command gate", "1", -1., 1.));
            (schema.inputs, schema.outputs, rows, schema.identity)
        } else {
            let mut inputs = e.start.schema.inputs.clone();
            for a in &mut inputs {
                a.name = format!("reading/{}", a.name);
            }
            for mut a in e.start.schema.outputs.clone() {
                a.name = format!("applied/{}", a.name);
                inputs.push(a);
            }
            let mut rows = report.ordinary.transitions(episode);
            for run in &report.comparisons {
                // Counterfactuals share the same episode as the unmodified
                // trajectory. A training split must keep them together.
                rows.extend(run.transitions(episode));
            }
            (
                inputs,
                e.start.schema.inputs.clone(),
                rows,
                format!("{}/dynamics", e.start.schema.identity),
            )
        };
        let values = rows
            .first()
            .ok_or("Empty training run")?
            .input
            .iter()
            .copied()
            .map(Some)
            .collect();
        let snapshot = Snapshot {
            schema: Schema {
                identity,
                revision: e.start.schema.revision,
                inputs,
                outputs,
            },
            values,
        };
        snapshot.validate()?;
        Ok(Self {
            snapshot,
            period_ns: e.period_ns,
            rows,
        })
    }

    fn extend(&mut self, other: Self) -> Result<(), String> {
        if self.period_ns != other.period_ns || self.snapshot.schema != other.snapshot.schema {
            return Err(
                "Use the same task, period and role channels across training episodes".into(),
            );
        }
        self.rows.extend(other.rows);
        Ok(())
    }
}

/// Compare against a copy of the selected policy group. Other actor grants,
/// observation order and dynamics stay fixed.
fn install(
    e: &mut Experiment,
    who: Option<(&str, &str)>,
    model: &Model,
    gated: bool,
) -> Result<(), String> {
    if let Some((variant, actor)) = who {
        let mut chosen = e
            .variants
            .iter()
            .find(|v| v.name == variant)
            .cloned()
            .ok_or("Unknown policy group")?;
        let role = chosen
            .roles
            .iter_mut()
            .find(|r| r.name == actor)
            .ok_or("Unknown actor")?;
        let schema = role.schema(&e.start.schema)?;
        let mut binding = Binding::direct(&schema, e.period_ns);
        for port in &mut binding.actions {
            port.decode = Decode::Clamp;
        }
        if gated {
            binding.gate = Some(binding.outputs);
            binding.outputs += 1;
        }
        role.driver = Driver::Policy {
            model: model.clone(),
            binding: Some(binding),
        };
        chosen.name = format!("Candidate · {variant}");
        e.variants.push(chosen);
    } else {
        e.transition = model.clone();
    }
    Ok(())
}

fn run(e: Experiment, launcher: &Launcher, cancel: &Cancel) -> Result<Report, String> {
    let input = Request::new(
        project::World::empty("private experiment", "channel units", 1),
        vec![Operation::Compare(Box::new(e))],
    );
    let reply = project::run(launcher, &input, cancel)?;
    let Some(project::Outcome::Compared(report)) =
        reply.receipts.into_iter().next().map(|r| r.outcome)
    else {
        return Err("Missing experiment result".into());
    };
    Ok(report)
}

fn summary(report: &Report) -> Value {
    let row = |v: &portable::Branch| {
        json!({"variant":v.name,"withdrawal":v.withdrew_at,"feasible":v.feasible,
        "intervention":v.intervention,"criteria":v.verdicts})
    };
    json!({"source":report.source,"assumptions":report.assumptions,"ordinary":row(&report.ordinary),
        "comparisons":report.comparisons.iter().map(row).collect::<Vec<_>>()})
}

impl Course {
    pub(super) fn run(self, root: &Path, cancel: &Cancel) -> Result<Value, String> {
        if self.cases.is_empty() || self.cases.len() > 32 || self.collect && self.model.is_some() {
            return Err("Supply one to 32 cases. Collect training data and evaluate the candidate separately.".into());
        }
        let who = match (self.variant.as_deref(), self.role.as_deref()) {
            (Some(v), Some(a)) => Some((v, a)),
            (None, None) => None,
            _ => {
                return Err(
                    "Select both a variant and a role, or leave both empty for dynamics".into(),
                );
            }
        };
        let model = self
            .model
            .as_deref()
            .map(|id| open_model(root, id))
            .transpose()?;
        let scratch = tempfile::tempdir().map_err(error)?;
        let launcher = Launcher::this_program(scratch.path()).map_err(error)?;
        let mut data: Option<Dataset> = None;
        let mut seen = BTreeSet::new();
        let mut answers = Vec::new();
        let mut budget = 3usize << 20;
        for (index, case) in self.cases.into_iter().enumerate() {
            if cancel.is_cancelled() {
                return Err("Experiment cancelled".into());
            }
            let mut e = case.resolve()?;
            let mut reference = None;
            if let Some(m) = &model {
                if who.is_none() {
                    reference = Some(summary(&run(e.clone(), &launcher, cancel)?));
                }
                install(&mut e, who, m, self.gated.unwrap_or(true))?;
            }
            let report = run(e.clone(), &launcher, cancel)?;
            let answer = json!({"case":e.name,"result":summary(&report),"reference":reference});
            budget = budget
                .checked_sub(serde_json::to_vec(&answer).map_err(error)?.len())
                .ok_or("Reduce the number of cases")?;
            answers.push(answer);
            if self.collect {
                // A renamed or repeated teacher cannot turn the same
                // environment into an independent validation episode.
                if !seen.insert(digest(&(
                    &e.start,
                    &e.ordinary,
                    &e.transition,
                    &e.disturbances,
                    e.period_ns,
                ))?) {
                    return Err(
                        "Each episode needs distinct initial conditions, dynamics or events".into(),
                    );
                }
                let next = Dataset::from_report(&e, &report, index as u64 + 1, who)?;
                budget = budget
                    .checked_sub(serde_json::to_vec(&next.rows).map_err(error)?.len())
                    .ok_or("Reduce the training horizon")?;
                match &mut data {
                    Some(rows) => rows.extend(next)?,
                    None => data = Some(next),
                }
            }
        }
        let training =
            data.map(|d| json!({"snapshot":d.snapshot,"period_ns":d.period_ns,"rows":d.rows}));
        Ok(json!({"experiments":answers,"training":training}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learned_gate_and_counterfactual_episode_ids_survive_the_training_bridge() {
        let mut e = Experiment::example();
        let report = portable::run(&e, || false).unwrap();
        let who = Some(("Pump now", "pump"));
        let examples = Dataset::from_report(&e, &report, 5, who).unwrap();
        assert_eq!(examples.rows[0].target, [2., 1.]);
        assert_eq!(examples.rows[1].target, [0., -1.]);
        let transitions = Dataset::from_report(&e, &report, 5, None).unwrap();
        assert!(
            transitions
                .rows
                .iter()
                .all(|r| r.episode == 5 && r.input.len() == 2 && r.target.len() == 1)
        );
        let model = Model::rule("0, -1", 1, 2).unwrap();
        install(&mut e, who, &model, true).unwrap();
        let replay = portable::run(&e, || false).unwrap();
        let test = replay
            .comparisons
            .iter()
            .find(|v| v.name == "Candidate · Pump now")
            .unwrap();
        assert_eq!(test.intervention, [0.]);
    }
}
