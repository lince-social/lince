//! Recovery for powered-off module exchanges. Populate a fresh schema with
//! the document/history tables only. No raw page from the source, including
//! a free page or an old WAL frame, ever goes to the exchange medium.
use crate::{Store, StoreError};
use serde::{Deserialize, Serialize};
use sqlx::{
    AssertSqlSafe, Connection, SqliteConnection, SqlitePool, query, query_as, query_scalar,
    sqlite::SqliteConnectOptions,
};
use std::{fs, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub commit: i64,
    pub records: i64,
    pub change_seq: i64,
    pub versions: i64,
    pub facts: i64,
    pub fact_position: i64,
    pub samples: i64,
    pub drafts: i64,
}

const TABLES: &[&str] = &[
    "commit_sequence",
    "lingua",
    "lingua_concept",
    "concept",
    "concept_source",
    "concept_parent",
    "concept_equivalence",
    "concept_term",
    "concept_term_history",
    "concept_conversion",
    "concept_definition_version",
    "concept_conversion_version",
    "place",
    "record",
    "record_doc",
    "record_assertion",
    "record_revision",
    "record_content_version",
    "record_change",
    "record_property",
    "record_change_receipt",
    "record_edit_draft",
    "record_edit_checkpoint",
    "record_edit_update",
    "record_edit_request",
    "record_location_choice",
    "description_assets",
    "workspace_draft",
    "retention_policy",
    "fact_origin",
    "fact_concept_event",
    "fact_concept",
    "entry",
    "entry_revision",
    "karma_signal_sample",
];
fn invalid(why: impl ToString) -> StoreError {
    StoreError::Protocol(why.to_string())
}
async fn revision(pool: &SqlitePool) -> Result<Cut, StoreError> {
    let (commit, records, change_seq, versions, facts, fact_position, samples, drafts): (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
    ) = query_as(
        "SELECT value, (SELECT count(*) FROM record),
        max((SELECT coalesce(max(seq),0) FROM record_change),
            coalesce((SELECT seq FROM sqlite_sequence WHERE name='record_change'),0)),
        (SELECT count(*) FROM record_content_version), (SELECT count(*) FROM fact),
        (SELECT coalesce(max(rowid),0) FROM fact),
        (SELECT count(*) FROM karma_signal_sample), (SELECT count(*) FROM record_edit_draft)
        FROM commit_sequence WHERE id=1",
    )
    .fetch_one(pool)
    .await?;
    Ok(Cut {
        commit,
        records,
        change_seq,
        versions,
        facts,
        fact_position,
        samples,
        drafts,
    })
}
pub async fn inspect(path: &Path, sanitized: bool) -> Result<Cut, StoreError> {
    let store = Store::open_readonly(path).await?;
    let result=async {
        let pool=&store.pool;
        let checks:Vec<String>=query_scalar("PRAGMA integrity_check").fetch_all(pool).await?;
        if checks.len()!=1||checks[0]!="ok"||query("PRAGMA foreign_key_check").fetch_optional(pool).await?.is_some(){
            return Err(invalid("Incomplete SQLite recovery or missing history dependency"));
        }
        if sanitized {
            let unsafe_rows:bool=query_scalar("SELECT EXISTS(SELECT 1 FROM person_credential)
                OR EXISTS(SELECT 1 FROM person_access) OR EXISTS(SELECT 1 FROM role_permission)
                OR EXISTS(SELECT 1 FROM local_capability) OR EXISTS(SELECT 1 FROM karma_grant)
                OR EXISTS(SELECT 1 FROM signal_endpoint_token) OR EXISTS(SELECT 1 FROM signal_endpoint)
                OR EXISTS(SELECT 1 FROM effect_queue) OR EXISTS(SELECT 1 FROM karma_intent)
                OR EXISTS(SELECT 1 FROM karma_command_invocation WHERE status!='completed')
                OR EXISTS(SELECT 1 FROM replica_grant)
                OR EXISTS(SELECT 1 FROM signal_stream WHERE source_url!='')").fetch_one(pool).await?;
            if unsafe_rows{return Err(invalid("Recovery contains active access or pending work"));}
        }
        revision(pool).await
    }.await;
    store.pool.close().await;
    result
}

async fn copy_tables(source: &Path, dst: &Path) -> Result<(), StoreError> {
    let mut conn = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(dst)
            .foreign_keys(false),
    )
    .await?;
    // Only migrations of this binary supplied the target triggers. Recreate
    // those *local* triggers after loading, so a copy of a revision neither
    // enqueues a command nor manufactures a second history entry.
    let triggers: Vec<(String, String)> =
        query_as("SELECT name,sql FROM main.sqlite_schema WHERE type='trigger' ORDER BY rowid")
            .fetch_all(&mut conn)
            .await?;
    query("ATTACH DATABASE ? AS saved")
        .bind(
            source
                .to_str()
                .ok_or_else(|| invalid("Non-UTF8 Cell directory"))?,
        )
        .execute(&mut conn)
        .await?;
    let mut tx = conn.begin().await?;
    for (name, _) in &triggers {
        let name = name.replace('"', "\"\"");
        query(AssertSqlSafe(format!("DROP TRIGGER main.\"{name}\"")))
            .execute(&mut *tx)
            .await?;
    }
    for table in TABLES {
        query(AssertSqlSafe(format!("DELETE FROM main.\"{table}\"")))
            .execute(&mut *tx)
            .await?;
        query(AssertSqlSafe(format!(
            "INSERT INTO main.\"{table}\" SELECT * FROM saved.\"{table}\""
        )))
        .execute(&mut *tx)
        .await?;
    }
    // Readers use the local row position to resume a ledger and order
    // simultaneous Signal samples. Retention may have left holes.
    query("DELETE FROM main.fact").execute(&mut *tx).await?;
    query("INSERT INTO main.fact(rowid, uid, record_uid, delta_mantissa, delta_scale,
               at, actor_uid, cause_kind, cause_uid, payload, prev_hash, hash, signature, commit_sequence)
           SELECT rowid, uid, record_uid, delta_mantissa, delta_scale,
               at, actor_uid, cause_kind, cause_uid, payload, prev_hash, hash, signature, commit_sequence
           FROM saved.fact ORDER BY rowid").execute(&mut *tx).await?;
    // Keep the high-water mark even when all change rows were compacted.
    query("DELETE FROM main.sqlite_sequence WHERE name='record_change'")
        .execute(&mut *tx)
        .await?;
    query(
        "INSERT INTO main.sqlite_sequence(name,seq)
           SELECT name,seq FROM saved.sqlite_sequence WHERE name='record_change'",
    )
    .execute(&mut *tx)
    .await?;
    query("INSERT INTO main.record_extension SELECT * FROM saved.record_extension WHERE namespace='work'")
        .execute(&mut *tx).await?;
    // Samples carry a foreign key to a completed invocation. Keep only the
    // measurement receipt, never its arguments, command, output or context.
    query("INSERT INTO main.karma_command_invocation(uid,configuration,numeric,status,value,created_at,finished_at)
        SELECT uid,'{}',numeric,'completed',value,created_at,finished_at FROM saved.karma_command_invocation
        WHERE status='completed' AND uid IN (SELECT invocation_uid FROM main.karma_signal_sample)")
        .execute(&mut *tx).await?;
    query(
        "INSERT INTO main.signal_stream(signal_uid,value_type,source_url,revision)
        SELECT signal_uid,value_type,'',revision FROM saved.signal_stream",
    )
    .execute(&mut *tx)
    .await?;
    query("UPDATE main.record SET file_origin=NULL WHERE file_origin IS NOT NULL")
        .execute(&mut *tx)
        .await?;
    for (_, sql) in triggers {
        query(AssertSqlSafe(sql)).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    query("DETACH DATABASE saved").execute(&mut conn).await?;
    query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut conn)
        .await?;
    conn.close().await
}
pub async fn capture(exchange: &crate::writer::Exchange, dst: &Path) -> Result<Cut, StoreError> {
    let source = exchange.source().join("lince.db");
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let path = source.with_file_name(format!("lince.db{suffix}"));
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => (),
            Err(e) if !suffix.is_empty() && e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(invalid("The source database must be local and present")),
        }
    }
    let expected = inspect(&source, false).await?;
    let path = dst
        .to_str()
        .ok_or_else(|| invalid("Non-UTF8 recovery directory"))?;
    if path.contains(['?', '#', '%'])
        || dst.file_name().and_then(|n| n.to_str()) != Some("records.sqlite")
    {
        return Err(invalid("Unsafe recovery database path"));
    }
    fs::File::create_new(dst)?.sync_all()?;
    let fresh = Store::open_durable(&format!("sqlite://{path}")).await?;
    fresh.shutdown().await;
    copy_tables(&source, dst).await?;
    if inspect(dst, true).await? != expected || inspect(&source, false).await? != expected {
        return Err(invalid("The backend changed during the transfer"));
    }
    fs::File::open(dst)?.sync_all()?;
    Ok(expected)
}

/// Collapse the rehearsal's private WAL before copying the main database.
/// The source and destination databases are never opened by this operation.
pub async fn seal_replay(path: &Path) -> Result<(), StoreError> {
    if path.file_name() != Some(std::ffi::OsStr::new("records.sqlite")) {
        return Err(invalid("Expected a private rehearsal"));
    }
    let mut conn =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path)).await?;
    let (busy, _, _): (i64, i64, i64) = query_as("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&mut conn)
        .await?;
    if busy != 0 {
        return Err(invalid("Private recovery has outstanding writes"));
    }
    let mode: String = query_scalar("PRAGMA journal_mode=DELETE")
        .fetch_one(&mut conn)
        .await?;
    if mode != "delete" {
        return Err(invalid("Unable to make restored database self-contained"));
    }
    conn.close().await?;
    fs::File::open(path)?.sync_all()?;
    Ok(())
}
