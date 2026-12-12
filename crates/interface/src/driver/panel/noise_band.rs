use super::instrument::{Instrument, Task};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const PANEL: Instrument = Instrument {
    title: TITLE,
    caption: CAPTION,
    initial: INITIAL,
    actions: &ACTIONS,
    done: DONE,
    task: Task::Calculate(run),
};

const TITLE: &str = "Thermal noise";
const CAPTION: &str = "R Ω, C F (zero for flat), T K, low Hz, high Hz, bins";
const INITIAL: &str = "1000 0 300 0 1000 4";
const ACTIONS: [&str; 2] = ["Integrate band", "Double bandwidth"];
const DONE: &str = "Noise integral complete";
fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use lince_network_solver::{Element, Model, groups, noise};
    let mut fields = input.split_whitespace();
    let mut number = || {
        fields
            .next()
            .ok_or("Missing condition")?
            .parse::<f64>()
            .map_err(|_| "Invalid condition")
    };
    let (r, c, t, lo, mut hi) = (number()?, number()?, number()?, number()?, number()?);
    let bins: usize = fields
        .next()
        .ok_or("Missing bin count")?
        .parse()
        .map_err(|_| "Invalid bin count")?;
    if fields.next().is_some() || !(1..=512).contains(&bins) {
        return Err("Admit 1–512 bins".into());
    }
    if c < 0. || !c.is_finite() {
        return Err("Capacitance must be finite and nonnegative".into());
    }
    let original_high = hi;
    if action == "Double bandwidth" {
        hi = lo + 2. * (hi - lo)
    }
    let mut elements = vec![Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Resistor { ohms: r },
    }];
    if c > 0. {
        elements.push(Element {
            id: 2,
            a: 1,
            b: 0,
            model: Model::Capacitor {
                farads: c,
                initial_volts: 0.,
            },
        })
    }
    let groups = groups(184, 1, &elements, &[0]).map_err(|e| format!("Invalid network: {e:?}"))?;
    let source = groups[0]
        .thermal_noise(1, 0, t)
        .map_err(|e| format!("Unsupported model or temperature: {e:?}"))?;
    let variance = source
        .variance(lo, hi)
        .map_err(|e| format!("Invalid measurement band: {e:?}"))?;
    let mut rows = vec![
        format!(
            "{} · terminals 1–0 · {r} Ω, {c} F at {t} K · one-sided power density",
            noise::METHOD
        ),
        format!(
            "{lo}–{hi} Hz · variance {variance:.9e} V² · RMS {:.9e} V",
            variance.sqrt()
        ),
    ];
    // Integrate 4 k T R / (1 + (2πRCf)²) independently of the solver's
    // arctangent. With u=x/(1+x), x=2πRCf, the integrand stays smooth even
    // for a wide band. Compute the span without subtracting close endpoints.
    let flat = 4. * 1.380649e-23 * t * r;
    let tau = std::f64::consts::TAU * r * c;
    let width = (hi - lo) / (1. + tau * lo) / (1. + tau * hi);
    let start = tau * lo / (1. + tau * lo);
    let mut sum = 0.;
    const PANELS: usize = 4096;
    for j in 0..PANELS {
        if j % 128 == 0 && cancel.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        let u = start + tau * width * (j as f64 + 0.5) / PANELS as f64;
        sum += 1. / (u * u + (1. - u).powi(2));
    }
    let reference = (flat * width * (sum / PANELS as f64)).sqrt();
    if !reference.is_finite() || reference <= 0. || !variance.sqrt().is_finite() {
        return Err("Noise integral outside the reference range".into());
    }
    let rms_error = (variance.sqrt() / reference - 1.).abs();
    if action == "Double bandwidth" {
        let base = source
            .variance(lo, original_high)
            .map_err(|e| format!("{e:?}"))?;
        if base > 0. {
            rows.push(format!(
                "RMS ratio to original band {:.9}",
                (variance / base).sqrt()
            ));
        }
    }
    let mut density_error = 0f64;
    for i in 0..=bins {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let f = if i == bins {
            hi
        } else {
            lo + (hi - lo) * i as f64 / bins as f64
        };
        let psd = source.density(f).map_err(|e| format!("{e:?}"))?;
        let analytic = flat / (1. + (tau * f).powi(2));
        if !analytic.is_finite() || analytic <= 0. || !psd.is_finite() {
            return Err(format!("Density outside the reference range at {f} Hz"));
        }
        density_error = density_error.max((psd / analytic - 1.).abs());
        if bins <= 12 || i == 0 || i == bins || i % (bins / 10) == 0 {
            rows.push(format!("{f:.4} Hz · {psd:.9e} V²/Hz"))
        }
    }
    let verdict = if rms_error.max(density_error) <= 1e-5 {
        "pass"
    } else {
        "fail"
    };
    rows.push(format!(
        "Reference · 4kTR {flat:.9e} V²/Hz · integrated RMS {reference:.9e} V"
    ));
    rows.push(format!(
        "Relative error · RMS {rms_error:.3e} · maximum density {density_error:.3e} · tolerance 1e-5 · {verdict}"
    ));
    Ok(rows)
}
