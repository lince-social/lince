//! Run only on the reference host with prebuilt release binaries.
mod measurement;
#[path = "measurement/schedule.rs"]
mod schedule;
#[path = "measurement/stops.rs"]
mod stops;
use lince_laboratory::geist::learning::performance;
use serde_json::json;
#[test]
#[ignore = "requires the release timing suite and a stable reference host"]
fn sustained_decisions_and_work_rates() {
    assert!(!cfg!(debug_assertions), "timing needs a release binary");
    let stops = stops::run();
    let stop_met = stops.launcher_acknowledgement_met
        && stops.launcher_release_met
        && stops.cooperative_return_met;
    let policy = measurement::policy();
    let schedule = performance::Schedule::default();
    let batches = performance::batches(&policy, schedule, || None, || false).unwrap();
    let shared =
        performance::owner_batches(&measurement::frozen(), schedule, || None, || false).unwrap();
    let rates = performance::throughput(&policy, || false).unwrap();
    let planning = performance::bell_planning(|| false).unwrap();
    let first_swing = performance::reference_swing().unwrap();
    let swings: Vec<_> = (0..100)
        .map(|_| performance::reference_swing().unwrap())
        .collect();
    let swing_time = stops::percentiles(swings.iter().map(|s| s.elapsed_ns).collect());
    let real_time = swings.iter().chain([&first_swing]).all(|s| {
        s.trials == 1
            && s.physics_steps == 20_000
            && s.feasible == 1
            && s.simulated_seconds_per_s >= 1.
    });
    let bell_met = rates[0].trials == 19
        && rates[0].physics_steps == 38_000
        && planning.snapshots == 100
        && planning.exhaustive.over_20_ms == 0;
    let coverage = schedule::complete(&batches, &shared, schedule, true);
    let within = coverage
        && batches
            .iter()
            .all(|b| b.decisions.p99_ns <= 1_000_000 && b.deadline_misses == 0 && b.refusals == 0)
        && shared
            .iter()
            .filter(|b| b.route == performance::Path::Prepared)
            .all(|b| b.decision_budget_met);
    measurement::record(
        &json!({"profile":"release","policy":"frozen-angle-rate-target",
        "seed":measurement::SEED,"schedule":schedule,"batches":batches,"owners":shared,"rate_bell":rates[0],
        "rate_swing":rates[1],"bell_planning":planning,
        "reference_swing":{"target_degrees":20,"step_ns":1_000_000,"period_ns":20_000_000,
            "source":"nominal teacher from rest","first_trial":first_swing,
            "elapsed":swing_time,"trials":swings,"real_time_met":real_time},
        "stop_samples":stops.cooperative,"stop":stops,"stop_budget_met":stop_met,
        "bell_budget_met":bell_met,"decision_budget_met":within,
        "schedule_and_traces_verified":coverage,"timing_budget_met":within && stop_met && real_time && bell_met}),
    );
    assert_eq!(planning.snapshots, 100);
    assert!(planning.owner_steps > planning.verification_steps);
    assert_eq!(
        planning.ranking_and_verification.total_ns,
        planning.ranking.total_ns + planning.verification.total_ns
    );
    assert_eq!(planning.decision.authority, "exhaustive simulator");
    assert_eq!(
        planning.decision.shortcut_qualified_in_trial,
        planning.ranking.total_ns + planning.verification.total_ns < planning.exhaustive.total_ns
            && planning.ranking_and_verification.decision_ns.worst_ns <= 20_000_000
            && planning.missed_feasible == 0
            && planning.cumulative_delay_ms == 0
            && planning.different_winners == 0,
    );
    assert!(
        within,
        "see batch percentiles, refusals and deadline misses"
    );
    assert!(
        bell_met,
        "incomplete bell comparison or late exhaustive decisions"
    );
    assert!(
        real_time,
        "a reference swing was incomplete, infeasible or slower than real time"
    );
    assert!(
        stop_met,
        "a stop or worker release missed its measured budget"
    );
}
