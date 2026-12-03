use nucleus::social::CONVERSATION_VECTOR_PREFIX;
use sqlx::{
    AssertSqlSafe, QueryBuilder, Row, Sqlite, SqliteConnection, SqlitePool, query, query_as,
    query_scalar,
};

use super::{OpRow, VectorEntry};
use crate::{StoreError, transfer_replication::VECTOR_PREFIX};

/// Builds an Organ vector for general-feed operations. For the local Organ it
/// also includes retained conversation and Transfer streams.
///
/// # Errors
/// Propagates database errors and rejects oversized conversation vectors.
pub async fn version_vector_for_organ(
    pool: &SqlitePool,
    organ_uid: &str,
) -> Result<Vec<VectorEntry>, StoreError> {
    let mut vector =
        stream_heads(&mut *pool.acquire().await?, BatchScope::Organ, organ_uid).await?;
    let ours: bool =
        query_scalar("SELECT EXISTS(SELECT 1 FROM record WHERE slug = 'local-organ' AND uid = ?)")
            .bind(organ_uid)
            .fetch_one(pool)
            .await?;
    if ours {
        let roots = query("SELECT s.replica_root,s.actor_cell,MAX(s.hlc) AS max_hlc FROM sync_op s JOIN record r ON r.uid=s.replica_root WHERE s.organ_uid=? AND r.kind IN ('conversation','message_draft') GROUP BY s.replica_root,s.actor_cell ORDER BY s.replica_root,s.actor_cell LIMIT 4097")
            .bind(organ_uid).fetch_all(pool).await?;
        if roots.len() + vector.len() > 4096 {
            return Err(StoreError::Protocol(
                "The retained own-conversation vector exceeds this device's 4096-entry sync limit"
                    .into(),
            ));
        }
        vector.extend(roots.into_iter().map(|row| VectorEntry {
            actor_cell: format!(
                "{}{}/{}",
                CONVERSATION_VECTOR_PREFIX,
                row.get::<&str, _>("replica_root"),
                row.get::<&str, _>("actor_cell")
            ),
            max_hlc: row.get("max_hlc"),
        }));
        let rows = query("SELECT cell_uid,MAX(sequence) AS sequence FROM transfer_sync_message WHERE organ_uid = ? GROUP BY cell_uid ORDER BY cell_uid")
            .bind(organ_uid).fetch_all(pool).await?;
        vector.extend(rows.into_iter().map(|row| VectorEntry {
            actor_cell: format!("{}{}", VECTOR_PREFIX, row.get::<&str, _>("cell_uid")),
            max_hlc: row.get("sequence"),
        }));
    }
    Ok(vector)
}

/// Reads up to 200 operations after the actor's clock in a local conversation stream.
pub async fn own_conversation_ops_after(
    pool: &SqlitePool,
    organ: &str,
    root: &str,
    actor: &str,
    covered: i64,
) -> Result<Vec<OpRow>, StoreError> {
    query_as(
        "SELECT * FROM sync_op
         WHERE organ_uid=? AND replica_root=? AND actor_cell=? AND hlc>?
         ORDER BY hlc,seq LIMIT 200",
    )
    .bind(organ)
    .bind(root)
    .bind(actor)
    .bind(covered)
    .fetch_all(pool)
    .await
}

fn filter_uncovered(query: &mut QueryBuilder<Sqlite>, theirs: &[VectorEntry]) {
    if theirs.is_empty() {
        return;
    }
    if theirs.len() > 64 {
        // A materialized lookup avoids SQLite's expression-depth limit for large vectors.
        let held: std::collections::BTreeMap<_, _> =
            theirs
                .iter()
                .fold(std::collections::BTreeMap::new(), |mut held, entry| {
                    held.entry(&entry.actor_cell)
                        .and_modify(|clock: &mut i64| *clock = (*clock).max(entry.max_hlc))
                        .or_insert(entry.max_hlc);
                    held
                });
        query.push(" AND NOT EXISTS (WITH held AS MATERIALIZED (SELECT key AS actor,value AS clock FROM json_each(")
            .push_bind(serde_json::to_string(&held).expect("string and integer vector"))
            .push(")) SELECT 1 FROM held WHERE actor=sync_op.actor_cell AND clock>=sync_op.hlc)");
        return;
    }
    query.push(" AND NOT (");
    let mut clauses = query.separated(" OR ");
    for entry in theirs {
        clauses
            .push("(actor_cell = ")
            .push_bind_unseparated(&entry.actor_cell)
            .push_unseparated(" AND hlc <= ")
            .push_bind_unseparated(entry.max_hlc)
            .push_unseparated(")");
    }
    clauses.push_unseparated(")");
}

#[derive(Clone, Copy)]
enum BatchScope {
    Organ,
    Siblings,
    Root,
}

/// Skip straight to the next actor and the end of that actor's clock range.
/// An ordinary GROUP BY reads every old entry, even for two fully caught-up devices.
async fn stream_heads(
    db: &mut SqliteConnection,
    scope: BatchScope,
    identity: &str,
) -> Result<Vec<VectorEntry>, StoreError> {
    let filter = match scope {
        BatchScope::Organ | BatchScope::Siblings => "organ_uid=?1 AND replica_root IS NULL",
        BatchScope::Root => "replica_root=?1",
    };
    let sql = format!(
        "WITH RECURSIVE actors(actor) AS (
         SELECT MIN(actor_cell) FROM sync_op WHERE {filter}
         UNION ALL SELECT (SELECT MIN(actor_cell) FROM sync_op
             WHERE {filter} AND actor_cell > actors.actor) FROM actors WHERE actor IS NOT NULL
     ) SELECT actor AS actor_cell, (SELECT MAX(hlc) FROM sync_op
         WHERE {filter} AND actor_cell=actors.actor) AS max_hlc
       FROM actors WHERE actor IS NOT NULL ORDER BY actor"
    );
    query_as(AssertSqlSafe(sql))
        .bind(identity)
        .fetch_all(db)
        .await
}

async fn is_covered(
    db: &mut SqliteConnection,
    scope: BatchScope,
    identity: &str,
    theirs: &[VectorEntry],
) -> Result<bool, StoreError> {
    if theirs.is_empty() {
        return Ok(false);
    }
    let mut held = std::collections::HashMap::<&str, i64>::new();
    for entry in theirs {
        held.entry(&entry.actor_cell)
            .and_modify(|clock| *clock = (*clock).max(entry.max_hlc))
            .or_insert(entry.max_hlc);
    }
    Ok(stream_heads(db, scope, identity)
        .await?
        .iter()
        .all(|entry| {
            held.get(entry.actor_cell.as_str())
                .is_some_and(|clock| *clock >= entry.max_hlc)
        }))
}

async fn batch_missing(
    pool: &SqlitePool,
    scope: BatchScope,
    identity: &str,
    theirs: &[VectorEntry],
    limit: i64,
) -> Result<Vec<OpRow>, StoreError> {
    let mut tx = pool.begin().await?;
    if is_covered(&mut tx, scope, identity, theirs).await? {
        tx.commit().await?;
        return Ok(Vec::new());
    }
    let mut query = QueryBuilder::new("SELECT * FROM sync_op WHERE ");
    match scope {
        BatchScope::Organ | BatchScope::Siblings => {
            query
                .push("organ_uid = ")
                .push_bind(identity)
                .push(" AND replica_root IS NULL");
        }
        BatchScope::Root => {
            query.push("replica_root = ").push_bind(identity);
        }
    }
    if matches!(scope, BatchScope::Siblings) {
        query.push(" AND NOT (kind = 'fact' AND EXISTS (
            SELECT 1 FROM fact f JOIN transfer_sync_journal j ON j.commit_sequence = f.commit_sequence
             WHERE f.uid = sync_op.uid AND j.cell_uid = sync_op.actor_cell
               AND j.organ_uid = sync_op.organ_uid))");
    }
    filter_uncovered(&mut query, theirs);
    let rows = query
        .push(" ORDER BY seq LIMIT ")
        .push_bind(limit.max(0))
        .build_query_as()
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rows)
}

/// Counts missing general-feed operations without loading operation payloads.
pub async fn count_missing_from_vector(
    pool: &SqlitePool,
    organ: &str,
    theirs: &[VectorEntry],
) -> Result<i64, StoreError> {
    let mut tx = pool.begin().await?;
    let count = if is_covered(&mut tx, BatchScope::Organ, organ, theirs).await? {
        0
    } else {
        let mut query = QueryBuilder::new(
            "SELECT count(*) FROM sync_op WHERE replica_root IS NULL AND organ_uid=",
        );
        query.push_bind(organ);
        filter_uncovered(&mut query, theirs);
        query.build_query_scalar().fetch_one(&mut *tx).await?
    };
    tx.commit().await?;
    Ok(count)
}

/// Reads general-feed operations beyond the peer's vector, in sequence order.
pub async fn ops_missing_from_vector(
    pool: &SqlitePool,
    organ_uid: &str,
    theirs: &[VectorEntry],
    limit: i64,
) -> Result<Vec<OpRow>, StoreError> {
    batch_missing(pool, BatchScope::Organ, organ_uid, theirs, limit).await
}

/// Reads missing general-feed operations, excluding Facts sent by the Transfer journal.
pub async fn sibling_ops_missing_from_vector(
    pool: &SqlitePool,
    organ_uid: &str,
    theirs: &[VectorEntry],
    limit: i64,
) -> Result<Vec<OpRow>, StoreError> {
    batch_missing(pool, BatchScope::Siblings, organ_uid, theirs, limit).await
}

/// Reads missing operations in one replica root, in sequence order.
pub async fn ops_missing_from_vector_in_root(
    pool: &SqlitePool,
    root: &str,
    theirs: &[VectorEntry],
    limit: i64,
) -> Result<Vec<OpRow>, StoreError> {
    batch_missing(pool, BatchScope::Root, root, theirs, limit).await
}

/// Builds a vector of maximum clocks for one replica root.
pub async fn version_vector_for_root(
    pool: &SqlitePool,
    root: &str,
) -> Result<Vec<VectorEntry>, StoreError> {
    stream_heads(&mut *pool.acquire().await?, BatchScope::Root, root).await
}

/// Finds the last sequence before the first general-feed operation the peer lacks.
pub async fn seq_covered_by_vector(
    pool: &SqlitePool,
    organ_uid: &str,
    theirs: &[VectorEntry],
) -> Result<i64, StoreError> {
    let mut tx = pool.begin().await?;
    let covered = is_covered(&mut tx, BatchScope::Organ, organ_uid, theirs).await?;
    let first_missing = if covered {
        None
    } else {
        let mut query = QueryBuilder::new("SELECT MIN(seq) FROM sync_op WHERE organ_uid = ");
        query.push_bind(organ_uid).push(" AND replica_root IS NULL");
        filter_uncovered(&mut query, theirs);
        query
            .build_query_scalar::<Option<i64>>()
            .fetch_one(&mut *tx)
            .await?
    };
    let sequence = match first_missing {
        Some(seq) => seq - 1,
        None => query_scalar::<_, Option<i64>>(
            "SELECT MAX(seq) FROM sync_op WHERE organ_uid = ? AND replica_root IS NULL",
        )
        .bind(organ_uid)
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(0),
    };
    tx.commit().await?;
    Ok(sequence)
}
