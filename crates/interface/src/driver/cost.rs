use std::path::Path;

use serde_json::{Value, json};

const PHASE: &str = "cost";

static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub(super) fn mark(phase: &str, sim_ns: Option<u64>) -> Value {
    let heap = crate::heap_audit::interval();
    let elapsed = ORIGIN.get_or_init(std::time::Instant::now).elapsed();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |key: &str| status_kib(&status, key);
    let cpu = super::run::cpu_ms();
    let (rss, peak) = (kib("VmRSS:"), kib("VmHWM:"));
    let reset = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    json!({
        PHASE: phase,
        "cpu_ms": (cpu > 0.0).then_some(cpu),
        "elapsed_ms": elapsed.as_secs_f64() * 1e3,
        "sim_ms": sim_ns.map(|ns| ns as f64 / 1e6),
        "rss_kib": rss,
        "rust_live_bytes": heap.map(|(live, _)| live),
        "rust_peak_bytes": heap.map(|(_, peak)| peak),
        "peak_kib": peak,
        "peak_reset": reset,
    })
}

fn status_kib(status: &str, key: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Frozen {
    pub(super) cases: Vec<(String, String, [u32; 2], f32, Vec<String>)>,
    pub(super) assets: Vec<(String, String)>,
    pub(super) backend_threads: usize,
    pub(super) scratch_profile: bool,
    pub(super) cache_state: String,
    pub(super) temperature: &'static str,
}

fn memory_allowance(root: &Path, own: &Path) -> Option<String> {
    let relative = own.strip_prefix(root).ok()?;
    if relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return None;
    }
    let mut limit: Option<u64> = None;
    let mut observed = false;
    for group in relative.ancestors() {
        let value = match std::fs::read_to_string(root.join(group).join("memory.max")) {
            Ok(value) => value,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        observed = true;
        if value.trim() != "max" {
            let bytes = value.trim().parse::<u64>().ok()?;
            limit = Some(limit.map_or(bytes, |current| current.min(bytes)));
        }
    }
    observed.then(|| limit.map_or_else(|| "max".into(), |v| v.to_string()))
}

pub(super) fn worker_limits() -> Value {
    use lince_ailuros_project::jobs::{Budget, KINDS};

    let limits = KINDS.into_iter().map(|kind| {
        let budget = Budget::for_kind(kind);
        (kind.id().to_owned(), json!({
            "memory_bytes": budget.memory_bytes,
            "cores": budget.cores,
            "wall_ms": budget.wall_ms,
            "max_inputs": budget.max_inputs,
        }))
    });
    Value::Object(limits.collect())
}

pub(super) fn installation(frozen: &Frozen) -> Value {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    let cpu = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .and_then(|v| v.split_once(':'))
        .map(|(_, name)| name.trim().to_owned());
    let kernel = read("/proc/sys/kernel/osrelease").trim().to_owned();
    let trimmed = |path: &str| Some(read(path).trim().to_owned()).filter(|t| !t.is_empty());
    let os = read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_owned());
    let machine = trimmed("/sys/class/dmi/id/product_name").or_else(|| trimmed("/etc/hostname"));
    let mut gpus: Vec<String> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.starts_with("card") && !name.contains('-')
        })
        .filter_map(|e| {
            let device = e.path().join("device");
            let id = |f: &str| std::fs::read_to_string(device.join(f)).ok();
            Some(format!("{}:{}", id("vendor")?.trim(), id("device")?.trim()))
        })
        .collect();
    gpus.sort();
    gpus.dedup();
    let power = trimmed("/sys/firmware/acpi/platform_profile")
        .or_else(|| trimmed("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"));
    let cases: Vec<Value> = frozen
        .cases
        .iter()
        .map(|(name, digest, size, scale, providers)| {
            json!({
                "case": name,
                "sha256": digest,
                "display": format!("{}x{}", size[0], size[1]),
                "scale": scale,
                "providers": providers,
            })
        })
        .collect();
    let assets: serde_json::Map<String, Value> = frozen
        .assets
        .iter()
        .map(|(name, digest)| (name.clone(), json!(digest)))
        .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "measure": cfg!(feature = "measure"),
        "heap_audit": cfg!(feature = "heap-audit"),
        "test_clock": cfg!(feature = "test-clock"),
        "inputs": cases,
        "assets": assets,
        "random_seed": "none used",
        "machine": machine,
        "os": os,
        "kernel": (!kernel.is_empty()).then_some(kernel),
        "cpu": cpu,
        "gpu": (!gpus.is_empty()).then_some(gpus),
        "logical_cpus": std::thread::available_parallelism().map(|n| n.get()).ok(),
        "memory_kib": status_kib(&read("/proc/meminfo"), "MemTotal:"),
        "memory_allowance": lince_worker::cgroup::own_cgroup().ok()
            .and_then(|own| memory_allowance(Path::new("/sys/fs/cgroup"), &own)),
        "power_mode": power,
        "refresh": { "offscreen": true, "period_ns": crate::window::DRIVE_PERIOD_NS },
        "backend_threads": frozen.backend_threads,
        "worker_limits": worker_limits(),
        "jemalloc": cfg!(feature = "jemalloc"),
        "placement_test": cfg!(feature = "placement-test"),
        "cache_state": frozen.cache_state.clone(),
        "temperature": frozen.temperature,
        "background": if frozen.temperature == "mixed" {
            "256 timed Blink lamps with an observer, in the Ailuros Background Room"
        } else {
            "none"
        },
        "scratch_profile": frozen.scratch_profile,
    })
}

pub(super) const DRIVER: &std::ffi::CStr = c"lince-drive";

pub(super) fn competing_jobs() -> Vec<String> {
    jobs_in(Path::new("/proc"), std::process::id())
}

fn jobs_in(root: &Path, own: u32) -> Vec<String> {
    const JOBS: &[&str] = &[
        "cargo", "rustc", "cc1", "cc1plus", "ld", "ld.lld", "mold", "clippy-driver",
        "cargo-nextest", "rust-analyzer", "nix-build", "nix-daemon",
    ];
    let me = own.to_string();
    let mut found: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.chars().all(|c| c.is_ascii_digit()) && name != me
        })
        .filter_map(|e| {
            let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
            let name = comm.trim();
            if name.as_bytes() != DRIVER.to_bytes() && !JOBS.contains(&name) {
                return None;
            }
            if matches!(name, "nix-daemon" | "rust-analyzer")
                && std::fs::read_to_string(e.path().join("status")).is_ok_and(|status| {
                    status.lines().any(|l| l.starts_with("State:") && l.contains("(sleeping)"))
                })
            {
                return None;
            }
            Some(name.to_owned())
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

pub(super) fn phases(results: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for result in results {
        let Some(steps) = result["steps"].as_array() else {
            continue;
        };
        let mut before: Option<&Value> = None;
        for step in steps {
            let mark = &step["detail"];
            let Some(phase) = mark[PHASE].as_str() else {
                continue;
            };
            let since = |key: &str| {
                before.and_then(|b| Some(mark[key].as_f64()? - b[key].as_f64()?))
            };
            let cpu = since("cpu_ms");
            let isolated = before.is_some_and(|b| b["peak_reset"] == json!(true));
            out.push(json!({
                "case": result["case"],
                "line": step["line"],
                "phase": phase,
                "cpu_ms": cpu,
                "elapsed_ms": since("elapsed_ms"),
                "simulated": mark["sim_ms"].is_number() || before.is_some_and(|b| b["sim_ms"].is_number()),
                "sim_ms": since("sim_ms"),
                "rss_kib": mark["rss_kib"],
                "rust_live_bytes": mark["rust_live_bytes"],
                "rust_peak_bytes": if before.is_some() { mark["rust_peak_bytes"].clone() } else { Value::Null },
                "peak_kib": if isolated { mark["peak_kib"].clone() } else { Value::Null },
                "baseline": before.is_none(),
            }));
            before = Some(mark);
        }
    }
    out
}

pub(super) fn phase_gaps(phases: &[Value], audited: bool) -> Vec<String> {
    let mut open: Vec<String> = Vec::new();
    if phases.is_empty() {
        open.push("no case of this run took a cost mark".to_owned());
    }
    for (index, phase) in phases.iter().enumerate() {
        let name = phase["phase"].as_str().unwrap_or_default();
        let case = phase["case"].as_str().unwrap_or_default();
        if phase["baseline"] == true {
            if phases.get(index + 1).is_none_or(|next| {
                next["baseline"] == true || next["case"] != phase["case"]
            }) {
                open.push(format!("{case} · {name}: the initial mark has no closing mark"));
            }
            continue;
        }
        if phase["elapsed_ms"].as_f64().is_none_or(|ms| ms <= 0.) {
            open.push(format!("{case} · {name}: the elapsed clock is missing or did not advance"));
        }
        if phase["simulated"] == true && phase["sim_ms"].as_f64().is_none_or(|ms| ms < 0.) {
            open.push(format!("{case} · {name}: the simulation clock is missing or reversed"));
        }
        if phase["cpu_ms"].as_f64().is_none_or(|ms| ms < 0.) {
            open.push(format!("{case} · {name}: the CPU time could not be read"));
        }
        if phase["peak_kib"].is_null() {
            open.push(format!(
                "{case} · {name}: the peak could not be isolated from the process's lifetime peak \
                 (/proc/self/clear_refs was not writable)"
            ));
        }
        if audited
            && (phase["rust_live_bytes"].is_null() || phase["rust_peak_bytes"].is_null())
        {
            open.push(format!("{case} · {name}: the Rust heap peak or settled size is missing"));
        }
        if phase["rss_kib"].is_null() {
            open.push(format!("{case} · {name}: the resident memory could not be read"));
        }
    }
    open
}

pub(super) fn verdict(
    here: &Value,
    reference: Option<&Path>,
    phases: &[Value],
    competing: &[String],
) -> Value {
    let mut open = phase_gaps(phases, here["heap_audit"] == true);
    if here["build"] != json!("release") {
        open.push("a debug build measures the debug build, not the product".to_owned());
    }
    if here["scratch_profile"] != json!(true) {
        open.push("the run did not use an independent scratch profile".to_owned());
    }
    let wanted = match here["temperature"].as_str() {
        Some("warm" | "mixed") => "populated",
        _ => "empty",
    };
    if here["cache_state"] != json!(wanted) {
        open.push(format!(
            "a {} run starts with its application caches {wanted}, and these were {}",
            here["temperature"].as_str().unwrap_or("cold"),
            here["cache_state"]
        ));
    }
    if !competing.is_empty() {
        open.push(format!(
            "build or test jobs ran beside the measurement: {}",
            competing.join(", ")
        ));
    }
    match reference.map(|path| (path, std::fs::read_to_string(path))) {
        None => open.push(
            "no recorded reference installation was named (drive --reference FILE): these are \
             this machine's figures"
                .to_owned(),
        ),
        Some((path, Err(e))) => open.push(format!("{}: {e}", path.display())),
        Some((path, Ok(text))) => match serde_json::from_str::<Value>(&text) {
            Err(e) => open.push(format!("{}: not an installation record: {e}", path.display())),
            Ok(recorded) => {
                let differs = differences(here, &recorded);
                if !differs.is_empty() {
                    open.push(format!(
                        "this installation is not the recorded reference {}: its {} differ",
                        path.display(),
                        differs.join(", ")
                    ));
                }
            }
        },
    }
    json!({
        "state": if open.is_empty() { "measured" } else { "open" },
        "open": open,
        "installation": here,
        "reference": reference.map(|p| p.display().to_string()),
        "phases": phases,
    })
}

fn named(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "" | "unknown" | "unavailable" | "not recorded" | "n/a"
        )
    })
}

fn digest(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn complete_input(input: &Value) -> bool {
    let positive = |v: &str| v.parse::<u32>().is_ok_and(|n| n > 0);
    named(&input["case"])
        && digest(&input["sha256"])
        && input["scale"]
            .as_f64()
            .is_some_and(|s| s > 0.0 && s.is_finite())
        && input["display"]
            .as_str()
            .and_then(|v| v.split_once('x'))
            .is_some_and(|(w, h)| positive(w) && positive(h))
        && input["providers"]
            .as_array()
            .is_some_and(|p| p.iter().all(named))
}

fn differences(here: &Value, recorded: &Value) -> Vec<String> {
    let (Some(fields), Some(reference)) = (here.as_object(), recorded.as_object()) else {
        return vec!["record".to_owned()];
    };
    let mut gaps = std::collections::BTreeSet::new();
    for key in fields.keys().chain(reference.keys()) {
        if here[key].is_null() || fields.get(key) != reference.get(key) {
            gaps.insert(key.as_str());
        }
    }
    for key in [
        "version",
        "random_seed",
        "machine",
        "os",
        "kernel",
        "cpu",
        "power_mode",
        "background",
    ] {
        if !named(&here[key]) {
            gaps.insert(key);
        }
    }
    for key in [
        "measure",
        "heap_audit",
        "test_clock",
        "jemalloc",
        "placement_test",
        "scratch_profile",
        "instrumented",
    ] {
        if !here[key].is_boolean() {
            gaps.insert(key);
        }
    }
    for key in ["logical_cpus", "memory_kib", "backend_threads"] {
        if !here[key].as_u64().is_some_and(|n| n > 0) {
            gaps.insert(key);
        }
    }
    let binaries = &here["binaries"];
    let candidate = &binaries["candidate_sha256"];
    let baseline = binaries.get("baseline_sha256");
    for (key, valid) in [
        (
            "build",
            matches!(here["build"].as_str(), Some("release" | "debug")),
        ),
        (
            "host",
            matches!(here["host"].as_str(), Some("headless" | "null")),
        ),
        (
            "temperature",
            matches!(
                here["temperature"].as_str(),
                Some("cold" | "warm" | "mixed")
            ),
        ),
        (
            "cache_state",
            matches!(here["cache_state"].as_str(), Some("empty" | "populated")),
        ),
        (
            "binaries",
            digest(candidate)
                && baseline.is_some_and(|b| b.is_null() || digest(b) && b != candidate),
        ),
        (
            "inputs",
            here["inputs"]
                .as_array()
                .is_some_and(|cases| !cases.is_empty() && cases.iter().all(complete_input)),
        ),
        (
            "assets",
            here["assets"].as_object().is_some_and(|assets| {
                assets.contains_key("Divider.ailuros") && assets.values().all(digest)
            }),
        ),
        (
            "gpu",
            here["gpu"]
                .as_array()
                .is_some_and(|gpus| !gpus.is_empty() && gpus.iter().all(named)),
        ),
        (
            "memory_allowance",
            here["memory_allowance"]
                .as_str()
                .is_some_and(|v| v == "max" || v.parse::<u64>().is_ok_and(|n| n > 0)),
        ),
        (
            "refresh",
            here["refresh"]["offscreen"] == true
                && here["refresh"]["period_ns"] == crate::window::DRIVE_PERIOD_NS,
        ),
        ("worker_limits", here["worker_limits"] == worker_limits()),
    ] {
        if !valid {
            gaps.insert(key);
        }
    }
    gaps.into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_drive_blocks_an_idle_measurement_even_when_the_binary_was_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for pid in ["1", "2", "3"] {
            std::fs::create_dir_all(root.join(pid)).unwrap();
            std::fs::write(root.join(pid).join("comm"), b"lince-drive\n").unwrap();
        }
        assert_eq!(jobs_in(root, 1), ["lince-drive"]);
        std::fs::write(root.join("2/comm"), b"cargo\n").unwrap();
        std::fs::write(root.join("3/comm"), b"lince\n").unwrap();
        assert_eq!(jobs_in(root, 1), ["cargo"]);
    }

    fn step(line: u64, detail: Value) -> Value {
        json!({ "line": line, "step": "cost", "detail": detail })
    }

    fn marked(phase: &str, cpu: f64, rss: u64, peak: u64, reset: bool) -> Value {
        json!({
            PHASE: phase,
            "cpu_ms": cpu,
            "elapsed_ms": cpu * 2.,
            "rss_kib": rss,
            "peak_kib": peak,
            "peak_reset": reset,
        })
    }

    #[test]
    fn the_record_uses_the_tightest_limit_in_the_process_cgroup() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let leaf = root.join("session/task");
        std::fs::create_dir_all(&leaf).unwrap();
        assert_eq!(memory_allowance(root, &leaf), None);
        std::fs::write(leaf.join("memory.max"), "max\n").unwrap();
        assert_eq!(memory_allowance(root, &leaf).as_deref(), Some("max"));
        std::fs::write(root.join("session/memory.max"), "1024\n").unwrap();
        assert_eq!(memory_allowance(root, &leaf).as_deref(), Some("1024"));
        std::fs::write(leaf.join("memory.max"), "512\n").unwrap();
        assert_eq!(memory_allowance(root, &leaf).as_deref(), Some("512"));
        std::fs::write(root.join("memory.max"), "256\n").unwrap();
        assert_eq!(memory_allowance(root, &leaf).as_deref(), Some("256"));
        std::fs::write(leaf.join("memory.max"), "unknown").unwrap();
        assert_eq!(memory_allowance(root, &leaf), None);
    }

    #[test]
    fn a_mark_reads_this_process_and_a_status_field_is_read_in_kib() {
        let status = "Name:\tx\nVmHWM:\t  2048 kB\nVmRSS:\t  1024 kB\n";
        assert_eq!(status_kib(status, "VmRSS:"), Some(1024));
        assert_eq!(status_kib(status, "VmHWM:"), Some(2048));
        assert_eq!(status_kib(status, "VmSwap:"), None);
        let mark = mark("here", Some(1_500_000));
        assert_eq!(mark["sim_ms"], json!(1.5));
        assert!(mark["elapsed_ms"].as_f64().is_some_and(|ms| ms >= 0.0), "{mark}");
        assert_eq!(mark[PHASE], json!("here"));
        assert!(mark["rss_kib"].as_u64().is_some_and(|k| k > 0), "{mark}");
        assert!(mark["peak_kib"].as_u64() >= mark["rss_kib"].as_u64(), "{mark}");
        assert!(mark["peak_reset"].is_boolean());
        let frozen = Frozen {
            cases: vec![(
                "blink_room".to_owned(),
                "ab".repeat(32),
                [360, 640],
                1.25,
                vec!["ngspice".to_owned()],
            )],
            assets: vec![("Divider.ailuros".to_owned(), "cd".repeat(32))],
            backend_threads: 2,
            scratch_profile: true,
            cache_state: "empty".to_owned(),
            temperature: "cold",
        };
        let here = installation(&frozen);
        assert_eq!(here["background"], "none");
        assert!(!differences(&here, &here).contains(&"background".to_owned()));
        assert!(here["logical_cpus"].as_u64().is_some_and(|n| n > 0), "{here}");
        assert!(here["kernel"].is_string(), "{here}");
        assert_eq!(here["inputs"][0]["display"], json!("360x640"));
        assert_eq!(here["inputs"][0]["providers"], json!(["ngspice"]));
        assert_eq!(here["assets"]["Divider.ailuros"], json!("cd".repeat(32)));
        assert_eq!(here["backend_threads"], json!(2));
        let limits = &here["worker_limits"];
        assert_eq!(limits.as_object().unwrap().len(), lince_ailuros_project::jobs::KINDS.len());
        assert_eq!(limits["job.native-bench"]["memory_bytes"], 512 << 20);
        let mut altered = here.clone();
        altered["worker_limits"]["job.ngspice"]["cores"] = json!(1);
        assert!(differences(&here, &altered).contains(&"worker_limits".to_owned()));
        assert_eq!(here["scratch_profile"], json!(true));
        assert_eq!(here["random_seed"], json!("none used"));
    }

    #[test]
    fn phases_count_from_the_mark_before_and_isolate_a_peak_only_after_a_reset() {
        let results = [
            json!({ "case": "blink_room", "steps": [
                json!({ "line": 3, "step": "click" }),
                step(4, marked("detailed room", 100.0, 5_000, 9_000, true)),
                step(9, marked("transition to timed", 160.0, 5_200, 7_500, false)),
                step(12, marked("timed minute", 400.0, 5_100, 6_000, true)),
            ]}),
            json!({ "case": "other", "steps": [step(2, marked("alone", 50.0, 1, 1, true))] }),
        ];
        let p = phases(&results);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0]["baseline"], json!(true));
        assert_eq!(p[0]["cpu_ms"], Value::Null);
        assert_eq!(p[0]["peak_kib"], Value::Null, "a baseline has no phase of its own");
        assert_eq!(p[1]["cpu_ms"], json!(60.0));
        assert_eq!(p[1]["peak_kib"], json!(7_500), "reset at the mark before: the phase's own");
        assert_eq!(p[1]["rss_kib"], json!(5_200));
        assert_eq!(p[2]["cpu_ms"], json!(240.0));
        assert_eq!(p[2]["peak_kib"], Value::Null, "not reset before: a lifetime peak");
        assert_eq!((p[3]["case"].clone(), p[3]["baseline"].clone()), (json!("other"), json!(true)));
        let timed = |cpu: f64, elapsed: f64, sim: Option<f64>| {
            let mut m = marked("t", cpu, 1, 1, true);
            m["elapsed_ms"] = json!(elapsed);
            m["sim_ms"] = json!(sim);
            m
        };
        let p = phases(&[json!({ "case": "blink_room", "steps": [
            step(1, timed(10.0, 100.0, Some(0.0))),
            step(2, timed(15.0, 900.0, Some(60_000.0))),
            step(3, timed(16.0, 950.0, None)),
        ]})]);
        assert_eq!((p[1]["cpu_ms"].clone(), p[1]["elapsed_ms"].clone()), (json!(5.0), json!(800.0)));
        assert_eq!(p[1]["sim_ms"], json!(60_000.0));
        assert_eq!(p[2]["sim_ms"], Value::Null, "no virtual clock at the mark: no simulated time");
    }

    #[test]
    fn a_lone_mark_or_lost_clock_cannot_measure_a_case() {
        let mut start = marked("ready", 3., 10, 11, true);
        start["sim_ms"] = json!(0.);
        let mut end = marked("saved", 6., 12, 13, true);
        end["sim_ms"] = json!(60_000.);
        let result = json!({ "case": "lamp", "steps": [step(1, start), step(2, end)] });
        let complete = phases(std::slice::from_ref(&result));
        assert!(phase_gaps(&complete, false).is_empty());
        assert!(phase_gaps(&complete[..1], false)[0].contains("closing mark"));
        for (clock, invalid) in [
            ("cpu_ms", json!(1.)),
            ("elapsed_ms", Value::Null),
            ("elapsed_ms", json!(2.)),
            ("sim_ms", Value::Null),
            ("sim_ms", json!(-1.)),
        ] {
            let mut lost = result.clone();
            lost["steps"][1]["detail"][clock] = invalid;
            assert_eq!(phase_gaps(&phases(&[lost]), false).len(), 1, "{clock}");
        }
    }

    fn complete_record() -> Value {
        json!({
            "version": "1",
            "build": "release",
            "measure": true,
            "heap_audit": false,
            "test_clock": true,
            "instrumented": true,
            "jemalloc": false,
            "placement_test": false,
            "host": "headless",
            "binaries": {"candidate_sha256": "aa".repeat(32), "baseline_sha256": "bb".repeat(32)},
            "inputs": [{
                "case": "blink_room", "sha256": "cd".repeat(32), "display": "1600x900",
                "scale": 1.0, "providers": []
            }],
            "assets": {"Divider.ailuros": "ab".repeat(32)},
            "random_seed": "none used",
            "machine": "bench",
            "os": "Linux",
            "cpu": "C",
            "kernel": "6",
            "gpu": ["1234:5678"],
            "logical_cpus": 8,
            "backend_threads": 2,
            "memory_kib": 4096,
            "memory_allowance": "max",
            "power_mode": "balanced",
            "refresh": {"offscreen": true, "period_ns": crate::window::DRIVE_PERIOD_NS},
            "worker_limits": worker_limits(),
            "scratch_profile": true,
            "cache_state": "empty",
            "temperature": "cold",
            "background": "none",
        })
    }

    #[test]
    fn matching_omissions_never_qualify_an_installation() {
        let full = complete_record();
        assert!(differences(&full, &full).is_empty());
        for key in full.as_object().unwrap().keys() {
            let mut missing = full.clone();
            missing.as_object_mut().unwrap().remove(key);
            for (a, b) in [(&missing, &missing), (&missing, &full), (&full, &missing)] {
                assert_eq!(differences(a, b), [key.as_str()], "{key}");
            }
        }
        for (key, path) in [
            ("inputs", "/inputs/0/providers"),
            ("inputs", "/inputs/0/display"),
            ("inputs", "/inputs/0/scale"),
            ("inputs", "/inputs/0/sha256"),
            ("assets", "/assets/Divider.ailuros"),
            ("binaries", "/binaries/candidate_sha256"),
            ("binaries", "/binaries/baseline_sha256"),
            ("refresh", "/refresh/period_ns"),
        ] {
            let mut bad = full.clone();
            let (base, field) = path.rsplit_once('/').unwrap();
            bad.pointer_mut(base)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert_eq!(differences(&bad, &bad), [key], "{path}");
        }
        for (key, value) in [
            ("gpu", json!([])),
            ("logical_cpus", json!(0)),
            ("cpu", json!("unknown")),
            ("memory_allowance", json!("0")),
            ("inputs", json!([])),
            ("worker_limits", json!({})),
        ] {
            let mut bad = full.clone();
            bad[key] = value;
            assert_eq!(differences(&bad, &bad), [key]);
        }
        let mut other = full.clone();
        other["binaries"]["candidate_sha256"] = json!("ee".repeat(32));
        assert_eq!(differences(&full, &other), ["binaries"]);
        other["binaries"]["baseline_sha256"] = Value::Null;
        assert!(differences(&other, &other).is_empty());
    }

    #[test]
    fn only_the_recorded_reference_installation_measures_and_every_gap_is_open() {
        let dir = std::env::temp_dir().join(format!("lince-cost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let here = complete_record();
        let results = [json!({ "case": "blink_room", "steps": [
            step(1, marked("start", 10.0, 1, 1, true)),
            step(2, marked("transition", 20.0, 2, 3, true)),
        ]})];
        let p = phases(&results);
        let reasons = |v: &Value| -> Vec<String> {
            v["open"]
                .as_array()
                .expect("reasons")
                .iter()
                .filter_map(|r| r.as_str().map(str::to_owned))
                .collect()
        };

        let v = verdict(&here, None, &p, &[]);
        assert_eq!(v["state"], json!("open"));
        assert!(reasons(&v)[0].contains("drive --reference FILE"), "{v}");
        assert_eq!(v["phases"][1]["cpu_ms"], json!(10.0));

        let same = dir.join("same.json");
        std::fs::write(&same, here.to_string()).expect("written");
        let v = verdict(&here, Some(&same), &p, &[]);
        assert_eq!(v["state"], json!("measured"), "{v}");
        assert!(reasons(&v).is_empty());

        let other = dir.join("other.json");
        let mut recorded = here.clone();
        recorded["cpu"] = json!("D");
        recorded["logical_cpus"] = json!(4);
        std::fs::write(&other, recorded.to_string()).expect("written");
        let v = verdict(&here, Some(&other), &p, &[]);
        assert_eq!(v["state"], json!("open"));
        assert!(reasons(&v)[0].ends_with("its cpu, logical_cpus differ"), "{v}");

        let v = verdict(&here, Some(&dir.join("absent.json")), &p, &[]);
        assert!(reasons(&v)[0].contains("absent.json"), "{v}");
        let garbled = dir.join("garbled.json");
        std::fs::write(&garbled, "not json").expect("written");
        let v = verdict(&here, Some(&garbled), &p, &[]);
        assert!(reasons(&v)[0].contains("not an installation record"), "{v}");
        let mut debug = here.clone();
        debug["build"] = json!("debug");
        std::fs::write(&same, debug.to_string()).expect("written");
        let v = verdict(&debug, Some(&same), &p, &[]);
        assert_eq!(reasons(&v), ["a debug build measures the debug build, not the product"]);
        let lifetime = phases(&[json!({ "case": "blink_room", "steps": [
            step(1, marked("start", 10.0, 1, 1, false)),
            step(2, marked("transition", 20.0, 2, 3, true)),
        ]})]);
        std::fs::write(&same, here.to_string()).expect("written");
        let v = verdict(&here, Some(&same), &lifetime, &[]);
        assert_eq!(v["state"], json!("open"));
        assert!(reasons(&v)[0].starts_with("blink_room · transition: the peak could not"), "{v}");
        let v = verdict(&here, Some(&same), &[], &[]);
        assert_eq!(reasons(&v), ["no case of this run took a cost mark"]);
        let mut unknown = here.clone();
        unknown["cpu"] = Value::Null;
        std::fs::write(&same, unknown.to_string()).expect("written");
        let v = verdict(&unknown, Some(&same), &p, &[]);
        assert!(reasons(&v)[0].ends_with("its cpu differ"), "{v}");
        std::fs::write(&same, here.to_string()).expect("written");
        let mut warm = here.clone();
        warm["scratch_profile"] = json!(false);
        warm["cache_state"] = json!("populated");
        let v = verdict(&warm, None, &p, &["cargo".to_owned()]);
        let said = reasons(&v);
        assert!(said.contains(&"the run did not use an independent scratch profile".to_owned()));
        assert!(
            said.iter().any(|r| r.contains("a cold run starts with its application caches empty")),
            "{said:?}"
        );
        assert!(said.contains(&"build or test jobs ran beside the measurement: cargo".to_owned()));
        let mut warmed = here.clone();
        warmed["temperature"] = json!("warm");
        let said = reasons(&verdict(&warmed, None, &p, &[]));
        assert!(
            said.iter().any(|r| r.contains("a warm run starts with its application caches populated")),
            "{said:?}"
        );
        warmed["cache_state"] = json!("populated");
        let said = reasons(&verdict(&warmed, None, &p, &[]));
        assert!(!said.iter().any(|r| r.contains("application caches")), "{said:?}");
        assert!(!said.iter().any(|r| r.contains("build or test jobs")), "{said:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
