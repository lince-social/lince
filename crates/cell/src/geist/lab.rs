//! Training, site trials and imported policy verification cross the same
//! Laboratory worker boundary as an interactive experiment. A verified
//! numerical program can then reuse private scratch and immutable weights.
use super::*;
use lince_laboratory::geist::{
    control::{
        jobs::{Operation, Queue},
        model::Model,
        service::Endpoint,
        train::Example,
        worker::{ResultData, Task, dispatch},
    },
    goals, study, worker,
};
use lince_worker::{Cancel, Launcher};
use std::sync::{Mutex, Weak};
mod library;
#[cfg(test)]
mod logic;
mod lower;
mod prepared;
mod remote_jobs;
mod sites;
mod training;
pub(super) use training::recover_jobs;

pub(super) struct Resources {
    engine: Weak<Engine>,
    active: Arc<Mutex<Fields<training::Running>>>,
    prepared: Arc<prepared::Cache>,
    pages: Arc<Mutex<sites::Pages>>,
}

impl Resources {
    pub(super) fn new(engine: &Arc<Engine>) -> Self {
        Self {
            engine: Arc::downgrade(engine),
            active: Default::default(),
            prepared: Default::default(),
            pages: Default::default(),
        }
    }
}

impl Drop for Resources {
    fn drop(&mut self) {
        self.prepared.stop();
        for cancel in self
            .active
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
        {
            cancel.token.cancel();
        }
    }
}

struct Interrupt(Arc<Cancel>);
impl Drop for Interrupt {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Private {
    fn launcher(&self) -> Result<Launcher, String> {
        let dir = self.0.join("scratch");
        archive::private(&dir)?;
        Launcher::this_program(dir).map_err(error)
    }
    fn queue(&self) -> Result<Queue, String> {
        Queue::open(&self.0.join("jobs"))
    }
    fn save_model(&self, model: &Model) -> Result<String, String> {
        let id = digest(model)?;
        archive::write(&self.artifact(&id)?, model)?;
        Ok(id)
    }
    fn open_model(&self, id: &str) -> Result<Model, String> {
        let model: Model = archive::load(&self.artifact(id)?)?.ok_or("Missing artifact")?;
        if digest(&model)? != id {
            return Err("Artifact failed its content check".into());
        }
        Ok(model)
    }
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(Self, &Launcher, &Cancel) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let account = self.clone();
        let cancel = Arc::new(Cancel::new().map_err(error)?);
        let _interrupt = Interrupt(cancel.clone());
        tokio::task::spawn_blocking(move || {
            let launcher = account.launcher()?;
            work(account, &launcher, &cancel)
        })
        .await
        .map_err(error)?
    }
}

impl Context<'_> {
    pub(super) async fn numeric(
        &self,
        runtime: &Runtime,
        input: Vec<f64>,
        state: &[f64],
        ms: u32,
    ) -> Result<(Vec<f64>, Vec<f64>), String> {
        // Resolve the authorized endpoint before dispatch to the blocking pool.
        let endpoint = match runtime {
            Runtime::Model { .. } => return self.infer_numeric(runtime, input, state, ms).await,
            Runtime::Service { provider, .. } => Some(Endpoint::new(
                self.store.endpoint(provider)?,
                u64::from(ms),
            )?),
            _ => None,
        };
        let runtime = runtime.clone();
        self.store
            .run(move |_, _, cancel| match runtime {
                Runtime::Service { outputs, .. } => {
                    let service = endpoint.ok_or("Missing provider attachment")?;
                    let example = Example {
                        input,
                        episode: 0,
                        target: vec![],
                    };
                    let mut predictions =
                        service.predict(&[example], outputs.len(), || cancel.is_cancelled())?;
                    Ok((
                        predictions.pop().ok_or("Missing prediction")?.target,
                        vec![],
                    ))
                }
                _ => Err("Expected a numeric model".into()),
            })
            .await
    }

    pub(super) async fn model(&self, task: Value) -> Result<Value, String> {
        if let Some(query) = task.get("library") {
            if task.as_object().is_none_or(|fields| fields.len() != 1) {
                return Err("Use one library request".into());
            }
            let query = serde_json::from_value(query.clone()).map_err(error)?;
            let store = self.store.clone();
            return tokio::task::spawn_blocking(move || library::page(&store, query))
                .await
                .map_err(error)?;
        }
        self.engine
            .require_permission(self.actor, "record:update")
            .await
            .map_err(error)?;
        if let Some(runtime) = task.get("infer_artifact") {
            let runtime: Runtime = serde_json::from_value(runtime.clone()).map_err(error)?;
            let ms = task["budget_ms"].as_u64().unwrap_or(5000).clamp(1, 300000) as u32;
            self.store.runtime_key(&runtime)?;
            if task["retire"] == true {
                return self.retire_numeric(&runtime);
            }
            if task["prepare_only"] == true {
                return self.prepare_numeric(&runtime, ms).await;
            }
            let input: Vec<f64> = serde_json::from_value(task["input"].clone()).map_err(error)?;
            let state: Vec<f64> = serde_json::from_value(task["state"].clone()).map_err(error)?;
            return tokio::time::timeout(
                std::time::Duration::from_millis(ms.into()),
                self.numeric(&runtime, input, &state, ms),
            )
            .await
            .map_err(error)?
            .map(|v| json!(v));
        }
        let local = self.actor.is_none()
            && !bridge::connected()
            && engine::operation_origin::current_fiote().is_none();
        self.store.run(move |storage,launcher,cancel|{
            if let Some(spec)=task.get("controller") {
                return lower::controller(&storage,launcher,cancel,spec);
            }
            if let Some(spec)=task.get("study"){
                let study:study::Study=serde_json::from_value(spec.clone()).map_err(error)?;
                let directory=storage.0.join("studies");
                archive::private(&directory)?;
                return study.run(launcher,cancel,&directory,local);
            }
            if let Some(output)=task.get("study_output").and_then(Value::as_str) {
                return study::page(&storage.0.join("studies"),output,task["offset"].as_u64().unwrap_or(0),
                    usize::try_from(task["limit"].as_u64().unwrap_or(65536)).map_err(error)?);
            }
            if let Some(id)=task.get("export").and_then(Value::as_str) {
                return serde_json::from_slice(&storage.open_model(id)?.bytes()?).map_err(error);
            }
            if let Some(subject)=task.get("subject"){
                let subject:worker::Subject=serde_json::from_value(subject.clone()).map_err(error)?;
                let draft=if let Some(d)=task.get("draft"){serde_json::from_value(d.clone()).map_err(error)?}else{subject.draft()};
                let mut session=goals::Session::new(subject.resolve(draft.clone())?)?;
                let capture=worker::dispatch(launcher,&mut session,subject,draft,cancel)?;
                let id=digest(&capture)?;
                archive::write(&storage.0.join("experiments").join(&id),&capture)?;
                return Ok(json!({"experiment":id,"capture":capture}));
            }
            let mut mapping = None;
            let task=if let Some(spec)=task.get("transfer_job") {
                use lince_laboratory::geist::control::project::transfer;
                let id=spec["id"].as_str().ok_or("Choose an existing training job")?;
                let project=storage.queue()?.candidate(id,launcher,cancel)?;
                Task::Transfer(Box::new(transfer::Request {
                    source:transfer::Origin::Deployment(Box::new(project.deployment()?)),
                    target:serde_json::from_value(spec["target"].clone()).map_err(error)?,
                    options:serde_json::from_value(spec["options"].clone()).map_err(error)?,
                }))
            } else if let Some(id)=task.get("job").and_then(Value::as_str){
                let project=storage.queue()?.candidate(id,launcher,cancel)?;
                mapping=Some(library::Mapping::for_job(id, &project, &storage.queue()?)?);
                Task::Verify(project.model()?.clone())
            }else if let Some(rule)=task.get("rule").and_then(Value::as_str){
                let inputs=serde_json::from_value(task["inputs"].clone()).map_err(error)?;
                let outputs=serde_json::from_value(task["outputs"].clone()).map_err(error)?;
                Task::Verify(Model::rule(rule,inputs,outputs)?)
            }else{
                serde_json::from_value(task).map_err(error)?
            };
            let answer=dispatch(launcher,task,cancel)?;
            let candidate=match &answer.result {
                ResultData::Campaign(r)=>{
                    mapping=library::Mapping::campaign(r)?;
                    r.package.as_ref().map(|p|&p.deployment.model)
                },
                ResultData::Transfer(t)=>{
                    mapping=Some(library::Mapping::transferred(t)?);
                    Some(&t.package.deployment.model)
                },
                ResultData::OfflineRule(r)=>r.model.as_ref(),
                ResultData::Policy{model,..}=>Some(model),
                ResultData::Ppo(r)=>Some(&r.model),
                // A single epoch returns private fit state. Only a frozen
                // job that passed both input routes can enter the library.
                ResultData::Settling(_)=>None,
                ResultData::Latent(r)=>Some(&r.model),
                ResultData::Training(r)=>Some(&r.model),
                _=>None,
            };
            let artifact=if let Some(model)=candidate {
                let artifact=storage.save_model(model)?;
                library::register(&storage,&artifact,model,mapping)?;
                Some(artifact)
            } else { None };
            Ok(json!({"artifact":artifact,"source":answer.source,"enforcement":answer.enforcement,"result":answer.result}))
        }).await
    }
}

pub(super) fn describe(member: Option<String>) -> Result<Value, String> {
    let methods: Vec<_> = lince_laboratory::METHODS.iter().map(|m| m.name).collect();
    Ok(
        json!({"version":1,"owner":"laboratory","member":member,"members":["train","model","site","jobs","inspect","study","output","library","form","ports"],
        "logic":lince_laboratory::geist::logic::describe(),
        "controller":lower::describe(),
        "engineering":lince_laboratory::geist::engineering::document::describe(),
        "workers":methods,"study":{"method":"registered name","input":"text, byte array or {json: value}","parameters":"text, byte array or {json: value}","inline_json":"optional for JSON results up to 256 KiB","trust_local":false},"commands":training::commands(),"site":sites::commands()}),
    )
}

fn command(call: &Call) -> Result<Request, String> {
    if call.version != 1 || !call.part.is_empty() {
        return Err("Invalid Laboratory member".into());
    }
    match call.member.as_str() {
        "form" | "ports" => Err("Use a read for a private kernel observation".into()),
        "library" => Ok(Request::Model {
            task: json!({"library":if call.args.is_null(){json!({})}else{call.args.clone()}}),
        }),
        "train" => owners::training(call),
        "study" => Ok(Request::Model {
            task: json!({"study":call.args}),
        }),
        "output" => Ok(Request::Model {
            task: json!({"study_output":call.subject,"offset":call.args["offset"],"limit":call.args["limit"]}),
        }),
        "model" => Ok(Request::Model {
            task: call.args.clone(),
        }),
        "site" => Ok(Request::Site {
            branch: call.subject.clone(),
            operation: call.args.clone(),
        }),
        "jobs" => Ok(Request::Train {
            operation: json!("List"),
            provider: None,
        }),
        "inspect" => Ok(Request::Train {
            operation: json!({"Inspect":{"id":call.subject,"after":call.args.get("after").and_then(Value::as_u64).unwrap_or(0)}}),
            provider: None,
        }),
        _ => Err("Unknown Laboratory operation".into()),
    }
}

pub(super) fn check(call: &Call) -> Result<bool, String> {
    let request = command(call)?;
    super::training::check_arguments(&request)?;
    Ok(match request {
        Request::Train { ref operation, .. }
            if operation.get("Prepare").is_some() || operation.get("Wait").is_some() =>
        {
            false
        }
        Request::Train { operation, .. } => matches!(
            serde_json::from_value::<Operation>(operation).map_err(error)?,
            Operation::Delete { .. }
        ),
        Request::Model { ref task } if task.get("study").is_some() => {
            let study: study::Study =
                serde_json::from_value(task["study"].clone()).map_err(error)?;
            study.validate(true)?;
            task["study"]["trust_local"].as_bool().unwrap_or(false)
        }
        Request::Model { .. } => false,
        Request::Site { operation, .. } => sites::review(&operation)?,
        _ => return Err("Use a bounded Laboratory operation".into()),
    })
}

pub(super) async fn apply(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
    _ticket: &str,
) -> Result<Value, String> {
    engine.geist(actor, command(call)?).await.map_err(error)
}

pub(super) async fn discover(engine: &Engine, actor: Option<&str>) -> Result<Value, String> {
    engine
        .geist(
            actor,
            Request::Train {
                operation: json!("List"),
                provider: None,
            },
        )
        .await
        .map_err(error)
}

pub(super) async fn read(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<Value, String> {
    if matches!(call.member.as_str(),"form"|"ports") {
        use lince_laboratory::geist::logic;
        static CAPACITY:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(8);
        if call.version!=1 || !call.part.is_empty() || !call.subject.is_empty() {
            return Err("A kernel observation has no persistent subject or subpart".into());
        }
        engine.require_permission(actor,"record:read").await.map_err(error)?;
        if nucleus::json::encoded_len(&call.args).map_err(error)?>128<<10 {
            return Err("A kernel observation must fit in 128 KiB".into());
        }
        let permit=CAPACITY.try_acquire().map_err(|_|"All kernel observation slots are busy")?;
        let form=call.member=="form";
        let input=call.args.clone();
        let result=tokio::task::spawn_blocking(move|| {
            let _permit=permit;
            if form { logic::form(serde_json::from_value(input).map_err(error)?) }
            else { logic::ports(serde_json::from_value(input).map_err(error)?) }
        }).await.map_err(error)??;
        engine.require_permission(actor,"record:read").await.map_err(error)?;
        return Ok(result);
    }
    if !matches!(
        call.member.as_str(),
        "jobs" | "inspect" | "output" | "library"
    ) && !(call.member == "site" && sites::is_read(&call.args))
    {
        return Err("Select a Laboratory reading".into());
    }
    engine.geist(actor, command(call)?).await.map_err(error)
}
