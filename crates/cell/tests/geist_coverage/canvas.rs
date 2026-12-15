//! A private registered Canvas answers Engine requests with its real State.
//! Compare each Geist read with the native read and each accepted change
//! with both the retained receipt and a fresh snapshot after the change.
use super::*;
use management::Receipts;
use nucleus::canvas::{
    Component,Composition,Descriptor,Geometry,Metadata,Mutation,Part,Request as Query,
    Setting,Snapshot,State,Workspace,authoring::{Change,Edits,PartEdit,TokenValue},room,
};
use nucleus::component::ComponentState;
use std::collections::BTreeMap;

fn descriptor()->Descriptor {
    Descriptor{kind:"private".into(),name:"Private control".into(),
        description:"A native component in the private Canvas".into(),
        settings:BTreeMap::from([
            ("active".into(),Setting::Boolean{default:false}),
            ("count".into(),Setting::Integer{default:1,min:1,max:4}),
            ("scale".into(),Setting::Number{default:1.,min:0.1,max:2.}),
            ("label".into(),Setting::Text{default:"a".into(),max_bytes:4}),
            ("mode".into(),Setting::Choice{default:"x".into(),values:vec!["x".into(),"y".into()]}),
        ]),max_bindings:1,placeable:true,configurable:true,composable:true,unavailable_reason:None}
}

fn native()->Component {
    Component::Native{kind:"private".into(),settings:BTreeMap::from([
        ("active".into(),json!(true)),("count".into(),json!(2)),("scale".into(),json!(0.5)),
        ("label".into(),json!("one")),("mode".into(),json!("y")),
    ]),bindings:vec![]}
}

fn geometry()->Geometry { Geometry{position:[10.,20.],size:[220.,180.]} }

fn proof(data:&Value, refusal:&str)->Value {
    json!({"kind":"registered Canvas","digest":nucleus::json::sha256_hex(data).unwrap(),
        "refusal":refusal})
}

struct Host<'a> {
    engine:&'a Engine,
    canvas:String,
    revision:u64,
    out:&'a mut Receipts,
}

impl Host<'_> {
    fn action(&self,request:Query)->Action {
        Action::Canvas{canvas:Some(self.canvas.clone()),request}
    }

    async fn read(&mut self, query:Query)->Value {
        let name=json!(query)["operation"].as_str().unwrap().to_owned();
        let native=self.engine.act(self.action(query.clone()),None).await.unwrap().data.unwrap();
        let ask=|target:&str|json!({"do":"read","call":{"owner":"engine","member":"canvas",
            "version":1,"args":{"canvas":target,"request":query}}});
        assert!(send(self.engine,ask(&nucleus::new_uid("canvas"))).await.is_err());
        let observed=send(self.engine,ask(&self.canvas)).await.unwrap();
        assert_eq!(observed["data"],native);
        let evidence=proof(&native,"disconnected Canvas identity");
        self.out.entry("engine/canvas".into()).or_insert_with(||evidence.clone());
        self.out.entry(format!("canvas/{name}")).or_insert(evidence);
        native
    }

    async fn snapshot(&mut self)->Snapshot {
        let value=self.read(Query::Inspect{workspace:None,selected_only:false,offset:0,limit:128}).await;
        assert_eq!(value["result"],"snapshot");
        let state:Snapshot=serde_json::from_value(value["snapshot"].clone()).unwrap();
        assert_eq!(state.revision,self.revision);
        state
    }

    async fn mutate(&mut self, mutation:Mutation)->String {
        let name=json!(mutation)["operation"].as_str().unwrap().to_owned();
        let request_id=nucleus::new_uid("request");
        let request=Query::Mutate{request_id:request_id.clone(),
            expected_revision:self.revision,mutation:mutation.clone()};
        // A stale proposal must reach the same handler without disturbing
        // the current revision. A different ticket keeps it out of replay.
        let stale=Query::Mutate{request_id:nucleus::new_uid("request"),
            expected_revision:self.revision+1,mutation};
        assert!(self.engine.act(self.action(stale),None).await.is_err());
        let effect=Box::pin(records::execute(self.engine,self.action(request))).await;
        let data=self.read(Query::Receipt{request_id:request_id.clone()}).await;
        self.revision+=1;
        assert_eq!(data["receipt"]["revision"],self.revision);
        assert_eq!(data["receipt"]["request_id"],request_id);
        let receipt=proof(&json!([effect,data]),"wrong revision and repeated review");
        self.out.entry("canvas/mutate".into()).or_insert_with(||receipt.clone());
        self.out.entry(format!("mutation/{name}")).or_insert(receipt);
        request_id
    }

    async fn components(&mut self,placement:&str) {
        let registry=self.read(Query::Registry).await;
        assert_eq!(registry["components"],json!([descriptor()]));
        let configure=|component|Mutation::Configure{placement:placement.into(),component};
        // Each invalid value differs in precisely one setting.
        for (name,field,value) in [("boolean","active",json!(0)),("integer","count",json!(5)),
            ("number","scale",json!(-1.)),("text","label",json!("length")),
            ("choice","mode",json!("absent"))] {
            let mut component=native();
            let Component::Native{settings,..}=&mut component else {unreachable!()};
            settings.insert(field.into(),value);
            let invalid=Query::Mutate{request_id:nucleus::new_uid("request"),
                expected_revision:self.revision,mutation:configure(component)};
            assert!(self.engine.act(self.action(invalid),None).await.is_err());
            let mut sample=native();
            let Component::Native{settings,..}=&mut sample else {unreachable!()};
            settings.retain(|key,_|key==field);
            self.mutate(configure(sample.clone())).await;
            let readback=self.snapshot().await;
            assert_eq!(readback.placements.iter().find(|p|p.id==placement).unwrap().component,sample);
            self.out.insert(format!("canvas-settings/{name}"),proof(&json!(sample),
                "wrong setting type, bound or option"));
        }
        let composition=Component::Composition{composition:Composition{
            name:"Inside".into(),origin:None,parts:vec![Part{
                id:"part".into(),geometry:geometry(),events:vec![],
                component:Component::Builtin{state:ComponentState::Text{text:"content".into()}},
            }]
        }};
        let edits=Edits{size:Some([240.,200.]),..Default::default()};
        let authored=Component::Authored{base:Box::new(native()),edits};
        for (name,component) in [("native",native()),("authored",authored),("composition",composition)] {
            let receipt=self.mutate(configure(component.clone())).await;
            let readback=self.snapshot().await;
            assert_eq!(readback.placements.iter().find(|p|p.id==placement).unwrap().component,component);
            self.out.insert(format!("canvas-components/{name}"),proof(&json!([receipt,component]),
                "wrong revision and repeated review"));
        }
    }

    async fn workspaces(&mut self) {
        self.mutate(Mutation::CreateWorkspace{name:"Secondary".into()}).await;
        let state=self.snapshot().await;
        assert_eq!(state.workspaces.len(),2);
        let workspace=state.active_workspace;
        assert_ne!(workspace,1);
        self.mutate(Mutation::RenameWorkspace{workspace,name:"Revised".into()}).await;
        assert_eq!(self.snapshot().await.workspaces.iter().find(|w|w.id==workspace).unwrap().name,"Revised");
        self.mutate(Mutation::SwitchWorkspace{workspace:1}).await;
        assert_eq!(self.snapshot().await.active_workspace,1);
        self.mutate(Mutation::RemoveWorkspace{workspace}).await;
        assert_eq!(self.snapshot().await.workspaces.len(),1);
    }
}

async fn record(engine:&Engine,head:&str)->String {
    engine.act(Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Plain,head:head.into(),
        body:String::new(),quantity:1.},None).await.unwrap().created.unwrap()
}

async fn placement_changes(host:&mut Host<'_>, placement:&str, record:&str, replacement:&str) {
    let original=Component::Builtin{state:ComponentState::Record{record:record.into(),
        mode:Default::default(),start_call:None}};
    let add=host.mutate(Mutation::Add{placement:placement.into(),workspace:1,
        component:original.clone(),geometry:geometry()}).await;
    let state=host.snapshot().await;
    assert_eq!(state.placements[0].component,original);
    host.out.insert("canvas-components/builtin".into(),proof(&json!([add,original]),
        "wrong revision and repeated review"));
    let copy=nucleus::new_uid("placement");
    host.mutate(Mutation::Duplicate{placement:placement.into(),copy:copy.clone(),
        workspace:1,position:[400.,300.]}).await;
    assert_eq!(host.snapshot().await.placements[1].component,original);
    host.mutate(Mutation::Rebind{placement:copy.clone(),
        records:BTreeMap::from([(record.into(),replacement.into())])}).await;
    let state=host.snapshot().await;
    assert_eq!(state.placements[0].component.records(),vec![record]);
    assert_eq!(state.placements[1].component.records(),vec![replacement]);
    let group="01".repeat(16);
    host.mutate(Mutation::Group{placements:vec![placement.into(),copy.clone()],group:Some(group.clone())}).await;
    assert!(host.snapshot().await.placements.iter().all(|p|p.group.as_deref()==Some(group.as_str())));
    host.mutate(Mutation::Group{placements:vec![placement.into(),copy.clone()],group:None}).await;
    let moved=host.mutate(Mutation::Move{placement:copy.clone(),workspace:1,position:[120.,99.]}).await;
    assert_eq!(host.snapshot().await.placements[1].geometry.position,[120.,99.]);
    let metadata=Metadata{order:5,..Default::default()};
    host.mutate(Mutation::SetMetadata{placement:copy.clone(),metadata:metadata.clone()}).await;
    assert_eq!(host.snapshot().await.placements[1].metadata,metadata);
    host.mutate(Mutation::UndoChanges{receipt:moved}).await;
    let state=host.snapshot().await;
    assert_eq!(state.placements[1].geometry.position,[400.,300.]);
    assert_eq!(state.placements[1].metadata,metadata);
    host.mutate(Mutation::Resize{placement:copy.clone(),size:[320.,220.]}).await;
    let state=host.snapshot().await;
    assert_eq!(state.placements[1].geometry.size,[320.,220.]);
    let removal=host.mutate(Mutation::Remove{placement:copy.clone()}).await;
    assert_eq!(host.snapshot().await.placements.len(),1);
    host.mutate(Mutation::Undo{receipt:removal}).await;
    assert_eq!(host.snapshot().await.placements,state.placements);
    let room=nucleus::new_uid("placement");
    host.mutate(Mutation::AddWithMetadata{placement:room.clone(),workspace:1,
        component:original,geometry:geometry(),metadata:Metadata{
            room:Some(room::Room::default()),..Default::default()
        }}).await;
    assert!(host.snapshot().await.placements[2].metadata.room.is_some());
    let member=room::Member{room,parent:None,local:room::identity_pose(),role:room::Role::Content};
    host.mutate(Mutation::SetRoomMembers{members:BTreeMap::from([(copy,Some(member.clone()))])}).await;
    assert_eq!(host.snapshot().await.placements[1].metadata.room_member,Some(member));
}

async fn authoring(host:&mut Host<'_>,placement:&str) {
    let edit=PartEdit{tokens:BTreeMap::from([("Width".into(),TokenValue::Number(720.))]),..Default::default()};
    host.mutate(Mutation::Patch{placement:placement.into(),
        changes:vec![Change::SetPart{part:"root".into(),edit}]}).await;
    let value=host.read(Query::InspectElement{placement:placement.into(),offset:0,limit:32}).await;
    assert_eq!(value["element"]["placement"]["id"],placement);
    assert_eq!(value["element"]["placement"]["geometry"]["size"][0],720.);
    let data=host.read(Query::Export{placement:placement.into(),name:"Sample".into()}).await;
    assert_eq!(data["document"]["name"],"Sample");
    assert_eq!(data["revision"],host.revision);
    assert!(data["hash"].is_string());
}

pub(super) async fn exercise(out:&mut Receipts) {
    let (engine,_dir)=host().await;
    let first=record(&engine,"First").await;
    let second=record(&engine,"Second").await;
    let canvas=nucleus::new_uid("canvas");
    let registry=vec![descriptor()];
    let mut receiver=engine.register_canvas(canvas.clone(),"Private".into(),registry.clone()).unwrap();
    let mut state=State::new(Snapshot{revision:0,active_workspace:1,
        workspaces:vec![Workspace{id:1,name:"Main".into(),center:[0.;2],zoom:1.,view:None}],
        placements:vec![],next_offset:None},registry).unwrap();
    let task=tokio::spawn(async move {
        while let Some(call)=receiver.recv().await {
            if !call.is_cancelled() {
                let result=state.handle(&call.request);
                call.complete(result).unwrap();
            }
        }
    });
    let mut owner=Host{engine:&engine,canvas,revision:0,out};
    let placement=nucleus::new_uid("placement");
    Box::pin(owner.workspaces()).await;
    Box::pin(placement_changes(&mut owner,&placement,&first,&second)).await;
    Box::pin(authoring(&mut owner,&placement)).await;
    Box::pin(owner.components(&placement)).await;
    task.abort();
    let result=task.await;
    assert!(result.is_ok() || result.unwrap_err().is_cancelled());
}
