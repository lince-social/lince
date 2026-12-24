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

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[schemars(description = "One of the two writers.")]
#[serde(rename_all = "kebab-case")]
pub enum Writer {
    #[schemars(description = "The local operator.")]
    This,
    #[schemars(description = "Another writer of the same document.")]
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

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub revision: Arc<str>,
    pub entries: u64,
    pub xs: [Arc<str>; 2],
    pub change_sets: usize,
    pub rows_updated: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Side {
    pub writer: Writer,
    pub queued: usize,
    pub base: u64,
    pub offline: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Kept {
    pub writer: Writer,
    pub what: Arc<str>,
    pub read: u64,
    pub by: u64,
    pub by_writer: Writer,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub sides: Vec<Side>,
    pub kept: Vec<Kept>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "What the user asked of the section.")]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Action {
    #[schemars(
        description = "A new store of the bracket assembly, both writers holding its revision."
    )]
    Open,
    #[schemars(description = "Queues a move of a Bracket (0 or 1) in a writer's draft.")]
    Move { writer: Writer, placement: usize },
    #[schemars(
        description = "Publishes both drafts; the second writer's waits while it is disconnected."
    )]
    Publish,
    #[schemars(
        description = "The second writer loses its authority: its draft is saved and waits."
    )]
    Disconnect,
    #[schemars(description = "The second writer reads its saved draft back and publishes it.")]
    Reconnect,
    #[schemars(description = "Drops the kept conflicts of both drafts.")]
    DiscardKept,
}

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

pub fn subscriber_line(s: &Store) -> String {
    format!(
        "Change sets received: {} · rows updated: {}",
        s.change_sets, s.rows_updated
    )
}

pub fn side_line(s: &Side) -> String {
    format!(
        "{}: {} unpublished from entry {}{}",
        s.writer.name(),
        moves(s.queued),
        s.base,
        if s.offline { " · offline" } else { "" }
    )
}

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
