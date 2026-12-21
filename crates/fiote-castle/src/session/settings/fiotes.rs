//! Fiotes (Fiote.md "Fiotes"): every Fiote with its face, its name and its state, children under
//! their parent; Add asks only for a name. Opening one shows its page ([`super::fiote`]).
use super::parts::{
    Row, action, action_named, array, ask, buttons, empty, field, head, hinted, in_list, list,
    list_keys, note, only_when, primary, row_contents, row_target, scroll, status, text,
    title_line, watch,
};
use super::{Panel, connect_for, fiote, open_fiote};
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{collections::BTreeMap, rc::Rc};

/// More Fiotes than this get a search field.
const SEARCH_FROM: usize = 10;

pub(super) fn show(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    dashboard(p, w);
    // The accounts, so a Fiote without a model says Choose a model, not Needs a provider.
    super::refresh(p, w);
    let host = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    );
    let panel = p.clone();
    w.effect(move |w| {
        let open = w.get(panel.settings.open);
        w.untrack(|w| match open {
            Some(record) => fiote::show(&panel, w, host, &record),
            None => roster(&panel, w, host),
        });
    });
}

/// Keeps every Fiote's dashboard while the calling page is open: of the Fiote in use, or of the first
/// one the Cell names.
pub(super) fn dashboard(p: &Rc<Panel>, w: &mut World) {
    let first = p.record.borrow().clone();
    let root = w.signal(first);
    let (list, note) = (p.settings.list, p.settings.note);
    let panel = p.clone();
    w.effect(move |w| {
        let record = w.get(root);
        w.untrack(|w| {
            let asked = record.clone();
            watch(&panel, w, &record, false, move |w, reply| match reply {
                Ok(s) => {
                    let named = text(&s.visible, "record").to_owned();
                    w.set(list, Some(s));
                    if asked.is_empty() && !named.is_empty() {
                        w.set(root, named);
                    }
                }
                Err(e) => w.set(note, e),
            });
        });
    });
}

/// A Fiote's state in the shared words: Ready, Working, Off, Choose a model (an account is
/// connected and it has no model), Needs a provider. `accounts`: an account is connected.
pub(super) fn state(f: &Value, accounts: bool) -> &'static str {
    let d = &f["dashboard"];
    if d.is_null() {
        ""
    } else if d["working"] == true {
        "Working"
    } else if d["ready"] == true {
        "Ready"
    } else if d["model"].is_null() {
        // Without a model the next step is choosing one, or connecting where to get it; an Off
        // Fiote says so too, so turning it on is no second, unannounced step.
        missing(d["enabled"] == true, accounts)
    } else if d["enabled"] != true {
        "Off"
    } else {
        "Needs a provider"
    }
}

/// What a Fiote with no model needs next: a model when an account is connected, else a provider;
/// "Off · " before it while it is off.
pub(super) fn missing(on: bool, accounts: bool) -> &'static str {
    match (on, accounts) {
        (true, true) => "Choose a model",
        (true, false) => "Needs a provider",
        (false, true) => "Off · Choose a model",
        (false, false) => "Off · Needs a provider",
    }
}

/// Whether an account is connected that a Fiote can take a model from (tracked).
pub(super) fn connected_any(p: &Panel, w: &mut World) -> bool {
    let mine = w.get(p.settings.accounts);
    let shared = w.get(p.accounts);
    array(&mine["accounts"])
        .iter()
        .chain(array(&shared))
        .any(|a| !matches!(text(a, "state"), "found" | "pending"))
}

/// Match against the account this Fiote uses. Two providers can give
/// different names to the same model identifier.
fn model_name<'a>(fiote: &'a Value, accounts: &'a Value) -> &'a str {
    let id = text(&fiote["dashboard"], "model");
    let record = text(fiote, "record");
    array(&accounts["accounts"])
        .iter()
        .find(|a| array(&a["used_by"]).iter().any(|r| r == record))
        .and_then(|a| array(&a["models"]).iter().find(|m| text(m, "id") == id))
        .map(|model| text(model, "name"))
        .filter(|name| !name.is_empty())
        .unwrap_or(id)
}

/// The Fiote a Fiote inherits from, as the Cell names it in its list (`parent`, only when it
/// has exactly one that is listed).
pub(super) fn parent(f: &Value) -> &str {
    text(f, "parent")
}

/// The Fiotes in tree order, each with its depth: children follow their parent.
pub(super) fn tree(all: &[Value]) -> Vec<(Value, usize)> {
    let known: Vec<&str> = all.iter().map(|f| text(f, "record")).collect();
    let mut children: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    let mut roots = Vec::new();
    for f in all {
        let parent = parent(f);
        if parent.is_empty() || !known.contains(&parent) || parent == text(f, "record") {
            roots.push(f);
        } else {
            children.entry(parent).or_default().push(f);
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<(&Value, usize)> = roots.into_iter().rev().map(|f| (f, 0)).collect();
    while let Some((f, depth)) = stack.pop() {
        if out.len() > all.len() {
            break;
        }
        out.push((f.clone(), depth));
        if depth < 8
            && let Some(kids) = children.get(text(f, "record"))
        {
            stack.extend(kids.iter().rev().map(|k| (*k, depth + 1)));
        }
    }
    out
}

fn roster(p: &Rc<Panel>, w: &mut World, host: NodeIdx) {
    let body = scroll(w, host);
    let top = head(w, body);
    let heading = title_line(w, top, "Fiotes");
    let adding = w.signal(false);
    primary(w, heading, "Add", move |w| w.set(adding, true));
    status(w, top, "Fiotes status", p.settings.note);
    let form = look::column(w, body, 8.);
    only_when(w, form, move |w| w.get(adding));
    let panel = p.clone();
    w.effect(move |w| {
        if !w.get(adding) {
            return;
        }
        w.untrack(|w| {
            let name = field(w, form, "Name", "", 80);
            w.set_focus(Some(name));
            let row = buttons(w, form);
            let p = panel.clone();
            let create = move |w: &mut World| {
                let head = look::field_text(w, name);
                if head.is_empty() {
                    w.set(p.settings.note, "Give the new Fiote a name.".into());
                    return;
                }
                let (note, panel) = (p.settings.note, p.clone());
                ask(
                    &p,
                    w,
                    "Create",
                    json!({"head":head}),
                    move |w, reply| match reply {
                        Ok(s) => {
                            w.set(adding, false);
                            w.set(note, "".into());
                            let record = text(&s.visible, "record").to_owned();
                            if !record.is_empty() {
                                open_fiote(&panel, w, &record);
                            }
                        }
                        Err(e) => w.set(note, e),
                    },
                );
            };
            let create = Rc::new(create);
            let submit = create.clone();
            look::on_submit(w, name, move |w| submit(w));
            action(w, row, "Create", move |w| create(w));
            action(w, row, "Cancel", move |w| w.set(adding, false));
        });
    });
    // Past ten Fiotes, a search field, which stays while the list changes. With fewer there is
    // no field at all, so nothing hidden takes the keyboard.
    let shown = p.settings.list;
    let many = w.memo(move |w| {
        w.get(shown)
            .is_some_and(|s| array(&s.visible["fiotes"]).len() > SEARCH_FROM)
    });
    let searching = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)),
        Visual::NONE,
    );
    only_when(w, searching, move |w| w.read(many));
    let typed = w.signal(String::new());
    w.effect(move |w| {
        if !w.read(many) {
            w.untrack(|w| w.set(typed, String::new()));
            return;
        }
        w.untrack(|w| {
            let search = hinted(w, searching, "Search Fiotes", "Search Fiotes", 256);
            let query = super::parts::typed(w, search);
            w.effect(move |w| {
                let query = w.read(query);
                w.untrack(|w| w.set(typed, query));
            });
        });
    });
    let rows = list(w, body);
    // Keep each button and its keyboard focus while the dashboards and
    // account names arrive, even if they arrive in the middle of a click.
    let catalog = p.settings.accounts;
    let panel = p.clone();
    let details = w.memo(move |w| {
        let accounts = w.get(catalog);
        let connected = connected_any(&panel, w);
        let shown = w.get(shown);
        let mut details = BTreeMap::new();
        if let Some(status) = shown {
            for f in array(&status.visible["fiotes"]) {
                details.insert(
                    text(f, "record").to_owned(),
                    (state(f, connected), model_name(f, &accounts).to_owned()),
                );
            }
        }
        Rc::new(details)
    });
    let names = w.memo(move |w| {
        let query = w.get(typed);
        w.get(shown).map(|status| {
            tree(array(&status.visible["fiotes"]))
                .into_iter()
                .filter_map(|(f, depth)| {
                    let name = text(&f, "title");
                    if !name.to_lowercase().contains(&query) {
                        return None;
                    }
                    let record = text(&f, "record");
                    let title = if name.is_empty() { record } else { name };
                    let indent = if query.is_empty() { depth } else { 0 };
                    Some((record.to_owned(), title.to_owned(), indent))
                })
                .collect::<Vec<_>>()
        })
    });
    let panel = p.clone();
    w.effect(move |w| {
        let names = w.read(names);
        w.untrack(|w| {
            let Some(fiotes) = names else {
                let words = in_list(w, rows);
                note(w, words, "Looking for Fiotes…");
                return;
            };
            if fiotes.is_empty() {
                let words = in_list(w, rows);
                let message = if w.get(typed).is_empty() {
                    "There is no Fiote yet."
                } else {
                    "No Fiote matches."
                };
                empty(w, words, message);
                return;
            }
            let mut keys = Vec::new();
            for (record, shown_name, depth) in fiotes {
                let p = panel.clone();
                let open = record.clone();
                let n = row_target(
                    w,
                    rows,
                    &shown_name,
                    false,
                    Some(Rc::new(move |w| open_fiote(&p, w, &open))),
                );
                keys.push((record.clone(), n));
                let key = record.clone();
                let detail =
                    w.memo(move |w| w.read(details).get(&key).cloned().unwrap_or_default());
                let panel = panel.clone();
                w.effect(move |w| {
                    let (now, model) = w.read(detail);
                    let slot = row_contents(
                        w,
                        n,
                        &Row {
                            title: shown_name.clone(),
                            detail: model,
                            state: now.into(),
                            face: Some((record.clone(), true)),
                            indent: depth as f32 * 20.,
                            selected: false,
                        },
                    );
                    // One repair, or direct access to the model of a configured Fiote.
                    let (p, r) = (panel.clone(), record.clone());
                    match now {
                        "Off" => {
                            action_named(
                                w,
                                slot,
                                "Turn on",
                                &format!("Turn on {shown_name}"),
                                move |w| {
                                    p.settings.turn_on.replace(Some(r.clone()));
                                    open_fiote(&p, w, &r);
                                },
                            );
                        }
                        "Needs a provider" | "Off · Needs a provider" => {
                            action_named(
                                w,
                                slot,
                                "Connect a provider",
                                &format!("Connect a provider for {shown_name}"),
                                move |w| connect_for(&p, w, &r),
                            );
                        }
                        "Ready" | "Working" | "Choose a model" | "Off · Choose a model" => {
                            let (label, name) = if matches!(now, "Ready" | "Working") {
                                ("Change model", format!("Change model for {shown_name}"))
                            } else {
                                ("Choose", format!("Choose a model for {shown_name}"))
                            };
                            action_named(w, slot, label, &name, move |w| {
                                p.settings.choose_model.replace(Some(r.clone()));
                                open_fiote(&p, w, &r);
                            });
                        }
                        _ => (),
                    }
                });
            }
            list_keys(&panel, w, keys);
        });
    });
}
