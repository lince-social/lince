//! Test the attached owner, including its authorization, native journal,
//! limited worker and calls back to the mounted content thread.
use super::*;
use crate::driver::furnish_room::live;
use lince_laboratory::geist::{scenarios::portable, site::project};
use lince_scene::ids::SlotId;
use std::path::Path;

pub(super) fn call(subject: &str, member: &str, args: Value) -> Call {
    Call {
        owner: "design".into(),
        subject: subject.into(),
        version: 1,
        member: member.into(),
        part: vec![],
        args,
    }
}

fn save(cases: &mut Cases, member: &str, proof: &Value, failure: &str) {
    let (family, member) = member.split_once('/').unwrap_or(("design", member));
    cases.save(
        family,
        member,
        json!({"kind":"attached native Design owner","refusal":failure,
        "receipt":nucleus::json::sha256_hex(proof).unwrap()}),
    );
}

pub(super) async fn read(owner: &dyn Owner, query: Call) -> Value {
    let member = query.member.clone();
    let ask = Intent::Read(query);
    assert!(owner.handle(Some("visitor"), ask.clone()).await.is_err());
    owner
        .handle(None, ask)
        .await
        .unwrap_or_else(|e| panic!("{member}: {e}"))
}

pub(super) async fn publish(owner: &dyn Owner, cases: &mut Cases, edit: Call, ticket: &str) -> Value {
    let check = Intent::Check(edit.clone());
    assert!(owner.handle(Some("visitor"), check.clone()).await.is_err());
    let offer = owner
        .handle(None, check)
        .await
        .unwrap_or_else(|e| panic!("{} review: {e}", edit.member));
    assert_eq!(offer["review"], true);
    let submit = |guard: Value| Intent::Apply {
        call: edit.clone(),
        guard,
        ticket: ticket.to_owned(),
        binding: Revision {
            uid: "local".into(),
            revision: 1,
        },
        expires_at_ms: i64::MAX,
    };
    let mut invalid = offer["guard"].clone();
    invalid["edit"] = json!("substituted");
    assert!(
        owner.handle(None, submit(invalid)).await.is_err(),
        "changed review of {}",
        edit.member
    );
    let accepted = submit(offer["guard"].clone());
    let done = owner
        .handle(None, accepted.clone())
        .await
        .unwrap_or_else(|e| panic!("{}: {e}", edit.member));
    if edit.member != "writeback" {
        let again = owner
            .handle(None, accepted)
            .await
            .unwrap_or_else(|e| panic!("{} retry: {e}", edit.member));
        if edit.member.starts_with("desk/") {
            assert_eq!(done["outcome"]["applied"], true);
            assert_eq!(again["outcome"]["replayed"], true);
            assert_eq!(done["outcome"]["sequence"], again["outcome"]["sequence"]);
        } else {
            assert_eq!(done["replayed"], false);
            assert_eq!(again["replayed"], true);
            assert_eq!(again["head"], done["head"]);
        }
    }
    save(
        cases,
        &edit.member,
        &done,
        "non-operator and mismatched review guard",
    );
    done
}

async fn private_project(owner: &dyn Owner, cases: &mut Cases) {
    let subject = "synthetic design";
    let ask = |name: &str, args: Value| call(subject, name, args);
    let input = json!({"input":project::Request::example()});
    assert!(
        owner
            .handle(
                None,
                Intent::Read(ask("preview", json!({"input":{},"operations":[]})))
            )
            .await
            .is_err()
    );
    let preview = read(owner, ask("preview", input.clone())).await;
    assert_eq!(preview["review"], true);
    assert!(preview["count"].as_u64().unwrap() > 0);
    assert!(read(owner, ask("project", json!({}))).await["head"].is_null());
    save(
        cases,
        "preview",
        &preview,
        "conflicting preview sources and missing authorization",
    );
    let edit = ask("keep", input);
    let check = owner
        .handle(None, Intent::Check(edit.clone()))
        .await
        .unwrap();
    assert_eq!(check["guard"]["source"], preview["guard"]["source"]);
    let saved = publish(owner, cases, edit, "project approval").await;
    let head = &saved["head"];
    let project = read(owner, ask("project", json!({"head":head,"part":1}))).await;
    assert_eq!(project["part"]["name"], "Canopy");
    assert!(
        owner
            .handle(None, Intent::Read(ask("project", json!({"part":77}))))
            .await
            .is_err()
    );
    save(cases, "project", &project, "unknown part");
    let scene = read(owner, ask("scene", json!({}))).await;
    assert_eq!(scene["head"], *head);
    assert!(!scene["placements"].as_array().unwrap().is_empty());
    save(cases, "scene", &scene, "visitor cannot inspect local scene");
    let selection = read(
        owner,
        ask(
            "capture",
            json!({"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1,1,1]}),
        ),
    )
    .await;
    assert_eq!(selection["revision"], scene["revision"]);
    assert!(!selection["world"]["parts"].as_object().unwrap().is_empty());
    assert!(
        owner
            .handle(
                None,
                Intent::Read(ask("capture", json!({"bounds":[[-1,-1,-1],[1,1,1]]})))
            )
            .await
            .is_err()
    );
    save(
        cases,
        "capture",
        &selection,
        "undeclared fallback dimensions",
    );
    let fields =
        json!([{"name":"east","quantity":{"Centre":{"part":1,"axis":0}},"write":[-10,10]}]);
    let channels = read(owner, ask("channels", json!({"fields":fields}))).await;
    assert_eq!(channels["snapshot"]["values"][0], 3.);
    save(
        cases,
        "channels",
        &channels,
        "visitor cannot read captured state",
    );
    let undone = publish(
        owner,
        cases,
        ask("undo", json!({"head":head})),
        "undo design",
    )
    .await;
    let restored = read(owner, ask("scene", json!({}))).await;
    assert_eq!(restored["head"], undone["head"]);
    assert!(restored["placements"].as_array().unwrap().is_empty());
}

async fn studies(owner: &dyn Owner, cases: &mut Cases) {
    let study = portable::drawings().unwrap().remove(0);
    let course = |cases: Value| {
        call(
            "edited study",
            "experiment",
            json!({"cases":cases,"collect":true}),
        )
    };
    assert!(
        owner
            .handle(None, Intent::Read(course(json!([]))))
            .await
            .is_err()
    );
    let evidence = read(owner, course(json!([study]))).await;
    assert_eq!(evidence["experiments"][0]["case"], study.name);
    assert!(!evidence["training"]["rows"].as_array().unwrap().is_empty());
    save(
        cases,
        "experiment",
        &evidence,
        "empty experiment collection",
    );

    let mut observation = json!({"observation":{
        "pin":{"camera":"synthetic","domain":"test clock","exposure_ns":[10,11],"offset_ns":0,
            "sync_error_ns":0,"received_ns":12,"calibration":7,"grant":1,"coverage_mm":[[0,0],[10000,10000]]},
        "source":{"Cloud":{"samples":[{"primitive":1,"at_m":[1.,1.,1.]}],
            "voxel_m":0.1,"sigma_m":0.01,"appearance_only":false}},
        "now_ns":12,"max_age_ns":10,"match_radius_m":0.5
    }});
    let result = read(owner, call("observations", "survey", observation.clone())).await;
    assert_eq!(result["layer"]["tracks"].as_object().unwrap().len(), 1);
    observation["observation"]["now_ns"] = json!(200);
    assert!(
        owner
            .handle(
                None,
                Intent::Read(call("observations", "survey", observation))
            )
            .await
            .is_err()
    );
    save(
        cases,
        "survey",
        &result,
        "capture expired on its source clock",
    );
}

async fn imports(owner: &dyn Owner, cases: &mut Cases, root: &Path) {
    let asset = "180b8ae742d241cfb04f030bf3550aad";
    let dir = root.join("assets").join(asset);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("source.glb");
    let bytes = lince_world::model::elements::fixture();
    std::fs::write(&path, &bytes).unwrap();
    let subject = "pinned copies";
    let copy = SlotId::generate().pid().ulid();
    let make = |member: &str, args: Value, node: bool| {
        let mut edit = call(subject, member, args);
        edit.part.push(copy.clone());
        if node {
            edit.part.push("3".into());
        }
        edit
    };
    let place = make(
        "imported/place",
        json!({"asset":asset,"pose":{"at_m":[1,0,1]}}),
        false,
    );
    publish(owner, cases, place, "place copy").await;
    let scene = read(owner, call(subject, "scene", json!({}))).await;
    assert_eq!(scene["placements"][0]["slot"], copy);
    let definition = &scene["placements"][0]["definition"];
    let inspect = || make("imported", json!({}), true);
    let first = read(owner, inspect()).await;
    assert_eq!(first["elements"][0]["hidden"], false);
    let mut unknown = inspect();
    unknown.part[0] = SlotId::generate().pid().ulid();
    assert!(owner.handle(None, Intent::Read(unknown)).await.is_err());
    save(cases, "imported", &first, "unknown copy");
    for (name, hidden) in [("imported/hide", true), ("imported/show", false)] {
        let selected = make(name, Value::Null, true);
        publish(owner, cases, selected, name).await;
        let view = read(owner, inspect()).await;
        assert_eq!(view["elements"][0]["hidden"], hidden);
        assert_eq!(view["pin"], first["pin"]);
    }
    let overlay = SlotId::generate().pid().ulid();
    let add = make(
        "imported/overlay",
        json!({"slot":overlay,"definition":definition,
        "pose":{"at_m":[0.5,0.,0.]}}),
        true,
    );
    publish(owner, cases, add, "overlay").await;
    let view = read(owner, inspect()).await;
    assert_eq!(view["overlays"][0]["slot"], overlay);
    assert_eq!(view["pin"], first["pin"]);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

async fn desk(owner: &dyn Owner, cases: &mut Cases, root: &Path) {
    let path = root.join("fiote-desks");
    std::fs::create_dir_all(&path).unwrap();
    let setup = |room| {
        drop(live::Session::local(&path, room).unwrap());
        std::fs::read_to_string(path.join("last")).unwrap()
    };
    let desk = setup(false);
    let page = || call(&desk, "desk", Value::Null);
    let offered = read(owner, page()).await;
    assert_eq!(offered["edits_left"], 3);
    let source = &offered["targets"][0]["uid"];
    let invalid = call(
        &desk,
        "desk/move",
        json!({"target":SlotId::generate().pid().ulid(),"to":[0,0,0]}),
    );
    assert!(owner.handle(None, Intent::Check(invalid)).await.is_err());
    save(
        cases,
        "desk",
        &offered,
        "only the operator can inspect local delegations",
    );
    publish(
        owner,
        cases,
        call(&desk, "desk/move", json!({"target":source,"to":[1,0,0]})),
        "move",
    )
    .await;
    let moved = read(owner, page()).await;
    assert_eq!(moved["targets"][0]["at_m"][0], 1.);
    let copied = publish(
        owner,
        cases,
        call(
            &desk,
            "desk/place-copy",
            json!({"source":source,"at":[2,0,1]}),
        ),
        "copy",
    )
    .await;
    assert_eq!(copied["outcome"]["created"].as_array().unwrap().len(), 1);
    let undo = call(
        &desk,
        "desk/undo",
        json!({"request":copied["outcome"]["request"]}),
    );
    publish(owner, cases, undo, "undo copy").await;
    let depleted = read(owner, page()).await;
    assert_eq!(depleted["edits_left"], 0);
    let room = setup(true);
    let offer = read(owner, call(&room, "desk", Value::Null)).await;
    let opportunity = offer["available"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["member"] == "desk/place")
        .unwrap();
    let mut args = opportunity["args"].clone();
    args["at"] = json!([1., 0., 1.]);
    let result = publish(
        owner,
        cases,
        call(&room, "desk/place", args),
        "permitted room piece",
    )
    .await;
    assert_eq!(result["outcome"]["created"].as_array().unwrap().len(), 1);
}

pub(super) async fn exercise(
    stage: &mut StageDouble,
    engine: &engine::Engine,
    root: &Path,
    cases: &mut Cases,
) {
    live::install(stage.w(), Default::default(), root);
    let attached = engine.behaviors.owner("design").unwrap();
    let owner = attached.as_ref();
    let work = async {
        private_project(owner, cases).await;
        studies(owner, cases).await;
        desk(owner, cases, root).await;
        imports(owner, cases, root).await;
    };
    tokio::pin!(work);
    loop {
        tokio::select! {
            ()=&mut work=>break,
            _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
        }
    }
}
