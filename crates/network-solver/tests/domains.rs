use lince_network_solver::domains::{Domain, Registry, fixtures};

#[test]
fn b54_closed_forms_at_start_and_multiple_later_times() {
    let cases: &[(fixtures::Sample, u64)] = &[
        (fixtures::rc, 1_000_000),
        (fixtures::cooling, 1_000_000_000),
        (fixtures::flywheel, 1_000_000_000),
        (fixtures::spring, 1_000_000_000),
        (fixtures::tanks, 1_000_000_000),
        (fixtures::stock, 1_000_000_000),
    ];
    for &(sample, unit) in cases {
        for ns in [0, unit / 4, unit, 3 * unit] {
            for reading in sample(ns).unwrap() {
                assert!(reading.within_tolerance(), "{ns} ns: {reading:?}");
            }
        }
    }
}

#[test]
fn only_registered_models_fill_cells() {
    let mut registry = Registry::delivered();
    assert_eq!(registry.models(Domain::Electrical).count(), 7);
    assert_eq!(registry.models(Domain::Thermal).count(), 2);
    assert!(registry.models(Domain::Rotation).next().is_none());
    let mut signals: Vec<_> = registry
        .models(Domain::Signal)
        .map(|model| model.id)
        .collect();
    signals.sort_unstable();
    assert_eq!(signals, ["gate", "lamp", "movement-contact/1", "occupied"]);
    let model = *registry.models(Domain::Stock).next().unwrap();
    registry.remove(Domain::Stock, model.id);
    assert!(registry.models(Domain::Stock).next().is_none());
    registry.register(model);
    assert_eq!(registry.models(Domain::Stock).count(), 1);
    let bench = registry.exhibit(Domain::Electrical).unwrap();
    assert_eq!(bench.title, "Divider bench");
    for reading in (bench.sample)(bench.sample_ns).unwrap() {
        assert!(reading.within_tolerance(), "{reading:?}");
    }
}
