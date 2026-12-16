//! Optional, blind comparisons of synchronized clips. The caller supplies
//! digests of authorized clips, never a judge's live access to the scene.
use super::Random;
use crate::geist::Digest;
use crate::geist::goals::Score;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub policy: Digest,
    pub clip: Digest,
    pub start_and_disturbances: Digest,
    pub duration_ns: u64,
    pub score: Score,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub enum Preference {
    Left,
    Right,
    Tie,
    Neither,
    Unsure,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Judge {
    Human,
    Model {
        model: Digest,
        prompt: Digest,
        cost_micros: u64,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Presentation {
    pub request: u64,
    pub clips: [Digest; 2],
    pub duration_ns: u64,
    pub evidence: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Judgment {
    pub request: u64,
    pub policies: [Digest; 2],
    pub stimulus: Digest,
    pub rubric: Digest,
    pub judge: Judge,
    pub preference: Preference,
    pub evaluation_only: bool,
    pub infeasible_choice: bool,
    pub contradicts: Option<u64>,
}

impl Judgment {
    pub fn winner(&self) -> Option<Digest> {
        match self.preference {
            Preference::Left => Some(self.policies[0]),
            Preference::Right => Some(self.policies[1]),
            _ => None,
        }
    }
}

struct Pair {
    policies: [Digest; 2],
    stimulus: Digest,
    feasible: [bool; 2],
    evaluation_only: bool,
}

/// An explicit budget of zero disables the queue. Side reversal consumes
/// another comparison. A declined or failed request never grants a retry.
pub struct Comparisons {
    task: Digest,
    rubric: Digest,
    remaining: u16,
    cost_left: u64,
    next: u64,
    random: Random,
    pending: BTreeMap<u64, Pair>,
    records: Vec<Judgment>,
}

impl Comparisons {
    pub fn new(task: Digest, rubric: Digest, seed: u64, budget: u16, cost_micros: u64) -> Self {
        Self {
            task,
            rubric,
            remaining: budget,
            cost_left: cost_micros,
            next: 1,
            random: Random(seed),
            pending: BTreeMap::new(),
            records: Vec::new(),
        }
    }

    pub fn present(
        &mut self,
        left: &Candidate,
        right: &Candidate,
        evaluation_only: bool,
    ) -> Result<Presentation, &'static str> {
        if self.remaining == 0 || self.pending.len() >= 64 {
            return Err("comparison budget exhausted or queue full");
        }
        if left.start_and_disturbances != right.start_and_disturbances
            || left.score.task != self.task
            || right.score.task != self.task
            || left.duration_ns == 0
            || left.duration_ns != right.duration_ns
            || left.policy == right.policy
        {
            return Err("clips do not share one task and stimulus");
        }
        let stimulus = left.start_and_disturbances;
        if self
            .records
            .iter()
            .any(|j| j.stimulus == stimulus && j.evaluation_only != evaluation_only)
            || self
                .pending
                .values()
                .any(|p| p.stimulus == stimulus && p.evaluation_only != evaluation_only)
        {
            return Err("feedback evaluation split overlap");
        }
        let mut candidates = [left, right];
        let previous = self.records.iter().rev().find(|j| {
            j.stimulus == stimulus
                && j.policies.contains(&left.policy)
                && j.policies.contains(&right.policy)
        });
        let reverse = previous.map_or_else(
            || self.random.next() & 1 == 1,
            |j| j.policies[0] == left.policy,
        );
        if reverse {
            candidates.swap(0, 1);
        }
        let request = self.next;
        let evidence = crate::geist::fingerprint(
            &(
                self.task,
                self.rubric,
                stimulus,
                left.duration_ns,
                request,
                candidates.map(|c| (c.policy, c.clip)),
                evaluation_only,
            ),
            4096,
        )
        .map_err(|_| "Invalid comparison identity")?
        .0;
        self.next += 1;
        self.remaining -= 1;
        self.pending.insert(
            request,
            Pair {
                policies: candidates.map(|c| c.policy),
                feasible: candidates.map(|c| c.score.feasible()),
                stimulus,
                evaluation_only,
            },
        );
        Ok(Presentation {
            request,
            clips: candidates.map(|c| c.clip),
            duration_ns: left.duration_ns,
            evidence,
        })
    }

    pub fn answer(
        &mut self,
        request: u64,
        judge: Judge,
        preference: Preference,
    ) -> Result<&Judgment, &'static str> {
        let pair = self.pending.get(&request).ok_or("expired comparison")?;
        if let Judge::Model { cost_micros, .. } = &judge {
            if pair.evaluation_only {
                return Err("fresh human evaluation required");
            }
            self.cost_left = self
                .cost_left
                .checked_sub(*cost_micros)
                .ok_or("judge budget exceeded")?;
        }
        let mut row = Judgment {
            request,
            judge,
            preference,
            policies: pair.policies,
            stimulus: pair.stimulus,
            rubric: self.rubric,
            evaluation_only: pair.evaluation_only,
            contradicts: None,
            infeasible_choice: match preference {
                Preference::Left => !pair.feasible[0],
                Preference::Right => !pair.feasible[1],
                Preference::Tie => !pair.feasible.iter().all(|ok| *ok),
                Preference::Neither | Preference::Unsure => false,
            },
        };
        if let Some(winner) = row.winner() {
            row.contradicts = self
                .records
                .iter()
                .find(|old| {
                    old.stimulus == pair.stimulus
                        && old.policies.contains(&winner)
                        && old
                            .winner()
                            .is_some_and(|w| pair.policies.contains(&w) && w != winner)
                })
                .map(|old| old.request);
        }
        self.pending.remove(&request);
        self.records.push(row);
        self.records.last().ok_or("feedback unavailable")
    }

    pub fn records(&self) -> &[Judgment] {
        &self.records
    }

    /// Pairwise probability error on fresh human comparisons only. Return
    /// no score when all votes abstained or either candidate is unavailable.
    pub fn held_out_error(&self, candidates: &[Candidate]) -> Option<(usize, f64)> {
        let ranks: BTreeMap<_, _> = self.rank(candidates).into_iter().collect();
        let mut n = 0;
        let mut loss = 0.0;
        for j in &self.records {
            if !j.evaluation_only || j.infeasible_choice || !matches!(&j.judge, Judge::Human) {
                continue;
            }
            let (Some(a), Some(b)) = (ranks.get(&j.policies[0]), ranks.get(&j.policies[1])) else {
                continue;
            };
            let observed = match j.preference {
                Preference::Left => 1.0,
                Preference::Right => 0.0,
                Preference::Tie => 0.5,
                Preference::Neither | Preference::Unsure => continue,
            };
            let predicted = 1.0 / (1.0 + (b - a).exp());
            loss += (predicted - observed).powi(2);
            n += 1;
        }
        (n > 0).then(|| (n, loss / n as f64))
    }

    /// Bradley–Terry updates over a finite candidate set. Hard constraints
    /// are checked again on the current evaluator before returning a policy.
    pub fn rank(&self, candidates: &[Candidate]) -> Vec<(Digest, f64)> {
        let mut scores: BTreeMap<_, _> = candidates
            .iter()
            .filter(|c| c.score.task == self.task && c.score.feasible())
            .map(|c| (c.policy, 0.0_f64))
            .collect();
        for _ in 0..12 {
            for j in &self.records {
                if j.evaluation_only || j.infeasible_choice {
                    continue;
                }
                let [left, right] = j.policies;
                let (Some(&a), Some(&b)) = (scores.get(&left), scores.get(&right)) else {
                    continue;
                };
                let desired = match j.preference {
                    Preference::Left => 1.0,
                    Preference::Right => 0.0,
                    Preference::Tie => 0.5,
                    _ => continue,
                };
                let change = 0.1 * (desired - 1.0 / (1.0 + (b - a).exp()));
                scores.insert(left, a + change);
                scores.insert(right, b - change);
            }
        }
        let mut result: Vec<_> = scores.into_iter().collect();
        result.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        result
    }
}

/// Replay a private comparison history on the same versioned evidence. The
/// UI and headless clients both ask for the next blind presentation before
/// recording a vote. Caller-supplied policy IDs cannot silently change which
/// side was visible when the judge answered.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub task: Digest,
    pub rubric: Digest,
    pub seed: u64,
    pub budget: u16,
    pub cost_micros: u64,
    pub candidates: Vec<Candidate>,
    pub votes: Vec<Vote>,
    pub next: Option<Match>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Match {
    pub first: usize,
    pub second: usize,
    pub evaluation_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vote {
    pub pair: Match,
    pub viewed: Presentation,
    pub judge: Judge,
    pub preference: Preference,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub next: Option<Presentation>,
    pub records: Vec<Judgment>,
    pub ranking: Vec<(Digest, f64)>,
    pub human_validation: Option<(usize, f64)>,
    pub remaining: u16,
    pub cost_left: u64,
}

impl Study {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Report, String> {
        if !(2..=4096).contains(&self.candidates.len())
            || self.budget > 4096
            || self.votes.len() > usize::from(self.budget)
            || self
                .candidates
                .iter()
                .any(|c| c.score.task != self.task || c.duration_ns == 0)
        {
            return Err("Invalid task, candidate count or comparison budget".into());
        }
        let mut queue = Comparisons::new(
            self.task,
            self.rubric,
            self.seed,
            self.budget,
            self.cost_micros,
        );
        let show = |q: &mut Comparisons, pair: Match| {
            let a = self
                .candidates
                .get(pair.first)
                .ok_or("Unknown first candidate")?;
            let b = self
                .candidates
                .get(pair.second)
                .ok_or("Unknown second candidate")?;
            if a.clip == b.clip {
                return Err("Duplicate comparison clip");
            }
            q.present(a, b, pair.evaluation_only)
        };
        for vote in self.votes {
            if stop() {
                return Err("Feedback cancelled".into());
            }
            let shown = show(&mut queue, vote.pair)?;
            if vote.viewed != shown {
                return Err("Comparison source or display order changed".into());
            }
            queue.answer(shown.request, vote.judge, vote.preference)?;
        }
        let next = self.next.map(|pair| show(&mut queue, pair)).transpose()?;
        // Rank by policy only when every provided trial of that policy is
        // feasible. A later qualifying clip cannot hide an earlier failure.
        let failed: std::collections::BTreeSet<_> = self
            .candidates
            .iter()
            .filter(|c| !c.score.feasible())
            .map(|c| c.policy)
            .collect();
        let eligible: Vec<_> = self
            .candidates
            .into_iter()
            .filter(|c| !failed.contains(&c.policy))
            .collect();
        let ranking = queue.rank(&eligible);
        let human_validation = queue.held_out_error(&eligible);
        Ok(Report {
            next,
            ranking,
            human_validation,
            records: queue.records,
            remaining: queue.remaining,
            cost_left: queue.cost_left,
        })
    }
}
