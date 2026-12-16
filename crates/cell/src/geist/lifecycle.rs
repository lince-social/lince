//! A Rule can start and stop a finite schedule. It cannot grant itself a
//! binding or resume an operator pause. A tick retains its originating Rule.
use super::*;
use nucleus::karma::GeistOperation;

pub(super) fn performs(call: &Call, operation: GeistOperation) -> bool {
    call.owner == "laboratory"
        && match operation {
            GeistOperation::Train => call.member == "train",
            GeistOperation::Experiment => {
                matches!(call.member.as_str(), "model" | "study" | "site")
            }
            _ => false,
        }
}

pub(super) fn result(op: GeistOperation, draft: &Draft, epoch: u64) -> Result<Value, String> {
    let wake = draft
        .wake
        .as_ref()
        .ok_or("Choose a binding with a finite schedule")?;
    let next = epoch.checked_add(1).ok_or("Generation exhausted")?;
    Ok(json!({"operation":op,"epoch":next,"period_ms":wake.period_ms,"limit":wake.limit}))
}

impl Context<'_> {
    pub(super) async fn scheduled_source(
        &self,
        head: &Head,
        ticket: &str,
    ) -> Result<Option<Invocation>, String> {
        if !ticket.starts_with("wake:") {
            return Ok(None);
        }
        let Some(start) = &head.started_by else {
            if head.draft.wake.as_ref().is_some_and(|w| w.on_start) {
                return Err("This schedule is waiting for Karma Start".into());
            }
            return Ok(None);
        };
        let source = self
            .engine
            .revalidate_karma_geist_start(
                self.actor,
                &head.binding.uid,
                head.binding.revision,
                start,
            )
            .await
            .map_err(error)?;
        if !head.permits(&source) {
            return Err("The starting Rule no longer owns this activation".into());
        }
        Ok(Some(source))
    }

    pub(super) async fn control(
        &self,
        id: Revision,
        ticket: String,
        event: Value,
        source: &Invocation,
    ) -> Result<Trace, String> {
        let _lock = self.store.lock(&id.uid)?;
        let mut h = self.store.before_reservation(&id)?;
        let op = source.binding.operation;
        let fingerprint = digest(&(&id, &event, source.binding.review, &source.input_digest))?;
        if let Some(t) = self.store.trace(&id, &ticket)? {
            if t.fingerprint != fingerprint || t.control != Some(op) {
                return Err("Conflicting activation ticket".into());
            }
            return decisions::finish(t);
        }
        if h.status != Status::Enabled || !h.permits(source) {
            return Err("The operator must enable and authorize the binding".into());
        }
        let result = result(op, &h.draft, h.epoch)?;
        let activity = self.activity(&h)?;
        let running = activity["consumed"]
            .as_u64()
            .zip(activity["wake"]["limit"].as_u64())
            .is_some_and(|(used, limit)| used < limit);
        match op {
            GeistOperation::Start if running => {
                return Err("Stop the current schedule before starting again".into());
            }
            GeistOperation::Stop if activity.is_null() => {
                return Err("No active schedule to stop".into());
            }
            _ => {}
        }
        self.engine
            .revalidate_karma_geist(source)
            .await
            .map_err(error)?;
        if op == GeistOperation::Stop
            && !source.binding.review
            && h.pending
                .as_deref()
                .is_some_and(|key| key.starts_with("wake:"))
        {
            self.store.withdraw(&mut h)?;
        }
        if h.pending.is_some() {
            return Err("Resolve the pending decision first".into());
        }
        let t = Trace {
            children: Vec::new(), usage: None, admitted:false,
            ephemeral: false,
            destinations: None,
            binding: id,
            ticket,
            sequence: h.sequence.checked_add(1).ok_or("Timeline exhausted")?,
            fingerprint,
            epoch: h.epoch,
            issued_at_ms: source.issued_at_ms,
            expires_at_ms: source
                .issued_at_ms
                .saturating_add(i64::from(source.binding.budget_ms)),
            control: Some(op),
            reads: Default::default(),
            event,
            memory: h.memory.clone(),
            outputs: Default::default(),
            next_state: vec![],
            decision: Resolved {
                actions: vec![],
                memory: h.memory.clone(),
                result,
                confidence_ppm: None,
            },
            guards: vec![],
            status: if source.binding.review {
                "proposed"
            } else {
                "prepared"
            }
            .into(),
            effects: vec![],
            reason: None,
        };
        h.pending = Some(t.ticket.clone());
        h.sequence = t.sequence;
        self.store.reserve(&t)?;
        self.store.save(&h)?;
        if source.binding.review {
            return Ok(t);
        }
        self.commit_control(h, t, Some(source)).await
    }

    async fn prepare_control(
        &self,
        h: &Head,
        t: &Trace,
        source: Option<&Invocation>,
    ) -> Result<Head, String> {
        let mut next = h.clone();
        next.accept(t)?;
        let reads = if t.control == Some(GeistOperation::Start) {
            if source.is_none() {
                h.endpoints.current(self.engine)?;
            }
            next.endpoints =
                owners::Endpoints::resolve(self.engine, self.actor, &h.draft, Some(&h.endpoints))
                    .await?;
            let grant = self.validate(&h.draft).await?;
            if h.grant.as_ref() != Some(&grant) {
                return Err("Reauthorize the changed binding before starting".into());
            }
            Some(owners::sample(self.engine, self.actor, &h.draft).await?)
        } else {
            None
        };
        if let Some(source) = source {
            self.engine
                .revalidate_karma_geist(source)
                .await
                .map_err(error)?;
        } else {
            let approved = self
                .engine
                .revalidate_karma_geist_review(
                    self.actor,
                    &h.binding.uid,
                    h.binding.revision,
                    &t.ticket,
                )
                .await
                .map_err(error)?;
            if t.control != Some(approved.binding.operation)
                || !h.permits(&approved)
            {
                return Err("The activation grant changed before review".into());
            }
        }
        if now() >= t.expires_at_ms {
            return Err("Activation expired".into());
        }
        if let Some(reads) = reads {
            next.endpoints.current(self.engine)?;
            if h.grant.as_ref() != Some(&self.grant_key(&h.draft)?) {
                return Err("Provider changed while starting this schedule".into());
            }
            // The new cursor is dormant until its epoch becomes current. Stop
            // retires the old cursor by committing the next generation.
            self.arm(&next, &reads)?;
        }
        Ok(next)
    }

    pub(super) async fn commit_control(
        &self,
        h: Head,
        mut t: Trace,
        source: Option<&Invocation>,
    ) -> Result<Trace, String> {
        let next = match self.prepare_control(&h, &t, source).await {
            Ok(next) => next,
            Err(e) => {
                self.refuse(h, t, e.clone())?;
                return Err(e);
            }
        };
        t.status = "committed".into();
        t.effects.push(t.decision.result.clone());
        self.store.record(&t)?;
        self.store.save(&next)?;
        self.retire(&h.binding);
        self.host.reschedule(self.actor,&h.binding);
        if t.control == Some(GeistOperation::Stop)
            && let Err(reason) = owners::release(self.engine, self.actor, &h).await
        {
            t.reason = Some(format!("Schedule stopped. Owner release failed: {reason}"));
            self.store.record(&t)?;
        }
        Ok(t)
    }
}
