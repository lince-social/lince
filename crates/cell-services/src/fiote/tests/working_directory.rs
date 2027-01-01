use super::*;

async fn set_directory(host: &Host, record: &str, directory: &Path) -> Status {
    host.handle(Request::WorkingDirectory {
        record: record.into(),
        directory: directory.into(),
    })
    .await
    .unwrap()
}

async fn child(host: &Host, parent: &str, title: &str) -> String {
    let record = host
        .engine
        .act(
            Action::CreateAgent {
                head: title.into(),
                operated_by: None,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.handle(Request::Behavior {
        record: record.clone(),
        prompt_parent: Some(parent.into()),
        run_assigned: false,
    })
    .await
    .unwrap();
    record
}

async fn assert_directory(host: &Host, record: &str, directory: &Path, source: &str) {
    let status = host.working_directory_status(record).await;
    assert_eq!(status.error, None);
    assert_eq!(status.effective, Some(directory.canonicalize().unwrap()));
    assert_eq!(status.source.as_deref(), Some(source));
}

#[tokio::test]
async fn working_directory_inheritance_cascades_overrides_and_survives_reopening() {
    let (host, _, root, record, _) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let grandchild = child(&host, &record, "Grandchild").await;
    let leaf = child(&host, &grandchild, "Leaf").await;
    let sibling = child(&host, &parent, "Sibling").await;
    let paths = ["first", "branch", "last", "leaf"].map(|name| {
        let path = root.path().join(name);
        std::fs::create_dir(&path).unwrap();
        path
    });
    set_directory(&host, &record, Path::new("")).await;
    let status = set_directory(&host, &parent, &paths[0]).await;
    assert!(!status.settings.enabled);
    assert!(!status.has_key);
    for uid in [&record, &grandchild, &leaf, &sibling] {
        assert_directory(&host, uid, &paths[0], &parent).await;
    }
    set_directory(&host, &record, &paths[1]).await;
    set_directory(&host, &grandchild, &paths[3]).await;
    set_directory(&host, &parent, &paths[2]).await;
    assert_directory(&host, &record, &paths[1], &record).await;
    assert_directory(&host, &grandchild, &paths[3], &grandchild).await;
    assert_directory(&host, &leaf, &paths[3], &grandchild).await;
    assert_directory(&host, &sibling, &paths[2], &parent).await;
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_directory(&reopened, &leaf, &paths[3], &grandchild).await;
    assert!(reopened.load(&leaf).unwrap().is_none());
    set_directory(&reopened, &record, Path::new("")).await;
    assert_directory(&reopened, &record, &paths[2], &parent).await;
    assert_directory(&reopened, &leaf, &paths[3], &grandchild).await;
    set_directory(&reopened, &grandchild, Path::new("")).await;
    assert_directory(&reopened, &leaf, &paths[2], &parent).await;
    assert!(
        reopened
            .load(&grandchild)
            .unwrap()
            .unwrap()
            .settings
            .directory
            .as_os_str()
            .is_empty()
    );
    set_directory(&reopened, &parent, Path::new("")).await;
    for uid in [&record, &grandchild, &leaf, &sibling] {
        assert!(
            reopened
                .effective_working_directory(uid)
                .await
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test]
async fn working_directory_native_turns_follow_parent_changes_in_the_same_conversation() {
    let (host, _, root, record, thread) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let first = root.path().join("first");
    let second = root.path().join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    set_directory(&host, &record, Path::new("")).await;
    set_directory(&host, &parent, &first).await;
    host.send(&thread, "create a file").await.unwrap().unwrap();
    wait(&host).await;
    set_directory(&host, &parent, &second).await;
    host.send(&thread, "create a file").await.unwrap().unwrap();
    wait(&host).await;
    for directory in [&first, &second] {
        assert_eq!(
            std::fs::read_to_string(directory.join("hello.txt")).unwrap(),
            "Hello from Fiote"
        );
    }
    assert!(!root.path().join("hello.txt").exists());
    assert!(
        host.load(&record)
            .unwrap()
            .unwrap()
            .settings
            .directory
            .as_os_str()
            .is_empty()
    );
}

#[tokio::test]
async fn working_directory_reparenting_updates_descendants() {
    let (host, _, root, record, _) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let grandchild = child(&host, &record, "Grandchild").await;
    let other = child(&host, &parent, "Other branch").await;
    let path = root.path().join("other");
    std::fs::create_dir(&path).unwrap();
    set_directory(&host, &parent, root.path()).await;
    set_directory(&host, &record, Path::new("")).await;
    set_directory(&host, &other, &path).await;
    host.handle(Request::Behavior {
        record: record.clone(),
        prompt_parent: Some(other.clone()),
        run_assigned: false,
    })
    .await
    .unwrap();
    assert_directory(&host, &record, &path, &other).await;
    assert_directory(&host, &grandchild, &path, &other).await;
    set_directory(&host, &record, root.path()).await;
    assert_directory(&host, &grandchild, root.path(), &record).await;
}

#[tokio::test]
async fn working_directory_missing_override_fails_without_falling_back_to_an_ancestor() {
    let (host, _, root, record, thread) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    set_directory(&host, &parent, root.path()).await;
    let path = root.path().join("removed");
    std::fs::create_dir(&path).unwrap();
    set_directory(&host, &record, &path).await;
    std::fs::remove_dir(&path).unwrap();
    let status = host.working_directory_status(&record).await;
    assert!(status.error.unwrap().contains(&record));
    assert!(status.effective.is_none());
    assert!(
        host.send(&thread, "create a file")
            .await
            .unwrap_err()
            .contains(&record)
    );
    assert!(!root.path().join("hello.txt").exists());
    set_directory(&host, &record, Path::new("")).await;
    assert_directory(&host, &record, root.path(), &parent).await;
    for invalid in [PathBuf::from("relative"), root.path().join("missing")] {
        assert!(
            host.handle(Request::WorkingDirectory {
                record: record.clone(),
                directory: invalid
            })
            .await
            .is_err()
        );
        assert_directory(&host, &record, root.path(), &parent).await;
    }
}

#[derive(Default)]
struct DelayedFile {
    ready: tokio::sync::Notify,
    proceed: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl Provider for DelayedFile {
    async fn complete(
        &self,
        _system: &str,
        messages: &[Message],
        _tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        if let Some(Message::Tool { result, .. }) = messages.last() {
            assert_eq!(result["ok"], true);
            return Ok(Reply {
                text: "File created.".into(),
                ..Default::default()
            });
        }
        self.ready.notify_one();
        self.proceed.notified().await;
        Ok(Reply {
            calls: vec![ToolCall {
                id: format!(
                    "delayed-file-{}",
                    messages
                        .iter()
                        .filter(|message| matches!(message, Message::Tool { .. }))
                        .count()
                        + 1
                ),
                name: "create_file".into(),
                arguments: json!({"path":"hello.txt", "content":"world"}),
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn working_directory_changes_preserve_running_turns_and_apply_to_future_turns() {
    let (mut host, _, root, record, thread) = fixture(false).await;
    let provider = Arc::new(DelayedFile::default());
    Arc::get_mut(&mut host).unwrap().provider = Some(provider.clone());
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    set_directory(&host, &record, Path::new("")).await;
    set_directory(&host, &parent, root.path()).await;
    host.send(&thread, "Hello").await.unwrap().unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        provider.ready.notified(),
    )
    .await
    .unwrap();
    let next = root.path().join("next");
    std::fs::create_dir(&next).unwrap();
    let status = set_directory(&host, &record, &next).await;
    assert_eq!(
        status.saved.as_deref(),
        Some("Saved. Applies from the next reply.")
    );
    set_directory(&host, &record, Path::new("")).await;
    set_directory(&host, &parent, &next).await;
    assert!(host.running.lock().await.in_thread(&thread));
    assert_directory(&host, &record, &next, &parent).await;
    provider.proceed.notify_one();
    wait(&host).await;
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.txt")).unwrap(),
        "world"
    );
    assert!(!next.join("hello.txt").exists());
    host.send(&thread, "Create another file")
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        provider.ready.notified(),
    )
    .await
    .unwrap();
    provider.proceed.notify_one();
    wait(&host).await;
    assert_eq!(
        std::fs::read_to_string(next.join("hello.txt")).unwrap(),
        "world"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn working_directory_activations_execute_commands_in_the_inherited_directory() {
    let (mut host, _, root, record, _) = fixture(false).await;
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(ActivationCommandProvider));
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let inherited = root.path().join("inherited");
    std::fs::create_dir(&inherited).unwrap();
    set_directory(&host, &record, Path::new("")).await;
    set_directory(&host, &parent, &inherited).await;
    host.handle(Request::Activate {
        record: record.clone(),
        value: "1".into(),
        request_id: "inherited-command".into(),
    })
    .await
    .unwrap();
    host.activation_tick().await.unwrap();
    wait(&host).await;
    host.activation_tick().await.unwrap();
    assert_eq!(
        host.engine.fiote_activations(&record).await.unwrap()[0].state,
        "finished"
    );
    assert_eq!(
        std::fs::read_to_string(inherited.join("Hello.txt")).unwrap(),
        "world"
    );
    assert!(!root.path().join("Hello.txt").exists());
}

#[tokio::test]
async fn working_directory_remote_sessions_cannot_change_local_execution_paths() {
    let (host, _, root, record, _) = fixture(false).await;
    let original = host.load(&record).unwrap().unwrap().settings.directory;
    let mut session = Session::new(
        host.engine.clone(),
        Arc::new(LaneHub::new()),
        "remote",
        None,
    )
    .with_fiote(host.clone());
    let response = session
        .handle(ClientMessage::Fiote {
            id: "directory".into(),
            request: Request::WorkingDirectory {
                record: record.clone(),
                directory: root.path().join("other"),
            },
        })
        .await;
    assert!(matches!(&response[0], ServerMessage::Error { .. }));
    let bypass = session
        .handle(ClientMessage::Fiote {
            id: "access".into(),
            request: Request::ProjectAccess {
                record: record.clone(),
                thread: None,
                directory: original.clone(),
                scope: ProjectScope::Unrestricted,
                confirmed: true,
            },
        })
        .await;
    assert!(matches!(&bypass[0], ServerMessage::Error { .. }));
    assert_eq!(
        host.working_directory_status(&record).await.scope,
        ProjectScope::Folder
    );
    assert_eq!(
        host.load(&record).unwrap().unwrap().settings.directory,
        original
    );
}

#[tokio::test]
#[ignore = "Requires LINCE_TEST_AGENT_BIN; uses the local login fixture"]
async fn agent_login_check_and_conversation_workflow_with_inherited_folder() {
    use ::fiote::connection::{Connection, Profile, Request as Account};
    let (host, _, root, record, _) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let setup = root.path().join("setup");
    std::fs::create_dir(&setup).unwrap();
    let first = root.path().join("first");
    let second = root.path().join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let log = root.path().join("probes.log");
    let config = serde_json::from_value(json!({
        "command":std::env::var("LINCE_TEST_AGENT_BIN").unwrap(),
        "args":[], "directory":setup,
        "environment":{"TEST_SESSION_LOG":log,"TEST_LOGIN_STATE":root.path().join("login")}
    }))
    .unwrap();
    let account = |request| Request::Connections {
        record: record.clone(),
        request,
    };
    let check = || {
        account(Account::Check {
            id: "program".into(),
        })
    };
    let choose = || Request::AgentSetOption {
        record: record.clone(),
        option: "model".into(),
        value: "small".into(),
    };
    host.handle(account(Account::Save {
        profile: Profile {
            id: "program".into(),
            name: "Design".into(),
            connection: Connection::Harness { config },
        },
    }))
    .await
    .unwrap();
    host.handle(account(Account::Select {
        id: "program".into(),
        api_key: None,
    }))
    .await
    .unwrap();
    set_directory(&host, &parent, &first).await;
    set_directory(&host, &record, Path::new("")).await;
    std::fs::remove_dir(&setup).unwrap();
    approve_fixture_agent(&host, &record).await;
    assert!(
        !host
            .handle(check())
            .await
            .unwrap()
            .connections
            .check
            .unwrap()
            .ready
    );
    sign_in_to_program(&host, &record).await;
    assert!(
        host.handle(check())
            .await
            .unwrap()
            .connections
            .check
            .unwrap()
            .ready
    );
    assert!(
        host.profile_status(&record)
            .await
            .unwrap()
            .check
            .unwrap()
            .ready
    );
    set_directory(&host, &parent, &second).await;
    let changed = host.handle(account(Account::Inspect)).await.unwrap();
    assert!(changed.connections.check.is_none());
    assert!(changed.agent_info.is_none());
    assert!(
        host.handle(choose())
            .await
            .unwrap_err()
            .contains("working folder changed")
    );
    approve_fixture_agent(&host, &record).await;
    assert!(
        host.handle(check())
            .await
            .unwrap()
            .connections
            .check
            .unwrap()
            .ready
    );
    host.handle(choose()).await.unwrap();
    assert_directory(&host, &record, &second, &parent).await;
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    set_directory(&reopened, &parent, &first).await;
    approve_fixture_agent(&reopened, &record).await;
    let status = reopened.handle(check()).await.unwrap();
    assert!(status.connections.check.unwrap().ready);
    assert_eq!(
        status.agent_info.unwrap()["configOptions"][1]["currentValue"],
        "small"
    );
    assert_directory(&reopened, &record, &first, &parent).await;
    let paths: Vec<_> = std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            PathBuf::from(value["cwd"].as_str().unwrap())
        })
        .collect();
    let first = first.canonicalize().unwrap();
    assert_eq!(
        paths,
        [
            first.clone(),
            first.clone(),
            second.canonicalize().unwrap(),
            first
        ]
    );
}

#[tokio::test]
#[ignore = "Requires LINCE_TEST_AGENT_BIN pointing to lince-acp-test-agent; uses no model"]
async fn working_directory_external_sessions_reopen_when_the_inherited_directory_changes() {
    let (host, _, root, record, thread) = fixture(false).await;
    let parent = host.behavior(&record).await.unwrap().prompt_parent.unwrap();
    let log = root.path().join("sessions.log");
    let config = serde_json::from_value(json!({
        "command": std::env::var("LINCE_TEST_AGENT_BIN").unwrap(),
        "args": [], "directory": root.path(),
        "environment": {"TEST_HOST_WORKFLOW":"1", "TEST_SESSION_LOG": log}
    }))
    .unwrap();
    host.handle(Request::AgentConfigure {
        record: record.clone(),
        config,
    })
    .await
    .unwrap();
    set_directory(&host, &record, Path::new("")).await;
    for name in ["first", "second"] {
        let directory = root.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        set_directory(&host, &parent, &directory).await;
        approve_fixture_agent(&host, &record).await;
        let status = host
            .handle(Request::SessionOptions {
                record: None,
                thread: thread.clone(),
            })
            .await
            .unwrap();
        assert!(status.agent_session.unwrap().connected);
        host.send(&thread, "Create a file in your working directory.")
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            while !host.running.lock().await.is_empty() {
                for activity in host.agents.activity(&record).await {
                    if let Some(permission) = activity.permission {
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
        assert_eq!(
            std::fs::read_to_string(directory.join("hello.txt")).unwrap(),
            "Hello from the agent"
        );
    }
    let sessions: Vec<serde_json::Value> = std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(sessions.len(), 2);
    assert_eq!(
        sessions[0]["cwd"],
        root.path()
            .join("first")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert_eq!(
        sessions[1]["cwd"],
        root.path()
            .join("second")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert!(!root.path().join("hello.txt").exists());
    host.stop_all().await;
}

#[tokio::test]
async fn session_instructions_match_the_reply_project_and_exclude_it_in_chat_only() {
    let (host, script, root, record, thread) = fixture(false).await;
    let folder = root.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(root.path().join("AGENTS.md"), "Shared folder rule").unwrap();
    std::fs::write(folder.join("AGENTS.md"), "Private project rule").unwrap();
    host.handle(Request::ThreadProject {
        record: record.clone(),
        thread: thread.clone(),
        directory: folder.clone(),
        access: "read".into(),
        policy: None,
    })
    .await
    .unwrap();
    host.send(&thread, "Which folder?").await.unwrap();
    wait(&host).await;
    let system = host.session_instructions(&record, &thread).await.unwrap();
    assert_eq!(script.observed.lock().unwrap().last().unwrap().0, system);
    let startup = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    let inputs = startup["startup"].to_string();
    assert!(inputs.contains(&folder.canonicalize().unwrap().display().to_string()));
    assert!(inputs.contains("Access: read"));
    assert!(inputs.contains("Private project rule"));
    assert!(!inputs.contains("Shared folder rule"));
    assert!(!system.contains("Private project rule"));
    assert!(!startup["tools"].to_string().contains("run_command"));

    host.thread_choose(
        &thread,
        fiote::config::ThreadChoice {
            fiote: record.clone(),
            chat_only: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    host.send(&thread, "Answer from chat").await.unwrap();
    wait(&host).await;
    let chat = host.session_instructions(&record, &thread).await.unwrap();
    assert_eq!(script.observed.lock().unwrap().last().unwrap().0, chat);
    assert_eq!(chat, system);
    let context = host
        .inspect_context(&thread, &record)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context["startup"], json!([]));
    assert_eq!(context["tools"], json!([]));
    assert!(!chat.contains("Working directory:"));
    assert!(!chat.contains("Private project rule"));
    assert!(!chat.contains("Shared folder rule"));
}

#[tokio::test]
async fn changing_project_access_changes_tools_without_changing_instructions() {
    let (host, _, root, record, thread) = fixture(false).await;
    set_directory(&host, &record, Path::new("")).await;
    let prompt = host.session_instructions(&record, &thread).await.unwrap();
    host.send(&thread, "Which folder?").await.unwrap();
    wait(&host).await;
    assert!(
        !host
            .inspect_context(&thread, &record)
            .await
            .unwrap()
            .unwrap()["tools"]
            .to_string()
            .contains("run_command")
    );
    assert!(host.turn_project(&record, &thread).await.unwrap().is_none());
    set_directory(&host, &record, root.path()).await;
    host.send(&thread, "Which folder now?").await.unwrap();
    wait(&host).await;
    assert!(
        host.inspect_context(&thread, &record)
            .await
            .unwrap()
            .unwrap()["tools"]
            .to_string()
            .contains("run_command")
    );
    assert_eq!(
        prompt,
        host.session_instructions(&record, &thread).await.unwrap()
    );
}

#[tokio::test]
async fn project_access_is_local_to_one_thread_and_can_be_restricted_after_selection() {
    let (host, _, root, record, thread) = fixture(false).await;
    let folder = root.path().join("repo");
    std::fs::create_dir(&folder).unwrap();
    let guide = folder.join("AGENTS.md");
    std::fs::write(&guide, "Use the repository test script.").unwrap();
    let request = |directory: &Path, access: &str| Request::ThreadProject {
        record: record.clone(),
        thread: thread.clone(),
        directory: directory.into(),
        access: access.into(),
        policy: None,
    };
    let status = host.handle(request(&folder, "commands")).await.unwrap();
    let project = status.project.unwrap();
    assert_eq!(project.directory, folder.canonicalize().unwrap());
    assert_eq!(project.access, "commands");
    assert_eq!(
        fiote::tools::project_guidance(&folder).unwrap().as_deref(),
        Some("Use the repository test script.")
    );
    let inherited = root.path().canonicalize().unwrap();
    assert_eq!(status.working_directory.effective, Some(inherited.clone()));
    let other = host
        .handle(Request::NewThread {
            source: None,
            title: "Other work".into(),
            recipients: vec![threads::always(&record)],
            choices: vec![],
        })
        .await
        .unwrap()
        .opened_thread
        .unwrap();
    assert!(host.project(&record, &other).unwrap().is_none());
    host.handle(request(Path::new(""), "read")).await.unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    for (level, write, commands) in [
        ("read", false, false),
        ("edit", true, false),
        ("commands", true, true),
    ] {
        if level != "read" {
            reopened
                .handle(request(Path::new(""), level))
                .await
                .unwrap();
        }
        let project = reopened
            .turn_project(&record, &thread)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(project.access, level);
        let tools = Registry::for_thread_project(&project).unwrap();
        let has = |name: &str| tools.definitions().iter().any(|t| t.name == name);
        assert!(has("list_directory") && has("read_file"));
        for name in ["write_file", "edit_file", "create_file"] {
            assert_eq!(has(name), write, "{level}: {name}");
        }
        assert_eq!(has("run_command"), commands);
    }
    let mut preferences = request(Path::new(""), "policy");
    if let Request::ThreadProject { policy, .. } = &mut preferences {
        *policy = Some(fiote::config::ProjectPolicy {
            goal: fiote::config::ProjectGoal::Investigate,
            budget: fiote::config::ProjectBudget::Short,
        });
    }
    reopened.handle(preferences).await.unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let project = reopened
        .turn_project(&record, &thread)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(project.access, "commands");
    assert_eq!(project.effective_access(), "read");
    assert_eq!(project.policy.budget.limits(), (12, 50_000));
    let tools = Registry::for_thread_project(&project).unwrap();
    assert!(!tools.definitions().iter().any(|t| matches!(
        t.name.as_str(),
        "run_command" | "write_file" | "create_file" | "edit_file"
    )));
    assert!(reopened.project(&record, &other).unwrap().is_none());
    assert!(reopened.handle(request(&folder, "unknown")).await.is_err());
    std::fs::remove_file(&guide).unwrap();
    std::fs::remove_dir(&folder).unwrap();
    assert!(reopened.turn_project(&record, &thread).await.is_err());
    reopened
        .handle(request(Path::new(""), "inherit"))
        .await
        .unwrap();
    assert_eq!(
        reopened
            .turn_project(&record, &thread)
            .await
            .unwrap()
            .unwrap()
            .directory,
        inherited
    );
}

#[tokio::test]
async fn folder_permissions_are_operator_confirmed_bound_to_the_canonical_path_and_temporary() {
    let (host, _, root, record, thread) = fixture(false).await;
    let project = root.path().join("project");
    let next = root.path().join("next");
    for path in [&project, &next] {
        std::fs::create_dir(path).unwrap();
    }
    let path = project.canonicalize().unwrap();
    let initial = set_directory(&host, &record, &project).await;
    assert_eq!(initial.working_directory.scope, ProjectScope::Folder);
    let change = |scope, confirmed| Request::ProjectAccess {
        record: record.clone(),
        thread: None,
        directory: path.clone(),
        scope,
        confirmed,
    };
    for scope in [ProjectScope::Bypass, ProjectScope::Unrestricted] {
        assert!(host.handle(change(scope, false)).await.is_err());
        let attempt =
            engine::operation_origin::fiote(&record, &thread, host.handle(change(scope, true)))
                .await;
        assert!(matches!(attempt, Err(message) if message.contains("owner session")));
        let agent = engine::operation_origin::ExternalAgent {
            id: "test".into(),
            write: true,
            manage_commands: true,
            execute_commands: true,
        };
        assert!(agent.scope(host.handle(change(scope, true))).await.is_err());
        let status = host.handle(change(scope, true)).await.unwrap();
        assert_eq!(status.working_directory.scope, scope);
        let turn = host.turn_project(&record, &thread).await.unwrap().unwrap();
        assert_eq!(host.turn_scope(&record, &thread, &turn).unwrap(), scope);
    }
    let child = child(&host, &record, "Nested").await;
    assert_eq!(
        host.working_directory_status(&child).await.scope,
        ProjectScope::Folder
    );
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    assert_eq!(
        reopened.working_directory_status(&record).await.scope,
        ProjectScope::Folder
    );
    let status = host
        .handle(change(ProjectScope::Folder, false))
        .await
        .unwrap();
    assert_eq!(status.working_directory.scope, ProjectScope::Folder);
    host.handle(change(ProjectScope::Unrestricted, true))
        .await
        .unwrap();
    approve_fixture_agent(&host, &child).await;
    set_directory(&host, &record, &next).await;
    assert!(
        host.handle(change(ProjectScope::Unrestricted, true))
            .await
            .is_err()
    );
    set_directory(&host, &record, &project).await;
    for uid in [&record, &child] {
        assert_eq!(
            host.working_directory_status(uid).await.scope,
            ProjectScope::Folder
        );
    }
}

#[tokio::test]
async fn folder_permissions_for_one_thread_do_not_spread_or_override_read_only_policy() {
    let (host, _, root, record, thread) = fixture(false).await;
    let path = root.path().join("project");
    std::fs::create_dir(&path).unwrap();
    let path = path.canonicalize().unwrap();
    let choose = |access: &str| Request::ThreadProject {
        record: record.clone(),
        thread: thread.clone(),
        directory: path.clone(),
        access: access.into(),
        policy: None,
    };
    let exception = || Request::ProjectAccess {
        record: record.clone(),
        thread: Some(thread.clone()),
        directory: path.clone(),
        scope: ProjectScope::Bypass,
        confirmed: true,
    };
    assert!(host.handle(exception()).await.is_err());
    host.handle(choose("commands")).await.unwrap();
    let allowed = host.handle(exception()).await.unwrap();
    assert_eq!(allowed.project_scope, ProjectScope::Bypass);
    assert_eq!(allowed.working_directory.scope, ProjectScope::Folder);
    let turn = host.turn_project(&record, &thread).await.unwrap().unwrap();
    assert_eq!(
        host.turn_scope(&record, &thread, &turn).unwrap(),
        ProjectScope::Bypass
    );
    let other = host.fiote_thread(&record, "Separate").await.unwrap();
    let inherited = host.turn_project(&record, &other).await.unwrap().unwrap();
    assert_eq!(
        host.turn_scope(&record, &other, &inherited).unwrap(),
        ProjectScope::Folder
    );
    let status = host.handle(choose("read")).await.unwrap();
    assert_eq!(status.project_scope, ProjectScope::Folder);
    assert!(host.handle(exception()).await.is_err());
    assert_eq!(
        host.handle(choose("commands")).await.unwrap().project_scope,
        ProjectScope::Folder
    );
    host.handle(exception()).await.unwrap();
    let restricted = host
        .handle(Request::ThreadProject {
            record: record.clone(),
            thread: thread.clone(),
            directory: PathBuf::new(),
            access: "policy".into(),
            policy: Some(fiote::config::ProjectPolicy {
                goal: fiote::config::ProjectGoal::Investigate,
                ..Default::default()
            }),
        })
        .await
        .unwrap();
    assert_eq!(restricted.project_scope, ProjectScope::Folder);
    assert!(host.handle(exception()).await.is_err());
}

#[tokio::test]
async fn external_launch_defaults_to_isolated_and_rejects_outside_directories() {
    let (host, _, root, record, _) = fixture(false).await;
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let mut config: fiote::acp::Config = serde_json::from_value(json!({
        "command":"test",
        "args":[],
        "scope":"unrestricted",
        "directory":project,
    }))
    .unwrap();
    assert_eq!(config.scope, None);
    let launch = host.agent_launch(&record, &mut config).await.unwrap();
    assert_eq!(launch.scope, Some(ProjectScope::Folder));
    config.additional_directories.push(root.path().into());
    assert!(host.agent_launch(&record, &mut config).await.is_err());
    config.additional_directories.clear();
    host.handle(Request::AgentConfigure {
        record: record.clone(),
        config: config.clone(),
    })
    .await
    .unwrap();
    approve_fixture_agent(&host, &record).await;
    let launch = host.agent_launch(&record, &mut config).await.unwrap();
    assert_eq!(launch.scope, Some(ProjectScope::Unrestricted));
    config.command = "different-program".into();
    assert_eq!(
        host.agent_launch(&record, &mut config).await.unwrap().scope,
        Some(ProjectScope::Folder)
    );
    assert_eq!(
        host.load(&record).unwrap().unwrap().agent.unwrap().scope,
        None
    );
}
