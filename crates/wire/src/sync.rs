#[cfg(target_os = "linux")]
use rustix::event::{EventfdFlags, eventfd};
use std::collections::VecDeque;
#[cfg(target_os = "linux")]
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::Thread;

enum Waker {
    #[cfg(target_os = "linux")]
    Eventfd(OwnedFd),
    #[cfg(not(target_os = "linux"))]
    Callback(Box<dyn Fn() + Send + Sync>),
    Parked(OnceLock<Thread>),
}

pub struct Wake {
    armed: AtomicBool,
    always: bool,
    waker: Waker,
    sent: AtomicU64,
}

impl std::fmt::Debug for Wake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wake")
            .field("armed", &self.armed.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Wake {
    #[cfg(target_os = "linux")]
    pub fn eventfd() -> std::io::Result<Arc<Wake>> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Arc::new(Wake {
            armed: AtomicBool::new(false),
            always: false,
            waker: Waker::Eventfd(fd),
            sent: AtomicU64::new(0),
        }))
    }

    #[cfg(target_os = "linux")]
    pub fn eventfd_always() -> std::io::Result<Arc<Wake>> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Arc::new(Wake {
            armed: AtomicBool::new(false),
            always: true,
            waker: Waker::Eventfd(fd),
            sent: AtomicU64::new(0),
        }))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn eventfd() -> std::io::Result<Arc<Wake>> {
        Ok(Self::parked())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn callback(wake: impl Fn() + Send + Sync + 'static) -> Arc<Wake> {
        Arc::new(Wake {
            armed: AtomicBool::new(false),
            always: true,
            waker: Waker::Callback(Box::new(wake)),
            sent: AtomicU64::new(0),
        })
    }

    pub fn parked() -> Arc<Wake> {
        Arc::new(Wake {
            armed: AtomicBool::new(false),
            always: false,
            waker: Waker::Parked(OnceLock::new()),
            sent: AtomicU64::new(0),
        })
    }

    pub fn for_thread(thread: Thread) -> Arc<Wake> {
        let cell = OnceLock::new();
        let _ = cell.set(thread);
        Arc::new(Wake {
            armed: AtomicBool::new(false),
            always: false,
            waker: Waker::Parked(cell),
            sent: AtomicU64::new(0),
        })
    }

    #[cfg(target_os = "linux")]
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        match &self.waker {
            #[cfg(target_os = "linux")]
            Waker::Eventfd(fd) => Some(fd.as_fd()),
            Waker::Parked(_) => None,
        }
    }

    #[inline]
    pub fn arm(&self) {
        if let Waker::Parked(cell) = &self.waker {
            cell.get_or_init(std::thread::current);
        }
        self.armed.store(true, Ordering::SeqCst);
    }

    #[inline]
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }

    pub fn drain(&self) {
        #[cfg(target_os = "linux")]
        if let Waker::Eventfd(fd) = &self.waker {
            let mut buf = [0u8; 8];
            let _ = rustix::io::read(fd, &mut buf);
        }
    }

    #[inline]
    pub fn notify(&self) {
        if self.always || self.armed.swap(false, Ordering::SeqCst) {
            self.sent.fetch_add(1, Ordering::Relaxed);
            self.fire();
        }
    }

    pub fn notify_always(&self) {
        self.armed.store(false, Ordering::SeqCst);
        self.fire();
    }

    fn fire(&self) {
        match &self.waker {
            #[cfg(target_os = "linux")]
            Waker::Eventfd(fd) => {
                let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
            }
            #[cfg(not(target_os = "linux"))]
            Waker::Callback(callback) => callback(),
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

pub struct Sender<T> {
    ring: rtrb::Producer<T>,
    wake: Option<Arc<Wake>>,
    spill: VecDeque<T>,
}

pub struct Receiver<T> {
    ring: rtrb::Consumer<T>,
}

impl<T> std::fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender")
            .field("spill", &self.spill.len())
            .finish_non_exhaustive()
    }
}

impl<T> std::fmt::Debug for Receiver<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receiver")
            .field("pending", &self.ring.slots())
            .finish()
    }
}

pub fn mailbox<T>(capacity: usize, wake: Option<Arc<Wake>>) -> (Sender<T>, Receiver<T>) {
    let (p, c) = rtrb::RingBuffer::new(capacity);
    (
        Sender {
            ring: p,
            wake,
            spill: VecDeque::new(),
        },
        Receiver { ring: c },
    )
}

impl<T> Sender<T> {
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

    pub fn spilled(&self) -> usize {
        self.spill.len()
    }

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

    pub fn is_abandoned(&self) -> bool {
        self.ring.is_abandoned()
    }
}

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

pub fn lossy_ring<T>(capacity: usize, wake: Option<Arc<Wake>>) -> (LossySender<T>, Receiver<T>) {
    let (p, c) = rtrb::RingBuffer::new(capacity);
    (LossySender { ring: p, wake }, Receiver { ring: c })
}

use crate::dynamics::{Pose, PoseSnapshot, Row, Vel};
use crossbeam_utils::atomic::AtomicCell;

const RETURN_CAPACITY: usize = 16;
const POOL_MAX: usize = 8;

struct Slot {
    latest: AtomicCell<Option<Box<PoseSnapshot>>>,
    published: AtomicU64,
    taken: AtomicU64,
}

pub struct SnapshotPublisher {
    slot: Arc<Slot>,
    returns: rtrb::Consumer<Box<PoseSnapshot>>,
    #[expect(
        clippy::vec_box,
        reason = "snapshots travel between threads as boxes and are recycled as such"
    )]
    pool: Vec<Box<PoseSnapshot>>,
}

pub struct SnapshotReader {
    slot: Arc<Slot>,
    returns: rtrb::Producer<Box<PoseSnapshot>>,
}

impl std::fmt::Debug for SnapshotPublisher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotPublisher")
            .field("pool", &self.pool.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for SnapshotReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotReader").finish_non_exhaustive()
    }
}

pub fn snapshot_slot() -> (SnapshotPublisher, SnapshotReader) {
    let slot = Arc::new(Slot {
        latest: AtomicCell::new(None),
        published: AtomicU64::new(0),
        taken: AtomicU64::new(0),
    });
    let (p, c) = rtrb::RingBuffer::new(RETURN_CAPACITY);
    (
        SnapshotPublisher {
            slot: slot.clone(),
            returns: c,
            pool: Vec::new(),
        },
        SnapshotReader { slot, returns: p },
    )
}

impl SnapshotPublisher {
    pub fn buffer(&mut self) -> Box<PoseSnapshot> {
        while let Ok(b) = self.returns.pop() {
            self.recycle(b);
        }
        let mut b = self.pool.pop().unwrap_or_default();
        b.poses.clear();
        b.settled = false;
        b
    }

    pub fn reclaim_unread(&mut self) -> Option<Box<PoseSnapshot>> {
        self.slot.latest.take()
    }

    pub fn publish(&mut self, snap: Box<PoseSnapshot>) {
        if let Some(old) = self.slot.latest.swap(Some(snap)) {
            self.recycle(old);
        }
        self.slot.published.fetch_add(1, Ordering::Relaxed);
    }

    pub fn recycle(&mut self, b: Box<PoseSnapshot>) {
        if self.pool.len() < POOL_MAX {
            self.pool.push(b);
        }
    }

    pub fn published(&self) -> u64 {
        self.slot.published.load(Ordering::Relaxed)
    }

    pub fn reader_gone(&self) -> bool {
        self.returns.is_abandoned()
    }
}

impl SnapshotReader {
    pub fn take(&mut self) -> Option<Box<PoseSnapshot>> {
        let s = self.slot.latest.take();
        if s.is_some() {
            self.slot.taken.fetch_add(1, Ordering::Relaxed);
        }
        s
    }

    pub fn give_back(&mut self, snap: Box<PoseSnapshot>) {
        let _ = self.returns.push(snap);
    }

    pub fn taken(&self) -> u64 {
        self.slot.taken.load(Ordering::Relaxed)
    }

    pub fn publisher_gone(&self) -> bool {
        self.returns.is_abandoned()
    }
}

pub fn merge_unread(
    newer: &mut Vec<(Row, Pose, Vel)>,
    unread: &[(Row, Pose, Vel)],
    keep: impl Fn(Row) -> bool,
    scratch: &mut Vec<(Row, Pose, Vel)>,
) {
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

#[derive(Debug, Default)]
pub struct ThreadStats {
    pub wakes: AtomicU64,
    pub tid: AtomicU32,
    pub work: AtomicU64,
}

impl ThreadStats {
    pub fn new() -> Arc<ThreadStats> {
        Arc::new(ThreadStats::default())
    }

    pub fn register(&self) {
        #[cfg(target_os = "linux")]
        let tid = rustix::thread::gettid();
        #[cfg(target_os = "linux")]
        self.tid
            .store(tid.as_raw_nonzero().get() as u32, Ordering::Relaxed);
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
        assert_eq!(
            (rx.recv(), rx.recv(), rx.recv(), rx.recv()),
            (Some(2), Some(3), Some(4), None)
        );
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
        let unread = vec![
            entry(1, 1.0),
            entry(2, 2.0),
            entry(7, 7.0),
            entry(8, 8.0),
            entry(12, 12.0),
        ];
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
