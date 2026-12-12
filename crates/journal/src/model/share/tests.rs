//! Stage 010's completion checks with loopback peers: a host and its peers in one process,
//! joined by the bytes each ask and answer is, counted as a reliable stream carries them.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use lince_scene::doc::{self, Coordinate, Decimal, DocOp, Document, Field, Pose};
use lince_scene::ids::{RecordId, SlotId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::host::WINDOW;
use super::peer::Received;
use super::*;
use crate::codec::{decode, encode};
use crate::model::chunks::Chunks;
use crate::model::codec::{Edit, Hash};
use crate::model::store::ModelStore;
use crate::testkit::{MemDisk, MemStorage};

/// The caller's clock, in milliseconds.
pub(super) const NOW: u64 = 1_000;
pub(super) const HOUR: u64 = 3_600_000;

/// Chunks in memory.
#[derive(Clone, Default)]
pub(super) struct MemChunks {
    map: Arc<Mutex<HashMap<Hash, Vec<u8>>>>,
}

impl Chunks for MemChunks {
    fn has(&self, hash: &Hash) -> bool {
        self.map.lock().is_ok_and(|m| m.contains_key(hash))
    }
    fn get(&self, hash: &Hash) -> std::io::Result<Vec<u8>> {
        self.map
            .lock()
            .ok()
            .and_then(|m| m.get(hash).cloned())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
    fn put(&mut self, hash: &Hash, bytes: &[u8]) -> std::io::Result<()> {
        if let Ok(mut m) = self.map.lock() {
            m.entry(*hash).or_insert_with(|| bytes.to_vec());
        }
        Ok(())
    }
    fn sync(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) type MemHost = Host<MemStorage, MemChunks>;

pub(super) fn hosted(doc: Document, policy: Policy) -> MemHost {
    let store = ModelStore::create(
        MemStorage::new(MemDisk::default()),
        MemChunks::default(),
        doc,
    )
    .expect("create");
    Host::new(store, policy)
}

/// Bytes each way on the loopback stream: every frame with a four-byte length before it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Wire {
    pub(super) up: usize,
    pub(super) down: usize,
}

impl Wire {
    pub(super) fn total(&self) -> usize {
        self.up + self.down
    }
}

/// Sends `ask` from `peer` as `who`, then every ask the answers lead to, until the peer has
/// nothing more to ask.
pub(super) fn send(
    host: &mut MemHost,
    who: &Principal,
    peer: &mut Peer,
    ask: Vec<u8>,
    wire: &mut Wire,
) -> Result<Next, PeerError> {
    let mut ask = ask;
    loop {
        wire.up += ask.len() + 4;
        let answer = host.serve(who, &ask, NOW);
        wire.down += answer.len() + 4;
        match peer.receive(&answer)? {
            Next::Ask(next) => ask = next,
            other => return Ok(other),
        }
    }
}

/// Delivers what the host pushed to `peer`, and whatever it leads the peer to ask.
pub(super) fn deliver(
    host: &mut MemHost,
    who: &Principal,
    peer: &mut Peer,
    wire: &mut Wire,
) -> Result<(), PeerError> {
    let Some(session) = peer.session() else {
        return Ok(());
    };
    for push in host.pushes(session) {
        wire.down += push.len() + 4;
        if let Next::Ask(ask) = peer.receive(&push)? {
            send(host, who, peer, ask, wire)?;
        }
    }
    Ok(())
}

pub(super) fn refused(result: Result<Next, PeerError>) -> Refused {
    match result {
        Err(PeerError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// A move of the placement in `slot` to `x_mm` millimetres along X, from where `doc` has it.
pub(super) fn moved(doc: &Document, slot: SlotId, x_mm: i128) -> DocOp {
    let from = doc.placements[&slot].pose;
    let mut metres = from.coordinates();
    metres[0] = Coordinate::typed(Decimal {
        mantissa: x_mm,
        scale: 3,
    });
    DocOp::Move {
        slot,
        from,
        to: from.moved_to(metres),
    }
}

/// An edit of the host's own operator.
pub(super) fn local(ops: Vec<DocOp>, request: &str) -> Edit {
    Edit {
        request: Text::from(request),
        actor: None,
        ops,
    }
}

/// Completion check 1: the editor changes the allowed object, the visitor inspects its public
/// projection; after revocation, delayed requests neither expose nor change anything.
#[test]
fn an_editor_changes_the_allowed_object_and_revoked_requests_expose_and_change_nothing() {
    let (doc, ids) = doc::bracket_assembly();
    let policy = Policy {
        ceiling: Some(BTreeSet::from([ids.first])),
        ..Policy::default()
    };
    let mut host = hosted(doc, policy);
    let mut wire = Wire::default();

    // The editor: an identified person, invited by name.
    let person = Pid::generate();
    let editor = Principal::Identified(person);
    let token = host
        .invite(Role::Editor, Some(person), NOW, HOUR, 1)
        .expect("invited");
    let mut editing = Peer::new(Interest::all());
    let ask = editing.join(Some(&token));
    assert_eq!(
        send(&mut host, &editor, &mut editing, ask, &mut wire).expect("joined"),
        Next::Idle
    );
    assert_eq!(editing.role(), Some(Role::Editor));
    assert_eq!(editing.document(), Some(host.store().document()));

    // Restricted visitors only once the host turns them on.
    assert_eq!(
        host.invite(Role::Visitor, None, NOW, HOUR, 1),
        Err(Refused::VisitorsOff)
    );
    host.set_visitors(true);
    let visitor = Principal::Visitor(Pid::generate());
    let pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("a visitor invited");
    let mut visiting = Peer::new(Interest::all());
    let ask = visiting.join(Some(&pass));
    send(&mut host, &visitor, &mut visiting, ask, &mut wire).expect("the visitor joined");
    assert_eq!(visiting.role(), Some(Role::Visitor));

    // The editor binds a private Record to the allowed object, then moves it.
    let record = RecordId::generate();
    let bind = DocOp::Bind {
        slot: ids.first,
        from: None,
        to: Some(record),
    };
    let ask = editing.edit("bind", vec![bind]).expect("a session");
    assert!(matches!(
        send(&mut host, &editor, &mut editing, ask, &mut wire),
        Ok(Next::Receipt { .. })
    ));
    deliver(&mut host, &editor, &mut editing, &mut wire).expect("delivered");
    let mv = moved(editing.document().expect("a replica"), ids.first, 250);
    let ask = editing.edit("move", vec![mv]).expect("a session");
    assert!(matches!(
        send(&mut host, &editor, &mut editing, ask, &mut wire),
        Ok(Next::Receipt { .. })
    ));
    deliver(&mut host, &editor, &mut editing, &mut wire).expect("delivered");
    deliver(&mut host, &visitor, &mut visiting, &mut wire).expect("delivered");

    let held = host.store().document().clone();
    assert_eq!(editing.document(), Some(&held));
    assert_eq!(held.placements[&ids.first].record, Some(record));
    let seen = visiting.document().expect("the public projection").clone();
    assert_eq!(
        seen.placements[&ids.first].pose,
        held.placements[&ids.first].pose
    );
    assert_eq!(seen.placements[&ids.first].record, None);
    assert_eq!(seen, project(&held, Kinds::PUBLIC));
    assert_eq!(visiting.revision(), Some(host.projection(Role::Visitor)));
    let secret = record.0.0.to_le_bytes();
    assert!(
        visiting
            .chunks()
            .all(|(_, bytes)| !bytes.windows(16).any(|w| w == secret.as_slice())),
        "no chunk the visitor holds names the Record"
    );

    // The editor cannot change another object; the visitor cannot change anything.
    let before = (host.store().seen(), host.store().revision());
    let other = moved(editing.document().expect("a replica"), ids.second, 900);
    let ask = editing.edit("outside", vec![other]).expect("a session");
    assert_eq!(
        refused(send(&mut host, &editor, &mut editing, ask, &mut wire)),
        Refused::NotAllowed(Field::Pose(ids.second))
    );
    let poke = moved(&seen, ids.first, 999);
    let ask = visiting.edit("poke", vec![poke]).expect("a session");
    assert_eq!(
        refused(send(&mut host, &visitor, &mut visiting, ask, &mut wire)),
        Refused::ReadOnly
    );
    // Nor fetch a chunk of the private projection, which was never offered to it.
    let private = encode(&Ask::Fetch {
        session: visiting.session().expect("a session"),
        hashes: vec![host.store().revision().0],
    });
    assert_eq!(
        refused(send(&mut host, &visitor, &mut visiting, private, &mut wire)),
        Refused::NotAnnounced
    );
    assert_eq!((host.store().seen(), host.store().revision()), before);

    // Requests sent before the revocation arrive after it.
    let late_edit = editing
        .edit(
            "late",
            vec![moved(
                editing.document().expect("a replica"),
                ids.first,
                400,
            )],
        )
        .expect("a session");
    let offered = visiting.revision().expect("a revision").0;
    let late_fetch = encode(&Ask::Fetch {
        session: visiting.session().expect("a session"),
        hashes: vec![offered],
    });
    assert_eq!(host.revoke(&editor), 1);
    assert_eq!(host.revoke(&visitor), 1);
    assert_eq!(
        decode::<Answer>(&host.serve(&editor, &late_edit, NOW)),
        Ok(Answer::Refused(Refused::Session))
    );
    assert_eq!(
        decode::<Answer>(&host.serve(&visitor, &late_fetch, NOW)),
        Ok(Answer::Refused(Refused::Session))
    );
    assert_eq!((host.store().seen(), host.store().revision()), before);
    assert!(host.participants().is_empty());

    // Coming back does not work either: not admitted, the token cancelled, the pass used.
    let mut again = Peer::new(Interest::all());
    let ask = again.join(None);
    assert_eq!(
        refused(send(&mut host, &editor, &mut again, ask, &mut wire)),
        Refused::NotAdmitted
    );
    let ask = again.join(Some(&token));
    assert_eq!(
        refused(send(&mut host, &editor, &mut again, ask, &mut wire)),
        Refused::Unknown
    );
    let ask = again.join(Some(&pass));
    assert_eq!(
        refused(send(&mut host, &visitor, &mut again, ask, &mut wire)),
        Refused::Used
    );

    // Every edit a session made carries its own actor: none reached the trusted local
    // authority.
    assert_eq!(host.store().seen(), 2);
    for seq in 1..=host.store().seen() {
        let receipt = host.store().receipt_at(seq).expect("a receipt");
        assert_eq!(receipt.actor, Some(person));
    }
}

#[test]
fn failed_or_expired_invitations_never_widen_access() {
    let (doc, _) = doc::bracket_assembly();
    let mut host = hosted(doc, Policy::default());
    let mut wire = Wire::default();
    let alice = Pid::generate();
    let mallory = Pid::generate();
    assert_eq!(
        host.invite(Role::Editor, None, NOW, HOUR, 1),
        Err(Refused::Unnamed)
    );
    let token = host
        .invite(Role::Editor, Some(alice), NOW, HOUR, 1)
        .expect("invited");
    let epoch = host.policy().epoch;
    let mut peer = Peer::new(Interest::all());

    // Someone else holding Alice's token, as a person or as a visitor.
    let ask = peer.join(Some(&token));
    assert_eq!(
        refused(send(
            &mut host,
            &Principal::Identified(mallory),
            &mut peer,
            ask,
            &mut wire
        )),
        Refused::NotYours
    );
    let ask = peer.join(Some(&token));
    assert_eq!(
        refused(send(
            &mut host,
            &Principal::Visitor(Pid::generate()),
            &mut peer,
            ask,
            &mut wire
        )),
        Refused::VisitorsOff
    );
    // A token no one issued.
    let ask = peer.join(Some(&Token([7; 32])));
    assert_eq!(
        refused(send(
            &mut host,
            &Principal::Identified(alice),
            &mut peer,
            ask,
            &mut wire
        )),
        Refused::Unknown
    );
    // Alice, too late.
    let late = host.serve(
        &Principal::Identified(alice),
        &peer.join(Some(&token)),
        NOW + HOUR,
    );
    assert_eq!(
        decode::<Answer>(&late),
        Ok(Answer::Refused(Refused::Expired))
    );
    assert_eq!(host.policy().epoch, epoch, "the policy did not change");
    assert_eq!(host.policy().role(&Principal::Identified(alice)), None);
    assert_eq!(host.policy().role(&Principal::Identified(mallory)), None);
    assert!(host.participants().is_empty());

    host.set_visitors(true);
    // Expiry discarded the old token. A fresh named invitation still excludes visitors.
    let named = host
        .invite(Role::Editor, Some(alice), NOW, HOUR, 1)
        .unwrap();
    let ask = peer.join(Some(&named));
    assert_eq!(
        refused(send(
            &mut host,
            &Principal::Visitor(Pid::generate()),
            &mut peer,
            ask,
            &mut wire
        )),
        Refused::NotYours
    );
    // A visitor's invitation made while visitors were on admits no one once they are off.
    let pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 2)
        .expect("a visitor invited");
    host.set_visitors(false);
    let ask = peer.join(Some(&pass));
    assert_eq!(
        refused(send(
            &mut host,
            &Principal::Visitor(Pid::generate()),
            &mut peer,
            ask,
            &mut wire
        )),
        Refused::VisitorsOff
    );
    assert!(host.policy().admitted.is_empty());

    // Another version, and bytes that are no request.
    let ask = encode(&Ask::Join {
        token: None,
        held: None,
        interest: Interest::all(),
        schema: SCHEMA + 1,
        terms: Terms::default(),
    });
    assert_eq!(
        decode::<Answer>(&host.serve(&Principal::Identified(alice), &ask, NOW)),
        Ok(Answer::Refused(Refused::Schema))
    );
    assert_eq!(
        decode::<Answer>(&host.serve(&Principal::Identified(alice), &[0xFF, 1, 2], NOW)),
        Ok(Answer::Refused(Refused::Malformed))
    );
}

/// A visitor joins the generated document of 10,000 placements, leaves, and comes back after
/// `edits` moves by the host. What joining moved, what coming back moved, and what the peer
/// received coming back.
fn come_back_after(edits: usize, window: usize) -> (usize, usize, Received) {
    let mut host = hosted(doc::grid(10_000, 100), Policy::default()).with_window(window);
    host.set_visitors(true);
    let who = Principal::Visitor(Pid::generate());
    let pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("a visitor invited");
    let mut peer = Peer::new(Interest::all());
    let mut first = Wire::default();
    let ask = peer.join(Some(&pass));
    assert_eq!(
        send(&mut host, &who, &mut peer, ask, &mut first).expect("joined"),
        Next::Idle
    );
    assert_eq!(
        peer.document(),
        Some(&project(host.store().document(), Kinds::PUBLIC))
    );
    assert!(host.close(peer.session().expect("a session")));
    peer.disconnect();

    for i in 0..edits {
        let doc = host.store().document();
        let slot = *doc
            .placements
            .keys()
            .nth((i * 997) % 10_000)
            .expect("a placement");
        let op = moved(doc, slot, 7_000 + i as i128);
        host.accept_local(&local(vec![op], &format!("move-{i}")))
            .expect("accepted");
    }

    let before = peer.received();
    let mut back = Wire::default();
    let ask = peer.join(None);
    assert_eq!(
        send(&mut host, &who, &mut peer, ask, &mut back).expect("joined again"),
        Next::Idle
    );
    assert_eq!(peer.revision(), Some(host.projection(Role::Visitor)));
    assert_eq!(
        peer.document(),
        Some(&project(host.store().document(), Kinds::PUBLIC))
    );
    let after = peer.received();
    (
        first.total(),
        back.total(),
        Received {
            ops: after.ops - before.ops,
            chunks: after.chunks - before.chunks,
            chunk_bytes: after.chunk_bytes - before.chunk_bytes,
        },
    )
}

/// Completion check 2: reconnecting after ten edits sends only the missing operations and
/// chunks; the bytes follow the difference, not the document.
#[test]
fn a_visitor_coming_back_after_ten_edits_is_sent_only_the_difference() {
    // The host still has the ten edits: their ops, and no chunk.
    let (whole, back, received) = come_back_after(10, WINDOW);
    assert_eq!(received.ops, 10);
    assert_eq!(received.chunks, 0, "the peer made the chunks from the ops");
    assert!(back < 10 * 400 + 2_048, "coming back moved {back} bytes");
    assert!(
        back * 50 < whole,
        "coming back moved {back} bytes; the whole document {whole}"
    );

    // The host kept the ops of four edits only: the peer fetches the missing chunks by hash,
    // at most one leaf and its branch for each edit beside the two roots.
    let (whole, ten, received) = come_back_after(10, 4);
    assert_eq!(received.ops, 0);
    assert!(received.chunks > 0 && received.chunks <= 2 + 2 * 10);
    assert!(
        ten * 10 < whole,
        "coming back moved {ten} bytes; the whole document {whole}"
    );
    let (_, one, single) = come_back_after(1, 0);
    assert!(single.chunks <= 4);
    assert!(one < ten, "one edit moved {one} bytes, ten {ten}");
}

#[test]
fn a_grant_compiles_once_per_principal_schema_and_epoch() {
    let (doc, ids) = doc::bracket_assembly();
    let person = Pid::generate();
    let policy = Policy {
        viewers: BTreeSet::from([person]),
        ..Policy::default()
    };
    let mut host = hosted(doc, policy);
    let who = Principal::Identified(person);
    let mut peer = Peer::new(Interest::all());
    let mut wire = Wire::default();
    let ask = peer.join(None);
    send(&mut host, &who, &mut peer, ask, &mut wire).expect("joined");
    let once = host.compiled();
    for _ in 0..3 {
        let ask = peer.sync().expect("a session");
        send(&mut host, &who, &mut peer, ask, &mut wire).expect("synced");
    }
    assert_eq!(host.compiled(), once, "one grant serves every request");
    host.set_visitors(true);
    let ask = peer.sync().expect("a session");
    send(&mut host, &who, &mut peer, ask, &mut wire).expect("synced");
    assert_eq!(host.compiled(), once + 1, "a new epoch compiles it again");

    // A viewer reads everything and writes nothing.
    assert_eq!(peer.document(), Some(host.store().document()));
    let op = moved(peer.document().expect("a replica"), ids.first, 10);
    let ask = peer.edit("viewer", vec![op]).expect("a session");
    assert_eq!(
        refused(send(&mut host, &who, &mut peer, ask, &mut wire)),
        Refused::ReadOnly
    );
}

#[test]
fn a_session_hears_at_once_only_of_edits_in_its_interest() {
    let (doc, ids) = doc::bracket_assembly();
    let person = Pid::generate();
    let policy = Policy {
        viewers: BTreeSet::from([person]),
        ..Policy::default()
    };
    let mut host = hosted(doc, policy);
    let apart = moved(host.store().document(), ids.second, 5_000);
    host.accept_local(&local(vec![apart], "apart"))
        .expect("accepted");
    let near = cell_of(&host.store().document().placements[&ids.first].pose);
    let who = Principal::Identified(person);
    let mut peer = Peer::new(Interest::cell(near));
    let mut wire = Wire::default();
    let ask = peer.join(None);
    send(&mut host, &who, &mut peer, ask, &mut wire).expect("joined");
    let session = peer.session().expect("a session");

    let far = moved(host.store().document(), ids.second, 6_000);
    host.accept_local(&local(vec![far], "far"))
        .expect("accepted");
    assert!(
        host.pushes(session).is_empty(),
        "nothing in its cells moved"
    );

    let close = moved(host.store().document(), ids.first, 300);
    host.accept_local(&local(vec![close], "close"))
        .expect("accepted");
    deliver(&mut host, &who, &mut peer, &mut wire).expect("delivered");
    assert_eq!(peer.revision(), Some(host.projection(Role::Viewer)));
    assert_eq!(
        peer.document(),
        Some(host.store().document()),
        "the push carried the far move too"
    );
}

#[test]
fn a_damaged_or_unasked_chunk_is_refused() {
    let (doc, _) = doc::bracket_assembly();
    let person = Pid::generate();
    let policy = Policy {
        viewers: BTreeSet::from([person]),
        ..Policy::default()
    };
    let mut host = hosted(doc, policy);
    let who = Principal::Identified(person);
    let mut peer = Peer::new(Interest::all());
    let mut wire = Wire::default();
    let answer = host.serve(&who, &peer.join(None), NOW);
    let fetch = match peer.receive(&answer) {
        Ok(Next::Ask(fetch)) => fetch,
        other => panic!("expected a fetch, got {other:?}"),
    };
    let Ok(Ask::Fetch { hashes, .. }) = decode::<Ask>(&fetch) else {
        panic!("a fetch");
    };
    let damaged = encode(&Answer::Chunks(vec![(hashes[0], b"not this".to_vec())]));
    assert!(matches!(peer.receive(&damaged), Err(PeerError::Damaged(h)) if h == hashes[0]));
    let unasked = encode(&Answer::Chunks(vec![([9; 32], vec![1])]));
    assert!(matches!(peer.receive(&unasked), Err(PeerError::Unasked(_))));
    assert_eq!(peer.document(), None);
    assert_eq!(
        send(&mut host, &who, &mut peer, fetch, &mut wire).expect("fetched"),
        Next::Idle
    );
    assert_eq!(peer.document(), Some(host.store().document()));
}

#[test]
fn interests_merge_and_asks_and_answers_read_back() {
    let interest = Interest::of(vec![(10, 20), (0, 5), (6, 8), (30, 30)]).expect("valid");
    assert_eq!(interest.ranges(), &[(0, 8), (10, 20), (30, 30)]);
    assert!(interest.contains(7) && !interest.contains(9));
    assert_eq!(Interest::of(vec![(3, 2)]), None);
    assert_eq!(Interest::of(Vec::new()), None);

    let (doc, ids) = doc::bracket_assembly();
    assert_eq!(
        cell_of(&Pose::IDENTITY),
        cell_of(&doc.placements[&ids.second].pose),
        "half a metre apart, one cell"
    );
    let ask = Ask::Edit {
        session: Pid::generate(),
        request: Text::from("request"),
        seen: 3,
        ops: vec![moved(&doc, ids.first, 5)],
    };
    assert_eq!(decode::<Ask>(&encode(&ask)), Ok(ask));
    let ask = Ask::Join {
        token: Some([3; 32]),
        held: Some((2, Revision([4; 32]))),
        interest,
        schema: SCHEMA,
        terms: Terms {
            request: Some(Text::from("join-1")),
            profile: Profile::Public,
            live: false,
            limit: Some(300),
        },
    };
    assert_eq!(decode::<Ask>(&encode(&ask)), Ok(ask));
    let ask = Ask::Preflight {
        token: None,
        held: Some((2, Revision([4; 32]))),
        schema: SCHEMA,
    };
    assert_eq!(decode::<Ask>(&encode(&ask)), Ok(ask));
    let answer = Answer::Receipt {
        request: Text::from("request"),
        seq: 300,
        replayed: true,
    };
    assert_eq!(decode::<Answer>(&encode(&answer)), Ok(answer));
    let answer = Answer::Described(Description {
        seq: 2,
        epoch: 130,
        role: Role::Editor,
        offers: vec![Offer {
            profile: Profile::Full,
            to: Revision([5; 32]),
            chunks: 3,
            chunk_bytes: 4_000,
            missing: Some(vec![([6; 32], 1_500), ([7; 32], 200)]),
            missing_count: 2,
            missing_bytes: 1_700,
            largest: 1_500,
            welcome: 140,
            ops: false,
            placements: 2,
            definitions: 3,
            pushes: 4,
            push_bytes: 900,
        }],
        left: Some(1 << 20),
    });
    assert_eq!(decode::<Answer>(&encode(&answer)), Ok(answer));
    let answer = Answer::Welcome {
        session: Pid::generate(),
        role: Role::Visitor,
        epoch: 4,
        update: Update {
            seq: 2,
            to: Revision([1; 32]),
            ops: Some(vec![(2, vec![moved(&doc, ids.second, 7)])]),
            missing: vec![[2; 32]],
        },
    };
    assert_eq!(decode::<Answer>(&encode(&answer)), Ok(answer));
    for why in [
        Refused::NotAllowed(Field::Pose(ids.second)),
        Refused::Edit(Text::from("a field changed")),
        Refused::VisitorsOff,
        Refused::Budget {
            needed: 5_000,
            left: 300,
        },
    ] {
        let answer = Answer::Refused(why);
        assert_eq!(decode::<Answer>(&encode(&answer)), Ok(answer));
    }
}

#[test]
fn a_workspace_downgrade_cannot_be_undone_by_an_old_role_or_invitation() {
    let (doc, ids) = doc::bracket_assembly();
    let mut host = hosted(doc, Policy::default());
    let actor = Pid::generate();
    let who = Principal::Identified(actor);
    host.refresh_workspace_role(&who, 1, Role::Editor).unwrap();
    let first = host
        .invite(Role::Editor, Some(actor), NOW, HOUR, 1)
        .unwrap();
    let outstanding = host
        .invite(Role::Editor, Some(actor), NOW, HOUR, 1)
        .unwrap();
    assert_ne!(first, outstanding);
    let mut peer = Peer::new(Interest::all());
    let mut wire = Wire::default();
    let join = peer.join(Some(&first));
    assert_eq!(
        send(&mut host, &who, &mut peer, join, &mut wire).unwrap(),
        Next::Idle
    );
    let before = (host.store().seen(), host.store().revision());
    let update = moved(peer.document().unwrap(), ids.first, 900);
    let delayed = peer.edit("delayed", vec![update]).unwrap();
    let fetch = encode(&Ask::Fetch {
        session: peer.session().unwrap(),
        hashes: vec![peer.revision().unwrap().0],
    });
    host.refresh_workspace_role(&who, 2, Role::Viewer).unwrap();
    assert_eq!(
        host.refresh_workspace_role(&who, 1, Role::Editor),
        Err(Refused::Revoked)
    );
    let mut other = Peer::new(Interest::all());
    let join = other.join(Some(&outstanding));
    assert_eq!(
        refused(send(&mut host, &who, &mut other, join, &mut wire)),
        Refused::Unknown
    );
    assert_eq!(host.policy().role(&who), Some(Role::Viewer));
    assert_eq!(
        decode::<Answer>(&host.serve(&who, &delayed, NOW)),
        Ok(Answer::Refused(Refused::ReadOnly))
    );
    assert_eq!(host.revoke(&who), 1);
    assert_eq!(
        decode::<Answer>(&host.serve(&who, &fetch, NOW)),
        Ok(Answer::Refused(Refused::Session))
    );
    assert_eq!((host.store().seen(), host.store().revision()), before);
}
