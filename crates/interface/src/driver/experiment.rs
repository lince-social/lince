//! The Laboratory's circuit experiment (Workspace stage 119): a repeatable experiment on the
//! native network solver (`lince-network-instruments::experiment`), its candidates advanced by
//! the event kernel's one master.
//!
//! Revision 1 of an RC low-pass (5 V supply, 2.2 kΩ, 1 µF) carries an experiment: the supply is
//! held at 0 V (an override), stepped to 5 V at 0.1 ms (the input timeline), and the capacitor
//! is recorded every 10 µs of simulated time to 4.1 ms while the resistor is swept over 470 Ω,
//! 1 kΩ, 2.2 kΩ and 4.7 kΩ. Three assertions from the design's specification decide each run:
//! half the step 0.693 ms after it (± 20 µs), 3.161 V 1 ms after it (± 5 mV), and 4.7 V to 5 V
//! from 3 ms after it. Every sample is compared with the analytic 5 V (1 − exp(−t/RC)). The
//! passing value is adopted as revision 2; adopting a failing one is refused; the experiment is
//! saved, reopened and run again to the same samples and verdicts; a step limit stops the runs
//! early and says what it left unchecked.

use lince_network_instruments::Probe;
use lince_network_instruments::experiment::{
    Assertion, Change, Experiment, Override, Parameter, Results, Revision, Sweep, Tolerances,
    Verdict,
};
use lince_network_instruments::solver::{Element, Model};
use lince_network_instruments::{Edge, Sample};

/// The panel's button that runs the experiment.
pub const BENCH: &str = "Circuit experiment";

const FARADS: f64 = 1e-6;
const SUPPLY: f64 = 5.;
const BASE_OHMS: f64 = 2200.;
const STEP_NS: u64 = 100_000;
const PERIOD: u64 = 10_000;
const STOP: u64 = 4_100_000;
const SWEEP: [f64; 4] = [470., 1000., 2200., 4700.];
/// The step limit of the run that is stopped early.
const SHORT_STEPS: u64 = 50;
/// How far a sample may be from the analytic response.
const ANALYTIC_VOLTS: f64 = 1e-3;

fn rc(ohms: f64) -> Revision {
    let element = |id: u64, a: u64, b: u64, model: Model| Element { id, a, b, model };
    Revision {
        name: "RC low-pass".to_string(),
        revision: 1,
        reference: 0,
        elements: vec![
            element(0, 1, 0, Model::Voltage { volts: SUPPLY }),
            element(1, 1, 2, Model::Resistor { ohms }),
            element(
                2,
                2,
                0,
                Model::Capacitor {
                    farads: FARADS,
                    initial_volts: 0.,
                },
            ),
        ],
    }
}

fn experiment(circuit: &Revision) -> Experiment {
    let mut e = Experiment::new("Pick the RC's resistor", circuit, PERIOD, STOP);
    e.probes.push(Probe::ideal("Output", 2, 0));
    e.overrides.push(Override {
        element: 0,
        parameter: Parameter::Volts,
        value: 0.,
    });
    e.timeline.push(Change {
        time_ns: STEP_NS,
        element: 0,
        parameter: Parameter::Volts,
        value: SUPPLY,
    });
    e.sweep = Some(Sweep {
        element: 1,
        parameter: Parameter::Ohms,
        values: SWEEP.to_vec(),
    });
    e.assertions = vec![
        Assertion::Crosses {
            probe: 0,
            edge: Edge::Rising,
            level: 2.5,
            expected_ns: STEP_NS + 693_147,
        },
        Assertion::At {
            probe: 0,
            time_ns: STEP_NS + 1_000_000,
            expected: 3.1606,
        },
        Assertion::Within {
            probe: 0,
            from_ns: STEP_NS + 3_000_000,
            to_ns: STOP,
            min: 4.7,
            max: 5.0,
        },
    ];
    e.tolerances = Tolerances {
        absolute: 0.005,
        relative: 0.,
        time_ns: 20_000,
    };
    e
}

/// The analytic step response at `t_ns`.
fn analytic(ohms: f64, t_ns: u64) -> f64 {
    if t_ns <= STEP_NS {
        return 0.;
    }
    let t = (t_ns - STEP_NS) as f64 * 1e-9;
    SUPPLY * (1. - (-t / (ohms * FARADS)).exp())
}

fn ohms_text(ohms: f64) -> String {
    if ohms >= 1000. {
        format!("{} kΩ", ohms / 1000.)
    } else {
        format!("{ohms} Ω")
    }
}

fn ms(ns: u64) -> String {
    format!("{:.3} ms", ns as f64 / 1e6)
}

fn verdict_text(a: &Assertion, v: Verdict) -> String {
    let observed = match v {
        Verdict::Pass(x) | Verdict::Fail(x) => x,
        Verdict::Missing => return "no crossing".to_string(),
        Verdict::Incomplete => return "not reached".to_string(),
        Verdict::Unsupported => return "no such observation".to_string(),
    };
    match *a {
        Assertion::Crosses { .. } => format!("crossed at {}", ms(observed as u64)),
        Assertion::At { time_ns, .. } => format!("{observed:.3} V at {}", ms(time_ns)),
        Assertion::Within { .. } => format!("{observed:.3} V nearest the band's edge"),
    }
}

/// The largest difference of any sample from the analytic response, and how many are off by
/// more than [`ANALYTIC_VOLTS`].
fn analytic_error(results: &Results) -> (f64, usize) {
    let mut largest = 0f64;
    let mut off = 0;
    for run in &results.runs {
        let ohms = run.candidate.unwrap_or(BASE_OHMS);
        for s in &run.samples {
            let error = sample_error(s, ohms);
            largest = largest.max(error);
            if error.is_nan() || error > ANALYTIC_VOLTS {
                off += 1;
            }
        }
    }
    (largest, off)
}

fn sample_error(s: &Sample, ohms: f64) -> f64 {
    s.values
        .first()
        .map_or(f64::NAN, |v| (v - analytic(ohms, s.time_ns)).abs())
}

fn run_text(e: &Experiment, results: &Results, i: usize) -> String {
    let run = &results.runs[i];
    let ohms = run.candidate.unwrap_or(BASE_OHMS);
    let (passed, failed) = run.counts();
    let total = run.verdicts.len();
    let tally = if run.passed() {
        format!("passes {passed} of {total}")
    } else {
        format!("fails {failed} of {total}")
    };
    let details: Vec<String> = e
        .assertions
        .iter()
        .zip(&run.verdicts)
        .map(|(a, &v)| format!("{} {}", v.word(), verdict_text(a, v)))
        .collect();
    format!(
        "{} · τ {:.3} ms · {tally} · {}",
        ohms_text(ohms),
        ohms * FARADS * 1e3,
        details.join(", ")
    )
}

fn experiment_lines() -> Result<(String, Vec<String>), String> {
    let circuit = rc(BASE_OHMS);
    let mut e = experiment(&circuit);
    let plan = e.check(&circuit).map_err(|r| r.to_string())?;
    let results = e.run(&circuit).map_err(|r| r.to_string())?;

    let mut out = vec![format!(
        "{} revision {} · supply held at 0 V, stepped to 5 V at {} · a sample every {} µs to {}",
        circuit.name,
        circuit.revision,
        ms(STEP_NS),
        PERIOD / 1000,
        ms(STOP)
    )];
    for i in 0..results.runs.len() {
        out.push(run_text(&e, &results, i));
    }
    let (largest, off) = analytic_error(&results);
    out.push(if off == 0 {
        format!(
            "Analytic · every sample within 1 mV of 5 V (1 - exp(-t/RC)) · largest error {:.3} mV",
            largest * 1e3
        )
    } else {
        format!(
            "Analytic · {off} samples more than 1 mV from 5 V (1 - exp(-t/RC)) · largest error {:.3} mV",
            largest * 1e3
        )
    });

    let passing: Vec<usize> = (0..results.runs.len())
        .filter(|&i| results.runs[i].passed())
        .collect();
    let failing = results.runs.len() - passing.len();
    let mut status = format!(
        "{BENCH}: {} resistors swept, {}, {failing} fail",
        results.runs.len(),
        match passing.as_slice() {
            [] => "none passes".to_string(),
            [one] => format!("{} passes", ohms_text(SWEEP[*one])),
            many => format!("{} pass", many.len()),
        }
    );
    let adopted = match passing.first() {
        Some(&chosen) => {
            let adoption = e
                .adopt(&circuit, &results, chosen)
                .map_err(|r| r.to_string())?;
            let supply = adoption.circuit.element(0).map(|el| el.model);
            out.push(format!(
                "Adopted {} (was {}) as revision {} · the supply {}",
                ohms_text(adoption.edit.to),
                ohms_text(adoption.edit.from),
                adoption.circuit.revision,
                if supply == Some(Model::Voltage { volts: SUPPLY }) {
                    "stays 5 V".to_string()
                } else {
                    format!("changed to {supply:?}")
                }
            ));
            status.push_str(&format!(
                "; adopted {} as revision {}",
                ohms_text(adoption.edit.to),
                adoption.circuit.revision
            ));
            Some(adoption)
        }
        None => None,
    };
    if let Some(refused) = (0..results.runs.len()).find(|&i| !results.runs[i].passed())
        && let Err(why) = e.adopt(&circuit, &results, refused)
    {
        out.push(format!(
            "Adopting {} is refused: {why}",
            ohms_text(SWEEP[refused])
        ));
    }

    // Reopen: save the experiment with its record, read it back and run it again.
    e.record(&results);
    let text = e.save();
    let reopened = Experiment::open(&text).map_err(|r| r.to_string())?;
    let again = reopened.run(&circuit).map_err(|r| r.to_string())?;
    let reproduced = reopened == e && again.runs == results.runs && again.reproduces(&reopened);
    out.push(if reproduced {
        format!(
            "Reopened · the same samples and verdicts · digest {:016x}",
            again.digest()
        )
    } else {
        "Reopened · the runs differ from the recorded ones".to_string()
    });
    status.push_str(if reproduced {
        "; reopened and reproduced"
    } else {
        "; reopened, not reproduced"
    });

    if let Some(adoption) = &adopted {
        let mut after = reopened.on(&adoption.circuit);
        after.sweep = None;
        let confirmed = after.run(&adoption.circuit).map_err(|r| r.to_string())?;
        if let Some(run) = confirmed.runs.first() {
            let (passed, failed) = run.counts();
            let total = run.verdicts.len();
            out.push(format!(
                "Revision {} · {} alone · {}",
                adoption.circuit.revision,
                ohms_text(adoption.edit.to),
                if run.passed() {
                    format!("passes {passed} of {total}")
                } else {
                    format!("fails {failed} of {total}")
                }
            ));
        }
    }

    out.push(format!(
        "Assertions · 2.5 V crossed at {} ± 20 µs · 3.161 V ± 5 mV at {} · 4.7 V to 5 V from {}",
        ms(STEP_NS + 693_147),
        ms(STEP_NS + 1_000_000),
        ms(STEP_NS + 3_000_000)
    ));
    out.push(format!(
        "Preview · {} candidates · {} samples each · {} unknowns per group · at most {} solver steps a run",
        plan.candidates.len(),
        plan.samples,
        plan.unknowns,
        plan.steps
    ));
    if let (Some(&a), Some(b)) = (passing.first(), SWEEP.iter().position(|&v| v == BASE_OHMS))
        && let Some(d) = results.compare(a, b)
        && let Some(Some((at, dv))) = d.largest.first()
    {
        out.push(format!(
            "Compare {} with {} · largest difference {:.3} V at {} · {} assertions change",
            ohms_text(SWEEP[a]),
            ohms_text(SWEEP[b]),
            dv,
            ms(*at),
            d.changed.len()
        ));
    }
    if let Some(run) = results.runs.first() {
        out.push(format!(
            "Budget · {} unknowns · {} bytes · {:.0} steps per simulated ms · {:.1} µs of wall time per simulated ms a run",
            run.budget.unknowns,
            run.budget.bytes,
            run.budget.steps_per_simulated_ms(),
            results.wall_ns_per_simulated_ms() / 1e3
        ));
    }

    let mut short = e.clone();
    short.limits.steps = SHORT_STEPS;
    let stopped = short.run(&circuit).map_err(|r| r.to_string())?;
    let latest = stopped
        .runs
        .iter()
        .filter_map(|r| r.end_ns())
        .max()
        .unwrap_or(0);
    let incomplete = stopped
        .runs
        .iter()
        .flat_map(|r| &r.verdicts)
        .filter(|v| matches!(v, Verdict::Incomplete))
        .count();
    let every = stopped.runs.iter().all(|r| r.stop.is_some());
    out.push(format!(
        "Step limit of {SHORT_STEPS} · {} by {} · {incomplete} assertions incomplete",
        if every {
            "every run stopped"
        } else {
            "some runs finished"
        },
        ms(latest)
    ));
    Ok((status, out))
}

/// "Circuit experiment": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    match experiment_lines() {
        Ok(shown) => shown,
        Err(why) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_passes_one_resistor_adopts_it_and_reproduces_on_reopening() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Circuit experiment: 4 resistors swept, 1 kΩ passes, 3 fail; adopted 1 kΩ as revision 2; reopened and reproduced"
        );
        let begins = |prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
        assert!(begins("470 Ω · τ 0.470 ms · fails 2 of 3 · "));
        assert!(begins("1 kΩ · τ 1.000 ms · passes 3 of 3 · "));
        assert!(begins("2.2 kΩ · τ 2.200 ms · fails 3 of 3 · "));
        assert!(begins("4.7 kΩ · τ 4.700 ms · fails 3 of 3 · "));
        assert!(begins(
            "Analytic · every sample within 1 mV of 5 V (1 - exp(-t/RC)) "
        ));
        assert!(lines.contains(
            &"Adopted 1 kΩ (was 2.2 kΩ) as revision 2 · the supply stays 5 V".to_string()
        ));
        assert!(
            lines.contains(
                &"Adopting 470 Ω is refused: it did not pass every assertion".to_string()
            )
        );
        assert!(begins("Reopened · the same samples and verdicts "));
        assert!(lines.contains(&"Revision 2 · 1 kΩ alone · passes 3 of 3".to_string()));
        assert!(begins("Step limit of 50 · every run stopped by "));
    }
}
