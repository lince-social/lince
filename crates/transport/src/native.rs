mod actions;
mod assistant;
mod catalog;
mod geist;
mod messages;
pub mod paired;
mod reads;
mod receipts;
mod text;
pub mod workspace;

use std::{
    collections::BTreeMap,
    fmt,
    future::Future,
    sync::{
        Arc, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use engine::{
    Engine,
    EngineError::{Consequence, Forbidden},
    actions::Action,
    operation_origin::{fiote as fiote_origin, fiote_from_message},
};
use fiote::{
    provider::ToolDefinition,
    tools::{Registry, Tool},
};
use nucleus::{json::encoded_len, new_uid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, from_value, to_value};
use tokio::sync::Mutex;

use crate::{ClientMessage, ServerMessage, Session};

use self::{
    actions::ActionArguments,
    reads::{Read, Reads},
    receipts::Receipts,
};

const MAX_RESULT_BYTES: usize = 128 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct Context {
    pub agent: String,
    pub record: String,
    pub thread: String,
}

struct State {
    context: Arc<Context>,
    client: Option<Arc<paired::Client>>,
    session: Session,
    reads: Reads,
    receipts: Receipts,
    messages: BTreeMap<String, messages::Stream>,
    geist_reply: Option<geist::Reply>,
    closed: bool,
}

#[derive(Clone)]
pub struct NativeTools {
    engine: Arc<Engine>,
    state: Arc<Mutex<State>>,
    context: Arc<Context>,
    client: Option<Arc<paired::Client>>,
    #[expect(
        clippy::rc_buffer,
        reason = "share the owned pinned instructions without copying their buffer"
    )]
    instructions: Option<Arc<String>>,
    closed: Arc<AtomicBool>,
    geist_closed: Arc<tokio::sync::Notify>,
    source_message: Arc<RwLock<Option<Arc<str>>>>,
    assistant: Option<Arc<dyn crate::fiote::Service>>,
    mcp_session: Option<Arc<str>>,
}

impl fmt::Debug for NativeTools {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeTools").finish_non_exhaustive()
    }
}

impl NativeTools {
    pub(crate) fn new(engine: Arc<Engine>, session: Session, context: Context) -> Self {
        Self::build(engine, session, context, None)
    }

    #[cfg(all(feature = "mcp", unix))]
    pub(crate) fn paired(engine: Arc<Engine>, client: paired::Client) -> Self {
        let session = Session::local(
            engine.clone(),
            Arc::new(crate::LaneHub::new()),
            new_uid("mcp"),
        );
        let context = Context {
            agent: client.id.clone(),
            record: client.id.clone(),
            thread: new_uid("mcp"),
        };
        Self::build(engine, session, context, Some(Arc::new(client)))
    }

    fn build(
        engine: Arc<Engine>,
        session: Session,
        context: Context,
        client: Option<Arc<paired::Client>>,
    ) -> Self {
        let context = Arc::new(context);
        Self {
            engine,
            state: Arc::new(Mutex::new(State {
                context: Arc::clone(&context),
                client: client.clone(),
                session,
                reads: Reads::default(),
                receipts: Receipts::default(),
                messages: BTreeMap::new(),
                geist_reply: None,
                closed: false,
            })),
            context,
            client,
            instructions: None,
            closed: Arc::new(AtomicBool::new(false)),
            geist_closed: Arc::default(),
            source_message: Default::default(),
            assistant: None,
            mcp_session: None,
        }
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    pub fn with_instructions(mut self, instructions: String) -> Self {
        self.instructions = Some(Arc::new(instructions));
        self
    }

    pub fn with_fiote_service(mut self, service: Arc<dyn crate::fiote::Service>) -> Self {
        self.assistant = Some(service);
        self
    }

    pub fn for_mcp_thread(mut self) -> Self {
        self.mcp_session = Some(new_uid("mcp").into());
        self
    }

    fn workspace_agent(&self) -> &str {
        self.mcp_session.as_deref().unwrap_or(&self.context.agent)
    }

    pub fn set_source_message(&self, uid: Option<&str>) {
        *self
            .source_message
            .write()
            .unwrap_or_else(PoisonError::into_inner) = uid.map(Arc::from);
    }

    async fn origin<F: Future>(&self, work: F) -> F::Output {
        if let Some(client) = &self.client {
            return client.origin().scope(work).await;
        }
        let message = self
            .source_message
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        fiote_from_message(
            &self.context.agent,
            &self.context.thread,
            message.as_deref(),
            work,
        )
        .await
    }

    pub fn register(&self, registry: &mut Registry) {
        for kind in [
            Kind::Instructions,
            Kind::Describe,
            Kind::Geist,
            Kind::Query,
            Kind::Read,
            Kind::Edit,
            Kind::Action,
            Kind::Sync,
            Kind::Message,
            Kind::Release,
        ] {
            if self
                .client
                .as_ref()
                .is_some_and(|client| !client.permissions.tool(kind))
            {
                continue;
            }
            registry.register(NativeTool {
                native: self.clone(),
                kind,
            });
        }
        if let Some(client) = &self.client {
            self.register_workspace(registry, &format!("{} via MCP", client.name));
        }
        if self.assistant.is_some() && self.client.is_none() {
            for kind in [Kind::Fiotes, Kind::Delegate, Kind::Handoffs] {
                registry.register(NativeTool {
                    native: self.clone(),
                    kind,
                });
            }
        }
    }

    pub fn register_workspace(&self, registry: &mut Registry, who: &str) {
        if self.engine.workspace_attached()
            && self.client.as_ref().is_none_or(|client| {
                client.permissions.workspace && client.permissions.validate().is_ok()
            })
        {
            registry.register(workspace::Desktop {
                native: self.clone(),
                record: self
                    .mcp_session
                    .as_deref()
                    .unwrap_or(&self.context.record)
                    .into(),
                who: who.into(),
            });
        }
    }

    pub async fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.engine
            .revoke_canvas_requests(self.workspace_agent(), &self.context.thread);
        if let Some(session) = self
            .mcp_session
            .as_deref()
            .or_else(|| self.client.as_ref().map(|client| client.id.as_str()))
        {
            self.engine
                .disconnect_workspace(session, &self.context.thread);
        }
        if self.client.is_some() {
            self.state.lock().await.closed = true;
            return;
        }
        self.geist_closed.notify_waiters();
        let result = fiote_origin(
            &self.context.agent,
            &self.context.thread,
            self.engine.access_scope(true, async {
                let mut state = self.state.lock().await;
                state.closed = true;
                state.geist_reply = None;
                state
                    .interrupt_messages(&self.engine)
                    .await
                    .map_err(Consequence)
            }),
        )
        .await;
        if let Err(error) = result {
            tracing::error!(%error, "Could not interrupt agent messages");
        }
    }

    pub async fn write_reply(
        &self,
        uid: &str,
        text: &str,
        status: nucleus::MessageState,
    ) -> Result<(), String> {
        self.origin(self.engine.access_scope(true, async {
            let mut state = self.state.lock().await;
            if self.client.is_some() || !state.session.local_authority() {
                return Err(Forbidden(
                    "Only the local host may write a Fiote reply.".into(),
                ));
            }
            if state.closed || self.closed.load(Ordering::Acquire) {
                return Err(Forbidden("This agent connection is closed.".into()));
            }
            if !state.session.subject_may_act().await {
                return Err(Forbidden("Session access was removed.".into()));
            }
            state
                .write_reply(&self.engine, uid, text, status)
                .await
                .map_err(Consequence)
        }))
        .await
        .map_err(error)
    }

    pub async fn attach_message(&self, uid: &str) -> Result<(), String> {
        self.engine
            .access_scope(true, async {
                let mut state = self.state.lock().await;
                if state.closed || self.closed.load(Ordering::Acquire) {
                    return Err(Forbidden("This agent connection is closed.".into()));
                }
                state
                    .attach_message(uid, &self.context)
                    .await
                    .map_err(Consequence)
            })
            .await
            .map_err(error)
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Fiotes,
    Delegate,
    Handoffs,
    Instructions,
    Describe,
    Query,
    Geist,
    Read,
    Edit,
    Action,
    Sync,
    Message,
    Release,
}

struct NativeTool {
    native: NativeTools,
    kind: Kind,
}

#[async_trait::async_trait]
impl Tool for NativeTool {
    fn definition(&self) -> ToolDefinition {
        let mut definition = self.kind.definition();
        if matches!(self.kind, Kind::Delegate) && self.native.mcp_session.is_some() {
            definition.schema["properties"]["source_message"] = serde_json::json!({
                "type":"string", "description":"UID of the Message in this thread that the person wants handed off."
            });
            definition.schema["required"] =
                serde_json::json!(["request_id", "target", "source_message"]);
        }
        definition
    }

    async fn run(&self, arguments: Value) -> Result<Value, String> {
        if encoded_len(&arguments).map_err(error)? > MAX_RESULT_BYTES {
            return Err("Tool arguments exceed 128 KiB.".into());
        }
        if matches!(self.kind, Kind::Fiotes | Kind::Delegate | Kind::Handoffs) {
            return bounded(self.native.origin(self.run_assistant(arguments)).await?);
        }
        if matches!(self.kind, Kind::Geist) {
            return bounded(self.native.origin(self.run_geist(arguments)).await?);
        }
        if self.native.client.is_none()
            && matches!(self.kind, Kind::Action)
            && let Ok(args) = ActionArguments::deserialize(&arguments)
            && matches!(args.action, Action::PreviewKarmaProposal { .. })
        {
            let result = self
                .native
                .origin(self.run_preview(args, arguments))
                .await?;
            return bounded(result);
        }
        let write = matches!(self.kind, Kind::Action | Kind::Edit | Kind::Message);
        let result = self
            .native
            .origin(self.native.engine.access_scope(write, async {
                let mut state = self.native.state.lock().await;
                if state.closed || self.native.closed.load(Ordering::Acquire) {
                    return Err(Forbidden("This agent connection is closed.".into()));
                }
                if !state.session.subject_may_act().await {
                    return Err(Forbidden("Session access was removed.".into()));
                }
                let result = match self.kind {
                    Kind::Instructions => match from_value::<Empty>(arguments) {
                        Ok(_) => {
                            state
                                .instructions(
                                    &self.native.context,
                                    self.native.instructions.as_deref().map(String::as_str),
                                )
                                .await
                        }
                        Err(err) => Err(error(err)),
                    },
                    Kind::Describe => catalog::describe(
                        arguments,
                        &self.native.context,
                        self.native.client.as_deref(),
                    ),
                    Kind::Query => state.query(arguments).await,
                    Kind::Read => state.read(arguments).await,
                    Kind::Edit => state.edit(&arguments).await,
                    Kind::Message => state.message(&arguments, &self.native.context).await,
                    Kind::Release => state.release(arguments),
                    Kind::Action => state.action(&arguments).await,
                    Kind::Sync => match from_value::<Empty>(arguments) {
                        Ok(_) => response(
                            state
                                .session
                                .handle(ClientMessage::SyncInspect {
                                    id: new_uid("query"),
                                    before: None,
                                })
                                .await,
                        ),
                        Err(err) => Err(error(err)),
                    },
                    Kind::Geist | Kind::Fiotes | Kind::Delegate | Kind::Handoffs => {
                        Err("Assistant tools require their dedicated dispatch path.".into())
                    }
                };
                result.map_err(Consequence)
            }))
            .await
            .map_err(error)?;
        bounded(result)
    }
}

fn error(error: impl fmt::Display) -> String {
    error.to_string()
}

fn bounded(value: Value) -> Result<Value, String> {
    if encoded_len(&value).map_err(error)? > MAX_RESULT_BYTES {
        Err("Result exceeds 128 KiB. Narrow the query or select fewer fields. No partial data was returned.".into())
    } else {
        Ok(value)
    }
}

fn response(messages: Vec<ServerMessage>) -> Result<Value, String> {
    match messages.into_iter().next() {
        Some(ServerMessage::Error { message, code, .. }) => Err(format!(
            "{}: {message}",
            code.unwrap_or_else(|| "lince".into())
        )),
        Some(message) => to_value(message).map_err(error),
        None => Err("Lince returned no result.".into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

fn json_argument<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    deserializer: D,
) -> Result<T, D::Error> {
    let value = Value::deserialize(deserializer)?;
    match value {
        Value::String(text) => from_str(&text),
        value => from_value(value),
    }
    .map_err(serde::de::Error::custom)
}
