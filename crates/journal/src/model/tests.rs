//! The model store against a disk that crashes: the completion checks of stage 005b that a unit
//! test can make (fixture B45), and stage 005c's assembly placed twice, overridden, undone and
//! reopened.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lince_scene::doc::{
    self, Coordinate, Decimal, DocOp, Document, Occurrence, Placement, Pose, apply_all,
    from_degrees, to_degrees,
};
use lince_scene::ids::{RecordId, SlotId};
use lince_scene::model::Text;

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
        largest = largest.max(accepted.bytes);
    }
    times.sort_unstable();
    let p95 = times[times.len() * 95 / 100];
    eprintln!(
        "one move among 10,000: largest record {largest} B, acknowledged p50 {:?}, p95 {p95:?}, max {:?}",
        times[times.len() / 2],
        times[times.len() - 1]
    );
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
    let mount = doc::mount_at(document, &pose, ids.wall, &wall_surface(1), FRONT)
        .expect("on the front");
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
    assert!(mounted.bytes < 400, "a mount is one small record: {}", mounted.bytes);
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
    assert!(close(carried.metres(), [0.06, 1.2, -2.3]), "{:?}", carried.metres());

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
