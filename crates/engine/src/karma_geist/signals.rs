//! A model-backed Signal has one pinned local producer. A numeric condition
//! reads the last unexpired successful Fact and never waits for a provider.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use nucleus::karma::{GeistBinding, GeistOperation, GeistSignal};
use store::sqlx::{Row, Sqlite, Transaction};

use super::{Engine, EngineError, Invocation, Reply, invalid};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Producer {
    pub uid: String,
    pub revision: u64,
    pub budget_ms: u32,
    pub ttl_ms: u32,
    pub unit: Option<String>,
    #[serde(default)]
    pub minimum_confidence_ppm: u32,
    /// Optional, explicitly disclosed operands from the evaluated prefix.
    /// Scheduled producers cannot rely on Rule-local inputs.
    #[serde(default,skip_serializing_if="std::collections::BTreeMap::is_empty")]
    pub arguments:std::collections::BTreeMap<String,nucleus::karma::GeistInput>,
}

/// One owner's selected numeric outputs. The enclosing invocation supplies
/// the observation boundary. Every destination is checked again at commit.
pub struct Projection<'a> {
    pub binding: &'a nucleus::geist::Revision,
    pub epoch: u64,
    pub budget_ms: u32,
    pub ticket: &'a str,
    pub input_digest: &'a str,
    pub observed_at_ms: i64,
    pub expires_at_ms: i64,
    pub confidence_ppm: Option<u32>,
    pub values: Vec<(&'a GeistSignal, nucleus::DecimalValue)>,
}

struct Sample<'a> {
    actor: Option<&'a str>,
    binding: &'a GeistBinding,
    id: &'a str,
    rule: &'a str,
    input_digest: &'a str,
    issued_at_ms: i64,
}

impl Producer {
    pub(crate) fn parse(source: &str) -> Result<Self, EngineError> {
        let value: Self = serde_json::from_str(source)?;
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<(), EngineError> {
        let mut binding = self.bind("");
        binding.signal = None;
        binding.validate().map_err(invalid)?;
        if self.arguments.values().any(|input|matches!(input,nucleus::karma::GeistInput::Carry)) {
            return Err(invalid("The result of a Condition cannot feed its own fresh calculation"));
        }
        if self.ttl_ms == 0
            || self.minimum_confidence_ppm > 1_000_000
            || self
                .unit
                .as_ref()
                .is_some_and(|uid| !nucleus::valid_uid(uid, "c"))
        {
            return Err(invalid("Invalid Geist Signal lifetime, confidence or unit"));
        }
        Ok(())
    }

    fn matches(&self, uid: &str, binding: &GeistBinding) -> bool {
        let mut pinned = self.bind(uid);
        if self.arguments.is_empty() { pinned.inputs.clone_from(&binding.inputs); }
        pinned.epoch = binding.epoch;
        &pinned == binding
    }

    pub(crate) fn bind(&self, uid: &str) -> GeistBinding {
        GeistBinding {
            inputs:self.arguments.clone(), epoch: None,
            uid: self.uid.clone(),
            revision: self.revision,
            operation: GeistOperation::Decide,
            budget_ms: self.budget_ms,
            review: false,
            signal: Some(GeistSignal {
                uid: uid.to_owned(),
                unit: self.unit.clone(),
                ttl_ms: self.ttl_ms,
                minimum_confidence_ppm: self.minimum_confidence_ppm,
            }),
        }
    }
}

impl Engine {
    pub async fn authorize_geist_signal(
        &self,
        actor: Option<&str>,
        binding: &GeistBinding,
    ) -> Result<(), EngineError> {
        binding.validate().map_err(invalid)?;
        let Some(signal) = &binding.signal else {
            return Ok(());
        };
        self.require_permission(actor, "organ:update").await?;
        self.require_karma_execution(Some(&signal.uid)).await?;
        self.authorize_rule_target(&signal.uid, actor).await?;
        self.refuse_unreadable_karma_inputs(actor, std::slice::from_ref(&signal.uid))
            .await?;
        let row = store::sqlx::query_scalar::<_, String>(
            "SELECT source FROM signal s JOIN record r ON r.uid = s.record_uid
             WHERE s.record_uid = ? AND s.actor_uid IS ? AND s.source_kind = 'geist'
               AND r.kind = 'signal' AND r.deleted_at IS NULL AND r.unit_uid IS ?
               AND NOT EXISTS (SELECT 1 FROM signal_stream WHERE signal_uid = s.record_uid)",
        )
        .bind(&signal.uid)
        .bind(actor)
        .bind(&signal.unit)
        .fetch_optional(&self.store.pool)
        .await?
        .ok_or_else(|| invalid("The Signal is not available for this actor or unit"))?;
        if !Producer::parse(&row)?.matches(&signal.uid,binding) {
            return Err(invalid(
                "The Signal belongs to another producer or revision",
            ));
        }
        Ok(())
    }

    pub(super) async fn append_geist_sample(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        request: &Invocation,
        reply: &Reply,
        now: DateTime<Utc>,
        signer: Option<&crate::trust::Signer>,
    ) -> Result<Option<nucleus::Fact>, EngineError> {
        self.append_projection(tx, Sample {
            actor: request.actor.as_deref(), binding: &request.binding, id: &request.id,
            rule: &request.rule, input_digest: &request.input_digest, issued_at_ms: request.issued_at_ms,
        }, reply, now, signer).await
    }

    pub async fn publish_geist_outputs(
        &self, actor: Option<&str>, batch: Projection<'_>,
    ) -> Result<Vec<String>, EngineError> {
        if batch.values.is_empty() || batch.values.len() > 256 {
            return Err(invalid("Choose a bounded set of Signal outputs"));
        }
        let instance = format!("{}@{}", batch.binding.uid, batch.epoch);
        let mut pinned = Vec::new();
        let mut selected = BTreeSet::new();
        for (signal, value) in batch.values {
            if !selected.insert(&signal.uid) {
                return Err(invalid("A Signal may have only one writer"));
            }
            let binding = GeistBinding {
                inputs: Default::default(), epoch: None,
                uid: batch.binding.uid.clone(), revision: batch.binding.revision,
                operation: GeistOperation::Decide, review: false,
                signal: Some(signal.clone()), budget_ms: batch.budget_ms,
            };
            self.authorize_geist_signal(actor, &binding).await?;
            let id = nucleus::json::sha256_hex(&("geist.projection/2", actor, batch.binding,
                &instance, batch.ticket, &signal.uid)).map_err(|e| invalid(e.to_string()))?;
            pinned.push((id, binding, value));
        }
        let signer = self.signer.lock().await.clone();
        let mut tx = store::write_tx(&self.store.pool).await?;
        let mut committed = vec![];
        let mut receipts = vec![];
        for (id,binding,value) in &pinned {
            let now = nucleus::execution::now();
            if now.timestamp_millis() >= batch.expires_at_ms {
                return Err(invalid("Signal publication deadline expired"));
            }
            let signal = binding.signal.as_ref().ok_or_else(|| invalid("Missing Signal"))?;
            if let Some(row) = store::sqlx::query(
                "SELECT uid, payload FROM fact WHERE record_uid = ? AND cause_kind = 'signal'
                 AND json_valid(payload) AND json_extract(payload, '$.invocation') = ? LIMIT 1"
            ).bind(&signal.uid).bind(id).fetch_optional(&mut *tx).await? {
                let old: serde_json::Value = serde_json::from_str(row.try_get("payload")?)?;
                if old["input_digest"] != batch.input_digest || old["sample"] != value.to_string() {
                    return Err(invalid("Conflicting Signal publication"));
                }
                receipts.push(row.try_get::<String,_>("uid")?);
                continue;
            }
            let reply = Reply { receipt: id.clone(), value: Some(*value), confidence_ppm: batch.confidence_ppm };
            let sample = Sample { actor, binding, id, rule: &instance, input_digest: batch.input_digest,
                issued_at_ms: batch.observed_at_ms };
            let fact = self.append_projection(&mut tx, sample, &reply, now, signer.as_ref()).await?
                .ok_or_else(|| invalid("Signal publication was not accepted"))?;
            receipts.push(fact.uid.clone());
            committed.push(fact);
        }
        tx.commit().await?;
        for fact in committed {
            Box::pin(self.observe_committed_fact(fact, nucleus::execution::now())).await?;
        }
        Ok(receipts)
    }

    async fn append_projection(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        request: Sample<'_>,
        reply: &Reply,
        now: DateTime<Utc>,
        signer: Option<&crate::trust::Signer>,
    ) -> Result<Option<nucleus::Fact>, EngineError> {
        let Some(signal) = &request.binding.signal else {
            return Ok(None);
        };
        let value = reply
            .value
            .ok_or_else(|| invalid("The producer returned no numeric Signal sample"))?;
        let actor = request.actor;
        let expires = request
            .issued_at_ms
            .saturating_add(i64::from(signal.ttl_ms));
        if expires <= now.timestamp_millis()
            || reply.confidence_ppm.unwrap_or(0) < signal.minimum_confidence_ppm
        {
            return Err(invalid("Expired or insufficiently confident Signal sample"));
        }
        self.require_permission_on(tx, actor, "organ:update")
            .await?;
        self.require_permission_on(tx, actor, "record:update")
            .await?;
        let checkpoint = self
            .record_checkpoint_on(
                tx,
                actor,
                vec![signal.uid.clone()],
                protein::authority::Operation::Update,
            )
            .await?;
        let row = store::sqlx::query(
            "SELECT s.source, r.quantity_mantissa, r.quantity_scale FROM signal s JOIN record r ON r.uid = s.record_uid
             WHERE s.record_uid = ? AND s.actor_uid IS ? AND s.source_kind = 'geist'
               AND r.deleted_at IS NULL AND r.kind = 'signal' AND r.unit_uid IS ?
               AND NOT EXISTS (SELECT 1 FROM signal_stream WHERE signal_uid = s.record_uid)"
        )
            .bind(&signal.uid).bind(actor).bind(&signal.unit)
            .fetch_optional(&mut **tx).await?
            .ok_or_else(|| invalid("Signal changed while inference was running"))?;
        if !Producer::parse(row.try_get("source")?)?.matches(&signal.uid, request.binding) {
            return Err(invalid(
                "Signal producer changed while inference was running",
            ));
        }
        let last: Option<i64> = store::sqlx::query_scalar(
            "SELECT json_extract(payload, '$.observed_at_ms') FROM fact
             WHERE record_uid = ? AND cause_kind = 'signal' AND json_valid(payload)
             ORDER BY rowid DESC LIMIT 1",
        )
        .bind(&signal.uid)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        if last.is_some_and(|time| time > request.issued_at_ms) {
            return Err(invalid("A newer Signal observation is already committed"));
        }
        let previous = store::exact::read_decimal(&row, "quantity")?;
        let mut fact = nucleus::NewFact::quantity(
            &signal.uid,
            store::exact::difference(value, previous)?,
            nucleus::Cause::signal(&signal.uid),
        );
        fact.actor_uid = request.actor.map(str::to_owned);
        fact.payload = Some(
            serde_json::json!({
                "sample": value.to_string(),
                "producer": request.binding.uid,
                "revision": request.binding.revision,
                "invocation": request.id,
                "instance": request.rule,
                "input_digest": request.input_digest,
                "unit": signal.unit,
                "confidence_ppm": reply.confidence_ppm,
                "observed_at_ms": request.issued_at_ms,
                "expires_at_ms": expires,
            })
            .to_string(),
        );
        let fact = crate::append::append_one_in_transaction(tx, fact, now, signer).await?;
        if let Some(checkpoint) = checkpoint {
            checkpoint
                .finish(tx, BTreeSet::from([protein::authority::Property::Quantity]))
                .await?;
        }
        store::sqlx::query("UPDATE signal SET last_sampled_at = ? WHERE record_uid = ?")
            .bind(now.to_rfc3339())
            .bind(&signal.uid)
            .execute(&mut **tx)
            .await?;
        Ok(fact)
    }
}
