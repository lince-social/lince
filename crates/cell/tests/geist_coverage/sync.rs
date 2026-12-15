//! Exercise the Workspace Sync protocol in one private Cell. A Geist approval
//! authorizes a command. A sensitive workspace change still needs the host's
//! separate review and must leave the hosted revision untouched until then.
use super::*;
use engine::workspace_sync::{Change, Client, Command, Element, Request as SyncRequest};
use management::Receipts;
use nucleus::canvas::{Component, Geometry};
use nucleus::component::ComponentState;

struct Fixture<'a> {
    engine: &'a Engine,
    out: &'a mut Receipts,
}

impl Fixture<'_> {
    fn record(&mut self, request: &SyncRequest, result: &Value, kind: &str) {
        let command = json!(request.command);
        let member = command["operation"].as_str().unwrap();
        let evidence = json!({
            "kind":kind, "digest":nucleus::json::sha256_hex(&(request,result)).unwrap(),
            "refusal":"same typed command from an incompatible workspace protocol",
        });
        self.out.entry(format!("engine.workspace-sync/{member}")).or_insert(evidence);
    }

    async fn read(&mut self, command: Command) -> Value {
        let request = SyncRequest {client:Client::default(),command};
        let read = |r:&SyncRequest| json!({"do":"read","call":{
            "owner":"engine","member":"workspace","version":1,"args":{"request":r}
        }});
        let mut old = request.clone();
        old.client.protocol = 0;
        assert!(send(self.engine,read(&old)).await.is_err());
        let reference = self.engine.act(Action::Workspace {request:request.clone()},None)
            .await.unwrap().data.unwrap();
        let result = send(self.engine,read(&request)).await.unwrap();
        assert_eq!(result["data"],reference);
        assert!(result["created"].is_null());
        self.record(&request,&reference,"paired private Workspace Sync reading");
        reference
    }

    async fn apply(&mut self, command: Command) -> Value {
        let request = SyncRequest {client:Client::default(),command};
        let mut old = request.clone();
        old.client.protocol = 0;
        assert!(self.engine.act(Action::Workspace {request:old},None).await.is_err());
        let effect = Box::pin(records::execute(self.engine,Action::Workspace {
            request:request.clone(),
        })).await;
        self.record(&request,&effect,"reviewed private Workspace Sync action");
        effect
    }
}

pub(super) async fn exercise(out: &mut Receipts) {
    let (engine,_home) = host().await;
    let organ = store::organs::ensure_local(&engine.store.pool,"http://private.test").await.unwrap().uid;
    engine.set_signer(engine::trust::Signer::generate(&organ,"key")).await.unwrap();
    let mut test = Fixture {engine:&engine,out};
    let supported = test.read(Command::Capabilities).await;
    assert_eq!(supported["client"],json!(Client::default()));
    assert!(supported["components"].as_array().unwrap().contains(&json!("text")));
    test.out.insert("engine/workspace".into(),test.out["engine.workspace-sync/capabilities"].clone());

    let policy = json!({"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[]}});
    let empty = test.apply(Command::Create {name:"Visit".into(),policy:policy.clone()}).await;
    let workspace = empty["created"].as_str().unwrap().to_owned();
    let inspect = || Command::Inspect {workspace:workspace.clone(),permitted_view:false};
    let initial = test.read(inspect()).await;
    assert_eq!(initial["uid"],workspace);
    assert_eq!(initial["host"],organ);
    assert_eq!(initial["revision"],1);
    assert_eq!(initial["layout"]["elements"],json!([]));

    let element = Element {
        id:nucleus::new_uid("placement"),
        component:Component::Builtin {state:ComponentState::Text {text:"Lobby".into()}},
        geometry:Geometry {position:[12.,24.],size:[128.,96.]},
    };
    let layout = json!({"elements":[element],"areas":{}});
    let report = test.read(Command::ValidateImport {
        name:"Imported".into(),layout:layout.clone(),policy:policy.clone(),
    }).await;
    assert_eq!(report["ready"],true);
    assert_eq!(report["elements"],1);
    assert_eq!(test.read(Command::List).await["workspaces"],json!([
        {"uid":workspace,"name":"Visit","revision":1}
    ]));
    let published = test.apply(Command::Publish {
        name:"Imported".into(),layout,policy:policy.clone(),
    }).await;
    let imported = published["created"].as_str().unwrap().to_owned();
    assert_ne!(imported,workspace);
    let copy = test.read(Command::Inspect {workspace:imported.clone(),permitted_view:false}).await;
    assert_eq!(copy["layout"]["elements"],json!([element]));

    let uid = nucleus::new_uid("draft");
    let change = Change::Rename {name:"Local edit".into()};
    let saved = test.apply(Command::SaveDraft {
        uid:uid.clone(),host:None,workspace:workspace.clone(),base_revision:1,change:change.clone(),
    }).await;
    assert_eq!(saved["created"],uid);
    assert_eq!(saved["data"]["state"],"draft_saved");
    assert_eq!(test.read(Command::Drafts).await["drafts"],json!([
        {"uid":uid,"workspace":workspace,"host":null,"base_revision":1,"change":change}
    ]));
    let preview = test.read(Command::Preview {workspace:workspace.clone(),change}).await;
    assert_eq!(preview["base_revision"],1);
    assert_eq!(preview["requires_review"],false);
    assert_eq!(preview["consequences"],json!([]));
    let discarded = test.apply(Command::DiscardDraft {uid}).await;
    assert_eq!(discarded["data"]["state"],"draft_discarded");
    assert_eq!(test.read(Command::Drafts).await["drafts"],json!([]));
    assert_eq!(test.read(inspect()).await,initial);

    let mut revised = policy;
    revised["visitors"] = json!(true);
    let policy_preview = test.read(Command::PreviewPolicy {
        workspace:workspace.clone(),policy:revised.clone(),
    }).await;
    assert_eq!(policy_preview["base_revision"],1);
    assert_eq!(policy_preview["affected_actors"],json!([]));
    let pending = test.apply(Command::Propose {
        workspace:workspace.clone(),request_id:nucleus::new_uid("request"),base_revision:1,
        change:Change::Policy {policy:revised},
    }).await;
    assert_eq!(pending["data"]["state"],"pending");
    let proposal = pending["data"]["proposal"].as_str().unwrap().to_owned();
    let proposed = || Command::PreviewProposal {workspace:workspace.clone(),proposal:proposal.clone()};
    let simulation = test.read(proposed()).await;
    assert_eq!(simulation["requires_review"],true);
    assert_eq!(simulation["proposal"],proposal);
    assert_eq!(test.read(inspect()).await,initial);
    let review = |revision| Command::Review {
        workspace:workspace.clone(),proposal:proposal.clone(),request_id:nucleus::new_uid("request"),
        expected_revision:revision,approve:true,
    };
    let native = |command| Action::Workspace {request:SyncRequest {client:Client::default(),command}};
    assert!(engine.act(native(review(2)),None).await.is_err());
    assert_eq!(test.read(inspect()).await,initial);
    let accepted = test.apply(review(1)).await;
    assert_eq!(accepted["data"],json!({"proposal":proposal,"state":"applied","revision":2}));
    assert!(engine.act(native(proposed()),None).await.is_err());
    let final_view = test.read(inspect()).await;
    assert_eq!(final_view["revision"],2);
    assert_eq!(final_view["policy"]["visitors"],true);
    let history = test.read(Command::History {workspace:workspace.clone(),before:None}).await;
    assert_eq!(history["changes"].as_array().unwrap().len(),1);
    assert_eq!(history["changes"][0]["uid"],proposal);
    assert_eq!(history["changes"][0]["status"],"applied");
    assert_eq!(history["changes"][0]["revision"],2);

    let delete = |revision| Command::Delete {workspace:imported.clone(),expected_revision:revision};
    assert!(engine.act(native(delete(2)),None).await.is_err());
    assert_eq!(test.read(Command::List).await["workspaces"].as_array().unwrap().len(),2);
    test.apply(delete(1)).await;
    assert_eq!(test.read(Command::List).await["workspaces"],json!([
        {"uid":workspace,"name":"Visit","revision":2}
    ]));
}
