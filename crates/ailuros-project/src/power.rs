//! Stage 12: supply and return path compilation, built on [`lince_ecad::routing`].
//!
//! Every element of a path gets a **location, a source revision and a unit** ([`Segment`]), and
//! where its ohms came from ([`Estimate`]): measured on a built board, taken from routed copper,
//! or estimated from a length and a width. The three are never mixed up, because which one a
//! verdict rests on decides whether to believe it.
//!
//! **One resistance per modelled segment.** The solver is given a single resistance per segment
//! ([`PathGraph::elements`]); a branch is split into separate elements *before* solving rather
//! than lumped into one. The path physics is [`lince_ecad::routing`]'s — `track_resistance`,
//! `current_capacity`, `barrel_area` — and none of it is reimplemented here.
//!
//! **A trace is a round trip** ([`trace`]). It follows the supply out and the return back,
//! reports the simultaneous consumers and the worst margin, and when the return is missing it
//! answers [`Round::Incomplete`]. **The prior prediction is preserved and no fresh verdict is
//! issued** ([`Path::prior`]): an incomplete circuit is not a failing one.
//!
//! **Replacing an estimate removes it twice.** [`PathGraph::replace`] takes the old resistance out
//! of the voltage calculation *and* out of the heat calculation, and returns both removals
//! ([`Replaced`]) so the two can be asserted rather than assumed.
//!
//! **An interval model counts its energy once.** [`Accounting::adopt_interval`] records a lamp's
//! energy once and removes the old electrical load from the accounting at the same moment. A
//! question about startup, an interrupted cycle, peak demand or a shared rail needs a model that
//! can answer it and gets [`crate::Error::Unavailable`] instead. **Zero consumption is never
//! implied by a missing power output.**
//!
//! **A bench is traced from its own record** ([`route`]). `bench/power.json` ([`record`]) states
//! the supply, each contact's resistance and each load's demand; the layout and the contact table
//! decide the path; on a routed board the board's nets do ([`board`]), cables first and then
//! the layer and via data of 11. Each traced path is kept as a derived member ([`saved`]) that
//! 13 can select as an experiment's parasitics. An experiment keeps its timing limits and source
//! schedule beside its recipe ([`schedule`]).
//!
//! **Every supply and return is accounted for** ([`account`]): from an external supply or a
//! removable battery through converters, connectors and conductors to each load, with usable
//! energy, conversion losses, idle draw, startup peaks, temperature dependence and limits, each
//! with its evidence, and every unknown limit kept visible.
//!
//! **A board's copper is a path calculation** ([`copper`]): its nets extracted into elements,
//! branches split before solving, on the board's copper thickness, material and temperature; a
//! path between two pads selected and solved; an estimated path standing for its net until it is
//! replaced with the extracted elements. The account keeps its network ([`network`]): each loss
//! where it is for 07, each element between its nodes for 13.

pub mod account;
pub mod board;
pub mod copper;
pub mod network;
pub mod record;
pub mod route;
pub mod saved;
pub mod schedule;

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::routing::{NetForms, Stackup, track_resistance};

use crate::Error;
use crate::RevisionId;
use crate::check;
use crate::objects::{ObjectRef, Quantity};

/// Where a segment's resistance came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Estimate {
    /// Measured on a built board or cable.
    Measured,
    /// Taken from routed copper through [`lince_ecad::routing::inspect`].
    Routed,
    /// Calculated from a stated length, width and stackup.
    Estimated,
}

impl Estimate {
    /// How it is said on a report.
    pub fn label(self) -> &'static str {
        match self {
            Estimate::Measured => "measured",
            Estimate::Routed => "routed",
            Estimate::Estimated => "estimated",
        }
    }
}

/// One modelled piece of a supply or return path.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    /// Where it is. Never a label or an array offset.
    pub at: ObjectRef,
    /// The revision its ohms were taken at.
    pub revision: RevisionId,
    /// Its resistance, ohms. One per modelled segment.
    pub ohms: f64,
    pub source: Estimate,
}

impl Segment {
    /// A measured segment.
    pub fn measured(at: ObjectRef, revision: RevisionId, ohms: f64) -> Segment {
        Segment {
            at,
            revision,
            ohms,
            source: Estimate::Measured,
        }
    }

    /// A segment estimated from a track's geometry, using
    /// [`lince_ecad::routing::track_resistance`].
    pub fn estimated_track(
        at: ObjectRef,
        revision: RevisionId,
        length_m: f64,
        width_m: f64,
        stackup: &Stackup,
    ) -> Segment {
        Segment {
            at,
            revision,
            ohms: track_resistance(length_m, width_m, stackup.copper_nm as f64 * 1e-9),
            source: Estimate::Estimated,
        }
    }

    /// Its resistance as a readable quantity.
    pub fn quantity(&self) -> Quantity {
        Quantity {
            value: self.ohms,
            unit: "Ω".to_string(),
            text: format!("{} Ω ({})", self.ohms, self.source.label()),
        }
    }
}

/// One segment per track and per via of a routed net, from
/// [`lince_ecad::routing::inspect`]'s closed forms.
///
/// Each gets its own element, so a branch is split before solving rather than summed into one
/// lump. `at` answers the object of a copper id, so no layout identity is invented here.
pub fn routed_segments(
    at: &dyn Fn(lince_ecad::Id) -> ObjectRef,
    revision: &RevisionId,
    forms: &NetForms,
) -> Vec<Segment> {
    forms
        .tracks
        .iter()
        .map(|t| Segment {
            at: at(t.id),
            revision: revision.clone(),
            ohms: t.resistance,
            source: Estimate::Routed,
        })
        .chain(forms.vias.iter().map(|v| Segment {
            at: at(v.id),
            revision: revision.clone(),
            ohms: v.resistance,
            source: Estimate::Routed,
        }))
        .collect()
}

/// One load on the path, and the rail voltage it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Consumer {
    pub at: ObjectRef,
    /// Its constant demand, amperes.
    pub amps: f64,
    /// The least rail voltage it accepts; `None` leaves the margin unknown.
    pub min_volts: Option<f64>,
}

/// The supply and return path of one circuit.
#[derive(Clone, Debug, PartialEq)]
pub struct PathGraph {
    /// The source's open-circuit voltage, volts.
    pub source_volts: f64,
    /// The segments of the path, by their location.
    pub segments: BTreeMap<ObjectRef, Segment>,
    /// The supply side, in order from the source.
    pub supply: Vec<ObjectRef>,
    /// The return side, in order back to the source. Empty means no return.
    pub returns: Vec<ObjectRef>,
    /// The loads on this path, by their location.
    pub consumers: BTreeMap<ObjectRef, Consumer>,
}

/// What a replaced estimate took out of the accounting.
#[derive(Clone, Debug, PartialEq)]
pub struct Removal {
    pub at: ObjectRef,
    pub ohms: f64,
    pub source: Estimate,
    pub revision: RevisionId,
}

/// What replacing one segment did, stated for both calculations.
#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    /// Removed from the loop resistance that sets the rail voltage.
    pub removed_from_voltage: Removal,
    /// Removed from the `I²R` sum that feeds the heat study.
    pub removed_from_heat: Removal,
    pub added: Segment,
}

impl PathGraph {
    /// A path with a source and no segments yet.
    pub fn new(source_volts: f64) -> PathGraph {
        PathGraph {
            source_volts,
            segments: BTreeMap::new(),
            supply: Vec::new(),
            returns: Vec::new(),
            consumers: BTreeMap::new(),
        }
    }

    /// Add a segment to the supply side, in order from the source.
    pub fn push_supply(&mut self, segment: Segment) {
        self.supply.push(segment.at.clone());
        self.segments.insert(segment.at.clone(), segment);
    }

    /// Add a segment to the return side, in order back to the source.
    pub fn push_return(&mut self, segment: Segment) {
        self.returns.push(segment.at.clone());
        self.segments.insert(segment.at.clone(), segment);
    }

    /// Add a load.
    pub fn push_consumer(&mut self, consumer: Consumer) {
        self.consumers.insert(consumer.at.clone(), consumer);
    }

    /// Remove the return side, as pulling a ground lead does.
    pub fn open_return(&mut self) -> Vec<ObjectRef> {
        let removed = std::mem::take(&mut self.returns);
        for at in &removed {
            self.segments.remove(at);
        }
        removed
    }

    /// Replace one segment's estimate with a better one.
    ///
    /// The old resistance leaves **both** the voltage calculation and the heat calculation, and
    /// both removals are returned so a test can assert that neither kept it.
    pub fn replace(&mut self, segment: &ObjectRef, with: Segment) -> Result<Replaced, Error> {
        let old = self
            .segments
            .remove(segment)
            .ok_or_else(|| Error::Unresolved(segment.clone()))?;
        let removal = Removal {
            at: old.at.clone(),
            ohms: old.ohms,
            source: old.source,
            revision: old.revision.clone(),
        };
        for side in [&mut self.supply, &mut self.returns] {
            if let Some(index) = side.iter().position(|at| at == segment) {
                side[index] = with.at.clone();
            }
        }
        self.segments.insert(with.at.clone(), with.clone());
        Ok(Replaced {
            removed_from_voltage: removal.clone(),
            removed_from_heat: removal,
            added: with,
        })
    }

    /// One element per modelled segment, plus the source and each load.
    pub fn elements(&self) -> Result<Vec<lince_network_solver::Element>, Error> {
        self.circuit().map(|circuit| circuit.elements)
    }

    /// The loop as a circuit, with the nodes and element ids a trace reads back.
    ///
    /// Nodes: 0 is the source's negative terminal and the reference, 1 its positive terminal.
    /// Each supply segment takes the next node, so a branch is a separate element rather than a
    /// lump; every load sits between the end of the supply and the start of the return; each
    /// return segment walks back to the reference. Supply, load and return are in series.
    fn circuit(&self) -> Result<Circuit, Error> {
        use lince_network_solver::{Element, ElementId, Model, Node};
        if self.returns.is_empty() {
            return Err(Error::Refused(
                "the path has no return; a supply that never comes back is not a circuit"
                    .to_string(),
            ));
        }
        if self.consumers.is_empty() {
            return Err(Error::Refused("the path has no load".to_string()));
        }
        let mut elements = vec![Element {
            id: 1,
            a: 1,
            b: 0,
            model: Model::Voltage {
                volts: self.source_volts,
            },
        }];
        let mut segments: Vec<ElementId> = Vec::new();
        let mut resistor =
            |elements: &mut Vec<Element>, at: &ObjectRef, a: Node, b: Node| -> Result<(), Error> {
                let segment = self
                    .segments
                    .get(at)
                    .ok_or_else(|| Error::Unresolved(at.clone()))?;
                if !(segment.ohms.is_finite() && segment.ohms > 0.0) {
                    return Err(Error::Refused(format!(
                        "{} Ω is not a usable segment resistance",
                        segment.ohms
                    )));
                }
                let id = elements.len() as ElementId + 1;
                segments.push(id);
                elements.push(Element {
                    id,
                    a,
                    b,
                    model: Model::Resistor { ohms: segment.ohms },
                });
                Ok(())
            };
        let mut node: Node = 1;
        for at in &self.supply {
            resistor(&mut elements, at, node, node + 1)?;
            node += 1;
        }
        let high = node;
        let low = node + 1;
        let mut next = low;
        let last = self.returns.len() - 1;
        for (index, at) in self.returns.iter().enumerate() {
            let to = if index == last { 0 } else { next + 1 };
            resistor(&mut elements, at, next, to)?;
            next = to;
        }
        for consumer in self.consumers.values() {
            if !(consumer.amps.is_finite() && consumer.amps >= 0.0) {
                return Err(Error::Refused(format!(
                    "{} A is not a usable load current",
                    consumer.amps
                )));
            }
            let id = elements.len() as ElementId + 1;
            // The load draws its current out of the supply end and into the return end.
            elements.push(Element {
                id,
                a: high,
                b: low,
                model: Model::Current {
                    amps: consumer.amps,
                },
            });
        }
        Ok(Circuit {
            elements,
            source: 1,
            segments,
            high,
            low,
        })
    }
}

/// A loop as the network solver takes it, with what a trace reads back.
struct Circuit {
    elements: Vec<lince_network_solver::Element>,
    source: lince_network_solver::ElementId,
    segments: Vec<lince_network_solver::ElementId>,
    high: lince_network_solver::Node,
    low: lince_network_solver::Node,
}

/// The worst rail margin on a path.
#[derive(Clone, Debug, PartialEq)]
pub struct Margin {
    pub at: ObjectRef,
    pub limit_v: f64,
    pub actual_v: f64,
    /// `actual − limit`. Negative is a breach.
    pub margin_v: f64,
}

/// One completed round trip.
#[derive(Clone, Debug, PartialEq)]
pub struct Trip {
    pub load: ObjectRef,
    /// The supply segments, in order from the source.
    pub supply: Vec<Segment>,
    /// The return segments, in order back to the source.
    pub returns: Vec<Segment>,
    /// The whole loop's resistance, ohms: supply plus return.
    pub loop_ohms: f64,
    /// The total simultaneous demand, amperes.
    pub current_a: f64,
    /// The voltage at the load, volts.
    pub load_volts: f64,
    /// The loop's dissipation, watts: `I²R` over the whole round trip.
    pub loop_watts: f64,
    /// The worst margin of any consumer with a stated limit.
    pub worst_margin: Option<Margin>,
    /// Every consumer drawing at the same time, including the one traced.
    pub simultaneous: Vec<ObjectRef>,
    /// Every revision the prediction rests on.
    pub revisions: BTreeSet<RevisionId>,
}

/// What a trace found.
#[derive(Clone, Debug, PartialEq)]
pub enum Round {
    Complete(Trip),
    /// The round trip does not close. No fresh verdict follows from this.
    Incomplete {
        missing: ObjectRef,
    },
}

/// Follow the supply out and the return back from one load.
///
/// The loop resistance is the whole round trip, the current is every simultaneous consumer
/// together, and the margin is the worst of those with a stated limit. A path with no return
/// answers [`Round::Incomplete`], naming the load whose return is gone.
pub fn trace(from: &ObjectRef, graph: &PathGraph) -> Round {
    if graph.returns.is_empty() || !graph.consumers.contains_key(from) {
        return Round::Incomplete {
            missing: from.clone(),
        };
    }
    let collect = |side: &[ObjectRef]| -> Option<Vec<Segment>> {
        side.iter()
            .map(|at| graph.segments.get(at).cloned())
            .collect()
    };
    let (Some(supply), Some(returns)) = (collect(&graph.supply), collect(&graph.returns)) else {
        return Round::Incomplete {
            missing: from.clone(),
        };
    };
    // The loop is solved by the network solver, one resistance per modelled segment: the load
    // voltage, the delivered current and the loss are its readings, not a formula restated here.
    let Ok(circuit) = graph.circuit() else {
        return Round::Incomplete {
            missing: from.clone(),
        };
    };
    let solved = lince_network_solver::groups(1, 1, &circuit.elements, &[0])
        .ok()
        .and_then(|mut groups| (groups.len() == 1).then(|| groups.remove(0)));
    let Some(solved) = solved else {
        return Round::Incomplete {
            missing: from.clone(),
        };
    };
    let reading = || -> Result<(f64, f64, f64), lince_network_solver::Error> {
        let load_volts = solved.volts(circuit.high)? - solved.volts(circuit.low)?;
        // A solver branch current is defined into the source's positive terminal.
        let current_a = -solved.amps(circuit.source)?;
        let mut loop_watts = 0.0;
        for id in &circuit.segments {
            loop_watts += solved.watts(*id)?;
        }
        Ok((load_volts, current_a, loop_watts))
    };
    let Ok((load_volts, current_a, loop_watts)) = reading() else {
        return Round::Incomplete {
            missing: from.clone(),
        };
    };
    let loop_ohms: f64 = supply.iter().chain(&returns).map(|s| s.ohms).sum();
    let worst_margin = graph
        .consumers
        .values()
        .filter_map(|c| {
            c.min_volts.map(|limit_v| Margin {
                at: c.at.clone(),
                limit_v,
                actual_v: load_volts,
                margin_v: load_volts - limit_v,
            })
        })
        .min_by(|a, b| a.margin_v.total_cmp(&b.margin_v));
    let revisions = supply
        .iter()
        .chain(&returns)
        .map(|s| s.revision.clone())
        .collect();
    Round::Complete(Trip {
        load: from.clone(),
        supply,
        returns,
        loop_ohms,
        current_a,
        load_volts,
        loop_watts,
        worst_margin,
        simultaneous: graph.consumers.keys().cloned().collect(),
        revisions,
    })
}

/// A path and the last prediction it produced.
///
/// When a retrace comes back [`Round::Incomplete`] the prior prediction is kept exactly as it
/// was and [`Path::verdict`] answers [`check::Status::Inconclusive`]: a broken return withholds a
/// verdict rather than producing a failing one.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub graph: PathGraph,
    prior: Option<Trip>,
    incomplete: Option<ObjectRef>,
}

impl Path {
    pub fn new(graph: PathGraph) -> Path {
        Path {
            graph,
            prior: None,
            incomplete: None,
        }
    }

    /// Trace again, keeping the prior prediction when the circuit does not close.
    pub fn retrace(&mut self, from: &ObjectRef) -> Round {
        let round = trace(from, &self.graph);
        match &round {
            Round::Complete(trip) => {
                self.prior = Some(trip.clone());
                self.incomplete = None;
            }
            Round::Incomplete { missing } => self.incomplete = Some(missing.clone()),
        }
        round
    }

    /// The last complete prediction. Preserved across an incomplete retrace.
    pub fn prior(&self) -> Option<&Trip> {
        self.prior.as_ref()
    }

    /// The verdict the path currently supports.
    pub fn verdict(&self) -> check::Status {
        match (&self.incomplete, &self.prior) {
            (Some(_), _) => check::Status::Inconclusive,
            (None, Some(trip)) => match &trip.worst_margin {
                Some(margin) if margin.margin_v < 0.0 => check::Status::Failed,
                Some(_) => check::Status::Passed,
                None => check::Status::Unrun,
            },
            (None, None) => check::Status::Unrun,
        }
    }
}

/// What a phase of operation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PhaseKind {
    Boot,
    Sensing,
    Communication,
    Motion,
    Idle,
    Shutdown,
}

/// One interval of the operating timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Phase {
    pub kind: PhaseKind,
    pub name: String,
    pub seconds: f64,
    /// Its demand, amperes.
    pub amps: f64,
    /// The rail voltage it sees, volts.
    pub rail_v: f64,
    /// `true` when this phase can begin at the same instant as every other so marked, so their
    /// demands add rather than alternate.
    pub simultaneous_start: bool,
    /// The assumptions this phase's numbers rest on.
    pub assumptions: Vec<String>,
}

/// Which phase set each result, and the assumptions behind it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drivers {
    pub peak: Option<String>,
    pub min_rail: Option<String>,
    pub energy: Option<String>,
    /// Phase name to its assumptions.
    pub assumptions: BTreeMap<String, Vec<String>>,
}

/// What a timeline costs.
#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    /// The greatest instantaneous demand, amperes, including simultaneous starts.
    pub peak_a: f64,
    /// The least rail voltage any phase sees, volts.
    pub min_rail_v: f64,
    /// The energy the whole timeline costs, joules.
    pub energy_j: f64,
    /// How long the timeline covers, seconds: the duration the energy was taken over.
    pub seconds: f64,
    /// Estimated runtime, seconds. `None` until a usable capacity is stated: an unknown capacity
    /// stays visible rather than becoming an optimistic number.
    pub runtime_s: Option<f64>,
    /// Which phase set each result, so [`Budget::dominant`] can name their assumptions.
    pub drivers: Drivers,
    /// The energy each task costs, joules, by phase name.
    pub per_task_j: BTreeMap<String, f64>,
}

impl Budget {
    /// The assumptions that dominate the result: those of the phase that set the peak, the one
    /// that set the minimum rail and the one that contributed the most energy, in that order,
    /// each named once.
    pub fn dominant(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for phase in [
            &self.drivers.peak,
            &self.drivers.min_rail,
            &self.drivers.energy,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(assumptions) = self.drivers.assumptions.get(phase) {
                for assumption in assumptions {
                    if !out.contains(assumption) {
                        out.push(assumption.clone());
                    }
                }
            }
        }
        out
    }

    /// The runtime over declared ranges, seconds: `[shortest, longest]`.
    ///
    /// The shortest takes the least usable capacity, reduced by `degraded_fraction` as a worn or
    /// cold pack delivers, under the heaviest declared load scale; the longest takes the most
    /// usable capacity of a new pack under the lightest. `None` when the timeline draws nothing
    /// or a range is not a range of positive values: an unknown runtime stays visible.
    pub fn runtime_over(
        &self,
        load_scale: [f64; 2],
        usable_j: [f64; 2],
        degraded_fraction: f64,
    ) -> Option<[f64; 2]> {
        let ordered = |[low, high]: [f64; 2]| {
            (low.is_finite() && high.is_finite() && low > 0.0 && low <= high).then_some((low, high))
        };
        let (light, heavy) = ordered(load_scale)?;
        let (least, most) = ordered(usable_j)?;
        if !(0.0..1.0).contains(&degraded_fraction) || self.energy_j <= 0.0 || self.seconds <= 0.0 {
            return None;
        }
        let average_w = self.energy_j / self.seconds;
        Some([
            least * (1.0 - degraded_fraction) / (average_w * heavy),
            most / (average_w * light),
        ])
    }

    /// The same budget with a runtime from a stated usable capacity.
    ///
    /// `degraded_fraction` is how much of the pack's energy a worn or cold cell no longer
    /// delivers: 0.0 is a new pack, 0.2 a pack down to four fifths.
    pub fn with_capacity(mut self, usable_j: f64, degraded_fraction: f64) -> Budget {
        let usable = usable_j * (1.0 - degraded_fraction.clamp(0.0, 1.0));
        let average_w = if self.energy_j > 0.0 && self.seconds > 0.0 {
            self.energy_j / self.seconds
        } else {
            0.0
        };
        self.runtime_s = (average_w > 0.0 && usable > 0.0).then_some(usable / average_w);
        self
    }
}

/// The peak, minimum rail, energy and dominating assumptions of an operating timeline.
///
/// Phases marked `simultaneous_start` are taken to overlap, so their demands **add**; the peak is
/// the greater of that sum and the largest single demand. The runtime stays `None` until a
/// capacity is stated ([`Budget::with_capacity`]).
pub fn timeline(phases: &[Phase]) -> Budget {
    let mut drivers = Drivers::default();
    for phase in phases {
        drivers
            .assumptions
            .insert(phase.name.clone(), phase.assumptions.clone());
    }
    let simultaneous: f64 = phases
        .iter()
        .filter(|p| p.simultaneous_start)
        .map(|p| p.amps)
        .sum();
    let largest = phases
        .iter()
        .max_by(|a, b| a.amps.total_cmp(&b.amps))
        .map(|p| (p.amps, p.name.clone()));
    let (peak_a, peak_name) = match largest {
        Some((amps, _)) if simultaneous > amps => {
            // The peak belongs to the overlap, so it is recorded under the combined name with
            // every assumption that made the overlap possible.
            let name = phases
                .iter()
                .filter(|p| p.simultaneous_start)
                .map(|p| p.name.clone())
                .collect::<Vec<_>>()
                .join(" + ");
            let combined: Vec<String> = phases
                .iter()
                .filter(|p| p.simultaneous_start)
                .flat_map(|p| p.assumptions.clone())
                .collect();
            drivers.assumptions.insert(name.clone(), combined);
            (simultaneous, name)
        }
        Some((amps, name)) => (amps, name),
        None => (0.0, String::new()),
    };
    drivers.peak = (!peak_name.is_empty()).then_some(peak_name);
    let lowest = phases
        .iter()
        .min_by(|a, b| a.rail_v.total_cmp(&b.rail_v))
        .map(|p| (p.rail_v, p.name.clone()));
    let min_rail_v = lowest.as_ref().map_or(0.0, |(v, _)| *v);
    drivers.min_rail = lowest.map(|(_, name)| name);
    let energy_j: f64 = phases.iter().map(|p| p.rail_v * p.amps * p.seconds).sum();
    drivers.energy = phases
        .iter()
        .max_by(|a, b| (a.rail_v * a.amps * a.seconds).total_cmp(&(b.rail_v * b.amps * b.seconds)))
        .map(|p| p.name.clone());
    let mut per_task_j: BTreeMap<String, f64> = BTreeMap::new();
    for phase in phases {
        *per_task_j.entry(phase.name.clone()).or_default() +=
            phase.rail_v * phase.amps * phase.seconds;
    }
    Budget {
        peak_a,
        min_rail_v,
        energy_j,
        seconds: phases.iter().map(|p| p.seconds).sum(),
        runtime_s: None,
        drivers,
        per_task_j,
    }
}

/// An ideal series divider at one operating point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    /// The series current, amperes.
    pub amps: f64,
    /// The voltage at the tap, volts.
    pub sense_v: f64,
    /// The upper resistor's dissipation, watts.
    pub upper_w: f64,
    /// The lower resistor's dissipation, watts.
    pub lower_w: f64,
    /// What the source delivers, watts.
    pub supplied_w: f64,
}

/// The operating point of an ideal two-resistor divider with an ideal probe.
///
/// With 5 V across two 1 kΩ resistors this is 2.5 mA, 6.25 mW in each resistor and 12.5 mW
/// supplied.
pub fn series_divider(volts: f64, upper_ohms: f64, lower_ohms: f64) -> Result<Divider, Error> {
    let total = upper_ohms + lower_ohms;
    if !(total.is_finite() && total > 0.0 && upper_ohms > 0.0 && lower_ohms > 0.0) {
        return Err(Error::Refused(
            "a divider needs two positive resistances".to_string(),
        ));
    }
    let amps = volts / total;
    Ok(Divider {
        amps,
        sense_v: volts * lower_ohms / total,
        upper_w: amps * amps * upper_ohms,
        lower_w: amps * amps * lower_ohms,
        supplied_w: volts * amps,
    })
}

/// The energy of a sequence of `(watts, seconds)` intervals, joules.
///
/// 2 W for 15 minutes then 6 W for 45 minutes is 18 kJ, which is 5 Wh.
pub fn energy(intervals: &[(f64, f64)]) -> Quantity {
    let joules: f64 = intervals.iter().map(|(w, s)| w * s).sum();
    Quantity {
        value: joules,
        unit: "J".to_string(),
        text: format!("{joules} J ({} Wh)", joules / 3600.0),
    }
}

/// The 30 % to 70 % rise of a line released to charge through a pull-up: `R·C·ln(7/3)`.
///
/// With a 1 kΩ pull-up, 100 pF gives 84.73 ns and 200 pF gives 169.46 ns.
pub fn rise_30_70(ohms: f64, farads: f64) -> f64 {
    ohms * farads * (7.0_f64 / 3.0).ln()
}

/// How a rise time stands against a stated limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    /// Inside the limit, with the margin in seconds.
    Within { margin_s: f64 },
    /// Past the limit, by this many seconds.
    Exceeded { over_s: f64 },
    /// No limit is stated, so the margin is **unknown** — not met, and not zero.
    Unknown,
}

/// The margin of `rise_s` against `limit_s`. Removing the specification gives an unknown margin.
pub fn timing_margin(rise_s: f64, limit_s: Option<f64>) -> Timing {
    match limit_s {
        None => Timing::Unknown,
        Some(limit) if rise_s <= limit => Timing::Within {
            margin_s: limit - rise_s,
        },
        Some(limit) => Timing::Exceeded {
            over_s: rise_s - limit,
        },
    }
}

/// The energy an ideal source delivers to a blinking lamp over whole cycles, analytically.
///
/// Per cycle the source supplies the LED branch at `led_amps` for `on_seconds` at `supply_v`, and
/// charges the timing capacitor from `low_v` to `high_v`, which costs `C·(high − low)·supply_v`
/// at the source whatever the resistor dissipates on the way. The low phase discharges to the
/// return and costs the source nothing.
///
/// With 5 V, 10 mA, 0.5 s on, 10 µF between 5/3 V and 10/3 V this is 25.083333 mJ per cycle, so
/// 60 cycles cost 1.505 J.
pub fn lamp_energy(
    cycles: u32,
    supply_v: f64,
    led_amps: f64,
    on_seconds: f64,
    capacitance_f: f64,
    low_v: f64,
    high_v: f64,
) -> Quantity {
    let per_cycle = supply_v * led_amps * on_seconds + capacitance_f * (high_v - low_v) * supply_v;
    let joules = f64::from(cycles) * per_cycle;
    Quantity {
        value: joules,
        unit: "J".to_string(),
        text: format!("{joules} J over {cycles} complete cycles"),
    }
}

/// What asking about a lamp's power can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    /// The energy of whole cycles at the validated supply, values and initial phase.
    CycleEnergy,
    /// What the first interval costs before the oscillation settles.
    Startup,
    /// What a cycle cut short costs.
    InterruptedCycle,
    /// The greatest instantaneous current.
    PeakDemand,
    /// The voltage of a rail shared with other loads.
    SharedRail,
}

impl Question {
    fn capability(self) -> &'static str {
        match self {
            Question::CycleEnergy => "interval-energy-model",
            Question::Startup => "startup-model",
            Question::InterruptedCycle => "interrupted-cycle-model",
            Question::PeakDemand => "peak-demand-model",
            Question::SharedRail => "shared-rail-model",
        }
    }
}

/// What an interval model took over, and what it answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Adopted {
    /// The energy counted, once.
    pub counted_once: Quantity,
    /// The electrical loads removed from the accounting at the same moment.
    pub removed_electrical: Vec<String>,
}

/// The energy accounting of one run.
///
/// An interval model's energy is counted **once**, at the moment it takes over, and the detailed
/// electrical load it replaces leaves the accounting at the same moment. Asking a question the
/// interval model cannot answer gets [`Error::Unavailable`] naming the model needed — never a
/// zero.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Accounting {
    counted: BTreeMap<String, Quantity>,
    electrical_loads: BTreeSet<String>,
    /// What each counted estimate was checked against, when it says.
    bases: BTreeMap<String, Basis>,
    /// Estimates a changed input expired, with why, until a rechecked one replaces them.
    expired: BTreeMap<String, String>,
    /// The material revision the accounting currently stands at, once one is stated.
    material: Option<RevisionId>,
}

/// What an interval estimate was checked against before it was used: the material revision of
/// the parts that set its timing, and the period and charging contribution that check found.
#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    /// The material revision the timing parts stood at.
    pub material: RevisionId,
    /// The checked period, seconds.
    pub period_s: f64,
    /// The checked charging contribution per cycle at the source, joules.
    pub charge_j: f64,
}

impl Accounting {
    pub fn new() -> Accounting {
        Accounting::default()
    }

    /// Declare a detailed electrical load that is currently accounted for.
    pub fn add_electrical(&mut self, object: &str) {
        self.electrical_loads.insert(object.to_string());
    }

    /// The energies counted so far, by object.
    pub fn counted(&self) -> &BTreeMap<String, Quantity> {
        &self.counted
    }

    /// The detailed electrical loads still in the accounting.
    pub fn electrical_loads(&self) -> &BTreeSet<String> {
        &self.electrical_loads
    }

    /// Let an interval model take over `object`'s accounting.
    ///
    /// Counting the same object twice is refused: that is exactly the double count the interval
    /// handover exists to avoid.
    pub fn adopt_interval(&mut self, object: &str, energy: Quantity) -> Result<Adopted, Error> {
        if self.counted.contains_key(object) {
            return Err(Error::Refused(format!(
                "{object}'s energy is already counted; an interval model counts it once"
            )));
        }
        let removed: Vec<String> = self
            .electrical_loads
            .iter()
            .filter(|load| load.as_str() == object || load.starts_with(&format!("{object}.")))
            .cloned()
            .collect();
        for load in &removed {
            self.electrical_loads.remove(load);
        }
        self.counted.insert(object.to_string(), energy.clone());
        Ok(Adopted {
            counted_once: energy,
            removed_electrical: removed,
        })
    }

    /// Let an interval model take over `object`'s accounting with the check it rests on.
    ///
    /// As [`Accounting::adopt_interval`], and the estimate remembers its [`Basis`]. After a
    /// material change has expired an earlier estimate, only one rechecked against the current
    /// material revision may take its place.
    pub fn adopt_interval_on(
        &mut self,
        object: &str,
        energy: Quantity,
        basis: Basis,
    ) -> Result<Adopted, Error> {
        if let Some(current) = &self.material
            && current != &basis.material
        {
            return Err(Error::Refused(format!(
                "{object}'s estimate was checked against material {} but the project stands at \
                 {}; recheck its period, charging contribution and applicable range first",
                basis.material.0, current.0
            )));
        }
        if !(basis.period_s.is_finite() && basis.period_s > 0.0 && basis.charge_j.is_finite()) {
            return Err(Error::Refused(format!(
                "{object}: a checked period and charging contribution are required"
            )));
        }
        let adopted = self.adopt_interval(object, energy)?;
        self.material = Some(basis.material.clone());
        self.bases.insert(object.to_string(), basis);
        self.expired.remove(object);
        Ok(adopted)
    }

    /// The check an estimate rests on, when it was adopted with one.
    pub fn basis(&self, object: &str) -> Option<&Basis> {
        self.bases.get(object)
    }

    /// The material changed: every estimate checked against another revision expires, however
    /// the lamp looks, and stays unavailable until a rechecked estimate replaces it. Returns the
    /// expired objects. The detailed loads the estimates replaced do not come back: their energy
    /// is unknown, not zero, until it is counted again.
    pub fn material_changed(&mut self, to: &RevisionId) -> Vec<String> {
        let stale: Vec<String> = self
            .bases
            .iter()
            .filter(|(_, basis)| &basis.material != to)
            .map(|(object, _)| object.clone())
            .collect();
        for object in &stale {
            let basis = self.bases.remove(object).expect("listed above");
            self.counted.remove(object);
            self.expired.insert(
                object.clone(),
                format!(
                    "{object}'s estimate rested on material {} with a {} s period; the material \
                     is now {}, so recheck its period, charging contribution and applicable \
                     range before using a new estimate",
                    basis.material.0, basis.period_s, to.0
                ),
            );
        }
        self.material = Some(to.clone());
        stale
    }

    /// Answer a question about `object` from what the interval model established.
    ///
    /// Only [`Question::CycleEnergy`] is answerable from whole cycles at a validated supply. The
    /// rest need a model for the new question. An object with nothing counted is also
    /// unavailable: a missing power output never means zero consumption.
    pub fn ask(&self, object: &str, question: Question) -> Result<Quantity, Error> {
        match question {
            Question::CycleEnergy => {
                if let Some(reason) = self.expired.get(object) {
                    return Err(Error::Unavailable {
                        capability: Question::CycleEnergy.capability(),
                        reason: reason.clone(),
                    });
                }
                self.counted.get(object).cloned().ok_or(Error::Unavailable {
                    capability: Question::CycleEnergy.capability(),
                    reason: format!(
                        "no accepted power model has been integrated over {object}'s intervals; \
                         its consumption is unknown, not zero"
                    ),
                })
            }
            other => Err(Error::Unavailable {
                capability: other.capability(),
                reason: format!(
                    "an interval model of whole cycles cannot answer that about {object}; select \
                     a model for the new question"
                ),
            }),
        }
    }
}
