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
tokio::task_local! {
    static CONNECTION: (String, Option<remote::Block>);
}

pub(super) fn connected() -> bool {
    CONNECTION.try_with(|_| ()).is_ok()
}

pub(super) async fn authorize(
    ctx: &Context<'_>,
    request: &Request,
) -> Result<Option<Value>, String> {
    let Ok((channel, block)) = CONNECTION.try_with(Clone::clone) else {
        return Ok(None);
    };
    if ctx.actor.is_some() {
        return Err("The private worker has no delegated Cell login".into());
    }
    match request {
        Request::Train { operation, .. } => {
            if operation
                .pointer("/Prepare/demonstrations")
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
            {
                return Err(
                    "Resolve authorized demonstration channels at the originating Cell".into(),
                );
            }
            if ["Start", "Resume", "Step"]
                .iter()
                .any(|k| operation.get(*k).is_some())
                && block.is_none()
            {
                return Err("Training requires a bounded worker request".into());
            }
        }
        Request::Model { task }
            if task.pointer("/study/trust_local") != Some(&Value::Bool(true)) => {}
        Request::Site { .. } => {}
        Request::Read { call } if call.owner=="laboratory" && call.version==1
            && matches!(call.member.as_str(),"form"|"ports")
            && call.subject.is_empty() && call.part.is_empty() => {}
        Request::Describe {
            owner: Some(name), ..
        } if name == "laboratory" => {}
        _ => return Err("The private socket serves confined Laboratory operations only".into()),
    }
    ctx.store.pin_channel(&channel)?;
    if block.is_none()
        && let Request::Train { operation, .. } = request
        && operation.get("Inspect").is_some()
    {
        ctx.recover_remote_cursor(operation).await?;
    }
    if let Some(block) = block {
        let Request::Train {
            operation,
            provider,
        } = request
        else {
            return Err("Only training uses a worker cursor".into());
        };
        return ctx
            .remote_block(block, operation.clone(), provider.clone())
            .await
            .map(Some);
    }
    Ok(None)
}

async fn answer(engine: &Engine, mut socket: UnixStream) -> Result<(), String> {
    let n = socket.read_u32().await.map_err(error)? as usize;
    if n > LIMIT {
        return Err("Worker request too large".into());
    }
    let mut bytes = vec![0; n];
    socket.read_exact(&mut bytes).await.map_err(error)?;
    let remote::Envelope {
        version,
        nonce,
        channel,
        block,
        mut work,
    } = serde_json::from_slice(&bytes).map_err(error)?;
    if version != remote::VERSION || !nucleus::valid_uid(&nonce, "bridge") {
        return Err("Missing worker request identity".into());
    }
    let annotated = match &mut work {
        Request::Train { operation, .. } | Request::Site { operation, .. } => {
            remote::strip_project_sources(operation)
        }
        Request::Model { task } => remote::strip_project_sources(task),
        _ => false,
    };
    let outcome = if annotated {
        Err("Keep project annotations on the originating Cell".to_owned())
    } else {
        // Losing the sole reply channel cancels the block's worker token.
        // Consult the cursor before authorizing any more work.
        tokio::select! {
            _ = socket.read_u8() => return Err("Laboratory caller disconnected".into()),
            outcome = CONNECTION.scope((channel,block),engine.geist(None,work)) => outcome.map_err(error),
        }
    };
    let response = match outcome {
        Ok(output) => json!({"version":version,"nonce":nonce,"result":output}),
        Err(reason) => json!({"version":version,"nonce":nonce,"error":reason.to_string()}),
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn send(engine: &Engine, channel: &str, work: Value) -> Value {
        let (mut client, server) = UnixStream::pair().unwrap();
        let nonce = nucleus::new_uid("bridge");
        let payload = serde_json::to_vec(
            &json!({"version":remote::VERSION,"nonce":nonce,"channel":channel,"work":work}),
        )
        .unwrap();
        let io = async {
            client.write_u32(payload.len() as u32).await.unwrap();
            client.write_all(&payload).await.unwrap();
            let mut bytes = vec![0; client.read_u32().await.unwrap() as usize];
            client.read_exact(&mut bytes).await.unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        let (r, value) = tokio::join!(answer(engine, server), io);
        r.unwrap();
        assert_eq!(value["nonce"], nonce);
        value
    }

    #[tokio::test]
    async fn a_private_worker_pins_one_principal_and_cannot_act_as_its_cell() {
        let worker = tempfile::tempdir().unwrap();
        let origin = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        super::super::install(&engine, "test".into(), worker.path().to_owned()).unwrap();
        let a = Private::new(origin.path(), Some("one"))
            .unwrap()
            .channel()
            .unwrap();
        let b = Private::new(origin.path(), Some("two"))
            .unwrap()
            .channel()
            .unwrap();
        assert_ne!(a, b);
        let inspect = json!({"do":"describe","owner":"laboratory"});
        assert_eq!(
            send(&engine, &a, inspect.clone()).await["result"]["owner"],
            "laboratory"
        );
        assert!(send(&engine, &b, inspect.clone()).await["error"].is_string());
        let schema=send(&engine,&a,inspect.clone()).await;
        for member in ["form","ports"] {
            let active=json!({"do":"read","call":{"owner":"laboratory","version":1,"member":member,
                "args":schema["result"]["logic"][member]["example"]}});
            assert!(send(&engine,&a,active.clone()).await["result"].is_object());
            assert!(send(&engine,&b,active).await["error"].is_string());
        }
        let annotated = json!({"do":"train","operation":{"Create":{"project":{"sources":[{}]}}}});
        assert_eq!(
            send(&engine, &a, annotated).await["error"],
            "Keep project annotations on the originating Cell"
        );
        for denied in [
            json!({"do":"describe","owner":"engine"}),
            json!({"do":"read","call":{"owner":"engine","version":1,"member":"form"}}),
            json!({"do":"read","call":{"owner":"laboratory","version":1,"member":"library"}}),
            json!({"do":"read","call":{"owner":"laboratory","version":1,"member":"ports","subject":"foreign"}}),
            json!({"do":"list"}),
            json!({"do":"provider","name":"foreign","socket":null}),
            json!({"do":"model","task":{"study":{"trust_local":true}}}),
            json!({"do":"train","operation":{"Start":{"id":"try"}}}),
            json!({"do":"train","operation":{"Prepare":{"demonstrations":[{"binding":{}}]}}}),
        ] {
            assert!(send(&engine, &a, denied).await["error"].is_string());
        }
        let restarted = Arc::new(Engine::open_memory().await.unwrap());
        super::super::install(&restarted, "test".into(), worker.path().to_owned()).unwrap();
        assert!(send(&restarted, &b, inspect.clone()).await["error"].is_string());
        assert!(send(&restarted, &a, inspect).await["result"].is_object());
    }
}
