//! Fiotes (Fiote.md "Fiotes"): every Fiote with its face, its name and its state, children under
//! their parent; Add asks only for a name. Opening one shows its page ([`super::fiote`]).
use super::parts::{
    Row, array, ask, empty, field, list_keys, note, primary, row, scroll, status, text, title,
    watch,
};
use super::{Panel, fiote, open_fiote};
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

/// A Fiote's state in the shared words: Ready, Working, Off, Needs a provider.
pub(super) fn state(f: &Value) -> &'static str {
    let d = &f["dashboard"];
    if d.is_null() {
        ""
    } else if d["working"] == true {
        "Working"
    } else if d["ready"] == true {
        "Ready"
    } else if d["enabled"] == false || (d["enabled"].is_null() && !d["model"].is_null()) {
        "Off"
    } else {
        "Needs a provider"
    }
}

/// The Fiotes in tree order, each with its depth: children follow their parent.
pub(super) fn tree(all: &[Value]) -> Vec<(Value, usize)> {
    let known: Vec<&str> = all.iter().map(|f| text(f, "record")).collect();
    let mut children: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    let mut roots = Vec::new();
    for f in all {
        let parent = text(f, "parent");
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
    let head = look::row(w, body, 8.);
    let name = title(w, head, "Fiotes");
    w.set_layout(name, LayoutStyle::default().w(Sizing::Fill(1.)));
    let adding = w.signal(false);
    primary(w, head, "Add", move |w| w.set(adding, true));
    status(w, body, "Fiotes status", p.settings.note);
    let form = look::column(w, body, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        if !w.get(adding) {
            return;
        }
        w.untrack(|w| {
            let name = field(w, form, "Name", "", 80);
            w.set_focus(Some(name));
            let row = look::row(w, form, 8.);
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
            primary(w, row, "Create", move |w| create(w));
            look::text_button(w, row, "Cancel", move |w| w.set(adding, false));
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
    let typed = w.signal(String::new());
    w.effect(move |w| {
        if !w.read(many) {
            w.untrack(|w| w.set(typed, String::new()));
            return;
        }
        w.untrack(|w| {
            let search = field(w, searching, "Search Fiotes", "", 256);
            w.effect(move |w| {
                let query = w
                    .field_value(search)
                    .map(|(t, _)| t.trim().to_lowercase())
                    .unwrap_or_default();
                w.untrack(|w| w.set(typed, query));
            });
        });
    });
    let list = look::column(w, body, 2.);
    let panel = p.clone();
    w.effect(move |w| {
        let all = w.get(shown);
        let query = w.get(typed);
        w.untrack(|w| {
            let fiotes = all
                .as_ref()
                .map(|s| array(&s.visible["fiotes"]).to_vec())
                .unwrap_or_default();
            if all.is_none() {
                note(w, list, "Looking for Fiotes…");
                return;
            }
            if fiotes.is_empty() {
                let slot = empty(w, list, "There is no Fiote yet.");
                primary(w, slot, "Add a Fiote", move |w| w.set(adding, true));
                return;
            }
            let current = panel.record.borrow().clone();
            let mut rows = Vec::new();
            for (f, depth) in tree(&fiotes) {
                let name = text(&f, "title").to_owned();
                if !query.is_empty() && !name.to_lowercase().contains(&query) {
                    continue;
                }
                let record = text(&f, "record").to_owned();
                let p = panel.clone();
                let open = record.clone();
                let n = row(
                    w,
                    list,
                    &Row {
                        title: if name.is_empty() {
                            record.clone()
                        } else {
                            name
                        },
                        detail: text(&f["dashboard"], "model").to_owned(),
                        state: state(&f).into(),
                        face: Some((record.clone(), true)),
                        indent: depth as f32 * 20.,
                        selected: record == current,
                    },
                    Some(Rc::new(move |w: &mut World| open_fiote(&p, w, &open))),
                );
                rows.push((record, n));
            }
            list_keys(&panel, w, rows);
        });
    });
}
