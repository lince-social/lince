use crate::geom::{DRect, IRect};
use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::shell::view::{FlatCamera, ViewKind};
use crate::stage::Stage;
use lince_wire::ItemId;
use lince_wire::screen::CoverRect;

pub const PREVIEW_MARGIN: f64 = 0.05;
pub const MAX_SHOWN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewRec {
    pub item: ItemId,
    pub key: u32,
    pub slot: u32,
    pub rect: [f32; 4],
    pub clip: u32,
    pub workspace: u8,
    pub view: Option<(u32, usize)>,
    pub fitted: Option<(FlatCamera, [i32; 2])>,
    pub part: Option<[f32; 4]>,
    pub interactive: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Previews {
    pub list: Vec<PreviewRec>,
    pub free: Vec<u32>,
    pub splits: Vec<Option<Split>>,
    pub free_uppers: Vec<u32>,
    pub drag_hover: Option<(u8, usize, crate::time::Ns)>,
    pub hover_delay: Option<crate::time::Ns>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Split {
    pub owner: Row,
    pub lower: u32,
    pub upper: u32,
}

fn meet(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

fn device(r: [f32; 4], scale: f32) -> IRect {
    let s = scale.max(1e-3);
    IRect::new(
        (r[0] * s).round() as i32,
        (r[1] * s).round() as i32,
        ((r[0] + r[2]) * s).round() as i32,
        ((r[1] + r[3]) * s).round() as i32,
    )
}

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
                p.interactive = false;
                p.part = None;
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
                interactive: false,
            }),
        }
    }

    pub fn set_preview_part(&mut self, item: ItemId, key: u32, part: [f32; 4], interactive: bool) {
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
        p.interactive = interactive;
        if p.part == Some(part) {
            return;
        }
        p.part = Some(part);
        p.fitted = None;
    }

    pub(crate) fn drop_previews_of(&mut self, item: ItemId) {
        while let Some(k) = self.shell.previews.list.iter().position(|p| p.item == item) {
            self.drop_preview(k);
        }
    }

    fn drop_preview(&mut self, k: usize) {
        let p = self.shell.previews.list.swap_remove(k);
        if let Some((v, o)) = p.view {
            self.retire_preview_view(v, o);
            self.update_splits();
        }
    }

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

    pub(crate) fn unsplit_screen(&mut self, o: usize) {
        let Some(split) = self.shell.previews.splits.get_mut(o).and_then(Option::take) else {
            return;
        };
        let lower = &mut self.shell.views[split.lower as usize];
        lower.split = None;
        lower.placements_changed = true;
        lower.list_dirty = true;
        self.outputs[o].views.retain(|&x| x != split.upper);
        self.note_window_visibility(split.upper, &[]);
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

    fn preview_rect(&self, p: &PreviewRec) -> Option<(usize, IRect, IRect)> {
        let row = self.item_row(p.item)?;
        if self.shell.placements.hidden(row) {
            return None;
        }
        let o = self.output_of_workspace(self.shell.placements.workspace[row as usize])?;
        let whole = if p.interactive && self.row_fill(row) == Some(CoverRect::Output) {
            p.rect
        } else {
            self.control_on_screen(o, p.item, p.slot, p.rect)?
        };
        let mut shown = meet(whole, self.screen_rect(o, CoverRect::Output)?)?;
        if !p.interactive
            && p.clip != 0
            && let Some(&(node, rect, _)) = self.seat.clips.get(&p.clip)
        {
            shown = meet(shown, self.control_on_screen(o, p.item, node, rect)?)?;
        }
        let scale = self.outputs[o].desc.scale;
        let (full, target) = (device(whole, scale), device(shown, scale));
        (target.width() > 0 && target.height() > 0).then_some((o, full, target))
    }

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
        view.portal = p.interactive;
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

    pub(crate) fn preview_view(&mut self, o: usize, ws: u8) -> u32 {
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

    pub(crate) fn retire_preview_view(&mut self, v: u32, o: usize) {
        if let Some(out) = self.outputs.get_mut(o) {
            out.views.retain(|&x| x != v);
        }
        self.note_window_visibility(v, &[]);
        let ws = self.shell.views[v as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
            w.shown_by.retain(|&x| x != v);
        }
        self.note_unshown(ws);
        let view = &mut self.shell.views[v as usize];
        view.builds = false;
        view.portal = false;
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
