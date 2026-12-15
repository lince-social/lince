//! Laboratory experiment editor. The coordinator owns the live draft and runs outside
//! Content. Only bounded text and explicit commands cross this view's channel.
mod control;
mod inventory;
mod preferences;
mod studio;
use lince_laboratory::geist::{
    goals::{Edit, Method, Product},
    learning::feedback::Preference,
};
mod view;
pub(crate) use view::proxy;

use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use lince_worker::Cancel;
use std::sync::{Arc, mpsc};
use std::{cell::RefCell, rc::Rc};
use studio::{Action, Choice, Studio};
use tokio::sync::watch;

#[derive(Clone)]
struct Stop {
    cancel: Arc<Cancel>,
    provider: watch::Sender<bool>,
    progress: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

impl Stop {
    fn stop(&self) {
        self.provider.send_replace(true);
        self.cancel.cancel();
    }
}

struct Control(RefCell<Option<Stop>>);

pub(super) fn stop(w: &World) -> bool {
    if let Some(control) = w.ext::<Control>()
        && let Some(stop) = control.0.borrow().as_ref()
    {
        stop.stop();
        return true;
    }
    false
}

pub(super) fn show(
    w: &mut World,
    page: NodeIdx,
    header: lince_content::reactive::Signal<Arc<str>>,
) {
    crate::geist::composer(w, page, None);
    let Some(folder) = w.ext::<super::bench_castle::Folder>() else {
        look::paragraph(
            w,
            page,
            look::BODY,
            look::INK,
            super::bench_castle::NO_FOLDER,
        );
        return;
    };
    let dir = folder.0.join("geist");
    let backend = w
        .ext::<super::furnish_room::live::Setup>()
        .map(|s| s.0.clone());
    let control = Rc::new(Control(RefCell::new(None)));
    w.set_ext(control.clone());
    let close = control.clone();
    w.on_cleanup(move |_| {
        if let Some(job) = close.0.borrow_mut().take() {
            job.stop();
        }
    });
    let status = w.signal(Arc::<str>::from(
        "Select a study, inspect the offer, then run a private trial.",
    ));
    let source = w.signal(Arc::<str>::from(""));
    let busy = w.signal(false);
    let interruptible = w.signal(false);
    let generation = w.signal(0u64);
    let controls = look::column(w, page, 4.);
    let picture = view::build(w, page);
    let poster = w.poster();
    // A pending boundary pause leaves room for a superseding edit. Cancellation
    // still has its own signal even if both coordinator slots are occupied.
    let (tx, rx) = mpsc::sync_channel::<(Action, Stop, u64)>(2);
    let worker = std::thread::Builder::new()
        .name("geist-coordinator".into())
        .spawn(move || {
            let mut studio = Studio::new(dir, backend);
            while let Ok((action, stop, ticket)) = rx.recv() {
                let update = matches!(
                    action,
                    Action::Control(_)
                        | Action::Run
                        | Action::Pause
                        | Action::Epoch
                        | Action::Vote(_)
                        | Action::Compare
                        | Action::Select(_)
                        | Action::Next
                        | Action::Reopen
                        | Action::Patch(_)
                        | Action::Edit(_)
                        | Action::Ramp { .. }
                        | Action::Source(_)
                        | Action::UseHand
                        | Action::TuneRule { .. }
                        | Action::SetLimits { .. }
                        | Action::Fiote { .. }
                        | Action::Discard
                        | Action::Restrict
                        | Action::All
                        | Action::Observe
                        | Action::MissingTree
                        | Action::Redeploy
                        | Action::Continue
                );
                let result = studio
                    .act(action, &stop)
                    .unwrap_or_else(|error| format!("Geist · {error}"));
                let scene = update.then(|| studio.timeline());
                let rule = studio.rule();
                poster.post(move |w: &mut World| {
                    if w.peek(generation) == Some(ticket) && w.peek(status).is_some() {
                        if let Some(c) = w.ext::<Control>() {
                            let mut active = c.0.borrow_mut();
                            if active
                                .as_ref()
                                .is_some_and(|j| Arc::ptr_eq(&j.cancel, &stop.cancel))
                            {
                                active.take();
                            }
                        }
                        w.set(source, rule);
                        if let Some(scene) = scene {
                            w.set(picture, scene);
                        }
                        let headline: String = result
                            .lines()
                            .next()
                            .unwrap_or("Geist")
                            .chars()
                            .take(156)
                            .collect();
                        w.set(header, Arc::from(headline));
                        w.set(status, Arc::from(result));
                        w.set(busy, false);
                    }
                });
            }
        });
    if worker.is_err() {
        look::paragraph(
            w,
            page,
            look::BODY,
            look::INK,
            "The experiment coordinator could not start.",
        );
        return;
    }
    let tools = w.signal(false);
    let cancel_local = control.clone();
    let button =
        move |w: &mut World, parent, label: &str, request: Box<dyn Fn(&World) -> Action>| {
            let tx = tx.clone();
            let control = control.clone();
            look::button(w, parent, label, move |w| {
                let action = request(w);
                let replacing = w.peek(busy) == Some(true);
                if replacing
                    && (w.peek(interruptible) != Some(true)
                        || !matches!(
                            &action,
                            Action::Select(_)
                                | Action::Restrict
                                | Action::All
                                | Action::Observe
                                | Action::Source(_)
                                | Action::Patch(_)
                                | Action::Edit(_)
                                | Action::Ramp { .. }
                                | Action::Discard
                                | Action::Release
                                | Action::Pause
                                | Action::MissingTree
                                | Action::TuneRule { .. }
                                | Action::SetLimits { .. }
                        ))
                {
                    return;
                }
                let can_cancel = matches!(
                    &action,
                    Action::Run
                        | Action::Epoch
                        | Action::Replay
                        | Action::Fiote { .. }
                        | Action::Control(_)
                );
                let Some(ticket) = w.peek(generation).and_then(|i| i.checked_add(1)) else {
                    return;
                };
                let wait_for_worker = replacing && matches!(&action, Action::Pause);
                let stop = if wait_for_worker {
                    let Some(active) = control.0.borrow().clone() else {
                        return;
                    };
                    // A provider has no trial state to preserve. A numerical worker
                    // keeps its own cancellation handle until the boundary is reached.
                    active.provider.send_replace(true);
                    active
                } else {
                    let Ok(cancel) = Cancel::new() else {
                        w.set(status, Arc::from("No cancellation channel available."));
                        return;
                    };
                    let (provider, _) = watch::channel(false);
                    let updates = w.poster();
                    Stop {
                        progress: Some(Arc::new(move |message| {
                            updates.post(move |w| {
                                if w.peek(generation) == Some(ticket) && w.peek(busy) == Some(true)
                                {
                                    w.set(status, Arc::from(message));
                                }
                            });
                        })),
                        cancel: Arc::new(cancel),
                        provider,
                    }
                };
                let open = matches!(&action, Action::Control(_));
                if tx.try_send((action, stop.clone(), ticket)).is_err() {
                    w.set(
                        status,
                        Arc::from("Coordinator busy. Try again after the current operation."),
                    );
                    return;
                }
                if !wait_for_worker && let Some(previous) = control.0.replace(Some(stop)) {
                    previous.stop();
                }
                w.set(tools, open);
                w.set(generation, ticket);
                w.set(interruptible, can_cancel || wait_for_worker);
                w.set(busy, true);
                w.set(status, Arc::from(if wait_for_worker {
                "Pausing at the end of this trial or epoch. Cancel Geist stops it immediately."
            } else { "Geist · working…" }));
            });
        };
    let row = look::wrap_row(w, controls);
    button(
        w,
        row,
        "Use selection",
        Box::new(|_| Action::Control(control::Edit::Selection)),
    );
    button(
        w,
        row,
        "Model tools",
        Box::new(|_| Action::Control(control::Edit::Overview)),
    );
    look::button(w, row, "Studies", move |w| {
        if w.peek(busy) != Some(true) {
            w.set(tools, false);
            w.set(picture, None);
        }
    });
    look::button(w, row, "Cancel Geist", move |w| {
        if let Some(job) = cancel_local.0.borrow().as_ref() {
            job.stop();
            w.set(status, Arc::from("Cancellation requested."));
        }
    });
    look::value_label(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Geist experiment",
        move |w| w.get(status),
    );
    look::keyed(
        w,
        page,
        move |w| vec![w.get(tools)],
        move |w, parent, models| {
            let body = look::column(w, parent, 6.);
            if *models {
                control::build(w, body, &button, source);
            } else {
                studies(w, body, &button);
            }
            body
        },
    );
}

type Button = dyn Fn(&mut World, NodeIdx, &str, Box<dyn Fn(&World) -> Action>);
fn studies(w: &mut World, page: NodeIdx, button: &Button) {
    let controls = look::column(w, page, 4.);
    let row = look::wrap_row(w, controls);
    for (label, action) in [
        ("Run experiment", Action::Run),
        ("Pause trial", Action::Pause),
        ("Resume trial", Action::Resume),
        ("Release behavior", Action::Release),
        ("Discard trial", Action::Discard),
    ] {
        button(w, row, label, Box::new(move |_| action.clone()));
    }
    let row = look::wrap_row(w, controls);
    for (label, action) in [
        ("Next result", Action::Next),
        ("Keep result", Action::Keep),
        ("Reopen result", Action::Reopen),
        ("Replay result", Action::Replay),
        ("Undo Keep", Action::Undo),
        ("Show evidence", Action::Evidence),
        ("Show scope", Action::Preview),
    ] {
        button(w, row, label, Box::new(move |_| action.clone()));
    }
    let row = look::wrap_row(w, controls);
    for (label, action) in [
        ("Compare motion", Action::Compare),
        ("Prefer A", Action::Vote(Preference::Left)),
        ("Prefer B", Action::Vote(Preference::Right)),
        ("Tie", Action::Vote(Preference::Tie)),
        ("Neither", Action::Vote(Preference::Neither)),
        ("Unsure", Action::Vote(Preference::Unsure)),
        ("Capability matrix", Action::Matrix),
    ] {
        button(w, row, label, Box::new(move |_| action.clone()));
    }
    for group in Choice::MENU.chunks(5) {
        let row = look::wrap_row(w, page);
        for &(label, choice) in group {
            button(w, row, label, Box::new(move |_| Action::Select(choice)));
        }
    }
    let row = look::wrap_row(w, page);
    for (label, action) in [
        ("Torque only", Action::Restrict),
        ("All offered", Action::All),
        ("Observe room", Action::Observe),
        ("Fork at 3.15 s", Action::Fork),
        ("Without T04", Action::MissingTree),
        ("Trace beam", Action::Trace),
        ("Use kept model", Action::Redeploy),
        ("Continue training", Action::Continue),
        ("Train one epoch", Action::Epoch),
        ("Shareable summary", Action::Public),
    ] {
        button(w, row, label, Box::new(move |_| action.clone()));
    }
    let row = look::wrap_row(w, page);
    for (label, method) in [
        ("Direct wind trial", Method::Direct),
        ("Tune gains", Method::Tune),
        ("Search designs", Method::Search),
    ] {
        button(
            w,
            row,
            label,
            Box::new(move |_| Action::Edit(Edit::SearchWith([method].into()))),
        );
    }
    let row = look::wrap_row(w, page);
    for (label, products) in [
        ("Comparison", vec![Product::Comparison]),
        ("Passive design", vec![Product::Design]),
        ("Karma rule", vec![Product::Karma]),
        ("Design with rule", vec![Product::Design, Product::Karma]),
    ] {
        button(
            w,
            row,
            label,
            Box::new(move |_| Action::Edit(Edit::Deliver(products.iter().copied().collect()))),
        );
    }
    let start = look::field(w, page, "Left hinge start (°)", "0", 10);
    let end = look::field(w, page, "Left hinge end (°)", "0", 10);
    let tolerance = look::field(w, page, "Angle tolerance (°)", "5", 10);
    let row = look::wrap_row(w, page);
    button(
        w,
        row,
        "Track linear angle",
        Box::new(move |w| Action::Ramp {
            start: look::field_text(w, start),
            end: look::field_text(w, end),
            tolerance: look::field_text(w, tolerance),
        }),
    );
    button(
        w,
        row,
        "Clear angle target",
        Box::new(|_| Action::Edit(Edit::Targets(vec![]))),
    );
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Use a draft to change the selection or its limits. Wind stabilizes the bob. Clock checks the moving bob against an independent clock. Only Keep publishes a result.",
    );
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Record a swing from a training start. Torque is held for 20 ms per interval. Pass leaves the hinge free. Select the take, then Run experiment to fit and compare a policy.",
    );
    let target = look::field(w, page, "Swing target (10, 20 or 30 degrees)", "20", 2);
    button(
        w,
        page,
        "New demonstration",
        Box::new(move |w| Action::ResetHand(look::field_text(w, target))),
    );
    let intervals = look::field(w, page, "Decision intervals", "10", 4);
    let row = look::wrap_row(w, page);
    for (label, sign) in [("−0.5 N·m", -1), ("Pass", 0), ("+0.5 N·m", 1)] {
        button(
            w,
            row,
            label,
            Box::new(move |w| Action::Hand {
                sign,
                periods: look::field_text(w, intervals),
            }),
        );
    }
    button(
        w,
        row,
        "Rewind take",
        Box::new(move |w| Action::Rewind(look::field_text(w, intervals))),
    );
    button(w, row, "Select this take", Box::new(|_| Action::UseHand));
    let at = look::field(w, page, "Take over after decision", "100", 4);
    button(
        w,
        page,
        "Record recovery",
        Box::new(move |w| Action::Recover(look::field_text(w, at))),
    );
    let query = look::field(
        w,
        page,
        "Inventory · stock, lot 4, tree 4, area house, step 3, costs or furniture",
        "",
        128,
    );
    button(
        w,
        page,
        "Inspect inventory",
        Box::new(move |w| Action::Inventory(look::field_text(w, query))),
    );
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Repeat Inspect inventory for the next page. A blank query opens the overview. Use area followed by east, north and radius in metres to inspect a region.",
    );
    let stiffness = look::field(w, page, "Karma stiffness (N·m/rad)", "5", 24);
    let damping = look::field(w, page, "Karma damping (N·m·s/rad)", "3", 24);
    let row = look::wrap_row(w, page);
    for (label, sense_wind) in [
        ("Edit with wind input", true),
        ("Edit with hinge only", false),
    ] {
        button(
            w,
            row,
            label,
            Box::new(move |w| Action::TuneRule {
                stiffness: look::field_text(w, stiffness),
                damping: look::field_text(w, damping),
                sense_wind,
            }),
        );
    }
    let trials = look::field(w, page, "Trial limit", "32", 10);
    let steps = look::field(w, page, "Integration step limit", "103000000", 20);
    let wall = look::field(w, page, "Wall time limit (ms)", "600000", 20);
    button(
        w,
        page,
        "Set trial limits",
        Box::new(move |w| Action::SetLimits {
            trials: look::field_text(w, trials),
            steps: look::field_text(w, steps),
            wall: look::field_text(w, wall),
        }),
    );
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Pause lets the current trial or epoch finish. Resume enables the next run. Cancel Geist stops work immediately. Fork at 3.15 s saves the greeting in progress.",
    );
    let draft = look::field(
        w,
        page,
        "Experiment draft JSON",
        r#"{"study":"wind","torque_only":true}"#,
        8192,
    );
    button(
        w,
        page,
        "Apply draft",
        Box::new(move |w| Action::Patch(look::field_text(w, draft))),
    );
    let specimen = look::field(
        w,
        page,
        "Subject JSON including optional model payload",
        "",
        65536,
    );
    button(
        w,
        page,
        "Load private subject",
        Box::new(move |w| Action::Source(look::field_text(w, specimen))),
    );
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Ask Fiote sends the brief and available study names once to the selected conversation's provider. The reply edits a draft. Review its scope before Run.",
    );
    let person = look::field(w, page, "Geist person UID", "", 128);
    let thread = look::field(w, page, "Geist Fiote conversation UID", "", 128);
    let brief = look::field(
        w,
        page,
        "Goal for Fiote",
        "Keep the bob steady in wind using only torque.",
        2048,
    );
    button(
        w,
        page,
        "Ask Fiote for a draft",
        Box::new(move |w| Action::Fiote {
            person: look::field_text(w, person),
            thread: look::field_text(w, thread),
            brief: look::field_text(w, brief),
        }),
    );
    super::observed_layer::controls(w, page);
}
