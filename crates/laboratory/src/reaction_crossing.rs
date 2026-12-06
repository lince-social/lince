//! Intersection of equal-curvature diabatic free-energy surfaces along one solvent coordinate.
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct States {
    states: [String; 2],
    lambda_ev: f64,
    delta_g_ev: f64,
    lambda_halfwidth_ev: f64,
    delta_g_halfwidth_ev: f64,
    model: String,
}
crate::study_profile!(
    "diabatic-crossing",
    "Compare a reaction observable",
    "Classical harmonic donor and acceptor states with equal curvature. Normal-region barrier only, eV per electron-transfer event; no rate or mechanism inference.",
    r#"{"states":["donor-localized","acceptor-localized"],"lambda_ev":1.2,"delta_g_ev":-0.2,"lambda_halfwidth_ev":0.06,"delta_g_halfwidth_ev":0.02,"model":"equal-curvature"}"#,
    States,
    study
);
fn crossing(l: f64, g: f64) -> (f64, f64) {
    let (mut low, mut high) = (0., 1.);
    for _ in 0..80 {
        let q = (low + high) / 2.;
        let a = l * q * q;
        let b = l * (1. - q) * (1. - q) + g;
        if a < b { low = q } else { high = q }
    }
    let q = (low + high) / 2.;
    (q, l * q * q)
}
fn study(s: States) -> Result<Value, String> {
    if s.states.iter().any(|n| n.trim().is_empty())
        || s.states[0] == s.states[1]
        || s.model != "equal-curvature"
    {
        return Err("Select two distinct named states and the equal-curvature model".into());
    }
    let l = s.lambda_ev;
    let g = s.delta_g_ev;
    let dl = s.lambda_halfwidth_ev;
    let dg = s.delta_g_halfwidth_ev;
    if !(0.01..=10.).contains(&l)
        || !(0.0..l).contains(&dl)
        || !(0.0..=2.).contains(&dg)
        || g.abs() + dg >= l - dl
    {
        return Err("The full input interval must have positive reorganization energy and stay in the normal region |ΔG| < λ".into());
    }
    let (q, barrier) = crossing(l, g);
    let exact = (l + g).powi(2) / (4. * l);
    // Both partial derivatives of the normal-region barrier are positive.
    let (_, lo) = crossing(l - dl, g - dg);
    let (_, hi) = crossing(l + dl, g + dg);
    let profile: Vec<_> = (0..=32)
        .map(|i| {
            let x = i as f64 / 32.;
            [x, l * x * x, g + l * (1. - x) * (1. - x)]
        })
        .collect();
    Ok(
        json!({"summary":"Located diabatic electron-transfer crossing","states":s.states,"crossingCoordinate":q,"barrierEv":barrier,"boundedInputIntervalEv":[lo,hi],"sampledCoordinateAndStateEnergies":profile,"comparison":{"analyticMarcusBarrierEv":exact,"differenceEv":barrier-exact,"withinNumericalBudget":(barrier-exact).abs()<1e-9,"uncertainty":"Extrema over the declared parameter intervals; structural model bias not quantified."}}),
    )
}
