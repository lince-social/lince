//! Every live choice comes from the owner's legal plans. An optional
//! prediction can select a subset for comparison, never for execution.
use super::{Bell, BellPlan, BellScore, DEADLINE, PLAN_COUNT, simulate};
use serde::Serialize;

pub(super) struct Search {
    pub checked: [Option<BellScore>; PLAN_COUNT],
    pub best: Option<BellScore>,
    pub steps: u64,
}

impl Search {
    /// Simulate in canonical plan order. A restricted search is used only
    /// by the performance harness to measure the actual verification cost.
    pub fn run(
        start: Bell,
        plans: &[BellPlan],
        include: impl Fn(usize) -> bool,
        stop: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let mut result = Self {
            checked: [None; PLAN_COUNT],
            best: None,
            steps: 0,
        };
        for &plan in plans {
            if !plan.legal(start) || !include(plan.id) {
                continue;
            }
            if stop() {
                return Err("bell comparison cancelled".into());
            }
            let score = simulate(start, plan)?;
            result.checked[plan.id] = Some(score);
            result.steps += u64::from(DEADLINE - start.tick) * 20;
            if score.feasible() && result.best.is_none_or(|old| score.rank() < old.rank()) {
                result.best = Some(score);
            }
        }
        Ok(result)
    }

    pub fn command(&self) -> i8 {
        self.best.map_or(0, |s| s.plan.at(0))
    }
}

/// A partial ranking cannot be allowed to hide the winner, even in a
/// comparison. The passive plan counts once if already in the top three.
pub(super) fn shortlist(
    start: Bell,
    plans: &[BellPlan],
    ranked: &[BellScore],
) -> Result<[bool; PLAN_COUNT], String> {
    let mut seen = [false; PLAN_COUNT];
    let mut selected = [false; PLAN_COUNT];
    selected[0] = true;
    if ranked.len() != plans.iter().filter(|p| p.legal(start)).count()
        || ranked.windows(2).any(|w| w[0].rank() > w[1].rank())
    {
        return Err("incomplete or unordered bell ranking".into());
    }
    for (rank, score) in ranked.iter().enumerate() {
        let id = score.plan.id;
        if !score.plan.legal(start)
            || plans.get(id) != Some(&score.plan)
            || seen[id]
            || !score.clearance_rad.is_finite()
            || score.effort_nm_s != score.plan.effort()
            || score.strikes < start.strikes
            || (score.strikes > 0) != score.first_strike_ms.is_some()
            || (start.contact || score.clearance_rad <= 0.) && !score.contact
            || match start.first_strike_ms {
                Some(ms) => score.first_strike_ms != Some(ms),
                None => score.first_strike_ms.is_some_and(|ms| {
                    ms <= u16::from(start.tick) * 20 || ms > u16::from(DEADLINE) * 20
                }),
            }
        {
            return Err("invalid or duplicate bell prediction".into());
        }
        seen[id] = true;
        selected[id] |= rank < 3;
    }
    Ok(selected)
}

#[derive(Serialize)]
pub(super) struct Comparison {
    pub tick: u8,
    pub owner: Option<BellScore>,
    pub shortlist: Option<BellScore>,
    pub verified_ids: Vec<usize>,
    pub delay_ms: Option<u16>,
    pub extra_impulses: Option<u8>,
    pub unavailable: Option<String>,
}

impl Comparison {
    /// Compare the subset on the same snapshot, reusing the owner's
    /// results. No learned score participates in either measured verdict.
    pub fn new(
        start: Bell,
        plans: &[BellPlan],
        full: &Search,
        predictions: Result<&[BellScore], String>,
    ) -> Self {
        let mask = predictions.and_then(|ranked| shortlist(start, plans, ranked));
        let mut comparison = Self {
            tick: start.tick,
            owner: full.best,
            shortlist: None,
            verified_ids: Vec::with_capacity(4),
            delay_ms: None,
            extra_impulses: None,
            unavailable: None,
        };
        let selected = match mask {
            Ok(selected) => selected,
            Err(reason) => {
                comparison.unavailable = Some(reason);
                return comparison;
            }
        };
        for s in full
            .checked
            .iter()
            .flatten()
            .filter(|s| selected[s.plan.id])
        {
            comparison.verified_ids.push(s.plan.id);
            if s.feasible() && comparison.shortlist.is_none_or(|old| s.rank() < old.rank()) {
                comparison.shortlist = Some(*s);
            }
        }
        if let (Some(a), Some(b)) = (full.best, comparison.shortlist) {
            comparison.delay_ms = a
                .first_strike_ms
                .zip(b.first_strike_ms)
                .map(|(full_ms, short_ms)| short_ms.saturating_sub(full_ms));
            comparison.extra_impulses = Some(b.rank().1.saturating_sub(a.rank().1));
        }
        comparison
    }
}

/// Simulate the next committed interval in the reference branch. The ranker
/// inspects a copy of the previous snapshot after the action has settled.
pub(super) fn advance(
    live: &mut Bell,
    clearance: &mut f64,
    plans: &[BellPlan],
    ranked: &mut Vec<BellScore>,
    advise: impl FnOnce(Bell, &mut Vec<BellScore>) -> Result<(), String>,
    stop: &impl Fn() -> bool,
) -> Result<(Search, Comparison), String> {
    let start = *live;
    let full = Search::run(start, plans, |_| true, stop)?;
    live.step(full.command(), clearance)?;
    ranked.clear();
    let predictions = advise(start, ranked).map(|()| ranked.as_slice());
    let comparison = Comparison::new(start, plans, &full, predictions);
    Ok((full, comparison))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_identity_and_previous_strikes_survive_replanning() {
        let plans = super::super::plans();
        let start = Bell {
            tick: 99,
            strikes: 1,
            first_strike_ms: Some(100),
            ..Bell::default()
        };
        let mut mislabeled = plans[0];
        mislabeled.pushes[0] = 1;
        assert!(simulate(start, mislabeled).is_err());
        let owner = Search::run(start, &plans, |_| true, &|| false).unwrap();
        let mut scores: Vec<_> = owner.checked.iter().flatten().copied().collect();
        scores.sort_by_key(|s| s.rank());
        shortlist(start, &plans, &scores).unwrap();
        let first = scores[0];
        scores[0].first_strike_ms = Some(20);
        assert!(shortlist(start, &plans, &scores).is_err());
        scores[0] = first;
        scores[0].effort_nm_s += 1.;
        assert!(shortlist(start, &plans, &scores).is_err());
    }

    #[test]
    fn every_bell_decision_survives_an_unavailable_adviser() {
        let plans = super::super::plans();
        let mut live = Bell::default();
        let mut clearance = live.motion.angle - super::super::NEIGHBOR;
        let mut ranked = Vec::new();
        for tick in 0..DEADLINE {
            let (full, comparison) = advance(
                &mut live,
                &mut clearance,
                &plans,
                &mut ranked,
                |snapshot, _| {
                    assert_eq!(snapshot.tick, tick);
                    Err("unavailable model".into())
                },
                &|| false,
            )
            .unwrap();
            assert_eq!(comparison.tick, tick);
            assert_eq!(live.tick, tick + 1);
            assert!(comparison.unavailable.is_some());
            assert!(full.best.is_some_and(BellScore::feasible));
        }
        assert_eq!(live.strikes, 1);
        assert!(!live.contact && clearance > 0.);
    }

    #[test]
    fn failed_or_malformed_advice_preserves_the_exhaustive_bell_decision() {
        let start = Bell::default();
        let plans = super::super::plans();
        let owner = Search::run(start, &plans, |_| true, &|| false).unwrap();
        assert_eq!(owner.steps, 19 * 2_000);
        let mut ranking: Vec<_> = owner.checked.iter().flatten().copied().collect();
        ranking.sort_by_key(|s| s.rank());
        let best = ranking[0];
        assert!(best.feasible() && best.plan.at(0) != 0);
        let check = |advice| {
            let row = Comparison::new(start, &plans, &owner, advice);
            assert!(row.unavailable.is_some());
            assert!(row.verified_ids.is_empty());
            assert!(row.shortlist.is_none() && row.delay_ms.is_none());
            assert_eq!(row.owner.unwrap().plan, best.plan);
            assert_eq!(owner.command(), best.plan.at(0));
        };
        check(Err("unavailable model".into()));
        check(Ok(&ranking[1..]));
        let mut duplicate = ranking.clone();
        duplicate[1] = best;
        check(Ok(&duplicate));
        let mut invalid = ranking.clone();
        invalid[0].clearance_rad = f64::NAN;
        check(Ok(&invalid));
        let ok = Comparison::new(start, &plans, &owner, Ok(&ranking));
        assert!(ok.unavailable.is_none());
        assert_eq!(ok.shortlist.unwrap().plan, best.plan);
        assert_eq!(ok.delay_ms, Some(0));
    }
}
