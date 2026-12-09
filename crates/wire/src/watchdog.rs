//! Heartbeats: each interaction thread publishes "I am running, since when, and in what"
//! (design: `05n` §8, `04d` §6.1 "Watchdog").
//!
//! The owner of a heartbeat calls [`Heartbeat::begin`] when it starts a unit of work and
//! [`Heartbeat::end`] when it blocks again: two atomic stores, plus one atomic swap that wakes the
//! watchdog only if it was asleep. The watchdog (on the Stage side) sleeps while every heartbeat
//! is idle and looks every 10 ms otherwise.
//!
//! The watchdog is measurement: without the `measure` feature a [`Heartbeat`] keeps its API and
//! does nothing (no stores, no wake, no labels kept).

use crate::sync::Wake;
use crate::time::Ns;
use std::sync::Arc;
#[cfg(feature = "measure")]
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
#[cfg(feature = "measure")]
use std::sync::{Mutex, OnceLock};

/// What a thread is doing: an index into its heartbeat's label table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Label(pub u32);

/// One thread's heartbeat.
#[cfg(feature = "measure")]
pub struct Heartbeat {
    name: &'static str,
    /// When the current unit began (`CLOCK_MONOTONIC` ns); 0 while blocked.
    since: AtomicU64,
    what: AtomicU32,
    /// Units begun, so the watchdog can tell one long unit from several short ones.
    units: AtomicU64,
    /// The kernel id of the thread that owns it (taken at its first unit), so the watchdog can
    /// read where that thread's time went during an overrun.
    tid: AtomicU32,
    labels: Mutex<Vec<&'static str>>,
    watcher: OnceLock<Arc<Wake>>,
}

#[cfg(feature = "measure")]
impl std::fmt::Debug for Heartbeat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Heartbeat")
            .field("name", &self.name)
            .field("since", &self.since.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "measure")]
impl Heartbeat {
    pub fn new(name: &'static str) -> Arc<Heartbeat> {
        Arc::new(Heartbeat {
            name,
            since: AtomicU64::new(0),
            what: AtomicU32::new(0),
            units: AtomicU64::new(0),
            tid: AtomicU32::new(0),
            labels: Mutex::new(vec!["(unlabelled)"]),
            watcher: OnceLock::new(),
        })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Registers the name of a kind of work. Call at start-up, not on the hot path.
    pub fn label(&self, what: &'static str) -> Label {
        let mut l = self.labels.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = l.iter().position(|&s| s == what) {
            return Label(i as u32);
        }
        l.push(what);
        Label((l.len() - 1) as u32)
    }

    pub fn label_name(&self, label: Label) -> &'static str {
        let l = self.labels.lock().unwrap_or_else(|p| p.into_inner());
        l.get(label.0 as usize).copied().unwrap_or("(unknown)")
    }

    /// The watchdog's wake: [`Heartbeat::begin`] wakes it if it sleeps. Set once.
    pub fn watch_with(&self, wake: Arc<Wake>) {
        let _ = self.watcher.set(wake);
    }

    /// The kernel id of the owning thread; 0 before its first unit.
    pub fn tid(&self) -> u32 {
        self.tid.load(Ordering::Relaxed)
    }

    /// A unit of work begins at `now` (`now` must not be 0).
    #[inline]
    pub fn begin(&self, what: Label, now: Ns) {
        if self.tid.load(Ordering::Relaxed) == 0 {
            self.tid.store(
                rustix::thread::gettid().as_raw_nonzero().get() as u32,
                Ordering::Relaxed,
            );
        }
        self.what.store(what.0, Ordering::Relaxed);
        self.units.fetch_add(1, Ordering::Relaxed);
        self.since.store(now.max(1), Ordering::Release);
        if let Some(w) = self.watcher.get() {
            w.notify();
        }
    }

    /// The thread is about to block.
    #[inline]
    pub fn end(&self) {
        self.since.store(0, Ordering::Release);
    }

    /// `(since, what, units begun)` of the unit under way, or `None` while blocked.
    pub fn current(&self) -> Option<(Ns, Label, u64)> {
        let since = self.since.load(Ordering::Acquire);
        (since != 0).then(|| {
            (
                since,
                Label(self.what.load(Ordering::Relaxed)),
                self.units.load(Ordering::Relaxed),
            )
        })
    }
}

/// One thread's heartbeat; without the `measure` feature it records nothing.
#[cfg(not(feature = "measure"))]
#[derive(Debug)]
pub struct Heartbeat {
    name: &'static str,
}

#[cfg(not(feature = "measure"))]
impl Heartbeat {
    pub fn new(name: &'static str) -> Arc<Heartbeat> {
        Arc::new(Heartbeat { name })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    #[inline(always)]
    pub fn label(&self, _what: &'static str) -> Label {
        Label(0)
    }

    pub fn label_name(&self, _label: Label) -> &'static str {
        "(unlabelled)"
    }

    #[inline(always)]
    pub fn watch_with(&self, _wake: Arc<Wake>) {}

    #[inline(always)]
    pub fn tid(&self) -> u32 {
        0
    }

    #[inline(always)]
    pub fn begin(&self, _what: Label, _now: Ns) {}

    #[inline(always)]
    pub fn end(&self) {}

    #[inline(always)]
    pub fn current(&self) -> Option<(Ns, Label, u64)> {
        None
    }
}

#[cfg(all(test, feature = "measure"))]
mod tests {
    use super::*;

    #[test]
    fn begin_and_end_publish_the_unit() {
        let hb = Heartbeat::new("content");
        let turn = hb.label("turn");
        assert_eq!(hb.label("turn"), turn, "labels are interned");
        assert!(hb.current().is_none());
        hb.begin(turn, 1_000);
        assert_eq!(hb.current(), Some((1_000, turn, 1)));
        assert_eq!(hb.label_name(turn), "turn");
        hb.end();
        assert!(hb.current().is_none());
    }

    #[test]
    fn begin_wakes_an_armed_watcher() {
        let hb = Heartbeat::new("stage");
        let w = Wake::eventfd().unwrap();
        hb.watch_with(w.clone());
        let l = hb.label("compose");
        hb.begin(l, 5);
        assert_eq!(w.wakes_sent(), 0, "the watcher was not asleep");
        w.arm();
        hb.begin(l, 6);
        assert_eq!(w.wakes_sent(), 1);
    }
}
