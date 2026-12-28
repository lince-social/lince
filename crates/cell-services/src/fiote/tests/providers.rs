use super::*;
use fiote::config::{AccountState, ModelChoice};
use fiote::connection::{Connection, Profile, Request as ConnectionRequest};

#[tokio::test]
async fn native_renewal_after_a_day_offline_survives_reopening_the_account() {
    use fiote::communication::auth::{Account, Auth, Session};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("credentials");
    let slot = "offline-account";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let open = || Session {
        auth: Auth::at(&endpoint).unwrap(),
        store: Arc::new(credentials::Credential {
            store: Arc::new(credentials::Store::new(directory.clone())),
            slot: slot.into(),
        }),
        lock: Default::default(),
    };
    let saved = Account {
        client_id: "oaiapp_fixture".into(),
        subject: "same-person".into(),
        host_id: "same-device".into(),
        email: None,
        access_token: Secret("expired".into()),
        refresh_token: Secret("saved-refresh".into()),
        id_token: Secret::default(),
        scopes: vec!["chatgpt.tokens.use.direct".into()],
        expires_at: nucleus::operation::now_ms() / 1000 - 86400,
    };
    credentials::Store::new(directory.clone())
        .put(slot.into(), saved.encode().unwrap())
        .await
        .unwrap();
    let server = async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !String::from_utf8_lossy(&bytes).contains("resource=") {
            assert!(bytes.len() < 8192);
            assert_ne!(socket.read_buf(&mut bytes).await.unwrap(), 0);
        }
        let request = String::from_utf8(bytes).unwrap();
        assert!(request.starts_with("POST /api/accounts/oauth/token "));
        assert!(request.contains("refresh_token=saved-refresh"));
        let reply = json!({
            "access_token":"renewed", "refresh_token":"rotated",
            "expires_in":3600, "token_type":"Bearer"
        })
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    };
    let (first, second) = (open(), open());
    let ((), a, b) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(server, first.token(), second.token())
    })
    .await
    .unwrap();
    assert_eq!(a.unwrap().0, "renewed");
    assert_eq!(b.unwrap().0, "renewed");
    drop((first, second));
    let reopened = open();
    assert_eq!(reopened.token().await.unwrap().0, "renewed");
    let current = Account::decode(&reopened.store.read().await.unwrap()).unwrap();
    assert_eq!(current.refresh_token.0, "rotated");
    assert_eq!(current.subject, saved.subject);
}

async fn configure(host: &Host, record: &str, settings: Settings) -> Status {
    host.handle(Request::Configure {
        record: record.into(),
        settings,
        api_key: None,
    })
    .await
    .unwrap()
}

async fn connections(host: &Host, record: &str, request: ConnectionRequest) -> Status {
    host.handle(Request::Connections {
        record: record.into(),
        request,
    })
    .await
    .unwrap()
}

async fn select_work(host: &Host, record: &str) -> Settings {
    let settings = host.load(record).unwrap().unwrap().settings;
    connections(
        host,
        record,
        ConnectionRequest::Save {
            profile: Profile {
                id: "work".into(),
                name: "Work key".into(),
                connection: Connection::Model {
                    settings: settings.clone(),
                },
            },
        },
    )
    .await;
    let status = connections(
        host,
        record,
        ConnectionRequest::Select {
            id: "work".into(),
            api_key: None,
        },
    )
    .await;
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    settings
}

fn selected_model(host: &Host, record: &str) -> (Option<String>, String) {
    let profiles = host.profiles(record).unwrap();
    let model = profiles
        .entries
        .iter()
        .find(|profile| Some(&profile.id) == profiles.selected.as_ref())
        .map(|profile| match &profile.connection {
            Connection::Model { settings } => settings.model.clone(),
            _ => panic!("a model connection"),
        })
        .unwrap_or_default();
    (profiles.selected, model)
}

async fn create_fiote(host: &Host, name: &str) -> String {
    let record = host
        .engine
        .act(
            Action::CreateAgent {
                head: name.into(),
                operated_by: None,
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
    record
}

#[tokio::test]
async fn a_disabled_fiote_stores_every_typed_setting_and_reads_it_back() {
    let (host, _, _root, record, _) = fixture(false).await;
    let mut settings = host.load(&record).unwrap().unwrap().settings;
    settings.enabled = false;
    settings.model = "gpt-6.3-astra".into();
    settings.reasoning = Some("high".into());
    settings.fast = true;
    settings.context_budget_bytes = Some(65_536);
    let status = configure(&host, &record, settings.clone()).await;
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    assert!(!status.settings.enabled);
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let stored = reopened.load(&record).unwrap().unwrap().settings;
    assert!(!stored.enabled);
    assert_eq!(stored.model, "gpt-6.3-astra");
    assert_eq!(stored.reasoning.as_deref(), Some("high"));
    assert!(stored.fast);
    assert_eq!(stored.context_budget_bytes, Some(65_536));
    let roster = reopened.dashboard_status(&record).await.unwrap();
    let dashboard = roster
        .fiotes
        .iter()
        .find(|f| f.record == record)
        .and_then(|f| f.dashboard.as_ref())
        .unwrap();
    assert_eq!(dashboard.model.as_deref(), Some("gpt-6.3-astra"));
    assert_eq!(dashboard.reasoning.as_deref(), Some("high"));
    assert!(dashboard.fast);
    settings.enabled = true;
    let status = host
        .handle(Request::Configure {
            record: record.clone(),
            settings,
            api_key: Some(Secret(String::new())),
        })
        .await
        .unwrap();
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    assert!(status.settings.enabled && status.has_key);
    assert_eq!(status.settings.model, "gpt-6.3-astra");
    assert_eq!(
        host.credentials
            .key(&credentials::slot(&status.settings))
            .await
            .unwrap()
            .unwrap()
            .0,
        "secret-test-value"
    );
}

#[tokio::test]
async fn turning_a_fiote_off_and_on_keeps_its_connection_and_edits() {
    let (host, _, _root, record, _) = fixture(false).await;
    let mut settings = select_work(&host, &record).await;
    settings.enabled = false;
    settings.model = "typed-while-off".into();
    let status = configure(&host, &record, settings.clone()).await;
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    let (selected, model) = selected_model(&host, &record);
    assert_eq!(selected.as_deref(), Some("work"));
    assert_eq!(model, "typed-while-off");
    settings.enabled = true;
    let status = configure(&host, &record, settings).await;
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    assert_eq!(
        status.connections.profiles.selected.as_deref(),
        Some("work")
    );
    let stored = host.load(&record).unwrap().unwrap().settings;
    assert!(stored.enabled);
    assert_eq!(stored.model, "typed-while-off");
}

#[tokio::test]
async fn the_connection_in_use_can_be_edited_and_the_fiote_takes_the_edit() {
    let (host, _, _root, record, _) = fixture(false).await;
    let mut settings = select_work(&host, &record).await;
    let mut off = settings.clone();
    off.enabled = false;
    configure(&host, &record, off).await;
    settings.model = "edited-model".into();
    let status = connections(
        &host,
        &record,
        ConnectionRequest::Save {
            profile: Profile {
                id: "work".into(),
                name: "Work key".into(),
                connection: Connection::Model { settings },
            },
        },
    )
    .await;
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    let stored = host.load(&record).unwrap().unwrap().settings;
    assert_eq!(stored.model, "edited-model");
    assert!(
        !stored.enabled,
        "editing the connection keeps the Fiote off"
    );
    let (selected, model) = selected_model(&host, &record);
    assert_eq!(selected.as_deref(), Some("work"));
    assert_eq!(model, "edited-model");
}

#[tokio::test]
async fn configuring_during_a_reply_is_accepted_and_the_reply_keeps_running() {
    let (host, script, _root, record, thread) = fixture(true).await;
    host.send(&thread, "hello").await.unwrap().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while script.observed.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut settings = host.load(&record).unwrap().unwrap().settings;
    settings.model = "next-reply-model".into();
    settings.enabled = false;
    let status = configure(&host, &record, settings).await;
    assert_eq!(
        status.saved.as_deref(),
        Some("Saved. Applies from the next reply.")
    );
    assert_eq!(status.running, vec![thread.clone()]);
    assert_eq!(
        host.load(&record).unwrap().unwrap().settings.model,
        "next-reply-model"
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(
        host.status(&record).await.unwrap().running,
        vec![thread.clone()]
    );
    host.handle(Request::Stop {
        thread: thread.clone(),
    })
    .await
    .unwrap();
    wait(&host).await;
    assert!(
        rows(&host, &thread)
            .await
            .iter()
            .any(|row| row.body.contains("Stopped by you"))
    );
}

#[tokio::test]
async fn a_second_fiote_uses_a_signed_in_account_without_signing_in_again() {
    let (host, _, _root, record, _) = fixture(false).await;
    let second = create_fiote(&host, "Research").await;
    let accounts = host.accounts().await.unwrap();
    let account = accounts
        .iter()
        .find(|account| account.used_by.contains(&record))
        .unwrap()
        .clone();
    assert_eq!(account.route, "model");
    assert_eq!(account.state, AccountState::Ready);
    assert!(!account.id.contains("secret") && !account.hint.contains("secret"));
    let status = host
        .handle(Request::UseAccount {
            record: second.clone(),
            account: account.id.clone(),
            model: String::new(),
        })
        .await
        .unwrap();
    let saved = status.saved.unwrap();
    assert!(saved.starts_with("Saved: test-model with "), "{saved}");
    assert!(status.settings.enabled && status.has_key);
    let models: Vec<_> = status
        .accounts
        .iter()
        .filter(|account| account.route == "model")
        .collect();
    assert_eq!(models.len(), 1, "{models:?}");
    let mut used_by = models[0].used_by.clone();
    used_by.sort();
    let mut expected = vec![record.clone(), second.clone()];
    expected.sort();
    assert_eq!(used_by, expected);
    let config = host.load(&second).unwrap().unwrap();
    assert_eq!(credentials::slot(&config.settings), account.id);
    assert!(config.settings.directory.as_os_str().is_empty());
    assert_eq!(
        host.credentials.key(&account.id).await.unwrap().unwrap().0,
        "secret-test-value"
    );
    let profiles = host.profiles(&second).unwrap();
    let selected = profiles.selected.clone().unwrap();
    assert!(
        profiles
            .entries
            .iter()
            .any(|profile| profile.id == selected
                && matches!(&profile.connection, Connection::Model { settings } if settings.model == "test-model"))
    );
    assert!(
        host.handle(Request::UseAccount {
            record: second,
            account: "missing:account".into(),
            model: String::new(),
        })
        .await
        .is_err()
    );
}

#[tokio::test]
async fn starred_models_and_the_default_stay_after_reopening() {
    let (host, _, _root, record, _) = fixture(false).await;
    let id = host
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .find(|account| account.used_by.contains(&record))
        .unwrap()
        .id;
    for (model, default) in [("test-model", true), ("other-model", false)] {
        host.handle(Request::AccountModel {
            account: id.clone(),
            model: model.into(),
            favorite: Some(true),
            default,
        })
        .await
        .unwrap();
    }
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let account = reopened
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .find(|account| account.id == id)
        .unwrap();
    assert_eq!(account.favorites, ["test-model", "other-model"]);
    assert_eq!(account.default_model.as_deref(), Some("test-model"));
    let status = reopened
        .handle(Request::AccountModel {
            account: id.clone(),
            model: "other-model".into(),
            favorite: Some(false),
            default: false,
        })
        .await
        .unwrap();
    let account = status
        .accounts
        .iter()
        .find(|account| account.id == id)
        .unwrap();
    assert_eq!(account.favorites, ["test-model"]);
    assert_eq!(account.default_model.as_deref(), Some("test-model"));
    let third = create_fiote(&reopened, "Third").await;
    let saved = reopened.use_account(&third, &id, "").await.unwrap();
    assert!(saved.starts_with("Saved: test-model with "), "{saved}");
    for op in store::sync_ops::all_by_hlc(&host.engine.store.pool)
        .await
        .unwrap()
    {
        assert!(!op.value.unwrap_or_default().contains("other-model"));
    }
    assert!(
        reopened
            .handle(Request::AccountModel {
                account: "missing:account".into(),
                model: "test-model".into(),
                favorite: Some(true),
                default: false,
            })
            .await
            .is_err()
    );
}

#[tokio::test]
async fn stop_all_closes_outside_access_and_keeps_accounts_signed_in() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let status = host
        .handle(Request::OpenTools {
            record: record.clone(),
            thread,
        })
        .await
        .unwrap();
    assert_eq!(status.tool_connections.len(), 1);
    let status = host.handle(Request::StopAll).await.unwrap();
    let account = status
        .accounts
        .iter()
        .find(|account| account.used_by.contains(&record))
        .unwrap();
    assert_eq!(account.state, AccountState::Ready);
    let status = host.status(&record).await.unwrap();
    assert!(status.tool_connections.is_empty());
    assert!(status.has_key && status.settings.enabled);
}

#[test]
fn another_model_keeps_the_thinking_speed_and_context_it_can_take() {
    let mut settings = Settings {
        reasoning: Some("high".into()),
        fast: true,
        context_budget_bytes: Some(262_144),
        ..Default::default()
    };
    let roomy = ModelChoice {
        id: "roomy".into(),
        name: "Roomy".into(),
        reasoning: vec!["low".into(), "high".into()],
        fast: true,
        context_bytes: Some(393_216),
        ..Default::default()
    };
    assert!(accounts::fit_model(&mut settings, &roomy, true).is_empty());
    assert_eq!(settings.reasoning.as_deref(), Some("high"));
    assert!(settings.fast);
    assert_eq!(settings.context_budget_bytes, Some(262_144));
    let small = ModelChoice {
        id: "small".into(),
        name: "Small".into(),
        reasoning: vec!["low".into()],
        fast: false,
        context_bytes: Some(98_304),
        ..Default::default()
    };
    let mut automatic = Settings::default();
    assert!(accounts::fit_model(&mut automatic, &small, true).is_empty());
    assert_eq!(automatic.context_budget_bytes, None);
    let notes = accounts::fit_model(&mut settings, &small, true);
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes[0].starts_with("Thinking is now Automatic"));
    assert_eq!(settings.reasoning, None);
    assert!(!settings.fast);
    assert_eq!(settings.context_budget_bytes, Some(98_304));
    let mut settings = Settings {
        reasoning: Some("medium".into()),
        fast: true,
        ..Default::default()
    };
    let unknown = ModelChoice {
        id: "listed".into(),
        ..Default::default()
    };
    assert!(accounts::fit_model(&mut settings, &unknown, false).is_empty());
    assert_eq!(settings.reasoning.as_deref(), Some("medium"));
    assert!(settings.fast);
    assert_eq!(settings.context_budget_bytes, None);
}

async fn named_endpoint() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    let mut chunk = [0; 4096];
                    match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => bytes.extend_from_slice(&chunk[..read]),
                    }
                }
                let (status, body) = if bytes.starts_with(b"GET /v1/models ") {
                    (
                        "200 OK",
                        r#"{"object":"list","data":[{"id":"brisk-1","object":"model","name":"Scripted Brisk"},{"id":"careful-2","object":"model","display_name":"Scripted Careful"},{"id":"plain-3","object":"model"}]}"#,
                    )
                } else if bytes.starts_with(b"GET /api/tags ") {
                    ("200 OK", r#"{"models":[]}"#)
                } else if bytes.starts_with(b"POST /v1/chat/completions ") {
                    (
                        "400 Bad Request",
                        r#"{"error":{"code":"model_not_found","message":"Unknown model private-name."}}"#,
                    )
                } else {
                    ("404 Not Found", r#"{"error":"not_found"}"#)
                };
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    format!("http://{address}/v1/")
}

fn endpoint_label(endpoint: &str) -> String {
    format!(
        "Custom endpoint · {}",
        endpoint
            .trim_start_matches("http://")
            .trim_end_matches("/v1/")
    )
}

async fn connect(host: &Host, record: &str, endpoint: &str) -> Status {
    host.handle(Request::Connect {
        record: record.into(),
        provider: "openai".into(),
        auth_method: "none".into(),
        endpoint: endpoint.into(),
        api_key: None,
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn cleared_context_limit_tracks_the_selected_model_without_persisting_its_capacity() {
    let (host, _, _root, record, _) = fixture(false).await;
    let status = connect(&host, &record, &named_endpoint().await).await;
    let mut settings = status.settings;
    let stored = host.profile_status(&record).await.unwrap();
    let profile = stored
        .profiles
        .entries
        .iter()
        .find(|p| Some(&p.id) == stored.profiles.selected.as_ref())
        .unwrap();
    let mut catalog = stored.check.unwrap();
    for capacity in [98_304, 65_536] {
        for model in catalog.settings["models"].as_array_mut().unwrap() {
            model["context_budget_bytes"] = json!(capacity);
        }
        host.save_profile_check(&record, profile, &catalog).unwrap();
        settings.context_budget_bytes = Some(32_768);
        settings = configure(&host, &record, settings).await.settings;
        host.apply_model_budget(&mut settings).await;
        assert_eq!(settings.context_budget_bytes, Some(32_768));
        settings.context_budget_bytes = None;
        settings = configure(&host, &record, settings).await.settings;
        assert_eq!(settings.context_budget_bytes, None);
        host.apply_model_budget(&mut settings).await;
        assert_eq!(settings.context_budget_bytes, Some(capacity));
        assert_eq!(
            host.load(&record)
                .unwrap()
                .unwrap()
                .settings
                .context_budget_bytes,
            None
        );
    }
}

#[tokio::test]
async fn replacing_a_key_on_an_unused_account_preserves_the_active_connection() {
    let (host, _, _root, record, _) = fixture(false).await;
    let work = select_work(&host, &record).await;
    let slot = credentials::slot(&work);
    let endpoint = named_endpoint().await;
    let active = connect(&host, &record, &endpoint).await;
    let (id, model) = selected_model(&host, &record);
    let id = id.unwrap();
    assert_ne!(id, "work");
    let local = credentials::slot(&active.settings);
    let replace = |profile: &str, account: &str, key: &str| Request::Connections {
        record: record.clone(),
        request: ConnectionRequest::ReplaceKey {
            id: profile.into(),
            account: account.into(),
            api_key: Secret(key.into()),
        },
    };
    for request in [
        replace("work", &local, "wrong account"),
        replace(&id, &local, "keyless"),
        replace("work", &slot, " "),
    ] {
        assert!(host.handle(request).await.is_err());
    }
    assert!(host.credentials.key(&local).await.unwrap().is_none());
    assert_eq!(
        host.credentials.key(&slot).await.unwrap().unwrap().0,
        "secret-test-value"
    );
    let result = host
        .handle(replace("work", &slot, "replacement"))
        .await
        .unwrap();
    assert_eq!(result.saved.as_deref(), Some("Key replaced."));
    assert_eq!(result.settings.endpoint, endpoint);
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_eq!(selected_model(&reopened, &record), (Some(id), model));
    assert_eq!(
        reopened.credentials.key(&slot).await.unwrap().unwrap().0,
        "replacement"
    );
}

#[tokio::test]
async fn two_endpoints_keep_their_own_catalogs_through_checks_switches_and_restart() {
    let (host, _, _root, record, _) = fixture(false).await;
    let a = named_endpoint().await;
    let b = named_endpoint().await;
    let first = connect(&host, &record, &a).await;
    let first_profile = first.connections.profiles.selected.unwrap();
    let second = connect(&host, &record, &b).await;
    let second_profile = second.connections.profiles.selected.unwrap();
    assert_ne!(first_profile, second_profile);
    let lookup = |list: &[fiote::config::Account], endpoint: &str| {
        let account = list.iter().find(|a| a.endpoint == endpoint).unwrap();
        assert_eq!(account.models.len(), 3, "{endpoint}");
        assert_eq!(account.models[1].name, "Scripted Careful");
        account.clone()
    };
    let blue = lookup(&second.accounts, &a);
    let green = lookup(&second.accounts, &b);
    assert_ne!(blue.id, green.id);
    assert!(blue.used_by.is_empty());
    assert_eq!(blue.connection_record.as_ref(), Some(&record));
    assert_eq!(green.used_by, [record.clone()]);

    let checked = connections(
        &host,
        &record,
        ConnectionRequest::Check {
            id: first_profile.clone(),
        },
    )
    .await;
    assert_eq!(checked.connections.check.unwrap().profile, first_profile);
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let accounts = reopened.accounts().await.unwrap();
    let unchanged = lookup(&accounts, &b);
    assert_eq!(unchanged.checked_at, green.checked_at);
    assert_eq!(unchanged.used_by, [record.clone()]);
    assert_eq!(lookup(&accounts, &a).id, blue.id);
    assert_eq!(
        reopened
            .profile_status(&record)
            .await
            .unwrap()
            .check
            .unwrap()
            .profile,
        second_profile
    );

    let tested = connections(
        &reopened,
        &record,
        ConnectionRequest::Test {
            id: first_profile.clone(),
        },
    )
    .await;
    let result = tested.connections.check.unwrap();
    assert_eq!(result.profile, first_profile);
    assert!(!result.ready);
    assert!(result.detail.contains("Choose another model"), "{result:?}");
    assert!(!result.detail.contains("private-name"));
    assert_eq!(
        tested.connections.profiles.selected.as_ref(),
        Some(&second_profile)
    );
    let accounts = reopened.accounts().await.unwrap();
    assert_eq!(lookup(&accounts, &a).id, blue.id);
    assert_eq!(lookup(&accounts, &a).state, AccountState::Ready);
    assert_eq!(lookup(&accounts, &b).checked_at, green.checked_at);

    for account in [&blue, &green] {
        let saved = reopened
            .use_account(&record, &account.id, "careful-2")
            .await
            .unwrap();
        assert!(saved.starts_with("Saved: Scripted Careful"), "{saved}");
        let stored = reopened.load(&record).unwrap().unwrap().settings;
        assert_eq!(stored.endpoint, account.endpoint);
        assert_eq!(stored.model, "careful-2");
        assert_eq!(
            lookup(&reopened.accounts().await.unwrap(), &account.endpoint).used_by,
            [record.clone()]
        );
    }
    connections(
        &reopened,
        &record,
        ConnectionRequest::Remove { id: first_profile },
    )
    .await;
    let accounts = reopened.accounts().await.unwrap();
    assert!(!accounts.iter().any(|account| account.id == blue.id));
    assert_eq!(lookup(&accounts, &b).checked_at, green.checked_at);
}

#[tokio::test]
async fn replacing_the_default_does_not_reset_an_older_threads_model() {
    let (host, _, _root, record, original) = fixture(false).await;
    let first = named_endpoint().await;
    let second = named_endpoint().await;
    let status = connect(&host, &record, &first).await;
    let saved = status
        .accounts
        .iter()
        .find(|a| a.endpoint == first)
        .unwrap();
    host.use_account(&record, &saved.id, "careful-2")
        .await
        .unwrap();
    let pinned = host.own_choice(&record).unwrap().unwrap();
    host.thread_choose(&original, pinned).await.unwrap();
    let status = connect(&host, &record, &second).await;
    let replacement = status
        .accounts
        .iter()
        .find(|a| a.endpoint == second)
        .unwrap();
    host.use_account(&record, &replacement.id, "brisk-1")
        .await
        .unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let new_thread = reopened
        .handle(Request::NewThread {
            source: None,
            title: "Fresh".into(),
            recipients: vec![threads::always(&record)],
            choices: vec![],
        })
        .await
        .unwrap()
        .opened_thread
        .unwrap();
    let mut config = reopened.load(&record).unwrap().unwrap();
    reopened
        .apply_thread_choice(&new_thread, &record, &mut config)
        .await
        .unwrap();
    assert_eq!(config.settings.endpoint, second);
    assert_eq!(config.settings.model, "brisk-1");
    reopened
        .apply_thread_choice(&original, &record, &mut config)
        .await
        .unwrap();
    assert_eq!(config.settings.endpoint, first);
    assert_eq!(config.settings.model, "careful-2");
}

#[tokio::test]
async fn editing_a_connection_cannot_lend_one_server_anothers_catalog() {
    let (host, _, _root, record, _) = fixture(false).await;
    let a = named_endpoint().await;
    let b = named_endpoint().await;
    let first = connect(&host, &record, &a).await;
    let mut profile = first
        .connections
        .profiles
        .entries
        .into_iter()
        .next()
        .unwrap();
    assert!(first.connections.check.is_some());
    let Connection::Model { settings } = &mut profile.connection else {
        panic!("Expected a model connection");
    };
    settings.endpoint = b.clone();
    let changed = connections(&host, &record, ConnectionRequest::Save { profile }).await;
    assert!(changed.connections.check.is_none());
    let accounts = host.accounts().await.unwrap();
    let account = accounts
        .iter()
        .find(|account| account.endpoint == b)
        .unwrap();
    assert!(account.checked_at.is_none());
    assert!(account.models.is_empty());
}

#[tokio::test]
async fn connecting_an_endpoint_needs_no_model_and_keeps_the_fiote_on() {
    let (host, _, _root, record, _) = fixture(false).await;
    let own = host
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .find(|account| account.used_by.contains(&record))
        .unwrap();
    assert!(
        !own.provider_label.starts_with("Custom endpoint"),
        "{own:?}"
    );
    let endpoint = named_endpoint().await;
    let label = endpoint_label(&endpoint);
    let status = connect(&host, &record, &endpoint).await;
    assert_eq!(
        status.saved.as_deref(),
        Some(format!("Saved: Scripted Brisk with {label}.").as_str())
    );
    assert!(status.settings.enabled);
    assert_eq!(status.settings.model, "brisk-1");
    assert_eq!(status.settings.endpoint, endpoint);
    let account = status
        .accounts
        .iter()
        .find(|account| account.provider_label == label)
        .unwrap_or_else(|| panic!("{label} in {:?}", status.accounts));
    assert_eq!(account.provider, "openai");
    assert_eq!(account.hint, "");
    assert_eq!(account.used_by, [record.clone()]);
    assert_eq!(account.state, AccountState::Ready);
    let named: Vec<(&str, &str)> = account
        .models
        .iter()
        .map(|model| (model.id.as_str(), model.name.as_str()))
        .collect();
    assert_eq!(
        named,
        [
            ("brisk-1", "Scripted Brisk"),
            ("careful-2", "Scripted Careful"),
            ("plain-3", "plain-3")
        ]
    );
    let profiles = host.profiles(&record).unwrap();
    let selected = profiles
        .entries
        .iter()
        .find(|profile| Some(&profile.id) == profiles.selected.as_ref())
        .unwrap();
    assert_eq!(selected.name, label);
    let checked = connections(
        &host,
        &record,
        ConnectionRequest::Check {
            id: selected.id.clone(),
        },
    )
    .await;
    let check = checked.connections.check.unwrap();
    assert!(check.ready, "{}", check.detail);
    let second = create_fiote(&host, "Development").await;
    let status = connect(&host, &second, &endpoint).await;
    assert_eq!(
        status.saved.as_deref(),
        Some(format!("Saved: Scripted Brisk with {label}.").as_str())
    );
    assert!(status.settings.enabled);
    let mut off = status.settings.clone();
    off.enabled = false;
    configure(&host, &second, off).await;
    let status = connect(&host, &second, &endpoint).await;
    assert!(
        status
            .saved
            .unwrap()
            .starts_with("Saved: Scripted Brisk with ")
    );
    assert!(!status.settings.enabled);
    let listed: Vec<_> = status
        .accounts
        .iter()
        .filter(|account| account.provider_label == label)
        .collect();
    assert_eq!(listed.len(), 1, "{listed:?}");
}

#[tokio::test]
async fn a_removed_default_does_not_replace_a_listed_model_or_an_explicit_choice() {
    let (host, _, _root, record, _) = fixture(false).await;
    let endpoint = named_endpoint().await;
    let status = connect(&host, &record, &endpoint).await;
    let account = status
        .accounts
        .iter()
        .find(|a| a.endpoint == endpoint)
        .unwrap();
    host.handle(Request::AccountModel {
        account: account.id.clone(),
        model: "plain-3".into(),
        favorite: None,
        default: true,
    })
    .await
    .unwrap();
    let stored = host.profile_status(&record).await.unwrap();
    let profile = stored
        .profiles
        .entries
        .iter()
        .find(|p| Some(&p.id) == stored.profiles.selected.as_ref())
        .unwrap();
    let mut catalog = stored.check.unwrap();
    catalog.settings["models"]
        .as_array_mut()
        .unwrap()
        .retain(|m| m["id"] != "plain-3");
    host.save_profile_check(&record, profile, &catalog).unwrap();
    let refreshed = host
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.id == account.id)
        .unwrap();
    assert_eq!(refreshed.default_model, None);
    assert!(
        host.account_model(&account.id, "plain-3", None, true)
            .await
            .is_err()
    );
    let another = create_fiote(&host, "Design review").await;
    host.use_account(&another, &account.id, "").await.unwrap();
    assert_eq!(selected_model(&host, &another).1, "brisk-1");
    host.use_account(&another, &account.id, "careful-2")
        .await
        .unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_eq!(selected_model(&reopened, &another).1, "careful-2");
    assert_eq!(
        reopened.load(&another).unwrap().unwrap().settings.model,
        "careful-2"
    );
}

#[tokio::test]
async fn an_empty_catalog_requires_a_fresh_choice_instead_of_reviving_a_retired_model() {
    let (host, _, _root, record, _) = fixture(false).await;
    let endpoint = named_endpoint().await;
    let status = connect(&host, &record, &endpoint).await;
    let id = &status
        .accounts
        .iter()
        .find(|a| a.endpoint == endpoint)
        .unwrap()
        .id;
    host.account_model(id, "careful-2", None, true)
        .await
        .unwrap();
    let stored = host.profile_status(&record).await.unwrap();
    let profile = stored
        .profiles
        .entries
        .iter()
        .find(|p| Some(&p.id) == stored.profiles.selected.as_ref())
        .unwrap();
    let mut catalog = stored.check.unwrap();
    catalog.settings["models"] = json!([]);
    host.save_profile_check(&record, profile, &catalog).unwrap();
    let another = create_fiote(&host, "Empty catalog").await;
    let before = selected_model(&host, &another);
    for target in [&record, &another] {
        let error = host.use_account(target, id, "").await.unwrap_err();
        assert!(error.contains("enter a model identifier"), "{error}");
    }
    assert_eq!(selected_model(&host, &record).1, "brisk-1");
    assert_eq!(selected_model(&host, &another), before);
    host.account_model(id, "manual-4", None, true)
        .await
        .unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    reopened.use_account(&another, id, "").await.unwrap();
    assert_eq!(selected_model(&reopened, &another).1, "manual-4");
    assert_eq!(selected_model(&reopened, &record).1, "brisk-1");
}

#[tokio::test]
async fn an_empty_ollama_lists_no_choices_and_does_not_replace_the_working_model() {
    let (host, _, _root, record, _) = fixture(false).await;
    let before = selected_model(&host, &record);
    let endpoint = named_endpoint().await;
    let status = host
        .handle(Request::Connect {
            record: record.clone(),
            provider: "ollama".into(),
            auth_method: "default".into(),
            endpoint: endpoint.trim_end_matches("v1/").into(),
            api_key: None,
        })
        .await
        .unwrap();
    let saved = status.saved.unwrap();
    assert!(saved.contains("Ollama is running but has no models"));
    assert!(saved.contains("Install a model") && saved.contains("Connect again"));
    let account = status
        .accounts
        .iter()
        .find(|a| a.provider_label.starts_with("Ollama"))
        .unwrap();
    assert!(account.models.is_empty() && account.used_by.is_empty());
    assert_eq!(status.settings.model, "test-model");
    assert_eq!(selected_model(&host, &record), before);
}

#[tokio::test]
async fn an_endpoint_that_lists_no_models_is_kept_and_the_fiote_keeps_its_model() {
    let (host, _, _root, record, _) = fixture(false).await;
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1/", closed.local_addr().unwrap());
    drop(closed);
    let label = endpoint_label(&endpoint);
    let status = connect(&host, &record, &endpoint).await;
    let saved = status.saved.unwrap();
    assert!(
        saved.starts_with(&format!(
            "{label} is kept, but its models could not be listed: "
        )),
        "{saved}"
    );
    assert!(status.settings.enabled);
    assert_eq!(status.settings.model, "test-model");
    let account = status
        .accounts
        .iter()
        .find(|account| account.provider_label == label)
        .unwrap();
    assert!(account.used_by.is_empty() && account.models.is_empty());
    assert!(
        host.profile_status(&record)
            .await
            .unwrap()
            .profiles
            .entries
            .iter()
            .any(|profile| profile.name == label)
    );
}

#[tokio::test]
async fn refusals_read_without_the_engine_prefix() {
    let (host, _, _root, record, _) = fixture(false).await;
    let error = host
        .handle(Request::Configure {
            record,
            settings: Settings {
                enabled: true,
                provider: fiote::config::ProviderKind("openai".into()),
                ..Default::default()
            },
            api_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(error, "Enter a model name.");
    let error = host.send("not-a-thread", "Hello").await.unwrap_err();
    assert_eq!(error, "Choose a valid thread identifier.");
    assert_eq!(
        words(engine::EngineError::Consequence("It stopped.".into())),
        "It stopped."
    );
    assert_eq!(
        words(engine::EngineError::Forbidden(
            "Choose an active Person".into()
        )),
        "Choose an active Person"
    );
    assert_eq!(
        words(engine::EngineError::UnknownRecord("r-1".into())),
        "unknown record `r-1`"
    );
}

#[tokio::test]
async fn the_fiotes_list_names_each_parent_and_whether_it_is_on() {
    let (host, _, _root, record, _) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let listed = |status: &Status, record: &str| {
        status
            .fiotes
            .iter()
            .find(|choice| choice.record == record)
            .cloned()
            .unwrap()
    };
    let status = host
        .handle(Request::InspectDashboard {
            record: record.clone(),
        })
        .await
        .unwrap();
    let choice = listed(&status, &record);
    assert_eq!(choice.parent.as_deref(), Some(parent.as_str()));
    assert!(choice.dashboard.unwrap().enabled);
    assert!(listed(&status, &parent).parent.as_deref() != Some(record.as_str()));
    let mut settings = host.load(&record).unwrap().unwrap().settings;
    settings.enabled = false;
    configure(&host, &record, settings).await;
    let status = host
        .handle(Request::InspectDashboard {
            record: record.clone(),
        })
        .await
        .unwrap();
    let dashboard = listed(&status, &record).dashboard.unwrap();
    assert!(!dashboard.enabled && !dashboard.ready);
    let wire = serde_json::to_value(listed(&status, &record)).unwrap();
    assert_eq!(wire["parent"], parent.as_str());
    assert_eq!(wire["dashboard"]["enabled"], false);
}

#[tokio::test]
async fn fiote_keeps_the_model_when_discovery_is_unsupported() {
    let (host, _, _root, record, _) = fixture(false).await;
    let base = named_endpoint().await;
    let endpoint = base.replace("/v1/", "/without-catalog/v1/");
    let status = connect(&host, &record, &endpoint).await;
    assert_eq!(status.settings.model, "test-model");
    let label = endpoint_label(&base);
    let account = status
        .accounts
        .iter()
        .find(|a| a.provider_label == label)
        .unwrap();
    assert!(account.models.is_empty());
    assert!(account.used_by.is_empty());
    assert!(!status.saved.unwrap().starts_with("Saved"));
}

#[tokio::test]
async fn refresh_keeps_the_last_good_list_and_manual_ids_separate_from_discovery() {
    let (host, _, _root, record, _) = fixture(false).await;
    let endpoint = named_endpoint().await;
    let status = connect(&host, &record, &endpoint).await;
    let account = status
        .accounts
        .into_iter()
        .find(|a| a.endpoint == endpoint)
        .unwrap();
    assert!(account.catalog_at.is_some());
    let id = account.id;
    host.handle(Request::AccountName {
        account: id.clone(),
        name: "  Work  ".into(),
    })
    .await
    .unwrap();
    host.handle(Request::ManualModel {
        account: id.clone(),
        model: "private-id".into(),
    })
    .await
    .unwrap();
    host.account_model(&id, "private-id", None, true)
        .await
        .unwrap();
    let stored = host.profile_status(&record).await.unwrap();
    let profile = stored
        .profiles
        .entries
        .iter()
        .find(|p| Some(&p.id) == stored.profiles.selected.as_ref())
        .unwrap();
    let mut failure = stored.check.unwrap();
    failure.ready = false;
    failure.detail = "Cannot connect to this account.".into();
    failure.settings = serde_json::Value::Null;
    host.retain_catalog(&id, &mut failure).await.unwrap();
    host.save_profile_check(&record, profile, &failure).unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let stale = reopened
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.id == id)
        .unwrap();
    assert!(stale.catalog_stale);
    assert_eq!(stale.catalog_at, account.catalog_at);
    assert_eq!(stale.models, account.models);
    assert_eq!(stale.nickname, "Work");
    assert_eq!(stale.manual_models, ["private-id"]);
    assert_eq!(stale.default_model.as_deref(), Some("private-id"));
    let other = named_endpoint().await;
    connect(&reopened, &record, &other).await;
    let before = selected_model(&reopened, &record);
    let refreshed = reopened
        .handle(Request::RefreshModels {
            account: id.clone(),
        })
        .await
        .unwrap();
    let live = refreshed.accounts.iter().find(|a| a.id == id).unwrap();
    assert_eq!(live.models, account.models);
    assert!(!live.catalog_stale);
    assert_eq!(live.manual_models, ["private-id"]);
    assert_eq!(selected_model(&reopened, &record), before);
    let other = refreshed
        .accounts
        .iter()
        .find(|a| a.endpoint == other)
        .unwrap();
    assert!(other.manual_models.is_empty() && other.nickname.is_empty());
}

#[tokio::test]
async fn chatgpt_repairs_target_saved_accounts_and_duplicate_subjects_do_not_create_rows() {
    let (host, _, _root, record, _) = fixture(false).await;
    let mut slots = Vec::new();
    for (suffix, email) in [
        ("first", "anna@example.org"),
        ("second", "alice@example.org"),
    ] {
        let mut settings = Settings {
            enabled: true,
            provider: fiote::config::ProviderKind(fiote::communication::auth::PROVIDER.into()),
            model: format!("{suffix}-model"),
            account: format!("host:{suffix}"),
            ..Default::default()
        };
        host.catalog.validate_account(&mut settings).unwrap();
        let key = fiote::communication::auth::Account {
            client_id: format!("oaiapp_{suffix}"),
            subject: suffix.into(),
            email: Some(email.into()),
            host_id: "fixture".into(),
            access_token: Secret("expired".into()),
            refresh_token: Secret::default(),
            id_token: Secret::default(),
            scopes: vec!["chatgpt.tokens.use.direct".into()],
            expires_at: 1,
        }
        .encode()
        .unwrap();
        let slot = credentials::slot(&settings);
        host.reject_duplicate_login(&slot, &key).await.unwrap();
        host.save_native_profile(&record, &settings).await.unwrap();
        host.credentials
            .put(slot.clone(), key.clone())
            .await
            .unwrap();
        assert!(host.reject_duplicate_login("new-slot", &key).await.is_err());
        slots.push(slot);
    }
    let rows = host
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .filter(|a| slots.contains(&a.id))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].hint, rows[1].hint);
    assert!(
        rows.iter()
            .all(|a| a.hint.starts_with("a…@example.org") && a.state == AccountState::SignInAgain)
    );
    let selected = selected_model(&host, &record);
    assert_eq!(selected.1, "second-model");
    let (owner, settings) = host.saved_model_account(&slots[0]).await.unwrap();
    assert_eq!(owner, record);
    assert_eq!(settings.model, "first-model");
    assert_eq!(credentials::slot(&settings), slots[0]);
    assert_eq!(selected_model(&host, &record), selected);
}
