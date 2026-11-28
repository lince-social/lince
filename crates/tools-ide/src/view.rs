//! The IDE's rows: the toolbar, the question and conflict bars, the panel under them, the tabs,
//! the folders beside the text, and the status line. The text itself is the code editor's
//! (`lince_components::editor`), built for the tab that shows.

use crate::state::{self, Kept, Panel, REVIEW_LINES, TEXT_SIZE};
use crate::{INFO, OP_TOOLS, lang, project};
use lince_components::editor::{self, FindFocus};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::Mods;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, PANEL, SELECTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// Shift+Tab as X11 names it.
const ISO_LEFT_TAB: u32 = 0xfe20;

/// What a toolbar button does.
type Act = fn(&mut World, &Rc<Kept>);

pub(crate) fn build(w: &mut World, root: NodeIdx, k: &Rc<Kept>) {
    let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0).gap(4.0), Visual { fill: PANEL, ..Visual::NONE });
    toolbar(w, col, k);
    bars(w, col, k);
    panels(w, col, k);
    tabs(w, col, k);
    let body = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
    project::tree(w, body, k);
    let pane = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE);
    let offers = look::column(w, pane, 0.0);
    lang::offer_bar(w, offers, k);
    text(w, pane, k);
    let status = k.status;
    look::status(w, col, "IDE status", move |w| w.get(status));
    keys(w, root, k);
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
    let first: [(&str, Act); 12] = [
        ("Open…", |w, k| state::ask_open(w, k)),
        ("Save", |w, k| state::save(w, k)),
        ("Save as…", |w, k| state::ask_save_as(w, k)),
        ("Undo", |w, k| state::undo(w, k, false)),
        ("Redo", |w, k| state::undo(w, k, true)),
        ("Refresh", |w, k| state::refresh(w, k)),
        ("Close tab", |w, k| state::close(w, k)),
        ("Discard…", |w, k| state::discard(w, k)),
        ("Recover drafts", |w, k| state::recover(w, k)),
        ("Find", |w, k| state::find(w, k, FindFocus::Find)),
        ("Complete", |w, k| lang::complete(w, k)),
        ("Format", |w, k| lang::format(w, k, false)),
    ];
    let second: [(&str, Act); 4] = [
        ("Search files", |w, k| toggle(w, k, Panel::Search)),
        ("Settings", |w, k| toggle(w, k, Panel::Settings)),
        ("Language tools", |w, k| toggle(w, k, Panel::Tools)),
        ("Info", |w, k| toggle(w, k, Panel::Info)),
    ];
    for buttons in [&first[..], &second[..]] {
        let row = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(10.0).align(Align::Start, Align::Centre).clip(), Visual::NONE);
        for (name, act) in buttons {
            let (k1, act) = (k.clone(), *act);
            // The table is English text; a caption the catalogue has a key for is shown in the
            // interface's language.
            look::button(w, row, look::tr_text(name), move |w| act(w, &k1));
        }
    }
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
        let name = w.peek(k1.tabs).and_then(|t| t.iter().find(|t| t.source == source).map(|t| t.name.clone())).unwrap_or_else(|| Arc::from("this file"));
        let row = look::row(w, host, 12.0);
        look::label(w, row, BODY, INK, &format!("Save changes to {name} before closing?"));
        for (caption, answer) in [("Save and close", Some(true)), ("Discard changes", Some(false)), ("Cancel", None)] {
            let k2 = k1.clone();
            look::button(w, row, look::tr_text(caption), move |w| state::close_answer(w, &k2, answer));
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
        look::label(w, row, BODY, look::DANGER, "This file changed on disk under your edits.");
        let k2 = k1.clone();
        look::button(w, row, "Review disk", move |w| state::review(w, &k2));
        let k2 = k1.clone();
        look::button(w, row, "Keep local version", move |w| state::resolve(w, &k2, false));
        let k2 = k1.clone();
        look::button(w, row, "Use disk version", move |w| state::resolve(w, &k2, true));
        if let Some(disk) = w.get(k1.review) {
            let lines: Vec<&str> = disk.text.lines().take(REVIEW_LINES).collect();
            let more = disk.text.lines().count().saturating_sub(lines.len());
            let said = format!("Disk version{}\n{}", if more > 0 { format!(" (its first {REVIEW_LINES} lines; {more} more)") } else { String::new() }, lines.join("\n"));
            let frame = w.node(host, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(180.0)).scroll_y(), look::field_visual());
            let t = w.label(frame, LayoutStyle::default().w(Sizing::Fill(1.0)), lince_content::style::TextStyle { face: k1.face, ..look::text(SMALL, INK) }, &said);
            w.semantics(t, Semantics { role: Role::Label, name: Some("Disk version".into()), ..Default::default() });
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
            let frame = w.node(host, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(280.0)).scroll_y(), look::field_visual());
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
        move |w| Arc::from(if w.get(ignored) { "Ignored files: shown" } else { "Ignored files: hidden" }),
        move |w| {
            let on = w.peek(k1.ignored).unwrap_or(false);
            w.set(k1.ignored, !on);
            project::refresh(w, &k1);
        },
    );
}

/// The tabs: a press shows a file; "×" closes it. A file with unsaved edits is marked.
fn tabs(w: &mut World, col: NodeIdx, k: &Rc<Kept>) {
    let strip = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(4.0).align(Align::Start, Align::Centre).clip(), Visual::NONE);
    w.semantics(strip, Semantics { role: Role::TabList, name: Some("Open files".into()), ..Default::default() });
    let (k1, k2) = (k.clone(), k.clone());
    look::keyed(
        w,
        strip,
        move |w| w.get(k1.tabs).iter().map(|t| t.source.clone()).collect::<Vec<Arc<str>>>(),
        move |w, parent, source| tab(w, parent, &k2, source.clone()),
    );
}

fn tab(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, source: Arc<str>) -> NodeIdx {
    let cell = w.node(parent, NodeKind::Box, LayoutStyle::row().gap(2.0).align(Align::Start, Align::Centre), Visual::NONE);
    let name = w.peek(k.tabs).and_then(|t| t.iter().find(|t| t.source == source).map(|t| t.name.clone())).unwrap_or_else(|| Arc::from("file"));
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
    let n1 = name.clone();
    let label = w.bound_label(cell, LayoutStyle::default().pad(4.0), look::text(BODY, INK), move |w| if w.read(unsaved) { Arc::from(format!("{n1} •")) } else { n1.clone() });
    let (k1, s1) = (k.clone(), source.clone());
    w.on_click(label, lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| state::activate(w, &k1, s1.clone()))));
    w.rows.handlers.entry(label).or_default().focusable = true;
    let (k1, s1) = (k.clone(), source.clone());
    look::button(w, cell, "×", move |w| {
        state::activate(w, &k1, s1.clone());
        state::close(w, &k1);
    });
    // The tab that shows is marked, and says so.
    let (k1, s1) = (k.clone(), source);
    w.effect(move |w| {
        let on = w.get(k1.active).as_deref() == Some(&*s1);
        let name = name.clone();
        w.untrack(|w| {
            w.set_visual(cell, if on { Visual { fill: SELECTED, radius: 4.0, ..Visual::NONE } } else { Visual::NONE });
            w.semantics(label, Semantics { role: Role::Tab, name: Some(name), selected: Some(on), ..Default::default() });
        });
    });
    cell
}

/// The text of the tab that shows: the code editor on its document.
fn text(w: &mut World, pane: NodeIdx, k: &Rc<Kept>) {
    let host = w.node(pane, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE);
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(doc) = w.get(k1.active).and_then(|source| k1.docs.doc(&source)) else {
            look::paragraph(w, host, BODY, MUTED, "Open a file with “Open…”, or add a project folder and choose one.");
            return;
        };
        let build = editor::editor(doc.clone(), k1.face, TEXT_SIZE);
        build(w, k1.item, host);
        // The user chose this tab: the text takes the keyboard.
        if k1.want_focus.replace(false)
            && let Some(node) = doc.borrow().view_node(k1.item)
        {
            w.set_focus(Some(node));
        }
        // A project search's match waits for the text.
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
    w.rows.handlers.entry(root).or_default().key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods: Mods, _repeat| {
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
            // Escape drops the completions offered; any other Escape is not the IDE's.
            w.set(k1.lang.offer, None);
            state::focus_editor(w, &k1);
        } else {
            return false;
        }
        true
    }));
}
