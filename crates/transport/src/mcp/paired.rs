use engine::Engine;
use fiote::{config::Secret, tools::Registry};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, Tool},
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    task::{JoinHandle, JoinSet},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

use super::Handler;
use crate::native::{
    NativeTools,
    paired::{Client, Permissions},
};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_SESSIONS: usize = 8;
const TOKEN_BYTES: usize = 43;

struct SocketPath {
    path: PathBuf,
    _directory: Option<std::fs::File>,
}

fn socket_path(directory: PathBuf, id: &str) -> io::Result<SocketPath> {
    let file = format!("{id}.sock");
    let path = directory.join(&file);
    #[cfg(target_os = "linux")]
    if path.as_os_str().len() >= 108 {
        use std::os::fd::AsRawFd;
        let directory = std::fs::File::open(directory)?;
        let short = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
        return Ok(SocketPath {
            path: short.join(file),
            _directory: Some(directory),
        });
    }
    Ok(SocketPath {
        path,
        _directory: None,
    })
}

fn socket(id: &str) -> Result<SocketPath, String> {
    if !nucleus::valid_uid(id, "mcp") {
        return Err("Invalid Lince pairing ID.".into());
    }
    let directory = utils::instance::control_directory().map_err(|e| e.to_string())?;
    socket_path(directory, id).map_err(|e| format!("Cannot open the local MCP directory. {e}"))
}

#[derive(Default)]
pub struct Activity {
    connections: AtomicUsize,
    events: Mutex<VecDeque<(u64, String, bool)>>,
}

impl Activity {
    pub fn record(&self, operation: &str, ok: bool) {
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events.push_front((nucleus::operation::now_ms(), operation.to_string(), ok));
        events.truncate(32);
    }

    pub fn snapshot(&self) -> Value {
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::json!({"connections":self.connections.load(Ordering::Acquire),"events":&*events})
    }
}

pub(super) fn operation(
    request: &CallToolRequestParams,
    definitions: &[Tool],
    grant: &Permissions,
) -> String {
    if !definitions.iter().any(|tool| tool.name == request.name) {
        return "Unavailable tool".into();
    }
    if request.name == "lince_action"
        && let Some(action) = request
            .arguments
            .as_ref()
            .and_then(|args| args.get("action"))
    {
        let parsed = action
            .as_str()
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        let value = parsed.as_ref().unwrap_or(action);
        if let Some(name) = value["action"].as_str()
            && grant.allows(name)
        {
            return name.into();
        }
    }
    request.name.to_string()
}

struct Active(Arc<Activity>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::AcqRel);
        self.0.record("Disconnected", true);
    }
}

struct Endpoint {
    engine: Arc<Engine>,
    client: Client,
    token: Secret,
    activity: Arc<Activity>,
    closed: CancellationToken,
}

impl Endpoint {
    async fn serve(&self, mut stream: UnixStream) {
        let mut supplied = [0u8; TOKEN_BYTES];
        let authenticated = tokio::select! {
            () = self.closed.cancelled() => return,
            result = timeout(TIMEOUT, stream.read_exact(&mut supplied)) => result,
        };
        if !matches!(authenticated, Ok(Ok(_))) {
            return;
        }
        let difference = supplied
            .iter()
            .zip(self.token.0.as_bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b));
        if difference != 0 || self.closed.is_cancelled() {
            self.activity.record("Authentication", false);
            return;
        }
        if stream.write_u8(1).await.is_err() {
            return;
        }
        let native = NativeTools::paired(self.engine.clone(), self.client.clone());
        let mut tools = Registry::default();
        native.register(&mut tools);
        let session = self.closed.child_token();
        let mut handler = Handler::new(tools, session.clone());
        handler.activity = Some((self.activity.clone(), self.client.permissions.clone()));
        let work = async {
            if let Ok(Ok(server)) =
                timeout(TIMEOUT, handler.serve_with_ct(stream, session.clone())).await
            {
                self.activity.connections.fetch_add(1, Ordering::AcqRel);
                self.activity.record("Connected", true);
                let _active = Active(self.activity.clone());
                let _ = server.waiting().await;
            }
        };
        tokio::select! {
            () = self.closed.cancelled() => {},
            () = work => {},
        }
        session.cancel();
        native.close().await;
    }
}

pub struct Listener {
    address: SocketPath,
    closed: CancellationToken,
    task: Option<JoinHandle<()>>,
}

impl Listener {
    pub fn open(
        engine: Arc<Engine>,
        client: Client,
        token: Secret,
        activity: Arc<Activity>,
    ) -> Result<Self, String> {
        client.permissions.validate()?;
        if !valid_token(&token.0) {
            return Err("Invalid saved MCP credential. Revoke and pair again.".into());
        }
        let address = socket(&client.id)?;
        let path = &address.path;
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            use std::os::unix::fs::FileTypeExt;
            if !meta.file_type().is_socket()
                || !matches!(std::os::unix::net::UnixStream::connect(path), Err(e) if e.kind() == io::ErrorKind::ConnectionRefused)
            {
                return Err("This pairing is already served by another Cell.".into());
            }
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        let socket =
            UnixListener::bind(path).map_err(|e| format!("Cannot open local MCP socket. {e}"))?;
        let closed = CancellationToken::new();
        let endpoint = Arc::new(Endpoint {
            engine,
            client,
            token,
            activity,
            closed: closed.clone(),
        });
        let task = tokio::spawn(async move {
            let mut sessions = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    () = endpoint.closed.cancelled() => break,
                    _ = sessions.join_next(), if !sessions.is_empty() => {},
                    accepted = socket.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        if sessions.len() < MAX_SESSIONS {
                            let endpoint = endpoint.clone();
                            sessions.spawn(async move { endpoint.serve(stream).await });
                        }
                    }
                }
            }
            endpoint.closed.cancel();
            while sessions.join_next().await.is_some() {}
        });
        Ok(Self {
            address,
            closed,
            task: Some(task),
        })
    }

    pub fn listening(&self) -> bool {
        !self.closed.is_cancelled() && self.task.as_ref().is_some_and(|t| !t.is_finished())
    }

    pub async fn close(mut self) {
        self.closed.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.closed.cancel();
        let _ = std::fs::remove_file(&self.address.path);
    }
}

pub fn valid_token(token: &str) -> bool {
    token.len() == TOKEN_BYTES
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(super) async fn connect(id: &str, token: &Secret) -> Result<UnixStream, String> {
    if !valid_token(&token.0) {
        return Err("Invalid MCP pairing credential.".into());
    }
    let address = socket(id)?;
    let mut stream = UnixStream::connect(&address.path).await.map_err(
        |_| "Open the paired Lince Cell and enable this agent under Fiote → Settings → MCP.",
    )?;
    stream
        .write_all(token.0.as_bytes())
        .await
        .map_err(|_| "Cannot authenticate the paired MCP client.")?;
    if !matches!(stream.read_u8().await, Ok(1)) {
        return Err(
            "Lince refused this pairing. Check the configuration under Fiote → Settings → MCP."
                .into(),
        );
    }
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn long_pairing_paths_keep_the_socket_in_the_private_runtime_directory() {
        let root = tempfile::Builder::new()
            .prefix("mcp-")
            .tempdir_in("/tmp")
            .unwrap();
        let id = nucleus::new_uid("mcp");
        let filename = format!("{id}.sock");
        for bytes in [107, 108, 211] {
            let padding = bytes - root.path().as_os_str().len() - filename.len() - 2;
            let directory = root.path().join("a".repeat(padding));
            std::fs::create_dir(&directory).unwrap();
            let target = directory.join(&filename);
            assert_eq!(target.as_os_str().len(), bytes);
            let server = socket_path(directory.clone(), &id).unwrap();
            let listener = UnixListener::bind(&server.path).unwrap();
            assert!(target.exists());
            let client = socket_path(directory, &id).unwrap();
            let (a, b) =
                tokio::try_join!(UnixStream::connect(&client.path), listener.accept()).unwrap();
            drop((a, b, listener));
            std::fs::remove_file(&server.path).unwrap();
            assert!(!target.exists());
        }
    }

    #[tokio::test]
    async fn pairing_rejects_wrong_credentials_before_the_mcp_handshake_and_stops_on_revoke() {
        let token = crate::mcp::new_token().unwrap();
        assert!(valid_token(&token.0));
        assert!(!valid_token(&token.0[1..]));
        assert!(!valid_token(&" ".repeat(TOKEN_BYTES)));
        let endpoint = Endpoint {
            engine: Arc::new(Engine::open_memory().await.unwrap()),
            client: Client {
                id: nucleus::new_uid("mcp"),
                name: "reviewer".into(),
                permissions: Permissions {
                    read: true,
                    write: false,
                    workspace: false,
                    karma: false,
                    manage_commands: false,
                    execute_commands: false,
                    records: None,
                },
            },
            token,
            activity: Arc::default(),
            closed: CancellationToken::new(),
        };
        for accept in [false, true] {
            let (mut client, server) = UnixStream::pair().unwrap();
            let request = async {
                let mut bytes = endpoint.token.0.as_bytes().to_vec();
                if !accept {
                    bytes[0] ^= 1;
                }
                client.write_all(&bytes).await.unwrap();
                if accept {
                    assert_eq!(client.read_u8().await.unwrap(), 1);
                    endpoint.closed.cancel();
                } else {
                    assert!(client.read_u8().await.is_err());
                }
            };
            timeout(Duration::from_secs(3), async {
                tokio::join!(endpoint.serve(server), request);
            })
            .await
            .unwrap();
        }
        let state = endpoint.activity.snapshot();
        assert_eq!(state["events"][0][1], "Authentication");
        assert_eq!(state["events"][0][2], false);
        assert!(!state.to_string().contains(&endpoint.token.0));
    }

    #[test]
    fn activity_shows_only_the_latest_operations() {
        let log = Activity::default();
        for i in 0..40 {
            log.record(&format!("event {i}"), true);
        }
        let state = log.snapshot();
        let events = state["events"].as_array().unwrap();
        assert_eq!(events.len(), 32);
        assert_eq!(events[0][1], "event 39");
        assert_eq!(events[31][1], "event 8");
        assert_eq!(state["connections"], 0);
    }
}
