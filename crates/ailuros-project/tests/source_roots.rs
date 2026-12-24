//! Authoring.lingua: the journal ties each accepted scene revision to the exact bytes of every
//! project source beside it. A KiCad edit is translated into its single set of project sources
//! before it is published, and those bytes enter the journal in the same record as the edit; an
//! undo puts the earlier bytes back in the same way. Derived members are caches: they are never
//! journal sources, and a reopened snapshot rebuilds them from its own sources. An experiment
//! result keeps the frozen read set it ran on, and saving rechecks it: the result that read the
//! edited sheet is named stale, the one that read the untouched board is not.
//!
//! The expected bytes are the ones the session itself stages, and the expected stale set follows
//! from which file each result read; nothing here is computed the way the code computes it.

use std::collections::BTreeMap;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Prepared, Session};
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::sheet::SheetFile;
use tempfile::tempdir;

const STUDY_ARCHIVE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
);
const BOARD_PATH: &str = "electronics/divider.kicad_pcb";
const SHEET_PATH: &str = "electronics/divider.kicad_sch";

/// Every staged member that is not derived, with its bytes: what the journal must hold.
fn sources_of(session: &Session) -> BTreeMap<String, Vec<u8>> {
    session
        .sources()
        .iter()
        .filter(|(_, staged)| staged.role != Role::Derived)
        .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
        .collect()
}

fn read_of(session: &Session, path: &str) -> BTreeMap<String, String> {
    let digest = session
        .read_set()
        .get(path)
        .unwrap_or_else(|| panic!("{path} is staged"))
        .clone();
    BTreeMap::from([(path.to_owned(), digest)])
}

#[test]
fn a_kicad_edit_publishes_its_sources_with_the_scene_and_saving_rechecks_frozen_reads() {
    let mut archive =
        Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");

    // Opened: the journal holds exactly the snapshot's sources, and no derived cache.
    let opened = sources_of(&session);
    assert!(opened.contains_key(SHEET_PATH) && opened.contains_key(BOARD_PATH));
    assert!(
        session.sources().values().any(|staged| staged.role == Role::Derived),
        "the study carries derived members, so leaving them out is tested"
    );
    assert_eq!(session.journal_sources().expect("the journal reads"), opened);

    // Two experiment results, each frozen on the file it read.
    let on_sheet = session
        .track_result("ideal-sheet", read_of(&session, SHEET_PATH))
        .expect("tracked");
    let on_board = session
        .track_result("copper-check", read_of(&session, BOARD_PATH))
        .expect("tracked");
    assert!(session.stale_evidence().is_empty(), "nothing moved yet");

    // A KiCad edit: R2's value on the sheet.
    let sheet = SheetFile::parse(
        "divider.kicad_sch",
        session.bytes_of(SHEET_PATH).expect("the sheet is staged"),
    )
    .expect("the sheet parses");
    let r2 = sheet.symbol_by_reference("R2").expect("R2").uuid.clone();
    let preview = session
        .preview(&Edit::Sheet(KicadEdit {
            file: "divider.kicad_sch".to_owned(),
            target: Target::SymbolProperty {
                uuid: r2,
                key: "Value".to_owned(),
            },
            change: Change::SetProperty {
                value: "2k2".to_owned(),
            },
        }))
        .expect("the value edit previews");
    assert_eq!(
        preview.sources,
        vec![SHEET_PATH.to_owned()],
        "one KiCad edit is one set of project sources: the sheet alone"
    );
    session.apply(preview).expect("the value edit applies");

    // The journal took the new sheet bytes with the edit; every other source is as opened.
    let edited = sources_of(&session);
    assert_ne!(edited[SHEET_PATH], opened[SHEET_PATH], "the sheet changed");
    assert!(
        String::from_utf8_lossy(&edited[SHEET_PATH]).contains("2k2"),
        "the staged sheet carries the new value"
    );
    let journal = session.journal_sources().expect("the journal reads");
    assert_eq!(journal, edited, "the journal holds the edited sheet");
    for (path, bytes) in &opened {
        if path != SHEET_PATH {
            assert_eq!(&journal[path], bytes, "{path} is untouched");
        }
    }

    // An undo publishes the earlier bytes the same way, and a redo the edited ones.
    session.undo().expect("it undoes");
    assert_eq!(session.journal_sources().expect("the journal reads"), opened);
    session.redo().expect("it redoes");
    assert_eq!(session.journal_sources().expect("the journal reads"), edited);

    // Saving rechecks each frozen read: the sheet result is stale, the board result is not.
    let scratch = tempdir().expect("a scratch directory");
    let saved = scratch.path().join("Divider.ailuros");
    let stale = match session
        .prepare_revision(&saved, Expectation::absent())
        .expect("the save is prepared")
    {
        Prepared::Written { stale, .. } => stale,
        other => panic!("expected a written snapshot, got {other:?}"),
    };
    assert!(stale.contains(&on_sheet), "the sheet result is stale: {stale:?}");
    assert!(!stale.contains(&on_board), "the board result is current: {stale:?}");
    // Whatever the save staged (the scene, re-encoded), the journal holds what was saved.
    let saving = sources_of(&session);
    let moved: Vec<&String> = saving
        .iter()
        .filter(|(path, bytes)| opened.get(*path) != Some(*bytes))
        .map(|(path, _)| path)
        .collect();
    // Anything else named is a derived member of the study made from a file that moved.
    let from_moved: Vec<ObjectRef> = session
        .sources()
        .iter()
        .filter(|(_, staged)| {
            staged.role == Role::Derived && staged.inputs.iter().any(|input| moved.contains(&input))
        })
        .map(|(path, _)| {
            ObjectRef::new(
                session.project().clone(),
                Vec::new(),
                Discipline::Experiments,
                ObjectKey::Experiment { id: path.clone() },
            )
            .expect("complete")
        })
        .collect();
    for result in &stale {
        assert!(
            *result == on_sheet || from_moved.contains(result),
            "{result} read nothing that changed"
        );
    }
    assert_eq!(saving[SHEET_PATH], edited[SHEET_PATH]);
    assert_eq!(
        session.journal_sources().expect("the journal reads"),
        saving,
        "the saved sources are the journal's"
    );

    // Reopened, the journal starts from the saved sources and every derived cache is rebuilt
    // from them: none of them is stale.
    let mut archive = Archive::open_path(&saved).expect("the saved revision opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(sources_of(&reopened), saving);
    assert_eq!(reopened.journal_sources().expect("the journal reads"), saving);
    assert!(
        reopened.stale_evidence().is_empty(),
        "caches rebuilt from the snapshot's own sources are current: {:?}",
        reopened.stale_evidence()
    );
}
