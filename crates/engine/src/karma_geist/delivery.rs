//! Run bounded work outside evaluation and database locks. Keep the owner's
//! result and any projected sample atomic across restart and worker failure.

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use store::karma::geist::ANCESTRY;
use store::sqlx::Row;

use super::{Engine, EngineError, Host, Invocation, RecordedReply, Reply, invalid};

impl Engine {
    pub fn append_karma_geist_reply(&self, reply: RecordedReply) -> Result<(), EngineError> {
        if !simulated() {
            return Err(invalid(
                "Recorded Geist replies require a private simulation",
            ));
        }
        reply.validate()?;
        let mut replies = self
            .karma_geist_replies
            .write()
            .map_err(|_| invalid("Recorded replies unavailable"))?;
        if replies.len() >= 1024 {
            return Err(invalid("Too many recorded Geist replies"));
        }
        replies.push(reply);
        Ok(())
    }

    fn recorded(&self, request: &Invocation) -> Result<Reply, EngineError> {
        let mut replies = self
            .karma_geist_replies
            .write()
            .map_err(|_| invalid("Recorded replies unavailable"))?;
        let index = replies
            .iter()
            .position(|record| record.matches(request))
            .ok_or_else(|| invalid("No recorded reply for this Geist invocation"))?;
        Ok(replies.remove(index).reply)
    }

    pub(crate) fn has_recorded_karma_geist_reply(&self, payload: &serde_json::Value) -> bool {
        simulated()
            && Invocation::deserialize(payload).is_ok_and(|request| {
                self.karma_geist_replies
                    .read()
                    .is_ok_and(|replies| replies.iter().any(|record| record.matches(&request)))
            })
    }

    fn karma_geist_host(&self) -> Option<Arc<dyn Host>> {
        self.karma_geist_host.read().ok()?.clone()
    }

    pub(crate) fn karma_geist_ready(&self) -> bool {
        self.karma_geist_host().is_some() || simulated()
    }

    pub(crate) async fn recover_karma_geist(&self) -> Result<(), EngineError> {
        let host = self.karma_geist_host();
        let mut tx = store::write_tx(&self.store.pool).await?;
        let rows = store::sqlx::query(
            "SELECT q.uid, q.payload, d.reply IS NOT NULL AS committed FROM effect_queue q
             JOIN karma_geist_delivery d ON d.effect_uid = q.uid
             WHERE q.kind = 'geist' AND q.status = 'running'",
        )
        .fetch_all(&mut *tx)
        .await?;
        for row in rows {
            let committed: bool = row.try_get("committed")?;
            let payload: serde_json::Value = serde_json::from_str(row.try_get("payload")?)?;
            let request: Invocation = serde_json::from_value(payload["geist"].clone())?;
            if committed
                || (request.validates()
                    && host
                        .as_ref()
                        .is_some_and(|owner| owner.can_recover(&request)))
            {
                store::sqlx::query("UPDATE effect_queue SET status = 'queued' WHERE uid = ? AND status = 'running'")
                    .bind(row.try_get::<&str, _>("uid")?).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        self.recover_geist_readings().await?;
        Ok(())
    }

    pub(crate) async fn execute_karma_geist(
        &self,
        effect: &str,
        request: Invocation,
    ) -> Result<(bool, String), EngineError> {
        if !request.validates() {
            return Err(invalid("Damaged Geist delivery"));
        }
        // The worker can stop after committing the receipt but before updating
        // the generic queue. Recover from the local receipt without reinvoking.
        let stored = store::sqlx::query(
            "SELECT reply, sample_uid, observed_at IS NULL AS needs_observation FROM karma_geist_delivery
             WHERE effect_uid = ? AND invocation_id = ? AND input_digest = ?"
        ).bind(effect).bind(&request.id).bind(&request.input_digest)
            .fetch_one(&self.store.pool).await?;
        if let Some(reply) = stored.try_get::<Option<&str>, _>("reply")? {
            if stored.try_get::<bool, _>("needs_observation")?
                && let Some(uid) = stored.try_get::<Option<&str>, _>("sample_uid")?
            {
                let fact = store::facts::get(&self.store.pool, uid)
                    .await?
                    .ok_or_else(|| invalid("No committed sample for this receipt"))?;
                ANCESTRY
                    .scope(request.ancestry.clone(), self.observe_karma_sample(fact))
                    .await?;
            }
            return Ok((true, serde_json::from_str::<Reply>(reply)?.receipt));
        }
        self.revalidate_karma_geist(&request).await?;
        let deadline = request
            .issued_at_ms
            .saturating_add(i64::from(request.binding.budget_ms));
        let left = deadline.saturating_sub(nucleus::execution::now().timestamp_millis());
        if left <= 0 {
            return Err(invalid("Delivery expired before inference"));
        }
        ANCESTRY.scope(request.ancestry.clone(), async {
            let result = if simulated() {
                self.recorded(&request)?
            } else {
                let host = self.karma_geist_host().ok_or_else(|| invalid("Geist host unavailable"))?;
                tokio::time::timeout(
                    Duration::from_millis(left as u64),
                    host.invoke(self, &request),
                ).await.map_err(|_| invalid("Geist dispatch timed out"))??
            };
            if result.receipt.is_empty() || result.receipt.len() > 16_384
                || result.confidence_ppm.is_some_and(|value| value > 1_000_000)
            {
                return Err(invalid("Invalid Geist receipt or confidence"));
            }
            self.access_scope(true, async {
                // The accepted action may itself have changed an observed
                // value. Check ownership again without undoing its receipt.
                self.validate_karma_delivery(&request, request.binding.signal.is_some(), None).await?;
                let signer = self.signer.lock().await.clone();
                let mut tx = store::write_tx(&self.store.pool).await?;
                let now = nucleus::execution::now();
                if now.timestamp_millis() >= deadline {
                    return Err(invalid("Late Geist reply"));
                }
                let fact = if matches!(&request.origin, super::Origin::Operand { .. }) {
                    let signal = request.binding.signal.as_ref().ok_or_else(|| invalid("Missing operand Signal"))?;
                    if result.value.is_none() || result.confidence_ppm.unwrap_or(0) < signal.minimum_confidence_ppm
                        || now.timestamp_millis() >= request.issued_at_ms.saturating_add(i64::from(signal.ttl_ms)) {
                        return Err(invalid("Fresh operand missing, expired or below confidence threshold"));
                    }
                    None
                } else {
                    self.append_geist_sample(&mut tx, &request, &result, now, signer.as_ref()).await?
                };
                let done = store::sqlx::query(
                    "UPDATE karma_geist_delivery SET reply = ?, sample_uid = ?, completed_at = ?
                     WHERE invocation_id = ? AND input_digest = ? AND effect_uid = ? AND reply IS NULL
                     AND EXISTS(SELECT 1 FROM effect_queue WHERE uid = ? AND status = 'running')"
                )
                    .bind(serde_json::to_string(&result)?)
                    .bind(fact.as_ref().map(|fact| &fact.uid))
                    .bind(now.to_rfc3339()).bind(&request.id).bind(&request.input_digest)
                    .bind(effect).bind(effect).execute(&mut *tx).await?;
                if done.rows_affected() != 1 {
                    return Err(invalid("Geist delivery lost its claim"));
                }
                tx.commit().await?;
                if let Some(fact) = fact {
                    self.observe_karma_sample(fact).await?;
                }
                Ok((true, result.receipt))
            }).await
        }).await
    }

    // Observe after commit. Retrying an interrupted reaction uses the same
    // Fact UID and therefore the same ordinary Rule application keys.
    async fn observe_karma_sample(&self, fact: nucleus::Fact) -> Result<(), EngineError> {
        let uid = fact.uid.clone();
        let now = nucleus::execution::now();
        self.observe_committed_fact(fact, now).await?;
        store::sqlx::query("UPDATE karma_geist_delivery SET observed_at = ? WHERE sample_uid = ? AND observed_at IS NULL")
            .bind(now.to_rfc3339()).bind(uid).execute(&self.store.pool).await?;
        Ok(())
    }
}

fn simulated() -> bool {
    nucleus::execution::current()
        .and_then(|execution| execution.control())
        .is_some()
}

impl RecordedReply {
    fn matches(&self, request: &Invocation) -> bool {
        self.binding == request.binding
            && self
                .input_digest
                .as_ref()
                .is_none_or(|digest| digest == &request.input_digest)
    }
}
