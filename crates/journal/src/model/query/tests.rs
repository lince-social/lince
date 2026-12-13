//! Stage 016's completion checks that a unit test can make, on fixture B34/B36: queries across
//! overlapping allowed and restricted sources, a grant narrowed during paging, a late reply,
//! captured selections, sparse subscriptions, and 10,000 objects the principal may not see
//! leaving its reply byte-identical and its work unchanged.

use std::collections::BTreeSet;

use lince_scene::doc::{DocOp, Document, Occurrence, Placement, Pose, apply_all};
use lince_scene::ids::{RevisionId, SlotId};
use lince_scene::model::Text;

use super::fixture::{self, EDITOR, HOST, VISITOR};
use super::*;
use crate::model::{Edit, ModelStore};
use crate::testkit::Rng;

/// A page of `limit` over the fixture's region.
fn region(limit: usize) -> Query {
    Query {
        region: Some(fixture::REGION),
        limit,
        ..Query::default()
    }
}

/// Every page of `query` for `principal`, following the cursors.
fn all_pages(server: &Server, principal: &str, query: &Query) -> Vec<Reply> {
    let mut out = Vec::new();
    let mut q = query.clone();
    loop {
        let reply = server.query(principal, &q).expect("answered").reply;
        let next = reply.next.clone();
        out.push(reply);
        match next {
            Some(c) => q.after = Some(c),
            None => return out,
        }
    }
}

/// Applies `ops` to `doc` and tells the server.
fn accept(server: &mut Server, doc: &mut Document, ops: &[DocOp]) -> Vec<Principal> {
    apply_all(doc, ops).expect("the ops apply");
    server.note(doc, ops)
}

/// The queries the byte-identity check repeats for a principal: the region's first and second
/// pages, and the semantic queries its grant allows.
fn queries(f: &fixture::Fixture, server: &Server, principal: &str) -> Vec<Query> {
    let mut out = vec![region(8)];
    let first = server.query(principal, &region(8)).expect("page 1").reply;
    out.push(Query {
        after: first.next.clone(),
        ..region(8)
    });
    out.push(Query {
        limit: MAX_PAGE,
        ..Query::default()
    });
    let fields = server.grant_of(principal).expect("granted").fields;
    if fields.has(Fields::NAME) {
        for name in ["shelf", "Interior", "annotation", "case"] {
            out.push(Query {
                name: Some(Text::from(name)),
                limit: 16,
                ..Query::default()
            });
        }
    }
    if fields.has(Fields::DEFINITION) {
        for definition in [f.public_part, f.interior_part, f.annotation] {
            out.push(Query {
                definition: Some(definition),
                limit: 16,
                ..Query::default()
            });
        }
    }
    out
}

#[test]
fn each_participant_sees_only_its_sources_and_fields() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    let public = Source::Published(f.public);
    let interior = Source::Published(f.interior);
    let totals: Vec<u64> = fixture::PRINCIPALS
        .iter()
        .map(|p| server.query(p, &region(8)).expect("answered").reply.total)
        .collect();
    assert_eq!(totals, vec![104, 88, 52], "host, editor, visitor");

    let host = all_pages(&server, HOST, &region(MAX_PAGE));
    let sources: BTreeSet<Source> = host
        .iter()
        .flat_map(|r| r.items.iter().filter_map(|i| i.source))
        .collect();
    assert_eq!(
        sources,
        BTreeSet::from([Source::Local, public, interior]),
        "the host sees every source"
    );
    let records = host
        .iter()
        .flat_map(|r| &r.items)
        .filter(|i| matches!(i.record, Some(Some(_))))
        .count();
    assert_eq!(records, fixture::ANNOTATIONS);

    for reply in all_pages(&server, EDITOR, &region(8)) {
        assert_eq!(reply.fields, Fields::ALL.without(Fields::RECORD));
        for item in &reply.items {
            assert!(matches!(item.source, Some(s) if s == public || s == interior));
            assert_eq!(item.record, None, "the host's Records are not the editor's");
            assert!(item.placed.is_some() && item.definition.is_some());
        }
    }
    for reply in all_pages(&server, VISITOR, &region(8)) {
        assert_eq!(reply.fields, Fields::POSE.with(Fields::NAME));
        for item in &reply.items {
            assert!(item.placed.is_some() && item.name.is_some());
            assert_eq!(item.definition, None);
            assert_eq!(item.source, None);
            assert_eq!(item.record, None);
            assert_eq!(item.overridden, None);
            let name = item.name.as_deref().unwrap_or_default();
            assert!(name == "Public shelf" || name == "Display case", "{name}");
        }
    }
}

#[test]
fn a_public_assembly_delivers_no_restricted_part_inside_it() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    let cases = Query {
        name: Some(Text::from("case")),
        limit: 16,
        ..Query::default()
    };
    let visitor = server.query(VISITOR, &cases).expect("answered").reply;
    assert_eq!(visitor.total, fixture::CASES as u64);
    assert!(visitor.items.iter().all(|i| i.key.path.is_empty()));
    let modules = Query {
        name: Some(Text::from("module")),
        limit: 16,
        ..Query::default()
    };
    let none = server.query(VISITOR, &modules).expect("answered").reply;
    assert_eq!(none.total, 0);
    let editor = server.query(EDITOR, &modules).expect("answered").reply;
    assert_eq!(editor.total, fixture::CASES as u64);
    assert!(editor.items.iter().all(|i| i.key.path.len() == 1));
    // A name the visitor may not see answers exactly as a name nothing has: nothing tells the
    // module exists.
    let nothing = Query {
        name: Some(Text::from("no such definition")),
        limit: 16,
        ..Query::default()
    };
    assert_eq!(
        none.encode(),
        server
            .query(VISITOR, &nothing)
            .expect("answered")
            .reply
            .encode()
    );
}

#[test]
fn nothing_posed_in_a_restricted_frame_is_delivered() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    let annotation = doc
        .placements
        .iter()
        .find(|(_, p)| p.definition == f.annotation)
        .map(|(s, _)| *s)
        .expect("an annotation");
    let child = SlotId::generate();
    let mut placement = Placement::new(f.public_part, Pose::IDENTITY);
    placement.parent = Some(annotation);
    accept(
        &mut server,
        &mut doc,
        &[DocOp::Place {
            slot: child,
            placement,
        }],
    );
    let sees = |server: &Server, who: &str| {
        all_pages(server, who, &region(MAX_PAGE))
            .iter()
            .flat_map(|r| &r.items)
            .any(|i| i.key.placement == child)
    };
    assert!(sees(&server, HOST));
    assert!(!sees(&server, EDITOR), "its frame is the host's");
    assert!(!sees(&server, VISITOR), "its frame is the host's");
    // Moving the restricted frame moves its child for the host alone.
    let from = doc.placements[&annotation].pose;
    let to = from.moved_to([
        lince_scene::doc::Coordinate::binary(3.0),
        lince_scene::doc::Coordinate::binary(2.0),
        lince_scene::doc::Coordinate::binary(3.0),
    ]);
    let before = server.query(VISITOR, &region(8)).expect("answered").reply;
    let told = accept(
        &mut server,
        &mut doc,
        &[DocOp::Move {
            slot: annotation,
            from,
            to,
        }],
    );
    assert!(told.is_empty(), "no one subscribed");
    let after = server.query(VISITOR, &region(8)).expect("answered").reply;
    assert_eq!(before.encode(), after.encode());
    let host = all_pages(&server, HOST, &region(MAX_PAGE));
    let moved = host
        .iter()
        .flat_map(|r| &r.items)
        .find(|i| i.key.placement == child)
        .and_then(|i| i.placed)
        .expect("the host sees the child");
    assert_eq!(moved.at, [3.0, 2.0, 3.0]);
}

#[test]
fn a_grant_narrowed_during_paging_discloses_nothing_it_no_longer_gives() {
    let f = fixture::b34();
    let doc = f.doc.clone();
    for who in [EDITOR, VISITOR] {
        let mut server = fixture::server(&f, &doc);
        let first = server.query(who, &region(8)).expect("page 1").reply;
        let cursor = first.next.clone().expect("more pages");
        let narrowed = fixture::narrowed(&f, who).expect("a narrower grant");
        let epoch = server.grant(&doc, who, narrowed.clone());
        assert_eq!(epoch, 2);

        let second = server
            .query(
                who,
                &Query {
                    after: Some(cursor.clone()),
                    ..region(8)
                },
            )
            .expect("page 2")
            .reply;
        assert!(second.regranted);
        assert_eq!(second.epoch, 2);
        assert_eq!(second.fields, narrowed.fields);

        // What a principal that only ever held the narrowed grant gets after the same key.
        let mut only = Server::new(fixture::EDGE);
        only.grant(&doc, "narrow", narrowed.clone());
        let fresh = only
            .query(
                "narrow",
                &Query {
                    after: Some(Cursor {
                        epoch: 1,
                        after: cursor.after.clone(),
                    }),
                    ..region(8)
                },
            )
            .expect("page")
            .reply;
        assert_eq!(second.items, fresh.items, "{who}: fields");
        assert_eq!(second.total, fresh.total, "{who}: counts");
        assert_eq!(second.bounds, fresh.bounds, "{who}: bounds");
        assert_eq!(
            second.next.as_ref().map(|c| &c.after),
            fresh.next.as_ref().map(|c| &c.after)
        );
        for item in &second.items {
            assert_eq!(item.name.is_some(), narrowed.fields.has(Fields::NAME));
            if let Some(source) = item.source {
                assert!(narrowed.sources.contains(&source), "{who}: {source:?}");
            }
        }
        // The rest of the pages under the narrowed grant still deliver nothing it withholds.
        let rest = all_pages(
            &server,
            who,
            &Query {
                after: Some(cursor),
                ..region(8)
            },
        );
        assert!(rest.iter().all(|r| r.epoch == 2 && r.total == fresh.total));
    }
}

#[test]
fn a_field_filter_the_narrowed_grant_withholds_is_refused() {
    let f = fixture::b34();
    let mut server = fixture::server(&f, &f.doc);
    let by_name = Query {
        name: Some(Text::from("shelf")),
        limit: 8,
        ..Query::default()
    };
    let first = server.query(VISITOR, &by_name).expect("page 1").reply;
    assert_eq!(first.total, fixture::PUBLIC_PARTS as u64);
    server.grant(
        &f.doc,
        VISITOR,
        fixture::narrowed(&f, VISITOR).expect("narrower"),
    );
    assert_eq!(
        server.query(
            VISITOR,
            &Query {
                after: first.next,
                ..by_name
            }
        ),
        Err(Refused::Field(Fields::NAME))
    );
    assert_eq!(
        server.query(
            VISITOR,
            &Query {
                definition: Some(f.public_part),
                limit: 8,
                ..Query::default()
            }
        ),
        Err(Refused::Field(Fields::DEFINITION))
    );
}

#[test]
fn a_late_reply_made_under_the_old_grant_cannot_attach() {
    let f = fixture::b34();
    let mut server = fixture::server(&f, &f.doc);
    let pending = server.query(EDITOR, &region(8)).expect("answered").reply;
    assert_eq!(server.attach(EDITOR, &pending), Ok(()));
    server.grant(
        &f.doc,
        EDITOR,
        fixture::narrowed(&f, EDITOR).expect("narrower"),
    );
    assert_eq!(
        server.attach(EDITOR, &pending),
        Err(Refused::Stale { made: 1, now: 2 })
    );
    assert_eq!(server.revoke(EDITOR), Some(2));
    assert_eq!(server.attach(EDITOR, &pending), Err(Refused::NoGrant));
    assert_eq!(server.query(EDITOR, &region(8)), Err(Refused::NoGrant));
    let again = server.grant(&f.doc, EDITOR, fixture::grant(&f, EDITOR).expect("grant"));
    assert_eq!(again, 3, "a new grant takes a newer epoch");
}

#[test]
fn epochs_are_counted_per_principal() {
    let f = fixture::b34();
    let mut server = fixture::server(&f, &f.doc);
    let visitor = server.query(VISITOR, &region(8)).expect("answered").reply;
    server.grant(
        &f.doc,
        EDITOR,
        fixture::narrowed(&f, EDITOR).expect("narrower"),
    );
    let again = server.query(VISITOR, &region(8)).expect("answered").reply;
    assert_eq!(
        visitor.encode(),
        again.encode(),
        "another's grant changes nothing the visitor receives"
    );
    assert_eq!(server.mask(VISITOR).map(|m| m.epoch), Some(1));
    assert_eq!(
        server.mask(EDITOR),
        Some(Mask {
            schema: SCHEMA,
            epoch: 2,
            fields: Fields::ALL.without(Fields::RECORD),
        })
    );
}

#[test]
fn ten_thousand_hidden_objects_leave_every_reply_byte_identical() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    let mut before = Vec::new();
    for who in [EDITOR, VISITOR] {
        for q in queries(&f, &server, who) {
            let answer = server.query(who, &q).expect("answered");
            before.push((who, q, answer.reply.encode(), answer.work));
        }
    }
    let host_before = server
        .query(HOST, &region(8))
        .expect("answered")
        .reply
        .total;
    let ops = fixture::hidden(&doc, fixture::HIDDEN).expect("the annotation definition");
    accept(&mut server, &mut doc, &ops);
    assert_eq!(doc.placements.len(), 100 + fixture::HIDDEN);
    for (who, q, bytes, work) in &before {
        let answer = server.query(who, q).expect("answered");
        assert_eq!(&answer.reply.encode(), bytes, "{who}: {q:?}");
        assert_eq!(&answer.work, work, "{who}: the same cells and candidates");
    }
    let host_after = server
        .query(HOST, &region(8))
        .expect("answered")
        .reply
        .total;
    assert_eq!(host_after, host_before + fixture::HIDDEN as u64);
    assert_eq!(server.visible(EDITOR), 88);
    assert_eq!(server.visible(VISITOR), 52);
}

#[test]
fn a_projection_rebuilt_from_the_document_answers_as_the_one_kept_up_to_date() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    let ops = fixture::hidden(&doc, 500).expect("the annotation definition");
    accept(&mut server, &mut doc, &ops);
    let (slot, p) = doc
        .placements
        .iter()
        .find(|(_, p)| p.definition == f.public_part)
        .map(|(s, p)| (*s, p.clone()))
        .expect("a public part");
    let to = p.pose.moved_to([
        lince_scene::doc::Coordinate::binary(0.1),
        lince_scene::doc::Coordinate::binary(0.2),
        lince_scene::doc::Coordinate::binary(0.3),
    ]);
    accept(
        &mut server,
        &mut doc,
        &[DocOp::Move {
            slot,
            from: p.pose,
            to,
        }],
    );
    let rebuilt = fixture::server(&f, &doc);
    for who in fixture::PRINCIPALS {
        assert_eq!(
            all_pages(&server, who, &region(32)),
            all_pages(&rebuilt, who, &region(32)),
            "{who}"
        );
    }
}

#[test]
fn the_one_store_serves_the_same_replies_after_an_edit_and_a_reopen() {
    let f = fixture::b34();
    let dir = tempfile::tempdir().expect("temp dir");
    let mut store = ModelStore::create_dir(dir.path(), f.doc.clone()).expect("create");
    let mut server = fixture::server(&f, store.document());
    let before: Vec<Vec<u8>> = [EDITOR, VISITOR]
        .iter()
        .map(|who| {
            server
                .query(who, &region(8))
                .expect("answered")
                .reply
                .encode()
        })
        .collect();
    let edit = Edit {
        request: Text::from("hide-10000"),
        actor: None,
        ops: fixture::hidden(store.document(), fixture::HIDDEN).expect("annotation"),
    };
    store.accept(&edit).expect("accepted");
    server.note(store.document(), &edit.ops);
    let after: Vec<Vec<u8>> = [EDITOR, VISITOR]
        .iter()
        .map(|who| {
            server
                .query(who, &region(8))
                .expect("answered")
                .reply
                .encode()
        })
        .collect();
    assert_eq!(before, after);
    drop(store);
    let (reopened, _) = ModelStore::open_dir(dir.path()).expect("reopen");
    let served = fixture::server(&f, reopened.document());
    let again: Vec<Vec<u8>> = [EDITOR, VISITOR]
        .iter()
        .map(|who| {
            served
                .query(who, &region(8))
                .expect("answered")
                .reply
                .encode()
        })
        .collect();
    assert_eq!(before, again, "a server started on the reopened store");
    assert_eq!(
        served
            .query(HOST, &region(8))
            .expect("answered")
            .reply
            .total,
        104 + fixture::HIDDEN as u64
    );
}

#[test]
fn a_captured_selection_tells_current_changed_and_unavailable_members() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    let page = server
        .query(EDITOR, &region(MAX_PAGE))
        .expect("answered")
        .reply;
    let pick = |definition: RevisionId, n: usize| -> Vec<Occurrence> {
        page.items
            .iter()
            .filter(|i| i.definition.map(|(d, _)| d) == Some(definition))
            .take(n)
            .map(|i| i.key.clone())
            .collect()
    };
    let publics = pick(f.public_part, 3);
    let interiors = pick(f.interior_part, 2);
    let keys: Vec<Occurrence> = publics.iter().chain(&interiors).cloned().collect();
    let captured = Captured::select(&page, &keys);
    assert_eq!(captured.members.len(), 5);
    let members: Vec<Occurrence> = captured.members.iter().map(|(k, _)| k.clone()).collect();
    assert_eq!(server.confirm(EDITOR, &captured), Ok(members));
    let revision = captured.revision();

    // One public member moved, one removed: changed and unavailable.
    let moved = publics[0].placement;
    let from = doc.placements[&moved].pose;
    let to = from.moved_to([
        lince_scene::doc::Coordinate::binary(4.0),
        lince_scene::doc::Coordinate::binary(0.0),
        lince_scene::doc::Coordinate::binary(4.0),
    ]);
    let removed = publics[1].placement;
    let was = doc.placements[&removed].clone();
    accept(
        &mut server,
        &mut doc,
        &[
            DocOp::Move {
                slot: moved,
                from,
                to,
            },
            DocOp::Remove { slot: removed, was },
        ],
    );
    let standings = server.check(EDITOR, &captured).expect("checked");
    let want: Vec<Standing> = captured
        .members
        .iter()
        .map(|(key, _)| expected(key, moved, removed))
        .collect();
    assert_eq!(standings, want);
    assert_eq!(
        server.confirm(EDITOR, &captured),
        Err(Refused::Selection(Tally {
            current: 3,
            changed: 1,
            unavailable: 1
        })),
        "a stale selection is never retargeted"
    );

    // The interior revoked: its members are unavailable, as the removed one is.
    server.grant(
        &doc,
        EDITOR,
        fixture::narrowed(&f, EDITOR).expect("narrower"),
    );
    let standings = server.check(EDITOR, &captured).expect("checked");
    for ((key, _), standing) in captured.members.iter().zip(&standings) {
        if interiors.contains(key) || key.placement == removed {
            assert_eq!(*standing, Standing::Unavailable);
        }
    }
    assert!(matches!(
        server.confirm(EDITOR, &captured),
        Err(Refused::Stale { made: 1, now: 2 })
    ));
    assert_eq!(captured.revision(), revision, "a capture is immutable");
}

/// How a captured member stands after `moved` moved and `removed` was removed.
fn expected(key: &Occurrence, moved: SlotId, removed: SlotId) -> Standing {
    if key.placement == moved {
        Standing::Changed
    } else if key.placement == removed {
        Standing::Unavailable
    } else {
        Standing::Current
    }
}

#[test]
fn subscriptions_hear_only_changes_their_principal_may_see() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    for who in fixture::PRINCIPALS {
        server.subscribe(who, &fixture::REGION).expect("subscribed");
    }
    let ops = fixture::hidden(&doc, fixture::HIDDEN).expect("annotation");
    let told = accept(&mut server, &mut doc, &ops);
    assert_eq!(
        told,
        vec![Principal::from(HOST)],
        "hidden objects tell the host alone"
    );

    let (slot, p) = doc
        .placements
        .iter()
        .find(|(_, p)| p.definition == f.public_part)
        .map(|(s, p)| (*s, p.clone()))
        .expect("a public part");
    let to = p.pose.moved_to([
        lince_scene::doc::Coordinate::binary(5.0),
        lince_scene::doc::Coordinate::binary(0.0),
        lince_scene::doc::Coordinate::binary(5.0),
    ]);
    let mut told = accept(
        &mut server,
        &mut doc,
        &[DocOp::Move {
            slot,
            from: p.pose,
            to,
        }],
    );
    told.sort();
    let mut all: Vec<Principal> = fixture::PRINCIPALS
        .iter()
        .map(|p| Principal::from(*p))
        .collect();
    all.sort();
    assert_eq!(told, all, "a public move tells everyone subscribed");

    // Outside the visitor's interest, nothing tells it.
    server
        .subscribe(
            VISITOR,
            &Bounds {
                min: [0.0, -1.0, 0.0],
                max: [0.9, 3.0, 0.9],
            },
        )
        .expect("subscribed");
    let from = doc.placements[&slot].pose;
    let to = from.moved_to([
        lince_scene::doc::Coordinate::binary(6.0),
        lince_scene::doc::Coordinate::binary(0.0),
        lince_scene::doc::Coordinate::binary(6.0),
    ]);
    let told = accept(&mut server, &mut doc, &[DocOp::Move { slot, from, to }]);
    assert!(!told.contains(&Principal::from(VISITOR)), "{told:?}");
    assert_eq!(
        server.subscribe(
            VISITOR,
            &Bounds {
                min: [0.0; 3],
                max: [1e9; 3],
            },
        ),
        Err(Refused::Unbounded),
        "an interest is bounded"
    );
}

#[test]
fn queries_are_bounded() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    assert_eq!(server.query(HOST, &region(0)), Err(Refused::Unbounded));
    assert_eq!(
        server.query(HOST, &region(MAX_PAGE + 1)),
        Err(Refused::Unbounded)
    );
    let inverted = Query {
        region: Some(Bounds {
            min: [1.0, 0.0, 0.0],
            max: [0.0, 1.0, 1.0],
        }),
        limit: 8,
        ..Query::default()
    };
    assert_eq!(server.query(HOST, &inverted), Err(Refused::Unbounded));
    let infinite = Query {
        region: Some(Bounds {
            min: [f64::NEG_INFINITY; 3],
            max: [0.0; 3],
        }),
        limit: 8,
        ..Query::default()
    };
    assert_eq!(server.query(HOST, &infinite), Err(Refused::Unbounded));
    assert_eq!(server.query("stranger", &region(8)), Err(Refused::NoGrant));
    let pages = all_pages(&server, HOST, &region(8));
    assert_eq!(pages.len(), 13, "104 occurrences, 8 a page");
    assert!(pages.iter().all(|p| p.items.len() <= 8 && p.total == 104));
    let mut keys: Vec<Occurrence> = pages
        .iter()
        .flat_map(|p| p.items.iter().map(|i| i.key.clone()))
        .collect();
    let n = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), n, "no occurrence on two pages");
    assert_eq!(n, 104);
}

#[test]
fn the_grid_finds_what_a_linear_scan_finds() {
    let mut rng = Rng::new(16);
    for count in [10, 63, 64, 500, 5_000] {
        let mut grid = Grid::new(0.5);
        let mut points = Vec::new();
        for _ in 0..count {
            let key = Occurrence::top(SlotId::generate());
            let p = [
                rng.range(-10.0, 10.0),
                rng.range(-2.0, 2.0),
                rng.range(-10.0, 10.0),
            ];
            grid.insert(key.clone(), p);
            points.push((key, p));
        }
        // Some move and some leave, as edits make them.
        for (key, p) in points.iter_mut().take(count / 10) {
            *p = [rng.range(-10.0, 10.0), 0.0, rng.range(-10.0, 10.0)];
            grid.insert(key.clone(), *p);
        }
        let gone: Vec<(Occurrence, [f64; 3])> = points.drain(..count / 20).collect();
        for (key, _) in &gone {
            assert!(grid.remove(key));
        }
        assert_eq!(grid.len(), points.len());
        for _ in 0..50 {
            let c = [
                rng.range(-10.0, 10.0),
                rng.range(-2.0, 2.0),
                rng.range(-10.0, 10.0),
            ];
            let h = rng.range(0.1, 3.0);
            let b = Bounds {
                min: [c[0] - h, c[1] - h, c[2] - h],
                max: [c[0] + h, c[1] + h, c[2] + h],
            };
            let mut work = Work::default();
            let mut found = grid.within(&b, &mut work);
            found.sort();
            let mut scanned: Vec<Occurrence> = points
                .iter()
                .filter(|(_, p)| b.contains(*p))
                .map(|(k, _)| k.clone())
                .collect();
            scanned.sort();
            assert_eq!(found, scanned, "{count} entries, {b:?}");
            if grid.len() < LINEAR_BELOW {
                assert!(work.linear, "below {LINEAR_BELOW} entries a scan");
            }
            if !work.linear {
                assert!(
                    work.candidates <= grid.len() as u64,
                    "the grid tests no more than a scan"
                );
            }
        }
    }
}

#[test]
fn an_interest_is_cell_ranges() {
    let b = Bounds {
        min: [0.0, 0.0, 0.0],
        max: [2.5, 1.5, 0.5],
    };
    let i = Interest::of(&b, 1.0).expect("bounded");
    assert_eq!(i.ranges().len(), 2, "rows y 0 and 1 at z 0");
    assert_eq!(i.cells(), 6);
    assert!(i.contains([2, 1, 0]));
    assert!(!i.contains([3, 1, 0]));
    assert!(!i.contains([0, 0, 1]));
    assert_eq!(cell_of([-0.5, 0.0, 1.0], 1.0), [-1, 0, 1]);
    assert!(Interest::of(&Bounds::around([f64::NAN; 3]), 1.0).is_none());
}

#[test]
fn fields_read_by_name() {
    assert_eq!(
        Fields::POSE.with(Fields::NAME).names(),
        vec!["pose", "name"]
    );
    assert_eq!(Fields::ALL.names().len(), 6);
    assert!(Fields::ALL.has(Fields::RECORD));
    assert!(!Fields::ALL.without(Fields::RECORD).has(Fields::RECORD));
    assert_eq!(Fields::NONE.names(), Vec::<&str>::new());
}

/// Completion check 2 of stage 016, timed: the editor's and the visitor's region queries before
/// and after 10,000 hidden objects, in interleaved rounds. The recorded noise is the spread of
/// the medians of the rounds before; the medians after must stay within it. Build with
/// `--features measure` and run explicitly.
#[cfg(feature = "measure")]
#[test]
#[ignore = "measurement; build with --features measure and run explicitly"]
fn measure_query_latency_with_ten_thousand_hidden_objects() {
    use std::time::{Duration, Instant};
    const ROUNDS: usize = 9;
    const RUNS: usize = 200;
    let median = |server: &Server, who: &str| -> Duration {
        let q = region(8);
        let mut times: Vec<Duration> = (0..RUNS)
            .map(|_| {
                let start = Instant::now();
                let answer = server.query(who, &q).expect("answered");
                std::hint::black_box(answer);
                start.elapsed()
            })
            .collect();
        times.sort_unstable();
        times[RUNS / 2]
    };
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let quiet = fixture::server(&f, &doc);
    let mut loud = fixture::server(&f, &doc);
    let ops = fixture::hidden(&doc, fixture::HIDDEN).expect("annotation");
    accept(&mut loud, &mut doc, &ops);
    for who in [EDITOR, VISITOR] {
        let mut before = Vec::new();
        let mut after = Vec::new();
        for _ in 0..ROUNDS {
            before.push(median(&quiet, who));
            after.push(median(&loud, who));
        }
        before.sort_unstable();
        after.sort_unstable();
        let (lo, hi) = (before[0], before[ROUNDS - 1]);
        let noise = hi - lo;
        let mid = after[ROUNDS / 2];
        eprintln!(
            "{who}: before {lo:?}..{hi:?} (median {:?}), after median {mid:?}, noise {noise:?}",
            before[ROUNDS / 2]
        );
        assert!(
            mid <= hi + noise && mid + noise >= lo,
            "{who}: {mid:?} outside {lo:?}..{hi:?} ± {noise:?}"
        );
    }
}

#[test]
fn a_delayed_page_is_bound_to_its_authority_revision_and_delivered_bytes() {
    let f = fixture::b34();
    let mut doc = f.doc.clone();
    let mut server = fixture::server(&f, &doc);
    let reply = server.query(EDITOR, &region(8)).unwrap().reply;
    assert_eq!(server.epoch(EDITOR), server.epoch(VISITOR));
    assert!(server.attach(VISITOR, &reply).is_err());
    let branch = server.clone();
    assert_eq!(branch.query(EDITOR, &region(8)).unwrap().reply, reply);
    assert!(branch.attach(EDITOR, &reply).is_err());
    let mut modified = reply.clone();
    modified.items.clear();
    assert!(server.attach(EDITOR, &modified).is_err());
    let hidden = fixture::hidden(&doc, 3).unwrap();
    accept(&mut server, &mut doc, &hidden);
    server.attach(EDITOR, &reply).unwrap();
    let slot = reply.items[0].key.placement;
    let from = doc.placements[&slot].pose;
    let mut to = from.coordinates();
    to[0] = lince_scene::doc::Coordinate::binary(to[0].metres + 0.25);
    accept(
        &mut server,
        &mut doc,
        &[DocOp::Move {
            slot,
            from,
            to: from.moved_to(to),
        }],
    );
    assert!(server.attach(EDITOR, &reply).is_err());
}
