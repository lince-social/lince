//! A registered Desktop, running Canvas worker, private journal and null
//! compositor. Check receipts against the journal readback, including the
//! packaged assets and the scene recovered after closing its writer.
use super::*;
use crate::canvas_host;
use engine::file_grants::{Mode, Origin, Scope};
use lince_content::vocab::Lod;
use lince_journal::{Journal, Options};
use lince_scene::{Batch, Content, NewPlacement, NewWorkspace, Placement, SceneOp, WorldPos, ZAt};
use std::path::Path;
#[path="canvas_tests.rs"]
mod canvas_tests;
const MODEL: &str = "00000000000000000000000000000001";
const PLANE: &[u8] = include_bytes!("../../depth_fixture/base.gltf");

fn command(pid: Pid, name: &str, args: Value) -> Call {
    Call {
        subject: pid.ulid(),
        ..desktop(name, args)
    }
}

async fn view(owner: &dyn Owner, pid: Pid) -> Value {
    let call = command(pid, "placement", Value::Null);
    owner.handle(None, Intent::Read(call)).await.unwrap()
}

async fn run(owner: &dyn Owner, cases: &mut Cases, pid: Pid, member: &str, args: Value) -> Value {
    let mut call = command(pid, &format!("placement/{member}"), args);
    let family = if matches!(member, "colour" | "uniform-scale-permille") {
        call.member = format!("mesh/{member}");
        "mesh"
    } else {
        "placement"
    };
    let before = view(owner, pid).await;
    let offer = owner
        .handle(None, Intent::Check(call.clone()))
        .await
        .unwrap_or_else(|e| panic!("{member} review: {e}"));
    assert_eq!(offer["review"], true);
    assert!(
        owner
            .handle(None, apply(&call, json!("superseded")))
            .await
            .is_err()
    );
    assert_eq!(view(owner, pid).await, before, "review changed {member}");
    let accepted = apply(&call, offer["guard"].clone());
    let reply = owner
        .handle(None, accepted.clone())
        .await
        .unwrap_or_else(|e| panic!("{member} commit: {e}"));
    assert_eq!(reply["ticket"], "private");
    assert_eq!(reply["outcome"]["applied"], true);
    assert_eq!(reply["outcome"]["flushed"], true);
    assert!(
        reply["outcome"]["operations"].as_u64().unwrap() > 0,
        "no operation for {member}"
    );
    let after = view(owner, pid).await;
    assert_ne!(
        before["version"], after["version"],
        "{member} did not advance the journal"
    );
    assert!(
        owner.handle(None, accepted).await.is_err(),
        "repeated stale {member}"
    );
    assert_eq!(view(owner, pid).await, after);
    cases.save(
        family,
        member,
        json!({"kind":"mounted journal receipt with placement readback",
        "refusal":"review with the wrong revision or after application did not change the scene",
        "receipt":nucleus::json::sha256_hex(&(&reply,&before,&after)).unwrap()}),
    );
    after
}

fn write_picture(file: &Path, red: u8) {
    image::save_buffer_with_format(
        file,
        &[red, 30, 60, 255],
        1,
        1,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
}

async fn exercise_edits(engine: &engine::Engine, ids: [Pid; 4], assets: &Path, cases: &mut Cases) {
    let [subject, room, member, model] = ids;
    let registered = engine.behaviors.owner("desktop").unwrap();
    let owner = registered.as_ref();
    let start = view(owner, subject).await;
    assert_eq!(start["uid"], subject.ulid());
    assert!(
        owner
            .handle(
                None,
                Intent::Read(command(Pid::generate(), "placement", Value::Null))
            )
            .await
            .is_err()
    );
    cases.save(
        "desktop-reads",
        "placement",
        json!({"kind":"native journal placement facts","refusal":"unregistered placement",
        "receipt":nucleus::json::sha256_hex(&start).unwrap()}),
    );

    let depth = command(subject, "placement/depth", json!(38.));
    let reviewed = owner.handle(None, Intent::Check(depth)).await.unwrap();
    let changed = command(subject, "placement/depth", json!(43.));
    assert!(
        owner
            .handle(None, apply(&changed, reviewed["guard"].clone()))
            .await
            .is_err()
    );
    assert_eq!(view(owner, subject).await, start);
    assert_eq!(
        run(owner, cases, subject, "depth", json!(38.)).await["depth"],
        38.
    );
    assert_eq!(
        run(owner, cases, subject, "depth-step", json!(4.)).await["depth"],
        42.
    );
    assert_eq!(
        run(owner, cases, subject, "depth-reset", Value::Null).await["depth"],
        10.
    );
    let moved = run(owner, cases, subject, "move", json!([1., 2., 3.])).await;
    assert_ne!(moved["position"], start["position"]);
    let rotated = run(owner, cases, subject, "rotate", json!([2, 0.75])).await;
    assert_ne!(rotated["rotation_xyzw"], moved["rotation_xyzw"]);
    for name in [
        "enable-material",
        "toggle-lit",
        "next-texture",
        "toggle-cast",
        "toggle-receive",
        "reset-material",
        "enable-light",
        "next-shadow",
        "next-light-drive",
    ] {
        run(owner, cases, subject, name, Value::Null).await;
    }
    let appearance=run(owner,cases,subject,"fields",json!({
        "colour":[0.2,0.3,0.4,1.0],"repeat":2.0,"roughness":0.5,"metallic":0.25,"emissive":0.0,
        "light_offset":[40.,60.,80.],"light_colour":[1.,0.8,0.6],"light_intensity":0.7,"light_range":600.
    })).await;
    assert_eq!(appearance["material"]["metallic"], 0.25);
    assert_eq!(appearance["light"]["offset"], json!([40., 60., 80.]));
    run(owner, cases, subject, "reset-light", Value::Null).await;
    assert_eq!(
        run(owner, cases, subject, "disable-light", Value::Null).await["light"]["enabled"],
        false
    );

    let file = assets.parent().unwrap().join("checker.png");
    write_picture(&file, 1);
    let grant = engine
        .file_grants
        .mint(&file, Mode::Read, Scope::File, Origin::Picked, false)
        .unwrap();
    let import = json!({"source":grant.source(""),"name":"checker.png"});
    let ask = command(subject, "placement/import-texture", import.clone());
    let offered = owner
        .handle(None, Intent::Check(ask.clone()))
        .await
        .unwrap();
    assert_eq!(offered["size"], json!([1, 1]));
    write_picture(&file, 2);
    assert!(
        owner
            .handle(None, apply(&ask, offered["guard"].clone()))
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read_dir(assets).unwrap().count(),
        1,
        "refused import left a package"
    );
    let imported = run(owner, cases, subject, "import-texture", import).await;
    assert_eq!(imported["material"]["texture"], "Asset");
    assert!(engine.file_grants.revoke(grant));
    assert!(owner.handle(None, Intent::Check(ask)).await.is_err());
    let texture = std::fs::read_dir(assets)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| entry.path().join("source.png").is_file())
        .unwrap();
    let kept = image::open(texture.path().join("source.png"))
        .unwrap()
        .into_rgba8();
    assert_eq!(kept.as_raw(), &[2, 30, 60, 255]);
    run(
        owner,
        cases,
        subject,
        "texture",
        json!(texture.file_name().to_str().unwrap()),
    )
    .await;
    run(owner, cases, subject, "retry-texture", Value::Null).await;
    assert!(
        run(owner, cases, subject, "disable-material", Value::Null).await["material"].is_null()
    );

    run(owner, cases, room, "make-room", Value::Null).await;
    let named = run(owner, cases, room, "room-name", json!("Study")).await;
    assert_eq!(named["room"]["Room"]["name"], "Study");
    run(owner, cases, room, "room-anchor", json!("desk")).await;
    run(owner, cases, room, "toggle-ambient", Value::Null).await;
    run(owner, cases, room, "reset-room", Value::Null).await;
    let options = view(owner, member).await;
    let anchor = options["room_choices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|choice| choice["room"] == room.ulid() && choice["anchor"].is_string())
        .unwrap()["anchor"]
        .clone();
    let joined = run(
        owner,
        cases,
        member,
        "join-room",
        json!({"room":room.ulid()}),
    )
    .await;
    assert!(joined["room"]["Member"].is_object());
    run(owner, cases, member, "next-room-role", Value::Null).await;
    run(
        owner,
        cases,
        member,
        "room-local",
        json!({"local":[20.,40.,10.],"turn":[0.,0.,45.]}),
    )
    .await;
    run(owner, cases, member, "reset-local", Value::Null).await;
    assert!(run(owner, cases, member, "detach-room", Value::Null).await["room"].is_null());
    let aligned = run(
        owner,
        cases,
        member,
        "align-with",
        json!({"room":room.ulid(),"anchor":anchor}),
    )
    .await;
    assert!(aligned["room"]["Member"].is_object());
    let color = run(owner, cases, model, "colour", json!(0x0088cc)).await;
    assert_eq!(color["mesh"]["colour"], 0x0088cc);
    let scaled = run(owner, cases, model, "uniform-scale-permille", json!(1250)).await;
    assert_eq!(
        scaled["mesh"],
        json!({"scale_permille":1250,"colour":0x0088cc})
    );
    assert_eq!(
        std::fs::read(assets.join(MODEL).join("source.gltf")).unwrap(),
        PLANE
    );
}

pub(super) async fn exercise(cases: &mut Cases) {
    canvas_tests::drawings(cases);
    let folder = tempfile::tempdir().unwrap();
    let assets = folder.path().join("assets");
    std::fs::create_dir_all(assets.join(MODEL)).unwrap();
    std::fs::write(assets.join(MODEL).join("source.gltf"), PLANE).unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    install(stage.w());
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let cell = cell::CellRuntime {
        speech: None,
        commands: Default::default(),
        engine: engine.clone(),
        store: engine.store.clone(),
        lanes: Default::default(),
        wire: Default::default(),
        information: None,
        fiote: None,
    };
    let _desktop = attach(&engine, stage.w().poster(), true).unwrap();
    let ids: [Pid; 4] = std::array::from_fn(|_| Pid::generate());
    let ws = Pid::generate();
    let root = folder.path().join("journal");
    let (journal, _, mut senders) = Journal::open(&root, Options::default()).unwrap();
    let mut writer = senders.remove(0);
    let lane=crate::adding::SharedSink::new(Box::new(senders.remove(0)));
    let (send, _content, _dynamics) = lince_wire::channels().unwrap();
    let (runner, _grants, adder) =
        lince_stage::harness::spawn_null_with(Default::default(), send, move |s| {
            let canvas = s.add_workspace();
            let view = s.add_view(0, canvas);
            s.set_camera(view, [0., 0.], 1.);
            s.set_workspace_pid(canvas, ws);
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, Some(lane)).unwrap();
            ext.spaces_mut()
                .placed(ws, canvas, lince_scene::Cameras::default());
            ext.spaces_mut().set_order(s, &[ws]);
            (adder, ext)
        })
        .unwrap();
    let mut ops = vec![SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: lince_scene::Workspace::new(ws, "Study", 0),
        settings: vec![],
    }))];
    for (i, pid) in ids.into_iter().enumerate() {
        let content = if i == 3 {
            Content::Model {
                source: MODEL.into(),
            }
        } else {
            Content::Native {
                kind: crate::sands::SQUARE.into(),
            }
        };
        let mut placement = Placement::new(
            pid,
            ws,
            content,
            WorldPos::from_units([i as f64 * 120., 0., 0.]),
            [100., 60.],
        );
        placement.summary.title = "Test placement".into();
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement,
            area: None,
            settings: vec![],
            at: ZAt::Top,
        })));
        let id = 1 + i as u32;
        stage
            .w()
            .add_item(id, "Test placement", Rc::new(|_, _, _| {}));
        crate::areas::placed(stage.w(), id, pid);
        stage.place(id, [i as f32 * 120., 0.], [100., 60.], Lod::Live);
    }
    let fixture=canvas_tests::seed(&mut stage,ws,&mut ops);
    writer.push(Batch { group: 0, ops });
    writer.flush_blocking(Duration::from_secs(5)).unwrap();
    let (send, receive) = tokio::sync::mpsc::channel(16);
    canvas_host::topology::install(stage.w(), send);
    stage.attach();
    let service = canvas_host::start(
        &tokio::runtime::Handle::current(),
        cell,
        adder,
        ws,
        writer,
        receive,
        None,
        folder.path().into(),
        assets.clone(),
        None,
    )
    .unwrap();
    let work = async {
        exercise_edits(&engine, ids, &assets, cases).await;
        Box::pin(canvas_tests::exercise(&engine,ids,&fixture,&assets,cases)).await;
    };
    tokio::pin!(work);
    loop {
        tokio::select! {
            ()=&mut work=>break,
            _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
        }
    }
    service.abort();
    assert!(service.await.unwrap_err().is_cancelled());
    runner.stop().unwrap();
    drop(senders);
    journal.close();
    let (journal, recovered, senders) = Journal::open(&root, Options::default()).unwrap();
    canvas_tests::verify(&recovered.scene,&fixture,ws,ids[0]);
    assert_eq!(recovered.scene.rooms[&ids[1]].name.as_ref(), "Study");
    assert_eq!(
        recovered.scene.placements[&ids[2]].room.unwrap().room,
        ids[1]
    );
    assert!(
        matches!(&recovered.scene.placements[&ids[3]].content,Content::Model{source} if source.as_ref()!=MODEL)
    );
    drop(senders);
    journal.close();
}
