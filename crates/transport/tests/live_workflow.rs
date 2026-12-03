// non-lean-yet
// Scope: mod reused_action, fn cell, fn guest_role, fn loopback.
// BeautifulRust (baseline lines):
// - [Clippy probe: clippy::as_conversions] Use From or TryFrom when it preserves the conversion
//   contract. Sites 75, 84, 326.
// - [Clippy probe: clippy::cast_possible_truncation] Prove the bounds or use a checked conversion.
//   Sites 75, 326.
// - [Clippy probe: clippy::clone_on_ref_ptr] Make shared ownership explicit at retained clones.
//   Sites 94, 99, 118, 122, 197, 202, 213, 215, 404, 408, 481, 486, 496, 498, 666, 671, 678, 681,
//   800, 801, 805, 806.
// - [Clippy probe: clippy::panic] `panic` should not be present in production code. Sites 344, 545,
//   581, 620, 622, 710, 731, 770, 824.
// - [Clippy probe: clippy::single_match] you seem to be trying to use `match` for destructuring a
//   single pattern. Consider using `if let`. Sites 579.

#![cfg(test)]

use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use engine::Engine;
use engine::actions::Action;
use engine::trust::Signer;
use engine::wire::{ALPN_LIVE, Reach, Wire};
use iroh::{EndpointAddr, SecretKey};
use protein::Protein;
use serde_json::Value;
use transport::live::LiveHost;
use transport::protocol::{ClientMessage, ServerMessage};

#[path = "live_workflow/reused_action.rs"]
mod reused_action;

async fn cell(base_url: &str) -> (Arc<Engine>, String) {
    let e = Engine::open_memory().await.expect("engine opens");
    let organ = store::organs::ensure_local(&e.store.pool, base_url)
        .await
        .expect("local organ")
        .uid;
    e.set_signer(Signer::generate(&organ, "k1"))
        .await
        .expect("signer");
    (Arc::new(e), organ)
}

async fn guest_role(engine: &Engine, person: &str) {
    let role = store::auth::ensure_role(&engine.store.pool, "guest")
        .await
        .unwrap();
    for action in ["read", "create"] {
        let permission = store::auth::ensure_permission(&engine.store.pool, "record", action)
            .await
            .unwrap();
        store::auth::grant(&engine.store.pool, role, permission)
            .await
            .unwrap();
    }
    store::auth::set_user_role(&engine.store.pool, person, role)
        .await
        .unwrap();
}

fn loopback(wire: &Wire) -> EndpointAddr {
    let port = wire
        .endpoint()
        .bound_sockets()
        .into_iter()
        .map(|addr| addr.port())
        .next()
        .expect("bound");
    EndpointAddr::new(wire.node_id())
        .with_ip_addr(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
}

async fn know(us: &Engine, organ_uid: &str, node_id: &str) {
    store::organs::add_contact(&us.store.pool, organ_uid, None, "peer", "", 0)
        .await
        .expect("contact");
    store::organs::set_node_id(&us.store.pool, organ_uid, Some(node_id))
        .await
        .expect("node id");
    store::organs::set_trust(&us.store.pool, organ_uid, "known")
        .await
        .expect("trust");
    store::organs::set_sync_policy(&us.store.pool, organ_uid, true, true)
        .await
        .expect("policy");
}

async fn say(send: &mut iroh::endpoint::SendStream, message: &ClientMessage) {
    let body = serde_json::to_vec(message).expect("serialize");
    send.write_all(&(body.len() as u32).to_be_bytes())
        .await
        .expect("write length");
    send.write_all(&body).await.expect("write body");
}

async fn hear(recv: &mut iroh::endpoint::RecvStream) -> ServerMessage {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.expect("read length");
    let mut buf = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut buf).await.expect("read body");
    serde_json::from_slice(&buf).expect("parse server message")
}

#[tokio::test]
async fn reactive_outbox_reuses_the_live_connection_and_clears_its_rows() {
    let (host, host_organ) = cell("http://host.test").await;
    let (guest, guest_organ) = cell("http://guest.test").await;
    let host_wire = Arc::new(
        Wire::bind(host.clone(), SecretKey::from_bytes(&[61; 32]), Reach::Local)
            .await
            .expect("host binds"),
    );
    let guest_wire = Wire::bind(
        guest.clone(),
        SecretKey::from_bytes(&[62; 32]),
        Reach::Local,
    )
    .await
    .expect("guest binds");
    know(&host, &guest_organ, &guest_wire.node_id().to_string()).await;
    know(&guest, &host_organ, &host_wire.node_id().to_string()).await;
    host.act(
        Action::GrantOrganLogin {
            organ: guest_organ,
            person_name: "Marcia".into(),
        },
        None,
    )
    .await
    .expect("grant login");

    host_wire.set_live_handler(LiveHost::new(
        host.clone(),
        Arc::new(transport::LaneHub::new()),
    ));
    let serving = {
        let host_wire = host_wire.clone();
        tokio::spawn(async move { host_wire.serve().await })
    };
    let connection = guest_wire
        .endpoint()
        .connect(loopback(&host_wire), ALPN_LIVE)
        .await
        .expect("live dial");
    let (mut live_send, mut live_recv) = connection.accept_bi().await.expect("Protein stream");
    say(
        &mut live_send,
        &ClientMessage::Unsubscribe { id: "wake".into() },
    )
    .await;
    assert!(matches!(
        hear(&mut live_recv).await,
        ServerMessage::LiveHello {
            login_required: false
        }
    ));
    assert!(matches!(
        hear(&mut live_recv).await,
        ServerMessage::SessionChallenge { .. }
    ));
    guest_wire.remember_live_connection(&host_organ, &connection);

    store::organs::set_node_id(&guest.store.pool, &host_organ, None)
        .await
        .expect("remove fallback address");
    store::records::create(
        &guest.store.pool,
        store::records::NewRecord {
            slug: Some("live-reused"),
            kind: nucleus::RecordKind::Plain,
            head: "Rode the live connection",
            body: "one connection",
            quantity: store::exact::zero(),
        },
    )
    .await
    .expect("write");
    assert!(
        !store::sync_ops::outbox_due(&guest.store.pool)
            .await
            .expect("queued")
            .is_empty(),
        "the test needs a reactive row to deliver"
    );

    assert_eq!(guest_wire.push_outbox().await.expect("drain"), 1);
    assert!(
        store::sync_ops::outbox_due(&guest.store.pool)
            .await
            .expect("drained")
            .is_empty(),
        "a live delivery must run the same seq-guarded outbox delete"
    );
    assert!(
        store::records::resolve(&host.store.pool, "live-reused")
            .await
            .expect("host read")
            .is_some(),
        "the delta did not arrive over the live connection"
    );

    let uid = store::records::resolve(&guest.store.pool, "live-reused").await.unwrap().unwrap().uid;
    let before_ack = store::organs::contact(&guest.store.pool, &host_organ).await.unwrap().unwrap().peer_acked_seq;
    guest.act(Action::CreateRecord {
        slug: Some("quiet-record".into()), kind: nucleus::RecordKind::Plain,
        head: "Outside the editor".into(), body: String::new(), quantity: 0.0,
    }, None).await.unwrap();
    guest.act(Action::EditRecordText {
        target: uid.clone(), head: None, body: Some("Visible to the editor".into()),
    }, None).await.unwrap();
    assert_eq!(guest_wire.push_live_edits(std::slice::from_ref(&uid)).await.unwrap(), 1);
    assert_eq!(store::records::get(&host.store.pool, &uid).await.unwrap().unwrap().body, "Visible to the editor");
    assert!(store::records::resolve(&host.store.pool, "quiet-record").await.unwrap().is_none());
    let acknowledged = store::organs::contact(&guest.store.pool, &host_organ).await.unwrap().unwrap().peer_acked_seq;
    assert_eq!(acknowledged, before_ack, "the ordinary queue still holds earlier edits");

    connection.close(0u32.into(), b"test complete");
    serving.abort();
}

#[tokio::test]
async fn a_contact_with_a_login_drives_a_live_session_over_iroh() {
    let (host, host_organ) = cell("http://host.test").await;
    let (guest, guest_organ) = cell("http://guest.test").await;

    let host_wire = Arc::new(
        Wire::bind(host.clone(), SecretKey::from_bytes(&[71; 32]), Reach::Local)
            .await
            .expect("host binds"),
    );
    let guest_wire = Wire::bind(
        guest.clone(),
        SecretKey::from_bytes(&[72; 32]),
        Reach::Local,
    )
    .await
    .expect("guest binds");

    know(&host, &guest_organ, &guest_wire.node_id().to_string()).await;
    know(&guest, &host_organ, &host_wire.node_id().to_string()).await;

    let hub = Arc::new(transport::LaneHub::new());
    host_wire.set_live_handler(LiveHost::new(host.clone(), hub.clone()));
    let serving = {
        let host_wire = host_wire.clone();
        tokio::spawn(async move { host_wire.serve().await })
    };
    let host_addr = loopback(&host_wire);

    {
        let connection = guest_wire
            .endpoint()
            .connect(host_addr.clone(), ALPN_LIVE)
            .await
            .expect("dial");
        let (_send, mut recv) = connection.accept_bi().await.expect("stream");
        assert!(
            matches!(
                hear(&mut recv).await,
                ServerMessage::LiveHello {
                    login_required: true
                }
            ),
            "a known contact with NO login granted must be asked to log in",
        );
        let leaked =
            tokio::time::timeout(std::time::Duration::from_millis(300), hear(&mut recv)).await;
        assert!(
            leaked.is_err(),
            "nothing may be served before the login: got {leaked:?}",
        );
        connection.close(0u32.into(), b"done");
    }

    let person = host
        .act(
            Action::GrantOrganLogin {
                organ: guest_organ.clone(),
                person_name: "Marcia".into(),
            },
            None,
        )
        .await
        .expect("grant")
        .created
        .expect("the Person uid comes back");
    guest_role(&host, &person).await;

    assert_eq!(
        store::logins::person_for_organ(&host.store.pool, &guest_organ)
            .await
            .expect("lookup"),
        Some(person.clone())
    );

    let connection = guest_wire
        .endpoint()
        .connect(host_addr, ALPN_LIVE)
        .await
        .expect("live dial");
    let (mut send, mut recv) = connection.accept_bi().await.expect("session stream");
    say(
        &mut send,
        &ClientMessage::Subscribe {
            id: "q".into(),
            protein: serde_json::from_value(serde_json::json!({
                "source": "record",
                "where": [{ "kind_eq": "plain" }],
            }))
            .expect("protein"),
        },
    )
    .await;

    let mut snapshot = None;
    for _ in 0..3 {
        match hear(&mut recv).await {
            ServerMessage::Snapshot { id, rows } => {
                assert_eq!(id, "q");
                snapshot = Some(rows);
                break;
            }
            _ => continue,
        }
    }
    let rows = snapshot.expect("the live session answers a Protein subscription");

    assert!(
        rows.is_empty(),
        "a live guest sees what their Person may see — granting a login is not \
         granting sight of everything: {rows:?}"
    );

    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        // General refreshes only send subscriptions whose rows changed.
        let concepts: Protein = serde_json::from_value(
            serde_json::json!({"source": "concept", "fields": ["uid"]}),
        )
        .expect("concept query");
        let mut pending = HashSet::new();
        for index in 0..40 {
            let id = format!("many-{index}");
            say(
                &mut send,
                &ClientMessage::Subscribe {
                    id: id.clone(),
                    protein: concepts.clone(),
                },
            )
            .await;
            assert!(matches!(
                hear(&mut recv).await,
                ServerMessage::Snapshot { id: reply, .. } if reply == id
            ));
            pending.insert(id);
        }
        let partial = serde_json::to_vec(&ClientMessage::Subscribe {
            id: "after-fragment".into(),
            protein: concepts,
        })
        .expect("encode fragmented subscription");
        let header = u32::try_from(partial.len()).expect("frame size").to_be_bytes();
        let (prefix, suffix) = header.split_at(2);
        send.write_all(prefix).await.expect("write partial header");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let result = host
            .act(
                Action::CreateConcept {
                    lingua: "g_local".into(),
                    name: "live-refresh".into(),
                    parents: Vec::new(),
                },
                None,
            )
            .await
            .expect("create the concept that changes the subscribed rows");
        assert!(result.facts.is_empty());
        let created = result.created.expect("created concept uid");
        while !pending.is_empty() {
            let ServerMessage::Snapshot { id, rows } = hear(&mut recv).await else {
                panic!("expected recovered view")
            };
            assert!(pending.remove(&id), "unexpected or duplicate refresh: {id}");
            assert!(rows.iter().any(|row| row.get("uid").and_then(Value::as_str) == Some(&created)));
        }
        send.write_all(suffix).await.expect("finish the header");
        send.write_all(&partial).await.expect("write the frame body");
        assert!(matches!(hear(&mut recv).await, ServerMessage::Snapshot { id, .. } if id == "after-fragment"));
    })
    .await
    .expect("a refresh larger than the outbound queue must finish");

    host.act(
        Action::RevokeOrganLogin {
            organ: guest_organ.clone(),
        },
        None,
    )
    .await
    .expect("revoke");
    assert!(
        store::logins::person_for_organ(&host.store.pool, &guest_organ)
            .await
            .expect("lookup")
            .is_none()
    );

    serving.abort();
}

#[tokio::test]
async fn an_unvetted_contact_cannot_be_given_a_login() {
    let (host, _) = cell("http://host.test").await;
    store::organs::add_contact(&host.store.pool, "o-stranger", None, "Stranger", "", 1)
        .await
        .expect("contact");
    store::organs::set_trust(&host.store.pool, "o-stranger", "unknown")
        .await
        .expect("trust");

    let refused = host
        .act(
            Action::GrantOrganLogin {
                organ: "o-stranger".into(),
                person_name: "Whoever".into(),
            },
            None,
        )
        .await;
    assert!(
        refused.is_err(),
        "reaching the thread door is not the same as being allowed inside"
    );
}

#[tokio::test]
async fn granting_a_login_leaves_the_conversation_untouched() {
    let (host, host_organ) = cell("http://host.test").await;
    let (guest, guest_organ) = cell("http://guest.test").await;

    let host_wire = Wire::bind(host.clone(), SecretKey::from_bytes(&[73; 32]), Reach::Local)
        .await
        .expect("host binds");
    let guest_wire = Wire::bind(
        guest.clone(),
        SecretKey::from_bytes(&[74; 32]),
        Reach::Local,
    )
    .await
    .expect("guest binds");
    know(&host, &guest_organ, &guest_wire.node_id().to_string()).await;
    know(&guest, &host_organ, &host_wire.node_id().to_string()).await;
    host_wire.remember_addr(loopback(&guest_wire));

    let (conversation, thread) = host
        .start_conversation(&guest_organ, "Beach plans")
        .await
        .expect("conversation");
    store::replica::offer(&guest.store.pool, &conversation, &host_organ)
        .await
        .expect("offer");
    guest
        .accept_conversation(&conversation, &host_organ)
        .await
        .expect("accept");
    store::replica::accept(&host.store.pool, &conversation, &guest_organ)
        .await
        .expect("host learns");

    host.act(
        Action::GrantOrganLogin {
            organ: guest_organ.clone(),
            person_name: "Marcia".into(),
        },
        None,
    )
    .await
    .expect("grant");

    host.send_message(&thread, "me", "still talking")
        .await
        .expect("message");
    let serving = {
        let guest_wire = guest_wire.clone();
        tokio::spawn(async move { guest_wire.serve().await })
    };
    for _ in 0..5 {
        if host_wire.sync_once().await.expect("sync") == 0 {
            break;
        }
    }

    let messages: i64 = store::sqlx::query_scalar(
        "SELECT COUNT(*) FROM record WHERE kind = 'message' AND replica_root = ?",
    )
    .bind(&conversation)
    .fetch_one(&guest.store.pool)
    .await
    .expect("count");
    assert_eq!(
        messages, 1,
        "a login is an addition to the relationship, not a replacement for it"
    );

    serving.abort();
}

#[tokio::test]
async fn a_live_guest_acts_on_the_host_and_the_write_lands_there() {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    use ed25519_dalek::{Signer as _, SigningKey};

    let (host, host_organ) = cell("http://host.test").await;
    let (guest, guest_organ) = cell("http://guest.test").await;

    let host_wire = Arc::new(
        Wire::bind(host.clone(), SecretKey::from_bytes(&[81; 32]), Reach::Local)
            .await
            .expect("host binds"),
    );
    let guest_wire = Wire::bind(
        guest.clone(),
        SecretKey::from_bytes(&[82; 32]),
        Reach::Local,
    )
    .await
    .expect("guest binds");
    know(&host, &guest_organ, &guest_wire.node_id().to_string()).await;
    know(&guest, &host_organ, &host_wire.node_id().to_string()).await;

    let hub = Arc::new(transport::LaneHub::new());
    host_wire.set_live_handler(LiveHost::new(host.clone(), hub.clone()));
    let serving = {
        let host_wire = host_wire.clone();
        tokio::spawn(async move { host_wire.serve().await })
    };
    let host_addr = loopback(&host_wire);

    let person = host
        .act(
            Action::GrantOrganLogin {
                organ: guest_organ.clone(),
                person_name: "Marcia".into(),
            },
            None,
        )
        .await
        .expect("grant")
        .created
        .expect("the Person uid comes back");
    guest_role(&host, &person).await;

    let connection = guest_wire
        .endpoint()
        .connect(host_addr, ALPN_LIVE)
        .await
        .expect("live dial");
    let (mut send, mut recv) = connection.accept_bi().await.expect("session stream");

    say(&mut send, &ClientMessage::Unsubscribe { id: "wake".into() }).await;
    assert!(
        matches!(
            hear(&mut recv).await,
            ServerMessage::LiveHello {
                login_required: false
            }
        ),
        "a granted device must be told it is already in, not asked for a password",
    );
    let (session_id, challenge, announced_person) = match hear(&mut recv).await {
        ServerMessage::SessionChallenge {
            session_id,
            challenge,
            person,
            signing_required,
            ..
        } => {
            assert!(signing_required, "a live guest must sign its Actions");
            (session_id, challenge, person)
        }
        other => panic!("expected the session challenge first, got {other:?}"),
    };
    assert_eq!(
        announced_person.as_deref(),
        Some(person.as_str()),
        "the host must announce the Person the login bound, so the guest signs for the right identity",
    );

    let key = SigningKey::from_bytes(&[9u8; 32]);
    let public_key_base64 = B64.encode(key.verifying_key().as_bytes());
    let key_id = "guest-key-1".to_string();
    let proof_signature = B64.encode(
        key.sign(&nucleus::action_intent::session_authentication_bytes(
            &session_id,
            &challenge,
            &person,
            &key_id,
            &public_key_base64,
        ))
        .to_bytes(),
    );
    say(
        &mut send,
        &ClientMessage::SessionAuthenticate {
            id: "auth".into(),
            session_id: session_id.clone(),
            session_challenge: challenge.clone(),
            person_uid: person.clone(),
            key_id: key_id.clone(),
            public_key_base64,
            signature: proof_signature,
        },
    )
    .await;
    match hear(&mut recv).await {
        ServerMessage::Error { message, code, .. } => {
            panic!("key registration refused: {message} ({code:?})")
        }
        _ => {}
    }

    let action_base64 = B64.encode(
        serde_json::to_vec(&serde_json::json!({
            "action": "create-record",
            "kind": "plain",
            "head": "Written by the guest",
        }))
        .expect("action json"),
    );
    let message_id = "act-1".to_string();
    let signature = B64.encode(
        key.sign(&nucleus::action_intent::signing_bytes(
            &session_id,
            &challenge,
            1,
            &message_id,
            &action_base64,
        ))
        .to_bytes(),
    );
    say(
        &mut send,
        &ClientMessage::SignedAct {
            id: message_id.clone(),
            session_id,
            session_challenge: challenge,
            sequence: 1,
            action_base64,
            signature,
        },
    )
    .await;
    match hear(&mut recv).await {
        ServerMessage::ActionOk { .. } => {}
        ServerMessage::Error { message, code, .. } => {
            panic!("the guest's signed Action was refused: {message} ({code:?})")
        }
        other => panic!("expected ActionOk, got {other:?}"),
    }

    let written = store::records::list_all(&host.store.pool)
        .await
        .expect("host records")
        .into_iter()
        .find(|record| record.head == "Written by the guest")
        .expect("the guest's record must exist on the host");

    let actor: Option<String> =
        store::sqlx::query_scalar("SELECT actor_uid FROM fact WHERE record_uid = ? LIMIT 1")
            .bind(&written.uid)
            .fetch_one(&host.store.pool)
            .await
            .expect("fact actor");
    assert_eq!(
        actor.as_deref(),
        Some(person.as_str()),
        "the guest's write must be attributed to their bound Person",
    );

    serving.abort();
}

#[tokio::test]
async fn a_stranger_with_a_password_gets_in_and_a_wrong_one_never_does() {
    let (host, _host_organ) = cell("http://host.test").await;
    let (guest, _guest_organ) = cell("http://guest.test").await;

    let admin_role = store::auth::ensure_role(&host.store.pool, store::auth::ADMIN_ROLE)
        .await
        .expect("role");
    let hash = utils::auth::hash_password("correct horse battery").expect("hash");
    store::auth::create_person_login(&host.store.pool, "Eduardo", "eduardo", &hash, admin_role)
        .await
        .expect("credential");
    let person = store::auth::user_by_username(&host.store.pool, "eduardo")
        .await
        .expect("lookup")
        .expect("there")
        .uid;

    let host_wire = Arc::new(
        Wire::bind(host.clone(), SecretKey::from_bytes(&[81; 32]), Reach::Local)
            .await
            .expect("host binds"),
    );
    let guest_wire = Wire::bind(
        guest.clone(),
        SecretKey::from_bytes(&[82; 32]),
        Reach::Local,
    )
    .await
    .expect("guest binds");
    let hub = Arc::new(transport::LaneHub::new());
    host_wire.set_live_handler(LiveHost::new(host.clone(), hub.clone()));
    let host_addr = loopback(&host_wire);
    let serving = {
        let host_wire = host_wire.clone();
        tokio::spawn(async move { host_wire.serve().await })
    };

    {
        let connection = guest_wire
            .endpoint()
            .connect(host_addr.clone(), ALPN_LIVE)
            .await
            .expect("dial");
        let (mut send, mut recv) = connection.accept_bi().await.expect("stream");
        assert!(
            matches!(
                hear(&mut recv).await,
                ServerMessage::LiveHello {
                    login_required: true
                }
            ),
            "a peer with no granted binding must be asked to log in"
        );
        say(
            &mut send,
            &ClientMessage::LiveLogin {
                username: "eduardo".into(),
                password: "hunter2".into(),
            },
        )
        .await;
        let ServerMessage::LiveLoginError { message } = hear(&mut recv).await else {
            panic!("a wrong password must be refused");
        };
        assert_eq!(message, "Invalid username or password");
        connection.close(0u32.into(), b"refused");

        let connection2 = guest_wire
            .endpoint()
            .connect(host_addr.clone(), ALPN_LIVE)
            .await
            .expect("dial");
        let (mut send, mut recv) = connection2.accept_bi().await.expect("stream");
        let _ = hear(&mut recv).await;
        say(
            &mut send,
            &ClientMessage::LiveLogin {
                username: "nobody-at-all".into(),
                password: "hunter2".into(),
            },
        )
        .await;
        let ServerMessage::LiveLoginError { message: other } = hear(&mut recv).await else {
            panic!("an unknown user must be refused");
        };
        assert_eq!(
            other, message,
            "the refusal must not reveal whether the username exists"
        );
        connection2.close(0u32.into(), b"refused");

        let oversized = guest_wire
            .endpoint()
            .connect(host_addr.clone(), ALPN_LIVE)
            .await
            .unwrap();
        let (mut send, mut recv) = oversized.accept_bi().await.unwrap();
        let _ = hear(&mut recv).await;
        send.write_all(&1_000_000u32.to_be_bytes()).await.unwrap();
        assert!(matches!(
            hear(&mut recv).await,
            ServerMessage::LiveLoginError { .. }
        ));
        oversized.close(0u32.into(), b"refused");
    }

    let connection = guest_wire
        .endpoint()
        .connect(host_addr, ALPN_LIVE)
        .await
        .expect("dial");
    let (mut send, mut recv) = connection.accept_bi().await.expect("stream");
    let _ = hear(&mut recv).await;
    say(
        &mut send,
        &ClientMessage::LiveLogin {
            username: "eduardo".into(),
            password: "correct horse battery".into(),
        },
    )
    .await;
    let ServerMessage::LiveLoginOk { person: got, .. } = hear(&mut recv).await else {
        panic!("the right password must get in");
    };
    assert_eq!(got, person, "and act as the Person that credential names");

    let mut bound = None;
    for _ in 0..3 {
        if let ServerMessage::SessionChallenge {
            person: challenged,
            signing_required,
            ..
        } = hear(&mut recv).await
        {
            assert!(signing_required, "a remote session must sign its Actions");
            bound = challenged;
            break;
        }
    }
    assert_eq!(
        bound,
        Some(person),
        "the session is bound to the Person the password proved, not to any key"
    );

    serving.abort();
}

#[tokio::test]
async fn native_live_client_authenticates_signs_actions_and_obeys_revocation() {
    let (host, _) = cell("http://native-host.test").await;
    let (guest, guest_organ) = cell("http://native-guest.test").await;
    let host_wire = Arc::new(
        Wire::bind(host.clone(), SecretKey::from_bytes(&[81; 32]), Reach::Local)
            .await
            .unwrap(),
    );
    let guest_wire = Wire::bind(
        guest.clone(),
        SecretKey::from_bytes(&[82; 32]),
        Reach::Local,
    )
    .await
    .unwrap();
    know(&host, &guest_organ, &guest_wire.node_id().to_string()).await;
    let person = host
        .act(
            Action::GrantOrganLogin {
                organ: guest_organ.clone(),
                person_name: "Native visitor".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    guest_role(&host, &person).await;
    host_wire.set_live_handler(LiveHost::new(
        host.clone(),
        Arc::new(transport::LaneHub::new()),
    ));
    let serving = {
        let wire = host_wire.clone();
        tokio::spawn(async move { wire.serve().await })
    };
    let connection = guest_wire
        .endpoint()
        .connect(loopback(&host_wire), ALPN_LIVE)
        .await
        .unwrap();
    let (requests, outgoing) = tokio::sync::mpsc::channel(16);
    let (responses, mut incoming) = tokio::sync::mpsc::channel(16);
    let client = tokio::spawn(transport::live_client::drive(
        connection,
        outgoing,
        responses,
        || {},
    ));
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        assert!(matches!(incoming.recv().await.unwrap(), ServerMessage::SessionAuthenticated { person: actor, .. } if actor == person));
        requests.send(ClientMessage::Subscribe { id: "native-view".into(), protein: serde_json::from_value(serde_json::json!({"source":"record","fields":["head","quantity"],"where":[{"kind_eq":"plain"}]})).unwrap() }).await.unwrap();
        assert!(matches!(incoming.recv().await.unwrap(), ServerMessage::Snapshot { rows, .. } if rows.is_empty()));
        requests.send(ClientMessage::Subscribe { id: "native-other-view".into(), protein: serde_json::from_value(serde_json::json!({"source":"record","fields":["uid"],"limit":1,"where":[{"kind_eq":"plain"}]})).unwrap() }).await.unwrap();
        assert!(matches!(incoming.recv().await.unwrap(), ServerMessage::Snapshot { id, rows } if id == "native-other-view" && rows.is_empty()));
        requests.send(ClientMessage::Unsubscribe { id: "native-view".into() }).await.unwrap();
        requests.send(ClientMessage::Subscribe { id: "native-other-view".into(), protein: serde_json::from_value(serde_json::json!({"source":"record","fields":["uid"],"limit":2,"where":[{"kind_eq":"plain"}]})).unwrap() }).await.unwrap();
        assert!(matches!(incoming.recv().await.unwrap(), ServerMessage::Snapshot { id, rows } if id == "native-other-view" && rows.is_empty()));
        requests.send(ClientMessage::Act { id: "native-create".into(), action: Action::CreateRecord { slug: Some("native-created".into()), kind: nucleus::RecordKind::Plain, head: "From native".into(), body: String::new(), quantity: 1.0 } }).await.unwrap();
        loop {
            match incoming.recv().await.unwrap() {
                ServerMessage::ActionOk { id, .. } if id == "native-create" => break,
                ServerMessage::Error { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
        assert!(store::records::resolve(&host.store.pool, "native-created").await.unwrap().is_some());
        host.act(Action::RevokeOrganLogin { organ: guest_organ }, None).await.unwrap();
        assert!(client.await.unwrap().is_err());
    }).await.unwrap();
    serving.abort();
}
