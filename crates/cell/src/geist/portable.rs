//! A client without the confined worker delegates only laboratory work over
//! an operator-attached private channel. Model bytes stay on the worker host.
use super::*;

pub(super) struct Resources;
impl Resources {
    pub(super) fn new(_: &Arc<Engine>) -> Self {
        Self
    }
}

impl Context<'_> {
    pub(super) async fn worker(&self, payload: Value) -> Result<Value, String> {
        let _resources = &self.host.resources;
        if payload["do"] != "describe" && !matches!(payload["operation"].as_str(), Some("List")) {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
        }
        if payload.pointer("/task/study/trust_local") == Some(&Value::Bool(true)) {
            return Err("Select confined execution on the worker host".into());
        }
        let path = self.store.endpoint("laboratory")?;
        let nonce = nucleus::new_uid("bridge");
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            providers::exchange(path, json!({"version":1,"nonce":nonce,"work":payload})),
        )
        .await
        .map_err(error)??;
        if response["version"] != 1 || response["nonce"] != nonce {
            return Err("Worker reply from another request".into());
        }
        if let Some(reason) = response["error"].as_str() {
            return Err(reason.to_owned());
        }
        response
            .get("result")
            .cloned()
            .ok_or("Invalid worker reply".into())
    }
    pub(super) async fn train(
        &self,
        operation: Value,
        provider: Option<String>,
    ) -> Result<Value, String> {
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
        "members":["train","model","site","jobs","inspect","study","output"],"transport":"private-worker"}),
    )
}
fn command(call: &Call) -> Result<Request, String> {
    if call.version != 1 || !call.part.is_empty() {
        return Err("Refresh the Laboratory offer".into());
    }
    match call.member.as_str() {
        "train" => Ok(Request::Train {
            operation: call.args.clone(),
            provider: None,
        }),
        "jobs" => Ok(Request::Train {
            operation: json!("List"),
            provider: None,
        }),
        "inspect" => Ok(Request::Train {
            operation: json!({"Inspect":{"id":call.subject}}),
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
    command(call).map(|_| true)
}
pub(super) async fn read(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
) -> Result<Value, String> {
    if !matches!(call.member.as_str(), "jobs" | "inspect" | "output")
        && !(call.member == "site"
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
