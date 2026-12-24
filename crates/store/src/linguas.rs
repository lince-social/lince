use std::collections::HashMap;

use nucleus::{execution::now, new_uid};
use serde_json::to_string;
use sqlx::{Row, SqlitePool, query, query_as, query_scalar, sqlite::SqliteRow};

use crate::{StoreError, vocabulary::term_text, write_tx};

pub const LOCAL_UID: &str = "g_local";

pub async fn ensure_local(pool: &SqlitePool) -> Result<String, StoreError> {
    query(
        "INSERT INTO lingua (uid, name, visibility, created_at)
         VALUES (?, 'Local', 'private', ?)
         ON CONFLICT(uid) DO NOTHING",
    )
    .bind(LOCAL_UID)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(LOCAL_UID.to_owned())
}

pub async fn resolve(pool: &SqlitePool, token: &str) -> Result<Option<String>, StoreError> {
    query_scalar("SELECT uid FROM lingua WHERE uid = ?1 OR name = ?1 LIMIT 1")
        .bind(token)
        .fetch_optional(pool)
        .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinguaRow {
    pub uid: String,
    pub name: String,
    pub owner_organ: Option<String>,
    pub visibility: String,
    pub created_at: String,
    pub revision: i64,
}

fn read(row: &SqliteRow) -> Result<LinguaRow, StoreError> {
    Ok(LinguaRow {
        uid: row.try_get("uid")?,
        name: row.try_get("name")?,
        owner_organ: row.try_get("owner_organ")?,
        visibility: row.try_get("visibility")?,
        created_at: row.try_get("created_at")?,
        revision: row.try_get("revision")?,
    })
}

pub async fn create(
    pool: &SqlitePool,
    name: &str,
    owner_organ: Option<&str>,
    visibility: &str,
) -> Result<String, StoreError> {
    if !matches!(visibility, "private" | "shared" | "public") {
        return Err(StoreError::Protocol(format!(
            "invalid Lingua visibility `{visibility}`"
        )));
    }
    let name = term_text(name)?;
    let uid = new_uid("g");
    query(
        "INSERT INTO lingua (uid, name, owner_organ, visibility, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&uid)
    .bind(name)
    .bind(owner_organ)
    .bind(visibility)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await?;
    if let Some(organ) = owner_organ {
        query(
            "INSERT INTO organ_vocabulary (organ_uid, vocabulary_uid, adopted_at)
             SELECT uid, ?, ? FROM record WHERE uid = ? AND kind = 'organ'
             ON CONFLICT DO NOTHING",
        )
        .bind(&uid)
        .bind(now().to_rfc3339())
        .bind(organ)
        .execute(pool)
        .await?;
    }
    Ok(uid)
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<LinguaRow>, StoreError> {
    query(
        "SELECT uid, name, owner_organ, visibility, created_at, revision
           FROM lingua ORDER BY name, uid",
    )
    .try_map(|row| read(&row))
    .fetch_all(pool)
    .await
}

pub async fn get(pool: &SqlitePool, uid: &str) -> Result<Option<LinguaRow>, StoreError> {
    query(
        "SELECT uid, name, owner_organ, visibility, created_at, revision FROM lingua WHERE uid = ?",
    )
    .bind(uid)
    .try_map(|row| read(&row))
    .fetch_optional(pool)
    .await
}

pub async fn rename(pool: &SqlitePool, uid: &str, name: &str) -> Result<bool, StoreError> {
    Ok(query("UPDATE lingua SET name = ? WHERE uid = ?")
        .bind(name)
        .bind(uid)
        .execute(pool)
        .await?
        .rows_affected()
        > 0)
}

pub async fn delete(pool: &SqlitePool, uid: &str) -> Result<bool, StoreError> {
    let mut transaction = write_tx(pool).await?;
    query("DELETE FROM lingua_concept WHERE lingua_uid = ?")
        .bind(uid)
        .execute(&mut *transaction)
        .await?;
    let deleted = query("DELETE FROM lingua WHERE uid = ?")
        .bind(uid)
        .execute(&mut *transaction)
        .await?
        .rows_affected()
        > 0;
    transaction.commit().await?;
    Ok(deleted)
}

pub async fn adopt(
    pool: &SqlitePool,
    lingua_uid: &str,
    concept_uid: &str,
) -> Result<(), StoreError> {
    query(
        "INSERT INTO lingua_concept (lingua_uid, concept_uid, adopted_at)
         VALUES (?, ?, ?) ON CONFLICT(lingua_uid, concept_uid) DO NOTHING",
    )
    .bind(lingua_uid)
    .bind(concept_uid)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_concept(
    pool: &SqlitePool,
    lingua_uid: &str,
    concept_uid: &str,
) -> Result<bool, StoreError> {
    Ok(
        query("DELETE FROM lingua_concept WHERE lingua_uid = ? AND concept_uid = ?")
            .bind(lingua_uid)
            .bind(concept_uid)
            .execute(pool)
            .await?
            .rows_affected()
            > 0,
    )
}

pub async fn concept_uids(pool: &SqlitePool, lingua_uid: &str) -> Result<Vec<String>, StoreError> {
    query_scalar("SELECT concept_uid FROM lingua_concept WHERE lingua_uid = ? ORDER BY adopted_at, concept_uid")
        .bind(lingua_uid)
        .fetch_all(pool)
        .await
}

pub async fn concepts_for_linguas(
    pool: &SqlitePool,
    linguas: &[&str],
) -> Result<HashMap<String, Vec<String>>, StoreError> {
    memberships(
        pool,
        linguas,
        "SELECT lingua_uid, concept_uid FROM lingua_concept
         WHERE lingua_uid IN (SELECT value FROM json_each(?)) ORDER BY adopted_at, concept_uid",
    )
    .await
}

pub async fn lingua_uids_for_concept(
    pool: &SqlitePool,
    concept_uid: &str,
) -> Result<Vec<String>, StoreError> {
    query_scalar("SELECT lingua_uid FROM lingua_concept WHERE concept_uid = ? ORDER BY adopted_at, lingua_uid")
        .bind(concept_uid)
        .fetch_all(pool)
        .await
}

pub async fn linguas_for_concepts(
    pool: &SqlitePool,
    concepts: &[&str],
) -> Result<HashMap<String, Vec<String>>, StoreError> {
    memberships(
        pool,
        concepts,
        "SELECT concept_uid, lingua_uid FROM lingua_concept
         WHERE concept_uid IN (SELECT value FROM json_each(?)) ORDER BY adopted_at, lingua_uid",
    )
    .await
}

pub async fn counts(pool: &SqlitePool) -> Result<HashMap<String, (i64, i64)>, StoreError> {
    let mut counts = HashMap::<String, (i64, i64)>::new();
    for (uid, concepts) in query_as::<_, (String, i64)>(
        "SELECT lingua_uid, COUNT(*) FROM lingua_concept GROUP BY lingua_uid",
    )
    .fetch_all(pool)
    .await?
    {
        counts.entry(uid).or_default().0 = concepts;
    }
    for (uid, organs) in query_as::<_, (String, i64)>(
        "SELECT vocabulary_uid, COUNT(*) FROM organ_vocabulary GROUP BY vocabulary_uid",
    )
    .fetch_all(pool)
    .await?
    {
        counts.entry(uid).or_default().1 = organs;
    }
    Ok(counts)
}

async fn memberships(
    pool: &SqlitePool,
    selected: &[&str],
    sql: &'static str,
) -> Result<HashMap<String, Vec<String>>, StoreError> {
    let mut memberships = HashMap::<String, Vec<String>>::new();
    if selected.is_empty() {
        return Ok(memberships);
    }
    let ids = to_string(selected).map_err(|error| StoreError::Protocol(error.to_string()))?;
    for (source, target) in query_as(sql).bind(ids).fetch_all(pool).await? {
        memberships.entry(source).or_default().push(target);
    }
    Ok(memberships)
}
