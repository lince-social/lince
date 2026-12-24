//! 01-project.lingua: "Keep the KiCad project files together." An existing KiCad project on disk
//! is captured whole into `electronics/`: the project, every referenced sheet, the board, custom
//! rules, both library tables, the project symbols and footprints, and the model files a decision
//! authorizes, each by relative path and content digest. Per-user state, recovery files, caches
//! and local secrets stay out and are named. An older sheet is kept byte for byte and opens
//! read-only with its reason.
//!
//! The project is the published card's own KiCad files, written to a scratch directory with a
//! child sheet, models and local clutter added. The expected digests are computed here from the
//! bytes written to disk, not asked of the code under test.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::dependencies::Item;
use lince_ailuros_package::read::{Archive, Package, Source as _};
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::Error;
use lince_ailuros_project::dependencies::{Change, Decision};
use lince_ailuros_project::session::{CapturedKind, Edit, Seed, Session, sha256_hex};

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);

/// The model a recorded decision authorizes, by these exact bytes.
const R_MODEL: &[u8] = b"ISO-10303-21; R_Test body\n";

/// The card's KiCad files, by path relative to its `electronics/` directory.
fn card_kicad() -> BTreeMap<String, Vec<u8>> {
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
    let names: Vec<String> = package
        .files()
        .iter()
        .map(|file| file.path.as_str().to_owned())
        .filter(|path| path.starts_with("electronics/"))
        .collect();
    names
        .into_iter()
        .map(|name| {
            let mut bytes = Vec::new();
            archive
                .open(&name)
                .expect("the member exists")
                .read_to_end(&mut bytes)
                .expect("the member reads");
            (name.trim_start_matches("electronics/").to_owned(), bytes)
        })
        .collect()
}

/// `text` with `insert` placed just before its final closing parenthesis.
fn before_last_paren(text: &[u8], insert: &str) -> Vec<u8> {
    let at = text
        .iter()
        .rposition(|byte| *byte == b')')
        .expect("an s-expression closes");
    let mut out = text[..at].to_vec();
    out.extend_from_slice(insert.as_bytes());
    out.extend_from_slice(&text[at..]);
    out
}

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
    std::fs::write(path, bytes).expect("written");
}

/// The card's KiCad project on disk, with a child sheet from an older KiCad, models, custom rules
/// and the clutter a real project directory carries.
fn kicad_project(root: &Path) {
    let mut files = card_kicad();
    let sheet = files
        .remove("divider.kicad_sch")
        .expect("the card has its root sheet");
    write(
        root,
        "divider.kicad_sch",
        &before_last_paren(
            &sheet,
            "\n  (sheet (at 152.4 50.8) (size 20.32 10.16) \
             (uuid \"7e1c0a44-5a0b-4c55-9d3e-0000000c0001\")\n    \
             (property \"Sheetname\" \"Child\" (at 152.4 49.53 0))\n    \
             (property \"Sheetfile\" \"child.kicad_sch\" (at 152.4 62.23 0))\n    \
             (property \"Sim.Library\" \"${KIPRJMOD}/spice/divider.lib\" (at 152.4 63.5 0)))\n",
        ),
    );
    let footprint = files
        .remove("Ailuros.pretty/R_Test.kicad_mod")
        .expect("the card has R_Test");
    write(
        root,
        "Ailuros.pretty/R_Test.kicad_mod",
        &before_last_paren(
            &footprint,
            "\n  (model \"${KIPRJMOD}/models/R_Test.step\" (offset (xyz 0 0 0)) \
             (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))\n  \
             (model \"${KICAD9_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603.step\")\n",
        ),
    );
    let footprint = files
        .remove("Ailuros.pretty/J1_Test.kicad_mod")
        .expect("the card has J1_Test");
    write(
        root,
        "Ailuros.pretty/J1_Test.kicad_mod",
        &before_last_paren(&footprint, "\n  (model \"models/J1_Test.step\")\n"),
    );
    for (relative, bytes) in &files {
        write(root, relative, bytes);
    }

    // A child sheet from a KiCad generation before the supported one.
    let mut ids = lince_ecad::kicad::Identities::seeded("kicad capture child");
    let blank = lince_ecad::kicad::sheet::blank_files("child", &mut ids).expect("a blank sheet");
    let current = format!("(version {})", lince_ecad::kicad::SHEET_VERSION);
    let child = String::from_utf8(blank["child.kicad_sch"].clone()).expect("text");
    assert!(child.contains(&current), "the blank sheet states its version");
    write(
        root,
        "child.kicad_sch",
        child.replace(&current, "(version 20171130)").as_bytes(),
    );

    write(root, "models/R_Test.step", R_MODEL);
    write(root, "models/J1_Test.step", b"ISO-10303-21; J1 body\n");
    write(root, "spice/divider.lib", b".subckt divider 1 2 3\n.ends\n");
    write(
        root,
        "divider.kicad_dru",
        b"(version 1)\n(rule \"edge\" (constraint edge_clearance (min 0.5mm)))\n",
    );

    // What a project directory also holds and a revision never does.
    write(root, "divider.kicad_prl", b"{\"board\": {}}\n");
    write(root, "_autosave-divider.kicad_sch", b"(kicad_sch)\n");
    write(root, "~divider.kicad_sch.lck", b"{}\n");
    write(root, "fp-info-cache", b"0\n");
    write(root, "divider-backups/divider-2026-12-18.zip", b"PK");
    write(root, ".env", b"VENDOR_TOKEN=not-for-the-package\n");
    write(root, "notes.txt", b"bring the meter\n");
}

#[test]
fn a_kicad_project_is_captured_whole_and_its_local_state_stays_out() {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let root = scratch.path().join("divider");
    kicad_project(&root);

    let (mut session, _) = Session::new_project("Head", Seed::Protoboard).expect("a project");
    // The R_Test model's bytes are declared and their inclusion decided; nothing else is.
    let declared = Item {
        affects: vec!["show the board in 3D".to_owned()],
        alternative: None,
        digest_scope: None,
        id: "r-test-model".to_owned(),
        included: true,
        kind: "model".to_owned(),
        license: "CC-BY-SA-4.0".to_owned(),
        origin: "the part maker's model page".to_owned(),
        reason: None,
        redistribution: "allowed with attribution".to_owned(),
        revision: "1".to_owned(),
        sha256: Some(sha256_hex(R_MODEL)),
        source: "https://example.invalid/r-test.step".to_owned(),
    };
    for change in [
        Change::Add(Box::new(declared)),
        Change::Record(Box::new(Decision::accept("r-test-model", "builder"))),
    ] {
        let preview = session
            .preview(&Edit::Dependency(change))
            .expect("the review change previews");
        session.apply(preview).expect("the review change applies");
    }

    let capture = session
        .capture_kicad(&root, "divider.kicad_pro")
        .expect("the project is captured");
    assert_eq!(capture.project, "electronics/divider.kicad_pro");

    // Every file the project uses, by relative path and the digest of the bytes on disk.
    let expected = [
        ("divider.kicad_pro", CapturedKind::Project),
        ("divider.kicad_sch", CapturedKind::Sheet),
        ("child.kicad_sch", CapturedKind::Sheet),
        ("divider.kicad_pcb", CapturedKind::Board),
        ("divider.kicad_dru", CapturedKind::CustomRules),
        ("sym-lib-table", CapturedKind::LibraryTable),
        ("fp-lib-table", CapturedKind::LibraryTable),
        ("Ailuros.kicad_sym", CapturedKind::SymbolLibrary),
        ("Ailuros.pretty/J1_Test.kicad_mod", CapturedKind::Footprint),
        ("Ailuros.pretty/R_Test.kicad_mod", CapturedKind::Footprint),
        ("models/R_Test.step", CapturedKind::Model),
    ];
    for (from, kind) in expected {
        let one = capture
            .member(from)
            .unwrap_or_else(|| panic!("{from} is captured: {:?}", capture.left_out));
        assert_eq!(one.kind, kind, "{from}");
        assert_eq!(one.path, format!("electronics/{from}"), "the same relative layout");
        let on_disk = std::fs::read(root.join(from)).expect("the file is on disk");
        assert_eq!(one.sha256, sha256_hex(&on_disk), "{from}: its content digest");
        assert_eq!(
            session.bytes_of(&one.path),
            Some(on_disk.as_slice()),
            "{from}: staged byte for byte"
        );
    }
    assert_eq!(
        capture.captured.len(),
        expected.len(),
        "nothing else is captured: {:?}",
        capture.captured
    );
    assert_eq!(
        capture
            .member("models/R_Test.step")
            .and_then(|one| one.authorized_by.as_deref()),
        Some("r-test-model"),
        "the model travels because a decision covers its exact bytes"
    );

    // Everything considered and left out is named with its reason.
    for (from, why) in [
        ("divider.kicad_prl", "local KiCad state"),
        ("_autosave-divider.kicad_sch", "local KiCad state"),
        ("~divider.kicad_sch.lck", "local KiCad state"),
        ("fp-info-cache", "local KiCad state"),
        ("divider-backups", "local KiCad state"),
        (".env", "local secret"),
        ("notes.txt", "not referenced by the project"),
        ("models/J1_Test.step", "no recorded decision"),
        ("spice/divider.lib", "no recorded decision"),
        (
            "${KICAD9_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603.step",
            "external dependency",
        ),
    ] {
        let reason = capture
            .left(from)
            .unwrap_or_else(|| panic!("{from} is listed as left out: {:?}", capture.left_out));
        assert!(reason.contains(why), "{from}: {reason}");
    }
    for path in session.sources().keys() {
        assert!(
            !path.ends_with(".kicad_prl")
                && !path.contains("_autosave")
                && !path.ends_with(".lck")
                && !path.contains("backups")
                && !path.ends_with("fp-info-cache")
                && !path.ends_with(".env")
                && !path.ends_with("notes.txt")
                && !path.ends_with("J1_Test.step")
                && !path.ends_with("divider.lib"),
            "{path} must not be staged"
        );
    }

    // The older child sheet is kept and reported read-only with its reason.
    assert!(
        capture
            .read_only
            .iter()
            .any(|(path, why)| path == "electronics/child.kicad_sch" && why.contains("predates")),
        "{:?}",
        capture.read_only
    );

    // Saved and reopened elsewhere: the same bytes, and the same precise reason on inspection.
    let saved = scratch.path().join("Head.ailuros");
    session
        .save_revision(&saved, Expectation::absent())
        .expect("the project saves");
    let mut archive = Archive::open_path(&saved).expect("the saved project opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
    assert!(
        listed
            .unavailable
            .iter()
            .any(|why| why.contains("electronics/child.kicad_sch") && why.contains("predates")),
        "{:?}",
        listed.unavailable
    );
    let mut archive = Archive::open_path(&saved).expect("the saved project opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    for one in &capture.captured {
        assert_eq!(
            reopened.bytes_of(&one.path).map(sha256_hex),
            Some(one.sha256.clone()),
            "{} travels unchanged",
            one.path
        );
    }
}

/// A KiCad project is captured whole or not at all: a sheet it names and does not carry refuses
/// the capture, naming the file, and stages nothing.
#[test]
fn a_project_missing_a_referenced_sheet_is_refused_and_nothing_is_staged() {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let root = scratch.path().join("divider");
    kicad_project(&root);
    std::fs::remove_file(root.join("child.kicad_sch")).expect("the child is removed");

    let (mut session, _) = Session::new_project("Head", Seed::Protoboard).expect("a project");
    let before: Vec<String> = session.sources().keys().cloned().collect();
    match session.capture_kicad(&root, "divider.kicad_pro") {
        Err(Error::Refused(text)) => {
            assert!(text.contains("child.kicad_sch"), "the missing sheet is named: {text}");
            assert!(text.contains("whole or not at all"), "{text}");
        }
        other => panic!("a project missing a sheet must be refused, got {other:?}"),
    }
    let after: Vec<String> = session.sources().keys().cloned().collect();
    assert_eq!(after, before, "nothing was staged");

    // A name that is not a bare project file is refused before anything is read.
    assert!(matches!(
        session.capture_kicad(&root, "../divider.kicad_pro"),
        Err(Error::Refused(_))
    ));
}
