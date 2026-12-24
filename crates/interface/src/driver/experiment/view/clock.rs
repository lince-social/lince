//! The bench's run on the one simulation clock (Ailuros Workbench, "Schedule controls on the
//! common simulation clock. Log accepted time, microstep, source, occurrence and value. For each
//! pointer gesture record the applied samples and keep one undoable design change if the builder
//! chooses to adopt the final setting. Keep a momentary input in the experiment. Pause on
//! structural edits, preview the changed topology and resume only with a valid state transfer or
//! an explicit reset.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | Schedule controls on the common simulation clock | [`Run`] owns the session bench's one [`Authority`] (Ailuros 17). The circuit is one domain of it ([`Circuit`]), which advances the very groups the bench solves ([`Solve`]); each control is a domain of one input ([`Knob`]) that the authority stamps and delivers, at its instant, to the element `lince_network_instruments::Bench::drive` made an input ([`Run::apply`]). While the run goes, its clock follows the wall clock ([`Run::catch_up`]). |
//! | Log accepted time, microstep, source, occurrence and value | The authority's journal, each entry said with its control's unit ([`Run::journal`]) |
//! | For each pointer gesture record the applied samples | [`Run::begin`] at the press, every sample the clock accepted while the pointer is held, [`Run::end`] at the release: one [`Gesture`] |
//! | Keep one undoable design change if the builder chooses to adopt the final setting | [`Run::adoptable`] names the part and the last gesture's final value; `Adopt setting` writes it as one sheet edit through the session's guarded edit, which one Undo reverts whole (`super::adopt`) |
//! | Keep a momentary input in the experiment | [`Run::momentary`]: the press now and its release scheduled on the clock, both journalled; neither becomes a setting of the experiment nor is offered for adoption, and a control held by one takes no other input until it is released |
//! | Pause on structural edits | [`Run::follow`]: a compilation whose [`Shape`] differs from the circuit on the clock pauses the run; the clock stands still and no control is accepted |
//! | Preview the changed topology | [`Run::follow`] lists each element gone, new or reconnected, by its terminals, and whether its stored state can be transferred |
//! | Resume only with a valid state transfer or an explicit reset | [`Run::transfer`] carries the clock's own groups into the new topology only where every group keeps its nets ([`Live::carry_from`]) and refuses otherwise; [`Run::reset`] starts a fresh run of the new topology from its initial state |
//!
//! **One solve.** The circuit domain holds the same [`Solve`] handles the bench's [`Live`] holds:
//! the meter the bench attaches and the input the clock delivers act on one group, and nothing
//! solves it a second time.
//!
//! **Responsive under a costly solve** (Workbench, "Keep the UI responsive during costly solves
//! … Record wall time, simulation time, solver steps and stale sample age separately. Under
//! overload show the actual speed and backlog. Never skip electrical events to meet a display
//! target."): [`Run::catch_up`] advances in slices of simulated time and stops once it has spent
//! [`BUDGET_NS`] of wall time, so the interface gets its turn; what is left is the backlog, taken
//! up at the next wake ([`Run::next_wake`]). Each slice runs every event and every scheduled input
//! up to its end, in order: falling behind slows the run, it never skips. [`Run::timing`] says the
//! four times apart, and the actual speed and backlog when the run cannot keep up. The latency
//! from an accepted input to its presented reading is kept by [`super::latency::Latency`].
//!
//! **The experiment keeps its settings.** A control set away from where the design rests it keeps
//! that setting across a revision that leaves its part's value alone: the clock delivers it again
//! into the recompiled circuit, journalled as kept. Where the edit changed the part's value, the
//! design's new value stands.

mod holds;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lince_ailuros_project::session::sha256_hex;
use lince_kernel::master::{Accepted, Authority, DomainId};
use lince_network_instruments::Bench as Instruments;
use lince_network_instruments::Setting;
use lince_network_solver::ElementId;
use lince_wire::stepping::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, Stamp, StateHasher, StepError, Stepping, Time, Ty,
    Value,
};

use super::super::circuit::Which;
use super::latency::{Latency, ms};
use super::live::{Live, Rewired, same_nets};

/// The wall time one catch-up may spend advancing before it gives the interface its turn.
pub(crate) const BUDGET_NS: u64 = 8_000_000;
/// The simulated time of the first slice, and the bounds an adapting slice stays within.
const SLICE: Time = 1_000_000;
const MIN_SLICE: Time = 1_000;
const MAX_SLICE: Time = 10_000_000_000;
/// The wall delay before taking up a backlog again: the interface gets a turn in between.
const BACKLOG_WAKE_NS: u64 = 4_000_000;
/// A run more than this far behind the wall clock after a catch-up is overloaded.
const OVERLOAD_NS: Time = 50_000_000;
/// The wall-clock window the actual speed is measured over.
const SPEED_WINDOW_NS: u64 = 1_000_000_000;

/// The control that sets the simulated supply's volts: the experiment's own, not the design's.
pub const SUPPLY_SETPOINT: &str = "Supply setpoint";
/// The source of every sample a pointer gesture applies.
pub const POINTER: &str = "pointer";
/// The source of a keyboard step of the knob.
pub const KEYBOARD: &str = "keyboard";
/// The source of a typed setting.
pub const TYPED: &str = "typed entry";
/// The source of a switch toggled.
pub const TOGGLE: &str = "toggle";
/// The source of a momentary press and of its release.
pub const MOMENTARY: &str = "momentary press";
/// The source of a setting the experiment keeps across a revision.
const KEPT: &str = "experiment";

/// A solving group of the live bench, held by the bench that attaches its instruments and by the
/// clock that advances it and delivers its inputs: one solve, two holders.
pub(crate) type Solve = Arc<Mutex<Instruments>>;

/// A group made one [`Solve`].
pub(crate) fn solve(bench: Instruments) -> Solve {
    Arc::new(Mutex::new(bench))
}

/// The group, held for one use. A holder that panicked left it as it was: it is read as it is.
pub(crate) fn held(solve: &Solve) -> MutexGuard<'_, Instruments> {
    solve.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The circuit's topology without its values or node numbers: each element as its part, its kind
/// and the terminals on each of its two ends ([`Live::shape`]).
pub(crate) type Shape = BTreeSet<(String, String, Vec<String>, Vec<String>)>;

/// One control of the live bench: what a builder turns, presses or sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    /// Its name, which says what it sets: `Supply setpoint`, `R2 resistance`, `SW1 switch`.
    pub name: String,
    /// Identity of the placed terminals and, for a model control, its definition.
    pub(crate) owner: String,
    /// The part it belongs to; `None` for the simulated supply, which is the experiment's.
    pub part: Option<String>,
    pub setting: Setting,
    /// The value the compiled design states: where the control rests.
    pub rest: Value,
    /// The group that holds its element, and the port that group's bench drives it on.
    pub(crate) group: usize,
    pub(crate) port: PortId,
    /// For a control of a part's behavior model (a knob's `position`): every element the model
    /// makes, set together at each setting. `setting` is then what those elements take.
    pub(crate) turn: Option<Turn>,
}

/// A control of a part's behavior model: the model is expanded again at each setting and every
/// element it makes is set at the one stamp (Potentiometer, the knob's position moving both
/// halves of its track).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Turn {
    /// The model's unit for it; `1` for a fraction such as a position.
    pub unit: String,
    /// The range the model admits; a setting outside it is refused before it reaches the clock.
    pub min: f64,
    pub max: f64,
    /// Every element in the model, with the index of its solver group.
    pub ports: Vec<(usize, ElementId)>,
    pub labels: Arc<BTreeMap<ElementId,String>>,
    pub expand: Expand,
}

/// The model expanded at one setting: each element's id and model.
pub(crate) type Expanded = Result<Vec<(ElementId, lince_network_solver::Model)>, String>;

/// The model's own expansion, at a setting of its control.
#[derive(Clone)]
pub(crate) struct Expand(pub(crate) Arc<dyn Fn(&BTreeMap<String, Value>) -> Expanded + Send + Sync>);

impl std::fmt::Debug for Expand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the part's behavior model, expanded at each setting")
    }
}

impl PartialEq for Expand {
    fn eq(&self, other: &Expand) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Control {
    fn retains(&self, previous: &Self) -> bool {
        self.owner == previous.owner
            && self.rest == previous.rest
            && self.setting == previous.setting
            && self.ty() == previous.ty()
            && self.turn.as_ref().map(|t| (&t.unit, t.min, t.max))
                == previous.turn.as_ref().map(|t| (&t.unit, t.min, t.max))
    }

    /// The unit its value is said in.
    pub fn unit(&self) -> &str {
        match &self.turn {
            Some(turn) if turn.unit == "1" => "",
            Some(turn) => super::super::inputs::symbol(&turn.unit).unwrap_or(&turn.unit),
            None => unit(self.setting),
        }
    }

    /// One of its values as the builder reads it: `1500 Ω`, `closed`, `0.25` of a position.
    pub fn said(&self, value: Value) -> String {
        match (&self.turn, value) {
            (Some(_), Value::Real(v)) if self.unit().is_empty() => format!("{v}"),
            (Some(_), Value::Real(v)) => format!("{v} {}", self.unit()),
            _ => said(self.setting, value),
        }
    }

    /// The type of the input port it is on the clock.
    fn ty(&self) -> Ty {
        match self.turn {
            Some(_) if matches!(self.rest, Value::Bool(_)) => Ty::Bool,
            Some(_) => Ty::real(Dim::NONE),
            None => self.setting.ty(),
        }
    }
}

fn unit(setting: Setting) -> &'static str {
    match setting {
        Setting::Ohms => "Ω",
        Setting::Volts => "V",
        Setting::Amps => "A",
        Setting::Closed => "",
    }
}

fn said(setting: Setting, value: Value) -> String {
    match value {
        Value::Bool(true) => "closed".to_owned(),
        Value::Bool(false) => "open".to_owned(),
        Value::Real(v) => format!("{v} {}", unit(setting)),
        Value::Int(i) => i.to_string(),
    }
}

/// A run time, exact to the nanosecond: `0.001500000 s`.
pub(crate) fn seconds(t: Time) -> String {
    format!("{}.{:09} s", t / 1_000_000_000, t % 1_000_000_000)
}

/// An accepted resistance in a single simultaneous control update. Use the
/// authored element name, never the solver's transient node numbering.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Resistance {
    pub element: String,
    pub ohms: f64,
}

pub(super) fn resistance_text(values: &[Resistance]) -> String {
    values.iter().map(|r| format!("{} {} Ω", r.element, r.ohms)).collect::<Vec<_>>().join(" · ")
}

struct Update {
    name: String,
    setting: Value,
    values: Vec<Resistance>,
}

/// What the clock's domains share: the groups on the clock and where each control lands.
#[derive(Default)]
struct Wiring {
    groups: Vec<Solve>,
    /// Where each control lands, by the control's name.
    routes: BTreeMap<String, Route>,
    accepted: BTreeMap<String, Value>,
    // One receipt per input in delivery order. Roll back alongside the
    // solver if a later input in the same clock transaction is refused.
    updates: Vec<Update>,
    /// The run's time minus the groups' own: a fresh circuit mounted mid-run starts at its 0.
    base: Time,
    /// The run's time the groups stand at.
    now: Time,
    /// Steps the solver took for the groups of this run, every advance counted.
    steps: u64,
    /// Accepted group solves at an input stamp, separate from integration steps.
    control_solves: u64,
}

/// Where a control lands: one group's own port, or every element a part's model makes.
enum Route {
    Port(usize, PortId),
    Model(Turn),
}

type Shared = Arc<Mutex<Wiring>>;

fn wired(wiring: &Shared) -> MutexGuard<'_, Wiring> {
    wiring.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The bench's circuit as a domain of the clock: it advances the groups mounted on it, and only
/// those. It has no ports; the controls are domains of their own ([`Knob`]).
struct Circuit {
    wiring: Shared,
}

/// What a snapshot of the circuit domain holds.
struct Saved {
    now: Time,
    base: Time,
    control_solves: u64,
    groups: Vec<Snapshot>,
    accepted: BTreeMap<String, Value>,
    updates: usize,
}

impl Stepping for Circuit {
    fn name(&self) -> &str {
        "bench circuit"
    }

    fn clock(&self) -> Clock {
        Clock::EVENTS
    }

    fn ports(&self) -> &[Port] {
        &[]
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }

    fn now(&self) -> Time {
        wired(&self.wiring).now
    }

    fn next_due(&self) -> Option<Time> {
        let wiring = wired(&self.wiring);
        wiring
            .groups
            .iter()
            .filter_map(|g| Stepping::next_due(&*held(g)))
            .min()
            .map(|t| t.saturating_add(wiring.base))
    }

    fn set_input(&mut self, port: PortId, _value: Value) -> Result<(), StepError> {
        Err(StepError::NoSuchPort(port))
    }

    fn output(&self, _port: PortId) -> Option<Value> {
        None
    }

    /// Every group to `t`. A group the solver stopped short reports where it stands, so the
    /// clock sees the stall rather than a point that was never reached.
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut wiring = wired(&self.wiring);
        if t <= wiring.now {
            return Advanced {
                reached: wiring.now,
                work: 0,
            };
        }
        let base = wiring.base;
        let mut work = 0u32;
        let mut reached = t;
        let mut steps = wiring.steps;
        for group in &wiring.groups {
            let done = Stepping::advance_to(&mut *held(group), t.saturating_sub(base));
            work = work.saturating_add(done.work);
            steps = steps.saturating_add(u64::from(done.work));
            reached = reached.min(done.reached.saturating_add(base));
        }
        wiring.steps = steps;
        wiring.now = reached.max(wiring.now);
        Advanced {
            reached: wiring.now,
            work,
        }
    }

    fn get_state(&self) -> Snapshot {
        let saved = {
            let wiring = wired(&self.wiring);
            Saved {
                now: wiring.now,
                base: wiring.base,
                control_solves: wiring.control_solves,
                accepted: wiring.accepted.clone(),
                updates: wiring.updates.len(),
                groups: wiring
                    .groups
                    .iter()
                    .map(|g| Stepping::get_state(&*held(g)))
                    .collect(),
            }
        };
        Snapshot {
            time: saved.now,
            hash: self.state_hash(),
            state: Box::new(saved),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        let mut wiring = wired(&self.wiring);
        if saved.groups.len() != wiring.groups.len() || saved.updates > wiring.updates.len() {
            return Err(StepError::ForeignSnapshot);
        }
        for (group, state) in wiring.groups.iter().zip(&saved.groups) {
            Stepping::set_state(&mut *held(group), state)?;
        }
        wiring.now = saved.now;
        wiring.base = saved.base;
        wiring.control_solves = saved.control_solves;
        wiring.accepted.clone_from(&saved.accepted);
        wiring.updates.truncate(saved.updates);
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let wiring = wired(&self.wiring);
        let mut h = StateHasher::new();
        h.u64(wiring.now);
        h.u64(wiring.base);
        for (name, value) in &wiring.accepted {
            h.u64(name.len() as u64);
            h.bytes(name.as_bytes());
            h.value(*value);
        }
        for group in &wiring.groups {
            h.u64(Stepping::state_hash(&*held(group)));
        }
        h.finish()
    }
}

/// One control as a domain of the clock: one input, delivered at its stamp to the element the
/// control sets in whichever circuit the clock holds then, found by the control's name.
struct Knob {
    name: String,
    ports: [Port; 1],
    wiring: Shared,
    now: Time,
}

impl Stepping for Knob {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        Clock::EVENTS
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }

    fn now(&self) -> Time {
        self.now
    }

    fn next_due(&self) -> Option<Time> {
        None
    }

    /// The value lands on the control's element now, as the solver's accepted edit; a value the
    /// element cannot take is refused and leaves the circuit as it was. A control whose part is
    /// gone from the circuit on the clock takes nothing.
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        if port != 0 {
            return Err(StepError::NoSuchPort(port));
        }
        let mut wiring = wired(&self.wiring);
        let expected = self.ports[0].ty;
        let wrong = || StepError::WrongType { port, expected };
        if !value.fits(expected) {
            return Err(wrong());
        }
        let Some(route) = wiring.routes.get(&self.name) else {
            return Err(StepError::NoSuchPort(port));
        };
        let mut values=Vec::new();
        let solves = match route {
            &Route::Port(at, inner) => {
                let group = wiring.groups.get(at).ok_or(StepError::NoSuchPort(port))?;
                Stepping::set_input(&mut *held(group), inner, value).map_err(|e| match e {
                    StepError::WrongType { .. } => wrong(),
                    StepError::NotAnInput(_) => StepError::NotAnInput(port),
                    StepError::NoSuchPort(_) => StepError::NoSuchPort(port),
                    other => other,
                })?;
                wiring.accepted.insert(self.name.clone(), value);
                1
            }
            Route::Model(turn) => {
                if let Value::Real(x) = value
                    && !(turn.min..=turn.max).contains(&x)
                {
                    return Err(wrong());
                }
                let (ports,expand)=(&turn.ports,&turn.expand);
                let mut proposed = wiring.accepted.clone();
                proposed.insert(self.name.clone(), value);
                let models = (expand.0)(&proposed).map_err(|_| wrong())?;
                if models.len() != ports.len() {
                    return Err(StepError::NotAnInput(port));
                }
                let mut batches = BTreeMap::new();
                for &(group, id) in ports {
                    let model = models.iter().find(|(element, _)| *element == id)
                        .ok_or(StepError::NoSuchPort(port))?.1;
                    if let lince_network_solver::Model::Resistor{ohms}=model {
                        values.push(Resistance{
                            element: turn.labels.get(&id).cloned().ok_or(StepError::NoSuchPort(port))?,
                            ohms,
                        });
                    }
                    batches.entry(group).or_insert_with(Vec::new).push((id, model));
                }
                // Keep every involved group locked, in the same order as the
                // clock. Each group solves once and a refusal restores all.
                let solves = batches.len() as u64;
                {
                    let mut locked = Vec::new();
                    for (index, changes) in batches {
                        let group = wiring.groups.get(index).ok_or(StepError::NoSuchPort(port))?;
                        let bench = held(group);
                        let prior = Stepping::get_state(&*bench);
                        locked.push((bench, prior, changes));
                    }
                    if locked.iter_mut().any(|(bench, _, changes)| bench.edit_batch(changes).is_err()) {
                        for (mut bench, prior, _) in locked {
                            Stepping::set_state(&mut *bench, &prior)?;
                        }
                        return Err(wrong());
                    }
                }
                wiring.accepted = proposed;
                solves
            }
        };
        wiring.control_solves = wiring.control_solves.saturating_add(solves);
        wiring.updates.push(Update{name:self.name.clone(),setting:value,values});
        Ok(())
    }

    fn output(&self, _port: PortId) -> Option<Value> {
        None
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        self.now = self.now.max(t);
        Advanced {
            reached: self.now,
            work: 0,
        }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.state_hash(),
            state: Box::new(self.now),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        self.now = *snapshot
            .state
            .downcast_ref::<Time>()
            .ok_or(StepError::ForeignSnapshot)?;
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.bytes(self.name.as_bytes());
        h.u64(self.now);
        h.finish()
    }
}

/// One pointer gesture on a control: the press, every sample the clock accepted while it was
/// held, the release.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Gesture {
    pub number: u32,
    pub control: String,
    owner: Option<String>,
    /// Every sample the clock accepted during the gesture, in order, with its stamp.
    pub samples: Vec<Accepted>,
    /// Whether its final setting became a design change.
    pub adopted: bool,
}

/// The circuit on the clock.
struct Mounted {
    which: Which,
    groups: Vec<Solve>,
    load: ElementId,
    controls: Vec<Control>,
    shape: Shape,
    storage: BTreeMap<ElementId, String>,
    digest: String,
}

/// A run time, said on the wall clock: a function of nothing that returns nanoseconds.
pub(crate) type Wall = Box<dyn FnMut() -> u64>;

/// The session bench's run: its one clock authority, the circuit on it and its controls.
pub(crate) struct Run {
    authority: Authority,
    circuit: DomainId,
    wiring: Shared,
    /// Each control's domain and what it sets, by its name.
    knobs: BTreeMap<String, (DomainId, Control)>,
    mounted: Option<Mounted>,
    /// A replay has one source revision. Runs spanning an edit retain their
    /// journal, but cannot replay earlier inputs against a later model.
    single_revision: bool,
    wall: Wall,
    /// While it runs: the wall-clock and run instants it was started or resumed at.
    origin: Option<(u64, Time)>,
    /// While paused on a structural edit: the preview of the changed topology.
    paused: Option<Vec<String>>,
    gestures: Vec<Gesture>,
    open: Option<Gesture>,
    /// What happened to the run, one line per start, pause, transfer or reset.
    log: Vec<String>,
    /// The journals of the runs a reset closed, kept readable.
    earlier: Vec<String>,
    /// This run's number: one more after each reset.
    runs: u32,
    /// The wall instant this run started at.
    started: u64,
    /// The simulated time a catch-up advances at once, adapted to what a slice costs.
    slice: Time,
    /// How far the run's clock stood behind the wall clock after the last catch-up.
    backlog: Time,
    /// Wall and run instants after each catch-up, the last [`SPEED_WINDOW_NS`] of them.
    pace: std::collections::VecDeque<(u64, Time)>,
    /// The run time of the reading the bench last showed.
    shown: Option<Time>,
    /// From each accepted input to its presented reading.
    pub(crate) latency: Latency,
}

impl Run {
    /// A run with nothing on its clock yet, paced by `wall`.
    pub(crate) fn new(wall: Wall) -> Run {
        let wiring: Shared = Arc::default();
        let mut authority = Authority::new("no circuit yet");
        let circuit = authority.add(
            Box::new(Circuit {
                wiring: wiring.clone(),
            }),
            "no circuit yet",
        );
        Run {
            authority,
            circuit,
            wiring,
            knobs: BTreeMap::new(),
            mounted: None,
            single_revision: true,
            wall,
            origin: None,
            paused: None,
            gestures: Vec::new(),
            open: None,
            log: Vec::new(),
            earlier: Vec::new(),
            runs: 1,
            started: 0,
            slice: SLICE,
            backlog: 0,
            pace: std::collections::VecDeque::new(),
            shown: None,
            latency: Latency::default(),
        }
    }

    /// The run's clock.
    pub(crate) fn now(&self) -> Time {
        self.authority.now()
    }

    /// The controls of the circuit on the clock.
    pub(crate) fn controls(&self) -> &[Control] {
        self.mounted.as_ref().map_or(&[], |m| m.controls.as_slice())
    }

    /// True only where the current run and the compiled bench agree.
    pub(super) fn current(&self, live: &Live) -> bool {
        self.paused.is_none() && self.mounted.as_ref()
            .is_some_and(|m| m.which == live.which && m.digest == live.model_digest())
    }

    pub(super) fn timed(&self) -> BTreeMap<String, Value> {
        wired(&self.wiring).accepted.clone()
    }

    /// Resolve the accepted journal to the active control names. Historical
    /// inputs to another topology cannot be imported onto the new controls.
    pub(super) fn inputs(&self, live: &Live) -> Result<Vec<(String, Accepted,Vec<Resistance>)>, String> {
        let current = self.mounted.as_ref().ok_or("No bench run")?;
        if !self.single_revision || self.paused.is_some() || current.which != live.which || current.digest != live.model_digest() {
            return Err("Reset the changed bench before keeping a replay".into());
        }
        if self.authority.pending().next().is_some() {
            return Err("Wait for the scheduled release before keeping this run".into());
        }
        let w=wired(&self.wiring);
        if w.updates.len()!=self.authority.journal().count(){
            return Err("The number of accepted control updates changed. Reset the run.".into());
        }
        self.authority.journal().zip(&w.updates).take(4097).map(|(a,b)| {
            let (name, _) = self.knobs.iter().find(|(_, (id, _))| *id == a.domain)
                .ok_or("Missing control identity")?;
            self.control(name)?;
            if b.name!=*name || b.setting!=a.value{
                return Err(format!("Mismatched control receipt at {} ns",a.stamp.time));
            }
            Ok((name.clone(), a.clone(),b.values.clone()))
        }).collect()
    }

    pub(super) fn last_batch(&self) -> Option<Vec<Resistance>> {
        wired(&self.wiring).updates.last().map(|u| u.values.clone())
    }

    pub(super) fn batches(&self) -> String {
        let wiring = wired(&self.wiring);
        let mut recent=std::collections::VecDeque::new();
        let mut n=0;
        for (a,u) in self.authority.journal().zip(&wiring.updates) {
            if u.values.is_empty(){continue;}
            n+=1;
            if recent.len()==12{recent.pop_front();}
            recent.push_back((a,u));
        }
        let mut lines=vec![format!("run {} · {n} simultaneous resistance update(s)", self.runs)];
        for (a,u) in recent {
            let resistors = resistance_text(&u.values);
            lines.push(format!("{} ns · µ{} · {} · {} · {resistors}",a.stamp.time,a.stamp.micro,a.source,u.name));
        }
        lines.join("\n")
    }

    pub(super) fn reach(&mut self, ns: u64) -> Result<(), String> {
        self.authority.advance_to(ns).map_err(|e| e.to_string())?;
        if self.authority.now() != ns {
            return Err("The replay did not reach the requested boundary".into());
        }
        Ok(())
    }

    pub(super) fn replay_event(&mut self, name: &str, value: Value, source: &str, occurrence: &str) -> Result<Accepted, String> {
        let c = self.control(name)?;
        if let (Some(turn), Value::Real(x)) = (&c.turn, value)
            && !(turn.min..=turn.max).contains(&x) {
            return Err(format!("{name} lies outside the declared range"));
        }
        self.deliver(name, value, source, occurrence)
    }

    /// Where control `name` stands in the experiment now.
    pub(crate) fn setting(&self, name: &str) -> Option<Value> {
        let control = self.controls().iter().find(|c| c.name == name)?;
        Some(wired(&self.wiring).accepted.get(name).copied().unwrap_or(control.rest))
    }

    /// The run goes from the wall clock's instant now and its own clock's: started (`fresh`),
    /// resumed or reset (`fresh`). The actual speed is measured afresh from there.
    fn go(&mut self, fresh: bool) {
        let wall = (self.wall)();
        self.origin = Some((wall, self.authority.now()));
        self.pace.clear();
        self.backlog = 0;
        if fresh {
            self.started = wall;
            self.slice = SLICE;
            self.shown = None;
        }
    }

    fn note(&mut self, line: String) -> String {
        self.log.push(line.clone());
        line
    }

    /// The run's clock brought up to the wall clock: while the run goes, one nanosecond of the
    /// run passes per nanosecond of the wall clock since it was started or resumed, and every
    /// input scheduled on the way is delivered at its stamp. Paused, it stands.
    ///
    /// It advances slice by slice and stops once it has spent [`BUDGET_NS`] of wall time; the rest
    /// is the backlog, taken up at the next call. Every slice runs every event and scheduled input
    /// up to its end, so a run that cannot keep up falls behind and never skips one.
    pub(crate) fn catch_up(&mut self) -> Result<(), String> {
        let Some((wall, at)) = self.origin else {
            self.backlog = 0;
            return Ok(());
        };
        let start = (self.wall)();
        let target = at.saturating_add(start.saturating_sub(wall));
        let mut last = start;
        while self.authority.now() < target {
            let next = self.authority.now().saturating_add(self.slice).min(target);
            if let Err(e) = self.authority.advance_to(next) {
                self.backlog = target.saturating_sub(self.authority.now());
                return Err(format!(
                    "the run stopped at {}: {e}",
                    seconds(self.authority.now())
                ));
            }
            let now = (self.wall)();
            let spent = now.saturating_sub(last);
            last = now;
            // A slice should cost a quarter of the budget at most: halve a dear one, double a
            // cheap one.
            if spent > BUDGET_NS / 4 {
                self.slice = (self.slice / 2).max(MIN_SLICE);
            } else if spent < BUDGET_NS / 16 {
                self.slice = self.slice.saturating_mul(2).min(MAX_SLICE);
            }
            if now.saturating_sub(start) >= BUDGET_NS {
                break;
            }
        }
        self.backlog = target.saturating_sub(self.authority.now());
        self.pace.push_back((last, self.authority.now()));
        while self
            .pace
            .front()
            .is_some_and(|&(w, _)| last.saturating_sub(w) > SPEED_WINDOW_NS)
            && self.pace.len() > 2
        {
            self.pace.pop_front();
        }
        Ok(())
    }

    /// The run's clock behind the wall clock after the last catch-up, ns.
    #[cfg(test)]
    pub(crate) fn backlog(&self) -> Time {
        self.backlog
    }

    /// The bench showed a reading of the run as it stands now.
    pub(crate) fn shown(&mut self) {
        self.shown = (self.mounted.is_some()).then(|| self.authority.now());
    }

    /// Record the state represented by the meter's text. The presentation
    /// callback runs later and must not sample a more recent solver state.
    pub(super) fn meter_written(&mut self, volts: f64) -> Option<u64> {
        use crate::driver::ailuros_project::workload::meter;
        self.shown();
        let accepted = self.latency.pending()?;
        let written = (self.wall)();
        meter::solved(accepted, || {
            let simulation_ns = self.now();
            let wiring = wired(&self.wiring);
            meter::Answer {
                volts,
                simulation_ns,
                steps: wiring.steps,
                control_solves: wiring.control_solves,
                backlog_ns: self.backlog,
                due_ns: self.shown_due(),
            }
        });
        self.latency.drawn(written)
    }

    fn shown_due(&self) -> Option<Time> {
        let (wall, at) = self.origin?;
        self.paused.is_none().then_some(wall.saturating_add(self.shown?.saturating_sub(at)))
    }

    /// Simulated seconds per wall second over the last [`SPEED_WINDOW_NS`], when measured.
    fn speed(&self) -> Option<f64> {
        let (&(w0, t0), &(w1, t1)) = (self.pace.front()?, self.pace.back()?);
        (w1 > w0).then(|| t1.saturating_sub(t0) as f64 / (w1 - w0) as f64)
    }

    /// Wall time, simulation time, solver steps and the age of the reading shown, apart; and
    /// while the run cannot keep up, its actual speed and backlog.
    pub(crate) fn timing(&mut self) -> String {
        if self.mounted.is_none() {
            return "no circuit on the clock yet".to_owned();
        }
        let wall = (self.wall)();
        let (steps, solves) = {
            let wiring = wired(&self.wiring);
            (wiring.steps, wiring.control_solves)
        };
        let age = match (self.shown_due(), &self.paused) {
            (_, Some(_)) => "paused: the reading shown is the clock's, which stands".to_owned(),
            (Some(due), None) => format!("reading shown {} old", ms(wall.saturating_sub(due))),
            _ => "no reading shown yet".to_owned(),
        };
        let state = if self.paused.is_some() || self.origin.is_none() {
            String::new()
        } else if self.backlog > OVERLOAD_NS {
            format!(
                " · overloaded: running at {} real time, {} behind; every electrical event is still solved, in order",
                self.speed()
                    .map_or_else(|| "an unmeasured fraction of".to_owned(), |v| format!("{v:.2}×")),
                seconds(self.backlog)
            )
        } else {
            " · keeping up with the wall clock".to_owned()
        };
        format!(
            "wall {} · simulation {} · {steps} solver step(s) · {age} · {solves} control solve(s){state}",
            seconds(wall.saturating_sub(self.started)),
            seconds(self.authority.now())
        )
    }

    /// The wall-clock delay until the next input the run has scheduled, while it runs; soon when
    /// it has a backlog to take up.
    pub(crate) fn next_wake(&mut self) -> Option<u64> {
        let (wall, at) = self.origin?;
        if self.backlog > 0 {
            return Some(BACKLOG_WAKE_NS);
        }
        let due = self.authority.pending().next().map(|(stamp, _)| stamp.time)?;
        let now = at.saturating_add((self.wall)().saturating_sub(wall));
        Some(due.saturating_sub(now))
    }

    /// Put `live`'s groups and controls on the clock at its instant, and deliver again each
    /// setting the experiment keeps whose part the design left at the same value. Returns one
    /// line per kept or ended setting.
    fn mount(&mut self, live: &Live) -> Vec<String> {
        let now = self.authority.now();
        let groups = live.solves().to_vec();
        let local = groups.first().map_or(0, |g| Stepping::now(&*held(g)));
        let accepted;
        {
            let mut wiring = wired(&self.wiring);
            wiring.groups = groups.clone();
            accepted = std::mem::take(&mut wiring.accepted);
            wiring.routes = live
                .controls
                .iter()
                .map(|c| {
                    let route = match &c.turn {
                        Some(turn) => Route::Model(turn.clone()),
                        None => Route::Port(c.group, c.port),
                    };
                    (c.name.clone(), route)
                })
                .collect();
            wiring.base = now.saturating_sub(local);
            wiring.now = now;
        }
        for control in &live.controls {
            if let Some((_, known)) = self.knobs.get_mut(&control.name)
                && known.ty() == control.ty()
            {
                *known = control.clone();
                continue;
            }
            let knob = Knob {
                name: control.name.clone(),
                ports: [Port::input(&control.name, control.ty())],
                wiring: self.wiring.clone(),
                now,
            };
            let id = self
                .authority
                .add(Box::new(knob), &format!("control {}", control.name));
            self.knobs
                .insert(control.name.clone(), (id, control.clone()));
        }
        let digest = live.model_digest();
        let mut said = Vec::new();
        if let Err(e) = self.authority.changed_model(self.circuit, &digest) {
            said.push(format!("the clock kept its model digest: {e}"));
        }
        let previous = self.mounted.take();
        if let Some(m) = &previous
            && m.digest != digest
            && (now != 0 || self.authority.journal().next().is_some())
        {
            self.single_revision = false;
        }
        self.mounted = Some(Mounted {
            which: live.which,
            groups,
            load: live.load(),
            controls: live.controls.clone(),
            shape: live.shape(),
            storage: live.storage(),
            digest,
        });
        let mut kept = Vec::new();
        for (name, value) in accepted {
            let old = previous.as_ref().and_then(|m| m.controls.iter().find(|c| c.name == name));
            match live.controls.iter().find(|c| c.name == name) {
                Some(c) if old.is_some_and(|old| c.retains(old)) => {
                    // A setting at rest is still a stimulus. The next model
                    // expansion needs all held controls, even a pressed one
                    // whose release is waiting on the clock.
                    kept.push((c, value));
                }
                Some(c) => said.push(format!(
                    "{name} rests at {}, as the design now states", c.said(c.rest)
                )),
                None => said.push(format!("{name} is gone from the circuit and its setting ends")),
            }
        }
        {
            let mut w = wired(&self.wiring);
            w.accepted.extend(kept.iter().filter(|(c, _)| c.turn.is_some())
                .map(|(c, value)| (c.name.clone(), *value)));
        }
        for (c, value) in kept {
            let name = &c.name;
            let occurrence = format!("{name} · kept across the revision");
            match self.deliver(name, value, KEPT, &occurrence) {
                Ok(_) => said.push(format!("{name} kept at {}", c.said(value))),
                Err(why) => {
                    wired(&self.wiring).accepted.remove(name);
                    said.push(format!("{name} could not be kept · {why}"));
                }
            }
        }
        said
    }

    /// The circuit just compiled, `carried` when its groups took the stored state of the ones
    /// solving before. The first one starts the run. Another implementation (`As drawn`, `As
    /// wired`, `As routed`) is another circuit, not an edit: it starts a fresh run of its own.
    /// One of the same [`Shape`], carried, is a change of values: the run goes on with it. Any
    /// other pauses the run on a structural edit with its preview; while paused the preview
    /// follows each new compilation.
    pub(crate) fn follow(&mut self, live: &Live, carried: bool) -> String {
        let Some(mounted) = &self.mounted else {
            self.mount(live);
            self.go(true);
            let line = format!(
                "run {} started at {} · {} control(s) on the clock",
                self.runs,
                seconds(self.authority.now()),
                live.controls.len()
            );
            return self.note(line);
        };
        if mounted.which != live.which {
            return self.reset(live);
        }
        let mut preview = preview(mounted, live);
        let same = mounted.shape == live.shape();
        let release = self.check_releases(live);
        if let Err(why) = &release {
            preview.pop();
            preview.push(why.clone());
        }
        if let Some(paused) = self.paused.as_mut() {
            *paused = preview;
            let line = format!(
                "still paused at {} · {}",
                seconds(self.authority.now()),
                paused.join(" · ")
            );
            return self.note(line);
        }
        if same && carried && release.is_ok() {
            let unchanged = mounted.digest == live.model_digest();
            let kept = self.mount(live);
            let line = if unchanged {
                format!(
                    "the run goes on at {} · the circuit's model is unchanged",
                    seconds(self.authority.now())
                )
            } else {
                format!(
                    "the run goes on at {} · values changed and the stored state carried{}",
                    seconds(self.authority.now()),
                    if kept.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", kept.join(" · "))
                    }
                )
            };
            return self.note(line);
        }
        if same && !carried {
            preview.insert(
                0,
                "the stored state could not be carried into this compilation".to_owned(),
            );
        }
        self.origin = None;
        self.end();
        let line = format!(
            "paused on a structural edit at {} · {}",
            seconds(self.authority.now()),
            preview.join(" · ")
        );
        self.paused = Some(preview);
        self.note(line)
    }

    /// The edited circuit does not compile: a run on the clock pauses until it does.
    pub(crate) fn unsolvable(&mut self, why: &str) -> String {
        if self.mounted.is_none() {
            return format!("no circuit on the clock: {why}");
        }
        if self.paused.is_none() {
            self.origin = None;
            self.end();
        }
        self.paused = Some(vec![
            format!("the edited circuit cannot be solved: {why}"),
            "neither a transfer nor a reset until it can".to_owned(),
        ]);
        let line = format!(
            "paused at {} · the edited circuit cannot be solved: {why}",
            seconds(self.authority.now())
        );
        self.note(line)
    }

    /// Resume a paused run by carrying the clock's own groups into `live`'s topology. Valid only
    /// where every solver group keeps its nets: its time, capacitor voltages and inductor currents
    /// go on in the new topology, and the experiment's settings are delivered again. Anything else
    /// is refused, and only a reset resumes.
    pub(crate) fn transfer(&mut self, live: &mut Live) -> Result<String, String> {
        if let Some(preview) = &self.paused
            && preview.iter().any(|l| l.starts_with("the edited circuit cannot"))
        {
            return Err(format!("No state transfer: {}", preview.join(" · ")));
        }
        if self.paused.is_none() {
            return Err(
                "The run is not paused: there is no structural edit to transfer state across."
                    .to_owned(),
            );
        }
        self.check_releases(live)?;
        let mounted = self.mounted.as_ref().ok_or("no circuit is on the clock")?;
        if mounted.storage != live.storage() {
            return Err("No valid state transfer. A capacitor or inductor changed identity or terminals. Use Reset bench run.".into());
        }
        let (which, groups, load) = (mounted.which, mounted.groups.clone(), mounted.load);
        let (removed, inserted) = match live.carry_from(which, &groups, load) {
            Rewired::InPlace {
                removed, inserted, ..
            } => (removed, inserted),
            Rewired::Recompiled => {
                return Err(format!(
                    "No valid state transfer: {} cannot take the state of the {which} circuit on \
                     the clock, because a wire joined or separated solver groups, a net appeared \
                     or went, or another implementation runs. Reset bench run starts the new \
                     topology from its initial state.",
                    live.which
                ));
            }
        };
        self.authority.changed_assembly(&digest_of(&live.shape()));
        let kept = self.mount(live);
        self.paused = None;
        self.go(false);
        let line = format!(
            "state transferred at {} · {removed} element(s) out and {inserted} in, through the \
             clock's own groups · resumed{}",
            seconds(self.authority.now()),
            if kept.is_empty() {
                String::new()
            } else {
                format!(" · {}", kept.join(" · "))
            }
        );
        Ok(self.note(line))
    }

    /// An explicit reset, or another implementation chosen: a fresh run of `live`, which must be
    /// freshly compiled, from its initial state at 0 s, with every control where the design rests
    /// it. The run it closes keeps its journal, readable below this one's.
    pub(crate) fn reset(&mut self, live: &Live) -> String {
        let closed: Vec<String> = {
            let wiring = wired(&self.wiring);
            self.authority.journal().enumerate().map(|(i, a)| {
                let mut text = format!("run {} · {}", self.runs, self.line(a));
                if let Some(batch) = wiring.updates.get(i).filter(|u| !u.values.is_empty()) {
                    text.push_str(" · ");
                    text.push_str(&resistance_text(&batch.values));
                }
                text
            }).collect()
        };
        let count = closed.len();
        self.earlier.extend(closed);
        let assembly = digest_of(&live.shape());
        self.wiring = Arc::default();
        self.authority = Authority::new(&assembly);
        self.circuit = self.authority.add(
            Box::new(Circuit {
                wiring: self.wiring.clone(),
            }),
            &live.model_digest(),
        );
        self.knobs.clear();
        self.single_revision = true;
        self.gestures.clear();
        self.open = None;
        self.mounted = None;
        self.paused = None;
        self.runs += 1;
        self.mount(live);
        self.go(true);
        let line = format!(
            "reset · run {} starts the {} circuit from its initial state at 0 s, every control \
             at its design value · run {} closed with {count} accepted input(s), kept below",
            self.runs,
            live.which,
            self.runs - 1
        );
        self.note(line)
    }

    /// Control `name` of the circuit on the clock, when the run takes inputs.
    pub(super) fn control(&self, name: &str) -> Result<&Control, String> {
        if let Some(preview) = &self.paused {
            return Err(format!(
                "The run is paused on a structural edit; no control is accepted until Transfer \
                 state or Reset bench run resumes it · {}",
                preview.join(" · ")
            ));
        }
        let mounted = self
            .mounted
            .as_ref()
            .ok_or("No circuit is on the clock: open a project whose circuit compiles.")?;
        mounted
            .controls
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                format!(
                    "{name} is not a control of the circuit on the clock; it has {}",
                    mounted
                        .controls
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    /// Stamp `value` for control `name` at the run's instant and deliver it now.
    fn deliver(
        &mut self,
        name: &str,
        value: Value,
        source: &str,
        occurrence: &str,
    ) -> Result<Accepted, String> {
        let &(domain, _) = self
            .knobs
            .get(name)
            .ok_or_else(|| format!("{name} is no control of this run"))?;
        // Applying the input can solve the entire circuit synchronously. Start
        // here so that cost reaches the meter, but never count a refused input.
        let accepted_at = (source != KEPT).then(|| (self.wall)());
        let source = self.authority.source(source);
        let accepted = self
            .authority
            .apply(source, domain, 0, value, occurrence)
            .map_err(|e| format!("{name}: {e}"))?;
        if let Some(at) = accepted_at {
            self.latency.accepted(at);
        }
        Ok(accepted)
    }

    /// Set control `name` to `value` from `source` on the run's clock, at the instant the wall
    /// clock has brought it to. A value the element cannot take is refused at its stamp and
    /// leaves the circuit as it was. Inside a gesture on this control the sample is recorded in
    /// it.
    pub(crate) fn apply(
        &mut self,
        name: &str,
        value: Value,
        source: &str,
    ) -> Result<Accepted, String> {
        let control = self.control(name)?.clone();
        if let (Some(turn), Value::Real(v)) = (&control.turn, value)
            && !(turn.min..=turn.max).contains(&v)
        {
            return Err(format!(
                "{name} takes {}–{} as its model admits; {} is outside it",
                control.said(Value::Real(turn.min)),
                control.said(Value::Real(turn.max)),
                control.said(value)
            ));
        }
        self.catch_up()?;
        if let Some(&(domain, _)) = self.knobs.get(name)
            && let Some((stamp, _)) = self.authority.pending().find(|(_, s)| s.domain == domain)
        {
            return Err(format!(
                "{name} is held by a momentary press until {}; it takes another input once it \
                 is released",
                seconds(stamp.time)
            ));
        }
        self.allow_while_held(&control, value, None)?;
        let occurrence = match &self.open {
            Some(g) if g.control == name => format!("{name} · gesture {}", g.number),
            _ => name.to_owned(),
        };
        let accepted = self.deliver(name, value, source, &occurrence)?;
        if let Some(gesture) = self.open.as_mut().filter(|g| g.control == name) {
            gesture.samples.push(accepted.clone());
        }
        Ok(accepted)
    }

    /// A pointer pressed on control `name`: a gesture begins, and every sample applied to it
    /// until [`Run::end`] is recorded in it.
    pub(crate) fn begin(&mut self, name: &str) {
        self.end();
        let number = u32::try_from(self.gestures.len() + 1).unwrap_or(u32::MAX);
        self.open = Some(Gesture {
            number,
            control: name.to_owned(),
            owner: self.control(name).ok().map(|c| c.owner.clone()),
            samples: Vec::new(),
            adopted: false,
        });
    }

    pub(super) fn gesture_id(&self)->Option<u32>{
        self.open.as_ref().map(|g|g.number)
    }

    /// The pointer released: the gesture is closed and kept with its samples.
    pub(crate) fn end(&mut self) -> Option<&Gesture> {
        let gesture = self.open.take()?;
        self.gestures.push(gesture);
        self.gestures.last()
    }

    /// The design change the last gesture offers: the part, its control, the gesture's final
    /// value and the gesture's number. Refused for a gesture already adopted, a control of the
    /// experiment's own (the simulated supply), a switch, or a control no longer on the clock.
    pub(crate) fn adoptable(&self) -> Result<(String, Control, Value, u32), String> {
        let gesture = self
            .gestures
            .iter()
            .rev()
            .find(|g| !g.samples.is_empty())
            .ok_or("No pointer gesture has applied a setting yet: drag Bench control first.")?;
        if gesture.adopted {
            return Err(format!(
                "Gesture {} is already one design change; Undo reverts it.",
                gesture.number
            ));
        }
        let value = gesture
            .samples
            .last()
            .map(|a| a.value)
            .ok_or("the gesture applied nothing")?;
        let control = self.control(&gesture.control)?;
        if gesture.owner.as_ref() != Some(&control.owner) {
            return Err(format!("The placement of {} changed since this gesture.", gesture.control));
        }
        let part = control.part.clone().ok_or_else(|| {
            format!(
                "{} is the experiment's own, not the design's: its setting stays in the \
                 experiment",
                control.name
            )
        })?;
        if control.turn.is_some() {
            return Err(format!(
                "{} is a control of {part}'s behavior model, not a value of the sheet: its \
                 setting stays in the experiment",
                control.name
            ));
        }
        if control.setting == Setting::Closed {
            return Err(format!(
                "{} is pressed or toggled, not adopted from a gesture",
                control.name
            ));
        }
        Ok((part, control.clone(), value, gesture.number))
    }

    /// Gesture `number`'s final setting is now one design change.
    pub(crate) fn adopted(&mut self, number: u32) {
        if let Some(gesture) = self.gestures.iter_mut().find(|g| g.number == number) {
            gesture.adopted = true;
        }
    }

    /// A momentary press of control `name`: `pressed` (a switch's other state when `None`) now,
    /// and the control's setting before the press again `hold` nanoseconds later on the run's
    /// clock. Both are inputs of the experiment, journalled with their stamps; neither changes
    /// the setting the experiment holds, and no gesture records them, so none is ever adopted
    /// into the design. Returns the press and the release's stamp.
    pub(crate) fn momentary(
        &mut self,
        name: &str,
        pressed: Option<Value>,
        hold: Time,
    ) -> Result<(Accepted, Stamp), String> {
        let control = self.control(name)?.clone();
        if hold == 0 {
            return Err(
                "A momentary press lasts a while: give it a duration above zero, such as 100 ms."
                    .to_owned(),
            );
        }
        let &(domain, _) = self
            .knobs
            .get(name)
            .ok_or_else(|| format!("{name} is no control of this run"))?;
        self.catch_up()?;
        if let Some((stamp, _)) = self.authority.pending().find(|(_, s)| s.domain == domain) {
            return Err(format!(
                "{name} is already held by a momentary press until {}",
                seconds(stamp.time)
            ));
        }
        let before = self.setting(name).unwrap_or(control.rest);
        let pressed = match (pressed, before) {
            (Some(value), _) => value,
            (None, Value::Bool(closed)) => Value::Bool(!closed),
            (None, _) => {
                return Err(format!(
                    "{name} takes a value: type the setting it is held at while pressed"
                ));
            }
        };
        if pressed == before {
            return Err(format!(
                "{name} already stands at {}; pressing it to the same value changes nothing",
                control.said(pressed)
            ));
        }
        let due = self.now().checked_add(hold).ok_or("The release is outside the bench clock.")?;
        self.allow_while_held(&control, pressed, Some((due, before)))?;
        let press = self.deliver(name, pressed, MOMENTARY, &format!("{name} · momentary press"))?;
        let source = self.authority.source(MOMENTARY);
        let release = self.authority.schedule(
            due,
            source,
            domain,
            0,
            before,
            &format!("{name} · momentary release"),
        );
        match release {
            Ok(stamp) => Ok((press, stamp)),
            Err(e) => {
                // Never left pressed: what was pressed is released now.
                let _ = self.deliver(
                    name,
                    before,
                    MOMENTARY,
                    &format!("{name} · momentary release"),
                );
                Err(format!("{name}: the release could not be scheduled: {e}"))
            }
        }
    }

    /// One journal entry as the builder reads it: accepted time, microstep, source, occurrence
    /// and value with its unit.
    fn line(&self, a: &Accepted) -> String {
        let value = self
            .knobs
            .values()
            .find(|(domain, _)| *domain == a.domain)
            .map_or_else(|| a.value.to_string(), |(_, c)| c.said(a.value));
        format!(
            "{} · µ{} · {} · {} = {}",
            seconds(a.stamp.time),
            a.stamp.micro,
            a.source,
            a.occurrence,
            value
        )
    }

    /// The journal of this run, the latest `last` entries, then the inputs still scheduled and
    /// the runs a reset closed.
    pub(crate) fn journal(&self, last: usize) -> String {
        let lines: Vec<String> = self.authority.journal().map(|a| self.line(a)).collect();
        if lines.is_empty() && self.earlier.is_empty() {
            return format!("run {} · no input accepted yet", self.runs);
        }
        let skipped = lines.len().saturating_sub(last);
        let mut out = Vec::new();
        if skipped > 0 {
            out.push(format!("… {skipped} earlier input(s) of run {}", self.runs));
        }
        out.extend(lines.into_iter().skip(skipped));
        for (stamp, scheduled) in self.authority.pending() {
            out.push(format!(
                "scheduled · {} · µ{} · {} = {}",
                seconds(stamp.time),
                stamp.micro,
                scheduled.occurrence,
                self.knobs
                    .values()
                    .find(|(domain, _)| *domain == scheduled.domain)
                    .map_or_else(|| scheduled.value.to_string(), |(_, c)| c.said(scheduled.value))
            ));
        }
        if !self.earlier.is_empty() {
            let shown = self.earlier.len().min(last);
            out.push(format!(
                "earlier runs · {} input(s), the last {shown}:",
                self.earlier.len()
            ));
            out.extend(self.earlier[self.earlier.len() - shown..].iter().cloned());
        }
        out.join("\n")
    }

    /// The last gesture with its samples, or none yet.
    pub(crate) fn gesture_line(&self) -> String {
        let Some(gesture) = self.open.as_ref().or(self.gestures.last()) else {
            return "no gesture yet".to_owned();
        };
        let control = self.knobs.get(&gesture.control).map(|(_, c)| c);
        let say = |v: Value| control.map_or_else(|| v.to_string(), |c| c.said(v));
        let samples: Vec<String> = gesture
            .samples
            .iter()
            .map(|a| {
                format!(
                    "{} µ{} {}",
                    seconds(a.stamp.time),
                    a.stamp.micro,
                    say(a.value)
                )
            })
            .collect();
        format!(
            "gesture {} · {} · {} · {} sample(s) applied{}{}",
            gesture.number,
            gesture.control,
            if self.open.is_some() {
                "held"
            } else {
                "released"
            },
            samples.len(),
            if samples.is_empty() {
                String::new()
            } else {
                format!(": {}", samples.join(", "))
            },
            match (gesture.adopted, gesture.samples.last()) {
                (true, _) => " · adopted as one design change".to_owned(),
                (false, Some(a)) => format!(
                    " · final {} stays in the experiment unless Adopt setting makes it a design \
                     change",
                    say(a.value)
                ),
                (false, None) => String::new(),
            }
        )
    }

    /// Where the run stands, in one line.
    pub(crate) fn status(&self) -> String {
        let now = seconds(self.authority.now());
        let last = self
            .log
            .last()
            .map_or_else(String::new, |l| format!(" · last: {l}"));
        match (&self.mounted, &self.paused) {
            (None, _) => "no circuit on the clock yet".to_owned(),
            (Some(_), Some(preview)) => format!(
                "paused on a structural edit at {now} · {} · resume with Transfer state or \
                 Reset bench run",
                preview.join(" · ")
            ),
            (Some(m), None) => format!(
                "running · run {} at {now} · {} accepted input(s) · {} scheduled · controls: \
                 {}{last}",
                self.runs,
                self.authority.journal().count(),
                self.authority.pending().count(),
                m.controls
                    .iter()
                    .map(|c| format!(
                        "{} {}",
                        c.name,
                        c.said(self.setting(&c.name).unwrap_or(c.rest))
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// The digest a topology is known by on the clock.
fn digest_of(shape: &Shape) -> String {
    sha256_hex(format!("{shape:?}").as_bytes())
}

/// The changed topology, element by element: each part gone, new or reconnected against the
/// circuit on the clock, said by its terminals, then whether its state can be transferred.
fn preview(before: &Mounted, live: &Live) -> Vec<String> {
    let after = live.shape();
    let ends = |side: &[String]| {
        if side.is_empty() {
            "no terminal".to_owned()
        } else {
            side.join(", ")
        }
    };
    let names: BTreeSet<&String> = before.shape.iter().chain(after.iter()).map(|e| &e.0).collect();
    let mut lines = Vec::new();
    for name in names {
        let was: Vec<_> = before
            .shape
            .iter()
            .filter(|e| &e.0 == name && !after.contains(*e))
            .collect();
        let now: Vec<_> = after
            .iter()
            .filter(|e| &e.0 == name && !before.shape.contains(*e))
            .collect();
        let say = |e: &(String, String, Vec<String>, Vec<String>)| {
            format!("{} from {} to {}", e.1, ends(&e.2), ends(&e.3))
        };
        match (was.as_slice(), now.as_slice()) {
            ([], []) => {}
            ([], new) => lines.extend(new.iter().map(|e| format!("{name} is new: {}", say(e)))),
            (gone, []) => {
                lines.extend(gone.iter().map(|e| format!("{name} is gone: was {}", say(e))))
            }
            (gone, new) => lines.push(format!(
                "{name} reconnected: {} · was {}",
                new.iter().map(|e| say(e)).collect::<Vec<_>>().join("; "),
                gone.iter().map(|e| say(e)).collect::<Vec<_>>().join("; ")
            )),
        }
    }
    if lines.is_empty() {
        lines.push("the topology is again the one on the clock".to_owned());
    }
    lines.push(
        if before.storage != live.storage() {
            "Transfer state is not valid. A capacitor or inductor changed identity or terminals. Use Reset bench run."
        } else if before.which == live.which && same_nets(&before.groups, live.solves()) {
            "Transfer state is valid: every solver group keeps its nets, so its time and stored \
             state carry over"
        } else {
            "Transfer state is not valid: a wire joined or separated solver groups, a net \
             appeared or went, or another implementation runs; only Reset bench run resumes"
        }
        .to_owned(),
    );
    lines
}

#[cfg(test)]
mod burst;

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use lince_ailuros_project::session::Session;

    use super::super::super::selected::{part_value_edit, typed_part_value};
    use super::super::live::tests::{apply as edit, divider, rewire, sense, values};
    use super::*;

    const MS: u64 = 1_000_000;

    fn close(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() < 1e-9, "{what}: {got} ≠ {want}");
    }

    fn reading(live: &Live) -> f64 {
        live.meter().expect("a meter").expect("it reads")
    }

    /// Workbench, "Schedule controls on the common simulation clock. Log accepted time,
    /// microstep, source, occurrence and value. For each pointer gesture record the applied
    /// samples and keep one undoable design change if the builder chooses to adopt the final
    /// setting. Keep a momentary input in the experiment. Pause on structural edits, preview the
    /// changed topology and resume only with a valid state transfer or an explicit reset."
    ///
    /// The published divider on the bench As wired, an ideal meter on SENSE, a wall clock the test
    /// moves. Every reading is the divider rule worked by hand, SENSE = V × R2 / (R1 + R2), never
    /// the solver's own number: 5 × 1k/2k = 2.5 V; R2 at 2 kΩ, 5 × 2/3 V; the supply at 3 V, 2 V;
    /// held at 0 V, 0 V; R2 back at 1 kΩ, 1.5 V. R1 moved onto RET leaves SENSE on R2 alone, 0 V,
    /// and draws 3 V / 1 kΩ = 3 mA; with W2 gone R2 hangs and SENSE follows VIN.
    #[test]
    fn bench_controls_run_on_the_common_clock_and_pause_on_structural_edits() {
        let mut session = divider();
        let wall = Rc::new(Cell::new(0u64));
        let clock = wall.clone();
        let mut run = Run::new(Box::new(move || clock.get()));
        let mut live = Live::build(&session, Which::AsWired, &values()).expect("it compiles");
        let observed = sense(&live, &session);
        live.observe(observed.clone(), None).expect("ideal");
        assert!(run.follow(&live, false).starts_with("run 1 started at 0.000000000 s"));
        close(reading(&live), 2.5, "5 × 1k / 2k");
        let names: Vec<&str> = run.controls().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, [SUPPLY_SETPOINT, "R1 resistance", "R2 resistance"]);

        // A pointer gesture on R2: three samples, each stamped where the wall clock brought the
        // run's clock.
        run.begin("R2 resistance");
        for (at, ohms) in [(1, 1200.), (2, 1500.), (3, 2000.)] {
            wall.set(at * MS);
            run.apply("R2 resistance", Value::Real(ohms), POINTER)
                .expect("a positive resistance");
        }
        let gesture = run.end().expect("the release closes it").clone();
        assert_eq!(gesture.number, 1);
        assert_eq!(gesture.samples.len(), 3, "every applied sample is recorded");
        for (sample, at) in gesture.samples.iter().zip([MS, 2 * MS, 3 * MS]) {
            assert_eq!(sample.stamp.time, at);
            assert_eq!(sample.stamp.micro, 0);
            assert_eq!(sample.source, POINTER);
            assert_eq!(sample.occurrence, "R2 resistance · gesture 1");
        }
        close(reading(&live), 5. * 2000. / 3000., "R2 at 2 kΩ");
        assert_eq!(wired(&run.wiring).control_solves, 3);
        let journal = run.journal(16);
        assert!(
            journal.contains(
                "0.003000000 s · µ0 · pointer · R2 resistance · gesture 1 = 2000 Ω"
            ),
            "{journal}"
        );

        // A value the element cannot take is refused at its stamp; the circuit stays as it was.
        wall.set(4 * MS);
        assert!(run.apply("R2 resistance", Value::Real(-5.), TYPED).is_err());
        assert_eq!(wired(&run.wiring).control_solves, 3);
        close(reading(&live), 5. * 2000. / 3000., "the refused value changed nothing");

        // The supply's setpoint, typed: a gesture of one sample.
        wall.set(5 * MS);
        run.begin(SUPPLY_SETPOINT);
        run.apply(SUPPLY_SETPOINT, Value::Real(3.), TYPED)
            .expect("volts");
        run.end();
        close(reading(&live), 3. * 2000. / 3000., "3 V across 1 kΩ and 2 kΩ");

        // A momentary press holds the supply at 0 V for 1 ms; its release lands on the clock.
        wall.set(6 * MS);
        let (press, release) = run
            .momentary(SUPPLY_SETPOINT, Some(Value::Real(0.)), MS)
            .expect("pressed");
        assert_eq!((press.stamp.time, release.time), (6 * MS, 7 * MS));
        close(reading(&live), 0., "held at 0 V");
        let held = run
            .apply(SUPPLY_SETPOINT, Value::Real(4.), TYPED)
            .expect_err("held until released");
        assert!(held.contains("momentary press"), "{held}");
        wall.set(8 * MS);
        run.catch_up().expect("the release lands");
        close(reading(&live), 2., "released to 3 V");
        assert_eq!(
            run.setting(SUPPLY_SETPOINT),
            Some(Value::Real(3.)),
            "a momentary input leaves the experiment's setting as it was"
        );
        let journal = run.journal(16);
        assert!(
            journal.contains(
                "0.007000000 s · µ0 · momentary press · Supply setpoint · momentary release = 3 V"
            ),
            "{journal}"
        );
        // The supply is the experiment's own: its gesture is never a design change.
        let refused = run.adoptable().expect_err("the supply is the experiment's");
        assert!(refused.contains("experiment's own"), "{refused}");

        // Another gesture on R2, adopted: one sheet edit, which one Undo reverts.
        run.begin("R2 resistance");
        for (at, ohms) in [(9, 1500.), (10, 2000.)] {
            wall.set(at * MS);
            run.apply("R2 resistance", Value::Real(ohms), POINTER)
                .expect("a resistance");
        }
        run.end();
        let (part, control, value, number) = run.adoptable().expect("R2's gesture");
        assert_eq!((part.as_str(), value, number), ("R2", Value::Real(2000.), 3));
        let text = format!("2000 {}", control.unit());
        let (_, _, written) = typed_part_value(&session, &part, &text).expect("R2 states it");
        let generation = session.generation().0;
        let change = part_value_edit(&session, &part, &written).expect("an edit");
        edit(&mut session, change);
        run.adopted(number);
        assert_eq!(session.generation().0, generation + 1, "one design change");
        let refused = run.adoptable().expect_err("adopted once");
        assert!(refused.contains("already one design change"), "{refused}");

        let follow = |run: &mut Run, live: &mut Live, session: &Session| {
            let mut next = Live::build(session, Which::AsWired, &values()).expect("it compiles");
            let carried = matches!(next.carry(live), Rewired::InPlace { .. });
            next.observe(observed.clone(), None).expect("ideal");
            *live = next;
            run.follow(live, carried)
        };
        wall.set(11 * MS);
        run.catch_up().expect("caught up");
        let said = follow(&mut run, &mut live, &session);
        assert!(said.starts_with("the run goes on"), "{said}");
        assert!(said.contains("Supply setpoint kept at 3 V"), "{said}");
        close(reading(&live), 3. * 2000. / 3000., "R2 at 2 kΩ in the design");
        session.undo().expect("Undo reverts the adopted setting");
        let said = follow(&mut run, &mut live, &session);
        assert!(said.starts_with("the run goes on"), "{said}");
        close(reading(&live), 3. * 1000. / 2000., "R2 back at 1 kΩ");

        // A structural edit: R1's second lead from SENSE's row to RET's. The run pauses, previews
        // it, and its clock stands still; no control is accepted.
        wall.set(12 * MS);
        run.catch_up().expect("caught up");
        let paused_at = run.now();
        rewire(&mut session, "R1,2,B6", "R1,2,B3");
        let said = follow(&mut run, &mut live, &session);
        assert!(said.starts_with("paused on a structural edit"), "{said}");
        assert!(said.contains("R1 reconnected"), "{said}");
        assert!(said.contains("Transfer state is valid"), "{said}");
        wall.set(20 * MS);
        run.catch_up().expect("paused");
        assert_eq!(run.now(), paused_at, "a paused clock stands still");
        let refused = run
            .apply(SUPPLY_SETPOINT, Value::Real(4.), TYPED)
            .expect_err("paused");
        assert!(refused.contains("paused on a structural edit"), "{refused}");

        // Every group kept its nets: the state transfers and the run resumes where it paused.
        // The preview meter must leave before the resumed meter is attached.
        live.observe(observed.clone(), Some(1000.)).unwrap();
        let said = run.transfer(&mut live).expect("a valid state transfer");
        assert_eq!(live.occurrences(live.load()), 0);
        assert!(said.contains("Supply setpoint kept at 3 V"), "{said}");
        live.observe(observed.clone(), None).expect("attached again");
        close(reading(&live), 0., "SENSE on R2 alone");
        close(
            live.supply_amps().expect("it reads"),
            -3e-3,
            "3 V across R1 alone",
        );
        assert_eq!(run.now(), paused_at, "resumed at the instant it paused");

        // R1 back and W2 gone: a net appears, so no state maps onto the new topology. Only a
        // reset resumes, from the initial state, every control at its design value.
        rewire(&mut session, "R1,2,B3", "R1,2,B6");
        rewire(&mut session, "W2,1,C3\nW2,2,C7\n", "");
        let said = follow(&mut run, &mut live, &session);
        assert!(said.contains("Transfer state is not valid"), "{said}");
        let refused = run.transfer(&mut live).expect_err("no state maps onto it");
        assert!(refused.starts_with("No valid state transfer"), "{refused}");
        live = Live::build(&session, Which::AsWired, &values()).expect("it compiles afresh");
        let said = run.reset(&live);
        assert!(said.starts_with("reset · run 2"), "{said}");
        live.observe(observed.clone(), None).expect("ideal");
        close(reading(&live), 5., "SENSE follows VIN through R1");
        close(live.supply_amps().expect("it reads"), 0., "R2 hangs");
        assert_eq!(run.now(), 0, "a fresh run starts at 0 s");
        assert_eq!(run.setting(SUPPLY_SETPOINT), Some(Value::Real(5.)));
        let journal = run.journal(64);
        assert!(
            journal.contains("earlier runs") && journal.contains("run 1 · 0.003000000 s · µ0"),
            "{journal}"
        );
        wall.set(21 * MS);
        let accepted = run
            .apply(SUPPLY_SETPOINT, Value::Real(2.), TYPED)
            .expect("the new run takes inputs");
        assert_eq!(accepted.stamp.time, MS, "1 ms of wall clock since the reset");
        close(reading(&live), 2., "SENSE follows VIN at 2 V");
    }

    /// Workbench, "Keep the UI responsive during costly solves … Record wall time, simulation
    /// time, solver steps and stale sample age separately. Under overload show the actual speed
    /// and backlog. Never skip electrical events to meet a display target."
    ///
    /// A wall clock that moves 3 ms each time it is read stands for slices that each cost 3 ms. A
    /// catch-up then stops after the read that passes its 8 ms budget, the slice halving after
    /// each dear one, and the rest is backlog: from 1 ms with a 2 ms slice, slices end at 3, 4 and
    /// 4.5 ms, read at 1.003, 1.006 and 1.009 s. The next ends at 4.75, 4.875 and 4.9375 ms, read
    /// at 1.015, 1.018 and 1.021 s: 0.4375 ms of run in 12 ms of wall, 0.04×, and 1.012 s −
    /// 4.9375 ms = 1.0070625 s behind. The momentary release stamped at 5.6 ms has not come, and
    /// the supply still reads as held; once the slices are cheap again it lands at its own stamp.
    #[test]
    fn a_costly_run_falls_behind_and_says_so_without_skipping_an_event() {
        let session = divider();
        let wall = Rc::new(Cell::new(0u64));
        let cost = Rc::new(Cell::new(0u64));
        let (clock, each) = (wall.clone(), cost.clone());
        let mut run = Run::new(Box::new(move || {
            let t = clock.get();
            clock.set(t + each.get());
            t
        }));
        let mut live = Live::build(&session, Which::AsWired, &values()).expect("it compiles");
        live.observe(sense(&live, &session), None).expect("ideal");
        run.follow(&live, false);

        // Held at 0 V from 1 ms for 4.6 ms: the release is stamped at 5.6 ms.
        wall.set(MS);
        let (press, release) = run
            .momentary(SUPPLY_SETPOINT, Some(Value::Real(0.)), 4_600_000)
            .expect("pressed");
        assert_eq!((press.stamp.time, release.time), (MS, 5_600_000));

        cost.set(3 * MS);
        wall.set(1_000 * MS);
        run.catch_up().expect("a slice at a time");
        assert_eq!(run.now(), 4_500_000, "three slices, then the budget is spent");
        assert_eq!(run.backlog(), 1_000_000_000 - 4_500_000);
        assert_eq!(run.next_wake(), Some(BACKLOG_WAKE_NS), "the backlog is taken up soon");
        run.catch_up().expect("three more slices");
        assert_eq!(run.now(), 4_937_500);
        assert_eq!(run.backlog(), 1_007_062_500);
        close(reading(&live), 0., "still held: the release has not come");
        let journal = run.journal(64);
        assert!(
            !journal.contains("0.005600000 s · µ0 · momentary press"),
            "not yet released: {journal}"
        );
        run.shown();
        let timing = run.timing();
        assert!(timing.starts_with("wall 1.024000000 s · simulation 0.004937500 s · "), "{timing}");
        assert!(timing.contains(" solver step(s) · reading shown 1019.062 ms old"), "{timing}");
        assert!(
            timing.ends_with(
                "overloaded: running at 0.04× real time, 1.007062500 s behind; every electrical \
                 event is still solved, in order"
            ),
            "{timing}"
        );

        // Cheap slices again: the run catches up through the release, at its own stamp.
        cost.set(0);
        run.catch_up().expect("caught up");
        assert_eq!(run.backlog(), 0);
        assert_eq!(run.now(), 1_027_000_000);
        let journal = run.journal(64);
        assert!(
            journal.contains(
                "0.005600000 s · µ0 · momentary press · Supply setpoint · momentary release = 5 V"
            ),
            "{journal}"
        );
        close(reading(&live), 2.5, "released to 5 V: 5 × 1k / 2k");
        assert!(run.timing().ends_with("keeping up with the wall clock"));
        assert_eq!(run.next_wake(), None, "nothing scheduled, nothing behind");
    }

    /// R2 of the divider linked (`Ailuros Model`) to a behavior model with a numeric control, as
    /// a part placed from the library carries one: `position` from 0.01 to 0.99, starting at 0.5,
    /// and two resistors of 1 kΩ × position through a private node, so R2 is 2 kΩ × position.
    fn link_trimmer(session: &mut Session) {
        let document = serde_json::json!({
            "schema": lince_mixed_signal::behavior::SCHEMA,
            "id": "trimmer-2000-ohm",
            "revision": "1",
            "interface": "trimmer/1",
            "evaluator": lince_mixed_signal::behavior::EVALUATORS[0],
            "ports": ["A", "B"],
            "private_nodes": ["tap"],
            "controls": {
                "position": {"unit": "1", "min": 0.01, "max": 0.99, "initial": 0.5}
            },
            "elements": [
                {"id": "near", "kind": "resistor", "pins": ["A", "tap"],
                 "ohms": ["mul", {"value": 1000, "unit": "ohm"}, "position"]},
                {"id": "far", "kind": "resistor", "pins": ["tap", "B"],
                 "ohms": ["mul", {"value": 1000, "unit": "ohm"}, "position"]}
            ],
            "analyses": ["dc", "transient"],
            "limits": {"taper": "linear", "temperature": "unmodeled"},
            "provenance": {"origin": "a test", "validation": "analytic only"},
        });
        link_model(session, document);
    }

    fn link_model(session: &mut Session, document: serde_json::Value) {
        use lince_ailuros_project::session::Edit;
        const SHEET: &str = "electronics/divider.kicad_sch";
        const R2: &str = r#"(property "Footprint" "Ailuros:R_Test" (at 101.6 57.15 0) (hide yes))"#;
        let model = serde_json::to_vec_pretty(&document).expect("writes");
        let digest = lince_ailuros_project::session::sha256_hex(&model);
        let sheet = String::from_utf8(session.bytes_of(SHEET).expect("the sheet").to_vec())
            .expect("text");
        assert_eq!(sheet.matches(R2).count(), 1, "R2's footprint property, once");
        let linked = sheet.replace(
            R2,
            &format!(
                "{R2}\n    (property \"Ailuros Model\" \"experiments/trimmer.json#1\" (at 101.6 \
                 57.15 0) (hide yes))\n    (property \"Ailuros Model Pins\" \"1=A,2=B\" (at \
                 101.6 57.15 0) (hide yes))\n    (property \"Ailuros Model Digest\" \"{digest}\" \
                 (at 101.6 57.15 0) (hide yes))"
            ),
        );
        edit(
            session,
            Edit::Batch(vec![
                Edit::Source {
                    path: "experiments/trimmer.json".to_owned(),
                    bytes: model,
                },
                Edit::Source {
                    path: SHEET.to_owned(),
                    bytes: linked.into_bytes(),
                },
            ]),
        );
    }

    #[test]
    fn sheet_value_study_and_timed_switch_are_independent() {
        use crate::driver::experiment::inputs::{Override, Profile};
        use lince_ailuros_project::session::Edit;
        let mut s = divider();
        let d = serde_json::json!({
            "schema": lince_mixed_signal::behavior::SCHEMA,
            "id":"gated","revision":"1","interface":"gated/1",
            "evaluator":lince_mixed_signal::behavior::EVALUATORS[0],
            "ports":["A","B"],"private_nodes":["tap"],
            "parameters":{"track":{"unit":"ohm","min":10,"max":10000,"field":"Value"}},
            "controls":{
                "position":{"unit":"1","min":0.1,"max":1,"initial":0.4},
                "enable":{"initial":true}
            },
            "elements":[
                {"id":"near","kind":"resistor","pins":["A","tap"],"ohms":["mul","track","position"]},
                {"id":"far","kind":"switch","pins":["tap","B"],"on_ohms":{"value":100,"unit":"ohm"},
                 "off_ohms":{"value":1000,"unit":"ohm"},"closed":"enable"}
            ],
            "analyses":["dc","transient"],"limits":{},"provenance":{"origin":"synthetic","validation":"analytic"}
        });
        link_model(&mut s,d);
        let mut preset=values();
        preset.insert("position".into(),0.5);
        let build=|s:&Session,name:&str|{
            let mut live=Live::with_study(s,Which::AsWired,&preset,name).unwrap();
            live.observe(sense(&live,s),None).unwrap();
            live
        };
        let nominal=build(&s,"");
        let ideal=|r:f64|5.*r/(1000.+r);
        close(reading(&nominal),ideal(500.),"1k sheet field at declared initial 0.4");
        let (at,b)=nominal.bindings().iter().next().unwrap();
        let mut p=Profile::load(&s,"measured",true).unwrap();
        p.settings.push(Override{at:at.clone(),digest:b.digest.clone(),name:"track".into(),
            unit:"ohm".into(),value:2000.,measured:Some("meter 3 · unit 1".into())});
        let path=Profile::path("measured").unwrap();
        edit(&mut s,Edit::Source{path:path.clone(),bytes:p.bytes().unwrap()});
        let live=build(&s,"measured");
        assert!(live.read.contains_key(&path));
        close(reading(&live),ideal(900.),"measured track");
        close(reading(&build(&s,"")),ideal(500.),"override is scoped");
        let wall=Rc::new(Cell::new(0));
        let now=wall.clone();
        let mut run=Run::new(Box::new(move||now.get()));
        run.follow(&live,false);
        let revision=||held(&live.solves()[0]).group().revision();
        let before=revision();
        wall.set(MS);
        run.apply("R2 position",Value::Real(0.25),TYPED).unwrap();
        assert_eq!(revision(),before+1);
        close(reading(&live),ideal(600.),"turn");
        wall.set(2*MS);
        run.apply("R2 enable",Value::Bool(false),TYPED).unwrap();
        close(reading(&live),ideal(1500.),"switch keeps position");
        wall.set(3*MS);
        run.apply("R2 position",Value::Real(0.5),TYPED).unwrap();
        close(reading(&live),ideal(2000.),"position keeps switch");
        assert!(run.apply("R2 position",Value::Real(1.5),TYPED).is_err());
        close(reading(&live),ideal(2000.),"refusal keeps both");
        let inputs=live.bindings()[at].line(&run.timed()).unwrap();
        assert!(inputs.contains("measured override from meter 3 · unit 1"));
        assert!(inputs.contains("enable = false · stimulus"));
        assert!(inputs.contains("position = 0.5 1 · stimulus"));
        p.settings[0].measured=Some(" ".into());
        assert!(p.bytes().is_err());
        p.settings[0].measured=None;
        p.settings[0].digest="0".repeat(64);
        assert!(p.confirm(live.bindings()).is_err());
    }

    #[test]
    fn a_bad_second_resistance_leaves_both_halves_and_receipts_unchanged() {
        let mut session = divider();
        link_trimmer(&mut session);
        let mut live = Live::build(&session, Which::AsWired, &values()).unwrap();
        live.observe(sense(&live, &session), None).unwrap();
        let mut run = Run::new(Box::new(|| 0));
        run.reset(&live);
        let name = "R2 position";
        let accepted = run.apply(name, Value::Real(0.75), POINTER).unwrap();
        let receipts = run.inputs(&live).unwrap();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].1.stamp, accepted.stamp);
        let ohms: BTreeMap<_,_> = receipts[0].2.iter()
            .map(|r| (r.element.as_str(), r.ohms)).collect();
        assert_eq!(ohms, BTreeMap::from([("far",750.),("near",750.)]));
        let state = || live.solves().iter().map(|g| held(g).group().fingerprint()).collect::<Vec<_>>();
        let before = (state(), run.batches(), run.setting(name));
        {
            let mut wiring = wired(&run.wiring);
            let Some(Route::Model(turn)) = wiring.routes.get_mut(name) else { panic!("no trimmer") };
            let expand = turn.expand.clone();
            let second = turn.ports[1].1;
            turn.expand = Expand(Arc::new(move |inputs| {
                let mut both = (expand.0)(inputs)?;
                both.iter_mut().find(|(id,_)| *id == second).unwrap().1 =
                    lince_network_solver::Model::Resistor { ohms: -1. };
                Ok(both)
            }));
        }
        assert!(run.apply(name, Value::Real(0.25), TYPED).is_err());
        assert_eq!(wired(&run.wiring).control_solves, 1, "refused batch");
        assert_eq!((state(), run.batches(), run.setting(name)), before);
        assert_eq!(run.inputs(&live).unwrap().len(), 1);
        close(reading(&live), 3., "retained 750 Ω + 750 Ω");
    }

    /// Workbench, "Schedule controls on the common simulation clock", for a control of a part's
    /// behavior model (the knob's position, Potentiometer): every element the model makes is set
    /// at the one stamp, out of range is refused, and it is never a sheet value to adopt.
    ///
    /// By hand, SENSE = 5 V × R2 / (1 kΩ + R2) with R2 = 2 kΩ × position: 0.5 gives 2.5 V; 0.25
    /// gives 500 Ω and 5/3 V; 0.75 gives 1500 Ω and 3 V; 0.99 gives 1980 Ω and 5 × 1980 / 2980 V.
    #[test]
    fn a_model_control_turns_every_element_it_makes_on_the_clock() {
        let mut session = divider();
        link_trimmer(&mut session);
        let wall = Rc::new(Cell::new(0u64));
        let clock = wall.clone();
        let mut run = Run::new(Box::new(move || clock.get()));
        let mut live = Live::build(&session, Which::AsWired, &values()).expect("it compiles");
        live.observe(sense(&live, &session), None).expect("ideal");
        run.follow(&live, false);
        close(reading(&live), 2.5, "position 0.5: R2 is 1 kΩ");
        let names: Vec<&str> = run.controls().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, [SUPPLY_SETPOINT, "R1 resistance", "R2 position"]);
        let knob = run.controls()[2].clone();
        assert_eq!((knob.rest, knob.unit()), (Value::Real(0.5), ""));
        assert_eq!(knob.turn.as_ref().map(|t| t.ports.len()), Some(2), "both halves");

        wall.set(MS);
        let accepted = run
            .apply("R2 position", Value::Real(0.25), TYPED)
            .expect("inside 0.01–0.99");
        assert_eq!(accepted.stamp.time, MS);
        close(reading(&live), 5. / 3., "R2 at 500 Ω");
        wall.set(2 * MS);
        run.apply("R2 position", Value::Real(0.75), TYPED)
            .expect("inside 0.01–0.99");
        close(reading(&live), 3., "R2 at 1500 Ω");
        assert_eq!(wired(&run.wiring).control_solves, 2, "one solve per turn, not per half");
        let journal = run.journal(16);
        assert!(
            journal.contains("0.001000000 s · µ0 · typed entry · R2 position = 0.25"),
            "{journal}"
        );
        let refused = run
            .apply("R2 position", Value::Real(1.), TYPED)
            .expect_err("1 is past the model's 0.99");
        assert!(refused.contains("outside"), "{refused}");
        close(reading(&live), 3., "the refused setting changed nothing");

        // A gesture on it stays in the experiment: the position is the model's control.
        wall.set(3 * MS);
        run.begin("R2 position");
        run.apply("R2 position", Value::Real(0.5), POINTER)
            .expect("inside");
        run.end();
        let refused = run.adoptable().expect_err("not a sheet value");
        assert!(refused.contains("behavior model"), "{refused}");

        // Held at 0.99 for 1 ms, released on the clock to 0.5.
        wall.set(4 * MS);
        run.momentary("R2 position", Some(Value::Real(0.99)), MS)
            .expect("pressed");
        close(reading(&live), 5. * 1980. / 2980., "R2 at 1980 Ω");
        wall.set(6 * MS);
        run.catch_up().expect("released");
        close(reading(&live), 2.5, "back at 0.5");
    }
}
