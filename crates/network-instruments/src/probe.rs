//! Probes (EWB.T01, DEB.4): what is measured, and what the instrument adds to the circuit.
//!
//! A probe reads accepted solver state and nothing else: there is no second sampling path. An
//! ideal probe is a numerical observer and leaves the circuit as it is. A meter declares its
//! loading, a finite input resistance between its two tips, which enters the circuit as an
//! ordinary resistor through the solver's explicit topology edit.
//!
//! - **Placed on terminals, not on nodes.** A [`Placement`] names the terminals the builder
//!   selected; [`place`] resolves those names to solver nodes through a mapping the caller owns.
//!   A node number is an artefact of compilation and is never what a reading is reported at.
//! - **A lost terminal.** A [`Placed`] probe whose terminal is gone is [`Bound::Unbound`] from
//!   the instant it went, and reads [`Reading::Unavailable`]: never the last value shown as a
//!   current one, and never zero.
//! - **One meter, one load.** [`loading_elements`] gives one element per meter however many
//!   displays show it, so a second display cannot insert a second resistor.
//! - **Ideal against loaded.** [`compare_loading`] asks the same question twice and reports the
//!   difference as the instrument's own effect, beside the reading rather than inside it.

use lince_network_solver::{Element, ElementId, Error, Group, Model, Node};
use lince_wire::stepping::{Dim, Ty};

use crate::watch::Reading;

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

/// A probe placed on named terminals. A node number is an artefact of compilation; a reading is
/// reported at the terminal the builder selected.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub name: String,
    /// The terminal the positive lead is on, and for a current the terminal whose branch is
    /// inspected. Empty keeps whatever `quantity` already carries.
    pub plus: String,
    /// The terminal the negative lead is on. `None` keeps `quantity`'s own `minus`, which the
    /// caller sets to the net its readings are measured against.
    pub minus: Option<String>,
    pub loading: Loading,
    /// What is measured. Its node and element fields are what an unnamed terminal falls back on:
    /// a named one resolves through the mapping and wins.
    pub quantity: Quantity,
}

/// A terminal a placement names that the mapping does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unresolved {
    /// The placement's name.
    pub placement: String,
    /// The terminal that is not there.
    pub terminal: String,
}

/// Where a placed probe's positive lead actually is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bound {
    /// On this net of the solver's group.
    To(Node),
    /// The terminal is gone. The probe stays placed, with its leads and its loading as they
    /// were, and reads nothing until the builder reconnects it.
    Unbound { terminal: String, since_ns: u64 },
}

impl Placement {
    /// The probe this placement is, and the net its positive lead is on.
    ///
    /// Every terminal a placement names must be in the mapping: a voltage needs its two nets, a
    /// current needs the element whose branch it inspects and the net its lead is on. A name the
    /// mapping does not have is [`Unresolved`] by that name, never by a node number.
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

/// Resolve named terminals to solver nodes through a mapping the caller owns.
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

/// The elements a set of probes adds to the circuit: one per meter, whatever the probes say.
///
/// Two displays of one meter name one element, so this is where the second resistor is refused:
/// the first placement of an id stands and every later one is the same instrument seen again.
pub fn loading_elements(probes: &[Probe]) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for element in probes.iter().filter_map(Probe::loading_element) {
        if !out.iter().any(|e| e.id == element.id) {
            out.push(element);
        }
    }
    out
}

/// A placement, the probe it resolves to and the terminal it has lost, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub placement: Placement,
    pub bound: Bound,
    /// The resolved probe; `None` exactly while it is unbound.
    probe: Option<Probe>,
}

impl Placed {
    /// A placement bound through the caller's mapping. A terminal the mapping does not have
    /// leaves the probe unbound from `now_ns`, with the reason: nothing is placed on a guess.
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

    /// The resolved probe; `None` while it is unbound.
    pub fn probe(&self) -> Option<&Probe> {
        self.probe.as_ref()
    }

    pub fn is_bound(&self) -> bool {
        self.probe.is_some()
    }

    /// Its reading now, from the group's accepted state.
    ///
    /// An unbound probe reads [`Reading::Unavailable`]: not the last value it had, which would
    /// be a stale number shown as a current one, and not zero, which would be a measurement
    /// nobody made. A bound probe whose net or element the group has lost reads the same way.
    pub fn read(&self, group: &Group) -> Reading {
        match self.probe.as_ref().map(|p| p.read(group)) {
            Some(Ok(value)) => Reading::Valid(value),
            Some(Err(_)) | None => Reading::Unavailable,
        }
    }

    /// The terminal `terminal` disappeared at `now_ns`: the probe is unbound until the builder
    /// reconnects it.
    pub fn unbind(&mut self, terminal: &str, now_ns: u64) {
        self.probe = None;
        self.bound = Bound::Unbound {
            terminal: terminal.to_string(),
            since_ns: now_ns,
        };
    }

    /// Bound again through the mapping, as the builder reconnecting it. It stays unbound, with
    /// the terminal that is still missing, when the mapping still does not have it.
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

/// The same question asked twice: with an ideal observer and with a meter of stated input
/// resistance. The difference is the instrument's own effect, and it belongs beside the reading
/// rather than hidden inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
    pub ideal: f64,
    pub loaded: f64,
    pub load_ohms: f64,
    pub unit: &'static str,
}

impl Observed {
    /// What the instrument itself changed: the loaded reading minus the ideal one. It is
    /// negative where the meter pulls the reading down, which a divider's does.
    pub fn effect(&self) -> f64 {
        self.loaded - self.ideal
    }
}

/// The voltage of `plus` against `minus` as an ideal observer reads it and as a meter of `ohms`
/// input resistance reads it, that meter entering the circuit as the element `element`.
///
/// The group is borrowed and is not touched: the loaded reading comes from a private copy of its
/// checkpoint with the meter inserted through the solver's own topology edit, so the circuit the
/// caller holds keeps its element set, its revision and its state.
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
