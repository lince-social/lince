//! Delegation to a second saved policy goes back through the authenticated
//! host. An editor may propose a new draft, never approve or enable its work.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use nucleus::geist::graph::Limits;

struct Budget {
    calls: AtomicUsize,
    bytes: AtomicUsize,
    spend: AtomicUsize,
}

impl Budget {
    fn new(limits:&Limits) -> Arc<Self> {
        Arc::new(Self { calls:AtomicUsize::new(limits.calls.into()),
            bytes:AtomicUsize::new(limits.bytes as usize),
            spend:AtomicUsize::new(limits.max_microusd as usize) })
    }
    // Reserve before invoking the next owner. A failed reservation is never
    // recycled into another branch of the same attempt.
    fn reserve(&self,calls:usize,bytes:usize,cost:usize) -> Result<(),String> {
        for (counter,amount) in [(&self.calls,calls),(&self.bytes,bytes),(&self.spend,cost)] {
            if amount!=0 && counter.try_update(Ordering::Relaxed,Ordering::Relaxed,
                |v|v.checked_sub(amount)).is_err() {
                return Err("Shared invocation budget exhausted".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Chain {
    parents: Vec<Revision>,
    budgets: Vec<Arc<Budget>>,
    depth: usize,
    expires: i64,
}

tokio::task_local! {
    static CHAIN: Chain;
}

pub(super) fn deadline(local: i64) -> i64 {
    CHAIN.try_with(|c| c.expires.min(local)).unwrap_or(local)
}

pub(super) fn delegated() -> bool {
    CHAIN.try_with(|c| !c.parents.is_empty()).unwrap_or(false)
}

pub(super) async fn bounded<F: std::future::Future>(
    limits:&Limits, expires:i64, task:F,
) -> F::Output {
    let mut chain=CHAIN.try_with(Clone::clone).unwrap_or_else(|_|Chain {
        parents:vec![], budgets:vec![], depth:4, expires,
    });
    chain.expires=chain.expires.min(expires);
    chain.budgets.push(Budget::new(limits));
    CHAIN.scope(chain,task).await
}

pub(super) fn record(trace:&mut Trace) {
    if let Some(usage)=&mut trace.usage {
        let _=CHAIN.try_with(|c|{
            let mut left=Limits {calls:u16::MAX, bytes:u32::MAX, max_microusd:u32::MAX,queue_bytes:0};
            for b in &c.budgets {
                left.calls=left.calls.min(b.calls.load(Ordering::Relaxed) as u16);
                left.bytes=left.bytes.min(b.bytes.load(Ordering::Relaxed) as u32);
                left.max_microusd=left.max_microusd.min(b.spend.load(Ordering::Relaxed) as u32);
            }
            usage.remaining=Some(left);
        });
    }
}

pub(super) fn reserve(cost:u32) -> Result<(),String> {
    CHAIN.try_with(|c|c.budgets.iter().try_for_each(|b|b.reserve(1,0,cost as usize))).unwrap_or(Ok(()))
}

pub(super) fn charge(bytes:usize)->Result<(),String> {
    CHAIN.try_with(|c|c.budgets.iter().try_for_each(|b|b.reserve(0,bytes,0))).unwrap_or(Ok(()))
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
        budgets: vec![Budget::new(&Limits{calls:64,bytes:8<<20,max_microusd:0,queue_bytes:0})],
        depth: 8,
        expires: parent.expires_at_ms,
    });
    chain.expires = chain.expires.min(parent.expires_at_ms);
    chain.parents.push(parent.binding.clone());
    if chain.parents.len() > chain.depth { return Err("Behavior chain budget exhausted".into()); }
    let size=nucleus::json::encoded_len(call).map_err(error)?;
    for b in &chain.budgets { b.reserve(1,size,0)?; }
    let req = request(call, Some(&format!("child:{ticket}")))?;
    if let Request::Invoke { binding, .. } | Request::Change { binding, .. } = &req
        && chain.parents.contains(binding)
    {
        return Err("A behavior cannot control its ancestors".into());
    }
    if check(engine, actor, call).await?.0 != guard || now() >= chain.expires {
        return Err("Child grant changed or expired".into());
    }
    let left = chain.expires.saturating_sub(now()).max(0) as u64;
    let value = tokio::time::timeout(std::time::Duration::from_millis(left),
        CHAIN.scope(chain, engine.geist(actor, req))).await
        .map_err(|_|"Parent expired before the child acknowledged")?.map_err(error)?;
    // Keep the complete receipt with its own owner. Do not duplicate private
    // inputs, memory or recursively expanded child effects into each parent.
    if call.member == "invoke" {
        Ok(
            json!({"binding":value["binding"],"ticket":value["ticket"],"status":value["status"],
            "result":if value["ephemeral"]==true { Value::Null } else { value["decision"]["result"].clone() },
            "sequence":value["sequence"]}),
        )
    } else {
        Ok(value)
    }
}

#[cfg(test)]
#[tokio::test]
async fn callers_share_bytes_cost_and_deadlines_across_delegation() {
    let parent=Limits{calls:3,bytes:256,queue_bytes:0,max_microusd:12};
    let child=Limits{calls:1,bytes:192,queue_bytes:0,max_microusd:9};
    bounded(&parent,1000,async {
        charge(120).unwrap();
        reserve(3).unwrap();
        bounded(&child,1200,async {
            assert_eq!(deadline(1300),1000);
            charge(120).unwrap();
            reserve(8).unwrap();
            assert!(charge(17).is_err());
        }).await;
        assert!(reserve(2).is_err());
        charge(16).unwrap();
        assert!(charge(1).is_err());
    }).await;
    bounded(&parent,1000,async {
        bounded(&child,500,async {
            assert_eq!(deadline(1000),500);
            reserve(1).unwrap();
            assert!(reserve(0).is_err());
        }).await;
        assert_eq!(deadline(1000),1000);
    }).await;
}
