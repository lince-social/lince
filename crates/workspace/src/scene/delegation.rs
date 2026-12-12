//! "Delegated edit" of the Scene document inspector (stage 012's laboratory showcase): the
//! bracket assembly on the one store, with its first placement delegated to Fiote by the local
//! operator, for a budget of edits from one revision. Fiote sees the same operations as the
//! native controls, limited to what the delegation covers, and submits through the same command
//! path: its edits carry their executing Actor and their delegator in the receipts. A request
//! waits for Fiote's provider while the native controls stay usable; it can be cancelled, a
//! newer one supersedes it, revoking the delegation refuses its late answer, and with the
//! provider absent nothing is asked. The operator continues by hand on what Fiote did: move it,
//! undo it, save and reopen.
//!
//! Fiote's provider here is a scripted Actor: it answers from the offer it is given, and nothing
//! contacts a model provider. It shows in the Showoff only, as the inspector's other laboratory
//! controls. What it shows is the Program's ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Delegated edit";
pub const CLOSE: &str = "Close delegated edit";
pub const START: &str = "Open the delegation example";
pub const DELIVER: &str = "Deliver Fiote's answer";
pub const CANCEL: &str = "Cancel Fiote's request";
pub const REVOKE: &str = "Revoke the delegation";
pub const DISCONNECT: &str = "Disconnect Fiote's provider";
pub const CONNECT: &str = "Connect Fiote's provider";
pub const UNDO: &str = "Undo the last edit by hand";
pub const REOPEN: &str = "Save and reopen the delegation example";
pub const RECEIPTS: &str = "Receipts";

/// Who grants the example's delegation, and the Actor that executes under it.
pub const DELEGATOR: &str = "Local operator";
pub const AGENT: &str = "Fiote";
/// Edits the example's delegation grants.
pub const BUDGET: u32 = 3;
/// What the example's placements are called, numbered from 1.
pub const PLACEMENT: &str = "Bracket assembly";

pub const OPENED: &str =
    "Fiote edits only what a delegation grants, through the native operations.";
pub const READY: &str = "Delegated Bracket assembly 1 to Fiote: 3 edits from this revision.";
pub const NO_PROVIDER: &str = "No Fiote provider is connected. The native controls still work.";
pub const NOTHING_WAITING: &str = "No request is waiting for Fiote.";
pub const CANCELLED: &str = "Cancelled Fiote's request. Its answer will not change the document.";
pub const REVOKED: &str = "Revoked the delegation. No answer under it applies.";
pub const DISCONNECTED: &str = "Fiote's provider is absent. The native controls still work.";
pub const CONNECTED: &str = "Fiote's provider is connected: a scripted Actor.";
pub const NOTHING_TO_UNDO: &str = "Nothing to undo.";
pub const NO_EXAMPLE: &str = "Open the delegation example first.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// What the operator asks Fiote to do.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Intent {
    /// A copy of the delegated placement.
    PlaceCopy,
    /// A move of the copy Fiote made, or of the delegated placement when there is none.
    MoveCopy,
    /// A move of the placement the delegation does not cover.
    MoveOutside,
}

impl Intent {
    pub const ALL: [Intent; 3] = [Intent::PlaceCopy, Intent::MoveCopy, Intent::MoveOutside];

    /// What it asks, in words.
    pub fn what(self) -> &'static str {
        match self {
            Intent::PlaceCopy => "place a copy of Bracket assembly 1",
            Intent::MoveCopy => "move its copy",
            Intent::MoveOutside => "move Bracket assembly 2",
        }
    }
}

/// An ask button: "Ask Fiote to {what}".
pub fn ask_caption(intent: Intent) -> String {
    format!("Ask {AGENT} to {}", intent.what())
}

/// A native move button: "Move {placement} by hand".
pub fn move_caption(name: &str) -> String {
    format!("Move {name} by hand")
}

/// "Asked Fiote: {what}. The native controls stay usable while it answers."
pub fn asked(what: &str) -> String {
    format!("Asked {AGENT}: {what}. The native controls stay usable while it answers.")
}

/// "Fiote cannot be asked: {why}."
pub fn cannot_ask(why: &str) -> String {
    format!("{AGENT} cannot be asked: {why}.")
}

/// "Fiote's edit was accepted: {what}."
pub fn accepted(what: &str) -> String {
    format!("{AGENT}'s edit was accepted: {what}.")
}

/// "Fiote's answer was refused: {why}. The document is unchanged."
pub fn refused(why: &str) -> String {
    format!("{AGENT}'s answer was refused: {why}. The document is unchanged.")
}

/// "Moved {placement} by hand."
pub fn moved(name: &str) -> String {
    format!("Moved {name} by hand.")
}

/// "Undid by hand: {what}."
pub fn undid(what: &str) -> String {
    format!("Undid by hand: {what}.")
}

/// "Reopened the delegation example: {n} receipts, the delegation and undo kept."
pub fn reopened(receipts: usize) -> String {
    format!(
        "Reopened the delegation example: {receipts} {}, the delegation and undo kept.",
        if receipts == 1 { "receipt" } else { "receipts" }
    )
}

/// The delegation as the section shows it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Grant {
    pub delegator: Arc<str>,
    pub agent: Arc<str>,
    /// Twelve digits of the revision it was granted at.
    pub source: Arc<str>,
    /// The placements it names.
    pub scope: Vec<Arc<str>>,
    pub used: u32,
    pub budget: u32,
    pub revoked: bool,
}

/// A placement of the document.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Row {
    pub name: Arc<str>,
    /// Its X in metres.
    pub x: Arc<str>,
    /// The delegation covers it.
    pub in_scope: bool,
}

/// An edit made through the command path.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Receipt {
    /// Its log position.
    pub entry: u64,
    /// "Fiote for Local operator" or "Local operator".
    pub actor: Arc<str>,
    /// "created Bracket assembly 3", "moved Bracket assembly 1", "undo of entry 2".
    pub what: Arc<str>,
    pub undone: bool,
}

/// The example's store and its delegation.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Store {
    /// Twelve digits of its revision.
    pub revision: Arc<str>,
    /// Edits in its log.
    pub entries: u64,
    pub grant: Grant,
    /// Fiote's provider is connected.
    pub provider: bool,
    pub rows: Vec<Row>,
    /// The operations each client may submit now, in words.
    pub fiote_sees: Arc<str>,
    pub native_sees: Arc<str>,
    /// Requests handed to Fiote's provider and not answered yet, oldest first.
    pub waiting: Vec<Arc<str>>,
    pub receipts: Vec<Receipt>,
    pub can_undo: bool,
    /// The last native commit and the last provider answer, metered apart.
    pub meter: Option<Arc<str>>,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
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
    /// A new store of the bracket assembly, its first placement delegated to Fiote.
    Open,
    /// Hands Fiote's provider a request, from the document as it is now.
    Ask(Intent),
    /// Fiote's provider answers its oldest request.
    Deliver,
    /// Cancels the request still current.
    Cancel,
    /// Revokes the delegation.
    Revoke,
    /// Disconnects or connects Fiote's provider.
    Provider,
    /// Moves the placement in row `placement` a tenth of a metre along X, by hand.
    Move { placement: usize },
    /// Undoes the newest edit not undone, by hand, whoever made it.
    Undo,
    /// Snapshots the store, closes it and opens it again with its delegations.
    Reopen,
}

/// "Delegation store: {n} entries · revision {r}".
pub fn store_line(s: &Store) -> String {
    format!(
        "Delegation store: {} {} · revision {}",
        s.entries,
        if s.entries == 1 { "entry" } else { "entries" },
        s.revision
    )
}

/// "Delegation · Local operator to Fiote · scope {placements} · {used} of {budget} edits used",
/// " · revoked" once it is, and " · from revision {r}".
pub fn grant_line(g: &Grant) -> String {
    format!(
        "Delegation · {} to {} · scope {} · {} of {} edits used{} · from revision {}",
        g.delegator,
        g.agent,
        g.scope.join(", "),
        g.used,
        g.budget,
        if g.revoked { " · revoked" } else { "" },
        g.source
    )
}

/// "Fiote's provider: scripted Actor, connected" or "Fiote's provider: absent".
pub fn provider_line(s: &Store) -> String {
    if s.provider {
        format!("{AGENT}'s provider: scripted Actor, connected")
    } else {
        format!("{AGENT}'s provider: absent")
    }
}

/// "{placement} · X {x} m", and " · in scope" when the delegation covers it.
pub fn row_line(r: &Row) -> String {
    format!(
        "{} · X {} m{}",
        r.name,
        r.x,
        if r.in_scope { " · in scope" } else { "" }
    )
}

/// "Fiote sees: {operations}".
pub fn fiote_line(s: &Store) -> String {
    format!("{AGENT} sees: {}", s.fiote_sees)
}

/// "Native controls see: {operations}".
pub fn native_line(s: &Store) -> String {
    format!("Native controls see: {}", s.native_sees)
}

/// "Waiting for Fiote: {what}".
pub fn waiting_line(what: &str) -> String {
    format!("Waiting for {AGENT}: {what}")
}

/// "Entry {n} · {actor} · {what}", and " · undone" once it is.
pub fn receipt_line(r: &Receipt) -> String {
    format!(
        "Entry {} · {} · {}{}",
        r.entry,
        r.actor,
        r.what,
        if r.undone { " · undone" } else { "" }
    )
}

pub struct Live(pub fn(&mut World, NodeIdx));

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.delegation).unwrap_or(false);
        w.set(st.delegation, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    if let Some(live) = w.ext::<Live>() {
        (live.0)(w, page);
    }
    look::label(
        w,
        page,
        SMALL,
        MUTED,
        "Local exercise with scripted answers",
    );
    cx.button(w, page, START, Command::Delegation(Action::Open));
    let Some(store) = &v.store else { return };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    look::paragraph(w, page, SMALL, MUTED, &grant_line(&store.grant));
    look::label(w, page, SMALL, MUTED, &provider_line(store));
    for row in &store.rows {
        look::label(w, page, SMALL, MUTED, &row_line(row));
    }
    look::paragraph(w, page, SMALL, MUTED, &fiote_line(store));
    look::paragraph(w, page, SMALL, MUTED, &native_line(store));
    for intent in Intent::ALL {
        cx.button(
            w,
            page,
            &ask_caption(intent),
            Command::Delegation(Action::Ask(intent)),
        );
    }
    for what in &store.waiting {
        look::label(w, page, SMALL, MUTED, &waiting_line(what));
    }
    cx.button(w, page, DELIVER, Command::Delegation(Action::Deliver));
    cx.button(w, page, CANCEL, Command::Delegation(Action::Cancel));
    if !store.grant.revoked {
        cx.button(w, page, REVOKE, Command::Delegation(Action::Revoke));
    }
    cx.button(
        w,
        page,
        if store.provider { DISCONNECT } else { CONNECT },
        Command::Delegation(Action::Provider),
    );
    for (placement, row) in store.rows.iter().enumerate() {
        cx.button(
            w,
            page,
            &move_caption(&row.name),
            Command::Delegation(Action::Move { placement }),
        );
    }
    if store.can_undo {
        cx.button(w, page, UNDO, Command::Delegation(Action::Undo));
    }
    cx.button(w, page, REOPEN, Command::Delegation(Action::Reopen));
    if let Some(meter) = &store.meter {
        look::label(w, page, SMALL, MUTED, meter);
    }
    if store.receipts.is_empty() {
        return;
    }
    look::label(w, page, BODY, INK, RECEIPTS);
    for r in &store.receipts {
        look::paragraph(w, page, SMALL, MUTED, &receipt_line(r));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_read_plainly() {
        assert_eq!(
            ask_caption(Intent::PlaceCopy),
            "Ask Fiote to place a copy of Bracket assembly 1"
        );
        assert_eq!(
            grant_line(&Grant {
                delegator: DELEGATOR.into(),
                agent: AGENT.into(),
                source: "0123456789ab".into(),
                scope: vec!["Bracket assembly 1".into(), "Bracket assembly 3".into()],
                used: 1,
                budget: BUDGET,
                revoked: true,
            }),
            "Delegation · Local operator to Fiote · scope Bracket assembly 1, Bracket assembly 3 · 1 of 3 edits used · revoked · from revision 0123456789ab"
        );
        assert_eq!(
            receipt_line(&Receipt {
                entry: 2,
                actor: "Fiote for Local operator".into(),
                what: "created Bracket assembly 3".into(),
                undone: true,
            }),
            "Entry 2 · Fiote for Local operator · created Bracket assembly 3 · undone"
        );
        assert_eq!(
            refused("the request was cancelled"),
            "Fiote's answer was refused: the request was cancelled. The document is unchanged."
        );
        assert_eq!(
            reopened(6),
            "Reopened the delegation example: 6 receipts, the delegation and undo kept."
        );
    }
}
