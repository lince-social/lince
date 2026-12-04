//! The list of the most-recently-used switcher (stage DS-89; parity RS): while a session is open —
//! the chord's modifiers held — a card over the output names what the user can switch to, the one
//! used last first, with the one chosen so far marked.
//!
//! It is an ordinary element made on demand (`05u` #38). The Stage runs the session whether or not
//! anything shows it and takes every key while it lasts, so this element never has the keyboard:
//! it hears the session (`ShellEvent::Switcher`), shows it, and a press on a row asks the Stage to
//! show that entry (`World::activate`), which ends the session. The entries are a virtual list:
//! only the rows in view exist, and another entry chosen restyles two of them.
//!
//! Cost: nothing at rest and nothing while no session is open; the element is hidden between
//! sessions and its rows are kept for Content's grace, so the next session opens with what is
//! there.

use crate::model::Model;
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, Live, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{CoverRect, ItemId, Pose, SwitchEntry, SwitcherEvent, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, ACCENT, BODY, BORDER, INK, MUTED, SELECTED, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The element's stored title, its card's accessible name and its heading (RS1, RS3).
pub const TITLE: &str = "Recent windows";
/// The line under the heading (RS4).
pub const HELP: &str = "Release the held modifier to switch. Escape cancels; a click selects.";
/// The entries' list, and the line that says the one chosen.
pub const ENTRIES: &str = "Recent windows list";
pub const CHOSEN: &str = "Chosen window";
/// The card: this wide at most (RS2), its list at most this share of the output's height.
pub const WIDTH: f32 = 520.0;
pub const SHARE: f32 = 0.7;
/// One entry's row: its name, and under it where it is.
pub const ROW_H: f32 = 48.0;
/// The card's padding and the gap between its parts.
pub const PAD: f32 = 16.0;
pub const GAP: f32 = 10.0;
/// What the card holds beside its list: the padding, the heading, the help and the chosen line
/// with the gaps between them.
pub const CHROME: f32 = 2.0 * PAD + 3.0 * GAP + 21.0 + 16.0 + 16.0;
/// The box the element is declared with; it then fills the output.
pub const NATURAL: [f32; 2] = [WIDTH, 320.0];
/// A row names its entry up to this many characters.
pub const NAME_CHARS: usize = 64;

/// How tall the list is for `n` entries on an output `height` tall: its rows, at most what
/// [`SHARE`] of the output leaves beside the card's other parts, in whole rows, one at least.
pub fn list_height(n: u32, height: f32) -> f32 {
    let room = ((height * SHARE - CHROME) / ROW_H).floor().max(1.0);
    (n.max(1) as f32).min(room) * ROW_H
}

/// What the list keeps apart from its rows.
pub struct SwitcherState {
    /// The element, once the first session made it.
    pub item: Cell<Option<ItemId>>,
    /// The workspace it was last declared in.
    workspace: Cell<u8>,
    /// Whether a session is open.
    open: Cell<bool>,
    /// The open session's entries, the one used last first.
    entries: RefCell<Vec<SwitchEntry>>,
    /// Moved when the entries are replaced: every row in view reads its entry again.
    generation: Signal<u32>,
    /// How many entries.
    pub count: Signal<u32>,
    /// The entry chosen so far.
    pub selected: Signal<u32>,
    /// The list while the element has rows.
    list: Cell<NodeIdx>,
}

impl SwitcherState {
    pub fn new(w: &mut World) -> SwitcherState {
        SwitcherState {
            item: Cell::new(None),
            workspace: Cell::new(0),
            open: Cell::new(false),
            entries: RefCell::new(Vec::new()),
            generation: w.signal(0),
            count: w.signal(0),
            selected: w.signal(0),
            list: Cell::new(NIL),
        }
    }

    /// Whether a session is open, as the list last heard.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// Entry `i` of the open session.
    pub fn entry(&self, i: u32) -> Option<SwitchEntry> {
        self.entries.borrow().get(i as usize).copied()
    }
}

/// The Stage told the switcher's session (`ShellEvent::Switcher`).
pub fn event(w: &mut World, st: &Rc<SwitcherState>, m: &Rc<Model>, ev: &SwitcherEvent) {
    match ev {
        SwitcherEvent::Opened {
            entries,
            selected,
            output,
        } => opened(w, st, m, entries, *selected, *output),
        SwitcherEvent::Moved { selected } => {
            if st.open.get() {
                w.set(st.selected, *selected);
            }
        }
        SwitcherEvent::Closed { .. } => close(w, st),
    }
}

fn opened(
    w: &mut World,
    st: &Rc<SwitcherState>,
    m: &Rc<Model>,
    entries: &[SwitchEntry],
    selected: u32,
    output: u8,
) {
    if st.entries.borrow().as_slice() != entries {
        *st.entries.borrow_mut() = entries.to_vec();
        let g = w.peek(st.generation).unwrap_or(0).wrapping_add(1);
        w.set(st.generation, g);
    }
    w.set(st.count, entries.len() as u32);
    w.set(st.selected, selected);
    let workspace = w
        .peek(m.shown)
        .and_then(|s| s.get(&output).copied())
        .unwrap_or_else(|| m.notice_workspace(w));
    let made = st.item.get();
    let item = made.unwrap_or_else(|| {
        w.alloc_item()
            .unwrap_or_else(lince_controls::screen::next_item)
    });
    st.item.set(Some(item));
    if made.is_none() || st.workspace.get() != workspace {
        st.workspace.set(workspace);
        w.declare(
            item,
            TITLE,
            list(m.clone(), st.clone()),
            DeclareAt {
                workspace,
                pose: Pose::flat(0.0, 0.0),
                size: NATURAL,
                layer: layer::MENU,
            },
        );
        w.fill(item, Some(CoverRect::Output));
    }
    if !st.open.replace(true) {
        w.set_visible(item, Visible::Shown(true));
        w.build_item(item);
    }
}

/// The session ended, with a choice or without: the list hides. The keyboard was never in it.
fn close(w: &mut World, st: &SwitcherState) {
    if !st.open.replace(false) {
        return;
    }
    if let Some(item) = st.item.get() {
        w.set_visible(item, Visible::Shown(false));
    }
}

fn row_visual(on: bool) -> Visual {
    Visual {
        fill: if on { SELECTED } else { 0 },
        border: 1.0,
        border_colour: if on { ACCENT } else { BORDER },
        radius: 4.0,
        shadow: None,
    }
}

/// The names of entry `i`: what it is called, and where it is (RS6).
fn names(w: &mut World, m: &Model, st: &SwitcherState, i: u32) -> Option<(Arc<str>, String)> {
    let e = st.entry(i)?;
    Some((m.placed_name(w, e.target), m.place_text(w, e.workspace)))
}

/// Marks entry row `row` as the chosen one, or not (RS7).
fn paint(w: &mut World, row: NodeIdx, on: bool) {
    w.set_visual(row, row_visual(on));
    if let Some(sem) = w.rows.semantics.get_mut(&row) {
        sem.selected = Some(on);
    }
    w.sem_dirty.insert(row);
    if let Some(mark) = w.rows.children(row).next() {
        w.set_text(mark, Arc::from(if on { "▸" } else { "" }));
    }
}

/// The list's builder: a card in the middle of the output with the heading, the help, the entries
/// and the line that says the chosen one.
fn list(m: Rc<Model>, st: Rc<SwitcherState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle {
                padding: [8.0; 4],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .align(Align::Centre, Align::Centre)
            },
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                max: [WIDTH, f32::INFINITY],
                padding: [PAD; 4],
                ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(GAP)
            },
            look::floating_visual(),
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Dialog,
                name: Some(look::tr(look::Tr::RecentWindows).into()),
                ..Default::default()
            },
        );
        look::block_input(w, card);
        look::heading(w, card, look::tr(look::Tr::RecentWindows));
        look::paragraph(w, card, SMALL, MUTED, HELP);
        let (s, m1) = (st.clone(), m.clone());
        let build_row: RowBuilder =
            Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
                entry_row(w, list, index, &s, &m1)
            });
        let entries = w.list(
            card,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(ROW_H)),
            Visual::NONE,
            ListDef {
                count: 0,
                row_h: ROW_H,
                estimate: None,
            },
            build_row,
        );
        w.semantics(
            entries,
            Semantics {
                role: Role::List,
                name: Some(ENTRIES.into()),
                ..Default::default()
            },
        );
        st.list.set(entries);
        let s = st.clone();
        w.effect(move |w| {
            let n = w.get(s.count);
            let h = list_height(n, w.item_size(item)[1]);
            w.untrack(|w| {
                w.set_list_count(entries, n);
                w.set_layout(
                    entries,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(h)),
                );
            });
        });
        let s = st.clone();
        let mut was: Option<u32> = None;
        w.effect(move |w| {
            let now = w.get(s.selected);
            w.get(s.generation);
            w.untrack(|w| {
                for i in [was, Some(now)].into_iter().flatten() {
                    let row = w
                        .lists
                        .get(&entries)
                        .and_then(|l| l.rows.get(&i))
                        .map(|r| r.root);
                    if let Some(row) = row {
                        paint(w, row, i == now);
                    }
                }
                w.list_scroll_to(entries, now);
            });
            was = Some(now);
        });
        let (s, m1) = (st.clone(), m.clone());
        let chosen = w.bound_label(
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(SMALL, MUTED),
            move |w| {
                let (i, n) = (w.get(s.selected), w.get(s.count));
                w.get(s.generation);
                match w.untrack(|w| names(w, &m1, &s, i)) {
                    Some((name, place)) if place.is_empty() => {
                        format!("{} of {n} · {}", i + 1, crate::edit::cut(&name, NAME_CHARS)).into()
                    }
                    Some((name, place)) => format!(
                        "{} of {n} · {} · {place}",
                        i + 1,
                        crate::edit::cut(&name, NAME_CHARS)
                    )
                    .into(),
                    None => Arc::from(""),
                }
            },
        );
        w.semantics(
            chosen,
            Semantics {
                role: Role::Label,
                name: Some(CHOSEN.into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        let s = st.clone();
        w.on_cleanup(move |_w| s.list.set(NIL));
    })
}

/// One entry's row: a mark while it is the chosen one, its name, and under it where it is. A
/// press shows the entry (RS10).
fn entry_row(
    w: &mut World,
    list: NodeIdx,
    index: Signal<u32>,
    st: &Rc<SwitcherState>,
    m: &Rc<Model>,
) -> NodeIdx {
    let row = w.owner_node(
        list,
        NodeKind::Box,
        LayoutStyle {
            padding: [8.0, 0.0, 8.0, 0.0],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(ROW_H - 4.0))
                .align(Align::Start, Align::Centre)
                .gap(6.0)
        },
        row_visual(false),
    );
    w.semantics(
        row,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    let mark = w.label(
        row,
        LayoutStyle::default().w(Sizing::Fixed(12.0)),
        look::text(BODY, ACCENT),
        "",
    );
    let texts = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).clip(),
        Visual::NONE,
    );
    let name = w.label(texts, LayoutStyle::default(), look::text(BODY, INK), "");
    let place = w.label(texts, LayoutStyle::default(), look::text(SMALL, MUTED), "");
    let (s, m1) = (st.clone(), m.clone());
    w.effect(move |w| {
        w.get(s.generation);
        let i = w.get(index);
        w.untrack(|w| {
            let (n, p) = names(w, &m1, &s, i).unwrap_or_else(|| (Arc::from(""), String::new()));
            let on = w.peek(s.selected) == Some(i);
            let count = w.peek(s.count).unwrap_or(0);
            let said: Arc<str> = if p.is_empty() {
                n.clone()
            } else {
                format!("{n}, {p}").into()
            };
            w.set_text(name, crate::edit::cut(&n, NAME_CHARS).into());
            w.set_text(place, p.into());
            w.set_text(mark, Arc::from(if on { "▸" } else { "" }));
            w.set_visual(row, row_visual(on));
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    name: Some(said),
                    set: Some((i + 1, count)),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        });
    });
    let s = st.clone();
    w.on_click(
        row,
        Action::Fn(Rc::new(move |w: &mut World, _n: NodeIdx| {
            let i = w.peek(index).unwrap_or(0);
            if let Some(e) = s.entry(i) {
                w.activate(e.target);
            }
        })),
    );
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_as_tall_as_its_rows_inside_its_share_of_the_output() {
        assert_eq!(list_height(3, 1080.0), 3.0 * ROW_H);
        assert_eq!(list_height(13, 1080.0), 13.0 * ROW_H);
        assert_eq!(list_height(200, 1080.0), 13.0 * ROW_H);
        assert_eq!(list_height(9, 120.0), ROW_H);
        assert_eq!(list_height(0, 1080.0), ROW_H);
    }
}
