//! Confirmations (`05ac` §6, parity CF): the dialog that asks before canvas items are deleted.
//!
//! The Stage gathers the selection when Delete is pressed (`UiEvent::DeleteRequest`); with
//! "Canvas items: ask" on, the dialog element shows — an item covering the output, on request and
//! modal, so it takes the keyboard and the Stage remembers where the keyboard was — with the screen
//! behind dimmed, two lines and two buttons, the keyboard starting on Cancel. Delete hands the items
//! to the Program, which removes them as one undo step if the same workspace is still the active
//! one; the Records are never touched.

use lince_controls::look::{self, BODY, INK, MUTED};
use lince_controls::screen::{self, Request};
use crate::model::{Model, Op};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::Cell;
use std::rc::Rc;

/// The dialog's width, or 95 % of the output (CF6).
pub const WIDTH: f32 = 400.0;
/// The screen behind: black at 35 % (CF6).
pub const DIM: u32 = rgba(0, 0, 0, 89);
pub const EXPLAIN: &str = "The selected items and their local contents will be removed. Records in the database are kept.";

/// "Delete N canvas item(s)?" (CF7).
pub fn title(n: usize) -> String {
    format!("Delete {n} canvas item(s)?")
}

/// The dialog's state, kept apart from its rows.
pub struct ConfirmState {
    pub item: Cell<ItemId>,
    /// The items gathered when it opened (CF10), while it is open.
    pub pending: Signal<Option<Vec<ItemId>>>,
    cancel: Cell<NodeIdx>,
}

impl ConfirmState {
    pub fn new(w: &mut World) -> ConfirmState {
        ConfirmState { item: Cell::new(0), pending: w.signal(None), cancel: Cell::new(lince_content::rows::NIL) }
    }
}

/// Asks to delete `items` (the Stage's selection): nothing for none; at once with "Canvas items: do
/// not ask"; otherwise the dialog, unless one is open already (CF3–CF5).
pub fn request(w: &mut World, st: &ConfirmState, m: &Model, items: Vec<ItemId>) {
    if items.is_empty() || w.peek(st.pending).flatten().is_some() {
        return;
    }
    if !m.settings_now(w).confirm_items {
        m.push(Op::DeleteItems(items));
        return;
    }
    let item = st.item.get();
    w.set(st.pending, Some(items));
    screen::push(Request::Show { item });
    screen::push(Request::Modal { item, on: true });
    w.build_item(item);
    let c = st.cancel.get();
    if w.rows.is_live(c) {
        w.set_focus(Some(c));
    }
}

fn close(w: &mut World, st: &ConfirmState) {
    let item = st.item.get();
    w.set(st.pending, None);
    screen::push(Request::Modal { item, on: false });
    screen::push(Request::Dismiss { item });
}

/// The dialog's builder.
pub fn dialog(model: Rc<Model>, st: Rc<ConfirmState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        st.item.set(item);
        // The screen behind is dimmed; a press on it does nothing (the dialog is modal).
        w.set_root_style(item, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).align(Align::Centre, Align::Centre), Visual { fill: DIM, ..Visual::NONE });
        let card = w.node(root, NodeKind::Box, LayoutStyle { max: [WIDTH, f32::INFINITY], padding: [20.0; 4], ..LayoutStyle::column().w(Sizing::Fill(0.95)).gap(12.0) }, Visual { fill: look::SURFACE, radius: 8.0, ..Visual::NONE });
        w.semantics(card, Semantics { role: Role::Window, name: Some("Delete canvas items".into()), ..Default::default() });
        look::block_input(w, card);
        let s = st.clone();
        let t = w.bound_label(card, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(22.0, INK), move |w| title(w.get(s.pending).map_or(0, |v| v.len())).into());
        w.semantics(t, Semantics { role: Role::Label, name: Some("Delete question".into()), ..Default::default() });
        look::paragraph(w, card, BODY, MUTED, EXPLAIN);
        let button = |w: &mut World, s: &str, f: Box<dyn Fn(&mut World)>| {
            look::boxed_button(w, card, LayoutStyle { min: [0.0, 40.0], ..LayoutStyle::row().w(Sizing::Fill(1.0)) }, s, f)
        };
        let s = st.clone();
        let cancel = button(w, "Cancel", Box::new(move |w| close(w, &s)));
        let (s, m) = (st.clone(), model.clone());
        let delete = button(
            w,
            "Delete",
            Box::new(move |w| {
                if let Some(items) = w.peek(s.pending).flatten() {
                    m.push(Op::DeleteItems(items));
                }
                close(w, &s);
            }),
        );
        // Escape acts as Cancel (CF9).
        for b in [cancel, delete] {
            let s = st.clone();
            look::on_key(w, b, move |w, _n, ks, _r| {
                if ks == keysym::ESCAPE {
                    close(w, &s);
                    return true;
                }
                false
            });
        }
        st.cancel.set(cancel);
        // The keyboard starts on Cancel (CF8).
        if w.peek(st.pending).flatten().is_some() {
            w.set_focus(Some(cancel));
        }
        let s = st.clone();
        w.on_cleanup(move |_w| s.cancel.set(lince_content::rows::NIL));
    })
}
