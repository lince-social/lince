use super::*;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Attachment {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<[u64; 4]>,
    nonce: String,
    socket: String,
}

// A listener reopened at the same filesystem path is a new deployment.
// A provider's display name is public to its own operator. Never return its
// local socket or secret endpoint nonce as library metadata.
#[cfg(unix)]
fn identity(socket: &str) -> Result<Option<[u64; 4]>, String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = std::fs::symlink_metadata(socket).map_err(error)?;
    if !meta.file_type().is_socket() {
        return Err("Select a listening provider socket".into());
    }
    Ok(Some([
        meta.dev(),
        meta.ino(),
        meta.ctime() as u64,
        meta.ctime_nsec() as u64,
    ]))
}
#[cfg(not(unix))]
fn identity(_: &str) -> Result<Option<[u64; 4]>, String> {
    Ok(None)
}

impl Private {
    fn attachment(&self, name: &str) -> Result<Attachment, String> {
        let candidate: Attachment = archive::load(&self.provider(name))?
            .ok_or_else(|| format!("Provider {name} is not attached"))?;
        if name != candidate.name {
            return Err("Reconnect this provider to pin its current deployment".into());
        }
        let endpoint = identity(&candidate.socket)?;
        if candidate.identity != endpoint {
            return Err(
                "Provider listener was replaced. Reconnect and review this revision".into(),
            );
        }
        Ok(candidate)
    }
    #[cfg(target_os = "linux")]
    pub(super) fn provider_library(&self) -> Result<Vec<Value>, String> {
        let mut registered = Fields::new();
        let directory = self.0.join("providers");
        if !directory.try_exists().map_err(error)? {
            return Ok(vec![]);
        }
        for (i, path) in std::fs::read_dir(&directory).map_err(error)?.enumerate() {
            if i >= 4096 {
                return Err("Provider index exceeds 4096 entries".into());
            }
            let path = path.map_err(error)?;
            if !path.file_type().map_err(error)?.is_file() || path.file_name().len() != 64 {
                continue;
            }
            let Some(attachment): Option<Attachment> = archive::load(&path.path())? else {
                continue;
            };
            if attachment.name.is_empty() {
                registered.insert(String::new(),json!({"registered":false,"listener_matches":false,"reason":"Reconnect providers saved before operation identities were pinned"}));
                continue;
            }
            if self.provider(&attachment.name) != path.path() {
                return Err("Inconsistent provider registration".into());
            }
            let connected = self.attachment(&attachment.name).is_ok();
            registered.insert(
                attachment.name.clone(),
                json!({"provider":attachment.name,"registered":true,"listener_matches":connected}),
            );
        }
        Ok(registered.into_values().collect())
    }
    pub(super) fn provider_key(&self, name: &str) -> Result<String, String> {
        digest(&self.attachment(name)?)
    }
    pub(super) fn endpoint(&self, name: &str) -> Result<String, String> {
        Ok(self.attachment(name)?.socket)
    }
    #[cfg(target_os = "linux")]
    pub(super) fn artifact(&self, id: &str) -> Result<PathBuf, String> {
        if id.len() != 64 || !id.as_bytes().iter().all(u8::is_ascii_hexdigit) {
            return Err("Invalid artifact identity".into());
        }
        Ok(self.0.join("artifacts").join(id))
    }
    // Version-one files were written by archive::write in struct field order.
    // Site candidates share the artifact directory and begin with "parent".
    // Read a fixed prefix even for very large scans. Actual deployment still
    // decodes the entire model and verifies its digest in Private::open_model.
    #[cfg(target_os = "linux")]
    pub(super) fn model_envelope(&self, id: &str) -> Result<bool, String> {
        use std::io::Read;
        let mut file = match std::fs::File::open(self.artifact(id)?) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(error(e)),
        };
        const PREFIX: &[u8] = b"{\"version\":";
        let mut header = [0u8; PREFIX.len()];
        match file.read_exact(&mut header) {
            Ok(()) => Ok(header.as_slice() == PREFIX),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
            Err(e) => Err(error(e)),
        }
    }
    pub(super) fn runtime_key(&self, runtime: &Runtime) -> Result<String, String> {
        match runtime {
            Runtime::Rule => Ok("rule/1".to_owned()),
            Runtime::Graph(graph) => {
                use nucleus::geist::graph::Processor;
                let mut pins = Fields::new();
                for (name, node) in &graph.nodes {
                    let key = match &node.processor {
                        Processor::Provider { name, .. } => self.provider_key(name)?,
                        Processor::ServiceV1{provider,..} => self.runtime_key(&Runtime::Service{
                            provider:provider.clone(),inputs:vec![],outputs:vec![]})?,
                        Processor::StructuredV1{provider} => self.provider_key(provider)?,
                        Processor::Model { artifact, outputs, .. } => self.runtime_key(&Runtime::Model {
                            artifact: artifact.clone(), inputs: vec![], outputs: outputs.clone(),
                        })?,
                        Processor::Command { uid, revision, host } => digest(&(uid, revision, host))?,
                        _ => continue,
                    };
                    pins.insert(name.clone(), key);
                }
                digest(&("geist.graph/2", pins))
            }
            #[cfg(not(target_os = "linux"))]
            Runtime::Model { artifact, .. } => digest(&(artifact, self.attachment("laboratory")?)),
            #[cfg(not(target_os = "linux"))]
            Runtime::Service { provider, .. } => {
                digest(&(provider, self.attachment("laboratory")?))
            }
            #[cfg(target_os = "linux")]
            Runtime::Model { artifact, .. } => {
                if !self.model_envelope(artifact)? {
                    return Err("Missing model artifact".into());
                }
                Ok(artifact.clone())
            }
            #[cfg(target_os = "linux")]
            Runtime::Service { provider, .. } => digest(&self.attachment(provider)?),
            Runtime::Structured { provider, .. } => digest(&self.attachment(provider)?),
        }
    }
}

impl Context<'_> {
    pub(super) async fn provider(
        &self,
        person: Option<String>,
        name: String,
        socket: Option<String>,
    ) -> Result<Value, String> {
        if self.actor.is_some() {
            return Err("Choose local provider connections on this device".into());
        }
        if name.is_empty() || name.len() > 256 || name.contains(char::is_control) {
            return Err("Invalid provider name".into());
        }
        if let Some(uid) = person.as_deref() {
            if uid.trim().is_empty() || uid.len() > 256 || uid.contains(char::is_control) {
                return Err("Choose a person UID".into());
            }
            if socket.is_some()
                && !store::people::is_active(&self.engine.store.pool, uid)
                    .await
                    .map_err(error)?
            {
                return Err("Only an active person may receive a provider".into());
            }
        }
        let path = Private::new(&self.host.root, person.as_deref())?.provider(&name);
        if let Some(socket) = socket {
            if socket.len() > 4096
                || !std::path::Path::new(&socket).is_absolute()
                || socket.contains('\0')
            {
                return Err("Choose an absolute local provider socket".into());
            }
            let nonce = nucleus::new_uid("provider");
            let pinned = identity(&socket)?;
            archive::write(
                &path,
                &Attachment {
                    name: name.clone(),
                    identity: pinned,
                    nonce,
                    socket,
                },
            )?;
            Ok(json!({"provider":name,"person":person,"attached":true}))
        } else {
            if path.try_exists().map_err(error)? {
                std::fs::remove_file(path).map_err(error)?;
            }
            Ok(json!({"provider":name,"person":person,"attached":false}))
        }
    }

    pub(super) async fn infer(
        &self,
        draft: &Draft,
        frame: &mut Frame,
        state: &[f64],
        instance: Option<(&Revision, u64)>,
    ) -> Result<(Fields<Value>, Vec<f64>), String> {
        let work = async {
            match &draft.runtime {
                Runtime::Rule => Ok((Fields::new(), vec![])),
                Runtime::Graph(graph) => self.graph(draft, graph, frame, state, instance).await,
                Runtime::Model {
                    inputs, outputs, ..
                }
                | Runtime::Service {
                    inputs, outputs, ..
                } => {
                    let vector = inputs
                        .iter()
                        .map(|expr| nucleus::geist::numeric(&frame.eval(expr)?))
                        .collect::<Result<Vec<_>, String>>()?;
                    let (values, state) = self
                        .numeric(&draft.runtime, vector, state, draft.budget_ms)
                        .await?;
                    if values.len() != outputs.len()
                        || !values.iter().chain(&state).all(|v| v.is_finite())
                    {
                        return Err("Model output shape or state is invalid".into());
                    }
                    Ok((
                        outputs
                            .iter()
                            .cloned()
                            .zip(values.into_iter().map(Value::from))
                            .collect(),
                        state,
                    ))
                }
                Runtime::Structured {
                    provider,
                    inputs,
                    outputs,
                } => {
                    let selected = inputs
                        .iter()
                        .map(|(name, e)| frame.eval(e).map(|x| (name.clone(), x)))
                        .collect::<Result<Fields<_>, String>>()?;
                    let nonce = nucleus::new_uid("invocation");
                    let payload =
                        json!({"version":1,"nonce":nonce,"inputs":selected,"outputs":outputs});
                    let mut response = exchange(self.store.endpoint(provider)?, payload).await?;
                    if response["version"] != 1 || response["nonce"] != nonce {
                        return Err("Stale or incompatible response".into());
                    }
                    let values: Fields<Value> =
                        serde_json::from_value(response["outputs"].take()).map_err(error)?;
                    if values.len() != outputs.len()
                        || !outputs
                            .iter()
                            .all(|(n, d)| values.get(n).is_some_and(|v| d.accepts(v)))
                    {
                        return Err("Provider returned undeclared or invalid values".into());
                    }
                    Ok((values, vec![]))
                }
            }
        };
        tokio::time::timeout(Duration::from_millis(u64::from(draft.budget_ms)), work)
            .await
            .map_err(|_| "Provider deadline expired".to_owned())?
    }
}

#[cfg(any(unix, windows))]
pub(super) async fn exchange(path: String, data: Value) -> Result<Value, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let limit = if data.get("work").is_some() {
        64 << 20
    } else {
        8 << 20
    };
    let bytes = serde_json::to_vec(&data).map_err(error)?;
    if bytes.len() > limit {
        return Err("Bound the disclosed input to 8 MiB".into());
    }
    #[cfg(windows)]
    let mut stream = tokio::net::windows::named_pipe::ClientOptions::new()
        .open(path)
        .map_err(error)?;
    #[cfg(unix)]
    let mut stream = tokio::net::UnixStream::connect(path).await.map_err(error)?;
    stream.write_u32(bytes.len() as u32).await.map_err(error)?;
    stream.write_all(&bytes).await.map_err(error)?;
    let size = stream.read_u32().await.map_err(error)? as usize;
    if size > limit {
        return Err("Provider reply exceeds 8 MiB".into());
    }
    let mut response = vec![0; size];
    stream.read_exact(&mut response).await.map_err(error)?;
    serde_json::from_slice(&response).map_err(error)
}

#[cfg(not(any(unix, windows)))]
pub(super) async fn exchange(_: String, _: Value) -> Result<Value, String> {
    Err("This device has no Unix socket transport".into())
}
