//! A digital part on arbitrary terminals of one network (Ailuros 13: mixed signal). Every
//! expected instant, level and code is worked out here from the circuit values, not read back
//! from the part.
use lince_mixed_signal::{
    Logic, OutputStage,
    mapped::{Mapped, Pin, Reading, Refusal, Sampled, Terminal},
};
use lince_network_solver::{Element, Model, Node};

const RET: Node = 900;
const SUPPLY: Node = 41;
const DRIVE: Node = 17;
const SENSE: Node = 503;

fn element(id: u64, a: Node, b: Node, model: Model) -> Element {
    Element { id, a, b, model }
}
fn terminal(name: &str, node: Node, pin: Pin) -> Terminal {
    Terminal {
        name: name.to_owned(),
        node,
        pin,
    }
}
fn push_pull(on_ohms: f64, initial: Logic) -> Pin {
    Pin::Output {
        stage: OutputStage::PushPull,
        on_ohms,
        off_ohms: OFF,
        initial,
    }
}
const ON: f64 = 10.;
const OFF: f64 = 1e9;
const SCHMITT: Pin = Pin::Input {
    low_volts: 1.5,
    high_volts: 3.0,
};

/// 5 V, an output on DRIVE, 1 kΩ from DRIVE to SENSE and 1 µF from SENSE to RET.
fn rc_part(extra: Vec<Terminal>) -> Mapped {
    let mut terminals = vec![
        terminal("clk", DRIVE, push_pull(ON, Logic::Low)),
        terminal("in", SENSE, SCHMITT),
    ];
    terminals.extend(extra);
    Mapped::new(
        7,
        1,
        &[
            element(1, SUPPLY, RET, Model::Voltage { volts: 5. }),
            element(2, DRIVE, SENSE, Model::Resistor { ohms: 1000. }),
            element(
                3,
                SENSE,
                RET,
                Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 0.,
                },
            ),
        ],
        RET,
        SUPPLY,
        terminals,
    )
    .unwrap()
}

/// The Thevenin source the capacitor sees when the output is High or Low, and τ.
fn thevenin() -> (f64, f64, f64) {
    let high = 5. * OFF / (ON + OFF);
    let low = 5. * ON / (ON + OFF);
    let tau = (1000. + ON * OFF / (ON + OFF)) * 1e-6;
    (high, low, tau)
}
/// When an exponential from `from` towards `target` reaches `level`, in seconds.
fn reach(from: f64, target: f64, level: f64, tau: f64) -> f64 {
    tau * ((from - target) / (level - target)).ln()
}
fn relax(from: f64, target: f64, seconds: f64, tau: f64) -> f64 {
    target + (from - target) * (-seconds / tau).exp()
}

#[test]
fn a_clock_through_an_rc_reaches_a_schmitt_input_at_the_analytic_instants() {
    const START: u64 = 1_000_000;
    const PERIOD: u64 = 20_000_000;
    const HIGH: u64 = 10_000_000;
    let mut part = rc_part(Vec::new());
    assert_eq!(part.level("in").unwrap(), Logic::Low, "0 V reads low");
    part.clock("clk", START, PERIOD, HIGH, 3).unwrap();
    let log = part.run_to(START + 3 * PERIOD).unwrap();

    // The capacitor relaxes towards the Low source until the first rise, then alternates.
    let (high, low, tau) = thevenin();
    let mut volts = relax(0., low, START as f64 * 1e-9, tau);
    let mut expected = Vec::new();
    for k in 0..3 {
        let rise = (START + k * PERIOD) as f64 * 1e-9;
        expected.push((rise + reach(volts, high, 3.0, tau), Logic::High));
        volts = relax(volts, high, HIGH as f64 * 1e-9, tau);
        let fall = rise + HIGH as f64 * 1e-9;
        expected.push((fall + reach(volts, low, 1.5, tau), Logic::Low));
        volts = relax(volts, low, (PERIOD - HIGH) as f64 * 1e-9, tau);
    }
    let input = part.terminal("in").unwrap();
    assert_eq!(log.len(), expected.len(), "{log:?}");
    for (seen, (seconds, level)) in log.iter().zip(&expected) {
        assert_eq!(seen.terminal, input);
        assert_eq!(seen.reading, Reading::Level(*level));
        let error = (seen.at_ns as f64 * 1e-9 - seconds).abs();
        assert!(error < 2e-6, "{seen:?} against {seconds} s: {error} s");
    }
    // The first rise is 0.925 ms after the clock edge: τ ln 2.5, not the edge itself.
    assert!(log[0].at_ns > START + 900_000);

    // The same run asked for in 1 ms frames reports the same instants.
    let mut framed = rc_part(Vec::new());
    framed.clock("clk", START, PERIOD, HIGH, 3).unwrap();
    let mut pieces = Vec::new();
    let mut to = 0;
    while to < START + 3 * PERIOD {
        to += 1_000_000;
        pieces.extend(framed.run_to(to).unwrap());
    }
    assert_eq!(pieces, log);
    assert_eq!(framed.checkpoint(), part.checkpoint());

    // A clock is refused whole: a high time outside the period, or on an input.
    assert!(matches!(
        part.clock("clk", part.now(), 10, 10, 1),
        Err(Refusal::InvalidPin { .. })
    ));
    assert_eq!(
        part.clock("in", part.now(), 10, 5, 1),
        Err(Refusal::WrongKind {
            terminal: String::from("in"),
            needs: "an output"
        })
    );
}

#[test]
fn a_conversion_reports_the_sample_instant_after_its_delay() {
    const DELAY: u64 = 200_000;
    let mut part = rc_part(vec![
        terminal(
            "adc",
            SENSE,
            Pin::Converter {
                bits: 10,
                full_scale_volts: 5.,
                delay_ns: DELAY,
            },
        ),
        // A 3-bit converter on the supply, whose full scale is below 5 V, saturates.
        terminal(
            "rail",
            SUPPLY,
            Pin::Converter {
                bits: 3,
                full_scale_volts: 2.,
                delay_ns: 1,
            },
        ),
    ]);
    part.drive(1_000_000, "clk", Logic::High).unwrap();
    part.convert(1_500_000, "adc").unwrap();
    // The output falls between the sample and the delivery, and a second conversion follows.
    part.drive(1_520_000, "clk", Logic::Low).unwrap();
    part.convert(1_560_000, "adc").unwrap();
    part.convert(1_560_000, "rail").unwrap();
    let log = part.run_to(2_000_000).unwrap();
    let codes: Vec<&Sampled> = log
        .iter()
        .filter(|s| matches!(s.reading, Reading::Code { .. }))
        .collect();

    let (high, low, tau) = thevenin();
    let at_rise = relax(0., low, 1e-3, tau);
    let sampled = relax(at_rise, high, 0.5e-3, tau);
    let at_fall = relax(at_rise, high, 0.52e-3, tau);
    let second = relax(at_fall, low, 0.04e-3, tau);
    let ideal = |volts: f64| volts / 5. * 1024.;
    // Neither sample sits near a code boundary, so the floor is unambiguous.
    for volts in [sampled, second] {
        let fraction = ideal(volts).fract();
        assert!((0.05..0.95).contains(&fraction), "{volts} V");
    }
    let adc = part.terminal("adc").unwrap();
    let rail = part.terminal("rail").unwrap();
    assert_eq!(
        codes,
        [
            &Sampled {
                at_ns: 1_560_001,
                terminal: rail,
                reading: Reading::Code {
                    code: 7,
                    sampled_ns: 1_560_000
                }
            },
            &Sampled {
                at_ns: 1_700_000,
                terminal: adc,
                reading: Reading::Code {
                    code: ideal(sampled).floor() as u32,
                    sampled_ns: 1_500_000
                }
            },
            &Sampled {
                at_ns: 1_760_000,
                terminal: adc,
                reading: Reading::Code {
                    code: ideal(second).floor() as u32,
                    sampled_ns: 1_560_000
                }
            },
        ]
    );
    // The delay is real: at delivery the node no longer holds the sampled voltage.
    let delivered = relax(at_fall, low, 0.18e-3, tau);
    assert!(ideal(delivered).floor() < ideal(sampled).floor() - 10.);
    assert!(matches!(
        part.convert(2_000_000, "in"),
        Err(Refusal::WrongKind { .. })
    ));
}

/// 3.3 V, a 4.7 kΩ pull-up to LINE, an open-drain and a push-pull output on LINE and a receiver
/// reading it, on node numbers nothing about the part chose.
fn bus() -> Mapped {
    Mapped::new(
        9,
        1,
        &[
            element(30, SUPPLY, RET, Model::Voltage { volts: 3.3 }),
            element(31, SUPPLY, LINE, Model::Resistor { ohms: 4700. }),
        ],
        RET,
        SUPPLY,
        vec![
            terminal(
                "sda_out",
                LINE,
                Pin::Output {
                    stage: OutputStage::OpenDrain,
                    on_ohms: 10.,
                    off_ohms: OFF,
                    initial: Logic::High,
                },
            ),
            terminal("other", LINE, push_pull(25., Logic::Z)),
            terminal(
                "sda_in",
                LINE,
                Pin::Input {
                    low_volts: 0.8,
                    high_volts: 2.,
                },
            ),
        ],
    )
    .unwrap()
}
const LINE: Node = 7777;

/// The line voltage from the conductances to the supply and to the reference.
fn line(to_supply: &[f64], to_ret: &[f64]) -> f64 {
    let up: f64 = to_supply.iter().map(|r| 1. / r).sum();
    let down: f64 = to_ret.iter().map(|r| 1. / r).sum();
    3.3 * up / (up + down)
}

#[test]
fn pull_up_high_impedance_and_contention_on_arbitrary_terminals() {
    let mut part = bus();
    // Released and high impedance: only the pull-up and the leakage set the line.
    let released = line(&[4700., OFF, OFF], &[OFF, OFF]);
    assert!((part.volts("sda_in").unwrap() - released).abs() < 1e-9);
    assert_eq!(part.level("sda_in").unwrap(), Logic::High);
    let revision = part.group().revision();

    part.drive(1_000, "sda_out", Logic::Low).unwrap();
    part.drive(2_000, "other", Logic::High).unwrap();
    // Release both at the same instant: one revision, one reading.
    part.drive(3_000, "sda_out", Logic::High).unwrap();
    part.drive(3_000, "other", Logic::Z).unwrap();
    let input = part.terminal("sda_in").unwrap();
    let log = part.run_to(1_500).unwrap();
    assert_eq!(
        log,
        [Sampled {
            at_ns: 1_000,
            terminal: input,
            reading: Reading::Level(Logic::Low)
        }]
    );
    let pulled = line(&[4700., OFF, OFF], &[10., OFF]);
    assert!((part.volts("sda_in").unwrap() - pulled).abs() < 1e-9);

    // Contention: 25 Ω up against 10 Ω down settles between the thresholds, so the receiver
    // keeps its last reading.
    assert!(part.run_to(2_500).unwrap().is_empty());
    let fought = line(&[4700., 25., OFF], &[10., OFF]);
    assert!((0.8..2.).contains(&fought), "{fought} V");
    assert!((part.volts("sda_in").unwrap() - fought).abs() < 1e-9);
    assert_eq!(part.level("sda_in").unwrap(), Logic::Low);

    assert_eq!(
        part.run_to(4_000).unwrap(),
        [Sampled {
            at_ns: 3_000,
            terminal: input,
            reading: Reading::Level(Logic::High)
        }]
    );
    assert!((part.volts("sda_in").unwrap() - released).abs() < 1e-9);
    assert_eq!(part.group().revision(), revision + 3);

    // A checkpoint replays the same readings.
    let mut again = bus();
    let start = again.checkpoint();
    again.drive(1_000, "sda_out", Logic::Low).unwrap();
    let first = again.run_to(4_000).unwrap();
    again.restore(&start).unwrap();
    again.drive(1_000, "sda_out", Logic::Low).unwrap();
    assert_eq!(again.run_to(4_000).unwrap(), first);
}

#[test]
fn a_mapping_names_what_it_refuses() {
    let parts = [
        element(30, SUPPLY, RET, Model::Voltage { volts: 3.3 }),
        element(31, SUPPLY, LINE, Model::Resistor { ohms: 4700. }),
    ];
    let make = |terminals: Vec<Terminal>| Mapped::new(9, 1, &parts, RET, SUPPLY, terminals);
    assert_eq!(
        make(vec![terminal("x", 12345, SCHMITT)]).err(),
        Some(Refusal::UnknownNode {
            terminal: String::from("x"),
            node: 12345
        })
    );
    assert_eq!(
        make(vec![
            terminal("x", LINE, SCHMITT),
            terminal("x", LINE, SCHMITT)
        ])
        .err(),
        Some(Refusal::DuplicateTerminal(String::from("x")))
    );
    let reversed = Pin::Input {
        low_volts: 2.,
        high_volts: 0.8,
    };
    assert!(matches!(
        make(vec![terminal("x", LINE, reversed)]),
        Err(Refusal::InvalidPin { terminal, .. }) if terminal == "x"
    ));
    let shorted = Pin::Output {
        stage: OutputStage::PushPull,
        on_ohms: 10.,
        off_ohms: 10.,
        initial: Logic::Low,
    };
    assert!(matches!(
        make(vec![terminal("y", LINE, shorted)]),
        Err(Refusal::InvalidPin { terminal, .. }) if terminal == "y"
    ));
    let wide = Pin::Converter {
        bits: 25,
        full_scale_volts: 1.,
        delay_ns: 0,
    };
    assert!(matches!(
        make(vec![terminal("z", LINE, wide)]),
        Err(Refusal::InvalidPin { terminal, .. }) if terminal == "z"
    ));
    let many: Vec<Terminal> = (0..65)
        .map(|i| terminal(&format!("t{i}"), LINE, SCHMITT))
        .collect();
    assert_eq!(make(many).err(), Some(Refusal::TooManyTerminals(65)));

    let mut part = bus();
    assert!(matches!(
        part.drive(0, "sda_in", Logic::Low),
        Err(Refusal::WrongKind { .. })
    ));
    assert!(matches!(
        part.drive(0, "sda_out", Logic::X),
        Err(Refusal::InvalidPin { .. })
    ));
    assert_eq!(
        part.drive(0, "nowhere", Logic::Low),
        Err(Refusal::UnknownTerminal(String::from("nowhere")))
    );
    part.run_to(500).unwrap();
    assert_eq!(
        part.drive(400, "sda_out", Logic::Low),
        Err(Refusal::Past {
            at_ns: 400,
            now_ns: 500
        })
    );
}
