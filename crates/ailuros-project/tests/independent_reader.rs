//! Package.lingua: newly authored KiCad sources are checked with an independent reader in addition
//! to the native round trip.
//!
//! KiCad's own `kicad-cli` reads what Lince wrote — a blank project, and the divider after a
//! native edit, saved and reopened — and its netlist must name the components, values and nets
//! the Record names. Nothing here asks the Lince codec what the answer should be: the expected
//! nets are the three sets `Divider.lingua` publishes.
//!
//! Run with `nix develop .#ailuros-tools -c nix develop .#interface -c cargo test -p
//! lince-ailuros-project --test independent_reader -- --ignored`. Without `kicad-cli` on `PATH` the
//! test fails loudly; it never passes silently.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_ecad::kicad::edit::{Change, Edit as SheetEdit, Target};
use lince_ecad::kicad::sheet::SheetFile;
use tempfile::tempdir;

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);

/// A parsed s-expression: an atom or a list. Written here so the netlist is read by nothing Lince
/// ships.
#[derive(Debug)]
enum Sexpr {
    Atom(String),
    List(Vec<Sexpr>),
}

impl Sexpr {
    fn parse(text: &str) -> Sexpr {
        let mut stack: Vec<Vec<Sexpr>> = vec![Vec::new()];
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '(' => stack.push(Vec::new()),
                ')' => {
                    let list = stack.pop().expect("balanced");
                    stack.last_mut().expect("balanced").push(Sexpr::List(list));
                }
                '"' => {
                    let mut atom = String::new();
                    while let Some(c) = chars.next() {
                        match c {
                            '\\' => atom.push(chars.next().expect("an escaped character")),
                            '"' => break,
                            other => atom.push(other),
                        }
                    }
                    stack.last_mut().expect("balanced").push(Sexpr::Atom(atom));
                }
                c if c.is_whitespace() => {}
                c => {
                    let mut atom = c.to_string();
                    while let Some(&next) = chars.peek() {
                        if next.is_whitespace() || next == '(' || next == ')' {
                            break;
                        }
                        atom.push(next);
                        chars.next();
                    }
                    stack.last_mut().expect("balanced").push(Sexpr::Atom(atom));
                }
            }
        }
        let mut top = stack.pop().expect("one document");
        top.pop().expect("one expression")
    }

    fn head(&self) -> Option<&str> {
        match self {
            Sexpr::List(items) => match items.first() {
                Some(Sexpr::Atom(head)) => Some(head),
                _ => None,
            },
            Sexpr::Atom(_) => None,
        }
    }

    fn children<'a>(&'a self, head: &'a str) -> impl Iterator<Item = &'a Sexpr> + 'a {
        let items: &[Sexpr] = match self {
            Sexpr::List(items) => items,
            Sexpr::Atom(_) => &[],
        };
        items.iter().filter(move |item| item.head() == Some(head))
    }

    fn text(&self, head: &str) -> Option<String> {
        self.children(head).next().and_then(|child| match child {
            Sexpr::List(items) => match items.get(1) {
                Some(Sexpr::Atom(value)) => Some(value.clone()),
                _ => None,
            },
            Sexpr::Atom(_) => None,
        })
    }
}

/// What KiCad's netlist says: reference -> value, and each net as a set of `REF.PIN`.
struct Netlist {
    components: BTreeMap<String, String>,
    nets: BTreeSet<BTreeSet<String>>,
}

/// Write the session's KiCad sources to a directory and have `kicad-cli` export the netlist.
fn kicad_netlist(session: &Session) -> Netlist {
    let scratch = tempdir().expect("a scratch directory");
    let mut sheet = None;
    for (path, staged) in session.sources() {
        let Some(relative) = path.strip_prefix("electronics/") else {
            continue;
        };
        let target = scratch.path().join(relative);
        std::fs::create_dir_all(target.parent().expect("a parent")).expect("a directory");
        std::fs::write(&target, &staged.bytes).expect("write the source");
        if relative.ends_with(".kicad_sch") {
            sheet = Some(target);
        }
    }
    let sheet = sheet.expect("the project has a root sheet");
    let out = scratch.path().join("out.net");
    let run = Command::new("kicad-cli")
        .args([
            "sch",
            "export",
            "netlist",
            "--format",
            "kicadsexpr",
            "--output",
        ])
        .arg(&out)
        .arg(&sheet)
        .env("HOME", scratch.path())
        .output()
        .unwrap_or_else(|why| {
            panic!("kicad-cli must be on PATH (nix develop .#ailuros-tools): {why}")
        });
    assert!(
        run.status.success(),
        "kicad-cli reads what Lince wrote: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let text = std::fs::read_to_string(&out).expect("the netlist was written");
    let export = Sexpr::parse(&text);
    let mut components = BTreeMap::new();
    for list in export.children("components") {
        for comp in list.children("comp") {
            components.insert(
                comp.text("ref").expect("a reference"),
                comp.text("value").expect("a value"),
            );
        }
    }
    let mut nets = BTreeSet::new();
    for list in export.children("nets") {
        for net in list.children("net") {
            let nodes: BTreeSet<String> = net
                .children("node")
                .map(|node| {
                    format!(
                        "{}.{}",
                        node.text("ref").expect("a node reference"),
                        node.text("pin").expect("a node pin")
                    )
                })
                .collect();
            if !nodes.is_empty() {
                nets.insert(nodes);
            }
        }
    }
    Netlist { components, nets }
}

fn set(members: &[&str]) -> BTreeSet<String> {
    members.iter().map(|member| (*member).to_owned()).collect()
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn kicad_reads_the_blank_project_and_the_edited_divider_lince_wrote() {
    // A blank project: KiCad reads it, and it has no component and no net yet.
    let (blank, _) = Session::new_project("Head", Seed::Sheet).expect("a blank project");
    let netlist = kicad_netlist(&blank);
    assert!(netlist.components.is_empty(), "{:?}", netlist.components);
    assert!(netlist.nets.is_empty());

    // The divider, edited natively: R2 becomes 2k2.
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let sheet = SheetFile::parse(
        "divider.kicad_sch",
        session
            .bytes_of("electronics/divider.kicad_sch")
            .expect("the sheet is staged"),
    )
    .expect("the sheet parses");
    let r2 = sheet
        .symbol_by_reference("R2")
        .expect("R2 is placed")
        .uuid
        .clone();
    let preview = session
        .preview(&Edit::Sheet(SheetEdit {
            file: "divider.kicad_sch".to_owned(),
            target: Target::SymbolProperty {
                uuid: r2,
                key: "Value".to_owned(),
            },
            change: Change::SetProperty {
                value: "2k2".to_owned(),
            },
        }))
        .expect("the value edit previews");
    assert_eq!(
        preview.sources,
        vec!["electronics/divider.kicad_sch".to_owned()]
    );
    session.apply(preview).expect("and applies");

    // Saved and reopened, then read by KiCad.
    let scratch = tempdir().expect("a scratch directory");
    let saved = scratch.path().join("Divider.ailuros");
    assert!(matches!(
        session
            .save_revision(&saved, Expectation::absent())
            .expect("the save runs"),
        SaveOutcome::Saved { .. }
            | SaveOutcome::Blocked {
                receipt: Some(_),
                ..
            }
    ));
    let mut archive = Archive::open_path(&saved).expect("the saved card opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let netlist = kicad_netlist(&reopened);
    assert_eq!(
        netlist.components,
        BTreeMap::from([
            ("J1".to_owned(), "J1_Test".to_owned()),
            ("R1".to_owned(), "1k".to_owned()),
            ("R2".to_owned(), "2k2".to_owned()),
        ]),
        "KiCad reads the native value edit"
    );
    assert_eq!(
        netlist.nets,
        BTreeSet::from([
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "R1.2", "R2.1"]),
            set(&["J1.3", "R2.2"]),
        ]),
        "and the same three nets Divider.lingua names"
    );

    // No second editable description of the circuit travels beside the KiCad project.
    for path in reopened.sources().keys() {
        if let Some(relative) = path.strip_prefix("electronics/") {
            assert!(
                relative.starts_with("Ailuros.")
                    || relative.ends_with("lib-table")
                    || relative.starts_with("divider.kicad_"),
                "{path} is a KiCad project file, not a second description"
            );
        }
    }
}
