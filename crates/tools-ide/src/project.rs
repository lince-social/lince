//! The project: the folders the user added, as a tree whose files open in tabs, and the search
//! through their files on disk.
//!
//! A folder is listed by a run ([`IdeRun::List`]) the first time it is opened, and again after
//! "Refresh folders" or after it was closed and opened. Changes of files (new, rename, delete)
//! are the File Explorer's.

use crate::runs::{IdeRun, Listing, Match, Matches, place};
use crate::state::{self, Kept};
use crate::{MAX_ROOTS, Root};
use lince_content::bus::MutationId;
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The width of the folders' column.
pub(crate) const SIDEBAR: f32 = 270.0;
/// A tree row's height: the old embedded explorer's 30.
const ROW_H: f32 = 30.0;
/// A row's look: one of the old explorer's buttons, the file shown filled with the accent at the
/// old highlight's 35 % opacity.
fn row_visual(on: bool) -> Visual {
    Visual { fill: if on { look::faded(look::ACCENT, 89) } else { 0 }, ..look::button_visual() }
}
/// The most rows the tree shows (the rest of a very large folder is found by search).
const MAX_ROWS: usize = 20_000;
/// The longest line of a match shown.
const MAX_LINE: usize = 160;

/// One row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub place: Arc<str>,
    pub name: Arc<str>,
    pub depth: u16,
    pub directory: bool,
    pub root: bool,
}

/// A folder's entries, as far as they are known.
enum Listed {
    Loading(MutationId),
    Ready(Rc<Listing>),
    Failed(Arc<str>),
}

/// The project's state apart from the rows.
pub(crate) struct State {
    listings: RefCell<FxHashMap<Arc<str>, Listed>>,
    /// Bumped when a listing lands or is dropped.
    rev: Signal<u64>,
    rows: Signal<Rc<Vec<Row>>>,
    /// The search under way, what it found, and what was typed.
    searching: Cell<Option<MutationId>>,
    pub matches: Signal<Rc<Matches>>,
    pub query: RefCell<Arc<str>>,
    pub case: Signal<bool>,
    pub word: Signal<bool>,
    /// The search panel was just opened by the user.
    pub focus: Cell<bool>,
}

impl State {
    pub(crate) fn new(w: &mut World) -> State {
        State { listings: RefCell::default(), rev: w.signal(0), rows: w.signal(Rc::default()), searching: Cell::new(None), matches: w.signal(Rc::default()), query: RefCell::new(Arc::from("")), case: w.signal(true), word: w.signal(false), focus: Cell::new(false) }
    }
}

fn bump(w: &mut World, k: &Kept) {
    let n = w.peek(k.project.rev).unwrap_or(0);
    w.set(k.project.rev, n + 1);
}

/// Asks for the entries of `dir`.
fn list(w: &mut World, k: &Rc<Kept>, dir: Arc<str>) {
    let ignored = w.peek(k.ignored).unwrap_or(false);
    let id = w.run(Some(k.item), None, &IdeRun::List { dir: dir.clone(), ignored }.spec());
    k.project.listings.borrow_mut().insert(dir.clone(), Listed::Loading(id));
    let k2 = k.clone();
    w.on_run_end(id, move |w, state| {
        let listed = match state {
            RunState::Done(reply) => match reply.as_ref().and_then(|r| r.get::<Listing>()) {
                Some(l) => Listed::Ready(Rc::new(l.clone())),
                None => Listed::Failed(Arc::from("The folder's entries did not arrive")),
            },
            RunState::Failed(why) => Listed::Failed(why.clone()),
            _ => Listed::Failed(Arc::from("Stopped")),
        };
        // An answer for a listing that was dropped meanwhile is dropped too.
        let mut map = k2.project.listings.borrow_mut();
        if matches!(map.get(&dir), Some(Listed::Loading(i)) if *i == id) {
            map.insert(dir, listed);
            drop(map);
            bump(w, &k2);
        }
        w.forget_run(id);
    });
}

/// The rows the tree shows, and the open folders whose entries are not known yet.
fn flatten(k: &Kept, roots: &[Root], expanded: &std::collections::BTreeSet<Arc<str>>) -> (Vec<Row>, Vec<Arc<str>>) {
    fn walk(k: &Kept, dir: &Arc<str>, depth: u16, expanded: &std::collections::BTreeSet<Arc<str>>, rows: &mut Vec<Row>, missing: &mut Vec<Arc<str>>) {
        if depth > 64 || rows.len() >= MAX_ROWS {
            return;
        }
        let listing = match k.project.listings.borrow().get(dir) {
            Some(Listed::Ready(l)) => l.clone(),
            Some(Listed::Failed(why)) => {
                rows.push(Row { place: dir.clone(), name: why.clone(), depth, directory: false, root: false });
                return;
            }
            Some(Listed::Loading(_)) => return,
            None => {
                missing.push(dir.clone());
                return;
            }
        };
        for e in &listing.entries {
            if rows.len() >= MAX_ROWS {
                return;
            }
            let at = place::join(dir, &e.name);
            rows.push(Row { place: at.clone(), name: e.name.clone(), depth, directory: e.directory, root: false });
            if e.directory && expanded.contains(&at) {
                walk(k, &at, depth + 1, expanded, rows, missing);
            }
        }
    }
    let (mut rows, mut missing) = (Vec::new(), Vec::new());
    for r in roots {
        rows.push(Row { place: r.source.clone(), name: r.name.clone(), depth: 0, directory: true, root: true });
        if expanded.contains(&r.source) {
            walk(k, &r.source, 1, expanded, &mut rows, &mut missing);
        }
    }
    (rows, missing)
}

/// The tree's rows follow the folders, which of them are open and the listings that landed.
pub(crate) fn wire(w: &mut World, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.effect(move |w| {
        let (roots, expanded) = (w.get(k1.roots), w.get(k1.expanded));
        w.get(k1.project.rev);
        let (rows, missing) = flatten(&k1, &roots, &expanded);
        let k2 = k1.clone();
        w.untrack(|w| {
            for dir in missing {
                list(w, &k2, dir);
            }
            w.set(k2.project.rows, Rc::new(rows));
        });
    });
}

/// Every listing is read again ("Refresh folders", or the ignored files shown or hidden).
pub(crate) fn refresh(w: &mut World, k: &Rc<Kept>) {
    let gone: Vec<MutationId> = k.project.listings.borrow_mut().drain().filter_map(|(_, l)| if let Listed::Loading(id) = l { Some(id) } else { None }).collect();
    for id in gone {
        w.forget_run(id);
    }
    bump(w, k);
}

/// A press on a row: a folder opens or closes, a file opens in a tab.
fn activate(w: &mut World, k: &Rc<Kept>, row: &Row) {
    if row.directory {
        let mut open = w.peek(k.expanded).map(|e| (*e).clone()).unwrap_or_default();
        if !open.remove(&row.place) {
            open.insert(row.place.clone());
        } else {
            // Closed: its entries are read again the next time it opens.
            k.project.listings.borrow_mut().remove(&row.place);
        }
        w.set(k.expanded, Rc::new(open));
    } else if place::is_place(&row.place) && !place::rel_of(&row.place).is_empty() {
        state::open(w, k, row.place.clone(), row.name.clone());
    }
}

/// A folder leaves the project (its open files stay in their tabs).
fn remove_root(w: &mut World, k: &Rc<Kept>, source: &str) {
    let roots = w.peek(k.roots).unwrap_or_default();
    let next: Vec<Root> = roots.iter().filter(|r| &*r.source != source).cloned().collect();
    w.set(k.roots, Rc::new(next));
    k.project.listings.borrow_mut().retain(|dir, _| place::root_of(dir) != source);
}

/// The folders' column: "Add folder", "Refresh folders", and the tree.
pub(crate) fn tree(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    let col = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fixed(SIDEBAR)).h(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    let head = look::row(w, col, 8.0);
    look::label(w, head, BODY, INK, "Folders");
    let k1 = k.clone();
    look::button(w, head, "Add folder", move |w| state::ask_folder(w, &k1));
    let k1 = k.clone();
    look::button(w, head, "Refresh folders", move |w| refresh(w, &k1));
    let k1 = k.clone();
    let hint = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, MUTED), move |w| Arc::from(if w.get(k1.roots).is_empty() { "Add a project folder to browse and search its files" } else { "" }));
    w.semantics(hint, Semantics { role: Role::Label, ..Default::default() });
    let rows = k.project.rows;
    let k1 = k.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| tree_row(w, list, index, &k1));
    let n = w.peek(rows).map_or(0, |r| r.len());
    let list = w.list(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE, ListDef { count: n as u32, row_h: ROW_H, estimate: None }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("Project files".into()), ..Default::default() });
    w.effect(move |w| {
        let n = w.get(rows).len();
        w.untrack(|w| w.set_list_count(list, n as u32));
    });
}

fn tree_row(w: &mut World, list: NodeIdx, index: Signal<u32>, k: &Rc<Kept>) -> NodeIdx {
    let row = w.owner_node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(ROW_H)).align(Align::Start, Align::Centre).pad(4.0).clip(), row_visual(false));
    let indent = w.node(row, NodeKind::Box, LayoutStyle::default().fixed(0.0, 1.0), Visual::NONE);
    let name = w.label(row, LayoutStyle::default().w(Sizing::Fill(1.0)).clip(), look::text(BODY, INK), "");
    let remove = w.label(row, LayoutStyle::default().pad_xy(6.0, 0.0), look::text(BODY, INK), "");
    let k1 = k.clone();
    w.effect(move |w| {
        let (rows, i, expanded, active) = (w.get(k1.project.rows), w.get(index) as usize, w.get(k1.expanded), w.get(k1.active));
        w.untrack(|w| {
            let Some(r) = rows.get(i) else {
                w.set_text(name, Arc::from(""));
                w.set_text(remove, Arc::from(""));
                w.set_visual(row, Visual::NONE);
                w.set_visual(remove, Visual::NONE);
                return w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
            };
            w.set_visual(remove, if r.root { look::button_visual() } else { Visual::NONE });
            let open = r.directory && expanded.contains(&r.place);
            let mark = if !r.directory { "" } else if open { "▾ " } else { "▸ " };
            w.set_layout(indent, LayoutStyle::default().fixed(f32::from(r.depth) * 14.0, 1.0));
            w.set_text(name, format!("{mark}{}", r.name).into());
            w.set_text(remove, Arc::from(if r.root { "×" } else { "" }));
            w.semantics(remove, Semantics { role: if r.root { Role::Button } else { Role::Label }, name: r.root.then(|| format!("Remove {} from the project", r.name).into()), ..Default::default() });
            w.semantics(row, Semantics { role: Role::ListItem, name: Some(r.name.clone()), set: Some((i as u32 + 1, rows.len() as u32)), expanded: r.directory.then_some(open), ..Default::default() });
            // The file the editor shows is marked.
            let shown = !r.directory && active.as_deref() == Some(&*r.place);
            w.set_visual(row, row_visual(shown));
        });
    });
    let k1 = k.clone();
    w.on_click(
        row,
        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
            let row = w.peek(k1.project.rows).and_then(|r| r.get(w.peek(index).unwrap_or(0) as usize).cloned());
            if let Some(r) = row {
                activate(w, &k1, &r);
            }
        })),
    );
    let k1 = k.clone();
    w.on_click(
        remove,
        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
            let row = w.peek(k1.project.rows).and_then(|r| r.get(w.peek(index).unwrap_or(0) as usize).cloned());
            if let Some(r) = row.filter(|r| r.root) {
                remove_root(w, &k1, &r.place);
            }
        })),
    );
    row
}

/// "Search files": the lines of the project's files on disk that hold the needle.
pub(crate) fn search(w: &mut World, k: &Rc<Kept>, needle: &str) {
    let roots: Vec<Arc<str>> = w.peek(k.roots).map(|r| r.iter().take(MAX_ROOTS).map(|r| r.source.clone()).collect()).unwrap_or_default();
    if roots.is_empty() {
        return state::say(w, k, "Add a folder to search");
    }
    if needle.is_empty() || needle.len() > 4096 || needle.contains(['\r', '\n']) {
        return state::say(w, k, "Enter one line of search text, up to 4096 bytes");
    }
    if let Some(id) = k.project.searching.take() {
        w.forget_run(id);
    }
    *k.project.query.borrow_mut() = Arc::from(needle);
    let run = IdeRun::Search { roots, query: Arc::from(needle), case: w.peek(k.project.case).unwrap_or(true), word: w.peek(k.project.word).unwrap_or(false), ignored: w.peek(k.ignored).unwrap_or(false) };
    let id = w.run(Some(k.item), None, &run.spec());
    k.project.searching.set(Some(id));
    w.set(k.project.matches, Rc::default());
    state::say(w, k, "Searching files on disk…");
    let k2 = k.clone();
    w.on_run_end(id, move |w, state| {
        if k2.project.searching.get() != Some(id) {
            return;
        }
        k2.project.searching.set(None);
        match state {
            RunState::Done(reply) => {
                let found = reply.as_ref().and_then(|r| r.get::<Matches>()).cloned().unwrap_or_default();
                let said = format!("{} matching lines on disk{}; unsaved edits use Find", found.rows.len(), if found.limited { " · partial results, narrow the search" } else { "" });
                w.set(k2.project.matches, Rc::new(found));
                state::say(w, &k2, &said);
            }
            RunState::Failed(why) => state::say(w, &k2, why),
            _ => state::say(w, &k2, "Search stopped"),
        }
        w.forget_run(id);
    });
}

/// A match is opened in a tab, the caret on it once the text is there.
fn open_match(w: &mut World, k: &Rc<Kept>, m: &Match) {
    *k.target.borrow_mut() = Some((m.file.clone(), m.line, m.column));
    state::open(w, k, m.file.clone(), Arc::from(place::name_of(&m.file)));
    // A file that shows already has its text.
    state::seek(w, k);
}

/// The project search's panel: the needle, how it compares, and what was found.
pub(crate) fn search_panel(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    let head = look::row(w, parent, 8.0);
    let initial = k.project.query.borrow().clone();
    let field = look::input(w, head, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), "Search in files", &initial, 4096);
    let k1 = k.clone();
    let go = move |w: &mut World| {
        let needle = w.field_text(field).unwrap_or("").to_string();
        search(w, &k1, &needle);
    };
    look::on_submit(w, field, go.clone());
    look::button(w, head, "Search files", go);
    for word in [false, true] {
        let s = if word { k.project.word } else { k.project.case };
        look::toggle(w, head, move |w| Arc::from(match (word, w.get(s)) {
            (false, true) => "Match case: on",
            (false, false) => "Match case: off",
            (true, true) => "Whole word: on",
            (true, false) => "Whole word: off",
        }), move |w| {
            let on = w.peek(s).unwrap_or(false);
            w.set(s, !on);
        });
    }
    // Opened by the user (the button, Ctrl+Shift+F): the needle takes the keyboard.
    if k.project.focus.replace(false) {
        w.set_focus(Some(field));
    }
    let matches = k.project.matches;
    let k1 = k.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle { padding: [4.0, 0.0, 4.0, 0.0], ..LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(ROW_H)).align(Align::Start, Align::Centre).clip() }, Visual::NONE);
        let text = w.label(row, LayoutStyle::default(), look::text(SMALL, INK), "");
        w.effect(move |w| {
            let (rows, i) = (w.get(matches), w.get(index) as usize);
            w.untrack(|w| {
                let said: Arc<str> = match rows.rows.get(i) {
                    Some(m) => {
                        let line: String = m.text.trim().chars().take(MAX_LINE).collect();
                        format!("{}:{}  {line}", place::rel_of(&m.file), m.line + 1).into()
                    }
                    None => Arc::from(""),
                };
                w.set_text(text, said.clone());
                w.semantics(row, Semantics { role: Role::ListItem, name: Some(said), set: Some((i as u32 + 1, rows.rows.len() as u32)), ..Default::default() });
            });
        });
        let k2 = k1.clone();
        w.on_click(
            row,
            lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
                let m = w.peek(matches).and_then(|r| r.rows.get(w.peek(index).unwrap_or(0) as usize).cloned());
                if let Some(m) = m {
                    open_match(w, &k2, &m);
                }
            })),
        );
        row
    });
    let n = w.peek(matches).map_or(0, |m| m.rows.len());
    let list = w.list(parent, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(180.0)), look::field_visual(), ListDef { count: n as u32, row_h: ROW_H, estimate: None }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("Matches in files".into()), ..Default::default() });
    w.effect(move |w| {
        let n = w.get(matches).rows.len();
        w.untrack(|w| w.set_list_count(list, n as u32));
    });
}
