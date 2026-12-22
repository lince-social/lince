//! Commands and their numeric samples (K98–K107): saved commands — a fixed shell script, or an
//! executable with literal arguments — that a rule reads (`query_command(@source)`,
//! `signal(@source)`) or runs as a consequence (`@target: run(@source)`).
//!
//! The commands and their last runs are a live list ([`COMMANDS`], K99 changed): read while the
//! panel is open. Saving and running are changes answered by their own receipts (K105–K106
//! changed); a run's outcome arrives in its row. "Refresh results" stays, for a Cell that does not
//! say when a run ended.

use super::{Kept as Castle, Panels, plain, say};
use crate::actions::LifeAction;
use crate::form::{self, Texts};
use lince_content::bus::{RecordId, SubId};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK, MUTED};
use serde_json::{Value as J, json};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The live list of saved commands: one row per command, with `slug`, `head` and `life_data`:
/// `{"uid", "revision", "shell": bool, "script" or "program", "arguments": [text], "host": text
/// or null, "unlimited": bool, "sample": text or null, "history": [{"at", "status", "text" (its
/// error, value or output), "stderr"}]}`, newest run first.
pub const COMMANDS: &str = "karma.commands";
/// Saves a command, sent on the command it edits (none: a new one): `{"revision": n or null,
/// "slug", "head", "shell": bool, "script" (the script, or the executable), "arguments" (JSON text
/// of a list of strings), "host", "unlimited": bool}` (K103).
pub const SAVE: &str = "karma.save-command";
/// Runs the command it is sent on: `{"numeric": bool}` (a numeric test for a limited command, K104).
pub const RUN: &str = "karma.run-command";

const NOTE: &str = "query_command(@source) runs a fresh numeric query. signal(@source) reads its saved successful sample. @target: run(@source) runs a saved command as a consequence.";
const MODES: [&str; 2] = ["Fixed shell script", "Executable and arguments"];
const LIMITS: [&str; 2] = ["Time limit: 30 seconds", "Time limit: none"];
/// The runs shown per command (K100).
const RUNS_SHOWN: usize = 5;
const SLUG: usize = 0;
const NAME: usize = 1;
const SCRIPT: usize = 2;
const ARGUMENTS: usize = 3;
const HOST: usize = 4;

pub(super) struct Kept {
    pub(super) open: Signal<bool>,
    sub: SubId,
    editing: Signal<bool>,
    /// The command the editor edits and the revision it started from; none: a new command.
    target: Cell<Option<(RecordId, i64)>>,
    texts: Rc<Texts>,
    /// 0: a shell script; 1: an executable with arguments.
    mode: Signal<usize>,
    /// 0: limited to 30 seconds; 1: no limit.
    limit: Signal<usize>,
}

impl Kept {
    pub(super) fn new(w: &mut World) -> Kept {
        Kept {
            open: w.signal(false),
            sub: w.own_sub(),
            editing: w.signal(false),
            target: Cell::new(None),
            texts: Texts::new(w, &["", "", "", "[]", ""]),
            mode: w.signal(0),
            limit: w.signal(0),
        }
    }

    /// Opens the editor on a new command (K101).
    fn new_command(&self, w: &mut World) {
        self.target.set(None);
        self.texts.set_all(w, &["", "", "", "[]", ""]);
        w.set(self.mode, 0);
        w.set(self.limit, 0);
        w.set(self.editing, true);
    }

    /// Fills the editor from a command (K102).
    fn edit(&self, w: &mut World, r: &form::Row) {
        let shell = form::jbool(&r.data, "shell");
        let arguments = r
            .data
            .get("arguments")
            .filter(|a| a.is_array())
            .map_or_else(|| "[]".to_string(), J::to_string);
        self.target.set(Some((r.id, r.revision)));
        self.texts.set_all(
            w,
            &[
                &r.slug,
                &r.head,
                form::jstr(&r.data, if shell { "script" } else { "program" }),
                &arguments,
                form::jstr(&r.data, "host"),
            ],
        );
        w.set(self.mode, usize::from(!shell));
        w.set(self.limit, usize::from(form::jbool(&r.data, "unlimited")));
        w.set(self.editing, true);
    }
}

/// Keep historical readings distinct from the latest numeric attempt.
pub fn command_line(r: &form::Row) -> String {
    let name = if r.slug.is_empty() {
        form::jstr(&r.data, "uid")
    } else {
        &r.slug
    };
    let latest = &r.data["latest_numeric"];
    if latest["current"] == true
        && let Some(value) = latest["value"].as_str()
    {
        return format!("@{name} · saved value {value}");
    }
    let state = match latest["status"].as_str() {
        Some("completed") | None => "stale",
        Some(status) => status,
    };
    match r.data["sample"].as_str() {
        Some(last) => format!("@{name} · reading {state} · last saved {last}"),
        None if latest.is_null() => format!("@{name} · saved value unavailable"),
        None => format!("@{name} · reading {state}"),
    }
}

/// A run's line (K100): "{at} · {status} · {error, value or output}" with " · {stderr}".
pub fn run_line(run: &J) -> String {
    let stderr = form::jstr(run, "stderr");
    format!(
        "{} · {} · {}{}",
        form::jstr(run, "at"),
        form::jstr(run, "status"),
        form::jstr(run, "text"),
        if stderr.is_empty() {
            String::new()
        } else {
            format!(" · {stderr}")
        }
    )
}

/// Sends a command's change: its refusal shows in the status, its acceptance says so (K105 changed).
fn send(w: &mut World, k: &Rc<Castle>, record: Option<RecordId>, action: LifeAction, close: bool) {
    let id = w.action(record, &action.json());
    let k = k.clone();
    w.on_receipt(id, move |w, result| {
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => {
                if close {
                    w.set(k.commands.editing, false);
                }
                say(w, &k, "Command accepted");
                w.report_operation(
                    k.item.get(),
                    if close {
                        "save a Command"
                    } else {
                        "run a Command"
                    },
                );
            }
            Err(reason) => say(w, &k, plain(&reason)),
        }
    });
}

/// The panel (K98), built while it is open.
pub(super) fn panel(w: &mut World, parent: NodeIdx, cx: &Rc<Panels>) {
    let k = cx.k.clone();
    let (sub, item) = (k.commands.sub, cx.item);
    form::open_rows(w, item, sub, COMMANDS, "");
    w.on_cleanup(move |w| form::close_rows(w, sub));
    let frame = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        super::PANEL_FRAME,
    );
    crate::form::title(w, frame, "Commands and numeric samples");
    let row = look::row(w, frame, 8.0);
    let k1 = k.clone();
    look::button(w, row, "New command", move |w| k1.commands.new_command(w));
    look::button(w, row, "Refresh results", move |w| {
        form::close_rows(w, sub);
        form::open_rows(w, item, sub, COMMANDS, "");
    });
    form::note(w, frame, NOTE);
    let k2 = k.clone();
    look::status(w, frame, "Commands status", move |w| {
        form::rows_refusal(w, k2.commands.sub).map_or_else(
            || Arc::from(""),
            |why| format!("Could not read commands: {}", plain(&why)).into(),
        )
    });
    let k3 = k.clone();
    form::part(
        w,
        frame,
        4.0,
        {
            let k = k.clone();
            move |w| w.get(k.commands.editing).then_some(())
        },
        move |w, slot, ()| editor(w, slot, &k3),
    );
    let list = look::column(w, frame, 4.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("commands".into()),
            ..Default::default()
        },
    );
    let k4 = k.clone();
    let rows = w.memo(move |w| Rc::new(form::rows(w, k4.commands.sub)));
    let k5 = k.clone();
    w.effect(move |w| {
        let all = w.read(rows);
        let k = k5.clone();
        w.untrack(|w| {
            for r in all.iter() {
                command(w, list, &k, r);
            }
        });
    });
}

/// One command with its last runs (K100).
fn command(w: &mut World, list: NodeIdx, k: &Rc<Castle>, r: &form::Row) {
    let col = look::column(w, list, 2.0);
    w.semantics(
        col,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    let row = look::row(w, col, 8.0);
    look::label(w, row, look::BODY, INK, &command_line(r));
    let (k1, r1) = (k.clone(), r.clone());
    look::button(w, row, "Edit command", move |w| k1.commands.edit(w, &r1));
    if w.ext::<super::BehaviorEditor>().is_some() && r.data["host"].is_string() {
        let selected=k.command;
        let open=k.behaviors;
        let info:Arc<str>=json!({"uid":r.data["uid"],"revision":r.revision,
            "host":r.data["host"],"name":r.head}).to_string().into();
        look::button(w,row,"Use in behavior",move|w|{
            w.set(selected,Some(info.clone()));
            w.set(open,true);
        });
    }
    let unlimited = form::jbool(&r.data, "unlimited");
    let (k2, id) = (k.clone(), r.id);
    look::button(
        w,
        row,
        if unlimited {
            "Run command"
        } else {
            "Run numeric test"
        },
        move |w| {
            send(
                w,
                &k2,
                Some(id),
                LifeAction::change(RUN, json!({ "numeric": !unlimited })),
                false,
            )
        },
    );
    for run in form::jlist(&r.data, "history").iter().take(RUNS_SHOWN) {
        look::paragraph(w, col, look::SMALL, MUTED, &run_line(run));
    }
}

/// The editor (K101): the mode, the fields, the time limit, "Save command" and "Close editor".
fn editor(w: &mut World, parent: NodeIdx, k: &Rc<Castle>) {
    let c = &k.commands;
    let col = form::section(w, parent, "Command editor");
    let modes = look::row(w, col, 6.0);
    let mode = c.mode;
    for (m, label) in MODES.into_iter().enumerate() {
        let b = look::button(w, modes, label, move |w| w.set(mode, m));
        w.effect(move |w| {
            let on = w.get(mode) == m;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(label.into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    c.texts.input(w, col, SLUG, "Slug", 256);
    c.texts.input(w, col, NAME, "Name", 256);
    let k1 = k.clone();
    form::part(
        w,
        col,
        4.0,
        move |w| Some(w.get(mode)),
        move |w, slot, mode| {
            k1.commands.texts.area(
                w,
                slot,
                SCRIPT,
                if mode == 0 {
                    "Fixed shell script"
                } else {
                    "Executable"
                },
                16_384,
                70.0,
            );
        },
    );
    c.texts.input(
        w,
        col,
        ARGUMENTS,
        "Literal arguments as JSON (executable mode)",
        16_384,
    );
    c.texts.input(
        w,
        col,
        HOST,
        "Execution Cell UID (empty selects this Cell)",
        256,
    );
    let row = look::row(w, col, 8.0);
    form::cycle(w, row, c.limit, &LIMITS, |_| {});
    let k2 = k.clone();
    look::button(w, row, "Save command", move |w| {
        let c = &k2.commands;
        let target = c.target.get();
        let form = json!({
            "revision": target.map(|t| t.1),
            "slug": &*c.texts.get(SLUG),
            "head": &*c.texts.get(NAME),
            "shell": w.peek(c.mode).unwrap_or(0) == 0,
            "script": &*c.texts.get(SCRIPT),
            "arguments": &*c.texts.get(ARGUMENTS),
            "host": &*c.texts.get(HOST),
            "unlimited": w.peek(c.limit).unwrap_or(0) == 1,
        });
        send(
            w,
            &k2,
            target.map(|t| t.0),
            LifeAction::change(SAVE, form),
            true,
        );
    });
    let k3 = k.clone();
    look::button(w, row, "Close editor", move |w| {
        w.set(k3.commands.editing, false)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_runs_read_as_the_product_writes_them() {
        let row = |slug: &str, data: J| form::Row {
            id: 7,
            name: "".into(),
            slug: slug.into(),
            head: "A fixed practice number".into(),
            revision: 2,
            data: Rc::new(data),
        };
        assert_eq!(
            command_line(&row(
                "practice-number",
                json!({"uid": "r_c", "sample": "7", "latest_numeric": {"current":true,"value":"7"}})
            )),
            "@practice-number · saved value 7"
        );
        for (status, state) in [
            ("failed", "failed"),
            ("queued", "queued"),
            ("completed", "stale"),
        ] {
            assert_eq!(
                command_line(&row(
                    "reader",
                    json!({"sample":"1","latest_numeric":{"current":false,"status":status}})
                )),
                format!("@reader · reading {state} · last saved 1")
            );
        }
        assert_eq!(
            command_line(&row("", json!({"uid": "r_c"}))),
            "@r_c · saved value unavailable"
        );
        assert_eq!(
            run_line(
                &json!({"at": "2030-01-01T00:00:00Z", "status": "completed", "text": "7", "stderr": ""})
            ),
            "2030-01-01T00:00:00Z · completed · 7"
        );
        assert_eq!(
            run_line(
                &json!({"at": "2030-01-01T00:00:00Z", "status": "failed", "text": "Command exceeded 30000 ms", "stderr": "slow"})
            ),
            "2030-01-01T00:00:00Z · failed · Command exceeded 30000 ms · slow"
        );
    }
}
