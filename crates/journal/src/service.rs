//! The journal thread (`05n` §1–2): the only thread that touches the scene's files.
//!
//! Interaction threads hold a [`Sender`] each: a wait-free single-producer queue that never
//! blocks; when it is full the batch waits with the sender and goes first next time. The journal
//! thread drains every queue, keeps only the newest camera (and summary) per item among what it
//! drained, appends, syncs within 50 ms, and hands snapshots to a writer thread so a slow disk
//! never holds back the next sync.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::core::{Cleanup, Config, JournalCore, Nanos, SnapshotJob, Stats, SyncTask};
use crate::recover::Recovered;
use crate::storage::{DirStorage, Storage};
use lince_scene::Scene;
use lince_scene::model::Text;
use lince_scene::op::{ApplyError, Batch, Query, UndoGroup};
use lince_scene::undo::Undone;

/// How to run the journal.
#[derive(Clone, Debug)]
pub struct Options {
    pub config: Config,
    /// Messages each sender's queue holds before batches wait with the sender.
    pub queue: usize,
    /// Number of senders: one per thread that changes saved state.
    pub senders: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            config: Config::default(),
            queue: 4_096,
            senders: 2,
        }
    }
}

enum Msg {
    Batch(Batch),
    Flush {
        token: u64,
        waiter: Option<Thread>,
    },
    Snapshot,
    /// A copy of the saved scene, answered once the batches drained with it are applied.
    Read(mpsc::Sender<Scene>),
    /// A look at the saved scene, run once the batches drained with it are applied; no copy.
    Query(Query),
    RetireModels {
        candidates: BTreeSet<Text>,
        retire: Box<dyn FnOnce(Option<BTreeSet<Text>>) + Send>,
    },
    Version(mpsc::Sender<(u64, Scene)>),
    Commit {
        version: u64,
        live: Box<dyn FnOnce() -> bool + Send>,
        batch: Batch,
        reply: mpsc::Sender<Result<(), String>>,
    },
    /// Undo (or redo) the newest user action, in queue order: after every batch this sender
    /// pushed before.
    Undo {
        redo: bool,
        review: Option<(u64, Box<dyn FnOnce() -> bool + Send>)>,
        reply: mpsc::Sender<Option<Undone>>,
    },
}

/// Something the owner of the journal should know.
#[derive(Debug)]
pub enum Event {
    /// The disk refused a write or a sync; the journal keeps the data and retries. Show it.
    SaveFailed(String),
    /// An op was refused by the journal's copy of the scene and not saved: the sender's state and
    /// the saved state disagree (a bug in the sender).
    Rejected { group: UndoGroup, error: ApplyError },
    /// A snapshot is durable.
    Snapshot {
        seq: u64,
        bytes: u64,
        #[cfg(feature = "measure")]
        write: Duration,
    },
    /// A snapshot is taking longer than its deadline; nothing is lost.
    SnapshotSlow,
}

/// A flush that was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushToken(u64);

/// Copies of the whole saved scene the journals of this process made for others (a read, a
/// versioned read, a conditional batch's trial).
static SCENE_COPIES: AtomicU64 = AtomicU64::new(0);

/// How many copies of the whole saved scene the journals of this process have made for others
/// since it started: what stage 005c's bridge between a model document and the canvas keeps at
/// zero.
pub fn scene_copies() -> u64 {
    SCENE_COPIES.load(Ordering::Relaxed)
}

/// Why a blocking flush did not succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlushError {
    Timeout,
    /// The disk failed; the journal still holds the data and keeps trying.
    SaveFailed,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    failed: AtomicBool,
    /// What an undo and a redo would do now, by their actions' labels (P-71).
    labels: std::sync::Mutex<(Option<Text>, Option<Text>)>,
}

impl Shared {
    fn fail(&self, events: &mut rtrb::Producer<Event>, e: &io::Error) {
        self.failed.store(true, Ordering::Release);
        let _ = events.push(Event::SaveFailed(e.to_string()));
    }
}

/// What an undo and a redo would do now, for an Undo command's name ("Undo move of 'Kanban'").
#[derive(Clone)]
pub struct UndoLabels(Arc<Shared>);

impl std::fmt::Debug for UndoLabels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("UndoLabels").field(&self.get()).finish()
    }
}

impl UndoLabels {
    /// The labels of the newest undoable and the newest redoable action.
    pub fn get(&self) -> (Option<Text>, Option<Text>) {
        self.0.labels.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

/// One thread's way into the journal. Never blocks.
pub struct Sender {
    tx: rtrb::Producer<Msg>,
    spill: VecDeque<Msg>,
    journal: Thread,
    acked: Arc<AtomicU64>,
    /// Copies of the whole saved scene the journal made for this sender's requests.
    copies: Arc<AtomicU64>,
    next_token: u64,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender")
            .field("waiting", &self.spill.len())
            .field("acked", &self.acked.load(Ordering::Relaxed))
            .finish()
    }
}

impl Sender {
    /// Hands a batch to the journal.
    pub fn push(&mut self, batch: Batch) {
        if !batch.ops.is_empty() {
            self.send(Msg::Batch(batch));
        }
    }

    fn send(&mut self, msg: Msg) {
        self.pump();
        if !self.spill.is_empty() {
            self.spill.push_back(msg);
            return;
        }
        match self.tx.push(msg) {
            Ok(()) => self.journal.unpark(),
            Err(rtrb::PushError::Full(msg)) => self.spill.push_back(msg),
        }
    }

    /// Moves batches that waited because the queue was full; call once per turn. True when none
    /// waits any more.
    pub fn pump(&mut self) -> bool {
        let mut moved = false;
        while let Some(msg) = self.spill.pop_front() {
            match self.tx.push(msg) {
                Ok(()) => moved = true,
                Err(rtrb::PushError::Full(msg)) => {
                    self.spill.push_front(msg);
                    break;
                }
            }
        }
        if moved {
            self.journal.unpark();
        }
        self.spill.is_empty()
    }

    /// Batches waiting with the sender because the queue was full.
    pub fn waiting(&self) -> usize {
        self.spill.len()
    }

    /// Asks for everything this sender pushed so far to be made durable now.
    pub fn flush(&mut self) -> FlushToken {
        self.next_token += 1;
        let token = self.next_token;
        self.send(Msg::Flush {
            token,
            waiter: None,
        });
        FlushToken(token)
    }

    /// Whether the flush `token` is done.
    pub fn is_flushed(&self, token: FlushToken) -> bool {
        self.acked.load(Ordering::Acquire) >= token.0
    }

    /// Flushes and waits, at most `timeout`. Only for threads that may wait (quitting, tools).
    pub fn flush_blocking(&mut self, timeout: Duration) -> Result<(), FlushError> {
        self.next_token += 1;
        let token = self.next_token;
        self.send(Msg::Flush {
            token,
            waiter: Some(thread::current()),
        });
        let deadline = Instant::now() + timeout;
        loop {
            if self.acked.load(Ordering::Acquire) >= token {
                return if self.shared.failed.load(Ordering::Acquire) {
                    Err(FlushError::SaveFailed)
                } else {
                    Ok(())
                };
            }
            let all_queued = self.pump();
            let now = Instant::now();
            if now >= deadline {
                return Err(FlushError::Timeout);
            }
            let wait = if all_queued {
                deadline - now
            } else {
                (deadline - now).min(Duration::from_millis(1))
            };
            thread::park_timeout(wait);
        }
    }

    /// Asks for a snapshot now rather than at the autosave interval.
    pub fn request_snapshot(&mut self) {
        self.send(Msg::Snapshot);
    }

    /// Asks for a copy of the saved scene as the journal holds it once it has applied everything
    /// this sender pushed before, and what the other senders' queues held when it took this
    /// request. The journal clones it on its own thread; the answer comes on the receiver. For a
    /// component that reads the scene off the interaction threads (a custom Castle's capture), never
    /// for a frame path.
    pub fn read_scene(&mut self) -> mpsc::Receiver<Scene> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Read(tx));
        rx
    }

    /// Runs `query` on the saved scene once the journal has applied everything this sender
    /// pushed before, on the journal's thread. The query looks at the scene in place and sends
    /// on the little it takes: no copy is made. For the same callers as [`Sender::read_scene`],
    /// never for a frame path.
    pub fn query(&mut self, query: Query) {
        self.send(Msg::Query(query));
    }

    /// How many copies of the whole saved scene the journal has made for this sender's own
    /// requests (reads, versioned reads, conditional batches' trials): a query makes none.
    pub fn scene_copies(&self) -> u64 {
        self.copies.load(Ordering::Relaxed)
    }

    /// The caller does the file inspection and deletion off-thread. Only detach
    /// a bounded batch of unreferenced names on the journal's serialized lane.
    /// A concurrent edit awaiting sync returns None. The caller can retry.
    pub fn retire_models(
        &mut self,
        candidates: BTreeSet<Text>,
        retire: impl FnOnce(Option<BTreeSet<Text>>) + Send + 'static,
    ) {
        self.send(Msg::RetireModels {
            candidates,
            retire: Box::new(retire),
        });
    }

    /// Reads a versioned scene for a conditional batch prepared on a worker.
    pub fn read_version(&mut self) -> mpsc::Receiver<(u64, Scene)> {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Version(reply));
        answer
    }

    /// Commits a complete batch only if the scene still has the observed version
    /// and the caller still has its authority. A flush separately reports durability.
    pub fn commit(
        &mut self,
        version: u64,
        live: Box<dyn FnOnce() -> bool + Send>,
        batch: Batch,
    ) -> mpsc::Receiver<Result<(), String>> {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Commit {
            version,
            live,
            batch,
            reply,
        });
        answer
    }

    /// Undoes the newest user action (`redo`: redoes the newest undone one) once the journal has
    /// applied everything this sender pushed before. The answer comes on the receiver: what was
    /// applied (journaled as one unit of the action's group) and what changed since and was left
    /// alone, or `None` when there was nothing to undo (P-71).
    pub fn undo(&mut self, redo: bool) -> mpsc::Receiver<Option<Undone>> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Undo { redo, review: None, reply: tx });
        rx
    }

    /// Same queue and history as undo. Refuse when another edit, or the
    /// expiry of the reviewed decision, came first on the writer.
    pub fn undo_at(
        &mut self, redo: bool, version: u64, live: Box<dyn FnOnce() -> bool + Send>,
    ) -> mpsc::Receiver<Option<Undone>> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Undo { redo, review: Some((version,live)), reply: tx });
        rx
    }
}

impl lince_scene::BatchSink for Sender {
    fn push(&mut self, batch: Batch) {
        Sender::push(self, batch);
    }
    fn pump(&mut self) -> bool {
        Sender::pump(self)
    }
    fn read_scene(&mut self) -> Option<mpsc::Receiver<Scene>> {
        Some(Sender::read_scene(self))
    }
    fn query(&mut self, query: Query) -> bool {
        Sender::query(self, query);
        true
    }
    fn scene_copies(&self) -> Option<u64> {
        Some(Sender::scene_copies(self))
    }
    fn undo(&mut self, redo: bool) -> Option<mpsc::Receiver<Option<Undone>>> {
        Some(Sender::undo(self, redo))
    }
    fn undo_at(&mut self,redo:bool,version:u64,live:Box<dyn FnOnce()->bool+Send>)
        ->Option<mpsc::Receiver<Option<Undone>>> {
        Some(Sender::undo_at(self,redo,version,live))
    }
}

impl Drop for Sender {
    /// Batches still waiting for room are handed over before the sender goes, for at most two
    /// seconds: senders are dropped when their thread ends, not on a frame path.
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.pump() && Instant::now() < deadline && !self.shared.stop.load(Ordering::Acquire)
        {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The running journal. Dropping it stops the thread after a final sync.
pub struct Journal {
    thread: Option<JoinHandle<Stats>>,
    journal: Thread,
    shared: Arc<Shared>,
    events: rtrb::Consumer<Event>,
}

impl std::fmt::Debug for Journal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Journal")
            .field("running", &self.thread.is_some())
            .finish()
    }
}

impl Journal {
    /// Opens the journal in `dir`: recovers the saved scene, starts the thread, returns the
    /// senders. Recovery runs on the calling thread.
    pub fn open(dir: &Path, options: Options) -> io::Result<(Journal, Recovered, Vec<Sender>)> {
        Journal::open_with(DirStorage::open(dir)?, options)
    }

    /// As [`Journal::open`], over any storage.
    pub fn open_with<S: Storage>(
        storage: S,
        options: Options,
    ) -> io::Result<(Journal, Recovered, Vec<Sender>)> {
        let epoch = Instant::now();
        let (core, recovered) = JournalCore::open(storage, options.config.clone(), 0)?;
        let shared = Arc::new(Shared::default());
        let (event_tx, events) = rtrb::RingBuffer::new(1_024);
        let mut lanes = Vec::new();
        let mut halves = Vec::new();
        for _ in 0..options.senders.max(1) {
            let (tx, rx) = rtrb::RingBuffer::new(options.queue.max(16));
            let acked = Arc::new(AtomicU64::new(0));
            let copies = Arc::new(AtomicU64::new(0));
            lanes.push(Lane {
                rx,
                acked: Arc::clone(&acked),
                copies: Arc::clone(&copies),
            });
            halves.push((tx, acked, copies));
        }
        let thread_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("journal".into())
            .spawn(move || run(core, lanes, event_tx, thread_shared, epoch))?;
        let journal = handle.thread().clone();
        let senders = halves
            .into_iter()
            .map(|(tx, acked, copies)| Sender {
                tx,
                spill: VecDeque::new(),
                journal: journal.clone(),
                acked,
                copies,
                next_token: 0,
                shared: Arc::clone(&shared),
            })
            .collect();
        Ok((
            Journal {
                thread: Some(handle),
                journal,
                shared,
                events,
            },
            recovered,
            senders,
        ))
    }

    /// The next event, if any.
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop().ok()
    }

    /// What an undo and a redo would do now, kept current by the journal's thread.
    pub fn undo_labels(&self) -> UndoLabels {
        UndoLabels(Arc::clone(&self.shared))
    }

    /// Whether a write or sync has failed since the start.
    pub fn has_failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    /// Stops the thread after it has written and synced everything sent before this call
    /// (J4: quitting completes only after a flush).
    pub fn close(mut self) -> Stats {
        self.stop()
    }

    /// An exchange cannot treat a failed final flush as a committed save.
    pub fn close_for_exchange(mut self) -> std::io::Result<()> {
        self.shared.stop.store(true, Ordering::Release);
        self.journal.unpark();
        let stats = self.thread.take().and_then(|h|h.join().ok())
            .ok_or_else(||std::io::Error::other("Scene journal stopped unexpectedly"))?;
        if self.has_failed() || stats.rejected != 0 {
            return Err(std::io::Error::other("Scene writes failed. Keep the original Cell and recover the scene before exchange."));
        }
        Ok(())
    }

    fn stop(&mut self) -> Stats {
        self.shared.stop.store(true, Ordering::Release);
        self.journal.unpark();
        self.thread
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.stop();
        }
    }
}

struct Lane {
    rx: rtrb::Consumer<Msg>,
    acked: Arc<AtomicU64>,
    /// Copies of the whole saved scene made for this lane's requests.
    copies: Arc<AtomicU64>,
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Among drained messages, drops a single-op, non-undoable batch when a later one replaces the
/// same field of the same item (camera, summary) and nothing in between creates or removes it.
fn coalesce(drained: &mut Vec<(usize, Msg)>) {
    let mut newest: HashSet<(u8, lince_scene::Pid)> = HashSet::new();
    let mut drop = vec![false; drained.len()];
    for (i, (_, msg)) in drained.iter().enumerate().rev() {
        let Msg::Batch(batch) = msg else {
            newest.clear();
            continue;
        };
        for op in &batch.ops {
            if let Some(pid) = op.lifetime_of() {
                newest.retain(|(_, p)| *p != pid);
            }
        }
        if let ([op], 0) = (batch.ops.as_slice(), batch.group)
            && let Some(key) = op.coalesce_key()
            && !newest.insert(key)
        {
            drop[i] = true;
        }
    }
    let mut i = 0;
    drained.retain(|_| {
        let keep = !drop[i];
        i += 1;
        keep
    });
}

/// Work of the writer thread.
enum WriterJob {
    Write(Box<SnapshotJob>),
    Remove(Cleanup),
}

/// A snapshot written by the writer thread, or old files removed.
enum Written {
    Snapshot {
        seq: u64,
        bytes: u64,
        #[cfg(feature = "measure")]
        encode: Duration,
        #[cfg(feature = "measure")]
        write: Duration,
        result: io::Result<()>,
    },
    Removed(io::Result<()>),
}

/// A sync run by the syncer thread.
struct Synced {
    id: u64,
    took: Duration,
    ended: Nanos,
    result: io::Result<()>,
}

/// After joining the sync helper, report every failure even if the final retry succeeds.
fn drain_syncs<S: Storage>(
    core: &mut JournalCore<S>,
    completed: mpsc::Receiver<Synced>,
    now: &dyn Fn() -> Nanos,
    shared: &Shared,
    events: &mut rtrb::Producer<Event>,
) {
    for done in completed {
        if let Err(e) = core.finish_sync(done.id, done.result, done.took, done.ended) {
            shared.fail(events, &e);
        }
    }
    if let Err(e) = core.sync_now(now) {
        shared.fail(events, &e);
    }
}

/// The writer has stopped. Finish snapshots and report errors without queuing new cleanup.
fn drain_writes<S: Storage>(
    core: &mut JournalCore<S>,
    completed: mpsc::Receiver<Written>,
    now: &dyn Fn() -> Nanos,
    shared: &Shared,
    events: &mut rtrb::Producer<Event>,
) {
    for written in completed {
        let result = match written {
            Written::Snapshot { seq, result, .. } => {
                core.finish_snapshot(seq, result, now()).map(|_| ())
            }
            Written::Removed(result) => result,
        };
        if let Err(e) = result {
            shared.fail(events, &e);
        }
    }
}

/// One helper thread that runs jobs in order and wakes the journal after each.
fn helper<J: Send + 'static, D: Send + 'static>(
    name: &str,
    journal: Thread,
    mut work: impl FnMut(J) -> D + Send + 'static,
) -> io::Result<(mpsc::Sender<J>, mpsc::Receiver<D>, JoinHandle<()>)> {
    let (job_tx, job_rx) = mpsc::channel::<J>();
    let (done_tx, done_rx) = mpsc::channel::<D>();
    let handle = thread::Builder::new().name(name.into()).spawn(move || {
        while let Ok(job) = job_rx.recv() {
            let _ = done_tx.send(work(job));
            journal.unpark();
        }
    })?;
    Ok((job_tx, done_rx, handle))
}

fn run<S: Storage>(
    mut core: JournalCore<S>,
    mut lanes: Vec<Lane>,
    mut events: rtrb::Producer<Event>,
    shared: Arc<Shared>,
    epoch: Instant,
) -> Stats {
    let now = move || epoch.elapsed().as_nanos() as u64;
    let emit = |events: &mut rtrb::Producer<Event>, e: Event| {
        let _ = events.push(e);
    };
    let me = thread::current();
    let syncer = helper("journal-sync", me.clone(), move |task: SyncTask| {
        let started = now();
        let result = task.run.run();
        let ended = now();
        Synced {
            id: task.id,
            took: Duration::from_nanos(ended.saturating_sub(started)),
            ended,
            result,
        }
    });
    let mut writer_storage = core.storage().snapshot_writer();
    let writer = helper("journal-snapshot", me, move |job: WriterJob| match job {
        WriterJob::Write(job) => {
            #[cfg(feature = "measure")]
            let t0 = Instant::now();
            let bytes = job.encode();
            #[cfg(feature = "measure")]
            let encode = t0.elapsed();
            let result = writer_storage.write(job.seq, &bytes);
            Written::Snapshot {
                seq: job.seq,
                bytes: bytes.len() as u64,
                #[cfg(feature = "measure")]
                encode,
                #[cfg(feature = "measure")]
                write: t0.elapsed() - encode,
                result,
            }
        }
        WriterJob::Remove(cleanup) => {
            Written::Removed(writer_storage.remove(&cleanup.snapshots, &cleanup.segments))
        }
    });
    let (Ok((sync_tx, sync_rx, sync_thread)), Ok((snap_tx, snap_rx, snap_thread))) =
        (syncer, writer)
    else {
        shared.fail(
            &mut events,
            &io::Error::other("the journal's helper threads could not start"),
        );
        let _ = core.sync_now(&now);
        return core.stats().clone();
    };
    let send_sync = |_core: &mut JournalCore<S>, task: SyncTask| {
        #[cfg(feature = "measure")]
        _core.note_sync_sent(task.id, now());
        let _ = sync_tx.send(task);
    };
    let handoff_due = |core: &mut JournalCore<S>, events: &mut rtrb::Producer<Event>| match core
        .begin_due_sync(now())
    {
        Ok(Some(task)) => send_sync(core, task),
        Ok(None) => {}
        Err(e) => shared.fail(events, &e),
    };
    let mut drained: Vec<(usize, Msg)> = Vec::new();
    type Waiter = (u64, usize, u64, Option<Thread>);
    let mut waiting: VecDeque<Waiter> = VecDeque::new();
    let mut want_snapshot = false;
    let ack = |lanes: &[Lane], lane: usize, token: u64, waiter: Option<Thread>| {
        lanes[lane].acked.fetch_max(token, Ordering::AcqRel);
        if let Some(w) = waiter {
            w.unpark();
        }
    };
    let collect = |core: &mut JournalCore<S>,
                   lanes: &[Lane],
                   events: &mut rtrb::Producer<Event>,
                   waiting: &mut VecDeque<Waiter>| {
        while let Ok(done) = sync_rx.try_recv() {
            if let Err(e) = core.finish_sync(done.id, done.result, done.took, done.ended) {
                shared.fail(events, &e);
            }
            // The helper completes jobs in order. A flush either starts a new
            // job or joins the newest one, so its waiters are ordered too.
            while let Some((_, lane, token, waiter)) = waiting.pop_front_if(|w| w.0 <= done.id) {
                ack(lanes, lane, token, waiter);
            }
        }
    };
    loop {
        let stopping = shared.stop.load(Ordering::Acquire);
        collect(&mut core, &lanes, &mut events, &mut waiting);
        // A completion can make the next batch due immediately. Start it before
        // handling more scene work, even when producers keep the queues full.
        handoff_due(&mut core, &mut events);
        for (i, lane) in lanes.iter_mut().enumerate() {
            // A producer may refill slots while we pop. Leave refills for the next turn.
            for _ in 0..lane.rx.slots() {
                let Ok(msg) = lane.rx.pop() else { break };
                drained.push((i, msg));
            }
        }
        coalesce(&mut drained);
        let (t, wall) = (now(), wall_ms());
        let mut reads = Vec::new();
        let mut queries: Vec<Query> = Vec::new();
        let mut retirements = Vec::new();
        let mut versions = Vec::new();
        // A write, scene copy or callback can take us past the deadline.
        // Recheck between them, including before waiting for the labels lock.
        let before_work = |core: &mut JournalCore<S>, events: &mut _, waiting: &mut _| {
            if !core.is_synced() {
                collect(core, &lanes, events, waiting);
                handoff_due(core, events);
            }
        };
        let relabel = |core: &mut JournalCore<S>, events: &mut _, waiting: &mut _| {
            before_work(core, events, waiting);
            if let Ok(mut labels) = shared.labels.lock() {
                *labels = core.undo_labels();
            }
        };
        for (lane, msg) in drained.drain(..) {
            if matches!(&msg, Msg::Batch(_) | Msg::Commit { .. } | Msg::Undo { .. }) {
                before_work(&mut core, &mut events, &mut waiting);
            }
            match msg {
                Msg::Batch(batch) => {
                    let (pushed, result) = core.push(t, wall, &batch);
                    if batch.group != 0 && pushed.written > 0 {
                        relabel(&mut core, &mut events, &mut waiting);
                    }
                    for (_, error) in pushed.rejected {
                        emit(
                            &mut events,
                            Event::Rejected {
                                group: batch.group,
                                error,
                            },
                        );
                    }
                    if let Err(e) = result {
                        shared.fail(&mut events, &e);
                    }
                }
                Msg::Flush { token, waiter } => {
                    // Submit this sender's prefix now. A later edit in the
                    // same drain may block before we can service the next one.
                    let covering = match core.begin_sync() {
                        Ok(Some(task)) => {
                            let id = task.id;
                            send_sync(&mut core, task);
                            Some(id)
                        }
                        Ok(None) => core.last_sync_in_flight(),
                        Err(e) => {
                            shared.fail(&mut events, &e);
                            None
                        }
                    };
                    match covering {
                        Some(id) => waiting.push_back((id, lane, token, waiter)),
                        None => ack(&lanes, lane, token, waiter),
                    }
                }
                Msg::Snapshot => want_snapshot = true,
                Msg::Read(tx) => reads.push((lane, tx)),
                Msg::Query(query) => queries.push(query),
                Msg::RetireModels { candidates, retire } => {
                    retirements.push((candidates, retire));
                }
                Msg::Version(reply) => versions.push((lane, reply)),
                Msg::Commit {
                    version,
                    live,
                    batch,
                    reply,
                } => {
                    let result = (|| {
                        if core.next_seq() != version {
                            return Err(
                                "The scene changed. Inspect it before editing again.".into()
                            );
                        }
                        SCENE_COPIES.fetch_add(1, Ordering::Relaxed);
                        lanes[lane].copies.fetch_add(1, Ordering::Relaxed);
                        let mut trial = core.scene().clone();
                        for op in &batch.ops {
                            trial.apply(op).map_err(|error| error.to_string())?;
                        }
                        before_work(&mut core, &mut events, &mut waiting);
                        if !live() {
                            return Err("The scene request was cancelled.".into());
                        }
                        let (_, disk) = core.push(t, wall, &batch);
                        if let Err(e) = disk {
                            shared.fail(&mut events, &e);
                        }
                        relabel(&mut core, &mut events, &mut waiting);
                        Ok(())
                    })();
                    let _ = reply.send(result);
                }
                Msg::Undo { redo, review, reply } => {
                    if review.is_some_and(|(version,live)| core.next_seq()!=version || !live()) {
                        let _ = reply.send(None);
                        continue;
                    }
                    let (undone, result) = core.undo(t, wall, redo);
                    relabel(&mut core, &mut events, &mut waiting);
                    let _ = reply.send(undone);
                    if let Err(e) = result {
                        shared.fail(&mut events, &e);
                    }
                }
            }
        }
        // Another sender in the same drain may have restored a reference.
        // Decide after every lane's edits and only against a durable scene.
        for (mut candidates, retire) in retirements {
            before_work(&mut core, &mut events, &mut waiting);
            // A refill deferred to the next turn might restore one of the candidates.
            if !core.is_synced()
                || shared.failed.load(Ordering::Acquire)
                || lanes.iter().any(|lane| !lane.rx.is_empty())
            {
                retire(None);
                continue;
            }
            core.model_sources(|id| {
                candidates.remove(id);
            });
            retire(Some(candidates));
        }
        SCENE_COPIES.fetch_add((versions.len() + reads.len()) as u64, Ordering::Relaxed);
        for (lane, reply) in versions {
            before_work(&mut core, &mut events, &mut waiting);
            lanes[lane].copies.fetch_add(1, Ordering::Relaxed);
            let _ = reply.send((core.next_seq(), core.scene().clone()));
        }
        for (lane, tx) in reads {
            before_work(&mut core, &mut events, &mut waiting);
            lanes[lane].copies.fetch_add(1, Ordering::Relaxed);
            let _ = tx.send(core.scene().clone());
        }
        for query in queries {
            before_work(&mut core, &mut events, &mut waiting);
            query(core.scene());
        }
        match core.tick(now(), wall) {
            Ok(tick) => {
                for task in tick.syncs {
                    send_sync(&mut core, task);
                }
                if let Some(job) = tick.snapshot {
                    let _ = snap_tx.send(WriterJob::Write(Box::new(job)));
                }
                if tick.overrun {
                    emit(&mut events, Event::SnapshotSlow);
                }
            }
            Err(e) => shared.fail(&mut events, &e),
        }
        if want_snapshot && !core.snapshot_pending() {
            want_snapshot = false;
            match core.start_snapshot(now(), wall) {
                Ok((sync, job)) => {
                    if let Some(task) = sync {
                        send_sync(&mut core, task);
                    }
                    if let Some(job) = job {
                        let _ = snap_tx.send(WriterJob::Write(Box::new(job)));
                    }
                }
                Err(e) => shared.fail(&mut events, &e),
            }
        }
        collect(&mut core, &lanes, &mut events, &mut waiting);
        while let Ok(written) = snap_rx.try_recv() {
            match written {
                Written::Snapshot {
                    seq,
                    bytes,
                    #[cfg(feature = "measure")]
                    encode,
                    #[cfg(feature = "measure")]
                    write,
                    result,
                } => {
                    #[cfg(feature = "measure")]
                    core.note_snapshot(bytes, encode);
                    match core.finish_snapshot(seq, result, now()) {
                        Ok(cleanup) => {
                            emit(
                                &mut events,
                                Event::Snapshot {
                                    seq,
                                    bytes,
                                    #[cfg(feature = "measure")]
                                    write,
                                },
                            );
                            if !cleanup.is_empty() {
                                let _ = snap_tx.send(WriterJob::Remove(cleanup));
                            }
                        }
                        Err(e) => shared.fail(&mut events, &e),
                    }
                }
                Written::Removed(Err(e)) => shared.fail(&mut events, &e),
                Written::Removed(Ok(())) => {}
            }
        }
        if lanes.iter().any(|l| !l.rx.is_empty()) {
            continue;
        }
        if stopping {
            break;
        }
        let t = now();
        match core.due() {
            Some(due) if due > t => thread::park_timeout(Duration::from_nanos(due - t)),
            Some(_) => {}
            None => thread::park(),
        }
    }
    drop(sync_tx);
    if sync_thread.join().is_err() {
        shared.fail(
            &mut events,
            &io::Error::other("journal sync helper panicked"),
        );
    }
    drain_syncs(&mut core, sync_rx, &now, &shared, &mut events);
    for (_, lane, token, waiter) in waiting.drain(..) {
        ack(&lanes, lane, token, waiter);
    }
    drop(snap_tx);
    if snap_thread.join().is_err() {
        shared.fail(
            &mut events,
            &io::Error::other("journal snapshot writer panicked"),
        );
    }
    drain_writes(&mut core, snap_rx, &now, &shared, &mut events);
    core.stats().clone()
}

#[cfg(test)]
mod tests;
