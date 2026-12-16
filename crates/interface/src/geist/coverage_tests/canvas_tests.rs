//! One real board and Topology editor in the placement test's running
//! compositor. New objects are found by their journal IDs after each edit.
use super::*;
use lince_scene::{Scene,Value as Saved};
use lince_workspace::areas::Tool;

pub(super) struct Fixture {
    editor:Pid,board:Pid,column:Pid,position:[f64;3],organ:String,
}

pub(super) fn seed(stage:&mut StageDouble,ws:Pid,ops:&mut Vec<SceneOp>)->Fixture {
    let editor=Pid::generate();
    let kind=canvas_host::topology::ENTRY.kind;
    let placement=Placement::new(editor,ws,Content::Native{kind:kind.into()},
        WorldPos::from_units([800.,0.,0.]),[720.,760.]);
    ops.push(SceneOp::AddPlacement(Box::new(NewPlacement{
        placement,area:None,settings:vec![],at:ZAt::Top,
    })));
    let (items,group)=canvas_host::kanban::store_board();
    ops.push(SceneOp::AddGroup{group:Box::new(group),settings:vec![]});
    let mut board=Pid::NIL;
    let mut column=Pid::NIL;
    let mut position=[0.;3];
    for mut n in items {
        n.placement.workspace=ws;
        if matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()=="kanban"){
            board=n.placement.pid;
        }
        if n.settings.iter().any(|(key,v)|key.as_ref()=="kanban.column" && matches!(v,Saved::Int(3))) {
            column=n.placement.pid;
            position=n.placement.pos.to_units();
            let [x,y,z]=position;
            n.placement.pos=WorldPos::from_units([x+250.,y,z]);
        }
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement{
            placement:n.placement,area:n.area,settings:n.settings,at:ZAt::Top,
        })));
    }
    assert_ne!(board,Pid::NIL);
    assert_ne!(column,Pid::NIL);
    for (id,pid) in [(5,editor),(6,board)]{
        stage.w().add_item(id,"Canvas editor",Rc::new(|_,_,_|{}));
        crate::areas::placed(stage.w(),id,pid);
        stage.place(id,[id as f32*100.,200.],[100.,60.],Lod::Live);
    }
    Fixture{editor,board,column,position,organ:format!("r_{}",Pid::generate().ulid())}
}

pub(super) fn verify(s:&Scene,f:&Fixture,ws:Pid,member:Pid){
    assert_eq!(s.placements[&f.column].pos.to_units(),f.position);
    assert!(matches!(s.settings.get(&(f.board,"kanban.remote-organ".into())),
        Some(Saved::Text(uid)) if uid.as_ref()==f.organ));
    assert_eq!(s.workspaces[&ws].view3d.working_plane,0.);
    assert!(s.rooms.values().any(|r|r.name.as_ref()=="New room"));
    assert!(s.settings.contains_key(&(member,"physical.bulk-density.v1".into())));
    assert!(s.materials.values().any(|m|m.lit && m.metallic==0.25));
    assert!(s.lights_of(ws).any(|(_,l)|l.intensity==1350.));
    assert!(s.spatial.values().all(|s|!matches!(s,lince_scene::spatial::Spatial::Terrain(_))));
}

async fn read(owner:&dyn Owner,editor:Pid)->Value{
    owner.handle(None,Intent::Read(command(editor,"topology/read",Value::Null))).await.unwrap()
}

async fn reviewed(owner:&dyn Owner,call:&Call)->Value{
    let offer=owner.handle(None,Intent::Check(call.clone())).await
        .unwrap_or_else(|e|panic!("{} check {e}",call.member));
    assert_eq!(offer["review"],true);
    assert!(offer["guard"].is_string());
    assert!(owner.handle(None,apply(call,json!("replaced"))).await.is_err());
    offer
}

async fn perform(owner:&dyn Owner,out:&mut Cases,f:&Fixture,family:&str,member:&str,args:Value)->Value{
    let before=read(owner,f.editor).await;
    let pid=if family=="topology"{f.editor}else{f.board};
    let mut call=command(pid,&format!("{family}/{member}"),args);
    if member=="undo" {
        assert!(owner.handle(None,Intent::Check(call.clone())).await.is_err());
        call.subject=f.board.ulid();
        assert!(owner.handle(None,Intent::Check(call.clone())).await.is_err());
        call.subject=canvas::HISTORY.into();
    }
    let offer=reviewed(owner,&call).await;
    if member=="undo" {
        let mut forged=call.clone();
        forged.subject=f.board.ulid();
        assert!(owner.handle(None,apply(&forged,offer["guard"].clone())).await.is_err());
        forged.subject=canvas::HISTORY.into();
        forged.args["editor"]=json!(f.board.ulid());
        assert!(owner.handle(None,Intent::Check(forged)).await.is_err());
        let mut redo=call.clone();
        redo.args["redo"]=json!(true);
        assert!(owner.handle(None,apply(&redo,offer["guard"].clone())).await.is_err());
        assert!(owner.handle(Some("other"),apply(&call,offer["guard"].clone())).await.is_err());
    }
    assert_eq!(read(owner,f.editor).await,before,"{member} changed during review");
    let receipt=owner.handle(None,apply(&call,offer["guard"].clone())).await
        .unwrap_or_else(|e|panic!("{member} commit {e}"));
    assert_eq!(receipt["ticket"],"private");
    let result=&receipt["outcome"];
    assert_eq!(result["subject"],call.subject);
    assert_eq!(result["workspace"],before["workspace"]);
    assert_eq!(result["applied"],true);
    assert_eq!(result["flushed"],true);
    assert_eq!(result["conflicts"],0);
    let after=read(owner,f.editor).await;
    if member!="collect-variants" {
        assert!(result["operations"].as_u64().unwrap()>0);
        assert_ne!(before["version"],after["version"]);
    }
    assert_eq!(result["version"],after["version"]);
    out.save(family,member,json!({"kind":"canvas editor with private journal and Stage replay",
        "refusal":"wrong decision guard left the saved scene unchanged",
        "receipt":nucleus::json::sha256_hex(&(&before,&receipt,&after)).unwrap()}));
    after
}

fn object(state:&Value,id:Pid)->&Value {
    state["objects"].as_array().unwrap().iter().find(|p|p["uid"]==id.ulid()).unwrap()
}

pub(super) async fn exercise(engine:&engine::Engine,ids:[Pid;4],f:&Fixture,assets:&Path,out:&mut Cases) {
    let registered=engine.behaviors.owner("desktop").unwrap();
    let owner=registered.as_ref();
    let first=read(owner,f.editor).await;
    let page=command(f.editor,"topology/read",json!({"offset":1}));
    let next=owner.handle(None,Intent::Read(page.clone())).await.unwrap();
    assert_eq!(next["objects"][0],first["objects"][1]);
    assert_eq!(next["version"],first["version"]);
    assert!(next["next_offset"].is_null());
    assert!(owner.handle(None,apply(&page,Value::Null)).await.is_err());
    let invalid=command(f.editor,"topology/read",json!({"offset":100000}));
    assert!(owner.handle(None,Intent::Read(invalid)).await.is_err());
    let bad=command(f.board,"topology/read",Value::Null);
    assert!(owner.handle(None,Intent::Read(bad)).await.is_err());
    assert_ne!(object(&first,f.column)["position"],json!(f.position));
    out.save("topology","read",json!({"kind":"active Topology editor journal projection",
        "refusal":"Kanban UID cannot impersonate a Topology editor",
        "receipt":nucleus::json::sha256_hex(&first).unwrap()}));
    let arranged=perform(owner,out,f,"board-arrangement","arrange",Value::Null).await;
    assert_eq!(object(&arranged,f.column)["position"],json!(f.position));
    perform(owner,out,f,"board-arrangement","source",json!({"organ":f.organ})).await;
    macro_rules! edit {
        ($name:literal,$args:expr)=>{perform(owner,out,f,"topology",$name,$args).await}
    }
    let view=edit!("view",json!({"working_plane":36.,"selection_depth":120.}));
    assert_eq!(view["view"]["working_plane"],36.);
    let undone=edit!("undo",json!({"editor":f.editor.ulid(),"redo":false}));
    assert_eq!(undone["view"],first["view"]);
    let added=edit!("room",json!({"name":"New room","at":[20,0,0],"rotation":[0,0,0,1],
        "ambient":[0.2,0.3,0.4,1]}));
    let room=added["rooms"].as_array().unwrap().iter()
        .find(|id|!first["rooms"].as_array().unwrap().contains(id)).unwrap();
    let placement=ids[0];
    let member=edit!("member",json!({"room":room,"item":placement.ulid(),"role":"content"}));
    assert_eq!(object(&member,placement)["room"],*room);
    let walls=edit!("proxy",json!({"room":room,"role":"wall"}));
    let wall=&walls["walls"][0]["uid"];
    assert!(wall.is_string());
    let door=edit!("doorway",json!({"wall":wall,"left":200.,"right":400.,"lintel":210.}));
    assert_eq!(door["walls"][0]["left"],200.);
    let record=edit!("record",json!({"room":room,"uid":format!("r_{}",Pid::generate().ulid()),"at":[3,2,1]}));
    assert!(record["counts"]["objects"].as_u64()>door["counts"]["objects"].as_u64());
    let bulk=edit!("bulk",json!({"item":placement.ulid(),"chosen":{"material":"fixture",
        "source":"synthetic","conditions":"293 K","mass_g":8.,"sigma_g":0.01,
        "volume_cm3":10.,"sigma_cm3":0.01,"correlation":0.}}));
    assert_eq!(object(&bulk,placement)["density"],800.);
    let generation=Pid::generate().ulid();
    let pending=edit!("derived-density",json!({"item":placement.ulid(),"change":{
        "step":"review","generation":generation,"draft":{"site":"O1","occupancy":"0.5",
            "cell":"5 5 8 90 90 120","material":"test crystal","conditions":"293 K"}}}));
    assert_eq!(object(&pending,placement)["draft"],generation);
    assert_eq!(object(&pending,placement)["density"],800.);
    edit!("material",json!({"item":placement.ulid(),"lit":true,"colour":[0.8,0.3,0.2,1],
        "texture":{"kind":"grain"},"pattern_colour":[0.2,0.3,0.4,1],"repeat":3.,
        "roughness":0.6,"metallic":0.25,"emissive":0.,"cast_shadows":true,
        "receive_shadows":true,"cutout":false}));
    let lit=edit!("light",json!({"lamp":{"kind":"point"},"at":[0,30,100],"dir":[0,0,-1],
        "colour":[1,1,1],"intensity":1350.,"range":1000.,"enabled":true}));
    assert!(lit["lights"].as_array().unwrap().len()>first["lights"].as_array().unwrap().len());
    let terrain=edit!("terrain",json!({"effect":nucleus::terrain::TopologyEffect::default(),"center":[0,0]}));
    assert_eq!(terrain["terrain"].as_array().unwrap().len(),1);
    let cleared=edit!("delete-terrain",json!({"id":terrain["terrain"][0]}));
    assert_eq!(cleared["terrain"],json!([]));
    let mesh=edit!("mesh-copies",json!({"targets":[ids[3].ulid()],"permille":1320,"rgb":0x0abbee}));
    assert_eq!(object(&mesh,ids[3])["mesh"],json!({"scale_permille":1320,"rgb":0x0abbee}));
    let ask=command(f.editor,"topology/collect-variants",Value::Null);
    let stale=reviewed(owner,&ask).await;
    let id="1234567800000000000000000000ffff";
    let orphan=assets.join(id);
    std::fs::create_dir(&orphan).unwrap();
    std::fs::write(orphan.join("source.gltf"),PLANE).unwrap();
    std::fs::write(orphan.join(".lince-mesh-variant"),format!("{id} {}",blake3::hash(PLANE))).unwrap();
    assert!(owner.handle(None,apply(&ask,stale["guard"].clone())).await.is_err());
    assert!(orphan.exists());
    edit!("collect-variants",Value::Null);
    assert!(!orphan.exists());
    assert!(assets.join(MODEL).join("source.gltf").exists());
}

pub(super) fn drawings(out:&mut Cases) {
    let dir=tempfile::tempdir().unwrap();
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[1024.,768.]);
    let w=stage.w();
    crate::areas::install(w);
    install_store(w,dir.path());
    let ws=Pid::generate();
    let mut scene=Scene::new();
    scene.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace{
        workspace:lince_scene::Workspace::new(ws,"Draw",0),settings:vec![],
    }))).unwrap();
    let mut feed=crate::workspace::Feed::from_scene(&scene,ws,commands::table(),
        dir.path().join("interface.lingua"));
    feed.placed(ws,0,Default::default());
    let (mut inbox,adder)=crate::adding::Ext::new(None,0,ws,None).unwrap();
    let placing=w.ext::<Placing>().unwrap();
    let _ops=crate::workspace::install(w,&placing.workspace,feed,adder.clone());
    w.set_ext(Rc::new(Placing{
        workspace:placing.workspace.clone(),components:placing.components.clone(),
        adder:Some(adder),canvas:Default::default(),view:0,sands:Default::default(),
    }));
    let drag=json!({"start":[10,20],"end":[110,120]});
    let tiny=json!({"start":[10,20],"end":[11,21]});
    for (tool,name,args,invalid) in [
        (Tool::Square,"square",drag.clone(),tiny.clone()),
        (Tool::Circle,"circle",drag,tiny),
        (Tool::Drawn,"drawn",json!({"points":[[10,20],[110,20],[60,120]]}),
            json!({"points":[[10,20],[110,120],[10,120],[110,20]]})),
    ] {
        let path=format!("area-drawing/{name}");
        let call=command(ws,&path,args);
        let checked=handle(w,Intent::Check(call.clone()),true).unwrap();
        assert_eq!(checked["queued"],false);
        assert!(handle(w,Intent::Check(command(ws,&path,invalid)),true).is_err());
        assert!(handle(w,apply(&call,json!("wrong")),true).is_err());
        assert!(inbox.queued_additions().is_empty());
        let receipt=handle(w,apply(&call,checked["guard"].clone()),true).unwrap();
        assert_eq!(receipt["outcome"]["queued"],true);
        let requests=inbox.queued_additions();
        let [request]=requests.as_slice() else {panic!("one area request")};
        let [item]=request.items.as_slice() else {panic!("one area item")};
        assert_eq!(item.placement.pos.to_units(),[60.,70.,0.]);
        assert_eq!(item.placement.natural,[100.,100.]);
        let spec=crate::areas::from_saved(&item.placement.summary.title,item.placement.natural,
            item.area.as_ref(),&item.settings);
        assert_eq!(spec.outline.tool(),tool);
        out.save("area-drawing",name,json!({"kind":"native drawing editor saved shape at the Stage inbox",
            "refusal":"invalid gesture and wrong decision queued nothing",
            "receipt":nucleus::json::sha256_hex(&receipt).unwrap()}));
    }
}
