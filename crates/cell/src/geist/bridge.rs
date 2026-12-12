//! The private worker socket accepts no authority-management, engine or
//! arbitrary client messages. A forwarded socket needs the same protection
//! as the local operator's Laboratory.
use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
};

const LIMIT: usize = 64 << 20;
async fn answer(engine: &Engine, mut socket: UnixStream) -> Result<(), String> {
    let n = socket.read_u32().await.map_err(error)? as usize;
    if n > LIMIT {
        return Err("Worker request too large".into());
    }
    let mut bytes = vec![0; n];
    socket.read_exact(&mut bytes).await.map_err(error)?;
    let mut v: Value = serde_json::from_slice(&bytes).map_err(error)?;
    if v["version"] != 1 || !v["nonce"].is_string() {
        return Err("Missing worker request identity".into());
    }
    let request: Request = serde_json::from_value(v["work"].take()).map_err(error)?;
    if !matches!(
        request,
        Request::Train { .. }
            | Request::Site { .. }
            | Request::Model { .. }
            | Request::Describe { .. }
    ) {
        return Err("This socket serves Laboratory tasks".into());
    }
    let response = match engine.geist(None, request).await {
        Ok(output) => json!({"version":1,"nonce":v["nonce"],"result":output}),
        Err(reason) => json!({"version":1,"nonce":v["nonce"],"error":reason.to_string()}),
    };
    let bytes = serde_json::to_vec(&response).map_err(error)?;
    if bytes.len() > LIMIT {
        return Err("Page the worker result".into());
    }
    socket.write_u32(bytes.len() as u32).await.map_err(error)?;
    socket.write_all(&bytes).await.map_err(error)?;
    socket.shutdown().await.map_err(error)
}

pub async fn serve(engine: Arc<Engine>, path: &Path) -> std::io::Result<()> {
    use std::io::Error;
    if !path.is_absolute() {
        return Err(Error::other("Choose an absolute socket path"));
    }
    let parent = path
        .parent()
        .ok_or_else(|| Error::other("Missing worker directory"))?;
    archive::private(parent).map_err(Error::other)?;
    let metadata = fs::symlink_metadata(parent)?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
        return Err(Error::other("Use a private worker directory (0700)"));
    }
    let socket = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let uid = fs::metadata(path)?.uid();
    let available = Arc::new(Semaphore::new(8));
    let mut tasks = tokio::task::JoinSet::new();
    let result = loop {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>break Ok(()),
            Some(_)=tasks.join_next()=>{},
            connection=socket.accept()=>{
                let Ok((client,_))=connection else{break Err(Error::other("Worker socket closed"));};
                let Ok(permit)=available.clone().try_acquire_owned() else{continue;};
                if client.peer_cred().map(|cred|cred.uid()).ok()!=Some(uid){continue;}
                let host=engine.clone();
                tasks.spawn(async move{
                    let _permit=permit;
                    let _=tokio::time::timeout(Duration::from_secs(305),answer(&host,client)).await;
                });
            }
        }
    };
    tasks.shutdown().await;
    fs::remove_file(path)?;
    result
}
