// non-lean-yet

#![cfg(test)]

use chrono::{DateTime, Utc};
use engine::Engine;
use engine::actions::Action;
use nucleus::karma::{Cadence, Consequence};
use nucleus::{Cause, NewFact, PromiseState, RecordKind};

mod support;
use store::records::NewRecord;
use store::senses::RemoteOpenRow;

async fn engine() -> Engine {
    let engine = Engine::open_memory().await.expect("engine opens");
    store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: Some("me"),
            kind: nucleus::RecordKind::Person,
            head: "me",
            body: "",
            quantity: store::exact::one(),
        },
    )
    .await
    .expect("a local Person");
    engine
}

async fn plain(e: &Engine, slug: &str, quantity: f64) -> String {
    store::records::create(
        &e.store.pool,
        NewRecord {
            slug: Some(slug),
            kind: RecordKind::Plain,
            head: slug,
            body: "",
            quantity: store::exact::from_f64(quantity),
        },
    )
    .await
    .expect("record")
    .uid
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn remote(promise_uid: &str, concept: Option<&str>, delta: f64, proximity: u32) -> RemoteOpenRow {
    RemoteOpenRow {
        promise_uid: promise_uid.into(),
        organ: "organ.bakery".into(),
        proximity,
        concept: concept.map(String::from),
        unit: None,
        delta,
        window_start: None,
        window_end: None,
        confidence: 0.8,
    }
}

#[tokio::test]
async fn demand_token_samples_the_hourly_histogram() {
    let e = engine().await;
    let food = store::concepts::create(&e.store.pool, "food", &[])
        .await
        .unwrap();
    let apples = plain(&e, "apples.stock", 0.0).await;
    store::assertions::set_identity(&e.store.pool, &apples, Some(&food), None)
        .await
        .unwrap();
    plain(&e, "mirror", 0.0).await;

    for (i, hour) in [(1, 8), (2, 8), (3, 8), (4, 20)] {
        e.append(
            NewFact::quantity_f64(apples.clone(), 1.0, Cause::user_edit()),
            at(&format!("2026-07-0{i}T{hour:02}:15:00Z")),
        )
        .await
        .unwrap();
    }

    support::declare_rule(
        &e,
        "@mirror",
        Cadence::every_days(1),
        "2026-01-01T00:00:00Z",
        Some("demand(@food) * (@apples.stock >= 0)"),
        Some("always"),
        Some("value"),
        vec![Consequence::CaptureEntry {
            amount: nucleus::DecimalValue::parse_inferred("0").unwrap(),
            concept: None,
        }],
    )
    .await;

    e.append(
        NewFact::quantity_f64(apples.clone(), 1.0, Cause::user_edit()),
        at("2026-07-05T08:30:00Z"),
    )
    .await
    .unwrap();
    // The rule's CaptureEntry is a queued effect (92818ae67), and since adf9d2e31
    // the heartbeat no longer runs effects, so run them here.
    let outcomes = e.run_due_effects().await.unwrap();
    assert!(outcomes.iter().all(|outcome| outcome.ok), "{outcomes:?}");
    let mirror = store::records::resolve(&e.store.pool, "mirror")
        .await
        .unwrap()
        .unwrap()
        .uid;
    let value = store::records::quantity(&e.store.pool, &mirror)
        .await
        .unwrap()
        .unwrap()
        .to_f64();
    assert!(
        (value - 4.0 / 5.0).abs() < 1e-9,
        "4 of 5 facts in the 08 hour, got {value}"
    );
}

#[tokio::test]
async fn senses_heartbeat_arm_drafts_decisions_once() {
    let e = engine().await;
    let food = store::concepts::create(&e.store.pool, "food", &[])
        .await
        .unwrap();
    let apples = plain(&e, "apples.stock", -3.0).await;
    store::assertions::set_identity(&e.store.pool, &apples, Some(&food), None)
        .await
        .unwrap();

    let local = store::misc::insert_promise(
        &e.store.pool,
        store::misc::NewPromise {
            record_uid: Some(apples.clone()),
            delta: -3.0,
            party_uid: Some("me".to_string()),
            state: Some(PromiseState::Open),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    store::senses::upsert_remote_open(&e.store.pool, &remote("p_R1", Some(&food), 5.0, 1))
        .await
        .unwrap();
    store::senses::upsert_remote_open(&e.store.pool, &remote("p_FAR", Some(&food), 5.0, 9))
        .await
        .unwrap();

    let rule = e
        .act(
            Action::CreateMatchRule {
                slug: "senses.food-nearby".into(),
                head: "Food nearby".into(),
                watch_concept: Some("food".into()),
                max_proximity: 1,
                min_confidence: 0.5,
                auto: "draft_only".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();

    let created = e.senses_pass().await.unwrap();
    assert_eq!(
        created.len(),
        1,
        "one draft: the far organ is ceilinged out"
    );

    let decisions = store::misc::open_decisions(&e.store.pool).await.unwrap();
    let drafts: Vec<_> = decisions
        .iter()
        .filter(|(_, kind, _)| kind == "draft")
        .collect();
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].2.contains("organ.bakery"));

    let again = e.senses_pass().await.unwrap();
    assert!(again.is_empty());

    let more = e.heartbeat(at("2026-07-11T12:00:00Z")).await.unwrap();
    let _ = more;
    assert_eq!(
        store::misc::open_decisions(&e.store.pool)
            .await
            .unwrap()
            .iter()
            .filter(|(_, kind, _)| kind == "draft")
            .count(),
        1
    );

    e.act(Action::Deactivate { target: rule }, None)
        .await
        .unwrap();
    store::senses::upsert_remote_open(&e.store.pool, &remote("p_R2", Some(&food), 3.0, 1))
        .await
        .unwrap();
    assert!(e.senses_pass().await.unwrap().is_empty());
    let _ = local;
}
