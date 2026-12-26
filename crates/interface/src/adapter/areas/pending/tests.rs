use super::*;
use engine::{actions::Action, area_transition::RecordChanges};
use lince_journal::{Journal, Options};

async fn preview(engine: &Engine) -> TransitionPreview {
    let target = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Crossing".into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let data = engine
        .act(
            Action::PreviewAreaTransition {
                target,
                changes: RecordChanges {
                    quantity: Some("+=1".into()),
                    ..Default::default()
                },
                constraints: Default::default(),
            },
            None,
        )
        .await
        .unwrap()
        .data
        .unwrap();
    serde_json::from_value(data).unwrap()
}

#[tokio::test]
async fn an_interruption_at_each_crossing_boundary_never_replays_a_record_effect() {
    let engine = Engine::open_memory().await.unwrap();
    for boundary in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        let transition = preview(&engine).await;
        let record = transition.target.clone();
        let digest = nucleus::fact::sha256_hex(&serde_json::to_vec(&transition).unwrap());
        let crossing = format!("area_{}_7_12", nucleus::new_uid("request"));
        let (journal, _, mut senders) = Journal::open(dir.path(), Options::default()).unwrap();
        let mut sender = senders.pop().unwrap();
        sender.push(Batch::one(marker(&layout(7, 12), Some(&crossing))));
        sender.flush_blocking(TIMEOUT).unwrap();
        let writer = Pending::new(sender);
        if boundary > 0 {
            let id = writer.prepare(Some((7, 12)), &transition).await.unwrap();
            assert_eq!(id, crossing);
            let pending = writer.list().await.unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[&format!("{EFFECT}{id}")], digest);
        }
        if boundary >= 2 {
            let action = Action::ApplyAreaTransition {
                request_id: crossing.clone(),
                preview: transition,
            };
            engine.act(action.clone(), None).await.unwrap();
            assert!(
                engine
                    .local_area_recorded(&crossing, &digest)
                    .await
                    .unwrap()
            );
            assert!(
                !engine
                    .local_area_recorded(&crossing, "wrong")
                    .await
                    .unwrap()
            );
            if boundary == 3 {
                writer.finish(&crossing).await;
                engine.act(action, None).await.unwrap();
            }
        }
        drop(writer);
        drop(senders);
        journal.close();
        let (journal, _, mut senders) = Journal::open(dir.path(), Options::default()).unwrap();
        let writer = Pending::new(senders.pop().unwrap());
        assert_eq!(
            writer.list().await.unwrap().len(),
            usize::from(boundary < 3)
        );
        writer.reconcile(&engine).await;
        writer.reconcile(&engine).await;
        assert!(writer.list().await.unwrap().is_empty());
        assert_eq!(
            engine
                .local_area_recorded(&crossing, &digest)
                .await
                .unwrap(),
            boundary >= 2
        );
        let quantity = store::records::quantity(&engine.store.pool, &record)
            .await
            .unwrap()
            .unwrap()
            .to_string();
        assert_eq!(quantity, if boundary >= 2 { "1" } else { "0" });
        drop(writer);
        drop(senders);
        journal.close();
    }
}

#[tokio::test]
async fn recovery_does_not_adopt_another_actors_matching_receipt() {
    let engine = Engine::open_memory().await.unwrap();
    let transition = preview(&engine).await;
    let payload = serde_json::to_string(&transition).unwrap();
    let digest = nucleus::fact::sha256_hex(payload.as_bytes());
    store::sqlx::query("INSERT INTO interface_area_transition (request_id, actor_uid, payload, created_at) VALUES (?, ?, ?, ?)")
        .bind("other_actor")
        .bind(nucleus::new_uid("r"))
        .bind(payload)
        .bind("2026-12-26T00:00:00Z")
        .execute(&engine.store.pool)
        .await
        .unwrap();
    assert!(
        !engine
            .local_area_recorded("other_actor", &digest)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_silent_release_only_clears_the_exact_held_record() {
    let dir = tempfile::tempdir().unwrap();
    let (journal, _, mut senders) = Journal::open(dir.path(), Options::default()).unwrap();
    let mut sender = senders.pop().unwrap();
    sender.push(Batch::one(marker(&layout(7, 12), Some("held"))));
    let writer = Pending::new(sender);
    writer.released(8, 12).await;
    writer.released(7, 13).await;
    assert_eq!(writer.list().await.unwrap().len(), 1);
    writer.released(7, 12).await;
    assert!(writer.list().await.unwrap().is_empty());
    drop(writer);
    drop(senders);
    journal.close();
}
