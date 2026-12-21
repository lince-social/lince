//! Exercise the measured-to-physical handoff with the real optional solvers.
//! A synthetic recorder and an open educational library make this repeatable.
//! These results have no manufacturing or hardware qualification.
mod flow;
mod fpga;
mod kit;

use super::*;
use crate::driver::ailuros_project::{sample_archive, tools::External};
use lince_ailuros_package::{Limits, Role, read::Archive};

fn change(s: &mut Session, edit: Edit) {
    let preview = s.preview(&edit).unwrap();
    s.apply(preview).unwrap();
}

fn verify(s: &mut Session) -> Case {
    let slot = s.scene().installed_at("PX-03").unwrap();
    let mut spec = Spec {
        run: "pixels".into(),
        host: "PX-03".into(),
        module: "camera".into(),
        slot: slot.to_string(),
        source: "logic/correct_pixel.sv".into(),
        top: "correct_pixel".into(),
        ports: names("pixel,bias,result").unwrap(),
        pins: names("sample,offset,corrected").unwrap(),
        mode: "measured".into(),
        tolerance: 0,
        boundary: "whole module".into(),
    };
    s.stage_source(
        &spec.source,
        pixels::START.as_bytes().to_vec(),
        Role::Source,
    )
    .unwrap();
    let case = Case {
        measured: "tile".into(),
        verified: "exhaustive".into(),
        reason: "Check clock margin for a registered parallel pixel pipeline.".into(),
    };
    for (id, mode, count) in [
        (&case.measured, "measured", 40),
        (&case.verified, "all", 65536),
    ] {
        spec.mode = mode.into();
        let key = Key::new(Native::KIND, id).unwrap();
        change(s, key.edit(&spec).unwrap());
        let job = Native.prepare(s, key.clone(), spec.clone()).unwrap();
        job().unwrap().stage(s).unwrap();
        let data = key.result::<Analysis>(s).unwrap().data;
        assert_eq!(data.report.vectors.len(), count);
        assert_eq!(data.report.failed, 0);
        println!("{id} · {count} pairs agree in the native study");
    }
    let id = &case.verified;
    let bench = external::testbench(s, &spec).unwrap();
    s.stage_source(&path(id, "tb.sv"), bench.into_bytes(), Role::Source)
        .unwrap();
    let select = |adapter: &'static str| Ok(External::icarus_reference(adapter));
    let run = external::prepare(s, id, true, select).unwrap();
    run().unwrap().stage(s).unwrap();
    assert!(Receipt::read(s, id, "icarus").unwrap().passed);
    assert!(
        case.check(s).is_err(),
        "the registered result is still missing"
    );
    let registered =
        implementation::prepare(s, id.clone(), implementation::Phase::Registered, select).unwrap();
    registered().unwrap().stage(s).unwrap();
    for stage in ["icarus", "registered"] {
        let receipt = Receipt::read(s, id, stage).unwrap();
        println!("{stage} · {}\n{}", receipt.producer, receipt.facts);
        assert!(receipt.passed);
    }
    let proof = case.check(s).unwrap();
    assert_eq!(proof.host.project, *s.project());
    assert!(proof.host.occurrence.is_empty());
    assert_eq!(proof.host.key, ObjectKey::Placement(slot));
    assert_eq!(proof.origins.map(|origin| origin.signal), spec.ports);
    assert_eq!(s.scene().installed_at("PX-03"), Some(slot));
    case
}

fn with_project(run: impl FnOnce(&mut Session, Case)) {
    let root = tempfile::tempdir().unwrap();
    let path = sample_archive::pixels::place(root.path()).unwrap();
    let mut file = Archive::open_path(&path).unwrap();
    let (mut s, _) = Session::open(&mut file, Limits::DEFAULT).unwrap();
    let case = verify(&mut s);
    run(&mut s, case);
}

#[test]
#[ignore = "requires the reviewed Icarus pair in a delegated worker cgroup"]
fn registered_handoff_with_icarus() {
    with_project(|s, case| {
        let key = Key::new(Native::KIND, &case.measured).unwrap();
        let mut tile = key.read::<Spec>(s).unwrap();
        tile.boundary = "logic only".into();
        change(s, key.edit(&tile).unwrap());
        assert!(
            case.check(s).is_err(),
            "changing the studied boundary must withdraw eligibility"
        );
    });
}
