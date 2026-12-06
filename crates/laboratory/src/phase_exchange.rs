//! Closed two-compartment, film-limited partition with a finite capacity in each liquid phase.
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Phase {
    label: String,
    volume_m3: f64,
    initial_moles: f64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Experiment {
    phases: [Phase; 2],
    area_m2: f64,
    coefficient_m_per_s: f64,
    partition_b_over_a: f64,
    duration_seconds: f64,
    steps: usize,
}
crate::study_profile!(
    "two-phase-film",
    "Compare multiphase transport",
    "Closed, well-mixed phases at fixed volumes. One stationary interface with linear tracer partition; mol, m³, m², m/s and seconds.",
    r#"{"phases":[{"label":"aqueous","volume_m3":0.001,"initial_moles":0.002},{"label":"immiscible","volume_m3":0.002,"initial_moles":0}],"area_m2":0.01,"coefficient_m_per_s":0.0001,"partition_b_over_a":2,"duration_seconds":600,"steps":64}"#,
    Experiment,
    study
);
fn integrate(s: &Experiment, n: usize) -> (Vec<[f64; 3]>, f64, f64) {
    let [a, b] = &s.phases;
    let h = s.duration_seconds / n as f64;
    let transfer = s.coefficient_m_per_s * s.area_m2 * h;
    let mut left = a.initial_moles;
    let mut right = b.initial_moles;
    let total = left + right;
    let mut worst = 0_f64;
    let mut history = vec![[0., left, right]];
    let denom = 1. + transfer * (1. / a.volume_m3 + 1. / (s.partition_b_over_a * b.volume_m3));
    for i in 1..=n {
        let moved =
            transfer * (left / a.volume_m3 - right / (s.partition_b_over_a * b.volume_m3)) / denom;
        left -= moved;
        right += moved;
        worst = worst.max((left + right - total).abs());
        if i % n.div_ceil(48) == 0 || i == n {
            history.push([i as f64 * h, left, right])
        }
    }
    (history, right - b.initial_moles, worst)
}
fn study(s: Experiment) -> Result<Value, String> {
    let [a, b] = &s.phases;
    if a.label.trim().is_empty() || b.label.trim().is_empty() || a.label == b.label {
        return Err("Two distinct named phases are required".into());
    }
    for p in &s.phases {
        if !(1e-8..=1e3).contains(&p.volume_m3) || !(0.0..=1e5).contains(&p.initial_moles) {
            return Err(format!("Invalid volume or tracer amount for {}", p.label));
        }
    }
    if !(1e-8..=1e3).contains(&s.area_m2)
        || !(1e-10..=1.).contains(&s.coefficient_m_per_s)
        || !(1e-4..=1e4).contains(&s.partition_b_over_a)
        || !(1e-6..=1e6).contains(&s.duration_seconds)
        || !(2..=4096).contains(&s.steps)
    {
        return Err(
            "Missing or unsupported partition, interface coefficient, duration or refinement"
                .into(),
        );
    }
    let sum = a.initial_moles + b.initial_moles;
    if sum <= 0. {
        return Err("At least one phase must contain tracer".into());
    }
    let rate = s.area_m2
        * s.coefficient_m_per_s
        * (1. / a.volume_m3 + 1. / (s.partition_b_over_a * b.volume_m3));
    let final_b = sum * s.partition_b_over_a * b.volume_m3
        / (a.volume_m3 + s.partition_b_over_a * b.volume_m3);
    let exact = (final_b - b.initial_moles) * (-(-rate * s.duration_seconds).exp_m1());
    let (_, coarse, cb) = integrate(&s, s.steps);
    let (history, fine, fb) = integrate(&s, s.steps * 2);
    Ok(
        json!({"summary":"Conservative tracer exchange across one interface","phaseNames":[a.label,b.label],"boundary":"no external flux","timeAndPhaseMoles":history,"positiveTransfer":"A to B","comparison":{"independentExponentialTransferMol":exact,"coarseTransferMol":coarse,"fineTransferMol":fine,"fineErrorMol":(fine-exact).abs(),"stepDifferenceMol":(fine-coarse).abs(),"maxRelativeBalanceResidual":cb.max(fb)/sum,"balanceWithinBudget":cb.max(fb)<=1e-12*sum,"converges":(fine-exact).abs()<=(coarse-exact).abs()+1e-13*sum}}),
    )
}
