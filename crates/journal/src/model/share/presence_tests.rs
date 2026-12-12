//! Stage 015's completion checks with loopback peers: the host and two participants in one
//! process, joined by the bytes of the reliable stream and of presence datagrams, on a
//! deterministic presence clock in milliseconds and a link that drops what the test says.

use lince_scene::doc::{self, BracketAssembly, Coordinate, Pose};
use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;

use super::presence::{DELAY, EXPIRY, HEARTBEAT, MAX_DATAGRAM, apparent, covered, fixed, newer};
use super::tests::{HOUR, MemHost, NOW, Wire, deliver, hosted, local, moved, send};
use super::*;
use crate::codec::{decode, encode, encoded_len};

/// Where the presence clock starts.
const START: u64 = 10_000;
/// One frame of the participants' loop.
const FRAME: u64 = 16;

/// One participant: who the transport says it is, its replica, what it shares and sees.
struct Party {
    who: Principal,
    peer: Peer,
    publisher: Publisher,
    others: Others,
    /// Its own view: never sent.
    view: Viewpoint,
    /// What it opted to share.
    sharing: Option<Presence>,
    /// Its process ended: it neither sends nor hears anything.
    ended: bool,
}

fn eye(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([x, y, z].map(Coordinate::binary))
}

fn bracket_host() -> (MemHost, BracketAssembly) {
    let (doc, ids) = doc::bracket_assembly();
    let mut host = hosted(doc, Policy::default());
    host.set_visitors(true);
    (host, ids)
}

/// A participant of `role` joined through an invitation, looking from the root frame at
/// `view`.
fn party(host: &mut MemHost, role: Role, view: Pose) -> Party {
    let (who, invitee) = match role {
        Role::Visitor => (Principal::Visitor(Pid::generate()), None),
        _ => {
            let person = Pid::generate();
            (Principal::Identified(person), Some(person))
        }
    };
    let token = host.invite(role, invitee, NOW, HOUR, 1).expect("invited");
    let mut peer = Peer::new(Interest::all());
    let ask = peer.join(Some(&token));
    send(host, &who, &mut peer, ask, &mut Wire::default()).expect("joined");
    Party {
        who,
        peer,
        publisher: Publisher::new(),
        others: Others::new(),
        view: Viewpoint {
            frame: None,
            eye: view,
        },
        sharing: None,
        ended: false,
    }
}

/// A lightweight avatar standing at the eye of `view`.
fn avatar(view: &Viewpoint) -> Presence {
    Presence {
        frame: view.frame,
        at: fixed(view.eye.metres()).expect("in range"),
        shape: Shape::Avatar { heading: 0 },
        selection: None,
    }
}

/// One frame at `now`: each party publishes what it shares, the host relays and expires, and
/// every datagram both ways is delivered unless `lose` drops it.
fn tick(host: &mut MemHost, parties: &mut [&mut Party], now: u64, lose: &mut dyn FnMut() -> bool) {
    for p in parties.iter_mut() {
        if p.ended {
            continue;
        }
        let (Some(presence), Some(session)) = (p.sharing, p.peer.session()) else {
            continue;
        };
        if let Some(bytes) = p.publisher.publish(presence, now) {
            assert!(bytes.len() < MAX_DATAGRAM, "{} bytes", bytes.len());
            if !lose() {
                host.datagram(&p.who, session, &bytes, now);
            }
        }
    }
    host.expire(now);
    for (to, bytes) in host.datagrams() {
        assert!(bytes.len() < MAX_DATAGRAM, "{} bytes", bytes.len());
        if lose() {
            continue;
        }
        for p in parties.iter_mut() {
            if !p.ended && p.peer.session() == Some(to) {
                p.others.receive(&bytes, now);
            }
        }
    }
    for p in parties.iter_mut() {
        p.others.expire(now);
    }
}

/// Where `p` sees the others at `now`, from its own view.
fn sees(p: &Party, now: u64) -> Vec<[f64; 3]> {
    let doc = p.peer.document().expect("a replica");
    p.others
        .seen(now)
        .iter()
        .filter_map(|s| apparent(doc, s.frame, s.metres, &p.view))
        .collect()
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

/// Completion check 2, size: one presence sample on the wire is under 64 bytes, whatever it
/// carries; an ordinary cursor is within D03.6's 20 to 40 bytes.
#[test]
fn one_presence_sample_on_the_wire_is_under_64_bytes() {
    let widest = Sample {
        seq: u16::MAX,
        presence: Presence {
            frame: Some(SlotId::generate()),
            at: [i32::MIN, i32::MAX, i32::MIN],
            shape: Shape::Avatar { heading: u16::MAX },
            selection: Some(SlotId::generate()),
        },
    };
    for datagram in [
        Datagram::Mine(widest),
        Datagram::Theirs {
            handle: u16::MAX,
            sample: widest,
        },
        Datagram::Gone { handle: u16::MAX },
        Datagram::Bye,
    ] {
        let bytes = encode(&datagram);
        assert!(
            bytes.len() < MAX_DATAGRAM,
            "{datagram:?}: {} bytes",
            bytes.len()
        );
        assert_eq!(decode::<Datagram>(&bytes), Ok(datagram));
    }
    assert_eq!(
        encoded_len(&Datagram::Theirs {
            handle: u16::MAX,
            sample: widest
        }),
        56
    );
    let cursor = Presence::cursor(Some(SlotId::generate()), [0.1, 0.0, 0.05]).expect("in range");
    let ordinary = Datagram::Theirs {
        handle: 1,
        sample: Sample {
            seq: 7,
            presence: cursor,
        },
    };
    let n = encoded_len(&ordinary);
    assert!((20..=40).contains(&n), "{n} bytes");
    assert_eq!(cursor.metres(), [0.1, 0.0, 0.05]);
    assert_eq!(fixed([f64::NAN, 0.0, 0.0]), None);
    assert_eq!(fixed([3e6, 0.0, 0.0]), None);
    // Damaged datagrams do not decode.
    assert!(decode::<Datagram>(&[9]).is_err());
    assert!(decode::<Datagram>(&[1, 0, 0, 8, 0, 0, 0]).is_err());
}

/// Completion check 1: the visitor moves its view on its own; a pointer posed in a placement's
/// frame moves with it; opting out and disconnecting end presence, and the authored scene is
/// as it was.
#[test]
fn the_visitors_view_moves_on_its_own_and_disconnecting_ends_only_presence() {
    let (mut host, ids) = bracket_host();
    let mut editor = party(&mut host, Role::Editor, eye(0.0, -3.0, 1.5));
    let mut visitor = party(&mut host, Role::Visitor, eye(0.0, -2.0, 1.0));
    let entries = host.store().seen();
    let mut t = START;
    let run =
        |host: &mut MemHost, editor: &mut Party, visitor: &mut Party, frames: u32, t: &mut u64| {
            for _ in 0..frames {
                *t += FRAME;
                tick(host, &mut [&mut *editor, &mut *visitor], *t, &mut || false);
            }
        };

    // The editor points into Bracket assembly 1's frame and selects it; the visitor shows an
    // avatar where it stands.
    let pointer = Presence::cursor(Some(ids.first), [0.1, 0.0, 0.05])
        .expect("in range")
        .selecting(Some(ids.first));
    editor.sharing = Some(pointer);
    visitor.sharing = Some(avatar(&visitor.view));
    run(&mut host, &mut editor, &mut visitor, 20, &mut t);
    let seen = visitor.others.seen(t);
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (seen[0].frame, seen[0].selection, seen[0].shape),
        (Some(ids.first), Some(ids.first), Shape::Cursor)
    );
    assert!(near(sees(&visitor, t)[0], [0.1, 2.0, -0.95]));
    assert!(near(sees(&editor, t)[0], [0.0, 1.0, -0.5]));
    assert_eq!(host.relay().sharing(), 2);

    // The visitor moves its view into Bracket assembly 2's frame: what it sees changes, the
    // editor sends nothing, and its avatar follows its own view.
    let sent = editor.publisher.seq();
    visitor.view = Viewpoint {
        frame: Some(ids.second),
        eye: eye(0.0, -1.0, 0.5),
    };
    visitor.sharing = Some(avatar(&visitor.view));
    run(&mut host, &mut editor, &mut visitor, 15, &mut t);
    assert_eq!(editor.publisher.seq(), sent, "the editor sent nothing");
    assert!(near(sees(&visitor, t)[0], [-0.4, 1.0, -0.45]));
    assert!(near(sees(&editor, t)[0], [0.5, 2.0, -1.0]));
    assert_eq!(
        editor.view.eye,
        eye(0.0, -3.0, 1.5),
        "the editor's view is its own"
    );

    // Bracket assembly 1 moves on the reliable stream: the pointer, posed in its frame, moves
    // with it in the visitor's view, without a new sample.
    let shift = moved(host.store().document(), ids.first, 250);
    host.accept_local(&local(vec![shift], "move"))
        .expect("moved");
    for p in [&mut editor, &mut visitor] {
        deliver(&mut host, &p.who, &mut p.peer, &mut Wire::default()).expect("delivered");
    }
    run(&mut host, &mut editor, &mut visitor, 15, &mut t);
    assert_eq!(editor.publisher.seq(), sent, "no new sample");
    assert!(near(sees(&visitor, t)[0], [-0.15, 1.0, -0.45]));
    assert_eq!(host.store().seen(), entries + 1, "presence made no edit");

    // Opting out ends the pointer at once; sharing again brings it back.
    let bye = editor.publisher.bye().expect("was sharing");
    editor.sharing = None;
    let session = editor.peer.session().expect("a session");
    assert!(host.datagram(&editor.who, session, &bye, t));
    run(&mut host, &mut editor, &mut visitor, 1, &mut t);
    assert!(
        visitor.others.is_empty(),
        "the pointer left the visitor's view"
    );
    assert_eq!(host.relay().sharing(), 1);
    editor.sharing = Some(pointer);
    run(&mut host, &mut editor, &mut visitor, 15, &mut t);
    assert_eq!(visitor.others.len(), 1);

    // The visitor disconnects: its avatar leaves the editor's view at once, and the scene,
    // every placement and the editor's replica keep their state.
    let before = (
        host.store().seen(),
        host.store().revision(),
        host.store().document().clone(),
    );
    let replica = editor.peer.document().cloned();
    let session = visitor.peer.session().expect("a session");
    assert!(host.close(session));
    visitor.peer.disconnect();
    visitor.publisher.reset();
    visitor.others.clear();
    run(&mut host, &mut editor, &mut visitor, 1, &mut t);
    assert!(
        editor.others.is_empty(),
        "the avatar left the editor's view"
    );
    assert_eq!(host.relay().sharing(), 1);
    assert_eq!(
        (
            host.store().seen(),
            host.store().revision(),
            host.store().document().clone()
        ),
        before
    );
    assert_eq!(editor.peer.document().cloned(), replica);
    assert_eq!(host.store().seen(), entries + 1);
}

/// Completion check 2, lease: the visitor's process ends without a goodbye; its avatar is gone
/// from the editor's view within four seconds, whether the host's word that it is gone arrives
/// or is lost. Its reliable session and the document are untouched.
#[test]
fn a_visitor_ended_without_a_goodbye_is_gone_within_four_seconds() {
    for gone_lost in [false, true] {
        let (mut host, _) = bracket_host();
        let mut editor = party(&mut host, Role::Editor, eye(0.0, -3.0, 1.5));
        let mut visitor = party(&mut host, Role::Visitor, eye(0.0, -2.0, 1.0));
        let entries = host.store().seen();
        visitor.sharing = Some(avatar(&visitor.view));
        let mut t = START;
        for _ in 0..300 {
            t += FRAME;
            tick(&mut host, &mut [&mut editor, &mut visitor], t, &mut || {
                false
            });
        }
        assert_eq!(editor.others.len(), 1, "heartbeats keep the avatar");

        let ended = t;
        visitor.ended = true;
        let mut lose = || gone_lost;
        let mut gone = None;
        while t < ended + 10_000 {
            t += FRAME;
            tick(&mut host, &mut [&mut editor, &mut visitor], t, &mut lose);
            if editor.others.is_empty() {
                gone = Some(t);
                break;
            }
        }
        let gone = gone.expect("the avatar went");
        assert!(gone > ended + FRAME, "not before its lease ran out");
        assert!(
            gone - ended <= 4_000,
            "gone after {} ms (Gone lost: {gone_lost})",
            gone - ended
        );
        assert!(gone - ended <= EXPIRY + FRAME);
        assert_eq!(host.relay().sharing(), 0);
        assert_eq!(
            host.participants().len(),
            2,
            "the reliable session is untouched"
        );
        assert_eq!(host.store().seen(), entries);
    }
}

/// Completion check 2, loss: with one datagram in a hundred dropped, both ways, a pointer moving
/// at a metre a second is shown on a continuous path: exactly where it was 150 ms before at
/// every frame, never a jump nor a stall.
#[test]
fn motion_stays_continuous_with_one_datagram_in_a_hundred_dropped() {
    let (mut host, ids) = bracket_host();
    let mut editor = party(&mut host, Role::Editor, eye(0.0, -3.0, 1.5));
    let mut visitor = party(&mut host, Role::Visitor, Pose::IDENTITY);
    let mut legs = 0u64;
    let mut dropped = 0u64;
    let mut lose = || {
        legs += 1;
        let drop = legs % 100 == 50;
        if drop {
            dropped += 1;
        }
        drop
    };
    let mut shown: Vec<(u64, f64)> = Vec::new();
    for k in 1..=6_000u64 {
        let now = START + k * 1_000 / 60;
        let x = (now - START) as f64 / 1_000.0;
        editor.sharing = Some(Presence::cursor(Some(ids.first), [x, 0.0, 0.0]).expect("in range"));
        tick(&mut host, &mut [&mut editor, &mut visitor], now, &mut lose);
        if let Some(s) = visitor.others.seen(now).first() {
            assert_eq!(s.frame, Some(ids.first));
            shown.push((now, s.metres[0]));
        }
    }
    assert!(dropped >= 100, "{dropped} of {legs} datagrams dropped");
    assert_eq!(visitor.others.stale(), 0);
    let warm: Vec<&(u64, f64)> = shown
        .iter()
        .filter(|(now, _)| *now >= START + DELAY + 100)
        .collect();
    assert!(warm.len() > 5_000);
    for (now, x) in &warm {
        let expected = (now - DELAY - START) as f64 / 1_000.0;
        assert!((x - expected).abs() < 1e-9, "at {now}: {x} for {expected}");
    }
    for pair in warm.windows(2) {
        let step = pair[1].1 - pair[0].1;
        assert!(
            (0.016 - 1e-9..=0.017 + 1e-9).contains(&step),
            "a step of {step} m at {}",
            pair[1].0
        );
    }
}

/// A sample that arrives after a newer one, or twice, is dropped: the path shown only moves
/// forward.
#[test]
fn a_reordered_or_duplicated_sample_is_dropped() {
    let slot = SlotId::generate();
    let theirs = |seq: u16| {
        encode(&Datagram::Theirs {
            handle: 3,
            sample: Sample {
                seq,
                presence: Presence::cursor(Some(slot), [f64::from(seq) / 100.0, 0.0, 0.0])
                    .expect("in range"),
            },
        })
    };
    let mut others = Others::new();
    let mut t = START;
    for seq in [1u16, 2, 3, 4, 6, 5, 6, 7, 8] {
        t += 50;
        others.receive(&theirs(seq), t);
    }
    assert_eq!(others.stale(), 2, "the late 5 and the second 6");
    let mut last = f64::MIN;
    for now in (START..t + 300).step_by(10) {
        if let Some(s) = others.seen(now).first() {
            assert!(s.metres[0] >= last, "back to {} at {now}", s.metres[0]);
            last = s.metres[0];
        }
    }
    assert!((last - 0.08).abs() < 1e-9);
    assert!(newer(0, u16::MAX) && !newer(u16::MAX, 0) && !newer(5, 5));
    assert!(others.receive(&encode(&Datagram::Gone { handle: 3 }), t));
    assert!(others.is_empty());
}

/// Presence is taken only from an open session the policy admits now, within the document;
/// revocation ends it, and a peer cannot speak for the host.
#[test]
fn presence_is_taken_only_from_admitted_sessions_within_the_document() {
    let (mut host, ids) = bracket_host();
    let mut editor = party(&mut host, Role::Editor, eye(0.0, -3.0, 1.5));
    let mut visitor = party(&mut host, Role::Visitor, eye(0.0, -2.0, 1.0));
    let editing = editor.peer.session().expect("a session");
    let visiting = visitor.peer.session().expect("a session");
    let t = START;

    let mut outside = Publisher::new();
    let stray = Presence::cursor(Some(SlotId::generate()), [0.0; 3]).expect("in range");
    assert!(!covered(host.store().document(), &stray));
    let bytes = outside.publish(stray, t).expect("a sample");
    assert!(
        !host.datagram(&editor.who, editing, &bytes, t),
        "not a placement"
    );
    let own = Presence::cursor(Some(ids.first), [0.0; 3]).expect("in range");
    let bytes = Publisher::new().publish(own, t).expect("a sample");
    assert!(
        !host.datagram(&visitor.who, editing, &bytes, t),
        "not its session"
    );
    assert!(
        !host.datagram(&editor.who, editing, &[0; MAX_DATAGRAM], t),
        "too long"
    );
    let forged = encode(&Datagram::Gone { handle: 1 });
    assert!(
        !host.datagram(&editor.who, editing, &forged, t),
        "only the host says Gone"
    );
    assert!(host.datagrams().is_empty());

    visitor.sharing = Some(avatar(&visitor.view));
    let mut now = t;
    for _ in 0..20 {
        now += FRAME;
        tick(
            &mut host,
            &mut [&mut editor, &mut visitor],
            now,
            &mut || false,
        );
    }
    assert_eq!(editor.others.len(), 1);
    assert!(host.relay().handle(visiting).is_some());

    // Revoked, the visitor's session closes and its avatar goes with it.
    host.revoke(&visitor.who);
    now += FRAME;
    tick(
        &mut host,
        &mut [&mut editor, &mut visitor],
        now,
        &mut || false,
    );
    assert!(editor.others.is_empty());
    assert_eq!(host.relay().handle(visiting), None);
    let elsewhere = Viewpoint {
        frame: None,
        eye: eye(1.0, 0.0, 0.0),
    };
    let late = visitor
        .publisher
        .publish(avatar(&elsewhere), now + HEARTBEAT)
        .expect("a sample");
    assert!(!host.datagram(&visitor.who, visiting, &late, now + HEARTBEAT));
}

#[test]
fn a_visitors_pointer_and_timeout_do_not_change_moving_placements() {
    let (mut shared, ids) = bracket_host();
    let mut alone = hosted(shared.store().document().clone(), Policy::default());
    alone.set_visitors(true);
    let mut visitor = party(&mut shared, Role::Visitor, Pose::IDENTITY);
    for frame in 1..=360 {
        let now = START + FRAME * frame;
        visitor.ended = frame > 64;
        visitor.sharing =
            Some(Presence::cursor(Some(ids.first), [0.001 * frame as f64, 0., 0.]).unwrap());
        tick(&mut shared, &mut [&mut visitor], now, &mut || false);
        tick(&mut alone, &mut [], now, &mut || false);
        if frame == 64 {
            assert_eq!(shared.relay().sharing(), 1);
        }
        if frame % 12 == 0 {
            let op = moved(alone.store().document(), ids.first, i128::from(frame));
            let edit = local(vec![op], &format!("frame-{frame}"));
            alone.accept_local(&edit).unwrap();
            shared.accept_local(&edit).unwrap();
        }
        assert_eq!(shared.store().seen(), alone.store().seen());
        assert_eq!(shared.store().revision(), alone.store().revision());
        assert_eq!(shared.store().document(), alone.store().document());
    }
    assert_eq!(shared.relay().sharing(), 0);
}
