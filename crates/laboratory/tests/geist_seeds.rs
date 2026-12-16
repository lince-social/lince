//! A predeclared comparison, independent of the interactive matrix capacity.
//! One checkpointed block per epoch gives both methods the same simulation
//! ceiling. Charge actual steps, including regenerated demonstrations.
mod measurement;

use lince_laboratory::geist::{
    digest,
    learning::{
        self, Study, package::{self,Prepared},
        swing::{self, Conditions, Split, Start},
        training::{self, RolloutEvidence, Trainer},
    },
};
use serde_json::{Value, json};
use std::time::Instant;

const SEEDS: [u64; 3] = [7, 17, 27];
const EPOCHS: u8 = 4;
const BUDGET: u64 = 26_020_000;

fn successes(result: &Value) -> u64 {
    let counts = result["successes"].as_array().unwrap();
    assert_eq!(counts.len(), 3);
    counts.iter().map(|v| v.as_u64().unwrap()).sum()
}

// Every comparison below is a separate, post-selection simulation budget.
// Retain all outcomes so both the cohort and its actual cost are auditable.
fn score_replay(
    starts: &[Start],
    condition: Conditions,
    mut choose: impl FnMut(swing::Observation) -> Result<swing::Pulse, String>,
) -> Value {
    let started = Instant::now();
    let mut successes = [0_u32; 3];
    let mut steps = 0_u64;
    let mut scores = Vec::with_capacity(starts.len());
    assert_eq!(starts.len(), 48);
    for (i, &start) in starts.iter().enumerate() {
        assert_eq!(start.target_degrees, swing::TARGETS[i / 16]);
        let episode = swing::trial(start, condition, 1_000_000, false, &mut choose).unwrap();
        let score = episode.score;
        if !score.terminal_failure {
            assert_eq!(score.steps, 20_000);
            assert_eq!(usize::from(score.decisions), swing::DECISIONS);
        }
        steps += u64::from(score.steps);
        successes[i / 16] += u32::from(score.feasible);
        scores.push(score);
    }
    assert!((1..=960_000).contains(&steps));
    json!({
        "passed":successes.iter().sum::<u32>(), "successes":successes,
        "trials":scores.len(), "solver_steps":steps, "step_limit":960_000,
        "elapsed_ms":started.elapsed().as_millis(), "scores":scores,
    })
}

fn deployment_replay(policy: &Prepared, imported: &Prepared, starts: &[Start]) -> Value {
    let mut matched = 0_u64;
    let mut result = score_replay(starts, Conditions::Nominal, |o| {
        // One trajectory per start. Drive it from the imported deployment and
        // independently verify the native choice at every decision.
        let expected = policy.choose(o)?;
        let actual = imported.choose(o)?;
        assert_eq!(actual, expected, "decision {matched} at {o:?}");
        matched += 1;
        Ok(actual)
    });
    let decisions = result["scores"].as_array().unwrap().iter()
        .map(|s| s["decisions"].as_u64().unwrap()).sum::<u64>();
    assert_eq!(matched, decisions);
    result["onnx_matches"] = json!(matched);
    result
}

fn stress_baselines(starts: &[Start], runs: &[Value]) -> Vec<Value> {
    [Conditions::Delayed, Conditions::Heavy, Conditions::Gust, Conditions::Damped]
        .into_iter()
        .enumerate()
        .map(|(i, condition)| {
            let passive = score_replay(starts, condition, |_| Ok(swing::Pulse::Pass));
            let reference = score_replay(starts, condition, |o| Ok(swing::teacher(o)));
            for run in runs {
                let comparison = &run["stress"][i];
                assert_eq!(comparison[0], json!(condition));
                assert_eq!(comparison[1]["trials"], starts.len() as u64);
            }
            json!({"condition":condition, "passive":passive, "reference":reference})
        })
        .collect()
}

fn candidate(
    seed: u64,
    reinforcement: bool,
    fresh: &[Start],
    historical: &[Start],
    previous: &[Start],
    fourth: &[Start],
) -> Value {
    let mut trainer = Trainer::new(seed, EPOCHS, reinforcement).unwrap();
    let mut blocks = Vec::new();
    let (mut reserved, mut actual, mut regenerated) = (0_u64, 0_u64, 0_u64);
    let started = Instant::now();
    let report = loop {
        let limit = trainer.reservation_steps(true);
        let start = Instant::now();
        let report = trainer.run_epochs(1, &|| false).unwrap();
        let checkpoint = report.checkpoint.as_deref().unwrap();
        trainer = Trainer::resume(checkpoint).unwrap();
        let cost = &report.evidence["block_cost"];
        let epoch = blocks.len() + 1;
        assert_eq!(cost["completed_epochs"], epoch as u64);
        assert_eq!(report.evidence["epochs"].as_array().unwrap().len(), epoch);
        assert!(report.simulated_steps <= limit);
        reserved += limit;
        actual += report.simulated_steps;
        regenerated += cost["regenerated_steps"].as_u64().unwrap();
        assert_eq!(
            cost["cumulative_steps"].as_u64().unwrap() + regenerated,
            actual
        );
        blocks.push(json!({
            "epoch":epoch, "step_limit":limit, "solver_steps":report.simulated_steps,
            "elapsed_ms":start.elapsed().as_millis(), "checkpoint_digest":digest(checkpoint),
            "cost":cost,
        }));
        if epoch == usize::from(EPOCHS) {
            assert_eq!(cost["complete"], true);
            break report;
        }
        assert_eq!(cost["complete"], false);
        assert!(report.artifact.is_none());
        for key in [
            "final_starts",
            "learned",
            "reference",
            "passive",
            "stress",
            "recommended",
        ] {
            assert!(
                report.evidence.get(key).is_none(),
                "early exposure of {key}"
            );
        }
    };
    let elapsed_ms = started.elapsed().as_millis();
    assert_eq!(reserved, BUDGET);
    let evidence = &report.evidence;
    assert_eq!(evidence["seed"], seed);
    assert_eq!(evidence["reinforcement"], reinforcement);
    assert_eq!(evidence["final_starts"], json!(fresh));
    assert_eq!(evidence["learned"]["trials"], 48);
    assert_eq!(evidence["passive"]["successes"], json!([0, 0, 0]));
    assert_eq!(evidence["reference"]["successes"], json!([16, 16, 16]));
    let passed = successes(&evidence["learned"]);
    let regression_ok = evidence["regression"]
        .as_array()
        .unwrap()
        .iter()
        .all(|run| run[1]["feasible"] == true)
        && evidence["half_step_replay"]["feasible"] == true;
    assert_eq!(report.feasible, passed == 48 && regression_ok);
    if !report.feasible {
        assert_eq!(evidence["recommended"], "energy");
    }
    let artifact = report.artifact.as_deref().unwrap();
    let policy = Prepared::open(artifact).unwrap();
    let (manifest,payload)=package::export_onnx(artifact).unwrap();
    let onnx_scores=manifest.output_name.clone();
    let onnx_digest=digest(&payload);
    let transfer=learning::run(Study::Import {manifest,payload},||false).unwrap();
    assert_eq!(transfer.simulated_steps,0);
    let imported=Prepared::open(transfer.artifact.as_deref().unwrap()).unwrap();
    let fresh_regression = deployment_replay(&policy, &imported, fresh);
    assert_eq!(fresh_regression["successes"], evidence["learned"]["successes"]);
    assert_eq!(fresh_regression["solver_steps"], evidence["learned"]["steps"]);
    assert_eq!(fresh_regression["passed"], passed);
    let regression = deployment_replay(&policy, &imported, historical);
    let previous_regression = deployment_replay(&policy, &imported, previous);
    let fourth_regression = deployment_replay(&policy, &imported, fourth);
    let replay_steps = if reinforcement {
        let trace: RolloutEvidence = serde_json::from_value(evidence["rollout"].clone()).unwrap();
        assert_eq!(trace.start.split, Split::Train);
        trace.replay().unwrap()
    } else {
        assert!(evidence["rollout"].is_null());
        0
    };
    json!({
        "method":if reinforcement { "PPO" } else { "supervised" },
        "seed":seed, "elapsed_ms":elapsed_ms, "reserved_steps":reserved,
        "solver_steps":actual, "regenerated_steps":regenerated, "blocks":blocks,
        "passed":passed, "feasible":report.feasible, "recommended":evidence["recommended"],
        "selected_epoch":evidence["selected_epoch"], "epochs":evidence["epochs"],
        "histogram":evidence["histogram"], "policy_digest":digest(artifact),
        "onnx_digest":onnx_digest, "onnx_golden":transfer.evidence["golden"], "onnx_scores":onnx_scores,
        "passive":evidence["passive"], "reference":evidence["reference"],
        "learned":evidence["learned"], "regression":evidence["regression"],
        "fresh_regression":fresh_regression,
        "historical_regression":regression,
        "previous_regression":previous_regression,
        "fourth_regression":fourth_regression,
        "stress":evidence["stress"], "half_step_replay":evidence["half_step_replay"],
        "rollout":evidence["rollout"], "stochastic_replay_steps":replay_steps,
    })
}

fn distribution(counts: Vec<u64>) -> Value {
    assert_eq!(counts.len(), SEEDS.len());
    let mean = counts.iter().sum::<u64>() as f64 / counts.len() as f64;
    let variance = counts
        .iter()
        .map(|&n| (n as f64 - mean).powi(2))
        .sum::<f64>()
        / counts.len() as f64;
    json!({"by_seed":counts, "mean":mean, "population_stddev":variance.sqrt()})
}

fn across_seeds(runs: &[Value]) -> Value {
    let curve = (0..usize::from(EPOCHS))
        .map(|epoch| {
            distribution(
                runs.iter()
                    .map(|run| successes(&run["epochs"][epoch]["validation"]))
                    .collect(),
            )
        })
        .collect::<Vec<_>>();
    json!({
        "method":runs[0]["method"], "seeds":SEEDS,
        "validation_passes_by_epoch":curve,
        "held_out_passes":distribution(runs.iter().map(|run| run["passed"].as_u64().unwrap()).collect()),
    })
}

// Score the same frozen, untrained model used by the release timing and
// allocation meters. This reference never participates in model selection.
fn untrained(cohort: &[Start]) -> Value {
    let policy = measurement::policy();
    let mut per_target = [0_u32; 3];
    let mut steps = 0_u64;
    let begin = Instant::now();
    for &start in cohort {
        let episode = swing::trial(start, Conditions::Nominal, 1_000_000, false, |o| {
            policy.choose(o).map_err(String::from)
        })
        .unwrap();
        steps += u64::from(episode.score.steps);
        if episode.score.feasible {
            per_target[usize::from(start.target_degrees / 10 - 1)] += 1;
        }
    }
    json!({
        "policy":"frozen-angle-rate-target", "seed":measurement::SEED, "trials":cohort.len(),
        "successes":per_target, "solver_steps":steps, "elapsed_ms":begin.elapsed().as_millis(),
    })
}

#[test]
#[ignore = "requires the release measurement suite for six checkpointed four-epoch fits"]
fn matched_swing_policies_across_seeds() {
    assert!(!cfg!(debug_assertions), "use the release comparison binary");
    let starts = training::final_starts(EPOCHS).unwrap();
    assert_eq!(starts.len(), 48);
    let historical: Vec<Start> =
        serde_json::from_str(include_str!("fixtures/geist/v1/swing-a27d8c2b7.json")).unwrap();
    let previous: Vec<Start> =
        serde_json::from_str(include_str!("fixtures/geist/v1/swing-e3003a9d6.json")).unwrap();
    let fourth: Vec<Start> =
        serde_json::from_str(include_str!("fixtures/geist/v1/swing-d145adf88.json")).unwrap();
    assert_eq!(historical.len(), 48);
    assert_eq!(previous.len(), 48);
    assert_eq!(fourth.len(), 48);
    let regressions = historical.iter().chain(&previous).chain(&fourth);
    for (i, s) in regressions.clone().enumerate() {
        assert_eq!(s.split, Split::Final);
        assert_eq!(s.target_degrees, swing::TARGETS[(i % 48) / 16]);
        for other in regressions.clone().take(i).chain(&starts) {
            assert_ne!(s.seed, other.seed);
            assert_ne!(s.motion, other.motion);
        }
    }
    let stress = training::starts(Split::Stress);
    for (i, s) in stress.iter().enumerate() {
        assert_eq!(s.split, Split::Stress);
        for other in regressions.clone().chain(&starts).chain(&stress[..i]) {
            assert_ne!(s.seed, other.seed);
            assert_ne!(s.motion, other.motion);
        }
    }
    let mut runs = Vec::new();
    let mut comparisons = Vec::new();
    for reinforcement in [false, true] {
        let first = runs.len();
        for seed in SEEDS {
            runs.push(candidate(seed, reinforcement, &starts, &historical, &previous, &fourth));
        }
        comparisons.push(across_seeds(&runs[first..]));
    }
    for run in &runs {
        assert_eq!(run["reference"], runs[0]["reference"]);
        assert_eq!(run["passive"], runs[0]["passive"]);
    }
    let baselines = stress_baselines(&stress, &runs);
    // A failed physical target is an experimental result. Preserve each
    // verdict, including the individual regressions and stress cohorts.
    measurement::record(&json!({
        "schema":1, "profile":"release", "fixture":"swing", "seeds":SEEDS, "epochs":EPOCHS,
        "targets_deg":swing::TARGETS, "period_ns":swing::PERIOD_NS, "solver_step_ns":1_000_000,
        "step_budget_per_candidate":BUDGET, "final_starts":starts, "untrained":untrained(&starts),
        "stress_starts":stress, "stress_baselines":baselines,
        "historical_revision":"a27d8c2b734bace655e32cf283b2f99cfcc90774",
        "historical_starts":historical,
        "previous_revision":"e3003a9d6b3a95fd2d2e70e073c0f307289156de",
        "previous_starts":previous,
        "fourth_revision":"d145adf886406d7ecb8560d5de538c4bcb223fcd",
        "fourth_starts":fourth,
        "comparisons":comparisons, "runs":runs,
    }));
}
