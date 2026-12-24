//! Ailuros 02, "rename a part on the sheet" (routed from Project, 02 line 8): a reference
//! designator is renamed with every copy of it the sheet keeps, so a rename is a typed change and
//! not a text edit. The published divider's sheet is the fixture.
use lince_ecad::kicad::edit::{self, Change, Edit, Target};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::sheet::SheetFile;
use std::collections::BTreeMap;
use std::io::Read;

const NAME: &str = "divider.kicad_sch";
const SHEET: &str = "9a510d2b-744a-40a6-aaeb-000000000001";
const R2: &str = "9a510d2b-744a-40a6-aaeb-000000000004";

/// The divider's sheet, straight out of the published card.
fn sheet() -> Vec<u8> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros");
    let file = std::fs::File::open(&path).unwrap_or_else(|why| panic!("{why}"));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|why| panic!("{why}"));
    let mut entry = archive
        .by_name("electronics/divider.kicad_sch")
        .unwrap_or_else(|why| panic!("{why}"));
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap_or_else(|why| panic!("{why}"));
    bytes
}

fn write(bytes: &[u8], target: Target, change: Change) -> Result<Vec<u8>, String> {
    let mut files = BTreeMap::from([(NAME.to_owned(), Source::parse(NAME, bytes)?)]);
    let staged = edit::apply(
        &mut files,
        &[Edit {
            file: NAME.to_owned(),
            target,
            change,
        }],
    )?;
    Ok(staged.bytes[NAME].clone())
}

fn rename(bytes: &[u8], uuid: &str, to: &str) -> Result<String, String> {
    let renamed = write(
        bytes,
        Target::Symbol {
            uuid: uuid.to_owned(),
        },
        Change::RenameReference {
            reference: to.to_owned(),
        },
    )?;
    Ok(String::from_utf8(renamed).expect("text"))
}

/// R2 renamed R3: its Reference property and its instance path both read R3 after reopen, no
/// copy of R2 is left, and the sheet's electrical groups are the same terminals as before, since
/// a terminal is its symbol's identity and pin, not its name.
#[test]
fn a_rename_changes_the_reference_and_its_instance_and_keeps_the_terminals() {
    let original = sheet();
    let renamed = rename(&original, R2, "R3").unwrap_or_else(|why| panic!("{why}"));
    assert!(renamed.contains("(property \"Reference\" \"R3\""), "{renamed}");
    assert!(
        renamed.contains(&format!("(path \"/{SHEET}\" (reference \"R3\") (unit 1))")),
        "{renamed}"
    );
    assert!(!renamed.contains("\"R2\""), "no copy of the old name is left: {renamed}");
    let before = SheetFile::parse(NAME, &original)
        .and_then(|s| s.graph())
        .unwrap_or_else(|why| panic!("{why}"));
    let after = SheetFile::parse(NAME, renamed.as_bytes())
        .and_then(|s| s.graph())
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(before.groups, after.groups, "the same terminals in the same groups");
}

/// A sheet KiCad 6 wrote keeps a second copy of each reference in a root `(symbol_instances ...)`
/// path that ends at the symbol: the rename writes that copy too.
#[test]
fn a_rename_writes_the_legacy_symbol_instances_copy_too() {
    let text = String::from_utf8(sheet()).expect("text");
    let end = text.trim_end().strip_suffix(')').expect("a closed sheet");
    let legacy = format!(
        "{end}\n  (symbol_instances (path \"/{SHEET}/{R2}\" (reference \"R2\") (unit 1)))\n)\n"
    );
    let renamed = rename(legacy.as_bytes(), R2, "R3").unwrap_or_else(|why| panic!("{why}"));
    assert!(
        renamed.contains(&format!("(path \"/{SHEET}/{R2}\" (reference \"R3\") (unit 1))")),
        "{renamed}"
    );
    assert!(!renamed.contains("\"R2\""), "{renamed}");
}

/// A name another part carries, the symbol's own name, a blank name and a Reference set as a
/// property alone are each refused by name.
#[test]
fn a_rename_is_refused_by_name_when_it_would_lose_or_repeat_a_part() {
    let original = sheet();
    let taken = rename(&original, R2, "R1").expect_err("R1 is another part");
    assert!(taken.contains("\"R1\" is already another part of this sheet"), "{taken}");
    let same = rename(&original, R2, "R2").expect_err("already R2");
    assert!(same.contains("the symbol is already \"R2\""), "{same}");
    let blank = rename(&original, R2, " R3").expect_err("surrounding blanks");
    assert!(blank.contains("without surrounding blanks"), "{blank}");
    let property = write(
        &original,
        Target::SymbolProperty {
            uuid: R2.to_owned(),
            key: "Reference".to_owned(),
        },
        Change::SetProperty {
            value: "R3".to_owned(),
        },
    )
    .expect_err("a Reference is renamed with its instances");
    assert!(property.contains("(rename reference)"), "{property}");
}
