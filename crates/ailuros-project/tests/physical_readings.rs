//! Interruption must not turn an observation into editable text or make a
//! prior success count in place of a newer failure.
use lince_ailuros_package::{Archive, Limits, Role};
use lince_ailuros_project::{
    session::{Edit, Expectation, Seed, Session},
    study::{measurement::Setup, portable::Attempt},
};

fn preserved(s: &mut Session, path: &str) {
    let bytes = s.bytes_of(path).unwrap().to_owned();
    let recipe = s.entry().to_owned();
    for role in [Role::Source, Role::Evidence] {
        assert!(s.stage_source(path, b"replacement".to_vec(), role).is_err());
    }
    assert!(
        s.stage_derived(
            path,
            b"prediction".to_vec(),
            vec![recipe],
            "solver 1".into()
        )
        .is_err()
    );
    assert!(
        s.preview(&Edit::Source {
            path: path.into(),
            bytes: b"change".to_vec()
        })
        .is_err()
    );
    assert!(s.unstage_source(path).is_none());
    assert_eq!(s.sources()[path].role, Role::Evidence);
    assert_eq!(s.sources()[path].bytes, bytes);
}

#[test]
fn immutable_even_for_an_unknown_instrument_after_recovery_and_transfer() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("journal");
    let path = "evidence/readings/sensor.raw";
    let (mut s, _) = Session::new_project_in(&home, "Prototype", Seed::Sheet).unwrap();
    let what = Setup::read("TC1", "fixture 4", "1784000000000", "0.1", "K").unwrap();
    let bytes = serde_json::to_vec(&what).unwrap();
    s.stage_source(path, bytes.clone(), Role::Evidence).unwrap();
    preserved(&mut s, path);
    drop(s);
    let (mut recovered, _) = Session::recover_in(&home, Limits::DEFAULT).unwrap();
    preserved(&mut recovered, path);
    assert_eq!(recovered.sources()[path].bytes, bytes);
    let file = scratch.path().join("Prototype.ailuros");
    assert!(
        recovered
            .save_revision(&file, Expectation::absent())
            .unwrap()
            .receipt()
            .is_some()
    );
    let (mut other, _) =
        Session::open(&mut Archive::open_path(&file).unwrap(), Limits::DEFAULT).unwrap();
    preserved(&mut other, path);
    assert_eq!(other.sources()[path].bytes, bytes);
}
#[test]
fn journal_carries_an_unanswered_job_and_a_later_failure_with_no_cache() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path();
    let (mut s, _) = Session::new_project_in(home, "Plate", Seed::Sheet).unwrap();
    let recipe = "experiments.heat";
    let raw = serde_json::json!({"schema":"ailuros.study/1","key":{"kind":"heat","id":"bar"},"data":{"label":recipe}});
    s.stage_source(
        "experiments/heat.bar.study.json",
        serde_json::to_vec(&raw).unwrap(),
        Role::Source,
    )
    .unwrap();
    let _unanswered = Attempt::start(&mut s, "heat", "bar").unwrap();
    drop(s);
    let (mut recovered, _) = Session::recover_in(home, Limits::DEFAULT).unwrap();
    assert!(
        Attempt::check(&recovered, "heat", "bar")
            .unwrap_err()
            .contains("no completed reply")
    );
    let attempt = Attempt::start(&mut recovered, "heat", "bar").unwrap();
    attempt.end(&mut recovered, false).unwrap();
    drop(recovered);
    let (mut recovered, _) = Session::recover_in(home, Limits::DEFAULT).unwrap();
    assert!(
        Attempt::check(&recovered, "heat", "bar")
            .unwrap_err()
            .contains("Worker failed")
    );
    let path = recovered
        .sources()
        .keys()
        .rfind(|p| p.starts_with("experiments/attempts/"))
        .unwrap()
        .clone();
    assert!(recovered.unstage_source(&path).is_none());
    assert!(
        recovered
            .stage_source(&path, b"{}".to_vec(), Role::Source)
            .is_err()
    );
}
#[test]
fn instrumentation_requires_a_specific_time_and_dimensioned_absolute_error() {
    for (instrument, configuration, time, error) in [
        ("", "clamped", "17", "1"),
        ("A", "", "17", "1"),
        ("A", "clamped", "0", "1"),
        ("A", "clamped", "17", "NaN"),
        ("A", "clamped", "17", "-1"),
    ] {
        assert!(Setup::read(instrument, configuration, time, error, "mm").is_err());
    }
    assert!(
        Setup::read("A", "clamped", "17", "0.5", "mm")
            .unwrap()
            .validate("K")
            .is_err()
    );
}
