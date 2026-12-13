//! Per-output evidence for an explicit measurement record. A presentation callback
//! is an attempt, not a distinct deadline. Count gaps only within continuous motion:
//! an idle workspace on a second display can go minutes without submitting a frame.

use std::collections::BTreeMap;

use lince_stage::measure::{FrameRec, quantile};
use lince_stage::stage::StageReport;
use serde_json::{Value, json};

use super::measure::Phase;

#[derive(Default)]
struct Target {
    shown: bool,
    on_time: bool,
    continuous: bool,
}

// Round once per continuous span, as in the Stage proof. Rounding every interval
// independently accumulates clock jitter. Both endpoint targets are already counted.
fn missing(targets: &BTreeMap<u64, Target>, period: u64) -> u64 {
    let mut start = None;
    let mut intervals = 0;
    let mut skipped = 0;
    let mut records = targets.iter().peekable();
    while let Some((&at, target)) = records.next() {
        let first = *start.get_or_insert(at);
        if !target.continuous || records.peek().is_none() {
            let elapsed = at - first;
            let periods = elapsed.saturating_add(period / 2) / period;
            skipped += periods.saturating_sub(intervals);
            start = None;
            intervals = 0;
        } else {
            intervals += 1;
        }
    }
    skipped
}

fn phase_record(
    frames: &[FrameRec],
    total: Option<u64>,
    period: u64,
    phase: &Phase,
    uninterrupted: bool,
) -> Value {
    let range = phase.start..phase.end;
    let retained = frames.len() as u64;
    // A ring that wrapped before this interval can still cover the entire interval.
    let history = total.is_some_and(|n| {
        n == retained
            || (n > retained
                && frames
                    .first()
                    .is_some_and(|f| f.t_latch < phase.start && f.target_vblank < phase.start))
    });
    let mut cpu = Vec::new();
    let mut targets = BTreeMap::<u64, Target>::new();
    for frame in frames {
        if range.contains(&frame.t_latch) {
            cpu.push(u64::from(frame.cpu_ns));
        }
        if frame.target_vblank != 0 && range.contains(&frame.target_vblank) {
            let target = targets.entry(frame.target_vblank).or_default();
            target.shown |= frame.t_presented != 0;
            target.on_time |= frame.t_presented != 0 && !frame.late;
            // The last attempt at this target determines whether motion continued.
            target.continuous = frame.continuous;
        }
    }
    let unknown = targets.values().filter(|t| !t.shown).count();
    let met = targets.values().filter(|t| t.on_time).count();
    let complete = history && uninterrupted && !range.is_empty();
    let median =
        (complete && !cpu.is_empty() && !cpu.contains(&0)).then(|| quantile(&mut cpu, 0.5));
    // Only these scripts drive view 0 for the entire interval. The other
    // display can legitimately be idle. In a mixed session report gaps between
    // observed targets without pretending to know the entire demand interval.
    let sweep =
        matches!(phase.name, "pan" | "images pan") && frames.first().is_some_and(|r| r.output == 0);
    let valid = complete && period > 0 && !targets.is_empty() && unknown == 0;
    let due = (valid && sweep).then(|| {
        lince_stage::proof::scenarios::deadline_counts(frames, phase.start, phase.end, period).1
    });
    let gaps = valid.then(|| match due {
        Some(n) => n.saturating_sub(targets.len() as u64),
        None => missing(&targets, period),
    });
    json!({
        "phase": phase.name, "start_ns": phase.start, "end_ns": phase.end,
        "frame_history_complete": history, "latched": cpu.len(), "stage_cpu_p50_ns": median,
        "distinct_targets": targets.len(), "targets_on_time": met,
        "targets_without_presentation": unknown, "skipped_during_motion": gaps,
        "frames_due": due,
    })
}

pub(super) fn record(
    report: &StageReport,
    phases: &[Phase],
    physical: bool,
    interrupted: bool,
) -> Value {
    let uninterrupted = !interrupted
        && (!physical
            || (report.host["host"]["pauses"].as_u64() == Some(0)
                && report.host["host"]["hotplugs"].as_u64() == Some(0)));
    let outputs: Vec<_> = report.outputs.iter().enumerate().map(|(index, display)| {
        let frames = report.frames.get(index).map_or(&[][..], Vec::as_slice);
        let total = report.frame_totals.get(index).copied();
        let summaries: Vec<_> = phases.iter().map(|p|
            phase_record(frames, total, display.period_ns, p, uninterrupted)
        ).collect();
        json!({
            "index": index, "name": display.name, "width": display.width, "height": display.height,
            "scale": display.scale, "period_ns": display.period_ns,
            "frames_total": total, "phases": summaries, "frames": frames,
        })
    }).collect();
    json!({"physical": physical, "uninterrupted": uninterrupted, "outputs": outputs})
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHASE: Phase = Phase {
        name: "session",
        start: 100,
        end: 300,
    };

    fn frame(at: u64, continuous: bool) -> FrameRec {
        FrameRec {
            t_latch: at - 1,
            target_vblank: at,
            t_presented: at,
            cpu_ns: 1_000_001,
            continuous,
            ..Default::default()
        }
    }

    #[test]
    fn count_a_target_once_and_skip_only_inside_continuous_runs() {
        let frames = [
            FrameRec {
                late: true,
                ..frame(100, false)
            },
            frame(100, true),
            frame(130, false),
            frame(200, true),
            frame(210, true),
            frame(220, false),
            frame(300, false),
        ];
        let rec = phase_record(&frames, Some(7), 10, &PHASE, true);
        assert_eq!(rec["distinct_targets"], 5);
        assert_eq!(rec["targets_on_time"], 5);
        assert_eq!(rec["skipped_during_motion"], 2);
        assert!(rec["frames_due"].is_null());
        // Latches and presentation targets belong to separate half-open intervals.
        assert_eq!(rec["latched"], 5);
        assert_eq!(rec["stage_cpu_p50_ns"], 1_000_001);
    }

    #[test]
    fn pan_includes_stalls_at_both_ends_only_on_the_driven_display() {
        let pan = Phase {
            name: "pan",
            ..PHASE
        };
        let mut frames = [frame(120, true), frame(130, true)];
        let rec = phase_record(&frames, Some(2), 10, &pan, true);
        assert_eq!(rec["targets_on_time"], 2);
        assert_eq!(rec["frames_due"], 20);
        assert_eq!(rec["skipped_during_motion"], 18);
        for f in &mut frames {
            f.output = 1;
            f.continuous = false;
        }
        let second = phase_record(&frames, Some(2), 10, &pan, true);
        assert!(second["frames_due"].is_null());
        assert_eq!(second["skipped_during_motion"], 0);
    }

    #[test]
    fn do_not_grade_a_truncated_or_interrupted_interval() {
        let frames = [frame(120, true), frame(130, false)];
        for (total, uninterrupted) in [(None, true), (Some(3), true), (Some(2), false)] {
            let rec = phase_record(&frames, total, 10, &PHASE, uninterrupted);
            assert!(rec["skipped_during_motion"].is_null());
            assert!(rec["stage_cpu_p50_ns"].is_null());
        }
        let retained = [frame(90, false), frames[0], frames[1]];
        let rec = phase_record(&retained, Some(8_500), 10, &PHASE, true);
        assert_eq!(rec["skipped_during_motion"], 0);
    }

    #[test]
    fn idle_and_missing_samples_supply_no_timing_result() {
        let rec = phase_record(&[], Some(0), 10, &PHASE, true);
        assert!(rec["skipped_during_motion"].is_null());
        assert!(rec["stage_cpu_p50_ns"].is_null());
        let frames = [FrameRec {
            t_presented: 0,
            cpu_ns: 0,
            ..frame(110, false)
        }];
        let rec = phase_record(&frames, Some(1), 10, &PHASE, true);
        assert_eq!(rec["targets_without_presentation"], 1);
        assert_eq!(rec["targets_on_time"], 0);
        assert!(rec["skipped_during_motion"].is_null());
        assert!(rec["stage_cpu_p50_ns"].is_null());
    }
}
