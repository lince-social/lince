use lince_network_solver::{
    Element, Group, Model, RegulatorLaw, RegulatorMode, devices::regulator, groups,
};

const LAW: RegulatorLaw = RegulatorLaw {
    volts: 5.,
    at_input_volts: 12.,
    line: 1e-3,
    load_ohms: 0.1,
    dropout_volts: 1.,
    limit_amps: 1.,
};
const QUIESCENT: f64 = 5e-3;
const SUPPLY: u64 = 1;
const IN: u64 = 2;
const OUT: u64 = 3;
const SOURCE: u64 = 10;
const OUTPUT: u64 = 21;

fn circuit(volts: f64, load: f64) -> Group {
    let mut parts = vec![
        Element {
            id: SOURCE,
            a: SUPPLY,
            b: 0,
            model: Model::Voltage { volts },
        },
        Element {
            id: 11,
            a: SUPPLY,
            b: IN,
            model: Model::Resistor { ohms: 1. },
        },
        Element {
            id: 12,
            a: OUT,
            b: 0,
            model: Model::Resistor { ohms: load },
        },
    ];
    parts.extend(regulator([20, OUTPUT, 22], [IN, 0, OUT], LAW, QUIESCENT).expect("it builds"));
    groups(13, 1, &parts, &[0]).expect("it solves").remove(0)
}

fn dc(g: &Group, node: u64) -> f64 {
    g.dc_across(node).expect("a node").expect("an operating point")
}

fn close(found: f64, expected: f64, what: &str) {
    assert!(
        (found - expected).abs() <= 1e-9 * (1. + expected.abs()),
        "{what}: {found} against {expected}"
    );
}

#[test]
fn a_regulator_regulates_with_its_line_and_load_slopes() {
    let g = circuit(12., 50.);
    let out = (5. - 0.001 * 0.005) / (1. + 0.101 / 50.);
    close(dc(&g, OUT), out, "the regulated output");
    let delivered = out / 50.;
    close(dc(&g, IN), 12. - (delivered + QUIESCENT), "the input");
    close(
        g.dc_amps(SOURCE).expect("a source").expect("an operating point"),
        -(delivered + QUIESCENT),
        "the supply's current, into its + terminal",
    );
    assert_eq!(
        g.regulator_mode(OUTPUT, true),
        Ok(Some(RegulatorMode::Regulating))
    );
    let ripple = g.ac(100., SOURCE, &[OUT]).expect("the small signal")[0];
    close(
        ripple.real,
        0.001 / (1. + 0.001 / 50. + 0.1 / 50.),
        "the line rejection",
    );
    assert!(ripple.imag.abs() < 1e-15, "{ripple:?}");
}

#[test]
fn a_regulator_without_headroom_drops_out() {
    let g = circuit(5.5, 50.);
    let out = 4.495 / (1. + 1. / 50.);
    close(dc(&g, OUT), out, "the output in dropout");
    close(dc(&g, IN), out + 1., "one dropout above it");
    assert_eq!(
        g.regulator_mode(OUTPUT, true),
        Ok(Some(RegulatorMode::Dropout))
    );
    let ripple = g.ac(100., SOURCE, &[OUT]).expect("the small signal")[0];
    close(ripple.real, 1. / (1. + 1. / 50.), "the ripple passed through");
}

#[test]
fn a_regulator_past_its_limit_delivers_its_limit() {
    let g = circuit(12., 2.);
    close(dc(&g, OUT), 2., "the output at 1 A into 2 Ω");
    close(dc(&g, IN), 12. - 1.005, "the input");
    assert_eq!(
        g.regulator_mode(OUTPUT, true),
        Ok(Some(RegulatorMode::Limiting))
    );
    let ripple = g.ac(100., SOURCE, &[OUT]).expect("the small signal")[0];
    assert!(ripple.real.abs() < 1e-12, "{ripple:?}");
}

#[test]
fn the_law_names_the_condition_that_holds() {
    assert_eq!(LAW.mode(5., 12., 0.1), RegulatorMode::Regulating);
    assert_eq!(LAW.mode(4.5, 5.5, 0.1), RegulatorMode::Dropout);
    assert_eq!(LAW.mode(2., 12., 1.), RegulatorMode::Limiting);
    assert!(
        regulator([1, 2, 3], [IN, 0, OUT], LAW, -1e-3).is_err(),
        "a negative quiescent current is refused"
    );
    let no_limit = RegulatorLaw {
        limit_amps: 0.,
        ..LAW
    };
    assert!(regulator([1, 2, 3], [IN, 0, OUT], no_limit, QUIESCENT).is_err());
}
