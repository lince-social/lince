use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::connectors::{self, Connectors};
use lince_ailuros_project::objects::{ObjectRef, Quantity};
use lince_ailuros_project::release::{Delivery, Drawing, MaterialUse, ToleranceNote};
use lince_ailuros_project::removals::{self, Removals};
use lince_ailuros_project::session::Session;
use lince_scene::ids::SlotId;
use lince_world::cad::exchange as x;
use lince_world::cad::history::{self as cad, Built, Feature, FeatureId, FeatureKind, History};
use lince_world::cad::sketch::{Curve, Rule};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Fine,
    Medium,
    Coarse,
    VeryCoarse,
}

const LINEAR_RANGES: [f64; 8] = [3., 6., 30., 120., 400., 1000., 2000., 4000.];

impl Class {
    pub(crate) fn parse(text: &str) -> Result<Class, String> {
        let t = text.trim().to_ascii_lowercase();
        let letter = t
            .strip_prefix("iso 2768-")
            .or_else(|| t.strip_prefix("iso2768-"))
            .unwrap_or(&t);
        match letter {
            "f" => Ok(Class::Fine),
            "m" => Ok(Class::Medium),
            "c" => Ok(Class::Coarse),
            "v" => Ok(Class::VeryCoarse),
            _ => Err(format!(
                "Tolerance class {:?} is no ISO 2768-1 class: type f (fine), m (medium), c \
                 (coarse) or v (very coarse)",
                text.trim()
            )),
        }
    }

    pub(crate) fn letter(self) -> char {
        match self {
            Class::Fine => 'f',
            Class::Medium => 'm',
            Class::Coarse => 'c',
            Class::VeryCoarse => 'v',
        }
    }

    pub(crate) fn name(self) -> String {
        format!("ISO 2768-{}", self.letter())
    }

    pub(crate) fn linear(self, nominal: f64) -> Result<f64, String> {
        let row: [Option<f64>; 8] = match self {
            Class::Fine => [
                Some(0.05),
                Some(0.05),
                Some(0.1),
                Some(0.15),
                Some(0.2),
                Some(0.3),
                Some(0.5),
                None,
            ],
            Class::Medium => [0.1, 0.1, 0.2, 0.3, 0.5, 0.8, 1.2, 2.].map(Some),
            Class::Coarse => [0.2, 0.3, 0.5, 0.8, 1.2, 2., 3., 4.].map(Some),
            Class::VeryCoarse => [
                None,
                Some(0.5),
                Some(1.),
                Some(1.5),
                Some(2.5),
                Some(4.),
                Some(6.),
                Some(8.),
            ],
        };
        if !(0.5..=4000.).contains(&nominal) {
            return Err(format!(
                "{} mm is outside the 0.5 mm to 4000 mm ISO 2768-1 gives general tolerances for: \
                 state its tolerance on the part, or change the dimension",
                round(nominal)
            ));
        }
        let at = LINEAR_RANGES
            .iter()
            .position(|upper| nominal <= *upper)
            .unwrap_or(LINEAR_RANGES.len() - 1);
        row[at].ok_or_else(|| {
            format!(
                "{} gives no general tolerance for {} mm (ISO 2768-1 Table 1): choose another \
                 class",
                self.name(),
                round(nominal)
            )
        })
    }

    pub(crate) fn radius(self, nominal: f64) -> Result<f64, String> {
        if nominal < 0.5 {
            return Err(format!(
                "a {} mm radius or chamfer is below the 0.5 mm ISO 2768-1 Table 2 starts at",
                round(nominal)
            ));
        }
        let fine = matches!(self, Class::Fine | Class::Medium);
        Ok(match (nominal <= 3., nominal <= 6., fine) {
            (true, _, true) => 0.2,
            (true, _, false) => 0.4,
            (false, true, true) => 0.5,
            (false, true, false) => 1.,
            (false, false, true) => 1.,
            (false, false, false) => 2.,
        })
    }

    pub(crate) fn angular(self, leg: Option<f64>) -> f64 {
        let minutes: [f64; 5] = match self {
            Class::Fine | Class::Medium => [60., 30., 20., 10., 5.],
            Class::Coarse => [90., 60., 30., 15., 10.],
            Class::VeryCoarse => [180., 120., 60., 30., 20.],
        };
        let at = match leg {
            Some(l) if l <= 10. => 0,
            Some(l) if l <= 50. => 1,
            Some(l) if l <= 120. => 2,
            Some(l) if l <= 400. => 3,
            _ => 4,
        };
        minutes[at] / 60.
    }
}

pub(crate) fn round(value: f64) -> f64 {
    let r = (value * 1e6).round() / 1e6;
    if r == 0. { 0. } else { r }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Linear,
    Radius,
    Angle(Option<f64>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Length {
    pub(crate) id: String,
    pub(crate) view: String,
    pub(crate) label: String,
    pub(crate) note: ToleranceNote,
    pub(crate) endpoints: Option<[f64; 4]>,
    pub(crate) method: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PartSheet {
    pub(crate) part: String,
    pub(crate) drawing: Drawing,
    pub(crate) lengths: Vec<Length>,
    pub(crate) views: Vec<lince_ailuros_project::release::sheet::View>,
    pub(crate) cut: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawings {
    pub(crate) class: Class,
    pub(crate) sheets: Vec<PartSheet>,
    pub(crate) assembly: Option<Drawing>,
    pub(crate) unresolved: Vec<String>,
}

impl Drawings {
    pub(crate) fn empty(class: Class) -> Drawings {
        Drawings {
            class,
            sheets: Vec::new(),
            assembly: None,
            unresolved: Vec::new(),
        }
    }

    pub(crate) fn cut_list(&self) -> Vec<String> {
        self.sheets.iter().map(|s| s.cut.clone()).collect()
    }
}

pub(crate) fn sheet_name(part: &str) -> &str {
    part.strip_prefix("mechanical/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .unwrap_or(part)
}

pub(crate) fn draw(
    session: &Session,
    regions: &[(String, Option<MaterialUse>)],
    quantities: &BTreeMap<String, usize>,
    class: Class,
) -> Drawings {
    let mut drawings = Drawings::empty(class);
    for (part, material) in regions {
        let quantity = quantities.get(part).copied().unwrap_or(1);
        match sheet(session, part, material.as_ref(), quantity, class) {
            Ok((sheet, unresolved)) => {
                drawings
                    .unresolved
                    .extend(unresolved.into_iter().map(|why| format!("{part}: {why}")));
                drawings.sheets.push(sheet);
            }
            Err(why) => drawings.unresolved.push(format!("{part}: no drawing: {why}")),
        }
    }
    drawings
}

struct Resolved<'a> {
    built: &'a Built,
    id: FeatureId,
}

impl Resolved<'_> {
    fn get(&self, name: &str) -> Option<f64> {
        self.built
            .resolved
            .get(&format!("{}/{name}", self.id.0))
            .map(|p| p.value)
    }

    fn all(&self) -> Vec<(String, f64, String)> {
        let prefix = format!("{}/", self.id.0);
        self.built
            .resolved
            .iter()
            .filter_map(|(key, p)| {
                key.strip_prefix(&prefix)
                    .map(|name| (name.to_owned(), p.value, p.unit.clone()))
            })
            .collect()
    }
}

#[derive(Default)]
struct Context {
    level: BTreeMap<FeatureId, f64>,
    profiles: BTreeMap<FeatureId, (f64, f64, f64)>,
    body: Option<(f64, f64, f64, f64)>,
    holes: BTreeMap<cad::Reference, ([f64; 2], f64)>,
    flanges: BTreeMap<FeatureId, f64>,
}

fn face_view(built: &Built, feature: &Feature) -> String {
    match feature.inputs.first() {
        Some(face) => match built.frames.get(face) {
            Some(frame) if frame.horizontal() => "plan".to_owned(),
            _ => format!("view on {face}"),
        },
        None => "plan".to_owned(),
    }
}

fn place(
    feature: &Feature,
    name: &str,
    value: f64,
    p: &Resolved<'_>,
    built: &Built,
    context: &Context,
) -> (String, Option<[f64; 4]>, Kind) {
    let at = |x0: f64, y0: f64, x1: f64, y1: f64| Some([x0, y0, x1, y1].map(round));
    let x = p.get("x_mm").unwrap_or(0.);
    let y = p.get("y_mm").unwrap_or(0.);
    let plan = || "plan".to_owned();
    match (feature.kind, name) {
        (FeatureKind::Plane, "offset_mm") => ("front".to_owned(), at(0., 0., 0., value), Kind::Linear),
        (FeatureKind::Sketch, "width_mm") => {
            let d = p.get("depth_mm").unwrap_or(0.);
            (plan(), at(-value / 2., -d / 2., value / 2., -d / 2.), Kind::Linear)
        }
        (FeatureKind::Sketch, "depth_mm") => {
            let w = p.get("width_mm").unwrap_or(0.);
            (plan(), at(w / 2., -value / 2., w / 2., value / 2.), Kind::Linear)
        }
        (FeatureKind::Extrude, "height_mm") => {
            let profile = feature.inputs.first().and_then(|r| context.profiles.get(&r.feature));
            match profile {
                Some((w, _, z)) => (
                    "front".to_owned(),
                    at(w / 2., *z, w / 2., z + value),
                    Kind::Linear,
                ),
                None => ("front".to_owned(), None, Kind::Linear),
            }
        }
        (FeatureKind::Cut | FeatureKind::Hole, _) => {
            let view = face_view(built, feature);
            let w = p.get("width_mm").unwrap_or(0.);
            let d = p.get("depth_mm").unwrap_or(0.);
            let r = p.get("diameter_mm").unwrap_or(0.) / 2.;
            match (feature.kind, name) {
                (FeatureKind::Cut, "width_mm") => {
                    (view, at(x - w / 2., y - d / 2., x + w / 2., y - d / 2.), Kind::Linear)
                }
                (FeatureKind::Cut, "depth_mm") => {
                    (view, at(x + w / 2., y - d / 2., x + w / 2., y + d / 2.), Kind::Linear)
                }
                (FeatureKind::Hole, "diameter_mm") => (view, at(x - r, y, x + r, y), Kind::Linear),
                (FeatureKind::Hole, "depth_mm") => {
                    ("section A-A".to_owned(), at(x, 0., x, -value), Kind::Linear)
                }
                (_, "x_mm") => (view, at(0., y, x, y), Kind::Linear),
                (_, "y_mm") => (view, at(x, 0., x, y), Kind::Linear),
                _ => (view, None, Kind::Linear),
            }
        }
        (FeatureKind::Fillet, "radius_mm") => (plan(), None, Kind::Radius),
        (FeatureKind::Chamfer, "distance_mm") => (plan(), None, Kind::Radius),
        (FeatureKind::Shell, "thickness_mm") => match context.body {
            Some((w, _, _, top)) => (
                "section A-A".to_owned(),
                at(w / 2. - value, top, w / 2., top),
                Kind::Linear,
            ),
            None => ("section A-A".to_owned(), None, Kind::Linear),
        },
        (FeatureKind::Pattern, _) => {
            let source = feature.inputs.first().and_then(|r| context.holes.get(r));
            let count = p.get("count").unwrap_or(2.);
            let spacing = p.get("spacing_mm").unwrap_or(0.);
            let turn = p.get("direction_deg").unwrap_or(0.).to_radians();
            match (name, source) {
                ("spacing_mm", Some(([cx, cy], _))) => (
                    plan(),
                    at(*cx, *cy, cx + value * turn.cos(), cy + value * turn.sin()),
                    Kind::Linear,
                ),
                ("direction_deg", _) => (
                    plan(),
                    None,
                    Kind::Angle(Some(spacing * (count - 1.)).filter(|l| *l > 0.)),
                ),
                _ => (plan(), None, Kind::Linear),
            }
        }
        (FeatureKind::Mirror, "plane_x_mm") => (plan(), at(0., 0., value, 0.), Kind::Linear),
        (FeatureKind::Section, "offset_mm") => (
            section_view(feature),
            None,
            Kind::Linear,
        ),
        (FeatureKind::Sheet, "width_mm") => {
            let blank = built.sheets.get(&feature.id).and_then(|s| s.flat().ok());
            match blank {
                Some(flat) => (
                    "flat pattern".to_owned(),
                    at(flat.length, 0., flat.length, value),
                    Kind::Linear,
                ),
                None => ("flat pattern".to_owned(), None, Kind::Linear),
            }
        }
        (FeatureKind::Sheet, _) => ("folded".to_owned(), None, Kind::Linear),
        (FeatureKind::Flange, "radius_mm") => ("folded".to_owned(), None, Kind::Radius),
        (FeatureKind::Flange, "angle_deg") => {
            let before = feature.inputs.first().and_then(|r| context.flanges.get(&r.feature));
            let leg = match (before, p.get("length_mm")) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.copied().or(b),
            };
            ("folded".to_owned(), None, Kind::Angle(leg))
        }
        (FeatureKind::Flange, _) => ("folded".to_owned(), None, Kind::Linear),
        (FeatureKind::DatumPlane | FeatureKind::DatumAxis, n) if n.ends_with("_deg") => {
            let leg = context.body.map(|(w, d, _, _)| w.min(d));
            ("datums".to_owned(), None, Kind::Angle(leg))
        }
        (FeatureKind::DatumPlane | FeatureKind::DatumAxis, _) => {
            ("datums".to_owned(), None, Kind::Linear)
        }
        (FeatureKind::Revolve, _) => ("front".to_owned(), None, Kind::Angle(None)),
        (_, n) if n.ends_with("_deg") => (plan(), None, Kind::Angle(None)),
        _ => (plan(), None, Kind::Linear),
    }
}

fn section_view(feature: &Feature) -> String {
    format!("section {}", feature.id.0)
}

fn feature_label(history: &History, feature: &Feature) -> String {
    match history.names.get(&feature.id) {
        Some(name) => format!("{name} ({})", feature.kind.word()),
        None => format!("feature {} {}", feature.id.0, feature.kind.word()),
    }
}

fn method(feature: FeatureKind, name: &str, kind: Kind) -> &'static str {
    match (feature, name, kind) {
        (_, _, Kind::Angle(_)) => "protractor",
        (_, _, Kind::Radius) => "radius gauge",
        (FeatureKind::Hole, "diameter_mm", _) => "pin gauge",
        (FeatureKind::Hole, "depth_mm", _) => "depth gauge",
        (FeatureKind::Sheet, "thickness_mm", _) | (FeatureKind::Shell, _, _) => "micrometer",
        _ => "caliper",
    }
}

#[allow(clippy::too_many_arguments)]
fn length(
    part: &ObjectRef,
    id: String,
    class: Class,
    view: String,
    label: String,
    value: f64,
    unit: &str,
    kind: Kind,
    endpoints: Option<[f64; 4]>,
    method: &'static str,
) -> Result<Length, String> {
    let nominal = round(value.abs());
    let deviation = match kind {
        Kind::Linear => class.linear(nominal),
        Kind::Radius => class.radius(nominal),
        Kind::Angle(leg) => Ok(class.angular(leg)),
    }
    .map_err(|why| format!("{label}: {why}"))?;
    let note = ToleranceNote::new(
        part.clone(),
        Quantity::new(nominal, unit),
        Quantity::new(round(nominal - deviation), unit),
        Quantity::new(round(nominal + deviation), unit),
    )
    .map_err(|e| format!("{label}: {e}"))?;
    let endpoints = endpoints.filter(|[x0, y0, x1, y1]| {
        unit == "mm" && ((x1 - x0).hypot(y1 - y0) - nominal).abs() <= 1e-6 && nominal > 0.
    });
    Ok(Length {
        id,
        view,
        label,
        note,
        endpoints,
        method,
    })
}

fn value_of(history: &History, parameter: &cad::Parameter) -> f64 {
    match parameter.drives() {
        Some(name) => history
            .parameters
            .get(name)
            .map_or(parameter.value, |p| p.value),
        None => parameter.value,
    }
}

fn sheet(
    session: &Session,
    part: &str,
    material: Option<&MaterialUse>,
    quantity: usize,
    class: Class,
) -> Result<(PartSheet, Vec<String>), String> {
    let bytes = session
        .bytes_of(part)
        .ok_or_else(|| format!("the project does not hold {part}"))?;
    let history = cad::from_json(bytes)
        .map_err(|e| format!("it is not a part's feature history (04): {e}"))?;
    let built = cad::rebuild(&history)
        .map_err(|failures| format!("it does not rebuild: {}", cad::describe(&failures)))?;
    let reference = ObjectRef::source(session.project(), part).map_err(|e| e.to_string())?;
    let sheet = sheet_name(part);
    let revision = history.revision();
    let rev = revision.get(..12).unwrap_or(&revision);
    let mut lengths: Vec<Length> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut process: Vec<String> = Vec::new();
    let mut views: BTreeSet<String> = BTreeSet::new();
    let mut context = Context::default();
    let mut drills: Vec<String> = Vec::new();
    let mut stock: Option<([f64; 3], String)> = None;
    fn push(result: Result<Length, String>, lengths: &mut Vec<Length>, unresolved: &mut Vec<String>) {
        match result {
            Ok(l) => lengths.push(l),
            Err(why) => unresolved.push(why),
        }
    }

    for feature in history.features.iter().filter(|f| !f.suppressed) {
        let p = Resolved {
            built: &built,
            id: feature.id,
        };
        let label = feature_label(&history, feature);
        let intact =
            |bore: &cad::Reference, unresolved: &mut Vec<String>, process: &mut Vec<String>| {
                if built.drilled.contains_key(bore) {
                    return true;
                }
                if built.references.contains(bore) {
                    unresolved.push(format!(
                        "{label} · {bore} is clipped. Review the opening before drilling."
                    ));
                } else {
                    process.push(format!("{label} · {bore} removed by a later operation"));
                }
                false
            };
        if feature.kind == FeatureKind::Hole {
            let bore = cad::Reference::new(feature.id, "face", "bore");
            let centre = [p.get("x_mm").unwrap_or(0.), p.get("y_mm").unwrap_or(0.)];
            let d = p.get("diameter_mm").unwrap_or(0.);
            context.holes.insert(bore.clone(), (centre, d));
            if !intact(&bore, &mut unresolved, &mut process) {
                continue;
            }
        }
        for (name, value, unit) in p.all() {
            let bare = name
                .strip_suffix("_mm")
                .or_else(|| name.strip_suffix("_deg"))
                .unwrap_or(&name)
                .replace('_', " ");
            if unit != "mm" && unit != "deg" {
                notes.push(format!("{label} {bare} {}", round(value)));
                continue;
            }
            if value == 0.
                && (matches!(name.as_str(), "x_mm" | "y_mm" | "z_mm" | "offset_mm" | "plane_x_mm")
                    || unit == "deg")
            {
                continue;
            }
            let (view, endpoints, kind) = place(feature, &name, value, &p, &built, &context);
            let shown = if value < 0. {
                format!("{label} {bare} (−{})", round(-value))
            } else {
                format!("{label} {bare}")
            };
            views.insert(view.clone());
            push(
                length(
                    &reference,
                    format!("{sheet}.{}.{name}@{rev}", feature.id.0),
                    class,
                    view,
                    shown,
                    value,
                    if unit == "deg" { "°" } else { "mm" },
                    kind,
                    endpoints,
                    method(feature.kind, &name, kind),
                ),
                &mut lengths,
                &mut unresolved,
            );
        }

        match feature.kind {
            FeatureKind::Plane => {
                context.level.insert(feature.id, p.get("offset_mm").unwrap_or(0.));
            }
            FeatureKind::DatumPlane
                if p.get("tilt_deg").unwrap_or(0.) == 0. && p.get("turn_deg").unwrap_or(0.) == 0. =>
            {
                context.level.insert(feature.id, p.get("z_mm").unwrap_or(0.));
            }
            FeatureKind::Sketch => {
                let z = feature
                    .inputs
                    .first()
                    .and_then(|r| context.level.get(&r.feature))
                    .copied()
                    .unwrap_or(0.);
                if let (Some(w), Some(d)) = (p.get("width_mm"), p.get("depth_mm")) {
                    context.profiles.insert(feature.id, (w, d, z));
                }
            }
            FeatureKind::Extrude => {
                let profile = feature
                    .inputs
                    .first()
                    .and_then(|r| context.profiles.get(&r.feature))
                    .copied();
                if let (Some((w, d, z)), Some(h)) = (profile, p.get("height_mm")) {
                    context.body = Some((w, d, z, z + h));
                    views.insert("front".to_owned());
                }
                if let Some(scale) = p.get("top_scale").filter(|s| *s != 1.) {
                    process.push(format!(
                        "{label}: tapered, its top section {} of its base",
                        round(scale)
                    ));
                }
            }
            FeatureKind::Hole => {
                let (x0, y0) = (p.get("x_mm").unwrap_or(0.), p.get("y_mm").unwrap_or(0.));
                let d = p.get("diameter_mm").unwrap_or(0.);
                let face = feature
                    .inputs
                    .first()
                    .map_or_else(String::new, |r| r.to_string());
                let depth = match p.get("depth_mm") {
                    Some(depth) => format!("{} mm deep", round(depth)),
                    None => "through".to_owned(),
                };
                drills.push(format!(
                    "⌀{} at ({}, {}) on {face}, {depth}",
                    round(d),
                    round(x0),
                    round(y0)
                ));
                views.insert("section A-A".to_owned());
            }
            FeatureKind::Pattern => {
                if let Some(([cx, cy], d)) = feature
                    .inputs
                    .first()
                    .and_then(|r| context.holes.get(r))
                    .copied()
                {
                    let count = p.get("count").unwrap_or(1.).max(1.) as u32;
                    let s = p.get("spacing_mm").unwrap_or(0.);
                    let turn = p.get("direction_deg").unwrap_or(0.).to_radians();
                    for k in 1..count {
                        let bore = cad::Reference::new(feature.id, "face", &format!("bore-{k}"));
                        let step = f64::from(k) * s;
                        let x = cx + step * turn.cos();
                        let y = cy + step * turn.sin();
                        context.holes.insert(bore.clone(), ([x, y], d));
                        if intact(&bore, &mut unresolved, &mut process) {
                            drills.push(format!(
                                "⌀{} at ({}, {}) ({label}, copy {k})",
                                round(d),
                                round(x),
                                round(y)
                            ));
                        }
                    }
                }
            }
            FeatureKind::Mirror => {
                if let Some(([cx, cy], d)) = feature
                    .inputs
                    .first()
                    .and_then(|r| context.holes.get(r))
                    .copied()
                {
                    let px = p.get("plane_x_mm").unwrap_or(0.);
                    let x = 2. * px - cx;
                    let bore = cad::Reference::new(feature.id, "face", "bore-mirror");
                    context.holes.insert(bore.clone(), ([x, cy], d));
                    if intact(&bore, &mut unresolved, &mut process) {
                        drills.push(format!(
                            "⌀{} at ({}, {}) ({label})",
                            round(d),
                            round(x),
                            round(cy)
                        ));
                    }
                }
            }
            FeatureKind::Shell => {
                if let Some(t) = p.get("thickness_mm") {
                    process.push(format!(
                        "{label}: pocket open at the top face, walls and floor {} mm",
                        round(t)
                    ));
                    views.insert("section A-A".to_owned());
                }
            }
            FeatureKind::Section => {
                views.insert(section_view(feature));
            }
            FeatureKind::Sheet | FeatureKind::Flange => {
                if let Some(l) = p.get("length_mm") {
                    context.flanges.insert(feature.id, l);
                }
            }
            FeatureKind::Drawing => {
                if let Some(drawing) = history.drawings.get(&feature.id) {
                    let view = format!("drawing {}", feature.id.0);
                    views.insert(view.clone());
                    let point = |i: usize| drawing.points.get(i).copied();
                    let line_length = |c: usize| match drawing.curves.get(c) {
                        Some(Curve::Line { a, b }) => match (point(*a), point(*b)) {
                            (Some(p), Some(q)) => Some((q[0] - p[0]).hypot(q[1] - p[1])),
                            _ => None,
                        },
                        _ => None,
                    };
                    for (n, constraint) in drawing.constraints.iter().enumerate() {
                        if constraint.suppressed {
                            continue;
                        }
                        let tag = format!("{label} k{}", n + 1);
                        let (value, unit, kind, endpoints, measured) = match &constraint.rule {
                            Rule::Distance { p: a, q: b, value } => (
                                value_of(&history, value),
                                "mm",
                                Kind::Linear,
                                match (point(*a), point(*b)) {
                                    (Some(p), Some(q)) => Some([p[0], p[1], q[0], q[1]].map(round)),
                                    _ => None,
                                },
                                "caliper",
                            ),
                            Rule::Radius { value, .. } => {
                                (value_of(&history, value), "mm", Kind::Radius, None, "radius gauge")
                            }
                            Rule::Angle { from, to, value } => {
                                let leg = match (line_length(*from), line_length(*to)) {
                                    (Some(a), Some(b)) => Some(a.min(b)),
                                    _ => None,
                                };
                                (value_of(&history, value), "°", Kind::Angle(leg), None, "protractor")
                            }
                            _ => continue,
                        };
                        push(
                            length(
                                &reference,
                                format!("{sheet}.{}.k{}@{rev}", feature.id.0, n + 1),
                                class,
                                view.clone(),
                                tag,
                                value,
                                unit,
                                kind,
                                endpoints,
                                measured,
                            ),
                            &mut lengths,
                            &mut unresolved,
                        );
                    }
                }
            }
            FeatureKind::Import => {
                if let Some(imported) = history.imports.get(&feature.id) {
                    let e = imported.extent_mm;
                    for (axis, k) in [("x", 0), ("y", 1), ("z", 2)] {
                        let span = e[k][1] - e[k][0];
                        push(
                            length(
                                &reference,
                                format!("{sheet}.{}.extent-{axis}@{rev}", feature.id.0),
                                class,
                                "plan".to_owned(),
                                format!("{label} {} extent along {axis}", imported.file),
                                span,
                                "mm",
                                Kind::Linear,
                                None,
                                "caliper",
                            ),
                            &mut lengths,
                            &mut unresolved,
                        );
                    }
                    process.push(format!(
                        "{label}: the solid of {} (SHA-256 {}), as read",
                        imported.file,
                        imported.sha256.get(..12).unwrap_or(&imported.sha256)
                    ));
                }
            }
            _ => {}
        }
    }

    for (id, strip) in &built.sheets {
        let label = history
            .features
            .iter()
            .find(|f| f.id == *id)
            .map_or_else(|| format!("feature {}", id.0), |f| feature_label(&history, f));
        match strip.flat() {
            Ok(flat) => {
                let (l, w, t) = (flat.length, flat.stock.width, flat.stock.thickness);
                views.insert("flat pattern".to_owned());
                push(
                    length(
                        &reference,
                        format!("{sheet}.{}.flat-blank@{rev}", id.0),
                        class,
                        "flat pattern".to_owned(),
                        format!("{label} flat blank length"),
                        l,
                        "mm",
                        Kind::Linear,
                        Some([0., 0., l, 0.].map(round)),
                        "caliper",
                    ),
                    &mut lengths,
                    &mut unresolved,
                );
                let mut bends = Vec::new();
                for (n, line) in flat.bends.iter().enumerate() {
                    push(
                        length(
                            &reference,
                            format!("{sheet}.{}.bend-{}@{rev}", id.0, n + 1),
                            class,
                            "flat pattern".to_owned(),
                            format!("{label} bend line {}", n + 1),
                            line.station,
                            "mm",
                            Kind::Linear,
                            Some([0., w, line.station, w].map(round)),
                            "caliper",
                        ),
                        &mut lengths,
                        &mut unresolved,
                    );
                    let allowance = (line.bend.inside_radius + flat.stock.k * t)
                        * line.bend.angle_deg.to_radians().abs();
                    bends.push(format!(
                        "bend {} at {} mm, {}° about inside radius {} mm, allowance {} mm",
                        n + 1,
                        round(line.station),
                        round(line.bend.angle_deg),
                        round(line.bend.inside_radius),
                        round(allowance)
                    ));
                }
                process.push(format!(
                    "{label} flat pattern: blank {} × {} × {} mm, K {}{}",
                    round(l),
                    round(w),
                    round(t),
                    round(flat.stock.k),
                    if bends.is_empty() {
                        String::new()
                    } else {
                        format!("; {}", bends.join("; "))
                    }
                ));
                if stock.is_none() {
                    stock = Some(([l, w, t], "flat blank".to_owned()));
                }
            }
            Err(why) => unresolved.push(format!("{label} does not lay flat: {why}")),
        }
    }
    if !drills.is_empty() {
        process.push(format!("drill table: {}", drills.join("; ")));
    }

    let closed = built.solid.volume_mm3.is_finite() && built.solid.volume_mm3 > 0.;
    let extent = |e: [[f64; 2]; 3]| [0, 1, 2].map(|k| round(e[k][1] - e[k][0]));
    if closed {
        stock = Some((extent(built.solid.extent_mm), "its extent".to_owned()));
    } else if stock.is_none()
        && let Some(name) = x::part_of(part)
    {
        let path = x::record_path(name);
        match super::super::part::exchange::checked_record(session, name, &history)
            .map(|r| r.extent())
        {
            Ok(e) => stock = Some((extent(e), format!("the kernel's extent in {path}"))),
            Err(why) => unresolved.push(format!("no stock size: {why}")),
        }
    }
    let material_text = match material {
        Some(m) => format!("{} at revision {}", m.material, m.revision),
        None => "no material assigned".to_owned(),
    };
    let cut = match &stock {
        Some(([a, b, c], from)) => format!(
            "{part} ×{quantity}: {material_text} · stock {} × {} × {} mm ({from})",
            round(*a), round(*b), round(*c)
        ),
        None => {
            if !unresolved.iter().any(|u| u.starts_with("no stock size")) {
                unresolved.push(
                    "no stock size: the part is no plain plate or sheet, so the solid kernel must \
                     measure it: press Export STEP (04)"
                        .to_owned(),
                );
            }
            format!("{part} ×{quantity}: {material_text} · stock not measured")
        }
    };

    let mut all_notes = vec![
        format!("general tolerances {} unless stated", class.name()),
        format!("material: {material_text} (06)"),
        match material.map(|m| m.finish.as_deref()) {
            Some(Some(finish)) => format!("finish: {finish} (06)"),
            Some(None) => "finish: not stated: the material's revision links no grade (06)".to_owned(),
            None => "finish: not stated: no material assigned (06)".to_owned(),
        },
    ];
    all_notes.extend(notes);
    all_notes.extend(process);
    for (n, l) in lengths.iter().enumerate() {
        all_notes.push(format!(
            "inspection point {}: {} {} within {} to {} on {}, by {}",
            n + 1,
            l.label,
            l.note.nominal.text,
            l.note.limits.0.text,
            l.note.limits.1.text,
            l.view,
            l.method
        ));
    }
    all_notes.push(format!("cut list: {cut}"));
    let drawing = Drawing {
        sheet: sheet_name(part).to_owned(),
        views: views.into_iter().collect(),
        dimensions: lengths.iter().map(|l| l.note.clone()).collect(),
        notes: all_notes,
    };
    Ok((
        PartSheet {
            part: part.to_owned(),
            drawing,
            lengths,
            views: super::production::profiles(&built)?,
            cut,
        },
        unresolved,
    ))
}

pub(crate) fn assembly(session: &Session, delivery: &Delivery, slot: SlotId) -> Drawing {
    let doc = session.scene();
    let mut sheet = delivery.drawing("assembly", &["assembly"]);
    let mut notes = Vec::new();
    match super::super::assembly::model::solved_text(doc, slot) {
        Ok(text) => notes.extend(
            text.split(" · ")
                .filter(|s| !s.is_empty())
                .map(|s| format!("assembly view: {s}")),
        ),
        Err(why) => notes.push(format!("assembly view: the mates do not solve: {why}")),
    }
    notes.extend(contacts(session));
    notes.extend(harnesses(session));
    notes.extend(removal_paths(session));
    match super::super::part::materials::stock::notes(session) {
        Ok(lines) => notes.extend(lines),
        Err(why) => notes.push(format!("Stock unresolved · {why}")),
    }
    match super::super::assembly::handoff::instructions(session) {
        Ok(lines) => notes.extend(lines),
        Err(why) => notes.push(format!("Installation unresolved · {why}")),
    }
    notes.append(&mut sheet.notes);
    sheet.notes = notes;
    sheet
}

fn contacts(session: &Session) -> Vec<String> {
    let doc = session.scene();
    let name = |slot: SlotId| super::super::placements::name_of(doc, slot);
    let set = match Connectors::read_or_empty(session.bytes_of(connectors::PATH)) {
        Ok(set) => set,
        Err(e) => return vec![format!("contact assignments: {} does not read: {e}", connectors::PATH)],
    };
    let mut out = Vec::new();
    for mating in &set.matings {
        let design = |slot: SlotId| doc.placements.get(&slot).map(|p| p.definition);
        let own = design(mating.occurrence).and_then(|d| set.connector(d, &mating.connector));
        let host = design(mating.host).and_then(|d| set.connector(d, &mating.host_connector));
        let (Some(own), Some(host)) = (own, host) else {
            out.push(format!(
                "contact assignment: {} {} into {} {}: a connector is not described (02)",
                name(mating.occurrence),
                mating.connector,
                name(mating.host),
                mating.host_connector
            ));
            continue;
        };
        let pairs: Vec<String> = own
            .contacts
            .iter()
            .map(|c| match host.contact(c.number) {
                Some(h) => format!(
                    "{} {} ({}) to {} ({})",
                    c.number,
                    c.port,
                    c.role.word(),
                    h.port,
                    h.role.word()
                ),
                None => format!("{} {} ({}) meets no host contact", c.number, c.port, c.role.word()),
            })
            .collect();
        out.push(format!(
            "contact assignment: {} {} into {} {}: {}",
            name(mating.occurrence),
            mating.connector,
            name(mating.host),
            mating.host_connector,
            pairs.join(", ")
        ));
    }
    out
}

fn harnesses(session: &Session) -> Vec<String> {
    let doc = session.scene();
    doc.placements
        .iter()
        .filter_map(|(slot, placement)| {
            let harness = placement.harness.as_ref()?;
            let end = |e: &lince_scene::doc::mount::HarnessEnd| {
                let path: Vec<String> = e.path.iter().map(|s| s.to_string()).collect();
                format!("{} port {} cavity {}", path.join("/"), e.port, e.cavity)
            };
            let conductors: Vec<String> = harness
                .ends
                .iter()
                .map(|[a, b]| format!("{} to {}", end(a), end(b)))
                .collect();
            Some(format!(
                "harness {}: {} m{}, {} conductor(s): {}",
                super::super::placements::name_of(doc, *slot),
                harness.length,
                if harness.shield { ", shielded" } else { "" },
                harness.ends.len(),
                conductors.join("; ")
            ))
        })
        .collect()
}

fn removal_paths(session: &Session) -> Vec<String> {
    let saved = match Removals::read_or_empty(session.bytes_of(removals::PATH)) {
        Ok(saved) => saved,
        Err(e) => return vec![format!("removal paths: {} does not read: {e}", removals::PATH)],
    };
    saved
        .removals
        .iter()
        .map(|r| {
            let steps: Vec<String> = r
                .steps
                .iter()
                .map(|s| {
                    format!(
                        "{} mm along ({}, {}, {})",
                        s.distance_mm, s.along[0], s.along[1], s.along[2]
                    )
                })
                .collect();
            let moving: Vec<String> = r.moving.iter().map(|s| s.to_string()).collect();
            let mut text = format!(
                "removal {}: occurrence {} leaves by {}",
                r.name,
                moving.join("/"),
                steps.join(", then ")
            );
            if let Some(release) = &r.release {
                text.push_str(" · ");
                text.push_str(&release.text());
            }
            text
        })
        .collect()
}

pub(crate) fn text(drawings: &Drawings) -> String {
    let mut parts: Vec<String> = Vec::new();
    for sheet in &drawings.sheets {
        let dimensions: Vec<String> = sheet
            .lengths
            .iter()
            .enumerate()
            .map(|(n, l)| {
                let drawn = match l.endpoints {
                    Some([a, b, c, d]) => format!(" ({a}, {b})–({c}, {d})"),
                    None => String::new(),
                };
                format!(
                    "{} {} {} within {} to {} on {}{drawn}",
                    n + 1,
                    l.label,
                    l.note.nominal.text,
                    l.note.limits.0.text,
                    l.note.limits.1.text,
                    l.view
                )
            })
            .collect();
        let other: Vec<&str> = sheet
            .drawing
            .notes
            .iter()
            .filter(|n| !n.starts_with("inspection point") && !n.starts_with("cut list"))
            .map(String::as_str)
            .collect();
        parts.push(format!(
            "{}: views {} · {} dimension(s): {} · {}",
            sheet.part,
            sheet.drawing.views.join(", "),
            sheet.lengths.len(),
            dimensions.join("; "),
            other.join(" · ")
        ));
    }
    if !drawings.sheets.is_empty() {
        parts.push(format!("cut list: {}", drawings.cut_list().join("; ")));
    }
    if let Some(assembly) = &drawings.assembly {
        let dimensions: Vec<String> = assembly
            .dimensions
            .iter()
            .map(|t| {
                format!(
                    "{} nominal {} within {} to {}",
                    t.feature, t.nominal.text, t.limits.0.text, t.limits.1.text
                )
            })
            .collect();
        parts.push(format!(
            "assembly: views {} · {} dimension(s): {} · {}",
            assembly.views.join(", "),
            assembly.dimensions.len(),
            dimensions.join("; "),
            assembly.notes.join(" · ")
        ));
    }
    if !drawings.unresolved.is_empty() {
        parts.push(format!("not drawn: {}", drawings.unresolved.join("; ")));
    }
    if parts.is_empty() {
        return "no 04 part in this delivery: a board's drawings are its fabrication files"
            .to_owned();
    }
    format!("general tolerances {} · {}", drawings.class.name(), parts.join(" | "))
}

pub(crate) const SVG_SCHEMA: &str = "ailuros.drawing/1";
pub(crate) const SVG_PRODUCER: &str =
    "lince-interface shop_drawing canonical SVG (ailuros.drawing/1)";
pub(crate) const ASSEMBLY_SVG: &str = "release/assembly.sheet.svg";

fn escape(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn svg(
    sheet: &str,
    lengths: &[Length],
    listed: &[ToleranceNote],
    notes: &[String],
    geometry:&[lince_ailuros_project::release::sheet::View],
) -> Result<Vec<u8>, String> {
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" data-schema=\"{SVG_SCHEMA}\" \
         data-sheet=\"{}\">\n",
        escape(sheet)
    );
    let mut views: Vec<&str> = Vec::new();
    for l in lengths.iter().filter(|l| l.endpoints.is_some()) {
        if !views.contains(&l.view.as_str()) {
            views.push(&l.view);
        }
    }
    let mut drawn = 0;
    for view in views {
        out.push_str(&format!("<g data-view=\"{}\">\n", escape(view)));
        for l in lengths.iter().filter(|l| l.view == view) {
            let Some([a, b, c, d]) = l.endpoints else {
                continue;
            };
            let minus = round(l.note.nominal.value - l.note.limits.0.value);
            let plus = round(l.note.limits.1.value - l.note.nominal.value);
            let line = super::super::super::shop_drawing::exchange(&format!(
                "{} {a} {b} {c} {d} {minus} {plus}",
                l.id
            ))
            .map_err(|why| format!("{} does not draw: {why}", l.label))?;
            out.push_str(&line);
            out.push('\n');
            drawn += 1;
        }
        out.push_str("</g>\n");
    }
    let texts = listed
        .iter()
        .map(|t| {
            format!(
                "{} nominal {} within {} to {}",
                t.feature, t.nominal.text, t.limits.0.text, t.limits.1.text
            )
        })
        .chain(notes.iter().cloned());
    let mut written = 0;
    for (n, text) in texts.enumerate() {
        out.push_str(&format!(
            "<text data-note=\"{}\">{}</text>\n",
            n + 1,
            escape(&text)
        ));
        written += 1;
    }
    if drawn + written == 0 {
        return Err(format!("the sheet {sheet} has nothing to draw"));
    }
    out.push_str("</svg>\n");
    lince_ailuros_project::release::sheet::compose(&out,geometry).map(String::into_bytes)
}

pub(crate) fn opening(session: &Session, path: &str) -> Option<Length> {
    let bytes = session.bytes_of(path)?;
    let opening = lince_ailuros_project::opening::read(bytes).ok()?;
    let half = opening.plug_width_mm / 2.;
    let c = opening.opening_centre_x_mm;
    let digest = lince_ailuros_project::release::digest(bytes);
    let note = ToleranceNote::new(
        ObjectRef::source(session.project(), path).ok()?,
        Quantity::new(opening.plug_width_mm, "mm"),
        Quantity::new(0.0, "mm"),
        Quantity::new(opening.opening_width_mm, "mm"),
    )
    .ok()?;
    Some(Length {
        id: format!("opening.plug_width_mm@{}", digest.get(..12).unwrap_or(&digest)),
        view: "opening".to_owned(),
        label: format!("{} plug within the opening", opening.port),
        note,
        endpoints: Some([c - half, 0., c + half, 0.].map(round)),
        method: "feeler gauge",
    })
}
