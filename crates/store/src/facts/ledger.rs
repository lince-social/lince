use std::fmt;

use chrono::{DateTime, Utc};
use nucleus::{
    Cause, DecimalValue, Fact,
    performance::{Span, add},
};
use sqlx::{QueryBuilder, Row, SqlitePool, query, query_scalar};

use super::{
    instant,
    rows::{Summary, map_fact, summary},
};
use crate::StoreError;

fn instant_str(value: &str) -> String {
    DateTime::parse_from_rfc3339(value)
        .map_or_else(|_| value.to_owned(), |at| instant(at.with_timezone(&Utc)))
}

pub async fn list_since(
    pool: &SqlitePool,
    since_rfc3339: Option<&str>,
    limit: i64,
) -> Result<Vec<Fact>, StoreError> {
    let query = match since_rfc3339 {
        Some(since) => query("SELECT * FROM fact WHERE at >= ? ORDER BY rowid LIMIT ?")
            .bind(instant_str(since)),
        None => query("SELECT * FROM fact ORDER BY rowid LIMIT ?"),
    };
    query.bind(limit).try_map(map_fact).fetch_all(pool).await
}

pub struct LedgerRow {
    pub uid: String,
    pub record_uid: String,
    pub delta: DecimalValue,
    pub at: DateTime<Utc>,
    pub actor_uid: Option<String>,
    pub cause: Cause,
    pub payload: Option<String>,
}

impl fmt::Debug for LedgerRow {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LedgerRow")
            .field("delta", &self.delta)
            .field("at", &self.at)
            .field("cause_kind", &self.cause.kind)
            .finish_non_exhaustive()
    }
}

pub async fn ledger_since(
    pool: &SqlitePool,
    since_rfc3339: Option<&str>,
    limit: i64,
    include_details: bool,
) -> Result<Vec<LedgerRow>, StoreError> {
    let _read = Span::new("fact-ledger-read-await");
    let mut query =
        QueryBuilder::new("SELECT uid, record_uid, delta_mantissa, delta_scale, at, cause_kind, ");
    let (projection, counter) = if include_details {
        (
            "actor_uid, cause_uid, payload FROM fact",
            "fact-ledger-detail-rows",
        )
    } else {
        (
            "NULL AS actor_uid, NULL AS cause_uid, NULL AS payload FROM fact",
            "fact-ledger-aggregate-rows",
        )
    };
    query.push(projection);
    if let Some(since) = since_rfc3339 {
        query.push(" WHERE at >= ").push_bind(instant_str(since));
    }
    query.push(" ORDER BY rowid LIMIT ").push_bind(limit);
    let rows = query.build().fetch_all(pool).await?;
    add(counter, u64::try_from(rows.len()).unwrap_or(u64::MAX));
    rows.into_iter()
        .map(|row| {
            let Summary {
                delta,
                at,
                actor_uid,
                cause,
            } = summary(&row)?;
            Ok(LedgerRow {
                uid: row.try_get("uid")?,
                record_uid: row.try_get("record_uid")?,
                delta,
                at,
                actor_uid,
                cause,
                payload: row.try_get("payload")?,
            })
        })
        .collect()
}

pub async fn hours_since_last(
    pool: &SqlitePool,
    record_uid: &str,
    now: DateTime<Utc>,
) -> Result<Option<f64>, StoreError> {
    let last: Option<String> =
        query_scalar("SELECT at FROM fact WHERE record_uid = ? ORDER BY rowid DESC LIMIT 1")
            .bind(record_uid)
            .fetch_optional(pool)
            .await?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "The supported calendar range in whole seconds fits exactly in f64"
    )]
    Ok(last.and_then(|at| {
        DateTime::parse_from_rfc3339(&at)
            .ok()
            .map(|at| (now - at.with_timezone(&Utc)).num_seconds() as f64 / 3600.0)
    }))
}
