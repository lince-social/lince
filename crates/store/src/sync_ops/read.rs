use sqlx::{SqlitePool, query_as, query_scalar};

use super::OpRow;
use crate::{StoreError, cells::LOCAL_CELL_SLUG};

/// Reads general-feed operations for an Organ after the given sequence.
pub async fn after(
    pool: &SqlitePool,
    organ_uid: &str,
    seq: i64,
    limit: i64,
) -> Result<Vec<OpRow>, StoreError> {
    query_as(
        "SELECT * FROM sync_op
          WHERE seq > ? AND replica_root IS NULL AND organ_uid = ?
          ORDER BY seq LIMIT ?",
    )
    .bind(seq)
    .bind(organ_uid)
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// Reads operations in the given replica root after the supplied sequence.
pub async fn after_in_root(
    pool: &SqlitePool,
    root: &str,
    seq: i64,
    limit: i64,
) -> Result<Vec<OpRow>, StoreError> {
    query_as("SELECT * FROM sync_op WHERE seq > ? AND replica_root = ? ORDER BY seq LIMIT ?")
        .bind(seq)
        .bind(root)
        .bind(limit)
        .fetch_all(pool)
        .await
}

/// Reads a field's operation history in sequence order.
pub async fn for_field(
    pool: &SqlitePool,
    tbl: &str,
    uid: &str,
    field: &str,
) -> Result<Vec<OpRow>, StoreError> {
    query_as("SELECT * FROM sync_op WHERE tbl = ? AND uid = ? AND field = ? ORDER BY seq")
        .bind(tbl)
        .bind(uid)
        .bind(field)
        .fetch_all(pool)
        .await
}

/// Returns the highest clock seen for the specified field, if present.
pub async fn latest_hlc_for_field(
    pool: &SqlitePool,
    tbl: &str,
    uid: &str,
    field: &str,
) -> Result<Option<i64>, StoreError> {
    query_scalar("SELECT MAX(hlc) AS hlc FROM sync_op WHERE tbl = ? AND uid = ? AND field = ?")
        .bind(tbl)
        .bind(uid)
        .bind(field)
        .fetch_one(pool)
        .await
}

/// Returns the authoring Organ of the highest-clock field operation.
pub async fn latest_author_for_field(
    pool: &SqlitePool,
    tbl: &str,
    uid: &str,
    field: &str,
) -> Result<Option<String>, StoreError> {
    query_scalar(
        "SELECT organ_uid FROM sync_op
          WHERE tbl = ? AND uid = ? AND field = ?
          ORDER BY hlc DESC
          LIMIT 1",
    )
    .bind(tbl)
    .bind(uid)
    .bind(field)
    .fetch_optional(pool)
    .await
}

/// Returns the highest stored hybrid clock, if the log contains operations.
pub async fn max_hlc(pool: &SqlitePool) -> Result<Option<i64>, StoreError> {
    query_scalar("SELECT MAX(hlc) AS hlc FROM sync_op")
        .fetch_one(pool)
        .await
}

/// Returns the hybrid clock of the newest operation this Cell wrote itself, if it wrote any.
/// Imported operations carry their author's Cell, so they leave it where it was.
pub async fn own_head(pool: &SqlitePool) -> Result<Option<i64>, StoreError> {
    query_scalar(
        "SELECT MAX(hlc) AS hlc FROM sync_op
          WHERE actor_cell = (SELECT uid FROM record WHERE slug = ? AND kind = 'device' LIMIT 1)",
    )
    .bind(LOCAL_CELL_SLUG)
    .fetch_one(pool)
    .await
}

/// Returns the largest stored sequence, or zero for an empty log.
pub async fn max_seq(pool: &SqlitePool) -> Result<i64, StoreError> {
    query_scalar("SELECT COALESCE(MAX(seq), 0) AS seq FROM sync_op")
        .fetch_one(pool)
        .await
}

/// Reads the entire log in hybrid-clock order, breaking ties by sequence.
pub async fn all_by_hlc(pool: &SqlitePool) -> Result<Vec<OpRow>, StoreError> {
    query_as("SELECT * FROM sync_op ORDER BY hlc, seq")
        .fetch_all(pool)
        .await
}

/// Reads the latest set operation for each stored Record field.
pub async fn record_field_tips(pool: &SqlitePool) -> Result<Vec<OpRow>, StoreError> {
    query_as("SELECT * FROM record_field_tip")
        .fetch_all(pool)
        .await
}

/// Current user-visible fields and their winning scalar operations, from one
/// consistent read. Registered slugs and collaborative text have other authorities.
pub async fn auditable_record_fields(
    pool: &SqlitePool,
) -> Result<Vec<(String, String, Option<String>, String)>, StoreError> {
    query_as(
        "SELECT tip.uid, tip.field, tip.value,
                CASE tip.field WHEN 'head' THEN r.head WHEN 'body' THEN r.body
                    WHEN 'kind' THEN r.kind WHEN 'slug' THEN COALESCE(r.slug,'') END
           FROM record_field_tip tip JOIN record r ON r.uid=tip.uid AND r.deleted_at IS NULL
          WHERE tip.field IN ('head','body','kind','slug')
            AND (tip.field <> 'slug' OR NOT EXISTS (
                SELECT 1 FROM record_property WHERE record_uid=tip.uid AND property='slug'))
            AND (tip.field NOT IN ('head','body') OR (
                NOT EXISTS (SELECT 1 FROM record_doc WHERE record_uid=tip.uid)
                AND NOT EXISTS (SELECT 1 FROM sync_op WHERE tbl='record'
                    AND kind IN ('crdt','snapshot') AND uid=tip.uid)))",
    )
    .fetch_all(pool)
    .await
}

/// Looks up an operation by its local sequence.
pub async fn get_by_seq(pool: &SqlitePool, seq: i64) -> Result<Option<OpRow>, StoreError> {
    query_as("SELECT * FROM sync_op WHERE seq = ?")
        .bind(seq)
        .fetch_optional(pool)
        .await
}

/// Returns the highest clock among set operations for the given row.
pub async fn latest_set_hlc_for_row(
    pool: &SqlitePool,
    tbl: &str,
    uid: &str,
) -> Result<Option<i64>, StoreError> {
    query_scalar("SELECT MAX(hlc) AS hlc FROM sync_op WHERE tbl = ? AND uid = ? AND kind = 'set'")
        .bind(tbl)
        .bind(uid)
        .fetch_one(pool)
        .await
}
