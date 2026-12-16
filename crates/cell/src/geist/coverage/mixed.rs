//! A page spans an ordered list of bounded, independently authorized owner
//! projections. Owners retain responsibility for paging inside each projection.
//! No collection of sampled reads is presented as an atomic snapshot.
use super::*;
use serde::{Deserialize, Serialize};
use std::{sync::Mutex, time::{Duration, Instant}};

#[cfg(test)]
mod tests;

const PARTS: usize = 8;
const BYTES: usize = 32_768;
const MAX_HOST: usize = 128;
const MAX_CALLER: usize = 8;
const TTL: Duration = Duration::from_secs(30);
const STALE: &str = "Stale mixed page. Restart discovery with the current grants";
const UNAVAILABLE: &str = "A mixed discovery subject is unavailable";
const SMALLER: &str = "Request a smaller owner projection for this page budget";
type Stamp = [u8; 32];

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Saved {
    binding: Revision,
    #[serde(default)]
    read: Option<String>,
}

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Part {
    owner: String,
    #[serde(default)]
    query: Value,
    #[serde(default)]
    saved: Option<Saved>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Query {
    mixed: Vec<Part>,
    skew_ms: u32,
    bytes: usize,
    limit: usize,
    #[serde(default)]
    cursor: Option<String>,
}

pub(in crate::geist) fn describe() -> Value {
    json!({
        "version":1, "owner":"native", "operation":"discover",
        "schema":schemars::schema_for!(Query),
        "example":{"mixed":[{"owner":"native","query":{"family":"engine","limit":1}},
                            {"owner":"protein","query":{"source":"record","limit":2}}],
                   "skew_ms":1000,"bytes":16384,"limit":1},
        "bounds":{"parts":[2,PARTS],"skew_ms":[1,5000],"bytes":[1024,BYTES],
                  "limit":[1,PARTS],"expires_ms":TTL.as_millis() as u64},
        "selection":"Use a saved binding on geist to see read aliases and result channels. Select a saved read alias on protein to retrieve its current authorized rows.",
        "coverage":"Request order. Coverage refers to these projections only. Follow each owner's own continuation for further results.",
        "continuation":"Repeat the same request with the returned cursor. Pages are sampled, single use and expire together. Restart on changes."
    })
}

// Retain fixed-size commitments only. No caller names, queries, private rows,
// serialized snapshots, deferred work, or owner leases survive this request.
#[derive(Clone, Copy)]
struct Cursor {
    id: Stamp,
    caller: Stamp,
    grant: Stamp,
    query: Stamp,
    vector: Stamp,
    next: usize,
    expires: Instant,
}

#[derive(Default)]
pub(in crate::geist) struct Cursors(Mutex<Vec<Cursor>>);

fn stamp<T: Serialize>(value: &T) -> Result<Stamp, String> {
    nucleus::json::sha256(value).map_err(error)
}

impl Cursors {
    fn take(&self, id: &str, caller: Stamp, grant: Stamp, query: Stamp) -> Result<Cursor, String> {
        let mut slots = self.0.lock().map_err(|_| STALE)?;
        let now = Instant::now();
        slots.retain(|s| s.expires > now);
        let key = stamp(&id)?;
        let at = slots.iter().position(|s| s.id == key && s.caller == caller).ok_or(STALE)?;
        // Consume a changed grant or query as well. A revoked authorization
        // cannot be restored by replaying a continuation after regranting.
        let cursor = slots.swap_remove(at);
        if cursor.grant != grant || cursor.query != query {
            return Err(STALE.into());
        }
        Ok(cursor)
    }

    fn publish(&self, cursor: Cursor) -> Result<(), String> {
        let mut slots = self.0.lock().map_err(|_| STALE)?;
        let now = Instant::now();
        slots.retain(|s| s.expires > now);
        if cursor.expires <= now || slots.iter().any(|s| s.id == cursor.id) {
            return Err(STALE.into());
        }
        if slots.len() >= MAX_HOST || slots.iter().filter(|s| s.caller == cursor.caller).count() >= MAX_CALLER {
            return Err("Finish an open discovery or wait for its continuation to expire".into());
        }
        slots.push(cursor);
        Ok(())
    }
}

async fn grant(ctx: &Context<'_>) -> Result<Stamp, String> {
    let Some(actor) = ctx.actor else { return stamp(&"direct"); };
    let mut tx = ctx.engine.store.pool.begin().await.map_err(error)?;
    let grant = store::auth::principal_on(&mut tx, actor).await.map_err(error)?
        .filter(|p| p.permits("record:read")).ok_or(UNAVAILABLE)?;
    let access = store::auth::person_access_on(&mut tx, actor).await.map_err(error)?
        .ok_or(UNAVAILABLE)?;
    // Effective permission names alone can match again after revocation.
    // Pin every role's revision in the same transaction as the access filter.
    let roles = store::sqlx::query_as::<_, (i64, i64, Option<i64>)>(
        "WITH roles(id) AS (
            SELECT role_id FROM person_access WHERE person_uid = ? AND role_id IS NOT NULL
            UNION SELECT role_id FROM person_role WHERE person_uid = ?
        ) SELECT roles.id, permissions.revision, policy.revision FROM roles
        LEFT JOIN role_permission_revision permissions ON permissions.role_id = roles.id
        LEFT JOIN role_policy policy ON policy.role_id = roles.id ORDER BY roles.id LIMIT ?"
    ).bind(actor).bind(actor).bind(store::person_roles::MAX_ROLES as i64 + 1)
        .fetch_all(&mut *tx).await.map_err(error)?;
    if roles.is_empty() || roles.len() > store::person_roles::MAX_ROLES {
        return Err(UNAVAILABLE.into());
    }
    let login = store::sqlx::query_scalar::<_, i64>(
        "SELECT generation FROM person_auth_generation WHERE person_uid = ?",
    ).bind(actor).fetch_optional(&mut *tx).await.map_err(error)?;
    tx.commit().await.map_err(error)?;
    stamp(&(access.revision, access.read_filter, grant.role_id, grant.permissions, roles, login))
}

fn attachment(ctx: &Context<'_>, part: &Part) -> Result<Option<String>, String> {
    let name = match part.owner.as_str() {
        "native" => part.query["extension"].as_str(),
        "engine" | "protein" | "geist" | "laboratory" => None,
        other => Some(other),
    };
    name.map(|name| ctx.engine.behaviors.attachment(name)
        .map(|(instance, _)| instance).map_err(|_| UNAVAILABLE.to_owned())).transpose()
}

fn bounded_query(part: &Part) -> Result<(), String> {
    if part.owner.is_empty() || part.owner.len() > 128 || part.query.get("mixed").is_some()
        || part.saved.is_some() && !part.query.is_null()
    {
        return Err("Choose a single owner projection or a saved read".into());
    }
    if matches!(part.owner.as_str(), "engine" | "native" | "protein")
        && part.query.get("limit").is_some_and(|v| v.as_u64().is_none_or(|n| !(1..=128).contains(&n)))
    {
        return Err("Choose an owner page of at most 128 results".into());
    }
    Ok(())
}

async fn project(ctx: &Context<'_>, part: &Part) -> Result<Value, String> {
    let Some(saved) = &part.saved else {
        // Exactly the same single-owner operation as direct discovery. No
        // generic read, arbitrary action, or nested mixed invocation is added.
        return owners::discover(ctx.engine, ctx.actor, part.owner.clone(), part.query.clone()).await;
    };
    // The binding belongs to this actor's private archive. Check sharing just
    // as Inspect does before retrieving any saved query or output metadata.
    if let Some((agent, thread)) = engine::operation_origin::current_fiote() {
        ctx.permit_assistant(&agent, &thread, &Request::Inspect { binding: saved.binding.clone() })?;
    }
    let head = ctx.store.get(&saved.binding)?;
    match (part.owner.as_str(), &saved.read) {
        ("geist", None) => {
            let sources: Fields<_> = head.draft.reads.iter().map(|(name, call)|
                (name.clone(), json!({"owner":call.owner, "member":call.member}))).collect();
            let channels: Vec<_> = head.draft.actions.iter().map(|action|
                json!({"owner":action.call.owner, "member":action.call.member})).collect();
            Ok(json!({"binding":head.binding,"name":head.draft.name,"epoch":head.epoch,
                "status":head.status,"sources":sources,"channels":channels,
                "result":head.draft.result.is_some()}))
        }
        ("protein", Some(name)) => {
            let read = head.draft.reads.get(name).filter(|r| r.owner == "protein")
                .ok_or(UNAVAILABLE)?;
            if read.args.get("limit").is_some_and(|v| v.as_u64().is_none_or(|n| !(1..=128).contains(&n))) {
                return Err(SMALLER.into());
            }
            let rows = owners::read(ctx.engine, ctx.actor, read).await?;
            Ok(json!({"binding":head.binding,"epoch":head.epoch,"read":name,"rows":rows}))
        }
        _ => Err(UNAVAILABLE.into()),
    }
}

pub(in crate::geist) async fn page(ctx: &Context<'_>, args: Value) -> Result<Value, String> {
    if nucleus::json::encoded_len(&args).map_err(error)? > BYTES {
        return Err("Mixed requests must fit in 32 KiB".into());
    }
    let q: Query = serde_json::from_value(args).map_err(error)?;
    if !(2..=PARTS).contains(&q.mixed.len()) || !(1..=PARTS).contains(&q.limit)
        || !(1024..=BYTES).contains(&q.bytes) || !(1..=5000).contains(&q.skew_ms)
    {
        return Err("Check mixed query size, page limit, bytes and sample skew".into());
    }
    for part in &q.mixed { bounded_query(part)?; }
    let caller = stamp(&(&ctx.host.cell, ctx.actor, engine::operation_origin::current_fiote(),
        composition::delegated()))?;
    let query = stamp(&("mixed/request-order/v1", &q.mixed, q.bytes, q.limit, q.skew_ms))?;
    let authority = grant(ctx).await?;
    let cursors = &ctx.host.discovery;
    let prior = q.cursor.as_deref().map(|id| cursors.take(id, caller, authority, query)).transpose()?;
    let start = Instant::now();
    let expires = prior.map_or(start + TTL, |p| p.expires);
    let first = prior.map_or(0, |p| p.next);
    let window = Duration::from_millis(u64::from(q.skew_ms)).min(expires.saturating_duration_since(start));
    let pins: Vec<_> = q.mixed.iter().map(|part| attachment(ctx, part)).collect::<Result<_, _>>()?;
    let mut entries = Vec::new();
    let mut revisions = Vec::new();
    // Revalidate the entire authorized vector before releasing another page,
    // including dependencies outside its requested range. Work is capped by
    // PARTS and the explicit sampling window. Never trust old page content.
    tokio::time::timeout(window, async {
        for (i, part) in q.mixed.iter().enumerate() {
            let value = project(ctx, part).await.map_err(|_| if prior.is_some() { STALE } else { UNAVAILABLE })?;
            if nucleus::json::encoded_len(&value).map_err(error)? > BYTES { return Err(SMALLER.to_owned()); }
            revisions.push(digest(&(&part.owner, &pins[i], &value))?);
            if (first..first + q.limit).contains(&i) {
                entries.push(json!({"index":i, "owner":part.owner, "projection":value}));
            }
        }
        if authority != grant(ctx).await? { return Err(STALE.to_owned()); }
        Ok::<(), String>(())
    }).await.map_err(|_| STALE)??;
    for (part, pin) in q.mixed.iter().zip(&pins) {
        if attachment(ctx, part)?.as_ref() != pin.as_ref() { return Err(STALE.into()); }
    }
    let elapsed = start.elapsed();
    let vector = stamp(&revisions)?;
    if elapsed > window || prior.is_some_and(|p| p.vector != vector) {
        return Err(STALE.into());
    }
    let id = nucleus::new_uid("page");
    let mut reply = json!({"version":1, "owner":"native", "kind":"sampled",
        "sample_us":elapsed.as_micros() as u64,"revisions":revisions,
        "entries":entries, "coverage":"complete", "cursor":null});
    // Charge the final envelope including every owner stamp and continuation.
    loop {
        let count = reply["entries"].as_array().ok_or(STALE)?.len();
        if count == 0 { return Err(SMALLER.into()); }
        let next = first + count;
        if next < q.mixed.len() {
            reply["coverage"] = json!("truncated");
            reply["cursor"] = json!(id);
        }
        if nucleus::json::encoded_len(&reply).map_err(error)? <= q.bytes {
            if Instant::now() >= expires { return Err(STALE.into()); }
            if next < q.mixed.len() {
                cursors.publish(Cursor { id: stamp(&id)?, caller, grant:authority, query,
                    vector, next, expires })?;
            }
            return Ok(reply);
        }
        reply["entries"].as_array_mut().ok_or(STALE)?.pop();
    }
}
