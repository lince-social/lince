use super::*;

#[derive(Clone, Debug)]
pub(super) struct HeldReview {
    pub(super) record: RecordKey,
    pub(super) token: CrossingReview,
    expected: Option<lince_wire::Change>,
}

impl HeldReview {
    pub(super) fn finish(self, row: Row, emitted: bool, out: &mut Outbox) {
        if !emitted {
            self.token.revoke();
        }
        out.content.push(DynContentEvent::ReviewedRelease {
            row,
            record: self.record,
            review: self.token,
            emitted,
        });
    }
}

impl World {
    pub(super) fn decision(&self, mv: &RecordMove) -> Decision {
        decide(
            &self.trig,
            mv,
            &Book {
                rules: &self.rules,
                eligible_inside: &self.eligible_inside,
            },
            &self.trigger_settings(),
        )
    }

    fn proposed_release(&self, row: Row, record: RecordKey) -> Option<RecordMove> {
        let body = self.body(row)?;
        let held = body.held.as_ref()?;
        if body.record != Some(record) {
            return None;
        }
        let mut into = Vec::new();
        if !body.exempt() {
            self.areas.membership(
                held.target,
                self.settings.spatial,
                &mut into,
                &mut Vec::new(),
                &mut Vec::new(),
            );
        }
        let mut left = Vec::new();
        let mut entered = Vec::new();
        diff_sorted(&held.pickup_inside, &into, &mut entered, &mut left);
        let existing = self.record_areas.get(&record);
        let count = |area: &AreaId| {
            existing
                .and_then(|v| v.binary_search_by_key(area, |a| a.0).ok().map(|i| v[i].1))
                .unwrap_or(0)
        };
        left.retain(|a| count(a) == 1);
        entered.retain(|a| count(a) == 0);
        let mut inside = self.record_inside(record);
        inside.retain(|a| left.binary_search(a).is_err());
        inside.extend(&entered);
        inside.sort_unstable();
        Some(RecordMove {
            tick: self.tick,
            record,
            row,
            left,
            entered,
            inside,
            released: true,
        })
    }

    pub(super) fn review(
        &mut self,
        row: Row,
        record: RecordKey,
        review: CrossingReview,
        out: &mut Outbox,
    ) {
        let Some(mv) = self.proposed_release(row, record) else {
            review.answer(Err("The held Record has changed."));
            return;
        };
        let decision = self.decision(&mv);
        let slot = self.slot_of(row).expect("reviewed body");
        let held = self.slots[slot]
            .as_mut()
            .and_then(|body| body.held.as_mut())
            .expect("reviewed hold");
        if let Some(old) = held.review.take() {
            old.finish(row, false, out);
        }
        let outcome = match decision {
            Decision::Nothing => Ok(None),
            Decision::Write(change) => Ok(Some(change)),
            Decision::Suspend { .. } => Err(crate::triggers::CONFLICT_MESSAGE),
            Decision::Pause { .. } => Err("Review the repeated Area crossing before moving again."),
            Decision::Defer => Err("Wait for the previous Area change before moving again."),
        };
        held.review = Some(HeldReview {
            record,
            token: review.clone(),
            expected: outcome.clone().ok().flatten(),
        });
        review.answer(outcome.map(|change| (self.id, change)));
    }

    pub(super) fn invalidate_reviews(&self) {
        for &row in &self.held {
            if let Some(check) = self
                .body(row)
                .and_then(|b| b.held.as_ref())
                .and_then(|h| h.review.as_ref())
            {
                check.token.revoke();
            }
        }
    }

    pub(super) fn reviewed_release(
        &mut self,
        mv: RecordMove,
        review: &HeldReview,
        out: &mut Outbox,
    ) -> bool {
        let decision = self.decision(&mv);
        self.update_eligibility(mv.record, &mv.entered);
        for area in &mv.left {
            self.eligible_inside.remove(&(*area, mv.record));
        }
        let Decision::Write(change) = &decision else {
            return false;
        };
        if !review.token.valid()
            || review.token.digest().is_none()
            || Some(change) != review.expected.as_ref()
        {
            return false;
        }
        self.trig.commit(&mv, &decision, &self.trigger_settings());
        out.content.push(DynContentEvent::ReviewedWrite {
            world: self.id,
            row: mv.row,
            change: change.clone(),
            review: review.token.clone(),
        });
        true
    }
}
