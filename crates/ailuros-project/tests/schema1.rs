//! 01-project: "Retain the schema 1 JSON reader in `crates/ecad/src/lib.rs`. For B43, preview a
//! conversion and verify six placements, twelve terminals and five nets. Preserve each pin-to-pad
//! mapping. Ask for review wherever the old source lacks information, including real part values.
//! Keep the original available. Reject a conversion that silently fills gaps."
//!
//! The expected facts come from the fixture (`crates/ecad/tests/fixtures/b43.json`), read through
//! the retained reader, and the written files are read again here through the KiCad readers. The
//! conversion's own counts are never what is compared against.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::Error;
use lince_ailuros_project::schema1::{ORIGINAL_DIR, UNANSWERED};
use lince_ailuros_project::session::{Seed, Session};
use lince_ecad::Document;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::sheet::SheetFile;

const B43: &[u8] = include_bytes!("../../ecad/tests/fixtures/b43.json");

/// A project with no KiCad project yet.
fn bench_only() -> Session {
    Session::new_project("Head", Seed::Protoboard)
        .expect("a project")
        .0
}

/// A real value for every placement of B43.
fn values() -> BTreeMap<String, String> {
    [
        ("J1", "2-pin header"),
        ("S1", "push button"),
        ("U1", "NE555"),
        ("Q1", "2N7000"),
        ("D1", "red LED"),
        ("J2", "1-pin header"),
    ]
    .into_iter()
    .map(|(r, v)| (r.to_owned(), v.to_owned()))
    .collect()
}

/// The written KiCad files, by their name inside the KiCad project.
fn kicad(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .filter_map(|(path, bytes)| {
            let name = path.strip_prefix("electronics/")?;
            (!name.starts_with("schema1/")).then(|| (name.to_owned(), bytes.clone()))
        })
        .collect()
}

#[test]
fn b43_is_previewed_with_six_placements_twelve_terminals_and_five_nets() {
    let session = bench_only();
    let original = Document::reopen(B43).expect("the retained reader opens B43");
    let design = original.design();
    let conversion = session
        .preview_schema1("b43", B43, &BTreeMap::new())
        .expect("B43 previews");
    assert_eq!(
        (conversion.placements, conversion.terminals, conversion.nets),
        (6, 12, 5)
    );

    // Read the written files again, independently of the conversion's own check.
    let files = kicad(&conversion.files);
    let sheet = ProjectSheet::read(&files).expect("the written project reads");
    let projection = sheet.project(&files, 43).expect("and projects");
    let back = projection.document.design();
    assert_eq!(back.instances.len(), 6, "six placements");
    let terminals: usize = back
        .instances
        .values()
        .map(|i| back.parts[&i.part].terminals.len())
        .sum();
    assert_eq!(terminals, 12, "twelve terminals");
    assert_eq!(back.nets.len(), 5, "five nets");
    let names: BTreeSet<&str> = back.nets.values().map(|n| n.name.as_str()).collect();
    assert_eq!(
        names,
        BTreeSet::from(["DRIVE", "GND", "STIM", "TIMER", "VCC"])
    );

    // Every pin lands on the pad the original names, and the old pin number is reported.
    for instance in design.instances.values() {
        let converted = back
            .instances
            .values()
            .find(|i| i.label == instance.label)
            .unwrap_or_else(|| panic!("{} is placed", instance.label));
        for t in design.parts[&instance.part].terminals.values() {
            assert!(
                back.parts[&converted.part]
                    .terminals
                    .values()
                    .any(|k| k.pad == t.pad && k.label == t.label && k.pin == t.pad),
                "{} {} lands on pad {} through KiCad pin {}",
                instance.label,
                t.label,
                t.pad,
                t.pad
            );
            let mapping = conversion
                .mappings
                .iter()
                .find(|m| m.reference == instance.label && m.pad == t.pad)
                .unwrap_or_else(|| panic!("{} pad {} is reported", instance.label, t.pad));
            assert_eq!(mapping.schema1_pin, t.pin, "the old pin number is kept");
            assert_eq!(mapping.kicad_pin, t.pad);
        }
    }
    // S1's STIM was pin 1 on pad 11; KiCad now calls that pin 11.
    let stim = conversion
        .mappings
        .iter()
        .find(|m| m.reference == "S1")
        .expect("S1 is reported");
    assert_eq!(
        (stim.label.as_str(), stim.schema1_pin.as_str(), stim.pad.as_str()),
        ("STIM", "1", "11")
    );

    // Each placement's value is asked, never invented, and the preview writes KiCad's empty one.
    let asked: BTreeSet<&str> = conversion
        .questions
        .iter()
        .map(|q| q.reference.as_str())
        .collect();
    assert_eq!(asked, BTreeSet::from(["D1", "J1", "J2", "Q1", "S1", "U1"]));
    let root = SheetFile::parse("b43.kicad_sch", &files["b43.kicad_sch"]).expect("the sheet");
    assert!(root.symbols().iter().all(|s| s.value == UNANSWERED));

    // What is not carried is said: the board, its copper and the module's port.
    let board = format!("{} copper item(s)", design.board.copper.len());
    assert!(
        conversion.not_converted.iter().any(|line| line.contains(&board)),
        "{:?}",
        conversion.not_converted
    );
    assert!(
        conversion
            .not_converted
            .iter()
            .any(|line| line.contains("module port out at J2.11")),
        "{:?}",
        conversion.not_converted
    );
    assert!(!conversion.drawn.is_empty(), "what the conversion drew is stated");

    // The original travels with it, byte for byte.
    assert_eq!(
        conversion.files.get(&format!("{ORIGINAL_DIR}b43.json")).map(Vec::as_slice),
        Some(B43)
    );

    // Unanswered, it is not accepted, and the refusal names what it asks.
    match session.accept_schema1(&conversion) {
        Err(Error::Refused(why)) => {
            for reference in asked {
                assert!(why.contains(reference), "{reference}: {why}");
            }
        }
        other => panic!("an unanswered conversion is refused, got {other:?}"),
    }
}

#[test]
fn an_answered_conversion_is_adopted_with_its_original() {
    let mut session = bench_only();
    let conversion = session
        .preview_schema1("b43", B43, &values())
        .expect("B43 previews");
    assert!(conversion.questions.is_empty(), "{:?}", conversion.questions);
    let preview = session
        .accept_schema1(&conversion)
        .expect("the answered conversion is accepted");
    session.apply(preview).expect("it is adopted");

    assert_eq!(
        session.bytes_of(&format!("{ORIGINAL_DIR}b43.json")),
        Some(B43),
        "the original is kept unchanged"
    );
    let sheet = SheetFile::parse(
        "b43.kicad_sch",
        session
            .bytes_of("electronics/b43.kicad_sch")
            .expect("the sheet is staged"),
    )
    .expect("the sheet parses");
    let written: BTreeMap<String, String> = sheet
        .symbols()
        .iter()
        .map(|s| (s.reference.clone(), s.value.clone()))
        .collect();
    assert_eq!(written, values(), "each answered value is written");

    // The project now has its KiCad project: a second conversion is not offered.
    assert!(matches!(
        session.preview_schema1("b43", B43, &values()),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn a_bench_conversion_replaces_only_the_untouched_editor_seed_in_one_edit() {
    use lince_ailuros_project::session::Edit;
    // Retired names come before and after b43. An exact name is replaced in place.
    for name in ["Head", "b43", "zzz"] {
        let (mut session, _) = Session::new_for_editor(None, name, Seed::Protoboard).unwrap();
        let before = session.sources().clone();
        let sheet = format!("electronics/{name}.kicad_sch");
        let project = format!("electronics/{name}.kicad_pro");
        let pending = session.preview_schema1("b43", B43, &BTreeMap::new()).unwrap();
        assert_eq!((pending.placements, pending.terminals, pending.nets), (6, 12, 5));
        assert_eq!(pending.questions.len(), 6);
        assert!(pending.drawn.iter().any(|note| note.contains(&sheet) && note.contains(&project)));
        assert!(session.accept_schema1(&pending).is_err());
        assert_eq!(session.sources(), &before);
        let conversion = session.preview_schema1("b43", B43, &values()).unwrap();
        for path in [sheet.as_str(), project.as_str(), "electronics/Ailuros.kicad_sym", "bench/layout.json"] {
            let stale = session.accept_schema1(&conversion).unwrap();
            let mut bytes = before[path].bytes.clone();
            bytes.push(b'\n');
            let change = session.preview(&Edit::Source { path: path.to_owned(), bytes }).unwrap();
            session.apply(change).unwrap();
            let protected = session.sources().clone();
            assert!(session.apply(stale).is_err());
            assert!(session.accept_schema1(&conversion).is_err());
            assert!(session.preview_schema1("b43", B43, &values()).is_err());
            assert_eq!(session.sources(), &protected);
            session.undo().unwrap();
            assert_eq!(session.sources(), &before);
        }
        let preview = session.accept_schema1(&conversion).unwrap();
        assert!(preview.sources.contains(&sheet) && preview.sources.contains(&project));
        session.apply(preview).unwrap();
        assert_eq!(session.entry(), "bench/layout.json");
        for path in ["bench/layout.json", "bench/contacts.csv"] {
            assert_eq!(session.sources()[path], before[path]);
        }
        for suffix in ["kicad_sch", "kicad_pro"] {
            let files: Vec<_> = session.sources().keys()
                .filter(|p| p.ends_with(suffix)).cloned().collect();
            assert_eq!(files, [format!("electronics/b43.{suffix}")]);
        }
        assert_eq!(session.bytes_of("electronics/schema1/b43.json"), Some(B43));
        let converted = session.sources().clone();
        assert!(session.preview_schema1("b43", B43, &values()).is_err());
        session.undo().unwrap();
        assert_eq!(session.sources(), &before);
        session.redo().unwrap();
        assert_eq!(session.sources(), &converted);
    }
    let (sheet, _) = Session::new_for_editor(None, "Head", Seed::Sheet).unwrap();
    assert!(sheet.preview_schema1("b43", B43, &values()).is_err());
}

#[test]
fn a_conversion_never_fills_a_gap_silently() {
    let session = bench_only();
    // An answer for a placement the original lacks, and a blank one, are refused by name.
    let mut stray = values();
    stray.insert("R9".to_owned(), "1k".to_owned());
    match session.preview_schema1("b43", B43, &stray) {
        Err(Error::Unsupported { reason, .. }) => assert!(reason.contains("R9"), "{reason}"),
        other => panic!("expected a refusal naming R9, got {other:?}"),
    }
    let mut blank = values();
    blank.insert("J1".to_owned(), " ".to_owned());
    assert!(session.preview_schema1("b43", B43, &blank).is_err());

    // Only schema 1 is converted here.
    let mut value: serde_json::Value = serde_json::from_slice(B43).expect("json");
    value["schema"] = 2.into();
    match session.preview_schema1("b43", &serde_json::to_vec(&value).expect("json"), &values()) {
        Err(Error::Unsupported { reason, .. }) => assert!(reason.contains("schema 2"), "{reason}"),
        other => panic!("expected schema 2 to be refused, got {other:?}"),
    }

    // A partial answer leaves the rest asked, and acceptance still waits.
    let partial = BTreeMap::from([("J1".to_owned(), "2-pin header".to_owned())]);
    let conversion = session
        .preview_schema1("b43", B43, &partial)
        .expect("it previews");
    assert_eq!(conversion.questions.len(), 5);
    assert!(conversion.questions.iter().all(|q| q.reference != "J1"));
    assert!(session.accept_schema1(&conversion).is_err());

    // Files changed after the preview never reach the project: acceptance writes them afresh.
    let mut tampered = session
        .preview_schema1("b43", B43, &values())
        .expect("it previews");
    let honest = tampered.files["electronics/b43.kicad_sch"].clone();
    tampered
        .files
        .insert("electronics/b43.kicad_sch".to_owned(), b"(kicad_sch)".to_vec());
    let mut adopting = bench_only();
    let preview = adopting
        .accept_schema1(&tampered)
        .expect("the answered conversion is accepted");
    adopting.apply(preview).expect("it is adopted");
    assert_eq!(
        adopting.bytes_of("electronics/b43.kicad_sch"),
        Some(honest.as_slice())
    );
}
