//! The Showoff workspace inside the running program (the old interface's
//! `laboratory/showoff.rs`): a real, saved workspace named "showoff" with one of each tool
//! family placed for a visitor, opened from the Laboratory's panel ("Showoff workspace").
//!
//! - **Opened once**: a workspace named "showoff" that exists is shown as it is — what the visitor
//!   moved, edited or removed stays so. Otherwise it is created with its default elements
//!   ([`crate::workspace::create`]), shown once the Stage placed it, and filled in one user
//!   action ([`items`]), its tools laid out around the origin of its canvas.
//! - **What it holds**: a note to edit, the Time Castle, a Todo, the Calendar, the Map, a Record
//!   Castle, a Protein Castle, an Operation Sand, an Area that sorts the three "Physics" Sands
//!   inside it, and the model workbench's note.
//! - **The isolated picture** stays the driver's `cases/showoff.case` (`drive --suite showoff
//!   --host headless`).
//!
//! **Not here, with the reason.** The old Showoff's animated shader mesh, its 3D sculpture
//! (`fixtures/showoff.glb`) and the model workbench's Room with its bracket are drawing work on
//! the 3D layers (a model import into a new workspace, an effect on a Square, a Room's members):
//! the workbench is a note that says where the scene document is. The scene inspector's
//! Showoff-only controls ("Try the bracket example", "Browse the example parts library",
//! "Publish a copy and interrupt its reply", "Hold a distance measurement") need the scene
//! document's example scene and its request lane (`scene_doc`, the canvas host): not built.

use std::sync::Arc;

use lince_content::world::World;
use lince_scene::{Content, Text};
use lince_tools_sands::sand::{SandDef, TextArea};
use lince_tools_workspace::areas::{Outline, Sorting, Spec};

use crate::adding::{NewItem, new_placement};

/// The workspace's name: the one looked for, and the one created.
pub const NAME: &str = "showoff";

const NOTE: &str = "showoff\nA real, saved workspace. Edit this note, move it, tile it alongside a program's window, or add any Sand from the store.";
const WORKBENCH: &str = "Model workbench\nEdit → Workspaces → Scene document\nOpen or create a scene document there: place parts, drag them, undo and save. The 3D sculpture and the bracket example are not on this core yet.";
const PLAYGROUND: &str = "showoff · physics playground";
const NO_ROOM: &str = "The Showoff workspace could not be made: no more workspaces can be kept.";

/// One of the store's kinds at `at` (the centre of its box, from the canvas's origin), with the
/// settings a new one starts with.
fn tool(kind: &str, at: [f64; 2]) -> Option<NewItem> {
    let entry = crate::store::KINDS.iter().find(|e| e.kind == kind)?;
    Some(NewItem { placement: new_placement(Content::Native { kind: Text::from(entry.kind) }, at, entry.size, entry.name), area: None, settings: crate::store::starting_settings(entry.kind) })
}

/// A text Sand holding `text`, titled by its first line.
fn note(text: &str, editable: bool, at: [f64; 2], size: [f32; 2]) -> NewItem {
    let kind = if editable { crate::sands::EDITABLE } else { crate::sands::TEXT };
    let def = SandDef { areas: vec![TextArea::new(editable, text)], ..SandDef::default() };
    let title = text.lines().next().unwrap_or("Note");
    NewItem { placement: new_placement(Content::Native { kind: Text::from(kind) }, at, size, title), area: None, settings: crate::sands::sand_settings(&def) }
}

/// The Area of the physics playground: a circle that keeps the Sands inside it in a row.
fn playground(at: [f64; 2], size: [f32; 2]) -> NewItem {
    let mut spec = Spec::new(Outline::Circle);
    spec.name = Arc::from(PLAYGROUND);
    spec.sort = Some(Sorting { vertical: false, reversed: false, strength: 180.0 });
    spec.background = Some([80, 170, 210, 56]);
    let mut placement = new_placement(Content::Area, at, size, PLAYGROUND);
    // Its stand-in while it is not built shows the canvas through, as a drawn Area's does.
    placement.summary.colour = 0;
    let record = crate::areas::record_of(placement.pid, &spec, size);
    NewItem { placement, area: Some(record), settings: crate::areas::settings_of(&spec) }
}

/// What a new Showoff workspace holds, bottom to top: the Area first, so the Sands inside it are
/// above it.
pub fn items() -> Vec<NewItem> {
    let mut out = vec![playground([900.0, 520.0], [500.0, 500.0])];
    out.push(note(NOTE, true, [-980.0, -540.0], [340.0, 260.0]));
    out.push(note(WORKBENCH, false, [-980.0, -220.0], [375.0, 248.0]));
    let tools: [(&str, [f64; 2]); 7] = [
        (crate::life::TIME_CASTLE, [-520.0, -460.0]),
        ("todo", [20.0, -400.0]),
        (crate::boards::CALENDAR, [760.0, -330.0]),
        (crate::spaces::tools::MAP, [-1_560.0, 420.0]),
        (crate::records::CASTLE, [-780.0, 420.0]),
        (crate::records::PROTEIN, [-80.0, 420.0]),
        (crate::files::OPERATION, [440.0, 160.0]),
    ];
    out.extend(tools.iter().filter_map(|(kind, at)| tool(kind, *at)));
    for (i, at) in [[800.0, 470.0], [900.0, 570.0], [1_000.0, 470.0]].into_iter().enumerate() {
        out.push(note(&format!("Physics {}", i + 1), false, at, [144.0, 96.0]));
    }
    out
}

/// "Showoff workspace": the workspace named "showoff" shown; made and filled first when there is
/// none.
pub fn open(w: &mut World) {
    if let Some((pid, _)) = crate::workspace::named(w).into_iter().find(|(_, name)| &**name == NAME) {
        crate::workspace::show(w, pid);
        return;
    }
    let made = crate::workspace::create(w, NAME, Box::new(|w: &mut World, stage: Option<u8>| placed(w, stage)));
    if made.is_none() {
        w.notices.push(Arc::from(NO_ROOM));
    }
}

/// The new workspace placed by the Stage (or not: `None`): shown, then filled. The additions are
/// carried out by the Stage thread after the show, into the workspace the canvas shows then, at
/// the canvas's origin whatever the view's camera is.
fn placed(w: &mut World, stage: Option<u8>) {
    let shown = stage.and_then(|_| crate::workspace::named(w).into_iter().find(|(_, name)| &**name == NAME));
    let Some((pid, _)) = shown else {
        w.notices.push(Arc::from(NO_ROOM));
        return;
    };
    crate::workspace::show(w, pid);
    if !crate::store::add_at(w, items(), Some([0.0, 0.0])) {
        w.notices.push(Arc::from("The Showoff workspace is empty: its tools could not be placed."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_showoff_places_every_tool_it_names() {
        let all = items();
        // The Area, two notes, seven tools, three Sands in the Area.
        assert_eq!(all.len(), 13);
        assert!(matches!(all[0].placement.content, Content::Area) && all[0].area.is_some());
        assert!(crate::areas::is_drawn(&all[0].settings));
        let titles: Vec<&str> = all.iter().map(|n| &*n.placement.summary.title).collect();
        for title in ["showoff", "Model workbench", "Time Castle", "Todo", "Calendar", "Map", "Record Castle", "Protein Castle", "Operation", "Physics 1", "Physics 3"] {
            assert!(titles.contains(&title), "{title}");
        }
    }
}
