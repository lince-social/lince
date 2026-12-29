use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use crate::codec::{Writer, put_entry};
use crate::frame;
use crate::recover::{Recovered, recover};
use crate::snapshot;
use crate::storage::{Fsync, Storage};
use crate::temporary::Temporary;
use lince_scene::Pid;
use lince_scene::model::{Scene, Text};
use lince_scene::op::{ApplyError, Batch, SceneOp};
use lince_scene::undo::{UndoHistory, Undone};

pub type Nanos = u64;

#[derive(Clone, Debug)]
pub struct Config {
    pub durable_within: Duration,
    pub commit_delay: Duration,
    pub autosave: Duration,
    pub snapshot_deadline: Duration,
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

#[derive(Debug)]
pub struct SnapshotJob {
    pub seq: u64,
    pub wall_ms: u64,
    pub scene: Scene,
}

impl SnapshotJob {
    pub fn encode(&self) -> Vec<u8> {
        snapshot::encode(&self.scene, self.seq, self.wall_ms)
    }
}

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

#[derive(Debug, Default)]
pub struct Pushed {
    pub written: usize,
    pub persisted: usize,
    pub rejected: Vec<(usize, ApplyError)>,
}

#[derive(Debug, Default)]
pub struct Tick {
    pub syncs: Vec<SyncTask>,
    pub snapshot: Option<SnapshotJob>,
    pub overrun: bool,
}

struct PendingSync {
    id: u64,
    since: Nanos,
    through: u64,
    #[cfg(feature = "measure")]
    sent: Nanos,
}

#[cfg(feature = "measure")]
#[derive(Clone, Debug, Default)]
pub struct DurabilityTiming {
    pub id: u64,
    pub before_send: Nanos,
    pub queued: Nanos,
    pub sync: Nanos,
    pub previous_overlap: Nanos,
}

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
    #[cfg(feature = "measure")]
    pub durable_ns_max: u64,
    #[cfg(feature = "measure")]
    pub worst_durability: DurabilityTiming,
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

pub struct JournalCore<S: Storage> {
    storage: S,
    shadow: Scene,
    temporary: Temporary,
    next_seq: u64,
    segments: Vec<u64>,
    snapshots: Vec<u64>,
    unsynced_since: Option<Nanos>,
    syncing: VecDeque<PendingSync>,
    #[cfg(feature = "measure")]
    last_sync_ended: Nanos,
    next_sync: u64,
    dirty_since: Option<Nanos>,
    pending: Option<Pending>,
    unwritten: Vec<u8>,
    retry_at: Option<Nanos>,
    retry_delay: Duration,
    rotate_after: Nanos,
    needs_snapshot: Option<u64>,
    clock: Nanos,
    recent_sync_ns: [u64; 16],
    recent_at: usize,
    config: Config,
    stats: Stats,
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

const RETRY: Duration = Duration::from_millis(100);

fn ns(d: Duration) -> Nanos {
    d.as_nanos() as Nanos
}

impl<S: Storage> JournalCore<S> {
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
            temporary: Temporary::default(),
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
            retry_delay: RETRY,
            rotate_after: 0,
            needs_snapshot: None,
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

    pub fn scene(&self) -> &Scene {
        &self.shadow
    }

    pub fn persistent_scene(&self) -> Scene {
        self.temporary.project(&self.shadow, None)
    }

    pub(crate) fn version(&self) -> u64 {
        self.next_seq + self.temporary.changes
    }

    pub(crate) fn keep_temporary(
        &mut self,
        pid: Pid,
        now: Nanos,
        wall_ms: u64,
    ) -> io::Result<Cleanup> {
        if !crate::temporary::is(&self.shadow, pid) || !self.shadow.workspaces.contains_key(&pid) {
            return Err(io::Error::other("The temporary workspace closed."));
        }
        if !self.is_synced() {
            return Err(io::Error::other(
                "The journal is busy. Try keeping this workspace again.",
            ));
        }
        let scene = self.temporary.project(&self.shadow, Some(pid));
        scene.check().map_err(io::Error::other)?;
        let seq = self.next_seq;
        let bytes = snapshot::encode(&scene, seq, wall_ms);
        if let Err(error) = self.storage.snapshot_writer().write(seq, &bytes) {
            let _ = self.storage.remove_snapshot(seq);
            return Err(error);
        }
        self.undo.forget_where(|op| self.temporary.belongs(op, pid));
        self.redo.forget_where(|op| self.temporary.belongs(op, pid));
        self.temporary.promote(&mut self.shadow, pid);
        self.next_seq += 1;
        self.dirty_since = None;
        self.finish_snapshot(seq, Ok(()), now)
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn is_synced(&self) -> bool {
        self.unsynced_since.is_none()
            && self.unwritten.is_empty()
            && self.syncing.is_empty()
            && self.needs_snapshot.is_none()
    }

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
        self.retry_at = Some(self.clock + ns(self.retry_delay));
        self.retry_delay = (self.retry_delay * 2).min(Duration::from_secs(5));
        e
    }

    pub fn push(&mut self, now: Nanos, wall_ms: u64, batch: &Batch) -> (Pushed, io::Result<()>) {
        self.see(now);
        let mut out = Pushed::default();
        let scope = match self.temporary.plan(&self.shadow, &batch.ops) {
            Ok(scope) => scope,
            Err(error) => {
                self.stats.rejected += 1;
                out.rejected.push((0, error));
                return (out, Ok(()));
            }
        };
        let mut applied = Vec::with_capacity(batch.ops.len());
        let label = (batch.group != 0).then(|| lince_scene::undo::label(&self.shadow, &batch.ops));
        for (i, op) in batch.ops.iter().enumerate() {
            match self.shadow.apply(op) {
                Ok(inverse) => {
                    applied.push(i);
                    if !matches!(op, SceneOp::Setting { key, .. } if &**key == crate::temporary::KEY)
                    {
                        self.undo.record(batch.group, inverse);
                    }
                }
                Err(e) => out.rejected.push((i, e)),
            }
        }
        self.stats.rejected += out.rejected.len() as u64;
        if !applied.is_empty() && batch.group != 0 {
            self.undo.label(batch.group, label);
            self.redo.clear();
        }
        self.temporary.register(&scope, &batch.ops);
        out.written = applied.len();
        out.persisted = self.record(
            now,
            wall_ms,
            batch.group,
            applied.iter().map(|&i| &batch.ops[i]),
            scope.owner.is_some(),
        );
        if scope.discard
            && let Some(ws) = scope.owner
        {
            self.undo.forget_where(|op| self.temporary.belongs(op, ws));
            self.redo.forget_where(|op| self.temporary.belongs(op, ws));
            self.temporary.discard(&mut self.shadow, ws);
        }
        let result = if self.retry_at.is_some() {
            Ok(())
        } else {
            self.write_out(now)
        };
        (out, result)
    }

    fn record<'a>(
        &mut self,
        now: Nanos,
        wall_ms: u64,
        group: u64,
        ops: impl ExactSizeIterator<Item = &'a SceneOp>,
        local: bool,
    ) -> usize {
        let n = ops.len();
        let written = if self.temporary.isolated() {
            let kept: Vec<_> = ops
                .filter_map(|op| self.temporary.persistent(op, local))
                .collect();
            self.temporary.changes += (n - kept.len()) as u64;
            self.write_entries(wall_ms, group, kept.iter());
            kept.len()
        } else {
            self.write_entries(wall_ms, group, ops);
            n
        };
        if written > 0 {
            self.stats.batches += 1;
            self.stats.entries += written as u64;
            self.dirty_since.get_or_insert(now);
        }
        written
    }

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
        self.record(now, wall_ms, undone.group, undone.applied.iter(), false);
        let result = if self.retry_at.is_some() {
            Ok(())
        } else {
            self.write_out(now)
        };
        (Some(undone), result)
    }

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
        self.unsynced_since.get_or_insert(received);
        Ok(())
    }

    pub fn commit_delay(&self) -> Duration {
        let slowest = Duration::from_nanos(self.recent_sync_ns.iter().copied().max().unwrap_or(0));
        let budget = self
            .config
            .durable_within
            .saturating_sub(slowest.saturating_mul(3) / 2);
        self.config.commit_delay.min(budget)
    }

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
            consider(
                (d + ns(self.config.autosave))
                    .max(floor)
                    .max(self.rotate_after),
            );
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

    pub(crate) fn begin_due_sync(&mut self, now: Nanos) -> io::Result<Option<SyncTask>> {
        if self.sync_due().is_some_and(|due| now >= due) {
            self.see(now);
            self.begin_sync()
        } else {
            Ok(None)
        }
    }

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
        if self.pending.is_none()
            && let Some(d) = self.dirty_since
            && now >= self.rotate_after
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

    pub fn begin_sync(&mut self) -> io::Result<Option<SyncTask>> {
        self.begin_sync_with_rotation(None)
    }

    fn begin_sync_with_rotation(
        &mut self,
        next_segment: Option<u64>,
    ) -> io::Result<Option<SyncTask>> {
        self.write_out(self.clock)?;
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
                self.rotate_after = self.clock + ns(self.retry_delay);
                if self.unsynced_since.is_some() {
                    self.retry_at = Some(self.clock + ns(RETRY));
                }
                self.retry_delay = (self.retry_delay * 2).min(Duration::from_secs(5));
                return Err(e);
            }
            self.rotate_after = 0;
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
            through: self.next_seq - 1,
            #[cfg(feature = "measure")]
            sent: self.clock,
        });
        Ok(Some(SyncTask { id, run }))
    }

    #[cfg(feature = "measure")]
    pub(crate) fn note_sync_sent(&mut self, id: u64, sent: Nanos) {
        if let Some(task) = self.syncing.iter_mut().rev().find(|task| task.id == id) {
            task.sent = sent;
        }
    }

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
            if self
                .segments
                .last()
                .is_some_and(|base| *base > task.through)
            {
                if self.snapshots.last().is_none_or(|seq| *seq < task.through) {
                    self.needs_snapshot = Some(self.needs_snapshot.unwrap_or(0).max(task.through));
                    self.dirty_since.get_or_insert(now);
                }
                return Err(self.disk_error(e));
            }
            self.unsynced_since = Some(self.unsynced_since.map_or(since, |u| u.min(since)));
            return Err(self.disk_error(e));
        }
        if self.unsynced_since.is_none() && self.unwritten.is_empty() {
            self.retry_at = None;
            if self.rotate_after == 0 {
                self.retry_delay = RETRY;
            }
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
                scene: self.persistent_scene(),
            }),
        ))
    }

    #[cfg(feature = "measure")]
    pub fn note_snapshot(&mut self, bytes: u64, encode: Duration) {
        self.stats.snapshot_bytes_last = bytes;
        self.stats.snapshot_encode_ns_max = self.stats.snapshot_encode_ns_max.max(ns(encode));
    }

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
        if self.needs_snapshot.is_some_and(|needed| seq >= needed) {
            self.needs_snapshot = None;
        }
        self.retry_delay = RETRY;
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
