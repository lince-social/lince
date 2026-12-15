use super::*;
use lince_laboratory::geist::control::{jobs, project::Project, store::Snapshot, train::Config, trial};
use nucleus::geist::Expr;
use serde::Deserialize;
mod authority;
mod arguments;
mod columns;
use crate::geist::training::{GRANT, Grant};
pub(super) use authority::Running;

pub(super) fn commands() -> Value {
    json!({"jobs":["Wait","Prepare","DescribeProvider","Create","CreateSettling","CreateForecast","CreateForecastLog","CaptureForecast","Forecast","TrainInForecast","Estimate","Enqueue","Start","Step","Pause","Resume","Cancel","Close","Fork","Inspect","List","Evaluate","Compare","Export","Offer","Delete"],
        "methods":["Demonstrations","FineTune","Rule","Sequence","Reward","Ppo","Settling","Latent","External","Provider"],
        "arguments":arguments::describe(),
        "config":Config::default(),"model":["Import","AdmitCampaign","Campaign","Transfer","transfer_job","OfflineRule","Verify","Infer","Profile",
            "Controller","controller","ComparePair","Measure","Preferences","Settling","EvaluateSettling","Latent","VerifyPlan","Compare","Record","Transitions","Evaluate","Label","Fit","Forecast","Ppo","job","export","subject","rule","study","study_output","infer_artifact","library"]})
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
    #[serde(default)]
    encoder: Option<Draft>,
    #[serde(default)]
    initial_artifact: Option<String>,
    config: Option<Config>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Demonstration {
    binding: Revision,
    ticket: String,
    episode: u64,
    #[serde(default)]
    inputs: Vec<Expr>,
    #[serde(default)]
    targets: Vec<Expr>,
    correction: Option<Vec<f64>>,
    mask: Option<Vec<bool>>,
    split: Option<lince_laboratory::geist::control::train::Split>,
    #[serde(default)]
    note: String,
}

// A project is round-tripped through an untrusted client. A digest carried in
// the project alone cannot prove which local decision the row came from.
// Keep one small private receipt for each distinct set of selected sources.
// Weights, notes and the original traces never go into this index.
fn receipt_key(p: &Project) -> Result<String, String> {
    digest(&(
        "recorded-examples/1",
        &p.sources,
        &p.config.masks,
        &p.config.splits,
        p.binding(),
        &p.snapshot()?.schema,
    ))
}

fn authenticate_sources(store: &Private, p: &Project) -> Result<(), String> {
    if p.sources.is_empty() {
        return Ok(());
    }
    let key = receipt_key(p)?;
    if archive::load::<String>(&store.0.join("recordings").join(&key))?.as_ref() != Some(&key) {
        return Err("Prepare recorded examples again under the original principal".into());
    }
    if let Some(revision) = p.sources.iter().find_map(|s|s.encoder.as_deref()) {
        if revision.len()!=64 || !revision.bytes().all(|b|b.is_ascii_hexdigit())
            || p.sources.iter().any(|s|s.encoder.as_deref()!=Some(revision))
        { return Err("Inconsistent observation encoder".into()); }
        let file=store.0.join("recordings").join("encoders").join(revision);
        let draft=archive::load::<Draft>(&file)?.ok_or("Private observation encoder is unavailable")?;
        if digest(&draft)?!=revision {return Err("Observation encoder changed".into());}
    }
    for source in &p.sources {
        if p.row_digest(source.row)? != source.row_digest {
            return Err("Recorded training data changed. Prepare it again".into());
        }
    }
    Ok(())
}

impl Prepare {
    fn project(mut self, store: &Private) -> Result<Value, String> {
        use lince_laboratory::geist::control::{project::ExampleSource, train::Loss};
        if self.demonstrations.len() > 65536 {
            return Err("Select at most 65536 recorded decisions per preparation".into());
        }
        let mut compiled = self.encoder.as_ref().map(|draft|
            columns::Columns::new(draft, &self.snapshot, self.demonstrations.len())
        ).transpose()?;
        let mut used = Fields::new();
        let mut sources = Vec::with_capacity(self.demonstrations.len());
        let mut config = self.config.take().unwrap_or_default();
        let masks = self.demonstrations.iter().any(|d| d.mask.is_some());
        if masks && (config.loss != Loss::CrossEntropy || !config.masks.is_empty()) {
            return Err("Use either row masks or configuration masks with cross entropy".into());
        }
        if masks {
            config.masks = self
                .rows
                .iter()
                .map(|r| vec![true; r.target.len()])
                .collect();
        }
        for d in &self.demonstrations {
            let trace = store
                .trace(&d.binding, &d.ticket)?
                .ok_or("Unknown demonstration")?;
            if trace.ephemeral {
                return Err("Recording was disabled on that activation".into());
            }
            match trace.status.as_str() {
                "committed" | "passed" => (),
                "declined" | "rejected" if d.correction.is_some() => (),
                _=>return Err("Choose a finished decision. A refused action requires an explicit corrected target".into()),
            }
            if d.note.len() > 4096 || d.correction.as_ref().is_some_and(|y| y.is_empty()) {
                return Err("Supply a nonempty correction and a note within 4096 bytes".into());
            }
            if let Some(split) = d.split
                && config
                    .splits
                    .insert(d.episode, split)
                    .is_some_and(|s| s != split)
            {
                return Err("A whole episode must stay in one cohort".into());
            }
            sources.push(ExampleSource {
                row: self.rows.len(),
                binding: d.binding.uid.clone(),
                revision: d.binding.revision,
                ticket: d.ticket.clone(),
                sequence: trace.sequence,
                issued_at_ms: trace.issued_at_ms,
                receipt: digest(&trace)?,
                encoder: compiled.as_ref().map(|v|v.revision.clone()),
                disposition: trace.status.clone(),
                corrected: d.correction.is_some(),
                note: d.note.clone(),
                row_digest: [0; 32],
            });
            let key = digest(&(&d.binding, &d.ticket))?;
            if used
                .insert(key, d.episode)
                .is_some_and(|previous| previous != d.episode)
            {
                return Err("A captured example cannot cross trajectory boundaries".into());
            }
            let encoded = compiled.as_mut().map(|v|v.row(&self.snapshot,d,&trace)).transpose()?;
            let mut frame = Frame::new(
                trace.reads,
                json!({"event":trace.event,"effects":trace.effects,
                "requested":trace.decision.actions,"result":trace.decision.result,
                "status":trace.status,"reason":trace.reason,"sequence":trace.sequence,"issued_at_ms":trace.issued_at_ms}),
                trace.memory,
            );
            frame.model(trace.outputs);
            let mut get = |expr: &Expr| nucleus::geist::numeric(&frame.eval(expr)?);
            let input = match encoded {
                Some(row) => row,
                None => d.inputs.iter().map(&mut get).collect::<Result<Vec<_>, _>>()?,
            };
            let target = match &d.correction {
                Some(corrected) => corrected.clone(),
                None => d
                    .targets
                    .iter()
                    .map(&mut get)
                    .collect::<Result<Vec<_>, _>>()?,
            };
            if masks {
                let mask = d.mask.clone().unwrap_or_else(|| vec![true; target.len()]);
                if mask.len() != target.len()
                    || !mask.iter().any(|&ok| ok)
                    || mask
                        .iter()
                        .zip(&target)
                        .any(|(&ok, &value)| !ok && value != 0.)
                {
                    return Err("A mask must allow a class and exclude no positive label".into());
                }
                config.masks.push(mask);
            }
            self.rows.push(Example {
                episode: d.episode,
                input,
                target,
            });
        }
        let mut project = jobs::starter(self.snapshot, self.period_ns, self.rows)?;
        if !config.splits.is_empty() {
            config.partitions(&project.rows)?;
        }
        project.assign(config)?;
        if let Some(artifact) = self.initial_artifact {
            let model = store.open_model(&artifact)?;
            project.install(model, format!("Initial dense policy {artifact}"))?;
            project.warm_start()?;
        }
        for mut source in sources {
            source.row_digest = project.row_digest(source.row)?;
            project.sources.push(source);
        }
        if !project.sources.is_empty() {
            let key = receipt_key(&project)?;
            if let (Some(revision), Some(draft)) = (compiled,self.encoder) {
                let path = store.0.join("recordings").join("encoders").join(revision.revision);
                if !path.exists() { archive::write(&path,&draft)?; }
            }
            archive::write(&store.0.join("recordings").join(&key), &key)?;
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
            let owner = GRANT.try_with(Clone::clone).ok();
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
                        owner: owner.clone(),
                    },
                )?;
            }
            let cancel = Arc::new(Cancel::new().map_err(error)?);
            let registration = authority::Registration::new(
                resources,
                &key,
                actor.clone(),
                owner.as_ref(),
                cancel.clone(),
            )?;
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
                tokio::spawn(async move {
                    let _lease = lease;
                    let _registration = registration;
                    let mut published = true;
                    let completed_job = id.clone();
                    let drive = async {
                        let mut first_block = true;
                        loop {
                            if cancel.is_cancelled() {
                                return Err("Training stopped at the last saved block".to_owned());
                            }
                            let host = engine.upgrade().ok_or("The Cell stopped")?;
                            host.require_permission(actor.as_deref(), "record:update")
                                .await
                                .map_err(error)?;
                            if let Some(owner) = &owner {
                                owner
                                    .ready(
                                        &store,
                                        &host,
                                        actor.as_deref(),
                                        first_block,
                                        Some(&|| cancel.is_cancelled()),
                                    )
                                    .await?;
                                first_block = false;
                            }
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
                                if summary["status"]=="Completed" && let Some(grant)=&owner
                                    && let Some(host)=engine.upgrade() {
                                    published = completion(&host, &store, actor.as_deref(),grant,&completed_job).await.is_ok();
                                }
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
                    if published { let _ = std::fs::remove_file(entry); }
                });
            } else if let Ok(summary)=&first {
                if summary["status"]=="Completed" && let Some(grant)=&owner {
                    completion(self.engine,&store,self.actor,grant,&id).await?;
                }
                let _ = std::fs::remove_file(entry);
            }
            return first;
        }
        let response = store
            .run(move |s, l, c| {
                if let Operation::Create { project, .. }
                | Operation::TrainInForecast { project, .. } = &op
                {
                    authenticate_sources(&s, project)?;
                }
                s.queue()?.execute(op, l, c, endpoint.as_ref())
            })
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
                token.token.cancel();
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<Grant>,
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

/// A completed job can be recovered between recording its terminal state and
/// removing the durable running entry. The inbox deduplicates this exact key.
async fn completion(engine:&Engine, store:&Private, actor:Option<&str>, grant:&Grant, job:&str)
    -> Result<(),String> {
    use nucleus::{geist::graph::Channel, karma::occurrence::EventKind};
    let Ok(h)=store.get(&grant.binding) else { return Ok(()) };
    if h.status!=Status::Enabled || h.epoch!=grant.epoch { return Ok(()); }
    let Runtime::Graph(g)=&h.draft.runtime else { return Ok(()) };
    let Some(Channel::Job{name})=&g.channel else { return Ok(()) };
    let source=digest(&("geist.completion.v2",job,&grant.binding,grant.epoch,&grant.ticket))?;
    if store::karma::events::host_event(&engine.store.pool,actor,EventKind::Job,name.as_str(),&source,
        nucleus::execution::now()).await.map_err(error)? {
        engine.notify_karma_deadline_change();
    }
    Ok(())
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
                if state["status"]=="Completed" && let Some(grant)=&job.owner {
                    completion(&engine,&ctx.store,actor,grant,&job.id).await?;
                }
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
            if let Some(owner) = job.owner {
                if owner
                    .ready(&ctx.store, &engine, actor, true, None)
                    .await
                    .is_err()
                {
                    ctx.train(json!({"Pause":{"id":job.id}}), None).await?;
                    return Ok(());
                }
                GRANT
                    .scope(
                        owner,
                        ctx.training(json!({"Step":{"id":job.id}}), job.provider, true),
                    )
                    .await?;
            } else {
                ctx.training(json!({"Step":{"id":job.id}}), job.provider, true)
                    .await?;
            }
            Ok::<_, String>(())
        }
        .await;
        if let Err(e) = resume {
            tracing::warn!(%e,"A saved job could not resume");
        }
    }
    Ok(())
}
