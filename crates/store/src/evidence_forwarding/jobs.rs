use nucleus::trust_analysis::custody::{Acknowledgment, Offer, forwarding::SourceMode};
use serde::Serialize;
use serde_json::{Value, from_str, to_value};
use sqlx::{Row, Sqlite, Transaction, query, query_scalar, sqlite::SqliteRow};

use super::invalid;
use crate::StoreError;

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub sequence: i64,
    pub record: String,
    pub owner: String,
    pub source: String,
    pub mode: SourceMode,
    pub policy_version: u64,
    pub offer: Offer,
    pub endpoint: String,
    pub state: String,
    pub attempts: u8,
    pub sent_bytes: u32,
    pub error: Option<String>,
    pub acknowledgment: Option<Acknowledgment>,
}

pub async fn get_on(tx: &mut Transaction<'_, Sqlite>, record: &str) -> Result<Job, StoreError> {
    query("SELECT sequence,record_uid,owner_person_uid,source_record_uid,source_mode,policy_version,offer_json,endpoint,state,attempts,sent_bytes,error,acknowledgment_json FROM record_evidence_forwarding WHERE record_uid=?")
        .bind(record)
        .try_map(decode)
        .fetch_one(&mut **tx)
        .await
}

pub async fn pending_on(
    tx: &mut Transaction<'_, Sqlite>,
    now: i64,
) -> Result<Vec<String>, StoreError> {
    query_scalar("SELECT record_uid FROM record_evidence_forwarding WHERE state='pending' AND attempts<3 AND next_attempt<=? ORDER BY control DESC,sequence LIMIT 4")
        .bind(now)
        .fetch_all(&mut **tx)
        .await
}

pub async fn page_on(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    before: Option<i64>,
) -> Result<Vec<Value>, StoreError> {
    query("SELECT sequence,record_uid,owner_person_uid,source_record_uid,source_mode,policy_version,offer_json,endpoint,state,attempts,sent_bytes,error,acknowledgment_json FROM record_evidence_forwarding WHERE owner_person_uid=? AND sequence<? ORDER BY sequence DESC LIMIT 33")
        .bind(owner)
        .bind(before.unwrap_or(i64::MAX))
        .try_map(|row| to_value(decode(row)?).map_err(invalid))
        .fetch_all(&mut **tx)
        .await
}

fn decode(row: SqliteRow) -> Result<Job, StoreError> {
    Ok(Job {
        sequence: row.try_get("sequence")?,
        record: row.try_get("record_uid")?,
        owner: row.try_get("owner_person_uid")?,
        source: row.try_get("source_record_uid")?,
        mode: match row.try_get::<&str, _>("source_mode")? {
            "serving" => SourceMode::Serving,
            "custody" => SourceMode::Custody,
            _ => return Err(invalid("Unknown evidence delivery source")),
        },
        policy_version: u64::try_from(row.try_get::<i64, _>("policy_version")?).map_err(invalid)?,
        offer: from_str(row.try_get("offer_json")?).map_err(invalid)?,
        endpoint: row.try_get("endpoint")?,
        state: row.try_get("state")?,
        attempts: u8::try_from(row.try_get::<i64, _>("attempts")?).map_err(invalid)?,
        sent_bytes: u32::try_from(row.try_get::<i64, _>("sent_bytes")?).map_err(invalid)?,
        error: row.try_get("error")?,
        acknowledgment: row
            .try_get::<Option<&str>, _>("acknowledgment_json")?
            .map(|body| from_str(body).map_err(invalid))
            .transpose()?,
    })
}
