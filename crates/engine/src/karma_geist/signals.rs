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

    pub(crate) fn bind(&self, uid: &str) -> GeistBinding {
        GeistBinding {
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
    pub(crate) async fn authorize_geist_signal(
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
        if &Producer::parse(&row)?.bind(&signal.uid) != binding {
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
        let Some(signal) = &request.binding.signal else {
            return Ok(None);
        };
        let value = reply
            .value
            .ok_or_else(|| invalid("The producer returned no numeric Signal sample"))?;
        let actor = request.actor.as_deref();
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
        if Producer::parse(row.try_get("source")?)?.bind(&signal.uid) != request.binding {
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
        fact.actor_uid.clone_from(&request.actor);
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
