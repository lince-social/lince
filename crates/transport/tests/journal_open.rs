//! Opening the edit journal after a session of text edits. The journal holds the last session's
//! edits until the next open; those applied before the Cell stopped have their stored result
//! (R18), so opening applies again only what was not applied, and loads no document for the rest.

#![cfg(test)]

use std::{path::Path, sync::Arc, time::Instant};

use engine::{
    Engine,
    actions::Action,
    record_change::{Mutation, Request},
};
use transport::text_replica::{TextField, TextReplica};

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

/// One program run editing a title: a replica of the document (its own peer) and `edits`
/// one-character edits, each sent as a `Mutation::Text`, journaled when `journaled`, else applied
/// directly.
async fn session(engine: &Engine, uid: &str, edits: usize, journaled: bool) {
    let (snapshot, _) = engine.collab_state(uid).await.unwrap();
    let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
    for _ in 0..edits {
        let at = replica.len(TextField::Head);
        replica.splice(TextField::Head, at, 0, "x").unwrap();
        let request = Request {
            id: nucleus::new_uid("op"),
            record_uid: uid.into(),
            mutation: Mutation::Text {
                update_base64: replica.take_update().unwrap().unwrap(),
            },
        };
        if journaled {
            let applied = engine.journal_edit(request, None).await.unwrap();
            applied.await.unwrap().unwrap();
        } else {
            engine
                .act(Action::ChangeRecord { request }, None)
                .await
                .unwrap();
        }
    }
}

async fn facts(engine: &Engine) -> i64 {
    store::sqlx::query_scalar("SELECT COUNT(*) FROM fact")
        .fetch_one(&engine.store.pool)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn text_edits_applied_before_the_cell_stopped_are_not_applied_again() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("edits");
    let engine = engine_at(directory.path()).await;
    engine.open_edit_journal(&journal).await.unwrap();
    let uid = record(&engine, "Title").await;
    session(&engine, &uid, 20, true).await;
    let head = engine.doc_text(&uid).await.unwrap().0;
    assert_eq!(head, format!("Title{}", "x".repeat(20)));
    let facts_before = facts(&engine).await;
    drop(engine);

    let engine = engine_at(directory.path()).await;
    assert_eq!(
        engine.open_edit_journal(&journal).await.unwrap(),
        0,
        "every journaled edit was applied before the Cell stopped"
    );
    assert_eq!(engine.doc_text(&uid).await.unwrap().0, head);
    assert_eq!(facts(&engine).await, facts_before, "nothing is committed again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_text_change_answers_its_stored_result() {
    let directory = tempfile::tempdir().unwrap();
    let engine = engine_at(directory.path()).await;
    let uid = record(&engine, "ab").await;
    let (snapshot, _) = engine.collab_state(&uid).await.unwrap();
    let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
    replica.splice(TextField::Head, 2, 0, "c").unwrap();
    let request = Request {
        id: nucleus::new_uid("op"),
        record_uid: uid.clone(),
        mutation: Mutation::Text {
            update_base64: replica.take_update().unwrap().unwrap(),
        },
    };
    engine
        .act(Action::ChangeRecord { request: request.clone() }, None)
        .await
        .unwrap();
    let facts_before = facts(&engine).await;
    engine
        .act(Action::ChangeRecord { request: request.clone() }, None)
        .await
        .unwrap();
    assert_eq!(facts(&engine).await, facts_before, "a repeat commits nothing");
    assert_eq!(engine.doc_text(&uid).await.unwrap().0, "abc");
    // The same change id with other contents is refused.
    replica.splice(TextField::Head, 3, 0, "d").unwrap();
    let other = Request {
        mutation: Mutation::Text {
            update_base64: replica.take_update().unwrap().unwrap(),
        },
        ..request
    };
    assert!(
        engine
            .act(Action::ChangeRecord { request: other }, None)
            .await
            .is_err()
    );
}

/// How long opening the journal takes after a session of 20 title edits, on a title with a long
/// history (ten earlier sessions of 20 edits, each from its own replica, applied directly). A
/// measurement: run under the measuring lock with `--ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement: run under the measuring lock"]
async fn measure_opening_the_journal_after_a_session_of_text_edits() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("edits");
    let engine = engine_at(directory.path()).await;
    let uid = record(&engine, "Title").await;
    for _ in 0..10 {
        session(&engine, &uid, 20, false).await;
    }
    engine.open_edit_journal(&journal).await.unwrap();
    session(&engine, &uid, 20, true).await;
    drop(engine);

    let engine = engine_at(directory.path()).await;
    let started = Instant::now();
    let applied = engine.open_edit_journal(&journal).await.unwrap();
    let open_ms = started.elapsed().as_secs_f64() * 1e3;
    let started = Instant::now();
    let head = engine.doc_text(&uid).await.unwrap().0;
    let first_read_ms = started.elapsed().as_secs_f64() * 1e3;
    assert_eq!(head.len(), "Title".len() + 220);
    println!(
        "{}",
        serde_json::json!({ "journal_entries": 20, "applied_at_open": applied, "open_ms": open_ms, "first_document_read_ms": first_read_ms, "history_changes": 220 })
    );
}
