//! Stage 17's graph compiler onto [`lince_kernel::ports`]: one experiment across the machine.
//!
//! A [`Graph`] names the devices of a coupled experiment and the edges between their ports. Every
//! edge states its **units, sign, frame and sampling interval before it is connected**
//! ([`preview`]), because those four are exactly what a silent mismatch hides.
//!
//! **What `compile` checks, before anything executes.**
//!
//! - *Terminal groups.* Terminals joined by edges form a node: the across value is shared and the
//!   signed through values sum to zero. A **node with no return is rejected**: a supply that
//!   reaches a load and never comes back is not a circuit.
//! - *Causal dependencies.* Closed physical circuits stay legal — a loop of terminals is the
//!   domain solver's business — while an **instantaneous cycle of directed signals is refused**,
//!   named port by port. That distinction is the whole reason terminals and signals are separate
//!   port kinds.
//! - *Unique writers.* One writer per signal input, and **one owner per inertia**: two models
//!   both integrating the same mass is caught here, before dispatch, not discovered in a
//!   disagreeing trace.
//! - *One clock authority.* No device holds a clock of its own: the run's one master, through
//!   [`Compiled::launch`], schedules every device, so step, batch and checkpoint replay agree on
//!   the order of events.
//!
//! A failed connection is reported at **both** ends ([`Refusal::ends`]), never at one.
//!
//! **The input sequence is journalled** ([`Compiled::journal`]) and **checkpoints are invalidated
//! on a changed model or assembly hash** ([`Compiled::admits`]): a checkpoint records exact
//! solver, model and input compatibility, and when it cannot be used a fresh run from the recipe
//! is offered instead of a silent reuse.
//!
//! **The one clock is the kernel's master.** [`Compiled::launch`] puts every device's solver
//! adapter (its [`Stepping`] implementation, kept beside its solver) on one
//! [`lince_kernel::master::Authority`], which owns the one [`lince_kernel::Master`] of the run.
//! Each signal end resolves by its port's name to the adapter's local port index, with the
//! causality the interface declares, and each direct signal edge becomes one master wire, checked
//! again by the master. The authority stamps every scheduled input with its nanosecond,
//! microstep and source, journals it as delivered, and refuses a checkpoint whose model or
//! assembly digest is no longer the run's. The assembly digest ([`Graph::assembly`] with every
//! device and every edge as connected) changes whenever the wiring does. Exchange adapters implement sign,
//! sampling and transport delay. Stream endpoints exchange capture timestamps only.
//!
//! **Prescribed is not powered.** [`NodeSpec::prescribed`] marks an imposed motion — a wheel
//! turned at a stated speed on a test stand — and such a study is never reported as powered
//! travel. The work the stand absorbs is accounted for separately.
//!
//! **Marks travel with the numbers.** [`Marked`] labels an injected signal, externally supplied
//! energy and a hypothetical material property wherever they appear, so a report can never
//! present a hypothesis as a measurement.
//!
//! **Energy is balanced explicitly** ([`balance`]). Supplied, delivered and dissipated are
//! compared over the same boundary and interval, and a double-counted thermal input — an
//! electrical loss entered once as a loss and again as a heat input — produces a named balance
//! failure rather than disappearing into the residual.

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

/// Which way an edge carries its quantity relative to the writing port's convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// As the writer states it.
    Positive,
    /// Negated on arrival: the reader's convention is the opposite one.
    Negated,
}

/// What a value is, where it is not a plain measurement of this design.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Marked {
    /// Supplied by the experiment rather than produced by the model.
    Injected,
    /// Energy crossing the boundary from outside the accounted system.
    ExternallySupplied,
    /// A material property assumed for the study, not measured.
    Hypothetical,
}

impl Marked {
    /// How it is said in a report.
    pub fn label(self) -> &'static str {
        match self {
            Marked::Injected => "injected",
            Marked::ExternallySupplied => "externally supplied",
            Marked::Hypothetical => "hypothetical",
        }
    }
}

/// One device of the experiment.
#[derive(Clone, Debug)]
pub struct NodeSpec {
    /// The identity the graph's edges use. Mapped onto the bench's own ids by [`compile`].
    pub device: DeviceId,
    /// The device's name on the bench; names are distinct.
    pub name: String,
    pub interface: Arc<Interface>,
    /// The digest of the model this device runs. A change invalidates checkpoints.
    pub model_hash: String,
    /// The inertias this device integrates, by name. Each has exactly one owner.
    pub owns_inertia: BTreeSet<String>,
    /// `true` when this device imposes a motion rather than producing one. A prescribed study is
    /// never reported as powered travel.
    pub prescribed: bool,
}

impl NodeSpec {
    /// A device that produces its own motion.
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

    /// The same device, imposing its motion.
    pub fn imposed(mut self) -> NodeSpec {
        self.prescribed = true;
        self
    }

    /// The same device, owning one inertia.
    pub fn owning(mut self, inertia: &str) -> NodeSpec {
        self.owns_inertia.insert(inertia.to_string());
        self
    }
}

/// One connection of the experiment, with everything a person must see before accepting it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: End,
    pub to: End,
    /// The unit the value crosses in.
    pub units: String,
    pub sign: Sign,
    /// The coordinate frame the value is stated in, for a vector quantity.
    pub frame: String,
    /// Zero carries each change. A positive interval samples at the next boundary.
    pub sample_ns: u64,
    /// Transport delay applied after sampling.
    pub delay_ns: u64,
    /// What this value is, where it is not a measurement of this design.
    pub marked: Option<Marked>,
}

impl Edge {
    /// A plain signal edge sampled every `sample_ns`.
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

    /// The same edge, marked.
    pub fn mark(mut self, marked: Marked) -> Edge {
        self.marked = Some(marked);
        self
    }

    /// The same edge, with the reader's opposite convention.
    pub fn negated(mut self) -> Edge {
        self.sign = Sign::Negated;
        self
    }
}

/// The devices of one coupled experiment and the edges between their ports.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<NodeSpec>,
    pub edges: Vec<Edge>,
    /// The digest of the assembly revision the experiment was built on. With every device and
    /// edge it makes [`Compiled::assembly_hash`].
    pub assembly: String,
}

/// One edge as it reads before it is connected: units, sign, frame and sampling interval.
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
    /// One line, for the Inspector.
    pub summary: String,
}

/// What every edge of `graph` would join, and how. Nothing is connected.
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

/// Why a graph may not run. Every variant names the ends at fault, both of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The port check refused the connection. Carries that refusal and its endpoints.
    Ports {
        refused: Refused,
        endpoints: Vec<String>,
    },
    /// The graph names a device or port the bench does not have.
    Unknown { end: String },
    /// Two devices declared the same name, or one device twice.
    Device { name: String, why: String },
    /// An input with two writers, named with both of them.
    Writer {
        to: String,
        writer: String,
        second: String,
    },
    /// One inertia with two owners, detected before dispatch.
    Inertia {
        inertia: String,
        owner: String,
        second: String,
    },
    /// A zero-delay loop of directed signals, port by port.
    Cycle { path: Vec<String> },
    /// A physical node with no return path.
    OpenReturn { domain: &'static str, node: Vec<String> },
    /// A checkpoint whose model or assembly hash no longer matches.
    StaleCheckpoint {
        what: &'static str,
        expected: String,
        found: String,
    },
    /// A signal edge with no exchange interval, or a terminal edge given one.
    Sampling { edge: String, why: String },
    /// The compiled graph cannot stand on the master as it is: a missing or mismatched solver
    /// adapter, or a connection the master does not carry. Names the ends at fault.
    Launch { ends: Vec<String>, why: String },
}

impl Refusal {
    /// The endpoints at fault, each once, in the order the refusal says them. A failed connection
    /// is shown at both of its ends.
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

/// One accepted input, as the journal records it.
#[derive(Clone, Debug, PartialEq)]
pub struct Journalled {
    /// Simulated time, integer nanoseconds.
    pub at_ns: u64,
    /// The microstep within that instant: the order of simultaneous inputs.
    pub microstep: u32,
    /// Which edge of the graph carried it.
    pub edge: usize,
    pub value: f64,
    pub marked: Option<Marked>,
}

/// A checkpoint's compatibility: the exact model and assembly it was taken on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// The digests of every device's model, in device order.
    pub model_hash: String,
    /// The digest of the assembly the graph was compiled from.
    pub assembly_hash: String,
    /// The simulated instant it holds.
    pub at_ns: u64,
}

/// A graph that may run: its nodes, its accepted connections and the one clock that drives them.
#[derive(Clone, Debug)]
pub struct Compiled {
    /// The bench revision the connections were accepted at.
    pub revision: u64,
    /// The physical nodes the terminals formed.
    pub nodes: Vec<lince_kernel::ports::Node>,
    /// All devices joined by physical terminals must be stepped together.
    /// Directed signals and observation streams never merge solver groups.
    pub groups: Vec<Vec<DeviceId>>,
    /// The devices in causal order: a writer before every reader it has no delay to.
    pub order: Vec<DeviceId>,
    /// Signal input to the one end that writes it.
    pub writers: BTreeMap<End, End>,
    /// Inertia to the one device that integrates it.
    pub inertia_owners: BTreeMap<String, DeviceId>,
    /// Digest over every device's model hash, in device order.
    pub model_hash: String,
    /// Digest over the assembly the graph came from.
    pub assembly_hash: String,
    /// How many edges the graph declared, so a journalled input can name one of them.
    pub edges: usize,
    /// The accepted input sequence, in the order the clock delivered it.
    pub journal: Vec<Journalled>,
    /// Which devices impose a motion. A study with any of these is a prescribed study.
    pub prescribed: BTreeSet<DeviceId>,
    /// Everything in this run that is injected, externally supplied or hypothetical.
    pub marks: BTreeMap<Marked, Vec<String>>,
}

impl Compiled {
    /// Whether a checkpoint may be resumed. A changed model or assembly hash invalidates it; the
    /// recipe can still be run afresh.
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

    /// Record one accepted input in the journal, in clock order.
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

    /// Whether this is a prescribed study. A prescribed result is never reported as powered
    /// travel: the imposed motion and the work the stand absorbs are stated separately.
    pub fn is_prescribed(&self) -> bool {
        !self.prescribed.is_empty()
    }
}

/// Compile a coupled experiment.
///
/// Every check runs before anything executes, and every refusal is collected rather than the
/// first one returned, so a person sees the whole set at once.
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

    // One owner per inertia, before dispatch.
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
    // Only directed edges may wait.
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

    // The port check: kinds, domains, directions, units, writers and zero-delay signal cycles.
    // Terminal loops stay legal there; a signal cycle does not.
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

    // Terminal groups: at a physical node the across value is shared and the signed through
    // values sum to zero, which only holds when the circuit closes. A device whose supply
    // terminal is joined and whose required return is not is an open return, and it is rejected
    // here rather than discovered as a non-converging solve.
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
            // Nothing of this device is wired at all: that is an unused device, not a half
            // circuit, and the clock simply never calls it.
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
    // Bench::add numbers from one. The graph may be sparse or zero based.
    let identities: BTreeMap<_,_> = assigned.iter().map(|(local,kernel)| (*kernel,*local)).collect();
    for node in &mut nodes {
        for end in &mut node.ends {end.device = identities[&end.device];}
    }
    let groups = solver_groups(names.keys().copied(),&nodes);
    // Causal order: a writer before every reader it reaches with no delay. The port check already
    // refused a zero-delay cycle, so this terminates.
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
            // Unreachable while the port check refuses zero-delay cycles; placing the rest in
            // device order keeps the result total rather than panicking.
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

/// The digest over every device's model hash, in device order.
fn model_digest(graph: &Graph) -> String {
    digest(graph.nodes.iter().map(|n| n.model_hash.as_str()))
}

/// The digest over the assembly revision, every device by name and interface, and every edge as
/// connected: rewiring, renaming or re-timing any of them changes it.
fn assembly_digest(graph: &Graph) -> String {
    let mut parts = vec![graph.assembly.clone()];
    for node in &graph.nodes {
        parts.push(format!("{:?} {:?} {:?} {:?} {}", node.device, node.name, node.interface,
            node.owns_inertia, node.prescribed));
    }
    // End IDs are unambiguous even when dotted device and port names
    // happen to produce the same human-readable label.
    parts.extend(graph.edges.iter().map(|edge| format!("{edge:?}")));
    digest(parts.iter().map(String::as_str))
}

/// A compiled experiment standing on the one clock authority: every device one domain of its
/// master, every direct signal edge one master wire.
pub struct Launched {
    pub authority: Authority,
    /// Each device's domain on the master.
    pub domains: BTreeMap<DeviceId, DomainId>,
    /// Each signal end's local port index on its device's adapter.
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
    /// Schedules `value` at `at_ns` for the input `to` of the graph, from the source called
    /// `source`, through the one clock authority.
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

    /// The current value of the output `from` of the graph.
    pub fn output(&self, from: End) -> Option<Value> {
        let &(domain, port) = self.ports.get(&from)?;
        self.authority.master().domain(domain)?.output(port)
    }

    /// Watches the output `from` of the graph as the signal `name`: the one clock records each
    /// change with the stamp that made it ([`Authority::samples`]).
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

    /// How each device's cycles map to the run's clock, by the graph's device identity.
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

    /// Whether comparing event times of `devices` that lie `difference_ns` apart has evidence:
    /// each device's domain must declare a timebase finer than the difference.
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
    /// Stands the compiled graph on one clock authority. `adapters` holds each device's solver
    /// adapter by the graph's device identity; the graph must be the one compiled, unchanged.
    ///
    /// Every refusal is collected: a missing or unused adapter, a signal port the adapter lacks
    /// or declares the other way, terminals of two separate solvers (one connected circuit is one
    /// solver group), and invalid exchanges. A wire refused by the master is
    /// named the same way.
    pub fn launch(
        &self,
        graph: &Graph,
        adapters: BTreeMap<DeviceId, Box<dyn Stepping + Send>>,
    ) -> Result<Launched, Vec<Refusal>> {
        self.launch_named(graph, adapters, &BTreeMap::new())
    }

    /// Local names adapt a placement's interface to a solver. Neither
    /// assembly keys nor physical terminal IDs are rewritten.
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
                        // Inside one solver: the solver closes the node itself.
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
    // Byte by byte: the digest crate's output array states no hex formatting of its own, and the
    // two-digit form is what every other digest in this workspace is written as.
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An energy balance that did not close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Imbalance {
    pub supplied_j: f64,
    pub delivered_j: f64,
    pub dissipated_j: f64,
    /// `supplied − delivered − dissipated`. Negative means more left the boundary than entered.
    pub residual_j: f64,
    pub tolerance_j: f64,
    /// `true` when more energy leaves than enters, which is what a double-counted thermal input
    /// looks like: an electrical loss entered once as a loss and again as a heat input.
    pub double_counted: bool,
}

impl Imbalance {
    /// How it is said in a report.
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

/// Compare supplied energy with what was delivered and what was dissipated, over the same
/// boundary and interval.
///
/// A residual within `tolerance_j` closes. Anything else is a named failure: an electrical loss
/// that also entered the thermal model is counted twice, and that must surface as an explicit
/// balance failure rather than being absorbed into the residual.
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

/// One term of an energy budget, joules, with its one-sigma uncertainty.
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

/// Energy over one boundary and one interval (17, "Compare supplied energy with stored energy
/// changes, useful mechanical work and losses over the same boundary and interval. Avoid
/// counting electrical losses a second time when they enter the thermal model. Inspect residuals
/// beside numerical tolerances and measurement uncertainty.").
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    /// What the boundary encloses, in a builder's words.
    pub boundary: String,
    /// The interval, seconds from the run's origin.
    pub interval_s: (f64, f64),
    pub supplied: Vec<Term>,
    /// Changes of stored energy inside the boundary: charge, kinetic, thermal.
    pub stored_change: Vec<Term>,
    /// Useful mechanical work done across the boundary.
    pub work: Vec<Term>,
    pub losses: Vec<Term>,
    /// The losses whose heat enters the thermal model, by name: inside the boundary they are
    /// already in its stored change and its own losses, so they are not counted again.
    pub into_thermal: Vec<String>,
    /// The heat inputs the thermal model was given, by name.
    pub thermal_inputs: Vec<String>,
    /// The solver's own tolerance on the residual, joules.
    pub numerical_tolerance_j: f64,
}

/// How a budget's residual closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closure {
    /// Within the numerical tolerance.
    Numerical,
    /// Beyond the numerical tolerance, within twice the combined measurement uncertainty: the
    /// numbers do not contradict each other, and they do not confirm each other either.
    WithinUncertainty,
    /// Beyond both: energy is unaccounted for.
    Open,
}

/// A budget checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// supplied − stored change − work − counted losses.
    pub residual_j: f64,
    pub numerical_tolerance_j: f64,
    /// The combined one-sigma uncertainty of every counted term.
    pub uncertainty_j: f64,
    pub closure: Closure,
    /// The losses not counted again because their heat entered the thermal model.
    pub carried: Vec<String>,
}

impl Budget {
    /// The residual beside the numerical tolerance and the measurement uncertainty. Refused, by
    /// name, when a loss is counted as a loss and also given to the thermal model as heat, when a
    /// loss said to enter the thermal model is not among its heat inputs, or when a number is not
    /// finite or the interval is empty.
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
    /// The verdict in a builder's words.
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

/// How samples between stated instants are read in an exported trace.
pub type Interpolation = crate::study::Interpolation;

/// What a run was, beside its numbers: where the trace came from, which revision, what instant
/// zero is, how to read between samples, which properties were assumed and how far each column
/// may be wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct RunMetadata {
    /// "synthetic", "solver", "measured".
    pub source: String,
    pub revision: u32,
    /// What instant zero is: "run start".
    pub clock_origin: String,
    pub interpolation: Interpolation,
    /// The model assumptions this run rests on, by name: `loop_ohm`, a hypothetical conductivity.
    pub assumptions: BTreeMap<String, f64>,
    /// The absolute error bound of each reported quantity, by name.
    pub absolute_error: BTreeMap<String, f64>,
}

impl RunMetadata {
    /// The run metadata as UTF-8 JSON, one line, with a trailing newline.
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

/// One exported numeric trace: `name_unit` columns over integer-nanosecond stamps.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    /// The column names, without their unit suffix, in file order.
    pub columns: Vec<String>,
    /// The unit of each column, in the same order.
    pub units: Vec<String>,
    /// One row per stamp: the time in nanoseconds and one value per column.
    pub rows: Vec<(u64, Vec<f64>)>,
    pub metadata: RunMetadata,
}

impl Trace {
    /// The trace as UTF-8 CSV with `name_unit` headers and a trailing newline. The first column
    /// is always `time_ns`.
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

    /// Read a trace, enforcing the `name_unit` header convention.
    ///
    /// A header with no unit suffix is refused by name: a column of bare numbers cannot be
    /// compared with a prediction, and guessing its unit is exactly the mistake the convention
    /// exists to prevent.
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

    /// The energy a power column carries over the whole trace, joules, under the trace's own
    /// interpolation. `volts` and `amps` name two of its columns.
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

/// One digital edge of a VCD export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigitalEdge {
    pub at_ns: u64,
    pub signal: String,
    pub high: bool,
}

/// The digital edges as a VCD body: one `$var` per signal, then the edges in time order.
///
/// Both edges of a short pulse are emitted even when they fall between two mechanical updates,
/// and the stamps survive a checkpoint replay because they are recorded in nanoseconds rather
/// than in frames.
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

/// Two wheels of equal radius on a common axle, turned at stated speeds with ideal rolling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeRolling {
    /// Wheel radius, metres.
    pub radius_m: f64,
    /// Track width between the two wheels, metres.
    pub track_m: f64,
    /// Left and right wheel speeds, radians per second.
    pub left_rad_s: f64,
    pub right_rad_s: f64,
    /// How long the speeds are held, seconds.
    pub seconds: f64,
}

/// What a free-rolling interval moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travelled {
    /// Distance along the heading, metres.
    pub distance_m: f64,
    /// Heading change, radians.
    pub yaw_rad: f64,
    /// Always `true` here: an imposed speed is prescribed motion, never powered travel, and the
    /// work the stand absorbs is accounted for separately.
    pub prescribed: bool,
}

impl FreeRolling {
    /// The travel and yaw of one interval at the stated speeds.
    ///
    /// With two 50 mm wheels 200 mm apart turned at 2 rad/s for one second this is 100 mm of
    /// straight travel and no yaw change. An aligned passive caster carries load and imposes no
    /// constraint on either number.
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
