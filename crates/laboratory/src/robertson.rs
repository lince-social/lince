use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Conditions {
    problem: String,
    initial_fractions: [f64; 3],
    initial_step_seconds: f64,
    max_step_seconds: f64,
    relative_tolerance: f64,
}
crate::study_profile!(
    "robertson-sdirk2",
    "Inspect a chemical time course",
    "Zero-dimensional Robertson benchmark with fixed rate constants, closed material balance, dimensionless fractions, seconds. Reference times 0.4, 4 and 40 s.",
    r#"{"problem":"Robertson","initial_fractions":[1,0,0],"initial_step_seconds":0.0001,"max_step_seconds":0.5,"relative_tolerance":0.00001}"#,
    Conditions,
    study
);
fn study(s: Conditions) -> Result<Value, String> {
    if s.problem != "Robertson"
        || s.initial_fractions != [1., 0., 0.]
        || !(2e-9..=1e-3).contains(&s.relative_tolerance)
        || !(0.002..=10.).contains(&s.max_step_seconds)
    {
        return Err("Only the canonical initialized Robertson benchmark and bounded refinements are supported".into());
    }
    let times = [0.4, 4., 40.];
    let solve = |cap, tol| {
        lince_network_solver::kinetics::robertson(&times, s.initial_step_seconds, cap, tol)
            .map_err(|e| format!("M6 kinetic integration: {e:?}"))
    };
    let low = solve(s.max_step_seconds, s.relative_tolerance)?;
    let high = solve(s.max_step_seconds / 2., s.relative_tolerance / 2.)?;
    let benchmark = [
        [0.9851641, 3.386242e-5, 0.01480205],
        [0.9055097, 2.240338e-5, 0.09446793],
        [0.7158017, 9.185037e-6, 0.2841892],
    ];
    let mut difference = 0_f64;
    let mut external = 0_f64;
    let mut balance = 0_f64;
    for i in 0..3 {
        for k in 0..3 {
            difference = difference.max((low.fractions[i][k] - high.fractions[i][k]).abs());
            external = external.max((high.fractions[i][k] - benchmark[i][k]).abs())
        }
        balance = balance.max((high.fractions[i].iter().sum::<f64>() - 1.).abs())
    }
    Ok(
        json!({"summary":"Adaptive implicit Robertson trajectory","timesSeconds":times,"fineFractions":high.fractions,"coarseFractions":low.fractions,"coarseAcceptedRejected":[low.accepted,low.rejected],"fineAcceptedRejected":[high.accepted,high.rejected],"comparison":{"source":"SUNDIALS cvRoberts_dns.out, printed serial CVODE reference","referenceFractions":benchmark,"maxReferenceDifference":external,"maxRefinementDifference":difference,"maxMassResidual":balance,"withinBudget":external<1e-4&&balance<1e-9,"uncertainty":"Observed refinement difference and independent rounded benchmark error."}}),
    )
}
