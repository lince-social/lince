//! Paired trials of two versions over one measured workload (`Performance.lingua`, "Run each
//! compared workload five times in paired trials").
//!
//! - **Paired and alternating.** Trial `t` runs both versions back to back: the candidate first
//!   when `t` is even, the baseline first when it is odd ([`order`]). Each run is a fresh process
//!   in a case folder of its own, and each version keeps a scratch profile of its own.
//! - **Every sample kept.** A run's figures ([`figures`]) keep its raw phases beside the totals.
//!   Each version's summary ([`summary`]) keeps every run, the median and the worst run, and
//!   every failure.
//! - **Latency per run.** Meter and workspace latency come from the individual presentations.
//!   Other workloads report phase durations. A missing presentation never becomes a phase sample.
//!   Its p95 is the sorted observation at rank `ceil(0.95 × n)`, counted from one ([`rank95`]),
//!   computed separately for each run and never pooled.
//! - **Failures are failures.** A run with no result, one stopped at its time limit, or one whose
//!   case failed is a failure of that run. Correctness and the case's hard limits stay per run.
//! - **Medians compared.** Throughput and CPU time are compared by their medians ([`compare`]).
//! - **Repeated, never replaced.** A comparison with a failure, a missing figure or noisy samples
//!   is run again ([`paired`]); every earlier attempt stays in the report.

use serde_json::{Value, json};

mod authoring;

/// Trials per compared workload, unless `drive --trials` says otherwise.
pub const TRIALS: usize = 5;

/// Further attempts after a noisy or incomplete comparison.
pub const REPEATS: usize = 1;

/// A busy host can spoil several consecutive series. A complete retry can
/// also expose a different operation that needs confirmation. Every attempt
/// still takes all five pairs and must meet the same spread limit.
/// Allow up to eight complete series including the separate confirmation.
/// This budget cannot retry a missing result or waive a repeated increase.
const NOISE_RETRIES: usize = 6;

/// The spread, relative to the median, past which a version's CPU or throughput samples are noisy:
/// `(max − min) / median`.
pub const NOISE: f64 = 0.10;

/// Which version a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// This build: the program running the comparison.
    Candidate,
    /// The other build, named by `drive --baseline`.
    Baseline,
}

impl Version {
    pub fn word(self) -> &'static str {
        match self {
            Version::Candidate => "candidate",
            Version::Baseline => "baseline",
        }
    }
}

/// The order of trial `t`: the candidate first on even trials, the baseline first on odd ones.
pub fn order(trial: usize) -> [Version; 2] {
    if trial % 2 == 0 {
        [Version::Candidate, Version::Baseline]
    } else {
        [Version::Baseline, Version::Candidate]
    }
}

/// The sorted observation at rank `ceil(0.95 × n)`, counted from one. `None` with no observation.
pub fn rank95(samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (0.95 * sorted.len() as f64).ceil() as usize;
    Some(sorted[rank.clamp(1, sorted.len()) - 1])
}

/// The median: the middle observation, or the mean of the middle two. `None` with none.
pub fn median(samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    Some(if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.
    })
}

/// One run's figures from its case result: whether it completed and passed, its raw phases, its
/// CPU, wall and simulated totals over the measured phases, its own latency p95 and throughput.
pub fn figures(version: Version, trial: usize, position: usize, result: &Value) -> Value {
    let phases = super::cost::phases(std::slice::from_ref(result));
    let measured: Vec<&Value> = phases
        .iter()
        .filter(|p| p["baseline"] != json!(true))
        .collect();
    let total = |key: &str| -> Option<f64> {
        if measured.is_empty() {
            return None;
        }
        measured.iter().map(|p| p[key].as_f64()).sum()
    };
    let intervals = super::ailuros_project::workload::gathered(std::slice::from_ref(result));
    // Keep sub-operation measurements for both executables and every
    // attempt. Only the first candidate's full UI steps are retained above.
    let observations: Vec<_> = result["steps"].as_array().into_iter().flatten()
        .map(|s| &s["detail"])
        .filter(|d| d["sample_for"].is_string())
        .collect();
    let mut latencies = Vec::new();
    let mut source = "phase";
    let mut meter_readings = None;
    let (mut cpu, mut elapsed, mut sim) = (total("cpu_ms"), total("elapsed_ms"), total("sim_ms"));
    for interval in &intervals {
        let samples = match interval["workload"].as_str() {
            Some("ailuros.meter-response") => {
                source = "accepted input to presented reading";
                sim = interval["sim_ns"].as_u64().map(|ns| ns as f64 / 1e6);
                let readings = &interval["meter"]["samples"];
                meter_readings = Some(readings.as_array().map_or(0, Vec::len));
                readings
            }
            Some("ailuros.workspace-interaction") => {
                source = "Stage press to presented feedback";
                &interval["frames"]["presses"]
            }
            _ => continue,
        };
        // Exclude trace collection, sorting and report generation from the
        // duration. The phase still supplies the enclosing memory peak.
        cpu = interval["cpu_ms"].as_f64();
        elapsed = interval["ms"].as_f64();
        latencies.extend(samples.as_array().into_iter().flatten().filter_map(|s| s["ms"].as_f64()));
    }
    if source == "phase" {
        latencies.extend(measured.iter().filter_map(|p| p["elapsed_ms"].as_f64()));
    }
    // A peak is comparable only if every phase supplied it. A resident
    // process high water cannot substitute for a peak of live allocations.
    let peak = |key: &str| -> Option<u64> {
        measured.iter().map(|p| p[key].as_u64()).collect::<Option<Vec<_>>>()?
            .into_iter().max()
    };
    // The meter runs at wall speed. Its workload is 100 presented changes,
    // so faster runs finish in less simulated time too. Compare the same
    // work on both executables even when only one records the circuit clock.
    let throughput = match (meter_readings, sim, elapsed) {
        (Some(n), _, Some(wall)) if n > 0 && wall > 0. => {
            json!({ "value": n as f64 * 1e3 / wall, "unit": "readings per wall s" })
        }
        (None, Some(sim), Some(wall)) if sim > 0. && wall > 0. => {
            json!({ "value": sim / wall, "unit": "simulated s per wall s" })
        }
        (None, _, Some(wall)) if wall > 0. => {
            json!({ "value": measured.len() as f64 / (wall / 1e3), "unit": "measured phases per wall s" })
        }
        _ => Value::Null,
    };
    let reason = result
        .pointer("/failure/reason")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let completed = result.get("steps").is_some();
    let timed_out = reason
        .as_deref()
        .is_some_and(|r| r.contains("took longer than") || r.contains("past its time limit"));
    let passed = result["passed"] == json!(true) && completed && !timed_out;
    let failure = if passed {
        None
    } else if timed_out {
        Some(format!("timeout: {}", reason.as_deref().unwrap_or_default()))
    } else if !completed {
        Some(format!(
            "missing completion: {}",
            reason.as_deref().unwrap_or("the run left no result")
        ))
    } else {
        Some(reason.unwrap_or_else(|| "the case did not pass".to_owned()))
    };
    json!({
        "version": version.word(),
        "trial": trial,
        "position": position,
        "passed": passed,
        "failure": failure,
        "cpu_ms": cpu,
        "elapsed_ms": elapsed,
        "sim_ms": sim,
        "rust_peak_bytes": peak("rust_peak_bytes"),
        "peak_resident_kib": peak("peak_kib"),
        "measurement": result["measurement"],
        "temperature": result["temperature"],
        "cache_state": result["cache_state"],
        "workloads": intervals,
        "observations": observations,
        "latency_source": source,
        "latency_ms": latencies,
        "latency_p95_ms": rank95(&latencies),
        "latency_rank": (!latencies.is_empty())
            .then(|| (0.95 * latencies.len() as f64).ceil() as usize),
        "throughput": throughput,
        "phases": phases,
        "directory": result["directory"],
    })
}

/// One version's runs: every run, the medians and the worst run for CPU, throughput and latency
/// p95, and every failure.
pub fn summary(runs: &[Value]) -> Value {
    let all = |f: &dyn Fn(&Value) -> Option<f64>| -> Vec<f64> { runs.iter().filter_map(f).collect() };
    let cpu = all(&|r| r["cpu_ms"].as_f64());
    let elapsed = all(&|r| r["elapsed_ms"].as_f64());
    let heap = all(&|r| r["rust_peak_bytes"].as_f64());
    let rss = all(&|r| r["peak_resident_kib"].as_f64());
    let throughput = all(&|r| r.pointer("/throughput/value").and_then(Value::as_f64));
    let p95 = all(&|r| r["latency_p95_ms"].as_f64());
    let worst = |samples: &[f64], higher_is_worse: bool| {
        samples.iter().copied().reduce(|a, b| {
            if (b > a) == higher_is_worse { b } else { a }
        })
    };
    let failures: Vec<Value> = runs
        .iter()
        .filter(|r| r["passed"] != json!(true))
        .map(|r| json!({ "trial": r["trial"], "failure": r["failure"] }))
        .collect();
    json!({
        "runs": runs,
        "authoring": authoring::summary(runs),
        "cpu_ms": { "samples": cpu, "median": median(&cpu), "worst": worst(&cpu, true) },
        "elapsed_ms": { "samples": elapsed, "median": median(&elapsed), "worst": worst(&elapsed, true) },
        "rust_peak_bytes": { "samples": heap, "median": median(&heap), "worst": worst(&heap, true) },
        "peak_resident_kib": { "samples": rss, "median": median(&rss), "worst": worst(&rss, true) },
        "throughput": {
            "samples": throughput,
            "median": median(&throughput),
            "worst": worst(&throughput, false),
            "unit": runs.iter().find_map(|r| r.pointer("/throughput/unit").cloned()),
        },
        "latency_p95_ms": { "per_run": p95, "median": median(&p95), "worst": worst(&p95, true) },
        "failures": failures,
    })
}

/// Whether `samples` spread past [`NOISE`] of their median.
fn noisy(samples: &[f64]) -> bool {
    let (Some(m), Some(lo), Some(hi)) = (
        median(samples),
        samples.iter().copied().reduce(f64::min),
        samples.iter().copied().reduce(f64::max),
    ) else {
        return false;
    };
    m > 0. && (hi - lo) / m > NOISE
}

/// The candidate against the baseline by medians, `compared` or `repeat` with every reason.
pub fn compare(candidate: &Value, baseline: &Value, trials: usize) -> Value {
    let mut repeat: Vec<String> = Vec::new();
    let mut unstable = Vec::new();
    let audited = [candidate, baseline].iter().any(|s| {
        s["runs"].as_array().into_iter().flatten().any(|r| r["measurement"]["heap_audit"] == true)
            || s["rust_peak_bytes"]["samples"].as_array().is_some_and(|v| !v.is_empty())
    });
    let same_units = candidate["throughput"]["unit"] == baseline["throughput"]["unit"];
    if !same_units {
        repeat.push("different throughput units".to_owned());
    }
    let expected = &candidate["runs"][0]["measurement"];
    let detail = authoring::compare(&candidate["authoring"], &baseline["authoring"], &mut repeat);
    for (word, s) in [("candidate", candidate), ("baseline", baseline)] {
        for run in s["runs"].as_array().into_iter().flatten() {
            let phases = run["phases"].as_array().map_or(&[][..], Vec::as_slice);
            let heap = run["measurement"]["heap_audit"] == true;
            for gap in super::cost::phase_gaps(phases, heap) {
                repeat.push(format!("{word}, trial {}: {gap}", run["trial"]));
            }
            if &run["measurement"] != expected {
                repeat.push(format!("{word}: inputs, features, or host changed"));
            }
            if let Some(t) = run["temperature"].as_str() {
                let state = if t == "cold" { "empty" } else { "populated" };
                if run["cache_state"] != state {
                    repeat.push(format!("{word}: expected {state} caches for {t}"));
                }
                if expected["optimized"] != true {
                    repeat.push(format!("{word}: missing optimized build record"));
                }
            }
        }
        let runs = s["runs"].as_array().map_or(0, Vec::len);
        if runs < trials {
            repeat.push(format!("{word}: {runs} of {trials} run(s)"));
        }
        if let Some(failures) = s["failures"].as_array().filter(|f| !f.is_empty()) {
            repeat.push(format!("{word}: {} run(s) failed", failures.len()));
        }
        for key in ["cpu_ms", "elapsed_ms", "throughput", "peak_resident_kib", "rust_peak_bytes"] {
            if key == "rust_peak_bytes" && !audited {
                continue;
            }
            let samples: Vec<f64> = s[key]["samples"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            if samples.len() < runs {
                repeat.push(format!("{word}: {key} missing in {} run(s)", runs - samples.len()));
            }
            if noisy(&samples) {
                unstable.push(format!(
                    "{word}: {key} noisy (spread past {:.0}% of its median)",
                    NOISE * 100.
                ));
            }
        }
    }
    let ratio = |key: &str| {
        let (c, b) = (
            candidate[key]["median"].as_f64(),
            baseline[key]["median"].as_f64(),
        );
        match (c, b) {
            (Some(c), Some(b)) if b > 0. => Some(c / b),
            _ => None,
        }
    };
    let mut review = Vec::new();
    for key in ["cpu_ms", "elapsed_ms", "rust_peak_bytes"] {
        if ratio(key).is_some_and(|r| r > 1.10) {
            review.push(format!("{key} rose by more than 10%"));
        }
    }
    let throughput = ratio("throughput").filter(|_| same_units);
    if throughput.is_some_and(|r| r < 0.90) {
        review.push("throughput fell by more than 10%".to_owned());
    }
    let measurement_complete = repeat.is_empty();
    let noise_only = measurement_complete && !unstable.is_empty() && review.is_empty();
    repeat.extend(unstable);
    json!({
        "measurement_complete": measurement_complete,
        "noise_only": noise_only,
        "state": if !repeat.is_empty() { "repeat" }
            else if !review.is_empty() { "review" }
            else { "compared" },
        "repeat": repeat,
        "review": review,
        "authoring": detail,
        "cpu_ms_median_ratio": ratio("cpu_ms"),
        "elapsed_ms_median_ratio": ratio("elapsed_ms"),
        "rust_peak_bytes_median_ratio": ratio("rust_peak_bytes"),
        "peak_resident_kib_median_ratio": ratio("peak_resident_kib"),
        "throughput_median_ratio": throughput,
    })
}

/// Run complete pairs again on noise, with one separate confirmation for
/// missing results, hard failures and suspected regressions. Every attempt
/// stays in the report. The caller checks every run for hard failures.
pub fn paired(
    trials: usize,
    mut run: impl FnMut(Version, usize, usize) -> Value,
) -> Value {
    let mut attempts: Vec<Value> = Vec::new();
    let mut first_divergence = None;
    let mut increases = std::collections::BTreeMap::<String, usize>::new();
    let mut remaining_noise = NOISE_RETRIES;
    let mut remaining_confirmations = REPEATS;
    for attempt in 0..=REPEATS + NOISE_RETRIES {
        let (mut candidate, mut baseline) = (Vec::new(), Vec::new());
        for trial in 0..trials {
            for (position, version) in order(trial).into_iter().enumerate() {
                let result = run(version, trial, attempt);
                // Keep the first decision in execution order, including the
                // baseline-first pairs and failures before a clean repeat.
                if first_divergence.is_none()
                    && result["passed"] == false
                    && result["failure"]["line"].is_number()
                {
                    let mut failure = result["failure"].clone();
                    failure["paired"] = json!({
                        "attempt": attempt, "trial": trial, "version": version.word(),
                    });
                    first_divergence = Some(failure);
                }
                let f = figures(version, trial, position, &result);
                match version {
                    Version::Candidate => candidate.push(f),
                    Version::Baseline => baseline.push(f),
                }
            }
        }
        let (candidate, baseline) = (summary(&candidate), summary(&baseline));
        let comparison = compare(&candidate, &baseline, trials);
        let flags = comparison["authoring"]["above_ten_percent"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for key in flags.iter().filter_map(Value::as_str) {
            *increases.entry(key.to_owned()).or_default() += 1;
        }
        let stable = comparison["state"] == "compared";
        let again = !stable || !flags.is_empty();
        let new_increase = stable && !flags.is_empty() && increases.values().all(|&n| n == 1);
        let noise_only = comparison["noise_only"] == true;
        let incomplete = comparison["measurement_complete"] != true;
        attempts.push(json!({
            "attempt": attempt,
            "order": (0..trials)
                .map(|t| order(t).map(Version::word).to_vec())
                .collect::<Vec<_>>(),
            "candidate": candidate,
            "baseline": baseline,
            "comparison": comparison,
        }));
        if !again {
            break;
        }
        if noise_only && remaining_noise > 0 {
            remaining_noise -= 1;
        } else if remaining_confirmations > 0 {
            remaining_confirmations -= 1;
            // A flagged cost gets one confirmation. If that series is
            // complete but noisy it still needs a full stable comparison.
            // An incomplete run never earns additional attempts.
            if incomplete {
                remaining_noise = 0;
            }
        } else if new_increase && remaining_noise > 0 {
            // A different operation crossed the threshold on the confirmation.
            // Use a remaining full series to check it, within the same cap.
            remaining_noise -= 1;
        } else {
            break;
        }
    }
    let mut last = attempts.last().cloned().unwrap_or(Value::Null);
    // Keep repeated changes distinct from isolated outliers in one attempt.
    if attempts.len() > 1
        && last["comparison"]["authoring"].is_object()
    {
        let repeated: Vec<_> = increases
            .into_iter()
            .filter_map(|(key, n)| (n > 1).then_some(key))
            .collect();
        last["comparison"]["authoring"]["repeated_increases"] = json!(repeated);
    }
    json!({
        "trials": trials,
        "comparison": last["comparison"],
        "attempts": attempts,
        "first_divergence": first_divergence,
    })
}

/// Retain a failed run in the verdict even if the last attempt was clean.
pub(super) fn finish(result: &mut Value, report: Value, file: &std::path::Path) {
    let complete = report["attempts"].as_array().is_some_and(|attempts| {
        !attempts.is_empty()
            && attempts.iter().all(|attempt| {
                attempt["comparison"]["measurement_complete"] == true
                    && ["candidate", "baseline"].iter().all(|v| {
                        attempt[*v]["failures"]
                            .as_array()
                            .is_some_and(Vec::is_empty)
                    })
            })
    });
    // The whole run can stay level even while an individual edit
    // repeatedly exceeds its budget. Match the independent Actions check.
    let repeated = report["comparison"]["authoring"]["repeated_increases"]
        .as_array()
        .filter(|alerts| !alerts.is_empty());
    let outstanding = report["comparison"]["authoring"]["above_ten_percent"]
        .as_array()
        .is_some_and(|flags| !flags.is_empty());
    let clean = complete
        && repeated.is_none()
        && !outstanding
        && report["comparison"]["state"] == "compared";
    if !clean && report["first_divergence"].is_object() {
        result["failure"] = report["first_divergence"].clone();
    } else if !clean && result.pointer("/failure/reason").is_none() {
        let reason = if !complete {
            "A paired run failed. See paired.attempts."
        } else if repeated.is_some() {
            "An authoring operation repeatedly rose by more than 10%. See paired.comparison.authoring.repeated_increases."
        } else if outstanding {
            "An authoring increase still needs confirmation. See paired.comparison.authoring.above_ten_percent."
        } else if report["comparison"]["state"] == "review" {
            "The repeated comparison exceeds the review threshold. See paired.comparison.review."
        } else {
            "The comparison is still noisy or incomplete. See paired.comparison.repeat."
        };
        result["failure"] = json!({ "file": file, "reason": reason });
    }
    result["passed"] = json!(clean);
    result["paired"] = report;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A case result with measured phases of `elapsed` ms each and `cpu` ms each.
    fn result(passed: bool, elapsed: &[f64], cpu: f64) -> Value {
        let mut steps = vec![json!({ "line": 1, "detail": {
            "cost": "start", "cpu_ms": 0.0, "elapsed_ms": 0.0, "sim_ms": null,
            "rss_kib": 1, "peak_kib": 1, "peak_reset": true } })];
        let (mut at, mut spent) = (0.0, 0.0);
        for (i, e) in elapsed.iter().enumerate() {
            at += e;
            spent += cpu;
            steps.push(json!({ "line": i + 2, "detail": {
                "cost": format!("p{i}"), "cpu_ms": spent, "elapsed_ms": at, "sim_ms": null,
                "rss_kib": 1, "peak_kib": 1, "peak_reset": true } }));
        }
        json!({ "case": "w", "passed": passed, "steps": steps,
                "failure": if passed { Value::Null } else { json!({ "reason": "a wait failed" }) } })
    }

    /// Rank `ceil(0.95 n)` from one: 20 observations take the 19th, 5 take the 5th, 1 the only.
    #[test]
    fn p95_is_the_observation_at_rank_ceil_of_ninety_five_percent() {
        let twenty: Vec<f64> = (1..=20).rev().map(f64::from).collect();
        assert_eq!(rank95(&twenty), Some(19.));
        assert_eq!(rank95(&[5., 1., 4., 2., 3.]), Some(5.));
        assert_eq!(rank95(&[7.]), Some(7.));
        assert_eq!(rank95(&[]), None);
        assert_eq!(median(&[3., 1., 2.]), Some(2.));
        assert_eq!(median(&[4., 1., 2., 3.]), Some(2.5));
    }

    #[test]
    fn presentation_latencies_are_individual_and_never_inferred_from_the_enclosing_phase() {
        let mut run = result(true, &[3000.], 740.);
        run["steps"][1]["detail"] = {
            let mut row = run["steps"][1]["detail"].clone();
            row["workload"] = json!("ailuros.meter-response");
            row["t1_ns"] = json!(42);
            row["ms"] = json!(2900.);
            row["sim_ns"] = json!(2_875_000_000u64);
            row["meter"] = json!({"samples": [{"ms": 12.}, {"ms": 15.}]});
            row
        };
        let r = figures(Version::Candidate, 0, 0, &run);
        assert_eq!(r["latency_ms"], json!([12., 15.]));
        assert_eq!(r["latency_p95_ms"], 15.);
        assert_eq!(r["elapsed_ms"], 2900.);
        assert_eq!(r["sim_ms"], 2875.);
        assert_eq!(r["throughput"]["unit"], "readings per wall s");
        assert_eq!(r["throughput"]["value"], 2000. / 2900.);
        run["steps"][1]["detail"]["sim_ns"] = Value::Null;
        let baseline = figures(Version::Baseline, 0, 1, &run);
        assert!(baseline["sim_ms"].is_null());
        assert_eq!(baseline["throughput"], r["throughput"]);
        run["steps"][1]["detail"]["meter"] = Value::Null;
        assert!(figures(Version::Candidate, 0, 0, &run)["latency_p95_ms"].is_null());
    }

    #[test]
    fn repeat_whole_noisy_series_without_discarding_the_outliers() {
        let series = |until| paired(TRIALS, |version, trial, attempt| {
            let slow = version == Version::Baseline && trial == 2 && attempt < until;
            result(true, &[if slow { 20. } else { 10. }], 5.)
        });
        let report = series(2);
        let attempts = report["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 3);
        for previous in &attempts[..2] {
            assert_eq!(previous["comparison"]["noise_only"], true);
            assert_eq!(previous["baseline"]["elapsed_ms"]["samples"][2], 20.);
            assert_eq!(previous["baseline"]["runs"].as_array().unwrap().len(), TRIALS);
        }
        assert_eq!(report["comparison"]["state"], "compared");
        let busy = series(usize::MAX);
        assert_eq!(busy["attempts"].as_array().unwrap().len(), 1 + NOISE_RETRIES + REPEATS);
        assert_eq!(busy["comparison"]["state"], "repeat");
    }

    #[test]
    fn a_noisy_confirmation_is_retained_and_repeated_without_erasing_the_alert() {
        let run = |first_passed: bool, persistent: bool| paired(TRIALS, |version, trial, attempt| {
            let passed = first_passed || attempt != 0 || version != Version::Candidate;
            let slower = version == Version::Candidate
                && (attempt == 0 || (attempt == 1 && trial == 0) || (attempt > 1 && persistent));
            result(passed, &[10.], if slower { 12. } else { 10. })
        });
        let corrected = run(true, false);
        let attempts = corrected["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 3);
        assert_eq!(attempts[0]["comparison"]["state"], "review");
        assert_eq!(attempts[1]["comparison"]["noise_only"], true);
        assert_eq!(attempts[1]["candidate"]["cpu_ms"]["samples"][0], 12.);
        assert_eq!(corrected["comparison"]["state"], "compared");
        assert_eq!(run(true, true)["comparison"]["state"], "review");
        let failed = run(false, false);
        assert_eq!(failed["attempts"].as_array().unwrap().len(), 2);
        assert_eq!(failed["comparison"]["state"], "repeat");
    }

    #[test]
    fn every_trial_needs_its_own_interval_even_if_the_final_peak_is_complete() {
        let report = paired(TRIALS, |version, trial, _| {
            let mut r = result(true, &[10., 10.], 5.);
            if version == Version::Baseline && trial == 2 {
                r["steps"][1]["detail"]["rss_kib"] = Value::Null;
            }
            r
        });
        assert_eq!(report["comparison"]["state"], "repeat");
        let reason = report["comparison"]["repeat"].to_string();
        assert!(reason.contains("baseline, trial 2") && reason.contains("resident memory"), "{reason}");
        assert_eq!(report["attempts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_regression_is_confirmed_and_the_heap_is_not_inferred_from_residency() {
        let report = paired(TRIALS, |version, _, _| {
            let mut run = result(true, &[10.], 10.);
            let peak = if version == Version::Candidate { 111 } else { 100 };
            run["steps"][1]["detail"]["rust_peak_bytes"] = json!(peak);
            run
        });
        assert_eq!(report["attempts"].as_array().unwrap().len(), 2);
        assert_eq!(report["comparison"]["state"], "review");
        assert_eq!(report["comparison"]["rust_peak_bytes_median_ratio"], 1.11);
        assert_eq!(report["comparison"]["peak_resident_kib_median_ratio"], 1.0);
        let unaudited = paired(TRIALS, |_, _, _| result(true, &[10.], 10.));
        assert!(unaudited["comparison"]["rust_peak_bytes_median_ratio"].is_null());
        assert_eq!(unaudited["comparison"]["state"], "compared");
    }

    /// Five paired trials alternate which version runs first, keep every run, and compare medians;
    /// a failed run, a timeout and a missing completion are failures that ask for a repeat, and
    /// the first attempt stays in the report.
    #[test]
    fn a_missing_heap_audit_on_both_sides_cannot_qualify_a_comparison() {
        let comparison = paired(TRIALS, |_, _, _| {
            let mut run = result(true, &[10.], 2.);
            run["measurement"] = json!({ "optimized": true, "heap_audit": true });
            run
        });
        let last = &comparison["comparison"];
        assert_eq!(last["state"], "repeat");
        assert!(last["repeat"].to_string().contains("rust_peak_bytes missing"));
    }

    #[test]
    fn the_first_failed_pair_keeps_its_trial_version_and_divergence_after_a_clean_repeat() {
        use crate::driver::verification::reproduce;

        for side in [Version::Candidate, Version::Baseline] {
            let report = paired(TRIALS, |version, trial, attempt| {
                let mut run = result(true, &[25., 20.], 10.);
                if attempt == 0 && trial == 1 && version == side {
                    run["passed"] = json!(false);
                    run["failure"] = json!({
                        "line": 49, "step": "workload end", "reason": "899/910 callbacks on time",
                        "expected": "at least 99% on time",
                    });
                }
                run
            });
            assert_eq!(report["attempts"].as_array().unwrap().len(), 2);
            assert_eq!(report["comparison"]["state"], "compared");
            let mut run = result(true, &[25., 20.], 10.);
            finish(&mut run, report, std::path::Path::new("w.case"));
            assert_eq!(run["passed"], false);
            let record = reproduce(0, "w", "digest", &[], &[], &run);
            assert_eq!(record["expected"], "at least 99% on time");
            assert_eq!(record["observed"], "899/910 callbacks on time");
            assert_eq!(record["first_divergence"]["line"], 49);
            assert_eq!(
                record["first_divergence"]["paired"],
                json!({"attempt": 0, "trial": 1, "version": side.word()})
            );
        }
    }

    #[test]
    fn paired_trials_alternate_keep_every_sample_and_repeat_a_failed_comparison() {
        assert_eq!(order(0), [Version::Candidate, Version::Baseline]);
        assert_eq!(order(1), [Version::Baseline, Version::Candidate]);

        let mut calls: Vec<(Version, usize, usize)> = Vec::new();
        let report = paired(TRIALS, |version, trial, attempt| {
            calls.push((version, trial, attempt));
            let cpu = if version == Version::Candidate { 5. } else { 10. };
            result(true, &[10., 20., 30.], cpu)
        });
        assert_eq!(calls.len(), 2 * TRIALS, "one attempt was enough");
        assert_eq!(calls[0].0, Version::Candidate);
        assert_eq!(calls[2].0, Version::Baseline, "trial 1 starts with the baseline");
        assert_eq!(report["comparison"]["state"], json!("compared"));
        assert_eq!(report["comparison"]["cpu_ms_median_ratio"], json!(0.5));
        let candidate = &report["attempts"][0]["candidate"];
        assert_eq!(candidate["runs"].as_array().map(Vec::len), Some(TRIALS));
        assert_eq!(candidate["cpu_ms"]["median"], json!(15.));
        assert_eq!(candidate["latency_p95_ms"]["per_run"][0], json!(30.));
        assert!(candidate["runs"][0]["phases"].as_array().is_some_and(|p| p.len() == 4));

        // A failure, a timeout and a run with no result: each a failure, and the comparison repeats.
        let mut n = 0;
        let report = paired(TRIALS, |version, _, attempt| {
            n += 1;
            match (attempt, version, n) {
                (0, Version::Baseline, 2) => result(false, &[10.], 10.),
                (0, Version::Baseline, 3) => json!({ "case": "w", "passed": false,
                    "failure": { "reason": "the case took longer than 300 s and was stopped" } }),
                (0, Version::Candidate, 5) => json!({ "case": "w", "passed": false,
                    "failure": { "reason": "the case's process ended without a result" } }),
                _ => result(true, &[10.], 10.),
            }
        });
        let attempts = report["attempts"].as_array().expect("attempts");
        assert_eq!(attempts.len(), 2, "the failed comparison was repeated");
        assert_eq!(attempts[0]["comparison"]["state"], json!("repeat"));
        let failed: Vec<String> = attempts[0]["baseline"]["failures"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(attempts[0]["candidate"]["failures"].as_array().into_iter().flatten())
            .map(|f| f["failure"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert!(failed.iter().any(|f| f == "a wait failed"), "{failed:?}");
        assert!(failed.iter().any(|f| f.starts_with("timeout: ")), "{failed:?}");
        assert!(failed.iter().any(|f| f.starts_with("missing completion: ")), "{failed:?}");
        assert_eq!(report["comparison"]["state"], json!("compared"), "the repeat compared");

        // Noisy samples ask for a repeat even when every run passed.
        let mut k = 0.;
        let noisy = paired(TRIALS, |_, _, _| {
            k += 1.;
            result(true, &[10.], k * 10.)
        });
        assert_eq!(noisy["attempts"][0]["comparison"]["state"], json!("repeat"));
    }
}
