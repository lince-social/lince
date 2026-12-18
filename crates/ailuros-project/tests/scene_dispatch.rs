//! 01-project, the session: commands reach the scene, the journal and the ECAD codec through one
//! guarded edit each, and a selection comes back after a reopen when its object still resolves.
//!
//! The expected answers are not asked of the code under test: the scene document is read straight
//! from `lince_scene`'s own ops and checks, and what an archive carries is read from its
//! `manifest.json` and `assembly/scene.json` with the `zip` crate and `serde_json`.

use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, SelectedSource, Session};
use lince_scene::doc::{DocOp, Definition, DefinitionKind, Placement, Pose};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId as SceneRevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

/// One part definition and one placement of it, as the ops a builder's placement sends.
fn define_and_place(name: &str) -> (SceneRevisionId, SlotId, Vec<DocOp>) {
    let key = SceneRevisionId::generate();
    let slot = SlotId::generate();
    let definition = Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    };
    let ops = vec![
        DocOp::Define { key, definition },
        DocOp::Place {
            slot,
            placement: Placement::new(key, Pose::IDENTITY),
        },
    ];
    (key, slot, ops)
}

#[test]
fn the_session_dispatches_scene_ops_through_one_guarded_journal_edit() {
    let (mut session, opened) = Session::new_project("Head", Seed::Sheet).expect("a new project");
    let (key, slot, ops) = define_and_place("Drive pod");
    let definition = ObjectRef::new(
        opened.project.clone(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Definition(key),
    )
    .expect("a definition ref");
    let placement = ObjectRef::new(
        opened.project.clone(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Placement(slot),
    )
    .expect("a placement ref");
    assert!(session.resolve(&placement).is_err(), "nothing is placed yet");

    // A placement of a definition the document does not hold is refused at preview, naming the
    // op, and nothing is issued.
    let orphan = vec![DocOp::Place {
        slot: SlotId::generate(),
        placement: Placement::new(SceneRevisionId::generate(), Pose::IDENTITY),
    }];
    match session.preview(&Edit::Scene(orphan)) {
        Err(Error::Refused(why)) => assert!(
            why.starts_with("scene op 1 of 1 was refused by the document"),
            "{why}"
        ),
        other => panic!("expected the orphan placement refused, got {other:?}"),
    }
    let generation = session.generation();

    // A definition published by another document has no version 1 encoding: refused by name at
    // preview, before anything is issued.
    let (_, _, mut imported) = define_and_place("Imported pod");
    if let DocOp::Define { definition, .. } = &mut imported[0] {
        definition.source = Some(DocumentId::generate());
    }
    match session.preview(&Edit::Scene(imported)) {
        Err(Error::Unsupported { what, reason }) => {
            assert!(what.ends_with("(Imported pod) in assembly/scene.json"), "{what}");
            assert!(reason.contains("published by another document"), "{reason}");
        }
        other => panic!("expected the imported definition refused, got {other:?}"),
    }
    assert_eq!(session.generation(), generation);

    // Define and place: one preview, one guarded edit, both objects targeted, and the scene's own
    // source restaged with them.
    let preview = session
        .preview(&Edit::Scene(ops))
        .expect("the scene edit previews");
    assert_eq!(preview.targets, vec![definition.clone(), placement.clone()]);
    assert_eq!(preview.sources, vec!["assembly/scene.json".to_owned()]);
    let applied = session.apply(preview).expect("the scene edit applies");
    assert_eq!(applied.generation, generation.next());
    assert!(session.resolve(&definition).is_ok());
    assert!(session.resolve(&placement).is_ok());
    assert_eq!(
        session.selected_source(Some(&placement)),
        SelectedSource::Scene(placement.clone())
    );

    // Undo removes both through their inverses and restores the source; redo puts them back.
    session.undo().expect("undo");
    assert!(session.resolve(&placement).is_err());
    assert!(session.resolve(&definition).is_err());
    assert_eq!(session.bytes_of("assembly/scene.json"), None, "the source it created is gone");
    session.redo().expect("redo");
    assert!(session.resolve(&placement).is_ok());

    // The scene travels: the save writes it, and the archive carries the definition and the
    // placement under the ids the edit gave them.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Head.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).expect("a ZIP");
    let mut text = String::new();
    zip.by_name("assembly/scene.json")
        .expect("the scene travels")
        .read_to_string(&mut text)
        .expect("UTF-8");
    let scene: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(scene["schema"], "ailuros.scene/1");
    assert_eq!(scene["definitions"][0]["key"], key.to_string());
    assert_eq!(scene["definitions"][0]["name"], "Drive pod");
    assert_eq!(scene["placements"][0]["slot"], slot.to_string());
    assert_eq!(scene["placements"][0]["definition"], key.to_string());

    // A fresh session over the archive alone holds the same design.
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert!(reopened.resolve(&definition).is_ok());
    assert!(reopened.resolve(&placement).is_ok());
    assert_eq!(&*reopened.scene().definitions[&key].name, "Drive pod");
}

#[test]
fn a_selection_comes_back_after_reopen_through_its_text_form_when_it_still_resolves() {
    let (mut session, opened) = Session::new_project("Head", Seed::Sheet).expect("a new project");
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Head.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");

    // What the archive carries, read without the package reader.
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).expect("a ZIP");
    let mut text = String::new();
    zip.by_name("manifest.json")
        .expect("a manifest")
        .read_to_string(&mut text)
        .expect("UTF-8");
    let manifest: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let listed: Vec<&str> = manifest["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|file| file["path"].as_str().expect("a path"))
        .collect();
    assert!(listed.contains(&"electronics/Head.kicad_sch"));
    assert!(!listed.contains(&"electronics/Head.kicad_pcb"));

    // The view keeps its selection as text; the text carries an occurrence path too.
    let sheet = ObjectRef::source(&opened.project, "electronics/Head.kicad_sch").expect("a ref");
    let board = ObjectRef::source(&opened.project, "electronics/Head.kicad_pcb").expect("a ref");
    let inside = ObjectRef::new(
        opened.project.clone(),
        vec![SlotId::generate()],
        Discipline::Assembly,
        ObjectKey::Placement(SlotId::generate()),
    )
    .expect("a ref inside a composition");
    let kept: Vec<String> = [&sheet, &board, &inside]
        .iter()
        .map(|object| object.to_text())
        .collect();
    let read: Vec<ObjectRef> = kept
        .iter()
        .map(|text| ObjectRef::from_text(text).expect("the text form reads back"))
        .collect();
    assert_eq!(read, vec![sheet.clone(), board.clone(), inside.clone()]);

    // A fresh session over the archive alone: what still resolves comes back, the rest is named.
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let (restored, lost) = reopened.restore_selection(&read);
    assert_eq!(restored, vec![sheet]);
    assert_eq!(lost, vec![board, inside]);
}
