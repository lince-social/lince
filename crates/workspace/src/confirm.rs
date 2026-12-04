//! Confirmations (`05ac` §6, parity CF): the dialog that asks before canvas items are deleted.
//!
//! The Stage gathers the selection when Delete is pressed (`ShellEvent::DeleteRequest`); with
//! "Canvas items: ask" on, the dialog element shows — an item covering the output, on request and
//! modal, so it takes the keyboard and the Stage remembers where the keyboard was — with the screen
//! behind dimmed, two lines and two buttons, the keyboard starting on Cancel. Delete hands the items
//! to the Program, which removes them as one undo step if the same workspace is still the active
//! one; the Records are never touched. Program windows in the selection (stage DS-48) are listed by
//! title and closed with `World::close_windows`: a program may ask to save first.

use crate::model::{Model, Op};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual, rgba};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Visible, WindowId};
use lince_content::world::{Builder, World};
use lince_controls::look::{self, BODY, INK};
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

/// The question for `n` items and `windows` program windows: CF7's when there are no windows.
pub fn question(n: usize, windows: usize) -> String {
    match (n, windows) {
        (_, 0) => title(n),
        (0, k) => format!("Close {k} window(s)?"),
        (n, k) => format!("Delete {n} canvas item(s) and close {k} window(s)?"),
    }
}

/// The line that names the windows to close (a program may ask to save first).
/// Said after the windows when one of their programs is not responding (EL-46).
pub const ENDED: &str = "A program that is not responding is ended.";

pub fn windows_line(titles: &[std::sync::Arc<str>]) -> String {
    format!(
        "Windows to close: {}. A program may ask to save first.",
        titles.join(", ")
    )
}

/// The dialog's state, kept apart from its rows.
pub struct ConfirmState {
    pub item: Cell<ItemId>,
    /// The items and program windows gathered when it opened (CF10), while it is open.
    pub pending: Signal<Option<(Vec<ItemId>, Vec<WindowId>)>>,
    cancel: Cell<NodeIdx>,
}

impl ConfirmState {
    pub fn new(w: &mut World) -> ConfirmState {
        ConfirmState {
            item: Cell::new(0),
            pending: w.signal(None),
            cancel: Cell::new(lince_content::rows::NIL),
        }
    }
}

/// Asks to delete `items` (the Stage's selection): nothing for none; at once with "Canvas items: do
/// not ask"; otherwise the dialog, unless one is open already (CF3–CF5).
pub fn request(w: &mut World, st: &ConfirmState, m: &Model, items: Vec<ItemId>) {
    request_all(w, st, m, items, Vec::new());
}

/// As [`request`], with program windows to close (stage DS-48): listed by title in the dialog,
/// closed with `World::close_windows` on Delete (at once with "Canvas items: do not ask").
pub fn request_all(
    w: &mut World,
    st: &ConfirmState,
    m: &Model,
    items: Vec<ItemId>,
    windows: Vec<WindowId>,
) {
    if (items.is_empty() && windows.is_empty()) || w.peek(st.pending).flatten().is_some() {
        return;
    }
    if !m.settings_now(w).confirm_items {
        delete(w, m, items, windows);
        return;
    }
    let item = st.item.get();
    w.set(st.pending, Some((items, windows)));
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(item);
    let c = st.cancel.get();
    if w.rows.is_live(c) {
        w.set_focus(Some(c));
    }
}

/// The items to the Program, the windows to their programs.
fn delete(w: &mut World, m: &Model, items: Vec<ItemId>, windows: Vec<WindowId>) {
    if !items.is_empty() {
        m.push(Op::DeleteItems(items));
    }
    w.close_windows(windows);
}

fn close(w: &mut World, st: &ConfirmState) {
    let item = st.item.get();
    w.set(st.pending, None);
    w.modal(item, false);
    w.dismiss(item);
}

/// The dialog's builder.
pub fn dialog(model: Rc<Model>, st: Rc<ConfirmState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        st.item.set(item);
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::Centre, Align::Centre),
        );
        w.set_visual(
            root,
            Visual {
                fill: DIM,
                ..Visual::NONE
            },
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                max: [WIDTH, f32::INFINITY],
                padding: [16.0; 4],
                ..LayoutStyle::column().w(Sizing::Fill(0.95)).gap(12.0)
            },
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Window,
                name: Some("Delete canvas items".into()),
                ..Default::default()
            },
        );
        look::block_input(w, card);
        let s = st.clone();
        let t = w.bound_label(
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(22.0, INK),
            move |w| {
                w.get(s.pending)
                    .map_or_else(|| title(0), |(i, k)| question(i.len(), k.len()))
                    .into()
            },
        );
        w.semantics(
            t,
            Semantics {
                role: Role::Label,
                name: Some("Delete question".into()),
                ..Default::default()
            },
        );
        let body = w.node(
            card,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(12.0),
            Visual::NONE,
        );
        look::paragraph(w, body, BODY, INK, EXPLAIN);
        let (s, m) = (st.clone(), model.clone());
        w.effect(move |w| {
            let windows = w.get(s.pending).map(|(_, k)| k).unwrap_or_default();
            if windows.is_empty() {
                return;
            }
            let titles: Vec<std::sync::Arc<str>> =
                windows.iter().map(|&k| m.window_label(w, k)).collect();
            let mut text = windows_line(&titles);
            if windows.iter().any(|&k| m.is_not_responding(w, k)) {
                text.push(' ');
                text.push_str(ENDED);
            }
            let line = w.label(
                body,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(BODY, INK),
                &text,
            );
            w.semantics(
                line,
                Semantics {
                    role: Role::Label,
                    name: Some("Windows to close".into()),
                    ..Default::default()
                },
            );
        });
        let button = |w: &mut World, s: &str, f: Box<dyn Fn(&mut World)>| {
            let b = look::boxed_button(
                w,
                card,
                LayoutStyle {
                    min: [0.0, 40.0],
                    ..LayoutStyle::row().w(Sizing::Fill(1.0)).pad_xy(16.0, 8.0)
                },
                s,
                f,
            );
            w.set_visual(
                b,
                Visual {
                    fill: look::PANEL,
                    ..look::button_visual()
                },
            );
            b
        };
        let s = st.clone();
        let cancel = button(
            w,
            look::tr(look::Tr::Cancel),
            Box::new(move |w| close(w, &s)),
        );
        let (s, m) = (st.clone(), model.clone());
        let delete = button(
            w,
            look::tr(look::Tr::Delete),
            Box::new(move |w| {
                if let Some((items, windows)) = w.peek(s.pending).flatten() {
                    delete(w, &m, items, windows);
                }
                close(w, &s);
            }),
        );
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
        if w.peek(st.pending).flatten().is_some() {
            w.set_focus(Some(cancel));
        }
        let s = st.clone();
        w.on_cleanup(move |_w| s.cancel.set(lince_content::rows::NIL));
    })
}
