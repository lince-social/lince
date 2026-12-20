//! The selected assembly as one coupled experiment (17, "Generalize Laboratory's device ports and
//! motor examples to the selected assembly. Resolve stable interface identities through
//! `lince_kernel::ports`. Group connected physical terminals into solver nodes. At an electrical
//! node share voltage and balance signed currents. Reject an open return. Keep closed physical
//! circuits legal while refusing instantaneous cycles of directed signals.").
//!
//! [`Session::assembly_experiment`] reads the working branch's design as it is: every keyed
//! device occurrence is one device of a [`coupled::Graph`], named by its placement key and carrying
//! the kernel interface [`crate::endpoints::devices`] translates from its typed ports, so its
//! identity is the key, never a position. Every mated connector of `assembly/connectors.json` is
//! expanded contact by contact ([`crate::port_bench`]) and each contact pair whose two sides are
//! keyed devices with that port becomes one edge: a terminal pair joins at every instant (no
//! exchange interval), a signal pair runs from the side that writes to the side that reads,
//! directly. A terminal one of the device's connectors carries as a supply's `return` is required
//! of it, so a device whose supply is joined and whose return is not is an open return. A
//! contact that cannot become an edge (no partner, no key, no such port, two writers' sides or
//! two readers') is listed in [`AssemblyExperiment::skipped`] with why, never guessed.
//!
//! [`AssemblyExperiment::compile`] is [`coupled::compile`]: the terminals joined form the solver
//! nodes, each sharing its across value with the signed through values summing to zero; a device
//! whose supply is joined and whose required return is not is refused as an open return; a loop of
//! terminals is legal; a zero-delay cycle of directed signals is refused port by port.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_kernel::ports::{DeviceId, Direction, End, Kind};

use crate::Error;
use crate::connectors::{Connectors, Role};
use crate::coupled::{self, Compiled, Edge, Graph, NodeSpec, Refusal};
use crate::session::{Session, revision_of};

/// The selected assembly's coupled graph, and what of its wiring could not become an edge.
#[derive(Clone, Debug)]
pub struct AssemblyExperiment {
    pub graph: Graph,
    /// Each contact left out, with why.
    pub skipped: Vec<String>,
}

impl Session {
    /// The design's keyed devices and mated contacts as one coupled graph, on the revision the
    /// working branch's sources make now.
    pub fn assembly_experiment(&self) -> Result<AssemblyExperiment, Error> {
        let doc = self.scene();
        let set = Connectors::read_or_empty(self.bytes_of(crate::connectors::PATH))?;
        let devices = crate::endpoints::devices(doc)?;
        let bench = crate::port_bench::build(doc, &set)?;
        let by_slot: BTreeMap<_, _> = devices
            .iter()
            .map(|d| (d.slot, d))
            .collect();
        let mut graph = Graph {
            nodes: devices
                .iter()
                .map(|d| {
                    let design = doc.placements.get(&d.slot).map(|p| p.definition);
                    let definition = design.map_or_else(String::new, |k| format!("{k:?}"));
                    // A terminal any of the device's connectors carries as a supply's return is
                    // required: joined supply, unjoined return is an open return.
                    let returns: BTreeSet<&str> = set
                        .connectors
                        .iter()
                        .filter(|c| Some(c.design) == design)
                        .flat_map(|c| c.contacts.iter())
                        .filter(|contact| contact.role == Role::Return)
                        .map(|contact| contact.port.as_str())
                        .collect();
                    let mut interface = (*d.interface).clone();
                    for port in &mut interface.ports {
                        if matches!(port.kind, Kind::Terminal(_)) && returns.contains(port.name.as_str()) {
                            port.required = true;
                        }
                    }
                    NodeSpec::new(d.id, &d.key, Arc::new(interface), &definition)
                })
                .collect(),
            edges: Vec::new(),
            assembly: revision_of(self.project(), self.entry(), self.sources()).0,
        };
        let mut skipped: Vec<String> = bench
            .unkeyed
            .iter()
            .map(|u| format!("{} has no placement key, so it is no device of the experiment", u.definition))
            .collect();
        // Dots may occur on either side of a displayed key.port. Use the
        // mating slot to select a device before removing its exact prefix.
        let resolve = |slot, named: &str| -> Result<(DeviceId, u16, Direction, Kind), String> {
            let device = by_slot.get(&slot)
                .ok_or_else(|| format!("{named} belongs to no keyed device"))?;
            let key = &device.key;
            let name = named.strip_prefix(key.as_str()).and_then(|s| s.strip_prefix('.'))
                .ok_or_else(|| format!("{named} belongs to no port of {key}"))?;
            let port = device.interface.find(name)
                .ok_or_else(|| format!("{key} declares no port {name}"))?;
            Ok((device.id, port.id, port.direction, port.kind.clone()))
        };
        for mated in &bench.matings {
            for contact in &mated.contacts {
                let label = format!(
                    "contact {} of {} on {}",
                    contact.number, mated.mating.connector, mated.mating.host_connector
                );
                let (Some(a), Some(b)) = (&contact.occurrence, &contact.host) else {
                    skipped.push(format!("{label}: one side has no contact of that number"));
                    continue;
                };
                let sides = resolve(mated.mating.occurrence, a)
                    .and_then(|a| resolve(mated.mating.host, b).map(|b| (a, b)));
                let ((da, pa, dir_a, kind), (db, pb, dir_b, kind_b)) = match sides {
                    Ok(sides) => sides,
                    Err(why) => {
                        skipped.push(format!("{label}: {why}"));
                        continue;
                    }
                };
                let (ea, eb) = (End { device: da, port: pa }, End { device: db, port: pb });
                let (from, to, writer) = match (dir_a, dir_b) {
                    (Direction::Terminal, _) | (_, Direction::Terminal) => (ea, eb, kind),
                    (Direction::Out, Direction::In) => (ea, eb, kind),
                    (Direction::In, Direction::Out) => (eb, ea, kind_b),
                    _ => {
                        skipped.push(format!(
                            "{label}: {a} and {b} both {}; a signal runs from a writer to a reader",
                            if dir_a == Direction::Out { "write" } else { "read" }
                        ));
                        continue;
                    }
                };
                let units = match writer {
                    Kind::Signal(lince_kernel::ports::Data::Real(unit)) => unit,
                    Kind::Signal(_) => "1".to_owned(),
                    Kind::Stream(format) => format,
                    Kind::Terminal(domain) => domain.ports().name.to_owned(),
                };
                graph.edges.push(Edge::new(from, to, &units, 0));
            }
        }
        Ok(AssemblyExperiment { graph, skipped })
    }
}

impl AssemblyExperiment {
    /// The graph compiled: its solver nodes and causal order, or every refusal at both ends.
    pub fn compile(&self) -> Result<Compiled, Vec<Refusal>> {
        coupled::compile(&self.graph)
    }

    /// The verdict in a builder's words.
    pub fn text(&self) -> String {
        let skipped = if self.skipped.is_empty() {
            String::new()
        } else {
            format!(" · left out: {}", self.skipped.join("; "))
        };
        match self.compile() {
            Ok(compiled) => format!(
                "{} device(s), {} edge(s): {} physical node(s), each sharing its across value with \
                 its signed through values summing to zero; causal order {}{skipped}",
                self.graph.nodes.len(),
                self.graph.edges.len(),
                compiled.nodes.len(),
                compiled
                    .order
                    .iter()
                    .filter_map(|d| self.graph.nodes.iter().find(|n| n.device == *d))
                    .map(|n| n.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" → ")
            ),
            Err(refusals) => format!(
                "refused, nothing runs: {}{skipped}",
                refusals.iter().map(refusal_text).collect::<Vec<_>>().join(" | ")
            ),
        }
    }
}

/// One refusal, named at its ends.
pub fn refusal_text(refusal: &Refusal) -> String {
    let ends = refusal.ends().join(", ");
    match refusal {
        Refusal::Ports { refused, .. } => format!("{refused} ({ends})"),
        Refusal::Unknown { end } => format!("{end} is not on the bench"),
        Refusal::Device { name, why } => format!("{name}: {why}"),
        Refusal::Writer { to, writer, second } => {
            format!("{to} has two writers, {writer} and {second}")
        }
        Refusal::Inertia { inertia, owner, second } => {
            format!("{inertia} is integrated by both {owner} and {second}")
        }
        Refusal::Cycle { path } => {
            format!("an instantaneous cycle of directed signals: {}", path.join(" → "))
        }
        Refusal::OpenReturn { domain, node } => {
            format!("an open {domain} return at {}", node.join(" of "))
        }
        Refusal::StaleCheckpoint { what, .. } => format!("the checkpoint's {what} changed"),
        Refusal::Sampling { edge, why } => format!("{edge}: {why}"),
        Refusal::Launch { why, .. } => format!("{why} ({ends})"),
    }
}
