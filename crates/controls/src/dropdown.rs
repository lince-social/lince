//! The dropdown (parity DD): a toggle showing the chosen entry, and a menu of choices that opens
//! as a popup above everything it overlaps (`05am` §3 steps 4–12).
//!
//! The toggle is a button named after the dropdown; its caption is the chosen entry's text, or the
//! placeholder. Activating it (a press, Enter, Space) opens or closes the menu; while the menu is
//! open, Tab or Down moves into it, Up and Down move between choices, Escape closes it and gives
//! the keyboard back to the toggle, and choosing an entry closes it, gives the keyboard back and
//! runs the dropdown's action. The menu's choices exist only while it is open, so they are never
//! in the Tab order while it is closed.
//!
//! A page built again while a menu is open (an answer that changed what the page shows) keeps the
//! menu open: the dropdown of the same name the new page makes in the same item takes it over,
//! with the new choices and the keyboard on the choice (or the toggle) it was on
//! (`Handover`).

use crate::look::{self, BODY, INK, MUTED};
use crate::popup::{self, PopupDef};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Mods, PopupSide, layer};
use lince_content::world::{Builder, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Minimum height of a choice in the menu.
pub const ROW_H: f32 = 32.0;
/// Choices shown before the menu scrolls.
pub const MAX_ROWS: usize = 8;
/// The menu is at least this wide, or as wide as its toggle.
pub const MIN_WIDTH: f32 = 160.0;
/// The marker after the caption.
pub const MARKER: &str = "▾";
/// What an empty menu says.
pub const NO_CHOICES: &str = "No choices";
/// Past this many choices the menu is a virtual list: only the rows in view exist, and the
/// keyboard stays on the list, moving a highlight (a menu of thousands opens as fast as one of
/// tens).
pub const LONG_MENU: usize = 64;

const FRAME_PAD: f32 = 4.0;
const ROW_GAP: f32 = 2.0;
const ROW_PAD: f32 = look::CHOICE_PAD[1] - look::LINE;

/// Size virtual rows and their popup from the same local text and spacing scales.
pub fn row_height(w: &World, item: ItemId) -> f32 {
    let theme = w.theme_of(item);
    ROW_H.max(
        (BODY * look::LINE_HEIGHT * theme.font() + 2.0 * (ROW_PAD * theme.padding() + look::LINE))
            .ceil(),
    )
}

/// Shared inset and alignment for a choice, including searchable pickers.
fn choice_layout() -> LayoutStyle {
    LayoutStyle::row()
        .w(Sizing::Fill(1.0))
        .pad_xy(look::CHOICE_PAD[0], ROW_PAD)
        .gap(look::ROW_GAP[0])
        .align(Align::Start, Align::Centre)
}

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

pub type PreviewChoice = Rc<dyn Fn(&mut World, Option<usize>)>;

// The toggle, popup and virtual rows read one snapshot. Moving the
// keyboard or changing the selection must not clone every choice.
type Choices = Rc<[Arc<str>]>;

struct State {
    preview: Option<PreviewChoice>,
    toggle: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
    /// Whether the menu is open, for the computation that follows the keyboard while it is.
    is_open: Signal<bool>,
    choices: Memo<Choices>,
    selected: Memo<Option<usize>>,
    /// The popup owns this copy. It can outlive the toggle for one handover turn.
    current: Cell<Option<Signal<Option<usize>>>>,
    on_choose: OnChoose,
    /// The open menu's choice rows, in order.
    rows: RefCell<Vec<NodeIdx>>,
    /// A long menu's list and its highlighted choice, while it is open.
    long: Cell<Option<(NodeIdx, Signal<usize>)>>,
    title: Arc<str>,
    /// The item the toggle is in.
    item: Cell<ItemId>,
    /// The open menu's choices, as it shows them.
    shown: RefCell<Choices>,
}

/// Where the keyboard was in a menu handed over.
#[derive(Clone, Debug, PartialEq)]
enum Kept {
    Toggle,
    Choice(Arc<str>),
    Elsewhere,
}

/// A menu that was open when its dropdown went with the page that held it: the popup, still
/// shown, for the dropdown of the same name the page makes again in the same item. Taken within
/// the turn that made it; one not taken closes in the next turn.
struct Handover {
    item: ItemId,
    name: Arc<str>,
    popup: ItemId,
    kept: Kept,
}

thread_local! {
    static HANDOVER: RefCell<Vec<Handover>> = const { RefCell::new(Vec::new()) };
}

/// The menu handed over to a dropdown named `name` in `item`, if one waits.
fn take_handover(item: ItemId, name: &str) -> Option<Handover> {
    HANDOVER.with(|h| {
        let mut h = h.borrow_mut();
        let i = h.iter().position(|o| o.item == item && &*o.name == name)?;
        Some(h.swap_remove(i))
    })
}

/// Where the keyboard is in dropdown `st`'s open menu.
fn kept(w: &World, st: &State) -> Kept {
    let Some(n) = w.focus.map(|f| f.1) else {
        return Kept::Elsewhere;
    };
    if n == st.toggle.get() {
        return Kept::Toggle;
    }
    let shown = st.shown.borrow();
    if let Some(i) = st.rows.borrow().iter().position(|r| *r == n) {
        return shown.get(i).cloned().map_or(Kept::Elsewhere, Kept::Choice);
    }
    match st.long.get() {
        Some((list, hl)) if list == n => w
            .peek(hl)
            .and_then(|i| shown.get(i).cloned())
            .map_or(Kept::Elsewhere, Kept::Choice),
        _ => Kept::Elsewhere,
    }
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
    with_preview(w, parent, def, choices, selected, on_choose, None)
}

/// A pointer preview follows the actual choice, including recycled list rows.
pub fn with_preview(
    w: &mut World,
    parent: NodeIdx,
    def: DropdownDef<'_>,
    mut choices: impl FnMut(&mut World) -> Vec<Arc<str>> + 'static,
    selected: impl FnMut(&mut World) -> Option<usize> + 'static,
    on_choose: impl Fn(&mut World, usize) + 'static,
    preview: Option<PreviewChoice>,
) -> NodeIdx {
    let choices = w.memo(move |w| Choices::from(choices(w)));
    let selected = w.memo(selected);
    let is_open = w.signal(false);
    let st = Rc::new(State {
        preview,
        toggle: Cell::new(lince_content::rows::NIL),
        open: Cell::new(None),
        is_open,
        choices,
        selected,
        current: Cell::new(None),
        on_choose: Rc::new(on_choose),
        rows: RefCell::new(Vec::new()),
        long: Cell::new(None),
        title: Arc::from(def.name),
        item: Cell::new(0),
        shown: RefCell::default(),
    });
    let toggle = w.node(
        parent,
        NodeKind::Box,
        choice_layout()
            .pad_xy(look::CHOICE_PAD[0], look::CHOICE_PAD[1])
            .min_h(ROW_H),
        look::control_visual(),
    );
    st.toggle.set(toggle);
    st.item.set(w.rows.item[toggle as usize]);
    let placeholder: Arc<str> = Arc::from(def.placeholder);
    let shown = w.memo(move |w| {
        let all = w.read(choices);
        match w.read(selected) {
            Some(i) if i < all.len() => all[i].clone(),
            _ => placeholder.clone(),
        }
    });
    let caption = w.bound_label(
        toggle,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(BODY, INK),
        move |w| w.read(shown),
    );
    w.semantics(
        caption,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    w.label(
        toggle,
        LayoutStyle::default(),
        look::text(BODY, INK),
        MARKER,
    );
    let s1 = st.clone();
    look::make_button(w, toggle, Some(def.name.into()), move |w| {
        if s1.open.get().is_some() {
            close(w, &s1)
        } else {
            open(w, &s1)
        }
    });
    bind_combo_box(w, toggle, def.name, shown);
    let tab = st.clone();
    w.rows.handlers.entry(toggle).or_default().key_mods =
        Some(Rc::new(move |w, _, ks, mods, _| {
            if tab.open.get().is_none() || !matches!(ks, keysym::TAB | keysym::ISO_LEFT_TAB) {
                return false;
            }
            if ks == keysym::TAB && !mods.has(Mods::SHIFT) && focus_choice(w, &tab, 0) {
                return true;
            }
            // Empty menus and reverse Tab continue in the surrounding form.
            close(w, &tab);
            false
        }));
    let s2 = st.clone();
    look::on_key(w, toggle, move |w, _n, ks, _repeat| match ks {
        keysym::DOWN if s2.open.get().is_some() => {
            let at = w
                .untrack(|w| w.read(s2.selected))
                .filter(|&i| i < s2.shown.borrow().len())
                .unwrap_or(0);
            focus_choice(w, &s2, at)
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
    let state = st.clone();
    w.effect(move |w| {
        let selected = w.read(state.selected);
        if let Some(current) = state.current.get() {
            w.set(current, selected);
        }
    });
    let s3 = st.clone();
    let mut first = true;
    w.effect(move |w| {
        let _ = w.read(s3.choices);
        if !std::mem::take(&mut first) && s3.open.get().is_some() {
            w.untrack(|w| {
                let inside = w.focus.is_some_and(|(item, _)| Some(item) == s3.open.get());
                close(w, &s3);
                if inside {
                    w.set_focus(Some(s3.toggle.get()));
                }
            });
        }
    });
    let s5 = st.clone();
    w.effect(move |w| {
        if !w.get(s5.is_open) {
            return;
        }
        let Some(n) = w.focus_tracked() else { return };
        w.untrack(|w| {
            let inside = n == s5.toggle.get()
                || !w.rows.is_live(n)
                || s5.open.get() == Some(w.rows.item[n as usize]);
            if !inside {
                close(w, &s5);
            }
        });
    });
    let s4 = st.clone();
    w.on_cleanup(move |w| {
        // Its page is being built again, or has gone: an open menu is left shown for the
        // dropdown the new page makes (it takes it in this turn), and closes in the next turn
        // when none does. Until then it still answers: a choice or Escape in it closes it.
        let Some(popup) = s4.open.get() else { return };
        let (item, name) = (s4.item.get(), s4.title.clone());
        let kept = kept(w, &s4);
        // Its toggle's row is released with the page and may be reused: the menu's closing
        // must not mark that row collapsed.
        s4.toggle.set(lince_content::rows::NIL);
        HANDOVER.with(|h| {
            h.borrow_mut().push(Handover {
                item,
                name: name.clone(),
                popup,
                kept,
            })
        });
        w.after(0, move |w| {
            if take_handover(item, &name).is_some() && popup::is_open(popup) {
                popup::close(w, popup);
            }
        });
    });
    if let Some(h) = take_handover(st.item.get(), def.name) {
        // The new toggle is laid out at the end of this turn: the menu opens under it in the
        // next, and the one handed over closes in the same transaction.
        let s6 = st.clone();
        w.after(0, move |w| take_over(w, &s6, h));
    }
    toggle
}

/// Dropdown `st` takes over menu `h` from the one its page replaced: its own menu opens with its
/// choices, the keyboard back on the choice it was on (or the toggle), and `h`'s popup closes.
/// Nothing opens when that menu closed meanwhile (a choice made in it, Escape, a press outside).
fn take_over(w: &mut World, st: &Rc<State>, h: Handover) {
    if !popup::is_open(h.popup) {
        return;
    }
    popup::close(w, h.popup);
    if st.open.get().is_some() {
        return;
    }
    open(w, st);
    if st.open.get().is_none() {
        return;
    }
    let at = match &h.kept {
        Kept::Choice(c) => st.shown.borrow().iter().position(|s| s == c),
        Kept::Toggle | Kept::Elsewhere => None,
    };
    if !at.is_some_and(|i| focus_choice(w, st, i)) && h.kept != Kept::Elsewhere {
        w.set_focus(Some(st.toggle.get()));
    }
}

fn focus_choice(w: &mut World, st: &State, i: usize) -> bool {
    if let Some((list, hl)) = st.long.get() {
        w.set(hl, i);
        w.list_scroll_to(list, i as u32);
        w.set_focus(Some(list));
    } else if let Some(&row) = st.rows.borrow().get(i) {
        w.set_focus(Some(row));
        // Handovers can happen outside keyboard dispatch.
        w.reveal_after_layout(row);
    } else {
        return false;
    }
    true
}

/// A dropdown over a fixed list of `options` whose chosen index is `value`.
pub fn select(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    options: Vec<Arc<str>>,
    value: Signal<usize>,
) -> NodeIdx {
    dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: "",
        },
        move |_| options.clone(),
        move |w| Some(w.get(value)),
        move |w, i| w.set(value, i),
    )
}

fn open(w: &mut World, st: &Rc<State>) {
    let toggle = st.toggle.get();
    if !w.rows.is_live(toggle) {
        return;
    }
    let all = w.untrack(|w| w.read(st.choices));
    let shown = all.len().clamp(1, MAX_ROWS) as f32;
    let width = w.rows.lbox[toggle as usize].w.max(MIN_WIDTH);
    let theme = w.theme_of(st.item.get());
    let row_h = row_height(w, st.item.get());
    let height = shown * row_h
        + (shown - 1.0) * ROW_GAP * theme.spacing()
        + 2.0 * (FRAME_PAD * theme.padding() + look::LINE);
    let size = [width, height];
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, _item, root| menu(w, root, &s, row_h));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        s.open.set(None);
        s.rows.borrow_mut().clear();
        s.shown.take();
        s.long.set(None);
        s.current.set(None);
        w.set(s.is_open, false);
        set_expanded(w, s.toggle.get(), false);
    });
    let p = popup::open(
        w,
        toggle,
        PopupDef {
            title: format!("{} choices", st.title),
            size,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close.clone()),
    );
    if p.is_none() {
        // Placement can fail after the popup has built and owned its signals.
        on_close(w);
        return;
    }
    st.open.set(p);
    w.set(st.is_open, true);
    set_expanded(w, toggle, true);
}

/// Give regular dropdowns and custom search pickers the same accessible
/// name, current value and expansion state. The caption and value share a memo.
pub fn bind_combo_box(w: &mut World, toggle: NodeIdx, name: &str, shown: Memo<Arc<str>>) {
    w.semantics(
        toggle,
        Semantics {
            role: Role::ComboBox,
            name: Some(name.into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let value = w.read(shown);
        if let Some(sem) = w.rows.semantics.get_mut(&toggle) {
            sem.value = Some(value);
            w.sem_dirty.insert(toggle);
        }
    });
}

/// The toggle reports collapsed or expanded (DD4).
pub fn set_expanded(w: &mut World, toggle: NodeIdx, open: bool) {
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
fn menu(w: &mut World, root: NodeIdx, st: &Rc<State>, row_h: f32) {
    let all = w.untrack(|w| w.read(st.choices));
    let chosen = w.untrack(|w| w.read(st.selected));
    let current = w.signal(chosen);
    st.current.set(Some(current));
    st.shown.replace(all.clone());
    if let Some(preview) = st.preview.clone() {
        w.on_cleanup(move |w| preview(w, None));
    }
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(FRAME_PAD),
        look::floating_visual(),
    );
    look::block_input(w, frame);
    if all.len() > LONG_MENU {
        return long_menu(w, frame, st, all, current, row_h);
    }
    // Wrapped labels or a constrained viewport can overflow even a short list.
    let list = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(ROW_GAP)
            .scroll_y(),
        Visual::NONE,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(format!("{} choices", st.title).into()),
            ..Default::default()
        },
    );
    let mut rows = Vec::with_capacity(all.len());
    if all.is_empty() {
        look::label(w, list, BODY, MUTED, NO_CHOICES);
    }
    let n = all.len() as u32;
    for (i, text) in all.iter().enumerate() {
        let b = w.node(
            list,
            NodeKind::Box,
            choice_layout().min_h(row_h),
            Visual::NONE,
        );
        let s = st.clone();
        look::make_button(w, b, Some(text.clone()), move |w| choose(w, &s, i));
        if let Some(sem) = w.rows.semantics.get_mut(&b) {
            sem.set = Some((i as u32 + 1, n));
        }
        let preview = st.preview.clone();
        look::choice(
            w,
            b,
            move |w| w.get(current) == Some(i),
            |_| false,
            move |w, over| {
                if let Some(f) = &preview {
                    f(w, over.then_some(i));
                }
            },
        );
        w.label(
            b,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            text,
        );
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
    if let Some(&row) = chosen.and_then(|i| rows.get(i)) {
        w.reveal_after_layout(row);
    }
    *st.rows.borrow_mut() = rows;
}

fn virtual_row(w: &mut World, list: NodeIdx, row_h: f32) -> NodeIdx {
    w.owner_node(
        list,
        NodeKind::Box,
        choice_layout().h(Sizing::Fixed(row_h)).clip(),
        Visual::NONE,
    )
}

/// A focusable result in a searchable picker. The full row is the target.
/// When a list recycles it, the name, tooltip and saved state move together.
pub fn picker_row(
    w: &mut World,
    list: NodeIdx,
    row_h: f32,
    value: impl FnMut(&mut World) -> (Arc<str>, bool) + 'static,
    choose: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let row = virtual_row(w, list, row_h);
    let value = w.memo(value);
    look::make_button(w, row, None, choose);
    look::choice(w, row, move |w| w.read(value).1, |_| false, |_, _| {});
    look::tip_label(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(BODY, INK),
        false,
        move |w| {
            let name = w.read(value).0;
            if let Some(sem) = w.rows.semantics.get_mut(&row) {
                sem.name = Some(name.clone());
                w.sem_dirty.insert(row);
            }
            name
        },
    );
    row
}

/// A long menu (more than [`LONG_MENU`] choices): a virtual list whose rows exist only in view.
/// The keyboard stays on the list and moves a highlight (Up, Down, Home, End, Page Up and Page
/// Down; Return or Space chooses it; Escape closes). Only mounted rows follow the cursor.
fn long_menu(
    w: &mut World,
    frame: NodeIdx,
    st: &Rc<State>,
    all: Choices,
    current: Signal<Option<usize>>,
    row_h: f32,
) {
    let chosen = w.peek(current).flatten();
    let n = all.len();
    let hl = w.signal(chosen.filter(|i| *i < n).unwrap_or(0));
    let (a, s) = (all, st.clone());
    let build: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            let row = virtual_row(w, list, row_h);
            let preview = s.preview.clone();
            look::choice(
                w,
                row,
                move |w| w.get(current) == Some(w.get(index) as usize),
                move |w| w.get(hl) == w.get(index) as usize && w.focus_tracked() == Some(list),
                move |w, over| {
                    if let Some(f) = &preview {
                        let i = w.peek(index).map(|i| i as usize);
                        f(w, if over { i } else { None });
                    }
                },
            );
            let label = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(BODY, INK),
                "",
            );
            let a2 = a.clone();
            w.effect(move |w| {
                let i = w.get(index) as usize;
                w.untrack(|w| {
                    let text = a2.get(i).cloned().unwrap_or_else(|| Arc::from(""));
                    w.set_text(label, text.clone());
                    // A virtual row has a fixed height. Keep a wrapped or
                    // clipped name available in full as its index changes.
                    w.rows.handlers.entry(row).or_default().tooltip = Some(text.clone());
                    w.semantics(
                        row,
                        Semantics {
                            role: Role::Button,
                            name: Some(text),
                            set: Some((i as u32 + 1, a2.len() as u32)),
                            selected: Some(w.peek(current).flatten() == Some(i)),
                            ..Default::default()
                        },
                    );
                });
            });
            let s2 = s.clone();
            w.on_click(
                row,
                lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _n: NodeIdx| {
                    let i = w.peek(index).unwrap_or(0) as usize;
                    choose(w, &s2, i);
                })),
            );
            row
        });
    let list = w.list(
        frame,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
        lince_content::list::ListDef {
            count: n as u32,
            row_h,
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(format!("{} choices", st.title).into()),
            ..Default::default()
        },
    );
    st.long.set(Some((list, hl)));
    if let Some(i) = chosen.filter(|i| *i < n) {
        w.list_scroll_to(list, i as u32);
    }
    let s = st.clone();
    let h = w.rows.handlers.entry(list).or_default();
    h.focusable = true;
    h.key = Some(Rc::new(
        move |w: &mut World, _n: NodeIdx, ks: u32, repeat: bool| {
            let at = w.peek(hl).unwrap_or(0);
            let last = n.saturating_sub(1);
            let to = match ks {
                keysym::DOWN => (at + 1).min(last),
                keysym::UP => at.saturating_sub(1),
                keysym::HOME => 0,
                keysym::END => last,
                keysym::PAGE_DOWN => (at + MAX_ROWS).min(last),
                keysym::PAGE_UP => at.saturating_sub(MAX_ROWS),
                keysym::RETURN | keysym::SPACE => {
                    if !repeat {
                        choose(w, &s, at);
                    }
                    return true;
                }
                keysym::ESCAPE => {
                    close(w, &s);
                    let t = s.toggle.get();
                    w.set_focus(Some(t));
                    return true;
                }
                _ => return false,
            };
            w.set(hl, to);
            w.list_scroll_to(list, to as u32);
            true
        },
    ));
}
