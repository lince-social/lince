//! The Kanban with the real Dynamics thread (and the Stage's part played by the test): a card
//! moved across two columns is decided by the columns' rules on the physics thread, written by
//! Content as one ordinary edit, and its receipt goes back (`05z` §6, D-20). A refused write
//! suspends the column, which says so and can be resumed.

use lince_components::kanban::KanbanDef;
use lince_components::{Components, Kind};
use lince_content::bus::{
    Body, Envelope, FieldCatalogue, MutationOk, Receipt, Request, Row, Snapshot, Value,
};
use lince_content::harness::{StageDouble, Wait, headless_content};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use lince_dynamics::{AreaSpec, BodySpec, DynCmd, DynContentEvent, Pose, WorldSettings};
use smallvec::smallvec;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// The board's Todo and Review columns, as the stage double names them (owner × 64 + key).
const TODO: u32 = 64 + 2;
const REVIEW: u32 = 64 + 5;

fn board() -> (StageDouble, Components) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", 3),
        ("kind", 4),
        ("concept", 6),
    ]);
    let components = Components::install(d.w());
    d.w().add_item(
        1,
        "Board",
        components.builder(Kind::Kanban(KanbanDef {
            sub: 4,
            query: "tasks".into(),
        })),
    );
    d.place(1, [0.0, 0.0], [1900.0, 700.0], Lod::Live);
    d.pump();
    d.attach();
    let row = |r: u64, q: i64| Row {
        key: r,
        record: r,
        rev: 1,
        values: smallvec![
            (1, Value::Text(format!("Task {r}").into())),
            (3, Value::Int(q))
        ],
    };
    let rows = vec![row(1, -1), row(2, -1), row(3, -4)];
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: 4,
            rev: 1,
            total: 3,
            keys: Arc::from(vec![1u64, 2, 3]),
            window: 0..3,
            rows: Arc::from(rows),
        })),
    });
    d.pump();
    (d, components)
}

/// The next event Dynamics sends Content, within five seconds.
fn next_event(rx: &mut lince_wire::Receiver<DynContentEvent>) -> Option<DynContentEvent> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if let Some(ev) = rx.recv() {
            return Some(ev);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

#[test]
fn a_move_across_two_columns_is_decided_by_dynamics_and_written_once() {
    let (mut d, _components) = board();
    let (links, mut ends) = lince_dynamics::local_links();
    let dynamics = lince_dynamics::spawn(Default::default(), links);
    ends.cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings {
            physics: false,
            ..Default::default()
        },
    });
    ends.cmd.send(DynCmd::SetArea {
        world: 1,
        area: TODO,
        spec: Box::new(AreaSpec::rect([0.0, 0.0], [100.0, 100.0])),
    });
    ends.cmd.send(DynCmd::SetArea {
        world: 1,
        area: REVIEW,
        spec: Box::new(AreaSpec::rect([500.0, 0.0], [100.0, 100.0])),
    });
    ends.cmd.send(DynCmd::AddBody {
        world: 1,
        row: 7,
        body: BodySpec {
            record: Some(1),
            ..BodySpec::card(0.0, 0.0, 60.0, 40.0)
        },
    });
    let rules: Vec<DynCmd> = std::mem::take(&mut d.c.w.dyn_out);
    assert_eq!(
        rules
            .iter()
            .filter(|c| matches!(c, DynCmd::SetRules { .. }))
            .count(),
        7
    );
    for c in rules {
        ends.cmd.send(c);
    }
    ends.cmd.send(DynCmd::Move {
        row: 7,
        pose: Pose::flat(500.0, 0.0),
    });
    let ev = next_event(&mut ends.content).expect("Dynamics decided");
    let DynContentEvent::Write { change, .. } = &ev else {
        panic!("a write: {ev:?}")
    };
    assert_eq!(change.record, 1);
    d.c.dynamics(ev);
    d.pump();
    d.wait(Wait::Value(Role::Label, "Todo count".into(), "1".into()), 3)
        .unwrap();
    d.wait(
        Wait::Value(Role::Label, "Review count".into(), "2".into()),
        3,
    )
    .unwrap();
    let id = match d
        .c
        .w
        .store
        .out
        .iter()
        .rev()
        .find(|r| matches!(r, Request::Change { .. }))
    {
        Some(Request::Change {
            id,
            record: 1,
            quantity: Some((3, Value::Int(-4))),
            assert,
            retract,
            ..
        }) => {
            assert!(
                assert.iter().any(|c| c == "review") && retract.iter().any(|c| c == "todo"),
                "{assert:?} {retract:?}"
            );
            *id
        }
        other => panic!("one edit with the quantity and the concepts: {other:?}"),
    };
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Receipt(Receipt::Mutation {
            id,
            result: Ok(MutationOk {
                record_rev: 2,
                warnings: Vec::new(),
                created: None,
            }),
        }),
    });
    d.pump();
    let back: Vec<DynCmd> = std::mem::take(&mut d.c.w.dyn_out);
    assert!(
        back.iter().any(|c| matches!(
            c,
            DynCmd::Receipt {
                world: 1,
                record: 1,
                accepted: true
            }
        )),
        "{back:?}"
    );
    for c in back {
        ends.cmd.send(c);
    }
    ends.cmd.send(DynCmd::AddBody {
        world: 1,
        row: 8,
        body: BodySpec {
            record: Some(2),
            ..BodySpec::card(0.0, 0.0, 60.0, 40.0)
        },
    });
    ends.cmd.send(DynCmd::Move {
        row: 8,
        pose: Pose::flat(500.0, 0.0),
    });
    let ev = next_event(&mut ends.content).expect("Dynamics decided again");
    d.c.dynamics(ev);
    d.pump();
    let id = match d
        .c
        .w
        .store
        .out
        .iter()
        .rev()
        .find(|r| matches!(r, Request::Change { record: 2, .. }))
    {
        Some(Request::Change { id, .. }) => *id,
        other => panic!("{other:?}"),
    };
    d.c.bus.push_back(Envelope {
        stamp: 3,
        body: Body::Receipt(Receipt::Mutation {
            id,
            result: Err("Refused by a rule".into()),
        }),
    });
    d.pump();
    d.wait(Wait::Value(Role::Label, "Todo count".into(), "1".into()), 3)
        .unwrap();
    for c in std::mem::take(&mut d.c.w.dyn_out) {
        ends.cmd.send(c);
    }
    let ev =
        next_event(&mut ends.content).expect("the refusal suspends the Areas that made the write");
    assert!(matches!(ev, DynContentEvent::Suspended { .. }), "{ev:?}");
    d.c.dynamics(ev);
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Button, "Resume Review".into()), 3)
        .unwrap();
    d.click(Role::Button, "Resume Review").unwrap();
    assert!(
        d.c.w
            .dyn_out
            .iter()
            .any(|c| matches!(c, DynCmd::Resume { area: REVIEW }))
    );
    d.wait(Wait::Absent(Role::Button, "Resume Review".into()), 3)
        .unwrap();
    ends.cmd.send(DynCmd::Stop);
    dynamics.join().unwrap();
}
