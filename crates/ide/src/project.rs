//! The search through the project's files on disk. The project's folders are the embedded File
//! Explorer's (`view`): it lists them, opens their files in tabs and changes files.

use crate::MAX_ROOTS;
use crate::runs::{IdeRun, Match, Matches, place};
use crate::state::{self, Kept};
use lince_content::bus::MutationId;
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A match's row height: the old explorer's 30.
const ROW_H: f32 = 30.0;
/// The longest line of a match shown.
const MAX_LINE: usize = 160;

/// The project's state apart from the rows.
pub(crate) struct State {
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
        State {
            searching: Cell::new(None),
            matches: w.signal(Rc::default()),
            query: RefCell::new(Arc::from("")),
            case: w.signal(true),
            word: w.signal(false),
            focus: Cell::new(false),
        }
    }
}

/// "Search files": the lines of the project's files on disk that hold the needle.
pub(crate) fn search(w: &mut World, k: &Rc<Kept>, needle: &str) {
    let roots: Vec<Arc<str>> = w
        .peek(k.roots)
        .map(|r| r.iter().take(MAX_ROOTS).map(|r| r.source.clone()).collect())
        .unwrap_or_default();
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
    let run = IdeRun::Search {
        roots,
        query: Arc::from(needle),
        case: w.peek(k.project.case).unwrap_or(true),
        word: w.peek(k.project.word).unwrap_or(false),
        ignored: w.peek(k.ignored).unwrap_or(false),
    };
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
                let found = reply
                    .as_ref()
                    .and_then(|r| r.get::<Matches>())
                    .cloned()
                    .unwrap_or_default();
                let said = format!(
                    "{} matching lines on disk{}; unsaved edits use Find",
                    found.rows.len(),
                    if found.limited {
                        " · partial results, narrow the search"
                    } else {
                        ""
                    }
                );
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
    state::seek(w, k);
}

/// The project search's panel: the needle, how it compares, and what was found.
pub(crate) fn search_panel(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    let head = look::row(w, parent, 8.0);
    let initial = k.project.query.borrow().clone();
    let field = look::input(
        w,
        head,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        "Search in files",
        &initial,
        4096,
    );
    let k1 = k.clone();
    let go = move |w: &mut World| {
        let needle = w.field_text(field).unwrap_or("").to_string();
        search(w, &k1, &needle);
    };
    look::on_submit(w, field, go.clone());
    look::button(w, head, "Search files", go);
    for word in [false, true] {
        let s = if word { k.project.word } else { k.project.case };
        look::toggle(
            w,
            head,
            move |w| {
                Arc::from(match (word, w.get(s)) {
                    (false, true) => "Match case: on",
                    (false, false) => "Match case: off",
                    (true, true) => "Whole word: on",
                    (true, false) => "Whole word: off",
                })
            },
            move |w| {
                let on = w.peek(s).unwrap_or(false);
                w.set(s, !on);
            },
        );
    }
    if k.project.focus.replace(false) {
        w.set_focus(Some(field));
    }
    let matches = k.project.matches;
    let k1 = k.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle {
                padding: [4.0, 0.0, 4.0, 0.0],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(ROW_H))
                    .align(Align::Start, Align::Centre)
                    .clip()
            },
            Visual::NONE,
        );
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
                w.semantics(
                    row,
                    Semantics {
                        role: Role::ListItem,
                        name: Some(said),
                        set: Some((i as u32 + 1, rows.rows.len() as u32)),
                        ..Default::default()
                    },
                );
            });
        });
        let k2 = k1.clone();
        w.on_click(
            row,
            lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
                let m = w
                    .peek(matches)
                    .and_then(|r| r.rows.get(w.peek(index).unwrap_or(0) as usize).cloned());
                if let Some(m) = m {
                    open_match(w, &k2, &m);
                }
            })),
        );
        row
    });
    let n = w.peek(matches).map_or(0, |m| m.rows.len());
    let list = w.list(
        parent,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(180.0)),
        look::field_visual(),
        ListDef {
            count: n as u32,
            row_h: ROW_H,
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Matches in files".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.get(matches).rows.len();
        w.untrack(|w| w.set_list_count(list, n as u32));
    });
}
