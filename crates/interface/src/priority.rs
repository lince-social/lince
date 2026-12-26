#[cfg(feature = "measure")]
use std::collections::BTreeMap;

#[cfg(target_os = "linux")]
use rustix::process::{Pid, setpriority_process};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Stage,
    Raised,
    Normal,
    Lowered,
}

impl Class {
    fn offset(self) -> i32 {
        match self {
            Class::Stage => -10,
            Class::Raised => -5,
            Class::Normal => 0,
            Class::Lowered => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub raised: bool,
    pub base: i32,
}

#[cfg(not(target_os = "linux"))]
impl Plan {
    pub fn probe() -> Plan {
        Plan {
            raised: false,
            base: 0,
        }
    }
    pub fn apply(self, _: Class) -> Result<i32, String> {
        Ok(0)
    }
    pub fn apply_named(self, _: &str, _: Class) -> usize {
        0
    }
}

impl Plan {
    #[cfg(target_os = "linux")]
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

    fn nice_of(self, class: Class) -> i32 {
        (self.base + class.offset()).clamp(-20, 19)
    }

    pub fn nice(self, wanted: Class) -> i32 {
        self.nice_of(self.class(wanted))
    }

    pub fn class(self, wanted: Class) -> Class {
        match (self.raised, wanted) {
            (true, Class::Lowered) => Class::Normal,
            (false, Class::Stage | Class::Raised) => Class::Normal,
            (_, c) => c,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn apply(self, wanted: Class) -> Result<i32, String> {
        let nice = self.nice(wanted);
        setpriority_process(None, nice).map_err(|e| format!("nice {nice}: {e}"))?;
        if nice < self.base {
            let _ = reset_on_fork();
        }
        Ok(nice)
    }

    #[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
