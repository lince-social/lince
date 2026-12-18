//! 02-interfaces.lingua and Package.lingua: the assembly's port bindings go through the journal.
//!
//! "Keep the single-contact `assembly/bindings.json` example readable. For several contacts, save
//! additional binding records under `assembly/bindings/` with one record per occurrence and port.
//! Resolve by that pair and reject duplicates or conflicting associations."
//!
//! The expected records are read back here with the version 1 readers, from the bytes the session
//! staged and from a saved archive reopened from disk; the expected file names follow from the
//! occurrence and port each record names.

use std::collections::BTreeMap;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::bindings::{self, Association, Binding, Bindings, Change, Side};
use lince_ailuros_project::objects::Discipline;
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use tempfile::tempdir;

const ONE: &str = "assembly/bindings.json";
const SHEET_PATH: &str = "/9a510d2b-744a-40a6-aaeb-000000000001";
const SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000002";

fn define(occurrence: &str, port: &str) -> Change {
    Change::Define {
        occurrence: occurrence.to_owned(),
        port: port.to_owned(),
    }
}

fn bind_sheet(port: &str, pin: &str) -> Change {
    Change::Bind {
        occurrence: "head-test".to_owned(),
        port: port.to_owned(),
        to: Association::Sheet {
            sheet_path: SHEET_PATH.to_owned(),
            symbol_uuid: SYMBOL.to_owned(),
            pin: pin.to_owned(),
        },
    }
}

/// Preview and publish one edit; the sources it restaged.
fn publish(session: &mut Session, edit: Edit) -> Vec<String> {
    let preview = session.preview(&edit).expect("the binding edit previews");
    let sources = preview.sources.clone();
    session.apply(preview).expect("the binding edit publishes");
    sources
}

/// Every record the session holds, read with the version 1 readers: the single file, then the
/// directory, into one set that refuses a pair held twice.
fn records(session: &Session) -> Bindings {
    let mut set = Bindings::read_one(session.bytes_of(ONE).expect("the single file"))
        .expect("the single file holds one record");
    let dir: BTreeMap<String, Vec<u8>> = session
        .sources()
        .iter()
        .filter(|(path, _)| path.starts_with("assembly/bindings/"))
        .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
        .collect();
    for record in Bindings::read_dir(&dir).expect("the directory reads").records() {
        set.insert(record.clone()).expect("no pair is held twice");
    }
    set
}

#[test]
fn several_contacts_are_one_record_per_occurrence_and_port() {
    let (mut session, _) = Session::new_project("Head", Seed::Assembly).expect("a project");
    session.install_writer(Discipline::Assembly, bindings::writer);
    let seed = session.bytes_of(ONE).expect("the seed").to_vec();

    // The first record replaces the empty seed in the single-contact file. Defining and binding
    // it in one edit composes both changes of that one file.
    assert_eq!(
        publish(
            &mut session,
            Edit::Batch(vec![
                Edit::Binding(define("head-test", "sense")),
                Edit::Binding(bind_sheet("sense", "2")),
            ])
        ),
        vec![ONE.to_owned()]
    );
    assert_ne!(session.bytes_of(ONE), Some(seed.as_slice()));
    let single = session.bytes_of(ONE).expect("the single file").to_vec();
    let mut expected = Binding::new("head-test", "sense");
    expected.sheet_path = Some(SHEET_PATH.to_owned());
    expected.symbol_uuid = Some(SYMBOL.to_owned());
    expected.pin = Some("2".to_owned());
    assert_eq!(Binding::read(&single).expect("it reads"), expected);

    // A second contact gets its own file; the single file is not touched.
    assert_eq!(
        publish(&mut session, Edit::Binding(define("head-test", "supply"))),
        vec!["assembly/bindings/head-test.supply.json".to_owned()]
    );
    assert_eq!(session.bytes_of(ONE), Some(single.as_slice()));

    // A name that could leave the directory is kept inside it.
    assert_eq!(
        publish(&mut session, Edit::Binding(define("head-test", "../escape"))),
        vec!["assembly/bindings/head-test.___escape.json".to_owned()]
    );

    // A renamed port keeps its file: the pair inside the record is the identity.
    assert_eq!(
        publish(
            &mut session,
            Edit::Binding(Change::Rename {
                occurrence: "head-test".to_owned(),
                from: "supply".to_owned(),
                to: "supply-main".to_owned(),
            })
        ),
        vec!["assembly/bindings/head-test.supply.json".to_owned()]
    );
    let renamed = Binding::read(
        session
            .bytes_of("assembly/bindings/head-test.supply.json")
            .expect("the file stays"),
    )
    .expect("it reads");
    assert_eq!(renamed.port, "supply-main");

    // The old name, defined again, cannot take the renamed record's file.
    assert_eq!(
        publish(&mut session, Edit::Binding(define("head-test", "supply"))),
        vec!["assembly/bindings/head-test.supply-2.json".to_owned()]
    );

    // Two contacts in one edit: both files, one publication, one undo.
    let generation = session.generation();
    let before = records(&session);
    assert_eq!(
        publish(
            &mut session,
            Edit::Batch(vec![
                Edit::Binding(define("head-test", "ground")),
                Edit::Binding(Change::Unbind {
                    occurrence: "head-test".to_owned(),
                    port: "sense".to_owned(),
                    what: Side::Sheet,
                }),
            ])
        ),
        vec![
            ONE.to_owned(),
            "assembly/bindings/head-test.ground.json".to_owned()
        ]
    );
    assert_eq!(session.generation().0, generation.0 + 1);
    session.undo().expect("the two-contact edit is undone");
    assert_eq!(records(&session), before);
    session.redo().expect("and redone");

    // A pair defined twice is refused and changes nothing.
    let held = records(&session);
    assert!(session
        .preview(&Edit::Binding(define("head-test", "ground")))
        .is_err());
    assert_eq!(records(&session), held);
    let ports: Vec<&str> = held.records().map(|r| r.port.as_str()).collect();
    assert_eq!(
        ports,
        vec!["../escape", "ground", "sense", "supply", "supply-main"]
    );

    // Saved and reopened from disk, every record is back, in the same files.
    let scratch = tempdir().expect("a scratch directory");
    let path = scratch.path().join("Head.ailuros");
    let saved = session
        .save_revision(&path, Expectation::absent())
        .expect("the save runs");
    assert!(
        matches!(saved, SaveOutcome::Saved { .. }),
        "the project saves: {saved:?}"
    );
    let mut archive = Archive::open_path(&path).expect("the saved file opens");
    let (mut reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(records(&reopened), held);
    reopened.install_writer(Discipline::Assembly, bindings::writer);
    assert_eq!(
        publish(&mut reopened, Edit::Binding(bind_sheet("supply-main", "1"))),
        vec!["assembly/bindings/head-test.supply.json".to_owned()],
        "a reopened record is written back to the file it came from"
    );
}

#[test]
fn a_pair_held_in_two_files_is_refused_by_name() {
    let (mut session, _) = Session::new_project("Head", Seed::Assembly).expect("a project");
    session.install_writer(Discipline::Assembly, bindings::writer);
    publish(&mut session, Edit::Binding(define("head-test", "sense")));
    let copy = session.bytes_of(ONE).expect("the record").to_vec();
    session
        .stage_source("assembly/bindings/copy.json", copy, Role::Source)
        .expect("a second file stages");
    match session.preview(&Edit::Binding(define("head-test", "supply"))) {
        Err(Error::Package(why)) => assert!(
            why.contains("assembly/bindings/copy.json") && why.contains("duplicate"),
            "the second file is named: {why}"
        ),
        other => panic!("a pair held twice is refused, got {other:?}"),
    }
}
