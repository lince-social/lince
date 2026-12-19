//! A save split in two: [`Session::prepare_revision`] writes and validates the snapshot and
//! adopts nothing, and [`Session::adopt_prepared`] adopts it once the place it is published to
//! has accepted exactly those bytes.
//!
//! This is what lets the interface keep a draft whole when the destination refuses the bytes it
//! staged: the base, the exported revision and every unsaved source stay as they were. The
//! expected states are the ones a refused write must leave, stated here before anything runs.

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::session::{Expectation, Prepared, SaveOutcome, Seed, Session};
use tempfile::tempdir;

const MAIN: &str = "firmware/c3/src/main.rs";
const LATER: &str = "firmware/c3/src/later.rs";
const LAST: &str = "firmware/c3/src/last.rs";

fn written(prepared: Prepared) -> (lince_ailuros_project::session::Receipt, String) {
    match prepared {
        Prepared::Written {
            receipt, revision, ..
        } => (receipt, revision.0),
        other => panic!("expected a written snapshot, got {other:?}"),
    }
}

#[test]
fn a_prepared_snapshot_adopts_nothing_until_its_bytes_are_accepted() {
    let dir = tempdir().expect("a scratch directory");
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");

    // An accepted first save: the base every later refusal must leave in place.
    let first = match session
        .save_revision(&dir.path().join("first.ailuros"), Expectation::absent())
        .expect("the first save runs")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    assert!(session.unsaved().is_empty());

    // An edit, then a snapshot prepared in a staging place: written, valid, not adopted.
    session
        .stage_source(MAIN, b"fn main() {}\n".to_vec(), Role::Source)
        .expect("the edit stages");
    let staged = dir.path().join("staged.ailuros");
    let (refused, revision) = written(
        session
            .prepare_revision(&staged, Expectation::absent())
            .expect("the snapshot is prepared"),
    );
    assert_ne!(revision, first.0, "changed contents carry a fresh revision");
    let mut archive = Archive::open_path(&staged).expect("the staged snapshot opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("and inspects");
    assert_eq!(listed.revision.0, revision, "the staged snapshot is the prepared revision");
    assert!(listed.verified, "every member matches its declared digest");
    assert!(listed.files.iter().any(|file| file.path == MAIN));

    // The destination refuses the bytes, so nothing is adopted: the draft is whole.
    assert_eq!(session.base(), Some(&first), "the base did not move");
    assert_eq!(session.exported(), Some(&first), "nothing was exported");
    assert_eq!(session.unsaved(), vec![MAIN.to_owned()], "the edit is still unsaved");
    assert!(!session.history().iter().any(|r| r.0 == revision));

    // Prepared again for a newly granted place: the same contents carry the same revision, and
    // a receipt no preparation issued adopts nothing.
    let (accepted, again) = written(
        session
            .prepare_revision(&dir.path().join("granted.ailuros"), Expectation::absent())
            .expect("the snapshot is prepared again"),
    );
    assert_eq!(again, revision, "the same contents carry the same revision");
    assert_eq!(accepted.revision, refused.revision);
    let foreign = lince_ailuros_project::session::Receipt {
        sha256: "0".repeat(64),
        ..accepted.clone()
    };
    match session.adopt_prepared(&foreign) {
        Err(Error::Refused(why)) => assert!(why.contains("nothing was adopted"), "{why}"),
        other => panic!("a receipt no preparation issued is refused: {other:?}"),
    }
    assert_eq!(session.base(), Some(&first), "a refused adoption moves nothing");

    // An edit made while the bytes are on their way stays unsaved after the adoption.
    session
        .stage_source(LATER, b"// after the snapshot\n".to_vec(), Role::Source)
        .expect("a later edit stages");
    match session.adopt_prepared(&accepted).expect("the accepted bytes adopt") {
        SaveOutcome::Saved { receipt, revision } => {
            assert_eq!(receipt, accepted);
            assert_eq!(revision.0, again);
        }
        other => panic!("expected the prepared revision saved, got {other:?}"),
    }
    assert_eq!(session.base().map(|r| r.0.as_str()), Some(again.as_str()));
    assert_eq!(session.exported().map(|r| r.0.as_str()), Some(again.as_str()));
    assert_eq!(session.unsaved(), vec![LATER.to_owned()], "only the later edit is unsaved");
    assert!(session.history().iter().any(|r| r.0 == again));

    // Adopted once: the same receipt adopts nothing a second time.
    assert!(matches!(
        session.adopt_prepared(&accepted),
        Err(Error::Refused(_))
    ));

    // A later preparation replaces an earlier one: the earlier receipt adopts nothing.
    let (earlier, _) = written(
        session
            .prepare_revision(&dir.path().join("earlier.ailuros"), Expectation::absent())
            .expect("the later edit is prepared"),
    );
    session
        .stage_source(LAST, b"// last\n".to_vec(), Role::Source)
        .expect("one more edit stages");
    let (latest, last) = written(
        session
            .prepare_revision(&dir.path().join("latest.ailuros"), Expectation::absent())
            .expect("the last edit is prepared"),
    );
    assert_ne!(earlier, latest, "different contents, different snapshots");
    assert!(matches!(
        session.adopt_prepared(&earlier),
        Err(Error::Refused(_))
    ));
    assert_eq!(session.base().map(|r| r.0.as_str()), Some(again.as_str()));
    assert!(matches!(
        session.adopt_prepared(&latest),
        Ok(SaveOutcome::Saved { .. })
    ));
    assert_eq!(session.base().map(|r| r.0.as_str()), Some(last.as_str()));
    assert!(session.unsaved().is_empty());
}
