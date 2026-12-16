//! Real private hosts. Nothing sends content to a provider, opens a
//! microphone, starts a scheduler or binds an external peer socket.
use super::*;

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
            assert_eq!(status["record"], agent);
            assert_eq!(status["running"], json!([]));
            assert_eq!(status["has_key"], false);
        } else {
            assert!(status["mode"].is_string());
            assert!(status["job"].is_null());
            assert!(status["listening"].is_object());
        }
    }
    owner.handle(None, Intent::Release(binding("local"))).await.unwrap();
}
