// non-lean-yet

use async_trait::async_trait;
use futures::StreamExt;
use genai::chat::{
    ChatMessage, ChatOptions, ChatRequest, ChatStreamEvent, ContentPart, StopReason, Tool,
    ToolResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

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

    /// Total time for a single model request. Providers with their own
    /// inactivity limit can allow more time for a progressing stream.
    fn stream_timeout(&self) -> Duration {
        REQUEST_TIMEOUT
    }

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

const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_LIMIT: Duration = Duration::from_secs(600);
const REPLY_LIMIT: &str = "The model reached its reply limit. Try a smaller step or another model.";

pub struct GenaiProvider {
    client: genai::Client,
    /// The connection the model list is read through: the model library's own keeps only
    /// identifiers.
    http: reqwest::Client,
    target: genai::ServiceTarget,
    budget: usize,
}

/// The most bytes a model list may take.
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

/// A model list in OpenAI's shape (`data[]`, each with an `id`) as models, each named by its
/// `display_name` or `name` when the service gives one, else by its identifier. A context window
/// it states in tokens (`context_length` or `context_window`) becomes a context limit, as the
/// ChatGPT catalog's does.
pub fn listed_models(value: &Value) -> Result<Vec<Model>, String> {
    let items = value["data"]
        .as_array()
        .ok_or("The endpoint returned no model list.")?;
    if items.len() > 4096 {
        return Err("The model catalog exceeds its limits.".into());
    }
    items
        .iter()
        .map(|item| -> Result<Model, String> {
            let id = item["id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
                .ok_or("The endpoint listed an invalid model identifier.")?;
            let name = ["display_name", "name"]
                .iter()
                .filter_map(|field| item[*field].as_str())
                .map(str::trim)
                .find(|name| !name.is_empty() && !name.chars().any(char::is_control))
                .unwrap_or(id);
            let context_budget_bytes = item["context_length"]
                .as_u64()
                .or_else(|| item["context_window"].as_u64())
                .filter(|tokens| *tokens >= 4096)
                .map(|tokens| {
                    tokens
                        .saturating_mul(3)
                        .min(crate::runtime::MAX_CONTEXT_BYTES as u64) as usize
                });
            Ok(Model {
                id: id.into(),
                name: name.chars().take(256).collect(),
                reasoning: Vec::new(),
                fast: false,
                context_budget_bytes,
            })
        })
        .collect()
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
        let models = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            self.client
                .all_model_names(self.target.model.adapter_kind, config),
        )
        .await
        .map_err(|_| "The provider took too long to list models.")?
        .map_err(|_| match self.target.model.adapter_kind {
            genai::adapter::AdapterKind::Ollama => {
                "Could not list models. Check that Ollama is running and the server address is correct."
            }
            _ => "Could not list models. Check the provider address and sign-in details.",
        })?;
        if models.len() > 4096 || models.iter().any(|name| name.len() > 256) {
            return Err("The model catalog exceeds its limits.".into());
        }
        Ok(models)
    }

    /// The models the endpoint lists, with the human names the model library drops. A service
    /// that lists them in OpenAI's shape is asked here, `GET …/models` with the account's key when
    /// it has one (Anthropic's takes it as `x-api-key`); any other is listed through the model
    /// library and named by its identifiers.
    async fn named_models(&self) -> Result<Vec<Model>, String> {
        use genai::adapter::AdapterKind::*;
        let key = self
            .target
            .auth
            .single_key_value()
            .ok()
            .filter(|key| !key.is_empty());
        let request = self
            .http
            .get(format!("{}models", self.target.endpoint.base_url()));
        let request = match self.target.model.adapter_kind {
            Anthropic => {
                let request = request.header("anthropic-version", "2023-06-01");
                match key {
                    Some(key) => {
                        let mut value = reqwest::header::HeaderValue::from_str(&key)
                            .map_err(|_| "The saved key cannot be sent to this provider.")?;
                        value.set_sensitive(true);
                        request.header("x-api-key", value)
                    }
                    None => request,
                }
            }
            OpenAI | OpenAIResp | Fireworks | Together | Groq | Aihubmix | Mimo | Moonshot
            | Nebius | Xai | DeepSeek | Zai | BigModel | GithubCopilot | OpenCodeGo
            | OpenRouter => match key {
                Some(key) => request.bearer_auth(key),
                None => request,
            },
            _ => {
                return self.check_models().await.map(|models| {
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
                });
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), read_list(request))
            .await
            .map_err(|_| "The provider took too long to list models.".to_string())?
    }

    pub fn new(settings: &Settings, key: &Secret) -> Result<Self, String> {
        let adapter = genai::adapter::AdapterKind::from_lower_str(&settings.provider.0)
            .ok_or("This provider adapter is unavailable.")?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(15))
            // A local model can stream a tool call for longer than two
            // minutes. Bound silence separately from the whole response.
            .read_timeout(REQUEST_TIMEOUT)
            .timeout(STREAM_LIMIT)
            .build()
            .map_err(|_| "Cannot initialize the provider connection.")?;
        Ok(Self {
            budget: settings
                .context_budget_bytes
                .unwrap_or(crate::runtime::MAX_CONTEXT_BYTES),
            client: genai::Client::builder().with_reqwest(http.clone()).build(),
            http,
            target: genai::ServiceTarget {
                endpoint: genai::resolver::Endpoint::from_owned(settings.endpoint.clone()),
                auth: genai::resolver::AuthData::from_single(key.0.clone()),
                model: genai::ModelIden::new(adapter, settings.model.clone()),
            },
        })
    }
}

/// Report a sign-in or model repair without copying the provider's response body.
fn refused(error: &genai::Error) -> Option<String> {
    let (status, body) = match error {
        genai::Error::WebModelCall { webc_error, .. }
        | genai::Error::WebAdapterCall { webc_error, .. } => match webc_error {
            genai::webc::Error::ResponseFailedStatus { status, body, .. } => {
                (status.as_u16(), body.as_str())
            }
            _ => return None,
        },
        genai::Error::HttpError { status, body, .. } => (status.as_u16(), body.as_str()),
        genai::Error::ChatResponse { body, .. } if super::native::model_unavailable(body) => {
            return Some(super::native::MODEL_UNAVAILABLE.into());
        }
        // A stream refused at its start carries the HTTP error inside.
        genai::Error::WebStream { error, cause, .. } => {
            if let Some(inner) = error.downcast_ref::<genai::Error>() {
                return refused(inner);
            }
            let code = if cause.contains("Status: 401") {
                401
            } else if cause.contains("Status: 403") {
                403
            } else if cause.contains("Status: 404") {
                404
            } else if cause.contains("Status: 400") {
                400
            } else if cause.contains("Status: 422") {
                422
            } else {
                return None;
            };
            (
                code,
                cause.split_once("Body: ").map_or("", |(_, body)| body),
            )
        }
        _ => return None,
    };
    if matches!(status, 400 | 403 | 404 | 422)
        && body.len() <= 8192
        && let Ok(value) = serde_json::from_str(body)
        && super::native::model_unavailable(&value)
    {
        return Some(super::native::MODEL_UNAVAILABLE.into());
    }
    match status {
        401 => Some("Authentication failed. Reconnect this account. (HTTP 401)".into()),
        403 => Some("The account or workspace does not authorize this request. (HTTP 403)".into()),
        404 => Some("The model or provider address was not found. Check the model in Thread details and the address in Providers. (HTTP 404)".into()),
        _ => None,
    }
}

/// The models a `GET …/models` lists, read up to [`MAX_LIST_BYTES`].
async fn read_list(request: reqwest::RequestBuilder) -> Result<Vec<Model>, String> {
    let response = request
        .send()
        .await
        .map_err(|_| "Could not list models. Check the provider address.")?;
    let status = response.status();
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "The model list was interrupted.")?;
        if bytes.len() + chunk.len() > MAX_LIST_BYTES {
            return Err("The model catalog exceeds its limits.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        return Err(super::native::http_error(status, &value));
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "The endpoint returned an invalid model list.")?;
    listed_models(&value)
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
    fn stream_timeout(&self) -> Duration {
        STREAM_LIMIT
    }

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
        self.named_models().await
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
            .map_err(|error| refused(&error).unwrap_or_else(|| "Provider request failed. Check the endpoint, model, API key and provider availability.".to_string()))?;
        if matches!(response.stop_reason, Some(StopReason::MaxTokens(_))) {
            return Err(REPLY_LIMIT.into());
        }
        if matches!(
            response.stop_reason,
            Some(StopReason::ContentFilter(_) | StopReason::Other(_))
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
            .map_err(|error| {
                refused(&error).unwrap_or_else(|| {
                    "Provider request failed. Check the endpoint, model and credentials.".into()
                })
            })?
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
                    if matches!(end.captured_stop_reason, Some(StopReason::MaxTokens(_))) {
                        return Err(REPLY_LIMIT.into());
                    }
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
                Some(Err(error)) => {
                    output.update(&text).await?;
                    return Err(refused(&error).unwrap_or_else(|| {
                        "The provider stream was interrupted before completion.".into()
                    }));
                }
                None => {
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
#[test]
fn a_model_refusal_offers_repair_without_echoing_provider_details() {
    let repair = |body: &str| {
        refused(&genai::Error::HttpError {
            status: reqwest::StatusCode::BAD_REQUEST,
            canonical_reason: "Bad Request".into(),
            body: body.into(),
        })
    };
    let answer = repair(r#"{"error":{"message":"Unknown model private-model."}}"#);
    assert_eq!(answer.as_deref(), Some(super::native::MODEL_UNAVAILABLE));
    for body in [
        r#"{"code":"invalid_request_error","type":"model_not_found"}"#,
        r#"{"error":"model 'private-path' not found"}"#,
        r#"{"error":{"message":"The model 'private' does not exist or you do not have access."}}"#,
    ] {
        assert_eq!(
            repair(body).as_deref(),
            Some(super::native::MODEL_UNAVAILABLE)
        );
        let native = super::native::http_error(
            reqwest::StatusCode::BAD_REQUEST,
            &serde_json::from_str(body).unwrap(),
        );
        assert!(native.starts_with(super::native::MODEL_UNAVAILABLE));
        assert!(!native.contains("private"));
    }
    assert_eq!(repair(r#"{"error":{"message":"Malformed request"}}"#), None);
    assert_eq!(
        repair(r#"{"error":{"message":"The request does not exist."}}"#),
        None
    );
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
