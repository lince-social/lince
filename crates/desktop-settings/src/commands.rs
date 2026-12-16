//! "External programs" and "Session programs": the commands the desktop's keys run (screenshots,
//! brightness, volume, media, the chosen editor, display power) and the programs of the session
//! (terminal, application launcher, screen locker, session start-up). A command is an executable
//! and literal arguments, never a shell line.

use crate::model::{Change, ExternalRow, ProgramRow, Section};
use crate::state::{Form, Shared};
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// Bind an operator-edited command to one subsequent reviewed application.
/// The behavior itself never receives the executable or its arguments.
pub struct Prepare(pub Rc<dyn Fn(&mut World,Change)->Result<(),String>>);

fn fields(w: &mut World, parent: NodeIdx, form: &Form, lockable: bool) {
    ui::text(
        w,
        parent,
        form,
        0,
        "Program (an executable's name or path)",
        280.0,
        4096,
    );
    ui::lines(
        w,
        parent,
        form,
        1,
        "Arguments (one a line, each passed exactly as typed)",
        262_144,
    );
    ui::text(
        w,
        parent,
        form,
        2,
        "Working directory (absolute; empty: none)",
        320.0,
        4096,
    );
    if lockable {
        ui::flag(
            w,
            parent,
            form,
            0,
            &["Allow while locked: Off", "Allow while locked: On"],
        );
    }
}

/// What an external command's line says: its name and what runs.
fn external_line(r: &ExternalRow) -> String {
    let runs = if r.command.chosen() {
        format!(
            "runs {}{}",
            r.command.line(),
            if r.command.allow_when_locked {
                " · allowed while locked"
            } else {
                ""
            }
        )
    } else if r.built_in {
        "Lince's own command (Grim, with Slurp for a region; saved to Pictures and copied)"
            .to_string()
    } else {
        "no command chosen".to_string()
    };
    format!("{} · {runs}", r.label)
}

fn program_line(r: &ProgramRow) -> String {
    if r.command.chosen() {
        format!("{} · runs {}", r.label, r.command.line())
    } else {
        format!("{} · {}", r.label, r.fallback)
    }
}

/// One command of either list: its line, the switch that shows its editor, and the editor.
fn row(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, id: &Arc<str>, external: bool) -> NodeIdx {
    let col = look::column(w, parent, 2.0);
    w.part_key(col,"geist-authority");
    let (external_rows, program_rows) = (sh.external_rows, sh.program_rows);
    let found = if external {
        w.peek(external_rows)
            .and_then(|all| all.into_iter().find(|r| r.id == *id))
            .map(|r| (r.label, r.lockable))
    } else {
        w.peek(program_rows)
            .and_then(|all| all.into_iter().find(|r| r.id == *id))
            .map(|r| (r.label, false))
    };
    let Some((label, lockable)) = found else {
        return col;
    };
    let key = id.clone();
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        &format!("Command of {label}"),
        move |w| {
            let line = if external {
                w.with(external_rows, |all| {
                    all.iter().find(|r| r.id == key).map(external_line)
                })
            } else {
                w.with(program_rows, |all| {
                    all.iter().find(|r| r.id == key).map(program_line)
                })
            };
            Arc::from(line.unwrap_or_default())
        },
    );
    let editing = if external {
        sh.editing_external
    } else {
        sh.editing_program
    };
    let (edit, hide): (Arc<str>, Arc<str>) = (
        format!("Edit the command of {label}").into(),
        format!("Hide the command of {label}").into(),
    );
    let (shown, pressed) = (id.clone(), id.clone());
    look::toggle(
        w,
        col,
        move |w| {
            if w.with(editing, |e| *e == shown) {
                hide.clone()
            } else {
                edit.clone()
            }
        },
        move |w| {
            let open = w.peek(editing).is_some_and(|e| e == pressed);
            w.set(editing, if open { Arc::from("") } else { pressed.clone() });
        },
    );
    let slot = look::column(w, col, 4.0);
    let (s, key) = (sh.clone(), id.clone());
    let section = if external {
        Section::External
    } else {
        Section::Programs
    };
    w.effect(move |w| {
        if !w.with(editing, |e| *e == key) {
            return;
        }
        w.untrack(|w| {
            let table = if external { &s.external } else { &s.programs };
            let Some(kept) = table.get(&key) else { return };
            fields(w, slot, &kept.form, lockable);
            let (send, id) = (s.clone(), key.clone());
            let row = ui::actions(
                w,
                slot,
                &kept,
                s.status[section.index()],
                "this command",
                move |w, command| {
                    let id = id.clone();
                    send.send(
                        w,
                        if external {
                            Change::External { id, command }
                        } else {
                            Change::Program { id, command }
                        },
                    );
                },
            );
            if let Some(prepare)=w.ext::<Prepare>() {
                let target=key.clone();
                let host=s.clone();
                look::button(w,row,"Prepare for one behavior review",move |w| {
                    use crate::model::{Command,Setting};
                    let outcome=Command::of(&kept.form.peek(w)).and_then(|command| {
                        let id=target.clone();
                        (prepare.0)(w,if external {Change::External{id,command}} else {Change::Program{id,command}})
                    });
                    match outcome {
                        Ok(())=>host.say(w,section,"Prepared for 60 seconds. Keep this command open until reviewed."),
                        Err(why)=>host.say(w,section,&why),
                    }
                });
            }
            if !external {
                let all = s.clone();
                ui::reload(w, row, &s, section, "Reload session programs", move |w| {
                    all.programs.cancel(w)
                });
            }
        });
    });
    col
}

/// "External programs": the commands of the desktop's hardware, media and capture keys.
pub fn external(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let rows = sh.external_rows;
    let s = sh.clone();
    let summary = move |w: &mut World| {
        w.with(rows, |all| {
            Arc::from(format!(
                "{} of {} commands chosen.",
                all.iter().filter(|r| r.command.chosen()).count(),
                all.len()
            ))
        })
    };
    ui::section(w, parent, sh, Section::External, summary, move |w, body| {
        ui::note(
            w,
            body,
            "A command is an executable and literal arguments, never a shell line; clear the program to choose none. Only hardware, display-power and media controls can be allowed while the session is locked. Each command runs from its key in Shortcuts; the screenshots have a command of Lince's own until you choose another.",
        );
        let list = look::column(w, body, 6.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(
            w,
            list,
            move |w| w.get(listed.external.keys),
            move |w, p, id: &Arc<str>| row(w, p, &built, id, true),
        );
    })
}

/// "Session programs": the terminal, the application launcher, the screen locker and the
/// program started with the session.
pub fn programs(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let rows = sh.program_rows;
    let s = sh.clone();
    let summary = move |w: &mut World| {
        w.with(rows, |all| {
            Arc::from(format!(
                "{} of {} programs chosen.",
                all.iter().filter(|r| r.command.chosen()).count(),
                all.len()
            ))
        })
    };
    ui::section(w, parent, sh, Section::Programs, summary, move |w, body| {
        ui::note(
            w,
            body,
            "Each is a program, its literal arguments and an optional absolute working directory; clear the program to choose none. The session start-up program runs once when the desktop session starts.",
        );
        let list = look::column(w, body, 6.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(
            w,
            list,
            move |w| w.get(listed.programs.keys),
            move |w, p, id: &Arc<str>| row(w, p, &built, id, false),
        );
    })
}
