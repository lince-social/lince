use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "One store";
pub const CLOSE: &str = "Close one store";
pub const FILL: &str = "Fill a grid of 10,000";
pub const MOVE: &str = "Move one placement";
pub const INTERRUPT: &str = "Interrupt the next save";
pub const REOPEN: &str = "Reopen the one store";

pub const OPENED: &str = "Each edit of a model document is saved as one small record.";
pub const MOVED: &str = "Moved one placement and saved the move as one record.";
pub const ARMED: &str = "The next save stops between its append and its sync.";
pub const NO_STORE: &str = "Fill a grid or reopen the one store first.";
pub const NOTHING_TO_REOPEN: &str = "No one store to reopen. Fill a grid first.";
pub const NOT_EMPTY: &str = "Choose an empty folder to fill a grid in.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn filled(count: usize, revision: &str) -> String {
    format!(
        "Filled a grid of {} placements. Revision {revision}.",
        grouped(count)
    )
}

pub fn interrupted(bytes: usize) -> String {
    format!(
        "The save stopped after {bytes} bytes, before its sync. Nothing was acknowledged. Reopen the one store."
    )
}

pub fn reopened(count: usize, replayed: u64, dropped: usize) -> String {
    format!(
        "Reopened the one store: {} placements, {replayed} {} recovered, {dropped} bytes of an unfinished save dropped.",
        grouped(count),
        if replayed == 1 { "edit" } else { "edits" }
    )
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub placements: usize,
    pub revision: Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Write {
    pub bytes: usize,
    pub micros: u64,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub last_write: Option<Write>,
    pub armed: bool,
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
        description = "Asks for an empty folder and starts a new store there of a document of 10,000 placements."
    )]
    Fill,
    #[schemars(description = "Moves the next placement by a millimetre, as one edit.")]
    Move,
    #[schemars(description = "The next save stops between its append and its sync.")]
    Interrupt,
    #[schemars(description = "Asks for the folder of a store, opens it and recovers its document.")]
    Reopen,
}

pub fn store_line(s: &Store) -> String {
    format!(
        "One store: {} placements · revision {}",
        grouped(s.placements),
        s.revision
    )
}

pub fn last_write(w: &Write) -> String {
    format!(
        "Last write: {} bytes, acknowledged in {:.2} ms",
        w.bytes,
        w.micros as f64 / 1_000.0
    )
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.one_store).unwrap_or(false);
        w.set(st.one_store, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, FILL, Command::OneStore(Action::Fill));
    match &v.store {
        Some(s) => {
            look::paragraph(w, page, BODY, INK, &store_line(s));
            cx.button(w, page, MOVE, Command::OneStore(Action::Move));
            if !v.armed {
                cx.button(w, page, INTERRUPT, Command::OneStore(Action::Interrupt));
            }
        }
        None => {
            cx.button(w, page, REOPEN, Command::OneStore(Action::Reopen));
        }
    }
    if let Some(write) = &v.last_write {
        look::label(w, page, SMALL, MUTED, &last_write(write));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_writes_read_plainly() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(10_000), "10,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(
            last_write(&Write {
                bytes: 177,
                micros: 840
            }),
            "Last write: 177 bytes, acknowledged in 0.84 ms"
        );
        assert_eq!(
            reopened(10_000, 1, 89),
            "Reopened the one store: 10,000 placements, 1 edit recovered, 89 bytes of an unfinished save dropped."
        );
    }
}
