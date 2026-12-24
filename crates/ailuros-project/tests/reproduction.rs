//! Package.lingua: a saved study reopens with no simulator, names what cannot run, and then —
//! with the simulator restored — reproduces the experiment and agrees with its saved
//! observation.
//!
//! The simulator half needs ngspice: run it inside `nix develop .#ailuros-tools`, as
//! `cargo test -p lince-ailuros-project --test reproduction -- --ignored`. It fails loudly when
//! ngspice is missing; an absent reference is never a pass.

use std::collections::BTreeMap;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::session::Session;
use lince_ailuros_project::study::DividerCheck;
use tempfile::tempdir;

const STUDY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
);

/// The values `print v(sense) i(vtest)` writes, by vector name, from ngspice's batch output.
fn printed(stdout: &str) -> BTreeMap<String, f64> {
    stdout
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(" = ")?;
            Some((name.trim().to_owned(), value.trim().parse::<f64>().ok()?))
        })
        .collect()
}

/// The saved observation: a header row of names and one row of values.
fn observation(bytes: &[u8]) -> BTreeMap<String, f64> {
    let text = std::str::from_utf8(bytes).expect("UTF-8");
    let mut lines = text.lines();
    let names: Vec<&str> = lines.next().expect("a header").split(',').collect();
    let values: Vec<f64> = lines
        .next()
        .expect("a row")
        .split(',')
        .map(|value| value.parse().expect("a number"))
        .collect();
    assert_eq!(names.len(), values.len(), "{text}");
    names.into_iter().map(str::to_owned).zip(values).collect()
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn package_reproduction_the_study_reruns_once_the_simulator_is_restored() {
    // Reopened with no worker: the source and the saved evidence are readable, and the run is
    // named as unavailable rather than attempted.
    let mut archive = Archive::open_path(Path::new(STUDY)).expect("the study opens");
    let (session, opened) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let ngspice = opened
        .capabilities
        .iter()
        .find(|capability| capability.id == "job.ngspice")
        .expect("the SPICE job is listed");
    assert!(
        !ngspice.available,
        "opening offers no simulator: {ngspice:?}"
    );
    let mut archive = Archive::open_path(Path::new(STUDY)).expect("the study opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
    assert!(
        listed
            .unavailable
            .iter()
            .any(|why| why.starts_with("ngspice") && why.contains("repeat operating point")),
        "{:?}",
        listed.unavailable
    );
    let check = DividerCheck::read(
        session
            .bytes_of("experiments/divider-op.json")
            .expect("the recipe travelled"),
    )
    .expect("the recipe reads");
    let deck = session.bytes_of(&check.deck).expect("the deck travelled");
    let saved = observation(
        session
            .bytes_of("evidence/divider-op.csv")
            .expect("the observation travelled"),
    );
    assert!(
        check
            .agrees(&saved)
            .expect("the saved names are the recipe's")
    );

    // The simulator restored: run the deck from the package, in a folder with nothing else.
    let scratch = tempdir().expect("a scratch folder");
    let path = scratch.path().join("divider.cir");
    std::fs::write(&path, deck).expect("the deck is written");
    let out = std::process::Command::new("ngspice")
        .arg("-b")
        .arg(&path)
        .current_dir(scratch.path())
        .output()
        .expect("ngspice is not on PATH: run inside `nix develop .#ailuros-tools`");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "ngspice failed: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let vectors = printed(&stdout);
    let rerun = BTreeMap::from([
        (
            "sense_V".to_owned(),
            *vectors
                .get("v(sense)")
                .unwrap_or_else(|| panic!("{stdout}")),
        ),
        (
            "source_A".to_owned(),
            *vectors
                .get("i(vtest)")
                .unwrap_or_else(|| panic!("{stdout}")),
        ),
    ]);
    assert!(
        check
            .agrees(&rerun)
            .expect("the run read every expected name"),
        "the rerun {rerun:?} agrees with the recipe"
    );
    for (name, value) in &saved {
        let tolerance = check.absolute_tolerance[name];
        assert!(
            (rerun[name] - value).abs() <= tolerance,
            "{name}: rerun {} vs saved {value} (tolerance {tolerance})",
            rerun[name]
        );
    }
}

/// Openness line 86: the report of what reproduces on this installation.
///
/// The published study, opened with no simulator: its archived observation needs ngspice, which
/// is named with its reason, relies on no binary, and stays examinable. Then a project with a
/// native heat result and a vendor mesher whose source cannot be obtained: before anything runs,
/// the heat summary is "not repeated yet" and the mesh names its binary and that no job here runs
/// it; after the native job runs from the disclosed recipe, the summary is repeated.
#[test]
fn the_report_says_what_repeated_what_needs_a_tool_and_what_is_a_binary() {
    use lince_ailuros_package::manifest::Role;
    use lince_ailuros_package::Item;
    use lince_ailuros_project::dependencies::Change;
    use lince_ailuros_project::jobs::{Capability, JobKind, JobSpec, Jobs, Landed, Running};
    use lince_ailuros_project::session::{Edit, Local, Repeat, Seed};
    use lince_ailuros_project::Error;

    let mut archive = Archive::open_path(Path::new(STUDY)).expect("the study opens");
    let (study, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let rows = study.reproduction();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.path, "evidence/divider-op.csv");
    match &row.outcome {
        Repeat::NeedsTool { missing } => assert!(
            missing.iter().all(|m| m.starts_with("job.ngspice: ")),
            "{missing:?}"
        ),
        other => panic!("the observation needs ngspice, got {other:?}"),
    }
    assert!(row.binaries.is_empty(), "ngspice's source can be obtained");
    assert_eq!(
        study.bytes_of(&row.path).map(|b| !b.is_empty()),
        Some(true),
        "the archived observation is examinable"
    );
    assert!(row.line().contains("needs an unavailable tool"), "{}", row.line());
    assert!(row.line().contains("examinable"), "{}", row.line());

    struct HeatOnly;
    impl Jobs for HeatOnly {
        fn capabilities(&self) -> Vec<Capability> {
            lince_ailuros_project::jobs::KINDS
                .into_iter()
                .map(|kind| {
                    if kind == JobKind::SteadyHeat {
                        Capability::available(kind.id())
                    } else {
                        Capability::unavailable(kind.id(), "not offered by this test")
                    }
                })
                .collect()
        }
        fn dispatch(&self, _spec: &JobSpec) -> Result<Running, Error> {
            Err(Error::Refused("this check is solved here".to_owned()))
        }
        fn cancel(&self, _running: &Running) -> Result<(), Error> {
            Ok(())
        }
    }

    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    session.offer(&HeatOnly);
    let recipe = "experiments/housing.json";
    session
        .stage_source(
            recipe,
            b"{\n  \"schema\": \"ailuros.experiment/1\",\n  \"probes\": []\n}\n".to_vec(),
            Role::Source,
        )
        .expect("the recipe stages");
    for (path, producer) in [
        ("evidence/housing-summary.txt", "lince steady-heat 1"),
        ("evidence/housing-mesh.txt", "vendor-mesher 3.1"),
    ] {
        session
            .stage_derived(
                path,
                format!("archived by {producer}\n").into_bytes(),
                vec![recipe.to_owned()],
                producer.to_owned(),
            )
            .expect("the archived result stages");
    }
    let mesher = Item {
        affects: vec!["mesh the housing".to_owned()],
        alternative: None,
        digest_scope: None,
        id: "vendor-mesher".to_owned(),
        included: false,
        kind: "external-binary".to_owned(),
        license: "proprietary".to_owned(),
        origin: "synthetic".to_owned(),
        reason: None,
        redistribution: "prohibited".to_owned(),
        revision: "3.1".to_owned(),
        sha256: None,
        source: "none".to_owned(),
    };
    let preview = session
        .preview(&Edit::Dependency(Change::Add(Box::new(mesher))))
        .expect("declaring the mesher previews");
    session.apply(preview).expect("the mesher is declared");

    let row = |session: &Session, path: &str| {
        session
            .reproduction()
            .into_iter()
            .find(|row| row.path == path)
            .expect("the row is reported")
    };
    let summary = row(&session, "evidence/housing-summary.txt");
    assert_eq!(summary.outcome, Repeat::NotRepeated { job: "job.steady-heat" });
    assert!(summary.binaries.is_empty());
    let mesh = row(&session, "evidence/housing-mesh.txt");
    assert_eq!(mesh.outcome, Repeat::UnknownTool);
    assert_eq!(mesh.binaries, ["vendor-mesher"]);

    // The native job runs from the disclosed recipe: the summary is repeated, the mesh is not.
    let read = BTreeMap::from([(recipe.to_owned(), session.read_set()[recipe].clone())]);
    let spec = JobSpec::new(
        JobKind::SteadyHeat,
        read,
        serde_json::json!({ "experiment": "housing" }),
    );
    let ran = match session
        .run_local(spec, |_| {
            Ok(JobKind::SteadyHeat
                .outputs()
                .iter()
                .map(|name| ((*name).to_owned(), b"within limits\n".to_vec()))
                .collect())
        })
        .expect("the native job solves")
    {
        Local::Landed(Landed::Current { result }) => result,
        other => panic!("the job lands current, got {other:?}"),
    };
    assert_eq!(
        row(&session, "evidence/housing-summary.txt").outcome,
        Repeat::Repeated {
            result: ran,
            job: "job.steady-heat"
        }
    );
    assert_eq!(row(&session, "evidence/housing-mesh.txt").outcome, Repeat::UnknownTool);

    // Openness line 87: only a repeat here, relying on no binary, is reproducible from source.
    assert_eq!(row(&session, "evidence/housing-summary.txt").from_source(), Ok(()));
    let mesh = row(&session, "evidence/housing-mesh.txt");
    assert!(mesh.from_source().is_err(), "a binary nobody reran is never reproducible");
    assert!(mesh.line().contains("not called reproducible from source"), "{}", mesh.line());
    // A substituted input is checked again: the earlier repeat no longer counts.
    session
        .stage_source(
            recipe,
            b"{\n  \"schema\": \"ailuros.experiment/1\",\n  \"probes\": [\"lid\"]\n}\n".to_vec(),
            Role::Source,
        )
        .expect("the substituted recipe stages");
    let summary = row(&session, "evidence/housing-summary.txt");
    assert_eq!(summary.outcome, Repeat::NotRepeated { job: "job.steady-heat" });
    assert!(summary.from_source().is_err());
}
