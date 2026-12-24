//! The interface's file picker through the test protocol on the stage double (`05u` #40, stage
//! DS-42, Content C-93). A component asks Content for a file (`World::pick_file`); the rig plays
//! the Stage's session (the picker over the output, taking the keys) and notes what the picker
//! hands over; the Program's folder listing is an in-memory tree.

mod common;

use common::Rig;
use lince_content::files::CANCELLED;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeKind, Role};
use lince_content::style::{LayoutStyle, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{FileMode, FileScope, ItemId, Mods};
use lince_content::world::{ShellEvent, World};
use lince_workspace::model::Op;
use lince_workspace::picker::{self, Entry, Folders, Place};
use lince_workspace::{Env, Workspace};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const EDITOR: ItemId = 77;
const HOME: &str = "/home/someone";

/// A folder tree in memory: the Program's listing.
struct Tree(HashMap<PathBuf, Vec<Entry>>);

impl Folders for Tree {
    fn places(&self) -> Vec<Place> {
        vec![
            Place {
                name: "Home".into(),
                path: HOME.into(),
            },
            Place {
                name: "Documents".into(),
                path: format!("{HOME}/Documents").into(),
            },
            Place {
                name: "Computer".into(),
                path: "/".into(),
            },
        ]
    }

    fn list(&self, dir: &Path) -> Result<Vec<Entry>, String> {
        self.0
            .get(dir)
            .cloned()
            .ok_or_else(|| "No such folder".to_string())
    }
}

fn file(name: &str, size: u64) -> Entry {
    Entry {
        name: name.into(),
        folder: false,
        size,
        modified: 1_764_115_200,
    }
}

fn folder(name: &str) -> Entry {
    Entry {
        name: name.into(),
        folder: true,
        size: 0,
        modified: 0,
    }
}

/// Home holds two folders, three files and a hidden file; Documents holds a report; Projects
/// holds `big` entries named `item00000`…
fn tree(big: usize) -> Tree {
    let mut t = HashMap::new();
    t.insert(
        PathBuf::from(HOME),
        vec![
            file("notes.txt", 4_200),
            folder("Projects"),
            file(".profile", 300),
            file("a10.png", 13_000_000),
            folder("Documents"),
            file("a2.png", 512),
        ],
    );
    t.insert(
        PathBuf::from(format!("{HOME}/Documents")),
        vec![file("report.pdf", 90_000)],
    );
    t.insert(
        PathBuf::from(format!("{HOME}/Projects")),
        (0..big)
            .map(|i| file(&format!("item{i:05}"), i as u64))
            .collect(),
    );
    t.insert(PathBuf::from("/"), vec![folder("home"), folder("etc")]);
    Tree(t)
}

/// A rig with the components installed over `folders`, a requester titled "Code editor" placed on the
/// canvas, and what the requester hears about files.
fn start(folders: Option<Tree>) -> (Rig, Workspace, Rc<RefCell<Vec<ShellEvent>>>) {
    let mut rig = Rig::new([1280.0, 800.0]);
    let env = Env {
        folders: folders.map(|t| Arc::new(t) as Arc<dyn Folders>),
        ..Env::default()
    };
    let ws = Workspace::install(rig.w(), env);
    rig.item(
        EDITOR,
        "Code editor",
        [40.0, 60.0],
        [300.0, 200.0],
        Rc::new(|w: &mut World, _item, root| {
            w.node(root, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
        }),
    );
    rig.d.attach();
    rig.pump();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let h = heard.clone();
    let root = rig.w().rt.root();
    rig.w().within(root, |w| {
        w.on_shell(Rc::new(move |_w: &mut World, ev: &ShellEvent| {
            if matches!(
                ev,
                ShellEvent::FileGranted { .. } | ShellEvent::FileRefused { .. }
            ) {
                h.borrow_mut().push(ev.clone());
            }
        }))
    });
    (rig, ws, heard)
}

/// The requester asks, as a component does; the picker element is returned.
fn ask(rig: &mut Rig, mode: FileMode, scope: FileScope) -> ItemId {
    let p = rig
        .w()
        .pick_file(EDITOR, mode, scope, false)
        .expect("a picker opens");
    rig.pump();
    p
}

fn names(rig: &Rig) -> Vec<String> {
    let mut v: Vec<(f32, String)> = rig
        .find_all_role(Role::ListItem)
        .into_iter()
        .filter_map(|n| {
            rig.d.node_rect(n).map(|r| {
                (
                    r[1],
                    rig.d
                        .c
                        .w
                        .rows
                        .semantics
                        .get(&n)
                        .and_then(|s| s.name.clone())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                )
            })
        })
        .filter(|(_, s)| !s.is_empty())
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|(_, s)| s).collect()
}

trait FindRole {
    fn find_all_role(&self, role: Role) -> Vec<lince_content::rows::NodeIdx>;
}

impl FindRole for Rig {
    fn find_all_role(&self, role: Role) -> Vec<lince_content::rows::NodeIdx> {
        let w = &self.d.c.w;
        w.rows
            .semantics
            .iter()
            .filter(|(n, s)| s.role == role && w.rows.is_live(**n))
            .map(|(n, _)| *n)
            .collect()
    }
}

/// A typed location (EL-47): a folder is shown, a file is chosen in the folder that holds it, `~`
/// is home, a relative path starts at the folder shown, and a path that does not list says why.
#[test]
fn a_typed_location_shows_its_folder_or_chooses_its_file() {
    let (mut rig, ws, _heard) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::Read, FileScope::File);
    let st = ws.picker_state(&rig.d.c.w, p).expect("an open picker");
    let typed = |rig: &mut Rig, t: &str| {
        rig.set_value(Role::TextInput, picker::LOCATION, t);
        let f = rig.find(Role::TextInput, picker::LOCATION);
        rig.focus(f);
        rig.press(keysym::RETURN);
        rig.pump();
    };
    let dir = |rig: &Rig| rig.d.c.w.peek(st.dir).flatten();
    typed(&mut rig, "/home/someone/Documents");
    assert_eq!(dir(&rig), Some(PathBuf::from(format!("{HOME}/Documents"))));
    typed(&mut rig, "~/notes.txt");
    assert_eq!(dir(&rig), Some(PathBuf::from(HOME)), "a file's folder");
    assert_eq!(
        st.choice(&rig.d.c.w),
        Some(PathBuf::from(format!("{HOME}/notes.txt"))),
        "the file chosen"
    );
    typed(&mut rig, "Projects");
    assert_eq!(
        dir(&rig),
        Some(PathBuf::from(format!("{HOME}/Projects"))),
        "relative to the folder shown"
    );
    typed(&mut rig, "/nowhere/at/all");
    assert_eq!(
        rig.value(Role::Label, picker::STATUS),
        "This folder cannot be opened: No such folder"
    );
}

#[test]
fn fp_the_picker_says_who_asks_and_for_what_and_lists_the_folder() {
    let (mut rig, _ws, _) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::ReadWrite, FileScope::File);
    assert_eq!(
        rig.sessions,
        [(p, EDITOR)],
        "Content opened the Stage's session"
    );
    assert!(
        rig.shown(p) && rig.d.focus == Some(p),
        "over the output, taking the keys"
    );
    assert!(rig.has(Role::Label, "Code editor wants to read and write a file"));
    assert!(rig.has(
        Role::Label,
        "Only the file you choose here is shared with Code editor."
    ));
    for place in ["Home", "Documents", "Computer"] {
        assert!(rig.has(Role::Button, place), "{place}");
    }
    assert_eq!(rig.value(Role::Label, picker::FOLDER), HOME);
    assert_eq!(
        names(&rig),
        ["Documents", "Projects", "a2.png", "a10.png", "notes.txt"]
    );
    assert_eq!(rig.value(Role::Label, picker::STATUS), "5 items");
    assert!(rig.has(Role::Button, "Save"));
    rig.click(Role::Button, "Save");
    assert!(rig.picked.is_empty());
    assert_eq!(rig.value(Role::Label, picker::STATUS), picker::CHOOSE_FILE);
    rig.click(Role::Button, "Hidden files: not shown");
    assert!(names(&rig).contains(&".profile".to_string()));
}

#[test]
fn fp_browsing_and_choosing_a_file_hands_over_its_path_and_closes() {
    let (mut rig, ws, heard) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::ReadWrite, FileScope::File);
    let list = rig.find(Role::List, picker::LIST);
    assert_eq!(rig.focused(), Some(list), "the keyboard starts on the list");
    rig.press(keysym::DOWN);
    rig.press(keysym::RETURN);
    assert_eq!(
        rig.value(Role::Label, picker::FOLDER),
        format!("{HOME}/Documents")
    );
    assert_eq!(names(&rig), ["report.pdf"]);
    rig.press(keysym::BACKSPACE);
    assert_eq!(rig.value(Role::Label, picker::FOLDER), HOME);
    let st = ws.picker_state(&rig.d.c.w, p).expect("open");
    assert_eq!(
        rig.d
            .c
            .w
            .peek(st.selected)
            .flatten()
            .and_then(|i| st.entry(i))
            .map(|e| e.name.to_string()),
        Some("Documents".into())
    );
    rig.click(Role::ListItem, "notes.txt");
    assert_eq!(rig.value(Role::Label, picker::CHOSEN), "notes.txt");
    rig.click(Role::Button, "Save");
    assert_eq!(
        rig.picked,
        [(p, vec![PathBuf::from(format!("{HOME}/notes.txt"))])]
    );
    assert_eq!(rig.picker_closed, [p], "the session ends after the choice");
    assert!(!rig.shown(p), "the picker went");
    assert!(
        heard.borrow().is_empty(),
        "a choice is not a cancel: the Program answers the requester"
    );
    rig.pump();
    let again = ask(&mut rig, FileMode::Read, FileScope::File);
    assert_eq!(again, p, "a closed picker's id serves again");
    assert_eq!(rig.value(Role::Label, picker::FOLDER), HOME);
    assert!(
        rig.has(Role::Label, "Code editor wants to read a file") && rig.has(Role::Button, "Open")
    );
}

/// The folder a requester last chose in opens its next picker: in this session at once, and after
/// a restart from what the Program kept (EL-49). A choice confirmed in another folder updates the
/// model and asks the Program to keep it; the same folder again asks nothing; a kept folder that
/// no longer lists falls back to the first place.
#[test]
fn fp_the_folder_last_chosen_opens_the_next_picker_across_a_restart() {
    let documents = format!("{HOME}/Documents");
    let kept = {
        let (mut rig, ws, _) = start(Some(tree(3)));
        let m = ws.model();
        ask(&mut rig, FileMode::Read, FileScope::File);
        assert_eq!(
            rig.value(Role::Label, picker::FOLDER),
            HOME,
            "nothing kept: the first place"
        );
        let docs = rig.find(Role::ListItem, "Documents");
        rig.click_n(docs, 2);
        rig.click(Role::ListItem, "report.pdf");
        rig.click(Role::Button, "Open");
        assert_eq!(
            m.take_ops(),
            [Op::FolderChosen {
                requester: "Code editor".into(),
                folder: PathBuf::from(&documents)
            }]
        );
        rig.pump();
        ask(&mut rig, FileMode::ReadWrite, FileScope::File);
        assert_eq!(rig.value(Role::Label, picker::FOLDER), documents);
        rig.click(Role::ListItem, "report.pdf");
        rig.click(Role::Button, "Save");
        assert_eq!(rig.picked.len(), 2);
        assert!(m.take_ops().is_empty(), "the same folder again");
        rig.d.c.w.peek(m.last_folders).unwrap()
    };
    let (mut rig, ws, _) = start(Some(tree(3)));
    let m = ws.model();
    rig.w().set(m.last_folders, kept.clone());
    rig.pump();
    ask(&mut rig, FileMode::Read, FileScope::File);
    assert_eq!(
        rig.value(Role::Label, picker::FOLDER),
        documents,
        "where the last session chose"
    );
    rig.key(keysym::ESCAPE, Mods(0));
    assert!(m.take_ops().is_empty(), "a cancel keeps nothing");
    let mut gone = kept;
    gone.insert("Code editor".into(), PathBuf::from("/nowhere"));
    rig.w().set(m.last_folders, gone);
    rig.pump();
    ask(&mut rig, FileMode::Read, FileScope::File);
    assert_eq!(rig.value(Role::Label, picker::FOLDER), HOME);
    assert_eq!(rig.value(Role::Label, picker::STATUS), "5 items");
}

#[test]
fn fp_a_double_click_opens_a_folder_and_chooses_a_file() {
    let (mut rig, _ws, _) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::Read, FileScope::File);
    let projects = rig.find(Role::ListItem, "Projects");
    rig.click_n(projects, 2);
    assert_eq!(
        rig.value(Role::Label, picker::FOLDER),
        format!("{HOME}/Projects")
    );
    let item = rig.find(Role::ListItem, "item00001");
    rig.click_n(item, 2);
    assert_eq!(
        rig.picked,
        [(p, vec![PathBuf::from(format!("{HOME}/Projects/item00001"))])]
    );
}

#[test]
fn fp_cancel_and_escape_close_without_a_choice_and_the_requester_hears_cancelled() {
    let (mut rig, _ws, heard) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::ReadWrite, FileScope::File);
    rig.click(Role::Button, picker::CANCEL);
    assert!(rig.picked.is_empty());
    assert_eq!(rig.picker_closed, [p]);
    assert!(!rig.shown(p));
    assert!(
        matches!(heard.borrow().as_slice(), [ShellEvent::FileRefused { item: EDITOR, reason }] if &**reason == CANCELLED)
    );
    rig.pump();
    let p = ask(&mut rig, FileMode::Read, FileScope::File);
    rig.press(keysym::ESCAPE);
    assert_eq!(rig.picker_closed.last(), Some(&p));
    assert!(rig.picked.is_empty() && heard.borrow().len() == 2);
}

#[test]
fn fp_folder_scope_lists_folders_and_chooses_the_folder_shown_or_the_one_chosen() {
    let (mut rig, _ws, _) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::Read, FileScope::Folder);
    assert!(rig.has(Role::Label, "Code editor wants to read a folder"));
    assert_eq!(names(&rig), ["Documents", "Projects"], "folders only");
    assert_eq!(
        rig.value(Role::Label, picker::CHOSEN),
        "someone",
        "the folder shown"
    );
    rig.click(Role::ListItem, "Projects");
    assert_eq!(rig.value(Role::Label, picker::CHOSEN), "Projects");
    rig.click(Role::Button, "Open");
    assert_eq!(
        rig.picked,
        [(p, vec![PathBuf::from(format!("{HOME}/Projects"))])]
    );
    rig.pump();
    let p = ask(&mut rig, FileMode::ReadWrite, FileScope::Folder);
    rig.click(Role::Button, "Save");
    assert_eq!(rig.picked.last(), Some(&(p, vec![PathBuf::from(HOME)])));
}

#[test]
fn fp_a_large_folder_builds_only_the_rows_in_view_and_keys_reach_its_end() {
    let (mut rig, ws, _) = start(Some(tree(20_000)));
    let p = ask(&mut rig, FileMode::Read, FileScope::File);
    let projects = rig.find(Role::ListItem, "Projects");
    rig.click_n(projects, 2);
    assert_eq!(rig.value(Role::Label, picker::STATUS), "20000 items");
    let list = rig.find(Role::List, picker::LIST);
    let built = rig.d.c.w.lists.get(&list).map(|l| l.stats.built).unwrap();
    assert!(built < 120, "rows built for 20,000 entries: {built}");
    rig.press(keysym::END);
    let st = ws.picker_state(&rig.d.c.w, p).unwrap();
    assert_eq!(rig.d.c.w.peek(st.selected).flatten(), Some(19_999));
    rig.press(keysym::HOME);
    rig.text("item0123");
    assert_eq!(
        rig.d
            .c
            .w
            .peek(st.selected)
            .flatten()
            .and_then(|i| st.entry(i))
            .map(|e| e.name.to_string()),
        Some("item01230".into())
    );
}

#[test]
fn fp_the_confirm_controls_carry_the_stages_flag_only_while_the_session_is_open() {
    let (mut rig, _ws, _) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::Read, FileScope::File);
    let flags = |rig: &Rig, role: Role, name: &str| {
        let n = rig.find(role, name);
        let r = rig.d.node_rect(n).unwrap();
        rig.d
            .hit([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5])
            .map(|h| h.4)
            .unwrap_or(0)
    };
    assert_ne!(
        flags(&rig, Role::Button, "Open") & lince_wire::hit_flags::PICK,
        0,
        "Open"
    );
    assert_ne!(
        flags(&rig, Role::ListItem, "notes.txt") & lince_wire::hit_flags::PICK,
        0,
        "an entry"
    );
    assert_eq!(
        flags(&rig, Role::Button, picker::CANCEL) & lince_wire::hit_flags::PICK,
        0,
        "Cancel is no confirm"
    );
    let _ = p;
}

#[test]
fn fp_without_the_programs_listing_the_picker_says_so_and_cancels() {
    let (mut rig, _ws, heard) = start(None);
    let p = ask(&mut rig, FileMode::Read, FileScope::File);
    assert_eq!(rig.value(Role::Label, picker::STATUS), picker::NO_FOLDERS);
    let open = rig.find(Role::Button, "Open");
    assert!(rig.d.c.w.rows.semantics[&open].disabled);
    rig.press(keysym::RETURN);
    assert_eq!(rig.value(Role::Label, picker::STATUS), picker::NO_FOLDERS);
    assert!(rig.picked.is_empty());
    rig.key(keysym::ESCAPE, Mods(0));
    assert_eq!(rig.picker_closed, [p]);
    assert_eq!(heard.borrow().len(), 1);
}

#[test]
fn fp_create_confirms_only_in_the_current_successfully_listed_folder() {
    let (mut rig, ws, _) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::Create, FileScope::File);
    let st = ws.picker_state(&rig.d.c.w, p).expect("open");
    let field = st.name_field.get().expect("a name field");
    let save = rig.find(Role::Button, "Save");
    assert!(!rig.d.c.w.rows.semantics[&save].disabled);
    rig.w().set_field_text(field, "draft.md");

    // A confirmation already in the same batch must not use the previous directory.
    picker::go(rig.w(), &st, PathBuf::from("/missing"), None);
    picker::choose(rig.w(), &st);
    rig.pump();
    assert!(rig.picked.is_empty() && rig.shown(p));
    assert!(rig.d.c.w.rows.semantics[&save].disabled);
    rig.focus(field);
    rig.press(keysym::RETURN);
    assert!(rig.picked.is_empty() && rig.shown(p));
    assert_eq!(
        rig.value(Role::Label, picker::STATUS),
        "This folder cannot be opened: No such folder"
    );

    let docs = PathBuf::from(HOME).join("Documents");
    picker::go(rig.w(), &st, docs.clone(), None);
    rig.pump();
    assert!(!rig.d.c.w.rows.semantics[&save].disabled);
    rig.w().set_field_text(field, "report.pdf");
    rig.focus(field);
    rig.press(keysym::RETURN);
    assert_eq!(rig.value(Role::Label, picker::STATUS), picker::NAME_TAKEN);
    assert!(rig.picked.is_empty() && rig.shown(p));
    rig.w().set_field_text(field, "draft.md");
    rig.focus(field);
    rig.press(keysym::RETURN);
    assert_eq!(rig.picked, [(p, vec![docs.join("draft.md")])]);
    assert!(!rig.shown(p));
}

/// A picker asked for a file to create (`FileMode::Create`, Content's C-121): it says so and
/// takes a name for the new file in the folder shown; a name that is no name of its own, or one
/// already taken there, is refused with the reason; a good one is handed over with the folder as
/// one path, for which the Program mints a create-only grant.
#[test]
fn fp_a_new_file_is_named_in_the_folder_shown_and_handed_over_as_one_path() {
    let (mut rig, ws, _heard) = start(Some(tree(3)));
    let p = ask(&mut rig, FileMode::Create, FileScope::File);
    assert!(rig.has(Role::Button, "Save"));
    let st = ws.picker_state(&rig.d.c.w, p).expect("open");
    let field = st.name_field.get().expect("a name field");
    let status = |rig: &mut Rig| {
        rig.d
            .c
            .w
            .peek(st.status)
            .unwrap_or_else(|| std::sync::Arc::from(""))
            .to_string()
    };
    for (typed, why) in [
        ("notes.txt", picker::NAME_TAKEN),
        ("../escape", picker::NAME_NEEDED),
        ("..", picker::NAME_NEEDED),
        ("  ", picker::NAME_NEEDED),
    ] {
        rig.w().set_field_text(field, typed);
        rig.pump();
        rig.click(Role::Button, "Save");
        assert_eq!(status(&mut rig), why, "{typed:?}");
        assert!(rig.picked.is_empty() && rig.shown(p), "nothing handed over");
    }
    assert!(
        picker::new_name("draft 2.md")
            && !picker::new_name("a/b")
            && !picker::new_name(&"x".repeat(256))
    );
    rig.w().set_field_text(field, " draft.md ");
    rig.pump();
    rig.click(Role::Button, "Save");
    assert_eq!(
        rig.picked,
        [(p, vec![PathBuf::from(format!("{HOME}/draft.md"))])]
    );
    assert!(!rig.shown(p), "the picker went");
}
