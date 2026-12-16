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

    fn select_footprint(&mut self, name: &str, id: u64, [width, depth]: [f32; 2]) -> Instant {
        // The text button has the same accessible name as the footprint.
        // Resolve the point from the requested site coordinates instead.
        let (plan, fill) = {
            let w = self.stage.w();
            let mut plans = w.rows.part_keys.iter()
                .filter(|(_, key)| key.as_ref() == "geist-site-placement-preview");
            let plan = *plans.next().expect("Placement plan").0;
            assert!(plans.next().is_none());
            (plan, w.theme_of(1).colour(look::faded(look::ACCENT, 64)))
        };
        let [x, y, east, north] = self.stage.node_rect(plan).unwrap();
        // The offered region is 12 by 8 m. The seat is 5 m east and 3 m north
        // of the bottom left. Each edge snaps to a device pixel independently.
        let scale = north / 8.;
        assert!(scale > 0. && (east - scale * 12.).abs() <= 1.);
        let point = [x + 5. * scale, y + 5. * scale];
        let (item, target, _, _, _) = self.stage.hit(point).expect("Footprint hit");
        assert_eq!(item, 1);
        assert!(self.stage.visible(target.0));
        let w = self.stage.w();
        assert_eq!(w.rows.parent[target.0 as usize], plan);
        let semantics = &w.rows.semantics[&target.0];
        assert_eq!(semantics.role, Role::Button);
        assert_eq!(semantics.name.as_deref(), Some(name));
        let expected = [point[0] - width*scale/2., point[1] - depth*scale/2.,
            width*scale, depth*scale];
        let matches = |actual: [f32;4]| {
            actual.iter().zip(expected).all(|(a,b)| (a-b).abs() <= 1.)
        };
        assert!(matches(self.stage.node_rect(target.0).unwrap()));
        assert_ne!(fill >> 24, 0);
        let prims = self.stage.prims(item);
        let paints = |p: &lince_wire::Prim, [x,y]: [f32;2]| {
            p.kind_bits() == lince_wire::Kind::Rect as u32
                && self.stage.clip_shows(item, p.clip, point)
                && (x+p.a[0]..x+p.a[0]+p.a[2]).contains(&point[0])
                && (y+p.a[1]..y+p.a[1]+p.a[3]).contains(&point[1])
        };
        let index = prims.iter().rposition(|(p, o)| p.colour == fill && paints(p, *o)
            && matches([o[0]+p.a[0],o[1]+p.a[1],p.a[2],p.a[3]]))
            .expect("The highlighted footprint must be drawn in its visible clip");
        assert!(!prims[index+1..].iter().any(|(p, o)| p.colour >> 24 == 255 && paints(p, *o)));
        let shown = Instant::now();
        // Clear the previous selection so a missing click handler cannot pass.
        self.field("Part ID", "0");
        assert!(self.stage.click_at(point));
        self.stage.pump();
        let field = self.stage.find(Role::TextInput, "Part ID").unwrap();
        assert_eq!(self.stage.w().field_text(field), Some(id.to_string().as_str()));
        shown
    }
}

fn outcome(reply: &Value) -> &Value {
    &reply["state"]["receipts"].as_array().unwrap().last().unwrap()["outcome"]
}

fn site(op: Value) -> Request {
    Request::Site { branch: "orchard".into(), operation: op }
}

const SEAT: &str = "seat · 1.80 × 0.50 × 0.60 m";
const WARM_PRESSES: usize = 100;
const PROXY_LIMIT_NS: u64 = 100_000_000;

fn proxy_stats(cold_ns: u64, warm_ns: &[u64]) -> Value {
    assert_eq!(warm_ns.len(), WARM_PRESSES);
    let mut ranked = warm_ns.to_vec();
    ranked.sort_unstable();
    let rank = |pct: usize| ranked[(ranked.len() * pct).div_ceil(100) - 1];
    json!({
        "clock":"Preview placements press to painted, unclipped footprint with a verified hit target",
        "cold_ns":cold_ns, "warm_count":warm_ns.len(), "warm_ns":warm_ns,
        "percentiles":"warm nearest rank", "p50_ns":rank(50), "p95_ns":rank(95),
        "p99_ns":rank(99), "worst_ns":rank(100), "p95_limit_ns":PROXY_LIMIT_NS,
        "budget_pass":rank(95) <= PROXY_LIMIT_NS
    })
}

// This runs before either Fiote or the direct workflow generates a placement.
// Preparing an empty, authorized region does not submit the recipe. Between
// presses restore that exact base via private previews outside the stopwatch.
// The mounted owner is warm. Every press still validates and runs the worker.
fn proxy_series(panel: &mut Panel, opened: &Value, region: &Value) -> Value {
    let mut cold = None;
    let mut samples = Vec::with_capacity(WARM_PRESSES);
    for trial in 0..=WARM_PRESSES {
        assert!(panel.stage.find(Role::Button, SEAT).is_none());
        let start = Instant::now();
        let placed = panel.submit("Preview placements");
        let generated = &outcome(&placed)["Generated"];
        let id = generated["handles"]["seat"].as_u64().unwrap();
        let shown = panel.select_footprint(SEAT, id, [1.8, 0.6]);
        let ns = shown.duration_since(start).as_nanos() as u64;
        assert!(placed["parent"].is_null());
        assert!(placed["candidate"].is_string());
        assert_eq!(generated["guard"], outcome(region)["Generated"]["guard"]);
        assert!(generated["recipe"].is_array());
        let part = &placed["state"]["world"]["parts"][id.to_string()];
        assert_eq!(part["centre_m"], json!([35., 23., 1.25]));
        assert_eq!(part["extent_m"], json!([1.8, 0.6, 0.5]));
        if let Some((_, first)) = &cold {
            assert_eq!(&placed, first, "Placement changed on warm press {trial}");
            samples.push(ns);
        } else {
            cold = Some((ns, placed));
        }
        panel.field("Part ID", "1");
        assert_eq!(panel.submit("New project").as_ref(), opened);
        assert_eq!(panel.submit("Review region").as_ref(), region);
    }
    let (cold_ns, first) = cold.unwrap();
    let mut stats = proxy_stats(cold_ns, &samples);
    stats["candidate"] = first["candidate"].clone();
    stats["seed"] = outcome(region)["Generated"]["seed"].clone();
    stats["preparation"] = json!("Same reviewed private region, fresh worker submission each press");
    stats
}

// Exercise reuse and repair through the real panel in the untimed run.
// Keeping the first file open prevents inode recycling hiding a rewrite.
fn repeated_region(panel: &mut Panel, root: &Path, opened: &Value, region: &Value) {
    use std::{fs, os::unix::fs::MetadataExt};
    let owner = nucleus::json::sha256_hex(&None::<&str>).unwrap();
    let candidate = region["candidate"].as_str().unwrap();
    assert!(candidate.len() == 64 && candidate.bytes().all(|b| b.is_ascii_hexdigit()));
    let path = root.join("cell").join(owner).join("artifacts").join(candidate);
    let first = fs::File::open(&path).unwrap();
    let inode = first.metadata().unwrap().ino();
    let bytes = fs::read(&path).unwrap();
    let mut review = || {
        assert_eq!(panel.submit("New project").as_ref(), opened);
        assert_eq!(panel.submit("Review region").as_ref(), region);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    };
    review();
    assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
    fs::write(&path, b"interrupted").unwrap();
    review();
    assert_ne!(fs::metadata(&path).unwrap().ino(), inode);
    fs::remove_file(&path).unwrap();
    review();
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
    if !timed {
        repeated_region(&mut panel, scratch.path(), &opened, &region);
    }
    let series = timed.then(|| proxy_series(&mut panel, &opened, &region));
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
    let shown = panel.select_footprint(SEAT, id, [1.8, 0.6]);
    let proxy = start.map(|s| shown.duration_since(s));
    assert_eq!(outcome(&preview)["Generated"]["handles"]["seat"], id);
    let key = id.to_string();
    let first = &placed["state"]["world"]["parts"][&key];
    assert_eq!(first["centre_m"], json!([35.,23.,1.25]));
    assert_eq!(first, &preview["state"]["world"]["parts"][&key]);
    assert!(first["stock"].is_null());
    panel.click("Parts and placement");
    panel.click("Load part");
    panel.field("Part name", "Orchard seat");
    let manual = panel.submit("Revise part");
    assert_eq!(manual["state"]["world"]["parts"][&key]["name"], "Orchard seat");
    panel.click("Reuse placed recipe");
    panel.submit("Review region");
    panel.field("Proposed recipe", "place bench as seat size 2.1 0.5 0.8 at 5 3");
    let refined = panel.submit("Preview placements");
    let shown = panel.select_footprint("seat · 2.10 × 0.50 × 0.80 m · retained edits", id, [2.1, 0.8]);
    let geometry = start.map(|s| shown.duration_since(s));
    let new = &refined["state"]["world"]["parts"][&key];
    assert_eq!(new["name"], "Orchard seat");
    assert_eq!(new["extent_m"], json!([2.1,0.8,0.5]));
    assert_eq!(outcome(&refined)["Generated"]["handles"]["seat"], id);
    panel.click("Compare on this site");
    panel.click("Create position trial");
    let compared = panel.submit("Compare site");
    let simulation = start.map(|s| s.elapsed());
    let report = &outcome(&compared)["ComparedSite"]["report"];
    assert!(report["assumptions"].as_str().unwrap().contains("actuator"));
    let active = &report["comparisons"][0]["frames"];
    assert_eq!(active.as_array().unwrap().len(), 4);
    assert_eq!(active[0]["before"][0], 35.);
    assert_eq!(active[0]["after"][0], 35.25);
    assert_eq!(report["ordinary"]["frames"][0]["after"][0], 35.);
    assert_eq!(new, &compared["state"]["world"]["parts"][&key]);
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
        let series = series.unwrap();
        assert_eq!(series["candidate"], placed["candidate"]);
        let report = json!({"clock":"since independent workflow preview press",
            "scope":"headless mounted panel and private worker",
            "physical_display":false, "proxy":series,
            "first_clickable_proxy_us":p.as_micros() as u64,
            "refined_geometry_us":g.as_micros() as u64,
            "verified_position_trial_us":d.as_micros() as u64,"adopted_us":k.as_micros() as u64});
        eprintln!("GEIST_PLACEMENT {report}");
        let path = std::env::var_os("LINCE_GEIST_MEASUREMENT").unwrap();
        let out = std::fs::File::create_new(path).unwrap();
        serde_json::to_writer_pretty(out, &report).unwrap();
        assert_eq!(report["proxy"]["budget_pass"], true,
            "Warm placement p95 {} ns exceeded {PROXY_LIMIT_NS} ns", report["proxy"]["p95_ns"]);
    }
}

#[test]
fn placement_percentiles_exclude_the_cold_press_and_keep_sample_order() {
    let mut samples: Vec<_> = (1..=100).rev().map(|rank| PROXY_LIMIT_NS + rank - 95).collect();
    let stats = proxy_stats(2 * PROXY_LIMIT_NS, &samples);
    assert_eq!(stats["warm_ns"][0], PROXY_LIMIT_NS + 5);
    assert_eq!(stats["p50_ns"], PROXY_LIMIT_NS - 45);
    assert_eq!(stats["p95_ns"], PROXY_LIMIT_NS);
    assert_eq!(stats["p99_ns"], PROXY_LIMIT_NS + 4);
    assert_eq!(stats["worst_ns"], PROXY_LIMIT_NS + 5);
    assert_eq!(stats["budget_pass"], true);
    samples[5] += 1;
    assert_eq!(proxy_stats(0, &samples)["budget_pass"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the prebuilt worker"]
async fn mounted_placement_survives_refinement_simulation_and_private_adoption() {
    placements(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated host and the prebuilt worker"]
async fn isolated_placement_milestones() {
    assert_eq!(std::env::var("LINCE_GEIST_EXCLUSIVE").as_deref(), Ok("1"));
    assert!(std::env::var_os("LINCE_GEIST_MEASUREMENT").is_some());
    placements(true).await;
}
