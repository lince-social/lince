//! A scrub owns a fresh domain. There is no publisher, event sink or master
//! here. Only recorded inputs are delivered to the private domain.
use super::{CHUNKS, CaptureError, Checkpoint, MANIFEST, Recording, StateBytes, Time};
use std::{
    collections::BTreeSet,
    fs,
    time::{Duration, Instant},
};

pub struct Seek<D> {
    pub domain: D,
    pub checkpoint: Time,
    pub steps: u32,
    pub restore: Duration,
    pub replay: Duration,
    pub hash: u64,
}

impl Recording {
    /// Size of the manifest plus the actual, unique chunk files in this recording.
    pub fn stored_bytes(&self) -> Result<u64, CaptureError> {
        let mut bytes = fs::metadata(self.dir.join(MANIFEST))?.len();
        let mut seen = BTreeSet::new();
        for chunk in &self.chunks {
            if seen.insert(&chunk.hash) {
                let path = self.dir.join(CHUNKS).join(&chunk.hash);
                if self.missing.contains(&chunk.hash) && !path.exists() {
                    continue;
                }
                bytes = bytes.saturating_add(fs::metadata(path)?.len());
            }
        }
        Ok(bytes)
    }

    pub fn bytes_per_body_second(&self) -> Result<f64, CaptureError> {
        let (from, to) = self.coverage();
        if from >= to || self.bodies == 0 {
            return Err(CaptureError::Plan("no body-time coverage"));
        }
        Ok(self.stored_bytes()? as f64 / (super::seconds(to - from) * f64::from(self.bodies)))
    }

    /// Return state after the step ending at target, before inputs for the
    /// following step. A stopped recording includes its final pending inputs.
    pub fn seek<D: StateBytes>(
        &self,
        target: Time,
        fresh: impl FnOnce() -> D,
    ) -> Result<Seek<D>, CaptureError> {
        let n = self.checkpoints.partition_point(|c| c.time <= target);
        let checkpoint = n
            .checked_sub(1)
            .and_then(|k| self.checkpoints.get(k))
            .ok_or(CaptureError::NoCheckpoint)?;
        self.seek_from(checkpoint, target, fresh(), self.stride)
    }

    /// Independent of nearest-snapshot selection. Use for explicit comparisons
    /// or a measured stride, never as part of the bounded interactive seek.
    pub fn sequential<D: StateBytes>(
        &self,
        target: Time,
        fresh: impl FnOnce() -> D,
    ) -> Result<Seek<D>, CaptureError> {
        let first = self.checkpoints.first().ok_or(CaptureError::NoCheckpoint)?;
        self.seek_from(first, target, fresh(), u32::MAX)
    }

    fn seek_from<D: StateBytes>(
        &self,
        c: &Checkpoint,
        target: Time,
        mut copy: D,
        max_steps: u32,
    ) -> Result<Seek<D>, CaptureError> {
        let (begin, end) = self.coverage();
        let clock = copy.clock();
        if copy.name() != self.domain
            || clock.period != self.clock
            || self.clock == 0
            || self.stride == 0
            || c.time < begin
            || target < c.time
            || target > end
            || clock.ticks_at(target) - clock.ticks_at(c.time) > u64::from(max_steps)
        {
            return Err(CaptureError::Plan(
                "seek outside this domain, coverage or stride",
            ));
        }
        let from = usize::try_from(c.commands)
            .map_err(|_| CaptureError::Plan("invalid snapshot cursor"))?;
        let remaining = self
            .commands
            .get(from..)
            .ok_or(CaptureError::Plan("snapshot exceeds command log"))?;
        let before = Instant::now();
        copy.set_state_bytes(&c.bytes)?;
        let hash = copy.state_hash();
        if copy.now() != c.time || hash != c.hash {
            return Err(CaptureError::Mismatch {
                at: c.time,
                recorded: c.hash,
                replayed: hash,
            });
        }
        let restore = before.elapsed();
        let start = Instant::now();
        let mut steps = 0u32;
        let complete = self.end == Some(target) && self.missing.is_empty();
        let mut advance = |domain: &mut D, t: Time| -> Result<(), CaptureError> {
            if t < domain.now() {
                return Err(CaptureError::Plan("commands out of order"));
            }
            while domain.now() < t {
                let next = clock.next_after(domain.now()).unwrap_or(t).min(t);
                let old = domain.now();
                let advanced = domain.advance_to(next);
                if advanced.reached != next || domain.now() != next || next <= old {
                    return Err(CaptureError::Plan("replay clock stalled"));
                }
                if clock.ticks_at(next) > clock.ticks_at(old) {
                    steps = steps
                        .checked_add(1)
                        .ok_or(CaptureError::Plan("replay step overflow"))?;
                }
            }
            Ok(())
        };
        for cmd in remaining {
            if cmd.time > target || (cmd.time == target && !complete) {
                break;
            }
            advance(&mut copy, cmd.time)?;
            copy.set_input(cmd.port, cmd.value)?;
        }
        advance(&mut copy, target)?;
        let replay = start.elapsed();
        let hash = copy.state_hash();
        if complete
            && let Some(recorded) = self.final_hash
            && recorded != hash
        {
            return Err(CaptureError::Mismatch {
                at: target,
                recorded,
                replayed: hash,
            });
        }
        Ok(Seek {
            domain: copy,
            checkpoint: c.time,
            steps,
            restore,
            replay,
            hash,
        })
    }
}
