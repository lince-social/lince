//! Size steps and the tile-height cycle (`01` "Layouts": "Decrease / Increase item width",
//! "Decrease / Increase item or row height", "Cycle row height"; DS-111).
//!
//! In Edit, size buttons address the sole selection even when the panel has the keyboard.
//! Other commands keep keyboard priority. Each size change is one saved action:
//!
//! - **A tiled member in scrolling columns:** a width step sets its column's width, a height
//!   step its tile's height, in pixels, one step ([`Stage::set_resize_step`], 64 px by default)
//!   narrower or wider, shorter or taller; the cycle gives its tile the next height of the
//!   workspace's presets (a third, a half, two thirds, the whole work height by default — the
//!   list the column widths cycle through), round the list. A tile alone in its column fills it:
//!   its height has nothing to share, so the height commands say so.
//! - **On a free canvas, or a floating member of a tiled workspace:** the element's own box
//!   grows or shrinks by one step in its own units, its top-left corner staying put; a program
//!   is asked for the size like any resize. The cycle needs a tile.
//! - **A row, a column or a grid** gives every member an equal slot: the commands say so.
//!
//! A refusal is told to Content as `UiEvent::CommandRefused` with the rule that failed.

use super::*;
use lince_wire::UiEvent;

/// The step of the size commands, px, until the Program sets another.
const RESIZE_STEP: f32 = 64.0;
/// The smallest box a size step leaves (a pointer resize's minimum).
const MIN_BOX: [f32; 2] = [48.0, 24.0];

/// A tile's next (`step` 1) or previous height among `presets` after `now`, px, in a work height
/// `h` with gap `g`: the presets are the column widths' list read against the height.
pub(crate) fn next_height(
    presets: &[WidthSpec],
    now: f32,
    h: f32,
    g: f32,
    step: i32,
) -> Option<f32> {
    next_width(presets, now, h, g, step).map(|p| column_width(p, h, g))
}

// The Edit panel takes focus on press. Its size controls still describe
// the selected placement, whose own pin and tiling rules must be checked.
fn command_row(focus: Option<Row>, selected: &[Row], edit_size: bool) -> Option<Row> {
    match selected {
        [one] if edit_size || focus.is_none() => Some(*one),
        _ => focus,
    }
}

impl<H: Host> Stage<H> {
    /// The step of the size commands, logical px (the product's "resize step", 1 to 10,000; 64 by
    /// default).
    pub fn set_resize_step(&mut self, px: f32) {
        if px.is_finite() {
            self.shell.tiling.resize_step = Some(px.clamp(1.0, 10_000.0));
        }
    }

    /// The gap between tiled windows and round them, logical px (the product's "tiling window
    /// gap", 0 to 256; DS-120): the user's one gap, for every workspace. Tiled workspaces take
    /// it at once, the others when tiling next turns on, and it stands over the gap of a saved
    /// arrangement given later ([`Stage::set_arrangement`]). Nothing is saved: the setting is
    /// the Program's.
    pub fn set_tiling_gap(&mut self, px: f32) {
        if !px.is_finite() {
            return;
        }
        let gap = px.clamp(0.0, 256.0);
        if self.shell.tiling.gap == Some(gap) {
            return;
        }
        self.shell.tiling.gap = Some(gap);
        let mut tiled: Vec<u8> = Vec::new();
        for (&ws, s) in self.shell.tiling.strips.iter_mut() {
            if s.gap != gap {
                s.gap = gap;
                if s.tiled() {
                    tiled.push(ws);
                }
            }
        }
        tiled.sort_unstable();
        for ws in tiled {
            self.arrange_ws(ws);
            self.follow_strip(ws);
        }
    }

    /// The gap the Program set for every workspace, if it set one.
    pub fn tiling_gap(&self) -> Option<f32> {
        self.shell.tiling.gap
    }

    /// The element or window a per-item command acts on: the one with the keyboard, else the one
    /// selected alone; never a removed one.
    pub(crate) fn acted_row(&self) -> Option<Row> {
        self.command_target(false)
    }

    fn command_target(&self, edit_size: bool) -> Option<Row> {
        let focus = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        };
        command_row(focus, self.seat.selection.rows(), edit_size).filter(|&r| {
            self.shell
                .placements
                .flags
                .get(r as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
        })
    }

    /// `ITEM_WIDTH_SHRINK`, `ITEM_WIDTH_GROW`, `ITEM_HEIGHT_SHRINK`, `ITEM_HEIGHT_GROW` and
    /// `ROW_HEIGHT_NEXT`.
    pub(super) fn step_command(&mut self, cmd: u32) {
        let refuse = |s: &mut Self, reason: &str| {
            s.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: reason.into(),
            })
        };
        let edit_size = self.screen.edit && cmd != command::ROW_HEIGHT_NEXT;
        let Some(row) = self.command_target(edit_size) else {
            return refuse(self, "Focus an item before changing its size.");
        };
        if self.shell.tiling.bits(row) & (PlacementFlags::FULLSCREEN | PlacementFlags::MAXIMISED)
            != 0
        {
            return refuse(
                self,
                "Leave fullscreen or maximised before changing the size.",
            );
        }
        let ws = self.shell.placements.workspace[row as usize];
        if self.is_screen_workspace(ws) {
            return refuse(
                self,
                "An element pinned to the screen keeps the size its pin gives it.",
            );
        }
        let cycle = cmd == command::ROW_HEIGHT_NEXT;
        let axis = usize::from(matches!(
            cmd,
            command::ITEM_HEIGHT_SHRINK | command::ITEM_HEIGHT_GROW
        ));
        let sign = if matches!(
            cmd,
            command::ITEM_WIDTH_SHRINK | command::ITEM_HEIGHT_SHRINK
        ) {
            -1.0
        } else {
            1.0
        };
        let step = self.shell.tiling.resize_step.unwrap_or(RESIZE_STEP);
        if !self.tiled_member(row) {
            if cycle {
                return refuse(self, "Row-height presets require a tiled row.");
            }
            return self.step_own_size(row, axis, sign * step);
        }
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        if s.mode != TileMode::Columns {
            return refuse(
                self,
                "This layout gives every item an equal slot: use scrolling columns to size one.",
            );
        }
        let (Some((_, rect)), Some((c, t))) = (s.arranged_for, s.find(row)) else {
            return;
        };
        let g = clamp_gap(s.gap, [rect[2], rect[3]]);
        if axis == 0 && !cycle {
            let now = column_width(s.columns[c].width, rect[2], g);
            s.columns[c].width = WidthSpec::Px((now + sign * step).clamp(MIN_BOX[0], SLOT_LIMIT));
        } else {
            if s.columns[c].tiles.len() < 2 {
                return refuse(
                    self,
                    "A tile alone in its column fills its height: put another in the column first.",
                );
            }
            let specs: Vec<HeightSpec> = s.columns[c].tiles.iter().map(|t| t.height).collect();
            let now = tile_heights(&specs, rect[3], g)[t];
            let next = if cycle {
                match next_height(&s.presets, now, rect[3], g, 1) {
                    Some(h) => h,
                    None => return,
                }
            } else {
                now + sign * step
            };
            s.columns[c].tiles[t].height = HeightSpec::Px(next.clamp(MIN_BOX[1], SLOT_LIMIT));
        }
        self.arrange_ws(ws);
        self.tile_focus(row);
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// A free or floating element's own box changes by `d` px along `axis`, its top-left corner
    /// staying put: saved as a resize, one undo step.
    fn step_own_size(&mut self, row: Row, axis: usize, d: f32) {
        let (centre, size) = self.wanted_box(row);
        let mut new = size;
        new[axis] = (size[axis] + d).max(MIN_BOX[axis]);
        if new == size {
            return;
        }
        let s = f64::from(self.shell.placements.resolved[row as usize].scale.max(1e-6));
        let mut c = centre;
        c[axis] += f64::from(new[axis] - size[axis]) * 0.5 * s;
        self.resize_row(row, new, c);
        self.flush_window_asks(true);
        self.window_states_changed(row);
        if self.is_graph_body(row) {
            self.body_resized(row);
        }
        if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
            && self.is_owner(item)
        {
            self.owner_moved(item);
        }
        self.placements_changed_by_user(&[(row, true)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_steps_in_edit_check_the_selection_even_when_the_panel_has_focus() {
        let panel = 9;
        let canvas = 3;
        assert_eq!(command_row(Some(panel), &[canvas], true), Some(canvas));
        assert_eq!(command_row(Some(canvas), &[panel], true), Some(panel));
        assert_eq!(command_row(Some(panel), &[canvas], false), Some(panel));
        assert_eq!(command_row(None, &[canvas], false), Some(canvas));
        assert_eq!(command_row(None, &[canvas, panel], true), None);
    }

    /// The cycle takes the first preset taller than the tile is, and goes round to the shortest.
    #[test]
    fn tile_heights_step_round_the_presets() {
        let presets = [
            WidthSpec::Third,
            WidthSpec::Half,
            WidthSpec::TwoThirds,
            WidthSpec::Full,
        ];
        let (h, g) = (900.0, 0.0);
        assert_eq!(next_height(&presets, 300.0, h, g, 1), Some(450.0));
        assert_eq!(next_height(&presets, 450.0, h, g, 1), Some(600.0));
        assert_eq!(
            next_height(&presets, 900.0, h, g, 1),
            Some(300.0),
            "round the list"
        );
        assert_eq!(next_height(&presets, 301.0, h, g, -1), Some(300.0));
        assert_eq!(next_height(&[], 300.0, h, g, 1), None);
    }
}
