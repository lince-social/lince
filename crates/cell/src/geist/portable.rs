//! A client without the confined worker delegates only laboratory work over
//! an operator-attached private channel. Model bytes stay on the worker host.
use super::*;

pub(super) use remote::client::Resources;

pub(super) fn is_kernel(call:&Call)->bool {
    call.owner=="laboratory" && matches!(call.member.as_str(),"form"|"ports")
}

pub(super) async fn recover_jobs(host: Arc<Host>, _engine: Arc<Engine>) -> Result<(), String> {
    loop {
        if let Err(reason) = remote::client::recover(&host.resources, host.root.clone()).await {
            tracing::warn!(%reason,"The private training cursor could not be read");
        }
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
    }
}

impl Context<'_> {
    pub(super) async fn kernel(&self, call:Call) -> Result<Value,String> {
        call.validate()?;
        if !is_kernel(&call) || call.version!=1 || !call.subject.is_empty() || !call.part.is_empty()
            || nucleus::json::encoded_len(&call.args).map_err(error)?>128<<10 {
            return Err("Select an isolated kernel observation up to 128 KiB".into());
        }
        self.engine.require_permission(self.actor,"record:read").await.map_err(error)?;
        let pin=self.worker_pin()?;
        let value=remote::client::send(&self.store,json!({"do":"read","call":call}),None,Some(&pin)).await?;
        self.engine.require_permission(self.actor,"record:read").await.map_err(error)?;
        if self.worker_pin()?!=pin || nucleus::json::encoded_len(&value).map_err(error)?>4<<20 {
            return Err("The attached worker changed or its reply exceeds the observation limit".into());
        }
        Ok(value)
    }

    fn worker_pin(&self) -> Result<String, String> {
        let pin = self.store.provider_key("laboratory")?;
        if let Ok(owner) = training::GRANT.try_with(Clone::clone) {
            let head = self.store.get(&owner.binding)?;
            if head.epoch != owner.epoch
                || head.status != Status::Enabled
                || head.grant.as_ref() != Some(&self.grant_key(&head.draft)?)
            {
                return Err("The binding or its worker changed before dispatch".into());
            }
        }
        Ok(pin)
    }

    pub(super) async fn worker(&self, payload: Value) -> Result<Value, String> {
        let library = payload["do"] == "model"
            && payload["task"]
                .as_object()
                .is_some_and(|o| o.len() == 1 && o.contains_key("library"));
        if !library
            && payload["do"] != "describe"
            && !matches!(payload["operation"].as_str(), Some("List"))
        {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
        }
        if payload.pointer("/task/study/trust_local") == Some(&Value::Bool(true)) {
            return Err("Select confined execution on the worker host".into());
        }
        let pin = self.worker_pin()?;
        remote::client::send(&self.store, payload, None, Some(&pin)).await
    }
    pub(super) async fn train(
        &self,
        operation: Value,
        provider: Option<String>,
    ) -> Result<Value, String> {
        if ["Start", "Resume", "Step"]
            .iter()
            .any(|k| operation.get(*k).is_some())
        {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
            return remote::client::begin(
                &self.host.resources,
                &self.store,
                self.actor,
                &operation,
                provider,
                self.worker_pin()?,
            )
            .await;
        }
        let operation = if operation.pointer("/Prepare/demonstrations").is_some() {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
            let store = self.store.clone();
            tokio::task::spawn_blocking(move || remote::examples::project(&store, operation))
                .await
                .map_err(error)??
        } else {
            operation
        };
        self.worker(json!({"do":"train","operation":operation,"provider":provider}))
            .await
    }
    pub(super) async fn model(&self, task: Value) -> Result<Value, String> {
        self.worker(json!({"do":"model","task":task})).await
    }
    pub(super) async fn site(&self, branch: String, operation: Value) -> Result<Value, String> {
        self.worker(json!({"do":"site","branch":branch,"operation":operation}))
            .await
    }
    pub(super) async fn numeric(
        &self,
        runtime: &Runtime,
        input: Vec<f64>,
        state: &[f64],
        ms: u32,
    ) -> Result<(Vec<f64>, Vec<f64>), String> {
        let value=self.worker(json!({"do":"model","task":{"infer_artifact":runtime,"input":input,"state":state,"budget_ms":ms}})).await?;
        serde_json::from_value(value).map_err(error)
    }
}

pub(super) fn describe(member: Option<String>) -> Result<Value, String> {
    Ok(
        json!({"version":1,"owner":"laboratory","member":member,"connection":"laboratory",
        "members":["train","model","site","jobs","inspect","study","output","library","form","ports"],"transport":"private-worker",
        "bridge_version":remote::VERSION,"training":{"cursor":"per block","remote_autonomy":false}}),
    )
}
fn command(call: &Call) -> Result<Request, String> {
    if call.version != 1 || !call.part.is_empty() {
        return Err("Refresh the Laboratory offer".into());
    }
    match call.member.as_str() {
        "library" => Ok(Request::Model {
            task: json!({"library":if call.args.is_null(){json!({})}else{call.args.clone()}}),
        }),
        "train" => owners::training(call),
        "jobs" => Ok(Request::Train {
            operation: json!("List"),
            provider: None,
        }),
        "inspect" => Ok(Request::Train {
            operation: json!({"Inspect":{"id":call.subject,"after":call.args["after"].as_u64().unwrap_or(0)}}),
            provider: None,
        }),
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
        _ => Err("Select a Laboratory operation".into()),
    }
}

pub(super) fn check(call: &Call) -> Result<bool, String> {
    super::training::check_arguments(&command(call)?)?;
    Ok(true)
}
pub(super) async fn read(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<Value, String> {
    if is_kernel(call) {
        return engine.geist(actor,Request::Read{call:call.clone()}).await.map_err(error);
    }
    if !matches!(
        call.member.as_str(),
        "jobs" | "inspect" | "output" | "library"
    ) && !(call.member == "site"
        && matches!(call.args["do"].as_str(), Some("inspect" | "example")))
    {
        return Err("Select a Laboratory reading".into());
    }
    engine.geist(actor, command(call)?).await.map_err(error)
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
