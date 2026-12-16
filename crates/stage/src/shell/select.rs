//! The selection (design: `05al` §1–§3; DECISIONS.md DS-35): the elements the user selected, in
//! the order selected, kept by the Stage. Nothing about it reaches the elements themselves; Content
//! hears the list (`UiEvent::Selection`) for the edit panel.
//!
//! What is built — the smallest path to removing an element:
//! - **Edit mode:** a press that moves or resizes an element (its body or an edge, not one of its
//!   controls) selects it, unless it is selected already; a click on the canvas background (a
//!   press released within 4 px) clears the selection.
//! - **Both modes:** a `Ctrl` + right click selects the element under the pointer, or clears the
//!   selection over the background.
//! - **Normal mode:** a left press on the canvas clears the selection. A press on an element
//!   pinned to the screen does not: a toolbar's button acts on the selection.
//! - Starting a selection clears the keyboard focus (`05al` §1).
//! - With no keyboard focus, no capture and no modal (a field types its own keys): `Delete`, the
//!   default binding of `DELETE_SELECTION`, sends `UiEvent::DeleteRequest` with the selected items,
//!   for the delete dialog; `Escape` clears the selection. `ShellRequest::Command` runs the same
//!   command for a button or the palette.
//!
//! Not yet: groups and companions, the live rectangle, outlines in the marks stream, moving and
//! resizing the selection together, the 3D view.

use crate::host::Host;
use crate::input::bindings::CHORD_MODS;
use crate::input::gesture::{Gesture, Mode};
use crate::input::keyboard::KEY_ESCAPE;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use lince_scene::Pid;
use lince_wire::screen::command;
use lince_wire::{GroupId, ItemId, Keysym, Mods, UiEvent, WindowId, button};
use std::collections::HashMap;

/// Ask via the same confirmation path as closing a selected program. A
/// persisted scene item has no equivalent to a program's close request.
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

/// Device px a press may travel and still be a click (`02e` §10.2).
pub const CLICK_PX: f64 = 4.0;

/// The colour of the selection's outlines and of the live rectangle until the Program gives the
/// theme's "Accent and focus" ([`crate::stage::Stage::set_outline_colour`]), as the old
/// interface drew them: Lince Dark's accent, premultiplied RGBA8 as the wire writes it (R in the
/// least significant byte).
pub const OUTLINE_COLOUR: u32 = 0xFFF1_6663;

/// The selected rows, in the order selected, with a bit per row.
#[derive(Debug, Default)]
pub struct Selection {
    rows: Vec<Row>,
    bits: Vec<u64>,
}

impl Selection {
    /// The selected rows, in the order selected.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether `row` is selected: O(1).
    pub fn contains(&self, row: Row) -> bool {
        self.bits
            .get((row >> 6) as usize)
            .is_some_and(|w| w & (1u64 << (row & 63)) != 0)
    }

    /// Replaces the selection with `rows` (duplicates kept once). Returns whether it changed.
    pub fn set(&mut self, rows: &[Row]) -> bool {
        let mut new: Vec<Row> = Vec::with_capacity(rows.len());
        for &r in rows {
            if !new.contains(&r) {
                new.push(r);
            }
        }
        if new == self.rows {
            return false;
        }
        for &r in &self.rows {
            if let Some(w) = self.bits.get_mut((r >> 6) as usize) {
                *w &= !(1u64 << (r & 63));
            }
        }
        for &r in &new {
            let w = (r >> 6) as usize;
            if self.bits.len() <= w {
                self.bits.resize(w + 1, 0);
            }
            self.bits[w] |= 1u64 << (r & 63);
        }
        self.rows = new;
        true
    }

    /// A row that went away leaves the selection. Returns whether it was in it.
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

/// Groups (`05al` §1, §7; DS-50): members are selected, moved and resized as one figure, and
/// never collide with each other in Dynamics; nothing is drawn differently. The ids are the
/// Stage's (Dynamics' collision groups take the same ones); a saved group keeps its scene id.
#[derive(Debug, Default)]
pub(crate) struct Groups {
    of: HashMap<Row, GroupId>,
    members: HashMap<GroupId, Vec<Row>>,
    pids: HashMap<GroupId, Pid>,
    next: GroupId,
}

impl Groups {
    /// The group of `row`.
    pub(crate) fn of(&self, row: Row) -> Option<GroupId> {
        self.of.get(&row).copied()
    }

    /// The members of group `g`, in the order they joined.
    pub(crate) fn members(&self, g: GroupId) -> &[Row] {
        self.members.get(&g).map_or(&[], |m| m.as_slice())
    }

    /// The scene id of group `g`, when it is saved.
    pub(crate) fn pid(&self, g: GroupId) -> Option<Pid> {
        self.pids.get(&g).copied()
    }

    /// A new group of `rows`, each taken out of the group it was in; `pid`: its scene id.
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

    /// The group saved as scene group `pid`, if one is on the Stage.
    pub(crate) fn with_pid(&self, pid: Pid) -> Option<GroupId> {
        self.pids.iter().find(|&(_, &p)| p == pid).map(|(&g, _)| g)
    }

    /// `row` joins group `g` (an undo's replay, DS-84), leaving the group it was in.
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

    /// `row` leaves its group, which is returned; a group left empty is forgotten.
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

/// Why `GROUP` refuses `rows` (`05al` §1: at least two, all under one parent — one workspace on the
/// Stage — none pinned to the screen), in that order; `None`: it may group them.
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
    /// The selected items, in the order selected: native items not hidden (the selected program
    /// windows are [`Stage::selected_windows`]).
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

    /// The selected program windows, in the order selected: mapped ones (an unmapped window
    /// leaves the selection).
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

    /// Selects `rows`, replacing the selection; starting a selection clears the keyboard focus.
    /// Content hears the new list.
    pub(crate) fn select_rows(&mut self, rows: &[Row]) {
        if !rows.is_empty() {
            self.set_focus(Target::None, false);
        }
        if self.set_selected(rows) {
            self.selection_changed();
        }
    }

    /// Clears the selection; Content hears it.
    pub(crate) fn clear_selection(&mut self) {
        if self.set_selected(&[]) {
            self.selection_changed();
        }
    }

    /// A row that went away leaves the selection.
    pub(crate) fn unselect_row(&mut self, row: Row) {
        if self.seat.selection.contains(row) {
            let old = self.seat.selection.rows().to_vec();
            self.seat.selection.remove(row);
            self.outlines_changed(&old);
            self.selection_changed();
        }
    }

    /// Replaces the selection with `rows`, silently (Content is told by the caller, or once at the
    /// end of a live rectangle); the outlines follow. Returns whether it changed.
    pub(crate) fn set_selected(&mut self, rows: &[Row]) -> bool {
        let old = self.seat.selection.rows().to_vec();
        let selectable;
        let flags = &self.shell.placements.flags;
        let presentation = |row: &Row| {
            flags
                .get(*row as usize)
                .is_some_and(|flags| flags & crate::shell::placements::pl_flags::PRESENTATION != 0)
        };
        let rows = if rows.iter().any(presentation) {
            selectable = rows
                .iter()
                .copied()
                .filter(|row| !presentation(row))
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

    /// The selection changed from `old` (DS-49): each workspace a changed row belongs to outlines
    /// its selected rows anew (`MarksSrc::outlines`, its marks stream to re-encode), and each
    /// changed row's box is damaged (its outline lies inside it). O(changed + selection).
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

    /// A selected row changed size: its outline is re-encoded (DS-49).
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

    /// The live rectangle of view `view`'s workspace is `rect` (world x0, y0, x1, y1), or gone
    /// (DS-49): the marks stream re-encodes it, and the border it left and the one it has are
    /// damaged.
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
        self.send_ui(UiEvent::Selection { items, windows });
        self.area_watch_follow();
    }

    /// `DELETE_SELECTION`: the selected items and program windows go to the delete dialog
    /// (`UiEvent::DeleteRequest`); nothing when none is selected.
    pub(crate) fn delete_selection(&mut self) {
        let (items, windows) = (self.selection(), self.selected_windows());
        if !items.is_empty() || !windows.is_empty() {
            self.send_ui(UiEvent::DeleteRequest { items, windows });
        }
    }

    /// Runs a Stage command (a binding, `ShellRequest::Command`). Returns whether the Stage runs
    /// it.
    pub(crate) fn run_command(&mut self, cmd: u32) -> bool {
        match cmd {
            command::DELETE_SELECTION => self.delete_selection(),
            command::CLOSE_FOCUSED_WINDOW => self.send_ui(focused_close(self.seat.router.focus())),
            command::GROUP => self.group_selection(),
            command::UNGROUP => self.ungroup_selection(),
            command::DETACH => self.detach_selected(),
            command::UNDO => self.ask_undo(false),
            command::REDO => self.ask_undo(true),
            command::POINTER_MOVE | command::POINTER_RESIZE => {}
            command::FOCUS_TOGGLE => self.focus_toggle(),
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

    /// `rows` with their groups made whole (`05al` §1: selecting an element selects its group):
    /// each row followed by the other members of its group not listed yet, hidden ones left out.
    pub(crate) fn with_groups(&self, rows: &[Row]) -> Vec<Row> {
        let pl = &self.shell.placements;
        let mut out: Vec<Row> = Vec::with_capacity(rows.len());
        let mut seen = std::collections::HashSet::with_capacity(rows.len());
        for &r in rows {
            if seen.insert(r) {
                out.push(r);
            }
            if let Some(g) = self.shell.groups.of(r) {
                for &m in self.shell.groups.members(g) {
                    if (m as usize) < pl.flags.len() && !pl.hidden(m) && seen.insert(m) {
                        out.push(m);
                    }
                }
            }
        }
        out
    }

    /// `GROUP` (`05al` §1, §7; DS-50): the selection, its groups made whole, becomes one group —
    /// refused, with the rule that failed told to Content, for fewer than two elements, elements of
    /// several workspaces, or elements pinned to the screen. The groups it touches merge into the
    /// new one and end. One saved action; Dynamics hears the members' group.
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
        let g = self.shell.groups.make(&rows, pid);
        for &r in &rows {
            self.set_body_group(r, Some(g));
        }
        let members: Vec<(Row, Option<Pid>)> = rows.iter().map(|&r| (r, pid)).collect();
        self.save_groups(pid, &members, &ended);
        self.select_rows(&rows);
    }

    /// `UNGROUP`: every group the selection touches ends; its members stay selected. One saved
    /// action.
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
            ended.extend(self.shell.groups.pid(g));
            for r in self.shell.groups.members(g).to_vec() {
                self.shell.groups.leave(r);
                self.set_body_group(r, None);
                members.push((r, None));
            }
        }
        self.save_groups(None, &members, &ended);
    }

    /// `DETACH`: the first selected element in a group leaves it and becomes the selection; a group
    /// left with one member ends. One saved action.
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
        let mut members = vec![(row, None)];
        self.shell.groups.leave(row);
        self.set_body_group(row, None);
        let mut ended = Vec::new();
        if let [last] = *self.shell.groups.members(g) {
            self.shell.groups.leave(last);
            self.set_body_group(last, None);
            members.push((last, None));
            ended.extend(pid);
        }
        self.save_groups(None, &members, &ended);
        self.select_rows(&[row]);
    }

    /// The Program's: `rows` form one group, saved as scene group `pid` (at load, from the scene's
    /// `Placement::group`; each row leaves the group it was in). Nothing is saved.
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

    /// Binds a chord to a Stage command (`lince_wire::screen::command`), or unbinds it with
    /// `None`. By default `Delete` deletes the selection.
    pub fn set_binding(&mut self, mods: Mods, keysym: Keysym, cmd: Option<u32>) {
        self.seat
            .bindings
            .bind(crate::input::bindings::Chord::new(mods, keysym), cmd);
    }

    /// Marks the commands a held chord sends again (DS-118): while the chord's key stays down and
    /// no other key is pressed or released, a marked command the Stage does not run itself goes to
    /// Content again after the keyboard's repeat delay, then at its rate (the old
    /// `host/src/external.rs`: brightness and volume). Nothing repeats while the rate is 0.
    pub fn set_repeating_commands(&mut self, commands: &[u32]) {
        self.seat.bindings.set_repeating(commands);
    }

    /// Marks the commands whose chord with Ctrl or Alt runs while an element holds the keyboard
    /// (a program window keeps its keys), as the old interface's configured
    /// shortcuts did: `Ctrl+K` opens the Operation palette from a field.
    pub fn set_global_commands(&mut self, commands: &[u32]) {
        self.seat.bindings.set_global(commands);
    }

    /// Step 4 of the key order (`05d` §6): whether the Stage's own bindings take the key. Never
    /// during a capture, a modal or a program's drag; with keyboard focus, only a chord with the
    /// logo key that text editing does not keep (DS-56): a field types its own `Delete` and
    /// `Escape`. `Escape` clears a selection; a bound chord runs its command on the press (Content's
    /// commands go to Content), and its release is taken with it.
    pub(crate) fn bound_key(&mut self, keysym: Keysym, pressed: bool, mods: Mods) -> bool {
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
        if focus != Target::None
            && !crate::input::bindings::desktop_chord(mods, keysym)
            && !self.camera_key_passes(focus, mods, keysym)
            && !self.editing_chord_passes(focus, mods)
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
            return pressed && self.camera_key_pressed(keysym, bit);
        }
        if pressed {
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

    /// Whether a chord with the logo key that text editing keeps (`05d` §6: the logo key with
    /// `BackSpace`, an arrow, `A`…) passes keyboard focus `focus` to the binding table all the same
    /// (DS-113): no text field has the keyboard — Content reports a focused field's input-method
    /// state — so nothing would edit with it, and a chord bound to it runs: "Focus / Unfocus" is
    /// `Mod+Backspace` by default, and must run while something is focused. Unbound, the key goes
    /// on to the focus.
    fn editing_chord_passes(&self, focus: Target, mods: Mods) -> bool {
        if mods.0 & Mods::SUPER == 0 {
            return false;
        }
        match focus {
            Target::Native(item) => self.seat.ime.as_ref().is_none_or(|s| s.item != item),
            Target::Program(_) | Target::None => true,
        }
    }

    /// Whether a key bound to a held camera command (`command::CAMERA_*`) passes keyboard focus
    /// `focus` to the binding table (DS-75): the focus is an element, and no text field of it has
    /// the keyboard — Content reports a focused field's input-method state (`Txn::ime`), so a field
    /// keeps its `W`; a program window keeps every key. The table then takes it only over a canvas
    /// in 3D (`camera_key_pressed`), else it goes on to the focus.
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

    /// What a press of `btn` that starts gesture `g` does to the selection, before the gesture
    /// starts: in edit mode a move or a resize by the left or the right button selects its element
    /// (unless selected already), as the old interface's edit mode did; in normal mode a left
    /// press on the canvas clears it (one on an element pinned to the screen, `on_screen`, does
    /// not).
    pub(crate) fn press_selection(
        &mut self,
        g: Gesture,
        row: Option<Row>,
        on_screen: bool,
        btn: u32,
    ) {
        match self.seat.mode {
            Mode::Edit => {
                if (btn == button::LEFT || btn == button::RIGHT)
                    && matches!(g, Gesture::Move | Gesture::Resize(_))
                    && let Some(row) = row
                    && !self.seat.selection.contains(row)
                {
                    let rows = self.with_groups(&[row]);
                    self.select_rows(&rows);
                }
            }
            Mode::Normal => {
                if btn == button::LEFT && !on_screen {
                    self.clear_selection();
                }
            }
        }
    }

    /// Whether a release at `pos` (device px) ends a click: within [`CLICK_PX`] of the press.
    pub(crate) fn released_as_click(&self, pos: [f64; 2]) -> bool {
        let p = self.seat.press_at;
        (pos[0] - p[0]).hypot(pos[1] - p[1]) < CLICK_PX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
