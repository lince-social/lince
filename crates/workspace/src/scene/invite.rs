//! "Invite someone", in the Scene document inspector (stage 010's laboratory showcase): the
//! bracket assembly hosted on the one store, privately at first. An identified editor joins
//! through an invitation naming them and may change Bracket assembly 1 only; restricted
//! visitors can be invited only once the host allows them, and see the public projection: no
//! Record bound to a placement reaches them. The visitor can disconnect and come back after
//! edits, and is sent only what changed. Revoked, the editor's and the visitor's delayed
//! requests change and expose nothing.
//!
//! **Seeing the cost before joining** (stage 011): "Preflight a guest editor's entry" invites
//! a third person as an editor and asks the host what entering costs, without joining. The
//! entry control shows, for the whole projection and the public one, the published size the
//! host declares, the entry download computed from the chunk manifest (with what the guest
//! holds already, verified), the peak memory (an estimate), a live edit's bytes (measured or
//! estimated), the host's cap, and what the card does not cover; then what the guest decides
//! under the budget chosen with the "Budget: …" buttons: ready, a lower profile, entry without
//! live updates, or refusal. Joining says whether the bytes then moved agree with the cost
//! shown to within one chunk. The guest's move whose receipt is lost is sent again after a
//! reconnect and applied once.
//!
//! The Cell supplies live hosting and joining when available. The separate local exercise
//! below it uses loopback peers and its own data.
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

pub const PREFLIGHT: &str = "Preflight a guest editor's entry";
pub const JOIN_GUEST: &str = "Join the guest within its budget";
pub const GUEST_RETRY: &str = "Guest: move, lose the receipt, reconnect and retry";
/// The budget buttons, each with the budget it declares.
pub const BUDGETS: [(&str, Preset); 4] = [
    ("Budget: roomy", Preset::Roomy),
    ("Budget: below the full profile", Preset::Below),
    ("Budget: no continuing traffic", Preset::Quiet),
    ("Budget: tiny", Preset::Tiny),
];
pub const NOT_COVERED: &str = "Not covered: how often the document changes, so continuing traffic is per edit; the decoded replica's memory is an estimate.";
pub const NO_GUEST: &str = "Preflight a guest editor's entry first.";
pub const GUEST_REFUSED: &str = "The guest's budget refuses the entry. Choose another budget.";
pub const GUEST_ALREADY: &str = "The guest joined already.";
pub const GUEST_NOT_JOINED: &str = "Join the guest first.";
pub const GUEST_READ_ONLY: &str = "The guest entered with the public profile: it edits nothing.";

/// "Preflighted the guest editor's entry. {decision}"
pub fn preflighted(decision: &str) -> String {
    format!("Preflighted the guest editor's entry. {decision}")
}

/// "Guest's budget: {name}. {decision}"
pub fn budgeted(preset: Preset, decision: &str) -> String {
    format!("Guest's budget: {}. {decision}", preset.name())
}

/// "Ready: the {profile} profile with live updates."
pub fn admitted(profile: &str) -> String {
    format!("Ready: the {profile} profile with live updates.")
}

/// "Ready with an adjustment: the {profile} profile with|without live updates, as the full
/// one exceeds {limit}."
pub fn downgraded(profile: &str, live: bool, limit: &str) -> String {
    format!(
        "Ready with an adjustment: the {profile} profile {} live updates, as the full one exceeds {limit}.",
        if live { "with" } else { "without" }
    )
}

/// "Partly ready: the {profile} profile without live updates, as they exceed {limit}."
pub fn partial(profile: &str, limit: &str) -> String {
    format!("Partly ready: the {profile} profile without live updates, as they exceed {limit}.")
}

/// "Refused: even the smallest profile exceeds {limit}."
pub fn refused(limit: &str) -> String {
    format!("Refused: even the smallest profile exceeds {limit}.")
}

/// What joining moved beside what was shown: they agree when within one chunk.
pub fn joined(profile: &str, live: bool, shown: u64, transferred: u64, agree: bool) -> String {
    format!(
        "The guest joined with the {profile} profile {} live updates. Shown and transferred bytes {}: shown {shown}, transferred {transferred}.",
        if live { "and" } else { "without" },
        if agree {
            "agree within one chunk"
        } else {
            "differ by more than a chunk"
        }
    )
}

/// "The guest's move was applied once: its retry after reconnecting got the first receipt,
/// entry {seq}."
pub fn retried(seq: u64) -> String {
    format!(
        "The guest's move was applied once: its retry after reconnecting got the first receipt, entry {seq}."
    )
}

/// The budget the guest declares.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    /// Room for everything.
    #[default]
    Roomy,
    /// A network budget a byte under the whole projection's entry.
    Below,
    /// Room for everything but live updates.
    Quiet,
    /// Room for nothing.
    Tiny,
}

impl Preset {
    pub fn name(self) -> &'static str {
        match self {
            Preset::Roomy => "roomy",
            Preset::Below => "below the full profile",
            Preset::Quiet => "no continuing traffic",
            Preset::Tiny => "tiny",
        }
    }
}

/// What entering with one profile costs, as the entry control shows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Cost {
    /// "full" or "public".
    pub profile: &'static str,
    /// The projection's chunks and their bytes, as the host declares them.
    pub chunks: u64,
    pub published: u64,
    /// The bytes the join moves, from the chunk manifest.
    pub download: u64,
    /// Bytes of missing chunks the guest holds already, verified.
    pub reused: u64,
    /// The replica's peak memory: an estimate.
    pub memory: u64,
}

/// The guest editor's entry, as the section shows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    /// The whole projection first, then the public one.
    pub costs: Vec<Cost>,
    /// A live edit's bytes, measured over `measured` pushes (0: estimated).
    pub per_edit: u64,
    pub measured: u64,
    /// Chunk bytes the host's cap still allows the guest; `None`: no cap.
    pub left: Option<u64>,
    pub budget: Preset,
    /// What the guest decides under the budget.
    pub decision: Arc<str>,
    pub joined: bool,
    /// What the host charged the guest: chunk bytes, entries, edits.
    pub account: Option<(u64, u64, u64)>,
}

fn costs_line(head: &str, costs: &[Cost], part: impl Fn(&Cost) -> String) -> String {
    let parts: Vec<String> = costs
        .iter()
        .map(|c| format!("{} {}", c.profile, part(c)))
        .collect();
    format!("{head}: {}", parts.join(" · "))
}

/// The entry control's lines: known values, estimates and what is not covered.
pub fn entry_lines(e: &Entry) -> Vec<String> {
    let reused = e.costs.first().map_or(0, |c| c.reused);
    vec![
        costs_line("Published size (declared by the host)", &e.costs, |c| {
            format!("{} bytes in {} chunks", c.published, c.chunks)
        }),
        format!(
            "{} · {reused} bytes reused, verified here",
            costs_line("Entry download (from the chunk manifest)", &e.costs, |c| {
                format!("{} bytes", c.download)
            })
        ),
        costs_line("Peak memory (estimate)", &e.costs, |c| {
            format!("{} bytes", c.memory)
        }),
        if e.measured > 0 {
            format!(
                "Each live edit (measured over {} {}): {} bytes",
                e.measured,
                if e.measured == 1 { "push" } else { "pushes" },
                e.per_edit
            )
        } else {
            format!(
                "Each live edit (estimate, none measured yet): {} bytes",
                e.per_edit
            )
        },
        match e.left {
            Some(left) => format!("Host's cap (declared): {left} bytes left"),
            None => "Host's cap: none".to_string(),
        },
        NOT_COVERED.to_string(),
    ]
}

/// "Guest's budget: {name} · {decision}"
pub fn budget_line(e: &Entry) -> String {
    format!("Guest's budget: {} · {}", e.budget.name(), e.decision)
}

/// "Guest's account: {b} bytes charged · {n} entries · {k} edits"
pub fn account_line(charged: u64, entries: u64, edits: u64) -> String {
    format!(
        "Guest's account: {charged} bytes charged · {entries} {} · {edits} {}",
        if entries == 1 { "entry" } else { "entries" },
        if edits == 1 { "edit" } else { "edits" }
    )
}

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
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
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
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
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
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub host: Option<Host>,
    pub editor: Option<Participant>,
    pub visitor: Option<Participant>,
    /// The editor and the visitor were revoked; their delayed requests wait.
    pub revoked: bool,
    /// The guest editor's entry, once preflighted (stage 011).
    pub entry: Option<Entry>,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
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
    /// Invites a guest editor and asks what entering costs, without joining (stage 011).
    Preflight,
    /// The guest declares this budget; the cost is asked for again.
    Budget(Preset),
    /// The guest joins as its budget decides.
    JoinGuest,
    /// The guest moves Bracket assembly 1, the receipt is lost with the connection, and the
    /// guest reconnects and sends the move again.
    GuestRetry,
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

/// Installed by the Program. The controls hold no Cell handles in the scene model.
pub struct Network(pub fn(&mut World, NodeIdx));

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
    if let Some(network) = w.ext::<Network>() {
        (network.0)(w, page);
        look::label(w, page, BODY, INK, "Local invitation exercise");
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
    // Stage 011: the guest editor's entry, its cost shown before joining.
    let Some(entry) = &v.entry else {
        cx.button(w, page, PREFLIGHT, Command::Invite(Action::Preflight));
        return;
    };
    for line in entry_lines(entry) {
        look::label(w, page, SMALL, MUTED, &line);
    }
    look::label(w, page, SMALL, INK, &budget_line(entry));
    if entry.joined {
        cx.button(w, page, GUEST_RETRY, Command::Invite(Action::GuestRetry));
    } else {
        for (caption, preset) in BUDGETS {
            cx.button(w, page, caption, Command::Invite(Action::Budget(preset)));
        }
        cx.button(w, page, JOIN_GUEST, Command::Invite(Action::JoinGuest));
    }
    if let Some((charged, entries, edits)) = entry.account {
        look::label(
            w,
            page,
            SMALL,
            MUTED,
            &account_line(charged, entries, edits),
        );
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

    /// The entry control names where each value comes from and what it does not cover.
    #[test]
    fn the_entry_control_shows_known_values_estimates_and_missing_coverage() {
        let cost = |profile, published, download, memory| Cost {
            profile,
            chunks: 4,
            published,
            download,
            reused: 0,
            memory,
        };
        let entry = Entry {
            costs: vec![
                cost("full", 2_345, 2_600, 9_000),
                cost("public", 2_329, 2_584, 8_900),
            ],
            per_edit: 512,
            measured: 0,
            left: Some(1_000),
            budget: Preset::Below,
            decision: Arc::from(downgraded("public", true, "the network budget")),
            joined: false,
            account: None,
        };
        assert_eq!(
            entry_lines(&entry),
            vec![
                "Published size (declared by the host): full 2345 bytes in 4 chunks · public 2329 bytes in 4 chunks".to_string(),
                "Entry download (from the chunk manifest): full 2600 bytes · public 2584 bytes · 0 bytes reused, verified here".to_string(),
                "Peak memory (estimate): full 9000 bytes · public 8900 bytes".to_string(),
                "Each live edit (estimate, none measured yet): 512 bytes".to_string(),
                "Host's cap (declared): 1000 bytes left".to_string(),
                NOT_COVERED.to_string(),
            ]
        );
        assert_eq!(
            budget_line(&entry),
            "Guest's budget: below the full profile · Ready with an adjustment: the public profile with live updates, as the full one exceeds the network budget."
        );
        let measured = Entry {
            measured: 1,
            left: None,
            ..entry
        };
        assert_eq!(
            entry_lines(&measured)[3],
            "Each live edit (measured over 1 push): 512 bytes"
        );
        assert_eq!(entry_lines(&measured)[4], "Host's cap: none");
        assert_eq!(
            account_line(2_600, 1, 1),
            "Guest's account: 2600 bytes charged · 1 entry · 1 edit"
        );
        assert_eq!(
            joined("full", true, 2_600, 2_600, true),
            "The guest joined with the full profile and live updates. Shown and transferred bytes agree within one chunk: shown 2600, transferred 2600."
        );
        assert_eq!(
            partial("full", "the continuing budget"),
            "Partly ready: the full profile without live updates, as they exceed the continuing budget."
        );
        assert_eq!(
            refused("the network budget"),
            "Refused: even the smallest profile exceeds the network budget."
        );
        assert_eq!(
            admitted("full"),
            "Ready: the full profile with live updates."
        );
        assert_eq!(
            retried(14),
            "The guest's move was applied once: its retry after reconnecting got the first receipt, entry 14."
        );
    }
}
