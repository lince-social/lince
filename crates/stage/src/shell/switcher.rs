use crate::host::Host;
use crate::shell::placements::{Authority, ContentRef, Row, pl_flags};
use crate::stage::Stage;
use lince_scene::PlacementFlags;
use lince_wire::{Keysym, Mods, Placed, SwitchEntry, SwitcherEvent, UiEvent};
use std::collections::HashSet;

const REMEMBERED: usize = 256;

const HOLD: u32 = Mods::CTRL | Mods::ALT | Mods::SUPER;

mod keys {
    pub const ESCAPE: u32 = 0xff1b;
    pub const RETURN: u32 = 0xff0d;
    pub const KP_ENTER: u32 = 0xff8d;
    pub const SPACE: u32 = 0x20;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Session {
    pub entries: Vec<Row>,
    pub selected: usize,
    pub hold: u32,
}

#[derive(Debug, Default)]
pub(crate) struct Recent {
    pub order: Vec<Row>,
    pub session: Option<Session>,
    pub chord: u32,
    pub changed: bool,
}

impl Recent {
    pub fn used(&mut self, row: Row) {
        if self.order.first() == Some(&row) {
            return;
        }
        self.order.retain(|&r| r != row);
        self.order.insert(0, row);
        self.order.truncate(REMEMBERED);
    }

    pub fn forget(&mut self, row: Row) {
        self.order.retain(|&r| r != row);
        if let Some(s) = &mut self.session
            && let Some(k) = s.entries.iter().position(|&r| r == row)
        {
            s.entries.remove(k);
            if s.selected > k || s.selected >= s.entries.len() {
                s.selected = s.selected.saturating_sub(1);
            }
            self.changed = true;
        }
    }
}

fn stepped(at: usize, n: usize, back: bool) -> usize {
    if n == 0 {
        return 0;
    }
    if back { (at + n - 1) % n } else { (at + 1) % n }
}

impl<H: Host> Stage<H> {
    pub(crate) fn switch_target(&self, row: Row) -> bool {
        let pl = &self.shell.placements;
        let i = row as usize;
        if i >= pl.flags.len()
            || pl.flags[i] & pl_flags::REMOVED != 0
            || self.workspace_control(row)
            || (pl.authority[i] == Authority::Physics
                && !self.shell.area_bodies.rows.contains_key(&row))
            || self.is_screen_workspace(pl.workspace[i])
        {
            return false;
        }
        let bits = self.shell.tiling.bits(row);
        if bits & PlacementFlags::NON_INTERACTIVE != 0
            || self.shell.tiling.strip_rows.contains(&row)
        {
            return false;
        }
        if pl.flags[i] & pl_flags::HIDDEN != 0
            && bits & PlacementFlags::MINIMISED == 0
            && !self.held_hidden(row)
        {
            return false;
        }
        match pl.content[i] {
            ContentRef::Window(_) => true,
            ContentRef::Native(item) => !self.cards.is_card(item),
            ContentRef::None => false,
        }
    }

    fn switch_entries(&self) -> Vec<Row> {
        let mut seen: HashSet<Row> = HashSet::new();
        let mut out: Vec<Row> = Vec::new();
        for &r in &self.shell.recent.order {
            if self.switch_target(r) && seen.insert(r) {
                out.push(r);
            }
        }
        for (ws, w) in self.shell.workspaces.iter().enumerate() {
            if self.is_screen_workspace(ws as u8) {
                continue;
            }
            for &r in w.z_list.iter().rev() {
                if !seen.contains(&r) && self.switch_target(r) {
                    seen.insert(r);
                    out.push(r);
                }
            }
        }
        out
    }

    fn switch_entry(&self, row: Row) -> Option<SwitchEntry> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        Some(SwitchEntry {
            target: self.placed(row)?,
            workspace: self.screen_canvas(ws).unwrap_or(ws),
        })
    }

    pub(crate) fn recent_used(&mut self, to: crate::input::route::Target) {
        let row = match to {
            crate::input::route::Target::Native(item) => self.item_row(item),
            crate::input::route::Target::Program(window) => self.window_row(window),
            crate::input::route::Target::None => None,
        };
        if let Some(row) = row {
            self.shell.recent.used(row);
        }
    }

    pub(crate) fn switch_recent(&mut self, back: bool) {
        if self.shell.recent.session.is_some() {
            self.switcher_step(back);
            return;
        }
        let entries = self.switch_entries();
        let current = self.focus_row();
        if entries.is_empty() || (entries.len() == 1 && current == Some(entries[0])) {
            return;
        }
        let selected = match current.and_then(|c| entries.iter().position(|&e| e == c)) {
            Some(k) => stepped(k, entries.len(), back),
            None if back => entries.len() - 1,
            None => 0,
        };
        let hold = self.shell.recent.chord & HOLD;
        if hold == 0 {
            self.activate_row(entries[selected]);
            return;
        }
        self.shell.recent.session = Some(Session {
            entries,
            selected,
            hold,
        });
        self.shell.recent.changed = false;
        self.switcher_told();
    }

    fn switcher_told(&mut self) {
        let Some(s) = &self.shell.recent.session else {
            return;
        };
        let entries: Vec<SwitchEntry> = s
            .entries
            .iter()
            .filter_map(|&r| self.switch_entry(r))
            .collect();
        let selected = s.selected as u32;
        self.send_ui(UiEvent::Switcher(SwitcherEvent::Opened {
            entries,
            selected,
            output: self.active_output() as u8,
        }));
    }

    pub(crate) fn switcher_tick(&mut self) {
        let Some(s) = &self.shell.recent.session else {
            return;
        };
        let keep: Vec<bool> = s.entries.iter().map(|&r| self.switch_target(r)).collect();
        let changed = std::mem::take(&mut self.shell.recent.changed);
        if !changed && keep.iter().all(|&k| k) {
            return;
        }
        if let Some(s) = &mut self.shell.recent.session {
            let chosen = s.entries.get(s.selected).copied();
            let mut k = 0;
            s.entries.retain(|_| {
                k += 1;
                keep[k - 1]
            });
            s.selected = chosen
                .and_then(|c| s.entries.iter().position(|&r| r == c))
                .unwrap_or(s.selected.min(s.entries.len().saturating_sub(1)));
            if s.entries.is_empty() {
                self.switcher_end(false);
                return;
            }
        }
        self.switcher_told();
    }

    fn switcher_step(&mut self, back: bool) {
        let Some(s) = &mut self.shell.recent.session else {
            return;
        };
        if s.entries.len() < 2 {
            return;
        }
        s.selected = stepped(s.selected, s.entries.len(), back);
        let selected = s.selected as u32;
        self.send_ui(UiEvent::Switcher(SwitcherEvent::Moved { selected }));
    }

    pub(crate) fn switcher_end(&mut self, commit: bool) {
        let Some(s) = self.shell.recent.session.take() else {
            return;
        };
        let chosen = s
            .entries
            .get(s.selected)
            .copied()
            .filter(|&r| commit && self.switch_target(r));
        let entry = chosen.and_then(|r| self.switch_entry(r));
        self.send_ui(UiEvent::Switcher(SwitcherEvent::Closed { chosen: entry }));
        if let Some(row) = chosen {
            self.focus_by_key(row);
        }
    }

    pub(crate) fn switcher_key(
        &mut self,
        keysym: Keysym,
        pressed: bool,
        mods: Mods,
    ) -> Option<bool> {
        let hold = self.shell.recent.session.as_ref()?.hold;
        if self.key_owner().is_some() {
            self.switcher_end(false);
            return None;
        }
        if mods.0 & hold != hold {
            self.switcher_end(true);
            return Some(true);
        }
        if pressed {
            match keysym {
                keys::ESCAPE => {
                    self.switcher_end(false);
                    return Some(true);
                }
                keys::RETURN | keys::KP_ENTER | keys::SPACE => {
                    self.switcher_end(true);
                    return Some(true);
                }
                keys::LEFT | keys::UP => {
                    self.switcher_step(true);
                    return Some(true);
                }
                keys::RIGHT | keys::DOWN => {
                    self.switcher_step(false);
                    return Some(true);
                }
                _ => {}
            }
        }
        use lince_wire::screen::command::{SWITCH_RECENT, SWITCH_RECENT_BACK};
        Some(!matches!(
            self.seat.bindings.command(mods, keysym),
            Some(SWITCH_RECENT | SWITCH_RECENT_BACK)
        ))
    }

    pub fn activate(&mut self, target: Placed) {
        self.switcher_end(false);
        match self.placed_row(target) {
            Some(row) => self.activate_row(row),
            None => self.counters.requests_ignored += 1,
        }
    }

    pub(crate) fn activate_row(&mut self, row: Row) {
        let Some(to) = self.target_of(row) else {
            return;
        };
        if self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & pl_flags::REMOVED != 0)
        {
            return;
        }
        let bits = self.shell.tiling.bits(row);
        if bits & PlacementFlags::MINIMISED != 0 {
            self.user_flags(row, bits & !PlacementFlags::MINIMISED);
        }
        if self.scratch_parked(row) {
            self.scratch_show(row);
            return;
        }
        let ws = self.shell.placements.workspace[row as usize];
        let canvas = self.screen_canvas(ws).unwrap_or(ws);
        if self.output_of_workspace(canvas).is_none()
            && let Some(view) = self.canvas_view(self.active_output())
        {
            self.set_view_workspace(view, canvas);
        }
        self.tiling_look(canvas);
        self.set_focus(to, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_used_comes_first_and_a_row_given_back_is_forgotten() {
        let mut r = Recent::default();
        for row in [3, 5, 3, 7] {
            r.used(row);
        }
        assert_eq!(r.order, vec![7, 3, 5]);
        r.session = Some(Session {
            entries: vec![7, 3, 5],
            selected: 2,
            hold: Mods::SUPER,
        });
        r.forget(3);
        assert_eq!(r.order, vec![7, 5]);
        assert_eq!(
            r.session.as_ref().map(|s| (s.entries.clone(), s.selected)),
            Some((vec![7, 5], 1)),
            "the choice stays on the same entry"
        );
        r.forget(5);
        assert_eq!(
            r.session.as_ref().map(|s| (s.entries.clone(), s.selected)),
            Some((vec![7], 0))
        );
        for row in 0..400 {
            r.used(row);
        }
        assert_eq!(r.order.len(), REMEMBERED);
    }

    #[test]
    fn the_choice_steps_round_the_list() {
        assert_eq!(
            (
                stepped(0, 3, false),
                stepped(2, 3, false),
                stepped(0, 3, true)
            ),
            (1, 0, 2)
        );
        assert_eq!(stepped(0, 0, false), 0);
    }
}
