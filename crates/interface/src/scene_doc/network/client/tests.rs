//! The inspector's own replica over authenticated local iroh endpoints.
//! Keep the document clock deterministic and the transport real.
use super::*;
use engine::wire::{IncomingDocument, Reach, node_secret};
use lince_journal::model::{
    Edit, ModelStore,
    share::{Host, Policy, Principal, Refused},
};
use lince_scene::doc::{self, Field};
use std::collections::BTreeSet;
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
    who: &Principal,
    client: &Wire,
    replica: &mut Replica,
    pass: Option<Token>,
) -> IncomingDocument {
    let kind = u8::from(replica.visitor);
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
                assert_eq!(bytes[0], kind);
                let answer = host.serve(who, &bytes[1..], 1000);
                out.write_all(&answer).await.unwrap();
                out.finish().unwrap();
            }
        }
    }
}

async fn request(
    incoming: &IncomingDocument,
    host: &mut Host,
    who: &Principal,
    replica: &mut Replica,
    ask: &[u8],
) -> Answer {
    let serve = async {
        let (mut out, mut input) = incoming.0.accept_bi().await.unwrap();
        let bytes = input.read_to_end(256 << 10).await.unwrap();
        assert_eq!(bytes[0], 0, "identified peer");
        let answer = host.serve(who, &bytes[1..], 18_020);
        out.write_all(&answer).await.unwrap();
        out.finish().unwrap();
    };
    let (reply, ()) = timeout(DIAL_TIMEOUT, async {
        tokio::join!(replica.ask(ask), serve)
    })
    .await
    .unwrap();
    decode(&reply.unwrap()).unwrap()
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

    let (mut model, ids) = doc::bracket_assembly();
    let grid = doc::grid(9_998, 100);
    model.definitions.extend(grid.definitions);
    model.placements.extend(grid.placements);
    let store = ModelStore::create_dir(&scratch.path().join("model"), model).unwrap();
    let mut host = Host::new(
        store,
        Policy {
            ceiling: Some(BTreeSet::from([ids.first])),
            ..Policy::default()
        },
    );
    let editor_wire = endpoint(&scratch.path().join("editor.key")).await;
    assert_ne!(editor_wire.node_id(), client.node_id());
    let actor = Pid::generate();
    let editor = Principal::Identified(actor);
    host.refresh_workspace_role(&editor, 1, Role::Editor)
        .unwrap();
    let ticket = host
        .invite(Role::Editor, Some(actor), 1000, 3_600_000, 1)
        .unwrap();
    let mut editing = Replica {
        address: address.clone(),
        visitor: false,
        peer: Peer::new(Interest::all()),
        session: None,
        pointers: Pointers::default(),
        bytes: 0,
    };
    let receiver = join(
        &mut listener,
        &mut host,
        &editor,
        &editor_wire,
        &mut editing,
        Some(ticket),
    )
    .await;
    assert_eq!(editing.peer.role(), Some(Role::Editor));
    let mut others = Others::new();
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
        let relayed = host.datagrams();
        assert_eq!(relayed.len(), 1);
        for (to, bytes) in relayed {
            assert_eq!(Some(to), editing.peer.session());
            assert!(bytes.len() < 64);
            receiver.0.send_datagram(bytes.into()).unwrap();
            let heard = timeout(
                DIAL_TIMEOUT,
                editing.session.as_ref().unwrap().read_datagram(),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(others.receive(&heard, now));
        }
        if i >= 15 {
            let positions = others.seen(now);
            assert_eq!(positions.len(), 1);
            let target = (now - 10_000 - 150) as f64 / 1000.;
            assert!((positions[0].metres[0] - target).abs() < 0.001);
        }
        delivered += 1;
    }
    assert_eq!(delivered, 199);
    assert_eq!(host.relay().sharing(), 1);
    replica.disconnect();
    drop(incoming);
    assert_eq!(host.expire(14_020 + 2999), 0);
    assert_eq!(others.expire(14_020 + 2999), 0);
    assert_eq!(host.expire(14_020 + 3000), 1);
    assert_eq!(others.expire(14_020 + 3000), 1);
    assert!(others.seen(14_020 + 4000).is_empty());
    assert_eq!(host.relay().sharing(), 0);
    assert_eq!(host.store().seen(), seen);
    assert!(host.close(session));

    for i in 0..10 {
        let doc = host.store().document();
        let slot = *doc
            .placements
            .keys()
            .filter(|&&slot| slot != ids.first && slot != ids.second)
            .nth(i * 997)
            .unwrap();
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
    // Deliver previously prepared streams after the policy changes, even though
    // the underlying connection is still authenticated and able to send.
    let edit = |slot, label| {
        let op = crate::scene_doc::invite::step(host.store().document(), slot, 50).unwrap();
        editing.peer.edit(label, vec![op]).unwrap()
    };
    let outside = edit(ids.second, "outside");
    let allowed = edit(ids.first, "allowed");
    let before = (host.store().seen(), host.store().revision());
    assert_eq!(
        request(&receiver, &mut host, &editor, &mut editing, &outside).await,
        Answer::Refused(Refused::NotAllowed(Field::Pose(ids.second)))
    );
    assert_eq!((host.store().seen(), host.store().revision()), before);
    assert!(matches!(
        request(&receiver, &mut host, &editor, &mut editing, &allowed).await,
        Answer::Receipt {
            replayed: false,
            ..
        }
    ));
    let protected = (host.store().seen(), host.store().revision());
    assert_eq!(protected.0, before.0 + 1);
    let op = crate::scene_doc::invite::step(host.store().document(), ids.first, 50).unwrap();
    let late = editing.peer.edit("late", vec![op]).unwrap();
    let fetch = lince_journal::codec::encode(&Ask::Fetch {
        session: editing.peer.session().unwrap(),
        hashes: vec![editing.peer.revision().unwrap().0],
    });
    host.refresh_workspace_role(&editor, 2, Role::Viewer)
        .unwrap();
    assert_eq!(
        request(&receiver, &mut host, &editor, &mut editing, &late).await,
        Answer::Refused(Refused::ReadOnly)
    );
    assert_eq!(host.revoke(&editor), 1);
    for bytes in [late, fetch] {
        assert_eq!(
            request(&receiver, &mut host, &editor, &mut editing, &bytes).await,
            Answer::Refused(Refused::Session)
        );
    }
    assert_eq!((host.store().seen(), host.store().revision()), protected);
    editing.disconnect();
    drop(receiver);
    editor_wire.shutdown().await;
    serving.abort();
    client.shutdown().await;
    server.shutdown().await;
}
