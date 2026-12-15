//! The Cell owns authority, deadlines, instance state and transport. The graph
//! owns conversion and scheduling. A cached executable never carries an answer.
use super::*;
use nucleus::geist::graph::{Graph, Prepared, Processor, Node, decode};
use std::{sync::{Mutex, OnceLock}, time::{Duration, Instant}};

const MAX_PLANS: usize = 128;
const CACHE_BYTES: usize = 32 << 20;
const MAX_SESSIONS: usize = 32;
const IDLE: Duration = Duration::from_secs(45);

struct Entry {
    used: Instant,
    bytes: usize,
    plan: Arc<OnceLock<Result<Arc<Prepared>,String>>>,
}

#[derive(Default)]
pub(super) struct Cache {
    plans: Mutex<Fields<Entry>>,
    links: Mutex<Fields<Arc<Link>>>,
}

struct Link {
    actor: Option<String>,
    uid: String,
    session: tokio::sync::Mutex<Option<Session>>,
}

#[cfg(unix)]
type Socket = tokio::net::UnixStream;
#[cfg(windows)]
type Socket = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(not(any(unix,windows)))]
type Socket = tokio::io::DuplexStream;

struct Session {
    transport: Socket,
    id: String,
    touched: Instant,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Usage {
    pub calls: u16,
    pub max_calls: u16,
    pub bytes: usize,
    pub cost_microusd: u32,
    pub max_microusd: u32,
    #[serde(default)]
    pub remaining: Option<nucleus::geist::graph::Limits>,
    pub expires_at_ms: Option<i64>,
    pub elapsed_us: Fields<u64>,
}

tokio::task_local! {
    static RECEIPT: (Private, Trace);
    static USAGE: std::cell::RefCell<Usage>;
}

pub(super) async fn meter<F: std::future::Future>(
    store: &Private, trace: &mut Trace, graph:&Graph, task: F,
) -> F::Output {
    let used = Usage {
        max_calls: graph.limits.calls,
        max_microusd: graph.limits.max_microusd,
        expires_at_ms: Some(trace.expires_at_ms),
        ..Usage::default()
    };
    let receipts = graph.nodes.values().any(|n|matches!(n.processor,Processor::Command{..}));
    let (result,used) = USAGE.scope(std::cell::RefCell::new(used),async {
        let result = if receipts { RECEIPT.scope((store.clone(), trace.clone()), task).await }
            else { task.await };
        (result,USAGE.with(|u|u.take()))
    }).await;
    if let Some(t) = used.expires_at_ms { trace.expires_at_ms = trace.expires_at_ms.min(t); }
    trace.usage = Some(used);
    composition::record(trace);
    result
}

fn clock_ns() -> Result<u64,String> {
    nucleus::execution::now().timestamp_nanos_opt().and_then(|v|u64::try_from(v).ok())
        .ok_or("Unsupported observation clock".into())
}

fn source_deadline(end:Option<u64>, deadline:Instant) -> Result<Instant,String> {
    let Some(t) = end else { return Ok(deadline); };
    let now = clock_ns()?;
    let duration = Duration::from_nanos(t.checked_sub(now).ok_or("Source expired")?);
    let _ = USAGE.try_with(|u| {
        let mut u = u.borrow_mut();
        let end = (t / 1_000_000) as i64;
        u.expires_at_ms = Some(u.expires_at_ms.map_or(end, |at| at.min(end)));
    });
    Ok(Instant::now().checked_add(duration).map_or(deadline, |at|deadline.min(at)))
}

fn command_status(status: &str) -> Result<(), String> {
    RECEIPT.try_with(|(store, t)| {
        let mut t = t.clone();
        t.status = status.into();
        store.record(&t)
    }).map_err(|_| "Missing Command receipt")?
}

impl Cache {
    pub(super) fn retire(&self, actor: Option<&str>, binding: &Revision) {
        if let Ok(mut links) = self.links.lock() {
            links.retain(|_,v| v.actor.as_deref() != actor || v.uid != binding.uid);
        }
    }

    pub(super) fn prepare(&self, actor: Option<&str>, draft: &Draft, graph: &Graph)
        -> Result<Arc<Prepared>,String> {
        let key = digest(&("graph/2", actor, draft))?;
        let slot = {
            let mut cache = self.plans.lock().map_err(error)?;
            if let Some(entry) = cache.get_mut(&key) {
                entry.used = Instant::now();
                entry.plan.clone()
            } else {
                let bytes = nucleus::json::encoded_len(draft).map_err(error)?.saturating_mul(4);
                if bytes > CACHE_BYTES { return Err("Graph exceeds the plan cache limit".into()); }
                let mut resident = cache.values().map(|entry| entry.bytes).sum::<usize>();
                while cache.len() >= MAX_PLANS || resident.saturating_add(bytes) > CACHE_BYTES {
                    let oldest = cache.iter().filter(|(_,v)| Arc::strong_count(&v.plan) == 1
                        && v.plan.get().is_some_and(|r| r.as_ref().map_or(true, |p| Arc::strong_count(p)==1)))
                        .min_by_key(|(_,v)| v.used).map(|(k,_)| k.clone())
                        .ok_or("No idle graph space. Release an active plan")?;
                    if let Some(v) = cache.remove(&oldest) { resident -= v.bytes; }
                }
                let slot = Arc::new(OnceLock::new());
                cache.insert(key.clone(), Entry { used: Instant::now(), plan: slot.clone(), bytes });
                slot
            }
        };
        // Only identical actor/draft pairs wait for each other during preparation.
        let result = slot.get_or_init(|| graph.prepare(draft).map(Arc::new)).clone();
        if result.is_err() && let Ok(mut cache) = self.plans.lock()
            && cache.get(&key).is_some_and(|entry| Arc::ptr_eq(&entry.plan, &slot)) {
            cache.remove(&key);
        }
        result
    }

    fn link(&self, actor: Option<&str>, uid: &str, key: String) -> Result<Arc<Link>, String> {
        let mut links = self.links.lock().map_err(error)?;
        links.retain(|_,v| Arc::strong_count(v) > 1 || v.session.try_lock()
            .map_or(true, |s| s.as_ref().is_some_and(|s| s.touched.elapsed() < IDLE)));
        if !links.contains_key(&key) && links.len() >= MAX_SESSIONS {
            return Err("Provider session capacity reached".into());
        }
        Ok(links.entry(key).or_insert_with(|| Arc::new(Link {
            actor: actor.map(str::to_owned), uid: uid.to_owned(), session: Default::default(),
        })).clone())
    }
}

async fn send(stream: &mut Socket, value: &Value, limit: usize) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let bytes = serde_json::to_vec(value).map_err(error)?;
    if bytes.len() > limit { return Err("Request exceeds negotiated allowance".into()); }
    stream.write_u32(bytes.len() as u32).await.map_err(error)?;
    stream.write_all(&bytes).await.map_err(error)
}

async fn receive(stream: &mut Socket, left: &mut usize) -> Result<Value, String> {
    use tokio::io::AsyncReadExt;
    let size = stream.read_u32().await.map_err(error)? as usize;
    *left = left.checked_sub(size).ok_or("Response exceeds negotiated allowance")?;
    let mut data = vec![0; size];
    stream.read_exact(&mut data).await.map_err(error)?;
    decode(&data)
}

async fn open(path: &str) -> Result<Socket, String> {
    #[cfg(unix)]
    { Socket::connect(path).await.map_err(error) }
    #[cfg(windows)]
    { tokio::net::windows::named_pipe::ClientOptions::new().open(path).map_err(error) }
    #[cfg(not(any(unix,windows)))]
    { let _ = path; Err("Provider transport unavailable".into()) }
}

impl Link {
    // Cancellation tears down the in-flight socket. Only a complete, correlated
    // response returns a session to the idle slot. No later read can see a tail.
    async fn call(&self, path: &str, schema: &str, revision: &str, mut request: Value,
                  limit: usize, persistent: bool, reusable: bool, deadline: Instant,
                  accept: impl FnOnce(Value) -> Result<(), String>) -> Result<(),String> {
        let mut slot = self.session.try_lock().map_err(|_| "Provider session busy")?;
        let mut session = match slot.take().filter(|s| s.touched.elapsed() < IDLE) {
            Some(s) if persistent && reusable => s,
            _ => {
                let mut transport = open(path).await?;
                let id = nucleus::new_uid("session");
                if persistent {
                    let hello = json!({"version":2, "op":"hello", "session":id, "schema":schema,
                        "revision":revision, "codec":"json", "bytes":limit, "requests":1,
                        "cancel":"disconnect", "state":"explicit", "retain":request["retain"],
                        "read_only":request["read_only"],
                        "max_microusd":request["max_microusd"]});
                    send(&mut transport, &hello, 4096).await?;
                    let mut allowance = 4096;
                    if receive(&mut transport, &mut allowance).await? != hello {
                        return Err("Worker did not negotiate this revision and transport".into());
                    }
                }
                Session { transport, id, touched: Instant::now() }
            }
        };
        request["session"] = json!(session.id);
        request["remaining_ms"] = json!(remaining(deadline)?);
        send(&mut session.transport, &request, limit).await?;
        let mut left = limit;
        let mut last = None;
        for _ in 0..=64 {
            let reply = receive(&mut session.transport, &mut left).await?;
            if reply["session"] != session.id || reply["ticket"] != request["ticket"]
                || reply["version"] != 2 || reply["schema"] != schema || reply["revision"] != revision {
                return Err("Stale or incompatible worker reply".into());
            }
            if let Some(progress) = reply.get("progress_ppm") {
                let progress = progress.as_u64().filter(|&v| v <= 1_000_000)
                    .ok_or("Invalid worker progress")?;
                if !persistent || last.is_some_and(|v| progress <= v) || reply.get("outputs").is_some() {
                    return Err("Unexpected progress message".into());
                }
                last = Some(progress);
                continue;
            }
            remaining(deadline)?;
            // A correct envelope alone does not certify an idle worker. Keep
            // the lease through cost, output domain, freshness and byte checks.
            accept(reply)?;
            remaining(deadline)?;
            if persistent && reusable {
                session.touched = Instant::now();
                *slot = Some(session);
            }
            return Ok(());
        }
        Err("Worker exceeded its progress message limit".into())
    }
}

fn remaining(deadline: Instant) -> Result<u32, String> {
    let ms = deadline.saturating_duration_since(Instant::now()).as_millis();
    u32::try_from(ms).ok().filter(|n| *n > 0).ok_or("Graph deadline expired".into())
}

fn runtime(artifact: &str, outputs: &[String]) -> Runtime {
    Runtime::Model { artifact: artifact.into(), inputs: vec![], outputs: outputs.to_vec() }
}

// A stable slot per model in topological order, including skipped branches.
// Prefix lengths allow old instances with different hidden widths to coexist.
fn unpack(plan: &Prepared, mut packed: &[f64]) -> Result<Vec<Vec<f64>>, String> {
    let mut slots = vec![vec![]; plan.order.len()];
    if packed.is_empty() { return Ok(slots); }
    for (i, key) in plan.order.iter().enumerate() {
        if matches!(plan.graph().nodes[key].processor, Processor::Model { .. }|Processor::ServiceV1{..}) {
            let (len, rest) = packed.split_first().ok_or("Missing recurrent slot")?;
            let n = *len as usize;
            if *len != n as f64 || n > rest.len() { return Err("Invalid recurrent slot".into()); }
            slots[i] = rest[..n].to_vec();
            packed = &rest[n..];
        }
    }
    if !packed.is_empty() { return Err("Unexpected recurrent slots".into()); }
    Ok(slots)
}

impl Context<'_> {
    pub(super) async fn prepare_graph(&self, head: &Head) -> Result<(),String> {
        let Runtime::Graph(graph) = &head.draft.runtime else { return Ok(()) };
        let plan = self.host.graphs.prepare(self.actor, &head.draft, graph)?;
        #[cfg(target_os = "linux")]
        for name in &plan.order {
            if let Processor::Model { artifact, inputs, outputs } = &graph.nodes[name].processor {
                let ready = self.prepare_numeric(&runtime(artifact, outputs), head.draft.budget_ms.max(5000)).await?;
                if ready["shape"][0].as_u64() != Some(inputs.len() as u64) {
                    return Err(format!("{name}: prepared model and input mapping have different widths"));
                }
            }
        }
        let _ = plan;
        Ok(())
    }

    pub(super) async fn graph(&self, draft: &Draft, graph: &Graph, frame: &Frame, state: &[f64],
                              instance: Option<(&Revision, u64)>) -> Result<(Fields<Value>,Vec<f64>), String> {
        // The budget starts when the input is observed. Sampling owners,
        // waiting for a parent and reserving a ticket may already have used it.
        let start = Instant::now();
        let at = now();
        let local = at.saturating_add(i64::from(draft.budget_ms));
        let expires = USAGE.try_with(|u| u.borrow().expires_at_ms).ok().flatten()
            .unwrap_or(local).min(composition::deadline(local));
        let left = expires.saturating_sub(at);
        if left <= 0 { return Err("Graph deadline expired".into()); }
        let deadline = start + Duration::from_millis(left as u64);
        let plan = self.host.graphs.prepare(self.actor, draft, graph)?;
        let mut slots = unpack(&plan, state)?;
        let mut charged=0;
        let epoch = instance.map_or(0, |(_, epoch)| epoch);
        let mut run = plan.start(frame, "unix", epoch, clock_ns()?);
        while let Some((index, selected)) = run.next_call()? {
            let key = &plan.order[index];
            let node = &graph.nodes[key];
            let deadline = source_deadline(run.expires_ns(),deadline)?;
            let begin = Instant::now();
            remaining(deadline)?;
            let cost = match node.processor {
                Processor::Provider{max_microusd,..} => max_microusd, _ => 0,
            };
            composition::charge(run.bytes_used()-charged)?;
            charged=run.bytes_used();
            composition::reserve(cost)?;
            let _ = USAGE.try_with(|u| {
                let mut u = u.borrow_mut();
                u.calls += 1;
                u.bytes = run.bytes_used();
            });
            if let Some((binding,epoch)) = instance {
                let h = self.store.get(binding)?;
                if h.epoch!=epoch || h.status != Status::Enabled || h.grant.as_ref()!=Some(&self.grant_key(draft)?) {
                    return Err("Provider, grant or activation changed before invoking the node".into());
                }
            } else if cost != 0 {
                return Err("Use a recorded reply to preview a metered provider".into());
            }
            let mut accept = |outputs| {
                run.advance(clock_ns()?)?;
                run.supply(index, outputs)
            };
            match &node.processor {
                Processor::Model { inputs, outputs,.. } | Processor::ServiceV1 { inputs, outputs,.. } => {
                    let spec=match &node.processor {
                        Processor::Model{artifact,..}=>runtime(artifact,outputs),
                        Processor::ServiceV1{provider,..}=>Runtime::Service {
                            provider:provider.clone(),inputs:vec![],outputs:outputs.clone() },
                        _=>unreachable!(),
                    };
                    let v = inputs.iter().map(|n| nucleus::geist::numeric(selected.get(n)
                        .ok_or("Missing numeric input")?)).collect::<Result<Vec<_>, String>>()?;
                    let (values, next) = self.numeric(&spec, v, &slots[index],
                                                       remaining(deadline)?).await?;
                    if outputs.len() != values.len() || !values.iter().chain(&next).all(|x| x.is_finite()) {
                        return Err("Invalid numeric output or recurrent state".into());
                    }
                    if !graph.retain && !next.is_empty() {
                        return Err("Choose retention or a stateless model for this route".into());
                    }
                    slots[index] = next;
                    accept(outputs.iter().zip(values).map(|(name, value)| {
                        let domain = &node.outputs.get(name).ok_or("Unknown numeric output")?.domain;
                        Ok((name.clone(),domain.numeric_output(value)?))
                    }).collect::<Result<Fields<_>,String>>()?)?
                }
                Processor::StructuredV1{provider} => {
                    let outputs: std::collections::BTreeMap<_, _> = node.outputs.iter().map(|(k, v)| (k, &v.domain)).collect();
                    let nonce=nucleus::new_uid("invocation");
                    let mut reply=providers::exchange(self.store.endpoint(provider)?,
                        json!({"version":1,"nonce":nonce,"inputs":selected,"outputs":outputs})).await?;
                    if reply["version"]!=1 || reply["nonce"]!=nonce {return Err("Stale legacy response".into());}
                    accept(serde_json::from_value(reply["outputs"].take()).map_err(error)?)?
                }
                _ => self.exchange_node(&plan, key, node, selected, instance, deadline, accept).await?,
            };
            let _ = USAGE.try_with(|u| {
                u.borrow_mut().elapsed_us.insert(key.clone(),begin.elapsed().as_micros().min(u64::MAX.into()) as u64);
            });
            if matches!(node.processor, Processor::Command { .. }) { command_status("evaluating")?; }
        }
        composition::charge(run.bytes_used()-charged)?;
        let mut packed = vec![];
        if slots.iter().any(|v| !v.is_empty()) {
            for (i, values) in slots.into_iter().enumerate() {
                if matches!(graph.nodes[&plan.order[i]].processor, Processor::Model { .. }|Processor::ServiceV1{..}) {
                    packed.push(values.len() as f64);
                    packed.extend(values);
                    if packed.len() > 1 << 20 { return Err("Graph recurrent memory exhausted".into()); }
                }
            }
        }
        source_deadline(run.expires_ns(),deadline)?;
        run.advance(clock_ns()?)?;
        let _ = USAGE.try_with(|u|u.borrow_mut().bytes=run.bytes_used());
        Ok((run.finish()?,packed))
    }

    async fn exchange_node(&self, plan: &Prepared, key: &str, node: &Node, selected: Fields<Value>,
                           instance: Option<(&Revision, u64)>, deadline: Instant,
                           accept: impl FnOnce(Fields<Value>) -> Result<(),String>) -> Result<(),String> {
        let schema = digest(&(&plan.digest, key, &node.inputs, &node.outputs))?;
        let ticket = nucleus::new_uid("inference");
        let mut request = json!({"version":2, "op":"infer", "schema":schema, "ticket":ticket,
            "inputs":selected, "outputs":node.outputs, "remaining_ms":remaining(deadline)?});
        let validate = |mut response: Value| {
            if response["ticket"] != ticket || response["version"] != 2 || response["schema"] != schema {
                return Err("Unexpected inference ticket".into());
            }
            accept(serde_json::from_value(response["outputs"].take()).map_err(error)?)
        };
        match &node.processor {
            Processor::Command { uid, revision, host } => {
                if instance.is_none() {
                    return Err("A Command runs only in a granted activation. Use a recorded reply for preview".into());
                }
                let payload = serde_json::to_vec(&request).map_err(error)?;
                if payload.len() > 65_536 { return Err("Command input exceeds 64 KiB".into()); }
                command_status("command-pending")?;
                let reply = self.engine.invoke_geist_command(self.actor, uid, *revision, host, &payload,
                    Duration::from_millis(remaining(deadline)?.into())).await.map_err(error)?;
                validate(reply)
            }
            Processor::Provider { name, persistent, revision, read_only, max_microusd } => {
                if instance.is_none() && !*read_only {
                    return Err("Use recorded replies to preview a provider that may write".into());
                }
                request["read_only"] = json!(read_only);
                request["retain"] = json!(plan.graph().retain);
                request["max_microusd"] = json!(max_microusd);
                if nucleus::execution::current().is_some() {
                    return Err("Simulation requires a recorded provider result".into());
                }
                let pin = self.store.provider_key(name)?;
                let endpoint = self.store.endpoint(name)?;
                let uid = instance.map_or("preview", |(id,_)| id.uid.as_str());
                let identity = digest(&(self.actor, &pin, &schema, instance, key, revision))?;
                request["revision"] = json!(revision);
                let link = self.host.graphs.link(self.actor, uid, identity)?;
                let limit = (plan.graph().limits.bytes as usize).clamp(4096, 8 << 20);
                if pin != self.store.provider_key(name)? { return Err("Provider was replaced".into()); }
                // A live preview is always a fresh read-only session. Its
                // transient state cannot reach the next preview or a run.
                let commit = |response: Value| {
                    if pin != self.store.provider_key(name)? { return Err("Provider changed during inference".into()); }
                    let charged = match response.get("cost_microusd") {
                        None if *max_microusd == 0 => 0,
                        Some(value) => value.as_u64().filter(|v|*v<=u64::from(*max_microusd))
                            .ok_or("Provider exceeded its cost allowance")? as u32,
                        _ => return Err("Missing provider cost".into()),
                    };
                    let _ = USAGE.try_with(|u|u.borrow_mut().cost_microusd+=charged);
                    validate(response)
                };
                let reply = link.call(&endpoint, &schema, revision, request, limit,
                    *persistent, instance.is_some(), deadline, commit);
                tokio::time::timeout_at(deadline.into(),reply).await
                    .map_err(|_| "Worker exceeded this input's deadline")?
            }
            _ => Err("Unexpected remote processor".into()),
        }
    }
}

#[cfg(test)]
#[test]
fn proposals_only_fill_motion_operands() {
    let motion_operand=|path:&str|nucleus::geist::mechanics::operand("bench/motion",path);
    for (leaf,allowed) in [
        ("0/operation/add_momentum/impulse_ns/2",true),
        ("1/operation/move_object/coordinates_m",true),
        ("1/operation/move_object/coordinates_m/3",false),
        ("0/operation/target/velocity",true),
        ("0/operation/move_object/space",false),
        ("0/operation",false),("0/selection",false),
    ] {
        assert_eq!(motion_operand(&format!("/settings/program/cues/{leaf}")),allowed);
    }
    assert!(!motion_operand("/settings/max_impulse_ns"));
}
