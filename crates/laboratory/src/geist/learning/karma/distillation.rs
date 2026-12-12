//! A numerical wind teacher is independent of the discrete swing classifier.
//! Its fixed tanh features and trained linear heads exist only in the study.
//! Fit a compact rule to its own rollout, then compare the frozen policies.
use super::{Example, Report, Rule, assess, distill};
use crate::geist::learning::predict::Readout;
use crate::geist::wind::{Design, Gust, simulate};

const TOLERANCE_NM: f64 = 0.005;
const TRIAL: u64 = 15_000;

fn hidden(theta: f64, omega: f64) -> [f32; 8] {
    [
        theta,
        omega,
        4.0 * theta,
        4.0 * omega,
        8.0 * theta,
        8.0 * omega,
        4.0 * theta + omega,
        4.0 * theta - omega,
    ]
    .map(|x| x.tanh() as f32)
}

/// The sole teacher input is one recorded reference trial. A saturated
/// command is censored, so exclude it when fitting the unsaturated residual.
/// Retain all commands for judging the subsequent compact approximation.
fn fit(rows: &[Example]) -> Result<Readout, String> {
    let samples = rows.iter().filter_map(|e| {
        let action = e.teacher_nm?;
        if action.abs() >= 0.5 {
            return None;
        }
        let residual = (action + e.wind_nm.unwrap_or_default()) as f32;
        Some((
            hidden(e.theta, e.omega),
            [residual.max(0.0), (-residual).max(0.0)],
        ))
    });
    Readout::fit(samples)
}

fn sense(design: Design, enabled: bool, q: f64, speed: f64) -> Option<f64> {
    enabled.then(|| design.force(speed) * design.model.length_m * q.cos())
}

/// Return an independently deployable Karma package, or explicit evidence
/// when the gain grammar cannot match a teacher within 5 mN·m. The numeric
/// teacher never sees a reversed or shifted gust before the rule is frozen.
pub fn distill_trained(source: &Rule, stop: &impl Fn() -> bool) -> Result<Report, String> {
    if stop() {
        return Err("distillation cancelled".into());
    }
    let controller = source.prepare()?;
    let design = Design::default();
    let mut demo = Vec::with_capacity(500);
    let baseline = simulate(design, Gust::Reference, |theta, omega, speed| {
        let wind_nm = sense(design, source.reads_wind_nm, theta, speed);
        let teacher_nm = controller.torque(theta, omega, wind_nm);
        demo.push(Example {
            theta,
            omega,
            wind_nm,
            teacher_nm,
        });
        teacher_nm.unwrap_or(f64::NAN)
    })?;
    let model = fit(&demo)?;
    let mut teacher = Vec::with_capacity(3);
    let mut responses = Vec::with_capacity(demo.len());
    let mut frozen = None;
    for gust in [Gust::Reference, Gust::Reversed, Gust::Shifted] {
        if stop() {
            return Err("distillation cancelled".into());
        }
        teacher.push(simulate(design, gust, |theta, omega, speed| {
            let wind_nm = sense(design, source.reads_wind_nm, theta, speed);
            let [positive, negative] = model.state(hidden(theta, omega));
            let u = (f64::from(positive - negative) - wind_nm.unwrap_or_default()).clamp(-0.5, 0.5);
            if gust == Gust::Reference {
                responses.push(Example {
                    theta,
                    omega,
                    wind_nm,
                    teacher_nm: Some(u),
                });
            }
            u
        })?);
        if gust == Gust::Reference {
            frozen = distill(&responses, source.reads_wind_nm, TOLERANCE_NM)?;
        }
    }
    let mut result = if let Some((candidate, worst)) = frozen {
        let mut result = assess(&candidate, stop)?;
        result.evidence["max_training_error_nm"] = worst.into();
        result
    } else {
        Report {
            summary: "No two-gain rule matched the numerical teacher within 5 mN·m.".into(),
            feasible: false,
            simulated_steps: 0,
            artifact: None,
            checkpoint: None,
            evidence: serde_json::json!({}),
        }
    };
    result.simulated_steps += 4 * TRIAL;
    result.evidence["source_reference"] =
        serde_json::to_value(baseline).map_err(|e| e.to_string())?;
    result.evidence["teacher"] = serde_json::json!({
        "architecture":"tanh-wind-8/ridge-2/v1",
        "readout": model, "sensor": source.reads_wind_nm,
        "fit_gust":Gust::Reference, "fit_samples":demo.iter()
            .filter(|r|r.teacher_nm.is_some_and(|u|u.abs()<0.5)).count(),
        "distillation_samples":responses.len(), "tolerance_nm":TOLERANCE_NM,
        "reference_reversed_shifted":teacher,
    });
    Ok(result)
}
