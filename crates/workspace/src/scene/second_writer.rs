//! "Second writer", under "Accepted edits and measurements" of the Scene document inspector
//! (stage 005d's laboratory showcase): two writers start from the same revision of the bracket
//! assembly on the one store, each with a draft of moves no one else sees yet. Published, a move
//! is accepted when what it read is unchanged: moves of different Brackets both land, and moves
//! of the same Bracket give one accepted move and one conflict, kept in its draft and shown in
//! the conflict view beside the move that changed what it read. The second writer can lose its
//! authority: its moves wait in its saved draft and apply on reconnecting when nothing they read
//! changed. Every accepted move reaches a subscriber as one change set that updates one row.
//!
//! It shows in the Showoff only, as the inspector's other laboratory controls. What it shows is
//! the Program's ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Second writer";
pub const CLOSE: &str = "Close second writer";
pub const START: &str = "Open two writers";
pub const PUBLISH: &str = "Publish both sides";
pub const DISCONNECT: &str = "Disconnect the second writer";
pub const RECONNECT: &str = "Reconnect the second writer";
pub const DISCARD: &str = "Discard kept drafts";
pub const CONFLICTS: &str = "Conflict view";
/// The placements each side moves, as the bracket assembly names them.
pub const BRACKETS: [&str; 2] = ["Bracket assembly 1", "Bracket assembly 2"];

pub const OPENED: &str = "Two writers start from one revision; edits that do not touch both land.";
pub const READY: &str = "Two writers hold the same revision of the bracket assembly.";
pub const NO_WRITERS: &str = "Open two writers first.";
pub const NOTHING_TO_PUBLISH: &str = "Neither side has an unpublished move.";
pub const DISCONNECTED: &str =
    "The second writer cannot reach the authority. Its moves wait in its saved draft.";
pub const ALREADY_CONNECTED: &str = "The second writer is connected.";
pub const DISCARDED: &str = "Discarded the kept drafts.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// One of the two writers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(rename_all="kebab-case")]
pub enum Writer {
    /// The local operator.
    This,
    /// Another writer of the same document.
    Second,
}

impl Writer {
    pub fn name(self) -> &'static str {
        match self {
            Writer::This => "This side",
            Writer::Second => "Second writer",
        }
    }
}

/// A move button: "{side}: move Bracket assembly {n}".
pub fn move_caption(writer: Writer, placement: usize) -> String {
    format!(
        "{}: move {}",
        writer.name(),
        BRACKETS
            .get(placement)
            .copied()
            .unwrap_or("Bracket assembly")
    )
}

/// "{side} queued a move of Bracket assembly {n}. Nothing is published yet."
pub fn queued(writer: Writer, placement: usize) -> String {
    format!(
        "{} queued a move of {}. Nothing is published yet.",
        writer.name(),
        BRACKETS
            .get(placement)
            .copied()
            .unwrap_or("Bracket assembly")
    )
}

fn moves(n: usize) -> String {
    format!("{n} {}", if n == 1 { "move" } else { "moves" })
}

/// "Published: {n} moves accepted, {k} conflicts kept." with "no conflict" when none, and the
/// note that the second writer's draft waits when it does.
pub fn published(accepted: usize, kept: usize, waiting: bool) -> String {
    let kept = match kept {
        0 => "no conflict".to_string(),
        1 => "1 conflict kept".to_string(),
        k => format!("{k} conflicts kept"),
    };
    let mut out = format!("Published: {} accepted, {kept}.", moves(accepted));
    if waiting {
        out.push_str(" The second writer's draft waits: its authority cannot be reached.");
    }
    out
}

/// "Reconnected the second writer's saved draft: {n} moves accepted, {k} conflicts kept."
pub fn reconnected(accepted: usize, kept: usize) -> String {
    let kept = match kept {
        0 => "no conflict".to_string(),
        1 => "1 conflict kept".to_string(),
        k => format!("{k} conflicts kept"),
    };
    format!(
        "Reconnected the second writer's saved draft: {} accepted, {kept}.",
        moves(accepted)
    )
}

/// The store both writers publish to.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Store {
    /// Twelve digits of its revision.
    pub revision: Arc<str>,
    /// Edits in its log.
    pub entries: u64,
    /// Each Bracket's X in metres, as the store holds it.
    pub xs: [Arc<str>; 2],
    /// Change sets a subscriber received, and the rows it updated with them.
    pub change_sets: usize,
    pub rows_updated: usize,
}

/// One writer's draft.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Side {
    pub writer: Writer,
    /// Unpublished moves.
    pub queued: usize,
    /// The log position its held root is at.
    pub base: u64,
    /// It cannot reach the authority.
    pub offline: bool,
}

/// A kept conflict, as the conflict view shows it.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Kept {
    pub writer: Writer,
    /// What the kept move does: "move of Bracket assembly 1 to 0.2 m".
    pub what: Arc<str>,
    /// Where it read what changed, and the entry that changed it, by whom.
    pub read: u64,
    pub by: u64,
    pub by_writer: Writer,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq)]
#[derive(serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub sides: Vec<Side>,
    pub kept: Vec<Kept>,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(tag="op",content="args",rename_all="kebab-case",deny_unknown_fields)]
pub enum Action {
    /// A new store of the bracket assembly, both writers holding its revision.
    Open,
    /// Queues a move of a Bracket (0 or 1) in a writer's draft.
    Move { writer: Writer, placement: usize },
    /// Publishes both drafts; the second writer's waits while it is disconnected.
    Publish,
    /// The second writer loses its authority: its draft is saved and waits.
    Disconnect,
    /// The second writer reads its saved draft back and publishes it.
    Reconnect,
    /// Drops the kept conflicts of both drafts.
    DiscardKept,
}

/// "Second writer store: revision {r} · {n} entries · X {a} m and {b} m".
pub fn store_line(s: &Store) -> String {
    format!(
        "Second writer store: revision {} · {} {} · X {} m and {} m",
        s.revision,
        s.entries,
        if s.entries == 1 { "entry" } else { "entries" },
        s.xs[0],
        s.xs[1]
    )
}

/// "Change sets received: {n} · rows updated: {m}".
pub fn subscriber_line(s: &Store) -> String {
    format!(
        "Change sets received: {} · rows updated: {}",
        s.change_sets, s.rows_updated
    )
}

/// "{side}: {n} unpublished moves from entry {base}" and ", offline" when it is.
pub fn side_line(s: &Side) -> String {
    format!(
        "{}: {} unpublished from entry {}{}",
        s.writer.name(),
        moves(s.queued),
        s.base,
        if s.offline { " · offline" } else { "" }
    )
}

/// "Kept draft · {side} · {what} · read at entry {read}, changed by entry {by} ({side})".
pub fn kept_line(k: &Kept) -> String {
    format!(
        "Kept draft · {} · {} · read at entry {}, changed by entry {} ({})",
        k.writer.name(),
        k.what,
        k.read,
        k.by,
        k.by_writer.name()
    )
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.second_writer).unwrap_or(false);
        w.set(st.second_writer, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, START, Command::SecondWriter(Action::Open));
    let Some(store) = &v.store else { return };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    look::label(w, page, SMALL, MUTED, &subscriber_line(store));
    for side in &v.sides {
        look::label(w, page, SMALL, MUTED, &side_line(side));
        for placement in 0..BRACKETS.len() {
            cx.button(
                w,
                page,
                &move_caption(side.writer, placement),
                Command::SecondWriter(Action::Move {
                    writer: side.writer,
                    placement,
                }),
            );
        }
    }
    cx.button(w, page, PUBLISH, Command::SecondWriter(Action::Publish));
    let offline = v
        .sides
        .iter()
        .any(|s| s.writer == Writer::Second && s.offline);
    if offline {
        cx.button(w, page, RECONNECT, Command::SecondWriter(Action::Reconnect));
    } else {
        cx.button(
            w,
            page,
            DISCONNECT,
            Command::SecondWriter(Action::Disconnect),
        );
    }
    if v.kept.is_empty() {
        return;
    }
    look::label(w, page, BODY, INK, CONFLICTS);
    for k in &v.kept {
        look::paragraph(w, page, SMALL, MUTED, &kept_line(k));
    }
    cx.button(w, page, DISCARD, Command::SecondWriter(Action::DiscardKept));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_read_plainly() {
        assert_eq!(
            move_caption(Writer::Second, 0),
            "Second writer: move Bracket assembly 1"
        );
        assert_eq!(
            published(2, 0, false),
            "Published: 2 moves accepted, no conflict."
        );
        assert_eq!(
            published(1, 1, false),
            "Published: 1 move accepted, 1 conflict kept."
        );
        assert_eq!(
            reconnected(1, 0),
            "Reconnected the second writer's saved draft: 1 move accepted, no conflict."
        );
        assert_eq!(
            kept_line(&Kept {
                writer: Writer::Second,
                what: "move of Bracket assembly 1 to 0.2 m".into(),
                read: 2,
                by: 3,
                by_writer: Writer::This,
            }),
            "Kept draft · Second writer · move of Bracket assembly 1 to 0.2 m · read at entry 2, changed by entry 3 (This side)"
        );
        assert_eq!(
            side_line(&Side {
                writer: Writer::This,
                queued: 1,
                base: 0,
                offline: false,
            }),
            "This side: 1 move unpublished from entry 0"
        );
    }
}
