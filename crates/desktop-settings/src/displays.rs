//! "Displays": each display's place in the arrangement, its scale, adaptive sync and
//! magnification, its mode tried and kept, the whole arrangement tested, previewed, kept or put
//! back, "Identify displays", and the display's colour mode, stated.
//!
//! **What is saved and what is only tried.** A display's scale, position, adaptive sync and
//! magnification are its saved choice ([`crate::model::DisplayChoice`]): "Save" writes them and
//! the desktop takes them at once. A display's mode, a display turned off and a picture turned
//! (a quarter turn either way, or upside down) are never saved ([`crate::model::Trial`]): the
//! editor only asks, the Stage shows them with a deadline that puts everything back unless the
//! user keeps it (stage DS-126, DS-133), and a kept one lasts until the session ends.
//!
//! **The colour mode is stated, not chosen** ([`COLOUR_MODE`]): every display host composes and
//! shows SDR sRGB, so each display's editor says that this is the only colour mode the display
//! and the host offer. The old page's HDR10 needs the picture composed in another colour space
//! (ten bits, BT.2020, PQ), which no host does; nothing is offered that cannot be shown.
//!
//! **The arrangement.** "Preview arrangement" takes every connected display's draft — its
//! choice and what is tried for it — and asks for all of it at once, under one deadline;
//! "Test arrangement" asks only whether it could be shown; "Keep arrangement" keeps what is
//! previewed and saves each display's choice; "Revert arrangement" puts every display back now.

use crate::model::{Change, DisplayAction, Head, ModeAsk, Section, Turn};
use crate::state::Shared;
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// What every display's editor says of its colour mode: the modes the display and the host
/// offer, which is the one it shows.
pub const COLOUR_MODE: &str = "Colour mode: SDR sRGB. It is the only colour mode this display and this display host offer; HDR10 is not offered.";

/// One display: what it shows now, and the editor of what is chosen for it.
fn display(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, name: &Arc<str>) -> NodeIdx {
    let col = look::column(w, parent, 4.0);
    let Some(kept) = sh.displays.get(name) else {
        return col;
    };
    let (rows, key) = (sh.display_rows, name.clone());
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        &format!("Display {name}"),
        move |w| {
            let line = w.with(rows, |all| {
                all.iter().find(|r| r.name == key).map(|r| r.summary())
            });
            Arc::from(line.unwrap_or_default())
        },
    );
    let form = &kept.form;
    ui::text(
        w,
        col,
        form,
        0,
        "Scale (0.5–4; empty: the display's own)",
        70.0,
        6,
    );
    ui::text(
        w,
        col,
        form,
        1,
        "Position (x, y of its top-left corner; empty: side by side)",
        120.0,
        24,
    );
    ui::flag(
        w,
        col,
        form,
        0,
        &[
            "Adaptive sync: on where the display can",
            "Adaptive sync: On",
            "Adaptive sync: Off",
        ],
    );
    ui::text(
        w,
        col,
        form,
        2,
        "Magnification (1–4 in steps of 0.25; empty: none)",
        70.0,
        5,
    );
    if let Some(trial) = sh.trials.get(name) {
        let mode_row = ui::text(
            w,
            col,
            &trial.form,
            0,
            &format!("Mode of display {name} (such as 1920x1080@60; empty: as it is)"),
            140.0,
            24,
        );
        for caption in ["Modes", "Try", "Keep", "Revert"] {
            let (send, name, tried) = (sh.clone(), name.clone(), trial.clone());
            ui::button(
                w,
                mode_row,
                caption,
                &format!("{caption}: the mode of display {name}"),
                move |w| {
                    let ask = match caption {
                        "Modes" => ModeAsk::List,
                        "Try" => ModeAsk::Try(tried.form.peek(w).text(0).to_string()),
                        "Keep" => ModeAsk::Keep,
                        _ => ModeAsk::Revert,
                    };
                    send.send(
                        w,
                        Change::Mode {
                            name: name.clone(),
                            ask,
                        },
                    );
                },
            );
        }
        let tried_row = look::wrap_row(w, col);
        look::label(
            w,
            tried_row,
            SMALL,
            look::MUTED,
            "In a previewed arrangement:",
        );
        ui::flag(
            w,
            tried_row,
            &trial.form,
            0,
            &["Turn this display off: No", "Turn this display off: Yes"],
        );
        ui::flag(w, tried_row, &trial.form, 1, &Turn::CAPTIONS);
    }
    look::label(w, col, SMALL, look::MUTED, COLOUR_MODE);
    let (send, name) = (sh.clone(), name.clone());
    ui::actions(
        w,
        col,
        &kept,
        sh.status[Section::Displays.index()],
        &format!("display {name}"),
        move |w, choice| {
            send.send(
                w,
                Change::Display {
                    name: name.clone(),
                    choice,
                },
            )
        },
    );
    col
}

/// The arrangement the drafts stand for now: every connected display with the draft of its
/// choice and what is tried for it. A draft that breaks a rule is named with its display.
pub fn heads(w: &World, sh: &Shared) -> Result<Vec<Head>, String> {
    let rows = w.peek(sh.display_rows).unwrap_or_default();
    let mut heads = Vec::with_capacity(rows.len());
    for row in rows.iter().filter(|r| r.live.is_some()) {
        let (Some(choice), Some(trial)) = (sh.displays.get(&row.name), sh.trials.get(&row.name))
        else {
            continue;
        };
        let choice = choice
            .parse(w)
            .map_err(|why| format!("{}: {why}", row.name))?;
        let trial = trial
            .parse(w)
            .map_err(|why| format!("{}: {why}", row.name))?;
        heads.push(Head {
            name: row.name.clone(),
            choice,
            trial,
        });
    }
    if heads.is_empty() {
        return Err("No display is connected.".into());
    }
    Ok(heads)
}

/// The row that asks about the displays together: Identify, and the arrangement tested,
/// previewed, kept or put back.
fn together(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let row = look::wrap_row(w, parent);
    for caption in [
        "Identify displays",
        "Test arrangement",
        "Preview arrangement",
        "Keep arrangement",
        "Revert arrangement",
    ] {
        let s = sh.clone();
        look::button(w, row, caption, move |w| {
            let action = match caption {
                "Identify displays" => DisplayAction::Identify,
                "Keep arrangement" => DisplayAction::Keep,
                "Revert arrangement" => DisplayAction::Revert,
                _ => match heads(w, &s) {
                    Ok(heads) if caption == "Test arrangement" => DisplayAction::Test(heads),
                    Ok(heads) => DisplayAction::Preview(heads),
                    Err(why) => return s.say(w, Section::Displays, &why),
                },
            };
            s.send(w, Change::Arrangement(action));
        });
    }
    let all = sh.clone();
    ui::reload(
        w,
        row,
        sh,
        Section::Displays,
        look::tr(look::Tr::Refresh),
        move |w| {
            all.displays.cancel(w);
            all.trials.cancel(w);
        },
    );
    row
}

/// "Displays": the arrangement editor over what the hosts take.
pub fn displays(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let (rows, notes) = (sh.display_rows, sh.notes);
    let s = sh.clone();
    let summary = move |w: &mut World| {
        let connected = w.with(rows, |all| all.iter().filter(|r| r.live.is_some()).count());
        Arc::from(match connected {
            1 => "1 display connected.".to_string(),
            n => format!("{n} displays connected."),
        })
    };
    ui::section(w, parent, sh, Section::Displays, summary, move |w, body| {
        look::value_label(
            w,
            body,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            SMALL,
            look::MUTED,
            "Display settings availability",
            move |w| {
                Arc::from(if w.get(notes).physical {
                    "A display's scale, position, adaptive sync and magnification are saved and apply at once."
                } else {
                    "In a window the displays belong to the desktop that shows it. What is saved here applies when Lince is the desktop, from its next start."
                })
            },
        );
        ui::note(
            w,
            body,
            "A mode, a display turned off and a turned picture (90° or 270° clockwise, or upside down) are only tried: they show for 15 seconds and everything goes back by itself unless you choose Keep; kept, they last until the session ends and are never saved. \"Preview arrangement\" tries every display's draft at once; \"Keep arrangement\" also saves each display's scale, position and adaptive sync. The last display that is on cannot be turned off. A quarter turn and a half turn are each tried from an upright picture: keep it upright first to go from one to the other. A display whose hardware cannot turn its picture says so, and nothing changes.",
        );
        together(w, body, &s);
        let list = look::column(w, body, 8.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(
            w,
            list,
            move |w| w.get(listed.displays.keys),
            move |w, p, name: &Arc<str>| display(w, p, &built, name),
        );
    })
}
