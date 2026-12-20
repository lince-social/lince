//! The watchdog: overrun records for the interaction threads (design: `05n` §8, `04d` §6.1).
//!
//! The Stage and Content each publish "running since, in what" through a
//! [`lince_wire::Heartbeat`]. This thread sleeps until a unit may have passed its limit and looks
//! then: a unit's beginning plus its limit, and every 10 ms while one is over it. Units that end
//! in time cost it nothing for a thread that arms a [`Deadline`] (the Stage: armed when its loop
//! wakes, disarmed before it blocks again, render's DR-59); a thread without one (Content) wakes
//! it with its first unit after it slept, as before.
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
use crate::time::{NS_PER_SEC, Ns, now_ns};
use lince_wire::Heartbeat;
use rustix::event::{PollFd, PollFlags};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    /// with a long run-queue wait, for a CPU. The split between waiting and blocked is the
    /// kernel's and approximate: on a loaded machine it can count part of a sleep as waiting.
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
    let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 2..];
    let major_faults = rest.split_whitespace().nth(9)?.parse().ok()?;
    Some(ThreadUse {
        at,
        cpu_ns,
        runq_ns,
        major_faults,
    })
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
        } else if self.seen.len() < SEEN_KINDS - 1
            || (self.seen.len() < SEEN_KINDS && what == "other")
        {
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
    /// The deadline its thread arms, when it has one (DR-59).
    timer: Option<Arc<OwnedFd>>,
    /// That deadline passed while the thread is still busy: the watchdog keeps the time itself
    /// until the thread blocks.
    fired: bool,
}

/// The deadline of a watched thread (render's DR-59): armed when the thread wakes, disarmed before
/// it blocks again; the watchdog sleeps on it. A thread whose units end in time never wakes the
/// watchdog; one still busy at its limit does, and is watched from then on as before.
#[derive(Debug)]
pub struct Deadline {
    fd: Arc<OwnedFd>,
    limit_ns: u64,
    armed: bool,
}

impl Deadline {
    /// The thread woke at `now`: the watchdog looks at `now` plus the limit unless disarmed first.
    #[inline]
    pub fn arm(&mut self, now: Ns) {
        set_deadline(&self.fd, now.saturating_add(self.limit_ns).max(1));
        self.armed = true;
    }

    /// The thread is about to block.
    #[inline]
    pub fn disarm(&mut self) {
        if self.armed {
            set_deadline(&self.fd, 0);
            self.armed = false;
        }
    }
}

/// Sets a timer to fire at `at` (`CLOCK_MONOTONIC` ns); 0 disarms it.
fn set_deadline(fd: &OwnedFd, at: Ns) {
    let at = if at == 0 {
        0
    } else {
        crate::time::timer_ns(at)
    };
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: (at / NS_PER_SEC) as i64,
            tv_nsec: (at % NS_PER_SEC) as i64,
        },
    };
    let _ = timerfd_settime(fd, TimerfdTimerFlags::ABSTIME, &spec);
}

/// A running watchdog thread.
#[derive(Debug)]
pub struct Watchdog {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    records: Arc<Mutex<Vec<Overrun>>>,
    /// Returns from its blocking wait.
    wakes: Arc<AtomicU64>,
    join: Option<JoinHandle<()>>,
}

impl Watchdog {
    /// Starts watching `(heartbeat, limit)` pairs; each heartbeat's first unit after the watchdog
    /// slept wakes it.
    pub fn start(watched: Vec<(Arc<Heartbeat>, u64)>) -> std::io::Result<Watchdog> {
        Ok(Self::start_with(watched, Vec::new())?.0)
    }

    /// As [`Watchdog::start`] for `woken`, and for `timed` the [`Deadline`]s their threads arm
    /// instead (in order): their units never wake the watchdog unless they pass the limit (DR-59).
    pub fn start_with(
        woken: Vec<(Arc<Heartbeat>, u64)>,
        timed: Vec<(Arc<Heartbeat>, u64)>,
    ) -> std::io::Result<(Watchdog, Vec<Deadline>)> {
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Wake::eventfd()?;
        for (hb, _) in &woken {
            hb.watch_with(wake.clone());
        }
        let mut watched: Vec<Watched> = woken
            .into_iter()
            .map(|(hb, limit_ns)| Watched {
                hb,
                limit_ns,
                last: None,
                first: None,
                timer: None,
                fired: false,
            })
            .collect();
        let mut deadlines = Vec::with_capacity(timed.len());
        for (hb, limit_ns) in timed {
            let fd = Arc::new(timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?);
            deadlines.push(Deadline {
                fd: fd.clone(),
                limit_ns,
                armed: false,
            });
            watched.push(Watched {
                hb,
                limit_ns,
                last: None,
                first: None,
                timer: Some(fd),
                fired: false,
            });
        }
        let records: Arc<Mutex<Vec<Overrun>>> = Arc::default();
        let wakes = Arc::new(AtomicU64::new(0));
        let (s, w, r, k) = (stop.clone(), wake.clone(), records.clone(), wakes.clone());
        let clock = lince_wire::time::test_clock::current();
        let join = std::thread::Builder::new()
            .name("watchdog".into())
            .spawn(move || {
                lince_wire::time::test_clock::install(clock);
                run(watched, s, w, r, k)
            })?;
        Ok((
            Watchdog {
                stop,
                wake,
                records,
                wakes,
                join: Some(join),
            },
            deadlines,
        ))
    }

    /// How often the watchdog has woken so far.
    pub fn wakes(&self) -> u64 {
        self.wakes.load(Ordering::Relaxed)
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

fn run(
    mut watched: Vec<Watched>,
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    records: Arc<Mutex<Vec<Overrun>>>,
    wakes: Arc<AtomicU64>,
) {
    let Some(wake_fd) = wake.fd() else {
        return;
    };
    let timers: Vec<Arc<OwnedFd>> = watched.iter().filter_map(|w| w.timer.clone()).collect();
    while !stop.load(Ordering::Acquire) {
        let next = look(&mut watched, &records, now_ns());
        wake.arm();
        let next = after_arm(&watched, next);
        if stop.load(Ordering::Acquire) {
            break;
        }
        let timeout = next.map(|t| {
            let left = t.saturating_sub(now_ns());
            Timespec {
                tv_sec: (left / NS_PER_SEC) as i64,
                tv_nsec: (left % NS_PER_SEC) as i64,
            }
        });
        let mut fds: Vec<PollFd<'_>> = Vec::with_capacity(1 + timers.len());
        fds.push(PollFd::new(&wake_fd, PollFlags::IN));
        for t in &timers {
            fds.push(PollFd::new(t.as_ref(), PollFlags::IN));
        }
        let _ = rustix::event::poll(&mut fds, timeout.as_ref());
        let fired: Vec<bool> = fds
            .iter()
            .skip(1)
            .map(|f| f.revents().contains(PollFlags::IN))
            .collect();
        drop(fds);
        wake.disarm();
        wake.drain();
        wakes.fetch_add(1, Ordering::Relaxed);
        let mut k = 0;
        for w in watched.iter_mut() {
            if let Some(t) = &w.timer {
                if fired.get(k).copied().unwrap_or(false) {
                    let mut buf = [0u8; 8];
                    let _ = rustix::io::read(t.as_ref(), &mut buf);
                    w.fired = true;
                }
                k += 1;
            }
        }
    }
}

/// A new unit may have started before we armed the wake. Include its first
/// deadline, but keep the sampling interval chosen by `look` for an overrun
/// already seen. Reusing that unit's expired deadline would poll /proc
/// continuously for the rest of a long Content turn.
fn after_arm(watched: &[Watched], mut next: Option<Ns>) -> Option<Ns> {
    for w in watched.iter().filter(|w| w.timer.is_none()) {
        if let Some((since, _, unit)) = w.hb.current()
            && !w.last.is_some_and(|(seen, _)| seen == unit)
        {
            let due = since.saturating_add(w.limit_ns).saturating_add(1);
            next = Some(next.map_or(due, |n| n.min(due)));
        }
    }
    next
}

/// One look at every heartbeat. Returns when the next look is due: a running unit's beginning
/// plus its limit, every [`LOOK_EVERY`] while one is over it; `None` while nothing needs one (a
/// thread with a deadline is not looked at again before its deadline passes).
fn look(watched: &mut [Watched], records: &Mutex<Vec<Overrun>>, now: Ns) -> Option<Ns> {
    let mut next: Option<Ns> = None;
    let mut due = |at: Ns| next = Some(next.map_or(at, |n| n.min(at)));
    for w in watched.iter_mut() {
        let Some((since, what, unit)) = w.hb.current() else {
            w.fired = false;
            continue;
        };
        let ran = now.saturating_sub(since);
        if ran <= w.limit_ns {
            if w.timer.is_none() || w.fired {
                due(since.saturating_add(w.limit_ns).saturating_add(1));
            }
            continue;
        }
        due(now + LOOK_EVERY.as_nanos() as u64);
        let used = thread_use(w.hb.tid(), now);
        let doing = thread_doing(w.hb.tid());
        let Ok(mut r) = records.lock() else {
            continue;
        };
        let i = match w.last {
            Some((u, i)) if u == unit && i < r.len() => {
                r[i].seen_ns = ran;
                r[i].long |= ran > LONG_NS;
                r[i].account(w.first, used);
                i
            }
            _ => {
                r.push(Overrun {
                    thread: w.hb.name(),
                    what: w.hb.label_name(what),
                    since,
                    seen_ns: ran,
                    limit_ns: w.limit_ns,
                    long: ran > LONG_NS,
                    cpu_ns: 0,
                    runq_ns: 0,
                    blocked_ns: 0,
                    major_faults: 0,
                    seen: Vec::new(),
                });
                w.last = Some((unit, r.len() - 1));
                w.first = used;
                r.len() - 1
            }
        };
        if let Some(d) = doing {
            r[i].saw(d);
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_threads_use_is_read_and_split_into_cpu_waiting_and_blocked() {
        let tid = rustix::thread::gettid().as_raw_nonzero().get() as u32;
        let a = thread_use(tid, now_ns()).expect("schedstat and stat of this thread");
        let c0 = crate::time::thread_cpu_ns();
        while crate::time::thread_cpu_ns() - c0 < 5_000_000 {}
        std::thread::sleep(Duration::from_millis(20));
        let mut b = thread_use(tid, 0).expect("again");
        b.at = now_ns();
        assert!(b.cpu_ns > a.cpu_ns);
        let mut o = Overrun {
            thread: "t",
            what: "w",
            since: 0,
            seen_ns: 0,
            limit_ns: 0,
            long: false,
            cpu_ns: 0,
            runq_ns: 0,
            blocked_ns: 0,
            major_faults: 0,
            seen: Vec::new(),
        };
        o.account(Some(a), Some(b));
        assert!(
            o.cpu_ns >= 4_000_000 && o.runq_ns + o.blocked_ns >= 15_000_000,
            "{o:?}"
        );
        assert_eq!(thread_use(0, 0), None);
    }

    #[test]
    fn a_sleeping_thread_is_seen_asleep_in_its_system_call_and_kinds_are_bounded() {
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            tx.send(rustix::thread::gettid().as_raw_nonzero().get() as u32)
                .expect("tid");
            let _ = done_rx.recv();
        });
        let tid = rx.recv().expect("tid");
        let mut doing = None;
        let deadline = std::time::Instant::now() + PATIENCE;
        while std::time::Instant::now() < deadline {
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
        assert_eq!(
            thread_doing(rustix::thread::gettid().as_raw_nonzero().get() as u32).as_deref(),
            Some("running")
        );

        let mut o = Overrun {
            thread: "t",
            what: "w",
            since: 0,
            seen_ns: 0,
            limit_ns: 0,
            long: false,
            cpu_ns: 0,
            runq_ns: 0,
            blocked_ns: 0,
            major_faults: 0,
            seen: Vec::new(),
        };
        for k in 0..20 {
            o.saw(format!("kind {}", k % 9));
        }
        o.saw("kind 0".into());
        assert_eq!(o.seen.len(), SEEN_KINDS);
        assert_eq!(o.seen[0], ("other".to_string(), 8), "most seen first");
        assert_eq!(o.seen[1], ("kind 0".to_string(), 4));
        assert!(o.seen.windows(2).all(|w| w[0].1 >= w[1].1));
        assert_eq!(
            o.seen.iter().map(|e| e.1).sum::<u32>(),
            21,
            "every look counted"
        );
        assert!(o.seen.iter().any(|(k, _)| k == "other"));
    }

    #[test]
    fn rearming_keeps_the_overrun_interval_but_catches_a_new_unit_before_sleep() {
        let hb = Heartbeat::new("content");
        let work = hb.label("publish");
        let mut watched = [Watched {
            hb: hb.clone(),
            limit_ns: 100,
            last: None,
            first: None,
            timer: None,
            fired: false,
        }];
        let records = Mutex::new(Vec::new());
        let asleep = look(&mut watched, &records, 1000);
        hb.begin(work, 1200);
        assert_eq!(after_arm(&watched, asleep), Some(1301));
        let again = look(&mut watched, &records, 1500);
        assert_eq!(after_arm(&watched, again), Some(1500 + LOOK_EVERY.as_nanos() as u64));
        hb.end();
        hb.begin(work, 1600);
        assert_eq!(after_arm(&watched, again), Some(1701));
        hb.end();
        assert_eq!(after_arm(&watched, None), None);
    }

    #[test]
    fn a_unit_over_its_limit_is_recorded_once_with_its_name_and_grows_while_it_runs() {
        let hb = Heartbeat::new("stage");
        let compose = hb.label("compose");
        let mut watched = vec![Watched {
            hb: hb.clone(),
            limit_ns: STAGE_LIMIT_NS,
            last: None,
            first: None,
            timer: None,
            fired: false,
        }];
        let records = Mutex::new(Vec::new());
        assert_eq!(look(&mut watched, &records, 1_000), None, "nothing running");
        hb.begin(compose, 1_000);
        assert_eq!(
            look(&mut watched, &records, 1_000 + 3_000_000),
            Some(1_000 + STAGE_LIMIT_NS + 1),
            "running, under the limit: a look when it passes it"
        );
        assert!(records.lock().unwrap().is_empty());
        look(&mut watched, &records, 1_000 + 5_000_000);
        look(&mut watched, &records, 1_000 + 60_000_000);
        let r = records.lock().unwrap().clone();
        assert_eq!(r.len(), 1, "one record per unit");
        assert_eq!(
            (r[0].thread, r[0].what, r[0].seen_ns, r[0].long),
            ("stage", "compose", 60_000_000, true)
        );
        hb.end();
        hb.begin(compose, 100_000_000);
        look(&mut watched, &records, 100_000_000 + 4_500_000);
        assert_eq!(records.lock().unwrap().len(), 2);
    }

    /// The ceiling of a wait on a condition: tests run at idle priority beside builds, where a
    /// thread can wait long for a CPU; a passing run never waits for it.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// Keeps the unit `hb` runs going until the watchdog has recorded it, however late a loaded
    /// machine lets the watchdog look (a unit that ended before its look is not recorded).
    fn until_recorded(dog: &Watchdog) {
        let deadline = std::time::Instant::now() + PATIENCE;
        while dog.records().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the unit was recorded"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn units_of_a_thread_with_a_deadline_that_end_in_time_never_wake_the_watchdog() {
        let (quick, hb) = (Heartbeat::new("quick"), Heartbeat::new("stage"));
        let (step, compose) = (quick.label("step"), hb.label("compose"));
        let (dog, mut deadlines) = Watchdog::start_with(
            Vec::new(),
            vec![
                (quick.clone(), 60 * NS_PER_SEC),
                (hb.clone(), STAGE_LIMIT_NS),
            ],
        )
        .expect("watchdog");
        let mut d = deadlines.pop().expect("the Stage's deadline");
        let mut q = deadlines.pop().expect("the quick thread's deadline");
        let woke = dog.wakes();
        for _ in 0..50 {
            let now = now_ns();
            q.arm(now);
            quick.begin(step, now);
            while now_ns() - now < 200_000 {}
            quick.end();
            q.disarm();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(dog.wakes(), woke, "units that end in time cost it nothing");
        let now = now_ns();
        d.arm(now);
        hb.begin(compose, now);
        until_recorded(&dog);
        hb.end();
        d.disarm();
        let r = dog.stop();
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!((r[0].thread, r[0].what), ("stage", "compose"));
        assert!(r[0].seen_ns >= STAGE_LIMIT_NS);
    }

    #[test]
    fn the_thread_sleeps_while_idle_and_records_a_long_unit() {
        let hb = Heartbeat::new("content");
        let step = hb.label("step");
        let dog = Watchdog::start(vec![(hb.clone(), CONTENT_LIMIT_NS)]).expect("watchdog");
        std::thread::sleep(Duration::from_millis(30));
        assert!(dog.records().is_empty(), "idle: nothing recorded");
        hb.begin(step, now_ns());
        until_recorded(&dog);
        hb.end();
        let r = dog.stop();
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!((r[0].thread, r[0].what), ("content", "step"));
        assert!(
            r[0].seen_ns >= CONTENT_LIMIT_NS && r[0].long == (r[0].seen_ns > LONG_NS),
            "{r:?}"
        );
    }
}
