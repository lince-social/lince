//! The dropdown (parity DD): a toggle showing the chosen entry, and a menu of choices that opens
//! as a popup above everything it overlaps (`05am` §3 steps 4–12).
//!
//! The toggle is a button named after the dropdown; its caption is the chosen entry's text, or the
//! placeholder. Activating it (a press, Enter, Space) opens or closes the menu; while the menu is
//! open, Tab or Down moves into it, Up and Down move between choices, Escape closes it and gives
//! the keyboard back to the toggle, and choosing an entry closes it, gives the keyboard back and
//! runs the dropdown's action. The menu's choices exist only while it is open, so they are never
//! in the Tab order while it is closed.

use crate::look::{self, ACCENT, BODY, INK, MUTED, SELECTED};
use crate::popup::{self, PopupDef};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{layer, ItemId, PopupSide};
use lince_content::world::{Builder, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Height of a choice in the menu.
pub const ROW_H: f32 = 32.0;
/// Choices shown before the menu scrolls.
pub const MAX_ROWS: usize = 8;
/// The menu is at least this wide, or as wide as its toggle.
pub const MIN_WIDTH: f32 = 160.0;
/// The marker after the caption.
pub const MARKER: &str = "▾";
/// What an empty menu says.
pub const NO_CHOICES: &str = "No choices";

/// How a dropdown is named and what it shows with nothing chosen.
#[derive(Clone, Copy, Debug)]
pub struct DropdownDef<'a> {
    /// The toggle's accessible name ("Condition", "Selected Area").
    pub name: &'a str,
    /// The caption while nothing is chosen ("Choose…", "No active outputs").
    pub placeholder: &'a str,
}

/// What a dropdown does with the index of the entry chosen.
pub type OnChoose = Rc<dyn Fn(&mut World, usize)>;

struct State {
    toggle: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
    choices: Memo<Vec<Arc<str>>>,
    selected: Memo<Option<usize>>,
    on_choose: OnChoose,
    /// The open menu's choice rows, in order.
    rows: RefCell<Vec<NodeIdx>>,
    title: Arc<str>,
}

/// A dropdown under `parent`, filling its width: `choices` and `selected` are read in
/// computations (tracked); `on_choose` runs with the index of the entry chosen. Returns the
/// toggle.
pub fn dropdown(
    w: &mut World,
    parent: NodeIdx,
    def: DropdownDef<'_>,
    choices: impl FnMut(&mut World) -> Vec<Arc<str>> + 'static,
    selected: impl FnMut(&mut World) -> Option<usize> + 'static,
    on_choose: impl Fn(&mut World, usize) + 'static,
) -> NodeIdx {
    let choices = w.memo(choices);
    let selected = w.memo(selected);
    let st = Rc::new(State { toggle: Cell::new(lince_content::rows::NIL), open: Cell::new(None), choices, selected, on_choose: Rc::new(on_choose), rows: RefCell::new(Vec::new()), title: Arc::from(def.name) });
    let toggle = w.node(parent, NodeKind::Box, LayoutStyle { padding: [10.0, 7.0, 10.0, 7.0], ..LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0).align(Align::Start, Align::Centre) }, look::control_visual());
    st.toggle.set(toggle);
    let placeholder: Arc<str> = Arc::from(def.placeholder);
    let caption = w.bound_label(toggle, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(BODY, INK), move |w| {
        let all = w.read(choices);
        match w.read(selected) {
            Some(i) if i < all.len() => all[i].clone(),
            _ => placeholder.clone(),
        }
    });
    // The caption is found by its text, and its text is its value.
    w.semantics(caption, Semantics { role: Role::Label, ..Default::default() });
    w.label(toggle, LayoutStyle::default(), look::text(BODY, ACCENT), MARKER);
    let s1 = st.clone();
    look::make_button(w, toggle, Some(def.name.into()), move |w| {
        if s1.open.get().is_some() { close(w, &s1) } else { open(w, &s1) }
    });
    // A combo box that says whether its menu is open (DD2, DD4).
    w.semantics(toggle, Semantics { role: Role::ComboBox, name: Some(def.name.into()), expanded: Some(false), ..Default::default() });
    let s2 = st.clone();
    look::on_key(w, toggle, move |w, _n, ks, _repeat| match ks {
        keysym::TAB | keysym::DOWN if s2.open.get().is_some() => {
            let rows = s2.rows.borrow().clone();
            let at = if ks == keysym::DOWN { w.untrack(|w| w.read(s2.selected)).filter(|i| *i < rows.len()).unwrap_or(0) } else { 0 };
            if let Some(&r) = rows.get(at) {
                w.set_focus(Some(r));
            }
            true
        }
        keysym::DOWN => {
            open(w, &s2);
            true
        }
        keysym::ESCAPE if s2.open.get().is_some() => {
            close(w, &s2);
            true
        }
        _ => false,
    });
    // New choices while the menu is open: it closes rather than show what is gone.
    let s3 = st.clone();
    let mut first = true;
    w.effect(move |w| {
        let _ = w.read(s3.choices);
        if !std::mem::take(&mut first) && s3.open.get().is_some() {
            w.untrack(|w| close(w, &s3));
        }
    });
    // The menu goes with the toggle's rows.
    let s4 = st.clone();
    w.on_cleanup(move |w| {
        if let Some(p) = s4.open.take() {
            popup::close(w, p);
        }
    });
    toggle
}

/// A dropdown over a fixed list of `options` whose chosen index is `value`.
pub fn select(w: &mut World, parent: NodeIdx, name: &str, options: Vec<Arc<str>>, value: Signal<usize>) -> NodeIdx {
    let opts = options.clone();
    dropdown(w, parent, DropdownDef { name, placeholder: "" }, move |_| opts.clone(), move |w| Some(w.get(value)), move |w, i| w.set(value, i))
}

fn open(w: &mut World, st: &Rc<State>) {
    let toggle = st.toggle.get();
    if !w.rows.is_live(toggle) {
        return;
    }
    let all = w.untrack(|w| w.read(st.choices));
    let shown = all.len().clamp(1, MAX_ROWS) as f32;
    let width = w.rows.lbox[toggle as usize].w.max(MIN_WIDTH);
    let size = [width, shown * (ROW_H + 2.0) + 8.0];
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, _item, root| menu(w, root, &s));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        s.open.set(None);
        s.rows.borrow_mut().clear();
        set_expanded(w, s.toggle.get(), false);
    });
    let p = popup::open(w, toggle, PopupDef { title: format!("{} choices", st.title), size, side: PopupSide::Below, layer: layer::MENU }, build, Some(on_close));
    st.open.set(p);
    set_expanded(w, toggle, p.is_some());
}

/// The toggle reports collapsed or expanded (DD4).
fn set_expanded(w: &mut World, toggle: NodeIdx, open: bool) {
    if let Some(sem) = w.rows.semantics.get_mut(&toggle) {
        sem.expanded = Some(open);
        w.sem_dirty.insert(toggle);
    }
}

fn close(w: &mut World, st: &State) {
    if let Some(p) = st.open.get() {
        popup::close(w, p);
    }
}

fn choose(w: &mut World, st: &Rc<State>, i: usize) {
    close(w, st);
    let toggle = st.toggle.get();
    w.set_focus(Some(toggle));
    (st.on_choose)(w, i);
}

/// The menu's rows, built in the popup's item.
fn menu(w: &mut World, root: NodeIdx, st: &Rc<State>) {
    let all = w.untrack(|w| w.read(st.choices));
    let chosen = w.untrack(|w| w.read(st.selected));
    let frame = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(4.0), look::floating_visual());
    look::block_input(w, frame);
    let list = if all.len() > MAX_ROWS { w.node(frame, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(2.0).scroll_y(), Visual::NONE) } else { w.node(frame, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE) };
    w.semantics(list, Semantics { role: Role::List, name: Some(format!("{} choices", st.title).into()), ..Default::default() });
    let mut rows = Vec::with_capacity(all.len());
    if all.is_empty() {
        look::label(w, list, BODY, MUTED, NO_CHOICES);
    }
    let n = all.len() as u32;
    for (i, text) in all.iter().enumerate() {
        let fill = if chosen == Some(i) { SELECTED } else { 0 };
        let b = w.node(list, NodeKind::Box, LayoutStyle { padding: [10.0, 7.0, 10.0, 7.0], ..LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(ROW_H)).align(Align::Start, Align::Centre) }, Visual { fill, radius: 4.0, ..Visual::NONE });
        w.label(b, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(BODY, INK), text);
        let s = st.clone();
        look::make_button(w, b, Some(text.clone()), move |w| choose(w, &s, i));
        if let Some(sem) = w.rows.semantics.get_mut(&b) {
            sem.set = Some((i as u32 + 1, n));
        }
        let s = st.clone();
        look::on_key(w, b, move |w, node, ks, _repeat| {
            let rows = s.rows.borrow().clone();
            let at = rows.iter().position(|r| *r == node).unwrap_or(0);
            let k = rows.len().max(1);
            let to = match ks {
                keysym::DOWN => (at + 1) % k,
                keysym::UP => (at + k - 1) % k,
                keysym::HOME => 0,
                keysym::END => k - 1,
                keysym::ESCAPE => {
                    close(w, &s);
                    let t = s.toggle.get();
                    w.set_focus(Some(t));
                    return true;
                }
                _ => return false,
            };
            if let Some(&r) = rows.get(to) {
                w.set_focus(Some(r));
            }
            true
        });
        rows.push(b);
    }
    *st.rows.borrow_mut() = rows;
}
