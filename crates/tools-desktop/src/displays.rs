//! "Displays": each display's place in the arrangement, its scale, adaptive sync and
//! magnification, and what is not available yet (modes, rotation, colour mode, testing an
//! arrangement).
//!
//! Nothing here changes a display's mode. A mode change must be tried with a timer that puts the
//! old mode back unless the user keeps the new one (Test, then Keep or Revert); until the hosts
//! take a mode while they run, the editor offers none, and never saves one for the next start.

use crate::model::{Change, Section};
use crate::state::Shared;
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// One display: what it shows now, and the editor of what is chosen for it.
fn display(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, name: &Arc<str>) -> NodeIdx {
    let col = look::column(w, parent, 4.0);
    let Some(kept) = sh.displays.get(name) else { return col };
    let (rows, key) = (sh.display_rows, name.clone());
    look::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, INK, &format!("Display {name}"), move |w| {
        let line = w.with(rows, |all| all.iter().find(|r| r.name == key).map(|r| r.summary()));
        Arc::from(line.unwrap_or_default())
    });
    let form = &kept.form;
    ui::text(w, col, form, 0, "Scale (0.5–4; empty: the display's own)", 70.0, 6);
    ui::text(w, col, form, 1, "Position (x, y of its top-left corner; empty: side by side)", 120.0, 24);
    ui::flag(w, col, form, 0, &["Adaptive sync: on where the display can", "Adaptive sync: On", "Adaptive sync: Off"]);
    ui::text(w, col, form, 2, "Magnification (1–4 in steps of 0.25; empty: none)", 70.0, 5);
    let (send, name) = (sh.clone(), name.clone());
    ui::actions(w, col, &kept, sh.status[Section::Displays.index()], &format!("display {name}"), move |w, choice| send.send(w, Change::Display { name: name.clone(), choice }));
    col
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
        look::value_label(w, body, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, look::MUTED, "Display settings availability", move |w| {
            Arc::from(if w.get(notes).physical {
                "A display's scale, position and adaptive sync are saved and apply at the next start of the desktop session."
            } else {
                "In a window the displays belong to the desktop that shows it. What is saved here applies when Lince is the desktop, from its next start."
            })
        });
        ui::note(w, body, "Not available yet: choosing a display's mode, rotation and colour mode, turning a display off, testing an arrangement with Keep or Revert, and Identify. A display's magnification is saved, and nothing magnifies a display yet.");
        let list = look::column(w, body, 8.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(w, list, move |w| w.get(listed.displays.keys), move |w, p, name: &Arc<str>| display(w, p, &built, name));
    })
}
