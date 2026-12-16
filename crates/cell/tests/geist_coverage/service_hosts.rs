//! Real private hosts. Nothing sends content to a provider, opens a
//! microphone, starts a scheduler or binds an external peer socket.
use super::*;

pub(super) async fn presentation(engine: &Engine, owner: &dyn Owner, out: &mut Receipts, uid: &str) {
    let component = nucleus::component::ComponentState::Text { text: "Private receipt".into() };
    let args = json!({"id":"present","action":Action::PresentComponent {
        target:uid.into(), component:component.clone(),
    }});
    let present = call("present", "act", args.clone());
    let checked = owner.handle(None, Intent::Check(present.clone())).await.unwrap();
    let error = owner.handle(None, apply(&present, checked["guard"].clone())).await.unwrap_err();
    assert!(error.contains("No native interface"), "{error}");
    let events = call("present", "events", json!({"after":0}));
    assert_eq!(owner.handle(None, Intent::Read(events.clone())).await.unwrap()["rows"],json!([]));
    let mut receiver = engine.subscribe_components();
    let rows = request(owner, out, "present", "act", args).await;
    assert_eq!(rows[0]["type"], "action_ok");
    let delivered = receiver.try_recv().unwrap();
    assert_eq!(delivered.slot, format!("{uid}:{}", component.kind()));
    assert_eq!(delivered.component, component);
    assert!(receiver.try_recv().is_err());
    let frame = documents::event(owner, out, "present", "present_component", None).await;
    assert_eq!(frame["presentation"], json!(delivered));
    owner.handle(None, Intent::Release(binding("present"))).await.unwrap();
    assert_eq!(owner.handle(None, Intent::Read(events)).await.unwrap()["rows"],json!([]));
}

pub(super) async fn notifications(engine: &Engine, owner: &dyn Owner, out: &mut Receipts, uid: &str) {
    let pool = &engine.store.pool;
    let organ = store::organs::local(pool).await.unwrap().unwrap().uid;
    let invite = store::invites::put(pool, &organ, uid, "Private conversation").await.unwrap().unwrap();
    let read = call("", "notifications", Value::Null);
    assert!(owner.handle(Some("foreign-reader"), Intent::Read(read.clone())).await.is_err());
    assert!(engine::operation_origin::fiote("agent", "thread",
        owner.handle(None, Intent::Read(read.clone()))).await.is_err());
    assert!(owner.handle(None, Intent::Read(call("space","notifications",Value::Null))).await.is_err());
    let frame = owner.handle(None, Intent::Read(read)).await.unwrap();
    assert_eq!(frame["type"], "notifications");
    let item = frame["items"].as_array().unwrap().iter().find(|v| v["id"] == invite.record_uid).unwrap();
    assert_eq!(item["kind"], "thread_invite");
    assert_eq!(item["recordId"], uid);
    assert_eq!(item["organId"], organ);
    out.insert("replies/notifications".into(), json!({
        "kind":"native operator notifications",
        "digest":nucleus::json::sha256_hex(&frame).unwrap(),
        "refusal":"delegated principals, Fiote origins and named streams refused",
    }));
}

pub(super) async fn workspace(engine: &Engine, owner: &dyn Owner, out: &mut Receipts) {
    use engine::workspace_sync::{Client, Command, Request};
    let created = engine.act(Action::Workspace { request: Request {
        client: Client::default(), command: Command::Create {
            name: "Private subscription".into(),
            policy: json!({"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[]}}),
        },
    }}, None).await.unwrap();
    let uid = created.created.unwrap();
    let args = json!({"id":"space", "workspace":uid, "client":Client::default()});
    let messages = request(owner, out, "space", "workspace_subscribe", args.clone()).await;
    let reply = &messages[0];
    assert_eq!(reply["type"], "workspace");
    assert_eq!(reply["workspace"]["uid"], uid);
    assert_eq!(reply["workspace"]["revision"], 1);
    assert_eq!(reply["workspace"]["layout"]["elements"], json!([]));
    let mut incompatible = args;
    incompatible["client"]["protocol"] = json!(0);
    let rejected = call("space", "workspace_subscribe", incompatible);
    let checked = owner.handle(None, Intent::Check(rejected.clone())).await.unwrap();
    assert!(owner.handle(None, apply(&rejected, checked["guard"].clone())).await.is_err());
}

pub(super) async fn assistant(
    runtime: &cell::CellRuntime,
    dir: &std::path::Path,
    out: &mut Receipts,
) {
    let mut local = runtime.clone();
    let agent = local.engine.act(Action::CreateAgent {
        head: "Private assistant".into(), operated_by: None,
    }, None).await.unwrap().created.unwrap();
    // Agent records join the roster only after attaching Fiote behavior.
    local.engine.act(Action::ConfigureFiote {
        target:agent.clone(), prompt_parent:None, run_assigned:false,
    }, None).await.unwrap();
    let fiote = cell::fiote::Host::open(local.engine.clone(), dir.join("fixture-fiote")).await.unwrap();
    local.fiote = Some(Arc::new(fiote));
    local.speech = Some(Arc::new(cell::speech::Host::open(dir.join("fixture-speech.json"))
        .unwrap().with_fiote(local.fiote.clone())));
    let owner = local.geist_service_owner();
    for (member, operation) in [("fiote", "Directory"), ("speech", "Inspect")] {
        let args = json!({"id":member,"request":operation});
        let remote = call("local", member, args.clone());
        assert!(owner.handle(Some("foreign"), Intent::Check(remote)).await.is_err());
        let rows = request(owner.as_ref(), out, "local", member, args).await;
        assert_eq!(rows[0]["type"], member);
        let status = &rows[0]["status"];
        if member == "fiote" {
            // Directory selects the designated intake. Inspect the new
            // roster entry by ID independently of intake ordering.
            assert!(status["fiotes"].as_array().unwrap().iter()
                .any(|item| item["record"] == agent && item["title"] == "Private assistant"));
            let inspect = json!({"id":"chosen","request":{"Inspect":{"record":agent}}});
            let chosen = request(owner.as_ref(), out, "local", member, inspect).await;
            assert_eq!(chosen[0]["status"]["record"], agent);
            assert_eq!(chosen[0]["status"]["running"], json!([]));
            assert_eq!(chosen[0]["status"]["has_key"], false);
        } else {
            assert!(status["mode"].is_string());
            assert!(status["job"].is_null());
            assert!(status["listening"].is_object());
        }
    }
    owner.handle(None, Intent::Release(binding("local"))).await.unwrap();
}
