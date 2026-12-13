use super::protocol;
use crate::{Store, StoreError, write_tx};
use nucleus::projection::{Context, Incomplete, MAX_CACHE_BYTES, MAX_SPANS, Scheduled, Span};
use serde::Serialize;
use serde_json::to_string;
use sqlx::{query, query_scalar};

/// The calendar and schedule that share a single cache slot.
pub struct SchedulePublication<'a> {
    pub context: &'a Context,
    pub source: i64,
    pub base_ms: i64,
    pub expires_ms: i64,
    pub incomplete: Option<&'a Incomplete>,
    pub spans: &'a [Span],
    pub schedule: &'a [Scheduled],
}

/// Whether a live forecast could replace the cached window.
#[derive(Debug, PartialEq, Eq)]
pub enum PublishOutcome {
    Published,
    Superseded,
    Expired,
}

impl SchedulePublication<'_> {
    /// Checks the source revision and the execution clock inside the write transaction.
    /// A stale result leaves the previous window and its rows intact.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid identity, forecast data, or a failed transaction.
    pub async fn publish_current(self, store: &Store) -> Result<PublishOutcome, StoreError> {
        let expires_ms = self.expires_ms;
        write_schedule(store, self, || {
            nucleus::execution::now().timestamp_millis() >= expires_ms
        })
        .await
    }
}

/// Publishes a calendar for the given source revision.
/// Returns `false` if the source changed before the transaction acquired its lock.
///
/// # Errors
///
/// Returns an error for invalid identity, forecast data, or a failed transaction.
pub async fn publish(
    store: &Store,
    context: &Context,
    source: i64,
    base_ms: i64,
    expires_ms: i64,
    incomplete: Option<&Incomplete>,
    spans: &[Span],
) -> Result<bool, StoreError> {
    publish_schedule(
        store,
        context,
        source,
        base_ms,
        expires_ms,
        incomplete,
        spans,
        &[],
    )
    .await
}

/// Atomically publishes a calendar and schedule if the source revision still matches.
/// The caller supplies the entire time window, including for historical replay.
///
/// # Errors
///
/// Returns an error for invalid identity, forecast data, or a failed transaction.
#[expect(
    clippy::too_many_arguments,
    reason = "preserves the public Store projection API"
)]
pub async fn publish_schedule(
    store: &Store,
    context: &Context,
    source: i64,
    base_ms: i64,
    expires_ms: i64,
    incomplete: Option<&Incomplete>,
    spans: &[Span],
    schedule: &[Scheduled],
) -> Result<bool, StoreError> {
    let publication = SchedulePublication {
        context,
        source,
        base_ms,
        expires_ms,
        incomplete,
        spans,
        schedule,
    };
    Ok(write_schedule(store, publication, || false).await? == PublishOutcome::Published)
}

async fn write_schedule(
    store: &Store,
    publication: SchedulePublication<'_>,
    mut expired: impl FnMut() -> bool,
) -> Result<PublishOutcome, StoreError> {
    let SchedulePublication {
        context,
        source,
        base_ms,
        expires_ms,
        incomplete,
        spans,
        schedule,
    } = publication;
    if spans.len() > MAX_SPANS || schedule.len() > MAX_SPANS {
        return Err(protocol("projection span budget exceeded"));
    }
    let encoded = encode(spans)?;
    let encoded_schedule = encode(schedule)?;
    if encoded
        .iter()
        .chain(&encoded_schedule)
        .map(String::len)
        .sum::<usize>()
        > MAX_CACHE_BYTES
    {
        return Err(protocol("projection byte budget exceeded"));
    }
    let Some(identity) = store.execution_identity() else {
        return Err(protocol(
            "projection publication requires execution identity",
        ));
    };
    let pool = &store.pool;
    let key = context.key(identity).map_err(protocol)?;
    let mut tx = write_tx(pool).await?;
    let current: i64 = query_scalar("SELECT revision FROM projection_source WHERE id = 1")
        .fetch_one(&mut *tx)
        .await?;
    if current != source {
        tx.rollback().await?;
        return Ok(PublishOutcome::Superseded);
    }
    // Encoding or waiting for the writer may have consumed the remaining lifetime.
    if expired() {
        tx.rollback().await?;
        return Ok(PublishOutcome::Expired);
    }
    query("DELETE FROM projection_span")
        .execute(&mut *tx)
        .await?;
    query("DELETE FROM projection_schedule")
        .execute(&mut *tx)
        .await?;
    for (span, payload) in spans.iter().zip(encoded) {
        query("INSERT INTO projection_span VALUES (?, ?, ?, ?, ?)")
            .bind(&span.id)
            .bind(span.record.as_str())
            .bind(span.from_ms)
            .bind(span.until_ms)
            .bind(payload)
            .execute(&mut *tx)
            .await?;
    }
    for (entry, payload) in schedule.iter().zip(encoded_schedule) {
        query("INSERT INTO projection_schedule VALUES (?, ?, ?, ?, ?)")
            .bind(&entry.id)
            .bind(entry.record.as_str())
            .bind(entry.time.from_ms)
            .bind(entry.time.until_ms)
            .bind(payload)
            .execute(&mut *tx)
            .await?;
    }
    query("INSERT INTO projection_window VALUES (1, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET cache_key = excluded.cache_key, source_revision = excluded.source_revision, base_ms = excluded.base_ms, expires_ms = excluded.expires_ms, from_ms = excluded.from_ms, until_ms = excluded.until_ms, incomplete = excluded.incomplete")
        .bind(key.as_str()).bind(source).bind(base_ms).bind(expires_ms).bind(context.window.from_ms).bind(context.window.until_ms).bind(incomplete.map(to_string).transpose().map_err(protocol)?).execute(&mut *tx).await?;
    // Inserting the rows can itself outlast the window. Roll back the entire replacement.
    if expired() {
        tx.rollback().await?;
        return Ok(PublishOutcome::Expired);
    }
    tx.commit().await?;
    Ok(PublishOutcome::Published)
}

fn encode<T: Serialize>(entries: &[T]) -> Result<Vec<String>, StoreError> {
    entries
        .iter()
        .map(|entry| to_string(entry).map_err(protocol))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projection::{cached_until, revision};
    use nucleus::projection::{ExecutionIdentity, Window};

    #[tokio::test]
    async fn expiry_during_replacement_rolls_back_the_slot_and_commit_sequence() {
        static IDENTITY: std::sync::LazyLock<ExecutionIdentity> = std::sync::LazyLock::new(|| {
            ExecutionIdentity::parse(format!("sha256:{}", "a".repeat(64))).unwrap()
        });
        let store = Store::open_memory()
            .await
            .unwrap()
            .with_execution_identity(&IDENTITY);
        let source = revision(&store.pool).await.unwrap();
        let base = 1_700_000_000_000;
        let context = Context {
            actor: None,
            window: Window {
                from_ms: base,
                until_ms: base + 86_400_000,
                timezone: "UTC".into(),
            },
        };
        assert!(
            publish(&store, &context, source, base, base + 60_000, None, &[])
                .await
                .unwrap()
        );
        let sequence = || {
            query_scalar::<_, i64>("SELECT value FROM commit_sequence WHERE id = 1")
                .fetch_one(&store.pool)
        };
        let before = sequence().await.unwrap();
        let replacement = SchedulePublication {
            context: &context,
            source,
            base_ms: base,
            expires_ms: base + 1_000,
            incomplete: None,
            spans: &[],
            schedule: &[],
        };
        // Let the first check succeed, then expire at the last check before COMMIT.
        let mut checks = 0;
        let result = write_schedule(&store, replacement, || {
            checks += 1;
            checks == 2
        })
        .await
        .unwrap();
        assert_eq!(result, PublishOutcome::Expired);
        assert_eq!(sequence().await.unwrap(), before);
        assert_eq!(
            cached_until(&store, &context, base + 1_000).await.unwrap(),
            Some(base + 60_000)
        );
    }
}
