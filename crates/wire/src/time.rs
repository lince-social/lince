#[cfg(target_os = "linux")]
use rustix::time::{ClockId, clock_gettime};

pub type Ns = u64;

pub type InputSeq = u64;

pub const NS_PER_MS: u64 = 1_000_000;
pub const NS_PER_SEC: u64 = 1_000_000_000;

#[inline]
pub fn now_ns() -> Ns {
    #[cfg(feature = "test-clock")]
    if let Some(t) = test_clock::now() {
        return t;
    }
    real_ns()
}

#[cfg(target_os = "linux")]
#[inline]
pub fn real_ns() -> Ns {
    let ts = clock_gettime(ClockId::Monotonic);
    ts.tv_sec as u64 * NS_PER_SEC + ts.tv_nsec as u64
}

#[inline]
pub fn timer_ns(at: Ns) -> Ns {
    #[cfg(feature = "test-clock")]
    if let Some(now) = test_clock::now() {
        return real_ns().saturating_add(at.saturating_sub(now));
    }
    at
}

#[cfg(not(target_os = "linux"))]
pub fn real_ns() -> Ns {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_nanos() as Ns
        + NS_PER_SEC
}

#[cfg(not(target_os = "linux"))]
pub fn thread_cpu_ns() -> Ns {
    0
}

pub mod test_clock {
    use super::Ns;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[derive(Debug)]
    pub struct VirtualClock {
        now: AtomicU64,
    }

    impl VirtualClock {
        pub fn new() -> Arc<VirtualClock> {
            Arc::new(VirtualClock {
                now: AtomicU64::new(super::real_ns()),
            })
        }

        pub fn now(&self) -> Ns {
            self.now.load(Ordering::Acquire)
        }

        pub fn advance(&self, dt: Ns) {
            self.now.fetch_add(dt, Ordering::AcqRel);
        }

        pub fn set(&self, t: Ns) {
            self.now.fetch_max(t, Ordering::AcqRel);
        }
    }

    #[cfg(feature = "test-clock")]
    thread_local! {
        static CLOCK: std::cell::RefCell<Option<Arc<VirtualClock>>> = const { std::cell::RefCell::new(None) };
    }

    pub fn install(clock: Option<Arc<VirtualClock>>) {
        #[cfg(feature = "test-clock")]
        CLOCK.with(|c| *c.borrow_mut() = clock);
        #[cfg(not(feature = "test-clock"))]
        let _ = clock;
    }

    pub fn current() -> Option<Arc<VirtualClock>> {
        #[cfg(feature = "test-clock")]
        return CLOCK.with(|c| c.borrow().clone());
        #[cfg(not(feature = "test-clock"))]
        None
    }

    #[cfg(feature = "test-clock")]
    #[inline]
    pub(crate) fn now() -> Option<Ns> {
        CLOCK.with(|c| c.borrow().as_ref().map(|k| k.now()))
    }
}

#[cfg(target_os = "linux")]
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
        let real = real_ns();
        let t = timer_ns(now_ns() + 4_000_000);
        assert!(
            t >= real + 4_000_000 && t < real_ns() + 4_000_001,
            "{t} vs {real}"
        );
        clock.set(start);
        assert_eq!(now_ns(), start + 16_666_667);
        let other = std::thread::spawn(now_ns).join().expect("thread");
        assert!(other > 1_000_000_000 && test_clock::current().is_some());
        test_clock::install(None);
        assert!(now_ns() >= real);
    }
}
