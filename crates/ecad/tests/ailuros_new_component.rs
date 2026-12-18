//! Ailuros 09, **New component**: draw the symbol, number the pins, sketch pads on a measured
//! outline, enter package limits, map the terminals, preview the symbol on a new sheet and only
//! then accept the library edit.
//!
//! The test walks the editor's own calls in the order a builder presses them, then compares what
//! was accepted with answers obtained apart from the editor: the Record's `J1_Test` footprint
//! (`fixtures/J1_Test.kicad_mod`, copied from 09-components), the Record's symbol pins
//! (`fixtures/J1_Test.kicad_sym`) read through the independent bounded library reader, and pin
//! anchors worked out by hand from KiCad's symbol frame.
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::component::{
    ComponentDraft, LibraryFiles, LimitKind, library_contents, local_parts, terminal_line,
};
use lince_ecad::kicad::component::local_part as board_part;
use lince_ecad::kicad::edit;
use lince_ecad::kicad::footprint::FootprintFile;
use lince_ecad::kicad::library_table::{LibraryTable, TableKind};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::sheet;
use lince_ecad::kicad::symbol::SymbolLibrary;
use lince_ecad::library::{Manifest, Mapping, import};
use lince_ecad::{Land, Role};
use std::collections::BTreeMap;

const J1_FOOTPRINT: &str = include_str!("fixtures/J1_Test.kicad_mod");
const J1_SYMBOL: &str = include_str!("fixtures/J1_Test.kicad_sym");

fn mm(text: &str) -> i64 {
    lince_ecad::kicad::mm_to_nm(text, "test").unwrap_or_else(|why| panic!("{why}"))
}

/// A blank project's KiCad files, as `New project` seeds them, opened by name.
fn blank_project() -> BTreeMap<String, Source> {
    let mut ids = Identities::seeded("new-component-test");
    sheet::blank_files("divider", &mut ids)
        .unwrap_or_else(|why| panic!("{why}"))
        .into_iter()
        .map(|(name, bytes)| {
            let source = Source::parse(&name, &bytes).unwrap_or_else(|why| panic!("{why}"));
            (name, source)
        })
        .collect()
}

/// J1 drawn the way the Record describes it: three passive pins on the left of the body, a
/// square first pad and two round pads at 2.54 mm, 1.8 mm lands and 1 mm drills.
fn drawn_j1() -> ComponentDraft {
    let mut j1 = ComponentDraft::new("J1_Test", "J").expect("a plain name and prefix");
    // Three pins on one side need a body three pitches tall plus one.
    j1.add_pin("1", "VIN", "passive", "left").expect("first pin");
    let err = j1
        .add_pin("2", "SENSE", "passive", "left")
        .expect_err("the default body holds one pin a side");
    assert!(err.contains("draw a larger body first"), "{err}");
    j1.draw_body("5.08", "10.16").expect("two pitches by four");
    j1.add_pin("2", "SENSE", "passive", "left").expect("second pin");
    // A pin drawn with a number no pad carries is mapped onto its pad afterwards.
    j1.add_pin("10", "RET", "passive", "left").expect("third pin");
    j1
}

fn sketch_pads(j1: &mut ComponentDraft) {
    j1.add_pad("1", "thru_hole", "rect", "0", "0", "1.8", "1.8", "1")
        .expect("square first pad");
    j1.add_pad("2", "thru_hole", "circle", "0", "2.54", "1.8", "1.8", "1")
        .expect("round second pad");
    j1.add_pad("3", "thru_hole", "circle", "0", "5.08", "1.8", "1.8", "1")
        .expect("round third pad");
}

#[test]
fn new_component_is_drawn_previewed_and_accepted_as_the_records_j1() {
    let mut j1 = drawn_j1();

    // ---- refusals while drawing -------------------------------------------------------------
    for (width, height) in [("5", "10.16"), ("2.54", "10.16"), ("5.08", "7.62")] {
        assert!(
            j1.draw_body(width, height).is_err(),
            "{width} × {height} mm is off the pin grid or too small for three left pins"
        );
    }
    assert_eq!(j1.body, [mm("5.08"), mm("10.16")], "a refused body changes nothing");
    let err = j1
        .add_pin("4", "IO", "bidirectional", "right")
        .expect_err("a pin type with no terminal role");
    assert!(err.contains("no terminal role"), "{err}");
    assert!(j1.add_pin("1", "AGAIN", "passive", "right").is_err(), "a repeated number");
    assert!(j1.add_pin("4", "X", "passive", "middle").is_err(), "no such side");

    // ---- an unmeasured package is not accepted ----------------------------------------------
    sketch_pads(&mut j1);
    assert!(
        j1.findings().iter().any(|f| f.contains("not measured")),
        "{:?}",
        j1.findings()
    );
    j1.measure_outline("2.54", "7.62", "0", "2.54")
        .expect("the measured body");

    // ---- pads that would not work are refused ------------------------------------------------
    let touching = j1.add_pad("4", "thru_hole", "circle", "0", "1.27", "1.8", "1.8", "1");
    assert!(
        touching.as_ref().is_err_and(|e| e.contains("would touch pad")),
        "{touching:?}"
    );
    let ringless = j1.add_pad("4", "thru_hole", "circle", "0", "7.62", "1.8", "1.8", "1.8");
    assert!(
        ringless.as_ref().is_err_and(|e| e.contains("no copper ring")),
        "{ringless:?}"
    );
    let drilled = j1.add_pad("4", "smd", "rect", "0", "7.62", "1.8", "1.8", "1");
    assert!(
        drilled.as_ref().is_err_and(|e| e.contains("takes no drill")),
        "{drilled:?}"
    );
    let oval_circle = j1.add_pad("4", "thru_hole", "circle", "0", "7.62", "1.8", "1.2", "1");
    assert!(
        oval_circle.as_ref().is_err_and(|e| e.contains("one diameter")),
        "{oval_circle:?}"
    );
    assert_eq!(j1.pads.len(), 3, "no refused pad was kept");

    // ---- package limits with their units -----------------------------------------------------
    assert!(j1.set_limit(LimitKind::Power, "250").is_err(), "no unit");
    assert!(j1.set_limit(LimitKind::Power, "250 mV").is_err(), "the wrong unit");
    assert!(j1.set_limit(LimitKind::Current, "-1 A").is_err(), "not above zero");
    assert!(j1.set_limit(LimitKind::Temperature, "-300 °C").is_err(), "below absolute zero");
    j1.set_limit(LimitKind::Power, "250 mW").expect("a power limit");
    j1.set_limit(LimitKind::Voltage, "50 V").expect("a voltage limit");
    j1.set_limit(LimitKind::Current, "3 A").expect("a current limit");
    j1.set_limit(LimitKind::Temperature, "85 °C").expect("a temperature limit");
    let power = j1
        .limits
        .iter()
        .find(|l| l.kind == LimitKind::Power)
        .expect("kept");
    assert!((power.value - 0.25).abs() < 1e-12, "250 mW is 0.25 W");
    assert_eq!(power.text, "250 mW");

    // ---- the terminal map: an open pin and an open pad are findings with their lines ---------
    let map = j1.terminal_map();
    assert_eq!(map.open_pins, ["10"], "RET is drawn as pin 10, which no pad carries");
    assert_eq!(map.open_pads, ["3"], "and pad 3 has no pin yet");
    let findings = j1.findings();
    let footprint = j1.footprint_text();
    let pad3_line = footprint
        .lines()
        .position(|l| l.contains("(pad \"3\""))
        .expect("pad 3 is written")
        + 1;
    assert!(
        findings
            .iter()
            .any(|f| f.starts_with("pad 3 at line ") && f.contains(&format!("line {pad3_line} "))),
        "pad 3 is named with its own line {pad3_line}: {findings:?}"
    );
    assert!(
        findings.iter().any(|f| f.starts_with("pin 10 at line ")),
        "{findings:?}"
    );
    let mut files = LibraryFiles::resolve(None, None).expect("defaults");
    assert!(
        j1.edits(&files, &mut Identities::seeded("x")).is_err(),
        "a part with an open contact is not accepted"
    );
    let taken = j1.map("10", "2");
    assert!(
        taken.as_ref().is_err_and(|e| e.contains("already carries pin 2")),
        "one pin per pad: {taken:?}"
    );
    j1.map("10", "3").expect("RET lands on pad 3");
    assert_eq!(j1.terminal_map().open_pins, Vec::<String>::new());
    assert_eq!(j1.terminal_map().open_pads, Vec::<String>::new());
    assert_eq!(j1.findings(), Vec::<String>::new());

    // ---- the preview on a new sheet, against anchors worked out by hand ----------------------
    // Body 5.08 × 10.16 mm centred on the symbol origin, pins one 2.54 mm length outside its left
    // edge at y = 2.54, 0 and -2.54 mm (symbol y up). Placed at (50.8, 50.8) mm on a sheet, whose
    // y grows downwards, the connection points are (45.72, 48.26), (45.72, 50.8) and
    // (45.72, 53.34) mm, and the body spans x 48.26–53.34 mm, y 45.72–55.88 mm.
    let preview = j1.preview("divider").expect("the symbol places on a new sheet");
    assert_eq!(preview.lib_id, "Ailuros:J1_Test");
    assert_eq!(preview.reference, "J1");
    let anchors: Vec<(&str, &str, [i64; 2])> = preview
        .pins
        .iter()
        .map(|p| (p.number.as_str(), p.name.as_str(), p.anchor))
        .collect();
    assert_eq!(
        anchors,
        [
            ("1", "VIN", [mm("45.72"), mm("48.26")]),
            ("2", "SENSE", [mm("45.72"), mm("50.8")]),
            ("3", "RET", [mm("45.72"), mm("53.34")]),
        ]
    );
    assert!(preview.pins.iter().all(|p| p.pad.as_deref() == Some(p.number.as_str())));
    let [corner_a, corner_b] = preview.body[0];
    let xs = [corner_a[0].min(corner_b[0]), corner_a[0].max(corner_b[0])];
    let ys = [corner_a[1].min(corner_b[1]), corner_a[1].max(corner_b[1])];
    assert_eq!(xs, [mm("48.26"), mm("53.34")]);
    assert_eq!(ys, [mm("45.72"), mm("55.88")]);
    assert!(preview.shorted.is_empty(), "no two pins share an anchor");

    // ---- accept into the blank project's library ---------------------------------------------
    let mut project = blank_project();
    files = LibraryFiles::resolve(
        Some(project["sym-lib-table"].bytes()),
        Some(project["fp-lib-table"].bytes()),
    )
    .expect("the blank tables register Ailuros");
    assert_eq!(files.symbols, "Ailuros.kicad_sym");
    assert_eq!(files.footprints, "Ailuros.pretty");
    assert!(!files.register_symbols && !files.register_footprints);
    let before = project.clone();
    let edits = j1
        .edits(&files, &mut Identities::seeded("accept"))
        .expect("no finding stands");
    assert_eq!(edits.len(), 2, "the tables already name the library");
    let staged = edit::apply(&mut project, &edits).expect("the library edit stages");
    assert_eq!(
        staged.bytes.keys().cloned().collect::<Vec<_>>(),
        ["Ailuros.kicad_sym", "Ailuros.pretty/J1_Test.kicad_mod"]
    );

    // The footprint, pad for pad, against the Record's own J1_Test.
    let record = FootprintFile::parse("J1_Test.kicad_mod", J1_FOOTPRINT.as_bytes())
        .expect("the Record's footprint reads");
    let authored = FootprintFile::parse(
        "Ailuros.pretty/J1_Test.kicad_mod",
        &staged.bytes["Ailuros.pretty/J1_Test.kicad_mod"],
    )
    .expect("the accepted footprint reads");
    assert_eq!(authored.footprint().name, record.footprint().name);
    assert_eq!(authored.footprint().attr, record.footprint().attr);
    let pads = |f: &FootprintFile| {
        f.footprint()
            .pads
            .iter()
            .map(|p| {
                (
                    p.number.clone(),
                    p.kind,
                    p.shape.clone(),
                    p.at,
                    p.size,
                    p.drill,
                    p.layers.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pads(&authored), pads(&record), "numbering, shapes, sizes, drills, layers");

    // The Record's symbol with an independently written one-to-one map imports against the
    // accepted footprint through the bounded reader, with the Record's lands and drills.
    let manifest = Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "J1_Test".into(),
        footprint: "J1_Test".into(),
        license: "CC-BY-4.0".into(),
        mappings: (1..=3)
            .map(|n| {
                let n_text = n.to_string();
                Mapping::one_to_one(n, &n_text, &n_text, Role::Passive, true, None)
            })
            .collect(),
    };
    let footprint_text = String::from_utf8(staged.bytes["Ailuros.pretty/J1_Test.kicad_mod"].clone())
        .expect("UTF-8");
    let part = import(&manifest, J1_SYMBOL, &footprint_text).expect("the part imports");
    assert_eq!(part.terminals[&1].land(), Land::Rect { size: [mm("1.8"), mm("1.8")] });
    assert_eq!(part.terminals[&2].land(), Land::Circle { diameter: mm("1.8") });
    assert_eq!(part.terminals[&3].land(), Land::Circle { diameter: mm("1.8") });
    assert!(part.terminals.values().all(|t| t.drill == mm("1")));
    assert_eq!(part.terminals[&3].offset, [0, mm("5.08")]);

    // The symbol keeps the Record's numbers and names, names its footprint and carries the limits.
    let library = SymbolLibrary::parse("Ailuros.kicad_sym", &staged.bytes["Ailuros.kicad_sym"])
        .expect("the accepted library reads");
    let symbol = library.symbol("J1_Test").expect("J1_Test is in the library");
    let record_pins: Vec<(String, String)> = {
        let record = SymbolLibrary::parse("J1_Test.kicad_sym", J1_SYMBOL.as_bytes())
            .expect("the Record's symbol reads");
        record.symbols()[0]
            .pins
            .iter()
            .map(|p| (p.number.clone(), p.name.clone()))
            .collect()
    };
    let accepted_pins: Vec<(String, String)> = symbol
        .pins
        .iter()
        .map(|p| (p.number.clone(), p.name.clone()))
        .collect();
    assert_eq!(accepted_pins, record_pins);
    let property = |key: &str| symbol.property(key).map(|p| (p.value.as_str(), p.hidden));
    assert_eq!(property("Footprint"), Some(("Ailuros:J1_Test", true)));
    assert_eq!(property("Limit Power"), Some(("250 mW", true)));
    assert_eq!(property("Limit Voltage"), Some(("50 V", true)));
    assert_eq!(property("Limit Current"), Some(("3 A", true)));
    assert_eq!(property("Limit Temperature"), Some(("85 °C", true)));

    // ---- reopen: the library lists what was accepted, and a second J1_Test is refused --------
    let reopened: BTreeMap<String, Vec<u8>> = project
        .iter()
        .map(|(name, source)| (name.clone(), source.bytes().to_vec()))
        .collect();
    let listed = library_contents(&reopened);
    assert!(listed.contains(&(
        "Ailuros.kicad_sym".to_string(),
        "symbol J1_Test (3 pins)".to_string()
    )));
    assert!(listed.contains(&(
        "Ailuros.pretty/J1_Test.kicad_mod".to_string(),
        "footprint J1_Test (3 pads)".to_string()
    )));
    let unchanged = project.clone();
    let again = j1
        .edits(&files, &mut Identities::seeded("again"))
        .expect("the draft itself is still whole");
    assert!(edit::apply(&mut project, &again).is_err(), "an existing part keeps its identity");
    assert_eq!(
        project.keys().collect::<Vec<_>>(),
        unchanged.keys().collect::<Vec<_>>(),
        "a refused change set writes nothing"
    );
    assert!(
        before
            .iter()
            .all(|(name, source)| project[name].bytes() == source.bytes()
                || name == "Ailuros.kicad_sym"),
        "only the library changed"
    );
}

/// A project with no circuit yet: accepting the first component creates the library, its
/// footprint folder and both tables registering the nickname.
#[test]
fn the_first_component_of_a_project_without_a_circuit_creates_its_library() {
    let mut j1 = drawn_j1();
    j1.map("10", "3").expect_err("pad 3 is not sketched yet");
    sketch_pads(&mut j1);
    j1.map("10", "3").expect("RET lands on pad 3");
    j1.measure_outline("2.54", "7.62", "0", "2.54").expect("measured");
    j1.preview("bare").expect("previewed");
    let files = LibraryFiles::resolve(None, None).expect("defaults");
    assert!(files.register_symbols && files.register_footprints);
    let mut project: BTreeMap<String, Source> = BTreeMap::new();
    let edits = j1
        .edits(&files, &mut Identities::seeded("first"))
        .expect("accepted");
    let staged = edit::apply(&mut project, &edits).expect("the library is created");
    assert_eq!(
        staged.bytes.keys().cloned().collect::<Vec<_>>(),
        [
            "Ailuros.kicad_sym",
            "Ailuros.pretty/J1_Test.kicad_mod",
            "fp-lib-table",
            "sym-lib-table"
        ]
    );
    for kind in [TableKind::Symbol, TableKind::Footprint] {
        let table = LibraryTable::parse(kind.file(), &staged.bytes[kind.file()]).expect("reads");
        assert_eq!(
            table.entry("Ailuros").map(|e| e.uri.as_str()),
            Some(kind.ailuros_uri())
        );
    }
    let resolved = LibraryFiles::resolve(
        Some(&staged.bytes["sym-lib-table"]),
        Some(&staged.bytes["fp-lib-table"]),
    )
    .expect("the new tables resolve");
    assert_eq!(resolved.footprint_file("J1_Test"), "Ailuros.pretty/J1_Test.kicad_mod");
    assert!(!resolved.register_symbols && !resolved.register_footprints);

    // A table that already sends the nickname elsewhere is refused, not redirected.
    let elsewhere = br#"(fp_lib_table (version 7)
  (lib (name "Ailuros") (type "KiCad") (uri "${KIPRJMOD}/Other.pretty") (options "") (descr "")))
"#;
    let mut redirected: BTreeMap<String, Source> = BTreeMap::from([(
        "fp-lib-table".to_string(),
        Source::parse("fp-lib-table", elsewhere).expect("parses"),
    )]);
    let register = edit::Edit {
        file: "fp-lib-table".into(),
        target: edit::Target::Root,
        change: edit::Change::RegisterLibrary {
            kind: TableKind::Footprint,
        },
    };
    let err = edit::apply(&mut redirected, &[register]).expect_err("no redirection");
    assert!(err.contains("refusing to redirect"), "{err}");
}

/// `local_part` (Verification, 09): J1 authored in **New component** with its square first pad
/// and two round pads, accepted into a blank project, and reopened from the project's own bytes
/// with no supplier library. Numbering, sizes and drills are read back as the editor lists them
/// and compared with the Record's own `J1_Test.kicad_mod` through the bounded reader. KiCad's
/// independent read of the same footprint is `kicad_reference::j1_reads_back_in_kicad_as_lince_imports_it`.
/// A contact introduced afterwards with no pin keeps the part off any board, with a finding that
/// names the pad and its line.
#[test]
fn local_part() {
    let mut j1 = ComponentDraft::new("J1_Test", "J").expect("a plain name and prefix");
    j1.draw_body("5.08", "10.16").expect("room for three left pins");
    for (number, name) in [("1", "VIN"), ("2", "SENSE"), ("3", "RET")] {
        j1.add_pin(number, name, "passive", "left").expect("a pin");
    }
    sketch_pads(&mut j1);
    j1.measure_outline("2.54", "7.62", "0", "2.54")
        .expect("the measured body");
    assert_eq!(j1.findings(), Vec::<String>::new());

    let mut project = blank_project();
    let files = LibraryFiles::resolve(
        Some(project["sym-lib-table"].bytes()),
        Some(project["fp-lib-table"].bytes()),
    )
    .expect("the blank tables register Ailuros");
    let edits = j1
        .edits(&files, &mut Identities::seeded("local-part"))
        .expect("no finding stands");
    edit::apply(&mut project, &edits).expect("the library edit stages");

    // Reopen: nothing but the project's own bytes. No supplier library exists anywhere.
    let mut reopened: BTreeMap<String, Vec<u8>> = project
        .iter()
        .map(|(name, source)| (name.clone(), source.bytes().to_vec()))
        .collect();
    let expected = [
        "pin 1 → pad 1: rect 1.8 × 1.8 mm, drill 1 mm",
        "pin 2 → pad 2: circle 1.8 mm, drill 1 mm",
        "pin 3 → pad 3: circle 1.8 mm, drill 1 mm",
    ];
    let listed = local_parts(&reopened);
    assert_eq!(listed.len(), 1, "the blank project's library holds J1 alone");
    let (name, part) = &listed[0];
    assert_eq!(name, "J1_Test");
    let part = part.as_ref().unwrap_or_else(|why| panic!("{why}"));
    let lines: Vec<String> = part.terminals.values().map(terminal_line).collect();
    assert_eq!(lines, expected);

    // The same numbering, sizes and drills from the Record's footprint, read apart from the
    // editor through the bounded reader.
    let manifest = Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "J1_Test".into(),
        footprint: "J1_Test".into(),
        license: "CC-BY-4.0".into(),
        mappings: (1..=3)
            .map(|n| {
                let n_text = n.to_string();
                Mapping::one_to_one(n, &n_text, &n_text, Role::Passive, true, None)
            })
            .collect(),
    };
    let record = import(&manifest, J1_SYMBOL, J1_FOOTPRINT).expect("the Record's J1 imports");
    let record_lines: Vec<String> = record.terminals.values().map(terminal_line).collect();
    assert_eq!(record_lines, expected);
    assert_eq!(part.terminals[&3].offset, [0, mm("5.08")]);

    // Only the project's own libraries are read: a supplier nickname is refused, not looked for.
    let supplier = board_part(&reopened, "Supplier:J1_Test", "Supplier:J1_Test")
        .expect_err("no supplier library is consulted");
    assert!(
        supplier.contains("only the project's own libraries are read"),
        "{supplier}"
    );

    // An unmapped contact: pad 4 added to the accepted footprint, as an edit in KiCad would.
    let footprint = "Ailuros.pretty/J1_Test.kicad_mod";
    let mut text = String::from_utf8(reopened[footprint].clone()).expect("UTF-8");
    let close = text.trim_end().rfind(')').expect("the footprint closes");
    text.insert_str(
        close,
        "\n  (pad \"4\" thru_hole circle (at 0 7.62) (size 1.8 1.8) (drill 1) (layers \"*.Cu\" \"*.Mask\"))",
    );
    let line = text
        .lines()
        .position(|l| l.contains("(pad \"4\""))
        .expect("pad 4 is written")
        + 1;
    reopened.insert(footprint.to_string(), text.into_bytes());
    let refused = board_part(&reopened, "Ailuros:J1_Test", "Ailuros:J1_Test")
        .expect_err("an open contact never reaches a board");
    assert_eq!(
        refused,
        format!(
            "J1_Test cannot be placed on a board: pad 4 at line {line} column 3 of {footprint} \
             has no symbol pin"
        )
    );
    let listed = local_parts(&reopened);
    assert_eq!(listed[0].1.as_ref().err(), Some(&refused), "the editor lists the same finding");
}

/// 09, the second box of "Turn the parts catalogue into a working library": the package body
/// from 04 is aligned on the land pattern and space is reserved to place and remove the part.
/// The body is a plate 7.62 mm wide, 2.54 mm deep and 8.5 mm tall, centred on its own origin as
/// 04 extrudes a sketch; every expected edge, courtyard corner and height below is worked out by
/// hand from J1's measured outline (2.54 × 7.62 mm centred at (0, 2.54)) and its lands.
#[test]
fn the_body_is_aligned_on_the_measured_outline_and_space_is_reserved_around_it() {
    let mut j1 = ComponentDraft::new("J1_Test", "J").expect("a plain name and prefix");
    j1.draw_body("5.08", "10.16").expect("room for three left pins");
    for (number, name) in [("1", "VIN"), ("2", "SENSE"), ("3", "RET")] {
        j1.add_pin(number, name, "passive", "left").expect("a pin");
    }
    sketch_pads(&mut j1);
    j1.measure_outline("2.54", "7.62", "0", "2.54")
        .expect("the measured body");
    assert_eq!(
        j1.dimensions(),
        "1 rect 1.8 × 1.8 mm at (0, 0), 2 circle 1.8 × 1.8 mm at (0, 2.54), \
         3 circle 1.8 × 1.8 mm at (0, 5.08) · pitch 1→2 2.54 mm, 2→3 2.54 mm · \
         lands span 1.8 × 6.88 mm"
    );

    // Nothing to align before a body is linked, and a linked body must be aligned.
    let body = Some([
        [mm("-3.81"), mm("3.81")],
        [mm("-1.27"), mm("1.27")],
        [0, mm("8.5")],
    ]);
    let err = j1
        .align_body(body, "0", "2.54", "0", "0")
        .expect_err("no solid is linked");
    assert!(err.contains("Link solid"), "{err}");
    j1.link_solid("mechanical/j1-body.json").expect("a 04 part");
    assert_eq!(
        j1.findings(),
        vec![
            "the body mechanical/j1-body.json is linked but not aligned on the footprint: enter \
             its place and turn and press Align body"
                .to_string()
        ]
    );

    // Unturned, the 7.62 mm width lies across the 2.54 mm outline: every edge is off.
    j1.align_body(body, "0", "2.54", "0", "0").expect("a pose");
    let findings = j1.findings();
    assert_eq!(findings.len(), 4, "{findings:?}");
    assert_eq!(
        findings[0],
        "the aligned body's left edge is at -3.81 mm and the measured outline's at -1.27 mm, \
         2.54 mm apart (more than 0.25 mm): move or turn it with Align body"
    );
    assert!(findings[1].starts_with("the aligned body's top edge is at 1.27 mm"));

    // A turn that is not a quarter turn is refused and keeps the pose.
    let err = j1
        .align_body(body, "0", "2.54", "0", "45")
        .expect_err("45 degrees");
    assert!(err.contains("0, 90, 180 or 270"), "{err}");

    // Turned a quarter, it covers the outline exactly; sunk 1 mm, it is said to sink.
    j1.align_body(body, "0", "2.54", "-1", "90").expect("a pose");
    assert_eq!(
        j1.findings(),
        vec!["the aligned body sinks 1 mm into the board: raise it with Body Z".to_string()]
    );
    j1.align_body(body, "0", "2.54", "0", "90").expect("a pose");
    assert_eq!(j1.findings(), Vec::<String>::new());

    // The removal height must clear the body's 8.5 mm top.
    assert!(j1.reserve_space("6", "12").is_err(), "a clearance above 5 mm");
    assert!(j1.reserve_space("0.25", "0").is_err(), "no height kept free");
    j1.reserve_space("0.25", "5").expect("a reserve");
    assert_eq!(
        j1.findings(),
        vec![
            "the 5 mm kept free above the board is lower than the body's top at 8.5 mm: the part \
             cannot be lifted out; reserve at least its height"
                .to_string()
        ]
    );
    j1.reserve_space("0.25", "12").expect("a reserve");
    assert_eq!(j1.findings(), Vec::<String>::new());

    // Lands x ±0.9, y -0.9 to 5.98; outline and body x ±1.27, y -1.27 to 6.35; 0.25 mm outside.
    assert_eq!(
        j1.courtyard(),
        Some([[mm("-1.52"), mm("-1.52")], [mm("1.52"), mm("6.6")]])
    );
    let footprint = j1.footprint_text();
    assert!(
        footprint.contains(
            "(fp_rect (start -1.52 -1.52) (end 1.52 6.6)\n    (stroke (width 0.05) (type default)) \
             (fill no) (layer \"F.CrtYd\"))"
        ),
        "{footprint}"
    );
    assert!(
        footprint.contains("(property \"Ailuros Body Pose\" \"x 0 y 2.54 z 0 mm, turn 90\""),
        "{footprint}"
    );
    assert!(footprint.contains("(property \"Ailuros Removal\" \"12 mm\""), "{footprint}");
    assert!(!footprint.contains("(model"), "a 04 part is no KiCad model");
    assert!(j1.dimensions().ends_with(
        "body mechanical/j1-body.json turned 90° over (-1.27, -1.27)–(1.27, 6.35) mm, 0 to 8.5 mm \
         above the board · courtyard (-1.52, -1.52)–(1.52, 6.6) mm with 0.25 mm clearance, 12 mm \
         kept free above"
    ));
    // The KiCad codec and the independent bounded reader both take the written footprint.
    FootprintFile::parse("J1_Test.kicad_mod", footprint.as_bytes())
        .unwrap_or_else(|why| panic!("{why}"));
    let symbol_only = import(&j1.manifest(), J1_SYMBOL, &footprint);
    assert!(symbol_only.is_ok(), "{symbol_only:?}");

    // A STEP body is not measured: linking it starts unaligned, and its pose is KiCad's model
    // pose, y up.
    j1.link_solid("mechanical/case.step").expect("a STEP file");
    assert!(j1.findings()[0].contains("not aligned"));
    j1.align_body(None, "0", "2.54", "0", "90").expect("a pose");
    assert_eq!(j1.findings(), Vec::<String>::new());
    let footprint = j1.footprint_text();
    assert!(
        footprint.contains(
            "(offset (xyz 0 -2.54 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90)))"
        ),
        "{footprint}"
    );
    assert!(!footprint.contains("Ailuros Body Pose"));
    assert!(j1.dimensions().contains(
        "body mechanical/case.step turned 90° at (0, 2.54, 0) mm as entered; Lince does not \
         measure a STEP file"
    ));
}
