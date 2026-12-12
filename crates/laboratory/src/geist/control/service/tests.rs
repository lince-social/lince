use super::*;
use crate::geist::control::{Channel, store::Snapshot, train::Loss};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::thread::{self, JoinHandle};
use tempfile::{TempDir, tempdir};

fn service(
    calls: usize,
    handler: impl Fn(Value) -> Value + Send + 'static,
) -> (TempDir, Endpoint, JoinHandle<()>) {
    let dir = tempdir().unwrap();
    let path = dir.path().join("policy.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let endpoint = Endpoint::new(path, 3000).unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        for _ in 0..calls {
            let mut header = [0; 4];
            stream.read_exact(&mut header).unwrap();
            let mut bytes = vec![0; u32::from_be_bytes(header) as usize];
            stream.read_exact(&mut bytes).unwrap();
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            let reply = handler(frame);
            let bytes = serde_json::to_vec(&reply).unwrap();
            stream
                .write_all(&(bytes.len() as u32).to_be_bytes())
                .unwrap();
            stream.write_all(&bytes).unwrap();
        }
    });
    (dir, endpoint, handle)
}

fn snapshot() -> Snapshot {
    Snapshot {
        schema: Schema {
            identity: "private scene".into(),
            revision: 1,
            inputs: vec![Channel::real("error", "m", -10., 10.)],
            outputs: vec![Channel::real("correction", "m", -10., 10.)],
        },
        values: vec![Some(1.)],
    }
}

fn session(feature: &Snapshot) -> Session {
    let schema = feature.schema.clone();
    let binding = Binding::direct(&schema, 100);
    Session::new(schema, binding, feature, Mode::Shadow).unwrap()
}

#[test]
fn decisions_persist_on_one_connection_and_obey_host_tickets() {
    let (_dir, endpoint, handle) = service(2, |frame| {
        assert_eq!(frame["version"], 1);
        assert!(!frame.to_string().contains("private scene"));
        let r = &frame["message"]["Decide"];
        assert_eq!(r["input"], json!([1.0]));
        json!({"version":1, "nonce":frame["nonce"], "message":{"Decision":{
            "ticket":r["ticket"],"action":{"Values":[-0.5]}
        }}})
    });
    let mut feature = snapshot();
    let mut control = session(&feature);
    let req = control.request(&mut feature, 0).unwrap().unwrap();
    let first = endpoint.decide(&req, || false).unwrap();
    assert_eq!(
        control.reply(&mut feature, 10, first.clone()).unwrap(),
        Decision::Proposed
    );
    assert_eq!(
        control.commands(),
        &[Command {
            port: 0,
            value: -0.5
        }]
    );
    let req = control.request(&mut feature, 100).unwrap().unwrap();
    assert!(control.reply(&mut feature, 100, first).is_err());
    let second = endpoint.decide(&req, || false).unwrap();
    assert!(control.reply(&mut feature, 200, second).is_err());
    control.release(&mut feature).unwrap();
    assert!(control.request(&mut feature, 300).is_err());
    handle.join().unwrap();
}

#[test]
fn failure_cancellation_and_expiry_discard_untrusted_replies() {
    let mut feature = snapshot();
    let mut control = session(&feature);
    let req = control.request(&mut feature, 0).unwrap().unwrap();
    let (_dir, endpoint, handle) = service(1, |frame| {
        json!({"version":1, "nonce":frame["nonce"], "message":{"Decision":{
            "ticket":frame["message"]["Decide"]["ticket"],"action":"Pass", "load_path":"x"
        }}})
    });
    assert!(endpoint.decide(&req, || true).is_err());
    assert!(endpoint.decide(&req, || false).is_err());
    assert_eq!(
        control.cancel(&mut feature, 5, req.ticket).unwrap(),
        Decision::Pass
    );
    assert!(control.cancel(&mut feature, 6, req.ticket).is_err());
    handle.join().unwrap();
    let (mut reader, _silent_peer) = UnixStream::pair().unwrap();
    let timer = Deadline::new(Duration::from_millis(5), &|| false).unwrap();
    assert!(matches!(
        transport::exchange(&mut reader, Outgoing::Decide(&req), &timer),
        Err(e) if e.contains("deadline")
    ));
}

#[test]
fn predictions_never_transmit_labels() {
    let (_dir, endpoint, handle) = service(1, |frame| {
        let rows = &frame["message"]["Predict"]["rows"];
        assert_eq!(rows, &json!([{"episode":13,"input":[1.0]}]));
        json!({"version":1, "nonce":frame["nonce"], "message":{"Predictions":[[2,3]]}})
    });
    let rows = vec![Example {
        episode: 13,
        input: vec![1.],
        target: vec![42.],
    }];
    let labeled = endpoint.predict(&rows, 2, || false).unwrap();
    assert_eq!(labeled[0].target, [2., 3.]);
    assert_eq!(labeled[0].episode, 13);
    handle.join().unwrap();
}

#[test]
fn fit_withholds_other_partitions_and_preserves_training_masks() {
    let (_dir, endpoint, handle) = service(1, |frame| {
        let job = &frame["message"]["Fit"];
        assert_eq!(job["rows"].as_array().unwrap().len(), 1);
        assert_eq!(job["rows"][0]["episode"], 9);
        assert_eq!(job["config"]["masks"], json!([[false, true]]));
        assert_eq!(job["config"]["splits"], json!({"9":"Train"}));
        json!({"version":1, "nonce":frame["nonce"], "message":{"Weights":{
            "widths":[1,2],"weights":[[1,-1]],"biases":[[0,0]]
        }}})
    });
    let rows = vec![
        Example {
            episode: 8,
            input: vec![99.],
            target: vec![1., 0.],
        },
        Example {
            episode: 9,
            input: vec![-3.],
            target: vec![0., 1.],
        },
    ];
    let config = Config {
        loss: Loss::CrossEntropy,
        masks: vec![vec![true, true], vec![false, true]],
        splits: [(8, Split::Test), (9, Split::Train)].into(),
        ..Config::default()
    };
    let model = endpoint.fit(&rows, &config, || false).unwrap();
    let mut y = [0.; 2];
    model.prepare().unwrap().infer(&[2.], &mut y).unwrap();
    assert_eq!(y, [2., -2.]);
    handle.join().unwrap();
}

#[test]
fn saved_mapping_runs_without_local_weights_and_requires_explicit_reconnection() {
    use crate::geist::control::{Policy, store};
    let (dir, endpoint, handle) = service(1, |frame| {
        let r = &frame["message"]["Decide"];
        assert_eq!(r["input"], json!([2.0]));
        json!({"version":1,"nonce":frame["nonce"],"message":{"Decision":{
            "ticket":r["ticket"],"action":{"Values":[-0.75]}
        }}})
    });
    let root = dir.path();
    let mut feature = snapshot();
    let binding = Binding::direct(&feature.schema, 3_000_000_000);
    let first = store::ServicePreview::run(&feature, &binding, Response::Values(vec![1.])).unwrap();
    let mut invalid = first.clone();
    invalid.commands[0].value = 2.;
    assert!(store::keep_service(root, None, &invalid, || false).is_err());
    let installed = store::keep_service(root, None, &first, || false).unwrap();
    assert!(store::keep_service(root, None, &first, || false).is_err());
    assert!(matches!(store::latest(root).unwrap(), store::Installed::Service(p) if *p == first));
    assert!(store::load_for(root, &feature.schema).is_err());
    assert!(Policy::installed(root, &feature, Mode::Shadow, "").is_err());
    feature.values[0] = Some(2.);
    let path = endpoint.path.to_str().unwrap();
    let mut c = Policy::installed(root, &feature, Mode::Shadow, path).unwrap();
    assert_eq!(
        c.tick(&mut feature, 0, || false).unwrap(),
        Decision::Proposed
    );
    assert_eq!(
        c.commands(),
        &[Command {
            port: 0,
            value: -0.75
        }]
    );
    c.release(&mut feature).unwrap();
    handle.join().unwrap();
    store::undo(root, installed).unwrap();
    assert!(store::attached(root, &feature.schema).is_err());
}

fn description() -> Provider {
    Provider {
        id: "independent trainer".into(),
        revision: "2".into(),
        checkpoint_format: "opaque-1".into(),
        max_rows: 64,
    }
}

#[test]
fn provider_revision_is_checked_before_disclosing_the_partition() {
    let (_dir, endpoint, handle) = service(1, |frame| {
        assert_eq!(frame["message"], json!({"Describe":{}}));
        let mut provider = description();
        provider.revision = "3".into();
        json!({"version":1,"nonce":frame["nonce"],"message":{"Description":provider}})
    });
    let row = Example {
        episode: 0,
        input: vec![0.5],
        target: vec![0.1],
    };
    let result = endpoint.train(
        &description(),
        [42; 32],
        None,
        &[row],
        &Config::default(),
        || false,
    );
    assert!(result.unwrap_err().contains("revision changed"));
    handle.join().unwrap();
}

#[test]
fn resumable_provider_binds_each_block_to_the_frozen_task() {
    let mut saved = None;
    let config = Config {
        epochs: 2,
        splits: [(1, Split::Train), (2, Split::Test)].into(),
        ..Config::default()
    };
    let rows = [
        Example {
            episode: 1,
            input: vec![1.],
            target: vec![2.],
        },
        Example {
            episode: 2,
            input: vec![101.],
            target: vec![202.],
        },
    ];
    for epoch in 1..=2 {
        let (_dir, endpoint, handle) = service(2, move |frame| {
            if frame["message"]["Describe"].is_object() {
                return json!({"version":1,"nonce":frame["nonce"],"message":{"Description":description()}});
            }
            let req = &frame["message"]["Train"];
            assert_eq!(req["epoch"], epoch);
            assert_eq!(req["config"]["splits"], json!({"1":"Train"}));
            assert_eq!(req["rows"].as_array().unwrap().len(), 1);
            assert_eq!(
                req["continuation"],
                if epoch == 1 {
                    Value::Null
                } else {
                    json!("private-state")
                }
            );
            if epoch == 2 {
                let m = Model::rule("2*x0", 1, 1).unwrap();
                return json!({"version":1,"nonce":frame["nonce"],"message":{"Training":{
                    "provider":description(),"task":req["task"],"epoch":epoch,
                    "model":m, "continuation":"private-state"
                }}});
            }
            json!({"version":1,"nonce":frame["nonce"],"message":{"Training":{
                "provider":description(),"task":req["task"], "epoch":epoch,
                "widths":[1,1],"weights":[[2.0]],"biases":[[0.0]],
                "continuation":"private-state"
            }}})
        });
        let (model, state) = endpoint
            .train(
                &description(),
                [31; 32],
                saved.as_ref(),
                &rows,
                &config,
                || false,
            )
            .unwrap();
        assert_eq!(model.rule_text().is_some(), epoch == 2);
        state.verify(&description(), [31; 32], epoch).unwrap();
        assert!(state.verify(&description(), [32; 32], epoch).is_err());
        saved = Some(state);
        handle.join().unwrap();
    }
}
