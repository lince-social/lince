//! "Flat and spatial views" of the Scene document inspector (stage 008's laboratory showcase): a
//! microscopic specimen on the one store, seen in an orthographic (flat) and a perspective
//! (spatial) view of the same model. The specimen's frame declares nanometres; it holds a point
//! fixture one nanometre across and two probes whose x coordinates, as typed, differ by 20 fm.
//!
//! Each view is rooted at the specimen's frame and takes its render unit, GPU cell and near plane
//! from it, so the point fixture is drawn at its true size; both read one instance list. Picking
//! an occurrence in either view selects that occurrence — the same one in both — and the
//! selection is found again after a reopen. Lengths are shown in nanometres, picometres,
//! ångströms or metres by exact conversion of what was typed, beside what four decimals would
//! show; a probe's x is typed in the unit shown, and the specimen's unit changes with every
//! dimension kept. Every change is one edit, undone and redone like any other.
//!
//! It shows in the Showoff only, as the inspector's other laboratory controls. What it shows is
//! the Program's ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx, MAX_FIELD};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Flat and spatial views";
pub const CLOSE: &str = "Close flat and spatial views";
pub const OPEN_EXAMPLE: &str = "Open the specimen";
pub const REOPEN: &str = "Reopen the specimen";
pub const UNDO: &str = "Undo specimen edit";
pub const REDO: &str = "Redo specimen edit";
pub const APPLY_X: &str = "Apply typed x";
pub const SPECIMEN_UNIT_FIELD: &str = "Specimen unit (m)";
pub const REEXPRESS: &str = "Change the specimen unit";

pub const OPENED: &str =
    "One specimen in an orthographic and a perspective view, each with its root frame's unit.";
pub const READY: &str = "Opened the specimen: a point fixture 1 nm across and two probes 20 fm apart, in a frame of nanometres.";
pub const TYPED: &str = "Moved the occurrence to the typed x. Its exact decimal is kept.";
pub const REEXPRESSED: &str = "Changed the specimen's unit. Every authored dimension is unchanged.";
pub const UNDONE: &str = "Undid the specimen edit.";
pub const REDONE: &str = "Redid the specimen edit.";
pub const NOTHING_TO_UNDO: &str = "No specimen edit to undo.";
pub const NOTHING_TO_REDO: &str = "No specimen edit to redo.";
pub const NO_SPECIMEN: &str = "Open the specimen first.";
pub const NOTHING_TO_REOPEN: &str = "No specimen to reopen. Open it first.";
pub const NO_OCCURRENCE: &str = "Occurrence is unavailable.";
pub const NO_VIEW: &str = "View is unavailable.";
pub const NOT_DRAWN: &str = "That view does not draw this occurrence.";
pub const NOTHING_PICKED: &str = "Nothing is drawn there.";
pub const SELECT_FIRST: &str = "Pick an occurrence first.";
pub const NOT_A_NUMBER: &str = "Type the coordinate as a decimal number.";
pub const NOT_EXACT: &str = "That value has no exact decimal in the specimen's unit.";
pub const NOT_A_UNIT: &str = "Type the unit as a positive decimal number of metres.";
pub const NO_UNIT: &str = "That display unit is unavailable.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// "Picked {name} in the {view, in lower case}."
pub fn picked(name: &str, view: &str) -> String {
    format!("Picked {name} in the {}.", view.to_lowercase())
}

/// "Lengths are shown in {unit}, converted exactly."
pub fn shown_in(unit: &str) -> String {
    format!("Lengths are shown in {unit}, converted exactly.")
}

/// "Reopened the specimen: {name} is still selected." or "Reopened the specimen."
pub fn reopened(selected: Option<&str>) -> String {
    match selected {
        Some(name) => format!("Reopened the specimen: {name} is still selected."),
        None => "Reopened the specimen.".to_string(),
    }
}

/// The specimen's store.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub placements: usize,
    /// Twelve digits of its revision.
    pub revision: Arc<str>,
}

/// One view, as the section shows it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ViewLines {
    #[serde(skip)]
    pub picture: Arc<lince_content::media::ScaleView>,
    /// Normalized point on the visible occurrence, in the space PickAt accepts.
    /// Absent for hidden, clipped or occluded selections.
    pub selection_at: Option<[f32; 2]>,
    /// "Orthographic view".
    pub name: Arc<str>,
    /// Its root, render unit, what it draws and where it draws the selection, a line each.
    pub lines: Vec<Arc<str>>,
}

/// One occurrence the views draw and pick.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Occurrence {
    /// "Probe B".
    pub name: Arc<str>,
    /// Its placement's identity.
    pub key: Arc<str>,
    pub selected: bool,
    /// "Probe B in Specimen: at (0.40002, 14, 0) nm", in the unit shown.
    pub line: Arc<str>,
    /// Its x in the unit shown, exactly as typed: "0.40002".
    pub x: Arc<str>,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub views: Vec<ViewLines>,
    pub occurrences: Vec<Occurrence>,
    /// The display units by name, and the one lengths are shown in.
    pub units: Vec<Arc<str>>,
    pub unit: Arc<str>,
    /// What the source keeps of the probes' x coordinates, a line each.
    pub source: Vec<Arc<str>>,
    /// The specimen's unit, exact metres as typed: "0.000000001".
    pub specimen_unit: Arc<str>,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Why the specimen could not be opened.
    pub note: Option<Arc<str>>,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Action {
    /// A new store holding the specimen, in place of the one there.
    Open,
    /// Opens the store again, reading nothing but it and the views' saved selection.
    Reopen,
    PickAt {
        view: usize,
        at: [f32; 2],
        revision: Arc<str>,
    },
    /// Picks where view `view` draws occurrence `key`: what is drawn there is selected.
    Pick {
        view: usize,
        key: Arc<str>,
    },
    /// Shows lengths in the display unit named `unit`.
    Show {
        unit: Arc<str>,
    },
    /// The selected occurrence's x, as typed in the unit shown.
    Type {
        x: String,
    },
    /// The specimen's frame declares the unit of `metres` metres, as typed, every child kept
    /// where it is.
    Reexpress {
        metres: String,
    },
    Undo,
    Redo,
}

/// "Specimen: {placements} placements · revision {r}".
pub fn store_line(s: &Store) -> String {
    format!(
        "Specimen: {} placements · revision {}",
        s.placements, s.revision
    )
}

/// A pick button: "{view}: pick {name}".
pub fn pick_caption(view: &str, name: &str) -> String {
    format!("{view}: pick {name}")
}

/// A display unit's button: "Show lengths in {unit}".
pub fn unit_caption(unit: &str) -> String {
    format!("Show lengths in {unit}")
}

/// The selected occurrence's x field: "X of {name} ({unit})".
pub fn x_label(name: &str, unit: &str) -> String {
    format!("X of {name} ({unit})")
}

/// "Selected occurrence: {name}".
pub fn selected_line(name: &str) -> String {
    format!("Selected occurrence: {name}")
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.views).unwrap_or(false);
        w.set(st.views, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::Views(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    cx.button(w, page, REOPEN, Command::Views(Action::Reopen));
    let Some(store) = &v.store else { return };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    if v.can_undo {
        cx.button(w, page, UNDO, Command::Views(Action::Undo));
    }
    if v.can_redo {
        cx.button(w, page, REDO, Command::Views(Action::Redo));
    }
    for (i, view) in v.views.iter().enumerate() {
        let node = w.scale_layer(page, view.picture.size);
        w.update_scale_view(node, view.picture.clone());
        w.semantics(
            node,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Image,
                name: Some(view.name.clone()),
                ..Default::default()
            },
        );
        let cx = cx.clone();
        let revision = store.revision.clone();
        w.on_scale_pick(node, move |w, at| {
            cx.send(
                w,
                Command::Views(Action::PickAt {
                    view: i,
                    at,
                    revision: revision.clone(),
                }),
            );
        });
        for line in &view.lines {
            look::label(w, page, SMALL, INK, line);
        }
    }
    for o in &v.occurrences {
        look::label(w, page, SMALL, MUTED, &o.line);
        for (i, view) in v.views.iter().enumerate() {
            cx.button(
                w,
                page,
                &pick_caption(&view.name, &o.name),
                Command::Views(Action::Pick {
                    view: i,
                    key: o.key.clone(),
                }),
            );
        }
    }
    for unit in &v.units {
        if *unit != v.unit {
            cx.button(
                w,
                page,
                &unit_caption(unit),
                Command::Views(Action::Show { unit: unit.clone() }),
            );
        }
    }
    look::label(w, page, SMALL, INK, &shown_in(&v.unit));
    for line in &v.source {
        look::label(w, page, SMALL, INK, line);
    }
    if let Some(o) = v.occurrences.iter().find(|o| o.selected) {
        look::label(w, page, SMALL, INK, &selected_line(&o.name));
        let label = x_label(&o.name, &v.unit);
        look::label(w, page, SMALL, MUTED, &label);
        let field = look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            &label,
            &o.x,
            MAX_FIELD,
        );
        let typed = cx.clone();
        look::button(w, page, APPLY_X, move |w| {
            let x = look::field_text(w, field);
            typed.send(w, Command::Views(Action::Type { x }));
        });
    }
    look::label(w, page, SMALL, MUTED, SPECIMEN_UNIT_FIELD);
    let unit = look::input(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SPECIMEN_UNIT_FIELD,
        &v.specimen_unit,
        MAX_FIELD,
    );
    let change = cx.clone();
    look::button(w, page, REEXPRESS, move |w| {
        let metres = look::field_text(w, unit);
        change.send(w, Command::Views(Action::Reexpress { metres }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_and_picks_read_plainly() {
        assert_eq!(
            pick_caption("Orthographic view", "Probe B"),
            "Orthographic view: pick Probe B"
        );
        assert_eq!(
            picked("Probe B", "Perspective view"),
            "Picked Probe B in the perspective view."
        );
        assert_eq!(unit_caption("pm"), "Show lengths in pm");
        assert_eq!(x_label("Probe B", "pm"), "X of Probe B (pm)");
        assert_eq!(
            reopened(Some("Probe B")),
            "Reopened the specimen: Probe B is still selected."
        );
        assert_eq!(reopened(None), "Reopened the specimen.");
        assert_eq!(
            store_line(&Store {
                placements: 4,
                revision: "0123456789ab".into()
            }),
            "Specimen: 4 placements · revision 0123456789ab"
        );
    }
}
