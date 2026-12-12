use lince_ecad::{functional::Movement, powered::gate_state};
use lince_network_solver::domains::{Domain, Registry};

#[test]
fn signal_descriptions_include_the_assumptions_used_by_the_devices() {
    let registry = Registry::delivered();
    for (id, assumptions) in [
        ("occupied", ["Boolean", "instantaneous"]),
        ("movement-contact/1", ["1 m", "100 ms"]),
        ("gate", ["3 V", "1.5 V"]),
        ("lamp", ["nonnegative", "luminous flux"]),
    ] {
        let provider = registry
            .models(Domain::Signal)
            .find(|m| m.id == id)
            .unwrap();
        for assumption in assumptions {
            assert!(
                provider.validity.contains(assumption),
                "{id} omits {assumption}"
            );
        }
    }
}

#[test]
fn movement_expires_at_100_ms_from_the_last_entry_and_the_gate_retains_state() {
    let mut motion = Movement::default();
    assert!(!motion.sample(0, -1., 0.).unwrap());
    assert!(motion.sample(0, 0., 1.).unwrap());
    assert!(motion.sample(99_999_999, 2., 0.).unwrap());
    assert!(!motion.sample(100_000_000, 2., 0.).unwrap());
    assert!(motion.sample(100_000_000, 0., 1.).unwrap());
    assert!(motion.sample(150_000_000, -0.05, 1.).unwrap());
    assert!(motion.sample(249_999_999, 2., 0.).unwrap());
    assert!(!motion.sample(250_000_000, 2., 0.).unwrap());

    let mut on = false;
    for (volts, expected) in [(2., false), (3., true), (2., true), (1.5, false)] {
        on = gate_state(on, volts);
        assert_eq!(on, expected, "gate at {volts} V");
    }
}
