use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::bus::{MutationId, Progress, Reply};

static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PROGRESSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn activity() -> (u64, u64) {
    (
        ASKED.load(Ordering::Relaxed),
        PROGRESSED.load(Ordering::Relaxed),
    )
}

pub type Outcome = Result<Option<Reply>, Arc<str>>;
pub type Work = Pin<Box<dyn Future<Output = Outcome> + Send>>;
pub type Parse = fn(
    spec: &str,
    record: Option<&str>,
    uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>>;

pub const PREVIEWS: usize = 4;
pub const PROGRESS_EVERY: Duration = Duration::from_millis(16);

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

pub fn parse(
    spec: &str,
    record: Option<&str>,
    uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    RUNNERS.iter().find_map(|p| p(spec, record, uid))
}

pub trait Run: Send + 'static {
    fn preview(&self) -> bool {
        false
    }
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work;
}

#[derive(Clone)]
pub struct RunCtx {
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Progress>>>,
    wake: UnboundedSender<MutationId>,
    id: MutationId,
    data: tokio::sync::watch::Receiver<u64>,
    seen: Arc<std::sync::atomic::AtomicU64>,
}

impl RunCtx {
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn asked(&self) {
        ASKED.fetch_add(1, Ordering::Relaxed);
    }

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

struct Running {
    stop: Arc<AtomicBool>,
    task: tokio::task::AbortHandle,
    progress: Arc<Mutex<Option<Progress>>>,
    sent: Option<Instant>,
    held: bool,
    partial: Option<Reply>,
}

impl Running {
    fn take(&mut self, now: Instant) -> Option<Progress> {
        let p = self.progress.lock().ok()?.take()?;
        self.sent = Some(now);
        if p.partial.is_some() {
            self.partial = p.partial.clone();
        }
        Some(p)
    }
}

pub struct Heard {
    pub ends: UnboundedReceiver<(MutationId, Outcome)>,
    pub wakes: UnboundedReceiver<MutationId>,
}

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

    pub fn data_changed(&self) {
        if !self.running.is_empty() {
            self.data.send_modify(|v| *v = v.wrapping_add(1));
        }
    }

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

    pub fn ended(
        &mut self,
        id: MutationId,
        outcome: Outcome,
    ) -> Option<(Option<Progress>, Outcome)> {
        let r = self.running.remove(&id)?;
        let last = r.progress.lock().ok().and_then(|mut p| p.take());
        Some((last, outcome))
    }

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

    pub fn next_flush(&self) -> Option<Instant> {
        self.running
            .values()
            .filter(|r| r.held)
            .filter_map(|r| r.sent)
            .map(|s| s + PROGRESS_EVERY)
            .min()
    }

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

impl Drop for Runs {
    fn drop(&mut self) {
        for r in self.running.values() {
            r.stop.store(true, Ordering::Release);
            r.task.abort();
        }
    }
}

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
