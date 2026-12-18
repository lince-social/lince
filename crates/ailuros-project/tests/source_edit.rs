//! `Edit::Source`: the whole new text of one existing source member, as an editor of text saves
//! it, published as one guarded journal edit: previewed, applied, undone, redone, saved and
//! reopened. A missing member, a derived one, the scene's own file, a file its family refuses
//! and an edit that changes no byte are refused by name, with nothing changed.
//!
//! The expected bytes are the ones the test types; the archive is read back through a fresh
//! session opened from the saved bytes.

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use tempfile::tempdir;

const MAIN: &str = "firmware/c3/src/main.rs";
const BEFORE: &[u8] = b"#![no_std]\nfn main() {}\n";
const AFTER: &[u8] = b"#![no_std]\n// Blink the lamp.\nfn main() {}\n";

fn source(path: &str, bytes: &[u8]) -> Edit {
    Edit::Source {
        path: path.to_owned(),
        bytes: bytes.to_vec(),
    }
}

fn refusal(session: &Session, edit: Edit) -> String {
    match session.preview(&edit) {
        Err(Error::Refused(why)) => why,
        Err(Error::Unsupported { what, reason }) => format!("{what}: {reason}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_whole_source_edit_is_one_guarded_undoable_edit() {
    let (mut session, _) = Session::new_project("Lamp", Seed::Sheet).expect("a project");
    session
        .stage_source(MAIN, BEFORE.to_vec(), Role::Source)
        .expect("the firmware source stages");

    // Previewed: exactly the one member, nothing staged yet.
    let generation = session.generation();
    let preview = session.preview(&source(MAIN, AFTER)).expect("it previews");
    assert_eq!(preview.sources, vec![MAIN.to_owned()]);
    assert_eq!(session.bytes_of(MAIN), Some(BEFORE));

    // Applied as one guarded edit.
    session.apply(preview).expect("it applies");
    assert_eq!(session.generation(), generation.next());
    assert_eq!(session.bytes_of(MAIN), Some(AFTER));
    assert_eq!(session.sources()[MAIN].role, Role::Source);

    // Undone and redone.
    session.undo().expect("undo");
    assert_eq!(session.bytes_of(MAIN), Some(BEFORE));
    session.redo().expect("redo");
    assert_eq!(session.bytes_of(MAIN), Some(AFTER));

    // Refused by name, with nothing changed.
    let generation = session.generation();
    let why = refusal(&session, source("firmware/c3/src/absent.rs", AFTER));
    assert!(why.contains("not a member of this revision"), "{why}");
    let why = refusal(&session, source(MAIN, AFTER));
    assert!(why.contains("unchanged"), "{why}");
    let why = refusal(&session, source("notes/readme.txt", AFTER));
    assert!(why.contains("eleven version 1 directories"), "{why}");
    let why = refusal(&session, source("assembly/scene.json", b"{}"));
    assert!(why.contains("written from the design itself"), "{why}");
    session
        .stage_derived(
            "firmware/c3/target/image.bin",
            b"\x7fimage".to_vec(),
            vec![MAIN.to_owned()],
            "cargo 1.92".to_owned(),
        )
        .expect("a derived member stages");
    let why = refusal(&session, source("firmware/c3/target/image.bin", b"other"));
    assert!(why.contains("derived from other members"), "{why}");
    let sheet = session
        .sources()
        .keys()
        .find(|path| path.ends_with(".kicad_sch"))
        .expect("the blank sheet")
        .clone();
    let why = refusal(&session, source(&sheet, b"(kicad_pcb (version 20250114))"));
    assert!(why.contains(&sheet), "the family refuses bytes it cannot read: {why}");
    assert_eq!(session.generation(), generation);

    // Saved and reopened: the edited text travels.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Lamp.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(reopened.bytes_of(MAIN), Some(AFTER));
}
