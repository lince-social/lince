//! **Preview replacement**, **Adopt replacement** and **Restore previous configuration** at the
//! selected occurrence (02, "Replace one part"), beside **Try replacement**.
//!
//! `Preview replacement` takes the selected occurrence, the `Candidate` placement and, when one is
//! typed, the `Through adapter` placement, with the `Contact mapping` as typed (`SENSE=OUT;
//! EN=-`: a port of the replaced design onto a port of the candidate, or `-` to release it), and
//! shows in `Replacement preview`, together, what detaching the occurrence and fitting the
//! candidate changes in the assembly, the wiring, the software, the calibration and the service
//! steps ([`lince_ailuros_project::replacement::preview`]). Nothing changes. `Replacement
//! adoption` says whether it can be adopted, or why not: a violated condition, or a split or
//! reassigned contact that waits for its explicit mapping.
//!
//! `Adopt replacement` publishes it as one guarded edit and selects the candidate, now fitted.
//! The replaced occurrence stays in the design, plugged into nothing, and `Previous
//! configurations` lists each one kept. `Restore previous configuration`, at the selected fitted
//! candidate, puts back the configuration it replaced, as one guarded edit.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::connectors::{self, Connectors};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::replacement::{self, Preview};
use lince_ailuros_project::session::Session;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::ids::SlotId;

use super::super::{Castle, NO_PROJECT, apply_edit, placements};
use super::{field, selected, words};

/// What `Preview replacement` previewed: the replaced placement, the candidate, the adapter and
/// the mapping as typed.
#[derive(Clone, PartialEq)]
struct Planned {
    replaces: SlotId,
    candidate: SlotId,
    through: Option<SlotId>,
    mapping: String,
}

/// The mapping field, the three buttons and what they show.
pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    candidate: NodeIdx,
    through: NodeIdx,
) {
    let planned: Signal<Option<Planned>> = w.signal(None);
    let row = look::wrap_row(w, section);
    let mapping = field(w, row, "Contact mapping", 260., 1024);
    {
        let v = view.clone();
        look::button(w, row, "Preview replacement", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, candidate).trim().to_owned();
            let typed_through = look::field_text(w, through).trim().to_owned();
            let typed_mapping = look::field_text(w, mapping).trim().to_owned();
            let plan = {
                let session = shared.session.borrow();
                let doc = session.scene();
                let replaces = selected(&shared).ok_or_else(|| {
                    "select the occurrence to replace, then name the candidate".to_owned()
                });
                let adapter = if typed_through.is_empty() {
                    Ok(None)
                } else {
                    placements::find(doc, &typed_through).map(Some)
                };
                replaces.and_then(|replaces| {
                    let planned = Planned {
                        replaces,
                        candidate: placements::find(doc, &typed)?,
                        through: adapter?,
                        mapping: typed_mapping,
                    };
                    run(&session, &planned).map(|_| planned)
                })
            };
            match plan {
                Ok(plan) => {
                    w.set(planned, Some(plan));
                    v.say(
                        w,
                        "Preview replacement: nothing changed; every area it would change is listed.",
                    );
                }
                Err(why) => {
                    w.set(planned, None);
                    v.say(w, format!("Preview replacement was refused: {why}"));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Adopt replacement", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(plan) = w.get(planned) else {
                return v.say(w, "Adopt replacement: preview the replacement first.");
            };
            let edit = run(&shared.session.borrow(), &plan)
                .and_then(|preview| preview.adopt().map_err(words));
            let edit = match edit {
                Ok(edit) => edit,
                Err(why) => return v.say(w, format!("Adopt replacement was refused: {why}")),
            };
            apply_edit(w, &v, &shared, "Adopt replacement", edit);
            let adopted = Connectors::read_or_empty(
                shared.session.borrow().bytes_of(connectors::PATH),
            )
            .is_ok_and(|set| {
                set.replacement_of(plan.candidate)
                    .is_some_and(|r| r.replaced == plan.replaces)
            });
            if adopted {
                w.set(planned, None);
                let fitted = ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Assembly,
                    ObjectKey::Placement(plan.candidate),
                );
                if let Ok(fitted) = fitted {
                    shared.select(w, Some(fitted));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Restore previous configuration", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(fitted) = selected(&shared) else {
                return v.say(
                    w,
                    "Restore previous configuration: select the candidate a replacement fitted.",
                );
            };
            let edit = {
                let session = shared.session.borrow();
                let doc = session.scene();
                replacement::restore(&session, fitted, &|slot: SlotId| {
                    placements::name_of(doc, slot)
                })
            };
            match edit {
                Ok(edit) => apply_edit(w, &v, &shared, "Restore previous configuration", edit),
                Err(e) => v.say(
                    w,
                    format!("Restore previous configuration was refused: {}", words(e)),
                ),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Replacement preview", move |w| {
            preview_text(w, &v, planned, false)
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Replacement adoption", move |w| {
            preview_text(w, &v, planned, true)
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Previous configurations", move |w| kept_text(w, &v));
    }
}

/// The preview of `plan` on the session as it stands.
fn run(session: &Session, plan: &Planned) -> Result<Preview, String> {
    let doc = session.scene();
    let mapping = replacement::parse_mapping(&plan.mapping).map_err(words)?;
    replacement::preview(
        session,
        plan.replaces,
        plan.candidate,
        plan.through,
        &mapping,
        &|slot: SlotId| placements::name_of(doc, slot),
    )
    .map_err(words)
}

/// The five areas together, or whether it can be adopted.
fn preview_text(
    w: &mut World,
    view: &Rc<Castle>,
    planned: Signal<Option<Planned>>,
    adoption: bool,
) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(plan) = w.get(planned) else {
        return Arc::from("no replacement previewed");
    };
    let session = shared.session.borrow();
    let preview = match run(&session, &plan) {
        Ok(preview) => preview,
        Err(why) => return Arc::from(why),
    };
    if adoption {
        return Arc::from(if preview.blocking.is_empty() {
            format!(
                "can be adopted as one edit of {}",
                preview.sources.join(", ")
            )
        } else {
            format!("cannot be adopted yet: {}", preview.blocking.join("; "))
        });
    }
    let doc = session.scene();
    let areas: Vec<String> = preview
        .areas()
        .iter()
        .map(|(area, lines)| format!("{area}: {}", lines.join("; ")))
        .collect();
    Arc::from(format!(
        "{} in place of {} · {}",
        placements::name_of(doc, plan.candidate),
        placements::name_of(doc, plan.replaces),
        areas.join(" · ")
    ))
}

/// Every replacement kept in the project, each one's previous configuration restorable.
fn kept_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let session = shared.session.borrow();
    let doc = session.scene();
    let set = match Connectors::read_or_empty(session.bytes_of(connectors::PATH)) {
        Ok(set) => set,
        Err(e) => return Arc::from(words(e)),
    };
    if set.replacements.is_empty() {
        return Arc::from("none kept");
    }
    let name = |slot: SlotId| placements::name_of(doc, slot);
    let lines: Vec<String> = set
        .replacements
        .iter()
        .map(|r| {
            format!(
                "{} replaced {}{}{}: restore at {} to plug {} back in",
                name(r.candidate),
                name(r.replaced),
                r.through
                    .map_or_else(String::new, |slot| format!(" through {}", name(slot))),
                r.key
                    .as_ref()
                    .map_or_else(String::new, |key| format!(" as {key}")),
                name(r.candidate),
                name(r.replaced)
            )
        })
        .collect();
    Arc::from(lines.join("; "))
}
