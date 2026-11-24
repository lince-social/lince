//! The journal's state machine, free of threads and clocks so that tests can drive it in
//! simulated time against a disk that crashes (`02f` §15.2).
//!
//! On every batch: apply to the shadow, append whole checksummed entries at once. Within 50 ms of
//! the first entry not yet durable: one `fdatasync`. When the oldest change not in a snapshot is
//! older than the autosave interval: serialise the shadow, start a new segment, hand the bytes to
//! a writer; when the snapshot is durable, drop what it covers.

use std::io;
use std::time::{Duration, Instant};

use crate::codec::{Writer, put_entry};
use crate::frame;
use crate::model::Scene;
use crate::op::{ApplyError, Batch};
use crate::recover::{Recovered, recover};
use crate::snapshot;
use crate::storage::Storage;

/// Monotonic time in nanoseconds, from an epoch the caller chooses.
pub type Nanos = u64;

/// Timing and retention of the journal.
#[derive(Clone, Debug)]
pub struct Config {
    /// An entry is durable at most this long after it reached the journal (design: 50 ms).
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

/// A snapshot to write, from the shadow as it stood after entry `seq`.
#[derive(Debug)]
pub struct SnapshotJob {
    pub seq: u64,
    pub bytes: Vec<u8>,
}

/// What one batch did.
#[derive(Debug, Default)]
pub struct Pushed {
    /// Entries appended.
    pub written: usize,
    /// Ops refused by the shadow, by index in the batch; they were not written.
    pub rejected: Vec<(usize, ApplyError)>,
}

/// What a tick did.
#[derive(Debug, Default)]
pub struct Tick {
    pub synced: bool,
    pub snapshot: Option<SnapshotJob>,
    /// The snapshot being written passed its deadline (reported once per snapshot).
    pub overrun: bool,
}

/// Counters for the record of a run.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub batches: u64,
    pub entries: u64,
    pub bytes: u64,
    pub rejected: u64,
    pub syncs: u64,
    pub sync_ns_total: u64,
    pub sync_ns_max: u64,
    /// From the first entry not yet durable to the end of the sync that made it durable.
    pub durable_ns_max: u64,
    /// The same, in 10 ms buckets: [0,10) … [60,70), then ≥ 70 ms.
    pub durable_hist_10ms: [u64; 8],
    pub snapshots: u64,
    pub snapshot_bytes_last: u64,
    pub snapshot_encode_ns_max: u64,
}

#[derive(Debug)]
struct Pending {
    seq: u64,
    started: Nanos,
    warned: bool,
}

/// The journal, without its thread.
pub struct JournalCore<S: Storage> {
    storage: S,
    shadow: Scene,
    next_seq: u64,
    segments: Vec<u64>,
    snapshots: Vec<u64>,
    unsynced_since: Option<Nanos>,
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
    pub fn open(mut storage: S, config: Config, now: Nanos) -> io::Result<(JournalCore<S>, Recovered)> {
        let recovered = recover(&storage)?;
        for seq in &recovered.unreadable_snapshots {
            // An unreadable snapshot must not count as the fallback of a later one.
            let _ = storage.remove_snapshot(*seq);
        }
        let base = recovered.next_seq;
        storage.begin_segment(base, &frame::segment_header(base))?;
        let mut segments = recovered.listing.segments.clone();
        if !segments.contains(&base) {
            segments.push(base);
            segments.sort_unstable();
        }
        // A start that replayed entries or repaired something writes a snapshot later, so the
        // next start is fast and clean.
        let consolidate = recovered.replayed > 0 || !recovered.notices.is_empty() || recovered.torn_tail;
        let core = JournalCore {
            storage,
            shadow: recovered.scene.clone(),
            next_seq: base,
            segments,
            snapshots: recovered.listing.snapshots.clone(),
            unsynced_since: None,
            dirty_since: consolidate.then_some(now),
            pending: None,
            unwritten: Vec::new(),
            retry_at: None,
            clock: now,
            recent_sync_ns: [0; 16],
            recent_at: 0,
            config,
            stats: Stats::default(),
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
        self.unsynced_since.is_none() && self.unwritten.is_empty()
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
        for (i, op) in batch.ops.iter().enumerate() {
            match self.shadow.apply(op) {
                Ok(_) => applied.push(i),
                Err(e) => out.rejected.push((i, e)),
            }
        }
        self.stats.rejected += out.rejected.len() as u64;
        for (k, &i) in applied.iter().enumerate() {
            let start = frame::begin(&mut self.unwritten);
            put_entry(&mut Writer { buf: &mut self.unwritten }, self.next_seq, wall_ms, batch.group, k + 1 == applied.len(), &batch.ops[i]);
            frame::end(&mut self.unwritten, start);
            self.next_seq += 1;
        }
        out.written = applied.len();
        if out.written > 0 {
            self.stats.batches += 1;
            self.stats.entries += out.written as u64;
            self.dirty_since.get_or_insert(now);
        }
        let result = if self.retry_at.is_some() { Ok(()) } else { self.write_out() };
        (out, result)
    }

    fn write_out(&mut self) -> io::Result<()> {
        if self.unwritten.is_empty() {
            return Ok(());
        }
        if let Err(e) = self.storage.append(&self.unwritten) {
            return Err(self.disk_error(e));
        }
        self.retry_at = None;
        self.stats.bytes += self.unwritten.len() as u64;
        self.unwritten.clear();
        self.unsynced_since.get_or_insert(self.clock);
        Ok(())
    }

    /// The commit delay in force: the configured one, shortened so that the slowest recent sync
    /// still ends within `durable_within`.
    pub fn commit_delay(&self) -> Duration {
        let slowest = Duration::from_nanos(self.recent_sync_ns.iter().copied().max().unwrap_or(0));
        let budget = self.config.durable_within.saturating_sub(slowest.saturating_mul(3) / 2);
        self.config.commit_delay.min(budget)
    }

    /// The next moment [`JournalCore::tick`] has work, if any.
    pub fn due(&self) -> Option<Nanos> {
        let floor = self.retry_at.unwrap_or(0);
        let mut due: Option<Nanos> = None;
        let mut consider = |at: Nanos| due = Some(due.map_or(at, |d| d.min(at)));
        if !self.unwritten.is_empty() {
            consider(floor);
        }
        if let Some(t) = self.unsynced_since {
            consider((t + ns(self.commit_delay())).max(floor));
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

    /// Does what is due at `now`: writes what a disk error held back, syncs, starts a snapshot.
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
        self.write_out()?;
        if let Some(t) = self.unsynced_since
            && now >= t + ns(self.commit_delay())
        {
            self.sync()?;
            out.synced = true;
        }
        if self.pending.is_none()
            && let Some(d) = self.dirty_since
            && now >= d + ns(self.config.autosave)
        {
            out.snapshot = self.start_snapshot(now, wall_ms)?;
        }
        Ok(out)
    }

    /// Makes everything received so far durable, now.
    pub fn sync(&mut self) -> io::Result<()> {
        self.write_out()?;
        let Some(since) = self.unsynced_since else { return Ok(()) };
        let t0 = Instant::now();
        if let Err(e) = self.storage.sync() {
            return Err(self.disk_error(e));
        }
        let took = t0.elapsed().as_nanos() as u64;
        self.recent_sync_ns[self.recent_at] = took;
        self.recent_at = (self.recent_at + 1) % self.recent_sync_ns.len();
        self.stats.syncs += 1;
        self.stats.sync_ns_total += took;
        self.stats.sync_ns_max = self.stats.sync_ns_max.max(took);
        let durable = self.clock.saturating_sub(since) + took;
        self.stats.durable_ns_max = self.stats.durable_ns_max.max(durable);
        self.stats.durable_hist_10ms[((durable / 10_000_000) as usize).min(7)] += 1;
        self.unsynced_since = None;
        self.retry_at = None;
        Ok(())
    }

    /// Serialises the shadow and begins a new segment; the returned job must be written and then
    /// reported with [`JournalCore::finish_snapshot`]. `None` when nothing changed since the last
    /// snapshot or one is being written.
    pub fn start_snapshot(&mut self, now: Nanos, wall_ms: u64) -> io::Result<Option<SnapshotJob>> {
        self.see(now);
        if self.pending.is_some() {
            return Ok(None);
        }
        let seq = self.next_seq - 1;
        if seq == 0 || self.snapshots.last() == Some(&seq) {
            self.dirty_since = None;
            return Ok(None);
        }
        // Until the snapshot is durable, the old segment must be durable on its own.
        self.sync()?;
        let t0 = Instant::now();
        let bytes = snapshot::encode(&self.shadow, seq, wall_ms);
        self.stats.snapshot_encode_ns_max = self.stats.snapshot_encode_ns_max.max(t0.elapsed().as_nanos() as u64);
        let base = self.next_seq;
        if let Err(e) = self.storage.begin_segment(base, &frame::segment_header(base)) {
            return Err(self.disk_error(e));
        }
        if !self.segments.contains(&base) {
            self.segments.push(base);
        }
        self.pending = Some(Pending { seq, started: now, warned: false });
        self.dirty_since = None;
        self.stats.snapshot_bytes_last = bytes.len() as u64;
        Ok(Some(SnapshotJob { seq, bytes }))
    }

    /// Takes the outcome of writing snapshot `seq`. On success, drops snapshots beyond the kept
    /// number and every segment that only covers entries in the oldest kept snapshot. On failure
    /// nothing is dropped and another snapshot is attempted after the autosave interval.
    pub fn finish_snapshot(&mut self, seq: u64, result: io::Result<()>, now: Nanos) -> io::Result<()> {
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
        while self.snapshots.len() > keep {
            let old = self.snapshots.remove(0);
            ignore_missing(self.storage.remove_snapshot(old))?;
        }
        let oldest = self.snapshots[0];
        // Segment i holds entries [base_i, base_(i+1)); it can go when all of them are in `oldest`.
        let mut keep_from = 0;
        for i in 0..self.segments.len().saturating_sub(1) {
            if self.segments[i + 1] <= oldest + 1 {
                keep_from = i + 1;
            }
        }
        for base in self.segments.drain(..keep_from).collect::<Vec<_>>() {
            ignore_missing(self.storage.remove_segment(base))?;
        }
        Ok(())
    }

    /// Writes and syncs everything received; for quitting (J4).
    pub fn close(&mut self) -> io::Result<()> {
        self.retry_at = None;
        self.sync()
    }
}

fn ignore_missing(r: io::Result<()>) -> io::Result<()> {
    match r {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests;
