//! Ailuros 09, "Open a personal, project or supplier library" (offline copies), and Workbench's
//! "Start with a blank bench" insertion: a part kept from a parts library lands in the blank
//! project's own library, and a blank sheet places it with no definition carried beforehand.
//! `AddSymbol` copies the definition from the library `sym-lib-table` names into the sheet's
//! `lib_symbols`, once, and writes the definition's footprint as the hidden `Footprint`
//! property, so the sheet projects the part.
#[path = "support/parts.rs"]
mod fixture;

use lince_ecad::catalogue::{Catalogue, Package};
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::LibraryFiles;
use lince_ecad::kicad::edit::{self, Change, Edit, Target};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::sheet;
use std::collections::BTreeMap;

fn ok<T>(result: Result<T, String>) -> T {
    result.unwrap_or_else(|why| panic!("{why}"))
}

async fn kept(keys: &[(&str, &str)]) -> Vec<Package> {
    let dir = tempfile::tempdir().unwrap();
    let dbl = ok(fixture::build(dir.path()).await);
    let mut cat = ok(
        Catalogue::open(&dbl, ok(fixture::profile()), fixture::roots(dir.path())).await,
    );
    let mut out = Vec::new();
    for (library, key) in keys {
        out.push(ok(cat.fetch(library, key).await).package());
    }
    ok(cat.close().await);
    out
}

fn blank() -> BTreeMap<String, Source> {
    let mut ids = Identities::seeded("kept-part-library");
    ok(sheet::blank_files("divider", &mut ids))
        .into_iter()
        .map(|(name, bytes)| {
            let source = ok(Source::parse(&name, &bytes));
            (name, source)
        })
        .collect()
}

fn files(project: &BTreeMap<String, Source>) -> LibraryFiles {
    ok(LibraryFiles::resolve(
        project.get("sym-lib-table").map(Source::bytes),
        project.get("fp-lib-table").map(Source::bytes),
    ))
}

fn place(lib_id: &str, reference: &str, x: i64, uuid: String) -> Edit {
    Edit {
        file: "divider.kicad_sch".to_owned(),
        target: Target::Root,
        change: Change::AddSymbol {
            lib_id: lib_id.to_owned(),
            reference: reference.to_owned(),
            value: reference.to_owned(),
            at: [x, 50_800_000],
            rotation_mdeg: 0,
            unit: 1,
            uuid,
        },
    }
}

#[tokio::test]
async fn a_kept_part_lands_in_the_project_library_and_a_blank_sheet_places_it() {
    let parts = kept(&[("Resistors", "R-10K-0805"), ("Resistors", "R-4K7-0805")]).await;
    let mut project = blank();

    // The first row brings its symbol and its footprint.
    let library = files(&project);
    let first = ok(parts[0].library_edits(&library, None));
    assert_eq!(first.len(), 2, "{first:?}");
    ok(edit::apply(&mut project, &first));
    let footprint = library.footprint_file("R_0805_Round");
    let held = project[&footprint].bytes().to_vec();

    // A second row sharing that footprint adds only its symbol; the same row again is refused.
    let second = ok(parts[1].library_edits(&files(&project), Some(held.as_slice())));
    assert_eq!(second.len(), 1, "{second:?}");
    ok(edit::apply(&mut project, &second));
    let again = ok(parts[0].library_edits(&files(&project), Some(held.as_slice())));
    let err = edit::apply(&mut project.clone(), &again).expect_err("kept twice");
    assert!(err.contains("already holds a symbol \"R-10K-0805\""), "{err}");
    let other = parts[0].library_edits(&files(&project), Some(&b"(footprint \"other\")"[..]));
    assert!(other.is_err());

    // A blank sheet places both: one definition copied for each, each naming its footprint.
    let root = "divider.kicad_sch";
    let before = String::from_utf8(project[root].bytes().to_vec()).unwrap();
    assert!(before.contains("(lib_symbols)"), "the blank sheet carries no definition");
    let mut ids = Identities::seeded("kept-part-places");
    ok(edit::apply(
        &mut project,
        &[
            place("Ailuros:R-10K-0805", "R1", 50_800_000, ids.next()),
            place("Ailuros:R-4K7-0805", "R2", 76_200_000, ids.next()),
            place("Ailuros:R-10K-0805", "R3", 101_600_000, ids.next()),
        ],
    ));
    let source = &project[root];
    let block = source.child_named(0, "lib_symbols").unwrap();
    let defined: Vec<&str> = source
        .children_named(block, "symbol")
        .into_iter()
        .filter_map(|index| source.node(index).and_then(|n| n.text(1)))
        .collect();
    assert_eq!(defined, ["Ailuros:R-10K-0805", "Ailuros:R-4K7-0805"]);

    let bytes: BTreeMap<String, Vec<u8>> = project
        .iter()
        .map(|(name, source)| (name.clone(), source.bytes().to_vec()))
        .collect();
    let sheet = ok(ProjectSheet::read(&bytes));
    let placed: Vec<(String, String)> = ok(sheet.parts())
        .into_iter()
        .map(|p| (p.reference, p.footprint))
        .collect();
    assert_eq!(
        placed,
        [
            ("R1".to_owned(), "Ailuros:R_0805_Round".to_owned()),
            ("R2".to_owned(), "Ailuros:R_0805_Round".to_owned()),
            ("R3".to_owned(), "Ailuros:R_0805_Round".to_owned()),
        ]
    );
    ok(sheet.project(&bytes, 1));
}

#[test]
fn a_symbol_no_project_library_names_is_refused_by_name() {
    let mut project = blank();
    let mut ids = Identities::seeded("unnamed");
    for (lib_id, why) in [
        ("Ailuros:Nonexistent", "holds no symbol \"Nonexistent\""),
        ("Other:R", "sym-lib-table names no library \"Other\""),
    ] {
        let err = edit::apply(&mut project, &[place(lib_id, "R9", 50_800_000, ids.next())])
            .expect_err("refused");
        assert!(err.contains("lib_symbols has no definition") && err.contains(why), "{err}");
    }
}
