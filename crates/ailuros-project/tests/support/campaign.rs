use std::collections::BTreeMap;
use lince_ailuros_project::{acceptance::{Limit,campaign::*}, session::{Session,revision_of}};

pub fn revision(s: &Session) -> String {
    revision_of(s.project(), s.entry(), s.sources()).0
}
pub fn fixture(s: &Session, id: &str) -> Plan {
    let unit = Unit {
        serial: "sensor-2".into(),
        design: "optical head".into(),
        installed: 20,
        exchange: 0,
        calibration: Some("survey A".into()),
    };
    Plan {
        id: id.into(),
        mode: Mode::Desk,
        repeat: None,
        safety: None,
        build: Build {
            project: s.project().0.clone(),
            configuration: "synthetic".into(),
            revision: revision(s),
            units: BTreeMap::from([("top".into(), unit)]),
            firmware: Pins::new(),
            inputs: s
                .sources()
                .iter()
                .filter(|(p, _)| !reserved_record(p))
                .map(|(p, v)| (p.clone(), v.digest.clone()))
                .collect(),
        },
        course: "three targets".into(),
        workload: "draw".into(),
        surface: "wood".into(),
        calibration_surface: "wood".into(),
        held_out: "tile".into(),
        sensor: "sensor-2".into(),
        calibration: "survey A".into(),
        procedure: "JIG A, stage 1".into(),
        rule: Rule {
            quantity: "registration error".into(),
            unit: "mm".into(),
            limit: Limit::AtMost(2.),
            method: "jig with bounded scale error".into(),
            measure: Measure::Peak,
            basis: Basis::Hard,
        },
        prediction: Some(Prediction {
            solver: Some("job.motion".into()),
            interval: [2.1, 2.5],
            source: "optics revision 1".into(),
            basis: Basis::Hard,
        }),
        predecessor: None,
    }
}
fn reserved_record(path: &str) -> bool {
    path.starts_with(PLANS) || path.starts_with(RUNS)
}

