#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
use lince_ecad::prototype::Prototype;
#[cfg(test)]
use lince_ecad::{Design, Document, Pin, Role};
#[cfg(test)]
use lince_mixed_signal::dialect::{EVALUATOR, PassiveModel, Profile, Provenance, SPICE_DIALECT};
#[cfg(test)]
use lince_network_instruments::diagnosis::{self, Circuit, Class, PartModel, Severity};
#[cfg(test)]
use lince_network_instruments::experiment::Revision;
#[cfg(test)]
use lince_network_instruments::probe::Probe;
use lince_network_solver::Model;
#[cfg(test)]
use lince_network_solver::{Element, ElementId, Node, groups};

#[cfg(test)]
use crate::driver::named_nets::graph::{self, Partition, pin_text};

#[cfg(test)]
pub const AUTHORITY: u64 = 130;

pub const BLOCKED: [&str; 4] = [
    "operating point",
    "transient",
    "frequency response",
    "noise",
];

pub use lince_ailuros_project::bench::Which;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg(test)]
pub struct Mapping {
    nodes: BTreeMap<Pin, Node>,
    pins: BTreeMap<Node, Vec<Pin>>,
    elements: BTreeMap<ElementId, Pin>,
}

#[cfg(test)]
const NO_PINS: &[Pin] = &[];

#[cfg(test)]
impl Mapping {
    pub fn node_of(&self, pin: Pin) -> Option<Node> {
        self.nodes.get(&pin).copied()
    }

    pub fn pins_of(&self, node: Node) -> &[Pin] {
        self.pins.get(&node).map_or(NO_PINS, Vec::as_slice)
    }

    #[cfg(test)]
    pub fn element_of(&self, pin: Pin) -> Option<ElementId> {
        self.elements
            .iter()
            .find_map(|(&id, p)| (p.instance == pin.instance).then_some(id))
    }

    pub fn pin_of(&self, element: ElementId) -> Option<Pin> {
        self.elements.get(&element).copied()
    }

    #[cfg(test)]
    pub fn terminals(&self) -> impl Iterator<Item = (Pin, Node)> + '_ {
        self.nodes.iter().map(|(&p, &n)| (p, n))
    }

    fn next_element(&self) -> ElementId {
        self.elements.keys().next_back().map_or(1, |id| id + 1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg(test)]
pub struct Unsupported {
    pub pin: Pin,
    pub kind: String,
    pub analyses: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Declared {
    Native(Model),
    Other {
        kind: String,
    },
    Terminals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Resistor,
    Capacitor,
    Inductor,
    Voltage,
    Terminals,
}

pub fn device(symbol: &str) -> Option<Device> {
    let bare = symbol.rsplit(':').next().unwrap_or(symbol).trim();
    let lower = bare.to_ascii_lowercase();
    Some(match lower.as_str() {
        "r" | "r_small" | "r_leaded" | "r_test" | "resistor" => Device::Resistor,
        "c" | "c_small" | "c_polarized" | "capacitor" => Device::Capacitor,
        "l" | "l_small" | "inductor" => Device::Inductor,
        "v" | "vdc" | "vsource" | "source" => Device::Voltage,
        "j1_test" | "testpoint" | "mountinghole" | "header" | "testpoint_pad" | "mount" => {
            Device::Terminals
        }
        other if other.starts_with("conn_") => Device::Terminals,
        _ => return None,
    })
}

fn scale(suffix: char) -> Option<i32> {
    Some(match suffix {
        'p' => -12,
        'n' => -9,
        'u' | 'µ' | 'μ' => -6,
        'm' => -3,
        'k' => 3,
        'M' => 6,
        'G' => 9,
        'T' => 12,
        _ => return None,
    })
}

pub fn value(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, exponent) = match text.chars().next_back().and_then(scale) {
        Some(power) => (text[..text.char_indices().next_back()?.0].trim_end(), power),
        None => (text, 0),
    };
    lince_ailuros_project::bench::scaled_decimal(number, exponent)
}

pub fn declared(symbol: &str, stated: Option<&str>) -> Declared {
    let other = || Declared::Other {
        kind: match stated {
            Some(v) if !v.trim().is_empty() => format!("{} {v}", symbol.trim()),
            _ => symbol.trim().to_string(),
        },
    };
    let Some(device) = device(symbol) else {
        return other();
    };
    if device == Device::Terminals {
        return Declared::Terminals;
    }
    let Some(quantity) = stated.and_then(value) else {
        return other();
    };
    match device {
        Device::Resistor => Declared::Native(Model::Resistor { ohms: quantity }),
        Device::Capacitor => Declared::Native(Model::Capacitor {
            farads: quantity,
            initial_volts: 0.,
        }),
        Device::Inductor => Declared::Native(Model::Inductor {
            henries: quantity,
            initial_amps: 0.,
        }),
        Device::Voltage => Declared::Native(Model::Voltage { volts: quantity }),
        Device::Terminals => Declared::Terminals,
    }
}

#[cfg(test)]
fn partition(
    document: &Document,
    which: Which,
    prototype: Option<&Prototype>,
) -> Result<Partition, String> {
    match which {
        Which::AsDrawn => Ok(graph::sheet_partition(document)),
        Which::AsWired => {
            let p = prototype
                .ok_or("As wired needs the prototype the bench authored; none is bound")?;
            graph::strip_partition(document, p)
        }
        Which::AsRouted => {
            let p = prototype
                .ok_or("As routed is read by the same comparison as As wired; no bench is bound")?;
            graph::routed_partition(document, p)
        }
    }
}

#[cfg(test)]
fn reference_group(design: &Design, partition: &Partition) -> Result<usize, String> {
    let mut found: Vec<(usize, Pin)> = Vec::new();
    for pin in graph::terminals(design) {
        let is_reference = design
            .instances
            .get(&pin.instance)
            .and_then(|i| design.parts.get(&i.part)?.terminals.get(&pin.terminal))
            .is_some_and(|t| matches!(t.role, Role::Reference | Role::ReferenceSource));
        if is_reference && let Some(index) = partition.group_of(pin) {
            found.push((index, pin));
        }
    }
    let mut groups: Vec<usize> = found.iter().map(|(i, _)| *i).collect();
    groups.sort_unstable();
    groups.dedup();
    match groups.as_slice() {
        [one] => Ok(*one),
        [] => Err(
            "no terminal declares the simulation reference; give one terminal the reference role"
                .to_string(),
        ),
        _ => {
            let pins: Vec<String> = found.iter().map(|(_, p)| pin_text(design, *p)).collect();
            Err(format!(
                "conflicting references: {} lie on {} separate groups",
                pins.join(", "),
                groups.len()
            ))
        }
    }
}

#[cfg(test)]
fn nodes(
    partition: &Partition,
    reference: usize,
) -> (BTreeMap<Pin, Node>, BTreeMap<Node, Vec<Pin>>) {
    let mut nodes = BTreeMap::new();
    let mut pins: BTreeMap<Node, Vec<Pin>> = BTreeMap::new();
    let mut next: Node = 1;
    for (index, group) in partition.groups.iter().enumerate() {
        let node = if index == reference {
            0
        } else {
            let n = next;
            next += 1;
            n
        };
        for &pin in group {
            nodes.insert(pin, node);
            pins.entry(node).or_default().push(pin);
        }
    }
    for &pin in &partition.loose {
        let node = next;
        next += 1;
        nodes.insert(pin, node);
        pins.entry(node).or_default().push(pin);
    }
    for list in pins.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
    (nodes, pins)
}

#[cfg(test)]
fn terminals_of(design: &Design, instance: lince_ecad::Id) -> Vec<Pin> {
    design
        .instances
        .get(&instance)
        .and_then(|i| design.parts.get(&i.part))
        .map(|p| {
            p.terminals
                .keys()
                .map(|&terminal| Pin { instance, terminal })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
struct Authored {
    revision: Revision,
    mapping: Mapping,
    circuit: Circuit,
    kinds: BTreeMap<ElementId, String>,
    wide: Vec<ElementId>,
}

#[cfg(test)]
fn authored(
    document: &Document,
    which: Which,
    prototype: Option<&Prototype>,
) -> Result<Authored, String> {
    let design = document.design();
    let partition = partition(document, which, prototype)?;
    let reference = reference_group(design, &partition)?;
    let (node_of, pins_of) = nodes(&partition, reference);

    let mut elements = Vec::new();
    let mut parts = Vec::new();
    let mut element_pin = BTreeMap::new();
    let mut kinds = BTreeMap::new();
    let mut wide = Vec::new();
    for (&instance, i) in &design.instances {
        let Some(part) = design.parts.get(&i.part) else {
            continue;
        };
        let pins = terminals_of(design, instance);
        let model = declared(&part.symbol, i.value());
        if model == Declared::Terminals {
            continue;
        }
        let [a, b] = match pins.as_slice() {
            [a, b] => [*a, *b],
            [] => {
                return Err(format!(
                    "{} declares the model {:?} and has no terminal",
                    i.label, part.symbol
                ));
            }
            [first, ..] => {
                element_pin.insert(instance, *first);
                kinds.insert(
                    instance,
                    format!(
                        "{}{} (has {} terminals; the native evaluator has two-terminal models \
                         only)",
                        part.symbol,
                        i.value().map(|v| format!(" {v}")).unwrap_or_default(),
                        pins.len()
                    ),
                );
                wide.push(instance);
                continue;
            }
        };
        let (node_a, node_b) = match (node_of.get(&a), node_of.get(&b)) {
            (Some(&x), Some(&y)) => (x, y),
            _ => return Err(format!("{} has a terminal on no group", i.label)),
        };
        element_pin.insert(instance, a);
        match model {
            Declared::Native(model) => {
                elements.push(Element {
                    id: instance,
                    a: node_a,
                    b: node_b,
                    model,
                });
                parts.push(diagnosis::Part::native(
                    instance, &i.label, node_a, node_b, model,
                ));
            }
            Declared::Other { kind } => {
                parts.push(diagnosis::Part::other(
                    instance, &i.label, node_a, node_b, &kind,
                ));
                kinds.insert(instance, kind);
            }
            Declared::Terminals => (),
        }
    }

    let revision = Revision {
        name: format!("{which} · document {}", document.id()),
        revision: document.revision(),
        reference: 0,
        elements,
    };
    let references = parts.iter().any(|p| p.a == 0 || p.b == 0).then_some(0);
    let circuit = Circuit {
        authority: AUTHORITY,
        parts,
        references: references.into_iter().collect(),
    };
    Ok(Authored {
        revision,
        mapping: Mapping {
            nodes: node_of,
            pins: pins_of,
            elements: element_pin,
        },
        circuit,
        kinds,
        wide,
    })
}

#[cfg(test)]
pub fn compile(
    document: &Document,
    which: Which,
    prototype: Option<&Prototype>,
) -> Result<(Revision, Mapping, Vec<Unsupported>), String> {
    let a = authored(document, which, prototype)?;
    let findings = diagnosis::check(&a.circuit);
    let design = document.design();

    let refused: Vec<String> = findings
        .iter()
        .filter(|f| f.class() == Class::Wiring && f.severity() == Severity::Error)
        .filter(|f| !open_at_a_port(design, &a, f))
        .map(|f| finding_text(design, &a, f))
        .collect();
    if !refused.is_empty() {
        return Err(refused.join("; "));
    }

    let mut unsupported = Vec::new();
    let reported: Vec<Vec<ElementId>> = findings
        .iter()
        .filter(|f| f.class() == Class::Model)
        .map(|f| f.parts.clone())
        .chain(a.wide.iter().map(|&part| vec![part]))
        .collect();
    for parts in &reported {
        for &part in parts {
            let kind = a.kinds.get(&part).cloned().unwrap_or_else(|| {
                a.circuit
                    .part(part)
                    .map(|p| match &p.model {
                        PartModel::Native(m) => format!("{m:?}"),
                        PartModel::Other { kind } => kind.clone(),
                    })
                    .unwrap_or_else(|| format!("part {part}"))
            });
            for pin in a
                .mapping
                .pin_of(part)
                .map(|p| terminals_of(design, p.instance))
                .unwrap_or_default()
            {
                unsupported.push(Unsupported {
                    pin,
                    kind: kind.clone(),
                    analyses: BLOCKED.to_vec(),
                });
            }
        }
    }
    unsupported.sort_by(|x, y| (x.pin, &x.kind).cmp(&(y.pin, &y.kind)));
    unsupported.dedup();
    Ok((a.revision, a.mapping, unsupported))
}

#[cfg(test)]
fn open_at_a_port(design: &Design, a: &Authored, f: &diagnosis::Finding) -> bool {
    matches!(f.kind, diagnosis::Kind::MissingReference)
        && f.nets.iter().any(|&node| {
            a.mapping.pins_of(node).iter().any(|pin| {
                design.instances.get(&pin.instance).is_some_and(|i| {
                    design
                        .parts
                        .get(&i.part)
                        .is_some_and(|p| declared(&p.symbol, i.value()) == Declared::Terminals)
                })
            })
        })
}

#[cfg(test)]
pub fn diagnose(
    document: &Document,
    which: Which,
    prototype: Option<&Prototype>,
) -> Result<Vec<String>, String> {
    let a = authored(document, which, prototype)?;
    let design = document.design();
    Ok(diagnosis::check(&a.circuit)
        .iter()
        .map(|f| finding_text(design, &a, f))
        .collect())
}

#[cfg(test)]
fn finding_text(design: &Design, a: &Authored, f: &diagnosis::Finding) -> String {
    let mut at: Vec<String> = Vec::new();
    for &node in &f.nets {
        for &pin in a.mapping.pins_of(node) {
            at.push(pin_text(design, pin));
        }
    }
    at.sort();
    at.dedup();
    format!(
        "{} ({:?}) · {} · at {}",
        f.kind.title(),
        f.severity(),
        f.text,
        if at.is_empty() {
            "no terminal".to_string()
        } else {
            at.join(", ")
        }
    )
}

#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub enum Instrument {
    Supply {
        plus: Pin,
        minus: Pin,
        volts: f64,
    },
    Meter {
        name: String,
        plus: Pin,
        minus: Pin,
        ohms: Option<f64>,
    },
    SupplyCurrent {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub struct Instrumented {
    pub circuit: Revision,
    pub probes: Vec<Probe>,
    pub loads: Vec<ElementId>,
    pub supply: Option<ElementId>,
}

#[cfg(test)]
impl Instrumented {
    #[cfg(test)]
    pub fn occurrences(&self, element: ElementId) -> usize {
        self.circuit
            .elements
            .iter()
            .filter(|e| e.id == element)
            .count()
    }
}

#[cfg(test)]
pub fn instrument(
    base: &Revision,
    mapping: &Mapping,
    instruments: &[Instrument],
) -> Result<Instrumented, String> {
    let mut circuit = base.clone();
    let mut next = mapping
        .next_element()
        .max(circuit.elements.iter().map(|e| e.id + 1).max().unwrap_or(1));
    let mut probes = Vec::new();
    let mut loads = Vec::new();
    let mut supply = None;
    let node = |pin: Pin| {
        mapping
            .node_of(pin)
            .ok_or_else(|| format!("terminal {}.{} is on no group", pin.instance, pin.terminal))
    };
    for item in instruments {
        match item {
            Instrument::Supply { plus, minus, volts } => {
                if supply.is_some() {
                    return Err("one simulated supply at a time".to_string());
                }
                if !volts.is_finite() {
                    return Err("a simulated supply needs a finite output".to_string());
                }
                let id = next;
                next += 1;
                circuit.elements.push(Element {
                    id,
                    a: node(*plus)?,
                    b: node(*minus)?,
                    model: Model::Voltage { volts: *volts },
                });
                supply = Some(id);
            }
            Instrument::Meter {
                name,
                plus,
                minus,
                ohms,
            } => {
                let (plus, minus) = (node(*plus)?, node(*minus)?);
                let probe = match ohms {
                    Some(ohms) => {
                        let id = next;
                        next += 1;
                        Probe::meter(name, plus, minus, *ohms, id)
                    }
                    None => Probe::ideal(name, plus, minus),
                };
                if let Some(load) = probe.loading_element() {
                    if circuit.elements.iter().any(|e| e.id == load.id) {
                        return Err(format!(
                            "the loading of {name} is already in the circuit; a second display \
                             must not duplicate an electrical load"
                        ));
                    }
                    circuit.elements.push(load);
                    loads.push(load.id);
                }
                probes.push(probe);
            }
            Instrument::SupplyCurrent { name } => {
                let id = supply.ok_or("there is no simulated supply to read the current of")?;
                probes.push(Probe::current(name, id));
            }
        }
    }
    circuit.elements.sort_by_key(|e| e.id);
    Ok(Instrumented {
        circuit,
        probes,
        loads,
        supply,
    })
}

#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub struct Measured {
    pub name: String,
    pub value: f64,
    pub unit: &'static str,
}

#[cfg(test)]
pub fn read(instrumented: &Instrumented) -> Result<Vec<Measured>, String> {
    let c = &instrumented.circuit;
    let mut found = groups(AUTHORITY, c.revision, &c.elements, &[c.reference])
        .map_err(|e| format!("the circuit was refused: {e:?}"))?;
    if found.len() != 1 {
        return Err(format!(
            "the selected circuit is {} connected groups; one experiment solves one",
            found.len()
        ));
    }
    let group = found.remove(0);
    instrumented
        .probes
        .iter()
        .map(|p| {
            p.check(&group)
                .map_err(|e| format!("{} cannot be attached: {e:?}", p.name))?;
            Ok(Measured {
                name: p.name.clone(),
                value: p
                    .read(&group)
                    .map_err(|e| format!("{} could not be read: {e:?}", p.name))?,
                unit: p.unit(),
            })
        })
        .collect()
}

#[cfg(test)]
pub fn passive_subcircuit(
    name: &str,
    circuit: &Revision,
    mapping: &Mapping,
    ports: &[(&str, Pin)],
) -> Result<String, String> {
    let mut names: BTreeMap<Node, String> = BTreeMap::new();
    for (port, pin) in ports {
        let node = mapping
            .node_of(*pin)
            .ok_or_else(|| format!("the port {port} is on no group"))?;
        if names.insert(node, (*port).to_string()).is_some() {
            return Err(format!("two ports share the node of {port}"));
        }
    }
    let mut internal = 0;
    let mut node_name = |node: Node, names: &mut BTreeMap<Node, String>| {
        names
            .entry(node)
            .or_insert_with(|| {
                internal += 1;
                format!("N{internal}")
            })
            .clone()
    };
    let mut lines = Vec::new();
    for (i, e) in circuit.elements.iter().enumerate() {
        let (prefix, value) = match e.model {
            Model::Resistor { ohms } => ('R', ohms),
            Model::Capacitor { farads, .. } => ('C', farads),
            Model::Inductor { henries, .. } => ('L', henries),
            _ => {
                return Err(format!(
                    "the passive dialect carries resistors, capacitors and inductors only; \
                     element {} is {:?}",
                    e.id, e.model
                ));
            }
        };
        let a = node_name(e.a, &mut names);
        let b = node_name(e.b, &mut names);
        lines.push(format!("{prefix}{} {a} {b} {value}", i + 1));
    }
    let header: Vec<&str> = ports.iter().map(|(p, _)| *p).collect();
    Ok(format!(
        ".SUBCKT {name} {}\n{}\n.ENDS {name}\n",
        header.join(" "),
        lines.join("\n")
    ))
}

#[cfg(test)]
pub fn same_circuit(
    circuit: &Revision,
    mapping: &Mapping,
    text: &str,
    ports: &[(&str, Pin)],
) -> Result<bool, String> {
    let profile = Profile::admit(EVALUATOR, SPICE_DIALECT)?;
    let order: Vec<&str> = ports.iter().map(|(p, _)| *p).collect();
    let model = PassiveModel::parse(
        profile,
        text,
        &order,
        Provenance {
            revision: circuit.revision.to_string(),
            origin: circuit.name.clone(),
            reuse_terms: "same project".to_string(),
        },
    )?;
    let external: Vec<Node> = ports
        .iter()
        .map(|(p, pin)| {
            mapping
                .node_of(*pin)
                .ok_or_else(|| format!("the port {p} is on no group"))
        })
        .collect::<Result<_, String>>()?;
    let highest = circuit
        .elements
        .iter()
        .flat_map(|e| [e.a, e.b])
        .max()
        .unwrap_or(0);
    let lowered = model.instantiate(&external, highest + 1, 1)?;
    let key = |e: &Element| {
        let (a, b) = if e.a <= e.b { (e.a, e.b) } else { (e.b, e.a) };
        (a, b, format!("{:?}", e.model))
    };
    let mut mine: Vec<_> = circuit.elements.iter().map(key).collect();
    let mut theirs: Vec<_> = lowered.iter().map(key).collect();
    mine.sort();
    theirs.sort();
    Ok(mine == theirs)
}
