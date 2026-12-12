//! The inspector's own replica over two authenticated local iroh endpoints.
//! Keep the document clock deterministic and the transport real.
use super::*;
use engine::wire::{IncomingDocument, Reach, node_secret};
use lince_journal::model::{
    Edit, ModelStore,
    share::{Host, Policy, Principal},
};
use lince_scene::doc;
use std::net::{Ipv4Addr, SocketAddr};

async fn endpoint(key: &Path) -> Wire {
    Wire::bind_with_discovery(
        Arc::new(engine::Engine::open_memory().await.unwrap()),
        node_secret(key).unwrap(),
        Reach::Local,
        None,
        false,
    )
    .await
    .unwrap()
}

// Drive the host side of the stream with the real journal. Keep the same
// visitor identity across the two authenticated connections.
async fn join(
    listener: &mut mpsc::Receiver<IncomingDocument>,
    host: &mut Host,
    visitor: &Principal,
    client: &Wire,
    replica: &mut Replica,
    pass: Option<Token>,
) -> IncomingDocument {
    let joining = replica.connect(client, pass);
    tokio::pin!(joining);
    let incoming = tokio::select! {
        request = listener.recv() => request.expect("document listener"),
        result = &mut joining => panic!("join ended before admission: {result:?}"),
    };
    assert_eq!(incoming.0.remote_id(), client.node_id());
    loop {
        tokio::select! {
            result = &mut joining => {
                result.unwrap();
                return incoming;
            }
            pair = incoming.0.accept_bi() => {
                let (mut out, mut input) = pair.unwrap();
                let bytes = input.read_to_end(256 << 10).await.unwrap();
                assert_eq!(bytes[0], 1, "restricted visitor");
                let answer = host.serve(visitor, &bytes[1..], 1000);
                out.write_all(&answer).await.unwrap();
                out.finish().unwrap();
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn visitor_presence_and_ten_edit_reconnect_over_iroh() {
    let scratch = tempfile::tempdir().unwrap();
    let server = Arc::new(endpoint(&scratch.path().join("host.key")).await);
    let client = endpoint(&scratch.path().join("visitor.key")).await;
    assert_ne!(server.node_id(), client.node_id());
    let port = server
        .endpoint()
        .bound_sockets()
        .into_iter()
        .find(|a| a.is_ipv4())
        .unwrap()
        .port();
    let address =
        PeerAddr::new(server.node_id()).with_ip_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
    let mut listener = server.listen_documents().unwrap();
    let service = server.clone();
    let serving = tokio::spawn(async move { service.serve().await });

    let store =
        ModelStore::create_dir(&scratch.path().join("model"), doc::grid(10_000, 100)).unwrap();
    let mut host = Host::new(store, Policy::default());
    host.set_visitors(true);
    let visitor = Principal::Visitor(Pid::generate());
    let pass = host
        .invite(Role::Visitor, None, 1000, 3_600_000, 1)
        .unwrap();
    let mut replica = Replica {
        address,
        visitor: true,
        peer: Peer::new(Interest::all()),
        session: None,
        pointers: Pointers::default(),
        bytes: 0,
    };
    let incoming = join(
        &mut listener,
        &mut host,
        &visitor,
        &client,
        &mut replica,
        Some(pass),
    )
    .await;
    let full = replica.bytes;
    assert_eq!(replica.peer.role(), Some(Role::Visitor));
    assert_eq!(replica.peer.document().unwrap().placements.len(), 10_000);

    // Suppress every hundredth update before transmission. The next one must
    // still be accepted and expiry must not require a goodbye packet.
    let session = replica.peer.session().unwrap();
    let seen = host.store().seen();
    let mut publisher = Publisher::new();
    let mut delivered = 0;
    for i in 1..=201u64 {
        let now = 10_000 + i * 20;
        let cursor = Presence::cursor(None, [i as f64 * 0.02, 0., 0.]).unwrap();
        let packet = publisher.publish(cursor, now).expect("new cursor");
        assert!(packet.len() < MAX_DATAGRAM);
        if i.is_multiple_of(100) {
            continue;
        }
        replica
            .session
            .as_ref()
            .unwrap()
            .send_datagram(packet.into())
            .unwrap();
        let bytes = timeout(DIAL_TIMEOUT, incoming.0.read_datagram())
            .await
            .unwrap()
            .unwrap();
        assert!(host.datagram(&visitor, session, &bytes, now));
        delivered += 1;
    }
    assert_eq!(delivered, 199);
    assert_eq!(host.relay().sharing(), 1);
    replica.disconnect();
    drop(incoming);
    assert_eq!(host.expire(14_020 + 4000), 1);
    assert_eq!(host.relay().sharing(), 0);
    assert_eq!(host.store().seen(), seen);
    assert!(host.close(session));

    for i in 0..10 {
        let doc = host.store().document();
        let slot = *doc.placements.keys().nth(i * 997).unwrap();
        let op = crate::scene_doc::invite::step(doc, slot, 10).unwrap();
        host.accept_local(&Edit {
            actor: None,
            request: format!("offline-{i}").into(),
            ops: vec![op],
        })
        .unwrap();
    }
    let before = replica.peer.received();
    let incoming = join(
        &mut listener,
        &mut host,
        &visitor,
        &client,
        &mut replica,
        None,
    )
    .await;
    let after = replica.peer.received();
    assert_eq!(after.ops - before.ops, 10);
    assert_eq!(after.chunks, before.chunks);
    assert_eq!(
        replica.peer.revision(),
        Some(host.projection(Role::Visitor))
    );
    let delta = replica.bytes;
    eprintln!("iroh visitor: {full} bytes initially, {delta} bytes after ten edits");
    assert!(delta < 6 * 1024 && delta * 50 < full);
    let ask = replica.peer.sync().unwrap();
    host.set_visitors(false);
    let latest = host.store().seen();
    let refused = host.serve(&visitor, &ask, 20_000);
    assert!(replica.peer.receive(&refused).is_err());
    assert_eq!(host.store().seen(), latest);

    replica.disconnect();
    drop(incoming);
    serving.abort();
    client.shutdown().await;
    server.shutdown().await;
}
