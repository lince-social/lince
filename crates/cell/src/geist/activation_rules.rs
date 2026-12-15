//! The real signed Cell, Rule queue, operator review and schedule cursor.
use super::*;
use engine::actions::Action;
use nucleus::karma::rule_field::RuleFieldInput;

#[path = "../../../engine/tests/support/karma.rs"]
mod fixture;

async fn record(engine: &Engine, slug: &str) -> String {
    engine
        .act(
            Action::CreateRecord {
                slug: Some(slug.to_owned()),
                kind: nucleus::RecordKind::Plain,
                head: slug.to_owned(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn rule(engine: &Engine, prior: Option<&str>, source: &str, action: &str) -> String {
    let expected_revision = match prior {
        Some(uid) => Some(
            store::recurrence::get(&engine.store.pool, uid)
                .await
                .unwrap()
                .unwrap()
                .revision,
        ),
        None => None,
    };
    engine
        .act(
            Action::SaveKarmaRule {
                identity: None,
                rule: prior.map(str::to_owned),
                expected_revision,
                fields: [source, ">=2", action].map(|source| RuleFieldInput::Text {
                    source: source.into(),
                }),
                request_id: nucleus::new_uid("request"),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn trigger(engine: &Engine, input: &str) -> String {
    engine.append_user(input, 2.).await.unwrap();
    let receipts = engine.run_due_effects().await.unwrap();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert!(receipts[0].ok, "{}", receipts[0].result);
    receipts[0].result.clone()
}

#[tokio::test]
async fn a_reviewed_start_owns_bounded_ticks_until_rule_revision_or_stop() {
    let engine = Arc::new(fixture::engine().await);
    let cell = store::cells::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let host = super::super::prepare(&engine, cell.uid, root.path().to_owned()).unwrap();
    let ctx = host.context(&engine, None).unwrap();
    let enter = record(&engine, "arrival").await;
    let leave = record(&engine, "departure").await;
    record(&engine, "clock").await;
    let start = rule(&engine, None, "@arrival", "@clock = 0").await;
    let stop = rule(&engine, None, "@departure", "@clock = 0").await;
    let draft = serde_json::from_value(json!({
        "name":"Clock","runtime":"rule","budget_ms":30000,"reads":{},
        "karma":[start,stop],"result":{"read":"/event/index"},
        "wake":{"period_ms":1000,"limit":2,"on_start":true}
    }))
    .unwrap();
    let saved = ctx.install(draft, None).await.unwrap();
    let id: Revision = serde_json::from_value(saved["binding"].clone()).unwrap();
    ctx.change(id.clone(), Change::Enable).await.unwrap();
    assert!(read(root.path()).unwrap().is_empty());
    for (uid, source, operation, review) in [
        (&start, "@arrival", "start", true),
        (&stop, "@departure", "stop", false),
    ] {
        let activation = json!({"uid":id.uid,"revision":id.revision,"operation":operation,
            "budget_ms":30000,"review":review});
        rule(
            &engine,
            Some(uid),
            source,
            &format!("@clock: geist({activation})"),
        )
        .await;
    }
    let start_ticket = trigger(&engine, &enter).await;
    assert!(read(root.path()).unwrap().is_empty());
    ctx.review(id.clone(), start_ticket.clone(), true)
        .await
        .unwrap();
    assert!(
        ctx.review(id.clone(), start_ticket.clone(), true)
            .await
            .is_err()
    );
    let path = ctx.store.schedule(&id.uid);
    let mut tick = read(root.path()).unwrap().into_values().next().unwrap();
    tick.next = 0;
    archive::write(&path, &tick).unwrap();
    host.run_schedule(&engine, &tick, &ReadBatch::default())
        .await
        .unwrap();
    let mut next: Scheduled = archive::load(&path).unwrap().unwrap();
    assert_eq!(next.consumed, 1, "{:?}", next.error);
    let key = format!("wake:{}:0", tick.epoch);
    assert_eq!(
        ctx.store.trace(&id, &key).unwrap().unwrap().decision.result,
        0
    );
    rule(&engine, Some(&start), "@arrival", "@clock = 0").await;
    next.next = 0;
    archive::write(&path, &next).unwrap();
    host.run_schedule(&engine, &next, &ReadBatch::default())
        .await
        .unwrap();
    let held: Scheduled = archive::load(&path).unwrap().unwrap();
    assert!(held.error.is_some());
    assert_eq!(held.consumed, 1);
    assert!(
        ctx.store
            .trace(&id, &format!("wake:{}:1", tick.epoch))
            .unwrap()
            .is_none()
    );
    let stop_ticket = trigger(&engine, &leave).await;
    assert!(read(root.path()).unwrap().is_empty());
    let head = ctx.store.get(&id).unwrap();
    assert_eq!(head.status, Status::Enabled);
    assert!(head.started_by.is_none());
    assert!(ctx.activity(&head).unwrap().is_null());
    for ticket in [start_ticket, stop_ticket] {
        let replay = ctx.replay(&id, &ticket).unwrap();
        assert_eq!(replay["matches"], true);
        assert_eq!(replay["external_calls"], 0);
    }
    let local = ctx
        .invoke(id.clone(), "manual".into(), json!({"index":7}), false, None)
        .await
        .unwrap();
    assert_eq!(local.decision.result, 7);
    ctx.change(id.clone(), Change::Pause).await.unwrap();
    ctx.change(id, Change::Resume).await.unwrap();
    assert!(read(root.path()).unwrap().is_empty());
}
