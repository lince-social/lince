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

/// The Record's `divider.sub`, verbatim (13 Circuits, "A model for the current Lince solver").
const DIVIDER_SUB: &str = ".SUBCKT DIVIDER VIN SENSE RET\n\
                           R1 VIN SENSE 1k\n\
                           R2 SENSE RET 1k\n\
                           .ENDS DIVIDER\n";

/// The Record's complete `divider.cir`, with its source and its control section.
const DIVIDER_CIR: &str = "Divider operating point\n\
                           Vtest VIN 0 DC 5\n\
                           R1 VIN SENSE 1k\n\
                           R2 SENSE 0 1k\n\
                           *Rmeter SENSE 0 1k\n\
                           .control\n\
                           op\n\
                           print v(sense) i(vtest)\n\
                           quit\n\
                           .endc\n\
                           .end\n";

fn divider<'a>(source: &'a str, pins: &[&str]) -> Result<PassiveModel<'a>, String> {
    PassiveModel::parse(
        Profile::admit(EVALUATOR, SPICE_DIALECT)?,
        source,
        pins,
        Provenance {
            revision: "divider-r1".into(),
            origin: "institute/trails/final/ailuros/13-circuits.lingua divider.sub".into(),
            reuse_terms: "Ailuros plan example, repository license".into(),
        },
    )
}

#[test]
fn divider_sub_matches_the_table_and_refuses_a_permuted_pin_order_and_the_deck() {
    // J1's pin order comes from the schematic, independently of the file: VIN, SENSE, RET.
    let model = divider(DIVIDER_SUB, &["VIN", "SENSE", "RET"]).unwrap();
    assert_eq!(model.name(), "DIVIDER");
    assert_eq!(model.ports(), ["VIN", "SENSE", "RET"]);
    assert_eq!(model.internal_nodes(), 0);
    assert_eq!(model.device_names().collect::<Vec<_>>(), ["R1", "R2"]);
    assert_eq!(model.provenance().revision, "divider-r1");
    assert_eq!(model.reference_source(), DIVIDER_SUB);
    // Reversing the last two names must fail.
    let refused = divider(DIVIDER_SUB, &["VIN", "RET", "SENSE"]).expect_err("permuted pins");
    assert!(refused.contains("permuted terminal"), "{refused}");

    // The host instantiates VIN, SENSE and RET on nodes 1, 2 and 0, takes node 0 as reference
    // and adds the 5 V source between 1 and 0; for the loaded run, a 1 kΩ meter from 2 to 0.
    for (meter, sense_volts, source_amps) in
        [(false, 2.5, -2.5e-3), (true, 5. / 3., -10. / 3. * 1e-3)]
    {
        let mut circuit = model.instantiate(&[1, 2, 0], 3, 10).unwrap();
        circuit.push(Element {
            id: 1,
            a: 1,
            b: 0,
            model: Model::Voltage { volts: 5. },
        });
        if meter {
            circuit.push(Element {
                id: 2,
                a: 2,
                b: 0,
                model: Model::Resistor { ohms: 1000. },
            });
        }
        let solved = groups(13, 1, &circuit, &[0]).unwrap();
        assert_eq!(solved.len(), 1);
        let sense = solved[0].volts(2).unwrap();
        let current = solved[0].amps(1).unwrap();
        assert!(
            (sense - sense_volts).abs() <= 1e-3,
            "{sense} V, meter {meter}"
        );
        assert!(
            (current - source_amps).abs() <= 1e-6,
            "{current} A, meter {meter}"
        );
    }

    // The complete deck is outside the passive dialect: its source and control section are not
    // passive subcircuit content, so the reader refuses it rather than taking part of it.
    assert!(divider(DIVIDER_CIR, &["VIN", "SENSE", "RET"]).is_err());
}

#[test]
fn the_passive_importer_is_bounded() {
    let pins = ["a", "b"];
    // 256 devices are admitted; the 257th is refused.
    let body = |count: usize| {
        let cards: String = (0..count).map(|i| format!("R{i} a b 1k\n")).collect();
        format!(".subckt wide a b\n{cards}.ends\n")
    };
    let at_limit = body(256);
    assert_eq!(
        divider(&at_limit, &pins).unwrap().device_names().count(),
        256
    );
    let past = body(257);
    let why = divider(&past, &pins).expect_err("257 devices");
    assert!(why.contains("excessive device"), "{why}");

    // 64 terminals are admitted; 65 are refused.
    let header = |count: usize| {
        let names: Vec<String> = (0..count).map(|i| format!("p{i}")).collect();
        (
            format!(".subckt many {}\nR1 p0 p1 1k\n.ends\n", names.join(" ")),
            names,
        )
    };
    let (text, names) = header(64);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    assert!(divider(&text, &refs).is_ok());
    let (text, names) = header(65);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    assert!(divider(&text, &refs).is_err());

    // Past 128 KiB, outside ASCII, or without provenance: refused before any card is read.
    let padded = format!(
        "{}{}",
        "* padding\n".repeat(128 * 1024 / 10 + 1),
        DIVIDER_SUB
    );
    assert!(padded.len() > 128 * 1024);
    assert!(divider(&padded, &["VIN", "SENSE", "RET"]).is_err());
    let foreign = DIVIDER_SUB.replace("R2 SENSE RET 1k", "R2 SENSE RET 1kΩ");
    assert!(divider(&foreign, &["VIN", "SENSE", "RET"]).is_err());
    let anonymous = PassiveModel::parse(
        Profile::PassiveSpiceV1,
        DIVIDER_SUB,
        &["VIN", "SENSE", "RET"],
        Provenance {
            revision: "divider-r1".into(),
            origin: " ".into(),
            reuse_terms: "repository license".into(),
        },
    );
    assert!(anonymous.is_err());
    // A name past 64 characters is not an identifier.
    let long = format!(".subckt {} a b\nR1 a b 1k\n.ends\n", "n".repeat(65));
    assert!(divider(&long, &pins).is_err());
}
