use super::{Command, Cx, MAX_FIELD};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Distant frames";
pub const CLOSE: &str = "Close distant frames";
pub const OPEN_EXAMPLE: &str = "Open the distant close-ups";
pub const REOPEN: &str = "Reopen the distant close-ups";
pub const UNDO: &str = "Undo frames edit";
pub const REDO: &str = "Redo frames edit";
pub const DECLARE: &str = "Declare frame unit";
pub const MOVE_PARENT: &str = "Move the carrier frame";
pub const CALIBRATE: &str = "Apply canvas calibration";
pub const CANVAS_FIELD: &str = "Canvas unit (m)";
pub const MAGNIFICATION_FIELD: &str = "Magnification";
pub const CHAIN: &str = "Chain sixteen nested frames";
pub const MEASURE_ROOT: &str = "Measure the step in the root frame";

pub const OPENED: &str =
    "Every frame declares its unit; each close-up is measured in its own frame.";
pub const READY: &str = "Opened the distant close-ups: two inspection frames 8,000 km apart under a sparse parent, each in its own unit.";
pub const EDITING: &str = "Editing this frame's unit.";
pub const DECLARED: &str =
    "Declared the frame's unit. Its children keep their numbers, now in this unit.";
pub const MOVED: &str =
    "Moved the carrier frame. Both cameras read the same measurements as before.";
pub const CALIBRATED: &str = "Calibrated the canvas. The gauge's size and pose are unchanged.";
pub const CHAINED: &str = "Chained sixteen nested frames, each a tenth of its parent's unit.";
pub const UNDONE: &str = "Undid the frames edit.";
pub const REDONE: &str = "Redid the frames edit.";
pub const NOTHING_TO_UNDO: &str = "No frames edit to undo.";
pub const NOTHING_TO_REDO: &str = "No frames edit to redo.";
pub const NO_CLOSEUPS: &str = "Open the distant close-ups first.";
pub const NOTHING_TO_REOPEN: &str = "No distant close-ups to reopen. Open them first.";
pub const SELECT_FIRST: &str = "Select a frame.";
pub const NO_FRAME: &str = "Frame is unavailable.";
pub const NOT_A_UNIT: &str = "Type the unit as a positive decimal number of metres.";
pub const NOT_A_CALIBRATION: &str =
    "Type the canvas unit in metres and the magnification as positive decimal numbers.";
pub const CHAINED_ALREADY: &str = "The sixteen nested frames are there already.";
pub const NO_CHAIN: &str = "Chain sixteen nested frames first.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

pub fn reopened(frames: usize) -> String {
    format!("Reopened the distant close-ups: {frames} frames kept their units.")
}

pub fn beyond_limit(levels: usize, max: usize) -> String {
    format!(
        "Not answered: the step is {levels} levels from the root frame, past the limit of {max}."
    )
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub frames: usize,
    pub revision: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Row {
    pub name: Arc<str>,
    pub key: Arc<str>,
    pub selected: bool,
    pub unit: Arc<str>,
    pub metres: Arc<str>,
    pub parent: Arc<str>,
    pub pose: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Calibration {
    pub line: Arc<str>,
    pub canvas: Arc<str>,
    pub magnification: Arc<str>,
    pub gauge: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub rows: Vec<Row>,
    pub readings: Vec<Arc<str>>,
    pub clock: Vec<Arc<str>>,
    pub calibration: Option<Calibration>,
    pub chain: Vec<Arc<str>>,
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
    #[schemars(description = "A new store holding fixture B13, in place of the one there.")]
    Open,
    #[schemars(description = "Opens the store again, reading nothing but it.")]
    Reopen,
    Select {
        key: Arc<str>,
    },
    #[schemars(description = "The selected frame declares the unit of `metres` metres, as typed.")]
    Declare {
        metres: String,
    },
    #[schemars(description = "The carrier frame moves and turns, as one edit at the next tick.")]
    MoveParent,
    #[schemars(description = "The canvas calibration, as typed.")]
    Calibrate {
        canvas: String,
        magnification: String,
    },
    #[schemars(description = "Adds the chain of sixteen nested frames.")]
    Chain,
    #[schemars(description = "Measures the chain's step in the root frame: a seventeenth level.")]
    MeasureRoot,
    Undo,
    Redo,
}

pub fn store_line(s: &Store) -> String {
    format!(
        "Distant close-ups: {} frames · revision {}",
        s.frames, s.revision
    )
}

pub fn row_caption(r: &Row) -> String {
    format!(
        "{} {}",
        if r.selected {
            "Selected frame"
        } else {
            "Frame"
        },
        r.name
    )
}

pub fn row_line(r: &Row) -> String {
    format!("{} in {}: unit {}, at {}", r.name, r.parent, r.unit, r.pose)
}

pub fn unit_label(r: &Row) -> String {
    format!("Unit of {} (m)", r.name)
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.frames).unwrap_or(false);
        w.set(st.frames, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::Frames(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    cx.button(w, page, REOPEN, Command::Frames(Action::Reopen));
    let Some(store) = &v.store else { return };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    if v.can_undo {
        cx.button(w, page, UNDO, Command::Frames(Action::Undo));
    }
    if v.can_redo {
        cx.button(w, page, REDO, Command::Frames(Action::Redo));
    }
    for row in &v.rows {
        cx.button(
            w,
            page,
            &row_caption(row),
            Command::Frames(Action::Select {
                key: row.key.clone(),
            }),
        );
        look::label(w, page, SMALL, MUTED, &row_line(row));
    }
    if let Some(row) = v.rows.iter().find(|r| r.selected) {
        let label = unit_label(row);
        look::label(w, page, SMALL, MUTED, &label);
        let field = look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            &label,
            &row.metres,
            MAX_FIELD,
        );
        let declare = cx.clone();
        look::button(w, page, DECLARE, move |w| {
            let metres = look::field_text(w, field);
            declare.send(w, Command::Frames(Action::Declare { metres }));
        });
    }
    for line in &v.readings {
        look::label(w, page, SMALL, INK, line);
    }
    cx.button(w, page, MOVE_PARENT, Command::Frames(Action::MoveParent));
    for line in &v.clock {
        look::label(w, page, SMALL, MUTED, line);
    }
    if let Some(c) = &v.calibration {
        look::label(w, page, SMALL, INK, &c.line);
        look::label(w, page, SMALL, MUTED, &c.gauge);
        look::label(w, page, SMALL, MUTED, CANVAS_FIELD);
        let canvas = look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            CANVAS_FIELD,
            &c.canvas,
            MAX_FIELD,
        );
        look::label(w, page, SMALL, MUTED, MAGNIFICATION_FIELD);
        let magnification = look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            MAGNIFICATION_FIELD,
            &c.magnification,
            MAX_FIELD,
        );
        let apply = cx.clone();
        look::button(w, page, CALIBRATE, move |w| {
            let canvas = look::field_text(w, canvas);
            let magnification = look::field_text(w, magnification);
            apply.send(
                w,
                Command::Frames(Action::Calibrate {
                    canvas,
                    magnification,
                }),
            );
        });
    }
    if v.chain.is_empty() {
        cx.button(w, page, CHAIN, Command::Frames(Action::Chain));
    } else {
        for line in &v.chain {
            look::label(w, page, SMALL, INK, line);
        }
        cx.button(w, page, MEASURE_ROOT, Command::Frames(Action::MeasureRoot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_limits_read_plainly() {
        let row = Row {
            name: "Inspection A".into(),
            key: "a".into(),
            selected: false,
            unit: "1 µm (0.000001 m)".into(),
            metres: "0.000001".into(),
            parent: "Carrier".into(),
            pose: "(4000000000.25, 1000, -250) m".into(),
        };
        assert_eq!(row_caption(&row), "Frame Inspection A");
        assert_eq!(
            row_line(&row),
            "Inspection A in Carrier: unit 1 µm (0.000001 m), at (4000000000.25, 1000, -250) m"
        );
        assert_eq!(unit_label(&row), "Unit of Inspection A (m)");
        assert_eq!(
            beyond_limit(17, 16),
            "Not answered: the step is 17 levels from the root frame, past the limit of 16."
        );
        assert_eq!(
            reopened(25),
            "Reopened the distant close-ups: 25 frames kept their units."
        );
    }
}
