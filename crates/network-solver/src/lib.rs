pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod ac;
pub mod coupled;
pub mod devices;
pub mod domains;
pub mod electrothermal;
pub mod equivalent;
pub mod kinetics;
mod linear;
pub mod motor;
pub mod stepping;
pub mod noise;
pub mod policy;
mod step;
#[cfg(test)]
mod studies;
pub mod thermal_model;
mod topology;
pub mod transition;
pub mod vcvs;

use linear::Plan;
use std::collections::{BTreeMap, BTreeSet};
pub use step::{
    Advance, Crossing, Fired, GMIN_LADDER, GMIN_START, MAX_MONITORS, Monitor, NEWTON_ITERATIONS,
    NEWTON_RELATIVE, Proposal, RESOLUTION_NS, SOURCE_LEVELS, STEP_ABSOLUTE, STEP_RELATIVE,
    Threshold,
};

pub type Node = u64;
pub type ElementId = u64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    Resistor {
        ohms: f64,
    },
    Voltage {
        volts: f64,
    },
    Current {
        amps: f64,
    },
    Capacitor {
        farads: f64,
        initial_volts: f64,
    },
    Inductor {
        henries: f64,
        initial_amps: f64,
    },
    Diode {
        saturation_amps: f64,
        thermal_volts: f64,
    },
    Switch {
        closed: bool,
        on_ohms: f64,
        off_ohms: f64,
    },
    Heat {
        source: ElementId,
    },
    Controlled {
        source: ElementId,
        gain: f64,
    },
    Regulator {
        input: ElementId,
        law: RegulatorLaw,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegulatorLaw {
    pub volts: f64,
    pub at_input_volts: f64,
    pub line: f64,
    pub load_ohms: f64,
    pub dropout_volts: f64,
    pub limit_amps: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegulatorMode {
    Regulating,
    Dropout,
    Limiting,
}

impl RegulatorLaw {
    fn valid(self) -> bool {
        let finite = [
            self.volts,
            self.at_input_volts,
            self.line,
            self.load_ohms,
            self.dropout_volts,
            self.limit_amps,
        ]
        .iter()
        .all(|v| v.is_finite());
        finite && self.load_ohms >= 0. && self.dropout_volts >= 0. && self.limit_amps > 0.
    }

    pub(crate) fn scaled(self, k: f64) -> Self {
        Self {
            volts: self.volts * k,
            at_input_volts: self.at_input_volts * k,
            dropout_volts: self.dropout_volts * k,
            limit_amps: self.limit_amps * k,
            ..self
        }
    }

    pub fn mode(self, out_volts: f64, in_volts: f64, delivered_amps: f64) -> RegulatorMode {
        let regulated = self.volts + self.line * (in_volts - self.at_input_volts)
            - self.load_ohms * delivered_amps;
        let headroom = in_volts - self.dropout_volts;
        if delivered_amps - self.limit_amps > out_volts - regulated.min(headroom) {
            RegulatorMode::Limiting
        } else if regulated <= headroom {
            RegulatorMode::Regulating
        } else {
            RegulatorMode::Dropout
        }
    }

    pub fn words(self) -> [f64; 6] {
        [
            self.volts,
            self.at_input_volts,
            self.line,
            self.load_ohms,
            self.dropout_volts,
            self.limit_amps,
        ]
    }
}

impl Model {
    fn valid(self) -> bool {
        let positive = |v: f64| v.is_finite() && v > 0.;
        match self {
            Self::Resistor { ohms } => positive(ohms),
            Self::Voltage { volts } => volts.is_finite(),
            Self::Current { amps } => amps.is_finite(),
            Self::Capacitor {
                farads,
                initial_volts,
            } => positive(farads) && initial_volts.is_finite(),
            Self::Inductor {
                henries,
                initial_amps,
            } => positive(henries) && initial_amps.is_finite(),
            Self::Diode {
                saturation_amps,
                thermal_volts,
            } => positive(saturation_amps) && positive(thermal_volts),
            Self::Switch {
                on_ohms, off_ohms, ..
            } => positive(on_ohms) && positive(off_ohms) && off_ohms >= on_ohms,
            Self::Heat { .. } => true,
            Self::Controlled { gain, .. } => gain.is_finite(),
            Self::Regulator { law, .. } => law.valid(),
        }
    }
    pub(crate) fn conduction(self, v: f64) -> Option<(f64, f64)> {
        match self {
            Self::Resistor { ohms } => Some((v / ohms, 1. / ohms)),
            Self::Switch {
                closed,
                on_ohms,
                off_ohms,
            } => {
                let ohms = if closed { on_ohms } else { off_ohms };
                Some((v / ohms, 1. / ohms))
            }
            Self::Diode {
                saturation_amps,
                thermal_volts,
            } => {
                let z = v / thermal_volts;
                Some((
                    saturation_amps * z.exp_m1(),
                    saturation_amps / thermal_volts * z.exp(),
                ))
            }
            Self::Current { amps } => Some((amps, 0.)),
            _ => None,
        }
    }
    fn controls(self) -> bool {
        self.branch() || self.conduction(0.).is_some()
    }
    pub(crate) fn loss(self, v: f64) -> Option<(f64, f64)> {
        match self {
            Self::Resistor { ohms } => Some((v * v / ohms, 2. * v / ohms)),
            Self::Switch {
                closed,
                on_ohms,
                off_ohms,
            } => {
                let ohms = if closed { on_ohms } else { off_ohms };
                Some((v * v / ohms, 2. * v / ohms))
            }
            Self::Diode {
                saturation_amps,
                thermal_volts,
            } => {
                let z = v / thermal_volts;
                let amps = saturation_amps * z.exp_m1();
                let slope = saturation_amps / thermal_volts * z.exp();
                Some((v * amps, amps + v * slope))
            }
            _ => None,
        }
    }
    fn branch(self) -> bool {
        matches!(
            self,
            Self::Voltage { .. }
                | Self::Capacitor { .. }
                | Self::Inductor { .. }
                | Self::Regulator { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Element {
    pub id: ElementId,
    pub a: Node,
    pub b: Node,
    pub model: Model,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidModel,
    DuplicateId,
    MissingReference(Node),
    MultipleReferences,
    UnknownPort,
    ResourceLimit,
    Singular,
    NonConverged,
    TimeResolution,
    PastTime,
    Cancelled,
    Stale,
    IncompatibleState,
    StaleRevision {
        expected: u64,
        found: u64,
    },
    DuplicateInBatch(ElementId),
    BatchRejected {
        element: ElementId,
        reason: &'static str,
    },
    MonitorLimit {
        limit: usize,
        found: usize,
    },
    PeakUnaffordable {
        needed: usize,
        available: usize,
    },
    Unsupported(&'static str),
}

pub fn groups(
    authority: u64,
    revision: u64,
    elements: &[Element],
    references: &[Node],
) -> Result<Vec<Group>, Error> {
    assemble(authority, revision, elements, references, &[])
}

fn assemble(
    authority: u64,
    revision: u64,
    elements: &[Element],
    references: &[Node],
    links: &[coupled::Coupling],
) -> Result<Vec<Group>, Error> {
    let mut nets = BTreeMap::<Node, Vec<usize>>::new();
    let mut ids = BTreeSet::new();
    for (i, e) in elements.iter().enumerate() {
        if !ids.insert(e.id) {
            return Err(Error::DuplicateId);
        }
        if !e.model.valid() {
            return Err(Error::InvalidModel);
        }
        for node in [e.a, e.b] {
            nets.entry(node).or_default().push(i);
        }
    }
    let index: BTreeMap<ElementId, usize> = elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id, i))
        .collect();
    let mut linked = BTreeMap::<usize, Vec<usize>>::new();
    for (i, e) in elements.iter().enumerate() {
        if let Model::Heat { source } = e.model {
            let &j = index.get(&source).ok_or(Error::UnknownPort)?;
            if elements[j].model.loss(0.).is_none() {
                return Err(Error::InvalidModel);
            }
            linked.entry(i).or_default().push(j);
            linked.entry(j).or_default().push(i);
        }
        if let Model::Controlled { source, .. } = e.model {
            let &j = index.get(&source).ok_or(Error::UnknownPort)?;
            if !elements[j].model.controls() {
                return Err(Error::InvalidModel);
            }
            linked.entry(i).or_default().push(j);
            linked.entry(j).or_default().push(i);
        }
        if let Model::Regulator { input, .. } = e.model {
            let &j = index.get(&input).ok_or(Error::UnknownPort)?;
            if j == i {
                return Err(Error::InvalidModel);
            }
            linked.entry(i).or_default().push(j);
            linked.entry(j).or_default().push(i);
        }
    }
    let mut refs = references.iter().copied().collect::<BTreeSet<_>>();
    if refs.len() != references.len() || refs.iter().any(|r| !nets.contains_key(r)) {
        return Err(Error::UnknownPort);
    }
    let mut result = Vec::new();
    while let Some((&root, _)) = nets.first_key_value() {
        let mut pending = vec![root];
        let mut edges = BTreeSet::new();
        let mut reference = None;
        while let Some(node) = pending.pop() {
            if let Some(neighbors) = nets.remove(&node) {
                if refs.remove(&node) && reference.replace(node).is_some() {
                    return Err(Error::MultipleReferences);
                }
                for i in neighbors {
                    if edges.insert(i) {
                        let e = elements[i];
                        pending.extend([e.a, e.b]);
                        for &j in linked.get(&i).into_iter().flatten() {
                            pending.extend([elements[j].a, elements[j].b]);
                        }
                    }
                }
            }
        }
        let reference = reference.ok_or(Error::MissingReference(root))?;
        let mut parts: Vec<_> = edges.into_iter().map(|i| elements[i]).collect();
        parts.sort_by_key(|e| e.id);
        result.push(Group::new(authority, revision, reference, &parts, links)?);
    }
    Ok(result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Port {
    id: ElementId,
    a: Option<usize>,
    b: Option<usize>,
    branch: Option<usize>,
}
impl Port {
    fn voltage(self, x: &[f64]) -> f64 {
        self.a.map_or(0., |i| x[i]) - self.b.map_or(0., |i| x[i])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    authority: u64,
    reference: Node,
    nodes: Vec<Node>,
    ports: Vec<Port>,
    models: Vec<Model>,
    couplings: Vec<coupled::Coupling>,
    revision: u64,
    time: u64,
    next_step: u64,
    step_limit_ns: u64,
    x: Vec<f64>,
    equilibrium: Option<Vec<f64>>,
    asleep: bool,
    pending: Option<step::Pending>,
}
pub struct Group {
    state: State,
    plan: Plan,
    fired: Vec<Fired>,
}

impl Group {
    fn new(
        authority: u64,
        revision: u64,
        reference: Node,
        parts: &[Element],
        links: &[coupled::Coupling],
    ) -> Result<Self, Error> {
        let nodes: Vec<_> = parts
            .iter()
            .flat_map(|e| [e.a, e.b])
            .filter(|&n| n != reference)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut n = nodes.len();
        let mut ports = vec![];
        for e in parts {
            let branch = e.model.branch().then(|| {
                n += 1;
                n - 1
            });
            ports.push(Port {
                id: e.id,
                a: nodes.binary_search(&e.a).ok(),
                b: nodes.binary_search(&e.b).ok(),
                branch,
            });
        }
        if n > 512 || parts.len() > 4096 || links.len() > 16 || !links.is_empty() && n > 64 {
            return Err(Error::ResourceLimit);
        }
        let mut graph = vec![BTreeSet::new(); n];
        for p in &ports {
            for i in [p.a, p.b, p.branch].into_iter().flatten() {
                graph[i].extend(
                    [p.a, p.b, p.branch]
                        .into_iter()
                        .flatten()
                        .filter(|&j| i != j),
                );
            }
        }
        let mut injected = BTreeSet::new();
        for (p, e) in ports.iter().zip(parts) {
            if let Model::Heat { source } = e.model {
                if !injected.insert(source) {
                    return Err(Error::Unsupported("this electrical loss already supplies heat"));
                }
                let k = ports
                    .iter()
                    .position(|q| q.id == source)
                    .ok_or(Error::UnknownPort)?;
                if parts[k].model.loss(0.).is_none() {
                    return Err(Error::InvalidModel);
                }
                let q = ports[k];
                for i in [p.a, p.b].into_iter().flatten() {
                    for j in [q.a, q.b].into_iter().flatten() {
                        if i != j {
                            graph[i].insert(j);
                            graph[j].insert(i);
                        }
                    }
                }
            }
            if let Model::Controlled { source, .. } = e.model {
                let k = ports
                    .iter()
                    .position(|q| q.id == source)
                    .ok_or(Error::UnknownPort)?;
                if !parts[k].model.controls() {
                    return Err(Error::InvalidModel);
                }
                let q = ports[k];
                let sensed: Vec<usize> = match q.branch {
                    Some(branch) => vec![branch],
                    None => [q.a, q.b].into_iter().flatten().collect(),
                };
                for i in [p.a, p.b].into_iter().flatten() {
                    for &j in &sensed {
                        if i != j {
                            graph[i].insert(j);
                            graph[j].insert(i);
                        }
                    }
                }
            }
            if let Model::Regulator { input, .. } = e.model {
                let k = ports
                    .iter()
                    .position(|q| q.id == input)
                    .ok_or(Error::UnknownPort)?;
                let q = ports[k];
                if let Some(i) = p.branch {
                    for j in [q.a, q.b].into_iter().flatten() {
                        graph[i].insert(j);
                        graph[j].insert(i);
                    }
                }
            }
        }
        let plan = Plan::new(graph);
        let mut state = State {
            authority,
            reference,
            nodes,
            ports,
            couplings: links.to_vec(),
            models: parts.iter().map(|e| e.model).collect(),
            time: 0,
            revision,
            next_step: 1000,
            step_limit_ns: u64::MAX,
            x: vec![0.; n],
            equilibrium: None,
            asleep: false,
            pending: None,
        };
        for &link in links {
            link.validate(&state)?;
        }
        let initial = state
            .models
            .iter()
            .map(|&m| match m {
                Model::Capacitor { initial_volts, .. } => initial_volts,
                Model::Inductor { initial_amps, .. } => initial_amps,
                _ => 0.,
            })
            .collect::<Vec<_>>();
        step::initialize(&plan, &mut state, &initial)?;
        Ok(Self {
            plan,
            state,
            fired: Vec::new(),
        })
    }
    pub fn get_state(&self) -> State {
        self.state.clone()
    }
    pub fn limit_step_ns(&mut self, limit: u64) -> Result<(), Error> {
        if limit == 0 {
            return Err(Error::TimeResolution);
        }
        if self.state.time != 0 || self.state.pending.is_some() {
            return Err(Error::IncompatibleState);
        }
        self.state.step_limit_ns = limit;
        Ok(())
    }

    pub fn set_state(&mut self, snapshot: &State) -> Result<(), Error> {
        let s = &self.state;
        if (s.authority, s.reference) != (snapshot.authority, snapshot.reference)
            || s.nodes != snapshot.nodes
            || s.ports != snapshot.ports
            || !s
                .models
                .iter()
                .zip(&snapshot.models)
                .all(|(a, b)| std::mem::discriminant(a) == std::mem::discriminant(b))
        {
            return Err(Error::IncompatibleState);
        }
        if !snapshot.couplings.is_empty() && self.unknowns() > 64 {
            return Err(Error::ResourceLimit);
        }
        for &link in &snapshot.couplings {
            link.validate(snapshot)?;
        }
        self.state = snapshot.clone();
        Ok(())
    }
    pub fn revision(&self) -> u64 {
        self.state.revision
    }
    pub fn time_ns(&self) -> u64 {
        self.state.time
    }
    pub fn quiescent(&self) -> bool {
        self.state.asleep
    }
    pub fn unknowns(&self) -> usize {
        self.state.x.len()
    }
    pub fn retained_bytes(&self) -> usize {
        let s = &self.state;
        self.plan.bytes()
            + s.nodes.capacity() * size_of::<Node>()
            + s.ports.capacity() * size_of::<Port>()
            + s.models.capacity() * size_of::<Model>()
            + s.couplings.capacity() * size_of::<coupled::Coupling>()
            + self.fired.capacity() * size_of::<Fired>()
            + s.pending.as_ref().map_or(0, step::Pending::retained_bytes)
            + (s.x.capacity() + s.equilibrium.as_ref().map_or(0, Vec::capacity)) * size_of::<f64>()
    }
    fn rewires(model: Model, present: Model) -> bool {
        matches!(
            (model, present),
            (Model::Controlled { source: a, .. }, Model::Controlled { source: b, .. })
                | (Model::Regulator { input: a, .. }, Model::Regulator { input: b, .. })
                if a != b
        )
    }
    fn port(&self, id: ElementId) -> Result<usize, Error> {
        self.state
            .ports
            .binary_search_by_key(&id, |p| p.id)
            .map_err(|_| Error::UnknownPort)
    }
    pub fn volts(&self, node: Node) -> Result<f64, Error> {
        Ok(self.state.node(node)?.map_or(0., |i| self.state.x[i]))
    }
    pub fn dc_across(&self, node: Node) -> Result<Option<f64>, Error> {
        let at = self.state.node(node)?;
        Ok(self
            .state
            .equilibrium
            .as_ref()
            .map(|values| at.map_or(0., |i| values[i])))
    }
    pub fn amps(&self, id: ElementId) -> Result<f64, Error> {
        self.amps_at(id, &self.state.x)
    }
    pub fn regulator_mode(&self, id: ElementId, dc: bool) -> Result<Option<RegulatorMode>, Error> {
        let i = self.port(id)?;
        let Model::Regulator { input, law } = self.state.models[i] else {
            return Err(Error::InvalidModel);
        };
        let x: &[f64] = if dc {
            match &self.state.equilibrium {
                Some(x) => x,
                None => return Ok(None),
            }
        } else {
            &self.state.x
        };
        let p = self.state.ports[i];
        let q = self.state.ports[self.port(input)?];
        let branch = p.branch.ok_or(Error::InvalidModel)?;
        Ok(Some(law.mode(p.voltage(x), q.voltage(x), -x[branch])))
    }
    pub fn dc_amps(&self, id: ElementId) -> Result<Option<f64>, Error> {
        self.port(id)?;
        match &self.state.equilibrium {
            None => Ok(None),
            Some(x) => self.amps_at(id, x).map(Some),
        }
    }
    fn amps_at(&self, id: ElementId, x: &[f64]) -> Result<f64, Error> {
        let i = self.port(id)?;
        let p = self.state.ports[i];
        if let Some(j) = p.branch {
            return Ok(x[j]);
        }
        let v = p.voltage(x);
        if let Model::Heat { source } = self.state.models[i] {
            let k = self.port(source)?;
            let q = self.state.ports[k];
            return self.state.models[k]
                .loss(q.voltage(x))
                .map(|(loss, _)| loss)
                .ok_or(Error::InvalidModel);
        }
        if let Model::Controlled { source, gain } = self.state.models[i] {
            return Ok(gain * self.amps_at(source, x)?);
        }
        Ok(match self.state.models[i] {
            Model::Resistor { ohms } => v / ohms,
            Model::Current { amps } => amps,
            Model::Switch {
                closed,
                on_ohms,
                off_ohms,
            } => v / if closed { on_ohms } else { off_ohms },
            Model::Diode {
                saturation_amps,
                thermal_volts,
            } => saturation_amps * (v / thermal_volts).exp_m1(),
            _ => unreachable!(),
        })
    }
    pub fn edit(&mut self, revision: u64, id: ElementId, model: Model) -> Result<(), Error> {
        if revision != self.state.revision {
            return Err(Error::Stale);
        }
        let i = self.port(id)?;
        if !model.valid()
            || std::mem::discriminant(&model) != std::mem::discriminant(&self.state.models[i])
            || (matches!(model, Model::Heat { .. }) && model != self.state.models[i])
            || Self::rewires(model, self.state.models[i])
        {
            return Err(Error::InvalidModel);
        }
        let mut s = self.get_state();
        let base = s.storage(&s.x);
        s.models[i] = model;
        s.revision = revision.checked_add(1).ok_or(Error::ResourceLimit)?;
        step::initialize(&self.plan, &mut s, &base)?;
        self.state = s;
        Ok(())
    }
    pub fn edit_next(&mut self, revision: u64, id: ElementId, model: Model) -> Result<(), Error> {
        if revision != self.state.revision {
            return Err(Error::Stale);
        }
        let i = self.port(id)?;
        if !model.valid()
            || std::mem::discriminant(&model) != std::mem::discriminant(&self.state.models[i])
            || (matches!(model, Model::Heat { .. }) && model != self.state.models[i])
            || Self::rewires(model, self.state.models[i])
        {
            return Err(Error::InvalidModel);
        }
        let mut s = self.get_state();
        s.models[i] = model;
        s.revision = revision.checked_add(1).ok_or(Error::ResourceLimit)?;
        step::restage(&self.plan, &mut s);
        self.state = s;
        Ok(())
    }
    pub fn fingerprint(&self) -> u64 {
        self.state.fingerprint()
    }
    pub fn watts(&self, id: ElementId) -> Result<f64, Error> {
        let i = self.port(id)?;
        let p = self.state.ports[i];
        let v = p.voltage(&self.state.x);
        if matches!(self.state.models[i], Model::Heat { .. }) {
            return self.amps(id);
        }
        if let Some((loss, _)) = self.state.models[i].loss(v) {
            return Ok(loss);
        }
        Ok(v * self.amps(id)?)
    }
    pub fn edit_batch(
        &mut self,
        revision: u64,
        changes: &[(ElementId, Model)],
    ) -> Result<(), Error> {
        if revision != self.state.revision {
            return Err(Error::StaleRevision {
                expected: self.state.revision,
                found: revision,
            });
        }
        let mut named = BTreeSet::new();
        for &(id, _) in changes {
            if !named.insert(id) {
                return Err(Error::DuplicateInBatch(id));
            }
        }
        let mut s = self.get_state();
        let base = s.storage(&s.x);
        for &(id, model) in changes {
            let i =
                s.ports
                    .binary_search_by_key(&id, |p| p.id)
                    .map_err(|_| Error::BatchRejected {
                        element: id,
                        reason: "no such element in this group",
                    })?;
            if !model.valid() {
                return Err(Error::BatchRejected {
                    element: id,
                    reason: "invalid value",
                });
            }
            if std::mem::discriminant(&model) != std::mem::discriminant(&s.models[i]) {
                return Err(Error::BatchRejected {
                    element: id,
                    reason: "impossible state transfer between model kinds",
                });
            }
            if matches!(model, Model::Heat { .. }) && model != s.models[i] {
                return Err(Error::BatchRejected {
                    element: id,
                    reason: "a heat source may not be rebound",
                });
            }
            if Self::rewires(model, s.models[i]) {
                return Err(Error::BatchRejected {
                    element: id,
                    reason: "a controlled source may change its gain, not its controller",
                });
            }
            s.models[i] = model;
        }
        s.revision = revision.checked_add(1).ok_or(Error::ResourceLimit)?;
        step::initialize(&self.plan, &mut s, &base)?;
        self.state = s;
        Ok(())
    }
}

impl State {
    fn node(&self, id: Node) -> Result<Option<usize>, Error> {
        if id == self.reference {
            return Ok(None);
        }
        self.nodes
            .binary_search(&id)
            .map(Some)
            .map_err(|_| Error::UnknownPort)
    }
    fn storage(&self, x: &[f64]) -> Vec<f64> {
        self.ports
            .iter()
            .zip(&self.models)
            .map(|(p, m)| match m {
                Model::Capacitor { .. } => p.voltage(x),
                Model::Inductor { .. } => x[p.branch.unwrap()],
                _ => 0.,
            })
            .collect()
    }
}

impl State {
    pub fn fingerprint(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325_u64;
        let mut put = |word: u64| {
            for byte in word.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
            }
        };
        for word in [
            self.authority,
            self.reference,
            self.revision,
            self.time,
            self.next_step,
            self.step_limit_ns,
            u64::from(self.asleep),
            self.nodes.len() as u64,
            self.ports.len() as u64,
        ] {
            put(word);
        }
        for &link in &self.couplings {
            link.fingerprint(&mut put);
        }
        for &n in &self.nodes {
            put(n);
        }
        for (p, m) in self.ports.iter().zip(&self.models) {
            put(p.id);
            for j in [p.a, p.b, p.branch] {
                put(j.map_or(u64::MAX, |v| v as u64));
            }
            let (tag, a, b, c) = match *m {
                Model::Resistor { ohms } => (0, ohms, 0., 0),
                Model::Voltage { volts } => (1, volts, 0., 0),
                Model::Current { amps } => (2, amps, 0., 0),
                Model::Capacitor {
                    farads,
                    initial_volts,
                } => (3, farads, initial_volts, 0),
                Model::Inductor {
                    henries,
                    initial_amps,
                } => (4, henries, initial_amps, 0),
                Model::Diode {
                    saturation_amps,
                    thermal_volts,
                } => (5, saturation_amps, thermal_volts, 0),
                Model::Switch {
                    closed,
                    on_ohms,
                    off_ohms,
                } => (6, on_ohms, off_ohms, u64::from(closed)),
                Model::Heat { source } => (7, 0., 0., source),
                Model::Controlled { source, gain } => (8, gain, 0., source),
                Model::Regulator { input, .. } => (9, 0., 0., input),
            };
            put(tag);
            put(a.to_bits());
            put(b.to_bits());
            put(c);
            if let Model::Regulator { law, .. } = *m {
                for word in law.words() {
                    put(word.to_bits());
                }
            }
        }
        put(u64::from(self.equilibrium.is_some()));
        for x in self.x.iter().chain(self.equilibrium.iter().flatten()) {
            put(x.to_bits());
        }
        put(u64::from(self.pending.is_some()));
        if let Some(pending) = &self.pending {
            pending.fingerprint(&mut put);
        }
        hash
    }
}
