use super::*;
use nucleus::DecimalValue;

pub(super) fn decimal(x: &Value) -> Result<DecimalValue, String> {
    if x.is_object() {
        return serde_json::from_value(x.clone()).map_err(error);
    }
    if let Some(n) = x.as_i64() {
        return Ok(DecimalValue::from_integer(i128::from(n)));
    }
    if let Some(n) = x.as_u64() {
        return Ok(DecimalValue::from_integer(i128::from(n)));
    }
    if let Some(s) = x.as_str() {
        return DecimalValue::parse_inferred(s).map_err(error);
    }
    DecimalValue::from_f64_lossy(nucleus::geist::numeric(x)?).map_err(error)
}

fn fresh(expires: i64) -> Result<(), String> {
    if now() >= expires {
        return Err("Decision expired".into());
    }
    Ok(())
}

fn finish(t: Trace) -> Result<Trace, String> {
    match t.status.as_str() {
        "committed" | "proposed" | "passed" => Ok(t),
        _ => Err(t
            .reason
            .clone()
            .unwrap_or_else(|| format!("{} requires reconciliation", t.ticket))),
    }
}

impl Context<'_> {
    pub(super) async fn preview(&self, draft: Draft, event: Value) -> Result<Value, String> {
        let signature = self.validate(&draft).await?;
        let reads = owners::sample(self.engine, self.actor, &draft).await?;
        let mut frame = Frame::new(reads.clone(), event, draft.initial.clone());
        let (values, _) = self.infer(&draft, &mut frame, &[]).await?;
        frame.model(values.clone());
        let mut decision = frame.resolve(&draft)?;
        for (call, review) in &mut decision.actions {
            *review |= owners::check(self.engine, self.actor, call).await?.1;
        }
        Ok(
            json!({"signature":signature,"reads":reads,"outputs":values,"decision":decision,"mode":"preview"}),
        )
    }

    pub(super) async fn invoke(
        &self,
        id: Revision,
        ticket: String,
        event: Value,
        review: bool,
        karma: Option<&Invocation>,
    ) -> Result<Trace, String> {
        let started = now();
        if ticket.trim().is_empty() || ticket.len() > 256 || ticket.contains(char::is_control) {
            return Err("Invalid invocation ticket".into());
        }
        if karma.is_none() && ticket.starts_with("karma:sha256:") {
            return Err("This ticket namespace is reserved for Karma activations".into());
        }
        if nucleus::json::encoded_len(&event).map_err(error)? > 4 << 20 {
            return Err("Provide a bounded event".into());
        }
        let h = self.store.get(&id)?;
        let fingerprint = digest(&(&id, &event, review, karma.map(|r| &r.input_digest)))?;
        if let Some(t) = self.store.trace(&id, &ticket)? {
            if t.fingerprint != fingerprint {
                return Err("Ticket already used for another decision".into());
            }
            return finish(t);
        }
        if h.status != Status::Enabled || h.pending.is_some() {
            return Err("Binding inactive or awaiting a decision".into());
        }
        let mut expires =
            composition::deadline(started.saturating_add(i64::from(h.draft.budget_ms)));
        if let Some(source) = karma {
            expires = expires.min(
                source
                    .issued_at_ms
                    .saturating_add(i64::from(source.binding.budget_ms)),
            );
        }
        let grant = self.validate(&h.draft).await?;
        if h.grant.as_ref() != Some(&grant) {
            return Err("Binding or provider changed. Reauthorize the behavior".into());
        }
        let reads = owners::sample(self.engine, self.actor, &h.draft).await?;
        fresh(expires)?;
        let mut frame = Frame::new(reads.clone(), event.clone(), h.memory.clone());
        let (outputs, next_state) = self.infer(&h.draft, &mut frame, &h.model).await?;
        frame.model(outputs.clone());
        let mut decision = frame.resolve(&h.draft)?;
        if let Some(signal) = karma.and_then(|k| k.binding.signal.as_ref()) {
            decimal(&decision.result)?;
            if decision.confidence_ppm.unwrap_or_default() < signal.minimum_confidence_ppm {
                return Err("Confidence is below the Signal threshold".into());
            }
        }
        let mut guards = Vec::with_capacity(decision.actions.len());
        for (call, needs_review) in &mut decision.actions {
            let (ready, confirm) = owners::check(self.engine, self.actor, call).await?;
            guards.push(ready.guard());
            *needs_review |= review || confirm;
        }
        let _lock = self.store.lock(&id.uid)?;
        if let Some(t) = self.store.trace(&id, &ticket)? {
            if t.fingerprint != fingerprint {
                return Err("Ticket conflict".into());
            }
            return finish(t);
        }
        let mut current = self.store.get(&id)?;
        if current.epoch != h.epoch
            || current.sequence != h.sequence
            || current.grant != h.grant
            || current.pending.is_some()
        {
            return Err("Stale decision. The binding changed".into());
        }
        if let Some(request) = karma {
            self.engine
                .revalidate_karma_geist(request)
                .await
                .map_err(error)?;
        }
        fresh(expires)?;
        let hold = decision.actions.iter().any(|(_, review)| *review);
        let trace = Trace {
            binding: id,
            ticket,
            sequence: h.sequence.checked_add(1).ok_or("Timeline exhausted")?,
            fingerprint,
            epoch: h.epoch,
            issued_at_ms: started,
            expires_at_ms: expires,
            reads,
            event,
            memory: h.memory,
            outputs,
            next_state,
            decision,
            guards,
            status: if hold { "proposed" } else { "prepared" }.into(),
            effects: vec![],
            reason: None,
        };
        current.pending = Some(trace.ticket.clone());
        current.sequence = trace.sequence;
        self.store.reserve(&trace)?;
        self.store.save(&current)?;
        if hold {
            return Ok(trace);
        }
        self.commit(current, trace, false, karma).await
    }

    pub(super) async fn review(
        &self,
        id: Revision,
        ticket: String,
        accept: bool,
    ) -> Result<Value, String> {
        let _lock = self.store.lock(&id.uid)?;
        let h = self.store.get(&id)?;
        let mut trace = self
            .store
            .trace(&id, &ticket)?
            .ok_or("No proposal for this ticket")?;
        if h.status != Status::Enabled
            || trace.status != "proposed"
            || trace.epoch != h.epoch
            || h.pending.as_ref() != Some(&ticket)
        {
            return Err("Proposal withdrawn or already decided".into());
        }
        if !accept {
            self.refuse(h, trace, "Declined by operator".to_string())?;
            return Ok(json!({"ticket":ticket,"status":"declined"}));
        }
        // Operator review starts a new, bounded commit window. The exact
        // submitted arguments, activation and original reads remain pinned.
        trace.expires_at_ms = now().saturating_add(i64::from(h.draft.budget_ms));
        self.commit(h, trace, true, None).await.map(|t| json!(t))
    }

    fn refuse(&self, mut h: Head, mut trace: Trace, reason: String) -> Result<(), String> {
        trace.status = if reason == "Declined by operator" {
            "declined"
        } else if trace.effects.is_empty() {
            "rejected"
        } else {
            "partial"
        }
        .into();
        trace.reason = Some(reason);
        self.store.record(&trace)?;
        h.pending = None;
        self.store.save(&h)
    }

    async fn dispatch(
        &self,
        h: &Head,
        t: &mut Trace,
        reviewed: bool,
        karma: Option<&Invocation>,
    ) -> Result<(), String> {
        let grant = self.validate(&h.draft).await?;
        if h.grant.as_ref() != Some(&grant) {
            return Err("The grant changed".into());
        }
        let mut prepared = Vec::with_capacity(t.decision.actions.len());
        for (call, _) in &t.decision.actions {
            let (ready, review) = owners::check(self.engine, self.actor, call).await?;
            if review && !reviewed {
                return Err("Owner now requires confirmation".into());
            }
            if t.guards.get(prepared.len()) != Some(&ready.guard()) {
                return Err("The proposed target changed".into());
            }
            prepared.push(ready);
        }
        if !prepared.is_empty() || reviewed {
            let actual = owners::sample(self.engine, self.actor, &h.draft).await?;
            if actual != t.reads {
                return Err("The observations changed before adoption".into());
            }
        }
        if let Some(source) = karma {
            self.engine
                .revalidate_karma_geist(source)
                .await
                .map_err(error)?;
        }
        fresh(t.expires_at_ms)?;
        for (index, ready) in prepared.into_iter().enumerate() {
            fresh(t.expires_at_ms)?;
            if let Some(source) = karma {
                self.engine
                    .revalidate_karma_geist(source)
                    .await
                    .map_err(error)?;
            }
            let ancestry = if reviewed && t.ticket.starts_with("karma:sha256:") {
                let source = self
                    .engine
                    .revalidate_karma_geist_review(
                        self.actor,
                        &t.binding.uid,
                        t.binding.revision,
                        &t.ticket,
                    )
                    .await
                    .map_err(error)?;
                Some(source.ancestry)
            } else {
                None
            };
            fresh(t.expires_at_ms)?;
            t.status = "dispatching".into();
            self.store.record(t)?;
            let call = &t.decision.actions[index].0;
            let dispatch = owners::apply(self.engine, self.actor, ready, call, t, index);
            let response = match ancestry {
                Some(chain) => store::karma::geist::ANCESTRY.scope(chain, dispatch).await?,
                None => dispatch.await?,
            };
            t.effects.push(response);
            t.status = "acknowledged".into();
            self.store.record(t)?;
        }
        Ok(())
    }

    async fn commit(
        &self,
        mut h: Head,
        mut t: Trace,
        reviewed: bool,
        karma: Option<&Invocation>,
    ) -> Result<Trace, String> {
        if let Err(e) = self.dispatch(&h, &mut t, reviewed, karma).await {
            if t.status == "dispatching" {
                t.status = "uncertain".into();
                t.reason = Some(e.clone());
                self.store.record(&t)?;
            } else {
                self.refuse(h, t, e.clone())?;
            }
            return Err(e);
        }
        t.status = if t.effects.is_empty() {
            "passed"
        } else {
            "committed"
        }
        .into();
        self.store.record(&t)?;
        h.pending = None;
        h.memory.clone_from(&t.decision.memory);
        h.model.clone_from(&t.next_state);
        self.store.save(&h)?;
        Ok(t)
    }

    pub(super) fn reconcile(
        &self,
        binding: Revision,
        ticket: String,
        applied: bool,
        evidence: String,
    ) -> Result<Value, String> {
        if evidence.trim().is_empty() || evidence.len() > 4096 {
            return Err("Record the owner receipt or the result of inspection".into());
        }
        let _lock = self.store.lock(&binding.uid)?;
        let mut h = self.store.get(&binding)?;
        let mut t = self
            .store
            .trace(&binding, &ticket)?
            .ok_or("Unknown decision")?;
        if h.pending.as_deref() != Some(ticket.as_str())
            || h.epoch != t.epoch
            || !matches!(
                t.status.as_str(),
                "uncertain" | "dispatching" | "prepared" | "acknowledged"
            )
        {
            return Err("Only the interrupted decision can be reconciled".into());
        }
        if applied && matches!(t.status.as_str(), "dispatching" | "uncertain") {
            t.effects
                .push(json!({"operator_confirmed":true,"evidence":evidence}));
        }
        if applied && t.effects.len() == t.decision.actions.len() {
            t.status = if t.effects.is_empty() {
                "passed"
            } else {
                "committed"
            }
            .into();
            h.memory.clone_from(&t.decision.memory);
            h.model.clone_from(&t.next_state);
        } else {
            t.status = if t.effects.is_empty() {
                "rejected"
            } else {
                "partial"
            }
            .into();
        }
        t.reason = Some(evidence);
        h.pending = None;
        self.store.record(&t)?;
        self.store.save(&h)?;
        Ok(json!(t))
    }

    pub(super) fn replay(&self, binding: &Revision, ticket: &str) -> Result<Value, String> {
        let t = self
            .store
            .trace(binding, ticket)?
            .ok_or("Unknown invocation")?;
        let path = self
            .store
            .folder(&binding.uid)
            .join(format!("draft-{}.json", binding.revision));
        let draft: Draft = archive::load(&path)?.ok_or("Missing original behavior")?;
        let mut frame = Frame::new(t.reads.clone(), t.event.clone(), t.memory.clone());
        frame.model(t.outputs.clone());
        let computed = frame.resolve(&draft)?;
        let matches = computed.actions.iter().map(|x| &x.0).eq(t
            .decision
            .actions
            .iter()
            .map(|x| &x.0))
            && computed.result == t.decision.result
            && computed.memory == t.decision.memory
            && computed.confidence_ppm == t.decision.confidence_ppm;
        Ok(json!({"trace":t,"recomputed":computed,"matches":matches,"external_calls":0}))
    }
}
