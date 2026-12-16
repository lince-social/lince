//! Supply a private folder and a single selected bracket to the native
//! owner. Each application must finish in the actual document worker.
//! Keep only a digest of the receipt and resulting inspector view.
use super::*;
use crate::scene_doc::private_inputs::Inputs;
use lince_content::vocab::Lod;
use lince_scene::{NewWorkspace, Scene, SceneOp};
use lince_workspace::scene::{self as ui, Command};
use std::path::Path;

mod collaboration;
mod geometry;
mod journals;

fn selected<'a>(view: &'a Value, field: &str, value: &str) -> &'a Value {
    view.as_array()
        .unwrap()
        .iter()
        .find(|v| v[field] == value)
        .unwrap_or_else(|| panic!("Missing {field} = {value} in {view}"))
}

fn argument(view: &Value) -> std::sync::Arc<str> {
    view.as_str().unwrap().into()
}

fn arm(wire: &str) -> String {
    wire.split('-')
        .map(|word| {
            let mut letters = word.chars();
            let lead = letters.next().unwrap().to_ascii_uppercase();
            format!("{lead}{}", letters.as_str())
        })
        .collect()
}

struct Mounted {
    stage: StageDouble,
    input: Rc<Inputs>,
    subject: String,
    item: String,
}

impl Mounted {
    fn read(&mut self) -> Value {
        let call = Call {
            subject: self.subject.clone(),
            ..desktop("document", Value::Null)
        };
        handle(self.stage.w(), Intent::Read(call), true).unwrap()
    }

    async fn request(&mut self, cases: &mut Cases, command: Command) -> Value {
        let wire = json!(command);
        let name = wire["op"].as_str().unwrap();
        let action = wire["args"]["op"].as_str();
        let label = format!("{name}/{}", action.unwrap_or("root"));
        let mut call = desktop(&format!("document/{name}"), wire["args"].clone());
        call.subject = self.subject.clone();
        call.part = vec![self.item.clone()];
        let before = self.read();
        let offer = handle(self.stage.w(), Intent::Check(call.clone()), true)
            .unwrap_or_else(|e| panic!("{name} review: {e}"));
        assert!(offer["guard"].is_string());
        assert!(handle(self.stage.w(), apply(&call, json!("superseded")), true).is_err());
        assert_eq!(self.read(), before);
        assert_eq!(self.input.take(), None);
        let approved = apply(&call, offer["guard"].clone());
        let reply = handle(self.stage.w(), approved.clone(), true)
            .unwrap_or_else(|e| panic!("{name} application: {e}"));
        assert_eq!(reply["outcome"]["queued"], true);
        assert!(
            handle(self.stage.w(), approved.clone(), true).is_err(),
            "queued a duplicate {name}"
        );
        let status = tokio::time::timeout(Duration::from_secs(90), async {
            loop {
                self.stage.pump();
                if let Some(result) = self.input.take() {
                    break result;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("document worker stalled on {name}"))
        .unwrap_or_else(|e| panic!("native document {label}: {e}"));
        let observed = self.read();
        assert_eq!(observed["status"], status);
        assert!(
            handle(self.stage.w(), approved, true).is_err(),
            "reused old revision after {name}"
        );
        assert_eq!(self.input.take(), None);
        let digest = nucleus::json::sha256_hex(&(&wire, &reply, &status, &observed)).unwrap();
        let refusal = "replacing the review or submitting it while busy or after completion refused the request";
        let receipt=cases.receipts.entry(("document".into(),name.into())).or_insert_with(||
            json!({"kind":"mounted journal worker","receipt":digest,"refusal":refusal,"operations":{}}));
        if let Some(action) = action {
            let operations = receipt["operations"].as_object_mut().unwrap();
            operations
                .entry(arm(action))
                .or_insert_with(|| json!({"digest":digest,"refusal":refusal}));
            if name == "delegation" && action == "ask" {
                let intent = wire["args"]["args"].as_str().expect("delegated intent");
                operations
                    .entry(arm(intent))
                    .or_insert_with(|| json!({"digest":digest,"refusal":refusal}));
            }
        }
        observed["view"].clone()
    }

    async fn exercise(&mut self, cases: &mut Cases, dir: &Path) {
        let mut wrong = desktop("document", Value::Null);
        wrong.subject = Pid::generate().ulid();
        assert!(handle(self.stage.w(), Intent::Read(wrong), true).is_err());
        let initial = self.read();
        assert_eq!(initial["workspace"], self.subject);
        assert_eq!(initial["view"]["showcase"], true);
        cases.save("desktop-reads","document",json!({"kind":"open workspace inspector",
            "receipt":nucleus::json::sha256_hex(&initial).unwrap(),"refusal":"another workspace identity"}));
        let new = self.request(cases, Command::New).await;
        assert_eq!(new["open"], true);
        let added = self
            .request(
                cases,
                Command::Add {
                    name: "Bracket".into(),
                },
            )
            .await;
        let slot = added["parts"][0]["placements"][0]["slot"].as_str().unwrap();
        let placed = self.request(cases, Command::Place).await;
        assert_eq!(
            placed["parts"][0]["placements"].as_array().unwrap().len(),
            2
        );
        self.request(cases, Command::Select { slot: slot.into() })
            .await;
        let moved = self
            .request(
                cases,
                Command::Apply {
                    metres: ["1.5".into(), "-2".into(), "0".into()],
                    record: String::new(),
                },
            )
            .await;
        assert_eq!(moved["selected"]["metres"], json!(["1.5", "-2", "0"]));
        let restored = self.request(cases, Command::Undo).await;
        assert_eq!(restored["can_redo"], true);
        let redone = self.request(cases, Command::Redo).await;
        assert_eq!(redone["selected"], moved["selected"]);
        let first = dir.join("first.workspace");
        self.input.offer(first.clone());
        assert_eq!(self.request(cases, Command::Save).await["dirty"], false);
        self.input.offer(dir.join("copy.workspace"));
        self.request(cases, Command::SaveCopy).await;
        self.input.offer(first);
        let open = self.request(cases, Command::Open).await;
        assert_eq!(open["directory"], "first.workspace");
        assert_eq!(open["parts"][0]["placements"].as_array().unwrap().len(), 2);
        // Keep every independent sub-editor's diagnostics even when one fails.
        let mut failures = Vec::new();
        macro_rules! part {
            ($name:ident $(,$arg:expr)*) => {{
                let task=async {
                    let mut part=Cases::default();
                    Box::pin(self.$name(&mut part $(,$arg)*)).await;
                    part
                };
                match run_group(stringify!($name),task).await {
                    Ok(part)=>for ((family,member),receipt) in part.receipts{
                        cases.save(&family,&member,receipt);
                    },
                    Err(why)=>failures.push(format!("{}: {}",stringify!($name),why))
                }
            }};
        }
        part!(accepted);
        self.request(cases, Command::Link).await;
        self.request(cases, Command::Example).await;
        part!(library, dir);
        part!(one_store, dir);
        part!(assembly);
        part!(authorized);
        part!(mount);
        part!(named_selection);
        part!(behavior);
        part!(second_writer);
        part!(delegation);
        part!(views);
        part!(fiote_context);
        part!(frames);
        part!(presentations);
        part!(invite);
        part!(presence);
        assert!(
            failures.is_empty(),
            "Document failures: {}",
            failures.join(", ")
        );
    }
}

pub(super) async fn exercise(cases: &mut Cases) {
    let dir = tempfile::tempdir().unwrap();
    let ws = Pid::generate();
    let mut scene = Scene::new();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: lince_scene::Workspace::new(ws, crate::driver::showoff::NAME, 0),
            settings: vec![],
        })))
        .unwrap();
    let (send, _content, _dynamics) = lince_wire::channels().unwrap();
    let (runner, _grants, adder) =
        lince_stage::harness::spawn_null_with(Default::default(), send, move |s| {
            let canvas = s.add_workspace();
            let view = s.add_view(0, canvas);
            s.set_camera(view, [0., 0.], 1.);
            s.set_workspace_pid(canvas, ws);
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, None).unwrap();
            ext.spaces_mut()
                .placed(ws, canvas, lince_scene::Cameras::default());
            ext.spaces_mut().set_order(s, &[ws]);
            (adder, ext)
        })
        .unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let w = stage.w();
    install_store(w, dir.path());
    let feed = crate::workspace::Feed::from_scene(
        &scene,
        ws,
        crate::commands::table(),
        dir.path().join("keys.lingua"),
    );
    let components = w.ext::<Placing>().unwrap().workspace.clone();
    let _rest = crate::workspace::install(w, &components, feed, adder);
    crate::scene_doc::install(w, Default::default(), None, dir.path());
    let input = Inputs::mount(w);
    w.add_item(1, "Document inspector", Rc::new(|_, _, _| {}));
    stage.place(1, [0., 0.], [400., 360.], Lod::Live);
    stage.attach();
    let item = subject(stage.w(), 1).unwrap();
    let mut mounted = Mounted {
        stage,
        input,
        item,
        subject: ws.ulid(),
    };
    mounted.exercise(cases, dir.path()).await;
    runner.stop().unwrap();
}
