use super::{EditorState, ROW_H, cancel_for, file, layout, reference};
use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, ACCENT, BODY};
use std::rc::Rc;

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

#[derive(Debug)]
pub struct PageState {
    pub view: Signal<View>,
}

impl PageState {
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

pub fn page(
    w: &mut World,
    page: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<EditorState>,
    item: ItemId,
    fixed: bool,
) {
    let state = PageState::of(w);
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
            match view {
                View::Commands => "Commands",
                View::Layout => "Layout",
                View::Reference => "Reference",
            },
        );
        look::make_button(w, tab, Some(view.name().into()), move |w| {
            if view != View::Commands {
                cancel_for(w, &editor, item);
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
                None,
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
                    file::section(w, content);
                    layout::view(w, content, &m)
                } else {
                    reference::reference(w, content)
                }
            }
        });
    });
}
