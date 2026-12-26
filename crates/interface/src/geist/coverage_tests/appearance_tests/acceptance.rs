use super::*;
use engine::{Engine, actions::Action};
use nucleus::karma::rule_field::RuleFieldInput;
use std::{cell::Cell, future::Future};

mod routes;

mod identity {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../engine/tests/support/karma.rs"
    ));
}

async fn drive<T>(stage: &mut StageDouble, work: impl Future<Output = T>) -> T {
    tokio::pin!(work);
    loop {
        tokio::select! {
            result=&mut work => return result,
            _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
        }
    }
}

async fn engine(dir: &std::path::Path) -> Arc<Engine> {
    let engine = Arc::new(identity::engine().await);
    let cell = ::store::cells::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap();
    cell::geist::install(&engine, cell.uid, dir.to_owned()).unwrap();
    engine
}

async fn request(engine: &Engine, command: Value) -> Result<Value, String> {
    let body: Request = serde_json::from_value(command).unwrap();
    engine.geist(None, body).await.map_err(|e| e.to_string())
}

async fn record(engine: &Engine, name: &str) -> String {
    engine
        .act(
            Action::CreateRecord {
                slug: Some(name.into()),
                kind: nucleus::RecordKind::Plain,
                head: name.into(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn save(engine: &Engine, uid: Option<&str>, effect: &str) -> String {
    let expected_revision = match uid {
        Some(id) => Some(
            ::store::recurrence::get(&engine.store.pool, id)
                .await
                .unwrap()
                .unwrap()
                .revision,
        ),
        None => None,
    };
    engine
        .act(
            Action::SaveKarmaRule {
                identity: None,
                rule: uid.map(str::to_owned),
                expected_revision,
                fields: ["@inventory", ">=2", effect]
                    .map(|s| RuleFieldInput::Text { source: s.into() }),
                request_id: nucleus::new_uid("request"),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn enable(engine: &Engine, draft: Value) -> Value {
    let offer = request(engine, json!({"do":"install","draft":draft}))
        .await
        .unwrap();
    let binding = offer["binding"].clone();
    request(
        engine,
        json!({"do":"change","binding":binding,"change":"enable"}),
    )
    .await
    .unwrap();
    binding
}

async fn fire(engine: &Engine, source: &str, amount: f64) -> String {
    engine.append_user(source, amount).await.unwrap();
    let receipts = engine.run_due_effects().await.unwrap();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert!(receipts[0].ok, "{}", receipts[0].result);
    assert!(receipts[0].result.starts_with("karma:sha256:"));
    receipts[0].result.clone()
}

#[tokio::test]
async fn karma_occurrences_review_release_and_keep_a_later_human_correction() {
    let mut fixture = mount();
    let engine = engine(fixture.dir.path()).await;
    let stage = &mut fixture.stage;
    let _owner = attach(&engine, stage.w().poster(), true).unwrap();
    let themes = theme::themes(stage.w());
    let token = Token::SandBackground;
    let fallback = themes.resolve(Some(1), token);
    let stock = record(&engine, "inventory").await;
    record(&engine, "plan").await;
    let rule = save(&engine, None, "@plan = 0").await;
    let call = json!({"owner":"desktop","version":1,"member":"appearance/paint",
        "subject":fixture.pid.ulid(),"part":[token.identifier()],
        "args":{"input":"overdue","workspace":fixture.ws.ulid(),"value":"#3280C0"}});
    let draft = json!({"name":"Overdue accent","runtime":"rule","budget_ms":30000,"karma":[rule],
    "reads":{},"actions":[{"call":call,"slots":{
        "/value":{"value":{"literal":"#3280C0"},"domain":{"choice":["#3280C0","#CC4400"]}}
    }}]});
    for (path, wrong) in [
        ("/actions/0/slots/~1value/domain/choice/1", json!("#FFFFFF")),
        ("/actions/0/call/args/input", json!("unapproved")),
        (
            "/actions/0/call/args/workspace",
            json!(Pid::generate().ulid()),
        ),
        ("/actions/0/call/part/0", json!("Width")),
    ] {
        let mut invalid = draft.clone();
        *invalid.pointer_mut(path).unwrap() = wrong;
        let denied = drive(
            stage,
            request(&engine, json!({"do":"install","draft":invalid})),
        )
        .await;
        assert!(denied.is_err(), "{path} should refuse the altered grant");
    }
    let binding = drive(stage, enable(&engine, draft)).await;
    let activation = json!({"uid":binding["uid"],"revision":binding["revision"],"operation":"decide","review":true,"budget_ms":30000});
    save(&engine, Some(&rule), &format!("@plan: geist({activation})")).await;
    let review =
        |ticket: &str| json!({"do":"review","ticket":ticket,"binding":binding,"accept":true});
    let change = |name: &str| json!({"do":"change","binding":binding,"change":name});
    let first = drive(stage, fire(&engine, &stock, 2.)).await;
    assert_eq!(themes.resolve(Some(1), token), fallback);
    let accepted = drive(stage, request(&engine, review(&first)))
        .await
        .unwrap();
    assert_eq!(accepted["status"], "committed");
    assert_eq!(
        themes.resolve(Some(1), token),
        (TokenValue::Color([50, 128, 192, 255]), "Live binding")
    );
    assert_eq!(themes.authored(Some(1), token), fallback);
    assert!(
        drive(stage, request(&engine, review(&first)))
            .await
            .is_err()
    );
    drive(stage, request(&engine, change("pause")))
        .await
        .unwrap();
    assert_eq!(themes.resolve(Some(1), token), fallback);
    assert!(
        drive(
            stage,
            request(
                &engine,
                json!({"do":"invoke","binding":binding,"ticket":"retired"})
            )
        )
        .await
        .is_err()
    );
    drive(stage, request(&engine, change("resume")))
        .await
        .unwrap();
    let second = drive(stage, fire(&engine, &stock, 1.)).await;
    assert_ne!(first, second);
    let mut authored = themes.item(1).own;
    let correction = TokenValue::Color([17, 34, 51, 255]);
    authored.set(token, correction);
    fixture
        .declaration
        .paint
        .get_mut(token.identifier())
        .unwrap()
        .paused = true;
    let update = |key: &str, json: String| SceneOp::Setting {
        pid: fixture.pid,
        key: key.into(),
        value: Some(Setting::Text(json.into())),
    };
    crate::theme::replay(
        Some(&stage.w().poster()),
        &[
            update(
                crate::theme::ITEM_KEY,
                serde_json::to_string(&authored).unwrap(),
            ),
            update(
                crate::canvas_host::METADATA,
                serde_json::to_string(&fixture.declaration).unwrap(),
            ),
        ],
    );
    stage.pump();
    assert_eq!(themes.resolve(Some(1), token), (correction, "This Sand"));
    assert!(
        drive(stage, request(&engine, review(&second)))
            .await
            .is_err()
    );
    assert_eq!(themes.resolve(Some(1), token), (correction, "This Sand"));
    assert_eq!(themes.take_unsaved(), Unsaved::default());
}

#[tokio::test]
async fn fiote_cannot_turn_a_behavior_grant_into_a_workspace_or_profile_grant() {
    let mut fixture = mount();
    let engine = engine(fixture.dir.path()).await;
    let stage = &mut fixture.stage;
    let _owner = attach(&engine, stage.w().poster(), true).unwrap();
    let mut paint = desktop(
        "appearance/paint",
        json!({"workspace":fixture.ws.ulid(),"input":"overdue","value":"#3280C0"}),
    );
    paint.subject = fixture.pid.ulid();
    paint.part.push("SandBackground".into());
    let profile = desktop("appearance/profile", json!({"scheme":"Moss"}));
    let mut component = desktop(
        "component/set",
        json!({"property":{"op":"token","args":{"token":"SandBackground","value":"#112233"}}}),
    );
    component.subject = fixture.pid.ulid();
    component.part.push("key/square.activate".into());
    let mut canvas = desktop("canvas", json!({}));
    canvas.owner = "engine".into();
    for call in [paint, profile, component, canvas] {
        let denied = engine::operation_origin::fiote(
            "guest",
            "thread",
            request(&engine, json!({"do":"offer","call":call,"write":true})),
        );
        let reason = drive(stage, denied).await.unwrap_err();
        assert!(reason.contains("lince_workspace"), "{reason}");
    }
    let themes = theme::themes(stage.w());
    assert_eq!(themes.settings_now().scheme, ColorScheme::default());
    assert_eq!(
        themes.resolve(Some(1), Token::SandBackground),
        themes.authored(Some(1), Token::SandBackground)
    );
}

#[tokio::test]
async fn deferred_record_review_keeps_the_initiating_fiote_and_isolates_retries() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path()).await;
    let target = record(&engine, "inventory").await;
    let draft = json!({"name":"Reviewed correction","runtime":"rule","reads":{},"budget_ms":30000,
        "fiotes":["guest"],"actions":[{"review":true,"call":{"owner":"engine","member":"set-quantity-exact",
            "version":1,"subject":target,"args":{"amount":"8"}}}]});
    let binding = enable(&engine, draft).await;
    let command = json!({"do":"invoke","binding":binding,"ticket":"first"});
    let submit = |thread: &'static str| {
        engine::operation_origin::fiote("guest", thread, request(&engine, command.clone()))
    };
    let offer = submit("conversation").await.unwrap();
    assert_eq!(offer["status"], "proposed");
    assert_eq!(offer["initiator"], json!(["guest", "conversation"]));
    assert!(submit("another").await.is_err());
    let accepted = request(
        &engine,
        json!({"do":"review","binding":binding,"ticket":"first","accept":true}),
    )
    .await
    .unwrap();
    assert_eq!(accepted["status"], "committed");
    let count: i64 = ::store::sqlx::query_scalar(
        "SELECT COUNT(*) FROM fact WHERE record_uid=? AND cause_kind='fiote' AND cause_uid=?",
    )
    .bind(target)
    .bind("conversation")
    .fetch_one(&engine.store.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    assert_eq!(submit("conversation").await.unwrap()["status"], "committed");
}

#[test]
fn a_previously_visible_control_cannot_confirm_after_becoming_operator_only() {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    install(stage.w());
    let count = Rc::new(Cell::new(0u32));
    let retained = count.clone();
    let parent = Rc::new(Cell::new(0));
    let subtree = parent.clone();
    stage.w().add_item(
        1,
        "Panel",
        Rc::new(move |w, _, root| {
            let holder = lince_controls::look::column(w, root, 4.);
            subtree.set(holder);
            let result = retained.clone();
            let button = lince_controls::look::button(w, holder, "Allow", move |_| {
                result.set(result.get() + 1)
            });
            w.part_key(button, "permission");
        }),
    );
    stage.place(1, [0., 0.], [248., 184.], Lod::Live);
    stage.attach();
    let w = stage.w();
    let mut op = desktop("activate", Value::Null);
    op.subject = subject(w, 1).unwrap();
    op.part.push("key/permission".into());
    let offered = handle(w, Intent::Check(op.clone()), true).unwrap();
    w.part_key(parent.get(), "geist-authority");
    assert!(handle(w, apply(&op, offered["guard"].clone()), true).is_err());
    assert!(handle(w, Intent::Check(op), true).is_err());
    assert!(!control::list(w, 1).unwrap().to_string().contains("Allow"));
    assert_eq!(count.get(), 0);
}

#[tokio::test]
async fn withdrawing_a_profile_token_decision_preserves_existing_settings() {
    let mut fixture = mount();
    let engine = engine(fixture.dir.path()).await;
    let stage = &mut fixture.stage;
    let _owner = attach(&engine, stage.w().poster(), true).unwrap();
    let themes = theme::themes(stage.w());
    let initial = themes.settings_now();
    let call = desktop(
        "appearance/profile-token",
        json!({"token":"SandBackground","value":"#AA4433"}),
    );
    let draft = json!({"name":"A separate profile action","runtime":"rule","budget_ms":30000,"reads":{},"actions":[{"call":call}]});
    let mut mixed = draft.clone();
    mixed["actions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"call":desktop("appearance/profile",json!({"scheme":"Moss"}))}));
    assert!(
        drive(
            stage,
            request(&engine, json!({"do":"install","draft":mixed}))
        )
        .await
        .is_err()
    );
    let binding = drive(stage, enable(&engine, draft)).await;
    let proposal = drive(
        stage,
        request(
            &engine,
            json!({"do":"invoke","binding":binding,"ticket":"withdraw-me"}),
        ),
    )
    .await
    .unwrap();
    assert_eq!(proposal["status"], "proposed");
    assert_eq!(themes.settings_now(), initial);
    drive(
        stage,
        request(
            &engine,
            json!({"do":"change","binding":binding,"change":"release"}),
        ),
    )
    .await
    .unwrap();
    assert!(
        drive(
            stage,
            request(
                &engine,
                json!({"do":"review","binding":binding,"ticket":"withdraw-me","accept":true})
            )
        )
        .await
        .is_err()
    );
    assert_eq!(themes.settings_now(), initial);
    assert_eq!(themes.take_unsaved(), Unsaved::default());
}

#[test]
fn workspace_profile_placement_and_named_theme_report_the_same_winner_as_rendering() {
    let mut fixture = mount();
    let stage = &mut fixture.stage;
    let ws = fixture.ws;
    let pid = fixture.pid;
    let token = Token::SandBackground;
    let themes = theme::themes(stage.w());
    let workspace = |stage: &mut StageDouble, raw: Value| {
        let ops = [SceneOp::Setting {
            pid: ws,
            key: crate::theme::WORKSPACE_KEY.into(),
            value: Some(Setting::Text(raw.to_string().into())),
        }];
        crate::theme::replay(Some(&stage.w().poster()), &ops);
        stage.pump();
    };
    let mut document = json!({"theme":"night","themes":{
        "night":{"scheme":"Moss","tokens":{"SandBackground":"#113344"}},
        "day":{"scheme":"Light","tokens":{"SandBackground":"#EEEEEE"}}
    }});
    workspace(stage, document.clone());
    let check = |w: &mut World, color: &str, source: &str| {
        let read = token_read(w, &pid.ulid(), json!({"scope":"placement"})).unwrap();
        assert_eq!(read["effective"], color);
        assert_eq!(read["source"], source);
        let frame = crate::canvas_host::native_parts::face_node(w, w.items[&1].root)
            .unwrap()
            .unwrap();
        let painted = w.styles.v(w.rows.vstyle[frame as usize]).fill.to_le_bytes();
        assert_eq!(TokenValue::Color(painted), token.parse(color).unwrap());
        assert_eq!(
            themes.resolve(Some(1), token),
            (token.parse(color).unwrap(), source)
        );
    };
    check(stage.w(), "#113344", "Workspace theme");
    let active = token_read(
        stage.w(),
        &ws.ulid(),
        json!({"scope":"theme","name":"night"}),
    )
    .unwrap();
    assert_eq!(active["active"], true);
    assert_eq!(active["consumers"], json!([pid.ulid()]));
    document["themes"]["day"]["tokens"]["SandBackground"] = json!("#F0F0F0");
    workspace(stage, document.clone());
    let inactive =
        token_read(stage.w(), &ws.ulid(), json!({"scope":"theme","name":"day"})).unwrap();
    assert_eq!(inactive["active"], false);
    assert_eq!(inactive["authored"], "#F0F0F0");
    assert_eq!(inactive["consumer_count"], 0);
    check(stage.w(), "#113344", "Workspace theme");
    let global = desktop(
        "appearance/profile-token",
        json!({"token":"SandBackground","value":"#326632"}),
    );
    next(stage.w(), &global, "all", 1).unwrap();
    check(stage.w(), "#326632", "All Sands");
    let kind = desktop(
        "appearance/profile-token",
        json!({"token":"SandBackground","kind":"Square","value":"#323266"}),
    );
    next(stage.w(), &kind, "square", 1).unwrap();
    check(stage.w(), "#323266", "Sand type");
    document["tokens"] = json!({"SandBackground":"#336699"});
    workspace(stage, document);
    check(stage.w(), "#336699", "Workspace");
    let local = token_read(stage.w(), &ws.ulid(), json!({"scope":"workspace"})).unwrap();
    assert_eq!(local["reset"]["value"], "#326632");
    assert_eq!(local["reset"]["source"], "All Sands");
    let square = token_read(
        stage.w(),
        &ws.ulid(),
        json!({"scope":"workspace","kind":"Square"}),
    )
    .unwrap();
    assert_eq!(square["effective"], "#336699");
    assert_eq!(square["reset"]["value"], "#323266");
    assert_eq!(square["reset"]["source"], "Sand type");
    assert_eq!(square["consumers"], json!([pid.ulid()]));
    assert!(
        token_read(
            stage.w(),
            &ws.ulid(),
            json!({"scope":"workspace","kind":"Unknown"})
        )
        .is_err()
    );
    let mut style = themes.item(1);
    style.own.set(token, token.parse("#551122").unwrap());
    themes.restore_item(stage.w(), 1, style);
    check(stage.w(), "#551122", "This Sand");
    let item = token_read(stage.w(), &pid.ulid(), json!({"scope":"placement"})).unwrap();
    assert_eq!(item["reset"]["value"], "#336699");
    let local = token_read(stage.w(), &ws.ulid(), json!({"scope":"workspace"})).unwrap();
    assert_eq!(local["consumer_count"], 0);
}
