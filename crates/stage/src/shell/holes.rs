//! Workspace holes (render's DR-110; the old `topology/holes.rs` and `holes/backgrounds.rs`).
//!
//! An Area may be a hole: through it the user sees the workspace behind the one the Area is on —
//! that workspace's background and its items, at the same world coordinates and zoom, so both
//! workspaces line up. Content asks for one with `ShellRequest::Hole` (the element, the workspace
//! behind, the part of the element's box that is open). The Stage shows it with one more view of
//! the output, as it shows a live preview (DS-76) and a slide's strip (DS-55):
//!
//! - **Where.** The open part of the element's box as the canvas view that shows the element
//!   maps it to the output, rounded inwards and cut by that view's rectangle. Followed twice: once
//!   a turn ([`Stage::place_holes`]: the view is put on its output, moved or taken off) and once
//!   a frame, after the canvas view took its camera for that frame ([`Stage::aim_hole`]), so the
//!   hole never lags the Area in a pan, a zoom or a drag.
//! - **What.** The lower workspace through the canvas view's camera, moved by the difference of
//!   the two rectangles' centres ([`camera_through`]): a world point shows at the same pixel in
//!   both. The view's kind is [`ViewKind::Hole`]: it draws its workspace's background, asks
//!   Content for its rows like any view (they are built), and takes the canvas view's motion
//!   state, so its text is drawn by the same path.
//! - **Below the canvas.** The view is listed just below the canvas view, so the upper
//!   workspace's items lie over it as they lie over the canvas; the canvas view leaves its own
//!   background out of the hole's rectangle (`stage/compose.rs`, `record`). No new GPU path: a
//!   view in a rectangle with its grid and its draw list, as a strip is.
//! - **The pointer.** The upper workspace is hit first; where nothing of it is at the point —
//!   the inside of an Area is canvas — an item the hole shows takes it (`stage/input.rs`,
//!   `hit_with`). The hole's empty background stays the canvas above: a pan or a zoom begun
//!   there moves the main view.
//! - **Never the canvas of its output.** `View::is_overlay` answers true and `View::preview` is
//!   set: every lookup of "the canvas view of an output" and of "the view that shows a
//!   workspace" passes it by.
//!
//! A rectangle only: a view has no clip, so a round or drawn Area's hole is the rectangle Content
//! gives inside its outline. At most [`MAX_HOLES_PER_OUTPUT`] holes show on one output; the views
//! of an output are few (`MAX_VIEWS_PER_OUTPUT`).
//!
//! Cost: O(holes) once a turn and once a frame while any exists, nothing otherwise.

use crate::geom::{DRect, IRect};
use crate::host::Host;
use crate::shell::placements::pl_flags;
use crate::shell::view::{FlatCamera, ViewKind};
use crate::stage::Stage;
use lince_wire::ItemId;

/// Holes shown on one output at once: each is a view of the output, and those are few.
pub const MAX_HOLES_PER_OUTPUT: usize = 2;
/// A hole narrower or lower than this on the output, device px, is not shown.
pub const MIN_HOLE_PX: i32 = 4;

/// A hole Content asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HoleRec {
    pub item: ItemId,
    /// The workspace seen through it.
    pub workspace: u8,
    /// The open part of the element's box: x, y, w, h as fractions of it.
    pub part: [f32; 4],
    /// Its view while it is on an output, that output, and the canvas view it lies under.
    pub view: Option<(u32, usize, u32)>,
}

/// The holes and the views kept for them.
#[derive(Debug, Default)]
pub(crate) struct Holes {
    pub list: Vec<HoleRec>,
    /// Hole views off every output, kept for the next hole.
    pub free: Vec<u32>,
}

/// The device rectangle of the open part `part` (fractions of the box) of world rectangle
/// `bounds`, as a view with `camera` in `target` at `px_per_logical` shows it: rounded inwards (a
/// hole never passes its Area's edge), cut by `target`, and of the same parity as `target` on
/// each axis, so the hole's camera — the view's, moved by half the difference of the two
/// rectangles — stays on whole device px where the view's is and its text stays exact. `None`
/// when the camera is rotated or the result is smaller than [`MIN_HOLE_PX`] on a side.
pub(crate) fn opening(
    bounds: DRect,
    part: [f32; 4],
    camera: &FlatCamera,
    target: IRect,
    px_per_logical: f32,
) -> Option<IRect> {
    let ppu = camera.zoom * f64::from(px_per_logical);
    if camera.rot != 0.0 || !(ppu.is_finite() && ppu > 0.0) || target.is_empty() {
        return None;
    }
    let f = |v: f32| {
        if v.is_finite() {
            f64::from(v.clamp(0.0, 1.0))
        } else {
            0.0
        }
    };
    let (fx0, fy0) = (f(part[0]), f(part[1]));
    let (fx1, fy1) = ((fx0 + f(part[2])).min(1.0), (fy0 + f(part[3])).min(1.0));
    let (w, h) = (bounds.x1 - bounds.x0, bounds.y1 - bounds.y0);
    let (cx, cy) = (
        f64::from(target.x0) + f64::from(target.width()) * 0.5,
        f64::from(target.y0) + f64::from(target.height()) * 0.5,
    );
    let x0 = ((bounds.x0 + w * fx0 - camera.centre[0]) * ppu + cx).ceil();
    let y0 = ((bounds.y0 + h * fy0 - camera.centre[1]) * ppu + cy).ceil();
    let x1 = ((bounds.x0 + w * fx1 - camera.centre[0]) * ppu + cx).floor();
    let y1 = ((bounds.y0 + h * fy1 - camera.centre[1]) * ppu + cy).floor();
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let cut = |v: f64, lo: i32, hi: i32| v.clamp(f64::from(lo), f64::from(hi)) as i32;
    let mut r = IRect::new(
        cut(x0, target.x0, target.x1),
        cut(y0, target.y0, target.y1),
        cut(x1, target.x0, target.x1),
        cut(y1, target.y0, target.y1),
    );
    let odd = |a0: i32, a1: i32, b0: i32, b1: i32| {
        (i64::from(a0) + i64::from(a1) - i64::from(b0) - i64::from(b1)) % 2 != 0
    };
    if odd(r.x0, r.x1, target.x0, target.x1) {
        r.x1 -= 1;
    }
    if odd(r.y0, r.y1, target.y0, target.y1) {
        r.y1 -= 1;
    }
    (r.x1 - r.x0 >= MIN_HOLE_PX && r.y1 - r.y0 >= MIN_HOLE_PX).then_some(r)
}

/// The camera that shows, in `target` (a rectangle inside `full`, device px), what `camera` shows
/// there in `full`: the same mapping, its centre moved to the target's.
pub(crate) fn camera_through(
    camera: FlatCamera,
    full: IRect,
    target: IRect,
    px_per_logical: f32,
) -> FlatCamera {
    let ppu = camera.zoom * f64::from(px_per_logical.max(1e-3));
    let mid = |a: IRect| (f64::from(a.x0) + f64::from(a.x1)) * 0.5;
    let mid_y = |a: IRect| (f64::from(a.y0) + f64::from(a.y1)) * 0.5;
    FlatCamera {
        centre: [
            camera.centre[0] + (mid(target) - mid(full)) / ppu,
            camera.centre[1] + (mid_y(target) - mid_y(full)) / ppu,
        ],
        ..camera
    }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::Hole`: the part `part` of element `item`'s box shows canvas workspace
    /// `workspace` behind the element's own; `None` closes the element's hole. Refused — the
    /// element then has no hole — for an element with no placement or removed, a workspace the
    /// Stage does not have, a screen workspace, the element's own workspace and a part that is no
    /// rectangle. Shown from the next turn's input tick.
    pub fn set_hole(&mut self, item: ItemId, workspace: Option<u8>, part: [f32; 4]) {
        let at = self.shell.holes.list.iter().position(|h| h.item == item);
        let Some(ws) = workspace else {
            if let Some(k) = at {
                self.drop_hole(k);
            }
            return;
        };
        let row = self
            .item_row(item)
            .filter(|&r| self.shell.placements.flags[r as usize] & pl_flags::REMOVED == 0);
        let usable = row.is_some_and(|r| self.shell.placements.workspace[r as usize] != ws)
            && (ws as usize) < self.shell.workspaces.len()
            && !self.is_screen_workspace(ws)
            && part.iter().all(|v| v.is_finite())
            && part[2] > 0.0
            && part[3] > 0.0;
        if !usable {
            self.counters.requests_ignored += 1;
            if let Some(k) = at {
                self.drop_hole(k);
            }
            return;
        }
        match at {
            Some(k) => {
                let h = self.shell.holes.list[k];
                if h.workspace != ws
                    && let Some((v, o, _)) = h.view
                {
                    self.retire_hole_view(v, o);
                    self.shell.holes.list[k].view = None;
                }
                let h = &mut self.shell.holes.list[k];
                (h.workspace, h.part) = (ws, part);
            }
            None => self.shell.holes.list.push(HoleRec {
                item,
                workspace: ws,
                part,
                view: None,
            }),
        }
    }

    /// The hole of element `item` goes (it was removed).
    pub(crate) fn drop_holes_of(&mut self, item: ItemId) {
        while let Some(k) = self.shell.holes.list.iter().position(|h| h.item == item) {
            self.drop_hole(k);
        }
    }

    /// Hole `k` goes: its view comes off its output.
    fn drop_hole(&mut self, k: usize) {
        let h = self.shell.holes.list.swap_remove(k);
        if let Some((v, o, _)) = h.view {
            self.retire_hole_view(v, o);
        }
    }

    /// Once a turn while any hole exists: each is put on the output whose canvas shows its
    /// element, kept just below that canvas view, aimed, or taken off (nothing of it shows, or
    /// the output already shows [`MAX_HOLES_PER_OUTPUT`]). Nothing runs while there is none.
    pub(crate) fn place_holes(&mut self) {
        let mut k = 0;
        while k < self.shell.holes.list.len() {
            let h = self.shell.holes.list[k];
            if self
                .item_row(h.item)
                .is_none_or(|r| self.shell.placements.flags[r as usize] & pl_flags::REMOVED != 0)
            {
                self.drop_hole(k);
                continue;
            }
            match (h.view, self.hole_rect(&h)) {
                (Some((v, o, _)), None) => {
                    self.retire_hole_view(v, o);
                    self.shell.holes.list[k].view = None;
                }
                (Some((v, o, c)), Some((o2, c2, target))) if o == o2 && c == c2 => {
                    self.keep_hole_below(o, v, c);
                    self.aim_hole_view(v, o, c, target, true);
                }
                (Some((v, o, _)), Some((o2, c2, target))) => {
                    self.retire_hole_view(v, o);
                    self.shell.holes.list[k].view = None;
                    self.show_hole(k, o2, c2, target);
                }
                (None, Some((o, c, target))) => self.show_hole(k, o, c, target),
                (None, None) => {}
            }
            k += 1;
        }
    }

    /// How many holes show on output `o`.
    pub(crate) fn holes_on(&self, o: usize) -> usize {
        self.shell
            .holes
            .list
            .iter()
            .filter(|h| h.view.is_some_and(|(_, out, _)| out == o))
            .count()
    }

    /// Hole `k` takes a view on output `o` under canvas view `canvas`, aimed at `target` — unless
    /// the output shows as many holes as it may.
    fn show_hole(&mut self, k: usize, o: usize, canvas: u32, target: IRect) {
        if self.holes_on(o) >= MAX_HOLES_PER_OUTPUT {
            return;
        }
        let ws = self.shell.holes.list[k].workspace;
        let v = self.hole_view(o, ws, canvas);
        self.shell.holes.list[k].view = Some((v, o, canvas));
        self.aim_hole_view(v, o, canvas, target, true);
    }

    /// Where hole `h` shows now: the output, the canvas view that shows its element there and the
    /// hole's rectangle on that output. `None` while nothing of it shows: the element hidden,
    /// removed or rotated, on the workspace it would show, on no flat canvas view (a strip of a
    /// slide and a 3D view show no hole), or its open part off the view or too small.
    fn hole_rect(&self, h: &HoleRec) -> Option<(usize, u32, IRect)> {
        let row = self.item_row(h.item)?;
        let pl = &self.shell.placements;
        let i = row as usize;
        if pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 || pl.resolved[i].is_rotated()
        {
            return None;
        }
        let ws = pl.workspace[i];
        if ws == h.workspace || (h.workspace as usize) >= self.shell.workspaces.len() {
            return None;
        }
        for (o, out) in self.outputs.iter().enumerate() {
            for &v in out.views.iter().rev() {
                let view = &self.shell.views[v as usize];
                if view.kind != ViewKind::Canvas
                    || view.workspace != ws
                    || self.is_strip(v)
                    || self.is_spatial(v)
                {
                    continue;
                }
                if let Some(target) = opening(
                    pl.bounds(row),
                    h.part,
                    &view.camera,
                    view.target,
                    view.px_per_logical,
                ) {
                    return Some((o, v, target));
                }
            }
        }
        None
    }

    /// A hole view of workspace `ws` on output `o`, just below canvas view `canvas`: one kept
    /// from an earlier hole, else a new one.
    fn hole_view(&mut self, o: usize, ws: u8, canvas: u32) -> u32 {
        let v = match self.shell.holes.free.pop() {
            Some(v) => {
                self.point_view(v, ws);
                let scale = self.outputs[o].desc.scale;
                let view = &mut self.shell.views[v as usize];
                view.output = o as u8;
                view.px_per_logical = scale;
                self.outputs[o].views.push(v);
                v
            }
            None => {
                let v = self.add_view(o, ws);
                let view = &mut self.shell.views[v as usize];
                view.kind = ViewKind::Hole;
                view.preview = true;
                v
            }
        };
        self.keep_hole_below(o, v, canvas);
        self.damage_output(o);
        v
    }

    /// Hole view `v` of output `o` is listed just below canvas view `canvas` (the views of an
    /// output are drawn bottom up): moved there when something listed it elsewhere.
    fn keep_hole_below(&mut self, o: usize, v: u32, canvas: u32) {
        let Some(out) = self.outputs.get_mut(o) else {
            return;
        };
        let (Some(at), Some(top)) = (
            out.views.iter().position(|&x| x == v),
            out.views.iter().position(|&x| x == canvas),
        ) else {
            return;
        };
        if at < top
            && out.views[at + 1..top]
                .iter()
                .all(|&x| self.shell.views[x as usize].is_hole())
        {
            return;
        }
        out.views.remove(at);
        let top = out.views.iter().position(|&x| x == canvas).unwrap_or(0);
        out.views.insert(top, v);
        self.damage_output(o);
    }

    /// Takes hole view `v` off output `o` and keeps it for the next hole: it forgets what it
    /// saw, what it asked Content for is asked for no more than the views still showing its
    /// workspace ask, its pack and draw list go, and its workspace may be shown by no view now
    /// (DS-66).
    fn retire_hole_view(&mut self, v: u32, o: usize) {
        if let Some(out) = self.outputs.get_mut(o) {
            out.views.retain(|&x| x != v);
        }
        let ws = self.shell.views[v as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
            w.shown_by.retain(|&x| x != v);
        }
        self.note_unshown(ws);
        let asked = self.shell.views[v as usize].reset();
        self.withdraw_demand(&asked);
        let pack = std::mem::replace(&mut self.packs[v as usize], lince_wire::ArenaRange::EMPTY);
        if !pack.is_empty() {
            self.retire_stage_range(pack);
        }
        self.lists[v as usize] = crate::scene::drawlist::DrawList::default();
        self.shell.holes.free.push(v);
        self.damage_output(o);
    }

    /// Points hole view `v` of output `o` at `target` through canvas view `canvas`'s camera: the
    /// two workspaces line up, and the hole takes the canvas view's scale and motion state (a
    /// zoom or a pan of the canvas is one of the hole). The output is redrawn when its rectangle
    /// or its camera changed; `wake`: outside a frame, so the output's clock is told too.
    fn aim_hole_view(&mut self, v: u32, o: usize, canvas: u32, target: IRect, wake: bool) {
        let main = &self.shell.views[canvas as usize];
        let (camera, ppl, scaled, moved) = (
            camera_through(main.camera, main.target, target, main.px_per_logical),
            main.px_per_logical,
            main.last_scale_change_ns,
            main.last_move_ns,
        );
        let view = &mut self.shell.views[v as usize];
        view.px_per_logical = ppl;
        view.last_scale_change_ns = scaled;
        view.last_move_ns = moved;
        if view.target == target && view.camera == camera {
            return;
        }
        if view.target.width() != target.width() || view.target.height() != target.height() {
            view.placements_changed = true;
        }
        view.target = target;
        view.camera = camera;
        if wake {
            self.damage_output(o);
        } else if let Some(out) = self.outputs.get_mut(o) {
            out.damage.add_full();
        }
    }

    /// Compose, before hole view `v` is classified for a frame and after the canvas view above it
    /// took its camera for that frame: the hole is aimed where its element shows now. False when
    /// nothing of it shows in this frame (the view is left out of it; the next turn's
    /// [`Stage::place_holes`] takes it off).
    pub(crate) fn aim_hole(&mut self, v: u32) -> bool {
        let Some(h) = self
            .shell
            .holes
            .list
            .iter()
            .copied()
            .find(|h| h.view.is_some_and(|(view, ..)| view == v))
        else {
            return false;
        };
        let Some((_, o, canvas)) = h.view else {
            return false;
        };
        match self.hole_rect(&h) {
            Some((o2, c2, target)) if o2 == o && c2 == canvas => {
                self.aim_hole_view(v, o, canvas, target, false);
                true
            }
            _ => false,
        }
    }

    /// The hole view of output `o` under device point `pos`: the topmost one whose rectangle
    /// holds it.
    pub(crate) fn hole_view_at(&self, o: usize, pos: [f64; 2]) -> Option<u32> {
        if self.shell.holes.list.is_empty() {
            return None;
        }
        let (x, y) = (pos[0].floor() as i32, pos[1].floor() as i32);
        self.outputs.get(o)?.views.iter().rev().copied().find(|&v| {
            let view = &self.shell.views[v as usize];
            view.is_hole()
                && x >= view.target.x0
                && x < view.target.x1
                && y >= view.target.y0
                && y < view.target.y1
        })
    }

    /// The holes the Stage holds (tests): each element with the workspace seen through it and,
    /// while it shows, its view and its rectangle on the output.
    #[allow(
        clippy::type_complexity,
        reason = "each hole's element, workspace and, while it shows, view and rectangle"
    )]
    pub fn holes_probe(&self) -> Vec<(ItemId, u8, Option<(u32, IRect)>)> {
        self.shell
            .holes
            .list
            .iter()
            .map(|h| {
                (
                    h.item,
                    h.workspace,
                    h.view
                        .map(|(v, ..)| (v, self.shell.views[v as usize].target)),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(x: f64, y: f64, zoom: f64) -> FlatCamera {
        FlatCamera {
            centre: [x, y],
            zoom,
            rot: 0.0,
        }
    }

    #[test]
    fn a_hole_is_its_areas_box_on_the_output_rounded_inwards() {
        let target = IRect::from_size(800, 600);
        let whole = [0.0, 0.0, 1.0, 1.0];
        let r = opening(
            DRect {
                x0: 100.0,
                y0: 100.0,
                x1: 300.0,
                y1: 200.0,
            },
            whole,
            &cam(400.0, 300.0, 1.0),
            target,
            1.0,
        );
        assert_eq!(r, Some(IRect::new(100, 100, 300, 200)));
        let r = opening(
            DRect {
                x0: 100.4,
                y0: 100.6,
                x1: 300.7,
                y1: 200.2,
            },
            whole,
            &cam(400.0, 300.0, 1.0),
            target,
            1.0,
        )
        .expect("shown");
        assert!(
            r.x0 >= 101 && r.y0 >= 101 && r.x1 <= 300 && r.y1 <= 200,
            "{r:?}"
        );
        assert_eq!((r.x0 + r.x1) % 2, 0);
        assert_eq!((r.y0 + r.y1) % 2, 0);
        let r = opening(
            DRect {
                x0: 100.0,
                y0: 100.0,
                x1: 300.0,
                y1: 200.0,
            },
            [0.25, 0.25, 0.5, 0.5],
            &cam(400.0, 300.0, 1.0),
            target,
            1.0,
        );
        assert_eq!(r, Some(IRect::new(150, 125, 250, 175)));
        let r = opening(
            DRect {
                x0: -100.0,
                y0: 100.0,
                x1: 100.0,
                y1: 200.0,
            },
            whole,
            &cam(400.0, 300.0, 1.0),
            target,
            1.0,
        );
        assert_eq!(r, Some(IRect::new(0, 100, 100, 200)));
        assert_eq!(
            opening(
                DRect {
                    x0: 900.0,
                    y0: 100.0,
                    x1: 1000.0,
                    y1: 200.0
                },
                whole,
                &cam(400.0, 300.0, 1.0),
                target,
                1.0
            ),
            None
        );
        assert_eq!(
            opening(
                DRect {
                    x0: 100.0,
                    y0: 100.0,
                    x1: 102.0,
                    y1: 200.0
                },
                whole,
                &cam(400.0, 300.0, 1.0),
                target,
                1.0
            ),
            None
        );
        let turned = FlatCamera {
            rot: 0.3,
            ..cam(400.0, 300.0, 1.0)
        };
        assert_eq!(
            opening(
                DRect {
                    x0: 100.0,
                    y0: 100.0,
                    x1: 300.0,
                    y1: 200.0
                },
                whole,
                &turned,
                target,
                1.0
            ),
            None
        );
    }

    #[test]
    fn both_workspaces_line_up_through_a_hole() {
        let (full, target) = (IRect::from_size(800, 600), IRect::new(100, 100, 300, 200));
        let main = cam(400.0, 300.0, 1.0);
        let through = camera_through(main, full, target, 1.0);
        assert_eq!(through.centre, [200.0, 150.0]);
        assert_eq!(through.zoom, main.zoom);
        let device = |c: &FlatCamera, t: IRect, world: [f64; 2]| {
            [
                (world[0] - c.centre[0]) * c.zoom + f64::from(t.x0 + t.x1) * 0.5,
                (world[1] - c.centre[1]) * c.zoom + f64::from(t.y0 + t.y1) * 0.5,
            ]
        };
        assert_eq!(
            device(&main, full, [150.0, 130.0]),
            device(&through, target, [150.0, 130.0])
        );
        let main = cam(10.0, -20.0, 2.0);
        let through = camera_through(main, full, target, 2.0);
        let device = |c: &FlatCamera, t: IRect, world: [f64; 2]| {
            [
                (world[0] - c.centre[0]) * c.zoom * 2.0 + f64::from(t.x0 + t.x1) * 0.5,
                (world[1] - c.centre[1]) * c.zoom * 2.0 + f64::from(t.y0 + t.y1) * 0.5,
            ]
        };
        let (a, b) = (
            device(&main, full, [33.0, 7.0]),
            device(&through, target, [33.0, 7.0]),
        );
        assert!(
            (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9,
            "{a:?} {b:?}"
        );
    }
}
