pub mod network;

use network::{introduce, loopback, mailable, secret, shared_cell as cell};
use std::sync::Arc;

use engine::Engine;
use engine::wire::{Reach, Wire};

struct Scene {
    _keys: tempfile::TempDir,
    sender: Arc<Engine>,
    sender_wire: Wire,
    carrier: Arc<Engine>,
    recipient_organ: String,
}

async fn scene(mode: &str, seed: u8) -> Scene {
    let keys = tempfile::tempdir().unwrap();

    let (carrier, _carrier_organ) = cell("http://carrier.test").await;
    let carrier_wire =
        Wire::bind_with_discovery(carrier.clone(), secret(seed), Reach::Local, None, false)
            .await
            .expect("carrier binds");
    let carrier_node = carrier_wire.node_id().to_string();

    let (sender, sender_organ, sender_root) =
        mailable("http://sender.test", &keys, "node-sender").await;
    let sender_wire =
        Wire::bind_with_discovery(sender.clone(), secret(seed + 1), Reach::Local, None, false)
            .await
            .expect("sender binds");
    sender_wire.remember_addr(loopback(&carrier_wire));
    tokio::spawn(async move { carrier_wire.serve().await });

    let (recipient_engine, recipient_organ, recipient_root) = mailable(
        "http://recipient.test",
        &keys,
        "node-recipient-that-never-answers",
    )
    .await;

    introduce(
        &recipient_engine,
        &recipient_organ,
        &recipient_root,
        &sender,
    )
    .await;
    introduce(&sender, &sender_organ, &sender_root, &recipient_engine).await;

    store::mailbox::register(
        &carrier.store.pool,
        &recipient_organ,
        &recipient_root.public_key_b64(),
        "the institute",
        engine::mailbox::DEFAULT_QUOTA_BYTES,
    )
    .await
    .expect("register");

    let published = recipient_engine
        .set_pickup_points(
            &recipient_root,
            vec![engine::roster::PickupPoint {
                organ_uid: "carrier-organ".into(),
                node_id: carrier_node,
                label: "the institute VPS".into(),
            }],
        )
        .await
        .expect("publish pickup");
    assert_eq!(
        sender.adopt_roster(&published).await.expect("adopt"),
        engine::roster::RosterOutcome::Accepted
    );

    store::organs::add_contact(
        &sender.store.pool,
        &recipient_organ,
        None,
        "them",
        "http://recipient.test",
        1,
    )
    .await
    .expect("contact");
    store::organs::set_trust(&sender.store.pool, &recipient_organ, "known")
        .await
        .expect("trust");
    store::organs::set_sync_policy(&sender.store.pool, &recipient_organ, true, false)
        .await
        .expect("policy");
    store::organs::set_mode(&sender.store.pool, &recipient_organ, mode)
        .await
        .expect("mode");

    network::plain(&sender, "a-thing", "a thing", "").await;

    assert!(
        !store::sync_ops::outbox_due(&sender.store.pool)
            .await
            .expect("outbox")
            .is_empty(),
        "the write queued something to deliver"
    );

    Scene {
        _keys: keys,
        sender,
        sender_wire,
        carrier,
        recipient_organ,
    }
}

async fn dial_was_attempted(engine: &Engine, organ: &str) -> bool {
    store::organs::contact(&engine.store.pool, organ)
        .await
        .expect("contact")
        .expect("a row")
        .unreachable_since
        .is_some()
}

async fn held_by_carrier(carrier: &Engine, organ: &str) -> usize {
    store::mailbox::for_recipient(&carrier.store.pool, organ, 10)
        .await
        .expect("held")
        .len()
}

#[tokio::test]
async fn a_mailbox_contact_is_mailed_without_a_dial_attempt() {
    let scene = scene("mailbox", 71).await;

    scene.sender_wire.push_outbox().await.expect("drain");

    assert!(
        !dial_was_attempted(&scene.sender, &scene.recipient_organ).await,
        "a mailbox contact must not be dialled: reach is consulted before the \
         dial, not only after it fails"
    );
    assert_eq!(
        held_by_carrier(&scene.carrier, &scene.recipient_organ).await,
        1,
        "the batch went straight to the pickup point"
    );
    assert!(
        store::sync_ops::outbox_due(&scene.sender.store.pool)
            .await
            .expect("outbox")
            .is_empty(),
        "a mailed batch leaves nothing queued"
    );
}

#[tokio::test]
async fn an_auto_contact_still_dials_first_and_waits_out_the_window() {
    let scene = scene("auto", 81).await;

    scene.sender_wire.push_outbox().await.expect("drain");

    assert!(
        dial_was_attempted(&scene.sender, &scene.recipient_organ).await,
        "auto is today's behaviour: dial, and only fall back once the retry \
         window has passed"
    );
    assert_eq!(
        held_by_carrier(&scene.carrier, &scene.recipient_organ).await,
        0,
        "the retry window has not passed, so nothing was left with anyone"
    );
}

async fn stopped_answering_long_ago(engine: &Engine, organ: &str) {
    let long_ago = chrono::Utc::now() - Wire::MAIL_AFTER - chrono::Duration::minutes(1);
    store::organs::backdate_unreachable(&engine.store.pool, organ, &long_ago.to_rfc3339())
        .await
        .expect("back-date");
}

#[tokio::test]
async fn a_direct_contact_never_falls_back_to_mail() {
    let scene = scene("direct", 91).await;
    stopped_answering_long_ago(&scene.sender, &scene.recipient_organ).await;

    scene.sender_wire.push_outbox().await.expect("drain");

    assert_eq!(
        held_by_carrier(&scene.carrier, &scene.recipient_organ).await,
        0,
        "direct means direct: a contact who asked never to be mailed is never \
         mailed, however long they stay unreachable"
    );
}

#[tokio::test]
async fn an_auto_contact_is_mailed_once_the_window_has_passed() {
    let scene = scene("auto", 101).await;
    stopped_answering_long_ago(&scene.sender, &scene.recipient_organ).await;

    scene.sender_wire.push_outbox().await.expect("drain");

    assert_eq!(
        held_by_carrier(&scene.carrier, &scene.recipient_organ).await,
        1,
        "the same back-dated state that leaves `direct` unmailed does mail \
         `auto` — which is what makes the direct case a real refusal rather \
         than a window that had not elapsed"
    );
}
