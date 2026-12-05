use lince_mixed_signal::dialect::{
    EVALUATOR, NATIVE_DIALECT, PassiveModel, Profile, Provenance, SPICE_DIALECT,
};
use lince_network_solver::{Element, Model, groups};

const SOURCE: &str = include_str!("fixtures/divider.lib");
const PINS: &[&str] = &["positive", "output", "return"];

fn parse<'a>(source: &'a str, pins: &[&str]) -> Result<PassiveModel<'a>, String> {
    PassiveModel::parse(
        Profile::admit(EVALUATOR, SPICE_DIALECT)?,
        source,
        pins,
        Provenance {
            revision: "b120-v1".into(),
            origin: "fixtures/divider.lib".into(),
            reuse_terms: "stage 120 fixture, repository license".into(),
        },
    )
}

#[test]
fn versioned_passive_model_maps_to_the_native_solver() {
    let model = parse(SOURCE, PINS).unwrap();
    assert_eq!(model.name(), "tap");
    assert_eq!(model.internal_nodes(), 1);
    assert_eq!(model.reference_source(), SOURCE);
    assert_eq!(model.provenance().revision, "b120-v1");
    assert_eq!(model.device_names().collect::<Vec<_>>(), ["Ra", "Rb", "Rc"]);
    let mut circuit = model.instantiate(&[1, 2, 0], 3, 10).unwrap();
    circuit.push(Element {
        id: 9,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 6.0 },
    });
    let groups = groups(120, 1, &circuit, &[0]).unwrap();
    assert_eq!(groups.len(), 1);
    assert!((groups[0].volts(2).unwrap() - 2.).abs() < 1e-10);
    assert!((groups[0].amps(9).unwrap() + 0.002).abs() < 1e-12);
    assert!(model.instantiate(&[1, 2, 0], 2, 10).is_err());
    assert!(model.instantiate(&[1, 2, 0], 3, u64::MAX).is_err());
}

#[test]
fn unsupported_or_ambiguous_input_never_becomes_a_partial_circuit() {
    assert_eq!(
        Profile::admit(EVALUATOR, NATIVE_DIALECT),
        Ok(Profile::NativeV1)
    );
    assert!(Profile::admit("lince-network-solver/42", SPICE_DIALECT).is_err());
    assert!(Profile::admit(EVALUATOR, "spice/*").is_err());
    assert!(parse(SOURCE, &["return", "output", "positive"]).is_err());
    for text in [
        "R1 a 0 1k",
        ".include parts.lib",
        ".control",
        "X1 a b device",
        "R1 a b {gain}",
        "R1 a b -1",
        "C1 a b inf",
        "R1 a b 1k\nr1 b a 2k",
    ] {
        let src = format!(".subckt test a b\n{text}\n.ends\n");
        assert!(parse(&src, &["a", "b"]).is_err(), "{text}");
    }
    let src = ".subckt test a b\nR1 a b 1M\nR2 a b 1meg\nC1 a b 2.2u\nL1 a b 3e-4\n.ends";
    let model = parse(src, &["a", "b"]).unwrap();
    let elements = model.instantiate(&[9, 7], 12, 100).unwrap();
    assert_eq!(elements[0].model, Model::Resistor { ohms: 0.001 });
    assert_eq!(elements[1].model, Model::Resistor { ohms: 1e6 });
}
