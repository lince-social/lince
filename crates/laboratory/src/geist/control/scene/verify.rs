//! Recompute engineering quantities from the exact owner candidate. No
//! numbers provided by a policy are accepted as observations or witnesses.
use super::{Scene, doc::relation};
use crate::geist::engineering;
use lince_world::{cad_history::Match, exact_finish};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct Solid {
    pub size_m: [f64; 3],
    pub area_m2: f64,
    pub volume_m3: f64,
    pub centroid_z_m: f64,
    pub anchors: Vec<(String, Vec<u64>)>,
}
#[derive(Debug, Serialize)]
pub struct Part {
    pub selection: usize,
    pub remaining_freedom: Option<usize>,
    pub relation_residual: Option<f64>,
    pub solid: Option<Solid>,
}

/// A selection index addresses an occurrence. A port index addresses one
/// settled scene observation, including observations of read-only targets.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub enum Requirement {
    Reading {
        port: usize,
        unit: String,
        min: f64,
        max: f64,
    },
    Separation {
        first: usize,
        second: usize,
        min_m: f64,
        max_m: f64,
    },
    Reach {
        radius_port: usize,
        payload_kg: f64,
        acceleration_rad_s2: f64,
        limit_nm: f64,
    },
    Beam {
        length_port: usize,
        width_port: usize,
        depth_port: usize,
        grain_rad: f64,
        load_n: f64,
        limit_m: f64,
    },
    Mass {
        selection: usize,
        density_kg_m3: f64,
        limit_kg: f64,
    },
    Residual {
        selection: usize,
        limit: f64,
    },
}

#[derive(Debug, Serialize)]
pub struct Witness {
    pub value: f64,
    pub unit: String,
    pub lower: f64,
    pub upper: f64,
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaded_motion: Option<engineering::Reach>,
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub parts: Vec<Part>,
    pub checks: Vec<Witness>,
}
impl Report {
    pub fn accepted(&self) -> bool {
        self.checks.iter().all(|r| r.accepted)
    }
}

pub(super) fn solid(shape: &super::doc::finish::Shape, unit: f64) -> Result<Solid, String> {
    let evaluated = exact_finish::evaluate(&shape.features).map_err(|e| e.to_string())?;
    let anchors = evaluated
        .anchors(&shape.anchors)
        .into_iter()
        .map(|(name, mapping)| {
            let ids = match mapping {
                Match::Exact(id) => vec![id],
                Match::Split(ids) => ids.into_iter().collect(),
                Match::Removed | Match::Unknown => Vec::new(),
            };
            (name, ids)
        })
        .collect();
    let report = Solid {
        size_m: evaluated.size.map(|x| x * unit),
        area_m2: evaluated.area() * unit.powi(2),
        volume_m3: evaluated.volume() * crate::geist::cube(unit),
        centroid_z_m: evaluated.centroid_height() * unit,
        anchors,
    };
    if !(report.volume_m3 > 0.
        && report.volume_m3.is_finite()
        && report.area_m2.is_finite()
        && report.centroid_z_m.is_finite())
    {
        return Err("Invalid evaluated solid".into());
    }
    Ok(report)
}

impl Scene {
    pub fn verify(&self, requirements: &[Requirement]) -> Result<Report, String> {
        if requirements.len() > 256 {
            return Err("Use at most 256 engineering checks".into());
        }
        let mut parts = Vec::with_capacity(self.targets.len());
        let mut points = Vec::with_capacity(self.targets.len());
        for (selection, t) in self.targets.iter().enumerate() {
            let at = &t.selection.occurrence;
            let pose = self.document.resolve(at).map_err(|e| e.to_string())?.pose;
            points.push(pose.at);
            let p = &self.document.placements[&at.placement];
            let top = at.path.is_empty();
            let solid = if let Some(shape) = p.shape.as_ref().filter(|_| top) {
                Some(solid(shape, p.frame_unit().to_metres() * pose.scale)?)
            } else {
                None
            };
            let constrained = top && !p.relations.is_empty();
            parts.push(Part {
                selection,
                solid,
                remaining_freedom: (top && p.mount.is_none())
                    .then(|| relation::freedom(&self.document, at.placement)),
                relation_residual: constrained
                    .then(|| relation::residual(&self.document, at.placement)),
            });
        }
        let reading = |i: usize, unit: &str| -> Result<f64, String> {
            if self.schema.inputs.get(i).is_none_or(|c| c.unit != unit) {
                return Err(format!("Expected a {unit} channel at {i}"));
            }
            Ok(self.values[i])
        };
        let mut checks = Vec::with_capacity(requirements.len());
        for r in requirements {
            use Requirement::*;
            let mut loaded_motion = None;
            let (value, unit, lower, upper) = match *r {
                Reading {
                    port,
                    ref unit,
                    min,
                    max,
                } => (reading(port, unit)?, unit.as_str(), min, max),
                Separation {
                    first,
                    second,
                    min_m,
                    max_m,
                } => {
                    let a = points.get(first).ok_or("Missing first occurrence")?;
                    let b = points.get(second).ok_or("Missing second occurrence")?;
                    if a.cell
                        .iter()
                        .zip(b.cell)
                        .any(|(&x, y)| x.checked_sub(y).is_none())
                    {
                        return Err("Occurrence separation exceeds the world range".into());
                    }
                    let delta = a.units_from(b.cell);
                    let distance = delta
                        .into_iter()
                        .zip(b.offset)
                        .fold(0_f64, |d, (x, y)| d.hypot(x - y));
                    (distance, "m", min_m, max_m)
                }
                Reach {
                    radius_port,
                    payload_kg,
                    acceleration_rad_s2,
                    limit_nm,
                } => {
                    let load = engineering::reach(
                        reading(radius_port, "m")?,
                        payload_kg,
                        acceleration_rad_s2,
                        limit_nm,
                    )?;
                    loaded_motion = Some(load);
                    (load.required_nm.abs(), "N·m", 0., limit_nm)
                }
                Beam {
                    length_port,
                    width_port,
                    depth_port,
                    grain_rad,
                    load_n,
                    limit_m,
                } => {
                    let sag = engineering::cantilever_deflection(
                        grain_rad,
                        load_n,
                        reading(length_port, "m")?,
                        reading(width_port, "m")?,
                        reading(depth_port, "m")?,
                    )?;
                    (sag.abs(), "m", 0., limit_m)
                }
                Mass {
                    selection,
                    density_kg_m3,
                    limit_kg,
                } => {
                    if density_kg_m3 <= 0. {
                        return Err("Use a positive density".into());
                    }
                    let s = parts
                        .get(selection)
                        .and_then(|r| r.solid.as_ref())
                        .ok_or("Mass needs a selected exact solid")?;
                    (s.volume_m3 * density_kg_m3, "kg", 0., limit_kg)
                }
                Residual { selection, limit } => {
                    let residual = parts
                        .get(selection)
                        .and_then(|r| r.relation_residual)
                        .ok_or("Residual needs a constrained placement")?;
                    (residual, "native", 0., limit)
                }
            };
            if ![value, lower, upper].into_iter().all(f64::is_finite) || lower > upper {
                return Err("Invalid engineering bounds".into());
            }
            checks.push(Witness {
                value,
                unit: unit.into(),
                lower,
                upper,
                accepted: (lower..=upper).contains(&value)
                    && loaded_motion.is_none_or(|r| r.feasible),
                loaded_motion,
            });
        }
        Ok(Report { parts, checks })
    }
}
