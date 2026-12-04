//! Thread priorities (`05n` §7): the Stage real-time if the system grants it, otherwise raised;
//! Content raised; Dynamics, the workers, the journal and the backend normal; background work
//! lowest. Raising needs a grant (`CAP_SYS_NICE`, a nice limit, or RealtimeKit). Without one,
//! the design's fallback keeps the frontend ahead the other way: the backend's threads are
//! lowered instead. A thread starts with its creator's nice value, so the backend is opened on
//! a lowered thread and everything it starts is lowered with it (P-28). The classes are counted
//! from the nice value the process started with (an agent's session starts it at 5, the owner's
//! desktop at 0).
//!
//! A raised thread is also marked `SCHED_RESET_ON_FORK` (P-67): the threads and processes it starts
//! begin at nice 0 instead of its own value, so the Stage's workers (upload, images, imports,
//! splats, pipelines, world-effects, capture) stay normal as `05n` §7 ranks them, below Content.
//! Programs also start at the base through `launch::at_base`, which is exact whatever the base.

#[cfg(feature = "measure")]
use std::collections::BTreeMap;

use rustix::process::{Pid, setpriority_process};

/// What a thread is for, as `05n` §7 ranks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Every frame and every input passes through it.
    Stage,
    /// Content: it answers input.
    Raised,
    /// Dynamics, the workers, the journal, the AccessKit thread, the program.
    Normal,
    /// The backend, when the frontend could not be raised.
    Lowered,
}

impl Class {
    /// Its nice value counted from the process's own.
    fn offset(self) -> i32 {
        match self {
            Class::Stage => -10,
            Class::Raised => -5,
            Class::Normal => 0,
            Class::Lowered => 10,
        }
    }
}

/// How this process ranks its threads, decided once at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The frontend can be raised (the system grants it).
    pub raised: bool,
    /// The nice value the process started with.
    pub base: i32,
}

impl Plan {
    /// Finds out whether raising is granted: the calling thread asks for the Stage's nice value
    /// and goes back to its own.
    pub fn probe() -> Plan {
        let base = threads()
            .into_iter()
            .find(|(tid, ..)| *tid == rustix::thread::gettid().as_raw_nonzero().get())
            .map_or(0, |(_, _, nice)| nice);
        let plan = Plan {
            raised: false,
            base,
        };
        let raised = setpriority_process(None, plan.nice_of(Class::Stage)).is_ok();
        if raised {
            let _ = setpriority_process(None, base);
        }
        Plan { raised, base }
    }

    /// The nice value of a class, counted from the process's own.
    fn nice_of(self, class: Class) -> i32 {
        (self.base + class.offset()).clamp(-20, 19)
    }

    /// The nice value a thread of the given kind takes under this plan.
    pub fn nice(self, wanted: Class) -> i32 {
        self.nice_of(self.class(wanted))
    }

    /// The class a thread of the given kind takes under this plan: raised as the design ranks it
    /// when raising is granted; otherwise the frontend stays normal and the backend is lowered.
    pub fn class(self, wanted: Class) -> Class {
        match (self.raised, wanted) {
            (true, Class::Lowered) => Class::Normal,
            (false, Class::Stage | Class::Raised) => Class::Normal,
            (_, c) => c,
        }
    }

    /// Gives the calling thread the class `wanted` maps to; the nice value it has, or why not. A
    /// raised thread is marked so what it starts does not inherit its raise (see the module).
    pub fn apply(self, wanted: Class) -> Result<i32, String> {
        let nice = self.nice(wanted);
        setpriority_process(None, nice).map_err(|e| format!("nice {nice}: {e}"))?;
        if nice < self.base {
            let _ = reset_on_fork();
        }
        Ok(nice)
    }

    /// Gives every thread of this process named `name` the class `wanted` maps to (a thread a
    /// library started, which runs no code of ours first); how many.
    pub fn apply_named(self, name: &str, wanted: Class) -> usize {
        let nice = self.nice(wanted);
        threads()
            .into_iter()
            .filter(|(_, n, _)| n == name)
            .filter(|(tid, ..)| {
                Pid::from_raw(*tid).is_some_and(|p| setpriority_process(Some(p), nice).is_ok())
            })
            .count()
    }
}

/// Marks the calling thread `SCHED_RESET_ON_FORK`: a thread or process it starts begins at nice 0
/// when its own nice value is below 0 (and, were it real-time, at `SCHED_OTHER`). Its own policy
/// stays `SCHED_OTHER` and its nice value its own. Needs no grant.
#[allow(
    unsafe_code,
    reason = "sched_setscheduler, an FFI call rustix does not wrap (07 §3: FFI)"
)]
pub fn reset_on_fork() -> std::io::Result<()> {
    let param = libc::sched_param { sched_priority: 0 };
    // SAFETY: `param` is a valid `sched_param` that outlives the call; pid 0 names the calling
    // thread; `SCHED_OTHER` at priority 0 is the policy the thread has, the kernel keeps its nice
    // value, and the flag only marks what the thread starts later.
    match unsafe {
        libc::sched_setscheduler(0, libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK, &param)
    } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Whether the calling thread is marked `SCHED_RESET_ON_FORK` (a new thread never is).
#[cfg(test)]
#[allow(
    unsafe_code,
    reason = "sched_getscheduler, an FFI call rustix does not wrap (07 §3: FFI)"
)]
pub fn resets_on_fork() -> bool {
    // SAFETY: a plain query of the calling thread (pid 0); no memory is passed.
    let policy = unsafe { libc::sched_getscheduler(0) };
    policy >= 0 && policy & libc::SCHED_RESET_ON_FORK != 0
}

/// Every thread of this process: id, name, nice value.
pub fn threads() -> Vec<(i32, String, i32)> {
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in dir.flatten() {
        let Some(tid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<i32>().ok())
        else {
            continue;
        };
        let stat = std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
        let name = stat
            .find('(')
            .zip(stat.rfind(')'))
            .map_or_else(String::new, |(a, b)| stat[a + 1..b].to_string());
        let nice = stat
            .rfind(')')
            .and_then(|b| stat[b + 1..].split_whitespace().nth(16))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        out.push((tid, name, nice));
    }
    out.sort_unstable();
    out
}

/// The run's record: how many threads at each nice value, by name.
#[cfg(feature = "measure")]
pub fn record() -> serde_json::Value {
    let mut by: BTreeMap<String, BTreeMap<i32, usize>> = BTreeMap::new();
    for (_, name, nice) in threads() {
        *by.entry(name).or_default().entry(nice).or_default() += 1;
    }
    serde_json::to_value(
        by.into_iter()
            .map(|(n, m)| {
                (
                    n,
                    m.into_iter()
                        .map(|(k, v)| (k.to_string(), v))
                        .collect::<BTreeMap<_, _>>(),
                )
            })
            .collect::<BTreeMap<_, _>>(),
    )
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn without_a_grant_the_backend_is_lowered_and_the_frontend_stays_normal() {
        use super::{Class, Plan};
        let refused = Plan {
            raised: false,
            base: 5,
        };
        assert_eq!(refused.class(Class::Stage), Class::Normal);
        assert_eq!(refused.class(Class::Raised), Class::Normal);
        assert_eq!(refused.class(Class::Lowered), Class::Lowered);
        assert_eq!(
            (refused.nice(Class::Stage), refused.nice(Class::Lowered)),
            (5, 15)
        );
        assert_eq!(
            Plan {
                raised: false,
                base: 12
            }
            .nice(Class::Lowered),
            19
        );
        let granted = Plan {
            raised: true,
            base: 0,
        };
        assert_eq!(granted.class(Class::Stage), Class::Stage);
        assert_eq!(granted.class(Class::Raised), Class::Raised);
        assert_eq!(
            granted.class(Class::Lowered),
            Class::Normal,
            "the design keeps the backend normal"
        );
        assert_eq!(
            (
                granted.nice(Class::Stage),
                granted.nice(Class::Raised),
                granted.nice(Class::Lowered)
            ),
            (-10, -5, 0)
        );
    }

    #[test]
    fn this_threads_nice_value_is_read_back() {
        use super::{setpriority_process, threads};
        let name = "prio-test";
        let h = std::thread::Builder::new()
            .name(name.into())
            .spawn(|| {
                setpriority_process(None, 19).expect("lower");
                threads()
                    .into_iter()
                    .find(|(tid, ..)| *tid == rustix::thread::gettid().as_raw_nonzero().get())
                    .map(|(_, n, nice)| (n, nice))
            })
            .expect("spawn");
        assert_eq!(h.join().expect("join"), Some((name.to_string(), 19)));
    }

    #[test]
    fn a_marked_thread_keeps_its_nice_value_and_what_it_starts_is_not_marked() {
        use super::{reset_on_fork, resets_on_fork};
        let h = std::thread::spawn(|| {
            let before = rustix::process::getpriority_process(None).expect("nice");
            assert!(!resets_on_fork(), "a new thread is not marked");
            reset_on_fork().expect("needs no grant");
            let after = rustix::process::getpriority_process(None).expect("nice");
            let inner = std::thread::spawn(resets_on_fork)
                .join()
                .expect("a thread it starts");
            (before == after, resets_on_fork(), inner)
        });
        assert_eq!(
            h.join().expect("join"),
            (true, true, false),
            "same nice value, marked, its thread not marked"
        );
    }
}
