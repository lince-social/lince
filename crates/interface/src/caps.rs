//! The capability lince-interface may be given in park mode (`05u` #37): `CAP_SYS_NICE`, granted to the
//! park session's binary (on NixOS a `security.wrappers` entry, `cap_sys_nice+ep`). The program
//! uses it at start, for the Stage's GPU queue priority (the Stage's ladder, D-83) and the
//! frontend threads' nice values (`priority`, P-28), and never passes it on: a program launched
//! from Lince must not inherit it (P-66).
//!
//! How a capability would pass on: a binary with file capabilities gets them in its permitted and
//! effective sets at exec. The NixOS wrapper also raises them into its inheritable and ambient
//! sets before it execs the real program, which then holds them through its ambient set, and so
//! would every program it starts: a program without file capabilities takes its ambient set as
//! its permitted and effective sets at exec.
//!
//! [`clear_inherited`] empties the calling thread's ambient and inheritable sets and keeps the
//! permitted and effective ones. `main` calls it right after the start-up re-exec (which needs
//! the ambient set: the restarted process holds the capability only through it), before any
//! other thread exists. Capability sets belong to each thread and a new thread copies its
//! creator's, so no later thread holds an inheritable or ambient capability, and whatever any of
//! them starts (posix_spawn or fork, then exec of a binary without file capabilities) has empty
//! sets: P' = (I ∩ F_I) ∪ (F_P ∩ bounding) ∪ A' = ∅. Without any capability it changes nothing and
//! fails silently. `tests/children.rs` shows the leak without it and none with it.
//!
//! The program keeps `CAP_SYS_NICE` in its own permitted and effective sets for its lifetime, as
//! the GNOME and KDE compositors do; it uses it only at start. [`children`] is the run record's
//! check of what the programs it started hold. This file depends on nothing else of the crate:
//! `tests/children.rs` builds it into a one-threaded process of its own.

use std::sync::OnceLock;

use rustix::thread::{
    CapabilitySet, CapabilitySets, capabilities, clear_ambient_capability_set, set_capabilities,
};

/// A thread's capability sets, as `/proc/<pid>/status` shows them (bit `n` is capability `n`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sets {
    pub inheritable: u64,
    pub permitted: u64,
    pub effective: u64,
    pub ambient: u64,
}

impl Sets {
    /// The sets in a `status` file's text (`CapInh:`, `CapPrm:`, `CapEff:`, `CapAmb:`,
    /// hexadecimal); a missing line reads as empty.
    pub fn parse(status: &str) -> Sets {
        let mut s = Sets::default();
        for line in status.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let Ok(bits) = u64::from_str_radix(value.trim(), 16) else {
                continue;
            };
            match key {
                "CapInh" => s.inheritable = bits,
                "CapPrm" => s.permitted = bits,
                "CapEff" => s.effective = bits,
                "CapAmb" => s.ambient = bits,
                _ => {}
            }
        }
        s
    }

    /// The calling thread's sets.
    pub fn of_this_thread() -> Sets {
        Sets::parse(&std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default())
    }

    /// The sets of process `pid` (its main thread).
    #[cfg(any(feature = "measure", test))]
    pub fn of_process(pid: u32) -> std::io::Result<Sets> {
        Ok(Sets::parse(&std::fs::read_to_string(format!(
            "/proc/{pid}/status"
        ))?))
    }

    /// Whether `CAP_SYS_NICE` is in the effective set: this thread may raise priorities.
    #[cfg(any(feature = "measure", test))]
    pub fn sys_nice(&self) -> bool {
        self.effective & CapabilitySet::SYS_NICE.bits() != 0
    }

    /// Whether a program started from this thread could hold a capability: something sits in
    /// the ambient set (or in the inheritable set, for a binary with inheritable file bits).
    #[cfg(any(feature = "measure", test))]
    pub fn passes_on(&self) -> bool {
        self.ambient != 0 || self.inheritable != 0
    }

    /// Holds nothing at all.
    #[cfg(any(feature = "measure", test))]
    pub fn is_empty(&self) -> bool {
        *self == Sets::default()
    }

    #[cfg(feature = "measure")]
    fn record(&self) -> serde_json::Value {
        serde_json::json!({ "permitted": format!("{:#x}", self.permitted), "effective": format!("{:#x}", self.effective), "inheritable": format!("{:#x}", self.inheritable), "ambient": format!("{:#x}", self.ambient) })
    }
}

/// What the start found and did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub before: Sets,
    pub after: Sets,
    /// The threads of the process when it ran: one, or a later thread kept what it had.
    pub threads: usize,
    /// The ambient set was cleared (a kernel without ambient sets refuses: nothing to clear).
    pub ambient_cleared: bool,
    /// The inheritable set is empty.
    pub inheritable_cleared: bool,
}

static START: OnceLock<Start> = OnceLock::new();

/// Empties the calling thread's ambient and inheritable capability sets, keeping the permitted
/// and effective ones (see the module). Call it on the main thread before any other thread
/// exists. Never fails: what it could not do is in the result (and in the run record).
pub fn clear_inherited() -> Start {
    let before = Sets::of_this_thread();
    let threads = std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count);
    let ambient_cleared = clear_ambient_capability_set().is_ok();
    let inheritable_cleared = match capabilities(None) {
        Ok(sets) if sets.inheritable.is_empty() => true,
        // capget reports the permitted and effective sets a confining LSM lets the thread use,
        // not the ones it holds: AppArmor intersects them with the profile's allowed
        // capabilities, and Ubuntu confines a process that made a user namespace in a profile
        // that allows none. Written back, that view dropped CAP_SYS_NICE from this process. The
        // status file read above shows what the thread holds; with the union nothing held is
        // dropped and nothing more is asked for (capset refuses a set larger than the held one).
        Ok(sets) => set_capabilities(
            None,
            CapabilitySets {
                effective: sets.effective | CapabilitySet::from_bits_retain(before.effective),
                permitted: sets.permitted | CapabilitySet::from_bits_retain(before.permitted),
                inheritable: CapabilitySet::empty(),
            },
        )
        .is_ok(),
        Err(_) => false,
    };
    let start = Start {
        before,
        after: Sets::of_this_thread(),
        threads,
        ambient_cleared,
        inheritable_cleared,
    };
    let _ = START.set(start);
    start
}

/// A process this one started, still running.
#[cfg(any(feature = "measure", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub pid: u32,
    pub name: String,
    pub nice: i32,
    pub sets: Sets,
}

/// The processes this one started that still run, with their nice values and capability sets:
/// none should hold a capability or a raised priority (P-66, P-67).
#[cfg(any(feature = "measure", test))]
pub fn children() -> Vec<Child> {
    let me = std::process::id();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in dir.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some((open, close)) = stat.find('(').zip(stat.rfind(')')) else {
            continue;
        };
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        if fields.get(1).and_then(|p| p.parse::<u32>().ok()) != Some(me) {
            continue;
        }
        let nice = fields.get(16).and_then(|n| n.parse().ok()).unwrap_or(0);
        out.push(Child {
            pid,
            name: stat[open + 1..close].to_string(),
            nice,
            sets: Sets::of_process(pid).unwrap_or_default(),
        });
    }
    out.sort_unstable_by_key(|c| c.pid);
    out
}

/// The run record's view: what the start found and did, and the calling thread's sets now.
#[cfg(feature = "measure")]
pub fn record() -> serde_json::Value {
    let now = Sets::of_this_thread();
    match START.get() {
        Some(s) => serde_json::json!({
            "sys_nice_at_start": s.before.sys_nice(),
            "sys_nice_now": now.sys_nice(),
            "at_start": s.before.record(),
            "after_clear": s.after.record(),
            "threads_at_clear": s.threads,
            "ambient_cleared": s.ambient_cleared,
            "inheritable_cleared": s.inheritable_cleared,
            "passed_on": now.passes_on(),
        }),
        None => {
            serde_json::json!({ "sys_nice_now": now.sys_nice(), "now": now.record(), "cleared": false })
        }
    }
}

/// The run record's view of [`children`].
#[cfg(feature = "measure")]
pub fn children_record(children: &[Child]) -> serde_json::Value {
    serde_json::json!(children.iter().map(|c| serde_json::json!({ "pid": c.pid, "name": c.name, "nice": c.nice, "capabilities": c.sets.record(), "holds_none": c.sets.is_empty() })).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_status_files_capability_lines_are_read_in_hexadecimal() {
        use super::Sets;
        let text = "Name:\tsh\nCapInh:\t0000000800000000\nCapPrm:\t0000000000800000\nCapEff:\t0000000000800000\nCapBnd:\t000001ffffffffff\nCapAmb:\t0000000000800000\nNoNewPrivs:\t0\n";
        let s = Sets::parse(text);
        assert_eq!(
            s,
            Sets {
                inheritable: 1 << 35,
                permitted: 1 << 23,
                effective: 1 << 23,
                ambient: 1 << 23
            }
        );
        assert!(s.sys_nice(), "CAP_SYS_NICE is bit 23");
        assert!(s.passes_on() && !s.is_empty());
        assert_eq!(Sets::parse(""), Sets::default());
        assert!(!Sets::default().passes_on() && Sets::default().is_empty());
    }

    #[test]
    fn this_threads_sets_and_a_childs_are_read_back() {
        use super::{Sets, children};
        assert_eq!(
            Sets::of_this_thread().permitted,
            Sets::of_process(std::process::id())
                .expect("this process's status")
                .permitted
        );
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .expect("a child");
        let found = children();
        let _ = child.kill();
        let _ = child.wait();
        let c = found
            .iter()
            .find(|c| c.pid == child.id())
            .expect("the child is listed");
        assert_eq!(c.name, "sleep");
        assert_eq!(
            c.nice,
            rustix::process::getpriority_process(None).expect("this thread's nice value"),
            "it started at this thread's nice value"
        );
    }
}
