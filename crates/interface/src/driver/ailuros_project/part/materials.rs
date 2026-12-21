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
//! **Any part of the project.** `Material part` (`plate`, or `mechanical/plate.json`) names the
//! part these controls act on instead of the open one. A material belongs to the part's source,
//! whatever records its geometry, so a part the feature editor does not open — the published
//! example's parametric plate record — is assigned the same way, its volume from the record's
//! closed form ([`volume_m3`]).
//!
//! **Import evidence.** `Evidence name` names the files the evidence is kept as, under
//! `evidence/materials/` ([`lince_ailuros_project::material_evidence`]). A coupon table is entered
//! one `Sample row` at a time (`C1,100.00,20.00,2.00,10.00`, in the units of the header
//! `sample_id,length_mm,width_mm,thickness_mm,mass_g`; `Add sample`, `Clear samples`) with its
//! `Observation metadata` (the JSON of its source, revision, `temperature_C` and
//! `absolute_bounds`); `Import observations` turns it into a measured density for the draft
//! ([`material_import::import_coupons`]), valid over `Valid from`–`Valid to`. `Import evidence
//! file` reads an `Evidence file` — a file on this computer or a project member — that is an
//! offline supplier pack (`.json`; the rows of `Pack material`,
//! [`material_import::import_material`]) or a coupon table (`.csv`, with its metadata beside it as
//! `.json`). Every value is converted to SI and keeps its original, source, preparation,
//! orientation and limits (`Material draft` shows each original). `Start material` (a new
//! material) or `Add revision` (a further revision of one the project holds) publishes the
//! revision under `materials/` and the evidence exactly as it arrived under `evidence/` in one
//! guarded edit, which Undo takes back whole.
//!
//! **Ask a property.** `Queried property`, `Query direction` (`x,y,z` in the material's axes, or
//! empty), `Operating temperature` and `Operating pressure`, then `Query property`: `Property
//! answer` gives the value the open part's material holds there, or exactly why it holds none.
//! [`property_of`] is that same query for 07, 08 and 12.
//!
//! **Check the evidence; remove a property.** `Density test band` (`2475–2525 kg/m3`) and `Check
//! density`: `Density check` reads the coupon table and metadata behind the part's measured
//! density back from `evidence/` and states the coupons' volume, density and outward-rounded band,
//! and whether the band fits the test band, only overlaps it (uncertain, no pass) or misses it.
//! `Thermal study` states what the part's steady heat study reads from its material at the
//! operating temperature, or names the input it lacks ([`lince_world::study::inputs`]). `Removed
//! property` and `New revision`, then `Remove property`: the part's revision without that property
//! becomes the new revision and is assigned in its place, in one guarded edit; the old revision is
//! untouched and Undo restores it.
//!
//! **Grade, lot and basis** (06, "Extend Laboratory's material importer and selection tools. Link
//! a material grade to a lot, supplier evidence, composition, fabrication process, treatment,
//! orientation, environment, date and permitted uses. Separate measured values, estimates and
//! assumptions."). `Value basis` states what a value rests on — `measured`, `estimated` or
//! `assumed`; empty, the basis its source implies — and `Value source` also takes `assumed`, its
//! `Value evidence` then the reason it is assumed; a basis the source contradicts is refused.
//! `Grade`, `Lot`, `Supplier evidence` (`;`-separated: certificates, or members under
//! `evidence/`, which must be kept), `Composition` (`Al 97.9 wt%; Mg 1.0 wt%`), `Stock
//! process`, `Treatment` (`none` when untreated), `Orientation` (`isotropic`, or `1,0,0 rolling
//! direction`), `Environment`, `Lot date` (`YYYY-MM-DD`) and `Permitted uses` (`;`-separated),
//! then `Link grade`: the draft is linked to that lot of that grade, or the first missing link is
//! named. A supplier pack that states its material's grade links it on `Import evidence file`
//! ([`material_import::import_grade`]), and each of its rows keeps the basis the pack states.
//! `Material grade` and `Material basis` show the draft's link and its values apart as measured,
//! estimated and assumed; `Part grade` shows the same for the revision assigned to the part.
//! `Select grade`, `Select lot`, `Select use`, `Select property` and `Weakest basis`, at the
//! operating temperature and pressure, then `Select materials`: `Material selection` lists every
//! revision kept and every one passed over with why ([`library::select`]).
//!
//! **Curves, directions and pairs** (06, "Support density, stiffness, strength, thermal
//! expansion, heat capacity, thermal conductivity, electrical conductivity or resistivity and
//! dielectric properties with units, test conditions, uncertainty and valid ranges. Store curves
//! and direction-dependent values where needed. Treat friction as a property of a pair under
//! specified conditions."). Any of those is entered by name with `Add property`; `Test conditions`
//! (the method, specimen preparation, rate, humidity), when stated, stays with the value as its
//! original, exactly as typed, and `Material draft` shows it. `Property axis`
//! (`x,y,z`, or empty for isotropic) declares the axis the value was measured along; a
//! perpendicular value is entered as `<name>.transverse`. `Property curve` (`293.15: 2.1e9;
//! 353.15: 1.6e9`, kelvin or °C each, then the value in `Property unit`) stores the value against
//! temperature, answered inside its points and never beyond them. `Friction pair`
//! (`pa12@1 + steel@2`), `Static friction`, `Kinetic friction`, `Friction uncertainty`, `Friction
//! conditions` (surfaces, lubrication, speed, pressure) and `Friction evidence`, over `Valid
//! from`–`Valid to`, then `Add friction`: the pair's record, never rewritten, in one guarded edit.
//! `Query friction` answers for the pair at the operating temperature, in either order, with the
//! conditions of each record; one material alone never answers ([`Library::friction`]).
//!
//! **From grain to part** (06, "Where a structure is known, link an atomic or crystal specimen
//! from `crates/specimen` to the material. Follow a prediction from unit cell or grain to a
//! macroscopic property, stating the averaging assumptions and length scale. Require independent
//! coupon evidence before applying that estimate to a manufactured part."). `Crystal constants`
//! (a cubic grain's `C11, C12, C44 GPa`), `Grain size` and `Specimen run` (the project member
//! holding the specimen's run), then `Predict moduli`: the draft takes the Young's, shear and bulk
//! moduli of an untextured aggregate ([`predict::elastic`]), each an estimate with the Voigt and
//! Reuss bounds, the averaging assumption and the length scale kept as its original. `Query
//! property`, and every study reading a part, answers such an estimate only beside an agreeing
//! measured `<name>.coupon` in the same revision ([`library::property_of`]).
//!
//! **A coupon study as a reusable experiment** (06, "Turn the coupon studies into reusable
//! experiments. Record sample dimensions, conditioning, instrument calibration and raw
//! observations. Fit a model on one set of samples and test it on others. Show residuals, sample
//! variation and the effect of extrapolation. Keep a failed fit available for inspection.").
//! `Observation metadata` may state `conditioning` and `calibration`; `Fit density` requires
//! both. With the entered `Sample row`s and `Held-out samples` (`C4; C5`), it fits one density on
//! the rest and tests it on those ([`coupons::fit_density`]); `Coupon fit` shows the verdict, the
//! fitted density and variation, each residual with its allowance, which held-out samples were
//! extrapolations, and the mean residual inside and outside the fitted range. The table, its
//! metadata and the fit (`<Evidence name>.fit.json`) are kept under `evidence/materials/` in one
//! guarded edit, passed or failed.
//!
//! **Read by delivery.** [`material_of`] is the one reading of a region's assignment.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::material_evidence::FOLDER as EVIDENCE;
use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::release::MaterialUse;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_laboratory::material_import;
use lince_specimen::properties::grade::{self, Grade, Orientation};
use lince_specimen::properties::library::{
    self, Assigned, Change, Friction, Library, PropertyOf, Selection,
};
use lince_specimen::properties::material::{
    Basis, Imported, MaterialRevision, OperatingPoint, OriginalValue, Relation, Source, Standing,
};
use lince_specimen::properties::pack::Pack;
use lince_specimen::properties::{coupons, predict};
use lince_world::cad::history as cad;

use super::super::{Castle, Shared, caption};
use super::{Editor, current, field, status};
pub(crate) mod layups;
mod elastic;
mod paths;
mod revisions;
pub(crate) mod stock;

/// A proposal is owned by the open session that supplied its geometry and evidence.
struct Assignment {
    owner: std::rc::Weak<RefCell<Session>>,
    generation: lince_ailuros_project::Generation,
    region: String,
    assigned: Assigned,
    edit: Edit,
}

impl Assignment {
    fn current(&self, shared: &Shared) -> bool {
        self.owner.upgrade().is_some_and(|s| Rc::ptr_eq(&s, &shared.session))
            && self.generation == shared.session.borrow().generation()
    }
}

/// What this group holds besides the project's bytes.
struct Materials {
    /// The material being entered, before `Start material`.
    draft: RefCell<Option<MaterialRevision>>,
    /// The evidence the draft's imported values came from, by the member it is kept as, with its
    /// bytes exactly as they arrived: published with the draft.
    evidence: RefCell<Vec<(String, Vec<u8>)>>,
    /// The coupon table's rows entered so far, as typed.
    samples: RefCell<Vec<String>>,
    samples_text: Signal<Arc<str>>,
    answer: Signal<Arc<str>>,
    /// The last density check against a test band.
    check: Signal<Arc<str>>,
    /// The previewed assignment: the part, the revision and the document it was previewed on.
    pending: RefCell<Option<Assignment>>,
    effect: Signal<Arc<str>>,
    draft_text: Signal<Arc<str>>,
    /// The draft's grade link, and its values apart by basis.
    grade_text: Signal<Arc<str>>,
    basis_text: Signal<Arc<str>>,
    /// The last selection.
    selection: Signal<Arc<str>>,
}

/// Shows the draft as it stands now: its values, its grade link and its values by basis.
fn show_draft(w: &mut World, m: &Materials) {
    let draft = m.draft.borrow().clone();
    w.set(m.draft_text, Arc::from(draft_text(&draft).as_str()));
    let grade = match &draft {
        None => "no material entered".to_owned(),
        Some(d) => match &d.grade {
            None => format!("{} · no grade linked", d.identity()),
            Some(g) => format!("{} · {}", d.identity(), g.summary()),
        },
    };
    w.set(m.grade_text, Arc::from(grade.as_str()));
    let basis = match &draft {
        None => "no material entered".to_owned(),
        Some(d) => format!("{} · {}", d.identity(), d.basis_text()),
    };
    w.set(m.basis_text, Arc::from(basis.as_str()));
}

fn recorded_digest(
    session: &Session,
    property: &lince_specimen::properties::material::Property,
) -> Option<String> {
    let path = property.source.evidence();
    let file = session.sources().get(path)?;
    if path.ends_with(".elastic.json") {
        let recorded = predict::record::ElasticRecord::read(&file.bytes).ok()?;
        if !recorded.confirms(property).ok()? {
            return None;
        }
    }
    (path.starts_with("evidence/") && !file.bytes.is_empty()
        && file.role != lince_ailuros_package::Role::Derived)
        .then(|| file.digest.clone())
}

fn pin_source(session: &Session, draft: &mut MaterialRevision, name: &str) -> Result<(), String> {
    let property = draft.properties.get(name).ok_or("Missing property")?;
    if !matches!(property.source, Source::Measured { .. } | Source::Specimen { .. }) {
        return Ok(());
    }
    let path = property.source.evidence();
    let digest = recorded_digest(session, property).ok_or_else(|| {
        format!("{name} needs a matching original record under evidence/. Check {path}")
    })?;
    draft.pin_evidence(name, &digest)
}

/// Bind estimates to this project's actual members before any calculation.
/// A recipient may lack the original observation or hold a different one.
pub(crate) fn project_library(session: &Session) -> Result<Library, String> {
    let mut library = Library::read_or_empty(session.bytes_of(library::PATH))?;
    bind_evidence(session, &mut library);
    Ok(library)
}

fn bind_evidence(session: &Session, library: &mut Library) {
    for material in library.materials.values_mut().flatten() {
        material.bind_evidence(|property| recorded_digest(session, property));
    }
}

/// The material and revision assigned to `region` (a part, `mechanical/<part>.json`), as
/// `materials/library.json` holds it now, with the finish the part is delivered in: the treatment
/// of the lot that revision is linked to (`none` for untreated stock), or `None` when the revision
/// links no grade. `None` when the part has no material or the document does not read.
pub(crate) fn material_of(session: &Session, region: &str) -> Option<MaterialUse> {
    let library = project_library(&session).ok()?;
    let assigned = library.assigned(region)?;
    let finish = library
        .revision(assigned)
        .and_then(|m| m.grade.as_ref())
        .map(|g| g.treatment.clone());
    Some(MaterialUse {
        region: ObjectRef::source(session.project(), region).ok()?,
        material: assigned.material.clone(),
        revision: assigned.revision.clone(),
        finish,
    })
}

/// `property` of the material assigned to `region` (a part, `mechanical/<part>.json`), along
/// `direction` in the material's axes, at `at`: the value with its unit, uncertainty and the
/// revision that answered, or why there is none. The one query 07, 08 and 12 ask of a region.
pub(crate) fn property_of(
    session: &Session,
    region: &str,
    property: &str,
    direction: Option<[f64; 3]>,
    at: OperatingPoint,
) -> PropertyOf {
    let resolved = project_library(&session).and_then(|library| {
        let local = layups::local_axis(session, region, direction)?;
        Ok(library::property_of(&library, region, property, local, at))
    });
    match resolved {
        Ok(answer) => answer,
        Err(why) => PropertyOf {
            region: region.to_owned(),
            assigned: None,
            answer: lince_specimen::properties::material::Answer::Unavailable {
                property: property.to_owned(),
                reason: format!("{} does not read: {why}", library::PATH),
            },
        },
    }
}

/// A pressure as typed: pascals (`101325`, `101325 Pa`) or kilopascals (`101.325 kPa`).
fn pascal(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let (number, factor) = if let Some(n) = t.strip_suffix("kPa") {
        (n, 1e3)
    } else {
        (t.strip_suffix("Pa").unwrap_or(t), 1.)
    };
    let v: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("{text:?} is no pressure: write Pa, or kPa"))?;
    let pa = v * factor;
    if !(pa.is_finite() && pa >= 0.) {
        return Err(format!("{text:?} is not a pressure from 0 Pa"));
    }
    Ok(pa)
}

/// A direction as typed: `x,y,z` in the material's axes, or nothing for an isotropic question.
fn direction(text: &str) -> Result<Option<[f64; 3]>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = t.split(',').map(str::trim).collect();
    let [x, y, z] = parts.as_slice() else {
        return Err(format!("{text:?} is no direction: write x,y,z, such as 1,0,0"));
    };
    let mut out = [0_f64; 3];
    for (slot, part) in out.iter_mut().zip([x, y, z]) {
        *slot = part
            .parse()
            .map_err(|_| format!("{text:?} is no direction: {part:?} is no number"))?;
    }
    if out.iter().any(|v| !v.is_finite()) || out.iter().all(|v| *v == 0.) {
        return Err(format!("{text:?} is no direction: it needs a nonzero axis"));
    }
    Ok(Some(out))
}

/// A temperature as typed: kelvin (`293.15`, `293.15 K`) or Celsius (`20 °C`, `20 C`).
use predict::record::crystal;

/// `Grain size`: a length in `µm`, `um`, `mm` or `m`.
fn metres(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let (number, factor) = if let Some(n) = t.strip_suffix("µm").or_else(|| t.strip_suffix("um")) {
        (n, 1e-6)
    } else if let Some(n) = t.strip_suffix("mm") {
        (n, 1e-3)
    } else if let Some(n) = t.strip_suffix('m') {
        (n, 1.)
    } else {
        return Err(format!("{text:?}: give the length with its unit, µm, mm or m"));
    };
    let v: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("{text:?} is no length"))?;
    let m = v * factor;
    if !(m.is_finite() && m > 0.) {
        return Err(format!("{text:?} is no length"));
    }
    Ok(m)
}

/// `Friction pair`: two revisions, `<material>@<revision> + <material>@<revision>`.
fn pair(text: &str) -> Result<(Assigned, Assigned), String> {
    let (a, b) = text
        .split_once('+')
        .ok_or_else(|| format!("{text:?} names no pair: write pa12@1 + steel@1"))?;
    Ok((Assigned::parse(a)?, Assigned::parse(b)?))
}

/// `Property curve`: `T: value` points separated by `;`, each temperature in kelvin or °C, each
/// value in `unit`, increasing in temperature and inside the property's valid range `valid_k`.
fn curve_of(text: &str, unit: &str, valid_k: (f64, f64)) -> Result<Relation, String> {
    let mut points = Vec::new();
    for point in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (at, value) = point
            .split_once(':')
            .ok_or_else(|| format!("curve point {point:?} is not `temperature: value`"))?;
        let at_k = kelvin(at)?;
        let value: f64 = value
            .trim()
            .parse()
            .map_err(|_| format!("curve point {point:?}: {:?} is no number", value.trim()))?;
        if !value.is_finite() {
            return Err(format!("curve point {point:?} is not finite"));
        }
        if at_k < valid_k.0 || at_k > valid_k.1 {
            return Err(format!(
                "curve point {point:?} lies outside the property's valid {}–{} K",
                valid_k.0, valid_k.1
            ));
        }
        if points.last().is_some_and(|[last, _]: &[f64; 2]| at_k <= *last) {
            return Err(format!("curve point {point:?} does not rise in temperature"));
        }
        points.push([at_k, value]);
    }
    Ok(Relation::Table {
        input_unit: "K".to_owned(),
        output_unit: unit.trim().to_owned(),
        points,
    })
}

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
        "assumed" => Ok(Source::Assumed { reason: evidence }),
        other => Err(format!(
            "{other:?} is no source: a value comes from a supplier, is measured, is computed \
             from a specimen or is assumed (supplier, measured, specimen, assumed)"
        )),
    }
}

/// A part's volume, m³. A feature history (04): its closed form, else the solid kernel's record of
/// this revision. A parametric plate record — the published example's `mechanical/plate.json`,
/// the bracket dimensions a Dimensioned solid keeps — its exact closed form
/// ([`lince_laboratory::bracket::Sketch::volume_mm3`]).
fn volume_m3(session: &Session, path: &str) -> Result<f64, String> {
    let bytes = session
        .bytes_of(path)
        .ok_or_else(|| format!("{path} is not in this project"))?;
    if let Ok(history) = cad::from_json(bytes) {
        if let Ok(built) = cad::rebuild(&history)
            && built.solid.volume_mm3 > 0.
        {
            return Ok(built.solid.volume_mm3 * 1e-9);
        }
        let record = super::exchange::solid_record(session, path)?;
        return Ok(record.mass().0 * 1e-9);
    }
    match serde_json::from_slice::<lince_laboratory::bracket::Sketch>(bytes) {
        Ok(plate) => Ok(plate
            .volume_mm3()
            .map_err(|why| format!("{path} is no buildable plate: {why}"))?
            * 1e-9),
        Err(_) => Err(format!(
            "{path} is neither a feature history nor a parametric plate record, so it has no \
             volume"
        )),
    }
}

/// Only a disjoint, complete assignment may feed a dynamic mass. Treat the
/// adopted through-thickness stack as a replacement for the bulk assignment.
/// Add interval radii conservatively, including repeated lots.
pub(crate) fn mass_of(session: &Session, path: &str, at_k: f64) -> Result<(f64, f64, String), String> {
    let library = project_library(&session)?;
    let stacks = layups::active(session, path)?;
    let mut total = (0., 0.);
    let mut notes = Vec::new();
    let mut add = |a: &Assigned, volume: f64| -> Result<(), String> {
        let m = library.revision(a).ok_or_else(|| format!("Missing {}", a.identity()))?;
        let (kg, bound) = library::mass(m, volume, at_k)?;
        total.0 += kg;
        total.1 += bound;
        notes.push(a.identity());
        Ok(())
    };
    if stacks.is_empty() {
        add(library.assigned(path).ok_or_else(|| format!("{path} has no material assigned"))?,
            volume_m3(session, path)?)?;
    } else {
        let (scope, layers) = stacks.first_key_value().ok_or("No adopted stack")?;
        if stacks.len() != 1 || scope.starts_with("region:") {
            return Err("Resolve coverage of the named regions before combining their masses".into());
        }
        if scope.starts_with("solid:") {
            let h = cad::from_json(session.bytes_of(path).ok_or("Missing part")?).map_err(|e| e.to_string())?;
            let built = cad::rebuild(&h).map_err(|e| cad::describe(&e))?;
            if built.bodies.len() != 1 {
                return Err("The assignment does not cover every solid".into());
            }
        }
        for layer in layers {
            add(&layer.assigned, layer.volume_m3)?;
        }
    }
    if !total.0.is_finite() || total.0 <= total.1 {
        return Err("Mass interval is outside the supported range".into());
    }
    Ok((total.0, total.1, notes.join(" + ")))
}

/// The part a material control acts on: the one named in `Material part` (`plate`, or
/// `mechanical/plate.json`), else the part open in the editor. A named part need not be one the
/// editor opens: a material belongs to the part's source, whatever records its geometry.
fn target(shared: &Shared, editor: &Editor, typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return current(shared, editor).map(|(path, _, _)| path).ok_or_else(|| {
            "press New part or Edit part first, or name the part in Material part".to_owned()
        });
    }
    let path = if typed.starts_with("mechanical/") {
        typed.to_owned()
    } else {
        format!("mechanical/{typed}.json")
    };
    if !library::valid_region(&path) {
        return Err(format!(
            "{typed:?} is no part: name it as plate or mechanical/plate.json"
        ));
    }
    if shared.session.borrow().bytes_of(&path).is_none() {
        return Err(format!("this project has no part {path}"));
    }
    Ok(path)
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
                .map(|p| {
                    let mut line = format!(
                        "{} {} ± {} {} valid {}–{} K from {} {}",
                        p.name,
                        p.value,
                        p.uncertainty.unwrap_or(f64::NAN),
                        p.unit,
                        p.valid_k.0,
                        p.valid_k.1,
                        p.source.word(),
                        p.source.evidence()
                    );
                    if let Some((lo, hi)) = p.valid_pa {
                        line.push_str(&format!(" at {lo}–{hi} Pa"));
                    }
                    if let Some(o) = m.originals.get(&p.name) {
                        line.push_str(&format!(
                            " (supplied as {} {}; {}; {}",
                            o.text, o.unit, o.preparation, o.limits
                        ));
                        if let Some([x, y, z]) = o.orientation {
                            line.push_str(&format!("; along {x},{y},{z}"));
                        }
                        line.push(')');
                    }
                    line
                })
                .collect::<Vec<_>>()
                .join(" | ")
        ),
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let m = Rc::new(Materials {
        draft: RefCell::default(),
        evidence: RefCell::default(),
        samples: RefCell::default(),
        samples_text: w.signal(Arc::<str>::from("no sample entered")),
        answer: w.signal(Arc::<str>::from("no property asked")),
        check: w.signal(Arc::<str>::from("no density checked")),
        pending: RefCell::default(),
        effect: w.signal(Arc::<str>::from("no material previewed")),
        draft_text: w.signal(Arc::<str>::from("no material entered")),
        grade_text: w.signal(Arc::<str>::from("no material entered")),
        basis_text: w.signal(Arc::<str>::from("no material entered")),
        selection: w.signal(Arc::<str>::from("no selection made")),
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
    caption(w, row, "Value basis");
    let basis_field = field(w, row, "Value basis", "", 80.);
    caption(w, row, "Test conditions");
    let conditions_typed = wide(w, row, "Test conditions", 200.);
    caption(w, row, "Property axis");
    let axis_field = field(w, row, "Property axis", "", 80.);
    caption(w, row, "Property curve");
    let curve_field = wide(w, row, "Property curve", 220.);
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
            let basis = text(w, basis_field);
            let (axis, curve) = (text(w, axis_field), text(w, curve_field));
            let conditions = text(w, conditions_typed);
            let typed_value = value.clone();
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
                // Empty, the basis the source implies; stated, it must fit the source.
                let p = match basis.trim() {
                    "" => p,
                    typed => p.resting_on(Basis::parse(typed)?)?,
                };
                // Read before anything is accepted, so a bad axis or curve enters nothing.
                let axis = direction(&axis)?;
                let curve = match curve.trim() {
                    "" => None,
                    typed => Some(curve_of(typed, &unit, valid_k)?),
                };
                // Stated test conditions are kept with the value as its original, exactly as
                // typed; without them the value has none, and nothing of an earlier entry stays.
                match conditions.trim() {
                    "" => draft.accept(p)?,
                    stated => draft.accept_imported(&Imported {
                        si: p,
                        original: OriginalValue {
                            text: typed_value.trim().to_owned(),
                            unit: unit.trim().to_owned(),
                            preparation: stated.to_owned(),
                            orientation: axis,
                            limits: format!("valid {} to {}", from.trim(), to.trim()),
                        },
                    })?,
                }
                pin_source(&shared.session.borrow(), &mut draft, name.trim())?;
                // Entered again without an axis or a curve, the value is isotropic and constant:
                // nothing of an earlier entry lingers.
                match axis {
                    Some(axis) => draft.direct(name.trim(), axis)?,
                    None => {
                        draft.directions.remove(name.trim());
                    }
                }
                match curve {
                    Some(curve) => draft.relate(name.trim(), curve)?,
                    None => {
                        draft.relations.remove(name.trim());
                    }
                }
                Ok(draft)
            })();
            match entered {
                Ok(draft) => {
                    // A different material or revision starts afresh: evidence read for the old
                    // draft is not published with this one.
                    let continuing = m
                        .draft
                        .borrow()
                        .as_ref()
                        .is_some_and(|d| d.id == draft.id && d.revision == draft.revision);
                    if !continuing {
                        m.evidence.borrow_mut().clear();
                    }
                    let said = draft_text(&Some(draft.clone()));
                    *m.draft.borrow_mut() = Some(draft);
                    show_draft(w, &m);
                    v.say(w, format!("Entered, not accepted: {said}"));
                }
                Err(why) => v.say(w, format!("Refused: {why}. The value is not entered.")),
            }
        });
    }

    // From grain to part: a crystal specimen's elastic constants predict the aggregate's moduli.
    let crystal_row = look::wrap_row(w, section);
    caption(w, crystal_row, "Crystal constants");
    let constants_field = field(w, crystal_row, "Crystal constants", "", 160.);
    caption(w, crystal_row, "Grain size");
    let grain_field = field(w, crystal_row, "Grain size", "50 µm", 70.);
    caption(w, crystal_row, "Specimen run");
    let run_field = wide(w, crystal_row, "Specimen run", 220.);
    elastic::controls(w, section, view, &m, [constants_field, grain_field, run_field]);
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, crystal_row, "Predict moduli", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let (id, revision) = (text(w, id_field), text(w, revision_field));
            let (from, to) = (text(w, from_field), text(w, to_field));
            let (constants, grain, run) =
                (text(w, constants_field), text(w, grain_field), text(w, run_field));
            let made = (|| -> Result<(MaterialRevision, String), String> {
                if !library::valid_id(&id) {
                    return Err(format!(
                        "{id:?} is no material id: lower-case letters, digits and dashes"
                    ));
                }
                let mut draft = match m.draft.borrow().clone() {
                    Some(d) if d.id == id && d.revision == revision => d,
                    _ => MaterialRevision::new(&id, &revision)?,
                };
                // The run is a project member, as any specimen value's evidence is.
                let Source::Specimen { run } = source(&shared.session.borrow(), "specimen", &run)?
                else {
                    return Err("the specimen run does not read".into());
                };
                let stiffness = crystal(&constants)?;
                let grain_m = metres(&grain)?;
                if run.ends_with(".elastic.json") {
                    use predict::record::ElasticRecord;
                    let session = shared.session.borrow();
                    let bytes = session.bytes_of(&run).ok_or("Missing grain record")?;
                    if !matches!(ElasticRecord::read(bytes)?,
                        ElasticRecord::Grain { constants: original, grain_m: length, .. }
                            if original == constants.trim() && length == grain_m)
                    {
                        return Err("Crystal constants or grain size differ from the specimen run".into());
                    }
                }
                let valid_k = (kelvin(&from)?, kelvin(&to)?);
                let predicted = predict::elastic(
                    &stiffness,
                    &constants,
                    &run,
                    &revision,
                    valid_k,
                    grain_m,
                )?;
                let mut said = Vec::new();
                for imported in &predicted {
                    draft.accept_imported(imported)?;
                    pin_source(&shared.session.borrow(), &mut draft, &imported.si.name)?;
                    draft.directions.remove(&imported.si.name);
                    draft.relations.remove(&imported.si.name);
                    said.push(format!(
                        "{} {:.4e} ± {:.2e} Pa",
                        imported.si.name,
                        imported.si.value,
                        imported.si.uncertainty.unwrap_or(0.)
                    ));
                }
                Ok((draft, said.join(", ")))
            })();
            match made {
                Ok((draft, said)) => {
                    let continuing = m
                        .draft
                        .borrow()
                        .as_ref()
                        .is_some_and(|d| d.id == draft.id && d.revision == draft.revision);
                    if !continuing {
                        m.evidence.borrow_mut().clear();
                    }
                    *m.draft.borrow_mut() = Some(draft);
                    show_draft(w, &m);
                    v.say(
                        w,
                        format!(
                            "Predicted, not accepted: {said} — Hill averages of an untextured \
                             aggregate, each an estimate from the specimen; a part uses them only \
                             beside agreeing <name>.coupon measurements."
                        ),
                    );
                }
                Err(why) => v.say(w, format!("Refused: {why}. Nothing is predicted.")),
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
            publish_draft(w, &v, &shared, &m, &what, &Change::Start(draft));
        });
    }
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Add revision", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(draft) = m.draft.borrow().clone() else {
                return v.say(w, "Refused: enter a property first, then Add revision.");
            };
            let what = format!("Add revision {}", draft.identity());
            publish_draft(w, &v, &shared, &m, &what, &Change::Revise(draft));
        });
    }
    {
        let m = m.clone();
        look::button(w, row, "Discard material", move |w| {
            m.draft.borrow_mut().take();
            m.evidence.borrow_mut().clear();
            show_draft(w, &m);
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Material draft", move |w| w.get(m.draft_text));
    }

    // The grade and lot of stock the draft describes.
    let row = look::wrap_row(w, section);
    caption(w, row, "Grade");
    let grade_field = field(w, row, "Grade", "", 110.);
    caption(w, row, "Lot");
    let lot_field = field(w, row, "Lot", "", 90.);
    caption(w, row, "Lot date");
    let date_field = field(w, row, "Lot date", "", 90.);
    caption(w, row, "Supplier evidence");
    let supplier_field = wide(w, row, "Supplier evidence", 260.);
    let row = look::wrap_row(w, section);
    caption(w, row, "Composition");
    let composition_field = wide(w, row, "Composition", 260.);
    caption(w, row, "Stock process");
    let process_field = field(w, row, "Stock process", "", 120.);
    caption(w, row, "Treatment");
    let treatment_field = field(w, row, "Treatment", "", 80.);
    let row = look::wrap_row(w, section);
    caption(w, row, "Orientation");
    let orientation_field = field(w, row, "Orientation", "isotropic", 160.);
    caption(w, row, "Environment");
    let environment_field = wide(w, row, "Environment", 160.);
    caption(w, row, "Permitted uses");
    let uses_field = wide(w, row, "Permitted uses", 200.);
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Link grade", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let (id, revision) = (text(w, id_field), text(w, revision_field));
            let typed = TypedGrade {
                grade: text(w, grade_field),
                lot: text(w, lot_field),
                date: text(w, date_field),
                supplier: text(w, supplier_field),
                composition: text(w, composition_field),
                process: text(w, process_field),
                treatment: text(w, treatment_field),
                orientation: text(w, orientation_field),
                environment: text(w, environment_field),
                uses: text(w, uses_field),
            };
            let linked = (|| -> Result<(MaterialRevision, bool), String> {
                if !library::valid_id(&id) {
                    return Err(format!(
                        "{id:?} is no material id: lower-case letters, digits and dashes"
                    ));
                }
                let grade = typed.grade()?;
                let continuing = m
                    .draft
                    .borrow()
                    .as_ref()
                    .is_some_and(|d| d.id == id && d.revision == revision);
                let pending = if continuing {
                    m.evidence.borrow().clone()
                } else {
                    Vec::new()
                };
                kept_evidence(&shared.session.borrow(), &pending, &grade)?;
                let mut draft = match m.draft.borrow().clone() {
                    Some(d) if continuing => d,
                    _ => MaterialRevision::new(&id, &revision)?,
                };
                draft.link_grade(grade)?;
                Ok((draft, continuing))
            })();
            match linked {
                Ok((draft, continuing)) => {
                    if !continuing {
                        m.evidence.borrow_mut().clear();
                    }
                    let said = draft
                        .grade
                        .as_ref()
                        .map_or_else(String::new, Grade::summary);
                    let identity = draft.identity();
                    *m.draft.borrow_mut() = Some(draft);
                    show_draft(w, &m);
                    v.say(w, format!("Linked, not accepted: {identity} · {said}"));
                }
                Err(why) => v.say(w, format!("Refused: {why}. No grade is linked.")),
            }
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Material grade", move |w| w.get(m.grade_text));
    }
    {
        let m = m.clone();
        look::status(w, section, "Material basis", move |w| w.get(m.basis_text));
    }

    // Evidence: a coupon table entered here, or a pack or table read from a file.
    let row = look::wrap_row(w, section);
    caption(w, row, "Evidence name");
    let evidence_name = field(w, row, "Evidence name", "coupon-c1", 110.);
    caption(w, row, "Sample row");
    let sample_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Sample row",
        "",
        256,
    );
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Add sample", move |w| {
            let typed = look::field_text(w, sample_field);
            let mut rows = m.samples.borrow().clone();
            rows.push(typed.clone());
            match lince_specimen::properties::material::read_csv(&coupon_table(&rows)) {
                Ok(_) => {
                    *m.samples.borrow_mut() = rows;
                    let said = samples_text(&m.samples.borrow());
                    w.set(m.samples_text, Arc::from(said.as_str()));
                }
                Err(why) => v.say(w, format!("Refused: {why}. The sample is not entered.")),
            }
        });
    }
    {
        let m = m.clone();
        look::button(w, row, "Clear samples", move |w| {
            m.samples.borrow_mut().clear();
            w.set(m.samples_text, Arc::from("no sample entered"));
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Observations", move |w| w.get(m.samples_text));
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Observation metadata");
    let metadata_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(420.)),
        "Observation metadata",
        "",
        2048,
    );
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Import observations", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let name = text(w, evidence_name);
            let rows = m.samples.borrow().clone();
            let metadata = text(w, metadata_field);
            let (from, to) = (text(w, from_field), text(w, to_field));
            let (id, revision) = (text(w, id_field), text(w, revision_field));
            let read = (|| -> Result<Read, String> {
                if rows.is_empty() {
                    return Err("enter a Sample row and press Add sample first".into());
                }
                let valid_k = (kelvin(&from)?, kelvin(&to)?);
                coupons(
                    &name,
                    coupon_table(&rows).into_bytes(),
                    metadata.into_bytes(),
                    valid_k,
                    &revision,
                )
            })();
            let landed = take_in(w, &v, &shared, &m, &id, &revision, read);
            if landed {
                m.samples.borrow_mut().clear();
                w.set(m.samples_text, Arc::from("no sample entered"));
            }
        });
    }
    // A coupon study as a reusable experiment: fitted on some samples, tested on the rest, and
    // kept under evidence/ whether it passed or failed.
    let row = look::wrap_row(w, section);
    caption(w, row, "Held-out samples");
    let held_field = field(w, row, "Held-out samples", "", 120.);
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Fit density", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let name = text(w, evidence_name);
            let rows = m.samples.borrow().clone();
            let metadata = text(w, metadata_field);
            let held = text(w, held_field);
            let made = (|| -> Result<(coupons::Fit, Vec<(String, Vec<u8>)>), String> {
                if rows.is_empty() {
                    return Err("enter the Sample rows and press Add sample first".into());
                }
                let table = coupon_table(&rows);
                let read = lince_specimen::properties::material::read_csv(&table)?;
                let observations =
                    lince_specimen::properties::material::read_metadata(metadata.as_bytes())?;
                let held: Vec<&str> = held
                    .split([';', ','])
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .collect();
                let fit = coupons::fit_density(&read, &observations, &held)?;
                let files = vec![
                    (evidence_path(&name, "csv")?, table.into_bytes()),
                    (evidence_path(&name, "json")?, metadata.into_bytes()),
                    (evidence_path(&name, "fit.json")?, fit.to_json()),
                ];
                Ok((fit, files))
            })();
            match made {
                Ok((fit, files)) => {
                    let paths: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
                    let edit = match fit_edit(&shared.session.borrow(), &files) {
                        Ok(edit) => edit,
                        Err(why) => return v.say(w, format!("Refused: {why}")),
                    };
                    let what = format!("Fit density on coupons: {}", paths.join(", "));
                    super::super::apply_edit(w, &v, &shared, &what, edit);
                    let session = shared.session.borrow();
                    if !files.iter().all(|(p, bytes)| session.bytes_of(p) == Some(bytes.as_slice())) {
                        // Keep apply_edit's preview, conflict or journal error visible.
                        return;
                    }
                    v.say(
                        w,
                        format!(
                            "Coupon fit {}, kept as {}. Undo takes it back.",
                            if fit.passed { "passed" } else { "failed" },
                            paths.join(", ")
                        ),
                    );
                }
                Err(why) => {
                    v.say(w, format!("Refused: {why}. Nothing was fitted or kept."));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Coupon fit", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no coupon fit");
            };
            let _ = w.get(shared.turn);
            let name = tracked_text(w, evidence_name);
            match kept_fit(&shared.session.borrow(), name.trim()) {
                Ok(Some(fit)) => Arc::from(fit.text()),
                Ok(None) => Arc::from("no coupon fit"),
                Err(why) => Arc::from(format!("Cannot inspect coupon fit: {why}")),
            }
        });
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Evidence file");
    let file_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(260.)),
        "Evidence file",
        "",
        1024,
    );
    caption(w, row, "Pack material");
    let pack_field = field(w, row, "Pack material", "", 130.);
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Import evidence file", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let name = text(w, evidence_name);
            let typed = text(w, file_field);
            let material = text(w, pack_field);
            let (from, to) = (text(w, from_field), text(w, to_field));
            let (id, revision) = (text(w, id_field), text(w, revision_field));
            let read = (|| -> Result<Read, String> {
                let session = shared.session.borrow();
                let bytes = evidence_bytes(&session, &typed)?;
                if typed.ends_with(".json") {
                    pack(&name, bytes, &material, &revision)
                } else if let Some(stem) = typed.strip_suffix(".csv") {
                    let metadata = evidence_bytes(&session, &format!("{stem}.json"))?;
                    let valid_k = (kelvin(&from)?, kelvin(&to)?);
                    coupons(&name, bytes, metadata, valid_k, &revision)
                } else {
                    Err(format!(
                        "{typed:?} is no evidence file: an offline supplier pack .json, or a \
                         coupon table .csv with its metadata .json beside it"
                    ))
                }
            })();
            take_in(w, &v, &shared, &m, &id, &revision, read);
        });
    }

    // Ask the part's material for a property at an operating point. `Material part` names the
    // part both this row and the assignment below act on; empty, the open part.
    let row = look::wrap_row(w, section);
    caption(w, row, "Material part");
    let part_field = field(w, row, "Material part", "", 110.);
    layups::controls(w, section, view, editor, part_field);
    stock::controls(w, section, view, editor, part_field);
    caption(w, row, "Assigned scope");
    let scope_field = field(w, row, "Assigned scope", "", 140.);
    paths::controls(w, section, view, editor, &m, part_field, scope_field);
    caption(w, row, "Queried property");
    let query_field = field(w, row, "Queried property", "density", 150.);
    caption(w, row, "Query direction");
    let direction_field = field(w, row, "Query direction", "", 80.);
    caption(w, row, "Operating pressure");
    let pressure_field = field(w, row, "Operating pressure", "101325 Pa", 90.);
    // The operating temperature is the one the material preview uses, below.
    let at_field = {
        caption(w, row, "Operating temperature");
        field(w, row, "Operating temperature", "293.15 K", 80.)
    };
    {
        let (v, e, m) = (view.clone(), editor.clone(), m.clone());
        look::button(w, row, "Query property", move |w| {
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let asked = (|| -> Result<String, String> {
                let shared = v.shared(w).ok_or("open or start a project first")?;
                let mut path = target(&shared, &e, &text(w, part_field))?;
                let scope = text(w, scope_field);
                if !scope.trim().is_empty() {
                    path.push('#');
                    path.push_str(scope.trim());
                }
                let property = text(w, query_field);
                if property.is_empty() {
                    return Err("name the property in Queried property".into());
                }
                let at = OperatingPoint {
                    kelvin: kelvin(&text(w, at_field))?,
                    pascal: pascal(&text(w, pressure_field))?,
                };
                let toward = direction(&text(w, direction_field))?;
                let answer = property_of(&shared.session.borrow(), &path, &property, toward, at);
                Ok(answer.summary())
            })();
            let said = asked.unwrap_or_else(|why| format!("Refused: {why}."));
            w.set(m.answer, Arc::from(said.as_str()));
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Property answer", move |w| w.get(m.answer));
    }

    // Friction: a property of a pair of revisions under stated conditions, never of one.
    let friction_answer = w.signal(Arc::<str>::from("no friction asked"));
    let row = look::wrap_row(w, section);
    caption(w, row, "Friction pair");
    let pair_field = field(w, row, "Friction pair", "pa12@1 + steel@1", 150.);
    caption(w, row, "Static friction");
    let static_field = field(w, row, "Static friction", "", 60.);
    caption(w, row, "Kinetic friction");
    let kinetic_field = field(w, row, "Kinetic friction", "", 60.);
    caption(w, row, "Friction uncertainty");
    let mu_uncertainty_field = field(w, row, "Friction uncertainty", "", 60.);
    let row = look::wrap_row(w, section);
    caption(w, row, "Friction conditions");
    let conditions_field = wide(w, row, "Friction conditions", 260.);
    caption(w, row, "Friction evidence");
    let friction_evidence_field = wide(w, row, "Friction evidence", 220.);
    {
        let v = view.clone();
        look::button(w, row, "Add friction", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let made = (|| -> Result<Friction, String> {
                let (first, second) = pair(&text(w, pair_field))?;
                let number = |what: &str, typed: String| -> Result<f64, String> {
                    typed
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| format!("{what}: {typed:?} is no number"))
                };
                Ok(Friction {
                    first,
                    second,
                    static_mu: number("Static friction", text(w, static_field))?,
                    kinetic_mu: number("Kinetic friction", text(w, kinetic_field))?,
                    uncertainty: number("Friction uncertainty", text(w, mu_uncertainty_field))?,
                    conditions: text(w, conditions_field).trim().to_owned(),
                    valid_k: (kelvin(&text(w, from_field))?, kelvin(&text(w, to_field))?),
                    evidence: text(w, friction_evidence_field).trim().to_owned(),
                })
            })();
            match made {
                Ok(friction) => {
                    let what = format!("Record friction: {}", friction.text());
                    if publish(w, &v, &shared, &what, &Change::Friction(friction)) {
                        v.say(w, format!("{what}. Undo takes it back."));
                    }
                }
                Err(why) => v.say(w, format!("Refused: {why}. Nothing changed.")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Query friction", move |w| {
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let asked = (|| -> Result<String, String> {
                let shared = v.shared(w).ok_or("open or start a project first")?;
                let (first, second) = pair(&text(w, pair_field))?;
                let at_k = kelvin(&text(w, at_field))?;
                let session = shared.session.borrow();
                let library = project_library(&session)?;
                let found = library.friction(&first, &second, at_k)?;
                Ok(found
                    .iter()
                    .map(|f| f.text())
                    .collect::<Vec<_>>()
                    .join(" | "))
            })();
            let said = asked.unwrap_or_else(|why| format!("Unavailable: {why}."));
            w.set(friction_answer, Arc::from(said.as_str()));
        });
    }
    look::status(w, section, "Friction answer", move |w| w.get(friction_answer));

    // Select among the project's revisions by grade, lot, use and the basis of a property, at
    // the operating temperature and pressure above.
    let row = look::wrap_row(w, section);
    caption(w, row, "Select grade");
    let select_grade = field(w, row, "Select grade", "", 110.);
    caption(w, row, "Select lot");
    let select_lot = field(w, row, "Select lot", "", 90.);
    caption(w, row, "Select use");
    let select_use = field(w, row, "Select use", "", 110.);
    caption(w, row, "Select property");
    let select_property = field(w, row, "Select property", "", 130.);
    caption(w, row, "Weakest basis");
    let weakest_field = field(w, row, "Weakest basis", "assumed", 80.);
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Select materials", move |w| {
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let optional = |t: String| (!t.is_empty()).then_some(t);
            let chosen = (|| -> Result<String, String> {
                let shared = v.shared(w).ok_or("open or start a project first")?;
                let selection = Selection {
                    grade: optional(text(w, select_grade)),
                    lot: optional(text(w, select_lot)),
                    use_: optional(text(w, select_use)),
                    property: optional(text(w, select_property)),
                    weakest: Basis::parse(&text(w, weakest_field))?,
                    at: OperatingPoint {
                        kelvin: kelvin(&text(w, at_field))?,
                        pascal: pascal(&text(w, pressure_field))?,
                    },
                };
                let session = shared.session.borrow();
                let library = project_library(&session)?;
                Ok(library::select(&library, &selection).summary())
            })();
            let said = chosen.unwrap_or_else(|why| format!("Refused: {why}."));
            w.set(m.selection, Arc::from(said.as_str()));
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Material selection", move |w| w.get(m.selection));
    }

    let row = look::wrap_row(w, section);
    caption(w, row, "Assign material");
    let assign_field = field(w, row, "Assign material", "pa12@1", 110.);
    {
        let (v, e, m) = (view.clone(), editor.clone(), m.clone());
        look::button(w, row, "Preview material", move |w| {
            let typed = (
                look::field_text(w, assign_field),
                look::field_text(w, at_field),
                look::field_text(w, part_field),
            );
            preview(w, &v, &e, &m, &typed.0, &typed.1, &typed.2)
        });
    }
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Accept material", move |w| accept(w, &v, &m));
    }
    {
        let (v, m) = (view.clone(), m.clone());
        look::button(w, row, "Keep old material", move |w| {
            let Some(Assignment { region, assigned, .. }) = m.pending.borrow_mut().take() else {
                return v.say(w, "There is no material preview to decline.");
            };
            if region.starts_with("all uses of ") {
                w.set(m.effect, Arc::from("no material previewed"));
                return v.say(w, format!("Kept {region} unchanged."));
            }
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
    revisions::controls(w, section, view, &m, assign_field, at_field);
    let v = view.clone();
    status(w, section, view, editor, "Part material", move |w, e, _| {
        let Some(shared) = v.shared(w) else {
            return "no project opened".to_owned();
        };
        // Tracked, so the line follows the part named as it is typed.
        let typed = tracked_text(w, part_field);
        let path = match target(&shared, e, &typed) {
            Ok(path) => path,
            Err(_) if typed.trim().is_empty() => return "no part".to_owned(),
            Err(why) => return why,
        };
        let session = shared.session.borrow();
        let library = match project_library(&session) {
            Ok(library) => library,
            Err(why) => return format!("{} does not read: {why}", library::PATH),
        };
        if library.assignments.keys().any(|k| k.starts_with(&format!("{path}#"))) {
            return match mass_of(&session, &path, 293.15) {
                Ok((kg, u, label)) => format!("{path} · {label} · forecast {} ± {} g at 293.15 K", kg * 1e3, u * 1e3),
                Err(why) => format!("{path} · mass unavailable ({why})"),
            };
        }
        let Some(assigned) = library.assigned(&path) else {
            return format!("{path} has no material assigned");
        };
        let mass = match (volume_m3(&session, &path), library.revision(assigned)) {
            (Ok(volume), Some(m)) => match library::mass(m, volume, 293.15) {
                Ok((kg, u)) => format!("{} ± {} g at 293.15 K", kg * 1e3, u * 1e3),
                Err(why) => format!("mass unavailable ({why})"),
            },
            (Err(why), _) => format!("mass unavailable ({why})"),
            (Ok(_), None) => "mass unavailable".to_owned(),
        };
        format!("{path} · {} · {mass}", assigned.identity())
    });

    // The grade, lot and bases of the revision assigned to the part.
    let v = view.clone();
    status(w, section, view, editor, "Part grade", move |w, e, _| {
        let Some(shared) = v.shared(w) else {
            return "no project opened".to_owned();
        };
        let typed = tracked_text(w, part_field);
        let path = match target(&shared, e, &typed) {
            Ok(path) => path,
            Err(_) if typed.trim().is_empty() => return "no part".to_owned(),
            Err(why) => return why,
        };
        let session = shared.session.borrow();
        let library = match project_library(&session) {
            Ok(library) => library,
            Err(why) => return format!("{} does not read: {why}", library::PATH),
        };
        let Some(assigned) = library.assigned(&path) else {
            return format!("{path} has no material assigned");
        };
        let Some(m) = library.revision(assigned) else {
            return format!("{path} is assigned {}, which is not held", assigned.identity());
        };
        let grade = m
            .grade
            .as_ref()
            .map_or_else(|| "no grade linked".to_owned(), Grade::summary);
        format!("{path} · {} · {grade} · {}", assigned.identity(), m.basis_text())
    });

    // The steady heat study's material inputs for the part, at the operating temperature: each
    // resolved, or the one it lacks named.
    let v = view.clone();
    status(w, section, view, editor, "Thermal study", move |w, e, _| {
        let Some(shared) = v.shared(w) else {
            return "no project opened".to_owned();
        };
        let part = tracked_text(w, part_field);
        let at = tracked_text(w, at_field);
        let path = match target(&shared, e, &part) {
            Ok(path) => path,
            Err(_) if part.trim().is_empty() => return "no part".to_owned(),
            Err(why) => return why,
        };
        let at_k = match kelvin(&at) {
            Ok(k) => k,
            Err(why) => return format!("Refused: {why}."),
        };
        thermal_study(&shared.session.borrow(), &path, at_k)
    });

    // The coupon evidence behind the part's density, against a test band.
    let row = look::wrap_row(w, section);
    caption(w, row, "Density test band");
    let band_field = field(w, row, "Density test band", "2475–2525 kg/m3", 130.);
    {
        let (v, e, m) = (view.clone(), editor.clone(), m.clone());
        look::button(w, row, "Check density", move |w| {
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let checked = (|| -> Result<String, String> {
                let shared = v.shared(w).ok_or("open or start a project first")?;
                let path = target(&shared, &e, &text(w, part_field))?;
                let band = test_band(&text(w, band_field))?;
                density_check(&shared.session.borrow(), &path, band)
            })();
            let said = checked.unwrap_or_else(|why| format!("Refused: {why}."));
            w.set(m.check, Arc::from(said.as_str()));
        });
    }
    {
        let m = m.clone();
        look::status(w, section, "Density check", move |w| w.get(m.check));
    }

    // A property removed from the part's material: a new revision without it, assigned in its
    // place in one guarded edit, which Undo takes back whole.
    let row = look::wrap_row(w, section);
    caption(w, row, "Removed property");
    let removed_field = field(w, row, "Removed property", "thermal_conductivity", 150.);
    caption(w, row, "New revision");
    let next_field = field(w, row, "New revision", "2", 50.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Remove property", move |w| {
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (part, property, next) = (
                text(w, part_field),
                text(w, removed_field),
                text(w, next_field),
            );
            let made = (|| -> Result<(String, Vec<Change>), String> {
                let path = target(&shared, &e, &part)?;
                let session = shared.session.borrow();
                let library = project_library(&session)?;
                let assigned = library
                    .assigned(&path)
                    .ok_or_else(|| format!("{path} has no material to remove a property from"))?
                    .clone();
                let without = library.without(&assigned, &property, &next)?;
                let what = format!(
                    "Remove {property} from {path}: {} → {}",
                    assigned.identity(),
                    without.identity()
                );
                let assign = Change::Assign {
                    region: path,
                    assigned: Assigned {
                        material: without.id.clone(),
                        revision: without.revision.clone(),
                    },
                };
                Ok((what, vec![Change::Revise(without), assign]))
            })();
            match made {
                Ok((what, changes)) => {
                    publish_with(w, &v, &shared, &what, &changes, &[]);
                }
                Err(why) => v.say(w, format!("Refused: {why}. Nothing changed.")),
            }
        });
    }
}

/// A named field for a longer entry than [`field`] holds: a list, a composition, a place.
fn wide(w: &mut World, row: NodeIdx, name: &str, width: f32) -> NodeIdx {
    look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        "",
        512,
    )
}

/// The grade fields as typed.
struct TypedGrade {
    grade: String,
    lot: String,
    date: String,
    supplier: String,
    composition: String,
    process: String,
    treatment: String,
    orientation: String,
    environment: String,
    uses: String,
}

impl TypedGrade {
    /// The grade the fields state, or the first link that is missing or malformed, by name.
    fn grade(&self) -> Result<Grade, String> {
        let g = Grade {
            grade: self.grade.trim().to_owned(),
            lot: self.lot.trim().to_owned(),
            supplier_evidence: grade::list(&self.supplier),
            composition: grade::composition(&self.composition)?,
            process: self.process.trim().to_owned(),
            treatment: self.treatment.trim().to_owned(),
            orientation: Orientation::parse(&self.orientation)?,
            environment: self.environment.trim().to_owned(),
            date: self.date.trim().to_owned(),
            permitted_uses: grade::list(&self.uses),
        };
        g.validate()?;
        Ok(g)
    }
}

/// Refuses a grade whose supplier evidence names a member under `evidence/` that neither the
/// project nor the draft's pending evidence keeps. A certificate's reference is taken as written.
fn kept_evidence(
    session: &Session,
    pending: &[(String, Vec<u8>)],
    g: &Grade,
) -> Result<(), String> {
    for named in &g.supplier_evidence {
        let kept = session.bytes_of(named).is_some() || pending.iter().any(|(p, _)| p == named);
        if named.starts_with("evidence/") && !kept {
            return Err(format!(
                "Supplier evidence names {named}, which this project does not keep: import it \
                 first, or cite the certificate by its reference"
            ));
        }
    }
    Ok(())
}

/// A field's text, tracked: a status line that reads it follows it as it is typed.
fn tracked_text(w: &mut World, f: NodeIdx) -> String {
    w.field_value(f)
        .map(|(text, _)| text.to_string())
        .unwrap_or_default()
}

/// The steady heat study of the part at `path`, at `at_k`: each material input it reads, or the
/// first one the assigned revision lacks, named ([`lince_world::study::inputs`]).
fn thermal_study(session: &Session, path: &str, at_k: f64) -> String {
    let library = match project_library(&session) {
        Ok(library) => library,
        Err(why) => return format!("{} does not read: {why}", library::PATH),
    };
    let Some(assigned) = library.assigned(path) else {
        return format!("steady heat study of {path} cannot run: {path} has no material assigned");
    };
    let Some(m) = library.revision(assigned) else {
        return format!("{path} is assigned {}, which is not held", assigned.identity());
    };
    match lince_world::study::inputs(m, &lince_world::study::HEAT_INPUTS, at_k) {
        Ok(found) => format!(
            "steady heat study of {path} has its inputs from {} at {at_k} K: {}",
            assigned.identity(),
            found
                .iter()
                .map(|(name, value)| {
                    let unit = if name == "thermal_conductivity" { "W/(m K)" } else { "SI" };
                    format!("{name} {value} {unit}")
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err(missing) => format!(
            "steady heat study of {path} cannot run on {}: {missing}",
            assigned.identity()
        ),
    }
}

/// A test band as typed: `2475–2525 kg/m3` (an en dash or a hyphen; kg/m³ may be left out).
fn test_band(text: &str) -> Result<(f64, f64), String> {
    let t = text.trim();
    let t = t
        .strip_suffix("kg/m3")
        .or_else(|| t.strip_suffix("kg/m³"))
        .unwrap_or(t)
        .trim();
    let (lo, hi) = t
        .split_once('–')
        .or_else(|| t.split_once('-'))
        .ok_or_else(|| format!("{text:?} is no band: write low–high kg/m3, such as 2475–2525"))?;
    let number = |s: &str| {
        s.trim()
            .replace(',', "")
            .parse::<f64>()
            .map_err(|_| format!("{text:?} is no band: {s:?} is no number"))
    };
    let (lo, hi) = (number(lo)?, number(hi)?);
    if !(lo.is_finite() && hi.is_finite() && 0. < lo && lo < hi) {
        return Err(format!("{text:?} is no band: the low end must be positive and below the high"));
    }
    Ok((lo, hi))
}

/// The coupon table behind the density of the part at `path`, read again from `evidence/` and
/// set against `band`: the coupons' volume and density, the band rounded outwards, and whether it
/// fits the test band, overlaps it (uncertain: no pass) or misses it.
fn density_check(session: &Session, path: &str, band: (f64, f64)) -> Result<String, String> {
    let library = project_library(&session)?;
    let assigned = library
        .assigned(path)
        .ok_or_else(|| format!("{path} has no material assigned"))?;
    let m = library
        .revision(assigned)
        .ok_or_else(|| format!("{path} is assigned {}, which is not held", assigned.identity()))?;
    let density = m
        .properties
        .get("density")
        .ok_or_else(|| format!("{} states no density", assigned.identity()))?;
    let Source::Measured { coupon } = &density.source else {
        return Err(format!(
            "the density of {} is a {} value, not measured on a coupon table: nothing to check",
            assigned.identity(),
            density.source.word()
        ));
    };
    let stem = coupon.strip_suffix(".csv").ok_or_else(|| {
        format!("the density of {} cites {coupon}, which is no coupon table", assigned.identity())
    })?;
    let table = session
        .bytes_of(coupon)
        .ok_or_else(|| format!("{coupon} is no longer in this project"))?;
    let table = std::str::from_utf8(table).map_err(|_| format!("{coupon} is not UTF-8 text"))?;
    let metadata = session
        .bytes_of(&format!("{stem}.json"))
        .ok_or_else(|| format!("{stem}.json, the table's metadata, is not in this project"))?;
    let read =
        material_import::import_coupons(table, metadata, coupon, density.valid_k, &density.revision)?;
    let (lo, hi) = band;
    let b = read.band;
    let standing = match b.against(lo, hi) {
        Standing::Inside => format!("inside the test band {lo}–{hi} kg/m³"),
        Standing::Uncertain => format!(
            "uncertain against the test band {lo}–{hi} kg/m³: report the uncertainty, no pass"
        ),
        Standing::Outside => format!("outside the test band {lo}–{hi} kg/m³"),
    };
    Ok(format!(
        "{coupon} for {}: {} coupon(s), {:.3} cm³, {:.1} kg/m³, band {}–{} kg/m³ · {standing} · \
         physical validation stays open until a separate coupon is measured",
        assigned.identity(),
        read.coupons,
        b.volume_cm3,
        b.nominal_kg_m3,
        b.low_kg_m3,
        b.high_kg_m3
    ))
}

/// Applies `change` to the project's material document as one guarded edit. Whether it landed.
fn publish(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    what: &str,
    change: &Change,
) -> bool {
    publish_with(w, view, shared, what, std::slice::from_ref(change), &[])
}

/// The largest evidence file read, bytes: the bound of an offline pack.
const MAX_EVIDENCE_BYTES: usize = 1024 * 1024;

/// Evidence read for the draft: its values converted to SI with their originals, the files it
/// is kept as under `evidence/materials/` with their bytes as they arrived, and what was read.
struct Read {
    imported: Vec<Imported>,
    files: Vec<(String, Vec<u8>)>,
    said: String,
    /// The grade and lot the evidence states for its material, when it states one.
    grade: Option<Grade>,
}

/// The coupon table the entered rows make: the header with the units, then each row as typed.
fn coupon_table(rows: &[String]) -> String {
    let mut text = format!("{}\n", material_import::COUPON_HEADER);
    for row in rows {
        text.push_str(row.trim());
        text.push('\n');
    }
    text
}

fn samples_text(rows: &[String]) -> String {
    if rows.is_empty() {
        return "no sample entered".to_owned();
    }
    format!(
        "{} sample(s) · {} · {}",
        rows.len(),
        material_import::COUPON_HEADER,
        rows.join(" · ")
    )
}

/// The member a piece of evidence named `name` is kept as, with its extension.
fn evidence_path(name: &str, extension: &str) -> Result<String, String> {
    if !library::valid_id(name) {
        return Err(format!(
            "{name:?} is no Evidence name: lower-case letters, digits and dashes, such as coupon-c1"
        ));
    }
    Ok(format!("{EVIDENCE}{name}.{extension}"))
}

/// A fit may cite a table already imported for a material. Never replace
/// evidence under an existing name, or publish only part of a new study.
fn fit_edit(session: &Session, files: &[(String, Vec<u8>)]) -> Result<Edit, String> {
    let mut edits = Vec::new();
    for (path, bytes) in files {
        may_keep(session, &[], path, bytes)?;
        if session.bytes_of(path).is_none() {
            edits.push(Edit::Source { path: path.clone(), bytes: bytes.clone() });
        }
    }
    if edits.is_empty() {
        return Err("This coupon fit is already kept. Nothing changed.".into());
    }
    Ok(Edit::Batch(edits))
}

/// An inspection is always of the kept revision, even after undo or a
/// project switch. Compare the stored fit with a fresh fit of its original
/// measurements and the named hold-out set before showing a verdict.
fn kept_fit(session: &Session, name: &str) -> Result<Option<coupons::Fit>, String> {
    let path = evidence_path(name, "fit.json")?;
    let Some(bytes) = session.bytes_of(&path) else {
        return Ok(None);
    };
    let fit = coupons::Fit::from_json(bytes)?;
    let input = |extension| {
        let path = evidence_path(name, extension)?;
        session.bytes_of(&path).ok_or_else(|| format!("Missing {path}"))
    };
    let table = std::str::from_utf8(input("csv")?).map_err(|error| error.to_string())?;
    let rows = lince_specimen::properties::material::read_csv(table)?;
    let metadata = lince_specimen::properties::material::read_metadata(input("json")?)?;
    let held: Vec<_> = fit.residuals.iter().map(|r| r.sample_id.as_str()).collect();
    let checked = coupons::fit_density(&rows, &metadata, &held)?;
    if fit != coupons::Fit::from_json(&checked.to_json())? {
        return Err(format!("{path} disagrees with the recorded measurements"));
    }
    Ok(Some(fit))
}

/// A coupon table and its metadata read as a measured density.
fn coupons(
    name: &str,
    table: Vec<u8>,
    metadata: Vec<u8>,
    valid_k: (f64, f64),
    revision: &str,
) -> Result<Read, String> {
    let (csv_path, json_path) = (evidence_path(name, "csv")?, evidence_path(name, "json")?);
    let text = std::str::from_utf8(&table).map_err(|_| "a coupon table is UTF-8 text")?;
    let read = material_import::import_coupons(text, &metadata, &csv_path, valid_k, revision)?;
    let said = format!(
        "density {} ± {} kg/m3 measured on {} coupon(s), band {}–{} kg/m³, kept as {csv_path} \
         and {json_path}",
        read.imported.si.value,
        read.imported.si.uncertainty.unwrap_or(f64::NAN),
        read.coupons,
        read.band.low_kg_m3,
        read.band.high_kg_m3
    );
    Ok(Read {
        imported: vec![read.imported],
        files: vec![(csv_path, table), (json_path, metadata)],
        said,
        grade: None,
    })
}

/// The rows an offline supplier pack states for `material`.
fn pack(name: &str, bytes: Vec<u8>, material: &str, revision: &str) -> Result<Read, String> {
    let path = evidence_path(name, "json")?;
    if material.trim().is_empty() {
        return Err("name the pack's material in Pack material".into());
    }
    let pack = Pack::import(&bytes)?;
    let imported = material_import::import_material(&pack, material.trim(), revision, &path)?;
    let grade = material_import::import_grade(&pack, material.trim(), &path)?;
    let mut said = format!(
        "{} row(s) of {} from pack {}, kept as {path}",
        imported.len(),
        material.trim(),
        pack.revision
    );
    if let Some(g) = &grade {
        said.push_str(&format!(", linked to grade {} lot {}", g.grade, g.lot));
    }
    Ok(Read {
        imported,
        files: vec![(path, bytes)],
        said,
        grade,
    })
}

/// The bytes `typed` names: a member of the project, else a file on this computer, within the
/// evidence bound.
fn evidence_bytes(session: &Session, typed: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(
            "name a file in Evidence file: a file on this computer, or a project member such as \
             evidence/materials/coupon-c1.csv"
                .into(),
        );
    }
    let bytes = match session.bytes_of(typed) {
        Some(bytes) => bytes.to_vec(),
        None => {
            let file = std::fs::File::open(crate::place_form::path(typed))
                .map_err(|e| format!("{typed} cannot be read: {e}"))?;
            let mut bytes = Vec::new();
            file.take(MAX_EVIDENCE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{typed} cannot be read: {e}"))?;
            bytes
        }
    };
    if bytes.len() > MAX_EVIDENCE_BYTES {
        return Err(format!("{typed} is above the {MAX_EVIDENCE_BYTES} bytes evidence may hold"));
    }
    Ok(bytes)
}

/// Whether `path` may keep `bytes`: it is new, or already keeps exactly these. Evidence a revision
/// cites is never replaced by other bytes under the same name.
fn may_keep(
    session: &Session,
    pending: &[(String, Vec<u8>)],
    path: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let held = session.bytes_of(path).or_else(|| {
        pending
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, b)| b.as_slice())
    });
    match held {
        Some(held) if held != bytes => Err(format!(
            "{path} already keeps other evidence, which a revision may cite: name this evidence \
             differently in Evidence name"
        )),
        _ => Ok(()),
    }
}

/// Takes what `read` holds into the draft of `id`@`revision`, or says why not; nothing is
/// published yet. Whether it was taken.
fn take_in(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    m: &Rc<Materials>,
    id: &str,
    revision: &str,
    read: Result<Read, String>,
) -> bool {
    let taken = (|| -> Result<(MaterialRevision, Read, bool), String> {
        let read = read?;
        if !library::valid_id(id) {
            return Err(format!(
                "{id:?} is no material id: lower-case letters, digits and dashes"
            ));
        }
        let continuing = m
            .draft
            .borrow()
            .as_ref()
            .is_some_and(|d| d.id == id && d.revision == revision);
        let pending = if continuing {
            m.evidence.borrow().clone()
        } else {
            Vec::new()
        };
        let session = shared.session.borrow();
        for (path, bytes) in &read.files {
            may_keep(&session, &pending, path, bytes)?;
        }
        let mut draft = match m.draft.borrow().clone() {
            Some(d) if continuing => d,
            _ => MaterialRevision::new(id, revision)?,
        };
        for imported in &read.imported {
            draft.accept_imported(imported)?;
            if let Source::Measured { coupon } = &imported.si.source {
                let (_, bytes) = read.files.iter().find(|(path, _)| path == coupon)
                    .ok_or_else(|| format!("Missing imported coupon {coupon}"))?;
                let hash = lince_ailuros_project::session::sha256_hex(bytes);
                draft.pin_evidence(&imported.si.name, &hash)?;
            }
        }
        if let Some(stated) = &read.grade {
            if let Some(linked) = &draft.grade
                && linked != stated
            {
                return Err(format!(
                    "the draft is linked to grade {} lot {}, and this evidence states grade {} \
                     lot {}: another lot is another revision",
                    linked.grade, linked.lot, stated.grade, stated.lot
                ));
            }
            draft.link_grade(stated.clone())?;
        }
        Ok((draft, read, continuing))
    })();
    match taken {
        Ok((draft, read, continuing)) => {
            let mut evidence = m.evidence.borrow_mut();
            if !continuing {
                evidence.clear();
            }
            for (path, bytes) in read.files {
                if !evidence.iter().any(|(p, _)| *p == path) {
                    evidence.push((path, bytes));
                }
            }
            drop(evidence);
            *m.draft.borrow_mut() = Some(draft);
            show_draft(w, m);
            view.say(w, format!("Entered, not accepted: {}.", read.said));
            true
        }
        Err(why) => {
            view.say(w, format!("Refused: {why}. Nothing is entered."));
            false
        }
    }
}

/// Publishes the draft by `change` with the evidence its imported values came from, as one
/// guarded edit; on success the draft is done.
fn publish_draft(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    m: &Rc<Materials>,
    what: &str,
    change: &Change,
) {
    let evidence = m.evidence.borrow().clone();
    let checked = (|| -> Result<Vec<(String, Vec<u8>)>, String> {
        let session = shared.session.borrow();
        let mut kept = Vec::new();
        for (path, bytes) in &evidence {
            may_keep(&session, &[], path, bytes)?;
            // A file the project already keeps byte for byte is cited, not written again.
            if session.bytes_of(path).is_none() {
                kept.push((path.clone(), bytes.clone()));
            }
        }
        Ok(kept)
    })();
    let kept = match checked {
        Ok(kept) => kept,
        Err(why) => return view.say(w, format!("Refused: {why}. Nothing changed.")),
    };
    if publish_with(w, view, shared, what, std::slice::from_ref(change), &kept) {
        m.draft.borrow_mut().take();
        m.evidence.borrow_mut().clear();
        show_draft(w, m);
    }
}

/// Applies `changes` in order to the project's material document, with each piece of `evidence`
/// written as its own new member, as one guarded edit: all of it or, on the first refusal,
/// nothing. Whether it landed.
fn publish_with(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    what: &str,
    changes: &[Change],
    evidence: &[(String, Vec<u8>)],
) -> bool {
    let read = project_library(&shared.session.borrow());
    let mut library = match read {
        Ok(library) => library,
        Err(why) => {
            view.say(w, format!("Refused: {why}."));
            return false;
        }
    };
    for change in changes {
        if let Err(why) = library.apply(change) {
            view.say(w, format!("Refused: {why}. Nothing changed."));
            return false;
        }
    }
    bind_evidence(&shared.session.borrow(), &mut library);
    let bytes = library.write();
    let document = Edit::Source {
        path: library::PATH.to_owned(),
        bytes: bytes.clone(),
    };
    let edit = if evidence.is_empty() {
        document
    } else {
        let mut edits: Vec<Edit> = evidence
            .iter()
            .map(|(path, bytes)| Edit::Source {
                path: path.clone(),
                bytes: bytes.clone(),
            })
            .collect();
        edits.push(document);
        Edit::Batch(edits)
    };
    let mut edits = vec![edit];
    if let Err(why) = paths::propagate(&shared.session.borrow(), &library, &mut edits, &mut Vec::new()) {
        view.say(w, format!("Refused · {why}"));
        return false;
    }
    super::super::apply_edit(w, view, shared, what, Edit::Batch(edits));
    let session = shared.session.borrow();
    session.bytes_of(library::PATH) == Some(bytes.as_slice())
        && evidence
            .iter()
            .all(|(path, kept)| session.bytes_of(path) == Some(kept.as_slice()))
}

/// `Preview material`: what assigning the typed revision does to the open part. Nothing changes.
fn preview(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    m: &Rc<Materials>,
    typed: &str,
    at: &str,
    part: &str,
) {
    let refuse = |w: &mut World, why: String| {
        m.pending.borrow_mut().take();
        w.set(m.effect, Arc::from(format!("Refused: {why}.")));
    };
    let Some(shared) = view.shared(w) else {
        return refuse(w, "open or start a project first".into());
    };
    let path = match target(&shared, editor, part) {
        Ok(path) => path,
        Err(why) => return refuse(w, why),
    };
    let found = (|| -> Result<(Assignment, String), String> {
        let assigned = Assigned::parse(typed)?;
        let at_k = kelvin(at)?;
        let session = shared.session.borrow();
        let mut library = project_library(&session)?;
        if library.assigned(&path) == Some(&assigned) {
            return Err(format!("{path} already has {}", assigned.identity()));
        }
        let volume = volume_m3(&session, &path)?;
        let effect = library::effect(&library, &path, &assigned, volume, at_k)?;
        library.apply(&Change::Assign { region: path.clone(), assigned: assigned.clone() })?;
        let mut edits = vec![Edit::Source { path: library::PATH.into(), bytes: library.write() }];
        let mut lines = vec![effect.summary()];
        paths::propagate(&session, &library, &mut edits, &mut lines)?;
        Ok((Assignment {
            owner: Rc::downgrade(&shared.session),
            generation: session.generation(),
            region: path,
            assigned,
            edit: Edit::Batch(edits),
        }, lines.join(" · ")))
    })();
    match found {
        Ok((proposal, text)) => {
            *m.pending.borrow_mut() = Some(proposal);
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
    let Some(proposal) = m.pending.borrow_mut().take() else {
        return view.say(w, "There is nothing to accept. Preview a material first.");
    };
    w.set(m.effect, Arc::from("no material previewed"));
    if !proposal.current(&shared) {
        return view.say(w, "The project changed. Preview the material again.");
    }
    let what = format!("Assign {} to {}", proposal.assigned.identity(), proposal.region);
    super::super::apply_edit(w, view, &shared, &what, proposal.edit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_specimen::properties::material::query;

    #[test]
    fn a_part_needs_independent_current_coupon_bytes_in_compatible_units() {
        use lince_ailuros_package::Role;
        use lince_ailuros_project::session::Seed;

        const RUN: &str = "evidence/elastic-run.txt";
        const OBS: &str = "evidence/tension.tsv";
        const REGION: &str = "mechanical/bar.json";
        const PROP: &str = "youngs_modulus";
        const COUPON: &str = "youngs_modulus.coupon";
        let home = tempfile::tempdir().unwrap();
        let (mut s, _) = Session::new_project_in(home.path(), "Elastic", Seed::Sheet).unwrap();
        let constants = "120, 40, 40 GPa";
        let observations = b"sample\tYoung GPa\tuncertainty GPa\nA\t102\t1.1\n";
        let write = |s: &mut Session, path: &str, bytes: &[u8]| {
            s.stage_source(path, bytes.to_vec(), Role::Source).unwrap();
        };
        write(&mut s, RUN, constants.as_bytes());
        write(&mut s, OBS, observations);
        write(&mut s, "evidence/copy.txt", constants.as_bytes());

        // Isotropic cubic solid: lambda = mu = 40 GPa gives E = 100 GPa.
        let predicted = predict::elastic(
            &crystal(constants).unwrap(), constants, RUN, "1", (280., 320.), 30e-6,
        ).unwrap();
        let build = |s: &mut Session, path: &str, value: f64, unit: &str| {
            let mut m = MaterialRevision::new("alloy", "1").unwrap();
            for p in &predicted {
                m.accept_imported(p).unwrap();
                pin_source(s, &mut m, &p.si.name).unwrap();
            }
            m.accept(library::entered(
                COUPON, value, unit, Some(1.1), (280., 320.),
                Source::Measured { coupon: path.to_owned() }, "1",
            ).unwrap()).unwrap();
            pin_source(s, &mut m, COUPON).unwrap();
            let mut lib = Library::default();
            lib.apply(&Change::Start(m)).unwrap();
            lib.apply(&Change::Assign {
                region: REGION.into(), assigned: Assigned::parse("alloy@1").unwrap(),
            }).unwrap();
            write(s, library::PATH, &lib.write());
        };
        let read = |s: &Session| property_of(s, REGION, PROP, None, OperatingPoint::at(293.15));
        for (path, value, unit, problem) in [
            (RUN, 102., "GPa", "itself"),
            ("evidence/copy.txt", 102., "GPa", "copies"),
            (OBS, 100e9, "kg/m3", "needs Pa"),
            (OBS, 103., "GPa", "more than twice"),
        ] {
            build(&mut s, path, value, unit);
            let result = read(&s);
            assert!(result.answer.value().is_none() && result.summary().contains(problem),
                "{}", result.summary());
        }
        build(&mut s, OBS, 102., "GPa");
        assert!((read(&s).answer.value().unwrap() - 100e9).abs() < 1.);
        // Studies read the same project-bound material as the part inspector.
        let study = |s: &Session| {
            let lib = project_library(s).unwrap();
            let m = lib.revision(lib.assigned(REGION).unwrap()).unwrap();
            query(m, PROP, None, 293.15)
        };
        assert_eq!(study(&s), read(&s).answer);
        write(&mut s, OBS, b"changed test record");
        let measured = property_of(&s, REGION, COUPON, None, OperatingPoint::at(293.15));
        assert!(measured.answer.value().is_none() && measured.summary().contains("changed measurement"));
        assert!(read(&s).summary().contains("has changed"));
        assert!(study(&s).value().is_none());
        write(&mut s, OBS, observations);
        assert!(study(&s).value().is_some());
        assert!(s.unstage_source(RUN).is_some());
        assert!(read(&s).summary().contains("requires the project evidence"));
        assert!(study(&s).value().is_none());
    }

    #[test]
    fn a_coupon_verdict_needs_the_same_measurements_and_cannot_replace_a_failed_study() {
        use lince_ailuros_package::Role;
        use lince_ailuros_project::session::Seed;
        use lince_specimen::properties::material::{read_csv, read_metadata};

        let home = tempfile::tempdir().unwrap();
        let (mut s, _) = Session::new_project_in(home.path(), "Samples", Seed::Sheet).unwrap();
        let table = coupon_table(&[
            "C1,100,20,2,9.96".into(),
            "C2,100,20,2,10.04".into(),
            "C3,200,20,2,20.08".into(),
            "C4,100,20,2,11.50".into(),
        ]);
        let metadata = br#"{"source":"synthetic","revision":1,"temperature_C":23,"absolute_bounds":{"length_mm":0.01,"width_mm":0.01,"thickness_mm":0.01,"mass_g":0.01},"conditioning":"48 h at 23 C","calibration":"C12 and B3"}"#;
        let mut fit = coupons::fit_density(
            &read_csv(&table).unwrap(), &read_metadata(metadata).unwrap(), &["C3", "C4"],
        ).unwrap();
        assert!(!fit.passed);
        assert!((fit.density_kg_m3 - 2500.).abs() < 1e-8);
        assert!(fit.residuals[0].extrapolated && fit.residuals[0].holds);
        assert!(!fit.residuals[1].extrapolated && !fit.residuals[1].holds);
        let mut files = vec![
            (evidence_path("test", "csv").unwrap(), table.into_bytes()),
            (evidence_path("test", "json").unwrap(), metadata.to_vec()),
            (evidence_path("test", "fit.json").unwrap(), fit.to_json()),
        ];
        // An imported table can be cited again, but its bytes must survive Undo.
        let (table_path, csv) = files[0].clone();
        s.stage_source(&table_path, csv.clone(), Role::Source).unwrap();
        let original = s.read_set();
        let edit = fit_edit(&s, &files).unwrap();
        let preview = s.preview(&edit).unwrap();
        assert_eq!(preview.sources.len(), 2);
        s.apply(preview).unwrap();
        let kept = kept_fit(&s, "test").unwrap().unwrap();
        assert_eq!(kept.text(), fit.text());
        assert!(fit_edit(&s, &files).is_err());
        fit.passed = true;
        files[2].1 = fit.to_json();
        assert!(fit_edit(&s, &files).unwrap_err().contains("already keeps"));
        assert_eq!(kept_fit(&s, "test").unwrap().unwrap(), kept);
        s.undo().unwrap();
        assert_eq!(s.read_set(), original);
        assert_eq!(kept_fit(&s, "test").unwrap(), None);
        s.redo().unwrap();
        assert_eq!(kept_fit(&s, "test").unwrap().unwrap(), kept);
        // A valid JSON shape cannot attest a forged pass on reopen.
        let (path, forged) = files.pop().unwrap();
        s.stage_source(&path, forged, Role::Source).unwrap();
        assert!(kept_fit(&s, "test").unwrap_err().contains("disagrees"));
        assert_eq!(s.bytes_of(&table_path), Some(csv.as_slice()));
    }

    /// 06, "Store curves and direction-dependent values where needed": what `Property curve` and
    /// `Property axis` enter is answered inside the curve, along the axis, and nowhere else.
    #[test]
    fn a_typed_curve_and_axis_answer_inside_their_points_and_along_their_axis() {
        let valid = (273.15, 373.15);
        let curve = curve_of("20 °C: 2.1e9; 80 °C: 1.5e9", "Pa", valid).expect("a curve");
        let Relation::Table { input_unit, output_unit, points } = &curve else {
            panic!("a table, got {curve:?}");
        };
        assert_eq!((input_unit.as_str(), output_unit.as_str()), ("K", "Pa"));
        assert_eq!(points.len(), 2);
        assert!((points[0][0] - 293.15).abs() < 1e-9 && points[0][1] == 2.1e9);
        assert!((points[1][0] - 353.15).abs() < 1e-9 && points[1][1] == 1.5e9);
        for bad in ["20 °C 2.1e9", "20 °C: x", "80 °C: 1; 20 °C: 2", "120 °C: 1"] {
            assert!(curve_of(bad, "Pa", valid).is_err(), "{bad}");
        }
        assert!(pair("pa12@1 + steel@2").is_ok());
        assert!(pair("pa12@1").is_err());

        let mut m = MaterialRevision::new("pa12-printed", "1").unwrap();
        m.accept(
            library::entered(
                "stiffness",
                1.8e9,
                "Pa",
                Some(5e7),
                valid,
                Source::Supplier {
                    reference: "datasheet PA12 2025".into(),
                },
                "1",
            )
            .unwrap(),
        )
        .unwrap();
        m.relate("stiffness", curve).unwrap();
        m.direct("stiffness", direction("1,0,0").unwrap().unwrap()).unwrap();
        let mid = query(&m, "stiffness", Some([1., 0., 0.]), 323.15);
        assert!((mid.value().expect("inside the curve") - 1.8e9).abs() < 1.);
        assert!(query(&m, "stiffness", Some([1., 0., 0.]), 363.15).value().is_none());
        assert!(query(&m, "stiffness", Some([0., 1., 0.]), 323.15).value().is_none());
    }
}
