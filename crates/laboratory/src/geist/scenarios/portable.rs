//! An experiment is data. Bind any number of role policies to disjoint
//! actuator grants and selected readings in a shared, independently updated
//! environment. Observers never receive the transition model or the scorer.
use crate::geist::{
    Digest,
    control::{
        Binding, Channel, Command, Controller, Decision, Deployment, Feature, Mode, Schema,
        model::{Model, Prepared},
        store::Snapshot,
        train::Example,
    },
    fingerprint,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Recorded human or external decisions are replayable without contacting
/// a provider or reusing a credential. Each entry lasts one interval.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Driver {
    Policy {
        model: Model,
        binding: Option<Binding>,
    },
    Recorded {
        source: Digest,
        commands: BTreeMap<u32, Vec<Command>>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub name: String,
    pub observe: Vec<String>,
    pub control: Vec<String>,
    pub driver: Driver,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub name: String,
    pub roles: Vec<Role>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disturbance {
    pub step: u32,
    pub reading: String,
    pub add: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Criterion {
    pub reading: String,
    pub unit: String,
    pub first: u32,
    pub last: u32,
    pub bounds: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Experiment {
    pub name: String,
    pub assumptions: String,
    pub start: Snapshot,
    pub ordinary: Vec<f64>,
    /// Maps [readings, command levels] into the next observation vector.
    pub transition: Model,
    pub period_ns: u64,
    pub steps: u32,
    pub withdrawal_at: Option<u32>,
    pub disturbances: Vec<Disturbance>,
    pub criteria: Vec<Criterion>,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Action {
    pub actor: String,
    pub decision: Decision,
    pub readings: Vec<f64>,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Frame {
    pub step: u32,
    pub at_ns: u64,
    pub before: Vec<f64>,
    pub actions: Vec<Action>,
    pub levels: Vec<f64>,
    pub after: Vec<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Verdict {
    pub criterion: Criterion,
    pub min: f64,
    pub max: f64,
    pub first_failure: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    pub withdrew_at: Option<u32>,
    pub verdicts: Vec<Verdict>,
    pub frames: Vec<Frame>,
    /// Absolute actuation integrated separately in each channel's own unit.
    pub intervention: Vec<f64>,
    pub feasible: bool,
}

impl Branch {
    /// Actual transitions, including saturation and persistence of a hold.
    /// Every episode stays together when allocating train and validation sets.
    pub fn transitions(&self, episode: u64) -> Vec<Example> {
        self.frames
            .iter()
            .map(|frame| {
                let mut input = frame.before.clone();
                input.extend_from_slice(&frame.levels);
                Example {
                    episode,
                    input,
                    target: frame.after.clone(),
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub source: Digest,
    pub assumptions: String,
    pub ordinary: Branch,
    pub comparisons: Vec<Branch>,
}

struct Ports {
    schema: Schema,
    input: Vec<usize>,
    output: Vec<usize>,
    readings: Vec<f64>,
    active: Vec<Command>,
}
impl Feature for Ports {
    fn schema(&self) -> Result<Schema, String> {
        Ok(self.schema.clone())
    }
    fn identity(&self) -> Option<&str> {
        Some(&self.schema.identity)
    }
    fn stamp(&self) -> Option<u64> {
        Some(self.schema.revision)
    }
    fn read(&self, index: usize) -> Option<f64> {
        self.readings.get(index).copied()
    }
    fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        if commands.windows(2).any(|w| w[0].port >= w[1].port)
            || commands.iter().any(|c| {
                self.schema
                    .outputs
                    .get(c.port)
                    .is_none_or(|p| !p.accepts(c.value))
            })
        {
            return Err("invalid scenario action or unavailable control".into());
        }
        self.active.clear();
        self.active.extend_from_slice(commands);
        Ok(())
    }
    fn release(&mut self) -> Result<(), String> {
        self.active.clear();
        Ok(())
    }
}

struct Actor<'a> {
    role: &'a Role,
    ports: Ports,
    controller: Option<Controller>,
}

fn resolve(names: &[String], channels: &[Channel]) -> Result<Vec<usize>, String> {
    names
        .iter()
        .map(|name| {
            channels
                .iter()
                .position(|p| &p.name == name)
                .ok_or_else(|| format!("unavailable scenario channel {name}"))
        })
        .collect()
}

impl Role {
    fn project(&self, owner: &Schema) -> Result<Ports, String> {
        let input = resolve(&self.observe, &owner.inputs)?;
        let output = resolve(&self.control, &owner.outputs)?;
        let schema = Schema {
            identity: format!("{}/{}", owner.identity, self.name),
            revision: owner.revision,
            inputs: input.iter().map(|&i| owner.inputs[i].clone()).collect(),
            outputs: output.iter().map(|&i| owner.outputs[i].clone()).collect(),
        };
        schema.validate()?;
        Ok(Ports {
            schema,
            readings: vec![0.; input.len()],
            input,
            output,
            active: vec![],
        })
    }

    /// The same policy, mapping and owner schema are available for training
    /// or installation. Current grants are checked again by the target host.
    pub fn schema(&self, owner: &Schema) -> Result<Schema, String> {
        Ok(self.project(owner)?.schema)
    }

    pub fn deployment(&self, owner: &Schema, period_ns: u64) -> Result<Deployment, String> {
        let schema = self.schema(owner)?;
        let Driver::Policy { model, binding } = &self.driver else {
            return Err("a recording is not a trained policy".into());
        };
        let binding = binding
            .clone()
            .unwrap_or_else(|| Binding::direct(&schema, period_ns));
        let deployment = Deployment {
            model: model.clone(),
            schema,
            binding,
        };
        deployment.validate()?;
        Ok(deployment)
    }
}

impl<'a> Actor<'a> {
    fn new(experiment: &Experiment, role: &'a Role) -> Result<Self, String> {
        let schema = &experiment.start.schema;
        let ports = role.project(schema)?;
        let controller = match &role.driver {
            Driver::Policy { model, binding } => {
                let mapping = binding
                    .clone()
                    .unwrap_or_else(|| Binding::direct(&ports.schema, experiment.period_ns));
                if !mapping.period_ns.is_multiple_of(experiment.period_ns)
                    || !mapping.hold_ns.is_multiple_of(experiment.period_ns)
                {
                    return Err(
                        "policy due time and lease must align with the scenario clock".into(),
                    );
                }
                Some(Controller::attach(
                    &ports.schema,
                    &mapping,
                    model,
                    &ports,
                    Mode::Live,
                )?)
            }
            Driver::Recorded { source, commands } => {
                if *source == [0; 32] || commands.keys().any(|&k| k >= experiment.steps) {
                    return Err("missing demonstration provenance or out-of-window action".into());
                }
                None
            }
        };
        Ok(Self {
            role,
            ports,
            controller,
        })
    }

    fn decide(
        &mut self,
        step: u32,
        now: u64,
        state: &[f64],
        levels: &mut [f64],
    ) -> Result<Action, String> {
        for (v, &i) in self.ports.readings.iter_mut().zip(&self.ports.input) {
            *v = state[i];
        }
        let decision = match (&mut self.controller, &self.role.driver) {
            (Some(c), _) => c.tick(&mut self.ports, now)?,
            (None, Driver::Recorded { commands, .. }) => {
                self.ports.release()?;
                if let Some(values) = commands.get(&step) {
                    self.ports.apply(values)?;
                    Decision::Applied
                } else {
                    Decision::Pass
                }
            }
            _ => return Err("role binding changed".into()),
        };
        for c in &self.ports.active {
            levels[self.ports.output[c.port]] = c.value;
        }
        Ok(Action {
            actor: self.role.name.clone(),
            decision,
            readings: self.ports.readings.clone(),
            commands: self.ports.active.clone(),
        })
    }

    fn release(&mut self) -> Result<(), String> {
        if let Some(c) = &mut self.controller {
            c.release(&mut self.ports)
        } else {
            self.ports.release()
        }
    }
}

fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.contains(char::is_control)
}

impl Experiment {
    pub fn validate(&self) -> Result<(), String> {
        self.start.validate()?;
        let schema = &self.start.schema;
        let n = schema.inputs.len();
        let m = schema.outputs.len();
        if !valid_text(&self.name)
            || self.assumptions.trim().is_empty()
            || self.assumptions.len() > 2048
            || !(1..=256).contains(&n)
            || !(1..=256).contains(&m)
            || self.start.values.iter().any(Option::is_none)
            || self.ordinary.len() != m
            || schema
                .outputs
                .iter()
                .zip(&self.ordinary)
                .any(|(p, &v)| !p.accepts(v))
            || self.transition.shape()? != (n + m, n)
            || self
                .transition
                .period_ns()?
                .is_some_and(|p| p != self.period_ns)
            || !(1..=86_400_000_000_000).contains(&self.period_ns)
            || !(1..=10_000).contains(&self.steps)
            || self.withdrawal_at.is_some_and(|s| s >= self.steps)
            || self.disturbances.len() > 4096
            || !(1..=128).contains(&self.criteria.len())
            || !(1..=32).contains(&self.variants.len())
        {
            return Err("invalid scenario clock, transition shape or experiment budget".into());
        }
        let mut names = BTreeSet::new();
        let mut frame_cost = 2 * n + m + 32;
        for variant in &self.variants {
            if !valid_text(&variant.name)
                || !names.insert(&variant.name)
                || !(1..=64).contains(&variant.roles.len())
            {
                return Err("invalid or duplicate policy variant".into());
            }
            let mut actors = BTreeSet::new();
            let mut grants = BTreeSet::new();
            frame_cost += 2 * n + m + 32;
            for role in &variant.roles {
                if !valid_text(&role.name)
                    || !actors.insert(&role.name)
                    || role.control.iter().any(|k| !grants.insert(k))
                {
                    return Err("duplicate role or ambiguous actuator priority".into());
                }
                role.project(schema)?;
                frame_cost += role.observe.len() + role.control.len() * 4 + 32;
            }
        }
        let episodes = if self.withdrawal_at.is_some() { 2 } else { 1 };
        if frame_cost
            .saturating_mul(self.steps as usize)
            .saturating_mul(episodes)
            > 512_000
        {
            return Err("reduce role count or recorded horizon".into());
        }
        for x in &self.criteria {
            let p = schema
                .inputs
                .iter()
                .find(|p| p.name == x.reading)
                .ok_or("unknown criterion")?;
            if p.unit != x.unit
                || x.first == 0
                || x.first > x.last
                || x.last > self.steps
                || !x.bounds.iter().all(|x| x.is_finite())
                || x.bounds[0] > x.bounds[1]
            {
                return Err("invalid evaluator window, units or bounds".into());
            }
        }
        for d in &self.disturbances {
            if d.step >= self.steps
                || !d.add.is_finite()
                || !schema.inputs.iter().any(|p| p.name == d.reading)
            {
                return Err("invalid external event".into());
            }
        }
        Ok(())
    }

    fn events(&self) -> Result<BTreeMap<u32, Vec<(usize, f64)>>, String> {
        let mut changes = BTreeMap::<u32, Vec<(usize, f64)>>::new();
        for d in &self.disturbances {
            let i = self
                .start
                .schema
                .inputs
                .iter()
                .position(|p| p.name == d.reading)
                .ok_or("missing event target")?;
            changes.entry(d.step).or_default().push((i, d.add));
        }
        Ok(changes)
    }
}

/// Score a complete recorded trace independently of its controller. A
/// terminal success cannot conceal an earlier violation or a missing frame.
/// Replay only the applied levels and owner dynamics. Policy claims and
/// displayed values do not establish causality.
pub fn score(e: &Experiment, frames: &[Frame]) -> Result<Vec<Verdict>, String> {
    e.validate()?;
    let schema = &e.start.schema;
    if frames.len() != e.steps as usize {
        return Err("incomplete trajectory".into());
    }
    let mut system = e.transition.prepare()?;
    let mut state: Vec<f64> = e.start.values.iter().flatten().copied().collect();
    let mut inputs = Vec::with_capacity(schema.inputs.len() + schema.outputs.len());
    let changes = e.events()?;
    for (i, f) in frames.iter().enumerate() {
        if f.step != i as u32
            || f.at_ns != i as u64 * e.period_ns
            || f.before.len() != schema.inputs.len()
            || f.after.len() != schema.inputs.len()
            || f.levels.len() != schema.outputs.len()
            || f.after
                .iter()
                .zip(&schema.inputs)
                .any(|(&v, p)| !p.accepts(v))
            || f.before
                .iter()
                .zip(&schema.inputs)
                .any(|(&v, p)| !p.accepts(v))
            || f.levels
                .iter()
                .zip(&schema.outputs)
                .any(|(&v, p)| !p.accepts(v))
        {
            return Err("invalid timestamp, sample or applied action".into());
        }
        if let Some(events) = changes.get(&f.step) {
            for &(i, delta) in events {
                state[i] += delta;
                if !schema.inputs[i].accepts(state[i]) {
                    return Err("event exceeds the reading domain".into());
                }
            }
        }
        if f.before != state {
            return Err("unexplained change between samples".into());
        }
        inputs.clear();
        inputs.extend_from_slice(&state);
        inputs.extend_from_slice(&f.levels);
        system.infer(&inputs, &mut state)?;
        if f.after != state {
            return Err("frame inconsistent with applied commands".into());
        }
    }
    verdicts(e, frames)
}

fn verdicts(e: &Experiment, frames: &[Frame]) -> Result<Vec<Verdict>, String> {
    let schema = &e.start.schema;
    e.criteria
        .iter()
        .map(|c| {
            let i = schema
                .inputs
                .iter()
                .position(|p| p.name == c.reading)
                .ok_or("missing reading")?;
            let mut v = Verdict {
                criterion: c.clone(),
                min: f64::INFINITY,
                max: f64::NEG_INFINITY,
                first_failure: None,
            };
            for f in &frames[c.first as usize - 1..c.last as usize] {
                let sample = f.after[i];
                v.min = v.min.min(sample);
                v.max = v.max.max(sample);
                if sample < c.bounds[0] || sample > c.bounds[1] {
                    v.first_failure.get_or_insert(f.step + 1);
                }
            }
            Ok(v)
        })
        .collect()
}

fn episode(
    e: &Experiment,
    dynamics: &Prepared,
    variant: Option<&Variant>,
    withdraw: Option<u32>,
    stop: &dyn Fn() -> bool,
) -> Result<Branch, String> {
    let schema = &e.start.schema;
    let mut system = dynamics.fork();
    let mut actors = variant
        .into_iter()
        .flat_map(|v| &v.roles)
        .map(|r| Actor::new(e, r))
        .collect::<Result<Vec<_>, _>>()?;
    actors.sort_by(|a, b| a.role.name.cmp(&b.role.name));
    let mut state: Vec<f64> = e.start.values.iter().flatten().copied().collect();
    let mut inputs = Vec::with_capacity(schema.inputs.len() + schema.outputs.len());
    let mut frames = Vec::with_capacity(e.steps as usize);
    let mut intervention = vec![0.; e.ordinary.len()];
    let changes = e.events()?;
    for step in 0..e.steps {
        if stop() {
            return Err("scenario cancelled".into());
        }
        if Some(step) == withdraw {
            for actor in &mut actors {
                actor.release()?;
            }
            actors.clear();
        }
        if let Some(values) = changes.get(&step) {
            for &(i, delta) in values {
                state[i] += delta;
                if !schema.inputs[i].accepts(state[i]) {
                    return Err("event exceeded the owner's range".into());
                }
            }
        }
        let at_ns = u64::from(step) * e.period_ns;
        let mut levels = e.ordinary.clone();
        let mut actions = Vec::with_capacity(actors.len());
        for actor in &mut actors {
            actions.push(actor.decide(step, at_ns, &state, &mut levels)?);
        }
        for (i, &level) in levels.iter().enumerate() {
            intervention[i] += (level - e.ordinary[i]).abs() * (e.period_ns as f64 * 1e-9);
            if !intervention[i].is_finite() {
                return Err("intervention overflow".into());
            }
        }
        inputs.clear();
        inputs.extend_from_slice(&state);
        inputs.extend_from_slice(&levels);
        let before = state.clone();
        system.infer(&inputs, &mut state)?;
        if state
            .iter()
            .zip(&schema.inputs)
            .any(|(&x, p)| !p.accepts(x))
        {
            return Err("transition exceeds the validated data domain".into());
        }
        frames.push(Frame {
            step,
            at_ns,
            before,
            actions,
            levels,
            after: state.clone(),
        });
    }
    for actor in &mut actors {
        actor.release()?;
    }
    // Every transition above was computed and range checked by the owner.
    // Imported traces go through score(), including an independent replay.
    let verdicts = verdicts(e, &frames)?;
    let feasible = verdicts.iter().all(|v| v.first_failure.is_none());
    Ok(Branch {
        name: variant.map_or("Ordinary", |v| v.name.as_str()).into(),
        withdrew_at: withdraw,
        verdicts,
        frames,
        intervention,
        feasible,
    })
}

pub fn run(experiment: &Experiment, stop: impl Fn() -> bool) -> Result<Report, String> {
    let source = fingerprint(experiment, 16 << 20)?.0;
    experiment.validate()?;
    let dynamics = experiment.transition.prepare()?;
    let ordinary = episode(experiment, &dynamics, None, None, &stop)?;
    let mut comparisons = Vec::new();
    for v in &experiment.variants {
        comparisons.push(episode(experiment, &dynamics, Some(v), None, &stop)?);
        if let Some(t) = experiment.withdrawal_at {
            comparisons.push(episode(experiment, &dynamics, Some(v), Some(t), &stop)?);
        }
    }
    let report = Report {
        source,
        assumptions: experiment.assumptions.clone(),
        ordinary,
        comparisons,
    };
    fingerprint(&report, 16 << 20)?;
    Ok(report)
}

type ChannelData = (String, String, f64, f64, f64);

/// Compact authoring format. Files can be copied, renamed and edited without
/// adding a dispatcher entry. These are reduced-order experiments. Each
/// describes its assumptions, and has no reference answer or scene identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub name: String,
    pub assumptions: String,
    pub readings: Vec<ChannelData>,
    pub actions: Vec<ChannelData>,
    pub dynamics: String,
    pub step_ms: u64,
    pub horizon: u32,
    pub release: Option<u32>,
    pub events: Vec<(u32, String, f64)>,
    pub targets: Vec<(String, u32, u32, [f64; 2])>,
    pub variants: BTreeMap<String, Vec<Rule>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub actor: String,
    pub read: Vec<String>,
    pub change: Vec<String>,
    pub text: String,
    #[serde(default)]
    pub gate: bool,
}

impl Drawing {
    pub fn resolve(self) -> Result<Experiment, String> {
        if self.assumptions.trim().is_empty() || self.assumptions.len() > 2048 {
            return Err("declare the model assumptions".into());
        }
        let channel = |(name, unit, lo, hi, _): &ChannelData| Channel::real(name, unit, *lo, *hi);
        let schema = Schema {
            identity: self.name.clone(),
            revision: 1,
            inputs: self.readings.iter().map(channel).collect(),
            outputs: self.actions.iter().map(channel).collect(),
        };
        let period_ns = self
            .step_ms
            .checked_mul(1_000_000)
            .ok_or("clock overflow")?;
        let mut variants = Vec::new();
        for (name, rules) in self.variants {
            let mut roles = Vec::new();
            for r in rules {
                let outputs = r.change.len() + usize::from(r.gate);
                let model = Model::rule(&r.text, r.read.len(), outputs)?;
                let mut role = Role {
                    name: r.actor,
                    observe: r.read,
                    control: r.change,
                    driver: Driver::Policy {
                        model,
                        binding: None,
                    },
                };
                if r.gate {
                    let mut b = Binding::direct(&role.project(&schema)?.schema, period_ns);
                    b.gate = Some(b.outputs);
                    b.outputs += 1;
                    if let Driver::Policy { binding, .. } = &mut role.driver {
                        *binding = Some(b);
                    }
                }
                roles.push(role);
            }
            variants.push(Variant { name, roles });
        }
        let mut criteria = Vec::new();
        for (reading, first, last, bounds) in self.targets {
            let unit = schema
                .inputs
                .iter()
                .find(|p| p.name == reading)
                .ok_or("unavailable criterion")?
                .unit
                .clone();
            criteria.push(Criterion {
                reading,
                unit,
                first,
                last,
                bounds,
            });
        }
        let transition = Model::rule(
            &self.dynamics,
            schema.inputs.len() + schema.outputs.len(),
            schema.inputs.len(),
        )?;
        let value = Experiment {
            name: self.name,
            assumptions: self.assumptions,
            period_ns,
            steps: self.horizon,
            withdrawal_at: self.release,
            transition,
            variants,
            criteria,
            start: Snapshot {
                schema,
                values: self.readings.iter().map(|r| Some(r.4)).collect(),
            },
            ordinary: self.actions.iter().map(|a| a.4).collect(),
            disturbances: self
                .events
                .into_iter()
                .map(|(step, reading, add)| Disturbance { step, reading, add })
                .collect(),
        };
        value.validate()?;
        Ok(value)
    }
}

pub fn drawings() -> Result<Vec<Drawing>, String> {
    serde_json::from_str(include_str!("drawings.json")).map_err(|e| e.to_string())
}

impl Experiment {
    pub fn example() -> Self {
        drawings()
            .expect("valid scenario catalog")
            .into_iter()
            .next()
            .expect("nonempty catalog")
            .resolve()
            .expect("valid initial scenario")
    }
}

/// A named, bounded correspondence. Names on the destination may differ,
/// but order still follows the source model's coordinates. This is a
/// private transfer trial and carries no installed identity or live lease.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub source: Experiment,
    pub variant: String,
    pub role: String,
    pub destination: Experiment,
    pub destination_variant: String,
    pub destination_role: String,
    pub observe: Vec<String>,
    pub control: Vec<String>,
    /// A changed assumption must be acknowledged by its exact new text.
    pub accepted_assumptions: Option<String>,
}

impl Transfer {
    pub fn bind(self) -> Result<Experiment, String> {
        self.source.validate()?;
        self.destination.validate()?;
        if self.source.period_ns != self.destination.period_ns {
            return Err("Transfer requires identical decision periods".into());
        }
        if self.source.assumptions != self.destination.assumptions
            && self.accepted_assumptions.as_deref() != Some(self.destination.assumptions.as_str())
        {
            return Err("Review and accept the new operating assumptions before transferring".into());
        }
        let src = self.source.variants.iter().find(|v| v.name == self.variant)
            .and_then(|v| v.roles.iter().find(|r| r.name == self.role))
            .ok_or("Missing original role")?;
        let deployment = src.deployment(&self.source.start.schema, self.source.period_ns)?;
        let mut dst = self.destination;
        let variant = dst.variants.iter_mut().find(|v| v.name == self.destination_variant)
            .ok_or("Missing destination variant")?;
        let prior = variant.roles.iter_mut().find(|r| r.name == self.destination_role)
            .ok_or("Missing destination role")?;
        if self.observe.iter().any(|n| !prior.observe.contains(n))
            || self.control.iter().any(|n| !prior.control.contains(n))
        {
            return Err("Transfer would extend the destination's role grant".into());
        }
        let proposed = Role {
            name: prior.name.clone(),
            observe: self.observe,
            control: self.control,
            driver: Driver::Policy {
                model: deployment.model,
                binding: Some(deployment.binding),
            },
        };
        let offer = proposed.schema(&dst.start.schema)?;
        let pins = &deployment.schema;
        if offer.inputs.len() != pins.inputs.len() || offer.outputs.len() != pins.outputs.len()
            || offer.inputs.iter().zip(&pins.inputs).any(|(new, old)| {
                new.kind != old.kind || new.unit != old.unit || new.min < old.min || new.max > old.max
            })
            || offer.outputs.iter().zip(&pins.outputs).any(|(new, old)| {
                new.kind != old.kind || new.unit != old.unit
            })
        {
            return Err("Changed dimensions, units, kinds or operating range require a new mapping".into());
        }
        proposed.deployment(&dst.start.schema, dst.period_ns)?;
        *prior = proposed;
        dst.validate()?;
        Ok(dst)
    }
}

#[cfg(test)]
mod tests;
