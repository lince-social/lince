//! Synthetic project members for exercising the saved decision reader.
//! No controller, firmware installation or operator session is invoked.
use super::*;
use safety::{
    Safeguards, Stop,
    measurement::{SCHEMA, Sample, Trial},
};

mod controller {
    include!("simulated_stops.rs");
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
    let installation = "firmware/pair/installation.json";
    s.stage_source(installation, b"synthetic".to_vec(), Role::Source)
        .unwrap();
    let mut guards = controller::simulated(s, serials.clone());
    let inputs = [
        "experiments/controller.first.study.json",
        "firmware/pair/src/configured.rs",
        installation,
    ]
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
    guards.physical = physical;
    guards.pins.extend(
        s.sources()
            .iter()
            .filter(|(path, _)| path.starts_with("evidence/stopping/"))
            .map(|(path, file)| (path.clone(), file.digest.clone())),
    );
    guards
}
