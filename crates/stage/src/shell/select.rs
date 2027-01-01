use crate::host::Host;
use crate::input::bindings::CHORD_MODS;
use crate::input::gesture::{Gesture, Mode};
use crate::input::keyboard::KEY_ESCAPE;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use lince_scene::Pid;
use lince_wire::screen::{CameraOp, ZOOM_STEP, command};
use lince_wire::{GroupId, ItemId, Keysym, Mods, UiEvent, WindowId, button};
use std::collections::HashMap;

fn focused_close(target: Target) -> UiEvent {
    match target {
        Target::Program(window) => UiEvent::DeleteRequest {
            items: Vec::new(),
            windows: vec![window],
        },
        Target::Native(_) | Target::None => UiEvent::CommandRefused {
            command: command::CLOSE_FOCUSED_WINDOW,
            reason: "Focus a program window to close it.".into(),
        },
    }
}

pub const CLICK_PX: f64 = 4.0;

pub const OUTLINE_COLOUR: u32 = 0xFFF1_6663;

#[derive(Debug, Default)]
pub struct Selection {
    rows: Vec<Row>,
    bits: Vec<u64>,
}

impl Selection {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn contains(&self, row: Row) -> bool {
        self.bits
            .get((row >> 6) as usize)
            .is_some_and(|w| w & (1u64 << (row & 63)) != 0)
    }

    pub fn set(&mut self, rows: &[Row]) -> bool {
        if rows == self.rows {
            return false;
        }
        let mut new = Vec::with_capacity(rows.len());
        for &r in &self.rows {
            if let Some(w) = self.bits.get_mut((r >> 6) as usize) {
                *w &= !(1u64 << (r & 63));
            }
        }
        for &r in rows {
            if self.contains(r) {
                continue;
            }
            new.push(r);
            let w = (r >> 6) as usize;
            if self.bits.len() <= w {
                self.bits.resize(w + 1, 0);
            }
            self.bits[w] |= 1u64 << (r & 63);
        }
        if self.rows == new {
            return false;
        }
        self.rows = new;
        true
    }

    pub fn remove(&mut self, row: Row) -> bool {
        if !self.contains(row) {
            return false;
        }
        self.rows.retain(|&r| r != row);
        if let Some(w) = self.bits.get_mut((row >> 6) as usize) {
            *w &= !(1u64 << (row & 63));
        }
        true
    }
}

#[derive(Debug, Default)]
pub(crate) struct Groups {
    of: HashMap<Row, GroupId>,
    members: HashMap<GroupId, Vec<Row>>,
    pids: HashMap<GroupId, Pid>,
    next: GroupId,
}

impl Groups {
    pub(crate) fn of(&self, row: Row) -> Option<GroupId> {
        self.of.get(&row).copied()
    }

    pub(crate) fn members(&self, g: GroupId) -> &[Row] {
        self.members.get(&g).map_or(&[], |m| m.as_slice())
    }

    pub(crate) fn expand(&self, rows: &[Row], include: impl Fn(Row) -> bool) -> Vec<Row> {
        let mut out = Vec::with_capacity(rows.len());
        let mut seen = std::collections::HashSet::with_capacity(rows.len());
        for &r in rows {
            if !seen.insert(r) {
                continue;
            }
            out.push(r);
            if let Some(g) = self.of(r) {
                for &m in self.members(g) {
                    if include(m) && seen.insert(m) {
                        out.push(m);
                    }
                }
            }
        }
        out
    }

    pub(crate) fn pid(&self, g: GroupId) -> Option<Pid> {
        self.pids.get(&g).copied()
    }

    pub(crate) fn make(&mut self, rows: &[Row], pid: Option<Pid>) -> GroupId {
        self.next += 1;
        let g = self.next;
        let mut members = Vec::with_capacity(rows.len());
        for &r in rows {
            if !members.contains(&r) {
                self.leave(r);
                self.of.insert(r, g);
                members.push(r);
            }
        }
        self.members.insert(g, members);
        if let Some(p) = pid {
            self.pids.insert(g, p);
        }
        g
    }

    pub(crate) fn with_pid(&self, pid: Pid) -> Option<GroupId> {
        self.pids.iter().find(|&(_, &p)| p == pid).map(|(&g, _)| g)
    }

    pub(crate) fn join(&mut self, row: Row, g: GroupId) {
        if self.of(row) == Some(g) || !self.members.contains_key(&g) {
            return;
        }
        self.leave(row);
        self.of.insert(row, g);
        if let Some(m) = self.members.get_mut(&g) {
            m.push(row);
        }
    }

    pub(crate) fn leave(&mut self, row: Row) -> Option<GroupId> {
        let g = self.of.remove(&row)?;
        if let Some(m) = self.members.get_mut(&g) {
            m.retain(|&r| r != row);
            if m.is_empty() {
                self.members.remove(&g);
                self.pids.remove(&g);
            }
        }
        Some(g)
    }
}

pub(crate) fn group_refusal(
    workspaces: &[u8],
    pinned: impl Fn(u8) -> bool,
) -> Option<&'static str> {
    if workspaces.len() < 2 {
        return Some("Select at least two items to group them.");
    }
    if workspaces.iter().any(|&w| w != workspaces[0]) {
        return Some("Only items in the same workspace can be grouped.");
    }
    if pinned(workspaces[0]) {
        return Some("Items pinned to the screen cannot be grouped.");
    }
    None
}

impl<H: Host> Stage<H> {
    pub fn selection(&self) -> Vec<ItemId> {
        let pl = &self.shell.placements;
        self.seat
            .selection
            .rows()
            .iter()
            .filter(|&&r| (r as usize) < pl.flags.len() && !pl.hidden(r))
            .filter_map(|&r| match pl.content[r as usize] {
                ContentRef::Native(item) => Some(item),
                _ => None,
            })
            .collect()
    }

    pub fn selected_windows(&self) -> Vec<WindowId> {
        let pl = &self.shell.placements;
        self.seat
            .selection
            .rows()
            .iter()
            .filter(|&&r| (r as usize) < pl.flags.len() && !pl.hidden(r))
            .filter_map(|&r| match pl.content[r as usize] {
                ContentRef::Window(w) => Some(w),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn select_rows(&mut self, rows: &[Row]) {
        if !rows.is_empty() {
            self.set_focus(Target::None, false);
        }
        let rows = self.with_groups(rows);
        if self.set_selected(&rows) {
            self.selection_changed();
        }
    }

    pub(crate) fn clear_selection(&mut self) {
        if self.set_selected(&[]) {
            self.selection_changed();
        }
    }

    pub(crate) fn unselect_row(&mut self, row: Row) {
        if self.seat.selection.contains(row) {
            let old = self.seat.selection.rows().to_vec();
            self.seat.selection.remove(row);
            self.outlines_changed(&old);
            self.selection_changed();
        }
    }

    pub(crate) fn set_selected(&mut self, rows: &[Row]) -> bool {
        let old = self.seat.selection.rows().to_vec();
        let selectable;
        let flags = &self.shell.placements.flags;
        let protected = |row: &Row| {
            self.workspace_control_locked(*row)
                || flags.get(*row as usize).is_some_and(|flags| {
                    flags & crate::shell::placements::pl_flags::PRESENTATION != 0
                })
        };
        let rows = if rows.iter().any(protected) {
            selectable = rows
                .iter()
                .copied()
                .filter(|row| !protected(row))
                .collect::<Vec<_>>();
            selectable.as_slice()
        } else {
            rows
        };
        if !self.seat.selection.set(rows) {
            return false;
        }
        self.outlines_changed(&old);
        true
    }

    fn outlines_changed(&mut self, old: &[Row]) {
        let mut changed: Vec<Row> = old
            .iter()
            .copied()
            .filter(|&r| !self.seat.selection.contains(r))
            .collect();
        changed.extend(
            self.seat
                .selection
                .rows()
                .iter()
                .copied()
                .filter(|r| !old.contains(r)),
        );
        let mut spaces: Vec<u8> = Vec::new();
        for &row in &changed {
            let Some(&ws) = self.shell.placements.workspace.get(row as usize) else {
                continue;
            };
            if !spaces.contains(&ws) {
                spaces.push(ws);
            }
            let h = self.shell.placements.half_ext[row as usize];
            self.damage_row(
                row,
                &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
            );
        }
        for ws in spaces {
            let pl = &self.shell.placements;
            let rows: Vec<Row> = self
                .seat
                .selection
                .rows()
                .iter()
                .copied()
                .filter(|&r| pl.workspace.get(r as usize) == Some(&ws))
                .collect();
            if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
                w.marks_src.outlines = rows;
                w.marks.dirty = true;
            }
        }
    }

    pub(crate) fn selected_resized(&mut self, row: Row) {
        let selected = self.seat.selection.contains(row);
        if let Some(&ws) = self.shell.placements.workspace.get(row as usize)
            && let Some(w) = self.shell.workspaces.get_mut(ws as usize)
        {
            w.proxies.dirty = true;
            if selected {
                w.marks.dirty = true;
            }
        }
    }

    pub(crate) fn set_live_rect(&mut self, view: u32, rect: Option<[f64; 4]>) {
        let Some(ws) = self.shell.views.get(view as usize).map(|v| v.workspace) else {
            return;
        };
        let Some(w) = self.shell.workspaces.get_mut(ws as usize) else {
            return;
        };
        let was = std::mem::replace(&mut w.marks_src.rect, rect);
        if was == rect {
            return;
        }
        w.marks.dirty = true;
        for r in [was, rect].into_iter().flatten() {
            self.damage_world_border(ws, r);
        }
    }

    pub(crate) fn selection_changed(&mut self) {
        let (items, windows) = (self.selection(), self.selected_windows());
        let workspace = items.first().and_then(|&item| self.item_row(item))
            .or_else(|| windows.first().and_then(|&window| self.window_row(window)))
            .map(|row| self.row_workspace(row));
        self.send_ui(UiEvent::Selection { items, windows, workspace });
        self.area_watch_follow();
    }

    pub(crate) fn delete_selection(&mut self) {
        let (mut items, windows) = (self.selection(), self.selected_windows());
        items.retain(|&item| {
            self.item_row(item)
                .is_some_and(|row| !self.workspace_control(row))
        });
        if !items.is_empty() || !windows.is_empty() {
            if windows.is_empty() {
                self.set_focus(Target::None, false);
            }
            self.send_ui(UiEvent::DeleteRequest { items, windows });
        }
    }

    pub(crate) fn run_command(&mut self, cmd: u32) -> bool {
        if matches!(cmd, command::GROUP | command::UNGROUP)
            && let [row] = *self.seat.selection.rows()
            && self.toolbar_item(row)
            && !self.workspace_control_locked(row)
            && let ContentRef::Native(item) = self.shell.placements.content[row as usize]
        {
            let seq = self.next_input_seq();
            self.send_ui(UiEvent::Command {
                seq,
                command: cmd,
                item: Some(item),
            });
            return true;
        }
        match cmd {
            command::RECORD_QUANTITY..=command::RECORD_REDO => self.record_command(cmd),
            command::DELETE_SELECTION => self.delete_selection(),
            command::CLOSE_FOCUSED_WINDOW => self.send_ui(focused_close(self.seat.router.focus())),
            command::GROUP => self.group_selection(),
            command::UNGROUP => self.ungroup_selection(),
            command::DETACH => self.detach_selected(),
            command::UNDO => self.ask_undo(false),
            command::REDO => self.ask_undo(true),
            command::POINTER_MOVE | command::POINTER_RESIZE => {}
            command::FOCUS_TOGGLE => self.focus_toggle(),
            command::ZOOM_IN => self.camera_op(self.active_output(), CameraOp::Zoom(ZOOM_STEP)),
            command::ZOOM_OUT => {
                self.camera_op(self.active_output(), CameraOp::Zoom(1.0 / ZOOM_STEP))
            }
            _ => {
                return self.move_command(cmd)
                    || self.workspace_command(cmd)
                    || self.tiling_command(cmd)
                    || self.stacking_command(cmd)
                    || self.monitor_command(cmd)
                    || self.tab_gather_command(cmd)
                    || self.placing_command(cmd);
            }
        }
        true
    }

    pub(crate) fn with_groups(&self, rows: &[Row]) -> Vec<Row> {
        let pl = &self.shell.placements;
        self.shell
            .groups
            .expand(rows, |m| (m as usize) < pl.flags.len() && !pl.hidden(m))
    }

    fn group_selection(&mut self) {
        let rows = self.with_groups(self.seat.selection.rows());
        let spaces: Vec<u8> = rows
            .iter()
            .filter_map(|&r| self.shell.placements.workspace.get(r as usize).copied())
            .collect();
        if let Some(reason) = group_refusal(&spaces, |w| self.is_screen_workspace(w)) {
            self.send_ui(UiEvent::CommandRefused {
                command: command::GROUP,
                reason: reason.into(),
            });
            return;
        }
        let mut ended: Vec<Pid> = Vec::new();
        for &r in &rows {
            if let Some(p) = self
                .shell
                .groups
                .of(r)
                .and_then(|g| self.shell.groups.pid(g))
                && !ended.contains(&p)
            {
                ended.push(p);
            }
        }
        let pid = rows
            .iter()
            .any(|&r| self.saved.pid(r).is_some())
            .then(Pid::generate);
        let members: Vec<_> = rows
            .iter()
            .map(|&r| {
                let prior = self
                    .shell
                    .groups
                    .of(r)
                    .and_then(|g| self.shell.groups.pid(g));
                (r, prior)
            })
            .collect();
        let g = self.shell.groups.make(&rows, pid);
        for &r in &rows {
            self.set_body_group(r, Some(g));
        }
        self.save_groups(pid, &members, &ended);
        self.select_rows(&rows);
    }

    fn ungroup_selection(&mut self) {
        let mut groups: Vec<GroupId> = Vec::new();
        for &r in self.seat.selection.rows() {
            if let Some(g) = self.shell.groups.of(r)
                && !groups.contains(&g)
            {
                groups.push(g);
            }
        }
        let (mut members, mut ended) = (Vec::new(), Vec::new());
        for g in groups {
            let prior = self.shell.groups.pid(g);
            ended.extend(prior);
            for r in self.shell.groups.members(g).to_vec() {
                self.shell.groups.leave(r);
                self.set_body_group(r, None);
                members.push((r, prior));
            }
        }
        self.save_groups(None, &members, &ended);
    }

    fn detach_selected(&mut self) {
        let Some(row) = self
            .seat
            .selection
            .rows()
            .iter()
            .copied()
            .find(|&r| self.shell.groups.of(r).is_some())
        else {
            return;
        };
        let Some(g) = self.shell.groups.of(row) else {
            return;
        };
        let pid = self.shell.groups.pid(g);
        let mut members = vec![(row, pid)];
        self.shell.groups.leave(row);
        self.set_body_group(row, None);
        let mut ended = Vec::new();
        if let [last] = *self.shell.groups.members(g) {
            self.shell.groups.leave(last);
            self.set_body_group(last, None);
            members.push((last, pid));
            ended.extend(pid);
        }
        self.save_groups(None, &members, &ended);
        self.select_rows(&[row]);
    }

    pub fn group_rows(&mut self, rows: &[Row], pid: Option<Pid>) {
        let rows: Vec<Row> = rows
            .iter()
            .copied()
            .filter(|&r| (r as usize) < self.shell.placements.flags.len())
            .collect();
        if rows.is_empty() {
            return;
        }
        let g = self.shell.groups.make(&rows, pid);
        for &r in &rows {
            self.set_body_group(r, Some(g));
        }
    }

    pub fn set_binding(&mut self, mods: Mods, keysym: Keysym, cmd: Option<u32>) {
        self.seat
            .bindings
            .bind(crate::input::bindings::Chord::new(mods, keysym), cmd);
    }

    pub fn set_repeating_commands(&mut self, commands: &[u32]) {
        self.seat.bindings.set_repeating(commands);
    }

    pub fn set_global_commands(&mut self, commands: &[u32]) {
        self.seat.bindings.set_global(commands);
    }

    #[cfg(test)]
    pub(crate) fn bound_key(&mut self, keysym: Keysym, pressed: bool, mods: Mods) -> bool {
        self.bound_key_at(keysym, pressed, false, mods, crate::time::now_ns())
    }

    pub(crate) fn bound_key_at(&mut self, keysym: Keysym, pressed: bool, repeat: bool, mods: Mods, time: u64) -> bool {
        if self.record_key(keysym, pressed, mods) {
            return true;
        }
        if pressed && keysym == KEY_ESCAPE && self.cancel_screenshot() {
            return true;
        }
        self.seat.bindings.held_cancel();
        if !pressed && self.camera_key_released(keysym) {
            return true;
        }
        if self.switcher_key(keysym, pressed, mods) == Some(true) {
            return true;
        }
        if keysym == KEY_ESCAPE && self.seat.select_before.is_some() {
            if pressed {
                self.cancel_live_rect();
            }
            return true;
        }
        if self.key_owner().is_some() || self.seat.program_drag {
            return false;
        }
        let focus = self.seat.router.focus();
        let mods = if matches!(mods.0, Mods::SHIFT | Mods::CTRL)
            && self.seat.bindings.command(mods, keysym).is_none()
            && self.seat.bindings.command(Mods(0), keysym).and_then(command::camera_bit).is_some()
        { Mods(0) } else { mods };
        if self
            .seat
            .bindings
            .command(mods, keysym)
            .is_some_and(|cmd| (command::RECORD_QUANTITY..=command::RECORD_CUT).contains(&cmd))
        {
            return false;
        }
        if focus != Target::None
            && !crate::input::bindings::desktop_chord(mods, keysym)
            && !self.camera_key_passes(focus, mods, keysym)
            && !(matches!(focus,Target::Native(item) if self.cards.is_card(item))
                && self.seat.ime.is_none()
                && !self.seat.selection.is_empty()
                && (keysym == KEY_ESCAPE
                    || self.seat.bindings.command(mods, keysym) == Some(command::DELETE_SELECTION)))
            && !(matches!(focus, Target::Native(_)) && self.seat.bindings.global(mods, keysym))
        {
            return false;
        }
        if keysym == KEY_ESCAPE && mods.0 & CHORD_MODS == 0 {
            if self.seat.selection.is_empty() {
                return false;
            }
            if pressed {
                self.clear_selection();
            }
            return true;
        }
        let Some(cmd) = self.seat.bindings.command(mods, keysym) else {
            return false;
        };
        if let Some(bit) = lince_wire::screen::command::camera_bit(cmd) {
            return pressed && self.camera_key_pressed(keysym, bit, time, repeat);
        }
        if pressed {
            if self.screenshot_key(cmd) {
                return true;
            }
            self.shell.recent.chord = mods.0;
            let ran = self.run_command(cmd);
            self.shell.recent.chord = 0;
            if !ran {
                let seq = self.next_input_seq();
                self.send_ui(UiEvent::Command {
                    seq,
                    item: None,
                    command: cmd,
                });
                let repeat = self.seat.keyboard.repeat;
                self.seat.bindings.held_pressed(
                    cmd,
                    crate::time::now_ns(),
                    repeat.delay_ms,
                    repeat.rate_hz,
                );
            }
        }
        true
    }

    fn camera_key_passes(&self, focus: Target, mods: Mods, keysym: Keysym) -> bool {
        let Target::Native(item) = focus else {
            return false;
        };
        if self.seat.ime.as_ref().is_some_and(|s| s.item == item) {
            return false;
        }
        self.seat
            .bindings
            .command(mods, keysym)
            .and_then(command::camera_bit)
            .is_some()
    }

    pub(crate) fn press_selection(
        &mut self,
        g: Gesture,
        row: Option<Row>,
        on_screen: bool,
        btn: u32,
    ) {
        match self.active_mode() {
            Mode::Edit => {
                if (btn == button::LEFT || btn == button::RIGHT)
                    && matches!(g, Gesture::Move | Gesture::Resize(_))
                    && let Some(row) = row
                    && !self.seat.selection.contains(row)
                {
                    self.select_rows(&[row]);
                }
            }
            Mode::Normal => {
                if btn == button::LEFT && !on_screen {
                    self.clear_selection();
                }
            }
        }
    }

    pub(crate) fn released_as_click(&self, pos: [f64; 2]) -> bool {
        let p = self.seat.press_at;
        (pos[0] - p[0]).hypot(pos[1] - p[1]) < CLICK_PX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn deleting_a_castle_releases_action_focus_for_keyboard_undo() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let mut add = || {
                s.add_item(
                    ws,
                    Pose::flat(0.0, 0.0),
                    [100.0, 50.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap()
            };
            let (area, sand, actions) = (add(), add(), add());
            let group = Pid::generate();
            s.restore_item_group(area, group);
            s.restore_item_group(sand, group);
            s.set_edit_mode(true);
            s.select_items(&[sand]);
            assert_eq!(s.selection(), [sand, area]);
            s.set_focus(Target::Native(actions), false);
            s.delete_selection();
            s.remove_items(&[sand, area]);
            assert_eq!(s.keyboard_target(), Target::None);
            assert!(s.selection().is_empty());
            assert!(s.bound_key(0x7a, true, Mods(Mods::CTRL)));
            let requests = s.take_undo_requests();
            assert_eq!(requests.len(), 1);
            assert!(!requests[0].redo);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zoom_and_tiling_follow_the_active_canvas_while_toolbar_zoom_stays_local() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        use crate::shell::view::{Lod, VisRow};
        use crate::stage::input::PointerCtl;
        use lince_wire::input::FocusPolicy;
        use lince_wire::screen::{ScreenPin, WorkspaceControl};

        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "External".into();
        cfg.outputs.push(other);
        let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, (a, b)) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            let (left, right) = (s.add_view(0, a), s.add_view(1, b));
            s.report_shown();
            s.set_focus_policy(FocusPolicy {
                pointer_follow: true,
                ..Default::default()
            });
            let pose = Pose::flat(0.0, 0.0);
            let one = s.map_window(a, pose, [100.0; 2], &[]).unwrap();
            let two = s.map_window(b, pose, [100.0; 2], &[]).unwrap();
            for (view, window) in [(left, one), (right, two)] {
                s.shell.views[view as usize].visible = vec![VisRow {
                    row: s.window_row(window).unwrap(),
                    lod: Lod::Live,
                    occluded: false,
                }];
            }
            let native = s
                .add_item(b, pose, [50.0, 50.0, 0.0], 0, Authority::Authored)
                .unwrap();
            let toolbar = s
                .add_item(a, pose, [80.0, 24.0, 0.0], 0, Authority::Authored)
                .unwrap();
            s.set_workspace_control(toolbar, WorkspaceControl::Toolbar);
            s.pin_row(
                s.item_row(toolbar).unwrap(),
                Some(ScreenPin::at([0.0, 0.0])),
            );
            let mods = Mods(Mods::SUPER);
            let shift = Mods(Mods::SUPER | Mods::SHIFT);
            s.set_binding(mods, 0x3d, Some(command::ZOOM_IN));
            s.set_binding(shift, 0x2b, Some(command::ZOOM_IN));
            s.set_binding(mods, 0x2d, Some(command::ZOOM_OUT));
            s.set_binding(mods, 0x74, Some(command::TOGGLE_TILING));

            assert_eq!(s.active_output(), 0);
            s.pointer(0, [100.0, 100.0], PointerCtl::Motion, 1);
            s.set_focus(Target::Program(two), false);
            assert_eq!(s.active_output(), 1);
            assert!(s.bound_key(0x3d, true, mods));
            assert_eq!(s.view_camera(left).unwrap().1, 1.0);
            assert_eq!(s.view_camera(right).unwrap().1, ZOOM_STEP);
            s.camera_op_for(toolbar, CameraOp::Zoom(1.5));
            assert_eq!(s.view_camera(left).unwrap().1, 1.5);
            assert_eq!(s.view_camera(right).unwrap().1, ZOOM_STEP);

            let button = button::LEFT;
            let start = s.view_camera(left).unwrap().0;
            s.pointer(0, [700., 400.], PointerCtl::Press { button }, 2);
            assert_eq!(s.active_output(), 0);
            s.pointer(0, [680., 390.], PointerCtl::Motion, 3);
            s.pointer(0, [680., 390.], PointerCtl::Release { button }, 4);
            assert_ne!(s.view_camera(left).unwrap().0, start);
            s.pointer(1, [400., 240.], PointerCtl::Motion, 5);
            s.flush_motion();
            s.pointer(1, [400., 240.], PointerCtl::Wheel { steps: [0., 1.] }, 6);
            assert_eq!(s.pointer_output(), 1);
            assert_eq!(s.keyboard_target(), Target::Program(two));
            assert_eq!(s.active_workspace(), Some(a));
            assert!(s.bound_key(0x2d, true, mods));
            assert_eq!(s.view_camera(left).unwrap().1, 1.5 * (1.0 / ZOOM_STEP));
            assert_eq!(s.view_camera(right).unwrap().1, ZOOM_STEP);
            s.set_focus(Target::None, false);
            assert!(s.bound_key(0x2b, true, shift));
            assert!((s.view_camera(left).unwrap().1 - 1.5).abs() < 1e-9);
            assert_eq!(s.view_camera(right).unwrap().1, ZOOM_STEP);
            assert!(s.bound_key(0x74, true, mods));
            assert!(s.workspace_tiled(a));
            assert!(!s.workspace_tiled(b));

            s.pointer(0, [100.0, 100.0], PointerCtl::Motion, 7);
            s.set_focus(Target::Native(native), false);
            s.set_focus(Target::None, false);
            assert_eq!(s.active_workspace(), Some(b));
            let left_zoom = s.view_camera(left).unwrap().1;
            assert!(s.bound_key(0x3d, true, mods));
            assert_eq!(s.view_camera(left).unwrap().1, left_zoom);
            assert_eq!(s.view_camera(right).unwrap().1, ZOOM_STEP * ZOOM_STEP);

            s.set_focus(Target::Program(two), false);
            assert!(s.restore_view_workspace(left, b));
            assert_eq!(s.active_output(), 1);
            assert_eq!(s.keyboard_target(), Target::Program(two));
            s.pointer(0, [700., 400.], PointerCtl::Press { button }, 8);
            s.pointer(0, [700., 400.], PointerCtl::Release { button }, 9);
            assert_eq!(s.active_output(), 0);
            assert!(s.restore_view_workspace(right, a));
            assert_eq!(s.active_output(), 0);
            assert_eq!(s.active_workspace(), Some(b));
            (a, b)
        })
        .unwrap();
        stage.stop().unwrap();
        let mut active = Vec::new();
        while let Some(event) = content.ui_rx.recv() {
            if let UiEvent::WorkspaceActive { output, workspace } = event {
                active.push((output, workspace));
            }
        }
        assert_eq!(active, [(0, a), (1, b), (0, a), (1, b), (0, b)]);
    }

    #[test]
    fn closing_the_focus_proposes_only_one_program_window() {
        assert!(matches!(
            focused_close(Target::Program(7)),
            UiEvent::DeleteRequest { items, windows } if items.is_empty() && windows == [7]
        ));
        for target in [Target::None, Target::Native(7)] {
            assert!(matches!(
                focused_close(target),
                UiEvent::CommandRefused { command: command::CLOSE_FOCUSED_WINDOW, .. }
            ));
        }
    }

    #[test]
    fn a_selection_keeps_its_order_and_answers_membership_in_constant_time() {
        let mut s = Selection::default();
        assert!(s.set(&[70, 3, 70, 9]));
        assert_eq!(s.rows(), &[70, 3, 9]);
        assert!(s.contains(70) && s.contains(3) && !s.contains(4) && !s.contains(1_000));
        assert!(!s.set(&[70, 3, 9]), "the same selection is no change");
        assert!(s.set(&[3]));
        assert!(!s.contains(70) && s.contains(3));
    }

    #[test]
    fn groups_merge_when_made_over_members_and_end_when_their_last_member_leaves() {
        let mut g = Groups::default();
        let a = g.make(&[1, 2], Some(Pid(7)));
        assert_eq!(
            (g.of(1), g.of(2), g.members(a)),
            (Some(a), Some(a), &[1u32, 2][..])
        );
        assert_eq!(g.pid(a), Some(Pid(7)));
        let b = g.make(&[2, 3, 3], None);
        assert_eq!((g.members(a), g.members(b)), (&[1u32][..], &[2u32, 3][..]));
        assert_eq!(g.pid(b), None);
        assert_eq!(g.leave(1), Some(a));
        assert_eq!(
            (g.members(a), g.pid(a)),
            (&[][..], None),
            "an empty group is forgotten"
        );
        assert_eq!(g.leave(1), None);
    }

    #[test]
    fn grouping_needs_two_items_of_one_workspace_none_pinned() {
        let pinned = |w: u8| w == 9;
        assert_eq!(
            group_refusal(&[0], pinned),
            Some("Select at least two items to group them.")
        );
        assert_eq!(
            group_refusal(&[0, 1], pinned),
            Some("Only items in the same workspace can be grouped.")
        );
        assert_eq!(
            group_refusal(&[9, 9], pinned),
            Some("Items pinned to the screen cannot be grouped.")
        );
        assert_eq!(group_refusal(&[0, 0, 0], pinned), None);
    }

    #[test]
    fn a_row_that_goes_away_leaves_the_selection() {
        let mut s = Selection::default();
        s.set(&[5, 6]);
        assert!(s.remove(5));
        assert!(!s.remove(5));
        assert_eq!(s.rows(), &[6]);
        assert!(!s.contains(5));
        assert!(s.set(&[]));
        assert!(s.is_empty() && !s.set(&[]));
    }
}
