//! Per-thread counters from the kernel: an independent check on the wake-up counters the
//! threads keep themselves.

use serde::Serialize;

/// What the kernel knows about one thread of this process.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TaskStat {
    pub tid: u32,
    pub name: String,
    /// Times the thread gave up the CPU by blocking.
    pub voluntary_switches: u64,
    /// Times the thread was preempted.
    pub involuntary_switches: u64,
    /// CPU time the thread has run, in nanoseconds.
    pub run_ns: u64,
}

fn field(status: &str, key: &str) -> u64 {
    status.lines().find_map(|l| l.strip_prefix(key)).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

/// Reads one thread.
pub fn task(tid: u32) -> Option<TaskStat> {
    let base = format!("/proc/self/task/{tid}");
    let status = std::fs::read_to_string(format!("{base}/status")).ok()?;
    let name = std::fs::read_to_string(format!("{base}/comm")).ok()?.trim().to_owned();
    let run_ns = std::fs::read_to_string(format!("{base}/schedstat")).ok().and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok())).unwrap_or(0);
    Some(TaskStat { tid, name, voluntary_switches: field(&status, "voluntary_ctxt_switches:"), involuntary_switches: field(&status, "nonvoluntary_ctxt_switches:"), run_ns })
}

/// Reads every thread of this process.
pub fn tasks() -> Vec<TaskStat> {
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut out: Vec<TaskStat> = dir.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().and_then(|n| n.parse::<u32>().ok())).filter_map(task).collect();
    out.sort_by_key(|t| t.tid);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_process() {
        let all = tasks();
        assert!(!all.is_empty());
        assert!(all.iter().all(|t| t.tid != 0 && !t.name.is_empty()));
    }
}
