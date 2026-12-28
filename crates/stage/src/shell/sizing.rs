use crate::host::Host;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use crate::stage::input::{Grab, ProgramEv};
use crate::surfaces::TreeSurface;
use crate::time::{Ns, now_ns};
use lince_scene::PlacementFlags;
use lince_wire::WindowId;
use std::collections::HashMap;

pub const TRANSACTION_NS: Ns = 150_000_000;

const ASK_EVERY_NS: Ns = 16_666_667;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct WindowStates {
    pub tiled: bool,
    pub maximised: bool,
    pub fullscreen: bool,
    pub resizing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reply {
    Pending,
    Restoring,
    Committed([f32; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ask {
    serial: u32,
    size: [f32; 2],
    states: WindowStates,
    reply: Reply,
    corner: [f64; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Held {
    waiting: Vec<(Row, u32, Ns)>,
}

#[derive(Debug, Default)]
pub(crate) struct Sizing {
    asks: HashMap<Row, Ask>,
    next_serial: u32,
    due: Vec<(Row, [f32; 2], [f64; 2])>,
    due_at: Option<Ns>,
    next_drag_ask: Ns,
    held: HashMap<u8, Held>,
    counts: [u64; 2],
    trees: HashMap<WindowId, (u8, [f32; 2], Vec<TreeSurface>)>,
    passed: Vec<u64>,
}

impl Sizing {
    pub fn asked(&self, row: Row) -> Option<[f32; 2]> {
        self.asks.get(&row).map(|a| a.size)
    }

    pub fn holds(&self, ws: u8) -> bool {
        self.held.contains_key(&ws)
    }

    pub fn release(&mut self, ws: u8) {
        self.held.remove(&ws);
    }

    #[inline]
    pub fn transacting(&self) -> bool {
        !self.held.is_empty()
    }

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

fn whole(size: [f32; 2]) -> [f32; 2] {
    [size[0].round().max(1.0), size[1].round().max(1.0)]
}

impl<H: Host> Stage<H> {
    pub fn set_window_limits(&mut self, window: WindowId, limits: [[i32; 2]; 2]) {
        let Some(w) = self.surfaces.windows.get_mut(window as usize) else {
            return;
        };
        if w.mapped && w.limits != limits {
            w.limits = limits;
            let row = w.row;
            let ws = self.row_workspace(row);
            self.shell.tiling.touch(ws);
        }
    }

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

    pub(crate) fn ask_window(&mut self, row: Row, size: [f32; 2], corner: [f64; 2]) -> Option<u32> {
        let ContentRef::Window(window) = *self.shell.placements.content.get(row as usize)? else {
            return None;
        };
        let mut size = whole(size);
        let states = self.window_states(row);
        if states.tiled && !states.fullscreen {
            let [min, max] = self.surfaces.windows[window as usize].limits;
            for axis in 0..2 {
                if max[axis] > 0 {
                    size[axis] = size[axis].min(max[axis] as f32);
                }
                size[axis] = size[axis].max(min[axis] as f32);
            }
        }
        let h = self.shell.placements.half_ext[row as usize];
        let sizing = &mut self.shell.sizing;
        let own = whole(
            sizing
                .trees
                .get(&window)
                .map_or([2.0 * h[0], 2.0 * h[1]], |t| t.1),
        );
        let reply = match sizing.asks.get_mut(&row) {
            Some(a)
                if a.size == size
                    && a.states == states
                    && !matches!(a.reply, Reply::Committed(got) if got != own) =>
            {
                a.corner = corner;
                return (!matches!(a.reply, Reply::Committed(_))).then_some(a.serial);
            }
            Some(a)
                if states == WindowStates::default()
                    && (a.states.tiled || a.states.maximised || a.states.fullscreen) =>
            {
                Reply::Restoring
            }
            None if states == WindowStates::default() && own == size => {
                sizing.asks.insert(
                    row,
                    Ask {
                        serial: 0,
                        size,
                        states,
                        reply: Reply::Committed(own),
                        corner,
                    },
                );
                return None;
            }
            _ => Reply::Pending,
        };
        sizing.next_serial = sizing.next_serial.wrapping_add(1).max(1);
        let serial = sizing.next_serial;
        sizing.asks.insert(
            row,
            Ask {
                serial,
                size,
                states,
                reply,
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

    pub(crate) fn resize_window_row(&mut self, row: Row, size: [f32; 2], centre: [f64; 2]) {
        let s = f64::from(self.shell.placements.resolved[row as usize].scale);
        let corner = [
            centre[0] - f64::from(size[0]) * 0.5 * s,
            centre[1] - f64::from(size[1]) * 0.5 * s,
        ];
        self.window_to_corner(row, corner);
        self.shell.sizing.due.retain(|d| d.0 != row);
        if self.window_states(row).resizing {
            let sizing = &mut self.shell.sizing;
            sizing.due.push((row, size, corner));
            sizing.due_at = Some(sizing.next_drag_ask);
        } else {
            self.ask_window(row, size, corner);
        }
    }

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

    pub(crate) fn window_moved(&mut self, row: Row, x: f64, y: f64) {
        if let Some(a) = self.shell.sizing.asks.get_mut(&row) {
            let p = self.shell.placements.resolved[row as usize].pos;
            a.corner = [a.corner[0] + x - p[0], a.corner[1] + y - p[1]];
        }
    }

    pub(crate) fn wanted_size(&self, row: Row) -> [f32; 2] {
        self.wanted_box(row).1
    }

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
            Some(a) if !matches!(a.reply, Reply::Committed(_)) => from(a.size, a.corner),
            _ => own,
        }
    }

    pub(crate) fn flush_window_asks(&mut self, force: bool) {
        if force {
            self.shell.sizing.next_drag_ask = 0;
        }
        let Some(at) = self.shell.sizing.due_at else {
            return;
        };
        if !force {
            let now = now_ns();
            if now < at {
                return;
            }
            let period = self
                .outputs
                .get(self.seat.output)
                .map_or(ASK_EVERY_NS, |o| o.desc.period_ns.clamp(1, ASK_EVERY_NS));
            self.shell.sizing.next_drag_ask = now.saturating_add(period);
        }
        self.shell.sizing.due_at = None;
        for (row, size, corner) in std::mem::take(&mut self.shell.sizing.due) {
            self.ask_window(row, size, corner);
        }
    }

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

    pub fn window_configured(&mut self, window: WindowId, serial: u32) -> bool {
        let Some(row) = self.window_row(window) else {
            return false;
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
            return false;
        };
        if a.reply == Reply::Restoring {
            let (centre, size) = self.wanted_box(row);
            self.shell.sizing.asks.remove(&row);
            self.move_row(row, centre[0], centre[1]);
            return whole(got) != size;
        }
        a.reply = Reply::Committed(whole(got));
        let corner = a.corner;
        let canvas = self.row_workspace(row);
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
            None if self.tiled_member(row)
                && self.row_fill(row).is_none()
                && !resizing
                && !self.shell.sizing.holds(canvas) =>
            {
                self.place_members(canvas)
            }
            None => self.window_to_corner(row, corner),
        }
        false
    }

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

    pub(crate) fn sizing_deadline(&self) -> Option<Ns> {
        let s = &self.shell.sizing;
        s.held
            .values()
            .flat_map(|h| h.waiting.iter().map(|w| w.2))
            .chain(s.due_at)
            .min()
    }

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

    pub(crate) fn sizing_forget(&mut self, row: Row) {
        if let Some(ContentRef::Window(window)) = self.shell.placements.content.get(row as usize) {
            self.shell.sizing.trees.remove(window);
        }
        for ws in self.shell.sizing.forget(row) {
            self.shell.sizing.held.remove(&ws);
            self.place_members(ws);
        }
    }

    pub fn layout_transactions(&self) -> [u64; 2] {
        self.shell.sizing.counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_first_drag_size_is_due_now_and_a_final_size_supersedes_a_queued_drag() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;

        let (ends, _content, _dynamics) = lince_wire::channels().expect("channels");
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let window = s
                .map_window(ws, Pose::flat(0.0, 0.0), [100.0; 2], &[])
                .unwrap();
            let row = s.window_row(window).unwrap();
            s.seat.resizing.push((row, view, [0.0; 2], [100.0; 2]));
            s.resize_window_row(row, [300.0, 100.0], [100.0, 0.0]);
            assert_eq!(s.sizing_deadline(), Some(0));
            s.flush_window_asks(false);
            assert_eq!(s.shell.sizing.asked(row), Some([300.0, 100.0]));
            s.resize_window_row(row, [400.0, 100.0], [150.0, 0.0]);
            s.seat.resizing.clear();
            s.resize_window_row(row, [200.0, 100.0], [50.0, 0.0]);
            s.flush_window_asks(true);
            assert_eq!(s.shell.sizing.asked(row), Some([200.0, 100.0]));
        })
        .expect("stage");
        stage.stop().expect("clean stop");
    }

    #[test]
    fn a_size_is_asked_in_whole_pixels() {
        assert_eq!(whole([629.333, 0.2]), [629.0, 1.0]);
        assert_eq!(whole([948.5, 1032.0]), [949.0, 1032.0]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replay_restores_a_selected_window_in_either_order_before_its_next_commit() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;
        use lince_scene::{Pid, PlacementValue, SceneOp, WorldPos};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let pid = Pid::generate();
            let window = s
                .map_window(ws, Pose::flat(0., 0.), [1434., 907.], &[])
                .unwrap();
            let row = s.window_row(window).unwrap();
            s.set_window_pid(window, pid);
            s.select_rows(&[row]);
            for (reverse, size) in [(false, [900., 600.]), (true, [840., 490.])] {
                s.resize_window_row(row, [1200., 750.], [-100., -83.]);
                let mut edits = [
                    SceneOp::SetPlacement {
                        pid,
                        value: PlacementValue::Natural(size),
                    },
                    SceneOp::SetPlacement {
                        pid,
                        value: PlacementValue::Pos(WorldPos::from_units([40., 25., 0.])),
                    },
                ];
                if reverse {
                    edits.reverse();
                }
                assert!(s.replay(&edits).skipped.is_empty());
                assert_eq!(s.wanted_box(row), ([40., 25.], size));
                let serial = s.shell.sizing.asks[&row].serial;
                s.shell.workspaces[ws as usize].marks.dirty = false;
                s.set_window_tree(window, size, &[]);
                s.window_configured(window, serial);
                assert!(s.shell.workspaces[ws as usize].marks.dirty);
                assert_eq!(s.wanted_box(row), ([40., 25.], size));
            }
        })
        .unwrap();
        stage.stop().unwrap();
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
