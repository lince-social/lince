//! Authentication cannot be delegated to a behavior. Exercise these frames
//! over their real loopback-only Live transport and reject the exact same
//! requests at the service owner. No frame or credential enters a receipt.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use engine::{trust::Signer, wire::{ALPN_LIVE, PeerAddr, PrivateWireConfig, Wire, node_secret}};
use nucleus::action_intent::{ActionIntentSessionProof, signing_bytes};
use std::{net::SocketAddr, time::Duration};
use transport::{ClientMessage, ServerMessage, live::LiveHost};

async fn local_wire(engine: Arc<Engine>, key: &std::path::Path) -> Wire {
    let config = PrivateWireConfig::new(SocketAddr::from(([127,0,0,1], 0)), true);
    let wire = Wire::bind_private(engine, node_secret(key).unwrap(), config).await.unwrap();
    assert!(wire.endpoint().bound_sockets().iter().all(|a| a.ip().is_loopback()));
    wire
}

async fn reject_delegation(owner: &dyn Owner, frame: &ClientMessage) {
    let mut args = json!(frame);
    let tag = args.as_object_mut().unwrap().remove("type").unwrap();
    let member = tag.as_str().unwrap();
    let request = call("identity", member, args);
    let reason = owner.handle(None, Intent::Check(request.clone())).await.unwrap_err();
    assert!(reason.starts_with("Complete identity proof"));
    assert!(owner.handle(None, apply(&request, Value::Null)).await.is_err());
}

fn observed(out: &mut Receipts, member: &str, fact: &str) {
    let proof = json!({"kind":"authenticated private loopback session", "observed":fact,
        "refusal":"matching service request rejected during Check and Apply"});
    assert!(out.insert(member.into(), proof).is_none());
}

pub(super) async fn exercise(engine: &Arc<Engine>, owner: &dyn Owner, out: &mut Receipts) {
    let home = tempfile::tempdir().unwrap();
    let pool = &engine.store.pool;
    let role = store::auth::ensure_role(pool, "private-live-reader").await.unwrap();
    for action in ["read", "create"] {
        let permission = store::auth::ensure_permission(pool, "record", action).await.unwrap();
        store::auth::grant(pool, role, permission).await.unwrap();
    }
    let username = "private-reader";
    let password = nucleus::new_uid("private");
    let hash = utils::auth::hash_password(&password).unwrap();
    let person = store::auth::create_person_login(pool, "Private reader", username, &hash, role)
        .await.unwrap();
    let host = Arc::new(local_wire(engine.clone(), &home.path().join("host.key")).await);
    let other = Arc::new(Engine::open_memory().await.unwrap());
    let guest = local_wire(other, &home.path().join("guest.key")).await;
    host.set_live_handler(LiveHost::new(engine.clone(), Arc::new(transport::LaneHub::new())));
    let address = PeerAddr::new(host.node_id()).with_ip_addr(host.endpoint().bound_sockets()[0]);
    let server = {
        let wire = host.clone();
        tokio::spawn(async move { wire.serve().await })
    };
    // Use the exact length-prefixed frames of the Live client. The fixture
    // needs to observe both halves of the challenge and the replay refusal.
    macro_rules! write {
        ($stream:expr, $frame:expr) => {{
            let request = &$frame;
            reject_delegation(owner, request).await;
            let body = serde_json::to_vec(request).unwrap();
            $stream.write_all(&(body.len() as u32).to_be_bytes()).await.unwrap();
            $stream.write_all(&body).await.unwrap();
        }};
    }
    macro_rules! read {
        ($stream:expr) => {{
            let mut size = [0; 4];
            $stream.read_exact(&mut size).await.unwrap();
            let length = u32::from_be_bytes(size) as usize;
            assert!((1..=8*1024*1024).contains(&length));
            let mut data = vec![0; length];
            $stream.read_exact(&mut data).await.unwrap();
            serde_json::from_slice::<ServerMessage>(&data).unwrap()
        }};
    }
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        let open = || guest.endpoint().connect(address.clone(), ALPN_LIVE);
        let refused = open().await.unwrap();
        let (mut sender, mut receiver) = refused.accept_bi().await.unwrap();
        assert!(matches!(read!(receiver), ServerMessage::LiveHello { login_required: true }));
        write!(sender, ClientMessage::LiveLogin {
            username:username.into(), password:nucleus::new_uid("wrong"),
        });
        assert!(matches!(read!(receiver), ServerMessage::LiveLoginError { .. }));
        refused.close(0u32.into(), b"end failed login");
        observed(out,"replies/live_login_error","invalid private credential refused");
        let connection = open().await.unwrap();
        let (mut sender, mut receiver) = connection.accept_bi().await.unwrap();
        assert!(matches!(read!(receiver), ServerMessage::LiveHello { login_required:true }));
        observed(out,"replies/live_hello","private connection required login");
        write!(sender, ClientMessage::LiveLogin {username:username.into(), password});
        assert!(matches!(read!(receiver), ServerMessage::LiveLoginOk { person: ref uid, .. } if uid == &person));
        observed(out,"services/live_login","new private reader authenticated");
        observed(out,"replies/live_login_ok","Person on first reply matches the granted account");

        let ServerMessage::SessionChallenge {
            session_id, challenge, person:Some(subject), signing_required:true, ..
        } = read!(receiver) else { panic!("missing live signing challenge") };
        assert_eq!(subject, person);
        observed(out,"replies/session_challenge","signing required for the authenticated Person");
        let signer = Signer::generate(&person, &nucleus::new_uid("interface-session"));
        let mut proof = ActionIntentSessionProof {
            session_id:session_id.clone(), session_challenge:challenge.clone(), person_uid:subject,
            key_id:signer.key_id.clone(), public_key_base64:signer.public_key_b64(), signature:String::new(),
        };
        proof.signature = signer.sign_bytes(&proof.signing_bytes());
        write!(sender, ClientMessage::SessionAuthenticate {
            id:"identity".into(),session_id:proof.session_id,session_challenge:proof.session_challenge,
            person_uid:proof.person_uid,key_id:proof.key_id,public_key_base64:proof.public_key_base64,
            signature:proof.signature,
        });
        assert!(matches!(read!(receiver), ServerMessage::SessionAuthenticated {
            id, session_id: ref bound, person:ref actor, key_id
        } if id=="identity" && bound==&session_id && actor==&person && key_id==signer.key_id));
        observed(out,"services/session_authenticate","verified one private session signature");
        observed(out,"replies/session_authenticated","same session, Person and key returned");

        let action = Action::CreateRecord { slug:None, kind:nucleus::RecordKind::Plain,
            head:"Private live receipt".into(), body:String::new(), quantity:1. };
        let action_base64 = STANDARD.encode(serde_json::to_vec(&action).unwrap());
        let id = nucleus::new_uid("interface-action");
        let signature = signer.sign_bytes(&signing_bytes(&session_id, &challenge, 1, &id, &action_base64));
        let signed = ClientMessage::SignedAct { id:id.clone(), session_id, session_challenge:challenge,
            sequence:1, action_base64, signature };
        write!(sender, signed);
        let ServerMessage::ActionOk {id: reply, created:Some(record), ..} = read!(receiver)
            else { panic!("private reader's signed record was not created") };
        assert_eq!(reply, id);
        let actor: Option<String> = store::sqlx::query_scalar(
            "SELECT actor_uid FROM fact WHERE record_uid = ? LIMIT 1"
        ).bind(&record).fetch_one(pool).await.unwrap();
        assert_eq!(actor, Some(person));
        write!(sender, signed);
        assert!(matches!(read!(receiver), ServerMessage::Error {id:reply,..} if reply==id));
        observed(out,"services/signed_act","committed fact attributed to the private reader, replay refused");
        observed(out,"replies/error","native replay error named the submitted Action ID");
        connection.close(0u32.into(), b"end private session");
    }).await;
    server.abort();
    result.expect("private live session failed to finish");
}
