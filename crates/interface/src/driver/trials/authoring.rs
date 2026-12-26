use super::median;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Instant;

pub(super) struct Pressure {
    start: Instant,
    before: u64,
}

impl Pressure {
    fn stalled() -> Option<u64> {
        std::fs::read_to_string("/proc/pressure/io")
            .ok()?
            .lines()
            .find(|line| line.starts_with("some "))?
            .split_ascii_whitespace()
            .find_map(|s| s.strip_prefix("total="))?
            .parse()
            .ok()
    }

    pub(super) fn start() -> Option<Self> {
        Some(Self {
            start: Instant::now(),
            before: Self::stalled()?,
        })
    }

    pub(super) fn finish(self) -> Option<Value> {
        let after = Self::stalled()?;
        let stalled = after.checked_sub(self.before)?;
        Some(json!({
            "elapsed_us": self.start.elapsed().as_micros(),
            "before_us": self.before,
            "after_us": after,
            "stalled_us": stalled,
        }))
    }
}

#[derive(Default)]
pub(super) struct History {
    compared: [bool; 2],
    counts: BTreeMap<String, usize>,
}

impl History {
    pub(super) fn start(&self, attempt: usize) -> usize {
        match self.compared {
            [true, false] => 1,
            [false, true] => 0,
            _ => attempt % 2,
        }
    }

    pub(super) fn observe(&mut self, start: usize, comparison: &Value) {
        if comparison["measurement_complete"] != true {
            return;
        }
        self.compared[start] |= comparison["state"] == "compared";
        let detail = &comparison["authoring"];
        for key in detail["above_ten_percent"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if comparison["state"] != "repeat"
                || !detail["noisy_increases"]
                    .as_array()
                    .is_some_and(|keys| keys.iter().any(|k| k == key))
            {
                *self.counts.entry(key.to_owned()).or_default() += 1;
            }
        }
    }

    pub(super) fn balanced(&self) -> bool {
        self.compared == [true, true]
    }

    pub(super) fn repeated(&self) -> Vec<&str> {
        self.counts
            .iter()
            .filter_map(|(key, &n)| (n > 1).then_some(key.as_str()))
            .collect()
    }
}

const EDIT: &str = "ailuros.open-and-edit";
const BOARD: &str = "ailuros.board-and-assembly";
const EDIT_TIMES: &[&str] = &[
    "grant_to_selection",
    "change_to_finding",
    "undo",
    "save_to_receipt",
];
const BOARD_TIMES: &[&str] = &[
    "time_to_preview",
    "move",
    "exact_fit",
    "copper",
    "repair_preview",
    "publish_repair",
    "repaired_fit",
    "refresh_mesh",
    "verify_delivery",
];

#[derive(Default)]
struct Observations {
    inputs: Vec<Value>,
    samples: BTreeMap<String, Vec<u64>>,
    missing: Vec<String>,
}

impl Observations {
    fn read(&mut self, run: &Value) {
        let mut inputs = Vec::new();
        let audited = run["measurement"]["heap_audit"] == true;
        let mut edits = Vec::new();
        let mut boards = Vec::new();
        for series in run["observations"].as_array().into_iter().flatten() {
            let id = series["sample_for"].as_str().unwrap_or_default();
            for row in series["observation"]["samples"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let (name, actions) = match id {
                    EDIT => {
                        let revision = row["revision"].as_str().unwrap_or_default();
                        let n = row["isolated_occurrences"].as_u64();
                        edits.push((revision, n));
                        (revision.to_owned(), EDIT_TIMES)
                    }
                    BOARD => {
                        let n = row["occurrences"].as_u64();
                        boards.push(n);
                        (format!("assembly-{}", n.unwrap_or_default()), BOARD_TIMES)
                    }
                    _ => continue,
                };
                let hash = row["input_sha256"].as_str().unwrap_or_default();
                if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                    self.missing.push(format!("{name} has no input digest"));
                }
                inputs.push(json!([id, name, hash]));
                for &action in actions {
                    for field in ["elapsed_ns", "cpu_ns", "peak_bytes"] {
                        if field == "peak_bytes" && !audited {
                            continue;
                        }
                        let key = format!("{name}/{action}/{field}");
                        if let Some(value) = row[action][field].as_u64() {
                            self.samples.entry(key).or_default().push(value);
                        } else {
                            self.missing.push(key);
                        }
                    }
                }
            }
        }
        let expected = ["bench-1", "card-2"].into_iter().flat_map(|rev| {
            [0, 1, 10, 100].map(move |n| {
                let name = if n == 0 {
                    rev.to_owned()
                } else {
                    format!("{rev}-isolated-{n}")
                };
                (name, Some(n))
            })
        });
        if !expected.eq(edits.into_iter().map(|(name, n)| (name.to_owned(), n)))
            || boards != [Some(1), Some(100)]
        {
            self.missing
                .push("unexpected order or missing authoring fixtures".into());
        }
        if self.inputs.is_empty() {
            self.inputs = inputs;
        } else if self.inputs != inputs {
            self.missing
                .push("authoring snapshot changed between trials".into());
        }
    }
}

pub(super) fn summary(runs: &[Value]) -> Value {
    if !runs
        .iter()
        .flat_map(|run| run["workloads"].as_array().into_iter().flatten())
        .any(|r| r["workload"] == EDIT || r["workload"] == BOARD)
    {
        return Value::Null;
    }
    let mut read = Observations::default();
    for run in runs {
        read.read(run);
    }
    let mut costs = BTreeMap::new();
    for (key, samples) in read.samples {
        let values: Vec<_> = samples.iter().map(|&n| n as f64).collect();
        costs.insert(
            key,
            json!({
                "samples": samples, "median": median(&values), "worst": samples.iter().max(),
            }),
        );
    }
    json!({"inputs": read.inputs, "costs": costs, "missing":read.missing})
}

pub(super) fn compare(candidate: &Value, baseline: &Value, repeat: &mut Vec<String>) -> Value {
    if candidate.is_null() && baseline.is_null() {
        return Value::Null;
    }
    let mut ratios = BTreeMap::new();
    let mut increases = Vec::new();
    let mut noisy_increases = Vec::new();
    for (side, report) in [("candidate", candidate), ("baseline", baseline)] {
        if report["missing"]
            .as_array()
            .is_none_or(|missing| !missing.is_empty())
        {
            repeat.push(format!("{side} lacks complete authoring measurements"));
        }
    }
    if candidate["inputs"] != baseline["inputs"] {
        repeat.push("different authoring archives or occurrence order".into());
    }
    for (key, measure) in candidate["costs"].as_object().into_iter().flatten() {
        let current = measure["median"].as_f64();
        let previous = baseline["costs"][key]["median"].as_f64();
        if let Some((c, b)) = current.zip(previous) {
            let ratio = (b > 0.).then(|| c / b);
            if c > 1.10 * b {
                increases.push(key);
                if [measure, &baseline["costs"][key]].iter().any(|metric| {
                    let samples: Vec<_> = metric["samples"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_f64)
                        .collect();
                    super::noisy(&samples)
                }) {
                    noisy_increases.push(key);
                }
            }
            ratios.insert(key, ratio);
        } else {
            repeat.push(format!("incomplete authoring comparison for {key}"));
        }
    }
    json!({"median_ratios":ratios,"above_ten_percent":increases,"noisy_increases":noisy_increases})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(cost: u64) -> Value {
        let measured = |mut row: Value, actions: &[&str]| {
            row["input_sha256"] = json!("a".repeat(64));
            for &action in actions {
                row[action] = json!({"elapsed_ns":cost, "cpu_ns":50, "peak_bytes":1024});
            }
            row
        };
        let mut edits = Vec::new();
        for rev in ["bench-1", "card-2"] {
            for n in [0, 1, 10, 100] {
                let name = if n == 0 {
                    rev.to_owned()
                } else {
                    format!("{rev}-isolated-{n}")
                };
                edits.push(measured(
                    json!({"revision":name,"isolated_occurrences":n}),
                    EDIT_TIMES,
                ));
            }
        }
        let boards = [1, 100].map(|n| measured(json!({"occurrences":n}), BOARD_TIMES));
        json!({
            "workloads":[{"workload":EDIT},{"workload":BOARD}],
            "measurement":{"heap_audit":true},
            "observations":[
                {"sample_for":EDIT, "observation":{"samples":edits}},
                {"sample_for":BOARD, "observation":{"samples":boards}},
            ]
        })
    }

    fn cost_result(sample: Value) -> Value {
        let mark = |key, ms| {
            json!({
                "cost":key, "elapsed_ms":ms, "cpu_ms":ms, "sim_ms":null,
                "rss_kib":1024, "peak_kib":1024, "peak_reset":true
            })
        };
        json!({
            "case":"edit", "passed":true,
            "steps":[
                {"line":1, "detail":mark("start", 0.)},
                {"line":2, "detail":{"workload":EDIT, "t1_ns":1000}},
                {"line":3, "detail":sample["observations"][0]},
                {"line":4, "detail":{"workload":BOARD, "t1_ns":2000}},
                {"line":5, "detail":sample["observations"][1]},
                {"line":6, "detail":mark("done", 1.)}
            ]
        })
    }

    #[test]
    fn a_different_increase_on_confirmation_needs_its_own_follow_up() {
        use crate::driver::trials::{NOISE_RETRIES, REPEATS, TRIALS, Version, finish, paired};
        use std::path::Path;

        let cap = 1 + REPEATS + NOISE_RETRIES;
        for (changes, expected, clean) in [(2, 3, true), (cap, cap, false)] {
            let report = paired(TRIALS, |side, _, attempt| {
                let mut sample = fixture(100);
                if side == Version::Candidate && attempt < changes {
                    sample["observations"][0]["observation"]["samples"][attempt]["undo"]["elapsed_ns"] =
                        json!(111);
                }
                cost_result(sample)
            });
            let attempts = report["attempts"].as_array().unwrap();
            assert_eq!(attempts.len(), expected);
            assert_eq!(
                report["comparison"]["authoring"]["repeated_increases"],
                json!([])
            );
            let mut result = json!({"case":"edit", "passed":true});
            finish(&mut result, report, Path::new("edit.case"));
            assert_eq!(result["passed"], clean);
            if !clean {
                assert!(
                    result["failure"]["reason"]
                        .as_str()
                        .unwrap()
                        .contains("confirmation")
                );
            }
        }
    }

    #[test]
    fn a_stable_series_cannot_erase_an_undo_regression_seen_twice_during_noise() {
        use crate::driver::trials::{TRIALS, Version, finish, paired};
        use std::path::Path;

        for repeated in [false, true] {
            let report = paired(TRIALS, |side, trial, attempt| {
                let mut sample = fixture(100);
                if side == Version::Candidate && (attempt == 0 || (repeated && attempt == 4)) {
                    sample["observations"][0]["observation"]["samples"][0]["undo"]["elapsed_ns"] =
                        json!(111);
                }
                let mut result = cost_result(sample);
                if side == Version::Baseline && attempt < 5 && trial == 1 {
                    result["steps"][5]["detail"]["cpu_ms"] = json!(1.25);
                }
                result
            });
            let attempts = report["attempts"].as_array().unwrap();
            assert_eq!(attempts.len(), 7);
            for a in &attempts[..5] {
                assert_eq!(a["comparison"]["noise_only"], true);
                assert_eq!(a["baseline"]["cpu_ms"]["samples"][1], 1.25);
                assert_eq!(a["candidate"]["runs"].as_array().unwrap().len(), TRIALS);
            }
            assert_eq!(report["comparison"]["state"], "compared");
            let mut result = json!({"case":"edit", "passed":true});
            finish(&mut result, report, Path::new("edit.case"));
            assert_eq!(result["passed"], !repeated);
            if repeated {
                assert_eq!(
                    result["paired"]["comparison"]["authoring"]["repeated_increases"],
                    json!(["bench-1/undo/elapsed_ns"])
                );
            }
        }
    }

    #[test]
    fn a_confirmed_undo_regression_blocks_the_verdict_even_with_flat_totals() {
        use crate::driver::trials::{TRIALS, Version, finish, paired};
        use std::path::Path;

        for (cost, count, clean) in [(110, 2, true), (111, 1, true), (111, 2, false)] {
            let pairs = paired(TRIALS, |side, _, attempt| {
                let mut sample = fixture(100);
                if side == Version::Candidate && attempt < count {
                    sample["observations"][0]["observation"]["samples"][0]["undo"]["elapsed_ns"] =
                        json!(cost);
                }
                cost_result(sample)
            });
            assert_eq!(pairs["comparison"]["state"], "compared");
            let attempts = pairs["attempts"].as_array().unwrap();
            assert_eq!(attempts.len(), 2);
            assert!(
                attempts
                    .iter()
                    .all(|a| a["comparison"]["elapsed_ms_median_ratio"] == 1.)
            );
            let mut run = json!({"case":"edit", "passed":true});
            finish(&mut run, pairs, Path::new("edit.case"));
            assert_eq!(run["passed"], clean);
            if !clean {
                assert_eq!(
                    run["paired"]["comparison"]["authoring"]["repeated_increases"],
                    json!(["bench-1/undo/elapsed_ns"])
                );
                assert!(run["failure"]["reason"].as_str().unwrap().contains("10%"));
            }
        }
    }

    #[test]
    fn noisy_operation_needs_opposite_stable_replays_and_cannot_hide_a_real_increase() {
        use crate::driver::trials::{TRIALS, Version, finish, paired};
        use std::path::Path;

        for (until, persistent, passes) in [(2, false, true), (2, true, false), (7, false, false)] {
            let mut starts = Vec::new();
            let report = paired(TRIALS, |side, trial, attempt| {
                if trial == 0 && starts.len() == attempt {
                    starts.push(side.word());
                }
                let mut sample = fixture(100);
                if side == Version::Candidate && (attempt < until || persistent) {
                    let ns = if trial == 0 && attempt < until {
                        300
                    } else {
                        111
                    };
                    sample["observations"][0]["observation"]["samples"][0]["undo"]["elapsed_ns"] =
                        json!(ns);
                }
                let mut result = cost_result(sample);
                if attempt < until && trial == 0 {
                    result["steps"][5]["detail"]["elapsed_ms"] = json!(1.20);
                }
                result
            });
            let attempts = report["attempts"].as_array().unwrap();
            let key = "bench-1/undo/elapsed_ns";
            for (i, attempt) in attempts.iter().enumerate() {
                assert_eq!(attempt["order"][0][0], starts[i]);
                for trial in 0..TRIALS {
                    for side in ["candidate", "baseline"] {
                        let position = attempt[side]["runs"][trial]["position"].as_u64().unwrap();
                        assert_eq!(attempt["order"][trial][position as usize], side);
                    }
                }
                if i < until {
                    let detail = &attempt["comparison"]["authoring"];
                    assert_eq!(detail["above_ten_percent"], json!([key]));
                    assert_eq!(detail["noisy_increases"], json!([key]));
                }
            }
            let verdict = &report["comparison"]["authoring"];
            if until == 2 {
                assert_eq!(starts, ["candidate", "baseline", "candidate", "baseline"]);
                assert_eq!(verdict["balanced"], true);
            } else {
                assert_eq!(verdict["balanced"], false);
            }
            assert_eq!(
                verdict["repeated_increases"],
                if persistent { json!([key]) } else { json!([]) }
            );
            let mut run = json!({"case":"edit", "passed":true});
            finish(&mut run, report, Path::new("edit.case"));
            assert_eq!(run["passed"], passes);
        }
    }

    #[test]
    fn a_different_archive_or_absent_peak_keeps_authoring_comparisons_open() {
        let baseline = summary(&[fixture(100)]);
        let mut runs = [100, 113, 109, 111, 132].map(fixture);
        let candidate = summary(&runs);
        assert_eq!(
            candidate["costs"].as_object().unwrap().len(),
            3 * (4 * 8 + 9 * 2)
        );
        let key = "card-2-isolated-100/save_to_receipt/elapsed_ns";
        assert_eq!(candidate["costs"][key]["median"], 111.);
        assert_eq!(candidate["costs"][key]["worst"], 132);
        let mut repeat = Vec::new();
        let change = compare(&candidate, &baseline, &mut repeat);
        assert!(repeat.is_empty(), "{repeat:?}");
        assert!(
            change["above_ten_percent"]
                .as_array()
                .unwrap()
                .contains(&json!(key))
        );
        let board = &mut runs[2]["observations"][1]["observation"]["samples"][0];
        board["input_sha256"] = json!("e".repeat(64));
        board["verify_delivery"]["peak_bytes"] = Value::Null;
        let broken = summary(&runs);
        compare(&broken, &baseline, &mut repeat);
        assert!(!repeat.is_empty());
        assert_eq!(broken["missing"].as_array().unwrap().len(), 2);
    }
}
