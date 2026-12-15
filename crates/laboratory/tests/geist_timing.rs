//! Run only on the reference host with prebuilt release binaries.
mod measurement;
use lince_laboratory::geist::learning::{Study, performance};
use serde_json::json;
use std::time::Duration;
#[test]
#[ignore = "requires the release timing suite and a stable reference host"]
fn sustained_decisions_and_work_rates() {
    assert!(!cfg!(debug_assertions), "timing needs a release binary");
    let policy = measurement::policy();
    let schedule = performance::Schedule::default();
    let batches = performance::batches(&policy, schedule, || None, || false).unwrap();
    let shared = performance::owner_batches(&measurement::frozen(), schedule, || None, || false).unwrap();
    let rates = performance::throughput(&policy, || false).unwrap();
    let planning = performance::bell_planning(|| false).unwrap();
    let stops = (0..100)
        .map(|i| {
            performance::stop_latency(
                Study::Swing {
                    seed: measurement::SEED + i,
                    epochs: 2,
                    reinforcement: false,
                },
                Duration::from_millis(1),
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let within = batches
        .iter()
        .all(|b| b.decisions.p99_ns <= 1_000_000 && b.deadline_misses == 0 && b.refusals == 0)
        && shared.iter().filter(|b| b.route == performance::Path::Prepared).all(|b| b.decision_budget_met);
    measurement::record(
        &json!({"profile":"release","policy":"frozen-angle-rate-target",
        "seed":measurement::SEED,"schedule":schedule,"batches":batches,"owners":shared,"rate_bell":rates[0],
        "rate_swing":rates[1],"bell_planning":planning,
        "stop_samples":stops,"decision_budget_met":within}),
    );
    assert_eq!(planning.snapshots, 100);
    assert!(planning.owner_steps > planning.verification_steps);
    assert_eq!(
        planning.ranking_and_verification.total_ns,
        planning.ranking.total_ns + planning.verification.total_ns
    );
    assert!(
        within,
        "see batch percentiles, refusals and deadline misses"
    );
}
