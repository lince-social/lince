//! The `package_recovery` corpus.
//!
//! A test corpus from all three reference revisions, with one condition mutated per copy, compared
//! between the archive reader and the unpacked reader wherever both can represent the condition.
//! The writer is interrupted at the four points the Record names, and recovery identifies the
//! complete surviving snapshot by digest.

use lince_ailuros_package::dependencies::{Inventory, Item};
use lince_ailuros_package::read::{Archive, Directory, Package, Source, inspect_version};
use lince_ailuros_package::write::{
    Expectation, Interrupt, Member, Outcome, Receipt, Snapshot, discard_temporaries, recover,
    write_snapshot, write_snapshot_interrupted,
};
use lince_ailuros_package::{
    Error, Limits, MANIFEST_NAME, Manifest, PackagePath, Role, case_fold, collides,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::{TempDir, tempdir};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// The project identifier every reference revision shares.
const PROJECT: &str = "ailuros-divider";
/// The primary design every reference revision opens at.
const ENTRY: &str = "electronics/divider.kicad_pro";
/// The sheet bytes every reference revision must carry identically.
const SHEET: &[u8] = b"(kicad_sch (version 20250101) (symbol R1) (symbol R2) (symbol J1))\n";
/// A member in no format this crate knows, which must stay readable and unchanged.
const UNFAMILIAR: &[u8] = b"\x00\x01vendor-blob\x7f\xf0 not json, not kicad\n";
/// The two reference archives the Record publishes.
const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/examples/Divider.ailuros"
);
/// The saved simulation, which carries derived entries and a dependency inventory.
const STUDY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/examples/Divider-study.ailuros"
);

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

/// The payload of one container: member paths with their exact bytes.
type Payload = Vec<(String, Vec<u8>)>;

/// A path that must be usable.
fn path(text: &str) -> PackagePath {
    PackagePath::new(text).expect("a usable member path")
}

/// Lowercase hexadecimal SHA-256, the spelling a manifest uses.
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Add one non-derived member.
fn plain(members: &mut BTreeMap<PackagePath, Member>, name: &str, role: Role, bytes: &[u8]) {
    members.insert(path(name), Member::plain(role, bytes.to_vec()));
}

/// A dependency inventory with one item whose terms are still unverified.
fn inventory() -> Inventory {
    Inventory::new(vec![Item {
        affects: vec!["repeat operating point".to_owned()],
        alternative: None,
        digest_scope: Some("launcher only".to_owned()),
        id: "ngspice".to_owned(),
        included: false,
        kind: "external-tool".to_owned(),
        license: "Modified BSD with component exceptions".to_owned(),
        origin: "https://ngspice.sourceforge.io/devel.html".to_owned(),
        reason: None,
        redistribution: "unverified".to_owned(),
        revision: "ngspice-45".to_owned(),
        sha256: None,
        source: "https://ngspice.sourceforge.io/devel.html".to_owned(),
    }])
}

/// One of the three reference revisions as an in-memory snapshot: the same project identifier, the
/// same sheet bytes and the same member paths the Record lists for it.
fn divider(revision: &str) -> Snapshot {
    let mut members = BTreeMap::new();
    plain(
        &mut members,
        "assembly/bindings.json",
        Role::Source,
        b"{\"occurrence\": \"J1\", \"port\": \"2\"}\n",
    );
    plain(
        &mut members,
        "bench/contacts.csv",
        Role::Source,
        b"hole,part,pin\nA1,R1,1\nA2,R2,1\n",
    );
    plain(
        &mut members,
        "electronics/Ailuros.kicad_sym",
        Role::Source,
        b"(kicad_symbol_lib (symbol \"R_Test\"))\n",
    );
    plain(
        &mut members,
        "electronics/Ailuros.pretty/J1_Test.kicad_mod",
        Role::Source,
        b"(footprint \"J1_Test\")\n",
    );
    plain(
        &mut members,
        "electronics/Ailuros.pretty/R_Test.kicad_mod",
        Role::Source,
        b"(footprint \"R_Test\")\n",
    );
    plain(&mut members, ENTRY, Role::Source, b"{\"meta\": {\"version\": 1}}\n");
    plain(
        &mut members,
        "electronics/divider.kicad_sch",
        Role::Source,
        SHEET,
    );
    plain(
        &mut members,
        "electronics/fp-lib-table",
        Role::Source,
        b"(fp_lib_table)\n",
    );
    plain(
        &mut members,
        "electronics/sym-lib-table",
        Role::Source,
        b"(sym_lib_table)\n",
    );
    plain(
        &mut members,
        "experiments/divider.cir",
        Role::Reference,
        b"* divider\nR1 in out 1k\n.end\n",
    );
    plain(
        &mut members,
        "experiments/divider.sub",
        Role::Reference,
        b".subckt divider in out\n.ends\n",
    );
    if revision != "bench-1" {
        plain(
            &mut members,
            "electronics/divider.kicad_pcb",
            Role::Source,
            b"(kicad_pcb (version 20250101))\n",
        );
        plain(
            &mut members,
            "mechanical/plate.json",
            Role::Source,
            b"{\"plate\": {\"thickness_nm\": 1600000}}\n",
        );
        plain(
            &mut members,
            "mechanical/opening.json",
            Role::Source,
            b"{\"opening\": {\"diameter_nm\": 3000000}}\n",
        );
    }
    if revision == "study-3" {
        plain(
            &mut members,
            "experiments/divider-op.json",
            Role::Source,
            b"{\"probe\": \"J1.2\"}\n",
        );
        plain(
            &mut members,
            "requirements/dependencies.json",
            Role::Source,
            inventory()
                .to_json()
                .expect("the inventory serializes")
                .as_bytes(),
        );
        members.insert(
            path("evidence/divider-op.csv"),
            Member::derived(
                b"node,volts\nJ1.2,2.5\n".to_vec(),
                vec![
                    path("experiments/divider-op.json"),
                    path("experiments/divider.cir"),
                ],
                "ngspice-45 via ailuros-divider/1 Linux-x86_64".to_owned(),
            ),
        );
    }
    Snapshot {
        project: PROJECT.to_owned(),
        revision: revision.to_owned(),
        entry: path(ENTRY),
        members,
    }
}

/// The manifest text and payload of one snapshot, ready to be mutated one condition at a time.
fn parts(snapshot: &Snapshot) -> (String, Payload) {
    let text = snapshot
        .manifest()
        .to_json()
        .expect("the manifest serializes");
    let members = snapshot
        .members
        .iter()
        .map(|(path, member)| (path.as_str().to_owned(), member.bytes.clone()))
        .collect();
    (text, members)
}

/// Pack one manifest text and a payload into archive bytes: Stored, manifest first.
fn pack(manifest: &str, members: &[(String, Vec<u8>)]) -> Vec<u8> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(0o644);
    let mut writer = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    writer
        .start_file(MANIFEST_NAME, options)
        .expect("start the manifest");
    writer
        .write_all(manifest.as_bytes())
        .expect("write the manifest");
    for (name, bytes) in members {
        writer.start_file(name.as_str(), options).expect("start a member");
        writer.write_all(bytes).expect("write a member");
    }
    writer
        .finish()
        .expect("finish the archive")
        .into_inner()
}

/// Write one manifest text and a payload into an unpacked working directory.
fn unpack(root: &Path, manifest: &str, members: &[(String, Vec<u8>)]) {
    std::fs::write(root.join(MANIFEST_NAME), manifest).expect("write the manifest");
    for (name, bytes) in members {
        let target = root.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("create a directory");
        }
        std::fs::write(target, bytes).expect("write a member");
    }
}

/// Validate archive bytes, reporting only the refusal.
fn validate_bytes(bytes: Vec<u8>, limits: Limits) -> Result<(), Error> {
    let mut archive = Archive::from_bytes(bytes)?;
    Package::validate(&mut archive, limits)?;
    Ok(())
}

/// Validate an unpacked project, reporting only the refusal.
fn validate_directory(root: &Path, limits: Limits) -> Result<(), Error> {
    let mut directory = Directory::new(root)?;
    Package::validate(&mut directory, limits)?;
    Ok(())
}

/// Validate the same mutation through both readers and require the same refusal.
fn validate_both(
    manifest: &str,
    members: &[(String, Vec<u8>)],
    limits: Limits,
) -> (Result<(), Error>, Result<(), Error>) {
    let packed = validate_bytes(pack(manifest, members), limits);
    let root = tempdir().expect("a scratch directory");
    unpack(root.path(), manifest, members);
    let unpacked = validate_directory(root.path(), limits);
    (packed, unpacked)
}

/// Rewrite one member name in place. Both names must be the same length, so every offset in the
/// container stays exactly where it was.
fn rename_member(bytes: &mut [u8], from: &str, to: &str) {
    assert_eq!(from.len(), to.len(), "renaming must not move any offset");
    let (from, to) = (from.as_bytes(), to.as_bytes());
    for start in 0..bytes.len().saturating_sub(from.len()) {
        if &bytes[start..start + from.len()] == from {
            bytes[start..start + from.len()].copy_from_slice(to);
        }
    }
}

/// Claim a compression method this reader does not admit, in both the local and central headers.
fn forge_method(bytes: &mut [u8], method: u16) {
    let method = method.to_le_bytes();
    for start in 0..bytes.len().saturating_sub(46) {
        if bytes[start..start + 4] == [0x50, 0x4b, 0x03, 0x04] {
            bytes[start + 8..start + 10].copy_from_slice(&method);
        }
        if bytes[start..start + 4] == [0x50, 0x4b, 0x01, 0x02] {
            bytes[start + 10..start + 12].copy_from_slice(&method);
        }
    }
}

/// A destination inside a fresh scratch directory.
fn destination() -> (TempDir, PathBuf) {
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Head.ailuros");
    (scratch, destination)
}

/// Every staging sibling currently beside a destination.
fn staging(destination: &Path) -> Vec<PathBuf> {
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a named destination")
        .to_owned();
    let parent = destination.parent().expect("a parent directory");
    let mut found: Vec<PathBuf> = std::fs::read_dir(parent)
        .expect("read the directory")
        .map(|child| child.expect("a directory entry").path())
        .filter(|child| {
            child
                .file_name()
                .and_then(|child| child.to_str())
                .is_some_and(|child| child.starts_with(&format!("{name}.staging")))
        })
        .collect();
    found.sort();
    found
}

/// The receipt of a completed write, or a panic naming what went wrong instead.
fn publish(snapshot: &Snapshot, destination: &Path, expect: &Expectation) -> Receipt {
    write_snapshot(snapshot, destination, expect, Limits::DEFAULT).expect("the write completes")
}

// ---------------------------------------------------------------------------------------------
// The three reference revisions
// ---------------------------------------------------------------------------------------------

#[test]
fn package_recovery_reference_revisions_share_one_project_and_sheet() {
    for revision in ["bench-1", "card-2", "study-3"] {
        let snapshot = divider(revision);
        let (manifest, members) = parts(&snapshot);
        let (packed, unpacked) = validate_both(&manifest, &members, Limits::DEFAULT);
        assert_eq!(packed, Ok(()), "{revision} validates packed");
        assert_eq!(unpacked, Ok(()), "{revision} validates unpacked");

        let mut archive =
            Archive::from_bytes(pack(&manifest, &members)).expect("the archive opens");
        let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
        assert_eq!(package.manifest().project, PROJECT);
        assert_eq!(package.manifest().revision, revision);
        assert_eq!(package.entry().as_str(), ENTRY);
        assert_eq!(package.role(package.entry()), Some(Role::Source));
        assert_eq!(inspect_version(&mut archive), Ok(1));

        let sheet = snapshot
            .members
            .get(&path("electronics/divider.kicad_sch"))
            .expect("every revision carries the sheet");
        assert_eq!(sheet.bytes, SHEET, "{revision} carries the same sheet bytes");
    }
}

#[test]
fn package_recovery_study_revision_carries_its_derived_provenance() {
    let snapshot = divider("study-3");
    let (manifest, members) = parts(&snapshot);
    let mut archive = Archive::from_bytes(pack(&manifest, &members)).expect("the archive opens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let derived = path("evidence/divider-op.csv");
    assert_eq!(package.role(&derived), Some(Role::Derived));
    assert_eq!(
        package.inputs(&derived),
        Some(
            [
                path("experiments/divider-op.json"),
                path("experiments/divider.cir"),
            ]
            .as_slice()
        )
    );
    assert_eq!(
        package.producer(&derived),
        Some("ngspice-45 via ailuros-divider/1 Linux-x86_64")
    );
    assert_eq!(package.inputs(&path("bench/contacts.csv")), None);
}

#[test]
fn package_recovery_reads_the_published_examples() {
    for (name, revision) in [(CARD, "card-2"), (STUDY, "study-3")] {
        let mut archive = Archive::open_path(Path::new(name)).expect("the example opens");
        let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
        assert_eq!(package.manifest().project, PROJECT);
        assert_eq!(package.manifest().revision, revision);
        assert_eq!(package.entry().as_str(), ENTRY);
        assert_eq!(package.role(package.entry()), Some(Role::Source));

        // The published manifest is what this crate writes: sorted keys, two-space indentation and
        // a final newline, so reading and writing it back reproduces its bytes.
        let mut bytes = Vec::new();
        archive
            .open(MANIFEST_NAME)
            .expect("the manifest opens")
            .read_to_end(&mut bytes)
            .expect("the manifest reads");
        let manifest = Manifest::from_json(&bytes).expect("the manifest types");
        assert_eq!(
            manifest.to_json().expect("it serializes"),
            String::from_utf8(bytes).expect("the manifest is UTF-8")
        );
    }
}

#[test]
fn package_recovery_reads_the_published_dependency_inventory() {
    let mut archive = Archive::open_path(Path::new(STUDY)).expect("the example opens");
    let mut bytes = Vec::new();
    archive
        .open("requirements/dependencies.json")
        .expect("the inventory opens")
        .read_to_end(&mut bytes)
        .expect("the inventory reads");
    let published = Inventory::from_json(&bytes).expect("the inventory types");
    assert_eq!(published.items.len(), 2);
    assert_eq!(
        published.to_json().expect("it serializes"),
        String::from_utf8(bytes).expect("the inventory is UTF-8")
    );
    // Both published entries carry established terms; neither blocks adoption.
    assert!(published.unresolved().is_empty());

    // The entry the Record uses as its review example does block adoption.
    let reviewed = inventory();
    assert_eq!(reviewed.unresolved().len(), 1);
    assert_eq!(reviewed.unresolved()[0].id, "ngspice");
}

// ---------------------------------------------------------------------------------------------
// One mutated condition per copy
// ---------------------------------------------------------------------------------------------

#[test]
fn package_recovery_duplicate_manifest_field() {
    let (manifest, members) = parts(&divider("bench-1"));
    let mutated = manifest.replacen(
        "  \"format\": \"ailuros\",",
        "  \"revision\": \"other\",\n  \"format\": \"ailuros\",",
        1,
    );
    assert_ne!(mutated, manifest, "the mutation applies");
    let (packed, unpacked) = validate_both(&mutated, &members, Limits::DEFAULT);
    assert_eq!(packed, Err(Error::DuplicateKey("revision".to_owned())));
    assert_eq!(unpacked, packed);
}

#[test]
fn package_recovery_duplicate_file_entry_field() {
    let (manifest, members) = parts(&divider("bench-1"));
    let mutated = manifest.replacen(
        "      \"role\": \"source\",",
        "      \"role\": \"source\",\n      \"role\": \"evidence\",",
        1,
    );
    assert_ne!(mutated, manifest, "the mutation applies");
    assert_eq!(
        validate_bytes(pack(&mutated, &members), Limits::DEFAULT),
        Err(Error::DuplicateKey("role".to_owned()))
    );
}

#[test]
fn package_recovery_case_folding_collision() {
    let snapshot = divider("bench-1");
    let (manifest, mut members) = parts(&snapshot);
    let colliding = "bench/CONTACTS.csv";
    let bytes = b"hole,part,pin\n".to_vec();
    let entry = format!(
        "    {{\n      \"path\": \"{colliding}\",\n      \"role\": \"source\",\n      \"sha256\": \"{}\"\n    }},\n    {{\n",
        digest(&bytes)
    );
    let mutated = manifest.replacen("    {\n", &entry, 1);
    members.push((colliding.to_owned(), bytes));
    members.sort();
    assert_eq!(
        validate_bytes(pack(&mutated, &members), Limits::DEFAULT),
        Err(Error::CaseCollision(
            "bench/CONTACTS.csv".to_owned(),
            "bench/contacts.csv".to_owned()
        ))
    );
}

#[test]
fn package_recovery_path_escape() {
    for (name, expected) in [
        ("../x", Error::PathEscape("../x".to_owned())),
        ("/x", Error::AbsolutePath("/x".to_owned())),
        ("C:\\x", Error::AbsolutePath("C:\\x".to_owned())),
        ("a/./b", Error::PathEscape("a/./b".to_owned())),
        ("a//b", Error::PathEscape("a//b".to_owned())),
        ("a\\b", Error::PathEscape("a\\b".to_owned())),
        ("a/", Error::PathEscape("a/".to_owned())),
        ("", Error::PathEscape(String::new())),
    ] {
        assert_eq!(PackagePath::new(name), Err(expected.clone()), "{name}");

        // The same name inside a manifest is refused with the same reason.
        let (manifest, members) = parts(&divider("bench-1"));
        let escaped = name.replace('\\', "\\\\");
        let mutated = manifest.replacen("assembly/bindings.json", &escaped, 1);
        assert_eq!(
            validate_bytes(pack(&mutated, &members), Limits::DEFAULT),
            Err(expected),
            "{name} inside a manifest"
        );
    }
}

/// A path the writer creates is normalized to NFC; a path read from an archive is refused when it
/// is not already NFC, because composing it would name a different file than the archive holds.
#[test]
fn package_recovery_path_is_not_normalized() {
    let decomposed = "mechanical/plac\u{0327}a.json";
    let composed = "mechanical/pla\u{00e7}a.json";

    // The writer's door normalizes, and both spellings arrive at the one composed path.
    assert_eq!(PackagePath::new(decomposed).expect("normalized").as_str(), composed);
    assert_eq!(PackagePath::new(composed).expect("already NFC").as_str(), composed);
    assert_eq!(PackagePath::new(decomposed), PackagePath::new(composed));

    // The archive's door refuses the decomposed spelling by name rather than rewriting it.
    assert_eq!(
        PackagePath::read(decomposed),
        Err(Error::PathNotNormalized(decomposed.to_owned()))
    );
    // The precomposed spelling of the same word needs no rewriting and is admitted at both doors.
    assert!(PackagePath::read(composed).is_ok());
}

/// `café` written decomposed composes, two members differing only in composition collide, and an
/// ASCII path survives both doors byte for byte.
#[test]
fn package_recovery_nfc_composes_collides_and_leaves_ascii_alone() {
    let decomposed = "bench/cafe\u{0301}.csv";
    let composed = "bench/caf\u{00e9}.csv";
    let one = PackagePath::new(decomposed).expect("the decomposed spelling normalizes");
    let other = PackagePath::new(composed).expect("the composed spelling is already NFC");
    assert_eq!(one.as_str(), composed, "e + U+0301 composed to U+00E9");
    assert_eq!(one, other, "both spellings resolve to one PackagePath");
    assert!(
        one.as_str().chars().all(|c| c != '\u{0301}'),
        "no combining mark survives: {:?}",
        one.as_str()
    );

    // Differing only by composition, and by case on top of it, the two still fold to one name.
    let upper = PackagePath::new("bench/CAFE\u{0301}.csv").expect("the upper-case spelling");
    assert!(collides(&upper, &one), "{upper} and {one} name one file");
    assert_eq!(case_fold(upper.as_str()), case_fold(one.as_str()));

    // ASCII is untouched by either door: the same bytes in, the same bytes out.
    for ascii in ["bench/contacts.csv", "a/b/c.json", "revision.txt"] {
        assert_eq!(PackagePath::new(ascii).expect("ASCII").as_str(), ascii);
        assert_eq!(PackagePath::read(ascii).expect("ASCII off disk").as_str(), ascii);
    }
}

/// A snapshot whose members differ only by case is refused **by the writer**, with the same error
/// the reader gives, and nothing is written.
///
/// The two doors have to agree. A case-insensitive file system merges `CAFÉ.csv` and `café.csv`
/// into one file, so an archive carrying both is refused on the way in; a writer that accepted
/// the same pair would produce a package Lince itself could not reopen, which is exactly what the
/// `.ailuros` format contract forbids. A `BTreeMap` key cannot catch it: the two paths are not
/// equal, they only fold together.
#[test]
fn package_recovery_a_case_collision_is_refused_before_anything_is_written() {
    let home = tempfile::tempdir().expect("a destination");
    let destination = home.path().join("divider.ailuros");

    let mut snapshot = divider("card-1");
    snapshot
        .members
        .insert(path("bench/caf\u{00e9}.csv"), Member::plain(Role::Source, b"one\n".to_vec()));
    // Published on its own it is an ordinary member: one name, no collision.
    publish(&snapshot, &destination, &Expectation::absent());

    // Its upper-case twin folds onto it. The decomposed spelling is used on the way in to show
    // that normalization happens first and the collision is found after it, not instead of it.
    let mut colliding = divider("card-1");
    colliding
        .members
        .insert(path("bench/caf\u{00e9}.csv"), Member::plain(Role::Source, b"one\n".to_vec()));
    colliding
        .members
        .insert(path("bench/CAFE\u{0301}.csv"), Member::plain(Role::Source, b"two\n".to_vec()));
    assert_eq!(colliding.members.len(), snapshot.members.len() + 1, "two distinct keys");

    let elsewhere = home.path().join("colliding.ailuros");
    let why = write_snapshot(
        &colliding,
        &elsewhere,
        &Expectation::absent(),
        Limits::DEFAULT,
    )
    .expect_err("a snapshot that cannot be reopened is not written");
    assert!(
        matches!(why, Error::CaseCollision(..)),
        "the writer gives the reader's own error: {why:?}"
    );
    assert!(
        !elsewhere.try_exists().unwrap_or(false),
        "and leaves nothing behind"
    );
    assert!(staging(&elsewhere).is_empty(), "no staging folder survives either");
}

#[test]
fn package_recovery_bad_checksum() {
    let (manifest, mut members) = parts(&divider("card-2"));
    let target = members
        .iter_mut()
        .find(|(name, _)| name.as_str() == "electronics/divider.kicad_sch")
        .expect("the sheet is a member");
    let declared = digest(&target.1);
    target.1.extend_from_slice(b"; edited outside Lince\n");
    let actual = digest(&target.1);
    let expected = Err(Error::DigestMismatch {
        path: "electronics/divider.kicad_sch".to_owned(),
        declared,
        actual,
    });
    let (packed, unpacked) = validate_both(&manifest, &members, Limits::DEFAULT);
    assert_eq!(packed, expected);
    assert_eq!(unpacked, expected);
}

#[test]
fn package_recovery_cycle_of_derived_inputs() {
    let mut snapshot = divider("study-3");
    snapshot.members.insert(
        path("evidence/divider-op.csv"),
        Member::derived(
            b"node,volts\nJ1.2,2.5\n".to_vec(),
            vec![path("experiments/fitted.json")],
            "ngspice-45".to_owned(),
        ),
    );
    snapshot.members.insert(
        path("experiments/fitted.json"),
        Member::derived(
            b"{\"fitted\": true}\n".to_vec(),
            vec![path("evidence/divider-op.csv")],
            "fitter-1".to_owned(),
        ),
    );
    let (manifest, members) = parts(&snapshot);
    let (packed, unpacked) = validate_both(&manifest, &members, Limits::DEFAULT);
    assert_eq!(
        packed,
        Err(Error::DerivedCycle(vec![
            "evidence/divider-op.csv".to_owned(),
            "experiments/fitted.json".to_owned(),
            "evidence/divider-op.csv".to_owned(),
        ]))
    );
    assert_eq!(unpacked, packed);
}

#[test]
fn package_recovery_missing_input() {
    let mut snapshot = divider("study-3");
    snapshot.members.insert(
        path("evidence/divider-op.csv"),
        Member::derived(
            b"node,volts\nJ1.2,2.5\n".to_vec(),
            vec![path("experiments/absent.json")],
            "ngspice-45".to_owned(),
        ),
    );
    let (manifest, members) = parts(&snapshot);
    assert_eq!(
        validate_bytes(pack(&manifest, &members), Limits::DEFAULT),
        Err(Error::MissingInput {
            path: "evidence/divider-op.csv".to_owned(),
            input: "experiments/absent.json".to_owned(),
        })
    );
}

#[test]
fn package_recovery_non_source_entry() {
    let (manifest, members) = parts(&divider("card-2"));
    let mutated = manifest.replacen(
        &format!("      \"path\": \"{ENTRY}\",\n      \"role\": \"source\""),
        &format!("      \"path\": \"{ENTRY}\",\n      \"role\": \"evidence\""),
        1,
    );
    assert_ne!(mutated, manifest, "the mutation applies");
    let expected = Err(Error::EntryNotSource(ENTRY.to_owned()));
    let (packed, unpacked) = validate_both(&mutated, &members, Limits::DEFAULT);
    assert_eq!(packed, expected);
    assert_eq!(unpacked, expected);
}

#[test]
fn package_recovery_missing_member() {
    let (manifest, mut members) = parts(&divider("card-2"));
    members.retain(|(name, _)| name.as_str() != "mechanical/plate.json");
    let expected = Err(Error::MissingMember("mechanical/plate.json".to_owned()));
    let (packed, unpacked) = validate_both(&manifest, &members, Limits::DEFAULT);
    assert_eq!(packed, expected);
    assert_eq!(unpacked, expected);
}

#[test]
fn package_recovery_undeclared_member() {
    let (manifest, mut members) = parts(&divider("card-2"));
    members.push(("release/extra.gbr".to_owned(), b"G04 extra*\n".to_vec()));
    members.sort();
    let expected = Err(Error::UndeclaredMember("release/extra.gbr".to_owned()));
    let (packed, unpacked) = validate_both(&manifest, &members, Limits::DEFAULT);
    assert_eq!(packed, expected);
    assert_eq!(unpacked, expected);
}

#[test]
fn package_recovery_unsupported_version() {
    let (manifest, members) = parts(&divider("bench-1"));
    let mutated = manifest.replacen("\"version\": 1", "\"version\": 2", 1);
    let (packed, unpacked) = validate_both(&mutated, &members, Limits::DEFAULT);
    assert_eq!(packed, Err(Error::UnsupportedVersion(2)));
    assert_eq!(unpacked, packed);

    // An unrecognized version stays available for inspection: the members can still be listed.
    let mut archive = Archive::from_bytes(pack(&mutated, &members)).expect("the archive opens");
    assert_eq!(inspect_version(&mut archive), Ok(2));
    let names = archive.members().expect("the members list");
    assert!(names.iter().any(|name| name == ENTRY));
}

#[test]
fn package_recovery_unsupported_format() {
    let (manifest, members) = parts(&divider("bench-1"));
    let mutated = manifest.replacen("\"format\": \"ailuros\"", "\"format\": \"other\"", 1);
    assert_eq!(
        validate_bytes(pack(&mutated, &members), Limits::DEFAULT),
        Err(Error::UnsupportedFormat)
    );
}

#[test]
fn package_recovery_unsupported_compression() {
    // Only an archive can carry a compression method; an unpacked project cannot represent this.
    let (manifest, members) = parts(&divider("bench-1"));
    let mut bytes = pack(&manifest, &members);
    forge_method(&mut bytes, 12);
    assert!(
        matches!(
            validate_bytes(bytes, Limits::DEFAULT),
            Err(Error::UnsupportedCompression(_))
        ),
        "a method other than Stored or Deflate is refused by name"
    );
}

#[test]
fn package_recovery_second_manifest() {
    // Only an archive can carry one name twice; an unpacked project cannot represent this.
    let (manifest, mut members) = parts(&divider("bench-1"));
    members.push(("manifest.jsox".to_owned(), b"{\"format\": \"other\"}\n".to_vec()));
    let mut bytes = pack(&manifest, &members);
    rename_member(&mut bytes, "manifest.jsox", MANIFEST_NAME);
    assert_eq!(
        validate_bytes(bytes, Limits::DEFAULT),
        Err(Error::DuplicatePath(MANIFEST_NAME.to_owned())),
        "the last manifest never silently wins"
    );
}

#[test]
fn package_recovery_missing_manifest() {
    let (_, members) = parts(&divider("bench-1"));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut writer = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    for (name, bytes) in &members {
        writer.start_file(name.as_str(), options).expect("start a member");
        writer.write_all(bytes).expect("write a member");
    }
    let bytes = writer.finish().expect("finish").into_inner();
    assert_eq!(
        validate_bytes(bytes, Limits::DEFAULT),
        Err(Error::MissingMember(MANIFEST_NAME.to_owned()))
    );
}

// ---------------------------------------------------------------------------------------------
// Exactly at, and one beyond, each injected bound
// ---------------------------------------------------------------------------------------------

/// A snapshot of `count` members, each `size` bytes, with the entry among them.
fn sized(count: usize, size: usize, name_len: usize) -> Snapshot {
    let filling = vec![b'x'; size];
    let mut members = BTreeMap::new();
    plain(&mut members, ENTRY, Role::Source, &filling);
    for index in 1..count {
        let suffix = format!("{index:04}");
        let stem = "m".repeat(name_len.saturating_sub(suffix.len() + 2));
        plain(
            &mut members,
            &format!("{stem}/{suffix}"),
            Role::Source,
            &filling,
        );
    }
    Snapshot {
        project: PROJECT.to_owned(),
        revision: "bound-1".to_owned(),
        entry: path(ENTRY),
        members,
    }
}

#[test]
fn package_recovery_member_count_bound() {
    let limits = Limits::new(4, 64, 1024, 1 << 20, 1 << 20);
    let (manifest, members) = parts(&sized(4, 8, 12));
    assert_eq!(validate_bytes(pack(&manifest, &members), limits), Ok(()));

    let (manifest, members) = parts(&sized(5, 8, 12));
    assert_eq!(
        validate_bytes(pack(&manifest, &members), limits),
        Err(Error::LimitExceeded {
            limit: "max_members",
            at: "bound-1".to_owned(),
        })
    );
}

#[test]
fn package_recovery_path_length_bound() {
    let limits = Limits::new(16, ENTRY.len(), 1024, 1 << 20, 1 << 20);
    let mut snapshot = divider("bench-1");
    snapshot.members.retain(|path, _| path.as_str() == ENTRY);
    let (manifest, members) = parts(&snapshot);
    assert_eq!(
        validate_bytes(pack(&manifest, &members), limits),
        Ok(()),
        "a path of exactly the maximum length is admitted"
    );

    let longer = format!("{ENTRY}x");
    let mutated = manifest.replacen(ENTRY, &longer, 2);
    let members = vec![(longer.clone(), members[0].1.clone())];
    assert_eq!(
        validate_bytes(pack(&mutated, &members), limits),
        Err(Error::LimitExceeded {
            limit: "max_path_len",
            at: longer,
        })
    );
}

#[test]
fn package_recovery_total_expanded_bound() {
    let limits = Limits::new(16, 64, 1 << 20, 64, 1 << 20);
    let (manifest, members) = parts(&sized(2, 32, 12));
    assert_eq!(
        validate_bytes(pack(&manifest, &members), limits),
        Ok(()),
        "a payload of exactly the maximum expanded size is admitted"
    );

    let (manifest, members) = parts(&sized(2, 33, 12));
    assert!(
        matches!(
            validate_bytes(pack(&manifest, &members), limits),
            Err(Error::LimitExceeded {
                limit: "max_total_expanded_bytes",
                ..
            })
        ),
        "one byte beyond the maximum expanded size is refused while it expands"
    );
}

#[test]
fn package_recovery_member_size_bound() {
    let limits = Limits::new(16, 64, 32, 1 << 20, 1 << 20);
    let (manifest, members) = parts(&sized(1, 32, 12));
    assert_eq!(validate_bytes(pack(&manifest, &members), limits), Ok(()));

    let (manifest, members) = parts(&sized(1, 33, 12));
    assert_eq!(
        validate_bytes(pack(&manifest, &members), limits),
        Err(Error::LimitExceeded {
            limit: "max_member_bytes",
            at: ENTRY.to_owned(),
        })
    );
}

#[test]
fn package_recovery_manifest_size_bound() {
    let (manifest, members) = parts(&sized(1, 8, 12));
    let exact = Limits::new(16, 64, 1024, 1 << 20, manifest.len() as u64);
    assert_eq!(validate_bytes(pack(&manifest, &members), exact), Ok(()));

    let tight = Limits::new(16, 64, 1024, 1 << 20, manifest.len() as u64 - 1);
    assert_eq!(
        validate_bytes(pack(&manifest, &members), tight),
        Err(Error::LimitExceeded {
            limit: "max_manifest_bytes",
            at: MANIFEST_NAME.to_owned(),
        })
    );
}

// ---------------------------------------------------------------------------------------------
// Links, which neither reader follows
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn package_recovery_link_member_is_refused() {
    let scratch = tempdir().expect("a scratch directory");
    let root = scratch.path().join("project");
    std::fs::create_dir(&root).expect("create the root");
    let (manifest, members) = parts(&divider("bench-1"));
    unpack(&root, &manifest, &members);

    let outside = scratch.path().join("private.key");
    std::fs::write(&outside, b"not yours\n").expect("write the outsider");
    std::os::unix::fs::symlink(&outside, root.join("assembly/leak.json")).expect("link it in");

    assert_eq!(
        validate_directory(&root, Limits::DEFAULT),
        Err(Error::Link("assembly/leak.json".to_owned())),
        "a link is refused by name rather than followed"
    );
}

// ---------------------------------------------------------------------------------------------
// Writing, rejection and the four interruption points
// ---------------------------------------------------------------------------------------------

#[test]
fn package_recovery_write_then_reopen() {
    let (_scratch, destination) = destination();
    let receipt = publish(&divider("card-2"), &destination, &Expectation::absent());
    assert_eq!(receipt.project, PROJECT);
    assert_eq!(receipt.revision, "card-2");
    assert_eq!(
        receipt.sha256,
        digest(&std::fs::read(&destination).expect("the destination reads"))
    );
    assert!(staging(&destination).is_empty(), "nothing is left staged");

    let mut archive = Archive::open_path(&destination).expect("it reopens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    assert_eq!(package.files().len(), divider("card-2").members.len());
}

#[test]
fn package_recovery_zero_published_changes_on_rejection() {
    let (_scratch, destination) = destination();
    publish(&divider("bench-1"), &destination, &Expectation::absent());
    let before = std::fs::read(&destination).expect("the destination reads");

    let mut rejected = divider("card-2");
    rejected
        .members
        .get_mut(&path(ENTRY))
        .expect("the entry is a member")
        .role = Role::Evidence;
    assert_eq!(
        write_snapshot(
            &rejected,
            &destination,
            &Expectation::at(PROJECT, "bench-1"),
            Limits::DEFAULT
        ),
        Err(Error::EntryNotSource(ENTRY.to_owned()))
    );
    assert_eq!(
        std::fs::read(&destination).expect("the destination reads"),
        before,
        "a rejection publishes nothing"
    );
    assert!(staging(&destination).is_empty(), "and leaves nothing staged");
}

#[test]
fn package_recovery_a_stale_writer_cannot_replace_newer_work() {
    let (_scratch, destination) = destination();
    publish(&divider("bench-1"), &destination, &Expectation::absent());
    publish(
        &divider("card-2"),
        &destination,
        &Expectation::at(PROJECT, "bench-1"),
    );
    let before = std::fs::read(&destination).expect("the destination reads");

    // A second writer still holding the first revision may not overwrite the second.
    assert_eq!(
        write_snapshot(
            &divider("study-3"),
            &destination,
            &Expectation::at(PROJECT, "bench-1"),
            Limits::DEFAULT
        ),
        Err(Error::DestinationConflict {
            expected: format!("{PROJECT}@bench-1"),
            found: format!("{PROJECT}@card-2"),
        })
    );
    assert_eq!(
        std::fs::read(&destination).expect("the destination reads"),
        before
    );
    assert!(staging(&destination).is_empty());
}

#[test]
fn package_recovery_reading_a_project_is_not_authority_to_overwrite_it() {
    let (_scratch, destination) = destination();
    publish(&divider("bench-1"), &destination, &Expectation::absent());
    let before = std::fs::read(&destination).expect("the destination reads");

    // A caller that states no expectation is asking to create, never to replace.
    assert_eq!(
        write_snapshot(
            &divider("card-2"),
            &destination,
            &Expectation::absent(),
            Limits::DEFAULT
        ),
        Err(Error::DestinationConflict {
            expected: "absent".to_owned(),
            found: format!("{PROJECT}@bench-1"),
        })
    );
    assert_eq!(
        std::fs::read(&destination).expect("the destination reads"),
        before
    );
}

#[test]
fn package_recovery_interrupted_before_replacement_keeps_the_original() {
    for at in [
        Interrupt::AfterStaging,
        Interrupt::AfterVerification,
        Interrupt::BeforeReplacement,
    ] {
        let (_scratch, destination) = destination();
        let original = publish(&divider("bench-1"), &destination, &Expectation::absent());
        let before = std::fs::read(&destination).expect("the destination reads");

        let outcome = write_snapshot_interrupted(
            &divider("card-2"),
            &destination,
            &Expectation::at(PROJECT, "bench-1"),
            Limits::DEFAULT,
            at,
        )
        .expect("the interrupted write reports an outcome");
        let Outcome::Interrupted {
            at: stopped,
            receipt,
            temporary,
        } = outcome
        else {
            panic!("the write was supposed to stop at {at:?}");
        };
        assert_eq!(stopped, at);
        assert_eq!(receipt.revision, "card-2");
        let temporary = temporary.expect("the staged sibling is still on disk");
        assert!(temporary.exists());
        assert_eq!(
            std::fs::read(&destination).expect("the destination reads"),
            before,
            "before replacement the original survives"
        );

        // At the uncertain boundary the complete surviving snapshot is named by digest.
        let recovery = recover(&destination, Limits::DEFAULT).expect("recovery identifies one");
        assert_eq!(recovery.surviving, original);
        assert_eq!(recovery.surviving_at, destination);
        assert_eq!(recovery.stale_temporaries, vec![temporary.clone()]);

        discard_temporaries(&destination, &recovery.stale_temporaries)
            .expect("the caller discards them explicitly");
        assert!(!temporary.exists());
        assert_eq!(
            std::fs::read(&destination).expect("the destination reads"),
            before
        );
    }
}

#[test]
fn package_recovery_interrupted_after_replacement_keeps_the_new_snapshot() {
    let (_scratch, destination) = destination();
    publish(&divider("bench-1"), &destination, &Expectation::absent());

    let outcome = write_snapshot_interrupted(
        &divider("card-2"),
        &destination,
        &Expectation::at(PROJECT, "bench-1"),
        Limits::DEFAULT,
        Interrupt::AfterReplacement,
    )
    .expect("the interrupted write reports an outcome");
    let Outcome::Interrupted {
        at,
        receipt,
        temporary,
    } = outcome
    else {
        panic!("the write was supposed to stop after replacement");
    };
    assert_eq!(at, Interrupt::AfterReplacement);
    assert_eq!(temporary, None, "the staged file became the destination");
    assert_eq!(
        receipt.sha256,
        digest(&std::fs::read(&destination).expect("the destination reads")),
        "after a confirmed durable replacement the new snapshot survives"
    );

    let recovery = recover(&destination, Limits::DEFAULT).expect("recovery identifies one");
    assert_eq!(recovery.surviving, receipt);
    assert_eq!(recovery.surviving_at, destination);
    assert!(recovery.stale_temporaries.is_empty());
}

#[test]
fn package_recovery_interrupted_first_write_is_identified_by_digest() {
    let (_scratch, destination) = destination();
    let outcome = write_snapshot_interrupted(
        &divider("study-3"),
        &destination,
        &Expectation::absent(),
        Limits::DEFAULT,
        Interrupt::AfterStaging,
    )
    .expect("the interrupted write reports an outcome");
    let Outcome::Interrupted {
        receipt, temporary, ..
    } = outcome
    else {
        panic!("the write was supposed to stop after staging");
    };
    let temporary = temporary.expect("the staged sibling is still on disk");
    assert!(!destination.exists(), "nothing was published");

    let recovery = recover(&destination, Limits::DEFAULT).expect("recovery identifies one");
    assert_eq!(recovery.surviving, receipt);
    assert_eq!(recovery.surviving_at, temporary);
    assert!(recovery.stale_temporaries.is_empty());
    assert_eq!(
        recovery.surviving.sha256,
        digest(&std::fs::read(&temporary).expect("the staged file reads"))
    );
}

#[test]
fn package_recovery_indeterminate_when_nothing_is_complete() {
    let (_scratch, destination) = destination();
    std::fs::write(
        destination.with_file_name("Head.ailuros.staging-0"),
        b"PK\x03\x04 truncated",
    )
    .expect("leave a torn staging file");
    assert_eq!(
        recover(&destination, Limits::DEFAULT),
        Err(Error::Indeterminate(destination.display().to_string()))
    );
}

#[test]
fn package_recovery_discarding_refuses_an_unrelated_path() {
    let (scratch, destination) = destination();
    let unrelated = scratch.path().join("Other.ailuros");
    std::fs::write(&unrelated, b"someone else's project\n").expect("write the outsider");
    assert_eq!(
        discard_temporaries(&destination, &[unrelated.clone()]),
        Err(Error::PathEscape(unrelated.display().to_string()))
    );
    assert!(unrelated.exists(), "nothing the caller did not name is removed");
}

// ---------------------------------------------------------------------------------------------
// Round trips
// ---------------------------------------------------------------------------------------------

#[test]
fn package_recovery_no_op_round_trip_is_byte_stable() {
    let (scratch, destination) = destination();
    publish(&divider("study-3"), &destination, &Expectation::absent());
    let first = std::fs::read(&destination).expect("the destination reads");

    let mut archive = Archive::open_path(&destination).expect("it reopens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let snapshot = Snapshot::from_package(&package, &mut archive).expect("it reads back whole");
    drop(archive);

    let again = scratch.path().join("Again.ailuros");
    publish(&snapshot, &again, &Expectation::absent());
    assert_eq!(
        std::fs::read(&again).expect("the second destination reads"),
        first,
        "writing an unchanged package reproduces identical bytes"
    );
}

#[test]
fn package_recovery_unfamiliar_source_survives_an_unrelated_edit() {
    let (_scratch, destination) = destination();
    let mut snapshot = divider("card-2");
    snapshot.members.insert(
        path("vendor/unfamiliar.dat"),
        Member::plain(Role::Source, UNFAMILIAR.to_vec()),
    );
    publish(&snapshot, &destination, &Expectation::absent());

    let mut archive = Archive::open_path(&destination).expect("it reopens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    assert_eq!(
        package.role(&path("vendor/unfamiliar.dat")),
        Some(Role::Source),
        "a valid unfamiliar source stays readable"
    );
    let mut edited = Snapshot::from_package(&package, &mut archive).expect("it reads back whole");
    drop(archive);

    edited.revision = "card-3".to_owned();
    edited
        .members
        .get_mut(&path("bench/contacts.csv"))
        .expect("the contact map is a member")
        .bytes = b"hole,part,pin\nA1,R1,1\nB2,R2,1\n".to_vec();
    publish(&edited, &destination, &Expectation::at(PROJECT, "card-2"));

    let mut archive = Archive::open_path(&destination).expect("it reopens again");
    Package::validate(&mut archive, Limits::DEFAULT).expect("it still validates");
    let mut bytes = Vec::new();
    archive
        .open("vendor/unfamiliar.dat")
        .expect("the unfamiliar member opens")
        .read_to_end(&mut bytes)
        .expect("it reads");
    assert_eq!(
        bytes, UNFAMILIAR,
        "an unrelated edit leaves it byte for byte"
    );
}

#[test]
fn package_recovery_archive_and_directory_agree_on_a_valid_revision() {
    let scratch = tempdir().expect("a scratch directory");
    let root = scratch.path().join("unpacked");
    std::fs::create_dir(&root).expect("create the root");
    let (manifest, members) = parts(&divider("study-3"));
    unpack(&root, &manifest, &members);

    let mut directory = Directory::new(&root).expect("the directory opens");
    let unpacked = Package::validate(&mut directory, Limits::DEFAULT).expect("it validates");
    let mut archive = Archive::from_bytes(pack(&manifest, &members)).expect("the archive opens");
    let packed = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");

    assert_eq!(packed.manifest(), unpacked.manifest());
    assert_eq!(
        directory.members().expect("the directory lists members"),
        archive.members().expect("the archive lists members"),
        "the same logical paths describe both"
    );
}
