//! The experiment's controls, mountable in the Ailuros Project Castle.
//!
//! The names are the Castle's accessible-control contract: the buttons `As drawn`, `As wired`,
//! `As routed`, `Attach meter`, `Detach meter`, `Attach scope`, `Run simulation`, `Run`,
//! `Start run` and `Stop`; the inputs `Probe load` and `Component value`; the labels `Meter
//! reading`, `Supply current`, `Circuit findings`, `Circuit finding`, `Run status` and `Last valid
//! result`.
//!
//! **The bench solves the session's own circuit** ([`live`], Ailuros Workbench "Compile the
//! selected topology and part models into the native network groups"): the accepted sheet, the
//! bench's contacts As wired, the board As routed, and every selected part model, compiled by 13's
//! compiler into one `lince-network-instruments` bench per connected group. There is no fixture:
//! with no project bound, or a project that does not compile, the readings say why.
//!
//! **One bench per session, however many views.** [`Bench`] is the session's: the compiled
//! circuit, the one solve of each group, the run in flight and who owns it, all made once in the
//! root scope when the session opens. [`view`] only draws controls over it and labels that read
//! its committed samples, so opening another view of the session, or resizing one, adds no
//! solve, no circuit and no load, and closing a view cancels nothing: a run belongs to the
//! session, and the view that started it is its owner until the Castle hands it on (the owner
//! cell [`Bench::new`] is given is the session's own).
//!
//! The rules the bench keeps, each visible in the code below:
//!
//! - **One solve per question.** The circuit is compiled again only when the topology, the
//!   session's draft generation or the bench's typed values change; the meter is attached again
//!   only when the observed terminal or its load changes. Anything else (another view, a resize,
//!   a selection of something that is not a terminal) reads the committed sample. `solves`
//!   counts every compile and every attachment, and nothing else.
//! - **A wiring edit is carried when it is local** (Workbench, "Recompute connectivity on a wiring
//!   edit"). Every edit compiles the circuit's connectivity again; when each solver group keeps
//!   its nets, the groups already solving take the change through their own `Group::remove` and
//!   `Group::insert` ([`live::Live::carry`]), and when a wire joins or separates groups they are
//!   built again. `Circuit update` says which. The meter is rebound to the terminal it observed,
//!   by identity, while the selection that named it stays.
//! - **A reading that cannot be solved stays, stale.** A sample is kept across recompilations
//!   ([`Kept`]): a powered input disconnected from its return leaves the meter and the supply
//!   current at their last valid values, said stale, until the circuit is solvable again. Only a
//!   new question (another implementation, terminal or load) drops a sample.
//! - **A loaded meter changes the circuit once.** Attaching moves the one meter: the previous
//!   probe's loading leaves its group before the new one enters ([`live::Live::observe`]).
//! - **`Run` renders the plan; `Start run` starts it.** Pressing `Run` calls
//!   [`lince_network_instruments::Experiment::check`] and shows the plan. Nothing runs until
//!   `Start run`.
//! - **A stale result is kept, not deleted.** `Run status` and `Last valid result` are two labels,
//!   and the second never replaces the first. A trace stays readable when its inputs move.
//! - **A cancelled run adopts nothing.** `Stop` advances a serial, so a reply that lands
//!   afterwards is rejected and nothing is recorded for it.
//! - **A run answers the circuit it started on.** `Start run` holds the read set and the circuit
//!   it plans against. A run that lands after either moved is kept under what it started with,
//!   and leaves `Last valid result` as it was.

pub(crate) mod live;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;
use lince_network_instruments::Reading;
use lince_network_instruments::experiment::RevisionId;

use super::circuit::{self, Device, Which};
use super::editable::{Landed, Started};
use super::recipe::{Recipe, Study, Trace};
use super::selected::{Terminal, part_value_edit, sheet_value};
use crate::driver::ailuros_project::Shared;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use live::{Live, Rewired};

/// The longest a held run waits for its release before it goes on by itself, so a case that
/// fails before releasing it never leaves a thread waiting for good.
const HOLD_LIMIT: Duration = Duration::from_secs(60);

/// The id of the study the bench's runs are kept under.
const STUDY: &str = "bench";

/// A run held at its start, an injected fault outside the edit path: a driven case arms it so a
/// run is still in flight while the case closes views, then releases it. It changes nothing the
/// run computes; it only delays the start.
#[derive(Default)]
struct Hold {
    released: Mutex<bool>,
    wake: Condvar,
}

impl Hold {
    fn wait(&self) {
        let guard = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = self
            .wake
            .wait_timeout_while(guard, HOLD_LIMIT, |released| !*released);
    }

    fn release(&self) {
        *self.released.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }
}

/// What the circuit was compiled for: the topology, the draft generation and the typed values
/// (as bits, so equal values are equal questions).
type Compiled = (Which, u64, Vec<(String, u64)>);

/// What the meter was attached for: the observed terminal and its input resistance, as bits.
type Observed = (Terminal, Option<u64>);

/// The bench of one session: its compiled circuit, one solve per group, one run in flight and its
/// owner.
///
/// Made once per session in the root scope ([`Bench::new`]), never per view. Every view's labels
/// read these signals, and every view's controls act on this one circuit.
pub struct Bench {
    /// The session it reads, bound by the first view mounted over it. Weak: the session owns the
    /// bench, not the other way round.
    shared: RefCell<Weak<Shared>>,
    /// Advanced when the bench is bound, so the one solve runs again.
    bound: Signal<u64>,
    /// The session's compiled circuit, or why there is none.
    live: RefCell<Result<Live, String>>,
    compiled_for: RefCell<Option<Compiled>>,
    observed_for: RefCell<Option<Observed>>,
    /// Whether the meter is attached, and its input resistance (`None`: ideal).
    attached: Cell<bool>,
    load_ohms: Cell<Option<f64>>,
    /// Whether the scope shows the meter's terminal in a run.
    scope: Cell<bool>,
    /// The last committed sample of the meter and of the supply current, and what each answers.
    kept: RefCell<Kept>,
    /// The selection the meter was last bound through, and the terminal it named then: while the
    /// selection stays, a recompilation rebinds the meter to that terminal by its identity.
    bound_to: RefCell<Binding>,
    /// What the last recompilation did to the solving groups.
    rewired: Signal<Arc<str>>,
    /// The runs kept, with the recipe they answer.
    study: RefCell<Option<Study>>,
    /// Advanced by `Start run` and `Stop`: a reply that lands under an older serial is rejected.
    serial: Rc<Cell<u64>>,
    /// Which implementation runs, for the whole session.
    which: Signal<Which>,
    meter: Signal<Arc<str>>,
    supply: Signal<Arc<str>>,
    status: Signal<Arc<str>>,
    findings: Signal<Arc<str>>,
    /// The same findings one per line, each its own named value (`Circuit finding`).
    each: Signal<Rc<Vec<String>>>,
    last: Signal<Arc<str>>,
    /// How many times the session's circuit was compiled or had its meter attached. A read-only
    /// counter: it is what shows that another view adds no solve.
    solves: Signal<u64>,
    /// Whether a run is in flight now.
    running: Rc<Cell<bool>>,
    /// The view that owns the session's continuing work, shared with the session itself: `Start
    /// run` makes the pressing view the owner, and `None` while a run goes on is a run the session
    /// owns after its last view closed.
    owner: Rc<Cell<Option<ItemId>>>,
    /// The hold the next run waits on, when a case armed one.
    hold: RefCell<Option<Arc<Hold>>>,
}

impl Bench {
    /// The session's bench, made in `root` so it outlives every view: its signals and the one
    /// effect that solves the readings when the topology, the session, the typed values or an
    /// instrument changes.
    pub fn new(w: &mut World, root: ScopeId, owner: Rc<Cell<Option<ItemId>>>) -> Rc<Bench> {
        let bench = w.within(root, |w| {
            Rc::new(Bench {
                shared: RefCell::new(Weak::new()),
                bound: w.signal(0u64),
                live: RefCell::new(Err("no project is bound to this bench yet".to_owned())),
                compiled_for: RefCell::default(),
                observed_for: RefCell::default(),
                attached: Cell::new(false),
                load_ohms: Cell::new(None),
                scope: Cell::new(false),
                kept: RefCell::new(Kept::new()),
                bound_to: RefCell::default(),
                rewired: w.signal(Arc::<str>::from("not compiled yet")),
                study: RefCell::default(),
                serial: Rc::new(Cell::new(0)),
                which: w.signal(Which::default()),
                meter: w.signal(Arc::<str>::from("not attached")),
                supply: w.signal(Arc::<str>::from("not solved yet")),
                status: w.signal(Arc::<str>::from("no plan yet")),
                findings: w.signal(Arc::<str>::from("not checked yet")),
                each: w.signal(Rc::new(Vec::new())),
                last: w.signal(Arc::<str>::from("no result yet")),
                solves: w.signal(0u64),
                running: Rc::new(Cell::new(false)),
                owner,
                hold: RefCell::default(),
            })
        });
        let follow = bench.clone();
        w.within(root, move |w| w.effect(move |w| follow.solve(w)));
        bench
    }

    /// Bind the bench to its session, once: every later call is the same session.
    pub(crate) fn bind(&self, w: &mut World, shared: &Rc<Shared>) {
        if self.shared.borrow().upgrade().is_some() {
            return;
        }
        *self.shared.borrow_mut() = Rc::downgrade(shared);
        let n = w.peek(self.bound).unwrap_or(0);
        w.set(self.bound, n.wrapping_add(1));
    }

    /// The one solve: compile when the question changed, attach the meter when its terminal or
    /// load changed, and commit the samples every view reads.
    fn solve(&self, w: &mut World) {
        let choice = w.get(self.which);
        let _ = w.get(self.bound);
        let Some(shared) = self.shared.borrow().upgrade() else {
            let why = "no project is open: start or open one, and the bench solves its circuit";
            w.set(self.meter, Arc::from(why));
            w.set(self.supply, Arc::from(why));
            w.set(
                self.findings,
                Arc::from(format!("{choice} · not compiled: {why}")),
            );
            w.set(self.each, Rc::new(Vec::new()));
            return;
        };
        let _ = w.get(shared.turn);
        let selection = shared.selected();
        let values = shared.work.values.borrow().clone();
        self.kept.borrow_mut().run(choice);
        let mut rewired = None;
        // Every borrow is released before any signal is written.
        let (meter, supply, found, each, solved) = {
            let session = shared.session.borrow();
            let mut solved = 0u64;
            let key: Compiled = (
                choice,
                session.generation().0,
                values
                    .iter()
                    .map(|(name, v)| (name.clone(), v.to_bits()))
                    .collect(),
            );
            if self.compiled_for.borrow().as_ref() != Some(&key) {
                // Compile, then carry the groups already solving into it when the edit was local
                // (`Live::carry`). The samples stay: a reading that fails now keeps its last valid
                // value, stale, until the circuit is solvable again.
                let mut next = Live::build(&session, choice, &values);
                let said = match (&mut next, &*self.live.borrow()) {
                    (Ok(next), Ok(before)) if before.which == next.which => {
                        match next.carry(before) {
                            Rewired::InPlace {
                                removed,
                                inserted,
                                groups,
                            } => format!(
                                "in place · revision {} · {removed} element(s) out and {inserted} \
                                 in, through the solving groups' own remove and insert · \
                                 {groups} group(s) kept with their nets",
                                next.revision
                            ),
                            Rewired::Recompiled => format!(
                                "recompiled · revision {} · a wire joined or separated solver \
                                 groups, or a net appeared or went",
                                next.revision
                            ),
                        }
                    }
                    (Ok(next), _) => format!("compiled · {choice} · revision {}", next.revision),
                    (Err(why), _) => format!(
                        "not solvable · {why} · each reading keeps its last valid value, stale, \
                         until the circuit is solvable again"
                    ),
                };
                *self.live.borrow_mut() = next;
                rewired = Some(said);
                *self.compiled_for.borrow_mut() = Some(key);
                *self.observed_for.borrow_mut() = None;
                solved += 1;
            }
            let mut live = self.live.borrow_mut();
            match live.as_mut() {
                Ok(live) => {
                    let mut why_not = None;
                    if self.attached.get() {
                        // While the selection stays, the meter stays on the terminal it named:
                        // after a wiring edit it is rebound by that terminal's identity, not
                        // to whatever now sits in the selected hole.
                        let resolved = self
                            .bound_to
                            .borrow_mut()
                            .observe(&selection, || live.terminal(&session, selection.as_ref()));
                        match resolved {
                            Ok(observed) => {
                                let want: Observed =
                                    (observed, self.load_ohms.get().map(f64::to_bits));
                                if self.observed_for.borrow().as_ref() != Some(&want) {
                                    if let Err(why) =
                                        live.observe(want.0.clone(), self.load_ohms.get())
                                    {
                                        why_not = Some(why);
                                    }
                                    self.kept.borrow_mut().ask(&want);
                                    *self.observed_for.borrow_mut() = Some(want);
                                    solved += 1;
                                }
                            }
                            // Nothing the selection names can be observed: the meter leaves
                            // the circuit rather than loading a terminal no one asked about.
                            Err(why) => {
                                if self.observed_for.borrow_mut().take().is_some() {
                                    solved += 1;
                                }
                                if let Err(failed) = live.unobserve() {
                                    why_not = Some(failed);
                                } else {
                                    why_not = Some(why);
                                }
                            }
                        }
                    } else if self.observed_for.borrow_mut().take().is_some() {
                        self.bound_to.borrow_mut().clear();
                        if let Err(why) = live.unobserve() {
                            why_not = Some(why);
                        }
                        solved += 1;
                    }
                    let meter = match (why_not, live.meter()) {
                        (Some(why), _) => self.commit_meter(Err(why), live, choice),
                        (None, None) => "not attached".to_owned(),
                        (None, Some(read)) => self.commit_meter(read, live, choice),
                    };
                    let supply = self.commit_supply(live.supply_amps());
                    self.restate(live);
                    let each = live.findings();
                    let found = if each.is_empty() {
                        format!("{choice} · no finding")
                    } else {
                        format!("{choice} · {}", each.join(" · "))
                    };
                    (meter, supply, found, each, solved)
                }
                Err(why) => {
                    // Not solvable now: each reading keeps its last valid value, stale.
                    let mut kept = self.kept.borrow_mut();
                    let meter = if self.attached.get() {
                        said(kept.meter(Err(why.clone())), "V")
                    } else {
                        "not attached".to_owned()
                    };
                    let supply = said(kept.supply(Err(why.clone())), "A");
                    (
                        meter,
                        supply,
                        format!("{choice} · not compiled: {why}"),
                        Vec::new(),
                        solved,
                    )
                }
            }
        };
        if let Some(said) = rewired {
            w.set(self.rewired, Arc::from(said));
        }
        if solved > 0 {
            let n = w.peek(self.solves).unwrap_or(0);
            w.set(self.solves, n.wrapping_add(solved));
        }
        w.set(self.meter, Arc::from(meter));
        w.set(self.supply, Arc::from(supply));
        w.set(self.findings, Arc::from(found));
        w.set(self.each, Rc::new(each));
    }

    /// Commit the meter's sample and say it: the value first, where it is, and what it is of. A
    /// reading that fails keeps the last valid one, marked stale.
    fn commit_meter(&self, read: Result<f64, String>, live: &Live, choice: Which) -> String {
        match self.kept.borrow_mut().meter(read) {
            Ok(v) => format!(
                "{v:.6} V · {} · {choice} · revision {} · probe {}",
                live.observed().unwrap_or_default(),
                live.revision,
                match self.load_ohms.get() {
                    Some(ohms) => format!("{ohms} Ω input resistance"),
                    None => "ideal".to_owned(),
                }
            ),
            Err(text) => text,
        }
    }

    /// Commit the supply current's sample and say it.
    fn commit_supply(&self, read: Result<f64, String>) -> String {
        said(self.kept.borrow_mut().supply(read), "A")
    }

    /// Put the kept study's recipe onto the question the circuit now asks, keeping every trace.
    /// A restatement that asks exactly the same question keeps its record, so staleness follows
    /// the inputs, not how often a view redrew; a moved circuit leaves the earlier traces
    /// readable and stale ([`Study::stale`]).
    fn restate(&self, live: &Live) {
        let mut study = self.study.borrow_mut();
        let Some(study) = study.as_mut() else {
            return;
        };
        let Ok(mut experiment) = live.recipe(self.scope.get()) else {
            return;
        };
        let old = &study.recipe.experiment;
        if old.circuit == experiment.circuit && old.fingerprint() == experiment.fingerprint() {
            experiment.recorded = old.recorded;
        }
        study.recipe.experiment = experiment;
        study.recipe.which = live.which;
    }

    /// Which implementation the session runs: `As drawn`, `As wired` or `As routed`.
    pub fn which(&self) -> Signal<Which> {
        self.which
    }

    /// The session's solve count, read so a label follows it.
    pub fn solves(&self, w: &mut World) -> u64 {
        w.get(self.solves)
    }

    /// The run's status, read so a label follows it.
    pub fn status(&self, w: &mut World) -> Arc<str> {
        w.get(self.status)
    }

    /// Whether a run is in flight.
    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    /// Stops the run in flight: a reply that lands afterwards finds a newer serial and adopts
    /// nothing.
    pub fn stop(&self, w: &mut World) {
        self.serial.set(self.serial.get().wrapping_add(1));
        self.running.set(false);
        w.set(
            self.status,
            Arc::from("cancelled · nothing is adopted from a cancelled run"),
        );
    }

    /// Arms a hold: every run started from now waits at its start until [`Bench::release`].
    pub fn hold_runs(&self) {
        self.hold.borrow_mut().get_or_insert_with(Default::default);
    }

    /// Releases the held runs, which then go on as if they had started now.
    pub fn release(&self) {
        if let Some(hold) = self.hold.borrow_mut().take() {
            hold.release();
        }
    }

    /// Adopt a completed run that started on `held` and `circuit`: the trace is kept under the
    /// read set it started with; it becomes the recipe's result only while the circuit it ran is
    /// still the one in place.
    fn adopt(
        &self,
        held: &Started,
        which: Which,
        circuit: RevisionId,
        experiment: lince_network_instruments::Experiment,
        results: lince_network_instruments::experiment::Results,
    ) -> Landed {
        let landed = match &*self.live.borrow() {
            Ok(live) if live.read == held.read && live.circuit().id() == circuit => {
                Landed::Current {
                    revision: held.revision,
                }
            }
            Ok(live) => Landed::Superseded {
                ran: held.revision,
                now: live.revision,
            },
            Err(_) => Landed::Superseded {
                ran: held.revision,
                now: held.revision,
            },
        };
        let mut study = self.study.borrow_mut();
        let study =
            study.get_or_insert_with(|| Study::new(STUDY, Recipe::new(experiment.clone(), which)));
        if matches!(landed, Landed::Current { .. }) {
            study.recipe.experiment = experiment;
            study.recipe.which = which;
            study.recipe.experiment.record(&results);
        }
        study.traces.push(Trace {
            read: held.read.clone(),
            results,
        });
        landed
    }
}

/// The selection the meter was last bound through, and the terminal it named then.
///
/// While that selection stays, the meter observes that terminal by its identity: a wiring edit
/// that moves another part's lead into a selected hole does not move the meter onto it. A new
/// selection is resolved again, and detaching clears the binding.
#[derive(Default)]
struct Binding(Option<(Option<ObjectRef>, Terminal)>);

impl Binding {
    /// The terminal the meter observes: the bound one while `selection` is the selection that
    /// named it, else what `name` resolves `selection` to now, which is bound from then on. A
    /// selection that names nothing observable clears the binding.
    fn observe(
        &mut self,
        selection: &Option<ObjectRef>,
        name: impl FnOnce() -> Result<Terminal, String>,
    ) -> Result<Terminal, String> {
        if let Some((through, terminal)) = &self.0
            && through == selection
        {
            return Ok(terminal.clone());
        }
        match name() {
            Ok(terminal) => {
                self.0 = Some((selection.clone(), terminal.clone()));
                Ok(terminal)
            }
            Err(why) => {
                self.0 = None;
                Err(why)
            }
        }
    }

    /// The meter is detached: nothing is bound.
    fn clear(&mut self) {
        self.0 = None;
    }
}

/// The last committed sample of the meter and of the supply current, and what each answers.
///
/// A sample is kept across a recompilation, so a reading that fails after a wiring edit is said
/// as its last valid value, stale, until the circuit is solvable again ([`stale`]). It is dropped
/// only when the question changes: another implementation, or another observed terminal or load
/// for the meter. A sample of one question is never shown as the answer to another.
struct Kept {
    meter: Reading,
    supply: Reading,
    /// The implementation both samples answer.
    which: Option<Which>,
    /// The terminal and load the meter's sample answers.
    asked: Option<Observed>,
}

impl Kept {
    fn new() -> Kept {
        Kept {
            meter: Reading::Unavailable,
            supply: Reading::Unavailable,
            which: None,
            asked: None,
        }
    }

    /// The bench now runs `which`: the samples of another implementation answered another
    /// circuit, so they go.
    fn run(&mut self, which: Which) {
        if self.which != Some(which) {
            *self = Kept {
                which: Some(which),
                ..Kept::new()
            };
        }
    }

    /// The meter is asked about `question`: another terminal or load drops the old sample.
    fn ask(&mut self, question: &Observed) {
        if self.asked.as_ref() != Some(question) {
            self.meter = Reading::Unavailable;
            self.asked = Some(question.clone());
        }
    }

    /// Commit the meter's reading: its value, or why not with the last valid value stale.
    fn meter(&mut self, read: Result<f64, String>) -> Result<f64, String> {
        commit(&mut self.meter, read, "V")
    }

    /// Commit the supply current's reading, as [`Kept::meter`].
    fn supply(&mut self, read: Result<f64, String>) -> Result<f64, String> {
        commit(&mut self.supply, read, "A")
    }
}

/// Commit `read` over the sample `kept`: a value replaces it, a failure keeps its last valid value
/// stale and says so.
fn commit(kept: &mut Reading, read: Result<f64, String>, unit: &str) -> Result<f64, String> {
    match read {
        Ok(v) => {
            *kept = Reading::Valid(v);
            Ok(v)
        }
        Err(why) => {
            let (now, text) = stale(*kept, why, unit);
            *kept = now;
            Err(text)
        }
    }
}

/// A committed reading as it is said: the value in `unit`, or why not.
fn said(read: Result<f64, String>, unit: &str) -> String {
    match read {
        Ok(v) => format!("{v:.6} {unit}"),
        Err(text) => text,
    }
}

/// A failed reading as it is said: why, and the last valid value kept stale, or unavailable when
/// there never was one. The bench's groups stand at time 0: a sample is not aged.
fn stale(before: Reading, why: String, unit: &str) -> (Reading, String) {
    match before {
        Reading::Valid(last) | Reading::Stale { last, .. } => (
            Reading::Stale {
                last,
                at_ns: 0,
                age_ns: 0,
            },
            format!("{why} · last valid {last:.6} {unit}, stale"),
        ),
        Reading::Unavailable => (Reading::Unavailable, why),
    }
}

/// A typed input resistance: a positive quantity in ohms, with its unit (`1 kΩ`).
fn input_resistance(text: &str) -> Result<f64, String> {
    let q = lince_ailuros_project::bench::parse_quantity(text)
        .map_err(|e| format!("Probe load {text:?}: {e}"))?;
    if q.unit != "Ω" {
        return Err(format!(
            "Probe load {text:?} is in {}, not ohms; type it as 1 kΩ",
            q.unit
        ));
    }
    if !(q.value.is_finite() && q.value > 0.) {
        return Err(format!("Probe load {text:?} is not a positive resistance"));
    }
    Ok(q.value)
}

/// The experiment's controls over the session's `bench`. Nothing here solves or runs on its own:
/// a second view of the session draws the same labels over the same signals.
pub fn view(w: &mut World, item: ItemId, parent: NodeIdx, bench: &Rc<Bench>) -> NodeIdx {
    // The view's session is the bench's: the first view mounted binds it.
    let castle = crate::driver::ailuros_project::view_of(w, item);
    if let Some(shared) = castle.as_ref().and_then(|c| c.shared(w)) {
        bench.bind(w, &shared);
    }
    let body = look::column(w, parent, look::CASTLE_GAP);
    let which = bench.which;
    let status = bench.status;

    if !w.is_inert(item) {
        let row = look::wrap_row(w, body);
        for choice in [Which::AsDrawn, Which::AsWired, Which::AsRouted] {
            look::button(w, row, choice.name(), move |w| w.set(which, choice));
        }

        let instruments = look::wrap_row(w, body);
        let load = look::input(
            w,
            instruments,
            LayoutStyle::default().w(Sizing::Fixed(90.)),
            "Probe load",
            "1 kΩ",
            32,
        );
        // Attaching reads the typed load: empty is an ideal meter. A typed load is shown first,
        // as the quantity it parses to, and attached only once that text has been shown:
        // submitting the load shows it, and submitting it again (or Attach meter) attaches it.
        let shown_load: Rc<RefCell<Option<String>>> = Rc::default();
        let attach = {
            let bench = bench.clone();
            move |w: &mut World| {
                let text = look::field_text(w, load);
                let ohms = if text.trim().is_empty() {
                    None
                } else {
                    match input_resistance(&text) {
                        Ok(ohms) if shown_load.borrow().as_deref() == Some(text.as_str()) => {
                            Some(ohms)
                        }
                        Ok(ohms) => {
                            w.set(
                                status,
                                Arc::from(format!(
                                    "Probe load: {text} is {ohms} Ω · shown, not attached: press \
                                     Enter again or Attach meter to attach it"
                                )),
                            );
                            shown_load.replace(Some(text));
                            return;
                        }
                        Err(why) => {
                            shown_load.replace(None);
                            w.set(status, Arc::from(why));
                            return;
                        }
                    }
                };
                bench.attached.set(true);
                bench.load_ohms.set(ohms);
                retouch(w, which);
            }
        };
        let submitted = attach.clone();
        look::button(w, instruments, "Attach meter", attach);
        look::on_submit(w, load, move |w| submitted(w));
        let detach = bench.clone();
        look::button(w, instruments, "Detach meter", move |w| {
            detach.attached.set(false);
            retouch(w, which);
        });
        let scope = bench.clone();
        look::button(w, instruments, "Attach scope", move |w| {
            let on = !scope.scope.get();
            scope.scope.set(on);
            w.set(
                status,
                Arc::from(if on {
                    "scope attached: a run records the meter's terminal on its own ideal channel, \
                     with no load and no second solve"
                } else {
                    "scope detached"
                }),
            );
        });

        let edits = look::wrap_row(w, body);
        let component = look::input(
            w,
            edits,
            LayoutStyle::default().w(Sizing::Fixed(110.)),
            "Component value",
            "1 kΩ",
            32,
        );
        let edited = bench.clone();
        // The value last shown for a part: Enter commits only what the previous Enter showed.
        let shown: Rc<RefCell<Option<Shown>>> = Rc::default();
        look::on_submit(w, component, move |w| {
            let text = look::field_text(w, component);
            component_value(w, item, &edited, &shown, &text);
        });

        let runs = look::wrap_row(w, body);
        let described = bench.clone();
        look::button(w, runs, "Run simulation", move |w| {
            let text = match &*described.live.borrow() {
                Ok(live) => live.describe(),
                Err(why) => format!("cannot compile · {why}"),
            };
            w.set(status, Arc::from(text));
        });
        let planned = bench.clone();
        look::button(w, runs, "Run", move |w| {
            let text = match &*planned.live.borrow() {
                Ok(live) => match live.experiment(planned.scope.get()) {
                    Ok((plan, experiment)) => format!(
                        "planned · {} candidate{} · {} samples · {} unknowns · at most {} solver \
                         steps · {} probe{} · nothing has started",
                        plan.candidates.len(),
                        if plan.candidates.len() == 1 { "" } else { "s" },
                        plan.samples,
                        plan.unknowns,
                        plan.steps,
                        experiment.probes.len(),
                        if experiment.probes.len() == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ),
                    Err(why) => format!("cannot run · {why}"),
                },
                Err(why) => format!("cannot run · {why}"),
            };
            w.set(status, Arc::from(text));
        });
        let started = bench.clone();
        look::button(w, runs, "Start run", move |w| {
            let generation = started.serial.get().wrapping_add(1);
            started.serial.set(generation);
            // What the run plans against is held now, so a reply that lands after an edit is
            // filed under these inputs and never under the circuit as it stands then.
            let prepared = match &*started.live.borrow() {
                Ok(live) => live.experiment(started.scope.get()).map(|(_, experiment)| {
                    (
                        Started {
                            read: live.read.clone(),
                            revision: live.revision,
                        },
                        live.circuit().clone(),
                        experiment,
                        live.which,
                    )
                }),
                Err(why) => Err(why.clone()),
            };
            let (held, circuit, experiment, ran_on) = match prepared {
                Ok(ready) => ready,
                Err(why) => {
                    started.running.set(false);
                    w.set(status, Arc::from(format!("cannot run · {why}")));
                    return;
                }
            };
            // The run is the session's; the view that started it owns it until the Castle hands
            // it on, and closing this view cancels nothing.
            started.running.set(true);
            started.owner.set(Some(item));
            w.set(status, Arc::from("running"));
            let landing = started.clone();
            let ran = experiment.clone();
            let id = circuit.id();
            let hold = started.hold.borrow().clone();
            crate::study_waiter::wait(
                w,
                move || {
                    if let Some(hold) = hold {
                        hold.wait();
                    }
                    ran.run(&circuit).map_err(|r| r.to_string())
                },
                move |w, result| {
                    // A reply from a run the builder stopped finds a newer serial: it is read and
                    // dropped, and adopts nothing.
                    if landing.serial.get() != generation {
                        w.set(
                            landing.status,
                            Arc::from("cancelled · the reply was rejected and nothing was adopted"),
                        );
                        return;
                    }
                    landing.running.set(false);
                    let (said, valid) = match result {
                        Ok(results) => {
                            let digest = results.digest();
                            landing
                                .adopt(&held, ran_on, id, experiment, results)
                                .said(digest)
                        }
                        Err(why) => (format!("failed · {why}"), None),
                    };
                    w.set(landing.status, Arc::from(said));
                    if let Some(valid) = valid {
                        w.set(landing.last, Arc::from(valid));
                    }
                },
            );
        });
        let stopped = bench.clone();
        look::button(w, runs, "Stop", move |w| stopped.stop(w));
    }

    let (meter, supply, findings, last) = (bench.meter, bench.supply, bench.findings, bench.last);
    // Measured values are selectable text: each takes the focus and copies with Ctrl+C, and none
    // is read from a drawing.
    use crate::driver::ailuros_project::value as selectable;
    selectable(w, body, "Meter reading", move |w| w.get(meter));
    selectable(w, body, "Supply current", move |w| w.get(supply));
    selectable(w, body, "Circuit findings", move |w| w.get(findings));
    // What the last edit did to the solving groups: carried in place, or compiled again.
    let rewired = bench.rewired;
    selectable(w, body, "Circuit update", move |w| w.get(rewired));
    // One named value per finding, each reached with Tab and copied with Ctrl+C.
    let each = bench.each;
    look::keyed(
        w,
        body,
        move |w| {
            w.get(each)
                .iter()
                .enumerate()
                .map(|(at, line)| format!("{at}\u{1f}{line}"))
                .collect::<Vec<_>>()
        },
        |w, parent, key| {
            let line: Arc<str> = Arc::from(key.split_once('\u{1f}').map_or(&**key, |(_, l)| l));
            selectable(w, parent, "Circuit finding", move |_| line.clone())
        },
    );
    look::status(w, body, "Run status", move |w| w.get(status));
    selectable(w, body, "Last valid result", move |w| w.get(last));
    body
}

/// A component value shown before it is committed: the part, the text typed and the draft it was
/// read against. Enter commits it only while all three are still the same.
type Shown = (String, String, lince_ailuros_project::Generation);

/// The unit a device's value is stated in, `None` for terminals alone.
fn unit_of(device: Device) -> Option<&'static str> {
    match device {
        Device::Resistor => Some("Ω"),
        Device::Capacitor => Some("F"),
        Device::Inductor => Some("H"),
        Device::Voltage => Some("V"),
        Device::Terminals => None,
    }
}

/// Set the value of the part the selection names, through the session's guarded edit: a design
/// edit, which takes the next draft generation and leaves every earlier trace readable and stale.
///
/// **The parsed quantity is shown before it is committed.** The first Enter reads the typed value
/// against the part's unit and shows the quantity and the sheet `Value` it would write; a second
/// Enter with the same text, the same part and the same draft commits it.
fn component_value(
    w: &mut World,
    item: ItemId,
    bench: &Rc<Bench>,
    shown: &RefCell<Option<Shown>>,
    text: &str,
) {
    let status = bench.status;
    let Some(castle) = crate::driver::ailuros_project::view_of(w, item) else {
        return;
    };
    let Some(shared) = castle.shared(w) else {
        w.set(
            status,
            Arc::from("open a project before setting a component value"),
        );
        return;
    };
    let generation = shared.session.borrow().generation();
    let ready = {
        let session = shared.session.borrow();
        let selection = shared.selected();
        match &*bench.live.borrow() {
            // Only a pin, or a contact a lead is in, names a part; anything else would fall back
            // to SENSE and edit a part nobody chose.
            Ok(live) => selection
                .as_ref()
                .filter(|object| {
                    matches!(
                        object.key,
                        ObjectKey::SheetPin { .. } | ObjectKey::Contact { .. }
                    )
                })
                .ok_or_else(|| {
                    "select a pin of the part, or the contact its lead is in, to set its value"
                        .to_owned()
                })
                .and_then(|object| live.terminal(&session, Some(object)))
                .and_then(|terminal| {
                    let part = live
                        .reference_of(&terminal)
                        .ok_or_else(|| "the selection names no placed part".to_owned())?;
                    let symbol = live.symbol_of(&terminal).unwrap_or_default();
                    let unit = circuit::device(&symbol).and_then(unit_of).ok_or_else(|| {
                        format!("{part} ({symbol}) states no value the experiment reads")
                    })?;
                    let (quantity, written) =
                        sheet_value(text, unit).map_err(|why| format!("{part}: {why}"))?;
                    let edit = part_value_edit(&session, &part, &written)?;
                    Ok((part, unit, quantity, written, edit))
                }),
            Err(why) => Err(why.clone()),
        }
    };
    let typed = text.trim().to_owned();
    // From here `text` is what the sheet's Value becomes, in the sheet's own dialect.
    let (part, unit, quantity, text, edit) = match ready {
        Ok(ready) => ready,
        Err(why) => {
            shown.replace(None);
            w.set(status, Arc::from(format!("Component value · {why}")));
            return;
        }
    };
    let now = (part.clone(), typed.clone(), generation);
    if shown.borrow().as_ref() != Some(&now) {
        w.set(
            status,
            Arc::from(format!(
                "Component value · {part}: {typed} is {quantity} {unit}, written to the sheet as \
                 Value {text} · shown, not committed: press Enter again to commit"
            )),
        );
        shown.replace(Some(now));
        return;
    }
    shown.replace(None);
    let before = shared.session.borrow().generation();
    crate::driver::ailuros_project::apply_edit(w, &castle, &shared, "Component value", edit);
    if shared.session.borrow().generation() == before {
        return;
    }
    // A trace is stale once any source it read has moved: decided from its own read set, so it
    // does not wait for the next solve to restate the recipe.
    let stale = {
        let session = shared.session.borrow();
        let sources = session.sources();
        bench.study.borrow().as_ref().map_or(0, |study| {
            study
                .traces
                .iter()
                .filter(|trace| {
                    trace
                        .read
                        .iter()
                        .any(|(path, digest)| sources.get(path).map(|s| &s.digest) != Some(digest))
                })
                .count()
        })
    };
    w.set(
        status,
        Arc::from(format!(
            "{part} is now {text} · revision {} · {stale} earlier result{} stale and still readable",
            shared.session.borrow().generation().0,
            if stale == 1 { "" } else { "s" }
        )),
    );
}

/// Nudge the implementation signal so the solve runs again after an instrument change.
///
/// Setting a signal to its own value is a no-op, so the effect is re-run by writing the value
/// through `set_always`: the inputs did not change, the instruments did.
fn retouch(w: &mut World, which: Signal<Which>) {
    let choice = w.peek(which).unwrap_or_default();
    w.set_always(which, choice);
}
