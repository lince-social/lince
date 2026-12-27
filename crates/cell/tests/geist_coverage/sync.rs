use super::*;
use engine::workspace_sync::{Change, Client, Command, Element, Listing, ListingTarget, Request as SyncRequest};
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

pub(super) async fn record_previews(out:&mut Receipts) {
    use engine::record_change::{Mutation, Request as Edit};
    use engine::workspace_sync::RecordEdit;
    let (engine,_home)=host().await;
    let pool=&engine.store.pool;
    let organ=store::organs::ensure_local(pool,"http://private.test").await.unwrap();
    engine.set_signer(engine::trust::Signer::generate(&organ.uid,"key")).await.unwrap();
    let record=transfers::fixture::plain(&engine,"shared",0.).await;
    let target=transfers::fixture::plain(&engine,"target",0.).await;
    let unit=store::concepts::ensure(pool,"private-unit").await.unwrap();
    let predicate=store::concepts::ensure(pool,"private-link").await.unwrap();
    let identity=store::concepts::ensure(pool,"private-identity").await.unwrap();
    let extra=store::concepts::ensure(pool,"private-extra").await.unwrap();
    let assertion=engine.act(Action::ChangeRecord{request:Edit{id:nucleus::new_uid("op"),
        record_uid:record.clone(),mutation:Mutation::Assertion{predicate:predicate.clone(),
            object:None,quantity:None,unit:None}}},None).await.unwrap().created.unwrap();
    let rules=json!([
        {"predicate_uid":predicate,"target":"unary","role":"ordinary","properties":["quantity","unit"]},
        {"predicate_uid":predicate,"target":{"record":target},"role":"ordinary","properties":[]},
        {"predicate_uid":extra,"target":"unary","role":"ordinary","properties":[]},
        {"predicate_uid":identity,"target":"unary","role":"identity","properties":[]}
    ]);
    let policy=json!({"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[{
        "operation":"update","selector":{"kind_eq":"plain"},
        "properties":["head","body","slug","unit",{"extension":{"namespace":"audit","field":"color"}}],
        "assertions_add":rules,"assertions_remove":rules
    }]}});
    let element=Element{id:nucleus::new_uid("placement"),
        component:Component::Builtin{state:ComponentState::Record{
            record:record.clone(),mode:Default::default(),start_call:None}},
        geometry:Geometry{position:[0.,0.],size:[100.,100.]}};
    let publish=Command::Publish{name:"Private shared editor".into(),policy,
        layout:json!({"elements":[element],"areas":{}})};
    let workspace=engine.act(Action::Workspace{request:SyncRequest{
        client:Client::default(),command:publish}},None).await.unwrap().created.unwrap();
    let preview=|edit:&RecordEdit| json!({"do":"read","call":{
        "owner":"engine","member":"workspace","version":1,"args":{"request":SyncRequest{
            client:Client::default(),command:Command::Preview{workspace:workspace.clone(),
                change:Change::EditRecord{record:record.clone(),edits:vec![edit.clone()]}}}}
    }});
    let prior=store::records::get(pool,&record).await.unwrap().unwrap();
    for edit in [
        RecordEdit::Text{head:Some("Private draft".into()),body:None},
        RecordEdit::Slug{slug:Some("revised".into())},
        RecordEdit::Unit{unit:Some(unit.clone())},
        RecordEdit::Extension{namespace:"audit".into(),value:json!({"color":"green"})},
        RecordEdit::Assert{predicate:extra.clone(),object:None,quantity:None,unit:None},
        RecordEdit::Retract{assertion:assertion.clone()},
        RecordEdit::AssertionValue{assertion:assertion.clone(),quantity:Some("7".into()),unit:None},
        RecordEdit::Refine{predicate:predicate.clone(),object:target.clone()},
        RecordEdit::Identity{predicate:Some(identity.clone())},
    ] {
        let call=preview(&edit);
        let wire=json!(edit);
        let member=wire["operation"].as_str().unwrap();
        let mut old=call.clone();
        old["call"]["args"]["request"]["client"]["protocol"]=json!(0);
        assert!(send(&engine,old).await.is_err());
        let mut unauthorized=call.clone();
        unauthorized["call"]["args"]["request"]["command"]["change"]["edits"]
            .as_array_mut().unwrap().push(json!({"operation":"extension","namespace":"lince.owner","value":{}}));
        assert!(send(&engine,unauthorized).await.is_err());
        let result=send(&engine,call).await.unwrap_or_else(|e|panic!("Workspace preview {member}: {e}"));
        assert!(result["created"].is_null());
        let effect=result["data"]["consequences"].as_array().unwrap().iter()
            .find(|v|v["record"]==record).unwrap_or_else(||panic!("No preview for {member}"));
        let actual=&effect["after"];
        let rows=effect["assertion_details_after"].as_array().unwrap();
        match edit {
            RecordEdit::Text{..}=>assert_eq!(actual["head"],"Private draft"),
            RecordEdit::Slug{..}=>assert_eq!(actual["slug"],"revised"),
            RecordEdit::Unit{..}=>assert_eq!(actual["unit"],unit),
            RecordEdit::Extension{..}=>assert!(actual["extensions"].as_array().unwrap().iter()
                .any(|v|v["namespace"]=="audit" && v["field"]=="color" && v["value"]=="green")),
            RecordEdit::Assert{..}=>assert!(rows.iter().any(|v|v["predicate"]==extra)),
            RecordEdit::Retract{..}=>assert!(!rows.iter().any(|v|v["uid"]==assertion)),
            RecordEdit::AssertionValue{..}=>assert!(rows.iter().any(|v|v["uid"]==assertion
                && v["quantity"]==json!(nucleus::DecimalValue::from_integer(7)))),
            RecordEdit::Refine{..}=>assert!(rows.iter().any(|v|v["predicate"]==predicate && v["object"]==target)),
            RecordEdit::Identity{..}=>assert!(rows.iter().any(|v|v["predicate"]==identity && v["role"]=="identity")),
        }
        let after=store::records::get(pool,&record).await.unwrap().unwrap();
        assert_eq!(after.head,prior.head);
        assert_eq!(after.slug,prior.slug);
        assert_eq!(after.unit_uid,prior.unit_uid);
        assert!(store::records::get_extension(pool,&record,"audit").await.unwrap().is_none());
        let saved=store::assertions::for_subjects(pool,std::slice::from_ref(&record)).await.unwrap();
        assert_eq!(saved.len(),1);
        assert_eq!(saved[0].uid,assertion);
        assert!(saved[0].quantity.is_none());
        assert!(out.insert(format!("engine.workspace-record-edit/{member}"),json!({
            "kind":"transactional workspace Record preview","applied":false,
            "digest":nucleus::json::sha256_hex(&(&wire,effect)).unwrap(),
            "refusal":"incompatible protocol and reserved extension refused without staged effects",
        })).is_none());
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

    let listing = Listing {
        uid: nucleus::new_uid("r"), title: "Shared lobby".into(),
        description: "Review the lobby".into(), tags: vec![],
        target: ListingTarget::Hosted { workspace: imported.clone() },
    };
    let preview = test.read(Command::PreviewListing { listing: listing.clone() }).await;
    let proof = preview["proof"].as_str().unwrap().to_owned();
    let listed = test.apply(Command::PublishListing { listing: listing.clone(), proof }).await;
    assert_eq!(listed["created"], listing.uid);
    let open = Command::OpenListing { record: listing.uid.clone() };
    let destination = test.read(open.clone()).await;
    assert_eq!(destination["destination"]["workspace"], imported);
    assert!(destination["destination"].get("layout").is_none());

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
    assert!(engine.act(native(open), None).await.is_err());
    assert!(store::records::get(&engine.store.pool, &listing.uid).await.unwrap().is_some());
    assert_eq!(test.read(Command::List).await["workspaces"],json!([
        {"uid":workspace,"name":"Visit","revision":2}
    ]));
}
