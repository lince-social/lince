//! Stage 020's completion checks and the package's refusals (B15's hostile-file subset).

use std::io;
use std::path::Path;

use lince_journal::model::tree::{Revision, Tree, load};
use lince_scene::doc::Document;
use lince_scene::ids::DocumentId;

use super::dir::{DirPackage, ROOT_FILE};
use super::export::{ExportError, Reason, export, reachable};
use super::fixture::{Supplied, supplied};
use super::manifest::{Format, MAX_PAYLOAD, Manifest, PayloadEntry, Purpose, Role};
use super::open::{Access, Gate, RemotePack, open};
use super::pack::{self, Counted, FileSource, HEADER, Index, Pack, PackError};
use super::scenario::{self, Showcase};
use super::transfer::{Cut, Garbled, INDEX_FILE, Outcome, transfer};
use super::{Blobs, CHUNK, DocumentForm, Hash, Rights, digest, from_hex, hex};

/// The one store's tree, as the Program passes it in.
struct OneStore;

impl DocumentForm for OneStore {
    fn chunks(&self, doc: &Document) -> (Hash, Vec<(Hash, Vec<u8>)>) {
        let mut tree = Tree::of(doc);
        let (revision, chunks) = tree.chunks(doc, &|_: &Hash| false);
        (revision.0, chunks)
    }

    fn load(
        &self,
        get: &dyn Fn(&Hash) -> io::Result<Vec<u8>>,
        revision: &Hash,
    ) -> Result<Document, String> {
        load(get, &Revision(*revision))
            .map(|(doc, _)| doc)
            .map_err(|e| e.to_string())
    }
}

struct Written {
    fixture: Supplied,
    export: super::export::Export,
    packed: std::path::PathBuf,
    directory: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn written() -> Written {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let fixture = supplied();
    let export = export(&fixture.catalogue, &fixture.profile, &OneStore).expect("the export");
    let packed = dir.path().join("scene.lince-workspace");
    let directory = dir.path().join("scene");
    pack::write(&packed, &export.root, &export.blobs).expect("the packed form");
    DirPackage::write(&directory, export.root, &export.blobs).expect("the directory form");
    Written {
        fixture,
        export,
        packed,
        directory,
        _dir: dir,
    }
}

fn scene_of(fixture: &Supplied) -> &Document {
    &fixture.catalogue.documents[&fixture.scene].document
}

fn payload<'a>(m: &'a Manifest, name: &str) -> &'a PayloadEntry {
    m.payloads
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("the manifest names {name}"))
}

#[test]
fn the_profile_carries_its_permitted_closure_and_nothing_else() {
    let fixture = supplied();
    let done = export(&fixture.catalogue, &fixture.profile, &OneStore).expect("the export");
    let m = &done.manifest;

    let documents: Vec<(DocumentId, Role)> = m.documents.iter().map(|d| (d.id, d.role)).collect();
    assert_eq!(
        documents,
        vec![
            (fixture.scene, Role::Scene),
            (fixture.library, Role::Source)
        ],
        "the scene and the public library, not the private notes"
    );
    let catalogue = &fixture.catalogue;
    let ground_levels = |level: u8| {
        m.payloads
            .iter()
            .filter(|p| p.owner == fixture.scene.pid() && p.level == level)
            .count()
    };
    assert_eq!(ground_levels(0), 1);
    assert_eq!(
        ground_levels(1),
        catalogue
            .payloads
            .iter()
            .filter(|p| p.owner == fixture.scene.pid() && p.level == 1)
            .count()
    );
    assert_eq!(ground_levels(2), 0, "finer than the profile");
    for name in [
        "Bracket surface",
        "Screw surface",
        "Washer surface",
        "Bracket scan",
    ] {
        payload(m, name);
    }
    for name in ["Drilling jig surface", "Spare bolt surface"] {
        assert!(
            m.payloads.iter().all(|p| p.name != name),
            "{name} is left out"
        );
    }
    assert_eq!(m.denied, 2, "the workshop notes and the jig's surface");
    let finer = catalogue.payloads.iter().filter(|p| p.level > 1).count();
    assert_eq!(
        m.outside as usize,
        finer + 1,
        "level 2 and the unused spare bolt"
    );
    assert_eq!(m.unavailable, 0);
    assert!(
        done.report
            .left_out
            .iter()
            .any(|l| l.what.contains("Workshop notes")
                && l.reason == Reason::Denied(Rights::Private))
    );
    assert!(m.credits.iter().any(|c| c.licence == "CC0-1.0"));

    // Nothing withheld is in the package: not the private payload, not the notes' own chunks.
    let jig = catalogue
        .payloads
        .iter()
        .find(|p| p.name == "Drilling jig surface")
        .expect("the jig's surface");
    assert!(!done.blobs.contains_key(&digest(&jig.bytes)));
    let notes = &catalogue.documents[&fixture.notes].document;
    let (notes_revision, _) = OneStore.chunks(notes);
    assert!(!done.blobs.contains_key(&notes_revision));
    let encoded = done.blobs[&done.root].clone();
    let jig_hash = digest(&jig.bytes);
    assert!(
        !encoded
            .windows(32)
            .any(|w| w == jig_hash.as_slice() || w == notes_revision.as_slice()),
        "the manifest does not name what it left out"
    );

    // Every blob the manifest names is carried, and nothing else but the manifest.
    let mut named = m.blobs();
    named.push(done.root);
    named.sort_unstable();
    assert_eq!(named, done.blobs.keys().copied().collect::<Vec<_>>());
    assert_eq!(Manifest::decode(&encoded).as_ref(), Ok(m));

    // The scan is larger than one chunk: seven of 16 KiB but the last.
    let scan = payload(m, "Bracket scan");
    assert_eq!(scan.parts.len(), super::fixture::SCAN_BYTES.div_ceil(CHUNK));
    assert!(scan.parts.iter().all(|h| done.blobs[h].len() <= CHUNK));
}

#[test]
fn reachable_definitions_follow_slots_and_the_grant_bounds_the_export() {
    let fixture = supplied();
    let scene = scene_of(&fixture);
    let used = reachable(scene, scene.placements.values().map(|p| p.definition));
    for key in [
        fixture.ids.assembly,
        fixture.ids.bracket,
        fixture.ids.screw,
        fixture.washer,
        fixture.jig,
    ] {
        assert!(used.contains(&key));
    }
    assert!(!used.contains(&fixture.spare));

    let mut mine = fixture.profile.clone();
    mine.grant = Rights::Private;
    let all = export(&fixture.catalogue, &mine, &OneStore).expect("the owner's own export");
    assert_eq!(all.manifest.documents.len(), 3);
    assert_eq!(all.manifest.denied, 0);
    assert!(
        all.manifest
            .payloads
            .iter()
            .any(|p| p.name == "Drilling jig surface")
    );

    let mut public = fixture.profile.clone();
    public.grant = Rights::Public;
    assert_eq!(
        export(&fixture.catalogue, &public, &OneStore).err(),
        Some(ExportError::SceneDenied(Rights::Shared))
    );
    let mut elsewhere = fixture.profile.clone();
    elsewhere.scene = DocumentId::generate();
    assert_eq!(
        export(&fixture.catalogue, &elsewhere, &OneStore).err(),
        Some(ExportError::NoScene)
    );
}

/// Completion check 1, first part: inspect the package and open the supplied scene offline.
#[test]
fn both_forms_hold_the_same_package_and_reopen_offline_with_no_request() {
    let w = written();
    let pack = Pack::open(&w.packed).expect("the packed form");
    assert!(pack.mapped());
    assert_eq!(pack.verify(), Ok(()));
    let dir = DirPackage::open(&w.directory).expect("the directory form");
    assert_eq!(pack.root(), w.export.root);
    assert_eq!(dir.root(), w.export.root);
    assert_eq!(pack.hashes(), dir.hashes());
    for h in pack.hashes() {
        assert_eq!(pack.get(&h), dir.get(&h));
    }
    let bytes = std::fs::read(&w.packed).expect("the pack's bytes");
    assert_eq!(
        pack::encode(&w.export.root, &w.export.blobs).as_ref(),
        Ok(&bytes),
        "the layout is canonical"
    );

    let peer = FileSource::open(&w.packed).expect("the peer's pack");
    let counted = Counted::new(&peer);
    let remote = RemotePack::new(&counted);
    for blobs in [&pack as &dyn Blobs, &dir as &dyn Blobs] {
        let gate = Gate::new(Access::Offline, Some(&remote));
        let opened = open(blobs, &gate, &OneStore).expect("the package opens");
        assert!(opened.usable());
        assert!(opened.missing.is_empty(), "{:?}", opened.missing);
        assert_eq!((opened.asked, opened.sent), (0, 0));
        assert_eq!(gate.sent(), 0);
        assert_eq!(opened.scene(), Some(scene_of(&w.fixture)));
        let library = opened
            .documents
            .iter()
            .find(|d| d.id == w.fixture.library)
            .expect("the library");
        assert_eq!(
            &library.document,
            &w.fixture.catalogue.documents[&w.fixture.library].document
        );
        assert_eq!(opened.payloads.len(), w.export.manifest.payloads.len());
        assert!(opened.payloads.iter().all(|p| !p.fetched));
        let ground = opened
            .payloads
            .iter()
            .find(|p| p.name == w.fixture.ground_root)
            .expect("the ground's root tile");
        assert!(ground.detail.contains("triangles"));
    }
    assert_eq!(counted.reads(), 0, "no request reached the peer");
}

/// Completion check 1, second part: remove a required payload and see an actionable result.
#[test]
fn a_missing_required_payload_is_reported_with_what_to_do() {
    let w = written();
    let ground = payload(&w.export.manifest, &w.fixture.ground_root).clone();
    assert!(ground.required);
    let dir = DirPackage::open(&w.directory).expect("the directory form");
    for h in ground.blobs() {
        dir.remove(&h).expect("the payload's file");
    }
    let mut blobs = w.export.blobs.clone();
    for h in ground.blobs() {
        blobs.remove(&h);
    }
    let copy = Pack::from_bytes(pack::encode(&w.export.root, &blobs).expect("the copy"))
        .expect("the copy opens");

    let peer = FileSource::open(&w.packed).expect("the peer's pack");
    let counted = Counted::new(&peer);
    let remote = RemotePack::new(&counted);
    for blobs in [&copy as &dyn Blobs, &dir as &dyn Blobs] {
        let gate = Gate::new(Access::Offline, Some(&remote));
        let opened = open(blobs, &gate, &OneStore).expect("the package still opens");
        assert!(!opened.usable());
        assert!(opened.scene().is_some(), "the scene itself is there");
        assert_eq!(opened.missing.len(), 1);
        let missing = &opened.missing[0];
        assert!(missing.required);
        assert_eq!(missing.hash, ground.hash);
        assert_eq!(missing.bytes, Some(ground.len));
        assert!(missing.what.contains(&w.fixture.ground_root));
        assert!(missing.why.contains("network is off"));
        assert!(missing.action.starts_with("Turn the network on"));
        assert!(missing.line().starts_with("Missing required payload"));
        assert_eq!(opened.sent, 0);
        assert_eq!(
            opened.asked,
            ground.blobs().len() as u64,
            "asked once a blob, refused at the gate"
        );
    }
    assert_eq!(counted.reads(), 0);

    // An optional payload missing leaves the scene usable, its gap visible.
    let scan = payload(&w.export.manifest, "Bracket scan").clone();
    let mut partial = w.export.blobs.clone();
    partial.remove(&scan.parts[3]);
    let partial = Pack::from_bytes(pack::encode(&w.export.root, &partial).expect("partial"))
        .expect("partial opens");
    let opened = open(&partial, &Gate::offline(), &OneStore).expect("opens");
    assert!(opened.usable());
    assert_eq!(opened.missing.len(), 1);
    assert!(!opened.missing[0].required);
    assert!(opened.missing[0].why.starts_with("1 of its 7 chunks"));

    // With the network on, the gate fetches what is missing from the peer, verified.
    let online = Gate::new(Access::Online, Some(&remote));
    let opened = open(&copy, &online, &OneStore).expect("opens online");
    assert!(opened.usable() && opened.missing.is_empty());
    assert_eq!(opened.sent, ground.blobs().len() as u64);
    assert!(
        opened
            .payloads
            .iter()
            .any(|p| p.name == w.fixture.ground_root && p.fetched)
    );
    assert_eq!(
        counted.reads(),
        2 + ground.blobs().len() as u64,
        "the index once (header, table), then one range a blob"
    );
}

/// Completion check 2, first part: one range read locates a payload in the packed form.
#[test]
fn one_range_read_locates_a_payload() {
    let w = written();
    let peer = FileSource::open(&w.packed).expect("the pack");
    let counted = Counted::new(&peer);
    let index = Index::read(&counted).expect("the index");
    assert_eq!(counted.reads(), 2, "the header, then the table");
    assert_eq!(
        counted.bytes(),
        (HEADER + index.count() * pack::ENTRY) as u64,
        "no byte of any blob"
    );
    let bracket = payload(&w.export.manifest, "Bracket surface");
    let entry = index.locate(&bracket.hash).expect("located");
    let bytes = pack::RangeSource::read_range(&counted, entry.offset, entry.len).expect("read");
    assert_eq!(counted.reads(), 3, "one range read");
    assert_eq!(digest(&bytes), bracket.hash);
    assert!(crate::tileset::payload::decode(&bytes).is_ok());

    let mapped = Pack::open(&w.packed).expect("mapped");
    assert_eq!(mapped.locate(&bracket.hash), Some(entry));
    assert_eq!(mapped.slice(&entry), &bytes[..]);
    assert_eq!(index.layout(), mapped.layout());
    assert_eq!(index.locate(&[0u8; 32]), None);
}

fn staging_opens(staging: &Path, fixture: &Supplied) {
    let dir = DirPackage::open(staging).expect("the staging folder is a package");
    let opened = open(&dir, &Gate::offline(), &OneStore).expect("opens");
    assert!(opened.usable() && opened.missing.is_empty());
    assert_eq!(opened.scene(), Some(scene_of(fixture)));
}

/// Completion check 2, second part: interrupt a transfer and resume it; chunks verify by hash
/// and nothing is fetched twice.
#[test]
fn an_interrupted_transfer_resumes_without_fetching_anything_twice() {
    let w = written();
    let scratch = tempfile::tempdir().expect("scratch");
    let staging = scratch.path().join("staging");
    let peer = FileSource::open(&w.packed).expect("the pack");
    let counted = Counted::new(&peer);
    let len = std::fs::metadata(&w.packed).expect("its length").len();
    let gate = Gate::new(Access::Online, None);

    let first = transfer(&Cut::new(&counted, len * 2 / 5), &staging, &gate);
    assert!(
        matches!(first.outcome, Outcome::Interrupted(_)),
        "{:?}",
        first.outcome
    );
    assert!(!first.fetched.is_empty() && first.fetched.len() < first.total);
    assert!(staging.join(INDEX_FILE).is_file(), "the index is kept");
    let partial = DirPackage::open(&staging).expect("a partial package");
    let opened = open(&partial, &Gate::offline(), &OneStore).expect("the manifest came first");
    assert!(!opened.missing.is_empty(), "it says what it lacks");

    let second = transfer(&counted, &staging, &gate);
    assert_eq!(second.outcome, Outcome::Complete);
    assert!(second.index_kept && second.index_bytes == 0);
    assert_eq!(second.kept, first.fetched.len());
    assert_eq!(second.fetched.len() + second.kept, second.total);
    assert!(first.fetched.iter().all(|h| !second.fetched.contains(h)));
    assert!(!staging.join(INDEX_FILE).exists());

    let mut ranges = counted.ranges();
    ranges.sort_unstable();
    assert!(
        ranges.windows(2).all(|r| r[0].0 + r[0].1 <= r[1].0),
        "no range read twice or overlapping"
    );
    let blob_bytes: u64 = w.export.blobs.values().map(|b| b.len() as u64).sum();
    assert_eq!(counted.bytes(), first.index_bytes + blob_bytes);
    assert_eq!(first.fetched_bytes + second.fetched_bytes, blob_bytes);
    staging_opens(&staging, &w.fixture);
}

#[test]
fn a_damaged_range_is_refused_and_fetched_again() {
    let w = written();
    let scratch = tempfile::tempdir().expect("scratch");
    let staging = scratch.path().join("staging");
    let peer = FileSource::open(&w.packed).expect("the pack");
    let start = Pack::open(&w.packed).expect("pack").layout().data_start;
    let gate = Gate::new(Access::Online, None);
    let damaged = transfer(&Garbled::new(&peer, start), &staging, &gate);
    assert!(matches!(damaged.outcome, Outcome::Interrupted(_)));
    assert!(damaged.fetched.is_empty());
    assert_eq!(damaged.rejected.len(), damaged.total);
    assert!(
        DirPackage::open(&staging)
            .expect("staging")
            .hashes()
            .is_empty()
    );

    let clean = transfer(&peer, &staging, &gate);
    assert_eq!(clean.outcome, Outcome::Complete);
    assert_eq!(clean.fetched.len(), clean.total);
    staging_opens(&staging, &w.fixture);
}

#[test]
fn an_offline_transfer_sends_nothing() {
    let w = written();
    let scratch = tempfile::tempdir().expect("scratch");
    let peer = FileSource::open(&w.packed).expect("the pack");
    let counted = Counted::new(&peer);
    let gate = Gate::new(Access::Offline, None);
    let run = transfer(&counted, &scratch.path().join("staging"), &gate);
    assert!(matches!(run.outcome, Outcome::Refused(_)));
    assert_eq!(counted.reads(), 0);
    assert_eq!(gate.sent(), 0);
    assert_eq!(gate.asked(), 1);
}

/// Rewrites the table digest after a change to the table, so the change itself is what the
/// reader meets.
fn reseal(bytes: &mut [u8]) {
    let count = u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes")) as usize;
    let end = HEADER + count * pack::ENTRY;
    let d = digest(&bytes[HEADER..end]);
    bytes[48..80].copy_from_slice(&d);
}

fn put_u64(bytes: &mut [u8], at: usize, v: u64) {
    bytes[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

#[test]
fn hostile_packs_are_refused_before_any_blob_is_read() {
    let w = written();
    let good = std::fs::read(&w.packed).expect("bytes");
    let refused = |bytes: Vec<u8>| Pack::from_bytes(bytes).err().expect("refused");
    let entry = |i: usize| HEADER + i * pack::ENTRY;

    assert_eq!(refused(good[..40].to_vec()), PackError::Short);
    let mut b = good.clone();
    b[0] = b'X';
    assert_eq!(refused(b), PackError::Magic);
    let mut b = good.clone();
    b[8..12].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(refused(b), PackError::Version(2));
    let mut b = good.clone();
    b[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(refused(b), PackError::TooMany(_)));
    let mut b = good.clone();
    b[12..16].copy_from_slice(&100_000u32.to_le_bytes());
    assert!(
        matches!(refused(b), PackError::TooMany(_)),
        "more than the file holds"
    );
    let mut b = good.clone();
    b[entry(0) + 40] ^= 1;
    assert_eq!(refused(b), PackError::TableDigest);

    // A repeated entry.
    let mut b = good.clone();
    let first: [u8; 32] = b[entry(0)..entry(0) + 32].try_into().expect("a digest");
    b[entry(1)..entry(1) + 32].copy_from_slice(&first);
    reseal(&mut b);
    assert_eq!(refused(b), PackError::Duplicate(first));
    // Out of order.
    let mut b = good.clone();
    let second: [u8; 32] = b[entry(1)..entry(1) + 32].try_into().expect("a digest");
    b[entry(0)..entry(0) + 32].copy_from_slice(&second);
    b[entry(1)..entry(1) + 32].copy_from_slice(&first);
    reseal(&mut b);
    assert_eq!(refused(b), PackError::Unsorted(1));
    // An offset into the header, a length past the end, an overflowing length.
    let mut b = good.clone();
    put_u64(&mut b, entry(0) + 32, 0);
    reseal(&mut b);
    assert!(matches!(refused(b), PackError::Offset { index: 0, .. }));
    let count = w.export.blobs.len();
    let mut b = good.clone();
    let last_len = u64::from_le_bytes(
        b[entry(count - 1) + 40..entry(count)]
            .try_into()
            .expect("eight bytes"),
    );
    put_u64(&mut b, entry(count - 1) + 40, last_len + 1);
    reseal(&mut b);
    assert!(matches!(refused(b), PackError::Offset { .. }));
    let mut b = good.clone();
    put_u64(&mut b, entry(count - 1) + 40, u64::MAX);
    reseal(&mut b);
    assert!(matches!(refused(b), PackError::Offset { .. }));
    // Bytes after the last blob.
    let mut b = good.clone();
    b.push(0);
    assert!(matches!(refused(b), PackError::Offset { .. }));
    // A root the table does not hold (the header is not under the table digest).
    let mut b = good.clone();
    b[16..48].copy_from_slice(&[7u8; 32]);
    assert_eq!(refused(b), PackError::NoRoot);

    // A damaged blob: the layout holds, but the blob is never given out.
    let bracket = payload(&w.export.manifest, "Bracket surface");
    let at = Pack::from_bytes(good.clone())
        .expect("good")
        .locate(&bracket.hash)
        .expect("located");
    let mut b = good.clone();
    b[at.offset as usize + 3] ^= 0xFF;
    let damaged = Pack::from_bytes(b).expect("the layout is intact");
    assert_eq!(damaged.get(&bracket.hash), None);
    assert_eq!(damaged.verify(), Err(bracket.hash));
    let opened = open(&damaged, &Gate::offline(), &OneStore).expect("opens");
    assert!(!opened.usable());
    assert!(
        opened
            .missing
            .iter()
            .any(|m| m.hash == bracket.hash && m.required)
    );

    // The writer refuses a blob that is not what its digest names.
    let mut lying = w.export.blobs.clone();
    lying.insert([1u8; 32], b"not that".to_vec());
    assert_eq!(
        pack::encode(&w.export.root, &lying).err(),
        Some(PackError::Mismatch([1u8; 32]))
    );
}

#[test]
fn hostile_manifests_are_refused() {
    let fixture = supplied();
    let done = export(&fixture.catalogue, &fixture.profile, &OneStore).expect("export");
    let good = done.blobs[&done.root].clone();
    let refused = |bytes: &[u8]| Manifest::decode(bytes).is_err();

    assert!(refused(&good[..good.len() - 1]), "cut short");
    let mut b = good.clone();
    b.push(0);
    assert!(refused(&b), "trailing bytes");
    assert!(refused(b"LNCX\x01"), "not a manifest");

    // A count larger than the bytes behind it.
    let mut b = b"LNCM\x01\x01x\x01\x01".to_vec();
    b.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
    assert!(refused(&b));

    let mut m = done.manifest.clone();
    let scan = m
        .payloads
        .iter()
        .position(|p| p.name == "Bracket scan")
        .expect("the scan");
    m.payloads[scan].parts.pop();
    assert!(refused(&m.encode()), "fewer chunks than the length gives");
    let mut m = done.manifest.clone();
    m.payloads[scan].len = MAX_PAYLOAD + 1;
    assert!(refused(&m.encode()), "larger than a package may carry");
    let mut m = done.manifest.clone();
    m.documents.retain(|d| d.role != Role::Scene);
    assert!(refused(&m.encode()), "no scene");
    let mut m = done.manifest.clone();
    let header = m.documents[0].revision;
    m.documents[0].chunks.retain(|c| *c != header);
    assert!(refused(&m.encode()), "a document without its header chunk");

    // Texts are bounded on both sides.
    let mut m = done.manifest.clone();
    m.profile = "é".repeat(400);
    let back = Manifest::decode(&m.encode()).expect("cut at a character boundary");
    assert!(back.profile.len() <= super::manifest::MAX_TEXT);
    assert!(back.profile.chars().all(|c| c == 'é'));
    let entry = PayloadEntry {
        owner: fixture.scene.pid(),
        name: "x".into(),
        purpose: Purpose::Collide,
        format: Format::Raw,
        level: 0,
        rights: Rights::Public,
        required: false,
        hash: [0; 32],
        len: 3,
        parts: Vec::new(),
    };
    assert_eq!(entry.blobs(), vec![[0u8; 32]]);
}

#[test]
fn hostile_directories_are_refused_or_ignored() {
    let w = written();
    let dir = DirPackage::open(&w.directory).expect("the directory form");
    let scratch = tempfile::tempdir().expect("scratch");
    let root = |text: &[u8]| {
        let d = scratch.path().join(format!("p{}", text.len()));
        std::fs::create_dir_all(&d).expect("folder");
        std::fs::write(d.join(ROOT_FILE), text).expect("root");
        DirPackage::open(&d).is_err()
    };
    assert!(root(b"../../../../etc/passwd"));
    assert!(root(hex(&w.export.root).to_uppercase().as_bytes()));
    assert!(root(format!("{}\n", hex(&w.export.root)).as_bytes()));
    assert!(root(b""));
    assert_eq!(from_hex("../x"), None);

    // A file named like no digest is not part of the package; a blob whose bytes changed is
    // never given out.
    let blobs = w.directory.join(super::dir::BLOBS);
    std::fs::write(blobs.join("notes.txt"), b"hello").expect("junk");
    std::fs::write(blobs.join(format!("{}.tmp", hex(&w.export.root))), b"half").expect("temp");
    assert_eq!(dir.hashes().len(), w.export.blobs.len());
    let bracket = payload(&w.export.manifest, "Bracket surface");
    std::fs::write(blobs.join(hex(&bracket.hash)), b"changed").expect("changed");
    assert_eq!(dir.get(&bracket.hash), None);
    assert!(dir.put(&bracket.hash, b"not it").is_err());

    // A folder that holds another package is not overwritten.
    assert!(DirPackage::create(&w.directory, [9u8; 32]).is_err());
}

#[test]
fn the_showcase_reports_each_step() {
    let scratch = tempfile::tempdir().expect("scratch");
    let mut showcase = Showcase::new(scratch.path(), Box::new(OneStore));
    assert_eq!(showcase.inspect(), scenario::NOT_EXPORTED);
    let exported = showcase.export();
    assert!(exported.starts_with(scenario::EXPORTED), "{exported}");
    assert!(exported.contains("Workshop notes, private"), "{exported}");
    let inspected = showcase.inspect();
    assert!(inspected.starts_with(scenario::INSPECTED), "{inspected}");
    assert!(inspected.contains("memory-mapped"), "{inspected}");
    assert!(inspected.contains(": equivalent"), "{inspected}");
    assert!(
        inspected.contains("Withheld items in either form: 0 of"),
        "{inspected}"
    );
    let opened = showcase.open_offline();
    assert!(opened.starts_with(scenario::OPENED), "{opened}");
    assert!(
        opened.contains("asked of the gate 0, sent 0, reaching the peer 0"),
        "{opened}"
    );
    assert!(
        opened.contains("hashes to the revision it was exported at"),
        "{opened}"
    );
    assert!(opened.contains("Missing: none"), "{opened}");
    let removed = showcase.remove_required();
    assert!(removed.starts_with(scenario::REMOVED), "{removed}");
    assert!(
        removed.contains("NOT usable; requests sent 0, reaching the peer 0"),
        "{removed}"
    );
    assert!(removed.contains("Missing required payload"), "{removed}");
    assert!(removed.contains("usable, nothing missing"), "{removed}");
    let located = showcase.locate();
    assert!(located.starts_with(scenario::LOCATED), "{located}");
    assert!(
        located.contains("took 1 range read after the index (2 reads"),
        "{located}"
    );
    let transferred = showcase.transfer();
    assert!(
        transferred.starts_with(scenario::TRANSFERRED),
        "{transferred}"
    );
    assert!(
        transferred.contains("0 repeated, none overlapping"),
        "{transferred}"
    );
    assert!(
        transferred.contains("blobs fetched in both runs: 0"),
        "{transferred}"
    );
    assert!(
        transferred.contains("usable offline, nothing missing"),
        "{transferred}"
    );
    assert!(showcase.report().is_some());
}
