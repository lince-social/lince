use super::*;
use crate::{
    canvas_host::{self, checkpoint::roundtrip, desk, inspector},
    sands,
};
use lince_content::rows::Role;
use lince_journal::{Journal, Options, Sender};
use lince_scene::{Batch, Content, NewPlacement, ZAt};
use lince_workspace::component::{self, Command, Property};
use nucleus::canvas::{self as api, Mutation, Request as Query, declaration::Project};
use std::{fs, path::Path, time::Instant};

const FACE: &str = "SandBackground";
const BLUE: &str = "#132C41";
const TIMEOUT: Duration = Duration::from_secs(12);
const THREAD: &str = "paint-conversation";

fn fill(workspace: u64, placement: &str) -> Mutation {
    Mutation::SetToken {
        workspace,
        placement: Some(placement.into()),
        theme: None,
        token: FACE.into(),
        value: Some(BLUE.into()),
    }
}

fn picture(stage: &mut StageDouble, face: &Call) -> Value {
    control::read(stage.w(), face).unwrap()["style"]["background"].clone()
}

async fn manual(stage: &mut StageDouble, edit: Command) {
    let w = stage.w();
    let panel = component::state(w);
    w.set(panel.target, Some(1));
    let rev = w.peek(panel.rev).unwrap();
    let host = w.ext::<component::Host>().unwrap();
    (host.run)(w, 1, edit).unwrap();
    tokio::time::timeout(TIMEOUT, async {
        while stage.w().peek(panel.rev) == Some(rev) {
            tokio::time::sleep(Duration::from_millis(1)).await;
            stage.pump();
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "Missing inspector receipt: {:?}",
            stage.w().peek(panel.status)
        )
    });
    assert_eq!(
        stage.w().peek(panel.status).unwrap().as_ref(),
        "Component edit applied."
    );
}

async fn consent(stage: &mut StageDouble, engine: &Engine) -> Value {
    let requested = engine.ask_workspace(
        "artist",
        "artist",
        "Artist",
        THREAD,
        json!({"op":"inspect","subject":"Swatch"}),
    );
    tokio::pin!(requested);
    let mut clicks = 0;
    let result = tokio::time::timeout(TIMEOUT, async {
        loop {
            tokio::select! {
                reply=&mut requested=>break reply,
                _=tokio::time::sleep(Duration::from_millis(1))=>{
                    stage.pump();
                    let button="Allow here · Swatch (0, 0)";
                    if stage.find(Role::Button,button).is_some(){
                        let controls=control::workspace_controls(stage.w(),2,None).unwrap();
                        assert!(!controls.to_string().contains(button));
                        stage.click(Role::Button,button).unwrap();
                        clicks+=1;
                    }
                }
            }
        }
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(clicks, 1);
    assert_eq!(result["pieces"][0]["fiote_can_edit"], true);
    result
}

fn file(root: &Path, ws: Pid, id: &str, blocked: bool) -> usize {
    let directory = root.join("workspaces");
    let path = directory.join(format!("Workspace-{}.lingua", ws.ulid()));
    let (_, mut doc) = Project::read(fs::read_to_string(&path).unwrap(), |part| {
        fs::read_to_string(directory.join(part)).map_err(|e| e.to_string())
    })
    .unwrap();
    let selected = doc
        .layout
        .items
        .iter_mut()
        .find(|item| item.id == id)
        .unwrap();
    selected.tokens.insert(FACE.into(), BLUE.into());
    if blocked {
        selected.metadata.paint.insert(
            FACE.into(),
            Paint {
                input: "unapproved".into(),
                choices: vec![BLUE.into()],
                ttl_ms: 10000,
                paused: false,
            },
        );
    } else {
        assert!(selected.metadata.paint.remove(FACE).is_some());
    }
    let project = Project::render(&doc, false).unwrap();
    let mut written = 0;
    for (part, text) in project.parts {
        let p = directory.join(part);
        if !p.exists() {
            written += text.len();
            fs::write(p, text).unwrap();
        }
    }
    fs::write(path, &project.root).unwrap();
    written + project.root.len()
}

struct Expected {
    ws: Pid,
    placement: lince_scene::Placement,
    name: String,
    face: Call,
    original: Value,
    count: usize,
    sample: usize,
    version: u64,
    revision: u64,
    painted: Mutation,
}

impl Expected {
    fn unchanged(&self, writer: &mut Sender) {
        let (version, _) = writer.read_version().recv_timeout(TIMEOUT).unwrap();
        assert_eq!(version, self.version);
    }

    async fn check(
        &mut self,
        stage: &mut StageDouble,
        writer: &mut Sender,
        route: &str,
        start: Instant,
        undo: Option<&str>,
    ) -> String {
        let received = start.elapsed();
        let expected = if undo.is_none() {
            json!([19, 44, 65, 255])
        } else {
            self.original.clone()
        };
        tokio::time::timeout(TIMEOUT, async {
            loop {
                stage.pump();
                if picture(stage, &self.face) == expected {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "{route} rendered {:?}, expected {expected}",
                picture(stage, &self.face)
            )
        });
        let displayed = start.elapsed();
        writer.flush_blocking(TIMEOUT).unwrap();
        let flushed = start.elapsed();
        let (version, scene) = writer.read_version().recv_timeout(TIMEOUT).unwrap();
        assert!(version > self.version);
        let ops = version - self.version;
        self.version = version;
        self.revision += 1;
        let receipts = roundtrip::receipts(&scene, self.ws);
        assert_eq!(
            receipts.last().unwrap().receipt.revision,
            self.revision,
            "{route} unexpected revision"
        );
        if self.count == 1 {
            assert_eq!(
                receipts.len(),
                self.revision as usize,
                "{route} unexpected receipt count"
            );
        }
        let entry = receipts
            .iter()
            .find(|k| k.receipt.revision == self.revision)
            .unwrap();
        let receipt = &entry.receipt;
        assert_eq!(receipt.persistence, api::Persistence::Saved);
        assert_eq!(
            receipt.affected_placements,
            std::slice::from_ref(&self.name)
        );
        let mutation = if let Some(id) = undo {
            Mutation::UndoChanges { receipt: id.into() }
        } else {
            self.painted.clone()
        };
        let exact = |mutation| {
            nucleus::json::sha256(&Query::Mutate {
                request_id: receipt.request_id.clone(),
                expected_revision: self.revision - 1,
                mutation,
            })
            .unwrap()
        };
        assert!(
            entry.hash == exact(mutation.clone())
                || entry.hash
                    == exact(Mutation::Batch {
                        mutations: vec![mutation]
                    }),
            "{route} changed more than the reviewed property"
        );
        assert_eq!(scene.placements.len(), self.count);
        let pid = self.placement.pid;
        assert_eq!(
            scene.placements[&pid], self.placement,
            "{route} changed placement fields"
        );
        let setting = scene
            .settings
            .get(&(pid, crate::theme::ITEM_KEY.into()))
            .unwrap();
        let Setting::Text(value) = setting else {
            panic!("Missing Sand setting")
        };
        let tokens = crate::theme::tokens_of(value).unwrap();
        if undo.is_none() {
            assert_eq!(tokens.0.len(), 1);
            assert_eq!(tokens.0[&Token::SandBackground].display(), BLUE);
        } else {
            assert!(tokens.0.is_empty());
        }
        assert_eq!(theme::themes(stage.w()).take_unsaved(), Unsaved::default());
        if !cfg!(debug_assertions) {
            eprintln!(
                "workspace-background {}",
                json!({"route":route,"sample":self.sample,"placements":self.count,"undo":undo.is_some(),
                "receipt_us":received.as_micros(),"visible_confirmed_us":displayed.as_micros(),"flush_confirmed_us":flushed.as_micros(),
                "journal_delta":ops,"revision":self.revision})
            );
        }
        receipt.request_id.clone()
    }

    async fn undo(
        &mut self,
        stage: &mut StageDouble,
        writer: &mut Sender,
        engine: &Engine,
        route: &str,
        id: &str,
    ) {
        let before = Instant::now();
        let request = Query::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: self.revision,
            mutation: Mutation::UndoChanges { receipt: id.into() },
        };
        let response = drive(
            stage,
            engine.act(
                Action::Canvas {
                    canvas: Some(canvas_host::uid("canvas", self.ws)),
                    request,
                },
                None,
            ),
        )
        .await
        .unwrap()
        .data
        .unwrap();
        assert_eq!(response["receipt"]["persistence"], "saved");
        self.check(stage, writer, route, before, Some(id)).await;
    }
}

async fn exercise_routes(count: usize, sample: usize) {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path()).await;
    let journal_path = root.path().join("journal");
    let (journal, _, mut lanes) = Journal::open(
        &journal_path,
        Options {
            senders: 4,
            ..Default::default()
        },
    )
    .unwrap();
    let mut writer = lanes.pop().unwrap();
    let host_writer = lanes.pop().unwrap();
    let mut files = lanes.pop().unwrap();
    let sink = crate::adding::SharedSink::new(Box::new(lanes.pop().unwrap()));
    let (send, _content, _dynamics) = lince_wire::channels().unwrap();
    let ws = Pid::generate();
    let (runner, _, adder) =
        lince_stage::harness::spawn_null_with(Default::default(), send, move |s| {
            let canvas = s.add_workspace();
            let view = s.add_view(0, canvas);
            s.set_camera(view, [0., 0.], 1.);
            s.set_workspace_pid(canvas, ws);
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, Some(sink)).unwrap();
            ext.spaces_mut().placed(ws, canvas, Default::default());
            ext.spaces_mut().set_order(s, &[ws]);
            (adder, ext)
        })
        .unwrap();
    let mut ops = vec![SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: lince_scene::Workspace::new(ws, "Palette", 0),
        settings: vec![],
    }))];
    let mut pid = Pid::NIL;
    for i in 0..count {
        let mut placement = crate::adding::new_placement(
            Content::Native {
                kind: sands::SQUARE.into(),
            },
            [(i % 100) as f64 * 300., (i / 100) as f64 * 250.],
            [248., 184.],
            if i == 0 { "Swatch" } else { "Extra" },
        );
        placement.workspace = ws;
        if i == 0 {
            pid = placement.pid;
        }
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement,
            area: None,
            settings: vec![],
            at: ZAt::Top,
        })));
    }
    for chunk in ops.chunks(128) {
        writer.push(Batch {
            group: 0,
            ops: chunk.to_vec(),
        });
    }
    writer.flush_blocking(TIMEOUT).unwrap();
    let (version, scene) = writer.read_version().recv_timeout(TIMEOUT).unwrap();
    assert_eq!(scene.placements.len(), count);
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1280., 840.]);
    let w = stage.w();
    install_store(w, root.path());
    let mut feed = crate::workspace::Feed::from_scene(
        &scene,
        ws,
        crate::commands::table(),
        root.path().join("interface.lingua"),
    );
    feed.placed(ws, 0, Default::default());
    let workspace = w.ext::<Placing>().unwrap();
    let _run = crate::workspace::install(w, &workspace.workspace, feed, adder.clone());
    let _owner = attach(&engine, w.poster(), true).unwrap();
    assert!(adder.content(w.poster()));
    crate::theme::install(w, Default::default(), Some(adder.clone()));
    let (_send, rx) = tokio::sync::mpsc::channel(16);
    let rt = tokio::runtime::Handle::current();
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
    let service = canvas_host::start(
        &rt,
        cell,
        adder,
        ws,
        host_writer,
        rx,
        Some(w.poster()),
        root.path().into(),
        root.path().join("assets"),
        None,
    )
    .unwrap();
    let local = engine.clone();
    inspector::connect(w, Rc::new(move || Some((rt.clone(), local.clone()))));
    assert!(sands::declare(w, 1, sands::SQUARE, "Swatch", &[], pid, 0));
    crate::areas::placed(w, 1, pid);
    crate::theme::declared(w, 1, pid, ws, sands::SQUARE, &[]);
    w.add_item(
        2,
        "Conversation",
        Rc::new(move |w, _, root| {
            w.set_layout(root, lince_controls::look::column_layout());
            desk::controls(w, root, THREAD.into(), desk::Controls::All);
        }),
    );
    stage.place(1, [0., 0.], [248., 184.], Lod::Live);
    stage.place(2, [0., 300.], [1200., 310.], Lod::Live);
    stage.attach();
    stage.pump();
    let mut face = desktop("control", Value::Null);
    face.subject = pid.ulid();
    face.part.push("key/square.face".into());
    let name = canvas_host::uid("placement", pid);
    let painted = fill(canvas_host::workspace_id(&scene, ws), &name);
    let original = picture(&mut stage, &face);
    assert!(original.is_array());
    assert_ne!(original, json!([19, 44, 65, 255]));
    let mut check = Expected {
        ws,
        placement: scene.placements[&pid].clone(),
        name,
        face: face.clone(),
        original,
        count,
        sample,
        version,
        revision: 0,
        painted: painted.clone(),
    };
    let queries = engine.watch_query_changes();
    let _facts = engine.subscribe();
    let _deadlines = engine.subscribe_karma_deadline_changes();
    let general = queries.borrow().general;
    let color = || Property::Token {
        token: FACE.into(),
        value: Some(BLUE.into()),
    };
    let command = |name: &str| Command::Set {
        part: name.into(),
        property: color(),
    };
    let inspector = stage.w().ext::<component::Host>().unwrap();
    assert!((inspector.run)(stage.w(), 1, command("Private field")).is_err());
    check.unchanged(&mut writer);
    let before = Instant::now();
    manual(&mut stage, command("Square")).await;
    let id = check
        .check(&mut stage, &mut writer, "inspector", before, None)
        .await;
    let before = Instant::now();
    manual(&mut stage, Command::Undo).await;
    check
        .check(&mut stage, &mut writer, "inspector", before, Some(&id))
        .await;
    assert_eq!(queries.borrow().general, general);

    let mut set = face.clone();
    set.member = "component/set".into();
    set.args = json!({"property":color()});
    let owner = engine.behaviors.owner("desktop").unwrap();
    let preview = drive(&mut stage, owner.handle(None, Intent::Check(set.clone())))
        .await
        .unwrap();
    assert_eq!(preview["review"], true);
    let node = control::resolve(stage.w(), &face).unwrap().node;
    stage.w().rows.rebind(node);
    assert!(
        drive(
            &mut stage,
            owner.handle(None, apply(&set, preview["guard"].clone()))
        )
        .await
        .is_err()
    );
    check.unchanged(&mut writer);
    let start = Instant::now();
    let grant=drive(&mut stage,enable(&engine,json!({"name":"Set swatch","runtime":"rule","reads":{},"budget_ms":30000,"actions":[{"call":set}]}))).await;
    let proposal = drive(
        &mut stage,
        request(
            &engine,
            json!({"do":"invoke","binding":grant,"ticket":"approved-swatch"}),
        ),
    )
    .await
    .unwrap();
    assert_eq!(proposal["status"], "proposed");
    check.unchanged(&mut writer);
    let general = queries.borrow().general;
    let before = Instant::now();
    let accepted = drive(
        &mut stage,
        request(
            &engine,
            json!({"do":"review","accept":true,"binding":grant,"ticket":"approved-swatch"}),
        ),
    )
    .await
    .unwrap();
    assert_eq!(accepted["status"], "committed");
    let id = check
        .check(&mut stage, &mut writer, "geist", before, None)
        .await;
    assert_eq!(queries.borrow().general, general);
    check
        .undo(&mut stage, &mut writer, &engine, "geist", &id)
        .await;
    let geist_prepare = before.duration_since(start);

    let ask = |request| engine.ask_workspace("artist", "artist", "Artist", THREAD, request);
    let edit = |revision: &Value| json!({"op":"edit","request_id":"paint","revision":revision,"pieces":[{"id":"subject","tokens":{(FACE):BLUE}}]});
    assert!(drive(&mut stage, ask(edit(&Value::Null))).await.is_err());
    check.unchanged(&mut writer);
    let start = Instant::now();
    let offer = consent(&mut stage, &engine).await;
    let general = queries.borrow().general;
    let before = Instant::now();
    let change = edit(&offer["revision"]);
    let answer = drive(&mut stage, ask(change.clone())).await.unwrap();
    assert_eq!(answer["flushed"], true);
    assert_eq!(answer["verified"], true);
    let id = check
        .check(&mut stage, &mut writer, "fiote", before, None)
        .await;
    assert_eq!(
        drive(&mut stage, ask(change.clone())).await.unwrap()["receipt"],
        "paint"
    );
    check.unchanged(&mut writer);
    let fiote_prepare = before.duration_since(start);
    let before = Instant::now();
    let undo=drive(&mut stage,ask(json!({"op":"undo","revision":answer["revision"],"request_id":"undo-paint","receipt":"paint"}))).await.unwrap();
    assert_eq!(undo["verified"], true);
    check
        .check(&mut stage, &mut writer, "fiote", before, Some(&id))
        .await;
    stage.click(Role::Button, "Revoke access").unwrap();
    assert!(drive(&mut stage, ask(change)).await.is_err());
    check.unchanged(&mut writer);
    assert_eq!(queries.borrow().general, general);

    let source = record(&engine, "inventory").await;
    record(&engine, "plan").await;
    let rule = save(&engine, None, "@plan = 0").await;
    let action = Query::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: 0,
        mutation: painted,
    };
    let draft = json!({"name":"Karma swatch","runtime":"rule","reads":{},"budget_ms":30000,"karma":[rule],"actions":[{"call":{
        "owner":"engine","member":"canvas","version":1,"args":{"canvas":canvas_host::uid("canvas",ws),"request":action}
    }}]});
    let grant = drive(&mut stage, enable(&engine, draft)).await;
    let activation = json!({"uid":grant["uid"],"revision":grant["revision"],"operation":"decide","review":true,"budget_ms":30000});
    save(&engine, Some(&rule), &format!("@plan: geist({activation})")).await;
    let review = |ticket: &str, accept: bool| json!({"do":"review","ticket":ticket,"binding":grant,"accept":accept});
    let first = drive(&mut stage, fire(&engine, &source, 2.)).await;
    let declined = drive(&mut stage, request(&engine, review(&first, false)))
        .await
        .unwrap();
    assert_eq!(declined["status"], "declined");
    check.unchanged(&mut writer);
    let start = Instant::now();
    let second = drive(&mut stage, fire(&engine, &source, 1.)).await;
    assert_ne!(first, second);
    let general = queries.borrow().general;
    let before = Instant::now();
    let accepted = drive(&mut stage, request(&engine, review(&second, true)))
        .await
        .unwrap();
    assert_eq!(accepted["status"], "committed");
    let id = check
        .check(&mut stage, &mut writer, "karma", before, None)
        .await;
    let karma_prepare = before.duration_since(start);
    assert!(
        drive(&mut stage, request(&engine, review(&second, true)))
            .await
            .is_err()
    );
    check.unchanged(&mut writer);
    check
        .undo(&mut stage, &mut writer, &engine, "karma", &id)
        .await;
    assert_eq!(queries.borrow().general, general);

    let start = Instant::now();
    let (lane, written) = drive(
        &mut stage,
        roundtrip::pass(root.path(), ws, engine.clone(), files),
    )
    .await;
    files = lane;
    written.unwrap();
    let checkpoint = start.elapsed();
    file(root.path(), ws, &check.name, true);
    let (lane, blocked) = drive(
        &mut stage,
        roundtrip::pass(root.path(), ws, engine.clone(), files),
    )
    .await;
    files = lane;
    assert!(blocked.is_err());
    check.unchanged(&mut writer);
    let external = file(root.path(), ws, &check.name, false);
    let before = Instant::now();
    let (lane, committed) = drive(
        &mut stage,
        roundtrip::pass(root.path(), ws, engine.clone(), files),
    )
    .await;
    files = lane;
    committed.unwrap();
    let id = check
        .check(&mut stage, &mut writer, "lingua", before, None)
        .await;
    check
        .undo(&mut stage, &mut writer, &engine, "lingua", &id)
        .await;
    assert_eq!(queries.borrow().general, general);
    let (files, result) = drive(
        &mut stage,
        roundtrip::pass(root.path(), ws, engine.clone(), files),
    )
    .await;
    result.unwrap();
    drop(files);
    assert_eq!(check.revision, 10);
    let kept = roundtrip::receipts(&writer.read_scene().recv_timeout(TIMEOUT).unwrap(), ws);
    service.abort();
    let _ = service.await;
    runner.stop().unwrap();
    drop(writer);
    journal.close();
    let start = Instant::now();
    let (journal, recovered, lanes) = Journal::open(&journal_path, Default::default()).unwrap();
    let restore = start.elapsed();
    assert_eq!(recovered.scene.placements.len(), count);
    let receipts = roundtrip::receipts(&recovered.scene, ws);
    assert_eq!(receipts, kept);
    assert!(
        receipts
            .iter()
            .all(|r| r.receipt.persistence == api::Persistence::Saved)
    );
    assert_eq!(recovered.scene.placements[&pid], scene.placements[&pid]);
    let Setting::Text(value) = &recovered.scene.settings[&(pid, crate::theme::ITEM_KEY.into())]
    else {
        panic!()
    };
    assert!(crate::theme::tokens_of(value).unwrap().0.is_empty());
    if !cfg!(debug_assertions) {
        eprintln!(
            "workspace-background {}",
            json!({"sample":sample,"placements":count,"geist_prepare_us":geist_prepare.as_micros(),
            "fiote_consent_us":fiote_prepare.as_micros(),"karma_prepare_us":karma_prepare.as_micros(),"checkpoint_us":checkpoint.as_micros(),
            "lingua_external_bytes":external,"reopen_us":restore.as_micros()})
        );
    }
    drop(lanes);
    journal.close();
}

#[tokio::test]
async fn workspace_background_five_routes_share_durable_undo() {
    Box::pin(exercise_routes(1, 0)).await;
}

#[cfg(not(debug_assertions))]
#[tokio::test]
#[ignore = "Run with the optimized workspace acceptance measurements"]
async fn workspace_background_routes_with_live_subscriptions() {
    for count in [10, 100, 1000, 10_000] {
        for sample in 1..=3 {
            Box::pin(exercise_routes(count, sample)).await;
        }
    }
}
