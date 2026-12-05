//! The Scene document's storage on the one store (task 02.T13): saves write edits of the
//! scene's store, opens give the same identities back, accepted edits record their receipts in
//! the same log records, and the first format is read and never written.

use super::*;
use nucleus::canvas::scene::Slot;
use nucleus::karma::{DecimalValue, canonical_json_bytes};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

fn screw() -> Scene {
    let mut scene = Scene::default();
    let first = scene.add_part("Screw").unwrap();
    let second = scene.place_again(&first).unwrap();
    scene
        .edit(
            &second,
            [DecimalValue::from_integer(0); 3],
            Some(nucleus::id::new_uid("r")),
        )
        .unwrap();
    scene
}

/// The placements of a scene in slot order: how a store gives them back.
fn slots(scene: &Scene) -> Vec<Slot> {
    let mut slots = scene.slots.to_vec();
    slots.sort_by(|a, b| a.id.cmp(&b.id));
    slots
}

fn same(a: &Scene, b: &Scene) -> bool {
    a.document == b.document
        && a.root == b.root
        && a.canvas == b.canvas
        && a.parts == b.parts
        && slots(a) == slots(b)
}

fn two_screws() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/fixtures/workspace/stage02/two-screws.workspace")
}

#[test]
fn a_save_writes_the_store_and_an_open_gives_the_same_identities_back() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("sample.workspace");
    let mut scene = screw();
    let initial = save(&dir, &scene, None).unwrap();
    assert!(is_store(&dir));
    assert!(!dir.join("HEAD").exists(), "no page of the first format");
    let stale = open(&dir).unwrap();
    assert!(same(&stale.scene, &scene));
    assert_eq!(stale.revision, initial);
    assert!(!stale.imported);
    let unchanged = scene.slots[0].clone();
    let moved = scene.handle(&scene.slots[1]);
    let coordinates = [
        DecimalValue::parse_inferred("0.000000042").unwrap(),
        DecimalValue::from_integer(-23),
        DecimalValue::from_integer(1),
    ];
    let record = scene.slots[1].record.clone();
    scene.edit(&moved, coordinates, record.clone()).unwrap();
    let revision = save(&dir, &scene, Some(&initial)).unwrap();
    assert_ne!(initial, revision);
    let opened = open(&dir).unwrap();
    assert!(same(&opened.scene, &scene));
    assert_eq!(
        opened.scene.slot(&scene.handle(&unchanged)),
        Some(&unchanged)
    );
    assert_eq!(opened.scene.slot(&moved).unwrap().metres, coordinates);
    assert_eq!(opened.scene.slot(&moved).unwrap().record, record);
    assert_eq!(
        save(&dir, &stale.scene, Some(&stale.revision))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists,
        "a draft of an older revision conflicts"
    );
    assert_eq!(
        save(&dir, &scene, None).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists,
        "a first save expects nothing there"
    );
    assert_eq!(
        save(&dir, &scene, Some(&revision)).unwrap(),
        revision,
        "nothing changed, nothing written"
    );
    let other = Scene::default();
    assert!(save(&dir, &other, Some(&revision)).is_err(), "another root");
}

#[test]
fn the_same_content_has_the_same_revision_along_any_history() {
    let temp = tempfile::tempdir().unwrap();
    let (a, b) = (temp.path().join("a"), temp.path().join("b"));
    let mut scene = screw();
    let first = save(&a, &scene, None).unwrap();
    let handle = scene.handle(&scene.slots[0]);
    let record = scene.slots[0].record.clone();
    scene
        .edit(&handle, [DecimalValue::from_integer(5); 3], record.clone())
        .unwrap();
    let moved = save(&a, &scene, Some(&first)).unwrap();
    scene
        .edit(&handle, [DecimalValue::from_integer(0); 3], record)
        .unwrap();
    let back = save(&a, &scene, Some(&moved)).unwrap();
    assert_eq!(back, first, "moved and moved back: the first revision");
    assert_eq!(save(&b, &scene, None).unwrap(), first, "and in a new store");
}

#[test]
fn a_definition_made_local_and_a_new_revision_are_saved_as_edits() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut scene = screw();
    let steel = {
        let handle = scene.add_part("Steel").unwrap();
        scene.slot(&handle).unwrap().pin(&scene.document)
    };
    let initial = save(dir, &scene, None).unwrap();
    let selected = scene.handle(&scene.slots[1]);
    scene.require_definition(&selected, &steel).unwrap();
    let revised = save(dir, &scene, Some(&initial)).unwrap();
    assert!(same(&open(dir).unwrap().scene, &scene));
    scene.set_local_only(&steel, true).unwrap();
    save(dir, &scene, Some(&revised)).unwrap();
    let opened = open(dir).unwrap();
    assert!(same(&opened.scene, &scene));
    assert!(opened.scene.definition(&steel).unwrap().local_only);
}

#[test]
fn a_folder_of_the_first_format_is_read_and_never_written() {
    let folder = two_screws();
    let before: Vec<_> = fs::read_dir(folder.join("pages"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let opened = open(&folder).unwrap();
    assert!(opened.imported);
    assert_eq!(opened.scene.slots.len(), 2);
    assert_eq!(
        save(&folder, &opened.scene, Some(&opened.revision))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    let temp = tempfile::tempdir().unwrap();
    let copy = temp.path().join("copy.workspace");
    let revision = save(&copy, &opened.scene, None).unwrap();
    let reopened = open(&copy).unwrap();
    assert!(same(&reopened.scene, &opened.scene));
    assert_eq!(reopened.revision, revision);
    let after: Vec<_> = fs::read_dir(folder.join("pages"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(before, after);
    assert!(!is_store(&folder));
}

#[test]
fn request_receipt_is_atomic_across_crash_retry_stale_base_and_actor() {
    use nucleus::{
        canvas::scene::operation::{Edit, Operation},
        component::composition::Origin,
    };
    const CHILD: &str = "LINCE_SCENE_RECEIPT_CRASH";
    if let Some(root) = std::env::var_os(CHILD) {
        let root = PathBuf::from(root);
        let edit: Edit = read(&root.join("request.json")).unwrap();
        let phase = std::env::var("LINCE_SCENE_RECEIPT_BOUNDARY").unwrap();
        let accepted = acceptance::accept(&root.join("scene"), &edit, None, |_| {
            if phase == "before" {
                std::process::exit(73);
            }
            Ok(())
        })
        .unwrap();
        assert!(!accepted.replayed);
        std::process::exit(74);
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let dir = &root.join("scene");
    let scene = screw();
    let expected = save(dir, &scene, None).unwrap();
    let edit = Edit {
        request_id: nucleus::new_uid("request"),
        document: scene.document.clone(),
        expected: expected.clone(),
        operation: Operation::PlaceCopy {
            source: scene.handle(&scene.slots[0]),
        },
    };
    fs::write(
        root.join("request.json"),
        canonical_json_bytes(&edit).unwrap(),
    )
    .unwrap();
    let crash = |phase, code| {
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "workspace_scene::tests::request_receipt_is_atomic_across_crash_retry_stale_base_and_actor",
            ])
            .env(CHILD, root)
            .env("LINCE_SCENE_RECEIPT_BOUNDARY", phase)
            .status()
            .unwrap();
        assert_eq!(result.code(), Some(code));
    };
    crash("before", 73);
    assert_eq!(open(dir).unwrap().revision, expected);
    assert_eq!(
        acceptance::receipt(dir, &scene.document, Some(&edit.request_id))
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    crash("after", 74);
    let receipt = acceptance::receipt(dir, &scene.document, None).unwrap();
    let replay = acceptance::accept(dir, &edit, None, |_| Ok(())).unwrap();
    assert_eq!(receipt, replay.receipt);
    assert_eq!(replay.current.scene.slots.len(), 3);
    assert_eq!(replay.current.revision, receipt.revision);
    assert_eq!(open(dir).unwrap().last_receipt, Some(receipt.clone()));
    assert!(replay.replayed);
    let fiote = Origin {
        agent: nucleus::new_uid("r"),
        thread: nucleus::new_uid("r"),
    };
    assert!(acceptance::accept(dir, &edit, Some(&fiote), |_| Ok(())).is_err());
    let conflict = Edit {
        request_id: nucleus::new_uid("request"),
        ..edit.clone()
    };
    assert_eq!(
        acceptance::accept(dir, &conflict, None, |_| Ok(()))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    let undo = Edit {
        request_id: nucleus::new_uid("request"),
        expected: receipt.revision.clone(),
        operation: Operation::Undo {
            request_id: edit.request_id.clone(),
        },
        ..edit.clone()
    };
    assert!(
        acceptance::accept(dir, &undo, None, |_| Err(io::Error::other(
            "revoked at publication"
        )))
        .is_err()
    );
    assert_eq!(open(dir).unwrap().revision, receipt.revision);
    assert!(acceptance::receipt(dir, &scene.document, Some(&undo.request_id)).is_err());
    let restored = acceptance::accept(dir, &undo, None, |_| Ok(())).unwrap();
    assert!(same(&restored.current.scene, &scene));
    assert_eq!(
        restored.current.revision, expected,
        "the same content as before the copy: the same revision"
    );
    let late = acceptance::accept(dir, &edit, None, |_| Ok(())).unwrap();
    assert!(late.replayed);
    assert_eq!(late.receipt, receipt);
    assert!(same(&late.current.scene, &scene));
    let mut draft = scene.clone();
    draft.add_part("Later native draft").unwrap();
    save(dir, &draft, Some(&restored.current.revision)).unwrap();
    assert_eq!(
        acceptance::receipt(dir, &scene.document, Some(&edit.request_id)).unwrap(),
        receipt
    );
    assert_eq!(
        acceptance::receipt(dir, &scene.document, None).unwrap(),
        restored.receipt,
        "a save records no receipt"
    );
}

#[test]
fn an_accepted_move_is_undone_to_its_exact_coordinates() {
    use nucleus::canvas::scene::operation::{Edit, Effect, Operation};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let scene = screw();
    let first = save(dir, &scene, None).unwrap();
    let target = scene.handle(&scene.slots[1]);
    let metres = [
        DecimalValue::parse_inferred("0.5").unwrap(),
        DecimalValue::parse_inferred("-1.25").unwrap(),
        DecimalValue::from_integer(0),
    ];
    let moved = acceptance::accept(
        dir,
        &Edit {
            request_id: nucleus::new_uid("request"),
            document: scene.document.clone(),
            expected: first.clone(),
            operation: Operation::Move {
                target: target.clone(),
                metres,
            },
        },
        None,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(moved.receipt.effect, Effect::Moved);
    assert_eq!(moved.current.scene.slot(&target).unwrap().metres, metres);
    assert_eq!(
        open(dir).unwrap().scene.slot(&target).unwrap().metres,
        metres
    );
    let undone = acceptance::accept(
        dir,
        &Edit {
            request_id: nucleus::new_uid("request"),
            document: scene.document.clone(),
            expected: moved.receipt.revision.clone(),
            operation: Operation::Undo {
                request_id: moved.receipt.edit.request_id.clone(),
            },
        },
        None,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(undone.current.revision, first);
    assert_eq!(open(dir).unwrap().scene.slot(&target), scene.slot(&target));
}

#[test]
fn measurement_reopens_and_a_late_generation_cannot_replace_or_cancel_it() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut scene = screw();
    let handle = scene.handle(&scene.slots[0]);
    scene
        .edit(&handle, [6, 0, 8].map(DecimalValue::from_integer), None)
        .unwrap();
    let head = save(dir, &scene, None).unwrap();
    let start = || measurement::begin(dir, &scene.document, &head, &handle).unwrap();
    let old = start();
    let current = start();
    assert_ne!(old.generation, current.generation);
    assert_eq!(measurement::finish(dir, &current, true).unwrap(), Some(10.));
    assert_eq!(measurement::finish(dir, &old, true).unwrap(), None);
    measurement::cancel(dir, &old.generation).unwrap();
    let reopened = open(dir).unwrap();
    let (job, result) =
        measurement::recover(dir, &reopened.scene.document, &reopened.revision, &handle)
            .unwrap()
            .unwrap();
    assert_eq!(job.generation, current.generation);
    assert_eq!(result, 10.);
    let cancelled = start();
    measurement::cancel(dir, &cancelled.generation).unwrap();
    assert_eq!(measurement::finish(dir, &cancelled, true).unwrap(), None);
    let late = start();
    scene
        .edit(&handle, [DecimalValue::from_integer(1); 3], None)
        .unwrap();
    let next = save(dir, &scene, Some(&head)).unwrap();
    assert_eq!(measurement::finish(dir, &late, true).unwrap(), None);
    assert!(
        measurement::recover(dir, &scene.document, &next, &handle)
            .unwrap()
            .is_none()
    );
    assert!(
        measurement::begin(&two_screws(), &scene.document, &head, &handle).is_err(),
        "nothing is written beside a scene of the first format"
    );
}

#[test]
fn more_placements_than_the_first_store_held_are_saved() {
    let temp = tempfile::tempdir().unwrap();
    let mut scene = Scene::default();
    let first = scene.add_part("Pebble").unwrap();
    for _ in 0..300 {
        scene.place_again(&first).unwrap();
    }
    for i in 0..80 {
        scene.add_part(&format!("Part {i}")).unwrap();
    }
    let revision = save(temp.path(), &scene, None).unwrap();
    let opened = open(temp.path()).unwrap();
    assert_eq!(opened.scene.slots.len(), 381);
    assert_eq!(opened.scene.parts.len(), 81);
    assert_eq!(opened.revision, revision);
    assert!(Arc::ptr_eq(
        &opened.scene.parts,
        &opened.scene.clone().parts
    ));
}
