//! Exercise the same owner used by a mounted presentation. An acknowledged
//! queue entry is the boundary for a desktop command. Consume the real
//! Workspace outbox here, before any launch, logout or device operation.
use super::*;
use crate::{commands, store::{self, Placing}};
use lince_content::harness::{StageDouble,headless_content};
use lince_workspace::{Workspace, keys::Bindings, model::{Op,Setting}};
use nucleus::geist::{Request,Revision};
use std::{collections::BTreeMap, sync::Mutex};
mod controls_tests;
mod component_tests;
mod bench_tests;
mod studio_tests;
mod chair_tests;
mod transfer_tests;
mod placement_tests;
mod media_tests;
mod media_controls_tests;
mod sync_tests;
mod spaces_tests;
mod preferences_tests;
mod files_tests;
mod insight_tests;
mod voice_tests;
mod display_tests;
mod events_tests;
mod library_tests;
mod simulation_tests;
mod simulation_native_tests;
mod design_tests;
mod scene_tests;
mod selection_tests;
mod tutorial_tests;
mod document_tests;
mod presentation_tests;
mod saved_tests;

#[derive(Default)]
struct Cases {
    receipts: BTreeMap<(String,String),Value>,
    gaps: Vec<Value>,
}

impl Cases {
    fn save(&mut self,family:&str,member:&str,evidence:Value) {
        assert!(evidence["refusal"].is_string());
        assert!(self.receipts.insert((family.into(),member.into()),evidence).is_none(),
            "Duplicate desktop receipt {family}/{member}");
    }

    fn gap(&mut self,family:&str,member:&str,reason:&str) {
        self.gaps.push(json!({"family":family,"member":member,"reason":reason}));
    }
}

fn desktop(member:&str, args:Value) -> Call {
    Call {owner:"desktop".into(), member:member.into(), version:1,
        part:vec![], subject:String::new(), args}
}

fn apply(call:&Call, guard:Value) -> Intent {
    Intent::Apply { call:call.clone(), guard, expires_at_ms:i64::MAX,
        binding:Revision{uid:"mounted".into(),revision:1},ticket:"private".into() }
}

fn outbox(w:&mut World,call:&Call,expected:Op) -> Result<Value,String> {
    let model = workspace::model(w)?;
    assert!(model.take_ops().is_empty());
    let offer = handle(w,Intent::Check(call.clone()),true)?;
    assert!(offer["guard"].is_string());
    assert!(handle(w,apply(call,json!("superseded")),true).is_err());
    assert!(model.take_ops().is_empty());
    let reply = handle(w,apply(call,offer["guard"].clone()),true)?;
    assert_eq!(reply["outcome"]["queued"],true);
    assert_eq!(reply["ticket"],"private");
    let ops = model.take_ops();
    assert_eq!(ops.as_slice(),std::slice::from_ref(&expected));
    Ok(json!({"kind":"desktop outbox","review":offer["review"],"queued":true,
        "receipt":nucleus::json::sha256_hex(&ops).unwrap(),"applied":null,
        "refusal":"superseded guard left the outbox empty"}))
}

fn shortcuts(w:&mut World, cases:&mut Cases) {
    let table = commands::table();
    for action in crate::desktop::Action::ALL {
        let id=action.id();
        assert_eq!(crate::desktop::Action::of_command(id),Some(action));
        assert_eq!(table.iter().filter(|c|c.id.as_ref()==id).count(),1);
        // These are session actions. Never execute the user's configured
        // program on the runner, even when a command passes its guard.
        let request=desktop(&format!("command/{id}"),Value::Null);
        assert!(handle(w,Intent::Check(request),false).is_err());
    }
    let defaults = commands::stage_bindings(&table,&Bindings::default(),true);
    for (index,command) in table.iter().enumerate() {
        let id = command.id.as_ref();
        let mut call = desktop(&format!("command/{id}"),Value::Null);
        let path = commands::path_of(id);
        assert_eq!(commands::id_of(&path),Some(id));
        let mut restricted=call.clone();
        restricted.subject=Pid::generate().ulid();
        assert!(handle(w,Intent::Check(restricted.clone()),true).is_err());
        restricted.member="workspace/run-command".into();
        restricted.args=json!(path);
        assert!(handle(w,Intent::Check(restricted.clone()),true).is_err());
        if matches!(id,"edit.undo"|"edit.redo") {
            assert!(handle(w,Intent::Check(call.clone()),true).is_err());
            call.subject=canvas::HISTORY.into();
            restricted.subject=canvas::HISTORY.into();
            let approved=handle(w,Intent::Check(restricted),true).unwrap();
            assert_eq!(approved["review"],true);
        }
        if commands::held(id) || commands::dragged(id) {
            // These controls are physical chords, never one-shot commands.
            // Check the real keyboard/pointer registration and its removal
            // through the authorized Workspace binding editor.
            let wire = commands::stage_command(id).unwrap();
            assert!(defaults.iter().any(|row|row.2==wire));
            let mut unbound = Bindings::default();
            unbound.set.insert(command.id.clone(),None);
            let update = desktop("workspace/save-bindings",json!(unbound));
            let mut evidence = outbox(w,&update,Op::SaveBindings(unbound.clone())).unwrap();
            let after = commands::stage_bindings(&table,&unbound,true);
            assert!(!after.iter().any(|row|row.2==wire));
            assert!(commands::rebind(&defaults,&after).iter().any(|row|row.2.is_none()));
            assert!(handle(w,Intent::Check(call),true).is_err());
            evidence["kind"] = json!("physical binding withdrawal");
            evidence["refusal"] = json!("physical chord refused as a one-shot command");
            cases.save("shortcuts",id,evidence);
            continue;
        }
        if let Some(why) = commands::unavailable(id,command.scope,true) {
            assert!(handle(w,Intent::Check(call),true).is_err());
            cases.gap("shortcuts",id,why);
            continue;
        }
        let wire = commands::stage_command(id)
            .or_else(||commands::program_command(index,id,command.scope,true)).unwrap();
        let mut evidence = outbox(w,&call,Op::RunCommand(path.into())).unwrap();
        assert_eq!(evidence["review"],true);
        evidence["wire"] = json!(wire);
        cases.save("shortcuts",id,evidence);
    }
}

fn workspace_commands(w:&mut World,cases:&mut Cases) {
    use lince_workspace::model::Inspect;
    for value in [
        Setting::AlwaysControls(true),Setting::Physics(true),Setting::Tiling(true),
        Setting::Inspect(Inspect::Hover,true),Setting::ShaderEffects(false),
        Setting::ReducedMotion(true), Setting::ShadowRadius(3.),Setting::BlurRadius(2.),
        Setting::FadeMs(100),Setting::ConfirmItems(true),Setting::ConfirmRecords(true),
        Setting::RetentionDays(7),
    ] {
        let args=json!(value);
        let name=args.as_object().unwrap().keys().next().unwrap().to_owned();
        let call=desktop("workspace/set",args);
        let proof=outbox(w,&call,Op::Set(value)).unwrap();
        let mut invalid=call;
        invalid.args[&name]=Value::Null;
        assert!(handle(w,Intent::Check(invalid),true).is_err());
        if name=="fade-ms" { cases.save("workspace","set",proof.clone()); }
        cases.save("settings",&name,proof);
    }
    for op in [Op::OpenGallery,Op::ReloadWorkspaceSettings,Op::CreateWorkspace,
        Op::SaveBindings(Bindings::default()), Op::RunCommand("/view/overview".into()),
        Op::FolderChosen{requester:"fixture".into(),folder:"private".into()}]
    {
        let native = json!(op);
        let member = native["op"].as_str().unwrap();
        let call = desktop(&format!("workspace/{member}"),native["args"].clone());
        cases.save("workspace",member,outbox(w,&call,op).unwrap());
    }
    tutorial_tests::exercise(w,cases);
    let one = Pid::generate();
    w.add_item(1,"Queued item",Rc::new(|_,_,_|{}));
    crate::areas::placed(w,1,one);
    for op in [Op::EditText(1), Op::EditComponent(1), Op::SurfaceEffect(1),
        Op::RemoveItem(1),Op::DeleteItems(vec![1])]
    {
        let native=json!(op);
        let member=native["op"].as_str().unwrap();
        let mut call=desktop(&format!("workspace/{member}"),Value::Null);
        if member=="delete-items" { call.args=json!([one.ulid()]); }
        else { call.subject=one.ulid(); }
        cases.save("workspace",member,outbox(w,&call,op).unwrap());
    }
}

fn install_store(w:&mut World,dir:&std::path::Path) {
    let fields = crate::fields::FIELDS.iter().map(|(id,name)|(*name,*id)).collect::<Vec<_>>();
    w.schema=lince_content::bus::FieldCatalogue::new(&fields);
    let ids = Arc::new(Mutex::new(crate::adapter::rows::Interner::default()));
    crate::boards::install(w,0);
    crate::life::install(w);
    crate::trust::install(w,ids.clone());
    crate::instinct::install(w);
    crate::insight::install(w,false,ids.clone());
    crate::item_properties::install(w,ids.clone());
    crate::spaces::components::install(w,ids.clone());
    let (tx,_rx)=std::sync::mpsc::channel();
    crate::sync::install(w,crate::sync::Backup::new(tx),false,Default::default(),ids.clone());
    crate::fiote::install(w,ids.clone(),dir);
    crate::records::install(w,ids.clone());
    crate::areas::install(w);
    crate::files::install(w,ids.clone());
    crate::sands::install(w,dir.join("assets"));
    crate::media::install(w,ids.clone());
    let components = lince_components::Components::install(w);
    let workspace = Workspace::install(w,lince_workspace::Env::default());
    crate::effect_editor::install(w,components.docs.clone(),ids);
    w.set_ext(Rc::new(Placing {components,workspace,canvas:Default::default(),
        adder:None,view:0,sands:Default::default()}));
    install(w);
}

// Match source slots only after resolving the actual runtime kind. A slot is
// not a capability. The native queue, declaration and withdrawal are separate.
fn store_cases(w:&mut World, cases:&mut Cases, names:&Value) {
    use crate::adding::{NewItem,new_placement};
    use lince_scene::{Content,Text};
    let name = |family:&str,slot:usize| -> String {
        let entries=names[family]["fields"].as_object().unwrap();
        let mut matches=entries.iter().filter(|(_,row)|row["slot"]==slot);
        let entry=matches.next().unwrap();
        assert!(matches.next().is_none());
        entry.0.clone()
    };
    let mut exercised=std::collections::BTreeSet::new();
    for (index,entry) in store::KINDS.iter().enumerate() {
        let member=name("items",index);
        let kind=entry.kind;
        let call=desktop("workspace/add-item",json!({"kind":kind}));
        let mut proof=outbox(w,&call,Op::AddItem{kind:kind.into()}).unwrap();
        let invalid=desktop("workspace/add-item",json!({"kind":format!("retired/{kind}")}));
        assert!(handle(w,Intent::Check(invalid),true).is_err());
        proof["registration"]=json!(kind);
        if kind=="composition" { cases.save("workspace","add-item",proof.clone()); }
        cases.save("items",&member,proof);
        let Some((slot,family)) = store::COMPONENTS.iter().enumerate().find(|(_,t)|(t.is_kind)(kind))
            else { continue; };
        if exercised.contains(&slot) {continue;}
        let n=NewItem { placement:new_placement(Content::Native{kind:Text::from(kind)},
                [0.,0.],entry.size,entry.name),area:None,settings:store::starting_settings(kind) };
        let pid=n.placement.pid;
        let chosen=pid.ulid();
        let mut successful=true;
        for occurrence in 0..2 {
            let current=10+2*index as u32+occurrence;
            assert!(!w.items.contains_key(&current));
            store::declare_in(w,current,&n,Some(0));
            let matched=w.ext::<Placing>().unwrap().sands.borrow().iter()
                .any(|s|s.item==current && s.entry.kind==kind);
            if matched {
                assert_eq!(item(w,&chosen).unwrap(),current);
            } else {
                successful=false;
            }
            store::forget(w,&[current]);
            if w.items.contains_key(&current) {w.remove_item(current);}
            assert!(item(w,&chosen).is_err());
        }
        if successful {
            exercised.insert(slot);
            cases.save("builders",&name("builders",slot),json!({
                "kind":"registered item declared, removed and restored",
                "registration":family.seeded,"item_kind":kind,"occurrences":2,
                "refusal":"retired placement no longer resolves"}));
        }
    }
    for (slot,family) in store::COMPONENTS.iter().enumerate() {
        if exercised.contains(&slot) { continue; }
        let member = name("builders", slot);
        if let Some(proof) = restored_builder(w, slot, family) {
            cases.save("builders", &member, proof);
        } else {
            cases.gap("builders", &member, family.seeded);
        }
    }
}

// Three components are not offered as standalone gallery items. A call
// panel is seeded on a workspace. An effect editor needs a Record and a
// source view is created for a reference. Restore their actual placements.
fn restored_builder(w: &mut World, slot: usize, family: &store::ComponentKinds) -> Option<Value> {
    use crate::{adding::{NewItem, new_placement}, boards, effect_editor, insight};
    use lince_scene::{Content, SceneOp, Text, Value as SettingValue};
    let native = |kind: &str, label: &str, key: &str, text: &str| NewItem {
        placement: new_placement(Content::Native { kind: Text::from(kind) },
            [0.,0.], [700., 500.], label),
        area: None,
        settings: vec![(Text::from(key), SettingValue::Text(Text::from(text)))],
    };
    let (kind, draft) = match family.seeded {
        boards::CALL_SEEDED => {
            let seed = (family.seed_ops)(Pid::generate(), None);
            let call = seed.into_iter().find_map(|op| match op {
                SceneOp::AddPlacement(np) if matches!(&np.placement.content,
                    Content::Native { kind } if &**kind == boards::CALL) => Some(NewItem {
                        placement: np.placement, area: np.area, settings: np.settings,
                    }),
                _ => None,
            }).expect("the call seed creates its own placement");
            (boards::CALL, call)
        }
        effect_editor::SEEDED => (effect_editor::KIND, native(effect_editor::KIND,
            "Private effect", "effect.record", &Pid::generate().ulid())),
        insight::SEEDED => (insight::SOURCE, native(insight::SOURCE,
            "Private source", "source.address", "https://source.invalid/probe")),
        _ => return None,
    };
    assert!((family.is_kind)(kind));
    let pid = draft.placement.pid;
    let first = 10 + (store::KINDS.len() + slot) as u32 * 2;
    let uid = pid.ulid();
    assert!(!w.items.contains_key(&first));
    assert!(!(family.declare)(w, first, "retired-builder", "", &[], pid, 0));
    assert!(!w.items.contains_key(&first));
    for id in [first, first + 1] {
        assert!(!w.items.contains_key(&id));
        store::declare_in(w, id, &draft, Some(0));
        assert_eq!(item(w, &uid).unwrap(), id);
        assert_eq!(subject(w, id).as_deref(), Some(uid.as_str()));
        store::forget(w, &[id]);
        w.remove_item(id);
        assert!(item(w, &uid).is_err());
    }
    Some(json!({"kind":"native placement declared, forgotten and restored",
        "registration":family.seeded, "item_kind":kind, "occurrences":2,
        "refusal":"unregistered kind rejected and retired placement unavailable"}))
}

async fn run_group(name: &str, work: impl std::future::Future<Output = Cases>) -> Result<Cases, String> {
    use futures::FutureExt;
    use std::{io::Write, time::{Duration, Instant}};
    // Write directly so successful groups are visible while libtest
    // continues capturing the desktop owner's remaining diagnostics.
    let started = Instant::now();
    let _ = writeln!(std::io::stderr(), "Attached owner group {name} started");
    let task = std::panic::AssertUnwindSafe(Box::pin(work)).catch_unwind();
    let outcome = match tokio::time::timeout(Duration::from_secs(600), task).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(panic)) => Err(panic.downcast_ref::<&str>().copied()
            .or_else(||panic.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-text panic").to_owned()),
        Err(_) => Err("owner operation exceeded 10 minutes".to_owned()),
    };
    let status = if outcome.is_ok() { "passed" } else { "failed" };
    let _ = writeln!(std::io::stderr(), "Attached owner group {name} {status} in {:.2?}", started.elapsed());
    outcome
}

#[tokio::test]
async fn attached_desktop_reports_only_observed_native_receipts() {
    let dir=tempfile::tempdir().unwrap();
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[1024.,768.]);
    install_store(stage.w(),dir.path());
    let engine=Arc::new(engine::Engine::open_memory().await.unwrap());
    cell::geist::install(&engine,"private".into(),dir.path().to_owned()).unwrap();
    let _desktop = attach(&engine,stage.w().poster(),true).unwrap();
    let _design = design::attach(&engine,dir.path(),stage.w().poster()).unwrap();
    let coverage=engine.geist(None,Request::Coverage);
    tokio::pin!(coverage);
    let report=loop {
        tokio::select! {
            result=&mut coverage => break result.unwrap(),
            _=tokio::time::sleep(Duration::from_millis(1)) => {stage.pump();}
        }
    };
    assert_eq!(report["deployments"]["desktop"],"available");
    assert_eq!(report["deployments"]["design"],"available");
    let mut names=json!({});
    for family in ["items","builders"] {
        names[family]=engine.geist(None,Request::Describe{owner:Some("native".into()),
            member:Some(family.into())}).await.unwrap();
    }
    let mut cases=Cases::default();
    let mut failures=Vec::<String>::new();
    for family in [
        "media", "media-events", "desktop-reads", "desktop-events", "bench", "motions",
        "space-configuration", "space-map", "space-navigation", "space-view",
        "group-selectors", "media-request", "speech", "video", "call", "call-start",
    ] {
        if !report["families"][family].is_object() {
            failures.push(format!("Missing required desktop family {family}"));
        }
    }
    for (family,owner) in report["families"].as_object().unwrap() {
        if owner["status"] == "unavailable"
            && !matches!(owner["owner"].as_str(),Some("desktop"|"design")) { continue; }
        if owner["status"] != "described" || owner["field_comparison"]["unresolved"] != 0 {
            failures.push(format!("{family} status {} fields {} mismatches {}",
                owner["status"],owner["field_comparison"],owner["invalid"]));
        }
    }
    // A broken fixture must fail the test. Keep its partial answers out
    // of the report and still exercise every other attached owner.
    macro_rules! group {
        ($name:ident, $out:ident, $work:expr) => {{
            let task=async {
                let mut $out=Cases::default();
                $work;
                $out
            };
            match run_group(stringify!($name), task).await {
                Ok(result)=>{
                    for ((family,member),proof) in result.receipts {
                        cases.save(&family,&member,proof);
                    }
                    cases.gaps.extend(result.gaps);
                }
                Err(reason)=>{
                    let name=stringify!($name);
                    eprintln!("Attached owner group {name} failed: {reason}");
                    failures.push(format!("{name}: {reason}"));
                }
            }
        }};
    }
    group!(controls,out,controls_tests::exercise(&mut out));
    group!(insight,out,Box::pin(insight_tests::exercise(&mut out)).await);
    group!(voice,out,voice_tests::exercise(&mut out));
    group!(placement,out,Box::pin(placement_tests::exercise(&mut out)).await);
    group!(transfer,out,transfer_tests::exercise(&mut out));
    group!(bench,out,Box::pin(bench_tests::exercise(&mut out)).await);
    group!(studio,out,studio_tests::exercise(&mut out));
    group!(component,out,Box::pin(component_tests::exercise(&mut out)).await);
    group!(square,out,media_tests::mounted(&mut out));
    group!(media,out,media_tests::pipeline(&mut out));
    group!(media_controls,out,media_controls_tests::exercise(&mut out));
    group!(spaces,out,Box::pin(spaces_tests::exercise(&mut out)).await);
    group!(sync,out,Box::pin(sync_tests::exercise(&engine,&mut out)).await);
    group!(preferences,out,preferences_tests::exercise(&mut out));
    group!(instructions,out,media_tests::instructions(&mut out));
    group!(files,out,files_tests::exercise(stage.w(),&mut out));
    group!(display,out,display_tests::exercise(stage.w(),&mut out));
    group!(events,out,Box::pin(events_tests::exercise(&mut out)).await);
    group!(shortcuts,out,saved_tests::exercise(&mut out));
    group!(workspace,out,workspace_commands(stage.w(),&mut out));
    group!(presentation,out,presentation_tests::exercise(&mut stage,&mut out));
    group!(library,out,library_tests::exercise(stage.w(),&mut out));
    group!(simulation,out,Box::pin(simulation_tests::exercise(&engine,&mut out)).await);
    group!(simulation_native,out,Box::pin(simulation_native_tests::exercise(&mut out)).await);
    group!(design,out,Box::pin(design_tests::exercise(&mut stage,&engine,dir.path(),&mut out)).await);
    group!(store,out,store_cases(stage.w(),&mut out,&names));
    group!(document,out,Box::pin(document_tests::exercise(&mut out)).await);
    group!(scene,out,Box::pin(scene_tests::exercise(&mut stage,&engine,&mut out)).await);
    let mut query=json!({"limit":128,"inventory":report["inventory"]});
    let mut receipts=Vec::new();
    while !query.is_null() {
        let page=engine.geist(None,Request::Discover{owner:"native".into(),query}).await.unwrap();
        for row in page["entries"].as_array().unwrap() {
            let family=row["family"].as_str().unwrap();
            let member=row["declaration"].as_str().unwrap();
            if let Some(proof)=cases.receipts.remove(&(family.into(),member.into())) {
                let scene=matches!(family,"scene"|"scene-operations") || (family=="canvas" && member=="scene");
                assert!(row["owner"]=="desktop" || row["owner"]=="design" || (row["owner"]=="engine" && scene));
                assert_eq!(row["expected_cases"]["driver"],
                    "interface/src/geist/coverage_tests.rs::attached_desktop_reports_only_observed_native_receipts");
                assert_eq!(row["source_linked"],true);
                receipts.push(json!({"key":row["key"],"inventory":report["inventory"],
                    "family":family,"member":member,"cases":row["expected_cases"],
                    "owner":{"positive":true,"refusal":true,"evidence":proof}}));
            }
        }
        query=page["next_query"].clone();
    }
    if !cases.receipts.is_empty() {
        failures.push(format!("Unclassified desktop receipts {:?}",cases.receipts.keys()));
    }
    if let Some(path)=std::env::var_os("LINCE_GEIST_DESKTOP_CASES") {
        let file=std::fs::OpenOptions::new().write(true).create_new(true).open(path).unwrap();
        serde_json::to_writer(file,&json!({"coverage":report,"cases":receipts,"gaps":cases.gaps,
            "failures":failures})).unwrap();
    }
    assert!(failures.is_empty(),"Failed attached owners {failures:?}");
    assert!(!receipts.is_empty());
}
