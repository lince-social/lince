use super::*;
use serde_json::{Value, json};

pub(super) struct Timeline<'a> {
    pub engine: Arc<Engine>,
    pub root: String,
    pub tools: &'a Registry,
    pub author: String,
    pub thread: String,
    pub pending: PathBuf,
    pub state: Mutex<State>,
}

#[derive(Default)]
pub(super) struct State {
    pub message: String,
    pub text: String,
    pub offset: usize,
    pub closed: bool,
    pub has_content: bool,
    pub message_id: Option<String>,
    pub calls: HashMap<String, Call>,
    pub rejected_changes: Vec<Rejected>,
}

pub(super) struct Rejected {
    reply: String,
    message: String,
    change: Change,
}

enum Change {
    Save { name: String, group: Option<String> },
    Wording(String),
}

impl Change {
    fn retries(&self, earlier: &Self) -> bool {
        match (self, earlier) {
            (
                Self::Save { name, group },
                Self::Save {
                    name: old,
                    group: prior,
                },
            ) => name == old && (prior.is_none() || group == prior),
            (Self::Wording(key), Self::Wording(prior)) => key == prior,
            _ => false,
        }
    }
}

pub(super) struct Call {
    message: String,
    thread: String,
    workspace_reply: Option<String>,
    change: Option<Change>,
    bytes: usize,
    previous: String,
    status: String,
}

impl Timeline<'_> {
    async fn write(&self, uid: &str, operation: &str, text: &str) -> Result<Value, String> {
        let result = self.tools.run("lince_message", json!({
            "operation":operation,"request_id":nucleus::new_uid("stream"),"message_uid":uid,"text":text
        })).await;
        if result["ok"] == true {
            Ok(result["result"].clone())
        } else {
            Err(result["error"]
                .as_str()
                .unwrap_or("Could not save reply.")
                .into())
        }
    }

    async fn close(&self, state: &mut State) -> Result<(), String> {
        if state.closed {
            return Ok(());
        }
        let body = &state.text[state.offset..];
        if body.trim().is_empty() && !state.has_content {
            return Ok(());
        }
        self.write(&state.message, "finish", body).await?;
        state.closed = true;
        Ok(())
    }

    pub(super) async fn commentary(&self, markers: Value) -> Result<(), String> {
        let mut value = store::records::get_extension(
            &self.engine.store.pool,
            &self.root,
            "lince.message-progress",
        )
        .await
        .map_err(|error| error.to_string())?
        .unwrap_or_else(|| json!({"source":"agent","steps":[],"history":[],"state":"completed"}));
        if value["source"] != "agent" || value["commentary"] == markers {
            return Ok(());
        }
        value["commentary"] = markers;
        self.engine
            .act(
                Action::SetExtension {
                    target: self.root.clone(),
                    namespace: "lince.message-progress".into(),
                    fds: value,
                },
                None,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn progress(&self, steps: Option<Value>, status: &str) -> Result<(), String> {
        let mut value = store::records::get_extension(
            &self.engine.store.pool,
            &self.root,
            "lince.message-progress",
        )
        .await
        .map_err(|error| error.to_string())?
        .unwrap_or_else(|| json!({"source":"agent","steps":[],"history":[]}));
        if steps.is_none()
            && value["steps"]
                .as_array()
                .is_none_or(|steps| steps.is_empty())
            && (!matches!(
                status,
                "completed" | "interrupted" | "disconnected" | "failed"
            ) || self.state.lock().await.calls.is_empty())
        {
            return Ok(());
        }
        if let Some(steps) = steps {
            let parsed: Vec<nucleus::operation::Step> =
                serde_json::from_value(steps.clone()).map_err(|error| error.to_string())?;
            if !parsed.is_empty() {
                nucleus::operation::validate_steps(&parsed)?;
            }
            value["steps"] = steps;
        }
        if value["state"] == status
            && value["history"]
                .as_array()
                .and_then(|history| history.last())
                .is_some_and(|last| last["steps"] == value["steps"])
        {
            return Ok(());
        }
        value["state"] = status.into();
        value["updated_ms"] = nucleus::operation::now_ms().into();
        let snapshot =
            json!({"state":value["state"],"steps":value["steps"],"updated_ms":value["updated_ms"]});
        let history = value["history"]
            .as_array_mut()
            .ok_or("Invalid progress history.")?;
        history.push(snapshot);
        if history.len() > 16 {
            history.remove(0);
        }
        self.engine
            .act(
                Action::SetExtension {
                    target: self.root.clone(),
                    namespace: "lince.message-progress".into(),
                    fds: value,
                },
                None,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn open_content(&self) -> Result<String, String> {
        let mut state = self.state.lock().await;
        if state.closed {
            self.reopen(&mut state).await?;
        }
        state.has_content = true;
        Ok(state.message.clone())
    }

    async fn reopen(&self, state: &mut State) -> Result<(), String> {
        let result = self
            .tools
            .run(
                "lince_message",
                json!({"operation":"start","request_id":nucleus::new_uid("stream"),"text":""}),
            )
            .await;
        let uid = result["result"]["message_uid"]
            .as_str()
            .ok_or("Could not start the next reply.")?
            .to_string();
        save(
            &self.pending,
            &Pending {
                root: Some(self.root.clone()),
                message: uid.clone(),
            },
        )?;
        state.message = uid;
        state.offset = state.text.len();
        state.closed = false;
        state.has_content = false;
        self.engine
            .act(
                Action::SetExtension {
                    target: state.message.clone(),
                    namespace: "lince.message-progress".into(),
                    fds: json!({"source":"agent","turn":self.root,"steps":[],"history":[]}),
                },
                None,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn update(&self, text: &str) -> Result<(), String> {
        let mut state = self.state.lock().await;
        if text == state.text {
            return Ok(());
        }
        if state.closed {
            self.reopen(&mut state).await?;
        }
        let body = text
            .get(state.offset..)
            .ok_or("The agent changed a completed reply.")?;
        self.write(&state.message, "update", body).await?;
        state.text = text.into();
        Ok(())
    }

    pub async fn finish(&self, text: &str, interrupted: bool) -> Result<(), String> {
        self.update(text).await?;
        let mut state = self.state.lock().await;
        if !state.closed {
            self.write(
                &state.message,
                if interrupted { "interrupt" } else { "finish" },
                &state.text[state.offset..],
            )
            .await?;
            state.closed = true;
        }
        Ok(())
    }

    pub async fn activity(&self, value: &Value) -> Result<(), String> {
        if value["sessionUpdate"] == "plan" {
            return self
                .progress(Some(value["entries"].clone()), "running")
                .await;
        }
        let mut state = self.state.lock().await;
        if value["sessionUpdate"] == "message_boundary" {
            if let Some(id) = value["messageId"].as_str() {
                if state
                    .message_id
                    .as_deref()
                    .is_some_and(|previous| previous != id)
                {
                    self.close(&mut state).await?;
                }
                state.message_id = Some(id.into());
            }
            return Ok(());
        }
        if !matches!(
            value["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            return Ok(());
        }
        let id = value["toolCallId"]
            .as_str()
            .ok_or("Tool update has no identifier.")?;
        if !state.calls.contains_key(id) {
            self.close(&mut state).await?;
        }
        self.record_call(&mut state, id, value, false).await
    }

    pub(super) async fn native_activity(&self, id: &str, value: &Value) {
        let mut state = self.state.lock().await;
        match self.record_call(&mut state, id, value, true).await {
            Ok(()) if matches!(value["status"].as_str(), Some("completed" | "failed")) => {
                state.calls.remove(id);
            }
            Ok(()) => {}
            Err(error) => tracing::warn!(%error, "Could not save Fiote tool activity"),
        }
    }

    pub(super) async fn interrupt_tools(&self) {
        let mut state = self.state.lock().await;
        let pending: Vec<_> = state
            .calls
            .iter()
            .filter(|(_, call)| call.status == "in_progress")
            .map(|(id, _)| id.clone())
            .collect();
        for id in pending {
            if let Err(error) = self
                .record_call(&mut state, &id, &json!({"status":"interrupted"}), false)
                .await
            {
                tracing::warn!(%error, "Could not mark Fiote tool as interrupted");
            }
        }
    }

    async fn record_call(
        &self,
        state: &mut State,
        id: &str,
        value: &Value,
        native: bool,
    ) -> Result<(), String> {
        if !state.calls.contains_key(id) {
            if state.calls.len() >= 256 {
                return Err("The turn reached its saved tool-call limit.".into());
            }
            let title = value["title"].as_str().unwrap_or("Agent tool");
            let message = self
                .engine
                .act(
                    Action::CreateMessage {
                        content: Vec::new(),
                        thread: self.thread.clone(),
                        body: title.chars().take(512).collect(),
                        author: Some(self.author.clone()),
                        state: MessageState::Finished,
                        parent: Some(state.message.clone()),
                        references: vec![],
                    },
                    None,
                )
                .await
                .map_err(|error| error.to_string())?
                .created
                .ok_or("Could not save tool summary.")?;
            self.engine
                .act(
                    Action::SetExtension {
                        target: message.clone(),
                        namespace: "lince.tool-call".into(),
                        fds: json!({
                            "id":id, "status":"in_progress", "turn":self.root,
                            "boundary":value["boundary"], "before_reply":!native && !state.closed
                        }),
                    },
                    None,
                )
                .await
                .map_err(|error| error.to_string())?;
            let thread = self
                .engine
                .act(
                    Action::CreateThread {
                        target: message.clone(),
                        head: "Tool transcript".into(),
                    },
                    None,
                )
                .await
                .map_err(|error| error.to_string())?
                .created
                .ok_or("Could not save tool transcript.")?;
            let workspace = native && value["workspace"] == true;
            let change = value["save_name"]
                .as_str()
                .filter(|name| {
                    workspace
                        && !name.trim().is_empty()
                        && name.len() <= 512
                        && value["save_group"]
                            .as_str()
                            .is_none_or(|id| id.len() <= 512)
                })
                .map(|name| Change::Save {
                    name: name.into(),
                    group: value["save_group"].as_str().map(str::to_owned),
                })
                .or_else(|| {
                    value["edit_key"]
                        .as_str()
                        .filter(|_| workspace)
                        .map(|key| Change::Wording(key.into()))
                });
            state.calls.insert(
                id.into(),
                Call {
                    message,
                    thread,
                    workspace_reply: workspace.then(|| state.message.clone()),
                    change,
                    bytes: 0,
                    previous: String::new(),
                    status: String::new(),
                },
            );
        }
        let call = state
            .calls
            .get_mut(id)
            .ok_or("Could not save tool transcript.")?;
        let mut parts = Vec::new();
        if let Some(input) = value.get("rawInput").filter(|v| !v.is_null()) {
            parts.push(format!(
                "Input\n{}",
                serde_json::to_string_pretty(input).map_err(|error| error.to_string())?
            ));
        }
        for content in value["content"].as_array().into_iter().flatten() {
            if let Some(text) = content["content"]["text"].as_str() {
                parts.push(text.to_string());
            } else if content["type"] == "diff"
                && let (Some(path), Some(new)) =
                    (content["path"].as_str(), content["newText"].as_str())
            {
                if let Some(patch) =
                    fiote::tools::file_diff(path, content["oldText"].as_str(), Some(new))
                {
                    parts.push(patch);
                }
            } else {
                parts.push(
                    serde_json::to_string_pretty(content).map_err(|error| error.to_string())?,
                );
            }
        }
        if let Some(diff) = value["diff"].as_str() {
            parts.push(diff.into());
        }
        let decision = if call.workspace_reply.is_some() && value["status"] == "failed" {
            match value["rawOutput"].as_str() {
                Some(engine::canvas::WorkspaceCall::DECLINED) => Some("declined"),
                Some(engine::canvas::WorkspaceCall::STOPPED) => Some("interrupted"),
                _ => None,
            }
        } else {
            None
        };
        if decision.is_none()
            && let Some(output) = value.get("rawOutput").filter(|v| !v.is_null())
        {
            if value["status"] == "failed"
                && let Some(reason) = output.as_str()
            {
                parts.push(reason.to_owned());
            } else {
                parts.push(format!(
                    "Output\n{}",
                    serde_json::to_string_pretty(output).map_err(|error| error.to_string())?
                ));
            }
        }
        let detail = parts.join("\n\n");
        let retained = self.engine.store.pool.clone();
        if store::records::get(&retained, &call.thread)
            .await
            .map_err(|error| error.to_string())?
            .is_none()
        {
            return Ok(());
        }
        if !detail.is_empty() && detail != call.previous && call.bytes < 256 * 1024 {
            let remaining = (256 * 1024 - call.bytes).min(60_000);
            let mut end = remaining.min(detail.len());
            while !detail.is_char_boundary(end) {
                end -= 1;
            }
            let mut text = detail[..end].to_string();
            if text.len() < detail.len() {
                text.push_str("\n[Output truncated]");
            }
            call.bytes += text.len();
            self.engine
                .act(
                    Action::CreateMessage {
                        content: Vec::new(),
                        thread: call.thread.clone(),
                        body: text,
                        author: Some(self.author.clone()),
                        state: MessageState::Finished,
                        parent: None,
                        references: vec![],
                    },
                    None,
                )
                .await
                .map_err(|error| error.to_string())?;
            call.previous = detail.clone();
        }
        let lines: Vec<_> = detail.lines().collect();
        let mut preview = lines.iter().take(3).copied().collect::<Vec<_>>().join("\n");
        if lines.len() > 3 {
            preview.push_str(&format!("\n… +{} lines", lines.len() - 3));
        }
        let old = store::records::get_extension(
            &self.engine.store.pool,
            &call.message,
            "lince.tool-call",
        )
        .await
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
        let has_diff = old["has_diff"] == true
            || value["diff"].is_string()
            || value["content"]
                .as_array()
                .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "diff"));
        let status = if let Some(outcome) = decision {
            json!(outcome)
        } else {
            value
                .get("status")
                .cloned()
                .unwrap_or_else(|| old["status"].clone())
        };
        call.status = status.as_str().unwrap_or_default().into();
        if detail.is_empty() {
            preview = old["preview"].as_str().unwrap_or("").into();
        } else if call.workspace_reply.is_some()
            && status == "failed"
            && let Some(summary) = workspace_tool::failure_preview(&detail)
        {
            preview = summary.into();
        }
        if native {
            if let Some(command) = value["rawInput"]["command"].as_str() {
                preview = format!("$ {}", command.trim());
            } else if let Some(path) = value["rawInput"]["path"].as_str() {
                preview = path.to_owned();
            } else if value["rawOutput"].get("exit_code").is_some() {
                let result = &value["rawOutput"];
                let outcome = if result["timed_out"] == true {
                    "Timed out".to_owned()
                } else if let Some(code) = result["exit_code"].as_i64() {
                    format!("Exit {code}")
                } else {
                    "Terminated".to_owned()
                };
                let command = old["preview"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                let changed = if has_diff { " · View diff" } else { "" };
                let first = ["stderr", "stdout"]
                    .iter()
                    .filter_map(|key| result[*key].as_str())
                    .flat_map(str::lines)
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("");
                preview = format!("{outcome}{changed} · {command}\n{first}")
                    .trim()
                    .to_owned();
            }
        }
        let mut fields = json!({
            "id": id, "thread": call.thread, "status": status, "has_diff": has_diff,
            "turn": self.root, "boundary":old["boundary"], "before_reply":old["before_reply"],
            "preview": preview.chars().take(800).collect::<String>()
        });
        if let Some(reply) = &call.workspace_reply
            && status == "completed"
            && preview.is_empty()
            && !has_diff
        {
            fields["workspace_reply"] = json!(reply);
            if let Some(controls) = value["on_canvas"].as_str() {
                fields["on_canvas"] = controls.into();
                if let Some(change) = &call.change {
                    let mut retries = Vec::new();
                    state.rejected_changes.retain(|earlier| {
                        if earlier.reply == *reply && change.retries(&earlier.change) {
                            retries.push(earlier.message.clone());
                            false
                        } else {
                            true
                        }
                    });
                    if !retries.is_empty() {
                        fields["workspace_retries"] = json!(retries);
                    }
                }
            }
        } else if status == "failed"
            && !has_diff
            && let Some(reply) = &call.workspace_reply
        {
            let retry = match (call.change.take(), detail.as_str()) {
                (
                    save @ Some(Change::Save { .. }),
                    workspace_tool::SAVE
                    | engine::canvas::WorkspaceCall::CHANGED
                    | engine::canvas::WorkspaceCall::INSPECT_AGAIN,
                ) => save,
                _ => value["retry_edit"]
                    .as_str()
                    .map(|key| Change::Wording(key.into())),
            };
            if let Some(change) = retry {
                fields["workspace_recheck"] = json!(call.message);
                state.rejected_changes.push(Rejected {
                    reply: reply.clone(),
                    message: call.message.clone(),
                    change,
                });
            }
        }
        self.engine
            .act(
                Action::SetExtension {
                    target: call.message.clone(),
                    namespace: "lince.tool-call".into(),
                    fds: fields,
                },
                None,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

pub(super) async fn recover_tools(engine: &Engine, reply: &str) -> Result<(), engine::EngineError> {
    let pool = &engine.store.pool;
    let Some(predicate) = store::vocabulary::feature_read(pool, "reply").await? else {
        return Ok(());
    };
    for row in store::assertions::subjects_pointing_to(pool, &predicate, reply).await? {
        if let Some(mut tool) =
            store::records::get_extension(pool, &row.uid, "lince.tool-call").await?
            && tool["status"] == "in_progress"
        {
            tool["status"] = "interrupted".into();
            engine
                .act(
                    Action::SetExtension {
                        target: row.uid,
                        namespace: "lince.tool-call".into(),
                        fds: tool,
                    },
                    None,
                )
                .await?;
        }
    }
    Ok(())
}
