//! "Authorized query" of the Scene document inspector (stage 016's laboratory showcase): one room
//! of a hosted model document whose objects come from three overlapping sources (fixture
//! B34/B36: the public closure, an identified editor's restricted interior, the host's private
//! annotations), kept on the one store, and three participants who query it. Each query is
//! answered on the serving side from what the participant's grant lets it see: the reply line
//! shows the page, its total and the bytes delivered, the bounds line the box of every match,
//! the index line the work it took. The grant can be narrowed between two pages, a reply made
//! before can be delivered late, 10,000 objects the editor and the visitor may not see can be
//! added where they query, and a page can be captured as a selection and checked later.
//!
//! It shows in the Showoff only, as the inspector's other laboratory controls. What it shows is
//! the Program's ([`View`]); the buttons send an [`Action`].

use super::one_store::grouped;
use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Authorized query";
pub const CLOSE: &str = "Close authorized query";
pub const LOAD: &str = "Load the B34/B36 room";
pub const QUERY: &str = "Query the room";
pub const NEXT: &str = "Next page of the room";
pub const NARROW: &str = "Narrow this participant's grant";
pub const HIDE: &str = "Add 10,000 hidden objects";
pub const CAPTURE: &str = "Capture this page";
pub const CHECK: &str = "Check the captured selection";
pub const LATE: &str = "Deliver the first page late";

pub const OPENED: &str = "Each participant is answered from what its grant lets it see.";
pub const LOADED: &str = "Loaded the B34/B36 room: 100 placements from three sources.";
pub const NARROWED_EDITOR: &str = "The editor's grant no longer gives the restricted interior.";
pub const NARROWED_VISITOR: &str = "The visitor's grant no longer gives names.";
pub const NOT_NARROWED: &str = "The host's grant is not narrowed.";
pub const ATTACHED: &str = "The first page attached: the grant it was made under still holds.";
pub const LATE_REFUSED: &str = "The first page was refused: it was made under an earlier grant.";
pub const NO_FIRST: &str = "Query the room first.";
pub const NO_NEXT: &str = "There is no next page.";
pub const NO_CAPTURE: &str = "Capture a page first.";
pub const NO_ROOM: &str = "Load the B34/B36 room first.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

/// A participant of B34.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Who {
    Host,
    Editor,
    #[default]
    Visitor,
}

impl Who {
    pub const ALL: [Who; 3] = [Who::Host, Who::Editor, Who::Visitor];

    /// The principal's name on the serving side.
    pub fn name(self) -> &'static str {
        match self {
            Who::Host => "host",
            Who::Editor => "editor",
            Who::Visitor => "visitor",
        }
    }

    /// "Ask as host", "Asking as host" for the one asking.
    pub fn caption(self, asking: bool) -> String {
        format!(
            "{} as {}",
            if asking { "Asking" } else { "Ask" },
            self.name()
        )
    }
}

/// "Added 10,000 hidden objects: the host now sees {host} occurrences."
pub fn hidden(count: usize, host: usize) -> String {
    format!(
        "Added {} hidden objects: the host now sees {} occurrences.",
        grouped(count),
        grouped(host)
    )
}

/// "Answered the {who}: {items} of {total} occurrences."
pub fn answered(who: Who, items: usize, total: u64) -> String {
    format!(
        "Answered the {}: {items} of {} occurrences.",
        who.name(),
        grouped(usize::try_from(total).unwrap_or(usize::MAX))
    )
}

/// "Captured {n} occurrences."
pub fn captured(n: usize) -> String {
    format!("Captured {n} occurrences.")
}

/// The room that is loaded.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Room {
    pub placements: usize,
    pub hidden: usize,
}

/// The asking participant's grant.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Grant {
    pub sources: usize,
    pub fields: Arc<str>,
    pub epoch: u64,
}

/// The last reply.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Reply {
    /// The positions of its first and last items, from 1.
    pub first: usize,
    pub last: usize,
    pub total: u64,
    pub bytes: usize,
    pub fields: Arc<str>,
    /// It continues a page given under an earlier grant.
    pub regranted: bool,
    /// The box of every match, as text, when poses are given.
    pub bounds: Option<Arc<str>>,
    pub cells: u64,
    pub candidates: u64,
    pub linear: bool,
    pub more: bool,
}

/// What the captured selection holds now.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Capture {
    pub members: usize,
    pub current: usize,
    pub changed: usize,
    pub unavailable: usize,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub room: Option<Room>,
    pub who: Who,
    pub grant: Option<Grant>,
    pub reply: Option<Reply>,
    /// After hidden objects were added: whether this reply's bytes are those of the same page
    /// before.
    pub same_bytes: Option<bool>,
    pub capture: Option<Capture>,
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
    /// Starts a new store of the B34/B36 room and grants the three participants.
    Load,
    /// Asks as this participant.
    AskAs(Who),
    /// The first page of the room.
    Query,
    /// The page after the last one.
    Next,
    /// Narrows the asking participant's grant.
    Narrow,
    /// Adds 10,000 of the host's annotations in the room, as one edit.
    Hide,
    /// Captures the last page as a selection.
    Capture,
    /// Checks the captured selection under the current grant.
    Check,
    /// Delivers the asking participant's first page now.
    Late,
}

/// "Room: {placements} placements · {hidden} hidden objects".
pub fn room_line(r: &Room) -> String {
    format!(
        "Room: {} placements · {} hidden objects",
        grouped(r.placements),
        grouped(r.hidden)
    )
}

/// "Grant: {sources} sources · fields {fields} · epoch {epoch}".
pub fn grant_line(g: &Grant) -> String {
    format!(
        "Grant: {} {} · fields {} · epoch {}",
        g.sources,
        if g.sources == 1 { "source" } else { "sources" },
        g.fields,
        g.epoch
    )
}

/// "Reply: items {first} to {last} of {total} · fields {fields} · {bytes} bytes", with " · under
/// the narrowed grant" after the total for a page continued after the grant changed.
pub fn reply_line(r: &Reply) -> String {
    let span = if r.last == 0 {
        "no items".to_string()
    } else {
        format!("items {} to {}", r.first, r.last)
    };
    format!(
        "Reply: {span} of {}{} · fields {} · {} bytes",
        grouped(usize::try_from(r.total).unwrap_or(usize::MAX)),
        if r.regranted {
            " · under the narrowed grant"
        } else {
            ""
        },
        r.fields,
        grouped(r.bytes)
    )
}

/// "Bounds of the matches: {bounds}" or "Bounds of the matches: not given".
pub fn bounds_line(r: &Reply) -> String {
    format!(
        "Bounds of the matches: {}",
        r.bounds.as_deref().unwrap_or("not given")
    )
}

/// "Index: a linear scan of {n} candidates" or "Index: {cells} cells probed, {n} candidates".
pub fn index_line(r: &Reply) -> String {
    if r.linear {
        format!("Index: a linear scan of {} candidates", r.candidates)
    } else {
        format!(
            "Index: {} cells probed, {} candidates",
            r.cells, r.candidates
        )
    }
}

/// "Same reply bytes as before the hidden objects: yes" (or no).
pub fn same_line(same: bool) -> String {
    format!(
        "Same reply bytes as before the hidden objects: {}",
        if same { "yes" } else { "no" }
    )
}

/// "Captured selection: {members} members · {current} current, {changed} changed, {unavailable}
/// unavailable".
pub fn capture_line(c: &Capture) -> String {
    format!(
        "Captured selection: {} members · {} current, {} changed, {} unavailable",
        c.members, c.current, c.changed, c.unavailable
    )
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.authorized).unwrap_or(false);
        w.set(st.authorized, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, LOAD, Command::Authorized(Action::Load));
    let Some(room) = &v.room else {
        return;
    };
    look::paragraph(w, page, BODY, INK, &room_line(room));
    for who in Who::ALL {
        cx.button(
            w,
            page,
            &who.caption(who == v.who),
            Command::Authorized(Action::AskAs(who)),
        );
    }
    if let Some(g) = &v.grant {
        look::label(w, page, SMALL, MUTED, &grant_line(g));
    }
    cx.button(w, page, QUERY, Command::Authorized(Action::Query));
    if v.reply.as_ref().is_some_and(|r| r.more) {
        cx.button(w, page, NEXT, Command::Authorized(Action::Next));
    }
    if v.who != Who::Host {
        cx.button(w, page, NARROW, Command::Authorized(Action::Narrow));
    }
    cx.button(w, page, LATE, Command::Authorized(Action::Late));
    if room.hidden == 0 {
        cx.button(w, page, HIDE, Command::Authorized(Action::Hide));
    }
    if let Some(r) = &v.reply {
        look::paragraph(w, page, BODY, INK, &reply_line(r));
        look::label(w, page, SMALL, MUTED, &bounds_line(r));
        look::label(w, page, SMALL, MUTED, &index_line(r));
        cx.button(w, page, CAPTURE, Command::Authorized(Action::Capture));
    }
    if let Some(same) = v.same_bytes {
        look::label(w, page, SMALL, MUTED, &same_line(same));
    }
    if let Some(c) = &v.capture {
        look::label(w, page, SMALL, MUTED, &capture_line(c));
        cx.button(w, page, CHECK, Command::Authorized(Action::Check));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_read_plainly() {
        let r = Reply {
            first: 9,
            last: 16,
            total: 10_104,
            bytes: 1_234,
            fields: "pose, name".into(),
            regranted: true,
            bounds: None,
            cells: 0,
            candidates: 52,
            linear: true,
            more: true,
        };
        assert_eq!(
            reply_line(&r),
            "Reply: items 9 to 16 of 10,104 · under the narrowed grant · fields pose, name · 1,234 bytes"
        );
        assert_eq!(bounds_line(&r), "Bounds of the matches: not given");
        assert_eq!(index_line(&r), "Index: a linear scan of 52 candidates");
        assert_eq!(
            reply_line(&Reply {
                last: 0,
                regranted: false,
                total: 0,
                ..r.clone()
            }),
            "Reply: no items of 0 · fields pose, name · 1,234 bytes"
        );
        assert_eq!(Who::Editor.caption(true), "Asking as editor");
        assert_eq!(Who::Host.caption(false), "Ask as host");
        assert_eq!(
            grant_line(&Grant {
                sources: 1,
                fields: "pose".into(),
                epoch: 2
            }),
            "Grant: 1 source · fields pose · epoch 2"
        );
        assert_eq!(
            same_line(true),
            "Same reply bytes as before the hidden objects: yes"
        );
        assert_eq!(
            capture_line(&Capture {
                members: 8,
                current: 7,
                changed: 1,
                unavailable: 0
            }),
            "Captured selection: 8 members · 7 current, 1 changed, 0 unavailable"
        );
        assert_eq!(
            hidden(10_000, 10_104),
            "Added 10,000 hidden objects: the host now sees 10,104 occurrences."
        );
    }
}
