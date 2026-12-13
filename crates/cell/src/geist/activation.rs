//! Low-rate owner observations. The kernel's fixed-step loop remains the
//! clock for live physical controls. No client is mounted by a subscription.
use super::*;
use nucleus::geist::Wake;
use serde::{Deserialize, Serialize};
use std::time::Duration;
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
    #[serde(default)]
    error: Option<String>,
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
            wake,
            consumed: 0,
            error: None,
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
                items.insert(digest(&(&s.actor, &s.binding, s.epoch))?, s);
            }
        }
    }
    Ok(items)
}

impl Host {
    pub(crate) fn supervise(
        self: Arc<Self>,
        engine: Arc<Engine>,
        services: bool,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tasks = JoinSet::new();
            if services {
                let host = self.clone();
                let session = engine.clone();
                tasks.spawn(async move {
                    if let Err(e) = lab::recover_jobs(host, session).await {
                        tracing::warn!(%e,"Training jobs could not resume");
                    }
                    String::new()
                });
            }
            let mut running = std::collections::BTreeSet::new();
            let mut work = Fields::<Scheduled>::new();
            let mut changed = engine.watch_query_changes();
            let mut reload = true;
            let mut rescan = tokio::time::interval(Duration::from_secs(15));
            rescan.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            rescan.tick().await;
            loop {
                if reload {
                    let root = self.root.clone();
                    if let Ok(Ok(items)) = tokio::task::spawn_blocking(move || read(&root)).await {
                        work = items;
                    }
                    reload = false;
                }
                let time = now();
                let mut next = time.saturating_add(86_400_000);
                let mut assignments = Fields::<Vec<(String, Scheduled)>>::new();
                let capacity = 32usize.saturating_sub(running.len());
                if capacity > 0 {
                    let mut due = Vec::new();
                    for (key, s) in &mut work {
                        if running.contains(key) {
                            continue;
                        }
                        if s.next <= time {
                            due.push((key, s));
                        } else {
                            next = next.min(s.next);
                        }
                    }
                    // A slow full batch must not monopolize all future batches
                    // merely because its binding digests sort first.
                    due.sort_by_key(|(_, s)| s.next);
                    for (key, s) in due.into_iter().take(capacity) {
                        let Ok(id) = digest(&s.actor) else { continue };
                        assignments
                            .entry(id)
                            .or_default()
                            .push((key.clone(), s.clone()));
                        running.insert(key.clone());
                        s.next = time.saturating_add(i64::from(s.wake.period_ms));
                    }
                }
                for (_, batch) in assignments {
                    let host = self.clone();
                    let session = engine.clone();
                    tasks.spawn(async move {
                        let mut cache = Fields::new();
                        for (_, s) in &batch {
                            if let Err(e) = host.run_schedule(&session, s, &mut cache).await {
                                tracing::debug!(%e,"Deferred behavior activation");
                            }
                        }
                        batch
                            .into_iter()
                            .map(|(key, _)| key)
                            .collect::<Vec<_>>()
                            .join(",")
                    });
                }
                let delay =
                    Duration::from_millis(next.saturating_sub(now()).clamp(5, 86_400_000) as u64);
                tokio::select! {
                    _=self.changed.notified()=>reload=true,
                    _=rescan.tick(),if services=>reload=true,
                    _=tokio::time::sleep(delay),if !work.is_empty()=>{},
                    Ok(())=changed.changed(),if !work.is_empty()=>{
                        // Coalesce bursts from one transaction. The caller's
                        // minimum period still sets the earliest next decision.
                        for s in work.values_mut().filter(|s|!s.wake.changes.is_empty()){
                            s.next=s.next.min(now().saturating_add(50));
                        }
                    }
                    Some(result)=tasks.join_next()=>{
                        if let Ok(keys)=result{
                            for key in keys.split(',').filter(|k|!k.is_empty()){
                                running.remove(key);
                            }
                        }else{running.clear();reload=true;}
                    }
                }
            }
        })
    }

    async fn run_schedule(
        &self,
        engine: &Engine,
        entry: &Scheduled,
        cache: &mut Fields<Value>,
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
            || s.next > now()
            || h.pending.is_some()
        {
            return Ok(());
        }
        let next = now().saturating_add(i64::from(s.wake.period_ms));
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
            let mut reads = Fields::new();
            for name in &s.wake.changes {
                let call = h.draft.reads.get(name).ok_or("Missing reading")?;
                let key = digest(call)?;
                let value = match cache.get(&key) {
                    Some(v) => v.clone(),
                    None => {
                        let v = owners::read(engine, ctx.actor, call).await?;
                        if cache.len() < 128 {
                            cache.insert(key, v.clone());
                        }
                        v
                    }
                };
                reads.insert(name.clone(), value);
            }
            let observed = signature(&s.wake, &reads)?;
            if !s.wake.changes.is_empty() && observed == s.observed {
                return Ok(());
            }
            let event = json!({"kind":if s.wake.changes.is_empty(){"interval"}else{"change"},
                "index":s.consumed,"at_ms":s.next,"previous":s.observed,"observed":observed});
            ctx.invoke(s.binding.clone(), ticket, event, s.wake.review, None)
                .await?;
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
            if s.consumed >= s.wake.limit {
                self.changed.notify_one();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        host.run_schedule(&engine, &before, &mut Fields::new())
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
        host.run_schedule(&engine, &before, &mut Fields::new())
            .await
            .unwrap();
        let mut recovered = archive::load::<Scheduled>(&path).unwrap().unwrap();
        assert_eq!(recovered.consumed, 1);
        assert_eq!(recovered.observed, first.observed);
        assert_eq!(ctx.store.get(&binding).unwrap().sequence, 1);
        recovered.next = 0;
        archive::write(&path, &recovered).unwrap();
        host.run_schedule(&engine, &recovered, &mut Fields::new())
            .await
            .unwrap();
        let last = archive::load::<Scheduled>(&path).unwrap().unwrap();
        assert_eq!(last.consumed, 2);
        assert_ne!(last.observed, recovered.observed);
        assert_eq!(ctx.store.get(&binding).unwrap().sequence, 2);
        assert!(read(root.path()).unwrap().is_empty());
    }
}
