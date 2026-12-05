//! Workspace stage 021's completion checks on the physics thread's world: an Area's influence
//! applied to chosen objects — members it affects with or without a Record its filter allows,
//! objects immune to it — while its target moves, and an idle Area that costs no work.

mod common;

use common::*;
use lince_dynamics::{AreaSpec, BodySpec, Force, ForceKind, ForceLaw, Outbox, RecordSet, Row};
use std::sync::Arc;

/// Two otherwise identical cards: the same size, mirrored about the Area's centre, each with a
/// Record its filter allows.
const ELIGIBLE: Row = 10;
const IMMUNE: Row = 11;
const START: [[f64; 2]; 2] = [[-180.0, 100.0], [180.0, 100.0]];

/// An Area of 800 × 800 at the origin that attracts the Records 7 and 8 toward `target` (an
/// offset from its centre), row [`IMMUNE`] immune to it.
fn area_toward(target: [f64; 2]) -> AreaSpec {
    let mut a = AreaSpec::rect([0.0, 0.0], [400.0, 400.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Simple,
        strength: 500.0,
        target: Some(target),
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order([7, 8])));
    a.immune = Arc::from(vec![IMMUNE]);
    a
}

fn twin(w: &mut lince_dynamics::World, row: Row, at: [f64; 2], record: u64) {
    let mut s = BodySpec::card(at[0], at[1], 144.0, 96.0);
    s.record = Some(record);
    add(w, row, s);
}

fn near(a: [f64; 3], b: [f64; 2], within: f64) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < within
}

/// Completion check 1: move the target and compare two otherwise identical objects, one immune.
/// Only the eligible object follows the configured influence; the region never moves.
#[test]
fn only_the_eligible_object_follows_a_moved_target() {
    let mut w = world();
    area(&mut w, 1, area_toward([0.0, -150.0]));
    twin(&mut w, ELIGIBLE, START[0], 7);
    twin(&mut w, IMMUNE, START[1], 8);
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    assert!(
        near(pos(&w, ELIGIBLE), [0.0, -150.0], 10.0),
        "the eligible card rests at the target: {:?}",
        pos(&w, ELIGIBLE)
    );
    assert!(
        near(pos(&w, IMMUNE), START[1], 1e-6),
        "the immune card stays: {:?}",
        pos(&w, IMMUNE)
    );

    let mut moved = area_toward([0.0, 150.0]);
    area(&mut w, 1, moved.clone());
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    assert!(
        near(pos(&w, ELIGIBLE), [0.0, 150.0], 10.0),
        "the eligible card follows the moved target: {:?}",
        pos(&w, ELIGIBLE)
    );
    assert!(
        near(pos(&w, IMMUNE), START[1], 1e-6),
        "the immune card still stays: {:?}",
        pos(&w, IMMUNE)
    );
    assert!(
        area_changes(&out).is_empty(),
        "moving the target changes no membership: the region did not move"
    );

    moved.immune = Arc::from(Vec::<Row>::new());
    area(&mut w, 1, moved);
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(
        !near(pos(&w, IMMUNE), START[1], 20.0),
        "no longer immune, the other card follows too: {:?}",
        pos(&w, IMMUNE)
    );
}

/// A member is moved by the Area's force though it has no Record and the Area no filter; the
/// same card, not a member, is not.
#[test]
fn a_member_with_no_record_is_attracted() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [400.0, 400.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Simple,
        strength: 500.0,
        target: None,
    });
    a.members = Arc::from(vec![ELIGIBLE]);
    area(&mut w, 1, a);
    add(
        &mut w,
        ELIGIBLE,
        BodySpec::card(START[0][0], START[0][1], 144.0, 96.0),
    );
    add(
        &mut w,
        IMMUNE,
        BodySpec::card(START[1][0], START[1][1], 144.0, 96.0),
    );
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(
        near(pos(&w, ELIGIBLE), [0.0, 0.0], 10.0),
        "the member rests at the centre: {:?}",
        pos(&w, ELIGIBLE)
    );
    assert!(
        near(pos(&w, IMMUNE), START[1], 1e-6),
        "not a member, no filter: not attracted: {:?}",
        pos(&w, IMMUNE)
    );
}

/// Completion check 2: with no membership change the Area costs no work per step. At rest, steps
/// move nothing and report no crossing; the bodies stay asleep.
#[test]
fn an_idle_area_costs_no_work() {
    let mut w = world();
    area(&mut w, 1, area_toward([0.0, -150.0]));
    twin(&mut w, ELIGIBLE, START[0], 7);
    twin(&mut w, IMMUNE, START[1], 8);
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    let before = [pos(&w, ELIGIBLE), pos(&w, IMMUNE)];
    let out = steps(&mut w, 240);
    assert!(w.at_rest(), "still at rest");
    assert!(area_changes(&out).is_empty(), "no crossing");
    assert_eq!(
        [pos(&w, ELIGIBLE), pos(&w, IMMUNE)],
        before,
        "nothing moved"
    );
}
