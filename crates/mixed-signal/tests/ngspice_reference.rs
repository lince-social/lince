//! The independent electrical check of [13 Circuits](../../../institute/trails/final/ailuros/13-circuits.lingua):
//! the native solver against ngspice, run as a separate process on decks generated here.
//!
//! Every test is ignored by default because it needs ngspice, which only
//! `nix develop .#ailuros-tools` provides. Run them nested:
//!
//! ```text
//! nix develop .#ailuros-tools -c nix develop .#interface -c \
//!     cargo test -p lince-mixed-signal --test ngspice_reference -- --ignored
//! ```
//!
//! A missing ngspice fails the test loudly; nothing passes without the reference having run.
//!
//! **Control commands are generated locally.** The operating-point deck is built by the worker's
//! reviewed generator ([`ngspice::deck`]) from element cards only, and the Record's own
//! `divider.cir`, which carries a control section, is refused as imported before anything runs.
//! The transient, AC and noise decks are written here from fixed cards and fixed commands; no
//! imported control text reaches any of them.
//!
//! The expected values come from the Record's table and from closed-form circuit analysis, never
//! from either solver: each solver is compared with them and with the other.

use lince_mixed_signal::dialect::{EVALUATOR, PassiveModel, Profile, Provenance, SPICE_DIALECT};
use lince_network_solver::{Crossing, Element, Group, Model, Monitor, devices, groups};
use lince_worker::tool::ngspice::{self, Command};
use std::f64::consts::TAU;
use std::path::Path;

/// The Record's `divider.sub`.
const DIVIDER_SUB: &str = ".SUBCKT DIVIDER VIN SENSE RET\n\
                           R1 VIN SENSE 1k\n\
                           R2 SENSE RET 1k\n\
                           .ENDS DIVIDER\n";

/// The Record's `divider.cir`, verbatim: a source, two resistors, a commented meter and its own
/// control section.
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

/// ngspice's default temperature, 27 °C.
const SPICE_KELVIN: f64 = 300.15;

fn close(what: &str, actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: {actual} vs {expected} (tolerance {tolerance})"
    );
}

/// The version line `ngspice -v` prints, recorded with every comparison. Fails loudly when the
/// tool is missing: an absent reference is never a pass.
fn version() -> String {
    let out = std::process::Command::new("ngspice")
        .arg("-v")
        .output()
        .expect("ngspice is not on PATH: run inside `nix develop .#ailuros-tools`");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = text
        .lines()
        .find(|line| line.contains("ngspice-"))
        .unwrap_or_else(|| panic!("no version line from `ngspice -v`: {text}"))
        .trim()
        .to_string();
    assert!(line.contains("ngspice-45"), "unreviewed ngspice: {line}");
    line
}

/// Run `ngspice -b` on `deck` in a scratch folder and return its standard output.
fn batch(deck: &str) -> String {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let path = scratch.path().join("deck.cir");
    std::fs::write(&path, deck).expect("the deck is written");
    run(&path, scratch.path())
}

fn run(deck: &Path, folder: &Path) -> String {
    let out = std::process::Command::new("ngspice")
        .arg("-b")
        .arg(deck)
        .current_dir(folder)
        .output()
        .expect("ngspice is not on PATH: run inside `nix develop .#ailuros-tools`");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "ngspice failed: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

/// The native divider from `divider.sub`: J1 on nodes 1, 2 and 0, the host's 5 V source between
/// 1 and 0 and, when metered, a 1 kΩ meter between 2 and 0.
fn native_divider(metered: bool) -> Group {
    let model = PassiveModel::parse(
        Profile::admit(EVALUATOR, SPICE_DIALECT).unwrap(),
        DIVIDER_SUB,
        &["VIN", "SENSE", "RET"],
        Provenance {
            revision: "divider-r1".into(),
            origin: "13-circuits.lingua divider.sub".into(),
            reuse_terms: "Ailuros plan example, repository license".into(),
        },
    )
    .unwrap();
    let mut circuit = model.instantiate(&[1, 2, 0], 3, 10).unwrap();
    circuit.push(Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 5. },
    });
    if metered {
        circuit.push(Element {
            id: 2,
            a: 2,
            b: 0,
            model: Model::Resistor { ohms: 1000. },
        });
    }
    groups(13, 1, &circuit, &[0]).unwrap().remove(0)
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn loaded_probe_agrees_with_ngspice_for_the_ideal_and_the_metered_divider() {
    let version = version();
    // The Record's deck carries its own control section, so it is never run as imported.
    let why = ngspice::refuses_imported_control(DIVIDER_CIR).expect("refused as imported");
    assert!(why.contains("`.control` section"), "{why}");

    // Once as written, then a separate copy with the asterisk removed from the meter line. The
    // cards are the Record's; the control block is the worker's own.
    let commands = [
        Command::Op,
        Command::Print(vec!["v(sense)".into(), "i(vtest)".into()]),
        Command::Quit,
    ];
    let cards: String = DIVIDER_CIR
        .lines()
        .skip(1)
        .map(|l| format!("{l}\n"))
        .collect();
    let metered_cards = cards.replace("*Rmeter SENSE 0 1k", "Rmeter SENSE 0 1k");
    assert_ne!(cards, metered_cards);
    for (metered, cards, sense, source) in [
        (false, &cards, 2.5, -2.5e-3),
        (true, &metered_cards, 5. / 3., -10. / 3. * 1e-3),
    ] {
        // The Record's own control block is stripped and the worker writes the only one.
        let deck = ngspice::deck(cards, &commands);
        assert_eq!(deck.matches(".control").count(), 1, "{deck}");
        assert!(deck.ends_with(".control\nop\nprint v(sense) i(vtest)\nquit\n.endc\n.end\n"));
        assert_eq!(deck.contains("\nRmeter SENSE 0 1k\n"), metered);
        let printed = ngspice::read_print(&batch(&deck)).expect("the print block");
        let reference = (printed["v(sense)"], printed["i(vtest)"]);
        let native = native_divider(metered);
        let lince = (native.volts(2).unwrap(), native.amps(1).unwrap());
        let label = |what: &str| format!("{what}, meter {metered}, {version}");
        // Both solvers against the table, then against each other, within 1 mV and 1 µA.
        close(&label("ngspice SENSE"), reference.0, sense, 1e-3);
        close(&label("ngspice Vtest current"), reference.1, source, 1e-6);
        close(&label("Lince SENSE"), lince.0, sense, 1e-3);
        close(&label("Lince Vtest current"), lince.1, source, 1e-6);
        close(
            &label("SENSE, Lince vs ngspice"),
            lince.0,
            reference.0,
            1e-3,
        );
        close(
            &label("current, Lince vs ngspice"),
            lince.1,
            reference.1,
            1e-6,
        );
    }
    // Removing the meter recovers the first result without changing the three board nets.
    let unmetered = native_divider(false);
    close("recovered SENSE", unmetered.volts(2).unwrap(), 2.5, 1e-3);
}

/// `.meas` results print as `name = value`; the rest of the line, if any, is ignored.
fn measured(stdout: &str, name: &str) -> f64 {
    stdout
        .lines()
        .find_map(|line| {
            let (left, right) = line.split_once('=')?;
            (left.trim() == name).then(|| right.split_whitespace().next()?.parse().ok())?
        })
        .unwrap_or_else(|| panic!("no measurement {name} in:\n{stdout}"))
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn rc_step_reaches_half_supply_where_ngspice_does() {
    let version = version();
    // An initially discharged 1 µF capacitor driven through 1 kΩ by a 5 V step reaches half supply
    // at R·C·ln 2.
    let analytic = 1e3 * 1e-6 * 2_f64.ln();
    close("analytic half-supply time", analytic, 0.693147e-3, 1e-9);

    let mut native = groups(
        13,
        1,
        &[
            Element {
                id: 1,
                a: 1,
                b: 0,
                model: Model::Voltage { volts: 5. },
            },
            Element {
                id: 2,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms: 1e3 },
            },
            Element {
                id: 3,
                a: 2,
                b: 0,
                model: Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 0.,
                },
            },
        ],
        &[0],
    )
    .unwrap()
    .remove(0);
    let advance = native
        .advance_edges(2_000_000, &[Monitor::rising(2, 2.5)])
        .unwrap();
    assert_eq!(advance.crossing, Some(Crossing::Rising));
    let lince = advance.reached_ns as f64 * 1e-9;

    // The same step in ngspice: a 1 ns ramp from 0 V, which moves the crossing by half of that.
    let deck = "Lince generated RC step\n\
                V1 IN 0 PWL(0 0 1n 5)\n\
                R1 IN OUT 1k\n\
                C1 OUT 0 1u IC=0\n\
                .meas tran thalf WHEN v(out)=2.5 RISE=1\n\
                .control\n\
                tran 1e-7 2e-3 uic\n\
                quit\n\
                .endc\n\
                .end\n";
    let reference = measured(&batch(deck), "thalf") - 0.5e-9;
    close(&format!("Lince crossing, {version}"), lince, analytic, 1e-6);
    close(
        &format!("ngspice crossing, {version}"),
        reference,
        analytic,
        1e-6,
    );
    close("Lince vs ngspice crossing", lince, reference, 1e-6);
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn rc_frequency_response_and_thermal_noise_agree_with_ngspice() {
    let version = version();
    let pole = 1. / (TAU * 1e3 * 1e-6);
    // The low-pass RC: 1 V AC at IN, 1 kΩ to OUT, 1 µF to RET. At the pole the gain is 1/√2 at
    // −45°, a tenth of the pole 1/√1.01 at −atan(0.1), ten times 1/√101 at −atan(10).
    let low_pass = groups(
        13,
        1,
        &[
            Element {
                id: 1,
                a: 1,
                b: 0,
                model: Model::Voltage { volts: 0. },
            },
            Element {
                id: 2,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms: 1e3 },
            },
            Element {
                id: 3,
                a: 2,
                b: 0,
                model: Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 0.,
                },
            },
        ],
        &[0],
    )
    .unwrap()
    .remove(0);
    for ratio in [0.1, 1., 10.] {
        let hz = pole * ratio;
        let analytic_gain = 1. / (1. + ratio * ratio).sqrt();
        let analytic_phase = -ratio.atan();
        let v = low_pass.ac(hz, 1, &[2]).unwrap()[0];
        let (gain, phase) = (v.real.hypot(v.imag), v.imag.atan2(v.real));
        let deck = format!(
            "Lince generated RC AC\n\
             V1 IN 0 DC 0 AC 1\n\
             R1 IN OUT 1k\n\
             C1 OUT 0 1u\n\
             .control\n\
             ac lin 1 {hz:e} {hz:e}\n\
             print vm(out) vp(out)\n\
             quit\n\
             .endc\n\
             .end\n"
        );
        let printed = ngspice::read_print(&batch(&deck)).expect("the print block");
        let label = |what: &str| format!("{what} at {hz} Hz, {version}");
        close(&label("Lince gain"), gain, analytic_gain, 1e-6);
        close(&label("Lince phase"), phase, analytic_phase, 1e-6);
        close(
            &label("ngspice gain"),
            printed["vm(out)"],
            analytic_gain,
            1e-6,
        );
        close(
            &label("ngspice phase"),
            printed["vp(out)"],
            analytic_phase,
            1e-5,
        );
        close(
            &label("gain, Lince vs ngspice"),
            gain,
            printed["vm(out)"],
            1e-6,
        );
    }

    // Johnson noise of 1 kΩ in parallel with 1 µF at 27 °C, in V²/Hz: 4kTR / (1 + (2πfRC)²).
    // ngspice is driven from a noiseless AC current source and prints the root density.
    let parallel = groups(
        13,
        1,
        &[
            Element {
                id: 1,
                a: 1,
                b: 0,
                model: Model::Resistor { ohms: 1e3 },
            },
            Element {
                id: 2,
                a: 1,
                b: 0,
                model: Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 0.,
                },
            },
        ],
        &[0],
    )
    .unwrap()
    .remove(0);
    let noise = parallel.thermal_noise(1, 0, SPICE_KELVIN).unwrap();
    for hz in [10., 1000.] {
        let analytic = 4. * 1.380649e-23 * SPICE_KELVIN * 1e3 / (1. + (TAU * hz * 1e-3).powi(2));
        let lince = noise.density(hz).unwrap();
        let deck = format!(
            "Lince generated RC noise\n\
             I1 0 OUT DC 0 AC 1\n\
             R1 OUT 0 1k\n\
             C1 OUT 0 1u\n\
             .control\n\
             noise v(out) I1 lin 1 {hz:e} {hz:e}\n\
             print onoise_spectrum\n\
             quit\n\
             .endc\n\
             .end\n"
        );
        let printed = ngspice::read_print(&batch(&deck)).expect("the print block");
        let reference = printed["onoise_spectrum"].powi(2);
        let label = |what: &str| format!("{what} at {hz} Hz, {version}");
        close(&label("Lince density"), lince / analytic, 1., 1e-6);
        close(&label("ngspice density"), reference / analytic, 1., 1e-4);
        close(
            &label("Lince vs ngspice density"),
            lince / reference,
            1.,
            1e-4,
        );
    }
}

/// The transistor the device tests use: IS = 10 fA, BF = 100, BR = 1, at 27 °C.
const TRANSISTOR: devices::Bipolar = devices::Bipolar {
    saturation_amps: 1e-14,
    forward_beta: 100.,
    reverse_beta: 1.,
};
const SPICE_ROOM: devices::Conditions = devices::Conditions {
    kelvin: SPICE_KELVIN,
};

/// Relative agreement, with 0.1 nA allowed for ngspice's GMIN: 1 pS across each junction, which
/// carries picoamps in the cut-off and reverse cases and nothing the transport model has.
fn relative(what: &str, actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs() + 1e-10,
        "{what}: {actual} vs {expected} (relative tolerance {tolerance})"
    );
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn transistor_operating_points_agree_with_ngspice_gummel_poon() {
    let version = version();
    // Forward active, saturated, reverse active and cut off, NPN and PNP. ngspice's Gummel–Poon
    // at its defaults is the transport model, with its own constants and its own GMIN.
    let points = [(0.65, 5.), (0.7, 0.1), (0., -0.65), (-1., 5.)];
    let mut cards = String::new();
    let mut printed = Vec::new();
    for (k, (vbe, vce)) in points.iter().enumerate() {
        for (kind, sign) in [("QN", 1.), ("QP", -1.)] {
            let tag = format!("{}{k}", &kind[1..]);
            cards.push_str(&format!(
                "VBE{tag} B{tag} 0 DC {:e}\nVCE{tag} C{tag} 0 DC {:e}\nQ{tag} C{tag} B{tag} 0 {kind}\n",
                sign * vbe,
                sign * vce
            ));
            printed.push(format!(
                "i(vbe{}) i(vce{})",
                tag.to_lowercase(),
                tag.to_lowercase()
            ));
        }
    }
    let deck = format!(
        "Lince generated transistor operating points\n{cards}\
         .model QN NPN(IS=1e-14 BF=100 BR=1)\n\
         .model QP PNP(IS=1e-14 BF=100 BR=1)\n\
         .options temp=27 tnom=27\n\
         .control\n\
         set numdgt=12\n\
         op\n\
         print {}\n\
         quit\n\
         .endc\n\
         .end\n",
        printed.join(" ")
    );
    let reference = ngspice::read_print(&batch(&deck)).expect("the print block");
    for (k, &(vbe, vce)) in points.iter().enumerate() {
        for (polarity, kind, sign) in [
            (devices::Polarity::Npn, "n", 1.),
            (devices::Polarity::Pnp, "p", -1.),
        ] {
            let mut parts = TRANSISTOR
                .elements(
                    polarity,
                    devices::Placement {
                        collector: 1,
                        base: 2,
                        emitter: 0,
                        ids: [1, 2, 3, 4],
                    },
                    SPICE_ROOM,
                )
                .unwrap()
                .to_vec();
            parts.push(Element {
                id: 10,
                a: 2,
                b: 0,
                model: Model::Voltage { volts: sign * vbe },
            });
            parts.push(Element {
                id: 11,
                a: 1,
                b: 0,
                model: Model::Voltage { volts: sign * vce },
            });
            let native = groups(80, 1, &parts, &[0]).unwrap().remove(0);
            // Both report a source's current from its positive terminal through it.
            for (id, name) in [(10, "vbe"), (11, "vce")] {
                let label = format!("i({name}{kind}{k}) at VBE {vbe}, VCE {vce}, {version}");
                relative(
                    &label,
                    native.amps(id).unwrap(),
                    reference[&format!("i({name}{kind}{k})")],
                    1e-4,
                );
            }
        }
    }
}

/// The series regulator of the device tests: VIN through 1 kΩ to a 5.1 V zener at the base of
/// the NPN follower, the load from the emitter. The zener is the same two junctions and source
/// in both solvers; the transistor is ngspice's own.
fn native_regulator(vin: f64, load_ohms: f64) -> Group {
    let mut parts = TRANSISTOR
        .elements(
            devices::Polarity::Npn,
            devices::Placement {
                collector: 1,
                base: 2,
                emitter: 3,
                ids: [1, 2, 3, 4],
            },
            SPICE_ROOM,
        )
        .unwrap()
        .to_vec();
    parts.extend(devices::zener([5, 6, 7], 0, 2, 4, 5.1, 1e-12, SPICE_ROOM).unwrap());
    for (id, a, b, model) in [
        (8, 1, 0, Model::Voltage { volts: vin }),
        (9, 1, 2, Model::Resistor { ohms: 1000. }),
        (10, 3, 0, Model::Resistor { ohms: load_ohms }),
    ] {
        parts.push(Element { id, a, b, model });
    }
    groups(80, 1, &parts, &[0]).unwrap().remove(0)
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn series_regulator_line_and_load_regulation_agree_with_ngspice() {
    let version = version();
    let cases = [(8., 1000.), (10., 1000.), (12., 1000.), (10., 500.)];
    let mut cards = String::new();
    for (k, (vin, load)) in cases.iter().enumerate() {
        cards.push_str(&format!(
            "VIN{k} IN{k} 0 DC {vin:e}\nRB{k} IN{k} B{k} 1k\nDF{k} 0 B{k} DJ\nDB{k} B{k} Z{k} DJ\n\
             VZ{k} Z{k} 0 DC 5.1\nQ{k} IN{k} B{k} OUT{k} QN\nRL{k} OUT{k} 0 {load:e}\n"
        ));
    }
    let names: Vec<String> = (0..cases.len())
        .flat_map(|k| [format!("v(out{k})"), format!("v(b{k})")])
        .collect();
    let deck = format!(
        "Lince generated series regulator\n{cards}\
         .model QN NPN(IS=1e-14 BF=100 BR=1)\n\
         .model DJ D(IS=1e-12)\n\
         .options temp=27 tnom=27\n\
         .control\n\
         set numdgt=12\n\
         op\n\
         print {}\n\
         quit\n\
         .endc\n\
         .end\n",
        names.join(" ")
    );
    let reference = ngspice::read_print(&batch(&deck)).expect("the print block");
    let mut outputs = Vec::new();
    for (k, &(vin, load)) in cases.iter().enumerate() {
        let native = native_regulator(vin, load);
        let label = |what: &str| format!("{what} at {vin} V into {load} Ω, {version}");
        close(
            &label("output"),
            native.volts(3).unwrap(),
            reference[&format!("v(out{k})")],
            1e-4,
        );
        close(
            &label("zener"),
            native.volts(2).unwrap(),
            reference[&format!("v(b{k})")],
            1e-4,
        );
        outputs.push(reference[&format!("v(out{k})")]);
    }
    // ngspice's own line and load regulation, as the device test states them.
    assert!(outputs[2] - outputs[0] < 0.01 * outputs[0]);
    assert!(outputs[1] - outputs[3] < 0.02 * outputs[1]);
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn thermistor_divider_agrees_with_ngspice_evaluating_the_b_equation() {
    let version = version();
    let ntc = devices::Thermistor {
        r0_ohms: 10_000.,
        t0_kelvin: 298.15,
        beta_kelvin: 3950.,
    };
    let temperatures = [273.15, 298.15, 323.15, 358.15];
    // ngspice evaluates the B equation itself, from the parameters, not from Lince's ohms.
    let mut cards = String::from("V1 IN 0 DC 5\n");
    for (k, kelvin) in temperatures.iter().enumerate() {
        cards.push_str(&format!(
            "R{k} IN O{k} 10k\nRT{k} O{k} 0 r={{10k*exp(3950*(1/{kelvin}-1/298.15))}}\n"
        ));
    }
    let names: Vec<String> = (0..temperatures.len())
        .map(|k| format!("v(o{k})"))
        .collect();
    let deck = format!(
        "Lince generated thermistor dividers\n{cards}\
         .control\n\
         set numdgt=12\n\
         op\n\
         print {}\n\
         quit\n\
         .endc\n\
         .end\n",
        names.join(" ")
    );
    let reference = ngspice::read_print(&batch(&deck)).expect("the print block");
    for (k, &kelvin) in temperatures.iter().enumerate() {
        let thermistor = ntc.at(devices::Conditions { kelvin }).unwrap();
        let native = groups(
            80,
            1,
            &[
                Element {
                    id: 1,
                    a: 1,
                    b: 0,
                    model: Model::Voltage { volts: 5. },
                },
                Element {
                    id: 2,
                    a: 1,
                    b: 2,
                    model: Model::Resistor { ohms: 10_000. },
                },
                Element {
                    id: 3,
                    a: 2,
                    b: 0,
                    model: thermistor,
                },
            ],
            &[0],
        )
        .unwrap()
        .remove(0);
        close(
            &format!("divider at {kelvin} K, {version}"),
            native.volts(2).unwrap(),
            reference[&format!("v(o{k})")],
            1e-6,
        );
    }
    // At 25 °C the thermistor equals its partner: half supply.
    close("25 °C", reference["v(o1)"], 2.5, 1e-9);
}
