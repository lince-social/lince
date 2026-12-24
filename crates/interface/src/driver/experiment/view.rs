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
//! - **Controls run on the one clock** ([`clock`], Workbench "Schedule controls on the common
//!   simulation clock"). The session's circuit is a domain of one `lince_kernel` clock authority,
//!   and every control — the `Bench control` knob, a typed `Control setting`, `Toggle switch`,
//!   `Momentary press` — is an input it stamps and journals (`Control journal`). A pointer
//!   gesture on the knob is recorded with its samples (`Last gesture`) and `Adopt setting` makes
//!   its final value one undoable sheet edit. A structural edit pauses the run (`Bench run`
//!   previews the changed topology) until `Transfer state` or `Reset bench run`.
//! - **Responsive under a costly solve** (Workbench, "Keep the UI responsive during costly
//!   solves"). The run advances within a wall-time budget per turn and takes up the rest at its
//!   next wake, never skipping an electrical event; `Bench timing` keeps wall time, simulation
//!   time, solver steps and the shown reading's age apart, with the actual speed and backlog under
//!   overload. `Bench latency` takes each accepted input to the vblank that presented its reading
//!   ([`latency`]) and judges the 95th percentile against 100 ms over 100 changes; the timing
//!   case `ailuros_bench_timing` is the benchmark, kept apart from the correctness tests.

pub(crate) mod clock;
mod behavior;
mod portable;
mod knob;
pub(crate) mod latency;
pub(crate) mod live;
pub(crate) mod shaft;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, ValueHandler};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::{ShellEvent, TimerId};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;
use lince_controls::slider::{SliderDef, slider};
use lince_network_instruments::experiment::RevisionId;
use lince_network_instruments::{Reading, Setting};
use lince_wire::ValuePhase;
use lince_wire::stepping::Value;

use super::circuit::Which;
use super::editable::{Landed, Started};
use super::recipe::{Recipe, Study, Trace};
use super::selected::{Terminal, part_value_edit, part_property_edit, typed_part_value};
use crate::driver::ailuros_project::Shared;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use live::{Live, Rewired};

/// The longest a held run waits for its release before it goes on by itself, so a case that
/// fails before releasing it never leaves a thread waiting for good.
const HOLD_LIMIT: Duration = Duration::from_secs(60);

/// The id of the study the bench's runs are kept under.
const STUDY: &str = "bench";

/// How many of the run's latest journal entries `Control journal` shows.
const JOURNAL_LINES: usize = 16;

/// The knob's range: a fraction of the chosen control's design value.
fn knob_range() -> SliderDef {
    SliderDef::new(0.01, 2.0, 0.01, 2, " × design")
}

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
type Compiled = (Which, u64, Arc<str>, Vec<(String, u64)>);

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
    input_study: Signal<Arc<str>>,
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
    /// The session's run on the one simulation clock: the circuit on it, its controls, their
    /// journal and gestures (Workbench, "Schedule controls on the common simulation clock").
    run: RefCell<clock::Run>,
    /// The next compilation builds fresh groups and starts a fresh run: `Reset bench run`.
    fresh: Cell<bool>,
    /// The control the knob, the typed setting and the momentary press act on.
    chosen: RefCell<String>,
    /// The shaft bound to a model's fraction control, once `Bind shaft` binds it.
    shaft: RefCell<Option<shaft::Shaft>>,
    body_degrees: Signal<f64>,
    shaft_note: Signal<Arc<str>>,
    /// The knob, as a fraction of the chosen control's design value: one per session, so every
    /// view's knob shows the same.
    scale: Signal<f64>,
    /// The knob's last value applied, so a knob a view redraws applies nothing.
    last_scale: Cell<f64>,
    /// The one wake-up the run asked for: its next scheduled input.
    wake: Cell<Option<TimerId>>,
    /// The bench itself, for the run's wake-ups to find it.
    me: RefCell<Weak<Bench>>,
    /// The item whose view last drew the bench: the Stage says when an output showing it
    /// presents a frame, which is when a reading becomes visible.
    shown_in: Cell<Option<ItemId>>,
    /// `Bench timing`: wall time, simulation time, solver steps and the shown reading's age, apart,
    /// with the actual speed and backlog under overload.
    timing: Signal<Arc<str>>,
    /// `Bench latency`: from each accepted input to its presented reading, and the verdict on the
    /// 95th percentile.
    latency: Signal<Arc<str>>,
    /// `Bench run`, `Controlled`, `Control result`, `Last gesture` and `Control journal`.
    clock: Signal<Arc<str>>,
    controlled: Signal<Arc<str>>,
    said: Signal<Arc<str>>,
    gesture: Signal<Arc<str>>,
    journal: Signal<Arc<str>>,
}

impl Bench {
    /// The same circuit clock sampled by the presented meter readings.
    pub(crate) fn simulation_ns(&self) -> u64 {
        self.run.borrow().now()
    }

    /// The samples behind the builder's Bench latency verdict. These exist
    /// even when the separate workload counters are disabled.
    pub(crate) fn displayed_latencies(&self) -> (Vec<u64>, Option<String>) {
        let run = self.run.borrow();
        (run.latency.samples().to_vec(), run.latency.verdict().err())
    }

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
                input_study: w.signal(Arc::from("")),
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
                run: RefCell::new(clock::Run::new(Box::new(lince_wire::now_ns))),
                fresh: Cell::new(false),
                chosen: RefCell::new(clock::SUPPLY_SETPOINT.to_owned()),
                shaft: RefCell::new(None),
                body_degrees: w.signal(135.0),
                shaft_note: w.signal(Arc::<str>::from("Free body · no electrical binding")),
                scale: w.signal(1.0f64),
                last_scale: Cell::new(1.0),
                wake: Cell::new(None),
                me: RefCell::new(Weak::new()),
                shown_in: Cell::new(None),
                timing: w.signal(Arc::<str>::from("no circuit on the clock yet")),
                latency: w.signal(Arc::<str>::from("no change measured yet")),
                clock: w.signal(Arc::<str>::from("no circuit on the clock yet")),
                controlled: w.signal(Arc::<str>::from(clock::SUPPLY_SETPOINT)),
                said: w.signal(Arc::<str>::from("no control applied yet")),
                gesture: w.signal(Arc::<str>::from("no gesture yet")),
                journal: w.signal(Arc::<str>::from("no input accepted yet")),
            })
        });
        *bench.me.borrow_mut() = Rc::downgrade(&bench);
        let follow = bench.clone();
        w.within(root, move |w| w.effect(move |w| follow.solve(w)));
        // A frame presented by an output showing the bench: the readings written before it are
        // visible now, and each input in them has its latency (Workbench, "from accepted input to a
        // visibly updated reading").
        let me = Rc::downgrade(&bench);
        w.within(root, move |w| {
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
                let ShellEvent::Presented { item, stamp, time } = *ev
                else {
                    return;
                };
                let Some(bench) = me.upgrade() else {
                    return;
                };
                if bench.shown_in.get() != Some(item) {
                    return;
                }
                let line = {
                    let mut run = bench.run.borrow_mut();
                    run.latency.presented(stamp, time);
                    run.latency.line()
                };
                w.set(bench.latency, Arc::from(line));
            }))
        });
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
        let mut stopped = None;
        // Every borrow is released before any signal is written.
        let mut reading = None;
        let (meter, supply, found, each, solved) = {
            let session = shared.session.borrow();
            let mut solved = 0u64;
            let input_study = w.get(self.input_study);
            let key: Compiled = (
                choice,
                session.generation().0,
                input_study.clone(),
                values
                    .iter()
                    .filter(|(name,_)| name.as_str()==live::SUPPLY_V)
                    .map(|(name, v)| (name.clone(), v.to_bits()))
                    .collect(),
            );
            if self.compiled_for.borrow().as_ref() != Some(&key) {
                // The run's clock first reaches now, so the state carried is this instant's.
                if let Err(why) = self.run.borrow_mut().catch_up() {
                    stopped = Some(why);
                }
                // Compile, then carry the groups already solving into it when the edit was local
                // (`Live::carry`). The samples stay: a reading that fails now keeps its last valid
                // value, stale, until the circuit is solvable again. A reset compiles afresh.
                let mut next = Live::with_study(&session, choice, &values, &input_study);
                let fresh = self.fresh.replace(false);
                // Saving an unrelated source cannot add control events or
                // interrupt an active gesture. Only advance the draft label.
                let unchanged = !fresh && next.as_ref().is_ok_and(|live| self.run.borrow().current(live))
                    && self.live.borrow().is_ok();
                if unchanged {
                    if let Ok(live) = self.live.borrow_mut().as_mut() {
                        live.revision = session.generation().0;
                    }
                } else {
                    let mut carried = false;
                    let said = match (&mut next, &*self.live.borrow()) {
                        (Ok(next), Ok(before)) if before.which == next.which && !fresh => {
                            match next.carry(before) {
                                Rewired::InPlace {
                                    removed,
                                    inserted,
                                    groups,
                                } => {
                                    carried = true;
                                    format!(
                                        "in place · revision {} · {removed} element(s) out and \
                                         {inserted} in, through the solving groups' own remove and \
                                         insert · {groups} group(s) kept with their nets",
                                        next.revision
                                    )
                                }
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
                    // The run follows what was compiled (Workbench 43): a change of values goes on, a
                    // structural edit pauses it, a reset starts it afresh.
                    {
                        let mut run = self.run.borrow_mut();
                        match &next {
                            Ok(live) if fresh => run.reset(live),
                            Ok(live) => run.follow(live, carried),
                            Err(why) => run.unsolvable(why),
                        };
                    }
                    *self.live.borrow_mut() = next;
                    self.align_bound(w);
                    rewired = Some(said);
                    *self.observed_for.borrow_mut() = None;
                }
                *self.compiled_for.borrow_mut() = Some(key);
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
                        (None, Some(read)) => {
                            reading = read.as_ref().ok().copied().filter(|v| v.is_finite());
                            self.commit_meter(read, live, choice)
                        }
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
        // A detached probe or a stale fallback cannot answer a new input.
        let frame = reading.and_then(|volts| self.run.borrow_mut().meter_written(volts));
        if let Some(stamp) = frame && let Some(item) = self.shown_in.get() {
            w.watch_presentation(item, stamp);
        }
        w.set(self.findings, Arc::from(found));
        w.set(self.each, Rc::new(each));
        if let Some(why) = stopped {
            w.set(self.said, Arc::from(why));
        }
        self.restate_run(w);
        self.arm(w);
    }

    /// Say where the run stands: `Bench run`, `Controlled`, `Last gesture`, `Control journal`.
    fn restate_run(&self, w: &mut World) {
        let (status, controlled, gesture, journal, timing, latency) = {
            let mut run = self.run.borrow_mut();
            let timing = run.timing();
            let latency = run.latency.line();
            let name = self.chosen.borrow().clone();
            let controlled = match run.controls().iter().find(|c| c.name == name) {
                Some(c) => format!(
                    "{name} · now {} · design {}",
                    c.said(run.setting(&name).unwrap_or(c.rest)),
                    c.said(c.rest)
                ),
                None => format!(
                    "{name} · not a control of the circuit on the clock; select a part and press \
                     Choose control"
                ),
            };
            (
                run.status(),
                controlled,
                run.gesture_line(),
                run.journal(JOURNAL_LINES),
                timing,
                latency,
            )
        };
        w.set(self.clock, Arc::from(status));
        w.set(self.timing, Arc::from(timing));
        w.set(self.latency, Arc::from(latency));
        w.set(self.controlled, Arc::from(controlled));
        w.set(self.gesture, Arc::from(gesture));
        w.set(self.journal, Arc::from(journal));
    }

    /// Ask for one wake-up at the run's next scheduled input, such as a momentary press's
    /// release. A run with nothing scheduled, or paused, asks for none.
    fn arm(&self, w: &mut World) {
        if let Some(id) = self.wake.take() {
            w.cancel_timer(id);
        }
        let Some(delay) = self.run.borrow_mut().next_wake() else {
            return;
        };
        let me = self.me.borrow().clone();
        let id = w.after(delay.max(1), move |w| {
            if let Some(bench) = me.upgrade() {
                bench.wake.set(None);
                let caught = bench.run.borrow_mut().catch_up();
                bench.align_bound(w);
                if let Err(why) = caught {
                    w.set(bench.said, Arc::from(why));
                }
                // The readings are read again from the groups the clock just advanced.
                retouch(w, bench.which);
            }
        });
        self.wake.set(Some(id));
    }

    /// The knob at `scale` × the chosen control's design value, from `source`. A step from the
    /// keyboard is a gesture of one sample; the pointer's gesture is opened and closed by its
    /// press and release.
    fn turn(&self, w: &mut World, scale: f64, source: &str) {
        self.last_scale.set(scale);
        let said = {
            let mut run = self.run.borrow_mut();
            let name = self.chosen.borrow().clone();
            let own = source != clock::POINTER;
            if own {
                run.begin(&name);
            }
            let said = match run.controls().iter().find(|c| c.name == name).cloned() {
                None => Err(format!(
                    "{name} is not a control of the circuit on the clock: select a part and \
                     press Choose control"
                )),
                Some(c) => match c.rest {
                    Value::Real(rest) if rest != 0. => run
                        .apply(&name, Value::Real(rest * scale), source)
                        .map(|a| applied(&c, &a)),
                    Value::Real(_) => Err(format!(
                        "{name} rests at 0 {}: the knob scales the design value, so type its \
                         Control setting instead",
                        c.unit()
                    )),
                    _ => Err(format!(
                        "{name} is a switch: Toggle switch or Momentary press sets it"
                    )),
                },
            };
            if own {
                run.end();
            }
            said
        };
        if said.is_ok(){self.align_body(w,&self.chosen.borrow());}
        match said {
            Ok(text) | Err(text) => w.set(self.said, Arc::from(text)),
        }
        retouch(w, self.which);
    }

    /// Choose the control the knob turns: the selected part's, or the supply's setpoint when
    /// nothing is selected. The knob then shows where that control stands.
    fn choose(&self, w: &mut World, item: ItemId) -> String {
        let Some(castle) = crate::driver::ailuros_project::view_of(w, item) else {
            return "Choose control · this view belongs to no Ailuros Project".to_owned();
        };
        let Some(shared) = castle.shared(w) else {
            return "Choose control · open a project first".to_owned();
        };
        let chosen = {
            let session = shared.session.borrow();
            let selection = shared.selected();
            match &*self.live.borrow() {
                Err(why) => Err(why.clone()),
                Ok(live) => match selection.as_ref().filter(|object| {
                    matches!(
                        object.key,
                        ObjectKey::SheetPin { .. } | ObjectKey::Contact { .. }
                    )
                }) {
                    None => Ok(clock::SUPPLY_SETPOINT.to_owned()),
                    Some(object) => live.terminal(&session, Some(object)).and_then(|t| {
                        let part = live
                            .reference_of(&t)
                            .ok_or("the selection names no placed part")?;
                        live.controls
                            .iter()
                            .find(|c| c.part.as_deref() == Some(part.as_str()))
                            .map(|c| c.name.clone())
                            .ok_or_else(|| {
                                format!(
                                    "{part} has no value the clock sets: a control sets a part \
                                     compiled to one resistor, source or switch"
                                )
                            })
                    }),
                },
            }
        };
        let name = match chosen {
            Ok(name) => name,
            Err(why) => return format!("Choose control · {why}"),
        };
        self.select_input(w,name)
    }

    fn select_input(&self, w: &mut World, name: String) -> String {
        let scale = {
            let run = self.run.borrow();
            match (
                run.controls().iter().find(|c| c.name == name).map(|c| c.rest),
                run.setting(&name),
            ) {
                (Some(Value::Real(rest)), Some(Value::Real(now))) if rest != 0. => {
                    knob_range().snap(now / rest)
                }
                _ => None,
            }
        };
        *self.chosen.borrow_mut() = name.clone();
        if let Some(scale) = scale {
            // Shown, not applied: the knob only follows the control it now turns.
            self.last_scale.set(scale);
            w.set(self.scale, scale);
        }
        self.restate_run(w);
        format!("The knob, the typed setting and the momentary press now act on {name}.")
    }

    /// The chosen control and the value `text` gives it: a quantity in the control's unit, or
    /// `closed` or `open` for a switch; with the value as the builder reads it.
    fn typed_setting(&self, text: &str) -> Result<(String, Value, String), String> {
        let name = self.chosen.borrow().clone();
        let run = self.run.borrow();
        let control = run
            .controls()
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                format!(
                    "Control setting · {name} is not a control of the circuit on the clock: \
                     select a part and press Choose control"
                )
            })?;
        let value = match control.setting {
            Setting::Closed => match text.trim().to_ascii_lowercase().as_str() {
                "closed" | "on" => Value::Bool(true),
                "open" | "off" => Value::Bool(false),
                _ => {
                    return Err(format!(
                        "Control setting · {name} is a switch: type closed or open, not {:?}",
                        text.trim()
                    ));
                }
            },
            // A fraction of a model's own (a knob's position): a plain number or a percentage.
            _ if control.turn.is_some() && control.unit().is_empty() => {
                let typed = text.trim();
                let (number, scale) = match typed.strip_suffix('%') {
                    Some(percent) => (percent.trim(), 0.01),
                    None => (typed, 1.0),
                };
                let value = number
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| {
                        format!(
                            "Control setting · {name} takes a fraction, such as 0.25 or 25 %, \
                             not {typed:?}"
                        )
                    })?;
                Value::Real(value * scale)
            }
            _ => {
                let q = lince_ailuros_project::bench::parse_quantity(text)
                    .map_err(|e| format!("Control setting · {e}"))?;
                if q.unit != control.unit() {
                    return Err(format!(
                        "Control setting · {} is in {}, but {name} takes {}",
                        q.text,
                        q.unit,
                        control.unit()
                    ));
                }
                Value::Real(q.value)
            }
        };
        Ok((name, value, control.said(value)))
    }

    /// The bench form may address one position. Never broadcast its default
    /// to every occurrence that happens to declare an input of that name.
    pub(crate) fn position(&self,w:&mut World,position:f64)->String {
        let candidates:Vec<String>=self.run.borrow().controls().iter()
            .filter(|c| c.turn.is_some() && c.name.ends_with(" position") && matches!(c.rest,Value::Real(_)))
            .map(|c| c.name.clone()).collect();
        let chosen=self.chosen.borrow().clone();
        let name=match candidates.as_slice(){
            []=>return "No position control is on the clock.".to_owned(),
            [one]=>one,
            many if many.contains(&chosen)=>&chosen,
            _=>return "Choose the position control of one occurrence first.".to_owned(),
        };
        self.typed(w,name,Value::Real(position))
    }

    /// A typed setting applied on the clock: a gesture of one sample.
    fn typed(&self, w: &mut World, name: &str, value: Value) -> String {
        let said = {
            let mut run = self.run.borrow_mut();
            run.begin(name);
            let control = run.controls().iter().find(|c| c.name == name).cloned();
            let said = run.apply(name, value, clock::TYPED);
            run.end();
            match (said, control) {
                (Ok(a), Some(c)) => applied(&c, &a),
                (Ok(a), None) => format!("{name} set to {}", a.value),
                (Err(why), _) => why,
            }
        };
        self.follow_knob(w);
        self.align_body(w,name);
        said
    }

    /// `Bind shaft`: the shaft turns the chosen control, which must be a model's fraction.
    fn bind_shaft(&self, w:&mut World) -> String {
        let name = self.chosen.borrow().clone();
        let run = self.run.borrow();
        match run.controls().iter().find(|c| c.name == name) {
            Some(c) if c.turn.is_some() && c.unit().is_empty() && matches!(c.rest, Value::Real(_)) => {
                let bound = shaft::Shaft::bind(&name, &c.owner);
                let said = format!("Shaft {}", bound.text());
                *self.shaft.borrow_mut() = Some(bound);
                self.align_body(w,&name);
                said
            }
            Some(_) => format!(
                "Bind shaft · {name} is not a model's fraction: choose a knob's position first"
            ),
            None => format!(
                "Bind shaft · {name} is not a control of the circuit on the clock: select the \
                 knob and press Choose control"
            ),
        }
    }

    /// `Use measured taper`: the identified part's measured travel and taper replace the bound
    /// shaft's virtual control (Potentiometer, Custom).
    fn measure_shaft(&self, part: &str, travel: &str, taper: &str) -> String {
        let mut shaft = self.shaft.borrow_mut();
        let Some(bound) = shaft.as_mut() else {
            return "Use measured taper · no shaft is bound: press Bind shaft first".to_owned();
        };
        let measured = shaft::angle(travel)
            .and_then(|travel_deg| shaft::Taper::parse(part, travel_deg, taper));
        match measured {
            Ok(taper) => {
                bound.measure(taper);
                format!("Shaft {}", bound.text())
            }
            Err(why) => format!("Use measured taper refused · {why}"),
        }
    }

    /// `Compare held-out`: the held-out readings against the measured taper's predictions, the
    /// track and supply typed as `10000 Ω, 5 V`, within 1 mV.
    fn compare_shaft(&self, observed: &str, track_and_supply: &str) -> String {
        let parsed = (|| -> Result<(Vec<shaft::Observation>, f64, f64), String> {
            let observations = shaft::observations(observed)?;
            let (track, supply) = track_and_supply
                .split_once(',')
                .ok_or("write the track and the supply, such as 10000 Ω, 5 V")?;
            let number = |t: &str, unit: &str| {
                t.trim()
                    .trim_end_matches(unit)
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or_else(|| format!("{t:?} is no positive value in {unit}"))
            };
            Ok((observations, number(track, "Ω")?, number(supply, "V")?))
        })();
        let (observations, track, supply) = match parsed {
            Ok(p) => p,
            Err(why) => return format!("Compare held-out refused · {why}"),
        };
        let shaft = self.shaft.borrow();
        let Some(bound) = shaft.as_ref() else {
            return "Compare held-out · no shaft is bound: press Bind shaft first".to_owned();
        };
        match bound.compare(&observations, track, supply, 1e-3) {
            Ok(held) => format!(
                "Compare held-out · {} observation(s), worst {:.3} mV · {} · {}",
                held.count,
                held.worst_v * 1e3,
                if held.passed {
                    "within 1 mV"
                } else {
                    "beyond 1 mV: the measured taper does not hold"
                },
                shaft::UNVERIFIED
            ),
            Err(why) => format!("Compare held-out refused · {why}"),
        }
    }

    /// `Reverse mating` and `Review direction` on the bound shaft.
    fn shaft_mating(&self, review: bool) -> String {
        match self.shaft.borrow_mut().as_mut() {
            None => "No shaft is bound: press Bind shaft first".to_owned(),
            Some(bound) => {
                if review {
                    bound.review();
                } else {
                    bound.reverse();
                }
                format!("Shaft {}", bound.text())
            }
        }
    }

    /// `Shaft turn`: the bound shaft to `text` degrees, its fraction applied on the clock, or the
    /// missing coverage shown at a stop the model cannot solve.
    fn turn_shaft(&self, w: &mut World, text: &str) -> String {
        let Some(bound) = self.shaft.borrow().clone() else {
            return "Shaft turn · no shaft is bound, so turning the knob body changes nothing \
                    electrical: press Bind shaft first"
                .to_owned();
        };
        let degrees = match shaft::angle(text) {
            Ok(d) => d,
            Err(why) => return format!("Shaft turn · {why}"),
        };
        let range = {
            let run = self.run.borrow();
            run.controls()
                .iter()
                .find(|c| c.name == bound.control && c.owner == bound.owner)
                .and_then(|c| c.turn.as_ref().map(|t| (t.min, t.max)))
        };
        let Some((min, max)) = range else {
            return format!(
                "Shaft turn · {} is no longer a control of the circuit on the clock",
                bound.control
            );
        };
        if (0.0..=bound.travel_deg).contains(&degrees){w.set(self.body_degrees,degrees);}
        match bound.turn(degrees, min, max) {
            Err(why) => {
                w.set(self.shaft_note,Arc::from(why.as_str()));
                format!("Shaft turn · {why}")
            },
            Ok(shaft::Turned::Uncovered { fraction, min, max }) => {
                let why=shaft::uncovered(degrees, fraction, min, max);
                w.set(self.shaft_note,Arc::from(why.as_str()));
                format!("Shaft turn · {why}")
            }
            Ok(shaft::Turned::Fraction(fraction)) => format!(
                "Shaft turn · {degrees}° is {fraction} of travel · {}",
                self.typed(w, &bound.control, Value::Real(fraction))
            ),
        }
    }

    /// The knob shows where the chosen control now stands, without applying anything.
    fn follow_knob(&self, w: &mut World) {
        let name = self.chosen.borrow().clone();
        let scale = {
            let run = self.run.borrow();
            match (
                run.controls().iter().find(|c| c.name == name).map(|c| c.rest),
                run.setting(&name),
            ) {
                (Some(Value::Real(rest)), Some(Value::Real(now))) if rest != 0. => {
                    knob_range().snap(now / rest)
                }
                _ => None,
            }
        };
        if let Some(scale) = scale {
            self.last_scale.set(scale);
            w.set(self.scale, scale);
        }
    }

    /// `Toggle switch`: the chosen switch to its other state, on the clock.
    fn toggle(&self, w: &mut World) -> String {
        if let Err(why) = self.run.borrow_mut().catch_up() { return why; }
        let name = self.chosen.borrow().clone();
        let said = {
            let mut run = self.run.borrow_mut();
            match run.controls().iter().find(|c| c.name == name).cloned() {
                None => format!(
                    "Toggle switch · {name} is not a control of the circuit on the clock: select \
                     a switch and press Choose control"
                ),
                Some(c) => match run.setting(&name) {
                    Some(Value::Bool(closed)) => {
                        match run.apply(&name, Value::Bool(!closed), clock::TOGGLE) {
                            Ok(a) => applied(&c, &a),
                            Err(why) => why,
                        }
                    }
                    _ => format!(
                        "Toggle switch · {name} is not a switch: turn the knob or type its \
                         Control setting"
                    ),
                },
            }
        };
        self.restate_run(w);
        said
    }

    /// `Momentary press`: the chosen control held for `duration` on the run's clock — a switch at
    /// its other state, a value control at the typed `setting` — then released. Both edges are
    /// inputs of the experiment; neither is a setting it keeps or a change of the design.
    fn momentary(&self, duration: &str, setting: &str) -> String {
        let hold = match lince_ailuros_project::bench::parse_quantity(duration) {
            Ok(q) if q.unit == "s" && q.value.is_finite() && q.value > 0. => {
                (q.value * 1e9).round() as u64
            }
            Ok(q) => {
                return format!(
                    "Press duration · {} is not a positive time; type it as 100 ms",
                    q.text
                );
            }
            Err(e) => return format!("Press duration · {e}"),
        };
        let name = self.chosen.borrow().clone();
        let is_switch = self
            .run
            .borrow()
            .controls()
            .iter()
            .find(|c| c.name == name)
            .is_some_and(|c| c.setting == Setting::Closed);
        let pressed = if is_switch {
            None
        } else {
            match self.typed_setting(setting) {
                Ok((_, value, _)) => Some(value),
                Err(why) => return format!("Momentary press · {why}"),
            }
        };
        let mut run = self.run.borrow_mut();
        let control = run.controls().iter().find(|c| c.name == name).cloned();
        match (run.momentary(&name, pressed, hold), control) {
            (Ok((press, release)), Some(c)) => format!(
                "Momentary press · {name} held at {} from {} · µ{}, released on the clock at {} · \
                 µ{}; it stays in the experiment, never in the design",
                c.said(press.value),
                clock::seconds(press.stamp.time),
                press.stamp.micro,
                clock::seconds(release.time),
                release.micro
            ),
            (Ok(_), None) => format!("Momentary press · {name} pressed"),
            (Err(why), _) => format!("Momentary press · {why}"),
        }
    }

    /// `Transfer state`: resume a paused run in the compiled topology with the clock's own state,
    /// where that is valid; the meter is attached again to the carried groups.
    fn transfer(&self) -> String {
        let said = {
            let mut live = self.live.borrow_mut();
            match live.as_mut() {
                Ok(live) => self.run.borrow_mut().transfer(live),
                Err(why) => Err(format!(
                    "No state transfer: the edited circuit cannot be solved: {why}"
                )),
            }
        };
        // A carried group holds no probe: the meter is attached again on the next solve.
        *self.observed_for.borrow_mut() = None;
        match said {
            Ok(text) => format!("Transfer state · {text}"),
            Err(why) => format!("Transfer state · {why}"),
        }
    }

    /// Commit the meter's sample and say it: the value first, where it is, and what it is of. A
    /// reading that fails keeps the last valid one, marked stale.
    fn commit_meter(&self, read: Result<f64, String>, live: &Live, choice: Which) -> String {
        let inputs = format!(
            "{} · {choice} · revision {} · probe {}",
            live.observed().unwrap_or_default(),
            live.revision,
            match self.load_ohms.get() {
                Some(ohms) => format!("{ohms} Ω input resistance"),
                None => "ideal".to_owned(),
            }
        );
        let mut kept = self.kept.borrow_mut();
        match kept.meter(read) {
            Ok(v) => {
                kept.inputs = Some(inputs.clone());
                format!("{v:.6} V · {inputs}")
            }
            Err(text) => text,
        }
    }

    /// The Castle's `Shaft angle`, the knob body's own: through the bound shaft when there is
    /// one, and otherwise nothing electrical changes.
    pub(crate) fn knob_body(&self, w: &mut World, degrees: f64) -> String {
        if self.shaft.borrow().is_none() {
            if !(0.0..=shaft::TRAVEL_DEG).contains(&degrees){
                return "The free knob travels between 0° and 270°.".into();
            }
            w.set(self.body_degrees,degrees);
            return format!(
                "the knob body turned to {degrees}°: no shaft is bound, so nothing electrical \
                 changes"
            );
        }
        self.turn_shaft(w, &format!("{degrees}°"))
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
    /// The inputs the last valid meter sample answered: where, which implementation, the
    /// circuit's revision and the probe. A stale value is said with them.
    inputs: Option<String>,
}

impl Kept {
    fn new() -> Kept {
        Kept {
            meter: Reading::Unavailable,
            supply: Reading::Unavailable,
            which: None,
            asked: None,
            inputs: None,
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
            self.inputs = None;
            self.asked = Some(question.clone());
        }
    }

    /// Commit the meter's reading: its value, or why not with the last valid value stale and
    /// the inputs it answered.
    fn meter(&mut self, read: Result<f64, String>) -> Result<f64, String> {
        let committed = commit(&mut self.meter, read, "V");
        if let (Err(text), Some(inputs), Reading::Stale { .. }) =
            (&committed, &self.inputs, self.meter)
        {
            return Err(format!("{text}, answering {inputs}"));
        }
        committed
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
    bench.shown_in.set(Some(item));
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

        clock_controls(w, item, body, bench);
        if let Some(v) = &castle {
            behavior::controls(w,body,v,bench);
            knob::controls(w,body,v,bench);
            portable::controls(w,body,v,bench);
        }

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
    // The run on the clock: where it stands, the control the knob turns, the last control
    // applied, the last gesture with its samples, and the journal.
    let (clocked, controlled, said, gesture, journal) = (
        bench.clock,
        bench.controlled,
        bench.said,
        bench.gesture,
        bench.journal,
    );
    selectable(w, body, "Bench run", move |w| w.get(clocked));
    selectable(w, body, "Controlled", move |w| w.get(controlled));
    selectable(w, body, "Control result", move |w| w.get(said));
    selectable(w, body, "Last gesture", move |w| w.get(gesture));
    selectable(w, body, "Control journal", move |w| w.get(journal));
    // Keeping up (Workbench, "Keep the UI responsive during costly solves"): the four times apart,
    // and from each accepted input to its presented reading.
    let (timing, latency) = (bench.timing, bench.latency);
    selectable(w, body, "Bench timing", move |w| w.get(timing));
    selectable(w, body, "Bench latency", move |w| w.get(latency));
    body
}

/// The controls on the clock (Workbench, "Schedule controls on the common simulation clock").
///
/// - `Choose control` points the knob, the typed setting and the momentary press at the selected
///   part's control, or at the supply's setpoint with nothing selected.
/// - `Bench control` is the knob: a fraction of the control's design value. A pointer gesture is
///   one [`clock::Gesture`] from press to release, every sample it applied stamped on the clock;
///   each keyboard step is a gesture of one sample.
/// - `Control setting` takes a typed value with its unit: Enter shows the parsed quantity, Enter
///   again with the same text applies it.
/// - `Toggle switch` flips a switch's state; `Momentary press` holds the control for `Press
///   duration` and releases it on the clock. A momentary input stays in the experiment.
/// - `Adopt setting` makes the last gesture's final value one design change; `Transfer state` and
///   `Reset bench run` resume a run a structural edit paused.
fn clock_controls(w: &mut World, item: ItemId, body: NodeIdx, bench: &Rc<Bench>) {
    let which = bench.which;
    let said = bench.said;
    let row = look::wrap_row(w, body);
    let chooser = bench.clone();
    look::button(w, row, "Choose control", move |w| {
        let text = chooser.choose(w, item);
        w.set(said, Arc::from(text));
    });
    let def = knob_range();
    if let Some(track) = slider(w, row, "Bench control", def.clone(), bench.scale) {
        // The pointer's gesture: its press opens it, each move applies one sample on the clock
        // before the thumb shows it, its release closes it.
        let taken = w
            .rows
            .handlers
            .get_mut(&track)
            .and_then(|h| h.value.take());
        if let Some((spec, inner)) = taken {
            let knob = bench.clone();
            let wrapped: ValueHandler = Rc::new(
                move |w: &mut World, node: NodeIdx, fraction: [f32; 2], phase: ValuePhase| {
                if matches!(phase, ValuePhase::Begin) {
                    let name = knob.chosen.borrow().clone();
                    knob.run.borrow_mut().begin(&name);
                }
                if let Some(scale) = def.at(f64::from(fraction[0]))
                    && scale != knob.last_scale.get()
                {
                    knob.turn(w, scale, clock::POINTER);
                }
                inner(w, node, fraction, phase);
                if matches!(phase, ValuePhase::End) {
                    knob.run.borrow_mut().end();
                    knob.restate_run(w);
                }
                },
            );
            if let Some(handlers) = w.rows.handlers.get_mut(&track) {
                handlers.value = Some((spec, wrapped));
            }
        }
        // A keyboard or wheel step moves the knob's value without the pointer: one sample.
        let stepped = bench.clone();
        let scale = bench.scale;
        w.effect(move |w| {
            let now = w.get(scale);
            if now != stepped.last_scale.get() {
                stepped.turn(w, now, clock::KEYBOARD);
            }
        });
    }

    let typed_row = look::wrap_row(w, body);
    let setting = look::input(
        w,
        typed_row,
        LayoutStyle::default().w(Sizing::Fixed(110.)),
        "Control setting",
        "5 V",
        32,
    );
    // Keep the matching voltage in view beside the edit even when the
    // full instrument section is below the fold. Both read the same signal.
    let readout = w.node(
        typed_row,
        lince_content::rows::NodeKind::Box,
        look::column_layout().w(Sizing::Fixed(156.)),
        lince_content::style::Visual::NONE,
    );
    let meter = bench.meter;
    crate::driver::ailuros_project::value(w, readout, "Control reading", move |w| w.get(meter));
    // The text last shown for a control: Enter applies only what the previous Enter showed.
    let shown: Rc<RefCell<Option<(String, String)>>> = Rc::default();
    {
        let typed = bench.clone();
        let shown = shown.clone();
        look::on_submit(w, setting, move |w| {
            let text = look::field_text(w, setting);
            let said_now = match typed.typed_setting(&text) {
                Err(why) => {
                    shown.replace(None);
                    why
                }
                Ok((name, value, quantity)) => {
                    let now = (name.clone(), text.trim().to_owned());
                    if shown.borrow().as_ref() != Some(&now) {
                        shown.replace(Some(now));
                        format!(
                            "Control setting · {name}: {} is {quantity} · shown, not applied: \
                             press Enter again to apply it on the clock",
                            text.trim()
                        )
                    } else {
                        shown.replace(None);
                        typed.typed(w, &name, value)
                    }
                }
            };
            w.set(said, Arc::from(said_now));
            retouch(w, which);
        });
    }
    let toggled = bench.clone();
    look::button(w, typed_row, "Toggle switch", move |w| {
        let text = toggled.toggle(w);
        w.set(said, Arc::from(text));
        retouch(w, which);
    });
    let duration = look::input(
        w,
        typed_row,
        LayoutStyle::default().w(Sizing::Fixed(90.)),
        "Press duration",
        "100 ms",
        32,
    );
    let pressed = bench.clone();
    look::button(w, typed_row, "Momentary press", move |w| {
        let held = look::field_text(w, duration);
        let value = look::field_text(w, setting);
        let text = pressed.momentary(&held, &value);
        pressed.align_bound(w);
        w.set(said, Arc::from(text));
        retouch(w, which);
    });

    // The shaft (Potentiometer, `shaft_binding`): bound explicitly, turned in degrees.
    let shaft_row = look::wrap_row(w, body);
    let bind = bench.clone();
    look::button(w, shaft_row, "Bind shaft", move |w| {
        let text = bind.bind_shaft(w);
        w.set(said, Arc::from(text));
    });
    for (label, review) in [("Reverse mating", false), ("Review direction", true)] {
        let mating = bench.clone();
        look::button(w, shaft_row, label, move |w| {
            let text = mating.shaft_mating(review);
            mating.align_bound(w);
            w.set(said, Arc::from(text));
        });
    }
    let turn = look::input(
        w,
        shaft_row,
        LayoutStyle::default().w(Sizing::Fixed(90.)),
        "Shaft turn",
        "135°",
        16,
    );
    {
        let turning = bench.clone();
        look::on_submit(w, turn, move |w| {
            let text = look::field_text(w, turn);
            let said_now = turning.turn_shaft(w, &text);
            w.set(said, Arc::from(said_now));
            retouch(w, which);
        });
    }

    // Custom: the measured part replaces the virtual control, checked on held-out readings.
    let measured_row = look::wrap_row(w, body);
    let field = |w: &mut World, name: &str, initial: &str, width: f32| {
        look::input(
            w,
            measured_row,
            LayoutStyle::default().w(Sizing::Fixed(width)),
            name,
            initial,
            200,
        )
    };
    let part = field(w, "Identified part", "", 120.);
    let travel = field(w, "Measured travel", "270°", 70.);
    let taper = field(w, "Measured taper", "", 200.);
    {
        let measuring = bench.clone();
        look::button(w, measured_row, "Use measured taper", move |w| {
            let text = measuring.measure_shaft(
                &look::field_text(w, part),
                &look::field_text(w, travel),
                &look::field_text(w, taper),
            );
            measuring.align_bound(w);
            w.set(said, Arc::from(text));
        });
    }
    let held = field(w, "Held-out observations", "", 220.);
    let track = field(w, "Track and supply", "10000 Ω, 5 V", 110.);
    {
        let comparing = bench.clone();
        look::button(w, measured_row, "Compare held-out", move |w| {
            let text =
                comparing.compare_shaft(&look::field_text(w, held), &look::field_text(w, track));
            w.set(said, Arc::from(text));
        });
    }

    let resume_row = look::wrap_row(w, body);
    let adopting = bench.clone();
    look::button(w, resume_row, "Adopt setting", move |w| {
        adopt(w, item, &adopting);
    });
    let transferring = bench.clone();
    look::button(w, resume_row, "Transfer state", move |w| {
        let text = transferring.transfer();
        transferring.align_bound(w);
        w.set(said, Arc::from(text));
        retouch(w, which);
    });
    let resetting = bench.clone();
    look::button(w, resume_row, "Reset bench run", move |w| {
        // The next compilation is fresh, and the run starts again on it from its initial state.
        resetting.fresh.set(true);
        *resetting.compiled_for.borrow_mut() = None;
        w.set(
            said,
            Arc::from("Reset bench run · the circuit compiles afresh and a new run starts at 0 s"),
        );
        retouch(w, which);
    });
}

/// `Adopt setting`: the last gesture's final value written to its part's sheet `Value` as one
/// edit through the session's guarded edit path, which one Undo reverts. The experiment's own
/// supply, a switch, and a gesture already adopted are refused ([`clock::Run::adoptable`]).
fn adopt(w: &mut World, item: ItemId, bench: &Rc<Bench>) {
    let said = bench.said;
    let Some(castle) = crate::driver::ailuros_project::view_of(w, item) else {
        return;
    };
    let Some(shared) = castle.shared(w) else {
        w.set(said, Arc::from("Adopt setting · open a project first"));
        return;
    };
    let offered = bench.run.borrow().adoptable();
    let prepared = offered.and_then(|(part, control, value, number)| {
        let Value::Real(v) = value else {
            return Err(format!("{} takes no value a sheet states", control.name));
        };
        let text = format!("{v} {}", control.unit());
        let session = shared.session.borrow();
        let (_, _, written) = typed_part_value(&session, &part, &text)?;
        let edit = part_value_edit(&session, &part, &written)?;
        Ok((part, number, text, written, edit))
    });
    let (part, number, text, written, edit) = match prepared {
        Ok(prepared) => prepared,
        Err(why) => {
            w.set(said, Arc::from(format!("Adopt setting · {why}")));
            return;
        }
    };
    let before = shared.session.borrow().generation();
    crate::driver::ailuros_project::apply_edit(w, &castle, &shared, "Adopt setting", edit);
    if shared.session.borrow().generation() == before {
        w.set(
            said,
            Arc::from("Adopt setting · the edit was refused; the setting stays in the experiment"),
        );
        return;
    }
    bench.run.borrow_mut().adopted(number);
    w.set(
        said,
        Arc::from(format!(
            "Adopt setting · {part} is now {written} on the sheet ({text}): gesture {number}'s \
             final setting as one design change · Undo reverts it"
        )),
    );
    bench.restate_run(w);
}

/// A component value shown before it is committed: the part, the text typed and the draft it was
/// read against. Enter commits it only while all three are still the same.
type Shown = (String, String, lince_ailuros_project::Generation);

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
                    if let Some(at) = live.binding_at(&terminal)
                        && let Some(model) = live.bindings().get(&at)
                        && let Some((_, parameter)) = model.definition.parameters.iter().find(|(_, p)| p.field.as_deref()==Some("Value"))
                    {
                        let (quantity, written, unit) = behavior::nominal(model,text,&parameter.unit)?;
                        let edit = part_property_edit(&session, &part, "Value", &written)?;
                        return Ok((part, unit, quantity, written, edit));
                    }
                    let (quantity, unit, written) = typed_part_value(&session, &part, text)?;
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

/// One accepted input of `control`, said: its value, accepted time and microstep.
fn applied(control: &clock::Control, accepted: &lince_kernel::master::Accepted) -> String {
    format!(
        "{} set to {} at {} · µ{} · {}",
        control.name,
        control.said(accepted.value),
        clock::seconds(accepted.stamp.time),
        accepted.stamp.micro,
        accepted.source
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Potentiometer line 70: a reversed port map, an unknown primitive or a refused setting
    /// leaves no fresh result. The last valid value stays, marked stale, with why and with the
    /// inputs it answered; a fresh valid value replaces both.
    #[test]
    fn a_failed_solve_keeps_the_last_result_with_its_inputs() {
        let mut kept = Kept::new();
        assert_eq!(
            kept.meter(Err("RV1 has no model".to_owned())),
            Err("RV1 has no model".to_owned()),
            "never a value before the first one"
        );
        assert_eq!(kept.meter(Ok(2.5)), Ok(2.5));
        kept.inputs = Some("J1.2 · as wired · revision r1 · probe ideal".to_owned());
        assert_eq!(
            kept.meter(Err("RV1 against Ailuros Model Pins 1=VIN,2=RET,3=SENSE: port 2".to_owned())),
            Err("RV1 against Ailuros Model Pins 1=VIN,2=RET,3=SENSE: port 2 · last valid \
                 2.500000 V, stale, answering J1.2 · as wired · revision r1 · probe ideal"
                .to_owned())
        );
        assert_eq!(kept.meter(Ok(2.0)), Ok(2.0));
    }
}
