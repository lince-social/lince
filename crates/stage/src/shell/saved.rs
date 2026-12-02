//! The user's changes to placements are saved by the Stage itself (design: `02f` §15; the
//! Program's J-21 and J-22): at the end of each gesture on a placement, one batch of scene
//! operations goes into the journal's sender, which the Program hands over as a
//! [`lince_scene::BatchSink`]. The Stage names no journal (I1) and pumps the sink once per turn.
//!
//! - **Saved placements** carry the persistent id the Program gave when it mapped them from the
//!   saved scene (`set_item_pid`, `set_window_pid`; workspaces with `set_workspace_pid`). A move
//!   is `SetPlacement { Pos }`; a resize is `SetPlacement { Natural }` then `{ Pos }`. An element
//!   pinned to the screen keeps its pin's anchor and takes the new offset: a move is `{ Pin }`, a
//!   resize `{ Natural }` then `{ Pin }`, and its `pos` is never written (J-23, DS-18).
//! - **Derived cards** (an Area's members placed by its arrangement) are not saved; the first
//!   time the user moves or resizes one, the Stage creates its `Member { owner, key }` placement
//!   (`AddPlacement`, a fresh id, stacked just above the nearest saved placement below it) and
//!   from then on it is a saved placement like any other. The Record's uid is the Program's to
//!   fill (its sink knows the key → uid map).
//! - A gesture on a placement without an id (an unsaved window, a card whose owner or workspace
//!   has none) saves nothing.
//! - Each user action is one undo group, never reused across runs (a counter seeded with the
//!   wall-clock milliseconds).

use crate::host::Host;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use lince_scene::{Batch, BatchSink, Content, NewPlacement, Pid, Placement, PlacementValue, SceneOp, Summary, UndoGroup, WorldPos, ZAt};
use lince_wire::{ItemId, WindowId};
use std::collections::HashMap;

/// The Stage's side of the saved scene.
pub(crate) struct Saved {
    sink: Option<Box<dyn BatchSink>>,
    /// Persistent id of each placement row the Program mapped from the saved scene (NIL: none).
    row_pids: Vec<Pid>,
    /// The row of each persistent id: `row_pids` inverted, for an undo's replay by id (DS-84).
    pid_rows: HashMap<Pid, Row>,
    /// Persistent id of each workspace.
    ws_pids: Vec<Pid>,
    next_group: UndoGroup,
    /// Batches handed to the sink.
    pub pushed: u64,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saved").field("sink", &self.sink.is_some()).field("pushed", &self.pushed).finish_non_exhaustive()
    }
}

impl Default for Saved {
    fn default() -> Self {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        Saved { sink: None, row_pids: Vec::new(), pid_rows: HashMap::new(), ws_pids: Vec::new(), next_group: (ms << 16).max(1), pushed: 0 }
    }
}

impl Saved {
    pub fn pid(&self, row: Row) -> Option<Pid> {
        self.row_pids.get(row as usize).copied().filter(|p| !p.is_nil())
    }

    /// Row `row` shows the placement `pid` (NIL: none). One id names one row: a row that held
    /// `pid` before lets it go, and the row's earlier id is forgotten.
    fn set_pid(&mut self, row: Row, pid: Pid) {
        let i = row as usize;
        if self.row_pids.len() <= i {
            self.row_pids.resize(i + 1, Pid::NIL);
        }
        let old = std::mem::replace(&mut self.row_pids[i], pid);
        if !old.is_nil() && self.pid_rows.get(&old) == Some(&row) {
            self.pid_rows.remove(&old);
        }
        if !pid.is_nil()
            && let Some(other) = self.pid_rows.insert(pid, row).filter(|&r| r != row)
            && let Some(p) = self.row_pids.get_mut(other as usize)
        {
            *p = Pid::NIL;
        }
    }

    /// Row `row` shows placement `pid` from now on (a member card made again by an undo, DS-84).
    pub(crate) fn set_row_pid(&mut self, row: Row, pid: Pid) {
        self.set_pid(row, pid);
    }

    /// The row that shows placement `pid`, if the Stage holds it.
    pub(crate) fn row_of(&self, pid: Pid) -> Option<Row> {
        self.pid_rows.get(&pid).copied()
    }

    pub(crate) fn ws_pid(&self, workspace: u8) -> Option<Pid> {
        self.ws_pids.get(workspace as usize).copied().filter(|p| !p.is_nil())
    }

    /// The Stage's workspace with persistent id `pid`.
    pub(crate) fn ws_of(&self, pid: Pid) -> Option<u8> {
        if pid.is_nil() {
            return None;
        }
        self.ws_pids.iter().position(|&p| p == pid).map(|w| w as u8)
    }

    fn group(&mut self) -> UndoGroup {
        let g = self.next_group;
        self.next_group += 1;
        g
    }

    fn push(&mut self, batch: Batch) {
        if let Some(s) = self.sink.as_mut() {
            s.push(batch);
            self.pushed += 1;
        }
    }
}

/// A placement colour of the wire's literal form (`r | g << 8 | b << 16 | a << 24`) as the saved
/// scene writes it (`0xRRGGBBAA`); both premultiplied.
pub fn scene_colour(literal: u32) -> u32 {
    let [r, g, b, a] = literal.to_le_bytes();
    u32::from_be_bytes([r, g, b, a])
}

impl<H: Host> Stage<H> {
    /// Where the user's changes go: the journal's sender (`lince_scene::BatchSink`). Call before
    /// `run`. Without one, nothing is saved.
    pub fn set_batch_sink(&mut self, sink: Box<dyn BatchSink>) {
        self.saved.sink = Some(sink);
    }

    /// The persistent id of a workspace of the saved scene.
    pub fn set_workspace_pid(&mut self, workspace: u8, pid: Pid) {
        let i = workspace as usize;
        if self.saved.ws_pids.len() <= i {
            self.saved.ws_pids.resize(i + 1, Pid::NIL);
        }
        self.saved.ws_pids[i] = pid;
    }

    /// The Stage's workspace that shows saved workspace `pid`, when it holds it (the Program
    /// sends a new window where an opening rule says, P-90).
    pub fn workspace_of_pid(&self, pid: Pid) -> Option<u8> {
        self.saved.ws_of(pid)
    }

    /// The persistent id of the saved placement an item shows.
    pub fn set_item_pid(&mut self, item: ItemId, pid: Pid) {
        if let Some(row) = self.item_row(item) {
            self.saved.set_pid(row, pid);
            // A saved element is one a drawn Area of its workspace may make a body (DS-130).
            self.shell.area_bodies.touch(self.shell.placements.workspace[row as usize]);
        }
    }

    /// The persistent id of the saved placement a window shows.
    pub fn set_window_pid(&mut self, window: WindowId, pid: Pid) {
        if let Some(row) = self.window_row(window) {
            self.saved.set_pid(row, pid);
        }
    }

    /// The persistent id of the placement an item shows, if it is saved (a derived card gets one
    /// at its first change).
    pub fn item_pid(&self, item: ItemId) -> Option<Pid> {
        self.item_row(item).and_then(|row| self.saved.pid(row))
    }

    /// Batches handed to the sink so far.
    pub fn batches_pushed(&self) -> u64 {
        self.saved.pushed
    }

    /// Moves batches that waited for room in the journal's queue: once per turn.
    pub(crate) fn pump_batches(&mut self) {
        if let Some(s) = self.saved.sink.as_mut() {
            s.pump();
        }
    }

    /// Placements one user action changed (a move, a resize, a gather, a figure moved or resized
    /// together), each moved and with `true` resized: one batch, one undo group. A derived card
    /// becomes a saved member — except in a graph layout, which owns its cards' places: there a
    /// drag is held and released into the layout, and only a member (pinned, R27) keeps a saved
    /// place.
    pub(crate) fn placements_changed_by_user(&mut self, rows: &[(Row, bool)]) {
        let mut ops = Vec::new();
        for &(row, resized) in rows {
            self.change_ops(row, resized, &mut ops);
            // A called scratch item the user moved keeps that place as its own (DS-88).
            self.scratch_moved(row);
            // A card that rests beside a point of its owner takes the side it was dropped on
            // (DS-93).
            self.card_dropped(row);
        }
        self.save_action(ops);
        // What the user dropped inside a drawn Area's reach is a body from now on, and what was
        // dropped out of every reach is none (DS-130; one branch while no drawn Area is on).
        self.area_bodies_dropped(rows);
    }

    /// A change of groups as one user action (`05al` §7, DS-50): `add`, the new scene group, first;
    /// then each saved member's group; then the groups that ended (no placement refers to them by
    /// then). Unsaved members (derived cards, windows without an id) are the Stage's alone.
    pub(crate) fn save_groups(&mut self, add: Option<Pid>, members: &[(Row, Option<Pid>)], ended: &[Pid]) {
        let mut ops = Vec::new();
        if let Some(pid) = add {
            ops.push(SceneOp::AddGroup { group: Box::new(lince_scene::Group { pid, parent: None, name: None, orientation: None }), settings: Vec::new() });
        }
        for &(row, group) in members {
            if let Some(pid) = self.saved.pid(row) {
                ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Group(group) });
            }
        }
        for &g in ended {
            if Some(g) != add {
                ops.push(SceneOp::RemoveGroup(g));
            }
        }
        // A group with no saved member was never saved: nothing to say about it.
        if ops.iter().any(|op| matches!(op, SceneOp::SetPlacement { .. })) || ops.iter().any(|op| matches!(op, SceneOp::RemoveGroup(_))) {
            self.save_action(ops);
        }
    }

    /// The operations of one user action as one batch and one undo group; nothing for none.
    pub(crate) fn save_action(&mut self, ops: Vec<SceneOp>) {
        if !ops.is_empty() {
            let group = self.saved.group();
            self.saved.push(Batch { group, ops });
        }
    }

    /// Gives the placement of item `follower` the box of item `leader` — its centre and its size —
    /// and saves the follower's new place and size outside every undo group: an element's Area of
    /// influence following it when the user resizes it (the Command Castle's, as the old one's
    /// did). False when either is gone or their boxes already agree.
    pub fn follow_box(&mut self, leader: ItemId, follower: ItemId) -> bool {
        let (Some(l), Some(f)) = (self.item_row(leader), self.item_row(follower)) else {
            return false;
        };
        let pl = &self.shell.placements;
        let (pos, half) = (pl.resolved[l as usize].pos, pl.half_ext[l as usize]);
        let (fpos, fhalf) = (pl.resolved[f as usize].pos, pl.half_ext[f as usize]);
        if fpos[0] == pos[0] && fpos[1] == pos[1] && fhalf[0] == half[0] && fhalf[1] == half[1] {
            return false;
        }
        self.resize_item(follower, [2.0 * half[0], 2.0 * half[1]]);
        self.move_item(follower, pos[0], pos[1]);
        let mut ops = Vec::new();
        self.change_ops(f, true, &mut ops);
        self.save_unattended(ops);
        true
    }

    /// Operations that are no user action (where a drawn Area's physics left elements, DS-130):
    /// one batch outside every undo group; nothing for none.
    pub(crate) fn save_unattended(&mut self, ops: Vec<SceneOp>) {
        if !ops.is_empty() {
            self.saved.push(Batch { group: 0, ops });
        }
    }

    /// Row `row` was removed (DS-36): its persistent id, forgotten, so that nothing saves an
    /// operation on it again.
    pub(crate) fn forget_pid(&mut self, row: Row) -> Option<Pid> {
        let pid = self.saved.pid(row)?;
        self.saved.set_pid(row, Pid::NIL);
        Some(pid)
    }

    /// The scene operations of one placement's change, appended to `ops`.
    fn change_ops(&mut self, row: Row, resized: bool, ops: &mut Vec<SceneOp>) {
        // Tiling never writes a member's own position or size (W3, L3; DS-85).
        if self.tiled_member(row) {
            return;
        }
        if self.shell.placements.workspace.get(row as usize).is_some_and(|&w| self.is_screen_workspace(w)) {
            // A pinned element: its pin keeps its anchor and takes the new place, and that pin is
            // what is saved (J-23); its `pos` is left alone. A resize saves the natural size first.
            let before = self.row_pin(row);
            let pin = self.pinned_moved(row);
            let Some(pid) = self.saved.pid(row) else {
                return;
            };
            if resized {
                // A program window's size is the one asked of its program (DS-91).
                let natural = self.wanted_size(row);
                ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Natural(natural) });
            }
            if let Some(p) = pin.filter(|&p| Some(p) != before) {
                ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Pin(Some(lince_scene::Pin { anchor: p.anchor, offset: p.offset, scale: p.scale })) });
            }
            return;
        }
        let pl = &self.shell.placements;
        let Some(pose) = pl.resolved.get(row as usize) else {
            return;
        };
        // A program window still resizing is saved as it will be: the box asked of its program
        // (DS-91).
        let (centre, natural) = self.wanted_box(row);
        let pos = WorldPos::from_units([centre[0], centre[1], pose.pos[2]]);
        if let Some(pid) = self.saved.pid(row) {
            if resized {
                ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Natural(natural) });
            }
            ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Pos(pos) });
            return;
        }
        // A derived card: from now on it stays where the user put it, saved as a member.
        let ContentRef::Native(item) = pl.content[row as usize] else {
            return;
        };
        // A graph's cards are its layout's, and a card beside a point of its owner is never saved
        // (TC46, DS-93).
        if self.is_graph_body(row) || self.is_anchored_card(row) {
            return;
        }
        let orientation = pose.is_rotated().then_some(pose.rot);
        let Some(card) = self.cards.make_member(item) else {
            return;
        };
        let workspace = pl.workspace[row as usize];
        let (Some(owner), Some(ws)) = (self.item_row(card.owner).and_then(|r| self.saved.pid(r)), self.saved.ws_pid(workspace)) else {
            return;
        };
        let pid = Pid::generate();
        let mut placement = Placement::new(pid, ws, Content::Member { owner, key: card.key, record: "".into() }, pos, natural);
        placement.orientation = orientation;
        placement.summary = Summary { title: card.title, colour: scene_colour(card.colour), ..Summary::default() };
        let at = self.saved_below(row).map_or(ZAt::Bottom, ZAt::Above);
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement { placement, at, area: None, settings: Vec::new() })));
        self.saved.set_pid(row, pid);
    }

    /// The nearest saved placement below `row` in its workspace's stacking order.
    fn saved_below(&self, row: Row) -> Option<Pid> {
        let pl = &self.shell.placements;
        let ws = self.shell.workspaces.get(pl.workspace[row as usize] as usize)?;
        let rank = pl.z_rank[row as usize] as usize;
        ws.z_list.get(..rank)?.iter().rev().find_map(|&r| self.saved.pid(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_rewritten_from_the_wire_literal_to_the_scenes_order() {
        assert_eq!(scene_colour(lince_wire::premul_rgba8(0x10, 0x20, 0x30, 0xFF)), 0x1020_30FF);
    }

    #[test]
    fn one_persistent_id_names_one_row() {
        let mut s = Saved::default();
        let (a, b) = (Pid(7), Pid(8));
        s.set_pid(3, a);
        assert_eq!((s.row_of(a), s.pid(3)), (Some(3), Some(a)));
        // The same id on another row: the first lets it go.
        s.set_pid(5, a);
        assert_eq!((s.row_of(a), s.pid(3), s.pid(5)), (Some(5), None, Some(a)));
        // Another id on the row: the old one is forgotten.
        s.set_pid(5, b);
        assert_eq!((s.row_of(a), s.row_of(b)), (None, Some(5)));
        s.set_pid(5, Pid::NIL);
        assert_eq!((s.row_of(b), s.pid(5)), (None, None));
    }

    #[test]
    fn undo_groups_are_fresh_and_never_zero() {
        let mut s = Saved::default();
        let a = s.group();
        let b = s.group();
        assert!(a > 0 && b == a + 1);
    }
}
