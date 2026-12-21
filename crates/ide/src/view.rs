//! The IDE's rows: the toolbar, the question and conflict bars, the panel under them, the tabs,
//! the folders beside the text, and the status line. The text itself is the code editor's
//! (`lince_components::editor`), built for the tab that shows.

use crate::state::{self, Kept, Panel, REVIEW_LINES, TEXT_SIZE};
use crate::{INFO, OP_TOOLS, Root, lang, project};
use lince_components::editor::{self, FindFocus};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::Mods;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use lince_files::explorer;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Shift+Tab as X11 names it.
const ISO_LEFT_TAB: u32 = 0xfe20;

/// What a toolbar button does.
type Act = fn(&mut World, &Rc<Kept>);

pub(crate) fn build(w: &mut World, root: NodeIdx, k: &Rc<Kept>, explorers: &Rc<explorer::Store>) {
    let col = look::castle_frame(w, root, "IDE Castle");
    toolbar(w, col, k);
    bars(w, col, k);
    panels(w, col, k);
    tabs(w, col, k);
    let body = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(8.0)
            .clip(),
        Visual::NONE,
    );
    let side = sidebar(w, body, k, explorers);
    divider(w, body, side, k, explorers);
    let pane = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(4.0),
        Visual::NONE,
    );
    find_row(w, pane, k);
    let offers = look::column(w, pane, 0.0);
    lang::offer_bar(w, offers, k);
    text(w, pane, k);
    let status = k.status;
    look::status(w, col, "IDE status", move |w| w.get(status));
    keys(w, root, k);
}

/// The divider's width (the old Explorer's width and its limits are `state::SIDEBAR*`).
const DIVIDER: f32 = 6.0;
/// The old find row's fields: the find and replacement texts 150 wide, the line 65.
const FIND_W: f32 = 150.0;
const LINE_W: f32 = 65.0;
/// The line numbers' column, the text's start.
const GUTTER: f32 = 64.0;

/// The old IDE's embedded File Explorer: its folders are the project's (search, saving), a file
/// opened in it opens in a tab here.
fn sidebar(w: &mut World, body: NodeIdx, k: &Rc<Kept>, explorers: &Rc<explorer::Store>) -> NodeIdx {
    let roots = w.peek(k.roots).unwrap_or_default();
    let def = explorer::ExplorerDef {
        roots: roots
            .iter()
            .map(|r| explorer::Root {
                source: r.source.clone(),
                name: r.name.clone(),
            })
            .collect(),
        grid: false,
        ignored: w.peek(k.ignored).unwrap_or(false),
    };
    let k1 = k.clone();
    let side = explorer::embedded(
        explorers,
        w,
        k.item,
        body,
        &def,
        k.sidebar.get(),
        Rc::new(move |w: &mut World, f: explorer::OpenFile| state::open(w, &k1, f.place, f.name)),
    );
    let Some(listed) = explorers.roots(w, k.item) else {
        return side;
    };
    let k1 = k.clone();
    w.effect(move |w| {
        let next: Vec<Root> = w
            .get(listed)
            .iter()
            .map(|r| Root {
                source: r.source.clone(),
                name: r.name.clone(),
            })
            .collect();
        w.untrack(|w| {
            if w.peek(k1.roots).is_none_or(|now| *now != next) {
                w.set(k1.roots, Rc::new(next));
            }
        });
    });
    side
}

/// The old 6 px accent divider between the Explorer and the text: dragged sideways, it resizes
/// the Explorer between 180 and 600 px, and the width is saved with the IDE.
fn divider(
    w: &mut World,
    body: NodeIdx,
    side: NodeIdx,
    k: &Rc<Kept>,
    explorers: &Rc<explorer::Store>,
) {
    let n = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fixed(DIVIDER))
            .h(Sizing::Fill(1.0)),
        Visual {
            fill: look::ACCENT,
            ..Visual::NONE
        },
    );
    look::tip(w, n, "Drag to resize Explorer", false);
    let (k, explorers, from) = (
        k.clone(),
        explorers.clone(),
        std::cell::Cell::new(k.sidebar.get()),
    );
    w.on_held(
        n,
        Rc::new(
            move |w: &mut World, _, held: lince_content::held::Held| match held {
                lince_content::held::Held::Begin { .. } => from.set(k.sidebar.get()),
                lince_content::held::Held::Move { travel } => {
                    let width =
                        (from.get() + travel[0]).clamp(state::SIDEBAR_MIN, state::SIDEBAR_MAX);
                    if travel[0].is_finite() && width != k.sidebar.get() {
                        k.sidebar.set(width);
                        explorers.set_width(w, k.item, side, width);
                    }
                }
                lince_content::held::Held::End { .. } => {
                    if k.sidebar.get() != from.get() {
                        k.revision.set(k.revision.get() + 1);
                    }
                }
            },
        ),
    );
}

/// The old find row over the text, shown by "Find" (Ctrl+F, Ctrl+H, Ctrl+G): "Find text", "Find
/// next", "Previous", "Replacement text", "Replace", "Replace all", "Line number", "Go".
fn find_row(w: &mut World, pane: NodeIdx, k: &Rc<Kept>) {
    let host = look::column(w, pane, 0.0);
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(focus) = w.get(k1.finding) else {
            return;
        };
        let k = k1.clone();
        w.untrack(|w| {
            let row = look::wrap_row(w, host);
            let field =
                |w: &mut World, name: &str, width: f32, kept: &RefCell<Arc<str>>, max: usize| {
                    let initial = kept.borrow().clone();
                    look::input(
                        w,
                        row,
                        LayoutStyle::default().w(Sizing::Fixed(width)),
                        name,
                        &initial,
                        max,
                    )
                };
            let find = field(w, "Find text", FIND_W, &k.find_text, 4096);
            let k2 = k.clone();
            look::on_submit(w, find, move |w| find_step(w, &k2, find, true));
            let k2 = k.clone();
            look::button(w, row, "Find next", move |w| find_step(w, &k2, find, true));
            let k2 = k.clone();
            look::button(w, row, look::tr_text("Previous"), move |w| {
                find_step(w, &k2, find, false)
            });
            let with = field(w, "Replacement text", FIND_W, &k.replace_text, 4096);
            let k2 = k.clone();
            look::button(w, row, "Replace", move |w| {
                replace(w, &k2, find, with, false)
            });
            let k2 = k.clone();
            look::button(w, row, "Replace all", move |w| {
                replace(w, &k2, find, with, true)
            });
            let line = field(w, "Line number", LINE_W, &k.line_text, 10);
            let k2 = k.clone();
            let go = move |w: &mut World| {
                let Some((_, doc)) = k2.current(w) else {
                    return;
                };
                match w.field_text(line).unwrap_or("").trim().parse::<usize>() {
                    Ok(n) if n > 0 => {
                        editor::go_to_line(w, &doc, k2.item, n - 1);
                        state::focus_editor(w, &k2);
                    }
                    _ => state::say(w, &k2, "Enter a line number from 1"),
                }
            };
            look::on_submit(w, line, go.clone());
            look::button(w, row, "Go", go);
            for (n, kept) in [(find, 0), (with, 1), (line, 2)] {
                let k2 = k.clone();
                w.effect(move |w| {
                    let t: Arc<str> = w.field_value(n).map(|(t, _)| t).unwrap_or_default();
                    *[&k2.find_text, &k2.replace_text, &k2.line_text][kept].borrow_mut() = t;
                });
            }
            w.set_focus(Some(match focus {
                FindFocus::Find => find,
                FindFocus::Replace => with,
                FindFocus::Line => line,
            }));
        });
    });
}

/// The needle in field `find`, and its matches in the text that shows (char positions).
fn matches(
    w: &World,
    k: &Kept,
    find: NodeIdx,
) -> Option<(Rc<std::cell::RefCell<editor::Doc>>, usize, Vec<usize>)> {
    let needle = w.field_text(find).unwrap_or("");
    if needle.is_empty() {
        return None;
    }
    let (_, doc) = k.current(w)?;
    let len = needle.chars().count();
    let found = editor::search_with(&doc.borrow().rope, needle, editor::SearchOptions::default());
    Some((doc, len, found))
}

/// "Find next" and "Previous": the next match after the caret (or the one before it), selected.
fn find_step(w: &mut World, k: &Rc<Kept>, find: NodeIdx, forward: bool) {
    let Some((doc, len, found)) = matches(w, k, find) else {
        return;
    };
    if found.is_empty() {
        return state::say(w, k, "No matches");
    }
    let (start, end) = {
        let d = doc.borrow();
        match (d.selection(k.item), d.caret(k.item)) {
            (Some(r), _) => (r.start, r.end),
            (None, Some(c)) => (c.at, c.at),
            (None, None) => (0, 0),
        }
    };
    let at = if forward {
        let from = if end > start { start + 1 } else { start };
        found
            .iter()
            .copied()
            .find(|&m| m >= from)
            .unwrap_or(found[0])
    } else {
        found
            .iter()
            .rev()
            .copied()
            .find(|&m| m < start)
            .unwrap_or(found[found.len() - 1])
    };
    editor::select(w, &doc, k.item, at..at + len);
    state::say(w, k, &format!("{} matches", found.len()));
}

/// "Replace": the selected match takes the replacement, then the next is selected; "Replace all":
/// every match, as one undo step.
fn replace(w: &mut World, k: &Rc<Kept>, find: NodeIdx, with: NodeIdx, all: bool) {
    let Some((doc, len, found)) = matches(w, k, find) else {
        return;
    };
    let text = w.field_text(with).unwrap_or("").to_string();
    if all {
        let edits: Vec<(std::ops::Range<usize>, String)> =
            found.iter().map(|&m| (m..m + len, text.clone())).collect();
        editor::apply_edits(w, &doc, k.item, &edits);
        return state::say(w, k, &format!("Replaced {}", found.len()));
    }
    let selected = doc
        .borrow()
        .selection(k.item)
        .filter(|r| r.len() == len && found.binary_search(&r.start).is_ok());
    if let Some(r) = selected {
        editor::replace(w, &doc, k.item, r, &text);
    }
    find_step(w, k, find, true);
}

/// Shows panel `p`, or hides it when it shows.
fn toggle(w: &mut World, k: &Rc<Kept>, p: Panel) {
    let shown = w.peek(k.panel) == Some(p);
    if !shown && p == Panel::Tools {
        if !w.operation_allowed(OP_TOOLS) {
            return;
        }
        w.report_operation(k.item, OP_TOOLS);
    }
    k.project.focus.set(!shown && p == Panel::Search);
    w.set(k.panel, if shown { Panel::None } else { p });
}

fn toolbar(w: &mut World, col: NodeIdx, k: &Rc<Kept>) {
    let buttons: [(&str, Act); 17] = [
        ("Save", |w, k| state::save(w, k)),
        ("Compile RV32I", crate::firmware::build),
        ("Load firmware image", crate::firmware::load),
        ("Open…", |w, k| state::ask_open(w, k)),
        ("Save as…", |w, k| state::ask_save_as(w, k)),
        ("Undo", |w, k| state::undo(w, k, false)),
        ("Redo", |w, k| state::undo(w, k, true)),
        // The sidebar has its own Refresh action for the directory listing.
        ("Refresh file", |w, k| state::refresh(w, k)),
        ("Close tab", |w, k| state::close(w, k)),
        ("Discard…", |w, k| state::discard(w, k)),
        ("Recover drafts", |w, k| state::recover(w, k)),
        ("Find", |w, k| {
            let shown = w.peek(k.finding).flatten().is_some();
            w.set(k.finding, if shown { None } else { Some(FindFocus::Find) });
        }),
        ("Settings", |w, k| toggle(w, k, Panel::Settings)),
        ("Language tools", |w, k| toggle(w, k, Panel::Tools)),
        ("Complete code", |w, k| lang::complete(w, k)),
        ("Format", |w, k| lang::format(w, k, false)),
        ("Info", |w, k| toggle(w, k, Panel::Info)),
    ];
    let row = look::wrap_row(w, col);
    for (name, act) in buttons {
        let k1 = k.clone();
        look::button(w, row, look::tr_text(name), move |w| act(w, &k1));
    }
    lince_components::parts::credits(w, row, col, crate::credits::CREDITS);
    let k1 = k.clone();
    look::button(w, row, look::tr_text("Search files"), move |w| {
        toggle(w, &k1, Panel::Search)
    });
}

/// The question a tab with unsaved edits asks before it closes, and what a file that changed on
/// disk under unsaved edits offers.
fn bars(w: &mut World, col: NodeIdx, k: &Rc<Kept>) {
    let host = look::column(w, col, 4.0);
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(source) = w.get(k1.closing) else {
            return;
        };
        let name = w
            .peek(k1.tabs)
            .and_then(|t| {
                t.iter()
                    .find(|t| t.source == source)
                    .map(|t| t.name.clone())
            })
            .unwrap_or_else(|| Arc::from("this file"));
        let row = look::row(w, host, 12.0);
        look::label(
            w,
            row,
            BODY,
            INK,
            &format!("Save changes to {name} before closing?"),
        );
        for (caption, answer) in [
            ("Save and close", Some(true)),
            ("Discard changes", Some(false)),
            ("Cancel", None),
        ] {
            let k2 = k1.clone();
            look::button(w, row, look::tr_text(caption), move |w| {
                state::close_answer(w, &k2, answer)
            });
        }
    });
    let k1 = k.clone();
    let conflict = w.memo(move |w| {
        let Some(doc) = w.get(k1.active).and_then(|source| k1.docs.doc(&source)) else {
            return false;
        };
        let p = editor::pulse(w, &doc);
        w.get(p);
        doc.borrow().conflict()
    });
    let k1 = k.clone();
    w.effect(move |w| {
        if !w.read(conflict) {
            return;
        }
        let row = look::row(w, host, 12.0);
        look::label(
            w,
            row,
            BODY,
            look::DANGER,
            "This file changed on disk under your edits.",
        );
        let k2 = k1.clone();
        look::button(w, row, "Review disk", move |w| state::review(w, &k2));
        let k2 = k1.clone();
        look::button(w, row, "Keep local version", move |w| {
            state::resolve(w, &k2, false)
        });
        let k2 = k1.clone();
        look::button(w, row, "Use disk version", move |w| {
            state::resolve(w, &k2, true)
        });
        if let Some(disk) = w.get(k1.review) {
            let lines: Vec<&str> = disk.text.lines().take(REVIEW_LINES).collect();
            let more = disk.text.lines().count().saturating_sub(lines.len());
            let said = format!(
                "Disk version{}\n{}",
                if more > 0 {
                    format!(" (its first {REVIEW_LINES} lines; {more} more)")
                } else {
                    String::new()
                },
                lines.join("\n")
            );
            let frame = w.node(
                host,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(180.0))
                    .scroll_y(),
                look::field_visual(),
            );
            let t = w.label(
                frame,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                lince_content::style::TextStyle {
                    face: k1.face,
                    ..look::text(SMALL, INK)
                },
                &said,
            );
            w.semantics(
                t,
                Semantics {
                    role: Role::Label,
                    name: Some("Disk version".into()),
                    ..Default::default()
                },
            );
        }
    });
}

/// The panel under the toolbar: settings, the language tools, the project search, or the help.
fn panels(w: &mut World, col: NodeIdx, k: &Rc<Kept>) {
    let host = look::column(w, col, 4.0);
    let k1 = k.clone();
    w.effect(move |w| match w.get(k1.panel) {
        Panel::None => {}
        Panel::Settings => settings(w, host, &k1),
        Panel::Tools => lang::panel(w, host, &k1),
        Panel::Search => project::search_panel(w, host, &k1),
        Panel::Info => {
            let frame = w.node(
                host,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(280.0))
                    .scroll_y(),
                look::field_visual(),
            );
            look::paragraph(w, frame, SMALL, INK, INFO);
        }
    });
}

fn settings(w: &mut World, host: NodeIdx, k: &Rc<Kept>) {
    let row = look::row(w, host, 16.0);
    let (autosave, k1) = (k.autosave, k.clone());
    look::toggle(
        w,
        row,
        move |w| match w.get(autosave) {
            0 => Arc::from("Autosave: off"),
            s => Arc::from(format!("Autosave: {s} s")),
        },
        move |w| {
            let next = match w.peek(k1.autosave).unwrap_or(0) {
                0 => 2,
                2 => 5,
                _ => 0,
            };
            w.set(k1.autosave, next);
        },
    );
    let (ignored, k1) = (k.ignored, k.clone());
    look::toggle(
        w,
        row,
        move |w| {
            Arc::from(if w.get(ignored) {
                "Ignored files: shown"
            } else {
                "Ignored files: hidden"
            })
        },
        move |w| {
            let on = w.peek(k1.ignored).unwrap_or(false);
            w.set(k1.ignored, !on);
        },
    );
}

/// The tabs: a press shows a file. A file with unsaved edits is marked.
fn tabs(w: &mut World, col: NodeIdx, k: &Rc<Kept>) {
    let strip = look::wrap_row(w, col);
    w.semantics(
        strip,
        Semantics {
            role: Role::TabList,
            name: Some("Open files".into()),
            ..Default::default()
        },
    );
    let (k1, k2) = (k.clone(), k.clone());
    look::keyed(
        w,
        strip,
        move |w| {
            w.get(k1.tabs)
                .iter()
                .map(|t| t.source.clone())
                .collect::<Vec<Arc<str>>>()
        },
        move |w, parent, source| tab(w, parent, &k2, source.clone()),
    );
}

fn tab(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, source: Arc<str>) -> NodeIdx {
    let cell = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(2.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let name = w
        .peek(k.tabs)
        .and_then(|t| {
            t.iter()
                .find(|t| t.source == source)
                .map(|t| t.name.clone())
        })
        .unwrap_or_else(|| Arc::from("file"));
    let (k1, s1) = (k.clone(), source.clone());
    let unsaved = w.memo(move |w| {
        let Some(doc) = k1.docs.doc(&s1) else {
            return false;
        };
        let p = editor::pulse(w, &doc);
        w.get(p);
        let d = doc.borrow();
        d.dirty() || d.conflict()
    });
    let (n1, k1, s1) = (name.clone(), k.clone(), source.clone());
    let label = w.bound_label(
        cell,
        look::button_layout(),
        look::text(BODY, INK),
        move |w| {
            let on = w.get(k1.active).as_deref() == Some(&*s1);
            Arc::from(format!(
                "{}{n1}{}",
                if on { "› " } else { "" },
                if w.read(unsaved) { " *" } else { "" }
            ))
        },
    );
    w.set_visual(label, look::button_visual());
    let (k1, s1) = (k.clone(), source.clone());
    w.on_click(
        label,
        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
            state::activate(w, &k1, s1.clone())
        })),
    );
    w.rows.handlers.entry(label).or_default().focusable = true;
    let (k1, s1) = (k.clone(), source);
    w.effect(move |w| {
        let on = w.get(k1.active).as_deref() == Some(&*s1);
        let name = name.clone();
        w.untrack(|w| {
            w.semantics(
                label,
                Semantics {
                    role: Role::Tab,
                    name: Some(name),
                    selected: Some(on),
                    ..Default::default()
                },
            )
        });
    });
    cell
}

/// The text of the tab that shows: the code editor on its document.
fn text(w: &mut World, pane: NodeIdx, k: &Rc<Kept>) {
    let host = w.node(
        pane,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(doc) = w.get(k1.active).and_then(|source| k1.docs.doc(&source)) else {
            look::paragraph(
                w,
                host,
                BODY,
                MUTED,
                "Open a file with “Open…”, or add a project folder and choose one.",
            );
            return;
        };
        let build = editor::editor(doc.clone(), k1.face, TEXT_SIZE);
        build(w, k1.item, host);
        if let Some(view) = doc.borrow().view_node(k1.item) {
            w.code_gutter(view, GUTTER);
        }
        if k1.want_focus.replace(false)
            && let Some(node) = doc.borrow().view_node(k1.item)
        {
            w.set_focus(Some(node));
        }
        let p = editor::pulse(w, &doc);
        let k2 = k1.clone();
        w.effect(move |w| {
            w.get(p);
            w.untrack(|w| state::seek(w, &k2));
        });
    });
}

/// The IDE's keys, for what the focused control did not use.
fn keys(w: &mut World, root: NodeIdx, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.rows.handlers.entry(root).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _n, ks, mods: Mods, _repeat| {
            let (ctrl, shift) = (mods.has(Mods::CTRL), mods.has(Mods::SHIFT));
            let letter = |c: u8| ks == u32::from(c) || ks == u32::from(c.to_ascii_uppercase());
            if ctrl && shift && letter(b's') {
                state::ask_save_as(w, &k1);
            } else if ctrl && letter(b's') {
                state::save(w, &k1);
            } else if ctrl && letter(b'o') {
                state::ask_open(w, &k1);
            } else if ctrl && letter(b'w') {
                state::close(w, &k1);
            } else if ctrl && (ks == keysym::TAB || ks == ISO_LEFT_TAB) {
                state::cycle(w, &k1, shift || ks == ISO_LEFT_TAB);
            } else if ctrl && ks == 0x20 {
                lang::complete(w, &k1);
            } else if ctrl && shift && letter(b'i') {
                lang::format(w, &k1, false);
            } else if ctrl && shift && letter(b'f') {
                if w.peek(k1.panel) != Some(Panel::Search) {
                    toggle(w, &k1, Panel::Search);
                }
            } else if ctrl && letter(b'f') {
                state::find(w, &k1, FindFocus::Find);
            } else if ctrl && letter(b'h') {
                state::find(w, &k1, FindFocus::Replace);
            } else if ctrl && letter(b'g') {
                state::find(w, &k1, FindFocus::Line);
            } else if ks == keysym::ESCAPE && w.peek(k1.lang.offer).flatten().is_some() {
                w.set(k1.lang.offer, None);
                state::focus_editor(w, &k1);
            } else {
                return false;
            }
            true
        },
    ));
}
