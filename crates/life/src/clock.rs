//! Wall-clock time for the components that show it, at the cost of what is shown (`05ab` §3).
//!
//! One signal holds the current second. A timer aligned to the next second advances it, and it is
//! armed only while a computation reads the second: a countdown or a clock built on screen reads it
//! through [`Clock::second`], and when the last such reader goes (its item released, hidden or
//! closed) the next tick finds no reader and stops. Nothing runs at rest; a ticking readout costs
//! its own text, once a second (the owner's rule, `05ab` §3 "The digits").
//!
//! The wall clock is a source the Program or a test may replace ([`Clock::set_source`]): tests
//! move a fake clock and run Content's timers, so nothing waits for real seconds.
//!
//! What the Stage moves by itself (a dial it turns, `World::spin`) is told in the Stage's own
//! monotonic time: [`Clock::mono_at`] gives the monotonic moment of a wall-clock instant.

use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::world::{TimerId, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Milliseconds since the Unix epoch, now.
pub type Source = Rc<dyn Fn() -> i64>;

/// Nanoseconds on the Stage's monotonic clock, now.
pub type Mono = Rc<dyn Fn(&World) -> u64>;

/// The system's wall clock.
pub fn system_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The shared second.
pub struct Clock {
    /// Seconds since the Unix epoch at the last tick (or the last read that armed the timer).
    second: Signal<i64>,
    armed: Cell<Option<TimerId>>,
    source: RefCell<Source>,
    /// The monotonic clock (`None`: the turn's own time, `World::now_ns`).
    mono: RefCell<Option<Mono>>,
    /// Ticks run, for the tests' and the measurement's counts.
    ticks: Cell<u64>,
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clock").field("armed", &self.armed.get().is_some()).field("ticks", &self.ticks.get()).finish_non_exhaustive()
    }
}

impl Clock {
    /// A clock whose signal belongs to the current scope (the components' shared scope).
    pub fn new(w: &mut World) -> Rc<Clock> {
        let now = system_ms();
        Rc::new(Clock { second: w.signal(now.div_euclid(1000)), armed: Cell::new(None), source: RefCell::new(Rc::new(system_ms)), mono: RefCell::new(None), ticks: Cell::new(0) })
    }

    /// Replaces the monotonic clock (a test whose fake wall clock must not run apart from it).
    pub fn set_mono(&self, mono: Mono) {
        *self.mono.borrow_mut() = Some(mono);
    }

    /// The moment on the Stage's monotonic clock at which the wall clock reads `wall_ms`, taking
    /// both to run alike from now on. The monotonic clock starts at zero, so an instant before it
    /// began is given `period_ms` later, as often as needed: for something that repeats every
    /// `period_ms` (a dial's turn) that is the same moment.
    pub fn mono_at(&self, w: &World, wall_ms: i64, period_ms: i64) -> u64 {
        let now = match &*self.mono.borrow() {
            Some(m) => m(w),
            None => w.now_ns,
        };
        let mut at = i128::from(now) - i128::from(self.now_ms() - wall_ms) * 1_000_000;
        let period = i128::from(period_ms.max(1)) * 1_000_000;
        if at < 0 {
            at += (-at).div_euclid(period) * period;
            if at < 0 {
                at += period;
            }
        }
        u64::try_from(at).unwrap_or(u64::MAX)
    }

    /// Replaces the wall clock (a test's fake one); the second follows at the next read or tick.
    pub fn set_source(&self, source: Source) {
        *self.source.borrow_mut() = source;
    }

    /// Milliseconds since the Unix epoch, now, untracked (for a handler acting at this instant).
    pub fn now_ms(&self) -> i64 {
        (self.source.borrow())()
    }

    /// The current second, tracked: a computation that reads it re-runs once a second, for as long
    /// as it exists. Reading arms the tick when nothing kept it armed.
    pub fn second(self: &Rc<Self>, w: &mut World) -> i64 {
        let s = w.get(self.second);
        if self.armed.get().is_some() {
            return s;
        }
        // Idle until now: the signal may be stale. The fresh second is returned at once; the
        // signal catches up in the next turn (a write inside a computation is deferred), when
        // readers that saw the fresh value re-run to the same text.
        let fresh = self.now_ms().div_euclid(1000);
        if fresh != s {
            w.set(self.second, fresh);
        }
        self.arm(w);
        fresh
    }

    /// Whether the per-second timer is armed (nothing reads the second when it is not).
    pub fn armed(&self) -> bool {
        self.armed.get().is_some()
    }

    /// Ticks run so far.
    pub fn ticks(&self) -> u64 {
        self.ticks.get()
    }

    fn arm(self: &Rc<Self>, w: &mut World) {
        let now = self.now_ms();
        // To the next whole second, and never less than 1 ms (a tick landing on the boundary).
        let delay_ms = (1000 - now.rem_euclid(1000)).max(1) as u64;
        let me = self.clone();
        let id = w.after(delay_ms * 1_000_000, move |w| me.tick(w));
        self.armed.set(Some(id));
    }

    fn tick(self: &Rc<Self>, w: &mut World) {
        self.armed.set(None);
        if w.rt_ref().readers(self.second.id).is_empty() {
            // Nobody shows the time: stop until the next read.
            return;
        }
        self.ticks.set(self.ticks.get() + 1);
        let now = self.now_ms().div_euclid(1000);
        w.set(self.second, now);
        self.arm(w);
    }
}
