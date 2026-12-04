//! The edit journal as the save point: saved when the flush returns, applied
//! once, replayed after a crash.

#![cfg(test)]

use std::{path::Path, sync::Arc};
#[cfg(feature = "measure")]
use std::time::Instant;

use engine::{
    Engine,
    actions::Action,
    edit_journal::{Entry, FILE_NAME, frame},
    record_change::{Mutation, Request, WorkField},
};
use serde_json::json;
use transport::{ClientMessage, LaneHub, ServerMessage, Session};

async fn engine_at(directory: &Path) -> Arc<Engine> {
    let url = format!("sqlite://{}", directory.join("cell.sqlite").display());
    Arc::new(Engine::open(&url).await.unwrap())
}

async fn record(engine: &Engine, head: &str) -> String {
    engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: head.into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

fn quantity_change(record: &str, value: &str) -> Request {
    Request {
        id: nucleus::new_uid("op"),
        record_uid: record.into(),
        mutation: Mutation::Quantity {
            value: value.into(),
        },
    }
}

async fn quantity(engine: &Engine, record: &str) -> String {
    store::records::get(&engine.store.pool, record)
        .await
        .unwrap()
        .unwrap()
        .quantity
        .to_string()
}

async fn facts(engine: &Engine) -> i64 {
    store::sqlx::query_scalar("SELECT COUNT(*) FROM fact")
        .fetch_one(&engine.store.pool)
        .await
        .unwrap()
}

async fn receipts(engine: &Engine, change: &str) -> i64 {
    store::sqlx::query_scalar("SELECT COUNT(*) FROM record_change_receipt WHERE change_uid = ?")
        .bind(change)
        .fetch_one(&engine.store.pool)
        .await
        .unwrap()
}

#[cfg(feature = "measure")]
fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_is_saved_when_the_journal_flush_returns_and_a_repeat_has_no_second_effect() {
    let directory = tempfile::tempdir().unwrap();
    let engine = engine_at(directory.path()).await;
    assert_eq!(
        engine
            .open_edit_journal(&directory.path().join("edits"))
            .await
            .unwrap(),
        0
    );
    let target = record(&engine, "Journaled").await;
    let mut session = Session::local(engine.clone(), Arc::new(LaneHub::new()), "edits");
    let request = quantity_change(&target, "5");
    let id = request.id.clone();
    let replies = session
        .handle(ClientMessage::Edit {
            request: request.clone(),
        })
        .await;
    assert!(matches!(replies.as_slice(), [ServerMessage::Journaled { id: saved }] if *saved == id));
    let Some(ServerMessage::ActionOk {
        id: applied,
        facts: first_facts,
        data,
        ..
    }) = session.completion().await
    else {
        panic!("the applied result");
    };
    assert_eq!(applied, id);
    assert!(first_facts > 0);
    assert_eq!(quantity(&engine, &target).await, "5");
    let before = facts(&engine).await;
    let replies = session.handle(ClientMessage::Edit { request }).await;
    assert!(matches!(
        replies.as_slice(),
        [ServerMessage::Journaled { .. }]
    ));
    let Some(ServerMessage::ActionOk {
        facts: repeated_facts,
        data: repeated,
        ..
    }) = session.completion().await
    else {
        panic!("the stored result");
    };
    assert_eq!(repeated_facts, 0, "a repeated edit commits nothing");
    assert_eq!(repeated, data, "a repeated edit returns the first result");
    assert_eq!(facts(&engine).await, before);
    assert_eq!(receipts(&engine, &id).await, 1);
    assert_eq!(quantity(&engine, &target).await, "5");

    #[cfg(feature = "measure")]
    let mut saved = Vec::new();
    #[cfg(feature = "measure")]
    let mut applied = Vec::new();
    for round in 0..60 {
        let request = quantity_change(&target, &round.to_string());
        #[cfg(feature = "measure")]
        let started = Instant::now();
        let replies = session.handle(ClientMessage::Edit { request }).await;
        #[cfg(feature = "measure")]
        saved.push(started.elapsed().as_secs_f64() * 1000.0);
        assert!(matches!(
            replies.as_slice(),
            [ServerMessage::Journaled { .. }]
        ));
        assert!(matches!(
            session.completion().await,
            Some(ServerMessage::ActionOk { .. })
        ));
        #[cfg(feature = "measure")]
        applied.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    #[cfg(feature = "measure")]
    saved.sort_by(f64::total_cmp);
    #[cfg(feature = "measure")]
    applied.sort_by(f64::total_cmp);
    #[cfg(feature = "measure")]
    println!(
        "{}",
        json!({"measurement": "edit-save", "optimized": !cfg!(debug_assertions), "edits": saved.len(),
               "saved_locally_ms": {"p50": percentile(&saved, 0.5), "p95": percentile(&saved, 0.95), "max": saved[saved.len() - 1]},
               "applied_ms": {"p50": percentile(&applied, 0.5), "p95": percentile(&applied, 0.95), "max": applied[applied.len() - 1]}})
    );
    assert_eq!(quantity(&engine, &target).await, "59");
    let invalid = session
        .handle(ClientMessage::Edit {
            request: Request {
                id: "not-a-change-id".into(),
                ..quantity_change(&target, "1")
            },
        })
        .await;
    assert!(matches!(invalid.as_slice(), [ServerMessage::Error { .. }]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_between_flush_and_apply_loses_nothing_and_applies_nothing_twice() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("edits");
    std::fs::create_dir_all(&journal).unwrap();
    let (first, second, applied_before) = {
        let engine = engine_at(directory.path()).await;
        let first = record(&engine, "First").await;
        let second = record(&engine, "Second").await;
        let applied_before = quantity_change(&first, "3");
        engine
            .act(
                Action::ChangeRecord {
                    request: applied_before.clone(),
                },
                None,
            )
            .await
            .unwrap();
        (first, second, applied_before)
    };
    let not_applied = quantity_change(&first, "7");
    let due = Request {
        id: nucleus::new_uid("op"),
        record_uid: second.clone(),
        mutation: Mutation::Work {
            field: WorkField::Due,
            value: json!("2026-12-24"),
        },
    };
    let torn = quantity_change(&second, "99");
    let mut bytes = Vec::new();
    for request in [&applied_before, &not_applied, &due] {
        bytes.extend(
            frame(&Entry {
                actor: None,
                request: request.clone(),
            })
            .unwrap(),
        );
    }
    let cut = frame(&Entry {
        actor: None,
        request: torn,
    })
    .unwrap();
    bytes.extend(&cut[..cut.len() / 2]);
    std::fs::write(journal.join(FILE_NAME), &bytes).unwrap();

    let engine = engine_at(directory.path()).await;
    let facts_before = facts(&engine).await;
    assert_eq!(
        engine.open_edit_journal(&journal).await.unwrap(),
        2,
        "the edit applied before the crash is skipped"
    );
    assert_eq!(
        quantity(&engine, &first).await,
        "7",
        "the journaled edit is applied"
    );
    let work = store::records::get_extension(&engine.store.pool, &second, "work")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(work["due"], "2026-12-24");
    assert_ne!(
        quantity(&engine, &second).await,
        "99",
        "a torn frame is not an edit"
    );
    assert_eq!(receipts(&engine, &applied_before.id).await, 1);
    assert_eq!(receipts(&engine, &not_applied.id).await, 1);
    assert_eq!(
        facts(&engine).await,
        facts_before + 2,
        "the edit applied before the crash commits nothing again"
    );
    assert_eq!(std::fs::metadata(journal.join(FILE_NAME)).unwrap().len(), 0);
    drop(engine);

    let engine = engine_at(directory.path()).await;
    assert_eq!(engine.open_edit_journal(&journal).await.unwrap(), 0);
    assert_eq!(quantity(&engine, &first).await, "7");
}
