//! Convert committed owner changes to typed occurrences without losing eligibility on restart.

use chrono::{DateTime, Utc};
use nucleus::karma::{
    KarmaOccurrenceEnvelope, TimestampMs,
    occurrence::{Event, EventKind},
};
use sqlx::{Row, SqlitePool};

use super::occurrences::{KarmaOccurrenceCommit, ingest_tx};
use crate::StoreError;

fn protocol(error: impl ToString) -> StoreError {
    StoreError::Protocol(error.to_string())
}

pub async fn pending(pool: &SqlitePool) -> Result<bool, StoreError> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM karma_event_inbox)")
        .fetch_one(pool)
        .await
}

/// A small page bounds time in the writer. The event and its frozen audience
/// survive a crash together or neither does. A later activation cannot join.
pub async fn ingest_page(pool: &SqlitePool, now: DateTime<Utc>) -> Result<usize, StoreError> {
    if !pending(pool).await? {
        return Ok(0);
    }
    let mut tx = crate::write_tx(pool).await?;
    let rows = sqlx::query(
        "SELECT e.*,
           CASE WHEN e.kind = 'sync' THEN EXISTS (
               SELECT 1 FROM fact_origin f WHERE f.fact_uid = e.source
                 AND json_extract(f.payload, '$.cause.kind') = 'signal'
                 AND json_extract(f.payload, '$.cause.uid') = e.subject)
                ELSE 0 END AS synced_signal
         FROM karma_event_inbox e ORDER BY e.seq LIMIT 32",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in &rows {
        let kind = match row.try_get::<&str, _>("kind")? {
            "startup" => EventKind::Startup,
            "owner" => EventKind::Owner,
            "boundary" => EventKind::Boundary,
            "job" => EventKind::Job,
            "fact" => EventKind::Fact,
            "signal" => EventKind::Signal,
            "decision" => EventKind::Decision,
            "receipt" => EventKind::Receipt,
            "sync" if row.try_get::<bool, _>("synced_signal")? => EventKind::SyncSignal,
            "sync" => EventKind::Sync,
            _ => return Err(protocol("unrecognized Karma event source")),
        };
        let instant = DateTime::parse_from_rfc3339(row.try_get("at")?).map_err(protocol)?;
        let event = Event {
            subject: row.try_get("subject")?,
            source: row.try_get("source")?,
            at: TimestampMs::from_millis(instant.timestamp_millis()).map_err(protocol)?,
            concepts: serde_json::from_str(row.try_get("concepts")?).map_err(protocol)?,
            kind,
        };
        let envelope = KarmaOccurrenceEnvelope::event(event, None).map_err(protocol)?;
        if let KarmaOccurrenceCommit::Inserted(inserted) =
            ingest_tx(&mut tx, &envelope, now).await?
        {
            sqlx::query("INSERT INTO karma_event_scope(occurrence_hash, inbox_seq, members, ancestry) VALUES (?, ?, ?, ?)")
                .bind(inserted.occurrence_hash.as_str())
                .bind(row.try_get::<i64, _>("seq")?)
                .bind(row.try_get::<&str, _>("members")?)
                .bind(row.try_get::<&str, _>("ancestry")?)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DELETE FROM karma_event_inbox WHERE seq = ?")
            .bind(row.try_get::<i64, _>("seq")?)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(rows.len())
}

/// Repeating a manual request returns its original occurrence, including its
/// original timestamp. The caller authorizes the Program before entering here.
pub async fn manual(
    pool: &SqlitePool,
    program: &str,
    generation: u64,
    request: &str,
    now: DateTime<Utc>,
) -> Result<String, StoreError> {
    let event = Event {
        kind: EventKind::Manual,
        subject: program.to_owned(),
        source: request.into(),
        at: TimestampMs::from_millis(now.timestamp_millis()).map_err(protocol)?,
        concepts: Default::default(),
    };
    let identity = event.identity().map_err(protocol)?;
    let mut tx = crate::write_tx(pool).await?;
    if let Some(hash) = sqlx::query_scalar::<_, String>("SELECT occurrence_hash FROM karma_occurrence WHERE source_kind = 'manual' AND source_identity = ?")
        .bind(identity.as_str())
        .fetch_optional(&mut *tx)
        .await?
    {
        tx.rollback().await?;
        return Ok(hash);
    }
    let envelope = KarmaOccurrenceEnvelope::event(event, None).map_err(protocol)?;
    let hash = envelope.occurrence_hash().map_err(protocol)?;
    ingest_tx(&mut tx, &envelope, now).await?;
    sqlx::query("INSERT INTO karma_event_scope (occurrence_hash,members,ancestry) VALUES (?,json_object(?,?),'[]')")
        .bind(hash.as_str())
        .bind(program)
        .bind(i64::try_from(generation).map_err(protocol)?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(hash.as_str().into())
}

/// Read either the triggering sample or the latest sample. Expiration of the
/// latest value is missing data. Do not fall back to an older prediction.
pub async fn signal(
    pool: &SqlitePool,
    signal: &str,
    sample: Option<&str>,
    now_ms: i64,
) -> Result<Option<(nucleus::DecimalValue, i64)>, StoreError> {
    let latest = sqlx::query(
        "WITH samples AS (
            SELECT f.rowid AS position, f.at, f.record_uid,
                   coalesce(json_extract(o.payload,'$.cause.kind'), f.cause_kind) AS kind,
                   coalesce(json_extract(o.payload,'$.cause.uid'), f.cause_uid) AS producer,
                   CASE WHEN o.fact_uid IS NULL THEN f.payload ELSE json_extract(o.payload,'$.payload') END AS payload
            FROM fact f LEFT JOIN fact_origin o ON o.fact_uid = f.uid
            WHERE f.record_uid = ?1 AND (?2 IS NULL OR f.uid = ?2)
         ) SELECT at, payload FROM samples
           WHERE kind = 'signal' AND producer = record_uid AND json_valid(payload)
             AND json_type(payload, '$.sample') = 'text'
             AND NOT EXISTS (SELECT 1 FROM signal_stream WHERE signal_uid = ?1)
           ORDER BY at DESC, position DESC LIMIT 1"
    )
    .bind(signal)
    .bind(sample)
    .fetch_optional(pool)
    .await?;
    let Some(row) = latest else { return Ok(None) };
    let at = DateTime::parse_from_rfc3339(row.try_get("at")?)
        .map_err(protocol)?
        .timestamp_millis();
    let value: serde_json::Value =
        serde_json::from_str(row.try_get("payload")?).map_err(protocol)?;
    let observed_at = value
        .get("observed_at_ms")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(at);
    if at > now_ms
        || observed_at > at
        || value
            .get("expires_at_ms")
            .is_some_and(|expiry| expiry.as_i64().is_none_or(|ms| ms <= now_ms))
    {
        return Ok(None);
    }
    Ok(value["sample"]
        .as_str()
        .and_then(|number| nucleus::DecimalValue::parse_inferred(number).ok())
        .map(|number| (number, observed_at)))
}

/// An event carries only source identity. Raw data stays in its owner's
/// retention domain. Interest and generation are captured in the same write.
pub async fn host_event(
    pool:&SqlitePool, actor:Option<&str>, kind:EventKind, subject:&str, source:&str, at:DateTime<Utc>,
) -> Result<bool,StoreError> {
    if !matches!(kind,EventKind::Startup|EventKind::Owner|EventKind::Boundary|EventKind::Job)
        || source.is_empty() || source.len()>512 || subject.is_empty() || subject.len()>512
        || source.contains(char::is_control) || subject.contains(char::is_control) {
        return Err(protocol("Invalid owner occurrence"));
    }
    let ancestry = super::geist::ancestry();
    if ancestry.len()>=16 { return Err(protocol("Host event chain exhausted")); }
    let identity = nucleus::json::sha256_hex(&("karma.host-event.v1",actor,kind,subject,source)).map_err(protocol)?;
    let key = if kind==EventKind::Startup { "" } else { subject };
    let mut tx=crate::write_tx(pool).await?;
    let reserved=sqlx::query("INSERT OR IGNORE INTO karma_host_publication(source,kind,subject,at) VALUES(?,?,?,?)")
        .bind(&identity).bind(kind.name()).bind(subject).bind(at.to_rfc3339())
        .execute(&mut *tx).await?.rows_affected();
    if reserved==0 { tx.rollback().await?; return Ok(false); }
    let n=sqlx::query("INSERT INTO karma_event_inbox(kind,subject,source,at,members,ancestry)
        SELECT ?,?,?,?,json_group_object(i.program_uid,i.generation),?
        FROM karma_event_interest i JOIN karma_program p ON i.program_uid=p.record_uid
        WHERE i.kind=? AND i.subject=? AND (? OR p.owner_person_uid IS ?)
            AND i.generation=p.handle_revision AND p.status='active'
        HAVING count(*)>0")
        .bind(kind.name()).bind(subject).bind(&identity).bind(at.to_rfc3339())
        .bind(serde_json::to_string(&ancestry).map_err(protocol)?)
        .bind(kind.name()).bind(key).bind(kind==EventKind::Startup).bind(actor)
        .execute(&mut *tx).await?.rows_affected();
    tx.commit().await?;
    Ok(n>0)
}

