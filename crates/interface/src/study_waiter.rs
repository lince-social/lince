//! Waiting on a bounded worker process (or any child process) without holding one of Content's two
//! job threads, and one placement's runs superseding each other. Every component that waits on a
//! worker uses it: [`wait`] in place of `World::job`, [`spawn`] where a failed start is reported.
//!
//! A run spends almost all its time blocked on its confined worker. On `World::job` that wait would
//! hold a shared job thread, and two long runs would starve every other component's background
//! work. Here each run gets a thread of its own that only waits; the worker's completion posts the
//! result to the Content thread ([`World::poster`]), which wakes the loop: nothing polls. How many
//! such runs exist at once is decided before the thread starts, when the run is admitted on the
//! method's own worker allowance (a refusal says why), where the method has one.

pub(crate) mod controls;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::world::World;
use lince_worker::Cancel;

type Landing = Box<dyn FnOnce(&mut World, Box<dyn Any + Send>)>;

/// The runs still waiting, a World extension: what each does on the Content thread once it ends.
#[derive(Default)]
struct Waiting {
    next: Cell<u64>,
    landings: RefCell<HashMap<u64, Landing>>,
}

/// Runs `work` on a waiting thread of its own, then `done` with its result on the Content thread,
/// in a later turn. `Err`: the thread could not be started (`work` is dropped, with whatever it
/// held, such as the run's lease, and `done` never runs).
pub(crate) fn spawn<T: Send + 'static>(
    w: &mut World,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut World, T) + 'static,
) -> Result<(), String> {
    let waiting = w.ext::<Waiting>().unwrap_or_else(|| {
        let waiting = Rc::new(Waiting::default());
        w.set_ext(waiting.clone());
        waiting
    });
    let token = waiting.next.get();
    waiting.next.set(token.wrapping_add(1));
    waiting.landings.borrow_mut().insert(
        token,
        Box::new(move |w: &mut World, out: Box<dyn Any + Send>| {
            if let Ok(result) = out.downcast::<T>() {
                done(w, *result);
            }
        }),
    );
    let poster = w.poster();
    let started = std::thread::Builder::new()
        .name("study-waiter".into())
        .spawn(move || {
            let out: Box<dyn Any + Send> = Box::new(work());
            poster.post(move |w: &mut World| land(w, token, out));
        });
    if let Err(e) = started {
        waiting.landings.borrow_mut().remove(&token);
        return Err(format!("the study could not wait for its worker: {e}"));
    }
    Ok(())
}

/// As `World::job`, for work that waits on a worker or a child process: `work` runs on a waiting
/// thread of its own and `done` gets its result on the Content thread, in a later turn. When no
/// thread can be started, `work` runs as a Content job instead, so `done` always runs.
pub(crate) fn wait<T, W, D>(w: &mut World, work: W, done: D)
where
    T: Send + 'static,
    W: FnOnce() -> T + Send + 'static,
    D: FnOnce(&mut World, T) + 'static,
{
    let mine = Arc::new(Mutex::new(Some(work)));
    let theirs = mine.clone();
    let waiting = w.ext::<Waiting>().unwrap_or_else(|| {
        let waiting = Rc::new(Waiting::default());
        w.set_ext(waiting.clone());
        waiting
    });
    let token = waiting.next.get();
    waiting.next.set(token.wrapping_add(1));
    let poster = w.poster();
    let started = std::thread::Builder::new()
        .name("worker-waiter".into())
        .spawn(move || {
            let work = theirs.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(work) = work {
                let out: Box<dyn Any + Send> = Box::new(work());
                poster.post(move |w: &mut World| land(w, token, out));
            }
        });
    if started.is_ok() {
        // The result lands in a later turn of this thread, so it finds this landing in place.
        waiting.landings.borrow_mut().insert(
            token,
            Box::new(move |w: &mut World, out: Box<dyn Any + Send>| {
                if let Ok(result) = out.downcast::<T>() {
                    done(w, *result);
                }
            }),
        );
        return;
    }
    let work = mine.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(work) = work {
        w.job(work, done);
    }
}

fn land(w: &mut World, token: u64, out: Box<dyn Any + Send>) {
    let landing = w
        .ext::<Waiting>()
        .and_then(|waiting| waiting.landings.borrow_mut().remove(&token));
    if let Some(landing) = landing {
        landing(w, out);
    }
}

/// One placement's runs: at most one at a time. Asking again while one runs supersedes it: it is
/// cancelled, and the new request waits for it to stop (and give back its worker allowance), then
/// starts without being asked again. Dropped, it cancels the run still going.
pub(crate) struct Runs<R> {
    running: Option<Arc<Cancel>>,
    next: Option<R>,
}

impl<R> Default for Runs<R> {
    fn default() -> Self {
        Runs {
            running: None,
            next: None,
        }
    }
}

impl<R> Drop for Runs<R> {
    fn drop(&mut self) {
        if let Some(c) = self.running.take() {
            c.cancel();
        }
    }
}

impl<R> Runs<R> {
    /// `Some(request)`: nothing runs, start it now. `None`: a run was going; it is cancelled and
    /// the request (the latest of several) is kept for when it stops.
    pub(crate) fn ask(&mut self, request: R) -> Option<R> {
        match &self.running {
            Some(old) => {
                old.cancel();
                self.next = Some(request);
                None
            }
            None => Some(request),
        }
    }

    /// A run was admitted and started with this cancel.
    pub(crate) fn started(&mut self, cancel: Arc<Cancel>) {
        self.running = Some(cancel);
    }

    /// Cancels the run going and forgets a request waiting for it. Whether one was going.
    pub(crate) fn cancel(&mut self) -> bool {
        self.next = None;
        match &self.running {
            Some(c) => {
                c.cancel();
                true
            }
            None => false,
        }
    }

    /// The run holding `token` ended: whether its result is to be shown (it is the current run and
    /// was neither superseded nor cancelled), and the request that starts now.
    pub(crate) fn stopped(&mut self, token: &Arc<Cancel>) -> (bool, Option<R>) {
        if !self.running.as_ref().is_some_and(|c| Arc::ptr_eq(c, token)) {
            return (false, None);
        }
        self.running = None;
        (!token.is_cancelled(), self.next.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cancel() -> Arc<Cancel> {
        Arc::new(Cancel::new().expect("a cancel"))
    }

    /// Run, Run again: the first is cancelled and shows nothing; the second starts when the first
    /// stops, without another request, and its result is shown.
    #[test]
    fn a_request_while_one_runs_supersedes_it_and_starts_when_it_stops() {
        let mut runs = Runs::default();
        assert_eq!(runs.ask(1), Some(1), "nothing runs: the first starts");
        let first = cancel();
        runs.started(first.clone());
        assert_eq!(runs.ask(2), None, "the second waits for the first");
        assert!(first.is_cancelled(), "the first is cancelled");
        assert_eq!(runs.ask(3), None, "the latest request is the one kept");
        assert_eq!(
            runs.stopped(&first),
            (false, Some(3)),
            "the superseded run shows nothing; the kept request starts now"
        );
        let second = cancel();
        runs.started(second.clone());
        assert_eq!(runs.stopped(&second), (true, None), "its result is shown");
        assert_eq!(runs.stopped(&second), (false, None), "an end lands once");
    }

    /// A cancelled run shows nothing and starts nothing; a run dropped with its placement is
    /// cancelled.
    #[test]
    fn a_cancelled_or_dropped_run_shows_nothing() {
        let mut runs = Runs::default();
        assert!(!runs.cancel(), "nothing to cancel");
        let first = cancel();
        runs.started(first.clone());
        assert_eq!(runs.ask(2), None);
        assert!(runs.cancel());
        assert_eq!(
            runs.stopped(&first),
            (false, None),
            "the waiting request was forgotten"
        );
        let second = cancel();
        runs.started(second.clone());
        drop(runs);
        assert!(second.is_cancelled());
    }
}
