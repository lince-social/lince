pub mod recipe;
pub mod replay;
mod adapters;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_kernel::master::{Authority, DeviceTime, DomainId, Timing};
use lince_kernel::ports::{Bench, DeviceId, Direction, End, Interface, Kind, Port, Refused};
use lince_kernel::{Causality, PortId, Stamp, Stepping, Value};
use lince_network_solver::domains::Domain;

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Positive,
    Negated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Marked {
    Injected,
    ExternallySupplied,
    Hypothetical,
}

impl Marked {
    pub fn label(self) -> &'static str {
        match self {
            Marked::Injected => "injected",
            Marked::ExternallySupplied => "externally supplied",
            Marked::Hypothetical => "hypothetical",
        }
    }
}

#[derive(Clone, Debug)]
pub struct NodeSpec {
    pub device: DeviceId,
    pub name: String,
    pub interface: Arc<Interface>,
    pub model_hash: String,
    pub owns_inertia: BTreeSet<String>,
    pub prescribed: bool,
}

impl NodeSpec {
    pub fn new(device: DeviceId, name: &str, interface: Arc<Interface>, model_hash: &str) -> NodeSpec {
        NodeSpec {
            device,
            name: name.to_string(),
            interface,
            model_hash: model_hash.to_string(),
            owns_inertia: BTreeSet::new(),
            prescribed: false,
        }
    }

    pub fn imposed(mut self) -> NodeSpec {
        self.prescribed = true;
        self
    }

    pub fn owning(mut self, inertia: &str) -> NodeSpec {
        self.owns_inertia.insert(inertia.to_string());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: End,
    pub to: End,
    pub units: String,
    pub sign: Sign,
    pub frame: String,
    pub sample_ns: u64,
    pub delay_ns: u64,
    pub marked: Option<Marked>,
}

impl Edge {
    pub fn new(from: End, to: End, units: &str, sample_ns: u64) -> Edge {
        Edge {
            from,
            to,
            units: units.to_string(),
            sign: Sign::Positive,
            frame: "device".to_string(),
            sample_ns,
            delay_ns: 0,
            marked: None,
        }
    }

    pub fn mark(mut self, marked: Marked) -> Edge {
        self.marked = Some(marked);
        self
    }

    pub fn negated(mut self) -> Edge {
        self.sign = Sign::Negated;
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<NodeSpec>,
    pub edges: Vec<Edge>,
    pub assembly: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgePreview {
    pub from: String,
    pub to: String,
    pub units: String,
    pub sign: Sign,
    pub frame: String,
    pub sample_ns: u64,
    pub delay_ns: u64,
    pub marked: Option<Marked>,
    pub summary: String,
}

pub fn preview(graph: &Graph) -> Vec<EdgePreview> {
    let names: BTreeMap<DeviceId, &NodeSpec> =
        graph.nodes.iter().map(|n| (n.device, n)).collect();
    graph
        .edges
        .iter()
        .map(|edge| {
            let from = end_name(&names, edge.from);
            let to = end_name(&names, edge.to);
            let sign = match edge.sign {
                Sign::Positive => "as written",
                Sign::Negated => "negated",
            };
            let marked = edge
                .marked
                .map(|m| format!(" · {}", m.label()))
                .unwrap_or_default();
            EdgePreview {
                summary: format!(
                    "{from} → {to} · {} · {sign} · {} frame · every {} ns · delay {} ns{marked}",
                    edge.units, edge.frame, edge.sample_ns, edge.delay_ns
                ),
                from,
                to,
                units: edge.units.clone(),
                sign: edge.sign,
                frame: edge.frame.clone(),
                sample_ns: edge.sample_ns,
                delay_ns: edge.delay_ns,
                marked: edge.marked,
            }
        })
        .collect()
}

fn end_name(names: &BTreeMap<DeviceId, &NodeSpec>, end: End) -> String {
    match names.get(&end.device) {
        Some(node) => match node.interface.port(end.port) {
            Some(port) => format!("{}.{}", node.name, port.name),
            None => format!("{}.#{}", node.name, end.port),
        },
        None => format!("device {}.#{}", end.device.0, end.port),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Ports {
        refused: Refused,
        endpoints: Vec<String>,
    },
    Unknown { end: String },
    Device { name: String, why: String },
    Writer {
        to: String,
        writer: String,
        second: String,
    },
    Inertia {
        inertia: String,
        owner: String,
        second: String,
    },
    Cycle { path: Vec<String> },
    OpenReturn { domain: &'static str, node: Vec<String> },
    StaleCheckpoint {
        what: &'static str,
        expected: String,
        found: String,
    },
    Sampling { edge: String, why: String },
    Launch { ends: Vec<String>, why: String },
}

impl Refusal {
    pub fn ends(&self) -> Vec<String> {
        match self {
            Refusal::Ports { endpoints, .. } => endpoints.clone(),
            Refusal::Unknown { end } | Refusal::Sampling { edge: end, .. } => vec![end.clone()],
            Refusal::Device { name, .. } => vec![name.clone()],
            Refusal::Writer { to, writer, second } => {
                vec![to.clone(), writer.clone(), second.clone()]
            }
            Refusal::Inertia {
                inertia,
                owner,
                second,
            } => vec![inertia.clone(), owner.clone(), second.clone()],
            Refusal::Cycle { path } | Refusal::OpenReturn { node: path, .. } => path.clone(),
            Refusal::StaleCheckpoint { .. } => Vec::new(),
            Refusal::Launch { ends, .. } => ends.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Journalled {
    pub at_ns: u64,
    pub microstep: u32,
    pub edge: usize,
    pub value: f64,
    pub marked: Option<Marked>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    pub model_hash: String,
    pub assembly_hash: String,
    pub at_ns: u64,
}

#[derive(Clone, Debug)]
pub struct Compiled {
    pub revision: u64,
    pub nodes: Vec<lince_kernel::ports::Node>,
    pub groups: Vec<Vec<DeviceId>>,
    pub order: Vec<DeviceId>,
    pub writers: BTreeMap<End, End>,
    pub inertia_owners: BTreeMap<String, DeviceId>,
    pub model_hash: String,
    pub assembly_hash: String,
    pub edges: usize,
    pub journal: Vec<Journalled>,
    pub prescribed: BTreeSet<DeviceId>,
    pub marks: BTreeMap<Marked, Vec<String>>,
}

impl Compiled {
    pub fn admits(&self, checkpoint: &Checkpoint) -> Result<(), Refusal> {
        if checkpoint.model_hash != self.model_hash {
            return Err(Refusal::StaleCheckpoint {
                what: "model",
                expected: self.model_hash.clone(),
                found: checkpoint.model_hash.clone(),
            });
        }
        if checkpoint.assembly_hash != self.assembly_hash {
            return Err(Refusal::StaleCheckpoint {
                what: "assembly",
                expected: self.assembly_hash.clone(),
                found: checkpoint.assembly_hash.clone(),
            });
        }
        Ok(())
    }

    pub fn accept_input(&mut self, entry: Journalled) -> Result<(), Error> {
        if let Some(last) = self.journal.last() {
            if (entry.at_ns, entry.microstep) < (last.at_ns, last.microstep) {
                return Err(Error::Refused(format!(
                    "an input at {} ns microstep {} arrived after {} ns microstep {}; the clock \
                     authority orders the journal",
                    entry.at_ns, entry.microstep, last.at_ns, last.microstep
                )));
            }
        }
        if entry.edge >= self.edges {
            return Err(Error::Refused(format!(
                "input edge {} is not one of this graph's {} edges",
                entry.edge, self.edges
            )));
        }
        if let Some(marked) = entry.marked {
            self.marks
                .entry(marked)
                .or_default()
                .push(format!("input on edge {} at {} ns", entry.edge, entry.at_ns));
        }
        self.journal.push(entry);
        Ok(())
    }

    pub fn is_prescribed(&self) -> bool {
        !self.prescribed.is_empty()
    }
}

pub fn compile(graph: &Graph) -> Result<Compiled, Vec<Refusal>> {
    let mut refusals = Vec::new();
    let names: BTreeMap<DeviceId, &NodeSpec> =
        graph.nodes.iter().map(|n| (n.device, n)).collect();
    if names.len() != graph.nodes.len() {
        refusals.push(Refusal::Device {
            name: "graph".to_string(),
            why: "one device identity appears twice".to_string(),
        });
    }

    let mut inertia_owners: BTreeMap<String, DeviceId> = BTreeMap::new();
    for node in &graph.nodes {
        for inertia in &node.owns_inertia {
            if let Some(first) = inertia_owners.insert(inertia.clone(), node.device) {
                refusals.push(Refusal::Inertia {
                    inertia: inertia.clone(),
                    owner: names.get(&first).map_or_else(
                        || format!("device {}", first.0),
                        |n| n.name.clone(),
                    ),
                    second: node.name.clone(),
                });
            }
        }
    }

    let mut frames = BTreeMap::new();
    for edge in &graph.edges {
        let kind = names
            .get(&edge.from.device)
            .and_then(|n| n.interface.port(edge.from.port))
            .map(|p| p.kind.clone());
        if let Some(Kind::Signal(lince_kernel::ports::Data::Real(unit)) | Kind::Stream(unit)) = &kind
            && edge.units != *unit
        {
            refusals.push(Refusal::Launch {
                ends: vec![end_name(&names, edge.from), end_name(&names, edge.to)],
                why: format!("The writer declares {unit}, but the connection states {}.", edge.units),
            });
        }
        if matches!(&kind, Some(Kind::Signal(lince_kernel::ports::Data::Real(_))))
            && let Some(prior) = frames.insert(edge.from, &edge.frame)
            && prior != &edge.frame {
            refusals.push(Refusal::Launch{
                ends:vec![end_name(&names,edge.from),end_name(&names,edge.to)],
                why:format!("The writer is already in frame {prior}. Supply an explicit transform to {}.",edge.frame),
            });
        }
        match kind {
            Some(Kind::Terminal(_)) if edge.sample_ns != 0 || edge.delay_ns != 0 => refusals.push(Refusal::Sampling {
                edge: end_name(&names, edge.from),
                why: "a terminal shares a node at every instant and takes neither sampling nor delay"
                    .to_string(),
            }),
            Some(Kind::Signal(lince_kernel::ports::Data::Bool) | Kind::Stream(_))
                if edge.sign == Sign::Negated => refusals.push(Refusal::Launch {
                    ends: vec![end_name(&names, edge.from), end_name(&names, edge.to)],
                    why: "A truth value or frame timestamp cannot be negated.".into(),
                }),
            _ if edge.sample_ns.checked_add(edge.delay_ns).is_none() => refusals.push(Refusal::Launch {
                ends: vec![end_name(&names, edge.from), end_name(&names, edge.to)],
                why: "Exchange and delay exceed the clock range.".into(),
            }),
            None => refusals.push(Refusal::Unknown {
                end: end_name(&names, edge.from),
            }),
            _ => (),
        }
    }

    let mut bench = Bench::new();
    let mut assigned: BTreeMap<DeviceId, DeviceId> = BTreeMap::new();
    for node in &graph.nodes {
        match bench.add(&node.name, Arc::clone(&node.interface)) {
            Ok(id) => {
                assigned.insert(node.device, id);
            }
            Err(refused) => refusals.push(Refusal::Ports {
                endpoints: refused.endpoints(),
                refused,
            }),
        }
    }
    let mut writers: BTreeMap<End, End> = BTreeMap::new();
    for edge in &graph.edges {
        let (Some(&from_device), Some(&to_device)) = (
            assigned.get(&edge.from.device),
            assigned.get(&edge.to.device),
        ) else {
            refusals.push(Refusal::Unknown {
                end: end_name(&names, edge.to),
            });
            continue;
        };
        let from = End {
            device: from_device,
            port: edge.from.port,
        };
        let to = End {
            device: to_device,
            port: edge.to.port,
        };
        let physical = names.get(&edge.from.device)
            .and_then(|n| n.interface.port(edge.from.port))
            .is_some_and(|p| matches!(p.kind,Kind::Terminal(_)));
        if edge.frame.trim().is_empty() || edge.units.trim().is_empty()
            || (physical && edge.sign == Sign::Negated) {
            refusals.push(Refusal::Launch {
                ends: vec![end_name(&names,edge.from),end_name(&names,edge.to)],
                why: "Declare units and a shared frame. Physical terminals use the signed node convention.".into(),
            });
            continue;
        }
        if !physical && let Some(existing) = writers.insert(edge.to, edge.from) {
            if existing != edge.from {
                refusals.push(Refusal::Writer {
                    to: end_name(&names, edge.to),
                    writer: end_name(&names, existing),
                    second: end_name(&names, edge.from),
                });
                continue;
            }
        }
        let checked = bench.check(from, to, edge.sample_ns.saturating_add(edge.delay_ns));
        match checked {
            Ok(proposal) => {
                if !physical && proposal.connection.from!=from {
                    refusals.push(Refusal::Launch {
                        ends: vec![end_name(&names,edge.from),end_name(&names,edge.to)],
                        why: "A directed binding must start at the writer and end at the reader.".into(),
                    });
                    continue;
                }
                if let Err(refused) = bench.accept(&proposal) {
                    refusals.push(Refusal::Ports {
                        endpoints: refused.endpoints(),
                        refused,
                    });
                }
            }
            Err(refused) => refusals.push(Refusal::Ports {
                endpoints: refused.endpoints(),
                refused,
            }),
        }
    }

    let mut nodes = bench.nodes();
    let connected: BTreeSet<End> = nodes.iter().flat_map(|n| n.ends.iter().copied()).collect();
    for node in &graph.nodes {
        let Some(&device) = assigned.get(&node.device) else {
            continue;
        };
        let terminals: Vec<&Port> = node
            .interface
            .ports
            .iter()
            .filter(|p| matches!(p.kind, Kind::Terminal(_)))
            .collect();
        if !terminals
            .iter()
            .any(|p| connected.contains(&End { device, port: p.id }))
        {
            continue;
        }
        for port in terminals.iter().filter(|p| p.required) {
            let end = End {
                device,
                port: port.id,
            };
            if !connected.contains(&end) {
                refusals.push(Refusal::OpenReturn {
                    domain: match &port.kind {
                        Kind::Terminal(domain) => domain.ports().name,
                        _ => Domain::Electrical.ports().name,
                    },
                    node: vec![bench.name(end), node.name.clone()],
                });
            }
        }
    }

    if !refusals.is_empty() {
        return Err(refusals);
    }
    let identities: BTreeMap<_,_> = assigned.iter().map(|(local,kernel)| (*kernel,*local)).collect();
    for node in &mut nodes {
        for end in &mut node.ends {end.device = identities[&end.device];}
    }
    let groups = solver_groups(names.keys().copied(),&nodes);
    let order = causal_order(graph, &names);
    let mut marks: BTreeMap<Marked, Vec<String>> = BTreeMap::new();
    for edge in &graph.edges {
        if let Some(marked) = edge.marked {
            marks.entry(marked).or_default().push(format!(
                "{} → {}",
                end_name(&names, edge.from),
                end_name(&names, edge.to)
            ));
        }
    }
    Ok(Compiled {
        revision: bench.revision(),
        nodes,
        groups,
        order,
        writers,
        inertia_owners,
        model_hash: model_digest(graph),
        assembly_hash: assembly_digest(graph),
        edges: graph.edges.len(),
        journal: Vec::new(),
        prescribed: graph
            .nodes
            .iter()
            .filter(|n| n.prescribed)
            .map(|n| n.device)
            .collect(),
        marks,
    })
}

fn solver_groups(devices: impl Iterator<Item=DeviceId>, nodes: &[lince_kernel::ports::Node]) -> Vec<Vec<DeviceId>> {
    let mut neighbors:BTreeMap<_,Vec<_>> = devices.map(|id|(id,Vec::new())).collect();
    for node in nodes {
        if let Some(first)=node.ends.first() {
            for end in node.ends.iter().skip(1) {
                neighbors.entry(first.device).or_default().push(end.device);
                neighbors.entry(end.device).or_default().push(first.device);
            }
        }
    }
    let mut groups=Vec::new();
    while let Some(id)=neighbors.keys().next().copied() {
        let mut pending=vec![id];
        let mut group=Vec::new();
        while let Some(id)=pending.pop(){
            if let Some(members)=neighbors.remove(&id){
                pending.extend(members);
                group.push(id);
            }
        }
        group.sort_unstable();
        groups.push(group);
    }
    groups
}

fn causal_order(graph: &Graph, names: &BTreeMap<DeviceId, &NodeSpec>) -> Vec<DeviceId> {
    let mut incoming: BTreeMap<DeviceId, BTreeSet<DeviceId>> =
        names.keys().map(|&d| (d, BTreeSet::new())).collect();
    for edge in graph.edges.iter().filter(|e| e.sample_ns == 0 && e.delay_ns == 0) {
        if edge.from.device != edge.to.device && names.get(&edge.from.device)
            .and_then(|n|n.interface.port(edge.from.port))
            .is_some_and(|p|p.direction==Direction::Out) {
            incoming
                .entry(edge.to.device)
                .or_default()
                .insert(edge.from.device);
        }
    }
    let mut order = Vec::new();
    let mut placed: BTreeSet<DeviceId> = BTreeSet::new();
    while order.len() < incoming.len() {
        let ready: Vec<DeviceId> = incoming
            .iter()
            .filter(|(device, before)| {
                !placed.contains(device) && before.iter().all(|b| placed.contains(b))
            })
            .map(|(device, _)| *device)
            .collect();
        if ready.is_empty() {
            order.extend(incoming.keys().filter(|d| !placed.contains(d)).copied());
            break;
        }
        for device in ready {
            placed.insert(device);
            order.push(device);
        }
    }
    order
}

fn model_digest(graph: &Graph) -> String {
    digest(graph.nodes.iter().map(|n| n.model_hash.as_str()))
}

fn assembly_digest(graph: &Graph) -> String {
    let mut parts = vec![graph.assembly.clone()];
    for node in &graph.nodes {
        parts.push(format!("{:?} {:?} {:?} {:?} {}", node.device, node.name, node.interface,
            node.owns_inertia, node.prescribed));
    }
    parts.extend(graph.edges.iter().map(|edge| format!("{edge:?}")));
    digest(parts.iter().map(String::as_str))
}

pub struct Launched {
    pub authority: Authority,
    pub domains: BTreeMap<DeviceId, DomainId>,
    pub ports: BTreeMap<End, (DomainId, PortId)>,
}

impl std::fmt::Debug for Launched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Launched")
            .field("authority", &self.authority)
            .field("domains", &self.domains)
            .field("ports", &self.ports)
            .finish()
    }
}

impl Launched {
    pub fn schedule(
        &mut self,
        at_ns: u64,
        source: &str,
        to: End,
        value: Value,
        occurrence: &str,
    ) -> Result<Stamp, Error> {
        let &(domain, port) = self.ports.get(&to).ok_or_else(|| {
            Error::Refused(format!(
                "device {} port {} is not a signal port of this run",
                to.device.0, to.port
            ))
        })?;
        let source = self.authority.source(source);
        self.authority
            .schedule(at_ns, source, domain, port, value, occurrence)
            .map_err(|e| Error::Refused(e.to_string()))
    }

    pub fn output(&self, from: End) -> Option<Value> {
        let &(domain, port) = self.ports.get(&from)?;
        self.authority.master().domain(domain)?.output(port)
    }

    pub fn watch(&mut self, from: End, name: &str) -> Result<(), Error> {
        let &(domain, port) = self.ports.get(&from).ok_or_else(|| {
            Error::Refused(format!(
                "device {} port {} is not a signal port of this run",
                from.device.0, from.port
            ))
        })?;
        self.authority
            .watch(domain, port, name)
            .map_err(|e| Error::Refused(e.to_string()))
    }

    pub fn device_times(&self) -> BTreeMap<DeviceId, DeviceTime> {
        self.domains
            .iter()
            .filter_map(|(&device, &domain)| {
                self.authority
                    .device_time(domain)
                    .ok()
                    .map(|time| (device, time))
            })
            .collect()
    }

    pub fn timing(&self, devices: &[DeviceId], difference_ns: u64) -> Result<Timing, Error> {
        let domains = devices
            .iter()
            .map(|device| {
                self.domains.get(device).copied().ok_or_else(|| {
                    Error::Refused(format!("device {} is not part of this run", device.0))
                })
            })
            .collect::<Result<Vec<DomainId>, Error>>()?;
        self.authority
            .timing(&domains, difference_ns)
            .map_err(|e| Error::Refused(e.to_string()))
    }
}

impl Compiled {
    pub fn launch(
        &self,
        graph: &Graph,
        adapters: BTreeMap<DeviceId, Box<dyn Stepping + Send>>,
    ) -> Result<Launched, Vec<Refusal>> {
        self.launch_named(graph, adapters, &BTreeMap::new())
    }

    pub fn launch_named(
        &self,
        graph: &Graph,
        adapters: BTreeMap<DeviceId, Box<dyn Stepping + Send>>,
        local_names: &BTreeMap<End, String>,
    ) -> Result<Launched, Vec<Refusal>> {
        let names: BTreeMap<DeviceId, &NodeSpec> =
            graph.nodes.iter().map(|n| (n.device, n)).collect();
        for (what, expected, found) in [
            ("model", &self.model_hash, model_digest(graph)),
            ("assembly", &self.assembly_hash, assembly_digest(graph)),
        ] {
            if *expected != found {
                return Err(vec![Refusal::StaleCheckpoint {
                    what,
                    expected: expected.clone(),
                    found,
                }]);
            }
        }
        let mut refusals = Vec::new();
        let mut authority = Authority::new(&self.assembly_hash);
        let (domains, ports) = adapters::install(self,graph,adapters,local_names,&mut authority,&mut refusals);
        if !refusals.is_empty() {return Err(refusals)}
        for edge in &graph.edges {
            let ends = vec![end_name(&names, edge.from), end_name(&names, edge.to)];
            let kind = names
                .get(&edge.from.device)
                .and_then(|n| n.interface.port(edge.from.port))
                .map(|p| p.kind.clone());
            let why = match kind {
                Some(Kind::Terminal(_)) => {
                    if domains.get(&edge.from.device) != domains.get(&edge.to.device) {
                        Some(
                            "terminals of two separate solvers: a connected circuit is one \
                             solver group, so these devices need one adapter"
                                .to_string(),
                        )
                    } else {
                        None
                    }
                }
                Some(Kind::Signal(_)) => adapters::connect(&mut authority, &ports, edge, false).err(),
                Some(Kind::Stream(_)) => adapters::connect(&mut authority, &ports, edge, true).err(),
                None => Some("the graph names a port its interface does not have".to_string()),
            };
            if let Some(why) = why {
                refusals.push(Refusal::Launch { ends, why });
            }
        }
        if !refusals.is_empty() {
            return Err(refusals);
        }
        Ok(Launched {
            authority,
            domains,
            ports,
        })
    }
}

fn digest<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Imbalance {
    pub supplied_j: f64,
    pub delivered_j: f64,
    pub dissipated_j: f64,
    pub residual_j: f64,
    pub tolerance_j: f64,
    pub double_counted: bool,
}

impl Imbalance {
    pub fn reason(&self) -> String {
        if self.double_counted {
            format!(
                "{} J supplied against {} J delivered and {} J dissipated: {} J more leaves the \
                 boundary than enters it, which is what counting a thermal input twice looks like",
                self.supplied_j,
                self.delivered_j,
                self.dissipated_j,
                -self.residual_j
            )
        } else {
            format!(
                "{} J supplied against {} J delivered and {} J dissipated leaves {} J \
                 unaccounted, past the {} J bound",
                self.supplied_j,
                self.delivered_j,
                self.dissipated_j,
                self.residual_j,
                self.tolerance_j
            )
        }
    }
}

pub fn balance(
    supplied_j: f64,
    delivered_j: f64,
    dissipated_j: f64,
    tolerance_j: f64,
) -> Result<(), Imbalance> {
    let residual_j = supplied_j - delivered_j - dissipated_j;
    if residual_j.abs() <= tolerance_j.abs() && residual_j.is_finite() {
        return Ok(());
    }
    Err(Imbalance {
        supplied_j,
        delivered_j,
        dissipated_j,
        residual_j,
        tolerance_j,
        double_counted: residual_j < 0.0,
    })
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Term {
    pub name: String,
    pub joules: f64,
    pub uncertainty_j: f64,
}

impl Term {
    pub fn new(name: &str, joules: f64, uncertainty_j: f64) -> Term {
        Term {
            name: name.to_owned(),
            joules,
            uncertainty_j,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub boundary: String,
    pub interval_s: (f64, f64),
    pub supplied: Vec<Term>,
    pub stored_change: Vec<Term>,
    pub work: Vec<Term>,
    pub losses: Vec<Term>,
    pub into_thermal: Vec<String>,
    pub thermal_inputs: Vec<String>,
    pub numerical_tolerance_j: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closure {
    Numerical,
    WithinUncertainty,
    Open,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub residual_j: f64,
    pub numerical_tolerance_j: f64,
    pub uncertainty_j: f64,
    pub closure: Closure,
    pub carried: Vec<String>,
}

impl Budget {
    pub fn check(&self) -> Result<Checked, String> {
        if self.boundary.trim().is_empty() || self.supplied.is_empty() {
            return Err("State the energy boundary and supplied energy".into());
        }
        let (from, to) = self.interval_s;
        if !(from.is_finite() && to.is_finite() && to > from) {
            return Err(format!("{}: {from}–{to} s is no interval", self.boundary));
        }
        let all = self
            .supplied
            .iter()
            .chain(&self.stored_change)
            .chain(&self.work)
            .chain(&self.losses);
        for term in all {
            if term.name.trim().is_empty() {
                return Err(format!("{}: name every energy term", self.boundary));
            }
            if !term.joules.is_finite() || !term.uncertainty_j.is_finite() || term.uncertainty_j < 0. {
                return Err(format!("{}: {} is not a finite energy", self.boundary, term.name));
            }
        }
        if !self.numerical_tolerance_j.is_finite() || self.numerical_tolerance_j < 0. {
            return Err(format!("{}: the numerical tolerance is not finite", self.boundary));
        }
        let mut names = BTreeSet::new();
        for loss in &self.losses {
            if !names.insert(loss.name.as_str()) {
                return Err(format!("{}: duplicate loss {}", self.boundary, loss.name));
            }
        }
        for list in [&self.into_thermal, &self.thermal_inputs] {
            let mut seen = BTreeSet::new();
            for name in list {
                if !names.contains(name.as_str()) || !seen.insert(name) {
                    return Err(format!("{}: unknown or repeated thermal loss {name}", self.boundary));
                }
            }
        }
        for loss in &self.losses {
            let given = self.thermal_inputs.contains(&loss.name);
            let carried = self.into_thermal.contains(&loss.name);
            if given && !carried {
                return Err(format!(
                    "{}: {} is counted as a loss and given to the thermal model as heat: it \
                     would be counted twice; say that it enters the thermal model",
                    self.boundary, loss.name
                ));
            }
            if carried && !given {
                return Err(format!(
                    "{}: {} is said to enter the thermal model, which was not given it as heat",
                    self.boundary, loss.name
                ));
            }
        }
        let sum = |terms: &[Term], counted: &dyn Fn(&Term) -> bool| -> f64 {
            terms.iter().filter(|t| counted(t)).map(|t| t.joules).sum()
        };
        let every = |_: &Term| true;
        let counted_loss = |t: &Term| !self.into_thermal.contains(&t.name);
        let residual_j = sum(&self.supplied, &every)
            - sum(&self.stored_change, &every)
            - sum(&self.work, &every)
            - sum(&self.losses, &counted_loss);
        let uncertainty_j = self
            .supplied
            .iter()
            .chain(&self.stored_change)
            .chain(&self.work)
            .chain(self.losses.iter().filter(|t| counted_loss(t)))
            .map(|t| t.uncertainty_j * t.uncertainty_j)
            .sum::<f64>()
            .sqrt();
        if !residual_j.is_finite() || !uncertainty_j.is_finite() {
            return Err(format!("{}: the energy totals overflowed", self.boundary));
        }
        let closure = if residual_j.abs() <= self.numerical_tolerance_j {
            Closure::Numerical
        } else if residual_j.abs() <= 2. * uncertainty_j {
            Closure::WithinUncertainty
        } else {
            Closure::Open
        };
        Ok(Checked {
            residual_j,
            numerical_tolerance_j: self.numerical_tolerance_j,
            uncertainty_j,
            closure,
            carried: self
                .losses
                .iter()
                .filter(|t| !counted_loss(t))
                .map(|t| t.name.clone())
                .collect(),
        })
    }
}

impl Checked {
    pub fn text(&self) -> String {
        let verdict = match self.closure {
            Closure::Numerical => "closes within the numerical tolerance",
            Closure::WithinUncertainty => {
                "closes within twice the measurement uncertainty only, not the numerical tolerance"
            }
            Closure::Open => "does not close: energy is unaccounted for",
        };
        let carried = if self.carried.is_empty() {
            String::new()
        } else {
            format!(" · not counted again, in the thermal model: {}", self.carried.join(", "))
        };
        format!(
            "residual {:.6} J beside tolerance {:.6} J and uncertainty {:.6} J: {verdict}{carried}",
            self.residual_j, self.numerical_tolerance_j, self.uncertainty_j
        )
    }
}

pub type Interpolation = crate::study::Interpolation;

#[derive(Clone, Debug, PartialEq)]
pub struct RunMetadata {
    pub source: String,
    pub revision: u32,
    pub clock_origin: String,
    pub interpolation: Interpolation,
    pub assumptions: BTreeMap<String, f64>,
    pub absolute_error: BTreeMap<String, f64>,
}

impl RunMetadata {
    pub fn write(&self) -> Vec<u8> {
        let mut members = vec![
            format!("\"source\":{}", json_text(&self.source)),
            format!("\"revision\":{}", self.revision),
            format!("\"clock_origin\":{}", json_text(&self.clock_origin)),
            format!(
                "\"interpolation\":{}",
                json_text(match self.interpolation {
                    Interpolation::Constant => "constant",
                    Interpolation::Linear => "linear",
                })
            ),
        ];
        for (name, value) in &self.assumptions {
            members.push(format!("{}:{value}", json_text(name)));
        }
        for (name, value) in &self.absolute_error {
            members.push(format!("\"absolute_error_{name}\":{value}"));
        }
        format!("{{{}}}\n", members.join(",")).into_bytes()
    }
}

fn json_text(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub columns: Vec<String>,
    pub units: Vec<String>,
    pub rows: Vec<(u64, Vec<f64>)>,
    pub metadata: RunMetadata,
}

impl Trace {
    pub fn to_csv(&self) -> Vec<u8> {
        let mut out = String::from("time_ns");
        for (name, unit) in self.columns.iter().zip(&self.units) {
            out.push(',');
            out.push_str(&format!("{name}_{unit}"));
        }
        out.push('\n');
        for (at_ns, values) in &self.rows {
            out.push_str(&at_ns.to_string());
            for value in values {
                out.push(',');
                out.push_str(&value.to_string());
            }
            out.push('\n');
        }
        out.into_bytes()
    }

    pub fn from_csv(bytes: &[u8], metadata: RunMetadata) -> Result<Trace, Error> {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| Error::Package(format!("trace is not UTF-8: {e}")))?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let header = lines
            .next()
            .ok_or_else(|| Error::Package("trace has no header".to_string()))?;
        let mut fields = header.trim().split(',').map(str::trim);
        match fields.next() {
            Some("time_ns") => (),
            other => {
                return Err(Error::Package(format!(
                    "trace: the first column is time_ns; found {}",
                    other.unwrap_or("nothing")
                )));
            }
        }
        let mut columns = Vec::new();
        let mut units = Vec::new();
        for field in fields {
            let (name, unit) = field.rsplit_once('_').ok_or_else(|| {
                Error::Package(format!(
                    "trace column {field} has no unit; headers are name_unit"
                ))
            })?;
            if name.is_empty() || unit.is_empty() {
                return Err(Error::Package(format!(
                    "trace column {field} has no unit; headers are name_unit"
                )));
            }
            columns.push(name.to_string());
            units.push(unit.to_string());
        }
        let mut rows = Vec::new();
        for (number, line) in lines.enumerate() {
            let mut cells = line.trim().split(',').map(str::trim);
            let at_ns: u64 = cells
                .next()
                .unwrap_or_default()
                .parse()
                .map_err(|_| {
                    Error::Package(format!(
                        "trace line {}: the stamp is integer nanoseconds",
                        number + 2
                    ))
                })?;
            let values: Vec<f64> = cells
                .map(|c| {
                    c.parse::<f64>().map_err(|_| {
                        Error::Package(format!("trace line {}: {c} is not a number", number + 2))
                    })
                })
                .collect::<Result<_, Error>>()?;
            if values.len() != columns.len() {
                return Err(Error::Package(format!(
                    "trace line {}: {} values for {} columns",
                    number + 2,
                    values.len(),
                    columns.len()
                )));
            }
            if rows
                .last()
                .is_some_and(|(previous, _): &(u64, Vec<f64>)| *previous >= at_ns)
            {
                return Err(Error::Package(format!(
                    "trace line {}: stamps are strictly increasing",
                    number + 2
                )));
            }
            rows.push((at_ns, values));
        }
        Ok(Trace {
            columns,
            units,
            rows,
            metadata,
        })
    }

    pub fn energy_j(&self, volts: &str, amps: &str) -> Result<f64, Error> {
        let v = self.column(volts)?;
        let a = self.column(amps)?;
        let mut joules = 0.0;
        for pair in self.rows.windows(2) {
            let seconds = (pair[1].0 - pair[0].0) as f64 * 1e-9;
            let start = pair[0].1[v] * pair[0].1[a];
            let power = match self.metadata.interpolation {
                Interpolation::Constant => start,
                Interpolation::Linear => (start + pair[1].1[v] * pair[1].1[a]) / 2.0,
            };
            joules += power * seconds;
        }
        Ok(joules)
    }

    fn column(&self, name: &str) -> Result<usize, Error> {
        self.columns
            .iter()
            .position(|c| c == name)
            .ok_or_else(|| Error::Refused(format!("the trace has no {name} column")))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigitalEdge {
    pub at_ns: u64,
    pub signal: String,
    pub high: bool,
}

pub fn to_vcd(edges: &[DigitalEdge]) -> Vec<u8> {
    let signals: BTreeSet<&str> = edges.iter().map(|e| e.signal.as_str()).collect();
    let symbols: BTreeMap<&str, char> = signals
        .iter()
        .enumerate()
        .map(|(index, name)| (*name, (b'!' + (index % 90) as u8) as char))
        .collect();
    let mut out = String::from("$timescale 1ns $end\n$scope module coupled $end\n");
    for name in &signals {
        out.push_str(&format!("$var wire 1 {} {name} $end\n", symbols[name]));
    }
    out.push_str("$upscope $end\n$enddefinitions $end\n");
    let mut ordered: Vec<&DigitalEdge> = edges.iter().collect();
    ordered.sort_by_key(|e| (e.at_ns, e.signal.as_str()));
    let mut at = None;
    for edge in ordered {
        if at != Some(edge.at_ns) {
            out.push_str(&format!("#{}\n", edge.at_ns));
            at = Some(edge.at_ns);
        }
        out.push_str(&format!(
            "{}{}\n",
            u8::from(edge.high),
            symbols[edge.signal.as_str()]
        ));
    }
    out.into_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeRolling {
    pub radius_m: f64,
    pub track_m: f64,
    pub left_rad_s: f64,
    pub right_rad_s: f64,
    pub seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travelled {
    pub distance_m: f64,
    pub yaw_rad: f64,
    pub prescribed: bool,
}

impl FreeRolling {
    pub fn travel(&self) -> Travelled {
        let left = self.left_rad_s * self.radius_m;
        let right = self.right_rad_s * self.radius_m;
        Travelled {
            distance_m: (left + right) / 2.0 * self.seconds,
            yaw_rad: (right - left) / self.track_m * self.seconds,
            prescribed: true,
        }
    }
}
