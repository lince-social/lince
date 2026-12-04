//! The Shortcuts page of the edit panel (parity SK1, SK2, SK9, SK80, SK91): the interface
//! configuration file's status, then one of three views — the commands with their combinations
//! (the editor, [`super::editor`]), the window layout ([`super::layout`]) and the interaction
//! reference ([`super::reference`]).
//!
//! The view chosen is view state ([`PageState`], a World extension): it stays while the page's
//! rows are released and built again. Only the chosen view's rows exist.

use super::{EditorState, ROW_H, end_capture, file, layout, reference};
use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, ACCENT, BODY};
use std::rc::Rc;

/// What the page shows under the file's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum View {
    #[default]
    Commands,
    Layout,
    Reference,
}

impl View {
    pub const ALL: [View; 3] = [View::Commands, View::Layout, View::Reference];

    pub fn name(self) -> &'static str {
        match self {
            View::Commands => "Commands",
            View::Layout => layout::TITLE,
            View::Reference => reference::TITLE,
        }
    }
}

/// The page's view state, a World extension ([`PageState::of`]).
#[derive(Debug)]
pub struct PageState {
    pub view: Signal<View>,
}

impl PageState {
    /// The program's one; made at the first call, in a scope of its own under the root.
    pub fn of(w: &mut World) -> Rc<PageState> {
        if let Some(p) = w.ext::<PageState>() {
            return p;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let p = w.within(scope, |w| {
            Rc::new(PageState {
                view: w.signal(View::Commands),
            })
        });
        w.set_ext(p.clone());
        p
    }
}

/// The page's rows under `page`. `fixed`: the page does not scroll (the panel is tall), so the
/// command list fills it and the other views scroll inside it; otherwise the page scrolls and the
/// list is four rows tall.
pub fn page(
    w: &mut World,
    page: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<EditorState>,
    item: ItemId,
    fixed: bool,
) {
    let state = PageState::of(w);
    file::section(w, page);
    let tabs = look::row(w, page, 8.0);
    w.semantics(
        tabs,
        Semantics {
            role: Role::TabList,
            name: Some("Shortcuts views".into()),
            ..Default::default()
        },
    );
    for view in View::ALL {
        let (shown, editor) = (state.view, st.clone());
        let tab = w.label(
            tabs,
            LayoutStyle::default().pad(4.0),
            look::text(BODY, ACCENT),
            view.name(),
        );
        look::make_button(w, tab, Some(view.name().into()), move |w| {
            if view != View::Commands && w.peek(editor.capturing).flatten().is_some() {
                end_capture(w, &editor);
            }
            w.set(shown, view);
        });
        w.effect(move |w| {
            let chosen = w.get(shown) == view;
            w.set_visual(
                tab,
                if chosen {
                    Visual {
                        fill: look::SELECTED,
                        radius: look::RADIUS,
                        ..Visual::NONE
                    }
                } else {
                    Visual::NONE
                },
            );
            w.semantics(
                tab,
                Semantics {
                    role: Role::Tab,
                    name: Some(view.name().into()),
                    selected: Some(chosen),
                    ..Default::default()
                },
            );
        });
    }
    let fill = if fixed {
        Sizing::Fill(1.0)
    } else {
        Sizing::Fit
    };
    let holder = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).h(fill).gap(8.0),
        Visual::NONE,
    );
    let (m, st) = (m.clone(), st.clone());
    w.effect(move |w| {
        let view = w.get(state.view);
        w.untrack(|w| match view {
            View::Commands => super::editor(
                w,
                holder,
                &m,
                &st,
                item,
                if fixed { None } else { Some(4.0 * ROW_H) },
            ),
            View::Layout | View::Reference => {
                let content = if fixed {
                    let scroll = w.node(
                        holder,
                        NodeKind::Scroll,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0))
                            .scroll_y(),
                        Visual::NONE,
                    );
                    w.node(
                        scroll,
                        NodeKind::Box,
                        LayoutStyle {
                            padding: [0.0, 0.0, 0.0, 16.0],
                            ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0)
                        },
                        Visual::NONE,
                    )
                } else {
                    w.node(
                        holder,
                        NodeKind::Box,
                        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
                        Visual::NONE,
                    )
                };
                if view == View::Layout {
                    layout::view(w, content, &m)
                } else {
                    reference::reference(w, content)
                }
            }
        });
    });
}
