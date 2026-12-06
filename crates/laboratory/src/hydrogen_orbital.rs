//! Nonorthogonal two-centre LCAO Hamiltonian, normalized 1s Slater orbitals in atomic units.
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Computed {
    source: String,
    method: String,
    units: String,
    total_energy: f64,
    converged: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    nuclei: [String; 2],
    charge: i32,
    separation_bohr: f64,
    computed: Computed,
}
crate::study_profile!(
    "h2plus-lcao",
    "Inspect electronic structure",
    "Clamped H₂⁺ at R = 2 bohr, one electron, two hydrogen 1s orbitals. Observable is total energy, including nuclear repulsion, in hartree.",
    r#"{"nuclei":["H","H"],"charge":1,"separation_bohr":2.0,"computed":{"source":"J. Chem. Phys. 130, 024102 (2009), clamped nuclei at 2 bohr","method":"published Born–Oppenheimer solution","units":"hartree","total_energy":-0.602634,"converged":true}}"#,
    Reference,
    study
);
fn study(s: Reference) -> Result<Value, String> {
    if s.nuclei.iter().any(|n| n != "H") || s.charge != 1 || (s.separation_bohr - 2.).abs() > 1e-8 {
        return Err(
            "No pinned matrix elements or benchmark for this element, charge or separation".into(),
        );
    }
    let c = s.computed;
    if !c.converged
        || c.units != "hartree"
        || c.source.trim().is_empty()
        || c.method.trim().is_empty()
        || !(-2.0..0.).contains(&c.total_energy)
    {
        return Err("Supply a converged calculation with source, method and negative total energy in hartree".into());
    }
    let r = s.separation_bohr;
    let ov = (-r).exp() * (1. + r + r * r / 3.);
    let coulomb = -1. / r + (1. + 1. / r) * (-2. * r).exp();
    let exchange = -(1. + r) * (-r).exp();
    let diagonal = -0.5 + coulomb;
    let coupling = -0.5 * ov + exchange;
    let even = (diagonal + coupling) / (1. + ov);
    let odd = (diagonal - coupling) / (1. - ov);
    let total = even + 1. / r;
    let norm = (2. * (1. + ov)).sqrt().recip();
    let residual = (diagonal * norm + coupling * norm - even * (1. + ov) * norm).abs();
    let fixed = -0.602634;
    Ok(
        json!({"summary":"Imported reference and two-orbital ground state","source":c.source,"importedMethod":c.method,"importedHartree":c.total_energy,"nuclearRepulsionHartree":1./r,"orbitalEnergiesHartree":[even,odd],"overlap":ov,"groundCoefficients":[norm,norm],"eigenResidualHartree":residual,"comparison":{"publishedTotalHartree":fixed,"modelTotalHartree":total,"importedErrorHartree":c.total_energy-fixed,"basisErrorHartree":total-fixed,"withinBasisBudget":total>=fixed&&total-fixed<=0.06,"referencePrecisionHartree":0.000001}}),
    )
}
