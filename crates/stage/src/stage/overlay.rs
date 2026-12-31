use super::{OutputState, Stage};
use crate::geom::{DRect, IRect};
use crate::host::Host;
use crate::scene::overlay::{
    self, LABEL_LINE_PX, LabelAt, LabelRec, MAX_LABEL_GLYPHS, MAX_STREAM_PRIMS, Segment, VolumeAt,
    VolumeRec,
};
use crate::scene::types::{Kind, Prim, prim_flags, stage_prim_flags};
use crate::shell::Shell;
use crate::shell::placements::{NO_ROW, Row, pl_flags};
use lince_wire::{GlyphUses, ItemId, OverlayShape};
use std::sync::Arc;

pub fn enabled() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::OVERLAY)
}

pub(super) fn text_landed(shell: &Shell, outputs: &mut [OutputState], rows: &[Row]) {
    if rows.is_empty() {
        return;
    }
    for ws in &shell.workspaces {
        if !ws.overlay.waits_on(rows) {
            continue;
        }
        for &v in &ws.shown_by {
            if let Some(out) = shell
                .views
                .get(v as usize)
                .and_then(|view| outputs.get_mut(view.output as usize))
            {
                out.damage.add_full();
                out.dirty = true;
            }
        }
    }
}

impl<H: Host> Stage<H> {
    fn shadow_wanted(&self) -> u32 {
        if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::SHADOW) {
            return 0;
        }
        let r = self.appearance().shadow_radius;
        if r.is_finite() {
            r.round().clamp(0.0, overlay::SHADOW_RADIUS_MAX as f32) as u32
        } else {
            0
        }
    }

    pub(super) fn shadows_stale(&self, wsi: usize, proxies_dirty: bool) -> bool {
        let want = self.shadow_wanted();
        let had = self.shell.workspaces[wsi].overlay.shadow_radius;
        want != had || (want != 0 && proxies_dirty)
    }

    pub(super) fn encode_shadows(&mut self, wsi: usize) {
        let mut want = self.shadow_wanted();
        let had = self.shell.workspaces[wsi].overlay.shadow_radius;
        self.scratch_prims.clear();
        if want != 0 {
            let style = overlay::shadow_style_id(want);
            if self
                .styles
                .write(style.0, &overlay::shadow_style(want))
                .is_ok()
            {
                overlay::encode_shadows(
                    &self.shell.placements,
                    &self.shell.workspaces[wsi].z_list,
                    style,
                    &mut self.scratch_prims,
                );
            } else {
                want = 0;
            }
        }
        let old = self.shell.workspaces[wsi].overlay.shadows;
        match self.publish_stream(old) {
            Some(stream) => {
                let o = &mut self.shell.workspaces[wsi].overlay;
                o.shadows = stream;
                o.shadow_radius = want;
                o.shadow_extent = overlay::shadow_extent(want);
            }
            None => self.shell.workspaces[wsi].overlay.shadow_radius = u32::MAX,
        }
        if want != had {
            self.damage_workspace(wsi as u8);
        }
    }

    pub(crate) fn shadows_changed(&mut self) {
        let want = self.shadow_wanted();
        for wsi in 0..self.shell.workspaces.len() {
            if self.shell.workspaces[wsi].overlay.shadow_radius != want {
                self.damage_workspace(wsi as u8);
            }
        }
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn set_overlay_of(
        &mut self,
        owner: ItemId,
        workspace: Option<u8>,
        mut shapes: Vec<OverlayShape>,
    ) {
        if !enabled() {
            return;
        }
        let orbit = self.cards.orbit(owner);
        if orbit {
            shapes.sort_by_key(|s| match s {
                OverlayShape::OrbitTitle { item, .. } => (0, *item, 0),
                OverlayShape::EdgeLabel { a, b, .. } => (1, *a, *b),
                _ => (2, 0, 0),
            });
            self.cards.add_page_labels(owner, &mut shapes);
        }
        let workspace_of = |s: &Self, item: ItemId| {
            s.item_row(item)
                .and_then(|r| s.shell.placements.workspace.get(r as usize).copied())
        };
        let target = workspace
            .or_else(|| {
                shapes
                    .iter()
                    .find_map(OverlayShape::first_item)
                    .and_then(|i| workspace_of(self, i))
            })
            .or_else(|| workspace_of(self, owner))
            .map(usize::from)
            .filter(|&w| w < self.shell.workspaces.len() && !shapes.is_empty());
        for wsi in 0..self.shell.workspaces.len() {
            if Some(wsi) != target && self.shell.workspaces[wsi].overlay.has(owner) {
                self.shell.workspaces[wsi].overlay.set(owner, Vec::new());
                self.overlay_wake(wsi);
            }
        }
        if let Some(wsi) = target {
            let overlay = &mut self.shell.workspaces[wsi].overlay;
            if orbit
                && overlay
                    .sets
                    .iter()
                    .any(|(id, old)| *id == owner && *old == shapes)
            {
                return;
            }
            overlay.set(owner, shapes);
            self.overlay_wake(wsi);
        }
    }

    pub(crate) fn overlay_forget(&mut self, item: ItemId) {
        for wsi in 0..self.shell.workspaces.len() {
            if self.shell.workspaces[wsi].overlay.has(item) {
                self.shell.workspaces[wsi].overlay.set(item, Vec::new());
                self.overlay_wake(wsi);
            }
        }
    }

    pub(super) fn overlay_wake(&mut self, wsi: usize) {
        for k in 0..self.shell.workspaces[wsi].shown_by.len() {
            let v = self.shell.workspaces[wsi].shown_by[k] as usize;
            let o = self.shell.views[v].output as usize;
            if let Some(out) = self.outputs.get_mut(o) {
                out.dirty = true;
            }
        }
    }

    pub(super) fn overlay_texts_shaped(&mut self) {
        for wsi in 0..self.shell.workspaces.len() {
            if self.shell.workspaces[wsi].overlay.waiting {
                self.shell.workspaces[wsi].overlay.dirty = true;
                self.overlay_wake(wsi);
            }
        }
    }

    pub(super) fn overlay_tick(&mut self, wsi: usize) {
        if self
            .shell
            .workspaces
            .get(wsi)
            .is_none_or(|ws| ws.overlay.is_empty())
        {
            return;
        }
        let (mut segments, mut points, mut boxes) = {
            let o = &mut self.shell.workspaces[wsi].overlay;
            (
                std::mem::take(&mut o.segments),
                std::mem::take(&mut o.points),
                std::mem::take(&mut o.boxes),
            )
        };
        {
            let ws = &self.shell.workspaces[wsi];
            let pl = &self.shell.placements;
            let items = &self.items;
            let row_of = |item: ItemId| -> Option<Row> {
                let row = items
                    .get(item as usize)
                    .map(|i| i.row)
                    .filter(|&r| r != NO_ROW)?;
                let i = row as usize;
                (pl.workspace.get(i).copied() == Some(wsi as u8)
                    && pl.flags.get(i).is_some_and(|f| f & pl_flags::REMOVED == 0)
                    && i < pl.resolved.len()
                    && i < pl.half_ext.len())
                .then_some(row)
            };
            overlay::resolve(
                pl,
                &ws.z_list,
                &ws.overlay.sets,
                &row_of,
                &mut segments,
                &mut points,
            );
            if ws.spatial.is_some() {
                overlay::resolve_volumes(pl, &ws.overlay.sets, &row_of, &mut boxes);
            } else {
                boxes.clear();
            }
        }
        let mut zoom: Option<f64> = None;
        let mut window: Option<DRect> = None;
        let mut cameras = Vec::new();
        for &v in &self.shell.workspaces[wsi].shown_by {
            let Some(view) = self.shell.views.get(v as usize) else {
                continue;
            };
            if let Some(room) = self.spatial.view(v) {
                let scale = view.px_per_logical.max(0.25);
                cameras.push(overlay::LabelCamera::new(
                    &room.camera,
                    view.target.width() as f32 / scale,
                    view.target.height() as f32 / scale,
                ));
                continue;
            }
            let z = view.camera.zoom.max(0.001);
            zoom = Some(zoom.unwrap_or_default().max(z));
            let mut bounds = view.world_rect();
            bounds.x0 -= 320. / z;
            bounds.x1 += 320. / z;
            bounds.y0 -= 64. / z;
            bounds.y1 += 64. / z;
            if let Some(prev) = window {
                bounds.x0 = bounds.x0.min(prev.x0);
                bounds.x1 = bounds.x1.max(prev.x1);
                bounds.y0 = bounds.y0.min(prev.y0);
                bounds.y1 = bounds.y1.max(prev.y1);
            }
            window = Some(bounds);
        }
        let overlay = &mut self.shell.workspaces[wsi].overlay;
        if cameras.is_empty() {
            overlay
                .orbit
                .filter(&mut points, zoom.unwrap_or(1.), overlay.dirty);
        }
        overlay::visible_labels(&mut points, window, &cameras);
        overlay::place_link_names(&mut points, zoom.unwrap_or(1.), cameras.first());
        self.area_watch_lines(wsi, &mut segments);
        segments.extend_from_slice(&self.shell.workspaces[wsi].overlay.gesture);
        let print =
            overlay::fingerprint(&segments, &points) ^ (overlay::volumes_fingerprint(&boxes) << 1);
        let (dirty, encoded, labels, volumes) = {
            let o = &self.shell.workspaces[wsi].overlay;
            (o.dirty, o.encoded, o.labels.len(), o.volumes.len())
        };
        if dirty || print != encoded || points.len() != labels || boxes.len() != volumes {
            self.overlay_encode(wsi, &segments, &points, &boxes, print);
        } else {
            self.overlay_move_labels(wsi, &points);
            self.overlay_move_volumes(wsi);
        }
        self.overlay_ensure_text(wsi);
        let o = &mut self.shell.workspaces[wsi].overlay;
        o.segments = segments;
        o.points = points;
        o.boxes = boxes;
    }

    fn overlay_encode(
        &mut self,
        wsi: usize,
        segments: &[Segment],
        points: &[LabelAt],
        boxes: &[VolumeAt],
        print: u64,
    ) {
        self.damage_workspace(wsi as u8);
        let mut labels = std::mem::take(&mut self.shell.workspaces[wsi].overlay.labels);
        let mut line_root = self.shell.workspaces[wsi].overlay.line_root;
        if segments.is_empty() {
            if line_root != 0 {
                self.titles.overlay_roots.give(line_root);
                line_root = 0;
            }
        } else if line_root == 0 {
            line_root = self.titles.overlay_roots.take().unwrap_or(0);
        }
        for rec in labels.iter().skip(points.len()) {
            if rec.root != 0 {
                self.titles.overlay_roots.give(rec.root);
            }
        }
        labels.truncate(points.len());
        labels.resize(
            points.len(),
            LabelRec {
                root: 0,
                at: [0.0; 2],
                z: 0.,
                px: [0.0; 4],
                opacity: 1.,
            },
        );
        let mut volumes = std::mem::take(&mut self.shell.workspaces[wsi].overlay.volumes);
        for rec in volumes.drain(..) {
            for root in rec.roots {
                if root != 0 {
                    self.titles.overlay_roots.give(root);
                }
            }
        }
        for v in boxes {
            let from = self.shell.placements.root(v.row);
            let mut roots = [0u32; 3];
            if let Some(written) = overlay::volume_roots(&from, v.size[1], v.depth) {
                let taken = [
                    self.titles.overlay_roots.take(),
                    self.titles.overlay_roots.take(),
                    self.titles.overlay_roots.take(),
                ];
                if let [Some(a), Some(b), Some(c)] = taken {
                    roots = [a, b, c];
                    for k in 0..3 {
                        self.tables.roots.write(roots[k], written[k]);
                    }
                } else {
                    for root in taken.into_iter().flatten() {
                        self.titles.overlay_roots.give(root);
                    }
                }
            }
            volumes.push(VolumeRec {
                row: v.row,
                roots,
                from,
                size: v.size,
                depth: v.depth,
            });
        }

        let mut uses: Vec<(u32, Vec<u32>)> = Vec::new();
        let mut give_back: Vec<u32> = Vec::new();
        let (mut waiting, mut failed) = (false, false);
        let mut text_row = None;
        let glyph_flags = prim_flags::ROOT_DIRECT | stage_prim_flags::SCREEN_SIZED;
        for under in [true, false] {
            self.scratch_prims.clear();
            if !under && line_root != 0 {
                let origin = overlay::origin_of(segments);
                self.tables
                    .roots
                    .write(line_root, overlay::overlay_root(origin[0], origin[1]));
                overlay::encode_segments(segments, origin, line_root, &mut self.scratch_prims);
            }
            if !under {
                for (v, rec) in boxes.iter().zip(volumes.iter()) {
                    if rec.roots[0] != 0 {
                        overlay::encode_volume(v, rec.roots, &mut self.scratch_prims);
                    }
                }
            }
            for (k, p) in points.iter().enumerate() {
                if p.under != under {
                    continue;
                }
                let rec = &mut labels[k];
                if rec.root == 0 {
                    rec.root = self.titles.overlay_roots.take().unwrap_or(0);
                }
                if rec.root == 0 {
                    continue;
                }
                self.titles.want(&p.text);
                let Some((glyphs, width, glyph_uses)) = self.titles.shaped(&p.text) else {
                    waiting = true;
                    give_back.push(rec.root);
                    rec.root = 0;
                    continue;
                };
                let (x0, y0) = match p.offset {
                    Some(o) => (o[0], o[1]),
                    None if p.orbit => (-0.5 * width, 6.),
                    None => (-0.5 * width, -0.5 * LABEL_LINE_PX),
                };
                for &(slot, fi, x, y) in glyphs.iter().take(MAX_LABEL_GLYPHS) {
                    if self.scratch_prims.len() >= MAX_STREAM_PRIMS {
                        break;
                    }
                    self.scratch_prims.push(Prim {
                        a: [x0 + x, y0 + y, f32::from_bits(slot), f32::from_bits(fi)],
                        colour: p.colour,
                        style: Prim::pack_style(Kind::Glyph, glyph_flags, 0),
                        node: rec.root,
                        clip: 0,
                    });
                }
                for (fi, slots) in glyph_uses.iter() {
                    match uses.iter_mut().find(|u| u.0 == *fi) {
                        Some(u) => {
                            for s in slots.iter() {
                                if !u.1.contains(s) {
                                    u.1.push(*s);
                                }
                            }
                        }
                        None => uses.push((*fi, slots.to_vec())),
                    }
                }
                rec.at = p.at;
                rec.z = p.z;
                rec.px = [
                    x0 - 2.0,
                    y0 - 2.0,
                    x0 + width + 2.0,
                    y0 + LABEL_LINE_PX + 2.0,
                ];
                rec.opacity = self.orbit_label_opacity(p);
                self.tables.roots.write(rec.root, p.root(rec.opacity));
                text_row.get_or_insert(p.row);
            }
            let old = if under {
                self.shell.workspaces[wsi].overlay.under
            } else {
                self.shell.workspaces[wsi].overlay.over
            };
            match self.publish_stream(old) {
                Some(stream) if under => self.shell.workspaces[wsi].overlay.under = stream,
                Some(stream) => self.shell.workspaces[wsi].overlay.over = stream,
                None => failed = true,
            }
        }
        for root in give_back {
            self.titles.overlay_roots.give(root);
        }
        self.ask_titles();
        let uses: GlyphUses = uses
            .into_iter()
            .map(|(fi, s)| (fi, s.into_boxed_slice()))
            .collect();
        let o = &mut self.shell.workspaces[wsi].overlay;
        o.labels = labels;
        o.volumes = volumes;
        o.line_root = line_root;
        o.encoded = print;
        o.dirty = failed;
        o.waiting = waiting;
        o.uses = Arc::new(uses);
        o.ensured.clear();
        o.text_row = text_row;
        for k in 0..self.shell.workspaces[wsi].shown_by.len() {
            let v = self.shell.workspaces[wsi].shown_by[k] as usize;
            self.shell.views[v].list_dirty = true;
        }
    }

    fn orbit_label_opacity(&self, label: &LabelAt) -> f32 {
        let pl = &self.shell.placements;
        let i = label.row as usize;
        if pl.flags.get(i).is_some_and(|f| f & pl_flags::ORBIT != 0) {
            pl.opacity[i]
        } else {
            1.
        }
    }

    fn overlay_move_labels(&mut self, wsi: usize, points: &[LabelAt]) {
        for (k, p) in points.iter().enumerate() {
            let Some(&rec) = self.shell.workspaces[wsi].overlay.labels.get(k) else {
                return;
            };
            let opacity = self.orbit_label_opacity(p);
            if rec.root == 0 || (rec.at == p.at && rec.z == p.z && rec.opacity == opacity) {
                continue;
            }
            self.overlay_damage_label(wsi, rec.at, rec.px);
            self.overlay_damage_label(wsi, p.at, rec.px);
            self.tables.roots.write(rec.root, p.root(opacity));
            let label = &mut self.shell.workspaces[wsi].overlay.labels[k];
            label.opacity = opacity;
            label.at = p.at;
            label.z = p.z;
        }
    }

    fn overlay_move_volumes(&mut self, wsi: usize) {
        let mut moved = false;
        for k in 0..self.shell.workspaces[wsi].overlay.volumes.len() {
            let rec = self.shell.workspaces[wsi].overlay.volumes[k];
            if rec.roots[0] == 0 || rec.row as usize >= self.shell.placements.resolved.len() {
                continue;
            }
            let from = self.shell.placements.root(rec.row);
            if from == rec.from {
                continue;
            }
            self.shell.workspaces[wsi].overlay.volumes[k].from = from;
            let Some(written) = overlay::volume_roots(&from, rec.size[1], rec.depth) else {
                continue;
            };
            for j in 0..3 {
                self.tables.roots.write(rec.roots[j], written[j]);
            }
            moved = true;
        }
        if moved {
            self.damage_workspace(wsi as u8);
        }
    }

    fn overlay_damage_label(&mut self, wsi: usize, at: [f64; 2], px: [f32; 4]) {
        for k in 0..self.shell.workspaces[wsi].shown_by.len() {
            let v = self.shell.workspaces[wsi].shown_by[k] as usize;
            let view = &self.shell.views[v];
            let Some(out) = self.outputs.get_mut(view.output as usize) else {
                continue;
            };
            out.dirty = true;
            if out.damage.current.is_full() {
                continue;
            }
            if self.spatial.view(v as u32).is_some() {
                out.damage.add_full();
                continue;
            }
            let p = view.device_rect(
                &DRect {
                    x0: at[0],
                    y0: at[1],
                    x1: at[0],
                    y1: at[1],
                },
                2,
            );
            let s = if view.px_per_logical.is_finite() {
                view.px_per_logical.clamp(0.25, 16.0)
            } else {
                1.0
            };
            let r = IRect {
                x0: p.x0.saturating_add((px[0] * s).floor() as i32),
                y0: p.y0.saturating_add((px[1] * s).floor() as i32),
                x1: p.x1.saturating_add((px[2] * s).ceil() as i32),
                y1: p.y1.saturating_add((px[3] * s).ceil() as i32),
            };
            out.damage.add(r.intersect(&view.target), 0);
        }
    }

    fn overlay_ensure_text(&mut self, wsi: usize) {
        let (uses, row) = {
            let o = &self.shell.workspaces[wsi].overlay;
            let Some(row) = o.text_row else {
                return;
            };
            if o.uses.is_empty() {
                return;
            }
            (o.uses.clone(), row)
        };
        let mut asked = false;
        for k in 0..self.shell.workspaces[wsi].shown_by.len() {
            let v = self.shell.workspaces[wsi].shown_by[k] as usize;
            let ctx = self.shell.views[v].label_ctx;
            if self.shell.workspaces[wsi].overlay.ensured.contains(&ctx) {
                continue;
            }
            self.shell.workspaces[wsi].overlay.ensured.push(ctx);
            self.text.ensure(
                ctx,
                &uses,
                row,
                &mut self.tables.exact_base,
                &mut self.tables.raster_entries,
                &mut self.raster_scratch,
            );
            if uses
                .iter()
                .any(|(_, slots)| slots.iter().any(|&s| !self.text.has_curves(s)))
            {
                self.text.wait_for_curves(row);
            }
            asked = true;
        }
        if asked {
            self.send_raster_requests();
        }
    }
}
