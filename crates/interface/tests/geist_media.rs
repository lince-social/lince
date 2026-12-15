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
