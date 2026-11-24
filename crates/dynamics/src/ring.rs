//! Pose snapshots from the physics thread to the Stage: nobody waits, the newest is never lost.
//!
//! ```text
//!  physics thread                                  Stage
//!  buffer() ◄── pool ◄── returns ring ◄────────── give_back(old s0)
//!     │ fill
//!  reclaim_unread() ─► merge its rows into the new one
//!  publish() ──► [ latest: one slot, atomic swap ] ──► take()  → s0 ← s1, s1 ← new
//! ```
//!
//! One slot holds the newest unread snapshot. Publishing swaps the new one in; taking swaps
//! nothing in. Both are a single atomic exchange of a pointer (`AtomicCell<Option<Box<_>>>`,
//! lock-free on this target, checked by a test), so neither side can be held up by the other.
//! Buffers circulate through a return ring and a small pool: no allocation in steady state.
//!
//! When the reader has not taken the previous snapshot by the time the next is ready, the
//! publisher takes it back and merges its rows into the new one (the reader then sees one
//! snapshot whose rows cover both ticks). A reader that polls slower than 120 Hz therefore
//! sees every body that moved, and the final `settled` snapshot is never overwritten
//! (DECISIONS.md D-04).

use crate::contract::{Pose, PoseSnapshot, Row, Vel};
use crossbeam_utils::atomic::AtomicCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Buffers the reader may hand back before the publisher drains them. The reader returns at
/// most one buffer per snapshot taken, so this never fills in practice.
const RETURN_CAPACITY: usize = 16;
/// Buffers the publisher keeps for reuse.
const POOL_MAX: usize = 8;

struct Slot {
    latest: AtomicCell<Option<Box<PoseSnapshot>>>,
    published: AtomicU64,
    taken: AtomicU64,
}

/// The physics thread's end.
pub struct SnapshotPublisher {
    slot: Arc<Slot>,
    returns: rtrb::Consumer<Box<PoseSnapshot>>,
    #[expect(clippy::vec_box, reason = "snapshots travel between threads as boxes and are recycled as such")]
    pool: Vec<Box<PoseSnapshot>>,
}

/// The Stage's end.
pub struct SnapshotReader {
    slot: Arc<Slot>,
    returns: rtrb::Producer<Box<PoseSnapshot>>,
}

impl std::fmt::Debug for SnapshotPublisher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotPublisher").field("pool", &self.pool.len()).finish_non_exhaustive()
    }
}

impl std::fmt::Debug for SnapshotReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotReader").finish_non_exhaustive()
    }
}

/// A new ring. The creator of a world makes one and hands the publisher to the physics thread
/// with the world.
pub fn snapshot_ring() -> (SnapshotPublisher, SnapshotReader) {
    let slot = Arc::new(Slot { latest: AtomicCell::new(None), published: AtomicU64::new(0), taken: AtomicU64::new(0) });
    let (p, c) = rtrb::RingBuffer::new(RETURN_CAPACITY);
    (SnapshotPublisher { slot: slot.clone(), returns: c, pool: Vec::new() }, SnapshotReader { slot, returns: p })
}

impl SnapshotPublisher {
    /// An empty buffer, recycled when one is available.
    pub fn buffer(&mut self) -> Box<PoseSnapshot> {
        while let Ok(b) = self.returns.pop() {
            self.recycle(b);
        }
        let mut b = self.pool.pop().unwrap_or_default();
        b.poses.clear();
        b.settled = false;
        b
    }

    /// Takes back the previous snapshot if the reader has not taken it yet.
    pub fn reclaim_unread(&mut self) -> Option<Box<PoseSnapshot>> {
        self.slot.latest.take()
    }

    /// Publishes. Wait-free. Call [`Self::reclaim_unread`] first and merge what it returns, or
    /// the reader may miss the rows of the snapshot this one replaces.
    pub fn publish(&mut self, snap: Box<PoseSnapshot>) {
        if let Some(old) = self.slot.latest.swap(Some(snap)) {
            self.recycle(old);
        }
        self.slot.published.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns a buffer to the pool.
    pub fn recycle(&mut self, b: Box<PoseSnapshot>) {
        if self.pool.len() < POOL_MAX {
            self.pool.push(b);
        }
    }

    pub fn published(&self) -> u64 {
        self.slot.published.load(Ordering::Relaxed)
    }

    /// The reader was dropped.
    pub fn reader_gone(&self) -> bool {
        self.returns.is_abandoned()
    }
}

impl SnapshotReader {
    /// The newest snapshot, if one was published since the last call. Wait-free.
    pub fn take(&mut self) -> Option<Box<PoseSnapshot>> {
        let s = self.slot.latest.take();
        if s.is_some() {
            self.slot.taken.fetch_add(1, Ordering::Relaxed);
        }
        s
    }

    /// Hands a snapshot the reader no longer needs back to the publisher. Wait-free.
    pub fn give_back(&mut self, snap: Box<PoseSnapshot>) {
        // Full only if the publisher stopped draining; the buffer is then simply freed here.
        let _ = self.returns.push(snap);
    }

    pub fn taken(&self) -> u64 {
        self.slot.taken.load(Ordering::Relaxed)
    }

    /// The publisher was dropped (the world is gone).
    pub fn publisher_gone(&self) -> bool {
        self.returns.is_abandoned()
    }
}

/// Merges the rows of an unread snapshot into a newer one. Both are sorted by row; the newer
/// entry wins on equal rows; rows of `unread` are kept only where `keep(row)` (the body still
/// exists). The result, sorted, replaces `newer`'s rows; `scratch` is reused memory.
pub fn merge_unread(newer: &mut Vec<(Row, Pose, Vel)>, unread: &[(Row, Pose, Vel)], keep: impl Fn(Row) -> bool, scratch: &mut Vec<(Row, Pose, Vel)>) {
    scratch.clear();
    scratch.reserve(newer.len() + unread.len());
    let (mut i, mut j) = (0, 0);
    while i < newer.len() || j < unread.len() {
        let take_new = match (newer.get(i), unread.get(j)) {
            (Some(a), Some(b)) => {
                if a.0 == b.0 {
                    j += 1;
                    true
                } else {
                    a.0 < b.0
                }
            }
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => unreachable!(),
        };
        if take_new {
            scratch.push(newer[i]);
            i += 1;
        } else {
            let e = unread[j];
            j += 1;
            if keep(e.0) {
                scratch.push(e);
            }
        }
    }
    std::mem::swap(newer, scratch);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(row: Row, x: f64) -> (Row, Pose, Vel) {
        (row, Pose::flat(x, 0.0), Vel::default())
    }

    #[test]
    fn the_exchange_is_lock_free_on_this_target() {
        assert!(AtomicCell::<Option<Box<PoseSnapshot>>>::is_lock_free());
    }

    #[test]
    fn newest_wins_and_buffers_circulate() {
        let (mut p, mut r) = snapshot_ring();
        assert!(r.take().is_none());
        for tick in 0..3 {
            let mut s = p.buffer();
            s.tick = tick;
            if let Some(u) = p.reclaim_unread() {
                p.recycle(u);
            }
            p.publish(s);
        }
        let s = r.take().expect("the newest");
        assert_eq!(s.tick, 2);
        assert!(r.take().is_none(), "taken once");
        r.give_back(s);
        // The returned buffer is reused: no allocation in steady state.
        let b = p.buffer();
        assert!(b.poses.is_empty() && !b.settled);
        assert_eq!(p.published(), 3);
        assert_eq!(r.taken(), 1);
    }

    #[test]
    fn a_settled_snapshot_is_never_overwritten_while_unread() {
        let (mut p, mut r) = snapshot_ring();
        let mut s = p.buffer();
        s.settled = true;
        s.tick = 9;
        p.publish(s);
        // Nothing else is published: the world parked. Much later the reader comes.
        let got = r.take().unwrap();
        assert!(got.settled && got.tick == 9);
    }

    #[test]
    fn merge_keeps_every_row_once_in_order() {
        let mut newer = vec![entry(2, 20.0), entry(5, 50.0), entry(9, 90.0)];
        let unread = vec![entry(1, 1.0), entry(2, 2.0), entry(7, 7.0), entry(8, 8.0), entry(12, 12.0)];
        let mut scratch = Vec::new();
        // Row 8 was removed since.
        merge_unread(&mut newer, &unread, |r| r != 8, &mut scratch);
        let rows: Vec<Row> = newer.iter().map(|e| e.0).collect();
        assert_eq!(rows, vec![1, 2, 5, 7, 9, 12]);
        assert_eq!(newer[1].1.pos[0], 20.0, "the newer pose wins");
    }

    #[test]
    fn reader_and_publisher_on_two_threads_never_wait() {
        let (mut p, mut r) = snapshot_ring();
        let writer = std::thread::spawn(move || {
            for tick in 0..20_000u64 {
                let mut s = p.buffer();
                s.tick = tick;
                s.poses.push(entry(tick as Row, tick as f64));
                if let Some(u) = p.reclaim_unread() {
                    let mut scratch = Vec::new();
                    merge_unread(&mut s.poses, &u.poses, |_| true, &mut scratch);
                    p.recycle(u);
                }
                p.publish(s);
            }
            p
        });
        let mut last = 0;
        let mut seen_rows = std::collections::BTreeSet::new();
        loop {
            if let Some(s) = r.take() {
                assert!(s.tick >= last, "ticks never go back");
                last = s.tick;
                for e in &s.poses {
                    seen_rows.insert(e.0);
                }
                r.give_back(s);
                if last == 19_999 {
                    break;
                }
            }
            std::hint::spin_loop();
        }
        let _p = writer.join().unwrap();
        // Every row published was seen, through the merges of the snapshots the reader skipped.
        assert_eq!(seen_rows.len(), 20_000);
    }
}
