//! Knowledge sources (O66–O71, round 3): a search of local Records by head, the sources listed and
//! chosen (at most 8; the example collection at start), a search of the chosen sources with each
//! source's completeness, an item read, and "Keep a reference Record". Each is a query whose rows
//! arrive as row changes (O69 changed: no polling); keeping is an action.
//!
//! Not built (DECISIONS B-47): offline archives and portable knowledge (files through the picker),
//! temporary storage, previewing and saving content, offline reading, exporting with dependencies,
//! reviewing a source's changes, and meaning mapping.

use super::more::{ask, rows};
use super::{say, O};
use crate::kit;
use crate::outbox::Action;
use crate::queries::{BoardQuery, Inspect};
use lince_content::bus::{RecordId, Value};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// Sources a search may use at once (O69).
pub const MAX_SOURCES: usize = 8;
/// Bytes of search text (O69).
pub const MAX_TEXT: usize = 256;
/// The source chosen at start (O68).
pub const EXAMPLE: &str = "Example knowledge collection";

fn t(w: &mut World, r: RecordId, name: &str) -> Arc<str> {
    w.schema.id(name).map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
}

fn flag(w: &mut World, r: RecordId, name: &str) -> bool {
    w.schema.id(name).is_some_and(|f| w.cell(r, f) == Value::Bool(true))
}

/// The Knowledge sources tab.
pub(super) fn knowledge(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let (local, sources, search, item) = (w.own_sub(), w.own_sub(), w.own_sub(), w.own_sub());
    w.on_cleanup(move |w| {
        for s in [local, sources, search, item] {
            crate::threads::unsubscribe(w, s);
        }
    });
    let chosen: Signal<Vec<Arc<str>>> = w.signal(vec![Arc::from(EXAMPLE)]);
    let reading: Signal<Option<(Arc<str>, Arc<str>)>> = w.signal(None);
    let field = kit::input(w, body, "Search local Records and selected knowledge sources", 1024);
    // O67: local Records whose head holds the text, as it is typed (not while composing).
    w.effect(move |w| {
        let text = w.field_value(field).map(|(t, _)| t.trim().to_string()).unwrap_or_default();
        if w.untrack(|w| w.fields.get(&field).is_some_and(|f| f.field.is_composing())) {
            return;
        }
        w.untrack(|w| ask(w, local, (!text.is_empty()).then(|| BoardQuery::HeadSearch { text: text.as_str().into() }), &["head"]));
    });
    kit::label(w, body, 13.0, kit::INK, "Local Records");
    let local_list = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(local_list, Semantics { role: Role::List, name: Some("Local Records".into()), ..Default::default() });
    w.effect(move |w| {
        for r in rows(w, local).into_iter().take(30) {
            let l = format!("{} · {r}", t(w, r, "head"));
            kit::label(w, local_list, 12.0, kit::INK, &l);
        }
    });
    let acts = kit::row(w, body, 6.0);
    kit::button(w, acts, "List sources", move |w| ask(w, sources, Some(BoardQuery::KnowledgeSources), &["name", "kind", "preferred"]));
    let o2 = o.clone();
    kit::button(w, acts, "Search selected sources", move |w| {
        let text = kit::field_text(w, field);
        let picked = w.peek(chosen).unwrap_or_default();
        if picked.is_empty() || picked.len() > MAX_SOURCES || text.is_empty() || text.len() > MAX_TEXT {
            return say(w, &o2, "Searching needs 1–8 sources and text of at most 256 bytes");
        }
        ask(w, search, Some(BoardQuery::KnowledgeSearch { text: text.as_str().into(), sources: picked }), &["kind", "name", "source", "permanent", "concept_id"]);
        say(w, &o2, "Loading knowledge…");
    });
    kit::button(w, acts, "Cancel loading", move |w| ask(w, search, None, &[]));
    // O68: the sources, each chosen or not (at most 8).
    let src_list = w.node(body, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    w.semantics(src_list, Semantics { role: Role::List, name: Some("Knowledge sources".into()), ..Default::default() });
    let o2 = o.clone();
    w.effect(move |w| {
        let picked = w.get(chosen);
        for r in rows(w, sources) {
            let name = t(w, r, "name");
            let kind = if &*t(w, r, "kind") == "offline" { "offline source" } else { "online source" };
            let on = picked.contains(&name);
            let label = format!("{name} · {kind}{}", if on { " · selected" } else { "" });
            let o3 = o2.clone();
            let b = kit::button(w, src_list, &label, move |w| {
                let mut p = w.peek(chosen).unwrap_or_default();
                if let Some(i) = p.iter().position(|x| *x == name) {
                    p.remove(i);
                } else if p.len() >= MAX_SOURCES {
                    return say(w, &o3, "Searching needs 1–8 sources and text of at most 256 bytes");
                } else {
                    p.push(name.clone());
                }
                w.set(chosen, p);
            });
            w.semantics(b, Semantics { role: Role::Button, name: Some(label.as_str().into()), selected: Some(on), ..Default::default() });
        }
    });
    // O69: each source's completeness, then up to 30 results; a result reads its item.
    let results = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(results, Semantics { role: Role::List, name: Some("Knowledge results".into()), ..Default::default() });
    let o2 = o.clone();
    w.effect(move |w| {
        let rs = rows(w, search);
        let closed = w.store.subs.get(&search).and_then(|s| s.closed.clone());
        let loaded = w.store.subs.get(&search).is_some_and(|s| s.rev > 0);
        w.untrack(|w| {
            let status = match (&closed, loaded) {
                (Some(_), _) => Some(Arc::from("Knowledge source unavailable")),
                (None, true) => Some(Arc::from("Knowledge loaded")),
                _ => None,
            };
            if let Some(s) = status
                && w.peek(o2.st.status).as_deref() == Some("Loading knowledge…")
            {
                w.set(o2.st.status, s);
            }
        });
        let mut shown = 0;
        for r in rs {
            match &*t(w, r, "kind") {
                "source" => {
                    let done = if flag(w, r, "permanent") { "results complete" } else { "more results available" };
                    let l = format!("{} · {done}", t(w, r, "name"));
                    kit::label(w, results, 12.0, kit::MUTED, &l);
                }
                "result" if shown < 30 => {
                    shown += 1;
                    let (title, source, id) = (t(w, r, "name"), t(w, r, "source"), t(w, r, "concept_id"));
                    kit::button(w, results, &title, move |w| {
                        w.set(reading, Some((source.clone(), id.clone())));
                        ask(w, item, Some(BoardQuery::Inspect(Inspect::KnowledgeItem { source: source.clone(), item: id.clone() })), &["kind", "name", "source", "revision", "visibility", "body", "message", "head"]);
                    });
                }
                _ => {}
            }
        }
    });
    // O70: the item read; "Keep a reference Record" (O71).
    let view = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(view, Semantics { role: Role::Group, name: Some("Knowledge item".into()), ..Default::default() });
    let o2 = o.clone();
    w.effect(move |w| {
        let Some((source, id)) = w.get(reading) else { return };
        for r in rows(w, item) {
            match &*t(w, r, "kind") {
                "item" => {
                    let title = t(w, r, "name");
                    let source = format!("Source: {} · revision {} · {}", t(w, r, "source"), t(w, r, "revision"), t(w, r, "visibility"));
                    let content: String = t(w, r, "body").chars().take(16_000).collect();
                    let license = format!("License: {}", t(w, r, "message"));
                    kit::label(w, view, 14.0, kit::INK, &title);
                    kit::label(w, view, 12.0, kit::MUTED, &source);
                    kit::label(w, view, 12.0, kit::INK, &content);
                    kit::label(w, view, 12.0, kit::MUTED, &license);
                }
                "claim" => {
                    let claim = t(w, r, "head");
                    kit::label(w, view, 12.0, kit::INK, &claim);
                }
                _ => {}
            }
        }
        let o3 = o2.clone();
        kit::button(w, view, "Keep a reference Record", move |w| {
            o3.outbox.send(w, Action::KeepReference { source: source.clone(), item: id.clone() });
            say(w, &o3, "Saved");
        });
    });
}
