//! Shared lifecycle of a Laboratory instrument. Keep the last completed
//! reading visible while another request runs or is refused.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_worker::Cancel;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

type Rows = Result<Vec<String>, String>;
type Calculation = fn(&str, &str, &AtomicBool) -> Rows;

#[derive(Clone, Copy)]
pub(super) enum Task {
    Calculate(Calculation),
    ConvertAudio(Calculation),
    StreamAudio(Calculation),
    Confined(fn(&str, &str, &Cancel) -> Rows),
}

#[derive(Clone, Copy)]
pub(super) struct Instrument {
    pub title: &'static str,
    pub caption: &'static str,
    pub initial: &'static str,
    pub actions: &'static [&'static str],
    pub done: &'static str,
    pub task: Task,
}

enum Stop {
    Local(AtomicBool),
    Worker(Cancel),
}

impl Stop {
    fn request(&self) {
        match self {
            Self::Local(flag) => flag.store(true, Ordering::Release),
            Self::Worker(token) => token.cancel(),
        }
    }
    fn requested(&self) -> bool {
        match self {
            Self::Local(flag) => flag.load(Ordering::Acquire),
            Self::Worker(token) => token.is_cancelled(),
        }
    }
}

#[derive(Default)]
pub(super) struct Bench {
    input: Option<String>,
    cancel: Option<Arc<Stop>>,
    status: String,
    last: Vec<String>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        if let Some(stop) = &self.cancel {
            stop.request();
        }
    }
}

fn refresh(w: &mut World, revision: Signal<u64>) {
    if let Some(n) = w.peek(revision) {
        w.set(revision, n.wrapping_add(1));
    }
}

impl Instrument {
    pub(super) fn show(
        self,
        w: &mut World,
        body: NodeIdx,
        state: &Rc<RefCell<Bench>>,
        revision: Signal<u64>,
    ) {
        let bench = state.borrow();
        look::label(w, body, look::TITLE, look::INK, self.title);
        let field = look::field(
            w,
            body,
            self.caption,
            bench.input.as_deref().unwrap_or(self.initial),
            65536,
        );
        if let Some(f) = w.fields.get_mut(&field) {
            f.field.multiline = true;
        }
        let row = look::wrap_row(w, body);
        for &action in self.actions {
            let state = state.clone();
            look::button(w, row, action, move |w| {
                if state.borrow().cancel.is_some() {
                    return;
                }
                let input = look::field_text(w, field);
                let stop = match self.task {
                    Task::Confined(_) => match Cancel::new() {
                        Ok(token) => Stop::Worker(token),
                        Err(e) => {
                            state.borrow_mut().status = e.to_string();
                            refresh(w, revision);
                            return;
                        }
                    },
                    _ => Stop::Local(AtomicBool::new(false)),
                };
                let stop = Arc::new(stop);
                {
                    let mut b = state.borrow_mut();
                    b.input = Some(input.clone());
                    b.cancel = Some(stop.clone());
                    b.status = "Running".into();
                }
                let reply = Rc::downgrade(&state);
                let work = move || {
                    let start = Instant::now();
                    let result = match (self.task, stop.as_ref()) {
                        (Task::Confined(run), Stop::Worker(token)) => run(action, &input, token),
                        (
                            Task::Calculate(run) | Task::StreamAudio(run) | Task::ConvertAudio(run),
                            Stop::Local(flag),
                        ) => run(action, &input, flag),
                        _ => Err("Invalid instrument cancellation token".into()),
                    };
                    (result, start.elapsed())
                };
                let land = move |w: &mut World, (result, elapsed): (Rows, std::time::Duration)| {
                    let Some(reply) = reply.upgrade() else { return };
                    let mut b = reply.borrow_mut();
                    let stopped = b.cancel.take().is_some_and(|stop| stop.requested());
                    // After atomic publication, a completed WAV and its receipt
                    // must still be discoverable even if Cancel arrived late.
                    if stopped && !(matches!(self.task, Task::ConvertAudio(_)) && result.is_ok()) {
                        b.status = if matches!(self.task, Task::StreamAudio(_)) {
                            "Paused. Device grants released.".into()
                        } else {
                            "Cancelled".into()
                        };
                    } else {
                        match result {
                            Ok(mut rows) => {
                                if matches!(self.task, Task::ConvertAudio(_))
                                    && let Some(path) =
                                        rows.iter().find_map(|s| s.strip_prefix("Experiment "))
                                {
                                    b.input = Some(format!("{path}\n"));
                                }
                                b.status = if matches!(self.task, Task::StreamAudio(_))
                                    && action != self.actions[0]
                                {
                                    "Device grants released".into()
                                } else {
                                    self.done.into()
                                };
                                rows.push(format!(
                                    "Elapsed {:.3} ms",
                                    elapsed.as_secs_f64() * 1000.
                                ));
                                b.last = rows;
                            }
                            Err(reason) => b.status = reason,
                        }
                    }
                    drop(b);
                    refresh(w, revision);
                };
                if matches!(self.task, Task::Confined(_)) {
                    crate::study_waiter::wait(w, work, land);
                } else {
                    w.job(work, land);
                }
                refresh(w, revision);
            });
        }
        if let Some(stop) = bench.cancel.clone() {
            let label = if matches!(self.task, Task::StreamAudio(_)) {
                "Pause and revoke"
            } else {
                "Cancel"
            };
            look::button(w, row, label, move |_| stop.request());
        }
        if !bench.status.is_empty() {
            look::paragraph(w, body, look::BODY, look::INK, &bench.status);
        }
        if !bench.last.is_empty() {
            look::label(w, body, look::SMALL, look::MUTED, "Last completed result");
            for line in &bench.last {
                look::paragraph(w, body, look::BODY, look::INK, line);
            }
        }
    }
}
