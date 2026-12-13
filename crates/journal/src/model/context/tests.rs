//! Stage 017's completion checks that a unit test can make: the same selection asked under two
//! grants of fixture B34/B36, each context stating what it omits, and an expired continuation
//! refused after the target changes; a selection of 10,000 items kept under the byte cap, and a
//! delta after one edit. Also the hand-over to a delegated Actor (stage 012).

use lince_scene::doc::{Coordinate, DocOp, Document, Occurrence, grid};

use super::*;
use crate::model::Desk;
use crate::model::ModelStore;
use crate::model::query::fixture::{self, HOST, VISITOR};
use crate::model::query::{Grant, Server, Source};

/// The cap the B34/B36 checks ask under: the host's 16 members do not fit it, the visitor's 8 do.
const SMALL: usize = 2_048;

fn whole(served: Served) -> Context {
    match served {
        Served::Whole(c) => c,
        Served::Delta(_) => panic!("a whole context was expected"),
    }
}

fn ask(selection: &[Occurrence], cap: usize, since: Option<Hash>) -> Request<'_> {
    Request {
        selection,
        outside: 0,
        cap,
        since,
    }
}

/// Moves placement `slot` of `doc` `dx` metres along X and tells the server.
fn shift(server: &mut Server, doc: &mut Document, slot: SlotId, dx: f64) {
    let from = doc.placements[&slot].pose;
    let mut at = from.coordinates();
    at[0] = Coordinate::binary(at[0].metres + dx);
    let op = DocOp::Move {
        slot,
        from,
        to: from.moved_to(at),
    };
    op.apply(doc).expect("the move applies");
    server.note(doc, std::slice::from_ref(&op));
}

/// The completion check's first box: the same selection from two permissions gives two
/// contexts, each stating its omitted coverage; a continuation expires when the target changes.
#[test]
fn two_permissions_give_two_contexts_and_a_changed_target_expires_the_continuation() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    let selection = display_corner(&f);
    assert_eq!(
        selection.len(),
        16,
        "4 cases, 4 modules, 4 annotations, 4 shelves"
    );

    let mut host = Session::new(HOST);
    let mut visitor = Session::new(VISITOR);
    let h = whole(
        host.serve(&server, &doc, &ask(&selection, SMALL, None))
            .expect("host"),
    );
    let v = whole(
        visitor
            .serve(&server, &doc, &ask(&selection, SMALL, None))
            .expect("visitor"),
    );

    // The host is delivered all 16 and withholds nothing; its members do not fit one page.
    assert_eq!(h.total, 16);
    assert_eq!(h.omitted.fields, Fields::NONE);
    assert_eq!(h.omitted.unavailable, 0);
    assert!(h.members.len() < 16 && !h.members.is_empty());
    assert_eq!(h.omitted.members, 16 - h.members.len() as u64);
    assert!(h.next.is_some(), "the rest waits behind a continuation");
    assert!(h.nearby.is_empty() && h.omitted.nearby > 0);
    assert!(h.encode().len() <= SMALL);

    // The visitor: the cases and the shelves, poses and names only; the modules and the host's
    // annotations are unavailable, not told apart.
    assert_eq!(v.total, 8);
    assert_eq!(
        v.omitted.fields,
        Fields::ALL.without(Fields::POSE).without(Fields::NAME)
    );
    assert_eq!(v.omitted.unavailable, 8);
    assert_eq!(v.members.len(), 8);
    assert_eq!(v.omitted.members, 0);
    assert!(v.next.is_none());
    assert!(v.encode().len() <= SMALL);
    assert_ne!(h.revision, v.revision);
    assert_ne!(h.encode(), v.encode());

    // Units, the local frame (the root: no member has a frame parent) and the bounds.
    for c in [&h, &v] {
        assert_eq!(c.units, "m");
        let frame = c.frame.expect("poses are granted");
        assert_eq!(frame.anchor, None);
        assert_eq!(frame.origin, [0.0; 3]);
        let b = c.bounds.expect("bounds");
        assert!(b.valid());
        for m in &c.members {
            assert!(b.contains(m.placed.expect("a pose").at));
        }
    }

    // Everything the visitor is given is something it may see, named once by alias.
    let told: Vec<Alias> = v.identities.iter().map(|(a, _)| *a).collect();
    for m in v.members.iter().chain(&v.nearby) {
        assert!(
            told.contains(&m.alias),
            "every alias is told on its first page"
        );
        let key = visitor
            .occurrence(m.alias)
            .expect("an alias names an occurrence");
        assert!(
            server.item(VISITOR, key).expect("granted").is_some(),
            "a member or nearby item is one the visitor may see"
        );
        assert!(m.definition.is_none() && m.record.is_none() && m.source.is_none());
        assert!(m.name.is_some());
    }
    assert!(!v.nearby.is_empty(), "the visitor's nearby shelves");
    // Its frame is the root, so its bounds are those of the members' points: the nearby items
    // are looked for within NEAR of them, and the ones not given are counted.
    let around = v.bounds.expect("bounds");
    let region = Bounds {
        min: around.min.map(|m| m - NEAR),
        max: around.max.map(|m| m + NEAR),
    };
    let skip = selection.iter().cloned().collect();
    let (_, all) = server
        .near(VISITOR, &region, &around, &skip, 0)
        .expect("near");
    assert_eq!(v.omitted.nearby, all - v.nearby.len() as u64);

    // The host's next page continues, naming no identity twice; nearby items come once every
    // member is given.
    let first = h.next.clone().expect("a continuation");
    let second = host.resume(&server, &doc, &first).expect("page 2");
    assert_eq!(second.first, h.members.len() as u64);
    assert!(second.encode().len() <= SMALL);
    for (alias, _) in &second.identities {
        assert!(h.identities.iter().all(|(a, _)| a != alias));
    }

    // A selected shelf moves: the continuation captured the target before, so it expired.
    let shelf = selection.last().expect("a shelf").placement;
    shift(&mut server, &mut doc, shelf, 0.25);
    assert_eq!(host.resume(&server, &doc, &first), Err(Refused::Expired));
    if let Some(later) = &second.next {
        assert_eq!(host.resume(&server, &doc, later), Err(Refused::Expired));
    }
    let again = whole(
        host.serve(&server, &doc, &ask(&selection, SMALL, None))
            .expect("again"),
    );
    assert_ne!(again.revision, h.revision);
    let moved = whole(
        visitor
            .serve(&server, &doc, &ask(&selection, SMALL, None))
            .expect("visitor again"),
    );
    assert_ne!(moved.revision, v.revision, "the visitor sees the shelf too");
}

/// The completion check's second box: 10,000 selected items stay under the cap, page after
/// page; after one edit a second request is answered with a delta, not the whole context.
#[test]
fn ten_thousand_items_stay_under_the_cap_and_one_edit_gives_a_delta() {
    let mut doc = grid(10_000, 4);
    let mut server = Server::new(1.0);
    server.grant(&doc, "fiote", Grant::new([Source::Local], Fields::ALL));
    let selection: Vec<Occurrence> = doc.placements.keys().map(|s| Occurrence::top(*s)).collect();
    let mut s = Session::new("fiote");

    let first = s
        .serve(&server, &doc, &ask(&selection, CAP, None))
        .expect("first");
    let bytes = first.encode().len();
    assert!(bytes <= CAP, "{bytes} bytes under a cap of {CAP}");
    let page = whole(first.clone());
    assert_eq!(page.total, 10_000);
    assert!(!page.members.is_empty() && page.members.len() < 10_000);
    assert_eq!(page.omitted.members, 10_000 - page.members.len() as u64);
    assert_eq!(page.omitted.unavailable, 0);
    assert_eq!(page.nearby.len(), 0, "every neighbour is selected");
    let continuation = page.next.clone().expect("a continuation");
    let second = s.resume(&server, &doc, &continuation).expect("page 2");
    assert!(second.encode().len() <= CAP);
    assert_eq!(second.first, page.members.len() as u64);

    // Deterministic: a new session asked the same gives the same bytes.
    let mut other = Session::new("fiote");
    assert_eq!(
        other
            .serve(&server, &doc, &ask(&selection, CAP, None))
            .expect("again")
            .encode(),
        first.encode()
    );

    // One edit, then the same request naming the revision it was given.
    let slot = selection[7_777].placement;
    shift(&mut server, &mut doc, slot, 100.0);
    let delta = s
        .serve(&server, &doc, &ask(&selection, CAP, Some(first.revision())))
        .expect("delta");
    let Served::Delta(d) = &delta else {
        panic!("one edit gives a delta");
    };
    assert_eq!(d.from, first.revision());
    assert_ne!(d.revision, first.revision());
    assert_eq!(d.changed.len(), 1);
    assert!(d.removed.is_empty());
    assert_eq!(d.nearby, None);
    assert_eq!(d.total, 10_000);
    assert_eq!(
        s.occurrence(d.changed[0].alias),
        Some(&Occurrence::top(slot))
    );
    assert_eq!(
        d.identities.len(),
        1,
        "a member not paged yet is told once, by its alias after"
    );
    let delta_bytes = delta.encode().len();
    assert!(
        delta_bytes * 10 < bytes,
        "a delta of {delta_bytes} bytes against {bytes}"
    );
    assert_eq!(
        s.resume(&server, &doc, &continuation),
        Err(Refused::Expired),
        "the continuation expired with the edit"
    );

    // Unchanged since: an empty delta.
    let still = s
        .serve(&server, &doc, &ask(&selection, CAP, Some(d.revision)))
        .expect("unchanged");
    let Served::Delta(e) = still else {
        panic!("an unchanged context gives an empty delta");
    };
    assert!(e.changed.is_empty() && e.removed.is_empty() && e.identities.is_empty());
    assert_eq!(e.revision, d.revision);

    // A revision the session never served gives the whole context.
    assert!(matches!(
        s.serve(&server, &doc, &ask(&selection, CAP, Some([7; 32])))
            .expect("whole"),
        Served::Whole(_)
    ));
}

#[test]
fn caps_and_grants_are_checked() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    let selection = display_corner(&f);
    let mut s = Session::new(VISITOR);
    assert_eq!(
        s.serve(&server, &f.doc, &ask(&selection, MIN_CAP - 1, None)),
        Err(Refused::Cap)
    );
    assert_eq!(
        s.serve(&server, &f.doc, &ask(&selection, CAP + 1, None)),
        Err(Refused::Cap)
    );
    let mut nobody = Session::new("nobody");
    assert_eq!(
        nobody.serve(&server, &f.doc, &ask(&selection, SMALL, None)),
        Err(Refused::Query(query::Refused::NoGrant))
    );
    let unknown = Continuation {
        handle: 99,
        revision: [0; 32],
        after: 1,
    };
    assert_eq!(s.resume(&server, &f.doc, &unknown), Err(Refused::Expired));
}

/// The delegated Actor of stage 012 is asked with the context: read under its delegator's
/// grant, members outside the delegation's scope counted as unavailable, a delta the second
/// time.
#[test]
fn a_delegated_actor_is_asked_with_the_context_of_its_selection() {
    let f = fixture::b34();
    let dir = tempfile::tempdir().expect("temp dir");
    let mut store =
        ModelStore::create_dir(&dir.path().join("store"), f.doc.clone()).expect("store");
    let mut server = fixture::server(&f, store.document());
    let selection = display_corner(&f);
    // The scope: the four display cases (and so the modules inside them), not the shelves.
    let cases: Vec<SlotId> = selection
        .iter()
        .filter(|o| {
            o.path.is_empty() && store.document().placements[&o.placement].definition == f.case
        })
        .map(|o| o.placement)
        .collect();
    assert_eq!(cases.len(), 4);
    let mut desk = Desk::default();
    let d = desk
        .delegate(&store, VISITOR, "Fiote", cases.clone(), 3)
        .expect("delegated");

    let mut wrong = Session::new(HOST);
    assert!(matches!(
        desk.ask_in_context(&store, &d.id, &server, &mut wrong, &selection, SMALL),
        Err(crate::model::delegation::Refused::Invalid(_))
    ));

    let mut session = Session::new(VISITOR);
    let ask = desk
        .ask_in_context(&store, &d.id, &server, &mut session, &selection, CAP)
        .expect("asked");
    let Some(Served::Whole(c)) = &ask.context else {
        panic!("the first ask carries the whole context");
    };
    // The visitor sees the four cases; the modules are not granted, and the annotations and
    // shelves are outside the scope: 12 unavailable, not told apart.
    assert_eq!(c.total, 4);
    assert_eq!(c.omitted.unavailable, 12);
    assert_eq!(desk.pending().len(), 1);
    assert_eq!(desk.pending()[0].context, ask.context);

    // A case moves by hand; the next ask carries a delta of that one member.
    let edit = crate::model::Edit {
        request: Text::from("request-move-case"),
        actor: None,
        ops: {
            let slot = cases[0];
            let from = store.document().placements[&slot].pose;
            let mut at = from.coordinates();
            at[2] = Coordinate::binary(at[2].metres - 0.5);
            vec![DocOp::Move {
                slot,
                from,
                to: from.moved_to(at),
            }]
        },
    };
    store.accept(&edit).expect("accepted");
    server.note(store.document(), &edit.ops);
    let again = desk
        .ask_in_context(&store, &d.id, &server, &mut session, &selection, CAP)
        .expect("asked again");
    let Some(Served::Delta(delta)) = &again.context else {
        panic!("the second ask carries a delta");
    };
    assert_eq!(delta.from, c.revision);
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        session.occurrence(delta.changed[0].alias),
        Some(&Occurrence::top(cases[0]))
    );
    assert_eq!(
        desk.pending().len(),
        1,
        "the newer ask superseded the first"
    );
}

#[test]
fn context_uses_the_projected_frame_and_never_retargets_an_alias_after_replacement() {
    let mut doc = grid(4, 1);
    let mut server = Server::new(1.);
    server.grant(&doc, "reader", Grant::new([Source::Local], Fields::POSE));
    let mut session = Session::new("reader");
    let slots: Vec<_> = doc.placements.keys().copied().collect();
    let slot = slots[0];
    let selection = [Occurrence::top(slot)];
    let mut altered = doc.clone();
    altered.placements.get_mut(&slot).unwrap().parent = Some(slots[1]);
    let first = whole(
        session
            .serve(&server, &altered, &ask(&selection, CAP, None))
            .unwrap(),
    );
    assert_eq!(first.frame.unwrap().anchor, None);
    let old = first.members[0].alias;
    assert!(session.projected_item(&server, old).unwrap().name.is_none());
    assert!(session.projected_item(&server.clone(), old).is_none());
    let was = doc.placements[&slot].clone();
    let ops = [
        DocOp::Remove {
            slot,
            was: was.clone(),
        },
        DocOp::Place {
            slot,
            placement: was,
        },
    ];
    for op in &ops {
        op.apply(&mut doc).unwrap();
    }
    server.note(&doc, &ops);
    assert!(session.projected_item(&server, old).is_none());
    let next = whole(
        session
            .serve(&server, &doc, &ask(&selection, CAP, None))
            .unwrap(),
    );
    assert_ne!(old, next.members[0].alias);
    assert!(session.occurrence(old).is_none());
    assert!(
        session
            .projected_item(&server, next.members[0].alias)
            .is_some()
    );
    assert!(
        session
            .serve(&server, &grid(1, 1), &ask(&selection, CAP, None))
            .is_err()
    );
    assert_eq!(server.revoke("reader"), Some(1));
    assert!(
        session
            .projected_item(&server, next.members[0].alias)
            .is_none()
    );
    assert!(
        session
            .serve(&server, &doc, &ask(&selection, CAP, None))
            .is_err()
    );
    assert!(session.occurrence(next.members[0].alias).is_none());
}

#[test]
fn a_context_continuation_cannot_cross_equal_epoch_branches() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    let mut session = Session::new(HOST);
    let selection = display_corner(&f);
    let first = whole(
        session
            .serve(&server, &f.doc, &ask(&selection, SMALL, None))
            .unwrap(),
    );
    let old = first.members[0].alias;
    let other = server.clone();
    assert_eq!(
        session.resume(&other, &f.doc, &first.next.unwrap()),
        Err(Refused::Expired)
    );
    let again = whole(
        session
            .serve(
                &other,
                &f.doc,
                &ask(&selection, SMALL, Some(first.revision)),
            )
            .unwrap(),
    );
    assert_ne!(again.members[0].alias, old);
    assert!(session.occurrence(old).is_none());
}
