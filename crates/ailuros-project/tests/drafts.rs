//! Authoring.lingua: a recoverable local draft is the session's home, never the saved file. After
//! a crash between writing a snapshot and adopting it, the home comes back with its unsaved edit,
//! refuses to save again until the destination's digest is reconciled with the pending receipt,
//! and then saves. The exported revision is tracked apart from the journal head. An earlier
//! snapshot is exported explicitly as its own archive, byte for byte, and a damaged blob names the
//! revision it damages. A transferred file reopens with neither the journal nor its caches.
//!
//! The expected bytes are the archive members read straight from the published study and the
//! bytes this test staged; the expected dropped caches follow from the inputs the study declares.

use std::collections::BTreeMap;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::Error;
use lince_ailuros_project::session::{Edit, Prepared, Reconciled, SaveOutcome, Session};
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::sheet::SheetFile;
use tempfile::tempdir;

const STUDY_ARCHIVE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
);
const SHEET_PATH: &str = "electronics/divider.kicad_sch";

fn members(session: &Session) -> BTreeMap<String, Vec<u8>> {
    session
        .sources()
        .iter()
        .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
        .collect()
}

fn set_r2(session: &Session, value: &str) -> Edit {
    let sheet = SheetFile::parse(
        "divider.kicad_sch",
        session.bytes_of(SHEET_PATH).expect("the sheet is staged"),
    )
    .expect("the sheet parses");
    let r2 = sheet.symbol_by_reference("R2").expect("R2").uuid.clone();
    Edit::Sheet(KicadEdit {
        file: "divider.kicad_sch".to_owned(),
        target: Target::SymbolProperty {
            uuid: r2,
            key: "Value".to_owned(),
        },
        change: Change::SetProperty {
            value: value.to_owned(),
        },
    })
}

fn edit(session: &mut Session, value: &str) {
    let preview = session.preview(&set_r2(session, value)).expect("previews");
    session.apply(preview).expect("applies");
}

#[test]
fn a_crashed_save_recovers_reconciles_and_exports_earlier_snapshots() {
    let scratch = tempdir().expect("a scratch directory");
    let home = scratch.path().join("home");
    let destination = scratch.path().join("Divider.ailuros");
    let mut archive =
        Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study opens");
    let (mut session, opened) =
        Session::open_in(&home, &mut archive, Limits::DEFAULT).expect("it opens");
    let original = members(&session);
    let base = opened.base.clone().expect("the study is a saved revision");
    // The derived caches the study declares from the sheet, directly or through another cache:
    // they cannot survive its edit.
    let mut moved: Vec<String> = vec![SHEET_PATH.to_owned()];
    loop {
        let more: Vec<String> = session
            .sources()
            .iter()
            .filter(|(path, staged)| {
                staged.role == Role::Derived
                    && !moved.contains(path)
                    && staged.inputs.iter().any(|input| moved.contains(input))
            })
            .map(|(path, _)| path.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        moved.extend(more);
    }
    let mut from_sheet: Vec<String> = moved.into_iter().skip(1).collect();
    from_sheet.sort();

    // An unsaved edit, then a save written and never adopted: the process dies here.
    edit(&mut session, "2k2");
    let edited = session.bytes_of(SHEET_PATH).expect("staged").to_vec();
    let written = match session
        .prepare_revision(&destination, Expectation::absent())
        .expect("the snapshot is written")
    {
        Prepared::Written { receipt, .. } => receipt,
        other => panic!("expected a written snapshot, got {other:?}"),
    };
    assert_eq!(
        session.pending_save().and_then(|p| p.sha256.clone()),
        Some(written.sha256.clone()),
        "the digest is recorded as soon as it is known"
    );
    drop(session);
    assert!(home.join("draft.json").is_file(), "the draft outlives the process");

    // Recovered: the edit is back, the save is pending, the base did not move.
    let (mut session, recovered) = Session::recover_in(&home, Limits::DEFAULT).expect("recovers");
    assert!(recovered.notices.is_empty(), "{:?}", recovered.notices);
    assert_eq!(recovered.opened.base, Some(base.clone()));
    assert_eq!(session.bytes_of(SHEET_PATH), Some(edited.as_slice()));
    let mut dropped = recovered.dropped.clone();
    dropped.sort();
    assert_eq!(dropped, from_sheet, "only the caches made from the sheet are dropped");
    for (path, bytes) in &original {
        if path != SHEET_PATH && !from_sheet.contains(path) {
            assert_eq!(session.bytes_of(path), Some(bytes.as_slice()), "{path} came back");
        }
    }
    assert_eq!(
        recovered.pending.as_ref().map(|p| p.revision.clone()),
        Some(written.revision.clone())
    );
    let head = session.head();
    assert_eq!(head.exported, Some(base.clone()));
    assert!(head.unsaved.contains(&SHEET_PATH.to_owned()));

    // No retry before the destination's digest is reconciled with the pending receipt.
    match session.prepare_revision(&destination, Expectation::absent()) {
        Err(Error::Refused(why)) => assert!(why.contains("reconcile"), "{why}"),
        other => panic!("a retry before reconciling is refused, got {other:?}"),
    }
    assert_eq!(
        session.reconcile(&destination).expect("reconciles"),
        Reconciled::DestinationIsOurs(written.clone())
    );
    let outcome = session
        .save_revision(
            &destination,
            Expectation::at(&written.project, &written.revision),
        )
        .expect("the retry saves");
    assert!(
        !matches!(outcome, SaveOutcome::Conflicted(_)),
        "the reconciled destination is replaced: {outcome:?}"
    );
    let saved = session.exported().cloned().expect("the retry is exported");
    assert_ne!(saved, base, "the edit is in the new revision");
    assert_eq!(session.pending_save(), None, "the adopted save is no longer pending");

    // The exported revision and the journal head move apart.
    let head = session.head();
    assert_eq!(head.exported, Some(saved.clone()));
    let exported_at = head.exported_at.expect("taken at a journal position");
    assert!(head.unsaved.is_empty());
    edit(&mut session, "4k7");
    let head = session.head();
    assert!(head.journal > exported_at, "the head moved on");
    assert_eq!(session.journal_sources().unwrap()[SHEET_PATH], session.bytes_of(SHEET_PATH).unwrap());
    assert_eq!(head.exported_at, Some(exported_at), "the export did not");
    assert_eq!(head.unsaved, vec![SHEET_PATH.to_owned()]);

    // An earlier snapshot, exported explicitly as its own archive, byte for byte.
    assert_eq!(session.saved_revisions(), vec![base.clone(), saved.clone()]);
    let earlier = scratch.path().join("Divider-earlier.ailuros");
    let receipt = session
        .export_revision(&base, &earlier, Expectation::absent())
        .expect("the earlier snapshot exports");
    assert_eq!(receipt.revision, base.0);
    let mut archive = Archive::open_path(&earlier).expect("it opens");
    let (exported, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(exported.base(), Some(&base), "one archive, one snapshot: the earlier one");
    assert_eq!(members(&exported), original);

    // A damaged blob names the revision it damages, and nothing is written.
    let blob = lince_journal::model::sources::blob_hash(&original[SHEET_PATH]);
    let name: String = blob.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(home.join("chunks").join(name), b"\x09damaged").expect("damaged");
    let refused = scratch.path().join("Divider-refused.ailuros");
    match session.export_revision(&base, &refused, Expectation::absent()) {
        Err(Error::Refused(why)) => {
            assert!(why.contains(&base.0) && why.contains(SHEET_PATH), "{why}")
        }
        other => panic!("a damaged revision is refused, got {other:?}"),
    }
    assert!(!refused.exists());

    // The transferred file reopens with neither the originating journal nor its caches.
    drop(session);
    std::fs::remove_dir_all(&home).expect("the home is gone");
    let mut archive = Archive::open_path(&destination).expect("the saved file opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(reopened.bytes_of(SHEET_PATH), Some(edited.as_slice()));
    assert!(reopened.stale_results().is_empty(), "every cache is rebuilt from its sources");
}

/// A fork kept in a home of the caller's choosing stays there when the session drops, and comes
/// back from it with its link to the project and revision it was forked from. A fork in a scratch
/// home is the session's own and goes with it.
#[test]
fn a_fork_in_a_chosen_home_recovers_with_its_origin() {
    let scratch = tempdir().expect("a scratch directory");
    let mut archive =
        Archive::open_path(std::path::Path::new(STUDY_ARCHIVE)).expect("the study opens");
    let (source, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let base = source.base().cloned().expect("the study is a saved revision");
    let origin = (source.project().clone(), base);

    let home = scratch.path().join("Divider-copy");
    let mut fork = source.fork_in(&home, "Divider-copy").expect("it forks");
    assert_eq!(fork.origin(), Some(&origin));
    edit(&mut fork, "2k2");
    let edited = fork.bytes_of(SHEET_PATH).expect("staged").to_vec();
    drop(fork);
    assert!(home.join("draft.json").is_file(), "the chosen home stays");

    let (recovered, _) = Session::recover_in(&home, Limits::DEFAULT).expect("it recovers");
    assert_eq!(recovered.project().0, "Divider-copy");
    assert_eq!(recovered.origin(), Some(&origin), "the link to its source comes back");
    assert_eq!(recovered.bytes_of(SHEET_PATH), Some(edited.as_slice()));

    let owned = source.fork("Divider-other").expect("it forks");
    assert_eq!(owned.origin(), Some(&origin));
    let its_home = owned.home().to_path_buf();
    assert!(its_home.join("draft.json").is_file());
    drop(owned);
    assert!(!its_home.exists(), "a scratch fork's home goes with it");
}
