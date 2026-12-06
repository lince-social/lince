use crate::{
    place_form::Form,
    place_mesh_file::{Surface, encode, publish},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
/// The replay input of the stage (a fictional workshop yard), composed when no recipe is named.
const BUNDLED: &str = include_str!("../fixtures/local-place-079.json");
#[derive(Clone, Serialize, Deserialize)]
struct Source {
    revision: String,
    captured: String,
    credit: String,
}
#[derive(Deserialize)]
struct Terrain {
    origin: [f64; 2],
    spacing: [f64; 2],
    width: usize,
    height: usize,
    z: Vec<Option<f64>>,
}
#[derive(Deserialize)]
struct Building {
    id: String,
    polygon: Vec<[f64; 2]>,
}
#[derive(Deserialize)]
struct Height {
    wall: f64,
    roof: f64,
}
#[derive(Deserialize)]
struct Scene {
    frame: String,
    sources: BTreeMap<String, Source>,
    terrain: Terrain,
    footprints: Vec<Building>,
    heights: BTreeMap<String, Height>,
    colours: BTreeMap<String, [u8; 3]>,
}
const FORM: Form = Form {
    fields: &[
        ("Local composition JSON (blank for the bundled yard)", ""),
        ("New candidate glTF path", ""),
        ("Inspect building ID", "home"),
        ("Reviewed revision", ""),
    ],
    actions: &[
        "Preview place",
        "Inspect contributions",
        "Accept place",
        "Reopen accepted place",
    ],
    apply,
};
fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn ring(v: &[[f64; 2]]) -> Result<Vec<[usize; 3]>, String> {
    if !(3..=128).contains(&v.len()) || v.iter().flatten().any(|n| !n.is_finite() || n.abs() > 1e6)
    {
        return Err("Expected a simple footprint in local metres".into());
    }
    let mut remaining = (0..v.len()).collect::<Vec<_>>();
    let area = (1..v.len() - 1)
        .map(|i| cross(v[0], v[i], v[i + 1]))
        .sum::<f64>();
    if area <= 1e-10 {
        return Err("Use a non-degenerate counterclockwise exterior ring".into());
    }
    let mut faces = vec![];
    while remaining.len() > 2 {
        let mut ear = None;
        let len = remaining.len();
        for i in 0..len {
            let [a, b, c] = [
                remaining[(i + len - 1) % len],
                remaining[i],
                remaining[(i + 1) % len],
            ];
            if cross(v[a], v[b], v[c]) <= 1e-10 {
                continue;
            }
            if remaining.iter().any(|&k| {
                k != a
                    && k != b
                    && k != c
                    && cross(v[a], v[b], v[k]) >= 0.
                    && cross(v[b], v[c], v[k]) >= 0.
                    && cross(v[c], v[a], v[k]) >= 0.
            }) {
                continue;
            }
            ear = Some((i, [a, b, c]));
            break;
        }
        let (i, f) = ear.ok_or("Footprint could not be triangulated")?;
        faces.push(f);
        remaining.remove(i);
    }
    Ok(faces)
}
impl Terrain {
    fn height_at(&self, p: [f64; 2]) -> Option<f64> {
        let x = (p[0] - self.origin[0]) / self.spacing[0];
        let y = (p[1] - self.origin[1]) / self.spacing[1];
        if !(0.0..=self.width as f64 - 1.).contains(&x)
            || !(0.0..=self.height as f64 - 1.).contains(&y)
        {
            return None;
        }
        let i = (x.floor() as usize).min(self.width - 2);
        let j = (y.floor() as usize).min(self.height - 2);
        let (u, v) = (x - i as f64, y - j as f64);
        let k = j * self.width + i;
        let mut z = 0.;
        for (k, w) in [
            (k, (1. - u) * (1. - v)),
            (k + 1, u * (1. - v)),
            (k + self.width, (1. - u) * v),
            (k + self.width + 1, u * v),
        ] {
            if w > 0. {
                z += self.z[k]? * w
            }
        }
        Some(z)
    }
}
fn build(scene: &Scene) -> Result<(Surface, Value), String> {
    if scene.frame.trim().is_empty() {
        return Err("Declare a local frame in metres".into());
    }
    for key in ["terrain", "footprints", "heights", "appearance"] {
        if scene
            .sources
            .get(key)
            .is_none_or(|s| s.revision.is_empty() || s.captured.is_empty() || s.credit.is_empty())
        {
            return Err(format!(
                "Missing revision, capture date or attribution for {key}"
            ));
        }
    }
    let t = &scene.terrain;
    if t.width < 2
        || t.height < 2
        || t.width.checked_mul(t.height) != Some(t.z.len())
        || t.z.len() > 100_000
        || t.spacing.iter().any(|v| !v.is_finite() || *v <= 0.)
        || scene.footprints.len() > 1000
    {
        return Err("Invalid or oversized terrain or building set".into());
    }
    let mut m = Surface::default();
    let mut vertex = vec![None; t.z.len()];
    for (k, &z) in t.z.iter().enumerate() {
        if let Some(z) = z {
            vertex[k] = Some(m.vertices.len() as u32);
            m.vertices.push([
                (t.origin[0] + (k % t.width) as f64 * t.spacing[0]) as f32,
                (t.origin[1] + (k / t.width) as f64 * t.spacing[1]) as f32,
                z as f32,
            ]);
            m.colours.push([118, 135, 97])
        }
    }
    let mut holes = 0;
    for j in 0..t.height - 1 {
        for i in 0..t.width - 1 {
            let a = j * t.width + i;
            if let [Some(a), Some(b), Some(c), Some(d)] = [
                vertex[a],
                vertex[a + 1],
                vertex[a + t.width],
                vertex[a + t.width + 1],
            ] {
                m.faces.extend([[a, b, c], [b, d, c]])
            } else {
                holes += 1
            }
        }
    }
    let mut features = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for b in &scene.footprints {
        if b.id.is_empty() || !seen.insert(&b.id) {
            return Err("Building IDs must be unique".into());
        }
        let p = &b.polygon;
        let roof = ring(p)?;
        let Some(h) = scene.heights.get(&b.id) else {
            features.insert(&b.id, json!({"unknown":"missing height"}));
            continue;
        };
        if h.wall <= 0. || h.roof < 0. {
            return Err(format!("Invalid height for {}", b.id));
        }
        let Some(z) = p
            .iter()
            .map(|&p| t.height_at(p))
            .collect::<Option<Vec<_>>>()
        else {
            features.insert(&b.id, json!({"unknown":"no terrain at footprint"}));
            continue;
        };
        let base = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let colour = scene.colours.get(&b.id).copied().unwrap_or([170; 3]);
        let first = m.faces.len();
        let k = m.vertices.len() as u32;
        let n = p.len() as u32;
        for top in [false, true] {
            for (i, &[x, y]) in p.iter().enumerate() {
                m.vertices.push([
                    x as f32,
                    y as f32,
                    if top { base + h.wall } else { z[i] } as f32,
                ]);
                m.colours.push(colour)
            }
        }
        for i in 0..n {
            let a = k + i;
            let b = k + (i + 1) % n;
            m.faces.extend([[a, b, b + n], [a, b + n, a + n]])
        }
        if h.roof == 0. {
            for [a, b, c] in roof {
                m.faces
                    .push([k + n + a as u32, k + n + b as u32, k + n + c as u32])
            }
        } else {
            if (0..p.len()).any(|i| cross(p[i], p[(i + 1) % p.len()], p[(i + 2) % p.len()]) < 0.) {
                return Err("Pyramid roof requires a convex footprint; use a flat roof for concave features".into());
            }
            let centre = [0, 1].map(|axis| p.iter().map(|p| p[axis]).sum::<f64>() / p.len() as f64);
            let apex = m.vertices.len() as u32;
            m.vertices.push([
                centre[0] as f32,
                centre[1] as f32,
                (base + h.wall + h.roof) as f32,
            ]);
            m.colours.push(colour);
            for i in 0..n {
                m.faces.push([k + n + i, k + n + (i + 1) % n, apex])
            }
        }
        features.insert(&b.id,json!({"first_face":first,"face_count":m.faces.len()-first,"sources":["terrain","footprints","heights"],"appearance":if scene.colours.contains_key(&b.id){"appearance source"}else{"neutral fallback"},"eave_m":base+h.wall,"ridge_m":base+h.wall+h.roof}));
    }
    Ok((
        m,
        json!({"method":"local-extrusion-roof/v1","frame":scene.frame,"sources":scene.sources,"buildings":features,"unknown_terrain_cells":holes}),
    ))
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    if action == "Reopen accepted place" {
        let m = lince_world::model::import_file(&crate::place_form::path(&v[1]))
            .map_err(|e| e.to_string())?;
        return Ok((
            v.to_vec(),
            format!("Reopened local place: {} triangles.", m.triangles),
        ));
    }
    let s: Scene = if v[0].trim().is_empty() {
        serde_json::from_str(BUNDLED).map_err(|e| e.to_string())?
    } else {
        let recipe = crate::place_form::path(&v[0]);
        if std::fs::metadata(&recipe).map_err(|e| e.to_string())?.len() > 16 << 20 {
            return Err("Local recipe exceeds 16 MiB".into());
        }
        serde_json::from_reader(std::fs::File::open(&recipe).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?
    };
    let (m, metadata) = build(&s)?;
    let bytes = encode(&m, metadata.clone())?;
    let hash = lince_world::package::hex(&lince_world::package::digest(&bytes));
    let mut next = v.to_vec();
    if action == "Accept place" {
        if hash != v[3] {
            return Err("Review the changed inputs before acceptance".into());
        }
        publish(&crate::place_form::path(&v[1]), &bytes)?
    }
    next[3] = hash;
    Ok((
        next,
        format!(
            "{} faces. Missing terrain cells {}. Building {}: {}. Contributions {}.",
            m.faces.len(),
            metadata["unknown_terrain_cells"],
            v[2],
            metadata["buildings"][&v[2]],
            metadata["sources"]
        ),
    ))
}
crate::place_form::declare_form!(
    "compose_local",
    "Compose a local place",
    "Preview attributed terrain and extruded buildings in a named local coordinate frame."
);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concave_footprint_has_area_preserving_ears() {
        let p = [[0., 0.], [2., 0.], [2., 1.], [1., 0.5], [0., 1.]];
        let t = ring(&p).unwrap();
        assert_eq!(t.len(), 3);
        assert!(
            (t.iter()
                .map(|&[a, b, c]| cross(p[a], p[b], p[c]))
                .sum::<f64>()
                - 3.)
                .abs()
                < 1e-8
        )
    }
}
