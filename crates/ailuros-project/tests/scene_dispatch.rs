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

/// 02: a drawing and a physical exchange share the journal but have different undo rules.
#[test]
fn observed_replacement() {
    use lince_ailuros_project::service::{Action, PATH, Phase};
    use lince_ailuros_project::units;

    let (mut session, _) = Session::new_project("Service", Seed::Sheet).unwrap();
    let (key, slot, mut ops) = define_and_place("Drive pod");
    let other = SlotId::generate();
    ops.push(DocOp::Place {
        slot: other,
        placement: Placement::new(key, Pose::IDENTITY),
    });
    let submit = |s: &mut Session, edit| {
        let preview = s.preview(&edit)?;
        s.apply(preview)
    };
    submit(&mut session, Edit::Scene(ops)).unwrap();
    let step = |at, action| Edit::Service { slot, at, action };
    let raw = units::fit(session.scene(), slot, "A", 10).unwrap();
    assert!(session.preview(&Edit::Batch(vec![Edit::Scene(raw)])).is_err());
    submit(&mut session, step(10, Action::Fit("A".into()))).unwrap();
    submit(
        &mut session,
        Edit::Service {
            slot: other,
            at: 10,
            action: Action::Fit("C".into()),
        },
    )
    .unwrap();
    let neighbor = session.scene().placements[&other].clone();
    assert!(session.preview(&step(11, Action::Remove)).is_err());
    assert!(session.preview(&step(11, Action::Fit("B".into()))).is_err());
    let stale = session.preview(&step(12, Action::PowerDown)).unwrap();
    submit(&mut session, step(12, Action::PowerDown)).unwrap();
    assert!(session.apply(stale).is_err());
    assert!(session.preview(&step(11, Action::Remove)).is_err());
    assert!(session.preview(&step(13, Action::Return)).is_err());
    submit(&mut session, step(13, Action::Remove)).unwrap();
    assert_eq!(session.scene().installed_at("A"), None);
    assert!(session.preview(&step(14, Action::Fit("C".into()))).is_err());
    let (_, empty, drawing) = define_and_place("Replacement");
    submit(&mut session, Edit::Scene(drawing)).unwrap();
    submit(&mut session, Edit::Service {
        slot: empty, at: 11, action: Action::PowerDown,
    }).unwrap();
    // At 12 this serial was still fitted to the first placement.
    assert!(session.preview(&Edit::Service {
        slot: empty, at: 12, action: Action::Fit("A".into()),
    }).is_err());
    let fit = session.preview(&step(14, Action::Fit("B".into()))).unwrap();
    assert_eq!(
        fit.sources,
        ["assembly/scene.json", "assembly/service.json"]
    );
    session.apply(fit).unwrap();
    assert!(session.undo().is_err());
    assert!(session.undo().is_err());
    assert!(
        session
            .preview(&step(15, Action::Identify("A".into())))
            .is_err()
    );
    assert!(session.preview(&step(15, Action::Return)).is_err());

    // Neither whole-file replacement nor an ordinary drawing may bypass service.
    assert!(session.unstage_source(PATH).is_none());
    assert!(session.unstage_source("assembly/scene.json").is_none());
    assert!(
        session
            .preview(&Edit::Scene(vec![DocOp::Remove {
                slot,
                was: session.scene().placements[&slot].clone(),
            }]))
            .is_err()
    );
    let raw = units::fit(session.scene(), slot, "X", 15).unwrap();
    assert!(session.preview(&Edit::Scene(raw)).is_err());
    assert!(
        session
            .preview(&Edit::Source {
                path: PATH.into(),
                bytes: br#"{"schema":"ailuros.service/1","placements":{}}"#.to_vec(),
            })
            .is_err()
    );
    assert!(
        session
            .preview(&Edit::Batch(vec![step(15, Action::Identify("B".into()))]))
            .is_err()
    );
    let (_, _, drawing) = define_and_place("Another drawing");
    submit(&mut session, Edit::Scene(drawing)).unwrap();
    session.undo().unwrap();
    session.redo().unwrap();
    assert_eq!(session.scene().installed_at("B"), Some(slot));

    let dir = tempdir().unwrap();
    let path = dir.path().join("Service.ailuros");
    session
        .save_revision(&path, Expectation::absent())
        .unwrap()
        .receipt()
        .unwrap();
    drop(session);
    let mut archive = Archive::open_path(&path).unwrap();
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
    assert_eq!(session.service_phase(slot).unwrap(), Some(Phase::Fitted));
    assert!(session.preview(&step(16, Action::Return)).is_err());
    submit(&mut session, step(16, Action::Identify("B".into()))).unwrap();
    assert_eq!(
        session.service_phase(slot).unwrap(),
        Some(Phase::Identified)
    );
    submit(&mut session, step(17, Action::Return)).unwrap();
    assert_eq!(session.service_phase(slot).unwrap(), Some(Phase::Returned));
    let log: serde_json::Value = serde_json::from_slice(session.bytes_of(PATH).unwrap()).unwrap();
    let events = log["placements"][slot.to_string()].as_array().unwrap();
    let timeline: Vec<_> = events
        .iter()
        .map(|e| {
            (
                e["at"].as_u64().unwrap(),
                e["phase"].as_str().unwrap(),
                e["unit"]["serial"].as_str().unwrap(),
                e["unit"]["since"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        timeline,
        [
            (10, "commissioned", "A", 10),
            (12, "powered_down", "A", 10),
            (13, "removed", "A", 10),
            (14, "fitted", "B", 14),
            (16, "identified", "B", 14),
            (17, "returned", "B", 14),
        ]
    );
    assert_eq!(session.scene().placements[&other], neighbor);
    let fork = session.fork("Spare").unwrap();
    assert!(fork.bytes_of(PATH).is_none());
    assert!(fork.scene().installed_at("B").is_none());
}

#[test]
fn a_recovered_drawing_cannot_bypass_observed_replacement() {
    use lince_journal::model::{
        ModelStore,
        codec::Edit as JournalEdit,
        overlay::{Kind, Overlay},
    };
    let (mut session, _) = Session::new_project("Service", Seed::Sheet).unwrap();
    let (_, slot, ops) = define_and_place("Pump");
    let p = session.preview(&Edit::Scene(ops)).unwrap();
    session.apply(p).unwrap();
    let scratch = tempdir().unwrap();
    let doc = session.scene().clone();
    let installation = lince_ailuros_project::units::fit(&doc, slot, "Pump4", 4).unwrap();
    let journal = ModelStore::create_dir(scratch.path(), doc).unwrap();
    let mut overlay = Overlay::hold(&journal, Kind::Draft, None);
    overlay.push(JournalEdit {
        request: Text::from("drawing"),
        actor: None,
        ops: installation,
    }).unwrap();
    let path = scratch.path().join("Pump.draft");
    overlay.save(&path).unwrap();
    assert!(session.recover_draft(&path).is_err());
    assert!(session.draft_is_empty());
    assert_eq!(session.scene().installed_at("Pump4"), None);
}
