//! Delegation to a second saved policy goes back through the authenticated
//! host. An editor may propose a new draft, never approve or enable its work.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
struct Chain {
    parents: Vec<Revision>,
    remaining: Arc<AtomicUsize>,
    expires: i64,
}

tokio::task_local! {
    static CHAIN: Chain;
}

pub(super) fn deadline(local: i64) -> i64 {
    CHAIN.try_with(|c| c.expires.min(local)).unwrap_or(local)
}

pub(super) fn delegated() -> bool {
    CHAIN.try_with(|_| ()).is_ok()
}

fn request(call: &Call, ticket: Option<&str>) -> Result<Request, String> {
    if call.version != 1 || !call.part.is_empty() {
        return Err("Refresh the behavior operation".into());
    }
    let mut args = if call.args.is_null() {
        json!({})
    } else {
        call.args.clone()
    };
    let obj = args
        .as_object_mut()
        .ok_or("Supply a behavior operation object")?;
    if obj.contains_key("do") {
        return Err("The behavior operation is fixed by its member".into());
    }
    obj.insert("do".into(), json!(call.member));
    if call.member == "invoke" {
        if obj.contains_key("ticket") {
            return Err("Nested tickets are assigned by the parent receipt".into());
        }
        obj.insert("ticket".into(), json!(ticket.unwrap_or("pending")));
    }
    if !call.subject.is_empty() && args["binding"]["uid"] != call.subject {
        return Err("The nested behavior has a different identity".into());
    }
    serde_json::from_value(args).map_err(error)
}

pub(super) async fn read(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<Value, String> {
    let req = request(call, None)?;
    if !matches!(
        req,
        Request::List
            | Request::Inspect { .. }
            | Request::History { .. }
            | Request::Replay { .. }
            | Request::Coverage
            | Request::Describe { .. }
    ) {
        return Err("Use a read-only behavior operation".into());
    }
    engine.geist(actor, req).await.map_err(error)
}

pub(super) async fn check(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<(Value, bool), String> {
    let req = request(call, None)?;
    match req {
        Request::Invoke { ref binding, .. }
        | Request::Change {
            ref binding,
            change: Change::Pause | Change::Release | Change::Disable,
        } => {
            let head = engine
                .geist(
                    actor,
                    Request::Inspect {
                        binding: binding.clone(),
                    },
                )
                .await
                .map_err(error)?;
            let invoke = matches!(req, Request::Invoke { .. });
            if invoke && head["status"] != "enabled" {
                return Err("Enable the selected child behavior first".into());
            }
            Ok((
                json!({"binding":binding,"epoch":head["epoch"],"grant":head["grant"]}),
                !invoke,
            ))
        }
        Request::Install {
            draft,
            replace: None,
        } => {
            draft.validate()?;
            Ok((Value::Null, true))
        }
        _ => Err("Approvals, providers, grants and revisions stay under operator control".into()),
    }
}

pub(super) async fn apply(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
    guard: Value,
    parent: &Trace,
    ticket: &str,
) -> Result<Value, String> {
    let mut chain = CHAIN.try_with(Clone::clone).unwrap_or_else(|_| Chain {
        parents: vec![],
        remaining: Arc::new(AtomicUsize::new(64)),
        expires: parent.expires_at_ms,
    });
    chain.expires = chain.expires.min(parent.expires_at_ms);
    chain.parents.push(parent.binding.clone());
    if chain.parents.len() > 8
        || chain
            .remaining
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_err()
    {
        return Err("Behavior chain budget exhausted".into());
    }
    let req = request(call, Some(&format!("child:{ticket}")))?;
    if let Request::Invoke { binding, .. } | Request::Change { binding, .. } = &req
        && chain.parents.contains(binding)
    {
        return Err("A behavior cannot control its ancestors".into());
    }
    if check(engine, actor, call).await?.0 != guard || now() >= chain.expires {
        return Err("Child grant changed or expired".into());
    }
    let value = CHAIN
        .scope(chain, engine.geist(actor, req))
        .await
        .map_err(error)?;
    // Keep the complete receipt with its own owner. Do not duplicate private
    // inputs, memory or recursively expanded child effects into each parent.
    if call.member == "invoke" {
        Ok(
            json!({"binding":value["binding"],"ticket":value["ticket"],"status":value["status"],
            "result":value["decision"]["result"],"sequence":value["sequence"]}),
        )
    } else {
        Ok(value)
    }
}
