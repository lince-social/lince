//! The **Requirements** editor (01): attach a requirement with its unit, operating conditions,
//! tolerance, verification method and evidence; trace it to parts, analyses, drawings and
//! trials; follow it both ways; and read its unknowns and conflicts before a build is accepted.
//!
//! `Attach requirement` adds one from the typed fields (`Bound`: `≤ 2`, `≥ 3`, `5 ± 0.25` or
//! `5 -0.1 +0.25`; `Conditions`: `supply 4.5..5.5 V; ambient 0..40 °C`; `Method`: analysis,
//! simulation, inspection or test). `Trace` and `Untrace` link the requirement named in
//! `Requirement id` to the `Traced object`: a package path, an object reference's text, or,
//! left blank, the current selection. `Attach evidence` records a measurement (`1.9..2.1`,
//! `2.0 ± 0.1` or one value) read from a package member. Each is one guarded edit through
//! [`apply_edit`](super::apply_edit), answered by `lince_ailuros_project::requirements` and
//! saved in `requirements/requirements.json`.
//!
//! The statuses read the open revision: every requirement and what it reaches (forward), the
//! requirements that reach the selection (backward), and the review a build is accepted with.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::requirements::{
    self, Bound, Change, Condition, Evidence, Requirement, Trace, TraceKind,
};
use lince_ailuros_project::session::Edit;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, NO_PROJECT, Shared, apply_edit, caption, group};

/// One labelled input under `row`.
fn input(w: &mut World, row: NodeIdx, name: &str, width: f32, max: usize) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        "",
        max,
    )
}

/// The editor: the fields, the four commands and the three statuses.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Requirements");
    let row = look::wrap_row(w, section);
    let id = input(w, row, "Requirement id", 90., 32);
    let statement = input(w, row, "Statement", 260., 240);
    let row = look::wrap_row(w, section);
    let quantity = input(w, row, "Quantity", 140., 64);
    let unit = input(w, row, "Unit", 60., 16);
    let bound = input(w, row, "Bound", 120., 48);
    let conditions = input(w, row, "Conditions", 240., 240);
    let method = input(w, row, "Method", 100., 16);
    {
        let v = view.clone();
        look::button(w, row, "Attach requirement", move |w| {
            let [id, statement, quantity, unit, bound, conditions, method] =
                [id, statement, quantity, unit, bound, conditions, method]
                    .map(|field| look::field_text(w, field));
            let typed = (|| -> Result<Requirement, String> {
                Ok(Requirement {
                    id: id.trim().to_owned(),
                    statement: statement.trim().to_owned(),
                    quantity: quantity.trim().to_owned(),
                    unit: unit.trim().to_owned(),
                    bound: Bound::parse(&bound)?,
                    conditions: Condition::parse_list(&conditions)?,
                    method: requirements::method(&method)?,
                    evidence: Vec::new(),
                    traces: Vec::new(),
                })
            })();
            run(w, &v, "Attach requirement", typed.map(Change::Add));
        });
    }
    super::studies::records::section(w, section, view, "Inspect requirement evidence", move |w,body,v| {
        super::studies::records::show(w,body,v,"Requirement evidence",move |w,s| {
            let key = look::field_text(w,id);
            let set = s.requirements().map_err(|e|e.to_string())?;
            let r = set.get(key.trim()).ok_or("Choose a requirement id above.")?;
            Ok(lince_ailuros_project::acceptance::campaign::dossier::trace(s,r))
        });
    });
    let row = look::wrap_row(w, section);
    let kind = input(w, row, "Trace kind", 90., 16);
    let object = input(w, row, "Traced object", 260., 400);
    for (command, remove) in [("Trace", false), ("Untrace", true)] {
        let v = view.clone();
        look::button(w, row, command, move |w| {
            let [requirement, kind, object] = [id, kind, object].map(|f| look::field_text(w, f));
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let change = traced(&shared, &kind, &object).map(|trace| {
                let requirement = requirement.trim().to_owned();
                if remove {
                    Change::Untrace { requirement, trace }
                } else {
                    Change::Trace { requirement, trace }
                }
            });
            run(w, &v, command, change);
        });
    }
    let row = look::wrap_row(w, section);
    let member = input(w, row, "Evidence member", 220., 400);
    let measured = input(w, row, "Measured", 120., 64);
    let evidence_unit = input(w, row, "Evidence unit", 60., 16);
    {
        let v = view.clone();
        look::button(w, row, "Attach evidence", move |w| {
            let [requirement, member, measured, evidence_unit] =
                [id, member, measured, evidence_unit].map(|f| look::field_text(w, f));
            let change = Evidence::measured(&member, &measured, &evidence_unit).map(|evidence| {
                Change::Attach {
                    requirement: requirement.trim().to_owned(),
                    evidence,
                }
            });
            run(w, &v, "Attach evidence", change);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Requirement traces", move |w| {
            read(w, &v, |shared| forward_text(shared))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Selection requirements", move |w| {
            read(w, &v, |shared| backward_text(shared))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Build review", move |w| {
            read(w, &v, |shared| {
                let session = shared.session.borrow();
                match session.requirement_review() {
                    Ok(review) if review.accepts() => format!("acceptable · {review}"),
                    Ok(review) => format!("not acceptable · {review}"),
                    Err(e) => format!("the requirements do not read: {e}"),
                }
            })
        });
    }
}

/// A status over the open project, re-read on every turn.
fn read(w: &mut World, view: &Rc<Castle>, text: impl Fn(&Shared) -> String) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    Arc::from(text(shared.as_ref()))
}

/// Applies `change` as one guarded edit, or says why nothing was done.
fn run(w: &mut World, view: &Rc<Castle>, command: &str, change: Result<Change, String>) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    match change {
        Ok(change) => apply_edit(w, view, &shared, command, Edit::Requirement(change)),
        Err(why) => view.say(w, format!("{command} was refused: {why}")),
    }
}

/// The trace a builder typed: its kind, and the object as a package path, an object reference's
/// text or, blank, the selection.
fn traced(shared: &Shared, kind: &str, object: &str) -> Result<Trace, String> {
    let kind = TraceKind::from_word(kind)
        .ok_or_else(|| format!("{kind:?} is not part, analysis, drawing or trial"))?;
    let object = object.trim();
    let object = if object.is_empty() {
        shared
            .selected()
            .ok_or("nothing is selected and no object was typed")?
    } else if let Ok(reference) = ObjectRef::from_text(object) {
        reference
    } else {
        ObjectRef::source(&shared.project, object).map_err(|e| e.to_string())?
    };
    Ok(Trace { kind, object })
}

/// Every requirement and what it reaches.
fn forward_text(shared: &Shared) -> String {
    let session = shared.session.borrow();
    let set = match session.requirements() {
        Ok(set) => set,
        Err(e) => return format!("the requirements do not read: {e}"),
    };
    if set.requirements.is_empty() {
        return "no requirement yet".to_owned();
    }
    set.requirements
        .iter()
        .map(|r| {
            let reaches = set
                .forward(&r.id)
                .unwrap_or_default()
                .iter()
                .map(|(kind, object)| format!("{} {}", kind.word(), object.label()))
                .collect::<Vec<_>>();
            let reaches = if reaches.is_empty() {
                "nothing yet".to_owned()
            } else {
                reaches.join(", ")
            };
            format!("{} → {reaches} · {} evidence", r.line(), r.evidence.len())
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The requirements that reach the selection.
fn backward_text(shared: &Shared) -> String {
    let Some(selected) = shared.selected() else {
        return "nothing selected".to_owned();
    };
    let session = shared.session.borrow();
    let set = match session.requirements() {
        Ok(set) => set,
        Err(e) => return format!("the requirements do not read: {e}"),
    };
    let reached = set.backward(&selected);
    if reached.is_empty() {
        return format!("{} is required by nothing", selected.label());
    }
    format!(
        "{} is required by {}",
        selected.label(),
        reached
            .iter()
            .map(|(r, kind)| format!("{} (as its {})", r.id, kind.word()))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
