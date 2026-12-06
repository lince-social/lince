//! Stage 041's completion check and the 07.P03 / 07.T08 cases a unit test can make, with a
//! scripted Actor: no test contacts a model provider.

use lince_scene::doc::{Coordinate, Occurrence};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;

use super::super::{
    Actor, Ask, Available, Desk, MAX_WAITING, Operation, Reading, Refused, Scripted,
};
use super::{ROOM_MAX, RoomFixture, furnished_room, grant, tenths};
use crate::model::ModelStore;
use crate::model::context::{CAP, Served, Session};
use crate::model::query::{Fields, Grant, Server, Source};
use crate::model::store::Receipt;

const OPERATOR: &str = "Local operator";
const FIOTE: &str = "Fiote";

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    store: ModelStore,
    desk: Desk,
    ids: RoomFixture,
    delegation: Text,
    server: Server,
    session: Session,
}

/// The furnished room on a new store, furnished by Fiote for the local operator, with the
/// operator's grant over the room and its catalogue for Fiote's context.
fn fixture(budget: u32) -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("store");
    let (doc, ids) = furnished_room();
    let store = ModelStore::create_dir(&path, doc).expect("store");
    let mut desk = Desk::default();
    let d = desk
        .furnish(&store, OPERATOR, FIOTE, grant(&ids), budget)
        .expect("furnishing delegated");
    let mut server = Server::new(1.0);
    server.grant(
        store.document(),
        OPERATOR,
        Grant::new(
            [Source::Local, Source::Published(ids.catalogue)],
            Fields::ALL,
        ),
    );
    Fixture {
        _dir: dir,
        path,
        store,
        desk,
        ids,
        delegation: d.id,
        server,
        session: Session::new(OPERATOR),
    }
}

/// The room, the rug in it and the hall beside it: what the operator selected.
fn selection(ids: &RoomFixture) -> Vec<Occurrence> {
    vec![
        Occurrence::top(ids.room),
        Occurrence::top(ids.rug),
        Occurrence::top(ids.hall),
    ]
}

fn at(x: i128, z: i128) -> [Coordinate; 3] {
    [tenths(x), tenths(0), tenths(z)]
}

/// Fiote's scripted answer: the permitted asset its brief names, from the offer alone, placed in
/// the frame the offer lets it place in, at `at`.
fn furnisher(at: [Coordinate; 3]) -> impl FnMut(&Ask) -> Result<Operation, Text> {
    move |ask: &Ask| -> Result<Operation, Text> {
        let brief = ask.brief.as_deref().ok_or("no brief")?.to_lowercase();
        let asset = ask
            .offer
            .assets
            .iter()
            .find(|a| brief.contains(&a.name.to_lowercase()))
            .ok_or("no permitted asset matches the brief")?;
        let parent = ask
            .offer
            .available
            .iter()
            .find_map(|a| match a {
                Available::Place { asset: key, parent } if *key == asset.key => Some(*parent),
                _ => None,
            })
            .ok_or("the asset cannot be placed")?;
        Ok(Operation::Place {
            asset: asset.key,
            parent,
            at,
        })
    }
}

fn answer(f: &mut Fixture, ask: &Ask, at: [Coordinate; 3]) -> Result<super::super::Done, Refused> {
    let operation = Scripted(furnisher(at)).answer(ask).expect("Fiote answers");
    f.desk.answer(&mut f.store, &ask.request, &operation)
}

fn queue(f: &mut Fixture, brief: &str) -> Ask {
    let selection = selection(&f.ids);
    let reading = Reading {
        server: &f.server,
        session: &mut f.session,
        selection: &selection,
        cap: CAP,
    };
    f.desk
        .queue(&f.store, &f.delegation, brief, Some(reading))
        .expect("queued")
}

fn x(store: &ModelStore, slot: SlotId) -> f64 {
    store.document().placements[&slot].pose.metres()[0]
}

/// The card's check: Fiote places furniture from the room's permitted assets, a request still
/// outstanding is cancelled, the operator moves one piece Fiote created by hand, and the result
/// reopens with its receipts, identities and room.
#[test]
fn fiote_furnishes_the_room_a_request_is_cancelled_and_the_operator_continues_by_hand() {
    let mut f = fixture(8);
    let d = f
        .desk
        .delegation(&f.delegation)
        .expect("delegation")
        .clone();
    assert_eq!(d.scope, vec![f.ids.room]);

    // What Fiote sees: the room and the rug, the permitted assets, and no edit of the room.
    let offer = f
        .desk
        .inspect(&f.store, Some(&f.delegation))
        .expect("inspect");
    let names: Vec<&str> = offer.assets.iter().map(|a| &*a.name).collect();
    assert_eq!(names, ["Sofa", "Table", "Lamp"], "the permitted assets");
    assert!(
        offer
            .assets
            .iter()
            .all(|a| a.source == Some(f.ids.catalogue)),
        "supplied by the catalogue"
    );
    let targets: Vec<SlotId> = offer.targets.iter().map(|t| t.slot).collect();
    assert!(targets.contains(&f.ids.room) && targets.contains(&f.ids.rug));
    assert!(
        !targets.contains(&f.ids.hall),
        "the hall is not in the room"
    );
    assert!(
        !offer
            .available
            .contains(&Available::Move { target: f.ids.room })
    );
    assert!(
        offer
            .available
            .contains(&Available::Move { target: f.ids.rug })
    );
    assert!(!offer.available.contains(&Available::Place {
        asset: f.ids.piano,
        parent: Some(f.ids.room),
    }));
    let native = f.desk.inspect(&f.store, None).expect("inspect");
    for a in &offer.available {
        assert!(
            native.available.contains(a),
            "the Actor sees the native operations, limited to its room"
        );
    }

    // Three requests wait side by side, each with its own context of the selection.
    let sofa = queue(&mut f, "a sofa against the back wall");
    let table = queue(&mut f, "a table on the rug");
    let lamp = queue(&mut f, "a lamp in the corner");
    assert_eq!(f.desk.pending().len(), 3, "none superseded another");
    match sofa.context.as_ref().expect("a context") {
        Served::Whole(c) => {
            assert_eq!(c.total, 2, "the room and the rug");
            assert_eq!(c.omitted.unavailable, 1, "the hall, outside the room");
            assert!(
                sofa.context
                    .as_ref()
                    .is_some_and(|s| s.encode().len() <= CAP)
            );
        }
        Served::Delta(_) => panic!("the first context is whole"),
    }
    assert!(matches!(table.context, Some(Served::Delta(_))));

    // Fiote places the sofa and the table; the native controls are not held meanwhile.
    let placed_sofa = answer(&mut f, &sofa, at(10, 42)).expect("the sofa is accepted");
    let placed_table = answer(&mut f, &table, at(20, 15)).expect("the table is accepted");
    let sofa_slot = placed_sofa.created[0];
    let table_slot = placed_table.created[0];
    assert_eq!(placed_sofa.receipt.actor, Some(d.actor));
    assert_eq!(placed_sofa.delegation.as_ref(), Some(&f.delegation));
    let doc = f.store.document();
    assert_eq!(doc.placements[&sofa_slot].definition, f.ids.sofa);
    assert_eq!(doc.placements[&sofa_slot].parent, Some(f.ids.room));
    assert_eq!(doc.placements[&table_slot].definition, f.ids.table);
    assert_eq!(
        doc.placements[&table_slot].pose.coordinates()[2].typed,
        tenths(15).typed,
        "the typed decimal is kept"
    );
    let scope = &f.desk.delegation(&f.delegation).expect("delegation").scope;
    assert!(scope.contains(&sofa_slot) && scope.contains(&table_slot));

    // The lamp's request is cancelled: its late answer changes nothing.
    f.desk.cancel(&lamp.request).expect("cancelled");
    assert!(f.desk.pending().is_empty());
    let before = f.store.revision();
    assert!(matches!(
        answer(&mut f, &lamp, at(35, 5)),
        Err(Refused::Cancelled)
    ));
    assert_eq!(f.store.revision(), before);

    // The operator moves the table Fiote created, by hand.
    let moved = f
        .desk
        .native(
            &mut f.store,
            &Operation::Move {
                target: table_slot,
                to: at(24, 15),
            },
        )
        .expect("moved by hand");
    assert_eq!(moved.receipt.actor, None, "the local operator");
    assert!((x(&f.store, table_slot) - 2.4).abs() < 1e-12);

    // Saved and reopened.
    let desk_file = f.path.join("delegations");
    f.desk.save(&desk_file).expect("saved");
    f.store.snapshot().expect("snapshot");
    let revision = f.store.revision();
    let receipts: Vec<Receipt> = f.desk.history().iter().map(|d| d.receipt.clone()).collect();
    assert_eq!(receipts.len(), 3);
    drop(f.store);
    let (mut store, _) = ModelStore::open_dir(&f.path).expect("reopened");
    let mut desk = Desk::open(&desk_file).expect("desk read back");
    assert_eq!(store.revision(), revision);
    for r in &receipts {
        assert_eq!(store.receipt(&r.request), Some(r), "receipts are stable");
    }
    assert_eq!(desk.room_of(&f.delegation), Some(&grant(&f.ids)));
    let doc = store.document();
    assert_eq!(doc.placements[&sofa_slot].parent, Some(f.ids.room));
    assert!((x(&store, table_slot) - 2.4).abs() < 1e-12);
    assert!(desk.pending().is_empty(), "waiting requests are not kept");

    // Fiote continues in the reopened room, and so does the operator.
    let ask = desk
        .queue(&store, &f.delegation, "a lamp in the corner", None)
        .expect("queued after the reopen");
    let operation = Scripted(furnisher(at(35, 5)))
        .answer(&ask)
        .expect("Fiote answers");
    let lamp = desk
        .answer(&mut store, &ask.request, &operation)
        .expect("the lamp is accepted");
    assert_eq!(
        store.document().placements[&lamp.created[0]].definition,
        f.ids.lamp
    );
    desk.native(
        &mut store,
        &Operation::Undo {
            request: moved.receipt.request.clone(),
        },
    )
    .expect("native undo of the hand move after the reopen");
    assert!((x(&store, table_slot) - 2.0).abs() < 1e-12);
}

/// 07.P03: an answer outside the room, an asset not permitted, an edit of the room itself and a
/// frame outside the room are refused and change nothing; the provider absent, the native
/// controls place and move in the room.
#[test]
fn answers_outside_the_room_or_its_assets_change_nothing_and_native_use_goes_on() {
    let mut f = fixture(8);
    let before = f.store.revision();

    let ask = queue(&mut f, "a lamp by the window");
    let outside = at(50, 5);
    assert!(outside[0].metres > ROOM_MAX[0]);
    assert!(matches!(
        answer(&mut f, &ask, outside),
        Err(Refused::OutsideRoom)
    ));

    let ask = queue(&mut f, "a piano");
    let piano = Operation::Place {
        asset: f.ids.piano,
        parent: Some(f.ids.room),
        at: at(10, 10),
    };
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &piano),
        Err(Refused::Unavailable)
    ));

    let ask = queue(&mut f, "move the room");
    let room = Operation::Move {
        target: f.ids.room,
        to: at(5, 5),
    };
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &room),
        Err(Refused::Unavailable)
    ));

    let ask = queue(&mut f, "a sofa in the hall");
    let hall = Operation::Place {
        asset: f.ids.sofa,
        parent: Some(f.ids.hall),
        at: at(10, 10),
    };
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &hall),
        Err(Refused::OutOfScope(s)) if s == f.ids.hall
    ));

    // A piece Fiote places is moved out of the room by Fiote: refused.
    let ask = queue(&mut f, "a sofa");
    let sofa = answer(&mut f, &ask, at(10, 42)).expect("the sofa is accepted");
    let after_sofa = f.store.revision();
    assert_ne!(after_sofa, before);
    let ask = queue(&mut f, "move the sofa");
    let out = Operation::Move {
        target: sofa.created[0],
        to: at(10, 60),
    };
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &out),
        Err(Refused::OutsideRoom)
    ));
    assert_eq!(f.store.revision(), after_sofa);
    assert_eq!(
        f.desk.delegation(&f.delegation).map(|d| d.used),
        Some(1),
        "refused answers use no edit"
    );

    // No provider: nothing is asked, and the native controls place and move in the room.
    assert!(matches!(
        f.desk.delegate_with(&mut f.store, &f.delegation, None),
        Err(Refused::NoProvider)
    ));
    let placed = f
        .desk
        .native(
            &mut f.store,
            &Operation::Place {
                asset: f.ids.piano,
                parent: Some(f.ids.room),
                at: at(30, 40),
            },
        )
        .expect("the operator places a piano");
    f.desk
        .native(
            &mut f.store,
            &Operation::Move {
                target: placed.created[0],
                to: at(32, 40),
            },
        )
        .expect("and moves it");
    f.desk
        .native(
            &mut f.store,
            &Operation::Move {
                target: f.ids.room,
                to: at(1, 0),
            },
        )
        .expect("the operator may move the room itself");
}

/// 07.T08: requests wait side by side up to the bound; two rooms furnished at once keep their
/// targets and results apart; a request asked the 012 way still supersedes.
#[test]
fn concurrent_requests_keep_their_rooms_and_results_apart() {
    let mut f = fixture(16);
    let mut hall = grant(&f.ids);
    hall.frame = f.ids.hall;
    let other = f
        .desk
        .furnish(&f.store, OPERATOR, FIOTE, hall, 4)
        .expect("the hall furnished too")
        .id;

    let mut living = Vec::new();
    for i in 0..MAX_WAITING {
        living.push(
            f.desk
                .queue(&f.store, &f.delegation, &format!("a table {i}"), None)
                .expect("queued"),
        );
    }
    assert!(matches!(
        f.desk.queue(&f.store, &f.delegation, "one more", None),
        Err(Refused::Busy)
    ));
    let in_hall = f
        .desk
        .queue(&f.store, &other, "a sofa for the hall", None)
        .expect("the hall's queue is its own");
    assert!(
        in_hall.offer.available.contains(&Available::Place {
            asset: f.ids.sofa,
            parent: Some(f.ids.hall),
        }) && !in_hall.offer.available.contains(&Available::Place {
            asset: f.ids.sofa,
            parent: Some(f.ids.room),
        }),
        "each request offers its own room"
    );

    // Answered out of order, each lands in its own room.
    let hall_sofa = answer(&mut f, &in_hall, at(10, 10)).expect("the hall's sofa");
    let living_table = answer(&mut f, &living[3], at(20, 20)).expect("a living room table");
    let doc = f.store.document();
    assert_eq!(
        doc.placements[&hall_sofa.created[0]].parent,
        Some(f.ids.hall)
    );
    assert_eq!(
        doc.placements[&living_table.created[0]].parent,
        Some(f.ids.room)
    );
    assert_eq!(hall_sofa.delegation.as_ref(), Some(&other));
    assert_eq!(f.desk.pending().len(), MAX_WAITING - 1);

    // A living room request may not place in the hall.
    let wrong = Operation::Place {
        asset: f.ids.table,
        parent: Some(f.ids.hall),
        at: at(10, 10),
    };
    assert!(
        f.desk
            .answer(&mut f.store, &living[0].request, &wrong)
            .is_err()
    );

    // Asked the stage 012 way, a request supersedes every waiting one of its delegation.
    f.desk.ask(&f.store, &f.delegation).expect("asked");
    assert_eq!(
        f.desk
            .pending()
            .iter()
            .filter(|a| a.delegation == f.delegation)
            .count(),
        1
    );
    assert!(matches!(
        answer(&mut f, &living[1], at(20, 30)),
        Err(Refused::Superseded)
    ));
}

/// A delegation file of format 1 (stage 012) still opens, with no rooms.
#[test]
fn a_format_one_desk_opens_without_rooms() {
    let f = fixture(2);
    let bytes = f.desk.encode();
    let fresh = Desk::decode(&bytes).expect("format 2 reads back");
    assert_eq!(fresh.rooms(), f.desk.rooms());

    let mut old = super::super::MAGIC.to_vec();
    old.push(super::super::FORMAT_1);
    let mut w = crate::codec::Writer { buf: &mut old };
    w.put(&f.desk.delegations().to_vec());
    w.put(&f.desk.history().to_vec());
    let crc = crate::frame::crc32c(&[&old]);
    old.extend_from_slice(&crc.to_le_bytes());
    let read = Desk::decode(&old).expect("format 1 reads back");
    assert_eq!(read.delegations(), f.desk.delegations());
    assert!(read.rooms().is_empty());
}
