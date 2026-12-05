//! Independent comparisons of the expanded asymmetric unit to the source file's
//! formula sum, formula units Z and reference density. Missing reference fields
//! produce absent results. Bounds and observations use the same physical units.
use super::Crystal;
use crate::{Result, element};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub expanded: f64,
    pub stated: f64,
    pub absolute_tolerance: f64,
}

impl Comparison {
    pub fn within_tolerance(&self) -> bool {
        (self.expanded - self.stated).abs() <= self.absolute_tolerance
    }
}

#[derive(Debug, Clone)]
pub struct References {
    /// Occupancy-weighted atoms per conventional unit cell, by atomic number.
    pub formula: Option<BTreeMap<u8, Comparison>>,
    /// Mass per volume in g/cm³.
    pub density: Option<Comparison>,
}

// _chemical_formula_sum uses element/count pairs (e.g. "Ca C O3").
// Fractional occupancies are allowed. Reject structural formulas and charge
// suffixes here: interpreting them as element counts changes the reference.
fn unit_content(formula: &str, z: f64) -> Result<BTreeMap<u8, f64>> {
    if !z.is_finite() || z <= 0.0 {
        return Err("positive formula units Z required".into());
    }
    let mut counts = BTreeMap::<u8, f64>::new();
    let mut rest = formula.trim();
    while !rest.is_empty() {
        if !rest.as_bytes()[0].is_ascii_uppercase() {
            return Err("unsupported CIF formula sum".into());
        }
        let len = 1 + usize::from(rest.as_bytes().get(1).is_some_and(u8::is_ascii_lowercase));
        let species = element(&rest[..len])?;
        rest = rest[len..].trim_start();
        let end = rest
            .bytes()
            .take_while(|c| c.is_ascii_digit() || *c == b'.')
            .count();
        let count = if end == 0 {
            1.
        } else {
            rest[..end]
                .parse::<f64>()
                .map_err(|_| "invalid formula coefficient")?
        };
        let sum = counts.entry(species).or_default();
        *sum += count * z;
        if count <= 0. || !sum.is_finite() {
            return Err("invalid formula count".into());
        }
        rest = rest[end..].trim_start();
    }
    if counts.is_empty() {
        return Err("empty chemical formula".into());
    }
    Ok(counts)
}

/// Check the flat element/count formula subset and reported density against
/// independently expanded sites. The caller supplies isotope-appropriate molar
/// masses in g/mol and absolute tolerances in atoms per cell and g/cm³.
pub fn compare(
    crystal: &Crystal<'_>,
    mass: impl Fn(u8) -> Option<f64>,
    atom_tolerance: f64,
    density_tolerance: f64,
) -> Result<References> {
    if [atom_tolerance, density_tolerance]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.)
    {
        return Err("expected nonnegative finite reference tolerances".into());
    }
    let formula = match (crystal.formula, crystal.formula_units) {
        (Some(text), Some(z)) if text != "." && text != "?" => {
            let expected = unit_content(text, z)?;
            let actual = crystal.cell_content()?;
            let species: BTreeSet<_> = expected.keys().chain(actual.keys()).copied().collect();
            Some(
                species
                    .into_iter()
                    .map(|s| {
                        (
                            s,
                            Comparison {
                                expanded: actual.get(&s).copied().unwrap_or(0.),
                                stated: expected.get(&s).copied().unwrap_or(0.),
                                absolute_tolerance: atom_tolerance,
                            },
                        )
                    })
                    .collect(),
            )
        }
        _ => None,
    };
    let density = if let Some(reference) = crystal.reported_density {
        Some(Comparison {
            expanded: crystal.density_g_cm3(mass)?,
            stated: reference.value,
            absolute_tolerance: density_tolerance,
        })
    } else {
        None
    };
    Ok(References { formula, density })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crystal::read_cif;

    const CELL: &str = "data_salt\n_cell_length_a 5\n_cell_length_b 5\n_cell_length_c 5\n_cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 90\n_chemical_formula_sum 'Na Cl'\n_cell_formula_units_Z 2\n_exptl_crystal_density_diffrn 1.553\nloop_\n_space_group_symop_operation_xyz\nx,y,z\n-x,-y,-z\nloop_\n_atom_site_label\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nNa1 Na .125 .125 .125\nCl1 Cl .375 .375 .375\n";

    #[test]
    fn compare_full_orbit_to_declared_cell() {
        let crystal = read_cif(CELL).unwrap();
        let mass = |z| match z {
            11 => Some(22.99),
            17 => Some(35.45),
            _ => None,
        };
        let reference = compare(&crystal, mass, 0., 0.001).unwrap();
        let counts = reference.formula.unwrap();
        assert_eq!(counts.len(), 2);
        assert!(counts.values().all(Comparison::within_tolerance));
        assert!(reference.density.unwrap().within_tolerance());

        let incorrect = CELL.replace("'Na Cl'", "'Na2 Cl'");
        let crystal = read_cif(&incorrect).unwrap();
        assert!(
            !compare(&crystal, mass, 0., 0.001).unwrap().formula.unwrap()[&11].within_tolerance()
        );
        assert!(unit_content("Ca(OH)2", 1.).is_err());
    }
}
