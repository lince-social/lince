//! `base_motion` (Ailuros 08 "The moving computer", `institute/trails/ailuros/08-dynamics.lingua`,
//! "Synthetic checks" and "Evidence").
//!
//! The Record's own numbers, quoted:
//!
//! > On level ground, place a 20 N load midway between the two wheel tracks, 50 mm from the
//! > drive axle towards the caster. Put the caster contact 200 mm from the axle on the
//! > centreline. With this as the only weight, moment balance gives **5 N on the caster and
//! > 7.5 N on each drive wheel**.
//!
//! > For ideal rolling use 50 mm wheel radius, 200 mm track width and a freely aligning caster.
//! > One forward turn of both wheels advances the axle midpoint **100π mm**. From rest, turn the
//! > right wheel half a revolution forward and the left half a revolution back. The midpoint
//! > stays fixed and the heading changes left by **(50π − (−50π)) / 200 = π/2 radians**.
//!
//! > For these synthetic cases allow **0.01 N** per static reaction, **0.1 mm** position error
//! > and **0.001 rad** heading error. Check force and moment balance about the axle
//! > independently. Start the two rolling tests from separate resets with prescribed ideal
//! > motion. Treat a slipping contact run as a separate prediction. Run at the original and
//! > halved step. Require both ideal runs to meet the limits.
//!
//! The base frame used throughout: origin at the drive axle on the centreline at floor level,
//! `+x` towards the caster, `+y` along the axle to the left wheel's side, `+z` up.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use lince_dynamics::jointed::study::{
    BodySpec, Checkpoint, ConstraintSpec, Error, Frame, Input, MateKind, Prediction, RollingBase,
    Sample, StudySettings, Travel, assembly_hash, inputs_hash, statics, to_fixture, to_frame,
};
use lince_dynamics::jointed::{JointKind, Rig};
use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;

/// Gravity on level ground, m/s².
const G: f64 = 9.81;
/// 0.01 N per static reaction.
const FORCE_TOLERANCE: f64 = 0.01;
/// 0.1 mm of position.
const POSITION_TOLERANCE: f64 = 1e-4;
/// 0.001 rad of heading.
const HEADING_TOLERANCE: f64 = 1e-3;
/// The Dynamics step, 1/120 s, and the halved step the Record asks for as well.
const STEP_NS: u64 = 8_333_333;
const HALF_STEP_NS: u64 = 4_166_666;
/// One second of prescribed motion.
const SECOND_NS: u64 = 1_000_000_000;

/// A fixed occurrence, so that two runs of this file name the same placements and the assembly
/// hash changes only when a mass property or a mate changes.
fn occurrence(n: u128) -> Vec<SlotId> {
    vec![SlotId(Pid(n))]
}

/// The chassis datum the assembly is authored against: 60 mm behind the axle, 120 mm up.
fn assembly_frame() -> Frame {
    Frame::at("assembly", [-0.06, 0.0, 0.12])
}

/// The base frame the study is run in.
fn base_frame() -> Frame {
    Frame::common("base")
}

/// The synthetic base of 08, authored in the assembly frame and **not yet** moved into the base
/// frame. `left_pod_n` is extra weight carried over the left wheel, in newtons: zero is the
/// Record's case, where the 20 N load is the only weight.
fn authored(left_pod_n: f64) -> (Vec<BodySpec>, Vec<ConstraintSpec>) {
    let frame = assembly_frame();
    // A point of the base frame, as the assembly frame reads it.
    let authored_at = |p: [f64; 3]| frame.from_common(p);
    let mut bodies = vec![
        BodySpec::ground(occurrence(8_001), frame.clone()),
        BodySpec::point(
            occurrence(8_002),
            20.0 / G,
            authored_at([0.05, 0.0, 0.10]),
            frame.clone(),
        ),
    ];
    if left_pod_n > 0.0 {
        bodies.push(BodySpec::point(
            occurrence(8_003),
            left_pod_n / G,
            authored_at([0.0, 0.1, 0.05]),
            frame.clone(),
        ));
    }
    // The three ground contacts, anchored in the base frame: the floor's normal is `+z`.
    let constraints = vec![
        ConstraintSpec::at(1, 0, MateKind::Planar, [0.0, 0.1, 0.0]),
        ConstraintSpec::at(1, 0, MateKind::Planar, [0.0, -0.1, 0.0]),
        ConstraintSpec::at(1, 0, MateKind::Planar, [0.2, 0.0, 0.0]),
    ];
    (bodies, constraints)
}

/// The same base with its mass properties moved into the base frame, once.
fn in_base_frame(left_pod_n: f64) -> (Vec<BodySpec>, Vec<ConstraintSpec>) {
    let (mut bodies, constraints) = authored(left_pod_n);
    to_frame(&mut bodies, &base_frame()).expect("the mass properties move into the base frame");
    (bodies, constraints)
}

/// The left wheel, the right wheel and the caster, by constraint index.
const LEFT: usize = 0;
const RIGHT: usize = 1;
const CASTER: usize = 2;

/// 08: "the three static reactions". 5 N on the caster and 7.5 N on each drive wheel, within
/// 0.01 N, and the force and moment balances checked independently.
#[test]
fn the_three_static_reactions_balance_the_applied_load() {
    let (bodies, constraints) = in_base_frame(0.0);
    assert!(
        (bodies[1].centre_m[0] - 0.05).abs() < 1e-12
            && bodies[1].centre_m[1].abs() < 1e-12
            && (bodies[1].centre_m[2] - 0.10).abs() < 1e-12,
        "the 20 N load stands 50 mm from the axle on the centreline: {:?}",
        bodies[1].centre_m
    );
    let reactions = statics(&bodies, &constraints, [0.0, 0.0, -G]).expect("three supports");
    let normal = |k: usize| reactions.by_constraint[&k][2];
    assert!(
        (normal(CASTER) - 5.0).abs() <= FORCE_TOLERANCE,
        "the caster carries 5 N, not {}",
        normal(CASTER)
    );
    for wheel in [LEFT, RIGHT] {
        assert!(
            (normal(wheel) - 7.5).abs() <= FORCE_TOLERANCE,
            "each drive wheel carries 7.5 N, not {}",
            normal(wheel)
        );
    }
    // Force balance: the three reactions sum to the 20 N applied load.
    let total = reactions.total_force_n();
    assert!(
        (total[2] - 20.0).abs() <= FORCE_TOLERANCE
            && total[0].abs() <= FORCE_TOLERANCE
            && total[1].abs() <= FORCE_TOLERANCE,
        "the reactions sum to the applied load: {total:?}"
    );
    // Moment balance about the axle, checked independently of the force balance: the caster's
    // 5 N at 200 mm balances the 20 N at 50 mm.
    let about_axle: f64 = reactions
        .by_contact
        .iter()
        .map(|c| c.at_m[0] * c.normal_n)
        .sum();
    assert!(
        (about_axle - 20.0 * 0.05).abs() <= FORCE_TOLERANCE * 0.2,
        "the moment about the axle balances: {about_axle} N·m against 1.0 N·m"
    );
    // Nothing moves, so nothing is lost and no power crosses the constraints.
    assert_eq!(reactions.power_w(), 0.0);
    assert!(reactions.losses_by_location().iter().all(|(_, w)| *w == 0.0));
    assert_eq!(reactions.losses_by_location().len(), 3, "one per contact");
}

/// 08: "One forward turn of both wheels advances the axle midpoint 100π mm", at the original step
/// and at the halved step, from its own reset.
#[test]
fn one_forward_turn_of_both_wheels_advances_the_midpoint_by_a_hundred_pi_millimetres() {
    let base = RollingBase::AILUROS;
    assert_eq!(base.wheel_radius_m, 0.05);
    assert_eq!(base.track_m, 0.2);
    let turn = Input::Prescribed {
        joint: 0,
        series: vec![(0, 0.0), (SECOND_NS, TAU)],
    };
    let expected = 0.1 * PI; // 100π mm = 0.1π m.
    for step_ns in [STEP_NS, HALF_STEP_NS] {
        let trace = base
            .trace(
                &turn,
                &turn,
                step_ns,
                SECOND_NS,
                Prediction::Ideal,
                Sample::start(),
            )
            .expect("a prescribed ideal run");
        let end = trace.last().expect("a last sample").travel;
        assert!(
            (end.at_m[0] - expected).abs() <= POSITION_TOLERANCE,
            "at {step_ns} ns a step, {} m forward against {expected} m",
            end.at_m[0]
        );
        assert!(end.at_m[1].abs() <= POSITION_TOLERANCE, "no sideways travel");
        assert!(
            end.heading_rad.abs() <= HEADING_TOLERANCE,
            "no turn: {} rad",
            end.heading_rad
        );
        // The wheels rolled out exactly what the body travelled.
        assert!((end.wheel_travel_m - end.body_travel_m).abs() <= POSITION_TOLERANCE);
    }
}

/// 08: "turn the right wheel half a revolution forward and the left half a revolution back. The
/// midpoint stays fixed and the heading changes left by (50π − (−50π)) / 200 = π/2 radians."
#[test]
fn half_a_revolution_each_way_turns_left_by_pi_over_two_about_a_fixed_midpoint() {
    let base = RollingBase::AILUROS;
    let back = Input::Prescribed {
        joint: 0,
        series: vec![(0, 0.0), (SECOND_NS, -PI)],
    };
    let forward = Input::Prescribed {
        joint: 1,
        series: vec![(0, 0.0), (SECOND_NS, PI)],
    };
    for step_ns in [STEP_NS, HALF_STEP_NS] {
        let trace = base
            .trace(
                &back,
                &forward,
                step_ns,
                SECOND_NS,
                Prediction::Ideal,
                Sample::start(),
            )
            .expect("a prescribed ideal spin");
        let end = trace.last().expect("a last sample").travel;
        assert!(
            end.at_m[0].abs() <= POSITION_TOLERANCE && end.at_m[1].abs() <= POSITION_TOLERANCE,
            "the midpoint stays fixed: {:?}",
            end.at_m
        );
        assert!(
            (end.heading_rad - FRAC_PI_2).abs() <= HEADING_TOLERANCE,
            "at {step_ns} ns a step, {} rad left against {FRAC_PI_2} rad",
            end.heading_rad
        );
        assert!(end.body_travel_m <= POSITION_TOLERANCE, "it went nowhere");
    }
    // The left wheel's surface rolled 50π mm back and the right 50π mm forward.
    let surface = base.wheel_radius_m * PI;
    assert!((surface - 0.05 * PI).abs() < 1e-15);
    assert!(((surface - -surface) / base.track_m - FRAC_PI_2).abs() < 1e-15);
}

/// 08: "Lower traction until the wheels slip and compare wheel travel with body travel." A
/// slipping run is a separate prediction and is never compared against an ideal one as if it
/// were the same.
#[test]
fn a_slipping_run_is_a_separate_prediction_and_travels_less_than_its_wheels_say() {
    let base = RollingBase::AILUROS;
    let turn = Input::Prescribed {
        joint: 0,
        series: vec![(0, 0.0), (SECOND_NS, TAU)],
    };
    let slipping = Prediction::Slipping { traction: 0.6 };
    assert_eq!(slipping.name(), "slipping contact");
    assert_eq!(Prediction::Ideal.name(), "ideal rolling");
    let trace = base
        .trace(
            &turn,
            &turn,
            STEP_NS,
            SECOND_NS,
            slipping,
            Sample::start(),
        )
        .expect("a slipping run");
    let end = trace.last().expect("a last sample").travel;
    assert!(
        (end.wheel_travel_m - 0.1 * PI).abs() <= POSITION_TOLERANCE,
        "the wheels still roll out 100π mm: {}",
        end.wheel_travel_m
    );
    assert!(
        (end.body_travel_m - 0.6 * 0.1 * PI).abs() <= POSITION_TOLERANCE,
        "the base travels 60% of it: {}",
        end.body_travel_m
    );
    assert!(end.body_travel_m < end.wheel_travel_m, "the wheels slipped");
}

/// 08: "Restore a checkpoint and compare against uninterrupted playback on the same build."
#[test]
fn a_run_restored_midway_matches_the_uninterrupted_one_sample_for_sample() {
    let base = RollingBase::AILUROS;
    let turn = Input::Prescribed {
        joint: 0,
        series: vec![(0, 0.0), (SECOND_NS, TAU)],
    };
    let inputs = [turn.clone(), turn.clone()];
    let whole = base
        .trace(
            &turn,
            &turn,
            STEP_NS,
            SECOND_NS,
            Prediction::Ideal,
            Sample::start(),
        )
        .expect("the uninterrupted run");
    let midway = whole[whole.len() / 2];
    let (bodies, constraints) = in_base_frame(0.0);
    let checkpoint = Checkpoint {
        assembly_hash: assembly_hash(&bodies, &constraints),
        solver: "lince.motion-study/rolling/1".into(),
        inputs_hash: inputs_hash(&inputs),
        at_ns: midway.at_ns,
        state: midway.travel.encode(),
    };
    assert_eq!(
        Travel::decode(&checkpoint.state),
        Ok(midway.travel),
        "a checkpoint's state round-trips"
    );
    assert_eq!(
        checkpoint.accepts(
            &assembly_hash(&bodies, &constraints),
            "lince.motion-study/rolling/1",
            &inputs_hash(&inputs)
        ),
        Ok(())
    );
    let resumed = base
        .trace(
            &turn,
            &turn,
            STEP_NS,
            SECOND_NS,
            Prediction::Ideal,
            Sample::restored(&checkpoint).expect("the checkpoint restores"),
        )
        .expect("the resumed run");
    assert_eq!(
        resumed.as_slice(),
        &whole[whole.len() / 2..],
        "the ordered samples agree exactly"
    );
}

/// 08: "Simulate a heavier left pod, verify changed reactions and reject the stale checkpoint.
/// Retain the traces for the later physical comparison in 20."
#[test]
fn a_heavier_left_pod_rejects_the_old_checkpoint_and_changes_the_loads() {
    let base = RollingBase::AILUROS;
    let turn = Input::Prescribed {
        joint: 0,
        series: vec![(0, 0.0), (SECOND_NS, TAU)],
    };
    let inputs = [turn.clone(), turn.clone()];
    let first_trace = base
        .trace(
            &turn,
            &turn,
            STEP_NS,
            SECOND_NS,
            Prediction::Ideal,
            Sample::start(),
        )
        .expect("the first run");
    let (before, constraints) = in_base_frame(0.0);
    let old = Checkpoint {
        assembly_hash: assembly_hash(&before, &constraints),
        solver: "lince.motion-study/rolling/1".into(),
        inputs_hash: inputs_hash(&inputs),
        at_ns: first_trace[60].at_ns,
        state: first_trace[60].travel.encode(),
    };
    // Swap the left pod for one 10 N heavier.
    let (after, swapped) = in_base_frame(10.0);
    let new_hash = assembly_hash(&after, &swapped);
    assert_ne!(old.assembly_hash, new_hash, "a pod exchange is an assembly change");
    let refused = old
        .accepts(&new_hash, "lince.motion-study/rolling/1", &inputs_hash(&inputs))
        .expect_err("the old checkpoint is rejected");
    assert_eq!(refused.key(), "assembly hash");
    assert_eq!(
        refused.to_string(),
        format!(
            "this checkpoint's assembly hash is {}, the run's is {new_hash}",
            old.assembly_hash
        )
    );
    // The loads are recomputed, not carried over: the extra 10 N sits over the left wheel, so
    // the left wheel takes all of it and the caster is unchanged at 5 N.
    let reactions = statics(&after, &swapped, [0.0, 0.0, -G]).expect("three supports");
    let normal = |k: usize| reactions.by_constraint[&k][2];
    assert!((normal(LEFT) - 17.5).abs() <= FORCE_TOLERANCE, "{}", normal(LEFT));
    assert!((normal(RIGHT) - 7.5).abs() <= FORCE_TOLERANCE, "{}", normal(RIGHT));
    assert!((normal(CASTER) - 5.0).abs() <= FORCE_TOLERANCE, "{}", normal(CASTER));
    assert!(
        (reactions.total_force_n()[2] - 30.0).abs() <= FORCE_TOLERANCE,
        "the reactions sum to the 30 N now applied"
    );
    // The first trace is retained for the comparison in 20: it is untouched by the exchange.
    let again = base
        .trace(
            &turn,
            &turn,
            STEP_NS,
            SECOND_NS,
            Prediction::Ideal,
            Sample::start(),
        )
        .expect("the first run again");
    assert_eq!(first_trace, again, "the first trace is kept, not recomputed");
}

/// 08: "Transform mass and inertia into the chosen reference frame once." Applying it twice is
/// refused, and the refusal changes nothing.
#[test]
fn transforming_the_mass_properties_into_the_reference_frame_twice_is_refused() {
    let (mut bodies, _) = authored(0.0);
    let moved = to_frame(&mut bodies, &base_frame()).expect("the first transform");
    assert_eq!(moved.into, "base");
    assert_eq!(moved.bodies, bodies.len());
    assert!((moved.total_mass_kg - 20.0 / G).abs() < 1e-12);
    assert!(
        (moved.centre_m[0] - 0.05).abs() < 1e-12,
        "the only weight is the 20 N load: {:?}",
        moved.centre_m
    );
    let before = bodies.clone();
    let refused = to_frame(&mut bodies, &base_frame()).expect_err("the second transform");
    assert_eq!(
        refused,
        Error::AlreadyInFrame {
            body: 0,
            frame: "base".into()
        }
    );
    assert_eq!(bodies, before, "a refused transform moves nothing");
    assert_eq!(
        refused.to_string(),
        "body 0 is already read in base: transform the mass properties once"
    );
}

/// The occurrences and mates reach the Rapier integration already in this crate: one body per
/// occurrence, one constraint per mate, for **every** one of the six mate kinds. What is still
/// refused is named with its reason instead of being dropped silently.
#[test]
fn occurrences_become_bodies_and_mates_become_constraints_on_the_rigid_world() {
    let frame = base_frame();
    let settings = StudySettings::default();
    let bodies = vec![
        BodySpec::ground(occurrence(8_101), frame.clone()),
        BodySpec {
            occurrence: occurrence(8_102),
            mass_kg: 2.0,
            inertia_kg_m2: [[0.01, 0.0, 0.0], [0.0, 0.01, 0.0], [0.0, 0.0, 0.01]],
            centre_m: [0.0, 0.0, 0.2],
            frame: frame.clone(),
        },
    ];
    let half = [[0.05; 3], [0.05; 3]];
    let hinge = vec![ConstraintSpec::at(0, 1, MateKind::Revolute, [0.0, 0.0, 0.1])];
    let fixture = to_fixture(&bodies, &hinge, &settings, &half).expect("a fixture");
    assert_eq!(fixture.bodies.len(), 2, "one body per occurrence");
    assert_eq!(fixture.mates.len(), 1, "one constraint per mate");
    assert_eq!(fixture.mates[0].kind, JointKind::Revolute);
    assert_eq!(fixture.bodies[0].source, bodies[0].source());
    assert!((fixture.step - settings.step_s()).abs() < 1e-15);
    let rig = Rig::new(fixture).expect("the rigid world takes it");
    assert!(rig.paused() && rig.tick() == 0);

    // Every kind reaches the rigid world, each as the joint of the same name, with the mate's
    // free axis handed over as the anchor's z and the two anchors kept as the pair they are.
    for kind in [
        MateKind::Fixed,
        MateKind::Revolute,
        MateKind::Prismatic,
        MateKind::Cylindrical,
        MateKind::Planar,
        MateKind::Spherical,
    ] {
        let mate = vec![ConstraintSpec::at(0, 1, kind, [0.0, 0.0, 0.1])];
        let built = to_fixture(&bodies, &mate, &settings, &half)
            .unwrap_or_else(|why| panic!("a {} mate must build: {why}", kind.name()));
        assert_eq!(built.mates.len(), 1);
        assert_eq!(built.mates[0].kind, kind.joint());
        assert_eq!(built.mates[0].axes, [[0.0, 0.0, 1.0]; 2], "the anchors' z");
        // The anchors stay paired and local: the mate point in each body's own frame.
        assert_eq!(built.mates[0].anchors[0], [0.0, 0.0, 0.1]);
        assert_eq!(built.mates[0].anchors[1], [0.0, 0.0, -0.1]);
        Rig::new(built).unwrap_or_else(|why| panic!("a {} mate must run: {why}", kind.name()));
    }

    // A fixed mate holds all six degrees, so stops on one bind nothing and are named rather
    // than dropped. `statics` reads no stops and solves its reaction either way.
    let stopped = vec![ConstraintSpec {
        limits: Some((-0.1, 0.1)),
        ..ConstraintSpec::at(0, 1, MateKind::Fixed, [0.0, 0.0, 0.1])
    }];
    assert!(matches!(
        to_fixture(&bodies, &stopped, &settings, &half),
        Err(Error::Unsupported {
            kind: MateKind::Fixed,
            ..
        })
    ));
    // An inertia that is not principal about the body's axes is refused, never truncated.
    let mut skewed = bodies.clone();
    skewed[1].inertia_kg_m2[0][1] = 0.005;
    assert!(matches!(
        to_fixture(&skewed, &hinge, &settings, &half),
        Err(Error::NotPrincipal { body: 1, .. })
    ));
}

/// The mate-to-reaction mapping, stated once: which reaction components cross each mate.
#[test]
fn each_mate_kind_names_the_reaction_components_it_carries() {
    assert_eq!(MateKind::Fixed.carries(), [true; 6]);
    assert_eq!(
        MateKind::Revolute.carries(),
        [true, true, true, true, true, false],
        "free to turn about the anchor's z"
    );
    assert_eq!(
        MateKind::Prismatic.carries(),
        [true, true, false, true, true, true],
        "free to slide along the anchor's z"
    );
    assert_eq!(
        MateKind::Cylindrical.carries(),
        [true, true, false, true, true, false]
    );
    assert_eq!(
        MateKind::Planar.carries(),
        [false, false, true, false, false, false],
        "a resting contact pushes along the normal alone"
    );
    assert_eq!(
        MateKind::Spherical.carries(),
        [true, true, true, false, false, false],
        "a ball joint carries no moment"
    );
    for kind in [
        MateKind::Fixed,
        MateKind::Revolute,
        MateKind::Prismatic,
        MateKind::Cylindrical,
        MateKind::Planar,
        MateKind::Spherical,
    ] {
        assert_eq!(
            kind.freedoms(),
            kind.carries().map(|held| !held),
            "{} freedoms are the complement of what it carries",
            kind.name()
        );
    }
}

/// The study saved under `experiments/`: versioned, units written out, unknown fields refused.
#[test]
fn the_saved_study_keeps_its_schema_units_step_and_initial_state() {
    let settings = StudySettings {
        step_ns: STEP_NS,
        initial: lince_dynamics::jointed::study::InitialState {
            at_ns: 0,
            bodies: vec![lince_dynamics::jointed::study::InitialBody {
                centre_m: [0.0, 0.0, 0.05],
                ..Default::default()
            }],
        },
        ..StudySettings::default()
    };
    let text = settings.to_json().expect("the study encodes");
    assert!(text.contains(r#""schema": "lince.motion-study/1""#), "{text}");
    assert!(text.contains(r#""slip_tolerance_m_s""#), "units are explicit");
    assert!(text.contains(r#""time": "ns""#) && text.contains(r#""length": "m""#));
    assert_eq!(StudySettings::from_json(&text), Ok(settings));
    assert!(matches!(
        StudySettings::from_json(&text.replace(r#""friction""#, r#""grip""#)),
        Err(Error::Malformed(_))
    ));
}

/// 17 takes the power and 07 takes the losses by location, each location once.
#[test]
fn power_and_losses_reach_seventeen_and_seven_by_location() {
    use lince_dynamics::jointed::study::{Contact, Reactions};
    use std::collections::BTreeMap;

    let at = [0.0, 0.1, 0.0];
    let reactions = Reactions {
        by_constraint: BTreeMap::from([(0, [0.0, 0.0, 7.5, 0.0, 0.0, 0.4])]),
        // The same contact point reported twice: 07 must be handed it once.
        by_contact: vec![
            Contact {
                at_m: at,
                normal: [0.0, 0.0, 1.0],
                normal_n: 7.5,
                friction_n: 3.0,
                slip_m_s: 0.2,
            },
            Contact {
                at_m: at,
                normal: [0.0, 0.0, 1.0],
                normal_n: 7.5,
                friction_n: 1.0,
                slip_m_s: 0.1,
            },
        ],
        by_constraint_twist: BTreeMap::from([(0, [0.0f64; 6])]),
        by_constraint_at: BTreeMap::from([(0, at)]),
        at_ns: 500_000_000,
    };
    let losses = reactions.losses_by_location();
    assert_eq!(losses.len(), 1, "one entry per location, never two");
    assert!((losses[0].1 - (3.0 * 0.2 + 1.0 * 0.1)).abs() < 1e-12);
    assert_eq!(losses[0].0, at);
    // With no rates the constraints transmit no power; the friction losses remain.
    assert!((reactions.power_w() - 0.7).abs() < 1e-12);
    // A rate against the reaction moment is what makes a constraint carry power. Transmitted
    // power is not a loss: 07 is handed heat, not work.
    let mut spinning = reactions.clone();
    spinning
        .by_constraint_twist
        .insert(0, [0.0, 0.0, 0.0, 0.0, 0.0, 2.0]);
    assert!((spinning.power_w() - (0.4 * 2.0 + 0.7)).abs() < 1e-12);
    assert_eq!(spinning.losses_by_location().len(), 1);
    assert!((spinning.losses_by_location()[0].1 - 0.7).abs() < 1e-12);
    // A damper turns the other way against its reaction: that is a loss, and it lands at the
    // constraint's own point.
    let mut damped = reactions.clone();
    damped
        .by_constraint_twist
        .insert(0, [0.0, 0.0, 0.0, 0.0, 0.0, -2.0]);
    let damped_losses = damped.losses_by_location();
    assert_eq!(damped_losses.len(), 1, "the hinge sits on the contact point");
    assert!((damped_losses[0].1 - (0.8 + 0.7)).abs() < 1e-12);
    assert_eq!(spinning.at_ns, 500_000_000, "07 takes its loads time-stamped");
}
