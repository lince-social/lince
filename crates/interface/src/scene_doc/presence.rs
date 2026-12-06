//! The Showoff's shared pointers (stage 015; the workspace components' `scene::presence`): the
//! Program's part.
//!
//! "Host the bracket assembly for an editor and a visitor" starts a new store of
//! `lince_scene::doc::bracket_assembly` in the Program's data directory, hosts it
//! (`lince_journal::model::share::Host`) with restricted visitors allowed, and joins an
//! identified editor and a visitor through invitations, as loopback peers joined by the bytes of
//! a reliable stream (stage 010). Beside that stream each participant may share a presence
//! (`share::presence`): a pointer or an avatar in a frame of the document, published on change
//! with a heartbeat as datagrams of under 64 bytes, relayed by the host and shown by the other
//! participant from its own view, interpolated.
//!
//! Presence runs on the laboratory's own clock, advanced a frame of 16 ms at a time, so every
//! run shows the same numbers; the link between the peers and the host drops one datagram in a
//! hundred while the editor's pointer glides. Presence never reaches the store: disconnecting
//! the visitor checks that the scene kept its log position and revision.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use lince_journal::model::ModelStore;
use lince_journal::model::share::presence::{EXPIRY, apparent, fixed};
use lince_journal::model::share::{
    Host, Interest, Next, Others, Peer, PeerError, Policy, Presence, Principal, Publisher, Role,
    Shape, Viewpoint,
};
use lince_scene::doc::{self, BracketAssembly, Coordinate, Decimal, DocOp, Document, Pose};
use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;
use lince_workspace::scene::presence as view;

/// How long an invitation stands, in milliseconds.
const LIFETIME: u64 = 3_600_000;
/// One frame of the presence clock, in milliseconds.
const FRAME_MS: u64 = 16;
/// Frames run after each action, so what was sent is shown: past the receiver's delay.
const SETTLE: u32 = 20;
/// The editor's pointer glides for ten seconds of the presence clock.
const GLIDE_FRAMES: u64 = 625;
/// How fast it glides along Bracket assembly 1's X, in metres a second.
const GLIDE_SPEED: f64 = 0.2;
/// The link drops one datagram in this many while the pointer glides.
const LOSS: u64 = 100;
/// How far a move takes Bracket assembly 1 along X, in millimetres.
const STEP_MM: i128 = 100;
/// Where the editor points, in Bracket assembly 1's frame.
const POINTER: [f64; 3] = [0.1, 0.0, 0.05];
/// Where each participant's view stands, in the root frame; the visitor's after it moves, in
/// Bracket assembly 2's frame.
const EDITOR_EYE: [f64; 3] = [0.0, -3.0, 1.5];
const VISITOR_EYE: [f64; 3] = [0.0, -2.0, 1.0];
const VISITOR_MOVED: [f64; 3] = [0.0, -1.0, 0.5];

/// One participant: who the transport says it is, its replica, what it shares and sees.
struct Side {
    principal: Principal,
    peer: Peer,
    publisher: Publisher,
    others: Others,
    /// Its own view: never sent.
    view: Viewpoint,
    /// What it opted to share.
    sharing: Option<Presence>,
    /// Its last sample: sequence number and bytes on the wire.
    last: Option<(u16, usize)>,
}

/// The link between the peers and the host: it drops one datagram in [`LOSS`] while lossy.
#[derive(Default)]
struct Link {
    lossy: bool,
    count: u64,
    dropped: u64,
}

impl Link {
    fn pass(&mut self) -> bool {
        self.count = self.count.saturating_add(1);
        if self.lossy && self.count % LOSS == 0 {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        true
    }
}

/// What a session keeps of the shared pointers.
#[derive(Default)]
pub(super) struct State {
    host: Option<Host>,
    /// Bracket assembly 1 and 2.
    brackets: Option<[SlotId; 2]>,
    editor: Option<Side>,
    visitor: Option<Side>,
    /// The presence clock, in milliseconds.
    clock: u64,
    link: Link,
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

fn triple(m: [f64; 3]) -> String {
    m.map(number).join(", ")
}

fn eye(m: [f64; 3]) -> Pose {
    Pose::at(m.map(Coordinate::binary))
}

/// A placement by name.
fn name(slot: SlotId, brackets: [SlotId; 2]) -> &'static str {
    if slot == brackets[0] {
        "Bracket assembly 1"
    } else if slot == brackets[1] {
        "Bracket assembly 2"
    } else {
        "another placement"
    }
}

/// "Bracket assembly 1's frame", "the root frame".
fn frame_words(frame: Option<SlotId>, brackets: [SlotId; 2]) -> String {
    match frame {
        None => "the root frame".into(),
        Some(slot) => format!("{}'s frame", name(slot, brackets)),
    }
}

/// A lightweight avatar standing at the eye of `view`.
fn avatar(view: &Viewpoint) -> Option<Presence> {
    Some(Presence {
        frame: view.frame,
        at: fixed(view.eye.metres())?,
        shape: Shape::Avatar { heading: 0 },
        selection: None,
    })
}

/// Sends `ask` from `side` and every ask its answers lead to, until the peer has nothing more
/// to ask.
fn send(host: &mut Host, side: &mut Side, ask: Vec<u8>) -> Result<Next, PeerError> {
    let mut ask = ask;
    loop {
        let answer = host.serve(&side.principal, &ask, now());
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
            send(host, side, ask)?;
        }
    }
    Ok(())
}

/// One frame of the presence clock: each participant publishes what it shares, the host
/// relays and expires, and the link carries the datagrams both ways (or drops one).
fn tick(s: &mut State) {
    s.clock = s.clock.saturating_add(FRAME_MS);
    let now = s.clock;
    let Some(host) = s.host.as_mut() else {
        return;
    };
    for side in [s.editor.as_mut(), s.visitor.as_mut()]
        .into_iter()
        .flatten()
    {
        let (Some(presence), Some(session)) = (side.sharing, side.peer.session()) else {
            continue;
        };
        if let Some(bytes) = side.publisher.publish(presence, now) {
            side.last = Some((side.publisher.seq(), bytes.len()));
            if s.link.pass() {
                host.datagram(&side.principal, session, &bytes, now);
            }
        }
    }
    host.expire(now);
    for (to, bytes) in host.datagrams() {
        if !s.link.pass() {
            continue;
        }
        for side in [s.editor.as_mut(), s.visitor.as_mut()]
            .into_iter()
            .flatten()
        {
            if side.peer.session() == Some(to) {
                side.others.receive(&bytes, now);
            }
        }
    }
    for side in [s.editor.as_mut(), s.visitor.as_mut()]
        .into_iter()
        .flatten()
    {
        side.others.expire(now);
    }
}

fn settle(s: &mut State) {
    for _ in 0..SETTLE {
        tick(s);
    }
}

/// Where `side` sees the others now, from its own view: shape, selection and metres along its
/// eye's axes.
fn sees(side: &Side, clock: u64) -> Vec<(Shape, Option<SlotId>, [f64; 3])> {
    let Some(doc) = side.peer.document() else {
        return Vec::new();
    };
    side.others
        .seen(clock)
        .iter()
        .filter_map(|seen| {
            let at = apparent(doc, seen.frame, seen.metres, &side.view)?;
            Some((seen.shape, seen.selection, at))
        })
        .collect()
}

fn participant(
    side: &Side,
    other: &'static str,
    brackets: [SlotId; 2],
    clock: u64,
) -> view::Participant {
    let shared = side.sharing.map(|p| view::Shared {
        what: p.shape.name(),
        frame: frame_words(p.frame, brackets).into(),
        at: triple(p.metres()).into(),
        selects: p.selection.map(|slot| Arc::from(name(slot, brackets))),
        seq: side.last.map_or(0, |l| l.0),
        bytes: side.last.map_or(0, |l| l.1),
    });
    view::Participant {
        connected: side.peer.session().is_some(),
        shared,
        eye: format!(
            "{} at {} m",
            frame_words(side.view.frame, brackets),
            triple(side.view.eye.metres())
        )
        .into(),
        sees: sees(side, clock)
            .into_iter()
            .map(|(shape, selection, at)| view::Apparent {
                who: other,
                what: shape.name(),
                at: triple(at).into(),
                selects: selection.map(|slot| Arc::from(name(slot, brackets))),
            })
            .collect(),
    }
}

pub(super) fn view(s: &State) -> view::View {
    let (Some(host), Some(brackets)) = (&s.host, s.brackets) else {
        return view::View::default();
    };
    view::View {
        host: Some(view::Host {
            entries: host.store().seen(),
            sessions: host.participants().len(),
            sharing: host.relay().sharing(),
            revision: host.store().revision().short().into(),
        }),
        editor: s
            .editor
            .as_ref()
            .map(|side| participant(side, "visitor", brackets, s.clock)),
        visitor: s
            .visitor
            .as_ref()
            .map(|side| participant(side, "editor", brackets, s.clock)),
    }
}

/// Joins a new participant of `role` with an invitation, its view at `at` in the root frame.
fn join(host: &mut Host, role: Role, at: [f64; 3]) -> Result<Side, String> {
    let (principal, invitee) = match role {
        Role::Visitor => (Principal::Visitor(Pid::generate()), None),
        _ => {
            let person = Pid::generate();
            (Principal::Identified(person), Some(person))
        }
    };
    let token = host
        .invite(role, invitee, now(), LIFETIME, 1)
        .map_err(|why| why.to_string())?;
    let mut side = Side {
        principal,
        peer: Peer::new(Interest::all()),
        publisher: Publisher::new(),
        others: Others::new(),
        view: Viewpoint {
            frame: None,
            eye: eye(at),
        },
        sharing: None,
        last: None,
    };
    let ask = side.peer.join(Some(&token));
    send(host, &mut side, ask).map_err(|e| e.to_string())?;
    Ok(side)
}

fn hosted(dir: &Path) -> Result<State, String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let (example, BracketAssembly { first, second, .. }) = doc::bracket_assembly();
    let store = ModelStore::create_dir(dir, example).map_err(|e| e.to_string())?;
    let policy = Policy {
        ceiling: Some(BTreeSet::from([first])),
        visitors: true,
        ..Policy::default()
    };
    let mut host = Host::new(store, policy);
    let editor = join(&mut host, Role::Editor, EDITOR_EYE)?;
    let visitor = join(&mut host, Role::Visitor, VISITOR_EYE)?;
    Ok(State {
        host: Some(host),
        brackets: Some([first, second]),
        editor: Some(editor),
        visitor: Some(visitor),
        ..State::default()
    })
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

fn brackets(s: &State) -> Result<[SlotId; 2], String> {
    s.brackets.ok_or_else(|| view::NOT_HOSTED.to_string())
}

/// The visitor, connected.
fn connected(s: &mut State) -> Result<&mut Side, String> {
    s.host.as_ref().ok_or(view::NOT_HOSTED)?;
    match s.visitor.as_mut() {
        Some(side) if side.peer.session().is_some() => Ok(side),
        _ => Err(view::NOT_CONNECTED.into()),
    }
}

/// The editor's pointer glides along Bracket assembly 1's X for ten seconds over a link that
/// drops one datagram in a hundred; the visitor's view of it, frame by frame. The samples
/// sent, the datagrams dropped, the largest step in millimetres a frame, and whether the
/// motion stayed continuous.
fn glide(s: &mut State) -> Result<(u64, u64, f64, bool), String> {
    connected(s)?;
    let editor = s.editor.as_ref().ok_or(view::NOT_HOSTED)?;
    let start = editor.sharing.ok_or(view::NOT_SHARING)?;
    let seq = editor.publisher.seq();
    let dropped = s.link.dropped;
    let from = start.metres();
    s.link.lossy = true;
    let mut last: Option<f64> = None;
    let mut largest = 0.0f64;
    let mut vanished = false;
    for i in 1..=GLIDE_FRAMES {
        let t = (i * FRAME_MS) as f64 / 1_000.0;
        let at = fixed([from[0] + GLIDE_SPEED * t, from[1], from[2]]);
        if let (Some(at), Some(editor)) = (at, s.editor.as_mut()) {
            editor.sharing = Some(Presence { at, ..start });
        }
        tick(s);
        let clock = s.clock;
        let x = s.visitor.as_ref().and_then(|side| {
            sees(side, clock)
                .into_iter()
                .find(|(shape, ..)| *shape == Shape::Cursor)
                .map(|(.., at)| at[0])
        });
        match (x, last) {
            (Some(x), Some(before)) => largest = largest.max((x - before).abs() * 1_000.0),
            (None, _) => vanished = true,
            _ => {}
        }
        if x.is_some() {
            last = x;
        }
    }
    s.link.lossy = false;
    settle(s);
    let sent = s
        .editor
        .as_ref()
        .map_or(0, |e| e.publisher.seq().wrapping_sub(seq));
    let expected = GLIDE_SPEED * FRAME_MS as f64;
    let continuous = !vanished && largest <= 2.0 * expected + 1.0;
    Ok((
        u64::from(sent),
        s.link.dropped.saturating_sub(dropped),
        largest,
        continuous,
    ))
}

/// The visitor's process ends without a goodbye: it sends nothing more. The milliseconds until
/// its avatar left the editor's view; then the host's transport notices the connection is gone.
fn end(s: &mut State) -> Result<u64, String> {
    let side = connected(s)?;
    if side.sharing.is_none() {
        return Err(view::VISITOR_NOT_SHARING.into());
    }
    side.sharing = None;
    let ended = s.clock;
    let mut gone = None;
    while s.clock < ended.saturating_add(EXPIRY.saturating_mul(3)) {
        tick(s);
        if s.editor.as_ref().is_some_and(|e| e.others.is_empty()) {
            gone = Some(s.clock.saturating_sub(ended));
            break;
        }
    }
    let gone = gone.ok_or("The visitor's avatar outlived its lease.")?;
    let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
    if let Some(side) = s.visitor.as_mut() {
        if let Some(session) = side.peer.session() {
            host.close(session);
        }
        side.peer.disconnect();
        side.publisher.reset();
        side.others.clear();
        side.last = None;
    }
    settle(s);
    Ok(gone)
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Host => {
            // The store there is closed first: it holds the folder's lock.
            *s = State::default();
            *s = hosted(dir)?;
            Ok(view::HOSTED.into())
        }
        view::Action::EditorShare => {
            let [first, _] = brackets(s)?;
            let editor = s.editor.as_mut().ok_or(view::NOT_HOSTED)?;
            let pointer = Presence::cursor(Some(first), POINTER)
                .ok_or(view::NOT_HOSTED)?
                .selecting(Some(first));
            editor.sharing = Some(pointer);
            settle(s);
            Ok(view::EDITOR_SHARED.into())
        }
        view::Action::EditorStop => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let editor = s.editor.as_mut().ok_or(view::NOT_HOSTED)?;
            if editor.sharing.take().is_none() {
                return Err(view::NOT_SHARING.into());
            }
            editor.last = None;
            if let (Some(bye), Some(session)) = (editor.publisher.bye(), editor.peer.session())
                && s.link.pass()
            {
                host.datagram(&editor.principal, session, &bye, s.clock);
            }
            settle(s);
            if s.visitor.as_ref().is_some_and(|v| {
                sees(v, s.clock)
                    .iter()
                    .any(|(shape, ..)| *shape == Shape::Cursor)
            }) {
                return Err("The visitor still sees the editor's pointer.".into());
            }
            Ok(view::STOPPED.into())
        }
        view::Action::EditorMove => {
            let [first, _] = brackets(s)?;
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let editor = s.editor.as_mut().ok_or(view::NOT_HOSTED)?;
            if editor.sharing.is_none() {
                return Err(view::NOT_SHARING.into());
            }
            let doc = editor.peer.document().ok_or(view::NOT_HOSTED)?;
            let op = step(doc, first, STEP_MM)?;
            let ask = editor
                .peer
                .edit(&nucleus::new_uid("request"), vec![op])
                .ok_or(view::NOT_HOSTED)?;
            send(host, editor, ask).map_err(|e| e.to_string())?;
            for side in [s.editor.as_mut(), s.visitor.as_mut()]
                .into_iter()
                .flatten()
            {
                deliver(host, side).map_err(|e| e.to_string())?;
            }
            settle(s);
            Ok(view::FRAME_MOVED.into())
        }
        view::Action::Glide => {
            let (samples, dropped, largest, continuous) = glide(s)?;
            Ok(view::glided(samples, dropped, largest, continuous))
        }
        view::Action::VisitorShare => {
            let side = connected(s)?;
            side.sharing = avatar(&side.view);
            settle(s);
            Ok(view::VISITOR_SHARED.into())
        }
        view::Action::VisitorView => {
            let [_, second] = brackets(s)?;
            let side = connected(s)?;
            side.view = Viewpoint {
                frame: Some(second),
                eye: eye(VISITOR_MOVED),
            };
            if side.sharing.is_some() {
                // Its avatar stands where its view stands.
                side.sharing = avatar(&side.view);
            }
            settle(s);
            Ok(view::VIEW_MOVED.into())
        }
        view::Action::Disconnect => {
            connected(s)?;
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let before = (host.store().seen(), host.store().revision());
            if let Some(side) = s.visitor.as_mut() {
                if let Some(session) = side.peer.session() {
                    host.close(session);
                }
                side.peer.disconnect();
                side.publisher.reset();
                side.others.clear();
                side.sharing = None;
                side.last = None;
            }
            settle(s);
            if s.editor.as_ref().is_some_and(|e| !e.others.is_empty()) {
                return Err("The editor still sees the visitor's avatar.".into());
            }
            let host = s.host.as_ref().ok_or(view::NOT_HOSTED)?;
            let after = (host.store().seen(), host.store().revision());
            if before != after {
                return Err("Presence changed the scene.".into());
            }
            Ok(view::disconnected(after.0, &after.1.short()))
        }
        view::Action::Reconnect => {
            let host = s.host.as_mut().ok_or(view::NOT_HOSTED)?;
            let side = s.visitor.as_mut().ok_or(view::NOT_HOSTED)?;
            if side.peer.session().is_some() {
                return Err(view::ALREADY_CONNECTED.into());
            }
            let ask = side.peer.join(None);
            send(host, side, ask).map_err(|e| e.to_string())?;
            side.sharing = avatar(&side.view);
            settle(s);
            Ok(view::RECONNECTED.into())
        }
        view::Action::End => {
            let gone = end(s)?;
            Ok(view::ended(gone))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-015-{name}-{}-{}",
            std::process::id(),
            Pid::generate().ulid()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// The laboratory's showcase end to end: each participant sees the other from its own
    /// view; the visitor's view moves on its own; the pointer follows its frame and glides
    /// continuously over a lossy link; opting out, disconnecting and ending without a goodbye
    /// each end a presence, and the scene keeps its state.
    #[test]
    fn the_editor_and_the_visitor_see_each_other_from_their_own_views() {
        let dir = scratch("presence");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::EditorShare, &dir),
            Err(view::NOT_HOSTED.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Host, &dir),
            Ok(view::HOSTED.into())
        );
        assert_eq!(
            run(&mut s, &view::Action::EditorShare, &dir),
            Ok(view::EDITOR_SHARED.into())
        );
        let seen = |s: &State| {
            view(s)
                .visitor
                .expect("a visitor")
                .sees
                .first()
                .map(|a| a.at.to_string())
        };
        assert_eq!(seen(&s).as_deref(), Some("0.1, 2, -0.95"));
        let v = view(&s);
        let shared = v.editor.expect("an editor").shared.expect("a pointer");
        assert!(
            shared.bytes > 0 && shared.bytes < 64,
            "{} bytes",
            shared.bytes
        );
        assert_eq!(v.host.expect("a host").sharing, 1);

        assert_eq!(
            run(&mut s, &view::Action::VisitorShare, &dir),
            Ok(view::VISITOR_SHARED.into())
        );
        let editor_sees = |s: &State| {
            view(s)
                .editor
                .expect("an editor")
                .sees
                .first()
                .map(|a| a.at.to_string())
        };
        assert_eq!(editor_sees(&s).as_deref(), Some("0, 1, -0.5"));

        assert_eq!(
            run(&mut s, &view::Action::VisitorView, &dir),
            Ok(view::VIEW_MOVED.into())
        );
        assert_eq!(seen(&s).as_deref(), Some("-0.4, 1, -0.45"));
        assert_eq!(editor_sees(&s).as_deref(), Some("0.5, 2, -1"));

        assert_eq!(
            run(&mut s, &view::Action::EditorMove, &dir),
            Ok(view::FRAME_MOVED.into())
        );
        assert_eq!(seen(&s).as_deref(), Some("-0.3, 1, -0.45"));

        let said = run(&mut s, &view::Action::Glide, &dir).expect("glided");
        assert!(
            said.starts_with(
                "The editor's pointer moved for ten seconds and the visitor saw continuous motion: 625 samples, "
            ),
            "{said}"
        );
        assert_eq!(seen(&s).as_deref(), Some("1.7, 1, -0.45"));

        assert_eq!(
            run(&mut s, &view::Action::EditorStop, &dir),
            Ok(view::STOPPED.into())
        );
        assert_eq!(seen(&s), None);
        run(&mut s, &view::Action::EditorShare, &dir).expect("shared again");

        let said = run(&mut s, &view::Action::Disconnect, &dir).expect("disconnected");
        assert!(
            said.starts_with("The visitor disconnected: its avatar left the editor's view. The scene kept 1 entry and revision "),
            "{said}"
        );
        assert_eq!(editor_sees(&s), None);
        assert_eq!(
            run(&mut s, &view::Action::Disconnect, &dir),
            Err(view::NOT_CONNECTED.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Reconnect, &dir),
            Ok(view::RECONNECTED.into())
        );
        assert_eq!(editor_sees(&s).as_deref(), Some("0.5, 2, -1"));

        let said = run(&mut s, &view::Action::End, &dir).expect("ended");
        assert!(
            said.starts_with(
                "The visitor ended without a goodbye: its avatar left the editor's view after "
            ) && said.ends_with(", within the four-second lease."),
            "{said}"
        );
        let v = view(&s);
        assert_eq!(editor_sees(&s), None);
        let host = v.host.expect("a host");
        assert_eq!((host.entries, host.sessions, host.sharing), (1, 1, 1));
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
