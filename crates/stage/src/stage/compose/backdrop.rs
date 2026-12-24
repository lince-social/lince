use super::{MAX_PIECES, ViewFrame, covered_from, painted_box, pieces_around};
use crate::geom::{DRect, IRect};
use crate::gpu::backdrop::{BackdropTarget, MAX_ROWS, step_for};
use crate::gpu::{FrameEncoder, Gpu, GridParams, PipelineSet, SceneBindings, TargetImage};
use crate::host::Host;
use crate::scene::chunk::ItemContent;
use crate::scene::damage::{OutputDamage, Region};
use crate::scene::drawlist::{DrawList, OWNER_MANY};
use crate::scene::types::{DrawCmd, view_flags};
use crate::shell::Shell;
use crate::shell::placements::{ContentRef, Placements, Row};
use crate::shell::view::{Lod, View, ViewKind};
use crate::stage::gfx::Gfx;
use crate::stage::windows::WindowContent;
use crate::stage::{OutputState, Stage};

pub(super) const MAX_BLURRED: usize = MAX_ROWS;
const MAX_LOWER: usize = 256;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

pub(super) fn enabled() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::BACKDROP_BLUR)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct BlurredRow {
    pub(super) view: usize,
    pub(super) row: Row,
    pub(super) rect: IRect,
    pub(super) first: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Blur {
    rows: [BlurredRow; MAX_BLURRED],
    count: usize,
    pub(super) target: BackdropTarget,
    pub(super) draw: bool,
    valid: bool,
    output: IRect,
    uv_max: [f32; 2],
}

fn not_opaque(pl: &Placements, items: &[ItemContent], windows: &[WindowContent], row: Row) -> bool {
    let i = row as usize;
    let (Some(pose), Some(&opacity), Some(&content)) =
        (pl.resolved.get(i), pl.opacity.get(i), pl.content.get(i))
    else {
        return false;
    };
    if pose.is_rotated() || opacity.is_nan() || opacity <= 0.0 {
        return false;
    }
    match content {
        ContentRef::Native(item) => {
            opacity < 1.0
                || items
                    .get(item as usize)
                    .is_some_and(|it| it.opaque.is_none())
        }
        ContentRef::Window(w) => windows
            .get(w as usize)
            .is_some_and(|win| win.mapped && (opacity < 1.0 || win.occluder.is_none())),
        ContentRef::None => false,
    }
}

fn blurred_rows(
    views: &[Option<ViewFrame>],
    shell: &Shell,
    items: &[ItemContent],
    windows: &[WindowContent],
    out: &mut [BlurredRow; MAX_BLURRED],
) -> usize {
    let pl = &shell.placements;
    let mut lower = [IRect::default(); MAX_LOWER];
    let mut lower_count = 0;
    let mut n = 0;
    for (k, vf) in views.iter().enumerate() {
        let Some(vf) = vf else {
            continue;
        };
        let Some(view) = shell.views.get(vf.id as usize) else {
            continue;
        };
        if view.kind != ViewKind::Overlay || vf.gpu.flags & view_flags::SPATIAL != 0 {
            continue;
        }
        if view.preview || view.camera.rot != 0.0 {
            if lower_count == MAX_LOWER {
                return n;
            }
            lower[lower_count] = vf.target;
            lower_count += 1;
            continue;
        }
        for v in &view.visible {
            if v.occluded || v.lod == Lod::Hidden {
                continue;
            }
            let i = v.row as usize;
            let (Some(&x0), Some(&y0), Some(&x1), Some(&y1)) =
                (pl.bx0.get(i), pl.by0.get(i), pl.bx1.get(i), pl.by1.get(i))
            else {
                continue;
            };
            let rect = painted_box(view, &DRect { x0, y0, x1, y1 }).intersect(&vf.target);
            if rect.is_empty() {
                continue;
            }
            if n < MAX_BLURRED
                && v.lod >= Lod::Summary
                && not_opaque(pl, items, windows, v.row)
                && !lower[..lower_count].iter().any(|l| l.intersects(&rect))
            {
                out[n] = BlurredRow {
                    view: k,
                    row: v.row,
                    rect,
                    first: usize::MAX,
                };
                n += 1;
            }
            if lower_count == MAX_LOWER {
                return n;
            }
            lower[lower_count] = rect;
            lower_count += 1;
        }
    }
    n
}

fn ceil_div(a: i32, step: i32) -> i32 {
    a.saturating_add(step - 1).div_euclid(step)
}

fn small_rect(r: IRect, step: i32) -> IRect {
    if step <= 1 {
        return r;
    }
    IRect {
        x0: r.x0.div_euclid(step),
        y0: r.y0.div_euclid(step),
        x1: ceil_div(r.x1, step),
        y1: ceil_div(r.y1, step),
    }
}

fn align_region(region: &Region, step: u32, bounds: IRect) -> Region {
    if region.is_full() || step <= 1 || step > 4096 {
        return *region;
    }
    let s = step as i32;
    let mut out = Region::default();
    for d in region.rects() {
        let r = IRect {
            x0: d.rect.x0.div_euclid(s).saturating_sub(1).saturating_mul(s),
            y0: d.rect.y0.div_euclid(s).saturating_sub(1).saturating_mul(s),
            x1: ceil_div(d.rect.x1, s).saturating_add(1).saturating_mul(s),
            y1: ceil_div(d.rect.y1, s).saturating_add(1).saturating_mul(s),
        };
        if out.add(r, d.rank, bounds) {
            break;
        }
    }
    out.for_drawing(bounds)
}

pub(super) fn shared_region(
    damage: &OutputDamage,
    target_age: u8,
    backdrop_age: u8,
    step: u32,
    bounds: IRect,
) -> Region {
    let age = if target_age == 0 || backdrop_age == 0 {
        0
    } else {
        target_age.max(backdrop_age)
    };
    align_region(&damage.for_age(age).for_drawing(bounds), step, bounds)
}

fn scaled_grid(grid: &GridParams, f: f32) -> GridParams {
    let spacing = grid.spacing_px * f;
    let thickness = (grid.thickness_px * f).max(0.0);
    let drawn = (thickness * 0.5 + 0.5) * (thickness * 0.5 + 0.5);
    let width = if thickness < 1.0 {
        (thickness / drawn).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let resolved = ((spacing - 2.0) * 0.5).clamp(0.0, 1.0);
    let strength = grid.strength * width * resolved;
    GridParams {
        centre: [grid.centre[0] * f, grid.centre[1] * f],
        spacing_px: spacing,
        thickness_px: thickness,
        strength: if strength.is_finite() { strength } else { 0.0 },
        ..*grid
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "what one frame's blur is decided from"
)]
pub(super) fn plan(
    gpu: &Gpu,
    bindings: &mut SceneBindings,
    pipelines: &mut PipelineSet,
    last_submitted: u64,
    o: usize,
    radius: f32,
    out: &mut OutputState,
    target: &TargetImage,
    views: &[Option<ViewFrame>],
    shell: &Shell,
    items: &[ItemContent],
    windows: &[WindowContent],
) -> Option<Blur> {
    let tier = out.governor.settings();
    let step = step_for(radius * out.desc.scale);
    let mut rows = [BlurredRow::default(); MAX_BLURRED];
    let spatial = views
        .iter()
        .flatten()
        .any(|vf| vf.gpu.flags & view_flags::SPATIAL != 0);
    let mut count =
        if step == 0 || tier.no_shadows || spatial || target.width == 0 || target.height == 0 {
            0
        } else {
            blurred_rows(views, shell, items, windows, &mut rows)
        };

    let mut backdrop = None;
    let mut waiting = false;
    if count > 0 {
        pipelines.want_world();
        if pipelines.backdrop_ready(target.format) {
            backdrop = bindings
                .backdrops
                .ensure(
                    gpu,
                    &mut bindings.textures,
                    o,
                    [target.width, target.height],
                    target.format,
                    step,
                    out.damage.frames(),
                    last_submitted,
                )
                .ok();
        } else {
            waiting = !pipelines.world_made();
        }
    }
    if backdrop.is_none() {
        count = 0;
        bindings
            .backdrops
            .release(&mut bindings.textures, o, last_submitted);
    }

    let now = &rows[..count];
    let same = |a: &(u32, [i32; 4]), b: &BlurredRow| {
        a.0 == b.row && a.1 == [b.rect.x0, b.rect.y0, b.rect.x1, b.rect.y1]
    };
    let mut changed = false;
    {
        let before = bindings.backdrops.rows(o);
        for a in before {
            if !now.iter().any(|b| same(a, b)) {
                out.damage
                    .add(IRect::new(a.1[0], a.1[1], a.1[2], a.1[3]), 0);
                changed = true;
            }
        }
        for b in now {
            if !before.iter().any(|a| same(a, b)) {
                out.damage.add(b.rect, 0);
                changed = true;
            }
        }
    }
    if changed {
        bindings.backdrops.set_rows(
            o,
            now.iter()
                .map(|b| (b.row, [b.rect.x0, b.rect.y0, b.rect.x1, b.rect.y1])),
        );
        out.dirty = true;
    }

    let Some(target_small) = backdrop else {
        bindings.backdrops.set_follow_up(o, waiting, false);
        return None;
    };
    let draw = !(tier.reuse_blur && target_small.age == 1);
    bindings.backdrops.set_follow_up(o, false, !draw);
    let [w, h] = target_small.size;
    let texels = |px: u32, size: u32| {
        if size == 0 {
            0.0
        } else {
            (px as f32 / target_small.step.max(1) as f32 / size as f32).clamp(0.0, 1.0)
        }
    };
    Some(Blur {
        rows,
        count,
        target: target_small,
        draw,
        valid: !draw,
        output: IRect::from_size(target.width, target.height),
        uv_max: [texels(target.width, w), texels(target.height, h)],
    })
}

impl Blur {
    pub(super) fn kept(&mut self, view: usize, at: usize, owner: u32) {
        if owner == OWNER_MANY {
            return;
        }
        for b in &mut self.rows[..self.count] {
            if b.view == view && b.row == owner && b.first == usize::MAX {
                b.first = at;
            }
        }
    }

    pub(super) fn listed(&mut self, view: usize, owners: &[u32]) {
        for b in &mut self.rows[..self.count] {
            if b.view == view && b.first == usize::MAX {
                b.first = owners
                    .iter()
                    .position(|&o| o == b.row)
                    .unwrap_or(usize::MAX);
            }
        }
    }

    pub(super) fn blits(&self, view: usize) -> bool {
        self.valid
            && self.rows[..self.count]
                .iter()
                .any(|b| b.view == view && b.first != usize::MAX)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one frame the backdrop pass draws again"
    )]
    pub(super) fn record(
        &mut self,
        enc: &mut FrameEncoder<'_>,
        keep: bool,
        scissors: &[IRect],
        views: &[Option<ViewFrame>],
        shell_views: &[View],
        staged: &[(u32, u32, u32)],
        filtered_at: &[Option<usize>],
        cmd_scratch: &[DrawCmd],
        lists: &[DrawList],
        cover: &[Option<(IRect, Row)>],
    ) {
        if !self.draw {
            return;
        }
        let t = self.target;
        if scissors.is_empty() {
            enc.backdrop_kept(&t);
            self.valid = t.age > 0;
            return;
        }
        let step = t.step.clamp(1, 4096) as i32;
        let size = IRect::from_size(t.size[0], t.size[1]);
        let f = 1.0 / step as f32;
        let mut holes = [(IRect::default(), 0 as Row); crate::shell::holes::MAX_HOLES_PER_OUTPUT];
        let mut hole_count = 0;
        for vf in views.iter().flatten() {
            if hole_count < holes.len()
                && shell_views.get(vf.id as usize).is_some_and(|v| v.is_hole())
            {
                holes[hole_count] = (small_rect(vf.target, step).intersect(&size), 0);
                hole_count += 1;
            }
        }
        if enc.begin_backdrop(&t, keep, CLEAR).is_err() {
            enc.backdrop_failed(&t);
            return;
        }
        let mut pieces = [IRect::default(); MAX_PIECES];
        for s in scissors {
            for (k, vf) in views.iter().enumerate() {
                let Some(vf) = vf else {
                    continue;
                };
                let (Some(view), Some(list)) =
                    (shell_views.get(vf.id as usize), lists.get(vf.id as usize))
                else {
                    continue;
                };
                if view.kind == ViewKind::Overlay
                    || vf.gpu.flags & view_flags::SPATIAL != 0
                    || k >= staged.len()
                    || k >= filtered_at.len()
                    || k >= cover.len()
                {
                    continue;
                }
                let clip = s.intersect(&vf.target);
                let small = small_rect(clip, step).intersect(&size);
                if clip.is_empty() || small.is_empty() {
                    continue;
                }
                enc.set_scissor(small);
                if !enc.set_view_scaled(
                    staged[k].0,
                    [
                        vf.target.x0 as f32 * f,
                        vf.target.y0 as f32 * f,
                        vf.target.width() as f32 * f,
                        vf.target.height() as f32 * f,
                    ],
                ) {
                    continue;
                }
                let grid = scaled_grid(&vf.grid, f);
                if view.is_hole() {
                    enc.draw_grid(&grid);
                } else {
                    let n = pieces_around(small, &holes[..hole_count], &mut pieces);
                    for p in &pieces[..n] {
                        enc.set_scissor(*p);
                        enc.draw_grid(&grid);
                    }
                    enc.set_scissor(small);
                }
                let (cmds, from) = match filtered_at[k] {
                    Some(at) => (
                        cmd_scratch
                            .get(at..at.saturating_add(staged[k].2 as usize))
                            .unwrap_or(&[]),
                        0,
                    ),
                    None => (&list.cmds[..], covered_from(list, cover[k], clip)),
                };
                let from = from.min(cmds.len());
                enc.draw_prims_classed(
                    staged[k].1 + (from * size_of::<DrawCmd>()) as u32,
                    &cmds[from..],
                );
            }
        }
        enc.end_backdrop(&t);
        self.valid = true;
    }

    pub(super) fn draw_layer(
        &self,
        enc: &mut FrameEncoder<'_>,
        view: usize,
        clip: IRect,
        cmd_off: u32,
        cmds: &[DrawCmd],
    ) {
        let stride = size_of::<DrawCmd>();
        let mut done = 0;
        for b in self.rows[..self.count].iter().filter(|b| b.view == view) {
            let r = b.rect.intersect(&clip);
            if r.is_empty() || b.first < done || b.first >= cmds.len() {
                continue;
            }
            if b.first > done {
                enc.set_scissor(clip);
                enc.draw_prims_classed(cmd_off + (done * stride) as u32, &cmds[done..b.first]);
                done = b.first;
            }
            enc.set_scissor(r);
            enc.blit(self.target.tex, self.output, self.uv_max);
        }
        enc.set_scissor(clip);
        enc.draw_prims_classed(cmd_off + (done * stride) as u32, &cmds[done..]);
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn blur_changed(&mut self) {
        if !enabled() {
            return;
        }
        for out in &mut self.outputs {
            out.damage.add_full();
            out.dirty = true;
        }
    }

    pub(super) fn backdrop_follow_up(&mut self, o: usize, region: &Region) {
        let (waiting, reused) = match &self.gfx {
            Gfx::Vulkan(vk) => vk.bindings.backdrops.follow_up(o),
            Gfx::Null(_) => return,
        };
        if !(waiting || reused) {
            return;
        }
        let Some(out) = self.outputs.get_mut(o) else {
            return;
        };
        if waiting || region.is_full() {
            out.damage.add_full();
        } else {
            for d in region.rects() {
                out.damage.add(d.rect, d.rank);
            }
        }
        out.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: IRect = IRect {
        x0: 0,
        y0: 0,
        x1: 1920,
        y1: 1080,
    };

    #[test]
    fn a_rectangle_takes_every_texel_it_touches() {
        assert_eq!(
            small_rect(IRect::new(0, 0, 16, 16), 16),
            IRect::new(0, 0, 1, 1)
        );
        assert_eq!(
            small_rect(IRect::new(1, 15, 17, 33), 16),
            IRect::new(0, 0, 2, 3)
        );
        assert_eq!(
            small_rect(IRect::new(-1, -17, 0, 0), 16),
            IRect::new(-1, -2, 0, 0)
        );
        assert_eq!(
            small_rect(IRect::new(100, 200, 300, 400), 4),
            IRect::new(25, 50, 75, 100)
        );
        assert_eq!(
            small_rect(IRect::new(3, 4, 5, 6), 1),
            IRect::new(3, 4, 5, 6)
        );
        assert_eq!(
            small_rect(IRect::new(3, 4, 5, 6), 0),
            IRect::new(3, 4, 5, 6)
        );
    }

    #[test]
    fn the_shared_region_lies_on_whole_texels_one_texel_wider() {
        let mut region = Region::default();
        region.add(IRect::new(100, 50, 130, 70), 3, OUT);
        let a = align_region(&region, 16, OUT);
        assert_eq!(a.rects().len(), 1);
        assert_eq!(a.rects()[0].rect, IRect::new(80, 32, 160, 96));
        assert_eq!(a.rects()[0].rank, 3);
        let mut corner = Region::default();
        corner.add(IRect::new(0, 0, 10, 10), 0, OUT);
        assert_eq!(
            align_region(&corner, 8, OUT).rects()[0].rect,
            IRect::new(0, 0, 24, 24)
        );
        let mut full = Region::default();
        full.set_full();
        assert!(align_region(&full, 16, OUT).is_full());
        assert_eq!(
            align_region(&region, 1, OUT).rects()[0].rect,
            IRect::new(100, 50, 130, 70)
        );
        for step in [4, 8, 16] {
            let a = align_region(&region, step, OUT);
            assert!(
                a.rects()
                    .iter()
                    .any(|d| d.rect.contains_rect(&IRect::new(100, 50, 130, 70)))
            );
            for d in a.rects() {
                assert_eq!((d.rect.x0 % step as i32, d.rect.y0 % step as i32), (0, 0));
            }
        }
    }

    #[test]
    fn a_backdrop_that_holds_nothing_is_drawn_whole() {
        let mut d = OutputDamage::new(1920, 1080);
        d.frame_composed();
        d.add(IRect::new(100, 50, 130, 70), 0);
        assert!(shared_region(&d, 1, 0, 8, OUT).is_full());
        assert!(shared_region(&d, 0, 1, 8, OUT).is_full());
        let r = shared_region(&d, 1, 1, 8, OUT);
        assert_eq!(r.rects()[0].rect, IRect::new(88, 40, 144, 80));
    }

    #[test]
    fn the_grid_is_the_same_pattern_smaller_and_fainter() {
        let grid = GridParams {
            centre: [960.0, 540.0],
            phase: [0.25, 0.5],
            spacing_px: 64.0,
            thickness_px: 1.0,
            strength: 1.0,
            ..GridParams::default()
        };
        let g = scaled_grid(&grid, 0.25);
        assert_eq!(
            (g.centre, g.phase, g.spacing_px, g.thickness_px),
            ([240.0, 135.0], [0.25, 0.5], 16.0, 0.25)
        );
        assert!(
            g.strength > 0.0 && g.strength < 1.0,
            "a quarter-texel line is drawn faint: {}",
            g.strength
        );
        let fine = scaled_grid(
            &GridParams {
                spacing_px: 24.0,
                ..grid
            },
            1.0 / 16.0,
        );
        assert_eq!(fine.strength, 0.0);
        let thick = scaled_grid(
            &GridParams {
                thickness_px: 8.0,
                ..grid
            },
            0.25,
        );
        assert_eq!(thick.strength, 1.0);
    }

    fn blur_of(rows: &[BlurredRow]) -> Blur {
        let mut all = [BlurredRow::default(); MAX_BLURRED];
        all[..rows.len()].copy_from_slice(rows);
        let target = BackdropTarget {
            image: ash::vk::Image::null(),
            view: ash::vk::ImageView::null(),
            format: ash::vk::Format::UNDEFINED,
            size: [480, 270],
            step: 4,
            tex: 9,
            age: 1,
            output: 0,
            composed: 1,
        };
        Blur {
            rows: all,
            count: rows.len(),
            target,
            draw: true,
            valid: true,
            output: OUT,
            uv_max: [1.0, 1.0],
        }
    }

    #[test]
    fn a_blurred_row_finds_its_first_command() {
        let row = |view, row| BlurredRow {
            view,
            row,
            rect: IRect::new(0, 0, 10, 10),
            first: usize::MAX,
        };
        let mut b = blur_of(&[row(2, 7), row(2, 9), row(3, 7)]);
        assert!(!b.blits(2) && !b.blits(3));
        for (at, owner) in [(0, 5), (1, 7), (2, 7), (3, OWNER_MANY), (4, 9)] {
            b.kept(2, at, owner);
        }
        assert_eq!(
            (b.rows[0].first, b.rows[1].first, b.rows[2].first),
            (1, 4, usize::MAX)
        );
        assert!(b.blits(2) && !b.blits(3));
        b.listed(3, &[4, 4, 7, 7, 8]);
        assert_eq!(b.rows[2].first, 2);
        assert!(b.blits(3));
        let mut none = blur_of(&[row(1, 6)]);
        none.listed(1, &[4, 5]);
        assert!(!none.blits(1));
    }
}
