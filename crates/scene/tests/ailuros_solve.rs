//! Ailuros 05 "Solve placements from these inputs" and "Show remaining freedoms and trace a
//! conflict to its mates. Derive solved poses … from this definition".
//!
//! A drive pod fixed to a base and a wheel turning on the pod, in an assembly placed at
//! (1, 2, 0) m and turned 90° about z, so every solved pose passes through a turned frame. The
//! slot poses of the pod and the wheel are authored wrong on purpose: only the ground's pose and
//! the mates decide where the others stand. Every expected value is worked by hand below.

use std::collections::BTreeMap;

use lince_scene::doc::mount::{Attachment, Frame, Limits, Mate, MateKind, Tolerance};
use lince_scene::doc::solve::{SolveError, solve};
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, Placement, Pose, Slot,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

fn metres(p: [f64; 3]) -> [Coordinate; 3] {
    p.map(Coordinate::binary)
}

/// A turn of `degrees` about `axis` (0 = x, 2 = z), as a unit quaternion `[x, y, z, w]`.
fn turn(axis: usize, degrees: f64) -> [f64; 4] {
    let half = degrees.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, half.cos()];
    q[axis] = half.sin();
    q
}

fn side(path: Vec<SlotId>, name: &str, at: [f64; 3], rotation: [f64; 4]) -> Attachment {
    Attachment {
        path,
        frame: Frame {
            name: Text::from(name),
            pose: Pose::at(metres(at)).turned_to(rotation),
        },
        envelope: None,
    }
}

fn mate(kind: MateKind, a: Attachment, b: Attachment, linear_mm: i128) -> Mate {
    Mate {
        a,
        b,
        kind,
        tolerance: Tolerance {
            linear: Decimal {
                mantissa: linear_mm,
                scale: 3,
            },
            angular: Decimal {
                mantissa: 0,
                scale: 0,
            },
        },
        limits: if kind == MateKind::Revolute {
            Limits {
                lower: Decimal {
                    mantissa: -90,
                    scale: 0,
                },
                upper: Decimal {
                    mantissa: 90,
                    scale: 0,
                },
            }
        } else {
            Limits::NONE
        },
        ratings: Vec::new(),
    }
}

struct Base {
    doc: Document,
    placement: SlotId,
    base: SlotId,
    pod: SlotId,
    wheel: SlotId,
}

fn base() -> Base {
    let mut doc = Document::new();
    let part = |slots: BTreeMap<SlotId, Slot>| Definition {
        part: ObjectId::generate(),
        name: Text::from("part"),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    };
    let (base, pod, wheel) = (SlotId::generate(), SlotId::generate(), SlotId::generate());
    let mut slots = BTreeMap::new();
    for (slot, authored) in [
        (base, Pose::IDENTITY),
        (pod, Pose::at(metres([5.0, 5.0, 5.0]))),
        (
            wheel,
            Pose::at(metres([-3.0, 0.0, 9.0])).turned_to(turn(0, 33.0)),
        ),
    ] {
        let key = RevisionId::generate();
        DocOp::Define {
            key,
            definition: part(BTreeMap::new()),
        }
        .apply(&mut doc)
        .expect("a part");
        slots.insert(
            slot,
            Slot {
                definition: key,
                pose: authored,
                parent: None,
            },
        );
    }
    let key = RevisionId::generate();
    DocOp::Define {
        key,
        definition: part(slots),
    }
    .apply(&mut doc)
    .expect("the assembly");
    let placement = SlotId::generate();
    DocOp::Place {
        slot: placement,
        placement: Placement::new(
            key,
            Pose::at(metres([1.0, 2.0, 0.0])).turned_to(turn(2, 90.0)),
        ),
    }
    .apply(&mut doc)
    .expect("placed");
    let mut b = Base {
        doc,
        placement,
        base,
        pod,
        wheel,
    };
    b.add(mate(
        MateKind::Fixed,
        side(
            vec![base],
            "pod seat",
            [0.0, 0.1, 0.05],
            [0.0, 0.0, 0.0, 1.0],
        ),
        side(vec![pod], "seat", [0.0, 0.0, 0.05], [0.0, 0.0, 0.0, 1.0]),
        0,
    ));
    b.add(mate(
        MateKind::Revolute,
        side(vec![pod], "axle", [0.0, 0.02, 0.035], turn(0, -90.0)),
        side(vec![wheel], "hub", [0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        0,
    ));
    b
}

impl Base {
    fn add(&mut self, m: Mate) {
        DocOp::Mate {
            slot: self.placement,
            from: None,
            to: Some(m),
        }
        .apply(&mut self.doc)
        .expect("mated");
    }

    fn key(&self, a: SlotId, b: SlotId) -> (Vec<SlotId>, Vec<SlotId>) {
        (vec![a], vec![b])
    }
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
}

#[test]
fn placements_are_solved_from_the_mates_and_a_loop_that_does_not_close_names_its_mates() {
    let b = base();
    let ground = vec![b.base];
    let axle = b.key(b.pod, b.wheel);
    let solved = solve(
        &b.doc,
        b.placement,
        &ground,
        &BTreeMap::from([(axle.clone(), 90.0)]),
    )
    .expect("the base solves");

    let pod = &solved.poses[&vec![b.pod]];
    assert!(close(pod.metres(), [0.9, 2.0, 0.0]), "{:?}", pod.metres());
    let wheel = &solved.poses[&vec![b.wheel]];
    assert!(
        close(wheel.metres(), [0.88, 2.0, 0.035]),
        "{:?}",
        wheel.metres()
    );
    let rim = wheel.apply([0.01, 0.0, 0.0]);
    assert!(close(rim, [0.88, 2.0, 0.025]), "{rim:?}");
    let rest = solve(&b.doc, b.placement, &ground, &BTreeMap::new()).expect("at rest");
    let rim = rest.poses[&vec![b.wheel]].apply([0.01, 0.0, 0.0]);
    assert!(close(rim, [0.88, 2.01, 0.035]), "{rim:?}");

    assert_eq!(solved.chain_freedoms[&vec![b.pod]], 0);
    assert_eq!(solved.chain_freedoms[&vec![b.wheel]], 1);
    assert_eq!(solved.mobility, 1);
    assert!(solved.unreached.is_empty());

    assert_eq!(
        solve(
            &b.doc,
            b.placement,
            &ground,
            &BTreeMap::from([(axle.clone(), 120.0)])
        ),
        Err(SolveError::Travel {
            mate: axle.clone(),
            value: 120.0
        })
    );
    let seat = b.key(b.base, b.pod);
    assert!(matches!(
        solve(
            &b.doc,
            b.placement,
            &ground,
            &BTreeMap::from([(seat.clone(), 1.0)])
        ),
        Err(SolveError::Travel { .. })
    ));

    let mut off = base();
    let blocked = mate(
        MateKind::Fixed,
        side(
            vec![off.base],
            "wheel stop",
            [0.0, 0.121, 0.035],
            turn(0, -90.0),
        ),
        side(
            vec![off.wheel],
            "hub",
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ),
        0,
    );
    off.add(blocked);
    let Err(SolveError::Conflict(conflict)) =
        solve(&off.doc, off.placement, &vec![off.base], &BTreeMap::new())
    else {
        panic!("a loop 1 mm open must not solve");
    };
    assert_eq!(conflict.occurrence, vec![off.wheel]);
    assert_eq!(
        conflict.mates,
        vec![
            off.key(off.base, off.pod),
            off.key(off.base, off.wheel),
            off.key(off.pod, off.wheel),
        ]
    );
    assert!(
        (conflict.distance_m - 0.001).abs() < 1e-9,
        "{}",
        conflict.distance_m
    );
    assert!(conflict.angle_deg < 1e-6);

    let mut loose = base();
    let relaxed = mate(
        MateKind::Fixed,
        side(
            vec![loose.base],
            "wheel stop",
            [0.0, 0.121, 0.035],
            turn(0, -90.0),
        ),
        side(
            vec![loose.wheel],
            "hub",
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ),
        2,
    );
    loose.add(relaxed);
    let closed = solve(
        &loose.doc,
        loose.placement,
        &vec![loose.base],
        &BTreeMap::new(),
    )
    .expect("within the play");
    assert_eq!(closed.mobility, 6 * 2 - (6 + 5 + 6));
    let held = &loose.doc.placements[&loose.placement];
    assert_eq!(held.mates.len(), 3);
}
