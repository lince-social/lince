//! An effect worker is the only bridge between Karma evaluation and a live host.

use std::sync::Arc;

use crate::{Engine, EngineError};
pub use store::karma::geist::Invocation;

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub receipt: String,
    pub value: Option<nucleus::DecimalValue>,
    pub confidence_ppm: Option<u32>,
}

/// One supplied outcome in a private simulation. It cannot select a target
/// or provide instructions to the live host.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordedReply {
    pub binding: nucleus::karma::GeistBinding,
    pub input_digest: Option<String>,
    pub reply: Reply,
}

impl RecordedReply {
    pub fn validate(&self) -> Result<(), EngineError> {
        self.binding.validate().map_err(invalid)?;
        if self
            .input_digest
            .as_ref()
            .is_some_and(|digest| nucleus::karma::CanonicalHash::parse(digest).is_err())
            || self.reply.receipt.is_empty()
            || self.reply.receipt.len() > 16_384
            || self
                .reply
                .confidence_ppm
                .is_some_and(|value| value > 1_000_000)
        {
            return Err(invalid("Invalid recorded Geist reply"));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
pub trait Host: Send + Sync {
    /// Resolve the pinned binding, check its grant and owner permissions, and
    /// deduplicate attempts by request.id. A late reply never authorizes a write.
    async fn invoke(&self, engine: &Engine, request: &Invocation) -> Result<Reply, EngineError>;

    /// True only for owners that durably reconcile the original ID on retry.
    /// Other interrupted calls remain uncertain until explicitly reviewed.
    fn can_recover(&self, _request: &Invocation) -> bool {
        false
    }
}

impl Engine {
    pub fn set_karma_geist_host(&self, host: Arc<dyn Host>) {
        let mut slot = self
            .karma_geist_host
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *slot = Some(host);
        self.effects_changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }
}

mod delivery;
mod programs;
mod readings;
mod signals;
mod units;

pub use signals::{Producer, Projection};

use store::karma::geist::Origin;

/// An assistant can propose a draft, not turn its conversation grant into a
/// persistent trigger running as the operator after the conversation closes.
pub(crate) fn require_operator() -> Result<(), EngineError> {
    if crate::operation_origin::is_fiote() {
        return Err(EngineError::Forbidden(
            "The operator must approve this Karma activation".into(),
        ));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::Conflict {
        code: "karma_geist",
        message: message.into(),
    }
}

impl Engine {
    /// Authorize the current activation. A host must repeat this after any
    /// asynchronous work, immediately before applying a proposed owner change.
    pub async fn revalidate_karma_geist(&self, request: &Invocation) -> Result<(), EngineError> {
        self.validate_karma_delivery(request, true, None).await
    }

    /// During operator review the host owns a new bounded commit window. Only
    /// the original local, completed receipt can supply the authorized source.
    pub async fn revalidate_karma_geist_review(
        &self,
        actor: Option<&str>,
        uid: &str,
        revision: u64,
        ticket: &str,
    ) -> Result<Invocation, EngineError> {
        self.completed_karma_geist(actor, uid, revision, ticket, true)
            .await
    }

    /// Later ticks may legitimately observe different values from those
    /// which triggered Start. They still require the original live Rule or
    /// Program, actor, target, local device, binding and activation receipt.
    pub async fn revalidate_karma_geist_start(
        &self,
        actor: Option<&str>,
        uid: &str,
        revision: u64,
        ticket: &str,
    ) -> Result<Invocation, EngineError> {
        let source = self
            .completed_karma_geist(actor, uid, revision, ticket, false)
            .await?;
        if source.binding.operation != nucleus::karma::GeistOperation::Start {
            return Err(invalid(
                "Only a Start receipt can authorize a scheduled instance",
            ));
        }
        Ok(source)
    }

    /// A first training block can finish before the effect worker records
    /// the dispatch. Do not start a second block on an uncommitted receipt.
    pub async fn karma_geist_job_ready(
        &self,
        actor: Option<&str>,
        uid: &str,
        revision: u64,
        ticket: &str,
    ) -> Result<bool, EngineError> {
        let id = ticket
            .strip_prefix("karma:")
            .ok_or_else(|| invalid("Invalid Karma ticket"))?;
        let pending: bool = store::sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM karma_geist_delivery d
             JOIN effect_queue q ON q.uid = d.effect_uid
             WHERE d.invocation_id = ? AND q.kind = 'geist' AND q.status = 'running')",
        )
        .bind(id)
        .fetch_one(&self.store.pool)
        .await?;
        if pending {
            return Ok(false);
        }
        let source = self
            .completed_karma_geist(actor, uid, revision, ticket, false)
            .await?;
        if matches!(
            source.binding.operation,
            nucleus::karma::GeistOperation::Start | nucleus::karma::GeistOperation::Stop
        ) {
            return Err(invalid("A schedule receipt is not a direct training grant"));
        }
        Ok(true)
    }

    async fn completed_karma_geist(
        &self,
        actor: Option<&str>,
        uid: &str,
        revision: u64,
        ticket: &str,
        compare_values: bool,
    ) -> Result<Invocation, EngineError> {
        let id = ticket
            .strip_prefix("karma:")
            .ok_or_else(|| invalid("Invalid Karma ticket"))?;
        let json: String = store::sqlx::query_scalar(
            "SELECT json_extract(q.payload, '$.geist') FROM karma_geist_delivery d
             JOIN effect_queue q ON q.uid = d.effect_uid
             WHERE d.invocation_id = ? AND q.status = 'done' AND q.kind = 'geist'
               AND json_extract(d.reply, '$.receipt') = ?",
        )
        .bind(id)
        .bind(ticket)
        .fetch_optional(&self.store.pool)
        .await?
        .ok_or_else(|| invalid("No completed activation for this review"))?;
        let request: Invocation = serde_json::from_str(&json)?;
        if request.actor.as_deref() != actor
            || request.id != id
            || request.binding.uid != uid
            || request.binding.revision != revision
            || request.binding.signal.is_some()
        {
            return Err(invalid("Review does not belong to this actor and binding"));
        }
        self.validate_karma_delivery(&request, compare_values, Some(ticket))
            .await?;
        Ok(request)
    }

    async fn validate_karma_delivery(
        &self,
        request: &Invocation,
        compare_values: bool,
        review: Option<&str>,
    ) -> Result<(), EngineError> {
        if !request.validates() {
            return Err(invalid("Karma invocation identity or input digest changed"));
        }
        let now = nucleus::execution::now().timestamp_millis();
        if now < request.issued_at_ms
            || (review.is_none()
                && now
                    >= request
                        .issued_at_ms
                        .saturating_add(i64::from(request.binding.budget_ms)))
        {
            return Err(invalid("Karma invocation budget expired"));
        }
        let actor = request.actor.as_deref();
        self.require_karma_execution(Some(&request.target)).await?;
        self.refuse_unreadable_karma_inputs(actor, std::slice::from_ref(&request.target))
            .await?;
        self.require_permission(actor, "record:update").await?;
        self.authorize_rule_target(&request.target, actor).await?;
        let pending: bool = store::sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM karma_geist_delivery d
              JOIN effect_queue q ON q.uid = d.effect_uid
              JOIN record c ON c.uid = ? AND c.kind = 'device' AND c.slug = ? AND c.deleted_at IS NULL
              WHERE d.invocation_id = ? AND d.input_digest = ?
                AND ((? IS NULL AND q.status = 'running' AND d.reply IS NULL)
                   OR (q.status = 'done' AND json_extract(d.reply, '$.receipt') = ?))
                AND q.kind = 'geist' AND q.origin_uid = ?
                AND json_extract(q.payload, '$.geist.issued_at_ms') = ?)"
        )
            .bind(&request.cell).bind(store::cells::LOCAL_CELL_SLUG)
            .bind(&request.id).bind(&request.input_digest)
            .bind(review).bind(review)
            .bind(&request.target).bind(request.issued_at_ms)
            .fetch_one(&self.store.pool).await?;
        if !pending {
            return Err(invalid("Karma invocation is no longer active on this Cell"));
        }
        match &request.origin {
            Origin::Operand { reference, context, key, .. } => {
                let source: crate::commands::QueryContext = serde_json::from_str(context)?;
                let signal = request.binding.signal.as_ref().ok_or_else(|| invalid("Missing operand"))?;
                let rule = store::recurrence::get(&self.store.pool, &request.rule).await?
                    .ok_or_else(|| invalid("Rule removed during calculation"))?;
                if rule.is_paused() || rule.revision != source.revision || rule.actor_uid != request.actor
                    || rule.uid != source.rule_uid || source.event.id != request.occurrence
                    || u64::try_from(rule.revision).ok() != Some(request.generation)
                    || request.target != signal.uid || self.resolve(reference).await? != signal.uid
                    || *key != readings::key(&source, &signal.uid)?
                    || !rule.condition.as_ref().and_then(|c| c.parsed().ok()).is_some_and(|c|
                        c.reads_ref().iter().any(|t| t.func == "query_geist" && t.slug == *reference)) {
                    return Err(invalid("Rule operand changed before the calculation completed"));
                }
                self.require_karma_execution(Some(&rule.record_uid)).await?;
                self.validate_saved_rule(&rule.record_uid,&rule.consequences,rule.condition.as_ref(),actor).await?;
                crate::karma_history::validate_geist_arguments(&request.binding,rule.condition.as_ref())?;
                self.authorize_karma_rule(&rule, actor).await?;
            }
            Origin::Rule { position } => {
                let rule = store::recurrence::get(&self.store.pool, &request.rule)
                    .await?
                    .ok_or_else(|| invalid("Rule removed before delivery"))?;
                if rule.is_paused()
                    || u64::try_from(rule.revision).ok() != Some(request.generation)
                    || rule.record_uid != request.target
                    || rule.actor_uid != request.actor
                    || !matches!(rule.consequences.as_slice().get(*position),
                        Some(nucleus::karma::Consequence::InvokeGeist { binding }) if binding == &request.binding)
                {
                    return Err(invalid(
                        "Rule, target or activation changed before delivery",
                    ));
                }
                self.validate_saved_rule(&rule.record_uid, &rule.consequences, rule.condition.as_ref(), actor)
                    .await?;
                self.authorize_karma_rule(&rule, actor).await?;
                if compare_values {
                    self.check_rule_readings(request, rule.revision).await?;
                }
            }
            Origin::Program {
                route_id, revision, ..
            } => {
                self.revalidate_program_route(request, route_id, revision, compare_values)
                    .await?;
            }
            Origin::Signal { schedule } => {
                let current: Option<String> = store::sqlx::query_scalar(
                    "SELECT schedule FROM signal WHERE record_uid = ? AND source_kind = 'geist'",
                )
                .bind(&request.rule)
                .fetch_optional(&self.store.pool)
                .await?;
                if request.rule != request.target
                    || current.as_ref() != Some(schedule)
                    || !self
                        .rule_dependencies()
                        .await?
                        .records
                        .contains_key(&request.rule)
                {
                    return Err(invalid(
                        "Signal has no active reader or its schedule changed",
                    ));
                }
            }
        }
        self.authorize_geist_signal(actor, &request.binding).await
    }

    async fn check_rule_readings(
        &self,
        request: &Invocation,
        revision: i64,
    ) -> Result<(), EngineError> {
        let evidence: String = store::sqlx::query_scalar(
            "SELECT evidence FROM karma_rule_evidence WHERE event_id = ? AND rule_uid = ?
             AND rule_revision = ? ORDER BY attempt DESC LIMIT 1",
        )
        .bind(&request.occurrence)
        .bind(&request.rule)
        .bind(revision)
        .fetch_one(&self.store.pool)
        .await?;
        let evidence: crate::karma_history::Evidence = serde_json::from_str(&evidence)?;
        let inputs = evidence
            .inputs
            .ok_or_else(|| invalid("Rule inputs unavailable"))?;
        self.refuse_unreadable_karma_inputs(request.actor.as_deref(), &inputs)
            .await?;
        // Recheck every captured leaf at the original evaluation boundary.
        // Pulses have already passed, nested value() leaves are recorded
        // separately and a query command must never be repeated here.
        let at = chrono::DateTime::from_timestamp_millis(request.issued_at_ms)
            .ok_or_else(|| invalid("Invalid Rule evaluation time"))?;
        for reading in &evidence.evaluation.readings {
            if matches!(
                reading.function.as_str(),
                "startup" | "freq" | "value" | "query_command"
            ) {
                continue;
            }
            if reading.function == "query_geist" {
                self.recheck_geist_reading(request, reading).await?;
                continue;
            }
            let current = crate::karma_transfers::scope(
                request.actor.as_deref(),
                Box::pin(self.read_for_condition(
                    &reading.function,
                    &reading.reference,
                    reading.window_seconds,
                    at,
                    at,
                    reading.depth,
                )),
            )
            .await?;
            if reading.value != Some(current) {
                return Err(invalid("Rule input changed or expired before delivery"));
            }
        }
        Ok(())
    }
}
