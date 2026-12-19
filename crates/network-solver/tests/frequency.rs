use lince_network_solver::{Element, Error, Group, Model, Node, ac, groups};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4, SQRT_2, TAU};

fn circuit(parts: &[(Node, Node, Model)]) -> Group {
    let elements: Vec<_> = parts
        .iter()
        .enumerate()
        .map(|(i, &(a, b, model))| Element {
            id: i as u64 + 1,
            a,
            b,
            model,
        })
        .collect();
    groups(1, 1, &elements, &[0]).unwrap().pop().unwrap()
}

const SOURCE: Model = Model::Voltage { volts: 0. };
const R: Model = Model::Resistor { ohms: 1000. };
const C: Model = Model::Capacitor {
    farads: 1e-6,
    initial_volts: 0.,
};

#[test]
fn rc_sweep_checks_both_sides_of_the_pole_and_linearizes_a_diode_at_its_operating_point() {
    let pole = 1000. / TAU;
    let rc = circuit(&[(1, 0, SOURCE), (1, 2, R), (2, 0, C)]);
    let sweep = ac::frequencies(pole / 10., pole * 10., 3).unwrap();
    assert_eq!(sweep.len(), 3);
    for (f, (gain, degrees)) in sweep.into_iter().zip([
        (0.9950371902, -5.710593),
        (FRAC_1_SQRT_2, -45.),
        (0.0995037190, -84.289407),
    ]) {
        let v = rc.ac(f, 1, &[2]).unwrap()[0];
        let measured = v.real.hypot(v.imag);
        let phase = v.imag.atan2(v.real).to_degrees();
        assert!((measured - gain).abs() <= 1e-7, "{f} Hz gain {measured}");
        assert!((phase - degrees).abs() <= 1e-5, "{f} Hz phase {phase}°");
    }
    assert_eq!(ac::frequencies(1., 10., 513), Err(Error::ResourceLimit));
    let diode = Model::Diode {
        saturation_amps: 1e-12,
        thermal_volts: 0.026,
    };
    // 1 mA drawn into OUT biases the diode; it is its conductance there, beside R and C.
    let bias = Model::Current { amps: 1e-3 };
    let nonlinear = circuit(&[
        (1, 0, SOURCE),
        (1, 2, R),
        (2, 0, C),
        (2, 0, diode),
        (0, 2, bias),
    ]);
    // By bisection: 1 mA = V/1 kΩ + IS·(e^(V/VT) − 1).
    let (mut low, mut high) = (0_f64, 1_f64);
    for _ in 0..200 {
        let v = 0.5 * (low + high);
        if v / 1000. + 1e-12 * (v / 0.026).exp_m1() > 1e-3 {
            high = v;
        } else {
            low = v;
        }
    }
    let conductance = 1e-12 / 0.026 * (low / 0.026).exp();
    let omega = TAU * pole;
    let (re, im) = (1e-3 + conductance, omega * 1e-6);
    let magnitude = 1e-3 / re.hypot(im);
    let v = nonlinear.ac(pole, 1, &[2]).unwrap()[0];
    assert!(
        (v.real.hypot(v.imag) / magnitude - 1.).abs() <= 1e-7,
        "{v:?} against {magnitude}"
    );
    assert!((v.imag.atan2(v.real) + im.atan2(re)).abs() <= 1e-7, "{v:?}");
}

#[test]
fn johnson_density_rms_and_filtered_variance_have_distinct_units() {
    let flat = circuit(&[(1, 0, R)]).thermal_noise(1, 0, 300.).unwrap();
    let filtered = circuit(&[(1, 0, R), (1, 0, C)])
        .thermal_noise(1, 0, 300.)
        .unwrap();
    let rms = flat.variance(0., 1000.).unwrap().sqrt();
    let double = flat.variance(0., 2000.).unwrap().sqrt();
    let pole = 159.154943;
    let ratio = filtered.variance(0., pole).unwrap() / flat.variance(0., pole).unwrap();
    assert!((flat.density(500.).unwrap() / 1.6567788e-17 - 1.).abs() <= 1e-5);
    assert!((rms / 1.2871592e-7 - 1.).abs() <= 1e-5);
    assert!((double / rms - SQRT_2).abs() <= 1e-12);
    assert!((ratio / FRAC_PI_4 - 1.).abs() <= 1e-5);
}

#[test]
fn calibrated_two_port_is_reciprocal_from_either_side() {
    let z = Model::Resistor { ohms: 50. };
    let coil = Model::Inductor {
        henries: 1e-6,
        initial_amps: 0.,
    };
    for (drive, load) in [(1, 2), (2, 1)] {
        let ports = circuit(&[
            (3, 0, SOURCE),
            (3, drive, z),
            (1, 4, z),
            (4, 2, coil),
            (load, 0, z),
        ]);
        let v = ports.ac(7_957_747.154_594_767, 1, &[drive, load]).unwrap();
        // The matched generator launches half its open-circuit voltage.
        let reflection = (2. * v[0].real - 1. - 0.4).hypot(2. * v[0].imag - 0.2);
        let transmission = (2. * v[1].real - 0.6).hypot(2. * v[1].imag + 0.2);
        assert!(reflection <= 1e-7, "S{drive}{drive} error {reflection}");
        assert!(transmission <= 1e-7, "S{load}{drive} error {transmission}");
    }
}
