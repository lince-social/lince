//! Link the actual grain input and retain a separate tensile observation.
use super::*;
use crate::driver::ailuros_project::studies::records;
use predict::record::ElasticRecord;

fn keep(s: &mut Session, path: &str, record: &ElasticRecord) -> Result<(), String> {
    let bytes = record.write()?;
    may_keep(s, &[], path, &bytes)?;
    if s.bytes_of(path).is_some() {
        return Ok(());
    }
    let change = Edit::Source { path: path.into(), bytes: bytes.clone() };
    let pending = s.preview(&change).map_err(|e| e.to_string())?;
    s.apply(pending).map_err(|e| e.to_string())?;
    if s.bytes_of(path) != Some(&bytes[..]) {
        return Err(format!("Could not verify {path} after saving"));
    }
    Ok(())
}

pub(super) fn controls(
    w: &mut World,
    parent: NodeIdx,
    v: &Rc<Castle>,
    material: &Rc<Materials>,
    [constants, grain, run]: [NodeIdx; 3],
) {
    let material = material.clone();
    records::section(w, parent, v, "Elastic evidence", move |w, parent, v| {
        caption(w, parent, "Enter Crystal constants and Grain size above. Record which specimen run supplied them.");
        let [record, origin] = records::fields(w, parent, [
            ("Grain record name", "", 120.), ("Specimen reference", "", 210.),
        ]);
        records::action(w, parent, v, "Keep grain record", move |w, s| {
            let path = evidence_path(&records::string(w, record), "elastic.json")?;
            let input = ElasticRecord::Grain {
                run: records::string(w, origin),
                constants: records::string(w, constants),
                grain_m: metres(&records::string(w, grain))?,
            };
            keep(s, &path, &input)?;
            w.set_field_text(run, &path);
            Ok(format!("Grain record {path} · choose Predict moduli"))
        });

        caption(w, parent, "Use two points in the elastic range of a separate tensile test. Enter the standard uncertainty of the measured modulus. The observation applies at the test temperature.");
        let [sample, calibration, at] = records::fields(w, parent, [
            ("Tensile sample id", "", 130.), ("Tensile calibration", "", 200.),
            ("Tensile temperature", "293.15 K", 90.),
        ]);
        let [gauge, width, thickness, load, stretch, u] = records::fields(w, parent, [
            ("Gauge length mm", "", 80.), ("Tensile width mm", "", 80.),
            ("Tensile thickness mm", "", 80.), ("Force increment N", "", 80.),
            ("Extension increment mm", "", 80.), ("Modulus uncertainty GPa", "", 80.),
        ]);
        let m = material.clone();
        records::action(w, parent, v, "Record tensile coupon", move |w, s| {
            let mut draft = m.draft.borrow().clone().ok_or("Predict the grain moduli first")?;
            let Some(Source::Specimen { run }) =
                draft.properties.get("youngs_modulus").map(|p| &p.source)
            else {
                return Err("Predict the grain moduli first".into());
            };
            let sample = records::string(w, sample);
            let path = evidence_path(&sample, "elastic.json")?;
            if &path == run {
                return Err("Use a separate tensile coupon and specimen run".into());
            }
            let calibration = records::string(w, calibration);
            let temperature_k = kelvin(&records::string(w, at))?;
            let mut number = |id| {
                let text = records::string(w, id);
                text.parse::<f64>().map_err(|_| format!("Expected a number instead of {text:?}"))
            };
            let input = ElasticRecord::Tension {
                sample, calibration, temperature_k,
                gauge_mm: number(gauge)?, width_mm: number(width)?,
                thickness_mm: number(thickness)?, delta_n: number(load)?,
                elongation_mm: number(stretch)?, uncertainty_gpa: number(u)?,
            };
            let property = input.property(&path, &draft.revision)?;
            let gpa = property.value / 1e9;
            let name = property.name.clone();
            draft.accept(property)?;
            draft.directions.remove(&name);
            draft.relations.remove(&name);
            keep(s, &path, &input)?;
            pin_source(s, &mut draft, &name)?;
            *m.draft.borrow_mut() = Some(draft);
            show_draft(w, &m);
            Ok(format!("Recorded {path} · {gpa:.6} GPa · added to the material draft"))
        });
    });
}
