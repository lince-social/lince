//! Permissions (Fiote.md "Permissions"): what Fiotes may touch right now, each revocable at
//! once: workspace grants, outside connections to a thread's tools; and one voice action allowed
//! for Geist to take, once.
use super::Panel;
use super::parts::{
    Row, action, array, ask, closed_with, empty, head, in_list, list, row, scroll, status, text,
    title,
};
use crate::session::workspace_scope;
use lince_component_hosts::FioteGrants;
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use serde_json::json;
use std::rc::Rc;

pub(super) fn show(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    let body = scroll(w, page);
    let top = head(w, body);
    title(w, top, "Permissions");
    status(w, top, "Permissions status", p.settings.note);
    let list = list(w, body);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.redraw);
        let grants = w
            .ext::<FioteGrants>()
            .map(|g| (g.list)(w, panel.item))
            .unwrap_or_default();
        w.untrack(|w| {
            let data = panel.data.borrow().clone();
            let visible = data.as_ref().map(|d| d.visible.clone()).unwrap_or_default();
            let record = text(&visible, "record").to_owned();
            let outside = array(&visible["tool_connections"]).to_vec();
            if grants.is_empty() && outside.is_empty() {
                let words = in_list(w, list);
                empty(w, words, "No Fiote can touch anything right now.");
                return;
            }
            for g in grants {
                let (_, r) = row(
                    w,
                    list,
                    &Row {
                        title: g.who.clone(),
                        detail: [
                            g.target.as_str(),
                            workspace_scope(g.shares_view),
                            g.thread.as_str(),
                        ]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                        ..Default::default()
                    },
                    None,
                );
                let (p, key) = (panel.clone(), g.key.clone());
                action(w, r, "Revoke", move |w| {
                    if let Some(grants) = w.ext::<FioteGrants>() {
                        (grants.revoke)(w, &key);
                        w.set(p.settings.note, "Revoked.".into());
                    }
                });
            }
            let titles: Vec<(String, String)> = w
                .peek(panel.rows)
                .map(|rows| {
                    rows.iter()
                        .map(|r| (r.thread.clone(), r.title.clone()))
                        .collect()
                })
                .unwrap_or_default();
            for c in outside {
                let thread = text(&c, "thread").to_owned();
                let named = titles
                    .iter()
                    .find(|(t, _)| *t == thread)
                    .map(|(_, title)| title.as_str())
                    .filter(|title| !title.is_empty())
                    .unwrap_or("one of your threads");
                let (_, r) = row(
                    w,
                    list,
                    &Row {
                        title: "Outside app".into(),
                        detail: format!("Connected to {named}"),
                        state: "Open".into(),
                        ..Default::default()
                    },
                    None,
                );
                let (p, owner) = (panel.clone(), record.clone());
                action(w, r, "Revoke", move |w| {
                    let note = p.settings.note;
                    ask(
                        &p,
                        w,
                        "CloseTools",
                        json!({"record":owner,"thread":thread}),
                        move |w, reply| match reply {
                            Ok(_) => w.set(note, "Revoked.".into()),
                            Err(e) => w.set(note, e),
                        },
                    );
                });
            }
        });
    });
    let panel = p.clone();
    // Closed, nothing is allowed: closing it withdraws what was.
    closed_with(
        w,
        body,
        "Allow one voice action",
        "Allow one voice action",
        |_| "None allowed".into(),
        move |w, body| crate::session::voice::permission::mount(&panel, w, body),
    );
}
