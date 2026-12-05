//! Stage 005b, fixture B45: the folders of the first model format are imported into the one
//! store and never written; the same content reached along two edit histories has one revision.
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{Coordinate, Decimal, DocOp, Document};
use lince_scene::ids::{RecordId, SlotId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;
use nucleus::{
    canvas::scene::{CanvasBinding, DocumentId, Part, RootId, Scene, Slot},
    karma::DecimalValue,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use store::workspace_scene::{self as storage, import, library::Catalog};

fn two_screws() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/fixtures/workspace/stage02/two-screws.workspace")
}

/// Every file under `dir`, with its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        for entry in fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = fs::read(&path).unwrap();
                out.insert(path, bytes);
            }
        }
    }
    out
}

/// The example parts library of the Showoff (the B39 sample).
fn parts_library() -> Scene {
    #[derive(Deserialize)]
    struct Sample {
        document: DocumentId,
        root: RootId,
        parts: Vec<Part>,
        slots: Vec<Slot>,
    }
    let data: Sample = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/showoff-parts.json"
    )))
    .unwrap();
    Scene {
        document: data.document,
        root: data.root,
        parts: data.parts.into(),
        slots: data.slots.into(),
        canvas: None,
    }
}

/// A scene as the Showoff of stage 005 saves it: a Bracket placed twice, its second placement
/// linked to a canvas item and bound to a Record, and both revisions of the library's Bracket
/// imported with what they require and placed.
fn showoff_scene(temp: &Path) -> Scene {
    let library = parts_library();
    let source = temp.join("showoff-parts.workspace");
    storage::save(&source, &library, None).unwrap();
    let catalog = Catalog::open(&source).unwrap();
    let mut scene = Scene::default();
    let first = scene.add_part("Bracket").unwrap();
    let second = scene.place_again(&first).unwrap();
    scene
        .edit(
            &second,
            [
                DecimalValue::parse_inferred("1.25").unwrap(),
                DecimalValue::from_integer(0),
                DecimalValue::parse_inferred("-0.002").unwrap(),
            ],
            Some(nucleus::new_uid("r")),
        )
        .unwrap();
    for slot in library.slots.iter() {
        let pin = slot.pin(&library.document);
        let review = catalog.preview(&pin, &scene).unwrap();
        assert!(review.complete());
        catalog.import(&pin, &mut scene, &review).unwrap();
        scene.place_definition(&pin).unwrap();
    }
    scene.canvas = Some(CanvasBinding {
        handle: second,
        room: nucleus::new_uid("placement"),
        placement: nucleus::new_uid("placement"),
    });
    scene.validate().unwrap();
    scene
}

fn slot_of(doc: &Document, n: usize) -> SlotId {
    *doc.placements.keys().nth(n).unwrap()
}

fn move_x(doc: &Document, slot: SlotId, mantissa: i128, request: &str) -> Edit {
    let from = doc.placements[&slot].pose;
    let mut metres = from.coordinates();
    metres[0] = Coordinate::typed(Decimal { mantissa, scale: 3 });
    Edit {
        request: Text::from(request),
        actor: None,
        ops: vec![DocOp::Move {
            slot,
            from,
            to: from.moved_to(metres),
        }],
    }
}

/// Saves the same content along two edit histories from `doc` and checks both revisions, and a
/// reopened store's, are one.
fn same_revision_along_two_histories(temp: &Path, doc: &Document) {
    let mut a = ModelStore::create_dir(&temp.join("a"), doc.clone()).unwrap();
    let mut b = ModelStore::create_dir(&temp.join("b"), doc.clone()).unwrap();
    assert_eq!(
        a.revision(),
        b.revision(),
        "one folder, one imported revision"
    );
    let (p, q) = (slot_of(doc, 0), slot_of(doc, doc.placements.len() - 1));
    a.accept(&move_x(a.document(), p, 2_500, "a1")).unwrap();
    a.accept(&move_x(a.document(), q, -40, "a2")).unwrap();

    b.accept(&move_x(b.document(), q, 1, "b1")).unwrap();
    let record = b.document().placements[&p].record;
    b.accept(&Edit {
        request: Text::from("b2"),
        actor: None,
        ops: vec![DocOp::Bind {
            slot: p,
            from: record,
            to: Some(RecordId::generate()),
        }],
    })
    .unwrap();
    let bound = b.document().placements[&p].record;
    b.accept(&Edit {
        request: Text::from("b3"),
        actor: None,
        ops: vec![
            DocOp::Bind {
                slot: p,
                from: bound,
                to: record,
            },
            DocOp::Move {
                slot: q,
                from: b.document().placements[&q].pose,
                to: a.document().placements[&q].pose,
            },
        ],
    })
    .unwrap();
    b.accept(&move_x(b.document(), p, 2_500, "b4")).unwrap();

    assert_eq!(a.document(), b.document());
    assert_eq!(a.revision(), b.revision(), "same content, same revision");
    let revision = a.revision();
    drop(a);
    let (reopened, opened) = ModelStore::open_dir(&temp.join("a")).unwrap();
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(reopened.revision(), revision);
}

#[test]
fn two_screws_is_imported_with_its_identities_and_exact_values() {
    let folder = two_screws();
    let before = files(&folder);
    let doc = import::read(&folder).unwrap();
    assert_eq!(doc.definitions.len(), 1);
    assert_eq!(doc.placements.len(), 2);
    assert_eq!(
        doc.id,
        lince_scene::ids::DocumentId(Pid::from_ulid("01M821ZM5C8H1VFVPZ4SX16TXW").unwrap())
    );
    let moved = &doc.placements[&SlotId(Pid::from_ulid("01M821ZMGE8CZBMW1S2H7JTSM7").unwrap())];
    assert_eq!(
        moved
            .pose
            .coordinates()
            .map(|c| c.typed.map(|d| d.to_string())),
        ["0.125", "-0.002", "0"].map(|d| Some(String::from(d)))
    );
    assert_eq!(moved.pose.metres()[0], 0.125);
    assert_eq!(moved.pose.rotation, lince_scene::doc::NO_ROTATION);
    assert_eq!(
        moved.record,
        Pid::from_ulid("01M821ZMTV88Z9ANQCMSQF5JSK").map(RecordId)
    );
    assert_eq!(
        import::read(&folder).unwrap(),
        doc,
        "the same folder, the same document"
    );

    let temp = tempfile::tempdir().unwrap();
    same_revision_along_two_histories(temp.path(), &doc);
    assert_eq!(files(&folder), before, "the first format is never written");
}

/// The Showoff of stage 005 as a model document, saved and opened again through the Scene
/// document's storage, which is the one store since task 02.T13.
#[test]
fn the_showoff_of_stage_005_is_imported_with_its_pins_and_canvas_link() {
    let temp = tempfile::tempdir().unwrap();
    let scene = showoff_scene(temp.path());
    let folder = temp.path().join("showoff.workspace");
    storage::save(&folder, &scene, None).unwrap();
    assert!(storage::is_store(&folder), "saved on the one store");
    assert!(!folder.join("HEAD").exists(), "no page of the first format");
    let doc = import::convert(&scene).unwrap();
    let (store, _) = ModelStore::open_dir(&folder).unwrap();
    assert_eq!(
        store.document(),
        &doc,
        "the saved store holds the draft's document"
    );
    drop(store);
    let reopened = storage::open(&folder).unwrap();
    assert!(!reopened.imported);
    assert_eq!(reopened.scene.document, scene.document);
    assert_eq!(
        reopened.scene.parts, scene.parts,
        "definitions in their order"
    );
    let mut slots = scene.slots.to_vec();
    slots.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(*reopened.scene.slots, slots);
    assert_eq!(reopened.scene.canvas, scene.canvas);
    assert_eq!(doc.definitions.len(), scene.parts.len());
    assert_eq!(doc.placements.len(), scene.slots.len());
    let imported = doc
        .definitions
        .values()
        .filter(|d| d.source.is_some())
        .count();
    assert_eq!(
        imported,
        scene.parts.iter().filter(|p| p.source.is_some()).count()
    );
    assert!(doc.definitions.values().any(|d| !d.requires.is_empty()));
    let brackets: Vec<_> = doc
        .definitions
        .values()
        .filter(|d| &*d.name == "Bracket" && d.source.is_some())
        .collect();
    assert_eq!(brackets.len(), 2, "both revisions are kept");
    assert_eq!(brackets[0].part, brackets[1].part);
    let link = doc.canvas.expect("the canvas link");
    assert!(doc.placements[&link.slot].record.is_some());

    let stores = temp.path().join("stores");
    same_revision_along_two_histories(&stores, &doc);
}
