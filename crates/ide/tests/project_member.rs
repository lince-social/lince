//! A member of an open engineering project (Ailuros, "Edit in IDE") is an IDE tab with no file
//! grant: its text comes from the project's owner, `Save` hands the text to that owner through
//! the editors' `save-document`, closing waits for the owner's answer, and the tab is kept for a
//! restart. Nothing is fetched or written as a file. A tab restored before its project opens shows
//! nothing and saves nothing until the project gives its text. Showing a member's tab is told to
//! the workspace (the project selects it there), and following a selection made elsewhere shows
//! the tab without telling it back.
//!
//! The owner here is a double of the Ailuros Project Castle, which answers the same three seams
//! (`OwnDocuments`, `save-document`, `TabShown`) from the open session.

use lince_components::editor::{self, DocStore, OwnDocuments, SAVE_DOCUMENT, SaveDocument};
use lince_content::bus::Request;
use lince_content::harness::{StageDouble, headless_content};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::{ItemId, Lod};
use lince_content::world::World;
use lince_ide::{Ide, IdeDef, Tab, TabShown};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

const KEY: &str = "ailuros:Head/firmware/head-2/src/main.rs";
const OTHER: &str = "ailuros:Head/firmware/head-2/Cargo.toml";
const TEXT: &str = "fn main() {}\n";

fn setup() -> StageDouble {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
    let (c, block) = headless_content(Arc::new(db)).expect("headless content");
    StageDouble::new(c, block, [1920.0, 1080.0])
}

/// What the project double holds and heard.
#[derive(Default)]
struct Project {
    text: RefCell<String>,
    saves: RefCell<Vec<String>>,
    shown: RefCell<Vec<String>>,
}

/// The project double: it gives `KEY`'s text when `open`, stages each save and answers it, and
/// records each tab shown.
fn owner(d: &mut StageDouble, docs: Rc<DocStore>, open: bool) -> Rc<Project> {
    let project = Rc::new(Project::default());
    *project.text.borrow_mut() = TEXT.to_owned();
    let (give, heard, saver) = (project.clone(), project.clone(), project.clone());
    d.w().set_ext(Rc::new(OwnDocuments(Rc::new(
        move |_w: &mut World, key: &str| {
            (open && key == KEY).then(|| Ok::<String, String>(give.text.borrow().clone()))
        },
    ))));
    d.w().set_ext(Rc::new(TabShown(Rc::new(
        move |_w: &mut World, _ide: ItemId, source: &str| {
            heard.shown.borrow_mut().push(source.to_owned());
        },
    ))));
    let (root, name) = (d.w().rt.root(), d.w().rt.event_name(SAVE_DOCUMENT));
    d.w().within(root, |w| {
        w.listen(name, move |w, msg| {
            let Some(s) = msg.payload.downcast_ref::<SaveDocument>() else {
                return;
            };
            saver.saves.borrow_mut().push(s.text.to_string());
            *saver.text.borrow_mut() = s.text.to_string();
            if let Some(doc) = docs.doc(&s.key) {
                editor::mark_saved(w, &doc, &s.text);
            }
            editor::saved(w, &docs, &s.key, Ok(()));
        });
    });
    project
}

/// An IDE restored with the member's tab showing.
fn restored(open: bool) -> (StageDouble, Rc<DocStore>, Rc<Project>, Ide) {
    let mut d = setup();
    let docs = Rc::new(DocStore::default());
    let project = owner(&mut d, docs.clone(), open);
    let ide = Ide::install(d.w(), docs.clone());
    let def = IdeDef {
        tabs: vec![Tab {
            source: KEY.into(),
            name: "main.rs".into(),
        }],
        active: Some(KEY.into()),
        ..IdeDef::default()
    };
    d.w().add_item(1, "IDE Castle", ide.builder(def));
    d.place(1, [0.0, 0.0], [1120.0, 800.0], Lod::Live);
    d.pump();
    d.attach();
    (d, docs, project, ide)
}

/// Whether anything was fetched or written as a file.
fn touched_files(d: &StageDouble) -> bool {
    d.c.w
        .store
        .out
        .iter()
        .any(|r| matches!(r, Request::Fetch { .. } | Request::SaveFile { .. }))
}

#[test]
fn a_project_member_opens_saves_and_closes_as_a_tab_with_no_file_grant() {
    let (mut d, docs, project, ide) = restored(true);
    let doc = docs.doc(KEY).expect("the member's document");
    assert_eq!(doc.borrow().text(), TEXT);
    assert!(!doc.borrow().loading() && !doc.borrow().dirty());

    editor::apply_edits(d.w(), &doc, 1, &[(0..0, "// head\n".to_owned())]);
    d.pump();
    assert!(doc.borrow().dirty());
    d.click(Role::Button, "Save").expect("the Save button");
    d.pump();
    let edited = format!("// head\n{TEXT}");
    assert_eq!(*project.saves.borrow(), vec![edited.clone()]);
    assert!(!doc.borrow().dirty(), "the project's answer marks it saved");
    let kept = ide.settings(d.w(), 1).expect("built");
    assert_eq!(kept.tabs.len(), 1, "the tab is kept for a restart");
    assert_eq!(&*kept.tabs[0].source, KEY);

    // Unsaved edits: closing asks, and "Save and close" closes once the project answered.
    editor::apply_edits(d.w(), &doc, 1, &[(0..0, "\n".to_owned())]);
    d.pump();
    d.click(Role::Button, "Close tab").expect("the Close tab button");
    d.pump();
    d.click(Role::Button, "Save and close").expect("asked to save first");
    d.pump();
    assert_eq!(project.saves.borrow().len(), 2);
    assert_eq!(*project.text.borrow(), format!("\n{edited}"));
    assert!(
        ide.settings(d.w(), 1).expect("built").tabs.is_empty(),
        "closed after the project saved it"
    );
    assert!(!touched_files(&d), "no file was fetched or written");
}

#[test]
fn a_member_restored_before_its_project_opens_waits_and_the_tab_follows_the_selection() {
    let (mut d, docs, project, ide) = restored(false);
    let doc = docs.doc(KEY).expect("the member's document");
    assert!(doc.borrow().loading(), "no project gave its text yet");
    assert_eq!(doc.borrow().text(), "");
    d.click(Role::Button, "Save").expect("the Save button");
    d.pump();
    assert!(
        project.saves.borrow().is_empty(),
        "nothing empty is written over the member"
    );

    // The project opens and gives the text.
    editor::fill(d.w(), &doc, TEXT);
    d.pump();
    assert_eq!(doc.borrow().text(), TEXT);
    assert!(!doc.borrow().loading() && !doc.borrow().dirty());

    // Showing a member's tab tells the workspace; following a selection does not tell it back.
    assert!(ide.open_tab(d.w(), 1, OTHER.into(), "Cargo.toml".into()));
    d.pump();
    assert_eq!(*project.shown.borrow(), vec![OTHER.to_owned()]);
    ide.follow(d.w(), KEY);
    d.pump();
    assert_eq!(
        ide.settings(d.w(), 1).expect("built").active.as_deref(),
        Some(KEY)
    );
    assert_eq!(project.shown.borrow().len(), 1);
    assert!(!touched_files(&d), "no file was fetched or written");
}
