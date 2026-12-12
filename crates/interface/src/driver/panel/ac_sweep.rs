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

const TITLE: &str = "AC response";
const CAPTION: &str = "R Ω, C F, first Hz, last Hz, points";
const INITIAL: &str = "1000 0.000001 15.91549430919 1591.549430919 3";
const ACTIONS: [&str; 2] = ["Run sweep", "Check diode refusal"];
const DONE: &str = "AC sweep complete";
fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use lince_network_solver::{Element, Model, ac, groups};
    let mut fields = input.split_whitespace();
    let mut value = || {
        fields
            .next()
            .ok_or("Missing parameter")?
            .parse::<f64>()
            .map_err(|_| "Invalid number")
    };
    let (r, c, first, last) = (value()?, value()?, value()?, value()?);
    let n = fields
        .next()
        .ok_or("Missing point count")?
        .parse()
        .map_err(|_| "Invalid point count")?;
    if fields.next().is_some() {
        return Err("Unexpected parameter".into());
    }
    let freqs = ac::frequencies(first, last, n).map_err(|e| format!("Sweep refused: {e:?}"))?;
    let mut parts = vec![
        Element {
            id: 1,
            a: 1,
            b: 0,
            model: Model::Voltage { volts: 0. },
        },
        Element {
            id: 2,
            a: 1,
            b: 2,
            model: Model::Resistor { ohms: r },
        },
        Element {
            id: 3,
            a: 2,
            b: 0,
            model: Model::Capacitor {
                farads: c,
                initial_volts: 0.,
            },
        },
    ];
    if action == "Check diode refusal" {
        parts.push(Element {
            id: 4,
            a: 2,
            b: 0,
            model: Model::Diode {
                saturation_amps: 1e-12,
                thermal_volts: 0.026,
            },
        })
    }
    let mut gs =
        groups(183, 1, &parts, &[0]).map_err(|e| format!("Operating point refused: {e:?}"))?;
    let group = gs.pop().ok_or("No connected group")?;
    let mut rows = vec![format!(
        "{} · drive V1 1 V peak · output 2 relative to 0 · revision {} · bias {:.6} V at {} ns",
        ac::METHOD,
        group.revision(),
        group.volts(2).map_err(|e| format!("{e:?}"))?,
        group.time_ns()
    )];
    let mut max_gain: f64 = 0.;
    let mut max_phase: f64 = 0.;
    for (i, f) in freqs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let v = group
            .ac(*f, 1, &[2])
            .map_err(|e| format!("AC linearization refused: {e:?}"))?[0];
        let mag = v.real.hypot(v.imag);
        let angle = v.imag.atan2(v.real).to_degrees();
        let x = std::f64::consts::TAU * f * r * c;
        if !mag.is_finite() || !angle.is_finite() || !x.is_finite() {
            return Err(format!("Nonfinite AC response at {f} Hz"));
        }
        max_gain = max_gain.max((mag - 1. / 1f64.hypot(x)).abs());
        max_phase = max_phase.max((angle + x.atan().to_degrees()).abs());
        if n <= 16 || i == 0 || i + 1 == n || i % (n / 12) == 0 {
            rows.push(format!("{f:.6} Hz · {mag:.9} V/V · {angle:.6}°"));
        }
    }
    rows.push(format!(
        "{n} frequencies · maximum gain error {max_gain:.2e}, phase error {max_phase:.2e}°"
    ));
    const GAIN: f64 = 1e-7;
    const PHASE: f64 = 1e-5;
    for (name, error, limit, unit) in [
        ("Gain", max_gain, GAIN, "V/V"),
        ("Phase", max_phase, PHASE, "°"),
    ] {
        let verdict = if error <= limit { "pass" } else { "fail" };
        rows.push(format!("{name} · {verdict} · tolerance {limit:e} {unit}"));
    }
    Ok(rows)
}
