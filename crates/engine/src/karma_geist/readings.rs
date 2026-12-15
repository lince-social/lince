//! A fresh operand suspends the occurrence. It cannot publish a Signal,
//! dispatch an action or return the previous successful sample.
use super::{Engine,EngineError,Invocation,Origin,Producer,Reply,invalid};
use crate::{commands::{QUERY_CONTEXT,QueryContext},karma_history::{CAPTURE,Reading}};
use nucleus::DecimalValue;
use store::sqlx::Row;

pub(super) fn key(context: &QueryContext, uid: &str) -> Result<String,EngineError> {
    Ok(format!("operand:{}", nucleus::json::sha256_hex(&(context, uid))?))
}

fn result(request: &Invocation, reply: &Reply) -> Result<DecimalValue,EngineError> {
    let signal = request.binding.signal.as_ref().ok_or_else(|| invalid("Missing operand"))?;
    let max_age = signal.ttl_ms.min(request.binding.budget_ms);
    if nucleus::execution::now().timestamp_millis() >= request.issued_at_ms.saturating_add(max_age.into())
        || reply.confidence_ppm.unwrap_or_default() < signal.minimum_confidence_ppm {
        return Err(invalid("Fresh result expired or below confidence threshold"));
    }
    reply.value.ok_or_else(|| invalid("Producer returned no value"))
}

impl Engine {
    pub(crate) async fn geist_available(&self, name: &str) -> Result<DecimalValue,EngineError> {
        let uid = self.resolve(name).await?;
        let actor = crate::karma_transfers::actor();
        self.refuse_unreadable_karma_inputs(actor.as_deref(), std::slice::from_ref(&uid)).await?;
        let defined: bool = store::sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM signal WHERE record_uid = ?)")
            .bind(&uid).fetch_one(&self.store.pool).await?;
        if !defined { return Err(invalid("Choose a Signal")); }
        let mut db = self.store.pool.acquire().await?;
        let live = store::signal_streams::get_on(&mut db, &uid).await?.is_some();
        drop(db);
        let ready = if live {
            self.signal_streams.scalar(&uid).is_ok()
        } else {
            store::karma::events::signal(&self.store.pool,&uid,None,
                nucleus::execution::now().timestamp_millis()).await?.is_some()
        };
        Ok(DecimalValue::from_integer(if ready { 1 } else { 0 }))
    }

    pub(crate) async fn query_geist_reading(&self, name: &str) -> Result<DecimalValue,EngineError> {
        let ctx = QUERY_CONTEXT.try_with(Clone::clone)
            .map_err(|_| invalid("Fresh calculations require an active Rule occurrence"))?;
        let uid = self.resolve(name).await?;
        let actor = crate::karma_transfers::actor();
        self.refuse_unreadable_karma_inputs(actor.as_deref(), std::slice::from_ref(&uid)).await?;
        let source: String = store::sqlx::query_scalar(
            "SELECT source FROM signal WHERE source_kind='geist' AND record_uid=? AND actor_uid IS ?")
            .bind(&uid).bind(&actor).fetch_optional(&self.store.pool).await?
            .ok_or_else(|| invalid("Choose a model-backed Signal with a read-only calculation"))?;
        let binding = Producer::parse(&source)?.bind(&uid);
        self.authorize_geist_signal(actor.as_deref(), &binding).await?;
        let inputs=crate::karma_history::geist_arguments(&binding,None)?;
        let key = key(&ctx, &uid)?;
        let prefix = CAPTURE.try_with(|c| {
            // Repeated occurrences of the same operand in one formula reuse
            // the first result, even when more fields have since been read.
            let snapshot = c.borrow();
            let readings = &snapshot.evaluation.readings;
            let end = readings.iter().position(|r|r.function == "query_geist" && r.reference == name)
                .unwrap_or(readings.len());
            nucleus::json::sha256_hex(&readings[..end])
        }).map_err(|_| invalid("Missing occurrence observation"))??;
        let row = store::sqlx::query("SELECT q.status, q.payload, d.reply FROM effect_queue q
            JOIN karma_geist_delivery d ON d.effect_uid=q.uid WHERE q.request_id=? AND q.kind='geist'")
            .bind(&key).fetch_optional(&self.store.pool).await?;
        if let Some(row) = row {
            let payload: serde_json::Value = serde_json::from_str(row.try_get("payload")?)?;
            let request: Invocation = serde_json::from_value(payload["geist"].clone())?;
            if !request.validates() || request.binding != binding || request.inputs != inputs || actor != request.actor ||
                !matches!(&request.origin, Origin::Operand{prefix:p, ..} if p == &prefix) {
                return Err(invalid("Inputs or producer changed while the Rule was waiting"));
            }
            match row.try_get::<&str,_>("status")? {
                "done" => {
                    let reply: Reply = serde_json::from_str(row.try_get("reply")?)?;
                    return result(&request, &reply);
                }
                "queued" | "running" => {}
                _ => return Err(invalid("The fresh calculation failed or was interrupted")),
            }
        } else {
            let mut tx = store::write_tx(&self.store.pool).await?;
            let context = serde_json::to_string(&ctx)?;
            let (count, first): (i64,Option<i64>) = store::sqlx::query_as(
                "SELECT count(*), min(json_extract(payload,'$.geist.issued_at_ms')) FROM effect_queue
                 WHERE kind='geist' AND json_extract(payload, '$.geist.origin.context')=?")
                .bind(&context).fetch_one(&mut *tx).await?;
            let now = nucleus::execution::now();
            if count >= 16 || first.is_some_and(|ms| now.timestamp_millis().saturating_sub(ms) >= 300_000) {
                return Err(invalid("Fresh calculation budget exhausted"));
            }
            store::karma::geist::enqueue(&mut tx, store::karma::geist::Dispatch {
                origin: Origin::Operand { key, reference:name.to_owned(), prefix, context },
                actor, rule: ctx.rule_uid,
                generation: ctx.revision.try_into().map_err(|_|invalid("Invalid Rule revision"))?,
                occurrence: ctx.event.id, target: uid, binding, inputs,
                ancestry: store::karma::geist::ancestry(),
            }, None, now).await?;
            tx.commit().await?;
            self.effects_changed.send_modify(|r| *r = r.wrapping_add(1));
        }
        Err(EngineError::Conflict { code: "karma_query_pending", message:"Waiting for a fresh behavior result".into() })
    }

    pub(super) async fn recheck_geist_reading(&self, action: &Invocation, reading: &Reading)
        -> Result<(),EngineError> {
        let uid = self.resolve(&reading.reference).await?;
        let row = store::sqlx::query(
            "SELECT q.payload,d.reply FROM effect_queue q JOIN karma_geist_delivery d ON d.effect_uid=q.uid
             WHERE q.kind='geist' AND q.status='done' AND q.origin_uid=?
             AND json_extract(q.payload,'$.geist.origin.kind')='operand'
             AND json_extract(q.payload,'$.geist.rule')=? AND json_extract(q.payload,'$.geist.generation')=?
             AND json_extract(q.payload,'$.geist.occurrence')=? ORDER BY q.rowid DESC LIMIT 1")
            .bind(&uid).bind(&action.rule).bind(i64::try_from(action.generation).map_err(|_|invalid("Invalid generation"))?)
            .bind(&action.occurrence).fetch_optional(&self.store.pool).await?
            .ok_or_else(||invalid("No matching fresh reading"))?;
        let data: serde_json::Value = serde_json::from_str(row.try_get("payload")?)?;
        let request: Invocation = serde_json::from_value(data["geist"].clone())?;
        let reply: Reply = serde_json::from_str(row.try_get("reply")?)?;
        self.authorize_geist_signal(action.actor.as_deref(), &request.binding).await?;
        if action.actor != request.actor || !request.validates() || Some(result(&request,&reply)?) != reading.value {
            return Err(invalid("The value frozen for this occurrence no longer matches"));
        }
        Ok(())
    }

    pub(super) async fn recover_geist_readings(&self) -> Result<(), EngineError> {
        let pending: Vec<String> = store::sqlx::query_scalar(
            "SELECT q.payload FROM effect_queue q WHERE q.kind='geist' AND q.status IN ('done','failed','uncertain')
             AND json_extract(q.payload,'$.geist.origin.kind')='operand'
             AND NOT EXISTS (SELECT 1 FROM karma_rule_application a
                WHERE a.rule_uid=json_extract(q.payload,'$.geist.rule')
                AND a.rule_revision=json_extract(q.payload,'$.geist.generation')
                AND a.event_id=json_extract(q.payload,'$.geist.occurrence')
                AND a.attempt=json_extract(q.payload,'$.query_context.event.attempt'))")
            .fetch_all(&self.store.pool).await?;
        for payload in pending {
            self.resume_command_query(&serde_json::from_str(&payload)?).await?;
        }
        Ok(())
    }
}
