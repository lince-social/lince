//! Mailboxes between threads (design: `02a` §1.1 "Communication primitives").
//!
//! ```text
//! /// Wait-free SPSC ring. `push` never blocks; when full the item goes to the producer-local
//! /// `spill` and is retried first on the producer's next turn, so order is preserved and
//! /// nothing is dropped.
//! struct Mailbox<T> { ring, armed: AtomicBool, wake, spill }
//! ```
//!
//! The consumer sets `armed` before it blocks; a producer that finds it set clears it and
//! wakes the consumer: at most one wake per empty → non-empty transition. One [`Wake`] may be
//! shared by several mailboxes that have the same consumer, so a thread blocks on one thing.
//!
//! The Stage blocks in `epoll`, so its wake is an eventfd. The other threads block on nothing
//! but their mailboxes, so their wake is a thread unpark.

use rustix::event::{EventfdFlags, eventfd};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::Thread;

enum Waker {
    Eventfd(OwnedFd),
    Thread(Thread),
}

/// The wake-up of one consumer thread.
pub struct Wake {
    armed: AtomicBool,
    /// Wake on every send, whether or not the consumer armed. For consumers that do not run
    /// the arm / re-check protocol on this wake (a host's event source inside the Stage's
    /// `epoll` set).
    always: bool,
    waker: Waker,
    /// Wake-ups delivered (for the counters).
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

    /// A wake for a consumer that parks. Create it on the consumer thread.
    pub fn for_current_thread() -> Arc<Wake> {
        Self::for_thread(std::thread::current())
    }

    /// A wake for the consumer thread `thread`, which parks.
    pub fn for_thread(thread: Thread) -> Arc<Wake> {
        Arc::new(Wake { armed: AtomicBool::new(false), always: false, waker: Waker::Thread(thread), sent: AtomicU64::new(0) })
    }

    /// The eventfd, when this wake has one.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        match &self.waker {
            Waker::Eventfd(fd) => Some(fd.as_fd()),
            Waker::Thread(_) => None,
        }
    }

    /// Consumer: about to block. After this call the consumer must re-check its mailboxes
    /// before it actually blocks.
    #[inline]
    pub fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    /// Consumer: not blocking after all, or just woke up.
    #[inline]
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }

    /// Consumer: clears the eventfd counter after a wake. No-op for thread wakes.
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
            match &self.waker {
                Waker::Eventfd(fd) => {
                    let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
                }
                Waker::Thread(t) => t.unpark(),
            }
        }
    }

    /// Wakes the consumer whether or not it is armed. Shutdown only.
    pub fn notify_always(&self) {
        self.armed.store(false, Ordering::SeqCst);
        match &self.waker {
            Waker::Eventfd(fd) => {
                let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
            }
            Waker::Thread(t) => t.unpark(),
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

/// A ring whose producer does not spill: when the consumer stops consuming, the producer keeps
/// the item (snapshot hand-off, where only the newest items matter).
pub fn bounded_ring<T>(capacity: usize) -> (rtrb::Producer<T>, Receiver<T>) {
    let (p, c) = rtrb::RingBuffer::new(capacity);
    (p, Receiver { ring: c })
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
        while let Some(v) = self.spill.pop_front() {
            if let Err(rtrb::PushError::Full(v)) = self.ring.push(v) {
                self.spill.push_front(v);
                break;
            }
        }
    }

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
        // Consumer not blocked: sends do not wake.
        tx.send(1);
        assert_eq!(wake.wakes_sent(), 0);
        assert_eq!(rx.recv(), Some(1));
        // Consumer arms, then three sends arrive: exactly one wake.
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
    fn parked_consumer_is_woken() {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let consumer = std::thread::spawn(move || {
            let wake = Wake::for_current_thread();
            let (tx, mut rx) = mailbox::<u32>(4, Some(wake.clone()));
            ready_tx.send(tx).unwrap();
            loop {
                wake.arm();
                if let Some(v) = rx.recv() {
                    wake.disarm();
                    return v;
                }
                std::thread::park();
            }
        });
        let mut tx = ready_rx.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        tx.send(42);
        assert_eq!(consumer.join().unwrap(), 42);
    }
}
