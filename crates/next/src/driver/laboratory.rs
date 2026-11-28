//! The Laboratory from the running program (insight's IF4, "open-laboratory"): the interface
//! suite started as a process of its own, on a temporary Cell of its own, and its result said in
//! a line (`World::notices`). The user's workspace and data are not touched and stay usable while
//! it runs; one run at a time.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lince_content::world::World;

/// Said when the suite starts, and when it is asked for again while it runs.
pub const STARTED: &str = "Laboratory: running the interface cases on a temporary Cell…";
pub const BUSY: &str = "Laboratory: the interface cases are still running.";

/// Whether a suite started from the program is running.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Starts the interface suite, unless one runs; its summary is said when it ends.
pub fn open(w: &mut World) {
    if RUNNING.swap(true, Ordering::AcqRel) {
        w.notices.push(Arc::from(BUSY));
        return;
    }
    let poster = w.poster();
    let started = std::thread::Builder::new().name("laboratory".into()).spawn(move || {
        let said = suite("all");
        RUNNING.store(false, Ordering::Release);
        poster.post(move |w: &mut World| w.notices.push(Arc::from(said.as_str())));
    });
    match started {
        Ok(_) => w.notices.push(Arc::from(STARTED)),
        Err(e) => {
            RUNNING.store(false, Ordering::Release);
            w.notices.push(Arc::from(format!("Laboratory: the cases could not be started: {e}").as_str()));
        }
    }
}

/// Runs `lince-next drive --suite SELECTION` and waits for it: what to say of its report.
fn suite(selection: &str) -> String {
    let report = std::env::temp_dir().join(format!("lince-laboratory-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&report);
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return format!("Laboratory: this program's file was not found: {e}"),
    };
    let mut command = std::process::Command::new(exe);
    command.arg("drive").arg("--suite").arg(selection).arg("--report").arg(&report).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // The cases' processes set the Stage's driver settings themselves, and start at the base
    // priority, as every program started from here.
    lince_stage::gpu::driver_env::remove_from(&mut command);
    match crate::launch::at_base(|| command.status()) {
        Ok(_) => summary(&report),
        Err(e) => format!("Laboratory: the cases could not be started: {e}"),
    }
}

/// One line for a report file: how many cases passed, the first failure with its file, line and
/// reason, and where the report is.
fn summary(report: &Path) -> String {
    let Some(read) = std::fs::read_to_string(report).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else {
        // No report: the suite did not start (a requirement without its case, a case that does
        // not read). The command says why on its standard error.
        return "Laboratory: the suite did not start; run `lince-next drive --suite all` to read why.".into();
    };
    said(&read, &report.display().to_string())
}

fn said(report: &serde_json::Value, path: &str) -> String {
    let count = |key: &str| report.get(key).and_then(serde_json::Value::as_u64).unwrap_or(0);
    let (passed, failed) = (count("passed"), count("failed"));
    let first = report.get("cases").and_then(serde_json::Value::as_array).and_then(|cases| cases.iter().find(|c| c.get("passed").and_then(serde_json::Value::as_bool) != Some(true)));
    match first {
        None => format!("Laboratory: {passed} of {passed} cases passed. Report: {path}"),
        Some(case) => {
            let text = |pointer: &str| case.pointer(pointer).and_then(serde_json::Value::as_str).unwrap_or("");
            let line = case.pointer("/failure/line").and_then(serde_json::Value::as_u64).map(|l| format!(":{l}")).unwrap_or_default();
            format!("Laboratory: {failed} of {} cases failed. {}: {}{line}: {}. Report: {path}", passed + failed, text("/case"), text("/failure/file"), text("/failure/reason"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_said_in_one_line() {
        let all = serde_json::json!({ "passed": 3, "failed": 0, "cases": [{ "case": "a", "passed": true }] });
        assert_eq!(said(&all, "/tmp/r.json"), "Laboratory: 3 of 3 cases passed. Report: /tmp/r.json");
        let one = serde_json::json!({ "passed": 2, "failed": 1, "cases": [{ "case": "a", "passed": true }, { "case": "b", "passed": false, "failure": { "file": "cases/b.case", "line": 7, "reason": "no button “Run”" } }] });
        assert_eq!(said(&one, "/tmp/r.json"), "Laboratory: 1 of 3 cases failed. b: cases/b.case:7: no button “Run”. Report: /tmp/r.json");
    }
}
