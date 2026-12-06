use crate::{
    place_form::Form,
    place_mesh_file::{Surface, encode, publish},
};
use lince_world::{bvh::TriBvh, math::Vec3, model::import_file, simplify::protected_chain};
use serde_json::json;
use std::path::Path;
const FORM: Form = Form {
    fields: &[
        ("Editable input glTF or GLB", ""),
        ("Target triangle fraction", "0.5"),
        ("Maximum dimensional error (m)", "0.05"),
        ("Mount vertices [mesh,vertex]", "[]"),
        ("New baked glTF path", ""),
        ("Reviewed content hash", ""),
    ],
    actions: &[
        "Preview simplification",
        "Cancel preview",
        "Bake reviewed detail",
        "Reopen editable source",
    ],
    apply,
};
fn certify(
    from: &[[Vec3; 3]],
    to: &[[Vec3; 3]],
    tolerance: f32,
    budget: &mut usize,
) -> Result<f32, String> {
    let tree = TriBvh::build(to.to_vec());
    let mut max = 0f32;
    for &[a, b, c] in from {
        let edge = (a - b).length().max((a - c).length()).max((b - c).length());
        let n = (edge / (0.5 * tolerance)).ceil().max(1.);
        if !n.is_finite() || n > 1024. {
            return Err("A finer error target exceeds this bounded review".into());
        }
        let n = n as usize;
        let count = (n + 1) * (n + 2) / 2;
        if count > *budget {
            return Err("Two-sided certification exceeds the sample budget; raise the tolerance or select a smaller mesh".into());
        }
        *budget -= count;
        let mut worst = 0f32;
        for i in 0..=n {
            for j in 0..=n - i {
                let p = a + (b - a) * (i as f32 / n as f32) + (c - a) * (j as f32 / n as f32);
                let d = tree
                    .nearest(p, f32::MAX)
                    .ok_or("No comparison surface")?
                    .distance;
                worst = worst.max(d)
            }
        }
        let coord = a
            .abs()
            .max_element()
            .max(b.abs().max_element())
            .max(c.abs().max_element());
        max = max.max(worst + edge / n as f32 + 64. * f32::EPSILON * (coord + edge + 1.));
    }
    Ok(max)
}
pub(crate) fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let mut next = v.to_vec();
    if action == "Cancel preview" {
        next[5].clear();
        return Ok((next, "Discarded the reviewed representation.".into()));
    }
    let model = import_file(Path::new(&v[0])).map_err(|e| e.to_string())?;
    if action == "Reopen editable source" {
        return Ok((
            next,
            format!(
                "Source is editable: {} meshes, {} full-detail triangles.",
                model.meshes.len(),
                model.triangles
            ),
        ));
    }
    if model.triangles > 80000 {
        return Err("Select at most 80,000 source faces".into());
    }
    let frac: f32 = v[1].parse().map_err(|_| "Invalid reduction")?;
    let tolerance: f32 = v[2].parse().map_err(|_| "Invalid tolerance")?;
    if !(0.01..1.).contains(&frac) || !tolerance.is_finite() || tolerance <= 0. {
        return Err("Specify a fraction below one and a positive metre tolerance".into());
    }
    let pins: Vec<[usize; 2]> = serde_json::from_str(&v[3]).map_err(|e| e.to_string())?;
    if pins.iter().any(|&[m, i]| {
        model
            .meshes
            .get(m)
            .is_none_or(|mesh| i >= mesh.data.vertices.len())
    }) {
        return Err("Mount vertex outside source".into());
    }
    let mut surface = Surface::default();
    let mut correspondence = Vec::new();
    let mut vertices = Vec::new();
    let mut report = Vec::new();
    let mut budget = 2_000_000;
    for (mi, m) in model.meshes.iter().enumerate() {
        let positions: Vec<_> = m
            .data
            .vertices
            .iter()
            .map(|v| Vec3::from_array(v.pos))
            .collect();
        let l = &m.data.levels[0];
        let (start, len) = l.indices;
        let original = &m.data.indices[start as usize..(start + len) as usize];
        let orig: Vec<_> = original.iter().map(|i| i + l.first_vertex).collect();
        let locks = pins
            .iter()
            .filter_map(|&[m, i]| (m == mi).then_some(i as u32))
            .collect::<Vec<_>>();
        let target = ((orig.len() / 3) as f32 * frac).ceil() as usize;
        let mut map = Vec::new();
        let reduced = protected_chain(
            &positions,
            &orig,
            &[target.max(1)],
            tolerance,
            &locks,
            true,
            Some(&mut map),
        );
        // No level: the simplifier ran out of collapses the locks and the tolerance allow before
        // the target. Said, not baked silently at full detail.
        let Some(level) = reduced.first() else {
            return Err(format!(
                "Mesh {mi}: {} of {} faces is not reachable while its open boundaries, seams, mounts and the {tolerance} m tolerance hold; nothing was reduced. Raise the target fraction or the tolerance",
                target.max(1),
                orig.len() / 3
            ));
        };
        let (idx, ids) = (level.indices.clone(), map.remove(0));
        let triangles = |i: &[u32]| {
            i.chunks_exact(3)
                .map(|t| {
                    [
                        positions[t[0] as usize],
                        positions[t[1] as usize],
                        positions[t[2] as usize],
                    ]
                })
                .collect::<Vec<_>>()
        };
        let a = triangles(&orig);
        let b = triangles(&idx);
        let bound = if orig == idx {
            0.
        } else {
            certify(&a, &b, tolerance, &mut budget)?.max(certify(&b, &a, tolerance, &mut budget)?)
        };
        if bound > tolerance {
            return Err(format!(
                "Mesh {mi} requires {bound:.6} m, exceeding {tolerance:.6} m"
            ));
        }
        let mut ids_out = std::collections::BTreeMap::new();
        for tri in idx.chunks_exact(3) {
            let mut f = [0; 3];
            for (k, &i) in tri.iter().enumerate() {
                f[k] = *ids_out.entry(i).or_insert_with(|| {
                    let out = surface.vertices.len() as u32;
                    surface.vertices.push(positions[i as usize].to_array());
                    let rgba = m.data.vertices[i as usize].colour.to_le_bytes();
                    let tint = model
                        .materials
                        .get(m.material)
                        .map_or([1.; 4], |m| m.colour);
                    surface.colours.push(std::array::from_fn(|k| {
                        (rgba[k] as f32 * tint[k]).round() as u8
                    }));
                    vertices.push([mi as u32, i]);
                    out
                })
            }
            surface.faces.push(f)
        }
        correspondence.extend(ids.into_iter().map(|i| [mi as u32, i]));
        report.push(format!(
            "mesh {mi}: {} → {} faces; certified {bound:.6} m",
            a.len(),
            b.len()
        ));
    }
    let file = encode(
        &surface,
        json!({"source_faces":correspondence,"source_vertices":vertices,"error_certificate":report,"protected_mounts":pins}),
    )?;
    let id = lince_world::package::hex(&lince_world::package::digest(&file));
    if action == "Bake reviewed detail" {
        if v[5] != id {
            return Err("Preview this source and tolerance before baking".into());
        }
        publish(Path::new(&v[4]), &file)?;
    }
    next[5] = id;
    Ok((next, report.join("\n")))
}
crate::place_form::declare_form!(
    "mesh_bake",
    "Bake protected mesh detail",
    "Reduce mesh detail while keeping open boundaries and selected mounts fixed."
);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independently_offset_planes_are_inside_the_certificate() {
        let a = [[Vec3::ZERO, Vec3::X, Vec3::Y]];
        let b = a.map(|t| t.map(|v| v + Vec3::Z * 0.05));
        let d = certify(&a, &b, 0.2, &mut 20000).unwrap();
        assert!(d >= 0.05 && d <= 0.2);
    }
}
