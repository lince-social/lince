//! The Laboratory's doorway bake bench (Workspace stage 031): the "Bake protected mesh detail"
//! form's own operations (`crate::mesh_bake::apply`) on a room wall generated in code — 4 m by
//! 2.5 m in 0.25 m squares (256 triangles) with a 1 m by 2 m doorway at its foot — and one mount
//! vertex at (0.5, 2.25) m, written as a glTF to a scratch directory that goes with the run. The
//! simplification is previewed with its face counts and certified two-sided bound; the preview is
//! cancelled once, and a bake then refused until it is previewed again; the reviewed result is
//! baked to a new file and the editable source reopened. The baked file is read back: the same
//! dimensions, every open-boundary vertex of the doorway and the outer edge kept, the mount kept;
//! and both surfaces are sampled against each other at four times the review's rate, every point
//! within the reported bound.

use lince_world::bvh::TriBvh;
use lince_world::math::Vec3;
use lince_world::model::{ModelAsset, import_file};
use serde_json::json;

use crate::place_mesh_file::{Surface, encode};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Bake a doorway room";

const SIDE: f32 = 0.25;
const TOLERANCE: f32 = 0.1;
/// The mount: grid column 2, row 9.
const MOUNT: [f32; 2] = [0.5, 2.25];

/// The wall in the x–z plane (z up), the doorway's cells left out.
fn wall() -> Surface {
    let cell = |x: u32, y: u32| !((6..10).contains(&x) && y < 8);
    let mut index = std::collections::BTreeMap::new();
    let mut surface = Surface {
        vertices: Vec::new(),
        colours: Vec::new(),
        faces: Vec::new(),
    };
    let mut id = |surface: &mut Surface, x: u32, y: u32| -> u32 {
        *index.entry((x, y)).or_insert_with(|| {
            surface
                .vertices
                .push([x as f32 * SIDE, 0.0, y as f32 * SIDE]);
            surface.colours.push([200, 190, 170]);
            (surface.vertices.len() - 1) as u32
        })
    };
    for y in 0..10 {
        for x in 0..16 {
            if !cell(x, y) {
                continue;
            }
            let a = id(&mut surface, x, y);
            let b = id(&mut surface, x + 1, y);
            let c = id(&mut surface, x + 1, y + 1);
            let d = id(&mut surface, x, y + 1);
            surface.faces.push([a, b, c]);
            surface.faces.push([a, c, d]);
        }
    }
    surface
}

fn positions(m: &ModelAsset) -> Vec<Vec3> {
    m.meshes
        .iter()
        .flat_map(|mesh| mesh.data.vertices.iter().map(|v| Vec3::from_array(v.pos)))
        .collect()
}

fn triangles(m: &ModelAsset) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for mesh in &m.meshes {
        let at = |i: u32| Vec3::from_array(mesh.data.vertices[i as usize].pos);
        let level = &mesh.data.levels[0];
        let (start, len) = level.indices;
        for t in mesh.data.indices[start as usize..(start + len) as usize].chunks_exact(3) {
            let f = level.first_vertex;
            out.push([at(t[0] + f), at(t[1] + f), at(t[2] + f)]);
        }
    }
    out
}

/// The vertices on an edge used by one triangle alone.
fn boundary(tris: &[[Vec3; 3]]) -> Vec<Vec3> {
    let key = |v: Vec3| v.to_array().map(|c| (c * 1e4).round() as i64);
    let mut edges = std::collections::BTreeMap::new();
    for t in tris {
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (a, b) = (key(t[i]), key(t[j]));
            *edges
                .entry(if a < b { (a, b) } else { (b, a) })
                .or_insert(0) += 1;
        }
    }
    let mut out = std::collections::BTreeSet::new();
    for ((a, b), n) in edges {
        if n == 1 {
            out.insert(a);
            out.insert(b);
        }
    }
    out.into_iter()
        .map(|k| Vec3::from_array(k.map(|c| c as f32 / 1e4)))
        .collect()
}

fn has(points: &[Vec3], p: Vec3) -> bool {
    points.iter().any(|q| (*q - p).length() < 1e-4)
}

/// The largest distance from points sampled on `from` (each triangle at `n` per edge) to `to`.
fn sampled(from: &[[Vec3; 3]], to: &[[Vec3; 3]], spacing: f32) -> f32 {
    let tree = TriBvh::build(to.to_vec());
    let mut worst = 0f32;
    for &[a, b, c] in from {
        let edge = (a - b).length().max((a - c).length()).max((b - c).length());
        let n = (edge / spacing).ceil().max(1.) as usize;
        for i in 0..=n {
            for j in 0..=n - i {
                let p = a + (b - a) * (i as f32 / n as f32) + (c - a) * (j as f32 / n as f32);
                if let Some(hit) = tree.nearest(p, f32::MAX) {
                    worst = worst.max(hit.distance);
                }
            }
        }
    }
    worst
}

fn extent(points: &[Vec3]) -> String {
    let lo = points
        .iter()
        .fold(Vec3::splat(f32::INFINITY), |a, p| a.min(*p));
    let hi = points
        .iter()
        .fold(Vec3::splat(f32::NEG_INFINITY), |a, p| a.max(*p));
    let mut sides: Vec<f32> = (hi - lo)
        .to_array()
        .into_iter()
        .filter(|s| *s > 1e-4)
        .collect();
    sides.sort_by(|a, b| b.total_cmp(a));
    sides
        .iter()
        .map(|s| ((s * 1000.).round() / 1000.).to_string())
        .collect::<Vec<_>>()
        .join(" × ")
}

fn run() -> Result<(String, Vec<String>), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let source = dir.path().join("doorway-room.gltf");
    let baked = dir.path().join("doorway-room-baked.gltf");
    let bytes = encode(&wall(), json!({}))?;
    std::fs::write(&source, bytes).map_err(|e| e.to_string())?;
    let model = import_file(&source).map_err(|e| e.to_string())?;
    let source_points = positions(&model);
    let source_tris = triangles(&model);
    // The mount as the import numbers it: the one vertex at (0.5, 2.25) m in the wall's plane.
    let mount = source_points
        .iter()
        .position(|p| {
            let mut a = p.to_array().map(f32::abs);
            a.sort_by(f32::total_cmp);
            a[0] < 1e-4 && (a[1] - MOUNT[0]).abs() < 1e-4 && (a[2] - MOUNT[1]).abs() < 1e-4
        })
        .ok_or("the mount vertex is not in the source")?;
    let mount_at = source_points[mount];
    let mut fields = vec![
        source.to_string_lossy().into_owned(),
        // Half the faces: the 68 locked boundary vertices and the mount need at least 68
        // triangles, so a quarter (64) cannot be reached and the form refuses it.
        "0.5".to_owned(),
        TOLERANCE.to_string(),
        format!("[[0,{mount}]]"),
        baked.to_string_lossy().into_owned(),
        String::new(),
    ];
    let mut lines = vec![format!(
        "Source · {} triangles · {} m · doorway 1 × 2 m · mount vertex {mount} at (0.5, 2.25) m",
        model.triangles,
        extent(&source_points)
    )];

    let apply = |action: &str, fields: &[String]| crate::mesh_bake::apply(action, fields);
    // A quarter of the faces cannot be reached past the locks: refused, not kept silently.
    let mut quarter = fields.clone();
    quarter[1] = "0.25".to_owned();
    let unreachable = apply("Preview simplification", &quarter)
        .err()
        .unwrap_or_else(|| "previewed".to_owned());
    lines.push(format!("Preview at a quarter of the faces · {unreachable}"));
    let (next, report) = apply("Preview simplification", &fields)?;
    fields = next;
    lines.push(format!(
        "Preview at half of the faces within {TOLERANCE} m · {report}"
    ));
    let bound: f32 = report
        .rsplit_once("certified ")
        .and_then(|(_, b)| b.trim_end_matches(" m").parse().ok())
        .ok_or("no certified bound in the report")?;
    let (next, said) = apply("Cancel preview", &fields)?;
    fields = next;
    lines.push(format!("Cancelled · {said}"));
    let refused = apply("Bake reviewed detail", &fields)
        .err()
        .unwrap_or_default();
    lines.push(format!("Bake without a review · refused: {refused}"));
    let (next, _) = apply("Preview simplification", &fields)?;
    fields = next;
    let (next, _) = apply("Bake reviewed detail", &fields)?;
    fields = next;
    lines.push(format!(
        "Baked the reviewed detail to a new file · {}",
        if baked.exists() { "written" } else { "missing" }
    ));
    let (_, reopened) = apply("Reopen editable source", &fields)?;
    lines.push(format!("Reopened · {reopened}"));

    let out = import_file(&baked).map_err(|e| e.to_string())?;
    let out_points = positions(&out);
    let out_tris = triangles(&out);
    let edge = boundary(&source_tris);
    let kept = edge.iter().filter(|p| has(&out_points, **p)).count();
    lines.push(format!(
        "Baked · {} triangles · {} m · {kept} of {} open-boundary vertices kept · mount {}",
        out_tris.len(),
        extent(&out_points),
        edge.len(),
        if has(&out_points, mount_at) {
            "kept"
        } else {
            "lost"
        }
    ));
    let spacing = 0.25 * TOLERANCE;
    let worst =
        sampled(&out_tris, &source_tris, spacing).max(sampled(&source_tris, &out_tris, spacing));
    let within = worst <= bound;
    lines.push(format!(
        "Sampled both ways every {spacing} m (four times the review's rate) · {}",
        if within {
            "every point within the reported bound"
        } else {
            "a point lies outside the reported bound"
        }
    ));

    let fewer = out_tris.len() < source_tris.len();
    let status = if within
        && unreachable.contains("is not reachable")
        && fewer
        && kept == edge.len()
        && has(&out_points, mount_at)
        && extent(&out_points) == extent(&source_points)
    {
        "Bake a doorway room: an unreachable target refused; fewer faces, the doorway, the outer edge and the mount kept, within the certified bound"
    } else {
        "Bake a doorway room: a check did not hold"
    };
    Ok((status.to_owned(), lines))
}

/// "Bake a doorway room": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    run().unwrap_or_else(|e| (format!("Bake a doorway room: {e}"), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_doorway_room_bakes_within_its_bound() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Bake a doorway room: an unreachable target refused; fewer faces, the doorway, the outer edge and the mount kept, within the certified bound",
            "{lines:#?}"
        );
        assert_eq!(
            lines[1],
            "Preview at a quarter of the faces · Mesh 0: 64 of 256 faces is not reachable while its open boundaries, seams, mounts and the 0.1 m tolerance hold; nothing was reduced. Raise the target fraction or the tolerance"
        );
    }
}
