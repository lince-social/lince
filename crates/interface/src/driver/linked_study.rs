//! A study launched from a source form keeps its revision and result together.
use crate::lab_form::StudyReport;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_laboratory::scalar_study::{Specimen, Study};
use lince_worker::Cancel;
use std::{cell::RefCell, rc::Rc, sync::Arc};

struct Running(Arc<Cancel>);
impl Drop for Running {
    fn drop(&mut self) {
        self.0.cancel()
    }
}

/// The parameters the saved study ran on, when it was run on the accepted document `doc`: what
/// its "Inputs" line recorded, for a reopened form to show in its study fields.
pub(super) fn saved_inputs<S: Study>(saved: &StudyReport, doc: &str) -> Option<String> {
    let kept = saved.borrow();
    let (_, output) = kept
        .as_ref()
        .filter(|(snapshot, _)| snapshot.as_str() == doc)?;
    let prefix = format!("Inputs · {} · ", S::LABELS);
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .map(str::to_owned)
}

pub(super) fn buttons<S: Study>(
    w: &mut World,
    body: NodeIdx,
    label: &str,
    doc: Rc<RefCell<String>>,
    status: Signal<Arc<str>>,
    saved: StudyReport,
    capture: impl Fn(&mut World, &str) -> Result<(Specimen, String), String> + 'static,
) {
    let active = Rc::new(RefCell::new(None::<Running>));
    let start = active.clone();
    look::button(w, body, label, move |w| {
        if start.borrow().is_some() {
            return;
        }
        let snapshot = doc.borrow().clone();
        let (specimen, context) = match capture(w, &snapshot) {
            Ok(seed) => seed,
            Err(reason) => {
                w.set(status, reason.into());
                return;
            }
        };
        let context = format!(
            "{context}\nInputs · {} · {}",
            S::LABELS,
            specimen.parameters
        );
        let lease = match super::specialist_study::hold() {
            Ok(lease) => lease,
            Err(e) => {
                w.set(status, e.into());
                return;
            }
        };
        let stop = match Cancel::new() {
            Ok(stop) => Arc::new(stop),
            Err(e) => {
                w.set(status, e.to_string().into());
                return;
            }
        };
        *start.borrow_mut() = Some(Running(stop.clone()));
        let live = Rc::downgrade(&start);
        let current_doc = doc.clone();
        let saved = saved.clone();
        let worker_stop = stop.clone();
        w.set(status, "Running study on accepted geometry…".into());
        let ended = start.clone();
        let waiting = crate::study_waiter::spawn(
            w,
            move || super::specialist_study::run::<S>(&specimen, lease, &worker_stop),
            move |w, result: Result<String, String>| {
                let Some(active) = live.upgrade() else { return };
                let cancelled = stop.is_cancelled();
                active.borrow_mut().take();
                if w.peek(status).is_none() {
                    return;
                }
                if cancelled {
                    w.set(status, "Cancelled".into());
                    return;
                }
                if *current_doc.borrow() != snapshot {
                    return;
                }
                match result {
                    Ok(report) => {
                        let output = format!("{context}\n{report}");
                        *saved.borrow_mut() = Some((snapshot, output.clone()));
                        w.set(status, output.into());
                    }
                    Err(reason) => w.set(status, reason.into()),
                }
            },
        );
        if let Err(e) = waiting {
            ended.borrow_mut().take();
            w.set(status, e.into());
        }
    });
    look::button(w, body, "Cancel linked study", move |_| {
        if let Some(active) = active.borrow().as_ref() {
            active.0.cancel()
        }
    });
}
