//! The blinking lamp as a circuit: an inverting Schmitt trigger whose feedback through R1 and
//! C1 makes the oscillation, with R2 and an exponential LED on the output. No timer drives it.
//!
//! Nodes: Q = 1 is the trigger output — the 5 V rail while high and RET while low — SENSE = 2
//! is the capacitor, ANODE = 3 the LED anode and RET = 0 the return. The driver is explicit: it
//! is the only high-side path, so its delivered current *is* the battery demand, counted once,
//! and it includes R1's current beside the LED's.

use lince_network_solver::{Crossing, Element, Group, Model, Monitor, groups};

const Q: u64 = 1;
const SENSE: u64 = 2;
const ANODE: u64 = 3;
const RET: u64 = 0;
const DRIVER: u64 = 0;
const R1: u64 = 1;
const C1: u64 = 2;
const R2: u64 = 3;
const LED: u64 = 4;

/// Switch Q low on the rising crossing of 10/3 V.
const UPPER_THRESHOLD: f64 = 10. / 3.;
/// Switch Q high on the falling crossing of 5/3 V.
const LOWER_THRESHOLD: f64 = 5. / 3.;
const RAIL: f64 = 5.;
const NOMINAL_R1: f64 = 72_134.752;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

fn lamp(r1_ohms: f64) -> Group {
    let parts = [
        Element {
            id: DRIVER,
            a: Q,
            b: RET,
            model: Model::Voltage { volts: RAIL },
        },
        Element {
            id: R1,
            a: Q,
            b: SENSE,
            model: Model::Resistor { ohms: r1_ohms },
        },
        Element {
            id: C1,
            a: SENSE,
            b: RET,
            model: Model::Capacitor {
                farads: 10e-6,
                initial_volts: LOWER_THRESHOLD,
            },
        },
        Element {
            id: R2,
            a: Q,
            b: ANODE,
            model: Model::Resistor { ohms: 300. },
        },
        Element {
            id: LED,
            a: ANODE,
            b: RET,
            model: Model::Diode {
                saturation_amps: 0.01 / (20_f64.exp() - 1.),
                thermal_volts: 0.10,
            },
        },
    ];
    groups(13, 1, &parts, &[RET]).unwrap().remove(0)
}

/// Run `count` successive trigger edges, returning each edge instant in ns and the drive state
/// after it. Both thresholds stay armed over every proposal: the declared direction rejects the
/// crossing of the level the run has just left, and the monitor is rebuilt after each accepted
/// edge because a fired monitor is consumed.
fn edges(g: &mut Group, count: usize, horizon_ns: u64) -> Vec<(u64, bool)> {
    let mut marks = Vec::new();
    let mut high = true;
    for _ in 0..count {
        let monitors = [
            Monitor::rising(SENSE, UPPER_THRESHOLD),
            Monitor::falling(SENSE, LOWER_THRESHOLD),
        ];
        let target = g.time_ns() + horizon_ns;
        let advance = g.advance_edges(target, &monitors).unwrap();
        let fired = g.last_fired().to_vec();
        assert_eq!(
            fired.len(),
            1,
            "one threshold at {} ns, not {fired:?}",
            advance.reached_ns
        );
        let expected = if high {
            (0, Crossing::Rising, UPPER_THRESHOLD)
        } else {
            (1, Crossing::Falling, LOWER_THRESHOLD)
        };
        assert_eq!(
            (fired[0].monitor, fired[0].edge, fired[0].volts),
            expected,
            "the wrong crossing direction was reported at {} ns",
            advance.reached_ns
        );
        assert_eq!(advance.reached_ns, fired[0].at_ns);
        high = !high;
        // Change the driver on the next microstep at that time; the capacitor voltage carries.
        let held = g.volts(SENSE).unwrap();
        g.edit(
            g.revision(),
            DRIVER,
            Model::Voltage {
                volts: if high { RAIL } else { 0. },
            },
        )
        .unwrap();
        close(g.volts(SENSE).unwrap(), held, 1e-9);
        marks.push((advance.reached_ns, high));
    }
    marks
}

/// Run `count` successive edges as a display at `frame_ns` per frame would: each proposal ends
/// at the next frame boundary, and a frame with no crossing simply moves on. The crossing is
/// still located by the solver, so the frame length decides only where proposals stop.
fn edges_framed(g: &mut Group, count: usize, frame_ns: u64) -> Vec<(u64, bool)> {
    let mut marks = Vec::new();
    let mut high = true;
    let mut frames = 0_u64;
    while marks.len() < count {
        let monitors = [
            Monitor::rising(SENSE, UPPER_THRESHOLD),
            Monitor::falling(SENSE, LOWER_THRESHOLD),
        ];
        let target = (g.time_ns() / frame_ns + 1) * frame_ns;
        let advance = g.advance_edges(target, &monitors).unwrap();
        frames += 1;
        assert!(frames < 1_000_000, "the run never reached {count} edges");
        let Some(fired) = g.last_fired().first().copied() else {
            assert_eq!(advance.reached_ns, target, "no crossing, so the frame ends");
            continue;
        };
        assert_eq!(g.last_fired().len(), 1);
        let expected = if high {
            (Crossing::Rising, UPPER_THRESHOLD)
        } else {
            (Crossing::Falling, LOWER_THRESHOLD)
        };
        assert_eq!((fired.edge, fired.volts), expected);
        high = !high;
        g.edit(
            g.revision(),
            DRIVER,
            Model::Voltage {
                volts: if high { RAIL } else { 0. },
            },
        )
        .unwrap();
        marks.push((advance.reached_ns, high));
    }
    marks
}

/// The readings of a high interval: 5 V at Q, about 2 V across the LED at 10 mA, 30 mW in R2, and
/// a battery demand that counts R1's current once beside the LED's.
fn check_high(g: &Group, r1_ohms: f64) {
    close(g.volts(Q).unwrap(), RAIL, 1e-9);
    close(g.volts(ANODE).unwrap(), 2., 1e-3);
    close(g.amps(LED).unwrap(), 0.010, 1e-6);
    close(g.amps(R2).unwrap(), 0.010, 1e-6);
    close(g.watts(R2).unwrap(), 0.030, 1e-4);
    let through_r1 = (RAIL - g.volts(SENSE).unwrap()) / r1_ohms;
    close(g.amps(R1).unwrap(), through_r1, 1e-9);
    close(-g.amps(DRIVER).unwrap(), through_r1 + 0.010, 1e-6);
}

/// Each interval within 1 ms of the analytic half-period, and the total within `total` seconds.
fn check_edges(marks: &[(u64, bool)], half: f64, total: f64) {
    let mut previous = 0;
    for (index, &(at_ns, on)) in marks.iter().enumerate() {
        let n = index + 1;
        // Starting high, the first edge turns the lamp off, the second on, and so on.
        assert_eq!(
            on,
            n.is_multiple_of(2),
            "edge {n} must alternate off and on"
        );
        close((at_ns - previous) as f64 * 1e-9, half, 1e-3);
        previous = at_ns;
    }
    close(previous as f64 * 1e-9, marks.len() as f64 * half, total);
}

#[test]
fn blink_circuit_edges_power_and_a_doubled_resistance() {
    // The separate analytic calculation: τ = R1·C1 and each half-cycle lasts τ·ln 2.
    let tau = NOMINAL_R1 * 10e-6;
    let half = tau * 2_f64.ln();
    close(half, 0.5, 1e-3);

    let mut g = lamp(NOMINAL_R1);
    // While high: 5 V at Q, 3 V across R2 and about 2 V across the LED at 10 mA.
    check_high(&g, NOMINAL_R1);

    let horizon = (3. * half * 1e9) as u64;
    let reference = edges(&mut g, 20, horizon);
    check_edges(&reference, half, 2e-3);
    // Twenty edges later the lamp is high again, with the same readings.
    assert!(reference.last().unwrap().1);
    check_high(&g, NOMINAL_R1);

    // A different display rate: the run stops at every frame of a 60 Hz display, and at every
    // frame of a 1 kHz one. The edges keep their order and their analytic intervals.
    for frame_ns in [16_666_667, 1_000_000] {
        let mut shown = lamp(NOMINAL_R1);
        let framed = edges_framed(&mut shown, 20, frame_ns);
        check_edges(&framed, half, 2e-3);
        let order = |marks: &[(u64, bool)]| marks.iter().map(|m| m.1).collect::<Vec<_>>();
        assert_eq!(order(&framed), order(&reference), "{frame_ns} ns frames");
        let worst = framed
            .iter()
            .zip(&reference)
            .map(|(a, b)| a.0.abs_diff(b.0))
            .max()
            .unwrap();
        // The solver's step, not the display, sets this: proposals as long as the reference's
        // let it take steps that lose about 33 µs per half-cycle, frame-long ones about 3 µs.
        // Both stay inside the 1 ms the Record allows each half-cycle.
        assert!(worst <= 1_000_000, "{frame_ns} ns frames moved an edge by {worst} ns");
        check_high(&shown, NOMINAL_R1);
    }

    // Halfway through a low interval the LED carries nothing.
    let mut low = lamp(NOMINAL_R1);
    edges(&mut low, 1, horizon);
    close(low.volts(Q).unwrap(), 0., 1e-9);
    close(low.amps(LED).unwrap(), 0., 1e-6);
    close(low.watts(R2).unwrap(), 0., 1e-4);
    low.advance_to(low.time_ns() + 100_000_000).unwrap();
    close(low.amps(LED).unwrap(), 0., 1e-6);
    close(low.amps(R2).unwrap(), 0., 1e-6);

    // Double R1 by editing the lamp's own resistor: the period becomes 2 s and the edge checks
    // repeat. A hard-coded animation would still blink at the old rate.
    let doubled = 2. * NOMINAL_R1;
    let slow_half = doubled * 10e-6 * 2_f64.ln();
    close(2. * slow_half, 2., 2e-3);
    let mut edited = lamp(NOMINAL_R1);
    edited
        .edit(edited.revision(), R1, Model::Resistor { ohms: doubled })
        .unwrap();
    close(edited.volts(SENSE).unwrap(), LOWER_THRESHOLD, 1e-9);
    let slow = edges(&mut edited, 20, (3. * slow_half * 1e9) as u64);
    check_edges(&slow, slow_half, 2e-3);
    close(slow[1].0 as f64 * 1e-9, 2., 2e-3);

    // Restore R1 on the same lamp: from the edge it is restored at, the original half-period
    // returns.
    edited
        .edit(edited.revision(), R1, Model::Resistor { ohms: NOMINAL_R1 })
        .unwrap();
    let restored_at = edited.time_ns();
    let restored: Vec<(u64, bool)> = edges(&mut edited, 4, horizon)
        .into_iter()
        .map(|(at_ns, on)| (at_ns - restored_at, on))
        .collect();
    check_edges(&restored, half, 2e-3);
    check_high(&edited, NOMINAL_R1);
}

#[test]
fn blink_drift_over_a_minute_and_after_doubling() {
    let half = NOMINAL_R1 * 10e-6 * 2_f64.ln();
    // 0.01 % of the nominal minute is the accumulated bound for this one-minute test.
    let minute_bound = 0.0001 * 60.;
    close(minute_bound, 0.006, 1e-12);
    // The tested horizon travels with the comparison: 120 edges of the uninterrupted reference
    // at the original resistance, then 60 edges after doubling it.
    for (ohms, count, period_half, deadline_ns) in [
        (NOMINAL_R1, 120_usize, half, 500_000_000_u64),
        (2. * NOMINAL_R1, 60, 2. * half, 1_000_000_000),
    ] {
        let mut g = lamp(ohms);
        let marks = edges(&mut g, count, (3. * period_half * 1e9) as u64);
        // Run through the last required edge even if it is slightly late.
        assert_eq!(marks.len(), count, "{count} edges at {ohms} Ω");
        let mut worst = 0_f64;
        let mut previous = 0_u64;
        let mut inside_the_minute = 0;
        for (index, &(at_ns, _)) in marks.iter().enumerate() {
            let n = index + 1;
            let seconds = at_ns as f64 * 1e-9;
            // Compared by index against the analytic half-period, signed error retained.
            let signed = seconds - n as f64 * period_half;
            worst = worst.max(signed.abs());
            // The error in each interval, not only the accumulated one.
            close((at_ns - previous) as f64 * 1e-9, period_half, 1e-3);
            // The tighter 2 ms limit still holds through edge 20.
            if n <= 20 {
                close(seconds, n as f64 * period_half, 2e-3);
            }
            // The rounded timer against its exact integer deadlines.
            close(
                seconds,
                (n as u64 * deadline_ns) as f64 * 1e-9,
                minute_bound,
            );
            // Changes inside the fixed minute are counted separately from the edge index.
            if at_ns <= 60_000_000_000 {
                inside_the_minute += 1;
            }
            previous = at_ns;
        }
        let accumulated = previous as f64 * 1e-9 - count as f64 * period_half;
        assert!(
            worst <= minute_bound,
            "maximum absolute error {worst} s at {ohms} Ω over {count} edges"
        );
        assert!(
            accumulated.abs() <= minute_bound,
            "accumulated error {accumulated} s at {ohms} Ω over {count} edges"
        );
        assert_eq!(inside_the_minute, count);
    }
}
