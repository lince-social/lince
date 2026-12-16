//! The position comes from a kept joint edit. A committed Record wakes the
//! evaluator but cannot supply, invent or replace that physical reading.
use super::super::chair_tests::{identity, pump};
use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

impl Bench {
    async fn request(&mut self, value: Value) -> Result<Value, String> {
        let request: Request = serde_json::from_value(value).unwrap();
        pump(&mut self.stage, self.engine.geist(None, request))
            .await
            .map_err(|e| e.to_string())
    }

    async fn enable(&mut self, mut draft: Value) -> Value {
        draft["budget_ms"] = json!(30_000);
        let saved = self
            .request(json!({"do":"install","draft":draft}))
            .await
            .unwrap();
        let binding = &saved["binding"];
        self.request(json!({"do":"change","change":"enable","binding":binding}))
            .await
            .unwrap();
        binding.clone()
    }

    async fn record(&self, slug: &str) -> String {
        self.engine
            .act(
                engine::actions::Action::CreateRecord {
                    slug: Some(slug.into()),
                    kind: nucleus::RecordKind::Plain,
                    head: slug.into(),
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

    async fn commit_position(&mut self, metres: f64, drive: &Value) {
        let offer = self.read("bench", json!({"selection":"Carriage"})).await;
        let ports = offer["scene"]["schema"]["outputs"].as_array().unwrap();
        let positions: Vec<_> = ports
            .iter()
            .enumerate()
            .filter_map(|(index, p)| (p["unit"] == "m").then_some(index))
            .collect();
        assert_eq!(positions.len(), 1);
        let edit = self
            .publish(
                "bench/preview",
                json!({
                    "selection":offer["selection"][0]["target"], "pin":offer["pin"],
                    "edits":[{"port":positions[0],"value":metres}]
                }),
            )
            .await;
        let keep = self
            .publish("bench/keep", json!({"candidate":edit["candidate"]}))
            .await;
        assert!(keep["receipt"].is_number());
        let reading = self.position().await;
        assert_eq!(reading["drive"]["id"], *drive);
        assert!((reading["position_m"].as_f64().unwrap() - metres).abs() < 1e-8);
    }

    async fn replay(&mut self, binding: &Value, ticket: &str) -> Value {
        let entry = self
            .request(json!({"do":"replay","binding":binding,"ticket":ticket}))
            .await
            .unwrap();
        assert_eq!(entry["matches"], true);
        assert_eq!(entry["external_calls"], 0);
        entry["trace"].clone()
    }
}

/// The two 0.81 m edits start from 0.79 and 0.29 m. The journal's constraint
/// solver starts at the previous pose, so its absolute origin may differ by
/// the native relation tolerance. Check each world position against the
/// independent horizontal rail and compare the actual travel exactly.
fn from_solved_origin(mut motion: Value) -> Value {
    let samples = motion["samples"].as_array_mut().unwrap();
    let start = samples[0].clone();
    for pair in samples {
        for track in [0usize, 1] {
            let joint = pair[track]["joint"].as_f64().unwrap();
            let expected = [joint, 0., relation::SHOULDER_HEIGHT];
            for (axis, reference) in expected.into_iter().enumerate() {
                let at = pair[track]["xyz_m"][axis].as_f64().unwrap();
                assert!((at - reference).abs() <= relation::TOLERANCE);
                let displacement = at - start[track]["xyz_m"][axis].as_f64().unwrap();
                pair[track]["xyz_m"][axis] = json!(displacement);
            }
        }
    }
    motion
}

async fn compare_motion(b: &mut Bench, outcome: &Value, drive: &Value, start_m: f64) -> Value {
    let tracking = &outcome["tracking"];
    assert_eq!(tracking["drive"], *drive);
    assert_eq!(tracking["requested_m"], 0.2);
    assert!(tracking["error_m"].as_f64().unwrap().abs() < 0.005);
    let samples = &outcome["comparison"]["samples"];
    assert_eq!(samples[0][0]["at_ns"], 0);
    for track in [0usize, 1] {
        assert!((samples[0][track]["joint"].as_f64().unwrap() - start_m).abs() < 1e-8);
    }
    let last = samples.as_array().unwrap().last().unwrap();
    assert_eq!(last[0]["at_ns"], 2_000_000_000u64);
    assert_eq!(last[0]["joint"], tracking["position_m"]);
    assert!((last[1]["joint"].as_f64().unwrap() - start_m).abs() < 1e-8);
    b.discard(&outcome["candidate"]).await;
    let live = b.position().await;
    assert!((live["position_m"].as_f64().unwrap() - start_m).abs() < 1e-8);
    json!({"tracking":tracking,"samples":samples})
}

async fn provider(
    b: &mut Bench,
    root: &std::path::Path,
    action: &Call,
    drive: &Value,
    start_m: f64,
) -> Value {
    let socket = root.join("rail");
    let server = tokio::net::UnixListener::bind(&socket).unwrap();
    b.request(json!({"do":"provider","name":"rail","socket":socket}))
        .await
        .unwrap();
    let range = json!({"number":{"unit":"m","min":0.,"max":1.}});
    let read = b.call(
        "bench/position",
        json!({"selection":action.args["selection"],"axis":0}),
    );
    let binding = b.enable(json!({
        "name":"Position feedback","reads":{"rail":read},
        "runtime":{"structured":{"provider":"rail","inputs":{"position":{"read":"/reads/rail/position_m"}},
            "outputs":{"target":range}}},
        "actions":[{"call":action,"slots":{"/position_m":{
            "domain":range,"value":{"read":"/model/target"}
        }}}]
    })).await;
    let ticket = "provider-crossing";
    let invoke = json!({"do":"invoke","ticket":ticket,"binding":binding});
    let respond = async {
        let (mut stream, _) = server.accept().await.unwrap();
        let size = stream.read_u32().await.unwrap() as usize;
        assert!(size < 4096);
        let mut bytes = vec![0; size];
        stream.read_exact(&mut bytes).await.unwrap();
        let packet: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(packet["inputs"].as_object().unwrap().len(), 1);
        let measured = packet["inputs"]["position"].as_f64().unwrap();
        assert!((measured - start_m).abs() < 1e-8);
        let return_m = if measured >= 0.80 { 0.2 } else { measured };
        let bytes = serde_json::to_vec(&json!({
            "nonce":packet["nonce"],"version":1,"outputs":{"target":return_m}
        }))
        .unwrap();
        stream.write_u32(bytes.len() as u32).await.unwrap();
        stream.write_all(&bytes).await.unwrap();
    };
    let (reply, response) = tokio::join!(
        b.request(invoke.clone()),
        tokio::time::timeout(Duration::from_secs(15), respond)
    );
    let committed = reply.unwrap();
    response.unwrap();
    assert_eq!(committed["status"], "committed");
    drop(server);
    let retried = b.request(invoke).await.unwrap();
    assert_eq!(retried["effects"], committed["effects"]);
    let trace = b.replay(&binding, ticket).await;
    assert_eq!(trace["decision"]["actions"][0][0], json!(action));
    assert_eq!(trace["effects"].as_array().unwrap().len(), 1);
    compare_motion(b, &trace["effects"][0]["outcome"], drive, start_m).await
}

async fn crossings(b: &mut Bench, root: &std::path::Path) {
    let trigger = b.record("sample").await;
    b.record("target").await;
    attach_drive(b);
    let rail = b.position().await;
    let drive = &rail["drive"]["id"];
    assert!(drive.is_string());
    let offer = b.read("bench", json!({"selection":"Carriage"})).await;
    let selection = offer["selection"][0]["target"].as_str().unwrap();
    let graph = nucleus::geist::graph::carriage(
        b.subject.clone(),
        selection.into(),
        0,
        0.2,
        2_000_000_000,
        0.80,
        0.30,
    )
    .unwrap();
    let draft = json!(graph);
    let action: Call = serde_json::from_value(draft["actions"][0]["call"].clone()).unwrap();
    let binding = b.enable(draft).await;
    let rule = b.request(json!({
        "do":"rule","binding":binding,"condition":"@sample","threshold":"always","target":"target",
        "operation":"decide","review":false,"ticket":nucleus::new_uid("request")
    })).await.unwrap();
    assert_eq!(rule["allowed"], true);
    let mut hits = Vec::new();
    for (index, x) in [0.79, 0.81, 0.82, 0.29, 0.81].into_iter().enumerate() {
        Box::pin(b.commit_position(x, drive)).await;
        b.engine.append_user(&trigger, 1.).await.unwrap();
        let outcomes = pump(&mut b.stage, b.engine.run_due_effects())
            .await
            .unwrap();
        assert_eq!(outcomes.len(), 1, "sample {index}: {outcomes:?}");
        assert!(outcomes[0].ok, "{}", outcomes[0].result);
        let ticket = &outcomes[0].result;
        assert!(ticket.starts_with("karma:sha256:"));
        let trace = b.replay(&binding, ticket).await;
        let expected = matches!(index, 1 | 4);
        assert_eq!(trace["decision"]["result"], expected, "sample {index}");
        assert_eq!(
            trace["effects"].as_array().unwrap().len(),
            usize::from(expected)
        );
        if expected {
            assert_eq!(trace["status"], "committed");
            assert_eq!(trace["decision"]["actions"][0][0], json!(action));
            let outcome = &trace["effects"][0]["outcome"];
            let motion = Box::pin(compare_motion(b, outcome, drive, x)).await;
            // Replaying the committed occurrence cannot reinstate a released candidate.
            assert_eq!(trace, b.replay(&binding, ticket).await);
            assert!(b.position().await["guard"]["candidate"].is_null());
            assert!(
                pump(&mut b.stage, b.engine.run_due_effects())
                    .await
                    .unwrap()
                    .is_empty()
            );
            hits.push((ticket.clone(), motion));
        } else {
            assert_eq!(trace["status"], "passed");
        }
    }
    assert_eq!(hits.len(), 2);
    assert_ne!(hits[0].0, hits[1].0);
    assert_eq!(
        from_solved_origin(hits[0].1.clone()),
        from_solved_origin(hits[1].1.clone())
    );
    let direct = b.publish("bench/target", action.args.clone()).await;
    let physical = Box::pin(compare_motion(b, &direct, drive, 0.81)).await;
    // All three requests here start on exactly the same kept pose.
    assert_eq!(physical, hits[1].1);
    let inferred = Box::pin(provider(b, root, &action, drive, 0.81)).await;
    assert_eq!(physical, inferred);
    let review = b.send(Intent::Check(action.clone())).await.unwrap();
    b.stage.click(Role::Button, "Remove rail drive").unwrap();
    b.stage.pump();
    assert!(b.position().await["drive"].is_null());
    assert!(
        b.send(apply(&action, review["guard"].clone()))
            .await
            .is_err()
    );
    assert!(b.send(Intent::Check(action.clone())).await.is_err());
    assert!((b.position().await["position_m"].as_f64().unwrap() - 0.81).abs() < 1e-8);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mounted_carriage_crossings_share_one_drive_across_direct_rule_and_provider() {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(identity::engine().await);
    let local = ::store::cells::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap();
    cell::geist::install(&engine, local.uid, root.path().to_owned()).unwrap();
    let (mut b, _lease, _, _) = Box::pin(mount(root.path(), engine)).await;
    Box::pin(crossings(&mut b, root.path())).await;
}
