use lince_kernel::{Master, Stamp, Stepping, Value, What};
use lince_mixed_signal::{
    dialect::{EVALUATOR, NATIVE_DIALECT},
    *,
};
use lince_network_solver::{Element, Model};

fn fixture(drivers: Vec<Driver>, pullup: bool, cap: bool) -> BusModel {
    let mut elements = vec![Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 5. },
    }];
    if pullup {
        elements.push(Element {
            id: 2,
            a: 1,
            b: 2,
            model: Model::Resistor { ohms: 1000. },
        });
    }
    if cap {
        elements.push(Element {
            id: 3,
            a: 2,
            b: 0,
            model: Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        });
    }
    BusModel {
        authority: 120,
        revision: 1,
        elements,
        reference: 0,
        supply: 1,
        line: 2,
        low_volts: 1.5,
        high_volts: 2.5,
        drivers,
    }
}
fn driver(source: u32, stage: OutputStage, initial: Logic) -> Driver {
    Driver {
        source,
        stage,
        strength: Strength::Strong,
        on_ohms: 10.,
        off_ohms: 1e12,
        initial,
    }
}
fn circuit(model: BusModel) -> Circuit {
    Circuit::new(EVALUATOR, NATIVE_DIALECT, model).unwrap()
}
fn near(actual: f64, expected: f64, tol: f64) {
    assert!((actual - expected).abs() < tol, "{actual} vs {expected}");
}

#[test]
fn open_drain_pullup_and_release_from_kernel_master() {
    let c = circuit(fixture(
        vec![driver(12, OutputStage::OpenDrain, Logic::X)],
        true,
        false,
    ));
    let port = c.port_for(12).unwrap();
    let mut master = Master::new();
    let bus = master.add(Box::new(c));
    assert_eq!(
        master.domain(bus).unwrap().output(SENSE),
        Some(Logic::X.value())
    );
    assert_eq!(master.domain(bus).unwrap().output(VOLTS), None);
    for (command, sense, resolved, voltage) in [
        (Logic::Low, Logic::Low, Logic::Low, 5. * 10. / 1010.),
        (Logic::High, Logic::High, Logic::Z, 5.),
        (Logic::Z, Logic::High, Logic::Z, 5.),
    ] {
        master.set_input(bus, port, command.value()).unwrap();
        master.advance_to(master.now());
        let d = master.domain(bus).unwrap();
        assert_eq!(d.output(BUS), Some(resolved.value()));
        assert_eq!(d.output(SENSE), Some(sense.value()));
        near(d.output(VOLTS).unwrap().as_real().unwrap(), voltage, 1e-7);
        assert_eq!(d.next_due(), None);
    }
    assert!(master.connect((bus, SENSE), (bus, port)).is_err());
}

#[test]
fn contention_and_strength_have_independent_analog_checks() {
    let low = driver(8, OutputStage::PushPull, Logic::Low);
    let mut high = driver(2, OutputStage::PushPull, Logic::High);
    let c = circuit(fixture(vec![low.clone(), high.clone()], false, false));
    assert_eq!(c.output(BUS), Some(Logic::X.value()));
    assert_eq!(c.receiver(), Logic::X);
    near(c.voltage().unwrap(), 2.5, 1e-8);
    high.strength = Strength::Weak;
    high.on_ohms = 1000.;
    let c = circuit(fixture(vec![low, high], false, false));
    assert_eq!(c.output(BUS), Some(Logic::Low.value()));
    near(c.voltage().unwrap(), 5. * 10. / 1010., 1e-7);
}

#[test]
fn crossing_and_two_edges_share_one_order_and_restore() {
    let mut c = circuit(fixture(
        vec![
            driver(10, OutputStage::OpenDrain, Logic::Z),
            driver(3, OutputStage::OpenDrain, Logic::Z),
        ],
        true,
        true,
    ));
    let crossing = c.next_due().unwrap();
    // τ = 1 kΩ × 1 µF. The high threshold is half of the 5 V supply.
    near(crossing as f64, 1e6 * 2f64.ln(), 200.);
    c.schedule(crossing, 10, Logic::Low).unwrap();
    c.schedule(crossing, 3, Logic::Low).unwrap();
    let snapshot = c.get_state();
    c.advance_to(crossing);
    assert_eq!(c.now(), crossing);
    let trace: Vec<_> = c.trace().iter().map(|e| (e.stamp, e.what)).collect();
    assert_eq!(
        trace,
        [
            (
                Stamp::new(crossing, 0, 0),
                What::Input {
                    port: SENSE,
                    value: Logic::High.value()
                }
            ),
            (
                Stamp::new(crossing, 0, 3),
                What::Input {
                    port: c.port_for(3).unwrap(),
                    value: Logic::Low.value()
                }
            ),
            (
                Stamp::new(crossing, 0, 10),
                What::Input {
                    port: c.port_for(10).unwrap(),
                    value: Logic::Low.value()
                }
            ),
        ]
    );
    assert_eq!(c.receiver(), Logic::High);
    assert_eq!(c.resolved(), Logic::Low);
    let hash = c.state_hash();
    c.set_state(&snapshot).unwrap();
    c.advance_to(crossing);
    assert_eq!(c.state_hash(), hash);
    assert_eq!(
        c.trace()
            .iter()
            .map(|e| (e.stamp, e.what))
            .collect::<Vec<_>>(),
        trace
    );

    // Closed-form discharge into the two parallel 10 Ω drains against the
    // 1 kΩ pull-up. The Schmitt receiver retains high down to 1.5 V.
    let v0 = c.voltage().unwrap();
    let final_v = 5. * 5. / 1005.;
    let tau_ns = 1e3 * 1000. * 5. / 1005.;
    let expected = tau_ns * ((v0 - final_v) / (1.5 - final_v)).ln();
    let fall = c.next_due().unwrap();
    near((fall - crossing) as f64, expected, 10.);
    c.advance_to(fall);
    assert_eq!(c.receiver(), Logic::Low);
    assert_eq!(c.failure(), None);
}

#[test]
fn master_delivers_crossing_before_later_requested_time() {
    let c = circuit(fixture(
        vec![driver(3, OutputStage::OpenDrain, Logic::Z)],
        true,
        true,
    ));
    let expected = c.next_due().unwrap();
    let mut m = Master::new();
    let bus = m.add(Box::new(c));
    assert_eq!(m.next_due(), Some(expected));
    m.advance_to(expected - 1000);
    assert_eq!(
        m.domain(bus).unwrap().output(SENSE),
        Some(Logic::Low.value())
    );
    m.advance_to(expected + 1000);
    assert_eq!(
        m.domain(bus).unwrap().output(SENSE),
        Some(Logic::High.value())
    );
    assert_eq!(m.now(), m.domain(bus).unwrap().now());
    assert_eq!(
        m.domain(bus).unwrap().output(FAILED),
        Some(Value::Bool(false))
    );
}

#[test]
fn admission_and_snapshot_binding() {
    let model = fixture(
        vec![driver(1, OutputStage::OpenDrain, Logic::Z)],
        true,
        false,
    );
    assert!(matches!(
        Circuit::new("unknown", NATIVE_DIALECT, model.clone()),
        Err(Failure::Profile)
    ));
    let original = circuit(model.clone()).get_state();
    let mut other = model;
    other.high_volts = 3.;
    let mut c = circuit(other);
    assert!(c.set_state(&original).is_err());
    c.advance_to(123);
    assert_eq!(c.schedule(122, 1, Logic::Low), Err(Failure::Past));
    assert_eq!(
        c.schedule(123, 2, Logic::Low),
        Err(Failure::UnknownDriver(2))
    );
}

#[test]
fn reads_and_snapshot_midstep_leave_future_crossing_unchanged() {
    let model = fixture(
        vec![driver(5, OutputStage::OpenDrain, Logic::Z)],
        true,
        true,
    );
    let mut direct = circuit(model.clone());
    let mut observed = circuit(model);
    let crossing = direct.next_due().unwrap();
    direct.advance_to(crossing);
    for t in [2000, 13_000, 29_100, 31_007] {
        observed.advance_to(t);
    }
    let saved = observed.get_state();
    observed.advance_to(40000);
    observed.set_state(&saved).unwrap();
    assert_eq!(observed.next_due(), Some(crossing));
    observed.advance_to(crossing);
    assert_eq!(observed.state_hash(), direct.state_hash());
}

#[test]
fn failed_driver_candidate_rolls_back_and_parks() {
    let mut d = driver(7, OutputStage::OpenDrain, Logic::Z);
    d.on_ohms = f64::from_bits(1); // Its reciprocal cannot be stamped.
    let mut c = circuit(fixture(vec![d], true, false));
    let before = c.get_state();
    c.schedule(50, 7, Logic::Low).unwrap();
    c.advance_to(100);
    assert!(matches!(
        c.failure(),
        Some(Failure::Numeric {
            source: Some(7),
            ..
        })
    ));
    assert_eq!(c.now(), 0);
    assert_eq!(c.trace().written(), 0);
    assert_eq!(c.next_due(), None);
    assert_eq!(c.output(VOLTS), None);
    c.set_state(&before).unwrap();
    c.schedule(50, 7, Logic::High).unwrap();
    c.advance_to(100);
    assert_eq!(c.now(), 100);
    assert_eq!(c.receiver(), Logic::High);
}

#[test]
fn vcd_uses_the_kernel_stamps() {
    let mut c = circuit(fixture(
        vec![driver(9, OutputStage::OpenDrain, Logic::Z)],
        true,
        true,
    ));
    let crossing = c.next_due().unwrap();
    c.schedule(crossing + 1, 9, Logic::Low).unwrap();
    c.advance_to(crossing + 1);
    let mut data = Vec::new();
    c.write_vcd(&mut data).unwrap();
    let text = String::from_utf8(data).unwrap();
    assert!(text.contains("$timescale 1ns $end"));
    assert!(text.contains(&format!("#{crossing}\n1r\n#{}\n0d9\n0b", crossing + 1)));
}

#[test]
fn master_delivers_schmitt_edge_through_typed_wire() {
    let source = circuit(fixture(
        vec![driver(3, OutputStage::OpenDrain, Logic::Z)],
        true,
        true,
    ));
    let time = source.next_due().unwrap();
    let sink = circuit(fixture(
        vec![driver(7, OutputStage::PushPull, Logic::Low)],
        false,
        false,
    ));
    let input = sink.port_for(7).unwrap();
    let mut master = Master::new();
    let src = master.add(Box::new(source));
    let dst = master.add(Box::new(sink));
    master.connect((src, SENSE), (dst, input)).unwrap();
    master.advance_to(time - 1);
    assert_eq!(
        master.domain(dst).unwrap().output(BUS),
        Some(Logic::Low.value())
    );
    master.advance_to(time);
    assert_eq!(
        master.domain(dst).unwrap().output(BUS),
        Some(Logic::High.value())
    );
    assert_eq!(master.domain(dst).unwrap().now(), time);
}
