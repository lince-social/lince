//! The journal's state machine, free of threads and clocks so that tests can drive it in
//! simulated time against a disk that crashes (`02f` §15.2).
//!
//! On every batch: apply to the shadow, append whole checksummed entries at once. Within 50 ms of
//! the first entry not yet durable: a sync task, which the caller runs on another thread while
//! appends continue — so a crash of the process loses only what never reached the journal, and a
//! slow disk delays durability, never the next append. When the oldest change not in a snapshot
//! is older than the autosave interval: a snapshot task over a copy of the shadow, and a new
//! segment; when the snapshot is durable, what it covers is dropped.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use crate::codec::{Writer, put_entry};
use crate::frame;
use crate::recover::{Recovered, recover};
use crate::snapshot;
use crate::storage::{Fsync, Storage};
use lince_scene::model::{Scene, Text};
use lince_scene::op::{ApplyError, Batch};
use lince_scene::undo::{UndoHistory, Undone};

/// Monotonic time in nanoseconds, from an epoch the caller chooses.
pub type Nanos = u64;

/// Timing and retention of the journal.
#[derive(Clone, Debug)]
pub struct Config {
    /// An entry is durable at most this long after it reached the journal (design: 50 ms), as
    /// long as the disk's syncs are fast enough to allow it.
    pub durable_within: Duration,
    /// How long the journal waits after the first entry not yet durable to gather more before it
    /// syncs. Shortened automatically when syncs are slow, so `durable_within` still holds.
    pub commit_delay: Duration,
    /// A snapshot is written once the oldest change it would cover is this old (design: 30 s).
    pub autosave: Duration,
    /// A snapshot still being written after this long is reported as slow (design: 5 s).
    pub snapshot_deadline: Duration,
    /// Snapshots kept, newest first; segments are kept back to the oldest of them, so recovery
    /// can fall back when the newest snapshot is unreadable.
    pub keep_snapshots: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            durable_within: Duration::from_millis(50),
            commit_delay: Duration::from_millis(20),
            autosave: Duration::from_secs(30),
            snapshot_deadline: Duration::from_secs(5),
            keep_snapshots: 2,
        }
    }
}

/// A snapshot to encode and write, of the shadow as it stood after entry `seq`.
#[derive(Debug)]
pub struct SnapshotJob {
    pub seq: u64,
    pub wall_ms: u64,
    pub scene: Scene,
}

impl SnapshotJob {
    /// The snapshot file's bytes.
    pub fn encode(&self) -> Vec<u8> {
        snapshot::encode(&self.scene, self.seq, self.wall_ms)
    }
}

/// A sync to run, then report with [`JournalCore::finish_sync`] in the order the tasks were made.
pub struct SyncTask {
    pub id: u64,
    pub run: Box<dyn Fsync>,
}

impl std::fmt::Debug for SyncTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncTask")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// What one batch did.
#[derive(Debug, Default)]
pub struct Pushed {
    /// Entries appended.
    pub written: usize,
    /// Ops refused by the shadow, by index in the batch; they were not written.
    pub rejected: Vec<(usize, ApplyError)>,
}

/// What a tick asks the caller to do.
#[derive(Debug, Default)]
pub struct Tick {
    pub syncs: Vec<SyncTask>,
    pub snapshot: Option<SnapshotJob>,
    /// The snapshot being written passed its deadline (reported once per snapshot).
    pub overrun: bool,
}

struct PendingSync {
    id: u64,
    since: Nanos,
    #[cfg(feature = "measure")]
    sent: Nanos,
}

/// The phases of the sync that set the longest durability wait, all in nanoseconds.
#[cfg(feature = "measure")]
#[derive(Clone, Debug, Default)]
pub struct DurabilityTiming {
    pub id: u64,
    /// From the oldest append to handing the job to the helper.
    pub before_send: Nanos,
    /// From handoff to the start of the sync.
    pub queued: Nanos,
    pub sync: Nanos,
    /// How much of the first two phases elapsed before the previous sync ended.
    pub previous_overlap: Nanos,
}

/// Counters for the record of a run.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub batches: u64,
    pub entries: u64,
    pub bytes: u64,
    pub rejected: u64,
    pub syncs: u64,
    #[cfg(feature = "measure")]
    pub sync_ns_total: u64,
    #[cfg(feature = "measure")]
    pub sync_ns_max: u64,
    /// From the first entry not yet durable to the end of the sync that made it durable.
    #[cfg(feature = "measure")]
    pub durable_ns_max: u64,
    #[cfg(feature = "measure")]
    pub worst_durability: DurabilityTiming,
    /// The same, in 10 ms buckets: [0,10) … [60,70), then ≥ 70 ms.
    #[cfg(feature = "measure")]
    pub durable_hist_10ms: [u64; 8],
    pub snapshots: u64,
    #[cfg(feature = "measure")]
    pub snapshot_bytes_last: u64,
    #[cfg(feature = "measure")]
    pub snapshot_encode_ns_max: u64,
}

#[derive(Debug)]
struct Pending {
    seq: u64,
    started: Nanos,
    warned: bool,
}

/// The journal, without its threads.
pub struct JournalCore<S: Storage> {
    storage: S,
    shadow: Scene,
    next_seq: u64,
    segments: Vec<u64>,
    snapshots: Vec<u64>,
    /// The first append not covered by any sync task made so far.
    unsynced_since: Option<Nanos>,
    /// Sync tasks made and not yet reported, oldest first, with the first append each covers.
    syncing: VecDeque<PendingSync>,
    #[cfg(feature = "measure")]
    last_sync_ended: Nanos,
    next_sync: u64,
    dirty_since: Option<Nanos>,
    pending: Option<Pending>,
    /// Entries framed but not yet handed to the disk (after a write error they wait here).
    unwritten: Vec<u8>,
    /// After a disk error: nothing touches the disk again before this.
    retry_at: Option<Nanos>,
    /// The latest time the caller gave.
    clock: Nanos,
    recent_sync_ns: [u64; 16],
    recent_at: usize,
    config: Config,
    stats: Stats,
    /// The inverses of the last user actions (batches of a group other than 0), and of the
    /// actions undone since the last new one (P-71: the receipts live beside the saved scene's
    /// copy, which alone knows every op's old state).
    undo: UndoHistory,
    redo: UndoHistory,
}

impl<S: Storage> std::fmt::Debug for JournalCore<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JournalCore")
            .field("next_seq", &self.next_seq)
            .field("segments", &self.segments)
            .field("snapshots", &self.snapshots)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

/// Wait before touching the disk again after it refused a write or a sync.
const RETRY: Duration = Duration::from_millis(100);

fn ns(d: Duration) -> Nanos {
    d.as_nanos() as Nanos
}

impl<S: Storage> JournalCore<S> {
    /// Recovers the scene from `storage` and opens a fresh segment for new entries. Returns the
    /// recovered scene for the caller; the journal keeps its own copy.
    pub fn open(
        mut storage: S,
        config: Config,
        now: Nanos,
    ) -> io::Result<(JournalCore<S>, Recovered)> {
        let recovered = recover(&storage)?;
        for seq in &recovered.unreadable_snapshots {
            let _ = storage.remove_snapshot(*seq);
        }
        let base = recovered.next_seq;
        storage.begin_segment(base, &frame::segment_header(base))?;
        let mut segments = recovered.listing.segments.clone();
        if !segments.contains(&base) {
            segments.push(base);
            segments.sort_unstable();
        }
        let consolidate =
            recovered.replayed > 0 || !recovered.notices.is_empty() || recovered.torn_tail;
        let core = JournalCore {
            storage,
            shadow: recovered.scene.clone(),
            next_seq: base,
            segments,
            snapshots: recovered.listing.snapshots.clone(),
            unsynced_since: None,
            syncing: VecDeque::new(),
            #[cfg(feature = "measure")]
            last_sync_ended: 0,
            next_sync: 1,
            dirty_since: consolidate.then_some(now),
            pending: None,
            unwritten: Vec::new(),
            retry_at: None,
            clock: now,
            recent_sync_ns: [0; 16],
            recent_at: 0,
            config,
            stats: Stats::default(),
            undo: UndoHistory::new(),
            redo: UndoHistory::new(),
        };
        Ok((core, recovered))
    }

    /// The journal's copy of the saved scene.
    pub fn scene(&self) -> &Scene {
        &self.shadow
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    /// Sequence number the next entry will take.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Whether everything received so far is durable.
    pub fn is_synced(&self) -> bool {
        self.unsynced_since.is_none() && self.unwritten.is_empty() && self.syncing.is_empty()
    }

    /// The newest sync task made and not yet reported.
    pub fn last_sync_in_flight(&self) -> Option<u64> {
        self.syncing.back().map(|task| task.id)
    }

    pub fn snapshot_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn see(&mut self, now: Nanos) {
        self.clock = self.clock.max(now);
    }

    fn disk_error(&mut self, e: io::Error) -> io::Error {
        self.retry_at = Some(self.clock + ns(RETRY));
        e
    }

    /// Applies a batch to the shadow and appends the ops that applied, as one unit for recovery.
    /// Ops the shadow refuses are reported and not written. The error, if any, is the disk's;
    /// the entries stay queued and are written on a later tick.
    pub fn push(&mut self, now: Nanos, wall_ms: u64, batch: &Batch) -> (Pushed, io::Result<()>) {
        self.see(now);
        let mut out = Pushed::default();
        let mut applied = Vec::with_capacity(batch.ops.len());
        let label = (batch.group != 0).then(|| lince_scene::undo::label(&self.shadow, &batch.ops));
        for (i, op) in batch.ops.iter().enumerate() {
            match self.shadow.apply(op) {
                Ok(inverse) => {
                    applied.push(i);
                    self.undo.record(batch.group, inverse);
                }
                Err(e) => out.rejected.push((i, e)),
            }
        }
        self.stats.rejected += out.rejected.len() as u64;
        if !applied.is_empty() && batch.group != 0 {
            self.undo.label(batch.group, label);
            self.redo.clear();
        }
        self.write_entries(wall_ms, batch.group, applied.iter().map(|&i| &batch.ops[i]));
        out.written = applied.len();
        if out.written > 0 {
            self.stats.batches += 1;
            self.stats.entries += out.written as u64;
            self.dirty_since.get_or_insert(now);
        }
        let result = if self.retry_at.is_some() {
            Ok(())
        } else {
            self.write_out(now)
        };
        (out, result)
    }

    /// Frames `ops` as entries of `group`, the last one closing the unit.
    fn write_entries<'a>(
        &mut self,
        wall_ms: u64,
        group: u64,
        ops: impl ExactSizeIterator<Item = &'a lince_scene::op::SceneOp>,
    ) {
        let n = ops.len();
        for (k, op) in ops.enumerate() {
            let start = frame::begin(&mut self.unwritten);
            put_entry(
                &mut Writer {
                    buf: &mut self.unwritten,
                },
                self.next_seq,
                wall_ms,
                group,
                k + 1 == n,
                op,
            );
            frame::end(&mut self.unwritten, start);
            self.next_seq += 1;
        }
    }

    /// Undoes the newest user action (`redo`: redoes the newest undone one): applies the
    /// inverses whose expected state still holds, newest first, records their own inverses on
    /// the other side, and appends what applied as one unit of the action's group. `None` when
    /// there is nothing to undo; what changed since is reported as conflicts and left alone (R20).
    pub fn undo(
        &mut self,
        now: Nanos,
        wall_ms: u64,
        redo: bool,
    ) -> (Option<Undone>, io::Result<()>) {
        self.see(now);
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(undone) = from.undo_into(&mut self.shadow, to) else {
            return (None, Ok(()));
        };
        self.write_entries(wall_ms, undone.group, undone.applied.iter());
        if !undone.applied.is_empty() {
            self.stats.batches += 1;
            self.stats.entries += undone.applied.len() as u64;
            self.dirty_since.get_or_insert(now);
        }
        let result = if self.retry_at.is_some() {
            Ok(())
        } else {
            self.write_out(now)
        };
        (Some(undone), result)
    }

    /// Models reachable through active placements, stored settings and both histories.
    pub(crate) fn model_sources(&self, mut visit: impl FnMut(&Text)) {
        use lince_scene::model::{Content, Value};
        for p in self.shadow.placements.values() {
            if let Content::Model { source } = &p.content {
                visit(source);
            }
        }
        for value in self.shadow.settings.values() {
            if let Value::Text(source) = value {
                visit(source);
            }
        }
        self.undo.model_sources(&mut visit);
        self.redo.model_sources(visit);
    }

    pub fn undo_labels(&self) -> (Option<Text>, Option<Text>) {
        (
            self.undo.newest_label().cloned(),
            self.redo.newest_label().cloned(),
        )
    }

    fn write_out(&mut self, received: Nanos) -> io::Result<()> {
        if self.unwritten.is_empty() {
            return Ok(());
        }
        if let Err(e) = self.storage.append(&self.unwritten) {
            return Err(self.disk_error(e));
        }
        self.retry_at = None;
        self.stats.bytes += self.unwritten.len() as u64;
        self.unwritten.clear();
        // A sync handed off between batches can advance the clock. Batches
        // drained together still share their original arrival time.
        self.unsynced_since.get_or_insert(received);
        Ok(())
    }

    /// The commit delay in force: the configured one, shortened so that the slowest recent sync
    /// still ends within `durable_within`.
    pub fn commit_delay(&self) -> Duration {
        let slowest = Duration::from_nanos(self.recent_sync_ns.iter().copied().max().unwrap_or(0));
        let budget = self
            .config
            .durable_within
            .saturating_sub(slowest.saturating_mul(3) / 2);
        self.config.commit_delay.min(budget)
    }

    /// The next moment [`JournalCore::tick`] has work, if any. A sync in flight wakes the caller
    /// when it ends; nothing is due for it before.
    pub fn due(&self) -> Option<Nanos> {
        let floor = self.retry_at.unwrap_or(0);
        let mut due: Option<Nanos> = None;
        let mut consider = |at: Nanos| due = Some(due.map_or(at, |d| d.min(at)));
        if !self.unwritten.is_empty() {
            consider(floor);
        }
        if let Some(sync) = self.sync_due() {
            consider(sync);
        }
        if self.pending.is_none()
            && let Some(d) = self.dirty_since
        {
            consider((d + ns(self.config.autosave)).max(floor));
        }
        if let Some(p) = &self.pending
            && !p.warned
        {
            consider(p.started + ns(self.config.snapshot_deadline));
        }
        due
    }

    fn sync_due(&self) -> Option<Nanos> {
        let since = self.unsynced_since?;
        if !self.syncing.is_empty() {
            return None;
        }
        Some((since + ns(self.commit_delay())).max(self.retry_at.unwrap_or(0)))
    }

    /// Hand off a due sync independently of snapshots and scene work.
    pub(crate) fn begin_due_sync(&mut self, now: Nanos) -> io::Result<Option<SyncTask>> {
        if self.sync_due().is_some_and(|due| now >= due) {
            self.see(now);
            self.begin_sync()
        } else {
            Ok(None)
        }
    }

    /// What is due at `now`: writes what a disk error held back, a sync task, a snapshot task.
    pub fn tick(&mut self, now: Nanos, wall_ms: u64) -> io::Result<Tick> {
        self.see(now);
        let mut out = Tick::default();
        if let Some(p) = &mut self.pending
            && !p.warned
            && now >= p.started + ns(self.config.snapshot_deadline)
        {
            p.warned = true;
            out.overrun = true;
        }
        if self.retry_at.is_some_and(|r| now < r) {
            return Ok(out);
        }
        self.write_out(self.clock)?;
        // Rotation already covers the old segment. Do it first so a rotation
        // error cannot drop a due task that only this tick would have returned.
        if self.pending.is_none()
            && let Some(d) = self.dirty_since
            && now >= d + ns(self.config.autosave)
        {
            let (sync, job) = self.start_snapshot(now, wall_ms)?;
            out.syncs.extend(sync);
            out.snapshot = job;
        } else if let Some(task) = self.begin_due_sync(now)? {
            out.syncs.push(task);
        }
        Ok(out)
    }

    /// A sync task covering everything appended so far; `None` when nothing new needs one.
    pub fn begin_sync(&mut self) -> io::Result<Option<SyncTask>> {
        self.begin_sync_with_rotation(None)
    }

    fn begin_sync_with_rotation(
        &mut self,
        next_segment: Option<u64>,
    ) -> io::Result<Option<SyncTask>> {
        self.write_out(self.clock)?;
        // Capture the old segment before switching files. Only register the
        // task after the last fallible step, when we can return it to the caller.
        let prepared = if let Some(since) = self.unsynced_since {
            match self.storage.sync_job() {
                Ok(run) => Some((since, run)),
                Err(e) => return Err(self.disk_error(e)),
            }
        } else {
            None
        };
        if let Some(base) = next_segment {
            if let Err(e) = self
                .storage
                .begin_segment(base, &frame::segment_header(base))
            {
                return Err(self.disk_error(e));
            }
            if !self.segments.contains(&base) {
                self.segments.push(base);
            }
        }
        let Some((since, run)) = prepared else {
            return Ok(None);
        };
        let id = self.next_sync;
        self.next_sync += 1;
        self.unsynced_since = None;
        self.syncing.push_back(PendingSync {
            id,
            since,
            #[cfg(feature = "measure")]
            sent: self.clock,
        });
        Ok(Some(SyncTask { id, run }))
    }

    /// The service can hand a job to the helper later than its creation (e.g. after rotation).
    #[cfg(feature = "measure")]
    pub(crate) fn note_sync_sent(&mut self, id: u64, sent: Nanos) {
        if let Some(task) = self.syncing.iter_mut().rev().find(|task| task.id == id) {
            task.sent = sent;
        }
    }

    /// Takes the outcome of sync task `id`, which took `took`. Tasks are reported in the order
    /// they were made. A failed sync leaves its entries not durable; they are synced again.
    pub fn finish_sync(
        &mut self,
        id: u64,
        result: io::Result<()>,
        took: Duration,
        now: Nanos,
    ) -> io::Result<()> {
        self.see(now);
        let Some(at) = self.syncing.iter().position(|task| task.id == id) else {
            return Ok(());
        };
        let Some(task) = self.syncing.remove(at) else {
            return Ok(());
        };
        let since = task.since;
        #[cfg(feature = "measure")]
        let previous = std::mem::replace(&mut self.last_sync_ended, now);
        if let Err(e) = result {
            self.unsynced_since = Some(self.unsynced_since.map_or(since, |u| u.min(since)));
            return Err(self.disk_error(e));
        }
        let took = ns(took);
        self.recent_sync_ns[self.recent_at] = took;
        self.recent_at = (self.recent_at + 1) % self.recent_sync_ns.len();
        self.stats.syncs += 1;
        #[cfg(feature = "measure")]
        {
            self.stats.sync_ns_total += took;
            self.stats.sync_ns_max = self.stats.sync_ns_max.max(took);
            let durable = now.saturating_sub(since);
            if durable >= self.stats.durable_ns_max {
                self.stats.durable_ns_max = durable;
                let before_sync = durable.saturating_sub(took);
                let before_send = task.sent.saturating_sub(since).min(before_sync);
                self.stats.worst_durability = DurabilityTiming {
                    id,
                    before_send,
                    queued: before_sync - before_send,
                    sync: took,
                    previous_overlap: previous.saturating_sub(since).min(before_sync),
                };
            }
            self.stats.durable_hist_10ms[((durable / 10_000_000) as usize).min(7)] += 1;
        }
        Ok(())
    }

    /// Makes everything received so far durable on this thread (quitting, tests). `clock` reads
    /// the caller's time before and after the sync. Tasks in flight elsewhere are reported as
    /// usual.
    pub fn sync_now(&mut self, clock: &dyn Fn() -> Nanos) -> io::Result<()> {
        let start = clock();
        self.see(start);
        let Some(task) = self.begin_sync()? else {
            return Ok(());
        };
        let result = task.run.run();
        let end = clock();
        self.finish_sync(
            task.id,
            result,
            Duration::from_nanos(end.saturating_sub(start)),
            end,
        )
    }

    /// Starts a snapshot of the shadow after the last entry and begins a new segment. Returns the
    /// sync task that makes the old segment durable on its own (the snapshot is not durable yet)
    /// and the job, to encode and write elsewhere and report with
    /// [`JournalCore::finish_snapshot`]. No job when nothing changed or one is being written.
    pub fn start_snapshot(
        &mut self,
        now: Nanos,
        wall_ms: u64,
    ) -> io::Result<(Option<SyncTask>, Option<SnapshotJob>)> {
        self.see(now);
        if self.pending.is_some() {
            return Ok((None, None));
        }
        let seq = self.next_seq - 1;
        if seq == 0 || self.snapshots.last() == Some(&seq) {
            self.dirty_since = None;
            return Ok((None, None));
        }
        let sync = self.begin_sync_with_rotation(Some(self.next_seq))?;
        self.pending = Some(Pending {
            seq,
            started: now,
            warned: false,
        });
        self.dirty_since = None;
        Ok((
            sync,
            Some(SnapshotJob {
                seq,
                wall_ms,
                scene: self.shadow.clone(),
            }),
        ))
    }

    /// Notes the size and encoding time of a snapshot for the stats.
    #[cfg(feature = "measure")]
    pub fn note_snapshot(&mut self, bytes: u64, encode: Duration) {
        self.stats.snapshot_bytes_last = bytes;
        self.stats.snapshot_encode_ns_max = self.stats.snapshot_encode_ns_max.max(ns(encode));
    }

    /// Takes the outcome of writing snapshot `seq`. On success, returns the snapshots beyond the
    /// kept number and every segment that only covers entries in the oldest kept snapshot, to be
    /// removed on the writer thread. On failure nothing is dropped and another snapshot is
    /// attempted after the autosave interval.
    pub fn finish_snapshot(
        &mut self,
        seq: u64,
        result: io::Result<()>,
        now: Nanos,
    ) -> io::Result<Cleanup> {
        self.see(now);
        if self.pending.as_ref().is_some_and(|p| p.seq == seq) {
            self.pending = None;
        }
        if let Err(e) = result {
            self.dirty_since.get_or_insert(now);
            return Err(e);
        }
        self.stats.snapshots += 1;
        if !self.snapshots.contains(&seq) {
            self.snapshots.push(seq);
            self.snapshots.sort_unstable();
        }
        let keep = self.config.keep_snapshots.max(1);
        let excess = self.snapshots.len().saturating_sub(keep);
        let snapshots: Vec<u64> = self.snapshots.drain(..excess).collect();
        let oldest = self.snapshots[0];
        let mut keep_from = 0;
        for i in 0..self.segments.len().saturating_sub(1) {
            if self.segments[i + 1] <= oldest + 1 {
                keep_from = i + 1;
            }
        }
        let segments = self.segments.drain(..keep_from).collect();
        Ok(Cleanup {
            snapshots,
            segments,
        })
    }
}

/// Files a durable snapshot made unnecessary.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleanup {
    pub snapshots: Vec<u64>,
    pub segments: Vec<u64>,
}

impl Cleanup {
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty() && self.segments.is_empty()
    }
}

#[cfg(test)]
mod tests;
