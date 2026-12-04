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
    status
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// Reads one thread.
pub fn task(tid: u32) -> Option<TaskStat> {
    let base = format!("/proc/self/task/{tid}");
    let status = std::fs::read_to_string(format!("{base}/status")).ok()?;
    let name = std::fs::read_to_string(format!("{base}/comm"))
        .ok()?
        .trim()
        .to_owned();
    let run_ns = std::fs::read_to_string(format!("{base}/schedstat"))
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0);
    Some(TaskStat {
        tid,
        name,
        voluntary_switches: field(&status, "voluntary_ctxt_switches:"),
        involuntary_switches: field(&status, "nonvoluntary_ctxt_switches:"),
        run_ns,
    })
}

/// Reads every thread of this process.
pub fn tasks() -> Vec<TaskStat> {
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut out: Vec<TaskStat> = dir
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()))
        .filter_map(task)
        .collect();
    out.sort_by_key(|t| t.tid);
    out
}

/// Resident memory of this process, from `/proc/self/status`, KiB.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct MemStat {
    /// Resident now (`VmRSS`): anonymous, file-backed and shared pages, which include the
    /// GPU's buffers this process has mapped (on an integrated GPU they are system memory).
    pub rss_kib: u64,
    /// The largest resident size so far (`VmHWM`).
    pub peak_kib: u64,
    pub anon_kib: u64,
    pub file_kib: u64,
    pub shmem_kib: u64,
}

/// Reads this process's resident memory.
pub fn memory() -> MemStat {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return MemStat::default();
    };
    let kib = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    MemStat {
        rss_kib: kib("VmRSS:"),
        peak_kib: kib("VmHWM:"),
        anon_kib: kib("RssAnon:"),
        file_kib: kib("RssFile:"),
        shmem_kib: kib("RssShmem:"),
    }
}

/// One DRM client (an open GPU device file) of this process, as the kernel accounts it in
/// `/proc/self/fdinfo` (the DRM usage stats of `drm-usage-stats.rst`). A Vulkan device holds one.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct DrmClient {
    pub id: u64,
    /// Time the render engine spent on this client's work since it was opened.
    pub render_ns: u64,
    /// Memory of the buffers this client created or imported, and the part resident now, KiB
    /// (all memory regions summed).
    pub total_kib: u64,
    pub resident_kib: u64,
    pub shared_kib: u64,
}

/// A memory size of an fdinfo line: a number and an optional unit (bytes without one).
fn fdinfo_kib(v: &str) -> u64 {
    let mut it = v.split_whitespace();
    let n: u64 = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    match it.next() {
        Some("KiB") => n,
        Some("MiB") => n.saturating_mul(1024),
        Some("GiB") => n.saturating_mul(1024 * 1024),
        _ => n / 1024,
    }
}

/// Parses one fdinfo file; `None` when it is not a DRM client's.
pub fn parse_drm_fdinfo(text: &str) -> Option<DrmClient> {
    let mut c = DrmClient::default();
    let mut is_drm = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key == "drm-client-id" {
            c.id = value.parse().ok()?;
            is_drm = true;
        } else if key == "drm-engine-render" {
            c.render_ns = value
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if key.starts_with("drm-total-") {
            c.total_kib += fdinfo_kib(value);
        } else if key.starts_with("drm-resident-") {
            c.resident_kib += fdinfo_kib(value);
        } else if key.starts_with("drm-shared-") {
            c.shared_kib += fdinfo_kib(value);
        }
    }
    is_drm.then_some(c)
}

/// Every DRM client of this process, once each (a client's file may be open under several
/// descriptors).
pub fn drm_clients() -> Vec<DrmClient> {
    let Ok(dir) = std::fs::read_dir("/proc/self/fdinfo") else {
        return Vec::new();
    };
    let mut out: Vec<DrmClient> = Vec::new();
    for e in dir.filter_map(|e| e.ok()) {
        let Ok(text) = std::fs::read_to_string(e.path()) else {
            continue;
        };
        if let Some(c) = parse_drm_fdinfo(&text)
            && !out.iter().any(|o| o.id == c.id)
        {
            out.push(c);
        }
    }
    out.sort_by_key(|c| c.id);
    out
}

/// Resident memory by what is mapped (`/proc/self/smaps`), KiB per group: the program, the Vulkan
/// driver and layers, LLVM, the rest of Mesa and the loader, libc, other libraries, fonts, the
/// heap and anonymous mappings (the allocator's arenas and large blocks), thread stacks
/// (render's memory audit, DR-66).
pub fn resident_by_group() -> Vec<(&'static str, u64)> {
    let Ok(text) = std::fs::read_to_string("/proc/self/smaps") else {
        return Vec::new();
    };
    let exe = std::fs::read_link("/proc/self/exe").ok();
    parse_smaps_groups(&text, exe.as_deref().and_then(|p| p.to_str()))
}

/// The group of one mapping by its path (empty for an anonymous mapping).
fn mapping_group(path: &str, exe: Option<&str>) -> &'static str {
    if path.is_empty() || path.starts_with("[anon:") {
        return "anonymous";
    }
    if path == "[heap]" {
        return "heap";
    }
    if path.starts_with("[stack") {
        return "stacks";
    }
    if path.starts_with('[') {
        return "kernel";
    }
    if path.starts_with("/dev/dri") {
        return "gpu mappings";
    }
    if path.starts_with("/memfd:") || path.starts_with("/dev/shm") {
        return "memfd and shm";
    }
    if exe == Some(path) {
        return "binary";
    }
    let base = path.rsplit('/').next().unwrap_or(path);
    if base.starts_with("libvulkan_") || base.starts_with("libVkLayer") {
        "vulkan driver and layers"
    } else if base.starts_with("libLLVM") || base.starts_with("libclang") {
        "llvm"
    } else if [
        "libgallium",
        "libdrm",
        "libvulkan.so",
        "libwayland",
        "libxkbcommon",
        "libexpat",
        "libz.so",
        "libzstd",
        "libelf",
        "libxcb",
        "libX11",
        "libsensors",
    ]
    .iter()
    .any(|p| base.starts_with(p))
    {
        "mesa, loader, wayland and their libraries"
    } else if ["libc.so", "libm.so", "libstdc++", "libgcc_s", "ld-linux"]
        .iter()
        .any(|p| base.starts_with(p))
    {
        "libc and runtime"
    } else if [".ttf", ".otf", ".ttc"].iter().any(|e| base.ends_with(e)) {
        "fonts"
    } else if base.contains(".so") {
        "other shared libraries"
    } else {
        "other files"
    }
}

/// Sums `Rss` of every mapping of an smaps text by group, largest first.
pub fn parse_smaps_groups(text: &str, exe: Option<&str>) -> Vec<(&'static str, u64)> {
    let mut groups: Vec<(&'static str, u64)> = Vec::new();
    let mut current = "anonymous";
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else {
            continue;
        };
        if let Some(kib) = first.strip_prefix("Rss:").map(|_| {
            fields
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        }) {
            match groups.iter_mut().find(|(g, _)| *g == current) {
                Some((_, v)) => *v += kib,
                None => groups.push((current, kib)),
            }
        } else if first.contains('-') && first.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            let path = line
                .split_whitespace()
                .skip(5)
                .collect::<Vec<_>>()
                .join(" ");
            current = mapping_group(&path, exe);
        }
    }
    groups.sort_by_key(|(_, v)| std::cmp::Reverse(*v));
    groups
}

/// The GPU's whole-device counters: milliseconds spent in its deepest idle state (RC6) since boot
/// and its clock now (MHz), from the first DRM card that reports them. `None` without them.
pub fn gpu_idle_ms_and_mhz() -> Option<(u64, u32)> {
    let dir = std::fs::read_dir("/sys/class/drm").ok()?;
    let mut cards: Vec<std::path::PathBuf> = dir
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("card") && !n.contains('-'))
        })
        .collect();
    cards.sort();
    for card in cards {
        let rc6 = std::fs::read_to_string(card.join("gt/gt0/rc6_residency_ms"))
            .or_else(|_| std::fs::read_to_string(card.join("power/rc6_residency_ms")));
        if let Ok(rc6) = rc6
            && let Ok(ms) = rc6.trim().parse::<u64>()
        {
            let mhz = std::fs::read_to_string(card.join("gt_act_freq_mhz"))
                .ok()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            return Some((ms, mhz));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_process() {
        let all = tasks();
        assert!(!all.is_empty());
        assert!(all.iter().all(|t| t.tid != 0 && !t.name.is_empty()));
        let m = memory();
        assert!(m.rss_kib > 0 && m.peak_kib >= m.rss_kib);
    }

    #[test]
    fn parses_a_drm_client() {
        let text = "pos:\t0\nflags:\t02100002\ndrm-driver:\ti915\ndrm-client-id:\t4868\ndrm-total-system0:\t347016 KiB\ndrm-shared-system0:\t16 MiB\n\
                    drm-resident-system0:\t268588 KiB\ndrm-total-stolen-system0:\t0\ndrm-engine-render:\t257996549564 ns\ndrm-engine-copy:\t0 ns\n";
        let c = parse_drm_fdinfo(text).expect("a DRM client");
        assert_eq!(c.id, 4868);
        assert_eq!(c.render_ns, 257_996_549_564);
        assert_eq!(c.total_kib, 347_016);
        assert_eq!(c.resident_kib, 268_588);
        assert_eq!(c.shared_kib, 16 * 1024);
        assert!(
            parse_drm_fdinfo("pos:\t0\nflags:\t0\n").is_none(),
            "not a DRM file"
        );
        assert_eq!(fdinfo_kib("2048"), 2, "no unit: bytes");
    }

    #[test]
    fn groups_resident_memory_by_mapping() {
        let text = "55d0c0000000-55d0c0100000 r-xp 00000000 00:1f 123 /bin/stage-proof\nSize: 1024 kB\nRss: 800 kB\n\
                    7f00-7f10 rw-p 00000000 00:00 0 \nRss: 300 kB\n\
                    7f20-7f30 r-xp 00000000 00:1f 9 /nix/store/x-mesa/lib/libvulkan_intel.so\nRss: 400 kB\n\
                    7f40-7f50 r--p 00000000 00:1f 9 /nix/store/y-llvm/lib/libLLVM.so.21.1\nRss: 900 kB\n\
                    7f60-7f70 rw-p 00000000 00:00 0 [heap]\nRss: 50 kB\n\
                    7f80-7f90 rw-p 00000000 00:00 0 [stack]\nRss: 8 kB\n\
                    7fa0-7fb0 rw-p 00000000 00:00 0 \nRss: 200 kB\n";
        let g = parse_smaps_groups(text, Some("/bin/stage-proof"));
        let get = |name: &str| g.iter().find(|(n, _)| *n == name).map_or(0, |(_, v)| *v);
        assert_eq!(get("llvm"), 900);
        assert_eq!(get("binary"), 800);
        assert_eq!(get("anonymous"), 500, "both anonymous mappings");
        assert_eq!(get("vulkan driver and layers"), 400);
        assert_eq!(get("heap"), 50);
        assert_eq!(get("stacks"), 8);
        assert_eq!(g[0].0, "llvm", "largest first");
        let h = crate::gpu::ledger::heap();
        assert!(h.in_use_kib > 0);
    }
}
