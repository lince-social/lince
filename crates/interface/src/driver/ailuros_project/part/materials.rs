//! The Part group's materials (Ailuros 06, "Start a **Material** from a supplier property, a
//! measurement or a specimen. Assign a revision to a region from 04. Enter units, valid
//! temperature range and uncertainty before accepting a value. Show the effect of a substitute on
//! the selected part and offer to keep the old assignment.").
//!
//! **Start a material.** Type `Material id` and `Material revision`, then each value: `Property
//! name`, `Property value`, `Property unit`, `Property uncertainty`, `Valid from` and `Valid to`
//! (kelvin, or °C), `Value source` (`supplier`, `measured` or `specimen`) and `Value evidence` (the
//! supplier's reference, or the project member holding the measurement or the specimen). `Add
//! property` refuses a value missing its unit, range, uncertainty or evidence, by name; `Material
//! draft` shows what is entered. `Start material` publishes the material in
//! `materials/library.json` ([`library`]) as one guarded edit.
//!
//! **Assign a revision to the open part.** `Assign material` (`<material>@<revision>`) and
//! `Operating temperature`, then `Preview material`: `Material effect` states what the substitute
//! does to the open part — its mass from the part's measured volume, each property old and new —
//! and nothing changes. `Accept material` publishes the assignment; `Keep old material` keeps the
//! assignment the part has. `Part material` shows the open part's revision and mass.
//!
//! **Read by delivery.** [`material_of`] is the one reading of a region's assignment.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::release::MaterialUse;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_specimen::properties::library::{self, Assigned, Change, Library};
use lince_specimen::properties::material::{MaterialRevision, Source};
use lince_world::cad::history::{self as cad, History};

use super::super::{Castle, Shared, caption};
use super::{Editor, current, field, status};

/// What this group holds besides the project's bytes.
struct Materials {
    /// The material being entered, before `Start material`.
    draft: RefCell<Option<MaterialRevision>>,
    /// The previewed assignment: the part, the revision and the document it was previewed on.
    pending: RefCell<Option<(String, Assigned, Option<Vec<u8>>)>>,
    effect: Signal<Arc<str>>,
    draft_text: Signal<Arc<str>>,
}

/// The material and revision assigned to `region` (a part, `mechanical/<part>.json`), as
/// `materials/library.json` holds it now; `None` when it has none or the document does not read.
pub(crate) fn material_of(session: &Session, region: &str) -> Option<MaterialUse> {
    let library = Library::read_or_empty(session.bytes_of(library::PATH)).ok()?;
    let assigned = library.assigned(region)?;
    Some(MaterialUse {
        region: ObjectRef::source(session.project(), region).ok()?,
        material: assigned.material.clone(),
        revision: assigned.revision.clone(),
    })
}

/// A temperature as typed: kelvin (`293.15`, `293.15 K`) or Celsius (`20 °C`, `20 C`).
fn kelvin(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let (number, celsius) = if let Some(n) = t.strip_suffix("°C").or_else(|| t.strip_suffix('C'))
    {
        (n, true)
    } else {
        (t.strip_suffix('K').unwrap_or(t), false)
    };
    let v: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("{text:?} is no temperature: write kelvin, or °C"))?;
    let k = if celsius { v + 273.15 } else { v };
    if !(k.is_finite() && k > 0.) {
        return Err(format!("{text:?} is not above absolute zero"));
    }
    Ok(k)
}

/// The value's source as typed, with its evidence. A measurement or a specimen names the project
/// member that holds it.
fn source(session: &Session, kind: &str, evidence: &str) -> Result<Source, String> {
    let evidence = evidence.trim().to_owned();
    let member = |what: &str| {
        if session.bytes_of(&evidence).is_none() {
            return Err(format!(
                "a {what} value names the project member that holds it in Value evidence, such as \
                 evidence/coupon.csv; {evidence:?} is not one"
            ));
        }
        Ok(())
    };
    match kind.trim() {
        "supplier" => Ok(Source::Supplier {
            reference: evidence,
        }),
        "measured" => {
            member("measured")?;
            Ok(Source::Measured { coupon: evidence })
        }
        "specimen" => {
            member("specimen")?;
            Ok(Source::Specimen { run: evidence })
        }
        other => Err(format!(
            "{other:?} is no source: a value comes from a supplier, is measured or is computed \
             from a specimen (supplier, measured, specimen)"
        )),
    }
}

/// The open part's volume, m³: its closed form, else the solid kernel's record of this revision.
fn volume_m3(session: &Session, path: &str, history: &History) -> Result<f64, String> {
    if let Ok(built) = cad::rebuild(history)
        && built.solid.volume_mm3 > 0.
    {
        return Ok(built.solid.volume_mm3 * 1e-9);
    }
    let record = super::exchange::solid_record(session, path)?;
    Ok(record.mass().0 * 1e-9)
}

fn draft_text(draft: &Option<MaterialRevision>) -> String {
    match draft {
        None => "no material entered".to_owned(),
        Some(m) if m.properties.is_empty() => format!("{} · no property yet", m.identity()),
        Some(m) => format!(
            "{} · {}",
            m.identity(),
            m.properties
                .values()
                .map(|p| format!(
                    "{} {} ± {} {} valid {}–{} K from {} {}",
                    p.name,
                    p.value,
                    p.uncertainty.unwrap_or(f64::NAN),
                    p.unit,
                    p.valid_k.0,
                    p.valid_k.1,
                    p.source.word(),
                    p.source.evidence()
                ))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let m = Rc::new(Materials {
        draft: RefCell::default(),
        pending: RefCell::default(),
        effect: w.signal(Arc::<str>::from("no material previewed")),
        draft_text: w.signal(Arc::<str>::from("no material entered")),
    });

    let row = look::wrap_row(w, section);
    caption(w, row, "Material id");
    let id_field = field(w, row, "Material id", "pa12", 110.);
    caption(w, row, "Material revision");
    let revision_field = field(w, row, "Material revision", "1", 50.);

    let row = look::wrap_row(w, section);
    caption(w, row, "Property name");
    let name_field = field(w, row, "Property name", "density", 130.);
    caption(w, row, "Property value");
    let value_field = field(w, row, "Property value", "", 80.);
    caption(w, row, "Property unit");
    let unit_field = field(w, row, "Property unit", "kg/m3", 70.);
    caption(w, row, "Property uncertainty");
    let uncertainty_field = field(w, row, "Property uncertainty", "", 70.);
    caption(w, row, "Valid from");
    let from_field = field(w, row, "Valid from", "273.15 K", 80.);
    caption(w, row, "Valid to");
    let to_field = field(w, row, "Valid to", "353.15 K", 80.);

    let row = look::wrap_row(w, section);
    caption(w, row, "Value source");
    let source_field = field(w, row, "Value source", "supplier", 80.);
    caption(w, row, "Value evidence");
    let evidence_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Value evidence",
        "",
        512,
    );
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Add property", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let (id, revision) = (text(w, id_field), text(w, revision_field));
            let name = text(w, name_field);
            let (value, unit) = (text(w, value_field), text(w, unit_field));
            let uncertainty = text(w, uncertainty_field);
            let (from, to) = (text(w, from_field), text(w, to_field));
            let (kind, evidence) = (text(w, source_field), text(w, evidence_field));
            let entered = (|| -> Result<MaterialRevision, String> {
                let mut draft = match m.draft.borrow().clone() {
                    Some(d) if d.id == id && d.revision == revision => d,
                    _ => MaterialRevision::new(&id, &revision)?,
                };
                if !library::valid_id(&id) {
                    return Err(format!(
                        "{id:?} is no material id: lower-case letters, digits and dashes"
                    ));
                }
                let value: f64 = value
                    .parse()
                    .map_err(|_| format!("{name}: {value:?} is no number"))?;
                let uncertainty = match uncertainty.trim() {
                    "" => None,
                    u => Some(
                        u.parse::<f64>()
                            .map_err(|_| format!("{name}: the uncertainty {u:?} is no number"))?,
                    ),
                };
                let valid_k = (kelvin(&from)?, kelvin(&to)?);
                let source = source(&shared.session.borrow(), &kind, &evidence)?;
                let p = library::entered(
                    &name,
                    value,
                    &unit,
                    uncertainty,
                    valid_k,
                    source,
                    &revision,
                )?;
                draft.accept(p)?;
                Ok(draft)
            })();
            match entered {
                Ok(draft) => {
                    let said = draft_text(&Some(draft.clone()));
                    *m.draft.borrow_mut() = Some(draft);
                    w.set(m.draft_text, Arc::from(said.as_str()));
                    v.say(w, format!("Entered, not accepted: {said}"));
                }
                Err(why) => v.say(w, format!("Refused: {why}. The value is not entered.")),
            }
        });
    }
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Start material", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(draft) = m.draft.borrow().clone() else {
                return v.say(w, "Refused: enter a property first, then Start material.");
            };
            let what = format!("Start material {}", draft.identity());
            if publish(w, &v, &shared, &what, &Change::Start(draft)) {
                m.draft.borrow_mut().take();
                w.set(m.draft_text, Arc::from("no material entered"));
            }
        });
    }
    {
        let m = m.clone();
        look::button(w, row, "Discard material", move |w| {
            m.draft.borrow_mut().take();
            w.set(m.draft_text, Arc::from("no material entered"));
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Material draft", move |w| w.get(m.draft_text));
    }

    let row = look::wrap_row(w, section);
    caption(w, row, "Assign material");
    let assign_field = field(w, row, "Assign material", "pa12@1", 110.);
    caption(w, row, "Operating temperature");
    let at_field = field(w, row, "Operating temperature", "293.15 K", 80.);
    {
        let (v, e, m) = (view.clone(), editor.clone(), m.clone());
        look::button(w, row, "Preview material", move |w| {
            let typed = (look::field_text(w, assign_field), look::field_text(w, at_field));
            preview(w, &v, &e, &m, &typed.0, &typed.1)
        });
    }
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Accept material", move |w| accept(w, &v, &m));
    }
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Keep old material", move |w| {
            let Some((region, assigned, _)) = m.pending.borrow_mut().take() else {
                return v.say(w, "There is no material preview to decline.");
            };
            let kept = v
                .shared(w)
                .and_then(|s| material_of(&s.session.borrow(), &region))
                .map_or("no material".to_owned(), |u| format!("{}@{}", u.material, u.revision));
            w.set(m.effect, Arc::from("no material previewed"));
            v.say(
                w,
                format!(
                    "Kept {kept} on {region}; {} was not assigned.",
                    assigned.identity()
                ),
            );
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Material effect", move |w| w.get(m.effect));
    }
    let v = view.clone();
    status(w, section, view, editor, "Part material", move |w, _, part| {
        let Some((path, history, _)) = part else {
            return "no part".to_owned();
        };
        let Some(shared) = v.shared(w) else {
            return "no project opened".to_owned();
        };
        let session = shared.session.borrow();
        let library = match Library::read_or_empty(session.bytes_of(library::PATH)) {
            Ok(library) => library,
            Err(why) => return format!("{} does not read: {why}", library::PATH),
        };
        let Some(assigned) = library.assigned(&path) else {
            return format!("{path} has no material assigned");
        };
        let mass = match (volume_m3(&session, &path, &history), library.revision(assigned)) {
            (Ok(volume), Some(m)) => match library::mass(m, volume, 293.15) {
                Ok((kg, u)) => format!("{} ± {} g at 293.15 K", kg * 1e3, u * 1e3),
                Err(why) => format!("mass unavailable ({why})"),
            },
            (Err(why), _) => format!("mass unavailable ({why})"),
            (Ok(_), None) => "mass unavailable".to_owned(),
        };
        format!("{path} · {} · {mass}", assigned.identity())
    });
}

/// Applies `change` to the project's material document as one guarded edit. Whether it landed.
fn publish(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    what: &str,
    change: &Change,
) -> bool {
    let read = Library::read_or_empty(shared.session.borrow().bytes_of(library::PATH));
    let mut library = match read {
        Ok(library) => library,
        Err(why) => {
            view.say(w, format!("Refused: {why}."));
            return false;
        }
    };
    if let Err(why) = library.apply(change) {
        view.say(w, format!("Refused: {why}. Nothing changed."));
        return false;
    }
    let bytes = library.write();
    super::super::apply_edit(
        w,
        view,
        shared,
        what,
        Edit::Source {
            path: library::PATH.to_owned(),
            bytes: bytes.clone(),
        },
    );
    shared.session.borrow().bytes_of(library::PATH) == Some(bytes.as_slice())
}

/// `Preview material`: what assigning the typed revision does to the open part. Nothing changes.
fn preview(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    m: &Rc<Materials>,
    typed: &str,
    at: &str,
) {
    let refuse = |w: &mut World, why: String| {
        m.pending.borrow_mut().take();
        w.set(m.effect, Arc::from(format!("Refused: {why}.")));
    };
    let Some(shared) = view.shared(w) else {
        return refuse(w, "open or start a project first".into());
    };
    let Some((path, history, _)) = current(&shared, editor) else {
        return refuse(w, "press New part first: a material is assigned to a part".into());
    };
    let found = (|| -> Result<(Assigned, String, Option<Vec<u8>>), String> {
        let assigned = Assigned::parse(typed)?;
        let at_k = kelvin(at)?;
        let session = shared.session.borrow();
        let held = session.bytes_of(library::PATH).map(<[u8]>::to_vec);
        let library = Library::read_or_empty(held.as_deref())?;
        if library.assigned(&path) == Some(&assigned) {
            return Err(format!("{path} already has {}", assigned.identity()));
        }
        let volume = volume_m3(&session, &path, &history)?;
        let effect = library::effect(&library, &path, &assigned, volume, at_k)?;
        Ok((assigned, effect.summary(), held))
    })();
    match found {
        Ok((assigned, text, held)) => {
            *m.pending.borrow_mut() = Some((path, assigned, held));
            w.set(
                m.effect,
                Arc::from(format!("{text} · not assigned: Accept material or Keep old material")),
            );
        }
        Err(why) => refuse(w, why),
    }
}

/// `Accept material`: the previewed assignment, published unless the document changed since.
fn accept(w: &mut World, view: &Rc<Castle>, m: &Rc<Materials>) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let Some((region, assigned, held)) = m.pending.borrow().clone() else {
        return view.say(w, "There is nothing to accept: preview a material first.");
    };
    let now = shared
        .session
        .borrow()
        .bytes_of(library::PATH)
        .map(<[u8]>::to_vec);
    if now != held {
        m.pending.borrow_mut().take();
        w.set(m.effect, Arc::from("no material previewed"));
        return view.say(
            w,
            format!(
                "Not accepted: {} changed since this preview. Preview the material again.",
                library::PATH
            ),
        );
    }
    let what = format!("Assign {} to {region}", assigned.identity());
    let change = Change::Assign {
        region: region.clone(),
        assigned,
    };
    if publish(w, view, &shared, &what, &change) {
        m.pending.borrow_mut().take();
        w.set(m.effect, Arc::from("no material previewed"));
    }
}
