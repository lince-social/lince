//! Work off the Content thread (`05n`, `05b` §7: "syntax colours are re-parsed on a worker from a
//! snapshot; the new colours arrive a frame later"). A component hands a pure function and its inputs
//! (a rope's snapshot, bytes) to a worker and gets the result back on the Content thread in a
//! later turn: nothing on the typing path waits for it. Two workers in the real loop, woken
//! results wake Content; under the stage double the work runs inline and its result lands in the
//! next turn, so tests are deterministic.

use crate::world::World;
use rustc_hash::FxHashMap;
use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

/// A job's id: cancel it with [`World::cancel_job`].
pub type JobId = u64;

type Output = Box<dyn Any + Send>;
enum Dispatch {
    Run,
    ReturnInput,
}
type Work = Box<dyn FnOnce(Dispatch) -> Output + Send>;
type Done = Box<dyn FnOnce(&mut World, Output)>;

enum Runner {
    /// Run when started; results land in the next turn (the stage double, tests).
    Inline { done: VecDeque<(JobId, Output)> },
    Workers {
        work: mpsc::Sender<(JobId, Work)>,
        done: Vec<lince_wire::Receiver<(JobId, Output)>>,
    },
}

/// Counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobStats {
    pub started: u64,
    pub finished: u64,
    pub cancelled: u64,
    /// Closures other threads posted that ran ([`World::poster`]).
    pub posted: u64,
}

/// What another thread runs on the Content thread.
type Posted = Box<dyn FnOnce(&mut World) + Send>;

#[derive(Default)]
struct PostBox {
    queue: Mutex<Vec<Posted>>,
    /// Something waits: set by a post, cleared by the turn that runs it; a post wakes Content
    /// only when it was clear.
    any: AtomicBool,
    wake: OnceLock<Arc<lince_wire::Wake>>,
}

/// A handle through which another thread hands the Content thread work to run in its next turn,
/// after the backend's messages and before dependents run, waking it (the Program's answers: a
/// Castle saved, a list of files read). `Send + Sync + Clone`; the closures it carries are the
/// sender's code, so they touch the World only through its API, like a component.
#[derive(Clone)]
pub struct Poster(Arc<PostBox>);

impl std::fmt::Debug for Poster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Poster").finish_non_exhaustive()
    }
}

impl Poster {
    /// Runs `f` on the Content thread in its next turn.
    pub fn post(&self, f: impl FnOnce(&mut World) + Send + 'static) {
        if let Ok(mut q) = self.0.queue.lock() {
            q.push(Box::new(f));
        }
        if !self.0.any.swap(true, Ordering::AcqRel)
            && let Some(w) = self.0.wake.get()
        {
            w.notify();
        }
    }
}

/// The jobs of one Content thread.
pub struct Jobs {
    next: JobId,
    pending: FxHashMap<JobId, Done>,
    runner: Runner,
    /// Results of jobs run inline before the workers started.
    left: VecDeque<(JobId, Output)>,
    /// What other threads posted ([`World::poster`]).
    posts: Arc<PostBox>,
    pub stats: JobStats,
}

impl Default for Jobs {
    fn default() -> Self {
        Jobs {
            next: 1,
            pending: FxHashMap::default(),
            runner: Runner::Inline {
                done: VecDeque::new(),
            },
            left: VecDeque::new(),
            posts: Arc::default(),
            stats: JobStats::default(),
        }
    }
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("pending", &self.pending.len())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Jobs {
    /// Two workers whose results wake the Content thread (the real loop calls this once).
    pub fn start_workers(&mut self, wake: &Arc<lince_wire::Wake>) {
        let _ = self.posts.wake.set(wake.clone());
        if matches!(self.runner, Runner::Workers { .. }) {
            return;
        }
        let (work, rx) = mpsc::channel::<(JobId, Work)>();
        let rx = Arc::new(Mutex::new(rx));
        let mut done = Vec::new();
        for k in 0..2 {
            let (mut tx, drx) = lince_wire::mailbox::<(JobId, Output)>(64, Some(wake.clone()));
            let rx = rx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("content-job-{k}"))
                .spawn(move || {
                    loop {
                        let Ok(next) = next_work(&rx, &mut tx) else {
                            return;
                        };
                        let Some((id, f)) = next else { continue };
                        tx.send((id, f(Dispatch::Run)));
                    }
                });
            done.push(drx);
        }
        if let Runner::Inline { done: old } =
            std::mem::replace(&mut self.runner, Runner::Workers { work, done })
        {
            self.left.extend(old);
        }
    }

    /// Whether results wait to be taken.
    pub fn has_done(&self) -> bool {
        if !self.left.is_empty() || self.posts.any.load(Ordering::Acquire) {
            return true;
        }
        match &self.runner {
            Runner::Inline { done } => !done.is_empty(),
            Runner::Workers { done, .. } => done.iter().any(|d| !d.is_empty()),
        }
    }

    /// Jobs started and not yet landed.
    pub fn in_flight(&self) -> usize {
        self.pending.len()
    }

    fn take_done(&mut self) -> Vec<(JobId, Output)> {
        let mut out: Vec<(JobId, Output)> = self.left.drain(..).collect();
        match &mut self.runner {
            Runner::Inline { done } => out.extend(done.drain(..)),
            Runner::Workers { done, .. } => {
                for d in done.iter_mut() {
                    while let Some(r) = d.recv() {
                        out.push(r);
                    }
                }
            }
        }
        out
    }
}

impl World {
    /// Runs `work` on a worker and then `done` with its result on the Content thread, in a later
    /// turn. `work` gets only what it captures (a snapshot, bytes): never the World. Returns the
    /// job, which [`World::cancel_job`] cancels (its result is then dropped when it comes).
    pub fn job<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut World, T) + 'static,
    ) -> JobId {
        let id = self.jobs.next;
        self.try_job((), move |()| work(), done).unwrap_or(id)
    }

    /// Transfer an owned input to a worker. When the queue is disconnected,
    /// recover that same input without running the work or its completion.
    /// This lets an editor keep its current store and retry safely.
    pub fn try_job<I: Send + 'static, T: Send + 'static>(
        &mut self,
        input: I,
        work: impl FnOnce(I) -> T + Send + 'static,
        done: impl FnOnce(&mut World, T) + 'static,
    ) -> Result<JobId, I> {
        let id = self.jobs.next;
        self.jobs.next += 1;
        self.jobs.stats.started += 1;
        self.jobs.pending.insert(
            id,
            Box::new(move |w: &mut World, out: Output| {
                if let Ok(t) = out.downcast::<T>() {
                    done(w, *t);
                }
            }),
        );
        let f: Work = Box::new(move |dispatch| match dispatch {
            Dispatch::Run => Box::new(work(input)) as Output,
            Dispatch::ReturnInput => Box::new(input) as Output,
        });
        match &mut self.jobs.runner {
            Runner::Inline { done } => done.push_back((id, f(Dispatch::Run))),
            Runner::Workers { work, .. } => {
                if let Err(mpsc::SendError((_, rejected))) = work.send((id, f)) {
                    self.cancel_job(id);
                    let input = rejected(Dispatch::ReturnInput);
                    return Err(*input.downcast::<I>().expect("original job input"));
                }
            }
        }
        Ok(id)
    }

    /// The job's result is no longer wanted: it is dropped when it comes.
    pub fn cancel_job(&mut self, id: JobId) {
        if self.jobs.pending.remove(&id).is_some() {
            self.jobs.stats.cancelled += 1;
        }
    }

    /// Results that came back: each job's `done`, in the order they finished; then what other
    /// threads posted, in the order they posted it.
    pub(crate) fn jobs_landed(&mut self) {
        for (id, out) in self.jobs.take_done() {
            if let Some(done) = self.jobs.pending.remove(&id) {
                self.jobs.stats.finished += 1;
                done(self, out);
            }
        }
        if self.jobs.posts.any.swap(false, Ordering::AcqRel) {
            let posted: Vec<Posted> = self
                .jobs
                .posts
                .queue
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            for f in posted {
                self.jobs.stats.posted += 1;
                f(self);
            }
        }
    }

    /// A handle another thread posts work to this Content thread through ([`Poster`]).
    pub fn poster(&self) -> Poster {
        Poster(self.jobs.posts.clone())
    }
}

/// A worker's next piece of work. While results wait on the worker's side for room in the ring
/// to Content (Content was slow to take them), it waits at most 2 ms and retries them, so the
/// last results never stay behind; otherwise it sleeps until work comes. `Err` once the queue is
/// gone.
pub(crate) fn next_work<J, R>(
    rx: &std::sync::Mutex<std::sync::mpsc::Receiver<J>>,
    tx: &mut lince_wire::Sender<R>,
) -> Result<Option<J>, ()> {
    if tx.spilled() > 0 && tx.is_abandoned() {
        return Err(());
    }
    tx.flush();
    if tx.spilled() > 0 {
        // The other worker can hold the input mutex indefinitely in recv().
        // A timeout on recv_timeout would only start *after* taking that lock.
        // Drain our own output first, even if no further job ever arrives.
        std::thread::sleep(std::time::Duration::from_millis(2));
        return Ok(None);
    }
    rx.lock().map_err(|_| ())?.recv().map(Some).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reactive::RtExt;

    #[test]
    fn a_spilled_result_stops_retrying_when_content_has_gone() {
        let (work, input) = mpsc::channel::<u32>();
        work.send(41).unwrap();
        let (mut output, results) = lince_wire::mailbox(1, None);
        output.send(17);
        output.send(23);
        drop(results);
        let shared = Mutex::new(input);
        assert_eq!(next_work(&shared, &mut output), Err(()));
    }

    #[test]
    fn the_last_completion_drains_while_an_idle_peer_holds_the_input_mutex() {
        use std::time::Duration;

        let (work, input) = mpsc::channel::<u32>();
        let shared = Arc::new(Mutex::new(input));
        // The idle worker is waiting in recv(). Keep its lock across both
        // the full ring and the consumer's first read, with no new input.
        let idle = shared.lock().unwrap();
        let receiver = shared.clone();
        let (mut output, mut results) = lince_wire::mailbox(1, None);
        output.send(17);
        output.send(23);
        assert_eq!(output.spilled(), 1);
        let (report, observed) = mpsc::channel();
        let (resume, room) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let first = next_work(&receiver, &mut output);
            report.send(first).unwrap();
            if first == Ok(None) && room.recv().is_ok() {
                // The next iteration must flush before it too waits for work.
                let _ = next_work(&receiver, &mut output);
            }
        });
        let retry = observed.recv_timeout(Duration::from_secs(5));
        let first = results.recv();
        let _ = resume.send(());
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while retry == Ok(Ok(None)) && results.is_empty() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        let last = results.recv();
        drop(idle);
        drop(work);
        worker.join().unwrap();
        assert_eq!(retry, Ok(Ok(None)));
        assert_eq!((first, last, results.recv()), (Some(17), Some(23), None));
    }

    #[test]
    fn a_disconnected_queue_returns_the_original_input_without_running_either_closure() {
        let mut w = crate::world::tests::world();
        let (work, receiver) = mpsc::channel();
        drop(receiver);
        w.jobs.runner = Runner::Workers {
            work,
            done: Vec::new(),
        };
        let input = Box::new(42u64);
        let address = std::ptr::from_ref(input.as_ref());
        let result = w.try_job(
            input,
            |_| panic!("work ran"),
            |_, ()| panic!("done ran"),
        );
        let returned = result.unwrap_err();
        assert_eq!(std::ptr::from_ref(returned.as_ref()), address);
        assert_eq!(w.jobs.in_flight(), 0);
        assert_eq!(w.jobs.stats.cancelled, 1);
        assert!(!w.jobs.has_done());
    }

    /// A job's result comes back on the Content thread after the turn that started it; a
    /// cancelled job's result is dropped.
    #[test]
    fn a_result_lands_in_a_later_turn_and_a_cancelled_one_never() {
        let mut w = crate::world::tests::world();
        let got = w.signal(0u64);
        w.job(
            || (1..=100u64).sum::<u64>(),
            move |w: &mut World, s: u64| w.set(got, s),
        );
        let gone = w.job(|| 7u64, move |w: &mut World, s: u64| w.set(got, s));
        w.cancel_job(gone);
        assert_eq!(
            w.peek(got),
            Some(0),
            "nothing lands while the turn that started it runs"
        );
        assert!(w.jobs.has_done());
        w.jobs_landed();
        assert_eq!(w.peek(got), Some(5050));
        assert_eq!(
            w.jobs.stats,
            JobStats {
                started: 2,
                finished: 1,
                cancelled: 1,
                posted: 0
            }
        );
        assert_eq!(w.jobs.in_flight(), 0);
    }

    /// What another thread posts runs on the Content thread in its next turn, in order.
    #[test]
    fn posted_work_runs_in_the_next_turn() {
        let mut w = crate::world::tests::world();
        let got = w.signal(Vec::<u32>::new());
        let poster = w.poster();
        let t = std::thread::spawn(move || {
            for k in 0..3u32 {
                poster.post(move |w: &mut World| {
                    let mut v = w.peek(got).unwrap_or_default();
                    v.push(k);
                    w.set(got, v);
                });
            }
        });
        t.join().unwrap();
        assert!(w.jobs.has_done(), "work waits");
        w.jobs_landed();
        assert_eq!(w.peek(got), Some(vec![0, 1, 2]));
        assert!(!w.jobs.has_done());
        assert_eq!(w.jobs.stats.posted, 3);
    }
}
