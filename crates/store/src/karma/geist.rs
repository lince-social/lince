//! Durable commands shared by ordinary Rules and typed Program routes.

use std::collections::BTreeMap;

use nucleus::karma::{GeistBinding, LiteralValue};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    pub origin: Origin,
    pub id: String,
    pub actor: Option<String>,
    pub cell: String,
    pub target: String,
    pub rule: String,
    pub generation: u64,
    pub occurrence: String,
    pub binding: GeistBinding,
    pub inputs: BTreeMap<String, LiteralValue>,
    pub input_digest: String,
    pub issued_at_ms: i64,
    pub ancestry: Vec<String>,
}

use chrono::{DateTime, Utc};
use nucleus::karma::{CandidateRoute, KarmaCandidateProposal, canonical_hash};
use sqlx::{Row, Sqlite, Transaction};

use crate::StoreError;

/// A local binding has to remain attached to its original owner until commit.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Origin {
    Operand {
        key: String,
        reference: String,
        prefix: String,
        context: String,
    },
    Rule {
        position: usize,
    },
    Program {
        route_id: String,
        revision: String,
        position: usize,
    },
    Signal {
        schedule: String,
    },
}

pub struct Dispatch {
    pub origin: Origin,
    pub actor: Option<String>,
    pub rule: String,
    pub generation: u64,
    pub target: String,
    pub occurrence: String,
    pub binding: GeistBinding,
    pub inputs: BTreeMap<String, LiteralValue>,
    pub ancestry: Vec<String>,
}

tokio::task_local! {
    pub static ANCESTRY: Vec<String>;
}

pub fn ancestry() -> Vec<String> {
    ANCESTRY.try_with(Clone::clone).unwrap_or_default()
}

fn protocol(error: impl ToString) -> StoreError {
    StoreError::Protocol(error.to_string())
}

impl Invocation {
    fn hashes(&self) -> Result<(String, String), StoreError> {
        let id = canonical_hash(
            "karma.geist-invocation.v1",
            &(
                &self.cell,
                &self.rule,
                self.generation,
                &self.occurrence,
                &self.origin,
                &self.binding.uid,
                self.binding.revision,
            ),
        )
        .map_err(protocol)?;
        let input = canonical_hash(
            "karma.geist-inputs.v1",
            &(
                &self.actor,
                &self.target,
                &self.binding,
                &self.inputs,
                &self.ancestry,
            ),
        )
        .map_err(protocol)?;
        Ok((id.as_str().into(), input.as_str().into()))
    }

    pub fn validates(&self) -> bool {
        self.binding.validate().is_ok()
            && self.ancestry.len() <= 16
            && self.ancestry.last() == Some(&self.rule)
            && self
                .hashes()
                .is_ok_and(|(id, input)| id == self.id && input == self.input_digest)
    }
}

/// Write the intent on the same transaction as the cursor. The ordinary
/// request ID is retained for Rule history and ordering within one firing.
pub async fn enqueue(
    tx: &mut Transaction<'_, Sqlite>,
    dispatch: Dispatch,
    occurrence: Option<&nucleus::simulation::RuleOccurrence>,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    dispatch.binding.validate().map_err(protocol)?;
    let cell: String = sqlx::query_scalar(
        "SELECT uid FROM record WHERE kind = 'device' AND slug = ? AND deleted_at IS NULL",
    )
    .bind(crate::cells::LOCAL_CELL_SLUG)
    .fetch_one(&mut **tx)
    .await?;
    let mut request = Invocation {
        id: String::new(),
        actor: dispatch.actor,
        cell,
        target: dispatch.target,
        rule: dispatch.rule,
        generation: dispatch.generation,
        occurrence: dispatch.occurrence,
        origin: dispatch.origin,
        binding: dispatch.binding,
        inputs: dispatch.inputs,
        input_digest: String::new(),
        // Clock advancement and catch-up can carry a logical time far from
        // the dispatch clock. Charge queue latency to the actual live budget.
        issued_at_ms: nucleus::execution::now().timestamp_millis(),
        ancestry: dispatch.ancestry,
    };
    let cycle = request.ancestry.len() >= 16 || request.ancestry.contains(&request.rule);
    request.ancestry.push(request.rule.clone());
    (request.id, request.input_digest) = request.hashes()?;
    if let Some(known) = sqlx::query_scalar::<_, String>(
        "SELECT input_digest FROM karma_geist_delivery WHERE invocation_id = ?",
    )
    .bind(&request.id)
    .fetch_optional(&mut **tx)
    .await?
    {
        if known != request.input_digest {
            return Err(protocol("conflicting inputs for the same Karma invocation"));
        }
        return Ok(());
    }
    let mut payload = serde_json::json!({"actor": request.actor, "geist": request});
    let legacy =
        if let (Some(occurrence), Origin::Rule { position }) = (occurrence, &request.origin) {
            payload["rule"] = request.rule.clone().into();
            payload["revision"] = request.generation.into();
            payload["occurrence"] = serde_json::to_value(occurrence).map_err(protocol)?;
            Some(format!(
                "{}:{}:{}:{position}",
                request.occurrence, request.rule, request.generation
            ))
        } else {
            None
        };
    let request_id = if let Origin::Operand { key, context, .. } = &request.origin {
        payload["query_context"] = serde_json::from_str(context).map_err(protocol)?;
        key
    } else {
        legacy.as_ref().unwrap_or(&request.id)
    };
    payload["request_id"] = request_id.clone().into();
    let uid = nucleus::new_uid("e");
    let at = now.to_rfc3339();
    sqlx::query(
        "INSERT INTO effect_queue (uid,kind,payload,origin_uid,created_at,request_id)
                 VALUES (?,'geist',?,?,?,?)",
    )
    .bind(&uid)
    .bind(payload.to_string())
    .bind(&request.target)
    .bind(&at)
    .bind(request_id)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO karma_geist_delivery(invocation_id,input_digest,effect_uid) VALUES (?,?,?)",
    )
    .bind(&request.id)
    .bind(&request.input_digest)
    .bind(&uid)
    .execute(&mut **tx)
    .await?;
    if cycle {
        // Refuse a cycle locally. Emitting another receipt event here would feed
        // a receipt-triggered cycle even when its host was never called.
        sqlx::query("UPDATE effect_queue SET origin_uid = NULL, status = 'failed', result = 'Karma feedback cycle', attempts = 1, finished_at = ? WHERE uid = ?")
            .bind(&at).bind(&uid).execute(&mut **tx).await?;
        sqlx::query("INSERT INTO karma_effect_outcome(effect_uid, attempt, status, result, at) VALUES (?, 1, 'failed', 'Karma feedback cycle', ?)")
            .bind(&uid).bind(&at).execute(&mut **tx).await?;
    }
    Ok(())
}

pub(super) async fn route(
    tx: &mut Transaction<'_, Sqlite>,
    proposal: &KarmaCandidateProposal,
    generation: u64,
    position: usize,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    if proposal.route != CandidateRoute::Act {
        return Ok(());
    }
    let Some(route) = sqlx::query(
        "SELECT r.*, coalesce(scope.ancestry, '[]') AS ancestry FROM karma_geist_route r
         JOIN karma_program p ON p.record_uid = r.program_uid AND p.handle_revision = r.generation
                              AND p.active_revision_hash = r.revision
         JOIN karma_occurrence o ON o.occurrence_hash = ? AND o.cell_sequence >= r.first_sequence
         LEFT JOIN karma_event_scope scope ON scope.occurrence_hash = o.occurrence_hash
         WHERE r.program_uid = ? AND r.revision = ? AND r.generation = ? AND r.template = ?
           AND (scope.inbox_seq IS NULL OR scope.inbox_seq > r.after_inbox)",
    )
    .bind(proposal.occurrence_hash.as_str())
    .bind(&proposal.program_uid)
    .bind(proposal.program_revision_hash.as_str())
    .bind(i64::try_from(generation).map_err(protocol)?)
    .bind(proposal.template.as_str())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    let dispatch = Dispatch {
        origin: Origin::Program {
            route_id: route.try_get("route_id")?,
            revision: route.try_get("revision")?,
            position,
        },
        actor: route.try_get("actor")?,
        rule: proposal.program_uid.clone(),
        generation,
        target: route.try_get("target")?,
        occurrence: proposal.occurrence_hash.as_str().into(),
        binding: serde_json::from_str(route.try_get("binding")?).map_err(protocol)?,
        inputs: proposal
            .fields
            .iter()
            .map(|(id, value)| (id.as_str().into(), value.clone()))
            .collect(),
        ancestry: serde_json::from_str(route.try_get("ancestry")?).map_err(protocol)?,
    };
    enqueue(tx, dispatch, None, now).await
}
