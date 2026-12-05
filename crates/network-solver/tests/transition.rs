use lince_network_solver::{Error, transition::*};
#[test]
fn timer_transfer_is_continuous_and_once() {
    let build = || {
        Occurrence::new(
            7,
            3,
            1e3,
            5.,
            Load::Capacitor { farads: 1e-6 },
            0,
            0,
            Some(600_000),
        )
        .unwrap()
    };
    let mut a = build();
    let mut uninterrupted = build();
    a.advance(300_000).unwrap();
    let b = a.boundary();
    a.transfer(b, Fidelity::Reduced, 1).unwrap();
    assert_eq!(b.storage, a.boundary().storage);
    assert_eq!(a.transfer(b, Fidelity::Detailed, 4), Err(Error::Stale));
    a.advance(600_000).unwrap();
    let b = a.boundary();
    assert_eq!(b.delivered, 1);
    assert_eq!(
        a.transfer(b, Fidelity::Detailed, 1),
        Err(Error::ResourceLimit)
    );
    a.transfer(b, Fidelity::Detailed, 4).unwrap();
    a.advance(1_000_000).unwrap();
    uninterrupted.advance(1_000_000).unwrap();
    assert!((a.boundary().storage - uninterrupted.boundary().storage).abs() < 0.001);
    assert_eq!(a.boundary().delivered, 1);
}
#[test]
fn averaged_pwm_skips_carrier_work() {
    let build = || {
        Occurrence::new(
            7,
            3,
            1.,
            5.,
            Load::Inductor { henries: 0.01 },
            10_000,
            4000,
            None,
        )
        .unwrap()
    };
    let mut a = build();
    let mut reference = build();
    a.advance(50_000).unwrap();
    a.transfer(a.boundary(), Fidelity::Reduced, 1).unwrap();
    let averaged = a.advance(1_000_000).unwrap();
    let fine = reference.advance(1_000_000).unwrap();
    assert!(averaged < fine);
    assert!((a.boundary().storage - reference.boundary().storage).abs() < 0.006);
    println!("accepted solves: detailed {fine}, reduced {averaged}");
}
