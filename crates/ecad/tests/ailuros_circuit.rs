//! Ailuros 10: the project's sheet read as the intended graph, a bench's conductive groups read
//! as the actual one, and the two compared by persistent pin identity.
//!
//! The sheet is the reference package's `electronics/divider.kicad_sch` (10-schematics: J1, R1
//! and R2 on the nets VIN, SENSE and RET). The actual groups are written here by hand, as the
//! bench states them, so nothing below is derived from the sheet it is compared with.
use lince_ecad::kicad::circuit::{ProjectSheet, Projection, compare};
use lince_ecad::kicad::edit;
use lince_ecad::kicad::sexpr::Source;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::PathBuf;

/// Every `electronics/` member of the reference package, by its name inside the KiCad project.
fn electronics() -> BTreeMap<String, Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros");
    let file =
        std::fs::File::open(&path).unwrap_or_else(|why| panic!("open {}: {why}", path.display()));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|why| panic!("{why}"));
    let names: Vec<String> = archive
        .file_names()
        .map(|name| name.expect("member name").into_owned())
        .collect();
    let mut out = BTreeMap::new();
    for name in names {
        let Some(inside) = name.strip_prefix("electronics/") else {
            continue;
        };
        let mut bytes = Vec::new();
        archive
            .by_name(&name)
            .unwrap_or_else(|why| panic!("{name}: {why}"))
            .read_to_end(&mut bytes)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        out.insert(inside.to_owned(), bytes);
    }
    out
}

fn labels(texts: &[&str]) -> BTreeSet<String> {
    texts.iter().map(|t| t.to_string()).collect()
}

#[test]
fn the_sheet_and_the_bench_are_compared_by_pin_identity() {
    let sheet = ProjectSheet::read(&electronics()).expect("the divider sheet reads");
    assert_eq!(sheet.root(), "divider.kicad_sch", "named by divider.kicad_pro");
    assert_eq!(
        sheet.net_names(),
        labels(&["VIN", "SENSE", "RET"]),
        "the sheet's actual net names are its three labels"
    );

    // Every terminal answers to the name a builder reads it by, and back.
    for name in ["J1.1", "J1.2", "J1.3", "R1.1", "R1.2", "R2.1", "R2.2"] {
        let pin = sheet.terminal(name).expect("a terminal of the sheet");
        assert_eq!(sheet.label(pin).as_deref(), Some(name));
    }
    assert!(sheet.terminal("R3.1").is_err());

    // Wired as drawn: no divergence at all.
    let right = [
        labels(&["J1.1", "R1.1"]),
        labels(&["J1.2", "R1.2", "R2.1"]),
        labels(&["J1.3", "R2.2"]),
    ];
    let realized = sheet.realized(&right);
    assert!(realized.unknown.is_empty());
    assert_eq!(compare(&sheet.intended(), &realized.groups), vec![]);

    // W1 moved: SENSE and RET share one strip, R1.2 sits in no hole, and a lead the sheet does
    // not have is named rather than dropped.
    let wrong = [
        labels(&["J1.1", "R1.1"]),
        labels(&["J1.2", "R2.1", "J1.3", "R2.2", "W9.1"]),
    ];
    let realized = sheet.realized(&wrong);
    assert_eq!(realized.unknown, vec!["the sheet has no terminal W9.1".to_owned()]);
    let found = compare(&sheet.intended(), &realized.groups);
    let by_name: BTreeMap<String, _> = found
        .iter()
        .map(|d| (sheet.label(&d.pin).expect("a symbol pin"), d))
        .collect();
    let names = |pins: &BTreeSet<_>| -> BTreeSet<String> {
        pins.iter().filter_map(|p| sheet.label(p)).collect()
    };
    assert_eq!(
        by_name.keys().cloned().collect::<BTreeSet<_>>(),
        labels(&["J1.2", "J1.3", "R1.2", "R2.1", "R2.2"]),
        "VIN agrees and is not reported"
    );
    let r12 = by_name["R1.2"];
    assert!(!r12.seated, "R1.2 is in no hole");
    assert_eq!(names(&r12.left), labels(&["J1.2", "R2.1"]));
    assert!(r12.joined.is_empty());
    let j12 = by_name["J1.2"];
    assert!(j12.seated);
    assert_eq!(names(&j12.joined), labels(&["J1.3", "R2.2"]), "the short to RET");
    assert_eq!(names(&j12.left), labels(&["R1.2"]));
    let j13 = by_name["J1.3"];
    assert_eq!(names(&j13.joined), labels(&["J1.2", "R2.1"]));
    assert!(j13.left.is_empty());
}

#[test]
fn a_project_with_no_sheet_or_two_roots_is_refused_by_name() {
    assert!(
        ProjectSheet::read(&BTreeMap::new())
            .expect_err("no sheet")
            .contains("no sheet")
    );
    let mut files = electronics();
    files.remove("divider.kicad_pro");
    let sheet = files["divider.kicad_sch"].clone();
    files.insert("copy.kicad_sch".into(), sheet);
    assert!(
        ProjectSheet::read(&files)
            .expect_err("two unplaced sheets")
            .contains("more than one sheet")
    );
}

/// The projection's nets as `REF.PIN` sets by net name, read back through its own instances and
/// parts: what a board, prototype or wiring reader of the [`lince_ecad::Document`] sees.
fn projected_nets(p: &Projection) -> BTreeMap<String, BTreeSet<String>> {
    let design = p.document.design();
    design
        .nets
        .values()
        .map(|net| {
            let pins = net
                .pins
                .iter()
                .map(|pin| {
                    let placed = &design.instances[&pin.instance];
                    let terminal = &design.parts[&placed.part].terminals[&pin.terminal];
                    format!("{}.{}", placed.label, terminal.pin)
                })
                .collect();
            (net.name.clone(), pins)
        })
        .collect()
}

/// The sheet's own groups as `REF.PIN` sets by net name.
fn sheet_nets(sheet: &ProjectSheet) -> BTreeMap<String, BTreeSet<String>> {
    let graph = sheet.graph();
    graph
        .groups
        .iter()
        .enumerate()
        .map(|(i, group)| {
            let name = graph.net_names[&i].iter().next().expect("named").clone();
            let pins = group
                .iter()
                .map(|p| sheet.label(p).expect("a part terminal"))
                .collect();
            (name, pins)
        })
        .collect()
}

/// The Divider's sheet, projected as a `Document`, has exactly the sheet's nets and terminals:
/// J1, R1 and R2 imported from the project's own `Ailuros.kicad_sym` and `Ailuros.pretty`, every
/// terminal mapped to the pad of its number, and each projected pin naming the sheet pin it came
/// from. Detaching the SENSE wire at J1.2 through the KiCad writer changes the projection the
/// same way it changes the sheet: J1.2 leaves SENSE and belongs to no net.
#[test]
fn the_sheet_projects_as_a_document_and_follows_a_kicad_edit() {
    let mut files = electronics();
    let sheet = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));
    let projection = sheet
        .project(&files, 1)
        .unwrap_or_else(|why| panic!("{why}"));
    let design = projection.document.design();
    for label in ["R1", "R2"] {
        let placed = design.instances.values().find(|i| i.label == label).unwrap();
        assert_eq!(placed.value(), Some("1k"));
        assert_eq!(placed.property("Footprint"), Some("Ailuros:R_Test"));
    }

    let expected = BTreeMap::from([
        ("VIN".to_string(), labels(&["J1.1", "R1.1"])),
        ("SENSE".to_string(), labels(&["J1.2", "R1.2", "R2.1"])),
        ("RET".to_string(), labels(&["J1.3", "R2.2"])),
    ]);
    assert_eq!(sheet_nets(&sheet), expected);
    assert_eq!(projected_nets(&projection), expected);
    assert_eq!(design.instances.len(), 3, "J1, R1 and R2");
    assert_eq!(design.parts.len(), 2, "J1_Test and R_Test, R1 and R2 share theirs");

    // Every sheet terminal has exactly one projected pin and back, and the labels agree.
    let terminals: BTreeSet<String> = projection
        .pins
        .keys()
        .map(|p| sheet.label(p).expect("a part terminal"))
        .collect();
    assert_eq!(
        terminals,
        labels(&["J1.1", "J1.2", "J1.3", "R1.1", "R1.2", "R2.1", "R2.2"])
    );
    for (sheet_pin, pin) in &projection.pins {
        assert_eq!(projection.terminals.get(pin), Some(sheet_pin));
        let placed = &design.instances[&pin.instance];
        let terminal = &design.parts[&placed.part].terminals[&pin.terminal];
        assert_eq!(terminal.pin, sheet_pin.number);
        assert_eq!(
            sheet.terminal(&format!("{}.{}", placed.label, terminal.pin)),
            Ok(sheet_pin)
        );
    }

    // The same footprint pads the project library states: J1's first pad square, all 1.8 mm.
    let j1 = design
        .instances
        .values()
        .find(|i| i.label == "J1")
        .expect("J1 is projected");
    let first = design.parts[&j1.part]
        .terminals
        .values()
        .find(|t| t.pin == "1")
        .expect("J1.1");
    assert_eq!(first.pad, "1");
    assert_eq!(first.diameter(), 1_800_000);

    // An edit through the KiCad writer: the SENSE wire from J1.2 goes.
    let mut sources = BTreeMap::from([(
        "divider.kicad_sch".to_string(),
        Source::parse("divider.kicad_sch", &files["divider.kicad_sch"])
            .unwrap_or_else(|why| panic!("{why}")),
    )]);
    let staged = edit::apply(
        &mut sources,
        &[edit::Edit {
            file: "divider.kicad_sch".into(),
            target: edit::Target::Wire {
                uuid: "69c3be68-1077-4bed-8a38-71f5def26b81".into(),
            },
            change: edit::Change::RemoveWire,
        }],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert!(staged.bytes.contains_key("divider.kicad_sch"));
    files.extend(staged.bytes);

    let edited = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));
    let reprojected = edited
        .project(&files, 1)
        .unwrap_or_else(|why| panic!("{why}"));
    let after = BTreeMap::from([
        ("VIN".to_string(), labels(&["J1.1", "R1.1"])),
        ("SENSE".to_string(), labels(&["R1.2", "R2.1"])),
        ("RET".to_string(), labels(&["J1.3", "R2.2"])),
    ]);
    assert_eq!(sheet_nets(&edited), after);
    assert_eq!(projected_nets(&reprojected), after, "the projection follows the sheet");
    assert_eq!(
        reprojected.document.design().instances.len(),
        3,
        "J1 stays an occurrence; only its pin 2 left the net"
    );
}

/// A symbol whose footprint the project's tables cannot name is refused by reference, and the
/// projection is never made partly.
#[test]
fn a_symbol_with_no_reachable_footprint_is_refused_by_name() {
    let mut files = electronics();
    files.remove("fp-lib-table");
    let sheet = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));
    let err = sheet.project(&files, 1).expect_err("no footprint table");
    assert_eq!(err, "J1: the project has no fp-lib-table");
}

/// Board use, 09 `local_part`: a contact added to the project's J1 footprint with no pin keeps
/// the whole circuit from projecting onto a board, and the refusal names the occurrence, the pad
/// and its line. Removing the contact again projects as before.
#[test]
fn an_unmapped_contact_keeps_the_part_off_the_board() {
    let mut files = electronics();
    let footprint = "Ailuros.pretty/J1_Test.kicad_mod";
    let original = files[footprint].clone();
    let mut text = String::from_utf8(original.clone()).expect("UTF-8");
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
    files.insert(footprint.to_string(), text.into_bytes());
    let sheet = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));
    let refused = sheet.project(&files, 1).expect_err("an open contact");
    assert_eq!(
        refused,
        format!(
            "J1: J1_Test cannot be placed on a board: pad 4 at line {line} column 3 of \
             {footprint} has no symbol pin"
        )
    );

    files.insert(footprint.to_string(), original);
    let sheet = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));
    assert!(sheet.project(&files, 1).is_ok(), "the mapped J1 projects again");
}
