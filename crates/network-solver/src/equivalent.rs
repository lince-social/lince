use crate::{Element, ElementId, Error, Group, Model, Node, groups, transition::Fidelity};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Coverage {
    pub terminals: Vec<Node>,
    pub analyses: Vec<&'static str>,
    pub small_signal: bool,
    pub operating_point: BTreeMap<ElementId, f64>,
    pub conditions: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Thevenin {
    basis: Extraction,
    pub open_volts: f64,
    pub ohms: f64,
    pub terminals: [Node; 2],
    pub covers: Coverage,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct Extraction {
    elements: std::sync::Arc<[Element]>,
    authority: u64,
    revision: u64,
    terminals: [Node; 2],
    values: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Output {
    TerminalVoltage,
    TerminalCurrent,
    SourceCurrent,
    InternalNode,
}

impl Thevenin {
    pub fn supplies(&self, output: Output) -> bool {
        matches!(output, Output::TerminalVoltage | Output::TerminalCurrent)
    }
    pub fn missing(&self, required: &[Output]) -> Vec<Output> {
        required
            .iter()
            .copied()
            .filter(|&output| !self.supplies(output))
            .collect()
    }
    pub fn select(&self, required: &[Output]) -> Fidelity {
        if self.missing(required).is_empty() {
            Fidelity::Reduced
        } else {
            Fidelity::Detailed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    pub unknowns: usize,
    pub elements: usize,
    pub retained_bytes: usize,
}

impl Work {
    pub fn of(group: &Group) -> Self {
        Self {
            unknowns: group.unknowns(),
            elements: group.elements().len(),
            retained_bytes: group.retained_bytes(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub original: Work,
    pub substitute: Work,
    pub switch: Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saving {
    pub unknowns: usize,
    pub elements: usize,
    pub retained_bytes: usize,
}

impl Measured {
    pub fn of(original: &Group, substitute: &Group) -> Self {
        let original = Work::of(original);
        Self {
            original,
            substitute: Work::of(substitute),
            switch: original,
        }
    }
    pub fn saving(&self) -> Option<Saving> {
        let (o, s) = (self.original, self.substitute);
        (s.unknowns < o.unknowns && s.elements < o.elements && s.retained_bytes < o.retained_bytes)
            .then(|| Saving {
                unknowns: o.unknowns - s.unknowns,
                elements: o.elements - s.elements,
                retained_bytes: o.retained_bytes - s.retained_bytes,
            })
    }
}

fn operating(group: &Group, node: Node) -> Result<f64, Error> {
    match group.dc_across(node)? {
        Some(volts) => Ok(volts),
        None => group.volts(node),
    }
}

fn linearized(model: Model, across: f64) -> Result<(Model, bool), Error> {
    Ok(match model {
        Model::Voltage { .. } => (Model::Voltage { volts: 0. }, false),
        Model::Current { .. } => (Model::Current { amps: 0. }, false),
        Model::Capacitor { .. } => (Model::Current { amps: 0. }, false),
        Model::Inductor { .. } => (Model::Voltage { volts: 0. }, false),
        kept @ (Model::Resistor { .. } | Model::Switch { .. }) => (kept, false),
        Model::Diode {
            saturation_amps,
            thermal_volts,
        } => {
            let siemens = saturation_amps / thermal_volts * (across / thermal_volts).exp();
            let ohms = 1. / siemens;
            if !(ohms.is_finite() && ohms > 0.) {
                return Err(Error::Unsupported(
                    "a diode's slope at the operating point is not a finite positive resistance",
                ));
            }
            (Model::Resistor { ohms }, true)
        }
        Model::Heat { .. } => {
            return Err(Error::Unsupported(
                "a heat element is a cross-domain source, not an electrical one: its through \
                 value is a power on a thermal ladder and no two electrical terminals carry it",
            ));
        }
        Model::Controlled { .. } => {
            return Err(Error::Unsupported(
                "a controlled source depends on another element's current: it has no \
                 two-terminal equivalent of its own",
            ));
        }
        Model::Regulator { .. } => {
            return Err(Error::Unsupported(
                "a regulator's output depends on the voltage across its input: it has no \
                 two-terminal equivalent of its own",
            ));
        }
    })
}

pub fn extract(group: &Group, terminals: [Node; 2]) -> Result<Thevenin, Error> {
    let [high, low] = terminals;
    if high == low {
        return Err(Error::Unsupported("the two terminals are the same node"));
    }
    for node in terminals {
        if !group.has_node(node) {
            return Err(Error::UnknownPort);
        }
    }
    if !group.state.couplings.is_empty() {
        return Err(Error::Unsupported(
            "a coupled group has no DC terminal equivalent in this version",
        ));
    }
    let open_volts = operating(group, high)? - operating(group, low)?;
    let mut parts = Vec::new();
    let mut next_id = 0;
    let mut operating_point = BTreeMap::new();
    for element in group.elements() {
        let across = operating(group, element.a)? - operating(group, element.b)?;
        let (model, linearised) = linearized(element.model, across)?;
        if linearised {
            operating_point.insert(element.id, across);
        }
        next_id = next_id.max(element.id.checked_add(1).ok_or(Error::ResourceLimit)?);
        parts.push(Element { model, ..element });
    }
    parts.push(Element {
        id: next_id,
        a: low,
        b: high,
        model: Model::Current { amps: 1. },
    });
    let reference = group.reference();
    let mut probe = groups(0, 0, &parts, &[reference])?;
    if probe.len() != 1 {
        return Err(Error::Unsupported(
            "zeroing the sources split the sub-network at its terminals",
        ));
    }
    let probe = probe.remove(0);
    let ohms = probe.volts(high)? - probe.volts(low)?;
    if !ohms.is_finite() || ohms <= 0. {
        return Err(Error::Unsupported(
            "the terminals are shorted or the interior is not passive",
        ));
    }
    let interior = if operating_point.is_empty() {
        "linear resistive interior".to_string()
    } else {
        let point = operating_point
            .iter()
            .map(|(id, volts)| format!("element {id} at {volts:.6} V"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("small-signal interior linearised about {point}, valid near that point alone")
    };
    Ok(Thevenin {
        basis: Extraction {
            elements: group.elements().into(),
            authority: group.state.authority,
            revision: group.revision(),
            terminals,
            values: [open_volts, ohms],
        },
        open_volts,
        ohms,
        terminals,
        revision: group.revision(),
        covers: Coverage {
            terminals: vec![high, low],
            analyses: vec!["dc"],
            small_signal: !operating_point.is_empty(),
            operating_point,
            conditions: format!(
                "open-circuit DC operating point of revision {} at {} ns, \
                 {interior}, sources zeroed for the resistance; \
                 no frequency, transient, noise or temperature coverage",
                group.revision(),
                group.time_ns()
            ),
        },
    })
}

pub fn substitute(
    group: &mut Group,
    revision: u64,
    inner: &BTreeSet<ElementId>,
    equivalent: &Thevenin,
) -> Result<(), Error> {
    if revision != group.revision() {
        return Err(Error::StaleRevision {
            expected: group.revision(),
            found: revision,
        });
    }
    if equivalent.revision != group.revision() {
        return Err(Error::StaleRevision {
            expected: group.revision(),
            found: equivalent.revision,
        });
    }
    let [high, low] = equivalent.terminals;
    if !(equivalent.open_volts.is_finite() && equivalent.ohms.is_finite() && equivalent.ohms > 0.) {
        return Err(Error::InvalidModel);
    }
    let parts = group.elements();
    let known: BTreeMap<ElementId, Element> = parts.iter().map(|e| (e.id, *e)).collect();
    for &id in inner {
        if !known.contains_key(&id) {
            return Err(Error::BatchRejected {
                element: id,
                reason: "no such element in this group",
            });
        }
    }
    if inner.is_empty() {
        return Err(Error::Unsupported("the substitution replaces nothing"));
    }
    let basis = &equivalent.basis;
    if !group.state.couplings.is_empty()
        || basis.authority != group.state.authority
        || basis.revision != revision
        || basis.terminals != equivalent.terminals
        || equivalent.covers.terminals != equivalent.terminals
        || basis.values != [equivalent.open_volts, equivalent.ohms]
        || inner.len() != basis.elements.len()
        || basis.elements.iter().any(|e| !inner.contains(&e.id) || known.get(&e.id) != Some(e))
    {
        return Err(Error::Unsupported(
            "the replacement must cover the same circuit and declared terminals as its extraction",
        ));
    }
    let mut kept = Vec::new();
    let mut outside = BTreeSet::from([high, low]);
    let mut next_id = 0;
    let mut next_node = 0;
    for element in &parts {
        next_id = next_id.max(element.id.checked_add(1).ok_or(Error::ResourceLimit)?);
        for node in [element.a, element.b] {
            next_node = next_node.max(node.checked_add(1).ok_or(Error::ResourceLimit)?);
        }
        if !inner.contains(&element.id) {
            let reads = match element.model {
                Model::Heat { source } | Model::Controlled { source, .. } => Some(source),
                Model::Regulator { input, .. } => Some(input),
                _ => None,
            };
            if reads.is_some_and(|id| inner.contains(&id)) {
                return Err(Error::Unsupported(
                    "an external signal or heat source still reads a replaced element",
                ));
            }
            outside.extend([element.a, element.b]);
            kept.push(*element);
        }
    }
    let interior: BTreeSet<Node> = inner
        .iter()
        .filter_map(|id| known.get(id))
        .flat_map(|e| [e.a, e.b])
        .filter(|n| *n != high && *n != low)
        .collect();
    if interior.iter().any(|n| outside.contains(n)) {
        return Err(Error::Unsupported(
            "an element outside the substitution still touches an internal node",
        ));
    }
    kept.push(Element {
        id: next_id,
        a: next_node,
        b: low,
        model: Model::Voltage {
            volts: equivalent.open_volts,
        },
    });
    kept.push(Element {
        id: next_id.checked_add(1).ok_or(Error::ResourceLimit)?,
        a: next_node,
        b: high,
        model: Model::Resistor {
            ohms: equivalent.ohms,
        },
    });
    group.rebuild(kept)
}
