//! The translation, against the backend's own feed: results change, the Cell's `Feed` makes the
//! snapshots and deltas a session would send, the adapter's translation turns them into Content's
//! messages, and a stand-in for Content's store applies those; it must hold every result exactly.

use std::sync::Arc;

use nucleus::rows::{self as b, Demand, Feed, Output, ResultSet};
use serde_json::json;

use super::rows::{self, Interner};
use super::translate::{self, Dropped};
use crate::bus::{Body, Envelope, SubDemand, Value};
use crate::fields;
use crate::mirror::Mirror;

/// One fixture Record: uid, title, quantity, the uids it links to.
type Rec = (String, String, i64, Vec<String>);

fn result(recs: &[Rec], epoch: u64) -> ResultSet {
    let rows: Vec<serde_json::Value> = recs
        .iter()
        .map(|(uid, head, q, links)| json!({ "uid": uid, "head": head, "quantity": q, "links": links.iter().map(|o| json!({ "other": o })).collect::<Vec<_>>() }))
        .collect();
    ResultSet::new(Arc::new(rows), epoch)
}

/// The program's side (the reference mirror and the translation) and Content's side.
struct Consumer {
    program: b::Mirror,
    content: Mirror,
    interner: Interner,
    dropped: Dropped,
    stamp: u64,
    fallbacks: usize,
}

impl Consumer {
    fn new() -> Consumer {
        Consumer {
            program: b::Mirror::new(),
            content: Mirror::new(),
            interner: Interner::default(),
            dropped: Dropped::default(),
            stamp: 0,
            fallbacks: 0,
        }
    }

    fn deliver(&mut self, body: Body) {
        self.stamp += 1;
        self.content.apply(&Envelope {
            stamp: self.stamp,
            body,
        });
    }

    fn take(&mut self, out: Output) {
        match out {
            Output::Snapshot(s) => {
                self.program.apply_snapshot(&s);
                let sn = translate::snapshot(1, &s, &mut self.interner, &mut self.dropped);
                self.deliver(Body::Snapshot(Box::new(sn)));
            }
            Output::Delta(d) => {
                self.program
                    .apply_delta(&d)
                    .expect("the feed's deltas chain");
                let body = match translate::delta(
                    1,
                    &d,
                    &self.program,
                    &mut self.interner,
                    &mut self.dropped,
                ) {
                    Some(delta) => Body::Delta(Box::new(delta)),
                    None => {
                        self.fallbacks += 1;
                        Body::Snapshot(Box::new(translate::from_mirror(
                            1,
                            &self.program,
                            &mut self.interner,
                            &mut self.dropped,
                        )))
                    }
                };
                self.deliver(body);
            }
        }
    }

    /// Content holds the result's keys in order and, for every Record in the window, its values.
    fn check(&mut self, recs: &[Rec], window: std::ops::Range<usize>) {
        let keys: Vec<u64> = recs.iter().map(|(uid, ..)| b::key_of(uid).0).collect();
        assert_eq!(self.content.keys(1), &keys[..], "keys in order");
        assert_eq!(self.content.out_of_order, 0);
        for (uid, head, q, links) in &recs[window] {
            let id = self.interner.id(uid);
            assert_eq!(
                self.content.value(id, fields::HEAD),
                Some(&Value::Text(Arc::from(head.as_str()))),
                "title of {uid}"
            );
            assert_eq!(
                self.content.value(id, fields::QUANTITY),
                Some(&Value::Int(*q)),
                "quantity of {uid}"
            );
            let ids: Vec<u64> = links.iter().map(|o| self.interner.id(o)).collect();
            assert_eq!(
                self.content.value(id, fields::LINKS),
                Some(&Value::Ids(Arc::from(ids))),
                "links of {uid}"
            );
        }
    }
}

fn recs(n: usize) -> Vec<Rec> {
    (0..n)
        .map(|i| {
            (
                format!("r_{i:04}"),
                format!("Card {i}"),
                i as i64 % 7 - 3,
                if i > 0 {
                    vec![format!("r_{:04}", i - 1)]
                } else {
                    Vec::new()
                },
            )
        })
        .collect()
}

/// SplitMix64: the same changes on every machine.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n.max(1) as u64) as usize
    }
}

#[test]
fn every_result_arrives_exactly_through_the_feed() {
    let mut rng = Rng(7);
    let mut current = recs(300);
    let mut feed = Feed::new(Demand::everything());
    let mut c = Consumer::new();
    let mut fresh = 300;
    for epoch in 1..=200u64 {
        if epoch > 1 {
            for _ in 0..1 + rng.below(4) {
                let i = rng.below(current.len());
                match rng.below(6) {
                    0 => current[i].1 = format!("Retitled {epoch}"),
                    1 => current[i].2 = 100 + epoch as i64,
                    2 => {
                        current.insert(
                            i,
                            (
                                format!("r_n{fresh:04}"),
                                format!("New {fresh}"),
                                1,
                                Vec::new(),
                            ),
                        );
                        fresh += 1;
                    }
                    3 if current.len() > 10 => {
                        current.remove(i);
                    }
                    4 => {
                        let r = current.remove(i);
                        let j = rng.below(current.len() + 1);
                        current.insert(j, r);
                    }
                    _ => {
                        let other = current[rng.below(current.len())].0.clone();
                        current[i].3 = vec![other];
                    }
                }
            }
        }
        if let Some(out) = feed.offer(&result(&current, epoch)) {
            let rev = out.revision();
            c.take(out);
            feed.acknowledge(rev);
        }
        c.check(&current, 0..current.len());
    }
    assert_eq!(
        c.dropped,
        Dropped::default(),
        "every field is in the catalogue"
    );
}

#[test]
fn a_reorder_of_everything_is_one_splice() {
    let mut current = recs(200);
    let mut feed = Feed::new(Demand::everything());
    let mut c = Consumer::new();
    let first = feed.offer(&result(&current, 1)).expect("a snapshot");
    c.take(first);
    current.reverse();
    let out = feed.offer(&result(&current, 2)).expect("a delta");
    match &out {
        Output::Delta(d) => assert!(
            d.list
                .iter()
                .any(|op| matches!(op, b::ListOp::Splice { .. })),
            "{:?}",
            d.list
        ),
        Output::Snapshot(_) => panic!("a delta was expected"),
    }
    c.take(out);
    c.check(&current, 0..current.len());
    assert_eq!(c.fallbacks, 0, "a splice of known keys needs no rows");
}

#[test]
fn rows_entering_the_window_without_an_insertion_go_as_a_snapshot() {
    let current = recs(100);
    let mut feed = Feed::new(Demand {
        window: Some(0..20),
        ..Demand::everything()
    });
    let mut c = Consumer::new();
    c.take(feed.offer(&result(&current, 1)).expect("a snapshot"));
    c.check(&current, 0..20);
    assert_eq!(
        c.content.record_count(),
        20,
        "outside the window, keys only"
    );
    feed.set_demand(Demand {
        window: Some(40..60),
        ..Demand::everything()
    });
    let out = feed
        .offer(&result(&current, 2))
        .expect("the rows that entered");
    c.take(out);
    assert_eq!(c.fallbacks, 1);
    c.check(&current, 40..60);
}

#[test]
fn a_removed_field_is_patched_away() {
    let mut feed = Feed::new(Demand::everything());
    let mut c = Consumer::new();
    let with = vec![json!({ "uid": "r_a", "head": "A", "due_date": "2026-11-30" })];
    c.take(
        feed.offer(&ResultSet::new(Arc::new(with), 1))
            .expect("a snapshot"),
    );
    let a = c.interner.id("r_a");
    assert_eq!(
        c.content.value(a, fields::DUE_DATE),
        Some(&Value::Date(20_787))
    );
    let without = vec![json!({ "uid": "r_a", "head": "A" })];
    c.take(
        feed.offer(&ResultSet::new(Arc::new(without), 2))
            .expect("a delta"),
    );
    assert_eq!(
        c.content.value(a, fields::DUE_DATE),
        None,
        "the field is gone"
    );
    assert_eq!(
        c.content.value(a, fields::HEAD),
        Some(&Value::Text(Arc::from("A")))
    );
}

#[test]
fn content_demand_becomes_the_backends() {
    let all = translate::demand(&crate::bus::everything());
    assert_eq!(all, Demand::everything());
    let some = translate::demand(&SubDemand {
        live: false,
        window: 10..30,
        fields: Arc::from([fields::HEAD, fields::LINKS]),
        keys_only: false,
    });
    assert_eq!(
        some,
        Demand {
            live: false,
            window: Some(10..30),
            fields: Some(Arc::from(["head".to_string(), "links".to_string()])),
            keys_only: false
        }
    );
}

#[test]
fn edits_become_journaled_mutations() {
    use engine::record_change::{Mutation, WorkField};
    let m = super::mutation(fields::QUANTITY, &Value::Text(Arc::from(" \u{2212}2.5 ")))
        .expect("a quantity");
    assert!(matches!(m, Some(Mutation::Quantity { value }) if value == "-2.5"));
    let m = super::mutation(fields::QUANTITY, &Value::Float(0.1)).expect("a quantity");
    assert!(matches!(m, Some(Mutation::Quantity { value }) if value == "0.1"));
    let m = super::mutation(fields::DUE_DATE, &Value::Date(20_787)).expect("a date");
    assert!(
        matches!(m, Some(Mutation::Work { field: WorkField::Due, value }) if value == json!("2026-11-30"))
    );
    let m = super::mutation(fields::START_DATE, &Value::None).expect("a cleared date");
    assert!(
        matches!(m, Some(Mutation::Work { field: WorkField::Start, value }) if value.is_null())
    );
    let m = super::mutation(fields::SLUG, &Value::Text(Arc::from("  "))).expect("a cleared slug");
    assert!(matches!(m, Some(Mutation::Slug { value: None })));
    assert!(
        matches!(
            super::mutation(fields::HEAD, &Value::Text(Arc::from("x"))),
            Ok(None)
        ),
        "titles go through the text action"
    );
    assert!(super::mutation(fields::LINKS, &Value::None).is_err());
    assert_eq!(rows::date(20_787), "2026-11-30");
}

#[test]
fn the_backends_groups_become_contents() {
    let arrange: b::Arrange =
        serde_json::from_value(json!({ "horizontal": { "property": "kind" } }))
            .expect("an arrangement");
    let mut rows = vec![
        json!({ "uid": "r_1", "head": "a", "kind": "task" }),
        json!({ "uid": "r_2", "head": "b", "kind": "plain" }),
        json!({ "uid": "r_3", "head": "c" }),
    ];
    let groups = arrange.apply(&mut rows).map(Arc::new);
    let set = ResultSet::new(Arc::new(rows), 1).with_groups(groups);
    let mut feed = Feed::new(Demand::everything());
    let Some(Output::Snapshot(s)) = feed.offer(&set) else {
        panic!("a snapshot was expected")
    };
    let mut m = b::Mirror::new();
    m.apply_snapshot(&s);
    let g = translate::groups(&m);
    assert_eq!(g.x.len(), 3, "task, plain and Unset: {:?}", g.x);
    assert!(g.y.is_empty());
    let cell = |uid: &str| {
        g.cells
            .iter()
            .find(|(k, _)| *k == b::key_of(uid).0)
            .map(|(_, c)| *c)
            .expect("a cell per key")
    };
    assert_eq!(&*g.x[cell("r_1")[0] as usize], "task");
    assert_eq!(&*g.x[cell("r_2")[0] as usize], "plain");
    assert_eq!(
        cell("r_3")[0] as usize,
        g.x.len() - 1,
        "rows without the property are in the last group"
    );
    assert!(
        g.cells.iter().all(|(_, c)| c[1] == u32::MAX),
        "no vertical axis"
    );
}

#[test]
fn a_saved_query_carries_its_arrangement() {
    let mut query: serde_json::Value =
        serde_json::from_str(&crate::fixtures::graph_query()).expect("the fixture query");
    query["arrange"] = json!({ "vertical": { "property": "kind", "descending": true } });
    let (_, arrange) =
        translate::split_arrange(&query.to_string()).expect("a query and an arrangement");
    assert!(
        arrange
            .and_then(|a| a.vertical)
            .is_some_and(|v| v.property == "kind" && v.descending)
    );
    let (_, none) = translate::split_arrange(&crate::fixtures::graph_query()).expect("a query");
    assert!(none.is_none());
    assert!(translate::split_arrange("{").is_err());
}
