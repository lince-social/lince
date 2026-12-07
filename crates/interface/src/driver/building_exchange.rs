//! The Laboratory's building exchange bench (Workspace stage 065): the declared IFC/BCF subset
//! (`lince_document::building`) on a bounded fictional fixture.
//!
//! `fixtures/building-065.ifc` is a small IFC4 workshop: a wall with its base quantities, a window
//! opening, a space with its floor area, a slab, the SI units its quantities name, and three
//! entities outside the subset (a door, a workbench and the opening's void relationship).
//! `fixtures/building-065.bcfzip` is a BCF 2.1 archive with one issue whose viewpoint selects the
//! window opening. The bench reads the model, compares the wall's quantities with a cut list
//! computed apart, reopens the model from its retained text, locates the issue on its element and
//! reports what the subset leaves out, by STEP id. Geometry stays opaque: no kernel reads it.

use lince_document::building::{Exchange, Quantity, issues};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Building exchange";

const IFC: &str = include_str!("../../fixtures/building-065.ifc");
const BCF: &[u8] = include_bytes!("../../fixtures/building-065.bcfzip");
/// The wall's thickness on the drawing the cut list is taken from, m.
const WALL_THICKNESS: f64 = 0.2;

fn unit(model: &Exchange, q: &Quantity) -> String {
    let Some(id) = q.unit else {
        return "(no unit)".to_string();
    };
    match model.units.get(&id).map(String::as_str) {
        Some(u) if u.contains(".SQUARE_METRE.") => "m²".to_string(),
        Some(u) if u.contains(".CUBIC_METRE.") => "m³".to_string(),
        Some(u) if u.contains(".METRE.") => "m".to_string(),
        _ => format!("(unit #{id})"),
    }
}

fn quantity(model: &Exchange, element: u32, name: &str) -> Option<f64> {
    model
        .relationships
        .get(&element)?
        .iter()
        .filter_map(|id| model.quantities.get(id))
        .find(|q| q.name == name)
        .map(|q| q.value)
}

/// "Building exchange": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    let model = match Exchange::read(IFC) {
        Ok(model) => model,
        Err(e) => return (format!("Building exchange: the IFC was refused: {e}"), out),
    };
    out.push(format!(
        "Read building-065.ifc · {} elements · {} quantities · {} units · {} entities outside the subset",
        model.elements.len(),
        model.quantities.len(),
        model.units.len(),
        model.unsupported.len()
    ));
    let mut elements: Vec<_> = model.elements.values().collect();
    elements.sort_by_key(|e| e.step);
    for e in &elements {
        let quantities: Vec<String> = model
            .relationships
            .get(&e.step)
            .into_iter()
            .flatten()
            .filter_map(|id| model.quantities.get(id))
            .map(|q| format!("{} {} {}", q.name, q.value, unit(&model, q)))
            .collect();
        out.push(format!(
            "#{} {} {} ({}){}",
            e.step,
            e.class,
            e.name,
            e.guid,
            if quantities.is_empty() {
                String::new()
            } else {
                format!(" · {}", quantities.join(", "))
            }
        ));
    }

    // The wall's quantities against a cut list computed apart from the file.
    let wall = elements
        .iter()
        .find(|e| e.class == "IFCWALL")
        .map(|e| e.step);
    let (mut agree, mut cut) = (false, String::from("Cut list: no wall"));
    if let Some(wall) = wall
        && let (Some(length), Some(height), Some(area), Some(volume)) = (
            quantity(&model, wall, "Length"),
            quantity(&model, wall, "Height"),
            quantity(&model, wall, "GrossSideArea"),
            quantity(&model, wall, "GrossVolume"),
        )
    {
        let side = length * height;
        let solid = side * WALL_THICKNESS;
        agree = (side - area).abs() < 1e-9 && (solid - volume).abs() < 1e-9;
        cut = format!(
            "Cut list: {length} m × {height} m = {side:.3} m² side, × {WALL_THICKNESS} m = {solid:.3} m³ · the file's quantities {}",
            if agree { "agree" } else { "differ" }
        );
    }
    out.push(cut);

    // Reopened from the retained text: the same bytes, elements and quantities.
    let reopened = Exchange::read(model.write_ifc());
    let same = reopened.as_ref().is_ok_and(|r| {
        r.write_ifc() == IFC
            && r.elements.len() == model.elements.len()
            && r.quantities.len() == model.quantities.len()
            && r.quantities
                .iter()
                .zip(&model.quantities)
                .all(|((a, x), (b, y))| a == b && x.value == y.value && x.unit == y.unit)
    });
    out.push(match &reopened {
        Ok(r) if same => format!(
            "Reopened from the retained text: byte-identical ({} bytes), the same {} elements and {} quantities",
            r.write_ifc().len(),
            r.elements.len(),
            r.quantities.len()
        ),
        Ok(_) => "Reopened from the retained text: it differs".to_string(),
        Err(e) => format!("Reopened from the retained text: refused, {e}"),
    });

    // The issue located on its element.
    let mut located = false;
    match issues(&model, BCF) {
        Ok(found) => {
            for issue in &found {
                let on: Vec<String> = issue
                    .elements
                    .iter()
                    .filter_map(|step| model.elements.values().find(|e| e.step == *step))
                    .map(|e| format!("#{} {} {} ({})", e.step, e.class, e.name, e.guid))
                    .collect();
                located |= on.iter().any(|e| e.contains("IFCOPENINGELEMENT"));
                out.push(format!(
                    "Issue {} selects {}",
                    issue.topic,
                    if on.is_empty() {
                        "nothing".to_string()
                    } else {
                        on.join(", ")
                    }
                ));
            }
        }
        Err(e) => out.push(format!("BCF refused: {e}")),
    }

    let left: Vec<String> = model
        .unsupported
        .iter()
        .map(|(id, class)| format!("#{id} {class}"))
        .collect();
    out.push(format!("Outside the subset: {}", left.join(", ")));
    out.push(
        "Geometry kept opaque: the IFC path uses no geometry kernel (stage 059's bounded bracket evaluator is not on it) · additional geometry kernels shipped: 0"
            .to_string(),
    );

    let status = if agree && same && located && left.len() == 3 {
        "Building exchange: quantities agree with the cut list, the model reopens byte-identical, the issue is on the window opening and 3 unsupported entities are named".to_string()
    } else {
        "Building exchange: outside its checks (see the lines)".to_string()
    };
    (status, out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = super::bench();
        assert!(
            status.starts_with("Building exchange: quantities agree"),
            "{status}\n{}",
            lines.join("\n")
        );
    }
}
