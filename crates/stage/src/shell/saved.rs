use crate::host::Host;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use lince_scene::{
    Batch, BatchSink, Content, NewPlacement, Pid, Placement, PlacementValue, SceneOp, Summary,
    UndoGroup, WorldPos, ZAt,
};
use lince_wire::{ItemId, WindowId};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct BoxEdit {
    pub pid: Pid,
    pub workspace: Pid,
    pub row: Row,
    pub record: Option<u64>,
    pub start: [f64; 2],
    pub position: [f64; 2],
    pub resize: Option<([f32; 2], [f32; 2])>,
    pub pin: Option<(lince_scene::Pin, lince_scene::Pin)>,
    pub dynamic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutEdit {
    Boxes(Vec<BoxEdit>),
    Transfer {
        source: Vec<(Pid, Pid)>,
        movement: Box<super::moves::WorkspaceMove>,
    },
    Stack(Vec<(Pid, Pid, ZAt)>),
    Flags(
        Vec<(
            Pid,
            lince_scene::PlacementFlags,
            lince_scene::PlacementFlags,
        )>,
    ),
    Group {
        members: Vec<(Pid, Option<Pid>)>,
        group: Option<Pid>,
    },
    Pins(Vec<(Pid, Option<lince_scene::Pin>, Option<WorldPos>)>),
    Tiling(Pid, Box<lince_scene::Arrangement>),
    Remove(Vec<Pid>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gesture {
    pub serial: u64,
    pub edit: LayoutEdit,
}

type Submit = Box<dyn FnMut(Gesture) + Send>;
pub(crate) type Origin = (Row, [f64; 2], Option<[f32; 2]>);

#[derive(Clone, Copy)]
struct BoundPlacement {
    row: Row,
    position: [f64; 2],
    natural: [f32; 2],
}

pub(crate) struct Saved {
    sink: Option<Box<dyn BatchSink>>,
    submit: Option<Submit>,
    pending: HashMap<Pid, u64>,
    row_pids: Vec<Pid>,
    placements: HashMap<Pid, BoundPlacement>,
    drag: HashMap<Pid, BoundPlacement>,
    deferred: Vec<SceneOp>,
    ws_pids: Vec<Pid>,
    next_group: UndoGroup,
    pub pushed: u64,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saved")
            .field("sink", &self.sink.is_some())
            .field("pushed", &self.pushed)
            .finish_non_exhaustive()
    }
}

impl Default for Saved {
    fn default() -> Self {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Saved {
            sink: None,
            submit: None,
            pending: HashMap::new(),
            row_pids: Vec::new(),
            placements: HashMap::new(),
            drag: HashMap::new(),
            deferred: Vec::new(),
            ws_pids: Vec::new(),
            next_group: (ms << 16).max(1),
            pushed: 0,
        }
    }
}

impl Saved {
    pub fn pid(&self, row: Row) -> Option<Pid> {
        self.row_pids
            .get(row as usize)
            .copied()
            .filter(|p| !p.is_nil())
    }

    pub(crate) fn set_pid(
        &mut self,
        row: Row,
        pid: Pid,
        (position, natural): ([f64; 2], [f32; 2]),
    ) {
        let i = row as usize;
        if self.row_pids.len() <= i {
            self.row_pids.resize(i + 1, Pid::NIL);
        }
        let old = std::mem::replace(&mut self.row_pids[i], pid);
        if !old.is_nil() && self.row_of(old) == Some(row) {
            self.placements.remove(&old);
        }
        let binding = BoundPlacement {
            row,
            position,
            natural,
        };
        if !pid.is_nil()
            && let Some(other) = self.placements.insert(pid, binding)
            && let Some(p) = self.row_pids.get_mut(other.row as usize)
        {
            *p = Pid::NIL;
        }
    }

    pub(crate) fn remember(&mut self, pid: Pid, value: &PlacementValue) {
        let Some(p) = self.placements.get_mut(&pid) else {
            return;
        };
        match value {
            PlacementValue::Pos(pos) => {
                let [x, y, _] = pos.to_units();
                p.position = [x, y];
            }
            PlacementValue::Natural(size) => p.natural = *size,
            _ => {}
        }
    }

    pub(crate) fn row_of(&self, pid: Pid) -> Option<Row> {
        self.placements.get(&pid).map(|p| p.row)
    }

    pub(crate) fn ws_pid(&self, workspace: u8) -> Option<Pid> {
        self.ws_pids
            .get(workspace as usize)
            .copied()
            .filter(|p| !p.is_nil())
    }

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
        for op in &batch.ops {
            if let SceneOp::SetPlacement { pid, value } = op {
                self.remember(*pid, value);
            }
        }
        if let Some(s) = self.sink.as_mut() {
            s.push(batch);
            self.pushed += 1;
        }
    }
}

pub fn scene_colour(literal: u32) -> u32 {
    let [r, g, b, a] = literal.to_le_bytes();
    u32::from_be_bytes([r, g, b, a])
}

impl<H: Host> Stage<H> {
    pub fn set_gesture_sink(&mut self, submit: impl FnMut(Gesture) + Send + 'static) {
        self.saved.submit = Some(Box::new(submit));
    }

    pub(crate) fn awaits_layout(&self, row: Row) -> bool {
        self.saved
            .pid(row)
            .is_some_and(|p| self.saved.pending.contains_key(&p))
    }

    pub fn review_drop(
        &mut self,
        serial: u64,
        edit: &BoxEdit,
        review: lince_wire::dynamics::CrossingReview,
    ) -> Option<ItemId> {
        let row = edit.row;
        let record = edit.record?;
        if self.saved.pending.get(&edit.pid) != Some(&serial)
            || self.saved.row_of(edit.pid) != Some(row)
            || self.area_row_in_hand(row)
            || self.held_record(row) != Some(record)
            || self.wanted_box(row).0 != edit.position
        {
            return None;
        }
        let ContentRef::Native(item) = self.shell.placements.content[row as usize] else {
            return None;
        };
        self.review_held(row, record, review);
        Some(item)
    }

    pub fn resolve_gesture(&mut self, serial: u64, accepted: bool) {
        let mut rows = Vec::new();
        self.saved.pending.retain(|pid, pending| {
            if *pending > serial {
                return true;
            }
            rows.push(*pid);
            false
        });
        for pid in rows {
            if let Some(row) = self.saved.row_of(pid)
                && !self.area_row_in_hand(row)
            {
                self.finish_body(row, accepted);
                let ws = self.shell.placements.workspace[row as usize];
                self.shell.area_bodies.touch(ws);
            }
        }
    }

    fn submit_layout(&mut self, edit: LayoutEdit) {
        let serial = self.saved.group();
        if let LayoutEdit::Boxes(boxes) = &edit {
            for b in boxes {
                self.saved.pending.insert(b.pid, serial);
                if let Some(p) = self.saved.placements.get_mut(&b.pid) {
                    if b.pin.is_none() {
                        p.position = b.position;
                    }
                    if let Some((_, size)) = b.resize {
                        p.natural = size;
                    }
                }
            }
        }
        if let Some(submit) = self.saved.submit.as_mut() {
            submit(Gesture { serial, edit });
        }
    }

    pub fn set_batch_sink(&mut self, sink: Box<dyn BatchSink>) {
        self.saved.sink = Some(sink);
    }

    pub fn set_workspace_pid(&mut self, workspace: u8, pid: Pid) {
        let i = workspace as usize;
        if self.saved.ws_pids.len() <= i {
            self.saved.ws_pids.resize(i + 1, Pid::NIL);
        }
        self.saved.ws_pids[i] = pid;
    }

    pub fn workspace_of_pid(&self, pid: Pid) -> Option<u8> {
        self.saved.ws_of(pid)
    }

    pub fn set_item_pid(&mut self, item: ItemId, pid: Pid) {
        if let Some(row) = self.item_row(item) {
            let bounds = self.wanted_box(row);
            self.saved.set_pid(row, pid, bounds);
            self.shell
                .area_bodies
                .touch(self.shell.placements.workspace[row as usize]);
        }
    }

    pub fn set_window_pid(&mut self, window: WindowId, pid: Pid) {
        if let Some((_, centre, natural)) = self.window_placement(window) {
            self.set_saved_window(window, pid, centre, natural);
        }
    }

    pub fn set_saved_window(
        &mut self,
        window: WindowId,
        pid: Pid,
        centre: [f64; 2],
        natural: [f32; 2],
    ) {
        if let Some(row) = self.window_row(window) {
            self.saved.set_pid(row, pid, (centre, natural));
        }
    }

    pub fn saved_window_box(&self, window: WindowId) -> Option<([f64; 2], [f32; 2])> {
        let pid = self.saved.pid(self.window_row(window)?)?;
        let p = self.saved.placements.get(&pid)?;
        Some((p.position, p.natural))
    }

    pub fn remember_size(&mut self, item: ItemId, size: [f32; 2]) {
        if let Some(pid) = self.item_pid(item) {
            self.saved.remember(pid, &PlacementValue::Natural(size));
        }
    }

    pub fn item_pid(&self, item: ItemId) -> Option<Pid> {
        self.item_row(item).and_then(|row| self.saved.pid(row))
    }

    pub fn batches_pushed(&self) -> u64 {
        self.saved.pushed
    }

    pub(crate) fn pump_batches(&mut self) {
        if let Some(s) = self.saved.sink.as_mut() {
            s.pump();
        }
    }

    pub(crate) fn begin_placement_drag(&mut self, row: Row) {
        self.saved.drag.clear();
        for r in std::iter::once(row)
            .chain(self.seat.moving.iter().map(|c| c.0))
            .chain(self.seat.resizing.iter().map(|c| c.0))
        {
            if let Some(pid) = self.saved.pid(r) {
                self.saved.drag.insert(pid, self.saved.placements[&pid]);
            }
        }
    }

    pub(crate) fn finish_placement_drag(&mut self, rows: &[Origin]) {
        let drag = std::mem::take(&mut self.saved.drag);
        self.save_placements(rows, &drag);
        self.replay_after_drag();
    }

    pub(crate) fn defer_geometry(&mut self, pid: Pid, value: &PlacementValue) {
        let queued = &mut self.saved.deferred;
        if let Some(SceneOp::SetPlacement {
            value: previous, ..
        }) = queued.iter_mut().find(|op| {
            matches!(op, SceneOp::SetPlacement {pid: other, value: old}
                if *other == pid && std::mem::discriminant(old) == std::mem::discriminant(value))
        }) {
            previous.clone_from(value);
        } else {
            queued.push(SceneOp::SetPlacement {
                pid,
                value: value.clone(),
            });
        }
    }

    pub(crate) fn replay_after_drag(&mut self) {
        self.saved.drag.clear();
        if !self.saved.deferred.is_empty() {
            let deferred = std::mem::take(&mut self.saved.deferred);
            self.replay(&deferred);
        }
    }

    pub(crate) fn placements_changed_by_user(&mut self, rows: &[Origin]) {
        self.save_placements(rows, &HashMap::new());
    }

    fn save_placements(&mut self, rows: &[Origin], drag: &HashMap<Pid, BoundPlacement>) {
        let mut ops = Vec::new();
        let mut boxes = Vec::new();
        for &(row, _, size) in rows {
            let size = self.constrain_control(row, size);
            let ws = self.shell.placements.workspace[row as usize];
            if self.saved.submit.is_some()
                && let Some(pid) = self.saved.pid(row)
                && let Some(workspace) = self.saved.ws_pid(self.screen_canvas(ws).unwrap_or(ws))
            {
                let (position, natural) = self.wanted_box(row);
                let origin = *drag
                    .get(&pid)
                    .unwrap_or_else(|| &self.saved.placements[&pid]);
                let pin = self.row_pin(row).and_then(|from| {
                    let pin = |p: lince_wire::screen::ScreenPin| lince_scene::Pin {
                        anchor: p.anchor,
                        offset: p.offset,
                        scale: p.scale,
                    };
                    self.pinned_moved(row).map(|to| (pin(from), pin(to)))
                });
                let record = self.held_record(row);
                let dynamic = self.is_graph_body(row);
                let stored = |[x, y]: [f64; 2]| WorldPos::from_units([x, y, 0.]);
                if record.is_some()
                    || dynamic
                    || pin.map_or_else(
                        || stored(origin.position) != stored(position),
                        |(from, to)| from != to,
                    )
                    || size.is_some() && origin.natural != natural
                {
                    boxes.push(BoxEdit {
                        pid,
                        workspace,
                        row,
                        record,
                        dynamic,
                        start: origin.position,
                        position,
                        resize: size.map(|_| (origin.natural, natural)),
                        pin,
                    });
                }
            } else {
                self.change_ops(row, size.is_some(), &mut ops);
            }
            self.scratch_moved(row);
            self.card_dropped(row);
        }
        if !boxes.is_empty() {
            self.submit_layout(LayoutEdit::Boxes(boxes));
        }
        self.save_action(ops);
        self.area_bodies_dropped(rows);
    }

    pub(crate) fn save_groups(
        &mut self,
        add: Option<Pid>,
        members: &[(Row, Option<Pid>)],
        ended: &[Pid],
    ) {
        if self.saved.submit.is_some() {
            let members: Vec<_> = members
                .iter()
                .filter_map(|&(row, prior)| Some((self.saved.pid(row)?, prior)))
                .collect();
            if !members.is_empty() {
                self.submit_layout(LayoutEdit::Group {
                    members,
                    group: add,
                });
            }
            return;
        }
        let mut ops = Vec::new();
        if let Some(pid) = add {
            ops.push(SceneOp::AddGroup {
                group: Box::new(lince_scene::Group {
                    pid,
                    parent: None,
                    name: None,
                    orientation: None,
                }),
                settings: Vec::new(),
            });
        }
        for &(row, _) in members {
            if let Some(pid) = self.saved.pid(row) {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Group(add),
                });
            }
        }
        for &g in ended {
            if Some(g) != add {
                ops.push(SceneOp::RemoveGroup(g));
            }
        }
        if ops
            .iter()
            .any(|op| matches!(op, SceneOp::SetPlacement { .. }))
            || ops.iter().any(|op| matches!(op, SceneOp::RemoveGroup(_)))
        {
            self.save_action(ops);
        }
    }

    pub fn submit_workspace_move(&mut self, m: &super::moves::WorkspaceMove) -> bool {
        use super::moves::Moved;
        if self.saved.submit.is_none() || !m.placements.iter().any(|p| p.pid.is_some()) {
            return false;
        }
        if m.to_pid.is_none() || self.saved.ws_pid(m.to) != m.to_pid || !self.portal_move_current(m)
        {
            self.refuse_command(m.command, "The destination workspace changed.");
            return true;
        }
        let mut source = Vec::new();
        for p in &m.placements {
            let Some(pid) = p.pid else { continue };
            let row = match p.what {
                Moved::Item(item) => self.item_row(item),
                Moved::Window(window) => self.window_row(window),
            };
            let Some(from) = row
                .filter(|&r| self.saved.pid(r) == Some(pid))
                .and_then(|r| self.saved.ws_pid(self.row_workspace(r)))
            else {
                self.refuse_command(m.command, "A moving placement is no longer available.");
                return true;
            };
            source.push((pid, from));
        }
        self.submit_layout(LayoutEdit::Transfer {
            source,
            movement: Box::new(m.clone()),
        });
        true
    }

    pub(crate) fn save_layout_flags(&mut self, flags: Vec<(Pid, u32, u32)>) {
        use lince_scene::PlacementFlags;
        if flags.is_empty() {
            return;
        }
        if self.saved.submit.is_some()
            && flags
                .iter()
                .all(|(_, old, new)| (old ^ new) & PlacementFlags::CAPTURE_OK == 0)
        {
            self.submit_layout(LayoutEdit::Flags(
                flags
                    .into_iter()
                    .map(|(pid, old, new)| (pid, PlacementFlags(old), PlacementFlags(new)))
                    .collect(),
            ));
            return;
        }
        self.save_action(
            flags
                .into_iter()
                .map(|(pid, _, new)| SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Flags(PlacementFlags(new)),
                })
                .collect(),
        );
    }

    pub(crate) fn save_action(&mut self, mut ops: Vec<SceneOp>) {
        if self.saved.submit.is_some() && !ops.is_empty() {
            if ops.iter().all(|op| matches!(op, SceneOp::Stack { .. })) {
                self.submit_layout(LayoutEdit::Stack(
                    ops.into_iter()
                        .filter_map(|op| match op {
                            SceneOp::Stack { pid, workspace, at } => Some((pid, workspace, at)),
                            _ => None,
                        })
                        .collect(),
                ));
                return;
            }
            if matches!(
                ops.as_slice(),
                [SceneOp::SetWorkspace {
                    value: lince_scene::WorkspaceValue::Arrangement(_),
                    ..
                }]
            ) && let Some(SceneOp::SetWorkspace {
                pid,
                value: lince_scene::WorkspaceValue::Arrangement(layout),
            }) = ops.pop()
            {
                self.submit_layout(LayoutEdit::Tiling(pid, layout));
                return;
            }
            if ops
                .iter()
                .all(|op| matches!(op, SceneOp::RemovePlacement(_)))
            {
                let ids = ops
                    .into_iter()
                    .filter_map(|op| match op {
                        SceneOp::RemovePlacement(pid) => Some(pid),
                        _ => None,
                    })
                    .collect();
                self.submit_layout(LayoutEdit::Remove(ids));
                return;
            }
            if matches!(
                ops.first(),
                Some(SceneOp::SetPlacement {
                    value: PlacementValue::Pin(_),
                    ..
                })
            ) {
                let mut pins = Vec::new();
                for op in &ops {
                    match *op {
                        SceneOp::SetPlacement {
                            pid,
                            value: PlacementValue::Pin(pin),
                        } => pins.push((pid, pin, None)),
                        SceneOp::SetPlacement {
                            pid,
                            value: PlacementValue::Pos(pos),
                        } if pins.last().is_some_and(|(id, ..)| *id == pid) => {
                            if let Some(last) = pins.last_mut() {
                                last.2 = Some(pos);
                            }
                        }
                        _ => {
                            pins.clear();
                            break;
                        }
                    }
                }
                if !pins.is_empty() {
                    self.submit_layout(LayoutEdit::Pins(pins));
                    return;
                }
            }
        }
        if !ops.is_empty() {
            let group = self.saved.group();
            self.saved.push(Batch { group, ops });
        }
    }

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

    pub(crate) fn save_unattended(&mut self, ops: Vec<SceneOp>) {
        if !ops.is_empty() {
            self.saved.push(Batch { group: 0, ops });
        }
    }

    pub(crate) fn forget_pid(&mut self, row: Row) -> Option<Pid> {
        let pid = self.saved.pid(row)?;
        if self.saved.pending.remove(&pid).is_some() {
            self.finish_body(row, false);
        }
        self.saved.set_pid(row, Pid::NIL, Default::default());
        Some(pid)
    }

    fn change_ops(&mut self, row: Row, resized: bool, ops: &mut Vec<SceneOp>) {
        if self.tiled_member(row) {
            return;
        }
        if self
            .shell
            .placements
            .workspace
            .get(row as usize)
            .is_some_and(|&w| self.is_screen_workspace(w))
        {
            let before = self.row_pin(row);
            let pin = self.pinned_moved(row);
            let Some(pid) = self.saved.pid(row) else {
                return;
            };
            if resized {
                let natural = self.wanted_size(row);
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Natural(natural),
                });
            }
            if let Some(p) = pin.filter(|&p| Some(p) != before) {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Pin(Some(lince_scene::Pin {
                        anchor: p.anchor,
                        offset: p.offset,
                        scale: p.scale,
                    })),
                });
            }
            return;
        }
        let pl = &self.shell.placements;
        let Some(pose) = pl.resolved.get(row as usize) else {
            return;
        };
        let (centre, natural) = self.wanted_box(row);
        let pos = WorldPos::from_units([centre[0], centre[1], pose.pos[2]]);
        if let Some(pid) = self.saved.pid(row) {
            if resized {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Natural(natural),
                });
            }
            ops.push(SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Pos(pos),
            });
            return;
        }
        let ContentRef::Native(item) = pl.content[row as usize] else {
            return;
        };
        if self.is_graph_body(row) || self.is_anchored_card(row) {
            return;
        }
        let orientation = pose.is_rotated().then_some(pose.rot);
        let Some(card) = self.cards.make_member(item) else {
            return;
        };
        let workspace = pl.workspace[row as usize];
        let (Some(owner), Some(ws)) = (
            self.item_row(card.owner).and_then(|r| self.saved.pid(r)),
            self.saved.ws_pid(workspace),
        ) else {
            return;
        };
        let pid = Pid::generate();
        let mut placement = Placement::new(
            pid,
            ws,
            Content::Member {
                owner,
                key: card.key,
                record: "".into(),
            },
            pos,
            natural,
        );
        placement.orientation = orientation;
        placement.summary = Summary {
            title: card.title,
            colour: scene_colour(card.colour),
            ..Summary::default()
        };
        let at = self.saved_below(row).map_or(ZAt::Bottom, ZAt::Above);
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement,
            at,
            area: None,
            settings: Vec::new(),
        })));
        self.saved.set_pid(row, pid, (centre, natural));
    }

    fn saved_below(&self, row: Row) -> Option<Pid> {
        let pl = &self.shell.placements;
        let ws = self
            .shell
            .workspaces
            .get(pl.workspace[row as usize] as usize)?;
        let rank = pl.z_rank[row as usize] as usize;
        ws.z_list
            .get(..rank)?
            .iter()
            .rev()
            .find_map(|&r| self.saved.pid(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::{
        harness::{NullStageConfig, spawn_null},
        shell::{
            placements::{Authority, Pose},
            view::{Lod, VisRow},
        },
        stage::input::PointerCtl,
    };

    #[cfg(target_os = "linux")]
    fn edit<H: Host>(
        s: &mut Stage<H>,
        ws: u8,
        view: u32,
        row: Row,
    ) -> std::sync::mpsc::Receiver<Vec<BoxEdit>> {
        s.set_workspace_pid(ws, Pid(1));
        s.set_edit_mode(true);
        s.set_camera(view, [0.; 2], 0.58);
        s.held_back_flipped(0, u64::MAX);
        s.shell.views[view as usize].visible.push(VisRow {
            row,
            lod: Lod::Live,
            occluded: false,
        });
        let (send, receive) = std::sync::mpsc::channel();
        s.set_gesture_sink(move |g| {
            if let LayoutEdit::Boxes(items) = g.edit {
                send.send(items).unwrap();
            }
        });
        receive
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_late_layout_restore_does_not_move_a_window_being_dragged() {
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let app = s
                .map_window(ws, Pose::flat(0., 0.), [400., 200.], &[])
                .unwrap();
            s.set_saved_window(app, Pid(2), [0.; 2], [400., 200.]);
            let row = s.window_row(app).unwrap();
            let edits = edit(s, ws, view, row);
            let button = lince_wire::button::LEFT;
            s.pointer(0, [400., 240.], PointerCtl::Press { button }, 1);
            s.pointer(0, [458., 240.], PointerCtl::Motion, 2);
            let at = s.wanted_box(row);
            assert_ne!(at.0, [0., 0.]);
            s.replay(&[SceneOp::SetPlacement {
                pid: Pid(2),
                value: PlacementValue::Pos(WorldPos::from_units([0.; 3])),
            }]);
            assert_eq!(s.wanted_box(row), at);
            s.pointer(0, [458., 240.], PointerCtl::Release { button }, 3);
            assert_eq!(edits.try_recv().unwrap()[0].position, at.0);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_zoomed_resize_measures_the_live_window_but_checks_the_saved_placement() {
        let mut cfg = NullStageConfig::default();
        cfg.outputs[0].width = 1920;
        cfg.outputs[0].height = 1080;
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let app = s
                .map_window(ws, Pose::flat(0., 0.), [1434., 907.], &[])
                .unwrap();
            s.set_saved_window(app, Pid(2), [0.; 2], [900., 600.]);
            let row = s.window_row(app).unwrap();
            let edits = edit(s, ws, view, row);
            let [x, y] = s.world_to_device(view, [717., 453.5]);
            let button = lince_wire::button::LEFT;
            s.pointer(0, [x - 2., y - 2.], PointerCtl::Press { button }, 1);
            let end = [x - 60., y - 31.];
            s.pointer(0, end, PointerCtl::Motion, 2);
            s.pointer(0, end, PointerCtl::Release { button }, 3);
            let first = edits.try_recv().unwrap();
            assert_eq!(first[0].resize, Some(([900., 600.], [1334., 857.])));
            assert_eq!(first[0].position, [-50., -25.]);
            s.pointer(0, [960., 540.], PointerCtl::Press { button }, 4);
            s.pointer(0, [902., 540.], PointerCtl::Motion, 5);
            s.pointer(0, [902., 540.], PointerCtl::Release { button }, 6);
            let next = edits.try_recv().unwrap();
            assert_eq!(next[0].start, first[0].position);
            assert_eq!(next[0].resize, None);
            assert_eq!(
                s.saved_window_box(app),
                Some((next[0].position, [1334., 857.]))
            );
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_group_resize_keeps_each_saved_origin_when_a_companion_changes_mid_drag() {
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let [area, sand] = [Pid(2), Pid(3)].map(|pid| {
                let item = s
                    .add_item(
                        ws,
                        Pose::flat(0., 0.),
                        [200., 100., 0.],
                        0,
                        Authority::Authored,
                    )
                    .unwrap();
                s.set_item_pid(item, pid);
                s.restore_item_group(item, Pid(4));
                s.item_row(item).unwrap()
            });
            s.resize_row(area, [320., 160.], [40., 20.]);
            let edits = edit(s, ws, view, sand);
            let button = lince_wire::button::LEFT;
            s.pointer(0, [514., 296.], PointerCtl::Press { button }, 1);
            assert_eq!(s.seat.resizing.len(), 1);
            s.replay(&[SceneOp::SetPlacement {
                pid: Pid(2),
                value: PlacementValue::Pos(WorldPos::from_units([25., 10., 0.])),
            }]);
            s.pointer(0, [456., 267.], PointerCtl::Motion, 2);
            s.pointer(0, [456., 267.], PointerCtl::Release { button }, 3);
            let boxes = edits.try_recv().unwrap();
            assert_eq!(boxes.len(), 2);
            assert_eq!(boxes[0].resize, Some(([400., 200.], [300., 150.])));
            assert_eq!(boxes[1].row, area);
            assert_eq!(boxes[1].start, [0., 0.]);
            assert_eq!(boxes[1].resize, Some(([400., 200.], [240., 120.])));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn colours_are_rewritten_from_the_wire_literal_to_the_scenes_order() {
        assert_eq!(
            scene_colour(lince_wire::premul_rgba8(0x10, 0x20, 0x30, 0xFF)),
            0x1020_30FF
        );
    }

    #[test]
    fn one_persistent_id_names_one_row() {
        let mut s = Saved::default();
        let (a, b) = (Pid(7), Pid(8));
        s.set_pid(3, a, Default::default());
        assert_eq!((s.row_of(a), s.pid(3)), (Some(3), Some(a)));
        s.set_pid(5, a, Default::default());
        assert_eq!((s.row_of(a), s.pid(3), s.pid(5)), (Some(5), None, Some(a)));
        s.set_pid(5, b, Default::default());
        assert_eq!((s.row_of(a), s.row_of(b)), (None, Some(5)));
        s.set_pid(5, Pid::NIL, Default::default());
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
