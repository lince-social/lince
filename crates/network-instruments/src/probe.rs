use lince_network_solver::{Element, ElementId, Error, Group, Model, Node};
use lince_wire::stepping::{Dim, Ty};

use crate::watch::Reading;

pub const VOLT: Dim = Dim([2, 1, -3, -1, 0, 0, 0]);

pub type ProbeId = usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quantity {
    Voltage { plus: Node, minus: Node },
    Current { element: ElementId },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loading {
    Ideal,
    Input { ohms: f64, element: ElementId },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub name: String,
    pub quantity: Quantity,
    pub loading: Loading,
}

impl Probe {
    pub fn ideal(name: &str, plus: Node, minus: Node) -> Probe {
        Probe {
            name: name.to_string(),
            quantity: Quantity::Voltage { plus, minus },
            loading: Loading::Ideal,
        }
    }

    pub fn meter(name: &str, plus: Node, minus: Node, ohms: f64, element: ElementId) -> Probe {
        Probe {
            name: name.to_string(),
            quantity: Quantity::Voltage { plus, minus },
            loading: Loading::Input { ohms, element },
        }
    }

    pub fn current(name: &str, element: ElementId) -> Probe {
        Probe {
            name: name.to_string(),
            quantity: Quantity::Current { element },
            loading: Loading::Ideal,
        }
    }

    pub fn unit(&self) -> &'static str {
        match self.quantity {
            Quantity::Voltage { .. } => "V",
            Quantity::Current { .. } => "A",
        }
    }

    pub fn ty(&self) -> Ty {
        match self.quantity {
            Quantity::Voltage { .. } => Ty::real(VOLT),
            Quantity::Current { .. } => Ty::real(Dim::CURRENT),
        }
    }

    pub fn read(&self, group: &Group) -> Result<f64, Error> {
        match self.quantity {
            Quantity::Voltage { plus, minus } => Ok(group.volts(plus)? - group.volts(minus)?),
            Quantity::Current { element } => group.amps(element),
        }
    }

    pub fn loading_element(&self) -> Option<Element> {
        match (self.loading, self.quantity) {
            (Loading::Input { ohms, element }, Quantity::Voltage { plus, minus }) => {
                Some(Element {
                    id: element,
                    a: plus,
                    b: minus,
                    model: Model::Resistor { ohms },
                })
            }
            _ => None,
        }
    }

    pub fn check(&self, group: &Group) -> Result<(), Error> {
        match self.quantity {
            Quantity::Voltage { plus, minus } => {
                for node in [plus, minus] {
                    if !group.has_node(node) {
                        return Err(Error::UnknownPort);
                    }
                }
                if let Loading::Input { ohms, .. } = self.loading
                    && (plus == minus || !ohms.is_finite() || ohms <= 0.)
                {
                    return Err(Error::InvalidModel);
                }
            }
            Quantity::Current { element } => {
                if self.loading != Loading::Ideal {
                    return Err(Error::InvalidModel);
                }
                group.amps(element)?;
            }
        }
        Ok(())
    }

    pub fn single_ended(&self, group: &Group) -> Option<Node> {
        match self.quantity {
            Quantity::Voltage { plus, minus }
                if minus == group.reference() && plus != group.reference() =>
            {
                Some(plus)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub name: String,
    pub plus: String,
    pub minus: Option<String>,
    pub loading: Loading,
    pub quantity: Quantity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unresolved {
    pub placement: String,
    pub terminal: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bound {
    To(Node),
    Unbound { terminal: String, since_ns: u64 },
}

impl Placement {
    pub fn resolve(
        &self,
        node_of: &dyn Fn(&str) -> Option<Node>,
        element_of: &dyn Fn(&str) -> Option<ElementId>,
    ) -> Result<(Probe, Node), Unresolved> {
        let missing = |terminal: &str| Unresolved {
            placement: self.name.clone(),
            terminal: terminal.to_string(),
        };
        let named_node = |terminal: &str, fallback: Node| {
            if terminal.is_empty() {
                return Ok(fallback);
            }
            node_of(terminal).ok_or_else(|| missing(terminal))
        };
        let quantity = match self.quantity {
            Quantity::Voltage { plus, minus } => {
                let plus = named_node(&self.plus, plus)?;
                let minus = match &self.minus {
                    Some(terminal) => named_node(terminal, minus)?,
                    None => minus,
                };
                Quantity::Voltage { plus, minus }
            }
            Quantity::Current { element } => {
                let element = if self.plus.is_empty() {
                    element
                } else {
                    element_of(&self.plus).ok_or_else(|| missing(&self.plus))?
                };
                Quantity::Current { element }
            }
        };
        let net = match quantity {
            Quantity::Voltage { plus, .. } => plus,
            Quantity::Current { .. } => named_node(&self.plus, 0)?,
        };
        Ok((
            Probe {
                name: self.name.clone(),
                quantity,
                loading: self.loading,
            },
            net,
        ))
    }
}

pub fn place(
    placements: &[Placement],
    node_of: &dyn Fn(&str) -> Option<Node>,
    element_of: &dyn Fn(&str) -> Option<ElementId>,
) -> Result<Vec<Probe>, Unresolved> {
    placements
        .iter()
        .map(|p| p.resolve(node_of, element_of).map(|(probe, _)| probe))
        .collect()
}

pub fn loading_elements(probes: &[Probe]) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for element in probes.iter().filter_map(Probe::loading_element) {
        if !out.iter().any(|e| e.id == element.id) {
            out.push(element);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub placement: Placement,
    pub bound: Bound,
    probe: Option<Probe>,
}

impl Placed {
    pub fn new(
        placement: Placement,
        node_of: &dyn Fn(&str) -> Option<Node>,
        element_of: &dyn Fn(&str) -> Option<ElementId>,
        now_ns: u64,
    ) -> Placed {
        match placement.resolve(node_of, element_of) {
            Ok((probe, net)) => Placed {
                placement,
                bound: Bound::To(net),
                probe: Some(probe),
            },
            Err(unresolved) => Placed {
                placement,
                bound: Bound::Unbound {
                    terminal: unresolved.terminal,
                    since_ns: now_ns,
                },
                probe: None,
            },
        }
    }

    pub fn probe(&self) -> Option<&Probe> {
        self.probe.as_ref()
    }

    pub fn is_bound(&self) -> bool {
        self.probe.is_some()
    }

    pub fn read(&self, group: &Group) -> Reading {
        match self.probe.as_ref().map(|p| p.read(group)) {
            Some(Ok(value)) => Reading::Valid(value),
            Some(Err(_)) | None => Reading::Unavailable,
        }
    }

    pub fn unbind(&mut self, terminal: &str, now_ns: u64) {
        self.probe = None;
        self.bound = Bound::Unbound {
            terminal: terminal.to_string(),
            since_ns: now_ns,
        };
    }

    pub fn rebind(
        &mut self,
        node_of: &dyn Fn(&str) -> Option<Node>,
        element_of: &dyn Fn(&str) -> Option<ElementId>,
        now_ns: u64,
    ) -> Result<(), Unresolved> {
        self.bind(node_of, element_of, now_ns)
    }

    fn bind(
        &mut self,
        node_of: &dyn Fn(&str) -> Option<Node>,
        element_of: &dyn Fn(&str) -> Option<ElementId>,
        now_ns: u64,
    ) -> Result<(), Unresolved> {
        match self.placement.resolve(node_of, element_of) {
            Ok((probe, net)) => {
                self.probe = Some(probe);
                self.bound = Bound::To(net);
                Ok(())
            }
            Err(unresolved) => {
                self.unbind(&unresolved.terminal, now_ns);
                Err(unresolved)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
    pub ideal: f64,
    pub loaded: f64,
    pub load_ohms: f64,
    pub unit: &'static str,
}

impl Observed {
    pub fn effect(&self) -> f64 {
        self.loaded - self.ideal
    }
}

pub fn compare_loading(
    group: &Group,
    plus: Node,
    minus: Node,
    ohms: f64,
    element: ElementId,
) -> Result<Observed, Error> {
    if plus == minus || !ohms.is_finite() || ohms <= 0. {
        return Err(Error::InvalidModel);
    }
    let ideal = group.volts(plus)? - group.volts(minus)?;
    let mut loaded = Group::from_state(&group.get_state())?;
    loaded.insert(
        loaded.revision(),
        Element {
            id: element,
            a: plus,
            b: minus,
            model: Model::Resistor { ohms },
        },
    )?;
    Ok(Observed {
        ideal,
        loaded: loaded.volts(plus)? - loaded.volts(minus)?,
        load_ohms: ohms,
        unit: "V",
    })
}
