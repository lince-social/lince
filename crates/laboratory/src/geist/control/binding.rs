use super::{
    Channel, Command, Digest, Feature, Kind, Schema, fingerprint,
    model::{Model, Prepared},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Observation {
    Port(usize),
    /// Missing readings are never silently zero filled.
    Optional {
        port: usize,
        fallback: f64,
    },
    Available(usize),
    Constant(f64),
    Seconds,
}

/// Compact rejection reason for a shared decision. A bad reading must
/// release just the affected writer without allocating a diagnostic string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationFault {
    Width,
    Removed(usize),
    Missing(usize),
    Invalid(usize),
    Transform(usize),
}

impl ObservationFault {
    fn describe(self, schema: &Schema) -> String {
        match self {
            Self::Width => "Observation width changed".into(),
            Self::Removed(_) => "Observation is no longer offered".into(),
            Self::Missing(p) => format!("Missing observation {}", schema.inputs[p].name),
            Self::Invalid(p) => format!("Invalid reading for {}", schema.inputs[p].name),
            Self::Transform(_) => "Invalid observation transform".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sense {
    pub source: Observation,
    pub scale: f64,
    pub offset: f64,
    /// Wrap after conversion, around zero. For example clockwise degrees
    /// from the top use -180/pi, 180, Some(360).
    pub wrap: Option<f64>,
}
impl Sense {
    pub fn port(port: usize) -> Self {
        Self {
            source: Observation::Port(port),
            scale: 1.,
            offset: 0.,
            wrap: None,
        }
    }
    fn convert(&self, raw: f64) -> Option<f64> {
        let x = raw * self.scale + self.offset;
        let x = if let Some(period) = self.wrap {
            (x + period * 0.5).rem_euclid(period) - period * 0.5
        } else {
            x
        };
        x.is_finite().then_some(x)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Decode {
    Exact,
    Clamp,
    Round,
    Threshold(f64),
    ArgMax(usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub output: usize,
    pub port: usize,
    pub scale: f64,
    pub offset: f64,
    pub min: f64,
    pub max: f64,
    pub decode: Decode,
}
impl Route {
    pub fn direct(output: usize, port: usize, ch: &Channel) -> Self {
        Self {
            output,
            port,
            scale: 1.,
            offset: 0.,
            min: ch.min,
            max: ch.max,
            decode: Decode::Exact,
        }
    }
    /// Map a validated output vector into the owner's units before applying
    /// channel bounds. Keep this common to execution and training receipts.
    pub(super) fn proposal(&self, y: &[f64]) -> f64 {
        let mut x = y[self.output];
        if let Decode::ArgMax(n) = self.decode {
            let group = &y[self.output..self.output + n];
            let mut best = 0;
            for i in 1..n {
                if group[i] > group[best] {
                    best = i;
                }
            }
            x = best as f64;
        }
        x * self.scale + self.offset
    }
    fn decode(&self, ch: &Channel, y: &[f64]) -> Result<Command, String> {
        let x = self.proposal(y);
        if !x.is_finite() {
            return Err(format!("Nonfinite output for {}", ch.name));
        }
        let value = match self.decode {
            Decode::Threshold(t) => {
                if x >= t {
                    1.
                } else {
                    0.
                }
            }
            Decode::Clamp => x.clamp(self.min, self.max),
            Decode::Round => x.round().clamp(self.min, self.max),
            _ => x,
        };
        if value < self.min || value > self.max || !ch.accepts(value) {
            return Err(format!(
                "{} refused {value} {}. Allowed {} to {}",
                ch.name, ch.unit, self.min, self.max
            ));
        }
        Ok(Command {
            port: self.port,
            value,
        })
    }
}

/// Model inputs, model output interpretation and finite leases are explicit.
/// All indices refer to the immutable schema pinned in the deployment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub senses: Vec<Sense>,
    pub outputs: usize,
    pub actions: Vec<Route>,
    /// Optional extra model output. Positive applies, zero passes and negative releases.
    pub gate: Option<usize>,
    pub period_ns: u64,
    pub hold_ns: u64,
}

impl Binding {
    pub fn direct(schema: &Schema, period_ns: u64) -> Self {
        Self {
            senses: (0..schema.inputs.len()).map(Sense::port).collect(),
            outputs: schema.outputs.len(),
            actions: schema
                .outputs
                .iter()
                .enumerate()
                .map(|(i, c)| Route::direct(i, i, c))
                .collect(),
            gate: None,
            period_ns,
            hold_ns: period_ns,
        }
    }
    pub fn validate(&self, schema: &Schema) -> Result<(), String> {
        schema.validate()?;
        if !(1..=4096).contains(&self.senses.len())
            || !(1..=4096).contains(&self.outputs)
            || self.gate.is_some_and(|i| i >= self.outputs)
            || self.actions.len() > 4096
            || self.period_ns == 0
            || self.hold_ns == 0
            || self.period_ns > 86_400_000_000_000
            || self.hold_ns > 86_400_000_000_000
        {
            return Err("Use 1–4096 inputs and outputs, a valid gate and finite nonzero timing within one day".into());
        }
        for (i, s) in self.senses.iter().enumerate() {
            let ok = match s.source {
                Observation::Port(p) | Observation::Available(p) => p < schema.inputs.len(),
                Observation::Optional { port, fallback } => schema
                    .inputs
                    .get(port)
                    .is_some_and(|ch| ch.accepts(fallback)),
                Observation::Constant(x) => x.is_finite(),
                Observation::Seconds => true,
            };
            if !ok
                || !s.scale.is_finite()
                || !s.offset.is_finite()
                || s.wrap.is_some_and(|v| !v.is_finite() || v <= 0.)
            {
                return Err(format!("Invalid sensor or conversion for x{i}"));
            }
        }
        let mut writes = BTreeSet::new();
        for r in &self.actions {
            let ch = schema.outputs.get(r.port).ok_or("Unknown action channel")?;
            let valid = match r.decode {
                Decode::ArgMax(n) => n > 0 && n <= self.outputs.saturating_sub(r.output),
                Decode::Threshold(t) => ch.kind == Kind::Boolean && t.is_finite(),
                Decode::Round => ch.kind != Kind::Real,
                _ => true,
            };
            let width = match r.decode {
                Decode::ArgMax(n) => n,
                _ => 1,
            };
            if !valid
                || self
                    .gate
                    .is_some_and(|g| g >= r.output && g - r.output < width)
                || !writes.insert(r.port)
                || r.output >= self.outputs
                || !r.scale.is_finite()
                || !r.offset.is_finite()
                || r.min > r.max
                || !ch.accepts(r.min)
                || !ch.accepts(r.max)
            {
                return Err(format!(
                    "Duplicate writer, incompatible decoder or invalid grant for {}",
                    ch.name
                ));
            }
        }
        Ok(())
    }

    pub fn observe(
        &self,
        schema: &Schema,
        read: impl FnMut(usize) -> Option<f64>,
        elapsed_ns: u64,
        out: &mut [f64],
    ) -> Result<(), String> {
        self.read_inputs(schema, read, elapsed_ns, out)
            .map_err(|fault| fault.describe(schema))
    }

    fn read_inputs(
        &self,
        schema: &Schema,
        mut read: impl FnMut(usize) -> Option<f64>,
        elapsed_ns: u64,
        out: &mut [f64],
    ) -> Result<(), ObservationFault> {
        if self.senses.len() != out.len() {
            return Err(ObservationFault::Width);
        }
        for (i, (s, v)) in self.senses.iter().zip(out).enumerate() {
            let raw = match s.source {
                Observation::Port(p)
                | Observation::Optional { port: p, .. }
                | Observation::Available(p) => {
                    let ch = schema
                        .inputs
                        .get(p)
                        .ok_or(ObservationFault::Removed(p))?;
                    let x = read(p);
                    if x.is_some_and(|x| !ch.accepts(x)) {
                        return Err(ObservationFault::Invalid(p));
                    }
                    match (s.source, x) {
                        (Observation::Available(_), _) => {
                            if x.is_some() {
                                1.
                            } else {
                                0.
                            }
                        }
                        (_, Some(x)) => x,
                        (Observation::Optional { fallback, .. }, None) => fallback,
                        _ => return Err(ObservationFault::Missing(p)),
                    }
                }
                Observation::Seconds => elapsed_ns as f64 * 1e-9,
                Observation::Constant(x) => x,
            };
            *v = s.convert(raw).ok_or(ObservationFault::Transform(i))?;
        }
        Ok(())
    }
    /// Convert a full owner demonstration into the model coordinate system.
    /// Class actions use one-hot labels. Ambiguous routes require explicit
    /// model-space labels so one action cannot silently overwrite another.
    pub fn targets(&self, schema: &Schema, raw: &[f64]) -> Result<Vec<f64>, String> {
        self.validate(schema)?;
        self.targets_validated(schema, raw)
    }
    pub(super) fn targets_validated(
        &self,
        schema: &Schema,
        raw: &[f64],
    ) -> Result<Vec<f64>, String> {
        if raw.len() != schema.outputs.len()
            || raw.iter().zip(&schema.outputs).any(|(&x, c)| !c.accepts(x))
        {
            return Err("Demonstration does not fit the action channels".into());
        }
        let mut y = vec![f64::NAN; self.outputs];
        if let Some(g) = self.gate {
            y[g] = 1.;
        }
        for r in &self.actions {
            let x = raw[r.port];
            if r.scale == 0. || x < r.min || x > r.max {
                return Err("Label exceeds its grant or has no inverse".into());
            }
            let n = match r.decode {
                Decode::ArgMax(n) => n,
                _ => 1,
            };
            let slots = &mut y[r.output..r.output + n];
            if slots.iter().any(|v| !v.is_nan()) {
                return Err("Overlapping labels need explicit model-space targets".into());
            }
            let decoded = match r.decode {
                Decode::Threshold(t) => {
                    if x == 1. {
                        t + 0.5
                    } else {
                        t - 0.5
                    }
                }
                _ => x,
            };
            let v = (decoded - r.offset) / r.scale;
            if !v.is_finite() {
                return Err("Nonfinite label".into());
            }
            if let Decode::ArgMax(n) = r.decode {
                let class = v.round();
                if class < 0. || class >= n as f64 {
                    return Err("Action is outside the available classes".into());
                }
                slots.fill(0.);
                slots[class as usize] = 1.;
            } else {
                slots[0] = v;
            }
            let actual = r.decode(&schema.outputs[r.port], &y)?.value;
            if (actual - x).abs() > 1e-12 * x.abs().max(1.) {
                return Err("Action cannot round-trip through this decoder".into());
            }
        }
        if y.iter().any(|v| !v.is_finite()) {
            return Err("Supply a label for every model output".into());
        }
        Ok(y)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deployment {
    pub schema: Schema,
    pub binding: Binding,
    pub model: Model,
}

impl Deployment {
    pub fn direct(schema: Schema, model: Model, period_ns: u64) -> Result<Self, String> {
        let binding = Binding::direct(&schema, period_ns);
        let d = Self {
            schema,
            binding,
            model,
        };
        d.validate()?;
        Ok(d)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.binding.validate(&self.schema)?;
        let compiled = self.model.prepare()?;
        let shape = compiled.shape();
        if shape != (self.binding.senses.len(), self.binding.outputs) {
            return Err(format!(
                "Model needs {} inputs and {} outputs. Binding provides {} and {}",
                shape.0,
                shape.1,
                self.binding.senses.len(),
                self.binding.outputs
            ));
        }
        if let Some(ns) = compiled.requirements().period_ns
            && ns != self.binding.period_ns
        {
            return Err(format!("Model expects a decision every {ns} ns"));
        }
        Ok(())
    }
    pub fn digest(&self) -> Result<Digest, String> {
        self.validate()?;
        Ok(fingerprint(self, 64 << 20)?.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Shadow,
    Live,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Applied,
    Proposed,
    Pass,
    Waiting,
    Expired,
}

/// Same decoder, timing, scope and host checks for synchronous inference and
/// asynchronous external policies. No allocations during a normal local tick.
pub struct Router {
    schema: Schema,
    binding: Binding,
    mode: Mode,
    input: Vec<f64>,
    commands: Vec<Command>,
    first: Option<u64>,
    last: Option<u64>,
    due: u64,
    until: Option<u64>,
    closed: bool,
    pending: Option<(Digest, u64)>,
    serial: u64,
    scope: Option<Digest>,
}

impl Router {
    pub fn new(
        schema: Schema,
        binding: Binding,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
    ) -> Result<Self, String> {
        binding.validate(&schema)?;
        if feature.schema()? != schema {
            return Err("Feature changed. Review the new offer before attaching".into());
        }
        Ok(Self {
            input: vec![0.; binding.senses.len()],
            commands: Vec::with_capacity(binding.actions.len()),
            schema,
            binding,
            mode,
            first: None,
            last: None,
            due: 0,
            until: None,
            closed: false,
            pending: None,
            serial: 0,
            scope: None,
        })
    }
    pub fn input(&self) -> &[f64] {
        &self.input
    }
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }
    /// Owners call at each decision and at lease deadlines, even when a
    /// remote policy is still thinking or no new observation has arrived.
    pub fn next_deadline(&self) -> u64 {
        self.until.map_or(self.due, |t| t.min(self.due))
    }
    fn withdraw(&mut self, feature: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        if self.until.is_some() && self.mode == Mode::Live {
            feature.release()?;
        }
        self.until = None;
        Ok(())
    }
    fn same_owner(&self, feature: &(impl Feature + ?Sized)) -> bool {
        match feature.identity() {
            Some(id) => id == self.schema.identity,
            None => feature
                .schema()
                .is_ok_and(|v| v.identity == self.schema.identity),
        }
    }
    fn current(&self, feature: &(impl Feature + ?Sized)) -> bool {
        match (feature.identity(), feature.stamp()) {
            (Some(id), Some(v)) => id == self.schema.identity && v == self.schema.revision,
            _ => feature.schema().is_ok_and(|s| s == self.schema),
        }
    }
    pub fn release(&mut self, feature: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        if !self.same_owner(feature) {
            return Err("Cannot release another feature".into());
        }
        self.pending = None;
        self.commands.clear();
        self.closed = true;
        self.withdraw(feature)
    }
    fn check(&mut self, feature: &mut (impl Feature + ?Sized), now: u64) -> Result<bool, String> {
        self.commands.clear();
        if self.closed {
            return Err("Activation was released".into());
        }
        if self.last.is_some_and(|t| now < t) {
            return Err("Clock moved backwards. Fork or reset the activation".into());
        }
        if !self.current(feature) {
            self.release(feature)?;
            return Err("Offer revoked or changed".into());
        }
        self.last = Some(now);
        let expired = self.until.is_some_and(|t| now >= t);
        if expired {
            self.withdraw(feature)?;
        }
        if self.pending.is_some_and(|(_, end)| now >= end) {
            self.pending = None;
        }
        Ok(expired)
    }
    pub(super) fn begin(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now: u64,
    ) -> Result<Option<Decision>, String> {
        self.begin_with_receipt(feature, now, None)
    }

    fn begin_with_receipt(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now: u64,
        fault: Option<&mut Option<ObservationFault>>,
    ) -> Result<Option<Decision>, String> {
        let expired = self.check(feature, now)?;
        if now < self.due || self.pending.is_some() {
            return Ok(Some(if expired {
                Decision::Expired
            } else {
                Decision::Waiting
            }));
        }
        let first = *self.first.get_or_insert(now);
        let next = now
            .checked_add(self.binding.period_ns)
            .ok_or("Decision time overflow")?;
        if let Err(reason) = self.binding.read_inputs(
            &self.schema,
            |p| feature.read(p),
            now - first,
            &mut self.input,
        ) {
            self.withdraw(feature)?;
            self.due = next;
            let Some(slot) = fault else {
                return Err(reason.describe(&self.schema));
            };
            // The shared arbiter commits this withdrawal alongside valid
            // peers. Rolling back the entire batch would resurrect old holds.
            *slot = Some(reason);
            return Ok(Some(Decision::Expired));
        }
        self.due = next;
        Ok(None)
    }
    pub(super) fn finish(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now: u64,
        y: &[f64],
    ) -> Result<Decision, String> {
        if self.binding.outputs != y.len() || !y.iter().all(|v| v.is_finite()) {
            return Err("Bad policy output width or nonfinite value".into());
        }
        if let Some(g) = self.binding.gate {
            if y[g] < 0. {
                self.withdraw(feature)?;
                return Ok(Decision::Expired);
            }
            if y[g] == 0. {
                return Ok(Decision::Pass);
            }
        }
        for r in &self.binding.actions {
            self.commands
                .push(r.decode(&self.schema.outputs[r.port], y)?);
        }
        self.commands.sort_unstable_by_key(|c| c.port);
        if self.mode == Mode::Shadow || self.commands.is_empty() {
            return Ok(Decision::Proposed);
        }
        let end = now
            .checked_add(self.binding.hold_ns)
            .ok_or("Lease overflow")?;
        feature.apply(&self.commands)?;
        self.until = Some(end);
        Ok(Decision::Applied)
    }

    /// One outstanding decision. The random session identifier belongs to
    /// the host. Only the selected input vector and its contract leave here.
    pub fn request(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now: u64,
        session: Digest,
    ) -> Result<Option<Request>, String> {
        if self.begin(feature, now)?.is_some() {
            return Ok(None);
        }
        self.serial = self.serial.checked_add(1).ok_or("Request id overflow")?;
        let scope = match self.scope {
            Some(id) => id,
            None => {
                let id = fingerprint(&(&self.schema, &self.binding), 48 << 20)?.0;
                self.scope = Some(id);
                id
            }
        };
        let ticket = fingerprint(&(session, scope, self.serial, now, &self.input), 1 << 20)?.0;
        self.pending = Some((ticket, self.due));
        Ok(Some(Request {
            ticket,
            scope,
            at_ns: now,
            deadline_ns: self.due,
            input: self.input.clone(),
            outputs: self.binding.outputs,
        }))
    }
    pub fn reply(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now: u64,
        answer: Reply,
    ) -> Result<Decision, String> {
        self.check(feature, now)?;
        let (id, _) = self.pending.ok_or("No pending decision or reply expired")?;
        if id != answer.ticket {
            return Err("Stale policy reply".into());
        }
        self.pending = None;
        let result = match answer.action {
            Response::Pass => Ok(Decision::Pass),
            Response::Release => self.withdraw(feature).map(|_| Decision::Expired),
            Response::Values(y) => self.finish(feature, now, &y),
        };
        if result.is_err() {
            self.commands.clear();
        }
        result
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub ticket: Digest,
    pub scope: Digest,
    pub at_ns: u64,
    pub deadline_ns: u64,
    pub input: Vec<f64>,
    pub outputs: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub ticket: Digest,
    pub action: Response,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Response {
    Pass,
    Release,
    Values(Vec<f64>),
}

/// Run the existing lease, gate and decode logic against read-only
/// observations. The arbiter owns the only mutable reference to the feature.
struct Draft<'a, F: Feature + ?Sized> {
    owner: &'a F,
    withdraw: bool,
}
impl<F: Feature + ?Sized> Feature for Draft<'_, F> {
    fn schema(&self) -> Result<Schema, String> { self.owner.schema() }
    fn identity(&self) -> Option<&str> { self.owner.identity() }
    fn stamp(&self) -> Option<u64> { self.owner.stamp() }
    fn read(&self, i: usize) -> Option<f64> { self.owner.read(i) }
    fn apply(&mut self, _: &[Command]) -> Result<(), String> { Ok(()) }
    fn release(&mut self) -> Result<(), String> {
        self.withdraw = true;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct PendingStep {
    last: Option<u64>,
    first: Option<u64>,
    due: u64,
    until: Option<u64>,
    decision: Decision,
    withdraw: bool,
    inferred: bool,
}

pub struct Controller {
    proposal: Option<PendingStep>,
    route: Router,
    model: Prepared,
    output: Vec<f64>,
}
impl Controller {
    pub fn new(
        deployment: &Deployment,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
    ) -> Result<Self, String> {
        Self::attach(
            &deployment.schema,
            &deployment.binding,
            &deployment.model,
            feature,
            mode,
        )
    }
    pub fn attach(
        schema: &Schema,
        binding: &Binding,
        model: &Model,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
    ) -> Result<Self, String> {
        let model = model.prepare()?;
        let route = Router::new(schema.clone(), binding.clone(), feature, mode)?;
        if model.shape() != (binding.senses.len(), binding.outputs)
            || model
                .requirements()
                .period_ns
                .is_some_and(|t| t != binding.period_ns)
        {
            return Err("Controller shape or decision cadence does not fit this binding".into());
        }
        Ok(Self {
            proposal: None,
            route,
            model,
            output: vec![0.; binding.outputs],
        })
    }
    /// A new activation on a separate copy of the same feature. Immutable
    /// weights are shared. Neither recurrent memory nor a lease is copied.
    pub fn fork(&self, feature: &(impl Feature + ?Sized), mode: Mode) -> Result<Self, String> {
        let route = Router::new(
            self.route.schema.clone(),
            self.route.binding.clone(),
            feature,
            mode,
        )?;
        Ok(Self {
            proposal: None,
            route,
            model: self.model.fork(),
            output: vec![0.; self.output.len()],
        })
    }
    pub fn commands(&self) -> &[Command] {
        self.route.commands()
    }
    pub fn input(&self) -> &[f64] {
        self.route.input()
    }
    pub(super) fn fork_budget(&self) -> usize {
        let r = self.model.requirements();
        let schema = &self.route.schema;
        let routing = (schema.inputs.len()
            + schema.outputs.len()
            + self.route.binding.senses.len()
            + self.route.binding.outputs)
            * 512;
        4096 + r.scratch_bytes + r.registers * 16 + r.components * 1024 + routing
    }
    pub(super) fn reserve_decisions(&self, count: u64) -> Result<(), String> {
        if count.saturating_mul(self.model.requirements().work as u64) > 32_000_000_000 {
            return Err("Shorten the run for this controller".into());
        }
        Ok(())
    }
    pub fn output(&self) -> &[f64] {
        &self.output
    }
    pub fn next_deadline(&self) -> u64 {
        self.route.next_deadline()
    }
    /// Make one decision without writing to the owner. The decoded batch
    /// can be borrowed with commands() until the arbiter settles the round.
    pub fn propose(
        &mut self,
        feature: &(impl Feature + ?Sized),
        now_ns: u64,
    ) -> Result<Decision, String> {
        self.propose_with_receipt(feature, now_ns, None)
    }

    fn propose_with_receipt(
        &mut self,
        feature: &(impl Feature + ?Sized),
        now_ns: u64,
        fault: Option<&mut Option<ObservationFault>>,
    ) -> Result<Decision, String> {
        if self.proposal.is_some() {
            return Err("Settle the outstanding proposal first".into());
        }
        let mut step = PendingStep {
            first: self.route.first,
            last: self.route.last,
            due: self.route.due,
            until: self.route.until,
            decision: Decision::Waiting,
            inferred: false,
            withdraw: false,
        };
        let mut draft = Draft { owner: feature, withdraw: false };
        let decision = (|| {
            if let Some(status) = self.route.begin_with_receipt(&mut draft, now_ns, fault)? {
                return Ok(status);
            }
            self.model.infer(&self.route.input, &mut self.output)?;
            step.inferred = true;
            self.route.finish(&mut draft, now_ns, &self.output)
        })();
        step.withdraw = draft.withdraw;
        self.proposal = Some(step);
        match decision {
            Ok(decision) => {
                self.proposal = Some(PendingStep { decision, ..step });
                Ok(if decision == Decision::Applied { Decision::Proposed } else { decision })
            }
            Err(e) => {
                self.abort_proposal();
                Err(e)
            }
        }
    }

    pub fn pending_release(&self) -> bool {
        self.proposal.is_some_and(|s| s.withdraw)
    }

    /// Accepted decisions must have reached the owner already. A lost
    /// claim consumes this decision time without updating recurrent state
    /// or extending a previous lease.
    pub fn settle(&mut self, accepted: bool) -> Result<Decision, String> {
        let step = self.proposal.take().ok_or("No proposal to settle")?;
        if !accepted {
            if step.inferred {
                self.model.rollback();
            }
            self.route.until = if step.withdraw { None } else { step.until };
            self.route.commands.clear();
            return Ok(Decision::Pass);
        }
        Ok(step.decision)
    }

    /// A failed owner transaction advances neither the decision clock nor
    /// the policy memory. A revoked activation remains closed.
    pub fn abort_proposal(&mut self) {
        if let Some(step) = self.proposal.take() {
            if step.inferred {
                self.model.rollback();
            }
            self.route.first = step.first;
            self.route.last = step.last;
            self.route.due = step.due;
            self.route.until = step.until;
            self.route.commands.clear();
        }
    }

    pub fn tick(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now_ns: u64,
    ) -> Result<Decision, String> {
        let mut fault = None;
        if let Err(e) = self.propose_with_receipt(feature, now_ns, Some(&mut fault)) {
            if self.route.closed || self.route.until.is_some_and(|t| t <= now_ns) {
                if self.route.same_owner(feature) {
                    self.route.withdraw(feature)?;
                }
            }
            return Err(e);
        }
        let step = self.proposal.ok_or("Missing controller proposal")?;
        let result = if step.decision == Decision::Applied {
            feature.apply(self.commands())
        } else if step.withdraw {
            feature.release()
        } else {
            Ok(())
        };
        if let Err(e) = result {
            self.abort_proposal();
            if step.withdraw {
                self.route.withdraw(feature)?;
            }
            return Err(e);
        }
        let decision = self.settle(true)?;
        if let Some(reason) = fault {
            return Err(reason.describe(&self.route.schema));
        }
        Ok(decision)
    }
    pub fn release(&mut self, feature: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        self.abort_proposal();
        self.route.release(feature)
    }
}

impl Controller {
    /// Called only after discarding all effects and resetting the simulator
    /// to the same immutable trial start.
    pub(super) fn reset_trial(&mut self) {
        self.proposal = None;
        self.model.reset();
        self.output.fill(0.);
        let r = &mut self.route;
        r.first = None;
        r.last = None;
        r.due = 0;
        r.until = None;
        r.closed = false;
        r.pending = None;
        r.commands.clear();
        r.input.fill(0.);
    }
}

impl Binding {
    /// An explicit opt-in for noisy or untrained proposals. The effective
    /// action and the raw prediction both appear in the preview.
    pub fn bounded(schema: &Schema, period_ns: u64) -> Self {
        let mut binding = Self::direct(schema, period_ns);
        for r in &mut binding.actions {
            r.decode = match schema.outputs[r.port].kind {
                Kind::Boolean => Decode::Threshold(0.5),
                Kind::Integer => Decode::Round,
                Kind::Real => Decode::Clamp,
            };
        }
        binding
    }
}

/// A controller commits all its channels together in one owner domain.
/// Disjoint controllers can use equal priorities. A held exclusive channel
/// may be taken only if its current writer opted in to preemption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Priority {
    pub activation: u64,
    pub rank: i32,
    pub preemptible: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Combination {
    /// The owner has explicitly declared a common additive SI channel.
    pub additive: bool,
    /// Do not replay this value when a different writer changes a hold.
    pub once: bool,
}

struct Writer {
    priority: Priority,
    controller: Controller,
    held: Vec<Command>,
    accepted: bool,
    retain: bool,
    enabled: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Receipt {
    pub activation: u64,
    pub decision: Decision,
    pub conflict: Option<u64>,
    pub observation_fault: Option<ObservationFault>,
    pub until_ns: Option<u64>,
}

/// One immutable observation boundary, one ordered set of grants and one
/// native apply. Carries the old holds forward explicitly because an apply
/// replaces the complete effect of this arbiter.
pub struct ControllerSet {
    writers: Vec<Writer>,
    modes: Vec<Combination>,
    manual: Vec<bool>,
    owners: Vec<Option<usize>>,
    combined: Vec<Option<f64>>,
    batch: Vec<Command>,
    receipts: Vec<Receipt>,
    budget: usize,
    dirty: bool,
}

impl ControllerSet {
    pub fn prepare(
        feature: &(impl Feature + ?Sized),
        mut controllers: Vec<(Priority, Controller)>,
        modes: Vec<Combination>,
        max_commands: usize,
    ) -> Result<Self, String> {
        let schema = feature.schema()?;
        schema.validate()?;
        let width = schema.outputs.len();
        if controllers.is_empty() || controllers.len() > 256 || max_commands == 0
            || max_commands > 65536 || modes.len() != width
            || modes.iter().zip(&schema.outputs).any(|(mode, channel)| {
                mode.additive && (channel.kind != Kind::Real || !channel.accepts(0.))
            })
        {
            return Err("Select a bounded shared owner, one combination per port and a command budget".into());
        }
        controllers.sort_unstable_by_key(|(p, _)| (std::cmp::Reverse(p.rank), p.activation));
        let mut ids = BTreeSet::new();
        let mut ranks = BTreeSet::new();
        let mut receipts = Vec::with_capacity(controllers.len());
        let mut writers = Vec::with_capacity(controllers.len());
        let mut claims = 0usize;
        for (priority, controller) in controllers {
            let r = &controller.route;
            claims += r.binding.actions.len();
            if claims > 65536 || priority.activation == 0 || !ids.insert(priority.activation)
                || r.schema != schema || r.mode != Mode::Live || r.closed || r.last.is_some()
                || controller.proposal.is_some()
                || r.binding.actions.iter().any(|a| {
                    !modes[a.port].additive && !ranks.insert((a.port, priority.rank))
                })
            {
                return Err("Overlapping priorities, invalid activation or inconsistent owner domain".into());
            }
            let held = Vec::with_capacity(r.binding.actions.len());
            receipts.push(Receipt {
                activation: priority.activation, decision: Decision::Waiting,
                conflict: None, observation_fault: None, until_ns: None,
            });
            writers.push(Writer {
                priority, controller, held, accepted: false, retain: false, enabled: true,
            });
        }
        Ok(Self {
            writers, modes, receipts, budget: max_commands,
            manual: vec![false; width],
            owners: vec![None; width],
            combined: vec![None; width],
            batch: Vec::with_capacity(width),
            dirty: false,
        })
    }

    pub fn receipts(&self) -> &[Receipt] { &self.receipts }
    pub fn effective(&self) -> &[Command] { &self.batch }
    pub fn next_deadline(&self) -> Option<u64> {
        self.writers.iter().filter(|w| w.enabled
            && w.controller.route.binding.actions.iter().all(|a| !self.manual[a.port]))
            .map(|w| w.controller.next_deadline()).min()
    }

    /// Call before the next boundary. Manual takeover cancels the entire
    /// group, including unexpired holds and any queued one-shot commands.
    pub fn manual(&mut self, port: usize, active: bool) -> Result<(), String> {
        let flag = self.manual.get_mut(port).ok_or("Unknown manual channel")?;
        if active && !*flag {
            for writer in &mut self.writers {
                if writer.enabled && writer.controller.route.binding.actions.iter().any(|a| a.port == port) {
                    writer.controller.reset_trial();
                }
            }
        }
        *flag = active;
        Ok(())
    }

    pub fn withdraw(&mut self, activation: u64) -> Result<(), String> {
        let w = self.writers.iter_mut().find(|w| w.priority.activation == activation)
            .ok_or("Unknown activation")?;
        w.enabled = false;
        Ok(())
    }

    fn collect(&mut self, owner: &(impl Feature + ?Sized), now: u64) -> Result<(), String> {
        self.owners.fill(None);
        self.dirty = false;
        for (i, w) in self.writers.iter_mut().enumerate() {
            let c = &mut w.controller;
            w.accepted = false;
            let permitted = w.enabled && c.route.binding.actions.iter().all(|a| !self.manual[a.port]);
            let mut observation_fault = None;
            let decision = if permitted {
                c.propose_with_receipt(owner, now, Some(&mut observation_fault))?
            } else {
                Decision::Expired
            };
            w.retain = permitted && !c.pending_release() && !w.held.is_empty();
            if !w.retain && !w.held.is_empty() {
                self.dirty = true;
            }
            self.receipts[i] = Receipt {
                activation: w.priority.activation, decision, conflict: None, observation_fault, until_ns: None,
            };
            if w.retain {
                for ch in &w.held {
                    if !self.modes[ch.port].additive {
                        self.owners[ch.port] = Some(i);
                    }
                }
            }
        }
        let mut remaining = self.budget;
        for i in 0..self.writers.len() {
            let writer = &self.writers[i];
            if writer.controller.proposal.is_none_or(|step| step.decision != Decision::Applied) {
                continue;
            }
            let commands = writer.controller.commands();
            let mut blocked = commands.len() > remaining;
            for c in commands {
                if let Some(old) = self.owners[c.port] && old != i {
                    let prior = &self.writers[old];
                    if prior.accepted || !prior.priority.preemptible || prior.priority.rank >= writer.priority.rank {
                        self.receipts[i].conflict = Some(prior.priority.activation);
                        blocked = true;
                        break;
                    }
                }
            }
            if blocked {
                continue;
            }
            remaining -= commands.len();
            self.dirty = true;
            for j in 0..commands.len() {
                let port = self.writers[i].controller.commands()[j].port;
                if self.modes[port].additive {
                    continue;
                }
                if let Some(old) = self.owners[port] && old != i {
                    self.writers[old].retain = false;
                    self.receipts[old].conflict = Some(self.writers[i].priority.activation);
                    for command in &self.writers[old].held {
                        if self.owners[command.port] == Some(old) {
                            self.owners[command.port] = None;
                        }
                    }
                }
                self.owners[port] = Some(i);
            }
            self.writers[i].accepted = true;
        }
        self.combine()
    }

    fn combine(&mut self) -> Result<(), String> {
        self.combined.fill(None);
        self.batch.clear();
        for w in &self.writers {
            let commands = if w.accepted { w.controller.commands() } else if w.retain {
                &w.held
            } else {
                continue;
            };
            for c in commands {
                if !w.accepted && self.modes[c.port].once {
                    continue;
                }
                let value = self.combined[c.port].unwrap_or_default() + c.value;
                if !value.is_finite() {
                    return Err("Shared sum overflow".into());
                }
                self.combined[c.port] = Some(value);
            }
        }
        let outputs = &self.writers[0].controller.route.schema.outputs;
        for (port, value) in self.combined.iter().enumerate() {
            if let Some(value) = *value {
                let ch = &outputs[port];
                self.batch.push(Command { port, value: value.clamp(ch.min, ch.max) });
            }
        }
        Ok(())
    }

    // Failure rolls back proposals, never the expiry of an older command.
    // Reconstruct only still-live holds, without replaying one-shot inputs.
    fn retire_after_error(&mut self, owner: &mut (impl Feature + ?Sized), now: u64) -> Result<(), String> {
        self.batch.clear();
        let mut expired = false;
        for w in &mut self.writers {
            let withdraw = w.controller.pending_release();
            w.controller.abort_proposal();
            w.accepted = false;
            w.retain = !withdraw && w.enabled
                && w.controller.route.until.is_some_and(|end| end > now)
                && w.controller.route.binding.actions.iter().all(|a| !self.manual[a.port]);
            expired |= !w.retain && !w.held.is_empty();
        }
        let route = &self.writers[0].controller.route;
        if !route.same_owner(owner) {
            return Ok(());
        }
        if self.writers.iter().any(|w| w.controller.route.closed) || !route.current(owner) {
            return self.release(owner);
        }
        if expired {
            // If the owner cannot accept the remaining subset, fail closed.
            if self.combine().is_err() || (!self.batch.is_empty() && owner.apply(&self.batch).is_err()) {
                return self.release(owner);
            }
            if self.batch.is_empty() {
                owner.release()?;
            }
            for w in &mut self.writers {
                if !w.retain {
                    w.held.clear();
                    w.controller.route.until = None;
                }
            }
        }
        Ok(())
    }

    fn finish(&mut self) {
        for (i, w) in self.writers.iter_mut().enumerate() {
            let c = &mut w.controller;
            if let Some(step) = c.proposal {
                let commit = w.accepted || step.decision != Decision::Applied;
                self.receipts[i].decision = c.settle(commit).unwrap_or(Decision::Pass);
            }
            if w.accepted {
                w.held.clear();
                w.held.extend(c.commands().iter().copied().filter(|ch| !self.modes[ch.port].once));
            } else if !w.retain {
                w.held.clear();
                c.route.until = None;
            }
            self.receipts[i].until_ns = c.route.until;
        }
    }

    pub(super) fn transaction<F: Feature + ?Sized>(
        &mut self,
        owner: &mut F,
        now: u64,
        commit: impl FnOnce(&mut F, Option<&[Command]>) -> Result<(), String>,
    ) -> Result<(), String> {
        let r = self.collect(owner, now).and_then(|()| {
            if !self.writers[0].controller.route.current(owner) {
                return Err("Shared feature changed before commit".into());
            }
            commit(owner, self.dirty.then_some(self.batch.as_slice()))
        });
        if let Err(e) = r {
            self.retire_after_error(owner, now)?;
            return Err(e);
        }
        self.finish();
        Ok(())
    }

    pub fn tick(&mut self, owner: &mut (impl Feature + ?Sized), now: u64) -> Result<(), String> {
        self.transaction(owner, now, |owner, batch| match batch {
            Some([]) => owner.release(),
            Some(commands) => owner.apply(commands),
            None => Ok(()),
        })
    }

    pub fn release(&mut self, owner: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        if !self.writers[0].controller.route.same_owner(owner) {
            return Err("Cannot release another feature".into());
        }
        owner.release()?;
        for w in &mut self.writers {
            w.held.clear();
            w.enabled = false;
            w.controller.route.until = None;
            w.controller.route.closed = true;
        }
        self.batch.clear();
        Ok(())
    }
}

#[cfg(test)]
mod shared_cases {
    use super::*;
    use crate::geist::control::Channel;

    #[derive(Default)]
    struct Owner {
        level: f64,
        writes: usize,
        refuse: bool,
        missing: bool,
    }

    impl Feature for Owner {
        fn schema(&self) -> Result<Schema, String> {
            Ok(Schema {
                identity: "shared motor".into(), revision: 1,
                inputs: vec![Channel::real("position", "m", -100., 100.)],
                outputs: vec![Channel::real("effort", "N", -4., 4.)],
            })
        }
        fn identity(&self) -> Option<&str> { Some("shared motor") }
        fn stamp(&self) -> Option<u64> { Some(1) }
        fn read(&self, i: usize) -> Option<f64> { (i == 0 && !self.missing).then_some(self.level) }
        fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
            if self.refuse { return Err("Temporarily unavailable".into()); }
            assert_eq!(commands.len(), 1);
            self.writes += 1;
            self.level = commands[0].value;
            Ok(())
        }
        fn release(&mut self) -> Result<(), String> {
            self.writes += 1;
            self.level = 0.;
            Ok(())
        }
    }

    fn policy(owner: &Owner, rank: i32, rule: &str) -> (Priority, Controller) {
        let priority = Priority { activation:rank as u64, rank, preemptible:true };
        let model = Model::rule(rule, 1, 1).unwrap();
        let d = Deployment::direct(owner.schema().unwrap(), model, 10).unwrap();
        (priority, Controller::new(&d, owner, Mode::Live).unwrap())
    }

    #[test]
    fn standalone_decisions_and_requests_withdraw_early_on_bad_input() {
        let mut owner = Owner::default();
        let mut direct = policy(&owner, 1, "m0=m0+1; m0").1;
        direct.route.binding.hold_ns = 30;
        direct.tick(&mut owner, 0).unwrap();
        assert_eq!(owner.level, 1.);
        owner.missing = true;
        assert_eq!(direct.tick(&mut owner, 10).unwrap_err(), "Missing observation position");
        assert_eq!(owner.level, 0.);
        owner.missing = false;
        assert_eq!(direct.tick(&mut owner, 11).unwrap(), Decision::Waiting);
        direct.tick(&mut owner, 20).unwrap();
        assert_eq!(owner.level, 2.);
        direct.release(&mut owner).unwrap();

        let schema = owner.schema().unwrap();
        let mut binding = Binding::direct(&schema, 10);
        binding.hold_ns = 30;
        let mut remote = Router::new(schema, binding, &owner, Mode::Live).unwrap();
        let ticket = remote.request(&mut owner, 0, [5; 32]).unwrap().unwrap().ticket;
        remote.reply(&mut owner, 1, Reply { ticket, action: Response::Values(vec![3.]) }).unwrap();
        assert_eq!(owner.level, 3.);
        owner.missing = true;
        assert!(remote.request(&mut owner, 10, [5; 32]).is_err());
        assert_eq!(owner.level, 0.);
        assert_eq!(remote.next_deadline(), 20);
    }

    #[test]
    fn failed_renewal_does_not_extend_expired_torque_or_repeat_other_effects() {
        let mut owner = Owner::default();
        let mut held = policy(&owner, 1, "1");
        held.1.route.binding.hold_ns = 30;
        let mut set = ControllerSet::prepare(
            &owner,
            vec![policy(&owner, 2, "m0=m0+1; m0*3"), held],
            vec![Combination { additive: true, once: false }],
            2,
        ).unwrap();
        set.tick(&mut owner, 0).unwrap();
        assert_eq!(owner.level, 4.);
        // The second proposal exceeds the grant. The previous 3 N hold
        // has ended, while the peer's original 1 N hold is still valid.
        assert!(set.tick(&mut owner, 10).is_err());
        assert_eq!(owner.level, 1.);
        assert_eq!(set.effective()[0].value, 1.);
        assert_eq!(set.next_deadline(), Some(10));
        assert!(set.tick(&mut owner, 30).is_err());
        assert_eq!(owner.level, 0.);
        assert!(set.effective().is_empty());
    }

    #[test]
    fn a_missing_sample_withdraws_only_its_writer_and_skips_inference() {
        for hold_ns in [10, 30] {
            let mut owner = Owner::default();
            let mut continuous = policy(&owner, 1, "1");
            continuous.1.route.binding.senses[0].source = Observation::Constant(0.);
            let mut sensor = policy(&owner, 2, "m0=m0+1; m0");
            sensor.1.route.binding.hold_ns = hold_ns;
            let mut set = ControllerSet::prepare(
                &owner,
                vec![sensor, continuous],
                vec![Combination { additive: true, once: false }],
                2,
            ).unwrap();
            set.tick(&mut owner, 0).unwrap();
            assert_eq!(owner.level, 2.);
            owner.missing = true;
            set.tick(&mut owner, 10).unwrap();
            assert_eq!(owner.level, 1.);
            assert_eq!(set.receipts()[0].observation_fault, Some(ObservationFault::Missing(0)));
            assert_eq!(set.receipts()[0].decision, Decision::Expired);
            assert!(set.receipts()[0].until_ns.is_none());
            assert_eq!(set.receipts()[1].decision, Decision::Applied);
            assert_eq!(set.next_deadline(), Some(20));
            owner.missing = false;
            set.tick(&mut owner, 20).unwrap();
            assert!(set.receipts()[0].observation_fault.is_none());
            assert_eq!(owner.level, 3.);
        }
    }

    #[test]
    fn shared_boundary_rolls_back_memory_and_yields_to_manual_control() {
        let mut owner = Owner::default();
        let mut set = ControllerSet::prepare(&owner, vec![
            policy(&owner, 1, "m0=m0+1; m0"), policy(&owner, 2, "m0=m0+1; -m0"),
        ], vec![Combination::default()], 8).unwrap();
        owner.refuse = true;
        assert!(set.tick(&mut owner, 0).is_err());
        assert_eq!(set.next_deadline(), Some(0));
        owner.refuse = false;
        set.tick(&mut owner, 0).unwrap();
        assert_eq!((owner.level, owner.writes), (-1., 1));
        assert_eq!(set.receipts()[1].conflict, Some(2));
        set.withdraw(2).unwrap();
        set.tick(&mut owner, 10).unwrap();
        assert_eq!((owner.level, owner.writes), (1., 2));
        set.manual(0, true).unwrap();
        set.tick(&mut owner, 11).unwrap();
        assert_eq!((owner.level, owner.writes), (0., 3));
        assert_eq!(set.next_deadline(), None);
        set.manual(0, false).unwrap();
        set.tick(&mut owner, 12).unwrap();
        assert_eq!(owner.level, 1.);
        set.release(&mut owner).unwrap();
        assert_eq!(owner.level, 0.);
    }

    #[test]
    fn shared_force_is_bounded_only_after_all_live_terms_and_withdrawals() {
        let mut owner = Owner::default();
        let mut set = ControllerSet::prepare(&owner, vec![
            policy(&owner, 1, "3"), policy(&owner, 2, "2+x0"),
        ], vec![Combination { additive:true, once:false }], 8).unwrap();
        set.tick(&mut owner, 0).unwrap();
        assert_eq!((owner.level,owner.writes), (4.,1));
        set.withdraw(1).unwrap();
        set.tick(&mut owner, 1).unwrap();
        assert_eq!((owner.level,owner.writes), (2.,2));
        set.withdraw(2).unwrap();
        set.tick(&mut owner, 2).unwrap();
        assert_eq!((owner.level,owner.writes), (0.,3));
    }
}
