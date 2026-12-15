//! Exercise the real Cell event dispatcher, exact Record update and saved
//! Karma consequence independently of any presentation or audio device.
#[path = "../../engine/tests/support/karma.rs"]
mod karma;

use engine::{Engine, actions::Action, geist::{Intent, Owner}};
use lince_interface::geist_media::{Activation, Adapter, Pipeline, PulseUtterance, Spec};
use nucleus::{DecimalValue, geist::{Call, Request, graph::Graph}, karma::rule_field::RuleFieldInput};
use serde_json::{Value, json};
use std::sync::Arc;

struct Headless;

fn source() -> Call {
    Call {
        owner: "desktop".into(), member: "event".into(), version: 1,
        subject: "square".into(), part: vec!["media".into()], args: Value::Null,
    }
}

fn guard() -> Value {
    json!({"incarnation":"generated","events":["pulse"]})
}

#[async_trait::async_trait]
impl Owner for Headless {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        assert!(actor.is_none());
        match intent {
            Intent::Read(call) if call == source() => Ok(guard()),
            Intent::Describe(_) | Intent::Discover(_) => Ok(json!({"member":"event"})),
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("This source permits no presentation effects".into()),
        }
    }
}

async fn request(engine: &Engine, value: Value) -> Value {
    let request: Request = serde_json::from_value(value).unwrap();
    engine.geist(None, request).await.unwrap()
}

async fn counter(engine: &Engine, slug: &str) -> String {
    engine.act(Action::CreateRecord {
        slug: Some(slug.into()), kind: nucleus::RecordKind::Plain,
        head: slug.into(), body: String::new(), quantity: 0.,
    }, None).await.unwrap().created.unwrap()
}

#[tokio::test]
async fn each_audio_edge_runs_one_saved_karma_rule_even_without_a_display() {
    for mode in [Adapter::Reference, Adapter::Percent] {
        let engine = Arc::new(karma::engine().await);
        let local = store::cells::local(&engine.store.pool).await.unwrap().unwrap();
        let directory = tempfile::tempdir().unwrap();
        cell::geist::install(&engine, local.uid, directory.path().into()).unwrap();
        let lease = engine.behaviors.attach("desktop".into(), Arc::new(Headless)).unwrap();
        let emitter = lease.emitter();
        let pulses = counter(&engine, "pulses").await;
        let hits = counter(&engine, "hits").await;
        let rule = engine.act(Action::SaveKarmaRule {
            rule: None, identity: None, expected_revision: None,
            fields: ["@pulses", "always", "@hits += 1"].map(|s| RuleFieldInput::Text { source: s.into() }),
            request_id: nucleus::new_uid("request"),
        }, None).await.unwrap().created.unwrap();
        let mut graph = json!(Graph::direct());
        graph["trigger"] = json!({
            "source":"sound", "event":"pulse", "max_age_ms":10_000,
            "fields":{
                "score":{"number":{"min":0,"max":1,"unit":"1"}},
                "index":{"unsigned":{"min":0,"max":599}},
                "sequence":{"text":{"bytes":20}},
                "end_ns":{"text":{"bytes":20}},
                "final":"boolean"
            }
        });
        let saved = request(&engine, json!({
            "do":"install",
            "draft":{
                "name":"Receive ordered pulse", "runtime":{"graph":graph}, "budget_ms":10_000,
                "reads":{"sound":source()},
                "actions":[{"call":{
                    "owner":"engine", "member":"add-quantity", "version":1,
                    "subject":pulses, "args":{"delta":1.0}
                }}]
            }
        })).await;
        let binding = &saved["binding"];
        request(&engine, json!({"do":"change","binding":binding,"change":"enable"})).await;
        assert!(emitter.listens(&engine, "square"));
        let activation = Activation { generation: 7, epoch: 11, calibration: 1, origin_ns: 0 };
        let mut stream = Pipeline::generated(Spec {
            processor: mode, size: [32, 16], hidden: true, ..Spec::default()
        }, activation).unwrap();
        let mut gate = PulseUtterance::new(activation.epoch).unwrap();
        let mut frames = vec![];
        for index in 0..600 {
            let now = stream.interval(index).unwrap().end_ns;
            let sample = stream.generate(index, || now).unwrap();
            if let Some(public) = gate.event(&sample, now, true) {
                let event = emitter.capture(source(), guard(), "pulse", public).unwrap();
                let receipt = emitter.deliver(&engine, event).await.unwrap();
                assert_eq!(receipt[0]["status"], "committed", "{receipt}");
                assert_eq!(receipt[0]["effects"], 1);
                frames.push(index);
                assert!(gate.event(&sample, now, true).is_none());
            }
        }
        assert_eq!(frames, [30, 150, 270, 390, 510]);
        assert_eq!(stream.stats().gaps, 0);
        for id in [&pulses, &hits] {
            assert_eq!(store::facts::level(&engine.store.pool, id).await.unwrap(),
                DecimalValue::from_integer(5));
        }
        let history = engine.act(Action::InspectKarmaRuleHistory { rule, limit: 10 }, None)
            .await.unwrap().data.unwrap();
        let entries = history["applications"].as_array().unwrap();
        assert_eq!(entries.len(), 5);
        assert!(entries.iter().all(|e| e["status"] == "applied"));
        request(&engine, json!({"do":"change","binding":binding,"change":"release"})).await;
        assert!(!emitter.listens(&engine, "square"));
    }
}

#[test]
fn generated_audio_drives_reusable_motion_with_clearance_and_history() {
    use lince_journal::model::ModelStore;
    use lince_laboratory::geist::control::{
        Feature, model::Model, scene::{Scene, Selection, motion}, trial::Simulation,
    };
    use lince_scene::{
        doc::{Definition, Document, Occurrence, Placement, Pose, relation},
        ids::{ObjectId, RevisionId, SlotId},
    };

    // Only the authorized final scores cross this boundary. The model sees
    // the same two requests for every policy, object and obstacle placement.
    let activation = Activation { generation: 7, epoch: 11, calibration: 1, origin_ns: 0 };
    let mut stream = Pipeline::generated(Spec {
        processor: Adapter::Reference, size: [32, 16], hidden: true, ..Spec::default()
    }, activation).unwrap();
    let mut gate = PulseUtterance::new(activation.epoch).unwrap();
    let mut requests = Vec::new();
    for index in 0..=150 {
        let now = stream.interval(index).unwrap().end_ns;
        let sample = stream.generate(index, || now).unwrap();
        if let Some(event) = gate.event(&sample, now, true) {
            assert_eq!(event["final"], true);
            assert!(gate.event(&sample, now, true).is_none());
            requests.push((
                event["sequence"].as_str().unwrap().parse::<u64>().unwrap(),
                now,
                event["score"].as_f64().unwrap(),
            ));
        }
    }
    assert_eq!(requests.len(), 2);
    let mut document = Document::new();
    let [chair, stool] = ["Chair", "Stool"].map(|name| {
        let revision = RevisionId::generate();
        let slot = SlotId::generate();
        document.definitions.insert(revision, Definition {
            part: ObjectId::generate(), name: name.into(), kind: Default::default(),
            source: None, requires: vec![], local_only: false, slots: Default::default(),
        });
        document.placements.insert(slot, Placement::new(revision, Pose::IDENTITY));
        slot
    });
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::create_dir(dir.path(), document).unwrap();
    let settings = |ceiling: f64| {
        let mut spec = motion::Settings::default();
        spec.body.mass_kg = 12.;
        spec.gravity_m_s2 = [0., 0., -9.81];
        spec.max_impulse_ns = 12.;
        spec.program.floor_z_m = Some(0.);
        spec.program.obstacles.push(motion::Bounds {
            min_m: [-1., -1., ceiling],
            max_m: [1., 1., ceiling + 0.1],
        });
        spec
    };
    // Inputs are score, height, signed vertical speed and free height.
    // Memory counts prior requests. Keep 3 mm clear of the obstacle.
    let style = |first: u8, later: u8| Model::rule(&format!(
        "m0=m0+1; if(x0>=0.9 && abs(x1)<0.0001 && abs(x2)<0.0001, \
         min(if(m0==1,{first},{later}),12*sqrt(2*9.81*max(0,x3-0.003))),0)"
    ), 4, 1).unwrap();
    let playful = style(12, 9);
    let cautious = style(6, 3);
    let run = |slot, style: &Model, ceiling: f64| {
        let scene = Scene::new(&store, &[Selection::control(Occurrence::top(slot))]).unwrap();
        let plant = scene.physical(settings(ceiling)).unwrap();
        let vertical = plant.axis_ports()[2];
        assert!(vertical.free_body);
        let p = plant.project(1_000_000, 3000).unwrap();
        let mut owner = Simulation::new(&p.problem, None).unwrap();
        let revision = owner.stamp().unwrap();
        let mut model = style.prepare().unwrap();
        let mut impulses = Vec::new();
        for &(id, ended, score) in &requests {
            while owner.now() < ended {
                owner.advance().unwrap();
            }
            let at_ns = owner.now();
            assert!(at_ns - ended < 1_000_000);
            let state = owner.state();
            let height = state[vertical.position];
            let mut output = [0.];
            model.infer(&[score, height, state[vertical.rate], ceiling - height], &mut output).unwrap();
            let [impulse] = output;
            if impulse == 0. {
                continue;
            }
            let cue = |up| motion::Cue {
                id, at_ns, selection: 0,
                operation: motion::Operation::AddMomentum {
                    impulse_ns: [0., 0., up], offset_m: [0.; 3], space: motion::Space::World,
                },
            };
            assert!(owner.submit_motion(at_ns, revision, cue(12.1)).is_err());
            owner.submit_motion(at_ns, revision, cue(impulse)).unwrap();
            assert!(owner.submit_motion(at_ns, revision, cue(impulse)).is_err());
            for _ in 0..210 {
                owner.advance().unwrap();
            }
            let receipt = owner.motion_report(0).unwrap();
            assert_eq!(receipt.last_id, id);
            assert_eq!(receipt.impulse_ns, [0., 0., impulse]);
            assert!((receipt.launch_velocity_m_s[2] - impulse / 12.).abs() < 1e-9);
            assert!(receipt.landed_at_ns.unwrap() > at_ns);
            assert!(receipt.peak_z_m < ceiling);
            assert_eq!(owner.state()[vertical.position], 0.);
            impulses.push(impulse);
        }
        assert_eq!(owner.motion_report(0).unwrap().accepted as usize, impulses.len());
        impulses
    };
    assert_eq!(run(chair, &playful, 0.12), [12., 9.]);
    assert_eq!(run(chair, &cautious, 0.12), [6., 3.]);
    assert_eq!(run(stool, &playful, 0.12), [12., 9.]);
    let lower = run(chair, &playful, 0.015);
    assert_eq!(lower.len(), 2);
    assert!(lower.iter().all(|v| *v > 0. && *v < 6.));
    assert!(run(chair, &playful, 0.002).is_empty());

    // A hinge cannot inherit a free body's impulse or floor contact.
    let (document, parts) = relation::arm_mechanism();
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::create_dir(dir.path(), document).unwrap();
    let arm = Scene::new(&store, &[Selection::control(Occurrence::top(parts.arm))]).unwrap();
    assert!(arm.physical(settings(0.12)).is_err());
}
