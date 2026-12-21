//! Advanced (Fiote.md "Advanced"): stop everything, the agent programs found here and their
//! updates, provider diagnostics, Fiote appearance, licenses and credits.
use super::parts::{
    Row, action, array, ask, buttons, closed, closed_row, confirm_main, head, in_list, last_buttons,
    list, list_end, main_buttons, note, row, scroll, section, status, text, title, words,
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
    let top = head(w, body);
    title(w, top, "Advanced");
    status(w, top, "Advanced status", p.settings.note);
    // Stop everything first: the button says it, the line above says what it does.
    let s = look::column(w, body, 8.);
    note(
        w,
        s,
        "Stops every Fiote's replies, waiting runs and outside access. Paired MCP clients disconnect until you enable them again. Accounts stay signed in.",
    );
    let row_of = main_buttons(w, s);
    let panel = p.clone();
    confirm_main(w, row_of, "Stop everything", move |w| {
        panel.interrupt_workspace(w, None);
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
    // One under another with no gap: each row is 30 high, so they are on a 30 px pitch.
    let s = look::column(w, s, 0.);
    for (name, author, notice) in credits::ENTRIES {
        closed_row(w, s, name, move |w, body| {
            note(w, body, author);
            note(w, body, notice);
        });
    }
}

/// Looks for agent programs on this computer; `registry` also asks the registry for updates.
fn discover(p: &Rc<Panel>, w: &mut World, registry: bool) {
    let record = target(p, w);
    let programs = p.settings.programs;
    if record.is_empty() {
        w.set(programs, Arc::new(json!({"error":"Add a Fiote first."})));
        return;
    }
    // Discovery can finish while someone is filling out a different form.
    // Keep both progress and errors in the list that started it.
    w.set(programs, Arc::new(json!({"looking":true})));
    ask(
        p,
        w,
        "Connections",
        json!({"record":record,"request":{"operation":"discover","refresh_registry":registry}}),
        move |w, reply| match reply {
            Ok(s) => {
                // What discovery says about itself is for developers: the list says enough.
                let found = s.visible["connections"]["discovery"].clone();
                w.set(programs, Arc::new(found));
            }
            Err(e) => {
                w.set(programs, Arc::new(json!({"error":e.to_string()})));
            }
        },
    );
}

/// An agent program's state and its one line, in plain words.
/// Its state, and what the line under its name adds when no button is the next step (the
/// state is never said twice).
fn availability(state: &str) -> (&'static str, &'static str) {
    match state {
        "installed" => ("Installed", ""),
        "bridge-missing" => ("Needs its connector", "Fiote has no way to install it yet."),
        "runtime-missing" => ("Needs another program", "That program is not on this computer."),
        "runtime-unsupported" => ("Not supported", "Fiote cannot start Node.js programs."),
        _ => ("Not installed", ""),
    }
}

/// The agent programs found on this computer, looked for when first shown; Update it also asks
/// the registry for new versions. Only the ones here are listed; the rest wait behind one
/// closed line.
pub(super) fn programs(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    if w.peek(p.settings.programs).is_some_and(|v| v.is_null()) {
        discover(p, w, false);
    }
    let s = section(w, body, "Agent programs");
    let row_of = buttons(w, s);
    let panel = p.clone();
    action(w, row_of, "Look again", move |w| discover(&panel, w, false));
    let panel = p.clone();
    action(w, row_of, "Update it", move |w| discover(&panel, w, true));
    let rows = list(w, s);
    let shown = p.settings.programs;
    let panel = p.clone();
    w.effect(move |w| {
        let found = w.get(shown);
        w.untrack(|w| {
            if found.is_null() || found["looking"] == true {
                let said = in_list(w, rows);
                note(w, said, "Looking for agent programs…");
                return;
            }
            if let Some(error) = found["error"].as_str() {
                let said = in_list(w, rows);
                note(w, said, error);
                return;
            }
            let candidates = array(&found["candidates"]);
            let (here, absent): (Vec<&Value>, Vec<&Value>) = candidates
                .iter()
                .partition(|c| text(c, "availability") != "unavailable");
            if here.is_empty() {
                let said = in_list(w, rows);
                note(w, said, "No agent program was found on this computer.");
            }
            for c in here {
                program(&panel, w, rows, c);
            }
            if absent.is_empty() {
                return;
            }
            let absent: Vec<Value> = absent.into_iter().cloned().collect();
            let panel = panel.clone();
            // Its own entry of the list, a group's space under the last program.
            let more = list_end(w, rows);
            closed_row(
                w,
                more,
                &format!("{} more not installed", absent.len()),
                move |w, body| {
                    let rows = list(w, body);
                    for c in &absent {
                        program(&panel, w, rows, c);
                    }
                },
            );
        });
    });
}

/// One agent program: its name, one plain line, its state, and Use it or its install steps.
fn program(p: &Rc<Panel>, w: &mut World, rows: NodeIdx, c: &Value) {
    let (state, line) = availability(text(c, "availability"));
    let steps = c["installation"]
        .as_str()
        .filter(|s| !s.starts_with("npm ") && !s.starts_with("npx "));
    let usable = c["config"].is_object() && c["availability"] != "runtime-unsupported";
    // With a button the button is the next step; without one, the line says why not.
    let detail = if usable || steps.is_some() {
        match text(c, "registry_version") {
            "" => String::new(),
            v => format!("Version {v}"),
        }
    } else {
        line.to_owned()
    };
    let (_, slot) = row(
        w,
        rows,
        &Row {
            title: text(c, "name").into(),
            detail,
            state: state.into(),
            ..Default::default()
        },
        None,
    );
    if usable {
        let (p, chosen) = (p.clone(), c.clone());
        action(w, slot, "Use it", move |w| {
            let record = target(&p, w);
            profile(
                &p,
                w,
                &record,
                json!({"id":chosen["id"],"name":chosen["name"],
                    "connection":{"route":"harness","config":chosen["config"]}}),
            );
        });
    } else if let Some(steps) = steps {
        let steps = steps.to_owned();
        action(w, slot, "Copy install steps", move |w| w.copy_text(&steps));
    }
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
        let row_of = last_buttons(w, s);
        action(w, row_of, "Open Fiote appearance", move |w| (open.0)(w));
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
