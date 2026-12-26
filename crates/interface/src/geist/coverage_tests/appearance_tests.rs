use super::*;
use lince_content::vocab::Lod;
use lince_controls::theme::{self, ColorScheme, Token, TokenValue, Unsaved};
use lince_scene::{NewWorkspace, Scene, SceneOp, Value as Setting};
use nucleus::canvas::{Metadata, style::Paint};

fn next(w: &mut World, call: &Call, ticket: &str, revision: u64) -> Result<Value, String> {
    let offer = handle(w, Intent::Check(call.clone()), true)?;
    let mut command = apply(call, offer["guard"].clone());
    if let Intent::Apply {
        binding,
        ticket: key,
        ..
    } = &mut command
    {
        binding.revision = revision;
        *key = ticket.into();
    }
    handle(w, command, true)
}

mod acceptance;

struct Fixture {
    stage: StageDouble,
    dir: tempfile::TempDir,
    _inbox: crate::adding::Ext,
    ws: Pid,
    pid: Pid,
    declaration: Metadata,
}

fn mount() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let (ws, pid) = (Pid::generate(), Pid::generate());
    let mut scene = Scene::new();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: lince_scene::Workspace::new(ws, "Paint", 0),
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
    let _run = crate::workspace::install(w, &placing.workspace, feed, adder.clone());
    crate::theme::install(w, Default::default(), Some(adder));
    let token = Token::SandBackground;
    let mut declaration = Metadata::default();
    declaration.paint.insert(
        token.identifier().into(),
        Paint {
            input: "overdue".into(),
            choices: vec!["#3280C0".into(), "#CC4400".into()],
            ttl_ms: 5000,
            paused: false,
        },
    );
    let json = serde_json::to_string(&declaration).unwrap();
    assert!(crate::theme::live::private(&json));
    w.add_item(1, "Task", Rc::new(|_, _, _| {}));
    crate::areas::placed(w, 1, pid);
    crate::theme::declared(
        w,
        1,
        pid,
        ws,
        crate::sands::SQUARE,
        &[(
            crate::canvas_host::METADATA.into(),
            Setting::Text(json.into()),
        )],
    );
    stage.place(1, [0., 0.], [248., 184.], Lod::Live);
    stage.attach();
    Fixture {
        stage,
        dir,
        _inbox,
        ws,
        pid,
        declaration,
    }
}

pub(super) fn exercise(cases: &mut Cases) {
    let mut fixture = mount();
    let (ws, pid) = (fixture.ws, fixture.pid);
    let token = Token::SandBackground;
    let w = fixture.stage.w();
    let themes = theme::themes(w);
    let fallback = themes.resolve(Some(1), token);
    let mut paint = desktop(
        "appearance/paint",
        json!({"workspace":ws.ulid(),"input":"overdue","value":"#3280C0"}),
    );
    paint.subject = pid.ulid();
    paint.part.push(token.identifier().into());
    let check = handle(w, Intent::Check(paint.clone()), true).unwrap();
    assert_eq!(check["review"], true);
    let stale = apply(&paint, check["guard"].clone());
    for (field, value) in [
        ("workspace", json!(Pid::generate().ulid())),
        ("input", json!("another")),
        ("value", json!("#FFFFFF")),
        ("ttl_ms", json!(99999)),
    ] {
        let mut changed = paint.clone();
        changed.args[field] = value;
        assert!(handle(w, Intent::Check(changed), true).is_err());
    }
    let mut changed = paint.clone();
    changed.part = vec!["Width".into()];
    assert!(handle(w, Intent::Check(changed), true).is_err());
    let reply = next(w, &paint, "one", 1).unwrap();
    assert_eq!(reply["outcome"]["active"], true);
    assert!(handle(w, stale, true).is_err());
    assert_eq!(
        themes.resolve(Some(1), token),
        (TokenValue::Color([50, 128, 192, 255]), "Live binding")
    );
    assert_eq!(themes.authored(Some(1), token), fallback);
    assert!(!themes.item(1).own.0.contains_key(&token));
    assert_eq!(themes.take_unsaved(), Unsaved::default());
    assert_eq!(
        handle(w, Intent::Check(paint.clone()), true).unwrap()["review"],
        false
    );
    assert!(next(w, &paint, "different-revision", 2).is_err());
    assert_eq!(
        next(w, &paint, "one", 1).unwrap()["outcome"]["duplicate"],
        true
    );
    let mut clear = paint.clone();
    clear.args["value"] = Value::Null;
    next(w, &clear, "none", 1).unwrap();
    assert_eq!(themes.resolve(Some(1), token), fallback);
    next(w, &paint, "two", 1).unwrap();
    w.run_timers(lince_wire::now_ns().saturating_add(5_100_000_000));
    assert_eq!(themes.resolve(Some(1), token), fallback);
    next(w, &paint, "three", 1).unwrap();
    let pending = handle(w, Intent::Check(paint.clone()), true).unwrap();
    let release = Intent::Release(Revision {
        uid: "mounted".into(),
        revision: 1,
    });
    let released = handle(w, release, true).unwrap();
    assert_eq!(released["released_paint"], 1);
    assert_eq!(themes.resolve(Some(1), token), fallback);
    assert!(handle(w, apply(&paint, pending["guard"].clone()), true).is_err());
    assert_eq!(
        handle(w, Intent::Check(paint.clone()), true).unwrap()["review"],
        true
    );
    assert_eq!(themes.take_unsaved(), Unsaved::default());
    cases.save(
        "appearance",
        "paint",
        json!({"kind":"approved Sand paint clears on input loss, timeout and release",
        "refusal":"unlisted colors, stale approvals and another binding revision were refused"}),
    );
    let profile = desktop("appearance/profile", json!({"scheme":"Moss"}));
    let check = handle(w, Intent::Check(profile.clone()), true).unwrap();
    assert_eq!(check["review"], true);
    let mut scoped = profile.clone();
    scoped.subject = pid.ulid();
    assert!(handle(w, Intent::Check(scoped), true).is_err());
    assert!(handle(w, apply(&profile, Value::Null), true).is_err());
    handle(w, apply(&profile, check["guard"].clone()), true).unwrap();
    assert_eq!(themes.settings_now().scheme, ColorScheme::Moss);
    assert!(themes.take_unsaved().theme);
    assert!(handle(w, apply(&profile, check["guard"].clone()), true).is_err());
    cases.save(
        "appearance",
        "profile",
        json!({"kind":"reviewed local profile scheme",
        "refusal":"a placement cannot address profile settings and stale profile previews fail"}),
    );
}

#[tokio::test]
async fn paint_uses_only_approved_colors_and_falls_back_without_authoring_changes() {
    exercise(&mut Cases::default());
}
