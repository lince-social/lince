//! The model store against a disk that crashes: the completion checks of stage 005b that a unit
//! test can make (fixture B45).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lince_scene::doc::{self, Coordinate, Decimal, DocOp, Document, Placement, apply_all};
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

fn nth_slot(doc: &Document, n: usize) -> Pid {
    *doc.placements.keys().nth(n).expect("a placement")
}

/// An edit that moves the placement in `slot` to `x_mm` millimetres along X.
fn nudge(doc: &Document, slot: Pid, x_mm: i128, request: &str) -> Edit {
    let from = doc.placements[&slot].metres;
    let mut to = from;
    to[0] = Coordinate::typed(Decimal {
        mantissa: x_mm,
        scale: 3,
    });
    Edit {
        request: Text::from(request),
        actor: None,
        ops: vec![DocOp::Move { slot, from, to }],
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
    let extra = Pid::generate();
    let placement = Placement {
        definition: *start.definitions.keys().next().expect("a definition"),
        metres: [Coordinate::binary(1.5); 3],
        record: Some(Pid::generate()),
    };
    b.accept(&Edit {
        request: Text::from("b2"),
        actor: None,
        ops: vec![DocOp::Place {
            slot: extra,
            placement,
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
            placement: *placement,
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
