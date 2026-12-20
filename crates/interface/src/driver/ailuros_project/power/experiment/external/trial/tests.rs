//! Saved results must remain sufficient without a model or a worker.
use super::*;
use lince_ailuros_package::{Limits, read::Archive};
use lince_ailuros_project::session::{Expectation, SaveOutcome, Seed};

fn report(s: &Session, delta: f64) -> Report {
    let settings = Settings {
        switch_off_ms: Some(350),
        origin_ns: 17,
        ..Settings::default()
    };
    let mut trace = settings.reference(s).unwrap();
    for p in &mut trace.points {
        let t = p.at_ns - settings.origin_ns;
        let hand = 300. + 0.08 * t.min(350_000_000) as f64 / 1e9;
        p.external_k = Some(hand + if t == 350_000_000 { delta } else { 0. });
    }
    let first = trace.points[0].watts.unwrap();
    let verdict = Verdict::of(&trace).unwrap();
    Report {
        experiment: Experiment {
            initial: Initialization {
                model_identifier: "insulated_body".into(),
                instantiation_token: "body/1".into(),
                parameters: BTreeMap::from([("capacity".into(), 10.)]),
                inputs: BTreeMap::from([("power".into(), first)]),
                declared_starts: BTreeMap::from([("power".into(), 0.)]),
            },
            settings,
            map: Mapping {
                power: "power".into(),
                temperature: "temperature".into(),
                parameters: BTreeMap::new(),
            },
            model: "Body".into(),
            revision: "1".into(),
            sha256: "c".repeat(64),
            platform: "x86_64-linux".into(),
            terms: "synthetic".into(),
            authority: "local synthetic fixture".into(),
            ports: BTreeMap::from([
                ("power".into(), "loss".into()),
                ("temperature".into(), "body".into()),
            ]),
            schedule_ms: trace.schedule().unwrap(),
        },
        trace,
        version: "3.0".into(),
        library: "binaries/x86_64-linux/insulated_body.so".into(),
        library_digest: format!("blake3:{}", "d".repeat(64)),
        platform: "x86_64-linux".into(),
        capture: Capture::Durable,
        versions: Versions::current(),
        log: vec!["warning · synthetic range".to_string()],
        replay: None,
        verdict,
    }
}

#[test]
fn reopen_a_comparison_without_worker_or_model_and_find_the_difference_at_the_switch() {
    let scratch = tempfile::tempdir().unwrap();
    let (mut s, _) =
        Session::new_project_in(scratch.path(), "Thermal history", Seed::Sheet).unwrap();
    let runs = vec![report(&s, 0.)];
    let repeat = Some(Repetition::compare(&runs, vec![report(&s, 0.002)]).unwrap());
    let series = Series {
        sequence: Sequence::Single,
        runs,
        repeat,
    };
    let plan = series.verify().unwrap();
    let key = Key::new("fmi", "body").unwrap();
    let edit = s.preview(&key.edit(&plan).unwrap()).unwrap();
    s.apply(edit).unwrap();
    key.produce(key.inputs(&s, []).unwrap(), PRODUCER, series, vec![])
        .unwrap()
        .stage(&mut s)
        .unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("Housing.ailuros");
    assert!(matches!(
        s.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    drop(s);
    let mut archive = Archive::from_bytes(std::fs::read(path).unwrap()).unwrap();
    let other = tempfile::tempdir().unwrap();
    let (s, _) = Session::open_in(other.path(), &mut archive, Limits::DEFAULT).unwrap();
    let mut data = key.result::<Series>(&s).unwrap().data;
    assert_eq!(data.verify().unwrap(), plan);
    assert!(package::kept(&s, &plan.runs[0].sha256).is_err());
    assert!(!data.accepted());
    assert!(data.repeat_text().contains("350000017 ns"));
    assert!(data.select(0, true).unwrap().verdict.final_pass);
    assert!(!data.select(0, true).unwrap().verdict.series_pass);
    assert!(
        data.select(0, false)
            .unwrap()
            .summary(1)
            .contains("synthetic range")
    );
    assert!(
        data.select(0, true)
            .unwrap()
            .summary(1)
            .contains("lince-network-solver")
    );
    data.repeat.as_mut().unwrap().runs[0].verdict.series_pass = true;
    assert!(data.verify().is_err());
}

#[test]
fn reproducibility_has_its_own_tolerance_and_requires_the_same_binary_and_timestamps() {
    let scratch = tempfile::tempdir().unwrap();
    let (s, _) = Session::new_project_in(scratch.path(), "Repeat", Seed::Sheet).unwrap();
    let first = vec![report(&s, 0.00075)];
    let close = Repetition::compare(&first, vec![report(&s, 0.)]).unwrap();
    assert!(close.accepted());
    let opposite = report(&s, -0.00075);
    assert!(opposite.verdict.series_pass && first[0].verdict.series_pass);
    assert!(
        !Repetition::compare(&first, vec![opposite])
            .unwrap()
            .accepted()
    );
    let mut wrong = report(&s, 0.);
    wrong.library_digest = format!("blake3:{}", "e".repeat(64));
    assert!(Repetition::compare(&first, vec![wrong]).is_err());
    let mut early = report(&s, 0.);
    early.trace.points[4].at_ns -= 1;
    assert!(early.verify().is_err());
    let mut partial = report(&s, 0.);
    partial.capture = Capture::Live;
    partial.replay = Some("{}\n".into());
    assert!(partial.verify().is_err());
}
