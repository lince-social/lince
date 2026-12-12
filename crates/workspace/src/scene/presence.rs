//! "Share pointers", in the Scene document inspector (stage 015's laboratory showcase): the
//! bracket assembly hosted for an identified editor and a restricted visitor, each of whom may
//! opt in to show the other where they point or stand.
//!
//! The editor shares a pointer in Bracket assembly 1's frame, selecting it; the visitor an
//! avatar where its own view stands. Each sees the other from its own view: the visitor moves
//! its view into Bracket assembly 2's frame and only what it sees changes; when the editor moves
//! Bracket assembly 1, the pointer posed in its frame moves with it. The pointer can move for
//! ten seconds over a link that drops one datagram in a hundred, and the visitor's view of it
//! stays continuous. The editor can stop sharing; the visitor can disconnect (its avatar leaves
//! the editor's view at once, the scene keeps its state) and reconnect, or end without a
//! goodbye (its avatar is gone within the four-second lease).
//!
//! Presence is never part of the document: it travels as datagrams of under 64 bytes beside the
//! hosted document's reliable stream, on the laboratory's own presence clock. It shows in the
//! Showoff only, as the inspector's other laboratory controls. What it shows is the Program's
//! ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Share pointers";
pub const CLOSE: &str = "Close share pointers";
pub const HOST: &str = "Host the bracket assembly for an editor and a visitor";
pub const EDITOR_SHARE: &str = "Editor: share a pointer on Bracket assembly 1";
pub const EDITOR_STOP: &str = "Editor: stop sharing";
pub const EDITOR_MOVE: &str = "Editor: move Bracket assembly 1";
pub const GLIDE: &str = "Editor: move the pointer for ten seconds, losing 1 datagram in 100";
pub const VISITOR_SHARE: &str = "Visitor: share an avatar";
pub const VISITOR_VIEW: &str = "Visitor: move its view into Bracket assembly 2";
pub const DISCONNECT: &str = "Disconnect the visitor";
pub const RECONNECT: &str = "Reconnect the visitor";
pub const END: &str = "End the visitor without a goodbye";

pub const OPENED: &str =
    "Host the bracket assembly, then let the editor and the visitor share where they are.";
pub const HOSTED: &str =
    "The editor and a visitor joined the bracket assembly. No one shares a pointer yet.";
pub const EDITOR_SHARED: &str = "The editor shares a pointer in Bracket assembly 1's frame. The visitor sees it from its own view.";
pub const VISITOR_SHARED: &str =
    "The visitor shares an avatar. The editor sees it from its own view.";
pub const VIEW_MOVED: &str = "The visitor's view moved into Bracket assembly 2's frame: only what it sees changed. The editor's pointer stays on Bracket assembly 1.";
pub const FRAME_MOVED: &str = "The editor moved Bracket assembly 1: its pointer, posed in that frame, moved with it in the visitor's view.";
pub const STOPPED: &str = "The editor stopped sharing: its pointer left the visitor's view.";
pub const RECONNECTED: &str = "The visitor reconnected and shares its avatar again.";
pub const NOT_HOSTED: &str = "Host the bracket assembly first.";
pub const NOT_SHARING: &str = "Let the editor share a pointer first.";
pub const VISITOR_NOT_SHARING: &str = "Let the visitor share an avatar first.";
pub const NOT_CONNECTED: &str = "The visitor is not connected. Reconnect it first.";
pub const ALREADY_CONNECTED: &str = "The visitor is connected.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// "The editor's pointer moved for ten seconds and the visitor saw continuous motion: {n}
/// samples, {d} dropped, at most {mm} mm a frame." (or "a jump" when it did not).
pub fn glided(samples: u64, dropped: u64, largest_mm: f64, continuous: bool) -> String {
    format!(
        "The editor's pointer moved for ten seconds and the visitor saw {}: {samples} samples, {dropped} dropped, at most {largest_mm:.1} mm a frame.",
        if continuous {
            "continuous motion"
        } else {
            "a jump"
        }
    )
}

/// "The visitor disconnected: its avatar left the editor's view. The scene kept {n} entries and
/// revision {r}; presence made no edit."
pub fn disconnected(entries: u64, revision: &str) -> String {
    format!(
        "The visitor disconnected: its avatar left the editor's view. The scene kept {entries} {} and revision {revision}; presence made no edit.",
        if entries == 1 { "entry" } else { "entries" }
    )
}

/// "The visitor ended without a goodbye: its avatar left the editor's view after {s} s, within
/// the four-second lease." (or "past the lease").
pub fn ended(ms: u64) -> String {
    format!(
        "The visitor ended without a goodbye: its avatar left the editor's view after {:.1} s, {} the four-second lease.",
        ms as f64 / 1_000.0,
        if ms <= 4_000 { "within" } else { "past" }
    )
}

/// What one participant shares.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Shared {
    /// "pointer" or "avatar".
    pub what: &'static str,
    /// "Bracket assembly 1's frame", "the root frame".
    pub frame: Arc<str>,
    /// Metres in that frame, "0.1, 0, 0.05".
    pub at: Arc<str>,
    /// The placement it selects, by name.
    pub selects: Option<Arc<str>>,
    /// Its last sample: sequence number and bytes on the wire.
    pub seq: u16,
    pub bytes: usize,
}

/// Another participant as one participant sees it.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Apparent {
    /// "editor", "visitor".
    pub who: &'static str,
    pub what: &'static str,
    /// Metres along the viewer's eye axes, "0.1, 2, -0.95".
    pub at: Arc<str>,
    pub selects: Option<Arc<str>>,
}

/// One participant, as the section shows it.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Participant {
    pub connected: bool,
    pub shared: Option<Shared>,
    /// Where its own view stands: "the root frame at 0, -2, 1 m".
    pub eye: Arc<str>,
    pub sees: Vec<Apparent>,
}

/// The host, as the section shows it.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Host {
    pub entries: u64,
    pub sessions: usize,
    /// Sessions sharing a presence.
    pub sharing: usize,
    /// Twelve digits of the store's revision.
    pub revision: Arc<str>,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq)]
#[derive(serde::Serialize)]
pub struct View {
    pub host: Option<Host>,
    pub editor: Option<Participant>,
    pub visitor: Option<Participant>,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(tag="op",content="args",rename_all="kebab-case",deny_unknown_fields)]
pub enum Action {
    /// Hosts a new store of the bracket assembly; the editor and a visitor join.
    Host,
    EditorShare,
    EditorStop,
    /// The editor moves Bracket assembly 1 on the reliable stream.
    EditorMove,
    /// The editor's pointer moves for ten seconds of the presence clock over a lossy link.
    Glide,
    VisitorShare,
    /// The visitor's own view moves into Bracket assembly 2's frame.
    VisitorView,
    Disconnect,
    Reconnect,
    /// The visitor's process ends: it says nothing more, not even goodbye.
    End,
}

/// "Presence host: {n} entries · {k} sessions · {p} sharing · revision {r}"
pub fn host_line(h: &Host) -> String {
    format!(
        "Presence host: {} {} · {} {} · {} sharing · revision {}",
        h.entries,
        if h.entries == 1 { "entry" } else { "entries" },
        h.sessions,
        if h.sessions == 1 {
            "session"
        } else {
            "sessions"
        },
        h.sharing,
        h.revision
    )
}

/// "{Who} shares a {what} in {frame} at {at} m · selects {s} · sample {n}: {b} bytes", or
/// "{Who} shares nothing", with " · disconnected" without a session.
pub fn shared_line(who: &str, p: &Participant) -> String {
    let gone = if p.connected { "" } else { " · disconnected" };
    match &p.shared {
        None => format!("{who} shares nothing{gone}"),
        Some(s) => format!(
            "{who} shares {} {} in {} at {} m{} · sample {}: {} bytes{gone}",
            if s.what.starts_with('a') { "an" } else { "a" },
            s.what,
            s.frame,
            s.at,
            s.selects
                .as_ref()
                .map_or_else(String::new, |n| format!(" · selects {n}")),
            s.seq,
            s.bytes
        ),
    }
}

/// "{Who}'s view: {eye}"
pub fn eye_line(who: &str, p: &Participant) -> String {
    format!("{who}'s view: {}", p.eye)
}

/// "{Viewer} sees the {who}'s {what} at {at} m from its eye · selecting {s}"
pub fn seen_line(viewer: &str, a: &Apparent) -> String {
    format!(
        "{viewer} sees the {}'s {} at {} m from its eye{}",
        a.who,
        a.what,
        a.at,
        a.selects
            .as_ref()
            .map_or_else(String::new, |n| format!(" · selecting {n}"))
    )
}

/// "{Viewer} sees no one else"
pub fn alone_line(viewer: &str) -> String {
    format!("{viewer} sees no one else")
}

fn participant(w: &mut World, page: NodeIdx, who: &str, p: &Participant) {
    look::label(w, page, SMALL, MUTED, &shared_line(who, p));
    look::label(w, page, SMALL, MUTED, &eye_line(who, p));
    if p.sees.is_empty() {
        look::label(w, page, SMALL, MUTED, &alone_line(who));
    }
    for a in &p.sees {
        look::label(w, page, SMALL, INK, &seen_line(who, a));
    }
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.presence).unwrap_or(false);
        w.set(st.presence, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, HOST, Command::Presence(Action::Host));
    let Some(host) = &v.host else { return };
    look::paragraph(w, page, BODY, INK, &host_line(host));
    if let Some(editor) = &v.editor {
        participant(w, page, "Editor", editor);
        if editor.shared.is_some() {
            for (caption, action) in [
                (EDITOR_MOVE, Action::EditorMove),
                (GLIDE, Action::Glide),
                (EDITOR_STOP, Action::EditorStop),
            ] {
                cx.button(w, page, caption, Command::Presence(action));
            }
        } else {
            cx.button(
                w,
                page,
                EDITOR_SHARE,
                Command::Presence(Action::EditorShare),
            );
        }
    }
    if let Some(visitor) = &v.visitor {
        participant(w, page, "Visitor", visitor);
        if visitor.connected {
            if visitor.shared.is_none() {
                cx.button(
                    w,
                    page,
                    VISITOR_SHARE,
                    Command::Presence(Action::VisitorShare),
                );
            }
            for (caption, action) in [
                (VISITOR_VIEW, Action::VisitorView),
                (DISCONNECT, Action::Disconnect),
                (END, Action::End),
            ] {
                cx.button(w, page, caption, Command::Presence(action));
            }
        } else {
            cx.button(w, page, RECONNECT, Command::Presence(Action::Reconnect));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_read_plainly() {
        assert_eq!(
            host_line(&Host {
                entries: 1,
                sessions: 2,
                sharing: 1,
                revision: "0123456789ab".into(),
            }),
            "Presence host: 1 entry · 2 sessions · 1 sharing · revision 0123456789ab"
        );
        let editor = Participant {
            connected: true,
            shared: Some(Shared {
                what: "pointer",
                frame: "Bracket assembly 1's frame".into(),
                at: "0.1, 0, 0.05".into(),
                selects: Some("Bracket assembly 1".into()),
                seq: 1,
                bytes: 40,
            }),
            eye: "the root frame at 0, -3, 1.5 m".into(),
            sees: Vec::new(),
        };
        assert_eq!(
            shared_line("Editor", &editor),
            "Editor shares a pointer in Bracket assembly 1's frame at 0.1, 0, 0.05 m · selects Bracket assembly 1 · sample 1: 40 bytes"
        );
        assert_eq!(
            eye_line("Editor", &editor),
            "Editor's view: the root frame at 0, -3, 1.5 m"
        );
        assert_eq!(alone_line("Editor"), "Editor sees no one else");
        let standing = Participant {
            shared: Some(Shared {
                what: "avatar",
                frame: "the root frame".into(),
                at: "0, -2, 1".into(),
                selects: None,
                seq: 1,
                bytes: 11,
            }),
            ..editor.clone()
        };
        assert_eq!(
            shared_line("Visitor", &standing),
            "Visitor shares an avatar in the root frame at 0, -2, 1 m · sample 1: 11 bytes"
        );
        let visitor = Participant {
            connected: false,
            shared: None,
            ..editor
        };
        assert_eq!(
            shared_line("Visitor", &visitor),
            "Visitor shares nothing · disconnected"
        );
        assert_eq!(
            seen_line(
                "Visitor",
                &Apparent {
                    who: "editor",
                    what: "pointer",
                    at: "-0.4, 1, -0.45".into(),
                    selects: Some("Bracket assembly 1".into()),
                }
            ),
            "Visitor sees the editor's pointer at -0.4, 1, -0.45 m from its eye · selecting Bracket assembly 1"
        );
        assert_eq!(
            glided(625, 12, 3.4, true),
            "The editor's pointer moved for ten seconds and the visitor saw continuous motion: 625 samples, 12 dropped, at most 3.4 mm a frame."
        );
        assert_eq!(
            disconnected(1, "0123456789ab"),
            "The visitor disconnected: its avatar left the editor's view. The scene kept 1 entry and revision 0123456789ab; presence made no edit."
        );
        assert_eq!(
            ended(2_256),
            "The visitor ended without a goodbye: its avatar left the editor's view after 2.3 s, within the four-second lease."
        );
    }
}
