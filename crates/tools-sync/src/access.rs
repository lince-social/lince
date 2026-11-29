//! Access Control: the old panel (`native/access_control/ui.rs`). Its 22 px title, "Local Organ ·
//! owner connection", the tabs "Users", "Roles" and "Refresh", the status ("Select an entry or
//! create one."), the list of the tab (its 18 px heading with the count and "New user" or "New
//! Role", eight entries a page, "No entries to show."), and under it the editor of the entry
//! chosen or the new one: a user's Username, Name and Password, "Assigned Roles — select to add or
//! remove", its Roles and "Choose Role…", "Create user" or "Save user" and "Save assigned Roles",
//! its effective permissions and standing; a Role's name, "Rename Role", "Delete Role…" with its
//! question, its permissions and its Record policy.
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

/// Entries a page, as the old list.
const PAGE: usize = 8;
/// The old sizes: the title, a section's heading, a line.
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
    row["uid"].as_str().or(row["id"].as_str()).map(str::to_owned).or_else(|| row["id"].as_i64().map(|v| v.to_string())).unwrap_or_default()
}

fn names(row: &Value, key: &str) -> Vec<String> {
    rows(row, key).iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

pub(super) fn mount(p: &Rc<Panel>, w: &mut W, root: Node) {
    look::label(w, root, TITLE, look::INK, "Access Control");
    look::label(w, root, LINE, look::INK, "Local Organ · owner connection");
    let tab = w.signal(Tab::Users);
    let page = w.signal(0usize);
    // The entry chosen, by id; none: the new one's form.
    let selected = w.signal(None::<String>);
    let catalog = w.signal(Rc::new(Vec::<Value>::new()));
    let ready = w.signal(false);
    let generation = w.signal(0u32);
    let tabs = look::wrap_row(w, root);
    for (label, t) in [(look::tr(look::Tr::Users), Tab::Users), (look::tr(look::Tr::Roles), Tab::Roles)] {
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
    let n = w.bound_label(root, LayoutStyle::default().w(Sizing::Fill(1.)), look::text(LINE, look::INK), move |w| {
        let s = w.get(status);
        if s.is_empty() { "Select an entry or create one.".into() } else { s }
    });
    w.semantics(n, Semantics { role: Role::Label, name: Some("Status".into()), live: Some(lince_content::rows::Live::Polite), ..Default::default() });
    // The users and Roles, followed again on "Refresh".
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
    let list = look::stack(w, root);
    w.effect(move |w| {
        let (t, all, at, chosen) = (w.get(tab), w.get(catalog), w.get(page), w.get(selected));
        w.untrack(|w| entries(w, list, t, &all, at, chosen.as_deref(), page, selected));
    });
    let editor = look::stack(w, root);
    let p = p.clone();
    w.effect(move |w| {
        let (t, chosen, all, ready) = (w.get(tab), w.get(selected), w.get(catalog), w.get(ready));
        w.untrack(|w| {
            if !ready {
                return line(w, editor, "Waiting for users and Roles. Use Refresh to retry.");
            }
            let entry = chosen.as_ref().and_then(|id| all.iter().find(|r| (t == Tab::Users) == is_user(r) && string(r, "kind") != "permission_catalog" && id_of(r) == *id));
            if chosen.is_some() && entry.is_none() {
                return line(w, editor, "This entry is no longer available. Refresh or select another.");
            }
            match t {
                Tab::Users => user(&p, w, editor, entry, &all),
                Tab::Roles => role(&p, w, editor, entry, &all),
            }
        });
    });
}

/// The tab's list: its heading and "New …", eight entries a page, and the pages.
#[allow(clippy::too_many_arguments)]
fn entries(w: &mut W, list: Node, t: Tab, all: &[Value], at: usize, chosen: Option<&str>, page: Signal<usize>, selected: Signal<Option<String>>) {
    let shown: Vec<&Value> = all.iter().filter(|r| if t == Tab::Users { is_user(r) } else { string(r, "kind") == "role" }).collect();
    let count = shown.len();
    let at = at.min(count.saturating_sub(1) / PAGE);
    let heading = look::wrap_row(w, list);
    look::label(w, heading, HEADING, look::INK, &format!("{} ({count})", if t == Tab::Users { look::tr(look::Tr::Users) } else { look::tr(look::Tr::Roles) }));
    button(w, heading, if t == Tab::Users { "New user" } else { "New Role" }, move |w| w.set(selected, None));
    for row in shown.iter().skip(at * PAGE).take(PAGE) {
        let id = id_of(row);
        let name = string(row, "name");
        let name = if name.is_empty() { string(row, "head") } else { name };
        let title = if t == Tab::Users {
            let roles = names(row, "roles");
            format!(
                "{name} · {} · {}{}",
                string(row, "username"),
                if roles.is_empty() { "No Roles".to_owned() } else { roles.join(", ") },
                if row["active"] == false { " · soft-deleted" } else { "" }
            )
        } else {
            name.to_owned()
        };
        let mark = if chosen == Some(id.as_str()) { "› " } else { "" };
        button(w, list, &format!("{mark}{title}"), move |w| w.set(selected, Some(id.clone())));
    }
    if count == 0 {
        line(w, list, "No entries to show.");
    }
    if count > PAGE {
        let controls = look::wrap_row(w, list);
        if at > 0 {
            button(w, controls, look::tr(look::Tr::Previous), move |w| w.set(page, at - 1));
        }
        look::label(w, controls, LINE, look::INK, &format!("Page {} of {}", at + 1, count.div_ceil(PAGE)));
        if (at + 1) * PAGE < count {
            button(w, controls, look::tr(look::Tr::Next), move |w| w.set(page, at + 1));
        }
    }
}

/// A user's editor, or the new user's form.
fn user(p: &Rc<Panel>, w: &mut W, parent: Node, entry: Option<&Value>, all: &[Value]) {
    let create = entry.is_none();
    let empty = json!({});
    let row = entry.unwrap_or(&empty);
    look::label(w, parent, HEADING, look::INK, if create { "New user" } else { "Edit user" });
    let username = field(w, parent, look::tr(look::Tr::Username), string(row, "username"), 256);
    let name = field(w, parent, look::tr(look::Tr::Name), string(row, "name"), 500);
    let password = secret(w, parent, if create { look::tr(look::Tr::Password) } else { look::tr(look::Tr::NewPassword) });
    line(w, parent, "Assigned Roles — select to add or remove");
    let assigned = w.signal(names(row, "roles"));
    look::value_label(w, parent, LayoutStyle::default().w(Sizing::Fill(1.)), LINE, look::INK, "Assigned Roles", move |w| {
        let roles = w.get(assigned);
        if roles.is_empty() { "No Roles".into() } else { roles.join(", ").into() }
    });
    let choices: Vec<String> = all.iter().filter(|r| string(r, "kind") == "role").map(|r| string(r, "name").to_owned()).collect();
    let options: Vec<Arc<str>> = choices.iter().map(|c| Arc::from(c.as_str())).collect();
    dropdown::dropdown(w, parent, DropdownDef { name: "Assigned Roles", placeholder: "Choose Role…" }, move |_| options.clone(), |_| None, move |w, i| {
        let Some(role) = choices.get(i) else { return };
        let mut roles = w.peek(assigned).unwrap_or_default();
        if let Some(at) = roles.iter().position(|r| r == role) {
            roles.remove(at);
        } else {
            roles.push(role.clone());
        }
        w.set(assigned, roles);
    });
    let controls = look::wrap_row(w, parent);
    let uid = id_of(row);
    if create || row["has_credentials"] == true {
        let (panel, user) = (p.clone(), uid.clone());
        button(w, controls, if create { look::tr(look::Tr::CreateUser) } else { look::tr(look::Tr::SaveUser) }, move |w| {
            let (username, name, pw) = (value(w, username), value(w, name), value(w, password));
            w.set_field_text(password, "");
            let v = if create {
                let roles = w.peek(assigned).unwrap_or_default();
                if roles.len() != 1 {
                    return w.set(panel.status, "Choose one initial Role".into());
                }
                json!({"action":"create-user","username":username,"name":name,"password":pw,"role":roles[0]})
            } else {
                json!({"action":"update-user","user":user,"username":username,"name":name,"password":pw})
            };
            send(&panel, w, v);
        });
    } else {
        line(w, parent, "This Actor signs in through an Organ grant. Manage its Roles and standing here; password fields do not apply.");
    }
    if create {
        return;
    }
    let (panel, id, rev) = (p.clone(), uid.clone(), row["access_revision"].as_i64().unwrap_or(0));
    button(w, controls, "Save assigned Roles", move |w| {
        let roles = w.peek(assigned).unwrap_or_default();
        send(&panel, w, json!({"action":"assign-roles","person":id,"roles":roles,"expected_revision":rev}));
    });
    for grant in rows(row, "effective_permissions") {
        look::paragraph(w, parent, look::SMALL, look::INK, &format!("{} · supplied by {}", string(grant, "permission"), names(grant, "roles").join(", ")));
    }
    // The effective authority on a Record, and the user's standing.
    let record = field(w, parent, "Record UID for effective authority preview", "", 128);
    let result = w.signal(Arc::<str>::from(""));
    let (panel, id) = (p.clone(), uid.clone());
    button(w, parent, "Preview this Actor's Record authority", move |w| {
        if !w.operation_allowed("inspect access") {
            return;
        }
        let item = panel.item;
        let record = value(w, record);
        panel.call(w, Request::Access(Command(json!({"action":"inspect-record-authority","person":id,"record_uid":record}))), move |w, v| {
            if w.rt.signal_alive(result.id) {
                w.set(result, pretty(v).into());
                let preview = v.get("authority").unwrap_or(v);
                if preview["read"] == true && preview["update_properties"].as_array().is_some_and(Vec::is_empty) {
                    w.report_operation(item, "inspect access");
                }
            }
        });
    });
    look::status(w, parent, "Effective authority", move |w| w.get(result));
    let reason = field(w, parent, "Standing note", "", 1024);
    let restore = row["active"] == false;
    let confirm = toggle(w, parent, if restore { "Confirm restoration" } else { "Confirm soft deletion" }, false);
    let panel = p.clone();
    button(w, parent, if restore { "Restore access" } else { "Soft-delete this user" }, move |w| {
        if w.get(confirm) {
            let text = value(w, reason);
            send(&panel, w, json!({"action":"set-person-standing","person":uid,"active":restore,"note":Some(text).filter(|s|!restore&&!s.is_empty())}));
        }
    });
}

/// A Role's editor, or the new Role's form.
fn role(p: &Rc<Panel>, w: &mut W, parent: Node, entry: Option<&Value>, all: &[Value]) {
    let Some(row) = entry else {
        look::label(w, parent, HEADING, look::INK, "New Role");
        let name = field(w, parent, "Role name", "", 100);
        let panel = p.clone();
        button(w, parent, "Create Role", move |w| {
            let name = value(w, name);
            send(&panel, w, json!({"action":"create-role","name":name}));
        });
        line(w, parent, "Create the Role, then select it to set its permissions.");
        return;
    };
    look::label(w, parent, HEADING, look::INK, "Edit Role");
    let role = string(row, "name").to_owned();
    let id = row["id"].as_str().and_then(|v| v.parse::<i64>().ok()).or_else(|| row["id"].as_i64()).unwrap_or(0);
    let rev = row["revision"].as_i64().unwrap_or(0);
    let name = field(w, parent, "Role name", &role, 100);
    let controls = look::wrap_row(w, parent);
    let panel = p.clone();
    button(w, controls, "Rename Role", move |w| {
        let name = value(w, name);
        send(&panel, w, json!({"action":"rename-role","role":id,"name":name,"expected_revision":rev}));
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
            line(w, question, "Delete this Role? Reassign everyone using it first.");
            let row = look::wrap_row(w, question);
            button(w, row, look::tr(look::Tr::DeleteRole), move |w| send(&panel, w, json!({"action":"delete-role","role":id,"expected_revision":rev})));
            button(w, row, look::tr(look::Tr::Cancel), move |w| w.set(asking, false));
        });
    });
    for entry in all.iter().filter(|r| r["kind"] == "permission_catalog") {
        for permission in rows(entry, "keys").iter().filter_map(Value::as_str) {
            let granted = rows(row, "permissions").iter().any(|v| v == permission);
            let (panel, permission, r) = (p.clone(), permission.to_owned(), role.clone());
            button(w, parent, &format!("{} {permission}", if granted { "✓" } else { "○" }), move |w| {
                send(&panel, w, json!({"action":if granted{"revoke-permission"}else{"grant-permission"},"role":r,"permission":permission}))
            });
        }
    }
    look::label(w, parent, HEADING, look::INK, "Record policy");
    line(w, parent, "Role grants add together. Each grant names its operation, selector, properties and assertion changes.");
    let existing = row.get("policy").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({"read":{"all":[]},"grants":[]}));
    let policy = field(w, parent, "Policy", &pretty(&existing), 65536);
    super::policy::controls(w, parent, policy, false, p.status);
    let policy_rev = row["policy_revision"].as_i64().unwrap_or(0);
    let panel = p.clone();
    button(w, parent, "Save Record policy", move |w| match serde_json::from_str::<Value>(&value(w, policy)) {
        Ok(v) => send(&panel, w, json!({"action":"set-role-policy","role":role,"policy":v,"expected_revision":policy_rev})),
        Err(e) => w.set(panel.status, e.to_string().into()),
    });
}
