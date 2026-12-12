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

#[cfg(test)]
mod tests {
    use super::super::{avr_gpio, capture_fft};
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };
    use std::{cell::Cell, time::Duration};

    fn until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "instrument did not reach the requested state"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn cancel_second_run(panel: Instrument, running: &'static AtomicBool) {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1200., 1000.]);
        stage.w().jobs.start_workers(&lince_wire::Wake::parked());
        let bench = Rc::new(RefCell::new(Bench::default()));
        let state = bench.clone();
        stage.w().add_item(
            1,
            panel.title,
            Rc::new(move |w, _, root| {
                let revision = w.signal(0_u64);
                let state = state.clone();
                look::keyed(
                    w,
                    root,
                    move |w| vec![w.get(revision)],
                    move |w, parent, _| {
                        let body = look::column(w, parent, 4.);
                        panel.show(w, body, &state, revision);
                        body
                    },
                );
            }),
        );
        stage.place(1, [0., 0.], [1150., 950.], Lod::Live);
        stage.attach();
        stage.pump();
        stage.click(Role::Button, panel.actions[0]).unwrap();
        until(|| {
            stage.pump();
            bench.borrow().cancel.is_none()
        });
        assert_eq!(bench.borrow().status, panel.done);
        let last = bench.borrow().last.clone();
        assert!(last.len() > 2);
        stage.click(Role::Button, panel.actions[1]).unwrap();
        until(|| running.load(Ordering::Acquire));
        assert!(stage.find(Role::Label, "Running").is_some());
        assert!(stage.find(Role::Label, &last[0]).is_some());
        stage.click(Role::Button, "Cancel").unwrap();
        until(|| {
            stage.pump();
            bench.borrow().cancel.is_none()
        });
        assert!(stage.find(Role::Label, "Cancelled").is_some());
        assert!(stage.find(Role::Button, "Cancel").is_none());
        assert_eq!(bench.borrow().last, last);
        for row in &last {
            assert!(stage.find(Role::Label, row).is_some(), "{row}");
        }
    }

    #[test]
    fn cancel_between_fft_stages_keeps_the_rectangular_spectrum_visible() {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        fn transform(action: &str, input: &str, cancel: &AtomicBool) -> Rows {
            let stages = Cell::new(0);
            capture_fft::calculate(action, input, cancel, || {
                stages.set(stages.get() + 1);
                if action == capture_fft::PANEL.actions[1] && stages.get() == 2 {
                    RUNNING.store(true, Ordering::Release);
                    until(|| cancel.load(Ordering::Acquire));
                }
                cancel.load(Ordering::Acquire)
            })
        }
        cancel_second_run(
            Instrument {
                task: Task::Calculate(transform),
                ..capture_fft::PANEL
            },
            &RUNNING,
        );
    }

    #[test]
    fn cancelled_avr_worker_cannot_publish_a_late_reply_over_the_trace() {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        // Run the AVR method in the panel's waiter. Hold the second reply
        // until Cancel reaches the worker token, even if the method finishes.
        fn worker(action: &str, input: &str, cancel: &Cancel) -> Rows {
            let second = action == avr_gpio::PANEL.actions[1];
            let source = if second {
                b"CHECK-PERIPHERAL".as_slice()
            } else {
                input.as_bytes()
            };
            let answer = lince_laboratory::avr_gpio::run(source, &[])?;
            if second {
                RUNNING.store(true, Ordering::Release);
                until(|| cancel.is_cancelled());
            }
            Ok(String::from_utf8(answer)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect())
        }
        cancel_second_run(
            Instrument {
                task: Task::Confined(worker),
                ..avr_gpio::PANEL
            },
            &RUNNING,
        );
    }
}
