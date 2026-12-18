//! `structure::of`: the root sheets, sub-sheets and boards of one revision, read from its staged
//! bytes. The expected counts are stated from what the test stages, never read back from the
//! module: a blank sheet project is one root sheet, no sub-sheet and no board.

use lince_ailuros_package::manifest::Role;
use lince_ailuros_project::session::{Seed, Session};
use lince_ailuros_project::structure;
use lince_ecad::kicad::sheet::SheetFile;

const CHILD_UUID: &str = "33333333-0000-4000-8000-000000000001";
const SHEET_NODE: &str = r#"
  (sheet (at 20 20) (size 20 20) (uuid "33333333-0000-4000-8000-0000000000a1")
    (property "Sheetname" "pod") (property "Sheetfile" "Pod.kicad_sch"))
"#;

#[test]
fn a_blank_sheet_project_is_one_root_sheet_and_no_board() {
    let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let blank = structure::of(session.sources());
    assert_eq!(blank.roots, vec!["electronics/Head.kicad_sch".to_owned()]);
    assert!(blank.sub_sheets.is_empty());
    assert!(blank.boards.is_empty());
    assert!(blank.problems.is_empty(), "{:?}", blank.problems);
    assert!(blank.is_blank_sheet());
    assert_eq!(blank.to_string(), "1 root sheet · 0 sub-sheets · no board");

    // A second sheet nothing names as a child is a second root, and the project does not list it.
    let root = session.sources()["electronics/Head.kicad_sch"].bytes.clone();
    let root_uuid = SheetFile::parse("Head.kicad_sch", &root)
        .expect("the blank root parses")
        .uuid()
        .to_owned();
    let child = String::from_utf8(root.clone())
        .expect("a sheet is text")
        .replace(&root_uuid, CHILD_UUID);
    session
        .stage_source("electronics/Pod.kicad_sch", child.into_bytes(), Role::Source)
        .expect("the second sheet stages");
    let two = structure::of(session.sources());
    assert_eq!(two.roots.len(), 2);
    assert_eq!(
        two.problems,
        vec!["electronics/Pod.kicad_sch is a root sheet its KiCad project does not list".to_owned()]
    );
    assert!(!two.is_blank_sheet());

    // Once the root names it as its child, it is a sub-sheet and nothing is wrong.
    let mut parent = String::from_utf8(root).expect("a sheet is text");
    let end = parent.rfind(')').expect("the sheet closes");
    parent.insert_str(end, SHEET_NODE);
    session
        .stage_source("electronics/Head.kicad_sch", parent.into_bytes(), Role::Source)
        .expect("the parent sheet stages");
    let nested = structure::of(session.sources());
    assert_eq!(nested.roots, vec!["electronics/Head.kicad_sch".to_owned()]);
    assert_eq!(nested.sub_sheets, vec!["electronics/Pod.kicad_sch".to_owned()]);
    assert!(nested.problems.is_empty(), "{:?}", nested.problems);
    assert_eq!(nested.to_string(), "1 root sheet · 1 sub-sheet · no board");

    // A board is counted, and a file that does not read as a sheet is named, never counted.
    session
        .stage_source(
            "electronics/Head.kicad_pcb",
            b"(kicad_pcb (version 20240108) (generator \"lince\"))\n".to_vec(),
            Role::Source,
        )
        .expect("the board stages");
    session
        .stage_source("electronics/Broken.kicad_sch", b"(kicad_pcb)".to_vec(), Role::Source)
        .expect("the broken sheet stages");
    let later = structure::of(session.sources());
    assert_eq!(later.boards, vec!["electronics/Head.kicad_pcb".to_owned()]);
    assert_eq!(later.roots.len(), 1, "the broken sheet is not counted");
    assert_eq!(later.problems.len(), 1, "{:?}", later.problems);
    assert!(later.problems[0].starts_with("electronics/Broken.kicad_sch does not read as a sheet"));
    assert!(later.to_string().starts_with("1 root sheet · 1 sub-sheet · 1 board · "));
}
