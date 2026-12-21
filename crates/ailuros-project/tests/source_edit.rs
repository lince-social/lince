//! `Edit::Source`: the whole new text of one existing source member, as an editor of text saves
//! it, published as one guarded journal edit: previewed, applied, undone, redone, saved and
//! reopened. A missing member, a derived one, the scene's own file, a file its family refuses
//! and an edit that changes no byte are refused by name, with nothing changed.
//!
//! A new member is created the same way only where a registered family claims its path and
//! reads its bytes, and undo removes it again; an unclaimed path is refused.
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
fn unfamiliar_text_is_read_only_even_inside_an_otherwise_writable_batch() {
    let (mut s, _) = Session::new_project("Archive", Seed::Sheet).unwrap();
    let note = "assembly/A · note.txt";
    s.stage_source(note, b"retained bytes\n".to_vec(), Role::Source).unwrap();
    s.stage_source(MAIN, BEFORE.to_vec(), Role::Source).unwrap();
    let start = s.generation();
    let change = source(note, b"new text");
    assert!(refusal(&s, change.clone()).contains(note));
    assert!(refusal(&s, Edit::Batch(vec![source(MAIN, AFTER), change])).contains(note));
    assert!(s.preview(&source(MAIN, b"\0\xff")).is_err());
    assert_eq!(s.generation(), start);
    assert_eq!(s.bytes_of(MAIN), Some(BEFORE));
    assert_eq!(s.bytes_of(note), Some(b"retained bytes\n".as_slice()));
    let change = s.preview(&source(MAIN, AFTER)).unwrap();
    s.apply(change).unwrap();
    assert_eq!(s.bytes_of(note), Some(b"retained bytes\n".as_slice()));
}

#[test]
fn a_pin_edit_rejects_unknown_schemas_and_invalid_pairs_atomically() {
    const PINS: &str = "firmware/c3/pins.json";
    let (mut session, _) = Session::new_project("Pin assignments", Seed::Sheet).unwrap();
    let old = r#"{"schema":"lince.pin-bindings/1","by_signal":{"sensor":{"gpio":3,"role":"analog","net":null},"indicator":{"gpio":8,"role":"output","net":null}}}"#;
    let new = old.replace("\"gpio\":8", "\"gpio\":9");
    session.stage_source(MAIN, BEFORE.to_vec(), Role::Source).unwrap();
    session.stage_source(PINS, old.as_bytes().to_vec(), Role::Source).unwrap();
    let edit = |pins: &str| Edit::Batch(vec![source(MAIN, AFTER), source(PINS, pins.as_bytes())]);
    for bad in [
        old.replace("/1", "/2"),
        old.replace("\"gpio\":8", "\"gpio\":3"),
        old.replace("\"gpio\":8", "\"gpio\":11"),
        old.replace("\"gpio\":3", "\"gpio\":7"),
        old.replace("\"net\":null", "\"extra\":true"),
        old.replace("output", "mystery"),
    ] {
        assert!(refusal(&session, edit(&bad)).contains(PINS));
        assert_eq!(session.bytes_of(PINS), Some(old.as_bytes()));
        assert_eq!(session.bytes_of(MAIN), Some(BEFORE));
    }
    let accepted = session.preview(&edit(&new)).unwrap();
    session.apply(accepted).unwrap();
    assert_eq!(session.bytes_of(PINS), Some(new.as_bytes()));
    assert_eq!(session.bytes_of(MAIN), Some(AFTER));
    session.undo().unwrap();
    assert_eq!(session.bytes_of(PINS), Some(old.as_bytes()));
    assert_eq!(session.bytes_of(MAIN), Some(BEFORE));
    let unknown = "firmware/c3/data/pins.json";
    session.stage_source(unknown, old.as_bytes().to_vec(), Role::Source).unwrap();
    assert!(refusal(&session, source(unknown, new.as_bytes())).contains(unknown));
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

const BEHAVIOR: &str = "experiments/lamp-behavior.json";
const MODEL: &[u8] = b"{\n  \"schema\": \"ailuros.behavior/1\",\n  \"id\": \"lamp-behavior\"\n}\n";

#[test]
fn a_claimed_new_member_is_created_and_undo_removes_it() {
    let (mut session, _) = Session::new_project("Lamp", Seed::Sheet).expect("a project");
    assert!(!session.sources().contains_key(BEHAVIOR), "the member is new");
    let members = session.sources().len();

    // Previewed: the one new member, and nothing staged yet.
    let generation = session.generation();
    let preview = session.preview(&source(BEHAVIOR, MODEL)).expect("it previews");
    assert_eq!(preview.sources, vec![BEHAVIOR.to_owned()]);
    assert!(!session.sources().contains_key(BEHAVIOR));

    // Applied as one guarded edit: one more member, a source, with exactly the typed bytes.
    session.apply(preview).expect("it applies");
    assert_eq!(session.generation(), generation.next());
    assert_eq!(session.bytes_of(BEHAVIOR), Some(MODEL));
    assert_eq!(session.sources()[BEHAVIOR].role, Role::Source);
    assert_eq!(session.sources().len(), members + 1);

    // Undo removes the created member; redo creates it again.
    session.undo().expect("undo");
    assert!(!session.sources().contains_key(BEHAVIOR), "undo removed it");
    assert_eq!(session.sources().len(), members);
    session.redo().expect("redo");
    assert_eq!(session.bytes_of(BEHAVIOR), Some(MODEL));

    // Refused by name, with nothing changed: a path no family claims, one outside the package's
    // normal form, the scene's own file, bytes the family cannot read and a version it does not
    // write.
    let generation = session.generation();
    let why = refusal(&session, source("firmware/c3/src/new.rs", b"fn main() {}\n"));
    assert!(why.contains("no source family claims the path"), "{why}");
    assert!(why.contains("not a member of this revision"), "{why}");
    assert!(
        matches!(
            session.preview(&source("experiments/../escape.json", MODEL)),
            Err(Error::Package(_))
        ),
        "a path that leaves its directory is refused"
    );
    let why = refusal(&session, source("assembly/scene.json", b"{}"));
    assert!(why.contains("written from the design itself"), "{why}");
    let why = refusal(&session, source("experiments/plain.json", b"{\"id\": \"plain\"}"));
    assert!(why.contains("declares no schema"), "{why}");
    let why = refusal(&session, source("experiments/plain.json", b"[1, 2]"));
    assert!(why.contains("not a JSON object"), "{why}");
    let newer = b"{\"schema\": \"ailuros.behavior/2\", \"id\": \"later\"}";
    let why = refusal(&session, source("experiments/later.json", newer));
    assert!(why.contains("not a version this build writes"), "{why}");
    assert_eq!(session.generation(), generation);
    assert!(!session.sources().contains_key("firmware/c3/src/new.rs"));
    assert!(!session.sources().contains_key("experiments/plain.json"));
    assert!(!session.sources().contains_key("experiments/later.json"));

    // Saved and reopened: the created member travels as a source.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Lamp.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(reopened.bytes_of(BEHAVIOR), Some(MODEL));
    assert_eq!(reopened.sources()[BEHAVIOR].role, Role::Source);
}

#[test]
fn a_preview_or_history_entry_never_replaces_an_import_made_since() {
    let (mut s, _) = Session::new_project("Lamp", Seed::Sheet).unwrap();
    let change = source(BEHAVIOR, MODEL);
    let imported = br#"{"schema":"ailuros.behavior/1","id":"from-supplier"}"#;
    let first = s.preview(&change).unwrap();
    s.stage_source(BEHAVIOR, imported.to_vec(), Role::Source).unwrap();
    assert!(s.apply(first).is_err());
    assert_eq!(s.bytes_of(BEHAVIOR), Some(imported.as_slice()));

    s.unstage_source(BEHAVIOR).unwrap();
    let current = s.preview(&change).unwrap();
    s.apply(current).unwrap();
    s.stage_source(BEHAVIOR, imported.to_vec(), Role::Source).unwrap();
    assert!(s.undo().is_err());
    assert_eq!(s.bytes_of(BEHAVIOR), Some(imported.as_slice()));
    s.stage_source(BEHAVIOR, MODEL.to_vec(), Role::Source).unwrap();
    s.undo().unwrap();
    assert!(s.bytes_of(BEHAVIOR).is_none());

    s.stage_source(BEHAVIOR, imported.to_vec(), Role::Source).unwrap();
    assert!(s.redo().is_err());
    assert_eq!(s.bytes_of(BEHAVIOR), Some(imported.as_slice()));
    s.unstage_source(BEHAVIOR).unwrap();
    s.redo().unwrap();
    assert_eq!(s.bytes_of(BEHAVIOR), Some(MODEL));
}
