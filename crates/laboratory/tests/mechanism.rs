use lince_laboratory::mechanism::{Body, DT, Definition, JointKind, MAX_BYTES, Motor};

fn chain(count: usize) -> Definition {
    let mut m = Definition::default();
    let mut from = None;
    for _ in 0..count {
        from = Some(m.append_link(from).unwrap());
    }
    m
}

#[test]
fn the_same_five_parts_can_swing_independently_and_replay_after_reload() {
    let m = chain(5);
    let encoded = m.encode().unwrap();
    let loaded = Definition::parse(&encoded).unwrap();
    assert_eq!(loaded, m);
    let mut copies: Vec<_> = (0..20).map(|_| loaded.instantiate().unwrap()).collect();
    let start = copies[0].state(4).unwrap();
    let mut min = 0.0_f64;
    let mut max = 0.0_f64;
    for copy in &mut copies[..2] {
        copy.push(4, [0.03, 0., 0.], start.at).unwrap();
        for _ in 0..600 {
            copy.step().unwrap();
            let x = copy.state(4).unwrap().at[0];
            min = min.min(x);
            max = max.max(x);
            assert_eq!(copy.state(0).unwrap().at, [0.; 3]);
        }
    }
    assert!(max > 0.01 && min < -0.01, "{min} to {max}");
    assert_eq!(copies[0].state(4), copies[1].state(4));
    assert!(
        copies[2..]
            .iter()
            .all(|c| c.tick() == 0 && c.state(4) == Some(start))
    );
    assert_eq!(loaded.instantiate().unwrap().state(4), Some(start));
    assert_eq!(loaded.encode().unwrap(), encoded);
}

#[test]
fn change_topology_without_changing_part_identity_and_check_the_slide_limit() {
    let mut m = chain(2);
    m.bodies.swap(0, 1);
    m.joints[0].axis = [0., -2., 0.];
    m.joints[0].kind = JointKind::Prismatic;
    m.joints[0].limits = Some([0., 0.12]);
    let y = m.bodies[0].centre_m[1];
    let mut sim = m.instantiate().unwrap();
    for _ in 0..160 {
        sim.step().unwrap();
    }
    assert!((sim.state(0).unwrap().at[1] - y + 0.12).abs() < 0.002);
    assert!(sim.push(1, [1.; 3], [0.; 3]).is_err());
    for kind in [
        JointKind::Fixed,
        JointKind::Revolute,
        JointKind::Cylindrical,
        JointKind::Planar,
        JointKind::Spherical,
    ] {
        m.joints[0].kind = kind;
        m.joints[0].limits = None;
        let mut sim = Definition::parse(&m.encode().unwrap())
            .unwrap()
            .instantiate()
            .unwrap();
        sim.step().unwrap();
        assert!(sim.state(0).unwrap().at[1].is_finite());
    }
}

#[test]
fn prove_free_fall_contact_and_mass_with_no_named_mechanism() {
    let mut m = Definition::default();
    let mut ground = Body::block(8, [0., -0.05, 0.], [2., 0.1, 2.]);
    ground.fixed = true;
    let mut block = Body::block(2, [0., 1., 0.], [0.1; 3]);
    block.density_kg_m3 = 1000.;
    assert!((block.mass().kilograms - 1.).abs() < 1e-9);
    m.bodies = vec![ground, block];
    let mut sim = m.instantiate().unwrap();
    for _ in 0..40 {
        sim.step().unwrap();
    }
    let t = 40. * DT;
    assert!((sim.state(1).unwrap().at[1] - (1. - 9.81 * t * t / 2.)).abs() < 0.006);
    for _ in 0..240 {
        sim.step().unwrap();
    }
    assert!((sim.state(1).unwrap().at[1] - 0.05).abs() < 0.005);
}

#[test]
fn locked_winding_matches_heat_balance_and_cools_after_switch_off() {
    let mut m = chain(2);
    let motor = Motor::default();
    m.joints[0].motor = Some(motor);
    m.bodies[1].fixed = true;
    let mut sim = m.instantiate().unwrap();
    for _ in 0..200 {
        sim.step().unwrap();
    }
    let (r, k) = sim.drive(0).unwrap();
    assert!((r.amps - 2.5).abs() < 1e-9);
    assert!(r.mechanical_watts.abs() < 1e-9);
    assert!((r.winding_watts - 11.25).abs() < 1e-9);
    let gain = 1. - (-0.5_f64 / 25.).exp();
    assert!((k - motor.ambient_k - 11.25 / 0.5 * gain).abs() < 1e-8);
    sim.power(false);
    for _ in 0..200 {
        sim.step().unwrap();
    }
    let (off, cold) = sim.drive(0).unwrap();
    assert_eq!(off.amps, 0.);
    assert!((cold - motor.ambient_k - (k - motor.ambient_k) * (1. - gain)).abs() < 1e-8);
}

#[test]
fn voltage_drives_the_authored_hinge_and_speed_reduces_current() {
    let mut m = chain(2);
    m.gravity_m_s2 = [0.; 3];
    for volts in [-5., 5.] {
        m.joints[0].motor = Some(Motor {
            volts,
            ..Default::default()
        });
        let mut sim = m.instantiate().unwrap();
        for _ in 0..80 {
            sim.step().unwrap();
        }
        let (r, k) = sim.drive(0).unwrap();
        assert!(r.radians_per_s * volts > 0.);
        assert!(r.amps.abs() < 2.5 && r.back_emf_v * volts > 0.);
        assert!(
            (r.source_watts - r.mechanical_watts - r.winding_watts - r.loop_watts).abs() < 1e-8
        );
        assert!(k > 293.15);
        assert!(sim.state(1).unwrap().at[0] * volts > 0.);
    }
}

#[test]
fn refuse_invalid_edits_and_imports_before_any_solver_step() {
    let m = chain(2);
    let text = m.encode().unwrap();
    for invalid in [
        text.replace("/1", "/2"),
        text.replacen('{', "{\"unknown\":0,", 1),
        " ".repeat(MAX_BYTES + 1),
    ] {
        assert!(Definition::parse(&invalid).is_err());
    }
    for f in [
        (|d: &mut Definition| d.bodies[0].id = 2) as fn(&mut Definition),
        |d| d.bodies[0].friction = f64::NAN,
        |d| {
            d.bodies.remove(0);
        },
        |d| d.joints[0].axis = [0.; 3],
        |d| d.joints[0].limits = Some([2., 1.]),
        |d| d.joints[0].bodies = [1, 1],
        |d| d.gravity_m_s2[1] = f64::INFINITY,
        |d| {
            d.joints[0].motor = Some(Motor {
                winding_ohms: 0.,
                ..Default::default()
            })
        },
        |d| {
            d.joints[0].kind = JointKind::Planar;
            d.joints[0].motor = Some(Motor::default());
        },
    ] {
        let mut d = m.clone();
        f(&mut d);
        assert!(d.encode().is_err());
        assert!(d.instantiate().is_err());
    }
    let mut full = chain(64);
    let saved = full.clone();
    assert!(full.append_link(Some(64)).is_err());
    assert_eq!(saved, full);
}

#[test]
fn persistent_force_and_temporary_grab_have_separate_lifetimes() {
    let mut m = Definition {
        gravity_m_s2: [0.; 3],
        ..Default::default()
    };
    let mut load = Body::block(7, [0.; 3], [0.1; 3]);
    load.density_kg_m3 = 1000.;
    load.force_n = [2., 0., 0.];
    m.bodies.push(load);
    let copy = Definition::parse(&m.encode().unwrap()).unwrap();
    let mut sim = copy.instantiate().unwrap();
    for _ in 0..100 {
        sim.step().unwrap();
    }
    assert!((sim.state(0).unwrap().velocity[0] - 1.).abs() < 1e-5);
    sim.pull(0, [0., 0.3, 0.]).unwrap();
    for _ in 0..150 {
        sim.step().unwrap();
    }
    assert!((sim.state(0).unwrap().at[1] - 0.3).abs() < 0.001);
    sim.release();
    let before = sim.state(0).unwrap().velocity;
    for _ in 0..100 {
        sim.step().unwrap();
    }
    assert!((sim.state(0).unwrap().velocity[0] - before[0] - 1.).abs() < 1e-5);
    assert!(copy.instantiate().unwrap().state(0).unwrap().at == [0.; 3]);
    m.bodies[0].fixed = true;
    assert!(m.validate().is_err());
}

#[test]
fn a_portable_carriage_accepts_twenty_separate_inputs_and_stops_at_its_travel_limit() {
    let model = Definition::parse(include_str!("../examples/carriage.mechanism.json")).unwrap();
    assert_eq!(model, Definition::parse(&model.encode().unwrap()).unwrap());
    let mut instances: Vec<_> = (0..20).map(|_| model.instantiate().unwrap()).collect();
    for (index, instance) in instances.iter_mut().enumerate() {
        let at = instance.state(1).unwrap().at;
        instance.push(1, [index as f64 * 0.01, 0., 0.], at).unwrap();
        for _ in 0..10 {
            instance.step().unwrap();
        }
    }
    for (index, instance) in instances.iter().enumerate() {
        let body = instance.state(1).unwrap();
        let predicted_speed = index as f64 * 0.01 + 2. * 10. * DT;
        assert!((body.velocity[0] - predicted_speed).abs() < 1e-5);
        assert!((body.at[1] - 0.08).abs() < 1e-4);
    }
    for _ in 0..150 {
        instances[0].step().unwrap();
    }
    assert!((instances[0].state(1).unwrap().at[0] - 0.12).abs() < 0.002);
    assert!(instances[1..].iter().all(|instance| instance.tick() == 10));
    assert_eq!(model.instantiate().unwrap().state(1).unwrap().at[0], 0.);
}

#[test]
fn a_rejected_extension_leaves_the_full_graph_untouched() {
    let mut model = chain(64);
    let before = model.encode().unwrap();
    assert!(model.append_link(Some(64)).is_err());
    assert_eq!(model.encode().unwrap(), before);
    let mut extra = model.joints[0].clone();
    for id in 64..=97 {
        extra.id = id;
        model.joints.push(extra.clone());
    }
    assert!(model.instantiate().is_err());
}
