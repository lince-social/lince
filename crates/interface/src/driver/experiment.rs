//! Circuit experiments built from selected sources (Workspace stage 119; Ailuros 13, "Refactor
//! `crates/interface/src/driver/experiment.rs` to build `lince-network-instruments` experiments
//! from selected sources").
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`circuit`] | [`compile`]: one selected implementation into one checked circuit, [`Mapping`] back to its terminals, and every [`Unsupported`] model at its own pins. Instruments bound to the chosen topology, and one authoritative solve |
//! | [`recipe`] | [`Recipe`] (a source), [`Generated`] (a derived deck or graph) and [`Trace`] (a derived result bound to its read set), with [`Study::sources`] reporting each at the role it actually has |
//! | [`reference`] | The independent ngspice comparison through `lince-worker`'s reviewed adapter, with its availability and its result as two separate pieces of state |
//! | [`editable`] | [`Editable`]: the whole behaviour of the view with no `World` in it — the plan before anything starts, a loaded meter that changes the circuit once, a changed input that leaves the previous result stale and readable, and a cancelled run that adopts nothing |
//! | [`view`] | Those controls mounted in the Ailuros Project Castle under the names of its contract |
//! | [`checked`] | The session's own sheet as one [`checked::Checked`] circuit: the map between stable terminals and solver nodes both ways, every model with no equations reported at its pins, the design check on exactly what is solved, and the same parts fed to `lince-mixed-signal` and read back identical. [`circuit`] does the same for the `lince_ecad::Document` of the prepared bench |
//! | [`worker`] | The isolated ngspice worker behind the reference run: the Tools view's selection resolved through its file grant, a reviewed version, `lince-worker`'s confined `ngspice.batch` on the deck the job froze, and the reply posted back to the experiment that asked |
//! | [`selected`] | **New experiment** on a terminal of the session's own sheet: a chosen reference, a virtual source and a meter, native runs kept as traces and compared, parasitics only when selected from 12, and a separate reference run |
//! | [`study`] | Operating point, transient, frequency response and noise studies of the compiled design at a stated temperature, with the characterized devices of [`model`], everything they assume and run under, each solved here as a session result with its evidence and compared with ngspice |
//! | [`instruments`] | Probes, a triggered scope, its spectrum, sweeps, assertions and stimuli of `lince-network-instruments` on the compiled design, each meter compared with an ideal observer, and the experiment, its clock, tolerances, model choices and results kept with the circuit revision |
//! | [`trial`] | An open, a short or a drift injected into a trial of those instruments with the working design untouched, incomplete captures, cancellation, missed convergence and unsupported models marked apart, and a drift accepted into the sheet only after its base revision is checked again |
//!
//! **The prepared RC case stays a regression.** [`bench`]'s status line is unchanged: revision 1
//! of an RC low-pass (5 V supply, 2.2 kΩ, 1 µF) carries an experiment whose supply is held at 0 V,
//! stepped to 5 V at 0.1 ms and recorded every 10 µs to 4.1 ms while the resistor is swept over
//! 470 Ω, 1 kΩ, 2.2 kΩ and 4.7 kΩ; three assertions decide each run, every sample is compared with
//! the analytic 5 V (1 − exp(−t/RC)), the passing value is adopted as revision 2, adopting a
//! failing one is refused, the experiment is saved, reopened and run again to the same samples and
//! verdicts, and a step limit stops the runs early and says what it left unchecked.

pub mod checked;
pub mod circuit;
pub mod compiled;
pub mod editable;
pub mod equivalent;
// FMI's *Add external model* control opens an FMU through it; until that control is written
// nothing in the app calls it.
#[allow(dead_code, reason = "opened by FMI's Add external model control, not yet written")]
pub mod fmi;
pub mod hierarchy;
pub mod instruments;
pub mod model;
pub mod recipe;
pub mod trial;
// The fixture divider's hand-written reference deck, which only the tests compare against.
#[cfg(test)]
pub mod reference;
pub mod selected;
pub mod study;
pub mod view;
pub mod worker;

pub use circuit::Which;
#[cfg(test)]
pub use editable::Editable;
pub use view::view;

use lince_network_instruments::Probe;
use lince_network_instruments::experiment::{
    Assertion, Change, Experiment, Override, Parameter, Results, Revision, Sweep, Tolerances,
    Verdict,
};
use lince_network_instruments::solver::{Element, Model};
use lince_network_instruments::{Edge, Sample};

/// The panel's button that runs the bench.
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

/// A divider built from selected sources, as lines: what each implementation compiles to, the
/// ideal and loaded readings, the three roles of its saved study and the independent
/// comparison's availability — which, on an installation with no selected ngspice, is an
/// unverified comparison and not a failure.
///
/// Its input is a test's: the fixture divider ([`Editable::divider`]). The Castle's experiment
/// runs on the session's own circuit (`experiment::view`), so the panel's bench no longer
/// reports a fixture under its own case.
#[cfg(test)]
fn divider_lines(editable: &mut Editable) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for which in [Which::AsDrawn, Which::AsWired] {
        editable.which = which;
        editable.restate()?;
        let (circuit, mapping, unsupported) = editable.compiled()?;
        let design = editable.document.design();
        let groups: Vec<String> = (0..=circuit
            .elements
            .iter()
            .flat_map(|e| [e.a, e.b])
            .max()
            .unwrap_or(0))
            .map(|node| {
                let pins: Vec<String> = mapping
                    .pins_of(node)
                    .iter()
                    .map(|&p| crate::driver::named_nets::graph::pin_text(design, p))
                    .collect();
                format!("node {node} {{{}}}", pins.join(", "))
            })
            .collect();
        out.push(format!(
            "{which} · {} elements · {} · {}",
            circuit.elements.len(),
            groups.join(" · "),
            if unsupported.is_empty() {
                "every model is supported".to_string()
            } else {
                format!("{} unsupported models", unsupported.len())
            }
        ));
    }

    editable.which = Which::AsDrawn;
    editable.restate()?;
    for ohms in [None, Some(1000.)] {
        editable.load_ohms = ohms;
        let instrumented = editable.instrumented()?;
        let readings = editable.readings()?;
        let shown: Vec<String> = readings
            .iter()
            .map(|m| format!("{} {:.6} {}", m.name, m.value, m.unit))
            .collect();
        out.push(format!(
            "Probe {} · {} · design revision {} · {} loading element{}",
            match ohms {
                Some(ohms) => format!("{ohms} Ω"),
                None => "ideal".to_string(),
            },
            shown.join(" · "),
            editable.document.revision(),
            instrumented.loads.len(),
            if instrumented.loads.len() == 1 {
                ""
            } else {
                "s"
            }
        ));
    }
    editable.load_ohms = None;
    editable.restate()?;

    let (plan, _, _) = editable.plan()?;
    out.push(format!(
        "Plan · {} candidate · {} samples · {} unknowns · at most {} solver steps · nothing has started",
        plan.candidates.len(),
        plan.samples,
        plan.unknowns,
        plan.steps
    ));

    let held = editable.started()?;
    let (results, _) = editable.run()?;
    let digest = results.digest();
    editable.adopt(false, results, &held)?;
    out.push(format!(
        "Run · digest {digest:016x} · {} trace · {} stale",
        editable.study.traces.len(),
        editable.stale().len()
    ));
    editable.set_value("2k")?;
    out.push(format!(
        "R2 changed to 2 kΩ · revision {} · {} earlier result stale and still readable",
        editable.document.revision(),
        editable.stale().len()
    ));

    for generated in editable.generate()? {
        editable.study = editable.study.clone().generating(generated);
    }
    let roles: Vec<String> = editable
        .study
        .sources()
        .into_iter()
        .map(|(path, role)| format!("{path} ({})", role.as_str()))
        .collect();
    out.push(format!("Project contents · {}", roles.join(" · ")));

    let availability = reference::availability(None);
    out.push(format!("Independent comparison · {}", availability.words()));
    Ok(out)
}

/// "Circuit experiment": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    match experiment_lines() {
        Ok(said) => said,
        Err(why) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use lince_ecad::Pin;

    use super::circuit::{Declared, Mapping, compile, declared, passive_subcircuit, same_circuit};
    use super::editable::{
        DECK, METER, REFERENCE_DECK, SHEET, SUBCIRCUIT, SUPPLY as SUPPLY_LABEL, expected_sense,
        expected_supply_amps,
    };
    use super::recipe::Recipe;
    use super::*;
    use crate::driver::named_nets::fixture;

    /// The three intended groups as pin sets.
    fn intended() -> Vec<BTreeSet<Pin>> {
        fixture::INTENDED
            .iter()
            .map(|(_, pins)| pins.iter().copied().collect())
            .collect()
    }

    /// Every compiled node's terminals, as pin sets, dropping nodes with no terminals.
    fn compiled_groups(mapping: &Mapping) -> Vec<BTreeSet<Pin>> {
        let mut by_node: std::collections::BTreeMap<u64, BTreeSet<Pin>> = Default::default();
        for (pin, node) in mapping.terminals() {
            by_node.entry(node).or_default().insert(pin);
        }
        by_node.into_values().collect()
    }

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

    /// The fixture divider built from its selected sources, reported line by line.
    #[test]
    fn the_selected_divider_is_reported_line_by_line() {
        let mut editable = Editable::divider().expect("the divider builds");
        let lines = divider_lines(&mut editable).expect("the divider reports");
        let begins = |prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
        assert!(begins("As drawn · 2 elements · "), "{lines:?}");
        assert!(begins("Probe ideal · "), "{lines:?}");
        assert!(begins("Run · digest "), "{lines:?}");
        assert!(begins("Project contents · "), "{lines:?}");
        assert!(begins("Independent comparison · "), "{lines:?}");
    }

    #[test]
    fn as_drawn_compiles_the_three_terminal_groups_by_pin_identity() {
        let document = fixture::divider().expect("the sheet builds");
        let (circuit, mapping, unsupported) =
            compile(&document, Which::AsDrawn, None).expect("As drawn compiles");
        assert!(unsupported.is_empty());
        // J1 is a header: terminal identity and nothing to solve. Two resistors remain.
        assert_eq!(circuit.elements.len(), 2);
        assert_eq!(circuit.reference, 0);
        let groups = compiled_groups(&mapping);
        assert_eq!(groups.len(), 3);
        for group in intended() {
            assert!(groups.contains(&group), "{group:?} is not a compiled node");
        }
        // RET carries the reference role, so it is node 0 and nothing else is.
        assert_eq!(mapping.node_of(fixture::J1_3), Some(0));
        assert_eq!(mapping.node_of(fixture::R2_2), Some(0));
        assert_ne!(mapping.node_of(fixture::J1_2), Some(0));
    }

    #[test]
    fn as_wired_compiles_the_authored_groups_and_differs_exactly_where_the_fault_is() {
        let document = fixture::divider().expect("the sheet builds");
        let right = fixture::divider_bench(&document).expect("the bench builds");
        let wrong = fixture::divider_bench_wrong_row(&document).expect("the wrong row builds");
        let (_, drawn, _) = compile(&document, Which::AsDrawn, None).expect("As drawn compiles");
        let (_, wired, _) =
            compile(&document, Which::AsWired, Some(&right)).expect("As wired compiles");
        let (_, moved, _) =
            compile(&document, Which::AsWired, Some(&wrong)).expect("the wrong row compiles");

        // Wired from `bench/contacts.csv`, the two implementations hold the same terminals
        // together: three groups, seven terminals, by pin identity.
        assert_eq!(compiled_groups(&drawn), compiled_groups(&wired));
        assert_eq!(compiled_groups(&drawn).len(), 3);

        // W1's C6 end moved to E3 joins row 2 to row 3, so SENSE and RET share a conductor and
        // R1.2 is stranded on row 6. VIN, a row away, keeps exactly its own terminals.
        let company = |m: &Mapping, p: Pin| -> BTreeSet<Pin> {
            m.pins_of(m.node_of(p).expect("a node"))
                .iter()
                .copied()
                .collect()
        };
        let changed: Vec<Pin> = [
            fixture::J1_1,
            fixture::J1_2,
            fixture::J1_3,
            fixture::R1_1,
            fixture::R1_2,
            fixture::R2_1,
            fixture::R2_2,
        ]
        .into_iter()
        .filter(|&p| company(&drawn, p) != company(&moved, p))
        .collect();
        assert_eq!(
            changed,
            vec![
                fixture::J1_2,
                fixture::J1_3,
                fixture::R1_2,
                fixture::R2_1,
                fixture::R2_2
            ]
        );
        assert_eq!(
            company(&moved, fixture::J1_1),
            company(&drawn, fixture::J1_1)
        );
        assert_eq!(
            company(&moved, fixture::R1_2),
            BTreeSet::from([fixture::R1_2])
        );

        // RET carries the reference, so the shorted conductor is node 0 and SENSE's terminals are
        // on it: the short is visible as a potential difference of zero, not hidden.
        let ret = moved.node_of(fixture::J1_3).expect("RET has a node");
        assert_eq!(ret, 0);
        assert_eq!(moved.node_of(fixture::J1_2), Some(0));
        assert_eq!(moved.node_of(fixture::R2_1), Some(0));
        assert_ne!(moved.node_of(fixture::R1_2), Some(0));
    }

    /// The wrong row strands `VIN`'s side of the divider with no reference of its own. It still
    /// compiles, because the experiment's supply at `J1.1` closes it, so the builder can probe the
    /// fault: SENSE reads the zero of its short to RET. The floating side is named at its pins in
    /// the findings rather than hidden.
    #[test]
    fn the_wrong_row_is_probed_and_its_floating_side_is_named_not_refused() {
        let mut e = Editable::divider().expect("the divider builds");
        e.prototype = Some(fixture::divider_bench_wrong_row(&e.document).expect("the wrong row"));
        e.which = Which::AsWired;
        let sense = e.reading(METER).expect("SENSE is read on the wrong row");
        assert!(sense.abs() < 1e-9, "SENSE shorted to RET reads {sense} V");
        e.which = Which::AsDrawn;
        let drawn = e.reading(METER).expect("the sheet is read");
        assert!((drawn - expected_sense(None)).abs() < 1e-9, "{drawn}");

        let found = super::circuit::diagnose(&e.document, Which::AsWired, e.prototype.as_ref())
            .expect("the wrong row is checked");
        assert!(
            found.iter().any(|f| f.starts_with("missing reference (Error)")
                && f.contains("J1.1")
                && f.contains("R1.2")),
            "{found:?}"
        );
        // The intended circuit has no such finding.
        let intended = super::circuit::diagnose(&e.document, Which::AsDrawn, None)
            .expect("the sheet is checked");
        assert!(
            intended.iter().all(|f| !f.starts_with("missing reference")),
            "{intended:?}"
        );
    }

    #[test]
    fn r1_and_r2_are_two_occurrences_of_one_part_each_stating_its_own_value() {
        let document = fixture::sheet("1k", "2k").expect("the sheet builds");
        let design = document.design();
        let part_of = |pin: Pin| design.instances[&pin.instance].part;
        assert_eq!(part_of(fixture::R1_1), part_of(fixture::R2_1));
        assert_eq!(
            design.instances[&fixture::R1_1.instance].value(),
            Some("1k")
        );
        assert_eq!(
            design.instances[&fixture::R2_1.instance].value(),
            Some("2k")
        );
        // A connector states no component value, and that is not the same as an empty one.
        assert_eq!(design.instances[&fixture::J1_1.instance].value(), None);
        let (circuit, mapping, unsupported) =
            compile(&document, Which::AsDrawn, None).expect("As drawn compiles");
        assert!(unsupported.is_empty());
        let ohms = |pin: Pin| {
            circuit
                .elements
                .iter()
                .find(|e| Some(e.id) == mapping.element_of(pin))
                .map(|e| e.model)
        };
        assert_eq!(
            ohms(fixture::R1_1),
            Some(lince_network_instruments::solver::Model::Resistor { ohms: 1000. })
        );
        assert_eq!(
            ohms(fixture::R2_1),
            Some(lince_network_instruments::solver::Model::Resistor { ohms: 2000. })
        );
    }

    #[test]
    fn the_mapping_round_trips_and_a_node_of_three_pins_returns_all_three() {
        let document = fixture::divider().expect("the sheet builds");
        let (_, mapping, _) = compile(&document, Which::AsDrawn, None).expect("As drawn compiles");
        for (pin, node) in mapping.terminals() {
            assert_eq!(mapping.node_of(pin), Some(node));
            assert!(
                mapping.pins_of(node).contains(&pin),
                "{pin:?} is not on the node it maps to"
            );
        }
        // SENSE carries three terminals; `pins_of` returns all of them rather than guessing one.
        let sense = mapping.node_of(fixture::J1_2).expect("SENSE has a node");
        let on_sense: BTreeSet<Pin> = mapping.pins_of(sense).iter().copied().collect();
        assert_eq!(
            on_sense,
            BTreeSet::from([fixture::J1_2, fixture::R1_2, fixture::R2_1])
        );
        assert_eq!(mapping.pins_of(sense).len(), 3);
        // A node the compilation does not have returns nothing, not a guess.
        assert!(mapping.pins_of(9_999).is_empty());
        // Both ends of one part resolve to the same element, and that element is the occurrence.
        assert_eq!(mapping.element_of(fixture::R2_1), Some(3));
        assert_eq!(mapping.element_of(fixture::R2_2), Some(3));
        assert_eq!(mapping.element_of(fixture::J1_1), None);
    }

    #[test]
    fn an_unsupported_model_is_reported_at_its_pins_and_never_replaced() {
        let document = fixture::unsupported("Q_NPN_BCE").expect("the sheet builds");
        let (circuit, mapping, unsupported) =
            compile(&document, Which::AsDrawn, None).expect("the circuit still compiles");
        // Reported at both of its own pins, with the analyses it blocks.
        let at: BTreeSet<Pin> = unsupported.iter().map(|u| u.pin).collect();
        assert_eq!(at, BTreeSet::from([fixture::R2_1, fixture::R2_2]));
        for u in &unsupported {
            // The kind carries what the sheet actually says: the symbol, and the value stated on
            // the occurrence. Neither is interpreted.
            assert_eq!(u.kind, "Q_NPN_BCE 1k");
            assert_eq!(
                u.analyses,
                vec![
                    "operating point",
                    "transient",
                    "frequency response",
                    "noise"
                ]
            );
        }
        // It is not substituted by an ideal element: only R1 is in the solver's element list, and
        // nothing of R2's occurrence appears there at all.
        assert_eq!(circuit.elements.len(), 1);
        assert_eq!(circuit.elements[0].id, fixture::R1_1.instance);
        assert!(
            !circuit
                .elements
                .iter()
                .any(|e| Some(e.id) == mapping.element_of(fixture::R2_1))
        );
        // Its model stays what its author declared.
        assert_eq!(
            declared("transistor BC547", None),
            Declared::Other {
                kind: "transistor BC547".to_string()
            }
        );
    }

    /// A part of three terminals has no two-terminal model: it is a gap at each of its pins,
    /// and the rest of the circuit still compiles and solves.
    #[test]
    fn a_three_terminal_part_is_a_gap_and_the_rest_still_compiles() {
        let mut document = fixture::unsupported("Regulator_Linear:L7805").expect("the sheet");
        let revision = document.revision();
        document
            .edit(revision, |d| {
                let part = d
                    .instances
                    .get(&fixture::R2_1.instance)
                    .ok_or("R2 is not in the design")?
                    .part;
                let part = d.parts.get_mut(&part).ok_or("R2's part")?;
                let (&last, terminal) = part.terminals.iter().next_back().ok_or("a terminal")?;
                let mut third = terminal.clone();
                third.label = "3".to_owned();
                third.pin = "3".to_owned();
                third.pad = "3".to_owned();
                third.pins = vec!["3".to_owned()];
                third.symbol_at = [third.symbol_at[0] + 2_540_000, third.symbol_at[1]];
                part.terminals.insert(last + 1, third);
                Ok(())
            })
            .expect("a third terminal is added");
        let (circuit, _, unsupported) =
            compile(&document, Which::AsDrawn, None).expect("the rest still compiles");
        assert_eq!(unsupported.len(), 3, "reported at all three pins: {unsupported:?}");
        assert!(
            unsupported
                .iter()
                .all(|u| u.kind.contains("has 3 terminals") && u.kind.contains("L7805")),
            "{unsupported:?}"
        );
        assert_eq!(circuit.elements.len(), 1, "R1 is still solved");
    }

    #[test]
    fn a_thousand_ohm_meter_changes_the_reading_once_and_detaching_recovers_it() {
        let mut editable = Editable::divider().expect("the divider builds");
        let revision = editable.document.revision();

        // Ideal: the unloaded divider.
        let ideal = editable.reading(METER).expect("the meter reads");
        assert!((ideal - 2.5).abs() < 1e-6, "ideal reading {ideal}");
        let amps = editable.reading(SUPPLY_LABEL).expect("the supply reads");
        assert!(
            (amps - (-2.5e-3)).abs() < 1e-6,
            "ideal supply current {amps}"
        );
        assert!(
            editable
                .instrumented()
                .expect("it instruments")
                .loads
                .is_empty()
        );

        // A 1 kΩ meter, whose resistor enters the group exactly once.
        editable.load_ohms = Some(1000.);
        let instrumented = editable.instrumented().expect("it instruments");
        assert_eq!(instrumented.loads.len(), 1);
        assert_eq!(instrumented.occurrences(instrumented.loads[0]), 1);
        let loaded = editable.reading(METER).expect("the meter reads");
        assert!((loaded - 5. / 3.).abs() < 1e-6, "loaded reading {loaded}");
        assert!((loaded - expected_sense(Some(1000.))).abs() < 1e-9);
        let amps = editable.reading(SUPPLY_LABEL).expect("the supply reads");
        assert!(
            (amps - (-10e-3 / 3.)).abs() < 1e-6,
            "loaded supply current {amps}"
        );
        assert!((amps - expected_supply_amps(Some(1000.))).abs() < 1e-9);

        // A second scope display on the same terminal adds no second load.
        editable.scope = true;
        let two_displays = editable.instrumented().expect("it instruments");
        assert_eq!(two_displays.loads.len(), 1);
        assert_eq!(two_displays.occurrences(two_displays.loads[0]), 1);
        assert_eq!(two_displays.probes.len(), 3);
        editable.scope = false;

        // Detached: the unloaded reading comes back.
        editable.load_ohms = None;
        let again = editable.reading(METER).expect("the meter reads");
        assert!((again - 2.5).abs() < 1e-6, "recovered reading {again}");

        // None of it was a design edit.
        assert_eq!(editable.document.revision(), revision);
    }

    #[test]
    fn a_changed_input_leaves_the_previous_result_readable_and_stale() {
        let mut editable = Editable::divider().expect("the divider builds");
        let held = editable.started().expect("the start is held");
        let (results, _) = editable.run().expect("the experiment runs");
        let digest = results.digest();
        editable
            .adopt(false, results, &held)
            .expect("a completed run adopts");
        assert_eq!(editable.study.traces.len(), 1);
        assert!(editable.stale().is_empty(), "the fresh result is current");

        let before = editable.document.revision();
        editable.set_value("2k").expect("R2 takes a new value");
        assert_eq!(editable.document.revision(), before + 1);

        // The earlier result is still there and still readable, and it is marked stale for the
        // new input rather than deleted.
        assert_eq!(editable.study.traces.len(), 1);
        assert_eq!(editable.study.traces[0].results.digest(), digest);
        assert!(!editable.study.traces[0].results.runs.is_empty());
        let stale = editable.stale();
        assert_eq!(stale.len(), 1);
        assert!(stale[0].1.contains("the recipe now asks revision"));
        assert!(!editable.study.traces[0].current(&editable.study.recipe.experiment));

        // The new input reads what the new divider gives: 2 kΩ under 1 kΩ is 10/3 V.
        let reading = editable.reading(METER).expect("the meter reads");
        assert!(
            (reading - 10. / 3.).abs() < 1e-6,
            "after the edit {reading}"
        );
    }

    #[test]
    fn a_cancelled_run_adopts_nothing() {
        let mut editable = Editable::divider().expect("the divider builds");
        let held = editable.started().expect("the start is held");
        let (results, _) = editable.run().expect("the experiment runs");
        let refused = editable.adopt(true, results, &held);
        assert_eq!(
            refused,
            Err("the run was cancelled; nothing is adopted".to_string())
        );
        assert!(editable.study.traces.is_empty());
        assert_eq!(editable.study.recipe.experiment.recorded, None);
    }

    #[test]
    fn the_recipe_the_deck_and_the_trace_carry_three_different_roles() {
        let mut editable = Editable::divider().expect("the divider builds");
        let project = lince_ailuros_project::ProjectId("ailuros-divider".to_string());
        editable.study.recipe = editable
            .study
            .recipe
            .clone()
            .against(&project, REFERENCE_DECK);
        for generated in editable.generate().expect("the products generate") {
            assert_eq!(generated.producer, "lince-interface experiment");
            assert_eq!(generated.inputs, vec![SHEET.to_string()]);
            editable.study = editable.study.clone().generating(generated);
        }
        let held = editable.started().expect("the start is held");
        let (results, _) = editable.run().expect("the experiment runs");
        editable.adopt(false, results, &held).expect("it adopts");

        let roles = editable.study.sources();
        let role_of = |path: &str| {
            roles
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("{path} is not in the contents"))
        };
        assert_eq!(
            role_of("experiments/divider-op.json"),
            lince_ailuros_package::Role::Source
        );
        assert_eq!(role_of(SUBCIRCUIT), lince_ailuros_package::Role::Derived);
        assert_eq!(role_of(DECK), lince_ailuros_package::Role::Derived);
        // The hand-written reference deck stays a reference, and the generated deck is written to
        // a path of its own, so a regeneration can never overwrite the independent evidence.
        assert_eq!(
            role_of(REFERENCE_DECK),
            lince_ailuros_package::Role::Reference
        );
        assert_ne!(DECK, REFERENCE_DECK);
        assert_ne!(SUBCIRCUIT, "experiments/divider.sub");
        assert!(
            roles
                .iter()
                .any(|(p, r)| p.starts_with("evidence/divider-op-")
                    && *r == lince_ailuros_package::Role::Derived)
        );
    }

    #[test]
    fn the_recipe_round_trips_through_save_and_open() {
        let mut editable = Editable::divider().expect("the divider builds");
        let project = lince_ailuros_project::ProjectId("ailuros-divider".to_string());
        editable.study.recipe = editable
            .study
            .recipe
            .clone()
            .against(&project, REFERENCE_DECK);
        let text = editable.study.recipe.save();
        let reopened = Recipe::open(&text).expect("the recipe reopens");
        assert_eq!(reopened, editable.study.recipe);
        assert_eq!(reopened.which, Which::AsDrawn);
        assert_eq!(
            Recipe::open("nonsense").unwrap_err(),
            String::from("a recipe begins with \"lince recipe 1\"")
        );
    }

    #[test]
    fn both_solvers_are_fed_from_the_same_checked_circuit() {
        let editable = Editable::divider().expect("the divider builds");
        let (circuit, mapping, _) = editable.compiled().expect("it compiles");
        let ports = editable.ports();
        let text =
            passive_subcircuit("DIVIDER", &circuit, &mapping, &ports).expect("it writes a model");
        assert_eq!(
            text,
            ".SUBCKT DIVIDER VIN SENSE RET\nR1 VIN SENSE 1000\nR2 SENSE RET 1000\n.ENDS DIVIDER\n"
        );
        assert!(
            same_circuit(&circuit, &mapping, &text, &ports).expect("the reader admits it"),
            "the passive reader lowers the same elements the native solver has"
        );
        // Reversing the last two port names must fail, exactly as Ailuros 13 requires.
        let reversed = [
            ("VIN", fixture::J1_1),
            ("RET", fixture::J1_3),
            ("SENSE", fixture::J1_2),
        ];
        assert!(same_circuit(&circuit, &mapping, &text, &reversed).is_err());
    }

    #[test]
    fn the_ngspice_comparison_is_unverified_without_a_worker_and_never_runs_an_imported_control() {
        let editable = Editable::divider().expect("the divider builds");
        let (circuit, mapping, _) = editable.compiled().expect("it compiles");
        let instrumented = editable.instrumented().expect("it instruments");
        let ports = editable.ports();
        let cards =
            reference::cards(&instrumented.circuit, &mapping, &ports).expect("it writes cards");
        let expected = [
            reference::Expected {
                vector: "v(sense)",
                value: 2.5,
                tolerance: 1e-3,
            },
            reference::Expected {
                vector: "i(v4)",
                value: -2.5e-3,
                tolerance: 1e-6,
            },
        ];

        // No selected installation: an unverified comparison, not a failure.
        let unverified = reference::compare(&cards, &expected, None, None, None);
        assert!(!unverified.availability.available);
        assert!(matches!(
            unverified.outcome,
            reference::Outcome::Unverified { .. }
        ));
        assert!(!unverified.outcome.verified());
        // The deck is generated locally every time, including when nothing will run it.
        assert!(unverified.deck.starts_with("Lince generated deck\n"));
        assert!(unverified.deck.contains("R2 VIN SENSE 1000"));
        assert!(unverified.deck.contains("R3 SENSE 0 1000"));
        assert!(unverified.deck.contains("V4 VIN 0 DC 5"));
        assert!(unverified.deck.contains("\n.control\nop\n"));
        assert!(unverified.deck.contains("print v(sense) i(v4)"));
        assert!(unverified.deck.ends_with("quit\n.endc\n.end\n"));
        assert!(!unverified.deck.contains("shell"));

        // A deck a builder received carries its own control section and is never executed.
        let imported = "Divider operating point\nVtest VIN 0 DC 5\n.control\nop\nshell rm -rf .\nquit\n.endc\n.end\n";
        let refused = reference::compare(&cards, &expected, Some(imported), None, None);
        match &refused.outcome {
            reference::Outcome::Refused { why } => {
                assert!(why.contains("opens a `.control` section"));
                assert!(why.contains("runs `shell`"));
            }
            other => panic!("an imported control section must be refused, not {other:?}"),
        }
        assert!(!refused.outcome.verified());
        // Even then the locally generated deck is what would run.
        assert!(refused.deck.starts_with("Lince generated deck\n"));
        assert!(!refused.deck.contains("shell"));

        // Availability and result stay two separate pieces of state.
        assert_eq!(
            unverified.availability.id,
            lince_worker::tool::ngspice::BATCH.id
        );
        assert_eq!(circuit.elements.len(), 2);
    }

    #[test]
    fn a_missing_reference_is_explained_at_the_original_pins() {
        let document = fixture::sheet("1k", "1k").expect("the sheet builds");
        // Every reference role removed: the compilation refuses and says what is missing.
        let mut design = document.design().clone();
        for part in design.parts.values_mut() {
            for terminal in part.terminals.values_mut() {
                terminal.role = lince_ecad::Role::Passive;
            }
        }
        let document = lince_ecad::Document::new(fixture::DOCUMENT, design).expect("it validates");
        let why = compile(&document, Which::AsDrawn, None).expect_err("it is refused");
        assert!(
            why.contains("no terminal declares the simulation reference"),
            "{why}"
        );
    }

    #[test]
    fn as_routed_compiles_only_where_copper_exists() {
        let document = fixture::divider().expect("the sheet builds");
        let prototype = fixture::divider_bench(&document).expect("the bench builds");
        let why = compile(&document, Which::AsRouted, Some(&prototype))
            .expect_err("the Commodity sheet has no board");
        assert!(why.contains("no copper is authored"), "{why}");

        let board = fixture::divider_board().expect("the card builds");
        assert_eq!(
            fixture::divider_bench(&board).expect_err("a surface-mount card takes no bench"),
            "only through-hole leads may be inserted"
        );
        let bench = fixture::unseated(&board);
        // The routed card extracts; whether it then solves is the diagnosis's answer, not a
        // silent substitution of the intended netlist.
        let extracted = compile(&board, Which::AsRouted, Some(&bench));
        assert!(
            extracted.is_ok() || extracted.as_ref().is_err_and(|e| !e.contains("no copper")),
            "{extracted:?}"
        );
    }

    #[test]
    fn as_wired_without_a_bound_prototype_says_so() {
        let document = fixture::divider().expect("the sheet builds");
        let why = compile(&document, Which::AsWired, None).expect_err("it is refused");
        assert!(why.contains("As wired needs the prototype"), "{why}");
    }

    #[test]
    fn the_value_field_reads_the_lince_convention_not_the_spice_one() {
        assert_eq!(circuit::value("1k"), Some(1000.));
        assert_eq!(circuit::value("1M"), Some(1e6));
        assert_eq!(circuit::value("1m"), Some(1e-3));
        assert_eq!(circuit::value("4.7"), Some(4.7));
        assert_eq!(circuit::value(" 2k2 "), None);
        assert_eq!(circuit::value(""), None);
        assert_eq!(circuit::value("one"), None);
    }
}
