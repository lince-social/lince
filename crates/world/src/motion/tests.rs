//! Stage 039's completion checks on the fixture arm: the idle-to-walk transition played on two
//! occurrences at different times, a joint curve inspected and incompatible retargets refused;
//! the sampled clips inside their stated error against the authored curves, and a distant
//! occurrence updating at the lower rate until it is approached.

use lince_wire::stepping::{SECOND, Stepping, Time, Value};

use super::clip::MILLISECOND;
use super::fixture::{self as clips, IDLE, TOLERANCE, TRANSITION, WALK};
use super::*;
use crate::math::Vec3;
use crate::skin::Rig;
use crate::skin::fixture::{self as arm, ELBOW, SHOULDER, WRIST};

const MS: Time = MILLISECOND;

fn domain(a: (usize, f32), b: (usize, f32)) -> (Rig, Motion) {
    let rig = arm::rig();
    let sampled = clips::sampled(&rig).expect("the fixture clips sample");
    let mut m = Motion::new("Arms", rig.len(), sampled).expect("a domain");
    assert_eq!(m.add("A", a.0, TRANSITION, a.1), Ok(0));
    assert_eq!(m.add("B", b.0, TRANSITION, b.1), Ok(1));
    (rig, m)
}

fn bend(o: &Occurrence, joint: u16, axis: Vec3) -> f32 {
    o.pose.bend(usize::from(joint), axis)
}

fn occurrence(m: &Motion, k: usize) -> Occurrence {
    m.occurrences().get(k).cloned().expect("an occurrence")
}

#[test]
fn the_idle_to_walk_transition_plays_on_two_occurrences_at_different_times() {
    let (rig, mut m) = domain((IDLE, 3.0), (IDLE, 3.0));
    let joints = rig.len();
    let clip_a = m.port(0, Which::Clip).expect("A's clip port");
    let clip_b = m.port(1, Which::Clip).expect("B's clip port");

    // A starts walking at 0.5 s, through its port on the kernel's clock.
    m.advance_to(500 * MS);
    m.set_input(clip_a, Value::Int(WALK as i64))
        .expect("A enters Walk");
    m.advance_to(700 * MS);
    let (a, b) = (occurrence(&m, 0), occurrence(&m, 1));
    assert_eq!(
        a.transition.map(|t| (t.to, t.start, t.length)),
        Some((WALK, 500 * MS, TRANSITION))
    );
    assert!(a.blend > 0.0 && a.blend < 1.0, "{}", a.blend);
    let blend_a = m.port(0, Which::Blend).expect("A's blend port");
    assert_eq!(m.output(blend_a), Some(Value::Real(f64::from(a.blend))));
    assert!(b.transition.is_none() && b.clip == IDLE && b.blend == 0.0);
    // The blended elbow lies between Idle's and Walk's at that time.
    let t = a.last.expect("A updated");
    let from = m.clips()[IDLE].pose(joints, t).bend(usize::from(ELBOW), Vec3::Z);
    let to = m.clips()[WALK]
        .pose(joints, t - 500 * MS)
        .bend(usize::from(ELBOW), Vec3::Z);
    let now = bend(&a, ELBOW, Vec3::Z);
    assert!(
        now >= from.min(to) - 1e-3 && now <= from.max(to) + 1e-3 && (from - to).abs() > 1.0,
        "{from} {now} {to}"
    );
    // B is unchanged by A's transition: its pose is Idle's.
    let tb = b.last.expect("B updated");
    assert!(
        (bend(&b, SHOULDER, Vec3::Z)
            - m.clips()[IDLE]
                .pose(joints, tb)
                .bend(usize::from(SHOULDER), Vec3::Z))
        .abs()
            < 1e-4
    );

    // A has finished its transition; B starts at 1.25 s.
    m.advance_to(SECOND);
    let (a, b) = (occurrence(&m, 0), occurrence(&m, 1));
    assert!(a.clip == WALK && a.transition.is_none() && a.since == 500 * MS);
    assert!(b.clip == IDLE && b.transition.is_none());
    m.advance_to(1_250 * MS);
    m.set_input(clip_b, Value::Int(WALK as i64))
        .expect("B enters Walk");
    m.advance_to(1_450 * MS);
    let (a, b) = (occurrence(&m, 0), occurrence(&m, 1));
    assert!(a.clip == WALK && a.transition.is_none());
    assert_eq!(b.transition.map(|t| t.start), Some(1_250 * MS));
    assert!(b.blend > 0.0 && b.blend < 1.0);

    // Both walk, each at its own phase.
    m.advance_to(2 * SECOND);
    let (a, b) = (occurrence(&m, 0), occurrence(&m, 1));
    assert!(a.clip == WALK && b.clip == WALK && b.since == 1_250 * MS);
    for o in [&a, &b] {
        let t = o.last.expect("updated");
        let expected = m.clips()[WALK].pose(joints, t - o.since);
        for j in [SHOULDER, ELBOW] {
            assert!(
                (bend(o, j, Vec3::Z) - expected.bend(usize::from(j), Vec3::Z)).abs() < 1e-4
            );
        }
        assert!(
            (bend(o, WRIST, Vec3::X) - expected.bend(usize::from(WRIST), Vec3::X)).abs() < 1e-4
        );
    }
    // A is half way through its step (shoulder back at −115°); B a quarter step behind.
    assert!((bend(&a, SHOULDER, Vec3::Z) + 115.0).abs() < 0.2);
    assert!((bend(&a, SHOULDER, Vec3::Z) - bend(&b, SHOULDER, Vec3::Z)).abs() > 5.0);
    // Entering the clip it already plays does nothing.
    assert_eq!(m.transition(0, WALK), Ok(false));
    assert_eq!(m.transition(0, 7), Err(PlayError::NoClip(7)));

    // Inspect a joint curve: Walk's elbow.
    let walk = clips::walk();
    let elbow = walk.channel(ELBOW, Axis::Z).expect("Walk drives the elbow");
    let view = inspect(&walk, &m.clips()[WALK], &rig, elbow, 101).expect("a curve");
    assert_eq!(view.joint, "Elbow");
    assert_eq!(view.keys.len(), 5);
    assert_eq!(view.authored.len(), 101);
    assert_eq!(view.samples.len(), m.clips()[WALK].times.len());
    assert_eq!(view.rate, 60);
    assert!((view.authored[25].1 - 35.0).abs() < 1e-9);
    assert!(view.measured > 0.0 && view.measured <= view.stated);
    assert!(
        view.line()
            .starts_with("Walk · Elbow Z: 5 smooth keys from 15.0° to 40.0° · sampled at 60 Hz"),
        "{}",
        view.line()
    );

    // A compatible retarget: the longer forearm (lengths differ, axes agree).
    let longer = arm::longer_forearm(&rig);
    let r = retarget(&walk, &rig, &longer, &Map::by_name(&rig, &longer)).expect("compatible");
    assert_eq!(r.channels.len(), 3);
    assert_eq!(
        r.lineage,
        vec![format!("Walk on rig {}", rig.revision().short())]
    );
    assert!(Sampled::bake(&r, TOLERANCE).is_ok());

    // Incompatible: the wrist's rest axes are turned a quarter turn.
    let turned = clips::turned_wrist(&rig);
    let refused = retarget(&walk, &rig, &turned, &Map::by_name(&rig, &turned));
    match &refused {
        Err(RetargetError::Axes { joint, degrees }) => {
            assert_eq!(joint, "Wrist");
            assert!((degrees - 90.0).abs() < 0.5, "{degrees}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        refused
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
            .starts_with("Wrist's rest axes are turned 90° from the source's")
    );
    // Idle never drives the wrist, so it carries over.
    assert!(retarget(&clips::idle(), &rig, &turned, &Map::by_name(&rig, &turned)).is_ok());

    // A differently named mechanism: by name nothing maps; an explicit map does.
    let mech = clips::mechanism();
    assert_eq!(
        retarget(&walk, &rig, &mech, &Map::by_name(&rig, &mech)),
        Err(RetargetError::Unmapped {
            joint: "Shoulder".to_string()
        })
    );
    let mapped = retarget(
        &walk,
        &rig,
        &mech,
        &Map::of(&[("Shoulder", "Base"), ("Elbow", "Link"), ("Wrist", "Tip")]),
    )
    .expect("an explicit map");
    assert_eq!(
        mapped.channels.iter().map(|c| c.joint).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(
        retarget(
            &walk,
            &rig,
            &mech,
            &Map::of(&[("Shoulder", "Base"), ("Elbow", "Link"), ("Wrist", "Hand")]),
        ),
        Err(RetargetError::Missing {
            joint: "Wrist".to_string(),
            target: "Hand".to_string()
        })
    );
    assert_eq!(
        retarget(
            &walk,
            &rig,
            &mech,
            &Map::of(&[("Shoulder", "Link"), ("Elbow", "Base"), ("Wrist", "Tip")]),
        ),
        Err(RetargetError::Hierarchy {
            joint: "Elbow".to_string(),
            ancestor: "Shoulder".to_string()
        })
    );
    assert_eq!(
        retarget(
            &walk,
            &rig,
            &mech,
            &Map::of(&[("Shoulder", "Base"), ("Elbow", "Tip"), ("Wrist", "Tip")]),
        ),
        Err(RetargetError::Duplicate {
            target: "Tip".to_string()
        })
    );
}

#[test]
fn the_sampled_clip_stays_inside_its_stated_error_and_a_distant_occurrence_updates_less_often() {
    let rig = arm::rig();
    for clip in clips::clips() {
        assert_eq!(clip.validate(&rig), Ok(()));
        let s = Sampled::bake(&clip, TOLERANCE).expect("bakes");
        assert!(s.error <= TOLERANCE, "{} {}", clip.name, s.error);
        let measured = s.measure(&clip, MS);
        assert!(
            measured > 0.0 && measured <= s.error,
            "{}: measured {measured} against the stated {}",
            clip.name,
            s.error
        );
        for c in 0..s.channels() {
            assert!(s.measure_channel(&clip, c, MS) <= s.per_channel[c]);
        }
        let n = s.channels();
        for (i, &t) in s.times.iter().enumerate() {
            for (c, ch) in clip.channels.iter().enumerate() {
                let stored = f64::from(s.values[i * n + c]);
                assert!((stored - ch.curve.value(t, clip.period())).abs() <= 1e-4);
            }
        }
        assert!(s.bytes() > 0);
    }
    // The rate is chosen by the bound: Walk needs 60 Hz, Idle 30 Hz; Walk at 30 Hz is outside the
    // tolerance, and its own (larger) stated bound still holds.
    let walk = clips::walk();
    assert_eq!(Sampled::bake(&walk, TOLERANCE).map(|s| s.rate), Ok(60));
    assert_eq!(Sampled::bake(&clips::idle(), TOLERANCE).map(|s| s.rate), Ok(30));
    let coarse = Sampled::at_rate(&walk, 30);
    assert!(coarse.error > TOLERANCE);
    assert!(coarse.measure(&walk, MS) <= coarse.error);
    assert!(matches!(
        Sampled::bake(&walk, 1e-9),
        Err(ClipError::Tolerance { .. })
    ));
    assert_eq!(Sampled::bake(&walk, 0.0), Err(ClipError::BadTolerance));

    // A near occurrence at the full rate, a distant one at the reduced rate.
    let (_, mut m) = domain((WALK, 3.0), (WALK, 30.0));
    assert_eq!(occurrence(&m, 0).rate, Rate::Full);
    assert_eq!(occurrence(&m, 1).rate, Rate::Reduced);
    let rate_b = m.port(1, Which::Rate).expect("B's rate port");
    let distance_b = m.port(1, Which::Distance).expect("B's distance port");
    assert_eq!(m.output(rate_b), Some(Value::Int(15)));
    assert_eq!(m.feedthrough().len(), 4);
    m.advance_to(SECOND);
    let counts = |m: &Motion| (occurrence(m, 0).updates, occurrence(m, 1).updates);
    let (a0, b0) = counts(&m);
    m.advance_to(2 * SECOND);
    let (a1, b1) = counts(&m);
    assert!((59..=61).contains(&(a1 - a0)), "{}", a1 - a0);
    assert!((14..=16).contains(&(b1 - b0)), "{}", b1 - b0);
    // Between its updates the distant pose is held.
    let held = occurrence(&m, 1).pose;
    let last = occurrence(&m, 1).last.expect("updated");
    assert!(occurrence(&m, 1).next > last + play::FULL.period);
    assert_eq!(occurrence(&m, 1).pose, held);

    // Approached: back at the full rate at once.
    m.set_input(distance_b, Value::Real(3.0))
        .expect("B approaches");
    assert_eq!(m.output(rate_b), Some(Value::Int(60)));
    assert_eq!(occurrence(&m, 1).next, 2 * SECOND);
    m.advance_to(3 * SECOND);
    let (a2, b2) = counts(&m);
    assert!((59..=61).contains(&(a2 - a1)));
    assert!((60..=62).contains(&(b2 - b1)), "{}", b2 - b1);

    // The gap between the two distances keeps the rate from flickering.
    assert_eq!(m.set_distance(1, 18.0), Ok(Rate::Full));
    assert_eq!(m.set_distance(1, 25.0), Ok(Rate::Reduced));
    assert_eq!(m.set_distance(1, 18.0), Ok(Rate::Reduced));
    assert_eq!(m.set_distance(1, 10.0), Ok(Rate::Full));
    assert_eq!(m.set_distance(1, f32::NAN), Err(PlayError::Distance));
    assert!(m.set_input(distance_b, Value::Int(3)).is_err());
    assert!(m.set_input(rate_b, Value::Int(3)).is_err());

    // A snapshot restores the same state.
    let snapshot = m.get_state();
    let hash = m.state_hash();
    assert_eq!(snapshot.hash, hash);
    m.advance_to(4 * SECOND);
    assert_ne!(m.state_hash(), hash);
    assert_eq!(m.set_state(&snapshot), Ok(()));
    assert_eq!(m.state_hash(), hash);
}

#[test]
fn invalid_clips_are_refused_with_their_reason() {
    let rig = arm::rig();
    let mut c = clips::walk();
    c.channels[1].curve.keys.swap(1, 2);
    assert_eq!(
        c.validate(&rig),
        Err(ClipError::Order {
            channel: 1,
            key: 2
        })
    );
    let mut c = clips::walk();
    c.channels[0].curve.keys[2].value = -60.0;
    assert_eq!(c.validate(&rig), Err(ClipError::Loop { channel: 0 }));
    let mut c = clips::walk();
    c.channels[2].joint = 9;
    assert_eq!(
        c.validate(&rig),
        Err(ClipError::Joint {
            channel: 2,
            joint: 9
        })
    );
    let mut c = clips::walk();
    c.channels[2].curve.keys[1].value = f64::NAN;
    assert_eq!(
        c.validate(&rig),
        Err(ClipError::Value {
            channel: 2,
            key: 1
        })
    );
    let mut c = clips::walk();
    c.channels[2].axis = Axis::Z;
    c.channels[2].joint = ELBOW;
    assert_eq!(c.validate(&rig), Err(ClipError::Repeated { channel: 2 }));
    let mut c = clips::idle();
    c.duration = 0;
    assert_eq!(c.validate(&rig), Err(ClipError::Duration(0)));
    assert!(
        retarget(&c, &rig, &rig, &Map::by_name(&rig, &rig))
            .is_err_and(|e| matches!(e, RetargetError::Source(_)))
    );
}
