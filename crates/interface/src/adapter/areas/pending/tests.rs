use super::*;
use engine::{actions::Action, area_transition::RecordChanges};
use lince_journal::{Journal, Options};
use lince_scene::{Content, NewPlacement, NewWorkspace, Placement, Workspace, WorldPos, ZAt};
use lince_wire::dynamics::CrossingReview;

fn saved_drop(
    sender: &mut Sender,
    id: String,
    preview: &TransitionPreview,
) -> (CrossingReview, Pid) {
    let (ws, pid) = (Pid::generate(), Pid::generate());
    let (review, _) = CrossingReview::open(id);
    assert!(review.approve(super::super::digest(preview).unwrap()));
    let mut ops = vec![
        SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Crossing", 0),
            settings: vec![],
        })),
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: Placement::new(
                pid,
                ws,
                Content::Record {
                    record: preview.target.as_str().into(),
                    owner: None,
                },
                WorldPos::ORIGIN,
                [240., 120.],
            ),
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })),
    ];
    let mut scene = Scene::new();
    for op in &ops {
        scene.apply(op).unwrap();
    }
    ops.push(pending_layout(&scene, pid, 7, 12, &review).unwrap());
    sender.push(Batch { group: 0, ops });
    sender.flush_blocking(TIMEOUT).unwrap();
    (review, pid)
}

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
        let (review, _) = saved_drop(&mut sender, crossing.clone(), &transition);
        let writer = Pending::new(sender);
        if boundary > 0 {
            let id = writer
                .prepare(Some((7, 12, review)), &transition)
                .await
                .unwrap();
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
    let engine = Engine::open_memory().await.unwrap();
    saved_drop(&mut sender, "held".into(), &preview(&engine).await);
    let writer = Pending::new(sender);
    writer.released(8, 12, "held".into()).await;
    writer.released(7, 13, "held".into()).await;
    writer.released(7, 12, "older".into()).await;
    assert_eq!(writer.list().await.unwrap().len(), 1);
    writer.released(7, 12, "held".into()).await;
    assert!(writer.list().await.unwrap().is_empty());
    drop(writer);
    drop(senders);
    journal.close();
}

#[tokio::test]
async fn a_reviewed_drop_cannot_change_preview_or_survive_revocation_or_layout_undo() {
    let engine = Engine::open_memory().await.unwrap();
    let transition = preview(&engine).await;
    let mut replacement = transition.clone();
    replacement.changes.quantity = Some("+=2".into());
    for cause in ["substitution", "revocation", "undo", "missing"] {
        let dir = tempfile::tempdir().unwrap();
        let (journal, _, mut senders) = Journal::open(dir.path(), Options::default()).unwrap();
        let mut sender = senders.pop().unwrap();
        let (review, pid) = saved_drop(&mut sender, "held".into(), &transition);
        let proposed = if cause == "substitution" {
            &replacement
        } else {
            &transition
        };
        if cause == "revocation" {
            review.revoke();
        }
        if cause == "undo" {
            sender.push(Batch::one(SceneOp::SetPlacement {
                pid,
                value: lince_scene::PlacementValue::Pos(WorldPos::from_units([90., 0., 0.])),
            }));
        }
        if cause == "missing" {
            sender.push(Batch::one(marker(&layout(7, 12), None)));
        }
        let writer = Pending::new(sender);
        assert!(
            writer
                .prepare(Some((7, 12, review)), proposed)
                .await
                .is_err()
        );
        assert!(
            writer
                .list()
                .await
                .unwrap()
                .keys()
                .all(|k| !k.starts_with(EFFECT))
        );
        writer.reconcile(&engine).await;
        assert!(writer.list().await.unwrap().is_empty());
        drop(writer);
        drop(senders);
        journal.close();
    }
}
