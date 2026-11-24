//! The rings between threads (design: `02a` §1.1 "Communication primitives", `05n` §2).
//!
//! ```text
//! /// Wait-free SPSC ring. `send` never blocks; when full the item goes to the producer-local
//! /// `spill` and is retried first on the producer's next turn, so order is preserved and
//! /// nothing is dropped.
//! struct Mailbox<T> { ring, armed: AtomicBool, wake, spill }
//! ```
//!
//! The consumer arms its [`Wake`] before it blocks and then re-checks its rings; a producer that
//! finds the wake armed disarms it and wakes the consumer: at most one wake-up per empty →
//! non-empty transition. One `Wake` may be shared by several rings with the same consumer, so a
//! thread blocks on one thing.
//!
//! A thread that blocks in `epoll` (the Stage) uses an eventfd wake; a thread that blocks on
//! nothing but its rings (Content, Dynamics, workers) uses a parked wake, which binds to the
//! thread that first arms it.

use rustix::event::{EventfdFlags, eventfd};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::Thread;

enum Waker {
    Eventfd(OwnedFd),
    /// The consumer thread, bound when it first arms.
    Parked(OnceLock<Thread>),
}

/// The wake-up of one consumer thread.
pub struct Wake {
    armed: AtomicBool,
    /// Wake on every send, whether or not the consumer armed: for consumers that only poll the
    /// eventfd and do not run the arm / re-check protocol.
    always: bool,
    waker: Waker,
    /// Wake-ups delivered, for the counters.
    sent: AtomicU64,
}

impl std::fmt::Debug for Wake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wake").field("armed", &self.armed.load(Ordering::Relaxed)).finish_non_exhaustive()
    }
}

impl Wake {
    /// A wake for a consumer that blocks in `epoll`: add [`Wake::fd`] to its set.
    pub fn eventfd() -> std::io::Result<Arc<Wake>> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Arc::new(Wake { armed: AtomicBool::new(false), always: false, waker: Waker::Eventfd(fd), sent: AtomicU64::new(0) }))
    }

    /// An eventfd wake that fires on every send. The consumer only has to poll the fd.
    pub fn eventfd_always() -> std::io::Result<Arc<Wake>> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Arc::new(Wake { armed: AtomicBool::new(false), always: true, waker: Waker::Eventfd(fd), sent: AtomicU64::new(0) }))
    }

    /// A wake for a consumer that parks. It binds to the thread that first calls [`Wake::arm`],
    /// so it can be created before that thread exists.
    pub fn parked() -> Arc<Wake> {
        Arc::new(Wake { armed: AtomicBool::new(false), always: false, waker: Waker::Parked(OnceLock::new()), sent: AtomicU64::new(0) })
    }

    /// A parked wake bound to `thread` from the start.
    pub fn for_thread(thread: Thread) -> Arc<Wake> {
        let cell = OnceLock::new();
        let _ = cell.set(thread);
        Arc::new(Wake { armed: AtomicBool::new(false), always: false, waker: Waker::Parked(cell), sent: AtomicU64::new(0) })
    }

    /// The eventfd, when this wake has one.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        match &self.waker {
            Waker::Eventfd(fd) => Some(fd.as_fd()),
            Waker::Parked(_) => None,
        }
    }

    /// Consumer: about to block. After this call the consumer must re-check its rings before it
    /// actually blocks. Binds a parked wake to the calling thread on first use.
    #[inline]
    pub fn arm(&self) {
        if let Waker::Parked(cell) = &self.waker {
            cell.get_or_init(std::thread::current);
        }
        self.armed.store(true, Ordering::SeqCst);
    }

    /// Consumer: not blocking after all, or just woke up.
    #[inline]
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }

    /// Consumer: clears the eventfd counter after a wake. No-op for parked wakes.
    pub fn drain(&self) {
        if let Waker::Eventfd(fd) = &self.waker {
            let mut buf = [0u8; 8];
            let _ = rustix::io::read(fd, &mut buf);
        }
    }

    /// Producer: wakes the consumer if it is (about to be) blocked.
    #[inline]
    pub fn notify(&self) {
        if self.always || self.armed.swap(false, Ordering::SeqCst) {
            self.sent.fetch_add(1, Ordering::Relaxed);
            self.fire();
        }
    }

    /// Wakes the consumer whether or not it is armed. Shutdown only.
    pub fn notify_always(&self) {
        self.armed.store(false, Ordering::SeqCst);
        self.fire();
    }

    fn fire(&self) {
        match &self.waker {
            Waker::Eventfd(fd) => {
                let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
            }
            Waker::Parked(cell) => {
                if let Some(t) = cell.get() {
                    t.unpark();
                }
            }
        }
    }

    pub fn wakes_sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }
}

/// Producer half of a mailbox.
pub struct Sender<T> {
    ring: rtrb::Producer<T>,
    wake: Option<Arc<Wake>>,
    spill: VecDeque<T>,
}

/// Consumer half of a mailbox.
pub struct Receiver<T> {
    ring: rtrb::Consumer<T>,
}

impl<T> std::fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender").field("spill", &self.spill.len()).finish_non_exhaustive()
    }
}

impl<T> std::fmt::Debug for Receiver<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receiver").field("pending", &self.ring.slots()).finish()
    }
}

/// Creates a mailbox of `capacity` items. With `wake`, every send wakes the consumer if it is
/// blocked; without, the consumer picks items up on its next turn (the free ring).
pub fn mailbox<T>(capacity: usize, wake: Option<Arc<Wake>>) -> (Sender<T>, Receiver<T>) {
    let (p, c) = rtrb::RingBuffer::new(capacity);
    (Sender { ring: p, wake, spill: VecDeque::new() }, Receiver { ring: c })
}

impl<T> Sender<T> {
    /// Sends without blocking. Order is preserved; nothing is dropped.
    pub fn send(&mut self, value: T) {
        self.flush();
        if !self.spill.is_empty() {
            self.spill.push_back(value);
        } else if let Err(rtrb::PushError::Full(v)) = self.ring.push(value) {
            self.spill.push_back(v);
        }
        if let Some(w) = &self.wake {
            w.notify();
        }
    }

    /// Retries spilled items. Call at the start of the producer's turn.
    pub fn flush(&mut self) {
        let had = !self.spill.is_empty();
        while let Some(v) = self.spill.pop_front() {
            if let Err(rtrb::PushError::Full(v)) = self.ring.push(v) {
                self.spill.push_front(v);
                break;
            }
        }
        if had && let Some(w) = &self.wake {
            w.notify();
        }
    }

    /// Items waiting on the producer's side because the ring was full.
    pub fn spilled(&self) -> usize {
        self.spill.len()
    }

    /// The consumer half was dropped.
    pub fn is_abandoned(&self) -> bool {
        self.ring.is_abandoned()
    }
}

impl<T> Receiver<T> {
    #[inline]
    pub fn recv(&mut self) -> Option<T> {
        self.ring.pop().ok()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// The producer half was dropped.
    pub fn is_abandoned(&self) -> bool {
        self.ring.is_abandoned()
    }
}

/// Producer of a ring that does not spill: when the consumer stops consuming, `try_send` gives
/// the item back (pose snapshots, where only the newest matter).
pub struct LossySender<T> {
    ring: rtrb::Producer<T>,
    wake: Option<Arc<Wake>>,
}

impl<T> std::fmt::Debug for LossySender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LossySender").finish_non_exhaustive()
    }
}

impl<T> LossySender<T> {
    /// Sends if there is room; otherwise returns the item to the caller.
    pub fn try_send(&mut self, value: T) -> Result<(), T> {
        match self.ring.push(value) {
            Ok(()) => {
                if let Some(w) = &self.wake {
                    w.notify();
                }
                Ok(())
            }
            Err(rtrb::PushError::Full(v)) => Err(v),
        }
    }
}

/// A ring of `capacity` items whose producer does not spill.
pub fn lossy_ring<T>(capacity: usize, wake: Option<Arc<Wake>>) -> (LossySender<T>, Receiver<T>) {
    let (p, c) = rtrb::RingBuffer::new(capacity);
    (LossySender { ring: p, wake }, Receiver { ring: c })
}

// ── pose snapshots: an exchange slot that always holds the newest ────────────────────────────
//
// Designed by the Dynamics workstream (`crates/dynamics/src/ring.rs`, 24 November):
//
//  physics thread                                  Stage
//  buffer() ◄── pool ◄── returns ring ◄────────── give_back(old s0)
//     │ fill
//  reclaim_unread() ─► merge its rows into the new one
//  publish() ──► [ latest: one slot, atomic swap ] ──► take()  → s0 ← s1, s1 ← new
//
// One slot holds the newest unread snapshot. Publishing swaps the new one in; taking swaps
// nothing in. Both are a single atomic exchange of a pointer (lock-free on this target, checked
// by a test), so neither side can be held up by the other. When the reader has not taken the
// previous snapshot by the time the next is ready, the publisher takes it back and merges its
// rows into the new one: a reader that polls slower than 120 Hz still sees every body that moved,
// and the final `settled` snapshot is never overwritten.

use crate::dynamics::{Pose, PoseSnapshot, Row, Vel};
use crossbeam_utils::atomic::AtomicCell;

/// Buffers the reader may hand back before the publisher drains them.
const RETURN_CAPACITY: usize = 16;
/// Buffers the publisher keeps for reuse.
const POOL_MAX: usize = 8;

struct Slot {
    latest: AtomicCell<Option<Box<PoseSnapshot>>>,
    published: AtomicU64,
    taken: AtomicU64,
}

/// The physics thread's end of the snapshot slot.
pub struct SnapshotPublisher {
    slot: Arc<Slot>,
    returns: rtrb::Consumer<Box<PoseSnapshot>>,
    #[expect(clippy::vec_box, reason = "snapshots travel between threads as boxes and are recycled as such")]
    pool: Vec<Box<PoseSnapshot>>,
}

/// The Stage's end of the snapshot slot.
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

/// A new snapshot slot.
pub fn snapshot_slot() -> (SnapshotPublisher, SnapshotReader) {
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

    /// Publishes. Wait-free. Call [`Self::reclaim_unread`] first and merge what it returns
    /// ([`merge_unread`]), or the reader may miss the rows of the snapshot this one replaces.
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

    /// The publisher was dropped.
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
            (None, _) => false,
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

/// Per-thread counters readable from another thread while the thread runs.
#[derive(Debug, Default)]
pub struct ThreadStats {
    /// Returns from the thread's blocking call.
    pub wakes: AtomicU64,
    /// Kernel thread id, for reading the kernel's own context-switch counters.
    pub tid: AtomicU32,
    /// Units of work done (turns, frames, steps, jobs: by thread).
    pub work: AtomicU64,
}

impl ThreadStats {
    pub fn new() -> Arc<ThreadStats> {
        Arc::new(ThreadStats::default())
    }

    /// Records the calling thread's id. Call once at thread start.
    pub fn register(&self) {
        let tid = rustix::thread::gettid();
        self.tid.store(tid.as_raw_nonzero().get() as u32, Ordering::Relaxed);
    }

    #[inline]
    pub fn woke(&self) {
        self.wakes.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn worked(&self) {
        self.work.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_is_preserved_through_the_spill() {
        let (mut tx, mut rx) = mailbox::<u32>(4, None);
        for v in 0..10 {
            tx.send(v);
        }
        assert_eq!(tx.spilled(), 6);
        let mut got = Vec::new();
        while got.len() < 10 {
            while let Some(v) = rx.recv() {
                got.push(v);
            }
            tx.flush();
        }
        assert_eq!(got, (0..10).collect::<Vec<_>>());
        assert_eq!(tx.spilled(), 0);
    }

    #[test]
    fn one_wake_per_empty_to_non_empty_transition() {
        let wake = Wake::eventfd().unwrap();
        let (mut tx, mut rx) = mailbox::<u32>(16, Some(wake.clone()));
        tx.send(1);
        assert_eq!(wake.wakes_sent(), 0, "consumer not blocked: no wake");
        assert_eq!(rx.recv(), Some(1));
        wake.arm();
        assert!(rx.is_empty());
        tx.send(2);
        tx.send(3);
        tx.send(4);
        assert_eq!(wake.wakes_sent(), 1);
        wake.drain();
        assert_eq!((rx.recv(), rx.recv(), rx.recv(), rx.recv()), (Some(2), Some(3), Some(4), None));
    }

    #[test]
    fn a_parked_wake_created_before_its_thread_wakes_it() {
        let wake = Wake::parked();
        let (mut tx, mut rx) = mailbox::<u32>(4, Some(wake.clone()));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let consumer = std::thread::spawn(move || {
            let mut armed_once = false;
            loop {
                wake.arm();
                if !armed_once {
                    armed_once = true;
                    let _ = ready_tx.send(());
                }
                if let Some(v) = rx.recv() {
                    wake.disarm();
                    return v;
                }
                std::thread::park();
            }
        });
        ready_rx.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        tx.send(42);
        assert_eq!(consumer.join().unwrap(), 42);
    }

    fn entry(row: Row, x: f64) -> (Row, Pose, Vel) {
        (row, Pose::flat(x, 0.0), Vel::default())
    }

    #[test]
    fn the_exchange_is_lock_free_on_this_target() {
        assert!(AtomicCell::<Option<Box<PoseSnapshot>>>::is_lock_free());
    }

    #[test]
    fn the_newest_snapshot_wins_and_buffers_circulate() {
        let (mut p, mut r) = snapshot_slot();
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
        let b = p.buffer();
        assert!(b.poses.is_empty() && !b.settled);
        assert_eq!((p.published(), r.taken()), (3, 1));
    }

    #[test]
    fn merge_keeps_every_row_once_in_order() {
        let mut newer = vec![entry(2, 20.0), entry(5, 50.0), entry(9, 90.0)];
        let unread = vec![entry(1, 1.0), entry(2, 2.0), entry(7, 7.0), entry(8, 8.0), entry(12, 12.0)];
        let mut scratch = Vec::new();
        merge_unread(&mut newer, &unread, |r| r != 8, &mut scratch);
        let rows: Vec<Row> = newer.iter().map(|e| e.0).collect();
        assert_eq!(rows, vec![1, 2, 5, 7, 9, 12]);
        assert_eq!(newer[1].1.pos[0], 20.0, "the newer pose wins");
    }

    #[test]
    fn a_lossy_ring_hands_back_what_does_not_fit() {
        let (mut tx, mut rx) = lossy_ring::<u32>(2, None);
        assert_eq!(tx.try_send(1), Ok(()));
        assert_eq!(tx.try_send(2), Ok(()));
        assert_eq!(tx.try_send(3), Err(3));
        assert_eq!(rx.recv(), Some(1));
        assert_eq!(tx.try_send(3), Ok(()));
    }
}
