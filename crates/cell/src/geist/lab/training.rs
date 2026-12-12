use super::*;
use lince_laboratory::geist::control::{jobs, store::Snapshot, train::Config};
use nucleus::geist::Expr;
use serde::Deserialize;

pub(super) fn commands() -> Value {
    json!({"jobs":["Wait","Prepare","DescribeProvider","Create","CreateForecast","Forecast","TrainInForecast","Estimate","Enqueue","Start","Step","Pause","Resume","Cancel","Close","Fork","Inspect","List","Evaluate","Compare","Export","Offer","Delete"],
        "methods":["Demonstrations","FineTune","Rule","Sequence","Reward","Ppo","Latent","External","Provider"],
        "config":Config::default(),"model":["Import","Verify","Infer","Profile","ComparePair","Measure","Preferences","Latent","VerifyPlan","Compare","Record","Transitions","Evaluate","Label","Fit","Forecast","Ppo","job","export","subject","rule","study","study_output","infer_artifact"]})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepare {
    snapshot: Snapshot,
    period_ns: u64,
    #[serde(default)]
    rows: Vec<Example>,
    #[serde(default)]
    demonstrations: Vec<Demonstration>,
    config: Option<Config>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Demonstration {
    binding: Revision,
    ticket: String,
    episode: u64,
    inputs: Vec<Expr>,
    targets: Vec<Expr>,
}

impl Prepare {
    fn project(mut self, store: &Private) -> Result<Value, String> {
        let mut used = Fields::new();
        for d in &self.demonstrations {
            let trace = store
                .trace(&d.binding, &d.ticket)?
                .ok_or("Unknown demonstration")?;
            if !matches!(trace.status.as_str(), "committed" | "passed") {
                return Err("Use an accepted observation or supply an explicit correction".into());
            }
            let key = digest(&(&d.binding, &d.ticket))?;
            if used
                .insert(key, d.episode)
                .is_some_and(|previous| previous != d.episode)
            {
                return Err("A captured example cannot cross trajectory boundaries".into());
            }
            let mut frame = Frame::new(
                trace.reads,
                json!({"event":trace.event,"effects":trace.effects,
                "requested":trace.decision.actions,"result":trace.decision.result}),
                trace.memory,
            );
            frame.model(trace.outputs);
            let mut get = |expr: &Expr| nucleus::geist::numeric(&frame.eval(expr)?);
            let input = d
                .inputs
                .iter()
                .map(&mut get)
                .collect::<Result<Vec<_>, _>>()?;
            let target = d
                .targets
                .iter()
                .map(&mut get)
                .collect::<Result<Vec<_>, _>>()?;
            self.rows.push(Example {
                episode: d.episode,
                input,
                target,
            });
        }
        let mut project = jobs::starter(self.snapshot, self.period_ns, self.rows)?;
        if let Some(config) = self.config {
            project.assign(config)?;
        }
        serde_json::to_value(project).map_err(error)
    }
}

impl Context<'_> {
    pub(in crate::geist) async fn train(
        &self,
        operation: Value,
        provider: Option<String>,
    ) -> Result<Value, String> {
        self.training(operation, provider, false).await
    }

    async fn training(
        &self,
        operation: Value,
        provider: Option<String>,
        recover: bool,
    ) -> Result<Value, String> {
        let store = self.store.clone();
        if let Some(wait) = operation.get("Wait") {
            let id = wait["id"]
                .as_str()
                .ok_or("Choose a job to wait for")?
                .to_owned();
            let ms = wait["timeout_ms"]
                .as_u64()
                .unwrap_or(300000)
                .clamp(1, 300000);
            let until = tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
            return self.wait_for_job(id, until).await;
        }
        if let Some(prepare) = operation.get("Prepare") {
            let prep: Prepare = serde_json::from_value(prepare.clone()).map_err(error)?;
            return tokio::task::spawn_blocking(move || prep.project(&store))
                .await
                .map_err(error)?;
        }
        let op: Operation = serde_json::from_value(operation).map_err(error)?;
        if !matches!(
            op,
            Operation::List
                | Operation::Inspect { .. }
                | Operation::Estimate { .. }
                | Operation::Offer { .. }
                | Operation::Export { .. }
        ) {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
        }
        let resources = &self.host.resources;
        let start = match &op {
            Operation::Start { id } | Operation::Resume { id } => Some(id.clone()),
            Operation::Step { id } if recover => Some(id.clone()),
            _ => None,
        };
        let stop = match &op {
            Operation::Pause { id } | Operation::Cancel { id } | Operation::Close { id } => {
                Some(id.clone())
            }
            _ => None,
        };
        let path = provider
            .as_deref()
            .map(|name| store.endpoint(name))
            .transpose()?;
        let endpoint = path
            .clone()
            .map(|p| Endpoint::new(p, 300_000))
            .transpose()?;
        if let Some(id) = start {
            let key = digest(&(self.actor, &id))?;
            let lease = store.lock(&format!("job/{key}"))?;
            let actor = self.actor.map(str::to_owned);
            let entry = store.0.join("running").join(&key);
            let grant = provider
                .as_deref()
                .map(|name| store.provider_key(name))
                .transpose()?;
            if !recover {
                archive::write(
                    &entry,
                    &ActiveJob {
                        id: id.clone(),
                        actor: actor.clone(),
                        provider: provider.clone(),
                        grant: grant.clone(),
                    },
                )?;
            }
            let cancel = Arc::new(Cancel::new().map_err(error)?);
            {
                let mut runs = resources.active.lock().unwrap_or_else(|e| e.into_inner());
                if runs.contains_key(&key) {
                    return Err("Job already running".into());
                }
                runs.insert(key.clone(), cancel.clone());
            }
            let engine = resources.engine.clone();
            let token = cancel.clone();
            let runner = store.clone();
            let first = tokio::task::spawn_blocking(move || {
                runner
                    .queue()?
                    .execute(op, &runner.launcher()?, &token, endpoint.as_ref())
            })
            .await
            .map_err(error)
            .and_then(|x| x);
            if first.as_ref().is_ok_and(|v| v["status"] == "Running") {
                let manager = resources.active.clone();
                tokio::spawn(async move {
                    let _lease = lease;
                    let drive = async {
                        loop {
                            if cancel.is_cancelled() {
                                break;
                            }
                            let host = engine.upgrade().ok_or("The Cell stopped")?;
                            host.require_permission(actor.as_deref(), "record:update")
                                .await
                                .map_err(error)?;
                            if provider
                                .as_deref()
                                .map(|n| store.provider_key(n))
                                .transpose()?
                                != grant
                            {
                                return Err("Training provider was withdrawn".to_string());
                            }
                            drop(host);
                            let storage = store.clone();
                            let id = id.clone();
                            let token = cancel.clone();
                            let socket = path.clone();
                            let summary = tokio::task::spawn_blocking(move || {
                                let endpoint =
                                    socket.map(|p| Endpoint::new(p, 300_000)).transpose()?;
                                storage.queue()?.execute(
                                    Operation::Step { id },
                                    &storage.launcher()?,
                                    &token,
                                    endpoint.as_ref(),
                                )
                            })
                            .await
                            .map_err(error)??;
                            if summary["status"] != "Running" {
                                break;
                            }
                        }
                        Ok::<_, String>(())
                    }
                    .await;
                    if let Err(reason) = drive {
                        tracing::warn!(%reason,"Training stopped at a saved boundary");
                        let _ = store
                            .run(move |s, l, c| {
                                s.queue()?.execute(Operation::Pause { id }, l, c, None)
                            })
                            .await;
                    }
                    let _ = std::fs::remove_file(entry);
                    manager
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&key);
                });
            } else {
                if first.is_ok() {
                    let _ = std::fs::remove_file(entry);
                }
                resources
                    .active
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&key);
            }
            return first;
        }
        let response = store
            .run(move |s, l, c| s.queue()?.execute(op, l, c, endpoint.as_ref()))
            .await?;
        if let Some(id) = stop
            && response["status"] != "Running"
        {
            let key = digest(&(self.actor, id))?;
            if let Some(token) = resources
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
            {
                token.cancel();
            }
        }
        Ok(response)
    }
}

#[derive(serde::Serialize, Deserialize)]
struct ActiveJob {
    id: String,
    actor: Option<String>,
    provider: Option<String>,
    grant: Option<String>,
}

impl Context<'_> {
    async fn wait_for_job(&self, id: String, until: tokio::time::Instant) -> Result<Value, String> {
        let mut cursor = 0;
        loop {
            let op = Operation::Inspect {
                id: id.clone(),
                after: cursor,
            };
            let state = self
                .store
                .run(move |s, l, c| s.queue()?.execute(op, l, c, None))
                .await?;
            if state["status"] != "Running" || tokio::time::Instant::now() >= until {
                return Ok(state);
            }
            cursor = state["cursor"].as_u64().unwrap_or_default();
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
}

fn interrupted(root: PathBuf) -> Result<Vec<(PathBuf, ActiveJob)>, String> {
    let mut result = vec![];
    if !root.try_exists().map_err(error)? {
        return Ok(result);
    }
    for principal in std::fs::read_dir(root).map_err(error)? {
        let dir = principal.map_err(error)?.path().join("running");
        if !dir.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(dir).map_err(error)? {
            let path = entry.map_err(error)?.path();
            if let Ok(Some(job)) = archive::load::<ActiveJob>(&path) {
                result.push((path, job));
            }
        }
    }
    Ok(result)
}

pub(in crate::geist) async fn recover_jobs(
    host: Arc<Host>,
    engine: Arc<Engine>,
) -> Result<(), String> {
    let root = host.root.clone();
    let jobs = tokio::task::spawn_blocking(move || interrupted(root))
        .await
        .map_err(error)??;
    for (path, job) in jobs {
        let resume = async {
            let actor = job.actor.as_deref();
            let ctx = host.context(&engine, actor)?;
            let key = digest(&(actor, &job.id))?;
            if path != ctx.store.0.join("running").join(&key) {
                return Err("Invalid job owner".to_owned());
            }
            if let Some(uid) = actor
                && !store::people::is_active(&engine.store.pool, uid)
                    .await
                    .map_err(error)?
            {
                return Err("Training principal inactive".into());
            }
            engine
                .require_permission(actor, "record:update")
                .await
                .map_err(error)?;
            let id = job.id.clone();
            let state = ctx
                .store
                .run(move |s, l, c| {
                    s.queue()?
                        .execute(Operation::Inspect { id, after: 0 }, l, c, None)
                })
                .await?;
            if state["status"] != "Running" {
                let _ = std::fs::remove_file(path);
                return Ok(());
            }
            if state["lifetime"] != "Persistent"
                || job
                    .provider
                    .as_deref()
                    .map(|p| ctx.store.provider_key(p))
                    .transpose()
                    != Ok(job.grant)
            {
                ctx.train(json!({"Pause":{"id":job.id}}), None).await?;
                return Ok(());
            }
            ctx.training(json!({"Step":{"id":job.id}}), job.provider, true)
                .await?;
            Ok::<_, String>(())
        }
        .await;
        if let Err(e) = resume {
            tracing::warn!(%e,"A saved job could not resume");
        }
    }
    Ok(())
}
