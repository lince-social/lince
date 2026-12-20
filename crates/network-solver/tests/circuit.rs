use lince_network_solver::{Advance, Crossing, Element, Error, Group, Model, Threshold, groups};

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}
fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}
fn supply() -> Element {
    element(0, 1, 0, Model::Voltage { volts: 5. })
}
fn circuit(parts: &[Element]) -> Group {
    groups(71, 1, parts, &[0]).unwrap().remove(0)
}
fn rc() -> Group {
    circuit(&[
        supply(),
        element(1, 1, 2, r(1000.)),
        element(
            2,
            2,
            0,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        ),
    ])
}
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

#[test]
fn divider_and_open_return() {
    let mut g = circuit(&[
        supply(),
        element(1, 1, 2, r(1000.)),
        element(2, 2, 0, r(1000.)),
    ]);
    close(g.volts(2).unwrap(), 2.5, 1e-10);
    close(g.amps(0).unwrap(), -0.0025, 1e-12);
    assert!(g.quiescent());
    assert_eq!(g.advance_to(60_000_000_000).unwrap().steps, 0);
    let open = circuit(&[supply(), element(1, 1, 2, r(1000.))]);
    close(open.amps(0).unwrap(), 0., 1e-12);
    close(open.volts(2).unwrap(), 5., 1e-10);
    assert!(matches!(
        groups(71, 1, &[element(1, 1, 2, r(1000.))], &[]),
        Err(Error::MissingReference(1))
    ));
    assert!(matches!(
        groups(
            71,
            1,
            &[supply(), element(1, 1, 0, Model::Voltage { volts: 3. })],
            &[0]
        ),
        Err(Error::Singular)
    ));
}

#[test]
fn an_rc_step_bound_survives_a_checkpoint_and_is_independent_of_paint_times() {
    let mut group = rc();
    let default = group.fingerprint();
    assert_eq!(group.limit_step_ns(0), Err(Error::TimeResolution));
    assert_eq!(group.fingerprint(), default);
    group.limit_step_ns(10_000).unwrap();
    assert_ne!(group.fingerprint(), default);
    let start = group.get_state();
    let result = group.advance_to(1_000_000).unwrap();
    assert!(result.steps >= 100);
    let end = group.fingerprint();
    assert_eq!(group.limit_step_ns(100), Err(Error::IncompatibleState));
    assert_eq!(group.fingerprint(), end);
    let mut replay = rc();
    replay.set_state(&start).unwrap();
    for t in [539, 333_333, 700_000, 1_000_000] {
        replay.advance_to(t).unwrap();
    }
    assert_eq!(replay.fingerprint(), end);
    close(replay.volts(2).unwrap(), 5. * (1. - (-1_f64).exp()), 0.00005);
}

#[test]
fn b54_rc_charge_discharge_crossing_and_replay() {
    let mut g = rc();
    let initial = g.get_state();
    let event = g
        .advance(
            1,
            1_000_000,
            Some(Threshold {
                node: 2,
                volts: 2.5,
            }),
            || false,
        )
        .unwrap();
    assert_eq!(event.crossing, Some(Crossing::Rising));
    close(event.reached_ns as f64, 1e6 * 2_f64.ln(), 200.);
    g.set_state(&initial).unwrap();
    for t in [1_000_000, 5_000_000] {
        g.advance_to(t).unwrap();
        close(
            g.volts(2).unwrap(),
            5. * (1. - (-(t as f64) / 1e6).exp()),
            0.0005,
        );
    }
    let saved = g.get_state();
    g.edit(1, 1, r(2000.)).unwrap();
    g.edit(2, 0, Model::Voltage { volts: 0. }).unwrap();
    let expected = g.volts(2).unwrap() * (-1_f64).exp();
    g.advance_to(7_000_000).unwrap();
    close(g.volts(2).unwrap(), expected, 0.0005);
    g.set_state(&saved).unwrap();
    assert_eq!(saved.fingerprint(), g.get_state().fingerprint());
    g.advance_to(100_000_000).unwrap();
    let replay = g.get_state();
    assert!(g.quiescent());
    g.set_state(&saved).unwrap();
    g.advance_to(100_000_000).unwrap();
    assert_eq!(replay, g.get_state());
}

#[test]
fn cancel_and_revision_fail_atomically() {
    let mut g = rc();
    let state = g.get_state();
    let count = std::cell::Cell::new(0);
    assert_eq!(
        g.advance(1, 5_000_000, None, || {
            count.set(count.get() + 1);
            count.get() == 4
        }),
        Err(Error::Cancelled)
    );
    assert_eq!(g.get_state(), state);
    g.edit(1, 1, r(800.)).unwrap();
    assert_eq!(g.advance(1, 100, None, || false), Err(Error::Stale));
    assert_eq!(g.edit(2, 1, r(-1.)), Err(Error::InvalidModel));
    assert_eq!(g.revision(), 2);
}

#[test]
fn sparse_ladder_and_distinct_occurrences() {
    let mut ladder = vec![supply()];
    for i in 1..=80 {
        ladder.push(element(i, i, if i == 80 { 0 } else { i + 1 }, r(1.)));
    }
    ladder.push(element(90, 100, 101, Model::Voltage { volts: 3. }));
    let groups = groups(71, 1, &ladder, &[0, 101]).unwrap();
    assert_eq!(groups.len(), 2);
    assert!(groups[0].unknowns() > 64);
    close(groups[0].volts(41).unwrap(), 2.5, 1e-10);
    close(groups[1].volts(100).unwrap(), 3., 1e-10);
}

#[test]
fn inductor_and_switch() {
    let mut g = circuit(&[
        supply(),
        element(
            1,
            1,
            2,
            Model::Switch {
                closed: true,
                on_ohms: 10.,
                off_ohms: 1000.,
            },
        ),
        element(
            2,
            2,
            0,
            Model::Inductor {
                henries: 0.01,
                initial_amps: 0.,
            },
        ),
    ]);
    g.advance_to(1_000_000).unwrap();
    let i = g.amps(2).unwrap();
    close(i, 0.5 * (1. - (-1_f64).exp()), 0.0001);
    g.edit(
        1,
        1,
        Model::Switch {
            closed: false,
            on_ohms: 10.,
            off_ohms: 1000.,
        },
    )
    .unwrap();
    close(g.amps(2).unwrap(), i, 1e-12);
    g.advance_to(2_000_000).unwrap();
    close(g.amps(2).unwrap(), 0.005, 1e-8);
}

#[test]
fn current_driven_diode() {
    let current = 0.001;
    let saturation = 1e-12;
    let thermal = 0.025;
    let mut g = circuit(&[
        element(0, 0, 1, Model::Current { amps: current }),
        element(
            1,
            1,
            0,
            Model::Diode {
                saturation_amps: saturation,
                thermal_volts: thermal,
            },
        ),
    ]);
    close(
        g.volts(1).unwrap(),
        thermal * (current / saturation).ln_1p(),
        1e-8,
    );
    close(g.amps(1).unwrap(), current, 1e-10);
    assert_eq!(
        g.advance_to(100).unwrap(),
        Advance {
            reached_ns: 100,
            steps: 0,
            crossing: None
        }
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run alone in release mode for the per-group B54 resource evidence"]
fn b54_resources() {
    fn thread_cpu_ns() -> u64 {
        std::fs::read_to_string("/proc/thread-self/schedstat")
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
    let mut g = rc();
    let saved = g.get_state();
    let mut cpu = 0;
    let mut latency = 0;
    for _ in 0..100 {
        g.set_state(&saved).unwrap();
        let start = thread_cpu_ns();
        g.advance_to(1_000_000).unwrap();
        cpu += thread_cpu_ns() - start;
        let start = std::time::Instant::now();
        g.edit(1, 1, r(2000.)).unwrap();
        latency += start.elapsed().as_nanos();
    }
    println!(
        "RC unknowns {} retained heap bytes {} mean thread CPU ns/simulated ms {} mean edit latency ns {}",
        g.unknowns(),
        g.retained_bytes(),
        cpu / 100,
        latency / 100
    );
}
