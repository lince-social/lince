use super::{Command, Cx, MAX_FIELD};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Selectable behavior";
pub const CLOSE: &str = "Close selectable behavior";
pub const OPEN_EXAMPLE: &str = "Open the sensor devices";
pub const REOPEN: &str = "Reopen the sensor devices offline";
pub const UNDO: &str = "Undo behavior edit";
pub const REDO: &str = "Redo behavior edit";
pub const APPLY: &str = "Apply behavior parameters";
pub const UPDATE_SOURCE: &str = "Update the source of the selected model";
pub const INERT: &str = "Inert: nothing runs a behavior model until the functional-device stage.";

pub const OPENED: &str =
    "Each occurrence of a device selects its own behavior model; the models are inert.";
pub const READY: &str = "Opened the sensor devices: one device placed twice, each occurrence with its own behavior model.";
pub const EDITING: &str = "Editing this occurrence's behavior.";
pub const CHOSEN: &str = "Selected the behavior model for this occurrence only.";
pub const APPLIED: &str = "Applied the behavior parameters to this occurrence only.";
pub const UNDONE: &str = "Undid the behavior edit.";
pub const REDONE: &str = "Redid the behavior edit.";
pub const NOTHING_TO_UNDO: &str = "No behavior edit to undo.";
pub const NOTHING_TO_REDO: &str = "No behavior edit to redo.";
pub const UPDATED: &str =
    "The source published a newer revision. The selection is kept and marked stale.";
pub const NO_DEVICES: &str = "Open the sensor devices first.";
pub const NOTHING_TO_REOPEN: &str = "No sensor devices to reopen. Open them first.";
pub const SELECT_FIRST: &str = "Select an occurrence.";
pub const NO_OCCURRENCE: &str = "Occurrence is unavailable.";
pub const NO_MODEL: &str = "This occurrence selects no behavior model.";
pub const NOT_A_VALUE: &str = "Type each parameter as a decimal number.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

pub fn reopened(occurrences: usize) -> String {
    format!(
        "Reopened the sensor devices offline: {occurrences} occurrences kept their behavior models."
    )
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub placements: usize,
    pub revision: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Row {
    pub name: Arc<str>,
    pub key: Arc<str>,
    pub selected: bool,
    pub model: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Choice {
    pub name: Arc<str>,
    pub revision: Arc<str>,
    pub version: u32,
    pub selected: bool,
    pub refused: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Parameter {
    pub name: Arc<str>,
    pub unit: Arc<str>,
    pub value: Arc<str>,
    pub range: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Selected {
    pub name: Arc<str>,
    pub key: Arc<str>,
    pub device: Arc<str>,
    pub interface: Arc<str>,
    pub model: Option<Arc<str>>,
    pub revision: Arc<str>,
    pub source: Arc<str>,
    pub provenance: Arc<str>,
    pub evaluator: Arc<str>,
    pub status: Arc<str>,
    pub choices: Vec<Choice>,
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub rows: Vec<Row>,
    pub selected: Option<Selected>,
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
    #[schemars(description = "A new store holding the sensor devices, in place of the one there.")]
    Open,
    Select {
        key: Arc<str>,
    },
    #[schemars(
        description = "The selected occurrence selects the model revision `revision`, with its defaults."
    )]
    Choose {
        revision: Arc<str>,
    },
    #[schemars(description = "The selected occurrence's parameters, in the order shown.")]
    Parameters {
        values: Vec<String>,
    },
    Undo,
    Redo,
    #[schemars(description = "Opens the store again, reading nothing but it.")]
    Reopen,
    #[schemars(
        description = "The source publishes a newer revision of the selected occurrence's model."
    )]
    UpdateSource,
}

pub fn store_line(s: &Store) -> String {
    format!(
        "Sensor devices: {} occurrences · revision {}",
        s.placements, s.revision
    )
}

pub fn row_caption(r: &Row) -> String {
    format!(
        "{} {}",
        if r.selected {
            "Selected occurrence"
        } else {
            "Occurrence"
        },
        r.name
    )
}

pub fn row_model(r: &Row) -> String {
    if r.model.is_empty() {
        format!("{} selects no behavior model", r.name)
    } else {
        format!("{} selects {}", r.name, r.model)
    }
}

pub fn choice_caption(c: &Choice) -> String {
    if c.selected {
        format!("Selected model {}", c.name)
    } else {
        format!("Use {}", c.name)
    }
}

pub fn parameter_label(p: &Parameter) -> String {
    format!("{} ({}), {}", p.name, p.unit, p.range)
}

pub fn details(s: &Selected) -> String {
    let mut out = format!("Device {}\nInterface {}", s.device, s.interface);
    match &s.model {
        Some(model) => out.push_str(&format!(
            "\nModel {model}\nModel revision {}\nSource {}\nProvenance {}\nEvaluator contract {}",
            s.revision, s.source, s.provenance, s.evaluator
        )),
        None => out.push_str("\nNo behavior model selected"),
    }
    out
}

pub fn status_line(s: &Selected) -> String {
    format!("Model status: {}", s.status)
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.behavior).unwrap_or(false);
        w.set(st.behavior, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::Behavior(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    cx.button(w, page, REOPEN, Command::Behavior(Action::Reopen));
    let Some(store) = &v.store else { return };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    if v.can_undo {
        cx.button(w, page, UNDO, Command::Behavior(Action::Undo));
    }
    if v.can_redo {
        cx.button(w, page, REDO, Command::Behavior(Action::Redo));
    }
    for row in &v.rows {
        cx.button(
            w,
            page,
            &row_caption(row),
            Command::Behavior(Action::Select {
                key: row.key.clone(),
            }),
        );
        look::label(w, page, SMALL, MUTED, &row_model(row));
    }
    let Some(s) = &v.selected else { return };
    look::paragraph(w, page, SMALL, MUTED, &details(s));
    look::label(w, page, SMALL, MUTED, &status_line(s));
    look::label(w, page, SMALL, MUTED, INERT);
    for c in &s.choices {
        if c.selected {
            look::label(w, page, SMALL, INK, &choice_caption(c));
        } else if let Some(why) = &c.refused {
            look::paragraph(
                w,
                page,
                SMALL,
                MUTED,
                &format!("{} cannot be selected: {why}", c.name),
            );
        } else {
            cx.button(
                w,
                page,
                &choice_caption(c),
                Command::Behavior(Action::Choose {
                    revision: c.revision.clone(),
                }),
            );
        }
    }
    if s.model.is_some() {
        cx.button(
            w,
            page,
            UPDATE_SOURCE,
            Command::Behavior(Action::UpdateSource),
        );
    }
    if s.parameters.is_empty() {
        return;
    }
    let mut fields = Vec::with_capacity(s.parameters.len());
    for p in &s.parameters {
        let label = parameter_label(p);
        look::label(w, page, SMALL, MUTED, &label);
        fields.push(look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            &label,
            &p.value,
            MAX_FIELD,
        ));
    }
    let apply = cx.clone();
    look::button(w, page, APPLY, move |w| {
        let values = fields.iter().map(|f| look::field_text(w, *f)).collect();
        apply.send(w, Command::Behavior(Action::Parameters { values }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrences_choices_and_parameters_read_plainly() {
        let row = Row {
            name: "Presence sensor 1".into(),
            key: "a".into(),
            selected: false,
            model: "Presence in volume".into(),
        };
        assert_eq!(row_caption(&row), "Occurrence Presence sensor 1");
        assert_eq!(
            row_model(&row),
            "Presence sensor 1 selects Presence in volume"
        );
        let choice = Choice {
            name: "Timed trigger".into(),
            revision: "r".into(),
            version: 1,
            selected: false,
            refused: None,
        };
        assert_eq!(choice_caption(&choice), "Use Timed trigger");
        assert_eq!(
            choice_caption(&Choice {
                selected: true,
                ..choice
            }),
            "Selected model Timed trigger"
        );
        let p = Parameter {
            name: "range".into(),
            unit: "m".into(),
            value: "2.5".into(),
            range: "0.1 to 10".into(),
        };
        assert_eq!(parameter_label(&p), "range (m), 0.1 to 10");
        assert_eq!(
            reopened(2),
            "Reopened the sensor devices offline: 2 occurrences kept their behavior models."
        );
    }
}
