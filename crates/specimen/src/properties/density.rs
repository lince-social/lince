//! Theoretical density of a fully specified periodic unit cell. The output
//! assumes the declared phase, fixed site multiplicities and site occupancies.
use super::Evidence;
use crate::{
    Result,
    crystal::{Crystal, Number},
};
use std::collections::BTreeMap;

/// Independent CIF parameters unless a caller supplies correlated one-sigma modes.
#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq)]
pub enum Parameter {
    /// a,b,c in Å, α,β,γ in degrees, in that order.
    Cell(usize),
    Occupancy(String),
    /// One shared molar mass (g/mol) per species.
    MolarMass(u8),
}

#[derive(Clone, Debug)]
pub struct Density {
    pub evidence: Evidence,
    pub kg_m3: f64,
    pub cell_volume_angstrom3: f64,
    pub cell_molar_mass_g_mol: f64,
    pub atoms_per_cell: BTreeMap<u8, f64>,
    /// First-order partials in kg/m³ per parameter unit.
    pub gradient: BTreeMap<Parameter, f64>,
    /// Absent when any influential independent input lacks a standard uncertainty.
    pub independent_std_kg_m3: Option<f64>,
}

impl Density {
    /// Propagate an explicitly supplied factorization of the input covariance.
    /// Each map is one independent one-sigma direction; parameters omitted
    /// from all modes are declared exact in this uncertainty model.
    pub fn correlated_std_kg_m3(&self, modes: &[BTreeMap<Parameter, f64>]) -> Result<f64> {
        let mut total = 0.0_f64;
        for mode in modes {
            let mut delta = 0.;
            for (parameter, coefficient) in mode {
                delta += self
                    .gradient
                    .get(parameter)
                    .ok_or("unknown density parameter")?
                    * coefficient;
            }
            total = total.hypot(delta);
        }
        total
            .is_finite()
            .then_some(total)
            .ok_or_else(|| "non-finite density uncertainty".into())
    }
}

/// Derive the ideal density in kg/m³ from SI's exact Avogadro constant and
/// mass per mole of unit cells. A missing standard uncertainty stays unknown.
/// Input coordinates determine the crystallographic orbit. Linear propagation
/// is conditional on this discrete assignment and the stated thermodynamic state.
pub fn derive(
    crystal: &Crystal<'_>,
    evidence: Evidence,
    molar_masses: &BTreeMap<u8, Number>,
) -> Result<Density> {
    evidence.validate()?;
    let (counts, multiplicities) = crystal.cell_population()?;
    let volume = crystal.volume_angstrom3();
    let factor = 1000. / (0.602214076 * volume);
    let mut total = 0.;
    for (&z, &count) in &counts {
        let mass = molar_masses.get(&z).ok_or("missing molar mass")?.value;
        if !mass.is_finite() || mass <= 0. {
            return Err("molar mass must be positive and finite (g/mol)".into());
        }
        total += count * mass;
    }
    let rho = factor * total;
    if !rho.is_finite() || !volume.is_finite() || volume <= 0. {
        return Err("density or cell volume outside numerical range".into());
    }
    let mut gradient = BTreeMap::new();
    let mut independent = Some(0.0_f64);
    let mut add = |parameter, slope: f64, std: Option<f64>| -> Result<()> {
        if !slope.is_finite() || std.is_some_and(|s| !s.is_finite() || s < 0.) {
            return Err("invalid density sensitivity or standard uncertainty".into());
        }
        if slope != 0. {
            independent = independent.zip(std).map(|(s, u)| s.hypot(slope * u));
        }
        gradient.insert(parameter, slope);
        Ok(())
    };
    let cell = crystal.cell();
    let angles = [cell[3], cell[4], cell[5]].map(|n| n.value.to_radians());
    let [a, b, c] = angles.map(f64::cos);
    let determinant = 1. + 2. * a * b * c - a * a - b * b - c * c;
    let cross = [b * c - a, a * c - b, a * b - c];
    for i in 0..3 {
        add(
            Parameter::Cell(i),
            -rho / cell[i].value,
            cell[i].uncertainty,
        )?;
        let angle_slope =
            rho * angles[i].sin() * cross[i] * std::f64::consts::PI / (180. * determinant);
        add(Parameter::Cell(3 + i), angle_slope, cell[3 + i].uncertainty)?;
    }
    for (site, mult) in crystal.sites().iter().zip(multiplicities) {
        add(
            Parameter::Occupancy(site.label.clone()),
            factor * mult as f64 * molar_masses[&site.species].value,
            site.occupancy.uncertainty,
        )?;
    }
    for (&z, &n) in &counts {
        add(
            Parameter::MolarMass(z),
            factor * n,
            molar_masses[&z].uncertainty,
        )?;
    }
    if independent.is_some_and(|s| !s.is_finite()) {
        return Err("standard density uncertainty exceeds numerical range".into());
    }
    Ok(Density {
        evidence,
        kg_m3: rho,
        cell_volume_angstrom3: volume,
        cell_molar_mass_g_mol: total,
        atoms_per_cell: counts,
        gradient,
        independent_std_kg_m3: independent,
    })
}

impl std::fmt::Display for Density {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ideal crystal density {:.6}", self.kg_m3)?;
        if let Some(std) = self.independent_std_kg_m3 {
            write!(f, " ± {std:.6}")?;
        }
        writeln!(
            f,
            " kg/m³ · {} · {} · {}",
            self.evidence.specimen_revision, self.evidence.data_source, self.evidence.conditions
        )?;
        writeln!(
            f,
            "Unit cell {:.6} Å³, {:.6} g/mol of cells; fixed symmetry orbit and refined occupancies, fully dense phase.",
            self.cell_volume_angstrom3, self.cell_molar_mass_g_mol
        )?;
        if self.independent_std_kg_m3.is_none() {
            writeln!(f, "Standard uncertainty unavailable for one or more inputs")?;
        }
        Ok(())
    }
}
