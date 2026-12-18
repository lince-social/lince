//! The potentiometer Record: 500 static comparisons against an independent reference, the three
//! published table rows, and the charged-capacitor step a table of DC readings cannot pass.
//!
//! Nodes are VIN = 1, SENSE = 2 and RET = 0. Element 0 is the ideal 5 V source, 1 the track
//! above the wiper, 2 the track below it, 3 the meter and 4 the capacitor. Positive supply
//! current is the current the source delivers, so a solver report defined into the source's
//! positive terminal is reversed.

use lince_network_solver::{Element, Group, Model, Monitor, groups, transition::StateMap};

const VIN: u64 = 1;
const SENSE: u64 = 2;
const RET: u64 = 0;
const SUPPLY: u64 = 0;
const UPPER: u64 = 1;
const LOWER: u64 = 2;
const METER: u64 = 3;
const STORAGE: u64 = 4;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}
fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

/// VIN–SENSE–RET with `above` ohms above the wiper and `below` ohms under it, driven by an
/// ideal 5 V source, optionally loaded by one meter between SENSE and RET.
fn track(above: f64, below: f64, meter: Option<f64>) -> Group {
    let mut parts = vec![
        element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
        element(UPPER, VIN, SENSE, r(above)),
        element(LOWER, SENSE, RET, r(below)),
    ];
    if let Some(ohms) = meter {
        parts.push(element(METER, SENSE, RET, r(ohms)));
    }
    groups(91, 1, &parts, &[RET]).unwrap().remove(0)
}

/// The independent reference: `D = B` for an ideal probe or `D = B·L/(B+L)` for a meter of `L`
/// ohms, then `I = 5/(A+D)` and `V = I·D`. Returns the wiper volts and the supply amps.
fn reference(above: f64, below: f64, meter: Option<f64>) -> (f64, f64) {
    let d = match meter {
        Some(load) => below * load / (below + load),
        None => below,
    };
    let amps = 5. / (above + d);
    (amps * d, amps)
}

#[test]
fn knob_sweep() {
    // The 99 integer percentages on a 10 kΩ track, then the fixed divider with A = B = 1000 Ω.
    let mut networks: Vec<(String, f64, f64)> = (1..=99)
        .map(|percent| {
            let p = f64::from(percent) / 100.;
            (
                format!("10 kΩ track at {percent} %"),
                (1. - p) * 10_000.,
                p * 10_000.,
            )
        })
        .collect();
    networks.push((String::from("fixed divider 1 kΩ / 1 kΩ"), 1000., 1000.));
    assert_eq!(networks.len(), 100);

    let loads = [
        None,
        Some(1000.),
        Some(4700.),
        Some(10_000.),
        Some(100_000.),
    ];
    let mut comparisons = 0;
    // Every mismatch is recorded with its input, not only the first.
    let mut mismatches: Vec<String> = Vec::new();
    for (name, above, below) in &networks {
        for load in loads {
            comparisons += 1;
            let g = track(*above, *below, load);
            let (expected_volts, expected_amps) = reference(*above, *below, load);
            let volts = g.volts(SENSE).unwrap();
            let delivered = -g.amps(SUPPLY).unwrap();
            // The current entering the wiper equals the combined return currents.
            let through_meter = if load.is_some() {
                g.amps(METER).unwrap()
            } else {
                0.
            };
            let returned = g.amps(LOWER).unwrap() + through_meter;
            let balance = g.amps(UPPER).unwrap() - returned;
            let failure = if (volts - expected_volts).abs() > 1e-3 {
                Some(format!("{volts} V against {expected_volts} V"))
            } else if (delivered - expected_amps).abs() > 1e-6 {
                Some(format!("{delivered} A against {expected_amps} A"))
            } else if balance.abs() > 1e-6 {
                Some(format!("{balance} A unaccounted at the wiper"))
            } else {
                None
            };
            if let Some(why) = failure {
                let probe = load.map_or(String::from("ideal probe"), |l| format!("{l} Ω meter"));
                mismatches.push(format!(
                    "{name}, A = {above} Ω, B = {below} Ω, {probe}: {why}"
                ));
            }
        }
    }
    assert_eq!(comparisons, 500);
    assert!(
        mismatches.is_empty(),
        "{} of 500 comparisons failed:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn published_table_rows_at_25_50_and_75_percent() {
    // position, ideal volts, loaded volts, loaded supply amps
    let rows = [
        (25_u32, 1.250_000, 1.052_632, 0.000_526_316),
        (50, 2.500_000, 2.000_000, 0.000_600_000),
        (75, 3.750_000, 3.157_895, 0.000_736_842),
    ];
    for (percent, ideal, loaded, supply) in rows {
        let p = f64::from(percent) / 100.;
        let (above, below) = ((1. - p) * 10_000., p * 10_000.);
        // The admitted interval excludes the endpoints: 10 kΩ splits 7.5/2.5 at 25 %.
        close(above + below, 10_000., 1e-9);
        let unloaded = track(above, below, None);
        close(unloaded.volts(SENSE).unwrap(), ideal, 1e-3);
        let metered = track(above, below, Some(10_000.));
        close(metered.volts(SENSE).unwrap(), loaded, 1e-3);
        close(-metered.amps(SUPPLY).unwrap(), supply, 1e-6);
        // Its own presence pulls the reading down; detaching it recovers the ideal value.
        assert!(metered.volts(SENSE).unwrap() < unloaded.volts(SENSE).unwrap());
    }
}

#[test]
fn knob_step() {
    // 50 % on a 10 kΩ track, a 10 kΩ meter and 1 µF from SENSE to RET, in DC equilibrium.
    let parts = [
        element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
        element(UPPER, VIN, SENSE, r(5000.)),
        element(LOWER, SENSE, RET, r(5000.)),
        element(METER, SENSE, RET, r(10_000.)),
        element(
            STORAGE,
            SENSE,
            RET,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 2.,
            },
        ),
    ];
    let mut g = groups(91, 1, &parts, &[RET]).unwrap().remove(0);
    close(g.volts(SENSE).unwrap(), 2., 1e-9);
    assert!(g.quiescent());

    // Hold until 10 ms of simulated time, then step to 75 % at that exact instant.
    g.advance_to(10_000_000).unwrap();
    close(g.volts(SENSE).unwrap(), 2., 1e-9);
    g.edit_batch(g.revision(), &[(UPPER, r(2500.)), (LOWER, r(7500.))])
        .unwrap();
    // The capacitor voltage is continuous across the event.
    close(g.volts(SENSE).unwrap(), 2., 1e-9);

    let settled = 60. / 19.;
    let seen = 30_000. / 19.; // 2.5 kΩ ∥ 7.5 kΩ ∥ 10 kΩ
    close(seen, 1. / (1. / 2500. + 1. / 7500. + 1. / 10_000.), 1e-9);
    let tau = seen * 1e-6; // 0.03/19 s
    close(tau, 0.03 / 19., 1e-15);
    close(g.dc_across(SENSE).unwrap().unwrap(), settled, 1e-9);
    // V(t) = 60/19 − (22/19) exp(−t / (0.03/19)).
    let expected = |seconds: f64| settled - (22. / 19.) * (-seconds / tau).exp();
    close(expected(0.), 2., 1e-12);

    let at_event = g.get_state();
    g.advance_to(10_500_000).unwrap();
    let midway = g.get_state();
    close(g.volts(SENSE).unwrap(), expected(0.0005), 1e-3);
    g.advance_to(11_000_000).unwrap();
    close(g.volts(SENSE).unwrap(), 2.543_262, 1e-3);
    close(g.volts(SENSE).unwrap(), expected(0.001), 1e-3);
    let at_eleven = g.get_state();

    // Save a checkpoint midway through the rise, restore and replay.
    g.set_state(&midway).unwrap();
    assert_eq!(g.fingerprint(), midway.fingerprint());
    g.advance_to(11_000_000).unwrap();
    assert_eq!(g.get_state(), at_eleven);

    // Samples and events in the order they happen: the rise through 2.5 V is an event, each
    // display tick a sample. `None` marks the event.
    let watch = [Monitor::rising(SENSE, 2.5)];
    let record = |g: &mut Group, ticks: &[u64]| -> Vec<(u64, Option<f64>)> {
        let mut seen = Vec::new();
        for &at in ticks {
            while g.advance_edges(at, &watch).unwrap().crossing.is_some() {
                seen.push((g.time_ns(), None));
            }
            seen.push((at, Some(g.volts(SENSE).unwrap())));
        }
        seen
    };
    // 60/19 − (22/19)·exp(−t/τ) = 2.5 at t = τ·ln(22/12.5).
    let crossing = 10_000_000. + tau * (22. / 12.5_f64).ln() * 1e9;

    // Save a checkpoint midway through the rise, restore, and replay the second half.
    g.set_state(&at_event).unwrap();
    let first_half = record(&mut g, &[10_500_000]);
    let saved = g.get_state();
    let second_half = record(&mut g, &[11_000_000]);
    g.set_state(&saved).unwrap();
    assert_eq!(record(&mut g, &[11_000_000]), second_half);
    let events: Vec<u64> = second_half
        .iter()
        .filter(|(_, v)| v.is_none())
        .map(|&(at, _)| at)
        .collect();
    assert_eq!(events.len(), 1, "{second_half:?}");
    close(events[0] as f64, crossing, 1_000.);
    assert_eq!(second_half.last().unwrap().0, 11_000_000);
    assert!(
        first_half.iter().all(|(_, v)| v.is_some()),
        "no event before 10.5 ms"
    );

    // A different display rate: the same event at the same nanosecond, in the same place among
    // the samples, and the same readings where the two rates share an instant.
    let fine_ticks = [
        10_100_000, 10_300_000, 10_500_000, 10_600_000, 10_700_000, 10_900_000, 11_000_000,
    ];
    g.set_state(&at_event).unwrap();
    let fine = record(&mut g, &fine_ticks);
    let coarse: Vec<_> = first_half.iter().chain(&second_half).copied().collect();
    for &(at, volts) in fine.iter().chain(&coarse) {
        if let Some(volts) = volts {
            close(volts, expected((at - 10_000_000) as f64 * 1e-9), 1e-3);
        }
    }
    let order = |seen: &[(u64, Option<f64>)]| -> Vec<u64> {
        seen.iter()
            .filter(|(at, v)| v.is_none() || [10_500_000, 11_000_000].contains(at))
            .map(|&(at, _)| at)
            .collect()
    };
    assert_eq!(order(&fine), order(&coarse));
    assert_eq!(order(&coarse), [10_500_000, events[0], 11_000_000]);
    let at = |seen: &[(u64, Option<f64>)], t: u64| {
        seen.iter()
            .find(|&&(at, v)| at == t && v.is_some())
            .unwrap()
            .1
            .unwrap()
            .to_bits()
    };
    for t in [10_500_000, 11_000_000] {
        assert_eq!(at(&fine, t), at(&coarse, t), "{t} ns");
    }

    // Reject a checkpoint whose model digest differs.
    let map = StateMap {
        name: String::from("knob/1"),
        at_ns: 10_500_000,
        digest: midway.fingerprint(),
        checkpoint: midway.clone(),
    };
    assert!(!map.reject_stale(midway.fingerprint()));
    assert!(map.reject_stale(at_eleven.fingerprint()));
    assert!(map.reject_stale(track(2500., 7500., Some(10_000.)).fingerprint()));
}
