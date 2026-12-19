//! Ailuros's own workloads in the test report (`Performance.lingua`, "Give Ailuros its own
//! workload identifiers and counts in the test report").
//!
//! - **Its own identifiers.** [`WORKLOADS`] names each Ailuros workload of the Performance table;
//!   none is one of the ten Workspace workflows (`15.W01`–`15.W10`) or their scales, which stay as
//!   `super::super::workflow_record` keeps them.
//! - **The same interval and deadline accounting.** A case's `workload begin "id"` and `workload
//!   end "id"` bound a half-open interval with [`Accounting`], exactly as a recorded workflow is.
//! - **Counted at the owner.** The Castle counts its own published changes ([`event`], from
//!   `Shared::changed`) and its own jobs ([`job`]: every dispatch of the composed runner and every
//!   local run). Each is one relaxed atomic add where it happens; nothing scans the document, and
//!   nothing runs on a frame.
//! - **Aggregated at the boundaries, reported outside the timed path.** The counters are read once
//!   when an interval begins and once after it has ended, and the record is composed after its end
//!   was taken.
//! - **Instrumentation off as a cross-check.** `drive --instrumentation off` stops the counting:
//!   the same intervals are timed with no counter touched, and their counts say `null`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::driver::workflow_record::{Accounted, Accounting};

/// The Ailuros workloads of `Performance.lingua`'s table, plus the room on a budget.
pub(crate) const WORKLOADS: [&str; 7] = [
    "ailuros.workspace-interaction",
    "ailuros.meter-response",
    "ailuros.open-and-edit",
    "ailuros.board-and-assembly",
    "ailuros.study",
    "ailuros.stop",
    "ailuros.room",
];

static EVENTS: AtomicU64 = AtomicU64::new(0);
static JOBS: AtomicU64 = AtomicU64::new(0);
static INSTRUMENTED: AtomicBool = AtomicBool::new(true);

/// One published change of a Castle's session, counted at its owner.
pub(crate) fn event() {
    if INSTRUMENTED.load(Ordering::Relaxed) {
        EVENTS.fetch_add(1, Ordering::Relaxed);
    }
}

/// One job a Castle ran: a dispatch of its runner or a local run.
pub(crate) fn job() {
    if INSTRUMENTED.load(Ordering::Relaxed) {
        JOBS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Turns the counting on or off for this process (`drive --instrumentation`).
pub(crate) fn instrument(on: bool) {
    INSTRUMENTED.store(on, Ordering::Relaxed);
}

/// The counters now: `None` with instrumentation off.
fn counts() -> Option<(u64, u64)> {
    INSTRUMENTED
        .load(Ordering::Relaxed)
        .then(|| (EVENTS.load(Ordering::Relaxed), JOBS.load(Ordering::Relaxed)))
}

/// An interval that has begun, with the counters as they stood.
#[derive(Clone, Copy)]
pub(crate) struct Begun {
    interval: Accounting,
    counts: Option<(u64, u64)>,
}

/// `workload begin "id"`: refuses an identifier that is not Ailuros's.
pub(crate) fn begin(id: &str) -> Result<Begun, String> {
    if !WORKLOADS.contains(&id) {
        return Err(format!(
            "{id} is not an Ailuros workload: name one of {}",
            WORKLOADS.join(", ")
        ));
    }
    // Counters first, then the clock: nothing read here falls inside the interval.
    let counts = counts();
    Ok(Begun {
        interval: Accounting::begin(),
        counts,
    })
}

/// `workload end "id"`: the clock first, then the counters, then the record.
pub(crate) fn end(id: &str, begun: Begun) -> Value {
    let accounted = begun.interval.end();
    let now = counts();
    record(id, &accounted, begun.counts, now)
}

/// The record of one workload interval, composed after its end.
fn record(
    id: &str,
    a: &Accounted,
    before: Option<(u64, u64)>,
    after: Option<(u64, u64)>,
) -> Value {
    let delta = match (before, after) {
        (Some((e0, j0)), Some((e1, j1))) => Some((e1.wrapping_sub(e0), j1.wrapping_sub(j0))),
        _ => None,
    };
    json!({
        "workload": id,
        "t0_ns": a.t0_ns,
        "t1_ns": a.t1_ns,
        "ms": a.ms,
        "on_time": a.on_time,
        "late": a.late,
        "unknown": a.unknown,
        "events": delta.map(|d| d.0),
        "jobs": delta.map(|d| d.1),
        "instrumentation": if before.is_some() && after.is_some() { "on" } else { "off" },
    })
}

/// Every workload record of a run's cases, with its case and temperature: the report's
/// `workloads`, gathered after the cases ran.
pub(crate) fn gathered(results: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for result in results {
        for step in result["steps"].as_array().into_iter().flatten() {
            let detail = &step["detail"];
            if detail["workload"].is_string() && detail["t1_ns"].is_number() {
                let mut row = detail.clone();
                row["case"] = result["case"].clone();
                row["line"] = step["line"].clone();
                row["temperature"] = result["temperature"].clone();
                out.push(row);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only Ailuros's identifiers begin; counts are the owner's increments between the boundaries;
    /// with instrumentation off the interval is still timed and its counts are `null`.
    #[test]
    fn a_workload_counts_its_owners_events_and_jobs_between_its_boundaries() {
        assert!(begin("15.W01").is_err(), "a Workspace workflow is not an Ailuros workload");
        assert!(WORKLOADS.iter().all(|w| w.starts_with("ailuros.")));

        let a = Accounted {
            t0_ns: 10,
            t1_ns: 2_000_010,
            ms: 2.,
            on_time: 3,
            late: 1,
            unknown: 0,
        };
        let on = record("ailuros.room", &a, Some((5, 1)), Some((9, 3)));
        assert_eq!((on["events"].clone(), on["jobs"].clone()), (json!(4), json!(2)));
        assert_eq!(on["instrumentation"], json!("on"));
        assert_eq!((on["ms"].clone(), on["on_time"].clone()), (json!(2.0), json!(3)));
        let off = record("ailuros.room", &a, None, None);
        assert!(off["events"].is_null() && off["jobs"].is_null());
        assert_eq!(off["instrumentation"], json!("off"));

        let report = gathered(&[json!({ "case": "blink_room", "temperature": "warm",
            "steps": [{ "line": 3, "detail": on }, { "line": 4, "detail": { "cost": "x" } }] })]);
        assert_eq!(report.len(), 1);
        assert_eq!(report[0]["case"], json!("blink_room"));
        assert_eq!(report[0]["workload"], json!("ailuros.room"));

        let begun = begin("ailuros.study").expect("an Ailuros workload");
        event();
        job();
        let ended = end("ailuros.study", begun);
        assert!(ended["t1_ns"].as_u64() >= ended["t0_ns"].as_u64());
    }
}
