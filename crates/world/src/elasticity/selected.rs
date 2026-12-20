//! An accepted rectangular solid and named faces, using the same Hex8 element
//! as Laboratory. All integrations use SI. The CAD origin and datum stay in mm.
mod fixture;
use super::grid::Grid;
use crate::{
    cad::history::Built,
    study::{self, Region, StudySettings},
};
pub use fixture::{Fixture, Mode};
use lince_specimen::properties::material::MaterialRevision;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Instant};

pub const SOLVER: &str = "Ailuros selected hex8-incompatible-9/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub reference: String,
    pub normal: [f64; 3],
    pub area_mm2: f64,
    pub cells: Vec<u32>,
    /// Normalised integrals of the nodal shape functions on the selected face.
    pub weights: BTreeMap<usize, f64>,
}

impl Surface {
    fn new(
        mesh: &study::Mesh,
        grid: &Grid,
        region: &Region,
        size: [f64; 3],
    ) -> Result<Self, String> {
        let cells =
            study::entities(mesh, region).map_err(|e| format!("Review {} · {e}", region.name))?;
        let (axis, side) = match region.reference.tag.as_str() {
            "left" => (0, 0),
            "right" => (0, 1),
            "front" => (1, 0),
            "back" => (1, 1),
            "bottom" => (2, 0),
            "top" => (2, 1),
            _ => return Err(format!("{} has no rectangular face", region.reference)),
        };
        if region.reference.role != "face"
            || cells.is_empty()
            || cells.len() != grid.cells.len() / grid.n[axis]
        {
            return Err(format!(
                "{} does not cover the complete selected face",
                region.reference
            ));
        }
        let mut weights = BTreeMap::new();
        let mut normal = [0.; 3];
        normal[axis] = if side == 1 { 1. } else { -1. };
        for cell in &cells {
            for (corner, &node) in grid.cells[cell.0 as usize].iter().enumerate() {
                if ((corner >> axis) & 1) == side {
                    *weights.entry(node).or_insert(0.) += 0.25 / cells.len() as f64;
                }
            }
        }
        Ok(Self {
            reference: region.reference.to_string(),
            normal,
            area_mm2: size[(axis + 1) % 3] * size[(axis + 2) % 3] * 1e6,
            cells: cells.into_iter().map(|i| i.0).collect(),
            weights,
        })
    }
    fn mean(&self, values: &[f64]) -> [f64; 3] {
        std::array::from_fn(|d| {
            self.weights
                .iter()
                .map(|(&i, w)| values[i * 3 + d] * w)
                .sum()
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quality {
    pub grid: [usize; 3],
    pub origin_mm: [f64; 3],
    pub pitch_mm: [f64; 3],
    pub aspect: f64,
    pub jacobian_mm3: f64,
    pub volume_mm3: f64,
    pub support: Surface,
    pub loaded: Surface,
    pub geometry_hash: String,
    pub material_hash: String,
    pub settings_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub mesh: Quality,
    pub displacement_mm: Vec<[f64; 3]>,
    pub cell_stress_pa: Vec<[f64; 6]>,
    pub mean_loaded_mm: [f64; 3],
    pub reaction_n: [f64; 3],
    pub residual: f64,
    pub energy_j: f64,
    pub cell_strain: Vec<[f64; 6]>,
    pub support_n: BTreeMap<usize, [f64; 3]>,
    pub rigid_mm: [f64; 3],
    pub modes: Vec<Mode>,
    pub mass_kg: f64,
}

pub struct Problem {
    pub support: Region,
    pub loaded: Region,
    pub force_n: [f64; 3],
    pub fixture: Fixture,
    pub at_k: f64,
    pub settings: StudySettings,
}

struct Solid {
    grid: Grid,
    quality: Quality,
    young: f64,
    poisson: f64,
}
impl Solid {
    fn build(b: &Built, m: &MaterialRevision, p: &Problem) -> Result<Self, String> {
        p.fixture.check()?;
        p.settings.admits().map_err(|e| e.to_string())?;
        let ext = b.solid.extent_mm;
        let size = ext.map(|[lo, hi]| (hi - lo) * 1e-3);
        let volume = size.iter().product::<f64>() * 1e9;
        if b.bodies.len() != 1
            || !b.solid.holes.is_empty()
            || !volume.is_finite()
            || volume <= 0.
            || !b.solid.volume_mm3.is_finite()
            || (volume - b.solid.volume_mm3).abs() > 1e-9 * volume
        {
            return Err(
                "Select one solid rectangular extrusion without bores, pockets or bevels".into(),
            );
        }
        if p.settings.elements() > 256 {
            return Err(
                "Choose refinement 0, 1 or 2 for the supported direct solve (256 cells)".into(),
            );
        }
        if m.directions.contains_key("youngs_modulus") || m.directions.contains_key("poisson_ratio")
        {
            return Err("The spatial element requires isotropic elasticity. Use the axial model for a directional measurement".into());
        }
        let prop = |name| study::property(m, name, None, p.at_k).map_err(|e| e.to_string());
        let young = prop("youngs_modulus")?;
        let poisson = prop("poisson_ratio")?;
        if !(1e3..=1e13).contains(&young) || !(-0.95..=0.45).contains(&poisson) {
            return Err(
                "Elastic modulus or Poisson ratio outside the small-strain element range".into(),
            );
        }
        let mesh = study::mesh(b, &p.settings).map_err(|e| e.to_string())?;
        let grid = Grid::with_size(mesh.grid, size, young, poisson, false)?;
        let pitch_mm = grid.h.map(|h| 1000. * h);
        let aspect = pitch_mm.into_iter().fold(0., f64::max)
            / pitch_mm.into_iter().fold(f64::INFINITY, f64::min);
        if !aspect.is_finite() || aspect > 100. {
            return Err(format!("Element aspect {aspect:.2} exceeds 100"));
        }
        let jacobian_mm3 = pitch_mm.iter().product::<f64>() / 8.;
        let support = Surface::new(&mesh, &grid, &p.support, size)?;
        let loaded = Surface::new(&mesh, &grid, &p.loaded, size)?;
        if loaded.reference == support.reference {
            return Err("Load and support must use different faces".into());
        }
        let binding = p
            .settings
            .binds_to(&study::geometry_hash(b), &study::material_hash(m));
        Ok(Self {
            quality: Quality {
                grid: mesh.grid,
                origin_mm: b.assembly_mm(ext.map(|v| v[0])),
                pitch_mm,
                aspect,
                jacobian_mm3,
                volume_mm3: volume,
                support,
                loaded,
                geometry_hash: binding.geometry_hash,
                material_hash: binding.material_hash,
                settings_hash: binding.settings_hash,
            },
            grid,
            young,
            poisson,
        })
    }
}

/// The inspectable mesh is available even before running a solve.
pub fn inspect(b: &Built, m: &MaterialRevision, p: &Problem) -> Result<Quality, String> {
    Ok(Solid::build(b, m, p)?.quality)
}

pub fn solve(b: &Built, m: &MaterialRevision, p: &Problem) -> Result<Field, String> {
    let started = Instant::now();
    let Solid {
        mut grid,
        quality,
        young,
        poisson,
    } = Solid::build(b, m, p)?;
    if p.force_n.iter().any(|f| !f.is_finite()) {
        return Err("Every component of the force must be finite".into());
    }
    let rho = study::property(m, "density", None, p.at_k).map_err(|e| e.to_string())?;
    let mass_kg = rho * quality.volume_mm3 * 1e-9;
    let loads = p
        .fixture
        .assemble(&mut grid, &quality, mass_kg, p.force_n)?;
    let f = &loads.force;
    let u = grid.factor_with(&loads.springs)?.solve(f);
    let modes = fixture::modes(&grid, &loads, p.fixture.modes)?;
    let internal = grid.apply(&u);
    let mut residual = 0.;
    let mut reaction_n = [0.; 3];
    let scale = f.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    for i in 0..u.len() {
        let r = internal[i] - f[i];
        if grid.free[i] {
            let support = -loads.springs[i] * u[i];
            reaction_n[i % 3] += support;
            residual += (r - support).powi(2)
        } else {
            reaction_n[i % 3] += r
        }
    }
    let residual = residual.sqrt() / scale;
    if !residual.is_finite() || residual > p.settings.tolerance {
        return Err(format!(
            "Review support or material. Relative residual {residual:.3e}"
        ));
    }
    let mean_loaded_mm = quality.loaded.mean(&u).map(|x| x * 1000.);
    let support_n = quality
        .support
        .weights
        .keys()
        .map(|&i| {
            (
                i,
                [0, 1, 2].map(|d| {
                    let j = 3 * i + d;
                    if grid.free[j] {
                        -loads.springs[j] * u[j]
                    } else {
                        internal[j] - f[j]
                    }
                }),
            )
        })
        .collect();
    p.fixture.contact(&quality.support, &support_n)?;
    let rigid_mm = if p.fixture.stiffness_n_mm.is_some() {
        for &j in quality.support.weights.keys() {
            grid.free[3 * j..3 * j + 3].fill(false)
        }
        quality
            .loaded
            .mean(&grid.factor()?.solve(f))
            .map(|x| x * 1e3)
    } else {
        mean_loaded_mm
    };
    let energy_j = 0.5 * f.iter().zip(&u).map(|(f, x)| f * x).sum::<f64>();
    let longest = (0..3)
        .map(|d| quality.pitch_mm[d] * quality.grid[d] as f64)
        .fold(0., f64::max);
    let displacement_mm = u
        .chunks_exact(3)
        .map(|v| [v[0] * 1e3, v[1] * 1e3, v[2] * 1e3])
        .collect::<Vec<_>>();
    if displacement_mm
        .iter()
        .flatten()
        .any(|x| !x.is_finite() || x.abs() > longest * 0.01)
    {
        return Err(
            "Displacement exceeds the linear model limit of 1% of the longest dimension".into(),
        );
    }
    let cell_stress_pa = grid
        .cells
        .iter()
        .map(|nodes| {
            grid.element
                .stress(&std::array::from_fn(|i| u[3 * nodes[i / 3] + i % 3]))
        })
        .collect::<Vec<_>>();
    if !energy_j.is_finite() || cell_stress_pa.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Nonfinite energy or stress".into());
    }
    // Invert the isotropic constitutive law at the same integration point
    // as the stress. The last three components are engineering shear strain.
    let cell_strain = cell_stress_pa
        .iter()
        .map(|stress| {
            let trace = stress[0] + stress[1] + stress[2];
            [0, 1, 2, 3, 4, 5].map(|d| {
                if d < 3 {
                    ((1. + poisson) * stress[d] - poisson * trace) / young
                } else {
                    2. * (1. + poisson) * stress[d] / young
                }
            })
        })
        .collect::<Vec<_>>();
    if cell_strain
        .iter()
        .flatten()
        .any(|e| !e.is_finite() || e.abs() > 0.01)
    {
        return Err("Strain exceeds the one percent small-strain limit".into());
    }
    if started.elapsed().as_millis() > p.settings.max_wall_ms as u128 {
        return Err("Spatial solve exceeded its time budget".into());
    }
    Ok(Field {
        mesh: quality,
        mass_kg,
        support_n,
        rigid_mm,
        modes,
        cell_strain,
        displacement_mm,
        cell_stress_pa,
        mean_loaded_mm,
        reaction_n,
        residual,
        energy_j,
    })
}
