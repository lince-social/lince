use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use agent_client_protocol::{
    AcpAgent, AcpAgentConfig, Agent, Client, ConnectionTo, UntypedMessage,
    schema::{ProtocolVersion, v1::*},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc, oneshot, watch};

mod check;
mod content;
mod launch;
mod options;
mod questions;
mod state;
pub mod terminal;
pub use agent_client_protocol::schema::v1::{
    AuthMethod, AuthMethodTerminal, AvailableCommandInput, SessionConfigOption,
};
pub use check::ConnectionCheck;
pub use launch::resolve;
pub(super) use options::OpenError;
pub use options::SessionOptions;
pub use questions::{Answer, QuestionRequest};
pub use state::SessionState;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub command: PathBuf,
    pub args: Vec<String>,
    pub directory: PathBuf,
    #[serde(skip)]
    pub scope: Option<crate::config::ProjectScope>,
    #[serde(default)]
    pub additional_directories: Vec<PathBuf>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    #[serde(default)]
    pub session_meta: serde_json::Map<String, Value>,
    #[serde(default)]
    pub options: BTreeMap<String, Value>,
}

impl Config {
    pub fn isolated(&self) -> bool {
        matches!(
            self.scope,
            Some(crate::config::ProjectScope::Folder | crate::config::ProjectScope::Bypass)
        )
    }

    pub fn same_program(&self, other: &Self) -> bool {
        self.command == other.command
            && self.args == other.args
            && self.directory == other.directory
            && self.environment == other.environment
    }

    pub fn requires_node(&self) -> bool {
        launch::requires_node(self)
    }

    pub fn validate(&mut self) -> Result<(), String> {
        if self.requires_node() {
            return Err("Node.js agent launchers are not supported. Open AI connections and choose a native Fiote subscription, API key, or local model connection.".into());
        }
        if self.command.as_os_str().is_empty()
            || self.args.len() > 32
            || self.environment.len() > 32
        {
            return Err(
                "Choose an agent executable and at most 32 arguments and environment entries."
                    .into(),
            );
        }
        if self.options.len() > 64 {
            return Err("Save at most 64 agent options.".into());
        }
        if self.options.iter().any(|(id, value)| {
            id.is_empty() || id.len() > 256 || !(value.is_string() || value.is_boolean())
        }) {
            return Err(
                "Agent options must have an identifier and a choice or toggle value.".into(),
            );
        }
        if !self.directory.is_absolute() || !self.directory.is_dir() {
            return Err("Choose an existing working folder using its full path.".into());
        }
        self.directory = self
            .directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if self.additional_directories.len() > 16 {
            return Err("Choose at most 16 additional directories.".into());
        }
        let mut directories = Vec::new();
        for path in &self.additional_directories {
            if !path.is_absolute() || !path.is_dir() {
                return Err(
                    "Additional directories must exist on the agent machine and use full paths."
                        .into(),
                );
            }
            let path = path.canonicalize().map_err(|error| error.to_string())?;
            if path != self.directory && !directories.contains(&path) {
                directories.push(path);
            }
        }
        self.additional_directories = directories;
        if nucleus::json::encoded_len(self).map_err(|error| error.to_string())? > 16_384 {
            return Err("Agent configuration exceeds 16 KiB.".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Permission {
    pub id: String,
    pub title: String,
    pub details: String,
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub kind: String,
}

#[async_trait::async_trait]
pub trait Output: crate::provider::TextOutput {
    async fn question(&self, _question: QuestionRequest) -> Result<Answer, String> {
        Ok(Answer::Cancel)
    }
    async fn activity(&self, value: Value) -> Result<(), String>;
    async fn permission(&self, request: Permission) -> Result<Option<String>, String>;
    async fn content(&self, _part: nucleus::message::MessagePart) -> Result<(), String> {
        Err("This output does not support rich agent replies.".into())
    }
}

struct Compact;

#[async_trait::async_trait]
impl crate::provider::TextOutput for Compact {
    async fn update(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl Output for Compact {
    async fn activity(&self, _: Value) -> Result<(), String> {
        Ok(())
    }
    async fn permission(&self, _: Permission) -> Result<Option<String>, String> {
        Ok(None)
    }
}

#[derive(Default)]
struct Buffer<'a> {
    pending: Option<futures::future::BoxFuture<'a, Result<(), String>>>,
    text: String,
    dirty: bool,
    message_id: Option<String>,
    denied: bool,
}

impl<'a> Buffer<'a> {
    fn schedule(&mut self, output: &'a dyn Output) {
        let text = self.text.clone();
        self.dirty = false;
        self.pending = Some(Box::pin(async move { output.update(&text).await }));
    }

    async fn saved(&mut self) -> Result<(), String> {
        let Some(write) = self.pending.as_mut() else {
            return Ok(());
        };
        let result = write.await;
        self.pending = None;
        result
    }

    async fn flush(&mut self, output: &dyn Output) -> Result<(), String> {
        let previous = self.saved().await;
        if !self.dirty {
            return previous;
        }
        self.dirty = false;
        previous.and(output.update(&self.text).await)
    }

    async fn collect(
        &mut self,
        session: &str,
        events: &mut mpsc::Receiver<Event>,
        output: &'a dyn Output,
        stop: &mut watch::Receiver<bool>,
        response: impl Future<Output = Result<StopReason, String>>,
    ) -> Result<Option<StopReason>, String> {
        tokio::pin!(response);
        let mut flush = tokio::time::interval(Duration::from_millis(60));
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = cancelled(stop) => return Ok(None),
                saved = self.saved(), if self.pending.is_some() => saved?,
                _ = flush.tick(), if self.dirty && self.pending.is_none() => self.schedule(output),
                event = events.recv() => {
                    let event = event.ok_or("The agent connection closed.")?;
                    Connection::apply(event, session, self, output, stop).await?;
                }
                result = &mut response => {
                    while let Ok(event) = events.try_recv() {
                        Connection::apply(event, session, self, output, stop).await?;
                    }
                    return result.map(Some);
                }
            }
        }
    }
}

fn permission_details(mut details: Value) -> String {
    if let Some(fields) = details.as_object_mut() {
        fields.retain(|_, v| !v.is_null());
        if fields.is_empty() {
            return "The agent gave no further details.".into();
        }
        if fields.len() == 1
            && let Some(input) = fields.get("input").and_then(Value::as_object)
            && input.len() == 1
            && let Some(path) = input.get("path").and_then(Value::as_str)
            && !path.is_empty()
            && !path.chars().any(char::is_control)
        {
            return format!("Path · {path}");
        }
    }
    details.to_string()
}

enum Event {
    Question(QuestionRequest, oneshot::Sender<CreateElicitationResponse>),
    Update(SessionNotification),
    Permission(
        RequestPermissionRequest,
        oneshot::Sender<RequestPermissionResponse>,
    ),
}

pub struct Connection {
    questions: questions::Questions,
    peer: ConnectionTo<Agent>,
    pub info: InitializeResponse,
    pub directory: PathBuf,
    pub scope: Option<crate::config::ProjectScope>,
    events: Mutex<mpsc::Receiver<Event>>,
    task: Task,
    closed: watch::Sender<bool>,
    active: Arc<AtomicBool>,
    states: Arc<Mutex<BTreeMap<String, SessionState>>>,
}

struct Task(tokio::task::JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Active(Arc<AtomicBool>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub async fn cancelled(stop: &mut watch::Receiver<bool>) {
    while !*stop.borrow_and_update() {
        if stop.changed().await.is_err() {
            break;
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.closed.send(true);
        self.task.0.abort();
    }
}

fn failure(error: impl std::fmt::Display) -> String {
    format!("Agent connection failed: {error}")
}

impl Connection {
    pub async fn logout(&self) -> Result<(), String> {
        if self.info.agent_capabilities.auth.logout.is_none() {
            return Err(
                "This agent does not advertise logout. Use its account settings to sign out."
                    .into(),
            );
        }
        tokio::time::timeout(
            Duration::from_secs(30),
            self.peer.send_request(LogoutRequest::new()).block_task(),
        )
        .await
        .map_err(|_| "Agent logout timed out.".to_string())?
        .map_err(failure)?;
        Ok(())
    }
    pub async fn open(config: &Config) -> Result<Arc<Self>, String> {
        let mut config = config.clone();
        config.validate()?;
        let isolated = config.isolated();
        let agent = AcpAgent::new(launch::agent_config(&config)?);
        let (events, receiver) = mpsc::channel(256);
        let notices = events.clone();
        let question_events = events.clone();
        let (ready, initialized) = oneshot::channel();
        let (closed, mut closing) = watch::channel(false);
        let active = Arc::new(AtomicBool::new(false));
        let receive_updates = active.clone();
        let receive_permissions = active.clone();
        let receive_questions = active.clone();
        let questions = questions::Questions::default();
        let question_updates = questions.clone();
        let question_closed = closed.subscribe();
        let states = Arc::new(Mutex::new(BTreeMap::<String, SessionState>::new()));
        let state_updates = states.clone();
        let task = Task(tokio::spawn(async move {
            let ready = Arc::new(std::sync::Mutex::new(Some(ready)));
            let setup = ready.clone();
            let result = Client
                .builder()
                .on_receive_notification(
                    async move |message: UntypedMessage, _cx| {
                        if message.method() != "session/update" {
                            return Ok(());
                        }
                        if message.params().to_string().len() > 8 * 1024 * 1024 {
                            return Err(agent_client_protocol::Error::invalid_params());
                        }
                        let notice: SessionNotification =
                            serde_json::from_value(message.params().clone())
                                .map_err(|_| agent_client_protocol::Error::invalid_params())?;
                        {
                            let mut states = state_updates.lock().await;
                            let id = notice.session_id.to_string();
                            if states.len() < 16 || states.contains_key(&id) {
                                states.entry(id).or_default().update(&notice.update);
                            }
                        }
                        if !receive_updates.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        notices
                            .send(Event::Update(notice))
                            .await
                            .map_err(|_| agent_client_protocol::Error::internal_error())
                    },
                    agent_client_protocol::on_receive_notification!(),
                )
                .on_receive_request(
                    async move |request: RequestPermissionRequest, responder, _cx| {
                        let (reply, received) = oneshot::channel();
                        let response = if receive_permissions.load(Ordering::Acquire)
                            && events.send(Event::Permission(request, reply)).await.is_ok()
                        {
                            received.await.unwrap_or_else(|_| {
                                RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled)
                            })
                        } else {
                            RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled)
                        };
                        responder.respond(response)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: CreateElicitationRequest, responder, _cx| {
                        let response = questions::receive(
                            request,
                            &question_events,
                            &receive_questions,
                            &question_updates,
                            question_closed.clone(),
                        )
                        .await?;
                        responder.respond(response)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .connect_with(agent, move |peer: ConnectionTo<Agent>| async move {
                    let info =
                        peer
                            .send_request(
                                InitializeRequest::new(ProtocolVersion::V1)
                                    .client_capabilities(
                                        ClientCapabilities::new()
                                            .auth(AuthCapabilities::new().terminal(!isolated))
                                            .elicitation(
                                                ElicitationCapabilities::new()
                                                    .form(ElicitationFormCapabilities::new())
                                                    .url(ElicitationUrlCapabilities::new()),
                                            )
                                            .session(
                                                ClientSessionCapabilities::new().config_options(
                                                    SessionConfigOptionsCapabilities::new()
                                                        .boolean(
                                                            BooleanConfigOptionCapabilities::new(),
                                                        ),
                                                ),
                                            ),
                                    )
                                    .client_info(Implementation::new(
                                        "lince",
                                        env!("CARGO_PKG_VERSION"),
                                    )),
                            )
                            .block_task()
                            .await?;
                    if let Some(ready) = setup
                        .lock()
                        .expect("the agent initialization lock was poisoned")
                        .take()
                    {
                        let _ = ready.send(Ok((peer, info)));
                    }
                    let _ = closing.changed().await;
                    Ok(())
                })
                .await;
            if let Some(ready) = ready
                .lock()
                .expect("the agent initialization lock was poisoned")
                .take()
            {
                let _ = ready
                    .send(Err(result.err().map(failure).unwrap_or_else(|| {
                        "The agent stopped before initialization.".into()
                    })));
            }
        }));
        match tokio::time::timeout(Duration::from_secs(30), initialized).await {
            Ok(Ok(Ok((peer, info)))) => Ok(Arc::new(Self {
                peer,
                questions,
                info,
                directory: config.directory,
                scope: config.scope,
                events: Mutex::new(receiver),
                task,
                closed,
                active,
                states,
            })),
            result => {
                task.0.abort();
                let reason = match result {
                    Ok(Ok(Err(error))) => error,
                    _ => "The agent did not initialize within 30 seconds. Check its executable and installation.".into(),
                };
                Err(if isolated {
                    format!("{reason} {}", launch::ISOLATED_AGENT)
                } else {
                    reason
                })
            }
        }
    }

    pub fn close(&self) {
        let _ = self.closed.send(true);
        self.task.0.abort();
    }

    pub fn is_closed(&self) -> bool {
        self.task.0.is_finished()
    }

    pub async fn extension(&self, method: &str, params: Value) -> Result<Value, String> {
        tokio::time::timeout(Duration::from_secs(30), self.extension_wait(method, params))
            .await
            .map_err(|_| "The agent setup request timed out.".to_string())?
    }

    pub async fn extension_wait(&self, method: &str, params: Value) -> Result<Value, String> {
        self.peer
            .send_request(UntypedMessage::new(method, params).map_err(failure)?)
            .block_task()
            .await
            .map_err(failure)
    }

    pub async fn authenticate(&self, method: &str) -> Result<(), String> {
        self.peer
            .send_request(AuthenticateRequest::new(method.to_string()))
            .block_task()
            .await
            .map_err(failure)?;
        Ok(())
    }

    pub async fn session(
        &self,
        config: &Config,
        server: crate::config::ToolConnection,
        previous: Option<&str>,
    ) -> Result<String, String> {
        self.session_with_tools(config, Some(server), previous)
            .await
    }

    pub async fn session_with_tools(
        &self,
        config: &Config,
        server: Option<crate::config::ToolConnection>,
        previous: Option<&str>,
    ) -> Result<String, String> {
        self.validate_directories(config)?;
        if config.isolated() && server.is_some() {
            return Err("The local tool bridge requires network access and is unavailable under folder isolation.".into());
        }
        let mcp = match server {
            None => Vec::new(),
            Some(server) => {
                if self.info.agent_capabilities.mcp_capabilities.http {
                    vec![McpServer::Http(
                        McpServerHttp::new("lince", server.url).headers(vec![HttpHeader::new(
                            "Authorization",
                            format!("Bearer {}", server.token.0),
                        )]),
                    )]
                } else if let Some(command) = crate::adapters::bundled_executable() {
                    vec![McpServer::Stdio(
                        McpServerStdio::new("lince", command)
                            .args(vec!["--mcp-stdio".into()])
                            .env(vec![
                                EnvVariable::new("LINCE_MCP_URL", server.url),
                                EnvVariable::new("LINCE_MCP_TOKEN", server.token.0.clone()),
                            ]),
                    )]
                } else {
                    return Err("Lince's stdio tool bridge is unavailable in this executable. Chat-only session checks still work.".into());
                }
            }
        };
        let (id, options) = if let Some(previous) =
            previous.filter(|_| self.info.agent_capabilities.load_session)
        {
            let response = self
                .peer
                .send_request(
                    LoadSessionRequest::new(previous.to_string(), &config.directory)
                        .additional_directories(config.additional_directories.clone())
                        .mcp_servers(mcp),
                )
                .block_task()
                .await
                .map_err(failure)?;
            (
                previous.to_string(),
                response.config_options.unwrap_or_default(),
            )
        } else {
            let response = self
                .peer
                .send_request(
                    NewSessionRequest::new(&config.directory)
                        .additional_directories(config.additional_directories.clone())
                        .mcp_servers(mcp)
                        .meta(config.session_meta.clone()),
                )
                .block_task()
                .await
                .map_err(failure)?;
            (
                response.session_id.to_string(),
                response.config_options.unwrap_or_default(),
            )
        };
        let mut session_options = SessionOptions {
            session: id.clone(),
            options,
        };
        self.apply_options(&mut session_options, &config.options)
            .await?;
        self.remember_options(&session_options).await;
        let mut events = self.events.lock().await;
        while let Ok(event) = events.try_recv() {
            if let Event::Permission(_, reply) = event {
                let _ = reply.send(RequestPermissionResponse::new(
                    RequestPermissionOutcome::Cancelled,
                ));
            }
        }
        Ok(id)
    }

    pub async fn compact(&self, session: &str, stop: watch::Receiver<bool>) -> Result<(), String> {
        self.prompt(session, "/compact".into(), &Compact, stop)
            .await
            .map(|_| ())
    }

    pub async fn prompt(
        &self,
        session: &str,
        prompt: String,
        output: &dyn Output,
        mut stop: watch::Receiver<bool>,
    ) -> Result<String, String> {
        if prompt.len() > 512 * 1024 {
            return Err(
                "This conversation exceeds the agent context limit. Start a new thread.".into(),
            );
        }
        let result = self
            .run_prompt(
                session,
                vec![ContentBlock::Text(TextContent::new(prompt))],
                output,
                &mut stop,
            )
            .await;
        if result.is_err() {
            self.close();
        }
        result
    }

    async fn run_prompt(
        &self,
        session: &str,
        prompt: Vec<ContentBlock>,
        output: &dyn Output,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<String, String> {
        let mut events = self.events.lock().await;
        if *stop.borrow() {
            return Err("Stopped by you.".into());
        }
        self.active.store(true, Ordering::Release);
        let _active = Active(self.active.clone());
        let response = self
            .peer
            .send_request(PromptRequest::new(session.to_string(), prompt))
            .block_task();
        tokio::pin!(response);
        let mut buffer = Buffer::default();
        let result = buffer
            .collect(session, &mut events, output, stop, async {
                response
                    .as_mut()
                    .await
                    .map(|reply| reply.stop_reason)
                    .map_err(failure)
            })
            .await;
        let reason = match result {
            Ok(Some(reason)) => reason,
            Ok(None) => {
                let _ = self
                    .peer
                    .send_notification(CancelNotification::new(session.to_string()));
                let (saved, stopped) = tokio::join!(
                    buffer.flush(output),
                    tokio::time::timeout(Duration::from_secs(5), &mut response)
                );
                if stopped.is_err() {
                    self.close();
                }
                saved?;
                return Err("Stopped by you. Completed tool operations remain saved.".into());
            }
            Err(error) => {
                let _ = buffer.flush(output).await;
                return Err(error);
            }
        };
        buffer.flush(output).await?;
        match reason {
            StopReason::EndTurn => Ok(buffer.text),
            StopReason::Cancelled if buffer.denied => {
                Err("Stopped by you. You denied the agent's request.".into())
            }
            StopReason::Cancelled => Err("The agent cancelled this reply.".into()),
            StopReason::Refusal => Err("The agent declined this request.".into()),
            StopReason::MaxTokens => Err("The agent reached its reply length limit.".into()),
            StopReason::MaxTurnRequests => {
                Err("The agent reached its request limit for this turn.".into())
            }
            _ => Err("The agent stopped before finishing the reply.".into()),
        }
    }

    async fn apply(
        event: Event,
        session: &str,
        buffer: &mut Buffer<'_>,
        output: &dyn Output,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), String> {
        match event {
            Event::Update(notice) if notice.session_id.to_string() == session => {
                match notice.update {
                    SessionUpdate::AgentMessageChunk(chunk) => {
                        if chunk.message_id.as_ref().is_some_and(|id| {
                            buffer.message_id.as_deref() != Some(id.to_string().as_str())
                        }) {
                            buffer.flush(output).await?;
                            buffer.message_id = chunk.message_id.as_ref().map(ToString::to_string);
                            output.activity(json!({"sessionUpdate":"message_boundary","messageId":chunk.message_id})).await?;
                        }
                        if let ContentBlock::Text(chunk) = chunk.content {
                            if buffer.text.len() + chunk.text.len() > 60_000 {
                                return Err(
                                    "The agent reply reached Lince's message size limit.".into()
                                );
                            }
                            buffer.text.push_str(&chunk.text);
                            output.preview("", &buffer.text, &chunk.text);
                            buffer.dirty = true;
                        } else {
                            buffer.flush(output).await?;
                            output.content(content::from_agent(chunk.content)?).await?;
                        }
                    }
                    update => {
                        buffer.flush(output).await?;
                        output
                            .activity(serde_json::to_value(update).map_err(failure)?)
                            .await?
                    }
                }
            }
            Event::Question(request, reply) => {
                if request.session.as_deref() != Some(session) {
                    let _ = reply.send(CreateElicitationResponse::new(ElicitationAction::Cancel));
                    return Ok(());
                }
                buffer.flush(output).await?;
                let answer = tokio::select! {
                    biased;
                    _ = cancelled(stop) => Answer::Cancel,
                    result = output.question(request.clone()) => result?,
                };
                let _ = reply.send(request.response(answer)?);
            }
            Event::Permission(request, reply) => {
                if request.session_id.to_string() != session {
                    let _ = reply.send(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Cancelled,
                    ));
                    return Ok(());
                }
                buffer.flush(output).await?;
                let permission = Permission {
                    id: request.tool_call.tool_call_id.to_string(),
                    title: request
                        .tool_call
                        .fields
                        .title
                        .clone()
                        .unwrap_or_else(|| "Agent tool request".into()),
                    details: permission_details(json!({
                        "input":request.tool_call.fields.raw_input,
                        "locations":request.tool_call.fields.locations,
                        "content":request.tool_call.fields.content,
                    })),
                    options: request
                        .options
                        .iter()
                        .map(|choice| Choice {
                            id: choice.option_id.to_string(),
                            label: choice.name.clone(),
                            kind: match choice.kind {
                                PermissionOptionKind::AllowOnce => "allow_once",
                                PermissionOptionKind::AllowAlways => "allow_always",
                                PermissionOptionKind::RejectOnce => "reject_once",
                                PermissionOptionKind::RejectAlways => "reject_always",
                                _ => "",
                            }
                            .into(),
                        })
                        .collect(),
                };
                let chosen = tokio::select! {
                    biased;
                    _ = cancelled(stop) => None,
                    result = output.permission(permission) => result?,
                };
                let selected = chosen.and_then(|id| {
                    request
                        .options
                        .iter()
                        .find(|choice| choice.option_id.to_string() == id)
                });
                buffer.denied = selected.is_some_and(|choice| {
                    matches!(
                        choice.kind,
                        PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways
                    )
                });
                let outcome = match selected {
                    Some(choice) => RequestPermissionOutcome::Selected(
                        SelectedPermissionOutcome::new(choice.option_id.clone()),
                    ),
                    None => RequestPermissionOutcome::Cancelled,
                };
                let _ = reply.send(RequestPermissionResponse::new(outcome));
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use tokio::sync::Notify;

    #[derive(Default)]
    struct SlowOutput {
        started: Notify,
        release: Notify,
        delivered: Mutex<Vec<String>>,
        previews: std::sync::Mutex<Vec<String>>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl crate::provider::TextOutput for SlowOutput {
        fn preview(&self, _: &str, text: &str, _: &str) {
            self.previews.lock().unwrap().push(text.into());
        }

        async fn update(&self, text: &str) -> Result<(), String> {
            if text == "A" {
                self.started.notify_one();
                self.release.notified().await;
                if self.fail {
                    return Err("prefix failed".into());
                }
            }
            self.delivered.lock().await.push(text.into());
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl Output for SlowOutput {
        async fn activity(&self, value: Value) -> Result<(), String> {
            let name = value["sessionUpdate"].as_str().unwrap().to_owned();
            self.delivered.lock().await.push(name);
            Ok(())
        }
        async fn permission(&self, _: Permission) -> Result<Option<String>, String> {
            self.delivered.lock().await.push("permission".into());
            Ok(None)
        }
    }

    fn notice(update: Value) -> Event {
        Event::Update(serde_json::from_value(json!({"sessionId":"s","update":update})).unwrap())
    }

    fn chunk(text: &str) -> Event {
        notice(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}))
    }

    #[tokio::test(start_paused = true)]
    async fn slow_save_does_not_block_text_and_all_exits_drain_the_latest_snapshot() {
        for ending in [
            "complete",
            "stop",
            "disconnect",
            "provider failure",
            "prefix failed",
        ] {
            let output = SlowOutput {
                fail: ending == "prefix failed",
                ..Default::default()
            };
            let (sender, mut events) = mpsc::channel(1);
            let mut sender = Some(sender);
            let (stop, mut cancelled) = watch::channel(false);
            let (done, reply) = oneshot::channel();
            let mut done = Some(done);
            let mut buffer = Buffer::default();
            let reader = async {
                let result = buffer
                    .collect("s", &mut events, &output, &mut cancelled, async {
                        reply.await.unwrap()
                    })
                    .await;
                buffer.flush(&output).await.unwrap();
                result
            };
            let producer = async {
                let tx = sender.as_ref().unwrap();
                tx.send(chunk("A")).await.unwrap();
                output.started.notified().await;
                for text in ["B", "C", "…"] {
                    tx.send(chunk(text)).await.unwrap();
                }
                drop(tx.reserve().await.unwrap());
                assert_eq!(*output.previews.lock().unwrap(), ["A", "AB", "ABC", "ABC…"]);
                assert!(output.delivered.lock().await.is_empty());
                match ending {
                    "complete" => done.take().unwrap().send(Ok(StopReason::EndTurn)).unwrap(),
                    "provider failure" => done.take().unwrap().send(Err(ending.into())).unwrap(),
                    "stop" => stop.send(true).unwrap(),
                    "disconnect" => drop(sender.take()),
                    _ => {}
                }
                output.release.notify_one();
            };
            let (result, ()) = tokio::time::timeout(Duration::from_secs(2), async {
                tokio::join!(reader, producer)
            })
            .await
            .unwrap();
            match ending {
                "complete" => assert!(matches!(result, Ok(Some(StopReason::EndTurn)))),
                "stop" => assert!(matches!(result, Ok(None))),
                "disconnect" => assert!(result.unwrap_err().contains("closed")),
                _ => assert_eq!(result.unwrap_err(), ending),
            }
            let saved = output.delivered.lock().await;
            if output.fail {
                assert_eq!(*saved, ["ABC…"]);
            } else {
                assert_eq!(*saved, ["A", "ABC…"]);
            }
        }
    }

    #[tokio::test]
    async fn boundary_activity_and_permission_follow_their_own_text() {
        let output = SlowOutput::default();
        let mut buffer = Buffer::default();
        let (_tx, mut stop) = watch::channel(false);
        Connection::apply(chunk("A"), "s", &mut buffer, &output, &mut stop)
            .await
            .unwrap();
        buffer.schedule(&output);
        output.release.notify_one();
        let (respond, response) = oneshot::channel();
        let permission = serde_json::from_value(json!({
            "sessionId":"s",
            "toolCall":{"toolCallId":"one","title":"Read","kind":"read"},
            "options":[{"optionId":"yes","name":"Yes","kind":"allow_once"}]
        }))
        .unwrap();
        for event in [
            chunk("B"),
            notice(
                json!({"sessionUpdate":"agent_message_chunk","messageId":"second","content":{"type":"text","text":"C"}}),
            ),
            notice(
                json!({"sessionUpdate":"tool_call","toolCallId":"one","title":"Read","status":"pending"}),
            ),
            chunk("D"),
            Event::Permission(permission, respond),
        ] {
            Connection::apply(event, "s", &mut buffer, &output, &mut stop)
                .await
                .unwrap();
        }
        response.await.unwrap();
        assert_eq!(
            *output.delivered.lock().await,
            [
                "A",
                "AB",
                "message_boundary",
                "ABC",
                "tool_call",
                "ABCD",
                "permission"
            ]
        );
    }
}
