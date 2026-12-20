//! Compare every assignment of one accepted revision and adopt the exact proposed
//! library and layups together. A comparison never changes inventory or evidence.
use super::*;
use lince_specimen::properties::material::{Answer, query, to_si};

/// A uniform path supplied by the builder, never inferred from a part's volume.
#[derive(Clone, Copy)]
struct Path {
    length_m: f64,
    area_m2: f64,
}

fn path(text: &str) -> Result<Option<Path>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let (l, a) = text
        .split_once(',')
        .ok_or("Give length in mm and section in mm²")?;
    let positive = |s: &str, scale: f64| {
        s.trim()
            .parse::<f64>()
            .ok()
            .map(|v| v * scale)
            .filter(|v| v.is_finite() && *v > 0.)
            .ok_or("Length and section must be positive")
    };
    Ok(Some(Path {
        length_m: positive(l, 1e-3)?,
        area_m2: positive(a, 1e-6)?,
    }))
}

fn limits(m: &MaterialRevision, at: f64, path: Option<Path>) -> String {
    let mut items = Vec::new();
    for name in [
        "electrical_conductivity",
        "electrical_resistivity",
        "thermal_conductivity",
        "youngs_modulus",
        "stiffness",
        "thermal_expansion",
        "specific_heat",
        "specific_heat_capacity",
        "thermal_expansion_coefficient",
        "yield_strength",
        "tensile_strength",
    ] {
        if let Some(property) = m.properties.get(name) {
            let (min, max) = property.valid_k;
            let state = query(m, name, None, at);
            let detail = state.reason().unwrap_or("in range");
            items.push(format!("{name} {min}–{max} K ({detail})"));
        }
    }
    if let Some(path) = path {
        let value = |name: &str, unit: &str, invert: bool| -> Result<String, String> {
            if m.directions.contains_key(name) {
                return Err("directional property needs a path in material axes".into());
            }
            let (v, u) = match query(m, name, None, at) {
                Answer::Unavailable { reason, .. } => return Err(reason),
                Answer::Value {
                    value,
                    unit: given,
                    uncertainty,
                } => {
                    let (v, found) = to_si(value, &given)?;
                    if found != unit {
                        return Err(format!("expected {unit}, found {given}"));
                    }
                    let u = to_si(uncertainty.ok_or("no stated uncertainty")?, &given)?.0;
                    (v, u)
                }
            };
            if v <= u || u < 0. {
                return Err("nonpositive lower bound".into());
            }
            let calc = |x| path.length_m / path.area_m2 * if invert { 1. / x } else { x };
            let [a, b, centre] = [v - u, v + u, v].map(calc);
            if [a, b, centre].iter().any(|x| !x.is_finite() || *x <= 0.) {
                return Err("outside the numerical range".into());
            }
            Ok(format!("{centre:.6e} [{:.6e}, {:.6e}]", a.min(b), a.max(b)))
        };
        let electrical = if m.properties.contains_key("electrical_resistivity") {
            value("electrical_resistivity", "ohm m", false)
        } else {
            value("electrical_conductivity", "S/m", true)
        };
        for (what, result, unit) in [
            ("DC resistance", electrical, "Ω"),
            (
                "thermal resistance",
                value("thermal_conductivity", "W/(m K)", true),
                "K/W",
            ),
        ] {
            items.push(match result {
                Ok(v) => format!("{what} {v} {unit}"),
                Err(why) => format!("{what} unavailable ({why})"),
            });
        }
    } else {
        items.push("resistance unavailable without length and section".into());
    }
    items.join(" · ")
}

fn proposal(
    session: &Session,
    old: &Assigned,
    new: &Assigned,
    at: f64,
    section: &str,
    offer: &str,
) -> Result<(Edit, String), String> {
    if old == new {
        return Err("Choose a different revision".into());
    }
    let mut library = Library::read_or_empty(session.bytes_of(library::PATH))?;
    let uses = library
        .assignments
        .iter()
        .filter(|(_, a)| *a == old)
        .map(|(k, _)| k.clone())
        .collect::<Vec<_>>();
    if uses.is_empty() {
        return Err(format!("No assignments of {}", old.identity()));
    }
    let mut lines = vec![format!("{} assignments at {at} K", uses.len())];
    let path = path(section)?;
    if let Some(p) = path {
        lines.push(format!(
            "uniform path {} mm × {} mm²",
            p.length_m * 1e3,
            p.area_m2 * 1e6
        ));
    }
    for assigned in [old, new] {
        let m = library
            .revision(assigned)
            .ok_or_else(|| format!("Missing revision {}", assigned.identity()))?;
        lines.push(format!("{} · {}", assigned.identity(), limits(m, at, path)));
    }
    let mut edits = Vec::new();
    let volumes = layups::revise(session, &library, old, new, offer, &mut edits, &mut lines)?;
    let doc = session.scene();
    let mut placements = std::collections::BTreeMap::<String, Vec<String>>::new();
    for &slot in doc.placements.keys() {
        for occurrence in doc.occurrences(slot).map_err(|e| e.to_string())? {
            if doc.hidden(&occurrence) {
                continue;
            }
            let resolved = doc.resolve(&occurrence).map_err(|e| e.to_string())?;
            let design = doc
                .definitions
                .get(&resolved.definition)
                .ok_or("Missing definition")?;
            let id = std::iter::once(slot)
                .chain(occurrence.path.iter().copied())
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .join("/");
            placements
                .entry(design.name.to_string())
                .or_default()
                .push(id);
        }
    }
    for region in uses {
        let (part, volume) = match region.split_once('#') {
            None => (region.as_str(), volume_m3(session, &region)?),
            Some((part, _)) => (
                part,
                *volumes
                    .get(&region)
                    .ok_or_else(|| format!("Review {region}. No matching adopted layer"))?,
            ),
        };
        let effect = library::effect(&library, &region, new, volume, at)?;
        lines.push(effect.summary());
        if let Some(report) = super::super::loads::impact(
            session, &region,
            library.revision(old).ok_or("Missing old material")?,
            library.revision(new).ok_or("Missing proposed material")?,
        ) {
            lines.push(report);
        }
        if let Some(ids) = placements.get(part) {
            lines.push(format!("{} occurrences · {}", ids.len(), ids.join(", ")));
        }
        library.apply(&Change::Assign {
            region,
            assigned: new.clone(),
        })?;
    }
    paths::propagate(session, &library, &mut edits, &mut lines)?;
    edits.push(Edit::Source {
        path: library::PATH.into(),
        bytes: library.write(),
    });
    let changed = edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Source { path, .. } => Some(path.clone()),
            Edit::Sheet(edit) => Some(format!("electronics/{}", edit.file)),
            _ => None,
        })
        .collect::<Vec<_>>();
    for target in session.affected_by(&changed) {
        lines.push(format!("Recompute {target}"));
    }
    Ok((Edit::Batch(edits), lines.join(" | ")))
}

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    m: &Rc<Materials>,
    assign: NodeIdx,
    temperature: NodeIdx,
) {
    caption(
        w,
        section,
        "Compare all uses of a revision with Assign material. Accept material applies them together.",
    );
    caption(
        w,
        section,
        "Optional uniform path in mm, mm². New layup supply uses available cm³, price/cm³ and recovery % separated by spaces.",
    );
    let row = look::wrap_row(w, section);
    let old = field(w, row, "Replace revision", "", 110.);
    let dimensions = field(w, row, "Uniform path", "", 110.);
    let supply = field(w, row, "Revision supply", "", 130.);
    let (v, m) = (view.clone(), m.clone());
    look::button(w, row, "Preview all uses", move |w| {
        m.pending.borrow_mut().take();
        let [from, to, temp, dims, offer] =
            [old, assign, temperature, dimensions, supply].map(|f| look::field_text(w, f));
        let mut compare = || -> Result<String, String> {
            let shared = v.shared(w).ok_or("Open a project first")?;
            let session = shared.session.borrow();
            let old = Assigned::parse(&from)?;
            let new = Assigned::parse(&to)?;
            let (edit, report) = proposal(&session, &old, &new, kelvin(&temp)?, &dims, &offer)?;
            *m.pending.borrow_mut() = Some(Assignment {
                owner: Rc::downgrade(&shared.session),
                generation: session.generation(),
                region: format!("all uses of {}", old.identity()),
                assigned: new,
                edit,
            });
            Ok(format!("{report} · Accept material or Keep old material"))
        };
        let text = compare().unwrap_or_else(|why| format!("Refused · {why}"));
        w.set(m.effect, Arc::from(text));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::Expectation;
    use lince_ailuros_project::stock::{Cut, PATH};

    fn apply(s: &mut Session, edit: Edit) {
        let preview = s.preview(&edit).unwrap();
        s.apply(preview).unwrap();
    }

    #[test]
    fn revision_propagation_and_confirmed_offcuts() {
        let mut archive = Archive::from_bytes(
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../institute/trails/ailuros/examples/Divider.ailuros"
            ))
            .to_vec(),
        )
        .unwrap();
        let (mut s, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let part = "mechanical/plate.json";
        let mut lib = Library::read_or_empty(s.bytes_of(library::PATH)).unwrap();
        let old = Assigned::parse("foil@1").unwrap();
        let new = Assigned::parse("foil@2").unwrap();
        for (revision, rho) in [("1", 1e-6), ("2", 2e-6)] {
            let mut m = MaterialRevision::new("foil", revision).unwrap();
            for (name, value, unit) in [
                ("density", 2500., "kg/m3"),
                ("electrical_resistivity", rho, "ohm m"),
                ("thermal_conductivity", 5., "W/(m K)"),
            ] {
                m.accept(
                    library::entered(
                        name,
                        value,
                        unit,
                        Some(value * 0.01),
                        (270., 330.),
                        Source::Supplier {
                            reference: "S".into(),
                        },
                        revision,
                    )
                    .unwrap(),
                )
                .unwrap();
            }
            lib.apply(&if revision == "1" {
                Change::Start(m)
            } else {
                Change::Revise(m)
            })
            .unwrap();
        }
        lib.apply(&Change::Assign {
            region: part.into(),
            assigned: old.clone(),
        })
        .unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: library::PATH.into(),
                bytes: lib.write(),
            },
        );
        use lince_ailuros_project::power::record::{self, ConductorKind, PowerRecord, Stated};
        let mut power = PowerRecord::read(None).unwrap();
        power.set_conductor("W1", ConductorKind::Jumper, None, 0.01, (Stated::Measured, "bench")).unwrap();
        apply(&mut s, Edit::Source { path: record::PATH.into(), bytes: power.bytes().unwrap() });
        let dims = [0.1, 0.001, 0.001, 20.];
        assert!(paths::bind(&s, "wire gone", part, dims).is_err());
        assert!(paths::bind(&s, "resistor R1", part, [0.1, 0.001, 0.001, 70.]).is_err());
        for name in ["resistor R1", "wire W1"] {
            let (edit, _) = paths::bind(&s, name, part, dims).unwrap();
            apply(&mut s, edit);
        }
        let check = |s: &Session, expected: f64| {
            let sheet = lince_ecad::kicad::sheet::SheetFile::parse(
                "divider.kicad_sch", s.bytes_of("electronics/divider.kicad_sch").unwrap()
            ).unwrap();
            let value = sheet.symbol_by_reference("R1").unwrap().value.parse::<f64>().unwrap();
            let power = PowerRecord::read(s.bytes_of(record::PATH)).unwrap();
            assert!((value - expected).abs() < 1e-10);
            assert!((power.conductor("W1").unwrap().ohms - expected).abs() < 1e-10);
            assert_eq!(paths::status(s).unwrap().matches("current").count(), 2);
        };
        check(&s, 0.1);
        let (change, report) = proposal(&s, &old, &new, 293., "100,1", "").unwrap();
        assert!(report.contains("[0.19800000, 0.20200000]"));
        check(&s, 0.1);
        assert!(report.contains("DC resistance 1.000000e-1"));
        assert!(report.contains("DC resistance 2.000000e-1"));
        assert!(report.contains("thermal resistance 2.000000e4"));
        assert!(s.bytes_of(PATH).is_none());
        apply(&mut s, change);
        check(&s, 0.2);
        assert_eq!(material_of(&s, part).unwrap().revision, "2");
        s.undo().unwrap();
        check(&s, 0.1);
        power.set_conductor("W1", ConductorKind::Jumper, None, 0.3, (Stated::Measured, "probe")).unwrap();
        apply(&mut s, Edit::Source { path: record::PATH.into(), bytes: power.bytes().unwrap() });
        assert!(proposal(&s, &old, &new, 293., "100,1", "").is_err());
        s.undo().unwrap();
        check(&s, 0.1);
        assert_eq!(material_of(&s, part).unwrap().revision, "1");
        assert!(s.bytes_of(PATH).is_none());

        let raw = Cut {
            at_s: 30,
            region: part.into(),
            material: old,
            part_digest: s.sources()[part].digest.clone(),
            input: "sheet".into(),
            product: "cap".into(),
            offcut: Some("tail".into()),
            issued_g: 100,
            product_g: 70,
            offcut_g: 25,
            waste_g: 5,
            uncertainty_g: 2,
        };
        let mut wrong = raw.clone();
        wrong.product_g = 71;
        assert!(s.preview(&Edit::Stock(wrong)).is_err());
        apply(&mut s, Edit::Stock(raw.clone()));
        assert!(s.undo().is_err());
        assert!(s.preview(&Edit::Stock(raw.clone())).is_err());
        let mut reuse = Cut {
            input: "tail".into(),
            product: "tab".into(),
            offcut: None,
            at_s: 40,
            issued_g: 25,
            product_g: 22,
            offcut_g: 0,
            waste_g: 3,
            uncertainty_g: 0,
            ..raw
        };
        assert!(s.preview(&Edit::Stock(reuse.clone())).is_err());
        reuse.uncertainty_g = 1;
        apply(&mut s, Edit::Stock(reuse));
        let notes = stock::notes(&s).unwrap();
        assert!(notes[0].contains("tail 25 g (used)"));
        assert!(notes[1].contains("waste 3 g"));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Stock.ailuros");
        s.save_revision(&file, Expectation::absent())
            .unwrap()
            .receipt()
            .unwrap();
        let mut a = Archive::open_path(&file).unwrap();
        let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        check(&s, 0.1);
        assert_eq!(stock::notes(&s).unwrap(), notes);
        assert!(s.fork("Other").unwrap().bytes_of(PATH).is_none());
    }
}
