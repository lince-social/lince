mod common;

use common::*;
use lince_dynamics::{
    AreaRules, AreaSpec, Axis, BodySpec, Change, Conflict, Decimal, DynContentEvent, DynEvent,
    Force, ForceKind, ForceLaw, Immunity, Influence, Outbox, PauseReason, Pose, QuantityOp, Reach,
    RecordSet, Rule, Sort, WorldCmd, WorldSettings,
};
use std::sync::Arc;

fn record_card(w: &mut lince_dynamics::World, row: u32, x: f64, y: f64, record: u64) {
    let mut s = BodySpec::card(x, y, 280.0, 112.0);
    s.record = Some(record);
    add(w, row, s);
}

fn rules(entry: Option<Rule>, leaving: Option<Rule>) -> Option<Box<AreaRules>> {
    Some(Box::new(AreaRules {
        entry,
        leaving,
        enabled: true,
        filter: None,
    }))
}

fn rule(q: Option<i64>, assert: &[&str], retract: &[&str]) -> Rule {
    Rule {
        quantity: q.map(|v| QuantityOp::Set(Decimal::int(v))),
        assert: assert.iter().map(|s| s.to_string()).collect(),
        retract: retract.iter().map(|s| s.to_string()).collect(),
        ..Rule::default()
    }
}

fn kanban(w: &mut lince_dynamics::World) {
    let mut todo = AreaSpec::rect([0.0, 0.0], [400.0, 300.0]);
    todo.exclude_right_edge = true;
    let mut review = AreaSpec::rect([800.0, 0.0], [400.0, 300.0]);
    review.exclude_right_edge = true;
    area(w, 1, todo);
    area(w, 2, review);
    apply(
        w,
        WorldCmd::SetRules {
            area: 1,
            rules: rules(
                Some(rule(Some(1), &["todo"], &[])),
                Some(rule(Some(0), &[], &["todo"])),
            ),
        },
    );
    apply(
        w,
        WorldCmd::SetRules {
            area: 2,
            rules: rules(Some(rule(Some(-4), &["review"], &[])), None),
        },
    );
}

fn drag(w: &mut lince_dynamics::World, row: u32, from: [f64; 2], to: [f64; 2], n: usize) -> Outbox {
    let mut all = Outbox::default();
    let mut o = hold(w, row, from[0], from[1]);
    all.stage.append(&mut o.stage);
    for k in 1..=n {
        let t = k as f64 / n as f64;
        let mut o = hold(
            w,
            row,
            from[0] + (to[0] - from[0]) * t,
            from[1] + (to[1] - from[1]) * t,
        );
        all.stage.append(&mut o.stage);
        all.content.append(&mut o.content);
        w.step(&mut all);
    }
    for _ in 0..3 {
        w.step(&mut all);
    }
    all
}

#[test]
fn the_right_edge_rule_puts_a_card_on_a_shared_edge_in_one_column() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, 400.0, 0.0, 7);
    assert_eq!(w.inside(10), Some(&[2u32][..]));
}

#[test]
fn appearing_inside_or_drawing_an_area_over_cards_is_not_a_crossing() {
    let mut w = world();
    kanban(&mut w);
    let out = {
        let mut s = BodySpec::card(0.0, 0.0, 280.0, 112.0);
        s.record = Some(7);
        apply(&mut w, WorldCmd::AddBody { row: 10, spec: s })
    };
    assert!(
        area_changes(&out).is_empty() && out.content.is_empty(),
        "a card appearing inside an Area does not enter it: {out:?}"
    );
    assert!(
        out.stage.iter().all(|e| matches!(
            e,
            DynEvent::Membership(c) if c.row == 10 && c.left.is_empty() && *c.entered == [1]
        )) && out.stage.len() == 1,
        "{out:?}"
    );
    let out = apply(
        &mut w,
        WorldCmd::SetArea {
            area: 3,
            spec: Box::new(AreaSpec::rect([0.0, 0.0], [1_000.0, 1_000.0])),
        },
    );
    assert!(area_changes(&out).is_empty());
    assert_eq!(w.inside(10), Some(&[1u32, 3][..]));
    assert_eq!(w.record_inside(7), vec![1, 3]);
}

#[test]
fn restoring_a_layout_updates_membership_without_a_crossing_or_record_write() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let out = apply(
        &mut w,
        WorldCmd::Restore {
            row: 10,
            pose: Pose::flat(800.0, 0.0),
        },
    );
    assert_eq!(w.inside(10), Some(&[2u32][..]));
    assert_eq!(w.record_inside(7), vec![2]);
    assert!(writes(&out).is_empty() && area_changes(&out).is_empty());
    assert!(out.stage.iter().any(|e| matches!(
        e,
        DynEvent::Membership(c) if c.row == 10 && *c.left == [1] && *c.entered == [2]
    )));
}

#[test]
fn a_kanban_move_by_drag_is_one_change_written_once_on_release() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let out = drag(&mut w, 10, [0.0, 0.0], [800.0, 0.0], 40);
    let previews = area_changes(&out);
    assert!(
        !previews.is_empty() && previews.iter().all(|c| c.held),
        "{previews:?}"
    );
    assert!(
        writes(&out).is_empty(),
        "nothing is written while the card is held"
    );
    let out = apply(
        &mut w,
        WorldCmd::Release {
            row: 10,
            vel: Some([0.0; 3]),
            cancel: false,
        },
    );
    let settled = area_changes(&out);
    assert_eq!(settled.len(), 1);
    assert!(!settled[0].held && *settled[0].left == [1] && *settled[0].entered == [2]);
    let ws = writes(&out);
    assert_eq!(ws.len(), 1, "one change for the move");
    assert!(matches!(
        out.content.last(),
        Some(DynContentEvent::Released { row: 10, record: 7 })
    ));
    let c: &Change = ws[0];
    assert_eq!(c.record, 7);
    assert_eq!(
        c.quantity,
        Some(QuantityOp::Set(Decimal::int(-4))),
        "the value entered wins"
    );
    assert_eq!(c.retract, vec!["todo".to_string()]);
    assert_eq!(c.assert, vec!["review".to_string()]);
}

#[test]
fn through_and_out_again_writes_nothing_and_escape_writes_nothing() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let out = drag(&mut w, 10, [0.0, 0.0], [800.0, 0.0], 20);
    assert!(writes(&out).is_empty());
    let mut back = drag(&mut w, 10, [800.0, 0.0], [0.0, 10.0], 20);
    let rel = apply(
        &mut w,
        WorldCmd::Release {
            row: 10,
            vel: Some([0.0; 3]),
            cancel: false,
        },
    );
    back.content.extend(rel.content);
    back.stage.extend(rel.stage);
    assert!(
        writes(&back).is_empty(),
        "the card ended where it started: nothing for either column"
    );
    assert!(
        area_changes(&back).iter().all(|c| c.held),
        "no settled change"
    );
    let out = drag(&mut w, 10, [0.0, 10.0], [800.0, 0.0], 20);
    assert!(writes(&out).is_empty());
    let out = apply(
        &mut w,
        WorldCmd::Release {
            row: 10,
            vel: None,
            cancel: true,
        },
    );
    assert!(writes(&out).is_empty() && area_changes(&out).is_empty());
    assert_eq!(w.inside(10), Some(&[1u32][..]));
}

#[test]
fn a_record_is_inside_while_any_of_its_cards_is() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, -200.0, 0.0, 7);
    record_card(&mut w, 11, 200.0, 0.0, 7);
    let out = apply(
        &mut w,
        WorldCmd::Move {
            row: 10,
            pose: Pose::flat(-2_000.0, 0.0),
        },
    );
    assert_eq!(area_changes(&out).len(), 1, "the card left");
    assert!(
        writes(&out).is_empty(),
        "the Record is still inside through its other card"
    );
    let out = apply(
        &mut w,
        WorldCmd::Move {
            row: 11,
            pose: Pose::flat(2_000.0, 2_000.0),
        },
    );
    let ws = writes(&out);
    assert_eq!(ws.len(), 1, "now the Record left Todo");
    assert_eq!(ws[0].quantity, Some(QuantityOp::Set(Decimal::int(0))));
}

#[test]
fn conflicting_rules_suspend_the_areas_involved() {
    let mut w = world();
    kanban(&mut w);
    area(&mut w, 3, AreaSpec::rect([800.0, 0.0], [100.0, 100.0]));
    apply(
        &mut w,
        WorldCmd::SetRules {
            area: 3,
            rules: rules(Some(rule(None, &[], &["review"])), None),
        },
    );
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let out = apply(
        &mut w,
        WorldCmd::Move {
            row: 10,
            pose: Pose::flat(800.0, 0.0),
        },
    );
    assert!(writes(&out).is_empty());
    let s = out.content.iter().find_map(|e| {
        if let DynContentEvent::Suspended {
            areas, conflict, ..
        } = e
        {
            Some((areas.clone(), conflict.clone()))
        } else {
            None
        }
    });
    assert_eq!(
        s,
        Some((
            vec![1, 2, 3].into_boxed_slice(),
            Conflict::Concept("review".into())
        ))
    );
}

#[test]
fn repeated_crossings_pause_the_area_and_its_forces_until_resumed() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let mut paused = None;
    for k in 0..12 {
        let x = if k % 2 == 0 { 800.0 } else { 0.0 };
        let out = apply(
            &mut w,
            WorldCmd::Move {
                row: 10,
                pose: Pose::flat(x, 0.0),
            },
        );
        for c in writes(&out) {
            let rec = c.record;
            apply(
                &mut w,
                WorldCmd::Receipt {
                    record: rec,
                    accepted: true,
                },
            );
        }
        if let Some(p) = out.content.iter().find_map(|e| {
            if let DynContentEvent::Paused { area, reason, .. } = e {
                Some((*area, *reason))
            } else {
                None
            }
        }) {
            paused = Some((k, p));
            break;
        }
        steps(&mut w, 30);
    }
    let (k, (area, reason)) = paused.expect("an Area was paused");
    assert_eq!(reason, PauseReason::Cycle);
    assert!(
        k >= 8,
        "four applications of one direction are allowed within 10 s: paused at crossing {k}"
    );
    assert!(w.area_paused(area));
    apply(&mut w, WorldCmd::Resume { area });
    assert!(!w.area_paused(area));
}

#[test]
fn a_crossing_waits_for_the_previous_change_of_its_record() {
    let mut w = world();
    kanban(&mut w);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let first = apply(
        &mut w,
        WorldCmd::Move {
            row: 10,
            pose: Pose::flat(800.0, 0.0),
        },
    );
    assert_eq!(writes(&first).len(), 1);
    let second = apply(
        &mut w,
        WorldCmd::Move {
            row: 10,
            pose: Pose::flat(0.0, 0.0),
        },
    );
    assert!(writes(&second).is_empty(), "waiting for the backend");
    let after = apply(
        &mut w,
        WorldCmd::Receipt {
            record: 7,
            accepted: true,
        },
    );
    let ws = writes(&after);
    assert_eq!(ws.len(), 1, "settled once the first change finished");
    assert_eq!(ws[0].assert, vec!["todo".to_string()]);
    let refused = apply(
        &mut w,
        WorldCmd::Receipt {
            record: 7,
            accepted: false,
        },
    );
    assert!(refused.content.iter().any(|e| matches!(
        e,
        DynContentEvent::Suspended {
            conflict: Conflict::Refused,
            ..
        }
    )));
}

fn attract_area(law: ForceLaw, strength: f64, records: &[u64]) -> AreaSpec {
    let mut a = AreaSpec::rect([0.0, 0.0], [200.0, 200.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law,
        strength,
        target: None,
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order(
        records.iter().copied(),
    )));
    a
}

#[test]
fn simple_attraction_brings_a_matching_card_to_rest_at_the_target() {
    let mut w = world();
    area(&mut w, 1, attract_area(ForceLaw::Simple, 500.0, &[7]));
    record_card(&mut w, 10, 3_000.0, 0.0, 7);
    record_card(&mut w, 11, -3_000.0, 0.0, 8);
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    assert!(
        dist2(pos(&w, 10), [0.0, 0.0, 0.0]) < 10.0,
        "came to rest at the target: {:?}",
        pos(&w, 10)
    );
    assert_eq!(
        pos(&w, 11),
        [-3_000.0, 0.0, 0.0],
        "a Record the filter does not allow is not attracted"
    );
}

#[test]
fn an_area_with_neither_filter_nor_rules_attracts_nothing() {
    let mut w = world();
    let mut a = attract_area(ForceLaw::Simple, 500.0, &[]);
    a.selector = None;
    area(&mut w, 1, a);
    record_card(&mut w, 10, 3_000.0, 0.0, 7);
    steps(&mut w, 240);
    assert_eq!(pos(&w, 10), [3_000.0, 0.0, 0.0]);
}

#[test]
fn newtonian_attraction_pulls_and_repulsion_pushes_out_of_reach() {
    let mut w = world();
    area(&mut w, 1, attract_area(ForceLaw::Newtonian, 5_000.0, &[7]));
    record_card(&mut w, 10, 1_000.0, 0.0, 7);
    steps(&mut w, 240);
    assert!(
        pos(&w, 10)[0] < 1_000.0 - 50.0,
        "pulled in: {:?}",
        pos(&w, 10)
    );
    let mut w = world();
    area(&mut w, 1, attract_area(ForceLaw::Newtonian, 500.0, &[7]));
    record_card(&mut w, 10, 4_000.0, 0.0, 7);
    let mut out = Outbox::default();
    assert!(
        settle(&mut w, 600, &mut out) < 600,
        "a pull of 1.25 units/s² does not keep a card awake"
    );

    let mut w = world();
    let mut rep = attract_area(ForceLaw::Simple, 800.0, &[7]);
    rep.forces[0].kind = ForceKind::Repel;
    rep.reach = Reach::Shape { radius: 600.0 };
    area(&mut w, 1, rep);
    record_card(&mut w, 10, 300.0, 0.0, 7);
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(
        pos(&w, 10)[0] > 200.0 + 600.0,
        "pushed out of reach, where repulsion stops: {:?}",
        pos(&w, 10)
    );
}

#[test]
fn sorting_lays_cards_out_in_a_row_by_record() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [600.0, 300.0]);
    a.sort = Some(Sort {
        axis: Axis::Horizontal,
        reversed: false,
        strength: 400.0,
    });
    area(&mut w, 1, a);
    let mut s = |row: u32, x: f64, y: f64, rec: u64| {
        let mut b = BodySpec::card(x, y, 320.0, 96.0);
        b.record = Some(rec);
        add(&mut w, row, b);
    };
    s(10, 520.0, 150.0, 30);
    s(11, -500.0, -150.0, 10);
    s(12, 60.0, 120.0, 20);
    let mut out = Outbox::default();
    settle(&mut w, 12_000, &mut out);
    let x = |row| pos(&w, row)[0];
    assert!(
        (x(11) + 336.0).abs() < 8.0 && (x(12)).abs() < 8.0 && (x(10) - 336.0).abs() < 8.0,
        "places: {} {} {}",
        x(11),
        x(12),
        x(10)
    );
    for row in [10, 11, 12] {
        assert!(
            pos(&w, row)[1].abs() < 8.0,
            "the other coordinate is the centre's"
        );
    }
}

#[test]
fn scale_shrinks_a_card_inside_and_its_collider_follows() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [500.0, 500.0]);
    a.scale = 0.5;
    area(&mut w, 1, a);
    card(&mut w, 10, 2_000.0, 0.0);
    let out = apply(
        &mut w,
        WorldCmd::Move {
            row: 10,
            pose: Pose::flat(0.0, 0.0),
        },
    );
    assert!(
        out.stage
            .iter()
            .any(|e| matches!(e, DynEvent::Scale { row: 10, scale } if *scale == 0.5)),
        "{out:?}"
    );
    assert_eq!(w.pose(10).unwrap().scale, 0.5);
    steps(&mut w, 1);
    assert_eq!(w.collider_half(10), Some([70.0, 28.0]));
}

#[test]
fn a_shield_stops_another_areas_pull_on_what_is_inside() {
    let mut w = world();
    let mut pull = attract_area(ForceLaw::Simple, 500.0, &[7]);
    pull.centre = [5_000.0, 0.0];
    area(&mut w, 1, pull);
    let mut shield = AreaSpec::rect([0.0, 0.0], [500.0, 500.0]);
    shield.immunity = Immunity::External;
    area(&mut w, 2, shield.clone());
    record_card(&mut w, 10, 0.0, 0.0, 7);
    steps(&mut w, 120);
    assert_eq!(pos(&w, 10), [0.0, 0.0, 0.0], "a shelter from the outside");
    shield.immunity = Immunity::None;
    area(&mut w, 2, shield);
    steps(&mut w, 120);
    assert!(
        pos(&w, 10)[0] > 10.0,
        "without the shield it is pulled: {:?}",
        pos(&w, 10)
    );
}

#[test]
fn the_influence_report_says_why() {
    let mut w = world();
    let mut pull = attract_area(ForceLaw::Simple, 500.0, &[7]);
    pull.centre = [5_000.0, 0.0];
    area(&mut w, 1, pull);
    let mut shield = AreaSpec::rect([0.0, 0.0], [500.0, 500.0]);
    shield.immunity = Immunity::All;
    area(&mut w, 2, shield);
    let mut off = AreaSpec::rect([0.0, 0.0], [100.0, 100.0]);
    off.active = false;
    area(&mut w, 3, off);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let out = apply(&mut w, WorldCmd::Explain { row: 10, query: 99 });
    let Some(DynContentEvent::Influence {
        row: 10,
        query: 99,
        lines,
    }) = out.content.first()
    else {
        panic!("{out:?}")
    };
    assert_eq!(lines[0].influence, Influence::Immune { shield: 2 });
    assert!(!lines[0].inside);
    assert_eq!(lines[1].influence, Influence::Active);
    assert!(lines[1].inside);
    assert_eq!(lines[2].influence, Influence::Inactive);
}

#[test]
fn paused_workspace_rules_stop_forces_and_writes() {
    let mut w = world();
    kanban(&mut w);
    area(&mut w, 5, attract_area(ForceLaw::Simple, 500.0, &[7]));
    apply(
        &mut w,
        WorldCmd::Settings(WorldSettings {
            rules_paused: true,
            ..WorldSettings::default()
        }),
    );
    record_card(&mut w, 10, 3_000.0, 0.0, 7);
    steps(&mut w, 60);
    assert_eq!(pos(&w, 10), [3_000.0, 0.0, 0.0]);
    let out = apply(
        &mut w,
        WorldCmd::Move {
            row: 10,
            pose: Pose::flat(800.0, 0.0),
        },
    );
    assert!(writes(&out).is_empty());
}

#[test]
fn physics_off_still_works_out_membership_when_items_move() {
    let mut w = world();
    apply(
        &mut w,
        WorldCmd::Settings(WorldSettings {
            physics: false,
            ..WorldSettings::default()
        }),
    );
    kanban(&mut w);
    record_card(&mut w, 10, 0.0, 0.0, 7);
    let out = drag(&mut w, 10, [0.0, 0.0], [800.0, 0.0], 10);
    assert!(
        area_changes(&out).iter().all(|c| c.held) && !area_changes(&out).is_empty(),
        "previews while held"
    );
    let out = apply(
        &mut w,
        WorldCmd::Release {
            row: 10,
            vel: None,
            cancel: false,
        },
    );
    assert_eq!(writes(&out).len(), 1);
    assert_eq!(w.tick(), 0, "nothing stepped");
}

#[test]
fn a_strong_pull_never_throws_a_card_past_the_speed_cap() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [200.0, 200.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Newtonian,
        strength: 100_000.0,
        target: None,
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order(1..2)));
    area(&mut w, 1, a);
    record_card(&mut w, 1, 1_500.0, 0.0, 1);
    let mut top = 0.0f32;
    for _ in 0..1_200 {
        steps(&mut w, 1);
        let v = w.vel(1).unwrap().lin;
        top = top.max((v[0] * v[0] + v[1] * v[1]).sqrt());
    }
    assert!(top <= 1_000.5, "fastest {top:.1} units/s");
    assert!(top > 900.0, "it still travels at the cap: {top:.1}");
    assert!(
        pos(&w, 1)[0].abs() < 1_000.0,
        "and comes near: {:?}",
        pos(&w, 1)
    );
}

#[test]
fn physical_field_rotates_scales_and_wakes_selected_members_only() {
    let mut w = world();
    record_card(&mut w, 1, 0., 0., 7);
    record_card(&mut w, 2, 1_000., 0., 7);
    let mut spec = AreaSpec::rect([0., 0.], [300., 300.]);
    spec.selector = Some(Arc::new(RecordSet::from_query_order([7])));
    area(&mut w, 9, spec.clone());
    settle(&mut w, 200, &mut Outbox::default());
    spec.angle = std::f64::consts::FRAC_PI_2;
    spec.acceleration = lince_wire::AreaAcceleration::new([2., 0.], 100.);
    area(&mut w, 9, spec);
    let mut arrows = Vec::new();
    w.area_forces(9, &mut arrows);
    assert_eq!(arrows.len(), 1);
    assert_eq!(arrows[0].0, 1);
    assert!((arrows[0].1[1] - 200.).abs() < 0.001);
    steps(&mut w, 12);
    assert!(pos(&w, 1)[1] > 0.1);
    assert_eq!(pos(&w, 2)[1], 0.);
}

#[test]
fn membership_without_a_crossing_is_reported_once_and_never_as_a_crossing() {
    fn quiet(out: &Outbox) -> Vec<(u32, Vec<u32>, Vec<u32>, bool)> {
        out.stage
            .iter()
            .filter_map(|e| match e {
                DynEvent::Membership(c) => {
                    Some((c.row, c.entered.to_vec(), c.left.to_vec(), c.held))
                }
                _ => None,
            })
            .collect()
    }
    fn crossings(out: &Outbox) -> usize {
        out.stage
            .iter()
            .filter(|e| matches!(e, DynEvent::Area(_)))
            .count()
    }
    let mut w = world();
    let mut out = Outbox::default();
    w.apply(
        WorldCmd::SetArea {
            area: 9,
            spec: Box::new(AreaSpec::rect([0.0, 0.0], [300.0, 300.0])),
        },
        &mut out,
    );
    w.apply(
        WorldCmd::AddBody {
            row: 1,
            spec: BodySpec::card(0.0, 0.0, 280.0, 112.0),
        },
        &mut out,
    );
    w.apply(
        WorldCmd::AddBody {
            row: 2,
            spec: BodySpec::card(1_000.0, 0.0, 280.0, 112.0),
        },
        &mut out,
    );
    assert_eq!(quiet(&out), vec![(1, vec![9], vec![], false)]);
    assert_eq!(crossings(&out), 0);

    let mut out = Outbox::default();
    w.apply(
        WorldCmd::SetArea {
            area: 10,
            spec: Box::new(AreaSpec::rect([1_000.0, 0.0], [300.0, 300.0])),
        },
        &mut out,
    );
    assert_eq!(quiet(&out), vec![(2, vec![10], vec![], false)]);
    assert_eq!(crossings(&out), 0);

    let mut out = Outbox::default();
    w.apply(WorldCmd::RemoveArea { area: 9 }, &mut out);
    assert_eq!(quiet(&out), vec![(1, vec![], vec![9], false)]);
    assert_eq!(crossings(&out), 0);

    let mut out = Outbox::default();
    settle(&mut w, 400, &mut out);
    assert!(quiet(&out).is_empty());
    assert_eq!(crossings(&out), 0);
}

#[test]
fn a_held_review_is_inert_and_release_requires_the_same_live_change() {
    use lince_wire::dynamics::CrossingReview;
    for mode in ["accepted", "revoked", "rule changed", "cancelled"] {
        let mut w = world();
        kanban(&mut w);
        record_card(&mut w, 10, 0., 0., 7);
        drag(&mut w, 10, [0., 0.], [800., 0.], 40);
        let (review, answer) = CrossingReview::open(mode.to_string());
        let pending = apply(
            &mut w,
            WorldCmd::Review {
                row: 10,
                record: 7,
                review: review.clone(),
            },
        );
        assert!(pending.content.is_empty());
        assert_eq!(w.record_inside(7), vec![1]);
        let (_, Some(expected)) = answer.try_recv().unwrap().unwrap() else {
            panic!()
        };
        assert_eq!(expected.quantity, Some(QuantityOp::Set(Decimal::int(-4))));
        assert!(review.approve("digest".into()));
        assert!(!review.approve("replaced".into()));
        if mode == "revoked" {
            review.revoke();
        }
        if mode == "rule changed" {
            apply(
                &mut w,
                WorldCmd::SetRules {
                    area: 2,
                    rules: rules(Some(rule(Some(42), &[], &[])), None),
                },
            );
            assert!(!review.valid());
        }
        let release = WorldCmd::Release {
            row: 10,
            vel: Some([0.; 3]),
            cancel: mode == "cancelled",
        };
        let out = apply(&mut w, release.clone());
        assert!(writes(&out).is_empty());
        if mode == "accepted" {
            assert!(matches!(&out.content[..], [
                DynContentEvent::ReviewedWrite { change, review: r, .. },
                DynContentEvent::ReviewedRelease { emitted: true, .. }
            ] if change == &expected && r == &review));
        } else {
            assert!(matches!(
                &out.content[..],
                [DynContentEvent::ReviewedRelease { emitted: false, .. }]
            ));
        }
        assert!(apply(&mut w, release).content.is_empty());
    }
}

#[test]
fn held_review_detects_conflicting_rules_before_any_record_or_membership_change() {
    use lince_wire::dynamics::CrossingReview;
    let mut w = world();
    kanban(&mut w);
    area(&mut w, 3, AreaSpec::rect([800., 0.], [400., 300.]));
    apply(
        &mut w,
        WorldCmd::SetRules {
            area: 3,
            rules: rules(Some(rule(Some(42), &[], &[])), None),
        },
    );
    record_card(&mut w, 10, 0., 0., 7);
    drag(&mut w, 10, [0., 0.], [800., 0.], 40);
    let (review, answer) = CrossingReview::open("conflict".into());
    let pending = apply(
        &mut w,
        WorldCmd::Review {
            row: 10,
            record: 7,
            review,
        },
    );
    assert!(answer.try_recv().unwrap().is_err());
    assert!(pending.content.is_empty());
    assert_eq!(w.record_inside(7), vec![1]);
    let out = apply(
        &mut w,
        WorldCmd::Release {
            row: 10,
            vel: None,
            cancel: true,
        },
    );
    assert!(writes(&out).is_empty());
    assert_eq!(w.record_inside(7), vec![1]);
}

#[test]
fn superseding_or_removing_a_review_releases_the_original_marker_once() {
    use lince_wire::dynamics::{BodyChange, CrossingReview};

    for mode in ["supersede", "remove", "reassign", "detach"] {
        let mut w = world();
        kanban(&mut w);
        record_card(&mut w, 10, 0., 0., 7);
        drag(&mut w, 10, [0., 0.], [800., 0.], 40);
        let check = |w: &mut lince_dynamics::World, id: &str| {
            let (review, answer) = CrossingReview::open(id.into());
            let out = apply(
                w,
                WorldCmd::Review {
                    row: 10,
                    record: 7,
                    review: review.clone(),
                },
            );
            assert!(answer.try_recv().unwrap().unwrap().1.is_some());
            assert!(review.approve(format!("digest-{id}")));
            (review, out)
        };
        let (first, pending) = check(&mut w, "first");
        assert!(pending.content.is_empty());
        let release = WorldCmd::Release {
            row: 10,
            vel: Some([0.; 3]),
            cancel: false,
        };
        let out = match mode {
            "supersede" => {
                let (second, replaced) = check(&mut w, "second");
                let out = apply(&mut w, release.clone());
                assert!(matches!(&out.content[..], [
                    DynContentEvent::ReviewedWrite { review, .. },
                    DynContentEvent::ReviewedRelease { review: r, emitted: true, .. }
                ] if review == &second && r == &second));
                replaced
            }
            "remove" => apply(&mut w, WorldCmd::RemoveBody { row: 10 }),
            _ => {
                let changed = apply(
                    &mut w,
                    WorldCmd::SetBody {
                        row: 10,
                        change: BodyChange::Record((mode == "reassign").then_some(8)),
                    },
                );
                assert!(changed.content.is_empty());
                apply(&mut w, release.clone())
            }
        };
        assert!(!first.valid(), "{mode}");
        assert!(
            matches!(&out.content[..], [
            DynContentEvent::ReviewedRelease {
                review, row: 10, record: 7, emitted: false,
            }
        ] if review == &first),
            "{mode}: {:?}",
            out.content
        );
        assert!(apply(&mut w, release).content.is_empty());
    }
}
