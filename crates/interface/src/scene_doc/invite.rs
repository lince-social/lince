//! The Showoff's hosted tiny document (stage 010; the workspace components' `scene::invite`):
//! the Program's part.
//!
//! "Host the bracket assembly" starts a new store of `lince_scene::doc::bracket_assembly` in
//! the Program's data directory and hosts it (`lince_journal::model::share::Host`) privately:
//! editors may change Bracket assembly 1 only, and restricted visitors are off. The editor and
//! the visitor are peers (`share::Peer`) in this process, joined to the host by the bytes of a
//! reliable stream: every ask is encoded, served by the host as the principal the transport
//! authenticated, and its answer decoded by the peer, which fetches the chunks it lacks by hash.
//!
//! The editor is an identified person invited by name. The visitor can be invited only once
//! visitors are allowed, sees the public projection (no Record), and can disconnect and come
//! back: the section says what coming back moved beside the size of the whole projection.
//! "Revoke" holds a request each of them made just before, and "Deliver" serves them after the
//! revocation: both are refused and the document is unchanged.
//!
//! Stage 011: "Preflight a guest editor's entry" invites a third person as an editor and asks
//! the host what entering costs (`share::Ask::Preflight`), without joining; the guest assesses
//! the description against the budget the section declares (`Peer::assess`). Joining asks
//! once more, then compares the cost shown with the bytes the join moved. The host caps what
//! each principal downloads ([`GUEST_CAP`]). The guest's move whose receipt is lost is sent
//! again after a reconnect and answered with the first receipt.

use std::collections::BTreeSet;
use std::path::Path;

use lince_journal::codec::{decode, encode};
use lince_journal::model::ModelStore;
use lince_journal::model::share::{
    Admission, Answer, Ask, Assessment, Budget, Caps, Host, Interest, Next, Peer, PeerError,
    Policy, Principal, Profile, Refused, Role, Token,
};
use lince_scene::doc::{self, BracketAssembly, Coordinate, Decimal, DocOp, Document};
use lince_scene::ids::{RecordId, SlotId};
use lince_scene::pid::Pid;
use lince_workspace::scene::invite as view;

/// How far a move takes Bracket assembly 1 along X, in millimetres.
const STEP_MM: i128 = 100;
/// How far each of the ten moves takes it.
const SMALL_STEP_MM: i128 = 10;
/// How long an invitation stands, in milliseconds.
const LIFETIME: u64 = 3_600_000;
/// The chunk bytes the host lets each principal download, over all its sessions.
const GUEST_CAP: u64 = 1 << 20;
/// The guest's roomy budget: room for everything.
const ROOMY: Budget = Budget {
    network: 16 << 20,
    memory: 256 << 20,
    continuing: 64 << 20,
};

/// One participant: who the transport says it is, its peer, and whether it has a session.
struct Side {
    principal: Principal,
    peer: Peer,
}

/// The guest editor of stage 011: its invitation, its budget, what it saw before joining.
struct Guest {
    side: Side,
    token: Token,
    budget: view::Preset,
    assessment: Option<Assessment>,
    joined: bool,
    /// The join's request id.
    request: String,
}

/// What a session keeps of the hosted document.
#[derive(Default)]
pub(super) struct State {
    host: Option<Host>,
    /// Bracket assembly 1 (the editor's reach) and 2.
    brackets: Option<[SlotId; 2]>,
    editor: Option<Side>,
    visitor: Option<Side>,
    /// Requests made just before the revocation, waiting to be delivered.
    delayed: Vec<(Principal, Vec<u8>)>,
    revoked: bool,
    guest: Option<Guest>,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// Bytes moved both ways on the loopback stream, each frame with a four-byte length.
#[derive(Default)]
struct Wire {
    bytes: usize,
}

/// Sends `ask` from `side` and every ask its answers lead to, until the peer has nothing more
/// to ask.
fn send(
    host: &mut Host,
    side: &mut Side,
    ask: Vec<u8>,
    wire: &mut Wire,
) -> Result<Next, PeerError> {
    let mut ask = ask;
    loop {
        wire.bytes += ask.len() + 4;
        let answer = host.serve(&side.principal, &ask, now());
        wire.bytes += answer.len() + 4;
        match side.peer.receive(&answer)? {
            Next::Ask(next) => ask = next,
            other => return Ok(other),
        }
    }
}

/// Delivers what the host pushed to `side`.
fn deliver(host: &mut Host, side: &mut Side) -> Result<(), PeerError> {
    let Some(session) = side.peer.session() else {
        return Ok(());
    };
    for push in host.pushes(session) {
        if let Next::Ask(ask) = side.peer.receive(&push)? {
            send(host, side, ask, &mut Wire::default())?;
        }
    }
    Ok(())
}

/// Delivers the host's pushes to both participants.
fn deliver_all(s: &mut State) -> Result<(), String> {
    let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
    for side in [
        s.editor.as_mut(),
        s.visitor.as_mut(),
        s.guest.as_mut().map(|g| &mut g.side),
    ]
    .into_iter()
    .flatten()
    {
        deliver(host, side).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The budget `preset` declares; `full` is the whole projection's entry, in bytes.
fn declared(preset: view::Preset, full: u64) -> Budget {
    match preset {
        view::Preset::Roomy => ROOMY,
        view::Preset::Below => Budget {
            network: full.saturating_sub(1),
            ..ROOMY
        },
        view::Preset::Quiet => Budget {
            continuing: 0,
            ..ROOMY
        },
        view::Preset::Tiny => Budget {
            network: 64,
            ..ROOMY
        },
    }
}

/// What the guest decides, in words.
fn decision(a: &Assessment) -> String {
    match a.admission {
        Admission::Admit { profile } => view::admitted(profile.name()),
        Admission::Downgrade {
            profile,
            live,
            from,
        } => view::downgraded(profile.name(), live, from.words()),
        Admission::Partial { profile, from } => view::partial(profile.name(), from.words()),
        Admission::Refuse { from } => view::refused(from.words()),
    }
}

/// Asks the host what entering costs the guest now, and assesses it under its budget.
fn assess(host: &mut Host, guest: &mut Guest) -> Result<String, String> {
    let ask = guest.side.peer.preflight(Some(&guest.token));
    let answer = host.serve(&guest.side.principal, &ask, now());
    let description = match guest.side.peer.receive(&answer) {
        Ok(Next::Described(description)) => description,
        Ok(_) => return Err("The host answered the preflight out of turn.".into()),
        Err(e) => return Err(e.to_string()),
    };
    let peer = &guest.side.peer;
    let probe = peer.assess(&description, Some(&guest.token), &guest.request, &ROOMY);
    let full = probe.cards.first().map_or(0, |c| c.most);
    let budget = declared(guest.budget, full);
    let assessment = peer.assess(&description, Some(&guest.token), &guest.request, &budget);
    let said = decision(&assessment);
    guest.assessment = Some(assessment);
    Ok(said)
}

/// The guest's entry, as the section shows it.
fn entry(host: &Host, guest: &Guest) -> Option<view::Entry> {
    let a = guest.assessment.as_ref()?;
    let first = a.cards.first()?;
    Some(view::Entry {
        costs: a
            .cards
            .iter()
            .map(|c| view::Cost {
                profile: c.profile.name(),
                chunks: c.chunks,
                published: c.published.bytes,
                download: c.download.bytes,
                reused: c.reused.bytes,
                memory: c.memory.bytes,
            })
            .collect(),
        per_edit: first.per_edit.bytes,
        measured: first.pushes,
        left: first.left,
        budget: guest.budget,
        decision: decision(a).into(),
        joined: guest.joined,
        account: host
            .account(&guest.side.principal)
            .map(|x| (x.charged, x.entries, x.edits)),
    })
}

/// The guest moves Bracket assembly 1; the receipt is lost with the connection; the guest
/// comes back and sends the move again. The log position of the first receipt.
fn guest_retry(s: &mut State) -> Result<u64, String> {
    let first = first(s)?;
    let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
    let guest = s.guest.as_mut().ok_or(view::NO_GUEST)?;
    if !guest.joined {
        return Err(view::GUEST_NOT_JOINED.into());
    }
    if guest
        .assessment
        .as_ref()
        .and_then(|a| a.admission.terms())
        .is_some_and(|(profile, _)| profile == Profile::Public)
    {
        return Err(view::GUEST_READ_ONLY.into());
    }
    let side = &mut guest.side;
    let doc = side.peer.document().ok_or(view::GUEST_NOT_JOINED)?;
    let op = step(doc, first, STEP_MM)?;
    let ask = side
        .peer
        .submit(&nucleus::new_uid("request"), vec![op])
        .ok_or(view::GUEST_NOT_JOINED)?;
    let lost = host.serve(&side.principal, &ask, now());
    let seq = match decode::<Answer>(&lost) {
        Ok(Answer::Receipt { seq, .. }) => seq,
        Ok(Answer::Refused(why)) => return Err(why.to_string()),
        _ => return Err("The guest's move was not answered with a receipt.".into()),
    };
    if let Some(session) = side.peer.session() {
        host.close(session);
    }
    side.peer.disconnect();
    let back = side.peer.join(None);
    send(host, side, back, &mut Wire::default()).map_err(|e| e.to_string())?;
    let mut again = None;
    for retry in side.peer.retry() {
        match send(host, side, retry, &mut Wire::default()) {
            Ok(Next::Receipt {
                seq,
                replayed: true,
                ..
            }) => again = Some(seq),
            Ok(_) => return Err("The guest's move was applied again.".into()),
            Err(e) => return Err(e.to_string()),
        }
    }
    if again != Some(seq) {
        return Err("The guest's retry did not get the first receipt.".into());
    }
    Ok(seq)
}

/// A move of the placement in `slot` by `step_mm` along X, from where `doc` has it.
pub(super) fn step(doc: &Document, slot: SlotId, step_mm: i128) -> Result<DocOp, String> {
    let from = doc.placements.get(&slot).ok_or(view::NOT_HOSTED)?.pose;
    let mut metres = from.coordinates();
    metres[0] = match metres[0].typed.and_then(|d| d.rescale(3)) {
        Some(d) => Coordinate::typed(Decimal {
            mantissa: d.mantissa.checked_add(step_mm).ok_or("Move exceeds the coordinate range")?,
            scale: 3,
        }),
        None => Coordinate::binary(metres[0].metres + step_mm as f64 / 1_000.0),
    };
    Ok(DocOp::Move {
        slot,
        from,
        to: from.moved_to(metres),
    })
}

fn participant(side: &Side, first: SlotId) -> view::Participant {
    let placement = side.peer.document().and_then(|d| d.placements.get(&first));
    view::Participant {
        revision: side
            .peer
            .revision()
            .map_or_else(|| "none".to_string(), |r| r.short())
            .into(),
        x: number(placement.map_or(0.0, |p| p.pose.metres()[0])).into(),
        record: placement.is_some_and(|p| p.record.is_some()),
        connected: side.peer.session().is_some(),
    }
}

pub(super) fn view(s: &State) -> view::View {
    let (Some(host), Some([first, _])) = (&s.host, s.brackets) else {
        return view::View::default();
    };
    view::View {
        host: Some(view::Host {
            revision: host.store().revision().short().into(),
            entries: host.store().seen(),
            sessions: host.participants().len(),
            visitors: host.policy().visitors,
            epoch: host.policy().epoch,
        }),
        editor: s.editor.as_ref().map(|side| participant(side, first)),
        visitor: s.visitor.as_ref().map(|side| participant(side, first)),
        revoked: s.revoked,
        entry: s.guest.as_ref().and_then(|guest| entry(host, guest)),
    }
}

fn host(dir: &Path) -> Result<State, String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let (example, BracketAssembly { first, second, .. }) = doc::bracket_assembly();
    let store = ModelStore::create_dir(dir, example).map_err(|e| e.to_string())?;
    let policy = Policy {
        ceiling: Some(BTreeSet::from([first])),
        ..Policy::default()
    };
    let caps = Caps {
        per_principal: Some(GUEST_CAP),
        total: None,
    };
    Ok(State {
        host: Some(Host::new(store, policy).with_caps(caps)),
        brackets: Some([first, second]),
        ..State::default()
    })
}

/// Joins a new participant with an invitation for `role`.
fn invite(s: &mut State, role: Role) -> Result<Side, String> {
    let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
    let (principal, invitee) = match role {
        Role::Visitor => (Principal::Visitor(Pid::generate()), None),
        _ => {
            let person = Pid::generate();
            (Principal::Identified(person), Some(person))
        }
    };
    let token = host
        .invite(role, invitee, now(), LIFETIME, 1)
        .map_err(|why| match why {
            Refused::VisitorsOff => view::VISITORS_ARE_OFF.to_string(),
            other => other.to_string(),
        })?;
    let mut side = Side {
        principal,
        peer: Peer::new(Interest::all()),
    };
    let ask = side.peer.join(Some(&token));
    send(host, &mut side, ask, &mut Wire::default()).map_err(|e| e.to_string())?;
    Ok(side)
}

/// The editor's edit of `ops`, sent and answered; the refusal as the host gave it.
fn editor_edit(s: &mut State, ops: Vec<DocOp>) -> Result<Result<(), Refused>, String> {
    let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
    let side = s.editor.as_mut().ok_or(view::NO_EDITOR)?;
    let ask = side
        .peer
        .edit(&nucleus::new_uid("request"), ops)
        .ok_or(view::NO_EDITOR)?;
    match send(host, side, ask, &mut Wire::default()) {
        Ok(_) => Ok(Ok(())),
        Err(PeerError::Refused(why)) => Ok(Err(why)),
        Err(e) => Err(e.to_string()),
    }
}

fn editor_document(s: &State) -> Result<&Document, String> {
    s.editor
        .as_ref()
        .and_then(|side| side.peer.document())
        .ok_or_else(|| view::NO_EDITOR.to_string())
}

fn first(s: &State) -> Result<SlotId, String> {
    s.brackets
        .map(|[first, _]| first)
        .ok_or_else(|| view::NOT_HOSTED.to_string())
}

/// Moves Bracket assembly 1 by `step_mm` as the editor; its X after.
fn editor_move(s: &mut State, step_mm: i128) -> Result<f64, String> {
    let first = first(s)?;
    let op = step(editor_document(s)?, first, step_mm)?;
    editor_edit(s, vec![op])?.map_err(|why| why.to_string())?;
    deliver_all(s)?;
    Ok(editor_document(s)?
        .placements
        .get(&first)
        .map_or(0.0, |p| p.pose.metres()[0]))
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Host => {
            // The store there is closed first: it holds the folder's lock.
            *s = State::default();
            *s = host(dir)?;
            Ok(view::HOSTED.into())
        }
        view::Action::InviteEditor => {
            let side = invite(s, Role::Editor)?;
            s.editor = Some(side);
            Ok(view::EDITOR_JOINED.into())
        }
        view::Action::Visitors(on) => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            host.set_visitors(*on);
            if *on {
                Ok(view::VISITORS_ALLOWED.into())
            } else {
                // Its session was closed with the policy's change.
                s.visitor = None;
                Ok(view::VISITORS_STOPPED.into())
            }
        }
        view::Action::InviteVisitor => {
            let side = invite(s, Role::Visitor)?;
            s.visitor = Some(side);
            Ok(view::VISITOR_JOINED.into())
        }
        view::Action::EditorMove => {
            let x = editor_move(s, STEP_MM)?;
            Ok(view::moved(&number(x)))
        }
        view::Action::EditorMoveOther => {
            let other = s.brackets.ok_or(view::NOT_HOSTED)?[1];
            let op = step(editor_document(s)?, other, STEP_MM)?;
            match editor_edit(s, vec![op])? {
                Err(Refused::NotAllowed(_)) => Ok(view::OUTSIDE.into()),
                Err(why) => Err(why.to_string()),
                Ok(()) => Err("The editor changed Bracket assembly 2.".into()),
            }
        }
        view::Action::EditorBind => {
            let first = first(s)?;
            let from = editor_document(s)?
                .placements
                .get(&first)
                .and_then(|p| p.record);
            let bind = DocOp::Bind {
                slot: first,
                from,
                to: Some(RecordId::generate()),
            };
            editor_edit(s, vec![bind])?.map_err(|why| why.to_string())?;
            deliver_all(s)?;
            Ok(view::BOUND.into())
        }
        view::Action::EditorTen => {
            for _ in 0..10 {
                editor_move(s, SMALL_STEP_MM)?;
            }
            Ok(view::TEN.into())
        }
        view::Action::VisitorMove => {
            let first = first(s)?;
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let side = s.visitor.as_mut().ok_or(view::NO_VISITOR)?;
            let doc = side.peer.document().ok_or(view::NO_VISITOR)?;
            let op = step(doc, first, STEP_MM)?;
            let ask = side
                .peer
                .edit(&nucleus::new_uid("request"), vec![op])
                .ok_or(view::NO_VISITOR)?;
            match send(host, side, ask, &mut Wire::default()) {
                Err(PeerError::Refused(Refused::ReadOnly)) => Ok(view::READ_ONLY.into()),
                Err(e) => Err(e.to_string()),
                Ok(_) => Err("The visitor changed the document.".into()),
            }
        }
        view::Action::Disconnect => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let side = s.visitor.as_mut().ok_or(view::NO_VISITOR)?;
            if let Some(session) = side.peer.session() {
                host.close(session);
            }
            side.peer.disconnect();
            Ok(view::DISCONNECTED.into())
        }
        view::Action::Reconnect => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let side = s.visitor.as_mut().ok_or(view::NO_VISITOR)?;
            if side.peer.session().is_some() {
                return Err(view::ALREADY_CONNECTED.into());
            }
            let before = side.peer.received();
            let mut wire = Wire::default();
            let ask = side.peer.join(None);
            send(host, side, ask, &mut wire).map_err(|e| e.to_string())?;
            let after = side.peer.received();
            Ok(view::reconnected(
                after.ops - before.ops,
                after.chunks - before.chunks,
                wire.bytes,
                host.whole(Role::Visitor),
            ))
        }
        view::Action::Revoke => {
            let first = first(s)?;
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            if s.editor.is_none() && s.visitor.is_none() {
                return Err(view::NO_EDITOR.into());
            }
            let mut delayed = Vec::new();
            if let Some(side) = &s.editor
                && let Some(doc) = side.peer.document()
                && let Some(ask) = side.peer.edit(
                    &nucleus::new_uid("request"),
                    vec![step(doc, first, STEP_MM)?],
                )
            {
                delayed.push((side.principal.clone(), ask));
            }
            if let Some(side) = &s.visitor
                && let (Some(session), Some(revision)) = (side.peer.session(), side.peer.revision())
            {
                let ask = encode(&Ask::Fetch {
                    session,
                    hashes: vec![revision.0],
                });
                delayed.push((side.principal.clone(), ask));
            }
            for side in [s.editor.as_mut(), s.visitor.as_mut()]
                .into_iter()
                .flatten()
            {
                host.revoke(&side.principal);
                side.peer.disconnect();
            }
            s.delayed = delayed;
            s.revoked = true;
            Ok(view::REVOKED.into())
        }
        view::Action::Delayed => {
            if !s.revoked || s.delayed.is_empty() {
                return Err(view::NOTHING_DELAYED.into());
            }
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let before = (host.store().seen(), host.store().revision());
            let mut refused = 0;
            for (principal, ask) in std::mem::take(&mut s.delayed) {
                let answer = host.serve(&principal, &ask, now());
                if matches!(decode::<Answer>(&answer), Ok(Answer::Refused(_))) {
                    refused += 1;
                }
            }
            let after = (host.store().seen(), host.store().revision());
            if refused == 2 && before == after {
                Ok(view::DELAYED_REFUSED.into())
            } else {
                Err(format!(
                    "{refused} of the delayed requests were refused; the document {}.",
                    if before == after {
                        "is unchanged"
                    } else {
                        "changed"
                    }
                ))
            }
        }
        view::Action::Preflight => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            if s.guest.as_ref().is_some_and(|g| g.joined) {
                return Err(view::GUEST_ALREADY.into());
            }
            let mut guest = match s.guest.take() {
                Some(guest) => guest,
                None => {
                    let person = Pid::generate();
                    let token = host
                        .invite(Role::Editor, Some(person), now(), LIFETIME, 1)
                        .map_err(|why| why.to_string())?;
                    Guest {
                        side: Side {
                            principal: Principal::Identified(person),
                            peer: Peer::new(Interest::all()),
                        },
                        token,
                        budget: view::Preset::default(),
                        assessment: None,
                        joined: false,
                        request: nucleus::new_uid("join"),
                    }
                }
            };
            let said = assess(host, &mut guest);
            s.guest = Some(guest);
            Ok(view::preflighted(&said?))
        }
        view::Action::Budget(preset) => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let guest = s.guest.as_mut().ok_or(view::NO_GUEST)?;
            if guest.joined {
                return Err(view::GUEST_ALREADY.into());
            }
            guest.budget = *preset;
            let said = assess(host, guest)?;
            Ok(view::budgeted(*preset, &said))
        }
        view::Action::JoinGuest => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let guest = s.guest.as_mut().ok_or(view::NO_GUEST)?;
            if guest.joined {
                return Err(view::GUEST_ALREADY.into());
            }
            // Asked once more just before joining: the cost shown is what this join moves.
            assess(host, guest)?;
            let a = guest.assessment.as_ref().ok_or(view::NO_GUEST)?;
            let (Some(ask), Some(card), Some((profile, live))) =
                (a.join.clone(), a.chosen().cloned(), a.admission.terms())
            else {
                return Err(view::GUEST_REFUSED.into());
            };
            let mut wire = Wire::default();
            send(host, &mut guest.side, ask, &mut wire).map_err(|e| e.to_string())?;
            guest.joined = true;
            let transferred = u64::try_from(wire.bytes).unwrap_or(u64::MAX);
            let shown = card.download.bytes;
            Ok(view::joined(
                profile.name(),
                live,
                shown,
                transferred,
                shown.abs_diff(transferred) <= card.largest,
            ))
        }
        view::Action::GuestRetry => {
            let seq = guest_retry(s)?;
            deliver_all(s)?;
            Ok(view::retried(seq))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-010-{name}-{}-{}",
            std::process::id(),
            Pid::generate().ulid()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// The laboratory's showcase end to end: the editor changes Bracket assembly 1 and not 2;
    /// visitors only once allowed, without the Record; the visitor comes back after ten moves to
    /// operations only; revoked, the delayed requests change nothing.
    #[test]
    fn the_editor_and_the_visitor_join_come_back_and_are_revoked() {
        let dir = scratch("invite");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::InviteEditor, &dir),
            Err(view::NOT_HOSTED.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Host, &dir),
            Ok(view::HOSTED.into())
        );
        assert_eq!(
            run(&mut s, &view::Action::InviteEditor, &dir),
            Ok(view::EDITOR_JOINED.into())
        );
        assert_eq!(
            run(&mut s, &view::Action::InviteVisitor, &dir),
            Err(view::VISITORS_ARE_OFF.to_string())
        );
        run(&mut s, &view::Action::Visitors(true), &dir).expect("allowed");
        assert_eq!(
            run(&mut s, &view::Action::InviteVisitor, &dir),
            Ok(view::VISITOR_JOINED.into())
        );

        assert_eq!(
            run(&mut s, &view::Action::EditorMove, &dir),
            Ok(view::moved("0.1"))
        );
        assert_eq!(
            run(&mut s, &view::Action::EditorMoveOther, &dir),
            Ok(view::OUTSIDE.into())
        );
        assert_eq!(
            run(&mut s, &view::Action::EditorBind, &dir),
            Ok(view::BOUND.into())
        );
        assert_eq!(
            run(&mut s, &view::Action::VisitorMove, &dir),
            Ok(view::READ_ONLY.into())
        );
        let v = view(&s);
        let (editor, visitor) = (v.editor.expect("an editor"), v.visitor.expect("a visitor"));
        assert!(editor.record && !visitor.record);
        assert_eq!((&*editor.x, &*visitor.x), ("0.1", "0.1"));
        assert_eq!(v.host.expect("a host").entries, 2);

        run(&mut s, &view::Action::Disconnect, &dir).expect("disconnected");
        run(&mut s, &view::Action::EditorTen, &dir).expect("ten moves");
        let said = run(&mut s, &view::Action::Reconnect, &dir).expect("reconnected");
        assert!(
            said.starts_with("Reconnected the visitor: 10 operations and 0 chunks in "),
            "{said}"
        );
        assert_eq!(&*view(&s).visitor.expect("a visitor").x, "0.2");

        assert_eq!(
            run(&mut s, &view::Action::Revoke, &dir),
            Ok(view::REVOKED.into())
        );
        assert_eq!(
            run(&mut s, &view::Action::Delayed, &dir),
            Ok(view::DELAYED_REFUSED.into())
        );
        let v = view(&s);
        assert_eq!(v.host.expect("a host").sessions, 0);
        assert!(v.revoked);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stage 011's showcase: the guest editor's entry is preflighted under each budget (ready,
    /// a lower profile, no live updates, refused); joining moves the bytes shown to within one
    /// chunk; its move whose receipt is lost is applied once.
    #[test]
    fn the_guest_sees_the_cost_before_joining_and_its_retry_is_applied_once() {
        let dir = scratch("entry");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::Preflight, &dir),
            Err(view::NOT_HOSTED.to_string())
        );
        run(&mut s, &view::Action::Host, &dir).expect("hosted");
        run(&mut s, &view::Action::InviteEditor, &dir).expect("an editor");
        run(&mut s, &view::Action::EditorBind, &dir).expect("a Record bound");
        assert_eq!(
            run(&mut s, &view::Action::JoinGuest, &dir),
            Err(view::NO_GUEST.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Preflight, &dir),
            Ok(view::preflighted(&view::admitted("full")))
        );
        let entry = view(&s).entry.expect("an entry");
        assert_eq!(
            entry.costs.len(),
            2,
            "the whole projection and the public one"
        );
        assert!(entry.costs[1].download < entry.costs[0].download);
        assert_eq!(entry.left, Some(GUEST_CAP));
        assert!(!entry.joined && entry.account.is_none());

        let budget = view::Action::Budget;
        assert_eq!(
            run(&mut s, &budget(view::Preset::Below), &dir),
            Ok(view::budgeted(
                view::Preset::Below,
                &view::downgraded("public", true, "the network budget")
            ))
        );
        assert_eq!(
            run(&mut s, &budget(view::Preset::Quiet), &dir),
            Ok(view::budgeted(
                view::Preset::Quiet,
                &view::partial("full", "the continuing budget")
            ))
        );
        assert_eq!(
            run(&mut s, &budget(view::Preset::Tiny), &dir),
            Ok(view::budgeted(
                view::Preset::Tiny,
                &view::refused("the network budget")
            ))
        );
        assert_eq!(
            run(&mut s, &view::Action::JoinGuest, &dir),
            Err(view::GUEST_REFUSED.to_string())
        );
        run(&mut s, &budget(view::Preset::Roomy), &dir).expect("roomy");
        let said = run(&mut s, &view::Action::JoinGuest, &dir).expect("joined");
        assert!(
            said.starts_with(
                "The guest joined with the full profile and live updates. Shown and transferred bytes agree within one chunk: "
            ),
            "{said}"
        );
        let entry = view(&s).entry.expect("an entry");
        assert!(entry.joined);
        let (charged, entries, edits) = entry.account.expect("an account");
        assert!(charged > 0);
        assert_eq!((entries, edits), (1, 0));

        let before = view(&s).host.expect("a host").entries;
        assert_eq!(
            run(&mut s, &view::Action::GuestRetry, &dir),
            Ok(view::retried(before + 1))
        );
        let v = view(&s);
        assert_eq!(v.host.expect("a host").entries, before + 1, "applied once");
        assert_eq!(
            v.entry
                .expect("an entry")
                .account
                .map(|(_, _, edits)| edits),
            Some(1)
        );
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
