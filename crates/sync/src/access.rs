use super::*;
use lince_controls::dropdown::{self, DropdownDef};
use serde_json::json;

pub struct Command(pub Value);
pub struct DefaultPortrait {
    pub draft: Rc<dyn Fn(&mut W, Node, Signal<Option<String>>, Signal<bool>) -> Signal<Value>>,
    pub refresh: Rc<dyn Fn(&mut W, lince_content::vocab::ItemId, &str)>,
}
fn send(p: &Rc<Panel>, w: &mut W, v: Value) {
    p.send(w, Request::Access(Command(v)));
}

const TITLE: f32 = 22.;
const HEADING: f32 = 18.;
const LINE: f32 = 14.;

fn line(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, LINE, look::INK, s);
}

fn id_of(row: &Value) -> String {
    row["uid"]
        .as_str()
        .or(row["id"].as_str())
        .map(str::to_owned)
        .or_else(|| row["id"].as_i64().map(|v| v.to_string()))
        .unwrap_or_default()
}

fn names(row: &Value, key: &str) -> Vec<String> {
    rows(row, key)
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

type OpenProfile = Rc<dyn Fn(&mut W, &str, bool, bool)>;

#[derive(Clone, Copy)]
pub struct RoleNav {
    pub search: Signal<String>,
    permission_query: Signal<String>,
    pub create: Signal<bool>,
    selected: Signal<Option<String>>,
    tab: Signal<usize>,
}

impl RoleNav {
    pub fn new(w: &mut W) -> Self {
        Self {
            search: w.signal(String::new()),
            permission_query: w.signal(String::new()),
            create: w.signal(false),
            selected: w.signal(None),
            tab: w.signal(0),
        }
    }
    pub fn reset(self, w: &mut W) {
        w.set(self.search, String::new());
        w.set(self.permission_query, String::new());
        w.set(self.create, false);
        w.set(self.selected, None);
        w.set(self.tab, 0);
    }
    pub fn new_role(self, w: &mut W) {
        if w.peek(self.create) == Some(true) {
            self.choose(w, String::new())
        }
    }
    fn choose(self, w: &mut W, id: String) {
        w.set(self.tab, 0);
        w.set(self.selected, Some(id));
    }
}

pub fn roles(
    w: &mut W,
    root: Node,
    item: ItemId,
    nav: RoleNav,
    prepare: bool,
    profile: OpenProfile,
) {
    let p = Panel::new(w, item, Page::Access);
    p.show_preparation.set(prepare);
    let catalog = w.signal(Rc::new(Vec::<Value>::new()));
    let generation = w.signal(0u32);
    let ready = w.signal(false);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            panel.watch(w, Page::Access, move |w, data| {
                w.set(
                    catalog,
                    Rc::new(data.as_array().cloned().unwrap_or_default()),
                );
                w.set(ready, data.is_array());
            })
        });
    });
    build(&p, w, root, catalog, ready, generation, nav, profile);
    if let Some(bridge) = w.ext::<Behaviors>() {
        (bridge.mount)(w, &p, root, false);
    }
}

#[allow(clippy::too_many_arguments)]
fn build(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    catalog: Signal<Rc<Vec<Value>>>,
    ready: Signal<bool>,
    generation: Signal<u32>,
    nav: RoleNav,
    profile: OpenProfile,
) {
    let header = look::row(w, root, look::COLUMN_GAP);
    let title = look::label(w, header, TITLE, look::INK, look::tr(look::Tr::Roles));
    w.set_layout(title, LayoutStyle::default().w(Sizing::Fill(1.)));
    button(w, header, look::tr(look::Tr::Refresh), move |w| {
        let n = w.peek(generation).unwrap_or(0);
        w.set(generation, n.wrapping_add(1));
    });
    let (status, busy) = (p.status, p.busy);
    let notice = look::column(w, root, 0.);
    w.effect(move |w| {
        let s = if w.get(busy) {
            Arc::from(look::tr_text("Saving…"))
        } else {
            w.get(status)
        };
        if !s.is_empty() {
            w.untrack(|w| {
                look::report(w, notice, "Status", move |_| s.clone());
            });
        }
    });
    let list = look::wrap_row(w, root);
    let page = w.signal(0usize);
    let pending = w.signal(None::<String>);
    w.effect(move |w| {
        w.get(nav.search);
        w.set(page, 0);
    });
    w.effect(move |w| {
        let all = w.get(catalog);
        let roles = all
            .iter()
            .filter(|r| r["kind"] == "role")
            .collect::<Vec<_>>();
        let create = roles.iter().any(|r| r["create"] == true)
            || all.iter().any(|r| {
                r["kind"] == "permission_catalog"
                    && r["role_read"] == true
                    && r["role_create"] == true
            });
        let selected = w.get(nav.selected);
        let created = w.get(pending);
        let loaded = w.get(ready);
        let query = w.get(nav.search).trim().to_lowercase();
        let at = w.get(page);
        w.untrack(|w| {
            w.set(nav.create, create);
            if !loaded {
                return;
            }
            if let Some(id) = created
                && let Some(i) = roles.iter().position(|r| id_of(r) == id)
            {
                w.set(pending, None);
                nav.choose(w, id);
                w.set(page, i / 8);
                return;
            }
            let available = selected.as_ref().is_some_and(|id| {
                (id.is_empty() && create) || roles.iter().any(|r| id_of(r) == *id)
            });
            if !available {
                let first = roles
                    .first()
                    .map(|r| id_of(r))
                    .or_else(|| create.then(String::new));
                if first != selected {
                    w.set(nav.selected, first);
                    w.set(nav.tab, 0);
                }
            }
            let matches = roles
                .iter()
                .filter(|r| string(r, "name").to_lowercase().contains(&query))
                .collect::<Vec<_>>();
            let pages = matches.len().div_ceil(8);
            let at = at.min(pages.saturating_sub(1));
            if at > 0 {
                button(w, list, look::tr(look::Tr::Previous), move |w| {
                    w.set(page, at - 1)
                });
            }
            for row in matches.iter().skip(at * 8).take(8) {
                let id = id_of(row);
                let current = selected.as_ref() == Some(&id);
                let n = look::button(w, list, string(row, "name"), move |w| {
                    nav.choose(w, id.clone())
                });
                look::bind_button_selection(w, n, move |_| current);
            }
            if at + 1 < pages {
                button(w, list, look::tr(look::Tr::Next), move |w| {
                    w.set(page, at + 1)
                });
            }
            if matches.is_empty() && !roles.is_empty() {
                line(w, list, look::tr_text("No matching Roles"));
            }
        });
    });
    let editor = w.node(
        root,
        NodeKind::Scroll,
        look::column_layout()
            .h(Sizing::Fill(1.))
            .scroll_y()
            .gap(look::PANEL_GAP)
            .pad(look::FOCUS_PAD),
        Visual::NONE,
    );
    let panel = p.clone();
    let active = w.memo(move |w| {
        let all = w.get(catalog);
        let selected = w.get(nav.selected);
        let current = all
            .iter()
            .find(|r| r["kind"] == "role" && Some(id_of(r)) == selected)
            .cloned();
        (
            selected,
            current,
            w.get(ready),
            w.get(nav.create),
            w.get(nav.tab),
        )
    });
    let drafts = Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    w.effect(move |w| {
        let (id, entry, loaded, create, tab) = w.read(active);
        w.untrack(|w| {
            if !loaded {
                return line(w, editor, look::tr_text("Loading Roles…"));
            }
            if let Some(row) = entry {
                role(
                    &panel,
                    w,
                    editor,
                    &row,
                    catalog,
                    nav,
                    tab,
                    profile.clone(),
                    drafts.clone(),
                );
            } else if id.as_deref() == Some("") && create {
                let name = caption_field(w, editor, "Role name", "", 100);
                let panel = panel.clone();
                look::guarded_button(
                    w,
                    editor,
                    look::tr_text("Create Role"),
                    panel.busy,
                    move |w| {
                        let name = value(w, name).trim().to_owned();
                        if name.is_empty() {
                            return w.set(panel.status, "Enter a Role name.".into());
                        }
                        if w.get(catalog).iter().any(|r| {
                            r["kind"] == "role" && string(r, "name").eq_ignore_ascii_case(&name)
                        }) {
                            return w.set(panel.status, "This Role already exists.".into());
                        }
                        panel.call(
                            w,
                            Request::Access(Command(json!({"action":"create-role","name":name}))),
                            move |w, result| {
                                if let Some(id) = result["created"].as_str() {
                                    w.set(pending, Some(id.into()));
                                    let next =
                                        w.peek(generation).unwrap_or_default().wrapping_add(1);
                                    w.set(generation, next);
                                }
                            },
                        );
                    },
                );
            } else {
                line(w, editor, look::tr_text("Roles unavailable"));
            }
        });
    });
}

pub(super) fn organ_role(p: &Rc<Panel>, w: &mut W, parent: Node, uid: &str, all: &[Value]) {
    let roles: Vec<_> = all
        .iter()
        .filter(|r| r["kind"] == "role")
        .filter_map(|r| {
            Some((
                string(r, "id").parse::<i64>().ok()?,
                Arc::<str>::from(string(r, "name")),
            ))
        })
        .collect();
    if roles.is_empty() {
        return;
    }
    if !all
        .iter()
        .any(|r| r["kind"] == "permission_catalog" && r["local"] == true)
    {
        return;
    }
    let grant = all
        .iter()
        .find(|r| r["kind"] == "organ_role" && r["organ"] == uid);
    let revision = grant.and_then(|r| r["revision"].as_i64()).unwrap_or(0);
    let current = grant.and_then(|r| r["role_id"].as_i64());
    let index = roles
        .iter()
        .position(|(id, _)| Some(*id) == current)
        .map_or(0, |i| i + 1);
    let mut names = vec![Arc::<str>::from(look::tr_text("No default Role"))];
    names.extend(roles.iter().map(|(_, name)| name.clone()));
    let selected = w.signal(index);
    look::label(
        w,
        parent,
        look::SECTION,
        look::INK,
        look::tr_text("Default Role"),
    );
    look::paragraph(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        look::tr_text(
            "Applies to current and future Actors of this Organ. Direct Roles remain in place.",
        ),
    );
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name: "Organ Role",
            placeholder: look::tr_text("No default Role"),
        },
        move |_| names.clone(),
        move |w| Some(w.get(selected)),
        move |w, i| w.set(selected, i),
    );
    let (panel, organ) = (p.clone(), uid.to_owned());
    button(w, parent, look::tr_text("Save default Role"), move |w| {
        let role = w
            .get(selected)
            .checked_sub(1)
            .and_then(|i| roles.get(i))
            .map(|r| r.0);
        send(
            &panel,
            w,
            json!({"action":"assign-organ-role","organ":organ,"role":role,"expected_revision":revision}),
        );
    });
}

pub fn record(w: &mut W, item: ItemId, root: Node, id: &str, fiote: bool) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let panel = Panel::new(w, item, Page::Access);
    let info = look::column(w, root, look::COLUMN_GAP);
    let actor = id.to_owned();
    panel.call(
        w,
        Request::Access(Command(json!({"action":"actor-record","person":id}))),
        move |w, value| {
            if w.ext::<DefaultPortrait>().is_none()
                && let Some(bytes) = value["photo"]
                    .as_str()
                    .and_then(|s| STANDARD.decode(s).ok())
            {
                let key = w.image_from_bytes(bytes.into());
                w.image(
                    info,
                    LayoutStyle::default().fixed(72., 72.),
                    Visual::NONE,
                    key,
                    lince_content::image::ImageFit::Contain,
                );
            }
            if let Some(body) = value["body"].as_str().filter(|s| !s.trim().is_empty()) {
                line(w, info, body)
            }
            if let Some(fields) = value["public"].as_object() {
                section(w, info, "Public profile");
                for (field, v) in fields {
                    line(
                        w,
                        info,
                        &format!("{field} · {}", v.as_str().unwrap_or_default()),
                    );
                }
            }
            section(w, info, "Assertions");
            let assertions = rows(value, "assertions");
            if assertions.is_empty() {
                note(w, info, "No visible assertions");
            }
            for assertion in assertions {
                let predicate = assertion[0].as_str().unwrap_or_default();
                let shown = assertion[1].as_str().map_or_else(
                    || predicate.to_owned(),
                    |object| format!("{predicate} · {object}"),
                );
                line(w, info, &shown);
            }
        },
    );
    if fiote {
        let controls = look::column(w, root, look::COLUMN_GAP);
        let status = panel.status;
        look::status(w, controls, "Role changes", move |w| w.get(status));
        let entry = w.signal(Value::Null);
        panel.watch(w, Page::Access, move |w, v| w.set(entry, v.clone()));
        w.effect(move |w| {
            let data = w.get(entry);
            w.untrack(|w| {
                if let Some(all) = data.as_array()
                    && let Some(row) = all.iter().find(|r| r["id"] == actor && r["fiote"] == true)
                {
                    user(&panel, w, controls, Some(row), all, None);
                }
            })
        });
    }
}

pub(super) fn user(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    entry: Option<&Value>,
    all: &[Value],
    nav: Option<organ::Nav>,
) {
    let create = entry.is_none();
    let empty = json!({});
    let row = entry.unwrap_or(&empty);
    look::label(
        w,
        parent,
        HEADING,
        look::INK,
        if create {
            look::tr_text("New user")
        } else if row["fiote"] == true {
            "Roles"
        } else {
            "User account"
        },
    );
    if let Some(role) = row["inherited_role"].as_str() {
        line(w, parent, &format!("Inherited from Organ · {role}"))
    }
    let credentials = if create || row["has_credentials"] == true {
        let username = caption_field(
            w,
            parent,
            look::tr(look::Tr::Username),
            string(row, "username"),
            256,
        );
        let name = caption_field(
            w,
            parent,
            look::tr(look::Tr::Name),
            string(row, "name"),
            500,
        );
        let caption = if create {
            look::tr(look::Tr::Password)
        } else {
            look::tr(look::Tr::NewPassword)
        };
        let password = caption_field(w, parent, caption, "", 1024);
        if let Some(f) = w.fields.get_mut(&password) {
            f.field.secret = true;
        }
        w.semantics(
            password,
            Semantics {
                role: Role::TextInput,
                name: Some(caption.into()),
                secret: true,
                ..Default::default()
            },
        );
        let description = caption_field(w, parent, "Description", string(row, "description"), 4096);
        let picture = w.signal(None::<String>);
        let label = w.signal(Arc::<str>::from(""));
        let clear = w.signal(false);
        let draft = if create {
            w.ext::<DefaultPortrait>()
                .map(|draw| (draw.draft)(w, parent, picture, clear))
        } else {
            None
        };
        let tools = look::wrap_row(w, parent);
        picker(
            w,
            tools,
            "Choose photo",
            p.item,
            FileMode::Read,
            FileScope::File,
            move |w, grant, path| {
                w.set(picture, Some(grant.to_owned()));
                w.set(clear, false);
                w.set(label, path.into());
            },
        );
        button(w, tools, "Remove photo", move |w| {
            w.set(picture, None);
            w.set(clear, true);
            w.set(label, "Photo will be removed".into());
        });
        look::status(w, parent, "Photo", move |w| w.get(label));
        Some((username, name, password, description, picture, clear, draft))
    } else {
        None
    };
    line(w, parent, look::tr_text("Assigned Roles"));
    let assigned = w.signal(names(
        row,
        if row["direct_roles"].is_array() {
            "direct_roles"
        } else {
            "roles"
        },
    ));
    look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        LINE,
        look::INK,
        "Assigned Roles",
        move |w| {
            let roles = w.get(assigned);
            if roles.is_empty() {
                "No Roles".into()
            } else {
                roles.join(", ").into()
            }
        },
    );
    let choices: Vec<String> = all
        .iter()
        .filter(|r| string(r, "kind") == "role")
        .map(|r| string(r, "name").to_owned())
        .collect();
    let options: Vec<Arc<str>> = choices.iter().map(|c| Arc::from(c.as_str())).collect();
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name: "Assigned Roles",
            placeholder: "Choose Role…",
        },
        move |_| options.clone(),
        |_| None,
        move |w, i| {
            let Some(role) = choices.get(i) else { return };
            let mut roles = w.peek(assigned).unwrap_or_default();
            if let Some(at) = roles.iter().position(|r| r == role) {
                roles.remove(at);
            } else {
                if create {
                    roles.clear();
                }
                roles.push(role.clone());
            }
            w.set(assigned, roles);
        },
    );
    let controls = look::wrap_row(w, parent);
    let uid = id_of(row);
    let revision = row["profile_revision"].as_i64().unwrap_or_default();
    if let Some((username, name, password, description, picture, clear, draft)) = credentials {
        let (panel, user) = (p.clone(), uid.clone());
        button(
            w,
            controls,
            if create {
                look::tr(look::Tr::CreateUser)
            } else {
                look::tr(look::Tr::SaveUser)
            },
            move |w| {
                if create && !nav.is_some_and(|nav| nav.creating_user(w)) {
                    return w.set(
                        panel.status,
                        "Only the local Organ can create users.".into(),
                    );
                }
                let (username, name, pw) = (value(w, username), value(w, name), value(w, password));

                let mut v = if create {
                    let roles = w.peek(assigned).unwrap_or_default();
                    if roles.len() != 1 {
                        return w.set(panel.status, "Choose one initial Role".into());
                    }
                    json!({"action":"create-user","username":username,"name":name,"password":pw,"role":roles[0]})
                } else {
                    json!({"action":"update-user","user":user,"username":username,"name":name,"password":pw})
                };
                w.set_field_text(password, "");
                v["profile"] = json!({"description":value(w,description),"revision":revision,"picture":w.peek(picture).flatten(),"clear":w.peek(clear),"iridescence":draft.and_then(|d|w.peek(d))});
                if let Some(nav) = nav {
                    panel.call(w, Request::Access(Command(v)), move |w, value| {
                        if let Some(uid) = value["created"].as_str() {
                            nav.user(w, uid);
                        }
                    })
                } else if let Some(draw) = w.ext::<DefaultPortrait>() {
                    let id = user.clone();
                    let item = panel.item;
                    panel.call(w, Request::Access(Command(v)), move |w, _| {
                        (draw.refresh)(w, item, &id)
                    });
                } else {
                    send(&panel, w, v)
                }
            },
        );
    }
    if create {
        return;
    }
    let record = caption_field(
        w,
        parent,
        "Record UID for effective authority preview",
        "",
        128,
    );
    let (panel, id, rev) = (
        p.clone(),
        uid.clone(),
        row["access_revision"].as_i64().unwrap_or(0),
    );
    button(w, controls, "Save assigned Roles", move |w| {
        let roles = w.peek(assigned).unwrap_or_default();
        send(
            &panel,
            w,
            json!({"action":"assign-roles","person":id,"roles":roles,"expected_revision":rev}),
        );
    });
    let result = w.signal(Arc::<str>::from(""));
    let (panel, id) = (p.clone(), uid.clone());
    button(
        w,
        parent,
        "Preview this Actor's Record authority",
        move |w| {
            if !w.operation_allowed("inspect access") {
                return;
            }
            let item = panel.item;
            let record = value(w, record);
            panel.call(
                w,
                Request::Access(Command(
                    json!({"action":"inspect-record-authority","person":id,"record_uid":record}),
                )),
                move |w, v| {
                    if w.rt.signal_alive(result.id) {
                        w.set(result, pretty(v).into());
                        let preview = v.get("authority").unwrap_or(v);
                        if preview["read"] == true
                            && preview["update_properties"]
                                .as_array()
                                .is_some_and(Vec::is_empty)
                        {
                            w.report_operation(item, "inspect access");
                        }
                    }
                },
            );
        },
    );
    look::status(w, parent, "Effective authority", move |w| w.get(result));
    if row["has_credentials"] != true && row["fiote"] != true {
        line(w, parent, "No local login");
    }
    for grant in rows(row, "effective_permissions") {
        look::paragraph(
            w,
            parent,
            look::SMALL,
            look::INK,
            &format!(
                "{} · supplied by {}",
                string(grant, "permission"),
                names(grant, "roles").join(", ")
            ),
        );
    }
    standing(p, w, parent, row, uid);
}

fn caption_field(w: &mut W, parent: Node, caption: &str, initial: &str, max: usize) -> Node {
    look::field(w, parent, caption, initial, max)
}

fn standing(p: &Rc<Panel>, w: &mut W, parent: Node, row: &Value, uid: String) {
    let part = look::column(w, parent, 6.);
    if row["active"] == false {
        line(w, part, "Soft-deleted · access disabled");
        if let Some(at) = row["deactivated_at"].as_str() {
            line(w, part, &format!("Soft-deleted on {at}"));
        }
        if let Some(note) = row["standing_note"].as_str().filter(|n| !n.is_empty()) {
            line(w, part, &format!("Note: {note}"));
        }
        let panel = p.clone();
        button(w, part, "Restore user", move |w| {
            send(
                &panel,
                w,
                json!({"action":"set-person-standing","person":uid,"active":true,"note":null}),
            )
        });
        return;
    }
    line(w, part, "Active");
    let asking = w.signal(false);
    button(w, part, "Soft-delete user…", move |w| w.set(asking, true));
    let confirm = look::column(w, part, 6.);
    let panel = p.clone();
    w.effect(move |w| {
        if !w.get(asking) {
            return;
        }
        let (panel, uid) = (panel.clone(), uid.clone());
        w.untrack(|w| {
            line(w, confirm, "Soft-delete this user? Access stops. Their login, Role, Person and history stay, and you can restore access here.");
            let note = caption_field(w, confirm, "Optional note", "", 1024);
            let controls = look::wrap_row(w, confirm);
            button(w, controls, look::tr(look::Tr::DeleteUser), move |w| {
                let text = value(w, note);
                send(&panel, w, json!({"action":"set-person-standing","person":uid,"active":false,"note":Some(text).filter(|s|!s.is_empty())}));
            });
            button(w, controls, look::tr(look::Tr::Cancel), move |w| w.set(asking, false));
        });
    });
}

type PolicyDrafts = Rc<RefCell<std::collections::BTreeMap<String, (String, i64)>>>;

fn assignments(w: &mut W, parent: Node, row: &Value, all: &[Value], open: OpenProfile) {
    let role = string(row, "name");
    let id = id_of(row);
    let mut count = 0;
    for entry in all {
        if entry["kind"] == "organ_role"
            && entry["role_id"]
                .as_i64()
                .is_some_and(|v| v.to_string() == id)
        {
            let uid = string(entry, "organ").to_owned();
            let link = open.clone();
            button(w, parent, &format!("Organ default · {uid}"), move |w| {
                link(w, &uid, true, false)
            });
            count += 1;
        }
        if entry["kind"] != "user" {
            continue;
        }
        let direct = rows(entry, "direct_roles").iter().any(|r| r == role);
        let inherited = entry["inherited_role"] == role;
        let source = match (direct, inherited) {
            (true, true) => "Direct + Organ",
            (true, false) => "Direct",
            (false, true) => "Organ",
            _ => continue,
        };
        let uid = id_of(entry);
        let fiote = entry["fiote"] == true;
        let link = open.clone();
        let name = string(entry, "name");
        let status = if entry["active"] == false {
            " · Inactive"
        } else {
            ""
        };
        button(
            w,
            parent,
            &format!("{name} · {source}{status}"),
            move |w| link(w, &uid, false, fiote),
        );
        count += 1;
    }
    if row["users_visible"] != true {
        line(w, parent, "Assignments unavailable");
    } else if count == 0 {
        line(w, parent, "No visible assignments");
    }
}

fn permission_list(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    row: &Value,
    all: &[Value],
    search: Signal<String>,
) {
    let Some(catalog) = all
        .iter()
        .find(|e| e["kind"] == "permission_catalog" && !rows(e, "keys").is_empty())
    else {
        return line(w, parent, look::tr_text("Permission catalog unavailable."));
    };
    let keys = names(catalog, "keys");
    let assignable = names(catalog, "assignable");
    let granted = names(row, "permissions");
    let role = string(row, "name").to_owned();
    let edit = row["assign"] == true;
    let head = look::row(w, parent, look::COLUMN_GAP);
    let filter = look::field_row(w, head);
    lince_controls::icon::glyph(
        w,
        filter,
        lince_controls::icon::Icon::Search,
        15.,
        look::MUTED,
    );
    let initial = w.peek(search).unwrap_or_default();
    let query = look::input(
        w,
        filter,
        LayoutStyle::default()
            .min_h(look::BUTTON_MIN_H)
            .pad(look::INPUT_PAD)
            .w(Sizing::Fill(1.)),
        look::tr_text("Search permissions"),
        &initial,
        256,
    );
    w.set_visual(query, Visual::NONE);
    look::label(
        w,
        head,
        look::SMALL,
        look::MUTED,
        &format!(
            "{} / {} {}",
            granted.len(),
            keys.len(),
            look::tr_text("granted")
        ),
    );
    if !edit {
        line(w, parent, look::tr_text("Read only"));
    }
    let list = look::column(w, parent, 4.);
    let p = p.clone();
    w.effect(move |w| {
        if let Some((text, _)) = w.field_value(query) {
            w.set(search, text.to_string());
        }
    });
    w.effect(move |w|{
        let q=w.get(search).trim().to_lowercase();
        let busy=w.get(p.busy);
        w.untrack(|w|{
            let mut groups=std::collections::BTreeMap::<&str,Vec<&str>>::new();
            for key in &keys {
                if key.contains(&q)||key.replace([':', '_']," ").contains(&q) {
                    groups.entry(key.split_once(':').map_or("General",|v|v.0)).or_default().push(key);
                }
            }
            if groups.is_empty(){line(w,list,look::tr_text("No matching permissions"));}
            for (group,options) in groups {
                let mut subject=group.replace('_'," ");
                if let Some(c)=subject.get_mut(0..1){c.make_ascii_uppercase()}
                look::label(w,list,look::SECTION,look::INK,look::tr_text(&subject));
                for key in options {
                    let held=granted.iter().any(|s|s==key);
                    let writable=edit && assignable.iter().any(|s|s==key);
                    let mut operation=key.split_once(':').map_or(key,|v|v.1).replace('_'," ");
                    if let Some(c)=operation.get_mut(0..1){c.make_ascii_uppercase()}
                    let line=look::row(w,list,look::COLUMN_GAP);
                    let (panel,role,key)=(p.clone(),role.clone(),key.to_owned());
                    let change=key.clone();
                    let control=look::switch_as(w,line,&key,Some(look::tr_text(&operation)),move |_|held,move |w|{
                        if writable && w.peek(panel.busy)==Some(false) {
                            send(&panel,w,json!({"action":if held{"revoke-permission"}else{"grant-permission"},"role":role,"permission":change}));
                        }
                    });
                    if !writable||busy{
                        if let Some(s)=w.rows.semantics.get_mut(&control){s.disabled=true;}
                        if let Some(h)=w.rows.handlers.get_mut(&control){h.focusable=false;}
                    }
                    w.label(line,LayoutStyle::default().w(Sizing::Fill(1.)).clip(),look::text(look::SMALL,look::MUTED),&key);
                }
            }
        })
    });
}

#[allow(clippy::too_many_arguments)]
fn role(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    row: &Value,
    catalog: Signal<Rc<Vec<Value>>>,
    nav: RoleNav,
    tab: usize,
    open: OpenProfile,
    drafts: PolicyDrafts,
) {
    let role = string(row, "name").to_owned();
    let key = id_of(row);
    let Ok(id) = key.parse::<i64>() else {
        return line(w, parent, "Invalid Role ID");
    };
    let rev = row["revision"].as_i64().unwrap_or(0);
    let controls = look::wrap_row(w, parent);
    if row["update"] == true {
        let name = caption_field(w, controls, "Role name", &role, 100);
        let panel = p.clone();
        look::guarded_button(
            w,
            controls,
            look::tr_text("Rename Role"),
            p.busy,
            move |w| {
                let name = value(w, name);
                send(
                    &panel,
                    w,
                    json!({"action":"rename-role","role":id,"name":name,"expected_revision":rev}),
                );
            },
        );
    } else {
        look::label(w, controls, HEADING, look::INK, &role);
    }
    if row["delete"] == true {
        let asking = w.signal(false);
        button(w, controls, "Delete Role…", move |w| w.set(asking, true));
        let question = look::stack(w, parent);
        let (panel, entry, link) = (p.clone(), row.clone(), open.clone());
        w.effect(move |w| {
            if !w.get(asking) {
                return;
            }
            let all = w.get(catalog);
            let panel = panel.clone();
            w.untrack(|w| {
                line(w, question, &format!("Delete {}?", string(&entry, "name")));
                assignments(w, question, &entry, &all, link.clone());
                let actions = look::wrap_row(w, question);
                look::guarded_button(
                    w,
                    actions,
                    look::tr(look::Tr::DeleteRole),
                    panel.busy,
                    move |w| {
                        panel.call(
                            w,
                            Request::Access(Command(
                                json!({"action":"delete-role","role":id,"expected_revision":rev}),
                            )),
                            move |w, _| w.set(nav.selected, None),
                        );
                    },
                );
                button(w, actions, look::tr(look::Tr::Cancel), move |w| {
                    w.set(asking, false)
                });
            });
        });
    }
    let tabs = look::wrap_row(w, parent);
    for (i, label) in ["Permissions", "Assigned to", "Record policy"]
        .into_iter()
        .enumerate()
    {
        let n = look::button(w, tabs, look::tr_text(label), move |w| w.set(nav.tab, i));
        look::bind_button_selection(w, n, move |_| tab == i);
    }
    if tab < 2 {
        let (panel, entry) = (p.clone(), row.clone());
        w.effect(move |w| {
            let all = w.get(catalog);
            w.untrack(|w| {
                if tab == 0 {
                    permission_list(&panel, w, parent, &entry, &all, nav.permission_query)
                } else {
                    assignments(w, parent, &entry, &all, open.clone())
                }
            });
        });
        return;
    }
    if !w
        .get(catalog)
        .iter()
        .any(|r| r["kind"] == "permission_catalog")
    {
        return line(w, parent, "Record policy unavailable");
    }
    let existing = row
        .get("policy")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({"read":{"all":[]},"grants":[]}));
    if row["assign"] != true || row["update"] != true {
        line(w, parent, look::tr_text("Read only"));
        line(w, parent, &pretty(&existing));
        return;
    }
    let revision = row["policy_revision"].as_i64().unwrap_or(0);
    let original = pretty(&existing);
    let (content, policy_rev) = drafts
        .borrow()
        .get(&key)
        .cloned()
        .unwrap_or_else(|| (original.clone(), revision));
    if revision != policy_rev {
        line(w, parent, "Policy changed. Reload to discard your draft.");
        let copy = drafts.clone();
        let uid = key.clone();
        button(w, parent, "Reload policy", move |w| {
            copy.borrow_mut().remove(&uid);
            w.set(nav.tab, 0);
        });
    }
    line(w, parent, "Policy");
    let policy = w.field(
        parent,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(
                8. * look::INPUT * look::INPUT_LINE_HEIGHT + 2. * look::INPUT_PAD,
            ))
            .pad(look::INPUT_PAD),
        look::field_visual(),
        look::input_text(),
        lince_content::world::FieldBinding::Local,
        true,
    );
    w.semantics(
        policy,
        Semantics {
            role: Role::TextInput,
            name: Some("Policy".into()),
            ..Default::default()
        },
    );
    if let Some(f) = w.fields.get_mut(&policy) {
        f.field.max_chars = 65536;
    }
    w.set_field_text(policy, &content);
    let (copy, uid) = (drafts.clone(), key.clone());
    w.effect(move |w| {
        if let Some((text, _)) = w.field_value(policy) {
            if text.as_ref() == original {
                copy.borrow_mut().remove(&uid);
            } else {
                copy.borrow_mut()
                    .insert(uid.clone(), (text.to_string(), policy_rev));
            }
        }
    });
    grants(p, w, parent, policy);
    super::policy::controls(w, parent, policy, false, p.status);
    let panel = p.clone();
    button(
        w,
        parent,
        "Save Record policy",
        move |w| match serde_json::from_str::<Value>(&value(w, policy)) {
            Ok(v) => {
                let (drafts, key) = (drafts.clone(), key.clone());
                panel.call(w,Request::Access(Command(json!({"action":"set-role-policy","role":role,"policy":v,"expected_revision":policy_rev}))),move |_,_|{drafts.borrow_mut().remove(&key);});
            }
            Err(e) => w.set(panel.status, e.to_string().into()),
        },
    );
}

fn grants(p: &Rc<Panel>, w: &mut W, parent: Node, policy: Node) {
    let part = look::column(w, parent, 6.);
    let parsed = w.memo(move |w| {
        let text = w.field_value(policy).map(|(t, _)| t).unwrap_or_default();
        serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|v| v["grants"].is_array())
    });
    let status = p.status;
    let edit = Rc::new(
        move |w: &mut W, f: &dyn Fn(&mut W, &mut Vec<Value>) -> Result<(), String>| {
            let text = value(w, policy);
            let Some(mut doc) = serde_json::from_str::<Value>(&text)
                .ok()
                .filter(|v| v["grants"].is_array())
            else {
                return w.set(
                    status,
                    "Fix the policy draft before changing its grants.".into(),
                );
            };
            let Some(grants) = doc["grants"].as_array_mut() else {
                return;
            };
            match f(w, grants) {
                Ok(()) => {
                    w.set_field_text(policy, &pretty(&doc));
                    w.set(
                        status,
                        "Policy draft updated. Save it to apply these grants.".into(),
                    );
                }
                Err(e) => w.set(status, e.into()),
            }
        },
    );
    let alive = w.signal(());
    let owner = p.item;
    let selector = Rc::new(move |w: &mut W, grant: Option<usize>| {
        let Some(host) = w.ext::<lince_component_hosts::ProteinSelector>() else {
            return;
        };
        let Some(doc) = serde_json::from_str::<Value>(&value(w, policy))
            .ok()
            .filter(|v| v["grants"].is_array())
        else {
            return w.set(status, "Fix the policy before editing its selector.".into());
        };
        let current = match grant {
            Some(index) => match doc["grants"].get(index) {
                Some(g) => g["selector"].clone(),
                None => return,
            },
            None => doc["read"].clone(),
        };
        let chosen = Rc::new(move |w: &mut W, query: &Value| {
            if !w.rt.signal_alive(alive.id) {
                return;
            }
            let Some(mut doc) = serde_json::from_str::<Value>(&value(w, policy))
                .ok()
                .filter(|v| v["grants"].is_array())
            else {
                return;
            };
            let chosen = json!({ "all": query["where"].clone() });
            match grant {
                Some(index) => match doc["grants"].get_mut(index) {
                    Some(g) => g["selector"] = chosen,
                    None => return,
                },
                None => doc["read"] = chosen,
            }
            w.set_field_text(policy, &pretty(&doc));
            w.set(
                status,
                "Selector updated. Save the policy to apply it.".into(),
            );
        });
        (host.0)(
            w,
            Some(owner),
            "Authority selector",
            &json!({ "source": "record", "where": [current] }),
            "Use this selector in the policy",
            chosen,
        );
    });
    w.effect(move |w| {
        let Some(doc) = w.read(parsed) else { return };
        let (edit, selector) = (edit.clone(), selector.clone());
        w.untrack(|w| {
            let open = selector.clone();
            button(w, part, "Edit read selector with Protein", move |w| open(w, None));
            let add = look::wrap_row(w, part);
            for (name, operation) in [("Add creation grant", "create"), ("Add update grant", "update"), ("Add deletion grant", "delete"), ("Add restoration grant", "restore")] {
                let edit = edit.clone();
                button(w, add, name, move |w| {
                    edit(w, &|_, grants| {
                        if grants.len() >= 128 {
                            return Ok(());
                        }
                        let properties: &[&str] = match operation {
                            "create" | "restore" => &["kind", "head", "body", "quantity", "organ"],
                            "update" => &["head", "body", "quantity"],
                            _ => &["slug"],
                        };
                        grants.push(json!({"operation":operation,"selector":{"kind_eq":"plain"},"properties":properties,"assertions_add":[],"assertions_remove":[]}));
                        Ok(())
                    })
                });
            }
            for (index, grant) in rows(&doc, "grants").iter().enumerate() {
                let controls = look::column(w, part, 6.);
                let operation = string(grant, "operation");
                let mut chars = operation.chars();
                let operation = chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default();
                look::label(w, controls, look::LEAD, look::INK, &format!("Grant {} · {operation}", index + 1));
                let open = selector.clone();
                button(w, controls, "Edit selector with Protein", move |w| open(w, Some(index)));
                let fields = look::wrap_row(w, controls);
                for (name, key) in [("Kind", "kind"), ("Owner Organ", "organ"), ("Head", "head"), ("Body", "body"), ("Quantity", "quantity"), ("Slug", "slug"), ("Unit", "unit"), ("Place", "place")] {
                    let on = rows(grant, "properties").iter().any(|v| v == key);
                    let edit = edit.clone();
                    button(w, fields, &format!("{} {name}", if on { "✓" } else { "+" }), move |w| {
                        edit(w, &|_, grants| {
                            let Some(props) = grants.get_mut(index).and_then(|g| g["properties"].as_array_mut()) else { return Ok(()) };
                            if let Some(at) = props.iter().position(|v| v == key) {
                                props.remove(at);
                            } else {
                                props.push(json!(key));
                            }
                            Ok(())
                        })
                    });
                }
                let predicate = caption_field(w, controls, "Assertion Concept UID", "", 64);
                let target = caption_field(w, controls, "Assertion target (empty for tag, Record UID, or *)", "", 64);
                let assertions = look::wrap_row(w, controls);
                for (name, key) in [("Allow adding this assertion", "assertions_add"), ("Allow removing this assertion", "assertions_remove")] {
                    let edit = edit.clone();
                    button(w, assertions, name, move |w| {
                        edit(w, &|w, grants| {
                            let (concept, to) = (value(w, predicate).trim().to_owned(), value(w, target).trim().to_owned());
                            if concept.is_empty() {
                                return Err("Use a Concept UID and an optional Record UID or URL, or * for any readable Record.".into());
                            }
                            let target = if to.is_empty() { json!("unary") } else if to == "*" { json!("any_readable_record") } else if to.contains("://") { json!({"uri":to}) } else { json!({"record":to}) };
                            let Some(rules) = grants.get_mut(index).and_then(|g| g[key].as_array_mut()) else { return Ok(()) };
                            if rules.len() >= 128 {
                                return Err("Keep each grant within 128 assertion rules.".into());
                            }
                            rules.push(json!({"predicate_uid":concept,"target":target,"role":"ordinary","properties":[]}));
                            Ok(())
                        })
                    });
                }
                for (key, verb) in [("assertions_add", look::tr(look::Tr::Add)), ("assertions_remove", look::tr(look::Tr::Remove))] {
                    for (rule_index, rule) in rows(grant, key).iter().enumerate() {
                        let entry = look::wrap_row(w, controls);
                        let target = match &rule["target"] {
                            Value::String(s) if s == "unary" => "Unary".to_owned(),
                            Value::String(s) if s == "any_readable_record" => "AnyReadableRecord".to_owned(),
                            Value::Object(o) => o.iter().next().map(|(k, v)| format!("{}({v})", if k == "uri" { "Uri" } else { "Record" })).unwrap_or_default(),
                            other => other.to_string(),
                        };
                        let role = if rule["role"] == "identity" { "Identity" } else { "Ordinary" };
                        line(w, entry, &format!("{verb} {} · {target} · {role}", string(rule, "predicate_uid")));
                        for (name, property) in [("Assertion quantity", "quantity"), ("Assertion unit", "unit")] {
                            let on = rows(rule, "properties").iter().any(|v| v == property);
                            let edit = edit.clone();
                            button(w, entry, &format!("{} {name}", if on { "✓" } else { "+" }), move |w| {
                                edit(w, &|_, grants| {
                                    let Some(props) = grants.get_mut(index).and_then(|g| g[key].get_mut(rule_index)).and_then(|r| r["properties"].as_array_mut()) else { return Ok(()) };
                                    if let Some(at) = props.iter().position(|v| v == property) {
                                        props.remove(at);
                                    } else {
                                        props.push(json!(property));
                                    }
                                    Ok(())
                                })
                            });
                        }
                        let edit = edit.clone();
                        button(w, entry, "Remove rule", move |w| {
                            edit(w, &|_, grants| {
                                if let Some(rules) = grants.get_mut(index).and_then(|g| g[key].as_array_mut()).filter(|r| rule_index < r.len()) {
                                    rules.remove(rule_index);
                                }
                                Ok(())
                            })
                        });
                    }
                }
                let edit = edit.clone();
                button(w, controls, "Remove this grant", move |w| {
                    edit(w, &|_, grants| {
                        if index < grants.len() {
                            grants.remove(index);
                        }
                        Ok(())
                    })
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;

    #[test]
    fn grant_search_and_policy_edits_survive_updates_and_withheld_permissions_show_no_switches() {
        let saved = Rc::new(Cell::new(None));
        let keep = saved.clone();
        let mut d = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Access);
            let nav = RoleNav::new(w);
            let catalog = w.signal(Rc::new(Vec::new()));
            let ready = w.signal(true);
            let reload = w.signal(0);
            build(
                &p,
                w,
                root,
                catalog,
                ready,
                reload,
                nav,
                Rc::new(|_, _, _, _| {}),
            );
            keep.set(Some((nav, catalog)));
        });
        let (nav, catalog) = saved.get().unwrap();
        let role = json!({"kind":"role","id":"1","name":"Writer","create":true,"update":true,"assign":true,"permissions":["record:read"],"revision":1});
        let rights = json!({"kind":"permission_catalog","keys":["record:read","record:update"],"assignable":["record:read"]});
        d.w()
            .set(catalog, Rc::new(vec![role.clone(), rights.clone()]));
        d.pump();
        assert_eq!(d.w().peek(nav.selected).unwrap().as_deref(), Some("1"));
        let search = d.find(Role::TextInput, "Search permissions").unwrap();
        d.w().set_field_text(search, "update");
        d.pump();
        assert!(d.find(Role::CheckBox, "record:read").is_none());
        let disabled = d.find(Role::CheckBox, "record:update").unwrap();
        assert!(d.c.w.rows.semantics[&disabled].disabled);
        d.click(Role::Button, "Record policy").unwrap();
        let policy = d.find(Role::TextInput, "Policy").unwrap();
        let text = r#"{"read":{"all":[]},"grants":[]}"#;
        d.w().set_field_text(policy, text);
        d.pump();
        d.w().set(nav.search, "different".into());
        d.pump();
        assert_eq!(d.c.w.field_text(policy), Some(text));
        d.click(Role::Button, "Permissions").unwrap();
        let search = d.find(Role::TextInput, "Search permissions").unwrap();
        assert_eq!(d.c.w.field_text(search), Some("update"));
        d.click(Role::Button, "Record policy").unwrap();
        let mut revised = role.clone();
        revised["revision"] = 2.into();
        d.w().set(catalog, Rc::new(vec![revised, rights]));
        d.pump();
        let policy = d.find(Role::TextInput, "Policy").unwrap();
        assert_eq!(d.c.w.field_text(policy), Some(text));
        d.click(Role::Button, "Permissions").unwrap();
        d.w().set(catalog, Rc::new(vec![role]));
        d.pump();
        assert!(d.find(Role::CheckBox, "record:update").is_none());
        assert!(d.find(Role::TextInput, "Search permissions").is_none());
        nav.new_role(d.w());
        d.pump();
        assert!(d.find(Role::Button, "Create Role").is_some());
    }

    #[test]
    fn the_editors_show_the_old_standing_permissions_and_grants() {
        let kept = Rc::new(Cell::new(None::<(Signal<Rc<Vec<Value>>>, Signal<bool>)>));
        let k = kept.clone();
        let mut d = double(move |w, item, root| {
            w.set_ext(Rc::new(Host(Rc::new(|_, _, _| Err("offline".into())))));
            let p = Panel::new(w, item, Page::Access);
            let (catalog, ready, generation) = (
                w.signal(Rc::new(Vec::new())),
                w.signal(false),
                w.signal(0u32),
            );
            let nav = RoleNav::new(w);
            build(
                &p,
                w,
                root,
                catalog,
                ready,
                generation,
                nav,
                Rc::new(|_, _, _, _| {}),
            );
            k.set(Some((catalog, ready)));
        });
        let (catalog, ready) = kept.get().expect("built");
        d.w().set(catalog, Rc::new(vec![
            json!({"kind":"user","id":"u1","name":"Ana","username":"ana","roles":["Owner"],"has_credentials":true,"active":true}),
            json!({"kind":"role","id":"7","name":"Owner","revision":1,"assign":true,"update":true,"permissions":["read"],"policy":{"read":{"all":[]},"grants":[{"operation":"update","selector":{"kind_eq":"plain"},"properties":["head"],"assertions_add":[],"assertions_remove":[]}]}}),
            json!({"kind":"permission_catalog","keys":["read","assign"],"assignable":["read","assign"]}),
        ]));
        d.w().set(ready, true);
        d.pump();
        let mut profile = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Access);
            let actor = json!({"kind":"user","id":"u1","name":"Ana","username":"ana","roles":["Owner"],"has_credentials":true,"active":true});
            user(&p, w, root, Some(&actor), &[], None);
        });
        assert!(
            profile
                .find(
                    Role::TextInput,
                    "Record UID for effective authority preview"
                )
                .is_some()
        );
        assert!(profile.find(Role::Label, "Active").is_some());
        profile
            .click(Role::Button, "Soft-delete user…")
            .expect("the standing");
        profile.pump();
        assert!(profile.find(Role::TextInput, "Optional note").is_some());
        d.click(Role::Button, "Owner").expect("the Role");
        d.pump();
        assert!(
            d.find(Role::CheckBox, "read")
                .is_some_and(|n| d.c.w.rows.semantics[&n].checked == Some(true))
                && d.find(Role::CheckBox, "assign")
                    .is_some_and(|n| d.c.w.rows.semantics[&n].checked == Some(false))
        );
        d.click(Role::Button, "Record policy").unwrap();
        d.pump();
        assert!(
            d.find(Role::Label, "Grant 1 · Update").is_some(),
            "the draft's grant"
        );
        d.click(Role::Button, "Add deletion grant")
            .expect("a grant");
        d.pump();
        assert!(
            d.find(Role::Label, "Grant 2 · Delete").is_some(),
            "the draft changed"
        );
        assert!(
            d.find(Role::Button, "✓ Slug").is_some(),
            "its old properties"
        );
    }

    #[test]
    fn a_selector_is_edited_with_protein() {
        type Opened = Option<(
            Option<ItemId>,
            String,
            Value,
            String,
            Rc<lince_component_hosts::SelectorChosen>,
        )>;
        let opened: Rc<RefCell<Opened>> = Rc::default();
        let (kept, o) = (
            Rc::new(Cell::new(None::<(Signal<Rc<Vec<Value>>>, Signal<bool>)>)),
            opened.clone(),
        );
        let k = kept.clone();
        let castle = Rc::new(Cell::new(None::<ItemId>));
        let c = castle.clone();
        let mut d = double(move |w, item, root| {
            c.set(Some(item));
            w.set_ext(Rc::new(Host(Rc::new(|_, _, _| Err("offline".into())))));
            let o = o.clone();
            w.set_ext(Rc::new(lince_component_hosts::ProteinSelector(Rc::new(
                move |_, near, name, query, label, chosen| {
                    *o.borrow_mut() = Some((near, name.into(), query.clone(), label.into(), chosen))
                },
            ))));
            let p = Panel::new(w, item, Page::Access);
            let (catalog, ready, generation) = (
                w.signal(Rc::new(Vec::new())),
                w.signal(false),
                w.signal(0u32),
            );
            let nav = RoleNav::new(w);
            build(
                &p,
                w,
                root,
                catalog,
                ready,
                generation,
                nav,
                Rc::new(|_, _, _, _| {}),
            );
            k.set(Some((catalog, ready)));
        });
        let (catalog, ready) = kept.get().expect("built");
        d.w().set(catalog, Rc::new(vec![json!({"kind":"role","id":"7","name":"Owner","revision":1,"assign":true,"update":true,"permissions":[],"policy":{"read":{"kind_eq":"plain"},"grants":[]}}),json!({"kind":"permission_catalog","keys":["read"]})]));
        d.w().set(ready, true);
        d.pump();
        d.click(Role::Button, "Owner").expect("the Role");
        d.pump();
        d.click(Role::Button, "Record policy").unwrap();
        d.pump();
        d.click(Role::Button, "Edit read selector with Protein")
            .expect("the old button");
        let (near, name, query, label, chosen) = opened
            .borrow_mut()
            .take()
            .expect("a Protein Castle asked for");
        assert_eq!(
            (name.as_str(), label.as_str()),
            ("Authority selector", "Use this selector in the policy")
        );
        assert_eq!(near, castle.get(), "placed from this castle, as the old");
        assert!(near.is_some());
        assert_eq!(
            query,
            json!({"source":"record","where":[{"kind_eq":"plain"}]})
        );
        chosen(
            d.w(),
            &json!({"source":"record","where":[{"all":[{"kind_eq":"task"}]}]}),
        );
        d.pump();
        let policy = d.find(Role::TextInput, "Policy").expect("the draft");
        let draft: Value = serde_json::from_str(&value(d.w(), policy)).expect("JSON");
        assert_eq!(draft["read"], json!({"all":[{"all":[{"kind_eq":"task"}]}]}));
    }
}
