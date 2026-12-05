//! Stage 011's completion checks with loopback peers: what entering costs, shown before
//! joining and decided against declared budgets and the host's caps (fixture B33's tiny
//! document with a host, identified editors and a restricted visitor), the bytes the join then
//! moves, and reconnecting after lost replies without charging or applying anything twice.

use lince_scene::doc::{self, BracketAssembly, DocOp};
use lince_scene::ids::RecordId;
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::tests::{HOUR, MemHost, NOW, Wire, deliver, hosted, local, moved, refused, send};
use super::*;
use crate::codec::decode;

/// A budget nothing here reaches.
const ROOMY: Budget = Budget {
    network: 64 << 20,
    memory: 1 << 30,
    continuing: 64 << 20,
};

/// What joining costs `peer` as `who` with `token`, as the host describes it.
fn describe(
    host: &mut MemHost,
    who: &Principal,
    peer: &mut Peer,
    token: Option<&Token>,
) -> Description {
    let answer = host.serve(who, &peer.preflight(token), NOW);
    match peer.receive(&answer) {
        Ok(Next::Described(description)) => description,
        other => panic!("expected a description, got {other:?}"),
    }
}

/// The bracket assembly hosted privately under `caps`, with a Record bound to its first
/// placement: an editor's whole projection is larger than the public one.
fn bracket(caps: Caps) -> (MemHost, BracketAssembly) {
    let (example, ids) = doc::bracket_assembly();
    let mut host = hosted(example, Policy::default()).with_caps(caps);
    let bind = DocOp::Bind {
        slot: ids.first,
        from: None,
        to: Some(RecordId::generate()),
    };
    host.accept_local(&local(vec![bind], "bind"))
        .expect("bound");
    (host, ids)
}

/// An identified person invited as an editor, once.
fn editor(host: &mut MemHost) -> (Principal, Token) {
    let person = Pid::generate();
    let token = host
        .invite(Role::Editor, Some(person), NOW, HOUR, 1)
        .expect("invited");
    (Principal::Identified(person), token)
}

fn named(request: &str) -> Terms {
    Terms {
        request: Some(Text::from(request)),
        ..Terms::default()
    }
}

/// Completion check 1 (B33): admission, downgrade, partial entry and refusal under the
/// declared budgets.
#[test]
fn b33_admission_downgrade_partial_entry_and_refusal_under_budgets() {
    let (mut host, ids) = bracket(Caps::default());
    let mut wire = Wire::default();

    // Admission: the editor's whole projection, live.
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    assert_eq!(d.role, Role::Editor);
    assert_eq!(
        d.offers.len(),
        2,
        "the whole projection, then the public one"
    );
    assert_eq!(d.offers[0].to, host.projection(Role::Editor));
    assert_eq!(d.offers[1].to, host.projection(Role::Visitor));
    assert_eq!(
        d.epoch,
        host.policy().epoch + 1,
        "redeeming moves the epoch"
    );
    assert_eq!(
        host.policy().role(&who),
        None,
        "a preflight redeems nothing"
    );
    let a = peer.assess(&d, Some(&token), "join-admit", &ROOMY);
    assert_eq!(
        a.admission,
        Admission::Admit {
            profile: Profile::Full
        }
    );
    let (full, public) = (a.cards[0].clone(), a.cards[1].clone());
    assert!(public.most < full.most && public.payload < full.payload);
    assert_eq!(full.published.basis, Basis::Declared);
    assert_eq!(full.reused, Value::verified(0));
    assert_eq!(full.download.basis, Basis::Declared);
    assert_eq!(full.memory.basis, Basis::Estimated);
    assert!(full.gaps.contains(&Gap::Rate) && full.gaps.contains(&Gap::Decoded));
    let ask = a.join.clone().expect("a join");
    assert_eq!(
        send(&mut host, &who, &mut peer, ask, &mut wire).expect("joined"),
        Next::Idle
    );
    assert_eq!(peer.document(), Some(host.store().document()));

    // Downgrade: a network budget a byte under the whole projection enters the public one,
    // which shows no Record and edits nothing.
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    let probe = peer.assess(&d, Some(&token), "join-down", &ROOMY);
    let tight = Budget {
        network: probe.cards[0].most - 1,
        ..ROOMY
    };
    let a = peer.assess(&d, Some(&token), "join-down", &tight);
    assert_eq!(a.cards, probe.cards, "a card does not depend on the budget");
    assert_eq!(
        a.admission,
        Admission::Downgrade {
            profile: Profile::Public,
            live: true,
            from: Limit::Network
        }
    );
    let ask = a.join.clone().expect("a join");
    send(&mut host, &who, &mut peer, ask, &mut wire).expect("joined");
    let shown = project(host.store().document(), Kinds::PUBLIC);
    assert_eq!(peer.document(), Some(&shown));
    assert_eq!(
        peer.document().expect("a replica").placements[&ids.first].record,
        None
    );
    assert_eq!(peer.role(), Some(Role::Editor));
    let op = moved(&shown, ids.first, 300);
    let ask = peer.edit("public-edit", vec![op]).expect("a session");
    assert_eq!(
        refused(send(&mut host, &who, &mut peer, ask, &mut wire)),
        Refused::ReadOnly
    );

    // Downgrade by memory, and without live updates when the continuing budget is nil.
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    let probe = peer.assess(&d, Some(&token), "join-memory", &ROOMY);
    let small = Budget {
        memory: probe.cards[0].memory.bytes - 1,
        continuing: 0,
        ..ROOMY
    };
    assert_eq!(
        peer.assess(&d, Some(&token), "join-memory", &small)
            .admission,
        Admission::Downgrade {
            profile: Profile::Public,
            live: false,
            from: Limit::Memory
        }
    );

    // Partial entry: everything fits but live updates; the session is not pushed edits and is
    // brought forward when it asks.
    let quiet = Budget {
        continuing: 0,
        ..ROOMY
    };
    let a = peer.assess(&d, Some(&token), "join-quiet", &quiet);
    assert_eq!(
        a.admission,
        Admission::Partial {
            profile: Profile::Full,
            from: Limit::Continuing
        }
    );
    let ask = a.join.clone().expect("a join");
    send(&mut host, &who, &mut peer, ask, &mut wire).expect("joined");
    let session = peer.session().expect("a session");
    let op = moved(host.store().document(), ids.first, 700);
    host.accept_local(&local(vec![op], "host-move"))
        .expect("accepted");
    assert!(host.pushes(session).is_empty(), "not live");
    let ask = peer.sync().expect("a session");
    send(&mut host, &who, &mut peer, ask, &mut wire).expect("synced");
    assert_eq!(peer.document(), Some(host.store().document()));

    // Refusal: a network budget smaller than any profile's entry. Nothing is asked of the host.
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    let before = (host.policy().epoch, host.participants().len());
    let tiny = Budget {
        network: 64,
        ..ROOMY
    };
    let a = peer.assess(&d, Some(&token), "join-tiny", &tiny);
    assert_eq!(
        a.admission,
        Admission::Refuse {
            from: Limit::Network
        }
    );
    assert_eq!(a.join, None);
    assert_eq!(a.chosen(), None);
    assert_eq!((host.policy().epoch, host.participants().len()), before);
    assert_eq!(host.account(&who), None);
}

/// Completion check 1 (B33): the host's cap downgrades or refuses; a join past it changes
/// nothing, and the same invitation then enters within it.
#[test]
fn b33_the_hosts_cap_downgrades_or_refuses_and_a_join_past_it_changes_nothing() {
    let (mut host, _) = bracket(Caps::default());
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    assert_eq!(d.left, None, "no cap");
    let probe = peer.assess(&d, Some(&token), "probe", &ROOMY);
    let (full, public) = (probe.cards[0].payload, probe.cards[1].payload);
    assert!(public < full);

    host.set_caps(Caps {
        per_principal: Some(public),
        total: None,
    });
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    assert_eq!(d.left, Some(public));
    let a = peer.assess(&d, Some(&token), "join-capped", &ROOMY);
    assert_eq!(
        a.admission,
        Admission::Downgrade {
            profile: Profile::Public,
            live: true,
            from: Limit::Host
        }
    );

    // The whole projection asked for anyway: refused before anything changes.
    let epoch = host.policy().epoch;
    let whole = peer.enter(Some(&token), named("join-whole"));
    assert_eq!(
        refused(send(
            &mut host,
            &who,
            &mut peer,
            whole,
            &mut Wire::default()
        )),
        Refused::Budget {
            needed: full,
            left: public
        }
    );
    assert_eq!(
        host.policy().epoch,
        epoch,
        "the invitation was not redeemed"
    );
    assert_eq!(host.account(&who), None, "nothing reserved or charged");

    // The same invitation enters the public projection within the cap.
    let ask = a.join.clone().expect("a join");
    send(&mut host, &who, &mut peer, ask, &mut Wire::default()).expect("joined");
    let account = host.account(&who).expect("an account");
    assert_eq!((account.charged, account.reserved), (public, 0));
    assert_eq!(account.entries, 1);
    assert_eq!(host.left(&who), Some(0));

    // Under a cap below even the public projection, a newcomer is refused.
    host.set_caps(Caps {
        per_principal: Some(public - 1),
        total: None,
    });
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut peer, Some(&token));
    assert_eq!(
        peer.assess(&d, Some(&token), "join-refused", &ROOMY)
            .admission,
        Admission::Refuse { from: Limit::Host }
    );
}

/// Completion check 1 (R0257): two joins that each fit the host's capacity alone cannot both
/// spend it; the first reserves as it is admitted.
#[test]
fn b33_simultaneous_joins_cannot_spend_the_same_capacity() {
    let mut host = hosted(doc::grid(1_000, 10), Policy::default());
    host.set_visitors(true);
    let a_who = Principal::Visitor(Pid::generate());
    let b_who = Principal::Visitor(Pid::generate());
    let a_pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("invited");
    let b_pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("invited");
    let mut a_peer = Peer::new(Interest::all());
    let mut b_peer = Peer::new(Interest::all());
    let d = describe(&mut host, &a_who, &mut a_peer, Some(&a_pass));
    assert_eq!(
        d.offers.len(),
        1,
        "a visitor reads the public projection only"
    );
    let one = a_peer.assess(&d, Some(&a_pass), "probe", &ROOMY).cards[0].payload;
    let total = one + one / 2;
    host.set_caps(Caps {
        per_principal: None,
        total: Some(total),
    });

    // Both ask before either joins: each sees room for itself.
    let da = describe(&mut host, &a_who, &mut a_peer, Some(&a_pass));
    let db = describe(&mut host, &b_who, &mut b_peer, Some(&b_pass));
    assert_eq!((da.left, db.left), (Some(total), Some(total)));
    let a = a_peer.assess(&da, Some(&a_pass), "join-a", &ROOMY);
    let b = b_peer.assess(&db, Some(&b_pass), "join-b", &ROOMY);
    let admitted = Admission::Admit {
        profile: Profile::Full,
    };
    assert_eq!((a.admission, b.admission), (admitted, admitted));

    // The first is admitted and reserves its chunks at once; the second finds too little left
    // and changes nothing.
    let welcome = host.serve(&a_who, &a.join.clone().expect("a join"), NOW);
    assert_eq!(host.account(&a_who).map(|x| x.reserved), Some(one));
    assert_eq!(
        decode::<Answer>(&host.serve(&b_who, &b.join.clone().expect("a join"), NOW)),
        Ok(Answer::Refused(Refused::Budget {
            needed: one,
            left: one / 2
        }))
    );
    assert_eq!(host.account(&b_who), None);
    assert_eq!(host.policy().admitted.len(), 1);

    // The first finishes its entry within its reservation.
    let Next::Ask(fetch) = a_peer.receive(&welcome).expect("welcomed") else {
        panic!("a fetch");
    };
    send(&mut host, &a_who, &mut a_peer, fetch, &mut Wire::default()).expect("fetched");
    let account = host.account(&a_who).expect("an account");
    assert_eq!((account.charged, account.reserved), (one, 0));
}

/// Completion check 1: reconnecting after a lost reply neither charges nor applies the same
/// request twice: a lost welcome (the connection kept, then lost), a lost answer of chunks
/// and a lost receipt.
#[test]
fn a_lost_welcome_answer_or_receipt_is_neither_charged_nor_applied_twice() {
    let (mut host, ids) = bracket(Caps {
        per_principal: Some(1 << 20),
        total: None,
    });
    host.set_visitors(true);
    let visitor = Principal::Visitor(Pid::generate());
    let pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("invited");
    let mut watching = Peer::new(Interest::all());
    let ask = watching.join(Some(&pass));
    send(
        &mut host,
        &visitor,
        &mut watching,
        ask,
        &mut Wire::default(),
    )
    .expect("joined");

    // The welcome is lost, the connection kept: the same join again is the same session.
    // The invitation allows one use and is redeemed once; nothing is reserved or counted again.
    let (who, token) = editor(&mut host);
    let mut peer = Peer::new(Interest::all());
    let ask = peer.enter(Some(&token), named("join-lost"));
    let Ok(Answer::Welcome { session, .. }) = decode::<Answer>(&host.serve(&who, &ask, NOW)) else {
        panic!("a welcome");
    };
    let once = host.account(&who).expect("an account");
    let epoch = host.policy().epoch;
    let again = host.serve(&who, &ask, NOW);
    let Ok(Answer::Welcome { session: same, .. }) = decode::<Answer>(&again) else {
        panic!("a welcome again");
    };
    assert_eq!(same, session);
    let twice = host.account(&who).expect("an account");
    assert_eq!(
        (twice.entries, twice.reserved, twice.charged),
        (1, once.reserved, 0)
    );
    assert_eq!(host.policy().epoch, epoch, "not redeemed again");
    assert_eq!(host.participants().len(), 2);

    // The answer of chunks is lost: asked again, the same chunks come and are not charged
    // again.
    let Next::Ask(fetch) = peer.receive(&again).expect("welcomed") else {
        panic!("a fetch");
    };
    assert!(!host.serve(&who, &fetch, NOW).is_empty(), "an answer, lost");
    let charged = host.account(&who).expect("an account").charged;
    assert!(charged > 0);
    send(&mut host, &who, &mut peer, fetch, &mut Wire::default()).expect("fetched");
    let account = host.account(&who).expect("an account");
    assert_eq!((account.charged, account.resent), (charged, charged));
    assert_eq!(peer.document(), Some(host.store().document()));

    // The welcome is lost with the connection: the same join opens a session in place of the
    // closed one and does not redeem the used invitation again.
    let (other, other_token) = editor(&mut host);
    let mut late = Peer::new(Interest::all());
    let ask = late.enter(Some(&other_token), named("join-closed"));
    let Ok(Answer::Welcome { session, .. }) = decode::<Answer>(&host.serve(&other, &ask, NOW))
    else {
        panic!("a welcome");
    };
    assert!(host.close(session));
    assert_eq!(host.account(&other).map(|a| a.reserved), Some(0));
    send(&mut host, &other, &mut late, ask, &mut Wire::default()).expect("joined again");
    assert!(late.session().is_some_and(|s| s != session));
    assert_eq!(host.account(&other).map(|a| a.entries), Some(1));
    let fresh = late.enter(Some(&other_token), named("join-other"));
    assert_eq!(
        decode::<Answer>(&host.serve(&other, &fresh, NOW)),
        Ok(Answer::Refused(Refused::Used)),
        "the invitation was redeemed once"
    );

    // A receipt is lost with the connection. After reconnecting, the draft is sent again and
    // answered with the first receipt: applied once, counted once, pushed to the visitor once.
    let before = host.store().seen();
    let op = moved(peer.document().expect("a replica"), ids.first, 450);
    let ask = peer.submit("move-once", vec![op]).expect("a session");
    assert!(matches!(
        decode::<Answer>(&host.serve(&who, &ask, NOW)),
        Ok(Answer::Receipt {
            replayed: false,
            ..
        })
    ));
    assert_eq!(host.store().seen(), before + 1);
    assert_eq!(peer.drafts(), 1, "its receipt never came");
    assert!(host.close(peer.session().expect("a session")));
    peer.disconnect();
    let ask = peer.join(None);
    send(&mut host, &who, &mut peer, ask, &mut Wire::default()).expect("back");
    assert_eq!(
        peer.document(),
        Some(host.store().document()),
        "the move came back among the operations"
    );
    let retries = peer.retry();
    assert_eq!(retries.len(), 1);
    let next = send(
        &mut host,
        &who,
        &mut peer,
        retries[0].clone(),
        &mut Wire::default(),
    )
    .expect("retried");
    assert_eq!(
        next,
        Next::Receipt {
            request: Text::from("move-once"),
            seq: before + 1,
            replayed: true
        }
    );
    assert_eq!(peer.drafts(), 0);
    assert_eq!(host.store().seen(), before + 1, "applied once");
    assert_eq!(host.account(&who).map(|a| a.edits), Some(1));
    let heard = host.pushes(watching.session().expect("a session"));
    assert_eq!(heard.len(), 1, "the visitor heard of the move once");
    assert_eq!(host.account(&who).map(|a| a.reserved), Some(0));
}

/// R0248, R0260: a description goes only to whom the policy or an invitation admits, and a
/// visitor's lists the public projection only; what changed between the estimate and the entry
/// (the invitation, the document) is checked again at entry, and a refusal redeems nothing.
#[test]
fn a_preflight_discloses_nothing_unauthorized_and_entry_rechecks_what_changed() {
    let (mut host, ids) = bracket(Caps::default());
    let stranger = Principal::Identified(Pid::generate());
    let mut peer = Peer::new(Interest::all());
    assert_eq!(
        decode::<Answer>(&host.serve(&stranger, &peer.preflight(None), NOW)),
        Ok(Answer::Refused(Refused::NotAdmitted))
    );
    let (who, token) = editor(&mut host);
    assert_eq!(
        decode::<Answer>(&host.serve(&stranger, &peer.preflight(Some(&token)), NOW)),
        Ok(Answer::Refused(Refused::NotYours))
    );

    host.set_visitors(true);
    let visitor = Principal::Visitor(Pid::generate());
    let pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("invited");
    let d = describe(&mut host, &visitor, &mut peer, Some(&pass));
    assert_eq!(d.role, Role::Visitor);
    assert_eq!(d.offers.len(), 1);
    assert_eq!(d.offers[0].to, host.projection(Role::Visitor));
    assert!(
        host.policy().admitted.is_empty(),
        "a preflight redeems nothing"
    );
    // The invitation changes between the estimate and the entry: visitors are turned off.
    let a = peer.assess(&d, Some(&pass), "visitor-join", &ROOMY);
    host.set_visitors(false);
    let ask = a.join.clone().expect("a join");
    assert_eq!(
        refused(send(
            &mut host,
            &visitor,
            &mut peer,
            ask,
            &mut Wire::default()
        )),
        Refused::VisitorsOff
    );
    assert_eq!(host.account(&visitor), None);

    // The document grows between the estimate and the entry: a join limited to the chunk bytes
    // estimated is refused and the invitation stays unused; estimated again, it enters.
    let mut editing = Peer::new(Interest::all());
    let d = describe(&mut host, &who, &mut editing, Some(&token));
    let estimated = editing.assess(&d, Some(&token), "probe", &ROOMY).cards[0].payload;
    let bind = DocOp::Bind {
        slot: ids.second,
        from: None,
        to: Some(RecordId::generate()),
    };
    host.accept_local(&local(vec![bind], "grow"))
        .expect("bound");
    let limited = editing.enter(
        Some(&token),
        Terms {
            limit: Some(estimated),
            ..named("join-limited")
        },
    );
    match refused(send(
        &mut host,
        &who,
        &mut editing,
        limited,
        &mut Wire::default(),
    )) {
        Refused::Budget { needed, left } => {
            assert!(needed > estimated);
            assert_eq!(left, estimated);
        }
        other => panic!("expected a budget refusal, got {other:?}"),
    }
    assert_eq!(
        host.policy().role(&who),
        None,
        "the invitation was not redeemed"
    );
    let d = describe(&mut host, &who, &mut editing, Some(&token));
    let a = editing.assess(&d, Some(&token), "join-again", &ROOMY);
    assert!(a.cards[0].payload > estimated);
    let ask = a.join.clone().expect("a join");
    send(&mut host, &who, &mut editing, ask, &mut Wire::default()).expect("entered");
    assert_eq!(editing.document(), Some(host.store().document()));
}

/// Joins as `who` with `token` under a roomy budget: the card shown before joining and the
/// bytes the join then moved, both ways, every frame with its length.
fn join_and_measure(
    host: &mut MemHost,
    who: &Principal,
    peer: &mut Peer,
    token: Option<&Token>,
    request: &str,
) -> (Card, u64) {
    let d = describe(host, who, peer, token);
    let a = peer.assess(&d, token, request, &ROOMY);
    let card = a.chosen().expect("admitted").clone();
    let mut wire = Wire::default();
    let ask = a.join.clone().expect("a join");
    assert_eq!(
        send(host, who, peer, ask, &mut wire).expect("joined"),
        Next::Idle
    );
    (card, wire.total() as u64)
}

fn agree(card: &Card, transferred: u64) {
    assert!(
        card.download.bytes.abs_diff(transferred) <= card.largest,
        "shown {} bytes, transferred {transferred}; one chunk is at most {}",
        card.download.bytes,
        card.largest
    );
}

/// Completion check 2: the cost shown before joining agrees with the bytes then transferred
/// to within one chunk: joining with nothing, coming back to chunks by hash, and coming back
/// to operations, on fixture B45's 10,000 placements.
#[test]
fn the_cost_shown_before_joining_agrees_with_the_bytes_then_transferred() {
    let mut host = hosted(doc::grid(10_000, 100), Policy::default()).with_window(4);
    host.set_visitors(true);

    let visitor = Principal::Visitor(Pid::generate());
    let pass = host
        .invite(Role::Visitor, None, NOW, HOUR, 1)
        .expect("invited");
    let mut visiting = Peer::new(Interest::all());
    let (card, transferred) =
        join_and_measure(&mut host, &visitor, &mut visiting, Some(&pass), "visitor");
    agree(&card, transferred);
    assert!(card.chunks > 1 && card.largest > 0);
    assert_eq!(card.download.basis, Basis::Declared);
    assert_eq!(
        host.account(&visitor).map(|a| a.charged),
        Some(card.payload)
    );
    let first = card.download.bytes;

    let person = Pid::generate();
    let editor = Principal::Identified(person);
    let token = host
        .invite(Role::Editor, Some(person), NOW, HOUR, 1)
        .expect("invited");
    let mut editing = Peer::new(Interest::all());
    let (card, transferred) =
        join_and_measure(&mut host, &editor, &mut editing, Some(&token), "editor");
    agree(&card, transferred);

    // The visitor leaves; ten edits later the host keeps the ops of four only: it comes back
    // to the missing chunks by hash, the rest reused.
    assert!(host.close(visiting.session().expect("a session")));
    visiting.disconnect();
    for i in 0..10 {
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
    let (card, transferred) =
        join_and_measure(&mut host, &visitor, &mut visiting, None, "visitor-back");
    agree(&card, transferred);
    assert!(
        card.download.bytes * 10 < first,
        "the difference, not the document"
    );
    assert_eq!(visiting.revision(), Some(host.projection(Role::Visitor)));

    // The editor heard of the ten edits, leaves, and comes back after two more: to operations,
    // fetching nothing.
    deliver(&mut host, &editor, &mut editing, &mut Wire::default()).expect("delivered");
    assert!(host.close(editing.session().expect("a session")));
    editing.disconnect();
    for i in 10..12 {
        let doc = host.store().document();
        let slot = *doc.placements.keys().nth(i * 31).expect("a placement");
        let op = moved(doc, slot, 9_000 + i as i128);
        host.accept_local(&local(vec![op], &format!("move-{i}")))
            .expect("accepted");
    }
    let before = editing.received();
    let (card, transferred) =
        join_and_measure(&mut host, &editor, &mut editing, None, "editor-back");
    agree(&card, transferred);
    assert_eq!(card.download.bytes, transferred, "operations only: exact");
    assert_eq!(editing.received().chunks, before.chunks, "no chunk fetched");
    assert_eq!(editing.document(), Some(host.store().document()));
}
