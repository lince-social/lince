//! Comparative manufacturing estimates. Saving a variant does not change a material
//! assignment. Only adoption commits the scoped library keys, together with the choice.
use super::*;
use lince_world::{
    laminate::{self, Ply},
    sheet_metal::{self, Bend, Stock},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const PATH: &str = "materials/layups.json";
const SCHEMA: &str = "ailuros.layups/1";
type Fields = [String; 6];
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Alternatives {
    active: Option<String>,
    choices: BTreeMap<String, Fields>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    schema: String,
    parts: BTreeMap<String, BTreeMap<String, Alternatives>>,
}
fn read(s: &Session) -> Result<Book, String> {
    let Some(bytes) = s.bytes_of(PATH) else {
        return Ok(Book {
            schema: SCHEMA.into(),
            parts: BTreeMap::new(),
        });
    };
    let b: Book = serde_json::from_slice(bytes).map_err(|e| format!("{PATH} · {e}"))?;
    if b.schema != SCHEMA {
        return Err(format!("Unsupported schema in {PATH}"));
    }
    for (part, scopes) in &b.parts {
        for (scope, alternatives) in scopes {
            if scope.contains('#') || !library::valid_assignment(&format!("{part}#{scope}"))
                || alternatives.active.as_ref().is_some_and(|id| !alternatives.choices.contains_key(id))
                || alternatives.choices.iter().any(|(name, fields)| {
                    name.trim().is_empty() || name.chars().any(char::is_control)
                        || &fields[0] != scope || &fields[1] != name
                })
            {
                return Err(format!("Review the target and saved variants for {part}#{scope}"));
            }
        }
    }
    Ok(b)
}

fn area(s: &Session, path: &str, scope: &str) -> Result<f64, String> {
    let bytes = s
        .bytes_of(path)
        .ok_or_else(|| format!("Missing part {path}"))?;
    if let Ok(history) = cad::from_json(bytes) {
        let built = cad::rebuild(&history).map_err(|e| cad::describe(&e))?;
        if let Some(reference) = scope.strip_prefix("region:") {
            return built
                .outlines
                .iter()
                .find(|(r, _)| r.to_string() == reference)
                .filter(|(r, _)| built.references.contains(*r))
                .map(|(_, region)| region.area().abs())
                .ok_or_else(|| format!("Missing planar region {reference}. Review the layup"));
        }
        let solid = if scope == "solid" && built.bodies.len() == 1 {
            *built.bodies.iter().next().unwrap()
        } else {
            let n = scope
                .strip_prefix("solid:")
                .and_then(|v| v.parse::<u32>().ok())
                .ok_or("Choose a body by solid:feature-number or a planar region")?;
            cad::FeatureId(n)
        };
        if !built.bodies.contains(&solid) {
            return Err(format!("No live solid {solid}"));
        }
        if built.bodies.len() == 1 && built.solid.volume_mm3 > 0. {
            let z = built.solid.extent_mm[2];
            return Ok(built.solid.volume_mm3 / (z[1] - z[0]));
        }
        let outline = built
            .outlines
            .iter()
            .filter(|(id, _)| built.body_of.get(&id.feature) == Some(&solid) || id.feature == solid)
            .map(|(_, region)| region.area().abs())
            .fold(0., f64::max);
        if outline > 0. {
            return Ok(outline);
        }
        return Err("No planar footprint for this solid. Select a published planar region".into());
    }
    if scope != "solid" {
        return Err("The parametric plate exposes one solid".into());
    }
    let plate: lince_laboratory::bracket::Sketch =
        serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    Ok(plate.volume_mm3()? / plate.height)
}

fn number(s: &str) -> Result<f64, String> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() <= 1e9)
        .ok_or_else(|| format!("Invalid quantity {s:?}"))
}
fn triple(s: &str) -> Result<[f64; 3], String> {
    let values = s.split(',').map(number).collect::<Result<Vec<_>, _>>()?;
    values
        .try_into()
        .map_err(|_| "Give three comma-separated quantities".into())
}
/// One layer of the adopted stack, in the named target's local axes. The
/// bottom of the first layer defines z=0. Infill reduces material, never height.
#[derive(Clone, Debug)]
pub(crate) struct Layer {
    pub region: String,
    pub assigned: Assigned,
    pub axis: [f64; 3],
    pub z_mm: [f64; 2],
    pub fill: f64,
    pub volume_m3: f64,
}

struct Estimate {
    layers: Vec<Layer>,
    text: String,
    assignments: Vec<(String, Assigned)>,
    volumes_m3: BTreeMap<String, f64>,
}
fn estimate(library: &Library, area: f64, fields: &Fields) -> Result<Estimate, String> {
    let [scope, _, layers, process, bend, stock] = fields;
    let [turn, infill, minimum] = triple(process)?;
    if !(area > 0. && area.is_finite() && infill > 0. && infill <= 100. && minimum > 0.) {
        return Err(
            "Need a positive area, infill above 0 through 100%, and positive process minimum"
                .into(),
        );
    }
    let mut materials = BTreeMap::new();
    for entry in stock.split(';') {
        let row = entry.split_whitespace().collect::<Vec<_>>();
        let [id, qty, price, recover] = row.as_slice() else {
            return Err("For each stock give material@revision, available cm³, price/cm³ and recovery % separated by spaces".into());
        };
        let offer = [number(qty)?, number(price)?, number(recover)?];
        if offer[0] < 0.
            || offer[1] < 0.
            || !(0.0..=100.).contains(&offer[2])
            || materials.insert((*id).to_owned(), offer).is_some()
        {
            return Err("Check stock, cost, recovery or repeated revision".into());
        }
    }
    let mut assignments = Vec::new();
    let mut pattern = Vec::new();
    for entry in layers.split(';') {
        let row = entry.split_whitespace().collect::<Vec<_>>();
        let [key, id, t, a] = row.as_slice() else {
            return Err("Each layer takes a name, material@revision, thickness and angle".into());
        };
        let assigned = Assigned::parse(id)?;
        if library.revision(&assigned).is_none() {
            return Err(format!("Missing material revision {id}"));
        }
        let dest = if *key == "base" {
            scope.clone()
        } else if key
            .strip_prefix("ply-")
            .or_else(|| key.strip_prefix("coat-"))
            .is_some_and(library::valid_id)
        {
            format!("{scope}#{key}")
        } else {
            return Err("Use base, ply-name or coat-name".into());
        };
        assignments.push((dest, assigned));
        pattern.push(Ply {
            key: (*key).into(),
            material: (*id).into(),
            thickness_mm: number(t)?,
            angle_deg: number(a)? + turn,
        });
    }
    // Only fibre axes and z boundaries are taken from generate. Consumption uses
    // the actual net planar area, with infill applied to the core, never to skins.
    let stack = laminate::generate([1., 1.], 1, &pattern)?;
    let thickness = stack.last().ok_or("No layers")?.corners[4][2];
    let [radius, angle, k] = triple(bend)?;
    if !(0.0..=1.).contains(&k) || radius < 0. {
        return Err("Use a nonnegative inside radius and K between 0 and 1".into());
    }
    let allowance = if angle == 0. {
        0.
    } else {
        let unfolded = sheet_metal::unfold(
            Stock {
                thickness,
                width: 1.,
                k,
            },
            &[1., 1.],
            &[Bend {
                inside_radius: radius,
                angle_deg: angle,
            }],
        )?;
        unfolded.length - 2.
    };
    let mut needs = BTreeMap::<String, f64>::new();
    let mut report = vec![format!(
        "{thickness:.3} mm thick · in-plane {turn}° · core infill {infill}% · bend allowance {allowance:.3} mm · minimum feature {minimum} mm"
    )];
    let mut volumes_m3 = BTreeMap::new();
    let mut layers = Vec::new();
    for (index, layer) in stack.into_iter().enumerate() {
        let p = layer.source;
        let fraction = if p.key == "base" { infill / 100. } else { 1. };
        let volume_mm3 = area * p.thickness_mm * fraction;
        layers.push(Layer {
            region: assignments[index].0.clone(),
            assigned: assignments[index].1.clone(),
            axis: layer.fibre,
            z_mm: [layer.corners[0][2], layer.corners[4][2]],
            fill: fraction,
            volume_m3: volume_mm3 * 1e-9,
        });
        volumes_m3.insert(assignments[index].0.clone(), volume_mm3 * 1e-9);
        *needs.entry(p.material.clone()).or_default() += volume_mm3 / 1000.;
        let [x, y, _] = layer.fibre;
        let feature = if p.thickness_mm < minimum {
            "below minimum"
        } else {
            "meets minimum"
        };
        report.push(format!(
            "{} {} {:.3} mm · axis ({x:.3}, {y:.3}, 0) · {feature}",
            p.key, p.material, p.thickness_mm
        ));
    }
    let mut cost = 0.;
    let mut mass = Some((0.0, 0.0));
    let mut recovered = 0.;
    for (id, need) in needs {
        let &[qty, price, recover] = materials
            .get(&id)
            .ok_or_else(|| format!("Give stock for {id}"))?;
        let supply = if qty >= need { "available" } else { "short" };
        let assigned = Assigned::parse(&id)?;
        let contribution = library
            .revision(&assigned)
            .and_then(|revision| library::mass(revision, need * 1e-6, 293.15).ok());
        mass = mass
            .zip(contribution)
            .map(|((g, uncertainty), (kg, u))| (g + kg * 1000., uncertainty + u * 1000.));
        cost += need * price;
        recovered += need * recover / 100.;
        report.push(format!("{id} {need:.3} of {qty:.3} cm³ · {supply}"));
    }
    report.push(format!(
        "forecast cost {cost:.3} · recoverable after disassembly {recovered:.3} cm³"
    ));
    report.push(
        mass.map(|(g, u)| format!("forecast mass at 293.15 K {g:.3} ± {u:.3} g"))
            .unwrap_or_else(|| "mass unavailable at 293.15 K".into()),
    );
    Ok(Estimate {
        layers,
        text: report.join(" · "),
        assignments,
        volumes_m3,
    })
}

/// Resolve the current geometry and library together, including after reopening.
/// Never silently use the old area or axes of a missing or renamed target.
pub(crate) fn active(s: &Session, path: &str) -> Result<BTreeMap<String, Vec<Layer>>, String> {
    let book = read(s)?;
    let library = Library::read_or_empty(s.bytes_of(library::PATH))?;
    let mut result = BTreeMap::new();
    let mut keys = std::collections::BTreeSet::new();
    if let Some(scopes) = book.parts.get(path) {
        for (scope, set) in scopes {
            let Some(name) = &set.active else { continue };
            let mut stack = estimate(&library, area(s, path, scope)?, &set.choices[name])?.layers;
            for layer in &mut stack {
                layer.region = format!("{path}#{}", layer.region);
                if library.assigned(&layer.region) != Some(&layer.assigned) {
                    return Err(format!("Review {}. Its assignment differs from {name}", layer.region));
                }
                keys.insert(layer.region.clone());
            }
            result.insert(scope.clone(), stack);
        }
    }
    let prefix = format!("{path}#");
    if let Some(k) = library.assignments.keys().find(|k| k.starts_with(&prefix) && !keys.contains(*k)) {
        return Err(format!("Review {k}. Its saved layup is missing"));
    }
    if result.contains_key("solid") && result.keys().any(|id| id.starts_with("solid:")) {
        return Err(format!("Review {path}. Overlapping solid layups"));
    }
    Ok(result)
}

/// The builder asks in target axes. The material library answers in fibre axes.
pub(super) fn local_axis(
    s: &Session,
    key: &str,
    direction: Option<[f64; 3]>,
) -> Result<Option<[f64; 3]>, String> {
    let Some((path, _)) = key.split_once('#') else { return Ok(direction) };
    let active = active(s, path)?;
    let layer = active.values().flatten().find(|l| l.region == key)
        .ok_or_else(|| format!("{key} has no active layer"))?;
    let [c, s, _] = layer.axis;
    Ok(direction.map(|[x, y, z]| [c * x + s * y, -s * x + c * y, z]))
}

fn clear(s: &Session, path: &str, scope: &str) -> Result<Edit, String> {
    let mut book = read(s)?;
    let mut library = Library::read_or_empty(s.bytes_of(library::PATH))?;
    book.parts.get_mut(path).and_then(|p| p.get_mut(scope))
        .and_then(|set| set.active.take()).ok_or("No active layup on that target")?;
    let prefix = format!("{path}#{scope}");
    library.assignments.retain(|name, _| *name != prefix && !name.starts_with(&format!("{prefix}#")));
    paths::propagate(s, &library, &mut Vec::new(), &mut Vec::new())?;
    let mut edits = vec![Edit::Source {
        path: PATH.into(), bytes: serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?,
    }];
    let bytes = library.write();
    if s.bytes_of(library::PATH) != Some(bytes.as_slice()) {
        edits.push(Edit::Source { path: library::PATH.into(), bytes });
    }
    Ok(Edit::Batch(edits))
}

fn proposal(s: &Session, path: &str, fields: Fields, adopt: bool) -> Result<Edit, String> {
    let mut book = read(s)?;
    let mut library = Library::read_or_empty(s.bytes_of(library::PATH))?;
    let scope = fields[0].trim().to_string();
    let name = fields[1].trim().to_string();
    if name.is_empty() || name.chars().any(char::is_control) || name != fields[1]
        || scope != fields[0] || scope.contains('#')
        || !library::valid_assignment(&format!("{path}#{scope}"))
    {
        return Err("Choose a solid or region and name the variant".into());
    }
    let made = estimate(&library, area(s, path, &scope)?, &fields)?;
    if adopt && (scope == "solid" || scope.starts_with("solid:"))
        && book.parts.get(path).is_some_and(|scopes| scopes.iter().any(|(other, set)| {
            set.active.is_some() && ((scope == "solid" && other.starts_with("solid:"))
                || (scope.starts_with("solid:") && other == "solid"))
        }))
    {
        return Err("Clear the overlapping solid layup before assigning another".into());
    }
    let set = book
        .parts
        .entry(path.into())
        .or_default()
        .entry(scope.clone())
        .or_default();
    let mut edits = Vec::new();
    if adopt {
        if set.choices.get(&name) != Some(&fields) {
            return Err("Save this exact variant before assigning it".into());
        }
        let prefix = format!("{path}#{scope}");
        let keys: Vec<_> = library
            .assignments
            .keys()
            .filter(|k| **k == prefix || k.starts_with(&format!("{prefix}#")))
            .cloned()
            .collect();
        for region in keys {
            library.apply(&Change::Unassign { region })?
        }
        for (dest, assigned) in made.assignments {
            library.apply(&Change::Assign {
                region: format!("{path}#{dest}"),
                assigned,
            })?;
        }
        paths::propagate(s, &library, &mut edits, &mut Vec::new())?;
        let bytes = library.write();
        if s.bytes_of(library::PATH) != Some(bytes.as_slice()) {
            edits.push(Edit::Source {
                path: library::PATH.into(),
                bytes,
            });
        }
        set.active = Some(name);
    } else {
        if set.active.as_ref() == Some(&name) {
            return Err("Give an edited assignment a new variant name before comparing".into());
        }
        set.choices.insert(name, fields);
    }
    let bytes = serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?;
    if s.bytes_of(PATH) != Some(bytes.as_slice()) {
        edits.push(Edit::Source {
            path: PATH.into(),
            bytes,
        })
    }
    if edits.is_empty() {
        return Err("This layup is already saved".into());
    }
    Ok(Edit::Batch(edits))
}

/// Make a new variant for each adopted layup using this revision. Keep every
/// earlier offer with its own variant. A new revision needs its own stock quote.
pub(super) fn revise(
    s: &Session,
    library: &Library,
    old: &Assigned,
    new: &Assigned,
    offer: &str,
    edits: &mut Vec<Edit>,
    lines: &mut Vec<String>,
) -> Result<BTreeMap<String, f64>, String> {
    let mut book = read(s)?;
    let mut volumes = BTreeMap::new();
    for (path, scopes) in &mut book.parts {
        for (scope, set) in scopes {
            let Some(active) = set.active.clone() else {
                continue;
            };
            let mut fields = set
                .choices
                .get(&active)
                .ok_or_else(|| format!("Missing active variant {active} on {path}"))?
                .clone();
            let mut layers = Vec::new();
            let mut changed = false;
            for entry in fields[2].split(';') {
                let mut row = entry
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                if row.len() != 4 {
                    return Err(format!("Review the layers of {active} on {path}"));
                }
                if row[1] == old.identity() {
                    row[1] = new.identity();
                    changed = true;
                }
                layers.push(row.join(" "));
            }
            if !changed {
                continue;
            }
            let measure = area(s, path, scope)?;
            let before = estimate(library, measure, &fields)?;
            for (layer, assigned) in &before.assignments {
                let region = format!("{path}#{layer}");
                if library.assigned(&region) != Some(assigned) {
                    return Err(format!(
                        "Review {region}. Its assignment differs from {active}"
                    ));
                }
                if assigned == old {
                    volumes.insert(region, before.volumes_m3[layer]);
                }
            }
            let name = format!("{active} + {}", new.identity());
            if set.choices.contains_key(&name) {
                return Err(format!(
                    "{name} already exists. Compare it through Layup first"
                ));
            }
            fields[1] = name.clone();
            fields[2] = layers.join(";");
            let id = new.identity();
            if !fields[5]
                .split(';')
                .any(|r| r.split_whitespace().next() == Some(id.as_str()))
            {
                if offer.split_whitespace().count() != 3 {
                    return Err(format!(
                        "Give available cm³, price/cm³ and recovery % for {id}"
                    ));
                }
                fields[5].push_str(&format!(";{id} {}", offer.trim()));
            }
            let after = estimate(library, measure, &fields)?;
            lines.push(format!(
                "{path}#{scope} · {active} → {name} · {}",
                after.text
            ));
            set.choices.insert(name.clone(), fields);
            set.active = Some(name);
        }
    }
    if !volumes.is_empty() {
        edits.push(Edit::Source {
            path: PATH.into(),
            bytes: serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?,
        });
    }
    Ok(volumes)
}

fn summary(s: &Session) -> Result<String, String> {
    let book = read(s)?;
    let library = Library::read_or_empty(s.bytes_of(library::PATH))?;
    let mut lines = Vec::new();
    for (path, scopes) in book.parts {
        for (scope, set) in scopes {
            for (name, fields) in set.choices {
                let status = if set.active.as_ref() == Some(&name) {
                    "assigned"
                } else {
                    "variant"
                };
                let text = area(s, &path, &scope)
                    .and_then(|a| estimate(&library, a, &fields))
                    .map(|e| e.text)
                    .unwrap_or_else(|why| format!("review · {why}"));
                lines.push(format!("{path} · {scope} · {name} ({status}) · {text}"));
            }
        }
    }
    if lines.is_empty() {
        return Ok("No layups saved".into());
    }
    Ok(lines.join(" | "))
}

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    part: NodeIdx,
) {
    caption(
        w,
        section,
        "Layup for Material part · target solid, solid:3 or region:3/face:top",
    );
    caption(
        w,
        section,
        "Each semicolon-separated layer takes base, ply-name or coat-name, then material@revision, mm and degrees",
    );
    caption(
        w,
        section,
        "Process uses turn °, core infill %, minimum mm. Bend uses radius mm, angle °, K.",
    );
    caption(
        w,
        section,
        "Supply per revision · material@revision, available cm³, price/cm³ and recovery %, separated by spaces",
    );
    caption(
        w,
        section,
        "For a layer query enter a scope such as solid#ply-skin. Give direction in target axes.",
    );
    let row = look::wrap_row(w, section);
    let fields = [
        ("Layup target", "solid"),
        ("Layup name", ""),
        ("Layup layers", ""),
        ("Layup process", "0,100,0.1"),
        ("Layup bend", "0,0,0.4"),
        ("Layup supply", ""),
    ]
    .map(|(name, initial)| {
        let col = look::column(w, row, 2.);
        caption(w, col, name);
        look::input(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fixed(
                if matches!(name, "Layup layers" | "Layup supply") {
                    260.
                } else {
                    130.
                },
            )),
            name,
            initial,
            2048,
        )
    });
    let row = look::wrap_row(w, section);
    for label in ["Save layup", "Load layup", "Assign layup", "Clear assigned layup"] {
        let v = view.clone();
        let ed = editor.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let path = match target(&shared, &ed, &look::field_text(w, part)) {
                Ok(p) => p,
                Err(e) => return v.say(w, e),
            };
            let typed = fields.map(|f| look::field_text(w, f));
            if label == "Load layup" {
                let book = match read(&shared.session.borrow()) {
                    Ok(b) => b,
                    Err(e) => return v.say(w, e),
                };
                let Some(values) = book
                    .parts
                    .get(&path)
                    .and_then(|m| m.get(&typed[0]))
                    .and_then(|set| set.choices.get(typed[1].trim()))
                else {
                    return v.say(w, "No such saved layup on that target.");
                };
                for (f, value) in fields.into_iter().zip(values) {
                    w.set_field_text(f, value);
                }
                return v.say(w, "Loaded the saved layup.");
            }
            let edit = if label == "Clear assigned layup" {
                clear(&shared.session.borrow(), &path, typed[0].trim())
            } else {
                proposal(&shared.session.borrow(), &path, typed, label == "Assign layup")
            };
            match edit {
                Ok(e) => super::super::super::apply_edit(w, &v, &shared, label, e),
                Err(e) => v.say(w, e),
            }
        });
    }
    let v = view.clone();
    look::status(w, section, "Layup comparison", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        Arc::from(summary(&shared.session.borrow()).unwrap_or_else(|e| e))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::Expectation;

    fn apply(s: &mut Session, e: Edit) {
        let p = s.preview(&e).unwrap();
        s.apply(p).unwrap();
    }

    #[test]
    fn layup_assignment() {
        let bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/ailuros/examples/Divider.ailuros"
        ));
        let mut a = Archive::from_bytes(bytes.to_vec()).unwrap();
        let (mut s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        let path = "mechanical/plate.json";
        let mut library = Library::read_or_empty(s.bytes_of(library::PATH)).unwrap();
        let mut m = MaterialRevision::new("cloth", "1").unwrap();
        m.accept(
            library::entered(
                "density",
                1200.,
                "kg/m3",
                Some(5.),
                (273., 350.),
                Source::Supplier {
                    reference: "datasheet A".into(),
                },
                "1",
            )
            .unwrap(),
        )
        .unwrap();
        library.apply(&Change::Start(m)).unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: library::PATH.into(),
                bytes: library.write(),
            },
        );
        let mut fields = [
            "solid",
            "thin",
            "base cloth@1 1 0;ply-skin cloth@1 0.2 90;coat-top cloth@1 0.1 0",
            "0,50,0.15",
            "2,90,0.5",
            "cloth@1 1 3 75",
        ]
        .map(str::to_owned);
        let report = estimate(&library, 1000., &fields).unwrap().text;
        // One square decimetre divided by ten, at 0.5 + 0.2 + 0.1 mm.
        assert!(report.contains("1.300 mm thick"));
        assert!(report.contains("bend allowance 4.163 mm"));
        assert!(report.contains("axis (0.000, 1.000, 0)"));
        assert!(report.contains("below minimum"));
        assert!(report.contains("forecast mass at 293.15 K 0.960 ± 0.004 g"));
        let mut rotated = fields.clone();
        rotated[3] = "90,50,0.15".into();
        let turned = estimate(&library, 1000., &rotated).unwrap();
        assert!(turned.layers[0].axis[0].abs() < 1e-10);
        assert!(
            turned
                .text
                .contains("forecast mass at 293.15 K 0.960 ± 0.004 g")
        );
        assert!(report.contains("cost 2.400 · recoverable after disassembly 0.600 cm³"));
        assert!(proposal(&s, path, fields.clone(), true).is_err());
        for adopt in [false, true] {
            let e = proposal(&s, path, fields.clone(), adopt).unwrap();
            apply(&mut s, e);
        }
        let active_stack = active(&s, path).unwrap();
        let stack = &active_stack["solid"];
        assert_eq!(stack.len(), 3);
        assert_eq!(stack[0].fill, 0.5);
        let (kg, u, _) = super::super::mass_of(&s, path, 293.15).unwrap();
        let footprint = area(&s, path, "solid").unwrap();
        assert!((kg - footprint * 0.8e-9 * 1200.).abs() < 1e-11);
        assert!((u - footprint * 0.8e-9 * 5.).abs() < 1e-11);
        assert_eq!(stack[1].z_mm, [1., 1.2]);
        assert!((stack[2].volume_m3 / stack[0].volume_m3 - 0.2).abs() < 1e-9);
        let remove = clear(&s, path, "solid").unwrap();
        apply(&mut s, remove);
        assert!(active(&s, path).unwrap().is_empty());
        assert!(summary(&s).unwrap().contains("thin (variant)"));
        s.undo().unwrap();
        assert_eq!(active(&s, path).unwrap()["solid"].len(), 3);
        fields[1] = "thick".into();
        fields[2] = "base cloth@1 2 0".into();
        let edit = proposal(&s, path, fields.clone(), false).unwrap();
        apply(&mut s, edit);
        fields[2] = "base missing@1 2 0".into();
        assert!(proposal(&s, path, fields, false).is_err());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Stack.ailuros");
        s.save_revision(&file, Expectation::absent())
            .unwrap()
            .receipt()
            .unwrap();
        drop(s);
        let mut a = Archive::open_path(&file).unwrap();
        let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        let read = Library::read_or_empty(s.bytes_of(library::PATH)).unwrap();
        for suffix in ["solid", "solid#ply-skin", "solid#coat-top"] {
            assert_eq!(
                read.assigned(&format!("{path}#{suffix}"))
                    .unwrap()
                    .identity(),
                "cloth@1"
            );
        }
        let axis = local_axis(
            &s,
            "mechanical/plate.json#solid#ply-skin",
            Some([0., 1., 0.]),
        )
        .unwrap()
        .unwrap();
        assert!((axis[0] - 1.).abs() < 1e-12 && axis[1].abs() < 1e-12);
        let text = summary(&s).unwrap();
        assert!(text.contains("thick (variant) · 2.000 mm"));
        assert!(text.contains("thin (assigned) · 1.300 mm"));
    }
}
