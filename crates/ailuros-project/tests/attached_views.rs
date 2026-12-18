//! 01-project, the native authoring route: every view attached to one session shows the selected
//! source, the revision and the save state, and all of them read one answer.
//!
//! The expected answers are not asked of the code under test. The revision, the entry and the
//! member count come from the written archive's `manifest.json`, read with the `zip` crate and
//! untyped JSON; the digest is a SHA-256 computed here over the exact bytes written. The entry a
//! new circuit opens on is the KiCad project file named after the project, as `Package.lingua`
//! sets `entry` for a new circuit.
//!
//! The interface renders exactly these answers (`driver/ailuros_project/status.rs`), and the
//! bundled case `ailuros_project_views` drives two placed views of one session through the
//! installed controls.

use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{
    Expectation, Published, Receipt, SaveOutcome, SaveState, Seed, SelectedSource, Session,
};
use lince_ailuros_project::{ProjectId, RevisionId};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

/// The root manifest of written archive bytes, read without the package reader.
fn manifest(bytes: &[u8]) -> serde_json::Value {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("a ZIP container");
    let mut text = String::new();
    archive
        .by_name("manifest.json")
        .expect("one root manifest")
        .read_to_string(&mut text)
        .expect("a UTF-8 manifest");
    serde_json::from_str(&text).expect("a JSON manifest")
}

/// Lowercase hexadecimal SHA-256 of `bytes`.
fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn every_attached_view_reads_the_selected_source_of_one_session() {
    let (mut session, opened) = Session::new_project("Head", Seed::Sheet).expect("a new project");
    let first = session.attach();
    let second = session.attach();
    assert_eq!(session.views(), 2, "two views observe one session");

    // Nothing selected: the entry a new circuit opens on.
    assert_eq!(
        session.selected_source(None),
        SelectedSource::Entry("electronics/Head.kicad_pro".to_owned())
    );
    assert_eq!(
        session.selected_source(None).to_string(),
        "electronics/Head.kicad_pro · the project's entry · nothing is selected"
    );

    // The root sheet, selected by its package path.
    let sheet =
        ObjectRef::source(&opened.project, "electronics/Head.kicad_sch").expect("a source ref");
    assert_eq!(
        session.selected_source(Some(&sheet)),
        SelectedSource::Holds {
            path: "electronics/Head.kicad_sch".to_owned(),
            object: sheet.clone(),
        }
    );
    assert_eq!(
        session.selected_source(Some(&sheet)).to_string(),
        "electronics/Head.kicad_sch · holds the selected source(electronics/Head.kicad_sch)"
    );

    // A pin of a symbol the blank sheet does not have: no source holds it, and the sheet is not
    // offered in its place.
    let pin = ObjectRef::new(
        opened.project.clone(),
        Vec::new(),
        Discipline::Electronics,
        ObjectKey::SheetPin {
            sheet_path: "/9a510d2b-744a-40a6-aaeb-000000000001".to_owned(),
            symbol: "9a510d2b-744a-40a6-aaeb-000000000002".to_owned(),
            pin: "2".to_owned(),
        },
    )
    .expect("a pin ref");
    assert_eq!(
        session.selected_source(Some(&pin)),
        SelectedSource::Lost(pin.clone())
    );

    // A board the revision does not carry, and the same sheet path in another project.
    let board =
        ObjectRef::source(&opened.project, "electronics/Head.kicad_pcb").expect("a source ref");
    assert_eq!(
        session.selected_source(Some(&board)),
        SelectedSource::Lost(board.clone())
    );
    let elsewhere = ObjectRef::source(&ProjectId("Tail".to_owned()), "electronics/Head.kicad_sch")
        .expect("a source ref");
    assert_eq!(
        session.selected_source(Some(&elsewhere)),
        SelectedSource::Lost(elsewhere.clone())
    );

    first.release();
    second.release();
    assert_eq!(session.views(), 0, "closing both views deletes nothing");
    assert!(session.sources().contains_key("electronics/Head.kicad_sch"));
}

#[test]
fn the_save_state_every_view_reads_follows_the_destination_grant() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a new project");
    let draft = session.save_state(Published::default());
    assert_eq!(
        draft,
        SaveState::Unsaved {
            sources: session.sources().len()
        }
    );
    assert!(draft.to_string().starts_with("Never saved · "), "{draft}");

    // The snapshot the interface stages before it hands the bytes to the Program.
    let dir = tempdir().expect("a scratch directory");
    let staged = dir.path().join("Head.ailuros");
    let receipt = match session
        .save_revision(&staged, Expectation::absent())
        .expect("the first save")
    {
        SaveOutcome::Saved { receipt, .. } => receipt,
        other => panic!("expected a saved revision, got {other:?}"),
    };
    let bytes = std::fs::read(&staged).expect("the staged archive");
    let written = manifest(&bytes);
    let revision = RevisionId(
        written["revision"]
            .as_str()
            .expect("a revision")
            .to_owned(),
    );
    let digest = sha256(&bytes);
    assert_eq!(
        written["files"].as_array().expect("a file list").len(),
        session.sources().len(),
        "every source travelled"
    );

    // Handed to the destination and not accepted, or refused: never called saved.
    let refused = "Not written: the write grant does not cover it (revoked). Press Save revision \
                   to choose a destination again. The draft is intact.";
    let handed = session.save_state(Published {
        accepted: None,
        pending: Some(&receipt),
        said: Some(refused),
    });
    assert_eq!(
        handed,
        SaveState::Unconfirmed {
            revision: revision.clone(),
            digest: digest.clone(),
            said: Some(refused.to_owned()),
        }
    );
    assert_eq!(
        handed.to_string(),
        format!(
            "Not confirmed · revision {revision} · digest {} was handed to the destination, which \
             has not accepted it · the draft is intact · {refused}",
            &digest[..12]
        )
    );

    // Accepted through the grant: saved, with the digest of the bytes the destination holds.
    let accepted = Published {
        accepted: Some(&receipt),
        ..Published::default()
    };
    assert_eq!(
        session.save_state(accepted),
        SaveState::Saved {
            revision: revision.clone(),
            digest: Some(digest.clone()),
        }
    );
    assert_eq!(
        session.save_state(accepted).to_string(),
        format!(
            "Saved · revision {revision} · digest {} · no unsaved edits",
            &digest[..12]
        )
    );

    // One more source in the draft: unsaved edits, named by path, measured from that revision.
    session
        .stage_source(
            "mechanical/Head.json",
            b"{\n  \"schema\": \"ailuros.features/1\",\n  \"name\": \"Head\",\n  \"features\": []\n}\n"
                .to_vec(),
            Role::Source,
        )
        .expect("a first part source");
    assert_eq!(
        session.save_state(accepted),
        SaveState::Edited {
            revision: revision.clone(),
            changed: vec!["mechanical/Head.json".to_owned()],
        }
    );
    assert_eq!(
        session.save_state(accepted).to_string(),
        format!(
            "Unsaved edits · 1 source(s) changed since revision {revision}: mechanical/Head.json"
        )
    );

    // A destination that holds another revision than the draft is based on is not this draft.
    let other = Receipt {
        project: receipt.project.clone(),
        revision: format!("{}-elsewhere", receipt.revision),
        sha256: "0".repeat(64),
    };
    assert!(matches!(
        session.save_state(Published {
            accepted: Some(&other),
            ..Published::default()
        }),
        SaveState::Diverged { draft: Some(ref d), ref destination, .. }
            if *d == revision && destination.0 == other.revision
    ));

    // The archive reopened in a second session, with no destination yet: the opened revision,
    // with nothing unsaved, on the entry the manifest names.
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(
        reopened.save_state(Published::default()),
        SaveState::Saved {
            revision,
            digest: None,
        }
    );
    assert_eq!(
        reopened.selected_source(None),
        SelectedSource::Entry(written["entry"].as_str().expect("an entry").to_owned())
    );
}
