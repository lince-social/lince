use super::*;
use fiote::provider::{TextOutput, ToolDefinition};
use serde_json::Value;

pub(super) struct Output<'a> {
    pub context_path: Option<super::context::Preview>,
    pub journal_path: Option<PathBuf>,
    pub summary_path: Option<PathBuf>,
    pub original_messages: Vec<Message>,
    pub source_message: Option<String>,
    pub usage_path: Option<PathBuf>,
    pub live: Option<stream::Writer>,
    pub meter: Option<plan::Meter>,
    pub writer: &'a transport::native::NativeTools,
    pub message: &'a str,
    pub text: Mutex<String>,
    pub timeline: Option<timeline::Timeline<'a>>,
}

impl Output<'_> {
    fn original_history(&self, before: &[Message]) -> Result<Vec<Message>, String> {
        let mut original = self.original_messages.clone();
        if let Some(path) = &self.journal_path {
            let journal = history::load(path)?.ok_or("The native turn journal is missing.")?;
            if journal.pending.is_some()
                || (!journal.context.is_empty() && journal.context != before)
            {
                return Err("The native journal changed during compaction; original receipts are preserved.".into());
            }
            original.extend(history::frames(path, &journal)?);
        }
        Ok(original)
    }

    pub(super) fn saved_sketch(&self) -> Option<String> {
        let journal = history::load(self.journal_path.as_ref()?).ok()??;
        journal.frames.iter().rev().find_map(|frame| {
            let Message::Tool { name, result, .. } = frame else {
                return None;
            };
            let view = &result["result"];
            if name != "lince_workspace" || result["ok"] != true || view["replayed"] == true {
                return None;
            }
            workspace_tool::sketch_controls(view)
        })
    }

    pub async fn finish(&self, body: &str, state: MessageState) -> Result<(), String> {
        if let Some(timeline) = &self.timeline {
            timeline.interrupt_tools().await;
        }
        if let Some(path) = &self.journal_path {
            let mut journal = history::load(path)?.unwrap_or_default();
            journal.body = Some(body.into());
            save(path, &journal)?;
            if state == MessageState::Finished
                && let Some(timeline) = &self.timeline
                && let Some(markers) = native_commentary(body, &journal.frames)
                && let Err(error) = timeline.commentary(markers).await
            {
                tracing::warn!(%error, "Could not save Fiote commentary boundaries");
            }
        }
        self.writer.write_reply(self.message, body, state).await
    }
}

fn native_commentary(body: &str, frames: &[Message]) -> Option<Value> {
    let [
        ..,
        Message::Replay { provider, items },
        Message::Assistant { text, calls },
    ] = frames
    else {
        return None;
    };
    if provider != fiote::communication::auth::PROVIDER || !calls.is_empty() {
        return None;
    }
    let prior = body.strip_suffix(text)?;
    if !prior.is_empty() && !prior.ends_with("\n\n") {
        return None;
    }
    let mut rest = text.as_str();
    let mut cuts = Vec::new();
    let mut answer = false;
    let mut first = true;
    for item in items {
        if item["type"] == "reasoning" {
            continue;
        }
        if answer || item["type"] != "message" {
            return None;
        }
        let start = rest.len();
        for part in item["content"].as_array()? {
            let value = match part["type"].as_str()? {
                "output_text" => part["text"].as_str()?,
                "refusal" => part["refusal"].as_str()?,
                _ => return None,
            };
            if !first {
                rest = rest.strip_prefix('\n')?;
            }
            rest = rest.strip_prefix(value)?;
            first = false;
        }
        let end = body.len() - rest.len();
        if body.get(body.len() - start..end)?.trim().is_empty() {
            return None;
        }
        match item["phase"].as_str()? {
            "commentary" => cuts.push(end),
            "final_answer" => answer = true,
            _ => return None,
        }
    }
    if !answer || cuts.is_empty() || !(rest.is_empty() || rest.starts_with("\n\n")) {
        return None;
    }
    Some(serde_json::json!({"cuts":cuts,"digest":nucleus::fact::sha256_hex(body.as_bytes())}))
}

fn step_title<'a>(name: &'a str, arguments: &Value) -> &'a str {
    match name {
        "fiote_skills" => match arguments["op"].as_str() {
            Some("list") => "List skills",
            Some("read") => "Read a skill",
            Some("create") => "Create a skill",
            Some("update") => "Update a skill",
            Some("delete") => "Delete a skill",
            Some("select") => "Choose startup skills",
            _ => "Manage skills",
        },
        "lince_workspace" => workspace_tool::title(arguments),
        "lince_describe" => "Check available fields and actions",
        "lince_query" => "Search Records",
        "lince_read_record" => "Read a Record",
        "lince_edit_text" => "Edit Record text",
        "lince_action" => "Run a Lince action",
        "lince_release_reads" => "Close Record snapshots",
        "lince_fiotes" => "Find available Fiotes",
        "lince_delegate" => "Ask another Fiote",
        "lince_handoffs" => "Check delegated work",
        "lince_instructions" => "Read instructions",
        "lince_message" => "Write a reply",
        "read_tool_output" | "lince_read_tool_output" => "Read more of a result",
        "lince_sync_status" => "Check sync status",
        "lince_geist" => "Work on a behavior",
        _ => name,
    }
}

#[async_trait::async_trait]
impl TextOutput for Output<'_> {
    fn plan_window(&self, window: fiote::provider::PlanWindow) {
        if let Some(meter) = &self.meter {
            meter.record(window);
        }
    }

    fn preview(&self, prefix: &str, text: &str, delta: &str) {
        if let Some(live) = &self.live {
            live.preview(prefix, text, delta);
        }
    }

    async fn tool_pending(&self, call: &fiote::provider::ToolCall) -> Result<(), String> {
        if let Some(path) = &self.journal_path {
            let mut journal = history::load(path)?.unwrap_or_default();
            journal.pending = Some(call.clone());
            save(path, &journal)?;
        }
        if let Some(timeline) = &self.timeline {
            let title = step_title(&call.name, &call.arguments);
            let save = (call.name == "lince_workspace" && call.arguments["op"] == "save")
                .then_some(&call.arguments);
            let edit = (call.name == "lince_workspace")
                .then(|| workspace_tool::wording_key(&call.arguments))
                .flatten();
            let input = match call.name.as_str() {
                "create_file" | "write_file" | "edit_file" | "read_file" | "list_directory" => {
                    serde_json::json!({"path": call.arguments["path"]})
                }
                "run_command" => serde_json::json!({"command": call.arguments["command"]}),
                "fiote_skills" => {
                    serde_json::json!({"op": call.arguments["op"], "name": call.arguments["name"]})
                }
                _ => Value::Null,
            };
            let boundary = {
                let text = self.text.lock().await;
                serde_json::json!({"bytes":text.len(), "digest":nucleus::fact::sha256_hex(text.as_bytes())})
            };
            timeline
                .native_activity(
                    &call.id,
                    &serde_json::json!({
                        "title": title,
                        "boundary": boundary,
                        "status": "in_progress",
                        "workspace": call.name == "lince_workspace",
                        "save_name": save.and_then(|s| s["name"].as_str()),
                        "save_group": save.and_then(|s| s["group"].as_str()),
                        "edit_key": edit,
                        "rawInput": input,
                    }),
                )
                .await;
        }
        Ok(())
    }

    async fn tool_finished(&self, id: &str, result: &Value, diff: Option<&str>) {
        if let Some(timeline) = &self.timeline {
            let output = &result["result"];
            let detail = if result["ok"] != true {
                result.get("error").cloned().unwrap_or_default()
            } else if output.get("exit_code").is_some() {
                serde_json::json!({
                    "exit_code": output["exit_code"],
                    "stdout": output["stdout"],
                    "stderr": output["stderr"],
                    "timed_out": output["timed_out"],
                })
            } else {
                Value::Null
            };
            timeline.native_activity(id, &serde_json::json!({
                "status": if result["ok"] == true && output["success"] != false { "completed" } else { "failed" },
                "on_canvas": output["on_canvas"].as_str(),
                "retry_edit": workspace_tool::wording_key(&result["if_only_wording_was_requested"]),
                "rawOutput": detail,
                "diff": diff,
            })).await;
        }
    }
    async fn executed_calls(&self) -> Result<Vec<String>, String> {
        Ok(self
            .original_messages
            .iter()
            .filter_map(|message| match message {
                Message::Tool { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect())
    }
    fn uncompacted_history(&self, before: &[Message]) -> Result<Option<Vec<Message>>, String> {
        self.original_history(before).map(Some)
    }
    async fn compacted(&self, before: &[Message], after: &[Message]) -> Result<(), String> {
        if let Some(path) = &self.journal_path {
            history::checkpoint(path, before)?;
        }
        if let Some(path) = &self.summary_path {
            let original = self.original_history(before)?;
            save(
                path,
                &fiote::conversation::Checkpoint {
                    covered: original.len(),
                    fingerprint: fiote::conversation::fingerprint(&original)?,
                    replacement: after.to_vec(),
                },
            )?;
        }
        if let Some(path) = &self.journal_path {
            history::replace_context(path, before, after)?;
        }
        Ok(())
    }
    async fn context(&self, messages: &[Message]) -> Result<(), String> {
        if let Some(path) = &self.journal_path {
            history::checkpoint(path, messages)?;
        }
        Ok(())
    }
    async fn request_context(
        &self,
        system: &str,
        startup: &[(String, String)],
        messages: &[Message],
        tools: &[ToolDefinition],
        limit: usize,
    ) -> Result<(), String> {
        if let Some(path) = &self.context_path {
            super::context::supplied(
                path,
                messages,
                tools,
                self.source_message.as_deref(),
                system,
                startup,
                limit,
            )?;
        }
        Ok(())
    }
    fn tool_output_directory(&self) -> Option<PathBuf> {
        self.summary_path
            .as_ref()
            .map(|path| path.with_extension("receipts"))
    }
    async fn usage(&self, report: nucleus::operation::Usage) -> Result<(), String> {
        if let Some(path) = &self.usage_path {
            usage::record(path, report)?;
        }
        Ok(())
    }
    async fn update(&self, text: &str) -> Result<(), String> {
        let mut previous = self.text.lock().await;
        if *previous == text {
            return Ok(());
        }
        text.clone_into(&mut previous);
        drop(previous);
        self.writer
            .write_reply(self.message, text, MessageState::Writing)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_matching_chatgpt_commentary_is_hidden() {
        use serde_json::json;
        let body = "Previous\n\nChecking café\nNext\nResult\nAll done";
        let frames = |phase: &str, provider: &str| {
            [
                Message::Replay {
                    provider: provider.into(),
                    items: vec![
                        json!({"type":"reasoning","encrypted_content":"opaque"}),
                        json!({"type":"message","phase":phase,"content":[{"type":"output_text","text":"Checking café"}]}),
                        json!({"type":"message","phase":"commentary","content":[{"type":"output_text","text":"Next"}]}),
                        json!({"type":"message","phase":"final_answer","content":[{"type":"output_text","text":"Result"},{"type":"output_text","text":"All done"}]}),
                    ],
                },
                Message::Assistant {
                    text: "Checking café\nNext\nResult\nAll done".into(),
                    calls: vec![],
                },
            ]
        };
        let marked = frames("commentary", "chatgpt");
        let markers = native_commentary(body, &marked).unwrap();
        assert_eq!(
            markers["cuts"],
            json!([body.find("\nNext").unwrap(), body.find("\nResult").unwrap()])
        );
        assert_eq!(
            markers["digest"],
            nucleus::fact::sha256_hex(body.as_bytes())
        );
        assert!(native_commentary("Edited", &marked).is_none());
        assert!(native_commentary(body, &frames("", "chatgpt")).is_none());
        assert!(native_commentary(body, &frames("commentary", "other")).is_none());
        assert!(native_commentary(body, &frames("final_answer", "chatgpt")).is_none());
        let mut missing = marked.clone();
        let Message::Replay { items, .. } = &mut missing[0] else {
            unreachable!()
        };
        items[3]["phase"] = json!("commentary");
        assert!(native_commentary(body, &missing).is_none());
        let mut missing = marked;
        let Message::Replay { items, .. } = &mut missing[0] else {
            unreachable!()
        };
        items[1]["content"][0]["text"] = json!("");
        assert!(native_commentary(body, &missing).is_none());
    }

    #[test]
    fn step_titles_distinguish_canvas_work_from_reading_records() {
        let args = serde_json::json!({"op":"inspect","record_uid":"private"});
        assert_eq!(step_title("lince_workspace", &args), "Check the workspace");
        assert_eq!(step_title("lince_read_record", &args), "Read a Record");
        assert_eq!(step_title("custom_lookup", &args), "custom_lookup");
    }

    async fn writer() -> transport::native::NativeTools {
        transport::Session::local(
            Arc::new(Engine::open_memory().await.unwrap()),
            Arc::new(transport::LaneHub::new()),
            nucleus::new_uid("test-native"),
        )
        .into_native_tools(transport::native::Context {
            agent: nucleus::new_uid("r"),
            record: nucleus::new_uid("r"),
            thread: nucleus::new_uid("r"),
        })
    }

    struct SmallWindow;
    #[async_trait::async_trait]
    impl Provider for SmallWindow {
        fn context_budget_bytes(&self) -> usize {
            8192
        }

        async fn complete(
            &self,
            _: &str,
            _: &[Message],
            _: &[ToolDefinition],
        ) -> Result<fiote::provider::Reply, String> {
            panic!("The original history already fits the new limit")
        }
    }

    #[tokio::test]
    async fn recovering_a_large_replay_keeps_archived_receipts_and_respects_a_pending_tool() {
        let root = tempfile::tempdir().unwrap();
        let journal_path = history::path(root.path(), "fixture");
        let summary_path = root.path().join("summary.json");
        let writer = writer().await;
        let user = Message::User("Keep the original file.".into());
        let output = Output {
            context_path: None,
            journal_path: Some(journal_path.clone()),
            summary_path: Some(summary_path.clone()),
            original_messages: vec![user.clone()],
            source_message: Some("fixture-user".into()),
            usage_path: None,
            live: None,
            meter: None,
            writer: &writer,
            message: "fixture",
            text: Default::default(),
            timeline: None,
        };
        let mut call = fiote::provider::ToolCall {
            id: "finished".into(),
            name: "write_file".into(),
            arguments: serde_json::json!({}),
            signatures: None,
        };
        let original = vec![
            user,
            Message::Assistant {
                text: String::new(),
                calls: vec![call.clone()],
            },
            Message::Tool {
                id: call.id.clone(),
                name: call.name.clone(),
                result: serde_json::json!({"ok":true,"receipt":"kept"}),
            },
        ];
        output.context(&original).await.unwrap();
        let mut input = vec![Message::Replay {
            provider: "chatgpt".into(),
            items: vec![
                serde_json::json!({"type":"compaction","encrypted_content":"x".repeat(12_288)}),
            ],
        }];
        output.compacted(&original, &input).await.unwrap();
        let previous = std::fs::read(&summary_path).unwrap();
        let mut journal = history::load(&journal_path).unwrap().unwrap();
        call.id = "pending".into();
        journal.pending = Some(call);
        save(&journal_path, &journal).unwrap();
        let pinned = "Parent\n\nChild";
        let refused = fiote::conversation::prepare(&SmallWindow, pinned, &mut input, &output).await;
        assert!(
            refused
                .unwrap_err()
                .contains("original receipts are preserved")
        );
        assert_eq!(std::fs::read(&summary_path).unwrap(), previous);
        assert_eq!(input, journal.context);
        assert_eq!(
            history::load(&journal_path)
                .unwrap()
                .unwrap()
                .pending
                .unwrap()
                .id,
            "pending"
        );
        journal.pending = None;
        save(&journal_path, &journal).unwrap();
        fiote::conversation::prepare(&SmallWindow, pinned, &mut input, &output)
            .await
            .unwrap();
        assert_eq!(input, original);
        let journal = history::load(&journal_path).unwrap().unwrap();
        assert_eq!(
            history::frames(&journal_path, &journal).unwrap(),
            original[1..]
        );
        let saved: fiote::conversation::Checkpoint =
            serde_json::from_slice(&std::fs::read(&summary_path).unwrap()).unwrap();
        assert_eq!(saved.apply(&original).unwrap().unwrap(), original);
    }

    #[tokio::test]
    async fn active_turn_checkpoint_restores_archived_context_without_losing_receipts() {
        let root = tempfile::tempdir().unwrap();
        let journal_path = history::path(root.path(), "fixture");
        let summary_path = root.path().join("summary.json");
        let original = vec![Message::User("Complete work without reboot".into())];
        let mut before = original.clone();
        before.push(Message::Assistant {
            text: String::new(),
            calls: vec![fiote::provider::ToolCall {
                id: "saved-effect".into(),
                name: "write_file".into(),
                arguments: serde_json::json!({}),
                signatures: None,
            }],
        });
        before.push(Message::Tool {
            id: "saved-effect".into(),
            name: "write_file".into(),
            result: serde_json::json!({"ok":true,"receipt":"saved"}),
        });
        let writer = writer().await;
        let output = Output {
            context_path: None,
            journal_path: Some(journal_path.clone()),
            summary_path: Some(summary_path.clone()),
            original_messages: original.clone(),
            source_message: Some("fixture-user".into()),
            usage_path: None,
            live: None,
            meter: None,
            writer: &writer,
            message: "fixture",
            text: Default::default(),
            timeline: None,
        };
        output.context(&before).await.unwrap();
        let after = vec![Message::Replay {
            provider: "chatgpt".into(),
            items: vec![serde_json::json!({"type":"compaction","encrypted_content":"opaque"})],
        }];
        output.compacted(&before, &after).await.unwrap();
        let mut continuing = after.clone();
        continuing.push(Message::Assistant {
            text: "Finished".into(),
            calls: vec![],
        });
        output.context(&continuing).await.unwrap();
        let journal = history::load(&journal_path).unwrap().unwrap();
        assert_eq!(journal.archives.len(), 1);
        let mut raw = original;
        raw.extend(history::frames(&journal_path, &journal).unwrap());
        let checkpoint: fiote::conversation::Checkpoint =
            serde_json::from_slice(&std::fs::read(summary_path).unwrap()).unwrap();
        assert_eq!(checkpoint.covered, 3);
        let restored = checkpoint.apply(&raw).unwrap().unwrap();
        assert_eq!(
            fiote::conversation::fingerprint(&restored).unwrap(),
            fiote::conversation::fingerprint(&continuing).unwrap()
        );
        assert!(raw.iter().any(|m| matches!(m, Message::Tool { id, result, .. } if id == "saved-effect" && result["receipt"] == "saved")));
        raw[0] = Message::User("Edited goal".into());
        assert!(checkpoint.apply(&raw).unwrap().is_none());
    }
}
