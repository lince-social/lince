//! The "Scale route" section of the edit panel's Workspaces tab: Workspace stage 019a's exhibit
//! in the Laboratory's Showoff workspace (and every other workspace).
//!
//! The fixture (`lince_world::scale`, B48) is an ellipsoid drawn from a formula, a supplied house
//! holding a 40 mm ball and a 7 mm die, and one invented sparse structure 4·10¹⁰ m away, joined
//! by nested frames that each declare a unit. "Travel inward to the ball" orbits the ellipsoid and
//! goes down through the house to the ball on its table; "Go to the far structure" rises and
//! crosses to one of the structure's smallest cubes; "Return to the ball" and "Travel outward to
//! the orbit" go back. Every frame is drawn in the render unit of the frame the camera is in:
//! the readout under the steps shows it as it changes. "Open a second view at the far structure"
//! adds a view with its own unit and near plane beside the first, and "Widen the empty extent a
//! thousand times" replays the whole route with the outer extent as built and widened.
//!
//! Each step runs at 60 Hz in a thread of its own; when it ends its report replaces the status.
//! Nothing is saved, and no map provider, terrain source or ephemeris is used.
//!
//! The section is hosted by the edit panel through `lince_component_hosts::ScaleRoutePage`.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_world::population::Pace;
use lince_world::scale::route::{SECOND_FRAMES, ScaleRoute};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const HEADING: &str = "Scale route";
pub const CLOSE: &str = "Close scale route";
pub const STATUS: &str = "Scale route status";
pub const READOUT: &str = "Scale route render unit";
pub const INWARD: &str = "Travel inward to the ball";
pub const FAR: &str = "Go to the far structure";
pub const RETURN: &str = "Return to the ball";
pub const OUTWARD: &str = "Travel outward to the orbit";
pub const SECOND: &str = "Open a second view at the far structure";
pub const WIDEN: &str = "Widen the empty extent a thousand times";
const ABOUT: &str = "One continuous view from an orbit of an ellipsoid drawn from a formula, down through a supplied house to a 40 mm ball, and out to an invented sparse structure: each frame drawn in the render unit, GPU cell and near plane of the frame the camera is in, measurements taken in their own frames, and no cost from empty extent.";
const READY: &str = "Travel inward to make the fixture and start the route.";
const UNIT_READY: &str = "Render unit: not travelling yet.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NO_THREAD: &str = "The step could not start.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Inward,
    Far,
    Return,
    Outward,
    Second,
    Widen,
    CompareRoots,
}

impl Step {
    /// What the status says while the step runs.
    fn working(self) -> &'static str {
        match self {
            Step::Inward => "Travelling inward to the ball…",
            Step::Far => "Going to the far structure…",
            Step::Return => "Returning to the ball…",
            Step::Outward => "Travelling outward to the orbit…",
            Step::Second => "Opening a second view at the far structure…",
            Step::CompareRoots => "Traversing both selected features…",
            Step::Widen => "Widening the empty extent a thousand times…",
        }
    }

    /// The first words of its report.
    fn done(self) -> &'static str {
        match self {
            Step::Inward => "Travelled inward to the ball",
            Step::Far => "Went to the far structure",
            Step::Return => "Returned to the ball",
            Step::Outward => "Travelled outward to the orbit",
            Step::Second => "Opened a second view at the far structure",
            Step::CompareRoots => "Compared globe and invented routes",
            Step::Widen => "Widened the empty extent a thousand times",
        }
    }
}

/// What the section keeps across its builds.
struct Kept {
    status: Signal<Arc<str>>,
    readout: Signal<Arc<str>>,
    shown: Signal<bool>,
    route: Arc<Mutex<Option<ScaleRoute>>>,
    busy: Arc<AtomicBool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab.
pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (status, readout, shown) = w.within(root, |w| {
        (
            w.signal(Arc::<str>::from(READY)),
            w.signal(Arc::<str>::from(UNIT_READY)),
            w.signal(false),
        )
    });
    let kept = Rc::new(Kept {
        status,
        readout,
        shown,
        route: Arc::new(Mutex::new(None)),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::ScaleRoutePage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

/// Collapsed, one button; open, the steps, the readout and the status.
fn section(w: &mut World, parent: NodeIdx, kept: &Rc<Kept>) {
    let holder = look::column(w, parent, 6.0);
    let kept = kept.clone();
    w.effect(move |w| {
        let shown = kept.shown;
        if !w.get(shown) {
            w.untrack(|w| {
                look::button(w, holder, HEADING, move |w| w.set(shown, true));
            });
            return;
        }
        let k = kept.clone();
        w.untrack(|w| draw(w, holder, &k));
    });
}

fn draw(w: &mut World, holder: NodeIdx, kept: &Rc<Kept>) {
    let shown = kept.shown;
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(shown, false));
    look::paragraph(w, holder, SMALL, MUTED, ABOUT);
    for (name, step) in [
        (INWARD, Step::Inward),
        (FAR, Step::Far),
        (RETURN, Step::Return),
        (OUTWARD, Step::Outward),
        (SECOND, Step::Second),
        (WIDEN, Step::Widen),
        ("Traverse independent scale routes", Step::CompareRoots),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let readout = kept.readout;
    look::status(w, holder, READOUT, move |w| w.get(readout));
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// Starts a step in a thread of its own; the readout follows the render unit while it runs and
/// its report comes back as the status.
fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    w.set(kept.status, Arc::from(step.working()));
    let (poster, route, busy, status, readout) = (
        w.poster(),
        kept.route.clone(),
        kept.busy.clone(),
        kept.status,
        kept.readout,
    );
    let started = std::thread::Builder::new()
        .name("lince-scale-route".into())
        .spawn(move || {
            let unit_poster = poster.clone();
            let mut on_unit = move |text: &str| {
                let text: Arc<str> = Arc::from(format!("Render unit: {text}"));
                unit_poster.post(move |w: &mut World| w.set(readout, text));
            };
            let text = perform(&route, step, &mut on_unit);
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| w.set(status, Arc::from(text.as_str())));
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

/// Runs a step in real time and says what it did.
fn perform(route: &Mutex<Option<ScaleRoute>>, step: Step, on_unit: &mut dyn FnMut(&str)) -> String {
    if step == Step::CompareRoots {
        let evidence = lince_world::scale::selected_route::paired().unwrap_or_else(|error| error);
        return format!("{}. {}", step.done(), evidence);
    }
    let mut guard = route.lock().unwrap_or_else(PoisonError::into_inner);
    let r = guard.get_or_insert_with(ScaleRoute::open);
    let what = step.done();
    let mut report = match step {
        Step::Inward => {
            let legs = r.inward_legs();
            r.travel(what, &legs, Pace::RealTime, on_unit)
        }
        Step::Far => {
            let legs = r.far_legs();
            r.travel(what, &legs, Pace::RealTime, on_unit)
        }
        Step::Return => {
            let legs = r.return_legs();
            r.travel(what, &legs, Pace::RealTime, on_unit)
        }
        Step::Outward => {
            let legs = r.outward_legs();
            r.travel(what, &legs, Pace::RealTime, on_unit)
        }
        Step::Second => r.second_view(what, SECOND_FRAMES, Pace::RealTime),
        Step::Widen => r.widen(what),
        Step::CompareRoots => unreachable!(),
    };
    match step {
        Step::Inward | Step::Return | Step::Second => report.notes.push(r.measures_text()),
        Step::Far => report.notes.push(r.fixed_unit_text()),
        Step::Outward | Step::Widen | Step::CompareRoots => {}
    }
    report.text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_says_it_is_working_and_done_with_its_own_words() {
        let steps = [
            Step::Inward,
            Step::Far,
            Step::Return,
            Step::Outward,
            Step::Second,
            Step::Widen,
        ];
        let working = steps.map(Step::working);
        let done = steps.map(Step::done);
        for (i, a) in working.iter().enumerate() {
            assert!(a.ends_with('…'));
            assert!(working[i + 1..].iter().all(|b| b != a));
            assert!(
                done.iter().all(|d| !a.starts_with(d)),
                "a case tells them apart"
            );
        }
        for (i, d) in done.iter().enumerate() {
            assert!(
                done[i + 1..]
                    .iter()
                    .all(|e| !e.starts_with(d) && !d.starts_with(e))
            );
        }
    }
}
