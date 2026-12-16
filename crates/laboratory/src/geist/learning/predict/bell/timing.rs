//! Time two searches from each successive owner snapshot. This separate
//! release measurement never enters a deterministic trial or its digest.
use super::{
    Bell, BellScore, DEADLINE, NEIGHBOR, Shadow, plans,
    search::{Search, shortlist},
};
use crate::geist::learning::performance::{Distribution, distribution, nanos};
use serde::Serialize;
use std::time::Instant;

#[derive(Serialize)]
pub struct Cost {
    pub total_ns: u64,
    pub decision_ns: Distribution,
    pub over_20_ms: usize,
}

fn cost(mut samples: Vec<u64>) -> Cost {
    Cost {
        total_ns: samples.iter().copied().fold(0, u64::saturating_add),
        decision_ns: distribution(&mut samples),
        over_20_ms: samples.iter().filter(|&&n| n > 20_000_000).count(),
    }
}

#[derive(Serialize)]
pub struct BellTiming {
    pub snapshots: u8,
    pub training_ns: u64,
    pub exhaustive: Cost,
    pub ranking: Cost,
    pub verification: Cost,
    pub ranking_and_verification: Cost,
    pub owner_steps: u64,
    pub verification_steps: u64,
    pub different_winners: u32,
    pub missed_feasible: u32,
    pub cumulative_delay_ms: u32,
    pub decision: Decision,
}

/// This decision describes only the measured comparison. Even a successful
/// run does not change which solver is allowed to issue the next impulse.
#[derive(Serialize)]
pub struct Decision {
    pub authority: &'static str,
    pub faster_including_verification: bool,
    pub matched_owner_choices: bool,
    pub met_all_deadlines: bool,
    pub shortcut_qualified_in_trial: bool,
}

impl Decision {
    fn assess(full: &Cost, advised: &Cost, different: u32, missed: u32, delay_ms: u32) -> Self {
        let faster = advised.total_ns < full.total_ns;
        let matched = different == 0 && missed == 0 && delay_ms == 0;
        let on_time = advised.over_20_ms == 0;
        Self {
            authority: "exhaustive simulator",
            faster_including_verification: faster,
            matched_owner_choices: matched,
            met_all_deadlines: on_time,
            shortcut_qualified_in_trial: faster && matched && on_time,
        }
    }
}

/// In the scored study, comparison can reuse exhaustive results. Here the
/// shortlist must actually pay for owner verification of each distinct plan.
pub fn bell_planning(stop: impl Fn() -> bool) -> Result<BellTiming, String> {
    let plans = plans();
    let start = Instant::now();
    let (shadow, _) = Shadow::train(&plans, &stop)?;
    let training_ns = nanos(start.elapsed());
    let mut ranked = Vec::<BellScore>::with_capacity(plans.len());
    let mut state = Bell::default();
    let mut clearance = state.motion.angle - NEIGHBOR;
    let mut full_times = Vec::with_capacity(DEADLINE as usize);
    let mut rank_times = Vec::with_capacity(DEADLINE as usize);
    let mut verification_times = Vec::with_capacity(DEADLINE as usize);
    let mut combined_times = Vec::with_capacity(DEADLINE as usize);
    let (mut owner_steps, mut verification_steps) = (0, 0);
    let (mut different_winners, mut missed_feasible, mut cumulative_delay_ms) = (0, 0, 0);
    while state.tick < DEADLINE {
        let mut exhaustive = || -> Result<_, String> {
            let t = Instant::now();
            let full = Search::run(state, &plans, |_| true, &stop)?;
            full_times.push(nanos(t.elapsed()));
            Ok(full)
        };
        let mut advised = || -> Result<_, String> {
            let t = Instant::now();
            shadow.rank(state, &plans, &mut ranked)?;
            let mask = shortlist(state, &plans, &ranked)?;
            let ranked_at = Instant::now();
            let short = Search::run(state, &plans, |id| mask[id], &stop)?;
            let end = Instant::now();
            rank_times.push(nanos(ranked_at.duration_since(t)));
            verification_times.push(nanos(end.duration_since(ranked_at)));
            combined_times.push(nanos(end.duration_since(t)));
            Ok(short)
        };
        // Alternate which implementation sees a given snapshot first.
        let (full, short) = if state.tick.is_multiple_of(2) {
            (exhaustive()?, advised()?)
        } else {
            let short = advised()?;
            (exhaustive()?, short)
        };
        owner_steps += full.steps;
        verification_steps += short.steps;
        different_winners += u32::from(full.best.map(|s| s.plan) != short.best.map(|s| s.plan));
        missed_feasible += u32::from(full.best.is_some() && short.best.is_none());
        if let (Some(a), Some(b)) = (
            full.best.and_then(|s| s.first_strike_ms),
            short.best.and_then(|s| s.first_strike_ms),
        ) {
            cumulative_delay_ms += u32::from(b.saturating_sub(a));
        }
        state.step(full.command(), &mut clearance)?;
    }
    let exhaustive = cost(full_times);
    let ranking_and_verification = cost(combined_times);
    let decision = Decision::assess(
        &exhaustive, &ranking_and_verification, different_winners, missed_feasible, cumulative_delay_ms,
    );
    Ok(BellTiming {
        snapshots: state.tick,
        training_ns,
        exhaustive,
        ranking: cost(rank_times),
        verification: cost(verification_times),
        ranking_and_verification,
        owner_steps,
        verification_steps,
        different_winners,
        missed_feasible,
        cumulative_delay_ms,
        decision,
    })
}

#[cfg(test)]
#[test]
fn fewer_verified_steps_cannot_hide_a_slow_or_disagreeing_bell_decision() {
    let full = cost(vec![15_000_000; 2]);
    let fast = cost(vec![10_000_000; 2]);
    let assess = |trial: &Cost, changed, missed, delay| {
        Decision::assess(&full, trial, changed, missed, delay).shortcut_qualified_in_trial
    };
    assert!(assess(&fast, 0, 0, 0));
    assert!(!assess(&full, 0, 0, 0));
    assert!(!assess(&cost(vec![20_000_001, 1]), 0, 0, 0));
    assert!(!assess(&fast, 1, 0, 0));
    assert!(!assess(&fast, 0, 1, 0));
    assert!(!assess(&fast, 0, 0, 1));
}
