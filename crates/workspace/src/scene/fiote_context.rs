use super::one_store::grouped;
use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Fiote context";
pub const CLOSE: &str = "Close Fiote context";
pub const LOAD: &str = "Load the context room";
pub const CORNER: &str = "Select the display corner";
pub const MANY: &str = "Select 10,000 hidden annotations";
pub const WHOLE: &str = "Ask for Fiote's whole context";
pub const SINCE: &str = "Ask for what changed since";
pub const NEXT: &str = "Next page of the context";
pub const MOVE: &str = "Move a selected object by hand";
pub const HAND: &str = "Ask Fiote with this context";

pub const OPENED: &str = "Fiote is given a bounded context of the selection.";
pub const LOADED: &str = "Loaded the B34/B36 room for Fiote's context.";
pub const SELECTED_CORNER: &str = "Selected the display corner: 16 occurrences.";
pub const SELECTED_MANY: &str = "Selected 10,000 hidden annotations.";
pub const PAGED: &str = "Gave the next page of the context.";
pub const EXPIRED: &str = "The continuation expired: the selection changed since it was given.";
pub const NO_ROOM: &str = "Load the context room first.";
pub const NO_SELECTION: &str = "Select something first.";
pub const NO_NEXT: &str = "The context has no next page.";
pub const NO_SINCE: &str = "Ask for the whole context first.";
pub const TOO_WIDE: &str =
    "Fiote's delegation covers at most 256 placements: select the display corner.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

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
#[schemars(description = "Whose grant the context is read under.")]
#[serde(rename_all = "kebab-case")]
pub enum Reader {
    #[default]
    Host,
    Visitor,
}

impl Reader {
    pub const ALL: [Reader; 2] = [Reader::Host, Reader::Visitor];

    pub fn name(self) -> &'static str {
        match self {
            Reader::Host => "host",
            Reader::Visitor => "visitor",
        }
    }

    pub fn caption(self, reading: bool) -> String {
        format!(
            "{} as {}",
            if reading { "Reading" } else { "Read" },
            self.name()
        )
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[schemars(description = "What is selected.")]
#[serde(rename_all = "kebab-case")]
pub enum Chosen {
    Corner,
    Many,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Selection {
    pub chosen: Chosen,
    pub occurrences: usize,
    pub cap: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Omitted {
    pub fields: Arc<str>,
    pub unavailable: u64,
    pub members: u64,
    pub nearby: u64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Shown {
    pub delta: Option<(usize, usize)>,
    pub total: u64,
    pub first: u64,
    pub last: u64,
    pub frame: Option<Arc<str>>,
    pub bounds: Option<Arc<str>>,
    pub nearby: usize,
    pub omitted: Omitted,
    pub bytes: usize,
    pub cap: usize,
    pub revision: Arc<str>,
    pub more: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Handed {
    pub delta: Option<(usize, usize)>,
    pub total: u64,
    pub unavailable: u64,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub room: Option<usize>,
    pub reader: Reader,
    pub selection: Option<Selection>,
    pub shown: Option<Shown>,
    pub since: bool,
    pub handed: Option<Handed>,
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
    #[schemars(description = "Starts a new store of the B34/B36 room and grants its participants.")]
    Load,
    #[schemars(description = "Reads as this participant.")]
    ReadAs(Reader),
    #[schemars(
        description = "Selects the display corner, or 10,000 hidden annotations (added as one edit the first\ntime)."
    )]
    Select(Chosen),
    #[schemars(description = "The whole context of the selection, its first page.")]
    Whole,
    #[schemars(description = "What changed since the context the reader was given last.")]
    Since,
    #[schemars(description = "The page after the last one.")]
    Next,
    #[schemars(
        description = "Moves the last selected placement 0.25 m along X through the native controls."
    )]
    Move,
    #[schemars(
        description = "Captures a delegated request for Fiote carrying the selection's context."
    )]
    Hand,
}

pub fn moved(name: &str) -> String {
    format!("Moved {name} 0.25 m along X by hand.")
}

pub fn gave(reader: Reader, s: &Shown) -> String {
    match s.delta {
        None => format!(
            "Gave the {} the whole context: {} members.",
            reader.name(),
            grouped(usize::try_from(s.total).unwrap_or(usize::MAX))
        ),
        Some((changed, removed)) => format!(
            "Gave the {} a delta: {changed} changed, {removed} removed.",
            reader.name()
        ),
    }
}

pub fn asked(h: &Handed) -> String {
    match h.delta {
        None => format!(
            "Asked Fiote with the whole context: {} members.",
            grouped(usize::try_from(h.total).unwrap_or(usize::MAX))
        ),
        Some((changed, removed)) => {
            format!("Asked Fiote with a delta: {changed} changed, {removed} removed.")
        }
    }
}

pub fn room_line(placements: usize) -> String {
    format!("Context room: {} placements", grouped(placements))
}

pub fn selection_line(s: &Selection) -> String {
    format!(
        "Selection: {} · {} occurrences",
        match s.chosen {
            Chosen::Corner => "the display corner",
            Chosen::Many => "10,000 hidden annotations",
        },
        grouped(s.occurrences)
    )
}

pub fn context_line(s: &Shown) -> String {
    let total = grouped(usize::try_from(s.total).unwrap_or(usize::MAX));
    match s.delta {
        None => {
            let page = if s.last == 0 {
                "no members on this page".to_string()
            } else {
                format!("page {} to {}", s.first, s.last)
            };
            format!(
                "Context: whole · {total} members · {page} · revision {}",
                s.revision
            )
        }
        Some((changed, removed)) => format!(
            "Context: delta · {changed} changed, {removed} removed of {total} members · revision {}",
            s.revision
        ),
    }
}

pub fn frame_line(s: &Shown) -> String {
    format!(
        "Frame: {} · units m",
        s.frame.as_deref().unwrap_or("not given")
    )
}

pub fn bounds_line(s: &Shown) -> String {
    format!("Bounds: {}", s.bounds.as_deref().unwrap_or("not given"))
}

pub fn withheld_line(s: &Shown) -> String {
    format!("Withheld fields: {}", s.omitted.fields)
}

pub fn unavailable_line(s: &Shown, selected: usize) -> String {
    format!(
        "Unavailable: {} of {} selected",
        grouped(usize::try_from(s.omitted.unavailable).unwrap_or(usize::MAX)),
        grouped(selected)
    )
}

pub fn rest_line(s: &Shown) -> String {
    format!(
        "Nearby: {} permitted items given · later pages: {} members · nearby not given: {}",
        s.nearby,
        grouped(usize::try_from(s.omitted.members).unwrap_or(usize::MAX)),
        grouped(usize::try_from(s.omitted.nearby).unwrap_or(usize::MAX))
    )
}

pub fn bytes_line(s: &Shown) -> String {
    format!(
        "{} the byte cap of {}: {} bytes",
        if s.bytes <= s.cap { "Within" } else { "Over" },
        grouped(s.cap),
        grouped(s.bytes)
    )
}

pub fn handed_line(h: &Handed) -> String {
    match h.delta {
        None => format!(
            "Fiote's request carries the whole context: {} members, {} unavailable",
            grouped(usize::try_from(h.total).unwrap_or(usize::MAX)),
            grouped(usize::try_from(h.unavailable).unwrap_or(usize::MAX))
        ),
        Some((changed, removed)) => {
            format!("Fiote's request carries a delta: {changed} changed, {removed} removed")
        }
    }
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.fiote_context).unwrap_or(false);
        w.set(st.fiote_context, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, LOAD, Command::FioteContext(Action::Load));
    let Some(placements) = v.room else {
        return;
    };
    look::paragraph(w, page, BODY, INK, &room_line(placements));
    for reader in Reader::ALL {
        cx.button(
            w,
            page,
            &reader.caption(reader == v.reader),
            Command::FioteContext(Action::ReadAs(reader)),
        );
    }
    cx.button(
        w,
        page,
        CORNER,
        Command::FioteContext(Action::Select(Chosen::Corner)),
    );
    cx.button(
        w,
        page,
        MANY,
        Command::FioteContext(Action::Select(Chosen::Many)),
    );
    let Some(selection) = &v.selection else {
        return;
    };
    look::label(w, page, SMALL, MUTED, &selection_line(selection));
    cx.button(w, page, WHOLE, Command::FioteContext(Action::Whole));
    if v.since {
        cx.button(w, page, SINCE, Command::FioteContext(Action::Since));
    }
    if v.shown.as_ref().is_some_and(|s| s.more) {
        cx.button(w, page, NEXT, Command::FioteContext(Action::Next));
    }
    cx.button(w, page, MOVE, Command::FioteContext(Action::Move));
    if selection.chosen == Chosen::Corner {
        cx.button(w, page, HAND, Command::FioteContext(Action::Hand));
    }
    if let Some(s) = &v.shown {
        look::paragraph(w, page, BODY, INK, &context_line(s));
        look::label(w, page, SMALL, MUTED, &frame_line(s));
        look::label(w, page, SMALL, MUTED, &bounds_line(s));
        look::label(w, page, SMALL, MUTED, &withheld_line(s));
        look::label(
            w,
            page,
            SMALL,
            MUTED,
            &unavailable_line(s, selection.occurrences),
        );
        look::label(w, page, SMALL, MUTED, &rest_line(s));
        look::label(w, page, SMALL, MUTED, &bytes_line(s));
    }
    if let Some(h) = &v.handed {
        look::label(w, page, SMALL, MUTED, &handed_line(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_read_plainly() {
        let s = Shown {
            delta: None,
            total: 16,
            first: 1,
            last: 9,
            frame: Some("root".into()),
            bounds: None,
            nearby: 0,
            omitted: Omitted {
                fields: "none".into(),
                unavailable: 0,
                members: 7,
                nearby: 40,
            },
            bytes: 1_990,
            cap: 2_048,
            revision: "0123456789ab".into(),
            more: true,
        };
        assert_eq!(
            context_line(&s),
            "Context: whole · 16 members · page 1 to 9 · revision 0123456789ab"
        );
        assert_eq!(frame_line(&s), "Frame: root · units m");
        assert_eq!(bounds_line(&s), "Bounds: not given");
        assert_eq!(withheld_line(&s), "Withheld fields: none");
        assert_eq!(unavailable_line(&s, 16), "Unavailable: 0 of 16 selected");
        assert_eq!(
            rest_line(&s),
            "Nearby: 0 permitted items given · later pages: 7 members · nearby not given: 40"
        );
        assert_eq!(bytes_line(&s), "Within the byte cap of 2,048: 1,990 bytes");
        let d = Shown {
            delta: Some((1, 0)),
            total: 10_000,
            ..s.clone()
        };
        assert_eq!(
            context_line(&d),
            "Context: delta · 1 changed, 0 removed of 10,000 members · revision 0123456789ab"
        );
        assert_eq!(
            gave(Reader::Host, &d),
            "Gave the host a delta: 1 changed, 0 removed."
        );
        assert_eq!(
            gave(Reader::Visitor, &s),
            "Gave the visitor the whole context: 16 members."
        );
        assert_eq!(Reader::Visitor.caption(true), "Reading as visitor");
        assert_eq!(Reader::Host.caption(false), "Read as host");
        let h = Handed {
            delta: None,
            total: 8,
            unavailable: 8,
        };
        assert_eq!(
            handed_line(&h),
            "Fiote's request carries the whole context: 8 members, 8 unavailable"
        );
        assert_eq!(asked(&h), "Asked Fiote with the whole context: 8 members.");
        assert_eq!(
            selection_line(&Selection {
                chosen: Chosen::Many,
                occurrences: 10_000,
                cap: 32_768
            }),
            "Selection: 10,000 hidden annotations · 10,000 occurrences"
        );
        assert_eq!(
            moved("Public shelf"),
            "Moved Public shelf 0.25 m along X by hand."
        );
    }
}
