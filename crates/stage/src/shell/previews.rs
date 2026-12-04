//! Live previews of workspaces in rectangles of an output (design: `05t` §8 "several views of one
//! scene", `05ac` §3 Overview's cards; DECISIONS.md DS-76).
//!
//! An element (Overview) asks for a workspace to show in a rectangle of one of its nodes
//! (`ShellRequest::Preview`). The Stage shows it with a view of that workspace — the slide's strip
//! machinery (DS-55): an ordinary view of a rectangle of the output, put on and taken off, one
//! visible list and one command list over the same chunks and tables:
//!
//! - **Where.** The node's rectangle as the element shows it on its output, cut by the clip the
//!   element names (a scrolled list's viewport) and by the output; placed again once a turn while
//!   any preview exists, so it follows the element as it moves and scrolls. Taken off while
//!   nothing of it shows (scrolled away, the element hidden), put back when it shows; its view is
//!   kept for the next preview, as the strip's is.
//! - **What.** The workspace's whole content with a margin, fitted into the rectangle when the
//!   preview is first shown and when the rectangle's size changes (not when its rows move: they
//!   move inside the preview, live). The part of the rectangle that shows keeps the fitted camera's
//!   mapping, so a card scrolled half out shows half its preview, not a smaller one.
//! - **Nothing built.** The view asks Content for nothing (`View::preview`: no demand), so rows are
//!   drawn as they already are: built content, summaries, the Stage's own labelled boxes.
//! - **Above the screen layer.** Listed after the output's other views, drawn over the element
//!   with no background of its own; never hit — presses reach the element under it (Overview's
//!   buttons over the items). Overlay-kind, so no canvas lookup takes it for the output's canvas.
//!
//! Cost: O(previews) once a turn while any exists, nothing otherwise; fitting is O(rows of the
//! workspace), once per preview shown or resized.

use crate::geom::{DRect, IRect};
use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::shell::view::{FlatCamera, ViewKind};
use crate::stage::Stage;
use lince_wire::ItemId;
use lince_wire::screen::CoverRect;

/// The share of the rectangle left free around the fitted content, each side.
pub const PREVIEW_MARGIN: f64 = 0.05;
/// Previews one output shows at once (Overview's cards in view); one more that would show waits
/// off the output until one of them leaves. The output's frame draws this many views on top of
/// its canvas, screen layer and the split's upper half (`stage::compose`'s views per output), so a
/// preview never pushes the upper half — Overview itself — out of the frame.
pub const MAX_SHOWN: usize = 8;

/// A preview an element asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewRec {
    pub item: ItemId,
    pub key: u32,
    /// The node and the rectangle in its space (logical px), as a hit region names them, and the
    /// clip slot that cuts it (0: none).
    pub slot: u32,
    pub rect: [f32; 4],
    pub clip: u32,
    pub workspace: u8,
    /// Its view while it is on an output, and that output.
    pub view: Option<(u32, usize)>,
    /// The camera fitted for the whole rectangle (device px), and that rectangle's size.
    pub fitted: Option<(FlatCamera, [i32; 2])>,
    /// The part of the workspace it shows (`ShellRequest::PreviewPart`: x, y, w, h in world
    /// units), built; `None`: the whole content, as it is.
    pub part: Option<[f32; 4]>,
}

/// The previews and the views kept for them.
#[derive(Debug, Default)]
pub(crate) struct Previews {
    pub list: Vec<PreviewRec>,
    /// Preview views off every output, kept for the next preview.
    pub free: Vec<u32>,
    /// Per output, its screen layer's split while previews show there (DS-77).
    pub splits: Vec<Option<Split>>,
    /// Upper views off every output, kept for the next split.
    pub free_uppers: Vec<u32>,
    /// The workspace whose preview a program's drag rests over, the output, and since when
    /// (DS-116).
    pub drag_hover: Option<(u8, usize, crate::time::Ns)>,
    /// How long a drag rests over a preview before its workspace opens, ns, when the Program set
    /// it (DS-116).
    pub hover_delay: Option<crate::time::Ns>,
}

/// An output's screen layer split around the element its previews draw above (DS-77): the lower
/// view (the screen layer itself) shows the rows stacked at or below `owner`, the previews come
/// next, and the upper view shows the rows above `owner` — so whatever is stacked above the
/// element (its buttons, a tooltip, a menu, a dialog) is drawn above its previews.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Split {
    pub owner: Row,
    pub lower: u32,
    pub upper: u32,
}

/// The intersection of two rectangles (x, y, w, h), when they overlap.
fn meet(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// The device rectangle of a logical one on an output of `scale`, its edges on whole px.
fn device(r: [f32; 4], scale: f32) -> IRect {
    let s = scale.max(1e-3);
    IRect::new(
        (r[0] * s).round() as i32,
        (r[1] * s).round() as i32,
        ((r[0] + r[2]) * s).round() as i32,
        ((r[1] + r[3]) * s).round() as i32,
    )
}

/// The camera that fits world rectangle `content` (none: an empty workspace) into a rectangle of
/// `size` device px on an output of `px_per_logical`, with [`PREVIEW_MARGIN`] free on each side.
pub(crate) fn fit(content: Option<DRect>, size: [i32; 2], px_per_logical: f32) -> FlatCamera {
    let Some(c) = content else {
        return FlatCamera::default();
    };
    let (w, h) = (f64::from(size[0].max(1)), f64::from(size[1].max(1)));
    let (cw, ch) = ((c.x1 - c.x0).max(1.0), (c.y1 - c.y0).max(1.0));
    let ppu = (w / cw).min(h / ch) * (1.0 - 2.0 * PREVIEW_MARGIN);
    let zoom = (ppu / f64::from(px_per_logical.max(1e-3))).clamp(
        crate::input::camera::ZOOM_MIN,
        crate::input::camera::ZOOM_MAX,
    );
    FlatCamera {
        centre: [(c.x0 + c.x1) * 0.5, (c.y0 + c.y1) * 0.5],
        zoom,
        rot: 0.0,
    }
}

/// The camera that fits world rectangle `part` (x, y, w, h) into a rectangle of `size` device px
/// on an output of `px_per_logical` with no margin, never enlarged past zoom 1 (the old store's
/// miniatures: a component scaled down into its box, centred).
pub(crate) fn fit_part(part: [f32; 4], size: [i32; 2], px_per_logical: f32) -> FlatCamera {
    let ppl = f64::from(px_per_logical.max(1e-3));
    let (w, h) = (
        f64::from(size[0].max(1)) / ppl,
        f64::from(size[1].max(1)) / ppl,
    );
    let (pw, ph) = (f64::from(part[2]).max(1e-3), f64::from(part[3]).max(1e-3));
    let zoom = (w / pw).min(h / ph).min(1.0).clamp(
        crate::input::camera::ZOOM_MIN,
        crate::input::camera::ZOOM_MAX,
    );
    FlatCamera {
        centre: [f64::from(part[0]) + pw * 0.5, f64::from(part[1]) + ph * 0.5],
        zoom,
        rot: 0.0,
    }
}

/// The camera that shows, in `target` (part of the whole rectangle `full`, device px), what
/// `camera` shows there in `full`: the same mapping, its centre moved to the target's.
fn camera_for_part(
    camera: FlatCamera,
    full: IRect,
    target: IRect,
    px_per_logical: f32,
) -> FlatCamera {
    let ppu = camera.zoom * f64::from(px_per_logical.max(1e-3));
    let d = |a: IRect| (f64::from(a.x0 + a.x1) * 0.5, f64::from(a.y0 + a.y1) * 0.5);
    let ((fx, fy), (tx, ty)) = (d(full), d(target));
    FlatCamera {
        centre: [
            camera.centre[0] + (tx - fx) / ppu,
            camera.centre[1] + (ty - fy) / ppu,
        ],
        ..camera
    }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::Preview`: workspace `workspace` shown live in the rectangle `rect` of inner
    /// slot `slot` of element `item`, cut by clip `clip` (0: none); `None` takes preview `key` of
    /// the element away. Refused for a workspace the Stage does not have, a screen workspace and
    /// an element that has no placement or was removed. Placed at the next turn's input tick.
    pub fn set_preview(
        &mut self,
        item: ItemId,
        key: u32,
        slot: u32,
        rect: [f32; 4],
        clip: u32,
        workspace: Option<u8>,
    ) {
        let at = self
            .shell
            .previews
            .list
            .iter()
            .position(|p| p.item == item && p.key == key);
        let Some(ws) = workspace else {
            if let Some(k) = at {
                self.drop_preview(k);
            }
            return;
        };
        let usable = self
            .item_row(item)
            .is_some_and(|r| self.shell.placements.flags[r as usize] & pl_flags::REMOVED == 0);
        if !usable
            || (ws as usize) >= self.shell.workspaces.len()
            || self.is_screen_workspace(ws)
            || !rect.iter().all(|v| v.is_finite())
            || rect[2] <= 0.0
            || rect[3] <= 0.0
        {
            self.counters.requests_ignored += 1;
            return;
        }
        match at {
            Some(k) => {
                let p = &mut self.shell.previews.list[k];
                if p.workspace != ws {
                    if let Some((v, o)) = p.view.take() {
                        self.retire_preview_view(v, o);
                    }
                    let p = &mut self.shell.previews.list[k];
                    p.workspace = ws;
                    p.fitted = None;
                }
                let p = &mut self.shell.previews.list[k];
                (p.slot, p.rect, p.clip) = (slot, rect, clip);
            }
            None => self.shell.previews.list.push(PreviewRec {
                item,
                key,
                slot,
                rect,
                clip,
                workspace: ws,
                view: None,
                fitted: None,
                part: None,
            }),
        }
    }

    /// `ShellRequest::PreviewPart`: preview `key` of element `item` shows only `part` of its
    /// workspace (world units), fitted to it with no margin and never enlarged past zoom 1, and
    /// its view asks Content for the rows it shows, Live (the store's miniatures). Ignored for a
    /// preview not asked for, or a part that is not a finite rectangle.
    pub fn set_preview_part(&mut self, item: ItemId, key: u32, part: [f32; 4]) {
        let Some(k) = self
            .shell
            .previews
            .list
            .iter()
            .position(|p| p.item == item && p.key == key)
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        if !part.iter().all(|v| v.is_finite()) || part[2] <= 0.0 || part[3] <= 0.0 {
            self.counters.requests_ignored += 1;
            return;
        }
        let p = &mut self.shell.previews.list[k];
        if p.part == Some(part) {
            return;
        }
        p.part = Some(part);
        p.fitted = None;
    }

    /// Every preview of element `item` goes (it was removed).
    pub(crate) fn drop_previews_of(&mut self, item: ItemId) {
        while let Some(k) = self.shell.previews.list.iter().position(|p| p.item == item) {
            self.drop_preview(k);
        }
    }

    /// Preview `k` goes: its view comes off its output, and the output's screen layer is whole
    /// again when it was the last there (DS-77).
    fn drop_preview(&mut self, k: usize) {
        let p = self.shell.previews.list.swap_remove(k);
        if let Some((v, o)) = p.view {
            self.retire_preview_view(v, o);
            self.update_splits();
        }
    }

    /// Once a turn while any preview exists: each is placed where its element shows its rectangle
    /// now, put on its output, moved, fitted again (its size changed) or taken off (nothing of it
    /// shows). Nothing runs while there is none.
    pub(crate) fn place_previews(&mut self) {
        let mut k = 0;
        while k < self.shell.previews.list.len() {
            let p = self.shell.previews.list[k];
            if self
                .item_row(p.item)
                .is_none_or(|r| self.shell.placements.flags[r as usize] & pl_flags::REMOVED != 0)
            {
                self.drop_preview(k);
                continue;
            }
            match (p.view, self.preview_rect(&p)) {
                (Some((v, o)), None) => {
                    self.retire_preview_view(v, o);
                    self.shell.previews.list[k].view = None;
                }
                (Some((v, o)), Some((o2, full, target))) if o == o2 => {
                    self.aim_preview(k, v, full, target)
                }
                (Some((v, o)), Some((o2, full, target))) => {
                    self.retire_preview_view(v, o);
                    let v = self.preview_view(o2, p.workspace);
                    self.shell.previews.list[k].view = Some((v, o2));
                    self.aim_preview(k, v, full, target);
                }
                (None, Some((o, _, _)))
                    if self
                        .shell
                        .previews
                        .list
                        .iter()
                        .filter(|q| q.view.is_some_and(|(_, out)| out == o))
                        .count()
                        >= MAX_SHOWN => {}
                (None, Some((o, full, target))) => {
                    let v = self.preview_view(o, p.workspace);
                    self.shell.previews.list[k].view = Some((v, o));
                    self.aim_preview(k, v, full, target);
                }
                (None, None) => {}
            }
            k += 1;
        }
        self.update_splits();
    }

    /// Each output's screen layer split around the topmost element with previews on it, or whole
    /// again with none (DS-77). Nothing runs while no split exists and no preview shows.
    fn update_splits(&mut self) {
        for o in 0..self.outputs.len() {
            let pl = &self.shell.placements;
            let owner = self
                .shell
                .previews
                .list
                .iter()
                .filter(|p| p.view.is_some_and(|(_, out)| out == o))
                .filter_map(|p| self.item_row(p.item))
                .max_by_key(|&r| pl.z_rank[r as usize]);
            let current = self.shell.previews.splits.get(o).copied().flatten();
            match (current, owner) {
                (None, None) => {}
                (Some(_), None) => self.unsplit_screen(o),
                (Some(s), Some(h))
                    if s.owner == h
                        && self.shell.views[s.lower as usize].workspace
                            == self.shell.placements.workspace[h as usize] => {}
                (_, Some(h)) => {
                    self.unsplit_screen(o);
                    self.split_screen(o, h);
                }
            }
        }
    }

    /// Splits output `o`'s screen layer around element row `owner` (DS-77): the screen layer that
    /// shows it keeps the rows at or below it, an upper view of the same workspace — one kept from
    /// an earlier split, else a new one — shows the rows above it, listed above the output's
    /// previews. Nothing when no screen layer of `o` shows the element (an element on a canvas:
    /// its previews stay above everything).
    fn split_screen(&mut self, o: usize, owner: Row) {
        let s = self.shell.placements.workspace[owner as usize];
        let Some(lower) = self.outputs[o].views.iter().copied().find(|&v| {
            let view = &self.shell.views[v as usize];
            view.is_overlay() && !view.preview && view.workspace == s
        }) else {
            return;
        };
        let upper = match self.shell.previews.free_uppers.pop() {
            Some(v) => {
                self.point_view(v, s);
                let (scale, (w, h)) = (
                    self.outputs[o].desc.scale,
                    (self.outputs[o].desc.width, self.outputs[o].desc.height),
                );
                let view = &mut self.shell.views[v as usize];
                view.output = o as u8;
                view.px_per_logical = scale;
                view.target = IRect::from_size(w, h);
                view.fit_overlay();
                self.outputs[o].views.push(v);
                v
            }
            None => {
                let v = self.add_view(o, s);
                let view = &mut self.shell.views[v as usize];
                view.kind = ViewKind::Overlay;
                view.fit_overlay();
                v
            }
        };
        for (v, up) in [(lower, false), (upper, true)] {
            let view = &mut self.shell.views[v as usize];
            view.split = Some((owner, up));
            view.placements_changed = true;
            view.list_dirty = true;
        }
        if self.shell.previews.splits.len() <= o {
            self.shell.previews.splits.resize(o + 1, None);
        }
        self.shell.previews.splits[o] = Some(Split {
            owner,
            lower,
            upper,
        });
        self.damage_output(o);
    }

    /// Output `o`'s screen layer whole again (DS-77): the upper view comes off the output, kept,
    /// and what it asked Content for is asked for no more than the views still showing it ask.
    pub(crate) fn unsplit_screen(&mut self, o: usize) {
        let Some(split) = self.shell.previews.splits.get_mut(o).and_then(Option::take) else {
            return;
        };
        let lower = &mut self.shell.views[split.lower as usize];
        lower.split = None;
        lower.placements_changed = true;
        lower.list_dirty = true;
        self.outputs[o].views.retain(|&x| x != split.upper);
        let ws = self.shell.views[split.upper as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
            w.shown_by.retain(|&x| x != split.upper);
        }
        let view = &mut self.shell.views[split.upper as usize];
        view.split = None;
        let asked = view.reset();
        self.withdraw_demand(&asked);
        let pack = std::mem::replace(
            &mut self.packs[split.upper as usize],
            lince_wire::ArenaRange::EMPTY,
        );
        if !pack.is_empty() {
            self.retire_stage_range(pack);
        }
        self.lists[split.upper as usize] = crate::scene::drawlist::DrawList::default();
        self.shell.previews.free_uppers.push(split.upper);
        self.damage_output(o);
    }

    /// Where preview `p` shows now: its output, the whole rectangle and the part of it that shows
    /// (device px) — its element's node through the view that shows the element, cut by the clip
    /// and by the output. `None` while nothing of it shows.
    fn preview_rect(&self, p: &PreviewRec) -> Option<(usize, IRect, IRect)> {
        let row = self.item_row(p.item)?;
        if self.shell.placements.hidden(row) {
            return None;
        }
        let o = self.output_of_workspace(self.shell.placements.workspace[row as usize])?;
        let whole = self.control_on_screen(o, p.item, p.slot, p.rect)?;
        let mut shown = meet(whole, self.screen_rect(o, CoverRect::Output)?)?;
        if p.clip != 0
            && let Some(&(node, rect, _)) = self.seat.clips.get(&p.clip)
        {
            shown = meet(shown, self.control_on_screen(o, p.item, node, rect)?)?;
        }
        let scale = self.outputs[o].desc.scale;
        let (full, target) = (device(whole, scale), device(shown, scale));
        (target.width() > 0 && target.height() > 0).then_some((o, full, target))
    }

    /// Points preview `k`'s view `v` at the part `target` of its whole rectangle `full`: fitted
    /// again when the whole rectangle's size changed, the camera keeping the fitted mapping for
    /// the part that shows. The output is redrawn when anything changed.
    fn aim_preview(&mut self, k: usize, v: u32, full: IRect, target: IRect) {
        let p = self.shell.previews.list[k];
        let size = [full.width(), full.height()];
        let ppl = self.shell.views[v as usize].px_per_logical;
        let fitted = match p.fitted {
            Some((cam, s)) if s == size => cam,
            _ => {
                let cam = match p.part {
                    Some(r) => fit_part(r, size, ppl),
                    None => fit(self.workspace_content(p.workspace), size, ppl),
                };
                self.shell.previews.list[k].fitted = Some((cam, size));
                cam
            }
        };
        let camera = camera_for_part(fitted, full, target, ppl);
        let view = &mut self.shell.views[v as usize];
        let builds = p.part.is_some();
        if view.builds != builds {
            view.builds = builds;
            view.placements_changed = true;
        }
        if view.target != target || view.camera != camera {
            view.target = target;
            view.camera = camera;
            view.placements_changed = true;
            let o = view.output as usize;
            self.damage_output(o);
        }
    }

    /// The world rectangle every shown row of workspace `ws` covers, if any. O(rows of `ws`).
    fn workspace_content(&self, ws: u8) -> Option<DRect> {
        let pl = &self.shell.placements;
        let w = self.shell.workspaces.get(ws as usize)?;
        let mut out: Option<DRect> = None;
        for &r in &w.z_list {
            let i = r as usize;
            if pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 {
                continue;
            }
            let b = pl.bounds(r as Row);
            out = Some(match out {
                Some(o) => DRect {
                    x0: o.x0.min(b.x0),
                    y0: o.y0.min(b.y0),
                    x1: o.x1.max(b.x1),
                    y1: o.y1.max(b.y1),
                },
                None => b,
            });
        }
        out
    }

    /// A preview view of workspace `ws` on output `o`, at the top of its views: one kept from an
    /// earlier preview, else a new one.
    fn preview_view(&mut self, o: usize, ws: u8) -> u32 {
        let v = match self.shell.previews.free.pop() {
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
                view.kind = ViewKind::Overlay;
                view.preview = true;
                v
            }
        };
        if let Some(up) = self
            .shell
            .previews
            .splits
            .get(o)
            .copied()
            .flatten()
            .map(|s| s.upper)
            && let Some(at) = self.outputs[o].views.iter().position(|&x| x == up)
        {
            self.outputs[o].views.retain(|&x| x != v);
            self.outputs[o].views.insert(at, v);
        }
        self.damage_output(o);
        v
    }

    /// Takes preview view `v` off output `o` and keeps it for the next preview: it forgets what
    /// it saw, its pack and draw list go, its workspace may be shown by no view now (DS-66).
    fn retire_preview_view(&mut self, v: u32, o: usize) {
        if let Some(out) = self.outputs.get_mut(o) {
            out.views.retain(|&x| x != v);
        }
        let ws = self.shell.views[v as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
            w.shown_by.retain(|&x| x != v);
        }
        self.note_unshown(ws);
        let view = &mut self.shell.views[v as usize];
        view.builds = false;
        let asked = view.reset();
        self.withdraw_demand(&asked);
        let pack = std::mem::replace(&mut self.packs[v as usize], lince_wire::ArenaRange::EMPTY);
        if !pack.is_empty() {
            self.retire_stage_range(pack);
        }
        self.lists[v as usize] = crate::scene::drawlist::DrawList::default();
        self.shell.previews.free.push(v);
        self.damage_output(o);
    }

    /// An output changed size or usable rectangle: its previews are fitted and placed again now
    /// (the resize gave every view of the output the whole output).
    pub(crate) fn previews_resized(&mut self, o: usize) {
        if self.shell.previews.list.is_empty() {
            return;
        }
        for p in self.shell.previews.list.iter_mut() {
            if p.view.is_some_and(|(_, out)| out == o) {
                p.fitted = None;
            }
        }
        self.place_previews();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_is_fitted_into_its_rectangle_with_a_margin() {
        let cam = fit(
            Some(DRect {
                x0: -1000.0,
                y0: 0.0,
                x1: 1000.0,
                y1: 1000.0,
            }),
            [400, 400],
            1.0,
        );
        assert_eq!(cam.centre, [0.0, 500.0]);
        assert!((cam.zoom - 0.18).abs() < 1e-9, "{}", cam.zoom);
        assert!(
            (fit(
                Some(DRect {
                    x0: -1000.0,
                    y0: 0.0,
                    x1: 1000.0,
                    y1: 1000.0
                }),
                [400, 400],
                2.0
            )
            .zoom
                - 0.09)
                .abs()
                < 1e-9
        );
        assert_eq!(fit(None, [400, 400], 1.0), FlatCamera::default());
    }

    #[test]
    fn a_part_is_fitted_without_margin_and_never_enlarged() {
        let cam = fit_part([-260.0, -270.0, 520.0, 540.0], [68, 60], 1.0);
        assert_eq!(cam.centre, [0.0, 0.0]);
        assert!((cam.zoom - 60.0 / 540.0).abs() < 1e-9, "{}", cam.zoom);
        assert!(
            (fit_part([-260.0, -270.0, 520.0, 540.0], [136, 120], 2.0).zoom - 60.0 / 540.0).abs()
                < 1e-9
        );
        let small = fit_part([10.0, 20.0, 30.0, 40.0], [68, 60], 1.0);
        assert_eq!((small.centre, small.zoom), ([25.0, 40.0], 1.0));
    }

    #[test]
    fn the_part_of_a_preview_that_shows_keeps_the_fitted_mapping() {
        let cam = FlatCamera {
            centre: [0.0, 0.0],
            zoom: 0.5,
            rot: 0.0,
        };
        let full = IRect::new(100, 100, 500, 300);
        let part = camera_for_part(cam, full, IRect::new(100, 200, 500, 300), 1.0);
        assert_eq!(part.centre, [0.0, 100.0]);
        assert_eq!(part.zoom, 0.5);
        assert_eq!(camera_for_part(cam, full, full, 1.0), cam);
    }
}
