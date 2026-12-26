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

pub(super) fn finish(t: Trace) -> Result<Trace, String> {
    match t.status.as_str() {
        "committed" | "proposed" | "passed" => Ok(t),
        _ => Err(t
            .reason
            .clone()
            .unwrap_or_else(|| format!("{} requires reconciliation", t.ticket))),
    }
}

pub(super) struct Observation {
    pub epoch: u64,
    pub at: i64,
    pub reads: Fields<Value>,
}

impl Context<'_> {
    pub(super) async fn preview(&self, draft: Draft, event: Value) -> Result<Value, String> {
        let signature = self.validate(&draft).await?;
        let reads = owners::sample(self.engine, self.actor, &draft).await?;
        let mut frame = Frame::new(reads.clone(), event, draft.initial.clone());
        let (values, _) = self.infer(&draft, &mut frame, &[], None).await?;
        frame.model(values.clone());
        let (mut decision, routes) = frame.resolve_indexed(&draft)?;
        for ((call, review),index) in decision.actions.iter_mut().zip(routes) {
            *review |= owners::check_action(self.engine, self.actor, call, &draft.actions[index]).await?.1;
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
        self.invoke_observed(id,ticket,event,review,karma,None).await
    }

    pub(super) async fn invoke_observed(
        &self,
        id: Revision,
        ticket: String,
        event: Value,
        review: bool,
        karma: Option<&Invocation>,
        observation: Option<Observation>,
    ) -> Result<Trace,String> {
        let started = observation.as_ref().map_or_else(now,|o|o.at);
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
        if observation.as_ref().is_some_and(|o|o.epoch!=h.epoch) {
            return Err("The observed binding was retired".into());
        }
        let fingerprint = digest(&(&id, &event, review, karma.map(|r| &r.input_digest),
            engine::operation_origin::current_fiote()))?;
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
        let limits = match &h.draft.runtime { Runtime::Graph(g) => Some(g.limits.clone()), _ => None };
        let run = self.invoke_scoped(h, id, ticket, event, review, karma, started, expires, fingerprint, observation);
        if let Some(limits) = limits {
            composition::bounded(&limits,expires,run).await
        } else {
            run.await
        }
    }

    async fn invoke_scoped(&self, h:Head, id:Revision, ticket:String, event:Value, review:bool,
        karma:Option<&Invocation>, started:i64, mut expires:i64, fingerprint:String,
        observation: Option<Observation>) -> Result<Trace,String> {
        let mut retired = self.host.retired.subscribe();
        let endpoints =
            owners::Endpoints::resolve(self.engine, self.actor, &h.draft, Some(&h.endpoints))
                .await?;
        let grant = self.validate(&h.draft).await?;
        if h.grant.as_ref() != Some(&grant) {
            return Err("Binding or provider changed. Reauthorize the behavior".into());
        }
        self.scheduled_source(&h, &ticket).await?;
        let reads = match owners::complete_sample(self.engine, self.actor, &h.draft,
            observation.map(|o|o.reads).unwrap_or_default()).await {
            Ok(reads) => reads,
            Err(error) => {
                if super::appearance::paints(&h.draft) {
                    owners::release(self.engine, self.actor, &h).await?;
                }
                return Err(error);
            }
        };
        events::validate(&h,&ticket,&event,&reads,self.engine,&mut expires)?;
        composition::charge(nucleus::json::encoded_len(&(&reads,&event)).map_err(error)?)?;
        fresh(expires)?;
        endpoints.current(self.engine)?;
        let mut trace = Trace {
            initiator: engine::operation_origin::current_fiote(),
            children: Vec::new(), usage: None, admitted:false,
            ephemeral: matches!(&h.draft.runtime, Runtime::Graph(g) if !g.retain),
            destinations: None,
            binding: id.clone(),
            ticket,
            sequence: h.sequence.checked_add(1).ok_or("Timeline exhausted")?,
            fingerprint,
            epoch: h.epoch,
            issued_at_ms: started,
            expires_at_ms: expires,
            reads,
            event,
            memory: h.memory.clone(),
            outputs: Fields::new(),
            next_state: vec![],
            decision: Resolved {
                actions: vec![],
                memory: Fields::new(),
                result: Value::Null,
                confidence_ppm: None,
            },
            guards: vec![],
            status: "evaluating".into(),
            effects: vec![],
            reason: None,
            control: None,
        };
        let external = match &h.draft.runtime {
            Runtime::Rule => false,
            Runtime::Graph(g) => g.nodes.values().any(|n| n.processor.external()
                || matches!(n.processor, nucleus::geist::graph::Processor::Model { .. })),
            _ => true,
        };
        let _lease = if external {
            let _lock = self.store.lock(&id.uid)?;
            if let Some(old) = self.store.trace(&id, &trace.ticket)? {
                if old.fingerprint != trace.fingerprint {
                    return Err("Ticket conflict".into());
                }
                return finish(old);
            }
            let mut current = self.store.before_reservation(&id)?;
            if current.epoch != h.epoch
                || current.sequence != h.sequence
                || current.pending.is_some()
                || current.grant != h.grant
            {
                return Err("Stale decision. The binding changed".into());
            }
            let lease = self.store.lock(&format!("evaluation/{}", id.uid))?;
            current.pending = Some(trace.ticket.clone());
            current.sequence = trace.sequence;
            current.endpoints = endpoints.clone();
            self.store.reserve(&trace)?;
            self.store.save(&current)?;
            Some(lease)
        } else {
            None
        };
        let cancel = async {
            while retired.changed().await.is_ok() {
                if !matches!(self.store.get(&id), Ok(current) if current.epoch == h.epoch) {
                    break;
                }
            }
        };
        let remaining =
            std::time::Duration::from_millis(expires.saturating_sub(now()).max(0) as u64);
        let result = tokio::select! {
            biased;
            _ = cancel => Err("The activation was retired".to_owned()),
            _ = tokio::time::sleep(remaining) => Err("Decision expired".to_owned()),
            result = self.evaluate(&h, &mut trace, review, karma, &endpoints) => result,
        };
        let _lock = self.store.lock(&id.uid)?;
        if !external && let Some(old) = self.store.trace(&id, &trace.ticket)? {
            if old.fingerprint != trace.fingerprint {
                return Err("Ticket conflict".into());
            }
            return finish(old);
        }
        let mut current = if external {
            self.store.get(&id)?
        } else {
            self.store.before_reservation(&id)?
        };
        if current.epoch != h.epoch
            || current.rules != h.rules
            || current.grant != h.grant
            || if external {
                current.sequence != trace.sequence
                    || current.pending.as_ref() != Some(&trace.ticket)
            } else {
                current.sequence != h.sequence || current.pending.is_some()
            }
        {
            return Err("Stale decision. The binding changed".into());
        }
        let admission = result.and_then(|()| {
            endpoints.current(self.engine)?;
            fresh(trace.expires_at_ms)
        });
        if let Err(reason) = admission {
            if external {
                if self.store.trace(&id, &trace.ticket)?.is_some_and(|t| t.status == "command-pending") {
                    trace.status = "command-uncertain".into();
                    trace.reason = Some(reason.clone());
                    self.store.record(&trace)?;
                    return Err("Command interrupted. Reconcile external effects before running again".into());
                }
                self.refuse(current, trace, reason.clone())?;
            }
            return Err(reason);
        }
        let hold = trace.decision.actions.iter().any(|(_, review)| *review);
        if hold && trace.ephemeral {
            let reason = "This owner requires deferred review. Explicitly permit retention first".to_string();
            if external { self.refuse(current, trace, reason.clone())?; }
            return Err(reason);
        }
        if matches!(h.draft.runtime, Runtime::Graph(_)) {
            trace.destinations = Some(trace.children.len());
        }
        trace.admitted=true;
        trace.status = if hold { "proposed" } else { "prepared" }.into();
        let direct_event = !external && !hold && trace.ephemeral && trace.ticket.starts_with("event:")
            && current.endpoints == endpoints
            && matches!(&current.draft.runtime, Runtime::Graph(g) if g.trigger.is_some())
            && matches!(trace.decision.actions.as_slice(), [(call, _)] if call.owner == "engine")
            && trace.children.len() == 1;
        current.endpoints = endpoints;
        current.pending = Some(trace.ticket.clone());
        current.sequence = trace.sequence;
        if external {
            self.store.record(&trace)?;
        } else if !direct_event {
            self.store.reserve(&trace)?;
            self.store.save(&current)?;
        }
        if hold {
            return Ok(trace);
        }
        self.commit(current, trace, false, karma, direct_event).await
    }

    async fn evaluate(
        &self,
        h: &Head,
        trace: &mut Trace,
        review: bool,
        karma: Option<&Invocation>,
        endpoints: &owners::Endpoints,
    ) -> Result<(), String> {
        let mut frame = Frame::new(trace.reads.clone(), trace.event.clone(), h.memory.clone());
        if let Some(request) = karma {
            self.engine
                .revalidate_karma_geist(request)
                .await
                .map_err(error)?;
        }
        endpoints.current(self.engine)?;
        fresh(trace.expires_at_ms)?;
        if !matches!(h.draft.runtime, Runtime::Rule)
            && h.grant.as_ref() != Some(&self.grant_key(&h.draft)?)
        {
            return Err("Provider changed before inference".into());
        }
        let inference = self.infer(&h.draft, &mut frame, &h.model, Some((&h.binding, h.epoch)));
        let (outputs, next_state) = if let Runtime::Graph(g) = &h.draft.runtime {
            graph::meter(&self.store, trace, g, inference).await?
        } else {
            inference.await?
        };
        endpoints.current(self.engine)?;
        frame.model(outputs.clone());
        trace.outputs = outputs;
        trace.next_state = next_state;
        let (mut decision, routes) = frame.resolve_indexed(&h.draft)?;
        for (ordinal, (call, _)) in decision.actions.iter_mut().enumerate() {
            owners::bind_canvas_occurrence(self.engine, self.actor, call,
                (&trace.binding, trace.epoch, &trace.ticket, ordinal)).await?;
        }
        if let Runtime::Graph(g) = &h.draft.runtime {
            for (ordinal, &action) in routes.iter().enumerate() {
                let call = &decision.actions[ordinal].0;
                let group = g.groups.iter().find(|v| v.actions.contains(&action)).map(|v|&v.key);
                trace.children.push(archive::Destination {
                    action, receipt:None, withdrawn:false, payload: digest(call)?,
                    key: digest(&("geist.destination.v2",&trace.binding,trace.epoch,&trace.ticket,
                        group, action, &call.subject, &call.part, ordinal))?,
                    attempts: vec![], evidence: vec![],
                });
            }
            if !g.signals.is_empty() {
                trace.children.push(archive::Destination {
                    action: h.draft.actions.len(), receipt:None, withdrawn:false,
                    key: digest(&("geist.publication.v2",&trace.binding,trace.epoch,&trace.ticket))?,
                    payload: digest(&(&g.signals, &trace.outputs))?,
                    attempts: vec![], evidence: vec![],
                });
            }
            if let Some((kind,name)) = events::channel(h,&trace.ticket) {
                trace.children.push(archive::Destination {
                    action:h.draft.actions.len()+1, receipt:None, withdrawn:false,
                    key:digest(&("geist.occurrence.v2",&trace.binding,trace.epoch,&trace.ticket))?,
                    payload:digest(&(kind,name))?, attempts:vec![],evidence:vec![],
                });
            }
        }
        trace.decision = decision;
        if let Some(source) = karma {
            use nucleus::karma::GeistOperation;
            if trace.decision.actions.iter().any(|(call, _)| owners::workspace_sharing(call)) {
                return Err("Karma cannot delegate a participant's workspace access.".into());
            }
            if matches!(source.origin, store::karma::geist::Origin::Operand { .. })
                && !trace.next_state.is_empty() {
                return Err("A fresh Rule calculation cannot advance model memory".into());
            }
            if let Some(signal) = source.binding.signal.as_ref() {
                decimal(&trace.decision.result)?;
                if trace.decision.confidence_ppm.unwrap_or_default() < signal.minimum_confidence_ppm
                {
                    return Err("Confidence is below the Signal threshold".into());
                }
            }
            if matches!(
                source.binding.operation,
                GeistOperation::Train | GeistOperation::Experiment
            ) && !trace
                .decision
                .actions
                .iter()
                .any(|(call, _)| lifecycle::performs(call, source.binding.operation))
            {
                return Err(
                    "The decision did not select the requested Laboratory operation".into(),
                );
            }
        }
        for ((call, needs_review),index) in trace.decision.actions.iter_mut().zip(routes) {
            let (ready, confirm) = owners::check_action(self.engine, self.actor, call, &h.draft.actions[index]).await?;
            trace.guards.push(ready.guard());
            *needs_review |= review || confirm;
        }
        if let Some(request) = karma {
            self.engine
                .revalidate_karma_geist(request)
                .await
                .map_err(error)?;
        }
        self.scheduled_source(h, &trace.ticket).await?;
        if !matches!(h.draft.runtime, Runtime::Rule)
            && h.grant.as_ref() != Some(&self.grant_key(&h.draft)?)
        {
            return Err("Provider changed during inference".into());
        }
        Ok(())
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
        if let Runtime::Graph(graph) = &h.draft.runtime {
            if graph.trigger.is_some() || !graph.signals.is_empty() ||
                graph.nodes.values().any(|n| n.inputs.values().any(|e| e.timing.is_some())) {
                fresh(trace.expires_at_ms)?;
            }
        } else {
            trace.expires_at_ms = now().saturating_add(i64::from(h.draft.budget_ms));
        }
        if trace.control.is_some() {
            return self.commit_control(h, trace, None).await.map(|t| json!(t));
        }
        self.resume_delivery(h,trace).await
    }

    pub(super) async fn redeliver(
        &self, binding: Revision, ticket: String, evidence: String,
    ) -> Result<Value,String> {
        if evidence.trim().is_empty() || evidence.len() > 4096 {
            return Err("Record how the owner confirmed non-application".into());
        }
        let _lock = self.store.lock(&binding.uid)?;
        let head = self.store.get(&binding)?;
        let Runtime::Graph(g) = &head.draft.runtime else {
            return Err("This behavior has no delivery policy".into());
        };
        let mut t = self.store.trace(&binding,&ticket)?.ok_or("Unknown decision")?;
        if head.status != Status::Enabled || head.epoch != t.epoch || head.sequence != t.sequence
            || head.pending.as_deref() != Some(ticket.as_str()) || t.ephemeral || t.control.is_some()
            || !matches!(t.status.as_str(), "uncertain"|"dispatching"|"acknowledged"|"prepared")
            || ticket.starts_with("child:") {
            return Err("No live, retained decision awaiting recovery".into());
        }
        fresh(t.expires_at_ms)?;
        let i = t.unresolved().or_else(||t.waiting()).ok_or("No unacknowledged destination")?;
        let child = &mut t.children[i];
        if child.attempts.len() >= 8 || !g.groups.iter()
            .any(|group| group.retry_unapplied && group.actions.contains(&child.action))
            || t.decision.actions.get(i).is_none_or(|(_,review)| *review && child.attempts.is_empty()) {
            return Err("The destination does not permit another attempt".into());
        }
        if ticket.starts_with("karma:") {
            self.engine.revalidate_karma_geist_review(self.actor, &binding.uid,
                binding.revision, &ticket).await.map_err(error)?;
        }
        child.evidence.push(evidence);
        t.status = "prepared".into();
        t.reason = None;
        self.store.record(&t)?;
        self.resume_delivery(head,t).await
    }

    async fn resume_delivery(&self,h:Head,t:Trace)->Result<Value,String> {
        let expires=t.expires_at_ms;
        let allowance=t.usage.as_ref().and_then(|u|u.remaining.clone());
        if matches!(h.draft.runtime, Runtime::Graph(_)) && allowance.is_none()
            && t.decision.actions.iter().any(|(c,_)|c.owner=="geist") {
            return Err("No reserved budget for deferred child operations".into());
        }
        let work=self.commit(h,t,true,None,false);
        if let Some(left)=allowance {
            composition::bounded(&left,expires,work).await.map(|v|json!(v))
        } else {
            work.await.map(|v|json!(v))
        }
    }

    pub(super) fn refuse(
        &self,
        mut h: Head,
        mut trace: Trace,
        reason: String,
    ) -> Result<(), String> {
        trace.status = if reason == "Declined by operator" {
            "declined"
        } else if trace.effects.is_empty() {
            "rejected"
        } else {
            "partial"
        }
        .into();
        trace.reason = Some(reason);
        h.advance(&trace);
        self.store.record(&trace)?;
        h.pending = None;
        self.store.save(&h)
    }

    pub(super) async fn begin_dispatch(&self, h: &Head, t: &mut Trace, index: usize, direct_event: bool) -> Result<(), String> {
        let prior = std::mem::replace(&mut t.status, "dispatching".into());
        if let Some(child) = t.children.get_mut(index) {
            child.attempts.push(nucleus::new_uid("attempt"));
        }
        let fence = async {
            if direct_event {
                self.store.dispatch_intent(t)?;
            } else {
                self.store.record(t)?;
            }
            fresh(t.expires_at_ms)?;
            if t.effects.is_empty() && t.ticket.starts_with("event:")
                && let Runtime::Graph(g) = &h.draft.runtime
                && let Some(trigger) = &g.trigger
            {
                let call = h.draft.reads.get(&trigger.source).ok_or("Missing trigger")?;
                let live = owners::read(self.engine, self.actor, call).await?;
                if t.reads.get(&trigger.source) != Some(&live) {
                    return Err("The native event source changed before dispatch".to_string());
                }
            }
            h.endpoints.current(self.engine)?;
            fresh(t.expires_at_ms)
        }.await;
        if let Err(reason) = fence {
            if let Some(child) = t.children.get_mut(index) {
                child.attempts.pop();
            }
            t.status = prior;
            return Err(reason);
        }
        Ok(())
    }

    async fn dispatch(
        &self,
        h: &Head,
        t: &mut Trace,
        reviewed: bool,
        karma: Option<&Invocation>,
        direct_event: bool,
    ) -> Result<(), String> {
        if matches!(&h.draft.runtime, Runtime::Graph(g) if g.held())
            && engine::geist::current_press().is_none_or(|press| t.event["occurrence"]!=press) {
            return Err("The original press is no longer active".into());
        }
        if h.endpoints.empty()
            && h.draft
                .reads
                .values()
                .chain(h.draft.actions.iter().map(|a| &a.call))
                .any(|c| {
                    !matches!(
                        c.owner.as_str(),
                        "engine" | "protein" | "geist" | "laboratory"
                    )
                })
        {
            return Err("Renew the proposal with its live owner identities".into());
        }
        h.endpoints.current(self.engine)?;
        if let Some((agent, thread)) = engine::operation_origin::current_fiote()
            && !h.draft.fiotes.iter().any(|id| id == &agent || id == &thread)
        {
            return Err("The initiating conversation no longer has this binding.".into());
        }
        let grant = self.validate_access(&h.draft,false).await?;
        if h.grant.as_ref() != Some(&grant) {
            return Err("The grant changed".into());
        }
        let mut projections = Vec::new();
        if let Runtime::Graph(g) = &h.draft.runtime {
            for (alias, signal) in &g.signals {
                if t.decision.confidence_ppm.unwrap_or_default() < signal.minimum_confidence_ppm ||
                    t.issued_at_ms.saturating_add(i64::from(signal.ttl_ms)) <= now() {
                    return Err(format!("Expired or insufficiently confident result {alias}"));
                }
                let value = decimal(t.outputs.get(alias).ok_or("Missing Signal projection")?)?;
                let binding = nucleus::karma::GeistBinding {
                    inputs: Default::default(), epoch: None,
                    uid: h.binding.uid.clone(), revision: h.binding.revision,
                    operation: nucleus::karma::GeistOperation::Decide, review: false,
                    signal: Some(signal.clone()), budget_ms: h.draft.budget_ms,
                };
                self.engine.authorize_geist_signal(self.actor, &binding).await.map_err(error)?;
                projections.push((signal, value));
            }
        }
        let mut prepared = Vec::with_capacity(t.decision.actions.len());
        if (!reviewed || karma.is_some() || t.ticket.starts_with("karma:"))
            && t.decision.actions.iter().any(|(call, _)| owners::workspace_sharing(call))
        {
            return Err("Review shared workspace changes directly on their host.".into());
        }
        let retry = t.unresolved();
        for (index,(call, _)) in t.decision.actions.iter().enumerate() {
            if t.children.get(index).is_some_and(|d|d.receipt.is_some() || d.withdrawn ||
                (!d.attempts.is_empty() && retry!=Some(index))) {
                continue;
            }
            let (ready, review) = owners::check(self.engine, self.actor, call).await?;
            if review && !reviewed {
                return Err("Owner now requires confirmation".into());
            }
            if t.guards.get(index) != Some(&ready.guard()) {
                return Err("The proposed target changed".into());
            }
            prepared.push((index, ready));
        }
        if !h.draft.reads.is_empty() {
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
        self.scheduled_source(h, &t.ticket).await?;
        h.endpoints.current(self.engine)?;
        if h.grant.as_ref() != Some(&self.grant_key(&h.draft)?) {
            return Err("Provider changed before adoption".into());
        }
        fresh(t.expires_at_ms)?;
        let mut interrupted:Option<String>=None;
        for (index, ready) in prepared {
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
                self.scheduled_source(h, &t.ticket)
                    .await?
                    .map(|start| start.ancestry)
            };
            h.endpoints.current(self.engine)?;
            if t.decision.actions[index].0.owner == "laboratory"
                && h.grant.as_ref() != Some(&self.grant_key(&h.draft)?)
            {
                return Err("The Laboratory deployment changed before dispatch".into());
            }
            fresh(t.expires_at_ms)?;
            self.begin_dispatch(h, t, index, direct_event).await?;
            let call = &t.decision.actions[index].0;
            let dispatch = owners::apply(self.engine, self.actor, ready, call, t, index);
            let response = match ancestry {
                Some(chain) => store::karma::geist::ANCESTRY.scope(chain, dispatch).await,
                None => dispatch.await,
            };
            composition::record(t);
            match response {
                Ok(value) => t.acknowledge(index,value),
                Err(e) => {
                    let independent = matches!(&h.draft.runtime,Runtime::Graph(g) if
                        g.groups.iter().any(|group|!group.atomic && group.actions.contains(&t.children[index].action)));
                    if !independent { return Err(e); }
                    interrupted.get_or_insert(e);
                    t.status="uncertain".into();
                }
            }
            if !direct_event { self.store.record(t)?; }
        }
        if let Some(reason)=interrupted {return Err(reason);}
        if t.unresolved().is_some() {return Err("Another destination needs reconciliation".into());}
        if !projections.is_empty() && t.effects.len() == t.decision.actions.len() {
            fresh(t.expires_at_ms)?;
            if let Some(source) = karma {
                self.engine.revalidate_karma_geist(source).await.map_err(error)?;
            }
            let index = t.effects.len();
            self.begin_dispatch(h, t, index, false).await?;
            let ids = self.engine.publish_geist_outputs(self.actor, karma_geist::Projection {
                binding: &h.binding, epoch: h.epoch, budget_ms: h.draft.budget_ms,
                ticket: &t.ticket, input_digest: &t.fingerprint, observed_at_ms: t.issued_at_ms,
                expires_at_ms: t.expires_at_ms, confidence_ppm: t.decision.confidence_ppm,
                values: projections,
            }).await.map_err(error)?;
            t.acknowledge(t.decision.actions.len(),json!({"signals":ids}));
            self.store.record(t)?;
        }
        if let Some((kind,name))=events::channel(h,&t.ticket) {
            fresh(t.expires_at_ms)?;
            if let Some(request)=karma { self.engine.revalidate_karma_geist(request).await.map_err(error)?; }
            let index = t.effects.len();
            let child=t.children.get(index).ok_or("Missing occurrence destination")?;
            let key=child.key.clone();
            let ancestry=self.scheduled_source(h,&t.ticket).await?
                .map(|i|i.ancestry).unwrap_or_else(store::karma::geist::ancestry);
            self.begin_dispatch(h, t, index, false).await?;
            let submitted=store::karma::geist::ANCESTRY.scope(ancestry,store::karma::events::host_event(
                &self.engine.store.pool,self.actor,kind,name,&key,nucleus::execution::now())).await.map_err(error)?;
            if submitted { self.engine.notify_karma_deadline_change(); }
            t.acknowledge(t.effects.len(),json!({"channel":name,"source":key,"queued":submitted}));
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
        direct_event: bool,
    ) -> Result<Trace, String> {
        let initiator = t.initiator.clone();
        let dispatch = self.dispatch(&h, &mut t, reviewed, karma, direct_event);
        let outcome = if let Some((agent, thread)) = initiator {
            engine::operation_origin::fiote(&agent, &thread, dispatch).await
        } else {
            dispatch.await
        };
        if let Err(e) = outcome {
            if t.status == "dispatching" || t.unresolved().is_some() {
                t.status = "uncertain".into();
                t.reason = Some(e.clone());
                self.store.record(&t)?;
            } else {
                self.refuse(h, t, e.clone())?;
            }
            return Err(e);
        }
        t.status = if t.children.iter().any(|d|d.withdrawn) {
            "partial"
        } else if t.effects.is_empty() {
            "passed"
        } else {
            "committed"
        }
        .into();
        self.store.record(&t)?;
        h.accept(&t)?;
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
            || (h.status == Status::Enabled && h.epoch != t.epoch)
            || !matches!(
                t.status.as_str(),
                "uncertain" | "dispatching" | "prepared" | "acknowledged" | "command-uncertain" | "command-pending"
            )
        {
            return Err("Only the interrupted decision can be reconciled".into());
        }
        if t.status == "command-pending" || t.status == "command-uncertain" {
            let _lease = self.store.lock(&format!("evaluation/{}", binding.uid))?;
            t.status = if applied { "partial" } else { "rejected" }.into();
            t.reason = Some(evidence);
            self.store.record(&t)?;
            h.pending = None;
            self.store.save(&h)?;
            return Ok(json!(t));
        }
        if applied && t.control.is_some() {
            return Err("A schedule cannot take effect without its committed receipt".into());
        }
        if let Some(i)=t.unresolved() {
            if applied {
                t.acknowledge(i,json!({"operator_confirmed":true,"evidence":evidence}));
            } else {
                t.children[i].withdrawn=true;
            }
            if !t.ephemeral { t.children[i].evidence.push(evidence.clone()); }
            if t.unresolved().is_some() {
                t.status="uncertain".into();
                h.advance(&t);
                self.store.record(&t)?;
                self.store.save(&h)?;
                return Ok(json!(t));
            }
        } else if t.children.is_empty() && applied && matches!(t.status.as_str(), "dispatching" | "uncertain") {
            t.effects.push(json!({"operator_confirmed":true,"evidence":evidence}));
        }
        if applied && t.effects.len() == t.destinations.unwrap_or(t.decision.actions.len()) {
            t.status = if t.effects.is_empty() {
                "passed"
            } else {
                "committed"
            }
            .into();
            if h.status == Status::Enabled {
                h.accept(&t)?;
            }
        } else {
            t.status = if t.effects.is_empty() {
                "rejected"
            } else {
                "partial"
            }
            .into();
        }
        t.reason = Some(evidence);
        h.advance(&t);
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
        if t.ephemeral {
            return Ok(json!({"trace":t,"recomputed":null,"matches":null,
                "reason":"No input retention","external_calls":0}));
        }
        let path = self
            .store
            .folder(&binding.uid)
            .join(format!("draft-{}.json", binding.revision));
        let draft: Draft = archive::load(&path)?.ok_or("Missing original behavior")?;
        if let Some(op) = t.control {
            let result = lifecycle::result(op, &draft, t.epoch)?;
            let matches = result == t.decision.result
                && t.event["operation"] == json!(op)
                && t.decision.actions.is_empty();
            return Ok(
                json!({"trace":t,"recomputed":{"result":result},"matches":matches,"external_calls":0}),
            );
        }
        if matches!(t.status.as_str(), "evaluating" | "withdrawn" | "rejected")
            && t.outputs.is_empty()
            && !matches!(draft.runtime, Runtime::Rule)
        {
            return Ok(json!({"trace":t,"recomputed":null,"matches":false,"external_calls":0}));
        }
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
