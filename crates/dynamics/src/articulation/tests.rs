use super::*;

use std::f64::consts::TAU;

fn mechanism() -> Articulation {
    Articulation::new(
        "mechanism",
        mechanism_chain(),
        &mechanism_rig(),
        &MECHANISM_MAP,
    )
    .expect("the mechanism maps")
}

/// A one-hertz swing of the hanging mechanism, its tip clear of the floor: rig bends (degrees)
/// and rates (degrees per second) at `t` seconds.
fn swing(t: f64) -> ([f64; 2], [f64; 2]) {
    let (s, c) = (TAU * t).sin_cos();
    (
        [-80.0 + 20.0 * s, 60.0 + 10.0 * s],
        [20.0 * TAU * c, 10.0 * TAU * c],
    )
}

fn seconds(t: Time) -> f64 {
    t as f64 * 1e-9
}

/// Steps `a` for `span` seconds, setting the authored pose `pose(t)` for the end of each step
/// before it; calls `each` after every step.
fn drive(
    a: &mut Articulation,
    span: f64,
    pose: impl Fn(f64) -> ([f64; 2], [f64; 2]),
    mut each: impl FnMut(&Articulation),
) {
    let steps = (span / DT).round() as u64;
    for _ in 0..steps {
        let next = a.now() + TICK_NS;
        let (bends, rates) = pose(seconds(next));
        a.set_rig_targets(&bends, &rates)
            .expect("the targets are inputs");
        a.advance_to(next);
        each(&*a);
    }
}

fn within_limits(a: &Articulation) -> bool {
    a.state()
        .q
        .iter()
        .zip(&a.chain().links)
        .all(|(q, l)| *q >= l.limits[0] - 1e-9 && *q <= l.limits[1] + 1e-9)
}

fn largest_change(before: &[f64], after: &[f64]) -> f64 {
    jump(before, after)
}

#[test]
fn bodies_carry_their_mass_inertia_and_provenance() {
    let chain = mechanism_chain();
    chain.validate().expect("the fixture chain is usable");
    for l in &chain.links {
        assert_eq!(l.mass_from, Provenance::Authored);
        assert_eq!(l.inertia_from, Provenance::UniformRod);
        assert!((l.inertia - l.mass * l.length * l.length / 12.0).abs() < 1e-15);
    }
    let a = mechanism();
    assert_eq!(a.mapping().joints, ["Base", "Link"]);
    assert_eq!(a.controller(), Controller::Animation);
    assert_eq!(
        a.ports()[usize::from(link_port(1, LinkPort::Angle))].name,
        "lower.angle"
    );
    assert_eq!(a.ports()[usize::from(NORMAL)].name, "tip.normal");
    let tip = a.points()[2];
    assert!(
        (tip[0] - 0.54).abs() < 1e-12 && tip[1].abs() < 1e-12,
        "{tip:?}"
    );
    let mut bad = mechanism_chain();
    bad.links[0].limits = [1.0, -1.0];
    assert!(matches!(bad.validate(), Err(MapError::Chain(_))));
}

/// The completion check: switch the bounded mechanism between controllers and inspect joint
/// angles, contact and continuity.
#[test]
fn the_mechanism_switches_between_controllers_without_a_jump() {
    let mut a = mechanism();
    // Animation: the authored pose, exactly, and no solver.
    drive(&mut a, 0.5, swing, |a| {
        let (bends, _) = swing(seconds(a.now()));
        for (got, want) in a.rig_bends().iter().zip(bends) {
            assert!((got - want).abs() < 1e-9, "{got} against {want}");
        }
    });

    // Animation to motors: the pose and the authored rate carry over exactly.
    a.switch(Controller::Motors);
    let before = a.state().q.clone();
    drive(&mut a, DT, swing, |_| {});
    let handoff = *a.handoffs().last().expect("a handoff");
    assert_eq!(
        (handoff.from, handoff.to),
        (Controller::Animation, Controller::Motors)
    );
    assert_eq!(handoff.pose_jump, 0.0);
    assert_eq!(handoff.rate_jump, 0.0);
    assert!(
        largest_change(&before, &a.state().q) < 0.05,
        "the first step is continuous"
    );

    // Motors: the solver writes the pose, tracking the authored one within the limits.
    let mut worst: f64 = 0.0;
    drive(&mut a, 0.5, swing, |a| {
        assert!(within_limits(a));
        let (bends, _) = swing(seconds(a.now()));
        let want = a.mapping().to_physical(&bends);
        worst = worst.max(jump(&want, &a.state().q));
    });
    assert!(worst < 0.35, "the motors track within {worst} rad");
    assert!(worst > 0.0, "the clip did not overwrite the solver");

    // Passive: the motors let go; limits still hold.
    a.switch(Controller::Passive);
    drive(&mut a, 1.0, swing, |a| assert!(within_limits(a)));
    assert_eq!(a.handoffs().last().map(|h| h.to), Some(Controller::Passive));

    // Back to animation: the physical pose blends into the authored one.
    a.switch(Controller::Animation);
    let before = a.state().q.clone();
    drive(&mut a, DT, swing, |_| {});
    let handoff = *a.handoffs().last().expect("a handoff");
    assert_eq!(handoff.to, Controller::Animation);
    assert_eq!(handoff.pose_jump, 0.0);
    assert!(a.blending());
    assert!(
        largest_change(&before, &a.state().q) < 0.05,
        "the blend starts where physics left"
    );
    drive(&mut a, 0.5, swing, |_| {});
    assert!(!a.blending());
    let (bends, _) = swing(seconds(a.now()));
    for (got, want) in a.rig_bends().iter().zip(bends) {
        assert!(
            (got - want).abs() < 1e-9,
            "after the blend, the authored pose"
        );
    }
    assert_eq!(a.handoffs().len(), 3);
    assert_eq!(a.recoveries(), 0);
}

/// Contact: under animation the floor's push is reported and the pose is not corrected; under
/// the motors the solver resolves it and the elbow yields.
#[test]
fn the_floor_is_reported_under_animation_and_resolved_under_physics() {
    let mut a = mechanism();
    let low = |_| ([-100.0, 20.0], [0.0, 0.0]);
    drive(&mut a, 0.1, low, |_| {});
    let shown = a.contact();
    assert!(shown.touching);
    assert!(
        shown.depth > 0.025,
        "the authored pose stands {} m deep",
        shown.depth
    );
    assert!(shown.normal > 0.0);
    assert_eq!(a.output(TOUCHING), Some(Value::Bool(true)));

    a.switch(Controller::Motors);
    drive(&mut a, 1.0, low, |a| assert!(within_limits(a)));
    let resolved = a.contact();
    assert!(resolved.touching, "the tip rests on the floor");
    assert!(resolved.normal > 0.0);
    assert!(
        resolved.depth < shown.depth - 0.01,
        "the solver lifted the tip: {} m deep",
        resolved.depth
    );
    let wanted = a.mapping().to_physical(&[-100.0, 20.0]);
    assert!(
        jump(&wanted, &a.state().q) > 0.01,
        "the motors yield to the floor"
    );
}

/// The completion check's second half: an incompatible map is refused with its reason, the
/// chain keeps its map and returns to its last valid pose.
#[test]
fn an_incompatible_map_is_refused_and_the_last_valid_pose_recovered() {
    let rig = mechanism_rig();
    let chain = mechanism_chain();
    let refused = |pairs: &[(&str, usize)], rig: &[RigJoint]| map_rig(rig, &chain, pairs);
    assert_eq!(
        refused(&[("Link", 0), ("Base", 1)], &rig),
        Err(MapError::Hierarchy("Base".into()))
    );
    assert_eq!(
        refused(&[("Elbow", 0), ("Link", 1)], &rig),
        Err(MapError::Missing("Elbow".into()))
    );
    assert_eq!(
        refused(&[("Base", 0), ("Base", 1)], &rig),
        Err(MapError::Duplicate("Base".into()))
    );
    assert_eq!(
        refused(&[("Base", 0)], &rig),
        Err(MapError::Unmapped("lower".into()))
    );
    let mut turned = rig.clone();
    turned[1].axis = [0.0, 1.0, 0.0];
    assert!(matches!(
        refused(&MECHANISM_MAP, &turned),
        Err(MapError::Axes(name, degrees)) if name == "Link" && degrees > 89.0
    ));
    let centimetres: Vec<RigJoint> = rig
        .iter()
        .map(|j| RigJoint {
            origin: j.origin.map(|c| c * 100.0),
            ..j.clone()
        })
        .collect();
    assert!(matches!(
        refused(&MECHANISM_MAP, &centimetres),
        Err(MapError::Length { joint, .. }) if joint == "Base"
    ));
    assert_eq!(
        refused(&MECHANISM_MAP, &rig[..2]),
        Err(MapError::NoEnd("Link".into()))
    );

    let mut a = mechanism();
    drive(&mut a, 0.25, swing, |_| {});
    let valid = a.state().q.clone();
    let mapping = a.mapping().clone();
    assert!(matches!(
        a.remap(&rig, &[("Link", 0), ("Base", 1)]),
        Err(MapError::Hierarchy(_))
    ));
    assert_eq!(a.mapping(), &mapping, "the map is kept");
    assert_eq!(a.state().q, valid, "the last valid pose");
    assert!(a.state().qd.iter().all(|r| *r == 0.0));
    assert_eq!(a.recoveries(), 1);

    // A supported map under which the pose would leave the limits: the lower link's rest turned
    // 100° down, so its bend now reads 100° lower.
    let mut bent = rig.clone();
    let turn = (-100f64).to_radians();
    bent[2].origin = [0.32 + 0.22 * turn.cos(), 0.22 * turn.sin(), 0.0];
    assert!(map_rig(&bent, &chain, &MECHANISM_MAP).is_ok());
    assert!(matches!(
        a.remap(&bent, &MECHANISM_MAP),
        Err(MapError::Limits { link, .. }) if link == "lower"
    ));
    assert_eq!(a.state().q, valid);
    assert_eq!(a.recoveries(), 2);

    // An authored pose outside the limits is not taken: the chain holds its last valid pose.
    drive(&mut a, DT, |_| ([-90.0, 170.0], [0.0, 0.0]), |_| {});
    assert_eq!(a.state().q, valid);
    assert_eq!(a.recoveries(), 3);

    // The supported map is accepted again and the swing goes on.
    a.remap(&rig, &MECHANISM_MAP)
        .expect("the mechanism's own map");
    drive(&mut a, 0.1, swing, |a| assert!(within_limits(a)));
    assert_eq!(a.recoveries(), 3);
}

#[test]
fn the_motors_stop_at_the_joint_limits() {
    let mut a = mechanism();
    a.switch(Controller::Motors);
    let mut highest = f64::NEG_INFINITY;
    drive(
        &mut a,
        1.5,
        |_| ([-90.0, 170.0], [0.0, 0.0]),
        |a| {
            assert!(within_limits(a));
            highest = highest.max(a.state().q[1]);
        },
    );
    let hi = a.chain().links[1].limits[1];
    assert!(highest <= hi + 1e-9);
    assert!(
        highest > hi - 10f64.to_radians(),
        "the motor reached the limit"
    );
}

#[test]
fn ports_switch_at_the_next_step_and_snapshots_restore() {
    let mut a = mechanism();
    assert_eq!(
        a.set_input(CONTROLLER, Value::Real(1.0)),
        Err(StepError::WrongType {
            port: CONTROLLER,
            expected: Ty::Int
        })
    );
    assert_eq!(
        a.set_input(TOUCHING, Value::Bool(true)),
        Err(StepError::NotAnInput(TOUCHING))
    );
    assert_eq!(
        a.set_input(link_port(0, LinkPort::Angle), Value::Real(0.0)),
        Err(StepError::NotAnInput(link_port(0, LinkPort::Angle)))
    );
    a.set_input(CONTROLLER, Value::Int(Controller::Motors.code()))
        .expect("the controller is an input");
    assert_eq!(
        a.controller(),
        Controller::Animation,
        "not before the boundary"
    );
    drive(&mut a, 0.2, swing, |_| {});
    assert_eq!(a.controller(), Controller::Motors);
    let snapshot = a.get_state();
    assert_eq!(snapshot.hash, a.state_hash());

    let mut b = mechanism();
    b.set_state(&snapshot).expect("same shape");
    assert_eq!(b.state_hash(), a.state_hash());
    drive(&mut a, 0.3, swing, |_| {});
    drive(&mut b, 0.3, swing, |_| {});
    assert_eq!(
        a.state_hash(),
        b.state_hash(),
        "the same inputs give the same state"
    );
    assert_eq!(
        a.output(link_port(1, LinkPort::Angle)),
        Some(Value::Real(a.state().q[1]))
    );
}

#[test]
fn state_bytes_restore_the_same_state() {
    let mut a = mechanism();
    drive(&mut a, 0.3, swing, |_| {});
    a.switch(Controller::Motors);
    drive(&mut a, 0.2, swing, |_| {});
    let bytes = a.state_bytes();
    let mut b = mechanism();
    b.set_state_bytes(&bytes).expect("same shape");
    assert_eq!(b.state_hash(), a.state_hash());
    assert_eq!(b.state_bytes(), bytes);
    assert_eq!(
        b.set_state_bytes(&bytes[..bytes.len() - 1]),
        Err(StepError::ForeignSnapshot)
    );
    drive(&mut a, 0.2, swing, |_| {});
    drive(&mut b, 0.2, swing, |_| {});
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn external_impulses_and_finite_holds_survive_checkpoints() {
    let mut a = mechanism();
    assert!(a.angular_impulse(0, 0.01).is_err());
    a.switch(Controller::Passive);
    a.advance_to(TICK_NS);
    let q = a.state().q.clone();
    let old_rates = a.state().qd.clone();
    let mass = a.chain.mass_matrix(&q);
    let added = a.angular_impulse(0, 0.01).unwrap();
    assert_eq!(a.state().q, q);
    for (i, row) in mass.iter().enumerate() {
        let j: f64 = row
            .iter()
            .enumerate()
            .map(|(k, m)| m * (a.state().qd[k] - old_rates[k]))
            .sum();
        let expected = if i == 0 { 0.01 } else { 0.0 };
        assert!((j - expected).abs() < 1e-10);
    }
    assert_eq!(a.work().external_j, added);
    assert_eq!(a.work().motor_j, 0.0);
    let port = a.influence_port(1, Influence::Torque).unwrap();
    a.set_input(port, Value::Real(0.02)).unwrap();
    let saved = a.state_bytes();
    let mut b = mechanism();
    b.set_state_bytes(&saved).unwrap();
    for current in [&mut a, &mut b] {
        current.advance_to(3 * TICK_NS);
        current.external_torque(1, 0.0).unwrap();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert_ne!(a.work().external_j, added);
}

#[test]
fn snapshots_refuse_a_different_mass_and_non_finite_input_is_atomic() {
    let mut a = mechanism();
    let initial = a.state_hash();
    assert!(a.set_rig_targets(&[5.0, 0.0], &[1.0, f64::NAN]).is_err());
    assert_eq!(initial, a.state_hash());

    let mut other = mechanism_chain();
    other.links[0].mass *= 2.0;
    let mut b = Articulation::new("same shape", other, &mechanism_rig(), &MECHANISM_MAP).unwrap();
    let before = b.state_bytes();
    assert_eq!(b.set_state(&a.get_state()), Err(StepError::ForeignSnapshot));
    assert_eq!(
        b.set_state_bytes(&a.state_bytes()),
        Err(StepError::ForeignSnapshot)
    );
    assert_eq!(before, b.state_bytes());

    let mut bytes = a.state_bytes();
    let i = bytes.len() - 16;
    bytes[i..i + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(a.set_state_bytes(&bytes), Err(StepError::ForeignSnapshot));
    assert_eq!(a.state_hash(), initial);
}

#[test]
fn legacy_snapshots_have_no_external_load() {
    let mut a = mechanism();
    let mut legacy = a.state_bytes();
    legacy[..5].copy_from_slice(LEGACY_STATE);
    legacy.truncate(legacy.len() - (a.chain.len() + 3) * 8);
    a.switch(Controller::Passive);
    a.advance_to(TICK_NS);
    a.external_torque(0, 0.1).unwrap();
    a.set_state_bytes(&legacy).unwrap();
    assert_eq!(a.work(), Work::default());
    assert!(a.live.external_nm.iter().all(|&v| v == 0.0));
}

/// Ailuros 08 "Expose power and reactions to 17 and 07" from the planar chain: held still by
/// its motors with both links level, each hinge's reaction is the moment of the weight
/// outboard of it, worked out here from the rods' own masses and midpoints, and nothing moves,
/// so no power crosses a hinge and nothing is lost.
#[test]
fn a_held_chain_reports_the_weight_outboard_of_each_hinge_as_its_reaction() {
    let mut a = mechanism();
    a.switch(Controller::Motors);
    drive(&mut a, 3.0, |_| ([0.0, 0.0], [0.0, 0.0]), |_| {});
    let reactions = a.reactions();
    assert_eq!(
        reactions.at_ns,
        a.now(),
        "time-stamped on the chain's clock"
    );
    let p = a.points();
    assert_eq!(p.len(), 3, "the base, the link hinge and the tip");
    let links = &a.chain().links;
    let (m1, m2) = (links[0].mass, links[1].mass);
    let mid = |i: usize| (p[i][0] + p[i + 1][0]) / 2.0;
    // Gravity pulls along −y, so a weight at a lever x along the chain needs +g m x about z.
    let upper = GRAVITY * (m1 * (mid(0) - p[0][0]) + m2 * (mid(1) - p[0][0]));
    let lower = GRAVITY * m2 * (mid(1) - p[1][0]);
    // The level chain is 0.54 m long: these are moments of several newton-metres, not zero.
    assert!(upper > 4.0 && lower > 0.6, "{upper} {lower}");
    let held = |k: usize| reactions.by_constraint[&k][5];
    assert!(
        (held(0) - upper).abs() < 1e-3 * upper,
        "{} against {upper}",
        held(0)
    );
    assert!(
        (held(1) - lower).abs() < 1e-3 * lower,
        "{} against {lower}",
        held(1)
    );
    for k in 0..2 {
        assert_eq!(reactions.by_constraint_at[&k], [p[k][0], p[k][1], 0.0]);
        assert!(reactions.by_constraint_twist[&k][5].abs() < 1e-6, "at rest");
    }
    assert!(
        reactions.by_contact.is_empty(),
        "the level chain is clear of the floor"
    );
    assert!(a.power_w().abs() < 1e-3, "{} W", a.power_w());
    assert!(
        reactions
            .losses_by_location()
            .iter()
            .all(|(_, w)| *w < 1e-3),
        "{:?}",
        reactions.losses_by_location()
    );
}
