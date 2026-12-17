//! Ailuros 13 and Fidelity: the sampled receiver and driven switch, the boundary an equivalent
//! covers, and a functional binding that names everything crossing it.
use lince_ecad::{
    Document,
    equivalent::{Equivalent, Terminals, identify_at},
    functional::{Direction, Package, bind_model},
    powered::{DrivenSwitch, Receiver, gate_state},
};
use lince_network_solver::{Element, Model, groups};

/// `sampled_gate`: five 1 ms samples through declared thresholds, a finite-resistance switch
/// driven on the next microstep, and no guessed level when the controller is unpowered.
#[test]
fn sampled_gate() {
    let mut receiver = Receiver::new(1.5, 3.0, false).expect("declared thresholds");
    let levels: Vec<bool> = [2.8, 3.0, 2.8, 1.5, 2.8]
        .into_iter()
        .map(|volts| receiver.sample(volts))
        .collect();
    assert_eq!(
        levels,
        [false, true, true, false, false],
        "high at or above 3.0 V, low at or below 1.5 V, otherwise retain"
    );
    assert!(Receiver::new(3.0, 1.5, false).is_err(), "a reversed window");

    // The switch the level drives: 5 V across a 100 Ω load.
    let switch = DrivenSwitch::B44;
    let components = [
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
            model: Model::Resistor { ohms: 100. },
        },
        Element {
            id: 3,
            a: 2,
            b: 0,
            model: switch.model(false),
        },
    ];
    let mut group = groups(13, 1, &components, &[0])
        .expect("one connected group")
        .remove(0);
    group.advance_to(1_000_000).expect("the first microstep");
    let open = group.amps(2).expect("the load current").abs();
    assert!(
        (open - 5. / (100. + switch.off_ohms)).abs() < 1e-6,
        "open: {open} A"
    );

    // The level is applied to the next microstep, not to the step just solved.
    switch
        .drive(&mut group, 3, true)
        .expect("the receiver drives the switch");
    assert!(
        (group.amps(2).unwrap().abs() - open).abs() < 1e-12,
        "the solved step is unchanged by the pending edit"
    );
    group.advance_to(2_000_000).expect("the next microstep");
    let closed = group.amps(2).expect("the load current").abs();
    assert!(
        (closed - 5. / (100. + switch.on_ohms)).abs() < 1e-6,
        "closed: {closed} A against 5/(100 + 0.1)"
    );
    assert!((switch.ohms(true) - 0.1).abs() < 1e-12);
    assert!((switch.ohms(false) - 1e12).abs() < 1.0);

    // Restore after the second sample and repeat, then remove the controller supply.
    let mut again = Receiver::new(1.5, 3.0, false).unwrap();
    assert!(!again.sample(2.8));
    assert!(again.sample(3.0));
    assert_eq!(
        again.powered_sample(2.8, true),
        Some(true),
        "the same sequence repeats"
    );
    assert_eq!(
        again.powered_sample(1.5, false),
        None,
        "an unavailable input has no valid logic level"
    );
    assert_eq!(again.unpowered(), None, "the declared unpowered state");
    assert!(again.state, "and the sample never reached the state");

    // The B44 gate stays as the regression.
    assert!(gate_state(false, 3.0));
    assert!(!gate_state(false, 2.8));
    assert!(gate_state(true, 2.0));
    assert!(!gate_state(true, 1.5));
}

/// An equivalent states which terminals, conditions, loads and studies it covers, and refuses a
/// request outside that boundary instead of extrapolating.
#[test]
fn an_equivalent_states_what_it_covers_and_what_it_refuses() {
    let fitted = Equivalent::identify().expect("the B44 port");
    assert!((fitted.series_ohm - 0.2).abs() < 1e-5);
    assert_eq!(fitted.covers.terminals, ["LAMP+", "LAMP\u{2212}"]);
    assert_eq!(fitted.covers.analyses, ["operating-point"]);
    assert_eq!(fitted.covers.loads, (50., 400.));
    assert_eq!(fitted.covers.frequencies, None, "this fit is DC only");
    assert!(fitted.covers.conditions.contains("5 V supply"));

    let refused = fitted
        .refuses("average battery power")
        .expect("an output-only equivalent cannot answer it");
    assert!(refused.contains("LAMP+"), "{refused}");
    assert!(refused.contains("detailed circuit"), "{refused}");
    assert!(fitted.refuses("a transient after the step").is_some());
    assert!(fitted.refuses("the frequency response").is_some());
    assert!(
        fitted.refuses("the port voltage at 150 ohms").is_none(),
        "a covered request is not refused"
    );

    // Any two terminals over any window inside the measurable range.
    let named = Terminals(vec!["OUT".into(), "RET".into()]);
    let narrow = identify_at(&named, (60., 300.)).expect("a narrower window");
    assert_eq!(narrow.covers.terminals, ["OUT", "RET"]);
    assert_eq!(narrow.covers.loads, (60., 300.));
    assert!((narrow.series_ohm - fitted.series_ohm).abs() < 1e-5);
    assert!(
        identify_at(&named, (5., 300.)).is_err(),
        "outside the fixture's measurable range"
    );
    assert!(identify_at(&named, (300., 60.)).is_err(), "a reversed window");
    assert!(
        identify_at(&Terminals(vec!["ONE".into()]), (60., 300.)).is_err(),
        "a two-terminal fit needs two terminals"
    );
}

/// A functional binding is general: any model name over any declared ports, with every output
/// crossing the boundary named, and the B43 movement contact kept as the regression.
#[test]
fn a_bound_model_names_its_outputs() {
    let mut d = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let revision = d.revision();
    d.edit(revision, Package::expose_b43_movement).unwrap();

    let bound = bind_model(
        &d,
        1,
        "contact-timer/2",
        &[("movement", Direction::In), ("out", Direction::Out)],
    )
    .expect("the boundary binds");
    assert_eq!(bound.model(), "contact-timer/2");
    assert_eq!(bound.outputs(), ["out"], "everything crossing the boundary");
    assert_eq!(bound.ports().len(), 2);
    let reopened = Package::reopen(&bound.save().unwrap()).expect("it reopens");
    assert_eq!(reopened.outputs(), ["out"]);
    assert_eq!(reopened.model(), "contact-timer/2");
    assert_eq!(reopened.probe(&d, "out").unwrap().pin.instance, 6);

    assert!(
        bind_model(&d, 1, "x/1", &[("absent", Direction::In)]).is_err(),
        "a port the module does not expose"
    );
    assert!(
        bind_model(&d, 1, "x/1", &[("out", Direction::Terminal)]).is_err(),
        "a physical terminal is not a signal boundary"
    );
    assert!(bind_model(&d, 1, "", &[("out", Direction::Out)]).is_err());

    // The prepared B43 package still binds and still names its output.
    let fixture = Package::fixture().expect("the B43 regression");
    assert_eq!(fixture.outputs(), ["out"]);
    assert_eq!(fixture.model(), "movement-contact/1");
}
