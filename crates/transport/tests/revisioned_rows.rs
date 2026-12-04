//! Revisioned subscriptions and the dependency index, end to end on a Cell.

#![cfg(test)]

use std::{collections::BTreeMap, sync::Arc};

use engine::{
    Engine,
    actions::Action,
    record_change::{Mutation, Request, WorkField},
};
use nucleus::rows::{Demand, Mirror, key_of};
use protein::Protein;
use serde_json::{Value, json};
use tokio::sync::broadcast::{Receiver, error::TryRecvError};
use transport::{ClientMessage, LaneHub, ServerMessage, Session, SyncEvent, session::QueryRuns};

const RECORDS: usize = 1000;

async fn fixture(engine: &Engine) -> Vec<String> {
    let organ = store::organs::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap()
        .uid;
    let mut transaction = store::write_tx(&engine.store.pool).await.unwrap();
    let mut ids = Vec::new();
    for index in 0..RECORDS {
        let uid = nucleus::new_uid("r");
        let needle = if index % 50 == 7 { " needle" } else { "" };
        let quantity = -i64::try_from(index % 3).unwrap();
        store::records::create_with_uid_on(
            &mut transaction,
            &uid,
            store::records::NewRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: &format!("Fixture {index:04}{needle}"),
                body: "A body",
                quantity: nucleus::DecimalValue::from_integer(quantity.into()),
            },
            &organ,
            None,
        )
        .await
        .unwrap();
        ids.push(uid);
    }
    transaction.commit().await.unwrap();
    for uid in ids.iter().step_by(30) {
        engine
            .change_record(due(uid, "2026-12-01"), None)
            .await
            .unwrap();
    }
    ids
}

fn due(uid: &str, date: &str) -> Request {
    Request {
        id: nucleus::new_uid("op"),
        record_uid: uid.into(),
        mutation: Mutation::Work {
            field: WorkField::Due,
            value: json!(date),
        },
    }
}

fn queries(ids: &[String]) -> BTreeMap<&'static str, Protein> {
    [
        (
            "all",
            json!({"source": "record", "fields": ["uid", "head", "slug", "kind", "quantity"]}),
        ),
        (
            "page",
            json!({"source": "record", "where": [{"kind_eq": "plain"}, {"quantity_lt": "0"}],
                   "fields": ["uid", "head", "quantity"], "order": [{"asc": "head"}], "limit": 200}),
        ),
        (
            "card-a",
            json!({"source": "record", "where": [{"uid_eq": ids[10]}], "fields": ["uid", "head", "body"]}),
        ),
        (
            "card-b",
            json!({"source": "record", "where": [{"uid_eq": ids[20]}], "fields": ["uid", "head", "quantity"]}),
        ),
        (
            "due",
            json!({"source": "record", "where": [{"work_date": {"field": "due", "op": "exists"}}],
                   "fields": ["uid", "head", "due_date"], "order": [{"asc": "due_date"}]}),
        ),
        (
            "search",
            json!({"source": "record", "where": [{"text_contains": "needle"}], "fields": ["uid", "head"]}),
        ),
        (
            "largest",
            json!({"source": "record", "where": [{"kind_eq": "plain"}], "fields": ["uid", "head", "quantity"],
                   "order": [{"desc": "quantity"}], "limit": 50}),
        ),
        ("facts", json!({"source": "fact", "limit": 20})),
    ]
    .into_iter()
    .map(|(name, query)| (name, serde_json::from_value(query).unwrap()))
    .collect()
}

/// What a consumer holds of every subscription: whole rows for `subscribe`,
/// a mirror for `watch`.
#[derive(Default)]
struct Views {
    rows: BTreeMap<String, Vec<Value>>,
    mirrors: BTreeMap<String, Mirror>,
}

impl Views {
    /// Applies messages; returns the acknowledgements a consumer would send.
    fn apply(&mut self, messages: Vec<ServerMessage>) -> Vec<ClientMessage> {
        let mut acknowledgements = Vec::new();
        for message in messages {
            match message {
                ServerMessage::Snapshot { id, rows } | ServerMessage::Update { id, rows } => {
                    self.rows.insert(id, Arc::unwrap_or_clone(rows));
                }
                ServerMessage::RowSnapshot { id, snapshot } => {
                    self.mirrors
                        .entry(id.clone())
                        .or_default()
                        .apply_snapshot(&snapshot);
                    acknowledgements.push(ClientMessage::Acknowledge {
                        id,
                        revision: snapshot.revision,
                    });
                }
                ServerMessage::RowDelta { id, delta } => {
                    self.mirrors
                        .entry(id.clone())
                        .or_default()
                        .apply_delta(&delta)
                        .expect("deltas chain");
                    acknowledgements.push(ClientMessage::Acknowledge {
                        id,
                        revision: delta.revision,
                    });
                }
                other => panic!("unexpected message {other:?}"),
            }
        }
        acknowledgements
    }

    fn whole(&self, id: &str) -> Vec<Value> {
        match self.rows.get(id) {
            Some(rows) => rows.clone(),
            None => self.mirrors[id].values().expect("a whole mirror"),
        }
    }
}

async fn settle(session: &mut Session, views: &mut Views, messages: Vec<ServerMessage>) {
    let mut pending = views.apply(messages);
    while !pending.is_empty() {
        let mut replies = Vec::new();
        for acknowledgement in pending {
            replies.extend(session.handle(acknowledgement).await);
        }
        pending = views.apply(replies);
    }
}

fn drain(facts: &mut Receiver<nucleus::Fact>) -> Vec<nucleus::Fact> {
    let mut drained = Vec::new();
    loop {
        match facts.try_recv() {
            Ok(fact) => drained.push(fact),
            Err(TryRecvError::Empty) => return drained,
            Err(error) => panic!("fact bus: {error}"),
        }
    }
}

fn difference(after: QueryRuns, before: QueryRuns) -> QueryRuns {
    QueryRuns {
        full: after.full - before.full,
        rows: after.rows - before.rows,
        unaffected: after.unaffected - before.unaffected,
        deferred: after.deferred - before.deferred,
        #[cfg(feature = "measure")]
        baseline: after.baseline - before.baseline,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_commit_runs_only_the_queries_it_can_affect_and_every_view_stays_exact() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let ids = fixture(&engine).await;
    let queries = queries(&ids);
    let mut session = Session::local(engine.clone(), Arc::new(LaneHub::new()), "index");
    let mut views = Views::default();
    for (name, protein) in &queries {
        let replies = session
            .handle(ClientMessage::Subscribe {
                id: (*name).to_string(),
                protein: protein.clone(),
            })
            .await;
        settle(&mut session, &mut views, replies).await;
        let replies = session
            .handle(ClientMessage::Watch {
                id: format!("watch-{name}"),
                protein: protein.clone(),
                demand: Demand::everything(),
                arrange: None,
            })
            .await;
        settle(&mut session, &mut views, replies).await;
    }
    let mut facts = engine.subscribe();
    let edits: Vec<(&str, usize)> = vec![
        ("title", 10),
        ("quantity", 20),
        ("due", 30),
        ("body", 10),
        ("title", 507),
        ("quantity", 11),
        ("due", 41),
        ("exact", 12),
    ];
    #[cfg(feature = "measure")]
    let mut report = Vec::new();
    #[cfg(feature = "measure")]
    let mut totals = (0, 0, 0);
    let mut previous = BTreeMap::new();
    for (name, protein) in &queries {
        previous.insert(
            *name,
            protein::execute(&engine.store, protein).await.unwrap(),
        );
    }
    for (round, (kind, index)) in edits.iter().enumerate() {
        let uid = &ids[*index];
        match *kind {
            "title" => {
                engine
                    .write_record_text(uid, Some(&format!("Renamed {round}")), None)
                    .await
                    .unwrap();
            }
            "body" => {
                engine
                    .write_record_text(uid, None, Some(&format!("New body {round}")))
                    .await
                    .unwrap();
            }
            "quantity" => {
                engine
                    .change_record(
                        Request {
                            id: nucleus::new_uid("op"),
                            record_uid: uid.clone(),
                            mutation: Mutation::Quantity { value: "5".into() },
                        },
                        None,
                    )
                    .await
                    .unwrap();
            }
            "due" => {
                engine
                    .change_record(due(uid, "2026-11-30"), None)
                    .await
                    .unwrap();
            }
            _ => {
                engine
                    .act(
                        Action::SetQuantityExact {
                            target: uid.clone(),
                            amount: "9".into(),
                        },
                        None,
                    )
                    .await
                    .unwrap();
            }
        }
        let committed = drain(&mut facts);
        assert!(!committed.is_empty());
        #[cfg(feature = "measure")]
        let before = session.query_runs();
        let replies = session.on_sync_event(SyncEvent::Facts(committed)).await;
        #[cfg(feature = "measure")]
        let runs = difference(session.query_runs(), before);
        settle(&mut session, &mut views, replies).await;
        #[cfg(feature = "measure")]
        let mut affected = 0u64;
        for (name, protein) in &queries {
            let expected = protein::execute(&engine.store, protein).await.unwrap();
            #[cfg(feature = "measure")]
            if previous.get(name) != Some(&expected) {
                affected += 1;
            }
            previous.insert(*name, expected.clone());
            assert_eq!(views.whole(name), expected, "{kind} {index}: {name}");
            assert_eq!(
                views.whole(&format!("watch-{name}")),
                expected,
                "{kind} {index}: watch-{name}"
            );
        }
        #[cfg(feature = "measure")]
        {
            assert!(runs.full + runs.rows <= runs.baseline, "{kind}: {runs:?}");
            totals.0 += runs.baseline;
            totals.1 += runs.full;
            totals.2 += runs.rows;
            report.push(json!({
                "edit": kind, "record": index, "baseline_runs": runs.baseline,
                "full_runs": runs.full, "row_rereads": runs.rows,
                "queries_changed": affected, "subscriptions_changed": 2 * affected,
                "unaffected": runs.unaffected
            }));
        }
    }
    #[cfg(feature = "measure")]
    println!(
        "{}",
        json!({"measurement": "query-runs-per-edit", "records": RECORDS, "queries": queries.len(),
               "subscriptions": 2 * queries.len(), "edits": report,
               "totals": {"baseline_runs": totals.0, "full_runs": totals.1, "row_rereads": totals.2}})
    );
    #[cfg(feature = "measure")]
    assert!(totals.1 + totals.2 < totals.0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_pauses_and_keys_only_subscriptions_send_only_what_is_demanded() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let ids = fixture(&engine).await;
    let queries = queries(&ids);
    let mut session = Session::local(engine.clone(), Arc::new(LaneHub::new()), "demand");
    let mut views = Views::default();
    let page = Demand {
        window: Some(0..20),
        fields: Some(Arc::from(["uid".to_string(), "head".to_string()])),
        ..Demand::everything()
    };
    let replies = session
        .handle(ClientMessage::Watch {
            id: "page".into(),
            protein: queries["page"].clone(),
            demand: page.clone(),
            arrange: None,
        })
        .await;
    let [ServerMessage::RowSnapshot { snapshot, .. }] = replies.as_slice() else {
        panic!("a snapshot: {replies:?}");
    };
    assert_eq!(snapshot.total, 200);
    assert_eq!(snapshot.rows.len(), 20);
    assert!(snapshot.rows.iter().all(|row| row.values.len() == 2));
    settle(&mut session, &mut views, replies).await;
    let replies = session
        .handle(ClientMessage::Watch {
            id: "matches".into(),
            protein: queries["all"].clone(),
            demand: Demand {
                keys_only: true,
                ..Demand::everything()
            },
            arrange: None,
        })
        .await;
    let [ServerMessage::RowSnapshot { snapshot, .. }] = replies.as_slice() else {
        panic!("a snapshot: {replies:?}");
    };
    assert!(snapshot.rows.is_empty());
    let all = protein::execute(&engine.store, &queries["all"])
        .await
        .unwrap();
    assert!(all.len() >= RECORDS);
    assert_eq!(snapshot.keys.len(), all.len());
    assert!(snapshot.keys.contains(&key_of(&ids[0])));
    settle(&mut session, &mut views, replies).await;

    let replies = session
        .handle(ClientMessage::Demand {
            id: "page".into(),
            demand: Demand {
                live: false,
                ..page.clone()
            },
        })
        .await;
    assert!(replies.is_empty());
    let mut facts = engine.subscribe();
    let first = protein::execute(&engine.store, &queries["page"])
        .await
        .unwrap();
    let shown = first[3]["uid"].as_str().unwrap().to_string();
    for round in 0..3 {
        engine
            .write_record_text(&shown, Some(&format!("Fixture 0000 hidden {round}")), None)
            .await
            .unwrap();
        let before = session.query_runs();
        let replies = session
            .on_sync_event(SyncEvent::Facts(drain(&mut facts)))
            .await;
        let runs = difference(session.query_runs(), before);
        assert_eq!(runs.deferred, 1, "the paused page is not evaluated");
        assert!(
            replies.iter().all(
                |message| !matches!(message, ServerMessage::RowDelta { id, .. } if id == "page")
            ),
            "{replies:?}"
        );
        settle(&mut session, &mut views, replies).await;
    }
    let replies = session
        .handle(ClientMessage::Demand {
            id: "page".into(),
            demand: page.clone(),
        })
        .await;
    let [ServerMessage::RowDelta { delta, .. }] = replies.as_slice() else {
        panic!("one catch-up delta: {replies:?}");
    };
    assert!(!delta.is_empty());
    settle(&mut session, &mut views, replies).await;
    let expected = protein::execute(&engine.store, &queries["page"])
        .await
        .unwrap();
    let held: Vec<Value> = views.mirrors["page"]
        .rows()
        .map(|row| row.to_value())
        .collect();
    let wanted: Vec<Value> = expected[..20]
        .iter()
        .map(|row| json!({"uid": row["uid"], "head": row["head"]}))
        .collect();
    assert_eq!(held, wanted);
    let keys: Vec<_> = protein::execute(&engine.store, &queries["all"])
        .await
        .unwrap()
        .iter()
        .map(|row| key_of(row["uid"].as_str().unwrap()))
        .collect();
    assert_eq!(views.mirrors["matches"].keys(), keys.as_slice());

    let replies = session
        .handle(ClientMessage::Demand {
            id: "page".into(),
            demand: Demand {
                window: Some(180..200),
                ..page.clone()
            },
        })
        .await;
    let [ServerMessage::RowDelta { delta, .. }] = replies.as_slice() else {
        panic!("rows of the new page: {replies:?}");
    };
    assert!(delta.list.is_empty() && delta.patches.is_empty());
    assert_eq!(delta.rows.len(), 20);
    settle(&mut session, &mut views, replies).await;
    let resync = session
        .handle(ClientMessage::Resync { id: "page".into() })
        .await;
    assert!(
        matches!(resync.as_slice(), [ServerMessage::RowSnapshot { snapshot, .. }] if snapshot.window == (180..200))
    );
    let unknown = session
        .handle(ClientMessage::Acknowledge {
            id: "missing".into(),
            revision: 1,
        })
        .await;
    assert!(
        matches!(unknown.as_slice(), [ServerMessage::Error { code: Some(code), .. }] if code == "subscription_unknown")
    );
}
