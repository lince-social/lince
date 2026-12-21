//! Synthetic project members for exercising the saved decision reader.
//! No controller, firmware installation or operator session is invoked.
use super::*;
use safety::{
    FAULTS, Safeguards, Stop,
    measurement::{SCHEMA, Sample, Trial},
    simulated::{Outcome, Scenario},
    window,
};
use serde_json::{Value, json};

fn recipe(s: &mut Session, kind: &str, id: &str, data: Value) -> String {
    let path = format!("experiments/{kind}.{id}.study.json");
    let bytes = serde_json::to_vec(&json!({
        "schema":"ailuros.study/1", "key":{"kind":kind,"id":id}, "data":data
    }))
    .unwrap();
    s.stage_source(&path, bytes, Role::Source).unwrap();
    path
}

fn field(
    s: &mut Session,
    kind: &str,
    id: &str,
    producer: &str,
    data: Value,
    also: &[&str],
) -> String {
    let recipe = format!("experiments/{kind}.{id}.study.json");
    let path = format!("experiments/{kind}.{id}.field.json");
    let inputs = also
        .iter()
        .copied()
        .chain([recipe.as_str()])
        .map(|p| (p.to_owned(), s.sources()[p].digest.clone()))
        .collect::<Pins>();
    let bytes = serde_json::to_vec(&json!({
        "schema":"ailuros.field/1", "key":{"kind":kind, "id":id},
        "producer":producer, "inputs":inputs, "data":data, "points":[]
    }))
    .unwrap();
    s.stage_derived(&path, bytes, inputs.into_keys().collect(), producer.into())
        .unwrap();
    path
}

fn fault(s: &mut Session, controller: &str, cause: &str) -> String {
    use lince_ailuros_project::motion::Tick;
    let c = Scenario {
        controller: "first".into(),
        cause: cause.into(),
        at: 20,
        recovery: 40,
    };
    recipe(s, "drive_fault", cause, json!(c));
    let reason = format!("{:?}", c.reason().unwrap());
    let trace = (0..=6)
        .map(|i| {
            let ns = i * 10;
            Tick {
                ns,
                counts: [i as i64; 2],
                speed: [0.; 2],
                current: [0.; 2],
                kelvin: [293.; 2],
                at: [0.; 2],
                goal: [0.; 2],
                filtered: [0.; 2],
                duty: if ns < c.at { [0.25; 2] } else { [0.; 2] },
                error: [0.; 2],
                saturated: [false; 2],
                missed: 0,
                state: if ns < c.at { "Following" } else { "Stopping" }.into(),
                reason: (ns >= c.at).then(|| reason.clone()),
                request_age: None,
                sensor_age: None,
                request: (ns == 40).then(|| "40 40 60 100 0 workspace".into()),
                refused: ns == 40,
            }
        })
        .collect();
    let out = Outcome {
        summary: "synthetic".into(),
        transitions: vec![],
        trace,
        restarts: 0,
        refused: true,
        tripped: true,
        complete: true,
        end_ns: 60,
    };
    field(
        s,
        "drive_fault",
        cause,
        "stop-scenario/2",
        json!(out),
        &[controller],
    )
}

pub fn guards(s: &mut Session, p: &mut Plan) -> Safeguards {
    p.mode = Mode::Mobile;
    p.repeat = Some(sequence::Repeat {
        previous: Link {
            id: "desk".into(),
            digest: "b".repeat(64),
        },
        drawing: "drawing".into(),
        left: "L".into(),
        right: "R".into(),
    });
    let serials = ["pod-1".to_owned(), "pod-2".to_owned()];
    for (seat, serial) in ["L", "R"].into_iter().zip(&serials) {
        p.build.units.insert(
            seat.into(),
            Unit {
                serial: serial.clone(),
                design: "wheel pod".into(),
                installed: 2,
                exchange: 0,
                calibration: Some("roller-1".into()),
            },
        );
    }
    let profile = "firmware/pair/src/configured.rs";
    let installation = "firmware/pair/installation.json";
    s.stage_source(profile, b"// fixture".to_vec(), Role::Source)
        .unwrap();
    s.stage_source(installation, b"synthetic".to_vec(), Role::Source)
        .unwrap();
    s.stage_derived(
        "firmware/pair/build/build.json",
        b"fixture".to_vec(),
        vec![profile.into()],
        "fixture/1".into(),
    )
    .unwrap();
    let controller = recipe(
        s,
        "controller",
        "first",
        json!({
            "timing":[10,20,30,40], "protection":[2,340,0.01], "missed":[]
        }),
    );
    recipe(s, "policies", "both", json!({"names":["first","second"]}));
    let scores = field(
        s,
        "policies",
        "both",
        "controller-comparison/1",
        json!({"scores":[
            {"name":"first","period":10,"duration":60,"complete":true},
            {"name":"second","period":20,"duration":60,"complete":true}
        ]}),
        &[&controller],
    );
    let digest = s.sources()[&scores].digest.clone();
    let adopted = recipe(
        s,
        "adopted",
        "both",
        json!({
            "comparison":"both","controller":"first","digest":digest
        }),
    );
    recipe(
        s,
        "operating",
        "limits",
        json!({"folder":"pair","adopted":"both"}),
    );
    field(
        s,
        "operating",
        "limits",
        "assembled-limits/1",
        json!({
            "serials":serials,"physical":true,"activation_ns":100000000,
            "protection":[2,340,0.01],"motion":[0.1,1,1],"zone":[-1,-1,1,1]
        }),
        &[&controller, &adopted, &scores, profile],
    );
    let simulation = FAULTS
        .into_iter()
        .map(|cause| (cause.to_owned(), fault(s, &controller, cause)))
        .collect();
    let inputs = [controller.as_str(), profile, installation]
        .into_iter()
        .map(|k| (k.to_owned(), s.sources()[k].digest.clone()))
        .collect();
    let mut trial = Trial {
        schema: SCHEMA.into(),
        id: "held".into(),
        controller: "first".into(),
        inputs,
        slots: ["L".into(), "R".into()],
        units: serials.clone(),
        firmware: "fixture".into(),
        kind: "restrained".into(),
        condition: "link".into(),
        recorded: "synthetic".into(),
        instrument: "fixture".into(),
        accuracy: [0.1, 0.1, 1.],
        recovery: Some(25),
        samples: (0..=4)
            .map(|i| Sample {
                ns: 10 * i,
                travel_mm: if i == 0 { 0. } else { 5. },
                speed_mm_s: if i == 0 { 100. } else { 0. },
            })
            .collect(),
    };
    let path = trial.label().unwrap();
    s.stage_source(&path, serde_json::to_vec(&trial).unwrap(), Role::Evidence)
        .unwrap();
    trial.id = "restart".into();
    trial.samples[4].speed_mm_s = 50.;
    s.stage_source(
        &trial.label().unwrap(),
        serde_json::to_vec(&trial).unwrap(),
        Role::Evidence,
    )
    .unwrap();
    let physical = vec![Stop {
        path, cause: "link".into(), kind: "restrained".into(), passed: true,
        conclusion: "Measured travel [4.80000, 5.20000] mm · rest confirmed Some(20) ns · 0 observed restarts · Passed · recovery at 25 ns · 2 samples at rest after recovery".into(),
    }];
    let pins = s
        .sources()
        .iter()
        .filter(|(p, _)| {
            p.starts_with("experiments/")
                || p.starts_with("firmware/")
                || p.starts_with("evidence/stopping/")
        })
        .map(|(p, f)| (p.clone(), f.digest.clone()))
        .collect();
    Safeguards {
        limits: "limits".into(),
        controller: "first".into(),
        serials,
        duration_ns: 100_000_000,
        window: window(100_000_000, 0.1, [-1., -1., 1., 1.], 0.01),
        human_stop: "local stop".into(),
        stationary: "return to desk".into(),
        simulation,
        physical,
        pins,
    }
}
