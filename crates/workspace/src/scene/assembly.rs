//! "Bracket assembly" of the Scene document inspector (stage 005c's laboratory showcase): an
//! assembly that is a definition, on the one store. "Try the bracket example" opens it beside
//! the example's draft: a bracket holding a turned screw, placed twice. Each occurrence is listed
//! by its slot path; the selected one's turn is edited in degrees, as a local override when the
//! occurrence is inside a placement, and undone; the store reopens with every occurrence found
//! again by its path. A placement links to the selected Room member, and selecting either
//! selects the other; the line under the link counts the copies of the desktop scene made since
//! the link, which stays at zero.
//!
//! It shows in the Showoff only, as the inspector's other laboratory controls. What it shows is
//! the Program's ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx, MAX_FIELD, bridge};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Bracket assembly";
pub const CLOSE: &str = "Close bracket assembly";
pub const OPEN_EXAMPLE: &str = "Open the bracket assembly";
pub const REOPEN: &str = "Reopen the bracket assembly";
pub const UNDO: &str = "Undo assembly edit";
pub const REDO: &str = "Redo assembly edit";
pub const TURN_AXES: [&str; 3] = ["Turn X (°)", "Turn Y (°)", "Turn Z (°)"];
pub const TURN: &str = "Apply turn to selected occurrence";
pub const SELECTED_ON_CANVAS: &str = "Linked canvas item: selected on the canvas";
pub const NOT_SELECTED_ON_CANVAS: &str = "Linked canvas item: not selected on the canvas";

pub const OPENED: &str =
    "An assembly is a definition: its slots place other definitions in its frame.";
pub const READY: &str =
    "Opened the bracket assembly: a bracket holding a turned screw, placed twice.";
pub const EDITING: &str = "Editing this occurrence.";
pub const TURNED_LOCALLY: &str = "Turned the occurrence as a local override.";
pub const TURNED: &str = "Turned the placement.";
pub const UNDONE: &str = "Undid the assembly edit.";
pub const REDONE: &str = "Redid the assembly edit.";
pub const NOTHING_TO_UNDO: &str = "No assembly edit to undo.";
pub const NOTHING_TO_REDO: &str = "No assembly edit to redo.";
pub const NO_ASSEMBLY: &str = "Open the bracket assembly first.";
pub const NOTHING_TO_REOPEN: &str = "No bracket assembly to reopen. Open it first.";
pub const SELECT_FIRST: &str = "Select an occurrence.";
pub const NO_OCCURRENCE: &str = "Occurrence is unavailable.";
pub const LINK_A_PLACEMENT: &str =
    "Select a placement of the assembly, not an occurrence inside it, to link it.";
pub const LINKED: &str =
    "Linked the placement to the canvas item. Selecting either selects the other.";
pub const NOT_A_TURN: &str = "Type each turn as a number of degrees.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// "Reopened the bracket assembly: {n} occurrences resolved by their slot paths."
pub fn reopened(occurrences: usize) -> String {
    format!(
        "Reopened the bracket assembly: {occurrences} occurrences resolved by their slot paths."
    )
}

/// "Desktop-scene copies since the link: {n}".
pub fn copies_line(copies: u64) -> String {
    format!("Desktop-scene copies since the link: {copies}")
}

/// The assembly's store.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Store {
    pub placements: usize,
    pub occurrences: usize,
    /// Twelve digits of its revision.
    pub revision: Arc<str>,
}

/// One occurrence, as the list shows it.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Row {
    /// Its placement and the names of the slots below it: "Bracket assembly 1 / Screw".
    pub path: Arc<str>,
    /// Its identity: the placement's and the slots' ids.
    pub key: Arc<str>,
    pub selected: bool,
    /// Its pose is a local override.
    pub overridden: bool,
}

/// How the selected placement stands to the canvas.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub enum Link {
    /// It is linked to this canvas item.
    Linked { placement: Arc<str> },
    /// Nothing is linked: it can be.
    Free,
    /// Another placement is linked.
    Elsewhere,
}

/// The selected occurrence.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Selected {
    pub path: Arc<str>,
    pub definition: Arc<str>,
    pub key: Arc<str>,
    /// Its frame parent: a placement or a slot, or the root.
    pub parent: Arc<str>,
    /// Metres in the document's root frame.
    pub metres: [Arc<str>; 3],
    /// Degrees about X, Y and Z of its own pose.
    pub turn: [Arc<str>; 3],
    pub scale: Arc<str>,
    pub overridden: bool,
    /// For a placement: how it stands to the canvas.
    pub link: Option<Link>,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq)]
#[derive(serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub rows: Vec<Row>,
    pub selected: Option<Selected>,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Copies of the desktop scene made since the link, once linked.
    pub copies: Option<u64>,
    /// Whether the linked canvas item is the canvas selection, once linked.
    pub canvas_selected: Option<bool>,
    /// Why the assembly could not be opened with the example.
    pub note: Option<Arc<str>>,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(tag="op",content="args",rename_all="kebab-case",deny_unknown_fields)]
pub enum Action {
    /// A new store holding the bracket assembly, in place of the one there.
    Open,
    Select {
        key: Arc<str>,
    },
    /// The selected occurrence's turn, in degrees about X, Y and Z.
    Turn {
        degrees: [String; 3],
    },
    Undo,
    Redo,
    /// Opens the store again and resolves every occurrence.
    Reopen,
    /// Links the selected placement to the one selected canvas item, a Room member.
    Link,
}

/// "Bracket assembly: {placements} placements · {occurrences} occurrences · revision {r}".
pub fn store_line(s: &Store) -> String {
    format!(
        "Bracket assembly: {} placements · {} occurrences · revision {}",
        s.placements, s.occurrences, s.revision
    )
}

/// An occurrence's button: "Selected occurrence {path}" or "Occurrence {path}".
pub fn row_caption(r: &Row) -> String {
    format!(
        "{} {}",
        if r.selected {
            "Selected occurrence"
        } else {
            "Occurrence"
        },
        r.path
    )
}

/// The selected occurrence's details.
pub fn details(s: &Selected) -> String {
    let mut out = format!(
        "Definition {}\nSlot path {}\nFrame parent {}\nIn the root frame (m) {}, {}, {}\nScale {}",
        s.definition, s.key, s.parent, s.metres[0], s.metres[1], s.metres[2], s.scale
    );
    if s.overridden {
        out.push_str("\nLocal override of this occurrence");
    }
    out
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.assembly).unwrap_or(false);
        w.set(st.assembly, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::Assembly(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    let Some(store) = &v.store else {
        cx.button(w, page, REOPEN, Command::Assembly(Action::Reopen));
        return;
    };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    cx.button(w, page, REOPEN, Command::Assembly(Action::Reopen));
    if v.can_undo {
        cx.button(w, page, UNDO, Command::Assembly(Action::Undo));
    }
    if v.can_redo {
        cx.button(w, page, REDO, Command::Assembly(Action::Redo));
    }
    for row in &v.rows {
        cx.button(
            w,
            page,
            &row_caption(row),
            Command::Assembly(Action::Select {
                key: row.key.clone(),
            }),
        );
    }
    let Some(s) = &v.selected else { return };
    look::paragraph(w, page, SMALL, MUTED, &details(s));
    match &s.link {
        Some(Link::Linked { placement }) => {
            look::paragraph(
                w,
                page,
                SMALL,
                MUTED,
                &format!("Canvas placement {placement}"),
            );
        }
        Some(Link::Free) => {
            cx.button(w, page, bridge::LINK, Command::Assembly(Action::Link));
        }
        Some(Link::Elsewhere) | None => {}
    }
    if let Some(on) = v.canvas_selected {
        look::label(
            w,
            page,
            SMALL,
            MUTED,
            if on {
                SELECTED_ON_CANVAS
            } else {
                NOT_SELECTED_ON_CANVAS
            },
        );
    }
    if let Some(copies) = v.copies {
        look::label(w, page, SMALL, MUTED, &copies_line(copies));
    }
    let mut fields = [0 as NodeIdx; 3];
    for (i, axis) in TURN_AXES.iter().enumerate() {
        look::label(w, page, SMALL, MUTED, axis);
        fields[i] = look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            axis,
            &s.turn[i],
            MAX_FIELD,
        );
    }
    let turn = cx.clone();
    look::button(w, page, TURN, move |w| {
        let degrees = fields.map(|f| look::field_text(w, f));
        turn.send(w, Command::Assembly(Action::Turn { degrees }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrences_and_details_read_plainly() {
        let row = Row {
            path: "Bracket assembly 1 / Screw".into(),
            key: "a/b".into(),
            selected: false,
            overridden: false,
        };
        assert_eq!(row_caption(&row), "Occurrence Bracket assembly 1 / Screw");
        assert_eq!(
            row_caption(&Row {
                selected: true,
                ..row
            }),
            "Selected occurrence Bracket assembly 1 / Screw"
        );
        assert_eq!(copies_line(0), "Desktop-scene copies since the link: 0");
        assert_eq!(
            reopened(6),
            "Reopened the bracket assembly: 6 occurrences resolved by their slot paths."
        );
    }
}
