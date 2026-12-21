//! Ailuros Authoring: one accepted edit names a scene revision and the exact bytes of every source
//! file it left, as immutable, content-addressed blobs; a scene-only edit keeps the same files;
//! a source edit changes and removes files; and the store reopened after a snapshot, with no
//! log before it, gives back every revision's files exactly. A blob whose bytes were damaged on
//! disk is refused, never returned.
//!
//! The expected files are the bytes this test wrote, compared as they were given.

use std::collections::BTreeMap;

use lince_journal::model::accept::Guard;
use lince_journal::model::codec::Edit;
use lince_journal::model::overlay::{Kind, Overlay};
use lince_journal::model::sources::{self, SourceChange};
use lince_journal::model::store::{ModelStore, Refusal};
use lince_scene::doc::{Definition, DefinitionKind, DocOp, Document};
use lince_scene::ids::{ObjectId, RevisionId};
use lince_scene::model::Text;
use tempfile::tempdir;

fn edit(request: &str, ops: Vec<DocOp>) -> Edit {
    Edit {
        request: Text::from(request),
        actor: None,
        ops,
    }
}

fn define(name: &str) -> DocOp {
    DocOp::Define {
        key: RevisionId::generate(),
        definition: Definition {
            part: ObjectId::generate(),
            name: Text::from(name),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: Default::default(),
        },
    }
}

fn change(path: &str, bytes: Option<&[u8]>) -> SourceChange {
    (Text::from(path), bytes.map(<[u8]>::to_vec))
}

fn files(pairs: &[(&str, &[u8])]) -> BTreeMap<Text, Vec<u8>> {
    pairs
        .iter()
        .map(|(path, bytes)| (Text::from(*path), bytes.to_vec()))
        .collect()
}

#[test]
fn a_scene_root_carries_its_source_blobs_through_a_snapshot_and_a_reopen() {
    let dir = tempdir().expect("a scratch directory");
    let sheet: &[u8] = b"(kicad_sch (version 20250114))\n";
    let sheet_2: &[u8] = b"(kicad_sch (version 20250114) (paper \"A4\"))\n";
    let layout: &[u8] = b"{\"schema\": \"ailuros.bench-layout/1\"}\n";
    let recipe: &[u8] = b"{\"schema\": \"ailuros.experiment/1\"}\n";

    let mut store = ModelStore::create_dir(dir.path(), Document::new()).expect("a store");
    assert_eq!(store.sources(), None, "no source before the first source edit");

    // One edit: a scene change and two disciplines' files, together.
    let first = store
        .accept_sourced(
            &edit("e1", vec![define("Head")]),
            &Guard::default(),
            &[
                change("electronics/Head.kicad_sch", Some(sheet)),
                change("bench/layout.json", Some(layout)),
            ],
        )
        .expect("accepted")
        .receipt;
    assert_eq!(first.sources, store.sources());
    let one = files(&[
        ("bench/layout.json", layout),
        ("electronics/Head.kicad_sch", sheet),
    ]);
    assert_eq!(store.sources_at(first.seq).expect("read"), Some(one.clone()));

    // A scene-only edit keeps the same files under a new scene revision.
    let scene_only = store
        .accept_guarded(&edit("e2", vec![define("Arm")]), &Guard::default())
        .expect("accepted")
        .receipt;
    assert_ne!(scene_only.revision, first.revision);
    assert_eq!(scene_only.sources, first.sources);

    // A draft frozen here holds this scene root with these files, whatever lands after it.
    let frozen = Overlay::hold(&store, Kind::Draft, None);
    assert_eq!(frozen.root(), scene_only.revision);
    assert_eq!(frozen.sources(), first.sources);

    // A source-only edit: the sheet changes, the layout goes, a recipe arrives; the scene
    // revision stays.
    let second = store
        .accept_sourced(
            &edit("e3", Vec::new()),
            &Guard::default(),
            &[
                change("electronics/Head.kicad_sch", Some(sheet_2)),
                change("bench/layout.json", None),
                change("experiments/divider.json", Some(recipe)),
            ],
        )
        .expect("accepted")
        .receipt;
    assert_eq!(second.revision, scene_only.revision);
    assert_ne!(second.sources, first.sources);
    let two = files(&[
        ("electronics/Head.kicad_sch", sheet_2),
        ("experiments/divider.json", recipe),
    ]);
    assert_eq!(store.sources_at(second.seq).expect("read"), Some(two.clone()));
    let held = store
        .files_of(frozen.sources().as_ref())
        .expect("the frozen draft's root reads");
    assert_eq!(held.len(), 2);
    assert_eq!(
        store
            .blob(&held[&Text::from("bench/layout.json")])
            .expect("its blob reads"),
        layout,
        "the frozen draft still reads the layout the newer root removed"
    );

    // Blobs are content-addressed: the recipe's blob is named by its bytes.
    let root = store.source_files().expect("the root");
    assert_eq!(
        root[&Text::from("experiments/divider.json")],
        sources::blob_hash(recipe)
    );
    assert_eq!(
        store
            .blob(&sources::blob_hash(recipe))
            .expect("the blob reads"),
        recipe
    );

    // A blob kept outside any edit (a saved revision's derived cache) is stored and named, and
    // no source root changes for it.
    let root_before = store.sources();
    let kept = store
        .put_blobs([b"cache bytes".as_slice(), recipe])
        .expect("the blobs are kept");
    assert_eq!(kept[1], sources::blob_hash(recipe), "equal bytes share one blob");
    assert_eq!(store.blob(&kept[0]).expect("it reads"), b"cache bytes");
    assert_eq!(store.sources(), root_before);

    // An empty or control-character path is refused, and nothing is written.
    let before = store.sources();
    assert!(matches!(
        store.accept_sourced(
            &edit("e4", Vec::new()),
            &Guard::default(),
            &[change("bad\npath", Some(b"x"))]
        ),
        Err(Refusal::Request)
    ));
    assert_eq!(store.sources(), before);

    // A snapshot drops the log it covers; reopened, every revision's files come back.
    store.snapshot().expect("a snapshot");
    drop(store);
    let (store, opened) = ModelStore::open_dir(dir.path()).expect("it reopens");
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    assert_eq!(store.sources(), second.sources);
    assert_eq!(store.sources_at(first.seq).expect("read"), Some(one));
    let kept = files(&[
        ("bench/layout.json", layout),
        ("electronics/Head.kicad_sch", sheet),
    ]);
    assert_eq!(store.sources_at(scene_only.seq).expect("read"), Some(kept));
    assert_eq!(store.sources_at(second.seq).expect("read"), Some(two));
    assert_eq!(store.sources_at(999).expect("read"), None);
    drop(store);

    // A damaged blob on disk is refused by name, and the reopened store says so.
    let blob = sources::blob_hash(recipe);
    let name: String = blob.iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.path().join("chunks").join(&name);
    assert!(path.is_file(), "the blob is stored under its name: {}", path.display());
    std::fs::write(&path, b"\x09tampered").expect("the blob is damaged");
    let (store, _) = ModelStore::open_dir(dir.path()).expect("it reopens");
    assert!(store.blob(&blob).is_err(), "a damaged blob is never returned");
    assert!(store.sources_at(second.seq).is_err());
}

/// Each publication checks the source root on disk exactly once. A failed
/// directory sync must leave both the receipt and the old sources intact.
#[test]
fn edit_and_restore_check_the_root_once_and_wait_for_durable_sources() {
    use lince_journal::DirStorage;
    use lince_journal::model::chunks::{Chunks, DirChunks};
    use lince_journal::model::codec::Hash;
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct Probe {
        roots: AtomicUsize,
        syncs: AtomicUsize,
        refuse_sync: AtomicBool,
        corrupt: AtomicBool,
    }
    struct Disk(DirChunks, Arc<Probe>);
    impl Chunks for Disk {
        fn has(&self, hash: &Hash) -> bool {
            self.0.has(hash)
        }
        fn get(&self, hash: &Hash) -> io::Result<Vec<u8>> {
            let mut chunk = self.0.get(hash)?;
            if chunk.first() == Some(&sources::SOURCES) {
                self.1.roots.fetch_add(1, Ordering::Relaxed);
                if self.1.corrupt.load(Ordering::Relaxed) {
                    chunk.pop();
                }
            }
            Ok(chunk)
        }
        fn put(&mut self, hash: &Hash, bytes: &[u8]) -> io::Result<()> {
            self.0.put(hash, bytes)
        }
        fn sync(&mut self) -> io::Result<()> {
            self.1.syncs.fetch_add(1, Ordering::Relaxed);
            if self.1.refuse_sync.load(Ordering::Relaxed) {
                return Err(io::Error::other("injected directory sync failure"));
            }
            self.0.sync()
        }
    }

    let dir = tempdir().unwrap();
    let probe = Arc::new(Probe::default());
    let mut store = ModelStore::create(
        DirStorage::open(dir.path()).unwrap(),
        Disk(DirChunks::open(&dir.path().join("chunks")).unwrap(), probe.clone()),
        Document::new(),
    ).unwrap();
    let guard = Guard::default();
    let first: &[(&str, Option<&[u8]>)] = &[
        ("bench/contacts.csv", Some(b"W1,A1,A2")),
        ("bench/layout.json", Some(b"{}")),
    ];
    let changed: &[(&str, Option<&[u8]>)] = &[
        ("bench/contacts.csv", Some(b"W1,A1,B2")),
        ("bench/layout.json", None),
    ];
    let start = store.accept_members(&edit("before", vec![]), &guard, first).unwrap().receipt;
    let seq = store.next_seq();
    let publish = edit("change", vec![]);
    assert!(matches!(
        store.accept_members(&publish, &guard, &[first[0], changed[0]]),
        Err(Refusal::Request)
    ));
    probe.corrupt.store(true, Ordering::Relaxed);
    assert!(matches!(store.accept_members(&publish, &guard, changed), Err(Refusal::Disk(_))));
    probe.corrupt.store(false, Ordering::Relaxed);
    probe.refuse_sync.store(true, Ordering::Relaxed);
    assert!(matches!(store.accept_members(&publish, &guard, changed), Err(Refusal::Disk(_))));
    assert_eq!(store.next_seq(), seq);
    assert_eq!(store.sources(), start.sources);

    probe.refuse_sync.store(false, Ordering::Relaxed);
    probe.roots.store(0, Ordering::Relaxed);
    probe.syncs.store(0, Ordering::Relaxed);
    let after = store.accept_members(&publish, &guard, changed).unwrap().receipt;
    assert_ne!(after.sources, start.sources);
    assert_eq!(probe.roots.load(Ordering::Relaxed), 1);
    let restore = store.accept_members(&edit("restore", vec![]), &guard, first).unwrap().receipt;
    assert_eq!(restore.sources, start.sources);
    assert_eq!(probe.roots.load(Ordering::Relaxed), 2);
    assert_eq!(probe.syncs.load(Ordering::Relaxed), 2);
    drop(store);

    let (store, opened) = ModelStore::open_dir(dir.path()).unwrap();
    assert!(opened.notices.is_empty());
    let old = files(&[("bench/contacts.csv", b"W1,A1,A2"), ("bench/layout.json", b"{}")]);
    let new = files(&[("bench/contacts.csv", b"W1,A1,B2")]);
    assert_eq!(store.sources_at(start.seq).unwrap(), Some(old.clone()));
    assert_eq!(store.sources_at(after.seq).unwrap(), Some(new));
    assert_eq!(store.sources_at(restore.seq).unwrap(), Some(old));
}

/// Several copied boards share their bytes, even across a group boundary.
/// Block one staging path in the first group. A retry after reopening must
/// recover the old edit and publish the entire set exactly once.
#[test]
fn a_grouped_source_write_keeps_both_receipts_exact_after_a_staging_failure() {
    use lince_journal::model::tree::Revision;

    let dir = tempdir().unwrap();
    let mut store = ModelStore::create_dir(dir.path(), Document::new()).unwrap();
    let board = "electronics/divider.kicad_pcb";
    let first = store
        .accept_sourced(
            &edit("original", Vec::new()),
            &Guard::default(),
            &[change(board, Some(b"original"))],
        )
        .unwrap()
        .receipt;
    let mut members = vec![change(board, Some(b"moved"))];
    let mut expected = files(&[(board, b"moved")]);
    for i in 0..18 {
        let path = format!("copies/{i}/divider.kicad_pcb");
        members.push(change(&path, Some(b"identical")));
        expected.insert(Text::from(path), b"identical".to_vec());
    }
    let next = edit("copies", Vec::new());
    let chunks = dir.path().join("chunks");
    let blocked = chunks.join(format!(
        "{}.tmp",
        Revision(sources::blob_hash(b"identical"))
    ));
    std::fs::create_dir(&blocked).unwrap();
    assert!(matches!(
        store.accept_sourced(&next, &Guard::default(), &members),
        Err(Refusal::Disk(_))
    ));
    assert_eq!(store.sources(), first.sources);
    assert_eq!(store.next_seq(), first.seq + 1);
    assert!(blocked.is_dir());
    let moved = Revision(sources::blob_hash(b"moved"));
    assert!(!chunks.join(format!("{moved}.tmp")).exists());
    std::fs::remove_dir(&blocked).unwrap();
    drop(store);
    let (mut store, _) = ModelStore::open_dir(dir.path()).unwrap();
    let original = files(&[(board, b"original")]);
    assert_eq!(store.sources_at(first.seq).unwrap(), Some(original.clone()));
    assert_eq!(store.sources_at(first.seq + 1).unwrap(), None);
    let second = store
        .accept_sourced(&next, &Guard::default(), &members)
        .unwrap();
    assert_eq!(second.receipt.seq, first.seq + 1);
    assert!(!second.replayed);
    assert!(
        store
            .accept_sourced(&next, &Guard::default(), &members)
            .unwrap()
            .replayed
    );
    drop(store);
    let (store, _) = ModelStore::open_dir(dir.path()).unwrap();
    assert_eq!(store.sources_at(first.seq).unwrap(), Some(original));
    assert_eq!(
        store.sources_at(second.receipt.seq).unwrap(),
        Some(expected)
    );
    assert!(std::fs::read_dir(chunks).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")
    }));
}

/// Compare the editor's borrowed sources against publishing explicit changes.
/// Include a large shared board, a zero-length file, a deletion-only revision,
/// restoration, a no-op and a retry. Reopen both journals before reading history.
#[test]
fn publishing_and_undoing_members_matches_the_explicit_source_changes_byte_for_byte() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    let mut editor = ModelStore::create_dir(a.path(), Document::new()).unwrap();
    let mut explicit = ModelStore::create_dir(b.path(), Document::new()).unwrap();
    let guard = Guard::default();
    let original: Vec<u8> = (0u8..=255).cycle().take(131_073).collect();
    let mut changed = original.clone();
    changed[65_536] ^= 1;
    let initial: &[(&str, Option<&[u8]>)] = &[
        ("a", Some(&original)),
        ("b", Some(&original)),
        ("c", Some(b"")),
    ];
    let moved: &[(&str, Option<&[u8]>)] = &[
        ("a", Some(&changed)),
        ("b", Some(&original)),
        ("c", None),
        ("d", None),
    ];
    let deleted: &[(&str, Option<&[u8]>)] = &[("a", None), ("b", None)];
    let mut receipts = Vec::new();
    for (name, members) in [
        ("first", initial),
        ("move", moved),
        ("delete", deleted),
        ("restore", initial),
        ("same", initial),
    ] {
        let request = edit(name, vec![]);
        let changes = sources::differences(&explicit.source_files().unwrap(), members.iter().copied());
        let expected = explicit.accept_sourced(&request, &guard, &changes).unwrap().receipt;
        let result = editor.accept_members(&request, &guard, members).unwrap();
        assert!(!result.replayed);
        assert_eq!(result.receipt.seq, expected.seq);
        assert_eq!(result.receipt.sources, expected.sources);
        let replay = editor.accept_members(&request, &guard, members).unwrap();
        assert!(replay.replayed);
        assert_eq!(replay.receipt.sources, expected.sources);
        receipts.push(expected);
    }
    assert_ne!(receipts[0].sources, receipts[1].sources);
    assert_ne!(receipts[1].sources, receipts[2].sources);
    assert_eq!(receipts[0].sources, receipts[3].sources);
    assert_eq!(receipts[0].sources, receipts[4].sources);
    drop((editor, explicit));
    let (editor, left) = ModelStore::open_dir(a.path()).unwrap();
    let (explicit, right) = ModelStore::open_dir(b.path()).unwrap();
    assert!(left.notices.is_empty() && right.notices.is_empty());
    for receipt in &receipts {
        let seq = receipt.seq;
        assert_eq!(editor.sources_at(seq).unwrap(), explicit.sources_at(seq).unwrap());
    }
    let restored = editor.sources_at(receipts[3].seq).unwrap().unwrap();
    assert_eq!(restored, files(&[("a", &original), ("b", &original), ("c", b"")]));
    let moved = editor.sources_at(receipts[1].seq).unwrap().unwrap();
    assert_eq!(moved, files(&[("a", &changed), ("b", &original)]));
    assert_eq!(editor.sources_at(receipts[2].seq).unwrap(), Some(BTreeMap::new()));
}

/// Undo can refer to an old file and root that both still exist. A matching
/// filename and length do not suffice to make those bytes a valid revision.
#[test]
fn restoring_sources_refuses_a_damaged_blob_or_root_before_issuing_a_receipt() {
    use lince_journal::model::tree::Revision;

    let dir = tempdir().unwrap();
    let mut store = ModelStore::create_dir(dir.path(), Document::new()).unwrap();
    let guard = Guard::default();
    let name = "electronics/divider.kicad_pcb";
    let board = vec![b'A'; 20_000];
    let restore = [(name, Some(board.as_slice()))];
    let original = store
        .accept_members(&edit("before", vec![]), &guard, &restore)
        .unwrap()
        .receipt;
    let current = store
        .accept_members(&edit("move", vec![]), &guard, &[(name, Some(b"after"))])
        .unwrap()
        .receipt;
    let undo = edit("undo", vec![]);
    let chunks = dir.path().join("chunks");
    for hash in [sources::blob_hash(&board), original.sources.unwrap()] {
        let path = chunks.join(Revision(hash).to_string());
        let saved = std::fs::read(&path).unwrap();
        let mut damaged = saved.clone();
        *damaged.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &damaged).unwrap();
        assert!(matches!(
            store.accept_members(&undo, &guard, &restore),
            Err(Refusal::Disk(e)) if e.kind() == std::io::ErrorKind::InvalidData
        ));
        assert_eq!(std::fs::read(&path).unwrap(), damaged);
        assert_eq!(store.sources(), current.sources);
        assert_eq!(store.next_seq(), current.seq + 1);
        assert!(store.receipt("undo").is_none());
        assert_eq!(
            store.sources_at(current.seq).unwrap(),
            Some(files(&[(name, b"after")]))
        );
        std::fs::write(&path, saved).unwrap();
    }
    let restored = store.accept_members(&undo, &guard, &restore).unwrap();
    assert!(!restored.replayed);
    assert_eq!(restored.receipt.seq, current.seq + 1);
    assert_eq!(restored.receipt.sources, original.sources);
    drop(store);
    let (store, opened) = ModelStore::open_dir(dir.path()).unwrap();
    assert!(opened.notices.is_empty());
    assert_eq!(
        store.sources_at(restored.receipt.seq).unwrap(),
        Some(files(&[(name, &board)]))
    );
}
