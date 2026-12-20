//! Samples come from the control owner and the frame that presented its answer.
//! Only a measured interval retains them. Summarize after closing the interval.
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static METER: Mutex<Vec<Reading>> = Mutex::new(Vec::new());

struct Reading {
    accepted: u64,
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
            presented: None,
        });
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

fn summarize(samples: &[Reading]) -> Value {
    let mut elapsed = Vec::new();
    let mut last = None;
    let mut ordered = true;
    let mut raw = Vec::new();
    for (n, sample) in samples.iter().enumerate() {
        let start = sample.accepted;
        let mut ms = None;
        if let Some((written, shown)) = sample.presented {
            ordered &=
                start <= written && written <= shown && last.is_none_or(|prev| prev <= start);
            last = Some(shown);
            ms = Some(shown.saturating_sub(start) as f64 / 1e6);
            elapsed.extend(ms);
        }
        raw.push(json!({
            "index": n + 1, "accepted_ns": start, "written_ns": sample.presented.map(|p| p.0),
            "presented_ns": sample.presented.map(|p| p.1), "ms": ms,
        }));
    }
    let p95 = crate::driver::trials::rank95(&elapsed);
    json!({
        "accepted": samples.len(), "shown": elapsed.len(), "ordered": ordered,
        "p95_ms": p95, "samples": raw,
        "passed": ordered && samples.len() == 100 && elapsed.len() == 100
            && p95.is_some_and(|ms| ms < 100.),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_superseded_answer_cannot_pass_a_fast_meter() {
        let mut entries: Vec<_> = (1..=100)
            .map(|n| Reading {
                accepted: n * 200_000_000,
                presented: Some((n * 200_000_000 + 1, n * 201_000_000)),
            })
            .collect();
        let ok = summarize(&entries);
        assert_eq!(ok["p95_ms"], 95.);
        assert_eq!(ok["passed"], true);
        entries[97].presented = None;
        assert_eq!(summarize(&entries)["passed"], false);
        entries[97].presented = Some((19_600_000_001, 19_800_000_001));
        assert_eq!(summarize(&entries)["ordered"], false);
    }
}
