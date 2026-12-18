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
    "/../../institute/trails/ailuros/examples/Divider-study.ailuros"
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
