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
//! Each record also says where the thread's time went while it was over its limit — on a CPU,
//! waiting for one, blocked, with its major page faults — and what it was seen doing at each
//! look: running, or asleep in which kernel function and which system call
//! (`/proc/self/task/<tid>/{schedstat,stat,wchan,syscall}`). A stall with the thread asleep in
//! `futex` waited for a lock; in `ioctl` or `ppoll` on the GPU's fences; in a page fault
//! (`syscall none`, state `D`) for the disk.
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
    /// Where the thread's time went while the watchdog saw the unit over its limit (from its
    /// first sighting to its last, from `/proc/self/task/<tid>/schedstat` and `stat`; 0 where the
    /// kernel does not say): on a CPU, runnable but waiting for one, and blocked for the rest of
    /// the wall time (page faults from disk, a lock, a fence). A long unit with little CPU and
    /// major faults waited for the disk; with little CPU and no faults, for a lock or the GPU;
    /// with a long run-queue wait, for a CPU.
    pub cpu_ns: u64,
    pub runq_ns: u64,
    pub blocked_ns: u64,
    pub major_faults: u64,
    /// What the thread was doing at each look while over its limit, most seen first: `running`,
    /// or `<state> <kernel function> syscall <name>` (at most [`SEEN_KINDS`] kinds; the rest are
    /// counted as `other`).
    pub seen: Vec<(String, u32)>,
}

/// Kinds of activity an overrun keeps.
pub const SEEN_KINDS: usize = 6;

/// What the kernel says a thread has used so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ThreadUse {
    at: Ns,
    cpu_ns: u64,
    runq_ns: u64,
    major_faults: u64,
}

/// Reads a thread's cumulative CPU time, run-queue wait and major faults.
fn thread_use(tid: u32, at: Ns) -> Option<ThreadUse> {
    if tid == 0 {
        return None;
    }
    let sched = std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat")).ok()?;
    let mut f = sched.split_whitespace();
    let cpu_ns = f.next()?.parse().ok()?;
    let runq_ns = f.next()?.parse().ok()?;
    // `stat`: the fields after the command's closing parenthesis; majflt is the 12th field overall.
    let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 2..];
    let major_faults = rest.split_whitespace().nth(9)?.parse().ok()?;
    Some(ThreadUse { at, cpu_ns, runq_ns, major_faults })
}

/// What a thread is doing now: `running`, or asleep in which kernel function (its wait channel)
/// and which system call (`none`: not in one, as in a page fault).
fn thread_doing(tid: u32) -> Option<String> {
    if tid == 0 {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).ok()?;
    let state = stat[stat.rfind(')')? + 2..].chars().next()?;
    if state == 'R' {
        return Some("running".into());
    }
    let wchan = std::fs::read_to_string(format!("/proc/self/task/{tid}/wchan")).unwrap_or_default();
    let wchan = match wchan.trim() {
        "" | "0" => "?",
        w => w,
    };
    let sys = std::fs::read_to_string(format!("/proc/self/task/{tid}/syscall")).unwrap_or_default();
    let nr = sys.split_whitespace().next().unwrap_or("?");
    Some(format!("{state} {wchan} syscall {}", syscall_name(nr)))
}

/// The name of a system call by its number as `/proc/<tid>/syscall` gives it (the ones a frame
/// thread waits in; others by number).
fn syscall_name(nr: &str) -> std::borrow::Cow<'_, str> {
    #[cfg(target_arch = "x86_64")]
    let name = match nr {
        "-1" => Some("none"),
        "0" => Some("read"),
        "1" => Some("write"),
        "7" => Some("poll"),
        "9" => Some("mmap"),
        "11" => Some("munmap"),
        "16" => Some("ioctl"),
        "17" => Some("pread64"),
        "23" => Some("select"),
        "35" => Some("nanosleep"),
        "46" => Some("sendmsg"),
        "47" => Some("recvmsg"),
        "74" => Some("fsync"),
        "202" => Some("futex"),
        "230" => Some("clock_nanosleep"),
        "232" => Some("epoll_wait"),
        "257" => Some("openat"),
        "271" => Some("ppoll"),
        "281" => Some("epoll_pwait"),
        "441" => Some("epoll_pwait2"),
        "449" => Some("futex_waitv"),
        _ => None,
    };
    #[cfg(not(target_arch = "x86_64"))]
    let name: Option<&str> = if nr == "-1" { Some("none") } else { None };
    match name {
        Some(n) => n.into(),
        None => nr.into(),
    }
}

impl Overrun {
    /// One look saw the thread doing `what`.
    fn saw(&mut self, what: String) {
        if let Some(e) = self.seen.iter_mut().find(|(k, _)| *k == what) {
            e.1 += 1;
        } else if self.seen.len() < SEEN_KINDS - 1 || (self.seen.len() < SEEN_KINDS && what == "other") {
            self.seen.push((what, 1));
        } else if let Some(e) = self.seen.iter_mut().find(|(k, _)| k == "other") {
            e.1 += 1;
        } else {
            self.seen.push(("other".into(), 1));
        }
        self.seen.sort_by_key(|e| std::cmp::Reverse(e.1));
    }

    /// The use between two readings of the same unit.
    fn account(&mut self, from: Option<ThreadUse>, to: Option<ThreadUse>) {
        let (Some(a), Some(b)) = (from, to) else {
            return;
        };
        let wall = b.at.saturating_sub(a.at);
        self.cpu_ns = b.cpu_ns.saturating_sub(a.cpu_ns);
        self.runq_ns = b.runq_ns.saturating_sub(a.runq_ns);
        self.blocked_ns = wall.saturating_sub(self.cpu_ns + self.runq_ns);
        self.major_faults = b.major_faults.saturating_sub(a.major_faults);
    }
}

struct Watched {
    hb: Arc<Heartbeat>,
    limit_ns: u64,
    /// The unit (by its count) last recorded, and the index of its record.
    last: Option<(u64, usize)>,
    /// The thread's use when the current overrun was first seen.
    first: Option<ThreadUse>,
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
        let join = std::thread::Builder::new().name("watchdog".into()).spawn(move || run(watched.into_iter().map(|(hb, limit_ns)| Watched { hb, limit_ns, last: None, first: None }).collect(), s, w, r))?;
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
        let used = thread_use(w.hb.tid(), now);
        let doing = thread_doing(w.hb.tid());
        let Ok(mut r) = records.lock() else {
            continue;
        };
        let i = match w.last {
            // The same unit, still running: the record grows.
            Some((u, i)) if u == unit && i < r.len() => {
                r[i].seen_ns = ran;
                r[i].long |= ran > LONG_NS;
                r[i].account(w.first, used);
                i
            }
            _ => {
                r.push(Overrun { thread: w.hb.name(), what: w.hb.label_name(what), since, seen_ns: ran, limit_ns: w.limit_ns, long: ran > LONG_NS, cpu_ns: 0, runq_ns: 0, blocked_ns: 0, major_faults: 0, seen: Vec::new() });
                w.last = Some((unit, r.len() - 1));
                w.first = used;
                r.len() - 1
            }
        };
        if let Some(d) = doing {
            r[i].saw(d);
        }
    }
    running
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_threads_use_is_read_and_split_into_cpu_waiting_and_blocked() {
        let tid = rustix::thread::gettid().as_raw_nonzero().get() as u32;
        let a = thread_use(tid, now_ns()).expect("schedstat and stat of this thread");
        // 5 ms of this thread's CPU (however long a loaded machine makes that), then a sleep:
        // the second reading has the CPU, and the sleep is blocked time.
        let c0 = crate::time::thread_cpu_ns();
        while crate::time::thread_cpu_ns() - c0 < 5_000_000 {}
        std::thread::sleep(Duration::from_millis(20));
        let b = thread_use(tid, now_ns()).expect("again");
        assert!(b.cpu_ns > a.cpu_ns);
        let mut o = Overrun { thread: "t", what: "w", since: 0, seen_ns: 0, limit_ns: 0, long: false, cpu_ns: 0, runq_ns: 0, blocked_ns: 0, major_faults: 0, seen: Vec::new() };
        o.account(Some(a), Some(b));
        assert!(o.cpu_ns >= 4_000_000 && o.blocked_ns >= 15_000_000, "{o:?}");
        assert_eq!(thread_use(0, 0), None);
    }

    #[test]
    fn a_sleeping_thread_is_seen_asleep_in_its_system_call_and_kinds_are_bounded() {
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            tx.send(rustix::thread::gettid().as_raw_nonzero().get() as u32).expect("tid");
            // Blocks in a futex until told to finish.
            let _ = done_rx.recv();
        });
        let tid = rx.recv().expect("tid");
        let mut doing = None;
        for _ in 0..200 {
            doing = thread_doing(tid);
            if doing.as_deref().is_some_and(|d| d.starts_with('S')) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let _ = done_tx.send(());
        t.join().expect("join");
        let doing = doing.expect("its state");
        assert!(doing.starts_with("S "), "{doing}");
        #[cfg(target_arch = "x86_64")]
        assert!(doing.ends_with("syscall futex"), "{doing}");
        assert_eq!(thread_doing(u32::MAX).as_deref(), None, "no such thread");
        assert_eq!(thread_doing(rustix::thread::gettid().as_raw_nonzero().get() as u32).as_deref(), Some("running"));

        let mut o = Overrun { thread: "t", what: "w", since: 0, seen_ns: 0, limit_ns: 0, long: false, cpu_ns: 0, runq_ns: 0, blocked_ns: 0, major_faults: 0, seen: Vec::new() };
        for k in 0..20 {
            o.saw(format!("kind {}", k % 9));
        }
        o.saw("kind 0".into());
        assert_eq!(o.seen.len(), SEEN_KINDS);
        // Kinds 0–4 have their own entries; 5–8 came when no room was left.
        assert_eq!(o.seen[0], ("other".to_string(), 8), "most seen first");
        assert_eq!(o.seen[1], ("kind 0".to_string(), 4));
        assert!(o.seen.windows(2).all(|w| w[0].1 >= w[1].1));
        assert_eq!(o.seen.iter().map(|e| e.1).sum::<u32>(), 21, "every look counted");
        assert!(o.seen.iter().any(|(k, _)| k == "other"));
    }

    #[test]
    fn a_unit_over_its_limit_is_recorded_once_with_its_name_and_grows_while_it_runs() {
        let hb = Heartbeat::new("stage");
        let compose = hb.label("compose");
        let mut watched = vec![Watched { hb: hb.clone(), limit_ns: STAGE_LIMIT_NS, last: None, first: None }];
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
