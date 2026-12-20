//! Release studies for the four numerical workloads in Performance.
//! Only this crate's unit-test build contains the probes. All observations
//! are local to the calling solver thread. Checkpoints and tolerances are
//! identical on the uninstrumented path.

use crate::{
    Crossing, Element, Group, Model, Monitor, groups,
    motor::{Boundary, Drive, Wiring},
};
use serde::Serialize;
use std::cell::RefCell;

#[derive(Default, Debug, PartialEq, Serialize)]
struct Counts {
    iterations: u64,
    rejected_steps: u64,
    crossings: usize,
    // Retain the controller grid, including a step carried across polls.
    accepted_ends_ns: Vec<u64>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Counts>> = const { RefCell::new(None) };
}

pub(super) fn iteration() {
    ACTIVE.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.iterations += 1;
        }
    });
}

pub(super) fn rejected() {
    ACTIVE.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.rejected_steps += 1;
        }
    });
}

pub(super) fn accepted(at_ns: u64) {
    ACTIVE.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.accepted_ends_ns.push(at_ns);
        }
    });
}

pub(super) fn crossings(how_many: usize) {
    ACTIVE.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.crossings += how_many;
        }
    });
}

#[derive(Default, Debug, PartialEq, Serialize)]
struct Study {
    max_unknowns: usize,
    max_elements: usize,
    max_retained_bytes: usize,
    max_residual: f64,
    residual_unit: &'static str,
    max_error: f64,
    error_unit: &'static str,
    dc_checks: usize,
    simulated_ns: u64,
    edges_ns: Vec<u64>,
    checkpoints: Vec<u64>,
}

impl Study {
    fn record(&mut self, g: &Group, residual: f64, error: f64) {
        assert!(residual.is_finite() && error.is_finite());
        self.max_unknowns = self.max_unknowns.max(g.unknowns());
        self.max_elements = self.max_elements.max(g.state.models.len());
        self.max_retained_bytes = self.max_retained_bytes.max(g.retained_bytes());
        self.max_residual = self.max_residual.max(residual.abs());
        self.max_error = self.max_error.max(error.abs());
        self.simulated_ns = g.time_ns();
        self.checkpoints.push(g.fingerprint());
    }
}

fn observe(f: impl FnOnce() -> Study, enabled: bool) -> (Study, Option<Counts>, u64, u64) {
    use lince_wire::time::{real_ns, thread_cpu_ns};
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.take();
        }
    }
    let _clear = Reset;
    ACTIVE.set(enabled.then(|| Counts {
        accepted_ends_ns: Vec::with_capacity(4096),
        ..Default::default()
    }));
    let wall = real_ns();
    let cpu = thread_cpu_ns();
    let record = f();
    let cpu = thread_cpu_ns() - cpu;
    let wall = real_ns() - wall;
    (record, ACTIVE.take(), wall, cpu)
}

fn trials(name: &str, f: fn() -> Study) {
    let mut previous = None;
    for pair in 0..5 {
        let mut first = None;
        for enabled in [pair % 2 == 0, pair % 2 == 1] {
            let (record, counters, wall, cpu) = observe(f, enabled);
            assert!(wall > 0 && cpu > 0 && record.max_retained_bytes > 0);
            if let Some(other) = first.as_ref() {
                assert_eq!(&record, other, "counters altered the result");
            }
            if let Some(counts) = &counters {
                assert!(counts.iterations > 0);
                assert_eq!(counts.crossings, record.edges_ns.len());
                if record.simulated_ns > 0 {
                    assert!(!counts.accepted_ends_ns.is_empty());
                }
                if let Some(before) = previous.as_ref() {
                    assert_eq!(counts, before, "step sequence or solver effort changed");
                }
            }
            let seconds = record.simulated_ns as f64 / 1e9;
            let sample = serde_json::json!({
                "workload":"ailuros.study", "study":name, "pair":pair,
                "instrumented":enabled, "wall_ns":wall, "cpu_ns":cpu,
                "dc_per_wall_s":(record.dc_checks > 0).then(|| record.dc_checks as f64 * 1e9 / wall as f64),
                "cpu_s_per_sim_s":(seconds > 0.).then(|| cpu as f64 / 1e9 / seconds),
                "sim_s_per_wall_s":(seconds > 0.).then(|| seconds * 1e9 / wall as f64),
                "accepted_steps":counters.as_ref().map(|c| c.accepted_ends_ns.len()),
                "controller":counters, "study_result":record,
            });
            println!("AILUROS_STUDY {sample}");
            if enabled {
                previous = counters;
            }
            first = Some(record);
        }
    }
}

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}

fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}

fn track(above: f64, below: f64, meter: Option<f64>, capacitor: bool) -> Group {
    let mut parts = vec![
        element(0, 1, 0, Model::Voltage { volts: 5. }),
        element(1, 1, 2, r(above)),
        element(2, 2, 0, r(below)),
    ];
    if let Some(load) = meter {
        parts.push(element(3, 2, 0, r(load)));
    }
    if capacitor {
        parts.push(element(
            4,
            2,
            0,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 2.,
            },
        ));
    }
    groups(91, 1, &parts, &[0]).unwrap().remove(0)
}

fn dc() -> Study {
    let mut out = Study {
        residual_unit: "A",
        error_unit: "V",
        ..Default::default()
    };
    for percent in 1..=100 {
        let (above, below) = if percent == 100 {
            (1000., 1000.)
        } else {
            (f64::from(100 - percent) * 100., f64::from(percent) * 100.)
        };
        for meter in [
            None,
            Some(1000.),
            Some(4700.),
            Some(10_000.),
            Some(100_000.),
        ] {
            let g = track(above, below, meter, false);
            let lower = meter.map_or(below, |m| below * m / (below + m));
            let amps = 5. / (above + lower);
            let error = g.volts(2).unwrap() - amps * lower;
            let residual =
                g.amps(1).unwrap() - g.amps(2).unwrap() - meter.map_or(0., |_| g.amps(3).unwrap());
            assert!(error.abs() <= 1e-3 && residual.abs() <= 1e-6);
            assert!((g.amps(0).unwrap() + amps).abs() <= 1e-6);
            out.record(&g, residual, error);
            out.dc_checks += 1;
        }
    }
    assert_eq!(out.dc_checks, 500);
    out
}

fn capacitor(frame: u64) -> Study {
    let mut out = Study {
        residual_unit: "A",
        error_unit: "V",
        ..Default::default()
    };
    let mut g = track(5000., 5000., Some(10_000.), true);
    g.advance_to(10_000_000).unwrap();
    g.edit_batch(g.revision(), &[(1, r(2500.)), (2, r(7500.))])
        .unwrap();
    assert!((g.volts(2).unwrap() - 2.).abs() < 1e-9);
    for at in [10_500_000, 11_000_000, 12_000_000, 20_000_000] {
        while g.time_ns() + frame < at {
            g.advance_to(g.time_ns() + frame).unwrap();
        }
        g.advance_to(at).unwrap();
        let seconds = (at - 10_000_000) as f64 * 1e-9;
        let expected = (60. - 22. * (-seconds / (0.03 / 19.)).exp()) / 19.;
        let residual =
            g.amps(1).unwrap() - g.amps(2).unwrap() - g.amps(3).unwrap() - g.amps(4).unwrap();
        out.record(&g, residual, g.volts(2).unwrap() - expected);
    }
    assert!(out.max_error <= 1e-3 && out.max_residual <= 1e-6, "{out:?}");
    out
}

fn lamp() -> Study {
    let mut out = Study {
        residual_unit: "A",
        error_unit: "s",
        ..Default::default()
    };
    let resistance = 72_134.752;
    let half = resistance * 10e-6 * 2_f64.ln();
    let parts = [
        element(0, 1, 0, Model::Voltage { volts: 5. }),
        element(1, 1, 2, r(resistance)),
        element(
            2,
            2,
            0,
            Model::Capacitor {
                farads: 10e-6,
                initial_volts: 5. / 3.,
            },
        ),
        element(3, 1, 3, r(300.)),
        element(
            4,
            3,
            0,
            Model::Diode {
                saturation_amps: 0.01 / (20_f64.exp() - 1.),
                thermal_volts: 0.10,
            },
        ),
    ];
    let mut g = groups(13, 1, &parts, &[0]).unwrap().remove(0);
    let mut previous = 0;
    for n in 1..=20 {
        let crossing = if n % 2 == 1 {
            Crossing::Rising
        } else {
            Crossing::Falling
        };
        let monitors = [Monitor::rising(2, 10. / 3.), Monitor::falling(2, 5. / 3.)];
        let a = g
            .advance_edges(previous + 1_500_000_000, &monitors)
            .unwrap();
        assert_eq!(g.last_fired().len(), 1);
        assert_eq!(g.last_fired()[0].edge, crossing);
        let at = a.reached_ns;
        assert!(((at - previous) as f64 * 1e-9 - half).abs() <= 1e-3);
        out.edges_ns.push(at);
        out.record(
            &g,
            g.amps(1).unwrap() - g.amps(2).unwrap(),
            at as f64 * 1e-9 - f64::from(n) * half,
        );
        previous = at;
        g.edit(
            g.revision(),
            0,
            Model::Voltage {
                volts: if n % 2 == 1 { 0. } else { 5. },
            },
        )
        .unwrap();
    }
    assert!(out.max_error <= 2e-3 && out.max_residual <= 1e-6, "{out:?}");
    out
}

fn drive() -> Study {
    let mut out = Study {
        residual_unit: "W",
        error_unit: "V",
        ..Default::default()
    };
    let mut stand = Drive::default()
        .on_stand(
            Wiring::bench(),
            Boundary::ImposedSpeed {
                radians_per_s: 100.,
            },
        )
        .unwrap();
    for (speed, rail, amps, power, work) in [(100., 4.7, 1.5, 7.5, 3.), (50., 4.6, 2., 10., 2.)] {
        if speed == 50. {
            stand.set_speed(speed).unwrap();
        }
        let reading = stand.reading().unwrap();
        assert!((reading.source_watts - power).abs() <= 1e-3);
        assert!((reading.mechanical_watts - work).abs() <= 1e-3);
        assert!((reading.amps - amps).abs() <= 1e-3);
        out.record(
            stand.group(),
            reading.residual_watts,
            reading.rail_volts - rail,
        );
        out.dc_checks += 1;
    }
    assert!(out.max_error <= 1e-3 && out.max_residual <= 1e-3, "{out:?}");
    out
}

#[test]
fn drawing_more_often_does_not_choose_a_different_integration_grid() {
    let (direct, grid, ..) = observe(|| capacitor(20_000_000), true);
    let (framed, other, ..) = observe(|| capacitor(37_000), true);
    let (grid, other) = (grid.unwrap(), other.unwrap());
    assert_eq!(direct.checkpoints, framed.checkpoints);
    assert_eq!(grid.accepted_ends_ns, other.accepted_ends_ns);
    assert_eq!(grid.rejected_steps, other.rejected_steps);
    assert!(!grid.accepted_ends_ns.is_empty());
}

#[test]
fn retained_heap_includes_interpolated_step_and_monitor_buffers() {
    let mut g = track(5000., 5000., Some(10_000.), true);
    g.edit_batch(g.revision(), &[(1, r(2500.)), (2, r(7500.))])
        .unwrap();
    g.advance_edges(101, &[Monitor::rising(2, 3.)]).unwrap();
    let pending = g.state.pending.take().expect("observation inside a step");
    let base = g.retained_bytes();
    g.state.pending = Some(pending);
    assert!(
        g.retained_bytes() >= base + g.unknowns() * 2 * size_of::<f64>() + size_of::<Monitor>()
    );
}

#[test]
#[ignore = "isolated release evidence from the performance runner"]
fn performance_studies() {
    trials("knob_sweep", dc);
    trials("knob_step", || capacitor(20_000_000));
    trials("blink_circuit", lamp);
    trials("drive_rail", drive);
}
