//! Action-aligned transition datasets and finite, reversible horizon searches.
//! All action fields in the model coordinates are *effective* levels. Proposed
//! writes, receipt IDs and provenance are private evidence, never training
//! substitutes for what the owner measured after arbitration.
use super::{
    Binding, Channel, Digest, Observation, Schema, Sense,
    model::Model,
    project::Project,
    store::Snapshot,
    train::{Config, Example, Loss, Split},
    trial::World,
};
use crate::geist::fingerprint;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod evaluate;
pub mod journal;
mod linear;
mod measure;
mod planning;
mod reference;
pub use evaluate::{Errors, Horizon};
pub use measure::Capture;
pub use planning::{Candidate, Goal, Plan, Preview, Ranking, Score, Step, Verified};
pub use reference::Reference;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Applied,
    Held,
    Refused,
    Passive,
    Released,
    Manual,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub episode: u64,
    pub generation: Digest,
    pub before_id: Digest,
    pub after_id: Digest,
    pub at_ns: u64,
    pub duration_ns: u64,
    pub uncertainty_ns: u64,
    pub before: Vec<f64>,
    pub after: Vec<f64>,
    pub proposed: Option<Vec<f64>>,
    pub applied: Vec<f64>,
    pub events: Vec<f64>,
    pub source: Source,
    pub receipts: Vec<Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dataset {
    pub schema: Schema,
    /// Observation indices the simulator explicitly holds throughout one
    /// trial. A constant training sample alone never grants this property.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariant_inputs: Vec<usize>,
    pub event_channels: Vec<Channel>,
    /// None adds a final model coordinate for elapsed seconds.
    pub period_ns: Option<u64>,
    pub ordinary: Vec<f64>,
    pub rows: Vec<Transition>,
}

/// The extra *live* inputs after state and applied actions. No private
/// trajectory, example reading or optimizer state belongs in a model card.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub generation: Digest,
    pub events: Vec<Channel>,
    pub period_ns: Option<u64>,
}

fn accepts(channels: &[Channel], values: &[f64]) -> bool {
    channels.len() == values.len() && channels.iter().zip(values).all(|(c, &v)| c.accepts(v))
}

impl Dataset {
    fn native_invariants(owner: &World) -> &'static [usize] {
        match owner {
            World::Hinge { .. } => &[2, 3], // target and wind
            World::Hover { .. } => &[2],    // target
            _ => &[],
        }
    }

    fn check_invariants(&self) -> Result<(), String> {
        if self.invariant_inputs.is_empty() {
            return Ok(());
        }
        // Changes to mass or damping give a distinct revision but preserve
        // the typed roles. Generation checks still apply independently.
        for owner in [World::default(), World::hover()] {
            if self.invariant_inputs != Self::native_invariants(&owner) {
                continue;
            }
            let native = owner.snapshot()?.schema;
            if self.schema.identity == native.identity
                && self.schema.inputs == native.inputs
                && self.schema.outputs == native.outputs
                && self.event_channels.is_empty()
                && self.period_ns.is_some()
            {
                return Ok(());
            }
        }
        Err("The owner does not declare these invariant forecast inputs".into())
    }

    /// Use the same executable transition for evaluation, planning, private
    /// policy training and export. Preserve the original model and checkpoint.
    /// Only the current input supplies fixed channels, never a future label.
    pub(super) fn transition_model(&self, model: Model) -> Result<Model, String> {
        if self.invariant_inputs.is_empty() {
            return Ok(model);
        }
        let n = self.schema.inputs.len();
        let fixed = self.invariant_inputs.len();
        let read = self.invariant_inputs.iter()
            .map(|i| format!("x{i}")).collect::<Vec<_>>().join(",");
        let merge = (0..n).map(|i| {
            let source = self.invariant_inputs.iter().position(|&p| p == i).map_or(i, |j| n + j);
            format!("x{source}")
        }).collect::<Vec<_>>().join(",");
        let carry = Model::rule(&read, self.width(), fixed)?;
        Model::chain(vec![
            Model::parallel(vec![model, carry])?,
            Model::rule(&merge, n + fixed, n)?,
        ])
    }

    pub fn interface(&self) -> Result<Interface,String> {
        self.validate()?;
        Ok(Interface {
            generation:self.schema.digest()?,
            events:self.event_channels.clone(),
            period_ns:self.period_ns,
        })
    }

    fn width(&self) -> usize {
        self.schema.inputs.len()
            + self.schema.outputs.len()
            + self.event_channels.len()
            + usize::from(self.period_ns.is_none())
    }

    fn check_action(&self, action: &[f64], events: &[f64], duration_ns: u64) -> Result<(), String> {
        if duration_ns == 0
            || duration_ns > 86_400_000_000_000
            || self.period_ns.is_some_and(|t| t != duration_ns)
            || !accepts(&self.schema.outputs, action)
            || !accepts(&self.event_channels, events)
        {
            return Err("Action, duration or event differs from the measured contract".into());
        }
        Ok(())
    }

    fn append(&self, input: &mut Vec<f64>, action: &[f64], events: &[f64], duration_ns: u64) {
        input.extend_from_slice(action);
        input.extend_from_slice(events);
        if self.period_ns.is_none() {
            input.push(duration_ns as f64 * 1e-9);
        }
    }

    fn contract(&self) -> Result<(), String> {
        self.schema.validate()?;
        self.check_invariants()?;
        Schema {
            identity: "events".into(),
            revision: 1,
            inputs: self.event_channels.clone(),
            outputs: vec![],
        }
        .validate()?;
        if self.schema.inputs.is_empty()
            || self.width() > 4096
            || !accepts(&self.schema.outputs, &self.ordinary)
            || self.rows.len() > 262_144
            || self.rows.len().saturating_mul(self.width()) > 4 << 20
        {
            return Err("Invalid dynamics width, ordinary levels or transition count".into());
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        self.contract()?;
        if self.rows.is_empty() {
            return Err("Supply measured transition episodes".into());
        }
        let generation = self.schema.digest()?;
        let mut seen = BTreeSet::new();
        let mut previous: BTreeMap<u64, &Transition> = BTreeMap::new();
        for row in &self.rows {
            self.check_action(&row.applied, &row.events, row.duration_ns)?;
            let prior = previous.insert(row.episode, row);
            let continuous = if let Some(last) = prior {
                row.before_id == last.after_id
                    && row.before == last.after
                    && last.at_ns.checked_add(last.duration_ns) == Some(row.at_ns)
            } else {
                seen.insert(row.before_id)
            };
            if !continuous
                || !seen.insert(row.after_id)
                || row.before_id == [0; 32]
                || row.after_id == [0; 32]
                || row.generation != generation
                || row.at_ns.checked_add(row.duration_ns).is_none()
                || row.uncertainty_ns > row.duration_ns / 2
                || !accepts(&self.schema.inputs, &row.before)
                || !accepts(&self.schema.inputs, &row.after)
                || !self.invariant_inputs.is_empty() && (row.source == Source::Manual
                    || self.invariant_inputs.iter().any(|&i| row.before[i] != row.after[i]))
                || row.proposed.as_ref().is_some_and(|v| {
                    v.len() != self.schema.outputs.len() || v.iter().any(|x| !x.is_finite())
                })
                || row.receipts.is_empty()
                || row.receipts.len() > 64
                || row.receipts.contains(&[0; 32])
                || (row.source == Source::Refused && row.proposed.is_none())
            {
                return Err(format!(
                    "Discontinuous, unproven or stale transition in episode {} at {} ns",
                    row.episode, row.at_ns
                ));
            }
        }
        fingerprint(self, 96 << 20)?;
        Ok(())
    }

    pub fn examples(&self) -> Result<Vec<Example>, String> {
        self.validate()?;
        Ok(self
            .rows
            .iter()
            .map(|row| {
                let mut input = Vec::with_capacity(self.width());
                input.extend_from_slice(&row.before);
                self.append(&mut input, &row.applied, &row.events, row.duration_ns);
                Example {
                    episode: row.episode,
                    input,
                    target: row.after.clone(),
                }
            })
            .collect())
    }

    /// Fix a simulation clock and a known external scenario without exposing
    /// future measurements to the policy. Irregular log intervals become an
    /// explicit model coordinate. Never impute event values from an exam.
    pub fn scenario(
        &self,
        transition: Model,
        partitions: &BTreeMap<u64, Split>,
        events: &[f64],
        period_ns: u64,
    ) -> Result<Model, String> {
        self.validate()?;
        self.check_action(&self.ordinary, events, period_ns)?;
        if transition.shape()? != (self.width(), self.schema.inputs.len())
            || transition.period_ns()?.is_some_and(|p| p != period_ns)
        {
            return Err("Transition shape or clock changed".into());
        }
        let n = self.schema.inputs.len() + self.schema.outputs.len();
        let transition = self.transition_model(transition)?;
        if self.width() == n {
            return Ok(transition);
        }
        let mut values = vec![];
        self.append(&mut values, &[], events, period_ns);
        let mut bounds = vec![(f64::INFINITY, f64::NEG_INFINITY); values.len()];
        let mut reading = Vec::with_capacity(values.len());
        for row in &self.rows {
            if partitions.get(&row.episode) == Some(&Split::Train) {
                reading.clear();
                self.append(&mut reading, &[], &row.events, row.duration_ns);
                for ((lo, hi), &x) in bounds.iter_mut().zip(&reading) {
                    *lo = lo.min(x);
                    *hi = hi.max(x);
                }
            }
        }
        if bounds
            .iter()
            .zip(&values)
            .any(|(&(a, b), &x)| !(a..=b).contains(&x))
        {
            return Err(
                "This clock or external scenario falls outside the training observations".into(),
            );
        }
        let source = (0..n)
            .map(|i| format!("x{i}"))
            .chain(values.iter().map(|x| format!("{x:e}")))
            .collect::<Vec<_>>()
            .join(",");
        Model::prepend_projection(Model::rule(&source, n, self.width())?, transition)
    }

    /// The predictor emits the next observation only. Its binding has zero
    /// write routes and cannot be used to send a command to the owner.
    pub fn project(&self, mut config: Config) -> Result<Project, String> {
        let examples = self.examples()?;
        let first = &self.rows[0];
        let start = Snapshot {
            schema: self.schema.clone(),
            values: first.before.iter().copied().map(Some).collect(),
        };
        let mut project = Project::new(World::Selection(start))?;
        let mut senses: Vec<_> = (0..self.schema.inputs.len()).map(Sense::port).collect();
        let mut extra = vec![];
        self.append(&mut extra, &self.ordinary, &first.events, first.duration_ns);
        senses.extend(extra.into_iter().map(|x| Sense {
            source: Observation::Constant(x),
            ..Sense::port(0)
        }));
        project.rebind(Binding {
            senses,
            outputs: self.schema.inputs.len(),
            actions: vec![],
            gate: None,
            period_ns: first.duration_ns,
            hold_ns: first.duration_ns,
        })?;
        project.set_rows(examples)?;
        config.loss = Loss::Mse;
        config.masks.clear();
        project.assign(config)?;
        Ok(project)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub port: usize,
    pub threshold: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub data: Dataset,
    pub model: Model,
    pub config: Config,
    pub horizon: usize,
    pub event: Option<Event>,
    pub plan: Option<Plan>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub source: Digest,
    pub model: Digest,
    pub generation: Digest,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariant_inputs: Vec<usize>,
    pub horizons: Vec<Horizon>,
    pub ranking: Option<Ranking>,
}

impl Request {
    pub fn run(mut self, stop: impl Fn() -> bool) -> Result<Report, String> {
        let examples = self.data.examples()?;
        self.config.validate()?;
        let partitions = self.config.partitions(&examples)?;
        drop(examples);
        let n = self.data.schema.inputs.len();
        if !(1..=1024).contains(&self.horizon)
            || n * self.horizon > 32_768
            || self.event.as_ref().is_some_and(|e| {
                e.port >= n || !self.data.schema.inputs[e.port].accepts(e.threshold)
            })
        {
            return Err("Invalid prediction horizon, event channel or threshold".into());
        }
        self.model.verify_import()?;
        self.model = self.data.transition_model(self.model)?;
        let mut machine = self.model.prepare()?;
        if machine.shape() != (self.data.width(), n)
            || machine
                .requirements()
                .period_ns
                .is_some_and(|t| Some(t) != self.data.period_ns)
        {
            return Err("Prediction model does not share the measurement schema and clock".into());
        }
        let mut episodes: BTreeMap<u64, Vec<&Transition>> = BTreeMap::new();
        let mut domain = vec![(f64::INFINITY, f64::NEG_INFINITY); self.data.width()];
        let mut input = Vec::with_capacity(self.data.width());
        let mut held = 0;
        for row in &self.data.rows {
            if partitions[&row.episode] == Split::Train {
                input.clear();
                input.extend_from_slice(&row.before);
                self.data
                    .append(&mut input, &row.applied, &row.events, row.duration_ns);
                for (range, &x) in domain.iter_mut().zip(&input) {
                    range.0 = range.0.min(x);
                    range.1 = range.1.max(x);
                }
            } else {
                episodes.entry(row.episode).or_default().push(row);
                held += 1_usize;
            }
        }
        if episodes.is_empty() {
            return Err("Reserve independent episodes for the prediction report".into());
        }
        let planned = self
            .plan
            .as_ref()
            .map_or(0, |p| p.candidates.len().saturating_mul(self.horizon));
        let count = held.saturating_mul(self.horizon).saturating_add(planned);
        if count.saturating_mul(n) > 8 << 20
            || (count as u64).saturating_mul(machine.requirements().work as u64) > 32_000_000_000
        {
            return Err("Shorten horizon or reduce trials to fit the forecasting budget".into());
        }
        let horizons = evaluate::measure(&self, &mut machine, episodes, &partitions, &stop)?;
        let ranking = self
            .plan
            .as_ref()
            .map(|plan| plan.rank(&self.data, &horizons, &domain, &mut machine, &stop))
            .transpose()?;
        Ok(Report {
            source: fingerprint(&self.data, 96 << 20)?.0,
            model: fingerprint(&self.model, 32 << 20)?.0,
            generation: self.data.schema.digest()?,
            invariant_inputs: self.data.invariant_inputs,
            horizons,
            ranking,
        })
    }
}

#[cfg(test)]
mod tests;
