//! Static extension declarations are administrative metadata. Normal callers
//! discover authorized instances via the actual owner's Discover endpoint.
use super::*;
use serde::Deserialize;

pub(in crate::geist) fn operator(actor: Option<&str>) -> Result<(), String> {
    if actor.is_some() || engine::operation_origin::current_fiote().is_some() || composition::delegated() {
        return Err("Only the direct operator can manage extension declarations".into());
    }
    Ok(())
}

pub(in crate::geist) fn idle(ctx: &Context<'_>, owner: &str) -> Result<(),String> {
    let bindings = ctx.store.list()?;
    for entry in bindings.as_array().ok_or("Missing binding index")? {
        let binding = serde_json::from_value(entry["binding"].clone()).map_err(error)?;
        let head = ctx.store.get(&binding)?;
        if (head.status == Status::Enabled || head.pending.is_some())
            && head.draft.reads.values().chain(head.draft.actions.iter().map(|a| &a.call))
                .any(|call| call.owner == owner)
        {
            return Err("Release the active binding and resolve outstanding receipts before changing this extension".into());
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    extension: String,
    #[serde(default)]
    attachment: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: Option<usize>,
}

pub(in crate::geist) fn dynamic(
    engine: &Engine, actor: Option<&str>, args: Value,
) -> Result<Value, String> {
    operator(actor)?;
    let q: Query = serde_json::from_value(args).map_err(error)?;
    let (identity, _) = engine.behaviors.attachment(&q.extension)?;
    if q.attachment.as_ref().is_some_and(|v| v != &identity) || q.offset > 0 && q.attachment.is_none() {
        return Err("Restart extension discovery after an attachment change".into());
    }
    let declaration = engine.behaviors.declaration(&q.extension, &identity)?
        .ok_or("Register an extension declaration for this handler first")?;
    let limit = q.limit.unwrap_or(32).clamp(1, 128);
    let mut entries = Vec::new();
    for member in declaration.members.iter().skip(q.offset).take(limit) {
        let key = digest(&(&q.extension, &declaration.subject_kind, &member.member,
            declaration.version, &declaration.deployment))?;
        entries.push(json!({"key":key, "owner":q.extension, "subject_kind":declaration.subject_kind,
            "declaration":member.member, "contract":member, "version":declaration.version,
            "deployment":declaration.deployment, "execution":"unmeasured"}));
    }
    let end = q.offset.saturating_add(entries.len());
    let next = (end < declaration.members.len()).then(|| json!({
        "extension":q.extension, "attachment":identity, "offset":end, "limit":limit
    }));
    Ok(json!({"owner":"native","extension":q.extension,"attachment":identity,"entries":entries,
        "declared":declaration.members.len(),"next_query":next,
        "instances":{"do":"discover","owner":q.extension}}))
}
