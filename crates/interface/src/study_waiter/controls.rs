//! Match each worker's receipt to the submitted values. A different draft
//! can supersede the running request. Submitting the same values twice cannot.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

type Snapshot = Rc<[String]>;

#[derive(Clone, Copy)]
pub(crate) struct StudyControls {
    pub(crate) status: Signal<Arc<str>>,
    submitted: Signal<Option<Snapshot>>,
    accepted: Signal<Option<Snapshot>>,
}

impl StudyControls {
    pub(crate) fn new(w: &mut World, initial: &str, accepted: Option<Vec<String>>) -> Self {
        Self {
            status: w.signal(initial.into()),
            submitted: w.signal(None),
            accepted: w.signal(accepted.map(Into::into)),
        }
    }

    pub(crate) fn actions(
        self,
        w: &mut World,
        parent: NodeIdx,
        names: [&str; 2],
        read: impl Fn(&mut World) -> Vec<String> + 'static,
        run: impl Fn(&mut World, Vec<String>) -> Result<(), &'static str> + 'static,
        stop: impl Fn(&mut World) + 'static,
    ) {
        let read = Rc::new(read);
        let observe = read.clone();
        let current = w.memo(move |w| Snapshot::from(observe(w)));
        let duplicate = w.signal(false);
        let idle = w.signal(true);
        w.effect(move |w| {
            let pending = w.get(self.submitted);
            let same = pending.as_ref().is_some_and(|v| v == &w.read(current));
            w.set(duplicate, same);
            w.set(idle, pending.is_none());
        });
        let row = look::wrap_row(w, parent);
        look::guarded_button(w, row, names[0], duplicate, move |w| {
            // Two clicks in the same turn can precede the reactive flush.
            let values = read(w);
            let previous = w.peek(self.submitted).flatten();
            if previous.as_deref() == Some(values.as_slice()) {
                return;
            }
            w.set(self.submitted, Some(values.clone().into()));
            if let Err(message) = run(w, values) {
                // Local validation failed before the worker was asked.
                // An older request may still own its receipt and Stop button.
                let note = if previous.is_some() {
                    format!("{message} The previous run is still active.")
                } else {
                    message.to_owned()
                };
                w.set(self.submitted, previous);
                w.set(self.status, note.into());
            }
        });
        look::guarded_button(w, row, names[1], idle, move |w| {
            if w.peek(self.submitted).flatten().is_some() {
                stop(w);
                w.set(self.submitted, None);
                w.set(
                    self.status,
                    "Study canceled. Any previous result is unchanged.".into(),
                );
            }
        });
        look::progress(w, parent, "Study status", move |w| {
            let state = w.get(self.status);
            let current = w.read(current);
            let note = if let Some(pending) = w.get(self.submitted) {
                if pending == current {
                    state
                } else {
                    format!("{state} · The current edits are outside this run.").into()
                }
            } else if w.get(self.accepted).is_some_and(|v| v != current) {
                format!("{state} · The retained result uses different inputs.").into()
            } else {
                state
            };
            (note, None)
        });
    }

    pub(crate) fn saved(self, w: &mut World) {
        let captured = w.peek(self.submitted).flatten();
        w.set(self.accepted, captured);
        w.set(self.submitted, None);
        w.set(self.status, "Study finished".into());
    }

    pub(crate) fn refused(self, w: &mut World, reason: String) {
        w.set(self.submitted, None);
        w.set(self.status, reason.into());
    }
}

/// Observe text, excluding caret moves from comparisons. Use the same
/// trimming as the request sent to the worker.
pub(crate) fn read(w: &mut World, field: NodeIdx) -> String {
    w.field_value(field)
        .map(|(value, _)| value.trim().to_owned())
        .unwrap_or_default()
}
