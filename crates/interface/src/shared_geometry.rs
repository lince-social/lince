use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_world::population::{LARGE, OCCURRENCES, Pace, Population, STEP_FRAMES};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const HEADING: &str = "Shared geometry";
pub const CLOSE: &str = "Close shared geometry";
pub const STATUS: &str = "Shared geometry status";
pub const SHOW: &str = "Show the population in two views";
pub const EDIT: &str = "Edit one source";
pub const CLOSE_VIEWS: &str = "Close the views";
pub const LARGE_RUN: &str = "Show 100,000 occurrences";
const ABOUT: &str = "Many occurrences of one definition drawn from a World instance table: no Stage row and no object record per occurrence, one indirect draw per mesh and detail level in each view, and the definition's products kept once for every view and released after the last one lets go.";
const READY: &str = "Show the population to make the fixture and open its two views.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NOT_OPEN: &str = "Show the population first.";
const NO_THREAD: &str = "The step could not start.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Show,
    Edit,
    Close,
    Large,
}

impl Step {
    fn working(self) -> &'static str {
        match self {
            Step::Show => "Showing the population in two views…",
            Step::Edit => "Editing one source…",
            Step::Close => "Closing the views…",
            Step::Large => "Showing 100,000 occurrences…",
        }
    }

    fn done(self) -> &'static str {
        match self {
            Step::Show => "Showed the population in two views",
            Step::Edit => "Edited one source",
            Step::Close => "Closed the views",
            Step::Large => "Showed 100,000 occurrences",
        }
    }
}

struct Kept {
    status: Signal<Arc<str>>,
    shown: Signal<bool>,
    population: Arc<Mutex<Option<Population>>>,
    busy: Arc<AtomicBool>,
}

pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (status, shown) = w.within(root, |w| {
        (w.signal(Arc::<str>::from(READY)), w.signal(false))
    });
    let kept = Rc::new(Kept {
        status,
        shown,
        population: Arc::new(Mutex::new(None)),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::SharedGeometryPage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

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
        (SHOW, Step::Show),
        (EDIT, Step::Edit),
        (CLOSE_VIEWS, Step::Close),
        (LARGE_RUN, Step::Large),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    w.set(kept.status, Arc::from(step.working()));
    let (poster, population, busy, status) = (
        w.poster(),
        kept.population.clone(),
        kept.busy.clone(),
        kept.status,
    );
    let started = std::thread::Builder::new()
        .name("lince-shared-geometry".into())
        .spawn(move || {
            let text = perform(&population, step);
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| w.set(status, Arc::from(text.as_str())));
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

fn perform(population: &Mutex<Option<Population>>, step: Step) -> String {
    let mut guard = population.lock().unwrap_or_else(PoisonError::into_inner);
    match step {
        Step::Show => *guard = Some(Population::open(OCCURRENCES)),
        Step::Large => *guard = Some(Population::open(LARGE)),
        Step::Edit | Step::Close => {}
    }
    let Some(p) = guard.as_mut() else {
        return NOT_OPEN.into();
    };
    let report = match step {
        Step::Show | Step::Large => p.show(step.done(), STEP_FRAMES, Pace::RealTime),
        Step::Edit => p.edit(step.done(), STEP_FRAMES, Pace::RealTime),
        Step::Close => p.close(step.done(), Pace::RealTime),
    };
    report.text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_says_it_is_working_and_done_with_its_own_words() {
        let steps = [Step::Show, Step::Edit, Step::Close, Step::Large];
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
