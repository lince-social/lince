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
    Add,
    NewUser,
    User(String),
    Remove(String),
    Peer(String),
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
            Self::Add => "Add Organ",
            Self::NewUser => "New user",
            Self::User(_) => "User profile",
            Self::Remove(_) => "Remove Organ",
            Self::Peer(_) => "Nearby Cell",
            Self::Home => "Organ overview",
            Self::Nearby => "Nearby Cells",
            Self::Pair => "Pair Organ",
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
            Self::Searches => "Ask Organs and saved searches",
            Self::Conversations => "Requests and private conversations",
            Self::Announce => "New announcement",
            Self::Privacy => "Server and privacy",
            Self::Discovery => "Discovery",
            Self::Profile => "Public profile",
            Self::Connect => "Connect by UID",
            Self::Credits => "About Xeno",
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
pub struct Nav {
    pub(super) defaults: Signal<Value>,
    pub search: Signal<String>,
    pub actor_search: Signal<String>,
    pub local_management: Signal<bool>,
    pub(super) local: Signal<String>,
    pub(super) nearby: Signal<Option<bool>>,
    path: Signal<Vec<Route>>,
    camera: Signal<Option<Node>>,
}

#[derive(Clone, Default)]
pub struct Actors {
    pub gallery: Option<Rc<dyn Fn(&mut W, Node, &str, &[Value])>>,
    pub fiotes: Option<Rc<dyn Fn(&mut W, Node, &str, bool, &[Value])>>,
    pub profile: Option<Rc<dyn Fn(&mut W, Node, &str, &str, bool)>>,
}

impl Nav {
    pub fn new(w: &mut W, defaults: Signal<Value>) -> Self {
        Self {
            defaults,
            search: w.signal(String::new()),
            actor_search: w.signal(String::new()),
            local_management: w.signal(false),
            local: w.signal(String::new()),
            nearby: w.signal(None),
            path: w.signal(vec![Route::Home]),
            camera: w.signal(None),
        }
    }
    pub fn reset(self, w: &mut W) {
        self.home(w);
        w.set(self.search, String::new());
        w.set(self.actor_search, String::new());
        w.set(self.nearby, None);
        w.set(self.local, String::new());
        w.set(self.local_management, false);
    }
    pub fn home(self, w: &mut W) {
        self.open(w, Route::Home)
    }
    pub fn pairing(self, w: &mut W) {
        self.open(w, Route::Pair)
    }
    pub fn details(self, w: &mut W, id: &str) {
        self.home(w);
        self.open(w, Route::Organ(id.to_owned(), Detail::Summary));
    }
    pub fn user(self, w: &mut W, id: &str) {
        self.open(w, Route::User(id.into()))
    }
    pub fn add_label(self, w: &mut W) -> Option<&'static str> {
        if !w.get(self.local_management) {
            return None;
        }
        match w.get(self.path).last()? {
            Route::Home => Some("Add Organ"),
            Route::Organ(uid, Detail::Summary) if *uid == w.get(self.local) && !uid.is_empty() => {
                Some("Add Actor")
            }
            _ => None,
        }
    }
    pub fn overview_open(self, w: &mut W) -> bool {
        matches!(w.get(self.path).last(), Some(Route::Home))
    }
    pub fn creating_user(self, w: &mut W) -> bool {
        let path = w.get(self.path);
        w.get(self.local_management)
            && matches!(path.as_slice(),[..,Route::Organ(uid,Detail::Summary),Route::NewUser] if !uid.is_empty() && *uid==w.get(self.local))
    }
    pub fn actors_open(self, w: &mut W) -> bool {
        matches!(
            w.get(self.path).last(),
            Some(Route::Organ(_, Detail::Summary))
        )
    }
    pub fn new_user(self, w: &mut W) {
        if self.add_label(w) == Some("Add Actor") {
            self.open(w, Route::NewUser);
        }
    }
    pub fn add(self, w: &mut W) {
        if self.add_label(w) == Some("Add Organ") {
            self.open(w, Route::Add);
        }
    }
    pub fn escape(self, w: &mut W) -> bool {
        if w.get(self.path).len() > 1 {
            self.back(w);
            true
        } else {
            false
        }
    }
    pub(super) fn open(self, w: &mut W, route: Route) {
        w.set(self.camera, None);
        if matches!(route, Route::Organ(_, Detail::Summary)) {
            w.set(self.actor_search, String::new());
        }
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
    if matches!(route, Route::Home | Route::Organ(..)) {
        let pages = vec![
            Route::Nearby,
            Route::Pair,
            Route::Register,
            Route::Connect,
            Route::Settings,
            Route::Devices,
            Route::Mail,
            Route::Discovery,
            Route::Profile,
            Route::Credits,
        ];
        crate::castle::menu(
            w,
            bar,
            "…",
            look::tr_text("Organ tools"),
            pages
                .iter()
                .map(|page| look::tr_text(page.title()))
                .collect(),
            move |w, index| nav.open(w, pages[index].clone()),
        );
    }
    if !matches!(route, Route::Pair | Route::Nearby) {
        return;
    }
    let shortcuts = look::wrap_row(w, root);
    for (key, name, page) in [
        (1, "Organs", Route::Home),
        (2, "Nearby", Route::Nearby),
        (3, "Pair Organ", Route::Pair),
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

pub fn general(panel: &Rc<Panel>, w: &mut W, root: Node, nav: Nav, actors: Actors) {
    let catalog = w.signal(Rc::new(Vec::new()));
    if actors.profile.is_some() {
        panel.watch(w, Page::Access, move |w, data| {
            let local = data.as_array().is_some_and(|all| {
                all.iter().any(|r| {
                    r["kind"] == "permission_catalog"
                        && r["local"] == true
                        && r["user_create"] == true
                })
            });
            w.set(nav.local_management, local);
            w.set(
                catalog,
                Rc::new(data.as_array().cloned().unwrap_or_default()),
            );
        });
    }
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
                    let local = rows(v, "organs")
                        .iter()
                        .find(|v| v["slug"] == "local-organ")
                        .map(|r| string(r, "uid"))
                        .unwrap_or_default();
                    w.set(nav.local, local.to_owned());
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
        |r| {
            !matches!(
                r,
                Route::Organ(..)
                    | Route::Connect
                    | Route::User(..)
                    | Route::NewUser
                    | Route::Remove(..)
                    | Route::Peer(..)
            )
        },
        move |w, parent, route, status| {
            let page = w.node(
                parent,
                NodeKind::Box,
                look::column_layout()
                    .h(Sizing::Fill(1.))
                    .gap(look::PANEL_GAP),
                Visual::NONE,
            );
            if matches!(route, Route::Pair | Route::Nearby) {
                w.part_key(page, "organ-pairing-review");
            }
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
                            .and_then(|row| {
                                if row["slug"] == "local-organ" {
                                    Some("Lince")
                                } else {
                                    row["head"].as_str()
                                }
                            })
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&key)
                            .into()
                    },
                );
                look::copyable_output(w, name);
            }
            let alerts = look::column(w, page, 0.);
            w.effect(move |w| {
                let online = w.get(connected);
                let state = w.get(global);
                let message = w.get(status);
                w.untrack(|w| {
                    if !online {
                        let row = look::row(w, alerts, look::COLUMN_GAP);
                        let label = if state.is_empty() {
                            look::tr_text("Disconnected").into()
                        } else {
                            state.clone()
                        };
                        look::live_output(
                            w,
                            row,
                            "Connection",
                            look::text(look::SMALL, look::WARNING),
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
            let body = if matches!(route, Route::Settings | Route::Home) {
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
                Route::Add => nav.destinations(
                    w,
                    body,
                    &[Route::Register, Route::Pair, Route::Connect, Route::Nearby],
                ),
                Route::NewUser | Route::User(_) => {
                    let id = if let Route::User(id) = route {
                        Some(id.clone())
                    } else {
                        None
                    };
                    let (panel, actors) = (p.clone(), actors.clone());
                    w.effect(move |w| {
                        let all = w.get(catalog);
                        let local = w.get(nav.local);
                        w.untrack(|w| {
                            if let Some(uid) = &id {
                                let row =
                                    all.iter().find(|r| r["kind"] == "user" && r["id"] == *uid);
                                let name = row
                                    .map(|r| string(r, "name"))
                                    .filter(|n| !n.is_empty())
                                    .unwrap_or_else(|| {
                                        if uid == &local {
                                            look::tr_text("My profile")
                                        } else {
                                            uid
                                        }
                                    });
                                if let Some(gallery) = &actors.gallery {
                                    gallery(w, body, uid, &all)
                                }
                                if let Some(profile) = &actors.profile {
                                    profile(w, body, uid, name, false)
                                }
                                if row.is_none_or(|r| r["fiote"] != true) {
                                    pages::user_links(&panel, w, body, nav, uid, actors.clone());
                                }
                                if let Some(row) = row {
                                    crate::access::user(&panel, w, body, Some(row), &all, None);
                                } else if uid != &local {
                                    note(w, body, "Account details unavailable");
                                }
                            } else if !local.is_empty() && nav.creating_user(w) {
                                crate::access::user(&panel, w, body, None, &all, Some(nav));
                            }
                        })
                    });
                }
                Route::Peer(node) => pages::peer(&p, w, body, snap, nav, Some(node.clone())),
                Route::Remove(uid) => overview::remove(&p, w, body, snap, nav, uid),
                Route::Organ(uid, detail) => {
                    overview::details(&p, w, body, snap, nav, uid, *detail, drafts.clone());
                    if *detail == Detail::Summary && actors.profile.is_some() {
                        let (uid, panel, hooks) = (uid.clone(), p.clone(), actors.clone());
                        let roster = look::column(w, body, look::PANEL_GAP);
                        w.effect(move |w| {
                            let local = w.get(nav.local) == uid;
                            let all = w.get(catalog);
                            let data = w.get(snap);
                            if !rows(&data, "organs").iter().any(|r| r["uid"] == uid) {
                                return;
                            }
                            w.untrack(|w| {
                                crate::access::organ_role(&panel, w, roster, &uid, &all);
                                if let Some(build) = &hooks.fiotes {
                                    build(w, roster, &uid, local, &all)
                                }
                                section(w, roster, look::tr_text("Users"));
                                let (hooks, uid) = (hooks.clone(), uid.clone());
                                w.effect(move |w| {
                                    let query = w.get(nav.actor_search).trim().to_lowercase();
                                    w.untrack(|w| {
                                        for row in all.iter().filter(|r| {
                                            r["kind"] == "user"
                                                && r["fiote"] != true
                                                && r["organ"] == uid
                                                && ["name", "username", "id"].into_iter().any(
                                                    |field| {
                                                        string(r, field)
                                                            .to_lowercase()
                                                            .contains(&query)
                                                    },
                                                )
                                        }) {
                                            let id = string(row, "id").to_owned();
                                            let name = string(row, "name");
                                            if let Some(build) = &hooks.profile {
                                                build(w, roster, &id, name, true)
                                            } else {
                                                button(w, roster, name, move |w| nav.user(w, &id));
                                            }
                                        }
                                    })
                                });
                            })
                        });
                    }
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
    if let Some(bridge) = w.ext::<Behaviors>() {
        (bridge.mount)(w, panel, root, false);
    }
}
