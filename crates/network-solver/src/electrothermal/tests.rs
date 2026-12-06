use super::*;
use std::cell::Cell;

fn never() -> bool {
    false
}

fn short() -> Protocol {
    Protocol {
        frame_ns: 20_000_000,
        end_ns: 4_000_000_000,
        events: vec![(2_000_000_000, Event::Load(12.))],
    }
}

#[test]
fn the_circuit_and_its_ladder_are_one_group() {
    let device = Device::default();
    let elements = device.elements(0, true, 24., 0., 0.).unwrap();
    let found = groups(AUTHORITY, 1, &elements, &[0]).unwrap();
    assert_eq!(found.len(), 1);
    // Nets 1, 2, 3, 10 and 11; branches of the supply, the timer, the capacity and ambient.
    assert_eq!(found[0].unknowns(), 9);
    let ids = Ids::at(0).unwrap();
    let g = &found[0];
    // At the first instant the timer is empty and the device at ambient.
    let lamp = g.volts(2).unwrap();
    let loss = lamp * lamp / 24.;
    assert!((g.amps(ids.heat[1]).unwrap() - loss).abs() < 1e-9);
    assert!(g.volts(ids.device_node).unwrap().abs() < 1e-12);
}

#[test]
fn a_heat_element_needs_a_lossy_source_in_its_group() {
    let device = Device::default();
    let mut elements = device.elements(0, true, 24., 0., 0.).unwrap();
    let ids = Ids::at(0).unwrap();
    let heat = |source| Element {
        id: 99,
        a: 0,
        b: 10,
        model: Model::Heat { source },
    };
    let mut unknown = elements.clone();
    unknown.push(heat(77));
    assert_eq!(
        groups(AUTHORITY, 1, &unknown, &[0]).err(),
        Some(Error::UnknownPort)
    );
    let mut storage = elements.clone();
    storage.push(heat(ids.timer_capacitor));
    assert_eq!(
        groups(AUTHORITY, 1, &storage, &[0]).err(),
        Some(Error::InvalidModel)
    );
    // A ladder on a datum of its own would put two references in one group.
    for e in elements.iter_mut() {
        if e.id == ids.capacity || e.id == ids.ambient || ids.heat.contains(&e.id) {
            if e.a == 0 {
                e.a = 50;
            }
            if e.b == 0 {
                e.b = 50;
            }
        }
    }
    assert_eq!(
        groups(AUTHORITY, 1, &elements, &[0, 50]).err(),
        Some(Error::MultipleReferences)
    );
    // The source cannot leave while its heat element stays, and a heat element is not retargeted.
    let mut g = device.group(0, true, 24., 0., 0.).unwrap();
    let before = g.get_state();
    assert_eq!(
        g.remove(g.revision(), ids.load).err(),
        Some(Error::UnknownPort)
    );
    assert_eq!(
        g.edit(
            g.revision(),
            ids.heat[1],
            Model::Heat { source: ids.switch }
        )
        .err(),
        Some(Error::InvalidModel)
    );
    assert_eq!(g.get_state(), before);
}

#[test]
fn a_diode_maps_its_forward_loss() {
    let elements = [
        Element {
            id: 1,
            a: 0,
            b: 1,
            model: Model::Current { amps: 1e-3 },
        },
        Element {
            id: 2,
            a: 1,
            b: 0,
            model: Model::Diode {
                saturation_amps: 1e-14,
                thermal_volts: 0.025_85,
            },
        },
        Element {
            id: 3,
            a: 0,
            b: 2,
            model: Model::Heat { source: 2 },
        },
        Element {
            id: 4,
            a: 2,
            b: 0,
            model: Model::Resistor { ohms: 50. },
        },
    ];
    let g = groups(AUTHORITY, 1, &elements, &[0]).unwrap().remove(0);
    let v = g.volts(1).unwrap();
    let loss = v * g.amps(2).unwrap();
    assert!((g.amps(3).unwrap() - loss).abs() < 1e-12);
    // The excess of a pure thermal resistance is loss times resistance, exactly at DC.
    assert!((g.volts(2).unwrap() - 50. * loss).abs() < 1e-9);
}

#[test]
fn a_load_step_matches_the_reference_and_balances() {
    let run = run(&Device::default(), &load_step(), Quota::default(), never).unwrap();
    assert_eq!(run.stopped, None);
    assert_eq!(run.reached_ns, 40_000_000_000);
    assert_eq!(run.frames, 2000);
    assert!(run.within_reference(), "{} K", run.max_error_k);
    let b = run.balance;
    assert!(b.holds(), "{b:?}");
    assert!(b.electrical_residual_j().abs() <= b.tolerance_j());
    assert!(b.thermal_residual_j().abs() <= b.tolerance_j());
    assert!(b.total_residual_j().abs() <= b.tolerance_j());
    // The heat follows the load: 12 Ω dissipates about twice what 24 Ω does.
    let before = run
        .samples
        .iter()
        .find(|s| s.time_ns == 20_000_000_000)
        .unwrap();
    let after = run
        .samples
        .iter()
        .rfind(|s| s.time_ns == 20_000_000_000)
        .unwrap();
    assert!((after.heat_w / before.heat_w - 2.).abs() < 0.01);
    assert!((after.heat_w - after.reference_heat_w).abs() < 1e-3 * after.reference_heat_w);
    // The temperature is continuous through the step and keeps rising after it.
    assert!((after.kelvin - before.kelvin).abs() < 1e-9);
    let end = run.at(40_000_000_000).unwrap();
    assert!(end.kelvin > after.kelvin + 10.);
    assert!(end.kelvin < Device::default().limit_k);
    assert!(run.unknowns <= Quota::default().unknowns);
    assert!(run.checkpoint_bytes < 2048);
}

#[test]
fn the_frame_does_not_change_the_answer_beyond_the_bound() {
    let device = Device::default();
    let mut reached = vec![];
    for frame_ns in [10_000_000, 20_000_000, 40_000_000] {
        let protocol = Protocol {
            frame_ns,
            ..short()
        };
        let r = run(&device, &protocol, Quota::default(), never).unwrap();
        assert!(r.within_reference(), "{frame_ns} ns: {} K", r.max_error_k);
        assert!(r.balance.holds(), "{frame_ns} ns: {:?}", r.balance);
        reached.push(r.at(4_000_000_000).unwrap().kelvin);
    }
    let spread = reached.iter().copied().fold(f64::MIN, f64::max)
        - reached.iter().copied().fold(f64::MAX, f64::min);
    assert!(spread < 0.01, "{reached:?}");
}

#[test]
fn opening_the_switch_leaves_only_the_timer_discharge() {
    let device = Device::default();
    let protocol = Protocol {
        frame_ns: 20_000_000,
        end_ns: 6_000_000_000,
        events: vec![(3_000_000_000, Event::Switch(false))],
    };
    let r = run(&device, &protocol, Quota::default(), never).unwrap();
    assert!(r.within_reference(), "{} K", r.max_error_k);
    assert!(r.balance.holds(), "{:?}", r.balance);
    let end = r.at(6_000_000_000).unwrap();
    assert!(end.heat_w < 0.01, "{} W", end.heat_w);
    assert!(end.lost_w > 0.5, "{} W", end.lost_w);
}

#[test]
fn a_glow_has_only_its_authored_light() {
    let glow = Glow {
        on: true,
        lumens: 800.,
    };
    let device = Device::default();
    let lit = run(&device, &short(), Quota::default(), never).unwrap();
    let dark_glow = Glow { on: false, ..glow };
    let dark = run(&device, &short(), Quota::default(), never).unwrap();
    assert_eq!(lit.fingerprint, dark.fingerprint);
    assert_eq!(lit.balance, dark.balance);
    assert_eq!(glow.light_lumens(), 800.);
    assert_eq!(dark_glow.light_lumens(), 0.);
    assert_eq!(glow.heat_w(), 0.);
    assert_eq!(glow.bind_radiation(), Err(Error::IncompatibleState));
}

#[test]
fn a_replay_is_identical() {
    let device = Device::default();
    let a = run(&device, &short(), Quota::default(), never).unwrap();
    let b = run(&device, &short(), Quota::default(), never).unwrap();
    assert_eq!(a, b);
}

#[test]
fn cancellation_and_quota_keep_honest_partial_evidence() {
    let device = Device::default();
    let asked = Cell::new(0_u32);
    let cancel = || {
        asked.set(asked.get() + 1);
        asked.get() > 40
    };
    let cancelled = run(&device, &short(), Quota::default(), cancel).unwrap();
    let Some(Stop::Cancelled { at_ns }) = cancelled.stopped else {
        panic!("{:?}", cancelled.stopped);
    };
    assert!(at_ns < 4_000_000_000);
    assert_eq!(cancelled.reached_ns, at_ns);
    assert!(cancelled.balance.holds(), "{:?}", cancelled.balance);
    let quota = Quota {
        steps: 30,
        ..Quota::default()
    };
    let limited = run(&device, &short(), quota, never).unwrap();
    assert!(matches!(limited.stopped, Some(Stop::Quota { .. })));
    assert!(limited.reached_ns < 4_000_000_000);
    assert!(limited.balance.holds(), "{:?}", limited.balance);
    let frames = Quota {
        frames: 100,
        ..Quota::default()
    };
    assert_eq!(
        run(&device, &short(), frames, never).err(),
        Some(Error::ResourceLimit)
    );
    let unknowns = Quota {
        unknowns: 4,
        ..Quota::default()
    };
    assert_eq!(
        run(&device, &short(), unknowns, never).err(),
        Some(Error::ResourceLimit)
    );
}

#[test]
fn outside_the_envelope_is_refused_or_stopped() {
    let hot = Device {
        film_k_per_w: 100.,
        capacity_j_per_k: 0.1,
        ..Device::default()
    };
    let r = run(&hot, &short(), Quota::default(), never).unwrap();
    assert!(matches!(r.stopped, Some(Stop::OutOfRange { .. })));
    let thick = Device {
        biot: 0.2,
        ..Device::default()
    };
    assert_eq!(
        run(&thick, &short(), Quota::default(), never).err(),
        Some(Error::IncompatibleState)
    );
    // Equal electrical and thermal time constants are outside the reference.
    let resonant = Device {
        film_k_per_w: 1.,
        capacity_j_per_k: 1.,
        ..Device::default()
    };
    assert_eq!(
        Reduction::new(&resonant, true, 24., 0., 0.).err(),
        Some(Error::IncompatibleState)
    );
    let off_grid = Protocol {
        events: vec![(1_000_000_001, Event::Load(12.))],
        ..short()
    };
    assert_eq!(
        run(&Device::default(), &off_grid, Quota::default(), never).err(),
        Some(Error::InvalidModel)
    );
    let bad_load = Protocol {
        events: vec![(1_000_000_000, Event::Load(0.1))],
        ..short()
    };
    assert_eq!(
        run(&Device::default(), &bad_load, Quota::default(), never).err(),
        Some(Error::InvalidModel)
    );
}

#[test]
fn another_occurrence_is_untouched() {
    let device = Device::default();
    let mut both = device.elements(0, true, 24., 0., 0.).unwrap();
    both.extend(device.elements(100, true, 24., 0., 0.).unwrap());
    let mut pair = groups(AUTHORITY, 1, &both, &[0, 100]).unwrap();
    assert_eq!(pair.len(), 2);
    let a = Ids::at(0).unwrap();
    pair[0].advance_to(1_000_000_000).unwrap();
    let revision = pair[0].revision();
    pair[0]
        .edit(revision, a.load, Model::Resistor { ohms: 12. })
        .unwrap();
    pair[0].advance_to(2_000_000_000).unwrap();
    pair[1].advance_to(2_000_000_000).unwrap();
    let mut alone = device.group(100, true, 24., 0., 0.).unwrap();
    alone.advance_to(2_000_000_000).unwrap();
    assert_eq!(pair[1].get_state(), alone.get_state());
    assert_ne!(
        pair[0].get_state().fingerprint(),
        alone.get_state().fingerprint()
    );
}

#[test]
fn the_reduction_maps_state_both_ways() {
    let device = Device::default();
    let ids = Ids::at(0).unwrap();
    let mut g = device.group(0, true, 24., 0., 0.).unwrap();
    g.advance_to(3_000_000_000).unwrap();
    let (vc, excess) = (
        g.volts(ids.timer_node).unwrap(),
        g.volts(ids.device_node).unwrap(),
    );
    let reduced = Reduction::new(&device, true, 24., vc, excess).unwrap();
    let (rv, rx) = reduced.storage(0.);
    assert!((rv - vc).abs() < 1e-12 && (rx - excess).abs() < 1e-12);
    let back = device.group(0, true, 24., vc, excess).unwrap();
    assert!((back.volts(ids.timer_node).unwrap() - vc).abs() < 1e-12);
    assert!((back.volts(ids.device_node).unwrap() - excess).abs() < 1e-12);
    let heat = ids
        .heat
        .iter()
        .map(|&id| back.amps(id).unwrap())
        .sum::<f64>();
    assert!((heat - reduced.heat_w(0.)).abs() < 1e-9 * heat);
    // The reduction's energy accounts close on themselves: supply = timer change + heat.
    let s = 2.;
    let timer = 0.5 * device.timer_farads * (reduced.timer_volts(s).powi(2) - vc * vc);
    assert!((reduced.supply_j(s) - timer - reduced.heat_j(s)).abs() < 1e-8);
}

#[test]
fn the_domain_exhibit_holds_at_several_times() {
    for ns in [0, 500_000_000, 5_000_000_000, 30_000_000_000] {
        for reading in exhibit(ns).unwrap() {
            assert!(reading.within_tolerance(), "{ns} ns: {reading:?}");
        }
    }
}
