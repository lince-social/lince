mod stdio;
pub use stdio::bridge_stdio;
#[cfg(unix)]
pub mod paired;

use std::{fmt, sync::Arc};

use axum::{
    Router,
    extract::{Request, State},
    http::{
        StatusCode,
        header::{AUTHORIZATION, HOST, ORIGIN},
    },
    middleware::{Next, from_fn_with_state},
    response::Response,
    serve,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use fiote::{config::Secret, tools::Registry};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde_json::{Map, Value, json};
use tokio::{net::TcpListener, runtime::Handle, spawn, task::JoinHandle};
use tokio_util::sync::CancellationToken;

use crate::native::NativeTools;

const MCP_PATH: &str = "/mcp";
const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone)]
struct Handler {
    tools: Arc<Registry>,
    definitions: Arc<[Tool]>,
    closed: CancellationToken,
    #[cfg(unix)]
    activity: Option<(Arc<paired::Activity>, crate::native::paired::Permissions)>,
}

impl Handler {
    fn new(tools: Registry, closed: CancellationToken) -> Self {
        let definitions = tools
            .definitions()
            .into_iter()
            .map(|tool| {
                let schema = match tool.schema {
                    Value::Object(schema) => schema,
                    _ => Map::new(),
                };
                Tool::new(tool.name, tool.description, schema)
            })
            .collect();
        Self {
            tools: Arc::new(tools),
            definitions,
            closed,
            #[cfg(unix)]
            activity: None,
        }
    }
}

fn server_info(tools: &[Tool]) -> ServerConfig {
    let config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
    let visible = |name: &str| tools.iter().any(|tool| tool.name == name);
    let mut hints = Vec::new();
    if visible("lince_workspace") {
        hints.push("Use lince_workspace to inspect the active desktop and place Store items. Wait for the operator’s approval in Lince.");
    }
    if visible("fiote_skills") {
        hints.push("Use fiote_skills to list skills and read only those needed for the task.");
    }
    if visible("lince_describe") {
        hints.push("Use lince_describe when you need the available operations or their schemas.");
    }
    if visible("lince_instructions") {
        hints.push("After compaction, use lince_instructions to recover pinned instructions.");
    }
    if visible("lince_action") || visible("lince_edit_text") || visible("lince_message") {
        hints.push("Read IDs and receipts belong to this connection. Check prior effects before retrying after a reconnect.");
    }
    if hints.is_empty() {
        config
    } else {
        config.with_instructions(hints.join(" "))
    }
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        server_info(&self.definitions)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult {
            tools: self.definitions.to_vec(),
            ..Default::default()
        })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.definitions
            .iter()
            .find(|tool| tool.name == name)
            .cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if self.closed.is_cancelled() {
            return Ok(CallToolResult::structured_error(
                json!({"ok":false,"error":"This Lince connection is closed."}),
            )
            .into());
        }
        #[cfg(unix)]
        let event = self
            .activity
            .as_ref()
            .map(|(log, grant)| (log, paired::operation(&request, &self.definitions, grant)));
        let result = tokio::select! {
            biased;
            () = self.closed.cancelled() => json!({"ok":false,"error":"This Lince connection is closed."}),
            result = self.tools.run(&request.name, Value::Object(request.arguments.unwrap_or_default())) => result,
        };
        #[cfg(unix)]
        if let Some((activity, operation)) = event {
            activity.record(&operation, result["ok"] == true);
        }
        Ok(if result.get("ok").and_then(Value::as_bool) == Some(true) {
            CallToolResult::structured(result)
        } else {
            CallToolResult::structured_error(result)
        }
        .into())
    }
}

struct Access {
    authorization: Secret,
    host: String,
    closed: CancellationToken,
}

async fn authorize(
    State(access): State<Arc<Access>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if access.closed.is_cancelled() {
        return Err(StatusCode::GONE);
    }
    let headers = request.headers();
    if headers.contains_key(ORIGIN)
        || headers.get(HOST).and_then(|value| value.to_str().ok()) != Some(access.host.as_str())
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut authorization = headers.get_all(AUTHORIZATION).iter();
    let Some(supplied) = authorization.next() else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let supplied = supplied.as_bytes();
    let expected = access.authorization.0.as_bytes();
    if authorization.next().is_some()
        || supplied.len() != expected.len()
        || supplied
            .iter()
            .zip(expected)
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            != 0
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(request).await)
}

pub struct Connection {
    pub url: String,
    pub token: Secret,
    closed: CancellationToken,
    server: JoinHandle<()>,
    native: NativeTools,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}

impl Connection {
    pub async fn open(native: NativeTools) -> Result<Self, String> {
        let mut registry = Registry::default();
        native.register(&mut registry);
        Self::open_with_tools(native, registry).await
    }

    pub async fn open_with_tools(native: NativeTools, registry: Registry) -> Result<Self, String> {
        let token = new_token()?;
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|error| error.to_string())?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let closed = CancellationToken::new();
        let handler = Handler::new(registry, closed.clone());
        let mut config = StreamableHttpServerConfig::default()
            .with_cancellation_token(closed.clone())
            .with_max_request_body_bytes(MAX_REQUEST_BYTES);
        config.legacy_session_mode = false;
        config.json_response = true;
        let service = StreamableHttpService::new(
            move || Ok(handler.clone()),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        let router = Router::new()
            .nest_service(MCP_PATH, service)
            .layer(from_fn_with_state(
                Arc::new(Access {
                    authorization: Secret(format!("Bearer {}", token.0)),
                    host: address.to_string(),
                    closed: closed.clone(),
                }),
                authorize,
            ));
        let shutdown = closed.clone();
        let stopped = closed.clone();
        let cleanup = native.clone();
        let server = spawn(async move {
            let result = serve(listener, router)
                .with_graceful_shutdown(async move {
                    stopped.cancelled().await;
                    cleanup.close().await;
                })
                .await;
            if let Err(error) = result {
                tracing::error!(%error, "Agent tool connection stopped");
            }
            shutdown.cancel();
        });
        Ok(Self {
            url: format!("http://{address}{MCP_PATH}"),
            token,
            closed,
            server,
            native,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }

    pub async fn close(&self) {
        self.closed.cancel();
        self.native.close().await;
        self.server.abort();
    }
}

pub fn new_token() -> Result<Secret, String> {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).map_err(|_| "Cannot generate an agent connection token.")?;
    Ok(Secret(URL_SAFE_NO_PAD.encode(secret)))
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.closed.cancel();
        self.server.abort();
        if let Ok(runtime) = Handle::try_current() {
            let native = self.native.clone();
            runtime.spawn(async move {
                native.close().await;
            });
        }
    }
}

#[cfg(test)]
mod stdio_tests;
