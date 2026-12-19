//! The model store against a disk that crashes: the completion checks of stage 005b that a unit
//! test can make (fixture B45), and stage 005c's assembly placed twice, overridden, undone and
//! reopened.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lince_scene::doc::{
    self, Coordinate, Decimal, DocOp, Document, Field, Occurrence, Placement, Pose, apply_all,
    from_degrees, to_degrees,
};
use lince_scene::ids::{RecordId, SlotId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::codec::Hash;
use super::*;
use crate::testkit::{MemDisk, MemStorage, Rng};

/// Chunks in memory, shared with the test; a chunk put is durable at once, as `DirChunks`
/// writes it.
#[derive(Clone, Default)]
struct MemChunks {
    map: Arc<Mutex<HashMap<Hash, Vec<u8>>>>,
}

impl MemChunks {
    fn len(&self) -> usize {
        self.map.lock().map(|m| m.len()).unwrap_or(0)
    }
}

impl Chunks for MemChunks {
    fn has(&self, hash: &Hash) -> bool {
        self.map.lock().is_ok_and(|m| m.contains_key(hash))
    }
    fn get(&self, hash: &Hash) -> std::io::Result<Vec<u8>> {
        self.map
            .lock()
            .ok()
            .and_then(|m| m.get(hash).cloned())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
    fn put(&mut self, hash: &Hash, bytes: &[u8]) -> std::io::Result<()> {
        if let Ok(mut m) = self.map.lock() {
            m.entry(*hash).or_insert_with(|| bytes.to_vec());
        }
        Ok(())
    }
    fn sync(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

type Mem = ModelStore<MemStorage, MemChunks>;

/// A new store of `doc` on a fresh simulated disk, with the disk and the chunks.
fn create(doc: Document) -> (Mem, Arc<Mutex<MemDisk>>, MemChunks) {
    let storage = MemStorage::new(MemDisk::default());
    let disk = Arc::clone(&storage.disk);
    let chunks = MemChunks::default();
    let store = ModelStore::create(storage, chunks.clone(), doc).expect("create");
    (store, disk, chunks)
}

fn reopen(disk: MemDisk, chunks: &MemChunks) -> (Mem, Opened) {
    ModelStore::open(MemStorage::new(disk), chunks.clone()).expect("open")
}

fn bytes_on(disk: &Arc<Mutex<MemDisk>>) -> usize {
    disk.lock().map(|d| d.total_bytes()).unwrap_or(0)
}

fn nth_slot(doc: &Document, n: usize) -> SlotId {
    *doc.placements.keys().nth(n).expect("a placement")
}

/// An edit that moves the placement in `slot` to `x_mm` millimetres along X.
fn nudge(doc: &Document, slot: SlotId, x_mm: i128, request: &str) -> Edit {
    let from = doc.placements[&slot].pose;
    let mut metres = from.coordinates();
    metres[0] = Coordinate::typed(Decimal {
        mantissa: x_mm,
        scale: 3,
    });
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

#[test]
fn one_move_among_ten_thousand_placements_writes_one_small_record() {
    let (mut store, disk, _chunks) = create(doc::grid(10_000, 100));
    let mut largest = 0;
    for i in 0..200 {
        let slot = nth_slot(store.document(), (i * 37) % 10_000);
        let before = bytes_on(&disk);
        let edit = nudge(
            store.document(),
            slot,
            1_000 + i as i128,
            &format!("move-{i}"),
        );
        let accepted = store.accept(&edit).expect("accepted");
        assert!(!accepted.replayed);
        assert_eq!(
            bytes_on(&disk) - before,
            accepted.bytes,
            "the log grew by the record alone"
        );
        largest = largest.max(accepted.bytes);
    }
    assert!(largest < 300, "one move wrote {largest} bytes");
}

/// Completion check 1 of stage 005b, timed on a real directory: build with `--features measure`
/// and run explicitly.
#[cfg(feature = "measure")]
#[test]
#[ignore = "measurement; build with --features measure and run explicitly"]
fn measure_acknowledging_one_move_among_ten_thousand() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("temp dir");
    let mut store = ModelStore::create_dir(dir.path(), doc::grid(10_000, 100)).expect("create");
    let mut times: Vec<Duration> = Vec::with_capacity(200);
    let mut largest = 0;
    for i in 0..200 {
        let slot = nth_slot(store.document(), (i * 37) % 10_000);
        let edit = nudge(
            store.document(),
            slot,
            1_000 + i as i128,
            &format!("move-{i}"),
        );
        let start = Instant::now();
        let accepted = store.accept(&edit).expect("accepted");
        times.push(start.elapsed());
        assert!(!accepted.replayed);
        assert_eq!(accepted.receipt.seq, i as u64 + 1);
        largest = largest.max(accepted.bytes);
    }
    times.sort_unstable();
    let p95 = times[times.len() * 95 / 100];
    eprintln!(
        "one move among 10,000: largest record {largest} B, acknowledged p50 {:?}, p95 {p95:?}, max {:?}",
        times[times.len() / 2],
        times[times.len() - 1]
    );
    assert_eq!(store.receipts().count(), times.len());
    let expected = crate::testkit::measure::model_digest(&store);
    drop(store);
    crate::testkit::measure::check_reopen(dir.path(), "model", expected);
    assert!(largest < 300);
    assert!(p95 < Duration::from_millis(5), "p95 {p95:?}");
}

#[test]
fn edits_submitted_together_share_one_sync() {
    let (mut store, _disk, _chunks) = create(doc::grid(100, 4));
    let mut seqs = Vec::new();
    for i in 0..5 {
        let slot = nth_slot(store.document(), i);
        let edit = nudge(store.document(), slot, 7, &format!("group-{i}"));
        match store.submit(&edit).expect("submitted") {
            Submitted::Appended { seq, .. } => seqs.push(seq),
            other => panic!("unexpected {other:?}"),
        }
        assert!(
            store.receipt(&format!("group-{i}")).is_none(),
            "not yet acknowledged"
        );
    }
    let acknowledged = store.commit().expect("one sync");
    assert_eq!(acknowledged.iter().map(|r| r.seq).collect::<Vec<_>>(), seqs);
    assert!(store.commit().expect("nothing left").is_empty());
}

#[test]
fn a_crash_between_append_and_sync_keeps_the_acknowledged_edit_and_no_half_edit() {
    for seed in 0..64 {
        let mut rng = Rng::new(seed);
        let (mut store, disk, chunks) = create(doc::grid(500, 10));
        let slot = nth_slot(store.document(), 3);
        let first = nudge(store.document(), slot, 125, "acknowledged");
        let acked = store.accept(&first).expect("accepted").receipt;
        let acked_doc = store.document().clone();
        let other = nth_slot(store.document(), 4);
        let second = nudge(store.document(), other, -2, "unacknowledged");
        store.submit(&second).expect("appended");
        let unacked = store.revision();
        let unacked_doc = store.document().clone();
        let crashed = disk.lock().expect("disk").crash(&mut rng);
        drop(store);

        let (reopened, opened) = reopen(crashed, &chunks);
        assert!(
            opened.notices.is_empty(),
            "seed {seed}: {:?}",
            opened.notices
        );
        assert_eq!(
            reopened.receipt("acknowledged"),
            Some(&acked),
            "seed {seed}"
        );
        if reopened.revision() == acked.revision {
            assert_eq!(reopened.document(), &acked_doc, "seed {seed}");
            assert!(reopened.receipt("unacknowledged").is_none());
        } else {
            assert_eq!(reopened.revision(), unacked, "seed {seed}: whole or absent");
            assert_eq!(reopened.document(), &unacked_doc, "seed {seed}");
        }
    }
}

#[test]
fn a_record_cut_short_is_dropped_whole() {
    let (mut store, disk, chunks) = create(doc::grid(500, 10));
    let slot = nth_slot(store.document(), 0);
    let acked = store
        .accept(&nudge(store.document(), slot, 1, "kept"))
        .expect("accepted")
        .receipt;
    let acked_doc = store.document().clone();
    let interrupted = nudge(store.document(), slot, 2, "interrupted");
    let written = store.interrupt(&interrupted).expect("half written");
    assert!(written > 0);
    let survived = disk.lock().expect("disk").process_crash();

    let (mut reopened, opened) = reopen(survived, &chunks);
    assert!(opened.torn_tail);
    assert_eq!(opened.dropped_bytes, written);
    assert_eq!(opened.replayed, 1);
    assert_eq!(reopened.revision(), acked.revision);
    assert_eq!(reopened.document(), &acked_doc);
    // The interrupted request was never acknowledged: sent again, it applies now.
    let again = reopened.accept(&interrupted).expect("accepted");
    assert!(!again.replayed);
    assert_eq!(again.receipt.seq, acked.seq + 1);
}

#[test]
fn a_retry_returns_the_recorded_receipt_and_writes_nothing() {
    let (mut store, disk, chunks) = create(doc::grid(500, 10));
    let slot = nth_slot(store.document(), 9);
    let edit = nudge(store.document(), slot, 40, "request_lost_reply");
    let first = store.accept(&edit).expect("accepted");
    let written = bytes_on(&disk);
    let retry = store.accept(&edit).expect("retried");
    assert!(retry.replayed);
    assert_eq!(retry.receipt, first.receipt);
    assert_eq!(bytes_on(&disk), written, "a retry writes nothing");

    let reused = Edit {
        ops: Vec::new(),
        ..edit.clone()
    };
    assert!(matches!(
        store.accept(&reused),
        Err(Refusal::Reused { seq }) if seq == first.receipt.seq
    ));

    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut reopened, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    let written = bytes_on(&disk);
    let retry = reopened.accept(&edit).expect("retried after a restart");
    assert!(retry.replayed);
    assert_eq!(retry.receipt, first.receipt);
    assert_eq!(bytes_on(&disk), written, "the index was rebuilt at open");
}

#[test]
fn the_same_content_gives_the_same_revision_along_two_histories() {
    let start = doc::grid(1_000, 20);
    let (mut a, _, _) = create(start.clone());
    let (mut b, _, _) = create(start.clone());
    assert_eq!(a.revision(), b.revision());
    let (p, q) = (nth_slot(&start, 10), nth_slot(&start, 700));

    // History A: two moves.
    a.accept(&nudge(a.document(), p, 500, "a1")).expect("a1");
    a.accept(&nudge(a.document(), q, -500, "a2")).expect("a2");

    // History B: other moves first, a placement made and removed, then the same end.
    b.accept(&nudge(b.document(), q, 9, "b1")).expect("b1");
    let extra = SlotId::generate();
    let placement = Placement {
        record: Some(RecordId::generate()),
        ..Placement::new(
            *start.definitions.keys().next().expect("a definition"),
            Pose::at([Coordinate::binary(1.5); 3]),
        )
    };
    b.accept(&Edit {
        request: Text::from("b2"),
        actor: None,
        ops: vec![DocOp::Place {
            slot: extra,
            placement: placement.clone(),
        }],
    })
    .expect("b2");
    b.accept(&nudge(b.document(), p, 500, "b3")).expect("b3");
    b.accept(&Edit {
        request: Text::from("b4"),
        actor: None,
        ops: vec![DocOp::Remove {
            slot: extra,
            was: placement,
        }],
    })
    .expect("b4");
    b.accept(&nudge(b.document(), q, -500, "b5")).expect("b5");

    assert_eq!(a.document(), b.document());
    assert_eq!(a.revision(), b.revision(), "same content, same revision");
    let (fresh, _, _) = create(a.document().clone());
    assert_eq!(fresh.revision(), a.revision(), "and as a new store");
}

#[test]
fn the_tree_does_not_depend_on_the_order_keys_came_in() {
    let doc = doc::grid(2_000, 30);
    let mut rng = Rng::new(7);
    let mut ops: Vec<DocOp> = doc
        .placements
        .iter()
        .map(|(slot, placement)| DocOp::Place {
            slot: *slot,
            placement: placement.clone(),
        })
        .collect();
    for i in (1..ops.len()).rev() {
        ops.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let mut shuffled = Document {
        placements: Default::default(),
        ..doc.clone()
    };
    let mut tree = tree::Tree::of(&shuffled);
    apply_all(&mut shuffled, &ops).expect("places");
    for op in &ops {
        tree.note(op);
    }
    assert_eq!(
        tree.revision(&shuffled),
        tree::Tree::of(&doc).revision(&doc)
    );
}

#[test]
fn a_snapshot_writes_only_the_chunks_that_changed_and_reads_back() {
    let (mut store, disk, chunks) = create(doc::grid(10_000, 100));
    let first = chunks.len();
    assert!(first > 200, "the grid is many chunks: {first}");
    let slot = nth_slot(store.document(), 5_000);
    store
        .accept(&nudge(store.document(), slot, 3, "moved"))
        .expect("accepted");
    store.snapshot().expect("snapshot");
    let added = chunks.len() - first;
    assert!(
        added <= 6,
        "a header, the branches, one leaf and the receipts: {added}"
    );
    let revision = store.revision();
    let doc = store.document().clone();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (reopened, opened) = reopen(survived, &chunks);
    assert_eq!(opened.snapshot, 1);
    assert_eq!(opened.replayed, 0);
    assert_eq!(reopened.revision(), revision);
    assert_eq!(reopened.document(), &doc);
    assert!(
        reopened.receipt("moved").is_some(),
        "receipts live in the snapshot"
    );
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
}

/// Completion check 1 of stage 005c, on the store: a bracket assembly built from two parts, one
/// of them turned, is placed twice; the inner screw of one occurrence is turned as a local
/// override, undone (its inverse accepted as a new edit), and the store reopened after a crash:
/// both occurrences resolve by their slot paths, and an unacknowledged override is whole or
/// absent.
#[test]
fn an_assembly_placed_twice_is_overridden_undone_and_reopened() {
    let (example, ids) = doc::bracket_assembly();
    let empty = Document {
        definitions: Default::default(),
        placements: Default::default(),
        ..example.clone()
    };
    let (mut store, disk, chunks) = create(empty);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let mut build: Vec<DocOp> = [ids.bracket, ids.screw, ids.assembly]
        .into_iter()
        .map(|key| DocOp::Define {
            key,
            definition: example.definitions[&key].clone(),
        })
        .collect();
    build.extend(
        [ids.first, ids.second]
            .into_iter()
            .map(|slot| DocOp::Place {
                slot,
                placement: example.placements[&slot].clone(),
            }),
    );
    store.accept(&edit("build", build)).expect("built");
    assert_eq!(store.document(), &example, "built by edits, as generated");

    let screw = |placement| Occurrence {
        placement,
        path: vec![ids.bolt],
    };
    let (a, b) = (screw(ids.first), screw(ids.second));
    let first = store.document().resolve(&a).expect("first screw");
    let second = store.document().resolve(&b).expect("second screw");
    assert!(close(to_degrees(first.pose.rotation), doc::SCREW_TURN));
    assert!(close(second.pose.metres(), [0.5, 0.0, 0.04]));

    let turn = vec![DocOp::Override {
        slot: ids.first,
        path: a.path.clone(),
        from: None,
        to: Some(first.own.turned_to(from_degrees([90.0, 0.0, 45.0]))),
    }];
    let undo = doc::inverses(&turn);
    let turned = store.accept(&edit("turn", turn)).expect("turned");
    assert!(
        turned.bytes < 300,
        "an override is one small record: {}",
        turned.bytes
    );
    let overridden = store.document().resolve(&a).expect("first screw");
    assert!(overridden.overridden);
    assert!(close(
        to_degrees(overridden.pose.rotation),
        [90.0, 0.0, 45.0]
    ));
    assert_eq!(store.document().resolve(&b).expect("second screw"), second);

    // Reopened with the override: it is kept, on the first occurrence only.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(
        store.document().resolve(&a).expect("first screw"),
        overridden
    );
    assert_eq!(store.document().resolve(&b).expect("second screw"), second);

    // Undone as a new edit, then reopened: both screws are the definition's again.
    store.accept(&edit("undo-turn", undo)).expect("undone");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document().resolve(&a).expect("first screw"), first);
    assert_eq!(store.document().resolve(&b).expect("second screw"), second);
    assert!(store.document().placements[&ids.first].overrides.is_empty());
    assert_eq!(
        store
            .document()
            .occurrences(ids.second)
            .expect("expanded")
            .len(),
        3
    );
    assert!(store.document().validate().is_ok());
}

#[test]
fn a_snapshot_of_an_assembly_reads_back_with_its_slots_poses_and_overrides() {
    let (mut example, ids) = doc::bracket_assembly();
    let path = vec![ids.bolt];
    let pose = example
        .resolve(&Occurrence {
            placement: ids.second,
            path: path.clone(),
        })
        .expect("resolved")
        .own
        .turned_to(from_degrees([0.0, 0.0, 30.0]));
    DocOp::Override {
        slot: ids.second,
        path,
        from: None,
        to: Some(pose),
    }
    .apply(&mut example)
    .expect("overridden");
    DocOp::Reparent {
        slot: ids.second,
        from: None,
        to: Some(ids.first),
    }
    .apply(&mut example)
    .expect("parented");
    let (mut store, disk, chunks) = create(example.clone());
    store.snapshot().expect("snapshot");
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (reopened, opened) = reopen(survived, &chunks);
    assert_eq!(opened.replayed, 0);
    assert_eq!(reopened.document(), &example);
    assert_eq!(reopened.revision(), revision);
}

/// The X of a placement's pose, in metres.
fn x_of(store: &Mem, slot: SlotId) -> f64 {
    store.document().placements[&slot].pose.metres()[0]
}

/// Completion check 1 of stage 005d: two writers start from the same revision. Moving different
/// placements, both are accepted although the document changed between them; moving the same
/// placement, one is accepted and the other is a conflict, kept in its draft with what changed.
#[test]
fn two_writers_from_one_revision_both_land_on_different_placements_and_one_conflicts_on_one_field()
{
    let (example, ids) = doc::bracket_assembly();
    let (mut store, _disk, _chunks) = create(example);
    let second_actor = Some(Pid::generate());

    let mut first = Overlay::hold(&store, Kind::Draft, None);
    let mut second = Overlay::hold(&store, Kind::Draft, second_actor);
    assert_eq!(first.root(), second.root());
    first
        .push(nudge(first.document(), ids.first, 100, "first-moves-first"))
        .expect("queued");
    second
        .push(nudge(
            second.document(),
            ids.second,
            600,
            "second-moves-second",
        ))
        .expect("queued");
    assert_eq!(x_of(&store, ids.first), 0.0, "a draft publishes nothing");
    let a = first.publish(&mut store).expect("published");
    let b = second.publish(&mut store).expect("published");
    assert_eq!((a.accepted.len(), a.kept.len()), (1, 0));
    assert_eq!(
        (b.accepted.len(), b.kept.len()),
        (1, 0),
        "the second landed though the document changed under it"
    );
    assert_eq!(x_of(&store, ids.first), 0.1);
    assert_eq!(x_of(&store, ids.second), 0.6);

    let mut first = Overlay::hold(&store, Kind::Draft, None);
    let mut second = Overlay::hold(&store, Kind::Draft, second_actor);
    first
        .push(nudge(first.document(), ids.first, 300, "first-again"))
        .expect("queued");
    second
        .push(nudge(second.document(), ids.first, 400, "second-again"))
        .expect("queued");
    let a = first.publish(&mut store).expect("published");
    let b = second.publish(&mut store).expect("published");
    assert_eq!((a.accepted.len(), a.kept.len()), (1, 0));
    assert_eq!((b.accepted.len(), b.kept.len()), (0, 1));
    assert_eq!(x_of(&store, ids.first), 0.3, "the accepted edit stands");
    let kept = &second.kept()[0];
    assert_eq!(
        kept.edit.request.as_ref(),
        "second-again",
        "both drafts are kept"
    );
    assert_eq!(kept.edit.actor, second_actor);
    let Why::Changed(changed) = &kept.why else {
        panic!("a conflict, not {:?}", kept.why);
    };
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].field, Field::Pose(ids.first));
    let winner = store
        .receipt_at(changed[0].by)
        .expect("the edit that changed it");
    assert_eq!(winner.request.as_ref(), "first-again");
}

/// The coarse form stays: an edit that declares the whole document's revision is refused once
/// anything changed, while the same edit standing on what it read lands.
#[test]
fn a_whole_document_revision_is_the_coarse_form() {
    let (example, ids) = doc::bracket_assembly();
    let (mut store, _disk, _chunks) = create(example);
    let (held, seen) = (store.revision(), store.seen());
    let one = nudge(store.document(), ids.first, 50, "coarse-first");
    let other = nudge(store.document(), ids.second, 650, "coarse-second");
    store
        .accept_guarded(&one, &Guard::whole(held))
        .expect("the document was at that revision");
    assert!(matches!(
        store.accept_guarded(&other, &Guard::whole(held)),
        Err(Refusal::Stale { expected, .. }) if expected == held
    ));
    assert_eq!(x_of(&store, ids.second), 0.5, "nothing applied");
    store
        .accept_guarded(&other, &Guard::of(&other, seen))
        .expect("nothing it read changed");
    assert_eq!(x_of(&store, ids.second), 0.65);
}

/// A field written back to the value an edit read is still a change: versions, not values,
/// decide.
#[test]
fn a_field_written_back_to_its_old_value_still_conflicts() {
    let (mut store, _disk, _chunks) = create(doc::grid(16, 2));
    let slot = nth_slot(store.document(), 5);
    let seen = store.seen();
    let late = nudge(store.document(), slot, 777, "late");
    let there = nudge(store.document(), slot, 1, "there");
    store.accept(&there).expect("moved");
    let back = Edit {
        request: Text::from("back"),
        actor: None,
        ops: doc::inverses(&there.ops),
    };
    store.accept(&back).expect("moved back");
    assert!(matches!(
        store.accept_guarded(&late, &Guard::of(&late, seen)),
        Err(Refusal::Conflict { changed }) if changed[0].field == Field::Pose(slot)
    ));
}

/// Completion check 2 of stage 005d: a draft made while the authority cannot be reached is saved,
/// survives a restart of both, and applies because nothing it read changed. With one field it
/// read changed, that edit alone becomes a conflict.
#[test]
fn a_draft_made_offline_survives_a_restart_and_applies_when_nothing_it_read_changed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("second-writer.draft");
    let (mut store, disk, chunks) = create(doc::grid(8, 2));
    let (p0, p1, p2) = (
        nth_slot(store.document(), 0),
        nth_slot(store.document(), 1),
        nth_slot(store.document(), 2),
    );
    let actor = Some(Pid::generate());

    let mut draft = Overlay::hold(&store, Kind::Draft, actor);
    draft
        .push(nudge(draft.document(), p0, 10, "offline-move"))
        .expect("queued");
    draft.save(&path).expect("saved");
    drop(draft);
    store
        .accept(&nudge(store.document(), p2, 99, "meanwhile"))
        .expect("another writer");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);

    let (mut store, _) = reopen(survived, &chunks);
    let mut draft = Overlay::load(&path, &store).expect("the draft survived");
    assert_eq!(draft.queue().len(), 1);
    assert_eq!(draft.actor(), actor);
    assert_eq!(
        draft.document().placements[&p0].pose.metres()[0],
        0.01,
        "its preview shows it"
    );
    assert_ne!(x_of(&store, p0), 0.01, "and nothing else sees it");
    let published = draft.publish(&mut store).expect("reconnected");
    assert_eq!((published.accepted.len(), published.kept.len()), (1, 0));
    assert_eq!(x_of(&store, p0), 0.01);
    assert!(draft.is_empty());

    let mut draft = Overlay::hold(&store, Kind::Draft, actor);
    draft
        .push(nudge(draft.document(), p0, 20, "offline-first"))
        .expect("queued");
    draft
        .push(nudge(draft.document(), p1, 30, "offline-second"))
        .expect("queued");
    draft
        .push(nudge(draft.document(), p0, 40, "offline-first-again"))
        .expect("queued, reading its own earlier write");
    draft.save(&path).expect("saved");
    store
        .accept(&nudge(store.document(), p1, 31, "changes-what-it-read"))
        .expect("another writer");
    let mut draft = Overlay::load(&path, &store).expect("loaded");
    let published = draft.publish(&mut store).expect("published");
    assert_eq!(published.accepted.len(), 2, "the edits of p0 applied");
    assert_eq!(published.kept.len(), 1);
    assert_eq!(published.kept[0].edit.request.as_ref(), "offline-second");
    assert_eq!(x_of(&store, p0), 0.04);
    assert_eq!(x_of(&store, p1), 0.031, "the other writer's edit stands");
    assert_eq!(draft.kept().len(), 1, "the conflict is kept");
}

/// Completion check 3 of stage 005d, the store's part: a subscriber receives the change set of
/// one move once it is durable and updates the one row it names.
#[test]
fn a_subscriber_receives_the_change_set_of_one_move_and_updates_one_row() {
    let (mut store, _disk, _chunks) = create(doc::grid(100, 4));
    let mut rows: HashMap<SlotId, Pose> = store
        .document()
        .placements
        .iter()
        .map(|(slot, p)| (*slot, p.pose))
        .collect();
    let changes = store.subscribe();
    let slot = nth_slot(store.document(), 42);
    let edit = nudge(store.document(), slot, 7, "subscribed-move");
    store.submit(&edit).expect("appended");
    assert!(changes.try_recv().is_err(), "nothing before it is durable");
    store.commit().expect("acknowledged");
    let change = changes.try_recv().expect("one change set");
    assert!(changes.try_recv().is_err(), "one change set for one edit");
    assert_eq!(change.request.as_ref(), "subscribed-move");
    assert_eq!(change.writes, vec![Field::Pose(slot)]);
    assert_eq!(change.slots(), vec![slot]);
    let mut updated = 0;
    for op in &change.ops {
        if let DocOp::Move { slot, to, .. } = op {
            rows.insert(*slot, *to);
            updated += 1;
        }
    }
    assert_eq!(updated, 1);
    assert_eq!(rows[&slot], store.document().placements[&slot].pose);

    let stale = Edit {
        request: Text::from("refused"),
        ..edit
    };
    assert!(
        store.accept(&stale).is_err(),
        "its move starts where the placement no longer is"
    );
    assert!(
        changes.try_recv().is_err(),
        "a refused edit publishes nothing"
    );
}

/// An edit that selects `to` for occurrence `o`, from what `d` holds.
fn choose(d: &Document, o: &Occurrence, to: doc::Behavior, request: &str) -> Edit {
    Edit {
        request: Text::from(request),
        actor: None,
        ops: vec![DocOp::Select {
            slot: o.placement,
            path: o.path.clone(),
            from: d.behavior(o).cloned(),
            to: Some(to),
        }],
    }
}

/// 02.P04 / 02.W04 on the store (stage 006): two occurrences of one device, built by edits,
/// select different inert models; one binding is edited, the store reopened after a crash with
/// the library that publishes the device absent, the edit undone as a new edit and the store
/// reopened from a snapshot. Object, port and model identities, source and provenance stay; the
/// other occurrence's selection never changes; the only change set names the one binding, and
/// nothing else runs.
#[test]
fn two_device_occurrences_keep_their_own_models_through_an_edit_undo_and_an_offline_reopen() {
    let (example, ids) = doc::sensor_devices();
    let empty = Document {
        definitions: Default::default(),
        placements: Default::default(),
        ..example.clone()
    };
    let (mut store, disk, chunks) = create(empty);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    // The models first: the device requires them.
    let mut build: Vec<DocOp> = [ids.presence, ids.timed, ids.device]
        .into_iter()
        .map(|key| DocOp::Define {
            key,
            definition: example.definitions[&key].clone(),
        })
        .collect();
    build.extend(
        [ids.first, ids.second]
            .into_iter()
            .map(|slot| DocOp::Place {
                slot,
                placement: example.placements[&slot].clone(),
            }),
    );
    store.accept(&edit("build", build)).expect("built");
    assert_eq!(store.document(), &example, "built by edits, as generated");
    let changes = store.subscribe();

    let (a, b) = (Occurrence::top(ids.first), Occurrence::top(ids.second));
    let second = store.document().behavior(&b).cloned();
    assert!(second.is_some());
    let mut edited = store.document().behavior(&a).cloned().expect("selected");
    assert_eq!(edited.parameters[1].name.as_ref(), "range");
    edited.parameters[1].value = Decimal {
        mantissa: 4,
        scale: 0,
    };
    let change = vec![DocOp::Select {
        slot: ids.first,
        path: Vec::new(),
        from: store.document().behavior(&a).cloned(),
        to: Some(edited.clone()),
    }];
    let undo = doc::inverses(&change);
    let accepted = store.accept(&edit("edit-binding", change)).expect("edited");
    assert!(
        accepted.bytes < 300,
        "a binding is one small record: {}",
        accepted.bytes
    );
    let set = changes.try_recv().expect("one change set");
    assert_eq!(set.writes, vec![Field::Behavior(ids.first, Vec::new())]);
    assert_eq!(set.slots(), vec![ids.first]);
    assert!(changes.try_recv().is_err(), "one change set for one edit");

    // Reopened offline: only this store is read.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    let held = store.document();
    assert_eq!(held.behavior(&a), Some(&edited));
    assert_eq!(
        held.behavior(&b).cloned(),
        second,
        "the other copy kept its own"
    );
    let device = &held.definitions[&ids.device];
    assert_eq!(device.part, ids.sensor);
    assert_eq!(device.source, Some(ids.library));
    assert_eq!(
        device
            .interface()
            .map(|i| i.ports.iter().map(|p| p.id).collect::<Vec<_>>()),
        Some(ids.ports.to_vec())
    );
    for (key, object) in [
        (ids.presence, ids.presence_model),
        (ids.timed, ids.timed_model),
    ] {
        let model = &held.definitions[&key];
        assert_eq!(model.part, object);
        assert_eq!(model.source, Some(ids.library));
        assert_eq!(
            model.behavior_model().map(|m| (m.version, m.provenance)),
            Some((1, doc::Provenance::Authored))
        );
    }
    assert_eq!(held.behavior_status(&a), doc::Status::Current);

    // Undone as a new edit, snapshotted and reopened: the document is the generated one again.
    store.accept(&edit("undo-binding", undo)).expect("undone");
    store.snapshot().expect("snapshot");
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document(), &example);
    assert_eq!(store.revision(), revision);
    assert!(store.document().validate().is_ok());
}

/// 02.P04's late accepted-base conflict (stage 006): two writers hold one revision. One switches
/// the first occurrence's model; the other, publishing later, widens the same occurrence's
/// binding, holds the second occurrence's longer and moves the first placement. The late edit of
/// the same binding is kept as a conflict naming the edit that changed it; the edits of another
/// binding and of the pose land.
#[test]
fn a_late_selection_on_an_accepted_base_is_kept_and_the_other_occurrence_lands() {
    let (example, ids) = doc::sensor_devices();
    let (mut store, _disk, _chunks) = create(example);
    let (a, b) = (Occurrence::top(ids.first), Occurrence::top(ids.second));
    let timed = doc::Behavior {
        model: ids.timed_model,
        revision: ids.timed,
        parameters: store.document().definitions[&ids.timed]
            .behavior_model()
            .expect("a model")
            .defaults(),
    };

    let mut mine = Overlay::hold(&store, Kind::Draft, None);
    let mut theirs = Overlay::hold(&store, Kind::Draft, Some(Pid::generate()));
    mine.push(choose(mine.document(), &a, timed, "mine-switches-first"))
        .expect("queued");
    let mut wider = theirs.document().behavior(&a).cloned().expect("selected");
    wider.parameters[0].value = Decimal {
        mantissa: 120,
        scale: 0,
    };
    theirs
        .push(choose(theirs.document(), &a, wider, "theirs-widens-first"))
        .expect("queued");
    let mut longer = theirs.document().behavior(&b).cloned().expect("selected");
    assert_eq!(longer.parameters[0].name.as_ref(), "hold");
    longer.parameters[0].value = Decimal {
        mantissa: 9,
        scale: 0,
    };
    theirs
        .push(choose(
            theirs.document(),
            &b,
            longer.clone(),
            "theirs-holds-second",
        ))
        .expect("queued");
    theirs
        .push(nudge(
            theirs.document(),
            ids.first,
            250,
            "theirs-moves-first",
        ))
        .expect("queued");

    let published = mine.publish(&mut store).expect("published");
    assert_eq!((published.accepted.len(), published.kept.len()), (1, 0));
    let published = theirs.publish(&mut store).expect("published");
    assert_eq!(
        published.accepted.len(),
        2,
        "the other binding and the move land"
    );
    assert_eq!(published.kept.len(), 1);
    let kept = &published.kept[0];
    assert_eq!(kept.edit.request.as_ref(), "theirs-widens-first");
    let Why::Changed(changed) = &kept.why else {
        panic!("a conflict, not {:?}", kept.why);
    };
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].field, Field::Behavior(ids.first, Vec::new()));
    let winner = store
        .receipt_at(changed[0].by)
        .expect("the edit that changed it");
    assert_eq!(winner.request.as_ref(), "mine-switches-first");
    assert_eq!(
        store.document().behavior(&a).map(|s| s.model),
        Some(ids.timed_model)
    );
    assert_eq!(store.document().behavior(&b), Some(&longer));
    assert_eq!(x_of(&store, ids.first), 0.25);
    assert_eq!(theirs.kept().len(), 1, "the conflict is kept");
}

/// Updating the source marks the dependent selection stale, and a reopen keeps both the older
/// selection and the newer revision (stage 006).
#[test]
fn a_source_update_marks_the_selection_stale_and_survives_a_reopen() {
    let (example, ids) = doc::sensor_devices();
    let (mut store, disk, chunks) = create(example);
    let (key, newer) = doc::updated_presence(&ids);
    store
        .accept(&Edit {
            request: Text::from("source-update"),
            actor: None,
            ops: vec![DocOp::Define {
                key,
                definition: newer,
            }],
        })
        .expect("updated");
    let (a, b) = (Occurrence::top(ids.first), Occurrence::top(ids.second));
    assert_eq!(
        store.document().behavior_status(&a),
        doc::Status::Stale { newer: key }
    );
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, _) = reopen(survived, &chunks);
    assert_eq!(
        store.document().behavior_status(&a),
        doc::Status::Stale { newer: key }
    );
    assert_eq!(
        store.document().behavior(&a).map(|s| s.revision),
        Some(ids.presence)
    );
    assert_eq!(store.document().behavior_status(&b), doc::Status::Current);
}

/// Stage 007: fixture B13's frames, each declaring its unit, built by edits; the canvas
/// calibrated, the carrier moved, a unit declared and the chain of sixteen nested frames added,
/// each one edit through the store; reopened after a crash, then undone, snapshotted and
/// reopened from the chunks: every unit, the calibration and every pose come back.
#[test]
fn frames_that_declare_units_and_a_calibration_survive_a_crash_and_a_snapshot() {
    let (example, ids) = doc::distant_closeups();
    let empty = Document {
        definitions: Default::default(),
        placements: Default::default(),
        ..example.clone()
    };
    let (mut store, disk, chunks) = create(empty);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let mut build: Vec<DocOp> = example
        .definitions
        .iter()
        .map(|(key, definition)| DocOp::Define {
            key: *key,
            definition: definition.clone(),
        })
        .collect();
    // Frame parents before their children.
    for slot in [
        ids.parent,
        ids.carrier,
        ids.a,
        ids.b,
        ids.gauge[0],
        ids.gauge[1],
        ids.gap[0],
        ids.gap[1],
    ] {
        build.push(DocOp::Place {
            slot,
            placement: example.placements[&slot].clone(),
        });
    }
    store.accept(&edit("build", build)).expect("built");
    assert_eq!(store.document(), &example, "built by edits, as generated");
    let changes = store.subscribe();

    let calibrated = doc::Calibration {
        magnification: Decimal {
            mantissa: 1_000_000,
            scale: 0,
        },
        ..doc::Calibration::DEFAULT
    };
    store
        .accept(&edit(
            "calibrate",
            vec![DocOp::Calibrate {
                from: doc::Calibration::DEFAULT,
                to: calibrated,
            }],
        ))
        .expect("calibrated");
    let set = changes.try_recv().expect("one change set");
    assert_eq!(set.writes, vec![Field::Calibration]);
    let carrier = store.document().placements[&ids.carrier].pose;
    let moved = carrier.moved_to([
        Coordinate::typed(Decimal {
            mantissa: 1_505_978_707,
            scale: 1,
        }),
        Coordinate::typed(Decimal {
            mantissa: -250_000,
            scale: 0,
        }),
        Coordinate::binary(0.0),
    ]);
    store
        .accept(&edit(
            "move-carrier",
            vec![DocOp::Move {
                slot: ids.carrier,
                from: carrier,
                to: moved,
            }],
        ))
        .expect("moved");
    let declared = vec![DocOp::Declare {
        slot: ids.b,
        from: Some(doc::FrameUnit::power_of_ten(-9)),
        to: Some(doc::FrameUnit::power_of_ten(-10)),
    }];
    let undo_declared = doc::inverses(&declared);
    store.accept(&edit("declare", declared)).expect("declared");
    let (chain_ops, chain) = doc::nested_chain();
    store.accept(&edit("chain", chain_ops)).expect("chained");
    let expected = store.document().clone();

    // A crash: the log brings every edit back.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(store.document(), &expected);
    assert_eq!(store.document().calibration, calibrated);
    assert_eq!(
        store.document().placements[&ids.b].unit,
        Some(doc::FrameUnit::power_of_ten(-10))
    );
    assert_eq!(doc::NestedChain::find(store.document()), Some(chain));

    // Undone as a new edit, snapshotted and reopened from the chunks.
    store
        .accept(&edit("undo-declare", undo_declared))
        .expect("undone");
    store.snapshot().expect("snapshot");
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.revision(), revision);
    let held = store.document();
    assert_eq!(held.calibration, calibrated);
    assert_eq!(
        held.placements[&ids.b].unit,
        Some(doc::FrameUnit::power_of_ten(-9))
    );
    assert_eq!(held.placements[&ids.carrier].pose, moved);
    assert_eq!(held.placements[&ids.a], example.placements[&ids.a]);
    assert!(held.validate().is_ok());
}

/// The column ids of the placement leaf of `doc`, which must fit in one leaf.
fn placement_columns(doc: &Document) -> Vec<u8> {
    let (_, written) = tree::Tree::of(doc).chunks(doc, &|_: &Hash| false);
    let leaf = written
        .iter()
        .find(|(_, bytes)| bytes.first() == Some(&1))
        .expect("one placement leaf");
    let mut r = crate::codec::Reader::new(&leaf.1[1..]);
    assert_eq!(r.var(), Ok(doc.placements.len() as u64));
    let n = r.var().expect("a column count");
    let mut columns = Vec::new();
    for _ in 0..n {
        columns.push(r.u8().expect("a column id"));
        assert_eq!(r.u8(), Ok(1), "version 1");
        let _column = r.bytes().expect("a column");
    }
    assert_eq!(r.finish(), Ok(()));
    columns
}

/// The placement record keeps old revisions: a document none of whose placements holds an
/// optional field keeps stage 005c's placement leaf, ten columns with ids 1 to 10, so its bytes
/// and its revision are the ones it had; a leaf adds only the columns of the fields its
/// placements hold, and losing them gives the plain revision back.
#[test]
fn a_plain_document_keeps_the_placement_leaf_of_stage_005c() {
    let (plain, ids) = doc::bracket_assembly();
    assert!(
        plain
            .placements
            .values()
            .all(|p| p.behaviors.is_empty() && p.unit.is_none()),
        "a plain document"
    );
    let base: Vec<u8> = (1..=10).collect();
    assert_eq!(placement_columns(&plain), base);
    let revision = tree::Tree::of(&plain).revision(&plain);

    let mut measured = plain.clone();
    if let Some(p) = measured.placements.get_mut(&ids.first) {
        p.unit = Some(doc::FrameUnit::power_of_ten(-3));
    }
    let with_unit: Vec<u8> = (1..=10).chain([12]).collect();
    assert_eq!(placement_columns(&measured), with_unit);
    assert_ne!(tree::Tree::of(&measured).revision(&measured), revision);

    let mut store = create(measured).0;
    let was = store.document().placements[&ids.first].unit;
    store
        .accept(&Edit {
            request: Text::from("clear-unit"),
            actor: None,
            ops: vec![DocOp::Declare {
                slot: ids.first,
                from: was,
                to: None,
            }],
        })
        .expect("cleared");
    assert_eq!(store.document(), &plain);
    assert_eq!(
        store.revision(),
        revision,
        "the plain revision, byte for byte"
    );
}

/// The placement record through the store: placements with no optional field, with behavior
/// selections, with a unit and with both are placed (tags 10 and 40), read back from the log
/// after a crash, removed and placed again (tags 41 and 40), and read back from a snapshot's
/// chunks.
#[test]
fn placement_records_survive_a_crash_and_a_snapshot() {
    let (example, ids) = doc::sensor_devices();
    let empty = Document {
        definitions: Default::default(),
        placements: Default::default(),
        ..example.clone()
    };
    let (mut store, disk, chunks) = create(empty);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let selecting = example.placements[&ids.first].clone();
    assert!(!selecting.behaviors.is_empty(), "the fixture selects");
    let micro = Some(doc::FrameUnit::power_of_ten(-6));
    let combinations = [
        Placement {
            behaviors: Vec::new(),
            unit: None,
            ..selecting.clone()
        },
        Placement {
            unit: None,
            ..selecting.clone()
        },
        Placement {
            behaviors: Vec::new(),
            unit: micro,
            ..selecting.clone()
        },
        Placement {
            unit: micro,
            ..selecting.clone()
        },
    ];
    let slots: Vec<SlotId> = combinations.iter().map(|_| SlotId::generate()).collect();
    // The models first: the device requires them.
    let mut build: Vec<DocOp> = [ids.presence, ids.timed, ids.device]
        .into_iter()
        .map(|key| DocOp::Define {
            key,
            definition: example.definitions[&key].clone(),
        })
        .collect();
    build.extend(
        slots
            .iter()
            .zip(&combinations)
            .map(|(slot, placement)| DocOp::Place {
                slot: *slot,
                placement: placement.clone(),
            }),
    );
    let tags: Vec<u8> = build[3..]
        .iter()
        .map(|op| crate::codec::encode(op)[0])
        .collect();
    assert_eq!(tags, vec![10, 40, 40, 40]);
    store.accept(&edit("build", build)).expect("built");
    let expected = store.document().clone();
    for (slot, placement) in slots.iter().zip(&combinations) {
        assert_eq!(&expected.placements[slot], placement);
    }

    // A crash: the log's records read back.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(store.document(), &expected);

    // Removed and placed again, then snapshotted and reopened from the chunks.
    let both = slots[3];
    let was = store.document().placements[&both].clone();
    let remove = DocOp::Remove {
        slot: both,
        was: was.clone(),
    };
    assert_eq!(crate::codec::encode(&remove)[0], 41);
    store
        .accept(&edit("remove", vec![remove]))
        .expect("removed");
    store
        .accept(&edit(
            "again",
            vec![DocOp::Place {
                slot: both,
                placement: was,
            }],
        ))
        .expect("placed again");
    assert_eq!(store.document(), &expected);
    store.snapshot().expect("snapshot");
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.revision(), revision);
    assert_eq!(store.document(), &expected);
    assert_eq!(
        placement_columns(store.document()),
        (1..=12).collect::<Vec<u8>>()
    );
}

/// Stage 034, completion check 1 on the one store: the arm mechanism's shoulder posed to its
/// upper limit as one edit (the relations and the pose they solve to), reopened from its log and
/// from a snapshot with the joint at the limit, its writer and the arm's pose unchanged; an
/// unsupported loop and one relation too many are refused before acceptance and the store is
/// unchanged.
#[test]
fn a_joint_posed_to_its_limit_reopens_at_it_and_refused_relations_change_nothing() {
    use lince_scene::doc::relation::{self, Motion, SHOULDER_LIMITS, Writer as JointWriter};
    let (example, ids) = doc::arm_mechanism();
    let (mut store, disk, chunks) = create(example);
    let ops = relation::pose(
        store.document(),
        ids.arm,
        "Shoulder",
        SHOULDER_LIMITS.upper,
        JointWriter::Author,
    )
    .expect("posed at the limit");
    assert_eq!(
        doc::field::writes(&ops),
        vec![Field::Pose(ids.arm), Field::Relations(ids.arm)]
    );
    store
        .accept(&Edit {
            request: Text::from("pose-shoulder"),
            actor: None,
            ops,
        })
        .expect("accepted");
    let posed = store.document().clone();
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    // The reopened store writes to a disk of its own: the snapshot below is taken there, so the
    // second crash must be of that disk, not of the first one.
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document(), &posed);
    assert_eq!(store.revision(), revision);
    let joints = relation::joints(store.document());
    assert_eq!(joints.len(), 1);
    assert_eq!(joints[0].1.value, SHOULDER_LIMITS.upper);
    assert_eq!(joints[0].1.writer, JointWriter::Author);
    assert!(relation::residual(store.document(), ids.arm) < relation::TOLERANCE);
    let carriage = store.document().frame(ids.carriage).expect("framed");
    assert!(close(
        carriage.metres(),
        [0.0, relation::CARRIAGE_STOP, relation::SHOULDER_HEIGHT]
    ));

    // Refused before acceptance: nothing reaches the store.
    let seq = store.next_seq();
    let tie = relation::relation(
        "Tie",
        ids.base,
        Motion::Coincident,
        Pose::IDENTITY,
        Pose::IDENTITY,
    );
    assert!(matches!(
        relation::add(store.document(), ids.carriage, tie),
        Err(relation::Diagnostic::Loop { .. })
    ));
    let pin = relation::relation(
        "Pin",
        ids.arm,
        Motion::Coincident,
        Pose::IDENTITY,
        relation::rail_frame(),
    );
    assert!(matches!(
        relation::add(store.document(), ids.carriage, pin.clone()),
        Err(relation::Diagnostic::OverConstrained { .. })
    ));
    // The same relation sent by hand is refused by the store.
    let mut held = store.document().placements[&ids.carriage].relations.clone();
    let from = held.clone();
    held.push(pin);
    let refused = store.accept(&Edit {
        request: Text::from("pin-by-hand"),
        actor: None,
        ops: vec![DocOp::Relate {
            slot: ids.carriage,
            from,
            to: held,
        }],
    });
    assert!(refused.is_err());
    assert_eq!(store.next_seq(), seq);
    assert_eq!(store.document(), &posed);

    // A snapshot reads back with the relations' column.
    store.snapshot().expect("snapshot");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert_eq!(opened.replayed, 0);
    assert_eq!(store.document(), &posed);
    assert_eq!(store.revision(), revision);
}

/// Stage 062, completion check 1 on the one store: the jointed arm's finish edited as one edit,
/// reopened from the log and from a snapshot with its history, its anchor and its joint as they
/// were accepted; an invalid history is refused by the store and changes nothing.
#[test]
fn an_edited_finish_reopens_with_its_history_and_its_mate() {
    use lince_scene::doc::finish::{Anchor, BOTTOM, Feature, Shape};
    let shape = |radius: f64| Shape {
        features: vec![
            Feature::Block {
                size: [0.4, 0.05, 0.03],
            },
            Feature::Fillet { radius },
        ],
        anchors: vec![Anchor {
            relation: Text::from("Shoulder"),
            face: BOTTOM,
        }],
    };
    let (mut example, ids) = doc::arm_mechanism();
    if let Some(arm) = example.placements.get_mut(&ids.arm) {
        arm.shape = Some(shape(0.005));
    }
    let (mut store, disk, chunks) = create(example);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let finish = vec![DocOp::Shape {
        slot: ids.arm,
        from: Some(shape(0.005)),
        to: Some(shape(0.008)),
    }];
    store.accept(&edit("fillet-8", finish)).expect("accepted");
    let edited = store.document().clone();
    let revision = store.revision();
    let seq = store.next_seq();
    let mut invalid = shape(0.008);
    invalid.features.push(Feature::Block { size: [1.0; 3] });
    let refused = store.accept(&edit(
        "two-blocks",
        vec![DocOp::Shape {
            slot: ids.arm,
            from: Some(shape(0.008)),
            to: Some(invalid),
        }],
    ));
    assert!(refused.is_err());
    assert_eq!(store.next_seq(), seq);
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    // The snapshot below is taken on the reopened store's own disk; crash that one.
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document(), &edited);
    assert_eq!(store.revision(), revision);
    assert_eq!(
        store.document().placements[&ids.arm].shape,
        Some(shape(0.008))
    );
    assert_eq!(store.document().placements[&ids.arm].relations.len(), 1);
    store.snapshot().expect("snapshot");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, _) = reopen(survived, &chunks);
    assert_eq!(store.document(), &edited);
    assert_eq!(store.revision(), revision);
}

/// The completion check of stage 036 on the store: a garment changed on one of two copies of the
/// supplied character is saved as one edit and survives a reopen; the two appearances compare
/// different and the shared definition reads back as supplied. Changing the other copy alike
/// reuses the same variant (D07.4: identical variants merge).
#[test]
fn a_garment_changed_on_one_copy_saves_and_reopens_with_the_shared_definition_unchanged() {
    use lince_scene::doc::character::{self, Change, Starter};
    let ids = Starter::ids();
    let (example, [a, b]) = character::starter_character();
    let (mut store, disk, chunks) = create(example);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let wool = Change::Material {
        item: ids.jacket_slot,
        material: ids.wool,
    };
    let ops = character::customize(store.document(), a, wool).expect("changed");
    store.accept(&edit("wool", ops)).expect("saved");
    let variant = store.document().placements[&a].definition;
    assert_ne!(variant, ids.character);

    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (mut store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    let doc = store.document();
    assert!(doc.validate().is_ok());
    assert_eq!(doc.placements[&a].definition, variant);
    assert_eq!(doc.placements[&b].definition, ids.character);
    assert!(character::shared_unchanged(doc), "the shared definition");
    assert_eq!(
        character::differences(doc, variant, ids.character),
        vec!["Jacket material".to_string()]
    );
    assert!(character::describe(doc, variant).starts_with("Jacket in Wool"));
    assert!(character::describe(doc, ids.character).starts_with("Jacket in Cotton"));
    assert_eq!(character::operations(doc, variant), vec![wool]);

    let merged = character::customize(store.document(), b, wool).expect("changed");
    store.accept(&edit("wool-again", merged)).expect("saved");
    assert_eq!(
        store.document().placements[&b].definition,
        variant,
        "identical variants merge"
    );
    assert_eq!(character::variants(store.document()), 2);
    assert!(character::shared_unchanged(store.document()));
}

/// Stage 037, completion check 1 on the one store: each fixture's end effector moved through a
/// supported pose (one edit of the joints, written by the rig), an unreachable target refused with
/// nothing written, then the pose undone as a new edit; reopened, both models are in their
/// previous configuration and the store's revision is the first one again.
#[test]
fn an_end_effector_posed_refused_and_undone_reopens_in_the_previous_configuration() {
    use lince_scene::doc::relation::Writer as JointWriter;
    use lince_scene::doc::rig::{self, HAND, TIP};
    let (example, ids) = rig::posable_models();
    let (mut store, disk, chunks) = create(example.clone());
    let first = store.revision();
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let mut undo = Vec::new();
    for (end, effector, goal) in [
        (ids.forearm, HAND, vec![0.4, 0.9]),
        (ids.extension, TIP, vec![0.2, -0.3, 0.5, 0.15]),
    ] {
        let doc = store.document();
        let chain = rig::chain(doc, end, effector).expect("a chain");
        let target = rig::effector(doc, &chain, &goal);
        let solve = if chain.links.len() == 2 {
            rig::two_bone(doc, &chain, target).expect("two bones")
        } else {
            rig::reach(doc, &chain, target)
        };
        assert!(solve.reached && solve.within_limits, "{solve:?}");
        let ops = rig::ops(doc, &chain, &solve.values, JointWriter::Rig);
        undo.push(doc::inverses(&ops));
        let seq = store.next_seq();
        store
            .accept(&edit(&format!("pose-{seq}"), ops))
            .expect("posed");
        let doc = store.document();
        let chain = rig::chain(doc, end, effector).expect("a chain");
        let far = [target[0] + 9.0, target[1], target[2]];
        let refused = if chain.links.len() == 2 {
            rig::two_bone(doc, &chain, far).expect("two bones")
        } else {
            rig::reach(doc, &chain, far)
        };
        assert!(!refused.reached);
        assert_eq!(
            store.next_seq(),
            seq + 1,
            "nothing written for the unreachable target"
        );
    }
    for (i, ops) in undo.into_iter().rev().enumerate() {
        store
            .accept(&edit(&format!("undo-{i}"), ops))
            .expect("undone");
    }
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document(), &example);
    assert_eq!(store.revision(), first);
}

/// Stage 076: an occurrence hidden in one placement, and a placement made with one hidden, read
/// back from the log, then from a snapshot (leaf column 15).
#[test]
fn hidden_occurrences_read_back_from_the_log_and_from_a_snapshot() {
    let (example, ids) = doc::bracket_assembly();
    let (mut store, disk, chunks) = create(example);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    store
        .accept(&edit(
            "hide",
            vec![DocOp::Hide {
                slot: ids.first,
                path: vec![ids.bolt],
                from: false,
                to: true,
            }],
        ))
        .expect("hidden");
    let copy = SlotId::generate();
    let placement = store.document().placements[&ids.first].clone();
    store
        .accept(&edit(
            "copy",
            vec![DocOp::Place {
                slot: copy,
                placement,
            }],
        ))
        .expect("placed");
    let expected = store.document().clone();
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(opened.replayed, 2);
    assert_eq!(store.document(), &expected);
    assert_eq!(store.revision(), revision);
    assert!(store.document().hidden(&Occurrence {
        placement: copy,
        path: vec![ids.bolt],
    }));
    assert!(!store.document().hidden(&Occurrence {
        placement: ids.second,
        path: vec![ids.bolt],
    }));

    store.snapshot().expect("snapshot");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, opened) = reopen(survived, &chunks);
    assert_eq!(opened.replayed, 0);
    assert_eq!(store.document(), &expected);
    assert_eq!(store.revision(), revision);
}

/// Completion check 1 of stage 022, on the store: a Sand mounted on a wall's face, the wall
/// turned, then the store reopened after a crash and again from a snapshot: the mount is the
/// same local attachment and the Sand stands where the turned wall carries it. The wall removed
/// (the mount detached first, keeping its last pose) and the store reopened: the Sand stands at
/// that pose, its mount waiting for repair.
#[test]
fn a_mount_on_a_turned_wall_reopens_attached_and_its_removal_reopens_repairable() {
    use lince_scene::doc::mount::{wall_and_sand, wall_surface};
    use lince_scene::doc::surface::FRONT;

    let (example, ids) = wall_and_sand();
    let (mut store, disk, chunks) = create(example);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let document = store.document();
    let pose = document.frame(ids.sand).expect("placed");
    let mount =
        doc::mount_at(document, &pose, ids.wall, &wall_surface(1), FRONT).expect("on the front");
    let mounted = store
        .accept(&edit(
            "mount",
            vec![DocOp::Mount {
                slot: ids.sand,
                from: None,
                to: Some(mount),
            }],
        ))
        .expect("mounted");
    assert!(
        mounted.bytes < 400,
        "a mount is one small record: {}",
        mounted.bytes
    );
    let from = store.document().placements[&ids.wall].pose;
    store
        .accept(&edit(
            "turn",
            vec![DocOp::Move {
                slot: ids.wall,
                from,
                to: from.turned_to(from_degrees([0.0, 90.0, 0.0])),
            }],
        ))
        .expect("turned");
    let carried = store.document().frame(ids.sand).expect("framed");
    assert!(
        close(carried.metres(), [0.06, 1.2, -2.3]),
        "{:?}",
        carried.metres()
    );

    // Reopened from the log after a crash.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document().placements[&ids.sand].mount, Some(mount));
    assert_eq!(store.document().frame(ids.sand).expect("framed"), carried);

    // Reopened from a snapshot: the mount column reads back.
    store.snapshot().expect("snapshot");
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(opened.replayed, 0);
    assert_eq!(store.revision(), revision);
    assert_eq!(store.document().placements[&ids.sand].mount, Some(mount));
    assert_eq!(store.document().frame(ids.sand).expect("framed"), carried);

    // The wall removed: the mount detached with its last pose in the same edit.
    let wall = store.document().placements[&ids.wall].clone();
    store
        .accept(&edit(
            "remove",
            vec![
                DocOp::Mount {
                    slot: ids.sand,
                    from: Some(mount),
                    to: Some(mount.detached(carried)),
                },
                DocOp::Remove {
                    slot: ids.wall,
                    was: wall,
                },
            ],
        ))
        .expect("removed");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, _) = reopen(survived, &chunks);
    let held = store.document().placements[&ids.sand]
        .mount
        .expect("still mounted");
    assert!(!held.attached, "waits for repair");
    assert_eq!(held.last, carried);
    assert_eq!(held.face, FRONT);
    assert!(close(
        store.document().frame(ids.sand).expect("framed").metres(),
        carried.metres()
    ));
    assert!(!store.document().placements.contains_key(&ids.wall));
    assert!(store.document().validate().is_ok());
}

/// Stage 028, completion check 1 on the store: a measured opening made in the room's wall is
/// saved (one accepted edit), the store reopened after a crash and again from a snapshot holds
/// the opening exactly, and undoing the edit (its inverse accepted as a new edit) leaves the
/// plain wall, which a reopen keeps. A length change after the opening reopens as well.
#[test]
fn a_wall_opening_is_saved_reopened_and_undone() {
    use lince_scene::doc::wall::{Length, room_wall};

    let (example, ids) = room_wall();
    let (mut store, disk, chunks) = create(example);
    let edit = |request: &str, ops: Vec<DocOp>| Edit {
        request: Text::from(request),
        actor: None,
        ops,
    };
    let plain = store.document().placements[&ids.wall]
        .wall
        .clone()
        .expect("a wall");
    let mm = Length::mm;
    let (opened_wall, id) = plain
        .with_opening(mm(1_000), mm(900), mm(1_200), mm(1_200))
        .expect("opening");
    let ops = vec![DocOp::Wall {
        slot: ids.wall,
        from: Some(plain.clone()),
        to: Some(opened_wall.clone()),
    }];
    let undo = doc::inverses(&ops);
    let saved = store.accept(&edit("opening", ops)).expect("saved");
    assert!(
        saved.bytes < 400,
        "an opening is one small record: {}",
        saved.bytes
    );

    // Reopened from the log after a crash.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    let held = store.document().placements[&ids.wall].wall.clone();
    assert_eq!(held.as_ref(), Some(&opened_wall));
    let o = opened_wall.opening(id).expect("the opening");
    assert_eq!(
        (o.x, o.sill, o.width, o.height),
        (mm(1_000), mm(900), mm(1_200), mm(1_200))
    );

    // Reopened from a snapshot: the wall column reads back.
    store.snapshot().expect("snapshot");
    let revision = store.revision();
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, opened) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(opened.replayed, 0);
    assert_eq!(store.revision(), revision);
    assert_eq!(
        store.document().placements[&ids.wall].wall.as_ref(),
        Some(&opened_wall)
    );

    // Undone: the inverse accepted as a new edit; a stale undo is refused.
    store.accept(&edit("undo", undo.clone())).expect("undone");
    assert_eq!(
        store.document().placements[&ids.wall].wall.as_ref(),
        Some(&plain)
    );
    assert!(store.accept(&edit("undo again", undo)).is_err());
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(
        store.document().placements[&ids.wall].wall.as_ref(),
        Some(&plain)
    );

    // The opening again, then a longer wall: both reopen.
    let longer = opened_wall.with_length(mm(4_000)).expect("longer");
    store
        .accept(&edit(
            "opening again",
            vec![DocOp::Wall {
                slot: ids.wall,
                from: Some(plain),
                to: Some(opened_wall.clone()),
            }],
        ))
        .expect("opened again");
    store
        .accept(&edit(
            "longer",
            vec![DocOp::Wall {
                slot: ids.wall,
                from: Some(opened_wall),
                to: Some(longer.clone()),
            }],
        ))
        .expect("longer");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (store, _) = reopen(survived, &chunks);
    assert_eq!(
        store.document().placements[&ids.wall].wall.as_ref(),
        Some(&longer)
    );
}

/// Stage 02's placement key on the one store: given by one op (tag 47) to one placement, read
/// back from the log after a crash and from a snapshot's chunks in its own leaf column (25), and
/// refused for a second placement; taking it away gives the plain revision back.
#[test]
fn a_placement_key_survives_a_crash_and_a_snapshot() {
    let (plain, ids) = doc::bracket_assembly();
    let revision = tree::Tree::of(&plain).revision(&plain);
    let (mut store, disk, chunks) = create(plain.clone());
    let name = DocOp::Key {
        slot: ids.first,
        from: None,
        to: Some(Text::from("head-test")),
    };
    assert_eq!(crate::codec::encode(&name)[0], 47);
    store
        .accept(&Edit {
            request: Text::from("name"),
            actor: None,
            ops: vec![name],
        })
        .expect("named");
    let expected = store.document().clone();
    assert_eq!(
        expected.placements[&ids.first].key.as_deref(),
        Some("head-test")
    );

    // A second placement cannot take the same key: the store is unchanged.
    assert!(
        store
            .accept(&Edit {
                request: Text::from("twice"),
                actor: None,
                ops: vec![DocOp::Key {
                    slot: ids.second,
                    from: None,
                    to: Some(Text::from("head-test")),
                }],
            })
            .is_err()
    );
    assert_eq!(store.document(), &expected);

    // The log reads it back after a crash.
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let storage = MemStorage::new(survived);
    let disk = Arc::clone(&storage.disk);
    let (mut store, _) = ModelStore::open(storage, chunks.clone()).expect("open");
    assert_eq!(store.document(), &expected);

    // So do a snapshot's chunks, with the key in its own column after stage 005c's ten.
    store.snapshot().expect("snapshot");
    let survived = disk.lock().expect("disk").process_crash();
    drop(store);
    let (mut store, opened) = reopen(survived, &chunks);
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.document(), &expected);
    assert_eq!(
        placement_columns(store.document()),
        (1..=10).chain([25]).collect::<Vec<u8>>()
    );

    // Taking it away is the plain document, byte for byte.
    store
        .accept(&Edit {
            request: Text::from("unname"),
            actor: None,
            ops: vec![DocOp::Key {
                slot: ids.first,
                from: Some(Text::from("head-test")),
                to: None,
            }],
        })
        .expect("unnamed");
    assert_eq!(store.document(), &plain);
    assert_eq!(store.revision(), revision);
}
