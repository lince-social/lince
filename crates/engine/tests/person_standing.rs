#![cfg(test)]

pub mod network;

use engine::Engine;
use engine::sync::Delivery;
use network::{cell, deliver_to_sibling, members, pair, wire_push};

async fn person(engine: &Engine, slug: &str) -> String {
    store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: Some(slug),
            kind: nucleus::RecordKind::Person,
            head: slug,
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .expect("person record")
    .uid
}

#[tokio::test]
async fn deactivating_someone_reaches_this_organs_other_cell() {
    let (a, b, organ) = members().await;

    let uid = person(&a, "maria").await;
    deliver_to_sibling(&a, &b, &organ).await;
    assert!(
        store::people::is_active(&b.store.pool, &uid).await.unwrap(),
        "precondition: she can act on both Cells to begin with"
    );

    store::people::deactivate(
        &a.store.pool,
        &uid,
        "2026-08-15T12:00:00Z",
        Some("moved out"),
    )
    .await
    .unwrap();
    deliver_to_sibling(&a, &b, &organ).await;

    assert!(
        !store::people::is_active(&b.store.pool, &uid).await.unwrap(),
        "the other Cell must stop accepting her too"
    );
    assert_eq!(
        store::people::standing(&b.store.pool, &uid)
            .await
            .unwrap()
            .and_then(|standing| standing.at),
        Some("2026-08-15T12:00:00Z".to_string()),
    );
}

#[tokio::test]
async fn reactivating_reaches_the_other_cell_too() {
    let (a, b, organ) = members().await;

    let uid = person(&a, "joao").await;
    store::people::deactivate(&a.store.pool, &uid, "2026-08-15T12:00:00Z", None)
        .await
        .unwrap();
    deliver_to_sibling(&a, &b, &organ).await;
    assert!(!store::people::is_active(&b.store.pool, &uid).await.unwrap());

    store::people::reactivate(&a.store.pool, &uid)
        .await
        .unwrap();
    deliver_to_sibling(&a, &b, &organ).await;

    assert!(
        store::people::is_active(&b.store.pool, &uid).await.unwrap(),
        "the other Cell must let him back in"
    );
}

#[tokio::test]
async fn a_contacts_feed_never_carries_a_persons_standing() {
    let (a, organ) = cell("http://cell.test").await;
    let (b, b_organ) = cell("http://cell.test").await;
    pair(&a, &organ, &b, &b_organ).await;

    let uid = person(&a, "maria").await;
    store::people::deactivate(
        &a.store.pool,
        &uid,
        "2026-08-15T12:00:00Z",
        Some("moved out"),
    )
    .await
    .unwrap();

    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let collector = std::sync::Arc::clone(&sent);
    a.drain_outbox(move |_contact, _root, batch| {
        let collector = std::sync::Arc::clone(&collector);
        async move {
            collector.lock().unwrap().extend(batch.ops.iter().cloned());
            Delivery::Sent
        }
    })
    .await
    .expect("drain");

    let sent = sent.lock().unwrap();
    assert!(
        sent.iter().any(|op| op.uid == uid),
        "precondition: the Person herself does travel, so the absence below is the filter"
    );
    assert!(
        !sent
            .iter()
            .any(|op| store::people::is_standing_field(&op.field)),
        "our membership admin is nobody else's business: {:?}",
        sent.iter().map(|op| &op.field).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn a_contact_cannot_deactivate_one_of_our_people() {
    let (a, organ) = cell("http://cell.test").await;
    let (b, b_organ) = cell("http://cell.test").await;
    pair(&a, &organ, &b, &b_organ).await;

    let uid = person(&a, "maria").await;
    wire_push(&a, &b).await;

    let hostile = engine::sync::OpBatch {
        from_organ: b_organ.clone(),
        ops: vec![engine::sync::WireOp {
            tbl: "record_extension".into(),
            uid: uid.clone(),
            field: format!(
                "{}.{}",
                store::people::NAMESPACE,
                store::people::STANDING_KEY
            ),
            kind: "set".into(),
            value: Some(
                serde_json::json!({ "active": false, "at": "2026-08-15T12:00:00Z" }).to_string(),
            ),
            hlc: nucleus::hlc::next(),
            actor_cell: format!("{b_organ}-cell"),
            organ_uid: b_organ.clone(),
            fact: None,
        }],
    };
    a.import_op_batch(&hostile).await.expect("import returns");

    assert!(
        store::people::is_active(&a.store.pool, &uid).await.unwrap(),
        "a contact must not be able to close an account in our Organ"
    );
    assert_eq!(
        store::records::get_extension(&a.store.pool, &uid, store::people::NAMESPACE)
            .await
            .unwrap(),
        None,
        "and it must not even land — refused, not stored-and-ignored"
    );
}
