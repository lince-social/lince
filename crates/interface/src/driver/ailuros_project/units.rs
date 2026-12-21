//! The **Physical units** editor (01): which serialized unit is installed at the selected
//! placement, and its history.
//!
//! A design revision, a placement and a physical unit stay apart here as they do in the scene:
//! the selection names a placement (`Select placement` by its number in the design, `Select
//! copy`, or a placement chosen in any view), and the unit is typed by its serial.
//! The observed exchange in [`service`] requires power off, removal, fitting, fresh identification
//! and an explicit return. A new placement and new serial can record an initial installation.
//! `Calibrate installation` records the measured pose of the fitted unit, which belongs to that
//! installation. `Record wear` and `Record rating` add readings to the current unit. Each is one guarded scene
//! edit through [`apply_edit`](super::apply_edit), answered by `lince_ailuros_project::units`,
//! and saved in `assembly/scene.json`. A unit installed in two places at once is refused by the
//! design itself.
//!
//! `At instant` is the count an interval and a reading are stamped with; left blank it is now, in
//! Unix seconds.

mod service;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lince_ailuros_project::Error;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::scene::parse_decimal;
use lince_ailuros_project::session::Edit;
use lince_ailuros_project::units;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_scene::doc::{Coordinate, DocOp, Document, Pose};
use lince_scene::ids::SlotId;

use super::{Castle, NO_PROJECT, Shared, apply_edit, caption, group};

/// The editor: the selected placement's unit and history, and the installation commands.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Physical units");
    {
        let v = view.clone();
        look::status(w, section, "Design placements", move |w| placements_text(w, &v));
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Placement number");
    let number = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(70.)),
        "Placement number",
        "",
        6,
    );
    {
        let v = view.clone();
        look::button(w, row, "Select placement", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = look::field_text(w, number);
            let chosen = text.trim().parse::<usize>().ok().filter(|n| *n >= 1);
            let slot = chosen.and_then(|n| {
                let session = shared.session.borrow();
                session.scene().placements.keys().nth(n - 1).copied()
            });
            let said = match (chosen, slot) {
                (Some(n), Some(slot)) => select(w, &shared, n, slot),
                (Some(n), None) => format!(
                    "The design has {} placement(s); there is no placement {n}.",
                    shared.session.borrow().scene().placements.len()
                ),
                (None, _) => format!("Placement number: {text} is not a number counted from 1."),
            };
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Installed unit", move |w| installed_text(w, &v));
    }
    {
        let v = view.clone();
        look::status(w, section, "Unit history", move |w| history_text(w, &v));
    }
    let row = look::wrap_row(w, section);
    let [serial, instant] = [("Unit serial", 32usize), ("At instant", 20)].map(|(name, max)| {
        let column = look::column(w, row, 2.);
        caption(w, column, name);
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(130.)),
            name,
            "",
            max,
        )
    });
    service::controls(w, section, view, serial, instant);
    let row = look::wrap_row(w, section);
    let pose = ["Calibrated x (m)", "Calibrated y (m)", "Calibrated z (m)"].map(|name| {
        let column = look::column(w, row, 2.);
        caption(w, column, name);
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(100.)),
            name,
            "",
            24,
        )
    });
    {
        let v = view.clone();
        look::button(w, row, "Calibrate installation", move |w| {
            let typed = pose.map(|field| look::field_text(w, field));
            run(w, &v, "Calibrate installation", |doc, slot| {
                let mut metres = [Coordinate::binary(0.0); 3];
                for (axis, text) in typed.iter().enumerate() {
                    let decimal = parse_decimal(text.trim())
                        .ok_or_else(|| format!("{text:?} is not a length in metres"))?;
                    metres[axis] = Coordinate::typed(decimal);
                }
                units::calibrate(doc, slot, Pose::at(metres)).map_err(words)
            });
        });
    }
    let field = |w: &mut World, row, (name, initial, max): (&str, &str, usize)| {
        let column = look::column(w, row, 2.);
        caption(w, column, name);
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(120.)),
            name,
            initial,
            max,
        )
    };
    let row = look::wrap_row(w, section);
    let [quantity, value, symbol] = [
        ("Wear quantity", "", 64usize),
        ("Wear value", "", 24),
        ("Wear symbol", "", 16),
    ]
    .map(|entry| field(w, row, entry));
    {
        let v = view.clone();
        look::button(w, row, "Record wear", move |w| {
            let [quantity, value, symbol, at] =
                [quantity, value, symbol, instant].map(|field| look::field_text(w, field));
            run(w, &v, "Record wear", |doc, slot| {
                let reading = parse_decimal(value.trim())
                    .ok_or_else(|| format!("{value:?} is not an exact reading"))?;
                units::record_wear(doc, slot, &quantity, reading, &symbol, when(&at)?)
                    .map_err(words)
            });
        });
    }
    let row = look::wrap_row(w, section);
    let [quantity, value, symbol, source] = [
        ("Rating quantity", "", 64usize),
        ("Rating value", "", 24),
        ("Rating unit", "", 16),
        ("Rating instrument", "", 128),
    ]
    .map(|entry| field(w, row, entry));
    {
        let v = view.clone();
        look::button(w, row, "Record rating", move |w| {
            let [quantity, value, symbol, source, at] =
                [quantity, value, symbol, source, instant].map(|field| look::field_text(w, field));
            run(w, &v, "Record rating", |doc, slot| {
                let reading = parse_decimal(value.trim())
                    .ok_or_else(|| format!("{value:?} is not an exact reading"))?;
                units::record_rating(doc, slot, &quantity, reading, &symbol, &source, when(&at)?)
                    .map_err(words)
            });
        });
    }
}

/// Answers `command` for the selected placement and applies its ops as one guarded scene edit,
/// or says why nothing was done.
fn run(
    w: &mut World,
    view: &Rc<Castle>,
    command: &str,
    ops: impl FnOnce(&Document, SlotId) -> Result<Vec<DocOp>, String>,
) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let Some(slot) = selected_placement(&shared) else {
        return view.say(
            w,
            format!(
                "{command}: select a placement first (Select copy, or a placement in any view); \
                 a unit is installed at a placement, not at a design"
            ),
        );
    };
    let answered = ops(shared.session.borrow().scene(), slot);
    match answered {
        Ok(ops) => apply_edit(w, view, &shared, command, Edit::Scene(ops)),
        Err(why) => view.say(w, format!("{command} was refused: {why}")),
    }
}

/// Selects placement `slot`, number `n` of the design, for every view of the session.
fn select(w: &mut World, shared: &Rc<Shared>, n: usize, slot: SlotId) -> String {
    let object = ObjectRef::new(
        shared.project.clone(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Placement(slot),
    );
    match object {
        Ok(object) => {
            shared.select(w, Some(object));
            format!("Selected placement {n} of the design.")
        }
        Err(e) => words(e),
    }
}

/// A refusal in the builder's words, without the error's own prefix.
fn words(e: Error) -> String {
    match e {
        Error::Refused(why) => why,
        other => other.to_string(),
    }
}

/// The placement the shared selection names, if it names one.
fn selected_placement(shared: &Shared) -> Option<SlotId> {
    match shared.selected()?.key {
        ObjectKey::Placement(slot) => Some(slot),
        _ => None,
    }
}

/// The instant typed, or now in Unix seconds when the field is blank.
pub(super) fn when(typed: &str) -> Result<u64, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .map_err(|_| "this machine's clock is before 1970".to_owned());
    }
    typed
        .parse::<u64>()
        .map_err(|_| format!("{typed:?} is not an instant: a whole number of seconds"))
}

/// How many placements the design holds, of how many design revisions, and how many hold a unit
/// now: the three things this editor keeps apart.
fn placements_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let session = shared.session.borrow();
    let doc = session.scene();
    Arc::from(format!(
        "{} placement(s) of {} design revision(s) · {} with a unit installed now",
        doc.placements.len(),
        doc.definitions.len(),
        doc.placements
            .values()
            .filter(|p| p.installed().is_some())
            .count()
    ))
}

fn installed_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(slot) = selected_placement(&shared) else {
        return Arc::from("no placement selected");
    };
    let session = shared.session.borrow();
    let Some(placement) = session.scene().placements.get(&slot) else {
        return Arc::from(format!("placement {slot} is not in the design"));
    };
    let design = session
        .scene()
        .definitions
        .get(&placement.definition)
        .map_or_else(|| "?".to_owned(), |d| d.name.to_string());
    Arc::from(match placement.installed() {
        Some(now) => format!(
            "{} since {} at placement {slot} of {design}",
            now.unit, now.from
        ),
        None => format!("no unit installed at placement {slot} of {design}"),
    })
}

/// Every unit that stood at the selected placement, each with its whole history wherever it
/// went, including intervals, calibrations, wear and measured ratings.
fn history_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(slot) = selected_placement(&shared) else {
        return Arc::from("no placement selected");
    };
    let session = shared.session.borrow();
    let doc = session.scene();
    let Some(placement) = doc.placements.get(&slot) else {
        return Arc::from("none");
    };
    let mut serials: Vec<&str> = placement
        .service
        .earlier
        .iter()
        .chain(&placement.installation)
        .map(|i| &*i.unit)
        .collect();
    serials.sort_unstable();
    serials.dedup();
    let lines: Vec<String> = serials
        .into_iter()
        .flat_map(|serial| units::describe(doc, serial))
        .collect();
    Arc::from(if lines.is_empty() {
        "no unit has stood here".to_owned()
    } else {
        lines.join("; ")
    })
}
