#![cfg(test)]

#[path = "../../store/tests/support/karma.rs"]
mod definitions;
pub mod network;
mod support;

use std::collections::BTreeSet;

use definitions::*;
use network::{cell, deliver_to_sibling, members, pair, wire_push};
use nucleus::karma::FrequencyCadenceAst;

#[tokio::test]
async fn a_rule_authored_on_one_cell_becomes_runnable_on_another() {
    let (a, b, organ) = members().await;

    let frequency = active_frequency(&a.store, instant()).await;
    let program = active_program(
        &a.store,
        "run.matching",
        &frequency.record_uid,
        "one",
        instant(),
    )
    .await;
    store::karma::sync::publish_frequency(&a.store.pool, &frequency.record_uid)
        .await
        .unwrap();
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();

    deliver_to_sibling(&a, &b, &organ).await;

    assert!(
        store::records::get_extension(
            &b.store.pool,
            &program.record_uid,
            store::karma::sync::NAMESPACE,
        )
        .await
        .unwrap()
        .is_some(),
        "precondition: the published definition reached the other Cell at all"
    );
    let landed = store::karma::programs::get_handle(&b.store.pool, &program.record_uid)
        .await
        .unwrap()
        .expect("the Program must exist on the receiving Cell");
    assert_eq!(
        landed.active_revision_hash, program.active_revision_hash,
        "the receiving Cell must run the same revision, byte for byte"
    );
    let revision = store::karma::programs::get_revision(
        &b.store.pool,
        landed.active_revision_hash.as_ref().unwrap(),
    )
    .await
    .unwrap()
    .expect("the definition itself must have arrived, not only the handle");
    assert_eq!(revision.program.slug.as_str(), "run.matching");

    let frequency_landed =
        store::karma::frequencies::get_handle(&b.store.pool, &frequency.record_uid)
            .await
            .unwrap()
            .expect("the Frequency must arrive too, or the Program has nothing to schedule it");
    assert_eq!(
        frequency_landed.active_activation_hash, frequency.active_activation_hash,
        "the activation epoch is what drives the schedule; the same one must be in force"
    );
}

#[tokio::test]
async fn a_contacts_feed_never_carries_a_rule_definition() {
    let (a, a_organ) = cell("http://cell.test").await;
    let (b, b_organ) = cell("http://cell.test").await;
    pair(&a, &a_organ, &b, &b_organ).await;

    let frequency = active_frequency(&a.store, instant()).await;
    let program = active_program(
        &a.store,
        "run.matching",
        &frequency.record_uid,
        "one",
        instant(),
    )
    .await;
    store::karma::sync::publish_frequency(&a.store.pool, &frequency.record_uid)
        .await
        .unwrap();
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();

    wire_push(&a, &b).await;

    assert!(
        store::records::get_extension(
            &b.store.pool,
            &program.record_uid,
            store::karma::sync::NAMESPACE,
        )
        .await
        .unwrap()
        .is_none(),
        "a contact must not receive the text of a rule at all"
    );
}

#[tokio::test]
async fn a_rule_arriving_from_a_contact_is_stored_but_never_becomes_runnable() {
    let (a, a_organ) = cell("http://cell.test").await;
    let (b, b_organ) = cell("http://cell.test").await;
    pair(&a, &a_organ, &b, &b_organ).await;

    let frequency = active_frequency(&a.store, instant()).await;
    let program = active_program(
        &a.store,
        "run.matching",
        &frequency.record_uid,
        "one",
        instant(),
    )
    .await;
    store::karma::sync::publish_frequency(&a.store.pool, &frequency.record_uid)
        .await
        .unwrap();
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();

    let (ops, _head) = a.ops_after(0, 1_000).await.unwrap();
    b.import_op_batch(&engine::sync::OpBatch {
        from_organ: a_organ,
        ops,
    })
    .await
    .unwrap();

    assert!(
        store::records::get_extension(
            &b.store.pool,
            &program.record_uid,
            store::karma::sync::NAMESPACE,
        )
        .await
        .unwrap()
        .is_some(),
        "precondition: it did arrive, so the assertions below are about the gate"
    );
    assert!(
        store::karma::programs::get_handle(&b.store.pool, &program.record_uid)
            .await
            .unwrap()
            .is_none(),
        "a contact's Program must never become a runnable handle"
    );
    assert!(
        store::karma::frequencies::get_handle(&b.store.pool, &frequency.record_uid)
            .await
            .unwrap()
            .is_none(),
        "nor its Frequency, or the schedule would exist waiting for a Program"
    );
}

#[tokio::test]
async fn pausing_a_rule_stops_it_on_the_other_cell_too() {
    let (a, b, organ) = members().await;

    let frequency = active_frequency(&a.store, instant()).await;
    let program = active_program(
        &a.store,
        "run.matching",
        &frequency.record_uid,
        "one",
        instant(),
    )
    .await;
    store::karma::sync::publish_frequency(&a.store.pool, &frequency.record_uid)
        .await
        .unwrap();
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();
    deliver_to_sibling(&a, &b, &organ).await;
    assert!(
        store::karma::programs::get_handle(&b.store.pool, &program.record_uid)
            .await
            .unwrap()
            .and_then(|handle| handle.active_revision_hash)
            .is_some(),
        "precondition: it is running there before the pause"
    );

    store::karma::programs::pause(
        &a.store.pool,
        store::karma::programs::PauseProgramInput {
            request_id: "pause-one".into(),
            program_uid: program.record_uid.clone(),
            expected_handle_revision: program.handle_revision,
            actor_person_uid: None,
        },
        instant(),
        |_| None,
    )
    .await
    .unwrap();
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();
    deliver_to_sibling(&a, &b, &organ).await;

    let after = store::karma::programs::get_handle(&b.store.pool, &program.record_uid)
        .await
        .unwrap()
        .expect("the handle stays, paused");
    assert_eq!(
        after.active_revision_hash, None,
        "a pause must cross, or the other Cell keeps running a rule you switched off"
    );
}

#[tokio::test]
async fn a_definition_whose_hash_does_not_match_its_content_is_refused() {
    let (a, b, organ) = members().await;

    let frequency = active_frequency(&a.store, instant()).await;
    let program = active_program(
        &a.store,
        "run.matching",
        &frequency.record_uid,
        "one",
        instant(),
    )
    .await;
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();
    let mut fds = store::records::get_extension(
        &a.store.pool,
        &program.record_uid,
        store::karma::sync::NAMESPACE,
    )
    .await
    .unwrap()
    .unwrap();
    fds["program"]["hash"] = serde_json::json!(format!("sha256:{}", "a".repeat(64)));
    store::records::set_extension(
        &a.store.pool,
        &program.record_uid,
        store::karma::sync::NAMESPACE,
        &fds,
    )
    .await
    .unwrap();

    deliver_to_sibling(&a, &b, &organ).await;

    assert!(
        store::karma::programs::get_handle(&b.store.pool, &program.record_uid)
            .await
            .unwrap()
            .is_none(),
        "a hash that does not address its content must not become a runnable rule"
    );
}

#[tokio::test]
async fn a_slug_already_taken_costs_the_name_and_not_the_rule() {
    let (a, b, organ) = members().await;

    let frequency = active_frequency(&a.store, instant()).await;
    let program = active_program(
        &a.store,
        "run.matching",
        &frequency.record_uid,
        "one",
        instant(),
    )
    .await;
    store::karma::sync::publish_frequency(&a.store.pool, &frequency.record_uid)
        .await
        .unwrap();
    store::karma::sync::publish_program(&a.store.pool, &program.record_uid)
        .await
        .unwrap();

    store::sqlx::query(
        "INSERT INTO record (uid, slug, kind, head, body, quantity_mantissa, quantity_scale,
                             organ_uid, created_at, updated_at)
         VALUES ('r_01ARZ3NDEKTSV4RRFFQ69G5FAX', 'run.matching', 'thing', 'squatter', '',
                 '1', 0, ?, '2026-08-15T00:00:00Z', '2026-08-15T00:00:00Z')",
    )
    .bind(&organ)
    .execute(&b.store.pool)
    .await
    .unwrap();

    deliver_to_sibling(&a, &b, &organ).await;

    let landed = store::karma::programs::get_handle(&b.store.pool, &program.record_uid)
        .await
        .unwrap()
        .expect("the rule must arrive and be runnable even with its name taken");
    assert_eq!(landed.active_revision_hash, program.active_revision_hash);
    assert_ne!(
        landed.slug, "run.matching",
        "the arriving rule gives up the contested name rather than the run"
    );
    assert!(
        landed.slug.starts_with("run.matching-"),
        "and the name it takes instead is still recognisably the same rule, got {:?}",
        landed.slug
    );
}

#[tokio::test]
async fn only_the_designated_cell_proposes_an_action_each_day_through_a_one_way_partition() {
    let server = support::engine().await;
    let laptop = support::engine().await;
    let phone = support::engine().await;
    let (organ, _, _) = network::enrol(&server, &[&laptop, &phone], true).await;
    let executor = store::cells::local(&server.store.pool)
        .await
        .unwrap()
        .unwrap()
        .uid;
    let start = instant() - chrono::TimeDelta::minutes(1);
    let mut daily = frequency();
    daily.parameters.clear();
    daily.cadence = FrequencyCadenceAst::Elapsed {
        interval: duration(86_400_000),
        anchor: timestamp(),
    };
    daily.timer.required_resolution = duration(1_000);
    daily.timer.max_lateness = duration(60_000);
    let frequency = active_frequency_definition(&server.store, daily, start).await;
    let program = active_program_definition(
        &server.store,
        candidate_program(&frequency.record_uid),
        "daily",
        start,
    )
    .await;
    store::karma::sync::publish_frequency(&server.store.pool, &frequency.record_uid)
        .await
        .unwrap();
    store::karma::sync::publish_program(&server.store.pool, &program.record_uid)
        .await
        .unwrap();
    store::executor::designate(&server.store.pool, &program.record_uid, Some(&executor))
        .await
        .unwrap();
    for peer in [&laptop, &phone] {
        deliver_to_sibling(&server, peer, &organ).await;
        let synced = store::karma::programs::get_handle(&peer.store.pool, &program.record_uid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(synced.active_revision_hash, program.active_revision_hash);
        assert_eq!(
            store::executor::designated(&peer.store.pool, &program.record_uid)
                .await
                .unwrap(),
            Some(executor.clone())
        );
    }
    for node in [&server, &laptop, &phone] {
        assert!(node.karma_device_execution().await.unwrap().executing);
    }
    let first = server.step_karma_time(start, 64).await.unwrap().next_at_ms;
    assert_eq!(
        first,
        Some(instant().timestamp_millis()),
        "{:?}",
        store::karma::schedules::list_cursors(&server.store.pool)
            .await
            .unwrap()
    );
    let checkpoint = support::plain(&laptop, "laptop.checkpoint", 0.0).await;
    let unseen = support::plain(&server, "server.checkpoint", 0.0).await;
    for day in 0..60 {
        let due = instant() + chrono::TimeDelta::days(day);
        if day % 10 == 0 {
            laptop.append_user(&checkpoint, 1.0).await.unwrap();
            deliver_to_sibling(&laptop, &server, &organ).await;
            deliver_to_sibling(&server, &phone, &organ).await;
        }
        for (node, expected) in [(&laptop, 0), (&phone, 0), (&server, day + 1)] {
            let step = node.step_karma_time(due, 64).await.unwrap();
            assert_eq!(
                step.processed,
                u64::from(expected > 0),
                "day {day}, next {:?}",
                step.next_at_ms
            );
            let count: i64 = store::sqlx::query_scalar("SELECT COUNT(*) FROM karma_candidate")
                .fetch_one(&node.store.pool)
                .await
                .unwrap();
            assert_eq!(
                count,
                expected,
                "day {day}, runs {:?}",
                store::karma::runs::list_runs(&node.store.pool)
                    .await
                    .unwrap()
            );
        }
    }
    assert_eq!(
        store::records::quantity(&server.store.pool, &checkpoint)
            .await
            .unwrap()
            .unwrap()
            .to_f64(),
        6.0
    );
    assert!(
        store::records::get(&laptop.store.pool, &unseen)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store::records::get(&phone.store.pool, &unseen)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        store::karma::candidates::list(&server.store.pool)
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.proposal.source_run_hash)
            .collect::<BTreeSet<_>>()
            .len(),
        60
    );
}
