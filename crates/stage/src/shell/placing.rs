use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_scene::{PlacementFlags, PlacementValue, SceneOp};
use lince_wire::screen::command;
use lince_wire::{ItemId, UiEvent};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub(crate) struct CameraBound {
    pub(crate) rows: HashMap<Row, [f64; 2]>,
}

#[derive(Debug, Default)]
pub(crate) struct Subject {
    item: Option<ItemId>,
    told: Option<(ItemId, u32, bool, bool)>,
}

impl<H: Host> Stage<H> {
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

    pub(crate) fn select_items(&mut self, items: &[ItemId]) {
        let rows: Vec<Row> = items.iter().filter_map(|&i| self.item_row(i)).collect();
        if !rows.is_empty() {
            self.select_rows(&rows);
        }
    }

    pub(crate) fn set_subject(&mut self, item: Option<ItemId>) {
        self.shell.subject.item = item;
        self.shell.subject.told = None;
        self.subject_due();
    }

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

    fn is_drawn_area(&self, row: Row) -> bool {
        matches!(self.shell.placements.content[row as usize], ContentRef::Native(item) if self.cards.drawn_area_of(item).is_some())
    }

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
