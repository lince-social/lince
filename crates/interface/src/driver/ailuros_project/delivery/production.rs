//! The recipient sees the profiles that defined each operation. Sampled
//! arcs are illustrative. The accepted analytic operations and any kernel
//! exports are bound separately at their actual precision.
use super::*;
use crate::driver::ailuros_project::assembly::model;
use lince_ailuros_package::path::PackagePath;
use lince_ailuros_project::release::sheet::View;
use lince_world::cad::{
    exchange as x,
    history::{self as cad, Built},
    solid::{Region, Step},
};

fn trace(v: &mut View, region: &Region, map: impl Fn([f64; 2]) -> [f64; 2]) -> Result<(), String> {
    for path in std::iter::once(&region.outer).chain(&region.holes) {
        let poly = path.polyline();
        if poly.len() + v.edges.len() > 12000 {
            return Err("Too many profile edges for a shop view.".into());
        }
        for w in poly.windows(2) {
            let [x, y] = map(w[0]);
            let [u, t] = map(w[1]);
            v.edges.push([x, y, u, t])
        }
    }
    Ok(())
}
pub(super) fn profiles(b: &Built) -> Result<Vec<View>, String> {
    let mut views = vec![];
    for (key, sheet) in &b.sheets {
        let flat = sheet.flat()?;
        let mut view = View::named(&format!("Flat blank {} · bend stations from left", key.0));
        view.rectangle(0., 0., flat.length, flat.stock.width);
        for (n, bend) in flat.bends.iter().enumerate() {
            let x = bend.station;
            view.edges.push([x, 0., x, flat.stock.width]);
            view.tags
                .push(([x, flat.stock.width * 0.5], (n + 1) as u32));
        }
        views.push(view);
    }
    let mut plan = View::named("Plan · machining profiles in the part frame");
    let mut front = View::named("Front · extrusion profiles");
    let z = b.solid.extent_mm[2];
    let mid = (z[0] + z[1]) * 0.5;
    let mut section = View::named(&format!(
        "Section A-A · intersecting profiles at z = {mid:.4} mm"
    ));
    for step in &b.program.steps {
        match step {
            Step::Extrude {
                frame,
                region,
                height_mm,
                top_scale,
                ..
            } => {
                let point = |[x, y]: [f64; 2], f: f64| {
                    let scale = 1. + f * (*top_scale - 1.);
                    let p = frame.point([x * scale, y * scale]);
                    [0, 1, 2].map(|i| p[i] + f * height_mm * frame.normal[i])
                };
                for f in [0., 1.] {
                    if f == 0. || *top_scale != 1. || frame.normal[2].abs() < 0.999999 {
                        trace(&mut plan, region, |p| {
                            let [x, y, _] = point(p, f);
                            [x, y]
                        })?;
                    }
                    trace(&mut front, region, |p| {
                        let [x, _, z] = point(p, f);
                        [x, z]
                    })?;
                }
                let points = region.outer.polyline();
                for direction in [-1., 1.] {
                    if let Some(&p) = points.iter().max_by(|&&p, &&q| {
                        (direction * point(p, 0.)[0]).total_cmp(&(direction * point(q, 0.)[0]))
                    }) {
                        let [x, _, z] = point(p, 0.);
                        let [u, _, v] = point(p, 1.);
                        front.edges.push([x, z, u, v])
                    }
                }
                if z[1] > z[0] && frame.normal[2].abs() > 1. - 1e-9 {
                    let f = (mid - frame.origin[2]) / (height_mm * frame.normal[2]);
                    if (0.0..=1.).contains(&f) {
                        trace(&mut section, region, |p| {
                            let [x, y, _] = point(p, f);
                            [x, y]
                        })?
                    }
                }
            }
            Step::Hole {
                origin: [x, y, at],
                diameter_mm,
                depth_mm,
                direction,
                ..
            } if direction[2].abs() > 1. - 1e-9 => {
                let end = depth_mm.map_or_else(
                    || if direction[2] > 0. { z[1] } else { z[0] },
                    |d| at + d * direction[2],
                );
                let radius = diameter_mm / 2.;
                plan.circles.push([*x, *y, radius]);
                if z[1] > z[0] && mid >= at.min(end) && mid <= at.max(end) {
                    section.circles.push([*x, *y, radius])
                }
                if end != *at {
                    front.rectangle(x - radius, *at, x + radius, end)
                }
            }
            Step::Revolve {
                region, angle_deg, ..
            } => {
                let mut profile = View::named(&format!(
                    "Revolution profile · {angle_deg}° in sketch frame"
                ));
                trace(&mut profile, region, |p| p)?;
                views.push(profile)
            }
            _ => {}
        }
    }
    for v in [plan, front, section] {
        if v.edges.iter().any(|[x, y, u, t]| x != u || y != t) || !v.circles.is_empty() {
            views.push(v)
        }
    }
    Ok(views)
}
pub(super) fn assembly(s: &Session) -> Result<Vec<View>, String> {
    let Some(root) = model::assembly(s.scene())? else {
        return Ok(vec![]);
    };
    let poses = model::poses(s.scene(), root, &Default::default())?;
    let members = model::members(s.scene(), root);
    let mut designs = BTreeMap::new();
    for member in &members {
        if !poses.contains_key(&member.slot) {
            return Err(format!(
                "Resolve occurrence {} before preparing its assembly view.",
                member.number
            ));
        }
        if !designs.contains_key(&member.design) {
            let shape = model::design(&s.project().0, s.generation().0, s, &member.design)?;
            if shape.blocks.is_empty() {
                return Err(format!(
                    "{} has no drawable assembly envelope.",
                    member.design
                ));
            }
            designs.insert(member.design.clone(), shape);
        }
    }
    let boxes = model::world_boxes(&members, &poses, &designs);
    let mut views = vec![];
    for (title, axes) in [
        ("Assembly plan · occurrence envelopes", [0, 1]),
        ("Assembly front · occurrence envelopes", [0, 2]),
    ] {
        let mut view = View::named(title);
        for body in &boxes {
            let project = |corner: usize| {
                axes.map(|i| {
                    body.centre[i]
                        + (0..3)
                            .map(|j| {
                                let sign = if corner & (1 << j) == 0 { -1. } else { 1. };
                                body.axes[j][i] * body.half[j] * sign
                            })
                            .sum::<f64>()
                })
            };
            for corner in 0..8 {
                for axis in [1, 2, 4] {
                    if corner & axis != 0 {
                        continue;
                    }
                    let [x, y] = project(corner);
                    let [u, v] = project(corner | axis);
                    if x != u || y != v {
                        view.edges.push([x, y, u, v])
                    }
                }
            }
            if body.block == 0 {
                view.tags
                    .push((axes.map(|i| body.centre[i]), body.number as u32))
            }
        }
        if !view.edges.is_empty() {
            views.push(view)
        }
    }
    Ok(views)
}

pub(super) fn exports(
    s: &Session,
    d: &mut Delivery,
    sheet: &drawing::PartSheet,
    paths: &mut BTreeSet<String>,
) -> Result<(), String> {
    let Some(name) = x::part_of(&sheet.part) else {
        return Err("Resolve the accepted part name.".into());
    };
    let history = cad::from_json(s.bytes_of(&sheet.part).ok_or("Missing part history.")?)
        .map_err(|e| e.to_string())?;
    let revision = history.revision();
    let path = x::record_path(name);
    let src = |path: &str| ObjectRef::source(s.project(), path).map_err(|e| e.to_string());
    let step = x::step_path(name);
    let build = x::build_path(name);
    if s.bytes_of(&step).is_some() || s.bytes_of(&build).is_some() {
        let record = x::Record::from_json(
            s.bytes_of(&path)
                .ok_or("Review the missing solid record.")?,
        )?;
        record.at(&revision)?;
        if record.part != name {
            return Err("The export record names another part.".into());
        }
        let hash = |key: &str| s.sources().get(key).map(|m| m.digest.as_str());
        let (st, built) = record.freshness(&revision, hash(&step), hash(&build));
        for (file, state, process) in [
            (&step, st, "AP242 accepted solid"),
            (&build, built, "3MF additive build"),
        ] {
            let Some(member) = s.sources().get(file) else {
                continue;
            };
            if state != x::Freshness::Current
                || !member.inputs.contains(&sheet.part)
                || member.role != lince_ailuros_package::Role::Derived
            {
                return Err(format!(
                    "Re-export {file} from this revision. Its geometry, stamp or inputs are stale."
                ));
            }
            s.registry()
                .validate(file, &member.bytes)
                .map_err(|e| e.to_string())?;
            let inside = file
                .strip_prefix("mechanical/")
                .ok_or("Unknown mechanical source.")?;
            let out = PackagePath::new(&format!("release/{inside}")).map_err(|e| e.to_string())?;
            let mut inputs = vec![src(&path)?, src(file)?];
            for key in &member.inputs {
                inputs.push(src(key)?);
                paths.insert(key.clone());
            }
            paths.extend([path.clone(), file.clone()]);
            let tool = format!("{} {} · {process}", record.kernel, record.version);
            let basis = release::Basis::new(
                "mm",
                "Accepted part frame and stamped export transform",
                process,
            );
            d.files.insert(
                out,
                Produced::new(member.bytes.clone(), inputs, &tool, &d.revision).based_on(basis),
            );
        }
    }
    let Some((_, list)) = d
        .files
        .iter()
        .find(|(p, _)| p.as_str() == "release/kit-list.json")
    else {
        return Ok(());
    };
    let data: serde_json::Value = serde_json::from_slice(&list.bytes).map_err(|e| e.to_string())?;
    let Some(item) = data["parts"].as_array().and_then(|items| {
        items
            .iter()
            .find(|part| part["part"].as_str() == Some(&sheet.part))
    }) else {
        return Ok(());
    };
    if item["origin"].as_str() != Some("fabricated") {
        return Ok(());
    }
    let built = cad::rebuild(&history).map_err(|e| cad::describe(&e))?;
    let mut inputs = list.inputs.clone();
    let mut add = |key: &str| -> Result<(), String> {
        let reference = src(key)?;
        if !inputs.contains(&reference) {
            inputs.push(reference)
        }
        paths.insert(key.to_owned());
        Ok(())
    };
    add(&sheet.part)?;
    let library = lince_specimen::properties::library::PATH;
    if s.bytes_of(library).is_some() {
        add(library)?;
    }
    for op in &built.program.steps {
        if let Step::Import { file, sha256, .. } = op {
            if s.sources().get(file).is_none_or(|m| m.digest != *sha256) {
                return Err(format!("Review changed STEP import {file}."));
            }
            add(file)?;
        }
    }
    let mut blanks = vec![];
    for (key, strip) in &built.sheets {
        let shape = strip.flat()?;
        let bends = shape
            .bends
            .iter()
            .map(|v| {
                serde_json::json!({"offset_mm":v.station,
            "inside_radius_mm":v.bend.inside_radius,"angle_deg":v.bend.angle_deg})
            })
            .collect::<Vec<_>>();
        blanks.push(
            serde_json::json!({"sheet":key.0,"length_mm":shape.length,"width_mm":shape.stock.width,
            "thickness_mm":shape.stock.thickness,"k":shape.stock.k,"bends":bends}),
        );
    }
    let extents = sheet
        .lengths
        .iter()
        .map(|dim| {
            serde_json::json!({"feature":dim.id,"view":dim.view,
        "check":dim.method,"endpoints_mm":dim.endpoints,"nominal":dim.note.nominal.text,
        "low":dim.note.limits.0.text,"high":dim.note.limits.1.text})
        })
        .collect::<Vec<_>>();
    let detail = serde_json::json!({"schema":"ailuros.operations/1","part":sheet.part,"history":revision,"process":item["process"],
        "quantity":item["quantity"],"cut":sheet.cut,"inspection":extents,"callouts":sheet.drawing.notes,
        "flat_blanks":blanks,"geometry":built.program});
    let out =
        PackagePath::new(&format!("release/{name}.operations.json")).map_err(|e| e.to_string())?;
    let basis = release::Basis::new(
        "mm and degrees",
        "part datum and section frames",
        "reviewed profile, analytic operations and flat blank bend stations",
    );
    d.files.insert(
        out,
        Produced::new(
            serde_json::to_vec_pretty(&detail).map_err(|e| e.to_string())?,
            inputs,
            "ailuros-operations/1",
            &d.revision,
        )
        .based_on(basis),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn section_interpolates_taper_and_clips_blind_drills() {
        let mut b = Built::default();
        b.solid.extent_mm = [[-20., 20.], [-10., 10.], [0., 8.]];
        b.program.steps.push(Step::Extrude {
            body: "plate".into(),
            frame: lince_world::cad::solid::Frame::BASE,
            region: Region::rectangle(40., 20.),
            height_mm: 8.,
            top_scale: 0.5,
        });
        b.program.steps.push(Step::Hole {
            body: "plate".into(),
            origin: [0., 1., 8.],
            direction: [0., 0., -1.],
            diameter_mm: 4.,
            depth_mm: Some(2.),
        });
        let views = profiles(&b).unwrap();
        assert_eq!(views[0].circles, vec![[0., 1., 2.]]);
        let section = views.iter().find(|v| v.title.contains("Section")).unwrap();
        assert!(section.circles.is_empty());
        assert!(
            section
                .edges
                .iter()
                .any(|[x, _, u, _]| (u - x).abs() == 30.)
        );
    }
}
