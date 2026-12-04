//! The sizes the Stage asks of programs, and layout transactions (design: `02c` §6.2 "Program
//! windows", `05m` §3 "Several windows resized at once"; main's round-12 rules; DECISIONS.md
//! DS-91).
//!
//! **A program window's box is the size its program committed; the Stage asks, it never
//! stretches.** A window's row takes its size from the program's commits (render's
//! `set_window_tree`). When the Stage wants another size — a tile's slot, an edge the user drags,
//! a fill — it *asks*: `ProgramEv::Configure { serial, size, states }` goes to the glue, which
//! configures the program (its tiled, maximised, fullscreen and resizing states with the size).
//! The window meanwhile keeps its committed size, its top-left corner where the new box's is. The
//! glue answers [`Stage::window_configured`] when the program's commit for that ask arrived —
//! whatever size it committed (a terminal's cell steps, a size limit): the box is then that size,
//! from the same corner.
//!
//! - **Once per ask.** An ask for the size and states already asked sends nothing. While the
//!   pointer resizes a window its asks go at most once a frame period, and once more at the
//!   release.
//! - **A layout transaction**: when arranging a workspace's tiles asks one or more programs for a
//!   new size, the new slots are not shown at once — no member moves, native ones included — until
//!   every program asked has answered, or 150 ms have passed; then every member takes its slot in
//!   one frame. A program that never answers holds nobody for longer, and one that answers with
//!   another size than asked ends its part at that commit. A new arrangement meanwhile replaces
//!   the transaction: programs are asked again only for what changed.
//! - **Cost.** Nothing at rest or per frame; an ask is one map lookup and at most one event; a
//!   transaction is a short list and one deadline of the input tick.

use crate::host::Host;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use crate::stage::input::{Grab, ProgramEv};
use crate::surfaces::TreeSurface;
use crate::time::{Ns, now_ns};
use lince_scene::PlacementFlags;
use lince_wire::WindowId;
use std::collections::HashMap;

/// How long a layout waits for the programs it asked to resize.
pub const TRANSACTION_NS: Ns = 150_000_000;

/// The least time between two asks of a window the pointer is resizing: a frame period.
const ASK_EVERY_NS: Ns = 16_666_667;

/// What a program is told of its window besides its size (`xdg_toplevel`'s states; an X11
/// window's through its window manager). Whether it is activated follows the keyboard
/// (`ProgramEv::Focus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct WindowStates {
    /// A tile of a tiled workspace: no shadows nor rounded corners on any edge.
    pub tiled: bool,
    pub maximised: bool,
    /// Fullscreen, or windowed fullscreen (the program is told it is fullscreen in its own box).
    pub fullscreen: bool,
    /// The user is dragging an edge.
    pub resizing: bool,
}

/// The newest size asked of a program window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ask {
    serial: u32,
    /// Logical px, whole.
    size: [f32; 2],
    states: WindowStates,
    /// The program's commit for it arrived.
    answered: bool,
    /// The size the program had committed when it answered: while the window still has it, the
    /// program has what was asked and is not asked again.
    got: [f32; 2],
    /// The world point the box's top-left corner keeps while and after the program resizes.
    corner: [f64; 2],
}

/// A workspace's tiles waiting for the programs asked to resize: each window awaited, with its
/// ask's serial and when the wait for it ends.
#[derive(Clone, Debug, Default, PartialEq)]
struct Held {
    waiting: Vec<(Row, u32, Ns)>,
}

/// What was asked of each program window, and the layouts that wait.
#[derive(Debug, Default)]
pub(crate) struct Sizing {
    asks: HashMap<Row, Ask>,
    next_serial: u32,
    /// Windows the pointer resizes whose newest size has not been asked yet: the size and the
    /// corner to keep, and when they are asked.
    due: Vec<(Row, [f32; 2], [f64; 2])>,
    due_at: Option<Ns>,
    held: HashMap<u8, Held>,
    /// Transactions begun, and those that ended at their deadline.
    counts: [u64; 2],
    /// The trees of windows that resized while their workspace's tiles still wait for other
    /// programs (DS-92): each window's workspace, the size and the tree its program committed
    /// last, kept until the wait ends — its box, its surfaces' sizes and its new buffers show with
    /// the others'.
    trees: HashMap<WindowId, (u8, [f32; 2], Vec<TreeSurface>)>,
    /// The surfaces whose commits the latch passed by meanwhile: queued for it again when a wait
    /// ends.
    passed: Vec<u64>,
}

impl Sizing {
    /// The size last asked of `row`'s program, if any.
    pub fn asked(&self, row: Row) -> Option<[f32; 2]> {
        self.asks.get(&row).map(|a| a.size)
    }

    /// Whether workspace `ws`'s tiles wait for programs.
    pub fn holds(&self, ws: u8) -> bool {
        self.held.contains_key(&ws)
    }

    /// Workspace `ws`'s tiles wait for no program any more (tiling ended).
    pub fn release(&mut self, ws: u8) {
        self.held.remove(&ws);
    }

    /// Whether any workspace's tiles wait for programs: the one test a frame and a window's tree
    /// change pay while none does.
    #[inline]
    pub fn transacting(&self) -> bool {
        !self.held.is_empty()
    }

    /// Row `row`'s window went: nothing waits for it.
    fn forget(&mut self, row: Row) -> Vec<u8> {
        self.asks.remove(&row);
        self.due.retain(|d| d.0 != row);
        let mut done = Vec::new();
        for (&ws, h) in self.held.iter_mut() {
            if h.waiting.iter().any(|w| w.0 == row) {
                h.waiting.retain(|w| w.0 != row);
                if h.waiting.is_empty() {
                    done.push(ws);
                }
            }
        }
        done
    }
}

/// A size as a program can be asked for it: whole logical px, at least one.
fn whole(size: [f32; 2]) -> [f32; 2] {
    [size[0].round().max(1.0), size[1].round().max(1.0)]
}

impl<H: Host> Stage<H> {
    /// What `row`'s program is told of its window now, from its flags, its tile and the pointer.
    fn window_states(&self, row: Row) -> WindowStates {
        let bits = self.shell.tiling.bits(row);
        WindowStates {
            tiled: self.tiled_member(row),
            maximised: bits & PlacementFlags::MAXIMISED != 0,
            fullscreen: bits & (PlacementFlags::FULLSCREEN | PlacementFlags::WINDOWED_FULLSCREEN)
                != 0,
            resizing: matches!(self.seat.grab, Grab::Resize { row: r, .. } if r == row)
                || self.seat.resizing.iter().any(|c| c.0 == row),
        }
    }

    /// Asks `row`'s program for `size` (and its states now), its box's top-left corner kept at
    /// `corner`. Returns the serial of the ask its program has not answered — a new one, or the
    /// one already out for the same size and states — or `None` when the program already has what
    /// is asked, or `row` is no program window.
    pub(crate) fn ask_window(&mut self, row: Row, size: [f32; 2], corner: [f64; 2]) -> Option<u32> {
        let ContentRef::Window(window) = *self.shell.placements.content.get(row as usize)? else {
            return None;
        };
        let size = whole(size);
        let states = self.window_states(row);
        let h = self.shell.placements.half_ext[row as usize];
        let sizing = &mut self.shell.sizing;
        let own = whole(
            sizing
                .trees
                .get(&window)
                .map_or([2.0 * h[0], 2.0 * h[1]], |t| t.1),
        );
        match sizing.asks.get_mut(&row) {
            Some(a) if a.size == size && a.states == states && (!a.answered || a.got == own) => {
                a.corner = corner;
                return (!a.answered).then_some(a.serial);
            }
            Some(_) => {}
            None if states == WindowStates::default() && own == size => {
                sizing.asks.insert(
                    row,
                    Ask {
                        serial: 0,
                        size,
                        states,
                        answered: true,
                        got: own,
                        corner,
                    },
                );
                return None;
            }
            None => {}
        }
        sizing.next_serial = sizing.next_serial.wrapping_add(1).max(1);
        let serial = sizing.next_serial;
        sizing.asks.insert(
            row,
            Ask {
                serial,
                size,
                states,
                answered: false,
                got: own,
                corner,
            },
        );
        self.tell_program(
            window,
            ProgramEv::Configure {
                serial,
                size,
                states,
            },
        );
        Some(serial)
    }

    /// A program window's row is given a new box (`resize_row`): its program is asked for the
    /// size — at most once a frame period while the pointer drags an edge — and the row keeps the
    /// size its program committed, its top-left corner where the new box's is.
    pub(crate) fn resize_window_row(&mut self, row: Row, size: [f32; 2], centre: [f64; 2]) {
        let s = f64::from(self.shell.placements.resolved[row as usize].scale);
        let corner = [
            centre[0] - f64::from(size[0]) * 0.5 * s,
            centre[1] - f64::from(size[1]) * 0.5 * s,
        ];
        self.window_to_corner(row, corner);
        if self.window_states(row).resizing {
            let sizing = &mut self.shell.sizing;
            sizing.due.retain(|d| d.0 != row);
            sizing.due.push((row, size, corner));
            sizing.due_at.get_or_insert(now_ns() + ASK_EVERY_NS);
        } else {
            self.ask_window(row, size, corner);
        }
    }

    /// Moves `row` so that its box's top-left corner is at world point `corner`, the corner its
    /// program's resize keeps from now on.
    pub(crate) fn window_to_corner(&mut self, row: Row, corner: [f64; 2]) {
        let pl = &self.shell.placements;
        let (h, p) = (pl.half_ext[row as usize], pl.resolved[row as usize]);
        let s = f64::from(p.scale);
        let c = [
            corner[0] + f64::from(h[0]) * s,
            corner[1] + f64::from(h[1]) * s,
        ];
        if p.pos[0] != c[0] || p.pos[1] != c[1] {
            self.move_row(row, c[0], c[1]);
        }
        if let Some(a) = self.shell.sizing.asks.get_mut(&row) {
            a.corner = corner;
        }
    }

    /// Row `row` is about to move to centre (`x`, `y`) (`move_row`): the corner its program's
    /// resize keeps moves as far. One map lookup, for rows that are not native items only.
    pub(crate) fn window_moved(&mut self, row: Row, x: f64, y: f64) {
        if let Some(a) = self.shell.sizing.asks.get_mut(&row) {
            let p = self.shell.placements.resolved[row as usize].pos;
            a.corner = [a.corner[0] + x - p[0], a.corner[1] + y - p[1]];
        }
    }

    /// The size `row` is to have: a program window's the one asked of its program while it has
    /// not answered (or the newest of a pointer resize, not asked yet), else the row's own.
    pub(crate) fn wanted_size(&self, row: Row) -> [f32; 2] {
        self.wanted_box(row).1
    }

    /// The centre and size `row` is to have: its own, or — a program window whose program has
    /// not answered the newest ask — the box asked for, from the corner it keeps.
    pub(crate) fn wanted_box(&self, row: Row) -> ([f64; 2], [f32; 2]) {
        let pl = &self.shell.placements;
        let (h, p) = (pl.half_ext[row as usize], pl.resolved[row as usize]);
        let own = ([p.pos[0], p.pos[1]], [2.0 * h[0], 2.0 * h[1]]);
        if !matches!(pl.content[row as usize], ContentRef::Window(_)) {
            return own;
        }
        let s = f64::from(p.scale);
        let from = |size: [f32; 2], corner: [f64; 2]| {
            (
                [
                    corner[0] + f64::from(size[0]) * 0.5 * s,
                    corner[1] + f64::from(size[1]) * 0.5 * s,
                ],
                size,
            )
        };
        if let Some(d) = self.shell.sizing.due.iter().find(|d| d.0 == row) {
            return from(d.1, d.2);
        }
        match self.shell.sizing.asks.get(&row) {
            Some(a) if !a.answered => from(a.size, a.corner),
            _ => own,
        }
    }

    /// Asks the programs of the windows the pointer resizes for their newest sizes: once their
    /// frame period has passed, or at once with `now` (the release).
    pub(crate) fn flush_window_asks(&mut self, now: bool) {
        let Some(at) = self.shell.sizing.due_at else {
            return;
        };
        if !now && now_ns() < at {
            return;
        }
        self.shell.sizing.due_at = None;
        for (row, size, corner) in std::mem::take(&mut self.shell.sizing.due) {
            self.ask_window(row, size, corner);
        }
    }

    /// A row's states changed with no new box (a flag, a tile left): its program hears them with
    /// the size it has.
    pub(crate) fn window_states_changed(&mut self, row: Row) {
        if !matches!(
            self.shell.placements.content.get(row as usize),
            Some(ContentRef::Window(_))
        ) {
            return;
        }
        let pl = &self.shell.placements;
        let (h, p) = (pl.half_ext[row as usize], pl.resolved[row as usize]);
        let size = self
            .shell
            .sizing
            .asked(row)
            .unwrap_or([2.0 * h[0], 2.0 * h[1]]);
        let s = f64::from(p.scale);
        let corner = [
            p.pos[0] - f64::from(h[0]) * s,
            p.pos[1] - f64::from(h[1]) * s,
        ];
        self.ask_window(row, size, corner);
    }

    /// The glue: the commit of program window `window` that answers ask `serial` arrived (for an
    /// X11 window, its next commit), its size already given (`set_window_tree`). The box keeps the
    /// corner it was asked to keep at the size the program chose, and a layout that waited for it
    /// alone takes its slots.
    pub fn window_configured(&mut self, window: WindowId, serial: u32) {
        let Some(row) = self.window_row(window) else {
            return;
        };
        let h = self.shell.placements.half_ext[row as usize];
        let got = self
            .shell
            .sizing
            .trees
            .get(&window)
            .map_or([2.0 * h[0], 2.0 * h[1]], |t| t.1);
        let Some(a) = self
            .shell
            .sizing
            .asks
            .get_mut(&row)
            .filter(|a| a.serial == serial)
        else {
            return;
        };
        a.answered = true;
        a.got = whole(got);
        let corner = a.corner;
        let ws = self.shell.placements.workspace[row as usize];
        let canvas = self.screen_canvas(ws).unwrap_or(ws);
        let resizing = self.window_states(row).resizing;
        let waited = self.shell.sizing.held.get_mut(&canvas).and_then(|h| {
            let n = h.waiting.len();
            h.waiting.retain(|w| w.0 != row);
            (h.waiting.len() != n).then_some(h.waiting.is_empty())
        });
        match waited {
            Some(true) => {
                self.shell.sizing.held.remove(&canvas);
                self.place_members(canvas);
            }
            Some(false) => {}
            None if self.tiled_member(row) && !resizing && !self.shell.sizing.holds(canvas) => {
                self.place_members(canvas)
            }
            None => self.window_to_corner(row, corner),
        }
    }

    /// Workspace `ws`'s tiles wait for the programs in `waiting` (each with its ask's serial) to
    /// commit their new sizes: [`TRANSACTION_NS`] at most for each ask, counted from when it was
    /// first waited for. Returns whether anything is waited for.
    pub(crate) fn hold_layout(&mut self, ws: u8, waiting: Vec<(Row, u32)>) -> bool {
        let now = now_ns();
        let sizing = &mut self.shell.sizing;
        let before = sizing.held.remove(&ws);
        let waiting: Vec<(Row, u32, Ns)> = waiting
            .into_iter()
            .map(|(row, serial)| {
                let until = before
                    .as_ref()
                    .and_then(|h| h.waiting.iter().find(|w| w.0 == row && w.1 == serial))
                    .map_or(now + TRANSACTION_NS, |w| w.2);
                (row, serial, until)
            })
            .filter(|w| w.2 > now)
            .collect();
        if waiting.is_empty() {
            return false;
        }
        sizing.counts[0] += u64::from(before.is_none());
        sizing.held.insert(ws, Held { waiting });
        true
    }

    /// When the next layout stops waiting, or the next ask of a window the pointer resizes is due.
    pub(crate) fn sizing_deadline(&self) -> Option<Ns> {
        let s = &self.shell.sizing;
        s.held
            .values()
            .flat_map(|h| h.waiting.iter().map(|w| w.2))
            .chain(s.due_at)
            .min()
    }

    /// Once per turn: layouts that waited long enough take their slots, with the windows that did
    /// not answer at the size they have; the asks of a pointer resize go when due. One comparison
    /// while nothing waits.
    pub(crate) fn sizing_tick(&mut self, now: Ns) {
        self.flush_window_asks(false);
        if self.shell.sizing.held.is_empty() {
            if !self.shell.sizing.trees.is_empty() || !self.shell.sizing.passed.is_empty() {
                let mut spaces: Vec<u8> = self.shell.sizing.trees.values().map(|t| t.0).collect();
                spaces.push(0);
                spaces.dedup();
                for ws in spaces {
                    self.release_window_trees(ws);
                }
            }
            return;
        }
        let mut late: Vec<u8> = Vec::new();
        for (&ws, h) in self.shell.sizing.held.iter_mut() {
            h.waiting.retain(|w| w.2 > now);
            if h.waiting.is_empty() {
                late.push(ws);
            }
        }
        for ws in late {
            self.shell.sizing.held.remove(&ws);
            self.shell.sizing.counts[1] += 1;
            self.place_members(ws);
        }
    }

    /// Render's `set_window_tree` asks, while some workspace's tiles wait for programs: whether
    /// window `window`'s new tree is kept aside (DS-92). It is for a window that takes a tile of a
    /// workspace whose tiles wait, when the tree changes its size, is its first, or a tree is
    /// kept for it already (the newest wins): its box and its surfaces keep what they show until
    /// the wait ends. Any other window's tree passes.
    pub(crate) fn hold_window_tree(
        &mut self,
        window: WindowId,
        size: [f32; 2],
        tree: &[TreeSurface],
    ) -> bool {
        let Some(row) = self.window_row(window) else {
            return false;
        };
        let ws = self.shell.placements.workspace[row as usize];
        if !self.shell.sizing.holds(ws) || !self.tile_eligible(row) {
            return false;
        }
        let h = self.shell.placements.half_ext[row as usize];
        let first = self
            .surfaces
            .windows
            .get(window as usize)
            .is_some_and(|w| w.tree.is_empty())
            && !tree.is_empty();
        if !first
            && !self.shell.sizing.trees.contains_key(&window)
            && whole(size) == whole([2.0 * h[0], 2.0 * h[1]])
        {
            return false;
        }
        self.shell
            .sizing
            .trees
            .insert(window, (ws, size, tree.to_vec()));
        true
    }

    /// Render's `latch_surfaces` asks, while some workspace's tiles wait for programs: whether
    /// `surface`'s commit stays pending (DS-92). It does when its window's tree is kept aside, and
    /// when its buffer has another size than the one the surface shows and its window takes a
    /// tile of a workspace that waits: a program's resize may reach the Stage commit first, tree
    /// after, and a window no output shows is latched at its commit. The surface is noted, to be
    /// queued again when a wait ends.
    pub(crate) fn latch_held(&mut self, surface: u64) -> bool {
        let Some(window) = self.surfaces.window_of(surface) else {
            return false;
        };
        let held = self.shell.sizing.trees.contains_key(&window)
            || (self.surfaces.pending_resizes(surface)
                && self.window_row(window).is_some_and(|row| {
                    self.shell
                        .sizing
                        .holds(self.shell.placements.workspace[row as usize])
                        && self.tile_eligible(row)
                }));
        if held && !self.shell.sizing.passed.contains(&surface) {
            self.shell.sizing.passed.push(surface);
        }
        held
    }

    /// Workspace `ws`'s wait ended: the trees kept for its windows go through, and the commits
    /// that stayed pending are latched by the next frame — the one that shows every member in its
    /// slot.
    pub(crate) fn release_window_trees(&mut self, ws: u8) {
        if self.shell.sizing.trees.is_empty() && self.shell.sizing.passed.is_empty() {
            return;
        }
        let windows: Vec<WindowId> = self
            .shell
            .sizing
            .trees
            .iter()
            .filter(|(_, t)| t.0 == ws)
            .map(|(&w, _)| w)
            .collect();
        for window in windows {
            let Some((_, size, tree)) = self.shell.sizing.trees.remove(&window) else {
                continue;
            };
            self.set_window_tree(window, size, &tree);
        }
        let passed = std::mem::take(&mut self.shell.sizing.passed);
        self.surfaces.to_latch.extend(passed);
    }

    /// Row `row`'s window unmapped: nothing is asked of it or waits for it any more.
    pub(crate) fn sizing_forget(&mut self, row: Row) {
        if let Some(ContentRef::Window(window)) = self.shell.placements.content.get(row as usize) {
            self.shell.sizing.trees.remove(window);
        }
        for ws in self.shell.sizing.forget(row) {
            self.shell.sizing.held.remove(&ws);
            self.place_members(ws);
        }
    }

    /// Layout transactions begun so far, and those among them that ended at their deadline.
    pub fn layout_transactions(&self) -> [u64; 2] {
        self.shell.sizing.counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_asked_in_whole_pixels() {
        assert_eq!(whole([629.333, 0.2]), [629.0, 1.0]);
        assert_eq!(whole([948.5, 1032.0]), [949.0, 1032.0]);
    }

    #[test]
    fn a_window_that_goes_ends_the_waits_it_was_the_last_of() {
        let mut s = Sizing::default();
        s.held.insert(
            3,
            Held {
                waiting: vec![(7, 1, 10), (8, 2, 10)],
            },
        );
        s.held.insert(
            4,
            Held {
                waiting: vec![(7, 1, 10)],
            },
        );
        assert_eq!(s.forget(7), vec![4], "workspace 4 waited for it alone");
        assert_eq!(s.held[&3].waiting, vec![(8, 2, 10)]);
    }
}
