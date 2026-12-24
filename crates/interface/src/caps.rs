use std::sync::OnceLock;

use rustix::thread::{
    CapabilitySet, CapabilitySets, capabilities, clear_ambient_capability_set, set_capabilities,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sets {
    pub inheritable: u64,
    pub permitted: u64,
    pub effective: u64,
    pub ambient: u64,
}

impl Sets {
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

    pub fn of_this_thread() -> Sets {
        Sets::parse(&std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default())
    }

    #[cfg(any(feature = "measure", test))]
    pub fn of_process(pid: u32) -> std::io::Result<Sets> {
        Ok(Sets::parse(&std::fs::read_to_string(format!(
            "/proc/{pid}/status"
        ))?))
    }

    #[cfg(any(feature = "measure", test))]
    pub fn sys_nice(&self) -> bool {
        self.effective & CapabilitySet::SYS_NICE.bits() != 0
    }

    #[cfg(any(feature = "measure", test))]
    pub fn passes_on(&self) -> bool {
        self.ambient != 0 || self.inheritable != 0
    }

    #[cfg(any(feature = "measure", test))]
    pub fn is_empty(&self) -> bool {
        *self == Sets::default()
    }

    #[cfg(feature = "measure")]
    fn record(&self) -> serde_json::Value {
        serde_json::json!({ "permitted": format!("{:#x}", self.permitted), "effective": format!("{:#x}", self.effective), "inheritable": format!("{:#x}", self.inheritable), "ambient": format!("{:#x}", self.ambient) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub before: Sets,
    pub after: Sets,
    pub threads: usize,
    pub ambient_cleared: bool,
    pub inheritable_cleared: bool,
}

static START: OnceLock<Start> = OnceLock::new();

pub fn clear_inherited() -> Start {
    let before = Sets::of_this_thread();
    let threads = std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count);
    let ambient_cleared = clear_ambient_capability_set().is_ok();
    let inheritable_cleared = match capabilities(None) {
        Ok(sets) if sets.inheritable.is_empty() => true,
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

#[cfg(any(feature = "measure", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub pid: u32,
    pub name: String,
    pub nice: i32,
    pub sets: Sets,
}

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
