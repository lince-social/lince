// non-lean-yet

use async_trait::async_trait;
use futures::StreamExt;
use genai::chat::{
    ChatMessage, ChatOptions, ChatRequest, ChatStreamEvent, ContentPart, StopReason, Tool,
    ToolResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Secret, Settings};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub reasoning: Vec<String>,
    pub fast: bool,
    #[serde(default)]
    pub context_budget_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub signatures: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Message {
    Summary {
        covered: usize,
        text: String,
    },
    Replay {
        provider: String,
        items: Vec<Value>,
    },
    User(String),
    RichUser {
        text: String,
        content: Vec<nucleus::message::MessagePart>,
    },
    RichAssistant {
        text: String,
        content: Vec<nucleus::message::MessagePart>,
    },
    Assistant {
        text: String,
        calls: Vec<ToolCall>,
    },
    Tool {
        id: String,
        name: String,
        result: Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default)]
    pub replay: Vec<Value>,
    #[serde(default)]
    pub usage: Option<nucleus::operation::Usage>,
    pub text: String,
    pub calls: Vec<ToolCall>,
}

#[async_trait]
pub trait TextOutput: Send + Sync {
    async fn summary(&self, _covered: usize, _text: &str) -> Result<(), String> {
        Ok(())
    }
    async fn compacted(&self, _before: &[Message], after: &[Message]) -> Result<(), String> {
        if let Some(Message::Summary { covered, text }) = after.first() {
            self.summary(*covered, text).await?;
        }
        Ok(())
    }
    async fn executed_calls(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    async fn tool_pending(&self, _call: &ToolCall) -> Result<(), String> {
        Ok(())
    }
    /// Presents a completed tool receipt and any workspace patch after the turn journal is updated.
    async fn tool_finished(&self, _id: &str, _result: &Value, _diff: Option<&str>) {}

    async fn context(&self, _messages: &[Message]) -> Result<(), String> {
        Ok(())
    }
    /// Records the bounded messages and tools supplied in an ordinary model request.
    async fn model_context(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
    ) -> Result<(), String> {
        Ok(())
    }
    /// Supplies a private directory for captured tool output in this conversation.
    fn tool_output_directory(&self) -> Option<std::path::PathBuf> {
        None
    }
    async fn usage(&self, _usage: nucleus::operation::Usage) -> Result<(), String> {
        Ok(())
    }
    async fn update(&self, text: &str) -> Result<(), String>;
}

pub struct DiscardText;

#[async_trait]
impl TextOutput for DiscardText {
    async fn update(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A sampling parameter on the wire does not establish repeatability.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SceneSeed {
    #[default]
    Unknown,
    Unsupported,
    RequestOnly,
    Reproducible,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneCapabilities {
    /// None means the model has no declared recipe vocabulary. An explicitly
    /// empty vocabulary rejects recipe generation.
    pub operations: Option<&'static [&'static str]>,
    pub seed: SceneSeed,
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn scene_capabilities(&self) -> SceneCapabilities {
        SceneCapabilities::default()
    }

    /// Refuse a requested seed unless this backend can carry it through.
    async fn complete_seeded(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        seed: Option<u64>,
    ) -> Result<Reply, String> {
        if seed.is_some() {
            return Err("This provider has no seed parameter.".into());
        }
        self.complete(system, messages, tools).await
    }

    fn replay_provider(&self) -> Option<&str> {
        None
    }
    async fn compact(
        &self,
        _system: &str,
        _messages: &[Message],
        _output: &dyn TextOutput,
    ) -> Result<Option<Vec<Message>>, String> {
        Ok(None)
    }
    async fn models(&self) -> Result<Vec<Model>, String> {
        Err("This provider does not expose model discovery.".into())
    }

    fn context_budget_bytes(&self) -> usize {
        crate::runtime::MAX_CONTEXT_BYTES
    }
    fn validate_content(&self, content: &[nucleus::message::MessagePart]) -> Result<(), String> {
        if content.is_empty() {
            Ok(())
        } else {
            Err("This provider adapter does not advertise message attachments. Use a capable ACP agent or direct provider.".into())
        }
    }
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String>;

    async fn stream(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        output: &dyn TextOutput,
    ) -> Result<Reply, String> {
        let reply = self.complete(system, messages, tools).await?;
        if let Some(usage) = &reply.usage {
            output.usage(usage.clone()).await?;
        }
        output.update(&reply.text).await?;
        Ok(reply)
    }
}

pub struct GenaiProvider {
    client: genai::Client,
    target: genai::ServiceTarget,
    budget: usize,
}

impl GenaiProvider {
    pub async fn check_models(&self) -> Result<Vec<String>, String> {
        let auth = if self
            .target
            .auth
            .single_key_value()
            .is_ok_and(|key| key.is_empty())
        {
            genai::resolver::AuthData::None
        } else {
            self.target.auth.clone()
        };
        let config = genai::resolver::ProviderConfig::from_endpoint(self.target.endpoint.clone())
            .with_auth(auth);
        let models = tokio::time::timeout(std::time::Duration::from_secs(20), self.client.all_model_names(self.target.model.adapter_kind, config))
            .await.map_err(|_| "Model discovery timed out.".to_string())?
            .map_err(|_| "This connection could not list models; endpoint/authentication or model discovery support is unverified.".to_string())?;
        if models.len() > 4096 || models.iter().any(|name| name.len() > 256) {
            return Err("The model catalog exceeds its limits.".into());
        }
        Ok(models)
    }

    pub fn new(settings: &Settings, key: &Secret) -> Result<Self, String> {
        let adapter = genai::adapter::AdapterKind::from_lower_str(&settings.provider.0)
            .ok_or("This provider adapter is unavailable.")?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(|_| "Cannot initialize the provider connection.")?;
        Ok(Self {
            budget: settings
                .context_budget_bytes
                .unwrap_or(crate::runtime::MAX_CONTEXT_BYTES),
            client: genai::Client::builder().with_reqwest(http).build(),
            target: genai::ServiceTarget {
                endpoint: genai::resolver::Endpoint::from_owned(settings.endpoint.clone()),
                auth: genai::resolver::AuthData::from_single(key.0.clone()),
                model: genai::ModelIden::new(adapter, settings.model.clone()),
            },
        })
    }
}

fn message(value: &Message) -> Result<ChatMessage, String> {
    Ok(match value {
        Message::Replay { .. } => ChatMessage::assistant(String::new()),
        Message::Summary { text, .. } => ChatMessage::user(format!(
            "Summary of earlier conversation (historical context):\n{text}"
        )),
        Message::User(text) => ChatMessage::user(text.clone()),
        Message::RichUser { text, content } | Message::RichAssistant { text, content } => {
            let mut parts = vec![ContentPart::Text(text.clone())];
            for part in content {
                parts.push(match part {
                    nucleus::message::MessagePart::Question { question } => {
                        ContentPart::Text(question.text())
                    }
                    nucleus::message::MessagePart::Steps { steps } => {
                        ContentPart::Text(nucleus::operation::steps_text(steps))
                    }
                    nucleus::message::MessagePart::Text { text } => ContentPart::Text(text.clone()),
                    nucleus::message::MessagePart::Reference { name, uri } => {
                        ContentPart::Text(format!("Resource reference: {name}\n{uri}"))
                    }
                    nucleus::message::MessagePart::Attachment {
                        name,
                        mime_type,
                        data,
                    } if mime_type.starts_with("text/") || mime_type == "application/json" => {
                        let text = String::from_utf8(nucleus::message::decode(data)?)
                            .map_err(|_| "The text attachment is not UTF-8.")?;
                        ContentPart::Text(format!("Attached file: {name} ({mime_type})\n{text}"))
                    }
                    nucleus::message::MessagePart::Attachment {
                        name,
                        mime_type,
                        data,
                    } => ContentPart::Binary(genai::chat::Binary::from_base64(
                        mime_type.clone(),
                        data.clone(),
                        Some(name.clone()),
                    )),
                });
            }
            if matches!(value, Message::RichAssistant { .. }) {
                ChatMessage::assistant(parts)
            } else {
                ChatMessage::user(parts)
            }
        }
        Message::Assistant { text, calls } => {
            let mut parts = Vec::new();
            if !text.is_empty() {
                parts.push(ContentPart::Text(text.clone()));
            }
            for call in calls {
                if let Some(signatures) = &call.signatures {
                    parts.extend(
                        signatures
                            .iter()
                            .cloned()
                            .map(ContentPart::ThoughtSignature),
                    );
                }
                parts.push(ContentPart::ToolCall(genai::chat::ToolCall {
                    call_id: call.id.clone(),
                    fn_name: call.name.clone(),
                    fn_arguments: call.arguments.clone(),
                    thought_signatures: None,
                }));
            }
            ChatMessage::assistant(parts)
        }
        Message::Tool { id, name, result } => {
            ChatMessage::tool(ToolResponse::new(id, result.to_string()).with_fn_name(name))
        }
    })
}

#[async_trait]
impl Provider for GenaiProvider {
    fn scene_capabilities(&self) -> SceneCapabilities {
        use genai::adapter::AdapterKind::*;
        // genai 0.6.5 serializes seed in the OpenAI-compatible request,
        // Responses request and Ollama options. A configured endpoint may
        // still reject or ignore it. OpenCodeGo routes vary by model.
        let seed = match self.target.model.adapter_kind {
            OpenAI | OpenAIResp | Fireworks | Together | Groq | Aihubmix | Mimo | Moonshot
            | Nebius | Xai | DeepSeek | Zai | BigModel | Aliyun | Baidu | GithubCopilot
            | OpenRouter | Ollama | OllamaCloud => SceneSeed::RequestOnly,
            Anthropic | Gemini | Cohere | BedrockApi | MiniMax | Vertex => SceneSeed::Unsupported,
            _ => SceneSeed::Unknown,
        };
        SceneCapabilities {
            operations: None,
            seed,
        }
    }

    fn context_budget_bytes(&self) -> usize {
        self.budget
    }
    async fn models(&self) -> Result<Vec<Model>, String> {
        self.check_models().await.map(|models| {
            models
                .into_iter()
                .map(|id| Model {
                    name: id.clone(),
                    id,
                    reasoning: Vec::new(),
                    fast: false,
                    context_budget_bytes: None,
                })
                .collect()
        })
    }
    fn validate_content(&self, content: &[nucleus::message::MessagePart]) -> Result<(), String> {
        nucleus::message::validate(content)?;
        for part in content {
            if let nucleus::message::MessagePart::Attachment {
                mime_type, data, ..
            } = part
            {
                let text = mime_type.starts_with("text/") || mime_type == "application/json";
                if text {
                    String::from_utf8(nucleus::message::decode(data)?)
                        .map_err(|_| "The text attachment is not UTF-8.")?;
                }
                let media = mime_type.starts_with("image/") || mime_type == "application/pdf";
                if !(text || media) {
                    return Err("This direct provider does not support this file type. Use a capable ACP agent or a resource reference.".into());
                }
            }
        }
        Ok(())
    }
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        self.complete_seeded(system, messages, tools, None).await
    }

    async fn complete_seeded(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        seed: Option<u64>,
    ) -> Result<Reply, String> {
        for value in messages {
            if let Message::RichUser { content, .. } | Message::RichAssistant { content, .. } =
                value
            {
                self.validate_content(content)?;
            }
        }
        let request = ChatRequest::new(
            messages
                .iter()
                .filter(|message| !matches!(message, Message::Replay { .. }))
                .map(message)
                .collect::<Result<Vec<_>, _>>()?,
        )
        .with_system(system)
        .with_tools(
            tools
                .iter()
                .map(|tool| {
                    Tool::new(&tool.name)
                        .with_description(&tool.description)
                        .with_schema(tool.schema.clone())
                })
                .collect::<Vec<_>>(),
        );
        let mut options = ChatOptions::default().with_max_tokens(4096);
        if let Some(seed) = seed {
            if self.scene_capabilities().seed != SceneSeed::RequestOnly {
                return Err("This model adapter cannot forward a seed.".into());
            }
            options = options.with_seed(seed);
        }
        let response = self.client.exec_chat(self.target.clone(), request, Some(&options)).await
            .map_err(|_| "Provider request failed. Check the endpoint, model, API key and provider availability.".to_string())?;
        if matches!(
            response.stop_reason,
            Some(StopReason::MaxTokens(_) | StopReason::ContentFilter(_) | StopReason::Other(_))
        ) {
            return Err("The provider stopped before completing its reply. Try a shorter request or another model.".into());
        }
        let usage = Some(usage_report(&self.target, &response.usage));
        if response
            .content
            .iter()
            .any(|part| matches!(part, ContentPart::Binary(_)))
        {
            return Err("This direct adapter returned media output that it cannot save. Use a capable ACP agent for rich replies.".into());
        }
        let text = response.content.texts().join("\n");
        let calls = response
            .into_tool_calls()
            .into_iter()
            .map(|call| ToolCall {
                id: call.call_id,
                name: call.fn_name,
                arguments: call.fn_arguments,
                signatures: call.thought_signatures,
            })
            .collect();
        Ok(Reply {
            text,
            calls,
            usage,
            replay: Vec::new(),
        })
    }

    async fn stream(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        output: &dyn TextOutput,
    ) -> Result<Reply, String> {
        for value in messages {
            if let Message::RichUser { content, .. } | Message::RichAssistant { content, .. } =
                value
            {
                self.validate_content(content)?;
            }
        }
        let request = ChatRequest::new(
            messages
                .iter()
                .filter(|message| !matches!(message, Message::Replay { .. }))
                .map(message)
                .collect::<Result<Vec<_>, _>>()?,
        )
        .with_system(system)
        .with_tools(
            tools
                .iter()
                .map(|tool| {
                    Tool::new(&tool.name)
                        .with_description(&tool.description)
                        .with_schema(tool.schema.clone())
                })
                .collect::<Vec<_>>(),
        );
        let options = ChatOptions::default()
            .with_max_tokens(4096)
            .with_capture_usage(true)
            .with_capture_content(true)
            .with_capture_tool_calls(true);
        let mut stream = self
            .client
            .exec_chat_stream(self.target.clone(), request, Some(&options))
            .await
            .map_err(|_| "Provider request failed. Check the endpoint, model and credentials.")?
            .stream;
        let mut text = String::new();
        let mut dirty = false;
        let mut first = true;
        let mut flush = tokio::time::interval(std::time::Duration::from_millis(60));
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let event = tokio::select! {
                event = stream.next() => event,
                _ = flush.tick(), if dirty => {
                    output.update(&text).await?;
                    dirty = false;
                    continue;
                }
            };
            match event {
                Some(Ok(ChatStreamEvent::Chunk(chunk))) => {
                    if text.len() + chunk.content.len() > crate::runtime::MAX_CONTEXT_BYTES {
                        output.update(&text).await?;
                        return Err("The provider reply exceeded the text limit.".into());
                    }
                    text.push_str(&chunk.content);
                    dirty = true;
                    if first && !text.is_empty() {
                        output.update(&text).await?;
                        dirty = false;
                        first = false;
                    }
                }
                Some(Ok(ChatStreamEvent::End(end))) => {
                    if end.captured_content.as_ref().is_some_and(|content| {
                        content
                            .iter()
                            .any(|part| matches!(part, ContentPart::Binary(_)))
                    }) {
                        return Err("This direct adapter returned media output that it cannot save. Use a capable ACP agent for rich replies.".into());
                    }
                    let usage = end
                        .captured_usage
                        .as_ref()
                        .map(|usage| usage_report(&self.target, usage));
                    if let Some(usage) = &usage {
                        output.usage(usage.clone()).await?;
                    }
                    output.update(&text).await?;
                    if !matches!(
                        end.captured_stop_reason,
                        Some(
                            StopReason::Completed(_)
                                | StopReason::ToolCall(_)
                                | StopReason::StopSequence(_)
                        )
                    ) {
                        return Err("The provider stopped before completing its reply.".into());
                    }
                    let calls = end
                        .captured_into_tool_calls()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|call| ToolCall {
                            id: call.call_id,
                            name: call.fn_name,
                            arguments: call.fn_arguments,
                            signatures: call.thought_signatures,
                        })
                        .collect();
                    return Ok(Reply {
                        text,
                        calls,
                        usage,
                        replay: Vec::new(),
                    });
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => {
                    output.update(&text).await?;
                    return Err("The provider stream was interrupted before completion.".into());
                }
            }
        }
    }
}

fn usage_report(
    target: &genai::ServiceTarget,
    usage: &genai::chat::Usage,
) -> nucleus::operation::Usage {
    nucleus::operation::Usage::request(
        format!("genai · {}", target.model.model_name),
        usage.prompt_tokens.and_then(|value| value.try_into().ok()),
        usage
            .completion_tokens
            .and_then(|value| value.try_into().ok()),
        usage.total_tokens.and_then(|value| value.try_into().ok()),
    )
}

#[cfg(test)]
mod attachment_tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
    use nucleus::message::MessagePart;

    use super::*;

    fn file(name: &str, mime: &str, bytes: &[u8]) -> MessagePart {
        MessagePart::Attachment {
            name: name.into(),
            mime_type: mime.into(),
            data: B64.encode(bytes),
        }
    }

    fn provider() -> GenaiProvider {
        GenaiProvider::new(
            &Settings {
                provider: crate::config::ProviderKind("openai".into()),
                model: "fixture".into(),
                endpoint: "https://api.openai.com/v1/".into(),
                ..Default::default()
            },
            &Secret("fixture-key".into()),
        )
        .unwrap()
    }

    #[test]
    fn direct_text_and_csv_input_preserves_names_contents_and_accompanying_message() {
        let files = vec![
            file("note.txt", "text/plain", b"Marker 617"),
            file("table.csv", "text/csv", b"item,value\na,2\nb,3\n"),
        ];
        provider().validate_content(&files).unwrap();
        let supplied = message(&Message::RichUser {
            text: "Analyze both files".into(),
            content: files,
        })
        .unwrap();
        assert_eq!(
            supplied.content.texts(),
            vec![
                "Analyze both files",
                "Attached file: note.txt (text/plain)\nMarker 617",
                "Attached file: table.csv (text/csv)\nitem,value\na,2\nb,3\n",
            ]
        );
    }

    #[test]
    fn direct_unsupported_media_and_invalid_text_refuse_the_whole_request() {
        let provider = provider();
        for (name, mime) in [("clip.mp4", "video/mp4"), ("voice.wav", "audio/wav")] {
            assert!(
                provider
                    .validate_content(&[
                        file("note.txt", "text/plain", b"Keep this input"),
                        file(name, mime, b"bytes"),
                    ])
                    .unwrap_err()
                    .contains("does not support")
            );
        }
        let invalid = file("invalid.txt", "text/plain", &[0xff]);
        assert!(
            provider
                .validate_content(std::slice::from_ref(&invalid))
                .unwrap_err()
                .contains("UTF-8")
        );
        assert!(
            message(&Message::RichUser {
                text: "Inspect".into(),
                content: vec![invalid]
            })
            .is_err()
        );
    }
}
