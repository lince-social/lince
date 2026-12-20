//! Building a `lince-network-instruments` experiment's circuit from whatever the session has
//! selected (Ailuros 13, "Refactor `crates/interface/src/driver/experiment.rs` to build
//! `lince-network-instruments` experiments from selected sources").
//!
//! One compilation, two consumers. [`compile`] turns a selected implementation into one checked
//! [`Revision`]; [`groups`] solves it for `lince-network-solver` and [`passive_subcircuit`]
//! writes the same elements for `lince-mixed-signal`'s `spice-passive/1` reader. There is never a
//! second, independently built netlist: [`same_circuit`] reads the subcircuit back and compares it
//! with the compiled elements, so a divergence is a test failure rather than a silent difference
//! between the two solvers.
//!
//! **A node number is never an identity.** It is an artefact of compilation, assigned here from
//! the partition's order. [`Mapping`] is the only way back: a terminal's node, every terminal on
//! a node, and the element a terminal belongs to.
//!
//! **An unsupported model is reported at its pins.** Parts are handed to
//! [`lince_network_instruments::diagnosis::check`] as [`PartModel::Other`] and stay that way;
//! nothing substitutes an ideal element for a model the native evaluator has no equations for.
//! The analyses such a part blocks are named with it.
//!
//! **Instruments belong to the experiment.** [`instrument`] adds the simulated supply and each
//! probe's loading resistor to a *copy* of the compiled circuit. The design is never edited, and
//! a loaded probe's resistor enters the group exactly once no matter how many displays are open.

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

/// The solver authority of a circuit compiled from a selected source.
#[cfg(test)]
pub const AUTHORITY: u64 = 130;

/// The analyses a part the native evaluator cannot model blocks. It has no equations at all for
/// such a part, so every study is blocked, not just the one being run.
pub const BLOCKED: [&str; 4] = [
    "operating point",
    "transient",
    "frequency response",
    "noise",
];

/// Which implementation of the selected circuit runs.
///
/// The session owns this choice, so there is one type for it and not two: a view and the session
/// that resolves its run can never disagree about which implementation is meant. It carries
/// `name()` (the Castle's button name), `Display`, `Default` (`AsDrawn`) and an ordering.
pub use lince_ailuros_project::bench::Which;

/// The map between a design's stable terminal identities and the solver's nodes and elements.
///
/// A node number is an artefact of compilation; it can never be the identity of a terminal, and a
/// reading must be reportable at the pin the builder selected.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg(test)]
pub struct Mapping {
    nodes: BTreeMap<Pin, Node>,
    pins: BTreeMap<Node, Vec<Pin>>,
    elements: BTreeMap<ElementId, Pin>,
}

/// Returned by [`Mapping::pins_of`] for a node the compilation does not have.
#[cfg(test)]
const NO_PINS: &[Pin] = &[];

#[cfg(test)]
impl Mapping {
    /// The solver node a terminal compiled to.
    pub fn node_of(&self, pin: Pin) -> Option<Node> {
        self.nodes.get(&pin).copied()
    }

    /// Every pin on that node: a solver node is a group of terminals, so this returns all of them
    /// rather than guessing one.
    pub fn pins_of(&self, node: Node) -> &[Pin] {
        self.pins.get(&node).map_or(NO_PINS, Vec::as_slice)
    }

    /// The element a terminal belongs to.
    ///
    /// An element is one part, so any terminal of that part answers. The stored pin is the
    /// element's `a` end; the lookup matches on the occurrence, which is what makes both ends of
    /// a two-lead part resolve to the same element.
    #[cfg(test)]
    pub fn element_of(&self, pin: Pin) -> Option<ElementId> {
        self.elements
            .iter()
            .find_map(|(&id, p)| (p.instance == pin.instance).then_some(id))
    }

    /// The terminal an element's `a` end sits on.
    pub fn pin_of(&self, element: ElementId) -> Option<Pin> {
        self.elements.get(&element).copied()
    }

    /// Every compiled terminal, in identity order.
    #[cfg(test)]
    pub fn terminals(&self) -> impl Iterator<Item = (Pin, Node)> + '_ {
        self.nodes.iter().map(|(&p, &n)| (p, n))
    }

    /// The first unused element id, so an instrument never collides with a part.
    fn next_element(&self) -> ElementId {
        self.elements.keys().next_back().map_or(1, |id| id + 1)
    }
}

/// A part whose model the native evaluator has no equations for, reported at its own pins rather
/// than as a nameless failure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg(test)]
pub struct Unsupported {
    /// The terminal it is reported at.
    pub pin: Pin,
    /// What the part's author declared.
    pub kind: String,
    /// The analyses it blocks.
    pub analyses: Vec<&'static str>,
}

/// What a part declares electrically.
///
/// Two owners, kept apart. The **device** is the part's symbol: KiCad states it there
/// (`Device:R`, `Ailuros:R_Leaded`) and [`device`] is the table of the symbols this project
/// declares — anything absent is [`Declared::Other`] and is never guessed at. The **value** is
/// stated on the occurrence ([`lince_ecad::Instance::value`]), so two occurrences of one part
/// answer independently. The authoritative owner of that value is the symbol's `Value` property,
/// edited through `lince_ecad::kicad::edit`; `Instance::properties` is the projection a study
/// reads and never a second editable description of the circuit.
///
/// The Lince display convention applies to the value: `k` is kilo, `M` is mega and `m` is milli.
/// That is deliberately **not** the SPICE dialect, where `1M` means one milliohm;
/// [`passive_subcircuit`] therefore writes plain decimals.
#[derive(Clone, Debug, PartialEq)]
pub enum Declared {
    /// One of the native solver's models.
    Native(Model),
    /// A model the native evaluator has no equations for.
    Other {
        /// The part's own words for it.
        kind: String,
    },
    /// Terminal identity and nothing to solve: a header, a test point, a mounting hole.
    Terminals,
}

/// A device this project's symbol library declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    /// A resistance, in ohms.
    Resistor,
    /// A capacitance, in farads, starting discharged.
    Capacitor,
    /// An inductance, in henries, starting at zero current.
    Inductor,
    /// An ideal voltage source, in volts.
    Voltage,
    /// Terminal identity alone.
    Terminals,
}

/// What a symbol name declares, or `None` when this project's library does not declare it.
///
/// Any `Library:` prefix is dropped first, and the comparison is case-insensitive, because a
/// symbol may be reached through either its bare or its library-qualified name. The table is
/// deliberately closed: a symbol absent from it is an unsupported model reported at its pins, not
/// a resistor by resemblance.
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

/// The scale a trailing letter means in the Lince value field.
fn scale(suffix: char) -> Option<f64> {
    Some(match suffix {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        'T' => 1e12,
        _ => return None,
    })
}

/// A typed quantity in the Lince value field: a decimal with an optional scale letter.
pub fn value(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, factor) = match text.chars().next_back().and_then(scale) {
        Some(factor) => (text[..text.char_indices().next_back()?.0].trim_end(), factor),
        None => (text, 1.),
    };
    let parsed = number.parse::<f64>().ok()? * factor;
    parsed.is_finite().then_some(parsed)
}

/// What `symbol` and the occurrence's stated `value` declare together.
///
/// A device whose value the sheet does not state, or states unreadably, is
/// [`Declared::Other`]: the circuit is not solved with a value nobody wrote.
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

/// The partition of the selected implementation.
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
            // The one reader that builds all three graphs reads the assembly as well, so an
            // extraction is bound to the project whose bench exists rather than to copper alone.
            let p = prototype
                .ok_or("As routed is read by the same comparison as As wired; no bench is bound")?;
            graph::routed_partition(document, p)
        }
    }
}

/// The group that carries the reference, by terminal role.
///
/// The reference is a structural fact of the design, not a net called `GND`: a terminal whose
/// [`Role`] is [`Role::Reference`] or [`Role::ReferenceSource`] declares it. Reference terminals
/// in more than one group are conflicting references and are refused at their own pins.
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

/// The nodes of a partition: the reference group is node 0, the rest follow in group order, and a
/// loose terminal takes a node of its own so that an open end stays visible.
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

/// A part's terminals, in identity order.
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

/// The compiled circuit, its mapping and the diagnosis circuit behind both.
#[cfg(test)]
struct Authored {
    revision: Revision,
    mapping: Mapping,
    circuit: Circuit,
    kinds: BTreeMap<ElementId, String>,
    /// Every part of more than two terminals: in no group and no diagnosis, reported at every
    /// one of its pins.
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
                // No two-terminal model stands for it: it is a gap at its own pins, never a
                // refusal of the whole circuit, so the rest of the study still runs.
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
                // It stays `PartModel::Other`: no ideal element is put in its place, and it is
                // left out of the solver's element list because there are no equations for it.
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
    // The physical reference group was checked above. It can touch only a port
    // and a model gap, so it may be absent from the two-terminal projection.
    // Diagnosis must still check every projected island for a return.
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
            // An element's id is its occurrence's id, so the map back to the part is exact and
            // needs no second table.
            elements: element_pin,
        },
        circuit,
        kinds,
        wide,
    })
}

/// Compile the selected implementation into one checked circuit, the map back to its terminals,
/// and every part the native evaluator cannot model, reported at its own pins.
///
/// An error-severity wiring finding is refused here and names the original pins, which is how an
/// open return, a missing reference or conflicting sources are explained before anything runs. A
/// warning — a dangling end, a floating net, a source whose return the experiment supplies — is
/// not an error and is available from [`diagnose`]; so is a group with no reference that reaches a
/// connector, whose return the experiment's instrument supplies there ([`open_at_a_port`]).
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

/// Whether `f` is a group with no reference of its own that reaches a connector.
///
/// A connector is where the experiment attaches its instruments, so such a group's return is the
/// experiment's to supply: a bench jumper moved to the wrong row strands `VIN`'s side of the
/// divider this way, and the builder must still be able to probe it to find the break. It is not
/// refused at compile; the experiment's own check refuses it if nothing closes it, and
/// [`diagnose`] names it either way. A group that reaches no connector cannot be closed by any
/// instrument and is refused.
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

/// Every finding of the selected implementation, in words, each linked to its terminals: the
/// experiment view's `Circuit findings`.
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

/// A finding, said at the pins the builder selected rather than at node numbers.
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

/// A virtual instrument. It belongs to the experiment, never to the design: no physical supply
/// and no microcontroller connection is implied by any of these.
#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub enum Instrument {
    /// An ideal simulated voltage source between two selected terminals.
    Supply {
        /// Its positive terminal.
        plus: Pin,
        /// Its return.
        minus: Pin,
        /// Its output, in volts.
        volts: f64,
    },
    /// A voltage observation between two selected terminals, ideal or with a stated input
    /// resistance.
    Meter {
        /// The label its reading is shown under.
        name: String,
        /// The terminal measured.
        plus: Pin,
        /// The terminal measured against.
        minus: Pin,
        /// Its input resistance, or `None` for an ideal observation.
        ohms: Option<f64>,
    },
    /// The current delivered by the simulated supply, positive from its `plus` to its `minus`.
    SupplyCurrent {
        /// The label its reading is shown under.
        name: String,
    },
}

/// The compiled circuit with the experiment's instruments bound to it.
#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub struct Instrumented {
    /// The circuit to solve: the design's elements plus the instruments'.
    pub circuit: Revision,
    /// The probes to read, in the order the instruments were given.
    pub probes: Vec<Probe>,
    /// The loading elements added, one per loaded probe, each present in `circuit` exactly once.
    pub loads: Vec<ElementId>,
    /// The simulated supply's element, when one was attached.
    pub supply: Option<ElementId>,
}

#[cfg(test)]
impl Instrumented {
    /// How many times `element` appears in the circuit. A loaded probe must read 1, however many
    /// displays are open on it.
    #[cfg(test)]
    pub fn occurrences(&self, element: ElementId) -> usize {
        self.circuit
            .elements
            .iter()
            .filter(|e| e.id == element)
            .count()
    }
}

/// Bind every instrument's two ends to the chosen topology.
///
/// The base revision is cloned, so the compiled design is untouched and the document is never
/// edited. A loaded probe's resistor is added once and only once: `Probe::loading_element` yields
/// it and it is refused if an element of that id already exists, which is what keeps a second
/// meter display from duplicating an electrical load.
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

/// One probe's reading.
#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub struct Measured {
    /// The probe's label.
    pub name: String,
    /// Its value.
    pub value: f64,
    /// Its unit.
    pub unit: &'static str,
}

/// Solve the instrumented circuit once and read every probe from that one solve.
///
/// Ailuros Workbench requires one authoritative solve per connected group: "Resizing a view or
/// opening a second meter display cannot run a second circuit or duplicate an electrical load."
/// Every reading here comes from the same accepted solver state.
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

/// The same checked circuit as a `spice-passive/1` subcircuit, for `lince-mixed-signal`.
///
/// `ports` names the external terminals in the independent pin order the schematic supplies.
/// Values are written as plain decimals: the SPICE dialect reads `1M` as one milliohm while the
/// Lince value field reads it as one megohm, so no scale letter is written at all.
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

/// Read the subcircuit back through `lince-mixed-signal` and confirm it is the **same** circuit.
///
/// Both consumers are fed from one compilation; this is the check that says so. It parses the
/// text with the reviewed `spice-passive/1` reader, lowers it onto the same external nodes and
/// compares the resulting elements with the compiled ones by terminals and model.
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
