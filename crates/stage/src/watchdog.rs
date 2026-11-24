//! The watchdog: overrun records for the interaction threads (design: `05n` §8, `04d` §6.1).
//!
//! The Stage and Content each publish "running since, in what" through a
//! [`lince_wire::Heartbeat`]. This thread sleeps while every heartbeat is idle (a heartbeat's
//! `begin` wakes it) and otherwise looks every 10 ms:
//!
//! | Observed | Recorded |
//! | --- | --- |
//! | a Stage handler over 4 ms | an overrun with the name of what was running |
//! | a Content step over 2 ms | the same |
//! | either over 50 ms | the same, marked long (the thread's stack is not captured in this build) |
//!
//! A frame that missed its flip is recorded with its frame record and cause
//! (`measure::MissReason`), not here.

use crate::sync::Wake;
use crate::time::{Ns, now_ns};
use lince_wire::Heartbeat;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// How often the watchdog looks while some thread is running.
pub const LOOK_EVERY: Duration = Duration::from_millis(10);
/// The limit of a Stage handler.
pub const STAGE_LIMIT_NS: u64 = 4_000_000;
/// The limit of a Content step.
pub const CONTENT_LIMIT_NS: u64 = 2_000_000;
/// Beyond this a unit is long (the design captures the thread's stack then).
pub const LONG_NS: u64 = 50_000_000;

/// One unit of work that ran over its limit.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Overrun {
    pub thread: &'static str,
    /// What the thread said it was doing.
    pub what: &'static str,
    /// When the unit began.
    pub since: Ns,
    /// How long it had run when the watchdog last saw it running (at least the limit).
    pub seen_ns: u64,
    pub limit_ns: u64,
    /// It ran over 50 ms.
    pub long: bool,
}

struct Watched {
    hb: Arc<Heartbeat>,
    limit_ns: u64,
    /// The unit (by its count) last recorded, and the index of its record.
    last: Option<(u64, usize)>,
}

/// A running watchdog thread.
#[derive(Debug)]
pub struct Watchdog {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    records: Arc<Mutex<Vec<Overrun>>>,
    join: Option<JoinHandle<()>>,
}

impl Watchdog {
    /// Starts watching `(heartbeat, limit)` pairs.
    pub fn start(watched: Vec<(Arc<Heartbeat>, u64)>) -> std::io::Result<Watchdog> {
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Wake::parked();
        for (hb, _) in &watched {
            hb.watch_with(wake.clone());
        }
        let records: Arc<Mutex<Vec<Overrun>>> = Arc::default();
        let (s, w, r) = (stop.clone(), wake.clone(), records.clone());
        let join = std::thread::Builder::new().name("watchdog".into()).spawn(move || run(watched.into_iter().map(|(hb, limit_ns)| Watched { hb, limit_ns, last: None }).collect(), s, w, r))?;
        Ok(Watchdog { stop, wake, records, join: Some(join) })
    }

    /// The overruns recorded so far.
    pub fn records(&self) -> Vec<Overrun> {
        self.records.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// Stops the thread and returns every record.
    pub fn stop(mut self) -> Vec<Overrun> {
        self.halt();
        self.records()
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.wake.notify_always();
        if let Some(j) = self.join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.halt();
    }
}

fn run(mut watched: Vec<Watched>, stop: Arc<AtomicBool>, wake: Arc<Wake>, records: Arc<Mutex<Vec<Overrun>>>) {
    while !stop.load(Ordering::Acquire) {
        if !look(&mut watched, &records, now_ns()) {
            // Every thread is blocked: sleep until one begins a unit (re-check after arming, so
            // a `begin` in between is not missed).
            wake.arm();
            if !watched.iter().any(|w| w.hb.current().is_some()) && !stop.load(Ordering::Acquire) {
                std::thread::park();
            }
            wake.disarm();
            continue;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// One look at every heartbeat. Returns whether any thread is running.
fn look(watched: &mut [Watched], records: &Mutex<Vec<Overrun>>, now: Ns) -> bool {
    let mut running = false;
    for w in watched.iter_mut() {
        let Some((since, what, unit)) = w.hb.current() else {
            continue;
        };
        running = true;
        let ran = now.saturating_sub(since);
        if ran <= w.limit_ns {
            continue;
        }
        let Ok(mut r) = records.lock() else {
            continue;
        };
        match w.last {
            // The same unit, still running: the record grows.
            Some((u, i)) if u == unit && i < r.len() => {
                r[i].seen_ns = ran;
                r[i].long |= ran > LONG_NS;
            }
            _ => {
                r.push(Overrun { thread: w.hb.name(), what: w.hb.label_name(what), since, seen_ns: ran, limit_ns: w.limit_ns, long: ran > LONG_NS });
                w.last = Some((unit, r.len() - 1));
            }
        }
    }
    running
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_over_its_limit_is_recorded_once_with_its_name_and_grows_while_it_runs() {
        let hb = Heartbeat::new("stage");
        let compose = hb.label("compose");
        let mut watched = vec![Watched { hb: hb.clone(), limit_ns: STAGE_LIMIT_NS, last: None }];
        let records = Mutex::new(Vec::new());
        assert!(!look(&mut watched, &records, 1_000), "nothing running");
        hb.begin(compose, 1_000);
        assert!(look(&mut watched, &records, 1_000 + 3_000_000), "running, under the limit");
        assert!(records.lock().unwrap().is_empty());
        look(&mut watched, &records, 1_000 + 5_000_000);
        look(&mut watched, &records, 1_000 + 60_000_000);
        let r = records.lock().unwrap().clone();
        assert_eq!(r.len(), 1, "one record per unit");
        assert_eq!((r[0].thread, r[0].what, r[0].seen_ns, r[0].long), ("stage", "compose", 60_000_000, true));
        // A new unit over the limit is a new record.
        hb.end();
        hb.begin(compose, 100_000_000);
        look(&mut watched, &records, 100_000_000 + 4_500_000);
        assert_eq!(records.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_thread_sleeps_while_idle_and_records_a_long_unit() {
        let hb = Heartbeat::new("content");
        let step = hb.label("step");
        let dog = Watchdog::start(vec![(hb.clone(), CONTENT_LIMIT_NS)]).expect("watchdog");
        std::thread::sleep(Duration::from_millis(30));
        assert!(dog.records().is_empty(), "idle: nothing recorded");
        hb.begin(step, now_ns());
        std::thread::sleep(Duration::from_millis(40));
        hb.end();
        let r = dog.stop();
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!((r[0].thread, r[0].what), ("content", "step"));
        assert!(r[0].seen_ns >= CONTENT_LIMIT_NS && !r[0].long);
    }
}
