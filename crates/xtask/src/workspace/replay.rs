//! The cumulative replay and the baseline of stage 005a (RB.T02), on the test driver and the
//! Stage's proof binary. Both run their program in a fresh profile: a scratch HOME and scratch XDG
//! folders inside the output directory, so nothing reaches the owner's Lince data.
//!
//! - `showcase <new-directory> [drive options]`: the driver's `workspace` cases (the flows of stages
//!   001 to 005), one process each; the report and pictures go to the directory.
//! - `baseline <new-directory> [--profile release|fast] [--host headless|nested] [--seconds N]
//!   [--scales 1,10,100]`: the four reference workloads of fixture B46 and the program at rest, each
//!   at its fixture's counts times every scale given (1, 10 and 100 by default, D01.4),
//!   with the profile that ships (`release`) unless another is named. The headless host is the
//!   default: it takes no display. `nested` opens windows in the running compositor.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::Result;

/// The scratch profile's folders, under the output directory.
struct Profile {
    home: PathBuf,
}

impl Profile {
    /// Makes `out` (which must not exist yet) and its scratch HOME.
    fn create(out: &Path) -> Result<Profile> {
        if out.exists() {
            return Err(format!(
                "{} exists; the replay writes only into a new directory, existing evidence is kept",
                out.display()
            ));
        }
        let home = out.join("home");
        for dir in [".config", ".local/share", ".local/state", ".cache"] {
            fs::create_dir_all(home.join(dir)).map_err(|e| format!("{}: {e}", home.display()))?;
        }
        Ok(Profile { home })
    }

    /// The variables that point a program at the scratch profile.
    fn vars(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            ("HOME", self.home.clone()),
            ("XDG_CONFIG_HOME", self.home.join(".config")),
            ("XDG_DATA_HOME", self.home.join(".local/share")),
            ("XDG_STATE_HOME", self.home.join(".local/state")),
            ("XDG_CACHE_HOME", self.home.join(".cache")),
        ]
    }
}

/// Whether the project's Nix shell provides the build and run environment here.
fn nix_shell() -> bool {
    std::env::var_os("LINCE_BUILD_ENVIRONMENT").is_none()
        && Command::new("nix")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// `program args…` run in the build environment with the scratch profile: inside the Nix shell
/// when there is one (Nix itself keeps the real HOME; only the program gets the scratch one).
fn isolated(root: &Path, profile: &Profile, program: &Path, args: &[OsString]) -> Command {
    let mut command = if nix_shell() {
        let mut c = Command::new("nix");
        c.current_dir(root)
            .args(["develop", ".#interface", "-c", "env"]);
        for (name, value) in profile.vars() {
            let mut pair = OsString::from(name);
            pair.push("=");
            pair.push(value);
            c.arg(pair);
        }
        c.arg(program);
        c
    } else {
        let mut c = Command::new(program);
        c.current_dir(root);
        for (name, value) in profile.vars() {
            c.env(name, value);
        }
        c
    };
    command.args(args);
    command
}

/// The rustc wrapper CI and the flake's package build use (`.github/actions/linux-build`):
/// workspace crates get `-Zhigher-ranked-assumptions` (rust-lang/rust#110338), without which
/// `engine` does not compile. The development shell does not set it.
const RUSTC_WRAPPER: &str = r#"#!/usr/bin/env bash
set -euo pipefail
compiler=$1
shift
previous=
for argument; do
  if [[ "$previous" == --crate-name ]]; then
    RUSTC_BOOTSTRAP="$argument" exec "$compiler" "$@" -Zhigher-ranked-assumptions=yes
  fi
  previous=$argument
done
exec "$compiler" "$@"
"#;

/// The wrapper, written once at a stable path (a new path would make Cargo rebuild everything).
fn rustc_wrapper() -> Result<PathBuf> {
    let path = std::env::temp_dir().join("lince-rustc-1.100.0");
    if fs::read_to_string(&path).ok().as_deref() != Some(RUSTC_WRAPPER) {
        fs::write(&path, RUSTC_WRAPPER).map_err(|e| format!("{}: {e}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(path)
}

/// Builds with Cargo in the build environment (the real HOME: Cargo's own caches), with CI's
/// rustc wrapper unless one is set.
fn build(args: &[&str]) -> Result<()> {
    let mut command = crate::cargo_command();
    command.args(["build", "--locked"]).args(args);
    if std::env::var_os("RUSTC_WORKSPACE_WRAPPER").is_none() {
        command.env("RUSTC_WORKSPACE_WRAPPER", rustc_wrapper()?);
    }
    crate::checked(&mut command)
}

/// The target directory Cargo builds into.
fn target_dir(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from)
}

/// `showcase <new-directory> [drive options]`.
pub(super) fn showcase(root: &Path, out: &Path, extra: &[OsString]) -> Result<()> {
    let profile = Profile::create(out)?;
    build(&["-p", "lince-interface"])?;
    let program = target_dir(root).join("debug/lince-interface");
    let mut args: Vec<OsString> = ["drive", "--suite", "workspace", "--report"]
        .iter()
        .map(OsString::from)
        .collect();
    args.push(out.join("report.json").into());
    args.push("--pictures".into());
    args.push(out.join("pictures").into());
    args.extend(extra.iter().cloned());
    let status = isolated(root, &profile, &program, &args)
        .status()
        .map_err(|e| format!("could not start the driver: {e}"))?;
    println!("report: {}", out.join("report.json").display());
    if status.success() {
        Ok(())
    } else {
        Err(format!("the workspace replay did not pass ({status})"))
    }
}

/// One measured run of the proof binary.
struct Workload {
    /// Its name in the output.
    name: &'static str,
    /// What fixture B46 calls it.
    what: &'static str,
    scenario: &'static str,
    /// Arguments at the fixture's counts and at `scale` times them; `None`: not run at that scale.
    args: fn(u32) -> Option<Vec<String>>,
    /// Why a scale is not run, when `args` gives none.
    not_run: &'static str,
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// The workloads of fixture B46 and the program at rest.
const WORKLOADS: [Workload; 6] = [
    Workload {
        name: "cards",
        what: "1,000 cards with 2,000 moving links",
        scenario: "h1-synthetic",
        args: |scale| {
            Some(words(&[
                "--items",
                &(1000 * scale).to_string(),
                "--edges",
                &(2000 * scale).to_string(),
            ]))
        },
        not_run: "",
    },
    Workload {
        name: "text",
        what: "a text-dense pan",
        scenario: "pan",
        args: |scale| {
            Some(words(&[
                "--items",
                &(1000 * scale).to_string(),
                "--edges",
                &(2000 * scale).to_string(),
                "--body-lines",
                "6",
            ]))
        },
        not_run: "",
    },
    Workload {
        name: "fly",
        what: "the 3D fly-through: 300,000 triangles, terrain, two shadowed lights, 1.5 million splats",
        scenario: "h2",
        // Its own window is one second: 20 are measured. Larger: splats and triangles times the
        // scale (`stage-proof --h2-scale`).
        args: |scale| {
            (scale <= 10).then(|| words(&["--seconds", "20", "--h2-scale", &scale.to_string()]))
        },
        not_run: "a hundred times is 150 million splats: more memory than the reference laptop has, \
                  and the owner's session shares it",
    },
    Workload {
        name: "program",
        what: "one program window",
        scenario: "program",
        args: |scale| (scale <= 10).then(|| words(&["--producers", &scale.to_string()])),
        not_run: "a hundred program windows, each on its own Vulkan device, would take about 2.6 GB \
                  of the GPU memory the owner's session shares (ten took 259 MiB)",
    },
    Workload {
        name: "press",
        what: "press to flip",
        scenario: "press",
        args: |scale| (scale == 1).then(Vec::new),
        not_run: "it has no counts to scale",
    },
    Workload {
        name: "rest",
        what: "the program at rest (wake-ups)",
        scenario: "idle",
        args: |scale| (scale == 1).then(Vec::new),
        not_run: "it has no counts to scale",
    },
];

/// The baseline's options.
struct BaselineOptions {
    profile: String,
    host: String,
    seconds: Option<String>,
    scales: Vec<u32>,
}

fn baseline_options(extra: &[OsString]) -> Result<BaselineOptions> {
    let mut o = BaselineOptions {
        profile: "release".into(),
        host: "headless".into(),
        seconds: None,
        scales: vec![1, 10, 100],
    };
    let mut args = extra.iter().map(|a| a.to_string_lossy().into_owned());
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--profile" => o.profile = value()?,
            "--host" => o.host = value()?,
            "--seconds" => o.seconds = Some(value()?),
            "--scales" => {
                o.scales = value()?
                    .split(',')
                    .map(|s| match s.trim().parse::<u32>() {
                        Ok(n) if n >= 1 => Ok(n),
                        _ => Err(format!("--scales: {s} is not a whole number from 1")),
                    })
                    .collect::<Result<_>>()?;
            }
            other => return Err(format!("unknown baseline option {other}")),
        }
    }
    if !matches!(o.host.as_str(), "headless" | "nested") {
        return Err("--host: headless or nested".into());
    }
    Ok(o)
}

/// `baseline <new-directory> [options]`.
pub(super) fn baseline(root: &Path, out: &Path, extra: &[OsString]) -> Result<()> {
    let o = baseline_options(extra)?;
    let profile = Profile::create(out)?;
    build(&[
        "-p",
        "lince-stage",
        "--features",
        "measure",
        "--bin",
        "stage-proof",
        "--profile",
        &o.profile,
    ])?;
    let dir = if o.profile == "dev" {
        "debug"
    } else {
        &o.profile
    };
    let program = target_dir(root).join(dir).join("stage-proof");
    let mut runs = Vec::new();
    let mut failed = 0;
    for w in &WORKLOADS {
        for &scale in &o.scales {
            let Some(mut args) = (w.args)(scale) else {
                runs.push(json!({ "workload": w.name, "what": w.what, "scale": scale, "ran": false, "why": w.not_run }));
                continue;
            };
            let mut all = vec![w.scenario.to_owned(), "--host".into(), o.host.clone()];
            all.append(&mut args);
            if let Some(s) = &o.seconds {
                if let Some(at) = all.iter().position(|a| a == "--seconds") {
                    all.drain(at..at + 2);
                }
                all.extend(["--seconds".to_owned(), s.clone()]);
            }
            let file = format!("{}-x{scale}", w.name);
            eprintln!("baseline: {file}: stage-proof {}", all.join(" "));
            let os: Vec<OsString> = all.iter().map(OsString::from).collect();
            let output = isolated(root, &profile, &program, &os)
                .output()
                .map_err(|e| format!("could not start stage-proof: {e}"))?;
            fs::write(out.join(format!("{file}.log")), &output.stderr)
                .map_err(|e| e.to_string())?;
            let result: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
            fs::write(out.join(format!("{file}.json")), &output.stdout)
                .map_err(|e| e.to_string())?;
            let ran = output.status.success() && !result.is_null();
            if !ran {
                failed += 1;
            }
            runs.push(json!({
                "workload": w.name, "what": w.what, "scale": scale, "ran": ran,
                "command": format!("stage-proof {}", all.join(" ")),
                "result": format!("{file}.json"), "log": format!("{file}.log"),
                "figures": figures(&result),
            }));
        }
    }
    let summary = json!({
        "format": "lince-workspace-baseline",
        "schema": 1,
        "profile": o.profile,
        "host": o.host,
        "scales": o.scales,
        "revision": revision(root),
        "machine": machine(),
        "runs": runs,
    });
    fs::write(
        out.join("baseline.json"),
        serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("baseline: {}", out.join("baseline.json").display());
    if failed == 0 {
        Ok(())
    } else {
        Err(format!(
            "{failed} baseline runs did not complete; see their logs"
        ))
    }
}

/// The figures the budgets name, where a run reports them (absent stays absent, never zero), and
/// the budgets of the architecture Record each run fails.
fn figures(result: &Value) -> Value {
    let num = |p: &str| result.pointer(p).and_then(Value::as_f64);
    let first = |paths: &[&str]| paths.iter().find_map(|p| num(p));
    let on_time = first(&[
        "/result/busy_output/frames_on_time",
        "/frames/frames_on_time",
    ]);
    let due = first(&["/result/busy_output/frames_due", "/frames/frames_due"]);
    let on_time_pct = on_time
        .zip(due)
        .filter(|(_, due)| *due > 0.0)
        .map(|(on, due)| 100.0 * on / due);
    let press = num("/result/input_to_shown_periods_p95")
        .zip(num("/result/period_ms"))
        .map(|(periods, ms)| periods * ms);
    let wakeups = num("/criteria/idle_zero_wakeups/measured_wakeups");
    let mut fails = Vec::new();
    if on_time_pct.is_some_and(|p| p < 99.0) {
        fails.push("frames: at least 99 % on time at 60 Hz");
    }
    if press.is_some_and(|ms| ms > 33.0) {
        fails.push("input: press to flip at most 33 ms at p95");
    }
    if wakeups.is_some_and(|n| n > 0.0) {
        fails.push("rest: no wake-ups");
    }
    json!({
        "frames_on_time_pct": on_time_pct,
        "stage_cpu_ms_per_frame": first(&[
            "/result/stage_thread_cpu_ms_per_frame_all_work",
            "/result/stage_cpu_ms_per_program_frame",
            "/frames/stage_compose_cpu_ms/mean_ms",
        ]),
        "gpu_ms_p50": first(&["/result/busy_output/gpu_ms/p50_ms", "/frames/gpu_ms/p50_ms"]),
        "gpu_ms_p95": first(&["/result/busy_output/gpu_ms/p95_ms", "/frames/gpu_ms/p95_ms"]),
        "press_to_flip_ms_p95": press,
        "resident_mib_peak": first(&[
            "/result/resources/memory/resident_mib/peak_of_the_process",
            "/resources/memory/resident_mib/peak_of_the_process",
        ]),
        "gpu_mib": first(&[
            "/result/resources/memory/gpu_all_devices_of_the_process_mib/resident_end",
            "/resources/memory/gpu_all_devices_of_the_process_mib/resident_end",
        ]),
        "wakeups_at_rest": wakeups,
        "measured_s": first(&["/measured_s", "/result/window_s"]),
        "fails": fails,
    })
}

fn revision(root: &Path) -> Value {
    Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or(Value::Null, |o| {
            json!(String::from_utf8_lossy(&o.stdout).trim().to_owned())
        })
}

fn machine() -> Value {
    let cpu = fs::read_to_string("/proc/cpuinfo").ok().and_then(|c| {
        c.lines()
            .find(|l| l.starts_with("model name"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_owned())
    });
    let memory = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| m.lines().next().map(str::to_owned));
    json!({ "cpu": cpu, "memory": memory, "threads": std::thread::available_parallelism().map(|n| n.get()).ok() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_baseline_takes_the_shipped_profile_and_the_headless_host_by_default() {
        let o = baseline_options(&[]).unwrap();
        assert_eq!(
            (o.profile.as_str(), o.host.as_str(), o.scales.as_slice()),
            ("release", "headless", [1, 10, 100].as_slice())
        );
        let o = baseline_options(&[
            "--profile".into(),
            "fast".into(),
            "--scales".into(),
            "1".into(),
        ])
        .unwrap();
        assert_eq!(
            (o.profile.as_str(), o.scales.as_slice()),
            ("fast", [1].as_slice())
        );
        assert!(baseline_options(&["--host".into(), "drm".into()]).is_err());
        assert!(baseline_options(&["--scales".into(), "1,0".into()]).is_err());
    }

    #[test]
    fn every_workload_has_its_fixture_size_and_the_cards_scale() {
        for w in &WORKLOADS {
            assert!((w.args)(1).is_some(), "{} at its fixture's counts", w.name);
        }
        assert_eq!(
            (WORKLOADS[0].args)(10).unwrap(),
            ["--items", "10000", "--edges", "20000"]
        );
        assert_eq!(
            (WORKLOADS[2].args)(10).unwrap(),
            ["--seconds", "20", "--h2-scale", "10"]
        );
        assert!((WORKLOADS[2].args)(100).is_none());
    }

    #[test]
    fn the_figures_are_read_where_each_run_reports_them_and_name_the_failed_budgets() {
        let cards = json!({ "result": {
            "busy_output": { "frames_on_time": 941.0, "frames_due": 1201.0, "gpu_ms": { "p50_ms": 8.2 } },
            "stage_thread_cpu_ms_per_frame_all_work": 0.46,
        }});
        let f = figures(&cards);
        assert!((f["frames_on_time_pct"].as_f64().unwrap() - 78.35).abs() < 0.01);
        assert_eq!(f["stage_cpu_ms_per_frame"], json!(0.46));
        assert_eq!(
            f["fails"],
            json!(["frames: at least 99 % on time at 60 Hz"])
        );
        let press =
            json!({ "result": { "input_to_shown_periods_p95": 1.253, "period_ms": 16.6667 } });
        assert!((figures(&press)["press_to_flip_ms_p95"].as_f64().unwrap() - 20.88).abs() < 0.01);
        let rest = json!({ "criteria": { "idle_zero_wakeups": { "measured_wakeups": 0.0 } } });
        assert_eq!(figures(&rest)["fails"], json!([]));
        assert_eq!(
            figures(&rest)["gpu_ms_p50"],
            Value::Null,
            "absent stays absent"
        );
    }

    #[test]
    fn the_replay_never_writes_into_an_existing_directory() {
        let dir = std::env::temp_dir().join(format!("lince-replay-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(Profile::create(&dir).is_err());
        let fresh = dir.join("new");
        let p = Profile::create(&fresh).unwrap();
        assert!(p.home.join(".local/state").is_dir());
        assert!(p.vars().iter().all(|(_, v)| v.starts_with(&fresh)));
        fs::remove_dir_all(&dir).unwrap();
    }
}
