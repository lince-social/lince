use super::*;
use lince_controls::popup;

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
    Enrol,
    Backup,
    Automation,
    Mail,
    Carriers,
    Copies,
    Invitations,
    Discovery,
    Posts,
    Searches,
    Conversations,
    Announce,
    Privacy,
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
            Self::Enrol => "Device enrolment",
            Self::Backup => "Root key backup",
            Self::Automation => "Automation on this Cell",
            Self::Mail => "Mail",
            Self::Carriers => "Carriers and pickup points",
            Self::Copies => "Outgoing copies",
            Self::Invitations => "Carrying requests",
            Self::Posts => "My announcements",
            Self::Searches => "Ask contacts and saved searches",
            Self::Conversations => "Requests and private conversations",
            Self::Announce => "New announcement",
            Self::Privacy => "Server and privacy",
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

    pub(super) fn destinations(self, w: &mut W, parent: Node, routes: &[Route]) {
        let area = look::column(w, parent, look::FOCUS_PAD);
        for route in routes.iter().cloned() {
            let name = look::tr_text(route.title());
            let n = look::row(w, area, look::COLUMN_GAP);
            w.set_layout(
                n,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .min_h(look::BUTTON_MIN_H)
                    .pad_xy(look::BUTTON_PAD[0], look::BUTTON_PAD[1])
                    .gap(look::COLUMN_GAP)
                    .align(
                        lince_content::style::Align::Start,
                        lince_content::style::Align::Centre,
                    ),
            );
            look::paragraph(w, n, look::BODY, look::INK, name);
            look::label(w, n, look::LEAD, look::MUTED, "›");
            look::make_button(w, n, Some(name.into()), move |w| {
                self.open(w, route.clone())
            });
            w.set_navigates(n, true);
            look::hover_visual(
                w,
                n,
                Visual {
                    fill: look::DIVIDER,
                    ..Visual::NONE
                },
                Visual {
                    fill: look::HOVER_TINT,
                    ..Visual::NONE
                },
            );
        }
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
    let bar = look::page_header(
        w,
        root,
        look::tr_text(route.title()),
        (*route != Route::Home).then_some(move |w: &mut W| nav.back(w)),
    );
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
        look::tr_text("Pages"),
        look::tr_text("Organ pages"),
        pages
            .iter()
            .map(|page| look::tr_text(page.title()))
            .collect(),
        move |w, index| nav.open(w, pages[index].clone()),
    );
    let shortcuts = look::wrap_row(w, root);
    for (key, name, page) in [
        (1, "Organs", Route::Home),
        (2, "Nearby", Route::Nearby),
        (3, "Add contact", Route::Pair),
    ] {
        let current = *route == page || (key == 1 && matches!(route, Route::Organ(..)));
        let n = look::button(w, shortcuts, look::tr_text(name), move |w| {
            nav.open(w, page.clone())
        });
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
    let drafts = address::Drafts::default();
    let open = drafts.clone();
    w.effect(move |w| {
        let data = w.get(snap);
        if data["organs"].is_array() {
            open.retain_addresses(&data);
        }
    });
    let generation = w.signal(0u32);
    let connected = w.signal(false);
    let p = panel.clone();
    let global = panel.status;
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            w.set(connected, false);
            w.set(global, look::tr_text("Connecting…").into());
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
                            look::tr_text("Local Organ connected").into()
                        } else if state.is_empty() {
                            look::tr_text("Disconnected").into()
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
                        button(w, row, look::tr_text("Reconnect"), move |w| {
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
                    overview::details(&p, w, body, snap, nav, uid, *detail, drafts.clone())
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
                Route::Devices => pages::devices(&p, w, body, snap, nav),
                Route::Enrol => pages::enrol(&p, w, body, nav.camera),
                Route::Automation => pages::automation(&p, w, body),
                Route::Backup => pages::backup(&p, w, body),
                Route::Mail => pages::mail(&p, w, body, nav),
                Route::Carriers => pages::carriers(&p, w, body, snap),
                Route::Copies => pages::copies(&p, w, body),
                Route::Invitations => pages::invitations(&p, w, body),
                Route::Discovery => discovery::page(&p, w, body, nav),
                Route::Announce => discovery::announce(&p, w, body),
                Route::Privacy
                | Route::Posts
                | Route::Searches
                | Route::Conversations
                | Route::Profile => discovery::details(&p, w, body, route.clone()),
                Route::Connect => identity::mount(&p, w, body),
                Route::Credits => lince_components::parts::credits(w, body, body, CREDITS),
            }
            (page, body)
        },
    );
    popup::escape_closes(w, container, Rc::new(move |w| nav.back(w)));
}
