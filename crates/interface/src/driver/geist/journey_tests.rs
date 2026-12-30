use super::*;
use fiote::{
    config::{Request, Settings},
    provider::{Message, Provider, Reply, ToolDefinition},
};
use lince_content::{harness::{StageDouble,headless_content}, rows::Role, vocab::Lod};
use lince_laboratory::geist::{
    adoption::{Branch, Product as Artifact}, archive, digest, site, worker::{Evidence, Subject},
};
use nucleus::json::sha256_hex;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet, fs, path::Path, sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use transport::fiote::Service;

const SUGGESTION: &str = r#"{"study":"hillside","plots":{"bounds":"1 2 17 9","sun":"2.75"}}"#;
const BRIEF: &str = "Plan a hillside house between 1 m and 17 m east and 2 m and 9 m north. Keep at least 2.75 hours of garden sun.";

#[derive(Default)]
struct Advisor(AtomicUsize);

#[async_trait::async_trait]
impl Provider for Advisor {
    async fn complete(&self, _: &str, messages: &[Message], tools: &[ToolDefinition])
        -> Result<Reply, String>
    {
        if !tools.is_empty() || self.0.fetch_add(1,Ordering::Relaxed) != 0 {
            return Err("Unexpected tool grant or repeated inference".into());
        }
        let [Message::User(prompt)] = messages else { return Err("Unexpected history".into()) };
        assert!(prompt.contains(BRIEF) && prompt.contains("hillside") && prompt.contains("plots"));
        assert!(!prompt.contains("private operator note"));
        Ok(Reply {text:SUGGESTION.into(), ..Default::default()})
    }
}

async fn agent(engine: &Arc<engine::Engine>, root: &Path, provider: Arc<Advisor>)
    -> (Arc<cell::fiote::Host>, String)
{
    use engine::actions::Action;
    let dir = root.join("fiote");
    let host = cell::fiote::Host::open(engine.clone(),dir.clone()).await.unwrap()
        .with_provider(provider);
    let actor = engine.act(Action::CreateAgent {head:"Planner".into(), operated_by:None},None)
        .await.unwrap().created.unwrap();
    let thread = engine.act(Action::CreateThread {target:actor.clone(),head:"Survey".into()},None)
        .await.unwrap().created.unwrap();
    let catalog = fiote::adapters::Catalog::load(&dir).await.unwrap();
    let (entry,auth) = catalog.descriptors.iter().find_map(|d| {
        d.auth_methods.iter().find(|m|m.kind == fiote::adapters::AuthKind::None).map(|m|(d,m))
    }).unwrap();
    let settings = Settings {
        enabled:true, provider:entry.id.clone(), auth_method:auth.id.clone(),
        model:"test-model".into(), endpoint:"http://127.0.0.1:11434/".into(),
        directory:root.into(), ..Default::default()
    };
    host.handle(Request::Configure {
        record: actor.clone(),
        settings,
        api_key: None,
    })
    .await
    .unwrap();
    assert!(host.workspace_model(&thread).await.is_err());
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![fiote::config::Recipient {
            id: actor.clone(),
            mode: fiote::config::RecipientMode::Always,
        }],
    })
    .await
    .unwrap();
    assert_eq!(host.workspace_model(&thread).await.unwrap().agent, actor);
    (Arc::new(host),thread)
}

struct Editor(StageDouble);

impl Editor {
    fn open(root: &Path, backend: Option<crate::scene_doc::network::Backend>) -> Self {
        let (content,block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content,block,[1700.,8192.]);
        let w = stage.w();
        crate::geist::install(w);
        crate::driver::bench_castle::install(w,root);
        if let Some(backend) = backend {
            crate::driver::furnish_room::live::install(w,backend,root);
        }
        w.add_item(1,"Laboratory",Rc::new(|w,_,root| {
            let page = look::column(w,root,4.);
            let header = w.signal(Arc::from("Laboratory"));
            show(w,page,header);
        }));
        stage.place(1,[0.,0.],[1650.,8100.],Lod::Live);
        stage.attach();
        stage.pump();
        Self(stage)
    }

    fn field(&mut self, name: &str, value: &str) {
        let n = self.0.find(Role::TextInput,name).unwrap_or_else(|| panic!("Missing {name}"));
        self.0.w().enter_field(n,value,true).unwrap();
        self.0.pump();
        assert_eq!(self.0.w().field_text(n), Some(value));
    }

    fn press(&mut self, name: &str) -> Arc<str> {
        let (before, busy, _) = owner::capture_tests::state(self.0.w(),1);
        assert!(!busy);
        self.0.click(Role::Button,name).unwrap();
        let started = Instant::now();
        loop {
            self.0.pump();
            let (revision,busy,text) = owner::capture_tests::state(self.0.w(),1);
            assert!(started.elapsed() < Duration::from_secs(120),"{name} timed out: {text}");
            if revision == before+1 && !busy {
                assert!(!text.starts_with("Geist ·"),"{name}: {text}");
                return text;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn workspace_editor(root: &Path, pid: lince_scene::Pid, study: &str) -> Editor {
    use lince_scene::Value;
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [960., 1900.]);
    crate::driver::bench_castle::install(stage.w(), root);
    bench::declare(
        stage.w(),
        1,
        bench::ENTRY.name,
        pid,
        &[
            ("geist.study".into(), Value::Text(study.into())),
            ("geist.angle".into(), Value::Int(45)),
        ],
    );
    stage.place(1, [0., 0.], [906., 1800.], Lod::Live);
    stage.attach();
    stage.pump();
    Editor(stage)
}

#[test]
fn geist_workspace_opens_idle_and_keeps_edited_fields_when_changing_studies() {
    let scratch = tempfile::tempdir().unwrap();
    let mut editor = workspace_editor(scratch.path(), lince_scene::Pid::generate(), "pendulum");
    assert!(editor.0.find(Role::Button, "Try rule").is_some());
    assert!(editor.0.find(Role::Label, "Geist scene sample").is_some());
    editor.field("Starting angle (degrees)", "-60");
    for (tab, button) in [
        ("Chair", "Push chair"),
        ("Clock", "Run clock"),
        ("Tank", "Run tank"),
        ("Bell", "Plan bell"),
        ("Room", "Welcome visitor"),
        ("Pendulum", "Try rule"),
    ] {
        editor.0.click(Role::Button, tab).unwrap();
        editor.0.pump();
        assert!(editor.0.find(Role::Button, button).is_some(), "{tab}");
    }
    let field = editor
        .0
        .find(Role::TextInput, "Starting angle (degrees)")
        .unwrap();
    assert_eq!(editor.0.w().field_text(field), Some("-60"));
    assert_eq!(owner::capture_tests::state(editor.0.w(), 1).0, 0);
    assert!(!scratch.path().join("geist-studios").exists());
}

#[test]
#[ignore]
fn native_studio_geist_workspace_trains_compares_and_reopens_only_its_own_session() {
    std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Select the bounded Lince worker");
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let pid = lince_scene::Pid::generate();
    let mut editor = workspace_editor(root, pid, "pendulum");
    for (action, result) in [
        ("Try rule", "Controller comparison"),
        ("Record teacher", "Teacher ·"),
        ("Fit one epoch", "Training ·"),
        ("Save session", "Saved private session"),
        ("Test both", "Test at +45.0°"),
    ] {
        let report = editor.press(action);
        assert!(report.starts_with(result), "{report}");
    }
    editor.0.click(Role::Button, "Against free swing").unwrap();
    editor.0.pump();
    editor.field("Starting angle (degrees)", "-45");
    let compared = editor.press("Test both");
    assert!(compared.starts_with("Test at -45.0°"));
    assert!(editor.press("Swap models").starts_with("Rule selected"));
    let swapped = editor.press("Test both");
    assert_eq!(compared.lines().nth(1), swapped.lines().nth(1));
    assert!(swapped.contains("Rule selected"));
    assert!(
        editor
            .press("Swap models")
            .starts_with("Controller selected")
    );
    editor.press("Preview controller");
    assert!(
        editor
            .press("Keep controller")
            .starts_with("Kept controller")
    );
    drop(editor);
    let mut reopened = workspace_editor(root, pid, "pendulum");
    assert!(
        reopened
            .press("Reopen controller")
            .starts_with("Reopened controller")
    );
    assert!(
        reopened
            .press("Undo controller")
            .starts_with("Restored previous controllers")
    );
    assert!(
        reopened
            .press("Restore session")
            .starts_with("Restored session")
    );
    assert!(reopened.press("Next epoch").starts_with("Training ·"));
    let other = lince_scene::Pid::generate();
    let second = workspace_editor(root, other, "chair");
    assert!(second.0.find(Role::Button, "Push chair").is_some());
    assert!(
        root.join("geist-studios")
            .join(pid.ulid())
            .join("sessions")
            .is_dir()
    );
    assert!(!root.join("geist-studios").join(other.ulid()).exists());
    assert!(!root.join("geist").exists());
}

#[test]
#[ignore]
fn native_studio_geist_workspace_compares_conditions_and_plays_the_other_studies() {
    std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Select the bounded Lince worker");
    let scratch = tempfile::tempdir().unwrap();
    let mut editor = workspace_editor(scratch.path(), lince_scene::Pid::generate(), "chair");
    for (action, detail) in [
        ("Push chair", "Tile 20 N"),
        ("Timber · 20 N", "Timber 20 N"),
        ("Tile · 30 N", "Tile 30 N"),
        ("Next result", "Tile 30 N"),
        ("Timber · 30 N", "Timber 30 N"),
    ] {
        let text = editor.press(action);
        assert!(text.contains(detail), "{text}");
        assert!(
            editor
                .0
                .find(Role::Button, "Assistance withdrawn")
                .is_some()
        );
    }
    for (tab, command, comparison) in [
        ("Clock", "Run clock", "Calibrated clock"),
        ("Clock", "Compare gusts", "Passive reference"),
        ("Tank", "Run tank", "Withhold rain"),
        ("Room", "Welcome visitor", "Ordinary room"),
        ("Bell", "Plan bell", "Late start outcome"),
    ] {
        editor.0.click(Role::Button, tab).unwrap();
        editor.0.pump();
        let report = editor.press(command);
        assert!(
            editor.0.find(Role::Button, comparison).is_some(),
            "{command} · {report}"
        );
        if command == "Compare gusts" {
            assert!(editor.press("Reversed gust").contains("Reversed"));
            assert!(editor.press("Next result").contains("Reversed"));
            assert!(editor.press("Shifted gust").contains("Shifted"));
        }
        editor.0.click(Role::Button, comparison).unwrap();
        editor.0.pump();
        editor.0.click(Role::Button, "End").unwrap();
        editor.0.pump();
    }
}

fn saved(path: &Path) -> (u64, Value) {
    let branch = Branch::open(path).unwrap();
    let head = branch.head().unwrap().unwrap();
    let manifest = branch.manifest(head).unwrap();
    let capture = archive::reopen(&branch,head).unwrap();
    let choice: usize = serde_json::from_slice(&branch.product(head,Artifact::Selection).unwrap()).unwrap();
    let task = capture.input.subject.resolve(capture.input.draft.clone()).unwrap();
    let report = &capture.report;
    assert_eq!(report.ticket.task,task.id().unwrap());
    assert_eq!(manifest.source,task.offer().base);
    assert_eq!(manifest.actor,digest(b"geist/1/local-operator"));
    assert!(report.feasible && report.steps>0);
    let (Subject::Site(study),Evidence::Site(designs)) =
        (&capture.input.subject,&report.evidence) else { panic!("Expected a hillside plan") };
    assert_eq!(study.brief.min_hours,2.75);
    assert_eq!(study.sites,vec![[2,3],[11,3]]);
    assert!(designs.alternatives.len()>=2);
    assert_eq!(choice,capture.initial_selection());
    assert_eq!(designs.frontier.first(),Some(&choice));
    let plan = &designs.alternatives[choice];
    let tree = plan.members[0].tree;
    let source = study.trees.iter().find(|t|t.id==tree).unwrap();
    assert_eq!(manifest.reservations[&tree],source.revision);
    assert!(!source.primitives.is_empty() && plan.scenario.pinned_to(&study.capture));
    assert!(!plan.scenario.follows_capture(tree));
    assert_eq!(plan.scenario.calibration,study.calibration);
    assert!(plan.garden_hours>=study.brief.min_hours);
    assert_eq!(plan.reservations,manifest.reservations);
    assert_eq!(report.ticket.trial,1);
    let mut products = std::collections::BTreeMap::new();
    for part in [Artifact::Scene,Artifact::Ledger,Artifact::State,Artifact::Selection] {
        let bytes = branch.product(head,part).unwrap();
        assert_eq!(digest(&bytes),manifest.products[&part]);
        products.insert(format!("{part:?}"),manifest.products[&part]);
    }
    let continuation = json!({
        "study":digest(&serde_json::to_vec(study).unwrap()),
        "source":designs.source,"capture":study.capture.digest,
        "grant":study.grant,"calibration":study.calibration,"index":choice,
        "choice":digest(&serde_json::to_vec(&(designs.source,plan)).unwrap()),
        "ledger":digest(&serde_json::to_vec(&plan.ledger).unwrap())
    });
    (tree,json!({
        "task":task.id().unwrap(),"draft":sha256_hex(task.draft()).unwrap(),
        "offer":sha256_hex(task.offer()).unwrap(),"source":manifest.source,
        "owner":manifest.actor,"survey_grant":study.grant,"calibration":study.calibration,
        "methods":capture.input.draft.methods,"requested":capture.input.draft.products,
        "assumptions":plan.assumptions,"reservations":manifest.reservations,
        "trial":report.ticket.trial,"steps":report.steps,"index":choice,
        "alternatives":designs.alternatives.len(),"sun_hours":plan.garden_hours,
        "cost_minor":plan.cost_minor,"mask":sha256_hex(&source.primitives).unwrap(),
        "motion_and_geometry":sha256_hex(&report.evidence).unwrap(),"products":products,
        "continuation":continuation
    }))
}

async fn finish(mode: &str, root: &Path) -> Value {
    let data = root.join("geist");
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let operator = engine.act(engine::actions::Action::CreateRecord {
        kind:nucleus::RecordKind::Person, slug:None, head:mode.into(),
        body:"private operator note".into(), quantity:0.,
    },None).await.unwrap().created.unwrap();
    let provider = Arc::new(Advisor::default());
    let (host,thread) = if mode=="fiote" {
        let (host,thread) = agent(&engine,root,provider.clone()).await;
        (Some(host),thread)
    } else {(None,String::new())};
    let backend = crate::scene_doc::network::Backend::default();
    backend.attach(tokio::runtime::Handle::current(),&cell::CellRuntime {
        speech:None, commands:Default::default(), engine:engine.clone(),
        store:engine.store.clone(), lanes:Default::default(), wire:Default::default(),
        information:None, fiote:host.clone(),
    });
    let mut editor = Editor::open(root,Some(backend));
    let preview = match mode {
        "fiote" => {
            editor.field("Geist person UID",&operator);
            editor.field("Geist Fiote conversation UID",&thread);
            editor.field("Goal for Fiote",BRIEF);
            editor.press("Ask Fiote for a draft")
        }
        "direct" => {
            editor.field("Plot bounds in metres (west south east north)","1 2 17 9");
            editor.field("Minimum garden sun in hours","2.75");
            editor.press("Plan a hillside home")
        }
        "expert" => {
            let mut sample = site::Study::default();
            sample.brief.min_hours = 2.75;
            let subject = serde_json::to_string(&Subject::Site(Box::new(sample))).unwrap();
            editor.field("Subject JSON including optional model payload",&subject);
            editor.press("Load private subject")
        }
        _ => unreachable!(),
    };
    assert!(preview.starts_with("Draft ") && preview.contains("2.75 h garden sun"));
    assert_eq!(editor.press("Show scope"),preview);
    assert_eq!(Branch::open(&data).unwrap().head().unwrap(),None);
    let first = editor.press("Run experiment");
    let mut next = editor.press("Next result");
    assert_ne!(first,next);
    let mut visited = BTreeSet::from([first.clone()]);
    assert!(first.contains("Garden"));
    while next != first {
        assert!(next.contains("Garden") && visited.insert(next));
        next = editor.press("Next result");
    }
    let kept = editor.press("Keep result");
    assert!(kept.starts_with("Kept "));
    let head = Branch::open(&data).unwrap().head().unwrap().unwrap();
    let (tree,outcome) = saved(&data);
    assert_eq!(outcome["alternatives"],visited.len());
    editor.field("Inventory · stock, lot 4, tree 4, area house, step 3, costs or furniture",
        &format!("tree {tree}"));
    let survey = editor.press("Inspect inventory");
    assert!(survey.contains("calibration 1") && survey.contains("source mask replaced"),"{survey}");
    editor.0.w().remove_item(1);
    drop(editor);
    if let Some(host) = host { host.stop_all().await; }
    drop(engine);
    let mut offline = Editor::open(root,None);
    assert!(offline.press("Reopen result").starts_with("Reopened "));
    assert!(offline.press("Replay result").starts_with("Replayed offline"));
    assert_eq!(saved(&data).1,outcome);
    assert_eq!(Branch::open(&data).unwrap().head().unwrap(),Some(head));
    offline.0.w().remove_item(1);
    let calls = provider.0.load(Ordering::Relaxed);
    assert_eq!(calls,usize::from(mode=="fiote"));
    json!({"route":mode,"head":head,"synthetic_operator":sha256_hex(&operator).unwrap(),
        "provider_requests":calls,"evidence":outcome})
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[ignore = "requires the prebuilt bounded worker"]
async fn independent_hillside_users_keep_identical_products_through_fiote_and_both_editors() {
    std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Select the bounded Lince worker");
    let handoff = std::env::var_os("LINCE_GEIST_HILLSIDE_HANDOFF").map(|dir| {
        let path = Path::new(&dir);
        assert!(path.is_absolute());
        let meta = fs::symlink_metadata(path).unwrap();
        assert!(meta.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(meta.uid(),rustix::process::getuid().as_raw());
            assert_eq!(meta.mode() & 0o077,0,"Expected a private handoff directory");
        }
        assert!(fs::read_dir(path).unwrap().next().is_none(),"Expected an empty handoff directory");
        path.to_owned()
    });
    let mut users = BTreeSet::new();
    let mut traces = Vec::new();
    for path in ["fiote","direct","expert"] {
        let scratch;
        let root = if let Some(base) = &handoff {
            let root = base.join(path);
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder,0o700);
            builder.create(&root).unwrap();
            root
        } else {
            scratch = tempfile::tempdir().unwrap();
            scratch.path().to_owned()
        };
        let trace = Box::pin(finish(path,&root)).await;
        assert!(users.insert(trace["synthetic_operator"].as_str().unwrap().to_owned()));
        traces.push(trace);
    }
    assert_eq!(traces[0]["evidence"],traces[1]["evidence"]);
    assert_eq!(traces[0]["evidence"],traces[2]["evidence"]);
    println!("GEIST_HILLSIDE {}",json!(traces));
}

fn saved_study(label: &str) {
    use lince_laboratory::geist::wind::Mode;
    std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Select the bounded Lince worker");
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let data = root.join("geist");
    let mut editor = Editor::open(root, None);
    let scope = editor.press(label);
    assert!(scope.starts_with("Draft "), "{scope}");
    assert_eq!(editor.press("Show scope"), scope);
    let first = editor.press("Run experiment");
    if label == "Wind" {
        let mut viewed = std::collections::BTreeSet::new();
        for _ in 0..4 {
            let summary = editor.press("Next result");
            let mode = summary.lines().find_map(|line| line.strip_prefix("→ ")).unwrap();
            viewed.insert(mode.split_whitespace().next().unwrap().to_owned());
        }
        let expected = ["Passive", "Motion", "Design", "Open"].map(str::to_owned);
        assert_eq!(viewed, std::collections::BTreeSet::from(expected));
    }
    assert_eq!(Branch::open(&data).unwrap().head().unwrap(), None);
    assert!(editor.press("Keep result").starts_with("Kept "));
    editor.0.w().remove_item(1);
    drop(editor);

    let head = {
        let branch = Branch::open(&data).unwrap();
        let head = branch.head().unwrap().unwrap();
        let manifest = branch.manifest(head).unwrap();
        let capture = archive::reopen(&branch, head).unwrap();
        let report = &capture.report;
        let product = |kind| {
            let bytes = branch.product(head, kind).unwrap();
            assert_eq!(digest(&bytes), manifest.products[&kind]);
            bytes
        };
        assert!(report.feasible && report.steps > 0);
        assert_eq!(manifest.source, report.source);
        let selected: usize = serde_json::from_slice(&product(Artifact::Selection)).unwrap();
        assert_eq!(selected, capture.initial_selection());
        match (label, &capture.input.subject, &report.evidence) {
            ("Wind", Subject::Wind, Evidence::Wind(wind)) => {
                assert_eq!(wind.candidates.len(), 4);
                for mode in [Mode::Passive, Mode::Motion, Mode::Design, Mode::Open] {
                    let case = wind.candidates.iter().find(|c| c.mode == mode).unwrap();
                    assert_eq!(case.results.len(), 3);
                    let trace = &case.results[0].trace;
                    assert_eq!(trace.len(), 100);
                    assert!(trace.iter().enumerate().all(|(i, &(t, _, _, torque))|
                        t == (i as u64 + 1) * 100_000_000 && torque.abs() <= 0.5));
                    assert!(case.results.iter().all(|r|
                        r.angle_rad.is_finite() && r.rate_rad_s.is_finite() && r.work_j.is_finite()));
                    if !mode.controlled() {
                        assert!(case.results.iter().all(|r| r.interventions == 0));
                    }
                }
                let chosen = &wind.candidates[selected];
                assert!(wind.frontier.contains(&selected) && chosen.score.feasible());
                assert_eq!(product(Artifact::Scene), serde_json::to_vec(&chosen.design).unwrap());
                assert_eq!(product(Artifact::State), serde_json::to_vec(&chosen.results).unwrap());
                for kind in [Artifact::Policy, Artifact::Binding] {
                    assert_eq!(manifest.products.contains_key(&kind), chosen.mode.controlled());
                }
            }
            ("Working clock", Subject::Clock, Evidence::Clock(clock)) => {
                assert!(first.contains("Baseline") && first.contains("peak frame angle"));
                assert!(clock.working && clock.periods.len() >= 9);
                assert_eq!(clock.peaks.len(), 2 * clock.periods.len());
                assert!(clock.periods.iter().all(|p| (p / clock.period_s - 1.).abs() <= 0.01));
                assert!(clock.peaks.iter().all(|a|
                    (a.abs() - clock.amplitude_rad).abs() <= 0.05 * clock.amplitude_rad));
                assert!(clock.drift_s < 0.05 * clock.period_s);
                assert_eq!(product(Artifact::State), serde_json::to_vec(&report.evidence).unwrap());
            }
            ("Inspect design", Subject::Engineering, Evidence::Engineering(design)) => {
                assert!(first.contains("Board movement 1.000 mm"));
                assert!(first.contains("509.500 Ω") && first.contains("sweep gap"));
                assert_eq!(design.strip_ohm, 504.);
                assert!(design.operating_point.as_ref().unwrap().verified());
                assert_eq!(design.board.x_nm - design.board.original_x_nm, 1_000_000);
                assert_ne!(design.board.before_ohm, design.board.after_ohm);
                assert_eq!(design.bolts[0].length_mm, 45.);
                assert_eq!(design.bolts[1].length_mm, 40.);
                let mounts = design.mounts.as_ref().unwrap();
                assert_eq!(mounts.invalidated, ["cut", "joint", "load"]);
                assert_eq!(mounts.document.length_mm, 40.);
                assert_eq!(mounts.products[0].bolt, design.bolts[0]);
                assert_eq!(mounts.products[1].bolt, design.bolts[1]);
                assert_eq!(mounts.stock.remaining_mm, 11.);
                assert!((mounts.stock.supplied_kg - mounts.stock.shanks_kg
                    - mounts.stock.remaining_kg).abs() < 1e-12);
                assert!(design.fit.as_ref().unwrap().holds_under_assumptions);
                assert_eq!(product(Artifact::Scene), design.board.bytes);
                assert_eq!(product(Artifact::Layout), serde_json::to_vec(&design.layout).unwrap());
                assert_eq!(product(Artifact::State),
                    serde_json::to_vec(&(&design.bolts, &design.links, design.jaw_m)).unwrap());
            }
            _ => panic!("The Studio reopened a different subject for {label}"),
        }
        head
    };
    let mut offline = Editor::open(root, None);
    let reopened = offline.press("Reopen result");
    assert!(reopened.starts_with("Reopened ") && reopened.ends_with(first.as_ref()), "{reopened}");
    assert!(offline.press("Replay result").starts_with("Replayed offline"));
    assert!(offline.press("Keep result").ends_with("unchanged"));
    assert_eq!(Branch::open(&data).unwrap().head().unwrap(), Some(head));
    offline.0.w().remove_item(1);
}

#[test]
#[ignore = "requires the prebuilt bounded worker"]
fn native_studio_wind_compares_all_branches_and_reopens_the_selected_pair() {
    saved_study("Wind");
}

#[test]
#[ignore = "requires the prebuilt bounded worker"]
fn native_studio_clock_replays_the_kept_frame_and_bob_trace() {
    saved_study("Working clock");
}

#[test]
#[ignore = "requires the prebuilt bounded worker"]
fn native_studio_engineering_replays_board_die_and_single_fastener() {
    saved_study("Inspect design");
}
