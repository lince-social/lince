//! The most-recently-used switcher, and showing an element or window on request (design: `01`
//! "Layouts"; DECISIONS.md DS-89).
//!
//! The Stage keeps the order in which elements and program windows last had the keyboard. The
//! switcher's commands step through the elements and windows of every canvas workspace in that
//! order — the ones never used after them, in stacking order — and showing the chosen one
//! ([`Stage::activate`]) brings it back from wherever it is: minimised, a parked scratch item, a
//! compact group's waiting member, another workspace, a column scrolled out of view.
//!
//! - **A session** opens when a switcher command is run by a chord with `Ctrl`, `Alt` or the logo
//!   key held: the list is fixed, each further command (or arrow key) moves the choice, and the
//!   release of a held modifier — or `Return` or `space` — shows the chosen one; `Escape` ends it
//!   with nothing changed. While it is open the Stage takes every key. Run with no such modifier
//!   held (a button, the palette), the command switches at once.
//! - **The list is an ordinary element's to show** (`05u` #38): Content hears the session
//!   (`UiEvent::Switcher`) and the Stage runs it whether or not anything shows it.
//! - **Cost**: one small list reordered at a focus change; a pass over the canvas workspaces'
//!   rows when a session opens; nothing otherwise.

use crate::host::Host;
use crate::shell::placements::{Authority, ContentRef, Row, pl_flags};
use crate::stage::Stage;
use lince_scene::PlacementFlags;
use lince_wire::{Keysym, Mods, Placed, SwitchEntry, SwitcherEvent, UiEvent};
use std::collections::HashSet;

/// How many rows the order of use remembers.
const REMEMBERED: usize = 256;

/// The modifiers that hold a session open.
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

/// An open session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Session {
    pub entries: Vec<Row>,
    pub selected: usize,
    /// The modifiers whose release ends it.
    pub hold: u32,
}

/// The order of use and the session.
#[derive(Debug, Default)]
pub(crate) struct Recent {
    /// Rows that had the keyboard, the latest first.
    pub order: Vec<Row>,
    pub session: Option<Session>,
    /// The modifiers of the chord that is running a command now (none for a request).
    pub chord: u32,
    /// An entry left the open session since Content last heard its list.
    pub changed: bool,
}

impl Recent {
    /// `row` has the keyboard now: it is the latest.
    pub fn used(&mut self, row: Row) {
        if self.order.first() == Some(&row) {
            return;
        }
        self.order.retain(|&r| r != row);
        self.order.insert(0, row);
        self.order.truncate(REMEMBERED);
    }

    /// Row `row` went back to the table.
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

/// The entry `step` places after `at` among `n`, round the list.
fn stepped(at: usize, n: usize, back: bool) -> usize {
    if n == 0 {
        return 0;
    }
    if back { (at + n - 1) % n } else { (at + 1) % n }
}

impl<H: Host> Stage<H> {
    /// Whether the switcher lists `row`: an element or a program window of a canvas workspace —
    /// not a card (its owner's), a graph body, a tab strip, anything pinned to the screen (always
    /// at hand) or that ignores input — that shows, or that showing it would bring back
    /// (minimised, a parked scratch item, a compact group's waiting member). An element a drawn
    /// Area made a body is still the user's element (DS-130).
    pub(crate) fn switch_target(&self, row: Row) -> bool {
        let pl = &self.shell.placements;
        let i = row as usize;
        if i >= pl.flags.len()
            || pl.flags[i] & pl_flags::REMOVED != 0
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

    /// The switcher's entries now: by last use, then the rest of each canvas workspace from the
    /// top of its stacking order.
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

    /// Keyboard focus came to `to`: it is the latest used.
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

    /// `SWITCH_RECENT` (`back`: `SWITCH_RECENT_BACK`): steps the open session; else, run by a
    /// chord with a holding modifier, opens one with the entry after (before) the one with the
    /// keyboard chosen — the latest used when nothing has it; else switches to that entry at once.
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

    /// Content hears the open session's list and choice (`Opened`: at its start, and again as a
    /// refresh when its entries changed).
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
            output: self.seat.output as u8,
        }));
    }

    /// Once a turn while a session is open (one test while none is): an entry that went, or that
    /// can no longer be shown, leaves the session — the choice stays on its entry when that one
    /// remains — and Content hears the list again; a session left with no entry ends.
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

    /// The open session's choice moves one entry on (back).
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

    /// Ends the open session: with `commit` the chosen entry is shown and takes the keyboard.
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

    /// A key while a session is open (`None`: no session). The release of a held modifier,
    /// `Return` or `space` end it with its choice, `Escape` without; the arrows step it; a chord
    /// bound to a switcher command goes on to the table (`Some(false)`); every other key is
    /// swallowed (`Some(true)`).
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

    /// Shows element or window `target` and gives it the keyboard (`ShellRequest::Activate`; the
    /// Program, for a window list): an open switcher session ends first, with nothing chosen.
    pub fn activate(&mut self, target: Placed) {
        self.switcher_end(false);
        match self.placed_row(target) {
            Some(row) => self.activate_row(row),
            None => self.counters.requests_ignored += 1,
        }
    }

    /// Row `row` is shown and takes the keyboard: no longer minimised (saved when its flags are
    /// the scene's), a parked scratch item called, its workspace shown on the output with the
    /// pointer when no output shows it, a compact group's waiting member made the shown one, its
    /// column scrolled into view, the camera following.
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
            && let Some(view) = self.canvas_view(self.seat.output)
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
