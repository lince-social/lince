//! The journal thread (`05n` §1–2): the only thread that touches the scene's files.
//!
//! Interaction threads hold a [`Sender`] each: a wait-free single-producer queue that never
//! blocks; when it is full the batch waits with the sender and goes first next time. The journal
//! thread drains every queue, keeps only the newest camera (and summary) per item among what it
//! drained, appends, syncs within 50 ms, and hands snapshots to a writer thread so a slow disk
//! never holds back the next sync.

use std::collections::{HashSet, VecDeque};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::core::{Config, JournalCore, SnapshotJob, Stats};
use crate::op::{ApplyError, Batch, UndoGroup};
use crate::recover::Recovered;
use crate::storage::{DirStorage, Storage};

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
        Options { config: Config::default(), queue: 4_096, senders: 2 }
    }
}

enum Msg {
    Batch(Batch),
    Flush { token: u64, waiter: Option<Thread> },
    Snapshot,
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
    Snapshot { seq: u64, bytes: u64, write: Duration },
    /// A snapshot is taking longer than its deadline; nothing is lost.
    SnapshotSlow,
}

/// A flush that was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushToken(u64);

/// Why a blocking flush did not succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlushError {
    Timeout,
    /// The disk failed; the journal still holds the data and keeps trying.
    SaveFailed,
}

struct Shared {
    stop: AtomicBool,
    failed: AtomicBool,
}

/// One thread's way into the journal. Never blocks.
pub struct Sender {
    tx: rtrb::Producer<Msg>,
    spill: VecDeque<Msg>,
    journal: Thread,
    acked: Arc<AtomicU64>,
    next_token: u64,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender").field("waiting", &self.spill.len()).field("acked", &self.acked.load(Ordering::Relaxed)).finish()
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
        self.send(Msg::Flush { token, waiter: None });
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
        self.send(Msg::Flush { token, waiter: Some(thread::current()) });
        let deadline = Instant::now() + timeout;
        loop {
            if self.acked.load(Ordering::Acquire) >= token {
                return if self.shared.failed.load(Ordering::Acquire) { Err(FlushError::SaveFailed) } else { Ok(()) };
            }
            let all_queued = self.pump();
            let now = Instant::now();
            if now >= deadline {
                return Err(FlushError::Timeout);
            }
            // While our own messages wait for room in the queue, look again soon; once the flush
            // is queued, the journal wakes us when it is done.
            let wait = if all_queued { deadline - now } else { (deadline - now).min(Duration::from_millis(1)) };
            thread::park_timeout(wait);
        }
    }

    /// Asks for a snapshot now rather than at the autosave interval.
    pub fn request_snapshot(&mut self) {
        self.send(Msg::Snapshot);
    }
}

impl Drop for Sender {
    /// Batches still waiting for room are handed over before the sender goes, for at most two
    /// seconds: senders are dropped when their thread ends, not on a frame path.
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.pump() && Instant::now() < deadline && !self.shared.stop.load(Ordering::Acquire) {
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
        f.debug_struct("Journal").field("running", &self.thread.is_some()).finish()
    }
}

impl Journal {
    /// Opens the journal in `dir`: recovers the saved scene, starts the thread, returns the
    /// senders. Recovery runs on the calling thread.
    pub fn open(dir: &Path, options: Options) -> io::Result<(Journal, Recovered, Vec<Sender>)> {
        Journal::open_with(DirStorage::open(dir)?, options)
    }

    /// As [`Journal::open`], over any storage.
    pub fn open_with<S: Storage>(storage: S, options: Options) -> io::Result<(Journal, Recovered, Vec<Sender>)> {
        let epoch = Instant::now();
        let (core, recovered) = JournalCore::open(storage, options.config.clone(), 0)?;
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), failed: AtomicBool::new(false) });
        let (event_tx, events) = rtrb::RingBuffer::new(1_024);
        let mut lanes = Vec::new();
        let mut halves = Vec::new();
        for _ in 0..options.senders.max(1) {
            let (tx, rx) = rtrb::RingBuffer::new(options.queue.max(16));
            let acked = Arc::new(AtomicU64::new(0));
            lanes.push(Lane { rx, acked: Arc::clone(&acked) });
            halves.push((tx, acked));
        }
        let thread_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("journal".into())
            .spawn(move || run(core, lanes, event_tx, thread_shared, epoch))?;
        let journal = handle.thread().clone();
        let senders = halves
            .into_iter()
            .map(|(tx, acked)| Sender { tx, spill: VecDeque::new(), journal: journal.clone(), acked, next_token: 0, shared: Arc::clone(&shared) })
            .collect();
        Ok((Journal { thread: Some(handle), journal, shared, events }, recovered, senders))
    }

    /// The next event, if any.
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop().ok()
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

    fn stop(&mut self) -> Stats {
        self.shared.stop.store(true, Ordering::Release);
        self.journal.unpark();
        self.thread.take().and_then(|h| h.join().ok()).unwrap_or_default()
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
}

fn wall_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Among drained messages, drops a single-op, non-undoable batch when a later one replaces the
/// same field of the same item (camera, summary) and nothing in between creates or removes it.
fn coalesce(drained: &mut Vec<(usize, Msg)>) {
    let mut newest: HashSet<(u8, crate::Pid)> = HashSet::new();
    let mut drop = vec![false; drained.len()];
    for (i, (_, msg)) in drained.iter().enumerate().rev() {
        let Msg::Batch(batch) = msg else { continue };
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

fn run<S: Storage>(mut core: JournalCore<S>, mut lanes: Vec<Lane>, mut events: rtrb::Producer<Event>, shared: Arc<Shared>, epoch: Instant) -> Stats {
    let now = || epoch.elapsed().as_nanos() as u64;
    let emit = |events: &mut rtrb::Producer<Event>, e: Event| {
        let _ = events.push(e);
    };
    let fail = |events: &mut rtrb::Producer<Event>, e: &io::Error| {
        shared.failed.store(true, Ordering::Release);
        let _ = events.push(Event::SaveFailed(e.to_string()));
    };
    let (job_tx, job_rx) = mpsc::channel::<SnapshotJob>();
    let (done_tx, done_rx) = mpsc::channel::<(u64, u64, io::Result<()>, Duration)>();
    let mut writer_storage = core.storage().snapshot_writer();
    let me = thread::current();
    let writer = thread::Builder::new().name("journal-snapshot".into()).spawn(move || {
        while let Ok(job) = job_rx.recv() {
            let t0 = Instant::now();
            let result = writer_storage.write(job.seq, &job.bytes);
            let _ = done_tx.send((job.seq, job.bytes.len() as u64, result, t0.elapsed()));
            me.unpark();
        }
    });
    let writer = match writer {
        Ok(handle) => Some(handle),
        Err(e) => {
            fail(&mut events, &e);
            None
        }
    };
    let mut drained: Vec<(usize, Msg)> = Vec::new();
    let mut flushes: Vec<(usize, u64, Option<Thread>)> = Vec::new();
    let mut want_snapshot = false;
    loop {
        let stopping = shared.stop.load(Ordering::Acquire);
        for (i, lane) in lanes.iter_mut().enumerate() {
            while let Ok(msg) = lane.rx.pop() {
                drained.push((i, msg));
            }
        }
        coalesce(&mut drained);
        let (t, wall) = (now(), wall_ms());
        for (lane, msg) in drained.drain(..) {
            match msg {
                Msg::Batch(batch) => {
                    let (pushed, result) = core.push(t, wall, &batch);
                    for (_, error) in pushed.rejected {
                        emit(&mut events, Event::Rejected { group: batch.group, error });
                    }
                    if let Err(e) = result {
                        fail(&mut events, &e);
                    }
                }
                Msg::Flush { token, waiter } => flushes.push((lane, token, waiter)),
                Msg::Snapshot => want_snapshot = true,
            }
        }
        if !flushes.is_empty() {
            if let Err(e) = core.sync() {
                fail(&mut events, &e);
            }
            for (lane, token, waiter) in flushes.drain(..) {
                lanes[lane].acked.fetch_max(token, Ordering::AcqRel);
                if let Some(w) = waiter {
                    w.unpark();
                }
            }
        }
        match core.tick(now(), wall) {
            Ok(tick) => {
                if let Some(job) = tick.snapshot {
                    let _ = job_tx.send(job);
                }
                if tick.overrun {
                    emit(&mut events, Event::SnapshotSlow);
                }
            }
            Err(e) => fail(&mut events, &e),
        }
        if want_snapshot && !core.snapshot_pending() {
            want_snapshot = false;
            match core.start_snapshot(now(), wall) {
                Ok(Some(job)) => {
                    let _ = job_tx.send(job);
                }
                Ok(None) => {}
                Err(e) => fail(&mut events, &e),
            }
        }
        while let Ok((seq, bytes, result, write)) = done_rx.try_recv() {
            let ok = result.is_ok();
            match core.finish_snapshot(seq, result, now()) {
                Ok(()) if ok => emit(&mut events, Event::Snapshot { seq, bytes, write }),
                Ok(()) => {}
                Err(e) => fail(&mut events, &e),
            }
        }
        if stopping {
            if lanes.iter().any(|l| !l.rx.is_empty()) {
                continue;
            }
            if let Err(e) = core.close() {
                fail(&mut events, &e);
            }
            break;
        }
        let t = now();
        match core.due() {
            Some(due) if due > t => thread::park_timeout(Duration::from_nanos(due - t)),
            Some(_) => {}
            None => thread::park(),
        }
    }
    // Let a snapshot being written finish, so its file is either complete or absent.
    drop(job_tx);
    if let Some(w) = writer {
        let _ = w.join();
    }
    while let Ok((seq, _, result, _)) = done_rx.try_recv() {
        let _ = core.finish_snapshot(seq, result, now());
    }
    core.stats().clone()
}

#[cfg(test)]
mod tests;
