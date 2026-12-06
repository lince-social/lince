//! Read a bounded, triangular FACETED_BREP in explicitly assumed millimetres.
//! Each pair of coincident point records is welded to one existing point. The
//! closed, consistently oriented surface and positive volume are checked afterwards.
use super::TOL_MM;
use std::collections::{BTreeMap, BTreeSet};

pub const METHOD: &str = "cad.heal-faceted-mm/1";
pub const EXAMPLE: &[u8] = include_bytes!("../../data/gapped-tetrahedron.stp");

enum Entity {
    Point([f64; 3]),
    Loop(Vec<u32>),
    Bound(u32, bool),
    Face(u32),
    Shell(Vec<u32>),
    Solid(u32),
}

fn ids(list: &str) -> Result<Vec<u32>, String> {
    list.split(',')
        .map(|s| {
            s.strip_prefix('#')
                .ok_or("expected STEP reference")?
                .parse::<u32>()
                .map_err(|_| "invalid STEP reference".into())
        })
        .collect()
}
fn id(s: &str) -> Result<u32, String> {
    s.strip_prefix('#')
        .ok_or("expected STEP reference")?
        .parse()
        .map_err(|_| "invalid STEP reference".into())
}
fn list(s: &str) -> Result<&str, String> {
    s.strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| "expected STEP list".into())
}
fn entity(rhs: &str) -> Result<Entity, String> {
    let (kind, args) = rhs
        .split_once("('',")
        .ok_or("expected an unnamed entity in the triangular STEP subset")?;
    let args = args.strip_suffix(')').ok_or("unterminated STEP entity")?;
    Ok(match kind {
        "CARTESIAN_POINT" => {
            let v: Vec<f64> = list(args)?
                .split(',')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .map_err(|_| "invalid coordinate")?;
            let point: [f64; 3] = v.try_into().map_err(|_| "expected three coordinates")?;
            if point.iter().any(|v| !v.is_finite() || v.abs() > 1e5) {
                return Err("coordinate outside bounded millimetre range".into());
            }
            Entity::Point(point)
        }
        "POLY_LOOP" => Entity::Loop(ids(list(args)?)?),
        "FACE_OUTER_BOUND" => {
            let (r, orientation) = args.split_once(',').ok_or("missing face orientation")?;
            Entity::Bound(
                id(r)?,
                match orientation {
                    ".T." => true,
                    ".F." => false,
                    _ => return Err("invalid face orientation".into()),
                },
            )
        }
        "FACE" => {
            let r = ids(list(args)?)?;
            if r.len() != 1 {
                return Err("only one outer loop per face is supported".into());
            }
            Entity::Face(r[0])
        }
        "CLOSED_SHELL" => Entity::Shell(ids(list(args)?)?),
        "FACETED_BREP" => Entity::Solid(id(args)?),
        _ => return Err(format!("unsupported STEP entity {kind}")),
    })
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn inspect(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > 1024 * 1024 {
        return Err("STEP exceeds 1 MiB".into());
    }
    let s = std::str::from_utf8(bytes).map_err(|_| "invalid STEP text")?;
    let (_, data) = s.split_once("DATA;").ok_or("missing STEP DATA section")?;
    let (data, tail) = data
        .split_once("ENDSEC;")
        .ok_or("unclosed STEP DATA section")?;
    if !s.trim_start().starts_with("ISO-10303-21;") || tail.trim() != "END-ISO-10303-21;" {
        return Err("invalid STEP envelope".into());
    }
    let mut entities = BTreeMap::new();
    for record in data.split_terminator(';') {
        let record: String = record
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        if record.is_empty() {
            continue;
        }
        let (name, rhs) = record.split_once('=').ok_or("invalid STEP assignment")?;
        if entities.len() >= 16_384 || entities.insert(id(name)?, entity(rhs)?).is_some() {
            return Err("excessive or duplicate STEP records".into());
        }
    }
    let mut solids = entities.values().filter_map(|e| {
        if let Entity::Solid(s) = e {
            Some(*s)
        } else {
            None
        }
    });
    let root = solids.next().ok_or("missing faceted solid")?;
    if solids.next().is_some() {
        return Err("expected one faceted solid".into());
    }
    let Some(Entity::Shell(faces)) = entities.get(&root) else {
        return Err("missing closed shell".into());
    };
    if !(4..=4096).contains(&faces.len()) {
        return Err("expected 4 to 4096 triangular faces".into());
    }
    let mut vertices = Vec::<[f64; 3]>::new();
    let mut indexed = BTreeMap::new();
    let mut triangles = Vec::new();
    let mut edges = BTreeMap::<(usize, usize), Vec<(usize, bool)>>::new();
    for (index, face) in faces.iter().enumerate() {
        let Some(Entity::Face(bound)) = entities.get(face) else {
            return Err("unresolved shell face".into());
        };
        let Some(Entity::Bound(lp, forward)) = entities.get(bound) else {
            return Err("unresolved outer bound".into());
        };
        let Some(Entity::Loop(corners)) = entities.get(lp) else {
            return Err("unresolved polygon loop".into());
        };
        if corners.len() != 3 {
            return Err("expected a triangular polygon".into());
        }
        let mut tri = [0; 3];
        for (&source, corner) in corners.iter().zip(&mut tri) {
            let Some(Entity::Point(p)) = entities.get(&source) else {
                return Err("unresolved polygon vertex".into());
            };
            *corner = if let Some(&i) = indexed.get(&source) {
                i
            } else {
                let mut near = vertices.iter().enumerate().filter_map(|(i, q)| {
                    let delta = sub(*p, *q);
                    (dot(delta, delta) <= TOL_MM.powi(2)).then_some(i)
                });
                let existing = near.next();
                if near.next().is_some() {
                    return Err("ambiguous vertex weld".into());
                }
                let i = existing.unwrap_or_else(|| {
                    vertices.push(*p);
                    vertices.len() - 1
                });
                indexed.insert(source, i);
                i
            };
        }
        if !*forward {
            tri.swap(1, 2)
        }
        let [a, b, c] = tri.map(|i| vertices[i]);
        let normal = cross(sub(b, a), sub(c, a));
        if dot(normal, normal) <= TOL_MM.powi(4) {
            return Err("collapsed facet after healing".into());
        }
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            edges
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push((index, a < b));
        }
        triangles.push(tri);
    }
    let mut neighbors = vec![Vec::new(); faces.len()];
    for uses in edges.values() {
        let [a, b] = uses.as_slice() else {
            return Err("open or nonmanifold edge after healing".into());
        };
        if a.1 == b.1 {
            return Err("inconsistent winding along healed edge".into());
        }
        neighbors[a.0].push(b.0);
        neighbors[b.0].push(a.0);
    }
    let mut stack = vec![0usize];
    let mut seen = BTreeSet::new();
    while let Some(f) = stack.pop() {
        if seen.insert(f) {
            stack.extend(neighbors[f].iter().copied());
        }
    }
    if seen.len() != faces.len() {
        return Err("disconnected shells".into());
    }
    let origin = vertices[0];
    let volume: f64 = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| sub(vertices[i], origin));
            dot(a, cross(b, c)) / 6.
        })
        .sum();
    if volume <= TOL_MM.powi(3) {
        return Err("nonpositive shell volume".into());
    }
    Ok(format!(
        "{} triangles · {} welded point records · tolerance {TOL_MM} mm · enclosed volume {volume:.8} mm³",
        faces.len(),
        indexed.len() - vertices.len()
    ))
}
pub fn method(bytes: &[u8], params: &[u8]) -> Result<Vec<u8>, String> {
    if !params.is_empty() {
        return Err("unexpected healing parameters".into());
    }
    Ok(inspect(bytes)?.into_bytes())
}
