//! Codec tests against the reference `.ailuros` package. Every expectation is
//! taken from the Records: the three nets and seven terminals of 10, the
//! `J1_Test` and `R_Test` pads of 09, the board islands of 11, the blank project
//! of 01 and the lossless editing policy of Package.
use lince_ecad::kicad::board::{BoardFile, DiscrepancyKind, PadRef};
use lince_ecad::kicad::edit::{self, Change, Edit, Support, Target};
use lince_ecad::kicad::footprint::{DrillHole, FootprintFile, PadKind, PadShape};
use lince_ecad::kicad::library_table::{LibraryEntry, LibraryTable, TableKind};
use lince_ecad::kicad::project::{CompanionRole, ProjectFile};
use lince_ecad::kicad::rules::RulesFile;
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::sheet::{self, LabelKind, PinId, SheetFile, SheetGraph};
use lince_ecad::kicad::symbol::{ElectricalType, PinDraft, SymbolDraft, SymbolLibrary};
use lince_ecad::kicad::{Identities, Side, mm_to_nm, nm_to_mm};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::PathBuf;

/// Every `electronics/` member of the reference package.
const MEMBERS: [&str; 7] = [
    "electronics/divider.kicad_pro",
    "electronics/divider.kicad_sch",
    "electronics/divider.kicad_pcb",
    "electronics/Ailuros.kicad_sym",
    "electronics/Ailuros.pretty/J1_Test.kicad_mod",
    "electronics/Ailuros.pretty/R_Test.kicad_mod",
    "electronics/sym-lib-table",
];

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros")
}

/// Read one member straight out of the reference zip.
fn member(name: &str) -> Vec<u8> {
    let path = package();
    let file =
        std::fs::File::open(&path).unwrap_or_else(|why| panic!("open {}: {why}", path.display()));
    let mut archive = zip::ZipArchive::new(file)
        .unwrap_or_else(|why| panic!("read {} as a zip: {why}", path.display()));
    let mut entry = archive
        .by_name(name)
        .unwrap_or_else(|why| panic!("member {name}: {why}"));
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .unwrap_or_else(|why| panic!("read member {name}: {why}"));
    bytes
}

fn mm(text: &str) -> i64 {
    mm_to_nm(text, "test").unwrap_or_else(|why| panic!("{why}"))
}

fn sheet_file() -> SheetFile {
    SheetFile::parse(
        "divider.kicad_sch",
        &member("electronics/divider.kicad_sch"),
    )
    .unwrap_or_else(|why| panic!("{why}"))
}

fn board_file() -> BoardFile {
    BoardFile::parse(
        "divider.kicad_pcb",
        &member("electronics/divider.kicad_pcb"),
    )
    .unwrap_or_else(|why| panic!("{why}"))
}

/// Net name to the `Reference.Pin` names of its terminals.
fn named_groups(sheet: &SheetFile, graph: &SheetGraph) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for (index, pins) in graph.groups.iter().enumerate() {
        let name = graph
            .names
            .get(&index)
            .cloned()
            .unwrap_or_else(|| format!("unnamed-{index}"));
        out.insert(
            name,
            pins.iter()
                .map(|pin| sheet.display(pin))
                .collect::<BTreeSet<_>>(),
        );
    }
    out
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|i| i.to_string()).collect()
}

// ---------------------------------------------------------------- round trips

#[test]
fn every_electronics_member_round_trips_byte_for_byte() {
    for name in MEMBERS {
        let original = member(name);
        let written: Vec<u8> = if name.ends_with(".kicad_pro") {
            ProjectFile::parse(name, &original)
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .write()
        } else if name.ends_with(".kicad_sch") {
            SheetFile::parse(name, &original)
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .bytes()
                .to_vec()
        } else if name.ends_with(".kicad_pcb") {
            BoardFile::parse(name, &original)
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .bytes()
                .to_vec()
        } else if name.ends_with(".kicad_sym") {
            SymbolLibrary::parse(name, &original)
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .bytes()
                .to_vec()
        } else if name.ends_with(".kicad_mod") {
            FootprintFile::parse(name, &original)
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .bytes()
                .to_vec()
        } else {
            LibraryTable::parse(name, &original)
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .bytes()
                .to_vec()
        };
        assert!(
            edit::no_op_identical(&original, &written),
            "{name}: a no-op save changed the bytes"
        );
    }
    // The footprint library table is read through the same reader.
    let table = member("electronics/fp-lib-table");
    let parsed = LibraryTable::parse("fp-lib-table", &table).unwrap_or_else(|why| panic!("{why}"));
    assert!(edit::no_op_identical(&table, parsed.bytes()));
}

#[test]
fn library_tables_register_ailuros_against_the_project_directory() {
    let symbols = LibraryTable::parse("sym-lib-table", &member("electronics/sym-lib-table"))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(symbols.kind(), TableKind::Symbol);
    assert_eq!(symbols.version(), 7);
    let entry = symbols.entry("Ailuros").expect("Ailuros nickname");
    assert_eq!(entry.kind, "KiCad");
    assert_eq!(entry.uri, "${KIPRJMOD}/Ailuros.kicad_sym");
    let resolved = symbols
        .resolve(entry, std::path::Path::new("/projects/divider/electronics"))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        resolved,
        std::path::PathBuf::from("/projects/divider/electronics/Ailuros.kicad_sym")
    );

    let footprints = LibraryTable::parse("fp-lib-table", &member("electronics/fp-lib-table"))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(footprints.kind(), TableKind::Footprint);
    assert_eq!(
        footprints.entry("Ailuros").map(|e| e.uri.as_str()),
        Some("${KIPRJMOD}/Ailuros.pretty")
    );

    // An escaping or absolute URI is refused rather than followed.
    for uri in [
        "${KIPRJMOD}/../secrets",
        "/etc/kicad/libs",
        "https://x/y.pretty",
    ] {
        let hostile = LibraryEntry {
            name: "Hostile".into(),
            kind: "KiCad".into(),
            uri: uri.into(),
            options: String::new(),
            descr: String::new(),
            node: None,
        };
        assert!(
            symbols
                .resolve(&hostile, std::path::Path::new("/projects/divider"))
                .is_err(),
            "{uri} should be refused"
        );
    }

    // Registering the nickname a second time is idempotent, not a redirect.
    let mut blank = LibraryTable::blank(TableKind::Symbol);
    assert_eq!(blank.entries().len(), 1);
    blank
        .register_ailuros()
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(blank.entries().len(), 1);
}

// ------------------------------------------------------------- the three nets

#[test]
fn the_reference_sheet_has_three_nets_and_seven_terminals() {
    let sheet = sheet_file();
    let graph = sheet.graph().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        graph.groups.len(),
        3,
        "expected exactly three connected groups"
    );
    assert_eq!(graph.terminals(), 7, "expected exactly seven terminals");
    assert!(graph.dangling.is_empty(), "no terminal should dangle");
    assert!(graph.open.is_empty(), "no terminal is marked unconnected");

    let groups = named_groups(&sheet, &graph);
    assert_eq!(groups["VIN"], set(&["J1.1", "R1.1"]));
    assert_eq!(groups["SENSE"], set(&["J1.2", "R1.2", "R2.1"]));
    assert_eq!(groups["RET"], set(&["J1.3", "R2.2"]));

    // The partition is keyed by symbol UUID and pin number, never by label text.
    let j1 = sheet.symbol_by_reference("J1").expect("J1 is placed");
    let sense = PinId::root(&j1.uuid, "2");
    assert_eq!(graph.name_of(&sense), Some("SENSE"));
}

#[test]
fn pin_anchors_come_from_the_placement_transform() {
    let sheet = sheet_file();
    let j1 = sheet.symbol_by_reference("J1").expect("J1");
    let anchors: BTreeMap<String, [i64; 2]> = sheet
        .pin_anchors(j1)
        .unwrap_or_else(|why| panic!("{why}"))
        .into_iter()
        .map(|(number, at, _)| (number, at))
        .collect();
    // J1 sits at (30.48, 50.8) and its pins are at local y +5.08, 0 and -5.08;
    // the library frame has Y upwards, so the sheet anchors march downwards.
    assert_eq!(anchors["1"], [mm("38.1"), mm("45.72")]);
    assert_eq!(anchors["2"], [mm("38.1"), mm("50.8")]);
    assert_eq!(anchors["3"], [mm("38.1"), mm("55.88")]);

    let r1 = sheet.symbol_by_reference("R1").expect("R1");
    let r1_anchors: BTreeMap<String, [i64; 2]> = sheet
        .pin_anchors(r1)
        .unwrap_or_else(|why| panic!("{why}"))
        .into_iter()
        .map(|(number, at, _)| (number, at))
        .collect();
    assert_eq!(r1_anchors["1"], [mm("101.6"), mm("40.64")]);
    assert_eq!(r1_anchors["2"], [mm("101.6"), mm("48.26")]);
}

#[test]
fn the_schematics_excerpt_parses_with_its_exact_uuids() {
    let sheet = sheet_file();
    let wire = sheet
        .wires()
        .iter()
        .find(|w| w.uuid == "69c3be68-1077-4bed-8a38-71f5def26b81")
        .expect("the SENSE wire from 10-schematics keeps its UUID");
    assert_eq!(wire.a, [mm("38.1"), mm("50.8")]);
    assert_eq!(wire.b, [mm("50.8"), mm("50.8")]);

    let label = sheet
        .labels()
        .iter()
        .find(|l| l.uuid == "193f74ea-7de0-4332-938f-bfbb00e8a8ab")
        .expect("the SENSE label from 10-schematics keeps its UUID");
    assert_eq!(label.text, "SENSE");
    assert_eq!(label.at, [mm("50.8"), mm("50.8")]);

    // The wire ends exactly at the label anchor, which is what joins them.
    assert_eq!(wire.b, label.at, "the wire endpoint meets the label anchor");

    // J1.2 is at the wire's other end.
    let j1 = sheet.symbol_by_reference("J1").expect("J1");
    let anchor = sheet
        .pin_anchors(j1)
        .unwrap_or_else(|why| panic!("{why}"))
        .into_iter()
        .find(|(number, _, _)| number == "2")
        .map(|(_, at, _)| at)
        .expect("J1 pin 2");
    assert_eq!(anchor, wire.a);
}

#[test]
fn detaching_the_wire_at_j1_2_changes_the_partition_and_restoring_recovers_it() {
    let mut sheet = sheet_file();
    let before = named_groups(&sheet, &sheet.graph().unwrap_or_else(|why| panic!("{why}")));

    sheet
        .remove_wire("69c3be68-1077-4bed-8a38-71f5def26b81")
        .unwrap_or_else(|why| panic!("{why}"));
    let detached = sheet.graph().unwrap_or_else(|why| panic!("{why}"));
    let after = named_groups(&sheet, &detached);
    assert_ne!(before, after, "the partition must change");
    assert_eq!(detached.terminals(), 6, "J1.2 left the partition");
    assert_eq!(after["SENSE"], set(&["R1.2", "R2.1"]));
    assert_eq!(
        detached
            .dangling
            .iter()
            .map(|pin| sheet.display(pin))
            .collect::<Vec<_>>(),
        vec!["J1.2".to_string()],
        "J1.2 is reported dangling, not silently connected"
    );

    sheet
        .add_wire(
            [mm("38.1"), mm("50.8")],
            [mm("50.8"), mm("50.8")],
            "69c3be68-1077-4bed-8a38-71f5def26b81",
        )
        .unwrap_or_else(|why| panic!("{why}"));
    let restored = named_groups(&sheet, &sheet.graph().unwrap_or_else(|why| panic!("{why}")));
    assert_eq!(
        restored, before,
        "restoring the wire recovers the three groups"
    );
}

const CROSSING: &str = r#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "44444444-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols
    (symbol "Ailuros:R_Test" (pin_names (hide yes)) (in_bom yes) (on_board yes)
      (symbol "R_Test_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
  (symbol (lib_id "Ailuros:R_Test") (at 10 13.81 0) (unit 1)
    (uuid "44444444-0000-4000-8000-00000000000a")
    (property "Reference" "R9" (at 10 13.81 0))
    (instances (project "crossing" (path "/44444444-0000-4000-8000-000000000001" (reference "R9") (unit 1)))))
  (symbol (lib_id "Ailuros:R_Test") (at 30 33.81 0) (unit 1)
    (uuid "44444444-0000-4000-8000-00000000000b")
    (property "Reference" "R8" (at 30 33.81 0))
    (instances (project "crossing" (path "/44444444-0000-4000-8000-000000000001" (reference "R8") (unit 1)))))
  (symbol (lib_id "Ailuros:R_Test") (at 40 16.19 0) (unit 1)
    (uuid "44444444-0000-4000-8000-00000000000c")
    (property "Reference" "R7" (at 40 16.19 0))
    (instances (project "crossing" (path "/44444444-0000-4000-8000-000000000001" (reference "R7") (unit 1)))))
  (wire (pts (xy 0 10) (xy 20 10)) (uuid "44444444-0000-4000-8000-00000000001a"))
  (wire (pts (xy 10 0) (xy 10 10)) (uuid "44444444-0000-4000-8000-00000000001b"))
  (wire (pts (xy 30 30) (xy 50 30)) (uuid "44444444-0000-4000-8000-00000000001c"))
  (wire (pts (xy 40 20) (xy 40 40)) (uuid "44444444-0000-4000-8000-00000000001d"))
  (sheet_instances (path "/" (page "1"))))
"#;

#[test]
fn a_crossing_without_a_junction_does_not_connect_but_a_junction_does() {
    // R8.1 sits at (30, 30) on a horizontal wire; R7.2 sits at (40, 20) on a
    // vertical wire. The two wires cross at (40, 30) with nothing marking the
    // crossing, so they are separate nets. R9.1 sits at (10, 10), where one
    // wire's endpoint lands on another wire's span, which does connect.
    let apart = SheetFile::parse("crossing.kicad_sch", CROSSING.as_bytes())
        .unwrap_or_else(|why| panic!("{why}"));
    let graph = apart.graph().unwrap_or_else(|why| panic!("{why}"));
    let named = |graph: &SheetGraph, sheet: &SheetFile| -> Vec<BTreeSet<String>> {
        graph
            .groups
            .iter()
            .map(|pins| pins.iter().map(|p| sheet.display(p)).collect())
            .collect()
    };
    assert_eq!(
        graph.terminals(),
        3,
        "one terminal of each resistor is on a wire"
    );
    assert_eq!(
        named(&graph, &apart),
        vec![set(&["R9.1"]), set(&["R8.1"]), set(&["R7.2"])],
        "a bare crossing joins nothing"
    );
    assert_eq!(
        graph
            .dangling
            .iter()
            .map(|p| apart.display(p))
            .collect::<BTreeSet<_>>(),
        set(&["R7.1", "R8.2", "R9.2"])
    );

    // Dropping a junction on the crossing joins exactly those two nets.
    let joined_text = CROSSING.replace(
        "  (sheet_instances",
        "  (junction (at 40 30) (diameter 0) (color 0 0 0 0) (uuid \"44444444-0000-4000-8000-00000000002a\"))\n  (sheet_instances",
    );
    let joined = SheetFile::parse("crossing.kicad_sch", joined_text.as_bytes())
        .unwrap_or_else(|why| panic!("{why}"));
    let after = joined.graph().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(after.terminals(), 3, "the same three terminals");
    assert_eq!(
        named(&after, &joined),
        vec![set(&["R9.1"]), set(&["R8.1", "R7.2"])],
        "the junction merges the two crossing nets into one"
    );

    // The reference sheet relies on exactly one junction, at R1.2 / R2.1.
    let sheet = sheet_file();
    assert_eq!(sheet.junctions().len(), 1);
    assert_eq!(sheet.junctions()[0].at, [mm("101.6"), mm("50.8")]);
}

// ------------------------------------------------------------------- the pads

#[test]
fn j1_test_pads_match_the_record() {
    let file = FootprintFile::parse(
        "J1_Test.kicad_mod",
        &member("electronics/Ailuros.pretty/J1_Test.kicad_mod"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let footprint = file.footprint();
    assert_eq!(footprint.name, "J1_Test");
    assert_eq!(footprint.layer, "F.Cu");
    assert_eq!(footprint.attr, vec!["through_hole".to_string()]);
    assert_eq!(footprint.property("Value"), Some("J1_Test"));
    assert_eq!(
        footprint
            .pads
            .iter()
            .map(|p| p.number.as_str())
            .collect::<Vec<_>>(),
        vec!["1", "2", "3"]
    );

    let expected = [
        ("1", PadShape::Rect, "0", "0"),
        ("2", PadShape::Circle, "0", "2.54"),
        ("3", PadShape::Circle, "0", "5.08"),
    ];
    for (number, shape, x, y) in expected {
        let pad = footprint
            .pad(number)
            .unwrap_or_else(|| panic!("pad {number}"));
        assert_eq!(pad.kind, PadKind::ThruHole, "pad {number} kind");
        assert_eq!(pad.shape, shape, "pad {number} shape");
        assert_eq!(pad.at, [mm(x), mm(y)], "pad {number} centre");
        assert_eq!(pad.size, [mm("1.8"), mm("1.8")], "pad {number} size");
        assert_eq!(pad.rotation_mdeg, 0);
        assert_eq!(
            pad.drill.map(|d| d.hole),
            Some(DrillHole::Circle(mm("1"))),
            "pad {number} drill"
        );
        assert_eq!(pad.drill.map(|d| d.offset), Some([0, 0]));
        assert_eq!(
            pad.layers,
            vec!["*.Cu".to_string(), "*.Mask".to_string()],
            "pad {number} layers"
        );
        assert!(
            pad.spans_all_copper(),
            "pad {number} spans every copper layer"
        );
        assert_eq!(
            pad.copper_layers(&["F.Cu".into(), "B.Cu".into()]),
            vec!["F.Cu".to_string(), "B.Cu".to_string()]
        );
    }
    // A square first pad marks pin 1; the other two are round.
    assert_eq!(
        footprint.pad("1").map(|p| p.shape.clone()),
        Some(PadShape::Rect)
    );
}

#[test]
fn r_test_pads_are_two_square_surface_lands_on_a_2_54_mm_pitch() {
    let file = FootprintFile::parse(
        "R_Test.kicad_mod",
        &member("electronics/Ailuros.pretty/R_Test.kicad_mod"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let footprint = file.footprint();
    assert_eq!(footprint.attr, vec!["smd".to_string()]);
    assert_eq!(footprint.pads.len(), 2);
    let one = footprint.pad("1").expect("pad 1");
    let two = footprint.pad("2").expect("pad 2");
    for pad in [one, two] {
        assert_eq!(pad.kind, PadKind::Smd);
        assert_eq!(pad.shape, PadShape::Rect);
        assert_eq!(pad.size, [mm("1.2"), mm("1.2")], "a 1.2 mm square land");
        assert!(pad.drill.is_none(), "a surface land has no hole");
        assert_eq!(
            pad.layers,
            vec![
                "F.Cu".to_string(),
                "F.Paste".to_string(),
                "F.Mask".to_string()
            ]
        );
        assert_eq!(
            pad.copper_layers(&["F.Cu".into(), "B.Cu".into()]),
            vec!["F.Cu".to_string()]
        );
    }
    // Anchored at pad 1, with pad 2 one 2.54 mm pitch away.
    assert_eq!(one.at, [0, 0]);
    assert_eq!(two.at, [mm("0"), -mm("2.54")]);
    assert_eq!((two.at[1] - one.at[1]).abs(), mm("2.54"));
}

#[test]
fn millimetre_text_round_trips_through_nanometres() {
    for text in ["0", "1", "1.8", "2.54", "0.254", "101.6", "-10.16", "0.05"] {
        assert_eq!(
            nm_to_mm(mm(text)),
            text,
            "{text} should survive the round trip"
        );
    }
    // Precision beyond a nanometre is refused rather than rounded.
    assert!(mm_to_nm("0.0000001", "test").is_err());
}

// ---------------------------------------------------------------- the symbols

#[test]
fn the_symbol_library_reads_pins_properties_and_graphics() {
    let library = SymbolLibrary::parse(
        "Ailuros.kicad_sym",
        &member("electronics/Ailuros.kicad_sym"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(library.version(), 20251024);
    assert_eq!(library.generator(), Some("lince"));
    assert_eq!(library.symbols().len(), 2);

    let j1 = library.symbol("J1_Test").expect("J1_Test");
    assert_eq!(j1.units, vec!["J1_Test_1_1".to_string()]);
    assert_eq!(
        j1.property("Reference").map(|p| p.value.as_str()),
        Some("J")
    );
    assert_eq!(j1.pins.len(), 3);
    let pin2 = j1.pin("2").expect("pin 2");
    assert_eq!(pin2.electrical, ElectricalType::Passive);
    assert_eq!(pin2.at, [mm("7.62"), 0]);
    assert_eq!(pin2.orientation_mdeg, 180_000);
    assert_eq!(pin2.length, mm("5.08"));
    assert_eq!(j1.graphics.len(), 1, "one body rectangle");

    let r = library.symbol("R_Test").expect("R_Test");
    assert_eq!(r.property("Value").map(|p| p.value.as_str()), Some("1k"));
    assert_eq!(
        library
            .resolved_pins("R_Test")
            .unwrap_or_else(|why| panic!("{why}"))
            .len(),
        2
    );
}

#[test]
fn a_fresh_symbol_gets_a_fresh_uuid_and_an_existing_one_keeps_its_own() {
    let mut ids = Identities::seeded("kicad-symbol-test");
    let mut library =
        SymbolLibrary::blank("Ailuros.kicad_sym").unwrap_or_else(|why| panic!("{why}"));
    assert!(library.symbols().is_empty());

    let draft = |name: &str| SymbolDraft {
        name: name.to_string(),
        reference: "U".into(),
        value: name.to_string(),
        body: Some(([-mm("2.54"), mm("2.54")], [mm("2.54"), -mm("2.54")])),
        hide_pin_names: true,
        hide_pin_numbers: false,
        pins: vec![PinDraft {
            number: "1".into(),
            name: "~".into(),
            electrical: ElectricalType::Passive,
            at: [mm("5.08"), 0],
            orientation_mdeg: 180_000,
            length: mm("2.54"),
            unit: 1,
            alternates: Vec::new(),
            hidden: false,
        }],
        properties: Vec::new(),
    };

    let first = library
        .add_symbol(&draft("Sensor_A"), &mut ids)
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        library.symbol("Sensor_A").and_then(|s| s.uuid.clone()),
        Some(first.clone()),
        "a newly authored symbol carries the identity it was given"
    );

    // Save, reopen and author a second symbol: the first keeps its identity and
    // the second gets a different one.
    let saved = library.bytes().to_vec();
    let mut reopened =
        SymbolLibrary::parse("Ailuros.kicad_sym", &saved).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        reopened.symbol("Sensor_A").and_then(|s| s.uuid.clone()),
        Some(first.clone()),
        "an existing symbol keeps its UUID across a save and reopen"
    );
    let second = reopened
        .add_symbol(&draft("Sensor_B"), &mut ids)
        .unwrap_or_else(|why| panic!("{why}"));
    assert_ne!(
        first, second,
        "a second authored symbol gets a fresh identity"
    );
    assert_eq!(
        reopened.symbol("Sensor_A").and_then(|s| s.uuid.clone()),
        Some(first),
        "authoring a neighbour does not disturb the existing identity"
    );
    assert_eq!(
        reopened.symbol("Sensor_B").and_then(|s| s.uuid.clone()),
        Some(second)
    );
    assert_eq!(reopened.symbols().len(), 2);

    // Authoring over an existing name is refused, so an identity is never replaced.
    assert!(reopened.add_symbol(&draft("Sensor_A"), &mut ids).is_err());
}

// -------------------------------------------------------------- blank project

#[test]
fn blank_produces_one_root_sheet_no_board_and_a_project_that_reparses() {
    let (project, root) = sheet::blank("head");
    assert_eq!(project.meta_filename(), Some("head.kicad_pro"));
    let sheets = project.sheets().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(sheets.len(), 1, "one root sheet");
    assert_eq!(sheets[0].name, "Root");
    assert_eq!(
        sheets[0].uuid,
        root.uuid(),
        "the project names the sheet it has"
    );
    assert!(root.symbols().is_empty(), "a blank sheet has no components");
    assert!(root.wires().is_empty());
    assert_eq!(root.sheets().len(), 0, "no sub-sheets");
    assert_eq!(root.sheet_instances().len(), 1);
    assert_eq!(root.paper(), Some("A4"));

    // The authored project re-parses, and the authored sheet re-parses with the
    // same identity.
    let reopened = ProjectFile::parse("head.kicad_pro", &project.write())
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        reopened.sheets().unwrap_or_else(|why| panic!("{why}")),
        sheets
    );
    let resheet =
        SheetFile::parse("head.kicad_sch", root.bytes()).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(resheet.uuid(), root.uuid());
    assert_eq!(
        resheet.graph().unwrap_or_else(|why| panic!("{why}")),
        SheetGraph::default(),
        "an empty sheet has an empty partition"
    );

    // Two blank projects never share identities.
    let (_, other) = sheet::blank("head");
    assert_ne!(root.uuid(), other.uuid());

    // The full file set is the project, the root sheet, the project symbol
    // library and both library tables. No board and no custom rules file.
    let mut ids = Identities::seeded("blank-files");
    let files = sheet::blank_files("head", &mut ids).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        files.keys().cloned().collect::<Vec<_>>(),
        vec![
            "Ailuros.kicad_sym".to_string(),
            "fp-lib-table".to_string(),
            "head.kicad_pro".to_string(),
            "head.kicad_sch".to_string(),
            "sym-lib-table".to_string(),
        ]
    );
    assert!(
        !files
            .keys()
            .any(|k| k.ends_with(".kicad_pcb") || k.ends_with(".kicad_dru")),
        "a blank project creates no board and no custom rules file"
    );
    for (name, bytes) in &files {
        if name.ends_with(".kicad_pro") {
            ProjectFile::parse(name, bytes).unwrap_or_else(|why| panic!("{name}: {why}"));
        } else {
            Source::parse(name, bytes).unwrap_or_else(|why| panic!("{name}: {why}"));
        }
    }
}

#[test]
fn the_project_lists_its_companions_and_excludes_local_state() {
    let project = ProjectFile::parse(
        "divider.kicad_pro",
        &member("electronics/divider.kicad_pro"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(project.meta_version(), Some(1));
    let refs = project.libraries();
    assert_eq!(refs.symbol_table, "sym-lib-table");
    assert_eq!(refs.footprint_table, "fp-lib-table");

    let present: BTreeSet<String> = [
        "divider.kicad_pro",
        "divider.kicad_sch",
        "divider.kicad_pcb",
        "divider.kicad_prl",
        "sym-lib-table",
        "fp-lib-table",
        "Ailuros.kicad_sym",
        "Ailuros.pretty/J1_Test.kicad_mod",
        "fp-info-cache",
        "divider.kicad_sch-bak",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let companions = project.companions("divider", &["divider.kicad_sch".into()], &present);
    let role = |path: &str| {
        companions
            .iter()
            .find(|c| c.path == path)
            .unwrap_or_else(|| panic!("{path} should be listed"))
    };
    assert_eq!(role("divider.kicad_pro").role, CompanionRole::Project);
    assert_eq!(role("divider.kicad_sch").role, CompanionRole::Sheet);
    assert_eq!(role("divider.kicad_pcb").role, CompanionRole::Board);
    assert!(role("divider.kicad_pcb").included, "the board exists here");
    assert_eq!(role("divider.kicad_dru").role, CompanionRole::CustomRules);
    assert!(
        !role("divider.kicad_dru").included,
        "no custom rules file exists, so none is captured"
    );
    assert!(!role("divider.kicad_dru").required);
    assert_eq!(role("sym-lib-table").role, CompanionRole::LibraryTable);
    assert_eq!(role("Ailuros.kicad_sym").role, CompanionRole::SymbolLibrary);
    assert_eq!(
        role("Ailuros.pretty/J1_Test.kicad_mod").role,
        CompanionRole::FootprintLibrary
    );
    for excluded in [
        "divider.kicad_prl",
        "fp-info-cache",
        "divider.kicad_sch-bak",
    ] {
        assert_eq!(
            role(excluded).role,
            CompanionRole::Excluded,
            "{excluded} is local state"
        );
        assert!(
            !role(excluded).included,
            "{excluded} must stay out of a revision"
        );
    }
}

// ----------------------------------------------------------------- the board

#[test]
fn the_reference_board_has_three_copper_islands_that_agree_with_the_sheet() {
    let board = board_file();
    assert_eq!(
        board.copper_layers(),
        vec!["F.Cu".to_string(), "B.Cu".to_string()]
    );
    assert_eq!(board.layers().len(), 11);
    assert_eq!(board.edge_cuts().len(), 1, "one board outline");
    assert_eq!(board.vias().len(), 1);
    assert_eq!(board.segments().len(), 5);
    assert_eq!(board.placements().len(), 3);

    let islands = board.islands().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(islands.len(), 3, "VIN, SENSE and RET are three islands");
    let by_nets: BTreeMap<String, usize> = islands
        .iter()
        .map(|i| {
            (
                i.nets.iter().cloned().collect::<Vec<_>>().join("+"),
                i.pads.len(),
            )
        })
        .collect();
    assert_eq!(by_nets["VIN"], 2);
    assert_eq!(by_nets["SENSE"], 3);
    assert_eq!(by_nets["RET"], 2);

    let sheet = sheet_file();
    let graph = sheet.graph().unwrap_or_else(|why| panic!("{why}"));
    assert!(
        board.compare(&graph).is_empty(),
        "the routed reference board matches the sheet exactly"
    );
}

#[test]
fn cross_probing_goes_from_a_pad_to_its_sheet_pin_and_back() {
    let board = board_file();
    let sheet = sheet_file();
    let j1_board = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some("J1"))
        .expect("J1 is placed on the board");
    let pad = PadRef {
        footprint: j1_board.uuid.clone(),
        pad: "2".into(),
    };
    let pin = board
        .cross_probe(pad.clone())
        .expect("J1.2 has a sheet pin");
    assert_eq!(sheet.display(&pin), "J1.2");
    assert_eq!(
        sheet
            .graph()
            .unwrap_or_else(|why| panic!("{why}"))
            .name_of(&pin),
        Some("SENSE")
    );
    assert_eq!(board.cross_probe_pin(&pin), Some(pad.clone()));
    assert_eq!(board.pad_position(&pad), Some([mm("10"), mm("7.54")]));
    assert_eq!(board.pad_side(&pad), Some(Side::Front));
}

#[test]
fn a_bottom_side_placement_round_trips_and_reports_the_correct_side() {
    let board = board_file();
    let r1 = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some("R1"))
        .expect("R1 is placed");
    assert_eq!(r1.layer, "B.Cu");
    assert_eq!(r1.side, Side::Back);
    assert!(r1.mirror, "a back-side placement is mirrored");
    assert_eq!(r1.at, [mm("21"), mm("5")]);
    assert_eq!(r1.rotation_mdeg, 0);

    // KiCad stores the flip in the pad coordinates, so pad 2 is at +2.54 here
    // while the library footprint keeps it at -2.54.
    let library = FootprintFile::parse(
        "R_Test.kicad_mod",
        &member("electronics/Ailuros.pretty/R_Test.kicad_mod"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        library.footprint().pad("2").map(|p| p.at),
        Some([0, -mm("2.54")])
    );
    assert_eq!(r1.footprint.pad("2").map(|p| p.at), Some([0, mm("2.54")]));
    assert_eq!(
        r1.footprint.pad("2").map(|p| p.layers.clone()),
        Some(vec![
            "B.Cu".to_string(),
            "B.Paste".to_string(),
            "B.Mask".to_string()
        ])
    );
    let two = PadRef {
        footprint: r1.uuid.clone(),
        pad: "2".into(),
    };
    assert_eq!(board.pad_position(&two), Some([mm("21"), mm("7.54")]));
    assert_eq!(board.pad_side(&two), Some(Side::Back));

    // The bytes survive untouched, and moving it on the same side is allowed
    // while flipping it is written as the mirror KiCad already stores.
    let original = member("electronics/divider.kicad_pcb");
    assert!(edit::no_op_identical(&original, board.bytes()));
    let mut files = BTreeMap::from([(
        "divider.kicad_pcb".to_string(),
        Source::parse("divider.kicad_pcb", &original).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let moved = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_pcb".into(),
            target: Target::Placement {
                uuid: r1.uuid.clone(),
            },
            change: Change::MoveFootprint {
                to: [mm("22"), mm("6")],
                rotation_mdeg: 90_000,
                side: Side::Back,
            },
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let rewritten = BoardFile::parse("divider.kicad_pcb", &moved.bytes["divider.kicad_pcb"])
        .unwrap_or_else(|why| panic!("{why}"));
    let after = rewritten.placement(&r1.uuid).expect("R1 after the move");
    assert_eq!(after.at, [mm("22"), mm("6")]);
    assert_eq!(after.rotation_mdeg, 90_000);
    assert_eq!(after.side, Side::Back, "the side is unchanged by a move");

    let mut flip_files = BTreeMap::from([(
        "divider.kicad_pcb".to_string(),
        Source::parse("divider.kicad_pcb", &original).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let flipped = edit::apply(
        &mut flip_files,
        &[Edit {
            file: "divider.kicad_pcb".into(),
            target: Target::Placement {
                uuid: r1.uuid.clone(),
            },
            change: Change::MoveFootprint {
                to: [mm("22"), mm("6")],
                rotation_mdeg: 0,
                side: Side::Front,
            },
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    // Flipping is a transform of the stored bytes, not a guess: KiCad keeps a back-side
    // placement already mirrored, so the codec writes the mirror back.
    let front = BoardFile::parse("divider.kicad_pcb", &flipped.bytes["divider.kicad_pcb"])
        .unwrap_or_else(|why| panic!("{why}"));
    let moved = front.placement(&r1.uuid).expect("R1 after the flip");
    assert_eq!(moved.side, Side::Front, "the placement changed face");
    assert_eq!(moved.at, [mm("22"), mm("6")]);
    let pad = moved.footprint.pad("2").expect("pad 2 after the flip");
    assert_eq!(pad.at, [0, -mm("2.54")], "its local y is mirrored");
    assert_eq!(pad.layers, ["F.Cu", "F.Paste", "F.Mask"], "on the front copper");
}

#[test]
fn deleting_the_sense_via_isolates_a_contact() {
    let mut board = board_file();
    let sheet = sheet_file();
    let graph = sheet.graph().unwrap_or_else(|why| panic!("{why}"));
    board
        .remove_via("81140804-fca9-47b0-9d1b-18d864c4baf9")
        .unwrap_or_else(|why| panic!("{why}"));
    assert!(board.vias().is_empty());

    let islands = board.islands().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        islands.len(),
        4,
        "SENSE split in two, so there are four islands"
    );
    let sense_islands: Vec<&_> = islands
        .iter()
        .filter(|i| i.nets.contains("SENSE"))
        .collect();
    assert_eq!(
        sense_islands.len(),
        2,
        "SENSE is no longer one piece of copper"
    );
    let sizes: BTreeSet<usize> = sense_islands.iter().map(|i| i.pads.len()).collect();
    assert_eq!(sizes, BTreeSet::from([1, 2]), "J1.2 is on its own");

    let findings = board.compare(&graph);
    let opens: Vec<&_> = findings
        .iter()
        .filter(|d| d.kind == DiscrepancyKind::Open)
        .collect();
    assert_eq!(opens.len(), 1, "one open connection");
    assert_eq!(opens[0].nets, vec!["SENSE".to_string()]);
    assert_eq!(
        opens[0].pads.len(),
        3,
        "all three SENSE pads are implicated"
    );
    assert!(
        findings.iter().all(|d| d.kind != DiscrepancyKind::Short),
        "removing copper cannot create a short"
    );
}

#[test]
fn bridging_sense_to_ret_reports_a_short_across_differently_named_nets() {
    let mut board = board_file();
    let sheet = sheet_file();
    let graph = sheet.graph().unwrap_or_else(|why| panic!("{why}"));
    // A stray track from the SENSE land of R1 down onto the RET track.
    board
        .add_segment(
            [mm("21"), mm("7.54")],
            [mm("21"), mm("10.08")],
            mm("0.25"),
            "B.Cu",
            Some("SENSE"),
            "0bada550-0000-4000-8000-00000000c0de",
        )
        .unwrap_or_else(|why| panic!("{why}"));

    let islands = board.islands().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(islands.len(), 2, "SENSE and RET became one piece of copper");
    let bridged = islands
        .iter()
        .find(|i| i.nets.contains("SENSE") && i.nets.contains("RET"))
        .expect("one island now carries two net names");
    assert_eq!(bridged.pads.len(), 5, "three SENSE pads and two RET pads");
    assert_eq!(
        bridged.layers,
        BTreeSet::from(["F.Cu".to_string(), "B.Cu".to_string()]),
        "the island reaches both layers through the via"
    );

    let findings = board.compare(&graph);
    let shorts: Vec<&_> = findings
        .iter()
        .filter(|d| d.kind == DiscrepancyKind::Short)
        .collect();
    assert_eq!(shorts.len(), 1);
    assert_eq!(shorts[0].nets, vec!["RET".to_string(), "SENSE".to_string()]);
    assert_eq!(shorts[0].pads.len(), 5);
    assert!(
        findings.iter().all(|d| d.kind != DiscrepancyKind::Open),
        "nothing became open"
    );
}

#[test]
fn copper_touches_only_where_it_shares_a_layer() {
    // The SENSE track crosses the board on F.Cu and continues on B.Cu only
    // because the via spans both. Without a shared layer there is no island.
    let board = board_file();
    let via = &board.vias()[0];
    assert_eq!(via.layers, vec!["F.Cu".to_string(), "B.Cu".to_string()]);
    let span = board
        .via_span(via, &board.copper_layers())
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        span,
        BTreeSet::from(["F.Cu".to_string(), "B.Cu".to_string()])
    );

    let front: Vec<&_> = board
        .segments()
        .iter()
        .filter(|s| s.layer == "F.Cu")
        .collect();
    assert_eq!(front.len(), 1);
    assert_eq!(front[0].start, [mm("10"), mm("7.54")]);
    assert_eq!(front[0].end, [mm("16"), mm("7.54")]);
}

// --------------------------------------------------------- sheet hierarchies

const POD_SHEET: &[u8] = br#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "11111111-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols
    (symbol "Ailuros:R_Test" (pin_names (hide yes)) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 5.08 1.27 0))
      (symbol "R_Test_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
  (symbol (lib_id "Ailuros:R_Test") (at 100 50 0) (unit 1)
    (uuid "11111111-0000-4000-8000-00000000000a")
    (property "Reference" "R1" (at 105 49 0))
    (property "Value" "1k" (at 105 52 0)))
  (wire (pts (xy 100 46.19) (xy 110 46.19)) (uuid "11111111-0000-4000-8000-000000000010"))
  (global_label "V5" (shape passive) (at 110 46.19 0) (uuid "11111111-0000-4000-8000-000000000011"))
  (wire (pts (xy 100 53.81) (xy 110 53.81)) (uuid "11111111-0000-4000-8000-000000000020"))
  (hierarchical_label "FB" (shape passive) (at 110 53.81 0) (uuid "11111111-0000-4000-8000-000000000021"))
  (sheet_instances (path "/" (page "1"))))
"#;

const TOP_SHEET: &[u8] = br#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "22222222-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols)
  (sheet (at 20 20) (size 20 20) (uuid "22222222-0000-4000-8000-0000000000a1")
    (property "Sheetname" "pod-left") (property "Sheetfile" "pod.kicad_sch")
    (pin "FB" passive (at 40 25 0) (uuid "22222222-0000-4000-8000-0000000000b1")))
  (sheet (at 20 60) (size 20 20) (uuid "22222222-0000-4000-8000-0000000000a2")
    (property "Sheetname" "pod-right") (property "Sheetfile" "pod.kicad_sch")
    (pin "FB" passive (at 40 65 0) (uuid "22222222-0000-4000-8000-0000000000b2")))
  (sheet_instances
    (path "/" (page "1"))
    (path "/22222222-0000-4000-8000-0000000000a1" (page "2"))
    (path "/22222222-0000-4000-8000-0000000000a2" (page "3"))))
"#;

#[test]
fn a_module_placed_twice_keeps_distinct_local_nets_and_one_shared_supply() {
    let top = SheetFile::parse("top.kicad_sch", TOP_SHEET).unwrap_or_else(|why| panic!("{why}"));
    let pod = SheetFile::parse("pod.kicad_sch", POD_SHEET).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(top.sheets().len(), 2, "the same module is placed twice");
    assert_eq!(top.sheets()[0].file, "pod.kicad_sch");
    assert_eq!(top.sheets()[1].file, "pod.kicad_sch");
    assert_eq!(top.sheet_instances().len(), 3);

    let files = BTreeMap::from([
        ("top.kicad_sch".to_string(), top),
        ("pod.kicad_sch".to_string(), pod),
    ]);
    let graph = sheet::flatten(&files, "top.kicad_sch").unwrap_or_else(|why| panic!("{why}"));

    let mut by_name: BTreeMap<String, Vec<&BTreeSet<PinId>>> = BTreeMap::new();
    for (index, pins) in graph.groups.iter().enumerate() {
        let name = graph
            .names
            .get(&index)
            .cloned()
            .unwrap_or_else(|| format!("unnamed-{index}"));
        by_name.entry(name).or_default().push(pins);
    }

    // One shared supply: both occurrences of pin 1 land in the same group.
    let supply = by_name.get("V5").expect("a V5 group");
    assert_eq!(
        supply.len(),
        1,
        "a global label gives exactly one shared supply"
    );
    assert_eq!(supply[0].len(), 2, "both occurrences share it");
    let supply_paths: BTreeSet<&str> = supply[0].iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        supply_paths.len(),
        2,
        "the two terminals come from two instances"
    );
    assert!(supply[0].iter().all(|p| p.number == "1"));

    // Two distinct feedback nets, despite identical local label text.
    let feedback = by_name.get("FB").expect("FB groups");
    assert_eq!(
        feedback.len(),
        2,
        "identical local labels in two instances must not join"
    );
    let mut instance_paths = Vec::new();
    for group in feedback {
        // One terminal is the parent's sheet port, the other the child's pin.
        assert_eq!(group.len(), 2, "the port binds to the child's label");
        let parent: Vec<&PinId> = group.iter().filter(|p| p.path == "/").collect();
        assert_eq!(parent.len(), 1, "exactly one parent sheet port");
        assert_eq!(parent[0].number, "FB");
        let child: Vec<&PinId> = group.iter().filter(|p| p.path != "/").collect();
        assert_eq!(child.len(), 1, "exactly one child terminal");
        assert_eq!(child[0].number, "2");
        instance_paths.push(child[0].path.clone());
    }
    assert_ne!(
        instance_paths[0], instance_paths[1],
        "the two feedback nets belong to different sheet instances"
    );
    let left: BTreeSet<&str> = feedback[0].iter().map(|p| p.symbol.as_str()).collect();
    let right: BTreeSet<&str> = feedback[1].iter().map(|p| p.symbol.as_str()).collect();
    assert_ne!(left, right, "the two feedback nets reach different objects");

    assert_eq!(graph.groups.len(), 3, "V5 plus two separate FB nets");
    assert_eq!(graph.terminals(), 6);
    assert!(graph.dangling.is_empty());
}

// ------------------------------------------------------------- editing policy

#[test]
fn file_support_presents_operations_per_file() {
    let sheet = Source::parse(
        "divider.kicad_sch",
        &member("electronics/divider.kicad_sch"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let support = edit::file_support(&sheet);
    assert_eq!(support.kind, "kicad_sch");
    assert!(support.operations.contains(&"add wire"));
    assert!(support.operations.contains(&"rename label"));
    assert!(!support.operations.contains(&"add via"));
    assert!(
        support.boundaries.is_empty(),
        "the reference sheet is fully understood"
    );

    let board = Source::parse(
        "divider.kicad_pcb",
        &member("electronics/divider.kicad_pcb"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let board_support = edit::file_support(&board);
    assert!(board_support.operations.contains(&"add via"));
    assert!(board_support.operations.contains(&"set pad net"));
    assert!(!board_support.operations.contains(&"add wire"));
    assert!(board_support.boundaries.is_empty());
}

const ODD_SHEET: &[u8] = br#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "33333333-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols)
  (wire (pts (xy 10 10) (xy 20 10))
    (uuid "33333333-0000-4000-8000-000000000010")
    (quantum_flux "entangled"))
  (wire (pts (xy 10 20) (xy 20 20)) (uuid "33333333-0000-4000-8000-000000000011"))
  (sheet_instances (path "/" (page "1"))))
"#;

#[test]
fn an_unsupported_construct_makes_the_affected_edit_read_only_and_preserves_the_file() {
    let source = Source::parse("odd.kicad_sch", ODD_SHEET).unwrap_or_else(|why| panic!("{why}"));
    let entangled = Target::Wire {
        uuid: "33333333-0000-4000-8000-000000000010".into(),
    };
    let ordinary = Target::Wire {
        uuid: "33333333-0000-4000-8000-000000000011".into(),
    };

    match edit::supported(&source, &entangled) {
        Support::ReadOnly { reason, at } => {
            assert!(
                reason.contains("quantum_flux"),
                "the reason must name the construct: {reason}"
            );
            assert!(
                reason.contains("odd.kicad_sch"),
                "the reason must name the file: {reason}"
            );
            let text = String::from_utf8_lossy(&ODD_SHEET[at.start..at.end]).into_owned();
            assert_eq!(
                text, "(quantum_flux \"entangled\")",
                "the span points at the construct itself"
            );
        }
        Support::Writable => panic!("an unknown construct must close the edit"),
    }
    assert_eq!(
        edit::supported(&source, &ordinary),
        Support::Writable,
        "the neighbouring wire is still editable"
    );

    // The staged edit is refused and the file is untouched.
    let mut files = BTreeMap::from([("odd.kicad_sch".to_string(), source)]);
    let refused = edit::apply(
        &mut files,
        &[Edit {
            file: "odd.kicad_sch".into(),
            target: entangled,
            change: Change::RemoveWire,
        }],
    );
    assert!(refused.is_err());
    assert_eq!(
        files["odd.kicad_sch"].bytes(),
        ODD_SHEET,
        "a refused edit preserves the bytes exactly"
    );

    // The file still reads, so the unknown construct costs inspection nothing.
    let parsed = SheetFile::parse("odd.kicad_sch", ODD_SHEET).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(parsed.wires().len(), 2);
    let boundaries = edit::file_support(&files["odd.kicad_sch"]).boundaries;
    assert!(
        boundaries.is_empty(),
        "the construct is nested inside a wire, not at the file root"
    );
}

#[test]
fn a_multi_file_edit_is_reopened_and_compared_before_it_commits() {
    let sheet_bytes = member("electronics/divider.kicad_sch");
    let board_bytes = member("electronics/divider.kicad_pcb");
    let mut files = BTreeMap::from([
        (
            "divider.kicad_sch".to_string(),
            Source::parse("divider.kicad_sch", &sheet_bytes).unwrap_or_else(|why| panic!("{why}")),
        ),
        (
            "divider.kicad_pcb".to_string(),
            Source::parse("divider.kicad_pcb", &board_bytes).unwrap_or_else(|why| panic!("{why}")),
        ),
    ]);
    let board = board_file();
    let r1_board = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some("R1"))
        .expect("R1");

    let staged = edit::apply(
        &mut files,
        &[
            Edit {
                file: "divider.kicad_sch".into(),
                target: Target::SymbolProperty {
                    uuid: "9a510d2b-744a-40a6-aaeb-000000000003".into(),
                    key: "Value".into(),
                },
                change: Change::SetProperty {
                    value: "4k7".into(),
                },
            },
            Edit {
                file: "divider.kicad_pcb".into(),
                target: Target::Pad {
                    footprint: r1_board.uuid.clone(),
                    pad: "1".into(),
                },
                change: Change::SetPadNet { net: "VIN".into() },
            },
        ],
    )
    .unwrap_or_else(|why| panic!("{why}"));

    assert_eq!(staged.bytes.len(), 2, "both files were staged");
    // Terminals, bindings, layers and rules were all read back from the reopened
    // bytes, which is the comparison the Record asks for.
    assert_eq!(staged.compared.terminals["VIN"], 2);
    assert_eq!(staged.compared.terminals["SENSE"], 3);
    assert_eq!(staged.compared.terminals["RET"], 2);
    assert_eq!(
        staged.compared.bindings[&r1_board.uuid],
        "9a510d2b-744a-40a6-aaeb-000000000003"
    );
    assert_eq!(
        staged.compared.layers["divider.kicad_pcb"],
        vec!["F.Cu".to_string(), "B.Cu".to_string()]
    );
    assert!(staged.compared.rules["divider.kicad_pcb"].is_empty());

    let reopened = SheetFile::parse("divider.kicad_sch", &staged.bytes["divider.kicad_sch"])
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        reopened.symbol_by_reference("R1").map(|s| s.value.clone()),
        Some("4k7".to_string())
    );
    assert_eq!(
        reopened
            .graph()
            .unwrap_or_else(|why| panic!("{why}"))
            .terminals(),
        7,
        "a value edit cannot change the terminals"
    );
    assert!(
        !edit::no_op_identical(&sheet_bytes, &staged.bytes["divider.kicad_sch"]),
        "a real edit does change the bytes"
    );

    // Naming a file that is not open refuses the whole set.
    let mut only_sheet = BTreeMap::from([(
        "divider.kicad_sch".to_string(),
        Source::parse("divider.kicad_sch", &sheet_bytes).unwrap_or_else(|why| panic!("{why}")),
    )]);
    assert!(
        edit::apply(
            &mut only_sheet,
            &[Edit {
                file: "divider.kicad_pcb".into(),
                target: Target::Root,
                change: Change::RemoveSegment,
            }],
        )
        .is_err()
    );
    assert_eq!(
        only_sheet["divider.kicad_sch"].bytes(),
        sheet_bytes.as_slice()
    );
}

#[test]
fn a_three_way_review_reconciles_separate_moves_and_rejects_a_second_one() {
    let original = member("electronics/divider.kicad_sch");
    let base = Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}"));
    let j1 = "9a510d2b-744a-40a6-aaeb-000000000002";
    let r1 = "9a510d2b-744a-40a6-aaeb-000000000003";

    let move_to = |uuid: &str, x: &str, y: &str| {
        let mut files = BTreeMap::from([(
            "divider.kicad_sch".to_string(),
            Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}")),
        )]);
        let staged = edit::apply(
            &mut files,
            &[Edit {
                file: "divider.kicad_sch".into(),
                target: Target::Symbol { uuid: uuid.into() },
                change: Change::MovePlacement {
                    to: [mm(x), mm(y)],
                    rotation_mdeg: 0,
                },
            }],
        )
        .unwrap_or_else(|why| panic!("{why}"));
        Source::parse("divider.kicad_sch", &staged.bytes["divider.kicad_sch"])
            .unwrap_or_else(|why| panic!("{why}"))
    };

    // Move J1 here while another tool moves R1 there.
    let local = move_to(j1, "35.56", "50.8");
    let incoming = move_to(r1, "106.68", "44.45");
    let review = edit::three_way(&base, &local, &incoming);
    assert!(
        review.clean(),
        "separate moves reconcile: {:?}",
        review.conflicts
    );
    let reconciled: BTreeMap<(&str, &str), &str> = review
        .reconciled
        .iter()
        .map(|c| ((c.object.as_str(), c.field.as_str()), c.to.as_str()))
        .collect();
    assert_eq!(reconciled[&(j1, "at")], "(at 35.56 50.8 0)");
    assert_eq!(reconciled[&(r1, "at")], "(at 106.68 44.45 0)");
    assert_eq!(
        review
            .reconciled
            .iter()
            .find(|c| c.object == j1)
            .map(|c| c.origin),
        Some(edit::Origin::Local)
    );
    assert_eq!(
        review
            .reconciled
            .iter()
            .find(|c| c.object == r1)
            .map(|c| c.origin),
        Some(edit::Origin::Incoming)
    );

    // A second, incompatible move of J1 is rejected rather than merged.
    let other_j1 = move_to(j1, "40.64", "50.8");
    let clash = edit::three_way(&base, &local, &other_j1);
    assert!(!clash.clean());
    assert_eq!(clash.conflicts.len(), 1);
    assert_eq!(clash.conflicts[0].object, j1);
    assert_eq!(clash.conflicts[0].field, "at");
    assert_eq!(clash.conflicts[0].base, "(at 30.48 50.8 0)");
    assert_eq!(clash.conflicts[0].local, "(at 35.56 50.8 0)");
    assert_eq!(clash.conflicts[0].incoming, "(at 40.64 50.8 0)");

    // The same bytes on both sides agree with no review needed.
    let agreed = edit::three_way(&base, &base, &base);
    assert!(agreed.clean());
    assert!(agreed.reconciled.is_empty());
}

// ------------------------------------------------------------- custom rules

const DRU: &[u8] = br#"(version 1)
(rule "edge clearance"
	(constraint edge_clearance (min "0.3mm")))
(rule "power tracks"
	(condition "A.NetClass == 'Power'")
	(constraint track_width (min "0.4mm") (opt "0.6mm")))
(rule "exotic"
	(constraint warp_factor (min "9")))
"#;

#[test]
fn a_custom_rules_file_round_trips_and_lists_its_rules() {
    let rules = RulesFile::parse("divider.kicad_dru", DRU).unwrap_or_else(|why| panic!("{why}"));
    assert!(
        edit::no_op_identical(DRU, rules.bytes()),
        "a no-op save of a .kicad_dru is byte identical"
    );
    assert_eq!(rules.version(), 1);
    assert!(rules.writable());

    let listed = rules.rules();
    assert_eq!(
        listed.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        vec!["edge clearance", "power tracks", "exotic"]
    );
    assert_eq!(listed[0].constraints, vec!["edge_clearance".to_string()]);
    assert_eq!(listed[0].condition, None);
    assert!(!listed[0].opaque);
    assert_eq!(
        listed[1].condition.as_deref(),
        Some("A.NetClass == 'Power'"),
        "the condition is kept as text, never interpreted"
    );
    assert!(listed[2].opaque, "an unknown constraint kind is opaque");

    // Line numbers point at the file on disk, not at the reader's wrapper.
    assert_eq!(listed[0].line, 2);
    assert_eq!(listed[1].line, 4);
    assert_eq!(listed[2].line, 7);
    let text = String::from_utf8_lossy(&DRU[listed[0].at.start..listed[0].at.end]).into_owned();
    assert!(text.starts_with("(rule \"edge clearance\""), "span: {text}");

    // Typed parts survive, including the bounds as written.
    let power = rules.rule("power tracks").expect("power tracks");
    assert_eq!(power.constraints.len(), 1);
    assert_eq!(
        power.constraints[0].bounds,
        vec![
            ("min".to_string(), "0.4mm".to_string()),
            ("opt".to_string(), "0.6mm".to_string())
        ]
    );
    let exotic = rules.rule("exotic").expect("exotic");
    assert!(exotic.constraints[0].opaque());
    assert_eq!(
        exotic.constraints[0].literal,
        "(constraint warp_factor (min \"9\"))"
    );
}

#[test]
fn an_unknown_constraint_or_a_condition_closes_the_rule_for_editing() {
    let rules = RulesFile::parse("divider.kicad_dru", DRU).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(rules.supported("edge clearance"), Support::Writable);

    match rules.supported("exotic") {
        Support::ReadOnly { reason, at } => {
            assert!(reason.contains("warp_factor"), "{reason}");
            assert!(reason.contains("divider.kicad_dru"), "{reason}");
            let text = String::from_utf8_lossy(&DRU[at.start..at.end]).into_owned();
            assert_eq!(text, "(constraint warp_factor (min \"9\"))");
        }
        Support::Writable => panic!("an unknown constraint kind must close the rule"),
    }

    match rules.supported("power tracks") {
        Support::ReadOnly { reason, at } => {
            assert!(reason.contains("A.NetClass"), "{reason}");
            let text = String::from_utf8_lossy(&DRU[at.start..at.end]).into_owned();
            assert_eq!(text, "(condition \"A.NetClass == 'Power'\")");
        }
        Support::Writable => panic!("an expression condition must close the rule"),
    }
}

#[test]
fn a_project_without_custom_rules_creates_none() {
    let directory = tempfile::tempdir().unwrap_or_else(|why| panic!("{why}"));
    let path = directory.path().to_string_lossy().into_owned();
    assert!(!lince_ecad::kicad::rules::present(&path));

    let mut ids = Identities::seeded("no-rules");
    let files = sheet::blank_files("head", &mut ids).unwrap_or_else(|why| panic!("{why}"));
    for (name, bytes) in &files {
        std::fs::write(directory.path().join(name), bytes)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
    }
    assert!(
        !lince_ecad::kicad::rules::present(&path),
        "a blank project leaves no .kicad_dru behind"
    );
    assert_eq!(
        lince_ecad::kicad::rules::file_name("head"),
        "head.kicad_dru"
    );

    // An empty rules file is still readable and still carries no rules.
    let empty = RulesFile::parse("head.kicad_dru", b"").unwrap_or_else(|why| panic!("{why}"));
    assert!(empty.rules().is_empty());
    assert!(edit::no_op_identical(b"", empty.bytes()));
}

// ----------------------------------------------------------------- s-expressions

#[test]
fn the_reader_keeps_quoting_numbers_and_spans() {
    let source = Source::parse(
        "divider.kicad_pcb",
        &member("electronics/divider.kicad_pcb"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(source.kind(), "kicad_pcb");

    // `(width 0.25)` keeps its text, so a save never turns 0 into 0.0.
    let segment = source
        .by_uuid(
            &["kicad_pcb", "segment"],
            "9a510d2b-744a-40a6-aaeb-000000000150",
        )
        .expect("the VIN segment");
    let width = source.child_named(segment, "width").expect("a width");
    assert_eq!(source.node(width).and_then(|n| n.text(1)), Some("0.25"));
    let pad_to_mask = source
        .find(&["kicad_pcb", "setup", "pad_to_mask_clearance"])
        .first()
        .copied()
        .expect("pad_to_mask_clearance");
    assert_eq!(source.node(pad_to_mask).and_then(|n| n.text(1)), Some("0"));

    // Spans point at real bytes and `find` walks head symbols from the root.
    let span = source.span(segment).expect("a span");
    let text = String::from_utf8_lossy(&source.bytes()[span.start..span.end]).into_owned();
    assert!(text.starts_with("(segment"), "{text}");
    assert!(text.ends_with(')'));
    assert_eq!(source.find(&["kicad_pcb", "footprint"]).len(), 3);
    assert_eq!(source.find(&["kicad_pcb", "footprint", "pad"]).len(), 7);

    // Bounds and syntax errors name the file, the line and the byte.
    let broken = Source::parse("broken.kicad_sch", b"(kicad_sch\n  (wire\n").unwrap_err();
    assert!(broken.contains("broken.kicad_sch"), "{broken}");
    assert!(broken.contains("unterminated list"), "{broken}");
    assert!(Source::parse("x", b"(a) (b)").is_err());
    assert!(Source::parse("x", b"atom").is_err());
}

#[test]
fn indexed_nodes_follow_preorder_through_unequal_replacements_and_refusals() {
    use lince_ecad::kicad::sexpr::Node;
    fn visit(src: &Source, current: &Node, at: &mut usize) {
        let i = *at;
        assert!(std::ptr::eq(src.node(i).unwrap(), current));
        let span = src.span(i).unwrap();
        assert!(span.start < span.end && span.end <= src.bytes().len());
        *at += 1;
        let mut children = Vec::new();
        for child in current.items() {
            children.push(*at);
            visit(src, child, at);
        }
        assert_eq!(src.children(i), children);
        let matches: Vec<_> = children.into_iter().zip(current.items())
            .filter_map(|(j, node)| (node.head() == Some("x")).then_some(j))
            .collect();
        assert_eq!(src.children_named(i, "x"), matches);
        assert_eq!(src.child_named(i, "x"), matches.first().copied());
    }
    let check = |s: &Source| {
        let mut n = 0;
        visit(s, s.root(), &mut n);
        assert_eq!(n, s.len());
        assert!(s.node(n).is_none());
        assert!(s.children(usize::MAX).is_empty());
        assert!(s.find(&[]).is_empty());
        assert_eq!(s.find(&["a", "x"]), s.children_named(0, "x"));
    };
    let mut s = Source::parse("a", r#"(a (x (x "ü")) () b (x 3) (z (x 4)))"#.as_bytes()).unwrap();
    check(&s);
    let x = s.find(&["a", "x"])[0];
    let old = s.clone();
    s.splice(x, &Node::list("x", vec![])).unwrap();
    assert!(s.find(&["a", "x", "x"]).is_empty());
    assert_eq!(old.find(&["a", "x", "x"]).len(), 1);
    check(&old);
    check(&s);
    let before = s.bytes().to_vec();
    assert!(s.splice(0, &Node::List(vec![])).is_err());
    assert_eq!(s.bytes(), before);
    check(&s);
    s.splice(x, old.node(x).unwrap()).unwrap();
    check(&s);
    assert_eq!(s.root(), old.root());
}

#[test]
fn splicing_rewrites_only_the_affected_span() {
    let original = member("electronics/divider.kicad_sch");
    let mut source =
        Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}"));
    let label = source
        .by_uuid(
            &["kicad_sch", "global_label"],
            "193f74ea-7de0-4332-938f-bfbb00e8a8ab",
        )
        .expect("the SENSE label");
    let before = source.span(label).expect("a span");
    let line = source.line_of(before.start);

    let mut replacement = source.node(label).expect("the label node").clone();
    if let lince_ecad::kicad::sexpr::Node::List(items) = &mut replacement {
        items[1] =
            lince_ecad::kicad::sexpr::Node::Atom(lince_ecad::kicad::sexpr::Atom::string("MONITOR"));
    }
    source
        .splice(label, &replacement)
        .unwrap_or_else(|why| panic!("{why}"));

    let written = source.bytes().to_vec();
    assert_ne!(written, original);
    // Everything before the spliced span is unchanged.
    assert_eq!(&written[..before.start], &original[..before.start]);
    let reopened =
        SheetFile::parse("divider.kicad_sch", &written).unwrap_or_else(|why| panic!("{why}"));
    assert!(
        reopened.labels().iter().any(|l| l.text == "MONITOR"),
        "the rename landed"
    );
    assert_eq!(reopened.labels().len(), 6, "no label was lost");
    assert_eq!(reopened.wires().len(), 8, "no wire was disturbed");
    assert_eq!(
        source.line_of(source.span(label).map_or(0, |s| s.start)),
        line,
        "the construct stayed on its line"
    );
}

// ------------------------------------------------- authoring from a blank sheet

/// A blank sheet that already carries the project library definitions, which is
/// what **New sheet** leaves behind once the `Ailuros` nickname is registered.
/// It has no instances, no wires and no labels.
const STOCKED_BLANK: &[u8] = br#"(kicad_sch (version 20260306) (generator "lince")
  (uuid "55555555-0000-4000-8000-000000000001") (paper "A4")
  (lib_symbols
    (symbol "Ailuros:J1_Test" (pin_names (hide yes)) (in_bom yes) (on_board yes)
      (property "Reference" "J" (at 0 10.16 0) (effects (font (size 1.27 1.27))))
      (property "Value" "J1_Test" (at 0 -10.16 0) (effects (font (size 1.27 1.27))))
      (symbol "J1_Test_1_1"
        (rectangle (start -2.54 7.62) (end 2.54 -7.62) (stroke (width 0.254) (type default)) (fill (type none)))
        (pin passive line (at 7.62 5.08 180) (length 5.08) (name "~") (number "1"))
        (pin passive line (at 7.62 0 180) (length 5.08) (name "~") (number "2"))
        (pin passive line (at 7.62 -5.08 180) (length 5.08) (name "~") (number "3"))))
    (symbol "Ailuros:R_Test" (pin_names (hide yes)) (pin_numbers (hide yes)) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 5.08 1.27 0) (effects (font (size 1.27 1.27))))
      (property "Value" "1k" (at 5.08 -1.27 0) (effects (font (size 1.27 1.27))))
      (symbol "R_Test_1_1"
        (rectangle (start -1.27 2.54) (end 1.27 -2.54) (stroke (width 0.254) (type default)) (fill (type none)))
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
  (sheet_instances (path "/" (page "1"))))
"#;

/// The eighteen edits that author the divider on `STOCKED_BLANK`: three symbols where the
/// worked example places them, eight wires, the junction joining R1.2 to R2.1 and six global
/// labels with the Record's exact names.
fn divider_edits() -> Vec<Edit> {
    let mut ids = Identities::seeded("author-divider");
    let mut edits = Vec::new();
    let mut sheet_edit = |change: Change| {
        edits.push(Edit {
            file: "head.kicad_sch".into(),
            target: Target::Root,
            change,
        });
    };

    // Three symbols, placed where the worked example places them.
    for (lib_id, reference, value, x, y) in [
        ("Ailuros:J1_Test", "J1", "J1_Test", "30.48", "50.8"),
        ("Ailuros:R_Test", "R1", "1k", "101.6", "44.45"),
        ("Ailuros:R_Test", "R2", "1k", "101.6", "57.15"),
    ] {
        sheet_edit(Change::AddSymbol {
            lib_id: lib_id.into(),
            footprint: None,
            reference: reference.into(),
            value: value.into(),
            at: [mm(x), mm(y)],
            rotation_mdeg: 0,
            unit: 1,
            uuid: ids.next(),
        });
    }

    // Eight wires and the junction that joins R1.2 to R2.1.
    for (x1, y1, x2, y2) in [
        ("38.1", "45.72", "50.8", "45.72"),
        ("93.98", "40.64", "101.6", "40.64"),
        ("38.1", "50.8", "50.8", "50.8"),
        ("93.98", "50.8", "101.6", "50.8"),
        ("38.1", "55.88", "50.8", "55.88"),
        ("93.98", "60.96", "101.6", "60.96"),
        ("101.6", "48.26", "101.6", "50.8"),
        ("101.6", "50.8", "101.6", "53.34"),
    ] {
        sheet_edit(Change::AddWire {
            from: [mm(x1), mm(y1)],
            to: [mm(x2), mm(y2)],
            uuid: ids.next(),
        });
    }
    sheet_edit(Change::AddJunction {
        at: [mm("101.6"), mm("50.8")],
        uuid: ids.next(),
    });

    // Six global labels retaining the exact names from the Record.
    for (text, x, y, angle) in [
        ("VIN", "50.8", "45.72", 0),
        ("VIN", "93.98", "40.64", 180_000),
        ("SENSE", "50.8", "50.8", 0),
        ("SENSE", "93.98", "50.8", 180_000),
        ("RET", "50.8", "55.88", 0),
        ("RET", "93.98", "60.96", 180_000),
    ] {
        sheet_edit(Change::AddLabel {
            kind: LabelKind::Global,
            text: text.into(),
            at: [mm(x), mm(y)],
            rotation_mdeg: angle,
            uuid: ids.next(),
        });
    }
    edits
}

/// The divider as Lince's writer stages it from `STOCKED_BLANK`: the staged sheet bytes, the
/// comparison the staging ran and the files it was staged over.
fn authored_divider() -> (Vec<u8>, edit::Staged, BTreeMap<String, Source>) {
    let edits = divider_edits();
    assert_eq!(
        edits.len(),
        18,
        "three symbols, eight wires, a junction, six labels"
    );
    let mut files = BTreeMap::from([(
        "head.kicad_sch".to_string(),
        Source::parse("head.kicad_sch", STOCKED_BLANK).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let staged = edit::apply(&mut files, &edits).unwrap_or_else(|why| panic!("{why}"));
    (staged.bytes["head.kicad_sch"].clone(), staged, files)
}

#[test]
fn authoring_the_divider_from_a_blank_sheet_yields_the_same_three_nets() {
    let (bytes, staged, files) = authored_divider();
    let authored = SheetFile::parse("head.kicad_sch", &bytes).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(authored.symbols().len(), 3);
    assert_eq!(authored.wires().len(), 8);
    assert_eq!(authored.junctions().len(), 1);
    assert_eq!(authored.labels().len(), 6);

    let graph = authored.graph().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(graph.groups.len(), 3, "three connected groups");
    assert_eq!(graph.terminals(), 7, "seven terminals");
    assert!(graph.dangling.is_empty());
    let groups = named_groups(&authored, &graph);
    assert_eq!(groups["VIN"], set(&["J1.1", "R1.1"]));
    assert_eq!(groups["SENSE"], set(&["J1.2", "R1.2", "R2.1"]));
    assert_eq!(groups["RET"], set(&["J1.3", "R2.2"]));

    // The same three sets as the reference sheet, by corresponding component
    // pins, with entirely independent UUIDs.
    let reference = sheet_file();
    let expected = named_groups(
        &reference,
        &reference.graph().unwrap_or_else(|why| panic!("{why}")),
    );
    assert_eq!(
        groups, expected,
        "the authored partition matches the reference"
    );
    let authored_uuids: BTreeSet<&str> =
        authored.symbols().iter().map(|s| s.uuid.as_str()).collect();
    let reference_uuids: BTreeSet<&str> = reference
        .symbols()
        .iter()
        .map(|s| s.uuid.as_str())
        .collect();
    assert!(
        authored_uuids.is_disjoint(&reference_uuids),
        "authored objects carry fresh identities, not the example's"
    );

    // The `instances` entry names this sheet, not the example's.
    let j1 = authored.symbol_by_reference("J1").expect("J1");
    assert_eq!(j1.instances.len(), 1);
    assert_eq!(j1.instances[0].project, "head");
    assert_eq!(
        j1.instances[0].path,
        format!("/{}", authored.uuid()),
        "the instance path is this sheet's own"
    );
    assert_eq!(j1.instances[0].reference, "J1");
    assert_eq!(j1.instances[0].unit, 1);
    assert_eq!(j1.unit, 1);
    assert_eq!(j1.rotation_mdeg, 0);
    assert_eq!(j1.at, [mm("30.48"), mm("50.8")]);

    // Labels came back as global labels with their exact text and anchors.
    let sense: Vec<&_> = authored
        .labels()
        .iter()
        .filter(|l| l.text == "SENSE")
        .collect();
    assert_eq!(sense.len(), 2);
    assert!(sense.iter().all(|l| l.kind == LabelKind::Global));
    assert_eq!(
        sense.iter().map(|l| l.at).collect::<BTreeSet<_>>(),
        BTreeSet::from([[mm("50.8"), mm("50.8")], [mm("93.98"), mm("50.8")]])
    );

    // The comparison the staging step ran saw the same three nets.
    assert_eq!(staged.compared.terminals["VIN"], 2);
    assert_eq!(staged.compared.terminals["SENSE"], 3);
    assert_eq!(staged.compared.terminals["RET"], 2);

    // A sheet reports the new operations.
    let support = edit::file_support(&files["head.kicad_sch"]);
    for operation in ["add symbol", "remove symbol", "add label", "remove label"] {
        assert!(
            support.operations.contains(&operation),
            "a sheet should offer {operation}"
        );
    }
    assert!(!support.operations.contains(&"add footprint placement"));
}

#[test]
fn a_reused_identity_is_refused_by_name() {
    let original = member("electronics/divider.kicad_sch");
    let taken = "193f74ea-7de0-4332-938f-bfbb00e8a8ab";
    let mut files = BTreeMap::from([(
        "divider.kicad_sch".to_string(),
        Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let refused = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Root,
            change: Change::AddLabel {
                kind: LabelKind::Global,
                text: "MONITOR".into(),
                at: [mm("60"), mm("60")],
                rotation_mdeg: 0,
                uuid: taken.into(),
            },
        }],
    )
    .expect_err("a reused identity must be refused");
    assert!(
        refused.contains(taken),
        "the refusal names the collision: {refused}"
    );
    assert!(refused.contains("fresh"), "{refused}");
    assert_eq!(
        files["divider.kicad_sch"].bytes(),
        original.as_slice(),
        "the refused edit left the file untouched"
    );

    // The same holds for a symbol reusing a placed symbol's identity, and for a
    // reference designator that is already on the sheet.
    let j1 = "9a510d2b-744a-40a6-aaeb-000000000002";
    let collision = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Root,
            change: Change::AddSymbol {
                lib_id: "Ailuros:R_Test".into(),
                footprint: None,
                reference: "R9".into(),
                value: "1k".into(),
                at: [mm("60"), mm("60")],
                rotation_mdeg: 0,
                unit: 1,
                uuid: j1.into(),
            },
        }],
    )
    .expect_err("a reused symbol identity must be refused");
    assert!(collision.contains(j1), "{collision}");

    let reused_label = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Root,
            change: Change::AddSymbol {
                lib_id: "Ailuros:R_Test".into(),
                footprint: None,
                reference: "R1".into(),
                value: "1k".into(),
                at: [mm("60"), mm("60")],
                rotation_mdeg: 0,
                unit: 1,
                uuid: "66666666-0000-4000-8000-000000000001".into(),
            },
        }],
    )
    .expect_err("a reused reference designator must be refused");
    assert!(reused_label.contains("R1"), "{reused_label}");
    assert_eq!(files["divider.kicad_sch"].bytes(), original.as_slice());

    // A lib_id with no definition is refused too, so a placement can never leave
    // its terminals unresolvable.
    let undefined = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Root,
            change: Change::AddSymbol {
                lib_id: "Ailuros:Nonexistent".into(),
                footprint: None,
                reference: "U9".into(),
                value: "?".into(),
                at: [mm("60"), mm("60")],
                rotation_mdeg: 0,
                unit: 1,
                uuid: "66666666-0000-4000-8000-000000000002".into(),
            },
        }],
    )
    .expect_err("an undefined lib_id must be refused");
    assert!(undefined.contains("Ailuros:Nonexistent"), "{undefined}");
    assert!(undefined.contains("lib_symbols"), "{undefined}");
}

#[test]
fn a_non_quarter_rotation_is_refused_and_never_rounded() {
    let original = member("electronics/divider.kicad_sch");
    let mut files = BTreeMap::from([(
        "divider.kicad_sch".to_string(),
        Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}")),
    )]);

    let cases: [(Target, Change); 3] = [
        (
            Target::Root,
            Change::AddSymbol {
                lib_id: "Ailuros:R_Test".into(),
                footprint: None,
                reference: "R9".into(),
                value: "1k".into(),
                at: [mm("60"), mm("60")],
                rotation_mdeg: 45_000,
                unit: 1,
                uuid: "77777777-0000-4000-8000-000000000001".into(),
            },
        ),
        (
            Target::Root,
            Change::AddLabel {
                kind: LabelKind::Local,
                text: "SKEW".into(),
                at: [mm("60"), mm("65")],
                rotation_mdeg: 45_000,
                uuid: "77777777-0000-4000-8000-000000000002".into(),
            },
        ),
        (
            Target::Symbol {
                uuid: "9a510d2b-744a-40a6-aaeb-000000000002".into(),
            },
            Change::MovePlacement {
                to: [mm("30.48"), mm("50.8")],
                rotation_mdeg: 45_000,
            },
        ),
    ];
    for (target, change) in cases {
        let operation = change.operation();
        let refused = edit::apply(
            &mut files,
            &[Edit {
                file: "divider.kicad_sch".into(),
                target,
                change,
            }],
        )
        .unwrap_err();
        assert!(
            refused.contains("quarter turn"),
            "{operation} should name the boundary: {refused}"
        );
        assert!(
            refused.contains("angle 45"),
            "{operation} should name the angle it refused: {refused}"
        );
        assert!(
            !refused.contains("angle 0") && !refused.contains("angle 90"),
            "{operation} must not report a rounded angle: {refused}"
        );
        assert_eq!(
            files["divider.kicad_sch"].bytes(),
            original.as_slice(),
            "{operation} left the file untouched"
        );
    }

    // A quarter turn on the same target is accepted, so the refusal is about the
    // angle and nothing else.
    let turned = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Symbol {
                uuid: "9a510d2b-744a-40a6-aaeb-000000000002".into(),
            },
            change: Change::MovePlacement {
                to: [mm("30.48"), mm("50.8")],
                rotation_mdeg: 270_000,
            },
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let moved = SheetFile::parse("divider.kicad_sch", &turned.bytes["divider.kicad_sch"])
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        moved.symbol_by_reference("J1").map(|s| s.rotation_mdeg),
        Some(270_000)
    );
}

#[test]
fn removing_an_authored_label_restores_the_partition_and_the_bytes() {
    let original = member("electronics/divider.kicad_sch");
    let mut files = BTreeMap::from([(
        "divider.kicad_sch".to_string(),
        Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let sheet = sheet_file();
    let before = named_groups(&sheet, &sheet.graph().unwrap_or_else(|why| panic!("{why}")));
    assert_eq!(before.len(), 3);

    // A second VIN label dropped onto the RET wire merges the two nets.
    let authored = "88888888-0000-4000-8000-000000000001";
    let added = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Root,
            change: Change::AddLabel {
                kind: LabelKind::Global,
                text: "VIN".into(),
                at: [mm("50.8"), mm("55.88")],
                rotation_mdeg: 0,
                uuid: authored.into(),
            },
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let merged = SheetFile::parse("divider.kicad_sch", &added.bytes["divider.kicad_sch"])
        .unwrap_or_else(|why| panic!("{why}"));
    let merged_graph = merged.graph().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(merged.labels().len(), 7, "the authored label is present");
    assert_eq!(merged_graph.groups.len(), 2, "VIN and RET became one net");
    assert_eq!(merged_graph.terminals(), 7, "the same seven terminals");
    let merged_names = named_groups(&merged, &merged_graph);
    assert_eq!(
        merged_names["RET / VIN"],
        set(&["J1.1", "J1.3", "R1.1", "R2.2"]),
        "the conflicting names are both reported"
    );
    assert_ne!(merged_names, before);

    // Removing it restores the prior partition exactly, and the bytes with it.
    let removed = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Label {
                uuid: authored.into(),
            },
            change: Change::RemoveLabel,
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let restored = SheetFile::parse("divider.kicad_sch", &removed.bytes["divider.kicad_sch"])
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(restored.labels().len(), 6);
    assert_eq!(
        named_groups(
            &restored,
            &restored.graph().unwrap_or_else(|why| panic!("{why}"))
        ),
        before,
        "the three groups are back"
    );
    assert!(
        edit::no_op_identical(&original, &removed.bytes["divider.kicad_sch"]),
        "an add and its matching remove net to no change at all"
    );
    assert_eq!(files["divider.kicad_sch"].bytes(), original.as_slice());
}

#[test]
fn removing_an_authored_symbol_undoes_an_accepted_proposal() {
    let original = member("electronics/divider.kicad_sch");
    let mut files = BTreeMap::from([(
        "divider.kicad_sch".to_string(),
        Source::parse("divider.kicad_sch", &original).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let authored = "99999999-0000-4000-8000-000000000001";
    let added = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Root,
            change: Change::AddSymbol {
                lib_id: "Ailuros:R_Test".into(),
                footprint: None,
                reference: "R3".into(),
                value: "2k2".into(),
                at: [mm("120"), mm("50.8")],
                rotation_mdeg: 90_000,
                unit: 1,
                uuid: authored.into(),
            },
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let grown = SheetFile::parse("divider.kicad_sch", &added.bytes["divider.kicad_sch"])
        .unwrap_or_else(|why| panic!("{why}"));
    let r3 = grown.symbol_by_reference("R3").expect("R3 was placed");
    assert_eq!(r3.uuid, authored);
    assert_eq!(r3.lib_id, "Ailuros:R_Test");
    assert_eq!(r3.value, "2k2");
    assert_eq!(r3.rotation_mdeg, 90_000);
    assert_eq!(r3.at, [mm("120"), mm("50.8")]);
    // Quarter-turned: the R_Test pin at local (0, 3.81) lands at (123.81, 50.8).
    let anchors: BTreeMap<String, [i64; 2]> = grown
        .pin_anchors(r3)
        .unwrap_or_else(|why| panic!("{why}"))
        .into_iter()
        .map(|(number, at, _)| (number, at))
        .collect();
    assert_eq!(anchors["1"], [mm("116.19"), mm("50.8")]);
    assert_eq!(anchors["2"], [mm("123.81"), mm("50.8")]);
    // It touches nothing, so both terminals dangle and the three nets are intact.
    let graph = grown.graph().unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(graph.groups.len(), 3);
    assert_eq!(graph.terminals(), 7);
    assert_eq!(
        graph
            .dangling
            .iter()
            .map(|p| grown.display(p))
            .collect::<BTreeSet<_>>(),
        set(&["R3.1", "R3.2"])
    );

    let removed = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_sch".into(),
            target: Target::Symbol {
                uuid: authored.into(),
            },
            change: Change::RemoveSymbol,
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert!(
        edit::no_op_identical(&original, &removed.bytes["divider.kicad_sch"]),
        "undoing the acceptance leaves the sheet byte for byte as it was"
    );
    let back = SheetFile::parse("divider.kicad_sch", &removed.bytes["divider.kicad_sch"])
        .unwrap_or_else(|why| panic!("{why}"));
    assert!(back.symbol_by_reference("R3").is_none());
    assert_eq!(back.symbols().len(), 3);
    assert_eq!(
        back.graph()
            .unwrap_or_else(|why| panic!("{why}"))
            .terminals(),
        7
    );
}

// ------------------------------------------- flipping a decorated footprint between the faces

/// A board carrying a decorated surface footprint: silkscreen, a courtyard, fabrication
/// graphics, a free text, a polygon, a plain pad and a custom pad built from primitives with a
/// chamfer. Written in the dense style the reference board and this codec both use, so every
/// field a flip has to rewrite shares its line with the construct that opened it.
const DECORATED_BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (15 "B.Paste" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user)
    (25 "Edge.Cuts" user) (35 "F.Fab" user) (33 "B.Fab" user)
    (31 "F.CrtYd" user) (29 "B.CrtYd" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Decorated" (layer "F.Cu") (uuid "9a510d2b-744a-40a6-aaeb-000000000200") (at 10 5)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (property "Value" "Decorated" (at 0 3 0) (layer "F.Fab")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (fp_line (start -1.5 -0.75) (end 1.5 -0.75) (stroke (width 0.12) (type solid)) (layer "F.SilkS") (uuid "9a510d2b-744a-40a6-aaeb-000000000201"))
    (fp_rect (start -1.6 -0.85) (end 1.6 0.85) (stroke (width 0.05) (type default)) (fill no) (layer "F.CrtYd") (uuid "9a510d2b-744a-40a6-aaeb-000000000202"))
    (fp_circle (center 0 0.25) (end 0.5 0.25) (stroke (width 0.1) (type solid)) (fill no) (layer "F.Fab") (uuid "9a510d2b-744a-40a6-aaeb-000000000203"))
    (fp_arc (start -1.5 -0.75) (mid -1.9 0) (end -1.5 0.75) (stroke (width 0.12) (type solid)) (layer "F.SilkS") (uuid "9a510d2b-744a-40a6-aaeb-000000000204"))
    (fp_poly (pts (xy -0.5 -0.25) (xy 0.5 -0.25) (xy 0 0.75)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.Fab") (uuid "9a510d2b-744a-40a6-aaeb-000000000205"))
    (fp_text user "TP" (at 0 1.25 30) (layer "F.SilkS")
      (effects (font (size 0.8 0.8) (thickness 0.12))) (uuid "9a510d2b-744a-40a6-aaeb-000000000206"))
    (pad "1" smd rect (at -1 0.5) (size 1.2 1.2) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "VIN") (pintype "passive") (uuid "9a510d2b-744a-40a6-aaeb-000000000210"))
    (pad "2" smd custom (at 1 -0.5) (size 0.8 0.8) (layers "F.Cu" "F.Paste" "F.Mask")
      (options (clearance outline) (anchor rect)) (chamfer top_left top_right)
      (primitives (gr_poly (pts (xy 0 -0.4) (xy 0.9 -0.4) (xy 0.9 0.6) (xy 0 0.6)) (width 0) (fill yes)))
      (net "SENSE") (pintype "passive") (uuid "9a510d2b-744a-40a6-aaeb-000000000211")))
  (footprint "Ailuros:J1_Test" (layer "F.Cu") (uuid "9a510d2b-744a-40a6-aaeb-000000000100") (at 20 5)
    (property "Reference" "J1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr through_hole)
    (pad "1" thru_hole rect (at 0 0) (size 1.8 1.8) (drill 1) (layers "*.Cu" "*.Mask")
      (net "VIN") (pintype "passive") (uuid "9a510d2b-744a-40a6-aaeb-000000000110"))
    (pad "2" thru_hole circle (at 0 2.54) (size 1.8 1.8) (drill 1) (layers "*.Cu" "*.Mask")
      (net "SENSE") (pintype "passive") (uuid "9a510d2b-744a-40a6-aaeb-000000000111"))
    (pad "3" thru_hole circle (at 0 5.08) (size 1.8 1.8) (drill 1) (layers "*.Cu" "*.Mask")
      (net "RET") (pintype "passive") (uuid "9a510d2b-744a-40a6-aaeb-000000000112")))
  (gr_rect (start 0 0) (end 40 25) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "9a510d2b-744a-40a6-aaeb-000000000230")))
"#;

/// The UUID of the decorated placement.
const DECORATED: &str = "9a510d2b-744a-40a6-aaeb-000000000200";

/// Apply one change to board bytes and return the new bytes.
fn write_decorated(bytes: &[u8], uuid: &str, change: Change) -> Result<Vec<u8>, String> {
    let mut files = BTreeMap::from([(
        "board.kicad_pcb".to_string(),
        Source::parse("board.kicad_pcb", bytes)?,
    )]);
    let staged = edit::apply(
        &mut files,
        &[Edit {
            file: "board.kicad_pcb".into(),
            target: Target::Placement {
                uuid: uuid.to_string(),
            },
            change,
        }],
    )?;
    Ok(staged.bytes["board.kicad_pcb"].clone())
}

/// Net name to the `Reference.Pad` names a board declares on its pads.
fn declared(board: &BoardFile) -> BTreeMap<String, BTreeSet<String>> {
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for placement in board.placements() {
        let reference = placement.reference().unwrap_or_default().to_string();
        for (pad, net) in &placement.nets {
            groups
                .entry(net.clone())
                .or_default()
                .insert(format!("{reference}.{pad}"));
        }
    }
    groups
}

/// A footprint with silkscreen, a courtyard, fabrication graphics, a free text, a polygon and a
/// custom pad is flipped, not refused: every local y changes sign, every angle is negated,
/// every `F.*` layer becomes its `B.*` partner, the text takes the back side's
/// `(justify mirror)` marker and the chamfered corners exchange top for bottom. Flipping twice
/// returns the file byte for byte, and the three terminal groups survive the flip.
#[test]
fn a_decorated_footprint_flips_onto_the_other_face_and_returns() {
    let original = DECORATED_BOARD.as_bytes().to_vec();
    let board = BoardFile::parse("board.kicad_pcb", &original)
        .unwrap_or_else(|why| panic!("the decorated board reads: {why}"));
    let groups = declared(&board);
    assert_eq!(
        groups.keys().cloned().collect::<Vec<_>>(),
        ["RET", "SENSE", "VIN"],
        "three terminal groups before the flip"
    );
    let before = board.placement(DECORATED).expect("the decorated placement");
    assert_eq!(before.side, Side::Front);

    let back_bytes = write_decorated(
        &original,
        DECORATED,
        Change::flip([mm("10"), mm("5")], 0, Side::Back),
    )
    .unwrap_or_else(|why| panic!("the decorated footprint flips: {why}"));
    let back = String::from_utf8(back_bytes.clone()).expect("the flipped board is UTF-8");

    // Every graphic: the y of every point changes sign and the layer faces the other way.
    for line in [
        r#"(fp_line (start -1.5 0.75) (end 1.5 0.75) (stroke (width 0.12) (type solid)) (layer "B.SilkS")"#,
        r#"(fp_rect (start -1.6 0.85) (end 1.6 -0.85) (stroke (width 0.05) (type default)) (fill no) (layer "B.CrtYd")"#,
        r#"(fp_circle (center 0 -0.25) (end 0.5 -0.25) (stroke (width 0.1) (type solid)) (fill no) (layer "B.Fab")"#,
        r#"(fp_arc (start -1.5 0.75) (mid -1.9 0) (end -1.5 -0.75) (stroke (width 0.12) (type solid)) (layer "B.SilkS")"#,
        r#"(fp_poly (pts (xy -0.5 0.25) (xy 0.5 0.25) (xy 0 -0.75)) (stroke (width 0.1) (type solid)) (fill yes) (layer "B.Fab")"#,
    ] {
        assert!(back.contains(line), "expected {line}\nin\n{back}");
    }

    // The free text: its anchor mirrors, its angle is negated and it gains the back side's
    // mirror justification, which is the reference board's own convention.
    assert!(
        back.contains(r#"(fp_text user "TP" (at 0 -1.25 330) (layer "B.SilkS")"#),
        "the text anchor and angle: {back}"
    );
    assert!(
        back.contains("(effects (font (size 0.8 0.8) (thickness 0.12)) (justify mirror))"),
        "the text takes the back side's mirror justification: {back}"
    );
    assert_eq!(
        back.matches("(justify mirror)").count(),
        3,
        "the two properties and the text are all marked: {back}"
    );

    // The plain pad and the custom pad, with the chamfer corners exchanged and every primitive
    // vertex mirrored.
    assert!(
        back.contains(
            r#"(pad "1" smd rect (at -1 -0.5) (size 1.2 1.2) (layers "B.Cu" "B.Paste" "B.Mask")"#
        ),
        "the plain pad: {back}"
    );
    assert!(
        back.contains(
            r#"(pad "2" smd custom (at 1 0.5) (size 0.8 0.8) (layers "B.Cu" "B.Paste" "B.Mask")"#
        ),
        "the custom pad keeps its anchor and takes the facing layers: {back}"
    );
    assert!(
        back.contains("(chamfer bottom_left bottom_right)"),
        "a mirror about the pad's x axis exchanges top for bottom: {back}"
    );
    assert!(
        back.contains("(primitives (gr_poly (pts (xy 0 0.4) (xy 0.9 0.4) (xy 0.9 -0.6) (xy 0 -0.6)) (width 0) (fill yes)))"),
        "the primitives are local geometry and follow the mirror: {back}"
    );
    assert!(
        back.contains("(options (clearance outline) (anchor rect))"),
        "the anchor shape and clearance mode name no side, so they are untouched: {back}"
    );

    // The placement reads back on the other face, with its groups intact.
    let flipped = BoardFile::parse("board.kicad_pcb", &back_bytes)
        .unwrap_or_else(|why| panic!("the flipped board reads: {why}"));
    let after = flipped.placement(DECORATED).expect("the placement");
    assert_eq!(after.side, Side::Back, "it changed face");
    assert_eq!(after.at, [mm("10"), mm("5")], "and stayed where it was");
    assert_eq!(
        after.footprint.pad("1").map(|p| p.at),
        Some([-mm("1"), -mm("0.5")])
    );
    assert_eq!(
        declared(&flipped),
        groups,
        "the three terminal groups survive the flip of a decorated footprint"
    );

    // And back again: the bytes are the ones it started with.
    let returned = write_decorated(
        &back_bytes,
        DECORATED,
        Change::flip([mm("10"), mm("5")], 0, Side::Front),
    )
    .unwrap_or_else(|why| panic!("the flip back: {why}"));
    assert_eq!(
        returned, original,
        "flipping a decorated placement twice returns the file byte for byte"
    );
}

/// A zone or a group inside a footprint reaches objects this codec keeps without interpreting,
/// so flipping the placement is refused by name with its source line and the file is untouched.
#[test]
fn a_footprint_carrying_a_zone_is_refused_by_name() {
    for construct in ["zone", "group"] {
        let text = DECORATED_BOARD.replace(
            "    (attr smd)\n",
            &format!(
                "    (attr smd)\n    ({construct} (name \"keepout\") (layer \"F.Cu\") (uuid \"9a510d2b-744a-40a6-aaeb-000000000220\"))\n"
            ),
        );
        let original = text.as_bytes().to_vec();
        let mut files = BTreeMap::from([(
            "board.kicad_pcb".to_string(),
            Source::parse("board.kicad_pcb", &original).unwrap_or_else(|why| panic!("{why}")),
        )]);
        let why = edit::apply(
            &mut files,
            &[Edit {
                file: "board.kicad_pcb".into(),
                target: Target::Placement {
                    uuid: DECORATED.to_string(),
                },
                change: Change::flip([mm("10"), mm("5")], 0, Side::Back),
            }],
        )
        .expect_err("a footprint carrying a zone cannot be flipped");
        assert!(
            why.contains(&format!("({construct} ...)")),
            "the refusal names the construct: {why}"
        );
        assert!(
            why.contains("board.kicad_pcb:15"),
            "and the line it sits on: {why}"
        );
        assert_eq!(
            files["board.kicad_pcb"].bytes(),
            original.as_slice(),
            "the refused flip leaves the file exactly as it was"
        );
    }
}

/// A 3D model's offset and turn are stated relative to the footprint's own anchor, which a flip
/// does not move, and KiCad's own `FOOTPRINT::Flip` never reads `Models()` — only
/// `MoveAnchorPosition`, which redefines that frame, does. So a footprint carrying one flips
/// like any other and the `(model ...)` line is carried through byte for byte.
#[test]
fn a_footprint_carrying_a_model_flips_and_carries_it_through() {
    const MODEL: &str = r#"(model "${KIPRJMOD}/Decorated.step" (offset (xyz 0 0.5 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90)))"#;
    let text = DECORATED_BOARD.replace(
        "    (attr smd)\n",
        &format!("    (attr smd)\n    {MODEL}\n"),
    );
    let original = text.as_bytes().to_vec();

    let back_bytes = write_decorated(
        &original,
        DECORATED,
        Change::flip([mm("10"), mm("5")], 0, Side::Back),
    )
    .unwrap_or_else(|why| panic!("a footprint carrying a model flips: {why}"));
    let back = String::from_utf8(back_bytes.clone()).expect("the flipped board is UTF-8");

    assert!(
        back.contains(MODEL),
        "the model is carried through unchanged, as KiCad's own flip leaves it: {back}"
    );
    assert_eq!(
        back.matches("(model ").count(),
        1,
        "and it is written exactly once: {back}"
    );

    // The flip itself still happened around it.
    let flipped = BoardFile::parse("board.kicad_pcb", &back_bytes)
        .unwrap_or_else(|why| panic!("the flipped board reads: {why}"));
    let after = flipped.placement(DECORATED).expect("the placement");
    assert_eq!(after.side, Side::Back, "the placement changed face");
    assert_eq!(
        after.footprint.pad("1").map(|pad| pad.at),
        Some([-mm("1"), -mm("0.5")]),
        "and its copper mirrored with it"
    );

    let returned = write_decorated(
        &back_bytes,
        DECORATED,
        Change::flip([mm("10"), mm("5")], 0, Side::Front),
    )
    .unwrap_or_else(|why| panic!("the flip back: {why}"));
    assert_eq!(
        returned, original,
        "flipping it twice returns the file byte for byte, model included"
    );
}

/// A field that opens its own line cannot be rewritten where it sits without reflowing the
/// file, which would cost the exact double flip, so the flip refuses it by name instead.
#[test]
fn a_reflowed_field_is_refused_rather_than_rewritten() {
    let text = DECORATED_BOARD.replace(
        r#"(fp_line (start -1.5 -0.75) (end 1.5 -0.75)"#,
        "(fp_line\n      (start -1.5 -0.75) (end 1.5 -0.75)",
    );
    let mut files = BTreeMap::from([(
        "board.kicad_pcb".to_string(),
        Source::parse("board.kicad_pcb", text.as_bytes()).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let why = edit::apply(
        &mut files,
        &[Edit {
            file: "board.kicad_pcb".into(),
            target: Target::Placement {
                uuid: DECORATED.to_string(),
            },
            change: Change::flip([mm("10"), mm("5")], 0, Side::Back),
        }],
    )
    .expect_err("a field on its own line would have to be reflowed");
    assert!(
        why.contains("(start ...) opens its own line") && why.contains("flipping twice"),
        "{why}"
    );
}

// ------------------------------------------------- KiCad's own netlist and ERC

/// Runs `kicad-cli` in `dir`; it must be on the path (`nix develop .#ailuros-tools`).
fn kicad_cli(args: &[&str], dir: &std::path::Path) {
    let out = std::process::Command::new("kicad-cli")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|why| {
            panic!("kicad-cli is not runnable ({why}); run inside nix develop .#ailuros-tools")
        });
    assert!(
        out.status.success(),
        "kicad-cli {args:?} failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// What KiCad itself derives from one sheet: every net of its `kicadsexpr` netlist as the
/// `Reference.Pin` names of its nodes, by net name, and every pin its ERC reports as not
/// connected.
struct KicadReading {
    nets: BTreeMap<String, BTreeSet<String>>,
    not_connected: BTreeSet<String>,
}

fn kicad_reading(name: &str, bytes: &[u8]) -> KicadReading {
    let dir =
        std::env::temp_dir().join(format!("lince-kicad-netlist-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let file = format!("{name}.kicad_sch");
    std::fs::write(dir.join(&file), bytes).expect("write the sheet");
    kicad_cli(
        &[
            "sch",
            "export",
            "netlist",
            "--format",
            "kicadsexpr",
            "-o",
            "sheet.net",
            &file,
        ],
        &dir,
    );
    kicad_cli(
        &["sch", "erc", "--format", "json", "-o", "erc.json", &file],
        &dir,
    );
    let netlist = std::fs::read_to_string(dir.join("sheet.net")).expect("the netlist");
    let erc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("erc.json")).expect("the ERC report"))
            .expect("the ERC report is JSON");
    if std::env::var_os("LINCE_KEEP_REFERENCE").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The netlist's `(nets …)` section, one parenthesised item per line.
    let quoted = |line: &str| line.split('"').nth(1).unwrap_or_default().to_owned();
    let mut nets = BTreeMap::new();
    let mut net: Option<String> = None;
    let mut reference = String::new();
    let mut inside = false;
    for line in netlist.lines().map(str::trim) {
        if line.starts_with("(nets") {
            inside = true;
        } else if !inside {
            continue;
        } else if line == "(net" {
            net = None;
        } else if line.starts_with("(name ") && net.is_none() {
            let name = quoted(line);
            nets.insert(name.clone(), BTreeSet::new());
            net = Some(name);
        } else if line.starts_with("(ref ") {
            reference = quoted(line);
        } else if line.starts_with("(pin \"") {
            let name = net.as_ref().expect("a node inside a net");
            nets.get_mut(name)
                .unwrap()
                .insert(format!("{reference}.{}", quoted(line)));
        }
    }
    assert!(inside, "KiCad wrote no nets section");

    // `Symbol R7 Pin 1 [~, Passive, Line]` is R7.1.
    let mut not_connected = BTreeSet::new();
    for sheet in erc["sheets"].as_array().expect("ERC sheets") {
        for v in sheet["violations"].as_array().expect("ERC violations") {
            if v["type"] != "pin_not_connected" {
                continue;
            }
            for item in v["items"].as_array().unwrap() {
                let words: Vec<&str> = item["description"].as_str().unwrap().split(' ').collect();
                assert_eq!((words[0], words[2]), ("Symbol", "Pin"), "{item}");
                not_connected.insert(format!("{}.{}", words[1], words[3]));
            }
        }
    }
    KicadReading {
        nets,
        not_connected,
    }
}

/// Lince's reading of one sheet compared with KiCad's own, for the same bytes: the partition of
/// every terminal into nets, an untouched terminal being a net of its own as in KiCad's
/// netlist; the name of every labelled net; and the pins KiCad's ERC calls not connected, which
/// include a visible pin connected only to the hidden pads of its own stack.
fn agrees_with_kicad(name: &str, bytes: &[u8]) -> SheetGraph {
    let sheet =
        SheetFile::parse(&format!("{name}.kicad_sch"), bytes).unwrap_or_else(|why| panic!("{why}"));
    let graph = sheet.graph().unwrap_or_else(|why| panic!("{why}"));
    let kicad = kicad_reading(name, bytes);

    let mut ours: BTreeSet<BTreeSet<String>> = graph
        .groups
        .iter()
        .map(|g| g.iter().map(|p| sheet.display(p)).collect())
        .collect();
    for pin in graph.dangling.iter().chain(&graph.open) {
        ours.insert(BTreeSet::from([sheet.display(pin)]));
    }
    let theirs: BTreeSet<BTreeSet<String>> = kicad.nets.values().cloned().collect();
    assert_eq!(ours, theirs, "{name}: the partition KiCad's netlist states");

    // Compare the exact exported names. The drawing shows the text S,
    // while KiCad exports a root-local S as /S and a global S as S.
    assert_eq!(graph.names.len(), graph.net_names.len());
    for (index, names) in &graph.net_names {
        assert_eq!(names.len(), 1, "{name}: one exported name per labelled net");
        let label = names.first().unwrap();
        let members: BTreeSet<String> = graph.groups[*index]
            .iter()
            .map(|p| sheet.display(p))
            .collect();
        assert_eq!(
            kicad.nets.get(label.as_str()),
            Some(&members),
            "{name}: KiCad names the same net {label}"
        );
    }

    let alone: BTreeSet<String> = graph.not_connected().map(|pin| sheet.display(pin)).collect();
    assert_eq!(
        kicad.not_connected, alone,
        "{name}: the pins KiCad's ERC reports not connected"
    );
    graph
}

/// The sheets Lince reads and writes, partitioned by KiCad itself: the reference divider; the
/// divider Lince's writer authors from a blank sheet; the reference with J1.2's wire removed
/// and written back by Lince; a bare crossing, the same crossing with a junction, and one pin
/// marked intentionally open. KiCad's netlist and ERC are the reference throughout.
#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn every_sheet_partition_is_the_one_kicad_derives() {
    let three = |graph: &SheetGraph| graph.groups.iter().filter(|g| g.len() > 1).count();

    let reference = member("electronics/divider.kicad_sch");
    assert_eq!(three(&agrees_with_kicad("reference", &reference)), 3);

    let (authored, _, _) = authored_divider();
    assert_eq!(three(&agrees_with_kicad("authored", &authored)), 3);

    let mut detached = sheet_file();
    detached
        .remove_wire("69c3be68-1077-4bed-8a38-71f5def26b81")
        .unwrap_or_else(|why| panic!("{why}"));
    let graph = agrees_with_kicad("detached", detached.bytes());
    assert_eq!(graph.dangling.len(), 1, "J1.2 alone");

    agrees_with_kicad("crossing", CROSSING.as_bytes());
    let junction = CROSSING.replace(
        "  (sheet_instances",
        "  (junction (at 40 30) (diameter 0) (color 0 0 0 0) (uuid \"44444444-0000-4000-8000-00000000002a\"))\n  (sheet_instances",
    );
    assert_eq!(
        three(&agrees_with_kicad("junction", junction.as_bytes())),
        1
    );
    let open = junction.replace(
        "  (sheet_instances",
        "  (no_connect (at 40 12.38) (uuid \"44444444-0000-4000-8000-00000000003a\"))\n  (sheet_instances",
    );
    let graph = agrees_with_kicad("open", open.as_bytes());
    assert_eq!(graph.open.len(), 1, "R7.1 is marked open");
}

/// 09, the explicit terminal map read by KiCad itself: `U_Test` drawn in **New component** with a
/// signal unit and a ground unit, pads 5 and EP joined to GND through hidden passive pins stacked
/// under pin 3, IN configurable as SDA, placed unit by unit by the editor's own preview. IN and
/// OUT are joined by a label so no pin is left alone. KiCad's netlist must state the same two
/// nets Lince's sheet reader derives: U1.1 with U1.2, and U1.3 with U1.5 and U1.EP, the stacked
/// pins joined with no wire and no hidden pin joining a net of its own name.
#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn a_split_symbol_with_stacked_pads_partitions_as_kicad_derives() {
    use lince_ecad::kicad::component::ComponentDraft;
    let ok = |r: Result<String, String>| r.unwrap_or_else(|why| panic!("{why}"));
    let mut u = ComponentDraft::new("U_Test", "U").expect("a draft");
    u.draw_body("5.08", "7.62").expect("a body");
    u.add_pin("1", "IN", "input", "left").expect("IN");
    u.add_pin("2", "OUT", "output", "right").expect("OUT");
    u.add_pin("3", "GND", "power_in", "left").expect("GND");
    ok(u.set_unit("3", "2"));
    for (number, x, y, w, h) in [
        ("1", "-1.5", "-1", "0.6", "0.4"),
        ("2", "-1.5", "1", "0.6", "0.4"),
        ("3", "1.5", "1", "0.6", "0.4"),
        ("5", "1.5", "-1", "0.6", "0.4"),
        ("EP", "0", "0", "1.6", "2"),
    ] {
        u.add_pad(number, "smd", "rect", x, y, w, h, "").expect("a pad");
    }
    ok(u.join("5", "3"));
    ok(u.join("EP", "3"));
    ok(u.add_alternate("1", "SDA", "bidirectional"));
    let preview = u.preview("kicad-split").unwrap_or_else(|why| panic!("{why}"));
    let anchor = |n: &str| {
        preview
            .pins
            .iter()
            .find(|p| p.number == n)
            .map(|p| p.anchor)
            .unwrap_or_else(|| panic!("pin {n}"))
    };
    let file = "preview.kicad_sch".to_string();
    let mut files = BTreeMap::from([(
        file.clone(),
        Source::parse(&file, &preview.sheet).expect("the preview reparses"),
    )]);
    let mut ids = Identities::seeded("kicad-split");
    let labels: Vec<Edit> = ["1", "2"]
        .into_iter()
        .map(|n| Edit {
            file: file.clone(),
            target: Target::Root,
            change: Change::AddLabel {
                kind: LabelKind::Local,
                text: "S".into(),
                at: anchor(n),
                rotation_mdeg: 0,
                uuid: ids.next(),
            },
        })
        .collect();
    let staged = edit::apply(&mut files, &labels).expect("labels on IN and OUT");
    let graph = agrees_with_kicad("split", &staged.bytes[&file]);
    assert_eq!(graph.unwired_stacks.len(), 1);
    assert_eq!(graph.unwired_stacks[0].number, "3");
    let sheet = SheetFile::parse(&file, &staged.bytes[&file]).expect("reparses");
    // Preorder within one symbol does not order units with distinct UUIDs.
    let signal = graph.groups.iter().position(|pins| {
        pins.iter().map(|p| sheet.display(p)).collect::<BTreeSet<_>>()
            == set(&["U1.1", "U1.2"])
    }).expect("IN and OUT form the S net");
    assert_eq!(graph.names, BTreeMap::from([(signal, "S".to_owned())]));
    assert_eq!(
        graph.net_names,
        BTreeMap::from([(signal, BTreeSet::from(["/S".to_owned()]))])
    );
    let groups: BTreeSet<BTreeSet<String>> = graph
        .groups
        .iter()
        .map(|g| g.iter().map(|p| sheet.display(p)).collect())
        .collect();
    assert_eq!(
        groups,
        BTreeSet::from([set(&["U1.1", "U1.2"]), set(&["U1.3", "U1.5", "U1.EP"])])
    );
}

/// Line numbers count LF bytes before the offset, including in CRLF input.
/// Check every byte boundary, including those inside a multibyte character.
#[test]
fn board_locations_follow_the_current_bytes_after_rewrite_or_refusal() {
    use lince_ecad::kicad::sexpr::{Atom, Node};

    let check = |source: &Source| {
        let mut line = 1;
        for (offset, byte) in source.bytes().iter().enumerate() {
            assert_eq!(source.line_of(offset), line, "byte {offset}");
            line += usize::from(*byte == b'\n');
        }
        assert_eq!(source.line_of(source.bytes().len()), line);
        assert_eq!(source.line_of(usize::MAX), line);
        let at = source.child_named(0, "segment").unwrap();
        assert_eq!(source.where_is(at), format!("board.kicad_pcb:{line}"));
    };
    let input = format!(
        "(kicad_pcb\r\n(footprint \"Ω\"\n{}(pad \"1\"))\n{}(segment))",
        "\r\n".repeat(512),
        " ".repeat(767)
    );
    let mut source = Source::parse("board.kicad_pcb", input.as_bytes()).unwrap();
    check(&source);
    let old = source.clone();
    let part = source.child_named(0, "footprint").unwrap();
    assert!(source.splice(part, &Node::Atom(Atom::symbol(")"))).is_err());
    assert_eq!(source.bytes(), input.as_bytes());
    check(&source);
    let one = Source::parse("one", b"(footprint \"B\")").unwrap();
    source.splice(part, one.root()).unwrap();
    check(&source);
    check(&old);
    assert_eq!(source.line_of(usize::MAX), 3);
}
