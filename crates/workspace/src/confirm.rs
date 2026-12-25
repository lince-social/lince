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

pub const WIDTH: f32 = 400.0;
pub const DIM: u32 = rgba(0, 0, 0, 89);
pub const EXPLAIN: &str = "The selected items and their local contents will be removed. Records in the database are kept.";

pub fn title(n: usize) -> String {
    format!("Delete {n} canvas item(s)?")
}

pub fn question(n: usize, windows: usize) -> String {
    match (n, windows) {
        (_, 0) => title(n),
        (0, k) => format!("Close {k} window(s)?"),
        (n, k) => format!("Delete {n} canvas item(s) and close {k} window(s)?"),
    }
}

pub const ENDED: &str = "A program that is not responding is ended.";

pub fn windows_line(titles: &[std::sync::Arc<str>]) -> String {
    format!(
        "Windows to close: {}. A program may ask to save first.",
        titles.join(", ")
    )
}

type QuitAnswer = Rc<dyn Fn(&mut World, bool)>;

pub struct ConfirmState {
    quit: std::cell::RefCell<Option<QuitAnswer>>,
    pub item: Cell<ItemId>,
    pub pending: Signal<Option<(Vec<ItemId>, Vec<WindowId>)>>,
    cancel: Cell<NodeIdx>,
}

impl ConfirmState {
    pub fn new(w: &mut World) -> ConfirmState {
        ConfirmState {
            quit: Default::default(),
            item: Cell::new(0),
            pending: w.signal(None),
            cancel: Cell::new(lince_content::rows::NIL),
        }
    }
}

pub fn request(w: &mut World, st: &ConfirmState, m: &Model, items: Vec<ItemId>) {
    request_all(w, st, m, items, Vec::new());
}

pub fn request_all(
    w: &mut World,
    st: &ConfirmState,
    m: &Model,
    items: Vec<ItemId>,
    windows: Vec<WindowId>,
) {
    if (items.is_empty() && windows.is_empty())
        || st.quit.borrow().is_some()
        || w.peek(st.pending).flatten().is_some()
    {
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

fn delete(w: &mut World, m: &Model, items: Vec<ItemId>, windows: Vec<WindowId>) {
    if !items.is_empty() {
        m.push(Op::DeleteItems(items));
    }
    w.close_windows(windows);
}

pub fn quit(w: &mut World, st: &ConfirmState, answer: QuitAnswer) {
    if w.peek(st.pending).flatten().is_some() || st.quit.borrow().is_some() {
        return;
    }
    let item = st.item.get();
    w.release_item(item);
    *st.quit.borrow_mut() = Some(answer);
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(item);
}

fn close(w: &mut World, st: &ConfirmState) {
    let item = st.item.get();
    w.set(st.pending, None);
    w.modal(item, false);
    w.dismiss(item);
    if st.quit.borrow_mut().take().is_some() {
        w.release_item(item);
    }
}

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
        if let Some(answer) = st.quit.borrow().clone() {
            w.semantics(
                card,
                Semantics {
                    role: Role::Window,
                    name: Some(look::tr(look::Tr::UnsavedFiles).into()),
                    ..Default::default()
                },
            );
            look::block_input(w, card);
            look::paragraph(w, card, BODY, INK, look::tr(look::Tr::SaveBeforeQuit));
            for (label, choice) in [
                (look::tr(look::Tr::Save), Some(true)),
                (look::tr(look::Tr::DiscardChanges), Some(false)),
                (look::tr(look::Tr::Cancel), None),
            ] {
                let (s, answer) = (st.clone(), answer.clone());
                let b = look::boxed_button(
                    w,
                    card,
                    LayoutStyle::row().w(Sizing::Fill(1.)).pad_xy(16., 8.),
                    label,
                    move |w| {
                        close(w, &s);
                        if let Some(save) = choice {
                            answer(w, save);
                        }
                    },
                );
                let s = st.clone();
                look::on_key(w, b, move |w, _, key, _| {
                    if key != keysym::ESCAPE {
                        return false;
                    }
                    close(w, &s);
                    true
                });
                if choice.is_none() {
                    w.set_focus(Some(b));
                }
            }
            return;
        }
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
