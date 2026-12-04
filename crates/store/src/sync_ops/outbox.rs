use nucleus::execution::now;
use sqlx::{Row, SqlitePool, query, query_as, sqlite::SqliteRow};

use super::op_in_scope;
use crate::StoreError;

/// An outgoing operation awaiting delivery to a particular Organ.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OutboxRow {
    pub contact_organ: String,
    pub tbl: String,
    pub uid: String,
    pub field: String,
    pub kind: String,
    pub seq: i64,
    pub attempts: i64,
}

/// Lists pending deliveries in contact and sequence order.
pub async fn outbox_due(pool: &SqlitePool) -> Result<Vec<OutboxRow>, StoreError> {
    query_as("SELECT * FROM sync_outbox ORDER BY contact_organ, seq")
        .fetch_all(pool)
        .await
}

/// Reads the oldest pending entries for up to four recipients after the cursor.
/// Seek to the next recipient using the index so a disconnected peer with a
/// large backlog cannot monopolize the pass.
pub async fn outbox_window(
    pool: &SqlitePool,
    after: Option<&str>,
) -> Result<Vec<OutboxRow>, StoreError> {
    let mut cursor = after.unwrap_or("").to_owned();
    let mut rows = Vec::new();
    for _ in 0..4 {
        let mut next: Option<String> = sqlx::query_scalar(
            "SELECT contact_organ FROM sync_outbox WHERE contact_organ > ? ORDER BY contact_organ LIMIT 1"
        ).bind(&cursor).fetch_optional(pool).await?;
        if next.is_none() && rows.is_empty() && after.is_some() {
            next = sqlx::query_scalar(
                "SELECT contact_organ FROM sync_outbox ORDER BY contact_organ LIMIT 1",
            )
            .fetch_optional(pool)
            .await?;
        }
        let Some(contact) = next else {
            break;
        };
        let page: Vec<OutboxRow> =
            query_as("SELECT * FROM sync_outbox WHERE contact_organ=? ORDER BY seq LIMIT 64")
                .bind(&contact)
                .fetch_all(pool)
                .await?;
        rows.extend(page);
        cursor = contact;
    }
    Ok(rows)
}

/// Acknowledges this exact queued sequence. A newer replacement survives.
pub async fn outbox_delete(pool: &SqlitePool, row: &OutboxRow) -> Result<(), StoreError> {
    query(
        "DELETE FROM sync_outbox
          WHERE contact_organ = ? AND tbl = ? AND uid = ? AND field = ? AND kind = ?
            AND seq = ?",
    )
    .bind(&row.contact_organ)
    .bind(&row.tbl)
    .bind(&row.uid)
    .bind(&row.field)
    .bind(&row.kind)
    .bind(row.seq)
    .execute(pool)
    .await?;
    Ok(())
}

/// Increments attempts on all pending deliveries for this contact.
pub async fn outbox_bump_attempts(
    pool: &SqlitePool,
    contact_organ: &str,
) -> Result<(), StoreError> {
    query("UPDATE sync_outbox SET attempts = attempts + 1 WHERE contact_organ = ?")
        .bind(contact_organ)
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes queued deliveries for this contact.
pub async fn outbox_clear_contact(
    pool: &SqlitePool,
    contact_organ: &str,
) -> Result<(), StoreError> {
    query("DELETE FROM sync_outbox WHERE contact_organ = ?")
        .bind(contact_organ)
        .execute(pool)
        .await?;
    Ok(())
}

const RELATED: &str = "FROM (
    SELECT 'record' AS tbl, ?1 AS uid
    UNION ALL SELECT 'fact', uid FROM fact WHERE record_uid=?1
    UNION ALL SELECT 'record_assertion', uid FROM record_assertion WHERE subject_uid=?1 OR object_uid=?1
) related CROSS JOIN sync_op op ON op.tbl=related.tbl AND op.uid=related.uid
WHERE op.replica_root IS NULL";

/// Queues each general-feed operation tip for this Record and its related rows.
/// The return value counts matching history even when the contact is ineligible.
pub async fn enqueue_record_for_contact(
    pool: &SqlitePool,
    contact_organ: &str,
    record_uid: &str,
) -> Result<usize, StoreError> {
    let mut tx = crate::write_tx(pool).await?;
    let scanned: i64 =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) {RELATED}")))
            .bind(record_uid)
            .fetch_one(&mut *tx)
            .await?;
    enqueue_record_for_contact_tx(&mut tx, contact_organ, record_uid).await?;
    tx.commit().await?;
    Ok(scanned as usize)
}

/// Enqueue and checkpoint a selection in the same transaction. Delivery reads
/// these tips in sequence order, including the opening quantity before its deltas.
pub async fn enqueue_record_for_contact_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    contact_organ: &str,
    record_uid: &str,
) -> Result<(), StoreError> {
    query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO sync_outbox (contact_organ, tbl, uid, field, kind, seq, queued_at)
         SELECT ?2, op.tbl, op.uid, op.field, op.kind, max(op.seq), ?3 {RELATED}
           AND EXISTS (SELECT 1 FROM organ_contact WHERE record_uid=?2 AND sync_out=1 AND trust!='blocked')
         GROUP BY op.tbl, op.uid, op.field, op.kind
         ON CONFLICT(contact_organ, tbl, uid, field, kind)
         DO UPDATE SET seq=excluded.seq, queued_at=excluded.queued_at WHERE excluded.seq > sync_outbox.seq"
    )))
    .bind(record_uid).bind(contact_organ).bind(now().to_rfc3339())
    .execute(&mut **tx).await?;
    Ok(())
}

/// Queues general-feed operation tips newly admitted by the widened scope.
/// The return value counts the rows inserted or updated.
pub async fn enqueue_widened_for_contact(
    pool: &SqlitePool,
    contact_organ: &str,
    before: Option<&[String]>,
    after: Option<&[String]>,
) -> Result<u64, StoreError> {
    let rows = query(
        "SELECT o.tbl, o.uid, o.field, o.kind, MAX(o.seq) AS seq
           FROM sync_op o
          WHERE o.replica_root IS NULL
          GROUP BY o.tbl, o.uid, o.field, o.kind",
    )
    .fetch_all(pool)
    .await?;
    let now = now().to_rfc3339();
    let mut queued = 0;
    for row in rows {
        let pending = Pending::from_row(&row);
        if pending.in_scope(after) && !pending.in_scope(before) {
            queued += pending.enqueue(pool, contact_organ, &now).await?;
        }
    }
    Ok(queued)
}

struct Pending<'a> {
    tbl: &'a str,
    uid: &'a str,
    field: &'a str,
    kind: &'a str,
    seq: i64,
}

impl<'a> Pending<'a> {
    fn from_row(row: &'a SqliteRow) -> Self {
        Self {
            tbl: row.get("tbl"),
            uid: row.get("uid"),
            field: row.get("field"),
            kind: row.get("kind"),
            seq: row.get("seq"),
        }
    }

    fn in_scope(&self, scope: Option<&[String]>) -> bool {
        op_in_scope(self.tbl, self.kind, self.field, scope)
    }

    async fn enqueue(
        &self,
        pool: &SqlitePool,
        contact: &str,
        now: &str,
    ) -> Result<u64, StoreError> {
        Ok(query(
            "INSERT INTO sync_outbox (contact_organ, tbl, uid, field, kind, seq, queued_at)
             SELECT ?, ?, ?, ?, ?, ?, ?
               FROM organ_contact
              WHERE record_uid = ? AND sync_out = 1 AND trust != 'blocked'
             ON CONFLICT(contact_organ, tbl, uid, field, kind)
             DO UPDATE SET seq = excluded.seq, queued_at = excluded.queued_at WHERE excluded.seq > sync_outbox.seq",
        )
        .bind(contact)
        .bind(self.tbl)
        .bind(self.uid)
        .bind(self.field)
        .bind(self.kind)
        .bind(self.seq)
        .bind(now)
        .bind(contact)
        .execute(pool)
        .await?
        .rows_affected())
    }
}
