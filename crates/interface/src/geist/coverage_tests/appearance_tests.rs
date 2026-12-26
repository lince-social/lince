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
    w.add_item(
        1,
        "Task",
        Rc::new(|w, _, root| {
            let frame = w.node(
                root,
                lince_content::rows::NodeKind::Box,
                lince_content::style::LayoutStyle::column().fixed(100., 100.),
                lince_sands::sand::square_visual(),
            );
            w.part_key(frame, "square.face");
        }),
    );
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
    let mut visible = desktop("appearance", json!({"scope":"placement"}));
    visible.subject = pid.ulid();
    visible.part.push(token.identifier().into());
    let inspected = handle(w, Intent::Read(visible), true).unwrap();
    assert_eq!(inspected["source"], "Live binding");
    assert!(inspected["effective"].is_null());
    assert_eq!(inspected["fallback"], fallback.0.display());
    let face = token_read(w, &pid.ulid(), json!({"scope":"face"})).unwrap();
    assert!(face["effective"].is_null());
    assert_eq!(face["reset"]["value"], fallback.0.display());
    assert_eq!(face["source"], "Live binding");
    assert!(!face.to_string().contains("#3280C0"));
    assert!(!inspected.to_string().contains("#3280C0"));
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
    profile_tokens(w, cases, pid);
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

fn token_read(w: &mut World, subject: &str, args: Value) -> Result<Value, String> {
    let mut call = desktop("appearance", args);
    call.part.push("SandBackground".into());
    call.subject = subject.to_owned();
    handle(w, Intent::Read(call), true)
}

fn profile_tokens(w: &mut World, cases: &mut Cases, pid: Pid) {
    let inspect = || json!({"scope":"profile","kind":"Square"});
    let before = token_read(w, "", inspect()).unwrap();
    assert!(token_read(w, &pid.ulid(), inspect()).is_err());
    let set = desktop(
        "appearance/profile-token",
        json!({"kind":"Square","token":"SandBackground","value":"#2A6A82"}),
    );
    let offer = handle(w, Intent::Check(set.clone()), true).unwrap();
    assert_eq!(offer["review"], true);
    let mut different = set.clone();
    different.args["kind"] = json!("Text");
    assert!(handle(w, apply(&different, offer["guard"].clone()), true).is_err());
    for args in [
        json!({"token":"FontSize","value":"100000"}),
        json!({"token":"CanvasBackground","kind":"Square","value":"#336699"}),
        json!({"token":"SandBackground","value":"#33669900"}),
    ] {
        assert!(
            handle(
                w,
                Intent::Check(desktop("appearance/profile-token", args)),
                true
            )
            .is_err()
        );
    }
    let applied = handle(w, apply(&set, offer["guard"].clone()), true).unwrap();
    assert_eq!(applied["outcome"]["changed"], true);
    assert!(handle(w, apply(&set, offer["guard"].clone()), true).is_err());
    let read = token_read(w, "", inspect()).unwrap();
    assert_eq!(read["authored"], "#2A6A82");
    assert_eq!(read["effective"], "#2A6A82");
    assert_eq!(read["source"], "Sand type");
    assert_eq!(read["reset"]["value"], before["effective"]);
    assert_eq!(read["consumers"], json!([pid.ulid()]));
    let mut reset = set;
    reset.args["value"] = Value::Null;
    let cleared = next(w, &reset, "reset", 1).unwrap();
    assert_eq!(cleared["outcome"]["reset"], true);
    assert_eq!(token_read(w, "", inspect()).unwrap(), before);
    cases.save(
        "appearance",
        "profile-token",
        json!({"kind":"separately reviewed override and reset for one Sand type",
        "refusal":"stale review, retarget, invalid alpha and out-of-range token denied"}),
    );
    cases.save("desktop-reads","appearance",json!({"kind":"authored and effective values, winning source, consumers and reset",
        "refusal":"a profile reading rejects a placement address and live input colors stay private"}));
}

#[test]
fn paint_revoked_by_cell_source_or_replacement_requires_a_new_review() {
    let mut fixture = mount();
    let (ws, pid) = (fixture.ws, fixture.pid);
    let w = fixture.stage.w();
    let token = Token::SandBackground;
    let themes = theme::themes(w);
    let fallback = themes.authored(Some(1), token);
    let mut paint = desktop(
        "appearance/paint",
        json!({"workspace":ws.ulid(),"input":"overdue","value":"#3280C0"}),
    );
    paint.subject = pid.ulid();
    paint.part.push(token.identifier().into());
    next(w, &paint, "one", 1).unwrap();
    let stale = handle(w, Intent::Check(paint.clone()), true).unwrap()["guard"].clone();
    let hints = crate::canvas_host::native_parts::describe(w, 1);
    assert!(!hints.is_empty());
    assert!(
        hints
            .iter()
            .flat_map(|p| &p.tokens)
            .all(|t| !matches!(t.token.as_str(), "background" | "border"))
    );
    w.store.cell_sources.insert(1, "practice".into());
    assert!(handle(w, Intent::Check(paint.clone()), true).is_err());
    assert_eq!(themes.resolve(Some(1), token), fallback);
    fixture.stage.pump();
    let w = fixture.stage.w();
    assert_eq!(themes.resolve(Some(1), token), fallback);
    w.store.cell_sources.remove(&1);
    assert!(handle(w, apply(&paint, stale), true).is_err());
    assert_eq!(
        handle(w, Intent::Check(paint.clone()), true).unwrap()["review"],
        true
    );
    next(w, &paint, "two", 1).unwrap();
    let stale = handle(w, Intent::Check(paint.clone()), true).unwrap()["guard"].clone();
    let root = w.items[&1].root;
    let face = crate::canvas_host::native_parts::face_node(w, root)
        .unwrap()
        .unwrap();
    w.poster().post(move |w| w.rows.rebind(face));
    fixture.stage.pump();
    let w = fixture.stage.w();
    assert_eq!(themes.resolve(Some(1), token), fallback);
    assert!(handle(w, apply(&paint, stale), true).is_err());
    assert_eq!(
        handle(w, Intent::Check(paint.clone()), true).unwrap()["review"],
        true
    );
    next(w, &paint, "three", 1).unwrap();
    let stale = handle(w, Intent::Check(paint.clone()), true).unwrap()["guard"].clone();
    let replacement = Pid::generate();
    crate::areas::placed(w, 1, replacement);
    crate::theme::declared(
        w,
        1,
        replacement,
        ws,
        crate::sands::SQUARE,
        &[(
            crate::canvas_host::METADATA.into(),
            Setting::Text(serde_json::to_string(&fixture.declaration).unwrap().into()),
        )],
    );
    assert_eq!(themes.resolve(Some(1), token), fallback);
    assert!(handle(w, apply(&paint, stale), true).is_err());
    assert!(handle(w, Intent::Check(paint.clone()), true).is_err());
    assert!(token_read(w, &pid.ulid(), json!({"scope":"face"})).is_err());
    paint.subject = replacement.ulid();
    assert_eq!(
        handle(w, Intent::Check(paint), true).unwrap()["review"],
        true
    );
    assert_eq!(themes.take_unsaved(), Unsaved::default());
}
