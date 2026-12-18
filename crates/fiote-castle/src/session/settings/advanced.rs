//! Advanced (Fiote.md "Advanced"): stop everything, the agent programs found here and their
//! updates, provider diagnostics, Fiote appearance, licenses and credits.
use super::parts::{
    Row, action, array, ask, closed, confirm, note, primary, row, scroll, section, status, text,
    title, words,
};
use super::{Panel, profile, refresh, target};
use crate::credits;
use lince_component_hosts::{FioteAppearance, OpenFioteAppearance};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use serde_json::{Value, json};
use std::{rc::Rc, sync::Arc};

pub(super) fn show(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    let body = scroll(w, page);
    title(w, body, "Advanced");
    status(w, body, "Advanced status", p.settings.note);
    let s = section(w, body, "Stop everything");
    note(
        w,
        s,
        "Stops every Fiote's replies, waiting runs and outside access. Accounts stay signed in.",
    );
    let panel = p.clone();
    confirm(w, s, "Stop everything", move |w| {
        let note = panel.settings.note;
        ask(
            &panel,
            w,
            "StopAll",
            Value::Null,
            move |w, reply| match reply {
                Ok(_) => w.set(
                    note,
                    "Stopped every reply, waiting run and outside access.".into(),
                ),
                Err(e) => w.set(note, e),
            },
        );
    });
    programs(p, w, body);
    diagnostics(p, w, body);
    appearance(w, body);
    let s = section(w, body, "Licenses and credits");
    for (name, author, notice) in credits::ENTRIES {
        closed(w, s, name, move |w, body| {
            note(w, body, author);
            note(w, body, notice);
        });
    }
}

/// Looks for agent programs on this computer; `registry` also asks the registry for updates.
fn discover(p: &Rc<Panel>, w: &mut World, registry: bool) {
    let record = target(p, w);
    let (note, programs) = (p.settings.note, p.settings.programs);
    if record.is_empty() {
        w.set(programs, Arc::new(json!({"error":"Add a Fiote first."})));
        return;
    }
    w.set(note, "Looking for agent programs…".into());
    ask(
        p,
        w,
        "Connections",
        json!({"record":record,"request":{"operation":"discover","refresh_registry":registry}}),
        move |w, reply| match reply {
            Ok(s) => {
                let found = s.visible["connections"]["discovery"].clone();
                w.set(note, text(&found, "detail").into());
                w.set(programs, Arc::new(found));
            }
            Err(e) => {
                w.set(programs, Arc::new(json!({"error":e.to_string()})));
                w.set(note, e);
            }
        },
    );
}

fn availability(state: &str) -> &'static str {
    match state {
        "installed" => "Installed",
        "bridge-missing" => "Needs its bridge",
        "runtime-missing" => "Needs its runtime",
        "runtime-unsupported" => "Runtime too old",
        _ => "Not available",
    }
}

/// The agent programs found on this computer, looked for when first shown; Update it also asks
/// the registry for new versions.
pub(super) fn programs(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    if w.peek(p.settings.programs).is_some_and(|v| v.is_null()) {
        discover(p, w, false);
    }
    let s = section(w, body, "Agent programs");
    let row_of = look::row(w, s, 8.);
    let panel = p.clone();
    action(w, row_of, "Look again", move |w| discover(&panel, w, false));
    let panel = p.clone();
    primary(w, row_of, "Update it", move |w| discover(&panel, w, true));
    let list = look::column(w, s, 2.);
    let shown = p.settings.programs;
    let panel = p.clone();
    w.effect(move |w| {
        let found = w.get(shown);
        w.untrack(|w| {
            if found.is_null() {
                note(w, list, "Looking for agent programs…");
                return;
            }
            if let Some(error) = found["error"].as_str() {
                note(w, list, error);
                return;
            }
            let candidates = array(&found["candidates"]);
            if candidates.is_empty() {
                note(w, list, "No agent program was found on this computer.");
            }
            for c in candidates {
                let r = row(
                    w,
                    list,
                    &Row {
                        title: text(c, "name").into(),
                        detail: text(c, "detail").into(),
                        state: availability(text(c, "availability")).into(),
                        ..Default::default()
                    },
                    None,
                );
                if c["config"].is_object() && c["availability"] != "runtime-unsupported" {
                    let (p, chosen) = (panel.clone(), c.clone());
                    action(w, r, "Use it", move |w| {
                        let record = target(&p, w);
                        profile(
                            &p,
                            w,
                            &record,
                            json!({"id":chosen["id"],"name":chosen["name"],
                                "connection":{"route":"harness","config":chosen["config"]}}),
                        );
                    });
                } else if let Some(steps) = c["installation"]
                    .as_str()
                    .filter(|s| !s.starts_with("npm ") && !s.starts_with("npx "))
                {
                    let steps = steps.to_owned();
                    action(w, r, "Copy install steps", move |w| w.copy_text(&steps));
                }
            }
        });
    });
}

fn diagnostics(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    refresh(p, w);
    let s = section(w, body, "Provider diagnostics");
    let list = look::column(w, s, 4.);
    let accounts = p.settings.accounts;
    w.effect(move |w| {
        let all = w.get(accounts);
        w.untrack(|w| {
            let lines: Vec<&str> = array(&all["provider_diagnostics"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if lines.is_empty() {
                note(w, list, "Every provider loaded.");
            }
            for l in lines {
                words(w, list, l);
            }
        });
    });
}

/// Fiote appearance: Configuration's page when it can open there, else that page here.
fn appearance(w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Fiote appearance");
    if let Some(open) = w.ext::<OpenFioteAppearance>() {
        action(w, s, "Open Fiote appearance", move |w| (open.0)(w));
        return;
    }
    if let Some(page) = w.ext::<FioteAppearance>() {
        closed(w, s, "Fiote appearance settings", move |w, body| {
            (page.0)(w, body)
        });
        return;
    }
    note(w, s, "Fiote appearance is set in Configuration.");
}
