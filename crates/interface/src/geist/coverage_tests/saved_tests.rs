//! A mounted feed gives every saved operation its real UID and position.
//! The Stage queue is private. Only the workspace ordering commands are
//! consumed here, and no program, external device or real user is involved.
use super::*;
use lince_scene::{NewWorkspace, Scene, SceneOp};

pub(super) fn exercise(cases: &mut Cases) {
    let dir = tempfile::tempdir().unwrap();
    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let w = stage.w();
    install_store(w, dir.path());
    let mut scene = Scene::new();
    let spaces: [Pid; 10] = std::array::from_fn(|_| Pid::generate());
    for (i, &pid) in spaces.iter().enumerate() {
        let name = format!("Private workspace {i}");
        scene.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: lince_scene::Workspace::new(pid, &name, i as i32),
            settings: vec![],
        }))).unwrap();
    }
    let active = spaces[1];
    let mut feed = crate::workspace::Feed::from_scene(
        &scene, active, commands::table(), dir.path().join("interface.lingua"),
    );
    for (i, &pid) in spaces[..9].iter().enumerate() {
        feed.placed(pid, i as u8, Default::default());
    }
    feed.carry_out(&Op::TrashWorkspace(9), 1).unwrap();
    let (_inbox, adder) = crate::adding::Ext::new(None, 1, active, None).unwrap();
    let placing = w.ext::<Placing>().unwrap();
    let run = crate::workspace::install(w, &placing.workspace, feed, adder);

    shortcuts(w, cases);
    let order = |w: &World| crate::workspace::named(w)
        .into_iter().map(|(uid, _)| uid).collect::<Vec<_>>();
    let earlier = desktop("command/workspace.move-earlier", Value::Null);
    let first = desktop("command/workspace.select-1", Value::Null);
    let stale = handle(w, Intent::Check(first.clone()), true).unwrap();
    run(w, Op::RunCommand("/workspace/move-earlier".into()));
    assert_eq!(order(w)[0], active);
    assert_eq!(crate::workspace::saved_pids(w), spaces);
    assert!(handle(w, Intent::Check(earlier), true).is_err());
    assert!(handle(w, apply(&first, stale["guard"].clone()), true).is_err());
    assert!(workspace::model(w).unwrap().take_ops().is_empty());
    run(w, Op::RunCommand("/workspace/move-later".into()));
    assert_eq!(order(w), &spaces[..9]);

    for (slot, args, op) in [
        (2, json!({"name":"Renamed"}), Op::RenameWorkspace { id:2, name:"Renamed".into() }),
        (2, Value::Null, Op::SwitchWorkspace(2)),
        (2, Value::Null, Op::TrashWorkspace(2)),
        (9, Value::Null, Op::RestoreWorkspace(9)),
        (2, json!({"item":null}), Op::OpenWorkspace { workspace:2, item:None }),
        (2, json!({"spatial":true}), Op::SetSpatial { workspace:2, spatial:true }),
    ] {
        let native = json!(op);
        let member = native["op"].as_str().unwrap();
        let mut call = desktop(&format!("workspace/{member}"), args);
        call.subject = spaces[slot].ulid();
        let receipt = outbox(w, &call, op).unwrap();
        call.subject = spaces[if slot == 9 { 2 } else { 9 }].ulid();
        assert!(handle(w, Intent::Check(call), true).is_err());
        cases.save("workspace", member, receipt);
    }
    let mut empty = desktop("workspace/rename-workspace", json!({"name":"  "}));
    empty.subject = spaces[0].ulid();
    assert!(handle(w, Intent::Check(empty), true).is_err());
}
