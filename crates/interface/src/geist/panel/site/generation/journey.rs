//! The native panel, its private Cell, and the installed worker share this
//! trial. No network provider, camera, microphone or live document is used.
use super::*;
use lince_content::{harness::{StageDouble, headless_content}, rows::Role, vocab::Lod};
use std::{path::Path, time::{Duration, Instant}};

struct Panel {
    stage: StageDouble,
    editor: Editor,
}

impl Panel {
    fn mount(root: &Path, engine: Arc<engine::Engine>) -> Self {
        let backend = crate::scene_doc::network::Backend::default();
        backend.attach(tokio::runtime::Handle::current(), &cell::CellRuntime {
            speech: None, commands: Default::default(), engine: engine.clone(),
            store: engine.store.clone(), lanes: Default::default(), wire: Default::default(),
            information: None, fiote: None,
        });
        let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1700., 8192.]);
        crate::geist::install(stage.w());
        crate::driver::furnish_room::live::install(stage.w(), backend, root);
        let state = Rc::new(std::cell::Cell::new(None));
        let captured = state.clone();
        stage.w().add_item(1, "Site", Rc::new(move |w, _, root| {
            let page = look::column(w, root, 4.);
            captured.set(Some(crate::geist::panel::build(w, page, None)));
        }));
        stage.place(1, [0., 0.], [1650., 8100.], Lod::Live);
        stage.attach();
        stage.pump();
        let mut panel = Self { stage, editor: state.get().unwrap() };
        panel.click("Design alternatives");
        panel.field("Private branch", "orchard");
        panel
    }

    fn field(&mut self, name: &str, value: &str) {
        let row = self.stage.find(Role::TextInput, name).unwrap_or_else(|| panic!("Missing {name}"));
        self.stage.w().enter_field(row, value, true).unwrap();
        self.stage.pump();
        assert_eq!(self.stage.w().field_text(row), Some(value));
    }

    fn click(&mut self, name: &str) {
        self.stage.click(Role::Button, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        self.stage.pump();
    }

    fn submit(&mut self, name: &str) -> Arc<Value> {
        let generation = self.stage.w().peek(self.editor.generation).unwrap();
        self.click(name);
        let start = Instant::now();
        loop {
            self.stage.pump();
            let w = self.stage.w();
            let status = w.peek(self.editor.status).unwrap();
            assert_eq!(w.peek(self.editor.generation), Some(generation + 1), "{name}: {status}");
            let reply = w.peek(self.editor.reply).unwrap();
            if reply.is_object() { return reply; }
            assert_eq!(status.as_ref(), "Working…", "{name}: {status}");
            assert!(start.elapsed() < Duration::from_secs(120), "{name} timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn visible(&mut self, name: &str) {
        let node = self.stage.find(Role::Button, name).unwrap_or_else(|| panic!("Missing {name}"));
        let [x, y, width, height] = self.stage.node_rect(node).unwrap();
        assert!(x >= 0. && y >= 0. && width > 1. && height > 1.);
        assert!(x + width <= 1650. && y + height <= 8100.);
        self.click(name);
    }
}

fn outcome(reply: &Value) -> &Value {
    &reply["state"]["receipts"].as_array().unwrap().last().unwrap()["outcome"]
}

fn site(op: Value) -> Request {
    Request::Site { branch: "orchard".into(), operation: op }
}

async fn placements(timed: bool) {
    let worker = std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Select the prebuilt worker");
    let scratch = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    cell::geist::install_for_site_test(&engine, "garden".into(), scratch.path().join("cell"),
        worker.into()).unwrap();
    let mut panel = Panel::mount(scratch.path(), engine.clone());
    panel.click("New project or scene selection");
    let opened = panel.submit("New project");
    assert!(opened["parent"].is_null());
    panel.click("Preview a placement recipe");
    panel.field("Lower and upper corners in metres · east, north, elevation", "[[30,20,1],[42,28,5]]");
    let region = panel.submit("Review region");
    let offer = &outcome(&region)["Generated"];
    assert_eq!(offer["lower_m"], json!([30., 20., 1.]));
    assert!(offer["recipe"].is_null());
    // Fiote can use the same private selection. It cannot publish it.
    let proposal = project::Operation::Generate { request: Box::new(Generation {
        prompt: "Place a bench near the path".into(), seed: 23,
        bounds_m: [[30., 20., 1.], [42., 28., 5.]], assets: BTreeSet::from(["bench".into()]),
        previous_recipe: None, guard: Some(serde_json::from_value(offer["guard"].clone()).unwrap()),
        recipe: Some("place bench as seat size 1.8 0.5 0.6 at 5 3".into()),
    }) };
    let scene = serde_json::from_value(region["state"]["world"].clone()).unwrap();
    let input = project::Request::new(scene, vec![proposal]);
    let preview = engine::operation_origin::fiote("advisor", "garden",
        engine.geist(None, site(json!({"do":"preview","input":input})))).await.unwrap();
    let keep = site(json!({"do":"keep","candidate":preview["candidate"],"ticket":"not granted"}));
    assert!(engine::operation_origin::fiote("advisor", "garden", engine.geist(None, keep)).await.is_err());
    panel.field("Placement seed", "24");
    let before = panel.stage.w().peek(panel.editor.generation);
    panel.click("Preview placements");
    assert_eq!(panel.stage.w().peek(panel.editor.generation), before);
    assert!(panel.stage.w().peek(panel.editor.status).unwrap().contains("changed"));
    panel.field("Placement seed", "23");
    let start = timed.then(Instant::now);
    let placed = panel.submit("Preview placements");
    let id = outcome(&placed)["Generated"]["handles"]["seat"].as_u64().unwrap();
    assert_eq!(outcome(&preview)["Generated"]["handles"]["seat"], id);
    let key = id.to_string();
    let first = &placed["state"]["world"]["parts"][&key];
    assert_eq!(first["centre_m"], json!([35.,23.,1.25]));
    assert_eq!(first, &preview["state"]["world"]["parts"][&key]);
    assert!(first["stock"].is_null());
    panel.visible("seat · 1.80 × 0.50 × 0.60 m");
    let proxy = start.map(|s| s.elapsed());
    panel.click("Parts and placement");
    panel.click("Load part");
    panel.field("Part name", "Orchard seat");
    let manual = panel.submit("Revise part");
    assert_eq!(manual["state"]["world"]["parts"][&key]["name"], "Orchard seat");
    panel.click("Reuse placed recipe");
    panel.submit("Review region");
    panel.field("Proposed recipe", "place bench as seat size 2.1 0.5 0.8 at 5 3");
    let refined = panel.submit("Preview placements");
    let new = &refined["state"]["world"]["parts"][&key];
    assert_eq!(new["name"], "Orchard seat");
    assert_eq!(new["extent_m"], json!([2.1,0.8,0.5]));
    assert_eq!(outcome(&refined)["Generated"]["handles"]["seat"], id);
    panel.visible("seat · 2.10 × 0.50 × 0.80 m · retained edits");
    let geometry = start.map(|s| s.elapsed());
    panel.click("Compare on this site");
    panel.click("Create position trial");
    let compared = panel.submit("Compare site");
    let report = &outcome(&compared)["ComparedSite"]["report"];
    assert!(report["assumptions"].as_str().unwrap().contains("actuator"));
    let active = &report["comparisons"][0]["frames"];
    assert_eq!(active.as_array().unwrap().len(), 4);
    assert_eq!(active[0]["before"][0], 35.);
    assert_eq!(active[0]["after"][0], 35.25);
    assert_eq!(report["ordinary"]["frames"][0]["after"][0], 35.);
    assert_eq!(new, &compared["state"]["world"]["parts"][&key]);
    let simulation = start.map(|s| s.elapsed());
    let empty = engine.geist(None, site(json!({"do":"inspect"}))).await.unwrap();
    assert!(empty["head"].is_null());
    let adopted = panel.submit("Keep");
    let kept = start.map(|s| s.elapsed());
    assert_eq!(adopted["candidate"], compared["candidate"]);
    assert!(adopted["head"].is_array());
    panel.stage.w().remove_item(1);
    drop(panel);
    let mut fresh = Panel::mount(scratch.path(), engine);
    let reopened = fresh.submit("Open branch");
    assert_eq!(reopened["head"], adopted["head"]);
    assert_eq!(reopened["state"]["world"]["parts"][&key], *new);
    fresh.stage.w().remove_item(1);
    if let (Some(p), Some(g), Some(d), Some(k)) = (proxy, geometry, simulation, kept) {
        assert!(p < g && g < d && d < k);
        eprintln!("GEIST_PLACEMENT {}", json!({"clock":"since preview press",
            "scope":"headless mounted panel and private worker",
            "first_clickable_proxy_us":p.as_micros() as u64,
            "refined_geometry_us":g.as_micros() as u64,
            "verified_position_trial_us":d.as_micros() as u64,"adopted_us":k.as_micros() as u64}));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the prebuilt worker"]
async fn mounted_placement_survives_refinement_simulation_and_private_adoption() {
    placements(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated host and the prebuilt worker"]
async fn isolated_placement_milestones() {
    placements(true).await;
}
