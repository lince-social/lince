//! The cost of a scale case, measured where it runs and credited only on the installation it is
//! compared against (`Authoring.lingua`: "Measure CPU time, memory and transition peaks on a
//! recorded reference installation. Report a missing measurement as open.").
//!
//! - A case's `cost "phase"` step ([`mark`]) runs in the program's own process. It reads the
//!   process's CPU time so far, every thread ([`super::run::cpu_ms`]), its resident memory and its
//!   resident high-water mark since the previous mark, then resets that mark through
//!   `/proc/self/clear_refs`. So each phase's peak is the peak of that phase alone, a transition
//!   included, and not the process's lifetime high-water mark. The case's own steps run in that
//!   process too, so a phase's CPU time includes the driver's polling between its marks.
//! - The run ([`phases`]) turns the marks of each case into phases: CPU time spent since the mark
//!   before, memory at the mark and the phase's own peak. A figure that cannot be isolated stays
//!   `null` and is named.
//! - [`verdict`] compares this installation ([`installation`]) with the recorded reference that
//!   `drive --reference FILE` names, field by field. The figures are `measured` only on that
//!   installation, from a release build, with every phase isolated. Anything else is `open`, and
//!   each reason is listed: a figure from another machine is never offered as the reference's.

use std::path::Path;

use serde_json::{Value, json};

/// The step's word in a record's `detail`, and the phase it names.
const PHASE: &str = "cost";

/// One `cost "phase"` mark in the program's process: CPU time so far, resident memory now and the
/// resident peak since the previous mark (or since the process began, when no reset preceded it).
/// The peak is reset for the next phase; `peak_reset` says whether that worked.
pub(super) fn mark(phase: &str) -> Value {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |key: &str| status_kib(&status, key);
    let cpu = super::run::cpu_ms();
    let (rss, peak) = (kib("VmRSS:"), kib("VmHWM:"));
    let reset = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    json!({
        PHASE: phase,
        "cpu_ms": (cpu > 0.0).then_some(cpu),
        "rss_kib": rss,
        "peak_kib": peak,
        "peak_reset": reset,
    })
}

/// A `/proc/self/status` field in KiB (`VmRSS:   1234 kB`).
fn status_kib(status: &str, key: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

/// What a measurement depends on, as far as this process can read it: the build, its features,
/// the kernel, the processor, how many of it, and the memory installed. A reference file is one of
/// these, recorded from a run's report on the reference installation.
pub(super) fn installation() -> Value {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    let cpu = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .and_then(|v| v.split_once(':'))
        .map(|(_, name)| name.trim().to_owned());
    let kernel = read("/proc/sys/kernel/osrelease").trim().to_owned();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "measure": cfg!(feature = "measure"),
        "test_clock": cfg!(feature = "test-clock"),
        "kernel": (!kernel.is_empty()).then_some(kernel),
        "cpu": cpu,
        "logical_cpus": std::thread::available_parallelism().map(|n| n.get()).ok(),
        "memory_kib": status_kib(&read("/proc/meminfo"), "MemTotal:"),
    })
}

/// Each case's `cost` marks as phases, in the order they ran: the CPU time since the mark before
/// (none for a case's first mark, which is its baseline), memory at the mark and the phase's own
/// peak (none when the mark before could not reset it).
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
            let cpu = before.and_then(|b| Some(mark["cpu_ms"].as_f64()? - b["cpu_ms"].as_f64()?));
            let isolated = before.is_some_and(|b| b["peak_reset"] == json!(true));
            out.push(json!({
                "case": result["case"],
                "line": step["line"],
                "phase": phase,
                "cpu_ms": cpu,
                "rss_kib": mark["rss_kib"],
                "peak_kib": if isolated { mark["peak_kib"].clone() } else { Value::Null },
                "baseline": before.is_none(),
            }));
            before = Some(mark);
        }
    }
    out
}

/// Whether the run measured its phases on the recorded reference installation, and every reason
/// it did not. `reference` is the file `--reference` names, read here; `None` when none was given.
pub(super) fn verdict(here: &Value, reference: Option<&Path>, phases: &[Value]) -> Value {
    let mut open: Vec<String> = Vec::new();
    if phases.is_empty() {
        open.push("no case of this run took a cost mark".to_owned());
    }
    for phase in phases.iter().filter(|p| p["baseline"] != json!(true)) {
        let name = phase["phase"].as_str().unwrap_or_default();
        let case = phase["case"].as_str().unwrap_or_default();
        if phase["cpu_ms"].is_null() {
            open.push(format!("{case} · {name}: the CPU time could not be read"));
        }
        if phase["peak_kib"].is_null() {
            open.push(format!(
                "{case} · {name}: the peak could not be isolated from the process's lifetime peak \
                 (/proc/self/clear_refs was not writable)"
            ));
        }
        if phase["rss_kib"].is_null() {
            open.push(format!("{case} · {name}: the resident memory could not be read"));
        }
    }
    if here["build"] != json!("release") {
        open.push("a debug build measures the debug build, not the product".to_owned());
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

/// The fields of `here` the recorded installation does not match, by name. An unknown field read
/// here (one the record lacks or leaves `null`) counts as a difference: nothing is assumed equal.
fn differences(here: &Value, recorded: &Value) -> Vec<String> {
    let Some(fields) = here.as_object() else {
        return vec!["record".to_owned()];
    };
    fields
        .iter()
        .filter(|(key, value)| value.is_null() || recorded.get(key.as_str()) != Some(*value))
        .map(|(key, _)| key.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(line: u64, detail: Value) -> Value {
        json!({ "line": line, "step": "cost", "detail": detail })
    }

    fn marked(phase: &str, cpu: f64, rss: u64, peak: u64, reset: bool) -> Value {
        json!({
            PHASE: phase,
            "cpu_ms": cpu,
            "rss_kib": rss,
            "peak_kib": peak,
            "peak_reset": reset,
        })
    }

    #[test]
    fn a_mark_reads_this_process_and_a_status_field_is_read_in_kib() {
        let status = "Name:\tx\nVmHWM:\t  2048 kB\nVmRSS:\t  1024 kB\n";
        assert_eq!(status_kib(status, "VmRSS:"), Some(1024));
        assert_eq!(status_kib(status, "VmHWM:"), Some(2048));
        assert_eq!(status_kib(status, "VmSwap:"), None);
        let mark = mark("here");
        assert_eq!(mark[PHASE], json!("here"));
        assert!(mark["rss_kib"].as_u64().is_some_and(|k| k > 0), "{mark}");
        assert!(mark["peak_kib"].as_u64() >= mark["rss_kib"].as_u64(), "{mark}");
        assert!(mark["peak_reset"].is_boolean());
        let here = installation();
        assert!(here["logical_cpus"].as_u64().is_some_and(|n| n > 0), "{here}");
        assert!(here["kernel"].is_string(), "{here}");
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
        // Each case counts from its own first mark.
        assert_eq!((p[3]["case"].clone(), p[3]["baseline"].clone()), (json!("other"), json!(true)));
    }

    #[test]
    fn only_the_recorded_reference_installation_measures_and_every_gap_is_open() {
        let dir = std::env::temp_dir().join(format!("lince-cost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let here = json!({ "build": "release", "cpu": "C", "kernel": "6", "logical_cpus": 8 });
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

        // No reference named: open, and the figures are still reported.
        let v = verdict(&here, None, &p);
        assert_eq!(v["state"], json!("open"));
        assert!(reasons(&v)[0].contains("drive --reference FILE"), "{v}");
        assert_eq!(v["phases"][1]["cpu_ms"], json!(10.0));

        // The reference recorded from this installation: measured.
        let same = dir.join("same.json");
        std::fs::write(&same, here.to_string()).expect("written");
        let v = verdict(&here, Some(&same), &p);
        assert_eq!(v["state"], json!("measured"), "{v}");
        assert!(reasons(&v).is_empty());

        // Another machine: open, naming what differs.
        let other = dir.join("other.json");
        let mut recorded = here.clone();
        recorded["cpu"] = json!("D");
        recorded["logical_cpus"] = json!(4);
        std::fs::write(&other, recorded.to_string()).expect("written");
        let v = verdict(&here, Some(&other), &p);
        assert_eq!(v["state"], json!("open"));
        assert!(reasons(&v)[0].ends_with("its cpu, logical_cpus differ"), "{v}");

        // A missing or unreadable record, a debug build, a peak not isolated, no mark at all.
        let v = verdict(&here, Some(&dir.join("absent.json")), &p);
        assert!(reasons(&v)[0].contains("absent.json"), "{v}");
        let garbled = dir.join("garbled.json");
        std::fs::write(&garbled, "not json").expect("written");
        let v = verdict(&here, Some(&garbled), &p);
        assert!(reasons(&v)[0].contains("not an installation record"), "{v}");
        let mut debug = here.clone();
        debug["build"] = json!("debug");
        std::fs::write(&same, debug.to_string()).expect("written");
        let v = verdict(&debug, Some(&same), &p);
        assert_eq!(reasons(&v), ["a debug build measures the debug build, not the product"]);
        let lifetime = phases(&[json!({ "case": "blink_room", "steps": [
            step(1, marked("start", 10.0, 1, 1, false)),
            step(2, marked("transition", 20.0, 2, 3, true)),
        ]})]);
        std::fs::write(&same, here.to_string()).expect("written");
        let v = verdict(&here, Some(&same), &lifetime);
        assert_eq!(v["state"], json!("open"));
        assert!(reasons(&v)[0].starts_with("blink_room · transition: the peak could not"), "{v}");
        let v = verdict(&here, Some(&same), &[]);
        assert_eq!(reasons(&v), ["no case of this run took a cost mark"]);
        // A field this machine could not read is never taken as equal.
        let mut unknown = here.clone();
        unknown["cpu"] = Value::Null;
        std::fs::write(&same, unknown.to_string()).expect("written");
        let v = verdict(&unknown, Some(&same), &p);
        assert!(reasons(&v)[0].ends_with("its cpu differ"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
