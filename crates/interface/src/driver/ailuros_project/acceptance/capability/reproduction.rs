//! Exercise the project-side checks with synthetic records only. The two
//! operators below are labels in a fixture, never a physical trial result.
use super::*;
use lince_ailuros_package::{
    Limits,
    dependencies::{Inventory, Item},
    read::Archive,
};
use lince_ailuros_project::{
    dependencies::Decision as DependencyDecision,
    firmware_records::INSTALLATION_SCHEMA,
    service::Action,
    session::{Edit, Expectation},
    units,
};
use lince_scene::{
    doc::{Definition, DefinitionKind, DocOp, Placement, Pose},
    ids::{ObjectId, RevisionId as SceneRevisionId, SlotId},
    model::Text,
};

mod controller {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ailuros-project/tests/support/simulated_stops.rs"
    ));
}

const RECORD: &str = "firmware/pair/installation.json";
const DRAWING: &str = "mechanical/plate.json";
const FIRST: &str = "first synthetic builder";
const OTHER: &str = "second synthetic builder";

fn apply(s: &mut Session, edit: Edit) {
    let change = s.preview(&edit).expect("preview");
    s.apply(change).expect("one complete edit");
}

fn service(s: &mut Session, slot: SlotId, at: u64, action: Action) {
    apply(s, Edit::Service { slot, at, action });
}

fn calibrate(s: &mut Session, slot: SlotId) {
    let ops = units::calibrate(s.scene(), slot, Pose::IDENTITY).expect("installed");
    apply(s, Edit::Scene(ops));
}

fn place(s: &mut Session, name: &str, serial: &str) -> SlotId {
    let key = SceneRevisionId::generate();
    let slot = SlotId::generate();
    let definition = Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    };
    apply(
        s,
        Edit::Scene(vec![
            DocOp::Define { key, definition },
            DocOp::Place {
                slot,
                placement: Placement::new(key, Pose::IDENTITY),
            },
        ]),
    );
    service(s, slot, 10, Action::Fit(serial.into()));
    calibrate(s, slot);
    slot
}

fn exchange(s: &mut Session, slot: SlotId, at: u64, serial: &str) {
    service(s, slot, at, Action::PowerDown);
    service(s, slot, at + 1, Action::Remove);
    service(s, slot, at + 2, Action::Fit(serial.into()));
    service(s, slot, at + 3, Action::Identify(serial.into()));
    service(s, slot, at + 4, Action::Return);
    calibrate(s, slot);
}

fn installation(s: &mut Session, slot: SlotId, serial: &str) {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema": INSTALLATION_SCHEMA, "project": s.project().0, "placement": slot.to_string(),
        "folder": "pair", "revision": serial, "board_revision": null, "artifact_fingerprint": "fixture",
        "chip": "synthetic", "device_mac": serial, "images": [[65536, "a".repeat(96)]],
        "started": "synthetic boot", "authorized": "fixture only", "evidence": "synthetic",
        "at": "2026-12-18"
    })).unwrap();
    s.stage_source(RECORD, bytes, Role::Source)
        .expect("recorded image");
}

fn independence_review(s: &mut Session) {
    let inventory = Inventory::new(vec![Item {
        affects: vec!["repeat the divider comparison".into()],
        alternative: Some("the bundled native probe".into()),
        digest_scope: None,
        id: "ngspice".into(),
        included: false,
        kind: "external-tool".into(),
        license: "BSD-3-Clause".into(),
        origin: "synthetic review".into(),
        reason: None,
        redistribution: "permitted".into(),
        revision: "44".into(),
        sha256: None,
        source: "https://example.invalid/ngspice".into(),
    }]);
    s.stage_source(
        "requirements/dependencies.json",
        inventory.to_json().unwrap().into_bytes(),
        Role::Source,
    )
    .unwrap();
    s.reload_review().unwrap();
    s.review_mut()
        .record(DependencyDecision::accept("ngspice", FIRST))
        .unwrap();
    let decisions = s.verified_review().decisions_document().expect("decision");
    s.stage_source("requirements/decisions.json", decisions, Role::Source)
        .unwrap();
    s.reload_review().unwrap();
    assert_eq!(s.verified_review().items(), ["ngspice"]);
}

fn observe(
    s: &mut Session,
    id: &str,
    operator: &str,
    mode: Mode,
    prior: Option<&str>,
    sensor: &str,
    left: &str,
) {
    let safety =
        (mode != Mode::Desk).then(|| controller::simulated(s, [left.into(), "right".into()]));
    let build = build(s, "synthetic desk and pods".into()).expect("read fitted units");
    let repeat = prior.map(|previous| {
        sequence::pin(
            s,
            &build,
            previous,
            &format!("{left},right"),
            DRAWING.into(),
        )
        .unwrap()
    });
    let p = Plan {
        id: id.into(),
        mode,
        build,
        course: "straight".into(),
        workload: "edit and recover plate".into(),
        surface: if mode == Mode::HeldOut { "tile" } else { "oak" }.into(),
        calibration_surface: "oak".into(),
        held_out: "tile".into(),
        sensor: sensor.into(),
        calibration: "synthetic ruler".into(),
        procedure: "read final travel".into(),
        rule: Rule {
            quantity: "travel".into(),
            unit: "mm".into(),
            limit: Limit::AtMost(10.),
            method: "ruler".into(),
            measure: Measure::Last,
            basis: Basis::Hard,
        },
        prediction: Some(Prediction {
            interval: [5., 7.],
            source: "synthetic odometer".into(),
            solver: None,
            basis: Basis::Hard,
        }),
        predecessor: None,
        repeat,
        safety,
    };
    freeze(s, &p).unwrap_or_else(|why| panic!("freeze {id}: {why}"));
    let r = Run {
        id: id.into(),
        plan: plan(s, id).unwrap().1,
        operator: operator.into(),
        recorded: "synthetic · 2026-12-18".into(),
        instrument: "synthetic ruler".into(),
        actual: format!("synthetic · {}", p.surface),
        duration_ns: 60,
        trace: vec![Sample {
            ns: 60,
            value: 6.,
            error: 0.2,
        }],
    };
    record(s, &r).unwrap_or_else(|why| panic!("record {id}: {why}"));
    assert_eq!(decide(&p, Some(&r)).status, Status::Passed);
}

fn recipient(s: &mut Session, file: &str) -> Session {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join(file);
    s.save_revision(&path, Expectation::absent())
        .unwrap()
        .receipt()
        .expect("receipt");
    let mut archive = Archive::open_path(&path).unwrap();
    Session::open(&mut archive, Limits::DEFAULT)
        .expect("open from archive only")
        .0
}

fn fields(id: &str) -> [String; 11] {
    [
        id,
        OTHER,
        "clean synthetic installation",
        "firstrepair",
        "before",
        "held",
        RECORD,
        "synthetic recovery",
        "synthetic drawing reopened",
        "",
        &EVENTS.join(" "),
    ]
    .map(str::to_owned)
}

#[test]
fn publish_the_recorded_repair_chain_and_keep_it_historical_when_the_unit_changes() {
    let mut first = delivery::tests::accepted_board();
    independence_review(&mut first);
    let head = place(&mut first, "head", "head0");
    let left = place(&mut first, "left pod", "left0");
    place(&mut first, "right pod", "right");
    installation(&mut first, left, "left0");
    observe(
        &mut first,
        "firstdesk",
        FIRST,
        Mode::Desk,
        None,
        "head0",
        "left0",
    );
    observe(
        &mut first,
        "firstmobile",
        FIRST,
        Mode::Mobile,
        Some("firstdesk"),
        "head0",
        "left0",
    );
    exchange(&mut first, left, 20, "left1");
    installation(&mut first, left, "left1");
    observe(
        &mut first,
        "firstrepair",
        FIRST,
        Mode::Repaired,
        Some("firstmobile"),
        "head0",
        "left1",
    );

    let mut s = recipient(&mut first, "Original.ailuros");
    drop(first);
    observe(&mut s, "before", OTHER, Mode::Desk, None, "head0", "left1");
    exchange(&mut s, head, 30, "head1");
    observe(&mut s, "desk", OTHER, Mode::Desk, None, "head1", "left1");
    observe(
        &mut s,
        "mobile",
        OTHER,
        Mode::Mobile,
        Some("desk"),
        "head1",
        "left1",
    );
    exchange(&mut s, left, 40, "left2");
    installation(&mut s, left, "left2");
    observe(
        &mut s,
        "repair",
        OTHER,
        Mode::Repaired,
        Some("mobile"),
        "head1",
        "left2",
    );
    observe(
        &mut s,
        "held",
        OTHER,
        Mode::HeldOut,
        Some("repair"),
        "head1",
        "left2",
    );

    let mut same_builder = fields("same");
    same_builder[1] = FIRST.into();
    assert!(
        keep_repair(&mut s, same_builder)
            .unwrap_err()
            .contains("different builder")
    );
    let mut wrong_head = fields("wrong");
    wrong_head[4] = "desk".into();
    assert!(
        keep_repair(&mut s, wrong_head)
            .unwrap_err()
            .contains("head exchange")
    );
    let mut activation = fields("dependent");
    activation[10] = EVENTS.join(" ").replace("no-activation", "");
    assert!(
        keep_repair(&mut s, activation)
            .unwrap_err()
            .contains("no-activation")
    );
    keep_repair(&mut s, fields("another")).expect("complete independent reproduction");
    let (report, inputs) = compile_report(&s, "another").expect("compile recorded evidence");
    for path in [
        "evidence/reproduction/another.json",
        "requirements/decisions.json",
        "assembly/service.json",
        RECORD,
        DRAWING,
        delivery::accepted::RECORD,
    ] {
        assert!(inputs.iter().any(|p| p == path), "{path}");
    }
    for run in ["firstrepair", "before", "desk", "mobile", "repair", "held"] {
        assert!(inputs.contains(&Run::path(run)), "{run}");
        assert!(
            report
                .observations
                .iter()
                .any(|line| line.contains(&Run::path(run)))
        );
    }
    assert!(!report.software.is_empty());
    assert!(
        report
            .simulations
            .iter()
            .any(|line| line.contains("drive_fault.link.field.json"))
    );
    // Simulated faults on the held-out configuration cannot supply either
    // type of stopping evidence, even when the repair comparison passed.
    let stop_gaps = report.open.iter().find(|line| line.starts_with("held · no stop observation")).unwrap();
    for fault in ["link", "unknown", "calibration"] {
        for kind in ["restrained", "floor"] {
            assert!(stop_gaps.contains(&format!("{fault} · {kind}")));
        }
    }
    assert!(report.manufactured.is_empty());
    assert!(
        report
            .open
            .iter()
            .any(|v| v.contains("No manufactured lot"))
    );
    let text = report.text();
    for line in [
        "Projection · untested",
        "Replaced left1 at ",
        "with left2",
        "mobile mobile · repair repair",
        RECORD,
        "ngspice",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    publish(&mut s, "another").expect("publish in the archive");
    assert_eq!(saved(&s, "another").unwrap(), text);
    assert!(publish(&mut s, "another").is_err());
    let mut reopened = recipient(&mut s, "Report.ailuros");
    assert_eq!(saved(&reopened, "another").unwrap(), text);
    let kept = reopened.bytes_of(&destination("another")).unwrap().to_vec();
    exchange(&mut reopened, left, 50, "left3");
    assert!(compile_report(&reopened, "another").is_err());
    assert!(keep_repair(&mut reopened, fields("later")).is_err());
    let earlier = saved(&reopened, "another").unwrap();
    assert!(earlier.starts_with("Earlier revision") && earlier.ends_with(&text));
    assert_eq!(
        reopened.bytes_of(&destination("another")),
        Some(kept.as_slice())
    );
}
