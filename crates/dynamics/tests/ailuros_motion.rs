//! Ailuros 08 "The moving computer" (`institute/trails/final/ailuros/08-dynamics.lingua`).
//!
//! [`base_motion`] holds the plan's named test: its "Synthetic checks" and "Evidence". The
//! Record's own numbers, quoted:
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
//! The rest of the file proves the study's plumbing: occurrences and mates read from an edited
//! assembly (`lince_scene`), mass properties moved into one frame once and explained per
//! occurrence, the Rapier world's own reactions against the static solve, and the study saved
//! under `experiments/` and reopened.
//!
//! The base frame used throughout: origin at the drive axle on the centreline at floor level,
//! `+x` towards the caster, `+y` along the axle to the left wheel's side, `+z` up.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use lince_dynamics::jointed::assembly::{
    Affected, Assembly, AssemblyError, FloorContact, MassProperties, MassTable, Provenance, Source,
    affected, from_assembly,
};
use lince_dynamics::jointed::study::{
    BodySpec, Branch, ConstraintSpec, Error, Frame, Input, MateKind, Mismatch, Prediction, Restore,
    RollingBase, Run, Runs, Sample, StudySettings, Travel, assembly_hash, floor_loads, inputs_hash,
    statics, stopping, tipping_onset, to_fixture, to_frame,
};
use lince_dynamics::jointed::{JointKind, Rig};
use lince_scene::doc::mount::{
    Attachment, Frame as MateFrame, Limits, Mate, MateKind as SceneMate, Tolerance,
};
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, Placement, Pose, Slot,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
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

fn metres(p: [f64; 3]) -> [Coordinate; 3] {
    p.map(Coordinate::binary)
}

/// A turn of `degrees` about z, as a unit quaternion `[x, y, z, w]`.
fn about_z(degrees: f64) -> [f64; 4] {
    let half = degrees.to_radians() / 2.0;
    [0.0, 0.0, half.sin(), half.cos()]
}

fn close(a: [f64; 3], b: [f64; 3], tolerance: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
}

/// One side of a mate: an occurrence and a named frame on it.
fn side(path: Vec<SlotId>, name: &str, at: [f64; 3], turn: [f64; 4]) -> Attachment {
    Attachment {
        path,
        frame: MateFrame {
            name: Text::from(name),
            pose: Pose::at(metres(at)).turned_to(turn),
        },
        envelope: None,
    }
}

/// A placed assembly of one definition per slot, posed as given, at `pose` in the root frame.
fn assembly(slots: &[(SlotId, Pose)], pose: Pose) -> (Document, SlotId) {
    let mut doc = Document::new();
    let part = |name: &str, slots: BTreeMap<SlotId, Slot>| Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    };
    let mut held = BTreeMap::new();
    for (slot, at) in slots {
        let key = RevisionId::generate();
        DocOp::Define {
            key,
            definition: part("part", BTreeMap::new()),
        }
        .apply(&mut doc)
        .expect("a part");
        held.insert(
            *slot,
            Slot {
                definition: key,
                pose: *at,
                parent: None,
            },
        );
    }
    let key = RevisionId::generate();
    DocOp::Define {
        key,
        definition: part("assembly", held),
    }
    .apply(&mut doc)
    .expect("the assembly");
    let placement = SlotId(Pid(80_000));
    DocOp::Place {
        slot: placement,
        placement: Placement::new(key, pose),
    }
    .apply(&mut doc)
    .expect("placed");
    (doc, placement)
}

fn mate(
    doc: &mut Document,
    placement: SlotId,
    a: Attachment,
    b: Attachment,
    kind: SceneMate,
    limits: Limits,
) {
    DocOp::Mate {
        slot: placement,
        from: None,
        to: Some(Mate {
            a,
            b,
            kind,
            tolerance: Tolerance::EXACT,
            limits,
            ratings: Vec::new(),
        }),
    }
    .apply(doc)
    .expect("mated");
}

/// The drive base of 08 as people edit it: a chassis and two replaceable drive pods, each pod
/// mated to the chassis. The base is placed a quarter turn about z and a metre or two off the
/// root origin, and the right pod is turned half a turn in it, so every transform between the
/// document's frames and the study's is exercised.
struct DriveBase {
    doc: Document,
    placement: SlotId,
    chassis: SlotId,
    left_pod: SlotId,
    right_pod: SlotId,
    /// The base frame, read in the document's root frame.
    reference: Frame,
}

fn drive_base() -> DriveBase {
    let chassis = SlotId(Pid(81_001));
    let left_pod = SlotId(Pid(81_002));
    let right_pod = SlotId(Pid(81_003));
    let (mut doc, placement) = assembly(
        &[
            (chassis, Pose::IDENTITY),
            (left_pod, Pose::at(metres([0.0, 0.1, 0.0]))),
            (
                right_pod,
                Pose::at(metres([0.0, -0.1, 0.0])).turned_to(about_z(180.0)),
            ),
        ],
        Pose::at(metres([1.0, 2.0, 0.0])).turned_to(about_z(90.0)),
    );
    mate(
        &mut doc,
        placement,
        side(
            vec![chassis],
            "left pod seat",
            [0.0, 0.1, 0.05],
            about_z(0.0),
        ),
        side(vec![left_pod], "seat", [0.0, 0.0, 0.05], about_z(0.0)),
        SceneMate::Fixed,
        Limits::NONE,
    );
    // The right pod is turned half a turn, so its own seat frame is turned back half a turn to
    // meet the chassis's.
    mate(
        &mut doc,
        placement,
        side(
            vec![chassis],
            "right pod seat",
            [0.0, -0.1, 0.05],
            about_z(0.0),
        ),
        side(vec![right_pod], "seat", [0.0, 0.0, 0.05], about_z(180.0)),
        SceneMate::Fixed,
        Limits::NONE,
    );
    let reference = Frame {
        name: "base".into(),
        origin_m: [1.0, 2.0, 0.0],
        basis: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    };
    DriveBase {
        doc,
        placement,
        chassis,
        left_pod,
        right_pod,
        reference,
    }
}

impl DriveBase {
    /// The Record's 20 N load on the chassis, `pod_n` derived for each pod, and the left pod
    /// weighed at `measured_left_n`, if it was.
    fn masses(&self, pod_n: f64, measured_left_n: Option<f64>) -> MassTable {
        let derived = |n: f64, at: [f64; 3], solid: &str| MassProperties {
            mass_kg: n / G,
            centre_m: at,
            inertia_kg_m2: [[0.0; 3]; 3],
            provenance: Provenance::Derived {
                solid: solid.into(),
                material: "PETG lot 4".into(),
            },
        };
        let mut table = MassTable::default();
        table.derived.insert(
            vec![self.chassis],
            derived(20.0, [0.05, 0.0, 0.10], "chassis r3"),
        );
        table.derived.insert(
            vec![self.left_pod],
            derived(pod_n, [0.0, 0.0, 0.05], "drive pod r2"),
        );
        table.derived.insert(
            vec![self.right_pod],
            derived(pod_n, [0.0, 0.0, 0.05], "drive pod r2"),
        );
        if let Some(n) = measured_left_n {
            table.measured.insert(
                vec![self.left_pod],
                MassProperties {
                    provenance: Provenance::Measured {
                        source: "bench scale 2, pod 7".into(),
                    },
                    ..derived(n, [0.0, 0.0, 0.05], "")
                },
            );
        }
        table
    }

    /// The floor contacts the study chooses: each pod's wheel under its own origin, and the
    /// caster 200 mm ahead of the axle on the chassis.
    fn contacts(&self) -> Vec<FloorContact> {
        vec![
            FloorContact {
                occurrence: vec![self.left_pod],
                at_m: [0.0; 3],
            },
            FloorContact {
                occurrence: vec![self.right_pod],
                at_m: [0.0; 3],
            },
            FloorContact {
                occurrence: vec![self.chassis],
                at_m: [0.2, 0.0, 0.0],
            },
        ]
    }

    fn study(&self, masses: &MassTable) -> Result<Assembly, AssemblyError> {
        from_assembly(
            &self.doc,
            self.placement,
            masses,
            &self.contacts(),
            &self.reference,
        )
    }

    /// The left wheel's, the right wheel's and the caster's normal loads, newtons, solved from
    /// the study.
    fn wheel_loads(&self, study: &Assembly) -> [f64; 3] {
        let reactions =
            statics(&study.bodies, &study.constraints, [0.0, 0.0, -G]).expect("three supports");
        std::array::from_fn(|contact| {
            let k = study
                .sources
                .iter()
                .position(|s| *s == Source::Floor(contact))
                .expect("each contact is a constraint");
            reactions.by_constraint[&k][2]
        })
    }
}

/// `base_motion`: the synthetic checks and the evidence of 08, under the plan's name, so
/// `cargo test -p lince-dynamics --test ailuros_motion base_motion` runs every one of them.
mod base_motion {
    use super::*;

    /// A run of the rolling base, keyed like the study keys a checkpoint.
    fn run(
        assembly_hash: &str,
        left: &Input,
        right: &Input,
        step_ns: u64,
        prediction: Prediction,
        from: Sample,
    ) -> Run {
        let samples = RollingBase::AILUROS
            .trace(left, right, step_ns, SECOND_NS, prediction, from)
            .expect("a prescribed run");
        Run {
            prediction,
            assembly_hash: assembly_hash.into(),
            solver: SOLVER.into(),
            inputs_hash: inputs_hash(&[left.clone(), right.clone()]),
            step_ns,
            samples,
        }
    }

    /// The solver a rolling run is keyed to.
    const SOLVER: &str = "lince.motion-study/rolling/1";

    /// One forward turn of a wheel joint over one second.
    fn one_turn(joint: usize) -> Input {
        Input::Prescribed {
            joint,
            series: vec![(0, 0.0), (SECOND_NS, TAU)],
        }
    }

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
        // Moment balance about the axle, checked independently of the force balance: the
        // caster's 5 N at 200 mm balances the 20 N at 50 mm.
        let about_axle: f64 = reactions
            .by_contact
            .iter()
            .map(|c| c.at_m[0] * c.normal_n)
            .sum();
        assert!(
            (about_axle - 20.0 * 0.05).abs() <= FORCE_TOLERANCE * 0.2,
            "the moment about the axle balances: {about_axle} N·m against 1.0 N·m"
        );
        // And about the centreline: the two wheels push equally either side of it.
        let about_centreline: f64 = reactions
            .by_contact
            .iter()
            .map(|c| c.at_m[1] * c.normal_n)
            .sum();
        assert!(about_centreline.abs() <= FORCE_TOLERANCE * 0.1);
        // Nothing moves, so nothing is lost and no power crosses the constraints.
        assert_eq!(reactions.power_w(), 0.0);
        assert!(
            reactions
                .losses_by_location()
                .iter()
                .all(|(_, w)| *w == 0.0)
        );
        assert_eq!(reactions.losses_by_location().len(), 3, "one per contact");
    }

    /// 08: "One forward turn of both wheels advances the axle midpoint 100π mm", at the original
    /// step and at the halved step, each from its own reset.
    #[test]
    fn one_forward_turn_of_both_wheels_advances_the_midpoint_by_a_hundred_pi_millimetres() {
        let base = RollingBase::AILUROS;
        assert_eq!(base.wheel_radius_m, 0.05);
        assert_eq!(base.track_m, 0.2);
        let expected = 0.1 * PI; // 100π mm = 0.1π m.
        let mut ends = Vec::new();
        for step_ns in [STEP_NS, HALF_STEP_NS] {
            let trace = run(
                "synthetic",
                &one_turn(0),
                &one_turn(1),
                step_ns,
                Prediction::Ideal,
                Sample::start(),
            );
            let end = trace.samples.last().expect("a last sample").travel;
            assert!(
                (end.at_m[0] - expected).abs() <= POSITION_TOLERANCE,
                "at {step_ns} ns a step, {} m forward against {expected} m",
                end.at_m[0]
            );
            assert!(
                end.at_m[1].abs() <= POSITION_TOLERANCE,
                "no sideways travel"
            );
            assert!(
                end.heading_rad.abs() <= HEADING_TOLERANCE,
                "no turn: {} rad",
                end.heading_rad
            );
            // The wheels rolled out exactly what the body travelled.
            assert!((end.wheel_travel_m - end.body_travel_m).abs() <= POSITION_TOLERANCE);
            // Every step is a sample, in order, ending on the second.
            assert!(trace.samples.windows(2).all(|w| w[0].at_ns < w[1].at_ns));
            assert_eq!(trace.samples.last().map(|s| s.at_ns), Some(SECOND_NS));
            ends.push(trace);
        }
        // "Halve the time step and report changes in distance": the report, and it is inside
        // the limits.
        let change = ends[0].difference(&ends[1]).expect("the same prediction");
        assert!(change.position_m <= POSITION_TOLERANCE, "{change:?}");
        assert!(change.heading_rad <= HEADING_TOLERANCE, "{change:?}");
    }

    /// 08: "turn the right wheel half a revolution forward and the left half a revolution back.
    /// The midpoint stays fixed and the heading changes left by (50π − (−50π)) / 200 = π/2
    /// radians."
    #[test]
    fn half_a_revolution_each_way_turns_left_by_pi_over_two_about_a_fixed_midpoint() {
        let back = Input::Prescribed {
            joint: 0,
            series: vec![(0, 0.0), (SECOND_NS, -PI)],
        };
        let forward = Input::Prescribed {
            joint: 1,
            series: vec![(0, 0.0), (SECOND_NS, PI)],
        };
        for step_ns in [STEP_NS, HALF_STEP_NS] {
            let trace = run(
                "synthetic",
                &back,
                &forward,
                step_ns,
                Prediction::Ideal,
                Sample::start(),
            );
            let end = trace.samples.last().expect("a last sample").travel;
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
            // The wheels did turn: half a revolution back on the left, forward on the right.
            assert!((end.wheel_angle_rad[0] + PI).abs() <= HEADING_TOLERANCE);
            assert!((end.wheel_angle_rad[1] - PI).abs() <= HEADING_TOLERANCE);
            // Halfway through, the heading is halfway: a steady spin, not a jump at the end.
            let middle = trace
                .samples
                .iter()
                .min_by_key(|s| s.at_ns.abs_diff(SECOND_NS / 2))
                .expect("a middle sample");
            let fraction = middle.at_ns as f64 / SECOND_NS as f64;
            assert!(
                (middle.travel.heading_rad - FRAC_PI_2 * fraction).abs() <= HEADING_TOLERANCE,
                "{} rad at {} ns",
                middle.travel.heading_rad,
                middle.at_ns
            );
        }
    }

    /// 08: "Lower traction until the wheels slip and compare wheel travel with body travel." A
    /// slipping run is a separate prediction and is never compared against an ideal one as if
    /// it were the same.
    #[test]
    fn a_slipping_run_is_a_separate_prediction_and_travels_less_than_its_wheels_say() {
        let slipping = Prediction::Slipping { traction: 0.6 };
        assert_eq!(slipping.name(), "slipping contact");
        assert_eq!(Prediction::Ideal.name(), "ideal rolling");
        let slipped = run(
            "synthetic",
            &one_turn(0),
            &one_turn(1),
            STEP_NS,
            slipping,
            Sample::start(),
        );
        let end = slipped.samples.last().expect("a last sample").travel;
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
        // Compared with an ideal run, it is refused: two predictions, reported apart.
        let ideal = run(
            "synthetic",
            &one_turn(0),
            &one_turn(1),
            STEP_NS,
            Prediction::Ideal,
            Sample::start(),
        );
        let refused = slipped
            .difference(&ideal)
            .expect_err("separate predictions");
        assert_eq!(
            refused.to_string(),
            "slipping contact and ideal rolling are separate predictions"
        );
        // Its change under a halved step is reported against its own kind only.
        let halved = run(
            "synthetic",
            &one_turn(0),
            &one_turn(1),
            HALF_STEP_NS,
            slipping,
            Sample::start(),
        );
        let change = slipped.difference(&halved).expect("the same prediction");
        assert!(
            change.body_travel_m.abs() <= POSITION_TOLERANCE,
            "{change:?}"
        );
    }

    /// 08: "Restore midway on the same build and compare ordered samples."
    #[test]
    fn a_run_restored_midway_matches_the_uninterrupted_one_sample_for_sample() {
        let (bodies, constraints) = in_base_frame(0.0);
        let hash = assembly_hash(&bodies, &constraints);
        let whole = run(
            &hash,
            &one_turn(0),
            &one_turn(1),
            STEP_NS,
            Prediction::Ideal,
            Sample::start(),
        );
        let midway = whole.samples[whole.samples.len() / 2];
        let checkpoint = whole
            .checkpoint(midway.at_ns)
            .expect("a sample at that instant");
        assert_eq!(checkpoint.assembly_hash, hash);
        assert_eq!(checkpoint.solver, SOLVER);
        assert_eq!(
            Travel::decode(&checkpoint.state),
            Ok(midway.travel),
            "a checkpoint's state round-trips"
        );
        assert_eq!(whole.checkpoint(midway.at_ns + 1), None, "no sample there");
        let from = checkpoint
            .restore(&hash, SOLVER, &whole.inputs_hash)
            .expect("the checkpoint restores on the same build");
        let resumed = run(
            &hash,
            &one_turn(0),
            &one_turn(1),
            STEP_NS,
            Prediction::Ideal,
            from,
        );
        assert_eq!(
            resumed.samples.as_slice(),
            &whole.samples[whole.samples.len() / 2..],
            "the ordered samples agree exactly"
        );
        // Other inputs are another run: the same checkpoint is refused for them.
        let other = inputs_hash(&[one_turn(0), one_turn(0)]);
        assert!(matches!(
            checkpoint.restore(&hash, SOLVER, &other),
            Err(Restore::Stale(Mismatch::Inputs { .. }))
        ));
    }

    /// 08: "Swap the left pod for a heavier one. Reject the old checkpoint, recompute the loads
    /// and retain the first trace for comparison." The pod is swapped in the assembly people
    /// edit: a measured pod replaces the derived one, the study is read again from the document,
    /// and its loads are solved again from it.
    #[test]
    fn a_heavier_left_pod_rejects_the_old_checkpoint_and_changes_the_loads() {
        let base = drive_base();
        let first = base
            .study(&base.masses(2.0, None))
            .expect("the first study");
        let first_hash = assembly_hash(&first.bodies, &first.constraints);
        // Each pod's 2 N stands over its own wheel: 7.5 + 2 N there, and the caster keeps 5 N.
        let before = base.wheel_loads(&first);
        assert!((before[0] - 9.5).abs() <= FORCE_TOLERANCE, "{before:?}");
        assert!((before[1] - 9.5).abs() <= FORCE_TOLERANCE, "{before:?}");
        assert!((before[2] - 5.0).abs() <= FORCE_TOLERANCE, "{before:?}");

        let mut runs = Runs::default();
        let first_run = runs.record(run(
            &first_hash,
            &one_turn(0),
            &one_turn(1),
            STEP_NS,
            Prediction::Ideal,
            Sample::start(),
        ));
        let kept = runs.get(first_run).expect("the first run").clone();
        let old = kept
            .checkpoint(kept.samples[60].at_ns)
            .expect("a checkpoint");

        // Swap the left pod for one weighed at 12 N.
        let swapped = base
            .study(&base.masses(2.0, Some(12.0)))
            .expect("the study after the swap");
        let new_hash = assembly_hash(&swapped.bodies, &swapped.constraints);
        assert_ne!(first_hash, new_hash, "a pod exchange is an assembly change");
        let pod = swapped
            .contributions
            .iter()
            .find(|c| c.occurrence == vec![base.left_pod])
            .expect("the left pod's contribution");
        assert_eq!(
            pod.provenance,
            Provenance::Measured {
                source: "bench scale 2, pod 7".into()
            }
        );
        assert_eq!(pod.replaced, vec![(vec![base.left_pod], 2.0 / G)]);

        let Err(Restore::Stale(refused)) = old.restore(&new_hash, SOLVER, &kept.inputs_hash) else {
            panic!("the old checkpoint must be rejected");
        };
        assert_eq!(refused.key(), "assembly hash");
        assert_eq!(
            refused.to_string(),
            format!("this checkpoint's assembly hash is {first_hash}, the run's is {new_hash}")
        );
        // The loads are recomputed, not carried over: the extra 10 N sits over the left wheel.
        let after = base.wheel_loads(&swapped);
        assert!((after[0] - 19.5).abs() <= FORCE_TOLERANCE, "{after:?}");
        assert!((after[1] - 9.5).abs() <= FORCE_TOLERANCE, "{after:?}");
        assert!((after[2] - 5.0).abs() <= FORCE_TOLERANCE, "{after:?}");

        // The new run is recorded beside the first, which stays as it was, keyed to the old
        // assembly, for the comparison in 20.
        let second = runs.record(run(
            &new_hash,
            &one_turn(0),
            &one_turn(1),
            STEP_NS,
            Prediction::Ideal,
            Sample::start(),
        ));
        assert_eq!(runs.len(), 2);
        assert_eq!(
            runs.get(first_run),
            Some(&kept),
            "the first trace is retained"
        );
        assert_eq!(runs.of_assembly(&first_hash), vec![first_run]);
        assert_eq!(runs.of_assembly(&new_hash), vec![second]);
    }

    /// 08 "branch at rest for a powered-down pod swap. Rebuild affected bodies and joints before
    /// restarting": the base rolls half a turn and stops; the left pod is swapped while it
    /// stands; the branch starts where it stood, keyed to the new assembly, and only the left
    /// pod's body, its mate and its wheel contact are rebuilt.
    #[test]
    fn a_pod_swapped_at_rest_branches_from_where_the_base_stood_and_rebuilds_only_its_body() {
        let base = drive_base();
        let first = base
            .study(&base.masses(2.0, None))
            .expect("the first study");
        let first_hash = assembly_hash(&first.bodies, &first.constraints);
        // Half a turn forward in the first half second, then standing still with the power off.
        let half_then_stop = |joint: usize| Input::Prescribed {
            joint,
            series: vec![(0, 0.0), (SECOND_NS / 2, PI), (SECOND_NS, PI)],
        };
        let mut runs = Runs::default();
        let first_run = runs.record(run(
            &first_hash,
            &half_then_stop(0),
            &half_then_stop(1),
            STEP_NS,
            Prediction::Ideal,
            Sample::start(),
        ));
        let kept = runs.get(first_run).expect("the first run").clone();
        // The step that starts after the stop is at rest; one in the first half is not.
        let moving = kept.samples[30].at_ns;
        let still = kept.samples[90].at_ns;
        assert!(moving < SECOND_NS / 2 && still > SECOND_NS / 2);
        assert!(!kept.at_rest(30) && kept.at_rest(90) && !kept.at_rest(0));

        let swapped = base
            .study(&base.masses(2.0, Some(12.0)))
            .expect("the study after the swap");
        let new_hash = assembly_hash(&swapped.bodies, &swapped.constraints);
        assert_eq!(
            runs.branch_at_rest(first_run, moving, &new_hash),
            Err(Branch::Moving { at_ns: moving }),
            "a pod is never swapped while the base rolls"
        );
        assert_eq!(
            runs.branch_at_rest(first_run, still, &first_hash),
            Err(Branch::SameAssembly)
        );
        assert_eq!(
            runs.branch_at_rest(first_run, still + 1, &new_hash),
            Err(Branch::NoSample { at_ns: still + 1 })
        );
        assert_eq!(
            runs.branch_at_rest(7, still, &new_hash),
            Err(Branch::NoRun { run: 7 })
        );
        let start = runs
            .branch_at_rest(first_run, still, &new_hash)
            .expect("the base stands still there");
        // Half a turn of a 50 mm wheel: π × 0.05 m straight ahead, and the clock carries on.
        assert_eq!(start.at_ns, still);
        assert!((start.travel.at_m[0] - PI * RollingBase::AILUROS.wheel_radius_m).abs() < 1e-12);
        assert!(start.travel.at_m[1].abs() < 1e-12 && start.travel.heading_rad.abs() < 1e-12);

        // Only the left pod changed: its body, the mate that holds it and its wheel contact are
        // rebuilt; the chassis, the right pod, their mate and the other two contacts are not.
        let index = |occurrence: SlotId| {
            swapped
                .bodies
                .iter()
                .position(|b| b.occurrence == vec![base.placement, occurrence])
                .expect("each pod is a body")
        };
        let left = index(base.left_pod);
        let rebuilt = affected(&first, &swapped);
        assert_eq!(rebuilt.bodies, vec![left]);
        let touching_left: Vec<usize> = (0..swapped.constraints.len())
            .filter(|k| swapped.constraints[*k].a == left || swapped.constraints[*k].b == left)
            .collect();
        assert_eq!(
            touching_left.len(),
            2,
            "the left pod's mate and its wheel contact"
        );
        assert_eq!(rebuilt.constraints, touching_left);
        assert_eq!(
            affected(&first, &first),
            Affected::default(),
            "no change, no rebuild"
        );

        // The branch restarts from where the base stood, on the new assembly, and the first run
        // and its trace stay as they were.
        let branch = runs.record(run(
            &new_hash,
            &half_then_stop(0),
            &half_then_stop(1),
            STEP_NS,
            Prediction::Ideal,
            start,
        ));
        let resumed = runs.get(branch).expect("the branch");
        assert_eq!(resumed.samples[0], start);
        assert_eq!(runs.get(first_run), Some(&kept));
        assert_eq!(runs.of_assembly(&new_hash), vec![branch]);
    }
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
    let hinge = vec![ConstraintSpec::at(
        0,
        1,
        MateKind::Revolute,
        [0.0, 0.0, 0.1],
    )];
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
    assert!(
        text.contains(r#""schema": "lince.motion-study/1""#),
        "{text}"
    );
    assert!(
        text.contains(r#""slip_tolerance_m_s""#),
        "units are explicit"
    );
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
    assert_eq!(
        damped_losses.len(),
        1,
        "the hinge sits on the contact point"
    );
    assert!((damped_losses[0].1 - (0.8 + 0.7)).abs() < 1e-12);
    assert_eq!(
        spinning.at_ns, 500_000_000,
        "07 takes its loads time-stamped"
    );
}

/// 08 "Map each occurrence to a body and each mate to a constraint", read from the assembly
/// people edit rather than built by hand: one body per occurrence with a mass, one constraint
/// per mate with its paired frames, and the study's floor contacts, all in the base frame.
#[test]
fn occurrences_of_the_edited_assembly_become_bodies_and_its_mates_constraints() {
    let base = drive_base();
    let study = base.study(&base.masses(2.0, None)).expect("the study");
    assert_eq!(study.bodies.len(), 4, "the floor and three occurrences");
    assert!(study.bodies[0].is_ground(), "the floor is body 0");
    let occurrences: Vec<Vec<SlotId>> = study.bodies[1..]
        .iter()
        .map(|b| b.occurrence.clone())
        .collect();
    assert_eq!(
        occurrences,
        vec![
            vec![base.placement, base.chassis],
            vec![base.placement, base.left_pod],
            vec![base.placement, base.right_pod],
        ],
        "each body is traced back to its placement path"
    );
    // The base is placed a quarter turn about z at (1, 2, 0): read in the base frame, the load
    // is back 50 mm ahead of the axle and the pods' centres over their wheels, the right pod's
    // through its own half turn.
    assert!(study.bodies.iter().all(|b| b.frame.name == "base"));
    assert!(close(study.bodies[1].centre_m, [0.05, 0.0, 0.10], 1e-12));
    assert!(close(study.bodies[2].centre_m, [0.0, 0.1, 0.05], 1e-12));
    assert!(close(study.bodies[3].centre_m, [0.0, -0.1, 0.05], 1e-12));
    assert_eq!(
        study.sources,
        vec![
            Source::Mate(0),
            Source::Mate(1),
            Source::Floor(0),
            Source::Floor(1),
            Source::Floor(2),
        ]
    );
    // Each mate is one constraint, its two frames carried into the base frame as the pair they
    // are: they meet at the pod seat with the base frame's own axes.
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (k, y) in [(0, 0.1), (1, -0.1)] {
        let c = &study.constraints[k];
        assert_eq!(c.kind, MateKind::Fixed);
        assert_eq!((c.a, c.b), (1, 2 + k), "the chassis and its pod");
        assert!(
            close(c.anchor_a.origin_m, [0.0, y, 0.05], 1e-12),
            "{:?}",
            c.anchor_a
        );
        assert!(
            close(c.anchor_b.origin_m, [0.0, y, 0.05], 1e-12),
            "{:?}",
            c.anchor_b
        );
        for i in 0..3 {
            assert!(
                close(c.anchor_a.basis[i], axes[i], 1e-12),
                "{:?}",
                c.anchor_a
            );
            assert!(
                close(c.anchor_b.basis[i], axes[i], 1e-12),
                "{:?}",
                c.anchor_b
            );
        }
        assert_eq!(c.limits, None, "a fixed mate has no travel");
    }
    for (k, at) in [
        (2, [0.0, 0.1, 0.0]),
        (3, [0.0, -0.1, 0.0]),
        (4, [0.2, 0.0, 0.0]),
    ] {
        let c = &study.constraints[k];
        assert_eq!(c.kind, MateKind::Planar, "a resting contact");
        assert_eq!(c.a, 0, "against the floor");
        assert!(close(c.anchor_a.origin_m, at, 1e-12), "{:?}", c.anchor_a);
        assert!(
            close(c.anchor_a.axis(2), [0.0, 0.0, 1.0], 1e-12),
            "the floor pushes up"
        );
    }
    // And they reach the Rapier world: one body each, one joint per constraint.
    let half = vec![[0.02; 3]; study.bodies.len()];
    let fixture = to_fixture(
        &study.bodies,
        &study.constraints,
        &StudySettings::default(),
        &half,
    )
    .expect("a fixture");
    assert_eq!(fixture.bodies.len(), 4);
    assert_eq!(fixture.mates.len(), 5);
    for (body, spec) in fixture.bodies.iter().zip(&study.bodies) {
        assert_eq!(body.source, spec.source());
    }
    Rig::new(fixture).expect("the rigid world takes it");
}

/// A mate keeps its kind and its travel on the way to the study: a revolute mate's degrees
/// become radians and a keyed mate is a fixed one. What cannot be a constraint is refused by
/// name.
#[test]
fn a_mate_keeps_its_kind_and_travel_and_what_cannot_be_a_constraint_is_refused_by_name() {
    let chassis = SlotId(Pid(82_001));
    let head = SlotId(Pid(82_002));
    let pod = SlotId(Pid(82_003));
    let badge = SlotId(Pid(82_004));
    let (mut doc, placement) = assembly(
        &[
            (chassis, Pose::IDENTITY),
            (head, Pose::at(metres([0.0, 0.0, 0.3]))),
            (pod, Pose::at(metres([0.0, 0.1, 0.0]))),
            (badge, Pose::at(metres([0.1, 0.0, 0.2]))),
        ],
        Pose::IDENTITY,
    );
    let turn = about_z(0.0);
    mate(
        &mut doc,
        placement,
        side(vec![chassis], "head pivot", [0.0, 0.0, 0.3], turn),
        side(vec![head], "pivot", [0.0, 0.0, 0.0], turn),
        SceneMate::Revolute,
        Limits {
            lower: Decimal {
                mantissa: -30,
                scale: 0,
            },
            upper: Decimal {
                mantissa: 45,
                scale: 0,
            },
        },
    );
    mate(
        &mut doc,
        placement,
        side(vec![chassis], "pod key", [0.0, 0.1, 0.0], turn),
        side(vec![pod], "key", [0.0, 0.0, 0.0], turn),
        SceneMate::Keyed,
        Limits::NONE,
    );
    let part = |n: f64| MassProperties {
        mass_kg: n / G,
        centre_m: [0.0; 3],
        inertia_kg_m2: [[1e-4, 0.0, 0.0], [0.0, 1e-4, 0.0], [0.0, 0.0, 1e-4]],
        provenance: Provenance::Derived {
            solid: "part r1".into(),
            material: "PETG lot 4".into(),
        },
    };
    let mut masses = MassTable::default();
    for (slot, n) in [(chassis, 20.0), (head, 3.0), (pod, 2.0)] {
        masses.derived.insert(vec![slot], part(n));
    }
    let study =
        from_assembly(&doc, placement, &masses, &[], &Frame::common("study")).expect("the study");
    assert_eq!(study.bodies.len(), 3, "no floor was chosen");
    assert!(study.bodies.iter().all(|b| !b.is_ground()));
    let tilt = &study.constraints[0];
    assert_eq!(tilt.kind, MateKind::Revolute);
    let (lo, hi) = tilt.limits.expect("a revolute mate's travel");
    assert!(
        (lo + PI / 6.0).abs() < 1e-15 && (hi - PI / 4.0).abs() < 1e-15,
        "{lo} {hi}"
    );
    assert!(close(tilt.anchor_a.origin_m, [0.0, 0.0, 0.3], 1e-12));
    let key = &study.constraints[1];
    assert_eq!(
        key.kind,
        MateKind::Fixed,
        "a key decides the way round, not the motion"
    );
    assert_eq!(key.limits, None);

    // A mate naming an occurrence that has no mass is refused, never dropped.
    mate(
        &mut doc,
        placement,
        side(vec![chassis], "badge seat", [0.1, 0.0, 0.2], turn),
        side(vec![badge], "seat", [0.0, 0.0, 0.0], turn),
        SceneMate::Fixed,
        Limits::NONE,
    );
    let refused = from_assembly(&doc, placement, &masses, &[], &Frame::common("study"))
        .expect_err("the badge has no mass");
    assert_eq!(
        refused,
        AssemblyError::Massless {
            source: Source::Mate(2),
            occurrence: vec![badge],
        }
    );
    assert_eq!(
        refused.to_string(),
        format!("mate 2 names occurrence {badge}, which no body with a mass holds")
    );
}

/// The nested pod of 08: a pod with its housing and a wheel inside it, and, when `axle`, the
/// wheel mated to the housing on its axle.
fn nested_pod(axle: bool) -> (Document, SlotId, [SlotId; 3]) {
    let mut doc = Document::new();
    let part = |name: &str, slots: BTreeMap<SlotId, Slot>| Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    };
    let leaf = |doc: &mut Document, name: &str| {
        let key = RevisionId::generate();
        DocOp::Define {
            key,
            definition: part(name, BTreeMap::new()),
        }
        .apply(doc)
        .expect("a part");
        key
    };
    let housing_key = leaf(&mut doc, "housing");
    let wheel_key = leaf(&mut doc, "wheel");
    let pod = SlotId(Pid(83_001));
    let housing = SlotId(Pid(83_002));
    let wheel = SlotId(Pid(83_003));
    let slot = |definition, at: [f64; 3]| Slot {
        definition,
        pose: Pose::at(metres(at)),
        parent: None,
    };
    let pod_key = RevisionId::generate();
    DocOp::Define {
        key: pod_key,
        definition: part(
            "drive pod",
            BTreeMap::from([
                (housing, slot(housing_key, [0.0, 0.0, 0.0])),
                (wheel, slot(wheel_key, [0.0, 0.02, 0.0])),
            ]),
        ),
    }
    .apply(&mut doc)
    .expect("a pod");
    let base_key = RevisionId::generate();
    DocOp::Define {
        key: base_key,
        definition: part("base", BTreeMap::from([(pod, slot(pod_key, [0.0; 3]))])),
    }
    .apply(&mut doc)
    .expect("a base");
    let placement = SlotId(Pid(83_000));
    DocOp::Place {
        slot: placement,
        placement: Placement::new(base_key, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");
    if axle {
        let turn = about_z(0.0);
        mate(
            &mut doc,
            placement,
            side(vec![pod, housing], "axle", [0.0, 0.02, 0.0], turn),
            side(vec![pod, wheel], "hub", [0.0, 0.0, 0.0], turn),
            SceneMate::Revolute,
            Limits {
                lower: Decimal {
                    mantissa: -36_000,
                    scale: 0,
                },
                upper: Decimal {
                    mantissa: 36_000,
                    scale: 0,
                },
            },
        );
    }
    (doc, placement, [pod, housing, wheel])
}

/// 08 "Support measured overrides with provenance and detect double-counted subassemblies."
/// An occurrence's mass holds everything below it, so a subassembly and a part of it counted
/// together are refused, and a subassembly weighed whole replaces the derived values of its
/// parts and names what it replaced.
#[test]
fn a_subassembly_and_its_part_counted_together_are_refused_and_a_measured_whole_replaces_its_parts()
{
    let derived = |n: f64| MassProperties {
        mass_kg: n,
        centre_m: [0.0; 3],
        inertia_kg_m2: [[1e-4, 0.0, 0.0], [0.0, 1e-4, 0.0], [0.0, 0.0, 1e-4]],
        provenance: Provenance::Derived {
            solid: "pod r2".into(),
            material: "PETG lot 4".into(),
        },
    };
    let measured = |n: f64| MassProperties {
        provenance: Provenance::Measured {
            source: "bench scale 2".into(),
        },
        ..derived(n)
    };
    let (doc, placement, [pod, housing, wheel]) = nested_pod(true);
    let study =
        |masses: &MassTable| from_assembly(&doc, placement, masses, &[], &Frame::common("study"));

    // The housing and the wheel, each derived, are two bodies the axle joins.
    let mut parts = MassTable::default();
    parts.derived.insert(vec![pod, housing], derived(0.3));
    parts.derived.insert(vec![pod, wheel], derived(0.1));
    let two = study(&parts).expect("two bodies on an axle");
    assert_eq!(two.bodies.len(), 2);
    assert_eq!(two.constraints.len(), 1);
    assert_eq!(two.constraints[0].kind, MateKind::Revolute);
    assert!((two.transformed.total_mass_kg - 0.4).abs() < 1e-15);

    // The pod's derived mass already holds its wheel: both together count the wheel twice.
    let mut both = parts.clone();
    both.derived.insert(vec![pod], derived(0.4));
    let refused = study(&both).expect_err("a double count");
    assert_eq!(
        refused,
        AssemblyError::DoubleCounted {
            whole: vec![pod],
            part: vec![pod, housing],
            table: "derived",
        }
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "the derived mass of occurrence {pod} already holds occurrence {pod}/{housing}: a \
             subassembly and its part are counted twice"
        )
    );
    // So does a measured wheel inside a derived pod, and a measured pod beside a measured wheel.
    let mut inside = MassTable::default();
    inside.derived.insert(vec![pod], derived(0.4));
    inside.measured.insert(vec![pod, wheel], measured(0.12));
    assert!(matches!(
        study(&inside),
        Err(AssemblyError::DoubleCounted {
            table: "derived",
            ..
        })
    ));
    let mut twice = MassTable::default();
    twice.measured.insert(vec![pod], measured(0.45));
    twice.measured.insert(vec![pod, wheel], measured(0.12));
    assert!(matches!(
        study(&twice),
        Err(AssemblyError::DoubleCounted {
            table: "measured",
            ..
        })
    ));

    // The pod weighed whole replaces the derived housing and wheel, and says so.
    let mut weighed = parts.clone();
    weighed.measured.insert(vec![pod], measured(0.45));
    let (bare, bare_placement, _) = nested_pod(false);
    let whole = from_assembly(
        &bare,
        bare_placement,
        &weighed,
        &[],
        &Frame::common("study"),
    )
    .expect("one body");
    assert_eq!(whole.bodies.len(), 1);
    assert!((whole.transformed.total_mass_kg - 0.45).abs() < 1e-15);
    let c = &whole.contributions[0];
    assert_eq!(c.occurrence, vec![pod]);
    assert_eq!(c.provenance.describe(), "measured: bench scale 2");
    assert_eq!(
        c.replaced,
        vec![(vec![pod, housing], 0.3), (vec![pod, wheel], 0.1)]
    );
    // With the axle mate, the wheel now moves with the pod it was weighed in, so the mate joins
    // one body to itself: refused by name rather than kept as a constraint that holds nothing.
    assert_eq!(
        study(&weighed).expect_err("one body"),
        AssemblyError::WithinOneBody { mate: 0 }
    );
}

/// 08 "Derive each body's mass, centre of mass and inertia tensor in a common frame", by hand:
/// a 2 kg body with principal moments 0.01, 0.02 and 0.03 kg·m², authored in a frame turned a
/// quarter turn about z at (1, 2, 0) with its centre 0.1 m along that frame's x, and a 1 kg
/// point mass at (1, 1.9, 0).
///
/// - The quarter turn carries local x onto common y, so the first centre is (1, 2.1, 0) and its
///   inertia about x and y swap: 0.02, 0.01, 0.03.
/// - The combined centre is (2 × 2.1 + 1.9) / 3 = 6.1 / 3 along y.
/// - The two centres stand 0.2 / 3 and 0.4 / 3 from it along y, so the parallel-axis terms add
///   2 × (0.2/3)² + 1 × (0.4/3)² = 0.08 / 3 about x and about z, and nothing about y.
#[test]
fn mass_properties_move_into_one_frame_with_their_inertia_turned_and_shifted() {
    let turned = Frame {
        name: "pod".into(),
        origin_m: [1.0, 2.0, 0.0],
        basis: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    };
    let mut bodies = vec![
        BodySpec {
            occurrence: occurrence(8_201),
            mass_kg: 2.0,
            inertia_kg_m2: [[0.01, 0.0, 0.0], [0.0, 0.02, 0.0], [0.0, 0.0, 0.03]],
            centre_m: [0.1, 0.0, 0.0],
            frame: turned,
        },
        BodySpec::point(
            occurrence(8_202),
            1.0,
            [0.0, 0.0, 0.0],
            Frame::at("head", [1.0, 1.9, 0.0]),
        ),
    ];
    let moved = to_frame(&mut bodies, &Frame::common("common")).expect("one transform");
    assert!(
        close(bodies[0].centre_m, [1.0, 2.1, 0.0], 1e-12),
        "{:?}",
        bodies[0].centre_m
    );
    let own = bodies[0].inertia_kg_m2;
    let expected_own = [[0.02, 0.0, 0.0], [0.0, 0.01, 0.0], [0.0, 0.0, 0.03]];
    for i in 0..3 {
        assert!(close(own[i], expected_own[i], 1e-15), "{own:?}");
    }
    assert!((moved.total_mass_kg - 3.0).abs() < 1e-15);
    assert!(
        close(moved.centre_m, [1.0, 6.1 / 3.0, 0.0], 1e-12),
        "{:?}",
        moved.centre_m
    );
    let expected = [
        [0.02 + 0.08 / 3.0, 0.0, 0.0],
        [0.0, 0.01, 0.0],
        [0.0, 0.0, 0.03 + 0.08 / 3.0],
    ];
    for i in 0..3 {
        assert!(
            close(moved.inertia_kg_m2[i], expected[i], 1e-12),
            "{:?}",
            moved.inertia_kg_m2
        );
    }
}

/// 08 "Explain how each occurrence contributes": every body's share of the mass, its centre and
/// its own and parallel-axis inertia, which add up to the assembly's, and where the numbers
/// came from.
#[test]
fn each_occurrence_explains_its_share_of_the_mass_properties() {
    let base = drive_base();
    let study = base
        .study(&base.masses(2.0, Some(12.0)))
        .expect("the study");
    let c = &study.contributions;
    assert_eq!(c.len(), 3, "one per occurrence body, not the floor");
    // 20 N, 12 N and 2 N of 34 N.
    for (contribution, share) in c.iter().zip([20.0 / 34.0, 12.0 / 34.0, 2.0 / 34.0]) {
        assert!(
            (contribution.share - share).abs() < 1e-12,
            "{contribution:?}"
        );
    }
    assert!((c.iter().map(|x| x.share).sum::<f64>() - 1.0).abs() < 1e-12);
    // The parts add up to the whole the transform reports.
    for i in 0..3 {
        for j in 0..3 {
            let sum: f64 = c
                .iter()
                .map(|x| x.own_inertia_kg_m2[i][j] + x.parallel_axis_kg_m2[i][j])
                .sum();
            assert!((sum - study.transformed.inertia_kg_m2[i][j]).abs() < 1e-12);
        }
    }
    // The combined centre, by hand: (20 × 0.05) / 34 ahead, (12 − 2) × 0.1 / 34 to the left,
    // and (20 × 0.10 + 14 × 0.05) / 34 up.
    assert!(close(
        study.transformed.centre_m,
        [1.0 / 34.0, 1.0 / 34.0, 2.7 / 34.0],
        1e-12
    ));
    assert_eq!(
        c[0].provenance.describe(),
        "derived from chassis r3 in PETG lot 4"
    );
    assert_eq!(c[1].provenance.describe(), "measured: bench scale 2, pod 7");
    assert!(c[0].replaced.is_empty());
    assert_eq!(c[1].replaced, vec![(vec![base.left_pod], 2.0 / G)]);
}

/// 08 "Expose power and reactions to 17 and 07" from the Rapier world itself: the reaction a
/// mate applies, read from the held body's own balance over each step, against the static solve
/// that never touches the integrator. A cantilever on a fixed mate carries the weight and its
/// moment; a pendulum hanging at rest from a ball joint carries the weight alone. A body held by
/// two joints cannot have its total split between them, so no reaction is guessed for either.
#[test]
fn the_rigid_world_holds_a_body_with_the_reaction_the_static_solve_predicts() {
    let frame = base_frame();
    let body = |centre: [f64; 3]| BodySpec {
        occurrence: occurrence(8_302),
        mass_kg: 2.0,
        inertia_kg_m2: [[0.01, 0.0, 0.0], [0.0, 0.02, 0.0], [0.0, 0.0, 0.03]],
        centre_m: centre,
        frame: frame.clone(),
    };
    let cases = [
        (MateKind::Fixed, [0.1, 0.0, 0.5], [0.0, 0.0, 0.5]),
        (MateKind::Spherical, [0.1, 0.0, 0.4], [0.1, 0.0, 0.5]),
    ];
    for (kind, centre, anchor) in cases {
        let bodies = vec![
            BodySpec::ground(occurrence(8_301), frame.clone()),
            body(centre),
        ];
        let constraints = vec![ConstraintSpec::at(0, 1, kind, anchor)];
        let oracle = statics(&bodies, &constraints, [0.0, 0.0, -G]).expect("a determinate hold");
        let expected = oracle.by_constraint[&0];
        let fixture = to_fixture(
            &bodies,
            &constraints,
            &StudySettings::default(),
            &[[0.05; 3], [0.05; 3]],
        )
        .expect("a fixture");
        let mut rig = Rig::new(fixture).expect("a rig");
        assert_eq!(rig.mate_wrench(0), None, "no reaction before a step");
        for _ in 0..240 {
            rig.step();
        }
        let got = rig.mate_wrench(0).expect("the mate's reaction");
        assert_eq!(
            rig.constraint_wrench(1),
            Some(got),
            "the only joint carries it all"
        );
        for k in 0..3 {
            assert!(
                (got[k] - expected[k]).abs() <= FORCE_TOLERANCE,
                "{} force {k}: {} against {}",
                kind.name(),
                got[k],
                expected[k]
            );
            assert!(
                (got[3 + k] - expected[3 + k]).abs() <= FORCE_TOLERANCE,
                "{} moment {k}: {} against {}",
                kind.name(),
                got[3 + k],
                expected[3 + k]
            );
        }
    }
    // Two joints on one body: the total is known, the split is not.
    let bodies = vec![
        BodySpec::ground(occurrence(8_301), frame.clone()),
        body([0.1, 0.0, 0.4]),
    ];
    let twice = vec![
        ConstraintSpec::at(0, 1, MateKind::Spherical, [0.1, 0.0, 0.5]),
        ConstraintSpec::at(0, 1, MateKind::Spherical, [0.1, 0.0, 0.45]),
    ];
    let fixture = to_fixture(
        &bodies,
        &twice,
        &StudySettings::default(),
        &[[0.05; 3], [0.05; 3]],
    )
    .expect("a fixture");
    let mut rig = Rig::new(fixture).expect("a rig");
    for _ in 0..60 {
        rig.step();
    }
    assert_eq!(rig.mate_wrench(0), None);
    assert_eq!(rig.mate_wrench(1), None);
    let total = rig.constraint_wrench(1).expect("the total");
    assert!((total[2] - 2.0 * G).abs() <= FORCE_TOLERANCE, "{total:?}");
}

/// 08 "Keep the time step, contact parameters and initial state in `experiments/`": saved as
/// a file under the project's `experiments/`, reopened from it, and refused when damaged.
#[test]
fn the_study_is_saved_under_experiments_and_reopened_from_the_file() {
    use lince_dynamics::jointed::study::{ContactParameters, InitialBody, InitialState};
    let root = std::env::temp_dir().join(format!("lince-motion-study-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let settings = StudySettings {
        step_ns: HALF_STEP_NS,
        contact: ContactParameters {
            friction: 0.6,
            restitution: 0.0,
            slip_tolerance: 5e-4,
        },
        initial: InitialState {
            at_ns: 0,
            bodies: vec![InitialBody {
                centre_m: [0.05, 0.0, 0.10],
                ..Default::default()
            }],
        },
    };
    let path = settings.save(&root, "base-motion").expect("saved");
    assert_eq!(path, root.join("experiments").join("base-motion.json"));
    assert!(
        !root
            .join("experiments")
            .join("base-motion.json.partial")
            .exists()
    );
    let reopened = StudySettings::open(&root, "base-motion").expect("reopened");
    assert_eq!(reopened, settings);
    let text = std::fs::read_to_string(&path).expect("the file");
    assert!(
        text.contains(r#""schema": "lince.motion-study/1""#),
        "{text}"
    );
    assert!(text.contains(r#""step_ns": 4166666"#), "{text}");
    // A name that would leave `experiments/` is refused before anything is written.
    for name in ["../escape", "a/b", "", "Base", "-x"] {
        assert!(
            matches!(settings.save(&root, name), Err(Error::Malformed(_))),
            "{name:?}"
        );
    }
    // A file in another unit is refused, never reinterpreted.
    std::fs::write(&path, text.replace(r#""time": "ns""#, r#""time": "ms""#)).expect("written");
    let refused = StudySettings::open(&root, "base-motion").expect_err("a file in ms");
    assert_eq!(
        refused,
        Error::Units {
            field: "time",
            found: "ms".into(),
            expected: "ns".into(),
        }
    );
    assert_eq!(refused.to_string(), "time is in ms, not in ns");
    assert!(matches!(
        StudySettings::open(&root, "missing"),
        Err(Error::Io(_))
    ));
    std::fs::remove_dir_all(&root).expect("cleaned up");
}

/// 08 "Compare a level surface, a slope … Track wheel loads, traction … stopping distance …
/// Report loss of contact and the onset of tipping", on the Record's base, quasi-statically.
/// Every expected value is worked by hand from the Record's geometry: the 20 N load stands
/// x = 50 mm ahead of the axle and h = 100 mm up, the caster L = 200 mm ahead, the wheels
/// ±100 mm either side.
#[test]
fn the_floor_loads_shift_with_acceleration_and_slope_and_name_the_tipping_onset() {
    let (bodies, constraints) = in_base_frame(0.0);
    let m = 20.0 / G;
    let level = [0.0, 0.0, -G];
    let normal = |loads: &lince_dynamics::jointed::study::FloorLoads, k: usize| loads.normal_n[&k];

    // At rest on level ground the floor carries the Record's three static reactions.
    let still = floor_loads(&bodies, &constraints, level, [0.0; 3]).expect("three contacts");
    assert!((normal(&still, CASTER) - 5.0).abs() <= FORCE_TOLERANCE);
    assert!((normal(&still, LEFT) - 7.5).abs() <= FORCE_TOLERANCE);
    assert!(still.traction_n.iter().all(|t| t.abs() <= FORCE_TOLERANCE));
    assert!(still.lifting.is_empty());

    // Accelerating forward at a, the load's inertia pulls back at h and unloads the caster:
    // N_caster = (m g x − m a h) / L, zero at a = g x / h = 4.905 m/s².
    let (onset, contact) = tipping_onset(&bodies, &constraints, level, [1.0, 0.0, 0.0])
        .expect("loads")
        .expect("forward acceleration tips the base back");
    assert_eq!(contact, CASTER);
    assert!((onset - G * 0.05 / 0.10).abs() < 1e-9, "{onset} m/s²");
    let hard = floor_loads(&bodies, &constraints, level, [6.0, 0.0, 0.0]).expect("loads");
    assert!((normal(&hard, CASTER) - (m * G * 0.05 - m * 6.0 * 0.10) / 0.2).abs() < 1e-9);
    assert_eq!(hard.lifting, vec![CASTER], "the caster leaves the floor");
    assert!(
        (hard.traction_n[0] - m * 6.0).abs() < 1e-9,
        "the floor pushes the base on"
    );

    // On a 10° slope facing uphill, gravity has a component −g sin θ along x: the caster keeps
    // (m g cos θ x − m g sin θ h) / L = 5 cos θ − 10 sin θ newtons, the wheels share the rest,
    // and the floor must hold 20 sin θ newtons up the slope.
    let theta = 10f64.to_radians();
    let slope = [-G * theta.sin(), 0.0, -G * theta.cos()];
    let uphill = floor_loads(&bodies, &constraints, slope, [0.0; 3]).expect("loads");
    let caster = 5.0 * theta.cos() - 10.0 * theta.sin();
    assert!((normal(&uphill, CASTER) - caster).abs() <= FORCE_TOLERANCE);
    for wheel in [LEFT, RIGHT] {
        let each = (20.0 * theta.cos() - caster) / 2.0;
        assert!((normal(&uphill, wheel) - each).abs() <= FORCE_TOLERANCE);
    }
    assert!((uphill.traction_n[0] - 20.0 * theta.sin()).abs() <= FORCE_TOLERANCE);

    // Braking on the two drive wheels with μ = 0.8 from 0.5 m/s. Braking at a moves m a h / L
    // onto the caster, so the wheels hold 15 − m a h / L newtons and m a = μ (15 − m a / 2):
    // a = 0.8 × 15 / (1.4 m) ≈ 4.204 m/s², long before the wheels would lift at 1.5 g.
    let stop = stopping(&bodies, &constraints, level, 0.5, 0.8, &[LEFT, RIGHT]).expect("a stop");
    let a = 0.8 * 15.0 / (m * (1.0 + 0.8 * 0.5));
    assert_eq!(stop.limited_by, "traction");
    assert!((stop.deceleration_m_s2 - a).abs() < 1e-9, "{stop:?}");
    assert!(
        (stop.distance_m - 0.25 / (2.0 * a)).abs() < 1e-9,
        "{stop:?}"
    );
    let (lift, wheel) = tipping_onset(&bodies, &constraints, level, [-1.0, 0.0, 0.0])
        .expect("loads")
        .expect("hard braking lifts the drive wheels");
    assert!(
        (lift - 1.5 * G).abs() < 1e-9 && (wheel == LEFT || wheel == RIGHT),
        "{lift} {wheel}"
    );
    // A grip too good to slip is limited by tipping instead.
    let sticky = stopping(
        &bodies,
        &constraints,
        level,
        0.5,
        50.0,
        &[LEFT, RIGHT, CASTER],
    )
    .expect("a stop");
    assert_eq!(sticky.limited_by, "tipping");
    assert!(
        (sticky.deceleration_m_s2 - 1.5 * G).abs() < 1e-9,
        "{sticky:?}"
    );

    // A fourth contact makes the normal loads indeterminate: refused, not shared out by a guess.
    let mut four = constraints.clone();
    four.push(ConstraintSpec::at(1, 0, MateKind::Planar, [0.2, 0.05, 0.0]));
    assert!(matches!(
        floor_loads(&bodies, &four, level, [0.0; 3]),
        Err(Error::Indeterminate { unknowns: 4 })
    ));
}
