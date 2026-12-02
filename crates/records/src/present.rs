//! A Record view's presentation (RV59, RV69): "Change presentation…" re-presents the card as
//! "Title Sand", "Text Sand", "Description Castle", "Task Castle" or "Record Castle";
//! "Undo presentation" goes back, 20 steps at most (the old `protein_area/presentation.rs`).
//!
//! - **Its data**: the Record's cells, for the preview and the comparison.
//! - **Its view state** ([`Presenting`], kept per item apart from the rows): the presentation
//!   applied (`None`: the Record card's own shape), the presentations "Undo presentation" goes
//!   back to, and the session of "Change presentation" while it is open.
//! - **Its rows**: the old panel — "Change presentation" (20 px), the "Present as" dropdown, what
//!   matches, what is missing and what is extra, "Extra fields: …", the local edits, "Preview" with
//!   the Record's preview, the note, the message, "Cancel" and "Apply presentation".
//! - **Its handlers**: choosing, toggling and applying change the view state; the card shows the
//!   presentation applied at once ([`crate::view`]), and the Program saves it with the view.
//!
//! The old panel opened in the edit panel's Customization page; here it opens inside the card,
//! under "Record actions" (see the plan's review list).

use crate::kit;
use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::dropdown::{dropdown, DropdownDef};
use std::cell::RefCell;
use std::sync::Arc;

/// The Record properties a presentation can show, in the property picker's order, with their
/// titles (the old `record_schema::FIELDS`, the editable ones: the old "Record Castle").
pub const FIELDS: [(&str, &str); 12] = [
    ("head", "Title"),
    ("body", "Description"),
    ("slug", "Slug"),
    ("quantity", "Quantity"),
    ("assertions", "Assertions"),
    ("assignees", "Assignees"),
    ("start_date", "Start"),
    ("due_date", "Due"),
    ("estimate_min", "Estimate (minutes)"),
    ("work_logs", "Work logs"),
    ("work_timer", "Work timer"),
    ("threads", "Threads and messages"),
];

/// "Undo presentation" goes back at most this many presentations (the old history of 20).
pub const HISTORY: usize = 20;
pub const OPEN: &str = "Change presentation…";
pub const UNDO: &str = "Undo presentation";
pub const HEADING: &str = "Change presentation";
pub const PRESENT_AS: &str = "Present as";
pub const APPLY: &str = "Apply presentation";
pub const CANCEL: &str = "Cancel";
pub const NOTE: &str = "Hiding fields changes their presentation. Their Record data and local edits are kept. Undo restores the previous presentation.";
pub const NO_FIELD: &str = "Choose at least one field. Local values may contain at most 4096 characters.";
pub const NO_VALUE: &str = "No value in this Protein";

/// A presentation: its name, whether it is a Sand (its fields without captions) or a Castle
/// (each under its caption), and the properties it shows, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presented {
    pub name: Arc<str>,
    pub sand: bool,
    pub fields: Vec<&'static str>,
}

impl Presented {
    fn of(name: &str, sand: bool, fields: &[&str]) -> Presented {
        Presented { name: name.into(), sand, fields: fields.iter().filter_map(|f| key(f)).collect() }
    }

    /// As the Program saves it with the view: the name, "sand" or "castle", the fields, one a
    /// line.
    pub fn to_text(&self) -> String {
        format!("{}\n{}\n{}", self.name, if self.sand { "sand" } else { "castle" }, self.fields.join(","))
    }

    /// What [`Presented::to_text`] saved; `None` for anything else (a name with control
    /// characters, an unknown or repeated field, no field, more than 32).
    pub fn from_text(s: &str) -> Option<Presented> {
        let mut lines = s.split('\n');
        let (name, layout, fields) = (lines.next()?, lines.next()?, lines.next()?);
        if lines.next().is_some() || name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return None;
        }
        let sand = match layout {
            "sand" => true,
            "castle" => false,
            _ => return None,
        };
        let mut keys: Vec<&'static str> = Vec::new();
        for f in fields.split(',') {
            let k = key(f)?;
            if keys.contains(&k) {
                return None;
            }
            keys.push(k);
        }
        (!keys.is_empty() && keys.len() <= 32).then(|| Presented { name: name.into(), sand, fields: keys })
    }
}

/// The catalogue's own key for `f`.
fn key(f: &str) -> Option<&'static str> {
    FIELDS.iter().find(|(k, _)| *k == f).map(|(k, _)| *k)
}

/// A property's title.
pub fn title(f: &str) -> &'static str {
    FIELDS.iter().find(|(k, _)| *k == f).map_or("", |(_, t)| *t)
}

/// What "Present as" offers (the old templates; captions on a Castle, none on a Sand).
pub fn presets() -> Vec<Presented> {
    let all: Vec<&str> = FIELDS.iter().map(|(k, _)| *k).collect();
    vec![
        Presented::of("Title Sand", true, &["head"]),
        Presented::of("Text Sand", true, &["body"]),
        Presented::of("Description Castle", false, &["head", "body"]),
        Presented::of("Task Castle", false, &["head", "body", "quantity", "assignees", "start_date", "due_date", "estimate_min"]),
        Presented::of("Record Castle", false, &all),
    ]
}

/// The fields `target` has that `observed` has, the ones it lacks, and those of `observed` it
/// leaves out (the old `presentation::compare`).
pub fn compare(observed: &[&'static str], target: &[&'static str]) -> (Vec<&'static str>, Vec<&'static str>, Vec<&'static str>) {
    let matching = target.iter().copied().filter(|f| observed.contains(f)).collect();
    let missing = target.iter().copied().filter(|f| !observed.contains(f)).collect();
    let extra = observed.iter().copied().filter(|f| !target.contains(f)).collect();
    (matching, missing, extra)
}

/// "Change presentation" while it is open: the presentation chosen, whether the card's other
/// fields are added to it, and what the last "Apply" said.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub target: Presented,
    pub keep_extra: bool,
    pub message: Arc<str>,
}

/// What one Record view keeps of its presentation, apart from its rows.
pub struct Presenting {
    /// The presentation applied; `None`: the Record card's own shape.
    pub presented: Signal<Option<Presented>>,
    /// What "Undo presentation" goes back to, oldest first, and how many.
    history: RefCell<Vec<Option<Presented>>>,
    pub undoable: Signal<u32>,
    pub session: Signal<Option<Session>>,
}

impl Presenting {
    pub fn new(w: &mut World, saved: Option<Presented>) -> Presenting {
        Presenting { presented: w.signal(saved), history: RefCell::default(), undoable: w.signal(0), session: w.signal(None) }
    }

    /// "Change presentation…": the panel opens on the presentation applied, else on a
    /// "Record Castle" of the card's fields.
    pub fn open(&self, w: &mut World) {
        let target = w.peek(self.presented).flatten().unwrap_or_else(|| Presented { name: "Record Castle".into(), sand: false, fields: observed(w) });
        w.set(self.session, Some(Session { target, keep_extra: false, message: "".into() }));
    }

    /// Applies `p`; the presentation before is kept for "Undo presentation".
    fn apply(&self, w: &mut World, p: Presented) {
        let before = w.peek(self.presented).flatten();
        {
            let mut h = self.history.borrow_mut();
            if h.len() == HISTORY {
                h.remove(0);
            }
            h.push(before);
        }
        w.set(self.undoable, self.history.borrow().len() as u32);
        w.set(self.presented, Some(p));
    }

    /// "Undo presentation": the presentation before the last one applied; nothing when there is
    /// none.
    pub fn undo(&self, w: &mut World) {
        let Some(before) = self.history.borrow_mut().pop() else { return };
        w.set(self.undoable, self.history.borrow().len() as u32);
        w.set(self.presented, before);
    }
}

/// The fields a Record card shows: every property of the catalogue its view can show.
pub fn observed(w: &World) -> Vec<&'static str> {
    FIELDS.iter().map(|(k, _)| *k).filter(|k| crate::view::shows_field(w, k)).collect()
}

/// What applying the session gives: the chosen fields the card has, and its other fields too
/// when "Extra fields: add to the result".
fn result(s: &Session, observed: &[&'static str]) -> Presented {
    let (matching, _, extra) = compare(observed, &s.target.fields);
    let mut p = Presented { fields: matching, ..s.target.clone() };
    if s.keep_extra {
        p.fields.extend(extra);
    }
    p
}

/// "None", or the fields' keys joined by ", " (the old caption).
fn listed(fields: &[&str]) -> String {
    if fields.is_empty() { "None".into() } else { fields.join(", ") }
}

/// A label in the card's text colour, named by its text.
fn said(w: &mut World, parent: NodeIdx, size: f32, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(size, kit::SAND_INK), s);
    w.semantics(n, Semantics { role: Role::Label, name: Some(s.into()), ..Default::default() });
    n
}

/// The panel of "Change presentation" under `parent`, while its session is open: built again
/// whenever the session changes.
pub fn panel(w: &mut World, parent: NodeIdx, record: RecordId, p: std::rc::Rc<Presenting>) {
    let holder = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
    let session = p.session;
    w.effect(move |w| {
        let Some(s) = w.get(session) else { return };
        let p = p.clone();
        w.untrack(|w| build(w, holder, record, &s, p));
    });
}

fn build(w: &mut World, col: NodeIdx, record: RecordId, s: &Session, p: std::rc::Rc<Presenting>) {
    let session = p.session;
    said(w, col, 20.0, HEADING);
    // "Present as": the templates, the one chosen shown.
    let chosen = s.target.name.clone();
    dropdown(
        w,
        col,
        DropdownDef { name: PRESENT_AS, placeholder: PRESENT_AS },
        |_| presets().into_iter().map(|p| p.name).collect(),
        move |_| presets().iter().position(|p| p.name == chosen),
        move |w, i| {
            let Some(target) = presets().into_iter().nth(i) else { return };
            if let Some(mut s) = w.peek(session).flatten() {
                s.target = target;
                s.message = "".into();
                w.set(session, Some(s));
            }
        },
    );
    let observed = observed(w);
    let (matching, missing, extra) = compare(&observed, &s.target.fields);
    said(w, col, 14.0, &format!("Matching: {}", listed(&matching)));
    said(w, col, 14.0, &format!("Missing from this presentation: {}", listed(&missing)));
    said(w, col, 14.0, &format!("Extra fields: {}", listed(&extra)));
    if !extra.is_empty() {
        let keep = s.keep_extra;
        kit::boxed_button(w, col, if keep { "Extra fields: add to the result" } else { "Extra fields: hide from the result" }, move |w| {
            if let Some(mut s) = w.peek(session).flatten() {
                s.keep_extra = !keep;
                s.message = "".into();
                w.set(session, Some(s));
            }
        });
    }
    let result = result(s, &observed);
    // The Record's texts not saved yet: shown or hidden by the result, never lost.
    let unsaved: Vec<&'static str> = observed
        .iter()
        .copied()
        .filter(|f| w.schema.id(f).is_some_and(|id| w.save_status(record, id) != lince_content::text::session::SaveStatus::Clean))
        .collect();
    said(w, col, 13.0, &format!("{} local edits. Field editors and their history stay available. Record saving continues normally.", unsaved.len()));
    for f in unsaved.iter().take(32) {
        let effect = if result.fields.contains(f) { "shown" } else { "hidden; draft retained" };
        let text: String = value(w, record, f).chars().take(160).collect();
        said(w, col, 12.0, &format!("{record} · {f} · {effect}: {text}"));
    }
    said(w, col, 18.0, "Preview");
    // The Record as the result shows it: each field "key: value", the title 20 px, on the
    // panel's surface, square, 8 px inside.
    let card = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0), Visual { fill: kit::SURFACE, ..Visual::NONE });
    for f in &result.fields {
        let v = value(w, record, f);
        let v = if v.is_empty() { NO_VALUE.to_string() } else { v.chars().take(256).collect() };
        said(w, card, if *f == "head" { 20.0 } else { 14.0 }, &format!("{f}: {v}"));
    }
    said(w, col, 12.0, NOTE);
    if !s.message.is_empty() {
        said(w, col, 14.0, &s.message);
    }
    let buttons = w.node(col, NodeKind::Box, LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(8.0, 6.0), Visual::NONE);
    kit::boxed_button(w, buttons, CANCEL, move |w| w.set(session, None));
    let p2 = p.clone();
    kit::boxed_button(w, buttons, APPLY, move |w| {
        let Some(mut s) = w.peek(session).flatten() else { return };
        let r = self::result(&s, &self::observed(w));
        if r.fields.is_empty() {
            s.message = NO_FIELD.into();
            w.set(session, Some(s));
            return;
        }
        w.set(session, None);
        if w.peek(p2.presented).flatten().as_ref() != Some(&r) {
            p2.apply(w, r);
        }
    });
}

/// A field's value as text (the old preview's `display_ref`); empty for no value or an empty list
/// (the old row's null).
fn value(w: &mut World, record: RecordId, f: &str) -> String {
    let v = w.schema.id(f).map(|id| w.cell(record, id).display().to_string()).unwrap_or_default();
    if matches!(v.trim(), "[]" | "null") { String::new() } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_presentation_saves_and_reads_back() {
        for p in presets() {
            assert_eq!(Presented::from_text(&p.to_text()).as_ref(), Some(&p));
        }
        assert!(Presented::from_text("x\nsand\nhead,head").is_none());
        assert!(Presented::from_text("x\nsand\nnope").is_none());
        assert!(Presented::from_text("x\nother\nhead").is_none());
    }

    #[test]
    fn the_comparison_is_the_old_one() {
        let (m, mi, e) = compare(&["head", "body", "slug"], &["head", "due_date"]);
        assert_eq!((m, mi, e), (vec!["head"], vec!["due_date"], vec!["body", "slug"]));
        let s = Session { target: Presented::of("T", true, &["head", "due_date"]), keep_extra: true, message: "".into() };
        assert_eq!(result(&s, &["head", "body"]).fields, vec!["head", "body"]);
    }
}
