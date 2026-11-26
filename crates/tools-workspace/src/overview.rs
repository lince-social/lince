//! Overview (`05ac` §3, parity OV): a modal over the whole output with a card per workspace — its
//! title, a preview of the workspace and a button over each item in it.
//!
//! Content builds the frame, the list and the names; the previews are views of the workspaces the
//! Stage draws (`05t` §8), and the item buttons sit where the Stage reports the items. Up and Down
//! move between the cards' titles, Left and Right along a card, Enter or a press opens that
//! workspace (and focuses the item), Escape closes Overview and the Stage gives the keyboard back.

use lince_controls::look::{self, ACCENT, BORDER, INK, MUTED};
use crate::model::{Model, Op};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Visible};
use lince_content::world::{Builder, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A card's greatest width (OV11) and its preview's height (OV12).
pub const CARD_W: f32 = 960.0;
pub const PREVIEW_H: f32 = 180.0;
pub const HELP: &str = "Arrow keys: choose · Enter: open · Escape: back";

/// An item of a workspace as Overview shows it: its name and its box in the preview, as fractions
/// of the preview (from the Stage).
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewItem {
    pub item: ItemId,
    pub name: Arc<str>,
    pub rect: [f32; 4],
    /// The item focused in its workspace (OV17).
    pub focused: bool,
}

/// An item's name (OV16): control characters removed, at most 160 characters, trimmed; "Item"
/// when nothing is left.
pub fn item_name(raw: &str) -> Arc<str> {
    let s: String = raw.chars().filter(|c| !c.is_control()).take(160).collect();
    let t = s.trim();
    if t.is_empty() { Arc::from("Item") } else { Arc::from(t) }
}

/// What Overview keeps apart from its rows.
pub struct OverviewState {
    pub item: Cell<ItemId>,
    /// Per card: its title button, then its item buttons left to right.
    stops: RefCell<Vec<Vec<NodeIdx>>>,
    /// Shown, between [`open`] and [`close`].
    open: Cell<bool>,
}

impl OverviewState {
    pub fn new() -> OverviewState {
        OverviewState { item: Cell::new(0), stops: RefCell::new(Vec::new()), open: Cell::new(false) }
    }

    /// Whether Overview is shown.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }
}

impl Default for OverviewState {
    fn default() -> Self {
        OverviewState::new()
    }
}

/// Opens Overview: modal, the keyboard on the focused item of the active workspace, otherwise on
/// that workspace's title (OV18).
pub fn open(w: &mut World, st: &OverviewState) {
    let item = st.item.get();
    st.open.set(true);
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(item);
}

/// Closes Overview, if it is open: the Stage hides it and gives the keyboard back (Escape, OV5;
/// four fingers up, the Stage's `CLOSE_OVERVIEW`, DS-56).
pub fn close(w: &mut World, st: &OverviewState) {
    if !st.open.replace(false) {
        return;
    }
    let item = st.item.get();
    w.modal(item, false);
    w.dismiss(item);
}

/// Overview's builder.
pub fn overview(model: Rc<Model>, st: Rc<OverviewState>, monitor: Option<u32>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        st.item.set(item);
        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(24.0).gap(10.0).align(Align::Centre, Align::Start));
        w.set_visual(root, Visual { fill: look::SURFACE, ..Visual::NONE });
        let head = w.node(root, NodeKind::Box, LayoutStyle { max: [CARD_W, f32::INFINITY], ..LayoutStyle::row().w(Sizing::Fill(1.0)).gap(12.0).align(Align::Start, Align::Centre) }, Visual::NONE);
        let title = monitor.map_or_else(|| "Overview".to_string(), |n| format!("Overview · Monitor {n}"));
        let h = w.label(head, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(24.0, INK), &title);
        w.semantics(h, Semantics { role: Role::Label, name: Some(title.as_str().into()), ..Default::default() });
        let s = st.clone();
        look::button(w, head, "Back", move |w| close(w, &s));
        let m1 = model.clone();
        look::value_label(w, root, LayoutStyle::default(), look::SMALL, MUTED, "Overview help", move |w| {
            let b = w.with(m1.bindings, |b| b.clone());
            let key = w.with(m1.command_table, |t| t.iter().find(|c| &*c.id == "view.overview").and_then(|c| b.of(c)).map(|c| c.text()));
            match key {
                Some(k) => format!("{k} · {HELP}").into(),
                None => HELP.into(),
            }
        });
        let list = w.node(root, NodeKind::Scroll, LayoutStyle { max: [CARD_W, f32::INFINITY], ..LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(16.0).scroll_y() }, Visual::NONE);
        w.semantics(list, Semantics { role: Role::List, name: Some("Workspaces".into()), ..Default::default() });
        let (m, s) = (model.clone(), st.clone());
        w.effect(move |w| {
            let rows = w.get(m.workspaces);
            let items = w.get(m.overview_items);
            let mut stops: Vec<Vec<NodeIdx>> = Vec::with_capacity(rows.len());
            let mut first_focus = None;
            for r in &rows {
                let card = w.node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0), Visual::NONE);
                w.semantics(card, Semantics { role: Role::ListItem, ..Default::default() });
                let num = r.number.map_or_else(|| "·".to_string(), |n| n.to_string());
                let t = format!("{num} · {}{}", r.name, if r.active { " · Current" } else { "" });
                let (mm, id, ss) = (m.clone(), r.id, s.clone());
                let tb = look::button(w, card, &t, move |w| {
                    mm.push(Op::OpenWorkspace { workspace: id, item: None });
                    close(w, &ss);
                });
                let mut card_stops = vec![tb];
                // The preview: a view of the workspace the Stage draws here, the items' buttons over it.
                let preview = w.node(card, NodeKind::Box, LayoutStyle { dir: Dir::Free, ..LayoutStyle::default() }.w(Sizing::Fill(1.0)).h(Sizing::Fixed(PREVIEW_H)), Visual { border: 1.0, border_colour: BORDER, ..Visual::NONE });
                let mut its: Vec<OverviewItem> = items.iter().filter(|(ws, _)| *ws == r.id).map(|(_, i)| i.clone()).collect();
                its.sort_by(|a, b| (a.rect[0] + a.rect[2] * 0.5).total_cmp(&(b.rect[0] + b.rect[2] * 0.5)).then((a.rect[1] + a.rect[3] * 0.5).total_cmp(&(b.rect[1] + b.rect[3] * 0.5))));
                for it in its {
                    let width = 900.0;
                    let b = w.node(preview, NodeKind::Box, LayoutStyle { free_pos: [it.rect[0] * width, it.rect[1] * PREVIEW_H], ..LayoutStyle::default().fixed((it.rect[2] * width).max(24.0), (it.rect[3] * PREVIEW_H).max(18.0)) }, Visual { fill: look::SURFACE, border: if it.focused { 2.0 } else { 1.0 }, border_colour: if it.focused { ACCENT } else { BORDER }, ..Visual::NONE });
                    w.label(b, LayoutStyle::default().pad(2.0), look::text(look::SMALL, INK), &it.name);
                    let (mm, ss, target) = (m.clone(), s.clone(), it.item);
                    look::make_button(w, b, Some(it.name.clone()), move |w| {
                        mm.push(Op::OpenWorkspace { workspace: id, item: Some(target) });
                        close(w, &ss);
                    });
                    if r.active && it.focused {
                        first_focus = Some(b);
                    }
                    card_stops.push(b);
                }
                if r.active && first_focus.is_none() {
                    first_focus = Some(tb);
                }
                stops.push(card_stops);
            }
            *s.stops.borrow_mut() = stops.clone();
            // The arrows move between titles and along a card (OV19); Escape closes (OV5).
            for (ci, card) in stops.iter().enumerate() {
                for (k, &n) in card.iter().enumerate() {
                    let s2 = s.clone();
                    look::on_key(w, n, move |w, _node, ks, _r| {
                        let stops = s2.stops.borrow().clone();
                        let target = match ks {
                            keysym::UP if ci > 0 => stops.get(ci - 1).and_then(|c| c.first()).copied(),
                            keysym::DOWN => stops.get(ci + 1).and_then(|c| c.first()).copied(),
                            keysym::LEFT if k > 0 => stops[ci].get(k - 1).copied(),
                            keysym::RIGHT => stops[ci].get(k + 1).copied(),
                            keysym::ESCAPE => {
                                close(w, &s2);
                                return true;
                            }
                            keysym::UP | keysym::LEFT => None,
                            _ => return false,
                        };
                        if let Some(t) = target {
                            w.set_focus(Some(t));
                        }
                        true
                    });
                }
            }
            if let Some(f) = first_focus {
                w.untrack(|w| w.set_focus(Some(f)));
            }
        });
    })
}
