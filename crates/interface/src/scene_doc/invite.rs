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

use std::collections::BTreeSet;
use std::path::Path;

use lince_journal::codec::{decode, encode};
use lince_journal::model::ModelStore;
use lince_journal::model::share::{
    Answer, Ask, Host, Interest, Next, Peer, PeerError, Policy, Principal, Refused, Role,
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

/// One participant: who the transport says it is, its peer, and whether it has a session.
struct Side {
    principal: Principal,
    peer: Peer,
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
    for side in [s.editor.as_mut(), s.visitor.as_mut()]
        .into_iter()
        .flatten()
    {
        deliver(host, side).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A move of the placement in `slot` by `step_mm` along X, from where `doc` has it.
fn step(doc: &Document, slot: SlotId, step_mm: i128) -> Result<DocOp, String> {
    let from = doc.placements.get(&slot).ok_or(view::NOT_HOSTED)?.pose;
    let mut metres = from.coordinates();
    metres[0] = match metres[0].typed.and_then(|d| d.rescale(3)) {
        Some(d) => Coordinate::typed(Decimal {
            mantissa: d.mantissa + step_mm,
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
    Ok(State {
        host: Some(Host::new(store, policy)),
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
}
