//! The project's KiCad sheet as the ECAD [`Document`](lince_ecad::Document) a protoboard
//! (`prototype::Prototype`) is built over ([`ProjectSheet::project`]): every instance answers to
//! the sheet path and symbol a sheet selection carries, and to the reference a bench contact row
//! names, and the document's nets join the sheet's own terminal groups.
//!
//! The sheet is the reference package's `electronics/divider.kicad_sch` (J1, R1 and R2 on VIN,
//! SENSE and RET) and its bench map `bench/contacts.csv`. The expected groups are the sheet
//! graph's, read by the sheet reader; the expected symbol UUIDs are the package's own
//! (`9a510d2b-…-000000000002` to `…04`, Divider.lingua).
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::sheet::PinId;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::PathBuf;

/// Every `electronics/` member of the reference package, and its bench contact table.
fn package() -> (BTreeMap<String, Vec<u8>>, String) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros");
    let file =
        std::fs::File::open(&path).unwrap_or_else(|why| panic!("open {}: {why}", path.display()));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|why| panic!("{why}"));
    let names: Vec<String> = archive
        .file_names()
        .map(|name| name.expect("member name").into_owned())
        .collect();
    let mut files = BTreeMap::new();
    let mut contacts = String::new();
    for name in names {
        let mut bytes = Vec::new();
        archive
            .by_name(&name)
            .unwrap_or_else(|why| panic!("{name}: {why}"))
            .read_to_end(&mut bytes)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        if name == "bench/contacts.csv" {
            contacts = String::from_utf8(bytes).expect("the contact table is text");
        } else if let Some(inside) = name.strip_prefix("electronics/") {
            files.insert(inside.to_owned(), bytes);
        }
    }
    (files, contacts)
}

const ROOT: &str = "/";
const J1: &str = "9a510d2b-744a-40a6-aaeb-000000000002";
const R1: &str = "9a510d2b-744a-40a6-aaeb-000000000003";
const R2: &str = "9a510d2b-744a-40a6-aaeb-000000000004";

#[test]
fn the_divider_sheet_projects_to_a_document_with_its_own_groups_and_identities() {
    let (files, contacts) = package();
    let sheet = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));
    let projected = sheet.project(&files, 1).unwrap_or_else(|why| panic!("{why}"));

    // The document's nets join exactly the sheet's terminal groups.
    assert_eq!(projected.sheet_groups(), sheet.graph().groups);
    assert_eq!(projected.document.design().nets.len(), 3);
    let at = |symbol: &str, number: &str| PinId {
        path: ROOT.to_owned(),
        symbol: symbol.to_owned(),
        number: number.to_owned(),
    };
    let sense: BTreeSet<PinId> = [at(J1, "2"), at(R1, "2"), at(R2, "1")].into();
    assert!(projected.sheet_groups().contains(&sense), "SENSE joins J1.2, R1.2 and R2.1");

    // Each instance answers to the sheet path and symbol a sheet selection carries, and to the
    // reference a bench row names; the two agree.
    for (reference, symbol) in [("J1", J1), ("R1", R1), ("R2", R2)] {
        let id = projected
            .instance(ROOT, symbol)
            .unwrap_or_else(|| panic!("{reference} answers to its symbol"));
        assert_eq!(projected.instance_named(reference), Some(id));
        let occurrence = &projected.occurrences[&id];
        assert_eq!(occurrence.reference, reference);
        assert_eq!(occurrence.sheet_path, ROOT);
        assert_eq!(occurrence.symbols, BTreeSet::from([symbol.to_owned()]));
        assert_eq!(
            projected.document.design().instances[&id].label,
            reference,
            "the document instance is labelled with the same reference"
        );
    }
    assert_eq!(projected.instance(ROOT, "no-such-symbol"), None);
    assert_eq!(projected.instance("/elsewhere", J1), None);
    assert_eq!(projected.instance_named("R9"), None);

    // Every component lead of the bench map lands on a projected pin, and that pin answers back
    // to the sheet pin of the same reference and number; the jumpers W1 and W2 are no part.
    let mut leads = 0;
    for row in contacts.lines().skip(1) {
        let [part, pin, _socket] = row.split(',').collect::<Vec<_>>()[..] else {
            panic!("{row:?} is part,pin,socket");
        };
        let Some(projected_pin) = projected.pin_named(part, pin) else {
            assert!(part.starts_with('W'), "{part}.{pin} is a lead of the sheet");
            continue;
        };
        let back = &projected.terminals[&projected_pin];
        assert_eq!(sheet.label(back).as_deref(), Some(format!("{part}.{pin}").as_str()));
        leads += 1;
    }
    assert_eq!(leads, 7, "J1's three leads and two for each resistor");
}
