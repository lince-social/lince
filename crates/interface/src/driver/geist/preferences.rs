//! Blind, local judgments of synchronized wind trials. The operator sees the
//! same physical samples for A and B. Labels, design and scores stay out of
//! the comparison until the vote has been recorded.
use lince_laboratory::geist::{
    Digest, digest,
    learning::feedback::{Candidate, Comparisons, Judge, Preference, Presentation},
    wind::Comparison,
};
use std::fmt::Write;

const PERIOD_NS: u64 = 100_000_000;
const DURATION_NS: u64 = 10_000_000_000;
const RUBRIC: &str = "Which motion do you prefer during the gust and recovery?";
const SAMPLES: [usize; 6] = [19, 38, 44, 54, 64, 94];

/// Wind's reference clip has one sample per 100 ms. The two held gusts
/// still constrain the admissible results even though they are never shown.
type MotionClip = [(f64, f64); SAMPLES.len()];

pub(super) struct Review {
    seed: u64,
    candidates: Vec<Candidate>,
    samples: Vec<MotionClip>,
    pairs: Vec<[usize; 2]>,
    comparisons: Comparisons,
    pending: Option<Presentation>,
}

impl Review {
    pub(super) fn new(c: &Comparison, seed: u64) -> Result<Self, String> {
        if !(2..=4).contains(&c.candidates.len()) {
            return Err("Compare motion needs two or more wind alternatives.".into());
        }
        let task = c.candidates[0].score.task;
        let stimulus = digest(b"wind/reference/1/rest/8@0/10@4/6@6/end@10");
        let mut candidates: Vec<Candidate> = Vec::with_capacity(c.candidates.len());
        let mut samples = Vec::with_capacity(c.candidates.len());
        for entry in &c.candidates {
            if entry.score.task != task
                || entry.results.len() != 3
                || entry.score.feasible() != entry.results.iter().all(|m| m.feasible)
            {
                return Err(
                    "Wind alternatives must share a task and all three gust checks.".into(),
                );
            }
            let trace = &entry.results[0].trace;
            if trace.len() != (DURATION_NS / PERIOD_NS) as usize
                || trace
                    .iter()
                    .enumerate()
                    .any(|(i, &(time, angle, rate, torque))| {
                        time != (i as u64 + 1) * PERIOD_NS
                            || !angle.to_degrees().is_finite()
                            || !rate.to_degrees().is_finite()
                            || !torque.is_finite()
                    })
            {
                return Err("A wind trace is incomplete or out of step.".into());
            }
            let policy = digest(
                &serde_json::to_vec(&(
                    entry.mode,
                    entry.design,
                    entry.gains,
                    entry.results[0].swap_ns,
                ))
                .map_err(|error| error.to_string())?,
            );
            if candidates.iter().any(|prior| prior.policy == policy) {
                return Err("Choose two distinct wind alternatives.".into());
            }
            // Two controllers may produce identical motion. Preserve their
            // distinct clip identities even in that case.
            let clip =
                digest(&serde_json::to_vec(&(policy, trace)).map_err(|error| error.to_string())?);
            samples.push(SAMPLES.map(|i| {
                let (_, angle, rate, _) = trace[i];
                (angle.to_degrees(), rate.to_degrees())
            }));
            candidates.push(Candidate {
                policy,
                clip,
                start_and_disturbances: stimulus,
                duration_ns: DURATION_NS,
                score: entry.score.clone(),
            });
        }

        // Start with admissible pairs when available. Repeat the round once
        // so the comparison queue can reverse each pair and flag conflicts.
        let mut pairs = Vec::new();
        for a in 0..candidates.len() {
            for b in a + 1..candidates.len() {
                pairs.push([a, b]);
            }
        }
        pairs.sort_by_key(|pair| {
            pair.iter()
                .filter(|&&i| !candidates[i].score.feasible())
                .count()
        });
        let budget = (2 * pairs.len()) as u16;
        Ok(Self {
            seed,
            candidates,
            samples,
            pairs,
            comparisons: Comparisons::new(task, digest(RUBRIC.as_bytes()), seed, budget, 0),
            pending: None,
        })
    }

    pub(super) fn reopen(c: &Comparison, seed: u64, bytes: &[u8]) -> Result<Self, String> {
        let data: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut review = Self::new(c, seed)?;
        for answer in data["judgments"].as_array().ok_or("Missing votes")? {
            let preference =
                serde_json::from_value(answer["preference"].clone()).map_err(|e| e.to_string())?;
            review.present()?;
            review.vote(preference)?;
        }
        if review.records()? != bytes {
            return Err("Votes do not match these motions".into());
        }
        Ok(review)
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    fn clip(&self, key: Digest) -> Result<&MotionClip, String> {
        self.candidates
            .iter()
            .position(|c| c.clip == key)
            .and_then(|i| self.samples.get(i))
            .ok_or_else(|| "The comparison no longer matches this wind trial.".into())
    }

    pub(super) fn present(&mut self) -> Result<String, String> {
        let pair = match self.pending {
            Some(shown) => shown,
            None => {
                let index = self.comparisons.records().len();
                if index >= 2 * self.pairs.len() {
                    return Err(
                        "Both rounds are complete. Keep the result to save the votes.".into(),
                    );
                }
                let [a, b] = self.pairs[index % self.pairs.len()];
                let shown =
                    self.comparisons
                        .present(&self.candidates[a], &self.candidates[b], false)?;
                self.pending = Some(shown);
                shown
            }
        };
        let [a, b] = pair.clips;
        let left = self.clip(a)?;
        let right = self.clip(b)?;
        let mut text =
            format!("{RUBRIC}\nWind changes at 4 s and 6 s. Read angle (°) and speed (°/s).");
        for ((&i, &(q1, w1)), &(q2, w2)) in SAMPLES.iter().zip(left).zip(right) {
            let time = (i + 1) as f64 / 10.0;
            write!(
                text,
                "\n{time:.1} s   A {q1:+.2} / {w1:+.2}   B {q2:+.2} / {w2:+.2}"
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(text)
    }

    pub(super) fn vote(
        &mut self,
        preference: Preference,
    ) -> Result<(String, Option<usize>), String> {
        let shown = self.pending.ok_or("Compare motion before voting.")?;
        let judgment = self
            .comparisons
            .answer(shown.request, Judge::Human, preference)?;
        self.pending = None;
        let winner = judgment.winner();
        let rejected = judgment.infeasible_choice;
        let conflict = judgment.contradicts;
        let (mut text, selection) = match winner {
            None => {
                let label = match preference {
                    Preference::Tie => "Tie",
                    Preference::Neither => "Neither",
                    _ => "Unsure",
                };
                (format!("{label} recorded. Selection unchanged."), None)
            }
            Some(_) if rejected => (
                "Vote recorded. That motion failed a physical check. Selection unchanged.".into(),
                None,
            ),
            Some(policy) => {
                let ranking = self.comparisons.rank(&self.candidates);
                let &(best, score) = ranking.first().ok_or("No feasible wind alternative.")?;
                // Avoid using digest order to break a tie against the current
                // explicit choice, including a comparison with a failed run.
                let preferred = if ranking.iter().any(|&(id, s)| id == policy && s == score) {
                    policy
                } else {
                    best
                };
                let index = self
                    .candidates
                    .iter()
                    .position(|c| c.policy == preferred)
                    .ok_or("The preferred wind alternative is unavailable.")?;
                (
                    format!(
                        "Vote recorded. Result {} leads among feasible motions. Use Keep result to save it.",
                        index + 1
                    ),
                    Some(index),
                )
            }
        };
        if let Some(previous) = conflict {
            write!(
                text,
                " This differs from vote {previous}. Both votes are retained."
            )
            .map_err(|e| e.to_string())?;
        }
        Ok((text, selection))
    }

    /// Private branch evidence. A pending prompt is never a judgment.
    pub(super) fn records(&self) -> Result<Vec<u8>, String> {
        let candidates: Vec<_> = self
            .candidates
            .iter()
            .enumerate()
            .map(|(index, c)| {
                serde_json::json!({
                    "index":index, "policy":c.policy, "clip":c.clip, "feasible":c.score.feasible(),
                })
            })
            .collect();
        serde_json::to_vec(&serde_json::json!({
            "version":1, "seed":self.seed, "task":self.candidates[0].score.task,
            "rubric":RUBRIC, "duration_ns":DURATION_NS,
            "sample_ns":SAMPLES.map(|i| (i as u64 + 1) * PERIOD_NS),
            "candidates":candidates, "judgments":self.comparisons.records(),
        }))
        .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_laboratory::geist::wind::{Mode, compare};

    #[test]
    fn a_blind_vote_follows_the_shuffled_side_and_keeps_both_judgments() {
        let trial = compare(&[Mode::Design, Mode::Open]).unwrap();
        let mut review = Review::new(&trial, 17).unwrap();
        assert!(review.vote(Preference::Right).is_err());
        let text = review.present().unwrap();
        assert!(text.contains("4.5 s   A") && text.contains("   B "));
        assert!(!text.contains("Design") && !text.contains("Open"));
        assert_eq!(text, review.present().unwrap());
        let first = review.pending.unwrap();
        let left = review
            .candidates
            .iter()
            .position(|c| c.clip == first.clips[0])
            .unwrap();
        assert_eq!(review.vote(Preference::Left).unwrap().1, Some(left));
        assert!(review.vote(Preference::Right).is_err());
        review.present().unwrap();
        let next = review.pending.unwrap();
        assert_eq!(first.clips[0], next.clips[1]);
        review.vote(Preference::Left).unwrap();
        let records: serde_json::Value =
            serde_json::from_slice(&review.records().unwrap()).unwrap();
        assert_eq!(records["judgments"].as_array().unwrap().len(), 2);
        assert_eq!(records["judgments"][1]["contradicts"], first.request);
        assert!(review.present().is_err());
        let bytes = review.records().unwrap();
        let restored = Review::reopen(&trial, 17, &bytes).unwrap();
        assert_eq!(restored.records().unwrap(), bytes);
        assert!(Review::reopen(&trial, 18, &bytes).is_err());
    }

    #[test]
    fn physical_failures_and_abstentions_never_change_selection() {
        let mut trial = compare(&[Mode::Passive, Mode::Design]).unwrap();
        let mut review = Review::new(&trial, 7).unwrap();
        review.present().unwrap();
        let choice = if review.pending.unwrap().clips[0] == review.candidates[0].clip {
            Preference::Left
        } else {
            Preference::Right
        };
        assert_eq!(review.vote(choice).unwrap().1, None);
        for response in [Preference::Neither, Preference::Unsure, Preference::Tie] {
            let mut review = Review::new(&trial, 27).unwrap();
            review.present().unwrap();
            assert_eq!(review.vote(response).unwrap().1, None);
        }
        trial.candidates[1].results[0].trace[3].0 += 1;
        assert!(Review::new(&trial, 7).is_err());
    }
}
