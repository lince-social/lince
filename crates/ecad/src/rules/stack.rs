use crate::routing::{Layers, microstrip_impedance};
use crate::{Design, Id, Point, Result, Shape};
use std::collections::BTreeMap;

pub const MAX_PLIES: usize = 129;
pub const FR4_PERMITTIVITY: f64 = 4.5;
pub const COPPER: i64 = 35_000;
pub const BOARD: i64 = 1_600_000;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Ply {
    Copper { name: String, thickness: i64 },
    Dielectric {
        kind: String,
        material: String,
        thickness: i64,
        permittivity: f64,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stack {
    plies: Vec<Ply>,
}

impl Stack {
    pub fn new(plies: Vec<Ply>) -> Result<Self> {
        if plies.len() < 3 || plies.len() > MAX_PLIES || plies.len() % 2 == 0 {
            return Err(format!(
                "a stack alternates copper and dielectric from copper to copper; {} plies cannot",
                plies.len()
            ));
        }
        for (k, ply) in plies.iter().enumerate() {
            match (k % 2, ply) {
                (0, Ply::Copper { name, thickness }) => {
                    if *thickness <= 0 {
                        return Err(format!("copper layer {name} has no thickness"));
                    }
                }
                (1, Ply::Dielectric {
                    kind,
                    thickness,
                    permittivity,
                    ..
                }) => {
                    if *thickness <= 0 {
                        return Err(format!("the {kind} after copper layer {} has no thickness", k / 2 + 1));
                    }
                    if !(permittivity.is_finite() && *permittivity >= 1.0) {
                        return Err(format!(
                            "the {kind} after copper layer {} has a relative permittivity of {permittivity}, below 1",
                            k / 2 + 1
                        ));
                    }
                }
                (_, Ply::Dielectric { kind, .. }) => {
                    return Err(format!("ply {} is a {kind} where copper must be", k + 1));
                }
                (_, Ply::Copper { name, .. }) => {
                    return Err(format!("{name} lies against other copper with no dielectric between"));
                }
            }
        }
        let stack = Self { plies };
        Layers::stack(stack.copper().iter().map(|n| (*n).to_owned()).collect())?;
        Ok(stack)
    }

    pub fn standard(copper: &[String]) -> Result<Self> {
        let n = copper.len() as i64;
        if n < 2 {
            return Err("a stack has at least two copper layers".to_owned());
        }
        let dielectric = |kind: &str, thickness: i64| Ply::Dielectric {
            kind: kind.to_owned(),
            material: "FR4".to_owned(),
            thickness,
            permittivity: FR4_PERMITTIVITY,
        };
        let between: Vec<Ply> = if n == 4 {
            vec![
                dielectric("prepreg", 200_000),
                dielectric("core", 1_060_000),
                dielectric("prepreg", 200_000),
            ]
        } else {
            let each = (BOARD - n * COPPER) / (n - 1);
            (0..n - 1).map(|_| dielectric("core", each)).collect()
        };
        let mut plies = Vec::new();
        for (k, name) in copper.iter().enumerate() {
            if k > 0 {
                plies.push(between[k - 1].clone());
            }
            plies.push(Ply::Copper {
                name: name.clone(),
                thickness: COPPER,
            });
        }
        Self::new(plies)
    }

    pub fn plies(&self) -> &[Ply] {
        &self.plies
    }

    pub fn copper(&self) -> Vec<&str> {
        self.plies
            .iter()
            .filter_map(|p| match p {
                Ply::Copper { name, .. } => Some(name.as_str()),
                Ply::Dielectric { .. } => None,
            })
            .collect()
    }

    pub fn layers(&self) -> Result<Layers> {
        Layers::stack(self.copper().iter().map(|n| (*n).to_owned()).collect())
    }

    pub fn thickness(&self) -> i64 {
        self.plies
            .iter()
            .map(|p| match p {
                Ply::Copper { thickness, .. } | Ply::Dielectric { thickness, .. } => *thickness,
            })
            .sum()
    }

    pub fn copper_thickness(&self, index: usize) -> Option<i64> {
        match self.plies.get(index * 2)? {
            Ply::Copper { thickness, .. } => Some(*thickness),
            Ply::Dielectric { .. } => None,
        }
    }

    pub fn between(&self, a: usize, b: usize) -> Option<(i64, f64)> {
        let (low, high) = (a.min(b), a.max(b));
        if low == high || high * 2 >= self.plies.len() {
            return None;
        }
        let mut height = 0;
        let mut dielectric = 0.0;
        let mut weighted = 0.0;
        for ply in &self.plies[low * 2 + 1..high * 2] {
            match ply {
                Ply::Copper { thickness, .. } => height += thickness,
                Ply::Dielectric {
                    thickness,
                    permittivity,
                    ..
                } => {
                    height += thickness;
                    dielectric += *thickness as f64;
                    weighted += *thickness as f64 / permittivity;
                }
            }
        }
        Some((height, dielectric / weighted))
    }

    pub fn text(&self) -> String {
        let mm = crate::kicad::nm_to_mm;
        self.plies
            .iter()
            .map(|p| match p {
                Ply::Copper { name, thickness } => format!("{name} {} mm", mm(*thickness)),
                Ply::Dielectric {
                    kind,
                    material,
                    thickness,
                    permittivity,
                } => format!("{kind} {material} {} mm εr {permittivity}", mm(*thickness)),
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Plane {
    pub layer: String,
    pub net: String,
    pub height: i64,
    pub permittivity: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Reference {
    pub id: Id,
    pub net: String,
    pub layer: String,
    pub width: i64,
    pub above: Option<Plane>,
    pub below: Option<Plane>,
    pub impedance: std::result::Result<f64, String>,
}

const SAMPLE: i64 = 250_000;

fn samples(a: Point, b: Point) -> Vec<Point> {
    let length = ((b[0] - a[0]) as f64).hypot((b[1] - a[1]) as f64);
    let steps = ((length / SAMPLE as f64).ceil() as usize).clamp(1, 4096);
    (0..=steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            [
                a[0] + ((b[0] - a[0]) as f64 * t).round() as i64,
                a[1] + ((b[1] - a[1]) as f64 * t).round() as i64,
            ]
        })
        .collect()
}

fn stripline(width: f64, copper: f64, spacing: f64, er: f64) -> std::result::Result<f64, String> {
    if width / spacing >= 0.35 || copper / spacing >= 0.25 {
        return Err(format!(
            "outside IPC-2141A's stripline fit (w/b = {:.3}, t/b = {:.3}; both below 0.35 and 0.25)",
            width / spacing,
            copper / spacing
        ));
    }
    Ok(60.0 / er.sqrt() * (4.0 * spacing / (0.67 * std::f64::consts::PI * (0.8 * width + copper))).ln())
}

pub fn references(design: &Design, layers: &Layers, stack: &Stack) -> Result<Vec<Reference>> {
    if layers.names.iter().map(String::as_str).ne(stack.copper()) {
        return Err(format!(
            "the stack's copper ({}) is not the board's ({})",
            stack.copper().join(", "),
            layers.names.join(", ")
        ));
    }
    let mut regions: BTreeMap<usize, BTreeMap<Id, Vec<Vec<Point>>>> = BTreeMap::new();
    for (&id, c) in &design.board.copper {
        if let Shape::Region { outline, .. } = &c.shape {
            let ring: Vec<Point> = outline.iter().map(|p| [c.at[0] + p[0], c.at[1] + p[1]]).collect();
            let (low, high) = layers.span_of(id, &c.shape);
            for layer in low..=high {
                regions
                    .entry(layer)
                    .or_default()
                    .entry(c.net)
                    .or_default()
                    .push(ring.clone());
            }
        }
    }
    let name_of = |net: Id| design.nets.get(&net).map_or_else(|| format!("net {net}"), |n| n.name.clone());
    let mut out = Vec::new();
    for (&id, c) in &design.board.copper {
        let Shape::Track { end, width, .. } = &c.shape else {
            continue;
        };
        let (layer, _) = layers.span_of(id, &c.shape);
        let points = samples(c.at, *end);
        let plane_on = |other: usize| -> Option<Plane> {
            let (net, _) = regions.get(&other)?.iter().find(|(net, rings)| {
                **net != c.net
                    && points
                        .iter()
                        .all(|p| rings.iter().any(|r| crate::routing::physical::inside(r, *p)))
            })?;
            let (height, permittivity) = stack.between(layer, other)?;
            Some(Plane {
                layer: layers.names[other].clone(),
                net: name_of(*net),
                height,
                permittivity,
            })
        };
        let above = (0..layer).rev().find_map(&plane_on);
        let below = (layer + 1..layers.names.len()).find_map(&plane_on);
        let copper = stack.copper_thickness(layer).unwrap_or(COPPER) as f64;
        let w = *width as f64;
        let outer = layer == 0 || layer == layers.bottom();
        let impedance = match (&above, &below) {
            (None, None) => Err("no reference plane on either side".to_owned()),
            (Some(p), None) | (None, Some(p)) if outer => {
                microstrip_impedance(w * 1e-9, p.height as f64 * 1e-9, copper * 1e-9, p.permittivity)
                    .ok_or_else(|| {
                        format!(
                            "outside IPC-2141A's microstrip fit (w/h = {:.3}, between 0.1 and 2)",
                            w / p.height as f64
                        )
                    })
            }
            (Some(p), None) | (None, Some(p)) => Err(format!(
                "an inner track with a plane on {} only has no closed form here",
                p.layer
            )),
            (Some(a), Some(b)) => {
                if (a.height - b.height).abs() * 100 > a.height.max(b.height) {
                    Err(format!(
                        "an off-centre stripline ({} mm to {}, {} mm to {}) has no closed form here",
                        crate::kicad::nm_to_mm(a.height),
                        a.layer,
                        crate::kicad::nm_to_mm(b.height),
                        b.layer
                    ))
                } else {
                    let (h1, h2) = (a.height as f64, b.height as f64);
                    let er = (h1 + h2) / (h1 / a.permittivity + h2 / b.permittivity);
                    stripline(w, copper, h1 + h2 + copper, er)
                }
            }
        };
        out.push(Reference {
            id,
            net: name_of(c.net),
            layer: layers.names[layer].clone(),
            width: *width,
            above,
            below,
            impedance,
        });
    }
    Ok(out)
}
