use super::*;
use lince_controls::dropdown::{self, DropdownDef};
use serde_json::json;

pub struct Command(pub Value);
fn send(p: &Rc<Panel>, w: &mut W, v: Value) {
    p.send(w, Request::Access(Command(v)));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Users,
    Roles,
}

const PAGE: usize = 8;
const TITLE: f32 = 22.;
const HEADING: f32 = 18.;
const LINE: f32 = 14.;

fn line(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, LINE, look::INK, s);
}

fn is_user(row: &Value) -> bool {
    matches!(string(row, "kind"), "person" | "user")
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

pub fn roles(w: &mut W, root: Node, item: ItemId) {
    let p = Panel::new(w, item, Page::Access);
    let scroll = w.node(
        root,
        NodeKind::Scroll,
        look::column_layout()
            .h(Sizing::Fill(1.))
            .scroll_y()
            .gap(look::PANEL_GAP)
            .pad(look::PANEL_PAD),
        Visual::NONE,
    );
    if let Some(bridge) = w.ext::<Behaviors>() {
        (bridge.mount)(w, &p, scroll, false);
    }
    mount_as(&p, w, scroll, true);
}

pub(super) fn mount(p: &Rc<Panel>, w: &mut W, root: Node) {
    mount_as(p, w, root, false)
}

fn mount_as(p: &Rc<Panel>, w: &mut W, root: Node, roles_only: bool) {
    let catalog = w.signal(Rc::new(Vec::<Value>::new()));
    let ready = w.signal(false);
    let generation = w.signal(0u32);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            panel.watch(w, Page::Access, move |w, data| {
                let entries = data.as_array().cloned().unwrap_or_default();
                w.set(catalog, Rc::new(entries));
                w.set(ready, true);
            })
        });
    });
    build(p, w, root, catalog, ready, generation, roles_only);
}

fn build(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    catalog: Signal<Rc<Vec<Value>>>,
    ready: Signal<bool>,
    generation: Signal<u32>,
    roles_only: bool,
) {
    look::label(
        w,
        root,
        TITLE,
        look::INK,
        if roles_only {
            "Roles"
        } else {
            "Access Control"
        },
    );
    look::label(w, root, LINE, look::INK, "Local Organ · owner connection");
    let tab = w.signal(if roles_only { Tab::Roles } else { Tab::Users });
    let page = w.signal(0usize);
    let selected = w.signal(None::<String>);
    let tabs = look::wrap_row(w, root);
    for (label, t) in [
        (look::tr(look::Tr::Users), Tab::Users),
        (look::tr(look::Tr::Roles), Tab::Roles),
    ] {
        if roles_only {
            break;
        }
        button(w, tabs, label, move |w| {
            w.set(tab, t);
            w.set(page, 0);
            w.set(selected, None);
        });
    }
    button(w, tabs, look::tr(look::Tr::Refresh), move |w| {
        let n = w.peek(generation).unwrap_or(0);
        w.set(generation, n.wrapping_add(1));
    });
    let status = p.status;
    let n = w.bound_label(
        root,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(LINE, look::INK),
        move |w| {
            let s = w.get(status);
            if s.is_empty() {
                "Select an entry or create one.".into()
            } else {
                s
            }
        },
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("Status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let list = look::stack(w, root);
    w.effect(move |w| {
        let (t, all, at) = (w.get(tab), w.get(catalog), w.get(page));
        w.untrack(|w| entries(w, list, t, &all, at, page, selected));
    });
    let editor = look::stack(w, root);
    let p = p.clone();
    w.effect(move |w| {
        let (t, chosen, all, ready) = (w.get(tab), w.get(selected), w.get(catalog), w.get(ready));
        w.untrack(|w| {
            if !ready {
                return line(
                    w,
                    editor,
                    "Waiting for users and Roles. Use Refresh to retry.",
                );
            }
            let entry = chosen.as_ref().and_then(|id| {
                all.iter().find(|r| {
                    (t == Tab::Users) == is_user(r)
                        && string(r, "kind") != "permission_catalog"
                        && id_of(r) == *id
                })
            });
            if chosen.is_some() && entry.is_none() {
                return line(
                    w,
                    editor,
                    "This entry is no longer available. Refresh or select another.",
                );
            }
            match t {
                Tab::Users => user(&p, w, editor, entry, &all),
                Tab::Roles => role(&p, w, editor, entry, &all),
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn entries(
    w: &mut W,
    list: Node,
    t: Tab,
    all: &[Value],
    at: usize,
    page: Signal<usize>,
    selected: Signal<Option<String>>,
) {
    let shown: Vec<&Value> = all
        .iter()
        .filter(|r| {
            if t == Tab::Users {
                is_user(r)
            } else {
                string(r, "kind") == "role"
            }
        })
        .collect();
    let count = shown.len();
    let at = at.min(count.saturating_sub(1) / PAGE);
    let heading = look::wrap_row(w, list);
    look::label(
        w,
        heading,
        HEADING,
        look::INK,
        &format!(
            "{} ({count})",
            if t == Tab::Users {
                look::tr(look::Tr::Users)
            } else {
                look::tr(look::Tr::Roles)
            }
        ),
    );
    button(
        w,
        heading,
        if t == Tab::Users {
            "New user"
        } else {
            "New Role"
        },
        move |w| w.set(selected, None),
    );
    for row in shown.iter().skip(at * PAGE).take(PAGE) {
        let id = id_of(row);
        let name = string(row, "name");
        let name = if name.is_empty() {
            string(row, "head")
        } else {
            name
        };
        let title = if t == Tab::Users {
            let roles = names(row, "roles");
            format!(
                "{name} · {} · {}{}",
                string(row, "username"),
                if roles.is_empty() {
                    "No Roles".to_owned()
                } else {
                    roles.join(", ")
                },
                if row["active"] == false {
                    " · soft-deleted"
                } else {
                    ""
                }
            )
        } else {
            name.to_owned()
        };
        button(w, list, &title, move |w| w.set(selected, Some(id.clone())));
    }
    if count == 0 {
        line(w, list, "No entries to show.");
    }
    if count > PAGE {
        let controls = look::wrap_row(w, list);
        if at > 0 {
            button(w, controls, look::tr(look::Tr::Previous), move |w| {
                w.set(page, at - 1)
            });
        }
        look::label(
            w,
            controls,
            LINE,
            look::INK,
            &format!("Page {} of {}", at + 1, count.div_ceil(PAGE)),
        );
        if (at + 1) * PAGE < count {
            button(w, controls, look::tr(look::Tr::Next), move |w| {
                w.set(page, at + 1)
            });
        }
    }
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
    let grant = all
        .iter()
        .find(|r| r["kind"] == "organ_role" && r["organ"] == uid);
    let revision = grant.and_then(|r| r["revision"].as_i64()).unwrap_or(0);
    let current = grant.and_then(|r| r["role_id"].as_i64());
    let index = roles
        .iter()
        .position(|(id, _)| Some(*id) == current)
        .map_or(0, |i| i + 1);
    let mut names = vec![Arc::<str>::from("No default Role")];
    names.extend(roles.iter().map(|(_, name)| name.clone()));
    let selected = w.signal(index);
    look::label(w, parent, look::SECTION, look::INK, "Default Role");
    look::paragraph(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        "Applies to current and future Actors of this Organ. Direct Roles remain in place.",
    );
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name: "Organ Role",
            placeholder: "No default Role",
        },
        move |_| names.clone(),
        move |w| Some(w.get(selected)),
        move |w, i| w.set(selected, i),
    );
    let (panel, organ) = (p.clone(), uid.to_owned());
    button(w, parent, "Save default Role", move |w| {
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
            if let Some(bytes) = value["photo"]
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
                    user(&panel, w, controls, Some(row), all);
                }
            })
        });
    }
}

pub(super) fn user(p: &Rc<Panel>, w: &mut W, parent: Node, entry: Option<&Value>, all: &[Value]) {
    let create = entry.is_none();
    let empty = json!({});
    let row = entry.unwrap_or(&empty);
    look::label(
        w,
        parent,
        HEADING,
        look::INK,
        if create {
            "New user"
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
        Some((username, name, password, description, picture, clear))
    } else {
        None
    };
    line(w, parent, "Assigned Roles — select to add or remove");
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
                roles.push(role.clone());
            }
            w.set(assigned, roles);
        },
    );
    let controls = look::wrap_row(w, parent);
    let uid = id_of(row);
    let revision = row["profile_revision"].as_i64().unwrap_or_default();
    if let Some((username, name, password, description, picture, clear)) = credentials {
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
                let (username, name, pw) = (value(w, username), value(w, name), value(w, password));
                w.set_field_text(password, "");
                let mut v = if create {
                    let roles = w.peek(assigned).unwrap_or_default();
                    if roles.len() != 1 {
                        return w.set(panel.status, "Choose one initial Role".into());
                    }
                    json!({"action":"create-user","username":username,"name":name,"password":pw,"role":roles[0]})
                } else {
                    json!({"action":"update-user","user":user,"username":username,"name":name,"password":pw})
                };
                v["profile"] = json!({"description":value(w,description),"revision":revision,"picture":w.peek(picture).flatten(),"clear":w.peek(clear)});
                send(&panel, w, v);
            },
        );
    }
    let record = caption_field(
        w,
        parent,
        "Record UID for effective authority preview",
        "",
        128,
    );
    if create {
        return;
    }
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
        line(
            w,
            parent,
            "This Actor has no local credentials. Manage Roles and standing here.",
        );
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

fn role(p: &Rc<Panel>, w: &mut W, parent: Node, entry: Option<&Value>, all: &[Value]) {
    let Some(row) = entry else {
        look::label(w, parent, HEADING, look::INK, "New Role");
        let name = caption_field(w, parent, "Role name", "", 100);
        let panel = p.clone();
        button(w, parent, "Create Role", move |w| {
            let name = value(w, name);
            send(&panel, w, json!({"action":"create-role","name":name}));
        });
        line(
            w,
            parent,
            "Create the Role, then select it to set its permissions.",
        );
        return;
    };
    look::label(w, parent, HEADING, look::INK, "Edit Role");
    let role = string(row, "name").to_owned();
    let id = row["id"]
        .as_str()
        .and_then(|v| v.parse::<i64>().ok())
        .or_else(|| row["id"].as_i64())
        .unwrap_or(0);
    let rev = row["revision"].as_i64().unwrap_or(0);
    let name = caption_field(w, parent, "Role name", &role, 100);
    let controls = look::wrap_row(w, parent);
    let panel = p.clone();
    button(w, controls, "Rename Role", move |w| {
        let name = value(w, name);
        send(
            &panel,
            w,
            json!({"action":"rename-role","role":id,"name":name,"expected_revision":rev}),
        );
    });
    let asking = w.signal(false);
    button(w, controls, "Delete Role…", move |w| w.set(asking, true));
    let question = look::stack(w, parent);
    let panel = p.clone();
    w.effect(move |w| {
        if !w.get(asking) {
            return;
        }
        let panel = panel.clone();
        w.untrack(|w| {
            line(
                w,
                question,
                "Delete this Role? Reassign everyone using it first.",
            );
            let row = look::wrap_row(w, question);
            button(w, row, look::tr(look::Tr::DeleteRole), move |w| {
                send(
                    &panel,
                    w,
                    json!({"action":"delete-role","role":id,"expected_revision":rev}),
                )
            });
            button(w, row, look::tr(look::Tr::Cancel), move |w| {
                w.set(asking, false)
            });
        });
    });
    line(
        w,
        parent,
        "Permissions · changes save immediately for everyone with this Role",
    );
    look::paragraph(
        w,
        parent,
        look::STATUS,
        look::INK,
        "Managing Record visibility and Concepts requires permission:assign. Workspace editing grants no Record authority. Manual and resumed Rules execute as the person invoking them.",
    );
    let controls = look::wrap_row(w, parent);
    let keys: Vec<&str> = all
        .iter()
        .filter(|r| r["kind"] == "permission_catalog")
        .flat_map(|e| rows(e, "keys").iter().filter_map(Value::as_str))
        .collect();
    for permission in &keys {
        let granted = rows(row, "permissions").iter().any(|v| v == permission);
        let (panel, permission, r) = (p.clone(), (*permission).to_owned(), role.clone());
        button(
            w,
            controls,
            &format!("{} {permission}", if granted { "On" } else { "Off" }),
            move |w| {
                send(
                    &panel,
                    w,
                    json!({"action":if granted{"revoke-permission"}else{"grant-permission"},"role":r,"permission":permission}),
                )
            },
        );
    }
    if keys.is_empty() {
        line(w, parent, "Permission catalog unavailable.");
    }
    look::label(w, parent, HEADING, look::INK, "Record policy");
    line(
        w,
        parent,
        "Role grants add together. Each grant names its operation, selector, properties and assertion changes.",
    );
    let existing = row
        .get("policy")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({"read":{"all":[]},"grants":[]}));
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
    w.set_field_text(policy, &pretty(&existing));
    grants(p, w, parent, policy);
    super::policy::controls(w, parent, policy, false, p.status);
    let policy_rev = row["policy_revision"].as_i64().unwrap_or(0);
    let panel = p.clone();
    button(
        w,
        parent,
        "Save Record policy",
        move |w| match serde_json::from_str::<Value>(&value(w, policy)) {
            Ok(v) => send(
                &panel,
                w,
                json!({"action":"set-role-policy","role":role,"policy":v,"expected_revision":policy_rev}),
            ),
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
            build(&p, w, root, catalog, ready, generation, false);
            k.set(Some((catalog, ready)));
        });
        let (catalog, ready) = kept.get().expect("built");
        d.w().set(catalog, Rc::new(vec![
            json!({"kind":"user","id":"u1","name":"Ana","username":"ana","roles":["Owner"],"has_credentials":true,"active":true}),
            json!({"kind":"role","id":"7","name":"Owner","revision":1,"permissions":["read"],"policy":{"read":{"all":[]},"grants":[{"operation":"update","selector":{"kind_eq":"plain"},"properties":["head"],"assertions_add":[],"assertions_remove":[]}]}}),
            json!({"kind":"permission_catalog","keys":["read","assign"]}),
        ]));
        d.w().set(ready, true);
        d.pump();
        assert!(
            d.find(
                Role::TextInput,
                "Record UID for effective authority preview"
            )
            .is_some(),
            "in the new user's form too"
        );
        d.click(Role::Button, "Ana · ana · Owner")
            .expect("the user");
        d.pump();
        assert!(d.find(Role::Label, "Active").is_some());
        d.click(Role::Button, "Soft-delete user…")
            .expect("the standing");
        d.pump();
        assert!(d.find(Role::TextInput, "Optional note").is_some());
        d.click(Role::Button, "Roles").expect("the tab");
        d.pump();
        d.click(Role::Button, "Owner").expect("the Role");
        d.pump();
        assert!(
            d.find(Role::Button, "On read").is_some()
                && d.find(Role::Button, "Off assign").is_some(),
            "the old permission buttons"
        );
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
            build(&p, w, root, catalog, ready, generation, false);
            k.set(Some((catalog, ready)));
        });
        let (catalog, ready) = kept.get().expect("built");
        d.w().set(catalog, Rc::new(vec![json!({"kind":"role","id":"7","name":"Owner","revision":1,"permissions":[],"policy":{"read":{"kind_eq":"plain"},"grants":[]}})]));
        d.w().set(ready, true);
        d.pump();
        d.click(Role::Button, "Roles").expect("the tab");
        d.pump();
        d.click(Role::Button, "Owner").expect("the Role");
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
