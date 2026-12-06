use sqlx::{AssertSqlSafe, Executor, Sqlite, SqlitePool, query, query_scalar};

use crate::StoreError;

/// The retention floor and counts of prunable and protected operations below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneReport {
    pub floor: i64,
    pub removed: i64,
    pub retained: i64,
}

/// Finds the lowest acknowledgement among nonblocked contacts eligible for
/// general sync or holding a replica grant.
pub async fn retention_floor(pool: &SqlitePool) -> Result<Option<i64>, StoreError> {
    retention_floor_on(pool).await
}

async fn retention_floor_on<'e>(
    db: impl Executor<'e, Database = Sqlite>,
) -> Result<Option<i64>, StoreError> {
    query_scalar(
        "SELECT MIN(c.peer_acked_seq)
           FROM organ_contact c
          WHERE c.trust != 'blocked'
            AND (c.sync_out = 1
                 OR EXISTS (SELECT 1 FROM replica_grant g
                             WHERE g.contact_organ = c.record_uid))",
    )
    .fetch_one(db)
    .await
}

/// Reports prunable rows under the retention floor. Executes the deletion
/// when dry-run is false.
///
/// # Errors
/// Propagates database errors from checking acknowledgements, counting, or deleting.
pub async fn prune(pool: &SqlitePool, dry_run: bool) -> Result<PruneReport, StoreError> {
    Ok(prune_range(pool, dry_run, 0, false).await?.0)
}

/// Advances background retention by at most 256 existing operations per call.
/// At the end of the current floor the next pass revisits older protected rows.
pub async fn prune_batch(pool: &SqlitePool, after: i64) -> Result<(PruneReport, i64), StoreError> {
    prune_range(pool, false, after, true).await
}

async fn prune_range(
    pool: &SqlitePool,
    dry_run: bool,
    after: i64,
    bounded: bool,
) -> Result<(PruneReport, i64), StoreError> {
    let mut tx = if dry_run {
        pool.begin().await?
    } else {
        pool.begin_with("BEGIN IMMEDIATE").await?
    };
    let floor = retention_floor_on(&mut *tx).await?.unwrap_or(0);
    let through = if bounded {
        query_scalar::<_, i64>(
            "SELECT seq FROM sync_op WHERE seq > ? AND seq <= ? ORDER BY seq LIMIT 1 OFFSET 255",
        )
        .bind(after)
        .bind(floor)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(floor)
    } else {
        floor
    };
    if through <= after {
        tx.commit().await?;
        return Ok((
            PruneReport {
                floor,
                removed: 0,
                retained: 0,
            },
            0,
        ));
    }

    const PRUNABLE: &str = "seq > ? AND seq <= ?
           AND NOT (tbl = 'record' AND field = 'property:quantity')
           AND tbl != 'record_assertion'
           AND seq NOT IN (SELECT seq FROM sync_outbox)
           AND ((sync_op.kind != 'crdt'
                 AND EXISTS (SELECT 1 FROM sync_op n
                         WHERE n.tbl = sync_op.tbl
                           AND n.uid = sync_op.uid
                           AND n.field = sync_op.field
                           AND n.kind = sync_op.kind
                           AND n.replica_root IS sync_op.replica_root
                           AND n.seq > sync_op.seq))
                OR (sync_op.kind = 'crdt'
                    AND EXISTS (SELECT 1 FROM sync_op s
                                 WHERE s.kind = 'snapshot'
                                   AND s.tbl = sync_op.tbl
                                   AND s.uid = sync_op.uid
                                   AND s.replica_root IS sync_op.replica_root
                                   AND s.seq > sync_op.seq)))";

    let rows: i64 = query_scalar("SELECT count(*) FROM sync_op WHERE seq > ? AND seq <= ?")
        .bind(after)
        .bind(through)
        .fetch_one(&mut *tx)
        .await?;
    let removed = if dry_run {
        query_scalar(AssertSqlSafe(format!(
            "SELECT count(*) FROM sync_op WHERE {PRUNABLE}"
        )))
        .bind(after)
        .bind(through)
        .fetch_one(&mut *tx)
        .await?
    } else {
        query(AssertSqlSafe(format!(
            "DELETE FROM sync_op WHERE {PRUNABLE}"
        )))
        .bind(after)
        .bind(through)
        .execute(&mut *tx)
        .await?
        .rows_affected() as i64
    };
    tx.commit().await?;
    Ok((
        PruneReport {
            floor,
            removed,
            retained: rows - removed,
        },
        if through < floor { through } else { 0 },
    ))
}
