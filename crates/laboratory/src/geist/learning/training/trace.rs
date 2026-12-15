//! A compact ledger for every committed PPO batch and one complete,
//! chronological episode from the most recent batch. No solver work is
//! performed while loading a checkpoint or validating a report.
use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Batch {
    pub steps: u32,
    pub histogram: [u16; 3],
}

impl Batch {
    pub fn add(&mut self, rows: &[Rollout], steps: u32) {
        self.steps += steps;
        for row in rows {
            self.histogram[row.chosen as usize] += 1;
        }
    }

    pub fn decisions(&self) -> u32 {
        self.histogram.iter().copied().map(u32::from).sum()
    }

    pub fn updates(&self) -> u32 {
        2 * self.decisions().div_ceil(BATCH as u32)
    }

    pub fn valid(&self) -> bool {
        // Each episode may end inside its last decision on a hard stop.
        let decisions = self.decisions();
        let per_decision = (swing::PERIOD_NS / 1_000_000) as u32;
        (RUNS as u32..=(RUNS * swing::DECISIONS) as u32).contains(&decisions)
            && (decisions * per_decision - RUNS as u32 * (per_decision - 1)
                ..=decisions * per_decision)
                .contains(&self.steps)
    }
}

/// Frozen behavior policy and value baseline, independent of the selected
/// deployment artifact. The start identifies the scene RNG. The sampling
/// seed reproduces the stochastic decisions under this exact policy version.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolloutEvidence {
    pub start: Start,
    pub sampling_seed: u64,
    pub version: u32,
    pub(super) actor: Network,
    pub(super) critic: [f32; 5],
    pub steps: u32,
    pub rows: Vec<Rollout>,
}

impl RolloutEvidence {
    pub(crate) fn validate(&self) -> Result<(), String> {
        self.actor.validate()?;
        let n = self.rows.len();
        if self.start.split != Split::Train
            || self.actor.schema() != Schema::AngleRateTarget
            || !self.critic.iter().all(|v| v.is_finite())
            || !(1..=swing::DECISIONS).contains(&n)
        {
            return Err("invalid PPO trace source or length".into());
        }
        let steps = (n as u64 * swing::PERIOD_NS) / 1_000_000;
        let last = &self.rows[n - 1];
        if last.horizon == last.failure
            || (last.horizon && (n != swing::DECISIONS || u64::from(self.steps) != steps))
            || !(steps - swing::PERIOD_NS / 1_000_000 + 1..=steps).contains(&u64::from(self.steps))
        {
            return Err("invalid PPO trace end".into());
        }
        // Check the retained behavior policy against the original sampling
        // stream. A checksum alone cannot establish which action it drew.
        let mut rng = Random(self.sampling_seed);
        let mut observation = Observation {
            motion: self.start.motion,
            target_rad: f64::from(self.start.target_degrees).to_radians(),
            elapsed_ns: None,
            mask: [true; 3],
        };
        let mut last_active = None;
        for (i, row) in self.rows.iter().enumerate() {
            let at_ns = i as u64 * swing::PERIOD_NS;
            observation.elapsed_ns = last_active.map(|when: u64| at_ns - when);
            let expected = observation.features();
            if row.at_ns != at_ns
                || row.mask != observation.mask
                || (i == 0 && row.x != expected)
                || row.x[3..] != expected[3..]
                || sample(&self.actor, row.x, row.mask, &mut rng)? != (row.chosen, row.old_log_p)
            {
                return Err(format!("inconsistent PPO behavior at decision {i}"));
            }
            if row.chosen != Pulse::Pass {
                last_active = Some(at_ns);
            }
        }
        let mut next = 0.;
        let mut gae = 0.;
        for (i, row) in self.rows.iter().enumerate().rev() {
            if row.segment_end {
                gae = 0.;
            }
            gae = row.reward + 0.99 * next - row.value + 0.99 * 0.95 * gae;
            next = row.value;
            if row.version != self.version
                || row.seed != self.start.seed
                || row.sampling_seed != self.sampling_seed
                || !row.mask[row.chosen as usize]
                || !row.x.iter().all(|v| v.is_finite())
                || !row.old_log_p.is_finite()
                || row.old_log_p > 0.
                || !row.reward.is_finite()
                || !row.advantage.is_finite()
                || row.advantage != gae
                || row.value != value(&self.critic, &critic_features(&row.x, i))
                || row.applied_nm != row.chosen.torque()
                || row.segment_end != ((i + 1).is_multiple_of(BATCH) || i + 1 == n)
                || (i + 1 < n && (row.failure || row.horizon))
            {
                return Err(format!("invalid PPO trace decision {i}"));
            }
        }
        Ok(())
    }

    /// Explicit, metered replay. Reproduce every sampled action, reward,
    /// value, segment and ending, including early excursion failures.
    pub fn replay(&self) -> Result<u32, String> {
        self.validate()?;
        let (rows, steps) = rollout(
            &self.actor,
            &self.critic,
            self.version,
            self.start,
            self.sampling_seed,
        )?;
        if steps != self.steps || rows != self.rows {
            return Err("stochastic replay differs from the retained episode".into());
        }
        Ok(steps)
    }
}
