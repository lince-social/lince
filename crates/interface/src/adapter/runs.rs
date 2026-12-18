//! Runs (Content's C-122; the Program's P-76, `main`'s one-off in the adapter): long work a component
//! asks of the backend — a simulation, an analysis, a preview — with progress, a quick Stop and
//! data at its end.
//!
//! A component plugs its runs in like its computed queries (`computed.rs`): a parser in its adapter
//! file, listed in [`RUNNERS`], reads its own run specs into a [`Run`]. [`Runs`] does the rest for
//! every one alike:
//!
//! - **Each run is its own task** on the Cell's runtime, never awaited inside the request loop, so
//!   a Stop is never queued behind it. At most four previews run at once (Life's Q4); a fifth
//!   waits for a turn.
//! - **Stop ends the work**, not only its display. The run's flag is set, and the run checks it at
//!   most about 10 ms of work apart: blocking work runs on the runtime's blocking threads and
//!   returns when it sees the flag. Its task is aborted at its next await. `Receipt::Stopped`, with
//!   the newest partial result, goes out at once, and the run's end is never reported.
//! - **Progress** is latest-only. A run's progress replaces what was not sent yet and wakes the
//!   loop only when nothing was waiting. At most one message goes out per 16 ms per run; the
//!   newest one not sent goes out before the run's receipt.
//! - **The end** is `Receipt::Done` with the run's reply (data the component's crate types), or its
//!   error.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::bus::{MutationId, Progress, Reply};

/// Every run's asks of the Cell ([`RunCtx::asked`]) and progress reports ([`RunCtx::progress`]),
/// counted for the program's life: what a case's `idle` step compares (`driver::run`).
static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PROGRESSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How often the runs asked the Cell, and reported progress, since the program started.
pub fn activity() -> (u64, u64) {
    (
        ASKED.load(Ordering::Relaxed),
        PROGRESSED.load(Ordering::Relaxed),
    )
}

/// What a run hands back at its end.
pub type Outcome = Result<Option<Reply>, Arc<str>>;
/// A run's work, as a future on the Cell's runtime.
pub type Work = Pin<Box<dyn Future<Output = Outcome> + Send>>;
/// One component's run parser: the run `spec` asks for (`record`: the Record it is about, as a uid;
/// `uid`: any Record's uid from Content's id, for the Records a spec names) when the spec is this
/// component's, or why it does not read; `None` for another component's spec.
pub type Parse = fn(
    spec: &str,
    record: Option<&str>,
    uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>>;

/// At most this many previews run at once (Life's Q4).
pub const PREVIEWS: usize = 4;
/// Progress goes out at most this often per run.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(16);

/// The components' run parsers, asked in order: each component's adapter file adds its line.
pub const RUNNERS: &[Parse] = &[
    crate::demeter::run,
    super::instinct::run,
    super::life::karma_runs::run,
    super::records::run,
    super::spaces::run,
    super::spaces::shader::run,
    super::spaces::drawing::run,
    super::insight::run,
    super::trust::run,
    super::ide::run,
];

/// The run `spec` asks for, from the first component that reads it.
pub fn parse(
    spec: &str,
    record: Option<&str>,
    uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    RUNNERS.iter().find_map(|p| p(spec, record, uid))
}

/// One run of a component, ready to start.
pub trait Run: Send + 'static {
    /// Whether it is a preview (at most [`PREVIEWS`] at once).
    fn preview(&self) -> bool {
        false
    }
    /// The work, on the Cell's runtime. Blocking work goes to `tokio::task::spawn_blocking` and
    /// checks [`RunCtx::stopped`] at most about 10 ms apart.
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work;
}

/// What a run sees while it works: its Stop, where its progress goes, and the Cell's data
/// changing.
#[derive(Clone)]
pub struct RunCtx {
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Progress>>>,
    wake: UnboundedSender<MutationId>,
    id: MutationId,
    /// The data's version (bumped at each data event), and the one the run last saw.
    data: tokio::sync::watch::Receiver<u64>,
    seen: Arc<std::sync::atomic::AtomicU64>,
}

impl RunCtx {
    /// Whether the user stopped the run.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Counts one ask of the Cell for what the run follows (a status read), for [`activity`]:
    /// a run at rest asks nothing.
    pub fn asked(&self) {
        ASKED.fetch_add(1, Ordering::Relaxed);
    }

    /// How far the run got. It replaces the progress not sent yet, and wakes the adapter only
    /// when none was waiting.
    pub fn progress(&self, p: Progress) {
        PROGRESSED.fetch_add(1, Ordering::Relaxed);
        let was_empty = self
            .progress
            .lock()
            .map(|mut slot| slot.replace(p).is_none())
            .unwrap_or(false);
        if was_empty {
            let _ = self.wake.send(self.id);
        }
    }

    /// Resolves at the first data event (`computed::Event::data`: a fact, facts, a refresh) after
    /// the version the run last saw, so a change between two evaluations is not lost; the first
    /// call after the start waits for the next one. A reading that follows the data (Life's K48,
    /// K50) waits here between its values.
    pub fn changed(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut data = self.data.clone();
        let seen = Arc::clone(&self.seen);
        async move {
            loop {
                let now = *data.borrow_and_update();
                if now != seen.swap(now, Ordering::AcqRel) {
                    return;
                }
                if data.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        }
    }
}

/// A run under way.
struct Running {
    stop: Arc<AtomicBool>,
    task: tokio::task::AbortHandle,
    progress: Arc<Mutex<Option<Progress>>>,
    /// When its progress last went out.
    sent: Option<Instant>,
    /// Progress waits for its 16 ms.
    held: bool,
    /// The newest partial result sent.
    partial: Option<Reply>,
}

impl Running {
    /// The progress waiting, taken, as sent `now`.
    fn take(&mut self, now: Instant) -> Option<Progress> {
        let p = self.progress.lock().ok()?.take()?;
        self.sent = Some(now);
        if p.partial.is_some() {
            self.partial = p.partial.clone();
        }
        Some(p)
    }
}

/// What the adapter's loop hears from its runs.
pub struct Heard {
    /// A run's end, with its outcome.
    pub ends: UnboundedReceiver<(MutationId, Outcome)>,
    /// A run has progress waiting.
    pub wakes: UnboundedReceiver<MutationId>,
}

/// The adapter's runs.
pub struct Runs {
    running: HashMap<MutationId, Running>,
    ends: UnboundedSender<(MutationId, Outcome)>,
    wake: UnboundedSender<MutationId>,
    previews: Arc<tokio::sync::Semaphore>,
    data: tokio::sync::watch::Sender<u64>,
}

impl Runs {
    pub fn new() -> (Runs, Heard) {
        let (ends, ends_rx) = tokio::sync::mpsc::unbounded_channel();
        let (wake, wakes) = tokio::sync::mpsc::unbounded_channel();
        let runs = Runs {
            running: HashMap::new(),
            ends,
            wake,
            previews: Arc::new(tokio::sync::Semaphore::new(PREVIEWS)),
            data: tokio::sync::watch::Sender::new(0),
        };
        (
            runs,
            Heard {
                ends: ends_rx,
                wakes,
            },
        )
    }

    /// The Cell's data changed (a data event): the runs waiting in [`RunCtx::changed`] go on.
    pub fn data_changed(&self) {
        if !self.running.is_empty() {
            self.data.send_modify(|v| *v = v.wrapping_add(1));
        }
    }

    /// Starts `work` as its own task on the current runtime; a `preview` waits for one of the
    /// [`PREVIEWS`] turns first.
    pub fn start(
        &mut self,
        id: MutationId,
        preview: bool,
        work: impl FnOnce(RunCtx) -> Work + Send + 'static,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(None));
        let data = self.data.subscribe();
        let seen = Arc::new(std::sync::atomic::AtomicU64::new(*data.borrow()));
        let ctx = RunCtx {
            stop: Arc::clone(&stop),
            progress: Arc::clone(&progress),
            wake: self.wake.clone(),
            id,
            data,
            seen,
        };
        let ends = self.ends.clone();
        let turns = preview.then(|| Arc::clone(&self.previews));
        let task = tokio::spawn(async move {
            let _turn = match turns {
                Some(t) => t.acquire_owned().await.ok(),
                None => None,
            };
            if ctx.stopped() {
                return;
            }
            let outcome = work(ctx).await;
            let _ = ends.send((id, outcome));
        });
        self.running.insert(
            id,
            Running {
                stop,
                task: task.abort_handle(),
                progress,
                sent: None,
                held: false,
                partial: None,
            },
        );
    }

    /// Stops run `id`: its flag set and its task aborted. The newest partial result comes back, or
    /// `None` when no such run is under way (it ended, or was stopped).
    pub fn stop(&mut self, id: MutationId) -> Option<Option<Reply>> {
        let r = self.running.remove(&id)?;
        r.stop.store(true, Ordering::Release);
        r.task.abort();
        let waiting = r
            .progress
            .lock()
            .ok()
            .and_then(|mut p| p.take())
            .and_then(|p| p.partial);
        Some(waiting.or(r.partial))
    }

    /// Run `id` ended with `outcome`: its progress not sent yet and the outcome, or `None` when it
    /// was stopped first.
    pub fn ended(
        &mut self,
        id: MutationId,
        outcome: Outcome,
    ) -> Option<(Option<Progress>, Outcome)> {
        let r = self.running.remove(&id)?;
        let last = r.progress.lock().ok().and_then(|mut p| p.take());
        Some((last, outcome))
    }

    /// Run `id` has progress waiting: it, when 16 ms passed since its last one went out; else it
    /// waits for [`Runs::flush`].
    pub fn woke(&mut self, id: MutationId, now: Instant) -> Option<Progress> {
        let r = self.running.get_mut(&id)?;
        if r.sent
            .is_some_and(|s| now.duration_since(s) < PROGRESS_EVERY)
        {
            r.held = true;
            return None;
        }
        r.take(now)
    }

    /// When the next progress that waits is due.
    pub fn next_flush(&self) -> Option<Instant> {
        self.running
            .values()
            .filter(|r| r.held)
            .filter_map(|r| r.sent)
            .map(|s| s + PROGRESS_EVERY)
            .min()
    }

    /// The progress that waited and is due `now`.
    pub fn flush(&mut self, now: Instant) -> Vec<(MutationId, Progress)> {
        let mut out = Vec::new();
        for (id, r) in &mut self.running {
            if r.held
                && r.sent
                    .is_none_or(|s| now.duration_since(s) >= PROGRESS_EVERY)
            {
                r.held = false;
                if let Some(p) = r.take(now) {
                    out.push((*id, p));
                }
            }
        }
        out
    }
}

/// The adapter going stops every run's work.
impl Drop for Runs {
    fn drop(&mut self) {
        for r in self.running.values() {
            r.stop.store(true, Ordering::Release);
            r.task.abort();
        }
    }
}

/// Exercise a finite owner operation on the same queue as a mounted panel.
/// The fixture owns its Cell, its scratch directories, and the submitted ID.
#[cfg(test)]
pub(crate) async fn finish_for_test(
    id: MutationId, work: impl FnOnce(RunCtx) -> Work + Send + 'static,
) -> Outcome {
    let (mut runs, mut heard) = Runs::new();
    runs.start(id, false, work);
    let (finished, outcome) = tokio::time::timeout(Duration::from_secs(120), heard.ends.recv())
        .await.map_err(|_| Arc::<str>::from("Private adapter run timed out"))?
        .ok_or_else(|| Arc::<str>::from("Adapter closed before reporting an outcome"))?;
    if finished != id { return Err("Mismatched adapter run".into()); }
    runs.ended(id, outcome).ok_or_else(|| Arc::<str>::from("Adapter stopped the run"))?.1
}

#[cfg(test)]
pub(crate) async fn run_for_test(
    engine: Arc<engine::Engine>, id: MutationId, spec: &str,
) -> Outcome {
    let run = parse(spec, None, &|_| None)
        .ok_or_else(|| Arc::<str>::from("Unrecognized adapter run"))?
        .map_err(Arc::<str>::from)?;
    finish_for_test(id, move |ctx| run.start(engine, ctx)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize};

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime")
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// `main`'s condition: a Stop ends the backend's work, not only its display. Blocking work
    /// checking its flag returns, does nothing more, and its end is never reported.
    #[test]
    fn a_stopped_run_ends_its_work() {
        runtime().block_on(async {
            let (mut runs, mut heard) = Runs::new();
            let steps = Arc::new(AtomicU64::new(0));
            let ended = Arc::new(AtomicBool::new(false));
            let (s, e) = (Arc::clone(&steps), Arc::clone(&ended));
            runs.start(1, false, move |ctx| {
                Box::pin(async move {
                    let work = tokio::task::spawn_blocking(move || {
                        while !ctx.stopped() {
                            std::thread::sleep(Duration::from_millis(1));
                            let n = s.fetch_add(1, Ordering::Relaxed) + 1;
                            ctx.progress(Progress {
                                done: n,
                                ..Progress::default()
                            });
                        }
                        e.store(true, Ordering::Release);
                    });
                    work.await
                        .map(|()| None)
                        .map_err(|_| Arc::<str>::from("the work panicked"))
                })
            });
            let woke = tokio::time::timeout(Duration::from_secs(10), heard.wakes.recv())
                .await
                .expect("progress in time");
            assert_eq!(woke, Some(1));
            assert!(
                runs.woke(1, Instant::now()).is_some_and(|p| p.done >= 1),
                "its progress"
            );
            assert_eq!(
                runs.stop(1),
                Some(None),
                "stopped at once, with no partial result"
            );
            until("the work to end", || ended.load(Ordering::Acquire)).await;
            let n = steps.load(Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert_eq!(steps.load(Ordering::Relaxed), n, "it does nothing more");
            while let Ok((id, outcome)) = heard.ends.try_recv() {
                assert!(
                    runs.ended(id, outcome).is_none(),
                    "a stopped run's end is not reported"
                );
            }
            assert_eq!(runs.stop(1), None, "stopped once");
        });
    }

    /// Four previews run at once and a fifth waits its turn; each run ends with its data, after
    /// its newest progress.
    #[test]
    fn previews_take_turns_and_a_run_ends_with_its_data() {
        runtime().block_on(async {
            let (mut runs, mut heard) = Runs::new();
            let gate = Arc::new(tokio::sync::Semaphore::new(0));
            let started = Arc::new(AtomicUsize::new(0));
            for id in 1..=5u64 {
                let (g, st) = (Arc::clone(&gate), Arc::clone(&started));
                runs.start(id, true, move |ctx| {
                    Box::pin(async move {
                        st.fetch_add(1, Ordering::SeqCst);
                        if g.acquire().await.map(|p| p.forget()).is_err() {
                            return Err(Arc::<str>::from("closed"));
                        }
                        ctx.progress(Progress {
                            done: 1,
                            total: 1,
                            ..Progress::default()
                        });
                        Ok(Some(Reply::new(id)))
                    })
                });
            }
            until("four previews to start", || {
                started.load(Ordering::SeqCst) == 4
            })
            .await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert_eq!(
                started.load(Ordering::SeqCst),
                4,
                "the fifth waits for a turn"
            );
            gate.add_permits(5);
            let mut done = Vec::new();
            while done.len() < 5 {
                let (id, outcome) =
                    tokio::time::timeout(Duration::from_secs(10), heard.ends.recv())
                        .await
                        .expect("ends in time")
                        .expect("open");
                let (last, result) = runs.ended(id, outcome).expect("a run under way");
                assert_eq!(last.map(|p| p.done), Some(1), "its newest progress first");
                let reply = result.expect("its data").expect("a reply");
                assert_eq!(reply.get::<u64>(), Some(&id));
                done.push(id);
            }
            done.sort_unstable();
            assert_eq!(done, [1, 2, 3, 4, 5]);
        });
    }

    /// A reading that follows the data waits for the next data event, and one that came while it
    /// evaluated is not lost.
    #[test]
    fn a_run_waits_for_the_data_to_change() {
        runtime().block_on(async {
            let (mut runs, mut heard) = Runs::new();
            let (tx, rx) = std::sync::mpsc::channel();
            runs.start(3, false, move |ctx| {
                Box::pin(async move {
                    for value in 1..=2u64 {
                        ctx.changed().await;
                        let _ = tx.send(value);
                    }
                    Ok(None)
                })
            });
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(rx.try_recv().is_err(), "no data event yet: it waits");
            runs.data_changed();
            let (first, rx) =
                tokio::task::spawn_blocking(move || (rx.recv_timeout(Duration::from_secs(10)), rx))
                    .await
                    .expect("joined");
            assert_eq!(first, Ok(1));
            runs.data_changed();
            let (id, outcome) = tokio::time::timeout(Duration::from_secs(10), heard.ends.recv())
                .await
                .expect("ends in time")
                .expect("open");
            assert!(
                runs.ended(id, outcome).is_some_and(|(_, r)| r.is_ok()),
                "it saw both"
            );
            assert_eq!(rx.try_recv(), Ok(2));
        });
    }

    /// At most one progress message per 16 ms per run, the newest; a run wakes the adapter only
    /// when nothing was waiting.
    #[test]
    fn progress_is_the_newest_at_most_every_16_ms() {
        runtime().block_on(async {
            let (mut runs, mut heard) = Runs::new();
            let (tx, rx) = std::sync::mpsc::channel();
            runs.start(9, false, move |ctx| {
                let _ = tx.send(ctx);
                Box::pin(std::future::pending::<Outcome>())
            });
            let ctx = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(10)))
                .await
                .expect("joined")
                .expect("the run's context");
            let p = |done| Progress {
                done,
                total: 10,
                ..Progress::default()
            };
            ctx.progress(p(1));
            assert_eq!(heard.wakes.recv().await, Some(9));
            let t0 = Instant::now();
            assert_eq!(
                runs.woke(9, t0).map(|p| p.done),
                Some(1),
                "the first goes out"
            );
            ctx.progress(p(2));
            assert_eq!(heard.wakes.try_recv().ok(), Some(9));
            assert_eq!(
                runs.woke(9, t0 + Duration::from_millis(5)),
                None,
                "within 16 ms it waits"
            );
            ctx.progress(p(3));
            assert!(heard.wakes.try_recv().is_err(), "no wake while one waits");
            assert_eq!(runs.next_flush(), Some(t0 + PROGRESS_EVERY));
            assert!(runs.flush(t0 + Duration::from_millis(10)).is_empty());
            let flushed: Vec<(MutationId, u64)> = runs
                .flush(t0 + PROGRESS_EVERY)
                .into_iter()
                .map(|(id, p)| (id, p.done))
                .collect();
            assert_eq!(flushed, [(9, 3)], "the newest, once due");
            assert_eq!(runs.next_flush(), None);
            assert_eq!(runs.stop(9), Some(None));
        });
    }
}
