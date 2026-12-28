use super::*;
use fiote::{acp, communication::check::CheckedAgent, config::AgentActivity, provider::TextOutput};
use serde_json::{Value, json};
use tokio::sync::oneshot;

mod check;
mod live;
pub(super) mod login;
mod options;
pub(super) mod questions;

struct Runtime {
    record: String,
    connection: Arc<acp::Connection>,
    session: String,
    config: acp::Config,
    context: String,
    fresh: std::sync::atomic::AtomicBool,
    settings: Mutex<()>,
    tools: transport::native::NativeTools,
    server: Option<transport::mcp::Connection>,
}

impl Runtime {
    async fn close(&self) {
        self.connection.close();
        if let Some(server) = &self.server {
            server.close().await;
        }
    }
}

struct PendingPermission {
    record: String,
    thread: String,
    request: acp::Permission,
    response: oneshot::Sender<Option<String>>,
}

#[derive(Default)]
pub(super) struct Agents {
    terminals: Mutex<HashMap<String, (String, Arc<acp::terminal::LoginTerminal>)>>,
    sessions: Arc<Mutex<HashMap<(String, String), Arc<Runtime>>>>,
    pub info: Arc<Mutex<HashMap<String, Value>>>,
    discovery: Mutex<HashMap<String, (acp::Config, Arc<acp::Connection>)>>,
    permissions: Arc<Mutex<HashMap<String, PendingPermission>>>,
    activity: Arc<Mutex<HashMap<(String, String), (String, String)>>>,
    options: Mutex<HashMap<String, options::Preview>>,
    restart: Mutex<std::collections::HashSet<(String, String)>>,
}

#[derive(Clone, Copy)]
pub(super) enum Scope<'a> {
    Record(&'a str),
    Thread(&'a str),
}

impl Scope<'_> {
    fn includes(self, record: &str, thread: Option<&str>) -> bool {
        match self {
            Self::Record(id) => record == id,
            Self::Thread(id) => thread == Some(id),
        }
    }
}

impl Agents {
    pub async fn close_thread(&self, thread: &str, fiote: &str) {
        let key = (thread.to_string(), fiote.to_string());
        self.restart.lock().await.remove(&key);
        let removed = self.sessions.lock().await.remove(&key);
        if let Some(runtime) = removed {
            runtime.close().await;
        }
    }

    pub async fn asking(&self) -> Vec<(String, String)> {
        let mut asking: Vec<(String, String)> = self
            .permissions
            .lock()
            .await
            .values()
            .map(|pending| (pending.thread.clone(), pending.record.clone()))
            .collect();
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .await
            .iter()
            .map(|(key, runtime)| (key.clone(), runtime.connection.clone()))
            .collect();
        for (key, connection) in sessions {
            if !connection.questions().await.is_empty() {
                asking.push(key);
            }
        }
        asking.sort();
        asking.dedup();
        asking
    }

    pub async fn info(&self, record: &str) -> Option<Value> {
        self.info.lock().await.get(record).cloned()
    }

    pub(super) async fn visible_info(
        &self,
        record: &str,
        saved: Option<&acp::Config>,
        folder: Option<&std::path::Path>,
    ) -> Option<Value> {
        let info = self.info(record).await?;
        if info["loginPending"] != true
            && let Some(saved) = saved
            && let Some((config, connection)) = self.discovery.lock().await.get(record)
            && saved.same_program(config)
            && folder != Some(connection.directory.as_path())
        {
            return None;
        }
        Some(info)
    }

    async fn invalidate_check(&self, record: &str) {
        if let Some(info) = self
            .info
            .lock()
            .await
            .get_mut(record)
            .and_then(Value::as_object_mut)
        {
            info.remove("connectionCheck");
        }
    }

    pub(super) async fn forget_program(&self, record: &str) {
        self.clear_options(record).await;
        if let Some((_, connection)) = self.discovery.lock().await.remove(record) {
            connection.close();
        }
        self.info.lock().await.remove(record);
    }

    pub async fn activity(&self, record: &str) -> Vec<AgentActivity> {
        self.activity_in(Scope::Record(record)).await
    }

    pub(super) async fn activity_in(&self, scope: Scope<'_>) -> Vec<AgentActivity> {
        let mut activity: Vec<_> = self
            .activity
            .lock()
            .await
            .iter()
            .filter(|((thread, _), (owner, _))| scope.includes(owner, Some(thread)))
            .map(|((thread, _), (owner, title))| AgentActivity {
                record: owner.clone(),
                thread: thread.clone(),
                title: title.clone(),
                permission: None,
            })
            .collect();
        for pending in self
            .permissions
            .lock()
            .await
            .values()
            .filter(|pending| scope.includes(&pending.record, Some(&pending.thread)))
        {
            activity.push(AgentActivity {
                record: pending.record.clone(),
                thread: pending.thread.clone(),
                title: pending.request.title.clone(),
                permission: Some(pending.request.clone()),
            });
        }
        activity.sort_by(|a, b| {
            a.permission
                .as_ref()
                .map(|p| &p.id)
                .cmp(&b.permission.as_ref().map(|p| &p.id))
                .then_with(|| (&a.thread, &a.record).cmp(&(&b.thread, &b.record)))
        });
        activity
    }

    pub async fn answer(
        &self,
        record: &str,
        thread: &str,
        id: &str,
        option: Option<String>,
    ) -> Result<(), String> {
        let mut pending = self.permissions.lock().await;
        let request = pending
            .get(id)
            .ok_or("This permission request is no longer waiting.")?;
        if request.record != record
            || request.thread != thread
            || option.as_ref().is_some_and(|id| {
                !request
                    .request
                    .options
                    .iter()
                    .any(|choice| &choice.id == id)
            })
        {
            return Err("This choice does not belong to this thread's permission request.".into());
        }
        let request = pending
            .remove(id)
            .ok_or("This permission request is no longer waiting.")?;
        let _ = request.response.send(option);
        Ok(())
    }

    pub async fn close_record(&self, record: &str) {
        self.close_record_except(record, &[]).await;
    }

    pub async fn close_record_except(&self, record: &str, busy: &[(String, String)]) {
        if let Some((_, terminal)) = self.terminals.lock().await.remove(record) {
            terminal.close();
        }
        self.clear_options(record).await;
        let removed: Vec<_> = {
            let mut restart = self.restart.lock().await;
            let mut sessions = self.sessions.lock().await;
            let keys: Vec<_> = sessions
                .iter()
                .filter(|(_, session)| session.record == record)
                .map(|(id, _)| id.clone())
                .collect();
            let (later, now): (Vec<_>, Vec<_>) = keys.into_iter().partition(|id| busy.contains(id));
            restart.extend(later);
            now.into_iter()
                .filter_map(|id| sessions.remove(&id))
                .collect()
        };
        for runtime in removed {
            runtime.close().await;
        }
        let kept = |thread: &str, owner: &str| {
            owner != record || busy.iter().any(|(busy, _)| busy == thread)
        };
        self.permissions
            .lock()
            .await
            .retain(|_, request| kept(&request.thread, &request.record));
        self.activity
            .lock()
            .await
            .retain(|(thread, _), (owner, _)| kept(thread, owner));
    }

    pub(super) async fn restart_ended(&self, key: &(String, String), running: &Runs) {
        if running.contains_key(key) || !self.restart.lock().await.remove(key) {
            return;
        }
        let removed = self.sessions.lock().await.remove(key);
        if let Some(runtime) = removed {
            runtime.close().await;
        }
    }

    pub async fn close_all(&self) {
        for (_, (_, terminal)) in self.terminals.lock().await.drain() {
            terminal.close();
        }
        for (_, preview) in self.options.lock().await.drain() {
            preview.connection.close();
        }
        self.info.lock().await.clear();
        for (_, runtime) in self.sessions.lock().await.drain() {
            runtime.close().await;
        }
        for (_, (_, connection)) in self.discovery.lock().await.drain() {
            connection.close();
        }
        self.permissions.lock().await.clear();
        self.activity.lock().await.clear();
        self.restart.lock().await.clear();
    }
}

struct Output<'a> {
    changes: Changes,
    timeline: timeline::Timeline<'a>,
    record: String,
    thread: String,
    permissions: Arc<Mutex<HashMap<String, PendingPermission>>>,
    activity: Arc<Mutex<HashMap<(String, String), (String, String)>>>,
}

#[async_trait::async_trait]
impl TextOutput for Output<'_> {
    async fn update(&self, text: &str) -> Result<(), String> {
        self.timeline.update(text).await
    }
}

#[async_trait::async_trait]
impl acp::Output for Output<'_> {
    async fn question(&self, request: acp::QuestionRequest) -> Result<acp::Answer, String> {
        questions::ask(self, request).await
    }
    async fn content(&self, part: nucleus::message::MessagePart) -> Result<(), String> {
        let uid = self.timeline.open_content().await?;
        self.timeline.engine.access_scope(true, async {
            let mut parts = store::message_content::load(&self.timeline.engine.store.pool, &uid).await?;
            parts.push(part);
            store::message_content::save(&self.timeline.engine.store.pool, &uid, &parts).await?;
            self.timeline.engine.act(Action::SetExtension {
                target: uid, namespace: "lince.message-content".into(),
                fds: json!({"parts":nucleus::message::describe(&parts).map_err(engine::EngineError::Consequence)?}),
            }, None).await
        }).await.map_err(words)?;
        Ok(())
    }

    async fn activity(&self, value: Value) -> Result<(), String> {
        self.timeline.activity(&value).await?;
        if matches!(
            value["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            let title = value["title"].as_str().unwrap_or("Agent tool");
            let status = value["status"].as_str().unwrap_or("working");
            let title: String = format!("{title} · {status}").chars().take(512).collect();
            self.activity.lock().await.insert(
                (self.thread.clone(), self.record.clone()),
                (self.record.clone(), title),
            );
        }
        Ok(())
    }

    async fn permission(&self, mut request: acp::Permission) -> Result<Option<String>, String> {
        request.id = nucleus::new_uid("permission");
        request.details = request.details.chars().take(16_384).collect();
        let id = request.id.clone();
        let (response, received) = oneshot::channel();
        self.permissions.lock().await.insert(
            id.clone(),
            PendingPermission {
                record: self.record.clone(),
                thread: self.thread.clone(),
                request,
                response,
            },
        );
        self.changes.bump();
        self.timeline.progress(None, "waiting for input").await?;
        let answer = received.await.unwrap_or(None);
        self.timeline.progress(None, "running").await?;
        if self.permissions.lock().await.remove(&id).is_some() {
            self.changes.bump();
        }
        Ok(answer)
    }
}

impl Host {
    pub(super) async fn discover_agent(
        &self,
        record: &str,
        mut config: acp::Config,
    ) -> Result<(), String> {
        self.can_check_agent(record).await?;
        let launch = self.agent_launch(record, &mut config).await?;
        let connection = acp::Connection::open(&launch).await?;
        self.keep_checked_program(
            record,
            &config,
            CheckedAgent {
                connection,
                session: None,
            },
        )
        .await
    }

    pub(super) async fn configure_agent(
        &self,
        record: &str,
        config: acp::Config,
    ) -> Result<(), String> {
        self.engine
            .access_scope(true, async {
                self.configure_agent_inner(record, config)
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }

    async fn configure_agent_inner(
        &self,
        record: &str,
        mut config: acp::Config,
    ) -> Result<(), String> {
        config.validate()?;
        let running = self.running.lock().await;
        if self
            .agents
            .info
            .lock()
            .await
            .get(record)
            .is_some_and(|info| info["loginPending"] == true)
        {
            return Err("Finish or cancel the current sign-in before changing settings.".into());
        }
        if !config.additional_directories.is_empty() {
            let connection = acp::Connection::open(&config).await?;
            let supported = connection.validate_directories(&config);
            connection.close();
            supported?;
        }
        self.prepare(record).await?;
        let previous = self.load(record)?;
        let context_budget_bytes = previous
            .as_ref()
            .and_then(|saved| saved.settings.context_budget_bytes);
        if previous.and_then(|saved| saved.agent).as_ref() != Some(&config) {
            self.agents.invalidate_check(record).await;
        }
        let author = record.to_string();
        self.agents
            .close_record_except(record, &runs::replies_of(&running, record))
            .await;
        let mut discovery = self.agents.discovery.lock().await;
        if discovery
            .get(record)
            .is_some_and(|(previous, _)| !previous.same_program(&config))
        {
            if let Some((_, connection)) = discovery.remove(record) {
                connection.close();
            }
            self.agents.info.lock().await.remove(record);
        }
        drop(discovery);
        save(
            &self.path(record)?,
            &Configuration {
                settings: Settings {
                    enabled: true,
                    directory: config.directory.clone(),
                    context_budget_bytes,
                    ..Default::default()
                },
                author,
                agent: Some(config),
            },
        )
    }

    pub(super) async fn authenticate_agent(
        &self,
        record: &str,
        method: &str,
    ) -> Result<(), String> {
        if self
            .agents
            .info
            .lock()
            .await
            .get(record)
            .is_some_and(|info| info["loginPending"] == true)
        {
            return Err("Finish the current agent login first.".into());
        }
        let connections = self.agents.discovery.lock().await;
        let (mut config, connection) = connections
            .get(record)
            .map(|(config, connection)| (config.clone(), connection.clone()))
            .ok_or("Discover the agent before signing in.")?;
        drop(connections);
        let method = connection
            .info
            .auth_methods
            .iter()
            .find(|candidate| candidate.id().to_string() == method)
            .ok_or("Choose one of this agent's authentication methods.")?;
        let launch = self.agent_launch(record, &mut config).await?;
        if connection.directory != launch.directory {
            return Err(
                "The working folder changed. Check the program again before signing in.".into(),
            );
        }
        self.forget_agent_check(record, &config).await?;
        if let acp::AuthMethod::Terminal(method) = method {
            return self
                .start_terminal_login(record, launch, method.clone())
                .await;
        }
        let method = method.id().to_string();
        let info = self.agents.info.clone();
        let login_id = login::start(&self.agents, record).await?;
        let record = record.to_string();
        tokio::spawn(async move {
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(600),
                connection.authenticate(&method),
            )
            .await
            .map_err(|_| "Sign-in timed out. Try again.".to_string())
            .and_then(|result| result);
            login::finish(info, record, login_id, result).await;
        });
        Ok(())
    }

    pub(super) async fn start_agent_turn(
        &self,
        record: store::records::RecordRow,
        author: String,
        config: acp::Config,
        context_limit: Option<usize>,
        thread: &str,
        body: &str,
        content: &[nucleus::message::MessagePart],
        forwarded: Option<handoff::Forwarded>,
        input: Input,
        running: &mut Runs,
    ) -> Result<ActionOutcome, String> {
        let key = (thread.to_string(), record.uid.clone());
        let config = self.agent_working_directory(&record.uid, config).await?;
        let settings_path = self.run_path("agent-options", thread, &record.uid);
        let config = live::configured(config, &settings_path)?;
        let evicted = {
            let mut sessions = self.agents.sessions.lock().await;
            if sessions.len() >= 8 && !sessions.contains_key(&key) {
                let idle = sessions
                    .keys()
                    .find(|session| !running.contains_key(*session))
                    .cloned()
                    .ok_or("Eight agent sessions are already working.")?;
                sessions.remove(&idle)
            } else {
                None
            }
        };
        if let Some(runtime) = evicted {
            runtime.close().await;
        }
        let posted = match &input {
            Input::Create => Vec::new(),
            Input::Posted(messages) => messages.clone(),
        };
        let system = self.session_instructions(&record.uid, thread).await?;
        let library = skills::Library::load(&self.directory, &record.uid)?;
        let startup = self.startup_context(thread, None, &library).await?;
        let saved_session = self.run_path("agent-session", thread, &record.uid);
        let runtime = live::runtime(
            &self.agents.sessions,
            &self.engine,
            &record.uid,
            &author,
            thread,
            &config,
            &system,
            &saved_session,
            &library,
            &startup,
        )
        .await?;
        runtime.connection.content(content)?;
        let command = if let Some(command) = body.trim().strip_prefix("/agent:") {
            let name = command
                .split_whitespace()
                .next()
                .ok_or("Choose an agent command.")?;
            if !content.is_empty() {
                return Err("Agent commands currently accept text arguments. Remove attached contents before invoking one.".into());
            }
            if !runtime
                .connection
                .state(&runtime.session)
                .await
                .commands
                .iter()
                .any(|command| command.name == name)
            {
                return Err("This command is no longer offered by the conversation's agent. Reload its command list.".into());
            }
            Some(format!("/{command}"))
        } else {
            None
        };
        let fresh = runtime.fresh.load(Ordering::Acquire);
        let compact = !fresh
            && command.is_none()
            && runtime
                .connection
                .state(&runtime.session)
                .await
                .should_compact(context_limit);
        let history = if fresh && command.is_none() {
            self.history_excluding(thread, &author, &posted)
                .await?
                .into_iter()
                .filter(|message| !matches!(message, Message::Tool { .. } | Message::Replay { .. }))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let (system, startup) = if command.is_none() && (fresh || compact) {
            (system, startup)
        } else {
            (String::new(), Vec::new())
        };
        let mut supplied = history.clone();
        supplied.push(if let Some(command) = &command {
            Message::User(command.clone())
        } else if content.is_empty() {
            Message::User(body.into())
        } else {
            Message::RichUser {
                text: body.into(),
                content: content.to_vec(),
            }
        });
        let mut available = Registry::default();
        library.register(&runtime.tools, &mut available);
        available.startup = startup.clone();
        fiote::runtime::validate_context(
            &format!(
                "{system}{}",
                startup
                    .iter()
                    .map(|(_, body)| body.as_str())
                    .collect::<String>()
            ),
            &supplied,
        )?;
        self.context_preview(thread, &record.uid)?.agent(
            &system,
            &supplied,
            &available,
            context_limit,
        )?;
        let forecast = self.engine.defer_projection();
        let mut outcome = match input {
            Input::Create => self
                .engine
                .act(
                    Action::CreateMessage {
                        content: forwarded
                            .as_ref()
                            .map(|source| source.content(content))
                            .unwrap_or_else(|| content.to_vec()),
                        thread: thread.into(),
                        body: body.into(),
                        author: forwarded.as_ref().map(|source| source.author.clone()),
                        state: MessageState::Finished,
                        parent: None,
                        references: Vec::new(),
                    },
                    None,
                )
                .await
                .map_err(|error| error.to_string())?,
            Input::Posted(_) => ActionOutcome {
                created: posted.last().cloned(),
                ..Default::default()
            },
        };
        let reply = match self
            .engine
            .act(
                Action::CreateMessage {
                    content: Vec::new(),
                    thread: thread.into(),
                    body: String::new(),
                    author: Some(author.clone()),
                    state: MessageState::Writing,
                    parent: outcome.created.clone(),
                    references: vec![],
                },
                None,
            )
            .await
        {
            Ok(result) => result.created.ok_or("Could not create the reply.")?,
            Err(error) => {
                outcome.warnings.push(format!(
                    "Message saved, but the agent could not start: {error}"
                ));
                return Ok(outcome);
            }
        };
        let native = transport::Session::local(
            self.engine.clone(),
            Arc::new(transport::LaneHub::new()),
            nucleus::new_uid("agent-output"),
        )
        .into_native_tools(transport::native::Context {
            agent: author.clone(),
            record: record.uid.clone(),
            thread: thread.into(),
        });
        native.set_source_message(outcome.created.as_deref());
        runtime.tools.set_source_message(outcome.created.as_deref());
        if let Err(error) = native.attach_message(&reply).await {
            let _ = self
                .engine
                .act(
                    Action::ReviseMessage {
                        message: reply,
                        body: format!("Fiote could not start: {error}"),
                        state: MessageState::Interrupted,
                    },
                    None,
                )
                .await;
            native.close().await;
            outcome.warnings.push(format!(
                "Message saved, but the agent could not start: {error}"
            ));
            return Ok(outcome);
        }
        let mut tools = Registry::default();
        native.register(&mut tools);
        let pending = self.run_path("turn", thread, &record.uid);
        if let Err(error) = save(
            &pending,
            &Pending {
                root: Some(reply.clone()),
                message: reply.clone(),
            },
        ) {
            let output = output::Output {
                journal_path: None,
                summary_path: None,
                original_messages: Vec::new(),
                context_path: None,
                source_message: None,
                usage_path: None,
                tools: &tools,
                message: &reply,
                text: Default::default(),
                timeline: None,
            };
            let _ = output
                .finish(
                    &format!("Fiote could not start: {error}"),
                    MessageState::Interrupted,
                )
                .await;
            native.close().await;
            outcome.warnings.push(format!(
                "Message saved, but the agent session could not be saved: {error}"
            ));
            return Ok(outcome);
        }
        let (stop, receiver) = watch::channel(false);
        let this_run = stop.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        running.insert(
            key.clone(),
            Running {
                shutdown: shutdown.clone(),
                record: record.uid.clone(),
                stop,
            },
        );
        self.changes.bump();
        let thread = thread.to_string();
        let body = body.to_string();
        let content = content.to_vec();

        let engine = self.engine.clone();
        let host = self.clone();
        let sessions = self.agents.sessions.clone();
        let permissions = self.agents.permissions.clone();
        let activity = self.agents.activity.clone();
        tokio::spawn(async move {
            let _forecast = forecast;
            let output = Output {
                changes: host.changes.clone(),
                timeline: timeline::Timeline {
                    root: reply.clone(),
                    engine: engine.clone(),
                    tools: &tools,
                    author: author.clone(),
                    thread: thread.clone(),
                    pending: pending.clone(),
                    state: Mutex::new(timeline::State {
                        message: reply.clone(),
                        ..Default::default()
                    }),
                },
                record: record.uid.clone(),
                thread: thread.clone(),
                permissions: permissions.clone(),
                activity: activity.clone(),
            };
            let mut cancellation = receiver.clone();
            let operation = async {
                live::apply_pending(&runtime, &settings_path, &saved_session).await?;
                if let Some(command) = command {
                    return runtime
                        .connection
                        .prompt(&runtime.session, command, &output, receiver)
                        .await;
                }
                if compact {
                    runtime
                        .connection
                        .compact(&runtime.session, receiver.clone())
                        .await?;
                }
                let mut parts = startup
                    .iter()
                    .map(|(label, body)| nucleus::message::MessagePart::Text {
                        text: format!("{label}\n{body}"),
                    })
                    .collect::<Vec<_>>();
                if fresh {
                    for message in &history {
                        match message {
                            Message::User(text) | Message::Summary { text, .. } => {
                                parts.push(nucleus::message::MessagePart::Text {
                                    text: format!("Earlier user message:\n{text}"),
                                })
                            }
                            Message::RichUser { text, content } => {
                                parts.push(nucleus::message::MessagePart::Text {
                                    text: format!("Earlier user message:\n{text}"),
                                });
                                parts.extend(content.clone());
                            }
                            Message::RichAssistant { text, content } => {
                                parts.push(nucleus::message::MessagePart::Text {
                                    text: format!("Earlier assistant reply:\n{text}"),
                                });
                                parts.extend(content.clone());
                            }
                            Message::Assistant { text, .. } => {
                                parts.push(nucleus::message::MessagePart::Text {
                                    text: format!("Earlier assistant reply:\n{text}"),
                                })
                            }
                            Message::Tool { .. } | Message::Replay { .. } => {}
                        }
                    }
                }
                let prompt = if system.is_empty() && parts.is_empty() {
                    body.clone()
                } else {
                    parts.push(nucleus::message::MessagePart::Text {
                        text: format!("Current user message:\n{body}"),
                    });
                    system
                };
                parts.extend(content);
                let result = runtime
                    .connection
                    .prompt_content(&runtime.session, prompt, &parts, &output, receiver)
                    .await;
                if fresh && result.is_ok() {
                    runtime.fresh.store(false, Ordering::Release);
                    if let Ok(bytes) = std::fs::read(&saved_session)
                        && let Ok(mut saved) = serde_json::from_slice::<Value>(&bytes)
                        && saved["session"] == runtime.session
                    {
                        saved["fresh"] = json!(false);
                        if let Err(error) = save(&saved_session, &saved) {
                            tracing::warn!(%error,"Could not save the external context state");
                        }
                    }
                }
                result
            };
            let result = tokio::select! {
                biased;
                _ = acp::cancelled(&mut cancellation) => Err("Stopped by you. Completed tool operations remain saved.".into()),
                result = operation => result,
            };
            let runtime = sessions.lock().await.get(&key).cloned();
            if let Some(runtime) = runtime {
                let state = runtime.connection.state(&runtime.session).await;
                if let Some(report) = state.usage_report(
                    &runtime.session,
                    &format!(
                        "ACP · {}",
                        runtime
                            .connection
                            .info
                            .agent_info
                            .as_ref()
                            .map(|info| info.name.as_str())
                            .unwrap_or("agent")
                    ),
                ) {
                    if let Some(directory) = pending.parent() {
                        let _ =
                            usage::record(&usage::path(directory, &thread, &record.uid), report);
                    }
                }
            }
            let progress_state = match &result {
                Ok(_) => "completed",
                Err(error) if error.starts_with("Stopped by you") => "interrupted",
                Err(error) if error.contains("connection") => "disconnected",
                Err(_) => "failed",
            };
            let _ = output.timeline.progress(None, progress_state).await;
            if result.is_err() {
                let removed = sessions.lock().await.remove(&key);
                if let Some(runtime) = removed {
                    runtime.close().await;
                }
            }
            let (body, state) = match result {
                Ok(body) => (
                    if body.trim().is_empty() {
                        "The agent finished without a text reply. Check the tool results.".into()
                    } else {
                        body
                    },
                    MessageState::Finished,
                ),
                Err(error) => {
                    let partial = output.timeline.state.lock().await.text.clone();
                    let reason = if shutdown.load(Ordering::Acquire) && error.starts_with("Stopped by you") {
                        "Reply interrupted when the Cell stopped.".into()
                    } else if error.starts_with("Stopped by you") {
                        error
                    } else {
                        format!("Fiote stopped: {error}")
                    };
                    let body = if partial.is_empty() {
                        reason
                    } else {
                        format!("{partial}\n\n{reason}")
                    };
                    (body, MessageState::Interrupted)
                }
            };
            let saved = output
                .timeline
                .finish(&body, state == MessageState::Interrupted)
                .await
                .is_ok();
            if saved {
                let _ = std::fs::remove_file(pending);
            }
            let last = output.timeline.state.lock().await.message.clone();
            native.close().await;
            permissions
                .lock()
                .await
                .retain(|_, pending| pending.thread != thread || pending.record != record.uid);
            activity.lock().await.remove(&key);
            host.run_ended(&key, &this_run).await;
            let running = host.running.lock().await;
            host.agents.restart_ended(&key, &running).await;
            drop(running);
            if saved && state == MessageState::Finished {
                host.talk_after(&thread, &key.1, &last, &body).await;
            }
        });
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(
        agents: &Agents,
        record: &str,
        thread: &str,
        id: &str,
    ) -> oneshot::Receiver<Option<String>> {
        let (response, received) = oneshot::channel();
        agents.permissions.lock().await.insert(
            id.into(),
            PendingPermission {
                record: record.into(),
                thread: thread.into(),
                response,
                request: acp::Permission {
                    id: id.into(),
                    title: "Inspect files".into(),
                    details: "Read the notes folder".into(),
                    options: vec![acp::Choice {
                        id: "once".into(),
                        label: "Allow once".into(),
                        kind: "allow_once".into(),
                    }],
                },
            },
        );
        received
    }

    #[tokio::test]
    async fn thread_decisions_are_independent_and_cannot_be_reused() {
        let agents = Agents::default();
        let design = ask(&agents, "Design", "review", "a").await;
        let research = ask(&agents, "Research", "review", "b").await;
        let other = ask(&agents, "Design", "notes", "c").await;
        let scope = Scope::Thread("review");
        let pending = agents.activity_in(scope).await;
        assert_eq!(
            pending
                .iter()
                .map(|p| p.record.as_str())
                .collect::<Vec<_>>(),
            ["Design", "Research"]
        );
        let request = pending[0].permission.as_ref().unwrap();
        assert_eq!(request.options[0].kind, "allow_once");
        for (record, thread, option) in [
            ("Design", "review", "once"),
            ("Research", "notes", "once"),
            ("Research", "review", "always"),
        ] {
            assert!(
                agents
                    .answer(record, thread, "b", Some(option.into()))
                    .await
                    .is_err()
            );
        }
        agents
            .answer("Research", "review", "b", Some("once".into()))
            .await
            .unwrap();
        assert_eq!(research.await.unwrap().as_deref(), Some("once"));
        assert!(
            agents
                .answer("Research", "review", "b", None)
                .await
                .is_err()
        );
        assert_eq!(agents.activity_in(scope).await.len(), 1);
        agents.close_record("Design").await;
        assert!(design.await.is_err() && other.await.is_err());
        assert!(agents.activity_in(scope).await.is_empty());
        assert!(
            agents
                .answer("Design", "review", "a", Some("once".into()))
                .await
                .is_err()
        );
    }
}
