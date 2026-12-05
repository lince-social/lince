//! Probes (EWB.T01, DEB.4): what is measured, and what the instrument adds to the circuit.
//!
//! A probe reads accepted solver state and nothing else: there is no second sampling path. An
//! ideal probe is a numerical observer and leaves the circuit as it is. A meter declares its
//! loading, a finite input resistance between its two tips, which enters the circuit as an
//! ordinary resistor through the solver's explicit topology edit.

use lince_network_solver::{Element, ElementId, Error, Group, Model, Node};
use lince_wire::stepping::{Dim, Ty};

/// The dimension of a voltage: kg·m²·s⁻³·A⁻¹.
pub const VOLT: Dim = Dim([2, 1, -3, -1, 0, 0, 0]);

/// A probe of a bench, by the order it was attached.
pub type ProbeId = usize;

/// What a probe measures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quantity {
    /// The voltage of `plus` relative to `minus`: differential, or against the group's reference
    /// when `minus` is that reference.
    Voltage { plus: Node, minus: Node },
    /// The current through an element, positive from its terminal a to its terminal b.
    Current { element: ElementId },
}

/// The probe's declared loading on the circuit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loading {
    /// An ideal observer: it adds nothing to the circuit.
    Ideal,
    /// A voltmeter's finite input resistance, inserted between its tips as the element `element`.
    Input { ohms: f64, element: ElementId },
}

/// A probe: its name, what it measures and its declared loading.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub name: String,
    pub quantity: Quantity,
    pub loading: Loading,
}

impl Probe {
    /// An ideal differential voltage probe.
    pub fn ideal(name: &str, plus: Node, minus: Node) -> Probe {
        Probe {
            name: name.to_string(),
            quantity: Quantity::Voltage { plus, minus },
            loading: Loading::Ideal,
        }
    }

    /// A voltmeter of input resistance `ohms`, whose loading enters the circuit as `element`.
    pub fn meter(name: &str, plus: Node, minus: Node, ohms: f64, element: ElementId) -> Probe {
        Probe {
            name: name.to_string(),
            quantity: Quantity::Voltage { plus, minus },
            loading: Loading::Input { ohms, element },
        }
    }

    /// An ideal current probe on an element.
    pub fn current(name: &str, element: ElementId) -> Probe {
        Probe {
            name: name.to_string(),
            quantity: Quantity::Current { element },
            loading: Loading::Ideal,
        }
    }

    /// The unit its readings are in.
    pub fn unit(&self) -> &'static str {
        match self.quantity {
            Quantity::Voltage { .. } => "V",
            Quantity::Current { .. } => "A",
        }
    }

    /// The type of its reading, as a port of the stepping interface carries it.
    pub fn ty(&self) -> Ty {
        match self.quantity {
            Quantity::Voltage { .. } => Ty::real(VOLT),
            Quantity::Current { .. } => Ty::real(Dim::CURRENT),
        }
    }

    /// Its reading now, from the group's accepted state.
    pub fn read(&self, group: &Group) -> Result<f64, Error> {
        match self.quantity {
            Quantity::Voltage { plus, minus } => Ok(group.volts(plus)? - group.volts(minus)?),
            Quantity::Current { element } => group.amps(element),
        }
    }

    /// The element its loading adds to the circuit; `None` for an ideal probe.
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

    /// Whether the probe can be attached to `group`: its tips or element are in the group, and a
    /// meter measures a voltage between two distinct nets with a positive finite resistance.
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

    /// Whether this voltage is measured against the group's reference, so that the solver can
    /// locate a crossing of it to the nanosecond: the node measured, when it is.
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
