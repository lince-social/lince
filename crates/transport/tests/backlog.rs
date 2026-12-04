//! A burst of commits against a consumer that does not keep up: bounded
//! messages, then one catch-up.

#![cfg(test)]

use std::sync::Arc;

use engine::Engine;
use nucleus::rows::{BACKLOG_CHANGES, Demand, Mirror};
use protein::Protein;
use serde_json::json;
use tokio::sync::broadcast::error::TryRecvError;
use transport::{ClientMessage, LaneHub, ServerMessage, Session, SyncEvent};

async fn records(engine: &Engine, count: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for index in 0..count {
        ids.push(
            engine
                .act(
                    engine::actions::Action::CreateRecord {
                        slug: None,
                        kind: nucleus::RecordKind::Plain,
                        head: format!("Burst {index:03}"),
                        body: String::new(),
                        quantity: 0.0,
                    },
                    None,
                )
                .await
                .unwrap()
                .created
                .unwrap(),
        );
    }
    ids
}

fn apply(mirror: &mut Mirror, messages: &[ServerMessage]) -> Option<u64> {
    let mut revision = None;
    for message in messages {
        match message {
            ServerMessage::RowSnapshot { snapshot, .. } => {
                mirror.apply_snapshot(snapshot);
                revision = Some(snapshot.revision);
            }
            ServerMessage::RowDelta { delta, .. } => {
                mirror.apply_delta(delta).expect("deltas chain");
                revision = Some(delta.revision);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    revision
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_burst_sends_at_most_the_window_then_one_catch_up_and_input_is_never_queued() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let ids = records(&engine, 40).await;
    let query: Protein = serde_json::from_value(json!({
        "source": "record", "where": [{"kind_eq": "plain"}],
        "fields": ["uid", "head", "quantity"]
    }))
    .unwrap();
    let mut session = Session::local(engine.clone(), Arc::new(LaneHub::new()), "burst");
    let mut mirror = Mirror::new();
    let snapshot = session
        .handle(ClientMessage::Watch {
            id: "page".into(),
            protein: query.clone(),
            demand: Demand::everything(),
            arrange: None,
        })
        .await;
    let first = apply(&mut mirror, &snapshot).unwrap();
    session
        .handle(ClientMessage::Acknowledge {
            id: "page".into(),
            revision: first,
        })
        .await;
    let mut facts = engine.subscribe();
    let mut delivered = Vec::new();
    let mut deferred = 0;
    for (round, id) in ids.iter().enumerate().take(20) {
        engine
            .write_record_text(id, Some(&format!("Burst {round:03} renamed")), None)
            .await
            .unwrap();
        let mut batch = Vec::new();
        loop {
            match facts.try_recv() {
                Ok(fact) => batch.push(fact),
                Err(TryRecvError::Empty) => break,
                Err(error) => panic!("fact bus: {error}"),
            }
        }
        let before = session.query_runs();
        delivered.extend(session.on_sync_event(SyncEvent::Facts(batch)).await);
        deferred += session.query_runs().deferred - before.deferred;
    }
    assert_eq!(
        delivered.len(),
        BACKLOG_CHANGES,
        "at most the window is outstanding"
    );
    assert_eq!(
        deferred,
        20 - BACKLOG_CHANGES as u64,
        "a lagging page is not evaluated"
    );
    let mut acknowledged = 0;
    for (index, message) in delivered.iter().enumerate() {
        acknowledged = apply(&mut mirror, std::slice::from_ref(message)).unwrap();
        let replies = session
            .handle(ClientMessage::Acknowledge {
                id: "page".into(),
                revision: acknowledged,
            })
            .await;
        if index < BACKLOG_CHANGES / 2 - 1 {
            assert!(
                replies.is_empty(),
                "no catch-up while half the window is out"
            );
        } else if !replies.is_empty() {
            let [ServerMessage::RowDelta { delta, .. }] = replies.as_slice() else {
                panic!("one catch-up delta: {replies:?}");
            };
            assert_eq!(delta.base, delivered.len() as u64 + first);
            delivered.extend(replies.clone());
            break;
        }
    }
    assert_eq!(
        delivered.len(),
        BACKLOG_CHANGES + 1,
        "one catch-up after the burst"
    );
    for message in &delivered[acknowledged as usize - first as usize..] {
        apply(&mut mirror, std::slice::from_ref(message));
    }
    let expected = protein::execute(&engine.store, &query).await.unwrap();
    assert_eq!(mirror.values().unwrap(), expected);
}
