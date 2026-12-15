use super::*;

fn assert_absent(directory: &std::path::Path, marker: &str) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            assert_absent(&entry.path(), marker);
        } else if kind.is_file() {
            let bytes = std::fs::read(entry.path()).unwrap();
            assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                "A private observation reached a durable file");
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn private_worker_refuses_tainted_sessions_and_inherits_the_admission_deadline() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{UnixListener, UnixStream};
    async fn receive(socket: &mut UnixStream) -> Value {
        let size = socket.read_u32().await.unwrap() as usize;
        assert!(size < 16384);
        let mut data = vec![0; size];
        socket.read_exact(&mut data).await.unwrap();
        nucleus::geist::graph::decode(&data).unwrap()
    }
    async fn send(socket: &mut UnixStream, message: &Value) {
        let data = serde_json::to_vec(message).unwrap();
        socket.write_u32(data.len() as u32).await.unwrap();
        socket.write_all(&data).await.unwrap();
    }
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let host = prepare(&engine, "cell".into(), root.path().into()).unwrap();
    let ctx = host.context(&engine, None).unwrap();
    let socket = root.path().join("private");
    let listener = UnixListener::bind(&socket).unwrap();
    ctx.provider(None, "demo".into(), Some(socket.display().to_string())).await.unwrap();
    let marker = nucleus::new_uid("private");
    let expected = marker.clone();
    let server = tokio::spawn(async move {
        let mut previous = Value::Null;
        for attempt in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let hello = receive(&mut stream).await;
            assert_eq!(hello["retain"], false);
            assert_ne!(hello["session"], previous);
            previous = hello["session"].clone();
            send(&mut stream, &hello).await;
            let mut req = receive(&mut stream).await;
            assert_eq!(req["inputs"]["note"], expected);
            assert_eq!(req["retain"], false);
            assert_eq!(req["session"], previous);
            assert!((1..=8000).contains(&req["remaining_ms"].as_u64().unwrap()));
            if attempt == 1 { req["cost_microusd"] = json!(1); }
            req["outputs"] = if attempt == 0 { json!({"ready":expected}) }
                else { json!({"ready":true}) };
            send(&mut stream, &req).await;
            if attempt < 2 {
                let mut byte = [0];
                let eof = tokio::time::timeout(std::time::Duration::from_secs(3),
                    stream.read(&mut byte)).await.unwrap().unwrap();
                assert_eq!(eof, 0, "Invalid replies must retire the worker before reuse");
            }
        }
    });
    let mut graph = json!(Graph::direct());
    let node = &mut graph["nodes"]["activation"];
    node["processor"] = json!({"kind":"provider","revision":"one",
        "name":"demo","persistent":true,"read_only":true});
    node["inputs"] = json!({"note":{"source":{"from":"event","path":"/note"},
        "field":{"domain":{"text":{"bytes":256}},"meaning":"Note","delivery":"value"},
        "disclose":true}});
    let id = enable(&ctx, json!({"name":"Private","budget_ms":10000,"runtime":{"graph":graph},
        "reads":{},"result":{"read":"/model/ready"}})).await;
    let event = json!({"note":marker,"unselected":[marker]});
    for attempt in 0..3 {
        let ticket = format!("private-{attempt}");
        let observation = decisions::Observation {
            at: now() - 2000, reads: Fields::new(), epoch:ctx.store.get(&id).unwrap().epoch,
        };
        let result = ctx.invoke_observed(id.clone(), ticket.clone(), event.clone(),
            false, None, Some(observation)).await;
        match attempt {
            0 => assert!(result.unwrap_err().contains("malformed")),
            1 => assert!(result.unwrap_err().contains("cost allowance")),
            _ => assert_eq!(result.unwrap().decision.result, true),
        }
        let saved = ctx.store.trace(&id, &ticket).unwrap().unwrap();
        assert!(saved.ephemeral && saved.event.is_null() && saved.outputs.is_empty());
        assert!(saved.decision.result.is_null());
        let replay = ctx.replay(&id, &ticket).unwrap();
        assert_eq!(replay["reason"], "No input retention");
        assert_eq!(replay["external_calls"], 0);
        let again = ctx.invoke(id.clone(), ticket, event.clone(), false, None).await;
        if attempt < 2 { assert_eq!(again.unwrap_err(), "Private decision"); }
        else { assert!(again.unwrap().decision.result.is_null()); }
        assert_absent(root.path(), &marker);
    }
    server.await.unwrap();
    let history = ctx.store.history(&ctx.store.get(&id).unwrap(), 0).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 3);
    assert!(!history.to_string().contains(&marker));
}

#[tokio::test]
async fn nested_events_cannot_silently_widen_retention() {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let host = prepare(&engine, "cell".into(), root.path().into()).unwrap();
    let ctx = host.context(&engine, None).unwrap();
    let child = |runtime: Value| json!({"name":"Child","budget_ms":10000,
        "runtime":runtime,"reads":{},"result":{"read":"/event/value"}});
    let outer = |id: &Revision| json!({"name":"Parent","budget_ms":10000,
        "runtime":{"graph":Graph::direct()},"reads":{},
        "actions":[{"call":{"owner":"geist","member":"invoke","version":1,
            "args":{"binding":id,"event":{"value":"initial"}}},
            "slots":{"/event/value":{"domain":{"text":{"bytes":256}},"value":{"read":"/event/value"}}}}]});
    let retained = enable(&ctx, child(json!("rule"))).await;
    let rejected = ctx.install(serde_json::from_value(outer(&retained)).unwrap(), None).await.unwrap_err();
    assert!(rejected.contains("without input retention"), "{rejected}");
    assert_eq!(ctx.store.get(&retained).unwrap().sequence, 0);
    let private = enable(&ctx, child(json!({"graph":Graph::direct()}))).await;
    let parent = enable(&ctx, outer(&private)).await;
    let marker = nucleus::new_uid("note");
    let t = ctx.invoke(parent.clone(), "send".into(), json!({"value":marker}), false, None).await.unwrap();
    // The parent committed one invocation. Its child only returned a value
    // and therefore passed without committing any additional effects.
    assert_eq!(t.status, "committed");
    assert_eq!(t.effects.len(), 1);
    assert_eq!(t.effects[0]["status"], "passed");
    assert!(t.effects[0]["result"].is_null());
    let child_ticket = t.effects[0]["ticket"].as_str().unwrap();
    let child = ctx.store.trace(&private, child_ticket).unwrap().unwrap();
    assert!(child.ephemeral && child.event.is_null() && child.decision.result.is_null());
    assert!(child.effects.is_empty());
    let saved = ctx.store.trace(&parent, "send").unwrap().unwrap();
    assert!(saved.ephemeral && saved.event.is_null());
    assert_eq!(saved.effects, vec![Value::Null]);
    assert_eq!(ctx.store.get(&private).unwrap().sequence, 1);
    assert_absent(root.path(), &marker);
}
