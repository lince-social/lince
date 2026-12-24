pub(crate) mod controls;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::world::World;
use lince_worker::Cancel;

type Landing = Box<dyn FnOnce(&mut World, Box<dyn Any + Send>)>;

#[derive(Default)]
struct Waiting {
    next: Cell<u64>,
    landings: RefCell<HashMap<u64, Landing>>,
}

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

    pub(crate) fn started(&mut self, cancel: Arc<Cancel>) {
        self.running = Some(cancel);
    }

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
