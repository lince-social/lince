//! Compact groups: several members share one tile, one shown, as tabs (design: `01` "Layouts",
//! `02c` §6.1–6.2, `05m` §3; DECISIONS.md DS-87).
//!
//! A tile of a tiled workspace may hold several members (the scene's `Tile::members`). The one at
//! `active` takes the slot; the others wait hidden — no frame callbacks, never hit — and stay
//! members of the tile. Keyboard focus coming to a waiting member shows it instead. While the
//! workspace is Free every member shows at its own place.
//!
//! - **The tabs are an ordinary element** (`05u` #38: no separate class of interface elements).
//!   The Stage tells Content each group — its members in order and the one shown
//!   (`UiEvent::TileGroup`) — and an element that asks (`ShellRequest::TabStrip`) is kept in a band
//!   at the top of the group's tile, the shown member taking the rest. The band is a canvas row in
//!   strip coordinates, placed when the tile is arranged: scrolling the strip moves it with the
//!   camera, with nothing per frame. With no such element the tile is the member's whole, and the
//!   group works by commands, by focus and by `ShellRequest::Activate`.
//! - **Commands** on the tile of the element or window with the keyboard: the next or previous
//!   member, joining the neighbouring tile, leaving the group, moving among the members, ending
//!   the group. Which member shows is not saved by itself (it is the tile's focus, as the strip's
//!   scroll is the workspace's); the other changes are one saved action each.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::shell::tiling::{Col, TileRec};
use crate::stage::Stage;
use lince_scene::{PlacementFlags, TileMode};
use lince_wire::screen::{Visible, command};
use lince_wire::{ItemId, Placed, UiEvent};

/// The element in the band above a compact group's tile (`ShellRequest::TabStrip`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TabStripRec {
    pub item: ItemId,
    pub row: Row,
    /// The band's height, logical px, as asked.
    pub height: f32,
    /// The Stage hid it because its tile is not arranged now (the shown member fills the output).
    pub hid: bool,
}

impl<H: Host> Stage<H> {
    /// What row `row` shows, as the wire names it.
    pub(crate) fn placed(&self, row: Row) -> Option<Placed> {
        match self.shell.placements.content.get(row as usize)? {
            ContentRef::Native(item) => Some(Placed::Item(*item)),
            ContentRef::Window(window) => Some(Placed::Window(*window)),
            ContentRef::None => None,
        }
    }

    /// The row of an element or a program window.
    pub(crate) fn placed_row(&self, target: Placed) -> Option<Row> {
        match target {
            Placed::Item(item) => self.item_row(item),
            Placed::Window(window) => self.window_row(window),
        }
    }

    /// The keyboard's target for row `row`.
    pub(crate) fn target_of(&self, row: Row) -> Option<Target> {
        match self.shell.placements.content.get(row as usize)? {
            ContentRef::Native(item) => Some(Target::Native(*item)),
            ContentRef::Window(window) => Some(Target::Program(*window)),
            ContentRef::None => None,
        }
    }

    /// The row with the keyboard.
    pub(crate) fn focus_row(&self) -> Option<Row> {
        match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        }
    }

    /// Whether the Stage keeps `row` hidden whatever its own visibility rule says: a member of a
    /// compact group that is not the one shown, or a parked scratch item.
    pub(crate) fn held_hidden(&self, row: Row) -> bool {
        self.shell.tiling.tab_hidden.contains(&row) || self.scratch_parked(row)
    }

    /// Workspace `ws`'s compact groups as its tiles are now: in a tiled workspace the members
    /// that are not their tile's shown one hide and the shown ones show; in a free one every
    /// member shows. Content hears each group that formed or changed and each that ended, and a
    /// group that ended loses its tab strip. Called when the workspace is arranged; nothing is
    /// sent when nothing changed.
    pub(crate) fn sync_tabs(&mut self, ws: u8) {
        let tiling = &mut self.shell.tiling;
        let Some(s) = tiling.strips.get_mut(&ws) else {
            return;
        };
        let tiled = s.mode != TileMode::Off;
        let mut hide: Vec<(Row, Row)> = Vec::new();
        let mut show: Vec<Row> = Vec::new();
        let mut now: Vec<(u32, Vec<Row>, usize)> = Vec::new();
        for col in s.columns.iter_mut() {
            for tile in col.tiles.iter_mut() {
                let several = tiled && tile.members.len() > 1;
                if !several {
                    tile.group = 0;
                } else if tile.group == 0 {
                    tiling.next_group += 1;
                    tile.group = tiling.next_group;
                }
                let shown = tile.members.get(tile.active).copied();
                for (k, &m) in tile.members.iter().enumerate() {
                    match shown {
                        Some(a) if several && k != tile.active => hide.push((m, a)),
                        _ => show.push(m),
                    }
                }
                if several {
                    now.push((tile.group, tile.members.clone(), tile.active));
                }
            }
        }
        for m in show {
            self.tab_show(m);
        }
        let focus = self.focus_row();
        for (m, shown) in hide {
            self.tab_hide(m);
            if focus == Some(m)
                && let Some(to) = self.target_of(shown)
            {
                self.set_focus(to, false);
            }
        }
        let told: Vec<u32> = self
            .shell
            .tiling
            .groups_told
            .iter()
            .filter(|(_, t)| t.0 == ws)
            .map(|(&g, _)| g)
            .collect();
        for g in told {
            if !now.iter().any(|n| n.0 == g) {
                self.tab_group_ended(ws, g);
            }
        }
        for (group, members, active) in now {
            if self
                .shell
                .tiling
                .groups_told
                .get(&group)
                .is_some_and(|t| t.1 == members && t.2 == active)
            {
                continue;
            }
            let placed: Vec<Placed> = members.iter().filter_map(|&r| self.placed(r)).collect();
            self.send_ui(UiEvent::TileGroup {
                workspace: ws,
                group,
                members: placed,
                active: active as u32,
            });
            self.shell
                .tiling
                .groups_told
                .insert(group, (ws, members, active));
        }
    }

    /// `row` waits hidden behind its tile's shown member. A row something else hid already is left
    /// alone: it leaves the tile at the next look.
    fn tab_hide(&mut self, row: Row) {
        if self.shell.tiling.tab_hidden.contains(&row)
            || self
                .shell
                .placements
                .flags
                .get(row as usize)
                .is_none_or(|f| f & pl_flags::HIDDEN != 0)
        {
            return;
        }
        self.shell.tiling.tab_hidden.insert(row);
        self.set_hidden(row, true);
    }

    /// `row` no longer waits hidden behind another member: it shows again, unless it is hidden for
    /// a reason of its own (removed, minimised, a parked scratch item, its visibility rule).
    pub(crate) fn tab_show(&mut self, row: Row) {
        if !self.shell.tiling.tab_hidden.remove(&row) {
            return;
        }
        if self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & pl_flags::REMOVED != 0)
        {
            return;
        }
        if self.shell.tiling.bits(row) & PlacementFlags::MINIMISED != 0 || self.scratch_parked(row)
        {
            return;
        }
        self.show_row(row);
    }

    /// Compact group `group` of `ws` ended: Content hears it, and the element in its band is hidden
    /// and dismissed.
    fn tab_group_ended(&mut self, ws: u8, group: u32) {
        self.shell.tiling.groups_told.remove(&group);
        self.send_ui(UiEvent::TileGroup {
            workspace: ws,
            group,
            members: Vec::new(),
            active: 0,
        });
        if let Some(rec) = self.shell.tiling.tab_strips.remove(&group) {
            self.drop_tab_strip(rec);
        }
    }

    /// `ShellRequest::TabStrip`: element `item` is kept in a band `height` px tall at the top of
    /// compact group `group`'s tile — as wide as the tile, in the group's workspace, the shown
    /// member taking the rest — until the group ends. It replaces the group's earlier strip.
    /// Ignored for a group the Stage does not have, a removed element or a height that is not
    /// positive.
    pub fn set_tab_strip(&mut self, item: ItemId, group: u32, height: f32) {
        let ws = self.shell.tiling.groups_told.get(&group).map(|t| t.0);
        let row = self.item_row(item).filter(|&r| {
            self.shell
                .placements
                .flags
                .get(r as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
        });
        let (Some(ws), Some(row)) = (ws, row) else {
            self.counters.requests_ignored += 1;
            return;
        };
        if !(height.is_finite() && height > 0.0) {
            self.counters.requests_ignored += 1;
            return;
        }
        let old: Vec<u32> = self
            .shell
            .tiling
            .tab_strips
            .iter()
            .filter(|(g, t)| (**g == group) != (t.item == item))
            .map(|(&g, _)| g)
            .collect();
        for g in old {
            if let Some(rec) = self.shell.tiling.tab_strips.remove(&g) {
                self.shell.tiling.strip_rows.remove(&rec.row);
                if rec.item != item {
                    self.drop_tab_strip(rec);
                }
            }
        }
        self.unpin_from_window(row);
        if self.is_screen_workspace(self.shell.placements.workspace[row as usize]) {
            self.pin_row(row, None);
        }
        if self.shell.placements.workspace[row as usize] != ws {
            self.move_row_to_workspace(row, ws);
        }
        self.shell.tiling.tab_strips.insert(
            group,
            TabStripRec {
                item,
                row,
                height,
                hid: false,
            },
        );
        self.shell.tiling.strip_rows.insert(row);
        self.leave_tiles(row);
        self.set_row_visible(row, Visible::Shown(true));
        self.arrange_ws(ws);
    }

    /// A tab strip's element is let go: hidden, and Content hears it dismissed, as a popup the
    /// Stage closed.
    fn drop_tab_strip(&mut self, rec: TabStripRec) {
        self.shell.tiling.strip_rows.remove(&rec.row);
        if self.item_row(rec.item) == Some(rec.row) {
            self.set_visible(rec.item, Visible::Shown(false));
            self.send_ui(UiEvent::PopupDismissed { popup: rec.item });
        }
    }

    /// The band above `member`'s tile in `ws`, when an element is kept there: the group, the
    /// element's row and the height asked. None for an element removed or hidden by its own rule:
    /// the member then has the whole tile.
    pub(crate) fn tab_band(&self, ws: u8, member: Row) -> Option<(u32, Row, f32)> {
        let s = self.shell.tiling.strips.get(&ws)?;
        let (c, t) = s.find(member)?;
        let group = s.columns[c].tiles[t].group;
        if group == 0 {
            return None;
        }
        let rec = self.shell.tiling.tab_strips.get(&group)?;
        let f = *self.shell.placements.flags.get(rec.row as usize)?;
        if f & pl_flags::REMOVED != 0
            || (f & pl_flags::HIDDEN != 0 && !rec.hid)
            || self.item_row(rec.item) != Some(rec.row)
        {
            return None;
        }
        Some((group, rec.row, rec.height))
    }

    /// Shows the element in `group`'s band, or hides it while its tile is not arranged.
    pub(crate) fn tab_strip_shown(&mut self, group: u32, shown: bool) {
        let Some(rec) = self.shell.tiling.tab_strips.get(&group).copied() else {
            return;
        };
        if shown == !rec.hid {
            return;
        }
        if let Some(r) = self.shell.tiling.tab_strips.get_mut(&group) {
            r.hid = !shown;
        }
        self.set_hidden(rec.row, !shown);
    }

    /// The compact-group commands (`command::TAB_*`) on the tile of the element or window with
    /// the keyboard (else the strip's focus) in the workspace the pointer's output shows.
    pub(crate) fn tab_command(&mut self, cmd: u32) {
        let Some(view) = self.canvas_view(self.seat.output) else {
            return;
        };
        let ws = self.shell.views[view as usize].workspace;
        let Some(s) = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .filter(|s| s.mode != TileMode::Off)
        else {
            return;
        };
        let from = self
            .focus_row()
            .filter(|&r| s.find(r).is_some())
            .or(s.focus);
        let Some((row, (c, t))) = from.and_then(|r| s.find(r).map(|at| (r, at))) else {
            return;
        };
        let mode = s.mode;
        let s = self.shell.tiling.strips.get_mut(&ws).expect("strip");
        match cmd {
            command::TAB_NEXT | command::TAB_PREVIOUS => {
                let tile = &mut s.columns[c].tiles[t];
                let n = tile.members.len();
                if n < 2 {
                    return;
                }
                tile.active = (tile.active + if cmd == command::TAB_NEXT { 1 } else { n - 1 }) % n;
                let shown = tile.members[tile.active];
                self.arrange_ws(ws);
                if let Some(to) = self.target_of(shown) {
                    self.set_focus(to, true);
                }
                return;
            }
            command::TAB_JOIN_LEFT | command::TAB_JOIN_RIGHT => {
                let step: i64 = if cmd == command::TAB_JOIN_LEFT { -1 } else { 1 };
                let target = if mode == TileMode::Columns {
                    usize::try_from(c as i64 + step)
                        .ok()
                        .and_then(|c2| s.columns.get(c2))
                        .and_then(|col| col.tiles.get(t.min(col.tiles.len().saturating_sub(1))))
                } else {
                    let order: Vec<&TileRec> =
                        s.columns.iter().flat_map(|col| col.tiles.iter()).collect();
                    let k = s.columns[..c]
                        .iter()
                        .map(|col| col.tiles.len())
                        .sum::<usize>()
                        + t;
                    usize::try_from(k as i64 + step)
                        .ok()
                        .and_then(|k2| order.get(k2).copied())
                };
                let Some(target) = target.and_then(|tile| tile.members.get(tile.active).copied())
                else {
                    return;
                };
                s.take(row);
                let Some((c2, t2)) = s.find(target) else {
                    return;
                };
                let tile = &mut s.columns[c2].tiles[t2];
                let at = (tile.active + 1).min(tile.members.len());
                tile.members.insert(at, row);
                tile.active = at;
            }
            command::TAB_DETACH => {
                if s.columns[c].tiles[t].members.len() < 2 {
                    return;
                }
                let width = s.columns[c].width;
                s.take(row);
                s.columns.insert(
                    c + 1,
                    Col {
                        width,
                        tiles: vec![TileRec::one(row)],
                    },
                );
            }
            command::TAB_MOVE_EARLIER | command::TAB_MOVE_LATER => {
                let tile = &mut s.columns[c].tiles[t];
                let Some(k) = tile.members.iter().position(|&m| m == row) else {
                    return;
                };
                let k2 = if cmd == command::TAB_MOVE_EARLIER {
                    k.checked_sub(1)
                } else {
                    Some(k + 1).filter(|&k2| k2 < tile.members.len())
                };
                let Some(k2) = k2 else {
                    return;
                };
                tile.members.swap(k, k2);
                if tile.active == k {
                    tile.active = k2;
                } else if tile.active == k2 {
                    tile.active = k;
                }
            }
            command::TAB_DISSOLVE => {
                let tile = &mut s.columns[c].tiles[t];
                if tile.members.len() < 2 {
                    return;
                }
                let rest: Vec<Row> = tile.members.drain(1..).collect();
                tile.active = 0;
                let width = s.columns[c].width;
                for (k, m) in rest.into_iter().enumerate() {
                    s.columns.insert(
                        c + 1 + k,
                        Col {
                            width,
                            tiles: vec![TileRec::one(m)],
                        },
                    );
                }
            }
            _ => return,
        }
        s.focus = Some(row);
        self.arrange_ws(ws);
        match self.target_of(row) {
            Some(to) => self.set_focus(to, true),
            None => {
                self.tile_focus(row);
            }
        }
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// `TAB_GROUP` and `TAB_ADD` (DS-115): the selected tiled members of the workspace the
    /// pointer's output shows join the tile of the one with the keyboard — else of the first
    /// selected — as its compact group's members (`join_tile`). `TAB_GROUP` starts a group from a
    /// tile that has none; `TAB_ADD` adds to one that has. Whether `cmd` is one of the two; a
    /// refusal says the rule that failed (the product's words where it had them).
    pub(crate) fn tab_gather_command(&mut self, cmd: u32) -> bool {
        if !matches!(cmd, command::TAB_GROUP | command::TAB_ADD) {
            return false;
        }
        let refuse = |s: &mut Self, reason: &str| {
            s.send_ui(lince_wire::UiEvent::CommandRefused {
                command: cmd,
                reason: reason.into(),
            })
        };
        let strip = self
            .canvas_view(self.seat.output)
            .map(|v| self.shell.views[v as usize].workspace)
            .and_then(|ws| self.shell.tiling.strips.get(&ws))
            .filter(|s| s.mode != TileMode::Off);
        let Some(s) = strip else {
            refuse(
                self,
                "Compact presentation is available while the workspace is tiled.",
            );
            return true;
        };
        let chosen: Vec<Row> = self
            .seat
            .selection
            .rows()
            .iter()
            .copied()
            .filter(|&r| s.find(r).is_some())
            .collect();
        let target = self
            .focus_row()
            .filter(|&r| s.find(r).is_some())
            .or_else(|| chosen.first().copied());
        let Some((target, (c, t))) = target.and_then(|r| s.find(r).map(|at| (r, at))) else {
            refuse(
                self,
                "Choose an eligible non-floating item outside a compact group.",
            );
            return true;
        };
        let grouped = s.columns[c].tiles[t].members.len() > 1;
        if cmd == command::TAB_GROUP && grouped {
            refuse(
                self,
                "Choose an eligible non-floating item outside a compact group.",
            );
            return true;
        }
        if cmd == command::TAB_ADD && !grouped {
            refuse(self, "The original item is no longer in a compact group.");
            return true;
        }
        let members: Vec<Placed> = chosen
            .into_iter()
            .filter(|&r| r != target && !s.columns[c].tiles[t].members.contains(&r))
            .filter_map(|r| self.placed(r))
            .collect();
        let (Some(into), false) = (self.placed(target), members.is_empty()) else {
            refuse(
                self,
                "Select the other tiled items of this workspace to put in the group.",
            );
            return true;
        };
        self.join_tile(&members, into);
        true
    }

    /// `ShellRequest::JoinTile` (DS-87): each of `members` that is a tiled member of `into`'s
    /// workspace leaves its tile and joins `into`'s after the members it has, in the order given;
    /// the tile keeps showing the member it shows, and a joined member that had the keyboard
    /// gives it to that one as it hides. One saved action; nothing when nothing moves.
    pub fn join_tile(&mut self, members: &[Placed], into: Placed) {
        let Some(target) = self.placed_row(into) else {
            self.counters.requests_ignored += 1;
            return;
        };
        let ws = self.shell.placements.workspace[target as usize];
        let rows: Vec<Row> = members
            .iter()
            .filter_map(|&m| self.placed_row(m))
            .filter(|&r| r != target)
            .collect();
        let Some(s) = self
            .shell
            .tiling
            .strips
            .get_mut(&ws)
            .filter(|s| s.mode != TileMode::Off && s.find(target).is_some())
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        let mut moved = false;
        for row in rows {
            let Some((c, t)) = s.find(target) else {
                break;
            };
            if s.find(row).is_none() || s.columns[c].tiles[t].members.contains(&row) {
                continue;
            }
            s.take(row);
            let Some((c, t)) = s.find(target) else {
                break;
            };
            s.columns[c].tiles[t].members.push(row);
            moved = true;
        }
        if !moved {
            return;
        }
        self.arrange_ws(ws);
        self.save_arrangement(ws);
    }
}
