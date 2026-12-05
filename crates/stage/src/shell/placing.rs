//! Item controls' placement flags, the item action bar's events boundary, selecting from a component,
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
//! - **The camera binding** (`command::CAMERA_BIND`, `CAMERA_UNBIND`: the old Item controls'
//!   "Bind Area to camera" and "Detach Area binding"): a drawn Area with the saved flag
//!   `PlacementFlags::CAMERA_BOUND` keeps the offset from the camera's centre it had when the flag
//!   came (bound by the command, an undo or a load: it stays where it is then), in world units, as
//!   the old binding's offset. Each frame, before a view is classified, the bound Areas of the
//!   workspace it shows (the first output's canvas view of it) are moved to its centre plus their
//!   offset, and their Areas follow in Dynamics, so their forces act on the canvas items in their
//!   new reach; a camera at rest moves nothing. A bound Area the user holds takes its offset from
//!   where the user puts it. Its moves with the camera are not saved: it comes back where it last
//!   rested by the user's hand or was bound, and follows the view from there.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_scene::{PlacementFlags, PlacementValue, SceneOp};
use lince_wire::screen::command;
use lince_wire::{ItemId, UiEvent};
use std::collections::HashMap;

/// The drawn Areas bound to the camera: each row's offset from the camera's centre, world units.
#[derive(Debug, Default)]
pub(crate) struct CameraBound {
    pub(crate) rows: HashMap<Row, [f64; 2]>,
}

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
        self.seat
            .selection
            .rows()
            .first()
            .copied()
            .or_else(|| match self.seat.router.focus() {
                Target::Native(item) => self.item_row(item),
                Target::Program(window) => self.window_row(window),
                Target::None => None,
            })
    }

    /// The flag commands; whether `cmd` is one.
    pub(crate) fn placing_command(&mut self, cmd: u32) -> bool {
        let (flag, rows) = match cmd {
            command::CAMERA_BIND | command::CAMERA_UNBIND => {
                self.camera_bind_command(cmd);
                return true;
            }
            command::WORLD_PIN_TOGGLE => (
                PlacementFlags::WORLD_PINNED,
                self.first_chosen().into_iter().collect::<Vec<_>>(),
            ),
            command::FOLLOW_SLOPE_TOGGLE => (
                PlacementFlags::FOLLOW_SLOPE,
                self.first_chosen().into_iter().collect(),
            ),
            command::EVENT_BOUNDARY_TOGGLE => {
                let rows = self.with_groups(self.seat.selection.rows());
                (
                    PlacementFlags::EVENT_BOUNDARY,
                    if rows.is_empty() {
                        self.first_chosen().into_iter().collect()
                    } else {
                        rows
                    },
                )
            }
            _ => return false,
        };
        let rows: Vec<Row> = rows
            .into_iter()
            .filter(|&r| {
                self.shell
                    .placements
                    .flags
                    .get(r as usize)
                    .is_some_and(|f| f & pl_flags::REMOVED == 0)
            })
            .collect();
        if rows.is_empty() {
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: "Select an item first.".into(),
            });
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
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Flags(PlacementFlags(new)),
                });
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
        self.send_ui(UiEvent::Subject {
            item,
            flags,
            grouped,
            one_group,
        });
        false
    }

    /// Whether row `row` is a drawn Area (an element whose Areas include a drawn one).
    fn is_drawn_area(&self, row: Row) -> bool {
        matches!(self.shell.placements.content[row as usize], ContentRef::Native(item) if self.cards.drawn_area_of(item).is_some())
    }

    /// The canvas view that shows `workspace`: the first output's that does.
    pub(crate) fn camera_view_of(&self, workspace: u8) -> Option<u32> {
        let views = &self.shell.views;
        self.outputs.iter().find_map(|out| {
            out.views.iter().copied().find(|&v| {
                views[v as usize].workspace == workspace
                    && !views[v as usize].preview
                    && !views[v as usize].is_hole()
            })
        })
    }

    /// `command::CAMERA_BIND` / `CAMERA_UNBIND` on the first chosen element, a drawn Area: its
    /// flag set or cleared and saved, one undo step.
    fn camera_bind_command(&mut self, cmd: u32) {
        let Some(row) = self.first_chosen().filter(|&r| {
            self.shell
                .placements
                .flags
                .get(r as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
                && self.is_drawn_area(r)
        }) else {
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: "Select a drawn Area first.".into(),
            });
            return;
        };
        let bits = self.shell.tiling.bits(row);
        let new = PlacementFlags(bits)
            .with(PlacementFlags::CAMERA_BOUND, cmd == command::CAMERA_BIND)
            .0;
        if new == bits {
            return;
        }
        self.apply_scene_flags(row, new, false);
        let mut ops = Vec::new();
        if self.shell.tiling.flags.get(&row).is_some_and(|f| f.known)
            && let Some(pid) = self.saved.pid(row)
        {
            ops.push(SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Flags(PlacementFlags(new)),
            });
        }
        self.save_action(ops);
    }

    /// The flag `PlacementFlags::CAMERA_BOUND` of row `row` came (`on`) or went: bound where it is
    /// now, from the camera of the view that shows its workspace; or left where it is.
    pub(crate) fn camera_bound_changed(&mut self, row: Row, on: bool) {
        if !on {
            self.shell.camera_bound.rows.remove(&row);
            return;
        }
        let ws = self.shell.placements.workspace[row as usize];
        let centre = self
            .camera_view_of(ws)
            .map_or([0.0, 0.0], |v| self.shell.views[v as usize].camera.centre);
        let p = self.shell.placements.resolved[row as usize].pos;
        self.shell
            .camera_bound
            .rows
            .insert(row, [p[0] - centre[0], p[1] - centre[1]]);
    }

    /// Before view `view` is classified for a frame: the bound Areas of the workspace it shows
    /// take their place from its camera, and their Areas follow in Dynamics. A camera at rest
    /// moves nothing; with nothing bound, one branch.
    pub(crate) fn follow_camera(&mut self, view: u32) {
        if self.shell.camera_bound.rows.is_empty() {
            return;
        }
        let v = &self.shell.views[view as usize];
        let (ws, centre) = (v.workspace, v.camera.centre);
        if self.camera_view_of(ws) != Some(view) {
            return;
        }
        let held = match self.seat.grab {
            Grab::Move { row, .. } | Grab::Resize { row, .. } => Some(row),
            _ => None,
        };
        let shell = &mut self.shell;
        let mut moves = Vec::new();
        for (&row, offset) in shell.camera_bound.rows.iter_mut() {
            if shell.placements.workspace.get(row as usize) != Some(&ws)
                || shell.placements.flags[row as usize] & pl_flags::REMOVED != 0
            {
                continue;
            }
            let p = shell.placements.resolved[row as usize].pos;
            if held == Some(row) {
                *offset = [p[0] - centre[0], p[1] - centre[1]];
                continue;
            }
            let to = [centre[0] + offset[0], centre[1] + offset[1]];
            if (to[0] - p[0]).abs() > 1e-9 || (to[1] - p[1]).abs() > 1e-9 {
                moves.push((row, to));
            }
        }
        moves.sort_unstable_by_key(|m| m.0);
        for (row, to) in moves {
            if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                self.move_item(item, to[0], to[1]);
                self.owner_moved(item);
            }
        }
    }
}
