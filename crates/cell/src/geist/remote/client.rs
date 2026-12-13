//! A private worker receives selected data and one job cursor. No account,
//! binding, Rule, conversation grant or deployment secret crosses the socket.
use super::*;
use crate::geist::training::{GRANT, Grant};
use std::{
    path::Path,
    sync::{Mutex, Weak},
    time::Duration,
};
use tokio::sync::watch;

const LIMIT: usize = 32;
const PING: Duration = Duration::from_secs(2);

pub(in crate::geist) struct Resources {
    engine: Weak<Engine>,
    live: Arc<Mutex<Fields<Live>>>,
}

struct Live {
    actor: Option<String>,
    binding: Option<Revision>,
    stop: watch::Sender<bool>,
}

impl Resources {
    pub(in crate::geist) fn new(engine: &Arc<Engine>) -> Self {
        Self {
            engine: Arc::downgrade(engine),
            live: Default::default(),
        }
    }
    pub(in crate::geist) fn retire(&self, actor: Option<&str>, binding: &Revision) {
        for item in self.live.lock().unwrap_or_else(|e| e.into_inner()).values() {
            if item.actor.as_deref() == actor && item.binding.as_ref() == Some(binding) {
                item.stop.send_replace(true);
            }
        }
    }
}

impl Drop for Resources {
    fn drop(&mut self) {
        for item in self.live.lock().unwrap_or_else(|e| e.into_inner()).values() {
            item.stop.send_replace(true);
        }
    }
}

pub(in crate::geist) async fn send(
    store: &Private,
    mut work: Value,
    block: Option<&Block>,
    expected: Option<&str>,
) -> Result<Value, String> {
    let pin = store.provider_key("laboratory")?;
    if expected.is_some_and(|p| p != pin) {
        return Err("The selected worker was replaced".into());
    }
    let nonce = nucleus::new_uid("bridge");
    strip_project_sources(&mut work);
    let mut payload =
        json!({"version":VERSION,"nonce":nonce,"channel":store.channel()?,"block":block});
    payload["work"] = work;
    let path = store.endpoint("laboratory")?;
    if store.provider_key("laboratory")? != pin {
        return Err("Worker changed before dispatch".into());
    }
    let response =
        tokio::time::timeout(Duration::from_secs(300), providers::exchange(path, payload))
            .await
            .map_err(error)??;
    if response["version"] != VERSION
        || response["nonce"] != nonce
        || store.provider_key("laboratory")? != pin
    {
        return Err("Stale or incompatible Laboratory response".into());
    }
    if let Some(reason) = response["error"].as_str() {
        return Err(reason.to_owned());
    }
    response
        .get("result")
        .cloned()
        .ok_or("Missing worker result".into())
}

#[derive(Serialize, Deserialize)]
struct Run {
    actor: Option<String>,
    job: String,
    provider: Option<String>,
    channel: String,
    block: Block,
    parent: Option<Grant>,
    recover_until: i64,
}

impl Run {
    fn key(&self) -> Result<String, String> {
        digest(&(&self.actor, &self.job))
    }
    fn file(&self, store: &Private) -> Result<PathBuf, String> {
        Ok(store.0.join("remote-jobs").join(self.key()?))
    }
    async fn command(&self, store: &Private, action: &str) -> Result<Value, String> {
        let step = matches!(action, "Step" | "Start" | "Resume");
        let args = if action == "Inspect" {
            json!({"id":self.job,"after":self.block.cursor})
        } else {
            json!({"id":self.job})
        };
        let payload = json!({"do":"train","operation":{(action):args},
            "provider":if step{self.provider.as_deref()}else{None}});
        send(store, payload, Some(&self.block), Some(&self.channel)).await
    }
}

struct Driver {
    engine: Weak<Engine>,
    live: Arc<Mutex<Fields<Live>>>,
    key: String,
    stop: watch::Receiver<bool>,
    store: Private,
    file: PathBuf,
    _lease: std::fs::File,
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

impl Driver {
    fn claim(resources: &Resources, store: &Private, run: &Run) -> Result<Self, String> {
        let key = run.key()?;
        let file = run.file(store)?;
        let lease = store.lock(&format!("remote-driver/{key}"))?;
        let (stop, receiver) = watch::channel(false);
        let mut live = resources.live.lock().unwrap_or_else(|e| e.into_inner());
        if live.len() >= LIMIT || live.contains_key(&key) {
            return Err("Remote training capacity exhausted or job already running".into());
        }
        live.insert(
            key.clone(),
            Live {
                actor: run.actor.clone(),
                binding: run.parent.as_ref().map(|g| g.binding.clone()),
                stop,
            },
        );
        Ok(Self {
            engine: resources.engine.clone(),
            live: resources.live.clone(),
            key,
            stop: receiver,
            store: store.clone(),
            file,
            _lease: lease,
        })
    }

    async fn principal(&self, run: &Run) -> Result<Arc<Engine>, String> {
        if *self.stop.borrow() || self.store.provider_key("laboratory")? != run.channel {
            return Err("Remote training was withdrawn".into());
        }
        let engine = self.engine.upgrade().ok_or("The Cell closed")?;
        let actor = run.actor.as_deref();
        if let Some(uid) = actor
            && !store::people::is_active(&engine.store.pool, uid)
                .await
                .map_err(error)?
        {
            return Err("Inactive training principal".into());
        }
        engine
            .require_permission(actor, "record:read")
            .await
            .map_err(error)?;
        engine
            .require_permission(actor, "record:update")
            .await
            .map_err(error)?;
        if let Some(parent) = &run.parent {
            let current = self.store.get(&parent.binding)?;
            if current.epoch != parent.epoch || current.status != Status::Enabled {
                return Err("The parent activation ended".into());
            }
        }
        Ok(engine)
    }

    async fn authorized(&self, run: &Run, first: bool) -> Result<(), String> {
        let engine = self.principal(run).await?;
        if let Some(parent) = &run.parent {
            parent
                .ready(
                    &self.store,
                    &engine,
                    run.actor.as_deref(),
                    first,
                    Some(&|| *self.stop.borrow()),
                )
                .await?;
        }
        Ok(())
    }

    async fn pause(&self, run: &Run) {
        // No fallback endpoint. If the pinned socket is gone the worker's
        // own idle guard pauses the last checkpoint independently.
        if tokio::time::timeout(PING, run.command(&self.store, "Pause"))
            .await
            .is_ok_and(|r| r.is_ok())
        {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    async fn submit(&self, run: &Run, action: &str) -> Result<Value, String> {
        let mut stop = self.stop.clone();
        let revoked = async {
            loop {
                tokio::select! {
                    _=stop.changed()=>break,
                    _=tokio::time::sleep(PING)=>{
                        if action=="Step" {
                            if self.authorized(run,false).await.is_err(){break}
                        } else if self.principal(run).await.is_err(){break}
                    },
                }
            }
        };
        tokio::select! {
            biased;
            _=revoked=>Err("Training authorization ended".into()),
            value=run.command(&self.store,action)=>value,
        }
    }

    async fn monitor(self, mut run: Run, mut state: Option<Value>, recovery: bool) {
        let mut first = true;
        loop {
            if let Err(reason) = self.authorized(&run, first).await {
                tracing::debug!(%reason,"Withdrawing private training");
                self.pause(&run).await;
                return;
            }
            // A lost response is never retried as a mutation. Read the
            // original instance and adopt only its acknowledged cursor.
            let reply = match state.take() {
                Some(value) => value,
                None => match tokio::time::timeout(
                    Duration::from_secs(5),
                    run.command(&self.store, "Inspect"),
                )
                .await
                {
                    Ok(Ok(v)) => v,
                    _ => return, // leave the marker for a bounded later scan
                },
            };
            if reply["id"] != run.job || reply["status"] != "Running" {
                let _ = std::fs::remove_file(&self.file);
                return;
            }
            if first && recovery && reply["lifetime"] != "Persistent" {
                self.pause(&run).await;
                return;
            }
            let Some(cursor) = reply["cursor"].as_u64() else {
                self.pause(&run).await;
                return;
            };
            if cursor < run.block.cursor
                || (!first && cursor == run.block.cursor)
                || reply["flight"] == true
            {
                self.pause(&run).await;
                return;
            }
            run.block.cursor = cursor;
            run.recover_until = now().saturating_add(360_000);
            if archive::write(&self.file, &run).is_err() {
                self.pause(&run).await;
                return;
            }
            first = false;
            match self.submit(&run, "Step").await {
                Ok(v) => state = Some(v),
                Err(_) if self.authorized(&run, false).await.is_err() => {
                    self.pause(&run).await;
                    return;
                }
                Err(_) => return,
            }
        }
    }
}

pub(in crate::geist) async fn begin(
    resources: &Resources,
    store: &Private,
    actor: Option<&str>,
    operation: &Value,
    provider: Option<String>,
    pin: String,
) -> Result<Value, String> {
    let object = operation
        .as_object()
        .filter(|o| o.len() == 1)
        .ok_or("Choose one training operation")?;
    let (action, args) = object.iter().next().ok_or("Missing operation")?;
    let job = args["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .ok_or("Choose a training job")?
        .to_owned();
    if !matches!(action.as_str(), "Start" | "Resume" | "Step")
        || args.as_object().is_none_or(|a| a.len() != 1)
    {
        return Err("Choose an exact training job operation".into());
    }
    let mut run = Run {
        actor: actor.map(str::to_owned),
        job,
        provider,
        channel: pin,
        block: Block {
            instance: nucleus::new_uid("run"),
            cursor: 0,
        },
        parent: GRANT.try_with(Clone::clone).ok(),
        recover_until: now().saturating_add(360_000),
    };
    let driver = Driver::claim(resources, store, &run)?;
    if action == "Step" {
        let prior: Run = archive::load(&driver.file)?.ok_or("Start the selected job first")?;
        if prior.actor != run.actor
            || prior.job != run.job
            || prior.channel != run.channel
            || prior.provider != run.provider
            || run.parent.is_some()
            || prior.parent.is_some()
        {
            return Err("A training block belongs to another activation".into());
        }
        driver.authorized(&prior, true).await?;
        let state = prior.command(store, "Inspect").await?;
        if state["status"] != "Running" {
            return Ok(state);
        }
        run = prior;
        run.block.cursor = state["cursor"].as_u64().ok_or("Missing training cursor")?;
    } else {
        let state = send(
            store,
            json!({"do":"train","operation":{"Inspect":{"id":run.job,"after":0}}}),
            None,
            Some(&run.channel),
        )
        .await?;
        if !matches!(
            (action.as_str(), state["status"].as_str()),
            ("Start", Some("Draft" | "Queued")) | ("Resume", Some("Paused" | "Failed"))
        ) {
            return Err("The job is not ready for that transition".into());
        }
        run.block.cursor = state["cursor"].as_u64().ok_or("Missing training cursor")?;
    }
    driver.principal(&run).await?;
    archive::write(&driver.file, &run)?;
    let response = driver.submit(&run, action).await?;
    if response["id"] != run.job {
        return Err("A different job replied".into());
    }
    if response["status"] == "Running" {
        tokio::spawn(driver.monitor(run, Some(response.clone()), false));
    } else {
        let _ = std::fs::remove_file(&driver.file);
    }
    Ok(response)
}

fn pending(root: &Path) -> Result<Vec<(PathBuf, Run)>, String> {
    if !root.is_dir() {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for principal in std::fs::read_dir(root).map_err(error)? {
        let dir = principal.map_err(error)?.path().join("remote-jobs");
        if !dir.is_dir() {
            continue;
        }
        for item in std::fs::read_dir(dir).map_err(error)? {
            let path = item.map_err(error)?.path();
            if let Ok(Some(run)) = archive::load::<Run>(&path) {
                out.push((path, run));
                if out.len() >= 512 {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

pub(in crate::geist) async fn recover(resources: &Resources, root: PathBuf) -> Result<(), String> {
    let entries = tokio::task::spawn_blocking(move || pending(&root).map(|e| (root, e)))
        .await
        .map_err(error)??;
    let (root, jobs) = entries;
    for (path, job) in jobs {
        let store = Private::new(&root, job.actor.as_deref())?;
        if job.file(&store)? != path {
            continue;
        }
        let Ok(driver) = Driver::claim(resources, &store, &job) else {
            continue;
        };
        // A manual restart might have replaced this file after enumeration.
        let Some(latest) = archive::load::<Run>(&path)? else {
            continue;
        };
        if latest.block.instance != job.block.instance {
            continue;
        }
        if latest.recover_until < now() {
            // Remote execution never advances without a caller. Close stale
            // markers after the maximum block and idle windows have elapsed.
            let _ = std::fs::remove_file(&path);
            continue;
        }
        tokio::spawn(driver.monitor(latest, None, true));
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[path = "client_tests.rs"]
mod tests;
