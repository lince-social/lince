use std::collections::BTreeMap;
use std::time::Instant;

use lince_specimen::properties::material::MaterialRevision;

use crate::cad::history::Built;
use crate::study::{
    Binding, Boundary, Error, FieldResult, Mesh, Region, StudySettings, entities, geometry_hash,
    material_hash, property, validate,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub support: Region,
    pub loaded: Region,
    pub boundaries: BTreeMap<String, Boundary>,
    pub orientation: BTreeMap<String, [f64; 3]>,
    pub settings: StudySettings,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MountResult {
    pub extension_mm: f64,
    pub reaction_n: f64,
    pub elements: usize,
    pub displacement: FieldResult,
    pub binding: Binding,
}

pub fn axial(
    mesh: &Mesh,
    built: &Built,
    mount: &Mount,
    material: &MaterialRevision,
    at_k: f64,
) -> Result<MountResult, Error> {
    let clock = Instant::now();
    mount.settings.admits()?;
    validate(&mount.boundaries)?;
    if !mount
        .boundaries
        .values()
        .any(|b| matches!(b, Boundary::Fixed))
    {
        return Err(Error::FreeMotion {
            reason: "no region is held: remove one support and the part moves freely".into(),
        });
    }
    if !matches!(
        mount.boundaries.get(&mount.support.name),
        Some(Boundary::Fixed)
    ) {
        return Err(Error::FreeMotion {
            reason: format!("the region {} is not held", mount.support.name),
        });
    }
    let load = match mount.boundaries.get(&mount.loaded.name) {
        Some(Boundary::Load { n }) if n[0].is_finite() && n[1] == 0. && n[2] == 0. => n[0],
        Some(other) => {
            return Err(Error::UnsupportedBoundary {
                region: mount.loaded.name.clone(),
                name: format!("{} on a loaded face of an axial study", other.word()),
            });
        }
        None => {
            return Err(Error::UnsupportedBoundary {
                region: mount.loaded.name.clone(),
                name: "no condition at all".into(),
            });
        }
    };
    let supported = entities(mesh, &mount.support)?;
    let pulled = entities(mesh, &mount.loaded)?;
    if supported.is_empty() || pulled.is_empty() {
        return Err(Error::FreeMotion {
            reason: "the support or the loaded face has no entities".into(),
        });
    }
    if mount.support.reference.tag != "left" || mount.loaded.reference.tag != "right"
        || mount.boundaries.len() != 2
    {
        return Err(Error::UnsupportedBoundary {
            region: mount.loaded.name.clone(),
            name: "the axial model holds only the left face and loads the right face along x".into(),
        });
    }
    if let Some(taper) = built.solid.taper {
        return Err(Error::Geometry {
            condition: format!(
                "the body is tapered (top_scale {taper}): an axial study needs a constant section"
            ),
        });
    }
    let extent = built.solid.extent_mm;
    let length_mm = extent[0][1] - extent[0][0];
    let area_mm2 = (extent[1][1] - extent[1][0]) * (extent[2][1] - extent[2][0]);
    if !length_mm.is_finite() || length_mm <= 0. || !area_mm2.is_finite() || area_mm2 <= 0. {
        return Err(Error::Geometry {
            condition: "an axial study needs a positive length and section".into(),
        });
    }
    let full_mm3 = length_mm * area_mm2;
    if !built.solid.volume_mm3.is_finite() || !built.solid.holes.is_empty()
        || (built.solid.volume_mm3 - full_mm3).abs() > 1e-9 * full_mm3
    {
        return Err(Error::Geometry {
            condition: "the axial model requires one uncut rectangular prism".into(),
        });
    }
    let axis = mount
        .orientation
        .get(&mount.loaded.name)
        .or_else(|| mount.orientation.get(&mount.support.name))
        .copied();
    let young_pa = property(material, "youngs_modulus", axis, at_k)?;
    if !young_pa.is_finite() || young_pa <= 0. {
        return Err(Error::Material {
            property: "youngs_modulus".into(),
            reason: format!("{young_pa} Pa is not a modulus"),
        });
    }
    let n = mesh.grid[0].max(1);
    if n + 1 > mount.settings.max_elements {
        return Err(Error::Budget {
            what: format!("{} nodes along the load axis", n + 1),
            limit: format!("{} elements", mount.settings.max_elements),
        });
    }
    let element_m = length_mm * 1e-3 / n as f64;
    let stiffness = young_pa * area_mm2 * 1e-6 / element_m;
    let mut diagonal = vec![0.0_f64; n + 1];
    let mut rhs = vec![0.0_f64; n + 1];
    for (i, (d, r)) in diagonal.iter_mut().zip(rhs.iter_mut()).enumerate().skip(1) {
        *d = if i == n { stiffness } else { 2. * stiffness };
        *r = if i == n { load } else { 0. };
    }
    for i in 2..=n {
        if diagonal[i - 1] == 0. {
            return Err(Error::Geometry {
                condition: "the assembled bar is singular".into(),
            });
        }
        let factor = stiffness / diagonal[i - 1];
        diagonal[i] -= stiffness * factor;
        rhs[i] += factor * rhs[i - 1];
    }
    let mut displacement_m = vec![0.0_f64; n + 1];
    displacement_m[n] = rhs[n] / diagonal[n];
    for i in (1..n).rev() {
        displacement_m[i] = (rhs[i] + stiffness * displacement_m[i + 1]) / diagonal[i];
    }
    if displacement_m.iter().any(|u| !u.is_finite()) {
        return Err(Error::Geometry {
            condition: "the axial solution is not finite".into(),
        });
    }
    let reaction_n = -stiffness * displacement_m[1];
    let extension_mm = displacement_m[n] * 1e3;
    if clock.elapsed().as_millis() > u128::from(mount.settings.max_wall_ms) {
        return Err(Error::Budget {
            what: "the axial solve".into(),
            limit: format!("{} ms of wall clock", mount.settings.max_wall_ms),
        });
    }
    let mut field = FieldResult::default();
    for entity in &mesh.entities {
        let along = ((entity.centre_mm[0] - extent[0][0]) / length_mm).clamp(0., 1.) * n as f64;
        let low = (along.floor() as usize).min(n);
        let high = (low + 1).min(n);
        let f = along - low as f64;
        let value = displacement_m[low] + (displacement_m[high] - displacement_m[low]) * f;
        field.by_entity.insert(entity.id, value * 1e3);
    }
    field.summarise(mesh, &[mount.support.clone(), mount.loaded.clone()], "mm")?;
    Ok(MountResult {
        extension_mm,
        reaction_n,
        elements: n,
        displacement: field,
        binding: mount
            .settings
            .binds_to(&geometry_hash(built), &material_hash(material)),
    })
}
