//! Keep a binding-owned job tied to its exact activation. A job launched
//! directly by an operator has no parent binding and keeps its own lifetime.
use super::*;
use serde::Deserialize;

/// Fiote authorization, worker redaction and action slots address named
/// fields. Serde also accepts positional sequences for structs. Keep these
/// inputs in the same form from the initial offer through worker dispatch.
pub(super) fn check_arguments(request: &Request) -> Result<(), String> {
    match request {
        Request::Train { operation, .. } => {
            if operation
                .as_object()
                .is_some_and(|fields| fields.len() != 1)
            {
                return Err("Choose one training operation".into());
            }
            if operation.get("Prepare").is_some_and(|p| !p.is_object()) {
                return Err("Supply named Prepare fields for training examples".into());
            }
            if let Some(args) = operation
                .get("Create")
                .or_else(|| operation.get("TrainInForecast"))
            {
                let project = &args["project"];
                if !project.is_object()
                    || project
                        .get("teacher")
                        .is_some_and(|t| !t.is_null() && !t.is_object())
                {
                    return Err("Supply named project and teacher fields for training".into());
                }
            }
        }
        Request::Model { task } => check_model_fields(task)?,
        _ => {}
    }
    Ok(())
}

// Classification, review, confinement and dispatch must all see the same
// operation. In particular a second tag must never change which payload
// executes after the first one has been authorized. Inspect the envelope
// without cloning model weights, video, or any training data.
fn check_model_fields(task: &Value) -> Result<(), String> {
    let fields = task.as_object().ok_or("Use a named model operation")?;
    let restrict = |allowed: &[&str]| {
        if fields.len() > allowed.len() || fields.keys().any(|k| !allowed.contains(&k.as_str())) {
            return Err("Choose one model operation with only its named arguments".to_owned());
        }
        Ok(())
    };
    if fields.contains_key("infer_artifact") {
        restrict(&[
            "infer_artifact",
            "input",
            "state",
            "budget_ms",
            "prepare_only",
            "retire",
        ])?;
        for key in ["prepare_only", "retire"] {
            if fields.get(key).is_some_and(|value| !value.is_boolean()) {
                return Err(format!("Use a boolean {key} flag"));
            }
        }
        if fields.get("budget_ms").is_some_and(|v| {
            !v.is_null() && !v.as_u64().is_some_and(|ms| (1..=300_000).contains(&ms))
        }) {
            return Err("Model budget must be 1 to 300000 ms".into());
        }
        let prepare = task["prepare_only"] == true;
        let retire = task["retire"] == true;
        if prepare || retire {
            if (prepare && retire) || fields.contains_key("input") || fields.contains_key("state") {
                return Err("Separate model preparation, inference and retirement".into());
            }
        } else if !task["input"].is_array() || !task["state"].is_array() {
            return Err("Supply the model input and prior state as arrays".into());
        }
    } else if fields.contains_key("study_output") {
        restrict(&["study_output", "offset", "limit"])?;
        if !task["study_output"].is_string()
            || ["offset", "limit"].iter().any(|key| {
                fields
                    .get(*key)
                    .is_some_and(|v| !v.is_null() && !v.is_u64())
            })
        {
            return Err("Use a study output id and nonnegative byte positions".into());
        }
    } else if fields.contains_key("subject") {
        restrict(&["subject", "draft"])?;
    } else if fields.contains_key("rule") {
        restrict(&["rule", "inputs", "outputs"])?;
        if !task["rule"].is_string() || !task["inputs"].is_u64() || !task["outputs"].is_u64() {
            return Err("Supply a rule and its input and output counts".into());
        }
    } else if fields.len() != 1 {
        return Err("Choose one model operation".into());
    } else if fields.get("study").is_some_and(|s| !s.is_object()) {
        return Err("Supply named study fields for the method and worker enforcement".into());
    } else if let Some(transfer) = fields.get("transfer_job") {
        let fields = transfer.as_object().ok_or("Use named transfer fields")?;
        if fields.len() != 3
            || !transfer["id"].is_string()
            || !fields.contains_key("target")
            || !fields.contains_key("options")
        {
            return Err("Transfer requires a job id, a target and options".into());
        }
    }
    Ok(())
}

#[derive(Clone, serde::Serialize, Deserialize)]
pub(super) struct Grant {
    pub(super) binding: Revision,
    pub(super) epoch: u64,
    pub(super) ticket: String,
    pub(super) deadline: i64,
}

tokio::task_local! {
    pub(super) static GRANT: Grant;
}

pub(in crate::geist) async fn bound_laboratory(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
    ticket: &str,
    parent: &Trace,
) -> Result<Value, String> {
    let grant = Grant {
        binding: parent.binding.clone(),
        epoch: parent.epoch,
        ticket: parent.ticket.clone(),
        deadline: parent.expires_at_ms,
    };
    GRANT
        .scope(grant, lab::apply(engine, actor, call, ticket))
        .await
}

impl Grant {
    pub(super) async fn ready(
        &self,
        store: &Private,
        engine: &Engine,
        actor: Option<&str>,
        first: bool,
        cancel: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<(), String> {
        loop {
            if cancel.is_some_and(|cancelled| cancelled()) {
                return Err("Training was stopped".into());
            }
            let h = store.get(&self.binding)?;
            if h.status != Status::Enabled || h.epoch != self.epoch {
                return Err("Training activation ended".into());
            }
            let pending = if first {
                let receipt = store
                    .trace(&self.binding, &self.ticket)?
                    .ok_or("Missing training receipt")?;
                if receipt.epoch != self.epoch {
                    return Err("Training receipt belongs to another activation".into());
                }
                match receipt.status.as_str() {
                    "dispatching" | "acknowledged" => true,
                    "committed" => false,
                    _ => return Err("Training dispatch was not committed".into()),
                }
            } else {
                false
            };
            let waiting = pending
                || (self.ticket.starts_with("karma:")
                    && !engine
                        .karma_geist_job_ready(
                            actor,
                            &self.binding.uid,
                            self.binding.revision,
                            &self.ticket,
                        )
                        .await
                        .map_err(error)?);
            if !waiting {
                if self.ticket.starts_with("wake:") {
                    if let Some(ticket) = &h.started_by {
                        engine
                            .revalidate_karma_geist_start(
                                actor,
                                &self.binding.uid,
                                self.binding.revision,
                                ticket,
                            )
                            .await
                            .map_err(error)?;
                    } else if h.draft.wake.as_ref().is_none_or(|wake| wake.on_start) {
                        return Err("Training schedule is not active".into());
                    }
                }
                return Ok(());
            }
            if now() >= self.deadline || cancel.is_none() {
                return Err("Training activation was interrupted before commit".into());
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorization_and_dispatch_cannot_select_different_model_operations() {
        for task in [
            json!({}),
            json!({"job":"valid","export":"other"}),
            json!({"controller":{},"study":{"trust_local":true}}),
            json!({"subject":{},"job":"masked"}),
            json!({"library":{},"infer_artifact":{},"input":[],"state":[]}),
            json!({"study_output":"abc","offset":"0"}),
            json!({"infer_artifact":{},"prepare_only":true,"retire":true}),
            json!({"infer_artifact":{},"retire":true,"input":[1.0]}),
            json!({"infer_artifact":{},"input":[],"state":[],"budget_ms":0}),
            json!({"transfer_job":{"id":"local","target":{},"options":{},"rule":"ignored"}}),
            json!({"rule":"x0","inputs":1,"outputs":1,"Verify":{}}),
            json!({"Infer":{},"Profile":{}}),
        ] {
            assert!(check_model_fields(&task).is_err(), "{task}");
        }
        for task in [
            json!({"study":{"trust_local":false}}),
            json!({"job":"existing"}),
            json!({"infer_artifact":{},"input":[1.0],"state":[]}),
            json!({"infer_artifact":{},"prepare_only":true,"budget_ms":30000}),
            json!({"infer_artifact":{},"retire":true}),
            json!({"study_output":"abc","offset":null,"limit":65536}),
            json!({"subject":{},"draft":{}}),
            json!({"rule":"x0","inputs":1,"outputs":1}),
        ] {
            assert!(check_model_fields(&task).is_ok(), "{task}");
        }
    }

    #[test]
    fn offers_require_named_project_and_study_parameters() {
        let study = json!(["laboratory.geist.engineering/1", "", "", true, false]);
        for (member, args) in [
            ("study", study.clone()),
            ("model", json!({"study":study})),
            ("train", json!({"Create":{"project":[]}})),
            (
                "train",
                json!({"TrainInForecast":{"project":{"teacher":[]}}}),
            ),
            ("train", json!({"Prepare":{},"List":null})),
        ] {
            let call = Call {
                owner: "laboratory".into(),
                member: member.into(),
                args,
                subject: String::new(),
                part: vec![],
                version: 1,
            };
            assert!(lab::check(&call).is_err(), "{call:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn preparing_examples_requires_the_recording_grant_of_the_current_conversation() {
        use engine::operation_origin::fiote;

        let root = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let host = prepare(&engine, "cell".into(), root.path().to_owned()).unwrap();
        let ctx = host.context(&engine, None).unwrap();
        let draft = serde_json::from_value(json!({
            "name":"Sensor", "runtime":"rule", "budget_ms":30000, "reads":{},
            "fiotes":["first"], "result":{"literal":0.5}
        }))
        .unwrap();
        let saved = ctx.install(draft, None).await.unwrap();
        let id: Revision = serde_json::from_value(saved["binding"].clone()).unwrap();
        ctx.change(id.clone(), Change::Enable).await.unwrap();
        ctx.invoke(id.clone(), "reading".into(), json!({"x":0.25}), false, None)
            .await
            .unwrap();

        let channel = |name: &str| json!({"name":name,"unit":"1","kind":"Real","min":-1,"max":1});
        let snapshot = json!({"schema":{"identity":"sensor","revision":1,
            "inputs":[channel("x")],"outputs":[channel("y")]},"values":[0.25]});
        let examples = json!([{"binding":id,"ticket":"reading","episode":1,
            "inputs":[{"read":"/event/event/x"}],"targets":[{"read":"/event/result"}]}]);
        let request = |args: Value| Request::Train {
            operation: json!({"Prepare":args}),
            provider: None,
        };
        let named = request(json!({"snapshot":snapshot,"period_ns":1000000,
            "demonstrations":examples}));
        let project = fiote("assistant", "first", engine.geist(None, named.clone()))
            .await
            .unwrap();
        assert_eq!(project["rows"][0]["input"], json!([0.25]));
        assert_eq!(project["rows"][0]["target"], json!([0.5]));
        let denied = fiote("assistant", "second", engine.geist(None, named))
            .await
            .unwrap_err();
        assert!(denied.to_string().contains("operator"));
        let positional = request(json!([snapshot, 1000000, [], examples, null]));
        let denied = fiote("assistant", "second", engine.geist(None, positional))
            .await
            .unwrap_err();
        assert!(denied.to_string().contains("named Prepare"));
    }
}
