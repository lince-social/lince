//! Samples come from the control owner and the frame that presented its answer.
//! Only a measured interval retains them. Summarize after closing the interval.
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static METER: Mutex<Vec<Reading>> = Mutex::new(Vec::new());

/// State of the actual solved reading, captured before the presentation request.
/// The voltage belongs to this reading even if the clock advances before the flip.
#[derive(Clone, Copy)]
pub(crate) struct Answer {
    pub volts: f64,
    pub simulation_ns: u64,
    pub steps: u64,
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

/// Read the ordinary bench display after the timed interval. Never turn on
/// an owner counter or retain arbitrary field text for the off cross-check.
pub(crate) fn displayed(w: &mut lince_content::world::World) -> Option<(Vec<u64>, Option<String>)> {
    let views = w.ext::<super::super::Sessions>()?.views.borrow().clone();
    let mut front = views.iter().filter(|v| {
        !v.gone.get() && v.is_attached() && !super::super::is_background(w, v.item)
    });
    let view = front.next()?;
    if front.next().is_some() {
        return None;
    }
    Some(view.shared(w)?.work.experiment.displayed_latencies())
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
        // A loaded 10 kΩ divider has 2 kΩ below 7.5 kΩ at 25%, then
        // 30/7 kΩ below 2.5 kΩ at 75%. Check the value of each actual frame.
        let expected = if n % 2 == 0 { 20. / 19. } else { 60. / 19. };
        let value = sample.answer;
        let age = value.and_then(|s| sample.presented?.1.checked_sub(s.due_ns?));
        let valid = value.is_some_and(|s| {
            (s.volts - expected).abs() <= 0.001 && age.is_some()
                && previous.is_none_or(|(t, steps)| s.simulation_ns >= t && s.steps >= steps)
        });
        if !valid || !ordered {
            first_divergence.get_or_insert(n + 1);
        }
        previous = value.map(|s| (s.simulation_ns, s.steps));
        raw.push(json!({
            "index": n + 1, "accepted_ns": start, "acknowledged_ns": sample.acknowledged,
            "written_ns": sample.presented.map(|p| p.0),
            "presented_ns": sample.presented.map(|p| p.1), "ms": ms,
            "expected_v": expected, "volts": value.map(|s| s.volts),
            "simulation_ns": value.map(|s| s.simulation_ns),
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

    #[test]
    fn both_builds_report_the_actual_display_series_and_refuse_mismatches() {
        let mut data = vec![15_000_000; 100];
        let mut row = json!({"instrumentation": "off"});
        compare_display(&mut row, &data, None);
        assert!(row["events"].is_null() && row["presses"].is_null());
        assert_eq!(row["meter"]["p95_ms"], 15.);
        assert_eq!(row["meter"]["passed"], true);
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
        let correct = entries[4].answer;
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
