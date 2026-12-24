pub mod account;
pub mod board;
pub mod copper;
pub mod link;
pub mod network;
pub mod radio;
pub mod record;
pub mod route;
pub mod saved;
pub mod schedule;
pub mod timeline;

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::routing::{NetForms, Stackup, track_resistance};

use crate::Error;
use crate::RevisionId;
use crate::check;
use crate::objects::{ObjectRef, Quantity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Estimate {
    Measured,
    Routed,
    Estimated,
}

impl Estimate {
    pub fn label(self) -> &'static str {
        match self {
            Estimate::Measured => "measured",
            Estimate::Routed => "routed",
            Estimate::Estimated => "estimated",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub at: ObjectRef,
    pub revision: RevisionId,
    pub ohms: f64,
    pub source: Estimate,
}

impl Segment {
    pub fn measured(at: ObjectRef, revision: RevisionId, ohms: f64) -> Segment {
        Segment {
            at,
            revision,
            ohms,
            source: Estimate::Measured,
        }
    }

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

    pub fn quantity(&self) -> Quantity {
        Quantity {
            value: self.ohms,
            unit: "Ω".to_string(),
            text: format!("{} Ω ({})", self.ohms, self.source.label()),
        }
    }
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct Consumer {
    pub at: ObjectRef,
    pub amps: f64,
    pub min_volts: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathGraph {
    pub source_volts: f64,
    pub segments: BTreeMap<ObjectRef, Segment>,
    pub supply: Vec<ObjectRef>,
    pub returns: Vec<ObjectRef>,
    pub consumers: BTreeMap<ObjectRef, Consumer>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Removal {
    pub at: ObjectRef,
    pub ohms: f64,
    pub source: Estimate,
    pub revision: RevisionId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    pub removed_from_voltage: Removal,
    pub removed_from_heat: Removal,
    pub added: Segment,
}

impl PathGraph {
    pub fn new(source_volts: f64) -> PathGraph {
        PathGraph {
            source_volts,
            segments: BTreeMap::new(),
            supply: Vec::new(),
            returns: Vec::new(),
            consumers: BTreeMap::new(),
        }
    }

    pub fn push_supply(&mut self, segment: Segment) {
        self.supply.push(segment.at.clone());
        self.segments.insert(segment.at.clone(), segment);
    }

    pub fn push_return(&mut self, segment: Segment) {
        self.returns.push(segment.at.clone());
        self.segments.insert(segment.at.clone(), segment);
    }

    pub fn push_consumer(&mut self, consumer: Consumer) {
        self.consumers.insert(consumer.at.clone(), consumer);
    }

    pub fn open_return(&mut self) -> Vec<ObjectRef> {
        let removed = std::mem::take(&mut self.returns);
        for at in &removed {
            self.segments.remove(at);
        }
        removed
    }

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

    pub fn elements(&self) -> Result<Vec<lince_network_solver::Element>, Error> {
        self.circuit().map(|circuit| circuit.elements)
    }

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

struct Circuit {
    elements: Vec<lince_network_solver::Element>,
    source: lince_network_solver::ElementId,
    segments: Vec<lince_network_solver::ElementId>,
    high: lince_network_solver::Node,
    low: lince_network_solver::Node,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Margin {
    pub at: ObjectRef,
    pub limit_v: f64,
    pub actual_v: f64,
    pub margin_v: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trip {
    pub load: ObjectRef,
    pub supply: Vec<Segment>,
    pub returns: Vec<Segment>,
    pub loop_ohms: f64,
    pub current_a: f64,
    pub load_volts: f64,
    pub loop_watts: f64,
    pub worst_margin: Option<Margin>,
    pub simultaneous: Vec<ObjectRef>,
    pub revisions: BTreeSet<RevisionId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Round {
    Complete(Trip),
    Incomplete {
        missing: ObjectRef,
    },
}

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

    pub fn prior(&self) -> Option<&Trip> {
        self.prior.as_ref()
    }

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub amps: f64,
    pub sense_v: f64,
    pub upper_w: f64,
    pub lower_w: f64,
    pub supplied_w: f64,
}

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

pub fn energy(intervals: &[(f64, f64)]) -> Quantity {
    let joules: f64 = intervals.iter().map(|(w, s)| w * s).sum();
    Quantity {
        value: joules,
        unit: "J".to_string(),
        text: format!("{joules} J ({} Wh)", joules / 3600.0),
    }
}

pub fn rise_30_70(ohms: f64, farads: f64) -> f64 {
    ohms * farads * (7.0_f64 / 3.0).ln()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    Within { margin_s: f64 },
    Exceeded { over_s: f64 },
    Unknown,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    CycleEnergy,
    Startup,
    InterruptedCycle,
    PeakDemand,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Adopted {
    pub counted_once: Quantity,
    pub removed_electrical: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Accounting {
    counted: BTreeMap<String, Quantity>,
    electrical_loads: BTreeSet<String>,
    bases: BTreeMap<String, Basis>,
    expired: BTreeMap<String, String>,
    material: Option<RevisionId>,
    pending: BTreeMap<String, RevisionId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    pub material: RevisionId,
    pub period_s: f64,
    pub charge_j: f64,
}

fn within(load:&str, root:&str)->bool {
    load==root || load.strip_prefix(root).is_some_and(|suffix|suffix.starts_with('.'))
}

impl Accounting {
    pub fn new() -> Accounting {
        Accounting::default()
    }

    pub fn add_electrical(&mut self, object: &str) {
        let overlapping = self.counted.keys()
            .filter(|name|within(object,name)||within(name,object)).cloned().collect::<Vec<_>>();
        for name in overlapping {
            self.counted.remove(&name);
            self.bases.remove(&name);
        }
        self.electrical_loads.insert(object.to_string());
    }

    pub fn counted(&self) -> &BTreeMap<String, Quantity> {
        &self.counted
    }

    pub fn electrical_loads(&self) -> &BTreeSet<String> {
        &self.electrical_loads
    }

    pub fn adopt_interval(&mut self, object: &str, energy: Quantity) -> Result<Adopted, Error> {
        if object.trim().is_empty() || energy.unit!="J" || !energy.value.is_finite() || energy.value < 0. {
            return Err(Error::Refused("Supply finite, nonnegative interval energy in joules".into()));
        }
        if self.counted.keys().any(|name|within(name,object)||within(object,name))
            || self.electrical_loads.iter().any(|load|load!=object && within(object,load)) {
            return Err(Error::Refused(format!(
                "{object}'s energy is already counted; an interval model counts it once"
            )));
        }
        let removed: Vec<String> = self
            .electrical_loads
            .iter()
            .filter(|load| within(load,object))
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

    pub fn release(&mut self, object: &str, electrical: bool) -> Option<Quantity> {
        let left = self.counted.remove(object);
        self.bases.remove(object);
        if !self.pending.contains_key(object) {
            self.expired.remove(object);
        }
        self.electrical_loads.retain(|load| !within(load, object));
        if electrical {
            self.add_electrical(object);
        }
        left
    }

    pub fn expire(&mut self, object: &str, to: &RevisionId, reason: String) -> bool {
        let had = self.counted.remove(object).is_some();
        self.bases.remove(object);
        self.expired.insert(object.to_string(), reason);
        self.pending.insert(object.to_string(), to.clone());
        had
    }

    pub fn awaiting(&self, object: &str) -> Option<&RevisionId> {
        self.pending.get(object)
    }

    pub fn recheck(
        &mut self,
        object: &str,
        energy: Quantity,
        basis: Basis,
    ) -> Result<Adopted, Error> {
        if let Some(want) = self.pending.get(object)
            && want != &basis.material
        {
            return Err(Error::Refused(format!(
                "{object}'s estimate must be checked against {}, not {}",
                want.0, basis.material.0
            )));
        }
        if !(basis.period_s.is_finite() && basis.period_s > 0.0 && basis.charge_j.is_finite()) {
            return Err(Error::Refused(format!(
                "{object}: a checked period and charging contribution are required"
            )));
        }
        let mut next = self.clone();
        next.pending.remove(object);
        next.expired.remove(object);
        next.counted.remove(object);
        let adopted = next.adopt_interval(object, energy)?;
        next.bases.insert(object.to_string(), basis);
        *self = next;
        Ok(adopted)
    }

    pub fn basis(&self, object: &str) -> Option<&Basis> {
        self.bases.get(object)
    }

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
