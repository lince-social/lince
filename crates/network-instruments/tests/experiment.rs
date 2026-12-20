//! Stage 119's completion check: an experiment saved on revision 1 of an RC low-pass (5 V supply,
//! 2.2 kΩ, 1 µF) holds the supply at 0 V (an override), steps it to 5 V at 0.1 ms (the input
//! timeline), records the capacitor every 10 µs to 4.1 ms and sweeps the resistor over 470 Ω,
//! 1 kΩ, 2.2 kΩ and 4.7 kΩ. Every run is checked against the analytic step response
//! 5 V × (1 − exp(−(t − 0.1 ms)/RC)). Three assertions, written from the design's specification
//! and not from any run, tell the candidates apart: half the step 0.693 ms after it (± 20 µs),
//! 3.161 V 1 ms after it (± 5 mV), and between 4.7 V and 5 V from 3 ms after it. Only 1 kΩ meets
//! all three; it is adopted as revision 2. The experiment is saved, reopened and run again to the
//! same samples, verdicts and digest; budgets, incomplete records and unsupported observations
//! are reported, and an experiment past its limits is refused before it runs.

use lince_network_instruments::Probe;
use lince_network_instruments::experiment::{
    Assertion, Change, Experiment, Limits, Override, Parameter, Refusal, Revision, Stop, Sweep,
    Tolerances, Verdict,
};
use lince_network_instruments::solver::{Element, Error, Model};
use lince_network_instruments::{Edge, Fault};

const FARADS: f64 = 1e-6;
const SUPPLY: f64 = 5.;
/// When the supply steps from 0 V to 5 V.
const STEP_NS: u64 = 100_000;
const PERIOD: u64 = 10_000;
const STOP: u64 = 4_100_000;
const SWEEP: [f64; 4] = [470., 1000., 2200., 4700.];
/// The base design's resistor: too slow.
const BASE_OHMS: f64 = 2200.;

fn rc(ohms: f64) -> Revision {
    Revision {
        name: "RC low-pass".to_string(),
        revision: 1,
        reference: 0,
        elements: vec![
            Element {
                id: 0,
                a: 1,
                b: 0,
                model: Model::Voltage { volts: SUPPLY },
            },
            Element {
                id: 1,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms },
            },
            Element {
                id: 2,
                a: 2,
                b: 0,
                model: Model::Capacitor {
                    farads: FARADS,
                    initial_volts: 0.,
                },
            },
        ],
    }
}

/// The specification's assertions, as numbers: the crossing of half the step at τ·ln 2 after
/// it for τ = 1 ms, the value one τ after it, and the band it must be settled in from 3 ms after.
fn assertions() -> Vec<Assertion> {
    vec![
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
    ]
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
    e.assertions = assertions();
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

/// When the analytic response rises through `level`.
fn analytic_crossing_ns(ohms: f64, level: f64) -> f64 {
    STEP_NS as f64 + ohms * FARADS * (SUPPLY / (SUPPLY - level)).ln() * 1e9
}

fn words(verdicts: &[Verdict]) -> Vec<&'static str> {
    verdicts.iter().map(|v| v.word()).collect()
}

/// The verdicts the specification gives each candidate.
const EXPECTED: [[&str; 3]; 4] = [
    ["fail", "fail", "pass"],
    ["pass", "pass", "pass"],
    ["fail", "fail", "fail"],
    ["fail", "fail", "fail"],
];

#[test]
fn completion_check_sweep_compare_adopt_reopen_and_reproduce() {
    let circuit = rc(BASE_OHMS);
    let mut e = experiment(&circuit);

    // Preview: four candidates of 411 samples each on a group of four unknowns.
    let plan = e.check(&circuit).unwrap();
    assert_eq!(
        plan.candidates,
        SWEEP.iter().map(|&v| Some(v)).collect::<Vec<_>>()
    );
    assert_eq!(plan.samples, 411);
    assert_eq!(plan.values, 4 * 411);
    assert_eq!(plan.unknowns, 4);

    let first = e.run(&circuit).unwrap();
    assert_eq!(first.runs.len(), 4);
    // Trial effects stay in the trial: the revision keeps its supply and resistor.
    assert_eq!(circuit, rc(BASE_OHMS));

    for (run, (&ohms, expected)) in first.runs.iter().zip(SWEEP.iter().zip(EXPECTED)) {
        assert_eq!(run.candidate, Some(ohms));
        assert_eq!(run.stop, None);
        assert_eq!(run.samples.len(), 411);
        for (k, s) in run.samples.iter().enumerate() {
            assert_eq!(s.time_ns, k as u64 * PERIOD);
            let v = s.values[0];
            let want = analytic(ohms, s.time_ns);
            assert!(
                (v - want).abs() < 1e-3,
                "{ohms} Ω at {} ns: {v} V against the analytic {want} V",
                s.time_ns
            );
        }
        assert_eq!(words(&run.verdicts), expected, "{ohms} Ω");
        // The crossing is the first sample at or past the level: within a period of the analytic.
        match run.verdicts[0] {
            Verdict::Pass(t) | Verdict::Fail(t) => {
                let reference = analytic_crossing_ns(ohms, 2.5);
                assert!(
                    t >= reference - 1. && t <= reference + 2. * PERIOD as f64,
                    "{t} vs {reference}"
                );
            }
            other => panic!("{ohms} Ω: no crossing ({other:?})"),
        }
        assert_eq!(run.budget.unknowns, 4);
        assert_eq!(run.budget.simulated_ns, STOP);
        assert!(run.budget.steps > 0 && run.budget.steps <= e.limits.steps);
        assert!(run.budget.bytes > 411 * 8);
        assert!(run.budget.steps_per_simulated_ms() > 0.);
    }
    let passing: Vec<usize> = (0..4).filter(|&i| first.runs[i].passed()).collect();
    assert_eq!(passing, [1]);

    // Compare: 1 kΩ against 2.2 kΩ differs on every assertion and by more than a volt.
    let d = first.compare(1, 2).unwrap();
    assert_eq!(d.changed, [0, 1, 2]);
    let (at, dv) = d.largest[0].unwrap();
    assert!(dv < -1., "{dv} V at {at} ns");
    let expected = analytic(2200., at) - analytic(1000., at);
    assert!((dv - expected).abs() < 2e-3);
    // 470 Ω against 1 kΩ: the settling band agrees, the crossing and the value do not.
    assert_eq!(first.compare(0, 1).unwrap().changed, [0, 1]);

    // Adopt: only the passing run, explicitly, as the next revision.
    assert_eq!(e.adopt(&circuit, &first, 0), Err(Refusal::NotPassed(0)));
    assert_eq!(e.adopt(&circuit, &first, 9), Err(Refusal::NoSuchRun(9)));
    let adopted = e.adopt(&circuit, &first, 1).unwrap();
    assert_eq!(adopted.edit.base, circuit.id());
    assert_eq!(adopted.edit.from, BASE_OHMS);
    assert_eq!(adopted.edit.to, 1000.);
    assert_eq!(adopted.circuit.revision, 2);
    let mut want = rc(1000.);
    want.revision = 2;
    assert_eq!(adopted.circuit, want, "only the resistor changes");
    // The overridden supply stays the revision's 5 V.
    assert_eq!(
        adopted.circuit.element(0).map(|e| e.model),
        Some(Model::Voltage { volts: SUPPLY })
    );
    let undone = adopted.undo().unwrap();
    assert_eq!(undone.revision, 3);
    assert_eq!(undone.elements, circuit.elements);
    assert_eq!(undone.id().fingerprint, circuit.id().fingerprint);

    // Reopen: the saved experiment reads back equal and runs to the same samples and verdicts.
    e.record(&first);
    let text = e.save();
    let reopened = Experiment::open(&text).unwrap();
    assert_eq!(reopened, e);
    assert_eq!(reopened.save(), text);
    assert_eq!(reopened.fingerprint(), e.fingerprint());
    let again = reopened.run(&circuit).unwrap();
    assert_eq!(again.runs, first.runs);
    assert_eq!(again.digest(), first.digest());
    assert!(again.reproduces(&reopened));
    for (run, expected) in again.runs.iter().zip(EXPECTED) {
        assert_eq!(words(&run.verdicts), expected);
    }

    // The experiment belongs to revision 1: on revision 2 it is stale until saved there.
    assert!(matches!(
        reopened.check(&adopted.circuit),
        Err(Refusal::Stale { .. })
    ));
    let mut after = reopened.on(&adopted.circuit);
    assert_eq!(
        after.adopt(&adopted.circuit, &first, 1),
        Err(Refusal::StaleResults)
    );
    after.sweep = None;
    let confirmed = after.run(&adopted.circuit).unwrap();
    assert_eq!(confirmed.runs.len(), 1);
    assert!(confirmed.runs[0].passed());
    assert_eq!(confirmed.runs[0].samples, first.runs[1].samples);
    assert_eq!(
        after.adopt(&adopted.circuit, &confirmed, 0),
        Err(Refusal::NoSweep)
    );
}

#[test]
fn incomplete_records_and_unsupported_observations_are_reported() {
    let circuit = rc(1000.);
    let mut e = experiment(&circuit);
    e.sweep = None;
    // A probe on a net the circuit does not have, and an assertion past the record's end.
    e.probes.push(Probe::ideal("Nowhere", 9, 0));
    e.assertions.push(Assertion::At {
        probe: 1,
        time_ns: 1_000_000,
        expected: 0.,
    });
    e.assertions.push(Assertion::At {
        probe: 7,
        time_ns: 1_000_000,
        expected: 0.,
    });
    e.assertions.push(Assertion::At {
        probe: 0,
        time_ns: 5_000_000,
        expected: 5.,
    });
    e.assertions.push(Assertion::Crosses {
        probe: 0,
        edge: Edge::Falling,
        level: 2.5,
        expected_ns: 9_000_000,
    });
    let results = e.run(&circuit).unwrap();
    let run = &results.runs[0];
    assert_eq!(run.slots, [Some(0), None]);
    assert_eq!(
        words(&run.verdicts),
        [
            "pass",
            "pass",
            "pass",
            "unsupported",
            "unsupported",
            "incomplete",
            "incomplete"
        ]
    );
    assert!(!run.passed());
    assert_eq!(
        run.value(0, STEP_NS + 1_000_000),
        run.samples[110].values.first().copied()
    );

    // A falling crossing that the record covers and never sees is missing, not incomplete.
    e.assertions.truncate(3);
    e.assertions.push(Assertion::Crosses {
        probe: 0,
        edge: Edge::Falling,
        level: 2.5,
        expected_ns: 1_000_000,
    });
    let missing = e.run(&circuit).unwrap();
    assert_eq!(missing.runs[0].verdicts[3], Verdict::Missing);
}

#[test]
fn a_run_stops_at_its_step_limit_and_reports_what_it_could_not_check() {
    let circuit = rc(BASE_OHMS);
    let mut e = experiment(&circuit);
    // Dense sampling reuses accepted steps. Set a budget small enough to
    // stop even the fastest candidate before the first timed assertion.
    e.limits.steps = 8;
    let results = e.run(&circuit).unwrap();
    for run in &results.runs {
        assert_eq!(run.stop, Some(Stop::Budget));
        assert!(run.budget.steps > e.limits.steps);
        assert!(run.budget.simulated_ns < STEP_NS + 1_000_000);
        assert_eq!(run.verdicts[1], Verdict::Incomplete);
        assert_eq!(run.verdicts[2], Verdict::Incomplete);
        assert!(!run.passed());
    }
    // 1 kΩ crosses half the step at 0.793 ms, after the record ends.
    assert_eq!(results.runs[1].verdicts[0], Verdict::Incomplete);
    // The same limit stops the same runs at the same place.
    assert_eq!(e.run(&circuit).unwrap().runs, results.runs);

    // The limit counts the solver's own steps, and the end of a sample never cuts one: recorded
    // half as often, every run stops within one sample period of the same instant. Were each
    // sample to cost a step, the sparser record would run about twice as far.
    let mut sparse = e.clone();
    sparse.period_ns = 2 * PERIOD;
    let halved = sparse.run(&circuit).unwrap();
    for (run, other) in results.runs.iter().zip(&halved.runs) {
        assert_eq!(other.stop, Some(Stop::Budget));
        let (dense_ns, sparse_ns) = (run.budget.simulated_ns, other.budget.simulated_ns);
        assert!(
            dense_ns.abs_diff(sparse_ns) < 2 * PERIOD,
            "stopped at {dense_ns} ns sampled every {PERIOD} ns, {sparse_ns} ns every {} ns",
            2 * PERIOD
        );
        assert!(
            run.end_ns().is_some_and(|t| t <= dense_ns)
                && other.end_ns().is_some_and(|t| t <= sparse_ns)
        );
    }
}

#[test]
fn an_experiment_past_its_limits_or_off_its_revision_is_refused_before_it_runs() {
    let circuit = rc(BASE_OHMS);
    let base = experiment(&circuit);
    assert!(base.check(&circuit).is_ok());

    assert!(matches!(base.check(&rc(1000.)), Err(Refusal::Stale { .. })));

    let mut many = base.clone();
    many.sweep = Some(Sweep {
        element: 1,
        parameter: Parameter::Ohms,
        values: (1..=65).map(|k| f64::from(k) * 100.).collect(),
    });
    assert_eq!(
        many.check(&circuit),
        Err(Refusal::TooManyCandidates {
            asked: 65,
            limit: 16
        })
    );
    many.limits.candidates = 1000;
    assert_eq!(
        many.check(&circuit),
        Err(Refusal::TooManyCandidates {
            asked: 65,
            limit: 64
        })
    );

    let mut small = base.clone();
    small.limits = Limits {
        values: 1000,
        ..Limits::default()
    };
    assert_eq!(
        small.check(&circuit),
        Err(Refusal::TooManyValues {
            asked: 4 * 411,
            limit: 1000
        })
    );

    let mut fine = base.clone();
    fine.tolerances.time_ns = 5_000;
    assert_eq!(
        fine.check(&circuit),
        Err(Refusal::BelowResolution {
            tolerance_ns: 5_000,
            period_ns: PERIOD
        })
    );

    let mut between = base.clone();
    between.assertions.push(Assertion::At {
        probe: 0,
        time_ns: 1_105_000,
        expected: 3.,
    });
    assert_eq!(between.check(&circuit), Err(Refusal::OffGrid(3)));

    let mut initial = base.clone();
    initial.timeline.push(Change {
        time_ns: 200_000,
        element: 2,
        parameter: Parameter::InitialVolts,
        value: 1.,
    });
    assert_eq!(initial.check(&circuit), Err(Refusal::InitialInTimeline));

    let mut unknown = base.clone();
    unknown.overrides.push(Override {
        element: 7,
        parameter: Parameter::Volts,
        value: 1.,
    });
    assert_eq!(unknown.check(&circuit), Err(Refusal::UnknownElement(7)));

    let mut wrong = base.clone();
    wrong.overrides.push(Override {
        element: 1,
        parameter: Parameter::Farads,
        value: 1e-6,
    });
    assert_eq!(
        wrong.check(&circuit),
        Err(Refusal::NoSuchParameter(1, Parameter::Farads))
    );

    let mut negative = base.clone();
    negative.sweep = Some(Sweep {
        element: 1,
        parameter: Parameter::Ohms,
        values: vec![1000., -5.],
    });
    assert!(matches!(negative.check(&circuit), Err(Refusal::Invalid(_))));

    let mut empty = base.clone();
    empty.probes.clear();
    assert!(matches!(empty.check(&circuit), Err(Refusal::Invalid(_))));

    // A refused experiment ran nothing: there are no results to adopt from.
    assert!(matches!(
        fine.run(&circuit),
        Err(Refusal::BelowResolution { .. })
    ));
}

#[test]
fn a_saved_experiment_with_every_kind_of_line_reads_back_exactly() {
    let circuit = rc(BASE_OHMS);
    let mut e = experiment(&circuit);
    e.name = "Meter, current and a falling edge".to_string();
    e.probes
        .push(Probe::meter("10 kΩ meter", 2, 0, 10_000., 100));
    e.probes.push(Probe::current("Resistor current", 1));
    e.overrides.push(Override {
        element: 2,
        parameter: Parameter::InitialVolts,
        value: 0.1,
    });
    e.assertions.push(Assertion::Crosses {
        probe: 2,
        edge: Edge::Falling,
        level: 2.5e-3,
        expected_ns: 800_000,
    });
    e.tolerances.relative = 1e-3;
    e.limits = Limits {
        candidates: 8,
        values: 100_000,
        steps: 12_345,
    };
    let text = e.save();
    assert_eq!(Experiment::open(&text), Ok(e.clone()));
    assert!(text.starts_with("lince experiment 1\n"));

    assert_eq!(
        Experiment::open("not an experiment").map(|_| ()),
        Err(lince_network_instruments::experiment::OpenError { line: 1 })
    );
    let broken = text.replace("sample 10000 4100000", "sample ten 4100000");
    assert!(Experiment::open(&broken).is_err());

    // A meter's loading is part of its candidate's circuit, and a refusal is not a panic.
    let results = e.run(&circuit).unwrap();
    for run in &results.runs {
        assert_eq!(run.slots, [Some(0), Some(1), Some(2)]);
        assert_ne!(run.stop, Some(Stop::Refused(Fault::UnknownProbe)));
    }
}

/// One trial of the 1 kΩ design with an injected fault on its resistor, on the specification's
/// assertions, without the sweep.
fn trial(circuit: &Revision, ohms: Option<f64>) -> Experiment {
    let mut e = experiment(circuit);
    e.sweep = None;
    if let Some(value) = ohms {
        e.overrides.push(Override {
            element: 1,
            parameter: Parameter::Ohms,
            value,
        });
    }
    e
}

#[test]
fn a_trial_injects_an_open_a_short_and_a_drift_and_marks_every_stop_apart() {
    let circuit = rc(1000.);
    let design = circuit.clone();
    let words_of = |e: &Experiment| words(&e.run(&circuit).unwrap().runs[0].verdicts);

    // The working design passes; an open, a short and a 10 % drift of its resistor each fail,
    // for the reason the fault gives.
    assert_eq!(words_of(&trial(&circuit, None)), ["pass", "pass", "pass"]);
    // Open: the capacitor never charges, so the crossing the record covers never comes.
    assert_eq!(
        words_of(&trial(&circuit, Some(1e9))),
        ["missing", "fail", "fail"]
    );
    // Short, as 1 Ω: the output follows the step within microseconds, long before τ·ln 2.
    let short = trial(&circuit, Some(1.)).run(&circuit).unwrap();
    let Verdict::Fail(at) = short.runs[0].verdicts[0] else {
        panic!(
            "a shorted resistor crosses early: {:?}",
            short.runs[0].verdicts
        );
    };
    assert!(at < (STEP_NS + PERIOD) as f64 + 1., "crossed at {at} ns");
    // With internal refinement τ = 1 ns resolves within the first sample.
    let fast = trial(&circuit, Some(1e-3)).run(&circuit).unwrap();
    assert_eq!(fast.runs[0].stop, None);
    assert!(matches!(fast.runs[0].verdicts[0], Verdict::Fail(at)
        if at >= STEP_NS as f64 && at <= (STEP_NS + PERIOD) as f64));
    // At 125 µΩ, τ = 0.125 ns. Even 512 internal stages leave the
    // current's relative error above the bound for the first tick.
    // The trial must stop and leave every observation incomplete.
    let diverged = trial(&circuit, Some(125e-6)).run(&circuit).unwrap();
    assert_eq!(
        diverged.runs[0].stop,
        Some(Stop::Refused(Fault::Solver(Error::TimeResolution)))
    );
    assert!(diverged.runs[0].end_ns().is_some_and(|t| t <= STEP_NS));
    assert_eq!(
        words(&diverged.runs[0].verdicts),
        ["incomplete", "incomplete", "incomplete"]
    );
    // Drift to 1.1 kΩ: the crossing moves to 1.1 ms·ln 2 after the step, outside ± 20 µs.
    let drift = trial(&circuit, Some(1100.)).run(&circuit).unwrap();
    let Verdict::Fail(at) = drift.runs[0].verdicts[0] else {
        panic!(
            "a drifted resistor crosses late: {:?}",
            drift.runs[0].verdicts
        );
    };
    assert!(
        (at - analytic_crossing_ns(1100., 2.5)).abs() <= PERIOD as f64,
        "crossed at {at} ns"
    );
    // Every fault was the trial's own: the design is exactly what it was.
    assert_eq!(circuit, design);
    assert_eq!(circuit.id(), design.id());

    // Cancellation: stopped at 0.5 ms, before the crossing could be judged.
    let nominal = trial(&circuit, None);
    let cancelled = nominal
        .run_cancellable(&circuit, &|t| t >= 500_000)
        .unwrap();
    let run = &cancelled.runs[0];
    assert_eq!(run.stop, Some(Stop::Cancelled { at_ns: 500_000 }));
    assert_eq!(run.end_ns(), Some(500_000));
    assert_eq!(
        words(&run.verdicts),
        ["incomplete", "incomplete", "incomplete"]
    );
    assert!(!run.passed());

    // An incomplete capture: the step limit ends the record early.
    let mut limited = trial(&circuit, None);
    limited.limits.steps = 50;
    let budget = limited.run(&circuit).unwrap();
    assert_eq!(budget.runs[0].stop, Some(Stop::Budget));

    // An unsupported observation: a probe on a net the circuit does not have.
    let mut unsupported = trial(&circuit, None);
    unsupported.probes.push(Probe::ideal("Nowhere", 9, 0));
    unsupported.assertions = vec![Assertion::At {
        probe: 1,
        time_ns: 1_000_000,
        expected: 0.,
    }];
    let unanswered = unsupported.run(&circuit).unwrap();
    assert_eq!(unanswered.runs[0].verdicts, [Verdict::Unsupported]);
    assert_eq!(unanswered.runs[0].stop, None);

    // Four different marks, none of them a failure of the design.
    let marks = [
        (cancelled.runs[0].stop, cancelled.runs[0].verdicts[1]),
        (budget.runs[0].stop, budget.runs[0].verdicts[1]),
        (diverged.runs[0].stop, diverged.runs[0].verdicts[1]),
        (unanswered.runs[0].stop, unanswered.runs[0].verdicts[0]),
    ];
    for (i, a) in marks.iter().enumerate() {
        assert!(!a.1.failed(), "mark {i} is not a failure: {a:?}");
        for b in &marks[i + 1..] {
            assert_ne!(a, b);
        }
    }
    assert_ne!(cancelled.digest(), nominal.run(&circuit).unwrap().digest());

    // An accepted component change only on its base revision: a cancelled run is never adopted,
    // a passed one is, and not once the base has moved on.
    let swept = experiment(&rc(BASE_OHMS));
    let base = rc(BASE_OHMS);
    let stopped = swept.run_cancellable(&base, &|t| t >= 500_000).unwrap();
    assert_eq!(swept.adopt(&base, &stopped, 1), Err(Refusal::NotPassed(1)));
    let full = swept.run(&base).unwrap();
    assert!(swept.adopt(&base, &full, 1).is_ok());
    let mut moved = base.clone();
    moved.revision = 2;
    assert!(matches!(
        swept.adopt(&moved, &full, 1),
        Err(Refusal::Stale { .. })
    ));
}

#[test]
fn zz_debug_step_limits() {
    let circuit = rc(BASE_OHMS);
    for limit in [10, 15, 20, 30, 50] {
        let mut e = experiment(&circuit);
        e.limits.steps = limit;
        let results = e.run(&circuit).unwrap();
        for run in &results.runs {
            eprintln!(
                "DEBUG limit {limit} stop {:?} steps {} end {:?} simulated {} verdicts {:?}",
                run.stop, run.budget.steps, run.end_ns(), run.budget.simulated_ns, run.verdicts
            );
        }
    }
}
