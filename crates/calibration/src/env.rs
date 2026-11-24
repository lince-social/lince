//! Environment record taken with every result set: load, governor, power source, CPU and GPU clocks,
//! throttling flags and temperatures. Everything is read from /proc and /sys; nothing needs privileges.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

fn read(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_u64(path: impl AsRef<Path>) -> Option<u64> {
    read(path).and_then(|s| s.parse().ok())
}

/// Count processes whose command name (as `pgrep -x` sees it) is exactly `name`, excluding ourselves and our
/// own ancestors and descendants are not relevant here: this program never spawns cargo or rustc.
pub fn count_processes_named(name: &str) -> usize {
    let mut n = 0;
    if let Ok(dir) = fs::read_dir("/proc") {
        for e in dir.flatten() {
            let fname = e.file_name();
            let Some(pid) = fname.to_str().filter(|s| s.bytes().all(|b| b.is_ascii_digit())) else { continue };
            if let Some(comm) = read(format!("/proc/{pid}/comm")) {
                if comm == name {
                    n += 1;
                }
            }
        }
    }
    n
}

pub fn loadavg() -> (f64, f64, f64, String) {
    let s = read("/proc/loadavg").unwrap_or_default();
    let mut it = s.split_whitespace();
    let a = it.next().and_then(|v| v.parse().ok()).unwrap_or(f64::NAN);
    let b = it.next().and_then(|v| v.parse().ok()).unwrap_or(f64::NAN);
    let c = it.next().and_then(|v| v.parse().ok()).unwrap_or(f64::NAN);
    let running = it.next().unwrap_or("").to_string();
    (a, b, c, running)
}

/// The i915 sysfs directory of the first DRM card that exposes GT frequency files.
pub fn drm_card_dir() -> Option<PathBuf> {
    let dir = fs::read_dir("/sys/class/drm").ok()?;
    let mut cards: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("card") && !n.contains('-'))
                .unwrap_or(false)
        })
        .collect();
    cards.sort();
    cards.into_iter().find(|p| p.join("gt_act_freq_mhz").exists())
}

/// Reads the GPU's actual clock while it is busy. Kept open so one read costs a single `pread`.
pub struct GtFreq {
    act: Option<fs::File>,
}

impl GtFreq {
    pub fn open() -> Self {
        let act = drm_card_dir().and_then(|d| fs::File::open(d.join("gt_act_freq_mhz")).ok());
        Self { act }
    }

    pub fn available(&self) -> bool {
        self.act.is_some()
    }

    /// Actual GT frequency in MHz; 0 when the GPU is in RC6 or the file is not available.
    pub fn act_mhz(&self) -> u32 {
        use std::os::unix::fs::FileExt;
        let Some(f) = &self.act else { return 0 };
        let mut buf = [0u8; 16];
        match f.read_at(&mut buf, 0) {
            Ok(n) => std::str::from_utf8(&buf[..n]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
            Err(_) => 0,
        }
    }
}

fn gt_record() -> Value {
    let Some(card) = drm_card_dir() else { return json!({ "available": false }) };
    let gt0 = card.join("gt/gt0");
    let mut throttle = serde_json::Map::new();
    for name in [
        "throttle_reason_status",
        "throttle_reason_pl1",
        "throttle_reason_pl2",
        "throttle_reason_pl4",
        "throttle_reason_thermal",
        "throttle_reason_prochot",
        "throttle_reason_ratl",
        "throttle_reason_vr_thermalert",
        "throttle_reason_vr_tdc",
    ] {
        if let Some(v) = read_u64(gt0.join(name)) {
            throttle.insert(name.trim_start_matches("throttle_reason_").to_string(), json!(v));
        }
    }
    json!({
        "available": true,
        "card": card.file_name().and_then(|n| n.to_str()),
        "cur_freq_mhz": read_u64(card.join("gt_cur_freq_mhz")),
        "act_freq_mhz": read_u64(card.join("gt_act_freq_mhz")),
        "min_freq_mhz": read_u64(card.join("gt_min_freq_mhz")),
        "max_freq_mhz": read_u64(card.join("gt_max_freq_mhz")),
        "boost_freq_mhz": read_u64(card.join("gt_boost_freq_mhz")),
        "rp0_freq_mhz": read_u64(card.join("gt_RP0_freq_mhz")),
        "rp1_freq_mhz": read_u64(card.join("gt_RP1_freq_mhz")),
        "rpn_freq_mhz": read_u64(card.join("gt_RPn_freq_mhz")),
        "punit_req_freq_mhz": read_u64(gt0.join("punit_req_freq_mhz")),
        "rc6_residency_ms": read_u64(gt0.join("rc6_residency_ms")),
        "rps_up_threshold_pct": read_u64(gt0.join("rps_up_threshold_pct")),
        "rps_down_threshold_pct": read_u64(gt0.join("rps_down_threshold_pct")),
        "throttle": Value::Object(throttle),
    })
}

fn cpu_record() -> Value {
    let mut governors = std::collections::BTreeSet::new();
    let mut epp = std::collections::BTreeSet::new();
    let mut cur_khz = Vec::new();
    let mut max_khz = 0u64;
    for cpu in 0..256 {
        let base = format!("/sys/devices/system/cpu/cpu{cpu}/cpufreq");
        if !Path::new(&base).exists() {
            if cpu > 0 {
                break;
            }
            continue;
        }
        if let Some(g) = read(format!("{base}/scaling_governor")) {
            governors.insert(g);
        }
        if let Some(e) = read(format!("{base}/energy_performance_preference")) {
            epp.insert(e);
        }
        if let Some(f) = read_u64(format!("{base}/scaling_cur_freq")) {
            cur_khz.push(f);
        }
        if let Some(f) = read_u64(format!("{base}/cpuinfo_max_freq")) {
            max_khz = max_khz.max(f);
        }
    }
    let model = read("/proc/cpuinfo")
        .and_then(|s| s.lines().find(|l| l.starts_with("model name")).map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string()));
    json!({
        "model": model,
        "logical_cpus": cur_khz.len(),
        "governor": governors.into_iter().collect::<Vec<_>>(),
        "energy_performance_preference": epp.into_iter().collect::<Vec<_>>(),
        "scaling_cur_freq_khz": cur_khz,
        "cpuinfo_max_freq_khz": max_khz,
        "intel_pstate_status": read("/sys/devices/system/cpu/intel_pstate/status"),
        "intel_pstate_no_turbo": read_u64("/sys/devices/system/cpu/intel_pstate/no_turbo"),
    })
}

fn power_record() -> Value {
    let mut supplies = Vec::new();
    if let Ok(dir) = fs::read_dir("/sys/class/power_supply") {
        for e in dir.flatten() {
            let p = e.path();
            supplies.push(json!({
                "name": e.file_name().to_string_lossy(),
                "type": read(p.join("type")),
                "online": read_u64(p.join("online")),
                "status": read(p.join("status")),
                "capacity_pct": read_u64(p.join("capacity")),
            }));
        }
    }
    let ac_online = supplies
        .iter()
        .filter(|s| s["type"] == "Mains" || s["type"] == "USB")
        .any(|s| s["online"] == 1);
    // RAPL energy counters are usually readable by root only; record them when they are readable.
    let mut rapl = Vec::new();
    if let Ok(dir) = fs::read_dir("/sys/class/powercap") {
        for e in dir.flatten() {
            let p = e.path();
            if let (Some(name), Some(uj)) = (read(p.join("name")), read_u64(p.join("energy_uj"))) {
                rapl.push(json!({ "zone": e.file_name().to_string_lossy(), "name": name, "energy_uj": uj }));
            }
        }
    }
    // The package power limits are world-readable even when the energy counters are not.
    let mut limits = Vec::new();
    for c in 0..4 {
        let base = format!("/sys/class/powercap/intel-rapl:0/constraint_{c}");
        if let Some(name) = read(format!("{base}_name")) {
            limits.push(json!({
                "name": name,
                "power_limit_w": read_u64(format!("{base}_power_limit_uw")).map(|v| v as f64 / 1e6),
                "time_window_s": read_u64(format!("{base}_time_window_us")).map(|v| v as f64 / 1e6),
            }));
        }
    }
    json!({ "ac_online": ac_online, "supplies": supplies, "rapl_energy_counters": rapl,
            "rapl_energy_readable": !rapl.is_empty(), "package_power_limits": limits,
            "platform_profile": read("/sys/firmware/acpi/platform_profile") })
}

fn thermal_record() -> Value {
    let mut zones = Vec::new();
    if let Ok(dir) = fs::read_dir("/sys/class/thermal") {
        let mut paths: Vec<PathBuf> = dir.flatten().map(|e| e.path()).filter(|p| p.join("temp").exists()).collect();
        paths.sort();
        for p in paths {
            zones.push(json!({
                "zone": p.file_name().and_then(|n| n.to_str()),
                "type": read(p.join("type")),
                "temp_c": read_u64(p.join("temp")).map(|v| v as f64 / 1000.0),
            }));
        }
    }
    Value::Array(zones)
}

/// CPU time (user + system, clock ticks) of every process, by pid, with its command name.
fn process_ticks() -> std::collections::HashMap<u32, (String, u64)> {
    let mut out = std::collections::HashMap::new();
    let Ok(dir) = fs::read_dir("/proc") else { return out };
    for e in dir.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let Some(stat) = read(format!("/proc/{pid}/stat")) else { continue };
        // "pid (comm) state ppid ... utime stime ...": the command may contain spaces and parentheses.
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else { continue };
        let comm = stat[open + 1..close].to_string();
        let rest: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        if rest.len() > 12 {
            let ticks = rest[11].parse::<u64>().unwrap_or(0) + rest[12].parse::<u64>().unwrap_or(0);
            out.insert(pid, (comm, ticks));
        }
    }
    out
}

/// What else is running: the commands that used the most CPU over `interval_ms` (percent of one hardware
/// thread, summed over the processes of the same name), and the share of that interval the GPU spent idle.
pub fn ambient(interval_ms: u64) -> Value {
    let rc6_path = drm_card_dir().map(|d| d.join("gt/gt0/rc6_residency_ms"));
    let before = process_ticks();
    let rc6_a = rc6_path.as_ref().and_then(read_u64);
    let t0 = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(interval_ms));
    let after = process_ticks();
    let rc6_b = rc6_path.as_ref().and_then(read_u64);
    let secs = t0.elapsed().as_secs_f64();
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let me = std::process::id();
    let mut by_name: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    let mut total = 0.0;
    for (pid, (comm, ticks)) in &after {
        if *pid == me {
            continue;
        }
        let prev = before.get(pid).map(|p| p.1).unwrap_or(*ticks);
        let pct = ticks.saturating_sub(prev) as f64 / hz / secs * 100.0;
        if pct > 0.0 {
            *by_name.entry(comm.clone()).or_default() += pct;
            total += pct;
        }
    }
    let mut top: Vec<(String, f64)> = by_name.into_iter().collect();
    top.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    top.truncate(8);
    let rc6 = match (rc6_a, rc6_b) {
        (Some(a), Some(b)) => Some((b.saturating_sub(a) as f64 / (secs * 1e3)).min(1.0)),
        _ => None,
    };
    json!({
        "interval_s": secs,
        "other_processes_cpu_pct_total": total,
        "top_cpu": top.iter().map(|(n, p)| json!({ "command": n, "cpu_pct": p })).collect::<Vec<_>>(),
        "gpu_rc6_fraction": rc6,
        "gpu_busy_or_waking_fraction": rc6.map(|r| 1.0 - r),
    })
}

/// Snapshot taken before and after each result set. Takes about one second (the ambient sample).
pub fn snapshot() -> Value {
    let ambient = ambient(1000);
    let (l1, l5, l15, running) = loadavg();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    json!({
        "unix_time": now,
        "loadavg_1": l1, "loadavg_5": l5, "loadavg_15": l15, "runnable_over_total": running,
        "cargo_processes": count_processes_named("cargo"),
        "rustc_processes": count_processes_named("rustc"),
        "ambient": ambient,
        "cpu": cpu_record(),
        "power": power_record(),
        "gt": gt_record(),
        "thermal": thermal_record(),
    })
}

/// A short record between the repeats of a result set: how the ambient conditions drift inside a batch.
pub fn brief() -> Value {
    let (l1, _, _, running) = loadavg();
    let card = drm_card_dir();
    let pkg = fs::read_dir("/sys/class/thermal").ok().and_then(|dir| {
        dir.flatten().map(|e| e.path()).find(|p| read(p.join("type")).as_deref() == Some("x86_pkg_temp")).and_then(|p| read_u64(p.join("temp")))
    });
    let mut khz: Vec<u64> = (0..64).filter_map(|c| read_u64(format!("/sys/devices/system/cpu/cpu{c}/cpufreq/scaling_cur_freq"))).collect();
    khz.sort_unstable();
    json!({
        "loadavg_1": l1, "runnable_over_total": running,
        "cargo_processes": count_processes_named("cargo"), "rustc_processes": count_processes_named("rustc"),
        "package_temp_c": pkg.map(|v| v as f64 / 1000.0),
        "cpu_khz_median": khz.get(khz.len() / 2), "cpu_khz_max": khz.last(),
        "gt_cur_freq_mhz": card.as_ref().and_then(|c| read_u64(c.join("gt_cur_freq_mhz"))),
        "gt_throttle_status": card.as_ref().and_then(|c| read_u64(c.join("gt/gt0/throttle_reason_status"))),
    })
}

/// Static facts about the machine and the build, recorded once per run.
pub fn machine() -> Value {
    let meminfo = read("/proc/meminfo").unwrap_or_default();
    let mem_total_kb = meminfo
        .lines()
        .find(|l| l.starts_with("MemTotal"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u64>().ok());
    json!({
        "kernel": read("/proc/sys/kernel/osrelease"),
        "kernel_version": read("/proc/version"),
        "hostname_redacted": true,
        "mem_total_kb": mem_total_kb,
        "cpu": cpu_record(),
        "build": {
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "target_features": {
                "sse2": cfg!(target_feature = "sse2"),
                "avx": cfg!(target_feature = "avx"),
                "avx2": cfg!(target_feature = "avx2"),
                "fma": cfg!(target_feature = "fma"),
                "avx512f": cfg!(target_feature = "avx512f"),
            },
            "crate_version": env!("CARGO_PKG_VERSION"),
        },
    })
}
