use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::limits::{Hold, Limits, MIB};

const ROOT: &str = "/sys/fs/cgroup";

pub const BASE_VARIABLE: &str = "LINCE_WORKER_CGROUP";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    dir: PathBuf,
    controllers: Vec<String>,
}

impl Base {
    pub fn at(dir: impl Into<PathBuf>) -> Result<Base, String> {
        let dir = dir.into();
        let text = fs::read_to_string(dir.join("cgroup.subtree_control"))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let controllers: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        if !controllers.iter().any(|c| c == "memory" || c == "pids") {
            return Err(format!(
                "{} hands out neither the memory nor the pids controller",
                dir.display()
            ));
        }
        Ok(Base { dir, controllers })
    }

    pub fn discover() -> Result<Base, String> {
        if let Some(dir) = std::env::var_os(BASE_VARIABLE) {
            return Base::at(PathBuf::from(dir));
        }
        let own = own_cgroup()?;
        let parent = own
            .parent()
            .filter(|p| p.starts_with(ROOT) && *p != Path::new(ROOT))
            .ok_or("this program is at the top of the cgroup tree, where no leaf can be made beside it")?;
        Base::at(parent)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn controllers(&self) -> &[String] {
        &self.controllers
    }
}

pub fn own_cgroup() -> Result<PathBuf, String> {
    let text =
        fs::read_to_string("/proc/self/cgroup").map_err(|e| format!("/proc/self/cgroup: {e}"))?;
    let path = text
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .ok_or("this process is in no cgroup v2 hierarchy")?;
    Ok(Path::new(ROOT).join(path.trim().trim_start_matches('/')))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub memory: Hold,
    pub cpu: Hold,
    pub processes: Hold,
}

impl Applied {
    pub fn missing(why: &str) -> Applied {
        Applied {
            memory: Hold::Missing(why.to_string()),
            cpu: Hold::Missing(why.to_string()),
            processes: Hold::Missing(why.to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub oom_kills: u64,
    pub process_limit_hits: u64,
    pub memory_peak: Option<u64>,
}

#[derive(Debug)]
pub struct Leaf {
    dir: PathBuf,
}

impl Leaf {
    pub fn create(base: &Base, name: &str, limits: &Limits) -> io::Result<(Leaf, Applied)> {
        let dir = base.dir.join(name);
        fs::create_dir(&dir)?;
        let leaf = Leaf { dir };
        let memory = match leaf.write("memory.max", &limits.memory.to_string()) {
            Ok(()) => {
                let swap = leaf.write("memory.swap.max", "0").is_ok();
                let _ = leaf.write("memory.oom.group", "1");
                Hold::Kernel(format!(
                    "cgroup v2 memory.max {} MiB{}",
                    limits.memory / MIB,
                    if swap { ", no swap" } else { "" }
                ))
            }
            Err(e) => Hold::Missing(format!("memory.max: {e}")),
        };
        let quota = u64::from(limits.cores) * 100_000;
        let cpu = match leaf.write("cpu.max", &format!("{quota} 100000")) {
            Ok(()) => {
                let _ = leaf.write("cpu.weight", "50");
                Hold::Kernel(format!("cgroup v2 cpu.max {} core(s)", limits.cores))
            }
            Err(e) => Hold::Missing(format!("cpu.max: {e}")),
        };
        let processes = match leaf.write("pids.max", &limits.processes.to_string()) {
            Ok(()) => Hold::Kernel(format!("cgroup v2 pids.max {}", limits.processes)),
            Err(e) => Hold::Missing(format!("pids.max: {e}")),
        };
        Ok((
            leaf,
            Applied {
                memory,
                cpu,
                processes,
            },
        ))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn write(&self, file: &str, value: &str) -> io::Result<()> {
        fs::write(self.dir.join(file), value)
    }

    fn read(&self, file: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(file)).ok()
    }

    pub fn adopt(&self, pid: u32) -> io::Result<()> {
        self.write("cgroup.procs", &pid.to_string())
    }

    pub fn holds(&self, pid: u32) -> bool {
        self.read("cgroup.procs")
            .is_some_and(|text| text.lines().any(|l| l.trim() == pid.to_string()))
    }

    pub fn counters(&self) -> Counters {
        let memory = self.read("memory.events").unwrap_or_default();
        let pids = self.read("pids.events").unwrap_or_default();
        Counters {
            oom_kills: keyed(&memory, "oom_kill").max(keyed(&memory, "oom_group_kill")),
            process_limit_hits: keyed(&pids, "max"),
            memory_peak: self.read("memory.peak").and_then(|t| t.trim().parse().ok()),
        }
    }

    pub fn populated(&self) -> bool {
        self.read("cgroup.events")
            .is_some_and(|text| keyed(&text, "populated") > 0)
    }

    pub fn kill(&self) -> io::Result<()> {
        if self.write("cgroup.kill", "1").is_ok() {
            return Ok(());
        }
        let text = self.read("cgroup.procs").unwrap_or_default();
        for pid in text.lines().filter_map(|l| l.trim().parse::<i32>().ok()) {
            if let Some(pid) = rustix::process::Pid::from_raw(pid) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
        Ok(())
    }

    pub fn remove(self, within: Duration) -> io::Result<()> {
        let until = Instant::now() + within;
        while self.populated() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        fs::remove_dir(&self.dir)
    }
}

fn keyed(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|line| {
            line.strip_prefix(key)?
                .strip_prefix(' ')?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_read_by_key() {
        let memory = "low 0\nhigh 0\nmax 12\noom 1\noom_kill 1\noom_group_kill 1\n";
        assert_eq!(keyed(memory, "oom_kill"), 1);
        assert_eq!(keyed(memory, "max"), 12);
        let pids = "max 7\nmax.imposed 0\n";
        assert_eq!(keyed(pids, "max"), 7);
        assert_eq!(keyed("populated 0\nfrozen 0\n", "populated"), 0);
        assert_eq!(keyed("", "populated"), 0);
    }

    #[test]
    fn a_base_needs_a_controller_to_hand_out() {
        let dir = tempfile::tempdir().expect("dir");
        fs::write(dir.path().join("cgroup.subtree_control"), "cpu io\n").expect("written");
        assert!(Base::at(dir.path()).is_err());
        fs::write(
            dir.path().join("cgroup.subtree_control"),
            "cpu memory pids\n",
        )
        .expect("written");
        let base = Base::at(dir.path()).expect("a base");
        assert_eq!(base.controllers(), ["cpu", "memory", "pids"]);
    }
}
