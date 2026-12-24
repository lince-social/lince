use super::*;

#[cfg(unix)]
mod bridge;

#[cfg(unix)]
#[tokio::test]
async fn external_clients_restore_scopes_reject_stale_edits_and_revoke_the_listener() {
    let (host, _, _root, record, _) = fixture(false).await;
    let permissions = json!({"read":true,"write":true,"karma":false,"manage_commands":false,
        "execute_commands":false,"records":[record,record]});
    let add = json!({"op":"add","name":"My editor","permissions":permissions});
    let (list, private) = host.external_agents(add.clone()).await.unwrap();
    assert!(private.is_none());
    assert_eq!(list[0]["listening"], true, "{list}");
    assert_eq!(list[0]["permissions"]["records"], json!([record]));
    let id = &list[0]["id"];
    assert!(host.external_agents(add).await.is_err());
    let copy = json!({"op":"copy","id":id,"revision":1,"toml":false});
    let (_, json_config) = host.external_agents(copy.clone()).await.unwrap();
    let config: serde_json::Value = serde_json::from_str(&json_config.unwrap().0).unwrap();
    let editor = &config["mcpServers"]["lince"];
    assert_eq!(editor["args"], json!(["--mcp-stdio"]));
    assert_eq!(&editor["env"]["LINCE_MCP_PAIRING"], id);
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    assert_eq!(
        editor["env"]["XDG_RUNTIME_DIR"].as_str(),
        directory.to_str()
    );
    let token = editor["env"]["LINCE_MCP_TOKEN"].as_str().unwrap();
    assert!(transport::mcp::paired::valid_token(token));
    let (listing, toml) = host
        .external_agents(json!({"op":"copy","id":id,"revision":1,"toml":true}))
        .await
        .unwrap();
    let toml = toml.unwrap();
    let (server, environment) = toml.0.split_once("[mcp_servers.lince.env]").unwrap();
    assert!(!server.contains(token));
    let expected = format!(
        "XDG_RUNTIME_DIR = {}",
        json!(directory).to_string().replace('\u{7f}', "\\u007f")
    );
    assert!(environment.lines().any(|line| line == expected));
    assert!(environment.contains(token));
    assert!(!listing.to_string().contains(token));

    let update = json!({"op":"update","id":id,"revision":1,"name":"Editor",
        "permissions":{"read":true,"write":false,"karma":false,"manage_commands":false,
            "execute_commands":false,"records":[record]}});
    let (list, _) = host.external_agents(update).await.unwrap();
    assert_eq!(list[0]["permissions"]["write"], false);
    assert!(host.external_agents(copy).await.is_err());
    host.stop_all().await;
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let (list, _) = reopened
        .external_agents(json!({"op":"list"}))
        .await
        .unwrap();
    assert_eq!(list[0]["listening"], true, "{list}");
    assert_eq!(list[0]["revision"], 2);
    let (list, _) = reopened
        .external_agents(json!({"op":"enable","id":id,"revision":2,"enabled":false}))
        .await
        .unwrap();
    assert_eq!(list[0]["listening"], false);
    assert!(
        reopened
            .external_agents(json!({"op":"copy","id":id,"revision":3,"toml":true}))
            .await
            .is_err()
    );
    let (list, _) = reopened
        .external_agents(json!({"op":"revoke","id":id,"revision":3}))
        .await
        .unwrap();
    assert_eq!(list, json!([]));
    let clean = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_eq!(
        clean.external_agents(json!({"op":"list"})).await.unwrap().0,
        json!([])
    );
}

#[tokio::test]
async fn call_replies_do_not_receive_private_history_or_execute_returned_tools() {
    let (host, script, root, record, thread) = fixture(false).await;
    let reply = host
        .call_answer(&record, "Shared call".into(), "Question".into(), vec![])
        .await
        .unwrap();
    assert_eq!(reply, "Hello!");
    {
        let observed = script.observed.lock().unwrap();
        let (policy, messages) = observed.last().unwrap();
        assert_eq!(policy, "Shared call");
        assert!(matches!(messages.as_slice(),[Message::User(q)] if q=="Question"));
    }
    assert!(
        host.call_answer(
            &record,
            "Shared call".into(),
            "create a file".into(),
            vec![]
        )
        .await
        .is_err()
    );
    assert!(!root.path().join("hello.txt").exists());
    host.call_post(thread.clone(), record.clone(), reply)
        .await
        .unwrap();
    let saved = host
        .save_call_transcript(&thread, "Shared call only".into())
        .await
        .unwrap();
    assert_eq!(host.record(&saved).await.unwrap().body, "Shared call only");
    let profile = json!({"model":"local","direct":true,"phrases":"banana split"});
    host.call_preferences(&record, Some(profile.clone()))
        .await
        .unwrap();
    let before = host.call_epoch();
    host.stop_all().await;
    assert_ne!(host.call_epoch(), before);
    let next = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_eq!(next.call_preferences(&record, None).await.unwrap(), profile);
    assert!(
        next.call_preferences(&nucleus::new_uid("r"), None)
            .await
            .unwrap()
            .is_null()
    );
}

#[tokio::test]
async fn chat_starts_at_consent_and_never_replays_a_fiote_reply_or_a_previous_request() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let post = async |body: &str| {
        host.engine
            .act(
                Action::CreateMessage {
                    thread: thread.clone(),
                    author: None,
                    body: body.into(),
                    state: MessageState::Finished,
                    parent: None,
                    references: vec![],
                    content: vec![],
                },
                None,
            )
            .await
            .unwrap();
    };
    post("earlier").await;
    let mut cursor = None;
    assert!(
        host.call_chat(&thread, &mut cursor)
            .await
            .unwrap()
            .is_empty()
    );
    host.call_post(thread.clone(), record, "@Ada, continue".into())
        .await
        .unwrap();
    post("@Ada, new question").await;
    let messages = host.call_chat(&thread, &mut cursor).await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].1, "@Ada, new question");
    assert!(
        host.call_chat(&thread, &mut cursor)
            .await
            .unwrap()
            .is_empty()
    );
}
