//! A watched run of a circuit (Workspace stage 118; EWB.T03, EB.R11): its design findings, its
//! solve, its authored ratings with their threshold-plus-dwell rule in simulated time, the
//! damage states they define, and the operations that undo a fault, each with its own declared
//! effect.
//!
//! - **One clock.** The watch is a domain of the event kernel's master ([`Stepping`]). Its time
//!   is the solver groups' time; it has no clock of its own. While a rating is watched and the
//!   circuit is changing it is due every [`Policy::check_ns`]; while a dwell runs it is due at
//!   the dwell's end; with the circuit at rest and nothing pending it is not due at all.
//! - **One solver.** Each connected group of the circuit is a group of the native solver
//!   (`lince-network-solver`). Any change of what the solver must solve (a circuit edit, a part
//!   put into its damage state, a reset, power off or on) builds the groups again at the current
//!   time, carrying capacitor voltages and inductor currents, as an accepted edit does.
//! - **The fault rule.** A rating's condition is the magnitude of its quantity above its limit.
//!   The onset and the clearing are located to the nanosecond by bisection on the solver's own
//!   state between two checks. The fault happens when the condition has held, unbroken, for the
//!   dwell: exactly at onset plus dwell. A tripped rating is latched; when its part has a damage
//!   state, the part takes that model from the fault on.
//! - **Readings.** A part's voltage and current are read from the accepted solver state. When its
//!   group failed or is not solved, the last valid values are kept with their time and age and
//!   the reading is marked stale, or unavailable when there never was one.
//!
//! What undoes what:
//!
//! | Operation | Time | Circuit state | Latched ratings | Damage | Run findings |
//! | --- | --- | --- | --- | --- | --- |
//! | A circuit edit ([`Watch::edit`], [`Watch::insert`], [`Watch::remove`]): repair the source of the fault | Goes on | Carried | Kept | Kept | Kept |
//! | [`Watch::reset`]: reset the fault | Goes on | Carried | Cleared | Repaired: authored models back | Kept |
//! | [`Watch::power_cycle`] | Goes on; power is back after `off_ns` | Sources at zero while off; storage decays through the circuit | Kept | Kept | Kept |
//! | [`Watch::restart`]: a new run | Back to 0 | Authored initial conditions | Cleared | Kept: it is the part's state, not the run's | Cleared |
//! | [`Watch::restore`] a [`Checkpoint`] | As saved | As saved | As saved | As saved | As saved |
//!
//! A pause on a selected class ([`Policy::pause_on`]) stops the watch at the finding's time with
//! everything inspectable; nothing advances until [`Watch::resume`].

use std::collections::{BTreeMap, BTreeSet};

use lince_network_solver::{Element, ElementId, Error, Group, Model, State, groups};
use lince_wire::stepping::{
    Advanced, Clock, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};

use crate::diagnosis::{
    Bound, Circuit, Class, Damage, Finding, Kind, Limit, Part, PartModel, Rated, check, components,
    duration, failure, si,
};

/// The most run findings a watch keeps; later ones are counted, not kept.
pub const MAX_LOG: usize = 256;

/// How a watch runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    /// The simulated time between rating checks while the circuit is changing. An excursion or a
    /// dip shorter than this can go unseen; one that is seen is located to the nanosecond.
    pub check_ns: u64,
    /// The classes of finding the run pauses on.
    pub pause_on: Vec<Class>,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            check_ns: 10_000,
            pause_on: Vec::new(),
        }
    }
}

/// One reading of a part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    /// From the accepted solver state now.
    Valid(f64),
    /// Its group failed or is not solved: the last valid value, when it was taken and how old it
    /// is now.
    Stale { last: f64, at_ns: u64, age_ns: u64 },
    /// There never was a valid value.
    Unavailable,
}

impl Reading {
    /// The value, when it is valid now.
    pub fn valid(self) -> Option<f64> {
        match self {
            Reading::Valid(v) => Some(v),
            _ => None,
        }
    }
}

/// A part's voltage (terminal a against terminal b) and current (from a to b).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Readings {
    pub volts: Reading,
    pub amps: Reading,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Watching {
    Below,
    Above { since: u64 },
    Tripped,
}

/// One rating of one part, watched.
#[derive(Clone, Debug, PartialEq)]
struct Monitor {
    part: ElementId,
    rating: usize,
    state: Watching,
    /// The run finding of the excursion in progress.
    entry: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Last {
    volts: f64,
    amps: f64,
    at_ns: u64,
}

/// A connected group of the circuit and its solver group, when it is solved. The group's own
/// time is the watch's minus `base`, the time it was built at.
struct Solved {
    parts: Vec<ElementId>,
    group: Option<Group>,
    base: u64,
}

#[derive(Clone)]
struct Saved {
    circuit: Circuit,
    solved: Vec<(Vec<ElementId>, Option<State>, u64)>,
    component: BTreeMap<ElementId, usize>,
    design: Vec<Finding>,
    log: Vec<Finding>,
    dropped: u64,
    monitors: Vec<Monitor>,
    damaged: BTreeMap<ElementId, Damage>,
    last: BTreeMap<ElementId, Last>,
    time: u64,
    powered: bool,
    power_on_at: Option<u64>,
    paused: Option<Finding>,
    revision: u64,
}

/// Everything a watch is at one time, to restore it exactly.
#[derive(Clone)]
pub struct Checkpoint(Saved);

impl Checkpoint {
    pub fn time_ns(&self) -> u64 {
        self.0.time
    }
}

/// A circuit's run, watched for faults.
pub struct Watch {
    name: String,
    circuit: Circuit,
    policy: Policy,
    solved: Vec<Solved>,
    /// The connected group of each part.
    component: BTreeMap<ElementId, usize>,
    /// The design checks and the solve's failures for the circuit as it stands.
    design: Vec<Finding>,
    /// What the run raised: ratings exceeded, damage, solver failures while advancing.
    log: Vec<Finding>,
    dropped: u64,
    monitors: Vec<Monitor>,
    damaged: BTreeMap<ElementId, Damage>,
    last: BTreeMap<ElementId, Last>,
    time: u64,
    powered: bool,
    power_on_at: Option<u64>,
    paused: Option<Finding>,
    revision: u64,
    ports: Vec<Port>,
}

fn volts_across(g: &Group, p: &Part) -> Option<f64> {
    Some(g.volts(p.a).ok()? - g.volts(p.b).ok()?)
}

fn measure(g: &Group, p: &Part, rated: Rated) -> Option<f64> {
    match rated {
        Rated::Current => g.amps(p.id).ok(),
        Rated::Voltage => volts_across(g, p),
        Rated::Power => Some(volts_across(g, p)? * g.amps(p.id).ok()?),
    }
}

/// The monitors of a circuit's ratings, keeping the state of those that were there before.
fn monitors_of(circuit: &Circuit, old: &[Monitor]) -> Vec<Monitor> {
    let mut out = Vec::new();
    for p in &circuit.parts {
        for rating in 0..p.ratings.len() {
            let kept = old
                .iter()
                .find(|m| m.part == p.id && m.rating == rating)
                .cloned();
            out.push(kept.unwrap_or(Monitor {
                part: p.id,
                rating,
                state: Watching::Below,
                entry: None,
            }));
        }
    }
    out
}

impl Watch {
    /// A watch of `circuit` at time 0, with its authored initial conditions.
    pub fn new(name: &str, circuit: Circuit, policy: Policy) -> Watch {
        let mut w = Watch {
            name: name.to_string(),
            monitors: monitors_of(&circuit, &[]),
            circuit,
            policy,
            solved: Vec::new(),
            component: BTreeMap::new(),
            design: Vec::new(),
            log: Vec::new(),
            dropped: 0,
            damaged: BTreeMap::new(),
            last: BTreeMap::new(),
            time: 0,
            powered: true,
            power_on_at: None,
            paused: None,
            revision: 0,
            ports: vec![Port::output("fault", Ty::Bool)],
        };
        w.build(false);
        w.observe();
        w
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// The design checks and solve failures of the circuit as it stands.
    pub fn design(&self) -> &[Finding] {
        &self.design
    }

    /// What the run raised, in order.
    pub fn log(&self) -> &[Finding] {
        &self.log
    }

    /// Run findings not kept because the log was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Every finding: the design's, then the run's.
    pub fn findings(&self) -> Vec<&Finding> {
        self.design.iter().chain(&self.log).collect()
    }

    /// The finding the run paused on.
    pub fn paused(&self) -> Option<&Finding> {
        self.paused.as_ref()
    }

    /// Goes on from a pause.
    pub fn resume(&mut self) {
        self.paused = None;
    }

    /// The damage state a part is in.
    pub fn damaged(&self, id: ElementId) -> Option<&Damage> {
        self.damaged.get(&id)
    }

    /// Whether a rating has tripped or a part is damaged.
    pub fn faulted(&self) -> bool {
        !self.damaged.is_empty() || self.monitors.iter().any(|m| m.state == Watching::Tripped)
    }

    /// Whether the sources are on.
    pub fn powered(&self) -> bool {
        self.powered
    }

    /// Whether every solved group is at rest.
    pub fn quiescent(&self) -> bool {
        self.solved
            .iter()
            .all(|s| s.group.as_ref().is_none_or(Group::quiescent))
    }

    /// A part's voltage and current now, or the last valid ones with their age.
    pub fn reading(&self, id: ElementId) -> Option<Readings> {
        let part = self.circuit.part(id)?;
        let live = self
            .component
            .get(&id)
            .and_then(|&k| self.solved.get(k))
            .and_then(|s| s.group.as_ref());
        if let Some(g) = live
            && let (Some(v), Ok(i)) = (volts_across(g, part), g.amps(id))
        {
            return Some(Readings {
                volts: Reading::Valid(v),
                amps: Reading::Valid(i),
            });
        }
        Some(match self.last.get(&id) {
            Some(l) => {
                let age_ns = self.time.saturating_sub(l.at_ns);
                Readings {
                    volts: Reading::Stale {
                        last: l.volts,
                        at_ns: l.at_ns,
                        age_ns,
                    },
                    amps: Reading::Stale {
                        last: l.amps,
                        at_ns: l.at_ns,
                        age_ns,
                    },
                }
            }
            None => Readings {
                volts: Reading::Unavailable,
                amps: Reading::Unavailable,
            },
        })
    }

    /// Changes a part's authored model at the current time (a switch thrown, a value changed, a
    /// model swapped). A damaged part keeps its damage state until a reset.
    pub fn edit(&mut self, id: ElementId, model: PartModel) -> Result<(), Error> {
        let part = self
            .circuit
            .parts
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(Error::UnknownPort)?;
        part.model = model;
        self.changed();
        Ok(())
    }

    /// Adds a part at the current time.
    pub fn insert(&mut self, part: Part) -> Result<(), Error> {
        if self.circuit.part(part.id).is_some() {
            return Err(Error::DuplicateId);
        }
        self.circuit.parts.push(part);
        self.changed();
        Ok(())
    }

    /// Takes a part out at the current time.
    pub fn remove(&mut self, id: ElementId) -> Result<Part, Error> {
        let i = self
            .circuit
            .parts
            .iter()
            .position(|p| p.id == id)
            .ok_or(Error::UnknownPort)?;
        let part = self.circuit.parts.remove(i);
        self.damaged.remove(&id);
        self.last.remove(&id);
        self.changed();
        Ok(part)
    }

    /// Reset the fault: every latched rating is cleared and every damaged part gets its authored
    /// model back, at the current time. Time and stored energy go on; a rating still exceeded
    /// starts its dwell again from now.
    pub fn reset(&mut self) {
        self.damaged.clear();
        for m in &mut self.monitors {
            if m.state == Watching::Tripped {
                m.state = Watching::Below;
                m.entry = None;
            }
        }
        self.paused = None;
        self.build(true);
        self.observe();
    }

    /// A power cycle: every independent source goes to zero now and comes back after `off_ns`;
    /// meanwhile stored energy decays through the circuit. Damage and latched ratings stay.
    pub fn power_cycle(&mut self, off_ns: u64) {
        self.powered = false;
        self.power_on_at = Some(self.time.saturating_add(off_ns));
        self.build(true);
        self.observe();
    }

    /// A new run: time 0, the authored initial conditions, every rating watched afresh and the
    /// run's findings cleared. Circuit edits and damage stay: damage is the part's state, not
    /// the run's; only a reset repairs it.
    pub fn restart(&mut self) {
        self.time = 0;
        self.powered = true;
        self.power_on_at = None;
        self.paused = None;
        self.log.clear();
        self.dropped = 0;
        self.last.clear();
        for m in &mut self.monitors {
            m.state = Watching::Below;
            m.entry = None;
        }
        self.build(false);
        self.observe();
    }

    /// Everything the watch is now.
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint(self.saved())
    }

    /// Back to a checkpoint exactly: time, circuit, solver state, ratings, damage and findings.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<(), Error> {
        self.load(&checkpoint.0)
    }

    fn saved(&self) -> Saved {
        Saved {
            circuit: self.circuit.clone(),
            solved: self
                .solved
                .iter()
                .map(|s| {
                    (
                        s.parts.clone(),
                        s.group.as_ref().map(Group::get_state),
                        s.base,
                    )
                })
                .collect(),
            component: self.component.clone(),
            design: self.design.clone(),
            log: self.log.clone(),
            dropped: self.dropped,
            monitors: self.monitors.clone(),
            damaged: self.damaged.clone(),
            last: self.last.clone(),
            time: self.time,
            powered: self.powered,
            power_on_at: self.power_on_at,
            paused: self.paused.clone(),
            revision: self.revision,
        }
    }

    fn load(&mut self, saved: &Saved) -> Result<(), Error> {
        let mut solved = Vec::new();
        for (parts, state, base) in &saved.solved {
            let group = match state {
                Some(state) => Some(Group::from_state(state)?),
                None => None,
            };
            solved.push(Solved {
                parts: parts.clone(),
                group,
                base: *base,
            });
        }
        self.solved = solved;
        self.circuit = saved.circuit.clone();
        self.component = saved.component.clone();
        self.design = saved.design.clone();
        self.log = saved.log.clone();
        self.dropped = saved.dropped;
        self.monitors = saved.monitors.clone();
        self.damaged = saved.damaged.clone();
        self.last = saved.last.clone();
        self.time = saved.time;
        self.powered = saved.powered;
        self.power_on_at = saved.power_on_at;
        self.paused = saved.paused.clone();
        self.revision = saved.revision;
        Ok(())
    }

    /// After a circuit edit: the ratings of the parts there now, the groups built again.
    fn changed(&mut self) {
        self.monitors = monitors_of(&self.circuit, &self.monitors);
        self.build(true);
        self.observe();
    }

    /// The element the solver gets for a part: its damage state over its authored model, sources
    /// at zero while the power is off, and its stored voltage or current carried when `carry`.
    fn element(&self, p: &Part, carry: bool) -> Option<Element> {
        let PartModel::Native(authored) = &p.model else {
            return None;
        };
        let mut model = self.damaged.get(&p.id).map_or(*authored, |d| d.model);
        if !self.powered {
            model = match model {
                Model::Voltage { .. } => Model::Voltage { volts: 0. },
                Model::Current { .. } => Model::Current { amps: 0. },
                m => m,
            };
        }
        if carry && let Some(last) = self.last.get(&p.id) {
            model = match model {
                Model::Capacitor { farads, .. } => Model::Capacitor {
                    farads,
                    initial_volts: last.volts,
                },
                Model::Inductor { henries, .. } => Model::Inductor {
                    henries,
                    initial_amps: last.amps,
                },
                m => m,
            };
        }
        Some(Element {
            id: p.id,
            a: p.a,
            b: p.b,
            model,
        })
    }

    /// The design checks, then a solver group for every connected group that has one reference
    /// and no model finding, at the current time.
    fn build(&mut self, carry: bool) {
        if carry {
            self.record();
        }
        self.revision += 1;
        let mut design = check(&self.circuit);
        let blocked: BTreeSet<ElementId> = design
            .iter()
            .filter(|f| f.class() == Class::Model || f.kind == Kind::DuplicateId)
            .flat_map(|f| f.parts.iter().copied())
            .collect();
        let mut solved = Vec::new();
        let mut component = BTreeMap::new();
        let mut failed = Vec::new();
        for c in components(&self.circuit) {
            let ids: Vec<ElementId> = c.parts.iter().map(|&i| self.circuit.parts[i].id).collect();
            for &id in &ids {
                component.insert(id, solved.len());
            }
            let mut group = None;
            if c.references.len() == 1 && !ids.iter().any(|id| blocked.contains(id)) {
                let elements: Vec<Element> = c
                    .parts
                    .iter()
                    .filter_map(|&i| self.element(&self.circuit.parts[i], carry))
                    .collect();
                match groups(
                    self.circuit.authority,
                    self.revision,
                    &elements,
                    &c.references,
                ) {
                    Ok(mut built) if built.len() == 1 => group = built.pop(),
                    Ok(_) => {}
                    Err(e) => failed.push((ids.clone(), e)),
                }
            }
            solved.push(Solved {
                parts: ids,
                group,
                base: self.time,
            });
        }
        for (ids, e) in failed {
            let f = failure(&self.circuit, &ids, &design, e, Some(self.time));
            self.raise(&f);
            design.push(f);
        }
        self.solved = solved;
        self.component = component;
        self.design = design;
        self.record();
    }

    /// The last valid readings of every part of a solved group, now.
    fn record(&mut self) {
        for s in &self.solved {
            let Some(g) = &s.group else { continue };
            for &id in &s.parts {
                if let Some(p) = self.circuit.part(id)
                    && let (Some(volts), Ok(amps)) = (volts_across(g, p), g.amps(id))
                {
                    self.last.insert(
                        id,
                        Last {
                            volts,
                            amps,
                            at_ns: self.time,
                        },
                    );
                }
            }
        }
    }

    fn states(&self) -> Vec<Option<State>> {
        self.solved
            .iter()
            .map(|s| s.group.as_ref().map(Group::get_state))
            .collect()
    }

    /// A monitor's rating and part.
    fn rating(&self, i: usize) -> Option<(&Part, &crate::diagnosis::Rating)> {
        let m = self.monitors.get(i)?;
        let part = self.circuit.part(m.part)?;
        Some((part, part.ratings.get(m.rating)?))
    }

    /// A monitor's rated value now and whether it is above the limit.
    fn value(&self, i: usize) -> Option<(f64, bool)> {
        let (part, rating) = self.rating(i)?;
        let k = *self.component.get(&part.id)?;
        let g = self.solved.get(k)?.group.as_ref()?;
        let v = measure(g, part, rating.rated)?;
        Some((v, v.abs() > rating.limit))
    }

    fn dwell(&self, i: usize) -> u64 {
        self.rating(i).map_or(0, |(_, r)| r.dwell_ns)
    }

    /// Pauses on a finding of a selected class.
    fn raise(&mut self, f: &Finding) {
        if self.paused.is_none() && self.policy.pause_on.contains(&f.class()) {
            self.paused = Some(f.clone());
        }
    }

    fn push(&mut self, f: Finding) -> Option<usize> {
        self.raise(&f);
        if self.log.len() >= MAX_LOG {
            self.dropped += 1;
            return None;
        }
        self.log.push(f);
        Some(self.log.len() - 1)
    }

    /// Advances to `target`, stopping at every check, dwell end and power-on, at a located onset
    /// or clearing, and at a pause.
    fn run(&mut self, target: u64) -> u64 {
        let mut work = 0u64;
        loop {
            if self.paused.is_some() {
                break;
            }
            if let Some(on) = self.power_on_at
                && on <= self.time
            {
                self.power_on_at = None;
                self.powered = true;
                self.build(true);
                self.observe();
                continue;
            }
            let now = self.time;
            if now >= target {
                break;
            }
            let mut stop = target;
            if let Some(on) = self.power_on_at {
                stop = stop.min(on);
            }
            for i in 0..self.monitors.len() {
                if let Watching::Above { since } = self.monitors[i].state {
                    stop = stop.min(since.saturating_add(self.dwell(i)));
                }
            }
            if !self.monitors.is_empty() && !self.quiescent() {
                stop = stop.min(now.saturating_add(self.policy.check_ns.max(1)));
            }
            let stop = stop.max(now + 1);
            let before = self.states();
            let mut failed = Vec::new();
            for (k, s) in self.solved.iter_mut().enumerate() {
                if let Some(g) = s.group.as_mut() {
                    match g.advance_to(stop.saturating_sub(s.base)) {
                        Ok(a) => work = work.saturating_add(a.steps),
                        Err(e) => failed.push((k, e)),
                    }
                }
            }
            self.time = stop;
            for (k, e) in failed {
                self.fail(k, e, stop);
            }
            self.settle(now, &before);
        }
        work
    }

    /// A group the solver could not advance: it is not solved from now on, its parts' readings
    /// are stale, and the failure is a run finding at the time it was attempted.
    fn fail(&mut self, k: usize, e: Error, at: u64) {
        let Some(s) = self.solved.get_mut(k) else {
            return;
        };
        s.group = None;
        let ids = s.parts.clone();
        let f = failure(&self.circuit, &ids, &self.design, e, Some(at));
        self.push(f);
    }

    /// After an advance from `t0`: back to the earliest onset or clearing in between, located to
    /// the nanosecond, then the rule applied at the time reached.
    fn settle(&mut self, t0: u64, before: &[Option<State>]) {
        let t1 = self.time;
        let mut earliest: Option<u64> = None;
        for i in 0..self.monitors.len() {
            let Some((_, above)) = self.value(i) else {
                continue;
            };
            let changed = match self.monitors[i].state {
                Watching::Below => above,
                Watching::Above { .. } => !above,
                Watching::Tripped => false,
            };
            if changed {
                let t = self.locate(i, t0, t1, before, above);
                earliest = Some(earliest.map_or(t, |e| e.min(t)));
            }
        }
        if let Some(t) = earliest
            && t < t1
        {
            self.roll_back(t, before);
        }
        self.record();
        self.observe();
    }

    /// The first time in (t0, t1] at which monitor `i`'s condition is `above`, by bisection on
    /// its group's state from `t0`.
    fn locate(&self, i: usize, t0: u64, t1: u64, before: &[Option<State>], above: bool) -> u64 {
        let Some((part, rating)) = self.rating(i) else {
            return t1;
        };
        let Some(&k) = self.component.get(&part.id) else {
            return t1;
        };
        let (Some(Some(state)), Some(solved)) = (before.get(k), self.solved.get(k)) else {
            return t1;
        };
        let Ok(mut scratch) = Group::from_state(state) else {
            return t1;
        };
        let (mut lo, mut hi) = (t0, t1);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if scratch.set_state(state).is_err()
                || scratch.advance_to(mid.saturating_sub(solved.base)).is_err()
            {
                return hi;
            }
            let at_mid = measure(&scratch, part, rating.rated).map(|v| v.abs() > rating.limit);
            if at_mid == Some(above) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }

    /// Every group back to its state at `t0` and advanced again to `t`.
    fn roll_back(&mut self, t: u64, before: &[Option<State>]) {
        for (s, state) in self.solved.iter_mut().zip(before) {
            if let (Some(g), Some(state)) = (s.group.as_mut(), state)
                && g.set_state(state).is_ok()
            {
                // The same advance from the same state as the bisection's: it succeeded there.
                let _ = g.advance_to(t.saturating_sub(s.base));
            }
        }
        self.time = t;
    }

    /// The rule at the current time: an onset, a clearing, or a fault at the dwell's end.
    fn observe(&mut self) {
        let now = self.time;
        for i in 0..self.monitors.len() {
            let Some((value, above)) = self.value(i) else {
                continue;
            };
            match self.monitors[i].state {
                Watching::Below if above => {
                    self.onset(i, now, value);
                    if self.dwell(i) == 0 {
                        self.trip(i, now, value);
                    }
                }
                Watching::Above { .. } if !above => self.clear(i, now),
                Watching::Above { since } if since.saturating_add(self.dwell(i)) <= now => {
                    self.trip(i, now, value);
                }
                _ => {}
            }
        }
    }

    fn rating_limit(&self, i: usize, observed: f64) -> Option<Limit> {
        let (part, rating) = self.rating(i)?;
        Some(Limit {
            part: part.id,
            quantity: rating.rated.name(),
            unit: rating.rated.unit(),
            bound: Bound::AtMost(rating.limit),
            dwell_ns: Some(rating.dwell_ns),
            observed: Some(observed),
        })
    }

    fn onset(&mut self, i: usize, now: u64, value: f64) {
        let Some((part, rating)) = self.rating(i) else {
            return;
        };
        let mut f = Finding::new(
            Kind::RatingExceeded {
                rated: rating.rated,
                onset_ns: now,
                cleared_ns: None,
                fault_ns: None,
            },
            vec![part.id],
            part.terminals().to_vec(),
        );
        f.at_ns = Some(now);
        f.damage = rating.damage.clone();
        f.text = format!(
            "{}: {} {} is above its rating of {} from {}; the fault follows if it stays above \
             for {}.",
            part.name,
            rating.rated.name(),
            si(value.abs(), rating.rated.unit()),
            si(rating.limit, rating.rated.unit()),
            duration(now),
            duration(rating.dwell_ns)
        );
        f.limits.extend(self.rating_limit(i, value.abs()));
        let entry = self.push(f);
        let m = &mut self.monitors[i];
        m.state = Watching::Above { since: now };
        m.entry = entry;
    }

    fn clear(&mut self, i: usize, now: u64) {
        let Watching::Above { since } = self.monitors[i].state else {
            return;
        };
        let dwell = self.dwell(i);
        if let Some(e) = self.monitors[i].entry
            && let Some(f) = self.log.get_mut(e)
        {
            if let Kind::RatingExceeded { cleared_ns, .. } = &mut f.kind {
                *cleared_ns = Some(now);
            }
            f.text.push_str(&format!(
                " Back within it at {} after {}, shorter than its dwell of {}: no fault.",
                duration(now),
                duration(now - since),
                duration(dwell)
            ));
        }
        let m = &mut self.monitors[i];
        m.state = Watching::Below;
        m.entry = None;
    }

    fn trip(&mut self, i: usize, now: u64, value: f64) {
        let Some((part, rating)) = self.rating(i) else {
            return;
        };
        let (id, name, terminals, damage, dwell) = (
            part.id,
            part.name.clone(),
            part.terminals().to_vec(),
            rating.damage.clone(),
            rating.dwell_ns,
        );
        let limit = self.rating_limit(i, value.abs());
        let mut tripped = None;
        if let Some(e) = self.monitors[i].entry
            && let Some(f) = self.log.get_mut(e)
        {
            if let Kind::RatingExceeded { fault_ns, .. } = &mut f.kind {
                *fault_ns = Some(now);
            }
            f.limits = limit.into_iter().collect();
            f.text.push_str(&format!(
                " It stayed above for its dwell of {}: fault at {}.",
                duration(dwell),
                duration(now)
            ));
            tripped = Some(f.clone());
        }
        self.monitors[i].state = Watching::Tripped;
        if let Some(f) = tripped {
            self.raise(&f);
        }
        let Some(d) = damage else {
            return;
        };
        let mut f = Finding::new(Kind::Damaged, vec![id], terminals);
        f.at_ns = Some(now);
        f.text = format!(
            "{name} is in its damage state \"{}\" from {}{}; a reset repairs it.",
            d.name,
            duration(now),
            if d.imposed {
                ", by an imposed failure rule, not by modeled damage physics"
            } else {
                ""
            }
        );
        f.limits.extend(self.rating_limit(i, value.abs()));
        f.damage = Some(d.clone());
        self.damaged.insert(id, d);
        self.push(f);
        self.build(true);
    }
}

impl Stepping for Watch {
    fn name(&self) -> &str {
        &self.name
    }

    /// Driven by its checks, dwell ends and power-on alone.
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }

    /// One output: "fault", true while a rating is tripped or a part is damaged.
    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }

    fn now(&self) -> Time {
        self.time
    }

    fn next_due(&self) -> Option<Time> {
        if self.paused.is_some() {
            return None;
        }
        let mut due = self.power_on_at;
        for i in 0..self.monitors.len() {
            if let Watching::Above { since } = self.monitors[i].state {
                let t = since.saturating_add(self.dwell(i));
                due = Some(due.map_or(t, |d| d.min(t)));
            }
        }
        if !self.monitors.is_empty() && !self.quiescent() {
            let t = self.time.saturating_add(self.policy.check_ns.max(1));
            due = Some(due.map_or(t, |d| d.min(t)));
        }
        due
    }

    fn set_input(&mut self, port: PortId, _value: Value) -> Result<(), StepError> {
        if usize::from(port) < self.ports.len() {
            Err(StepError::NotAnInput(port))
        } else {
            Err(StepError::NoSuchPort(port))
        }
    }

    fn output(&self, port: PortId) -> Option<Value> {
        (port == 0).then(|| Value::Bool(self.faulted()))
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        let work = if t >= self.time { self.run(t) } else { 0 };
        Advanced {
            reached: self.time,
            work: u32::try_from(work).unwrap_or(u32::MAX),
        }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.time,
            hash: self.state_hash(),
            state: Box::new(self.saved()),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        self.load(saved).map_err(|_| StepError::ForeignSnapshot)
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.time);
        h.u64(self.revision);
        h.bytes(&[u8::from(self.powered), u8::from(self.paused.is_some())]);
        h.u64(self.power_on_at.unwrap_or(u64::MAX));
        for s in &self.solved {
            h.u64(s.base);
            h.u64(
                s.group
                    .as_ref()
                    .map_or(u64::MAX, |g| g.get_state().fingerprint()),
            );
        }
        for m in &self.monitors {
            let (tag, since) = match m.state {
                Watching::Below => (0, 0),
                Watching::Above { since } => (1, since),
                Watching::Tripped => (2, 0),
            };
            h.bytes(&[tag]);
            h.u64(since);
        }
        for id in self.damaged.keys() {
            h.u64(*id);
        }
        h.u64(self.log.len() as u64);
        h.finish()
    }
}

impl Watch {
    /// The watch a snapshot of one holds, built again: how a caller reads a watch the master
    /// owns (`Master::snapshots`).
    pub fn from_snapshot(name: &str, snapshot: &Snapshot) -> Option<Watch> {
        let saved = snapshot.state.downcast_ref::<Saved>()?;
        let mut w = Watch {
            name: name.to_string(),
            circuit: saved.circuit.clone(),
            policy: Policy::default(),
            solved: Vec::new(),
            component: BTreeMap::new(),
            design: Vec::new(),
            log: Vec::new(),
            dropped: 0,
            monitors: Vec::new(),
            damaged: BTreeMap::new(),
            last: BTreeMap::new(),
            time: 0,
            powered: true,
            power_on_at: None,
            paused: None,
            revision: 0,
            ports: vec![Port::output("fault", Ty::Bool)],
        };
        w.load(saved).ok()?;
        Some(w)
    }
}
