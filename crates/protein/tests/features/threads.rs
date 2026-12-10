use super::fixtures::{engine, make, thread_query};
use engine::actions::Action;
use nucleus::RecordKind;
use protein::execute;
use serde_json::json;
use store::auth;

#[tokio::test]
async fn threads_include_keeps_an_empty_thread_without_a_message_predicate() {
    let e = engine().await;
    let subject = make(&e, "empty-conversation", RecordKind::Plain, 1.0).await;
    e.act(
        Action::CreateThread {
            target: subject.clone(),
            head: "Introductions".into(),
        },
        None,
    )
    .await
    .unwrap();

    // `message-in` is a built-in meaning, so no Cell lacks the message predicate any more; the
    // thread still has no message.
    assert!(
        store::concepts::resolve(&e.store.pool, "message-in")
            .await
            .unwrap()
            .is_some(),
        "`message-in` is built in"
    );
    let p = thread_query(subject, 20);
    let rows = execute(&e.store, &p).await.unwrap();
    let threads = rows[0]["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["head"], "Introductions");
    assert_eq!(threads[0]["messages"], json!([]));
}

#[tokio::test]
async fn threads_include_returns_nested_record_messages() {
    let e = engine().await;
    let subject = make(&e, "abstract-idea", RecordKind::Plain, 0.0).await;
    let receipt = make(&e, "receipt.july", RecordKind::Plain, 1.0).await;
    let thread = e
        .act(
            Action::CreateThread {
                target: subject.clone(),
                head: "Discussion A".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let first = e
        .act(
            Action::CreateMessage {
                content: Vec::new(),
                thread: thread.clone(),
                body: "First message".into(),
                author: None,
                state: nucleus::MessageState::Finished,
                parent: None,
                references: vec![receipt.clone()],
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let reply = e
        .act(
            Action::CreateMessage {
                content: Vec::new(),
                thread,
                body: "Reply message".into(),
                author: None,
                state: nucleus::MessageState::Finished,
                parent: Some(first.clone()),
                references: vec![],
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();

    let p = thread_query(subject, 20);
    let rows = execute(&e.store, &p).await.unwrap();
    let threads = rows[0]["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["head"], "Discussion A");
    let messages = threads[0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["body"], "First message");
    assert_eq!(messages[0]["references"][0]["uid"], receipt);
    assert_eq!(messages[0]["references"][0]["head"], "receipt.july");
    assert_eq!(messages[1]["body"], "Reply message");
    assert_eq!(
        messages[1]["parent_message_uid"].as_str(),
        Some(first.as_str())
    );
    assert_eq!(messages[1]["uid"].as_str(), Some(reply.as_str()));
    assert!(threads[0]["created_at"].as_str().is_some());
    assert!(messages[0]["created_at"].as_str().is_some());
    assert!(messages[1]["created_at"].as_str().is_some());
    assert!(threads[0]["sender"].is_null());
    assert!(messages[0]["sender"].is_null());
    assert!(threads[0]["created_by"].is_null());
    assert!(messages[0]["created_by"].is_null());
    assert!(messages[0]["author"].as_str().is_some());
    assert!(messages[0]["operator"].as_str().is_some());
    assert_eq!(messages[0]["message_state"], "finished");
}

#[tokio::test]
async fn threads_include_resolves_sender_name_from_the_actor() {
    let e = engine().await;
    let pool = &e.store.pool;
    let role = auth::ensure_role(pool, "lince").await.unwrap();
    for action in ["create", "read"] {
        let permission = auth::ensure_permission(pool, "record", action)
            .await
            .unwrap();
        auth::grant(pool, role, permission).await.unwrap();
    }
    let person = auth::create_person_login(pool, "Ana Diaz", "ana", "hash-not-checked-here", role)
        .await
        .unwrap();

    let subject = make(&e, "abstract-idea", RecordKind::Plain, 0.0).await;
    store::visibility::grant(pool, "actor", Some(&person), &subject)
        .await
        .unwrap();
    let thread = e
        .act(
            Action::CreateThread {
                target: subject.clone(),
                head: "Discussion B".into(),
            },
            Some(person.to_owned()),
        )
        .await
        .unwrap()
        .created
        .unwrap();
    e.act(
        Action::CreateMessage {
            content: Vec::new(),
            thread,
            body: "hi from ana".into(),
            author: None,
            state: nucleus::MessageState::Finished,
            parent: None,
            references: vec![],
        },
        Some(person.to_owned()),
    )
    .await
    .unwrap();

    let p = thread_query(subject, 20);
    let rows = execute(&e.store, &p).await.unwrap();
    let threads = rows[0]["threads"].as_array().unwrap();
    assert_eq!(threads[0]["sender"].as_str(), Some("Ana Diaz"));
    assert_eq!(threads[0]["created_by"].as_str(), Some(person.as_str()));
    let messages = threads[0]["messages"].as_array().unwrap();
    assert_eq!(messages[0]["sender"].as_str(), Some("Ana Diaz"));
    assert_eq!(messages[0]["created_by"].as_str(), Some(person.as_str()));
}

/// The owner's decision: starting a thread and posting to it create Records, so record:create and
/// read on the subject suffice, while editing the subject still needs record:update.
#[tokio::test]
async fn a_create_only_role_converses_on_a_record_it_cannot_edit() {
    let e = engine().await;
    let pool = &e.store.pool;
    let role = auth::ensure_role(pool, "conversant").await.unwrap();
    for action in ["create", "read"] {
        let permission = auth::ensure_permission(pool, "record", action)
            .await
            .unwrap();
        auth::grant(pool, role, permission).await.unwrap();
    }
    let person = auth::create_person_login(pool, "Bia Lima", "bia", "hash-not-checked-here", role)
        .await
        .unwrap();
    let subject = make(&e, "shared-garden", RecordKind::Plain, 0.0).await;
    store::visibility::grant(pool, "actor", Some(&person), &subject)
        .await
        .unwrap();

    let thread = e
        .act(
            Action::CreateThread {
                target: subject.clone(),
                head: "Watering".into(),
            },
            Some(person.to_owned()),
        )
        .await
        .unwrap()
        .created
        .unwrap();
    e.act(
        Action::CreateMessage {
            content: Vec::new(),
            thread,
            body: "I can water on Mondays".into(),
            author: None,
            state: nucleus::MessageState::Finished,
            parent: None,
            references: vec![],
        },
        Some(person.to_owned()),
    )
    .await
    .unwrap();

    let refused = e
        .act(
            Action::EditRecordText {
                target: subject.clone(),
                head: Some("Taken over".into()),
                body: None,
            },
            Some(person.to_owned()),
        )
        .await;
    assert!(
        matches!(refused, Err(engine::EngineError::Forbidden(_))),
        "a create-only role cannot edit the subject: {refused:?}"
    );
    let kept = store::records::get(pool, &subject).await.unwrap().unwrap();
    assert_eq!(kept.head, "shared-garden");
    let rows = execute(&e.store, &thread_query(subject, 20)).await.unwrap();
    let threads = rows[0]["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 1);
    let messages = threads[0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["created_by"].as_str(), Some(person.as_str()));
}

/// Role read rules select taggable Records. A thread and its messages are as visible as the
/// Record they belong to, within the visibility ceiling, exactly as under a personal read filter.
#[tokio::test]
async fn role_read_rules_admit_the_conversation_of_a_readable_record() {
    use protein::authority::RolePolicy;
    use protein::{Predicate, Source, execute_for};
    use std::collections::HashSet;

    let e = engine().await;
    let pool = &e.store.pool;
    let tag = store::concepts::ensure(pool, "project").await.unwrap();
    let tagged = make(&e, "tagged-card", RecordKind::Plain, 0.0).await;
    let untagged = make(&e, "untagged-card", RecordKind::Plain, 0.0).await;
    e.act(
        Action::AssertRecord {
            subject: tagged.clone(),
            predicate: tag.clone(),
            object: None,
            quantity: None,
            unit: None,
        },
        None,
    )
    .await
    .unwrap();
    let person = make(&e, "tagged-reader", RecordKind::Person, 0.0).await;
    let role = auth::ensure_role(pool, "tagged-readers").await.unwrap();
    let read = auth::ensure_permission(pool, "record", "read")
        .await
        .unwrap();
    auth::grant(pool, role, read).await.unwrap();
    auth::set_user_role(pool, &person, role).await.unwrap();
    let policy = RolePolicy {
        read: Predicate::ConceptIn(tag),
        grants: vec![],
    };
    store::role_policies::set(pool, role, &serde_json::to_value(policy).unwrap(), 0)
        .await
        .unwrap();

    let thread = |target: &str, head: &str| Action::CreateThread {
        target: target.into(),
        head: head.into(),
    };
    let message = |thread: &str| Action::CreateMessage {
        content: Vec::new(),
        thread: thread.into(),
        body: "A comment".into(),
        author: None,
        state: nucleus::MessageState::Finished,
        parent: None,
        references: vec![],
    };
    let mut created = Vec::new();
    for action in [
        thread(&tagged, "Open"),
        thread(&tagged, "Hidden"),
        thread(&untagged, "Elsewhere"),
    ] {
        created.push(e.act(action, None).await.unwrap().created.unwrap());
    }
    let [open, hidden, elsewhere] = <[String; 3]>::try_from(created).unwrap();
    let mut messages = Vec::new();
    for parent in [&open, &hidden, &elsewhere] {
        messages.push(e.act(message(parent), None).await.unwrap().created.unwrap());
    }
    // The visibility ceiling still bounds the conversation: a hidden thread admits nothing.
    store::sqlx::query(
        "INSERT INTO visibility_rule (uid, subject_kind, subject_uid, target_uid, grant_level)
         VALUES (?, 'actor', ?, ?, 'hidden')",
    )
    .bind(nucleus::new_uid("v"))
    .bind(person.as_str())
    .bind(hidden.as_str())
    .execute(pool)
    .await
    .unwrap();

    let seen: HashSet<String> = execute_for(
        &e.store,
        &super::fixtures::base(Source::Record, vec![]),
        Some(&person),
    )
    .await
    .unwrap()
    .into_iter()
    .filter_map(|row| row["uid"].as_str().map(String::from))
    .collect();
    for admitted in [&tagged, &open, &messages[0]] {
        assert!(seen.contains(admitted), "{admitted} should be readable");
    }
    for refused in [&untagged, &hidden, &messages[1], &elsewhere, &messages[2]] {
        assert!(!seen.contains(refused), "{refused} should stay unreadable");
    }
}
