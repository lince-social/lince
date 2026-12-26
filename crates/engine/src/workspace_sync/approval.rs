use super::*;
use store::sqlx::{query, query_as};

const TTL_MS: i64 = 300_000;

fn changed() -> EngineError {
    EngineError::Conflict {
        code: "workspace_review_changed",
        message: "The host needs a fresh preview of this change and its Record effects.".into(),
    }
}

async fn rights(
    tx: &mut Transaction<'_, Sqlite>,
    actor: Option<&str>,
) -> Result<String, EngineError> {
    let Some(actor) = actor else {
        return Ok(String::new());
    };
    let actor_revision: (i64, i64) = query_as(
        "SELECT COALESCE((SELECT revision FROM person_access WHERE person_uid=?),0),
                COALESCE((SELECT generation FROM person_auth_generation WHERE person_uid=?),0)",
    )
    .bind(actor)
    .bind(actor)
    .fetch_one(&mut **tx)
    .await?;
    let mut roles = Vec::new();
    for id in store::person_roles::ids_on(tx, actor).await? {
        let role: (i64, i64, i64) = query_as(
            "SELECT r.role_id,r.revision,COALESCE(p.revision,0) FROM role_permission_revision r
             LEFT JOIN role_policy p ON p.role_id=r.role_id WHERE r.role_id=?",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(changed)?;
        roles.push(role);
    }
    Ok(nucleus::json::sha256_hex(&(actor, actor_revision, roles))?)
}

pub(super) async fn authority(
    tx: &mut Transaction<'_, Sqlite>,
    actor: Option<&str>,
    author: Option<&str>,
) -> Result<String, EngineError> {
    let current = rights(tx, actor).await?;
    let original = if actor == author {
        current.clone()
    } else {
        rights(tx, author).await?
    };
    let login = crate::login::capture_workspace_origin(actor)?;
    Ok(nucleus::json::sha256_hex(&(
        actor, current, author, original, login,
    ))?)
}

pub(super) async fn audience(
    tx: &mut Transaction<'_, Sqlite>,
    actor: Option<&str>,
    workspace: &str,
) -> Result<Option<String>, EngineError> {
    static INSTANCE: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| nucleus::new_uid("audience"));
    if actor.is_none() {
        return Ok(None);
    }
    let current = rights(tx, actor).await?;
    Ok(Some(nucleus::json::sha256_hex(&(
        &*INSTANCE, workspace, current,
    ))?))
}

pub(super) struct Review {
    pub condition: Option<String>,
    pub record_scope: Option<String>,
}

pub(super) async fn condition(
    tx: &mut Transaction<'_, Sqlite>,
    hosted: &Hosted,
    reviewed_revision: i64,
    proposed: &Hosted,
    change: &Change,
    author: Option<&str>,
) -> Result<Review, EngineError> {
    let crossings = effects::crossings(hosted, proposed, change)?;
    let references = history::references(hosted, change, &crossings);
    let record_scope = references.as_ref().map(serde_json::to_string).transpose()?;
    let mut records = crossings.keys().cloned().collect::<BTreeSet<_>>();
    let resolved = adapters::resolve(&hosted.layout, change)?;
    match &resolved {
        Change::CreateRecord { draft, .. } => {
            records.insert(draft.uid.clone());
        }
        Change::ChangeRecord { record, .. }
        | Change::EditRecord { record, .. }
        | Change::RestoreRecord { record, .. }
        | Change::DeleteRecord { record } => {
            records.insert(record.clone());
        }
        _ => (),
    }
    if records.is_empty() {
        return Ok(Review {
            condition: None,
            record_scope,
        });
    }
    records.extend(references.ok_or_else(changed)?);
    let ids = serde_json::to_string(&records)?;
    let revisions: Vec<(String, Option<i64>)> = query_as(
        "SELECT j.value,rr.revision FROM json_each(?) j LEFT JOIN record_revision rr
         ON rr.record_uid=j.value ORDER BY j.value",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    if revisions.len() != records.len() {
        return Err(changed());
    }
    let permissions = rights(tx, author).await?;
    let condition = nucleus::json::sha256_hex(&(
        &hosted.uid,
        reviewed_revision,
        change,
        author,
        permissions,
        crossings,
        revisions,
    ))?;
    Ok(Review {
        condition: Some(condition),
        record_scope,
    })
}

pub(super) async fn issue(
    tx: &mut Transaction<'_, Sqlite>,
    hosted: &Hosted,
    change: &Change,
    actor: Option<&str>,
    author: Option<&str>,
    proposal: Option<(&str, Option<&str>)>,
) -> Result<Option<String>, EngineError> {
    let mut proposed = hosted.clone();
    apply(&mut proposed, change)?;
    let expected = condition(tx, hosted, hosted.revision, &proposed, change, author)
        .await?
        .condition;
    if let Some((_, original)) = proposal
        && original != expected.as_deref()
    {
        return Err(changed());
    }
    let Some(expected) = expected else {
        return Ok(None);
    };
    let request_id = nucleus::new_uid("request");
    let now = nucleus::execution::now().timestamp_millis();
    let authority = authority(tx, actor, author).await?;
    let confirmation =
        nucleus::json::sha256_hex(&(&request_id, proposal.map(|(id, _)| id), expected, authority))?;
    query("DELETE FROM workspace_preview WHERE expires_ms<=?")
        .bind(now)
        .execute(&mut **tx)
        .await?;
    query("DELETE FROM workspace_preview WHERE request_id IN
           (SELECT request_id FROM workspace_preview WHERE actor_uid=? ORDER BY expires_ms DESC,request_id DESC LIMIT -1 OFFSET 63)")
        .bind(actor.unwrap_or_default()).execute(&mut **tx).await?;
    query("DELETE FROM workspace_preview WHERE request_id IN
           (SELECT request_id FROM workspace_preview ORDER BY expires_ms DESC,request_id DESC LIMIT -1 OFFSET 4095)")
        .execute(&mut **tx).await?;
    query("INSERT INTO workspace_preview(request_id,workspace_uid,actor_uid,confirmation,expires_ms) VALUES(?,?,?,?,?)")
        .bind(&request_id).bind(&hosted.uid).bind(actor.unwrap_or_default()).bind(confirmation).bind(now.saturating_add(TTL_MS))
        .execute(&mut **tx).await?;
    Ok(Some(request_id))
}

pub(super) async fn confirm(
    tx: &mut Transaction<'_, Sqlite>,
    hosted: &Hosted,
    actor: Option<&str>,
    author: Option<&str>,
    request_id: &str,
    proposal: Option<(&str, Option<&str>)>,
    expected: Option<&str>,
) -> Result<Option<String>, EngineError> {
    if let Some((_, original)) = proposal
        && original != expected
    {
        return Err(changed());
    }
    let row: Option<(String,String,String,i64)> = query_as(
        "SELECT workspace_uid,actor_uid,confirmation,expires_ms FROM workspace_preview WHERE request_id=?"
    ).bind(request_id).fetch_optional(&mut **tx).await?;
    if expected.is_none() && row.is_none() {
        return Ok(None);
    }
    let (workspace, person, confirmation, expiry) = row.ok_or_else(changed)?;
    if workspace != hosted.uid
        || person != actor.unwrap_or_default()
        || expiry <= nucleus::execution::now().timestamp_millis()
    {
        return Err(changed());
    }
    let authority = authority(tx, actor, author).await?;
    let proof = nucleus::json::sha256_hex(&(
        request_id,
        proposal.map(|(id, _)| id),
        expected.ok_or_else(changed)?,
        &authority,
    ))?;
    if proof != confirmation {
        return Err(changed());
    }
    query("DELETE FROM workspace_preview WHERE request_id=?")
        .bind(request_id)
        .execute(&mut **tx)
        .await?;
    Ok(Some(authority))
}

pub(super) async fn replay(
    engine: &Engine,
    tx: &mut Transaction<'_, Sqlite>,
    hosted: &Hosted,
    actor: Option<&str>,
    result: &Value,
    stamp: &str,
) -> Result<(), EngineError> {
    let id = result["proposal"].as_str().ok_or_else(changed)?;
    let (author, login): (String, Option<String>) = query_as(
        "SELECT actor_uid,author_admission FROM workspace_change WHERE workspace_uid=? AND uid=?",
    )
    .bind(&hosted.uid)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(changed)?;
    crate::login::require_workspace_origin_on(tx, &author, login.as_deref()).await?;
    let original = (!author.is_empty()).then_some(author.as_str());
    engine.workspace_admission_on(tx, original, hosted).await?;
    engine
        .workspace_permission_on(tx, original, hosted, "workspace:update")
        .await?;
    if authority(tx, actor, original).await? != stamp {
        return Err(changed());
    }
    Ok(())
}
