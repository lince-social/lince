use super::*;

pub(super) async fn empty_database(directory: &Path) -> Host {
    Host::open(
        Arc::new(Engine::open_memory().await.unwrap()),
        directory.to_owned(),
    )
    .await
    .unwrap()
}

fn pointer(host: &Host, kind: &str) -> String {
    serde_json::from_slice(
        &std::fs::read(host.directory.join(format!("{kind}-fiote.json"))).unwrap(),
    )
    .unwrap()
}

async fn custom(host: &Host) -> String {
    let record = host
        .engine
        .act(
            Action::CreateAgent {
                head: "My assistant".into(),
                operated_by: None,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.engine
        .act(
            Action::ConfigureFiote {
                target: record.clone(),
                prompt_parent: None,
                run_assigned: false,
            },
            None,
        )
        .await
        .unwrap();
    record
}

#[tokio::test]
async fn first_directory_is_unconfigured_and_repairs_both_seeds_after_database_reset() {
    let (previous, _, root, old, thread) = fixture(false).await;
    let directory = root.path().join("settings");
    let old_root = pointer(&previous, "default");
    let old_development = pointer(&previous, "development");
    let old_settings = previous.load(&old).unwrap().unwrap().settings;
    let slot = credentials::slot(&old_settings);
    let old_config = previous.path(&old).unwrap();
    let contents = std::fs::read(&old_config).unwrap();
    let pending = directory.join("turn-orphan.json");
    let question = directory.join("question-orphan.json");
    let orphan = nucleus::new_uid("r");
    save(&pending, &json!({"root":old_root, "message":orphan})).unwrap();
    save(&question, &json!({"message":orphan})).unwrap();
    drop(previous);

    let host = empty_database(&directory).await;
    assert!(host.intake_selection().await.unwrap().is_none());
    assert!(pending.exists() && question.exists());
    for request in [
        Request::Inspect {
            record: old.clone(),
        },
        Request::InspectDashboard {
            record: old.clone(),
        },
        Request::InspectThread {
            thread: thread.clone(),
        },
        Request::BrowserStart {
            record: old.clone(),
            settings: old_settings,
        },
        Request::NewThread {
            source: Some(old.clone()),
            title: "Do not move this request".into(),
            recipients: vec![threads::always("automatic")],
            choices: vec![],
        },
    ] {
        assert_eq!(
            host.handle(request).await.unwrap_err(),
            "This Record no longer exists."
        );
    }
    assert!(host.login.lock().await.is_none());
    assert!(host.intake_selection().await.unwrap().is_none());
    let (left, right) = tokio::join!(
        host.handle(Request::Directory),
        host.handle(Request::Directory)
    );
    let status = left.unwrap();
    assert_eq!(status.record, right.unwrap().record);
    assert_eq!(status.fiotes.len(), 2);
    let new_root = pointer(&host, "default");
    let development = pointer(&host, "development");
    assert_ne!(new_root, old_root);
    assert_ne!(development, old_development);
    assert_eq!(status.record, new_root);
    assert_eq!(status.intake.unwrap().record, new_root);
    assert!(!status.has_key && !status.settings.enabled);
    assert!(status.working_directory.effective.is_none());
    assert!(host.load(&new_root).unwrap().is_none());
    assert!(host.load(&development).unwrap().is_none());
    assert_eq!(std::fs::read(old_config).unwrap(), contents);
    assert_eq!(
        host.credentials.key(&slot).await.unwrap().unwrap().0,
        "secret-test-value"
    );
    assert!(
        host.handle(Request::Accounts)
            .await
            .unwrap()
            .accounts
            .iter()
            .all(|account| {
                account.connection_record.as_ref() != Some(&old) && !account.used_by.contains(&old)
            })
    );
    assert_eq!(
        host.stored_recipients(&thread).unwrap().unwrap(),
        vec![threads::always(&old)]
    );
    let sessions = host.record_threads(&development).await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_ne!(sessions[0].uid, thread);
    let status = host
        .handle(Request::InspectThread {
            thread: sessions[0].uid.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.recipients, vec![threads::always(&development)]);
    assert_eq!(status.behavior.prompt_parent, Some(new_root.clone()));
    for request in [
        Request::Inspect {
            record: new_root.clone(),
        },
        Request::InspectDashboard {
            record: new_root.clone(),
        },
        Request::Directory,
    ] {
        assert_eq!(host.handle(request).await.unwrap().record, new_root);
    }
    assert_eq!(host.fiote_choices().await.unwrap().len(), 2);
    assert_eq!(host.record_threads(&development).await.unwrap().len(), 1);
}

#[tokio::test]
async fn live_seed_repairs_an_orphaned_child_and_respects_an_explicit_deletion() {
    let root = tempfile::tempdir().unwrap();
    let host = empty_database(root.path()).await;
    let record = custom(&host).await;
    let orphan = nucleus::new_uid("r");
    save(&host.directory.join("default-fiote.json"), &record).unwrap();
    save(&host.directory.join("development-fiote.json"), &orphan).unwrap();
    let status = host.handle(Request::Directory).await.unwrap();
    assert_eq!(status.record, record);
    assert_eq!(status.fiotes.len(), 2);
    let child = pointer(&host, "development");
    assert_ne!(child, orphan);
    assert_eq!(
        host.behavior(&child).await.unwrap().prompt_parent,
        Some(record.clone())
    );
    let session = host.record_threads(&child).await.unwrap().remove(0);
    host.handle(Request::Delete {
        record: child.clone(),
    })
    .await
    .unwrap();
    let status = host.handle(Request::Directory).await.unwrap();
    assert_eq!(status.fiotes.len(), 1);
    assert_eq!(status.record, record);
    assert!(!host.is_fiote(&child).await.unwrap());
    assert_eq!(host.thread_fiote_of(&session.uid).await.unwrap(), None);
}

#[tokio::test]
async fn a_custom_database_with_missing_or_foreign_seed_files_keeps_its_intake() {
    let root = tempfile::tempdir().unwrap();
    let host = empty_database(root.path()).await;
    let record = custom(&host).await;
    let marker = host.directory.join("default-fiote.json");
    assert_eq!(host.directory().await.unwrap(), record);
    host.prepare(&record).await.unwrap();
    assert!(!marker.exists());
    let foreign = nucleus::new_uid("r");
    save(&marker, &foreign).unwrap();
    assert_eq!(host.directory().await.unwrap(), record);
    assert_eq!(pointer(&host, "default"), foreign);
    assert_eq!(host.fiote_choices().await.unwrap().len(), 1);
    let created = host
        .handle(Request::Create {
            initial_role: None,
            instructions: String::new(),
            head: "New assistant".into(),
        })
        .await
        .unwrap();
    assert_eq!(created.fiotes.len(), 2);
    assert_eq!(created.behavior.prompt_parent, None);
    assert_eq!(host.directory().await.unwrap(), record);
}

#[tokio::test]
async fn a_user_only_thread_opens_on_the_first_person_without_routing_to_a_fiote() {
    let root = tempfile::tempdir().unwrap();
    let host = empty_database(root.path()).await;
    host.directory().await.unwrap();
    let ana = threads::person(&host, "Ana").await;
    let ben = threads::person(&host, "Ben").await;
    let recipients = vec![threads::always(&ana), threads::always(&ben)];
    let opened = host
        .handle(Request::NewThread {
            source: None,
            title: "Plans".into(),
            recipients: recipients.clone(),
            choices: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(opened.opened_source, Some(ana));
    let thread = opened.opened_thread.unwrap();
    assert_eq!(host.stored_recipients(&thread).unwrap(), Some(recipients));
    assert_eq!(host.thread_fiote_of(&thread).await.unwrap(), None);
    host.set_recipients(&thread, vec![threads::always(&ben)])
        .await
        .unwrap();
    let status = host.handle(Request::InspectThread { thread }).await.unwrap();
    assert_eq!(status.recipients, vec![threads::always(&ben)]);
    assert!(status.thread_choices.is_empty());
}

#[tokio::test]
async fn a_fiote_can_start_with_a_direct_role_and_rejects_an_outdated_selection() {
    let root = tempfile::tempdir().unwrap();
    let host = empty_database(root.path()).await;
    host.directory().await.unwrap();
    let pool = &host.engine.store.pool;
    let role = store::auth::ensure_role(pool, "Reviewer").await.unwrap();
    let revision = store::roles::catalog(pool, false)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == role)
        .unwrap()
        .revision;
    let request = |revision| Request::Create {
        head: "Review agent".into(),
        instructions: String::new(),
        initial_role: Some((role, revision)),
    };
    assert!(request(revision).requires_operator());
    assert!(host.handle(request(revision + 1)).await.is_err());
    let created = host.handle(request(revision)).await.unwrap();
    let (direct, _) = store::person_roles::grants(pool, &created.record)
        .await
        .unwrap();
    assert_eq!(direct, vec!["Reviewer"]);
}

#[tokio::test]
async fn a_foreign_assignment_cursor_does_not_skip_new_work_or_move_old_work() {
    let root = tempfile::tempdir().unwrap();
    let queue = root.path().join("assignments.json");
    let orphan = nucleus::new_uid("r");
    let old_thread = nucleus::new_uid("r");
    save(
        &queue,
        &json!({
            "cursor": i64::MAX,
            "entries": [{
                "assertion": nucleus::new_uid("a"),
                "fiote": orphan,
                "task": nucleus::new_uid("r"),
                "thread": old_thread,
                "state": "waiting",
                "detail": ""
            }]
        }),
    )
    .unwrap();
    let host = empty_database(root.path()).await;
    host.directory().await.unwrap();
    let development = pointer(&host, "development");
    let task = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Fresh task".into(),
                body: String::new(),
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
                object: Some(development.clone()),
                quantity: None,
                unit: None,
            },
            None,
        )
        .await
        .unwrap();
    host.assignment_tick().await.unwrap();
    let tasks = host.task_sessions(&development).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task, task);
    assert_eq!(tasks[0].state, "waiting");
    assert_ne!(tasks[0].thread, old_thread);
    let stored: serde_json::Value = serde_json::from_slice(&std::fs::read(queue).unwrap()).unwrap();
    assert!(stored["cursor_uid"].is_string());
    assert_eq!(stored["entries"][0]["state"], "cancelled");
    assert_eq!(stored["entries"][0]["fiote"], orphan);
    assert_eq!(stored["entries"][0]["thread"], old_thread);
}
