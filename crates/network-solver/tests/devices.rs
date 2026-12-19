//! Characterized devices (Ailuros 13: transistor, regulator and sensor behavior), checked
//! against closed-form equations written here. The comparison with an independent evaluator,
//! ngspice, is `lince-mixed-signal`'s `ngspice_reference` test.
use lince_network_solver::{
    Element, Error, Group, Model,
    devices::{Bipolar, Conditions, Placement, Polarity, Thermistor, zener},
    groups,
};

const ROOM: Conditions = Conditions { kelvin: 300.15 };
const Q: Bipolar = Bipolar {
    saturation_amps: 1e-14,
    forward_beta: 100.,
    reverse_beta: 1.,
};
const COLLECTOR: u64 = 1;
const BASE: u64 = 2;
const EMITTER: u64 = 0;
const VBE: u64 = 10;
const VCE: u64 = 11;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}
fn group(parts: &[Element]) -> Group {
    groups(80, 1, parts, &[0]).unwrap().remove(0)
}
/// kT/q at 300.15 K from the SI constants: 25.865 mV.
fn thermal() -> f64 {
    1.380_649e-23 * 300.15 / 1.602_176_634e-19
}
fn relative(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs() + 1e-15,
        "{actual} vs {expected}"
    );
}

fn transistor(polarity: Polarity) -> Vec<Element> {
    Q.elements(
        polarity,
        Placement {
            collector: COLLECTOR,
            base: BASE,
            emitter: EMITTER,
            ids: [1, 2, 3, 4],
        },
        ROOM,
    )
    .unwrap()
    .to_vec()
}

/// The transistor with its base–emitter and collector–emitter voltages imposed; returns the
/// collector and base currents flowing into the device.
fn biased(polarity: Polarity, vbe: f64, vce: f64) -> (f64, f64) {
    let mut parts = transistor(polarity);
    parts.push(element(VBE, BASE, EMITTER, Model::Voltage { volts: vbe }));
    parts.push(element(
        VCE,
        COLLECTOR,
        EMITTER,
        Model::Voltage { volts: vce },
    ));
    let g = group(&parts);
    (-g.amps(VCE).unwrap(), -g.amps(VBE).unwrap())
}

/// Gummel–Poon at its defaults, which is Ebers–Moll transport: IC and IB of an NPN.
fn gummel_poon(vbe: f64, vce: f64) -> (f64, f64) {
    let (is, bf, br, vt) = (1e-14, 100., 1., thermal());
    let vbc = vbe - vce;
    let ic = is * ((vbe / vt).exp() - (vbc / vt).exp()) - is / br * (vbc / vt).exp_m1();
    let ib = is / bf * (vbe / vt).exp_m1() + is / br * (vbc / vt).exp_m1();
    (ic, ib)
}

#[test]
fn the_transistor_follows_the_transport_equations_in_every_region() {
    relative(ROOM.thermal_volts().unwrap(), 0.025_865, 2e-5);
    for (region, vbe, vce) in [
        ("forward active", 0.65, 5.),
        ("saturated", 0.7, 0.1),
        ("reverse active", 0., -0.65),
        ("cut off", -1., 5.),
    ] {
        let (ic, ib) = biased(Polarity::Npn, vbe, vce);
        let (expected_ic, expected_ib) = gummel_poon(vbe, vce);
        relative(ic, expected_ic, 1e-9);
        relative(ib, expected_ib, 1e-9);
        // A PNP transistor is the mirror image.
        let (pc, pb) = biased(Polarity::Pnp, -vbe, -vce);
        relative(-pc, expected_ic, 1e-9);
        relative(-pb, expected_ib, 1e-9);
        if region == "forward active" {
            relative(ic / ib, 100., 1e-6);
        }
    }
    // Forward active at 0.65 V: 0.82 mA, as the datasheet-style figure IS·e^(VBE/VT) says.
    let (ic, _) = biased(Polarity::Npn, 0.65, 5.);
    relative(ic, 8.2047e-4, 1e-4);
}

#[test]
fn a_transistor_current_sink_discharges_a_capacitor_in_a_straight_line() {
    // 5 V across 1 µF into the collector; the base held at 0.65 V. Without an Early effect the
    // collector current does not depend on the collector voltage, so the collector falls at
    // IC/C until the transistor nears saturation.
    let mut parts = transistor(Polarity::Npn);
    parts.push(element(VBE, BASE, EMITTER, Model::Voltage { volts: 0.65 }));
    parts.push(element(20, 5, 0, Model::Voltage { volts: 5. }));
    parts.push(element(
        21,
        5,
        COLLECTOR,
        Model::Capacitor {
            farads: 1e-6,
            initial_volts: 0.,
        },
    ));
    let mut g = group(&parts);
    let (ic, _) = gummel_poon(0.65, 5.);
    for ms in [0.5, 1., 2.] {
        g.advance_to((ms * 1e6) as u64).unwrap();
        let expected = 5. - ic * ms * 1e-3 / 1e-6;
        relative(g.volts(COLLECTOR).unwrap(), expected, 1e-6);
    }
}

#[test]
fn a_controlled_source_carries_a_gain_times_its_controller() {
    // 5 V across 1 kΩ: 5 mA. Twice that, carried from RET into X, across 100 Ω: 1 V.
    let parts = [
        element(1, 1, 0, Model::Voltage { volts: 5. }),
        element(2, 1, 0, Model::Resistor { ohms: 1000. }),
        element(
            3,
            0,
            7,
            Model::Controlled {
                source: 2,
                gain: 2.,
            },
        ),
        element(4, 7, 0, Model::Resistor { ohms: 100. }),
        // A voltage source controls too: its branch current, 1/100 of the 5 V source's.
        element(
            5,
            0,
            8,
            Model::Controlled {
                source: 1,
                gain: 0.01,
            },
        ),
        element(6, 8, 0, Model::Resistor { ohms: 1000. }),
    ];
    let mut g = group(&parts);
    relative(g.volts(7).unwrap(), 1., 1e-12);
    relative(g.amps(3).unwrap(), 0.01, 1e-12);
    // The source delivers 5 mA, so its branch current from a to b is −5 mA.
    relative(g.volts(8).unwrap(), -0.05, 1e-12);

    // The gain may change; the controller may not.
    g.edit(
        g.revision(),
        3,
        Model::Controlled {
            source: 2,
            gain: 3.,
        },
    )
    .unwrap();
    relative(g.volts(7).unwrap(), 1.5, 1e-12);
    let fingerprint = g.fingerprint();
    assert_eq!(
        g.edit(
            g.revision(),
            3,
            Model::Controlled {
                source: 4,
                gain: 3.
            }
        ),
        Err(Error::InvalidModel)
    );
    assert!(matches!(
        g.edit_batch(
            g.revision(),
            &[(
                3,
                Model::Controlled {
                    source: 4,
                    gain: 3.
                }
            )]
        ),
        Err(Error::BatchRejected { element: 3, .. })
    ));
    assert_eq!(g.fingerprint(), fingerprint);

    // What cannot control: a heat element, another controlled source, an absent element.
    for source in [3, 99] {
        let mut chained = parts.to_vec();
        chained.push(element(9, 0, 7, Model::Controlled { source, gain: 1. }));
        let refused = groups(80, 1, &chained, &[0]).err();
        assert!(
            matches!(refused, Some(Error::InvalidModel | Error::UnknownPort)),
            "{source}: {refused:?}"
        );
    }
    let mut heated = parts.to_vec();
    heated.push(element(9, 0, 3, Model::Heat { source: 2 }));
    heated.push(element(12, 3, 0, Model::Resistor { ohms: 1. }));
    heated.push(element(
        13,
        0,
        7,
        Model::Controlled {
            source: 9,
            gain: 1.,
        },
    ));
    assert_eq!(
        groups(80, 1, &heated, &[0]).err(),
        Some(Error::InvalidModel)
    );

    // Its small-signal response is the same gain about the operating point: 1 V AC on the
    // 5 V source is 1 mA in R2, three times that into X across 100 Ω, 0.3 V in phase.
    let v = g.ac(1000., 1, &[7]).unwrap()[0];
    relative(v.real, 0.3, 1e-12);
    assert!(v.imag.abs() <= 1e-15, "{}", v.imag);
}

#[test]
fn a_zener_conducts_forward_and_past_its_breakdown_voltage() {
    let vt = thermal();
    let is = 1e-12;
    let current = |volts: f64| {
        // From the cathode to the anode: the breakdown junction minus the forward junction.
        let mut parts = zener([1, 2, 3], 0, 1, 9, 5.1, is, ROOM).unwrap().to_vec();
        parts.push(element(10, 1, 0, Model::Voltage { volts }));
        // The source's branch current runs from its a to its b: into it at the cathode.
        -group(&parts).amps(10).unwrap()
    };
    for volts in [-0.6, 0., 3., 5.6, 5.8] {
        let expected = is * ((volts - 5.1) / vt).exp_m1() - is * (-volts / vt).exp_m1();
        relative(current(volts), expected, 1e-9);
    }
    // Below the knee it blocks; past it the current rises e-fold every VT.
    assert!(current(3.).abs() < 1e-11);
    relative(current(5.8) / current(5.8 - vt), std::f64::consts::E, 1e-3);
    assert_eq!(
        zener([1, 2, 3], 0, 1, 1, 5.1, is, ROOM).err(),
        Some(Error::InvalidModel)
    );
}

/// Vin through 1 kΩ to a 5.1 V zener at the base of an NPN follower, the load on the emitter.
fn regulator(vin: f64, load_ohms: f64) -> Group {
    let mut parts = Q
        .elements(
            Polarity::Npn,
            Placement {
                collector: 1,
                base: 2,
                emitter: 3,
                ids: [1, 2, 3, 4],
            },
            ROOM,
        )
        .unwrap()
        .to_vec();
    parts.extend(zener([5, 6, 7], 0, 2, 4, 5.1, 1e-12, ROOM).unwrap());
    parts.push(element(8, 1, 0, Model::Voltage { volts: vin }));
    parts.push(element(9, 1, 2, Model::Resistor { ohms: 1000. }));
    parts.push(element(10, 3, 0, Model::Resistor { ohms: load_ohms }));
    group(&parts)
}

#[test]
fn a_zener_and_a_follower_regulate_against_line_and_load() {
    let low = regulator(8., 1000.).volts(3).unwrap();
    let high = regulator(12., 1000.).volts(3).unwrap();
    let loaded = regulator(10., 500.).volts(3).unwrap();
    // The output sits a base–emitter drop below the zener's knee.
    for volts in [low, high, loaded] {
        assert!((4.8..5.1).contains(&volts), "{volts} V");
    }
    // A 4 V line change moves the output by under 1 %; a divider would move by half of it.
    assert!((high - low).abs() < 0.01 * low, "{low} V to {high} V");
    assert!(high > low);
    // Doubling the load current costs under 2 %.
    let nominal = regulator(10., 1000.).volts(3).unwrap();
    assert!(loaded < nominal && nominal - loaded < 0.02 * nominal);
}

#[test]
fn a_thermistor_follows_its_b_parameter_and_refuses_impossible_temperatures() {
    let ntc = Thermistor {
        r0_ohms: 10_000.,
        t0_kelvin: 298.15,
        beta_kelvin: 3950.,
    };
    let ohms = |kelvin: f64| match ntc.at(Conditions { kelvin }) {
        Ok(Model::Resistor { ohms }) => ohms,
        other => panic!("{other:?}"),
    };
    relative(ohms(298.15), 10_000., 1e-12);
    // A 10 kΩ, B = 3950 K part's published curve: about 3.588 kΩ at 50 °C, 33.62 kΩ at 0 °C.
    relative(ohms(323.15), 3588., 2e-4);
    relative(ohms(273.15), 33_620., 2e-3);
    for kelvin in [0., -1., f64::NAN] {
        assert_eq!(ntc.at(Conditions { kelvin }), Err(Error::InvalidModel));
    }
    let bad = Thermistor {
        beta_kelvin: 0.,
        ..ntc
    };
    assert_eq!(bad.at(ROOM), Err(Error::InvalidModel));
}
