//! Low-rate owner observations. The kernel's fixed-step loop remains the
//! clock for live physical controls. No client is mounted by a subscription.
use super::*;
use nucleus::geist::Wake;
use serde::{Deserialize, Serialize};
use std::{time::Duration, sync::{Mutex, atomic::{AtomicBool,AtomicU64,Ordering}},collections::BTreeSet};

type Identity=(Option<String>,String);

#[derive(Default)]
pub(super) struct Counters {
    updates: Mutex<BTreeSet<Identity>>,
    supervised: AtomicBool,
    scans:AtomicU64,
    scanned:AtomicU64,
    visited:AtomicU64,
    runnable:AtomicU64,
    evaluated:AtomicU64,
    writes:AtomicU64,
}

impl Counters {
    /// Coalesce a burst into one earlier wake per affected subscription.
    /// Work already running is requeued when the lease is returned.
    fn notify(&self, subject: &str, at: i64, index: &Fields<BTreeSet<String>>,
              running: &BTreeSet<String>, timers: &mut BTreeSet<(i64, String)>,
              work: &mut Fields<Scheduled>) {
        let Some(keys) = index.get(subject) else { return };
        self.visited.fetch_add(keys.len() as u64, Ordering::Relaxed);
        for key in keys {
            let Some(s) = work.get_mut(key) else { continue };
            s.dirty = true;
            if at >= s.next { continue; }
            if !running.contains(key) {
                timers.remove(&(s.next, key.clone()));
                timers.insert((at, key.clone()));
            }
            s.next = at;
        }
    }

    pub(super) fn report(&self)->Value {
        let load=|n:&AtomicU64|n.load(Ordering::Relaxed);
        json!({"recovery_scans":load(&self.scans),"recovered":load(&self.scanned),
            "visited":load(&self.visited),"runnable":load(&self.runnable),
            "evaluated":load(&self.evaluated),"cursor_writes":load(&self.writes)})
    }
}

/// Stay anchored to the scheduled boundary even if admission or I/O is late.
/// Missed ticks coalesce into the latest observation, never a burst of work.
fn following(at: i64, period_ms: u32, admitted: i64) -> i64 {
    let step = i64::from(period_ms.max(1));
    let missed = admitted.saturating_sub(at).max(0) / step;
    at.saturating_add(step.saturating_mul(missed.saturating_add(1)))
}

fn subscription_key(entry:&Scheduled)->Result<String,String> {
    digest(&(&entry.actor,&entry.binding,entry.epoch))
}

fn load_one(root:&std::path::Path, (actor,uid):&Identity) -> Result<Option<Scheduled>,String> {
    let account=Private::new(root,actor.as_deref())?;
    let Some(s)=archive::load::<Scheduled>(&account.schedule(uid))? else {return Ok(None)};
    if s.actor!=*actor || s.binding.uid!=*uid || s.consumed>=s.wake.limit {return Ok(None);}
    let h=account.get(&s.binding)?;
    Ok((h.status==Status::Enabled && h.epoch==s.epoch && (!s.wake.on_start || h.started_by.is_some())
        && h.draft.wake.as_ref()==Some(&s.wake)).then_some(s))
}
use tokio::task::JoinSet;

#[cfg(test)]
#[path = "activation_rules.rs"]
mod rules;

#[derive(Clone, Serialize, Deserialize)]
struct Scheduled {
    actor: Option<String>,
    binding: Revision,
    epoch: u64,
    wake: Wake,
    observed: String,
    next: i64,
    consumed: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    subjects: Vec<String>,
    #[serde(default)]
    error: Option<String>,
    /// Only in the supervisor. Disk state is the cursor for scheduled ticks.
    #[serde(skip)]
    dirty: bool,
}

impl Private {
    fn schedule(&self, uid: &str) -> PathBuf {
        self.folder(uid).join("activation.json")
    }
}

fn signature(wake: &Wake, reads: &Fields<Value>) -> Result<String, String> {
    let inputs = wake
        .changes
        .iter()
        .map(|key| reads.get(key).ok_or("Missing monitored reading"))
        .collect::<Result<Vec<_>, _>>()?;
    digest(&inputs)
}

impl Context<'_> {
    pub(super) fn arm(&self, h: &Head, reads: &Fields<Value>) -> Result<(), String> {
        let Some(wake) = h.draft.wake.clone() else {
            return Ok(());
        };
        if wake.on_start && h.started_by.is_none() {
            return Ok(());
        }
        let s = Scheduled {
            actor: self.actor.map(String::from),
            binding: h.binding.clone(),
            epoch: h.epoch,
            observed: signature(&wake, reads)?,
            next: now().saturating_add(i64::from(wake.period_ms)),
            subjects: wake.changes.iter().filter_map(|name| h.draft.reads.get(name))
                .filter(|r| matches!(r.owner.as_str(), "protein" | "engine") && !r.subject.is_empty())
                .map(|r| r.subject.clone()).collect(),
            wake,
            consumed: 0,
            error: None, dirty:false,
        };
        archive::write(&self.store.schedule(&h.binding.uid), &s)
    }
    pub(super) fn activity(&self, head: &Head) -> Result<Value, String> {
        let status = archive::load::<Scheduled>(&self.store.schedule(&head.binding.uid))?
            .filter(|s| s.epoch == head.epoch && s.binding == head.binding);
        Ok(json!(status))
    }
}

fn read(root: &std::path::Path) -> Result<Fields<Scheduled>, String> {
    let mut items = Fields::new();
    if !root.is_dir() {
        return Ok(items);
    }
    for d in std::fs::read_dir(root).map_err(error)? {
        let dir = d.map_err(error)?.path().join("bindings");
        if !dir.is_dir() {
            continue;
        }
        for folder in std::fs::read_dir(&dir).map_err(error)? {
            let path = folder.map_err(error)?.path().join("activation.json");
            let Ok(Some(s)) = archive::load::<Scheduled>(&path) else {
                continue;
            };
            let account = Private::new(root, s.actor.as_deref())?;
            if path != account.schedule(&s.binding.uid) || s.consumed >= s.wake.limit {
                continue;
            }
            if let Ok(h) = account.get(&s.binding)
                && h.status == Status::Enabled
                && h.epoch == s.epoch
                && (!s.wake.on_start || h.started_by.is_some())
                && h.draft.wake.as_ref() == Some(&s.wake)
            {
                items.insert(subscription_key(&s)?, s);
            }
        }
    }
    Ok(items)
}

/// Shared only by work admitted during a single timer drain. The registry
/// snapshot covers engine reads. Native owner state has its own clock and
/// must always be resolved from the current attachment.
#[derive(Default)]
struct ReadBatch {
    admitted: Option<i64>,
    entries:Mutex<Fields<Arc<tokio::sync::Mutex<Option<(i64,Value)>>>>>,
    bytes:std::sync::atomic::AtomicUsize,
}

impl ReadBatch {
    async fn get(&self,engine:&Engine,actor:Option<&str>,call:&Call,earliest:&mut i64)->Result<Value,String> {
        if !matches!(call.owner.as_str(),"engine"|"protein") {
            return owners::read(engine,actor,call).await;
        }
        let revision=engine.watch_query_changes();
        let observed=*revision.borrow();
        let key=digest(&(actor,observed.general,observed.projection,call))?;
        let slot={
            let mut cache=self.entries.lock().map_err(error)?;
            if cache.len()>=128 {cache.get(&key).cloned()}
            else {Some(cache.entry(key).or_default().clone())}
        };
        let Some(slot)=slot else {return owners::read(engine,actor,call).await};
        let mut value=slot.lock().await;
        let stale = *revision.borrow()!=observed;
        if stale {
            drop(value);
            return owners::read(engine,actor,call).await;
        }
        if let Some((at,v))=value.as_ref() {
            *earliest=(*earliest).min(*at);
            return Ok(v.clone());
        }
        let at=now();
        let result=owners::read(engine,actor,call).await?;
        if *revision.borrow()==observed {
            let size=nucleus::json::encoded_len(&result).map_err(error)?;
            if self.bytes.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|old|
                old.checked_add(size).filter(|v|*v<=8<<20)).is_ok() {
                *value=Some((at,result.clone()));
            }
        }
        Ok(result)
    }
}

impl Host {
    pub(super) fn reschedule(&self,actor:Option<&str>, binding:&Revision) {
        // Command-only processes share the store but not the daemon's
        // in-memory index. Publish one opaque wakeup after replacing the head.
        if !self.scheduler.supervised.load(Ordering::Acquire) {
            if let Err(e) = archive::write(&self.root.join("wake-notice.json"), &nucleus::new_uid("schedule")) {
                tracing::warn!(%e, "Could not notify the running schedule service");
            }
            return;
        }
        self.scheduler.updates.lock().unwrap_or_else(|e|e.into_inner())
            .insert((actor.map(str::to_owned),binding.uid.clone()));
        self.changed.notify_one();
    }

    pub(crate) fn supervise(
        self: Arc<Self>,
        engine: Arc<Engine>,
        services: bool,
    ) -> tokio::task::JoinHandle<()> {
        self.scheduler.supervised.store(true,Ordering::Release);
        tokio::spawn(async move {
            let mut tasks = JoinSet::new();
            let mut assigned = std::collections::HashMap::new();
            let mut rescan = tokio::time::interval(Duration::from_secs(15));
            rescan.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            rescan.tick().await;
            let notice = self.root.join("wake-notice.json");
            let mut observed = archive::load::<String>(&notice).unwrap_or_default();
            if services {
                let host = self.clone();
                let session = engine.clone();
                tasks.spawn(async move {
                    if let Err(e) = lab::recover_jobs(host, session).await {
                        tracing::warn!(%e,"Training jobs could not resume");
                    }
                });
            }
            let mut running = std::collections::BTreeSet::new();
            let mut work = Fields::<Scheduled>::new();
            let mut by_subject = Fields::<BTreeSet<String>>::new();
            let mut installed = std::collections::BTreeMap::<Identity,String>::new();
            let mut timers = std::collections::BTreeSet::<(i64,String)>::new();
            let mut facts = engine.subscribe();
            let mut reload = true;
            let mut retry_scan = false;
            loop {
                if reload {
                    let root = self.root.clone();
                    if let Ok(Ok(items)) = tokio::task::spawn_blocking(move || read(&root)).await {
                        self.scheduler.scans.fetch_add(1,Ordering::Relaxed);
                        self.scheduler.scanned.fetch_add(items.len() as u64,Ordering::Relaxed);
                        retry_scan=false;
                        let old = std::mem::replace(&mut work,items);
                        for (key,item) in &mut work {
                            if let Some(prior) = old.get(key) {
                                item.dirty = prior.dirty;
                                item.next = if prior.dirty { prior.next.min(item.next) }
                                    else { prior.next.max(item.next) };
                            }
                        }
                        timers.clear();
                        installed.clear();
                        by_subject.clear();
                        for (key, s) in &work {
                            installed.insert((s.actor.clone(),s.binding.uid.clone()),key.clone());
                            if !running.contains(key) { timers.insert((s.next, key.clone())); }
                            for subject in &s.subjects {
                                by_subject.entry(subject.clone()).or_default().insert(key.clone());
                            }
                        }
                    } else { retry_scan=true; }
                    reload = false;
                }
                let time = now();
                let horizon = time.saturating_add(86_400_000);
                let mut batch:Option<Arc<ReadBatch>>=None;
                while running.len() < 32 && timers.first().is_some_and(|(at,_)| *at <= time) {
                    let Some((_, key)) = timers.pop_first() else { break };
                    let Some(s) = work.get_mut(&key) else { continue };
                    if running.contains(&key) { continue; }
                    let cache=batch.get_or_insert_with(||Arc::new(ReadBatch {
                        admitted:Some(time), ..Default::default()
                    })).clone();
                    let entry=s.clone();
                    running.insert(key.clone());
                    self.scheduler.runnable.fetch_add(1,Ordering::Relaxed);
                    s.next = following(entry.next,s.wake.period_ms,time);
                    s.dirty = false;
                    // One task per admitted subscription. Only identical reads
                    // wait for each other, never an actor's unrelated providers.
                    let host=self.clone();
                    let session=engine.clone();
                    let task = tasks.spawn(async move {
                        if let Err(e)=host.run_schedule(&session,&entry,&cache).await {
                            tracing::debug!(%e,"Deferred behavior activation");
                        }
                    });
                    assigned.insert(task.id(),key);
                }
                let next = timers.first().filter(|_| running.len() < 32).map_or(horizon, |(at,_)| *at);
                let delay = Duration::from_millis(next.saturating_sub(now()).clamp(5, 86_400_000) as u64);
                tokio::select! {
                    _=self.changed.notified()=>{
                        let changed=std::mem::take(&mut *self.scheduler.updates.lock().unwrap_or_else(|e|e.into_inner()));
                        let root=self.root.clone();
                        let entries=tokio::task::spawn_blocking(move||changed.into_iter().map(|id|{
                            let s=load_one(&root,&id);
                            (id,s)
                        }).collect::<Vec<_>>()).await;
                        let Ok(entries)=entries else { reload=true; continue };
                        for (id,entry) in entries {
                            if let Some(key)=installed.remove(&id)
                                && let Some(old)=work.remove(&key) {
                                timers.remove(&(old.next,key.clone()));
                                for name in &old.subjects {
                                    if let Some(keys)=by_subject.get_mut(name) {
                                        keys.remove(&key);
                                        if keys.is_empty() { by_subject.remove(name); }
                                    }
                                }
                            }
                            let s=match entry {
                                Ok(Some(s))=>s,
                                Ok(None)=>continue,
                                Err(_)=>{retry_scan=true;continue;}
                            };
                            let Ok(key)=subscription_key(&s) else {continue};
                            installed.insert(id,key.clone());
                            for name in &s.subjects {
                                by_subject.entry(name.clone()).or_default().insert(key.clone());
                            }
                            if !running.contains(&key) {timers.insert((s.next,key.clone()));}
                            work.insert(key,s);
                        }
                    },
                    _=rescan.tick(),if services||retry_scan=>{
                        reload=retry_scan;
                        if services {
                            let path=notice.clone();
                            match tokio::task::spawn_blocking(move ||archive::load::<String>(&path)).await {
                                Ok(Ok(stamp)) if stamp==observed=>(),
                                Ok(Ok(stamp))=>{observed=stamp;reload=true;}
                                _=>reload=true,
                            }
                        }
                    },
                    _=tokio::time::sleep(delay),if !work.is_empty()=>{},
                    Ok(fact)=facts.recv()=>{
                        // Other dependencies run on their own deadlines. Lagged
                        // broadcasts cannot erase a scheduled observation.
                        self.scheduler.notify(&fact.record_uid, now().saturating_add(50), &by_subject,
                            &running, &mut timers, &mut work);
                    }
                    Some(result)=tasks.join_next_with_id()=>{
                        let id = match result {
                            Ok((id,()))=>id,
                            Err(err)=>{reload=true;err.id()}
                        };
                        if let Some(key)=assigned.remove(&id) {
                            running.remove(&key);
                            if let Some(s)=work.get(&key) {
                                timers.insert((s.next,key));
                            }
                        }
                    }
                }
            }
        })
    }

    async fn run_schedule(
        &self,
        engine: &Engine,
        entry: &Scheduled,
        cache: &ReadBatch,
    ) -> Result<(), String> {
        let ctx = self.context(engine, entry.actor.as_deref())?;
        let store = &ctx.store;
        let _lease = store.lock(&format!("watch/{}", entry.binding.uid))?;
        let path = store.schedule(&entry.binding.uid);
        let Some(mut s) = archive::load::<Scheduled>(&path)? else {
            return Ok(());
        };
        let h = store.get(&s.binding)?;
        if s.binding != entry.binding
            || h.epoch != s.epoch
            || h.status != Status::Enabled
            || s.wake.on_start && h.started_by.is_none()
            || s.epoch != entry.epoch
            || s.consumed >= s.wake.limit
            || (s.next > now() && !entry.dirty)
            || h.pending.is_some()
        {
            return Ok(());
        }
        let next = following(entry.next,s.wake.period_ms,cache.admitted.unwrap_or_else(now));
        let consumed = s.consumed;
        let result = async {
            if let Some(uid) = ctx.actor
                && !store::people::is_active(&engine.store.pool, uid)
                    .await
                    .map_err(error)?
            {
                return Err("Principal inactive".to_owned());
            }
            engine
                .require_permission(ctx.actor, "record:read")
                .await
                .map_err(error)?;
            let ticket = format!("wake:{}:{}", s.epoch, s.consumed);
            // The invocation and schedule have separate durable receipts.
            // After a crash between the two writes only consume the value
            // actually seen by that tick. A newer observation is still due.
            if let Some(t) = store.trace(&s.binding, &ticket)? {
                if t.epoch != s.epoch || t.sequence > h.sequence || t.event["index"] != s.consumed {
                    return Err("Inconsistent scheduled decision receipt".to_owned());
                }
                s.observed = t.event["observed"]
                    .as_str()
                    .ok_or("Missing scheduled observation")?
                    .to_owned();
                s.consumed += 1;
                return Ok(());
            }
            ctx.scheduled_source(&h, &ticket).await?;
            // Prepare before sampling. A cold worker verification must never
            // use up the deadline of an observation already taken.
            #[cfg(target_os = "linux")]
            if matches!(&h.draft.runtime, Runtime::Model { .. }) {
                ctx.prepare_numeric(&h.draft.runtime, h.draft.budget_ms.max(5_000)).await?;
            }
            ctx.prepare_graph(&h).await?;
            let mut sampled_at=now();
            let mut reads = Fields::new();
            let mut total=0usize;
            for name in &s.wake.changes {
                let call = h.draft.reads.get(name).ok_or("Missing reading")?;
                let value=cache.get(engine,ctx.actor,call,&mut sampled_at).await?;
                total=total.saturating_add(nucleus::json::encoded_len(&value).map_err(error)?);
                if total>8<<20 {return Err("Select fewer monitored observations".to_owned());}
                reads.insert(name.clone(), value);
            }
            let observed = signature(&s.wake, &reads)?;
            if !s.wake.changes.is_empty() && observed == s.observed {
                return Ok(());
            }
            let event = json!({"kind":if s.wake.changes.is_empty(){"interval"}else{"change"},
                "index":s.consumed,"at_ms":s.next.min(now()),"previous":s.observed,"observed":observed});
            self.scheduler.evaluated.fetch_add(1,Ordering::Relaxed);
            ctx.invoke_observed(s.binding.clone(),ticket,event,s.wake.review,None,
                Some(decisions::Observation { epoch:s.epoch, at:sampled_at, reads })).await?;
            s.consumed += 1;
            s.observed = observed;
            Ok::<_, String>(())
        }
        .await;
        let previous = s.error.take();
        s.error = result.err();
        if !s.wake.changes.is_empty() && s.consumed == consumed && s.error == previous {
            return Ok(());
        }
        s.next = next;
        let _guard = store.lock(&s.binding.uid)?;
        if store.get(&s.binding)?.epoch == s.epoch {
            archive::write(&path, &s)?;
            self.scheduler.writes.fetch_add(1,Ordering::Relaxed);
            if s.consumed >= s.wake.limit {
                self.reschedule(s.actor.as_deref(), &s.binding);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_admission_preserves_phase_without_catching_up_in_a_burst() {
        assert_eq!(following(150,50,150),200);
        assert_eq!(following(150,50,156),200);
        assert_eq!(following(150,50,249),250);
        assert_eq!(following(150,50,250),300);
        assert_eq!(following(i64::MAX-1,50,i64::MAX),i64::MAX);
    }

    #[test]
    fn notifications_skip_unrelated_sleepers() {
        let mut work = Fields::new();
        let mut index = Fields::<BTreeSet<String>>::new();
        let mut timers = BTreeSet::new();
        let mut running = BTreeSet::new();
        let counters = Counters::default();
        for i in 0..1100 {
            let subject = if i < 100 { "running" } else { "sleeping" };
            let uid = format!("binding-{i}");
            let entry = Scheduled {
                actor: None, binding: Revision { uid: uid.clone(), revision: 1 }, epoch: 1,
                wake: Wake { period_ms: 5000, limit: 100, changes: vec!["stock".into()],
                    review: false, on_start: false },
                observed: String::new(), next: 5000, consumed: 0,
                subjects: vec![subject.into()], error: None, dirty: false,
            };
            index.entry(subject.into()).or_default().insert(uid.clone());
            if i == 0 { running.insert(uid.clone()); } else { timers.insert((5000, uid.clone())); }
            work.insert(uid, entry);
        }
        for (name, at) in [("unrelated", 10), ("running", 70), ("running", 90)] {
            counters.notify(name, at, &index, &running, &mut timers, &mut work);
        }
        assert_eq!(counters.report()["visited"], 200);
        assert_eq!(timers.len(), 1099);
        assert_eq!(timers.iter().take_while(|(at, _)| *at == 70).count(), 99);
        assert_eq!(work["binding-0"].next, 70);
        assert_eq!(work.values().filter(|s| s.next == 5000 && !s.dirty).count(), 1000);
        assert_eq!(counters.report()["cursor_writes"], 0);
    }

    #[tokio::test]
    async fn scheduler_recovers_the_limit_and_does_not_replay_a_consumed_tick() {
        let root = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let host =
            super::super::prepare(&engine, "scheduler".into(), root.path().to_owned()).unwrap();
        let ctx = host.context(&engine, None).unwrap();
        let draft = serde_json::from_value(json!({"name":"clock","runtime":"rule","reads":{},
            "budget_ms":5000,"wake":{"period_ms":50,"limit":2},"result":{"read":"/event/index"}}))
        .unwrap();
        let saved = ctx.install(draft, None).await.unwrap();
        let binding: Revision = serde_json::from_value(saved["binding"].clone()).unwrap();
        ctx.change(binding.clone(), Change::Enable).await.unwrap();
        let loop_task = host.clone().supervise(engine.clone(), false);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let head = ctx.store.get(&binding).unwrap();
                if ctx.activity(&head).unwrap()["consumed"] == 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        loop_task.abort();
        let _ = loop_task.await;
        let head = ctx.store.get(&binding).unwrap();
        assert_eq!(head.sequence, 2);
        for n in 0..2 {
            let t = ctx
                .store
                .trace(&binding, &format!("wake:{}:{n}", head.epoch))
                .unwrap()
                .unwrap();
            assert_eq!(t.decision.result, n);
            assert_eq!(t.status, "passed");
        }
        assert!(read(root.path()).unwrap().is_empty());
        ctx.change(binding.clone(), Change::Release).await.unwrap();
        assert!(
            ctx.activity(&ctx.store.get(&binding).unwrap())
                .unwrap()
                .is_null()
        );
    }

    #[tokio::test]
    async fn a_committed_tick_recovered_after_another_edit_leaves_that_edit_due() {
        use engine::actions::Action;
        let root = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let host =
            super::super::prepare(&engine, "recovery".into(), root.path().to_owned()).unwrap();
        let ctx = host.context(&engine, None).unwrap();
        let uid = engine
            .act(
                Action::CreateRecord {
                    slug: None,
                    kind: nucleus::RecordKind::Plain,
                    head: "Watch".into(),
                    body: String::new(),
                    quantity: 1.,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        let draft = serde_json::from_value(json!({"name":"receipt","runtime":"rule",
            "reads":{"stock":{"owner":"protein","member":"record","subject":uid,"version":1}},
            "budget_ms":5000,"wake":{"period_ms":50,"limit":2,"changes":["stock"]},
            "result":{"read":"/event/index"}}))
        .unwrap();
        let saved = ctx.install(draft, None).await.unwrap();
        let binding: Revision = serde_json::from_value(saved["binding"].clone()).unwrap();
        ctx.change(binding.clone(), Change::Enable).await.unwrap();
        let path = ctx.store.schedule(&binding.uid);
        let mut before = archive::load::<Scheduled>(&path).unwrap().unwrap();
        let h=ctx.store.get(&binding).unwrap();
        let old=owners::sample(&engine, None, &h.draft).await.unwrap();
        before.next = 0;
        archive::write(&path, &before).unwrap();
        engine
            .act(
                Action::SetQuantity {
                    target: uid.clone(),
                    value: 2.,
                },
                None,
            )
            .await
            .unwrap();
        let mut alias=h.draft.clone();
        alias.reads.insert("alias".into(),alias.reads["stock"].clone());
        let frozen=owners::complete_sample(&engine,None,&alias,old.clone()).await.unwrap();
        assert_eq!(frozen["alias"],old["stock"]);
        assert_ne!(frozen["alias"],owners::sample(&engine,None,&alias).await.unwrap()["alias"]);
        let stale=decisions::Observation {epoch:h.epoch+1,at:now(),reads:old};
        assert!(ctx.invoke_observed(binding.clone(), "wake:other:0".into(), json!({}),
            false,None,Some(stale)).await.is_err());
        assert_eq!(ctx.store.get(&binding).unwrap().sequence,0);
        host.run_schedule(&engine, &before, &ReadBatch::default())
            .await
            .unwrap();
        let first = archive::load::<Scheduled>(&path).unwrap().unwrap();
        assert_eq!(first.consumed, 1);
        // Lose just the schedule checkpoint after recording the decision.
        archive::write(&path, &before).unwrap();
        engine
            .act(
                Action::SetQuantity {
                    target: uid,
                    value: 3.,
                },
                None,
            )
            .await
            .unwrap();
        host.run_schedule(&engine, &before, &ReadBatch::default())
            .await
            .unwrap();
        let mut recovered = archive::load::<Scheduled>(&path).unwrap().unwrap();
        assert_eq!(recovered.consumed, 1);
        assert_eq!(recovered.observed, first.observed);
        assert_eq!(ctx.store.get(&binding).unwrap().sequence, 1);
        recovered.next = 0;
        archive::write(&path, &recovered).unwrap();
        host.run_schedule(&engine, &recovered, &ReadBatch::default())
            .await
            .unwrap();
        let last = archive::load::<Scheduled>(&path).unwrap().unwrap();
        assert_eq!(last.consumed, 2);
        assert_ne!(last.observed, recovered.observed);
        assert_eq!(ctx.store.get(&binding).unwrap().sequence, 2);
        assert!(read(root.path()).unwrap().is_empty());
    }
}
