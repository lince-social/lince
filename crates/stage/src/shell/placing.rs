//! Item controls' placement flags, the item action bar's events boundary, selecting from a tool,
//! and what Content follows of its subject's placement (parity round 3: the old Item controls'
//! "World pin" and "Follow slope", the old item bar's Ungroup / Detach shown only for a grouped
//! item and its events-boundary toggle, the old Areas tab's "Add square" selecting the new Area).
//!
//! - **The flag commands** (`command::WORLD_PIN_TOGGLE`, `FOLLOW_SLOPE_TOGGLE`,
//!   `EVENT_BOUNDARY_TOGGLE`) flip a saved placement flag the Stage holds as the scene's word
//!   (`PlacementFlags::WORLD_PINNED`, `FOLLOW_SLOPE`, `EVENT_BOUNDARY`): the first two on the first
//!   selected element (with nothing selected, the one with the keyboard), as the old controls did
//!   on their subject; the boundary on the selection with its groups made whole, as the old one did
//!   on the group — set on all when none has it, else cleared on all. One saved action each.
//!   Depth, position, orientation and the look in 3D are the scene's to read and change (an element
//!   of a flat workspace holds none of them here): the Program's scene worker does those.
//! - **`ShellRequest::Select`:** the selection becomes the elements named.
//! - **The subject** (`ShellRequest::Subject`): the element Content follows. Its flags, whether it
//!   or another selected element is grouped and whether every selected element is in its group
//!   are told at once (`UiEvent::Subject`) and again when they change by any path — a command, a
//!   key, an undo, a load — compared once at the end of a turn; one branch while there is none.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use lince_scene::{PlacementFlags, PlacementValue, SceneOp};
use lince_wire::screen::command;
use lince_wire::{ItemId, UiEvent};

/// What the Stage keeps of the subject Content follows.
#[derive(Debug, Default)]
pub(crate) struct Subject {
    item: Option<ItemId>,
    /// What was told last: flags, grouped, one group.
    told: Option<(ItemId, u32, bool, bool)>,
}

impl<H: Host> Stage<H> {
    /// The first selected row, else the row with the keyboard: what a flag command acts on.
    fn first_chosen(&self) -> Option<Row> {
        self.seat.selection.rows().first().copied().or_else(|| match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        })
    }

    /// The flag commands; whether `cmd` is one.
    pub(crate) fn placing_command(&mut self, cmd: u32) -> bool {
        let (flag, rows) = match cmd {
            command::WORLD_PIN_TOGGLE => (PlacementFlags::WORLD_PINNED, self.first_chosen().into_iter().collect::<Vec<_>>()),
            command::FOLLOW_SLOPE_TOGGLE => (PlacementFlags::FOLLOW_SLOPE, self.first_chosen().into_iter().collect()),
            command::EVENT_BOUNDARY_TOGGLE => {
                let rows = self.with_groups(self.seat.selection.rows());
                (PlacementFlags::EVENT_BOUNDARY, if rows.is_empty() { self.first_chosen().into_iter().collect() } else { rows })
            }
            _ => return false,
        };
        let rows: Vec<Row> = rows.into_iter().filter(|&r| self.shell.placements.flags.get(r as usize).is_some_and(|f| f & pl_flags::REMOVED == 0)).collect();
        if rows.is_empty() {
            self.send_ui(UiEvent::CommandRefused { command: cmd, reason: "Select an item first.".into() });
            return true;
        }
        let on = !rows.iter().any(|&r| self.shell.tiling.bits(r) & flag != 0);
        let mut ops = Vec::new();
        for row in rows {
            let new = PlacementFlags(self.shell.tiling.bits(row)).with(flag, on).0;
            if new == self.shell.tiling.bits(row) {
                continue;
            }
            self.apply_scene_flags(row, new, false);
            if self.shell.tiling.flags.get(&row).is_some_and(|f| f.known)
                && let Some(pid) = self.saved.pid(row)
            {
                ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Flags(PlacementFlags(new)) });
            }
        }
        self.save_action(ops);
        true
    }

    /// `ShellRequest::Select`: the selection becomes `items` (those with a placement).
    pub(crate) fn select_items(&mut self, items: &[ItemId]) {
        let rows: Vec<Row> = items.iter().filter_map(|&i| self.item_row(i)).collect();
        if !rows.is_empty() {
            self.select_rows(&rows);
        }
    }

    /// `ShellRequest::Subject`: Content follows `item` from now on (`None`: nothing), told at once.
    pub(crate) fn set_subject(&mut self, item: Option<ItemId>) {
        self.shell.subject.item = item;
        self.shell.subject.told = None;
        self.subject_due();
    }

    /// The subject's facts told again when they changed. One branch while there is none.
    pub(crate) fn subject_due(&mut self) -> bool {
        let Some(item) = self.shell.subject.item else {
            return false;
        };
        let Some(row) = self.item_row(item) else {
            return false;
        };
        let flags = self.shell.tiling.bits(row);
        let groups = &self.shell.groups;
        let mine = groups.of(row);
        let selected = self.seat.selection.rows();
        let grouped = mine.is_some() || selected.iter().any(|&r| groups.of(r).is_some());
        let one_group = mine.is_some() && selected.iter().all(|&r| groups.of(r) == mine);
        let facts = (item, flags, grouped, one_group);
        if self.shell.subject.told == Some(facts) {
            return false;
        }
        self.shell.subject.told = Some(facts);
        self.send_ui(UiEvent::Subject { item, flags, grouped, one_group });
        false
    }
}
