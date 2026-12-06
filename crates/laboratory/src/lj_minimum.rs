//! Isolated argon dimer. Minimize along the line of centres at fixed centre of mass.
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dimer {
    elements: [String; 2],
    positions_sigma: [[f64; 3]; 2],
    force_tolerance: f64,
    iterations: u32,
}
crate::study_profile!(
    "argon-fire",
    "Minimize a molecular specimen",
    "Two argon LJ sites in vacuum, reduced length σ, energy ε, force ε/σ. Centre and axis are preserved.",
    r#"{"elements":["Ar","Ar"],"positions_sigma":[[0,0,0],[1.5,0,0]],"force_tolerance":1e-8,"iterations":4000}"#,
    Dimer,
    minimize
);
fn pair(r: f64) -> (f64, f64) {
    let u = r.powi(-6);
    (4. * u * (u - 1.), 24. * u * (2. * u - 1.) / r)
}
fn minimize(s: Dimer) -> Result<Value, String> {
    if s.elements.iter().any(|x| x != "Ar") {
        return Err("Missing force-field parameters: only Ar–Ar 12-6 is registered".into());
    }
    if !(1e-12..=1e-5).contains(&s.force_tolerance) || !(1..=10000).contains(&s.iterations) {
        return Err("Invalid force tolerance or iteration quota".into());
    }
    let a = s.positions_sigma[0];
    let b = s.positions_sigma[1];
    let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let mut r = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    if !(0.9..=2.5).contains(&r) || !a.iter().chain(&b).all(|x| x.abs() <= 1000.) {
        return Err("Start within 0.9–2.5 sigma and bounded coordinates".into());
    }
    let centre: [f64; 3] = std::array::from_fn(|i| (a[i] + b[i]) / 2.);
    let axis = d.map(|x| x / r);
    let (mut velocity, mut dt, mut alpha, mut positive) = (0.0_f64, 0.006_f64, 0.1, 0);
    let mut n = 0;
    while n < s.iterations {
        let (_, f) = pair(r);
        if f.abs() <= s.force_tolerance {
            break;
        }
        velocity += dt * 2. * f;
        let power = velocity * f;
        if power > 0. {
            velocity = (1. - alpha) * velocity + alpha * velocity.abs() * f.signum();
            positive += 1;
            if positive > 5 {
                dt = (1.1 * dt).min(0.035);
                alpha *= 0.99
            }
        } else {
            positive = 0;
            dt *= 0.5;
            velocity = 0.;
            alpha = 0.1
        }
        r += dt * velocity;
        n += 1;
        if !(0.7..4.).contains(&r) {
            return Err("FIRE trial left the parameterized basin".into());
        }
    }
    let (energy, force) = pair(r);
    let exact = 2_f64.powf(1. / 6.);
    let pos = |sign: f64| std::array::from_fn::<_, 3, _>(|i| centre[i] + sign * r * axis[i] / 2.);
    Ok(
        json!({"summary":if force.abs()<=s.force_tolerance{"Converged argon dimer"}else{"Iteration cap reached; minimum unverified"},"coordinatesSigma":[pos(-1.),pos(1.)],"energyEpsilon":energy,"forceEpsilonPerSigma":force,"iterations":n,"comparison":{"reference":"stationary point of the unshifted 12-6 potential","separationSigma":r,"referenceSeparationSigma":exact,"separationErrorSigma":(r-exact).abs(),"energyErrorEpsilon":(energy+1.).abs(),"withinBudget":force.abs()<=s.force_tolerance&&(r-exact).abs()<1e-5&&(energy+1.).abs()<1e-8}}),
    )
}
