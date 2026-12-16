//! One mounted bench. An editable Square, Karma and the audio adapter use
//! the same private action on the same selected occurrence. All readback
//! comes from committed Cell receipts produced by the native owner.
use super::*;
use crate::driver::{bench_castle, joint};
use engine::{Engine, actions::Action, geist::NativeEvent};
use lince_content::{rows::Role, vocab::Lod};
use lince_journal::model::ModelStore;
use lince_sands::{Kind, Sands, sand::SandDef};
use lince_scene::{
    doc::{Coordinate, Definition, Placement, Pose, relation},
    ids::{ObjectId, RevisionId, SlotId},
};

mod clock;
mod voice;

pub(super) mod identity {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/support/karma.rs"));
}

// trial::run_episode retains the first and last solved states and at most
// 120 regularly spaced samples. Playback also carries the initial pose.
fn samples(comparison:&Value, ticks:u64, step_ns:u64) -> &[Value] {
    let samples = comparison["samples"].as_array().unwrap();
    let stride = ticks.div_ceil(120);
    let expected = std::iter::once(0).chain((0..ticks)
        .filter(|i| i%stride==0 || i+1==ticks).map(|i| (i+1)*step_ns)).collect::<Vec<_>>();
    assert_eq!(samples.len(),expected.len());
    for (pair,at) in samples.iter().zip(expected) {
        assert_eq!(pair[0]["at_ns"],at);
        assert_eq!(pair[1]["at_ns"],at);
        assert_eq!(pair[1]["xyz_m"],json!([0.0,0.0,1.0]));
    }
    samples
}

fn jump(trace: &Value) -> String {
    let comparison = &trace["effects"][0]["outcome"]["comparison"];
    let report = &comparison["motion"]["motions"][0];
    assert_eq!(report["accepted"],1);
    assert_eq!(report["impulse_ns"], json!([0.0,0.0,12.0]));
    assert_eq!(report["launch_velocity_m_s"], json!([0.0,0.0,1.0]));
    assert_eq!(report["angular_impulse_nms"], json!([0.0,0.0,0.0]));
    let samples = samples(comparison,300,1_000_000);
    let mut top = 1.0f64;
    let mut landed = None;
    for pair in samples {
        let z = pair[0]["xyz_m"][2].as_f64().unwrap();
        assert!(z >= 1.);
        top = top.max(z);
        let at=pair[0]["at_ns"].as_u64().unwrap();
        if at > 1_000_000 && z == 1. { landed.get_or_insert(at); }
        if landed.is_some() { assert_eq!(z,1.); }
    }
    assert!((top-1.-0.05097).abs() <= 0.001);
    // The solver records every tick. The nearest retained sample may miss
    // the apex by half a 3 ms interval under 9.81 m/s² gravity.
    let peak=report["peak_z_m"].as_f64().unwrap();
    assert!(peak>=top && peak-top <= 0.5*9.81*0.0015f64.powi(2)+1e-6);
    let at = report["landed_at_ns"].as_u64().unwrap();
    assert!((at as f64 - 203_870_000.).abs() <= 2_000_000.);
    assert!((at..at+3_000_000).contains(&landed.unwrap()));
    nucleus::json::sha256_hex(&samples).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_occurrence_moves_from_square_frequency_and_authorized_audio() {
    let mut f = Box::pin(Fixture::new()).await;
    f.record("target").await;
    let path = f.motion(&f.chair,None);
    let impulse = f.motion(&f.chair,Some(12.));
    let flight = f.button(2);
    let lift = f.button(3);
    let flying = Box::pin(f.connect(&flight,&path)).await;
    let jumping = Box::pin(f.connect(&lift,&impulse)).await;

    let triangle = Box::pin(f.click("Fly",&flying,&path)).await;
    let route = clock::trajectory(&triangle);
    // The preview owns this occurrence until stopped, even for another client.
    assert!(f.owner(Intent::Check(impulse.clone())).await.is_err());
    f.discard(&triangle).await;
    let first = Box::pin(f.click("Jump",&jumping,&impulse)).await;
    let reference = jump(&first);
    let event = &first["event"];
    let mut duplicate = f.lease.emitter().capture(lift.clone(), event["source"].clone(),
        "activated",event["payload"].clone()).unwrap();
    duplicate.occurrence = event["occurrence"].as_str().unwrap().into();
    duplicate.at_ms = event["at_ms"].as_i64().unwrap();
    let replay = f.deliver(duplicate).await;
    assert_eq!(replay[0]["ticket"],first["ticket"]);
    let history = f.ok(json!({"do":"history","binding":jumping})).await;
    assert_eq!(history.as_array().unwrap().len(),1);
    f.discard(&first).await;
    let second = Box::pin(f.click("Jump",&jumping,&impulse)).await;
    assert_ne!(first["ticket"],second["ticket"]);
    assert_eq!(jump(&second),reference);
    f.discard(&second).await;
    Box::pin(voice::audio(&mut f,&impulse,&reference)).await;

    // Replay the unchanged policy on a second free occurrence, then ask
    // for the same operation on an incompatible revolute joint.
    for (action, expected) in [(&impulse,&reference),(&path,&route)] {
        let mut copy = action.clone();
        copy.args["selection"] = json!(f.stool);
        let draft = |call:&Call| json!({"name":"Moved selection","budget_ms":30000,
            "runtime":"rule","reads":{},"actions":[{"call":call}]});
        let binding = f.enable(draft(&copy)).await;
        f.ok(json!({"do":"invoke","binding":binding,"ticket":"retarget"})).await;
        let trace = f.replay(&binding,"retarget",&copy).await;
        let result = if action == &path {clock::trajectory(&trace)} else {jump(&trace)};
        assert_eq!(result,*expected);
        f.discard(&trace).await;
        copy.args["selection"] = json!("Arm");
        assert!(f.request(json!({"do":"preview","draft":draft(&copy)})).await.is_err());
    }
    let mut blocked = path.clone();
    blocked.args["settings"]["program"]["obstacles"] = json!([
        {"min_m":[0.4,-0.2,0.9],"max_m":[0.6,0.2,1.1]}
    ]);
    // A blocked segment cannot replace the candidate or persist a partial pose.
    let guard = f.owner(Intent::Check(blocked.clone())).await.unwrap();
    let result = f.owner(apply(&blocked,guard["guard"].clone())).await;
    assert!(result.unwrap_err().contains("Blocked path"));
    let source = f.owner(Intent::Read(lift.clone())).await.unwrap();
    let late = f.lease.emitter().capture(lift,source,"activated",json!({})).unwrap();
    // Removing both controls must leave the bench and the Frequency independent.
    Box::pin(clock::schedule(&mut f,&path,&route,late)).await;
}

struct Fixture {
    stage: StageDouble,
    engine: Arc<Engine>,
    lease: Lease,
    bench: String,
    chair: String,
    stool: String,
    _root: tempfile::TempDir,
}

pub(super) async fn pump<T>(stage: &mut StageDouble, future: impl Future<Output = T>) -> T {
    tokio::pin!(future);
    tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            tokio::select! {
                answer = &mut future => return answer,
                _ = tokio::time::sleep(Duration::from_millis(1)) => { stage.pump(); },
            }
        }
    }).await.expect("The mounted owner did not answer")
}

impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let engine = Arc::new(identity::engine().await);
        let local = ::store::cells::local(&engine.store.pool).await.unwrap().unwrap();
        cell::geist::install(&engine, local.uid, root.path().into()).unwrap();
        let pid = Pid::generate();
        let (mut doc, _) = relation::arm_mechanism();
        // Keep the original constrained parts for the incompatible target.
        let [chair, stool] = ["Chair", "Stool"].map(|name| {
            let revision = RevisionId::generate();
            let slot = SlotId::generate();
            doc.definitions.insert(revision, Definition {
                part: ObjectId::generate(), name: name.into(), kind: Default::default(),
                source: None, requires: vec![], local_only: false, slots: Default::default(),
            });
            let origin = Pose::at([0.,0.,1.].map(Coordinate::binary));
            doc.placements.insert(slot, Placement::new(revision, origin));
            format!("@{}", slot.pid().ulid())
        });
        let path = root.path().join("workspace-joint").join(pid.to_string());
        drop(ModelStore::create_dir(&path, doc).unwrap());

        let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [2090.,8192.]);
        install(stage.w());
        let backend = crate::scene_doc::network::Backend::default();
        backend.attach(tokio::runtime::Handle::current(), &cell::CellRuntime {
            speech:None, commands:Default::default(), engine:engine.clone(),
            store:engine.store.clone(), lanes:Default::default(), wire:Default::default(),
            information:None, fiote:None,
        });
        crate::driver::furnish_room::live::install(stage.w(), backend, root.path());
        let lease = attach(&engine, stage.w().poster(), false).unwrap();
        bench_castle::install(stage.w(), root.path());
        crate::areas::placed(stage.w(), 1, pid);
        assert!(joint::declare(stage.w(), 1, joint::KIND, joint::TITLE, &[], pid, 0));
        stage.place(1, [0.,0.], [1600.,7900.], Lod::Live);
        let sands = Sands::install(stage.w());
        for (item, name) in [(2,"Fly"),(3,"Jump")] {
            let def = SandDef {name:name.into(), event:"activate".into(), ..SandDef::square()};
            let builder = sands.declare(stage.w(), item, Kind::Sand(def));
            stage.w().add_item(item, "Square", builder);
            crate::areas::placed(stage.w(), item, Pid::generate());
            media::register_square(stage.w(), item);
            stage.place(item, [1690., if item == 2 {30.} else {190.}], [200.,100.], Lod::Live);
        }
        stage.attach();
        stage.pump();
        Self {stage, engine, lease, bench:pid.ulid(), chair, stool, _root:root}
    }

    fn motion(&self, selection: &str, impulse: Option<f64>) -> Call {
        let kind = if impulse.is_some() { 1 } else { 2 };
        let mut args = motion::program(kind, selection.into(), |field| {
            assert!(matches!(field, motion::Field::Impulse));
            impulse.unwrap().to_string()
        }).unwrap();
        // The physical trial puts a floor under the initial pose. Preserve
        // the occurrence, its exact ID and its 1 m world offset for the path.
        if impulse.is_some() {
            args["settings"]["program"]["floor_z_m"] = json!(1.0);
        }
        Call { subject:self.bench.clone(), ..desktop("bench/motion", args) }
    }

    async fn request(&mut self, request: Value) -> Result<Value, String> {
        let request: Request = serde_json::from_value(request).unwrap();
        pump(&mut self.stage, self.engine.geist(None, request)).await.map_err(|e| e.to_string())
    }

    async fn ok(&mut self, request: Value) -> Value {
        self.request(request).await.unwrap()
    }

    async fn enable(&mut self, mut draft: Value) -> Value {
        draft["budget_ms"] = json!(30000);
        let saved = self.ok(json!({"do":"install","draft":draft})).await;
        let binding = &saved["binding"];
        self.ok(json!({"do":"change","change":"enable","binding":binding})).await;
        binding.clone()
    }

    async fn record(&self, slug: &str) -> String {
        self.engine.act(Action::CreateRecord {
            slug:Some(slug.to_owned()), kind:nucleus::RecordKind::Plain,
            head:slug.into(), body:String::new(), quantity:0.,
        }, None).await.unwrap().created.unwrap()
    }

    async fn replay(&mut self, binding: &Value, ticket: &str, expected: &Call) -> Value {
        let reply = self.ok(json!({"do":"replay","binding":binding,"ticket":ticket})).await;
        assert_eq!(reply["matches"], true);
        assert_eq!(reply["external_calls"], 0);
        let trace = &reply["trace"];
        assert_eq!(trace["status"], "committed");
        assert_eq!(trace["decision"]["actions"][0][0], json!(expected));
        assert_eq!(trace["effects"].as_array().unwrap().len(), 1);
        assert_eq!(trace["effects"][0]["owner"], "desktop");
        let result = &trace["effects"][0]["outcome"];
        assert_eq!(result["comparison"]["playback"]["target"], expected.args["selection"]);
        assert_eq!(result["admissible"], true);
        trace.clone()
    }

    async fn owner(&mut self, intent: Intent) -> Result<Value,String> {
        let desktop = self.engine.behaviors.owner("desktop").unwrap();
        pump(&mut self.stage, desktop.handle(None, intent)).await
    }

    async fn discard(&mut self, trace: &Value) {
        let id = &trace["effects"][0]["outcome"]["candidate"];
        assert!(id.is_string());
        let call = Call {subject:self.bench.clone(), ..desktop("bench/release",json!({"candidate":id}))};
        let guard = self.owner(Intent::Check(call.clone())).await.unwrap();
        let result = self.owner(apply(&call, guard["guard"].clone())).await.unwrap();
        assert_eq!(result["outcome"]["released"], true);
        assert!(self.owner(Intent::Check(call)).await.is_err());
    }

    fn button(&mut self, item: ItemId) -> Call {
        Call {subject:subject(self.stage.w(),item).unwrap(),part:vec!["key/square.activate".into()],
            ..desktop("event",Value::Null)}
    }

    async fn connect(&mut self, source: &Call, motion: &Call) -> Value {
        let mut graph = json!(nucleus::geist::graph::Graph::direct());
        graph["retain"] = json!(true);
        graph["trigger"] = json!({"source":"button","event":"activated","max_age_ms":15000,"fields":{}});
        self.enable(json!({"name":"Start a movement","runtime":{"graph":graph},
            "reads":{"button":source},"actions":[{"call":motion}]})).await
    }

    async fn click(&mut self, label: &str, binding: &Value, motion: &Call) -> Value {
        let previous = events::latest(self.stage.w());
        self.stage.click(Role::Button,label).unwrap();
        let result = tokio::time::timeout(Duration::from_secs(25), async {
            loop {
                self.stage.pump();
                let observed = events::latest(self.stage.w());
                if observed != previous { break observed; }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }).await.expect("Square event was not delivered");
        assert_eq!(result.as_array().unwrap().len(),1);
        let receipt = &result[0];
        assert_eq!(receipt["status"], "committed", "{receipt}");
        assert_eq!(receipt["binding"], *binding);
        self.replay(binding, receipt["ticket"].as_str().unwrap(), motion).await
    }

    async fn deliver(&mut self, event: NativeEvent) -> Value {
        let emitter = self.lease.emitter();
        pump(&mut self.stage, emitter.deliver(&self.engine, event)).await.unwrap()
    }

    async fn link(&mut self, action: &Call, condition: &str, threshold: &str) -> Value {
        let binding = self.enable(json!({"name":"Move the selected part","runtime":"rule",
            "reads":{},"actions":[{"call":action}]})).await;
        let rule = self.ok(json!({"do":"rule","binding":binding,
            "condition":condition,"threshold":threshold,"target":"target",
            "operation":"decide","review":false,"ticket":nucleus::new_uid("request")})).await;
        assert_eq!(rule["allowed"],true);
        binding
    }

    async fn consequence(&mut self, binding: &Value, action: &Call) -> Value {
        let outcomes = pump(&mut self.stage, self.engine.run_due_effects()).await.unwrap();
        assert_eq!(outcomes.len(),1,"{outcomes:?}");
        assert!(outcomes[0].ok,"{}",outcomes[0].result);
        assert_eq!(outcomes[0].kind, "geist");
        let ticket = &outcomes[0].result;
        assert!(ticket.starts_with("karma:sha256:"));
        self.replay(binding, ticket, action).await
    }
}
