//! Fenced controller input and a single placement's private trial overlay.
use lince_scene::{
    doc::{DocOp, Document, Placement, Pose},
    ids::{DocumentId, SlotId},
};
use std::collections::VecDeque;

const MAX_EVENTS: usize = 64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fence(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    Stale,
    Revoked,
    QueueFull,
    InvalidInput,
}
pub struct Trial {
    source: DocumentId,
    revision: u64,
    slot: SlotId,
    base: Placement,
    pose: Pose,
    fence: Option<Fence>,
    last_fence: Fence,
    seq: Option<u64>,
    held: [i8; 3],
    queue: VecDeque<[i8; 3]>,
}
impl Trial {
    pub fn start(
        doc: &Document,
        revision: u64,
        slot: SlotId,
        grant: Fence,
    ) -> Result<Self, Failure> {
        let base = doc
            .placements
            .get(&slot)
            .ok_or(Failure::Unavailable)?
            .clone();
        Ok(Self {
            source: doc.id,
            revision,
            slot,
            pose: base.pose,
            base,
            fence: Some(grant),
            last_fence: grant,
            seq: None,
            held: [0; 3],
            queue: VecDeque::with_capacity(MAX_EVENTS),
        })
    }
    pub fn pose(&self) -> Pose {
        self.pose
    }
    pub fn input(&mut self, grant: Fence, seq: u64, axes: [i8; 3]) -> Result<(), Failure> {
        if self.fence != Some(grant) {
            return Err(Failure::Revoked);
        }
        if self.seq.is_some_and(|v| seq <= v) {
            return Err(Failure::Stale);
        }
        if axes.iter().any(|a| !(-1..=1).contains(a)) {
            return Err(Failure::InvalidInput);
        }
        if self.queue.len() == MAX_EVENTS {
            return Err(Failure::QueueFull);
        }
        self.seq = Some(seq);
        self.queue.push_back(axes);
        Ok(())
    }
    /// Advance once at the caller's input boundary in the placement's parent frame.
    pub fn advance(&mut self, metres: f64) -> Result<Pose, Failure> {
        if self.fence.is_none() {
            return Err(Failure::Revoked);
        }
        if !metres.is_finite() || metres < 0. {
            return Err(Failure::InvalidInput);
        }
        while let Some(axes) = self.queue.pop_front() {
            self.held = axes;
        }
        let norm = self
            .held
            .iter()
            .map(|&a| f64::from(a).powi(2))
            .sum::<f64>()
            .sqrt()
            .max(1.);
        let mut next = self.pose;
        for i in 0..3 {
            let distance = f64::from(self.held[i]) * metres / norm;
            if distance != 0. {
                next.at.offset[i] += distance;
                next.typed[i] = None;
            }
        }
        if !next.valid() {
            return Err(Failure::InvalidInput);
        }
        self.pose = next;
        Ok(next)
    }
    /// On blur, Escape, disconnect or revoke, release all held inputs and fence old events.
    pub fn release(&mut self) {
        self.fence = None;
        self.held = [0; 3];
        self.queue.clear();
    }
    /// Re-acquire a trial only with a freshly issued controller generation.
    pub fn resume(&mut self, grant: Fence) -> Result<(), Failure> {
        if self.fence.is_some() || grant.0 <= self.last_fence.0 {
            return Err(Failure::Stale);
        }
        self.fence = Some(grant);
        self.last_fence = grant;
        self.seq = None;
        Ok(())
    }
    pub fn discard(self) {}
    /// Return the ordinary guarded move for the caller's single accepted transaction.
    pub fn keep(
        self,
        doc: &Document,
        revision: u64,
        grant: Fence,
    ) -> Result<Option<DocOp>, Failure> {
        if self.fence != Some(grant) {
            return Err(Failure::Revoked);
        }
        if doc.id != self.source
            || revision != self.revision
            || doc.placements.get(&self.slot) != Some(&self.base)
        {
            return Err(Failure::Stale);
        }
        Ok((self.pose != self.base.pose).then_some(DocOp::Move {
            slot: self.slot,
            from: self.base.pose,
            to: self.pose,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discard_and_revocation_cannot_publish_while_keep_has_one_inverse() {
        let (mut doc, ids) = lince_scene::doc::bracket_assembly();
        let original = doc.clone();
        let token = Fence(1);
        let mut trial = Trial::start(&doc, 2, ids.first, token).unwrap();
        trial.input(token, 5, [1, 0, 0]).unwrap();
        trial.advance(2.).unwrap();
        trial.release();
        assert_eq!(trial.input(token, 6, [1, 0, 0]), Err(Failure::Revoked));
        trial.discard();
        assert_eq!(doc, original);
        let mut trial = Trial::start(&doc, 2, ids.second, token).unwrap();
        trial.input(token, 1, [0, 1, 0]).unwrap();
        trial.advance(1.).unwrap();
        let op = trial.keep(&doc, 2, token).unwrap().unwrap();
        let inverse = op.apply(&mut doc).unwrap();
        assert_ne!(doc, original);
        inverse.apply(&mut doc).unwrap();
        assert_eq!(doc, original);
    }
}
