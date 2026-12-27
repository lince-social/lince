use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::cad::history::{Built, Reference};
use lince_specimen::properties::material::{Answer, MaterialRevision, query};

pub const SCHEMA: &str = "lince.structural-study/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u32);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "entity {}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entity {
    pub id: EntityId,
    pub centre_mm: [f64; 3],
    pub measure_mm3: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub entities: Vec<Entity>,
    pub faces: BTreeMap<Reference, BTreeSet<EntityId>>,
    pub grid: [usize; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub name: String,
    pub reference: Reference,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    UnresolvedReference { region: String, reference: Reference },
    UnsupportedBoundary { region: String, name: String },
    FreeMotion { reason: String },
    Material { property: String, reason: String },
    Budget { what: String, limit: String },
    Geometry { condition: String },
    Decode { reason: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnresolvedReference { region, reference } => write!(
                f,
                "region {region} refers to {reference}, which the geometry no longer publishes"
            ),
            Self::UnsupportedBoundary { region, name } => {
                write!(f, "region {region} asks for the unsupported condition {name}")
            }
            Self::FreeMotion { reason } => write!(f, "free motion: {reason}"),
            Self::Material { property, reason } => {
                write!(f, "material property {property} unavailable: {reason}")
            }
            Self::Budget { what, limit } => write!(f, "{what} exceeds the budget of {limit}"),
            Self::Geometry { condition } => write!(f, "geometry outside validity: {condition}"),
            Self::Decode { reason } => write!(f, "unreadable study settings: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

pub fn entities(mesh: &Mesh, region: &Region) -> Result<Vec<EntityId>, Error> {
    match mesh.faces.get(&region.reference) {
        Some(found) if !found.is_empty() => Ok(found.iter().copied().collect()),
        _ => Err(Error::UnresolvedReference {
            region: region.name.clone(),
            reference: region.reference.clone(),
        }),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Boundary {
    Fixed,
    Load { n: [f64; 3] },
    Pressure { pa: f64 },
    Heat { w: f64 },
    Convection { w_per_m2k: f64, ambient_k: f64 },
    Unsupported(String),
}

impl Boundary {
    pub fn word(&self) -> &str {
        match self {
            Self::Fixed => "fixed",
            Self::Load { .. } => "load",
            Self::Pressure { .. } => "pressure",
            Self::Heat { .. } => "heat",
            Self::Convection { .. } => "convection",
            Self::Unsupported(name) => name,
        }
    }
}

pub fn validate(boundaries: &BTreeMap<String, Boundary>) -> Result<(), Error> {
    for (region, boundary) in boundaries {
        if let Boundary::Unsupported(name) = boundary {
            return Err(Error::UnsupportedBoundary {
                region: region.clone(),
                name: name.clone(),
            });
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldResult {
    pub by_entity: BTreeMap<EntityId, f64>,
    pub by_region: BTreeMap<String, Summary>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub unit: String,
}

impl FieldResult {
    pub fn summarise(&mut self, mesh: &Mesh, regions: &[Region], unit: &str) -> Result<(), Error> {
        for region in regions {
            let ids = entities(mesh, region)?;
            let values: Vec<f64> = ids
                .iter()
                .filter_map(|id| self.by_entity.get(id).copied())
                .collect();
            if values.is_empty() {
                return Err(Error::UnresolvedReference {
                    region: region.name.clone(),
                    reference: region.reference.clone(),
                });
            }
            let min = values.iter().copied().fold(f64::INFINITY, f64::min);
            let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            self.by_region.insert(
                region.name.clone(),
                Summary {
                    min,
                    max,
                    mean,
                    unit: unit.to_owned(),
                },
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StudySettings {
    pub refinement: u8,
    pub tolerance: f64,
    pub max_elements: usize,
    pub max_wall_ms: u64,
}

impl Default for StudySettings {
    fn default() -> Self {
        Self {
            refinement: 0,
            tolerance: 1e-3,
            max_elements: 4096,
            max_wall_ms: 2_000,
        }
    }
}

impl StudySettings {
    pub fn grid(&self) -> [usize; 3] {
        let step = 1usize << self.refinement.min(8);
        [4 * step, step, step]
    }

    pub fn elements(&self) -> usize {
        let [x, y, z] = self.grid();
        x.saturating_mul(y).saturating_mul(z)
    }

    pub fn admits(&self) -> Result<(), Error> {
        if !self.tolerance.is_finite() || self.tolerance <= 0. {
            return Err(Error::Budget {
                what: "the convergence tolerance".into(),
                limit: "a positive, finite value".into(),
            });
        }
        if self.max_wall_ms == 0 || self.max_wall_ms > 600_000 {
            return Err(Error::Budget { what: "the study wall time".into(), limit: "1 to 600000 ms".into() });
        }
        if self.refinement > 8 || self.elements() > self.max_elements.min(1_048_576) {
            return Err(Error::Budget {
                what: format!("a mesh of {} elements", self.elements()),
                limit: format!("{} elements", self.max_elements.min(1_048_576)),
            });
        }
        Ok(())
    }

    pub fn binds_to(&self, geometry_hash: &str, material_hash: &str) -> Binding {
        let mut h = blake3::Hasher::new_derive_key("lince structural study settings v1");
        h.update(SCHEMA.as_bytes());
        h.update(&[self.refinement]);
        h.update(&self.tolerance.to_le_bytes());
        h.update(&(self.max_elements as u64).to_le_bytes());
        h.update(&self.max_wall_ms.to_le_bytes());
        Binding {
            geometry_hash: geometry_hash.to_owned(),
            material_hash: material_hash.to_owned(),
            settings_hash: h.finalize().to_hex().to_string(),
        }
    }

    pub fn to_json(&self) -> Vec<u8> {
        let wire = WireSettings {
            schema: SCHEMA.to_owned(),
            refinement: self.refinement,
            tolerance: self.tolerance,
            max_elements: self.max_elements,
            max_wall_ms: self.max_wall_ms,
        };
        serde_json::to_vec(&wire).unwrap_or_default()
    }
}

pub fn from_json(bytes: &[u8]) -> Result<StudySettings, Error> {
    let wire: WireSettings = serde_json::from_slice(bytes).map_err(|e| Error::Decode {
        reason: e.to_string(),
    })?;
    if wire.schema != SCHEMA {
        return Err(Error::Decode {
            reason: format!("expected schema {SCHEMA}, found {}", wire.schema),
        });
    }
    Ok(StudySettings {
        refinement: wire.refinement,
        tolerance: wire.tolerance,
        max_elements: wire.max_elements,
        max_wall_ms: wire.max_wall_ms,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSettings {
    schema: String,
    refinement: u8,
    tolerance: f64,
    max_elements: usize,
    max_wall_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub geometry_hash: String,
    pub material_hash: String,
    pub settings_hash: String,
}

impl Binding {
    pub fn fresh_for(&self, geometry_hash: &str, material_hash: &str) -> bool {
        self.geometry_hash == geometry_hash && self.material_hash == material_hash
    }
}

pub fn geometry_hash(built: &Built) -> String {
    let mut h = blake3::Hasher::new_derive_key("lince study geometry v1");
    for axis in built.solid.extent_mm {
        for v in axis {
            h.update(&v.to_le_bytes());
        }
    }
    h.update(&built.solid.volume_mm3.to_le_bytes());
    for hole in &built.solid.holes {
        h.update(hole.reference.to_string().as_bytes());
        h.update(&hole.centre_mm[0].to_le_bytes());
        h.update(&hole.centre_mm[1].to_le_bytes());
        h.update(&hole.diameter_mm.to_le_bytes());
        h.update(&hole.depth_mm.to_le_bytes());
        for z in hole.span_mm {
            h.update(&z.to_le_bytes());
        }
    }
    for reference in &built.references {
        h.update(reference.to_string().as_bytes());
    }
    h.finalize().to_hex().to_string()
}

pub fn material_hash(material: &MaterialRevision) -> String {
    let mut h = blake3::Hasher::new_derive_key("lince study material v1");
    h.update(&material.to_json());
    h.finalize().to_hex().to_string()
}

pub fn property(
    material: &MaterialRevision,
    name: &str,
    direction: Option<[f64; 3]>,
    at_k: f64,
) -> Result<f64, Error> {
    match query(material, name, direction, at_k) {
        Answer::Value { value, unit, .. } => {
            let error = |reason| Error::Material { property: name.into(), reason };
            let (si, dimension) = lince_specimen::properties::material::to_si(value, &unit)
                .map_err(error)?;
            let expected = match name {
                "youngs_modulus" | "yield_strength" | "tensile_strength" => "Pa",
                "poisson_ratio" => "1",
                "thermal_expansion" | "thermal_expansion_coefficient" => "1/K",
                "thermal_conductivity" => "W/(m K)",
                "density" => "kg/m3",
                "specific_heat" | "specific_heat_capacity" => "J/(kg K)",
                "heat_capacity" => "J/K",
                _ => dimension,
            };
            if dimension != expected {
                return Err(error(format!("expected {expected}, found {unit}")));
            }
            Ok(si)
        }
        Answer::Unavailable { property, reason } => Err(Error::Material { property, reason }),
    }
}

pub const HEAT_INPUTS: [&str; 1] = ["thermal_conductivity"];

pub fn inputs(
    material: &MaterialRevision,
    names: &[&str],
    at_k: f64,
) -> Result<Vec<(String, f64)>, Error> {
    names
        .iter()
        .map(|name| property(material, name, None, at_k).map(|v| ((*name).to_owned(), v)))
        .collect()
}

pub fn mesh(built: &Built, settings: &StudySettings) -> Result<Mesh, Error> {
    settings.admits()?;
    let grid = settings.grid();
    if let Some(taper) = built.solid.taper {
        return Err(Error::Geometry {
            condition: format!(
                "the body is tapered (top_scale {taper}): the study mesh is a prism's grid"
            ),
        });
    }
    let extent = built.solid.extent_mm;
    let size: [f64; 3] = std::array::from_fn(|i| extent[i][1] - extent[i][0]);
    if size.iter().any(|s| !s.is_finite() || *s <= 0.) {
        return Err(Error::Geometry {
            condition: "every extent of the body must be positive".into(),
        });
    }
    let step: [f64; 3] = std::array::from_fn(|i| size[i] / grid[i] as f64);
    let mut mesh = Mesh {
        entities: Vec::with_capacity(settings.elements()),
        faces: BTreeMap::new(),
        grid,
    };
    let measure = step[0] * step[1] * step[2];
    for k in 0..grid[2] {
        for j in 0..grid[1] {
            for i in 0..grid[0] {
                let id = EntityId(mesh.entities.len() as u32);
                let centre = [
                    extent[0][0] + (i as f64 + 0.5) * step[0],
                    extent[1][0] + (j as f64 + 0.5) * step[1],
                    extent[2][0] + (k as f64 + 0.5) * step[2],
                ];
                mesh.entities.push(Entity {
                    id,
                    centre_mm: centre,
                    measure_mm3: measure,
                });
                let on = [
                    (i == 0, "left"),
                    (i + 1 == grid[0], "right"),
                    (j == 0, "front"),
                    (j + 1 == grid[1], "back"),
                    (k == 0, "bottom"),
                    (k + 1 == grid[2], "top"),
                ];
                for (touching, tag) in on {
                    if !touching {
                        continue;
                    }
                    if let Some(reference) = built
                        .references
                        .iter()
                        .find(|r| r.role == "face" && r.tag == tag)
                    {
                        mesh.faces.entry(reference.clone()).or_default().insert(id);
                    }
                }
                for hole in &built.solid.holes {
                    if centre[2] + step[2] / 2. <= hole.span_mm[0]
                        || centre[2] - step[2] / 2. >= hole.span_mm[1]
                    {
                        continue;
                    }
                    let radial = (centre[0] - hole.centre_mm[0]).hypot(centre[1] - hole.centre_mm[1]);
                    let ring = step[0].hypot(step[1]);
                    if radial <= hole.diameter_mm / 2. + ring {
                        mesh.faces
                            .entry(hole.reference.clone())
                            .or_default()
                            .insert(id);
                    }
                }
            }
        }
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::history::{plate, rebuild};

    #[test]
    fn a_region_resolves_through_its_reference_and_settings_round_trip() {
        let history = plate(80., 40., 8., 10.).expect("a plate");
        let built = rebuild(&history).expect("a rebuilt plate");
        let settings = StudySettings::default();
        let mesh = mesh(&built, &settings).expect("a study mesh");
        assert_eq!(mesh.entities.len(), settings.elements());
        let left = built
            .references
            .iter()
            .find(|r| r.role == "face" && r.tag == "left")
            .expect("the left face")
            .clone();
        let region = Region {
            name: "support".into(),
            reference: left,
        };
        assert!(!entities(&mesh, &region).expect("the supported entities").is_empty());
        let absent = Region {
            name: "support".into(),
            reference: crate::cad::history::Reference::new(
                crate::cad::history::FeatureId(99),
                "face",
                "left",
            ),
        };
        assert!(matches!(
            entities(&mesh, &absent),
            Err(Error::UnresolvedReference { .. })
        ));
        let bytes = settings.to_json();
        assert_eq!(from_json(&bytes).expect("settings"), settings);
        assert_eq!(from_json(&bytes).expect("settings").to_json(), bytes);
    }

    #[test]
    fn an_unsupported_boundary_is_refused_by_name() {
        let boundaries = BTreeMap::from([
            ("support".to_owned(), Boundary::Fixed),
            (
                "vent".to_owned(),
                Boundary::Unsupported("radiating enclosure".into()),
            ),
        ]);
        assert_eq!(
            validate(&boundaries),
            Err(Error::UnsupportedBoundary {
                region: "vent".into(),
                name: "radiating enclosure".into()
            })
        );
    }

    #[test]
    fn a_heat_study_reads_its_conductivity_or_names_it_missing() {
        use lince_specimen::properties::material::{Property, Source};
        let mut m = MaterialRevision::new("fixture-alloy", "1").expect("a material");
        m.accept(
            Property::new(
                "thermal_conductivity",
                "W/(m K)",
                150.,
                5.,
                (273.15, 373.15),
                Source::Supplier {
                    reference: "sheet".into(),
                },
                "1",
            )
            .expect("a conductivity"),
        )
        .expect("accepted");
        assert_eq!(
            inputs(&m, &HEAT_INPUTS, 293.15),
            Ok(vec![("thermal_conductivity".to_owned(), 150.)])
        );
        m.remove("thermal_conductivity");
        match inputs(&m, &HEAT_INPUTS, 293.15) {
            Err(Error::Material { property, .. }) => assert_eq!(property, "thermal_conductivity"),
            other => panic!("the missing input is named: {other:?}"),
        }
    }
}
