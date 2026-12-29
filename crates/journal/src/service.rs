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

#[derive(Clone, Debug)]
pub struct Options {
    pub config: Config,
    pub queue: usize,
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
    Read(mpsc::Sender<Scene>),
    Query(Query),
    RetireModels {
        candidates: BTreeSet<Text>,
        retire: Box<dyn FnOnce(Option<BTreeSet<Text>>) + Send>,
    },
    Version {
        persistent: bool,
        reply: mpsc::Sender<(u64, Scene)>,
    },
    Keep {
        workspace: lince_scene::Pid,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Commit {
        version: u64,
        live: Box<dyn FnOnce() -> bool + Send>,
        batch: Batch,
        reply: Box<dyn FnOnce(Result<bool, CommitError>) + Send>,
    },
    Undo {
        redo: bool,
        review: Option<(u64, Box<dyn FnOnce() -> bool + Send>)>,
        reply: mpsc::Sender<Option<Undone>>,
    },
}

#[derive(Debug)]
pub enum Event {
    SaveFailed(String),
    Rejected {
        group: UndoGroup,
        error: ApplyError,
    },
    Snapshot {
        seq: u64,
        bytes: u64,
        #[cfg(feature = "measure")]
        write: Duration,
    },
    SnapshotSlow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushToken(u64);

static SCENE_COPIES: AtomicU64 = AtomicU64::new(0);

pub fn scene_copies() -> u64 {
    SCENE_COPIES.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlushError {
    Timeout,
    SaveFailed,
}

#[derive(Debug)]
pub enum CommitError {
    Changed,
    Refused(String),
}

impl From<String> for CommitError {
    fn from(message: String) -> Self {
        Self::Refused(message)
    }
}

impl From<CommitError> for String {
    fn from(error: CommitError) -> Self {
        match error {
            CommitError::Changed => "The scene changed. Inspect it before editing again.".into(),
            CommitError::Refused(message) => message,
        }
    }
}

#[derive(Default)]
struct Shared {
    sequence: AtomicU64,
    durable: AtomicU64,
    workspace_sequence: AtomicU64,
    workspace_created: AtomicU64,
    placement_settled: AtomicU64,
    any_workspace: AtomicU64,
    workspace_changes: [AtomicU64; 32],
    stop: AtomicBool,
    failed: AtomicBool,
    labels: std::sync::Mutex<(Option<Text>, Option<Text>)>,
}

impl Shared {
    fn workspace_stamp(&self, pid: lince_scene::Pid) -> &AtomicU64 {
        &self.workspace_changes[pid.0 as usize % self.workspace_changes.len()]
    }

    fn changed(&self, sequence: u64, scene: &Scene, ops: &[lince_scene::SceneOp]) {
        use lince_scene::{Pid, SceneOp, WorkspaceValue};
        let mut changed = false;
        for op in ops {
            match op {
                SceneOp::AddWorkspace(_) => {
                    self.workspace_created.store(sequence, Ordering::Release)
                }
                SceneOp::SetPlacement {
                    value:
                        lince_scene::PlacementValue::Pos(_)
                        | lince_scene::PlacementValue::Natural(_)
                        | lince_scene::PlacementValue::Pin(_),
                    ..
                } => self.placement_settled.store(sequence, Ordering::Release),
                _ => (),
            }
            let workspace = match op {
                SceneOp::SetOutput { .. }
                | SceneOp::SetWorkspace {
                    value: WorkspaceValue::Cameras(_),
                    ..
                }
                | SceneOp::Setting { pid: Pid::NIL, .. } => continue,
                SceneOp::SetWorkspace { pid, .. } => Some(*pid),
                SceneOp::Setting { pid, .. } if scene.workspaces.contains_key(pid) => Some(*pid),
                SceneOp::Setting { pid, .. }
                | SceneOp::SetPlacement { pid, .. }
                | SceneOp::SetSpatial { pid, .. } => scene.placements.get(pid).map(|p| p.workspace),
                _ => None,
            };
            changed = true;
            let Some(pid) = workspace else {
                self.any_workspace.store(sequence, Ordering::Release);
                continue;
            };
            self.workspace_stamp(pid).store(sequence, Ordering::Release);
        }
        if changed {
            self.workspace_sequence.store(sequence, Ordering::Release);
        }
    }

    fn fail(&self, events: &mut rtrb::Producer<Event>, e: &io::Error) {
        self.failed.store(true, Ordering::Release);
        let _ = events.push(Event::SaveFailed(e.to_string()));
    }

    fn confirm<S: Storage>(&self, core: &JournalCore<S>) {
        if core.is_synced() {
            self.durable.store(core.version(), Ordering::Release);
            self.failed.store(false, Ordering::Release);
        }
    }
}

#[derive(Clone)]
pub struct UndoLabels(Arc<Shared>);

impl std::fmt::Debug for UndoLabels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("UndoLabels").field(&self.get()).finish()
    }
}

impl UndoLabels {
    pub fn get(&self) -> (Option<Text>, Option<Text>) {
        self.0.labels.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

pub struct Sender {
    tx: rtrb::Producer<Msg>,
    spill: VecDeque<Msg>,
    journal: Thread,
    acked: Arc<AtomicU64>,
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
    pub fn save_failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    pub fn durable(&self, version: u64) -> bool {
        self.shared.durable.load(Ordering::Acquire) >= version && !self.save_failed()
    }

    pub fn workspace_sequence(&self) -> u64 {
        self.shared.workspace_sequence.load(Ordering::Acquire)
    }

    pub fn checkpoint_due(&self, last: u64, on_move: bool) -> bool {
        self.shared.workspace_created.load(Ordering::Acquire) > last
            || on_move && self.shared.placement_settled.load(Ordering::Acquire) > last
    }

    pub fn workspace_changed_since(&self, pid: lince_scene::Pid, sequence: u64) -> bool {
        self.shared.any_workspace.load(Ordering::Acquire) > sequence
            || self.shared.workspace_stamp(pid).load(Ordering::Acquire) > sequence
    }

    pub fn sequence(&self) -> u64 {
        self.shared.sequence.load(Ordering::Acquire)
    }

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

    pub fn waiting(&self) -> usize {
        self.spill.len()
    }

    pub fn flush(&mut self) -> FlushToken {
        self.next_token += 1;
        let token = self.next_token;
        self.send(Msg::Flush {
            token,
            waiter: None,
        });
        FlushToken(token)
    }

    pub fn is_flushed(&self, token: FlushToken) -> bool {
        self.acked.load(Ordering::Acquire) >= token.0
    }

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

    pub fn request_snapshot(&mut self) {
        self.send(Msg::Snapshot);
    }

    pub fn read_scene(&mut self) -> mpsc::Receiver<Scene> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Read(tx));
        rx
    }

    pub fn query(&mut self, query: Query) {
        self.send(Msg::Query(query));
    }

    pub fn scene_copies(&self) -> u64 {
        self.copies.load(Ordering::Relaxed)
    }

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

    pub fn read_version(&mut self) -> mpsc::Receiver<(u64, Scene)> {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Version {
            persistent: false,
            reply,
        });
        answer
    }

    pub fn read_persistent_version(&mut self) -> mpsc::Receiver<(u64, Scene)> {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Version {
            persistent: true,
            reply,
        });
        answer
    }

    pub fn keep_temporary(
        &mut self,
        workspace: lince_scene::Pid,
    ) -> mpsc::Receiver<Result<(), String>> {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Keep { workspace, reply });
        answer
    }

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
            reply: Box::new(move |result| {
                let _ = reply.send(result.map(|_| ()).map_err(String::from));
            }),
        });
        answer
    }

    pub fn commit_status(
        &mut self,
        version: u64,
        live: Box<dyn FnOnce() -> bool + Send>,
        batch: Batch,
    ) -> mpsc::Receiver<Result<bool, CommitError>> {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Commit {
            version,
            live,
            batch,
            reply: Box::new(move |result| {
                let _ = reply.send(result);
            }),
        });
        answer
    }

    pub fn undo(&mut self, redo: bool) -> mpsc::Receiver<Option<Undone>> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Undo {
            redo,
            review: None,
            reply: tx,
        });
        rx
    }

    pub fn undo_at(
        &mut self,
        redo: bool,
        version: u64,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> mpsc::Receiver<Option<Undone>> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Undo {
            redo,
            review: Some((version, live)),
            reply: tx,
        });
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
    fn undo_at(
        &mut self,
        redo: bool,
        version: u64,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Option<mpsc::Receiver<Option<Undone>>> {
        Some(Sender::undo_at(self, redo, version, live))
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.pump() && Instant::now() < deadline && !self.shared.stop.load(Ordering::Acquire)
        {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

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
    pub fn open(dir: &Path, options: Options) -> io::Result<(Journal, Recovered, Vec<Sender>)> {
        Journal::open_with(DirStorage::open(dir)?, options)
    }

    pub fn open_with<S: Storage>(
        storage: S,
        options: Options,
    ) -> io::Result<(Journal, Recovered, Vec<Sender>)> {
        let epoch = Instant::now();
        let (core, recovered) = JournalCore::open(storage, options.config.clone(), 0)?;
        let shared = Arc::new(Shared::default());
        shared.sequence.store(core.version(), Ordering::Release);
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

    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop().ok()
    }

    pub fn undo_labels(&self) -> UndoLabels {
        UndoLabels(Arc::clone(&self.shared))
    }

    pub fn has_failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    pub fn close(mut self) -> Stats {
        self.stop()
    }

    pub fn close_for_exchange(mut self) -> std::io::Result<()> {
        self.shared.stop.store(true, Ordering::Release);
        self.journal.unpark();
        let stats = self
            .thread
            .take()
            .and_then(|h| h.join().ok())
            .ok_or_else(|| std::io::Error::other("Scene journal stopped unexpectedly"))?;
        if self.has_failed() || stats.rejected != 0 {
            return Err(std::io::Error::other(
                "Scene writes failed. Keep the original Cell and recover the scene before exchange.",
            ));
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
    copies: Arc<AtomicU64>,
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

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

enum WriterJob {
    Write(Box<SnapshotJob>),
    Remove(Cleanup),
}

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

struct Synced {
    id: u64,
    took: Duration,
    ended: Nanos,
    result: io::Result<()>,
}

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
            shared.confirm(core);
            while let Some((_, lane, token, waiter)) = waiting.pop_front_if(|w| w.0 <= done.id) {
                ack(lanes, lane, token, waiter);
            }
        }
    };
    loop {
        let stopping = shared.stop.load(Ordering::Acquire);
        collect(&mut core, &lanes, &mut events, &mut waiting);
        handoff_due(&mut core, &mut events);
        for (i, lane) in lanes.iter_mut().enumerate() {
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
                    if pushed.persisted > 0 {
                        shared.changed(core.version(), core.scene(), &batch.ops);
                    }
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
                        None => {
                            shared.confirm(&core);
                            ack(&lanes, lane, token, waiter);
                        }
                    }
                }
                Msg::Snapshot => want_snapshot = true,
                Msg::Read(tx) => reads.push((lane, tx)),
                Msg::Query(query) => queries.push(query),
                Msg::RetireModels { candidates, retire } => {
                    retirements.push((candidates, retire));
                }
                Msg::Version { persistent, reply } => versions.push((lane, persistent, reply)),
                Msg::Keep { workspace, reply } => {
                    let result = core
                        .keep_temporary(workspace, t, wall)
                        .map(|cleanup| {
                            if !cleanup.is_empty() {
                                let _ = snap_tx.send(WriterJob::Remove(cleanup));
                            }
                            shared
                                .workspace_created
                                .store(core.version(), Ordering::Release);
                            shared
                                .workspace_stamp(workspace)
                                .store(core.version(), Ordering::Release);
                            shared
                                .workspace_sequence
                                .store(core.version(), Ordering::Release);
                        })
                        .map_err(|error| error.to_string());
                    relabel(&mut core, &mut events, &mut waiting);
                    let _ = reply.send(result);
                }
                Msg::Commit {
                    version,
                    live,
                    batch,
                    reply,
                } => {
                    let result = (|| {
                        if core.version() != version {
                            return Err(CommitError::Changed);
                        }
                        SCENE_COPIES.fetch_add(1, Ordering::Relaxed);
                        lanes[lane].copies.fetch_add(1, Ordering::Relaxed);
                        let mut trial = core.scene().clone();
                        for op in &batch.ops {
                            trial.apply(op).map_err(|error| error.to_string())?;
                        }
                        before_work(&mut core, &mut events, &mut waiting);
                        if !live() {
                            return Err(CommitError::Refused(
                                "The scene request was cancelled.".into(),
                            ));
                        }
                        let (pushed, disk) = core.push(t, wall, &batch);
                        if let Some((_, error)) = pushed.rejected.first() {
                            return Err(error.to_string().into());
                        }
                        if pushed.persisted > 0 {
                            shared.changed(core.version(), core.scene(), &batch.ops);
                        }
                        if let Err(e) = disk {
                            shared.fail(&mut events, &e);
                        }
                        relabel(&mut core, &mut events, &mut waiting);
                        Ok(pushed.persisted > 0)
                    })();
                    reply(result);
                }
                Msg::Undo {
                    redo,
                    review,
                    reply,
                } => {
                    if review.is_some_and(|(version, live)| core.version() != version || !live()) {
                        let _ = reply.send(None);
                        continue;
                    }
                    let durable_before = core.next_seq();
                    let (undone, result) = core.undo(t, wall, redo);
                    if let Some(group) = &undone
                        && core.next_seq() != durable_before
                    {
                        shared.changed(core.version(), core.scene(), &group.applied);
                    }
                    relabel(&mut core, &mut events, &mut waiting);
                    let _ = reply.send(undone);
                    if let Err(e) = result {
                        shared.fail(&mut events, &e);
                    }
                }
            }
        }
        for (mut candidates, retire) in retirements {
            before_work(&mut core, &mut events, &mut waiting);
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
        shared.sequence.store(core.version(), Ordering::Release);
        shared.confirm(&core);
        SCENE_COPIES.fetch_add((versions.len() + reads.len()) as u64, Ordering::Relaxed);
        for (lane, persistent, reply) in versions {
            before_work(&mut core, &mut events, &mut waiting);
            lanes[lane].copies.fetch_add(1, Ordering::Relaxed);
            let scene = if persistent {
                core.persistent_scene()
            } else {
                core.scene().clone()
            };
            let _ = reply.send((core.version(), scene));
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
                        Err(e) => emit(&mut events, Event::SaveFailed(e.to_string())),
                    }
                }
                Written::Removed(Err(e)) => emit(&mut events, Event::SaveFailed(e.to_string())),
                Written::Removed(Ok(())) => {}
            }
        }
        shared.confirm(&core);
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
