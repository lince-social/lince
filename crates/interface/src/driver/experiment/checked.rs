use std::collections::{BTreeMap, BTreeSet};

use lince_mixed_signal::dialect::{EVALUATOR, PassiveModel, Profile, Provenance, SPICE_DIALECT};
use lince_network_instruments::diagnosis::{self, Severity};
use lince_network_solver::devices::{Conditions, Placement, regulator, zener};
use lince_network_solver::{Element, ElementId, Model, Node};

use super::circuit::{BLOCKED, Declared, declared};
use lince_mixed_signal::behavior::OccurrenceKey;

use lince_mixed_signal::trigger::Bound;

use super::model::{Characterized, Modelled, linked, modelled};
use super::selected::{AUTHORITY, Sheet, Terminal};

const MAX_PORTS: usize = 64;
const MAX_DEVICES: usize = 256;

pub const SUBCIRCUIT: &str = "LINCE_SHEET";

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub reference: String,
    pub terminals: Vec<Terminal>,
    pub rated_watts: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map {
    nodes: BTreeMap<Terminal, Node>,
    terminals: BTreeMap<Node, Vec<Terminal>>,
    parts: BTreeMap<ElementId, Part>,
}

impl Map {
    pub fn node_of(&self, terminal: &Terminal) -> Option<Node> {
        self.nodes.get(terminal).copied()
    }

    pub fn terminals_on(&self, node: Node) -> &[Terminal] {
        self.terminals
            .get(&node)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn part_of(&self, element: ElementId) -> Option<&Part> {
        self.parts.get(&element)
    }

    #[cfg(test)]
    pub fn element_of(&self, terminal: &Terminal) -> Option<ElementId> {
        self.parts
            .iter()
            .find(|(_, part)| part.terminals.contains(terminal))
            .map(|(&id, _)| id)
    }

    pub fn nodes(&self) -> impl Iterator<Item = (Node, &[Terminal])> {
        self.terminals.iter().map(|(&node, on)| (node, on.as_slice()))
    }

    pub fn at(&self, sheet: &Sheet, node: Node) -> String {
        let on = self.terminals_on(node);
        if on.is_empty() {
            return format!("node {node}, which is on no sheet terminal (a lead of the experiment)");
        }
        on.iter()
            .map(|t| sheet.display(t))
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn label(&self, sheet: &Sheet, node: Node) -> String {
        let tail = self
            .terminals_on(node)
            .first()
            .map_or_else(|| "lead".to_owned(), |t| sheet.short(t));
        let mut label = format!("n{node}_");
        label.extend(
            tail.chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }),
        );
        label.truncate(MAX_IDENTIFIER);
        label
    }
}

const MAX_IDENTIFIER: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub part: String,
    pub kind: String,
    pub at: Vec<Terminal>,
    pub analyses: Vec<&'static str>,
}

impl Unsupported {
    pub fn line(&self, sheet: &Sheet) -> String {
        let at = if self.at.is_empty() {
            "no pin".to_owned()
        } else {
            self.at
                .iter()
                .map(|t| sheet.display(t))
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "{} ({}) at {at}: the native solver has no model for it, so it blocks {}; it is \
             never replaced by an ideal element",
            self.part,
            self.kind,
            self.analyses.join(", ")
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub part: String,
    pub device: Characterized,
    pub supplied: String,
    pub ends: Vec<(&'static str, Node)>,
    pub inner: Vec<Node>,
    pub elements: Vec<ElementId>,
}

pub struct Checked {
    pub elements: Vec<Element>,
    pub map: Map,
    pub unsupported: Vec<Unsupported>,
    pub excluded: Vec<String>,
    pub devices: Vec<Device>,
    pub conditions: Option<Conditions>,
    pub tolerances: Vec<(String, Option<String>)>,
    pub triggers: Vec<Bound>,
    pub limits: BTreeMap<String, BTreeMap<String, String>>,
    pub(super) behaviors: BTreeMap<super::inputs::Address, super::inputs::Binding>,
    next_node: Node,
    next_element: ElementId,
}

struct Pending {
    part: String,
    device: Characterized,
    supplied: String,
    nodes: Vec<Node>,
    terminals: Vec<Terminal>,
}

impl Checked {
    pub(crate) fn model_inputs(&self) -> Vec<(&str, &str, &str, &str)> {
        self.behaviors.iter().map(|((path, symbol), b)| {
            (path.as_str(), symbol.as_str(), b.file.as_str(), b.digest.as_str())
        }).collect()
    }

    pub fn of(sheet: &Sheet, reference: &Terminal) -> Result<Checked, String> {
        Checked::at(sheet, reference, None).map(Checked::fixed)
    }

    pub fn fixed(mut self) -> Checked {
        for bound in std::mem::take(&mut self.triggers) {
            let part = bound.occurrence.clone();
            let ids: BTreeSet<ElementId> = self
                .map
                .parts
                .iter()
                .filter(|(_, p)| p.reference == part)
                .map(|(&id, _)| id)
                .collect();
            let at = ids
                .first()
                .and_then(|id| self.map.parts.get(id))
                .map(|p| p.terminals.clone())
                .unwrap_or_default();
            self.elements.retain(|e| !ids.contains(&e.id));
            self.map.parts.retain(|id, _| !ids.contains(id));
            self.tolerances.retain(|(p, _)| *p != part);
            self.limits.remove(&part);
            self.behaviors.retain(|_, b| b.key.occurrence != part);
            self.unsupported.push(Unsupported {
                kind: format!(
                    "{part} carries trigger {} ({}), whose drive switches at each crossing; this \
                     analysis solves one fixed revision of the circuit and would hold it stuck. \
                     Compile circuit and Run compiled circuit, or the transient study, run it",
                    bound.spec.id, bound.spec.kind
                ),
                part,
                at,
                analyses: BLOCKED.to_vec(),
            });
        }
        self
    }

    pub fn at(
        sheet: &Sheet,
        reference: &Terminal,
        conditions: Option<Conditions>,
    ) -> Result<Checked, String> {
        if !sheet.has(reference) {
            return Err(format!(
                "the reference terminal is not on {} any more; choose it again",
                sheet.path
            ));
        }
        let graph = &sheet.hierarchy.graph;
        let Some(reference_group) = graph.group_of(&reference.pin_id()) else {
            return Err(format!(
                "{} touches no wire or label, so it cannot be the reference",
                sheet.display(reference)
            ));
        };
        let mut group_node: Vec<Node> = Vec::with_capacity(graph.groups.len());
        let mut next_node: Node = 1;
        for index in 0..graph.groups.len() {
            if index == reference_group {
                group_node.push(0);
            } else {
                group_node.push(next_node);
                next_node += 1;
            }
        }
        let mut map = Map::default();
        for ((path, symbol), occurrence) in sheet.hierarchy.occurrences() {
            for number in &occurrence.pins {
                let terminal = Terminal {
                    path: path.clone(),
                    symbol: symbol.clone(),
                    pin: number.clone(),
                };
                let node = match graph.group_of(&terminal.pin_id()) {
                    Some(group) => group_node[group],
                    None => {
                        let node = next_node;
                        next_node += 1;
                        node
                    }
                };
                map.terminals
                    .entry(node)
                    .or_default()
                    .push(terminal.clone());
                map.nodes.insert(terminal, node);
            }
        }
        for on in map.terminals.values_mut() {
            on.sort();
        }
        let mut checked = Checked {
            elements: Vec::new(),
            map,
            unsupported: Vec::new(),
            excluded: Vec::new(),
            devices: Vec::new(),
            conditions,
            tolerances: Vec::new(),
            triggers: Vec::new(),
            limits: BTreeMap::new(),
            behaviors: BTreeMap::new(),
            next_node,
            next_element: 1,
        };
        let mut natives: BTreeMap<(String, String), ElementId> = BTreeMap::new();
        let mut pending: Vec<(String, Pending)> = Vec::new();
        let mut occurrences: Vec<_> = sheet.hierarchy.occurrences().collect();
        occurrences.sort_by(|(ka, _), (kb, _)| ka.1.cmp(&kb.1).then_with(|| ka.0.cmp(&kb.0)));
        for ((path, uuid), occurrence) in occurrences {
            let Some(instance) = sheet.hierarchy.symbol(path, uuid) else {
                continue;
            };
            let terminals: Vec<Terminal> = occurrence
                .pins
                .iter()
                .map(|number| Terminal {
                    path: path.clone(),
                    symbol: uuid.clone(),
                    pin: number.clone(),
                })
                .collect();
            let part = sheet.hierarchy.part(path, uuid);
            let mut fields: BTreeMap<String, String> = sheet
                .hierarchy
                .library(path, uuid)
                .map(|definition| {
                    definition
                        .properties
                        .iter()
                        .map(|p| (p.key.clone(), p.value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            for p in &instance.properties {
                fields.insert(p.key.clone(), p.value.clone());
            }
            fields.insert("Value".to_owned(), instance.value.clone());
            let resolve = |text: &str| sheet.hierarchy.substitute(path, text);
            let stated = tolerance(&fields);
            let found = linked(&instance.lib_id, &fields, &occurrence.pins, &sheet.models)
                .unwrap_or_else(|| {
                    modelled(&instance.lib_id, &fields, &occurrence.pins, &resolve)
                });
            match found {
                Modelled::Terminals => (),
                Modelled::Behavior {
                    definition,
                    ends,
                    supplied,
                } => {
                    checked.tolerances.push((part.clone(), stated));
                    let mut ports = Vec::with_capacity(ends.len());
                    for pin in &ends {
                        let node = terminals
                            .iter()
                            .find(|t| &t.pin == pin)
                            .and_then(|t| checked.map.node_of(t))
                            .ok_or_else(|| format!("{part} has a pin on no node"))?;
                        ports.push(node);
                    }
                    let key = OccurrenceKey {
                        occurrence: part.clone(),
                        ports,
                        first_private_node: checked.next_node,
                        first_element: checked.next_element,
                    };
                    let file = fields[lince_ecad::kicad::component::MODEL_PROPERTY]
                        .trim().rsplit_once('#').ok_or("Missing model revision")?.0.to_owned();
                    let digest = fields[lince_ecad::kicad::component::MODEL_DIGEST_PROPERTY].trim().to_owned();
                    let at = (path.clone(),uuid.clone());
                    let mut binding = super::inputs::Binding::new(file,digest,key,*definition,1);
                    let built = binding.bind(sheet,&at,&BTreeMap::new()).and_then(|()| {
                        binding.definition.expand(&binding.key,&binding.base).map_err(|e|e.to_string())
                    });
                    let size = binding.definition.private().len() as Node;
                    let limits = binding.definition.limits.clone();
                    binding.refused = built.as_ref().err().cloned();
                    checked.behaviors.insert(at,binding);
                    let expansion = match built {
                        Ok(value) => value,
                        Err(e) => {
                            checked.unsupported.push(Unsupported {
                                part,
                                kind: format!("{supplied}: {e}"),
                                at: terminals,
                                analyses: BLOCKED.to_vec(),
                            });
                            continue;
                        }
                    };
                    checked.next_node += size;
                    checked.limits.insert(part.clone(), limits);
                    let mut ordered = terminals;
                    ordered.sort_by_key(|t| {
                        (
                            ends.iter().position(|pin| *pin == t.pin).unwrap_or(ends.len()),
                            t.pin.clone(),
                        )
                    });
                    if let Some(bound) = expansion.trigger {
                        checked.triggers.push(bound);
                    }
                    for element in expansion.elements {
                        checked.next_element = checked.next_element.max(element.id + 1);
                        checked.map.parts.insert(
                            element.id,
                            Part {
                                reference: part.clone(),
                                terminals: ordered.clone(),
                                rated_watts: None,
                            },
                        );
                        checked.elements.push(element);
                    }
                }
                Modelled::Excluded => checked.excluded.push(part),
                Modelled::Missing { kind } => checked.unsupported.push(Unsupported {
                    part,
                    kind,
                    at: terminals,
                    analyses: BLOCKED.to_vec(),
                }),
                Modelled::Native {
                    model,
                    a: pin_a,
                    b: pin_b,
                    rated_watts,
                } => {
                    checked.tolerances.push((part.clone(), stated));
                    let end = |pin: &str| {
                        terminals
                            .iter()
                            .find(|t| t.pin == pin)
                            .and_then(|t| checked.map.node_of(t))
                    };
                    let (Some(a), Some(b)) = (end(&pin_a), end(&pin_b)) else {
                        return Err(format!("{part} has a pin on no node"));
                    };
                    let id = checked.push(a, b, model);
                    natives.insert((path.clone(), uuid.clone()), id);
                    let mut ordered = terminals;
                    ordered.sort_by_key(|t| {
                        let rank = if t.pin == pin_a {
                            0
                        } else if t.pin == pin_b {
                            1
                        } else {
                            2
                        };
                        (rank, t.pin.clone())
                    });
                    checked.map.parts.insert(
                        id,
                        Part {
                            reference: part,
                            terminals: ordered,
                            rated_watts,
                        },
                    );
                }
                Modelled::Characterized {
                    device,
                    ends,
                    supplied,
                } => {
                    checked.tolerances.push((part.clone(), stated));
                    let Some(conditions) = conditions else {
                        checked.unsupported.push(Unsupported {
                            part,
                            kind: format!(
                                "{supplied}: a characterized device is evaluated at a stated \
                                 temperature, and this run states none; the circuit studies \
                                 solve it"
                            ),
                            at: terminals,
                            analyses: BLOCKED.to_vec(),
                        });
                        continue;
                    };
                    let mut nodes = Vec::with_capacity(ends.len());
                    for pin in &ends {
                        let node = terminals
                            .iter()
                            .find(|t| &t.pin == pin)
                            .and_then(|t| checked.map.node_of(t))
                            .ok_or_else(|| format!("{part} has a pin on no node"))?;
                        nodes.push(node);
                    }
                    let mut ordered = terminals;
                    ordered.sort_by_key(|t| {
                        (
                            ends.iter().position(|pin| *pin == t.pin).unwrap_or(ends.len()),
                            t.pin.clone(),
                        )
                    });
                    let placed = Pending {
                        part,
                        device,
                        supplied,
                        nodes,
                        terminals: ordered,
                    };
                    if let Characterized::Controlled { control, .. } = &placed.device {
                        let key = sheet
                            .hierarchy
                            .by_reference(control)
                            .into_iter()
                            .find(|(at, _)| at == path);
                        let symbol = key.map(|(_, symbol)| symbol).unwrap_or_default();
                        pending.push((symbol, placed));
                        continue;
                    }
                    checked.place(placed, conditions, None);
                }
            }
        }
        if let Some(conditions) = conditions {
            for (symbol, placed) in pending {
                let path = placed
                    .terminals
                    .first()
                    .map(|t| t.path.clone())
                    .unwrap_or_default();
                let controller = natives.get(&(path, symbol)).copied();
                checked.place(placed, conditions, controller);
            }
        }
        Ok(checked)
    }

    pub fn tolerance_line(&self) -> String {
        let parts: Vec<String> = self
            .tolerances
            .iter()
            .map(|(part, stated)| match stated {
                Some(t) => format!("{part} {t}"),
                None => format!("{part} none stated"),
            })
            .collect();
        format!(
            "results are nominal, at each part's stated value; part tolerances as stated: {}",
            if parts.is_empty() {
                "no modelled part".to_owned()
            } else {
                parts.join(", ")
            }
        )
    }

    fn place(&mut self, placed: Pending, conditions: Conditions, controller: Option<ElementId>) {
        match self.expand(&placed, conditions, controller) {
            Ok((elements, inner)) => {
                for &id in &elements {
                    self.map.parts.insert(
                        id,
                        Part {
                            reference: placed.part.clone(),
                            terminals: placed.terminals.clone(),
                            rated_watts: None,
                        },
                    );
                }
                self.devices.push(Device {
                    part: placed.part,
                    ends: placed
                        .device
                        .terminals()
                        .iter()
                        .copied()
                        .zip(placed.nodes.iter().copied())
                        .collect(),
                    device: placed.device,
                    supplied: placed.supplied,
                    inner,
                    elements,
                });
            }
            Err(why) => self.unsupported.push(Unsupported {
                part: placed.part,
                kind: format!("{}: {why}", placed.supplied),
                at: placed.terminals,
                analyses: BLOCKED.to_vec(),
            }),
        }
    }

    fn expand(
        &mut self,
        placed: &Pending,
        conditions: Conditions,
        controller: Option<ElementId>,
    ) -> Result<(Vec<ElementId>, Vec<Node>), String> {
        let refused = |e: lince_network_solver::Error| {
            format!("its parameters are outside the model's domain ({e:?})")
        };
        let at = &placed.nodes;
        let mut inner = Vec::new();
        let built: Vec<Element> = match placed.device {
            Characterized::Diode {
                saturation_amps,
                emission,
                breakdown_volts: None,
            } => {
                let thermal_volts = conditions.thermal_volts().map_err(refused)? * emission;
                let model = Model::Diode {
                    saturation_amps,
                    thermal_volts,
                };
                vec![self.element(at[0], at[1], model)]
            }
            Characterized::Diode {
                saturation_amps,
                breakdown_volts: Some(volts),
                ..
            } => {
                let ids = [self.next_id(), self.next_id(), self.next_id()];
                let junction = self.fresh_node();
                inner.push(junction);
                zener(ids, at[0], at[1], junction, volts, saturation_amps, conditions)
                    .map_err(refused)?
                    .to_vec()
            }
            Characterized::Bipolar { polarity, params } => {
                let ids = [self.next_id(), self.next_id(), self.next_id(), self.next_id()];
                let placement = Placement {
                    collector: at[0],
                    base: at[1],
                    emitter: at[2],
                    ids,
                };
                params
                    .elements(polarity, placement, conditions)
                    .map_err(refused)?
                    .to_vec()
            }
            Characterized::Thermistor(thermistor) => {
                let model = thermistor.at(conditions).map_err(refused)?;
                vec![self.element(at[0], at[1], model)]
            }
            Characterized::Motor {
                ohms,
                henries,
                newton_metres_per_amp: k,
                kg_m2,
                viscous_nm_s,
            } => {
                let positive = |v: f64| v.is_finite() && v > 0.;
                let none_or_positive = |v: f64| v == 0. || positive(v);
                if !positive(ohms)
                    || !positive(k)
                    || !positive(kg_m2)
                    || !none_or_positive(henries)
                    || !none_or_positive(viscous_nm_s)
                {
                    return Err("a motor needs r, k and j above zero, and l and b at or above \
                                zero"
                        .to_owned());
                }
                let emf = self.fresh_node();
                let mut out = Vec::new();
                if henries > 0. {
                    let winding = self.fresh_node();
                    inner.push(winding);
                    out.push(self.element(at[0], winding, Model::Resistor { ohms }));
                    let coil = Model::Inductor {
                        henries,
                        initial_amps: 0.,
                    };
                    out.push(self.element(winding, emf, coil));
                } else {
                    out.push(self.element(at[0], emf, Model::Resistor { ohms }));
                }
                inner.push(emf);
                let shaft = Model::Capacitor {
                    farads: kg_m2 / (k * k),
                    initial_volts: 0.,
                };
                out.push(self.element(emf, at[1], shaft));
                if viscous_nm_s > 0. {
                    let friction = Model::Resistor {
                        ohms: k * k / viscous_nm_s,
                    };
                    out.push(self.element(emf, at[1], friction));
                }
                out
            }
            Characterized::Regulator {
                law,
                quiescent_amps,
            } => {
                let ids = [self.next_id(), self.next_id(), self.next_id()];
                regulator(ids, [at[0], at[1], at[2]], law, quiescent_amps)
                    .map_err(refused)?
                    .to_vec()
            }
            Characterized::Controlled { ref control, gain } => {
                let source = controller.ok_or_else(|| {
                    format!(
                        "control={control} names no single-element part on the same sheet for \
                         it to sense"
                    )
                })?;
                vec![self.element(at[0], at[1], Model::Controlled { source, gain })]
            }
        };
        let ids = built.iter().map(|e| e.id).collect();
        self.elements.extend(built);
        Ok((ids, inner))
    }

    fn element(&mut self, a: Node, b: Node, model: Model) -> Element {
        Element {
            id: self.next_id(),
            a,
            b,
            model,
        }
    }

    pub fn node(&self, terminal: &Terminal) -> Option<Node> {
        self.map.node_of(terminal)
    }

    pub(super) fn model_part(
        &mut self,
        ordered: &[Terminal],
        reference: &str,
        elements: Vec<Element>,
    ) {
        let parts: BTreeSet<_> = ordered.iter().map(|t| (&t.path, &t.symbol)).collect();
        self.behaviors.retain(|(path, symbol), _| !parts.contains(&(path, symbol)));
        self.limits.remove(reference);
        let ours = |t: &Terminal| parts.contains(&(&t.path, &t.symbol));
        let mut terminals: Vec<Terminal> =
            self.map.nodes.keys().filter(|t| ours(t)).cloned().collect();
        terminals.sort_by_key(|t| ordered.iter().position(|pin| pin == t).unwrap_or(ordered.len()));
        let earlier: BTreeSet<ElementId> = self
            .map
            .parts
            .iter()
            .filter(|(_, part)| part.terminals.iter().any(ours))
            .map(|(&id, _)| id)
            .collect();
        self.triggers.retain(|t| !earlier.contains(&t.drive) && !earlier.contains(&t.mirror));
        self.elements.retain(|e| !earlier.contains(&e.id));
        self.map.parts.retain(|id, _| !earlier.contains(id));
        self.devices
            .retain(|d| !d.elements.iter().any(|id| earlier.contains(id)));
        self.unsupported.retain(|u| !u.at.iter().any(ours));
        for e in &elements {
            self.next_element = self.next_element.max(e.id + 1);
            self.map.parts.insert(
                e.id,
                Part {
                    reference: reference.to_owned(),
                    terminals: terminals.clone(),
                    rated_watts: None,
                },
            );
        }
        self.elements.extend(elements);
    }

    pub(super) fn fresh_node(&mut self) -> Node {
        let node = self.next_node;
        self.next_node += 1;
        node
    }

    pub(super) fn next_id(&mut self) -> ElementId {
        let id = self.next_element;
        self.next_element += 1;
        id
    }

    pub(super) fn push(&mut self, a: Node, b: Node, model: Model) -> ElementId {
        let id = self.next_id();
        self.elements.push(Element { id, a, b, model });
        id
    }

    pub fn line(&self, sheet: &Sheet) -> String {
        let nodes = self
            .map
            .nodes()
            .map(|(node, _)| format!("node {node} = {}", self.map.at(sheet, node)))
            .collect::<Vec<_>>()
            .join(" · ");
        let parts = self
            .map
            .parts
            .iter()
            .map(|(id, part)| format!("{} = element {id}", part.reference))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{nodes} · {}",
            if parts.is_empty() {
                "no modelled part".to_owned()
            } else {
                parts
            }
        )
    }

    pub fn feed(&self, sheet: &Sheet, parts: &[Element]) -> Result<Fed, String> {
        if parts.is_empty() {
            return Ok(Fed::Cannot("no modelled part reaches the reference".to_owned()));
        }
        if parts.len() > MAX_DEVICES {
            return Ok(Fed::Cannot(format!(
                "{} parts are more than the passive dialect's {MAX_DEVICES}",
                parts.len()
            )));
        }
        let used: BTreeSet<Node> = parts.iter().flat_map(|e| [e.a, e.b]).collect();
        let mut port_nodes: Vec<Node> = vec![0];
        port_nodes.extend(used.iter().copied().filter(|&node| {
            node != 0
                && self
                    .map
                    .terminals_on(node)
                    .iter()
                    .any(|t| connector(sheet, t))
        }));
        if port_nodes.len() > MAX_PORTS {
            return Ok(Fed::Cannot(format!(
                "{} connector nodes are more than the passive dialect's {MAX_PORTS} ports",
                port_nodes.len()
            )));
        }
        let mut lines = Vec::with_capacity(parts.len());
        for e in parts {
            let Some(part) = self.map.part_of(e.id) else {
                return Err(format!(
                    "element {} is not a part of {}; only the sheet's own parts are fed",
                    e.id, sheet.path
                ));
            };
            let (prefix, value) = match e.model {
                Model::Resistor { ohms } => ('R', ohms),
                Model::Capacitor {
                    farads,
                    initial_volts,
                } if initial_volts == 0. => ('C', farads),
                Model::Inductor {
                    henries,
                    initial_amps,
                } if initial_amps == 0. => ('L', henries),
                other => {
                    return Ok(Fed::Cannot(format!(
                        "{} is {other:?}; the passive dialect carries resistors, capacitors and \
                         inductors with no stored energy only",
                        part.reference
                    )));
                }
            };
            let mut label = format!("{prefix}{}_", e.id);
            label.extend(
                part.reference
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }),
            );
            label.truncate(MAX_IDENTIFIER);
            lines.push(format!(
                "{label} {} {} {value:e}",
                self.map.label(sheet, e.a),
                self.map.label(sheet, e.b)
            ));
        }
        let ports: Vec<String> = port_nodes
            .iter()
            .map(|&node| self.map.label(sheet, node))
            .collect();
        let text = format!(
            ".SUBCKT {SUBCIRCUIT} {}\n{}\n.ENDS {SUBCIRCUIT}\n",
            ports.join(" "),
            lines.join("\n")
        );
        let feed = Feed {
            text,
            ports,
            port_nodes,
            parts: parts.to_vec(),
            origin: sheet.path.clone(),
            revision: sheet.digest.clone(),
        };
        let text = feed.text.clone();
        feed.read_back(&text)?;
        Ok(Fed::Same(feed))
    }
}

fn tolerance(fields: &BTreeMap<String, String>) -> Option<String> {
    fields
        .iter()
        .find(|(key, value)| {
            let key = key.trim();
            (key.eq_ignore_ascii_case("tolerance") || key.eq_ignore_ascii_case("tol"))
                && !value.trim().is_empty()
        })
        .map(|(_, value)| value.trim().to_owned())
}

fn connector(sheet: &Sheet, terminal: &Terminal) -> bool {
    sheet
        .hierarchy
        .symbol(&terminal.path, &terminal.symbol)
        .is_some_and(|s| declared(&s.lib_id, Some(s.value.as_str())) == Declared::Terminals)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fed {
    Same(Feed),
    Cannot(String),
}

impl Fed {
    pub fn line(&self) -> String {
        match self {
            Fed::Same(feed) => format!(
                "fed {} part(s) as {SPICE_DIALECT} on {} port(s); read back identical to the \
                 solved parts",
                feed.parts.len(),
                feed.ports.len()
            ),
            Fed::Cannot(why) => format!("not fed · {why}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feed {
    pub text: String,
    pub ports: Vec<String>,
    port_nodes: Vec<Node>,
    parts: Vec<Element>,
    origin: String,
    revision: String,
}

impl Feed {
    pub fn read_back(&self, text: &str) -> Result<(), String> {
        let profile = Profile::admit(EVALUATOR, SPICE_DIALECT)?;
        let order: Vec<&str> = self.ports.iter().map(String::as_str).collect();
        let model = PassiveModel::parse(
            profile,
            text,
            &order,
            Provenance {
                revision: self.revision.clone(),
                origin: self.origin.clone(),
                reuse_terms: "this project's own sheet".to_owned(),
            },
        )
        .map_err(|e| format!("lince-mixed-signal refused the subcircuit: {e}"))?;
        let highest = self
            .parts
            .iter()
            .flat_map(|e| [e.a, e.b])
            .chain(self.port_nodes.iter().copied())
            .max()
            .unwrap_or(0);
        let first_internal = highest + 1;
        let mut back: BTreeMap<Node, Node> = self.port_nodes.iter().map(|&n| (n, n)).collect();
        let mut internal: BTreeMap<Node, Node> = BTreeMap::new();
        for e in &self.parts {
            for node in [e.a, e.b] {
                if !self.port_nodes.contains(&node) && !internal.contains_key(&node) {
                    let lowered = first_internal + internal.len() as Node;
                    internal.insert(node, lowered);
                    back.insert(lowered, node);
                }
            }
        }
        let lowered = model
            .instantiate(&self.port_nodes, first_internal, 1)
            .map_err(|e| format!("lince-mixed-signal could not lower the subcircuit: {e}"))?;
        if lowered.len() != self.parts.len() {
            return Err(format!(
                "lince-mixed-signal read {} element(s) back from {} checked part(s)",
                lowered.len(),
                self.parts.len()
            ));
        }
        for (mine, theirs) in self.parts.iter().zip(&lowered) {
            let (a, b) = (back.get(&theirs.a).copied(), back.get(&theirs.b).copied());
            if a != Some(mine.a) || b != Some(mine.b) || theirs.model != mine.model {
                return Err(format!(
                    "lince-mixed-signal read element {} back as {:?} between nodes {:?} and {:?}, \
                     not the checked {:?} between {} and {}; the two solvers would not see one \
                     circuit",
                    mine.id, theirs.model, a, b, mine.model, mine.a, mine.b
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Findings {
    pub refusals: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn check(
    sheet: &Sheet,
    map: &Map,
    elements: &[Element],
    added: &BTreeMap<ElementId, String>,
) -> Findings {
    let name = |id: ElementId| {
        map.part_of(id)
            .map(|p| p.reference.clone())
            .or_else(|| added.get(&id).cloned())
            .unwrap_or_else(|| format!("element {id}"))
    };
    let circuit = diagnosis::Circuit {
        authority: AUTHORITY,
        parts: elements
            .iter()
            .map(|e| diagnosis::Part::native(e.id, &name(e.id), e.a, e.b, e.model))
            .collect(),
        references: vec![0],
    };
    let mut findings = Findings::default();
    for f in diagnosis::check(&circuit) {
        let mut at: Vec<String> = f.nets.iter().map(|&net| map.at(sheet, net)).collect();
        at.dedup();
        let line = format!(
            "{} · {} · at {}",
            f.kind.title(),
            f.text,
            if at.is_empty() {
                "no terminal".to_owned()
            } else {
                at.join("; ")
            }
        );
        if f.severity() == Severity::Error {
            findings.refusals.push(line);
        } else {
            findings.warnings.push(line);
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::Session;

    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/reference/ailuros/examples/Divider.ailuros"
    );
    const SHEET: &str = "electronics/divider.kicad_sch";
    const R2_VALUE: &str = "(property \"Value\" \"1k\" (at 106.68 58.42 0)";

    fn sheet_bytes() -> Vec<u8> {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("it opens");
        let (session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("a project");
        session.bytes_of(SHEET).expect("the published sheet").to_vec()
    }

    fn with_r2_value(value: &str) -> Sheet {
        let text = String::from_utf8(sheet_bytes()).expect("the sheet is text");
        assert_eq!(text.matches(R2_VALUE).count(), 1, "R2's value field is where it was");
        let changed = text.replace(
            R2_VALUE,
            &format!("(property \"Value\" \"{value}\" (at 106.68 58.42 0)"),
        );
        Sheet::parse(SHEET, changed.as_bytes()).expect("the edited sheet reads")
    }

    fn terminal(sheet: &Sheet, text: &str) -> Terminal {
        sheet.resolve(text).expect("a terminal of the sheet")
    }

    #[test]
    fn divider_maps_terminals_to_nodes_and_back() {
        let sheet = Sheet::parse(SHEET, &sheet_bytes()).expect("the sheet reads");
        let ret = terminal(&sheet, "J1.3");
        let c = Checked::of(&sheet, &ret).expect("it compiles");
        assert!(c.unsupported.is_empty(), "{:?}", c.unsupported);
        assert_eq!(c.node(&ret), Some(0), "the chosen reference is node 0");

        let mut seen = 0;
        for (node, on) in c.map.nodes() {
            for t in on {
                assert_eq!(c.node(t), Some(node), "{} maps back to its own node", sheet.display(t));
                seen += 1;
            }
        }
        assert_eq!(seen, 7, "J1's three pins and two pins of each resistor");

        let sense = c.node(&terminal(&sheet, "J1.2")).expect("J1.2 has a node");
        let shown: Vec<String> = c
            .map
            .terminals_on(sense)
            .iter()
            .map(|t| sheet.short(t))
            .collect();
        assert_eq!(shown.len(), 3, "{shown:?}");
        assert!(shown.contains(&"J1.2".to_owned()), "{shown:?}");
        assert_eq!(
            shown.iter().filter(|s| s.starts_with("R1.")).count(),
            1,
            "{shown:?}"
        );
        assert_eq!(
            shown.iter().filter(|s| s.starts_with("R2.")).count(),
            1,
            "{shown:?}"
        );

        assert_eq!(c.elements.len(), 2, "R1 and R2; J1 is terminals alone");
        for e in &c.elements {
            let part = c.map.part_of(e.id).expect("every element is a part");
            assert_eq!(e.model, Model::Resistor { ohms: 1000. }, "{} is 1k", part.reference);
            assert_eq!(c.node(&part.terminals[0]), Some(e.a));
            assert_eq!(c.node(&part.terminals[1]), Some(e.b));
            for t in &part.terminals {
                assert_eq!(c.map.element_of(t), Some(e.id));
            }
        }
        assert_eq!(c.map.element_of(&ret), None, "a connector pin is no element");
        let line = c.line(&sheet);
        assert!(line.contains("node 0 = ") && line.contains("J1.3 (RET)"), "{line}");
    }

    #[test]
    fn one_checked_circuit_feeds_both_solvers() {
        let sheet = with_r2_value("2k");
        let ret = terminal(&sheet, "RET");
        let c = Checked::of(&sheet, &ret).expect("it compiles");
        let fed = c.feed(&sheet, &c.elements).expect("the feed reads back");
        let Fed::Same(feed) = &fed else {
            panic!("two resistors are carried: {fed:?}");
        };
        assert_eq!(feed.ports.len(), 3, "{:?}", feed.ports);
        assert!(feed.ports[0].starts_with("n0_J1_3"), "{:?}", feed.ports);
        assert!(feed.text.contains(" 2e3\n"), "R2 is written as a plain decimal: {}", feed.text);

        let tampered = feed.text.replacen(" 2e3\n", " 2.2e3\n", 1);
        assert_ne!(tampered, feed.text);
        assert!(feed.read_back(&tampered).is_err(), "a changed value must not pass");
        let first = feed.text.lines().nth(1).expect("a device line").to_owned();
        let words: Vec<&str> = first.split(' ').collect();
        let swapped = format!("{} {} {} {}", words[0], words[2], words[1], words[3]);
        let reversed = feed.text.replacen(&first, &swapped, 1);
        assert!(feed.read_back(&reversed).is_err(), "a reversed element must not pass");
    }

    #[test]
    fn unsupported_model_is_reported_at_its_pins() {
        let sheet = with_r2_value("TMP36");
        let ret = terminal(&sheet, "RET");
        let c = Checked::of(&sheet, &ret).expect("it still compiles");
        assert_eq!(c.elements.len(), 1, "R1 alone is modelled; R2 is not replaced");
        assert_eq!(c.unsupported.len(), 1, "{:?}", c.unsupported);
        let u = &c.unsupported[0];
        assert_eq!(u.part, "R2");
        assert!(u.kind.contains("TMP36"), "{u:?}");
        let pins: Vec<String> = u.at.iter().map(|t| sheet.short(t)).collect();
        assert_eq!(pins, vec!["R2.1".to_owned(), "R2.2".to_owned()]);
        assert!(u.analyses.contains(&"operating point"));
        let line = u.line(&sheet);
        assert!(line.starts_with("R2 (") && line.contains("R2.1") && line.contains("R2.2"), "{line}");
    }

    #[test]
    fn a_part_modelled_from_elsewhere_replaces_what_it_compiled_to() {
        let sheet = with_r2_value("TMP36");
        let ret = terminal(&sheet, "RET");
        let mut c = Checked::of(&sheet, &ret).expect("it compiles");
        let r2 = c.unsupported[0].at.clone();
        let (a, b) = (
            c.node(&r2[0]).expect("R2.1 is a node"),
            c.node(&r2[1]).expect("R2.2 is a node"),
        );
        let id = c.next_id();
        let element = Element {
            id,
            a,
            b,
            model: Model::Resistor { ohms: 2000. },
        };
        c.model_part(&r2, "R2", vec![element]);
        assert!(c.unsupported.is_empty(), "{:?}", c.unsupported);
        assert_eq!(c.elements.len(), 2, "R1 and the new R2");
        let part = c.map.part_of(id).expect("registered");
        assert_eq!(part.reference, "R2");
        assert_eq!(part.terminals, r2, "on R2's own pins");
        assert!(c.next_id() > id, "its id is taken");

        c.model_part(&r2, "R2", Vec::new());
        assert_eq!(c.elements.len(), 1, "R1 alone");
        assert!(c.map.part_of(id).is_none());
    }

    #[test]
    fn design_check_findings_are_said_at_terminals() {
        let sheet = with_r2_value("0");
        let ret = terminal(&sheet, "RET");
        let c = Checked::of(&sheet, &ret).expect("it compiles");
        let found = check(&sheet, &c.map, &c.elements, &BTreeMap::new());
        assert!(
            found
                .refusals
                .iter()
                .any(|r| r.contains("R2") && r.contains("J1.2 (SENSE)")),
            "{found:?}"
        );
        let good = Sheet::parse(SHEET, &sheet_bytes()).expect("the sheet reads");
        let c = Checked::of(&good, &terminal(&good, "RET")).expect("it compiles");
        let mut with_source = c.elements.clone();
        let vin = c.node(&terminal(&good, "VIN")).expect("VIN has a node");
        with_source.push(Element {
            id: 99,
            a: vin,
            b: 0,
            model: Model::Voltage { volts: 5. },
        });
        let added = BTreeMap::from([(99, "virtual source".to_owned())]);
        let clean = check(&good, &c.map, &with_source, &added);
        assert!(clean.refusals.is_empty(), "{clean:?}");
    }
}
