//! Numerical agreement and refusal paths for the Workspace verification pass.
//! These run the same methods as the worker. Confinement is checked separately.
use lince_laboratory::{
    self as lab,
    scalar_study::{self, Specimen, Study},
};
fn report(bytes: Vec<u8>) -> String {
    let text = String::from_utf8(bytes).unwrap();
    println!("{text}");
    assert!(text.contains("within tolerance"), "{text}");
    assert!(
        !text.contains("outside tolerance") && !text.contains("invalid comparison"),
        "{text}"
    );
    text
}
fn check_scalar<S: Study>() {
    let mut spec = Specimen {
        source: S::SOURCE.into(),
        parameters: S::DEFAULT.into(),
        resolution: 128,
    };
    let run = |s: &Specimen| {
        scalar_study::evaluate::<S>(&serde_json::to_vec(s).unwrap(), S::METHOD.as_bytes())
    };
    let text = report(run(&spec).unwrap());
    assert!(!S::DOMAIN.is_empty() && text.contains(S::DOMAIN));
    for n in [3, 129] {
        spec.resolution = n;
        assert!(run(&spec).is_err());
    }
    spec.resolution = 32;
    spec.parameters = spec.parameters.replacen(
        spec.parameters.split_whitespace().next().unwrap(),
        "1e90",
        1,
    );
    assert!(
        run(&spec).is_err(),
        "{} accepted out-of-domain input",
        S::METHOD
    );
}
macro_rules! scalar_checks {
    ($($name:ident),*) => {$(
        #[test]
        fn $name() {check_scalar::<lab::$name::Method>();}
    )*};
}
scalar_checks!(
    relaxation_cycle,
    cohesive_opening,
    coupon_press,
    soil_settlement,
    thermal_expansion,
    thermoelastic_step,
    laminar_channel,
    acoustic_duct
);

#[test]
fn thermistor_steady_state_and_balance() {
    let input = b"B44 teaching load in the one-node stage 148 thermal ladder";
    let run = |v: &str| {
        lab::thermistor::run(
            input,
            &serde_json::to_vec(&[v, "10", "0.004", "5", "128"]).unwrap(),
        )
    };
    for v in ["0", "5"] {
        let s = report(run(v).unwrap());
        assert_eq!(s.matches("within tolerance").count(), 2);
    }
    assert!(run("5.01").is_err());
}

#[test]
fn b43_drawing_top_track_only() {
    let input = include_bytes!("../../ecad/tests/fixtures/b43.json");
    let run = |id: &str| {
        lab::trace_resistance::run(input, &serde_json::to_vec(&[id, "35", "10", "5"]).unwrap())
    };
    assert!(report(run("4").unwrap()).contains("Track 4 resistance"));
    assert!(run("6").unwrap_err().contains("via"));
    assert!(run("7").unwrap_err().contains("Bottom"));
}

#[test]
fn coax_charge_and_refinement() {
    let run = |outer: &str| {
        lab::coax_field::run(
            b"Concentric electrodes revision 1",
            &serde_json::to_vec(&["1", outer, "5", "2", "32"]).unwrap(),
        )
    };
    let text = report(run("4").unwrap());
    let errors = text
        .lines()
        .find(|l| l.starts_with("Max potential error"))
        .unwrap()
        .split_once(": ")
        .unwrap()
        .1
        .split_whitespace()
        .filter_map(|s| s.parse::<f64>().ok())
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 2);
    assert!(errors[1] < errors[0]);
    assert!(run("1").is_err() && run("13").is_err());
}

#[test]
fn deposited_control_matches_independent_contact_svd() {
    // Calculated offline using examples/reference_1ubq.py, NumPy 2.4.4.
    // Only summary length varies. The covariance uses all 222 non-rigid modes.
    let data = include_bytes!("../data/1ubq-v1.3.cif");
    assert_eq!(
        lab::specimen::identity(data),
        "612a33c06e3a565d31bbce69e19dea0c2b8232075e57ff1e75e367f24c1e3f72"
    );
    for modes in [3, 6, 10] {
        let conditions = lab::study::Conditions {
            modes,
            ..Default::default()
        };
        let result = lab::study::run("1ubq-v1.3.cif", data, &conditions).unwrap();
        let c = &result.control;
        let matched = result
            .specimen
            .residues
            .iter()
            .zip(&c.predicted)
            .filter(|(r, p)| r.b_factor.is_some_and(f64::is_finite) && p.is_finite())
            .count();
        assert_eq!(
            (matched, c.contacts, c.zero_modes, c.modes.len()),
            (76, 1416, 6, modes)
        );
        assert!(c.rigid);
        let r = c.correlation.unwrap();
        println!("{modes} modes summarised, {matched} matched, r={r:.12}");
        assert!((r - 0.5714000546400854).abs() <= 1e-6);
    }
}

#[test]
#[ignore = "requires the pinned external DE440s file in LINCE_DE440S"]
fn compare_three_tdb_epochs() {
    let mut kernel =
        std::fs::read(std::env::var_os("LINCE_DE440S").expect("Set LINCE_DE440S")).unwrap();
    let run = |data: &[u8], scale: &str, t: &str| {
        lab::planet_position::run(data, &serde_json::to_vec(&[scale, t]).unwrap())
    };
    for epoch in ["0", "86400000000", "172800000000"] {
        let s = String::from_utf8(run(&kernel, "TDB", epoch).unwrap()).unwrap();
        println!("{s}");
        assert_eq!(s.matches("within limit").count(), 3);
    }
    assert!(run(&kernel, "TDB", "-1").is_err());
    assert!(run(&kernel, "UTC", "0").is_err());
    assert!(run(&kernel, "TAI", "0").is_ok());
    kernel[100] ^= 1;
    assert!(run(&kernel, "TDB", "0").is_err());
}

#[test]
fn sitka_model_is_independent_of_authored_appearance() {
    let p = lab::spruce_growth::PROFILE;
    let run = p.worker.run;
    let mut scene = serde_json::json!({
        "experiment": serde_json::from_str::<serde_json::Value>(p.fixture).unwrap(),
        "appearance": {"leaf_color": "green"}
    });
    let predict = |s: &serde_json::Value| {
        let output = run(&serde_json::to_vec(&s["experiment"]).unwrap(), &[]).unwrap();
        serde_json::from_slice::<serde_json::Value>(&output).unwrap()["result"].clone()
    };
    let first = predict(&scene);
    assert_eq!(
        first["calibration"]["digest"],
        blake3::hash(include_bytes!("../src/sitka_1988.json"))
            .to_hex()
            .as_str()
    );
    assert!(
        first["appearance"]
            .as_str()
            .unwrap()
            .contains("no authored visual edits")
    );
    scene["appearance"]["leaf_color"] = "yellow".into();
    let again = predict(&scene);
    assert_eq!(again, first);
    println!("{}", first["summary"]);
    let mut input = scene["experiment"].clone();
    input["treatment"] = "drought".into();
    let why = run(&serde_json::to_vec(&input).unwrap(), &[]).unwrap_err();
    assert!(why.contains("ozone") && why.contains("control"), "{why}");
    input["treatment"] = "control".into();
    input["co2_ppm"] = 420.into();
    assert!(
        run(&serde_json::to_vec(&input).unwrap(), &[])
            .unwrap_err()
            .contains("co2_ppm")
    );
}

#[test]
fn independent_avr_image_has_the_assembly_edges_and_separate_execution_limits() {
    use lab::avr_gpio::run;
    fn image(words: &[u16]) -> Vec<u8> {
        let mut bytes = vec![0u8; 84];
        bytes[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        for (offset, v) in [(16, 2u16), (18, 83), (40, 52), (42, 32), (44, 1)] {
            bytes[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
        }
        let n = 2 * words.len() as u32;
        for (offset, v) in [
            (20, 1),
            (28, 52),
            (52, 1),
            (56, 84),
            (68, n),
            (72, n),
            (76, 5),
            (80, 2),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
        }
        bytes.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        bytes
    }
    let firmware = image(&[0x9a20, 0x9a28, 0, 0x9828, 0x9598]);
    let edges = run(&firmware, &[]).unwrap();
    assert_eq!(run(lab::avr_gpio::PROGRAM.as_bytes(), &[]).unwrap(), edges);
    let trace = std::str::from_utf8(&edges).unwrap();
    assert!(trace.contains("PB0–PB7 = Z"));
    assert_eq!(
        trace.lines().skip(2).collect::<Vec<_>>(),
        [
            "cycle 2 · 125.0 ns · PB0 = 0",
            "cycle 4 · 250.0 ns · PB0 = 1",
            "cycle 7 · 437.5 ns · PB0 = 0"
        ]
    );
    let other = run(&image(&[0x9a21, 0x9598]), &[]).unwrap();
    assert!(std::str::from_utf8(&other).unwrap().ends_with("PB1 = 0"));
    assert_eq!(run(&firmware, &[]).unwrap(), edges);
    for (code, reason) in [
        (&[0x9a08][..], "Unsupported peripheral"),
        (&[0xffff], "Unsupported AVR opcode"),
        (&[0xcfff], "instruction quota of 65536"),
        (&[0x9a20, 0x9a28, 0x9828, 0xcffd], "retention quota of 1024"),
    ] {
        let error = run(&image(code), &[]).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
}
