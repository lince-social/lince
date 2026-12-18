//! The experiment's controls, mountable in the Ailuros Project Castle.
//!
//! The names are the Castle's accessible-control contract: the buttons `As drawn`, `As wired`,
//! `As routed`, `Attach meter`, `Detach meter`, `Attach scope`, `Run simulation`, `Run`,
//! `Start run` and `Stop`; the inputs `Probe load` and `Component value`; the labels `Meter
//! reading`, `Supply current`, `Run status` and `Last valid result`.
//!
//! **One bench per session, however many views.** [`Bench`] is the session's: the editable
//! experiment, the one solve that answers the readings, the run in flight and who owns it, all
//! made once in the root scope when the session opens. [`view`] only draws controls over it and
//! labels that read its signals, so opening another view of the session adds no solver and no
//! worker, and closing a view cancels nothing: a run belongs to the session, and the view that
//! started it is its owner until the Castle hands it on (the owner cell [`Bench::new`] is given is
//! the session's own).
//!
//! Four rules the bench keeps, each visible in the code below:
//!
//! - **`Run` renders the plan; `Start run` starts it.** Pressing `Run` calls
//!   [`lince_network_instruments::Experiment::check`] and shows the plan. Nothing runs until
//!   `Start run`.
//! - **A stale result is kept, not deleted.** `Run status` and `Last valid result` are two labels,
//!   and the second never replaces the first. Staleness is decided by
//!   [`lince_network_instruments::Results::reproduces`].
//! - **A cancelled run adopts nothing.** `Stop` advances a serial, so a reply that lands
//!   afterwards is rejected and [`Editable::adopt`] is never reached for it.
//! - **A loaded meter changes the circuit once.** `Attach meter` sets the probe's input
//!   resistance and the design revision is reported beside the reading, so an edit to the sheet
//!   would be visible immediately.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;

use super::circuit::{Which, value};
use super::editable::{Editable, METER, SUPPLY};
use crate::driver::named_nets::graph::pin_text;

/// The longest a held run waits for its release before it goes on by itself, so a case that
/// fails before releasing it never leaves a thread waiting for good.
const HOLD_LIMIT: Duration = Duration::from_secs(60);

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

/// The bench of one session: one editable experiment, one solve, one run in flight and its owner.
///
/// Made once per session in the root scope ([`Bench::new`]), never per view. Every view's labels
/// read these signals, and every view's controls act on this one experiment.
pub struct Bench {
    editable: Rc<RefCell<Result<Editable, String>>>,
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
    /// How many times the session's circuit was solved for its readings. A read-only counter:
    /// it is what shows that another view adds no solve.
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
    /// The session's bench, made in `root` so it outlives every view: the experiment, its signals
    /// and the one effect that solves the readings when the implementation or an instrument
    /// changes.
    pub fn new(w: &mut World, root: ScopeId, owner: Rc<Cell<Option<ItemId>>>) -> Rc<Bench> {
        let bench = w.within(root, |w| {
            Rc::new(Bench {
                editable: Rc::new(RefCell::new(Editable::divider())),
                serial: Rc::new(Cell::new(0)),
                which: w.signal(Which::default()),
                meter: w.signal(Arc::<str>::from("not attached")),
                supply: w.signal(Arc::<str>::from("not attached")),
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

    /// The one solve: the readings of the selected implementation, and its findings.
    fn solve(&self, w: &mut World) {
        let choice = w.get(self.which);
        let (reading, current, solved) = {
            let mut borrowed = self.editable.borrow_mut();
            match borrowed.as_mut() {
                Ok(editable) => {
                    editable.which = choice;
                    let answered = match editable.restate().and_then(|()| editable.readings()) {
                        Ok(readings) => {
                            let find = |name: &str| {
                                readings
                                    .iter()
                                    .find(|m| m.name == name)
                                    .map(|m| (m.value, m.unit))
                            };
                            (
                                find(METER).map_or_else(
                                    || "not attached".to_string(),
                                    |(v, unit)| {
                                        format!(
                                            "{v:.6} {unit} · {choice} · revision {} · probe {}",
                                            editable.document.revision(),
                                            match editable.load_ohms {
                                                Some(ohms) => format!("{ohms} Ω input resistance"),
                                                None => "ideal".to_string(),
                                            }
                                        )
                                    },
                                ),
                                find(SUPPLY).map_or_else(
                                    || "not attached".to_string(),
                                    |(v, unit)| format!("{v:.6} {unit}"),
                                ),
                            )
                        }
                        Err(why) => (why.clone(), why),
                    };
                    (answered.0, answered.1, true)
                }
                Err(why) => (why.clone(), why.clone(), false),
            }
        };
        if solved {
            let n = w.peek(self.solves).unwrap_or(0);
            w.set(self.solves, n.wrapping_add(1));
        }
        w.set(self.meter, Arc::from(reading));
        w.set(self.supply, Arc::from(current));
        // The selected implementation's own findings, said at the terminals a builder picked: an
        // As wired fault is found where it is, without changing the intended circuit.
        let (found, each) = {
            let borrowed = self.editable.borrow();
            match borrowed.as_ref() {
                Ok(editable) => match super::circuit::diagnose(
                    &editable.document,
                    choice,
                    editable.prototype.as_ref(),
                ) {
                    Ok(found) if found.is_empty() => (format!("{choice} · no finding"), found),
                    Ok(found) => (format!("{choice} · {}", found.join(" · ")), found),
                    Err(why) => (format!("{choice} · not checked: {why}"), Vec::new()),
                },
                Err(why) => (why.clone(), Vec::new()),
            }
        };
        w.set(self.findings, Arc::from(found));
        w.set(self.each, Rc::new(each));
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
}

/// The experiment's controls over the session's `bench`. Nothing here solves or runs on its own:
/// a second view of the session draws the same labels over the same signals.
pub fn view(w: &mut World, item: ItemId, parent: NodeIdx, bench: &Rc<Bench>) -> NodeIdx {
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
            "1k",
            32,
        );
        let attach = bench.editable.clone();
        look::button(w, instruments, "Attach meter", move |w| {
            let text = look::field_text(w, load);
            let ohms = if text.is_empty() { None } else { value(&text) };
            if !text.is_empty() && ohms.is_none_or(|v| v <= 0.) {
                w.set(
                    status,
                    Arc::from(format!("{text:?} is not a positive input resistance")),
                );
                return;
            }
            if let Ok(editable) = attach.borrow_mut().as_mut() {
                editable.load_ohms = ohms;
            }
            retouch(w, which);
        });
        let detach = bench.editable.clone();
        look::button(w, instruments, "Detach meter", move |w| {
            if let Ok(editable) = detach.borrow_mut().as_mut() {
                editable.load_ohms = None;
            }
            retouch(w, which);
        });
        let scope = bench.editable.clone();
        look::button(w, instruments, "Attach scope", move |w| {
            if let Ok(editable) = scope.borrow_mut().as_mut() {
                editable.scope = !editable.scope;
            }
            retouch(w, which);
        });

        let edits = look::wrap_row(w, body);
        let component = look::input(
            w,
            edits,
            LayoutStyle::default().w(Sizing::Fixed(110.)),
            "Component value",
            "1k",
            32,
        );
        let edited = bench.editable.clone();
        look::on_submit(w, component, move |w| {
            let text = look::field_text(w, component);
            let said = {
                let mut borrowed = edited.borrow_mut();
                match borrowed.as_mut() {
                    Ok(editable) => match editable.set_value(&text) {
                        Ok(()) => {
                            let stale = editable.stale();
                            format!(
                                "R2 is now {text} · revision {} · {} earlier result{} stale and \
                                 still readable",
                                editable.document.revision(),
                                stale.len(),
                                if stale.len() == 1 { "" } else { "s" }
                            )
                        }
                        Err(why) => why,
                    },
                    Err(why) => why.clone(),
                }
            };
            w.set(status, Arc::from(said));
            retouch(w, which);
        });

        let runs = look::wrap_row(w, body);
        let checked = bench.editable.clone();
        look::button(w, runs, "Run simulation", move |w| {
            let borrowed = checked.borrow();
            let text = match borrowed.as_ref() {
                Ok(editable) => describe(editable),
                Err(why) => why.clone(),
            };
            w.set(status, Arc::from(text));
        });
        let planned = bench.editable.clone();
        look::button(w, runs, "Run", move |w| {
            let borrowed = planned.borrow();
            let text = match borrowed
                .as_ref()
                .map_err(String::clone)
                .and_then(|e| e.plan())
            {
                Ok((plan, experiment, _)) => format!(
                    "planned · {} candidate{} · {} samples · {} unknowns · at most {} solver steps \
                     · {} assertion{} · nothing has started",
                    plan.candidates.len(),
                    if plan.candidates.len() == 1 { "" } else { "s" },
                    plan.samples,
                    plan.unknowns,
                    plan.steps,
                    experiment.assertions.len(),
                    if experiment.assertions.len() == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
                Err(why) => format!("cannot run · {why}"),
            };
            w.set(status, Arc::from(text));
        });
        let started = bench.clone();
        look::button(w, runs, "Start run", move |w| {
            let generation = started.serial.get().wrapping_add(1);
            started.serial.set(generation);
            let prepared = {
                let borrowed = started.editable.borrow();
                borrowed
                    .as_ref()
                    .map_err(String::clone)
                    .and_then(|e| e.plan())
            };
            let (_, experiment, instrumented) = match prepared {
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
            let circuit = instrumented.circuit.clone();
            let ran = experiment.clone();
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
                    // The borrow is released before any signal is written, so nothing a label
                    // recomputes can re-enter the experiment while it is being adopted.
                    let (said, valid) = match result {
                        Ok(results) => {
                            let digest = results.digest();
                            let mut borrowed = landing.editable.borrow_mut();
                            match borrowed.as_mut() {
                                Ok(editable) => {
                                    editable.study.recipe.experiment = experiment;
                                    match editable.adopt(false, results) {
                                        Ok(()) => (
                                            format!("completed · digest {digest:016x}"),
                                            Some(format!(
                                                "digest {digest:016x} on revision {} · current",
                                                editable.document.revision()
                                            )),
                                        ),
                                        Err(why) => (why, None),
                                    }
                                }
                                Err(why) => (why.clone(), None),
                            }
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

/// Nudge the implementation signal so every reading recomputes after an instrument change.
///
/// Setting a signal to its own value is a no-op, so the effect is re-run by writing the value
/// through `set_always`: the inputs did not change, the circuit did.
fn retouch(w: &mut World, which: Signal<Which>) {
    let choice = w.peek(which).unwrap_or_default();
    w.set_always(which, choice);
}

/// What the selected implementation compiles to, in one line.
fn describe(editable: &Editable) -> String {
    let (circuit, _, unsupported) = match editable.compiled() {
        Ok(compiled) => compiled,
        Err(why) => return format!("cannot compile · {why}"),
    };
    let design = editable.document.design();
    let blocked: Vec<String> = unsupported
        .iter()
        .map(|u| {
            format!(
                "{} is {} and blocks {}",
                pin_text(design, u.pin),
                u.kind,
                u.analyses.join(", ")
            )
        })
        .collect();
    format!(
        "{} · {} element{} · {}",
        circuit.name,
        circuit.elements.len(),
        if circuit.elements.len() == 1 { "" } else { "s" },
        if blocked.is_empty() {
            "every model is supported".to_string()
        } else {
            blocked.join("; ")
        }
    )
}
