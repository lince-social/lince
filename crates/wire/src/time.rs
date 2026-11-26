//! Time base shared by every thread: `CLOCK_MONOTONIC` in nanoseconds.

use rustix::time::{ClockId, clock_gettime};

/// Nanoseconds on `CLOCK_MONOTONIC`.
pub type Ns = u64;

/// Sequence number of a device event, given when the Stage reads it (`02f` Part 17).
pub type InputSeq = u64;

pub const NS_PER_MS: u64 = 1_000_000;
pub const NS_PER_SEC: u64 = 1_000_000_000;

/// Current time on `CLOCK_MONOTONIC` — or, in a build with the `test-clock` feature (tests only),
/// on the virtual clock installed on this thread ([`test_clock`]), when there is one.
#[inline]
pub fn now_ns() -> Ns {
    #[cfg(feature = "test-clock")]
    if let Some(t) = test_clock::now() {
        return t;
    }
    real_ns()
}

/// `CLOCK_MONOTONIC`, whatever clock the thread reads: what kernel timers count in.
#[inline]
pub fn real_ns() -> Ns {
    let ts = clock_gettime(ClockId::Monotonic);
    ts.tv_sec as u64 * NS_PER_SEC + ts.tv_nsec as u64
}

/// The `CLOCK_MONOTONIC` time at which a timer must fire for deadline `at` of [`now_ns`]: `at`
/// itself, except under a virtual clock ([`test_clock`]), where it is as far ahead of the real
/// clock as `at` is ahead of the virtual one (a frozen clock's timers then fire, find nothing due
/// and are armed again; nothing spins).
#[inline]
pub fn timer_ns(at: Ns) -> Ns {
    #[cfg(feature = "test-clock")]
    if let Some(now) = test_clock::now() {
        return real_ns().saturating_add(at.saturating_sub(now));
    }
    at
}

/// A virtual clock for tests (stage DS-79): time that moves only when the test moves it, so timed
/// behaviour (a slide's way, springs, delays, timeouts) is exact under any load.
///
/// Installed per thread ([`install`]): [`now_ns`] on that thread then reads it. Only builds with
/// the `test-clock` feature read it — the Stage's tests enable it as a dev-dependency feature —
/// so the product never pays for it: without the feature [`install`] does nothing, [`current`] is
/// `None` and [`now_ns`] has no branch.
pub mod test_clock {
    use super::Ns;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A clock the test sets and advances; shared by the threads it is installed on.
    #[derive(Debug)]
    pub struct VirtualClock {
        now: AtomicU64,
    }

    impl VirtualClock {
        /// A clock standing at the real time now.
        pub fn new() -> Arc<VirtualClock> {
            Arc::new(VirtualClock { now: AtomicU64::new(super::real_ns()) })
        }

        pub fn now(&self) -> Ns {
            self.now.load(Ordering::Acquire)
        }

        /// Moves the clock forward by `dt` ns.
        pub fn advance(&self, dt: Ns) {
            self.now.fetch_add(dt, Ordering::AcqRel);
        }

        /// Sets the clock to `t`, never backwards.
        pub fn set(&self, t: Ns) {
            self.now.fetch_max(t, Ordering::AcqRel);
        }
    }

    #[cfg(feature = "test-clock")]
    thread_local! {
        static CLOCK: std::cell::RefCell<Option<Arc<VirtualClock>>> = const { std::cell::RefCell::new(None) };
    }

    /// Makes `clock` this thread's time (`None`: the real clock again). Does nothing in a build
    /// without the `test-clock` feature.
    pub fn install(clock: Option<Arc<VirtualClock>>) {
        #[cfg(feature = "test-clock")]
        CLOCK.with(|c| *c.borrow_mut() = clock);
        #[cfg(not(feature = "test-clock"))]
        let _ = clock;
    }

    /// This thread's virtual clock, to install on a thread it spawns; `None` without one (and
    /// always without the `test-clock` feature).
    pub fn current() -> Option<Arc<VirtualClock>> {
        #[cfg(feature = "test-clock")]
        return CLOCK.with(|c| c.borrow().clone());
        #[cfg(not(feature = "test-clock"))]
        None
    }

    /// This thread's virtual time, if a clock is installed.
    #[cfg(feature = "test-clock")]
    #[inline]
    pub(crate) fn now() -> Option<Ns> {
        CLOCK.with(|c| c.borrow().as_ref().map(|k| k.now()))
    }
}

/// CPU time consumed by the calling thread.
#[inline]
pub fn thread_cpu_ns() -> Ns {
    let ts = clock_gettime(ClockId::ThreadCPUTime);
    ts.tv_sec as u64 * NS_PER_SEC + ts.tv_nsec as u64
}

#[cfg(all(test, feature = "test-clock"))]
mod tests {
    use super::*;

    #[test]
    fn a_virtual_clock_is_the_threads_time_and_its_timers_keep_their_distance() {
        let clock = test_clock::VirtualClock::new();
        clock.set(1_000_000_000);
        let start = clock.now();
        test_clock::install(Some(clock.clone()));
        assert_eq!(now_ns(), start, "frozen");
        clock.advance(16_666_667);
        assert_eq!(now_ns(), start + 16_666_667);
        // A deadline 4 ms ahead of the virtual clock is a timer 4 ms ahead of the real one.
        let real = real_ns();
        let t = timer_ns(now_ns() + 4_000_000);
        assert!(t >= real + 4_000_000 && t < real_ns() + 4_000_001, "{t} vs {real}");
        // Never backwards; another thread reads the real clock unless the clock is installed there.
        clock.set(start);
        assert_eq!(now_ns(), start + 16_666_667);
        let other = std::thread::spawn(now_ns).join().expect("thread");
        assert!(other > 1_000_000_000 && test_clock::current().is_some());
        test_clock::install(None);
        assert!(now_ns() >= real);
    }
}
