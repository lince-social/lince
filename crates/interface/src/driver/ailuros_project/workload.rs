//! Ailuros's own workloads in the test report (`Performance.lingua`, "Give Ailuros its own
//! workload identifiers and counts in the test report").
//!
//! - **Its own identifiers.** [`WORKLOADS`] names each Ailuros workload of the Performance table;
//!   none is one of the ten Workspace workflows (`15.W01`–`15.W10`) or their scales, which stay as
//!   `super::super::workflow_record` keeps them.
//! - **The same interval and deadline accounting.** A case's `workload begin "id"` and `workload
//!   end "id"` bound a half-open interval with [`Accounting`], exactly as a recorded workflow is.
//! - **Counted at the owner.** The Castle counts its own published changes ([`event`], from
//!   `Shared::changed` or the direct session in `edits`) and its own jobs ([`job`], every
//!   dispatch of the composed runner and every local run). Each is one relaxed atomic add at
//!   the owner. Nothing scans the document or runs on a frame.
//! - **Aggregated at the boundaries, reported outside the timed path.** The counters are read once
//!   when an interval begins and once after it has ended, and the record is composed after its end
//!   was taken.
//! - **Instrumentation off as a cross-check.** `drive --instrumentation off` stops the counting:
//!   the same intervals are timed with no counter touched, and their counts say `null`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::driver::trials::Version;
use crate::driver::workflow_record::{Accounted, Accounting};

#[cfg(feature = "measure")]
pub(crate) mod frames;
pub(crate) mod edits;
pub(crate) mod meter;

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
    cpu_ms: f64,
    pub(crate) simulation_ns: Option<u64>,
    pub(crate) background: Option<Background>,
    pub(crate) room_origin: Option<u64>,
    presses: u64,
}

/// Snapshot at an interval boundary, read directly from the project the
/// background Castle owns. The observer must stay attached on both sides.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Background {
    copies: usize,
    edges: u64,
    least_edges: u64,
    most_edges: u64,
    timer_events: u64,
    simulated_ns: u64,
    backlog: usize,
    steps: u64,
    timers: u64,
    solvers: usize,
    running: bool,
    observed: bool,
}

pub(crate) fn background(w: &mut lince_content::world::World) -> Option<Background> {
    use lince_content::reactive::RtExt;
    let views = w.ext::<super::Sessions>()?.views.borrow().clone();
    let view = views.iter().find(|v| {
        !v.gone.get() && v.is_attached() && super::is_background(w, v.item)
    })?;
    let shared = view.shared(w)?;
    let room = shared.work.lamps.borrow();
    // Read each counter at the two boundaries only. A total can conceal a
    // stopped copy if another is emitting twice as often.
    let mut least_edges = u64::MAX;
    let mut most_edges = 0;
    for copy in 0..room.len() {
        let n = room.edges(copy)?;
        least_edges = least_edges.min(n);
        most_edges = most_edges.max(n);
    }
    Some(Background {
        copies: room.len(),
        edges: room.total_edges(),
        least_edges,
        most_edges,
        timer_events: room.events(),
        simulated_ns: room.elapsed_ns(),
        backlog: room.backlog(),
        steps: room.steps(),
        timers: room.live_timers(),
        solvers: room.solvers(),
        running: shared.work.paused_at.get().is_none() && shared.work.wake.get().is_some(),
        observed: w.peek(shared.work.edges) == Some(room.total_edges())
            && w.peek(shared.work.view_edges) == Some(room.total_edges()),
    })
}

pub(crate) fn mixed(start: Option<Background>, end: Option<Background>) -> Value {
    const HALF: u64 = 500_000_000;
    let steady = |room: Background| {
        // The 256 identical timers start together. A snapshot may land
        // between two of the scheduler's 64-event batches at one deadline.
        if room.copies != 256 || room.timers != 256 || room.solvers != 0
            || !room.running || !room.observed || room.backlog > room.copies
        {
            return false;
        }
        // A shared deadline can be partially delivered, but its remaining
        // copies must still be due. Disallow staggered or invented counts.
        let full = room.edges / 256;
        let part = (room.edges % 256) as usize;
        // The scheduler stops one nanosecond before an unfinished
        // deadline. The complete cycles must match this endpoint too,
        // even if an offset would cancel out of the measured duration.
        full == room.simulated_ns / HALF
            && (room.backlog == 0 || room.simulated_ns % HALF == HALF - 1)
            && room.timer_events == room.edges
            && room.least_edges == full
            && room.most_edges == full + u64::from(part != 0)
            && part.is_multiple_of(super::lamps::BATCH)
            && (room.backlog == (256 - part) % 256 || room.backlog == 256)
    };
    let pair = start.zip(end);
    let edges = pair.and_then(|(a, b)| b.edges.checked_sub(a.edges));
    let events = pair.and_then(|(a, b)| b.timer_events.checked_sub(a.timer_events));
    let simulated = pair.and_then(|(a, b)| b.simulated_ns.checked_sub(a.simulated_ns));
    let passed = pair.is_some_and(|(a, b)| {
        steady(a) && steady(b) && a.steps == b.steps
            && edges.is_some_and(|n| n > 0) && events == edges
            && simulated.is_some_and(|ns| {
                ns > 0 && b.least_edges >= a.least_edges && b.most_edges >= a.most_edges
            })
    });
    json!({
        "start": start, "end": end, "edges": edges, "timer_events": events,
        "sim_ns": simulated, "passed": passed,
    })
}

pub(crate) fn counting() -> bool {
    INSTRUMENTED.load(Ordering::Relaxed)
}

impl Begun {
    /// An independent count of scripted presses. A missing Stage trace for
    /// a press must fail the comparison even if other traces were complete.
    pub(crate) fn pressed(&mut self) {
        if self.counts.is_some() {
            self.presses += 1;
        }
    }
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
    if id == "ailuros.meter-response" && counts.is_some() {
        meter::start();
    }
    Ok(Begun {
        cpu_ms: super::super::run::cpu_ms(),
        simulation_ns: None,
        background: None,
        room_origin: None,
        presses: 0,
        counts,
        interval: Accounting::begin(),
    })
}

/// `workload end "id"`: the clock first, then the counters, then the record.
pub(crate) fn end(id: &str, begun: Begun) -> Value {
    let accounted = begun.interval.end();
    let now = counts();
    let cpu = super::super::run::cpu_ms();
    let mut row = record(id, &accounted, begun.counts, now);
    row["cpu_ms"] = json!((begun.cpu_ms > 0. && cpu >= begun.cpu_ms).then_some(cpu - begun.cpu_ms));
    row["presses"] = json!(begun.counts.map(|_| begun.presses));
    if id == "ailuros.meter-response" && begun.counts.is_some() {
        row["meter"] = meter::finish();
    }
    row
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
        // Session publications and lamp agenda deliveries have different
        // owners. The latter are read from the room at the clock boundary.
        "events": delta.map(|d| d.0),
        "event_source": "published session changes",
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

/// Check the interval ledger even when all the control assertions passed.
/// The null host exercises the script, but cannot qualify visible feedback.
/// With instrumentation disabled, use the ordinary callback counters and
/// the bench display. Neither requires the separate tracing hooks.
pub(crate) fn check(
    case: &crate::driver::case::Case,
    result: &mut Value,
    instrumented: bool,
    painted: bool,
) {
    check_version(case, result, instrumented, painted, Version::Candidate);
}

/// The parent selects the executable. A child with missing counters cannot
/// declare itself the baseline to bypass the current audit.
pub(crate) fn check_version(
    case: &crate::driver::case::Case,
    result: &mut Value,
    instrumented: bool,
    painted: bool,
    version: Version,
) {
    use crate::driver::case::Step;

    if result["passed"] != true {
        return;
    }
    let expected: Vec<_> = case.steps.iter().filter_map(|line| match &line.step {
        Step::Workload(id, false) => Some((id.as_str(), line.line)),
        _ => None,
    }).collect();
    if expected.is_empty() {
        return;
    }
    let rows = gathered(std::slice::from_ref(result));
    let mut gaps = Vec::new();
    let mut first = None;
    if rows.len() != expected.len() {
        gaps.push(format!("{} completed intervals, expected {}", rows.len(), expected.len()));
    }
    for (row, &(id, line)) in rows.iter().zip(&expected) {
        // Only a measurement belonging to this boundary can decide a failure.
        // Gaps still fail the run, but stay inconclusive in the verification tally.
        let mut decided = |requirement: &str| {
            if first.is_none() && row["workload"] == id && row["line"] == line {
                first = Some(json!({
                    "line": line, "step": format!("workload end \"{id}\""), "expected": requirement,
                }));
            }
        };
        if row["workload"] != id || row["line"] != line
            || row["ms"].as_f64().is_none_or(|ms| ms <= 0.)
            || row["cpu_ms"].as_f64().is_none()
            || row["instrumentation"] != if instrumented { "on" } else { "off" }
        {
            gaps.push(format!("{id} at line {line} lacks its interval or clock readings"));
        }
        let background = &row["background"];
        // Blink sleeps between transitions. At each boundary its last
        // completed wake can lag the foreground by up to one half-cycle.
        let progressed = background["sim_ns"].as_u64().is_some_and(|ns| {
            row["t0_ns"].as_u64().zip(row["t1_ns"].as_u64())
                .and_then(|(a, b)| b.checked_sub(a))
                .is_some_and(|wall| wall > 0 && ns.abs_diff(wall) <= 500_000_000)
        });
        if result["temperature"] == "mixed"
            && (background["passed"] != true || !progressed)
        {
            if background["start"].is_object()
                && background["end"].is_object()
                && (background["passed"] == false || !progressed)
            {
                decided("256 timed lamps advance during the foreground workload");
            }
            gaps.push(format!(
                "{id} needs an observed, advancing room of 256 timed lamps, edges {}, timers {}, simulated ns {}",
                background["edges"], background["timer_events"], background["sim_ns"]
            ));
        }
        if id == "ailuros.meter-response" && let Err(reason) = meter::verify(row, instrumented, version) {
            let meter = &row["meter"];
            let hundred = |xs: &Value| xs.as_array().is_some_and(|xs| xs.len() == 100);
            if meter["first_divergence"].is_number()
                || (hundred(&meter["samples"])
                    && (meter["p95_ms"].as_f64().is_some_and(|ms| ms >= 100.)
                        || (hundred(&meter["display_ns"]) && meter["display_agrees"] == false)))
            {
                decided("100 ordered loaded readings matching the display with p95 below 100 ms");
            }
            gaps.push(format!(
                "meter needs 100 distinct ordered loaded readings and p95 below 100 ms: {reason}, p95 {} ms, first divergence {}, display agrees {}, display refusal {}",
                meter["p95_ms"], meter["first_divergence"], meter["display_agrees"], meter["display_refusal"]
            ));
        }
        if id == "ailuros.room" {
            if row["sim_ns"] != 60_000_000_000u64 || (instrumented && row["jobs"] != 0) {
                if row["sim_ns"]
                    .as_u64()
                    .is_some_and(|ns| ns != 60_000_000_000)
                    || (instrumented && row["jobs"].as_u64().is_some_and(|jobs| jobs != 0))
                {
                    decided("60 simulated seconds and zero dispatched jobs");
                }
                gaps.push(format!(
                    "the timed room needs 60 simulated seconds and zero dispatched jobs, simulated ns {}, jobs {}",
                    row["sim_ns"], row["jobs"]
                ));
            }
            if instrumented && painted
                && (row["render"]["complete"] != true || row["render"]["gpu_complete"] != true)
            {
                gaps.push("the painted room needs Stage and GPU costs for every callback".into());
            }
        }
        if !instrumented {
            // Presentation callbacks are part of normal Stage accounting.
            // Disabling the detailed trace cannot excuse a missed deadline.
            if painted && id == "ailuros.workspace-interaction" {
                let timing = row["on_time"].as_u64().zip(row["late"].as_u64());
                let enough = timing.is_some_and(|(on, late)| {
                    let total = u128::from(on) + u128::from(late);
                    total >= 25 && u128::from(on) * 100 >= total * 99
                });
                if row["unknown"] != 0 || !enough {
                    if row["unknown"] == 0 && timing.is_some_and(|(on, late)| on > 0 || late > 0) {
                        decided("at least 99% on-time Workspace callbacks with tracing off");
                    }
                    gaps.push(format!(
                        "workspace needs at least 99% on-time callbacks even with tracing off, on time {}, late {}, unknown {}",
                        row["on_time"], row["late"], row["unknown"]
                    ));
                }
            }
            if !row["events"].is_null() || !row["jobs"].is_null() || !row["presses"].is_null() {
                decided("event, job and press counters off during the cross-check");
                gaps.push(format!("{id} at line {line} kept counters on during the cross-check"));
            }
            continue;
        }
        if !row["events"].is_u64() || !row["jobs"].is_u64() {
            gaps.push(format!("{id} at line {line} lacks its owner counts"));
        }
        // The 25 visits have the same owner counts on null and painted hosts.
        // A partial script can otherwise agree with its own shorter trace.
        if id == "ailuros.workspace-interaction" {
            if row["events"] != 175 || row["jobs"] != 0 || row["presses"] != 200 {
                if ["events", "jobs", "presses"].iter().all(|k| row[*k].is_u64()) {
                    decided("25 Workspace visits with 175 events, 200 presses and no jobs");
                }
                gaps.push(format!(
                    "expected 175 Workspace events, 200 presses and no jobs, observed {}, {} and {}",
                    row["events"], row["presses"], row["jobs"]
                ));
            }
            if painted && (row["render"]["complete"] != true
                || row["render"]["gpu_complete"] != true
                || row["frames"]["complete"] != true
                || row["frames"]["presses"].as_array().map(Vec::len) != Some(200))
            {
                gaps.push("the painted Workspace needs all 200 presented presses and Stage and GPU costs for every callback".into());
            }
        }
        if id == "ailuros.workspace-interaction" && painted && row["frames"]["passed"] != true {
            if row["frames"]["complete"] == true && row["frames"]["passed"] == false {
                decided(
                    "60 Hz, at least 99% on time, median Stage CPU at most 1 ms, press p95 at most 33 ms and no continuous redraw at rest",
                );
            }
            gaps.push(format!(
                "workspace needs a complete 60 Hz trace, on time {} (min 0.99), median Stage CPU {} ms (max 1), press p95 {} ms (max 33), continuous at rest {}, gaps {}",
                row["frames"]["on_time_fraction"], row["frames"]["stage_cpu_p50_ms"],
                row["frames"]["press_p95_ms"], row["frames"]["continuous_at_rest"], row["frames"]["open"]
            ));
        }
    }
    if !gaps.is_empty() {
        result["passed"] = json!(false);
        let mut failure = first.unwrap_or_else(|| json!({}));
        failure["file"] = json!(case.path);
        failure["reason"] = json!(gaps.join(" · "));
        result["failure"] = failure;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_requires_an_advancing_observed_timer_room() {
        let start = Background {
            copies: 256, edges: 0, steps: 25, timers: 256, solvers: 0, running: true, observed: true,
            least_edges: 0, most_edges: 0, simulated_ns: 100, timer_events: 0, backlog: 0,
        };
        let end = Background {
            edges: 256, timer_events: 256, least_edges: 1, most_edges: 1,
            simulated_ns: 500_000_100, ..start
        };
        assert_eq!(mixed(Some(start), Some(end))["sim_ns"], 500_000_000);
        let compare = |b| mixed(Some(start), Some(b))["passed"] == true;
        assert!(compare(end));
        assert!(!compare(start));
        assert!(compare(Background {
            edges: 64, timer_events: 64, least_edges: 0, backlog: 192,
            simulated_ns: 499_999_999, ..end
        }));
        assert!(!compare(Background { least_edges: 0, most_edges: 2, ..end }));
        assert!(!compare(Background {
            edges: 515, timer_events: 515, least_edges: 2, most_edges: 3,
            simulated_ns: 1_500_000_100, ..end
        }));
        assert!(!compare(Background {
            edges: 64, timer_events: 64, least_edges: 0, backlog: 0, ..end
        }));
        assert!(!compare(Background { simulated_ns: 25_000_000_100, ..end }));
        assert!(!compare(Background {
            edges: 12_800, timer_events: 12_800, least_edges: 50, most_edges: 50, ..end
        }));
        let measured = Background {
            edges: 12_800, timer_events: 12_800, least_edges: 50, most_edges: 50,
            simulated_ns: 25_000_000_100, ..end
        };
        assert!(compare(measured));
        assert!(compare(Background {
            edges: 12_864, timer_events: 12_864, most_edges: 51, backlog: 192,
            simulated_ns: 25_499_999_999, ..measured
        }));
        assert!(!compare(Background { timer_events: 257, ..end }));
        assert!(!compare(Background { backlog: 256, ..end }));
        assert_eq!(
            mixed(
                Some(Background { simulated_ns: 3_600_000_000_100, ..start }),
                Some(Background { simulated_ns: 3_600_500_000_100, ..end }),
            )["passed"],
            false
        );
        assert!(!compare(Background { simulated_ns: 100, ..end }));
        assert!(!compare(Background { steps: 26, ..end }));
        assert!(!compare(Background { timers: 255, ..end }));
        assert!(!compare(Background { observed: false, ..end }));
        assert!(!compare(Background { running: false, ..end }));
    }

    #[test]
    fn a_mixed_cross_check_keeps_the_room_and_drops_the_instrumentation() {
        let case = crate::driver::case::parse(
            "w.case",
            "workload begin \"ailuros.workspace-interaction\"\nworkload end \"ailuros.workspace-interaction\"",
        ).unwrap();
        let start = Background {
            copies: 256, edges: 0, steps: 0, timers: 256, solvers: 0, running: true, observed: true,
            least_edges: 0, most_edges: 0, simulated_ns: 0, timer_events: 0, backlog: 0,
        };
        let end = Background {
            edges: 256, timer_events: 256, least_edges: 1, most_edges: 1,
            simulated_ns: 500_000_000, ..start
        };
        let check_run = |room, events: Option<u64>, wall: u64| {
            let mut run = json!({
                "passed": true, "temperature": "mixed", "steps": [{"line": 2, "detail": {
                    "workload": "ailuros.workspace-interaction", "t0_ns": 0, "t1_ns": wall, "ms": wall as f64 / 1e6,
                    "cpu_ms": 4., "instrumentation": "off", "events": events,
                    "on_time": 99, "late": 1, "unknown": 0,
                    "background": mixed(Some(start), room)
                }}]
            });
            check(&case, &mut run, false, true);
            run["passed"] == true
        };
        assert!(check_run(Some(end), None, 500_000_000));
        assert!(!check_run(Some(end), None, 25_000_000_000));
        assert!(!check_run(Some(start), None, 500_000_000));
        assert!(!check_run(None, None, 500_000_000));
        assert!(!check_run(Some(end), Some(0), 500_000_000));
    }

    #[test]
    fn a_trace_free_workspace_still_needs_the_callback_deadline() {
        let case = crate::driver::case::parse(
            "w.case",
            "workload begin \"ailuros.workspace-interaction\"\nworkload end \"ailuros.workspace-interaction\"",
        ).unwrap();
        for (on, late, unknown, passed) in [
            (99, 1, 0, true), (850, 9, 0, false), (851, 8, 0, true),
            (0, 0, 0, false), (1, 0, 0, false), (100, 0, 1, false),
        ] {
            let mut run = json!({"passed":true, "steps":[{"line":2, "detail":{
                "workload":"ailuros.workspace-interaction", "t1_ns":10, "ms":8., "cpu_ms":4.,
                "instrumentation":"off", "on_time":on, "late":late, "unknown":unknown
            }}]});
            check(&case, &mut run, false, true);
            assert_eq!(run["passed"], passed, "{run}");
        }
    }

    #[test]
    fn a_painted_timed_room_needs_the_whole_minute_and_each_render_cost() {
        let case = crate::driver::case::parse(
            "r.case",
            "workload begin \"ailuros.room\"\nworkload end \"ailuros.room\"",
        ).unwrap();
        let valid = json!({"passed":true, "steps":[{"line":2, "detail":{
            "workload":"ailuros.room","t1_ns":10,"ms":8.,"cpu_ms":4.,
            "events":0,"jobs":0,"instrumentation":"on","sim_ns":60_000_000_000u64,
            "render":{"complete":true,"gpu_complete":true}
        }}]});
        for (field, value) in [
            ("jobs", json!(1)),
            ("sim_ns", json!(59_999_999_999u64)),
            ("render", json!({"complete":true,"gpu_complete":false})),
            ("render", Value::Null),
        ] {
            let mut run = valid.clone();
            run["steps"][0]["detail"][field] = value;
            check(&case, &mut run, true, true);
            assert_eq!(run["passed"], false, "{run}");
        }
        let mut run = valid;
        check(&case, &mut run, true, true);
        assert_eq!(run["passed"], true, "{run}");
    }

    #[test]
    fn a_script_that_finishes_without_presentation_evidence_does_not_qualify() {
        let case = crate::driver::case::parse(
            "w.case",
            "workload begin \"ailuros.workspace-interaction\"\nworkload end \"ailuros.workspace-interaction\"",
        ).unwrap();
        let mut run = json!({"passed":true, "steps":[]});
        check(&case, &mut run, true, true);
        assert_eq!(run["passed"], false);
        let activity = json!({"passed":true, "steps":[{"line":2,"detail":{
            "workload":"ailuros.workspace-interaction","t1_ns":10,"ms":8.,"cpu_ms":4.,
            "events":175,"presses":200,"jobs":0,"instrumentation":"on"
        }}]});
        let mut run = activity.clone();
        check(&case, &mut run, true, false);
        assert_eq!(run["passed"], true, "the unpainted script still checks correctness");
        check(&case, &mut run, true, true);
        assert_eq!(run["passed"], false);
        let mut run = activity.clone();
        run["steps"][0]["detail"]["frames"] = json!({"passed":true});
        check(&case, &mut run, true, true);
        assert_eq!(run["passed"], false, "a verdict alone supplies no frame evidence");
        let mut run = activity;
        let row = &mut run["steps"][0]["detail"];
        row["frames"] = json!({"passed":true,"complete":true,"presses":vec![json!({"ms":12.}); 200]});
        row["render"] = json!({"complete":true,"gpu_complete":true});
        for (key, value) in [
            ("events", json!(174)), ("presses", json!(199)), ("jobs", json!(1)),
            ("render", json!({"complete":true,"gpu_complete":false})),
            ("frames", json!({"complete":true,"passed":true,"presses":[]})),
        ] {
            let mut incomplete = run.clone();
            incomplete["steps"][0]["detail"][key] = value;
            check(&case, &mut incomplete, true, true);
            assert_eq!(incomplete["passed"], false, "invalid {key} passed");
        }
        check(&case, &mut run, true, true);
        assert_eq!(run["passed"], true);
        check(&case, &mut run, false, true);
        assert_eq!(run["passed"], false, "a cross-check cannot silently leave counters on");
    }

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
