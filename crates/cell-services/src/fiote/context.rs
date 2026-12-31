use super::*;
use serde_json::{Value, json};

fn redact(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::Object(values) => {
            for (key, v) in values {
                if matches!(
                    key.to_ascii_lowercase().as_str(),
                    "api_key"
                        | "apikey"
                        | "authorization"
                        | "password"
                        | "token"
                        | "access_token"
                        | "refresh_token"
                        | "secret"
                        | "encrypted_content"
                        | "signatures"
                        | "id_token"
                ) {
                    *v = json!("[hidden]");
                } else {
                    redact(v);
                }
            }
        }
        _ => {}
    }
}

fn breakdown(
    system: &str,
    startup: &[(String, String)],
    input: &[Message],
    tools: &[fiote::provider::ToolDefinition],
) -> Result<Value, String> {
    let mut bytes = std::collections::BTreeMap::new();
    bytes.insert("system", system.len());
    bytes.insert(
        "tools",
        nucleus::json::encoded_len(&tools).map_err(|e| e.to_string())?,
    );
    for (index, message) in input.iter().enumerate() {
        let mut size = fiote::runtime::context_bytes(std::slice::from_ref(message))?;
        if index > 0
            && matches!(message, Message::Assistant { .. })
            && fiote::runtime::is_reply_replay(&input[index - 1])
        {
            size = size.min(fiote::runtime::context_bytes(&input[index - 1..index])?);
        }
        let category = if let Some((label, _)) = startup.get(index) {
            if label.starts_with("Skill ") {
                "skills"
            } else {
                "startup"
            }
        } else {
            match message {
                Message::Replay { .. }
                    if fiote::runtime::is_reply_replay(message)
                        && matches!(input.get(index + 1), Some(Message::Assistant { .. })) =>
                {
                    let mirrored =
                        fiote::runtime::context_bytes(&input[index + 1..index + 2])?.min(size);
                    *bytes.entry("provider").or_default() += size - mirrored;
                    continue;
                }
                Message::Replay { .. } => "provider",
                Message::Assistant { text, calls } if !calls.is_empty() => {
                    *bytes.entry("assistant").or_default() += text.len().min(size);
                    *bytes.entry("calls").or_default() += size.saturating_sub(text.len());
                    continue;
                }
                Message::Assistant { .. } | Message::RichAssistant { .. } => "assistant",
                Message::Summary { .. } => "summary",
                Message::User(_) | Message::RichUser { .. } => "user",
                Message::Tool { .. } => "results",
            }
        };
        *bytes.entry(category).or_default() += size;
    }
    Ok(json!(bytes))
}

fn messages(messages: &[Message]) -> Vec<serde_json::Value> {
    messages.iter().map(|message| match message {
        Message::Replay { .. } => json!({"role":"provider","text":"Provider replay hidden"}),
        Message::RichUser { text, content } | Message::RichAssistant { text, content } => {
            let attachments: Vec<_> = content.iter().map(|part| match part {
                nucleus::message::MessagePart::Attachment { name, mime_type, data } => serde_json::json!({"kind":"attachment","name":name,"mime_type":mime_type,"encoded_bytes":data.len(),"binary_content":"Inspect the source Message attachment"}),
                part => serde_json::to_value(part).unwrap_or_default(),
            }).collect();
            serde_json::json!({"role":if matches!(message, Message::RichUser { .. }) { "user" } else { "assistant" },"text":text,"attachments":attachments})
        }
        message => serde_json::to_value(message).unwrap_or_default(),
    }).collect()
}

const PREVIEW_LIMIT: usize = 1024 * 1024;

pub(super) struct Preview {
    path: PathBuf,
    thread: String,
    record: String,
}

impl Preview {
    fn store(&self, mut value: Value) -> Result<(), String> {
        value["thread"] = json!(self.thread);
        value["fiote"] = json!(self.record);
        value["saved_at"] = json!(nucleus::execution::now().to_rfc3339());
        value["external_memory"] = json!("not exposed");
        redact(&mut value);
        let mut data = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        for key in ["messages", "definitions", "startup", "system", "tools"] {
            if data.len() <= PREVIEW_LIMIT {
                break;
            }
            value[key] = if key == "system" {
                json!("")
            } else {
                json!([])
            };
            value["scope"] =
                json!("The request preview exceeded 1 MiB. Some data is omitted from this view.");
            data = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        }
        if data.len() > PREVIEW_LIMIT {
            return Err("Context inspection exceeds 1 MiB".into());
        }
        let directory = self.path.parent().ok_or("Missing context directory.")?;
        let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
        file.write_all(&data).map_err(|e| e.to_string())?;
        file.persist(&self.path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(super) fn agent(
        &self,
        system: &str,
        supplied: &[Message],
        tools: &Registry,
        limit: Option<usize>,
        replay_notice: Option<&str>,
    ) -> Result<(), String> {
        let mut input = tools
            .startup
            .iter()
            .map(|(name, body)| Message::User(format!("{name}\n{body}")))
            .collect::<Vec<_>>();
        input.extend_from_slice(supplied);
        let mut value = preview(system, &tools.startup, &input, &tools.definitions())?;
        let scope = "Latest prompt and tools supplied by Lince to the external agent. The agent manages its own history, tools and memory.";
        value["scope"] = match replay_notice {
            Some(notice) => json!(format!("{scope} {notice}")),
            None => json!(scope),
        };
        value["limit"] = json!(limit);
        self.store(value)
    }
}

fn preview(
    system: &str,
    startup: &[(String, String)],
    input: &[Message],
    tools: &[fiote::provider::ToolDefinition],
) -> Result<Value, String> {
    let history = input
        .get(startup.len()..)
        .ok_or("Startup data is missing from context.")?;
    Ok(json!({
        "bytes":breakdown(system,startup,input,tools)?,
        "system":system,
        "startup":startup,
        "definitions":tools,
        "messages":messages(history),
        "tools":tools.iter().map(|tool|tool.name.as_str()).collect::<Vec<_>>(),
    }))
}

pub(super) fn supplied(
    destination: &Preview,
    input: &[Message],
    tools: &[fiote::provider::ToolDefinition],
    source: Option<&str>,
    system: &str,
    startup: &[(String, String)],
    limit: usize,
) -> Result<(), String> {
    let mut value = preview(system, startup, input, tools)?;
    value["scope"] = json!(
        "Latest model request supplied by Lince, including tool calls and results. Provider memory is private."
    );
    value["limit"] = json!(limit);
    value["source_message"] = json!(source);
    value["supplied_at"] = json!(nucleus::execution::now().to_rfc3339());
    destination.store(value)
}

impl Host {
    pub(super) async fn inspect_session(
        &self,
        thread: &str,
        record: &str,
        status: &mut Status,
    ) -> Result<(), String> {
        status.agent_session = self
            .agent_session_status(thread, record)
            .await?
            .filter(|agent| agent.thread == thread);
        status.usage = usage::read(&usage::path(&self.directory, thread, record))?;
        if !engine::operation_origin::is_delegated() {
            status.branch = status
                .project
                .as_ref()
                .map(|p| p.directory.as_path())
                .or(status.working_directory.effective.as_deref())
                .and_then(fiote::tools::branch);
            let slot = status
                .thread_choices
                .iter()
                .find(|choice| choice.fiote == record && !choice.account.is_empty())
                .map(|choice| choice.account.clone())
                .or_else(|| (record == status.record).then(|| credentials::slot(&status.settings)))
                .or_else(|| {
                    self.load(record)
                        .ok()
                        .flatten()
                        .map(|c| credentials::slot(&c.settings))
                });
            if let Some(slot) = slot {
                status.plan_usage = self.plans.usage(&slot);
            }
        }
        if let Some(snapshot) = self.instruction_snapshot(thread, record)? {
            let sources: Vec<fiote::config::PromptSource> =
                serde_json::from_value(snapshot["sources"].clone()).map_err(|e| e.to_string())?;
            if snapshot["fiote"] != record
                || sources.last().is_none_or(|source| source.record != record)
            {
                return Err("The pinned instructions belong to a different Fiote.".into());
            }
            status.session = Some(fiote::config::PromptSession {
                context: self.inspect_context(thread, record).await?,
                thread: thread.to_owned(),
                changed: sources != status.instructions,
                sources,
            });
        }
        Ok(())
    }

    pub(super) async fn inspect_automatic_context(
        &self,
        thread: &str,
        status: &mut Status,
    ) -> Result<(), String> {
        let pool = &self.engine.store.pool;
        let Some(saved) = store::records::get_extension(pool, thread, "lince.fiote-session")
            .await
            .map_err(|e| e.to_string())?
        else {
            if status.recipients.len() == 1
                && !status
                    .participants
                    .iter()
                    .any(|p| p.kind == fiote::config::ParticipantKind::Fiote)
                && let Automatic::Picked(mut target) = self.automatic_target().await?
            {
                let record = &target.record.uid;
                if self
                    .apply_thread_choice(thread, record, &mut target.config)
                    .await
                    .is_ok()
                {
                    self.apply_model_budget(&mut target.config.settings).await;
                    status.settings.context_budget_bytes =
                        target.config.settings.context_budget_bytes;
                }
                status.instructions = self.prompt_sources(record).await.unwrap_or_default();
            }
            return Ok(());
        };
        let Some(predicate) = store::concepts::resolve(pool, "message-in")
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        let record: Option<String> = store::sqlx::query_scalar(
            "SELECT f.record_uid FROM record_assertion a
               JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
               JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
               JOIN record_extension f ON f.record_uid = json_extract(e.fds, '$.author') AND f.namespace = 'lince.fiote'
              WHERE a.object_uid = ? AND a.predicate_uid = ? AND a.retracted_at IS NULL
                AND NOT EXISTS (SELECT 1 FROM record_extension t
                                 WHERE t.record_uid = m.uid AND t.namespace = 'lince.tool-call')
              ORDER BY m.created_at DESC, m.uid DESC LIMIT 1",
        )
        .bind(thread)
        .bind(predicate)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;
        let Some(record) = record else {
            return Ok(());
        };
        if !nucleus::valid_uid(&record, "r")
            || saved["fiotes"].get(&record).is_none()
            || self.record(&record).await.is_err()
        {
            return Ok(());
        }
        if let Some(configuration) = self.load(&record)? {
            status.settings.model = configuration.settings.model;
            status.settings.reasoning = configuration.settings.reasoning;
            status.settings.fast = configuration.settings.fast;
        }
        self.inspect_session(thread, &record, status).await?;
        if let Some(session) = &mut status.session {
            session.changed = self
                .prompt_sources(&record)
                .await
                .is_ok_and(|now| now != session.sources);
            status.instructions = session.sources.clone();
        }
        if let Some(agent) = &mut status.agent_session {
            agent.prompt_capabilities = Value::Null;
            agent.directories.clear();
            agent.supports_directories = false;
            agent.pending.clear();
            agent.state = fiote::acp::SessionState {
                usage: agent.state.usage.take(),
                usage_updated_ms: agent.state.usage_updated_ms,
                ..Default::default()
            };
        }
        Ok(())
    }

    pub(super) fn context_preview(&self, thread: &str, record: &str) -> Result<Preview, String> {
        if !nucleus::valid_uid(thread, "r") || !nucleus::valid_uid(record, "r") {
            return Err("Invalid context thread".into());
        }
        Ok(Preview {
            path: self.run_path("context", thread, record),
            thread: thread.to_owned(),
            record: record.to_owned(),
        })
    }

    pub(super) async fn inspect_context(
        &self,
        thread: &str,
        fiote: &str,
    ) -> Result<Option<serde_json::Value>, String> {
        if !nucleus::valid_uid(thread, "r") || !nucleus::valid_uid(fiote, "r") {
            return Err("Invalid context thread".into());
        }
        let mut context = match std::fs::read(self.run_path("context", thread, fiote)) {
            Ok(bytes) if bytes.len() <= 1024 * 1024 => {
                serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|e| e.to_string())?
            }
            Ok(_) => return Err("Context inspection exceeds 1 MiB".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                serde_json::json!({"scope":"No starting-context snapshot is available for this session; external internal memory is not exposed"})
            }
            Err(error) => return Err(error.to_string()),
        };
        if !context.is_object()
            || context.get("thread").is_some_and(|value| value != thread)
            || context.get("fiote").is_some_and(|value| value != fiote)
        {
            return Err("Invalid context snapshot".into());
        }
        if let Some(messages) = context["messages"].as_array_mut() {
            for message in messages {
                if message.get("Replay").is_some() {
                    *message = json!({"role":"provider","text":"Provider replay hidden"});
                }
            }
        }
        let rows: Vec<(String, String)> = store::sqlx::query_as("SELECT r.uid, e.fds FROM record_extension e JOIN record r ON r.uid = e.record_uid WHERE e.namespace = 'lince.fiote-child' AND json_extract(e.fds, '$.parent') = ? AND r.deleted_at IS NULL ORDER BY r.uid LIMIT 128").bind(thread).fetch_all(&self.engine.store.pool).await.map_err(|e| e.to_string())?;
        let receipts = self.handoff_receipts(Some(thread), None).await?;
        let mut owners = HashMap::new();
        for (uid, _) in &rows {
            if let Ok(Some(owner)) = self.thread_fiote_of(uid).await {
                owners.insert(uid.clone(), owner);
            }
        }
        let running = self.running.lock().await;
        let mut children = Vec::new();
        for (uid, value) in rows {
            let mut child: serde_json::Value =
                serde_json::from_str(&value).map_err(|e| e.to_string())?;
            child["thread"] = serde_json::json!(uid);
            child["source"] = serde_json::json!("reported child session");
            child["context_available"] = serde_json::json!(
                owners
                    .get(&uid)
                    .is_some_and(|owner| self.run_path("context", &uid, owner).is_file())
            );
            if let Some(receipt) = receipts
                .iter()
                .find(|receipt| receipt.thread.as_deref() == Some(&uid))
            {
                child["state"] = serde_json::json!(receipt.state);
                child["source"] = serde_json::json!("Lince handoff receipt");
            }
            if running.in_thread(&uid) {
                child["state"] = serde_json::json!("working");
                child["source"] = serde_json::json!("Lince runtime");
            }
            children.push(child);
        }
        context["children"] = serde_json::json!(children);
        redact(&mut context);
        Ok(Some(context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_match_the_runtime_for_replay_and_standalone_responses() {
        for items in [
            vec![json!({"type":"message"})],
            vec![json!({"type":"function_call"})],
            vec![json!({"type":"reasoning"})],
            vec![json!({"type":"message"}), json!({"type":"compaction"})],
        ] {
            let input = [
                Message::User("Skill test\nDetails".into()),
                Message::User("Do something".into()),
                Message::Replay {
                    provider: "chatgpt".into(),
                    items,
                },
                Message::Assistant {
                    text: "answer".repeat(80),
                    calls: vec![fiote::provider::ToolCall {
                        id: "call".into(),
                        name: "example".into(),
                        arguments: json!({}),
                        signatures: None,
                    }],
                },
            ];
            let values = breakdown(
                "Prompt",
                &[("Skill test".to_owned(), "Details".to_owned())],
                &input,
                &[],
            )
            .unwrap();
            assert!(values["skills"].as_u64().unwrap() > 0);
            let total = values
                .as_object()
                .unwrap()
                .values()
                .map(|value| value.as_u64().unwrap() as usize)
                .sum::<usize>();
            assert_eq!(
                total,
                "Prompt".len() + "[]".len() + fiote::runtime::context_bytes(&input).unwrap()
            );
        }
    }

    #[test]
    fn stored_previews_are_bounded_and_exclude_replay_and_structured_secrets() {
        let root = tempfile::tempdir().unwrap();
        let destination = Preview {
            path: root.path().join("preview.json"),
            thread: "thread".into(),
            record: "fiote".into(),
        };
        let input = [
            Message::User("Read this".into()),
            Message::Replay {
                provider: "chatgpt".into(),
                items: vec![json!({"type":"reasoning","data":"hidden-replay"})],
            },
            Message::Tool {
                id: "call".into(),
                name: "example".into(),
                result: json!({"headers":[{"Authorization":"hidden-key"}],"api_key":"hidden-api","receipt":"visible"}),
            },
        ];
        supplied(
            &destination,
            &input,
            &[],
            Some("source"),
            "System",
            &[],
            65536,
        )
        .unwrap();
        let saved = std::fs::read_to_string(&destination.path).unwrap();
        assert!(saved.contains("visible") && saved.contains("Read this"));
        for secret in ["hidden-key", "hidden-api", "hidden-replay"] {
            assert!(!saved.contains(secret));
        }
        supplied(
            &destination,
            &[Message::User("x".repeat(PREVIEW_LIMIT))],
            &[],
            None,
            "System",
            &[],
            65536,
        )
        .unwrap();
        let bytes = std::fs::read(&destination.path).unwrap();
        assert!(bytes.len() <= PREVIEW_LIMIT);
        let preview: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(preview["messages"], json!([]));
        assert_eq!(preview["system"], "System");
        assert!(preview["bytes"]["user"].as_u64().unwrap() > PREVIEW_LIMIT as u64);
    }

    #[test]
    fn inspecting_large_attachments_preserves_metadata_without_copying_binary_content() {
        let snapshot = messages(&[Message::RichUser {
            text: "Inspect this receipt".into(),
            content: vec![nucleus::message::MessagePart::Attachment {
                name: "receipt.jpg".into(),
                mime_type: "image/jpeg".into(),
                data: "AQID".repeat(500_000),
            }],
        }]);
        assert_eq!(snapshot[0]["attachments"][0]["name"], "receipt.jpg");
        assert_eq!(snapshot[0]["attachments"][0]["encoded_bytes"], 2_000_000);
        assert!(snapshot[0]["attachments"][0].get("data").is_none());
        assert!(serde_json::to_vec(&snapshot).unwrap().len() < 1024);
    }
}
