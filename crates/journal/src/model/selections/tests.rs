//! Stage 013's completion check on the one store: a named selection shows the same faces after
//! a harmless reorder, recomputing only the selections on the edited support; an ambiguous split
//! of its face is detected, kept unresolved with its last pose, and repaired explicitly.

use std::sync::mpsc::Receiver;

use super::*;
use crate::codec::decode;
use crate::model::accept::Shared;
use crate::model::{Edit, ModelStore};

/// The name the tests give the picked face.
const HANDLE: &str = "Handle face";
/// The triangle picked at the base revision: face 7, the second triangle of the top row's
/// first cell.
const PICKED: usize = 7;
/// The reorder the tests make.
const REORDER: SourceEdit = SourceEdit::Reorder { by: 5 };

fn accept(store: &mut ModelStore, request: &str, op: DocOp) {
    store
        .accept(&Edit {
            request: Text::from(request),
            actor: None,
            ops: vec![op],
        })
        .expect("accepted");
}

/// Feeds every change set waiting on `changes` to `selections`.
fn follow(selections: &mut Selections, doc: &Document, changes: &Receiver<Shared>) {
    while let Ok(change) = changes.try_recv() {
        selections.follow(doc, &change);
    }
}

fn faces(ids: &[u32]) -> Bitmap {
    ids.iter().copied().collect()
}

fn resolved(selections: &mut Selections, slot: SlotId, name: &str) -> Resolution {
    selections.resolve(slot, name).expect("a named selection")
}

fn entry(query: Query, outcome: Outcome) -> Entry<Query> {
    Entry { query, outcome }
}

#[test]
fn a_harmless_reorder_shows_the_same_selection_and_recomputes_only_its_support() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (start, ids) = panels();
    let mut store = ModelStore::create_dir(dir.path(), start).expect("created");
    let changes = store.subscribe();
    let mut selections = Selections::new();
    selections.feed_all(store.document());

    let name = name_faces(
        store.document(),
        ids.a,
        HANDLE,
        &[PICKED],
        Cardinality::One,
    )
    .expect("a picked face");
    accept(&mut store, "name", name);
    follow(&mut selections, store.document(), &changes);
    let held = store.document().placements[&ids.a]
        .support
        .as_ref()
        .and_then(|s| s.named(HANDLE))
        .cloned()
        .expect("saved through the one store");
    assert_eq!(held.faces, vec![7], "a stable face id, not a triangle index");
    assert_eq!(held.revision, 0);
    let all = selections.resolve_all();
    assert_eq!(all.len(), 3);
    let before = resolved(&mut selections, ids.a, HANDLE);
    assert_eq!(before.resolved(), Some(&faces(&[7])));
    let source = selections.source(ids.a).expect("a source");
    assert_eq!(source.triangle(7), Some(PICKED));
    selections.take_log();
    selections.take_stats();

    accept(
        &mut store,
        "reorder",
        revise(store.document(), ids.a, REORDER).expect("a reorder"),
    );
    follow(&mut selections, store.document(), &changes);
    let stats = selections.take_stats();
    assert_eq!(stats.marked, 3, "panel A's source and its two selections");
    let all = selections.resolve_all();
    let log = selections.take_log();
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(log[0], entry(Query::Source(ids.a), Outcome::Ran));
    let id = |name: &str| {
        selections
            .ids
            .get(&(ids.a, Text::from(name)))
            .copied()
            .expect("interned")
    };
    for name in [HANDLE, UPPER_BAND] {
        assert!(
            log.contains(&entry(Query::Resolve(id(name)), Outcome::Unchanged)),
            "{name} ran and kept its value: {log:?}"
        );
    }
    let back = selections
        .ids
        .get(&(ids.b, Text::from(BACK_FACE)))
        .copied()
        .expect("interned");
    assert!(
        log.iter().all(|e| e.query != Query::Resolve(back)),
        "panel B's selection is not recomputed"
    );
    assert!(selections.take_stats().hits >= 1);

    let after = all
        .iter()
        .find(|(slot, name, _)| *slot == ids.a && &**name == HANDLE)
        .map(|(_, _, r)| r.clone())
        .expect("resolved");
    assert_eq!(after, before, "the same selection");
    assert_eq!(after.faces, vec![(7, Some(Change::Unchanged))]);
    let source = selections.source(ids.a).expect("a source");
    assert_eq!(source.revision(), 1);
    assert_eq!(source.triangle(7), Some(9), "the face moved in the buffers");

    // Reopened from the store alone: the same selection, at the same faces.
    drop(store);
    let (store, _) = ModelStore::open_dir(dir.path()).expect("reopened");
    let mut reopened = Selections::new();
    reopened.feed_all(store.document());
    assert_eq!(resolved(&mut reopened, ids.a, HANDLE), before);
    assert_eq!(
        resolved(&mut reopened, ids.a, UPPER_BAND).resolved(),
        Some(&faces(&[6, 7, 8, 9, 10, 11]))
    );
}

#[test]
fn an_ambiguous_split_is_detected_and_repair_is_offered_from_the_last_pose() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (start, ids) = panels();
    let mut store = ModelStore::create_dir(dir.path(), start).expect("created");
    let changes = store.subscribe();
    let mut selections = Selections::new();
    selections.feed_all(store.document());
    let name = name_faces(
        store.document(),
        ids.a,
        HANDLE,
        &[PICKED],
        Cardinality::One,
    )
    .expect("a picked face");
    accept(&mut store, "name", name);
    accept(
        &mut store,
        "reorder",
        revise(store.document(), ids.a, REORDER).expect("a reorder"),
    );
    follow(&mut selections, store.document(), &changes);
    let last = store.document().placements[&ids.a]
        .support
        .as_ref()
        .and_then(|s| s.named(HANDLE))
        .map(|n| n.last)
        .expect("held");
    selections.resolve_all();
    selections.take_log();

    let split = revise(store.document(), ids.a, SourceEdit::Split { face: 7 }).expect("a split");
    accept(&mut store, "split", split);
    follow(&mut selections, store.document(), &changes);
    let handle = resolved(&mut selections, ids.a, HANDLE);
    let State::Unresolved {
        face,
        why,
        candidates,
    } = &handle.state
    else {
        panic!("an ambiguous split is not resolved: {handle:?}");
    };
    assert_eq!((*face, *why), (7, Why::SplitForOne));
    assert_eq!(handle.faces, vec![(7, Some(Change::Split))]);
    assert_eq!(candidates.first(), Some(&12), "nearest the last pose first");
    let mut offered = candidates.clone();
    offered.sort_unstable();
    assert_eq!(offered, vec![12, 13, 14]);
    // Nothing was remapped: the record keeps its faces, its revision and its last pose.
    let held = store.document().placements[&ids.a]
        .support
        .as_ref()
        .and_then(|s| s.named(HANDLE))
        .cloned()
        .expect("held");
    assert_eq!(held.faces, vec![7]);
    assert_eq!(held.revision, 0);
    assert_eq!(held.last, last);
    // A selector of any number of faces follows the split into every piece.
    assert_eq!(
        resolved(&mut selections, ids.a, UPPER_BAND).resolved(),
        Some(&faces(&[6, 8, 9, 10, 11, 12, 13, 14]))
    );
    assert_eq!(
        resolved(&mut selections, ids.b, BACK_FACE).resolved(),
        Some(&faces(&[4]))
    );

    // Reopened while unresolved: still unresolved, with the same offer.
    drop(store);
    let (mut store, _) = ModelStore::open_dir(dir.path()).expect("reopened");
    let changes = store.subscribe();
    let mut selections = Selections::new();
    selections.feed_all(store.document());
    assert_eq!(resolved(&mut selections, ids.a, HANDLE), handle);

    // Repaired explicitly onto the first candidate, as one edit; undone as its inverse.
    assert_eq!(
        repair(store.document(), ids.a, HANDLE, &[12, 13]),
        Err(ONE_FACE)
    );
    assert_eq!(repair(store.document(), ids.a, HANDLE, &[7]), Err(NO_FACE));
    let fix = repair(store.document(), ids.a, HANDLE, &[12]).expect("a repair");
    let undo = fix.inverse();
    accept(&mut store, "repair", fix);
    follow(&mut selections, store.document(), &changes);
    let repaired = resolved(&mut selections, ids.a, HANDLE);
    assert_eq!(repaired.resolved(), Some(&faces(&[12])));
    let held = store.document().placements[&ids.a]
        .support
        .as_ref()
        .and_then(|s| s.named(HANDLE))
        .cloned()
        .expect("held");
    assert_eq!((held.faces.clone(), held.revision), (vec![12], 2));
    let piece = selections.source(ids.a).expect("a source");
    let centre = centroid(&piece.mesh, [12]).expect("a piece");
    assert_eq!(held.last.metres(), centre, "the last pose moved with the repair");
    accept(&mut store, "undo", undo);
    follow(&mut selections, store.document(), &changes);
    assert_eq!(resolved(&mut selections, ids.a, HANDLE), handle);
}

#[test]
fn edits_that_cannot_replay_are_refused_before_they_reach_the_store() {
    let (doc, ids) = panels();
    assert_eq!(
        revise(&doc, ids.a, SourceEdit::Split { face: 40 }),
        Err(NO_FACE)
    );
    assert_eq!(
        name_faces(&doc, ids.a, HANDLE, &[12], Cardinality::One),
        Err(NO_TRIANGLE)
    );
    assert_eq!(
        name_faces(&doc, ids.a, HANDLE, &[1, 2], Cardinality::One),
        Err(ONE_FACE)
    );
    assert_eq!(
        repair(&doc, ids.a, BACK_FACE, &[1]),
        Err(NO_SELECTION),
        "Back face is on panel B"
    );
    let mut doc = doc;
    let lone = SlotId::generate();
    doc.placements.insert(
        lone,
        Placement::new(ids.definition, Pose::IDENTITY),
    );
    assert_eq!(
        revise(&doc, lone, REORDER),
        Err(NO_SUPPORT),
        "a placement without a support"
    );

    // A stored edit that does not replay stops the source there, visibly.
    let source = replay(&[REORDER, SourceEdit::Split { face: 99 }, REORDER]);
    assert_eq!(source.revision(), 1);
    assert_eq!(source.stopped, Some(SourceEdit::Split { face: 99 }));
}

#[test]
fn a_removed_face_and_a_newer_record_need_repair() {
    let source = replay(&[REORDER]);
    let (doc, ids) = panels();
    let mut selection = doc.placements[&ids.b]
        .support
        .as_ref()
        .and_then(|s| s.named(BACK_FACE))
        .cloned()
        .expect("held");
    selection.revision = 2;
    assert!(matches!(
        resolve(&source, &selection).state,
        State::Unresolved {
            why: Why::Newer,
            ..
        }
    ));
    selection.revision = 1;
    selection.faces = vec![40];
    let absent = resolve(&source, &selection);
    assert!(matches!(
        absent.state,
        State::Unresolved {
            why: Why::Absent,
            ..
        }
    ));
    assert_eq!(absent.faces, vec![(40, None)]);
    assert_eq!(change_name(None), "absent");
}

#[test]
fn a_support_round_trips_through_the_codec() {
    let (doc, ids) = panels();
    let placement = doc.placements[&ids.a].clone();
    let support = placement.support.clone().expect("a support");
    let edit = DocOp::Support {
        slot: ids.a,
        from: Some(support.clone()),
        to: Some(
            support
                .edited(REORDER)
                .edited(SourceEdit::Split { face: 7 }),
        ),
    };
    let bytes = encode(&edit);
    assert_eq!(bytes[0], 34);
    assert_eq!(decode::<DocOp>(&bytes), Ok(edit));
    let place = DocOp::Place {
        slot: ids.a,
        placement: placement.clone(),
    };
    let bytes = encode(&place);
    assert_eq!(bytes[0], 40, "a placement record with flag bit 4");
    assert_eq!(decode::<DocOp>(&bytes), Ok(place));
    let remove = DocOp::Remove {
        slot: ids.a,
        was: placement,
    };
    let bytes = encode(&remove);
    assert_eq!(bytes[0], 41);
    assert_eq!(decode::<DocOp>(&bytes), Ok(remove));
    let field = Field::Support(ids.a);
    let bytes = encode(&field);
    assert_eq!(bytes[0], 15);
    assert_eq!(decode::<Field>(&bytes), Ok(field));
    let plain = DocOp::Place {
        slot: SlotId::generate(),
        placement: Placement::new(ids.definition, Pose::IDENTITY),
    };
    assert_eq!(encode(&plain)[0], 10, "a placement without a support keeps its layout");
}
