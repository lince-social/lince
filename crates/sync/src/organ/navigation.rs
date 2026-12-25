use super::*;
use lince_controls::{
    icon::{self, Icon},
    popup,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
    Summary,
    Identity,
    Access,
    Delivery,
    Sharing,
    Files,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Route {
    Home,
    Nearby,
    Pair,
    Register,
    Settings,
    Devices,
    Mail,
    Discovery,
    Profile,
    Connect,
    Credits,
    Organ(String, Detail),
}

impl Route {
    fn title(&self) -> &'static str {
        match self {
            Self::Home => "Organ overview",
            Self::Nearby => "Nearby Cells",
            Self::Pair => "Add contact",
            Self::Register => "Register Organ",
            Self::Settings => "Local settings",
            Self::Devices => "My devices",
            Self::Mail => "Mail",
            Self::Discovery => "Discovery",
            Self::Profile => "Public profile",
            Self::Connect => "Connect by UID",
            Self::Credits => "About Organ Castle",
            Self::Organ(_, detail) => detail.title(),
        }
    }
}

impl Detail {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Summary => "Organ details",
            Self::Identity => "Identity and pairing",
            Self::Access => "Login access",
            Self::Delivery => "Sync and delivery",
            Self::Sharing => "Record sharing",
            Self::Files => "File Sync",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Nav {
    path: Signal<Vec<Route>>,
    camera: Signal<Option<Node>>,
}

impl Nav {
    pub(super) fn open(self, w: &mut W, route: Route) {
        w.set(self.camera, None);
        let mut path = w.get(self.path);
        if let Some(i) = path.iter().position(|p| *p == route) {
            path.truncate(i + 1);
        } else {
            path.push(route);
        }
        w.set(self.path, path);
    }

    fn back(self, w: &mut W) {
        if let Some(trigger) = w.peek(self.camera).flatten() {
            w.set(self.camera, None);
            w.set_focus(Some(trigger));
            return;
        }
        let mut path = w.get(self.path);
        if path.len() > 1 {
            path.pop();
            w.set(self.path, path);
        }
    }
}

fn header(w: &mut W, root: Node, route: &Route, nav: Nav) {
    let bar = look::row(w, root, look::COLUMN_GAP);
    if *route != Route::Home {
        icon::icon_button(w, bar, Icon::Back, "Back", move |w| nav.back(w));
    }
    let heading = look::heading(w, bar, route.title());
    w.set_layout(heading, LayoutStyle::default().w(Sizing::Fill(1.)));
    let mut pages = vec![
        Route::Register,
        Route::Connect,
        Route::Settings,
        Route::Devices,
        Route::Mail,
        Route::Discovery,
        Route::Profile,
        Route::Credits,
    ];
    pages.retain(|p| p != route);
    crate::castle::menu(
        w,
        bar,
        "Pages",
        "Organ pages",
        pages.iter().map(Route::title).collect(),
        move |w, index| nav.open(w, pages[index].clone()),
    );
    let shortcuts = look::wrap_row(w, root);
    for (key, name, page) in [
        (1, "Organs", Route::Home),
        (2, "Nearby", Route::Nearby),
        (3, "Add contact", Route::Pair),
    ] {
        let current = *route == page || (key == 1 && matches!(route, Route::Organ(..)));
        let n = look::button(w, shortcuts, name, move |w| nav.open(w, page.clone()));
        w.part_key(n, format!("organ-page-{key}"));
        w.set_navigates(n, true);
        look::bind_button_selection(w, n, move |_| current);
    }
}

pub(crate) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    let nav = Nav {
        path: w.signal(vec![Route::Home]),
        camera: w.signal(None),
    };
    let snap = w.signal(Value::Null);
    let generation = w.signal(0u32);
    let connected = w.signal(false);
    let p = panel.clone();
    let global = panel.status;
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            w.set(connected, false);
            w.set(global, "Connecting…".into());
            p.watch(w, Page::Organs, move |w, v| {
                w.set(connected, !v.is_null());
                if !v.is_null() {
                    w.set(snap, v.clone());
                    w.set(global, "".into());
                }
            });
        });
    });
    let container = w.node(
        root,
        NodeKind::Box,
        look::column_layout().h(Sizing::Fill(1.)).clip(),
        Visual::NONE,
    );
    let p = panel.clone();
    crate::views::mount(
        w,
        panel,
        container,
        nav.path,
        |r| !matches!(r, Route::Organ(..) | Route::Connect),
        move |w, parent, route, status| {
            let page = w.node(
                parent,
                NodeKind::Box,
                look::column_layout()
                    .h(Sizing::Fill(1.))
                    .gap(look::PANEL_GAP),
                Visual::NONE,
            );
            header(w, page, route, nav);
            if let Route::Organ(uid, _) = route {
                let key = uid.clone();
                let name = look::value_label(
                    w,
                    page,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::LEAD,
                    look::INK,
                    "Selected Organ",
                    move |w| {
                        let data = w.get(snap);
                        rows(&data, "organs")
                            .iter()
                            .find(|row| row["uid"] == key)
                            .and_then(|row| row["head"].as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&key)
                            .into()
                    },
                );
                look::copyable_output(w, name);
            }
            let home = *route == Route::Home;
            let alerts = look::column(w, page, 0.);
            w.effect(move |w| {
                let online = w.get(connected);
                let state = w.get(global);
                let message = w.get(status);
                w.untrack(|w| {
                    if home || !online {
                        let row = look::row(w, alerts, look::COLUMN_GAP);
                        let label = if online {
                            "Local Organ connected".into()
                        } else if state.is_empty() {
                            "Disconnected".into()
                        } else {
                            state.clone()
                        };
                        look::live_output(
                            w,
                            row,
                            "Connection",
                            look::text(
                                look::SMALL,
                                if online { look::MUTED } else { look::WARNING },
                            ),
                            move |_| label.clone(),
                        );
                        button(w, row, "Reconnect", move |w| {
                            let n = w.peek(generation).unwrap_or_default();
                            w.set(generation, n.wrapping_add(1));
                        });
                    }
                    if !message.is_empty() {
                        look::report(w, alerts, "Status", move |_| message.clone());
                    }
                });
            });
            let body = if *route == Route::Settings {
                w.node(
                    page,
                    NodeKind::Box,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .gap(look::PANEL_GAP),
                    Visual::NONE,
                )
            } else {
                w.node(
                    page,
                    NodeKind::Scroll,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .scroll_y()
                        .gap(look::PANEL_GAP),
                    Visual::NONE,
                )
            };
            match route {
                Route::Home => overview::organs(w, body, snap, nav),
                Route::Organ(uid, detail) => {
                    overview::details(&p, w, body, snap, nav, uid, *detail)
                }
                Route::Register => overview::register(&p, w, body, nav, snap),
                Route::Nearby => pages::nearby(&p, w, body, snap, nav),
                Route::Pair => pairing::add_contact(&p, w, body, nav.camera),
                Route::Settings => {
                    if let Some(host) = w.ext::<LocalSettings>() {
                        (host.0)(w, p.item, body);
                    } else {
                        note(w, body, "Local settings unavailable");
                    }
                }
                Route::Devices => pages::devices(&p, w, body, snap, nav.camera),
                Route::Mail => pages::mail(&p, w, body),
                Route::Discovery => discovery::page(&p, w, body),
                Route::Profile => discovery::profile(&p, w, body, &json!({})),
                Route::Connect => identity::mount(&p, w, body),
                Route::Credits => lince_components::parts::credits(w, body, body, CREDITS),
            }
            (page, body)
        },
    );
    popup::escape_closes(w, container, Rc::new(move |w| nav.back(w)));
}
