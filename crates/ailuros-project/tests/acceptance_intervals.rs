//! Values here are the synthetic millimetre readings from Ailuros 20.
use lince_ailuros_package::{Limits, Role, read::Archive};
use lince_ailuros_project::{
    acceptance::{Limit, campaign::*},
    check::Status,
    session::{Expectation, SaveOutcome, Seed, Session},
};
use tempfile::tempdir;

#[path="support/campaign.rs"]
mod sample;
use sample::{fixture, revision};

#[test]
fn acceptance_intervals_reopen_without_a_device_and_keep_the_miss() {
    let home = tempdir().unwrap();
    let (mut s, _) = Session::new_project_in(home.path(), "Bench", Seed::Assembly).unwrap();
    let old = fixture(&s, "registration");
    freeze(&mut s, &old).unwrap();
    let (_, link) = plan(&s, &old.id).unwrap();
    for (id, mm, status) in [
        ("low", 1.6, Status::Passed),
        ("miss", 2.3, Status::Failed),
        ("straddle", 1.9, Status::Inconclusive),
    ] {
        let run = Run {
            id: id.into(),
            plan: link.clone(),
            operator: "R".into(),
            recorded: format!("bench {id}"),
            instrument: "jig".into(),
            actual: "flat wood".into(),
            duration_ns: 20,
            trace: vec![Sample {
                ns: 10,
                value: mm,
                error: 0.2,
            }],
        };
        record(&mut s, &run).unwrap();
        assert_eq!(decide(&old, Some(&run)).status, status);
        assert!(record(&mut s, &run).is_err());
    }
    assert!(
        s.stage_source(&Run::path("miss"), vec![], Role::Evidence)
            .is_err()
    );
    assert!(s.unstage_source(&Plan::path("registration")).is_none());
    let mut changed = fixture(&s, "registration2");
    changed.predecessor = Some(link);
    changed.rule.limit = Limit::AtMost(2.6);
    freeze(&mut s, &changed).unwrap();
    let output = tempdir().unwrap();
    let path = output.path().join("Bench.ailuros");
    assert!(matches!(
        s.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let mut zip = Archive::from_bytes(std::fs::read(path).unwrap()).unwrap();
    let other = tempdir().unwrap();
    let (mut opened, _) = Session::open_in(other.path(), &mut zip, Limits::DEFAULT).unwrap();
    opened.set_capabilities(vec![]);
    let before = revision(&opened);
    assert_eq!(opened.views(), 0);
    let (r, p) = observation(&opened, "miss").unwrap();
    assert_eq!(p, old);
    assert_eq!(decide(&p, Some(&r)).status, Status::Failed);
    let (reopened, _) = plan(&opened, "registration2").unwrap();
    assert_eq!(decide(&reopened, None).status, Status::Unrun);
    let text = reconsider(&opened, "registration2", "miss").unwrap();
    assert!(text.contains("failed") && text.contains("passed") && text.contains("Retrospective"));
    assert!(
        review(&opened)
            .unwrap()
            .open
            .iter()
            .any(|s| s.contains("Missing trial"))
    );
    assert_eq!(opened.views(), 0);
    assert_eq!(revision(&opened), before);
    assert!(opened.capabilities().is_empty());
}
#[test]
fn interval_order_and_boundary_are_not_interchangeable() {
    assert_eq!(Limit::AtMost(2.).decide((1., 2.)), Status::Passed);
    assert_eq!(Limit::AtLeast(2.).decide((2., 3.)), Status::Passed);
    assert_eq!(Limit::AtLeast(2.).decide((1., 2.)), Status::Inconclusive);
    assert_eq!(Limit::AtMost(2.).decide((3., 1.)), Status::Inconclusive);
    assert_eq!(
        Limit::Between(4., 3.).decide((4., 4.)),
        Status::Inconclusive
    );
}

#[test]
fn correction_records_a_changed_input_and_checks_before_the_repeat() {
    let home = tempdir().unwrap();
    let (mut s, _) = Session::new_project_in(home.path(), "Bench", Seed::Assembly).unwrap();
    let source = "firmware/left/src/main.rs";
    s.stage_source(source, b"fn main() {}".to_vec(), Role::Source)
        .unwrap();
    let old = fixture(&s, "original");
    freeze(&mut s, &old).unwrap();
    let (_, first) = plan(&s, &old.id).unwrap();
    let miss = Run {
        id: "miss".into(),
        plan: first.clone(),
        operator: "P".into(),
        recorded: "first shift".into(),
        instrument: "jig".into(),
        actual: "wood".into(),
        duration_ns: 50,
        trace: vec![Sample {
            ns: 5,
            value: 2.3,
            error: 0.2,
        }],
    };
    record(&mut s, &miss).unwrap();
    correction::propose(
        &mut s,
        "align",
        "miss",
        source.into(),
        "Correct sensor datum".into(),
        "",
    )
    .unwrap();
    s.stage_source(
        source,
        b"fn main() { let _datum = 1; }".to_vec(),
        Role::Source,
    )
    .unwrap();
    let mut repeat = fixture(&s, "repeat");
    repeat.predecessor = Some(first);
    freeze(&mut s, &repeat).unwrap();
    let new = Run {
        id: "retry".into(),
        recorded: "second shift".into(),
        plan: plan(&s, &repeat.id).unwrap().1,
        trace: vec![Sample {
            ns: 25,
            value: 1.6,
            error: 0.2,
        }],
        ..miss.clone()
    };
    assert!(record(&mut s, &new).is_err());
    correction::recheck(&mut s, "align", "repeat").unwrap();
    record(&mut s, &new).unwrap();
    assert_eq!(decide(&repeat, Some(&new)).status, Status::Passed);
    assert_eq!(observation(&s, "miss").unwrap().0, miss);
    assert_eq!(decide(&old, Some(&miss)).status, Status::Failed);
}

#[test]
fn prediction_measurement_and_decision_keep_their_own_inputs() {
    let home = tempdir().unwrap();
    let (mut s, _) = Session::new_project_in(home.path(), "Bench", Seed::Assembly).unwrap();
    s.stage_source("bench/setup.txt", b"fixture 1".to_vec(), Role::Source)
        .unwrap();
    let mut p = fixture(&s, "registration");
    p.prediction.as_mut().unwrap().interval = [1., 1.5];
    freeze(&mut s, &p).unwrap();
    let record = dossier::Dossier::open(&s, &p.id).unwrap();
    assert!(record.prediction().contains("predicted comparison passed"));
    assert!(
        record
            .measurements("")
            .unwrap()
            .contains("Missing measurement")
    );
    assert_eq!(record.status(), Status::Unrun);
    for (id, value) in [("miss", 2.4), ("good", 1.5)] {
        let run = Run {
            id: id.into(),
            plan: record.identity.clone(),
            operator: "R".into(),
            recorded: id.into(),
            instrument: "jig".into(),
            actual: "flat wood".into(),
            duration_ns: 20,
            trace: vec![Sample {
                ns: 10,
                value,
                error: 0.2,
            }],
        };
        lince_ailuros_project::acceptance::campaign::record(&mut s, &run).unwrap();
    }
    let checked = dossier::Dossier::open(&s, &p.id).unwrap();
    assert_eq!(checked.status(), Status::Failed);
    assert!(
        checked
            .measurements("good")
            .unwrap()
            .contains("1.5 ± 0.2 mm")
    );
    assert!(checked.decision().contains("miss · failed"));
    s.stage_source("bench/setup.txt", b"fixture 2".to_vec(), Role::Source)
        .unwrap();
    let after = dossier::Dossier::open(&s, &p.id).unwrap();
    assert_eq!(after.status(), Status::Unrun);
    assert!(after.decision().contains("Historical"));
    assert_eq!(after.measurements("miss"), checked.measurements("miss"));
    assert_eq!(after.requirement(), checked.requirement());
}

#[test]
fn simulated_faults_are_distinct_and_never_count_as_physical_stops() {
    use safety::{Safeguards, Stop, FAULTS};
    let home = tempdir().unwrap();
    let (s, _) = Session::new_project_in(home.path(), "Stops", Seed::Assembly).unwrap();
    let mut p = fixture(&s, "stops");
    let mut pins = Pins::new();
    let simulation = FAULTS.into_iter().map(|cause| {
        let path = format!("experiments/drive_fault.{cause}.field.json");
        pins.insert(path.clone(), "a".repeat(64));
        (cause.to_owned(), path)
    }).collect();
    let mut g = Safeguards {
        limits: "limits".into(), controller: "controller".into(),
        serials: ["pod-1".into(), "pod-2".into()], duration_ns: 100_000_000,
        window: "short observed trial".into(), human_stop: "R at the local stop".into(),
        stationary: "use the desk".into(), simulation, physical: Vec::new(), pins,
    };
    p.safety = Some(g.clone());
    assert!(p.validate().unwrap_err().contains("desk trial"));
    p.mode = Mode::Mobile;
    p.repeat = Some(sequence::Repeat {
        previous: Link { id: "desk".into(), digest: "b".repeat(64) },
        drawing: "drawing".into(), left: "L".into(), right: "R".into(),
    });
    for (seat, serial) in ["L", "R"].into_iter().zip(g.serials.iter()) {
        p.build.units.insert(seat.into(), Unit {
            serial: serial.clone(), design: "wheel pod".into(), installed: 2, exchange: 0,
            calibration: Some("roller-1".into()),
        });
    }
    g.check(&p).unwrap();
    assert_eq!(g.summary().matches("physical untested").count(), 3);
    assert!(g.current(&s, &p).is_err(), "absent observations are never current");
    let mut wrong = g.clone();
    wrong.simulation.insert("link".into(), g.simulation["unknown"].clone());
    assert!(wrong.check(&p).is_err());
    wrong = g.clone();
    wrong.simulation.remove("calibration");
    assert!(wrong.check(&p).is_err());
    wrong = g.clone();
    wrong.human_stop.clear();
    assert!(wrong.check(&p).is_err());
    wrong = g.clone();
    wrong.stationary.clear();
    assert!(wrong.check(&p).is_err());
    let path = "evidence/stopping/one.json".to_owned();
    g.pins.insert(path.clone(), "c".repeat(64));
    g.physical.push(Stop {
        cause: "link".into(), kind: "restrained".into(), path,
        conclusion: "one automatic restart".into(), passed: false,
    });
    assert!(g.check(&p).unwrap_err().contains("automatic restart"));
    g.physical[0].passed = true;
    g.physical[0].conclusion = "no restart".into();
    g.check(&p).unwrap();
    assert_eq!(g.summary().matches("physical untested").count(), 2);
    g.physical.push(g.physical[0].clone());
    assert!(g.check(&p).is_err());
}

#[path = "support/stops.rs"]
mod stops;

#[test]
fn retained_stop_decisions_require_the_pinned_trace_and_adopted_controller() {
    let home = tempdir().unwrap();
    let (mut s, _) = Session::new_project_in(home.path(), "Recheck", Seed::Assembly).unwrap();
    let mut p = fixture(&s, "stops");
    let g = stops::guards(&mut s, &mut p);
    g.current(&s, &p).unwrap();
    assert_eq!(g.summary().matches("physical untested").count(), 2);
    assert_eq!(
        g.unobserved_stops(),
        [
            "link · floor",
            "unknown · restrained",
            "unknown · floor",
            "calibration · restrained",
            "calibration · floor",
        ]
    );
    assert!(g.summary().contains("No stop observation recorded for link · floor"));
    let mut wrong = g.clone();
    wrong.simulation.insert("link".into(), g.simulation["unknown"].clone());
    wrong.simulation.insert("unknown".into(), g.simulation["link"].clone());
    assert!(wrong.current(&s, &p).unwrap_err().contains("Wrong fault"));
    wrong = g.clone();
    wrong.duration_ns += 1;
    assert!(wrong.current(&s, &p).is_err());
    wrong = g.clone();
    wrong.controller = "other".into();
    assert!(wrong.current(&s, &p).is_err());
    wrong = g.clone();
    wrong.physical[0].path = "evidence/stopping/restart.json".into();
    assert!(wrong.current(&s, &p).unwrap_err().contains("1 observed restarts"));
    wrong = g.clone();
    wrong.physical[0].kind = "floor".into();
    assert!(wrong.current(&s, &p).is_err());
    wrong = g.clone();
    wrong.physical[0].conclusion = "passed".into();
    assert!(wrong.current(&s, &p).is_err());
    wrong = g.clone();
    wrong.pins.remove("firmware/pair/build/build.json").unwrap();
    assert!(wrong.current(&s, &p).is_err());
    s.stage_source("firmware/pair/installation.json", b"replacement".to_vec(), Role::Source).unwrap();
    assert!(g.current(&s, &p).unwrap_err().contains("installation.json"));
}
