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
    fn convert(&self, raw: f64) -> Result<f64, String> {
        let x = raw * self.scale + self.offset;
        let x = if let Some(period) = self.wrap {
            (x + period * 0.5).rem_euclid(period) - period * 0.5
        } else {
            x
        };
        x.is_finite()
            .then_some(x)
            .ok_or_else(|| "Invalid observation transform".into())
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
    fn decode(&self, ch: &Channel, y: &[f64]) -> Result<Command, String> {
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
        let x = x * self.scale + self.offset;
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
        mut read: impl FnMut(usize) -> Option<f64>,
        elapsed_ns: u64,
        out: &mut [f64],
    ) -> Result<(), String> {
        if self.senses.len() != out.len() {
            return Err("Observation width changed".into());
        }
        for (s, v) in self.senses.iter().zip(out) {
            let raw = match s.source {
                Observation::Port(p)
                | Observation::Optional { port: p, .. }
                | Observation::Available(p) => {
                    let ch = schema
                        .inputs
                        .get(p)
                        .ok_or("Observation is no longer offered")?;
                    let x = read(p);
                    if x.is_some_and(|x| !ch.accepts(x)) {
                        return Err(format!("Invalid reading for {}", ch.name));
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
                        _ => return Err(format!("Missing observation {}", ch.name)),
                    }
                }
                Observation::Seconds => elapsed_ns as f64 * 1e-9,
                Observation::Constant(x) => x,
            };
            *v = s.convert(raw)?;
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
        let current = match (feature.identity(), feature.stamp()) {
            (Some(id), Some(v)) => id == self.schema.identity && v == self.schema.revision,
            _ => feature.schema().is_ok_and(|s| s == self.schema),
        };
        if !current {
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
        let expired = self.check(feature, now)?;
        if now < self.due || self.pending.is_some() {
            return Ok(Some(if expired {
                Decision::Expired
            } else {
                Decision::Waiting
            }));
        }
        let first = *self.first.get_or_insert(now);
        self.binding.observe(
            &self.schema,
            |p| feature.read(p),
            now - first,
            &mut self.input,
        )?;
        self.due = now
            .checked_add(self.binding.period_ns)
            .ok_or("Decision time overflow")?;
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

pub struct Controller {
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
    pub fn tick(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now_ns: u64,
    ) -> Result<Decision, String> {
        if let Some(status) = self.route.begin(feature, now_ns)? {
            return Ok(status);
        }
        self.model.infer(&self.route.input, &mut self.output)?;
        let result = self.route.finish(feature, now_ns, &self.output);
        if result.is_err() {
            self.route.commands.clear();
            self.model.rollback();
        }
        result
    }
    pub fn release(&mut self, feature: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        self.route.release(feature)
    }
}

impl Controller {
    /// Called only after discarding all effects and resetting the simulator
    /// to the same immutable trial start.
    pub(super) fn reset_trial(&mut self) {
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
