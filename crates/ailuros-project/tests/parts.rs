//! Kept supplier parts (`crate::parts`, 09): a part taken from the catalogue is kept in the
//! project as its pinned closure, its fork state and its 3D and SPICE files, each created through
//! `Edit::Source`, validated, undone, saved and reopened.
//!
//! The part is the parts fixture's red LED (`Diodes`/`LED-RED-0603`), fetched from a catalogue
//! built in a scratch directory. The attached files are the fixture's own files, read from
//! `fixture::FILES` (`crates/ecad/tests/support/parts.rs`), not from the closure under test.

#[path = "../../ecad/tests/support/parts.rs"]
mod fixture;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::parts;
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_ecad::catalogue::{ArtifactKind, Catalogue, Fork, Package};
use tempfile::tempdir;

const FOLDER: &str = "electronics/parts/Diodes/LED-RED-0603/";

/// The fixture's red LED, fetched and packed as a kept closure.
fn kept_led() -> Package {
    let dir = tempdir().expect("a scratch directory");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime for the catalogue");
    runtime.block_on(async {
        fixture::build(dir.path()).await.expect("the parts fixture builds");
        let mut catalogue = Catalogue::open(
            &dir.path().join("parts.kicad_dbl"),
            fixture::profile().expect("the fixture profile"),
            fixture::roots(dir.path()),
        )
        .await
        .expect("the catalogue opens");
        let fetched = catalogue
            .fetch("Diodes", "LED-RED-0603")
            .await
            .expect("the LED fetches");
        catalogue.close().await.expect("the catalogue closes");
        fetched.package()
    })
}

/// One of the parts fixture's own files, by its path under the fixture.
fn fixture_file(path: &str) -> Vec<u8> {
    fixture::FILES
        .iter()
        .find(|(at, _)| *at == path)
        .map(|(_, text)| text.as_bytes().to_vec())
        .unwrap_or_else(|| panic!("the fixture has {path}"))
}

fn source(path: &str, bytes: &[u8]) -> Edit {
    Edit::Source {
        path: path.to_owned(),
        bytes: bytes.to_vec(),
    }
}

fn apply(session: &mut Session, edit: Edit) {
    let preview = session.preview(&edit).expect("it previews");
    session.apply(preview).expect("it applies");
}

/// Why the session refuses `edit`, whichever error names it.
fn refusal(session: &Session, edit: Edit) -> String {
    match session.preview(&edit) {
        Err(why) => why.to_string(),
        Ok(_) => panic!("expected a refusal"),
    }
}

#[test]
fn a_kept_part_is_created_validated_undone_saved_and_reopened() {
    let package = kept_led();
    let model = fixture_file("3dmodels/Lince_Round.3dshapes/LED_0603_Round.wrl");
    let spice = fixture_file("spice/LED_Red.lib");
    // The closure packs the very files the fixture holds, so they are the ones it vouches for.
    assert!(package.file(ArtifactKind::Model3d).is_some(), "the LED keeps its 3D model");
    assert!(package.file(ArtifactKind::Simulation).is_some(), "and its SPICE model");
    let closure = package.save().expect("the closure saves");
    let fork = Fork::new(package.clone())
        .expect("the LED pins")
        .save()
        .expect("the fork saves");
    let closure_path = format!("{FOLDER}closure.json");
    let fork_path = format!("{FOLDER}fork.json");
    let model_path = format!("{FOLDER}LED_0603_Round.wrl");
    let spice_path = format!("{FOLDER}LED_Red.lib");

    let (mut session, _) = Session::new_project("Lamp", Seed::Sheet).expect("a project");

    // A model with no kept part beside it is refused: nothing vouches for it yet.
    let why = refusal(&session, source(&model_path, &model));
    assert!(why.contains("no kept part holds it"), "{why}");

    // The closure, then its two files, each one guarded edit; the fork joins as one batch.
    apply(&mut session, source(&closure_path, &closure));
    apply(&mut session, source(&model_path, &model));
    apply(&mut session, source(&spice_path, &spice));
    for path in [&closure_path, &model_path, &spice_path] {
        assert_eq!(session.sources()[path.as_str()].role, Role::Source, "{path}");
    }
    let generation = session.generation();
    apply(&mut session, Edit::Batch(vec![source(&fork_path, &fork)]));
    assert_eq!(session.generation(), generation.next());

    // Undo removes the created fork; redo keeps it again.
    session.undo().expect("undo");
    assert!(!session.sources().contains_key(&fork_path), "undo removed the fork");
    session.redo().expect("redo");
    assert_eq!(session.bytes_of(&fork_path), Some(fork.as_slice()));

    // Refused by name, with nothing changed.
    let generation = session.generation();
    let other_model = b"#VRML V2.0 utf8\nShape { geometry Box { size 1 1 1 } }\n";
    let why = refusal(&session, source(&format!("{FOLDER}Other.wrl"), other_model));
    assert!(why.contains("is not a 3D model its kept part packs"), "{why}");
    let why = refusal(&session, source(&format!("{FOLDER}Body.step"), b"solid body\n"));
    assert!(why.contains("is not STEP"), "{why}");
    let why = refusal(&session, source(&format!("{FOLDER}Other.lib"), b"* only a comment\n"));
    assert!(why.contains("is not a SPICE model"), "{why}");
    let why = refusal(
        &session,
        source("electronics/parts/Diodes/LED-BLUE-0603/closure.json", &closure),
    );
    assert!(
        why.contains("holds Diodes LED-RED-0603 from the catalogue, not the Diodes LED-BLUE-0603"),
        "{why}"
    );
    let why = refusal(&session, source("electronics/parts/Diodes/closure.json", &closure));
    assert!(why.contains("one folder per catalogue row"), "{why}");
    let why = refusal(&session, source(&format!("{FOLDER}../closure.json"), &closure));
    assert!(!why.is_empty(), "a path that climbs out of its folder is refused");
    let why = refusal(&session, source(&format!("{FOLDER}notes.txt"), b"kept\n"));
    assert!(why.contains("no source family claims the path"), "{why}");
    // A closure whose packed file no longer matches its recorded hash.
    let mut tampered = package.clone();
    tampered.files[0].bytes.push(b'\n');
    let tampered = tampered.save().expect("the tampered closure still serializes");
    let why = refusal(&session, source(&closure_path, &tampered));
    assert!(why.contains(&closure_path), "{why}");
    assert_eq!(session.generation(), generation);

    // Saved and reopened: every member travels as a source and still reads.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Lamp.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    for (path, expected) in [
        (&closure_path, &closure),
        (&fork_path, &fork),
        (&model_path, &model),
        (&spice_path, &spice),
    ] {
        assert_eq!(reopened.bytes_of(path), Some(expected.as_slice()), "{path}");
        assert_eq!(reopened.sources()[path.as_str()].role, Role::Source, "{path}");
    }
    let pinned = parts::pinned(&fork_path, reopened.bytes_of(&fork_path).expect("the fork"))
        .expect("the reopened fork reads");
    assert_eq!(
        (pinned.entry.library.as_str(), pinned.entry.key.as_str()),
        ("Diodes", "LED-RED-0603")
    );
}

/// 09 line 45: each change of a kept part asks only for what it reaches.
#[test]
fn each_change_of_a_kept_part_asks_only_for_its_own_checks() {
    use lince_ailuros_project::parts::{Consequence, consequences};
    use std::collections::BTreeMap;
    let base: BTreeMap<&'static str, String> = [
        (ArtifactKind::Symbol.name(), "s".to_owned()),
        (ArtifactKind::Footprint.name(), "f".to_owned()),
        (ArtifactKind::Model3d.name(), "m".to_owned()),
        (ArtifactKind::Simulation.name(), "x".to_owned()),
    ]
    .into();
    assert!(consequences(&base, &base).is_empty());
    let with = |kind: ArtifactKind| {
        let mut changed = base.clone();
        changed.insert(kind.name(), "new".to_owned());
        consequences(&base, &changed)
            .into_iter()
            .map(|(c, _)| c)
            .collect::<Vec<_>>()
    };
    assert_eq!(with(ArtifactKind::Footprint), [Consequence::Fit, Consequence::Routing]);
    assert_eq!(with(ArtifactKind::Model3d), [Consequence::Fit]);
    assert_eq!(with(ArtifactKind::Simulation), [Consequence::Predictions]);
    assert!(with(ArtifactKind::Symbol).is_empty(), "the electrical rules recheck the symbol");
    // A model that goes missing is a change too.
    let mut dropped = base.clone();
    dropped.remove(ArtifactKind::Simulation.name());
    assert_eq!(consequences(&base, &dropped)[0].0, Consequence::Predictions);
}

/// Openness line 87: a kept supplier part is named as purchased however editable the board, and
/// as opaque when its pinned closure packs no simulation model; substituting the closure is
/// checked again on the next reading.
#[test]
fn a_kept_part_is_named_purchased_and_opaque_without_its_model() {
    let package = kept_led();
    let closure_path = format!("{FOLDER}closure.json");
    let (mut session, _) = Session::new_project("Lamp", Seed::Sheet).expect("a project");
    assert!(session.purchased_parts().is_empty(), "a blank sheet buys nothing");

    apply(
        &mut session,
        source(&closure_path, &package.save().expect("the closure saves")),
    );
    let parts = session.purchased_parts();
    assert_eq!(parts.len(), 1, "{parts:?}");
    assert_eq!((parts[0].library.as_str(), parts[0].key.as_str()), ("Diodes", "LED-RED-0603"));
    assert_eq!(parts[0].revision, package.catalogue_revision);
    assert_eq!(parts[0].opaque, None, "its SPICE model is kept");
    assert!(parts[0].line().contains("purchased"), "{}", parts[0].line());

    // The same part, substituted by a closure that packs no simulation model.
    let mut unmodelled = package.clone();
    unmodelled
        .files
        .retain(|file| file.kind != ArtifactKind::Simulation);
    apply(
        &mut session,
        source(&closure_path, &unmodelled.save().expect("the closure saves")),
    );
    let parts = session.purchased_parts();
    assert_eq!(parts.len(), 1);
    let why = parts[0].opaque.as_deref().expect("it is opaque now");
    assert!(why.contains("no simulation model"), "{why}");
    assert!(parts[0].line().contains("purchased and opaque"), "{}", parts[0].line());
}
