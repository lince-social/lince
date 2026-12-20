//! A terminal equivalent for a sub-network: the ideal source and series resistance a second
//! circuit cannot tell apart from the original at two declared terminals.
//!
//! The substitution replaces only what the next component can ignore. It carries the terminal
//! voltage and the terminal current and nothing else: the internal nodes and the internal
//! sources' own currents are outside its coverage, so a request for battery current against an
//! output-only equivalent must be refused rather than answered from it. Every claim here is for
//! the DC operating point alone; frequency, transient, noise and temperature coverage are not
//! established by this version and [`Coverage`] says so.
//!
//! **The resistance.** The Thévenin resistance is obtained by *zeroing the independent sources
//! and driving a unit test current*: every voltage source becomes a short (0 V), every current
//! source an open (0 A), every capacitor an open and every inductor a short — the DC limits of
//! the storage elements — then one ampere is injected into the first terminal and withdrawn
//! from the second, and the resulting terminal voltage is the resistance in ohms. A one-ampere
//! probe on a linear network needs no scaling, and the method reports a floating or shorted
//! interior through the ordinary [`Error::Singular`] path instead of a silent number. The
//! two-load method would need two extra solves and a well-chosen load; this needs one solve.
//!
//! **The operating point.** A non-linear element has no one resistance; it has a slope. So
//! `extract` solves the group's DC operating point first and *linearises* each non-linear
//! element about it: a diode contributes its incremental conductance `g = dI/dV =
//! Is·exp(V/Vt)/Vt` at the voltage `V` it stands at, and the bias current it carries beside
//! that slope is an independent source of the small-signal network, zeroed with every other
//! one. What comes out is a **small-signal** equivalent: it reproduces the terminal current for
//! small departures from that point and is wrong far from it, so [`Coverage::small_signal`] and
//! [`Coverage::operating_point`] travel with the result and say where it holds — a deliberately
//! simplified trial with its assumptions attached, never a bare number. A group whose interior
//! is already linear takes the same path with nothing to linearise, and its equivalent is exact
//! at any terminal current.
//!
//! **Stale evidence.** An equivalent names the revision of the group it was taken from, and
//! [`substitute`] refuses it against any other revision: a resistor edit after extraction makes
//! the numbers evidence about a circuit that no longer exists.
//!
//! **A saving is measured, never assumed.** [`Work::of`] reads what one solve of a group costs
//! from the solver itself — its unknowns, its elements and its retained bytes — and
//! [`Measured::saving`] claims a saving only when the substitute is measurably smaller on all of
//! them. Taking the equivalent costs one solve of the original's size, which
//! [`Measured::switch`] carries. A two-resistor divider is a correctness test, not a saving: its
//! substitute solves as many unknowns as the original.
//!
//! **What has no two-terminal equivalent.** A [`Model::Heat`] element is a cross-domain source:
//! its through value is a power delivered onto a thermal ladder, not a current, so no pair of
//! electrical terminals carries it. A coupled group's behaviour is not a function of two
//! terminals either. Both are refused by name rather than reduced.

use crate::{Element, ElementId, Error, Group, Model, Node, groups, transition::Fidelity};
use std::collections::{BTreeMap, BTreeSet};

/// What the substitution covers: the terminals it is valid at, the study types it was
/// established for, the point it was linearised about and the operating conditions it was taken
/// under.
#[derive(Debug, Clone, PartialEq)]
pub struct Coverage {
    pub terminals: Vec<Node>,
    pub analyses: Vec<&'static str>,
    /// Whether this is a small-signal equivalent: taken about [`Coverage::operating_point`] and
    /// valid only near it. `false` means the interior was linear and the equivalent holds at
    /// any terminal current.
    pub small_signal: bool,
    /// The point the interior was linearised about: the across value, in volts, of every
    /// element that was linearised, by element id. Empty when nothing had to be.
    pub operating_point: BTreeMap<ElementId, f64>,
    pub conditions: String,
}

/// The ideal source and series resistance seen at two terminals of a solved group.
#[derive(Debug, Clone, PartialEq)]
pub struct Thevenin {
    // An immutable description of exactly what was measured. No Group,
    // state vector, timer or active producer survives in this evidence.
    basis: Extraction,
    /// Open-circuit voltage of `terminals[0]` relative to `terminals[1]`, in volts.
    pub open_volts: f64,
    /// Resistance looking into the terminals with the independent sources zeroed, in ohms.
    pub ohms: f64,
    pub terminals: [Node; 2],
    pub covers: Coverage,
    /// The revision of the group the equivalent was taken from. [`substitute`] refuses it
    /// against any other revision.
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

/// An output a consumer can ask of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Output {
    /// The voltage across the declared terminals.
    TerminalVoltage,
    /// The current delivered through the declared terminals.
    TerminalCurrent,
    /// The current in an internal independent source, such as a battery's demand.
    SourceCurrent,
    /// A voltage or current at a node inside the replaced sub-network.
    InternalNode,
}

impl Thevenin {
    /// Whether this equivalent can answer `output`. An output-only equivalent supplies the
    /// terminal voltage and the terminal current; it supplies neither the current of an
    /// internal source nor anything at an internal node, because the substitution removed
    /// them. A caller asking for battery current must select a model that preserves it.
    pub fn supplies(&self, output: Output) -> bool {
        matches!(output, Output::TerminalVoltage | Output::TerminalCurrent)
    }
    /// The required outputs this equivalent cannot answer, in the order asked.
    pub fn missing(&self, required: &[Output]) -> Vec<Output> {
        required
            .iter()
            .copied()
            .filter(|&output| !self.supplies(output))
            .collect()
    }
    /// The model a request must run on: the equivalent ([`Fidelity::Reduced`]) only when it
    /// supplies every required output, and the original ([`Fidelity::Detailed`]) otherwise. A
    /// request for battery current ([`Output::SourceCurrent`]) therefore always selects the
    /// original, the one model that still holds the battery.
    pub fn select(&self, required: &[Output]) -> Fidelity {
        if self.missing(required).is_empty() {
            Fidelity::Reduced
        } else {
            Fidelity::Detailed
        }
    }
}

/// What one solve of a group costs, read from the solver: no part of it is estimated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    /// Unknowns of one solve: the non-reference nodes and the branch currents.
    pub unknowns: usize,
    /// Elements stamped into each solve.
    pub elements: usize,
    /// Heap the group keeps between solves, in bytes.
    pub retained_bytes: usize,
}

impl Work {
    /// The measured work of one solve of `group` as it stands.
    pub fn of(group: &Group) -> Self {
        Self {
            unknowns: group.unknowns(),
            elements: group.elements().len(),
            retained_bytes: group.retained_bytes(),
        }
    }
}

/// The original and its substitute, measured side by side before anyone claims a saving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub original: Work,
    pub substitute: Work,
    /// What taking the equivalent cost: one solve of the original's size, with every source
    /// zeroed and the unit test current injected.
    pub switch: Work,
}

/// A measured saving per solve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saving {
    pub unknowns: usize,
    pub elements: usize,
    pub retained_bytes: usize,
}

impl Measured {
    /// Measure `original` and `substitute` as they stand.
    pub fn of(original: &Group, substitute: &Group) -> Self {
        let original = Work::of(original);
        Self {
            original,
            substitute: Work::of(substitute),
            switch: original,
        }
    }
    /// The saving per solve, claimed only when the substitute is measurably smaller in unknowns,
    /// elements and retained bytes alike. `None` is the honest answer for a network the
    /// substitution does not shrink, however correct the substitute is.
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

/// A node's across value at the point the equivalent is taken at: this revision's solved DC
/// operating point when there is one, and otherwise the present across value — a group with no
/// DC solution (an isolated charged capacitor) is already holding its own operating point.
fn operating(group: &Group, node: Node) -> Result<f64, Error> {
    match group.dc_across(node)? {
        Some(volts) => Ok(volts),
        None => group.volts(node),
    }
}

/// The element's small-signal DC companion about `across` volts, with the independent sources
/// zeroed: every voltage source a short, every current source an open, a capacitor an open and
/// an inductor a short, a resistor and a switch themselves, and a diode the resistance of its
/// slope at the operating point. `true` in the returned pair marks an element that had to be
/// linearised, so the caller can record the point it was taken at.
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
            // g = dI/dV = Is·exp(V/Vt)/Vt, the same slope the Newton loop stamps. The bias
            // current the diode carries beside it is an independent source of the small-signal
            // network and is zeroed with the rest of them.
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

/// The open-circuit voltage and Thévenin resistance of `group` at `terminals`, measured from
/// the group as it stands: nothing external may be attached to the terminals, or the "open"
/// voltage is a loaded one.
///
/// The group's DC operating point is solved first and every non-linear element is linearised
/// about it, so the result is a small-signal equivalent valid near that point. It says so
/// itself: [`Coverage::small_signal`] and [`Coverage::operating_point`] carry the assumption
/// with the number.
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
    // Nothing is attached to the terminals here, so the terminal voltage at the operating point
    // *is* the open-circuit voltage of the linearised network, and the equivalent reads
    // v = open_volts − ohms · i as the first-order expansion of the true terminal curve about
    // i = 0.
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
    // One ampere from `low` into `high`: the crate's positive current runs from a to b inside
    // the element, so this element withdraws at `low` and injects at `high`.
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
    // The interior, stated as it was taken: a linear one needs no point, a linearised one is
    // valid only near the one it names, and the reader is told which of the two this is.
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

/// Replace `inner` with this equivalent at its declared terminals: one ideal voltage source of
/// `open_volts` and one series resistor of `ohms`, published as a single accepted revision.
///
/// The substitution inherits the equivalent's validity: a small-signal one
/// ([`Coverage::small_signal`]) puts a linear source and resistor where a curve used to be, and
/// the circuit that results answers only for terminal currents near
/// [`Coverage::operating_point`]. Far from it the substitute and the original diverge, as they
/// must — the equivalent never claimed that ground.
///
/// An equivalent taken at another revision of the group is stale evidence and is refused with
/// [`Error::StaleRevision`], whatever `revision` the caller names.
///
/// The internal elements leave the circuit in the same step, so the full circuit never keeps
/// drawing current behind its substitute. An element outside `inner` that still touches an
/// internal node would be exactly that leftover load, so it is refused instead of silently
/// left attached.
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
    // Nodes the substitution keeps: the two terminals plus every node an outside element uses.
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
