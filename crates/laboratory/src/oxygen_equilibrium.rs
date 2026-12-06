//! Ideal gas, fixed T and p, oxygen atoms conserved. NASA7 high-temperature branches.
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Vessel {
    temperature_k: f64,
    pressure_pa: f64,
    initial_o2_mol: f64,
    initial_o_mol: f64,
    species: [String; 2],
}
crate::study_profile!(
    "oxygen-gibbs",
    "Inspect chemical equilibrium",
    "Ideal gas O₂/O, 1000–3500 K, 0.1–10 atm. Fixed T and p. NASA7 coefficients from GRI-Mech 3.0, Cantera 3.0.0.",
    r#"{"temperature_k":3000,"pressure_pa":101325,"initial_o2_mol":1,"initial_o_mol":0,"species":["O2","O"]}"#,
    Vessel,
    equilibrate
);
// GRI-Mech 3.0 O (L1/90) and O2 (TPIS89); reference pressure one atmosphere.
const O: [f64; 7] = [
    2.56942078,
    -8.59741137e-5,
    4.19484589e-8,
    -1.00177799e-11,
    1.22833691e-15,
    2.92175791e4,
    4.78433864,
];
const O2: [f64; 7] = [
    3.28253784,
    1.48308754e-3,
    -7.57966669e-7,
    2.09470555e-10,
    -2.16717794e-14,
    -1088.45772,
    5.45323129,
];
fn g_rt([a, b, c, d, e, f, g]: [f64; 7], t: f64) -> f64 {
    let h = a + t * (b / 2. + t * (c / 3. + t * (d / 4. + t * e / 5.))) + f / t;
    let s = a * t.ln() + t * (b + t * (c / 2. + t * (d / 3. + t * e / 4.))) + g;
    h - s
}
fn equilibrate(s: Vessel) -> Result<Value, String> {
    if s.species != ["O2", "O"]
        || !(1000.0..=3500.).contains(&s.temperature_k)
        || !(10132.5..=1013250.).contains(&s.pressure_pa)
    {
        return Err(
            "Missing NASA7 species coverage or temperature/pressure outside this profile".into(),
        );
    }
    let n = s.initial_o2_mol + s.initial_o_mol / 2.;
    if !(1e-12..=1e9).contains(&n) || s.initial_o2_mol < 0. || s.initial_o_mol < 0. {
        return Err(
            "Initial species amounts must be nonnegative with a positive bounded total".into(),
        );
    }
    let t = s.temperature_k;
    let p = s.pressure_pa / 101325.;
    let o = g_rt(O, t);
    let o2 = g_rt(O2, t);
    let dg = 2. * o - o2;
    let gradient = |a: f64| {
        let ox = 2. * a / (1. + a);
        let mol = (1. - a) / (1. + a);
        dg + 2. * (p * ox).ln() - (p * mol).ln()
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..96 {
        let a = (lo + hi) / 2.;
        if gradient(a) > 0. { hi = a } else { lo = a }
    }
    let a = (lo + hi) / 2.;
    let atoms = 2. * n * a;
    let molecules = n * (1. - a);
    let x_o = atoms / (atoms + molecules);
    let kp = (-dg).exp();
    let exact_a = (kp / (kp + 4. * p)).sqrt();
    let exact_x = 2. * exact_a / (1. + exact_a);
    let residual = atoms + 2. * molecules - 2. * n;
    Ok(
        json!({"summary":"Two-species Gibbs minimum at fixed temperature and pressure","temperatureK":t,"pressurePa":s.pressure_pa,"O_mol":atoms,"O2_mol":molecules,"O_moleFraction":x_o,"reactionExtentMol":s.initial_o2_mol-molecules,"affinityResidualOverRT":gradient(a),"bracketWidthMol":n*(hi-lo),"comparison":{"massActionOxygenAtomFraction":exact_x,"absoluteMoleFractionError":(x_o-exact_x).abs(),"atomBalanceMol":residual,"referenceSpecies":"Cantera GRI-Mech 3.0 O and O2 only","withinBudget":(x_o-exact_x).abs()<1e-7&&residual.abs()<=1e-12*n}}),
    )
}
