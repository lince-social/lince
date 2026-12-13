//! Rebind an editable experiment to a particular design. A predicted
//! observation can inform the scorer but never becomes a measured height,
//! stock balance or edit. Only explicitly granted actor commands can be kept.
use super::{Digest, Field, Geometry, World, digest};
use crate::geist::{
    control::{Command, Feature},
    scenarios::portable,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SiteProgram {
    Drawing(portable::Drawing),
    Experiment(portable::Experiment),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteExperiment {
    pub program: SiteProgram,
    /// Bind by reading name regardless of channel order. Unbound readings
    /// remain authored environmental state in the experiment.
    pub fields: Vec<Field>,
    /// For each writable field, the experiment's absolute action channel.
    /// A command with no entry remains private to the simulated environment.
    #[serde(default)]
    pub controls: BTreeMap<String, String>,
    pub select: Option<Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteChoice {
    pub branch: usize,
    pub choice: Digest,
    pub edit: Geometry,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteComparison {
    pub source: Digest,
    pub report: portable::Report,
    pub offers: Vec<SiteChoice>,
    pub installed: Option<Digest>,
    pub changed: Vec<u64>,
}

impl World {
    pub(super) fn compare_site(
        &mut self,
        trial: SiteExperiment,
        stop: &dyn Fn() -> bool,
    ) -> Result<SiteComparison, String> {
        let mut e = match trial.program {
            SiteProgram::Drawing(d) => d.resolve()?,
            SiteProgram::Experiment(e) => e,
        };
        e.start.validate()?;
        let surface = self.feature(&trial.fields)?;
        let schema = surface.schema()?;
        let owner = &e.start.schema;
        for (i, port) in schema.inputs.iter().enumerate() {
            let k = owner
                .inputs
                .iter()
                .position(|p| p.name == port.name)
                .ok_or_else(|| format!("missing reading {}", port.name))?;
            let value = surface.read(i).ok_or("unknown selected reading")?;
            let expected = &owner.inputs[k];
            if port.unit != expected.unit || port.kind != expected.kind || !expected.accepts(value)
            {
                return Err(format!(
                    "incompatible units, kind or range for {}",
                    port.name
                ));
            }
            e.start.values[k] = Some(value);
        }
        if schema.outputs.len() != trial.controls.len() {
            return Err("pair each write grant with exactly one action".into());
        }
        let mut writes = BTreeMap::new();
        for (k, grant) in schema.outputs.iter().enumerate() {
            let name = trial
                .controls
                .get(&grant.name)
                .ok_or("missing action mapping")?;
            let action = owner
                .outputs
                .iter()
                .find(|p| p.name == *name)
                .ok_or("unknown action")?;
            if action.unit != grant.unit
                || action.kind != grant.kind
                || !grant.accepts(action.min)
                || !grant.accepts(action.max)
                || writes.insert(name.as_str(), k).is_some()
            {
                return Err(format!("incompatible or repeated design action {name}"));
            }
        }
        let report = portable::run(&e, stop)?;
        let source = digest(self)?;
        let binding = digest(&(source, &trial.fields, &trial.controls, report.source))?;
        let mut offers = vec![];
        for (branch, result) in report.comparisons.iter().enumerate() {
            if !result.feasible || writes.is_empty() {
                continue;
            }
            let variant = e
                .variants
                .iter()
                .find(|v| v.name == result.name)
                .ok_or("missing branch definition")?;
            // The solver orders actions by actor name, independently of
            // declaration order. Resolve role-local ports once per branch.
            let roles: BTreeMap<_, _> = variant
                .roles
                .iter()
                .map(|role| {
                    let ports = role
                        .control
                        .iter()
                        .map(|name| writes.get(name.as_str()).copied())
                        .collect::<Vec<_>>();
                    (role.name.as_str(), ports)
                })
                .collect();
            let mut commands = Vec::new();
            let mut scenario = surface.clone();
            for frame in &result.frames {
                if stop() {
                    return Err("scenario replay cancelled".into());
                }
                commands.clear();
                for actor in &frame.actions {
                    let ports = roles.get(actor.actor.as_str()).ok_or("unknown actor")?;
                    for c in &actor.commands {
                        if let Some(port) = *ports.get(c.port).ok_or("unknown actor action")? {
                            commands.push(Command {
                                port,
                                value: c.value,
                            });
                        }
                    }
                }
                commands.sort_by_key(|c| c.port);
                scenario.apply(&commands)?;
            }
            scenario.release()?;
            if let Some(edit) = scenario.review_pinned(self, source)? {
                let choice = digest(&(binding, branch, &edit))?;
                offers.push(SiteChoice {
                    branch,
                    choice,
                    edit,
                });
            }
        }
        let changed = if let Some(choice) = trial.select {
            let offer = offers
                .iter()
                .find(|o| o.choice == choice)
                .ok_or("unavailable or stale site comparison")?;
            self.edit(offer.edit.clone(), None)?
        } else {
            vec![]
        };
        Ok(SiteComparison {
            source,
            report,
            offers,
            installed: trial.select,
            changed,
        })
    }
}
