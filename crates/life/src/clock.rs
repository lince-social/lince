use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::world::{TimerId, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub type Source = Rc<dyn Fn() -> i64>;

pub type Mono = Rc<dyn Fn(&World) -> u64>;

pub fn system_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub struct Clock {
    second: Signal<i64>,
    armed: Cell<Option<TimerId>>,
    source: RefCell<Source>,
    mono: RefCell<Option<Mono>>,
    ticks: Cell<u64>,
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clock")
            .field("armed", &self.armed.get().is_some())
            .field("ticks", &self.ticks.get())
            .finish_non_exhaustive()
    }
}

impl Clock {
    pub fn new(w: &mut World) -> Rc<Clock> {
        let now = system_ms();
        Rc::new(Clock {
            second: w.signal(now.div_euclid(1000)),
            armed: Cell::new(None),
            source: RefCell::new(Rc::new(system_ms)),
            mono: RefCell::new(None),
            ticks: Cell::new(0),
        })
    }

    pub fn set_mono(&self, mono: Mono) {
        *self.mono.borrow_mut() = Some(mono);
    }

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

    pub fn set_source(&self, source: Source) {
        *self.source.borrow_mut() = source;
    }

    pub fn now_ms(&self) -> i64 {
        (self.source.borrow())()
    }

    pub fn second(self: &Rc<Self>, w: &mut World) -> i64 {
        let s = w.get(self.second);
        if self.armed.get().is_some() {
            return s;
        }
        let fresh = self.now_ms().div_euclid(1000);
        if fresh != s {
            w.set(self.second, fresh);
        }
        self.arm(w);
        fresh
    }

    pub fn armed(&self) -> bool {
        self.armed.get().is_some()
    }

    pub fn ticks(&self) -> u64 {
        self.ticks.get()
    }

    fn arm(self: &Rc<Self>, w: &mut World) {
        let now = self.now_ms();
        let delay_ms = (1000 - now.rem_euclid(1000)).max(1) as u64;
        let me = self.clone();
        let id = w.after(delay_ms * 1_000_000, move |w| me.tick(w));
        self.armed.set(Some(id));
    }

    fn tick(self: &Rc<Self>, w: &mut World) {
        self.armed.set(None);
        if w.rt_ref().readers(self.second.id).is_empty() {
            return;
        }
        self.ticks.set(self.ticks.get() + 1);
        let now = self.now_ms().div_euclid(1000);
        w.set(self.second, now);
        self.arm(w);
    }
}
