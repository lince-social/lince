//! The experiment's controls, mountable in the Ailuros Project Castle.
//!
//! The names are the Castle's accessible-control contract: the buttons `As drawn`, `As wired`,
//! `As routed`, `Attach meter`, `Detach meter`, `Attach scope`, `Run simulation`, `Run`,
//! `Start run` and `Stop`; the inputs `Probe load` and `Component value`; the labels `Meter
//! reading`, `Supply current`, `Run status` and `Last valid result`.
//!
//! Four rules this view keeps, each visible in the code below:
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
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;

use super::circuit::{Which, value};
use super::editable::{Editable, METER, SUPPLY};
use crate::driver::named_nets::graph::pin_text;

/// The experiment's controls. `which` is the shared implementation choice, so the `As drawn`,
/// `As wired` and `As routed` buttons live here and every other view reads the same signal.
pub fn view(w: &mut World, item: ItemId, parent: NodeIdx, which: Signal<Which>) -> NodeIdx {
    let body = look::column(w, parent, look::CASTLE_GAP);
    let meter = w.signal(Arc::<str>::from("not attached"));
    let supply = w.signal(Arc::<str>::from("not attached"));
    let status = w.signal(Arc::<str>::from("no plan yet"));
    let findings = w.signal(Arc::<str>::from("not checked yet"));
    let last = w.signal(Arc::<str>::from("no result yet"));
    let editable = Rc::new(RefCell::new(Editable::divider()));
    let serial = Rc::new(Cell::new(0u64));

    // Closing the view cancels: a reply that lands afterwards finds a newer serial and is
    // rejected, so nothing is adopted on behalf of a view that is gone.
    let cancel = serial.clone();
    w.on_cleanup(move |_| cancel.set(cancel.get().wrapping_add(1)));

    // The readings follow the selected implementation.
    let follow = editable.clone();
    w.effect(move |w| {
        let choice = w.get(which);
        let (reading, current) = {
            let mut borrowed = follow.borrow_mut();
            match borrowed.as_mut() {
                Ok(editable) => {
                    editable.which = choice;
                    match editable.restate().and_then(|()| editable.readings()) {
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
                    }
                }
                Err(why) => (why.clone(), why.clone()),
            }
        };
        w.set(meter, Arc::from(reading));
        w.set(supply, Arc::from(current));
        // The selected implementation's own findings, said at the terminals a builder picked: an
        // As wired fault is found where it is, without changing the intended circuit.
        let found = {
            let borrowed = follow.borrow();
            match borrowed.as_ref() {
                Ok(editable) => match super::circuit::diagnose(
                    &editable.document,
                    choice,
                    editable.prototype.as_ref(),
                ) {
                    Ok(found) if found.is_empty() => format!("{choice} · no finding"),
                    Ok(found) => format!("{choice} · {}", found.join(" · ")),
                    Err(why) => format!("{choice} · not checked: {why}"),
                },
                Err(why) => why.clone(),
            }
        };
        w.set(findings, Arc::from(found));
    });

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
        let attach = editable.clone();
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
        let detach = editable.clone();
        look::button(w, instruments, "Detach meter", move |w| {
            if let Ok(editable) = detach.borrow_mut().as_mut() {
                editable.load_ohms = None;
            }
            retouch(w, which);
        });
        let scope = editable.clone();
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
        let edited = editable.clone();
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
        let checked = editable.clone();
        look::button(w, runs, "Run simulation", move |w| {
            let borrowed = checked.borrow();
            let text = match borrowed.as_ref() {
                Ok(editable) => describe(editable),
                Err(why) => why.clone(),
            };
            w.set(status, Arc::from(text));
        });
        let planned = editable.clone();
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
        let started = editable.clone();
        let dispatch = serial.clone();
        look::button(w, runs, "Start run", move |w| {
            let generation = dispatch.get().wrapping_add(1);
            dispatch.set(generation);
            let prepared = {
                let borrowed = started.borrow();
                borrowed
                    .as_ref()
                    .map_err(String::clone)
                    .and_then(|e| e.plan())
            };
            let (_, experiment, instrumented) = match prepared {
                Ok(ready) => ready,
                Err(why) => {
                    w.set(status, Arc::from(format!("cannot run · {why}")));
                    return;
                }
            };
            w.set(status, Arc::from("running"));
            let serial = dispatch.clone();
            let adopting = started.clone();
            let circuit = instrumented.circuit.clone();
            let ran = experiment.clone();
            crate::study_waiter::wait(
                w,
                move || ran.run(&circuit).map_err(|r| r.to_string()),
                move |w, result| {
                    // A reply from a run the builder stopped, or from a view that has closed,
                    // finds a newer serial: it is read and dropped, and adopts nothing.
                    if serial.get() != generation {
                        w.set(
                            status,
                            Arc::from("cancelled · the reply was rejected and nothing was adopted"),
                        );
                        return;
                    }
                    // The borrow is released before any signal is written, so nothing a label
                    // recomputes can re-enter the experiment while it is being adopted.
                    let (said, valid) = match result {
                        Ok(results) => {
                            let digest = results.digest();
                            let mut borrowed = adopting.borrow_mut();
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
                    w.set(status, Arc::from(said));
                    if let Some(valid) = valid {
                        w.set(last, Arc::from(valid));
                    }
                },
            );
        });
        let stopped = serial.clone();
        look::button(w, runs, "Stop", move |w| {
            stopped.set(stopped.get().wrapping_add(1));
            w.set(
                status,
                Arc::from("cancelled · nothing is adopted from a cancelled run"),
            );
        });
    }

    look::status(w, body, "Meter reading", move |w| w.get(meter));
    look::status(w, body, "Supply current", move |w| w.get(supply));
    look::status(w, body, "Circuit findings", move |w| w.get(findings));
    look::status(w, body, "Run status", move |w| w.get(status));
    look::status(w, body, "Last valid result", move |w| w.get(last));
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
