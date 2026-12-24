//! Samples come from the control owner and the frame that presented its answer.
//! Only a measured interval retains them. Summarize after closing the interval.
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::driver::trials::Version;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static METER: Mutex<Vec<Reading>> = Mutex::new(Vec::new());

/// State of the actual solved reading, captured before the presentation request.
/// The voltage belongs to this reading even if the clock advances before the flip.
#[derive(Clone, Copy)]
pub(crate) struct Answer {
    pub volts: f64,
    pub simulation_ns: u64,
    pub steps: u64,
    pub control_solves: u64,
    pub backlog_ns: u64,
    /// The wall instant represented by the simulated sample, if the run is paced.
    pub due_ns: Option<u64>,
}

struct Reading {
    accepted: u64,
    acknowledged: u64,
    answer: Option<Answer>,
    presented: Option<(u64, u64)>,
}

pub(super) fn start() {
    *METER.lock().unwrap() = Vec::with_capacity(100);
    ACTIVE.store(true, Ordering::Release);
}

pub(crate) fn accepted(at: u64) {
    if ACTIVE.load(Ordering::Acquire) {
        METER.lock().unwrap().push(Reading {
            accepted: at,
            acknowledged: lince_wire::now_ns(),
            answer: None,
            presented: None,
        });
    }
}

pub(crate) fn solved(at: u64, read: impl FnOnce() -> Answer) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let answer = read();
    if let Some(sample) = METER.lock().unwrap().iter_mut().rev().find(|r| r.accepted == at) {
        sample.answer = Some(answer);
    }
}

pub(crate) fn presented(at: u64, written: u64, time: u64) {
    if ACTIVE.load(Ordering::Acquire)
        && let Some(sample) = METER
            .lock()
            .unwrap()
            .iter_mut()
            .rev()
            .find(|r| r.accepted == at && r.presented.is_none())
    {
        sample.presented = Some((written, time));
    }
}

pub(super) fn finish() -> Value {
    ACTIVE.store(false, Ordering::Release);
    let samples = std::mem::take(&mut *METER.lock().unwrap());
    summarize(&samples)
}

/// Read only the foreground circuit. The optional Blink room has its own clock.
fn foreground(
    w: &mut lince_content::world::World,
) -> Option<std::rc::Rc<crate::driver::experiment::view::Bench>> {
    let views = w.ext::<super::super::Sessions>()?.views.borrow().clone();
    let mut front = views.iter().filter(|v| {
        !v.gone.get() && v.is_attached() && !super::super::is_background(w, v.item)
    });
    let view = front.next()?;
    if front.next().is_some() {
        return None;
    }
    Some(view.shared(w)?.work.experiment.clone())
}

pub(crate) fn simulation_ns(w: &mut lince_content::world::World) -> Option<u64> {
    Some(foreground(w)?.simulation_ns())
}

/// Read the clock before copying the display series. Both exist even with
/// the workload counters off. No per-frame sampling is needed.
pub(crate) fn displayed(
    w: &mut lince_content::world::World,
) -> Option<(u64, Vec<u64>, Option<String>)> {
    let bench = foreground(w)?;
    let now = bench.simulation_ns();
    let (samples, refusal) = bench.displayed_latencies();
    Some((now, samples, refusal))
}

/// Verify the audit against the values behind the on-screen verdict. In
/// the non-audited build the display alone provides the latency series.
pub(crate) fn compare_display(row: &mut Value, latencies: &[u64], refusal: Option<String>) {
    let ms: Vec<_> = latencies.iter().map(|&n| n as f64 / 1e6).collect();
    let p95 = crate::driver::trials::rank95(&ms);
    let complete = refusal.is_none() && ms.len() == 100 && p95.is_some_and(|t| t < 100.);
    if row["instrumentation"] == "off" {
        row["meter"] = json!({
            "source": "bench display", "samples": ms.iter().map(|v| json!({"ms": v})).collect::<Vec<_>>(),
            "p95_ms": p95, "passed": complete,
        });
    } else {
        let agrees = row["meter"]["samples"].as_array().is_some_and(|samples| {
            samples.len() == ms.len() && samples.iter().zip(&ms).all(|(s, &v)| s["ms"].as_f64() == Some(v))
        });
        let passed = row["meter"]["passed"] == true;
        row["meter"]["display_agrees"] = json!(agrees);
        row["meter"]["passed"] = json!(passed && agrees && complete);
    }
    row["meter"]["display_ns"] = json!(latencies);
    row["meter"]["display_refusal"] = json!(refusal);
}

// The loaded divider has 2 kΩ below 7.5 kΩ at 25%, then 30/7 kΩ
// below 2.5 kΩ at 75%. The first change is to 25%.
fn expected_volts(index: usize) -> f64 {
    if index.is_multiple_of(2) { 20. / 19. } else { 60. / 19. }
}

/// Check the evidence returned by each child process, including the baseline.
/// Recompute rank 95 from the display's integer times. Allow less than half
/// a nanosecond of rounding when reading the millisecond fields back from JSON.
pub(super) fn verify(row: &Value, instrumented: bool, version: Version) -> Result<(), &'static str> {
    let meter = &row["meter"];
    let matches_ns = |ms: &Value, ns: u64| {
        ms.as_f64().is_some_and(|v| (v * 1e6 - ns as f64).abs() < 0.5)
    };
    let (Some(display), Some(samples)) = (meter["display_ns"].as_array(), meter["samples"].as_array())
    else {
        return Err("missing display or sample series");
    };
    if display.len() != 100 || samples.len() != 100 || meter.get("display_refusal") != Some(&Value::Null) {
        return Err("incomplete or refused display series");
    }
    if instrumented && (meter["accepted"] != 100 || meter["shown"] != 100
        || meter["ordered"] != true || meter["display_agrees"] != true
        || meter.get("first_divergence") != Some(&Value::Null))
    {
        return Err("incomplete or divergent meter audit");
    }
    let mut times = [0u64; 100];
    let mut previous = row["t0_ns"].as_u64().ok_or("missing meter start")?;
    let end = row["t1_ns"].as_u64().ok_or("missing meter end")?;
    if previous >= end {
        return Err("empty meter interval");
    }
    // The frozen comparison predates the interval readings. Never invent a
    // duration for it or accept partially recorded endpoints on either side.
    let (mut simulation, simulation_end) = if version == Version::Baseline
        && row.get("sim_start_ns").is_none()
        && row.get("sim_end_ns").is_none()
        && row["sim_ns"].is_null()
    {
        (0, u64::MAX)
    } else {
        let from = row["sim_start_ns"].as_u64().ok_or("missing simulation start")?;
        let to = row["sim_end_ns"].as_u64().ok_or("missing simulation end")?;
        if to <= from || row["sim_ns"].as_u64() != Some(to - from) {
            return Err("inconsistent meter simulation interval");
        }
        (from, to)
    };
    let mut steps = 0;
    let mut origin = None;
    // The recipe waits for each presentation before entering the next setting.
    // Even without counters the 100 disjoint waits must fit in the interval.
    let mut remaining = end - previous;
    let require_solves = version == Version::Candidate
        || samples.iter().any(|s| s.get("control_solves").is_some());
    let mut solves: Option<u64> = None;
    for (i, (shown, sample)) in display.iter().zip(samples).enumerate() {
        let ns = shown.as_u64().ok_or("missing displayed latency")?;
        if ns == 0 || ns >= remaining {
            return Err("display waits cannot fit in the meter interval");
        }
        remaining -= ns;
        if !matches_ns(&sample["ms"], ns) {
            return Err("sample differs from the display");
        }
        times[i] = ns;
        if !instrumented {
            continue;
        }
        let time = |key: &str| sample[key].as_u64().ok_or("missing audited counter or timestamp");
        let accepted = time("accepted_ns")?;
        let acknowledged = time("acknowledged_ns")?;
        let written = time("written_ns")?;
        let presented = time("presented_ns")?;
        let now = time("simulation_ns")?;
        let solved = time("solver_steps")?;
        // The continuously running divider has a single wall-to-simulation
        // offset. The value already existed when the meter text was written.
        let due = presented.checked_sub(time("displayed_age_ns")?)
            .ok_or("impossible displayed age")?;
        let offset = i128::from(due) - i128::from(now);
        if due > written || origin.replace(offset).is_some_and(|prior| prior != offset) {
            return Err("displayed age disagrees with the simulation clock");
        }
        // The frozen comparison predates group counts. Once recorded, require
        // them on every sample, including the last one beyond the p95 rank.
        if require_solves {
            let count = time("control_solves")?;
            if count == 0 || solves.replace(count).is_some_and(|prior| prior.checked_add(1) != Some(count)) {
                return Err("expected one group solve per knob change");
            }
        }
        if time("index")? != i as u64 + 1 || previous > accepted || accepted > acknowledged
            || acknowledged > written || written > presented || presented >= end
            || presented - accepted != ns || now < simulation || now > simulation_end || solved < steps
            || !sample["backlog_ns"].is_u64()
            || sample["expected_v"].as_f64().is_none_or(|v| (v - expected_volts(i)).abs() > 1e-12)
            || sample["volts"].as_f64().is_none_or(|v| (v - expected_volts(i)).abs() > 0.001)
        {
            return Err("out-of-order or incorrect audited reading");
        }
        previous = presented;
        simulation = now;
        steps = solved;
    }
    times.sort_unstable();
    if times[94] >= 100_000_000 || !matches_ns(&meter["p95_ms"], times[94]) || meter["passed"] != true {
        return Err("missing, inconsistent or failing p95 verdict");
    }
    Ok(())
}

fn summarize(samples: &[Reading]) -> Value {
    let mut elapsed = Vec::new();
    let mut last = None;
    let mut ordered = true;
    let mut raw = Vec::new();
    let mut previous = None;
    let mut first_divergence = None;
    for (n, sample) in samples.iter().enumerate() {
        let start = sample.accepted;
        let mut ms = None;
        if let Some((written, shown)) = sample.presented {
            ordered &=
                start <= sample.acknowledged && sample.acknowledged <= written
                    && written <= shown && last.is_none_or(|prev| prev <= start);
            last = Some(shown);
            ms = Some(shown.saturating_sub(start) as f64 / 1e6);
            elapsed.extend(ms);
        }
        let expected = expected_volts(n);
        let value = sample.answer;
        let age = value.and_then(|s| sample.presented?.1.checked_sub(s.due_ns?));
        let valid = value.is_some_and(|s| {
            (s.volts - expected).abs() <= 0.001 && age.is_some()
                && s.control_solves > 0
                && previous.is_none_or(|(t, steps, solves): (u64, u64, u64)| {
                    s.simulation_ns >= t && s.steps >= steps
                        && solves.checked_add(1) == Some(s.control_solves)
                })
        });
        if !valid || !ordered {
            first_divergence.get_or_insert(n + 1);
        }
        previous = value.map(|s| (s.simulation_ns, s.steps, s.control_solves));
        raw.push(json!({
            "index": n + 1, "accepted_ns": start, "acknowledged_ns": sample.acknowledged,
            "written_ns": sample.presented.map(|p| p.0),
            "presented_ns": sample.presented.map(|p| p.1), "ms": ms,
            "expected_v": expected, "volts": value.map(|s| s.volts),
            "simulation_ns": value.map(|s| s.simulation_ns),
            "control_solves": value.map(|s| s.control_solves),
            "solver_steps": value.map(|s| s.steps), "backlog_ns": value.map(|s| s.backlog_ns),
            "displayed_age_ns": age,
        }));
    }
    let p95 = crate::driver::trials::rank95(&elapsed);
    json!({
        "accepted": samples.len(), "shown": elapsed.len(), "ordered": ordered,
        "p95_ms": p95, "samples": raw,
        "first_divergence": first_divergence,
        "passed": first_divergence.is_none() && ordered && samples.len() == 100 && elapsed.len() == 100
            && p95.is_some_and(|ms| ms < 100.),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify_candidate(row: &Value, instrumented: bool) -> Result<(), &'static str> {
        verify(row, instrumented, Version::Candidate)
    }

    #[test]
    fn both_builds_report_the_actual_display_series_and_refuse_mismatches() {
        let mut data = vec![15_000_000; 100];
        let mut row = json!({
            "instrumentation": "off", "t0_ns": 1, "t1_ns": 2_000_000_000,
            "sim_start_ns": 20, "sim_end_ns": 1_900_000_020, "sim_ns": 1_900_000_000
        });
        compare_display(&mut row, &data, None);
        assert!(row["events"].is_null() && row["presses"].is_null());
        assert_eq!(row["meter"]["p95_ms"], 15.);
        assert_eq!(row["meter"]["passed"], true);
        assert_eq!(verify_candidate(&row, false), Ok(()));
        assert!(verify_candidate(&row, true).is_err());
        let mut changed = row.clone();
        changed["t1_ns"] = json!(1_500_000_001);
        assert!(verify_candidate(&changed, false).is_err(), "the last flip must precede the end");
        let mut corrupted = data.clone();
        for impossible in [0, u64::MAX] {
            corrupted[99] = impossible;
            let mut short = row.clone();
            compare_display(&mut short, &corrupted, None);
            assert!(verify_candidate(&short, false).is_err(), "a fast p95 cannot excuse an impossible wait");
        }
        changed = row.clone();
        changed["meter"]["display_ns"][0] = json!(15_000_001);
        assert!(verify_candidate(&changed, false).is_err());
        let mut boundary = vec![15_000_000; 100];
        boundary[..6].fill(100_000_000);
        compare_display(&mut changed, &boundary, None);
        changed["meter"]["passed"] = json!(true);
        assert!(verify_candidate(&changed, false).is_err(), "100 ms is outside the target");
        row["instrumentation"] = json!("on");
        compare_display(&mut row, &data, None);
        assert_eq!(row["meter"]["display_agrees"], true);
        data[6] += 1;
        compare_display(&mut row, &data, None);
        assert_eq!(row["meter"]["passed"], false);
        row["instrumentation"] = json!("off");
        compare_display(&mut row, &data, Some("superseded".into()));
        assert_eq!(row["meter"]["passed"], false);
    }

    #[test]
    fn a_missing_or_superseded_answer_cannot_pass_a_fast_meter() {
        let mut entries: Vec<_> = (1..=100)
            .map(|n| Reading {
                accepted: n * 200_000_000,
                acknowledged: n * 200_000_000 + 1,
                answer: Some(Answer {
                    volts: if n % 2 == 1 { 1.052632 } else { 3.157895 },
                    simulation_ns: n * 200_000_000,
                    steps: 3 * n,
                    control_solves: n,
                    backlog_ns: 800,
                    due_ns: Some(n * 200_000_000 - 800),
                }),
                presented: Some((n * 200_000_000 + 2, n * 201_000_000)),
            })
            .collect();
        let ok = summarize(&entries);
        assert_eq!(ok["p95_ms"], 95.);
        assert_eq!(ok["passed"], true);
        assert_eq!(ok["samples"][94]["displayed_age_ns"], 95_000_800);
        let mut row = json!({
            "instrumentation": "on", "meter": ok, "t0_ns": 200_000_000, "t1_ns": 20_100_000_001u64,
            "sim_start_ns": 100_000_000, "sim_end_ns": 20_000_000_000u64, "sim_ns": 19_900_000_000u64
        });
        let display: Vec<u64> = (1..=100).map(|n| n * 1_000_000).collect();
        compare_display(&mut row, &display, None);
        assert_eq!(verify_candidate(&row, true), Ok(()));
        for (start, end, duration) in [
            (200_000_001u64, 20_000_000_000u64, 19_799_999_999u64),
            (100_000_000, 19_999_999_999, 19_899_999_999),
            (100_000_000, 20_000_000_000, 1),
            (200, 100, 0),
        ] {
            let mut changed = row.clone();
            changed["sim_start_ns"] = json!(start);
            changed["sim_end_ns"] = json!(end);
            changed["sim_ns"] = json!(duration);
            assert!(verify_candidate(&changed, true).is_err());
        }
        let mut missing = row.clone();
        for key in ["sim_start_ns", "sim_end_ns", "sim_ns"] {
            missing.as_object_mut().unwrap().remove(key);
            assert!(verify_candidate(&missing, true).is_err());
        }
        assert_eq!(verify(&missing, true, Version::Baseline), Ok(()));
        let mut missing = row.clone();
        for sample in missing["meter"]["samples"].as_array_mut().unwrap() {
            sample.as_object_mut().unwrap().remove("control_solves");
        }
        assert!(verify_candidate(&missing, true).is_err());
        assert_eq!(verify(&missing, true, Version::Baseline), Ok(()));
        missing["meter"]["samples"][0]["control_solves"] = json!(1);
        assert!(verify(&missing, true, Version::Baseline).is_err());
        for key in ["samples", "display_ns", "shown", "p95_ms", "display_agrees"] {
            let mut incomplete = row.clone();
            incomplete["meter"].as_object_mut().unwrap().remove(key);
            assert!(verify_candidate(&incomplete, true).is_err(), "missing {key}");
        }
        for (key, value) in [
            ("volts", json!(3.157895)), ("written_ns", json!(0)), ("solver_steps", json!(0)),
            ("expected_v", json!(0.)), ("displayed_age_ns", json!(5_000_801)),
            ("simulation_ns", json!(1_000_000_001)), ("control_solves", json!(4)),
            ("presented_ns", json!(1_005_000_001)), ("index", json!(4)), ("ms", json!(4.)),
        ] {
            let mut changed = row.clone();
            changed["meter"]["samples"][4][key] = value;
            assert!(verify_candidate(&changed, true).is_err(), "changed {key}");
        }
        row["t1_ns"] = json!(20_100_000_000u64);
        assert!(verify_candidate(&row, true).is_err(), "the end is exclusive");
        let correct = entries[4].answer;
        entries[4].answer.as_mut().unwrap().control_solves = 4;
        assert_eq!(summarize(&entries)["passed"], false);
        entries[4].answer = correct;
        entries[4].answer.as_mut().unwrap().volts = 3.157895;
        let wrong = summarize(&entries);
        assert_eq!(wrong["passed"], false);
        assert_eq!(wrong["first_divergence"], 5);
        entries[4].answer.as_mut().unwrap().volts = 1.052632;
        entries[4].answer.as_mut().unwrap().steps = 0;
        assert_eq!(summarize(&entries)["passed"], false);
        entries[4].answer = correct;
        entries[97].presented = None;
        assert_eq!(summarize(&entries)["passed"], false);
        entries[97].presented = Some((19_600_000_001, 19_800_000_001));
        assert_eq!(summarize(&entries)["ordered"], false);
    }
}
