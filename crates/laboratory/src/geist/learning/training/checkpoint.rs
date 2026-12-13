//! The same invariants apply before publication and after deserialization.
//! Cumulative logical work excludes re-generated supervised demonstrations
//! and abandoned rollouts. Those belong to the individual dispatch receipts.
use super::*;

pub(super) fn policy_digest(actor: &Network) -> Result<Digest, String> {
    Ok(digest(
        &serde_json::to_vec(actor).map_err(|e| e.to_string())?,
    ))
}

impl Trainer {
    pub(super) fn validate(&self) -> Result<(), String> {
        let (chunk, count) = if self.reinforcement {
            (RUNS, TRAIN)
        } else {
            (BATCH, TRAIN * swing::DECISIONS)
        };
        let completed = self.history.len();
        self.actor.validate()?;
        if self.engine != ENGINE
            || !(1..=20).contains(&self.epochs)
            || completed > usize::from(self.epochs)
            || self.cursor > count
            || !self.cursor.is_multiple_of(chunk)
            || (completed == usize::from(self.epochs) && self.cursor != 0)
            || !self.objective.is_finite()
            || (self.cursor == 0 && self.objective != 0.)
            || !self.critic.iter().all(|v| v.is_finite())
            || self.actor.schema() != Schema::AngleRateTarget
            || !self.adam.valid(self.actor.schema())
        {
            return Err("checkpoint solver, schema, cursor or optimizer mismatch".into());
        }

        let mut selected: Option<usize> = None;
        for (index, epoch) in self.history.iter().enumerate() {
            let v = &epoch.validation;
            if !epoch.objective.is_finite()
                || v.trials != 48
                || v.successes.iter().any(|&n| n > 16)
                || !(48..=VALIDATION_STEPS).contains(&v.steps)
                || v.worst.is_some() != (v.passed() < v.trials)
                || v.active_ms > v.all_active_ms
                || v.all_active_ms > v.steps
                || v.work_j > v.all_work_j
                || [
                    v.work_j,
                    v.all_work_j,
                    v.peak_error_deg,
                    v.settled_total_s,
                    v.max_overshoot_deg,
                ]
                .iter()
                .any(|n| !n.is_finite() || *n < 0.)
            {
                return Err("invalid checkpoint validation record".into());
            }
            if selected.is_none_or(|i| v.replaces(&self.history[i].validation)) {
                selected = Some(index);
            }
        }
        if selected != self.best.as_ref().map(|(_, i)| *i) {
            return Err("checkpoint selection disagrees with validation".into());
        }
        if let Some((best, i)) = &self.best {
            best.validate()?;
            if best.schema() != self.actor.schema()
                || policy_digest(best)? != self.history[*i].policy
            {
                return Err("checkpoint has different selected weights".into());
            }
        }
        if self.cursor == 0
            && let Some(last) = self.history.last()
            && policy_digest(&self.actor)? != last.policy
        {
            return Err("checkpoint differs from the last validated policy".into());
        }

        if self.reinforcement {
            self.validate_batches()
        } else {
            self.validate_demonstrations(count)
        }
    }

    fn validate_demonstrations(&self, count: usize) -> Result<(), String> {
        let labels = self.histogram.iter().copied().map(u64::from).sum::<u64>();
        if !self.batches.is_empty()
            || self.rollout.is_some()
            || self.critic != [0.; 5]
            || self.seen != self.cursor as u64
            || (labels != count as u64
                && !(labels == 0 && self.cursor == 0 && self.history.is_empty()))
        {
            return Err("checkpoint does not match the supervised data cursor".into());
        }
        let mut steps = labels * (swing::PERIOD_NS / 1_000_000);
        let mut updates = 0;
        for epoch in &self.history {
            steps += epoch.validation.steps;
            updates += (count / BATCH) as u32;
            if (steps, updates) != (epoch.steps, epoch.updates) {
                return Err("supervised epoch counters differ".into());
            }
        }
        updates += (self.cursor / BATCH) as u32;
        if (steps, updates) != (self.steps, self.adam.updates) {
            return Err("supervised checkpoint counters differ".into());
        }
        Ok(())
    }

    fn validate_batches(&self) -> Result<(), String> {
        const PER_EPOCH: usize = TRAIN / RUNS;
        let validated = self.history.len() * PER_EPOCH;
        if self.batches.len() != validated + self.cursor / RUNS {
            return Err("checkpoint does not match the PPO cursor".into());
        }
        let mut histogram = [0_u32; 3];
        let (mut steps, mut updates, mut seen) = (0_u64, 0_u32, 0_u64);
        for (i, batch) in self.batches.iter().enumerate() {
            if !batch.valid() {
                return Err("invalid PPO batch lengths".into());
            }
            for (count, n) in histogram.iter_mut().zip(batch.histogram) {
                *count += u32::from(n);
            }
            steps += u64::from(batch.steps);
            updates += batch.updates();
            if i >= validated {
                seen += 2 * u64::from(batch.decisions());
            } else if (i + 1).is_multiple_of(PER_EPOCH) {
                let epoch = &self.history[i / PER_EPOCH];
                steps += epoch.validation.steps;
                if (steps, updates) != (epoch.steps, epoch.updates) {
                    return Err("PPO epoch counters differ".into());
                }
            }
        }
        if histogram != self.histogram
            || (steps, updates, seen) != (self.steps, self.adam.updates, self.seen)
        {
            return Err("PPO checkpoint counters differ".into());
        }
        match (self.batches.last(), &self.rollout) {
            (None, None) => Ok(()),
            (Some(batch), Some(trace)) => {
                trace.validate()?;
                let index = self.batches.len() - 1;
                let seed = self.epoch_seed(index / PER_EPOCH);
                let cursor = index % PER_EPOCH * RUNS;
                let mut order = starts(Split::Train);
                Random(seed).shuffle(&mut order);
                let start = order[cursor];
                if trace.version != updates - batch.updates()
                    || trace.sampling_seed != Random(seed ^ cursor as u64).next()
                    || trace.start.seed != start.seed
                    || trace.start.motion != start.motion
                    || trace.start.target_degrees != start.target_degrees
                    || trace.steps > batch.steps
                    || trace.rows.len() > batch.decisions() as usize
                {
                    return Err("PPO trace does not belong to the last committed batch".into());
                }
                Ok(())
            }
            _ => Err("PPO batch and trace must be retained together".into()),
        }
    }
}
