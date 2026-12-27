use super::*;
use crate::canvas_host::{inspector, mounted_tests};
use lince_content::{
    rows::{Role, Semantics},
    vocab::Lod,
};
use lince_controls::look;
use lince_scene::{Content, NewPlacement, NewWorkspace, Placement, Scene, SceneOp, WorldPos, ZAt};
use lince_workspace::component::{Command, Property};
use nucleus::canvas::{
    self as api,
    authoring::{Measure, TokenValue, edits},
};

mod identity {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../engine/tests/support/karma.rs"
    ));
}

async fn snapshot(engine: &engine::Engine) -> api::Snapshot {
    let action = engine::actions::Action::Canvas {
        canvas: None,
        request: api::Request::Inspect {
            workspace: None,
            selected_only: false,
            offset: 0,
            limit: 8,
        },
    };
    let reply = engine.act(action, None).await.unwrap().data.unwrap();
    let api::Response::Snapshot { snapshot } = serde_json::from_value(reply).unwrap() else {
        panic!("missing canvas snapshot")
    };
    snapshot
}

fn evidence(cases: &mut Cases, family: &str, member: &str, receipt: &Value) {
    cases.save(
        family,
        member,
        json!({"kind":"native component, Canvas revision and owner receipt",
        "refusal":"a missing placement or superseded revision left the scene unchanged",
        "receipt":nucleus::json::sha256_hex(receipt).unwrap()}),
    );
}

async fn edit(engine: &engine::Engine, pid: Pid, cases: &mut Cases) {
    let owner = engine.behaviors.owner("desktop").unwrap();
    let mut ask = desktop("component", Value::Null);
    ask.subject = pid.ulid();
    let inspect = owner.handle(None, Intent::Read(ask.clone())).await.unwrap();
    let mut bad = ask.clone();
    bad.subject = Pid::generate().ulid();
    assert!(owner.handle(None, Intent::Read(bad)).await.is_err());
    let path = |name: &str| -> Vec<String> {
        let visible = inspect["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .expect("native public part");
        serde_json::from_value(visible["part"].clone()).unwrap()
    };
    let label = path("Signal");
    let container = path("Controls");
    evidence(cases, "desktop-reads", "component", &inspect);
    let initial = snapshot(engine).await;
    assert_eq!(initial.placements.len(), 1);
    let mut last = initial;
    let operation = |name: &str, parts: &[String], args: Value| {
        let mut op = ask.clone();
        op.member = format!("component/{name}");
        op.args = args;
        op.part = parts.to_owned();
        op
    };
    let malformed = operation(
        "set",
        &container,
        json!({"property":Property::Dimensions{width:"NaN".into(),height:"auto".into()}}),
    );
    assert!(owner.handle(None, Intent::Check(malformed)).await.is_err());
    let mismatched = operation("apply", &label, json!({"part":"Controls","text":"Changed"}));
    assert!(owner.handle(None, Intent::Check(mismatched)).await.is_err());
    let set = |p: Property| json!({"property":p});
    let whole: Vec<String> = vec![];
    for (member, variant, part, args) in [
        ("apply", "", &label, json!({"text":"Ready"})),
        ("reset", "", &label, json!({})),
        (
            "set",
            "bind-paint",
            &container,
            set(Property::BindPaint {
                token: "SandBackground".into(),
                input: "overdue".into(),
                choices: vec!["#104080".into()],
                ttl_ms: 10000,
            }),
        ),
        (
            "set",
            "pause-paint",
            &container,
            set(Property::PausePaint {
                token: "SandBackground".into(),
                paused: true,
            }),
        ),
        (
            "set",
            "unbind-paint",
            &container,
            set(Property::UnbindPaint {
                token: "SandBackground".into(),
            }),
        ),
        ("set", "row", &container, set(Property::Row(true))),
        ("set", "wrap", &container, set(Property::Wrap(true))),
        ("set", "show", &container, set(Property::Show(false))),
        ("set", "show-again", &container, set(Property::Show(true))),
        (
            "set",
            "dimensions",
            &container,
            set(Property::Dimensions {
                width: "240px".into(),
                height: "auto".into(),
            }),
        ),
        (
            "set",
            "token",
            &container,
            set(Property::Token {
                token: "background".into(),
                value: Some("#104080ff".into()),
            }),
        ),
        (
            "set",
            "theme-follow",
            &container,
            set(Property::Token {
                token: "background".into(),
                value: Some("Accent".into()),
            }),
        ),
        (
            "set",
            "theme-reset",
            &container,
            set(Property::Token {
                token: "background".into(),
                value: None,
            }),
        ),
        (
            "set",
            "add-flow-group",
            &container,
            set(Property::AddFlowGroup),
        ),
        ("save", "", &whole, json!({"name":"Signal panel"})),
        ("duplicate", "", &whole, Value::Null),
        ("undo", "", &whole, Value::Null),
        ("remove", "", &label, json!({})),
    ] {
        let op = operation(member, part, args);
        let offer = owner
            .handle(None, Intent::Check(op.clone()))
            .await
            .unwrap_or_else(|e| panic!("{member}/{variant} review: {e}"));
        assert!(offer["guard"].is_string());
        assert!(
            owner
                .handle(None, apply(&op, json!("superseded")))
                .await
                .is_err()
        );
        assert_eq!(
            snapshot(engine).await,
            last,
            "review mutated {member}/{variant}"
        );
        let accepted = apply(&op, offer["guard"].clone());
        let answer = owner
            .handle(None, accepted.clone())
            .await
            .unwrap_or_else(|e| panic!("{member}/{variant} submit: {e}"));
        assert_eq!(answer["ticket"], "private");
        assert_eq!(answer["outcome"]["applied"], true);
        let current = snapshot(engine).await;
        if member == "save" {
            assert!(answer["outcome"]["record"].is_string());
            assert_eq!(current, last);
        } else {
            assert_eq!(current.revision, last.revision + 1);
            assert_eq!(answer["outcome"]["receipt"]["revision"], current.revision);
            assert!(
                owner.handle(None, accepted).await.is_err(),
                "reapplied {member}/{variant}"
            );
            assert_eq!(snapshot(engine).await, current);
        }
        let edits = edits(&current.placements[0].component);
        let parent = edits.parts.get("root/0");
        match (member, variant) {
            ("apply", _) => assert_eq!(edits.parts["root/0/0"].text.as_deref(), Some("Ready")),
            ("reset", _) => assert!(!edits.parts.contains_key("root/0/0")),
            ("remove", _) => assert!(edits.parts["root/0/0"].removed),
            ("set", "bind-paint") => assert_eq!(
                current.placements[0].metadata.paint["SandBackground"].input,
                "overdue"
            ),
            ("set", "pause-paint") => {
                assert!(current.placements[0].metadata.paint["SandBackground"].paused)
            }
            ("set", "unbind-paint") => assert!(current.placements[0].metadata.paint.is_empty()),
            ("set", "row") => assert_eq!(parent.unwrap().style.choices["direction"], "row"),
            ("set", "wrap") => assert_eq!(parent.unwrap().style.choices["wrap"], "wrap"),
            ("set", "show") => assert_eq!(parent.unwrap().style.choices["display"], "none"),
            ("set", "show-again") => assert_eq!(parent.unwrap().style.choices["display"], "flex"),
            ("set", "dimensions") => {
                assert_eq!(parent.unwrap().style.dimensions["width"], Measure::Px(240.))
            }
            ("set", "token") => assert_eq!(
                parent.unwrap().tokens["background"],
                TokenValue::Color([16, 64, 128, 255])
            ),
            ("set", "theme-follow") => {
                let part = parent.unwrap();
                assert_eq!(part.token_uses["background"], "Accent");
                assert!(!part.tokens.contains_key("background"));
            }
            ("set", "theme-reset") => {
                let part = parent.unwrap();
                assert!(part.token_uses.is_empty());
                assert!(!part.tokens.contains_key("background"));
                assert_eq!(part.style.dimensions["width"], Measure::Px(240.));
            }
            ("set", "add-flow-group") => {
                assert_eq!(edits.added.len(), 1);
                let (key, added) = edits.added.iter().next().unwrap();
                assert!(Pid::from_ulid(key.strip_prefix("user/").unwrap()).is_some());
                assert_eq!(added.parent, "root/0");
            }
            ("duplicate", _) => assert_eq!(current.placements.len(), 2),
            ("undo", _) => assert_eq!(current.placements.len(), 1),
            ("save", _) => (),
            _ => panic!("missing observation"),
        }
        if variant.is_empty() || variant == "row" {
            evidence(cases, "component", member, &answer);
        }
        if !variant.is_empty() && !matches!(variant, "show-again" | "theme-follow" | "theme-reset")
        {
            evidence(cases, "properties", variant, &answer);
        }
        last = current;
    }
}

pub(super) async fn exercise(cases: &mut Cases) {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let engine = Arc::new(identity::engine().await);
    let (ws, pid) = (Pid::generate(), Pid::generate());
    let mut scene = Scene::new();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: lince_scene::Workspace::new(ws, "Desk", 0),
            settings: vec![],
        })))
        .unwrap();
    scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: Placement::new(
                pid,
                ws,
                Content::Native {
                    kind: crate::sands::SQUARE.into(),
                },
                WorldPos::from_units([0.; 3]),
                [248., 184.],
            ),
            area: None,
            settings: vec![],
            at: ZAt::Top,
        })))
        .unwrap();
    let w = stage.w();
    install(w);
    let _desktop = attach(&engine, w.poster(), true).unwrap();
    let (_, broker) = mounted_tests::start(&engine, w.poster(), scene, ws);
    let local = engine.clone();
    let rt = tokio::runtime::Handle::current();
    inspector::connect(w, Rc::new(move || Some((rt.clone(), local.clone()))));
    w.add_item(
        1,
        "Signal panel",
        Rc::new(|w, _, root| {
            let group = look::column(w, root, 4.);
            w.part_key(group, "controls");
            w.semantics(
                group,
                Semantics {
                    role: Role::Group,
                    name: Some("Controls".into()),
                    ..Default::default()
                },
            );
            let label = look::label(w, group, look::BODY, look::INK, "Signal");
            w.part_key(label, "label");
        }),
    );
    crate::areas::placed(w, 1, pid);
    stage.place(1, [0., 0.], [248., 184.], Lod::Live);
    stage.attach();
    assert!(
        (stage
            .w()
            .ext::<lince_workspace::component::Host>()
            .unwrap()
            .run)(stage.w(), 1, Command::Undo)
        .is_err()
    );
    let work = edit(&engine, pid, cases);
    tokio::pin!(work);
    loop {
        tokio::select! {
            ()=&mut work=>break,
            _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
        }
    }
    broker.abort();
    assert!(broker.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn approved_workspace_rename_returns_the_canvas_receipt_and_rejects_a_stale_guard() {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let engine = Arc::new(identity::engine().await);
    let dir = tempfile::tempdir().unwrap();
    let ws = Pid::generate();
    let mut scene = Scene::new();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: lince_scene::Workspace::new(ws, "Desk", 0),
            settings: vec![],
        })))
        .unwrap();
    let w = stage.w();
    install_store(w, dir.path());
    let mut feed = crate::workspace::Feed::from_scene(
        &scene,
        ws,
        commands::table(),
        dir.path().join("interface.lingua"),
    );
    feed.placed(ws, 0, Default::default());
    let (_inbox, adder) = crate::adding::Ext::new(None, 0, ws, None).unwrap();
    let placing = w.ext::<Placing>().unwrap();
    let _run = crate::workspace::install(w, &placing.workspace, feed, adder);
    let _desktop = attach(&engine, w.poster(), true).unwrap();
    let (_, broker) = mounted_tests::start(&engine, w.poster(), scene, ws);
    let local = engine.clone();
    let rt = tokio::runtime::Handle::current();
    inspector::connect(w, Rc::new(move || Some((rt.clone(), local.clone()))));
    stage.attach();
    let work = async {
        let owner = engine.behaviors.owner("desktop").unwrap();
        let mut call = desktop("workspace/rename-workspace", json!({"name":"Reading"}));
        call.subject = ws.ulid();
        let preview = owner
            .handle(None, Intent::Check(call.clone()))
            .await
            .unwrap();
        assert_eq!(preview["review"], true);
        assert_eq!(preview["mutation"]["operation"], "rename-workspace");
        assert!(
            owner
                .handle(None, apply(&call, json!("different")))
                .await
                .is_err()
        );
        assert_eq!(snapshot(&engine).await.workspaces[0].name, "Desk");
        let guard = preview["guard"].clone();
        let response = owner
            .handle(None, apply(&call, guard.clone()))
            .await
            .unwrap();
        let after = snapshot(&engine).await;
        assert_eq!(after.workspaces[0].name, "Reading");
        assert_eq!(response["outcome"]["queued"], false);
        assert_eq!(response["outcome"]["receipt"]["revision"], after.revision);
        assert!(owner.handle(None, apply(&call, guard)).await.is_err());
        assert_eq!(snapshot(&engine).await.revision, after.revision);
    };
    tokio::pin!(work);
    loop {
        tokio::select! {
            ()=&mut work=>break,
            _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
        }
    }
    assert!(placing.workspace.model().take_ops().is_empty());
    broker.abort();
}
