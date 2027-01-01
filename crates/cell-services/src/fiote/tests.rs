use super::*;
use fiote::provider::{Reply, ToolCall, ToolDefinition};
use serde_json::json;
use transport::{ClientMessage, LaneHub, ServerMessage, Session};

mod bootstrap;
mod calls_and_pairings;
mod entry;
mod faces;
mod handoff;
mod intake;
mod live_voice;
mod providers;
mod saving;
mod threads;
mod working_directory;
mod workspace_inference;

#[tokio::test]
async fn physical_workspace_requests_use_existing_fiote_conversations_and_exact_replies() {
    let (host, script, _root, _record, thread) = fixture(false).await;
    let turn = host
        .start_physical_request("physical-test", &thread, "Explain this task")
        .await
        .unwrap();
    let answer = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Some(answer) = host.physical_reply(&turn).await.unwrap() {
                return answer;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(answer, "Hello!");
    assert_eq!(turn.request(), "physical-test");
    assert_eq!(turn.thread(), thread);
    assert!(!script.observed.lock().unwrap().is_empty());
    assert!(
        host.start_physical_request("invalid/id", &thread, "Hello")
            .await
            .is_err()
    );
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    let photo = nucleus::message::MessagePart::Attachment {
        name: "Requested camera frame.png".into(),
        mime_type: "image/png".into(),
        data: BASE64_STANDARD.encode(include_bytes!("../../../cell/tests/fixtures/fiote/photo.png")),
    };
    let image_turn = host
        .start_physical_request_with_content(
            "physical-image",
            &thread,
            "Explain this explicitly attached frame",
            std::slice::from_ref(&photo),
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while host.physical_reply(&image_turn).await.unwrap().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(script.observed.lock().unwrap().iter().any(|(_, messages)| messages.iter().any(|message| matches!(message, Message::RichUser { content, .. } if content.contains(&photo)))));
}

#[tokio::test]
async fn physical_workspace_cancellation_keeps_the_other_fiote_thread_running() {
    let (host, _, _root, record, thread) = fixture(true).await;
    let second = host.fiote_thread(&record, "Second surface").await.unwrap();
    let first = host
        .start_physical_request("first", &thread, "First task")
        .await
        .unwrap();
    let second = host
        .start_physical_request("second", &second, "Second task")
        .await
        .unwrap();
    assert!(host.physical_reply(&first).await.unwrap().is_none());
    assert!(host.physical_reply(&second).await.unwrap().is_none());
    assert!(!host.physical_waiting(&first).await.unwrap());
    store::message_content::save(&host.engine.store.pool, first.reply(), &[nucleus::message::MessagePart::Question { question: nucleus::question::Question {
        prompt: "Choose the physical task".into(), responder: record, schema: json!({"type":"object","properties":{"choice":{"type":"string"}},"required":["choice"]}), state: nucleus::question::State::Pending, answers: None, expires_ms: None,
    }}]).await.unwrap();
    assert!(host.physical_waiting(&first).await.unwrap());
    host.stop_physical_request(&first).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while host.physical_reply(&first).await.is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(host.physical_reply(&second).await.unwrap().is_none());
    host.stop_physical_request(&second).await.unwrap();
}

#[tokio::test]
async fn native_refresh_guards_serialize_separate_connections_and_release_on_drop() {
    use fiote::communication::auth::CredentialStore;
    let (host, _, _root, _, _) = fixture(false).await;
    let first = credentials::Credential {
        store: host.credentials.clone(),
        slot: "same-native-account".into(),
    };
    let second = credentials::Credential {
        store: host.credentials.clone(),
        slot: "same-native-account".into(),
    };
    let guard = first.refresh_guard().await.unwrap().unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(80), second.refresh_guard())
            .await
            .is_err()
    );
    drop(guard);
    assert!(second.refresh_guard().await.unwrap().is_some());
    let other = credentials::Credential {
        store: host.credentials.clone(),
        slot: "different-native-account".into(),
    };
    let _guard = first.refresh_guard().await.unwrap().unwrap();
    assert!(other.refresh_guard().await.unwrap().is_some());
}

async fn approve_fixture_agent(host: &Host, record: &str) {
    let (directory, _) = host
        .effective_working_directory(record)
        .await
        .unwrap()
        .unwrap();
    let status = host
        .handle(Request::ProjectAccess {
            record: record.into(),
            thread: None,
            directory,
            scope: ProjectScope::Unrestricted,
            confirmed: true,
        })
        .await
        .unwrap();
    assert_eq!(status.working_directory.scope, ProjectScope::Unrestricted);
}

async fn sign_in_to_program(host: &Arc<Host>, record: &str) {
    host.handle(Request::AgentAuthenticate {
        record: record.to_owned(),
        method: "browser".into(),
    })
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while host.agents.info(record).await.unwrap()["loginPending"] == true {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        host.agents.info(record).await.unwrap()["loginResult"]
            .as_str()
            .unwrap()
            .contains("Sign-in completed")
    );
}

#[tokio::test]
#[ignore = "Requires LINCE_TEST_AGENT_BIN; uses a local protocol fixture and no model"]
async fn agent_login_check_and_conversation_workflow_from_saved_account() {
    use ::fiote::communication::check::Stage;
    use ::fiote::connection::{Connection, Profile, Request as Account};
    let (host, _, root, record, _) = fixture(false).await;
    let log = root.path().join("requests.log");
    let executable = root.path().join("saved-agent");
    std::fs::copy(std::env::var("LINCE_TEST_AGENT_BIN").unwrap(), &executable).unwrap();
    let config = serde_json::from_value(json!({
        "command":executable,"args":[],"directory":root.path(),
        "environment":{"TEST_LOGIN_STATE":root.path().join("login"),"TEST_REQUEST_LOG":log}
    }))
    .unwrap();
    let request = |request| Request::Connections {
        record: record.clone(),
        request,
    };
    let check = || {
        request(Account::Check {
            id: "harness".into(),
        })
    };
    host.handle(request(Account::Save {
        profile: Profile {
            id: "harness".into(),
            name: "Office".into(),
            connection: Connection::Harness { config },
        },
    }))
    .await
    .unwrap();
    host.handle(request(Account::Select {
        id: "harness".into(),
        api_key: None,
    }))
    .await
    .unwrap();
    approve_fixture_agent(&host, &record).await;
    assert!(!log.exists(), "saving should not launch the program");
    let blocked = host.handle(check()).await.unwrap();
    let status = blocked.connections.check.unwrap();
    assert_eq!(status.stage, Stage::Authentication, "{}", status.detail);
    assert!(!status.ready);
    let info = blocked.agent_info.unwrap();
    assert_eq!(info["authMethods"][0]["id"], "browser");
    assert!(info["configOptions"].is_null());
    sign_in_to_program(&host, &record).await;
    assert!(host.profile_status(&record).await.unwrap().check.is_none());
    let connected = host.handle(check()).await.unwrap();
    let status = connected.connections.check.unwrap();
    assert!(status.ready, "{}", status.detail);
    let info = connected.agent_info.unwrap();
    assert!(!info["configOptions"].as_array().unwrap().is_empty());
    assert!(info["loginResult"].is_null());
    host.handle(Request::AgentSetOption {
        record: record.clone(),
        option: "model".into(),
        value: "small".into(),
    })
    .await
    .unwrap();
    let folder = root.path().join("work");
    std::fs::create_dir(&folder).unwrap();
    host.handle(Request::WorkingDirectory {
        record: record.clone(),
        directory: folder.clone(),
    })
    .await
    .unwrap();
    assert!(host.profile_status(&record).await.unwrap().check.is_none());
    assert!(host.agents.info(&record).await.is_none());
    let host = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let active = host.load(&record).unwrap().unwrap().agent.unwrap();
    assert_eq!(active.directory, folder.canonicalize().unwrap());
    assert_eq!(active.options["model"], "small");
    let profiles = host.profiles(&record).unwrap();
    assert!(profiles.entries.iter().any(|profile| {
        profiles.selected.as_ref() == Some(&profile.id)
            && matches!(&profile.connection, Connection::Harness { config } if config == &active)
    }));
    approve_fixture_agent(&host, &record).await;
    let reopened = host.handle(check()).await.unwrap();
    let info = reopened.agent_info.unwrap();
    assert_eq!(info["configOptions"][1]["currentValue"], "small");
    assert!(info["agentCapabilities"]["auth"]["logout"].is_object());
    let signed_out = host
        .handle(Request::AgentLogout {
            record: record.clone(),
        })
        .await
        .unwrap();
    assert!(signed_out.agent_info.is_none());
    assert!(signed_out.connections.check.is_none());
    assert!(!root.path().join("login").exists());
    let blocked = host.handle(check()).await.unwrap();
    assert_eq!(
        blocked.connections.check.unwrap().stage,
        Stage::Authentication
    );
    assert_eq!(
        blocked.agent_info.unwrap()["authMethods"][0]["id"],
        "browser"
    );

    std::fs::remove_file(executable).unwrap();
    let missing = host.handle(check()).await.unwrap();
    assert!(!missing.connections.check.unwrap().ready);
    assert!(missing.agent_info.is_none());

    let requests = std::fs::read_to_string(log).unwrap();
    let count = |method: &str| requests.lines().filter(|&line| line == method).count();
    assert_eq!(count("authenticate"), 1);
    assert_eq!(count("logout"), 1);
    assert_eq!(count("session/new"), 4);
    assert_eq!(count("session/set_config_option"), 2);
    assert_eq!(count("session/prompt"), 0);
}

#[tokio::test]
#[ignore = "Requires LINCE_TEST_AGENT_BIN pointing to lince-acp-test-agent; uses no model"]
async fn agent_login_check_and_conversation_workflow_context_reuse_and_compaction() {
    let (host, _, root, record, thread) = fixture(false).await;
    let prompts = root.path().join("prompts.log");
    let sessions = root.path().join("sessions.log");
    let config = serde_json::from_value(json!({
        "command":std::env::var("LINCE_TEST_AGENT_BIN").unwrap(),"args":[],"directory":root.path(),
        "environment":{"TEST_HOST_WORKFLOW":"1","TEST_CONTEXT_LOG":prompts,"TEST_SESSION_LOG":sessions}
    })).unwrap();
    let mut settings = host
        .handle(Request::AgentConfigure {
            record: record.clone(),
            config,
        })
        .await
        .unwrap()
        .settings;
    approve_fixture_agent(&host, &record).await;
    settings.context_budget_bytes = Some(12_288);
    host.handle(Request::Configure {
        record: record.clone(),
        settings,
        api_key: None,
    })
    .await
    .unwrap();
    for message in [
        "begin",
        "raise usage",
        "after compact",
        "resumed",
        "no tools",
    ] {
        if message == "resumed" {
            host.stop_all().await;
        } else if message == "no tools" {
            host.handle(Request::ContextSettings {
                record: record.clone(),
                settings: json!({"skills":false,"lince_tools":false}),
            })
            .await
            .unwrap();
        }
        host.send(&thread, message).await.unwrap().unwrap();
        wait(&host).await;
    }
    let read_lines = |path| {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    let sent = read_lines(prompts);
    assert_eq!(sent.len(), 6, "{sent:?}");
    for index in [0, 3] {
        assert!(
            sent[index]
                .to_string()
                .contains("Be useful. This is my prompt.")
        );
        assert!(sent[index].to_string().contains("Skill using-skills"));
    }
    for (index, text) in [(1, "raise usage"), (2, "/compact"), (4, "resumed")] {
        assert_eq!(sent[index].as_array().unwrap().len(), 1);
        assert_eq!(sent[index][0]["text"], text);
    }
    assert!(!sent[5].to_string().contains("Skill using-skills"));
    let connections = read_lines(sessions);
    assert!(
        connections.first().unwrap()["mcpServers"]
            .as_array()
            .unwrap()
            .len()
            == 1
    );
    assert_eq!(connections.last().unwrap()["mcpServers"], json!([]));
    let messages = rows(&host, &thread).await;
    assert!(
        messages
            .iter()
            .all(|message| !message.body.contains("internal summary"))
    );
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.body == "normal reply")
            .count(),
        5
    );
    host.stop_all().await;
}

#[tokio::test]
#[ignore = "Requires LINCE_TEST_AGENT_BIN pointing to lince-acp-test-agent; uses no model"]
async fn agent_login_check_and_conversation_workflow() {
    let (host, _, root, record, thread) = fixture(false).await;
    let log = root.path().join("requests.log");
    let config: ::fiote::acp::Config = serde_json::from_value(json!({
        "command":std::env::var("LINCE_TEST_AGENT_BIN").unwrap(),"args":[],"directory":root.path(),
        "environment":{"TEST_HOST_WORKFLOW":"1","TEST_LOGIN_STATE":root.path().join("login"),"TEST_REQUEST_LOG":log}
    })).unwrap();
    host.handle(Request::AgentConfigure {
        record: record.clone(),
        config: config.clone(),
    })
    .await
    .unwrap();
    approve_fixture_agent(&host, &record).await;
    let status = host
        .handle(Request::AgentDiscover {
            record: record.clone(),
            config: config.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        status.agent_info.unwrap()["agentInfo"]["name"],
        "test-agent"
    );
    sign_in_to_program(&host, &record).await;
    let status = host
        .handle(Request::AgentCheck {
            record: record.clone(),
            config,
        })
        .await
        .unwrap();
    assert_eq!(
        status.agent_info.as_ref().unwrap()["connectionCheck"]["ready"],
        true,
        "{:?}",
        status.agent_info
    );
    assert!(
        !std::fs::read_to_string(&log)
            .unwrap()
            .contains("session/prompt")
    );
    let status = host
        .handle(Request::AgentSetOption {
            record: record.clone(),
            option: "model".into(),
            value: "small".into(),
        })
        .await
        .unwrap();
    assert!(status.agent_info.unwrap()["connectionCheck"].is_null());
    let (stop, _) = watch::channel(false);
    host.running.lock().await.insert(
        (thread.clone(), record.clone()),
        Running {
            shutdown: Default::default(),
            record: record.clone(),
            stop,
        },
    );
    let status = host
        .handle(Request::AgentSetOption {
            record: record.clone(),
            option: "model".into(),
            value: "small".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        status.saved.as_deref(),
        Some("Saved. Applies from the next reply.")
    );
    host.running.lock().await.clear();
    let status = host
        .handle(Request::SessionOptions {
            record: None,
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert!(status.agent_session.unwrap().connected);
    let status = host
        .handle(Request::SessionSetOption {
            record: None,
            thread: thread.clone(),
            option: "model".into(),
            value: "large".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(status.agent_session.unwrap().state).unwrap()["options"][1]["currentValue"],
        "large"
    );
    assert_eq!(
        host.load(&record).unwrap().unwrap().agent.unwrap().options["model"],
        "small"
    );
    assert!(
        !std::fs::read_to_string(&log)
            .unwrap()
            .contains("session/prompt")
    );
    for turn in 0..2 {
        host.send(&thread, "Exercise the local test agent workflow.")
            .await
            .unwrap()
            .unwrap();
        if turn == 0 {
            let status = host
                .handle(Request::SessionSetOption {
                    record: None,
                    thread: thread.clone(),
                    option: "speed".into(),
                    value: true.into(),
                })
                .await
                .unwrap();
            assert_eq!(status.agent_session.unwrap().pending["speed"], true);
        }
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !host.running.lock().await.is_empty() {
                for activity in host.agents.activity(&record).await {
                    if let Some(permission) = activity.permission {
                        let state = host
                            .handle(Request::InspectThread {
                                thread: thread.clone(),
                            })
                            .await
                            .unwrap();
                        assert!(
                            state
                                .participants
                                .iter()
                                .any(|p| p.id == record && p.replying)
                        );
                        host.agents
                            .answer(&record, &thread, &permission.id, Some("allow".into()))
                            .await
                            .unwrap();
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let messages = rows(&host, &thread).await;
        if turn == 1 {
            let status = host
                .handle(Request::InspectThread {
                    thread: thread.clone(),
                })
                .await
                .unwrap()
                .agent_session
                .unwrap();
            assert!(status.pending.is_empty());
            assert_eq!(
                serde_json::to_value(status.state).unwrap()["options"][3]["currentValue"],
                true
            );
        }
        assert!(
            messages
                .iter()
                .any(|message| message.body == "Hello from agent"),
            "{messages:?}"
        );
        host.stop_all().await;
    }
    assert!(
        std::fs::read_to_string(log)
            .unwrap()
            .contains("session/load")
    );
}

#[tokio::test]
#[ignore = "Requires LINCE_TEST_AGENT_BIN; uses a local protocol fixture and no model"]
async fn agent_question_answers_stay_on_the_question_and_cancel_when_the_turn_stops() {
    let (host, _, root, record, thread) = fixture(false).await;
    store::organs::ensure_local(&host.engine.store.pool, "http://localhost")
        .await
        .unwrap();
    let log = root.path().join("questions.log");
    let config = serde_json::from_value(json!({"command":std::env::var("LINCE_TEST_AGENT_BIN").unwrap(),"args":[],"directory":root.path(),"environment":{"TEST_QUESTION":"1","TEST_HOST_WORKFLOW":"1","TEST_REQUEST_LOG":log}})).unwrap();
    host.handle(Request::AgentConfigure {
        record: record.clone(),
        config,
    })
    .await
    .unwrap();
    approve_fixture_agent(&host, &record).await;
    for cancel in [false, true] {
        host.send(&thread, "Ask the fixture question")
            .await
            .unwrap()
            .unwrap();
        let (message, mut content) =
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    for message in rows(&host, &thread).await {
                        if let Some(content) = store::records::get_extension(
                            &host.engine.store.pool,
                            &message.uid,
                            "lince.message-content",
                        )
                        .await
                        .unwrap()
                        {
                            if content["parts"][0]["question"]["state"] == "pending" {
                                return (message.uid, content);
                            }
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
        assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), -1.);
        if cancel {
            host.stop_all().await;
            assert!(
                host.running.lock().await.is_empty(),
                "the store must stay open until the interrupted reply is saved"
            );
        } else {
            content["parts"][0]["question"]["state"] = "answered".into();
            content["parts"][0]["question"]["answers"] = json!({"choice":"right"});
            host.engine
                .act(
                    Action::SetExtension {
                        target: message.clone(),
                        namespace: "lince.message-content".into(),
                        fds: content,
                    },
                    None,
                )
                .await
                .unwrap();
        }
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let content = store::records::get_extension(
                    &host.engine.store.pool,
                    &message,
                    "lince.message-content",
                )
                .await
                .unwrap()
                .unwrap();
                if host.running.lock().await.is_empty()
                    && content["parts"][0]["question"]["state"]
                        == if cancel { "cancelled" } else { "answered" }
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), 1.);
    }
    let requests = std::fs::read_to_string(log).unwrap();
    assert_eq!(
        requests
            .lines()
            .filter(|line| *line == "session/prompt")
            .count(),
        2
    );
}

#[tokio::test]
async fn failed_agent_check_reports_status_without_saving_or_sending_messages() {
    let (host, provider, root, record, thread) = fixture(false).await;
    let before = rows(&host, &thread).await;
    let previous = host.load(&record).unwrap().unwrap();
    let config = serde_json::from_value(json!({
        "command":"lince-missing-test-agent", "args":[], "directory":root.path(), "environment":{"PATH":""}
    })).unwrap();
    let status = host
        .handle(Request::AgentCheck {
            record: record.clone(),
            config,
        })
        .await
        .unwrap();
    let check = &status.agent_info.unwrap()["connectionCheck"];
    assert_eq!(check["ready"], false);
    assert_eq!(check["agent"], "Could not start");
    assert!(check["detail"].as_str().unwrap().contains("Agent options"));
    assert_eq!(rows(&host, &thread).await.len(), before.len());
    assert!(provider.observed.lock().unwrap().is_empty());
    let current = host.load(&record).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(current).unwrap(),
        serde_json::to_value(previous).unwrap()
    );
}

#[tokio::test]
async fn cancelling_agent_login_ignores_stale_results_and_allows_retry() {
    let (host, _, _root, record, _) = fixture(false).await;
    host.agents
        .info
        .lock()
        .await
        .insert(record.clone(), json!({"connectionCheck":{"ready":true}}));
    let first = agents::login::start(&host.agents, &record).await.unwrap();
    assert!(host.agents.info(&record).await.unwrap()["connectionCheck"].is_null());
    host.handle(Request::AgentCancelLogin {
        record: record.clone(),
    })
    .await
    .unwrap();
    let second = agents::login::start(&host.agents, &record).await.unwrap();
    agents::login::finish(host.agents.info.clone(), record.clone(), first, Ok(())).await;
    assert_eq!(
        host.agents.info(&record).await.unwrap()["loginPending"],
        true
    );
    agents::login::finish(
        host.agents.info.clone(),
        record.clone(),
        second,
        Err("expired".into()),
    )
    .await;
    let info = host.agents.info(&record).await.unwrap();
    assert_eq!(info["loginPending"], false);
    assert!(
        info["loginResult"]
            .as_str()
            .unwrap()
            .contains("Sign-in failed")
    );
}

#[tokio::test]
async fn agent_settings_save_directory_and_accept_changes_while_running() {
    let (host, _, root, record, thread) = fixture(false).await;
    let mut config: fiote::acp::Config = serde_json::from_value(json!({
        "command":"uninstalled-test-agent", "args":[], "directory":root.path(),
        "options":{"model":"chosen-model","thinking":"high","speed":true}
    }))
    .unwrap();
    let status = host
        .handle(Request::AgentConfigure {
            record: record.clone(),
            config: config.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.agent.as_ref().unwrap().options, config.options);
    host.agents
        .info
        .lock()
        .await
        .insert(record.clone(), json!({"connectionCheck":{"ready":true}}));
    let new_directory = tempfile::tempdir().unwrap();
    config.directory = new_directory.path().into();
    let status = host
        .handle(Request::AgentConfigure {
            record: record.clone(),
            config: config.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        status.agent.unwrap().directory,
        new_directory.path().canonicalize().unwrap()
    );
    assert!(status.agent_info.unwrap()["connectionCheck"].is_null());
    let (stop, _) = watch::channel(false);
    host.running.lock().await.insert(
        (thread.clone(), record.clone()),
        Running {
            shutdown: Default::default(),
            record: record.clone(),
            stop,
        },
    );
    config.directory = root.path().into();
    let status = host
        .handle(Request::AgentConfigure {
            record: record.clone(),
            config: config.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        status.saved.as_deref(),
        Some("Saved. Applies from the next reply.")
    );
    for request in [
        Request::AgentOptions {
            record: record.clone(),
            config: config.clone(),
        },
        Request::AgentSetOption {
            record: record.clone(),
            option: "model".into(),
            value: "different".into(),
        },
    ] {
        let error = host.handle(request).await.unwrap_err();
        assert!(!error.contains("Stop"), "{error}");
    }
    host.running
        .lock()
        .await
        .remove(&(thread.clone(), record.clone()));
    let saved = host.load(&record).unwrap().unwrap().agent.unwrap();
    assert_eq!(saved.directory, root.path().canonicalize().unwrap());
    assert_eq!(saved.options["model"], "chosen-model");
    let mut invalid = saved.clone();
    invalid.directory = "relative".into();
    assert!(
        host.handle(Request::AgentConfigure {
            record: record.clone(),
            config: invalid
        })
        .await
        .is_err()
    );
    assert_eq!(host.load(&record).unwrap().unwrap().agent.unwrap(), saved);
}

#[tokio::test]
#[ignore = "Requires an installed, authenticated ACP agent and consumes a live model turn"]
async fn installed_agent_edits_code_and_record_and_resumes_thread() {
    let (host, _, root, record, thread) = fixture(false).await;
    let mut config: fiote::acp::Config = serde_json::from_str(
        &std::env::var("LINCE_ACP_TEST_CONFIG").expect("LINCE_ACP_TEST_CONFIG"),
    )
    .unwrap();
    config.directory = root.path().into();
    host.handle(Request::AgentConfigure {
        record: record.clone(),
        config,
    })
    .await
    .unwrap();
    host.send(&thread, &format!("This is an integration test in a temporary folder. Create hello.txt containing exactly ACP verified. Use the Lince MCP tools to read Record {record}, then collaboratively append the text ACP verified to its description. Do not edit any other files or records. Reply briefly confirming both operations.")).await.unwrap().unwrap();
    let deadline = std::time::Duration::from_secs(180);
    tokio::time::timeout(deadline, async {
        loop {
            let permissions = host.agents.activity(&record).await;
            for activity in permissions {
                if let Some(permission) = activity.permission {
                    let choice = permission
                        .options
                        .iter()
                        .find(|choice| {
                            choice.label.to_ascii_lowercase().contains("allow")
                                || choice.label.to_ascii_lowercase().contains("approve")
                        })
                        .unwrap();
                    host.agents
                        .answer(&record, &thread, &permission.id, Some(choice.id.clone()))
                        .await
                        .unwrap();
                }
            }
            if host.running.lock().await.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    let messages = rows(&host, &thread).await;
    assert!(
        messages
            .iter()
            .any(|message| message.body.contains("ACP verified")),
        "{messages:?}"
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.txt"))
            .unwrap_or_else(|error| panic!("{error}: {messages:?}"))
            .trim(),
        "ACP verified",
        "{messages:?}"
    );
    assert!(
        host.record(&record)
            .await
            .unwrap()
            .body
            .ends_with("ACP verified"),
        "{messages:?}"
    );
    host.stop_all().await;
    host.send(&thread, "Reply with the exact two words written in hello.txt during our previous turn. Do not change any files or records.").await.unwrap().unwrap();
    tokio::time::timeout(deadline, async {
        while !host.running.lock().await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    let messages = rows(&host, &thread).await;
    let last = messages.first().unwrap();
    assert!(last.body.contains("ACP verified"), "{messages:?}");
    assert!(!last.body.contains("Fiote stopped"), "{messages:?}");
    host.stop_all().await;
}

struct Script {
    tools: std::sync::Mutex<Vec<Vec<ToolDefinition>>>,
    observed: std::sync::Mutex<Vec<(String, Vec<Message>)>>,
    block: bool,
}

#[async_trait::async_trait]
impl Provider for Script {
    fn validate_content(&self, content: &[nucleus::message::MessagePart]) -> Result<(), String> {
        nucleus::message::validate(content)
    }
    async fn complete(
        &self,
        prompt: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        self.tools.lock().unwrap().push(tools.to_vec());
        self.observed
            .lock()
            .unwrap()
            .push((prompt.into(), messages.to_vec()));
        if self.block {
            std::future::pending::<()>().await;
        }
        match messages.last().unwrap() {
            Message::User(body) if body == "create a file" => Ok(Reply {
                usage: None,
                replay: Vec::new(),
                text: String::new(),
                calls: vec![ToolCall {
                    id: format!(
                        "call-{}",
                        messages
                            .iter()
                            .filter(|message| matches!(message, Message::Tool { .. }))
                            .count()
                            + 1
                    ),
                    name: "create_file".into(),
                    arguments: json!({"path":"hello.txt","content":"Hello from Fiote"}),
                    signatures: None,
                }],
            }),
            Message::Tool { result, .. } => {
                assert_eq!(result["ok"], true);
                Ok(Reply {
                    usage: None,
                    replay: Vec::new(),
                    text: "Created hello.txt".into(),
                    calls: vec![],
                })
            }
            _ => Ok(Reply {
                usage: None,
                replay: Vec::new(),
                text: "Hello!".into(),
                calls: vec![],
            }),
        }
    }
}

fn enable_lince_tools(host: &Host, record: &str) {
    skills::Library::configure(&host.directory, record, json!({"lince_tools":true})).unwrap();
}

async fn fixture(block: bool) -> (Arc<Host>, Arc<Script>, tempfile::TempDir, String, String) {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let root = tempfile::tempdir().unwrap();
    let script = Arc::new(Script {
        tools: Default::default(),
        observed: Default::default(),
        block,
    });
    let mut host = Host::open(engine.clone(), root.path().join("settings"))
        .await
        .unwrap();
    host.provider = Some(script.clone());
    let host = Arc::new(host);
    let record = engine
        .act(
            Action::CreateAgent {
                head: "Fiote".into(),
                operated_by: None,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    engine
        .act(
            Action::EditRecordText {
                target: record.clone(),
                head: None,
                body: Some("Be useful. This is my prompt.".into()),
            },
            None,
        )
        .await
        .unwrap();
    let thread = engine
        .act(
            Action::CreateThread {
                target: record.clone(),
                head: "First session".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.handle(Request::Configure {
        record: record.clone(),
        settings: Settings {
            enabled: true,
            provider: host
                .catalog
                .descriptors
                .iter()
                .find(|provider| provider.auth_methods[0].kind == fiote::adapters::AuthKind::ApiKey)
                .unwrap()
                .id
                .clone(),
            auth_method: String::new(),
            model: "test-model".into(),
            endpoint: String::new(),
            directory: root.path().into(),
            ..Default::default()
        },
        api_key: Some(Secret("secret-test-value".into())),
    })
    .await
    .unwrap();
    host.set_recipients(
        &thread,
        vec![fiote::config::Recipient {
            id: record.clone(),
            mode: RecipientMode::Always,
        }],
    )
    .await
    .unwrap();
    (host, script, root, record, thread)
}

#[tokio::test]
async fn the_live_digest_moves_with_changes_and_not_with_reads() {
    let (host, _script, _root, record, thread) = fixture(false).await;
    let rest = host.live_digest(&record).await;
    for request in [
        Request::Inspect {
            record: record.clone(),
        },
        Request::InspectDashboard {
            record: record.clone(),
        },
        Request::InspectThread {
            thread: thread.clone(),
        },
        Request::Directory,
    ] {
        host.handle(request).await.unwrap();
    }
    assert_eq!(
        host.live_digest(&record).await,
        rest,
        "a read changed the digest"
    );
    host.handle(Request::Behavior {
        record: record.clone(),
        prompt_parent: None,
        run_assigned: false,
    })
    .await
    .unwrap();
    let changed = host.live_digest(&record).await;
    assert_ne!(
        changed, rest,
        "a request that changes something leaves the digest"
    );
    let (stop, _) = watch::channel(false);
    host.running.lock().await.insert(
        (thread.clone(), record.clone()),
        Running {
            shutdown: Default::default(),
            record: record.clone(),
            stop,
        },
    );
    assert_ne!(
        host.live_digest(&record).await,
        changed,
        "a run leaves the digest"
    );
    host.running
        .lock()
        .await
        .remove(&(thread.clone(), record.clone()));
    assert_eq!(host.live_digest(&record).await, changed);
}

#[tokio::test]
async fn the_change_counter_marks_changes_and_not_reads() {
    let (host, _script, _root, record, thread) = fixture(false).await;
    let mut changes = host.changes();
    for request in [
        Request::Inspect {
            record: record.clone(),
        },
        Request::InspectDashboard {
            record: record.clone(),
        },
        Request::InspectThread {
            thread: thread.clone(),
        },
        Request::Directory,
    ] {
        host.handle(request).await.unwrap();
    }
    assert!(!changes.has_changed().unwrap(), "a read marked a change");
    host.handle(Request::Behavior {
        record: record.clone(),
        prompt_parent: None,
        run_assigned: false,
    })
    .await
    .unwrap();
    assert!(
        changes.has_changed().unwrap(),
        "a request that changes something marked none"
    );
    changes.borrow_and_update();
    host.wait_for(&thread, &record, vec!["message".into()])
        .await;
    assert!(
        changes.has_changed().unwrap(),
        "a message waiting marked none"
    );
    changes.borrow_and_update();
    host.stop_thread(&thread).await;
    assert!(changes.has_changed().unwrap(), "a stop marked none");
    let run = (thread.clone(), record.clone());
    let (stop, _) = watch::channel(false);
    host.running.lock().await.insert(
        run.clone(),
        Running {
            shutdown: Default::default(),
            record: record.clone(),
            stop: stop.clone(),
        },
    );
    changes.borrow_and_update();
    host.run_ended(&run, &stop, true).await;
    assert!(changes.has_changed().unwrap(), "a run ending marked none");
    assert!(host.running.lock().await.is_empty());
}

#[tokio::test]
async fn threads_made_outside_a_request_mark_a_change() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let root = tempfile::tempdir().unwrap();
    let host = Host::open(engine.clone(), root.path().join("settings"))
        .await
        .unwrap();
    let mut changes = host.changes();
    host.seed_hierarchy().await.unwrap();
    assert!(
        changes.has_changed().unwrap(),
        "the seeded thread marked none"
    );
    let development: String = serde_json::from_slice(
        &std::fs::read(root.path().join("settings/development-fiote.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(host.record_threads(&development).await.unwrap().len(), 1);
    changes.borrow_and_update();
    let thread = host.fiote_thread(&development, "Plans").await.unwrap();
    assert!(
        changes.has_changed().unwrap(),
        "a Fiote's new thread marked none"
    );
    changes.borrow_and_update();
    host.set_recipients(&thread, Vec::new()).await.unwrap();
    assert!(changes.has_changed().unwrap(), "new recipients marked none");
    changes.borrow_and_update();
    host.thread_choose(
        &thread,
        fiote::config::ThreadChoice {
            fiote: development.clone(),
            model: "another-model".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        changes.has_changed().unwrap(),
        "a thread's choice marked none"
    );
    changes.borrow_and_update();
    host.thread_mark(&thread, Some(true), false).await.unwrap();
    assert!(changes.has_changed().unwrap(), "a pin marked none");
}

async fn wait(host: &Host) {
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while !host.running.lock().await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn saved_node_agent_is_rejected_and_native_configuration_restores_conversation() {
    let (host, _, root, record, thread) = fixture(false).await;
    let native = host.load(&record).unwrap().unwrap();
    let mut legacy = native.clone();
    legacy.agent = Some(
        serde_json::from_value(json!({
            "command":"node","args":["missing-agent.js"],"directory":root.path()
        }))
        .unwrap(),
    );
    save(&host.path(&record).unwrap(), &legacy).unwrap();
    let error = host.send(&thread, "Hello").await.unwrap_err();
    assert!(error.contains("Node.js"), "{error}");
    assert!(!error.contains("MODULE_NOT_FOUND"));
    assert!(host.running.lock().await.is_empty());
    host.handle(Request::Configure {
        record,
        settings: native.settings,
        api_key: None,
    })
    .await
    .unwrap();
    host.send(&thread, "Hello").await.unwrap().unwrap();
    wait(&host).await;
    let history = host.history(&thread, &native.author).await.unwrap();
    assert!(history.iter().any(|message| matches!(
        message,
        Message::Assistant { .. } | Message::RichAssistant { .. }
    )));
}

#[tokio::test]
async fn laboratory_hello_is_persisted_without_changing_fiote_settings() {
    let (host, _, _root, record, _) = fixture(false).await;
    let original = host.load(&record).unwrap().unwrap();
    let options = laboratory::Options {
        record: Some(record.clone()),
        model: Some("test-override".into()),
        ..Default::default()
    };
    let laboratory::Preparation::Ready(prepared) = host.laboratory_prepare(&options).await.unwrap()
    else {
        panic!("Expected a configured native connection")
    };
    let thread = prepared.report.thread.as_deref().unwrap();
    assert_eq!(prepared.report.model, "test-override");
    assert_eq!(
        host.load(&record).unwrap().unwrap().settings.model,
        original.settings.model
    );
    host.laboratory_send(&prepared).await.unwrap();
    let (_cancel, receiver) = watch::channel(false);
    let report = host
        .laboratory_verify(prepared.report.clone(), receiver)
        .await;
    assert_eq!(report.outcome, "passed", "{report:?}");
    assert_eq!(report.reply, "Hello!");
    assert!(report.persisted);
    let data = host.laboratory_data(&record, thread).await.unwrap();
    let messages = data["threads"][0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["body"] == laboratory::HELLO)
            .count(),
        1
    );
    assert!(!report.tools_enabled);
    let context = host
        .inspect_context(thread, &record)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context["tools"], json!([]));
    let serialized = serde_json::to_string(&report).unwrap();
    assert!(!serialized.contains("secret-test-value"));
    assert!(!serialized.contains("test-password"));
    assert!(!serialized.contains("This is my prompt"));
}

#[tokio::test]
async fn laboratory_separate_target_reuses_credentials_and_missing_login_requests_setup() {
    let (host, _, _root, record, _) = fixture(false).await;
    let options = laboratory::Options {
        record: Some(record.clone()),
        separate: true,
        ..Default::default()
    };
    let laboratory::Preparation::Ready(prepared) = host.laboratory_prepare(&options).await.unwrap()
    else {
        panic!("Expected ready")
    };
    assert_ne!(prepared.report.record.as_deref(), Some(record.as_str()));
    let thread = prepared.report.thread.as_deref().unwrap();
    host.send(thread, laboratory::HELLO).await.unwrap().unwrap();
    let (_cancel, receiver) = watch::channel(false);
    assert_eq!(
        host.laboratory_verify(prepared.report, receiver)
            .await
            .outcome,
        "passed"
    );
    host.credentials
        .remove(&credentials::slot(
            &host.load(&record).unwrap().unwrap().settings,
        ))
        .await
        .unwrap();
    assert!(matches!(
        host.laboratory_prepare(&options).await.unwrap(),
        laboratory::Preparation::Setup { .. }
    ));
}

#[tokio::test]
async fn laboratory_profile_override_preserves_disabled_configuration_and_detects_deleted_thread() {
    let (host, _, _root, record, _) = fixture(false).await;
    let mut original = host.load(&record).unwrap().unwrap();
    host.save_native_profile(&record, &original.settings)
        .await
        .unwrap();
    let profile = host
        .profile_status(&record)
        .await
        .unwrap()
        .profiles
        .selected
        .unwrap();
    original.settings.enabled = false;
    save(&host.path(&record).unwrap(), &original).unwrap();
    let options = laboratory::Options {
        record: Some(record.clone()),
        profile: Some(profile),
        ..Default::default()
    };
    let laboratory::Preparation::Ready(prepared) = host.laboratory_prepare(&options).await.unwrap()
    else {
        panic!("Expected ready from the saved native profile");
    };
    assert!(!host.load(&record).unwrap().unwrap().settings.enabled);
    host.send(
        prepared.report.thread.as_deref().unwrap(),
        laboratory::HELLO,
    )
    .await
    .unwrap()
    .unwrap();
    let (_cancel, receiver) = watch::channel(false);
    assert_eq!(
        host.laboratory_verify(prepared.report.clone(), receiver)
            .await
            .outcome,
        "passed"
    );
    assert!(!host.load(&record).unwrap().unwrap().settings.enabled);
    host.engine
        .act(
            Action::DeleteRecord {
                target: prepared.report.thread.clone().unwrap(),
            },
            None,
        )
        .await
        .unwrap();
    let (_cancel, receiver) = watch::channel(false);
    assert!(host.laboratory_send(&prepared).await.is_err());
    let report = host.laboratory_verify(prepared.report, receiver).await;
    assert_eq!(report.outcome, "failed");
    assert_eq!(report.stage, "persistence");
    assert!(!report.persisted);
}

#[tokio::test]
async fn laboratory_timeout_and_cancel_do_not_pass_partial_replies() {
    for cancelled in [false, true] {
        let (host, _, _root, record, _) = fixture(true).await;
        let options = laboratory::Options {
            record: Some(record),
            ..Default::default()
        };
        let laboratory::Preparation::Ready(prepared) =
            host.laboratory_prepare(&options).await.unwrap()
        else {
            panic!("Expected ready")
        };
        host.send(
            prepared.report.thread.as_deref().unwrap(),
            laboratory::HELLO,
        )
        .await
        .unwrap();
        let (_cancel, receiver) = watch::channel(cancelled);
        let report = host
            .laboratory_verify_with_timeout(
                prepared.report,
                receiver,
                std::time::Duration::from_millis(30),
            )
            .await;
        assert_eq!(
            report.outcome,
            if cancelled { "cancelled" } else { "failed" }
        );
        assert!(!report.persisted);
        wait(&host).await;
    }
}

struct LaboratoryProvider {
    fail: bool,
}

#[async_trait::async_trait]
impl Provider for LaboratoryProvider {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        assert!(tools.is_empty(), "Laboratory exposed model tools");
        if self.fail {
            return Err("authentication rejected secret-test-value".into());
        }
        if let Some(Message::Tool { result, .. }) = messages.last() {
            assert_eq!(result["ok"], false);
            return Ok(Reply {
                text: "Hello after rejected tool".into(),
                ..Default::default()
            });
        }
        Ok(Reply {
            calls: vec![ToolCall {
                id: "forbidden-file".into(),
                name: "create_file".into(),
                arguments: json!({"path":"must-not-exist.txt","content":"changed"}),
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn laboratory_rejects_tool_calls_and_errors_cannot_count_as_replies() {
    for fail in [false, true] {
        let (mut host, _, root, record, _) = fixture(false).await;
        Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(LaboratoryProvider { fail }));
        let options = laboratory::Options {
            record: Some(record),
            ..Default::default()
        };
        let laboratory::Preparation::Ready(prepared) =
            host.laboratory_prepare(&options).await.unwrap()
        else {
            panic!("Expected ready")
        };
        host.send(
            prepared.report.thread.as_deref().unwrap(),
            laboratory::HELLO,
        )
        .await
        .unwrap();
        let (_cancel, receiver) = watch::channel(false);
        let report = host
            .laboratory_verify_with_timeout(
                prepared.report,
                receiver,
                std::time::Duration::from_secs(3),
            )
            .await;
        assert_eq!(
            report.outcome,
            if fail { "failed" } else { "passed" },
            "{report:?}"
        );
        assert!(!root.path().join("must-not-exist.txt").exists());
        assert!(
            !serde_json::to_string(&report)
                .unwrap()
                .contains("secret-test-value")
        );
    }
}

#[tokio::test]
async fn activations_coalesce_while_busy_and_keep_individual_causes() {
    let (host, _, _root, record, manual) = fixture(true).await;
    host.send(&manual, "Keep working until stopped")
        .await
        .unwrap()
        .unwrap();
    for (id, value) in [("one", "2"), ("two", "-3.5")] {
        host.handle(Request::Activate {
            record: record.clone(),
            value: value.into(),
            request_id: id.into(),
        })
        .await
        .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), host.activation_tick())
        .await
        .unwrap()
        .unwrap();
    assert!(
        host.engine
            .fiote_activations(&record)
            .await
            .unwrap()
            .iter()
            .all(|request| request.state == "queued")
    );
    host.handle(Request::Stop { thread: manual }).await.unwrap();
    wait(&host).await;
    host.activation_tick().await.unwrap();
    let requests = host.engine.fiote_activations(&record).await.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request.state == "running"));
    assert_eq!(requests[0].thread, requests[1].thread);
    let thread = requests[0].thread.as_ref().unwrap();
    let batch =
        store::records::get_extension(&host.engine.store.pool, thread, "lince.fiote-activation")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(batch["count"], 2);
    assert_eq!(batch["sample"][0]["value"], "2");
    assert_eq!(batch["sample"][1]["value"], "-3.5");
    host.handle(Request::Activate {
        record: record.clone(),
        value: "7".into(),
        request_id: "later".into(),
    })
    .await
    .unwrap();
    host.activation_tick().await.unwrap();
    assert_eq!(
        host.engine.fiote_activations(&record).await.unwrap()[0].state,
        "queued"
    );
    host.handle(Request::CancelActivations {
        record: record.clone(),
    })
    .await
    .unwrap();
    wait(&host).await;
    host.activation_tick().await.unwrap();
    assert!(
        host.engine
            .fiote_activations(&record)
            .await
            .unwrap()
            .iter()
            .all(|request| matches!(request.state.as_str(), "cancelled" | "interrupted"))
    );
}

#[cfg(unix)]
struct ActivationCommandProvider;

#[cfg(unix)]
#[async_trait::async_trait]
impl Provider for ActivationCommandProvider {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        assert!(!system.contains("Working directory"));
        assert!(
            messages.iter().any(
                |m| matches!(m,Message::User(body) if body.starts_with("Working directory\n"))
            )
        );
        assert!(tools.iter().any(|tool| tool.name == "run_command"));
        if let Some(Message::Tool { name, result, .. }) = messages.last() {
            assert_eq!(name, "run_command");
            assert_eq!(result["ok"], true);
            assert_eq!(result["result"]["exit_code"], 0);
            return Ok(Reply {
                text: "Created Hello.txt containing world.".into(),
                ..Default::default()
            });
        }
        assert!(
            matches!(messages.last(), Some(Message::User(body)) if body.contains("You were activated."))
        );
        Ok(Reply {
            calls: vec![ToolCall {
                id: "activation-shell".into(),
                name: "run_command".into(),
                arguments: json!({"command":"printf world > Hello.txt; test \"$(cat Hello.txt)\" = world"}),
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[cfg(unix)]
#[tokio::test]
async fn activation_runs_native_commands_in_its_working_directory_and_persists_the_reply() {
    let (mut host, _, root, record, _) = fixture(false).await;
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(ActivationCommandProvider));
    host.handle(Request::Activate {
        record: record.clone(),
        value: "1".into(),
        request_id: "coding-activation".into(),
    })
    .await
    .unwrap();
    host.activation_tick().await.unwrap();
    wait(&host).await;
    host.activation_tick().await.unwrap();
    let activations = host.engine.fiote_activations(&record).await.unwrap();
    assert_eq!(activations[0].state, "finished");
    assert_eq!(
        std::fs::read_to_string(root.path().join("Hello.txt")).unwrap(),
        "world"
    );
    assert!(
        rows(&host, activations[0].thread.as_deref().unwrap())
            .await
            .iter()
            .any(|row| row.body == "Created Hello.txt containing world.")
    );
    let thread = activations[0].thread.as_deref().unwrap();
    let messages = rows(&host, thread).await;
    let reply = messages
        .iter()
        .find(|row| row.body == "Created Hello.txt containing world.")
        .unwrap();
    let tool = messages
        .iter()
        .find(|row| row.body == "run_command")
        .unwrap();
    let receipt =
        store::records::get_extension(&host.engine.store.pool, &tool.uid, "lince.tool-call")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(receipt["status"], "completed");
    assert_eq!(receipt["turn"], reply.uid);
    assert_eq!(receipt["boundary"]["bytes"], 0);
    assert_eq!(
        receipt["boundary"]["digest"],
        nucleus::fact::sha256_hex(b"")
    );
    let transcript = rows(&host, receipt["thread"].as_str().unwrap()).await;
    assert!(transcript.iter().any(|row| row.body.contains("Hello.txt")));
    let history = host.saved_tool_history(thread, &reply.uid).await.unwrap();
    assert!(history.contains("run_command · completed"));
    assert!(receipt["preview"].as_str().unwrap().contains("Exit 0"));
    assert!(!host.history(thread, &record).await.unwrap().iter().any(|message| {
        matches!(message, Message::Assistant { text, calls } if text == "run_command" && calls.is_empty())
    }));
}

#[tokio::test]
async fn activation_restart_preserves_pending_and_interrupts_running_without_replaying() {
    let (host, script, _root, record, thread) = fixture(false).await;
    for request_id in ["pending", "was-running"] {
        host.handle(Request::Activate {
            record: record.clone(),
            value: "1".into(),
            request_id: request_id.into(),
        })
        .await
        .unwrap();
    }
    store::sqlx::query("UPDATE fiote_activation SET state = 'running', thread_uid = ? WHERE request_id = 'was-running'").bind(&thread).execute(&host.engine.store.pool).await.unwrap();
    let settings = host.load(&record).unwrap().unwrap().settings;
    host.credentials
        .remove(&credentials::slot(&settings))
        .await
        .unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap()
        .with_provider(script.clone());
    let requests = reopened.engine.fiote_activations(&record).await.unwrap();
    assert_eq!(
        requests
            .iter()
            .find(|request| request.request_id == "pending")
            .unwrap()
            .state,
        "queued"
    );
    assert_eq!(
        requests
            .iter()
            .find(|request| request.request_id == "was-running")
            .unwrap()
            .state,
        "interrupted"
    );
    assert!(reopened.running.lock().await.is_empty());
    reopened.activation_tick().await.unwrap();
    assert_eq!(
        reopened
            .engine
            .fiote_activations(&record)
            .await
            .unwrap()
            .iter()
            .find(|request| request.request_id == "pending")
            .unwrap()
            .state,
        "waiting"
    );
    assert!(reopened.running.lock().await.is_empty());
    assert!(script.observed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn activations_refuse_persisted_remote_actors_even_with_record_authority() {
    let (host, _, _root, record, _) = fixture(false).await;
    let person = host
        .engine
        .act(
            Action::CreateRecord {
                slug: Some("remote-automation-editor".into()),
                kind: nucleus::RecordKind::Person,
                head: "Remote editor".into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let role = store::auth::ensure_role(&host.engine.store.pool, "automation-editor")
        .await
        .unwrap();
    for operation in ["read", "update"] {
        let permission =
            store::auth::ensure_permission(&host.engine.store.pool, "record", operation)
                .await
                .unwrap();
        store::auth::grant(&host.engine.store.pool, role, permission)
            .await
            .unwrap();
    }
    host.engine
        .act(
            Action::AssignRoles {
                person: person.clone(),
                roles: vec!["automation-editor".into()],
                expected_revision: 0,
            },
            None,
        )
        .await
        .unwrap();
    host.handle(Request::Activate {
        record: record.clone(),
        value: "1".into(),
        request_id: "persisted-remote-activation".into(),
    })
    .await
    .unwrap();
    store::sqlx::query("UPDATE fiote_activation SET actor_uid = ? WHERE request_id = 'persisted-remote-activation'")
        .bind(&person)
        .execute(&host.engine.store.pool)
        .await
        .unwrap();
    host.activation_tick().await.unwrap();
    let requests = host.engine.fiote_activations(&record).await.unwrap();
    assert_eq!(requests[0].state, "refused");
    assert!(requests[0].detail.contains("local interface session"));
    assert!(requests[0].thread.is_none());
    assert!(host.running.lock().await.is_empty());
}

#[tokio::test]
async fn missing_credentials_delay_activations_and_context_inspection_links_reported_children() {
    let (host, _, _root, record, thread) = fixture(false).await;
    enable_lince_tools(&host, &record);
    host.credentials
        .remove(&credentials::slot(
            &host.load(&record).unwrap().unwrap().settings,
        ))
        .await
        .unwrap();
    host.handle(Request::Activate {
        record: record.clone(),
        value: "1".into(),
        request_id: "locked".into(),
    })
    .await
    .unwrap();
    host.activation_tick().await.unwrap();
    assert_eq!(
        host.engine.fiote_activations(&record).await.unwrap()[0].state,
        "waiting"
    );
    host.credentials
        .put(
            credentials::slot(&host.load(&record).unwrap().unwrap().settings),
            Secret("secret-test-value".into()),
        )
        .await
        .unwrap();
    host.send(&thread, "A general conversation")
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    let child = host
        .engine
        .act(
            Action::CreateThread {
                target: record.clone(),
                head: "Reported child".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.engine
        .act(
            Action::ReportFioteChild {
                parent: thread.clone(),
                thread: child.clone(),
                task: "Check one option".into(),
                state: "finished".into(),
            },
            None,
        )
        .await
        .unwrap();
    assert!(
        host.engine
            .act(
                Action::ReportFioteChild {
                    parent: child.clone(),
                    thread: thread.clone(),
                    task: "Cycle".into(),
                    state: "waiting".into()
                },
                None
            )
            .await
            .is_err()
    );
    let context = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    assert!(
        context["messages"]
            .to_string()
            .contains("A general conversation")
    );
    assert!(
        context["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool == "lince_action")
    );
    assert_eq!(context["children"][0]["thread"], child);
    assert_eq!(context["children"][0]["state"], "finished");
    assert!(!context.to_string().contains("secret-test-value"));
}

async fn rows(host: &Host, thread: &str) -> Vec<store::records::RecordRow> {
    let Some(predicate) = store::concepts::resolve(&host.engine.store.pool, "message-in")
        .await
        .unwrap()
    else {
        return Vec::new();
    };
    store::assertions::recent_messages(&host.engine.store.pool, &predicate, thread, 100)
        .await
        .unwrap()
}

async fn single_reply_to(host: &Host, input: &str) -> String {
    let pool = &host.engine.store.pool;
    let reply_to = store::concepts::resolve(pool, "reply-to")
        .await
        .unwrap()
        .expect("Missing reply relation");
    let replies = store::assertions::subjects_pointing_to(pool, &reply_to, input)
        .await
        .unwrap();
    assert_eq!(replies.len(), 1, "Expected one direct reply to the input");
    replies[0].body.to_string()
}

fn local(host: &Arc<Host>) -> Session {
    Session::local(host.engine.clone(), Arc::new(LaneHub::new()), "test").with_fiote(host.clone())
}

fn send(thread: &str, body: &str) -> ClientMessage {
    ClientMessage::Act {
        id: "send".into(),
        action: Action::CreateMessage {
            content: Vec::new(),
            thread: thread.into(),
            body: body.into(),
            author: None,
            state: MessageState::Finished,
            parent: None,
            references: vec![],
        },
    }
}

#[tokio::test]
async fn mentioning_a_fiote_replies_in_the_record_with_only_recent_context() {
    let (host, script, _root, agent, _) = fixture(false).await;
    let record = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Discussion".into(),
                body: "A shared discussion".into(),
                quantity: 1.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let thread = host
        .engine
        .act(
            Action::CreateThread {
                target: record.clone(),
                head: String::new(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    for index in 0..20 {
        let response = local(&host)
            .handle(send(&thread, &format!("Earlier message {index}")))
            .await;
        assert!(matches!(response[0], ServerMessage::ActionOk { .. }));
    }
    assert!(script.observed.lock().unwrap().is_empty());
    let response = local(&host).handle(send(&thread, "@\"Fiote\" hello")).await;
    assert!(
        matches!(response[0], ServerMessage::ActionOk { .. }),
        "{response:?}"
    );
    wait(&host).await;
    {
        let observed = script.observed.lock().unwrap();
        let (system, messages) = &observed[0];
        let start = messages.len() - 21;
        assert!(matches!(&messages[start], Message::User(body) if body == "Earlier message 0"));
        assert!(
            matches!(&messages[0], Message::User(body) if body.starts_with("Skill using-skills\n"))
        );
        assert!(!system.contains(&record));
        assert!(system.contains("Be useful. This is my prompt."));
    }
    assert_eq!(rows(&host, &thread).await[0].body, "Hello!");
    let projection = local(&host).handle(ClientMessage::Subscribe {
        id: "discussion".into(),
        protein: serde_json::from_value(json!({"source":"record","where":[{"uid_eq":record}],"fields":["uid","threads"],"include":{"threads":{"messages_limit":50}}})).unwrap(),
    }).await;
    assert!(
        projection.iter().any(|event| {
            let ServerMessage::Snapshot { rows, .. } = event else {
                return false;
            };
            rows.iter()
                .flat_map(|row| row["threads"].as_array().into_iter().flatten())
                .flat_map(|thread| thread["messages"].as_array().into_iter().flatten())
                .any(|message| message["author"] == agent && message["author_name"] == "Fiote")
        }),
        "{projection:?}"
    );
    assert_eq!(host.thread_fiote_of(&thread).await.unwrap(), None);
    let status = host
        .handle(Request::OpenTools {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.record, agent);
    host.handle(Request::CloseTools {
        record: record.clone(),
        thread: thread.clone(),
    })
    .await
    .unwrap();
    local(&host)
        .handle(send(&thread, "A note to the other people"))
        .await;
    wait(&host).await;
    assert_eq!(script.observed.lock().unwrap().len(), 1);
    local(&host)
        .handle(send(
            &thread,
            &format!("[@old-slug](record:{agent}) hello again"),
        ))
        .await;
    wait(&host).await;
    assert_eq!(script.observed.lock().unwrap().len(), 2);
    assert_eq!(host.record_threads(&record).await.unwrap().len(), 1);
}

#[tokio::test]
async fn mentioned_agents_use_native_tools_and_cannot_be_triggered_remotely() {
    let (mut host, _, _root, agent, _) = fixture(false).await;
    enable_lince_tools(&host, &agent);
    let target = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Task".into(),
                body: "Original task".into(),
                quantity: 1.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let thread = host
        .engine
        .act(
            Action::CreateThread {
                target: target.clone(),
                head: String::new(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(NativeScript {
        target: target.clone(),
    }));
    let response = local(&host)
        .handle(send(&thread, &format!("@{agent} update this task")))
        .await;
    assert!(
        matches!(response[0], ServerMessage::ActionOk { .. }),
        "{response:?}"
    );
    wait(&host).await;
    let record = host.record(&target).await.unwrap();
    assert_eq!(record.body, "Updated by Fiote");
    assert_eq!(record.quantity.to_string(), "-3");
    assert!(
        rows(&host, &thread)
            .await
            .iter()
            .any(|row| row.body == "Updated the task description and quantity.")
    );
    let mut remote = Session::new(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        "remote-mention",
        None,
    )
    .with_fiote(host.clone());
    remote
        .handle(send(&thread, &format!("@{agent} update this task again")))
        .await;
    assert!(host.running.lock().await.is_empty());
}

#[tokio::test]
async fn mentioning_another_fiote_keeps_every_participants_instructions_and_session() {
    let (host, script, _root, agent, thread) = fixture(false).await;
    let other = host
        .handle(Request::Create {
            initial_role: None,
            instructions: String::new(),
            head: "Reviewer".into(),
        })
        .await
        .unwrap()
        .record;
    let response = local(&host).handle(send(&thread, "@Reviewer hello")).await;
    assert!(
        matches!(&response[0], ServerMessage::Error { message, .. } if message.contains("Configure"))
    );
    assert!(rows(&host, &thread).await.is_empty());
    host.engine
        .act(
            Action::EditRecordText {
                target: other.clone(),
                head: None,
                body: Some("Review carefully.".into()),
            },
            None,
        )
        .await
        .unwrap();
    let mut config = host.load(&agent).unwrap().unwrap();
    config.author = other.clone();
    save(&host.path(&other).unwrap(), &config).unwrap();
    host.send(&thread, "hello").await.unwrap();
    wait(&host).await;
    let saved_session = host.run_path("agent-session", &thread, &agent);
    save(&saved_session, &json!({"session":"older-agent-session"})).unwrap();
    host.send(&thread, "hello again").await.unwrap();
    wait(&host).await;
    assert!(saved_session.exists());
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: Vec::new(),
    })
    .await
    .unwrap();
    host.send(&thread, "@Reviewer hello").await.unwrap();
    wait(&host).await;
    assert!(saved_session.exists());
    assert_eq!(
        host.instruction_snapshot(&thread, &other).unwrap().unwrap()["fiote"],
        other
    );
    assert_eq!(
        host.instruction_snapshot(&thread, &agent).unwrap().unwrap()["fiote"],
        agent
    );
    {
        let observed = script.observed.lock().unwrap();
        let (prompt, _) = observed.last().unwrap();
        assert!(prompt.contains("Review carefully."));
        assert!(!prompt.contains("Be useful. This is my prompt."));
    }
    let count = rows(&host, &thread).await.len();
    host.send(&thread, &format!("@{agent} @Reviewer hello"))
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    assert_eq!(rows(&host, &thread).await.len(), count + 3);
    host.send(&thread, &format!("@{agent} hello original Fiote"))
        .await
        .unwrap();
    wait(&host).await;
    {
        let observed = script.observed.lock().unwrap();
        let (prompt, _) = observed.last().unwrap();
        assert!(prompt.contains("Be useful. This is my prompt."));
    }
}

struct NativeScript {
    target: String,
}

struct FactConversation {
    target: String,
}

#[async_trait::async_trait]
impl Provider for FactConversation {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        let (name, arguments) = match messages.last().unwrap() {
            Message::User(body) if body == "Record 42 reais for lunch" => {
                ("lince_read_record", json!({"record_uid":self.target}))
            }
            Message::Tool { name, result, .. } if name == "lince_read_record" => {
                assert_eq!(result["ok"], true, "{result}");
                (
                    "lince_action",
                    json!({"request_id":"lunch-42","read_ids":[result["result"]["read_id"]],"action":{"action":"capture-entry","target":self.target,"amount":"42","concept":null,"note":"From this conversation: Record 42 reais for lunch","at":null,"request_id":"lunch-42"}}),
                )
            }
            Message::Tool { result, .. } => {
                assert_eq!(result["ok"], true, "{result}");
                return Ok(Reply {
                    usage: None,
                    replay: Vec::new(),
                    text: "Recorded the lunch expense through the normal Action.".into(),
                    calls: vec![],
                });
            }
            _ => {
                return Ok(Reply {
                    usage: None,
                    replay: Vec::new(),
                    text: "We can discuss other things without recording a Fact.".into(),
                    calls: vec![],
                });
            }
        };
        Ok(Reply {
            usage: None,
            replay: Vec::new(),
            text: String::new(),
            calls: vec![ToolCall {
                id: format!("fact-call-{}", messages.len()),
                name: name.into(),
                arguments,
                signatures: None,
            }],
        })
    }
}

#[tokio::test]
async fn ordinary_conversation_can_record_a_fact_then_discuss_without_recording() {
    let (mut host, _, _root, record, thread) = fixture(false).await;
    enable_lince_tools(&host, &record);
    let target = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Lunch expenses in reais".into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(FactConversation {
        target: target.clone(),
    }));
    host.send(&thread, "Record 42 reais for lunch")
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    assert_eq!(
        host.record(&target).await.unwrap().quantity.to_string(),
        "42"
    );
    let supplied = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    assert!(
        supplied["scope"]
            .as_str()
            .unwrap()
            .contains("Latest model request")
    );
    assert!(supplied["messages"].to_string().contains("lunch-42"));
    assert!(supplied["source_message"].as_str().is_some());
    let count: i64 = store::sqlx::query_scalar("SELECT count(*) FROM fact WHERE record_uid = ?")
        .bind(&target)
        .fetch_one(&host.engine.store.pool)
        .await
        .unwrap();
    host.send(&thread, "Record 42 reais for lunch")
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    assert_eq!(
        store::sqlx::query_scalar::<_, i64>("SELECT count(*) FROM fact WHERE record_uid = ?")
            .bind(&target)
            .fetch_one(&host.engine.store.pool)
            .await
            .unwrap(),
        count
    );
    host.send(&thread, "Let's talk about tomorrow")
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    assert_eq!(
        host.record(&target).await.unwrap().quantity.to_string(),
        "42"
    );
    assert_eq!(
        store::sqlx::query_scalar::<_, i64>("SELECT count(*) FROM fact WHERE record_uid = ?")
            .bind(&target)
            .fetch_one(&host.engine.store.pool)
            .await
            .unwrap(),
        count
    );
    let payload: String = store::sqlx::query_scalar("SELECT payload FROM fact WHERE record_uid = ? AND cause_kind = 'fiote' ORDER BY rowid DESC LIMIT 1").bind(&target).fetch_one(&host.engine.store.pool).await.unwrap();
    let evidence = serde_json::from_str::<serde_json::Value>(&payload).unwrap();
    assert_eq!(evidence["fiote"]["thread"], thread);
    let original = host
        .record(evidence["fiote"]["message"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(original.body, "Record 42 reais for lunch");
}

struct LargeReply {
    text: String,
    interrupt: bool,
}

#[async_trait::async_trait]
impl Provider for LargeReply {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        unreachable!()
    }

    async fn stream(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
        output: &dyn fiote::provider::TextOutput,
    ) -> Result<Reply, String> {
        output.update(&self.text).await?;
        if self.interrupt {
            return Err("fixture interrupted".into());
        }
        Ok(Reply {
            text: self.text.clone(),
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn streamed_replies_preserve_large_escaped_text_on_completion_and_interruption() {
    let text = "語🪴\\\"\n".repeat(30_000);
    for interrupt in [false, true] {
        let (mut host, _, _root, _, thread) = fixture(false).await;
        Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(LargeReply {
            text: text.clone(),
            interrupt,
        }));
        host.send(&thread, "long response").await.unwrap().unwrap();
        wait(&host).await;
        let reply = rows(&host, &thread)
            .await
            .into_iter()
            .find(|row| row.body != "long response")
            .unwrap();
        assert!(
            reply.body.starts_with(&text),
            "Retained {} of {} bytes",
            reply.body.len(),
            text.len()
        );
        assert_eq!(
            &reply.body[text.len()..],
            if interrupt {
                "\n\nFiote stopped: fixture interrupted"
            } else {
                ""
            }
        );
        let metadata =
            store::records::get_extension(&host.engine.store.pool, &reply.uid, "lince.message")
                .await
                .unwrap()
                .unwrap();
        assert_eq!(
            metadata["state"],
            if interrupt { "interrupted" } else { "finished" }
        );
        let journal = history::load(&history::path(&host.directory, &reply.uid))
            .unwrap()
            .unwrap();
        assert!(journal.body.as_deref() == Some(reply.body.as_str()));
    }
}

#[tokio::test]
async fn model_message_tools_keep_their_limits_and_cannot_grant_themselves_a_host_stream() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let context = transport::native::Context {
        agent: record.clone(),
        record,
        thread,
    };
    let native = Session::local(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        "public-tools",
    )
    .into_native_tools(context.clone());
    let mut exposed = Registry::default();
    native.register(&mut exposed);
    for (text, limit) in [
        ("x".repeat(65_537), "64 KiB"),
        ("\\\"".repeat(40_000), "128 KiB"),
    ] {
        let result = exposed
            .run(
                "lince_message",
                json!({"operation":"start","request_id":nucleus::new_uid("test"),"text":text}),
            )
            .await;
        assert_eq!(result["ok"], false);
        assert!(
            result["error"].as_str().unwrap().contains(limit),
            "{result}"
        );
    }
    let opened = exposed
        .run(
            "lince_message",
            json!({"operation":"start","request_id":"valid-message","text":"Hi"}),
        )
        .await;
    let uid = opened["result"]["message_uid"].as_str().unwrap();
    assert!(
        native
            .write_reply(uid, "Attempt", MessageState::Finished)
            .await
            .is_err()
    );
    let remote = Session::new(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        "remote-tools",
        None,
    )
    .into_native_tools(context);
    assert!(
        remote
            .write_reply(uid, "Attempt", MessageState::Finished)
            .await
            .unwrap_err()
            .contains("local host")
    );
    native.close().await;
    assert_eq!(host.record(uid).await.unwrap().body, "Hi");
}

struct StreamingScript {
    ready: tokio::sync::Notify,
    begin: tokio::sync::Notify,
    started: tokio::sync::Notify,
    proceed: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl Provider for StreamingScript {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        Err("Expected streaming.".into())
    }

    async fn stream(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
        output: &dyn fiote::provider::TextOutput,
    ) -> Result<Reply, String> {
        self.ready.notify_one();
        self.begin.notified().await;
        output.update("Hello").await?;
        self.started.notify_one();
        self.proceed.notified().await;
        output.update("Hello from Fiote").await?;
        Ok(Reply {
            usage: None,
            replay: Vec::new(),
            text: "Hello from Fiote".into(),
            calls: vec![],
        })
    }
}

#[tokio::test]
async fn streamed_replies_remain_editable_before_completion_and_when_stopped() {
    for stop in [false, true] {
        let (mut host, _, _root, _, thread) = fixture(false).await;
        let script = Arc::new(StreamingScript {
            ready: Default::default(),
            begin: Default::default(),
            started: Default::default(),
            proceed: Default::default(),
        });
        Arc::get_mut(&mut host).unwrap().provider = Some(script.clone());
        let result = local(&host).handle(send(&thread, "hello")).await;
        assert!(matches!(result[0], ServerMessage::ActionOk { .. }));
        tokio::time::timeout(std::time::Duration::from_secs(15), script.ready.notified())
            .await
            .unwrap();
        let reply = rows(&host, &thread)
            .await
            .into_iter()
            .find(|row| row.body.is_empty())
            .unwrap();
        host.engine
            .act(
                Action::EditRecordText {
                    target: reply.uid.clone(),
                    head: None,
                    body: Some("Early note: ".into()),
                },
                None,
            )
            .await
            .unwrap();
        let mut committed = host.engine.subscribe();
        script.begin.notify_one();
        tokio::time::timeout(
            std::time::Duration::from_secs(15),
            script.started.notified(),
        )
        .await
        .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            while committed.recv().await.unwrap().record_uid != reply.uid {}
        })
        .await
        .unwrap();
        let reply = host.record(&reply.uid).await.unwrap();
        assert!(reply.body.contains("Hello"), "{}", reply.body);
        assert!(reply.body.contains("Early note: "));
        host.engine
            .act(
                Action::EditRecordText {
                    target: reply.uid.clone(),
                    head: None,
                    body: Some(format!("My note: {}", reply.body)),
                },
                None,
            )
            .await
            .unwrap();
        if stop {
            host.handle(Request::Stop {
                thread: thread.clone(),
            })
            .await
            .unwrap();
        } else {
            script.proceed.notify_one();
        }
        wait(&host).await;
        let reply = host.record(&reply.uid).await.unwrap();
        assert!(reply.body.contains("My note: "), "{}", reply.body);
        assert!(reply.body.contains("Early note: "), "{}", reply.body);
        assert!(
            reply
                .body
                .contains(if stop { "Hello" } else { "Hello from Fiote" }),
            "{}",
            reply.body
        );
        let metadata =
            store::records::get_extension(&host.engine.store.pool, &reply.uid, "lince.message")
                .await
                .unwrap()
                .unwrap();
        assert_eq!(
            metadata["state"],
            if stop { "interrupted" } else { "finished" }
        );
    }
}

#[async_trait::async_trait]
impl Provider for NativeScript {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        definitions: &[ToolDefinition],
    ) -> Result<Reply, String> {
        assert!(definitions.iter().any(|tool| tool.name == "lince_query"));
        let (name, arguments) = match messages.last().unwrap() {
            Message::User(_) => ("lince_read_record", json!({"record_uid":self.target})),
            Message::Tool { name, result, .. } if name == "lince_read_record" => {
                assert_eq!(result["ok"], true, "{result}");
                if messages.iter().any(|message| matches!(message, Message::Tool { name, .. } if name == "lince_edit_text")) {
                    ("lince_action", json!({"request_id":"quantity","read_ids":[result["result"]["read_id"]],"action":{
                        "action":"set-quantity-exact","target":self.target,"amount":"-3"
                    }}))
                } else {
                    ("lince_edit_text", json!({"request_id":"description","read_id":result["result"]["read_id"],"edits":[{
                        "field":"body","before":"Original task","after":"Updated by Fiote"
                    }]}))
                }
            }
            Message::Tool { name, result, .. } if name == "lince_edit_text" => {
                assert_eq!(result["ok"], true, "{result}");
                ("lince_read_record", json!({"record_uid":self.target}))
            }
            Message::Tool { result, .. } => {
                assert_eq!(result["ok"], true, "{result}");
                return Ok(Reply {
                    usage: None,
                    replay: Vec::new(),
                    text: "Updated the task description and quantity.".into(),
                    calls: vec![],
                });
            }
            _ => panic!("Unexpected provider input"),
        };
        Ok(Reply {
            usage: None,
            replay: Vec::new(),
            text: String::new(),
            calls: vec![ToolCall {
                id: format!("call-{}", messages.len()),
                name: name.into(),
                arguments,
                signatures: None,
            }],
        })
    }
}

#[tokio::test]
async fn a_thread_turn_uses_native_tools_and_saves_its_result_as_a_message() {
    let (mut host, _, _root, record, thread) = fixture(false).await;
    enable_lince_tools(&host, &record);
    let target = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Task".into(),
                body: "Original task".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(NativeScript {
        target: target.clone(),
    }));
    let result = local(&host).handle(send(&thread, "Update the task")).await;
    let ServerMessage::ActionOk {
        created: Some(input),
        ..
    } = &result[0]
    else {
        panic!("Missing input message");
    };
    wait(&host).await;
    let record = host.record(&target).await.unwrap();
    assert_eq!(record.body, "Updated by Fiote");
    assert_eq!(record.quantity.to_string(), "-3");
    assert_eq!(
        single_reply_to(&host, input).await,
        "Updated the task description and quantity."
    );
}

#[tokio::test]
async fn enabling_an_empty_prompt_record_inherits_the_editable_default() {
    let (host, _, _root, _, _) = fixture(false).await;
    let record = host
        .engine
        .act(
            Action::CreateAgent {
                head: "Another Fiote".into(),
                operated_by: None,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.handle(Request::Configure {
        record: record.clone(),
        settings: Settings {
            enabled: true,
            model: "test".into(),
            provider: host
                .catalog
                .descriptors
                .iter()
                .find(|provider| provider.auth_methods[0].kind == fiote::adapters::AuthKind::ApiKey)
                .unwrap()
                .id
                .clone(),
            ..Default::default()
        },
        api_key: None,
    })
    .await
    .unwrap();
    assert!(host.record(&record).await.unwrap().body.is_empty());
    assert_eq!(
        host.prompt_sources(&record).await.unwrap()[0].body,
        fiote::prompt::DEFAULT
    );
}

#[tokio::test]
async fn local_thread_runs_tools_and_persists_attributed_replies_with_session_isolation() {
    let (host, script, root, record, thread) = fixture(false).await;
    let response = local(&host).handle(send(&thread, "create a file")).await;
    assert!(
        matches!(&response[0], ServerMessage::ActionOk { .. }),
        "{response:?}"
    );
    wait(&host).await;
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.txt")).unwrap(),
        "Hello from Fiote"
    );
    let (tools, messages): (Vec<_>, Vec<_>) = rows(&host, &thread)
        .await
        .into_iter()
        .partition(|row| row.body == "create_file");
    assert_eq!(tools.len(), 1);
    let receipt =
        store::records::get_extension(&host.engine.store.pool, &tools[0].uid, "lince.tool-call")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(receipt["id"], "call-1");
    assert_eq!(receipt["status"], "completed");
    let transcript = receipt["thread"].as_str().unwrap();
    assert_ne!(transcript, thread.as_str());
    assert!(
        rows(&host, transcript)
            .await
            .iter()
            .any(|row| row.body.contains("hello.txt"))
    );
    assert_eq!(messages.len(), 2);
    assert!(messages.iter().any(|row| row.body == "create a file"));
    let reply = messages
        .iter()
        .find(|row| row.body == "Created hello.txt")
        .unwrap();
    let metadata =
        store::records::get_extension(&host.engine.store.pool, &reply.uid, "lince.message")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(metadata["author"], record);
    assert_eq!(metadata["state"], "finished");
    assert!(
        script.observed.lock().unwrap()[0]
            .0
            .contains("Be useful. This is my prompt.")
    );
    assert!(!script.observed.lock().unwrap()[0].0.contains(&thread));
    host.engine
        .act(
            Action::EditRecordText {
                target: record.clone(),
                head: None,
                body: Some("New prompt".into()),
            },
            None,
        )
        .await
        .unwrap();
    let second = host.fiote_thread(&record, "Second session").await.unwrap();
    local(&host).handle(send(&second, "hello")).await;
    wait(&host).await;
    {
        let observed = script.observed.lock().unwrap();
        let (prompt, messages) = observed.last().unwrap();
        assert_eq!(prompt, &format!("{}\n\nNew prompt", fiote::prompt::DEFAULT));
        assert_eq!(
            messages
                .iter()
                .filter(|m| matches!(m,Message::User(text) if text=="hello"))
                .count(),
            1
        );
        assert!(!messages.iter().any(|m| matches!(m, Message::Tool { .. })));
    }
    let reopened = Arc::new(
        Host::open(host.engine.clone(), host.directory.clone())
            .await
            .unwrap(),
    );
    let status = reopened
        .handle(Request::Inspect {
            record: record.clone(),
        })
        .await
        .unwrap();
    assert!(status.settings.enabled && status.has_key);
    assert!(
        !serde_json::to_string(&status)
            .unwrap()
            .contains("secret-test-value")
    );
    assert_eq!(reopened.history(&thread, &record).await.unwrap().len(), 4);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(host.path(&record).unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[tokio::test]
async fn shutdown_is_distinct_from_stopping_a_reply_by_hand() {
    let (host, _, _root, _, thread) = fixture(true).await;
    let mut session = local(&host);
    session.handle(send(&thread, "hello")).await;
    host.stop_all().await;
    let messages = rows(&host, &thread).await;
    assert!(
        messages
            .iter()
            .any(|row| row.body.contains("interrupted when the Cell stopped"))
    );
    assert!(
        !messages
            .iter()
            .any(|row| row.body.contains("Stopped by you"))
    );
}

#[tokio::test]
async fn stop_marks_reply_interrupted_and_clears_the_message_that_waited() {
    let (host, _, _root, record, thread) = fixture(true).await;
    let mut session = local(&host);
    session.handle(send(&thread, "hello")).await;
    let response = session.handle(send(&thread, "second message")).await;
    assert!(
        matches!(&response[0], ServerMessage::ActionOk { .. }),
        "the busy send was refused"
    );
    assert_eq!(rows(&host, &thread).await.len(), 3);
    assert_eq!(host.waiting.lock().await.len(), 1);
    let mut settings = host.load(&record).unwrap().unwrap().settings;
    settings.model = "saved-during-the-reply".into();
    let status = host
        .handle(Request::Configure {
            record,
            settings,
            api_key: None,
        })
        .await
        .unwrap();
    assert_eq!(
        status.saved.as_deref(),
        Some("Saved. Applies from the next reply.")
    );
    assert_eq!(status.running, vec![thread.clone()]);
    host.handle(Request::Stop {
        thread: thread.clone(),
    })
    .await
    .unwrap();
    wait(&host).await;
    assert!(host.waiting.lock().await.is_empty());
    let messages = rows(&host, &thread).await;
    assert_eq!(messages.len(), 3);
    let interrupted = messages
        .iter()
        .find(|row| row.body.contains("Stopped by you"))
        .unwrap();
    let metadata =
        store::records::get_extension(&host.engine.store.pool, &interrupted.uid, "lince.message")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(metadata["state"], "interrupted");
}

#[tokio::test]
async fn remote_sessions_cannot_configure_or_trigger_local_fiote() {
    let (host, script, _root, record, thread) = fixture(false).await;
    let mut session = Session::new(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        "remote",
        None,
    )
    .with_fiote(host.clone());
    let response = session
        .handle(ClientMessage::Fiote {
            id: "inspect".into(),
            request: Request::Inspect {
                record: record.clone(),
            },
        })
        .await;
    assert!(matches!(&response[0], ServerMessage::Error { .. }));
    let response = session
        .handle(ClientMessage::Fiote {
            id: "tools".into(),
            request: Request::OpenTools {
                record,
                thread: thread.clone(),
            },
        })
        .await;
    assert!(matches!(&response[0], ServerMessage::Error { .. }));
    session.handle(send(&thread, "hello")).await;
    assert!(script.observed.lock().unwrap().is_empty());
    assert_eq!(rows(&host, &thread).await.len(), 1);
}

#[tokio::test]
async fn canvas_requests_can_be_enabled_without_record_and_action_tools() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let _desktop = host.engine.attach_workspace();
    let native = Session::local(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        nucleus::new_uid("agent-tools"),
    )
    .into_native_tools(transport::native::Context {
        agent: record.clone(),
        record: record.clone(),
        thread,
    });
    let enabled = |scope| {
        let (tools, _, _) = host.thread_tools(&native, None, scope).unwrap();
        tools
            .definitions()
            .into_iter()
            .map(|d| d.name)
            .filter(|name| name.starts_with("lince_"))
            .collect::<Vec<_>>()
    };
    assert!(enabled(Some("Test")).is_empty());
    skills::Library::configure(
        &host.directory,
        &record,
        json!({"workspace":true,"lince_tools":true}),
    )
    .unwrap();
    let all = enabled(Some("Test"));
    for tool in ["lince_workspace", "lince_query", "lince_action"] {
        assert!(all.iter().any(|name| name == tool));
    }
    skills::Library::configure(
        &host.directory,
        &record,
        json!({"workspace":false,"lince_tools":false}),
    )
    .unwrap();
    assert!(enabled(Some("Test")).is_empty());
    skills::Library::configure(&host.directory, &record, json!({"workspace":true})).unwrap();
    assert_eq!(enabled(Some("Test")), vec!["lince_workspace"]);
    assert!(enabled(None).is_empty());
    skills::Library::configure(
        &host.directory,
        &record,
        json!({"workspace":true,"disabled_tools":["lince_workspace"]}),
    )
    .unwrap();
    assert!(enabled(Some("Test")).is_empty());
}

#[tokio::test]
async fn thread_mcp_shares_enabled_tools_and_loses_access_when_the_project_changes() {
    use fiote::config::{Project, ProjectGoal};
    let (host, _, root, record, thread) = fixture(false).await;
    let mut desktop = host.engine.attach_workspace();
    skills::Library::configure(
        &host.directory,
        &record,
        json!({
            "lince_tools":true, "workspace":true, "disabled_tools":["lince_geist","write_file"]
        }),
    )
    .unwrap();
    let native = Session::local(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        nucleus::new_uid("agent-tools"),
    )
    .into_native_tools(transport::native::Context {
        agent: record.clone(),
        record: record.clone(),
        thread: thread.clone(),
    })
    .with_fiote_service(host.clone())
    .for_mcp_thread();
    let mut project = Project {
        directory: root.path().to_owned(),
        access: "edit".into(),
        policy: Default::default(),
    };
    let (tools, _, _) = host
        .thread_tools(&native, Some(&project), Some("Test via MCP"))
        .unwrap();
    let definitions = tools.definitions();
    let enabled = |name: &str| definitions.iter().any(|tool| tool.name == name);
    for name in [
        "lince_workspace",
        "fiote_skills",
        "lince_query",
        "lince_fiotes",
        "lince_delegate",
        "lince_handoffs",
        "read_file",
        "create_file",
    ] {
        assert!(enabled(name), "{name}");
    }
    for name in ["lince_geist", "write_file", "run_command"] {
        assert!(!enabled(name), "{name}");
    }
    let inspect = tools.run("lince_workspace", json!({"op":"inspect"}));
    tokio::pin!(inspect);
    let call = tokio::select! {
        call = desktop.recv() => call.unwrap(),
        early = &mut inspect => panic!("No desktop request: {early}"),
    };
    assert_eq!(call.thread, thread);
    assert_ne!(call.record, record);
    host.engine.revoke_canvas_requests(&record, &thread);
    assert!(call.live.load(std::sync::atomic::Ordering::Acquire));
    call.reply
        .send(Ok(json!({"revision":"checked","pieces":[]})))
        .unwrap();
    assert_eq!(inspect.await["ok"], true);
    let delegate = definitions
        .iter()
        .find(|tool| tool.name == "lince_delegate")
        .unwrap();
    assert!(delegate.schema["properties"]["source_message"].is_object());
    let missing = tools
        .run("lince_delegate", json!({"request_id":"a","target":record}))
        .await;
    assert!(
        missing["error"]
            .as_str()
            .unwrap()
            .contains("source_message")
    );
    project.policy.goal = ProjectGoal::Investigate;
    let (limited, _, _) = host
        .thread_tools(&native, Some(&project), Some("Test via MCP"))
        .unwrap();
    let limited = limited.definitions();
    assert!(limited.iter().any(|tool| tool.name == "read_file"));
    assert!(
        !limited
            .iter()
            .any(|tool| tool.name == "create_file" || tool.name.starts_with("lince_"))
    );
    host.open_tools(&record, &thread).await.unwrap();
    assert_eq!(host.tool_connections(&record).await.len(), 1);
    host.handle(Request::ThreadProject {
        record: record.clone(),
        thread,
        directory: root.path().into(),
        access: "read".into(),
        policy: None,
    })
    .await
    .unwrap();
    assert!(host.tool_connections(&record).await.is_empty());
}

#[tokio::test]
async fn agent_tools_open_without_a_model_provider_and_lock_revokes_them() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let directory = tempfile::tempdir().unwrap();
    let host = Host::open(engine.clone(), directory.path().join("settings"))
        .await
        .unwrap();
    let record = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Fiote".into(),
                body: "My prompt".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let thread = engine
        .act(
            Action::CreateThread {
                target: record.clone(),
                head: "Thread 1".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let status = host
        .handle(Request::OpenTools {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert!(!status.settings.enabled);
    assert!(!status.requires_credential);
    assert_eq!(status.tool_connections.len(), 1);
    let first = status.tool_connections[0].clone();
    let status = host
        .handle(Request::OpenTools {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.tool_connections[0].url, first.url);
    let author = host.load(&record).unwrap().unwrap().author;
    assert_eq!(
        host.record(&author).await.unwrap().kind,
        RecordKind::Person.as_str()
    );
    let wrong = host
        .handle(Request::OpenTools {
            record: thread.clone(),
            thread: thread.clone(),
        })
        .await;
    assert!(wrong.is_err());
    let status = host
        .handle(Request::CloseTools {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert!(status.tool_connections.is_empty());
    let status = host
        .handle(Request::OpenTools {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_ne!(status.tool_connections[0].token.0, first.token.0);
    assert_eq!(host.load(&record).unwrap().unwrap().author, author);
    let status = host
        .handle(Request::CloseTools { record, thread })
        .await
        .unwrap();
    assert!(status.tool_connections.is_empty());
}

#[tokio::test]
async fn restart_recovers_pending_messages_and_ignores_already_finished_markers() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let reply = host
        .engine
        .act(
            Action::CreateMessage {
                content: Vec::new(),
                thread: thread.clone(),
                body: "Partial reply and human notes".into(),
                author: Some(record),
                state: MessageState::Writing,
                parent: None,
                references: vec![],
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.set_thread_quantity(&thread, -1).await.unwrap();
    let path = host.directory.join(format!("turn-{thread}.json"));
    save(
        &path,
        &Pending {
            root: None,
            message: reply.clone(),
        },
    )
    .unwrap();
    Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), 1.);
    let metadata = store::records::get_extension(&host.engine.store.pool, &reply, "lince.message")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(metadata["state"], "interrupted");
    assert!(
        host.record(&reply)
            .await
            .unwrap()
            .body
            .starts_with("Partial reply and human notes\n\n")
    );
    assert!(!path.exists());
    for (before, after) in [
        ("completed", "completed"),
        ("waiting for input", "interrupted"),
    ] {
        host.engine
            .act(
                Action::SetExtension {
                    target: reply.clone(),
                    namespace: "lince.message-progress".into(),
                    fds: json!({"source":"agent","state":before,"steps":[],"history":[],
                "updated_ms":nucleus::operation::now_ms()}),
                },
                None,
            )
            .await
            .unwrap();
        save(
            &path,
            &Pending {
                root: Some(reply.clone()),
                message: reply.clone(),
            },
        )
        .unwrap();
        Host::open(host.engine.clone(), host.directory.clone())
            .await
            .unwrap();
        assert!(!path.exists());
        let progress = store::records::get_extension(
            &host.engine.store.pool,
            &reply,
            "lince.message-progress",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(progress["state"], after);
    }
}

#[tokio::test]
async fn failure_to_save_a_session_keeps_the_sent_message_and_explains_the_failure() {
    let (host, script, _root, record, thread) = fixture(false).await;
    std::fs::create_dir(host.run_path("turn", &thread, &record)).unwrap();
    let response = local(&host).handle(send(&thread, "hello")).await;
    assert!(
        matches!(&response[0], ServerMessage::ActionOk { warnings, .. } if !warnings.is_empty())
    );
    assert!(script.observed.lock().unwrap().is_empty());
    let messages = rows(&host, &thread).await;
    assert_eq!(messages.len(), 2);
    let reply = messages
        .iter()
        .find(|row| row.body.contains("session could not be saved"))
        .unwrap();
    let metadata =
        store::records::get_extension(&host.engine.store.pool, &reply.uid, "lince.message")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(metadata["state"], "interrupted");
    assert!(host.running.lock().await.is_empty());
}

#[tokio::test]
async fn provider_credentials_are_local_unsynced_and_available_after_restart() {
    let (host, script, _root, record, thread) = fixture(false).await;
    let settings = host.load(&record).unwrap().unwrap().settings;
    let bytes = std::fs::read_to_string(host.path(&record).unwrap()).unwrap();
    assert!(!bytes.contains("secret-test-value"));
    assert!(
        store::records::resolve(&host.engine.store.pool, "fiote-vault")
            .await
            .unwrap()
            .is_none()
    );
    for op in store::sync_ops::all_by_hlc(&host.engine.store.pool)
        .await
        .unwrap()
    {
        assert!(!op.value.unwrap_or_default().contains("secret-test-value"));
    }
    let reopened = Arc::new(
        Host::open(host.engine.clone(), host.directory.clone())
            .await
            .unwrap()
            .with_provider(script),
    );
    assert!(reopened.status(&record).await.unwrap().has_key);
    assert_eq!(
        reopened
            .credentials
            .key(&credentials::slot(&settings))
            .await
            .unwrap()
            .unwrap()
            .0,
        "secret-test-value"
    );
    reopened
        .send(&thread, "hello after restart")
        .await
        .unwrap()
        .unwrap();
    wait(&reopened).await;
    assert!(!rows(&reopened, &thread).await.is_empty());
}

#[tokio::test]
async fn preparing_a_fiote_seeds_a_numbered_thread_once_and_preserves_custom_prompts() {
    let (host, _, _root, record, _) = fixture(false).await;
    for _ in 0..2 {
        host.handle(Request::Prepare {
            record: record.clone(),
        })
        .await
        .unwrap();
    }
    let row = host.record(&record).await.unwrap();
    assert_eq!(row.body, "Be useful. This is my prompt.");
    let predicate = store::concepts::resolve(&host.engine.store.pool, "thread-of")
        .await
        .unwrap()
        .unwrap();
    let threads =
        store::assertions::subjects_pointing_to(&host.engine.store.pool, &predicate, &record)
            .await
            .unwrap();
    assert_eq!(
        threads
            .iter()
            .filter(|thread| thread.head == "Thread 1")
            .count(),
        0
    );
    let fresh = host
        .engine
        .act(
            Action::CreateAgent {
                head: "Fiote".into(),
                operated_by: None,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.handle(Request::Prepare {
        record: fresh.clone(),
    })
    .await
    .unwrap();
    assert!(host.record(&fresh).await.unwrap().body.is_empty());
    assert_eq!(
        host.prompt_sources(&fresh).await.unwrap()[0].body,
        fiote::prompt::DEFAULT
    );
    let threads =
        store::assertions::subjects_pointing_to(&host.engine.store.pool, &predicate, &fresh)
            .await
            .unwrap();
    assert!(threads.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn browser_login_is_discovered_from_an_adapter_and_runs_the_native_loop() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("settings");
    std::fs::create_dir_all(&directory).unwrap();
    let script = r#"
while IFS= read -r request; do
case "$request" in
*'"initialize"'*) printf '%s\n' '{"id":1,"result":{"protocol":"lince.provider.v1"}}' ;;
*'"providers/list"'*) printf '%s\n' '{"id":2,"result":[{"id":"test-browser","label":"Test subscription","endpoint":"https://model.example/v1/","model_optional":true,"auth_methods":[{"id":"account","label":"Browser login","kind":"browser"},{"id":"key","label":"API key","kind":"api_key"}]}]}' ;;
*'"login/start"'*) printf '%s\n' '{"id":2,"result":{"url":"https://login.example/authorize"}}' ;;
*'"login/poll"'*) printf '%s\n' '{"id":3,"result":{"state":"complete","credential":"browser-secret"}}' ;;
*'"provider/complete"'*)
case "$request" in
*'"Tool"'*) printf '%s\n' '{"id":2,"result":{"reply":{"text":"Created the file through a native tool.","calls":[]},"credential":"refreshed-secret"}}' ;;
*) printf '%s\n' '{"id":2,"result":{"reply":{"text":"","calls":[{"id":"adapter-call","name":"create_file","arguments":{"path":"adapter.txt","content":"native file tool"},"signatures":null}]}}}' ;;
esac ;;
esac
done
"#;
    let driver = fiote::driver::Driver {
        executable: std::fs::canonicalize("/bin/sh").unwrap(),
        arguments: vec!["-c".into(), script.into()],
    };
    std::fs::write(
        directory.join("providers.json"),
        serde_json::to_vec(&vec![driver]).unwrap(),
    )
    .unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let host = Host::open(engine.clone(), directory).await.unwrap();
    let record = engine
        .act(
            Action::CreateAgent {
                head: "Fiote".into(),
                operated_by: None,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let status = host.status(&record).await.unwrap();
    let descriptor = status
        .providers
        .iter()
        .find(|provider| provider.id.0 == "test-browser")
        .unwrap();
    assert_eq!(descriptor.auth_methods.len(), 2);
    let settings = Settings {
        enabled: true,
        provider: descriptor.id.clone(),
        auth_method: "account".into(),
        directory: root.path().into(),
        ..Default::default()
    };
    let first = host
        .handle(Request::BrowserStart {
            record: record.clone(),
            settings: settings.clone(),
        })
        .await
        .unwrap();
    assert!(first.login_pending && first.login_attempt.is_some());
    let cancelled = host
        .handle(Request::BrowserCancel {
            record: record.clone(),
            attempt: first.login_attempt.clone(),
        })
        .await
        .unwrap();
    assert!(!cancelled.login_pending && cancelled.login_attempt.is_none());
    let status = host
        .handle(Request::BrowserStart {
            record: record.clone(),
            settings,
        })
        .await
        .unwrap();
    assert_eq!(
        status.login_url.as_deref(),
        Some("https://login.example/authorize")
    );
    assert!(status.login_pending);
    assert_eq!(status.login_url, first.login_url);
    assert_ne!(status.login_attempt, first.login_attempt);
    assert!(status.login_attempt.is_some());
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !host.login.lock().await.as_ref().unwrap().task.is_finished() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    for request in [
        Request::BrowserPoll {
            record: record.clone(),
            attempt: first.login_attempt.clone(),
        },
        Request::BrowserCancel {
            record: record.clone(),
            attempt: first.login_attempt,
        },
    ] {
        assert_eq!(
            host.handle(request).await.unwrap_err(),
            "This sign-in is no longer pending."
        );
        let active = host.status(&record).await.unwrap();
        assert_eq!(active.login_attempt, status.login_attempt);
        assert!(!active.has_key);
    }
    let status = host
        .handle(Request::BrowserPoll {
            record: record.clone(),
            attempt: status.login_attempt,
        })
        .await
        .unwrap();
    assert!(status.settings.enabled && status.has_key && !status.login_pending);
    let thread = &host.fiote_thread(&record, "Thread 1").await.unwrap();
    host.send(thread, "create a file").await.unwrap();
    wait(&host).await;
    assert_eq!(
        std::fs::read_to_string(root.path().join("adapter.txt")).unwrap(),
        "native file tool"
    );
    assert!(
        rows(&host, thread)
            .await
            .iter()
            .any(|row| row.body == "Created the file through a native tool.")
    );
    assert_eq!(
        host.credentials
            .key(&credentials::slot(&status.settings))
            .await
            .unwrap()
            .unwrap()
            .0,
        "refreshed-secret"
    );
    let persisted = std::fs::read_to_string(host.path(&record).unwrap()).unwrap();
    assert!(!persisted.contains("secret"));
    for op in store::sync_ops::all_by_hlc(&engine.store.pool)
        .await
        .unwrap()
    {
        let value = op.value.unwrap_or_default();
        assert!(
            !value.contains("browser-secret")
                && !value.contains("refreshed-secret")
                && !value.contains("browser-password")
        );
    }
}

#[tokio::test]
async fn inherited_instructions_are_pinned_and_explicitly_refreshed() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let sources = host.prompt_sources(&record).await.unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].body, fiote::prompt::DEFAULT);
    assert!(!sources[0].body.contains("lince_delegate"));
    assert_eq!(sources[1].body, "Be useful. This is my prompt.");
    let pinned = host.session_instructions(&record, &thread).await.unwrap();
    assert_eq!(
        pinned,
        format!("{}\n\n{}", sources[0].body, sources[1].body)
    );
    host.engine
        .act(
            Action::EditRecordText {
                target: parent.clone(),
                head: None,
                body: Some("New common instructions".into()),
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        host.session_instructions(&record, &thread).await.unwrap(),
        pinned
    );
    let status = host
        .handle(Request::RefreshInstructions {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.instructions[0].body, "New common instructions");
    let updated = host.session_instructions(&record, &thread).await.unwrap();
    assert!(updated.contains("New common instructions"));
    assert!(!updated.contains(fiote::prompt::DEFAULT));
    assert!(
        host.engine
            .act(
                Action::ConfigureFiote {
                    target: parent,
                    prompt_parent: Some(record.clone()),
                    run_assigned: false
                },
                None
            )
            .await
            .is_err()
    );
    host.send(&thread, "hello").await.unwrap();
    wait(&host).await;
    let saved =
        store::records::get_extension(&host.engine.store.pool, &thread, "lince.fiote-session")
            .await
            .unwrap()
            .unwrap();
    assert!(saved["sources"][0].get("body").is_none());
    assert!(saved.get("system").is_none());
    assert_eq!(
        host.instruction_snapshot(&thread, &record)
            .unwrap()
            .unwrap()["sources"][0]["body"],
        "New common instructions"
    );
}

#[tokio::test]
async fn preparing_plain_fiote_preserves_identity_text_and_numbers_threads() {
    let (host, _, _root, _, _) = fixture(false).await;
    let record = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "My agent".into(),
                body: "My private workflow".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.handle(Request::Prepare {
        record: record.clone(),
    })
    .await
    .unwrap();
    let row = host.record(&record).await.unwrap();
    assert_eq!(row.kind, "person");
    assert_eq!(row.body, "My private workflow");
    assert_eq!(row.head, "My agent");
    assert!(host.record_threads(&record).await.unwrap().is_empty());
    let first = host
        .engine
        .act(
            Action::CreateThread {
                target: record.clone(),
                head: String::new(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    assert_eq!(host.record(&first).await.unwrap().head, "Thread 1");
    let second = host
        .engine
        .act(
            Action::CreateThread {
                target: record.clone(),
                head: String::new(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    assert_eq!(host.record(&second).await.unwrap().head, "Thread 2");
    host.handle(Request::Prepare {
        record: record.clone(),
    })
    .await
    .unwrap();
    assert_eq!(host.record_threads(&record).await.unwrap().len(), 2);
    assert!(!host.status(&record).await.unwrap().settings.enabled);
}

#[tokio::test]
async fn assignment_starts_one_visible_session_and_survives_restart_without_replay() {
    let (host, script, root, record, _) = fixture(false).await;
    let task = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Assigned task".into(),
                body: "Do the assigned thing".into(),
                quantity: -1.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.engine
        .act(
            Action::AssertRecord {
                subject: task.clone(),
                predicate: "assigned-to".into(),
                object: Some(record.clone()),
                quantity: None,
                unit: None,
            },
            None,
        )
        .await
        .unwrap();
    host.assignment_tick().await.unwrap();
    wait(&host).await;
    host.assignment_tick().await.unwrap();
    let tasks = host.task_sessions(&record).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, "finished");
    assert_eq!(tasks[0].task, task);
    assert!(
        host.record_threads(&task)
            .await
            .unwrap()
            .iter()
            .any(|thread| thread.uid == tasks[0].thread)
    );
    assert_eq!(host.thread_fiote(&tasks[0].thread).await.unwrap(), record);
    let dashboard: protein::Protein = serde_json::from_value(serde_json::json!({
        "source": "record",
        "where": [{"uid_eq":record}],
        "fields": ["uid", "threads"],
        "include": {"threads":{"fiote_sessions":true}},
    }))
    .unwrap();
    let projected = protein::execute(&host.engine.store, &dashboard)
        .await
        .unwrap();
    let tab = projected[0]["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tab| tab["uid"] == tasks[0].thread)
        .unwrap();
    assert_eq!(tab["task_uid"], task);
    assert_eq!(tab["task_title"], "Assigned task");
    let opened = host
        .handle(Request::OpenTools {
            record: task.clone(),
            thread: tasks[0].thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(opened.record, record);
    assert_eq!(host.record(&task).await.unwrap().kind, "plain");
    host.handle(Request::CloseTools {
        record: task.clone(),
        thread: tasks[0].thread.clone(),
    })
    .await
    .unwrap();
    let messages = rows(&host, &tasks[0].thread).await;
    assert_eq!(messages.len(), 2);
    assert!(
        script.observed.lock().unwrap()[0]
            .1
            .iter()
            .any(|m| matches!(m,Message::User(body) if body.contains("Do the assigned thing")))
    );
    assert_eq!(host.load(&record).unwrap().unwrap().author, record);
    for _ in 0..3 {
        host.assignment_tick().await.unwrap();
    }
    assert_eq!(script.observed.lock().unwrap().len(), 1);
    let reopened = Host::open(host.engine.clone(), root.path().join("settings"))
        .await
        .unwrap();
    reopened.assignment_tick().await.unwrap();
    assert_eq!(reopened.task_sessions(&record).await.unwrap().len(), 1);
    assert_eq!(rows(&host, &tasks[0].thread).await.len(), 2);
}

#[tokio::test]
async fn agent_assignments_do_not_wake_agents_and_locked_jobs_wait() {
    let (host, script, _root, record, _) = fixture(false).await;
    let create = || Action::CreateRecord {
        slug: None,
        kind: RecordKind::Plain,
        head: "Task".into(),
        body: "Work".into(),
        quantity: 0.0,
    };
    let task = host
        .engine
        .act(create(), None)
        .await
        .unwrap()
        .created
        .unwrap();
    engine::operation_origin::fiote(
        &record,
        "session",
        host.engine.act(
            Action::AssertRecord {
                subject: task,
                predicate: "assigned-to".into(),
                object: Some(record.clone()),
                quantity: None,
                unit: None,
            },
            None,
        ),
    )
    .await
    .unwrap();
    host.assignment_tick().await.unwrap();
    assert!(host.task_sessions(&record).await.unwrap().is_empty());
    host.credentials
        .remove(&credentials::slot(
            &host.load(&record).unwrap().unwrap().settings,
        ))
        .await
        .unwrap();
    let task = host
        .engine
        .act(create(), None)
        .await
        .unwrap()
        .created
        .unwrap();
    host.engine
        .act(
            Action::AssertRecord {
                subject: task,
                predicate: "assigned-to".into(),
                object: Some(record.clone()),
                quantity: None,
                unit: None,
            },
            None,
        )
        .await
        .unwrap();
    host.assignment_tick().await.unwrap();
    let tasks = host.task_sessions(&record).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, "waiting");
    assert!(script.observed.lock().unwrap().is_empty());
    assert_eq!(rows(&host, &tasks[0].thread).await.len(), 1);
    assert!(
        rows(&host, &tasks[0].thread).await[0]
            .body
            .starts_with("Waiting to start:")
    );
    host.assignment_tick().await.unwrap();
    assert_eq!(rows(&host, &tasks[0].thread).await.len(), 1);
    host.credentials
        .put(
            credentials::slot(&host.load(&record).unwrap().unwrap().settings),
            Secret("secret-test-value".into()),
        )
        .await
        .unwrap();
    host.assignment_tick().await.unwrap();
    wait(&host).await;
    host.assignment_tick().await.unwrap();
    assert_eq!(
        host.task_sessions(&record).await.unwrap()[0].state,
        "finished"
    );
}

#[tokio::test]
async fn native_and_external_tools_keep_instructions_outside_conversation_history() {
    let (host, script, _root, record, thread) = fixture(false).await;
    host.send(&thread, "create a file").await.unwrap();
    wait(&host).await;
    let system = host.session_instructions(&record, &thread).await.unwrap();
    assert_eq!(script.observed.lock().unwrap().len(), 2);
    assert!(
        script
            .observed
            .lock()
            .unwrap()
            .iter()
            .all(|(prompt, _)| prompt == &system)
    );
    let native = Session::local(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        "instructions-test",
    )
    .into_native_tools(transport::native::Context {
        record: record.clone(),
        agent: record,
        thread: thread.clone(),
    })
    .with_instructions(system.clone());
    let mut registry = Registry::default();
    native.register(&mut registry);
    let definition = registry
        .definitions()
        .into_iter()
        .find(|tool| tool.name == "lince_instructions")
        .unwrap();
    assert!(!definition.description.contains(&system));
    let result = registry.run("lince_instructions", json!({})).await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["result"]["system"], system);
    assert!(host.instruction_snapshot("../../bad", &thread).is_err());
    native.close().await;
}

#[tokio::test]
async fn human_identity_is_not_converted_and_deleted_ancestors_are_not_silently_skipped() {
    let (host, _, _root, record, _) = fixture(false).await;
    let human = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Person,
                head: "Human".into(),
                body: "Personal description".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    assert!(
        host.handle(Request::Prepare {
            record: human.clone()
        })
        .await
        .is_err()
    );
    assert!(
        store::records::get_extension(&host.engine.store.pool, &human, "lince.fiote")
            .await
            .unwrap()
            .is_none()
    );
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    host.engine
        .act(Action::DeleteRecord { target: parent }, None)
        .await
        .unwrap();
    let status = host.handle(Request::Inspect { record }).await.unwrap();
    assert!(status.instruction_error.is_some());
    assert!(status.instructions.is_empty());
}

#[tokio::test]
async fn development_seed_inherits_default_and_preserves_user_changes() {
    let (host, _, _directory, existing, _) = fixture(false).await;
    let choices = host.fiote_choices().await.unwrap();
    let development = choices
        .iter()
        .find(|choice| choice.title == "Development Fiote")
        .unwrap()
        .record
        .clone();
    let sources = host.prompt_sources(&development).await.unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].body, fiote::prompt::DEFAULT);
    assert_eq!(sources[1].body, fiote::prompt::DEVELOPMENT);
    assert!(host.behavior(&development).await.unwrap().run_assigned);
    assert!(
        !host
            .behavior(&sources[0].record)
            .await
            .unwrap()
            .run_assigned
    );
    let threads = host.record_threads(&development).await.unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].head, "Thread 1");
    let answered = vec![fiote::config::Recipient {
        id: development.clone(),
        mode: RecipientMode::Always,
    }];
    assert_eq!(
        host.stored_recipients(&threads[0].uid).unwrap(),
        Some(answered.clone())
    );
    let status = host
        .handle(Request::InspectThread {
            thread: threads[0].uid.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.record, development);
    assert_eq!(status.recipients, answered);
    host.engine
        .act(
            Action::EditRecordText {
                target: development.clone(),
                head: None,
                body: Some("My revised workflow".into()),
            },
            None,
        )
        .await
        .unwrap();
    host.prepare(&existing).await.unwrap();
    host.prepare(&development).await.unwrap();
    assert_eq!(host.fiote_choices().await.unwrap().len(), choices.len());
    assert_eq!(
        host.record(&development).await.unwrap().body,
        "My revised workflow"
    );
    assert_eq!(host.record_threads(&development).await.unwrap().len(), 1);
    assert_eq!(
        host.record(&existing).await.unwrap().body,
        "Be useful. This is my prompt."
    );
}

#[tokio::test]
async fn fiote_timeline_keeps_replies_tools_and_removable_transcripts_in_order() {
    let (host, _, directory, record, thread) = fixture(false).await;
    let reply = host
        .engine
        .act(
            Action::CreateMessage {
                content: Vec::new(),
                thread: thread.clone(),
                body: String::new(),
                author: Some(record.clone()),
                state: MessageState::Writing,
                parent: None,
                references: vec![],
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let native = transport::Session::local(
        host.engine.clone(),
        Arc::new(transport::LaneHub::new()),
        nucleus::new_uid("timeline"),
    )
    .into_native_tools(transport::native::Context {
        agent: record.clone(),
        record: record.clone(),
        thread: thread.clone(),
    });
    native.attach_message(&reply).await.unwrap();
    let mut tools = Registry::default();
    native.register(&mut tools);
    let timeline = timeline::Timeline {
        root: reply.clone(),
        engine: host.engine.clone(),
        tools: &tools,
        author: record.clone(),
        thread: thread.clone(),
        pending: directory.path().join("pending.json"),
        state: Mutex::new(timeline::State {
            message: reply.clone(),
            ..Default::default()
        }),
    };
    for (id, title) in [("list", "List files"), ("check", "Check folder")] {
        timeline
            .activity(&json!({
                "sessionUpdate":"tool_call", "toolCallId":id, "title":title, "status":"completed"
            }))
            .await
            .unwrap();
    }
    assert!(!timeline.state.lock().await.closed);
    timeline.update("Inspecting files.").await.unwrap();
    host.engine
        .act(
            Action::EditRecordText {
                target: reply.clone(),
                head: None,
                body: Some("User note. Inspecting files.".into()),
            },
            None,
        )
        .await
        .unwrap();
    timeline.activity(&serde_json::json!({"sessionUpdate":"tool_call","toolCallId":"read","title":"Ran tail log","status":"in_progress","rawInput":{"command":"tail log"}})).await.unwrap();
    timeline.activity(&serde_json::json!({"sessionUpdate":"tool_call_update","toolCallId":"read","status":"completed","content":[{"type":"content","content":{"type":"text","text":"one\ntwo\nthree\nfour\nfive"}}]})).await.unwrap();
    timeline
        .update("Inspecting files.Finished verification.")
        .await
        .unwrap();
    timeline
        .finish("Inspecting files.Finished verification.", false)
        .await
        .unwrap();
    let messages = rows(&host, &thread).await;
    assert_eq!(messages.len(), 5);
    assert!(
        messages
            .iter()
            .all(|message| !message.body.trim().is_empty())
    );
    for title in ["List files", "Check folder"] {
        assert_eq!(messages.iter().filter(|row| row.body == title).count(), 1);
    }
    assert_eq!(
        host.record(&reply).await.unwrap().body,
        "User note. Inspecting files."
    );
    assert!(
        messages
            .iter()
            .any(|row| row.body == "Finished verification.")
    );
    let summary = messages
        .iter()
        .find(|row| row.body == "Ran tail log")
        .unwrap();
    let metadata =
        store::records::get_extension(&host.engine.store.pool, &summary.uid, "lince.tool-call")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(metadata["status"], "completed");
    assert_eq!(metadata["turn"], reply);
    assert!(metadata["boundary"].is_null());
    assert_eq!(metadata["before_reply"], false);
    let initial = messages.iter().find(|row| row.body == "List files").unwrap();
    let first = store::records::get_extension(
        &host.engine.store.pool,
        &initial.uid,
        "lince.tool-call",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(first["before_reply"], true);
    let final_reply = messages
        .iter()
        .find(|row| row.body == "Finished verification.")
        .unwrap();
    let continuation = store::records::get_extension(
        &host.engine.store.pool,
        &final_reply.uid,
        "lince.message-progress",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(continuation["turn"], reply);
    assert!(metadata["preview"].as_str().unwrap().contains("+2 lines"));
    let transcript = metadata["thread"].as_str().unwrap();
    assert_eq!(rows(&host, transcript).await.len(), 2);
    let same_title = host.fiote_thread(&record, "Tool transcript").await.unwrap();
    let sidebar = threads::list(&host, Default::default()).await;
    assert!(!sidebar.iter().any(|r| r.thread == transcript));
    assert!(sidebar.iter().any(|r| r.thread == same_title));
    assert_eq!(
        threads::row(&sidebar, &thread).preview,
        "Finished verification."
    );
    host.engine
        .act(
            Action::SetExtension {
                target: summary.uid.clone(),
                namespace: "lince.tool-call".into(),
                fds: serde_json::json!({"id":"read","status":"in_progress"}),
            },
            None,
        )
        .await
        .unwrap();
    let pending = threads::list(&host, Default::default()).await;
    assert!(!pending.iter().any(|r| r.thread == transcript));
    assert!(pending.iter().any(|r| r.thread == same_title));
    host.engine
        .act(
            Action::SetExtension {
                target: summary.uid.clone(),
                namespace: "lince.tool-call".into(),
                fds: metadata.clone(),
            },
            None,
        )
        .await
        .unwrap();
    host.engine
        .act(
            Action::DeleteRecord {
                target: transcript.into(),
            },
            None,
        )
        .await
        .unwrap();
    timeline.activity(&serde_json::json!({"sessionUpdate":"tool_call_update","toolCallId":"read","rawOutput":"late output"})).await.unwrap();
    assert_eq!(rows(&host, transcript).await.len(), 2);
    assert_eq!(rows(&host, &thread).await.len(), 5);
    let declined = engine::canvas::WorkspaceCall::DECLINED;
    let stopped = engine::canvas::WorkspaceCall::STOPPED;
    let changed = "The workspace changed.";
    let mut rejected = Vec::new();
    for (id, workspace, error, status, preview) in [
        ("visit", true, declined, "declined", ""),
        ("stop", true, stopped, "interrupted", ""),
        ("other", false, declined, "failed", declined),
        ("change", true, changed, "failed", changed),
        (
            "save",
            true,
            workspace_tool::SAVE,
            "failed",
            "Fiote needs to check the group again before saving. Your changes are still on the canvas.",
        ),
        (
            "other-save",
            false,
            workspace_tool::SAVE,
            "failed",
            workspace_tool::SAVE,
        ),
        (
            "stale-save",
            true,
            engine::canvas::WorkspaceCall::CHANGED,
            "failed",
            "The canvas changed. Fiote needs to check your edits again.",
        ),
        (
            "new-turn-save",
            true,
            engine::canvas::WorkspaceCall::INSPECT_AGAIN,
            "failed",
            "Fiote needs to check your edits again in this turn.",
        ),
    ] {
        timeline
            .native_activity(
                id,
                &serde_json::json!({
                    "title": id, "status": "in_progress", "workspace": workspace,
                    "save_name": "Private name", "save_group": (id != "save").then_some("private-group"),
                }),
            )
            .await;
        timeline
            .native_activity(
                id,
                &serde_json::json!({"status":"failed","rawOutput":error}),
            )
            .await;
        let messages = rows(&host, &thread).await;
        let row = messages.iter().find(|row| row.body == id).unwrap();
        let task =
            store::records::get_extension(&host.engine.store.pool, &row.uid, "lince.tool-call")
                .await
                .unwrap()
                .unwrap();
        assert_eq!(task["status"], status);
        assert_eq!(task["preview"], preview);
        assert!(task["workspace_reply"].is_null());
        if matches!(id, "save" | "stale-save" | "new-turn-save") {
            assert_eq!(task["workspace_recheck"], row.uid);
            rejected.push(row.uid.clone());
        } else {
            assert!(task["workspace_recheck"].is_null());
        }
        if id == "save" {
            let transcript = rows(&host, task["thread"].as_str().unwrap()).await;
            assert!(
                transcript
                    .iter()
                    .any(|row| row.body.contains(workspace_tool::SAVE))
            );
        }
    }
    for (id, name) in [("another", "Other name"), ("saved", "Private name")] {
        timeline
            .native_activity(
                id,
                &serde_json::json!({
                    "title":id, "status":"in_progress", "workspace":true,
                    "save_name":name, "save_group":"private-group"
                }),
            )
            .await;
        timeline
            .native_activity(
                id,
                &serde_json::json!({
                    "status":"completed", "on_canvas":"Saved a Custom Castle"
                }),
            )
            .await;
        let messages = rows(&host, &thread).await;
        let row = messages.iter().find(|row| row.body == id).unwrap();
        let task =
            store::records::get_extension(&host.engine.store.pool, &row.uid, "lince.tool-call")
                .await
                .unwrap()
                .unwrap();
        assert!(task["workspace_reply"].is_string());
        if id == "saved" {
            assert_eq!(task["workspace_retries"], serde_json::json!(rejected));
        } else {
            assert!(task["workspace_retries"].is_null());
        }
        assert!(!task.to_string().contains(name));
        assert!(!task.to_string().contains("private-group"));
    }
    native.close().await;
}

#[tokio::test]
async fn fiote_parent_is_an_assertion_and_native_edits_reject_cycles() {
    let (host, _, _directory, record, _) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let predicate = store::concepts::resolve(&host.engine.store.pool, "descendant-of")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store::assertions::object_uids_from_subject(&host.engine.store.pool, &record, &predicate)
            .await
            .unwrap(),
        vec![parent.clone()]
    );
    assert!(
        host.engine
            .act(
                Action::AssertRecord {
                    subject: parent,
                    predicate: predicate.clone(),
                    object: Some(record.clone()),
                    quantity: None,
                    unit: None
                },
                None
            )
            .await
            .is_err()
    );
    let assertion: String = store::sqlx::query_scalar("SELECT uid FROM record_assertion WHERE subject_uid = ? AND predicate_uid = ? AND retracted_at IS NULL")
        .bind(&record).bind(&predicate).fetch_one(&host.engine.store.pool).await.unwrap();
    host.engine
        .act(Action::RetractAssertion { assertion }, None)
        .await
        .unwrap();
    assert!(
        host.behavior(&record)
            .await
            .unwrap()
            .prompt_parent
            .is_none()
    );
}

#[tokio::test]
async fn six_valid_media_files_are_retained_in_ordinary_and_fiote_conversations() {
    use base64::Engine as _;
    use nucleus::message::MessagePart;
    let (host, script, _root, _agent, fiote_thread) = fixture(false).await;
    let target = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Ordinary conversation".into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let ordinary_thread = host
        .engine
        .act(
            Action::CreateThread {
                target,
                head: "Files".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let files: [(&str, &str, &[u8]); 6] = [
        (
            "note.txt",
            "text/plain",
            include_bytes!("../../../cell/tests/fixtures/fiote/note.txt"),
        ),
        (
            "table.csv",
            "text/csv",
            include_bytes!("../../../cell/tests/fixtures/fiote/table.csv"),
        ),
        (
            "document.pdf",
            "application/pdf",
            include_bytes!("../../../cell/tests/fixtures/fiote/document.pdf"),
        ),
        (
            "photo.png",
            "image/png",
            include_bytes!("../../../cell/tests/fixtures/fiote/photo.png"),
        ),
        (
            "audio.wav",
            "audio/wav",
            include_bytes!("../../../cell/tests/fixtures/fiote/audio.wav"),
        ),
        (
            "video.mp4",
            "video/mp4",
            include_bytes!("../../../cell/tests/fixtures/fiote/video.mp4"),
        ),
    ];
    for (name, mime_type, bytes) in files {
        let content = vec![MessagePart::Attachment {
            name: name.into(),
            mime_type: mime_type.into(),
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        }];
        for thread in [&ordinary_thread, &fiote_thread] {
            let reply = local(&host)
                .handle(ClientMessage::Act {
                    id: nucleus::new_uid("send"),
                    action: Action::CreateMessage {
                        thread: thread.clone(),
                        body: format!("Inspect {name}"),
                        author: None,
                        state: MessageState::Finished,
                        parent: None,
                        references: vec![],
                        content: content.clone(),
                    },
                })
                .await;
            assert!(
                matches!(reply.first(), Some(ServerMessage::ActionOk { .. })),
                "{reply:?}"
            );
            wait(&host).await;
            let message = rows(&host, thread)
                .await
                .into_iter()
                .find(|row| row.body == format!("Inspect {name}"))
                .unwrap();
            let loaded = store::message_content::load(&host.engine.store.pool, &message.uid)
                .await
                .unwrap();
            assert_eq!(loaded, content);
            let MessagePart::Attachment { data, .. } = &loaded[0] else {
                panic!("attachment");
            };
            assert_eq!(
                nucleus::message::digest(&nucleus::message::decode(data).unwrap()),
                nucleus::message::digest(bytes)
            );
        }
        assert!(script.observed.lock().unwrap().iter().any(|(_, messages)| messages.iter().any(|message| matches!(message, Message::RichUser { content: delivered, .. } if delivered == &content))));
    }
    assert_eq!(rows(&host, &ordinary_thread).await.len(), 6);
    assert_eq!(rows(&host, &fiote_thread).await.len(), 12);
    assert!(!host.running.lock().await.in_thread(&ordinary_thread));
}

#[tokio::test]
async fn native_history_restores_tool_exchanges_and_invalidates_edits_without_repeating_effects() {
    let (host, _, root, record, thread) = fixture(false).await;
    host.send(&thread, "create a file").await.unwrap().unwrap();
    wait(&host).await;
    let messages = host.history(&thread, &record).await.unwrap();
    assert_eq!(messages.len(), 4);
    assert!(matches!(&messages[1],Message::Assistant { calls,.. } if calls.len() == 1));
    assert!(matches!(&messages[2],Message::Tool { result,.. } if result["ok"] == true));
    let reopened = Host::open(host.engine.clone(), root.path().join("settings"))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(reopened.history(&thread, &record).await.unwrap()).unwrap(),
        serde_json::to_value(&messages).unwrap()
    );
    let rows = rows(&host, &thread).await;
    let user = rows.iter().find(|row| row.body == "create a file").unwrap();
    host.engine
        .act(
            Action::EditRecordText {
                target: user.uid.clone(),
                head: None,
                body: Some("Revised user instruction".into()),
            },
            None,
        )
        .await
        .unwrap();
    let revised = reopened.history(&thread, &record).await.unwrap();
    assert!(
        !revised
            .iter()
            .any(|message| matches!(message, Message::Tool { .. }))
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.txt")).unwrap(),
        "Hello from Fiote"
    );
}

#[tokio::test]
async fn native_history_reports_an_unknown_tool_outcome_without_executing_it_again() {
    let (host, _, root, record, thread) = fixture(false).await;
    host.send(&thread, "create a file").await.unwrap().unwrap();
    wait(&host).await;
    let reply = rows(&host, &thread)
        .await
        .into_iter()
        .find(|row| row.body == "Created hello.txt")
        .unwrap();
    let path = history::path(&host.directory, &reply.uid);
    let mut journal = history::load(&path).unwrap().unwrap();
    let Message::Assistant { calls, .. } = &journal.frames[0] else {
        panic!("Expected an assistant tool call");
    };
    journal.pending = Some(calls[0].clone());
    journal.frames.truncate(1);
    save(&path, &journal).unwrap();
    let restored = host.history(&thread, &record).await.unwrap();
    assert!(restored.iter().any(
        |message| matches!(message,Message::Tool { result,.. } if result["outcome"] == "unknown")
    ));
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.txt")).unwrap(),
        "Hello from Fiote"
    );
}

#[tokio::test]
async fn subscription_sse_runs_lince_tools_and_retains_the_exchange_for_the_next_message() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut host, _, _root, record, thread) = fixture(false).await;
    enable_lince_tools(&host, &record);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1/", listener.local_addr().unwrap());
    let target = record.clone();
    let server = tokio::spawn(async move {
        for request_index in 0..3 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let request = loop {
                let mut chunk = [0; 4096];
                let count = socket.read(&mut chunk).await.unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&chunk[..count]);
                if let Some(split) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                    let header = String::from_utf8(bytes[..split].to_vec()).unwrap();
                    let length = header
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length: ")
                                .and_then(|s| s.parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= split + 4 + length {
                        assert!(header.starts_with("POST /v1/responses "));
                        break serde_json::from_slice::<serde_json::Value>(
                            &bytes[split + 4..split + 4 + length],
                        )
                        .unwrap();
                    }
                }
            };
            assert_eq!(request["tools"][0]["name"], "lince");
            if request_index > 0 {
                let result = request["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["type"] == "function_call_output")
                    .unwrap();
                let result: serde_json::Value =
                    serde_json::from_str(result["output"].as_str().unwrap()).unwrap();
                assert_eq!(result["ok"], true);
            }
            let output = if request_index == 0 {
                vec![
                    json!({"type":"function_call","call_id":"subscription-read","id":"fc_read","namespace":"lince","name":"lince_read_record","arguments":json!({"record_uid":target}).to_string()}),
                ]
            } else {
                vec![
                    json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"I read the Fiote Record through Lince."}]}),
                ]
            };
            let body = format!(
                "data: {}\n\n",
                json!({"type":"response.completed","response":{"status":"completed","output":output,"usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}})
            );
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let credential = fiote::communication::auth::Account {
        client_id: "oaiapp_fixture".into(),
        subject: "fixture".into(),
        email: None,
        host_id: "urn:uuid:fixture".into(),
        access_token: Secret("fixture-access".into()),
        refresh_token: Secret::default(),
        id_token: Secret::default(),
        scopes: vec!["chatgpt.tokens.use.direct".into()],
        expires_at: u64::MAX,
    }
    .encode()
    .unwrap();
    let provider = fiote::communication::chatgpt::ChatGpt::at(
        Settings {
            model: "fixture-model".into(),
            ..Default::default()
        },
        fiote::communication::auth::Session {
            auth: fiote::communication::auth::Auth::production().unwrap(),
            store: Arc::new(fiote::communication::auth::MemoryCredential(Mutex::new(
                credential,
            ))),
            lock: Default::default(),
        },
        &endpoint,
    )
    .unwrap();
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(provider));
    host.send(&thread, "Read your Fiote Record.")
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    assert!(host.history(&thread,&record).await.unwrap().iter().any(|m| matches!(m,Message::Tool { name,result,.. } if name=="lince_read_record" && result["ok"]==true)));
    host.send(&thread, "Do you remember the result?")
        .await
        .unwrap()
        .unwrap();
    wait(&host).await;
    assert_eq!(
        rows(&host, &thread).await[0].body,
        "I read the Fiote Record through Lince."
    );
    server.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resting_assignment_worker_reads_a_new_fact_within_a_second() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let directory = tempfile::tempdir().unwrap();
    let host = Arc::new(
        Host::open(engine.clone(), directory.path().join("settings"))
            .await
            .unwrap(),
    );
    let worker = host.spawn_assignments();
    let queue = directory.path().join("settings").join("assignments.json");
    let modified = || std::fs::metadata(&queue).and_then(|m| m.modified()).ok();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let rested = modified();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(modified(), rested, "at rest the worker writes nothing");
    let created = std::time::Instant::now();
    engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "New work".into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap();
    let mut read = None;
    while created.elapsed() < std::time::Duration::from_secs(3) {
        if modified() != rested {
            read = Some(created.elapsed());
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let read = read.expect("the new fact was read");
    assert!(read < std::time::Duration::from_secs(1), "{read:?}");
    worker.abort();
}

#[tokio::test]
async fn default_model_request_without_project_keeps_prepared_instructions_and_tools_small() {
    let (host, script, _root, record, thread) = fixture(false).await;
    host.handle(Request::WorkingDirectory {
        record: record.clone(),
        directory: PathBuf::new(),
    })
    .await
    .unwrap();
    host.engine
        .act(
            Action::EditRecordText {
                target: record.clone(),
                head: None,
                body: Some(String::new()),
            },
            None,
        )
        .await
        .unwrap();
    host.send(&thread, "Hello").await.unwrap().unwrap();
    wait(&host).await;
    let definitions = script.tools.lock().unwrap()[0].clone();
    let tools = serde_json::to_string(&definitions).unwrap();
    let (system, input) = script.observed.lock().unwrap()[0].clone();
    assert_eq!(system, fiote::prompt::DEFAULT);
    assert_eq!(input.len(), 2);
    assert!(matches!(&input[0],Message::User(text) if text.starts_with("Skill using-skills")));
    assert!(matches!(&input[1],Message::User(text) if text == "Hello"));
    assert!(
        !serde_json::to_string(&(&system, &input, &definitions))
            .unwrap()
            .to_lowercase()
            .contains("lince")
    );
    assert_eq!(
        definitions
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        ["fiote_skills", "read_tool_output"]
    );
    let skills = fiote::runtime::context_bytes(&input[..1]).unwrap();
    let total = system.len() + skills + tools.len();
    let context = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context["bytes"]["tools"], tools.len());
    assert_eq!(context["bytes"]["skills"], skills);
    enable_lince_tools(&host, &record);
    host.send(&thread, "Hello again").await.unwrap().unwrap();
    wait(&host).await;
    let enabled = serde_json::to_string(&script.tools.lock().unwrap()[1]).unwrap();
    assert!(enabled.contains("lince_read_record"));
    println!(
        "Prepared bytes without project: system={}, skills={skills}, tool schemas={}, combined={total}. After opting into Lince, tool schemas={}.",
        system.len(),
        tools.len(),
        enabled.len()
    );
    assert!(
        total < 2 * 1024,
        "Prepared {total} bytes before the user message."
    );
    assert!(tools.len() * 2 < enabled.len());
}

#[tokio::test]
async fn default_model_request_has_minimal_skills_and_no_lince_schema() {
    let (host, script, _root, record, thread) = fixture(false).await;
    host.send(&thread, "Hello").await.unwrap().unwrap();
    wait(&host).await;
    let definitions = script.tools.lock().unwrap()[0].clone();
    let tools = serde_json::to_string(&definitions).unwrap();
    assert!(!tools.to_lowercase().contains("lince"), "{tools}");
    assert!(definitions.iter().any(|tool| tool.name == "fiote_skills"));
    assert!(
        definitions
            .iter()
            .any(|tool| tool.name == "read_tool_output")
    );
    assert!(definitions.iter().any(|tool| tool.name == "read_file"));
    let prompt = script.observed.lock().unwrap()[0].0.clone();
    assert!(!prompt.to_lowercase().contains("lince"), "{prompt}");
    let context = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    assert!(context["startup"].to_string().contains("using-skills"));
    assert!(
        !context["startup"]
            .to_string()
            .to_lowercase()
            .contains("lince-")
    );
    skills::Library::configure(
        &host.directory,
        &record,
        json!({"disabled_tools":["lince_read_tool_output"]}),
    )
    .unwrap();
    host.send(&thread, "Again").await.unwrap().unwrap();
    wait(&host).await;
    assert!(
        !script.tools.lock().unwrap()[1]
            .iter()
            .any(|tool| tool.name == "read_tool_output")
    );
}

#[tokio::test]
async fn project_only_context_excludes_lince_without_disabling_internal_message_writes() {
    let (host, script, root, record, thread) = fixture(false).await;
    std::fs::write(root.path().join("AGENTS.md"), "Do not include this rule").unwrap();
    let result = host
        .handle(Request::ContextSettings {
            record: record.clone(),
            settings: json!({
                "skills":false,"lince_tools":false,"project_guidance":false,
                "disabled_tools":["run_command","write_file"],
            }),
        })
        .await
        .unwrap();
    assert_eq!(result.context_settings["inherited"], false);
    let opened = host
        .handle(Request::OpenTools {
            record: record.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(opened.tool_connections.len(), 1);
    assert_eq!(opened.tool_connections[0].thread, thread);
    let before = host.session_instructions(&record, &thread).await.unwrap();
    host.send(&thread, "create a file").await.unwrap();
    wait(&host).await;
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.txt")).unwrap(),
        "Hello from Fiote"
    );
    let context = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    let names = context["tools"].as_array().unwrap();
    assert!(names.iter().any(|name| name == "create_file"));
    for name in [
        "lince_action",
        "lince_describe",
        "lince_message",
        "fiote_skills",
        "lince_workspace",
        "run_command",
        "write_file",
    ] {
        assert!(!names.iter().any(|shown| shown == name));
    }
    assert_eq!(context["system"], before);
    assert!(!context.to_string().contains("Do not include this rule"));
    assert_eq!(context["bytes"]["system"], before.len());
    assert!(context["bytes"]["calls"].as_u64().unwrap() > 0);
    assert!(context["bytes"]["results"].as_u64().unwrap() > 0);
    assert_eq!(script.observed.lock().unwrap().len(), 2);
    let default = host
        .handle(Request::ContextSettings {
            record: record.clone(),
            settings: json!(null),
        })
        .await
        .unwrap();
    assert_eq!(default.context_settings["inherited"], true);
    assert_eq!(default.context_settings["settings"]["skills"], true);
    assert!(default.tool_connections.is_empty());
    assert_eq!(
        host.session_instructions(&record, &thread).await.unwrap(),
        before
    );
}
