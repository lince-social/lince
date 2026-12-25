use std::sync::Arc;

use engine::{
    Engine,
    pairing::EnrolmentInvite,
    roster::{CellEntry, ROOT_KEY_ID, full_capabilities},
    sync::Delivery,
    trust::Signer,
};

async fn local_cell(base_url: &str) -> (Engine, String) {
    let engine = Engine::open_memory().await.expect("engine opens");
    let organ = store::organs::ensure_local(&engine.store.pool, base_url)
        .await
        .expect("local organ")
        .uid;
    (engine, organ)
}

pub async fn cell(base_url: &str) -> (Engine, String) {
    let (engine, organ) = local_cell(base_url).await;
    engine
        .set_signer(Signer::generate(&organ, "k1"))
        .await
        .expect("signer");
    (engine, organ)
}

pub async fn shared_cell(base_url: &str) -> (Arc<Engine>, String) {
    let (engine, organ) = cell(base_url).await;
    (Arc::new(engine), organ)
}

pub fn loopback(wire: &engine::wire::Wire) -> iroh::EndpointAddr {
    let port = wire
        .endpoint()
        .bound_sockets()
        .into_iter()
        .next()
        .expect("endpoint is bound")
        .port();
    iroh::EndpointAddr::new(wire.node_id())
        .with_ip_addr((std::net::Ipv4Addr::LOCALHOST, port).into())
}

pub async fn pair(from: &Engine, from_organ: &str, to: &Engine, to_organ: &str) {
    let from_intro = from.introduction().await.unwrap();
    let to_intro = to.introduction().await.unwrap();
    to.adopt_introduction(&from_intro, 1).await.unwrap();
    from.adopt_introduction(&to_intro, 1).await.unwrap();
    store::organs::set_sync_policy(&from.store.pool, to_organ, true, true)
        .await
        .unwrap();
    store::organs::set_sync_policy(&to.store.pool, from_organ, true, true)
        .await
        .unwrap();
}

pub async fn deliver_to_sibling(from: &Engine, to: &Engine, organ: &str) {
    let (ops, _head) = from.ops_after(0, 1_000).await.unwrap();
    to.import_op_batch(&engine::sync::OpBatch {
        from_organ: organ.to_string(),
        ops,
    })
    .await
    .expect("import");
}

pub async fn wire_push(from: &Engine, to: &Engine) -> usize {
    from.drain_outbox(|_contact, root, batch| async move {
        match root {
            Some(root) => to.import_grant_batch(&root, &batch).await,
            None => to.import_op_batch(&batch).await,
        }
        .map_or_else(|e| Delivery::Failed(e.to_string()), |_| Delivery::Sent)
    })
    .await
    .expect("drain")
}

pub async fn enrol(
    source: &Engine,
    others: &[&Engine],
    writable: bool,
) -> (String, Signer, Signer) {
    let organ = store::organs::local(&source.store.pool)
        .await
        .unwrap()
        .unwrap()
        .uid;
    let root = Signer::generate(&organ, ROOT_KEY_ID);
    let mut members = Vec::new();
    let mut keys = Vec::new();
    for (index, node) in std::iter::once(source)
        .chain(others.iter().copied())
        .enumerate()
    {
        let cell = store::cells::local(&node.store.pool)
            .await
            .unwrap()
            .unwrap();
        let key = node.operational_key_for(&organ).await.unwrap();
        let mut capabilities = full_capabilities();
        if !writable && index != 0 {
            capabilities.retain(|capability| capability != engine::roster::CAP_WRITE);
        }
        members.push(CellEntry {
            cell_uid: cell.uid,
            node_id: node_id(index),
            label: cell.label,
            operational_key: key.public_key_b64(),
            sealing_key: node.published_sealing_key().await.unwrap(),
            front_door: false,
            capabilities,
        });
        keys.push(key);
    }
    let signer = keys.remove(0);
    source.set_organ_signer(signer.clone()).await.unwrap();
    source.publish_root_key(&root).await.unwrap();
    let roster = source.publish_roster(&root, members).await.unwrap();
    let invite = EnrolmentInvite {
        node_id: node_id(0),
        organ_uid: organ.clone(),
        root_key: root.public_key_b64(),
        token: "joined-for-test".into(),
        addrs: Vec::new(),
    };
    for (node, key) in others.iter().zip(keys) {
        node.join_organ(&invite, &roster, key).await.unwrap();
    }
    (organ, signer, root)
}

pub fn secret(seed: u8) -> iroh::SecretKey {
    iroh::SecretKey::from_bytes(&[seed; 32])
}

fn node_id(index: usize) -> String {
    secret(u8::try_from(index).unwrap()).public().to_string()
}

pub async fn members() -> (Engine, Engine, String) {
    let (a, _) = local_cell("http://transfer.test").await;
    let (b, _) = local_cell("http://transfer.test").await;
    let (organ, _, _) = enrol(&a, &[&b], true).await;
    (a, b, organ)
}

pub async fn mailable(
    base_url: &str,
    keys: &tempfile::TempDir,
    node_id: &str,
) -> (Arc<Engine>, String, Signer) {
    let (engine, organ) = shared_cell(base_url).await;
    let keyring_dir = tempfile::tempdir_in(keys.path()).unwrap().keep();
    engine.set_root_key_path(keyring_dir.join("root.key"));
    let organ_signer = Signer::generate(&organ, "organ");
    engine
        .set_organ_signer(organ_signer.clone())
        .await
        .expect("organ signer");
    store::cells::set_config(
        &engine.store.pool,
        "lince.social",
        &serde_json::json!({"mailbox_copies":1}),
    )
    .await
    .expect("single-carrier policy");
    engine.set_sealing_keyring_path(keyring_dir.join("keyring.json"));
    let sealing = engine
        .published_sealing_key()
        .await
        .expect("keyring")
        .expect("a fresh keyring generates one");
    let cell_uid = store::cells::local(&engine.store.pool)
        .await
        .expect("cell")
        .expect("a local Cell")
        .uid;
    let root = Signer::load_or_create(&keyring_dir.join("root.key"), &organ, ROOT_KEY_ID)
        .expect("root key on disk");
    engine.publish_root_key(&root).await.expect("root key");
    engine
        .publish_roster(
            &root,
            vec![CellEntry {
                cell_uid,
                node_id: node_id.into(),
                label: "device".into(),
                operational_key: organ_signer.public_key_b64(),
                sealing_key: Some(sealing),
                front_door: false,
                capabilities: full_capabilities(),
            }],
        )
        .await
        .expect("roster");
    (engine, organ, root)
}

pub async fn introduce(a: &Engine, a_organ: &str, a_root: &Signer, b: &Engine) {
    engine::trust::adopt_key(&b.store, a_organ, ROOT_KEY_ID, &a_root.public_key_b64())
        .await
        .expect("pairing");
    let roster = a.roster_of(a_organ).await.expect("roster").expect("signed");
    assert_eq!(
        b.adopt_roster(&roster).await.expect("adopt"),
        engine::roster::RosterOutcome::Accepted
    );
}

pub async fn plain(e: &Engine, slug: &str, head: &str, body: &str) -> String {
    store::records::create(
        &e.store.pool,
        store::records::NewRecord {
            slug: Some(slug),
            kind: nucleus::RecordKind::Plain,
            head,
            body,
            quantity: store::exact::zero(),
        },
    )
    .await
    .map(|r| r.uid)
    .expect("record")
}
