use super::{Command, Cx, MAX_FIELD};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Named selection";
pub const CLOSE: &str = "Close named selection";
pub const OPEN_EXAMPLE: &str = "Open the two panels";
pub const REOPEN: &str = "Reopen the panels";
pub const TRIANGLE: &str = "Picked triangle of Panel A";
pub const NAME: &str = "Selection name";
pub const NAME_PICKED: &str = "Name the picked face";
pub const REORDER: &str = "Reorder the source of Panel A";
pub const SPLIT: &str = "Split the selected face in its source";
pub const UNDO: &str = "Undo selection edit";
pub const REDO: &str = "Redo selection edit";
pub const DEFAULT_TRIANGLE: &str = "7";
pub const DEFAULT_NAME: &str = "Handle face";

pub const OPENED: &str =
    "A named selection keeps stable face ids, so it outlasts edits of its source.";
pub const READY: &str =
    "Opened the two panels: each source has 12 faces with stable ids, and one named selection.";
pub const EDITING: &str = "Showing this named selection.";
pub const REORDERED: &str = "Reordered the source of Panel A: every face kept its id.";
pub const UNDONE: &str = "Undid the selection edit.";
pub const REDONE: &str = "Redid the selection edit.";
pub const NOTHING_TO_UNDO: &str = "No selection edit to undo.";
pub const NOTHING_TO_REDO: &str = "No selection edit to redo.";
pub const NO_PANELS: &str = "Open the two panels first.";
pub const NOTHING_TO_REOPEN: &str = "No panels to reopen. Open them first.";
pub const SELECT_FIRST: &str = "Select a named selection.";
pub const NO_SELECTION: &str = "Named selection is unavailable.";
pub const NOT_A_TRIANGLE: &str = "Type the picked triangle as a whole number.";
pub const NO_NAME: &str = "Name the selection.";
pub const REPAIR_FIRST: &str = "Repair the selection before splitting its face.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

pub fn named(name: &str, triangle: usize, face: u32) -> String {
    format!("Named {name}: triangle {triangle} is face {face}, kept by its stable id.")
}

pub fn split(face: u32, support: &str) -> String {
    format!("Split face {face} in the source of {support}.")
}

pub fn repaired(name: &str, face: u32) -> String {
    format!("Repaired {name} onto face {face}.")
}

pub fn reopened(n: usize) -> String {
    format!("Reopened the panels: {n} named selections read back from the store.")
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub supports: usize,
    pub revision: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Source {
    pub name: Arc<str>,
    pub revision: u32,
    pub faces: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Row {
    pub key: Arc<str>,
    pub name: Arc<str>,
    pub support: Arc<str>,
    pub selected: bool,
    pub state: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Candidate {
    pub face: u32,
    pub nearest: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Selected {
    pub name: Arc<str>,
    pub support: Arc<str>,
    pub stored: Arc<str>,
    pub correspondence: Arc<str>,
    pub state: Arc<str>,
    pub resolved: bool,
    pub last: Arc<str>,
    pub candidates: Vec<Candidate>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub sources: Vec<Source>,
    pub rows: Vec<Row>,
    pub selected: Option<Selected>,
    pub recomputed: Option<Arc<str>>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub note: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "What the user asked of the section.")]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Action {
    #[schemars(description = "A new store holding the two panels, in place of the one there.")]
    Open,
    #[schemars(description = "Opens the store again, reading nothing but it.")]
    Reopen,
    #[schemars(description = "Names the face at the picked triangle of panel A, as typed.")]
    Name {
        triangle: String,
        name: String,
    },
    Select {
        key: Arc<str>,
    },
    #[schemars(description = "A harmless reorder of panel A's source.")]
    Reorder,
    #[schemars(description = "Splits the selected named selection's face in its source.")]
    Split,
    #[schemars(description = "Repairs the selected named selection onto `face`.")]
    Repair {
        face: u32,
    },
    Undo,
    Redo,
}

pub fn store_line(s: &Store) -> String {
    format!("Panels: {} supports · revision {}", s.supports, s.revision)
}

pub fn source_line(s: &Source) -> String {
    format!(
        "{} source: revision {} · {} faces",
        s.name, s.revision, s.faces
    )
}

pub fn row_caption(r: &Row) -> String {
    format!(
        "{} {}",
        if r.selected {
            "Selected named selection"
        } else {
            "Named selection"
        },
        r.name
    )
}

pub fn row_line(r: &Row) -> String {
    format!("{} on {}: {}", r.name, r.support, r.state)
}

pub fn candidate_caption(c: &Candidate) -> String {
    if c.nearest {
        format!("Repair onto face {} (nearest the last pose)", c.face)
    } else {
        format!("Repair onto face {}", c.face)
    }
}

pub fn details(s: &Selected) -> String {
    format!(
        "Support {}\nStored {}\nCorrespondence {}",
        s.support, s.stored, s.correspondence
    )
}

pub fn state_line(s: &Selected) -> String {
    format!("State: {}", s.state)
}

pub fn last_line(s: &Selected) -> String {
    format!("Last pose (m) {}", s.last)
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.named_selection).unwrap_or(false);
        w.set(st.named_selection, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::NamedSelection(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    cx.button(w, page, REOPEN, Command::NamedSelection(Action::Reopen));
    let Some(store) = &v.store else { return };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    for s in &v.sources {
        look::label(w, page, SMALL, MUTED, &source_line(s));
    }
    if let Some(recomputed) = &v.recomputed {
        look::paragraph(w, page, SMALL, MUTED, recomputed);
    }
    if v.can_undo {
        cx.button(w, page, UNDO, Command::NamedSelection(Action::Undo));
    }
    if v.can_redo {
        cx.button(w, page, REDO, Command::NamedSelection(Action::Redo));
    }
    look::label(w, page, SMALL, MUTED, TRIANGLE);
    let triangle = look::input(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        TRIANGLE,
        DEFAULT_TRIANGLE,
        MAX_FIELD,
    );
    look::label(w, page, SMALL, MUTED, NAME);
    let name = look::input(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        NAME,
        DEFAULT_NAME,
        MAX_FIELD,
    );
    let pick = cx.clone();
    look::button(w, page, NAME_PICKED, move |w| {
        let triangle = look::field_text(w, triangle);
        let name = look::field_text(w, name);
        pick.send(w, Command::NamedSelection(Action::Name { triangle, name }));
    });
    cx.button(w, page, REORDER, Command::NamedSelection(Action::Reorder));
    for row in &v.rows {
        cx.button(
            w,
            page,
            &row_caption(row),
            Command::NamedSelection(Action::Select {
                key: row.key.clone(),
            }),
        );
        look::label(w, page, SMALL, MUTED, &row_line(row));
    }
    let Some(s) = &v.selected else { return };
    look::paragraph(w, page, SMALL, MUTED, &details(s));
    look::paragraph(w, page, SMALL, INK, &state_line(s));
    look::label(w, page, SMALL, MUTED, &last_line(s));
    if s.resolved {
        cx.button(w, page, SPLIT, Command::NamedSelection(Action::Split));
    }
    for c in &s.candidates {
        cx.button(
            w,
            page,
            &candidate_caption(c),
            Command::NamedSelection(Action::Repair { face: c.face }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_named_selection_reads_plainly() {
        let row = Row {
            key: "a/Handle face".into(),
            name: "Handle face".into(),
            support: "Panel A".into(),
            selected: false,
            state: "face 7 · triangle 9".into(),
        };
        assert_eq!(row_caption(&row), "Named selection Handle face");
        assert_eq!(
            row_line(&row),
            "Handle face on Panel A: face 7 · triangle 9"
        );
        assert_eq!(
            candidate_caption(&Candidate {
                face: 12,
                nearest: true
            }),
            "Repair onto face 12 (nearest the last pose)"
        );
        assert_eq!(
            source_line(&Source {
                name: "Panel A".into(),
                revision: 2,
                faces: 14
            }),
            "Panel A source: revision 2 · 14 faces"
        );
        assert_eq!(
            named("Handle face", 7, 7),
            "Named Handle face: triangle 7 is face 7, kept by its stable id."
        );
        assert_eq!(
            reopened(3),
            "Reopened the panels: 3 named selections read back from the store."
        );
    }
}
