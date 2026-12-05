//! "Invite someone", in the Scene document inspector (stage 010's laboratory showcase): the
//! bracket assembly hosted on the one store, privately at first. An identified editor joins
//! through an invitation naming them and may change Bracket assembly 1 only; restricted
//! visitors can be invited only once the host allows them, and see the public projection: no
//! Record bound to a placement reaches them. The visitor can disconnect and come back after
//! edits, and is sent only what changed. Revoked, the editor's and the visitor's delayed
//! requests change and expose nothing.
//!
//! The host and its two peers run in the Program, joined by the bytes of a reliable stream, as
//! loopback peers. It shows in the Showoff only, as the inspector's other laboratory controls.
//! What it shows is the Program's ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Invite someone";
pub const CLOSE: &str = "Close invite someone";
pub const HOST: &str = "Host the bracket assembly";
pub const INVITE_EDITOR: &str = "Invite an editor";
pub const ALLOW_VISITORS: &str = "Allow restricted visitors";
pub const STOP_VISITORS: &str = "Stop restricted visitors";
pub const INVITE_VISITOR: &str = "Invite a visitor";
pub const EDITOR_MOVE: &str = "Editor: move Bracket assembly 1";
pub const EDITOR_MOVE_OTHER: &str = "Editor: move Bracket assembly 2";
pub const EDITOR_BIND: &str = "Editor: bind a Record to Bracket assembly 1";
pub const EDITOR_TEN: &str = "Editor: ten moves of Bracket assembly 1";
pub const VISITOR_MOVE: &str = "Visitor: move Bracket assembly 1";
pub const DISCONNECT: &str = "Disconnect the visitor";
pub const RECONNECT: &str = "Reconnect the visitor";
pub const REVOKE: &str = "Revoke the editor and the visitor";
pub const DELAYED: &str = "Deliver their delayed requests";

pub const OPENED: &str =
    "Host the bracket assembly, then invite an editor and, if you allow them, a visitor.";
pub const HOSTED: &str = "Hosting the bracket assembly privately. Restricted visitors are off.";
pub const EDITOR_JOINED: &str = "The editor joined with an invitation naming them.";
pub const VISITORS_ARE_OFF: &str = "Restricted visitors are off. Allow them first.";
pub const VISITORS_ALLOWED: &str = "Restricted visitors may be invited now.";
pub const VISITORS_STOPPED: &str =
    "Restricted visitors are off again: the visitors admitted lost access.";
pub const VISITOR_JOINED: &str = "The visitor joined and sees the public projection.";
pub const OUTSIDE: &str = "Refused: the editor may not change Bracket assembly 2.";
pub const BOUND: &str =
    "The editor bound a Record to Bracket assembly 1. The visitor's projection does not show it.";
pub const TEN: &str = "The editor moved Bracket assembly 1 ten times.";
pub const READ_ONLY: &str = "Refused: a visitor cannot change the document.";
pub const DISCONNECTED: &str = "The visitor is disconnected. Its replica keeps its revision.";
pub const REVOKED: &str = "Revoked the editor and the visitor: their sessions are closed.";
pub const DELAYED_REFUSED: &str =
    "Both delayed requests were refused: their sessions are closed. Nothing changed.";
pub const NOT_HOSTED: &str = "Host the bracket assembly first.";
pub const NO_EDITOR: &str = "Invite an editor first.";
pub const NO_VISITOR: &str = "Invite a visitor first.";
pub const ALREADY_CONNECTED: &str = "The visitor is connected.";
pub const NOTHING_DELAYED: &str = "Revoke the editor and the visitor first.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// "The editor moved Bracket assembly 1 to {x} m."
pub fn moved(x: &str) -> String {
    format!("The editor moved Bracket assembly 1 to {x} m.")
}

/// "Reconnected the visitor: {n} operations and {k} chunks in {b} bytes; the whole projection
/// is {w} bytes."
pub fn reconnected(ops: usize, chunks: usize, bytes: usize, whole: usize) -> String {
    format!(
        "Reconnected the visitor: {ops} {} and {chunks} {} in {bytes} bytes; the whole projection is {whole} bytes.",
        if ops == 1 { "operation" } else { "operations" },
        if chunks == 1 { "chunk" } else { "chunks" },
    )
}

/// The host, as the section shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    /// Twelve digits of the store's revision.
    pub revision: Arc<str>,
    /// Edits in its log.
    pub entries: u64,
    /// Open sessions.
    pub sessions: usize,
    pub visitors: bool,
    /// The policy's epoch: it moves on every change of who is admitted.
    pub epoch: u64,
}

/// One participant's replica, as the section shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    /// Twelve digits of the revision its replica holds.
    pub revision: Arc<str>,
    /// Bracket assembly 1's X in metres, as its replica holds it.
    pub x: Arc<str>,
    /// Its replica shows a Record bound to Bracket assembly 1.
    pub record: bool,
    /// It has a session.
    pub connected: bool,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub host: Option<Host>,
    pub editor: Option<Participant>,
    pub visitor: Option<Participant>,
    /// The editor and the visitor were revoked; their delayed requests wait.
    pub revoked: bool,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Hosts a new store of the bracket assembly, privately.
    Host,
    InviteEditor,
    /// Allows (`true`) or stops restricted visitors.
    Visitors(bool),
    InviteVisitor,
    /// The editor moves Bracket assembly 1 a step along X.
    EditorMove,
    /// The editor tries to move Bracket assembly 2, outside its reach.
    EditorMoveOther,
    /// The editor binds a Record to Bracket assembly 1.
    EditorBind,
    /// The editor moves Bracket assembly 1 ten times.
    EditorTen,
    /// The visitor tries to move Bracket assembly 1.
    VisitorMove,
    Disconnect,
    Reconnect,
    /// Revokes the editor and the visitor, holding a request each made just before.
    Revoke,
    /// Delivers the held requests.
    Delayed,
}

/// "Host: {n} entries · {k} sessions · visitors on|off · policy epoch {e} · revision {r}".
pub fn host_line(h: &Host) -> String {
    format!(
        "Host: {} {} · {} {} · visitors {} · policy epoch {} · revision {}",
        h.entries,
        if h.entries == 1 { "entry" } else { "entries" },
        h.sessions,
        if h.sessions == 1 {
            "session"
        } else {
            "sessions"
        },
        if h.visitors { "on" } else { "off" },
        h.epoch,
        h.revision
    )
}

/// "{who}: Bracket assembly 1 at X {x} m · Record bound|no Record · revision {r}", with
/// " · disconnected" before the revision without a session.
pub fn participant_line(who: &str, p: &Participant) -> String {
    format!(
        "{who}: Bracket assembly 1 at X {} m · {}{} · revision {}",
        p.x,
        if p.record {
            "Record bound"
        } else {
            "no Record"
        },
        if p.connected { "" } else { " · disconnected" },
        p.revision
    )
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.invite).unwrap_or(false);
        w.set(st.invite, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, HOST, Command::Invite(Action::Host));
    let Some(host) = &v.host else { return };
    look::paragraph(w, page, BODY, INK, &host_line(host));
    if v.editor.is_none() && !v.revoked {
        cx.button(
            w,
            page,
            INVITE_EDITOR,
            Command::Invite(Action::InviteEditor),
        );
    }
    if host.visitors {
        cx.button(
            w,
            page,
            STOP_VISITORS,
            Command::Invite(Action::Visitors(false)),
        );
    } else {
        cx.button(
            w,
            page,
            ALLOW_VISITORS,
            Command::Invite(Action::Visitors(true)),
        );
    }
    if v.visitor.is_none() && !v.revoked {
        cx.button(
            w,
            page,
            INVITE_VISITOR,
            Command::Invite(Action::InviteVisitor),
        );
    }
    if let Some(editor) = &v.editor {
        look::label(w, page, SMALL, MUTED, &participant_line("Editor", editor));
        if editor.connected {
            for (caption, action) in [
                (EDITOR_MOVE, Action::EditorMove),
                (EDITOR_MOVE_OTHER, Action::EditorMoveOther),
                (EDITOR_BIND, Action::EditorBind),
                (EDITOR_TEN, Action::EditorTen),
            ] {
                cx.button(w, page, caption, Command::Invite(action));
            }
        }
    }
    if let Some(visitor) = &v.visitor {
        look::label(w, page, SMALL, MUTED, &participant_line("Visitor", visitor));
        if !v.revoked {
            if visitor.connected {
                cx.button(w, page, VISITOR_MOVE, Command::Invite(Action::VisitorMove));
                cx.button(w, page, DISCONNECT, Command::Invite(Action::Disconnect));
            } else {
                cx.button(w, page, RECONNECT, Command::Invite(Action::Reconnect));
            }
        }
    }
    if v.revoked {
        cx.button(w, page, DELAYED, Command::Invite(Action::Delayed));
    } else if v.editor.is_some() || v.visitor.is_some() {
        cx.button(w, page, REVOKE, Command::Invite(Action::Revoke));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_read_plainly() {
        assert_eq!(
            host_line(&Host {
                revision: "0123456789ab".into(),
                entries: 1,
                sessions: 2,
                visitors: false,
                epoch: 3,
            }),
            "Host: 1 entry · 2 sessions · visitors off · policy epoch 3 · revision 0123456789ab"
        );
        assert_eq!(
            participant_line(
                "Visitor",
                &Participant {
                    revision: "0123456789ab".into(),
                    x: "0.1".into(),
                    record: false,
                    connected: false,
                }
            ),
            "Visitor: Bracket assembly 1 at X 0.1 m · no Record · disconnected · revision 0123456789ab"
        );
        assert_eq!(
            reconnected(10, 0, 2_345, 1_234),
            "Reconnected the visitor: 10 operations and 0 chunks in 2345 bytes; the whole projection is 1234 bytes."
        );
        assert_eq!(
            moved("0.1"),
            "The editor moved Bracket assembly 1 to 0.1 m."
        );
    }
}
