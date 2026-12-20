// non-lean-yet

#![cfg(test)]

use std::sync::Arc;

use engine::Engine;
use engine::actions::Action;
use nucleus::RecordKind;
use transport::{ClientMessage, LaneHub, ServerMessage, Session};

#[tokio::test]
async fn speech_controls_are_local_and_work_without_a_fiote() {
    struct Speech(std::sync::atomic::AtomicUsize);
    #[async_trait::async_trait]
    impl transport::speech::Service for Speech {
        async fn handle(
            &self,
            _: transport::speech::Request,
        ) -> Result<transport::speech::Status, String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(transport::speech::Status {
                endpoint: None,
                ready: false,
                detail: "fixture".into(),
                job: None,
                ..Default::default()
            })
        }
    }
    let (engine, hub) = setup().await;
    let service = Arc::new(Speech(std::sync::atomic::AtomicUsize::new(0)));
    let request = ClientMessage::Speech {
        id: "speech".into(),
        request: transport::speech::Request::Inspect,
    };
    let mut remote = Session::new(engine.clone(), hub.clone(), "remote-speech", None)
        .with_speech(service.clone());
    assert!(matches!(
        remote.handle(request.clone()).await.as_slice(),
        [ServerMessage::Error { .. }]
    ));
    assert_eq!(service.0.load(std::sync::atomic::Ordering::SeqCst), 0);
    let local = Session::local(engine, hub, "local-speech").with_speech(service.clone());
    assert!(matches!(
        local.fork_call().handle(request).await.as_slice(),
        [ServerMessage::Speech { .. }]
    ));
    assert_eq!(service.0.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn record_cursors_are_ephemeral_identified_and_removed_on_departure() {
    let (engine, hub) = setup().await;
    let uid = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Cursors".into(),
                body: "text".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let mut writer = Session::new(engine.clone(), hub.clone(), "writer-session", None);
    let mut reader = Session::new(engine.clone(), hub.clone(), "reader-session", None);
    for session in [&mut writer, &mut reader] {
        session
            .handle(ClientMessage::CollabJoin {
                id: "join".into(),
                record_uid: uid.clone(),
            })
            .await;
    }
    let before = store::sync_ops::max_seq(&engine.store.pool).await.unwrap();
    writer
        .handle(ClientMessage::CollabPresence {
            record_uid: uid.clone(),
            property: "body".into(),
            anchor: "anchor".into(),
            focus: "focus".into(),
        })
        .await;
    let messages = reader.tick_ephemeral().await;
    assert!(
        matches!(messages.as_slice(), [ServerMessage::CollabCursors { record_uid, cursors }] if record_uid == &uid && cursors.len() == 1 && cursors[0].session == "writer-session")
    );
    assert_eq!(
        store::sync_ops::max_seq(&engine.store.pool).await.unwrap(),
        before
    );
    assert!(reader.tick_ephemeral().await.is_empty());
    let call = writer.fork_call();
    let next_call = writer.fork_call();
    assert_ne!(call.connection_id(), writer.connection_id());
    assert_eq!(call.connection_id(), next_call.connection_id());
    drop(call);
    drop(next_call);
    assert!(reader.tick_ephemeral().await.is_empty());
    assert_eq!(engine.presence.cursors(&uid).len(), 1);
    drop(writer);
    assert!(
        matches!(reader.tick_ephemeral().await.as_slice(), [ServerMessage::CollabCursors { cursors, .. }] if cursors.is_empty())
    );
}

#[tokio::test]
async fn fiote_writing_reaches_only_readers_of_the_thread() {
    let (engine, hub) = setup().await;
    let pool = &engine.store.pool;
    let source = engine
        .act(
            Action::CreateAgent {
                head: "Design".into(),
                operated_by: None,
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
                target: source,
                head: "Review".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let mut peers = Vec::new();
    for head in ["Reader", "Stranger"] {
        let person = store::records::create(
            pool,
            store::records::NewRecord {
                slug: None,
                kind: RecordKind::Person,
                head,
                body: "",
                quantity: store::exact::zero(),
            },
        )
        .await
        .unwrap()
        .uid;
        allow_person(&engine, &person, "record", "read").await;
        peers.push(person);
    }
    // Removing the last grant would restore local visibility for everyone.
    // Keep the owner's rule while withdrawing the reader's individual grant.
    let owner = store::auth::ensure_role(pool, "thread-owner")
        .await
        .unwrap()
        .to_string();
    store::visibility::grant(pool, "role", Some(&owner), &thread)
        .await
        .unwrap();
    let grant = store::visibility::grant(pool, "actor", Some(&peers[0]), &thread)
        .await
        .unwrap();
    let join = ClientMessage::CollabJoin {
        id: "join".into(),
        record_uid: thread.clone(),
    };
    let mut reader = Session::new(
        engine.clone(),
        hub.clone(),
        "reader",
        Some(peers[0].clone()),
    );
    let mut stranger = Session::new(
        engine.clone(),
        hub.clone(),
        "stranger",
        Some(peers[1].clone()),
    );
    let mut writer = Session::local(engine.clone(), hub, "writer");
    for session in [&mut writer, &mut reader] {
        let reply = session.handle(join.clone()).await;
        assert!(
            matches!(reply.as_slice(), [ServerMessage::CollabState { .. }]),
            "{reply:?}"
        );
    }
    writer
        .handle(ClientMessage::CollabPresence {
            record_uid: thread.clone(),
            property: engine::presence::WRITING.into(),
            anchor: String::new(),
            focus: String::new(),
        })
        .await;
    assert!(matches!(stranger.handle(join).await.as_slice(),
        [ServerMessage::Error { code: Some(code), .. }] if code == "collab_not_visible"));
    assert!(stranger.tick_ephemeral().await.is_empty());
    assert!(matches!(reader.tick_ephemeral().await.as_slice(),
        [ServerMessage::CollabCursors { record_uid, cursors }] if record_uid == &thread
            && cursors.len() == 1 && cursors[0].property == engine::presence::WRITING
            && cursors[0].anchor.is_empty() && cursors[0].focus.is_empty()));

    // Revoke during the same writing interval. The reader must clear the indicator.
    store::sqlx::query("DELETE FROM visibility_rule WHERE uid = ?")
        .bind(grant)
        .execute(pool)
        .await
        .unwrap();
    for peer in &peers {
        assert!(!engine.may_read_record(Some(peer), &thread).await.unwrap());
    }
    assert!(matches!(reader.tick_ephemeral().await.as_slice(),
        [ServerMessage::CollabCursors { cursors, .. }] if cursors.is_empty()));
    assert_eq!(engine.presence.cursors(&thread).len(), 1);
    assert!(reader.tick_ephemeral().await.is_empty());
}

#[tokio::test]
async fn cursor_updates_need_a_join_and_have_payload_limits() {
    let (engine, hub) = setup().await;
    let uid = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Cursors".into(),
                body: "text".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let mut session = Session::new(engine.clone(), hub.clone(), "session", None);
    session
        .handle(ClientMessage::CollabPresence {
            record_uid: uid.clone(),
            property: "body".into(),
            anchor: "a".into(),
            focus: "b".into(),
        })
        .await;
    assert!(engine.presence.cursors(&uid).is_empty());
    session
        .handle(ClientMessage::CollabJoin {
            id: "join".into(),
            record_uid: uid.clone(),
        })
        .await;
    session
        .handle(ClientMessage::CollabPresence {
            record_uid: uid.clone(),
            property: "body".into(),
            anchor: "x".repeat(2049),
            focus: "b".into(),
        })
        .await;
    assert!(engine.presence.cursors(&uid).is_empty());
}

async fn setup() -> (Arc<Engine>, Arc<LaneHub>) {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    (engine, Arc::new(LaneHub::new()))
}

async fn allow_person(engine: &Engine, person: &str, subject: &str, action: &str) {
    let role = store::auth::ensure_role(&engine.store.pool, person)
        .await
        .unwrap();
    let permission = store::auth::ensure_permission(&engine.store.pool, subject, action)
        .await
        .unwrap();
    store::auth::grant(&engine.store.pool, role, permission)
        .await
        .unwrap();
    store::auth::set_user_role(&engine.store.pool, person, role)
        .await
        .unwrap();
}

fn subscribe_focus(id: &str) -> ClientMessage {
    ClientMessage::Subscribe {
        id: id.into(),
        protein: protein::focus_queue("before"),
    }
}

#[tokio::test]
async fn subscribe_act_and_live_update_over_one_channel() {
    let (engine, hub) = setup().await;
    let mut s = Session::new(engine.clone(), hub, "conn1", None);

    for slug in ["exercise", "shower"] {
        let out = s
            .handle(ClientMessage::Act {
                id: "a".into(),
                action: Action::CreateRecord {
                    slug: Some(slug.into()),
                    kind: RecordKind::Plain,
                    head: slug.into(),
                    body: String::new(),
                    quantity: -1.0,
                },
            })
            .await;
        assert!(matches!(out.as_slice(), [ServerMessage::ActionOk { .. }]));
    }

    let out = s.handle(subscribe_focus("q")).await;
    let ServerMessage::Snapshot { rows, .. } = &out[0] else {
        panic!("expected snapshot")
    };
    assert_eq!(rows.len(), 2);

    let facts = engine
        .append_user(
            &store::records::resolve(&engine.store.pool, "exercise")
                .await
                .unwrap()
                .unwrap()
                .uid,
            1.0,
        )
        .await
        .unwrap();
    let updates = s.on_fact(&facts[0]).await;
    let ServerMessage::Update { rows, id } = &updates[0] else {
        panic!("expected update")
    };
    assert_eq!(id, "q");
    assert_eq!(rows.len(), 1, "queue recomputed live");
    assert_eq!(rows[0]["slug"], "shower");
}

#[tokio::test]
async fn visibility_subject_gates_the_session() {
    let (engine, hub) = setup().await;
    let guest_uid = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: None,
            kind: RecordKind::Person,
            head: "Guest",
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap()
    .uid;
    let public = engine
        .act(
            Action::CreateRecord {
                slug: Some("public".into()),
                kind: RecordKind::Plain,
                head: "p".into(),
                body: String::new(),
                quantity: -1.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let private = engine
        .act(
            Action::CreateRecord {
                slug: Some("private".into()),
                kind: RecordKind::Plain,
                head: "s".into(),
                body: String::new(),
                quantity: -1.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let owner = store::auth::ensure_role(&engine.store.pool, "visibility-owner")
        .await
        .unwrap()
        .to_string();
    store::visibility::grant(&engine.store.pool, "role", Some(&owner), &private)
        .await
        .unwrap();
    engine
        .act(
            Action::GrantVisibility {
                subject_kind: "actor".into(),
                subject: Some(guest_uid.clone()),
                target: public,
            },
            None,
        )
        .await
        .unwrap();

    allow_person(&engine, &guest_uid, "record", "read").await;
    let mut guest = Session::new(engine.clone(), hub, "guest-conn", Some(guest_uid));
    let p = protein::Protein {
        source: protein::Source::Record,
        filter: vec![protein::Predicate::QuantityLt(store::exact::zero())],
        fields: None,
        include: protein::Include::default(),
        aggregate: None,
        order: vec![],
        limit: None,
    };
    let out = guest
        .handle(ClientMessage::Subscribe {
            id: "q".into(),
            protein: p,
        })
        .await;
    let ServerMessage::Snapshot { rows, .. } = &out[0] else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["slug"], "public");
}

#[tokio::test]
async fn ephemeral_lanes_fan_out_and_never_persist() {
    let (engine, hub) = setup().await;
    let mut alice = Session::new(engine.clone(), hub.clone(), "alice", None);
    let mut bob = Session::new(engine.clone(), hub.clone(), "bob", None);

    alice
        .handle(ClientMessage::LaneJoin {
            room: "doc-42".into(),
        })
        .await;
    bob.handle(ClientMessage::LaneJoin {
        room: "doc-42".into(),
    })
    .await;
    let mut bob_rx = hub.join("doc-42");

    alice
        .handle(ClientMessage::LaneSend {
            room: "doc-42".into(),
            payload: serde_json::json!({ "cursor": 12 }),
            organ: Some("o_marcia".into()),
        })
        .await;
    let event = bob_rx.try_recv().expect("bob sees alice's cursor");
    assert_eq!(event.from, "alice");
    assert_eq!(event.organ.as_deref(), Some("o_marcia"));
    assert_eq!(event.payload["cursor"], 12);

    let facts = store::facts::for_record(&engine.store.pool, "doc-42", 10)
        .await
        .unwrap();
    assert!(facts.is_empty(), "lanes never persist");
    let _ = &mut bob;
}

#[tokio::test]
async fn saved_protein_subscription() {
    let (engine, hub) = setup().await;
    engine
        .act(
            Action::CreateRecord {
                slug: Some("need".into()),
                kind: RecordKind::Plain,
                head: "n".into(),
                body: String::new(),
                quantity: -1.0,
            },
            None,
        )
        .await
        .unwrap();
    engine
        .act(
            Action::SaveProtein {
                slug: "views.needs".into(),
                head: "Needs".into(),
                ast: serde_json::json!({
                    "source": "record",
                    "where": [{ "all": [{ "quantity_lt": "0.0" }] }]
                }),
            },
            None,
        )
        .await
        .unwrap();

    let mut s = Session::new(engine, hub, "c", None);
    let out = s
        .handle(ClientMessage::SubscribeSaved {
            id: "v".into(),
            name: "views.needs".into(),
        })
        .await;
    let ServerMessage::Snapshot { rows, .. } = &out[0] else {
        panic!("expected snapshot")
    };
    assert_eq!(rows.len(), 1);
}

#[tokio::test]
async fn collab_join_is_refused_for_a_record_the_subject_cannot_see() {
    let (engine, hub) = setup().await;

    let uid = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: Some("private-note"),
            kind: RecordKind::Plain,
            head: "Private",
            body: "not yours",
            quantity: store::exact::zero(),
        },
    )
    .await
    .expect("record")
    .uid;

    let owner = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: None,
            kind: RecordKind::Person,
            head: "Owner",
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap()
    .uid;
    store::visibility::grant(&engine.store.pool, "actor", Some(&owner), &uid)
        .await
        .unwrap();
    allow_person(&engine, &owner, "record", "read").await;

    let person = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: None,
            kind: RecordKind::Person,
            head: "Remote",
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap()
    .uid;
    allow_person(&engine, &person, "record", "read").await;
    allow_person(&engine, &person, "record", "update").await;
    assert!(engine.may_read_record(Some(&owner), &uid).await.unwrap());
    assert!(!engine.may_read_record(Some(&person), &uid).await.unwrap());
    let mut remote = Session::new(engine.clone(), hub.clone(), "conn-remote", Some(person));
    let out = remote
        .handle(ClientMessage::CollabJoin {
            id: "j".into(),
            record_uid: uid.clone(),
        })
        .await;
    match out.first() {
        Some(ServerMessage::Error { code, .. }) => {
            assert_eq!(code.as_deref(), Some("collab_not_visible"));
        }
        other => panic!("a remote subject must not join an invisible doc: {other:?}"),
    }

    let out = remote
        .handle(ClientMessage::CollabUpdate {
            id: "u".into(),
            record_uid: uid.clone(),
            update_base64: String::new(),
        })
        .await;
    assert!(
        matches!(out.first(), Some(ServerMessage::Error { code, .. }) if code.as_deref() == Some("collab_not_visible")),
        "collab writes must be gated independently of the join"
    );

    let mut local = Session::new(engine.clone(), hub, "conn-local", None);
    let out = local
        .handle(ClientMessage::CollabJoin {
            id: "j".into(),
            record_uid: uid,
        })
        .await;
    assert!(
        matches!(out.first(), Some(ServerMessage::CollabState { .. })),
        "the local Cell must still join: {out:?}"
    );
}

#[tokio::test]
async fn presence_lane_events_carry_the_sender_subject_for_gating() {
    let (engine, hub) = setup().await;
    let person = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: None,
            kind: RecordKind::Person,
            head: "Alice",
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap()
    .uid;
    allow_person(&engine, &person, "view", "stream").await;
    let mut s = Session::new(engine.clone(), hub.clone(), "conn-a", Some(person.clone()));
    let mut rx = hub.join("room-1");

    s.handle(ClientMessage::LaneJoin {
        room: "room-1".into(),
    })
    .await;
    s.handle(ClientMessage::LaneSend {
        room: "room-1".into(),
        payload: serde_json::json!({ "cursor": 42 }),
        organ: None,
    })
    .await;

    let event = rx.try_recv().expect("lane event");
    assert_eq!(event.payload, serde_json::json!({ "cursor": 42 }));
    assert_eq!(
        event.from_subject.as_deref(),
        Some(person.as_str()),
        "the sender's subject must travel so the RECEIVER can decide whether to name it"
    );
}

#[tokio::test]
async fn the_ephemeral_tick_pushes_only_when_the_answer_changed() {
    let (engine, hub) = setup().await;
    let nearby = engine::wire::Nearby::default();
    nearby.observe("aaa".into(), "AAA".into(), "Laptop".into());
    engine.attach_nearby(nearby.clone());

    let mut s = Session::new(engine.clone(), hub, "conn-nearby", None);
    let out = s
        .handle(ClientMessage::Subscribe {
            id: "nb".into(),
            protein: serde_json::from_value(serde_json::json!({ "source": "nearby" })).unwrap(),
        })
        .await;
    let ServerMessage::Snapshot { rows, .. } = &out[0] else {
        panic!("expected snapshot")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["known"], false);

    assert!(
        s.tick_ephemeral().await.is_empty(),
        "a quiet network must cost no traffic at all"
    );

    nearby.observe("bbb".into(), "BBB".into(), "Phone".into());
    let updates = s.tick_ephemeral().await;
    let ServerMessage::Update { rows, id } = &updates[0] else {
        panic!("expected update")
    };
    assert_eq!(id, "nb");
    assert_eq!(rows.len(), 2);
    assert!(s.tick_ephemeral().await.is_empty(), "and then quiet again");

    nearby.forget("bbb");
    let updates = s.tick_ephemeral().await;
    let ServerMessage::Update { rows, .. } = &updates[0] else {
        panic!("expected update")
    };
    assert_eq!(rows.len(), 1);

    store::organs::add_contact(&engine.store.pool, "o-friend", None, "Marcia", "", 1)
        .await
        .unwrap();
    store::organs::set_node_id(&engine.store.pool, "o-friend", Some("aaa"))
        .await
        .unwrap();
    let updates = s.tick_ephemeral().await;
    let ServerMessage::Update { rows, .. } = &updates[0] else {
        panic!("expected update")
    };
    assert_eq!(rows[0]["known"], true);
    assert_eq!(rows[0]["name"], "Marcia");
}

#[tokio::test]
async fn a_session_without_an_ephemeral_source_arms_no_tick() {
    let (engine, hub) = setup().await;
    let mut s = Session::new(engine, hub, "conn-plain", None);
    assert!(!s.has_ephemeral_subscriptions());
    s.handle(subscribe_focus("q")).await;
    assert!(!s.has_ephemeral_subscriptions());
    assert!(s.tick_ephemeral().await.is_empty());
}

#[tokio::test]
async fn refresh_keeps_the_accepted_query_after_a_rejected_replacement() {
    let (engine, hub) = setup().await;
    let mut session = Session::new(engine.clone(), hub, "refresh", None);
    session.handle(subscribe_focus("view")).await;
    let rejected = session
        .handle(ClientMessage::SubscribeSaved {
            id: "view".into(),
            name: "missing-query".into(),
        })
        .await;
    assert!(matches!(rejected.as_slice(), [ServerMessage::Error { .. }]));
    engine
        .act(
            Action::CreateRecord {
                slug: Some("new-need".into()),
                kind: RecordKind::Plain,
                head: "New need".into(),
                body: String::new(),
                quantity: -1.0,
            },
            None,
        )
        .await
        .unwrap();
    let refreshed = session.refresh().await;
    assert!(
        matches!(refreshed.as_slice(), [ServerMessage::Snapshot { id, rows }]
        if id == "view" && rows.len() == 1 && rows[0]["slug"] == "new-need")
    );
    session
        .handle(ClientMessage::Unsubscribe { id: "view".into() })
        .await;
    assert!(session.refresh().await.is_empty());
}

#[tokio::test]
async fn refresh_restores_joined_documents_after_missed_facts() {
    let (engine, hub) = setup().await;
    let uid = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Note".into(),
                body: "Before".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let mut session = Session::new(engine.clone(), hub, "refresh-collab", None);
    let joined = session
        .handle(ClientMessage::CollabJoin {
            id: "doc".into(),
            record_uid: uid.clone(),
        })
        .await;
    let [
        ServerMessage::CollabState {
            snapshot_base64: before,
            ..
        },
    ] = joined.as_slice()
    else {
        panic!("expected joined document")
    };
    engine
        .act(
            Action::EditRecordText {
                target: uid.clone(),
                head: None,
                body: Some("After".into()),
            },
            None,
        )
        .await
        .unwrap();
    let refreshed = session.refresh().await;
    assert!(
        matches!(refreshed.as_slice(), [ServerMessage::CollabChange { record_uid, update_base64, .. }]
        if record_uid == &uid && update_base64 != before)
    );
    assert!(session.refresh().await.is_empty());
    session
        .handle(ClientMessage::CollabLeave { record_uid: uid })
        .await;
    assert!(session.refresh().await.is_empty());
}

#[tokio::test]
async fn actions_without_facts_signal_a_protein_refresh() {
    let (engine, hub) = setup().await;
    let mut changes = engine.watch_query_changes();
    let mut session = Session::new(engine.clone(), hub, "concepts", None);
    session
        .handle(ClientMessage::Subscribe {
            id: "concepts".into(),
            protein: serde_json::from_value(serde_json::json!({ "source": "concept" })).unwrap(),
        })
        .await;
    let created = engine
        .act(
            Action::CreateConcept {
                lingua: "g_local".into(),
                name: "created-outside-ui".into(),
                parents: Vec::new(),
            },
            None,
        )
        .await
        .unwrap();
    assert!(created.facts.is_empty());
    let uid = created.created.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), changes.changed())
        .await
        .unwrap()
        .unwrap();
    let refreshed = session.refresh().await;
    assert!(
        matches!(refreshed.as_slice(), [ServerMessage::Snapshot { rows, .. }]
        if rows.iter().any(|row| row["uid"] == uid))
    );
    engine
        .act(
            Action::DeleteConcept {
                concept: uid.clone(),
            },
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), changes.changed())
        .await
        .unwrap()
        .unwrap();
    let refreshed = session.refresh().await;
    assert!(
        matches!(refreshed.as_slice(), [ServerMessage::Snapshot { rows, .. }]
        if rows.iter().all(|row| row["uid"] != uid))
    );
    assert!(!changes.has_changed().unwrap());
}

#[test]
fn a_lane_frame_without_an_organ_still_parses() {
    let old: ClientMessage = serde_json::from_str(
        r#"{"type":"lane_send","room":"recordClicked","payload":{"uid":"r1"}}"#,
    )
    .expect("a board that predates the field is still understood");
    let ClientMessage::LaneSend { organ, payload, .. } = old else {
        panic!("expected a lane send")
    };
    assert_eq!(
        organ, None,
        "no organ named means the Cell hosting the lane"
    );
    assert_eq!(payload, serde_json::json!({ "uid": "r1" }));

    let sent = serde_json::to_value(ServerMessage::LaneEvent {
        room: "recordClicked".into(),
        from: "conn-1".into(),
        payload: serde_json::json!({ "uid": "r1" }),
        identity: None,
        organ: Some("o_marcia".into()),
    })
    .unwrap();
    assert_eq!(sent["payload"], serde_json::json!({ "uid": "r1" }));
    assert_eq!(sent["organ"], "o_marcia");
}
