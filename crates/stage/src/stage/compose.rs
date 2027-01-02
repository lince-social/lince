use super::gfx::{Gfx, VulkanGfx};
use super::windows::OnOverlay;
use super::{MAX_OUTPUTS, OutputState, Stage};
use crate::geom::IRect;
use crate::gpu::frame::FastFrame;
use crate::gpu::{
    AcquireWait, FrameEncoder, FrameFence, GpuResult, GridParams, LoadKind, SubmitInfo, Submitted,
    TargetImage,
};
use crate::host::{Host, PresentInfo};
#[cfg(feature = "measure")]
use crate::measure::{FrameCounts, FrameRec, MissReason};
use crate::present::clock::{ClockState, FrameClass};
use crate::present::sampling::{
    Blend, PoseSampler, PoseSnapshot, TICK_NS, blend_for, render_delay,
};
use crate::scene::damage::{MAX_DAMAGE_RECTS, Region};
use crate::scene::drawlist::owner_world_rect;
use crate::scene::streams::{encode_edges, encode_proxies};
use crate::scene::table::Table;
use crate::scene::types::{
    BLOCK_PRIMS, DrawCmd, RootGpu, StyleId, ViewGpu, root_flags, view_flags,
};
use crate::shell::placements::{Authority, ContentRef, Placements, Pose, Row, pl_flags};
#[cfg(test)]
use crate::shell::view::Lod;
use crate::shell::view::{FlatCamera, View, thresholds};
use crate::shell::{DynState, Shell, Stream};
use crate::stage::{GlidePolicy, set_timer};
use crate::text::exact::{TextTables, UPLOAD_BUDGET_BYTES};
#[cfg(target_os = "linux")]
use crate::time::NS_PER_SEC;
#[cfg(feature = "measure")]
use crate::time::thread_cpu_ns;
use crate::time::{Ns, now_ns};
use bytemuck::Pod;
use std::sync::atomic::Ordering;

mod backdrop;

const BASE_VIEWS_PER_OUTPUT: usize = 4 + crate::shell::previews::MAX_SHOWN;
const MAX_VIEWS_PER_OUTPUT: usize =
    BASE_VIEWS_PER_OUTPUT + crate::shell::holes::MAX_HOLES_PER_OUTPUT;
const MAX_OVERLAYS: usize = 4;
pub(crate) const WORLD_STAGING_BYTES: u64 =
    ((1 + super::spatial::MAX_DOOR_VIEWS as u64) * (super::spatial::WORLD_UPLOAD_BYTES + 64 * 1024)
        + 2 * UPLOAD_BUDGET_BYTES as u64
        + (2 << 20))
        .next_power_of_two();

#[derive(Clone, Copy)]
pub(super) struct ViewFrame {
    pub(super) id: u32,
    pub(super) gpu: ViewGpu,
    pub(super) grid: GridParams,
    pub(super) target: IRect,
    pub(super) depth: usize,
}

#[derive(Default)]
pub(super) struct PendingFaces([Option<FacePass>; 2]);

pub(super) struct FacePass {
    pub(super) viewport: IRect,
    pub(super) clip: IRect,
    pub(super) staged: (u32, u32, u32),
}

impl PendingFaces {
    pub(super) fn flush(&mut self, enc: &mut FrameEncoder<'_>, level: usize) {
        for slot in self.0[level..].iter_mut().rev() {
            if let Some(pass) = slot.take() {
                let (view, offset, count) = pass.staged;
                enc.set_scissor(pass.clip);
                enc.set_view(view, pass.viewport);
                enc.draw_prims_spatial(offset, count);
            }
        }
    }

    pub(super) fn draw_spatial(
        &mut self,
        vf: &ViewFrame,
        enc: &mut FrameEncoder<'_>,
        world: Option<&super::spatial::Spatial>,
        pass: FacePass,
    ) {
        let viewport = pass.viewport;
        if let Some((tex, s)) = world.and_then(|w| super::spatial::layer_blit(w, vf.id)) {
            enc.blit(tex, viewport, [s, s]);
        }
        if world.is_some() && vf.gpu.openings[0][2][3] > 0.0 {
            self.0[vf.depth] = Some(pass);
        } else {
            enc.draw_prims_spatial(pass.staged.1, pass.staged.2);
        }
        if let Some((tex, uv)) = world.and_then(|w| super::spatial::over_blit(w, vf.id)) {
            enc.blit(tex, viewport, uv);
        }
    }
}

struct Recorded {
    item_table_bytes: u64,
    surface_table_bytes: u64,
    submitted: Submitted,
    region: Region,
    #[cfg(feature = "measure")]
    commands: u32,
    #[cfg(feature = "measure")]
    prims: u64,
    #[cfg(feature = "measure")]
    t_recorded: Ns,
}

#[cfg(not(feature = "measure"))]
struct FrameCounts;

#[cfg(feature = "measure")]
fn frame_counts() -> FrameCounts {
    FrameCounts::default()
}

#[cfg(not(feature = "measure"))]
#[inline(always)]
fn frame_counts() -> FrameCounts {
    FrameCounts
}

#[derive(Clone, Copy)]
struct FrameTiming {
    #[cfg(feature = "measure")]
    scheduled: Ns,
    #[cfg(feature = "measure")]
    armed_class: u8,
    #[cfg(feature = "measure")]
    cpu_start: Ns,
    #[cfg(feature = "measure")]
    inputs: Ns,
}

impl FrameTiming {
    #[cfg(feature = "measure")]
    fn cpu_ns(self) -> u32 {
        (thread_cpu_ns() - self.cpu_start).min(u32::MAX as u64) as u32
    }
}

pub(super) fn damage_row_in(
    shell: &Shell,
    spatial: &super::spatial::Spatial,
    outputs: &mut [OutputState],
    row: Row,
    bounds: &crate::geom::Rect,
) {
    let pl = &shell.placements;
    let world = owner_world_rect(pl, row, bounds);
    let rank = pl.z_rank[row as usize];
    let Some(ws) = shell.workspaces.get(pl.workspace[row as usize] as usize) else {
        return;
    };
    for &v in &ws.shown_by {
        let view = &shell.views[v as usize];
        let out = &mut outputs[view.output as usize];
        let pad =
            2 + crate::scene::overlay::shadow_pad_px(ws.overlay.shadow_extent, view.px_per_unit());
        let rect = if let Some(room) = spatial.view(v) {
            let h = pl.half_ext[row as usize];
            let area = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]).union(bounds);
            room.face_damage(view, &pl.resolved[row as usize], h, &area, pad)
        } else {
            view.device_rect(&world, pad).intersect(&view.target)
        };
        out.damage.add(rect, rank);
        out.dirty = true;
    }
}

pub(super) fn damage_edges_in(
    shell: &Shell,
    outputs: &mut [OutputState],
    row: Row,
    edge_width: f32,
) {
    let pl = &shell.placements;
    let Some(ws) = shell.workspaces.get(pl.workspace[row as usize] as usize) else {
        return;
    };
    let incident = ws.incident_of(row);
    if incident.is_empty() {
        return;
    }
    let a = pl.resolved[row as usize].pos;
    for &v in &ws.shown_by {
        let view = &shell.views[v as usize];
        let out = &mut outputs[view.output as usize];
        let width_px = (edge_width * view.px_per_unit() as f32).max(1.0);
        let pad = (0.45 * (4.0 * width_px).max(7.0) + 3.0).ceil() as i32;
        for &(_, other) in incident {
            if out.damage.current.is_full() {
                break;
            }
            let b = pl.resolved[other as usize].pos;
            let world = crate::geom::DRect {
                x0: a[0].min(b[0]),
                y0: a[1].min(b[1]),
                x1: a[0].max(b[0]),
                y1: a[1].max(b[1]),
            };
            if let Some(rect) = view.damage_rect(&world, pad) {
                out.damage.add(rect, 0);
            }
        }
        out.dirty = true;
    }
}

#[inline(always)]
fn sampled_pose(
    previous: Option<&PoseSnapshot>,
    next: &PoseSnapshot,
    k: usize,
    sampler: &PoseSampler,
) -> Pose {
    let b = &next.poses[k];
    if !matches!(sampler.blend, Blend::Hermite { .. }) {
        return sampler.sample(None, b);
    }
    let a = previous.and_then(|s| {
        s.poses.get(k).filter(|a| a.0 == b.0).or_else(|| {
            s.poses
                .binary_search_by_key(&b.0, |e| e.0)
                .ok()
                .map(|i| &s.poses[i])
        })
    });
    sampler.sample(a, b)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the pose snapshots and destination of one workspace"
)]
#[inline(never)]
fn resolve_full_run(
    pl: &mut Placements,
    roots: &mut Table<RootGpu>,
    previous: Option<&PoseSnapshot>,
    next: &PoseSnapshot,
    sampler: &PoseSampler,
    workspace: u8,
    glide: bool,
    now: Ns,
) -> (usize, u32) {
    let Some(&(first, _, _)) = next.poses.first() else {
        return (0, 0);
    };
    use std::ops::ControlFlow::{Break, Continue};
    let limit = (pl.len().saturating_sub(first) as usize).min(next.poses.len());
    roots.update_run(first, limit, |row, root| {
        let k = (row - first) as usize;
        let i = row as usize;
        if next.poses[k].0 != row || pl.workspace[i] != workspace {
            return Break(());
        }
        let authority = pl.authority[i];
        if glide
            && matches!(authority, Authority::Physics | Authority::Spring)
            && pl.motion_flags[i] & root_flags::GLIDE == 0
        {
            return Break(());
        }
        if authority == Authority::Held || pl.flags[i] & pl_flags::DEPARTING != 0 {
            return Continue(false);
        }
        let pose = sampled_pose(previous, next, k, sampler);
        if pose == pl.resolved[i] {
            return Continue(false);
        }
        pl.last_move_ns[i] = now;
        pl.resolve_motion_into(row, pose, Some(root.cell), root);
        Continue(true)
    })
}

fn old_boxes_fill_output(
    view: &View,
    pl: &Placements,
    previous: Option<&PoseSnapshot>,
    next: &PoseSnapshot,
    blend: Blend,
    pad: i32,
    output: IRect,
) -> bool {
    const LIMIT: usize = MAX_DAMAGE_RECTS * 4;
    if next.poses.len() < LIMIT || view.visible.len() <= MAX_DAMAGE_RECTS {
        return false;
    }
    let sampler = PoseSampler::new(blend);
    let mut damage = Region::empty();
    let stride = view.visible.len().div_ceil(LIMIT);
    for v in view.visible.iter().step_by(stride) {
        let i = v.row as usize;
        if v.row >= pl.len()
            || pl.workspace[i] != view.workspace
            || pl.authority[i] == Authority::Held
            || pl.hidden(v.row)
        {
            continue;
        }
        let Some(rect) = view.damage_rect(&pl.bounds(v.row), pad) else {
            continue;
        };
        let k = if next.poses.get(i).is_some_and(|p| p.0 == v.row) {
            i
        } else if let Ok(k) = next.poses.binary_search_by_key(&v.row, |p| p.0) {
            k
        } else {
            continue;
        };
        if sampled_pose(previous, next, k, &sampler) != pl.resolved[i]
            && damage.add(rect, pl.z_rank[i], output)
        {
            return true;
        }
    }
    false
}

#[derive(Debug)]
pub(crate) struct ClockStep {
    until: Ns,
    reply: std::sync::mpsc::Sender<()>,
    again: u8,
}

const CLOCK_STEP_AGAIN: u8 = 4;

#[cfg(target_os = "linux")]
fn simulated_fence(at: Ns) -> Option<std::os::fd::OwnedFd> {
    use rustix::time::{TimerfdClockId, TimerfdFlags, timerfd_create};
    let fd = timerfd_create(
        TimerfdClockId::Monotonic,
        TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
    )
    .ok()?;
    arm_simulated_fence(&fd, at).then_some(fd)
}

#[cfg(target_os = "linux")]
fn arm_simulated_fence(fd: &std::os::fd::OwnedFd, at: Ns) -> bool {
    use rustix::time::{Itimerspec, TimerfdTimerFlags, Timespec, timerfd_settime};
    let at = crate::time::timer_ns(at).max(1);
    let value = Timespec {
        tv_sec: (at / NS_PER_SEC) as i64,
        tv_nsec: (at % NS_PER_SEC) as i64,
    };
    timerfd_settime(
        fd,
        TimerfdTimerFlags::ABSTIME,
        &Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: value,
        },
    )
    .is_ok()
}

fn fast_path() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LINCE_STAGE_FAST_PATH")
            .map(|v| v != "off" && v != "0")
            .unwrap_or(true)
    })
}

fn flush_table_null<T: Pod>(
    sink: &mut crate::scene::table::VecSink,
    table: &mut Table<T>,
    n: &mut FrameCounts,
) -> GpuResult<()> {
    if table.dirty().is_empty() {
        return Ok(());
    }
    #[cfg(feature = "measure")]
    {
        n.nodes_written += table.dirty().slots();
        n.single_table = (n.nodes_written == 1).then_some(table.id() as u8);
    }
    let regions = table.flush(sink)?;
    #[cfg(feature = "measure")]
    {
        n.table_regions += regions.as_slice().len() as u32;
    }
    #[cfg(not(feature = "measure"))]
    let _ = (n, regions);
    Ok(())
}

fn flush_table<T: Pod>(
    enc: &mut FrameEncoder<'_>,
    table: &mut Table<T>,
    n: &mut FrameCounts,
) -> GpuResult<u64> {
    let id = table.id();
    let read_past = {
        use crate::gpu::bindings::TableId as Id;
        matches!(id, Id::ExactBase | Id::LadderBase | Id::CurveBase)
    };
    let unfilled = enc.table_unfilled(id);
    if table.dirty().is_empty() && !(read_past && unfilled) {
        return Ok(0);
    }
    let fresh = enc.ensure_table_bytes(id, table.required_bytes())?;
    if fresh {
        table.mark_all_dirty();
    }
    #[cfg(feature = "measure")]
    {
        n.nodes_written += table.dirty().slots();
        n.single_table = (n.nodes_written == 1).then_some(id as u8);
    }
    #[cfg(not(feature = "measure"))]
    let _ = n;
    if read_past && (fresh || unfilled) {
        let bytes = enc.table_bytes(id);
        let written = if let Some(dst) = enc.table_mapping(id, fresh)
            && let Some(slots) = table.flush_whole_into(dst)
        {
            u64::from(slots) * size_of::<T>() as u64
        } else {
            let regions = table.flush_whole(&mut enc.staging(), bytes)?;
            #[cfg(feature = "measure")]
            {
                n.table_regions += regions.as_slice().len() as u32;
            }
            enc.copy_table(id, regions.as_slice())?;
            regions.bytes()
        };
        enc.table_filled(id);
        return Ok(written);
    }
    if unfilled {
        enc.table_filled(id);
    }
    if let Some(dst) = enc.table_mapping(table.id(), fresh)
        && let Some(slots) = table.flush_into(dst)
    {
        return Ok(u64::from(slots) * size_of::<T>() as u64);
    }
    let regions = table.flush(&mut enc.staging())?;
    #[cfg(feature = "measure")]
    {
        n.table_regions += regions.as_slice().len() as u32;
    }
    enc.copy_table(table.id(), regions.as_slice())?;
    Ok(regions.as_slice().iter().map(|r| u64::from(r.len)).sum())
}

const MAX_HOLES: usize = 4;
const MAX_PIECES: usize = 16;

fn grid_step(spacing: f64, zoom: f64) -> f64 {
    if !(zoom.is_finite() && zoom > 0.0) {
        return spacing;
    }
    spacing * (16.0 / (spacing * zoom)).log2().ceil().max(0.0).exp2()
}

pub(super) fn painted_box(view: &crate::shell::view::View, r: &crate::geom::DRect) -> IRect {
    let ppu = view.px_per_unit();
    let cx = view.target.x0 as f64 + view.target.width() as f64 * 0.5;
    let cy = view.target.y0 as f64 + view.target.height() as f64 * 0.5;
    let px = |v: f64| v.clamp(-1.0e9, 1.0e9) as i32;
    IRect {
        x0: px(((r.x0 - view.camera.centre[0]) * ppu + cx - 0.5).ceil()),
        y0: px(((r.y0 - view.camera.centre[1]) * ppu + cy - 0.5).ceil()),
        x1: px(((r.x1 - view.camera.centre[0]) * ppu + cx - 0.5).ceil()),
        y1: px(((r.y1 - view.camera.centre[1]) * ppu + cy - 0.5).ceil()),
    }
}

fn opaque_holes(
    view: &crate::shell::view::View,
    bit: u64,
    windows: &[super::windows::WindowContent],
    pl: &crate::shell::placements::Placements,
    out: &mut [(IRect, Row); MAX_HOLES],
) -> usize {
    if view.camera.rot != 0.0 {
        return 0;
    }
    let mut n = 0;
    for win in windows {
        let Some(r) = win.occluder.filter(|_| win.mapped && win.views & bit != 0) else {
            continue;
        };
        let i = win.row as usize;
        let Some(pose) = pl.resolved.get(i) else {
            continue;
        };
        if pose.is_rotated()
            || pl.opacity.get(i).is_none_or(|&a| a < 1.0)
            || pl
                .flags
                .get(i)
                .is_some_and(|f| f & crate::shell::placements::pl_flags::HIDDEN != 0)
        {
            continue;
        }
        let (origin, m0, m1) = crate::shell::placements::frame_of(pose, pl.half_ext[i]);
        let (x0, y0) = (
            origin[0] + (m0[0] * r[0]) as f64,
            origin[1] + (m1[1] * r[1]) as f64,
        );
        let (x1, y1) = (x0 + (m0[0] * r[2]) as f64, y0 + (m1[1] * r[3]) as f64);
        let hole = painted_box(
            view,
            &crate::geom::DRect {
                x0: x0.min(x1),
                y0: y0.min(y1),
                x1: x0.max(x1),
                y1: y0.max(y1),
            },
        )
        .intersect(&view.target);
        if hole.width() <= 0 || hole.height() <= 0 {
            continue;
        }
        let mut k = n.min(MAX_HOLES - 1);
        if n == MAX_HOLES && out[k].0.area() >= hole.area() {
            continue;
        }
        out[k] = (hole, win.row);
        while k > 0 && out[k - 1].0.area() < out[k].0.area() {
            out.swap(k - 1, k);
            k -= 1;
        }
        n = (n + 1).min(MAX_HOLES);
    }
    n
}

fn subtract(s: IRect, h: IRect, out: &mut [IRect]) -> usize {
    if !s.intersects(&h) {
        out[0] = s;
        return 1;
    }
    let mut n = 0;
    let (my0, my1) = (s.y0.max(h.y0), s.y1.min(h.y1));
    for r in [
        IRect {
            x0: s.x0,
            y0: s.y0,
            x1: s.x1,
            y1: h.y0,
        },
        IRect {
            x0: s.x0,
            y0: h.y1,
            x1: s.x1,
            y1: s.y1,
        },
        IRect {
            x0: s.x0,
            y0: my0,
            x1: h.x0,
            y1: my1,
        },
        IRect {
            x0: h.x1,
            y0: my0,
            x1: s.x1,
            y1: my1,
        },
    ] {
        let r = r.intersect(&s);
        if r.width() > 0 && r.height() > 0 {
            out[n] = r;
            n += 1;
        }
    }
    n
}

fn covered_from(
    list: &crate::scene::drawlist::DrawList,
    cover: Option<(IRect, Row)>,
    clip: IRect,
) -> usize {
    match cover {
        Some((hole, row))
            if clip.x0 >= hole.x0
                && clip.y0 >= hole.y0
                && clip.x1 <= hole.x1
                && clip.y1 <= hole.y1 =>
        {
            list.owner.iter().position(|&o| o == row).unwrap_or(0)
        }
        _ => 0,
    }
}

fn holes_last(list: &[u32], views: &[crate::shell::view::View]) -> [usize; MAX_VIEWS_PER_OUTPUT] {
    let mut order = [0usize; MAX_VIEWS_PER_OUTPUT];
    let mut n = 0;
    for hole in [false, true] {
        for (k, &v) in list.iter().enumerate().take(MAX_VIEWS_PER_OUTPUT) {
            if views.get(v as usize).is_some_and(|view| view.is_hole()) == hole {
                order[n] = k;
                n += 1;
            }
        }
    }
    order
}

fn pieces_around(clip: IRect, holes: &[(IRect, Row)], out: &mut [IRect; MAX_PIECES]) -> usize {
    out[0] = clip;
    let mut n = 1;
    for &(h, _) in holes {
        let mut next = [IRect::default(); MAX_PIECES];
        let mut m = 0;
        for &p in &out[..n] {
            let mut four = [IRect::default(); 4];
            let k = subtract(p, h, &mut four);
            if m + k > MAX_PIECES {
                return n;
            }
            next[m..m + k].copy_from_slice(&four[..k]);
            m += k;
        }
        out[..m].copy_from_slice(&next[..m]);
        n = m;
    }
    n
}

impl<H: Host> Stage<H> {
    pub(crate) fn compose(&mut self, o: usize) {
        self.position_workspace_base(o);
        #[cfg(feature = "measure")]
        let cpu_start = thread_cpu_ns();
        let t_latch = now_ns();
        beat!(self, compose, t_latch);
        self.ensure_stage_arena();
        let ClockState::Armed {
            target: target_vblank,
            latch: _scheduled,
            class: _armed_class,
        } = self.outputs[o].clock.state
        else {
            return;
        };
        let t_present = target_vblank + self.outputs[o].desc.present_latency_ns;
        let mut n = frame_counts();

        let spatial_out = super::spatial::output_is_spatial(&self.spatial, &self.outputs[o]);
        if spatial_out
            || !self.spatial.flat.is_empty()
            || !self.spatial.scale.views.is_empty()
            || self.spatial.worlds.iter().any(|w| w.gpu.is_some())
        {
            self.gfx.want_world_pipelines();
        }
        let _ = self.gfx.late_pipelines_ready();
        if spatial_out && (!self.gfx.world_pipelines_made() || !self.spatial_memory_ready(o)) {
            let ctx = self.arm_ctx(o, t_latch);
            let action = self.outputs[o].clock.compose_deferred(&ctx);
            self.apply_timer(o, action);
            return;
        }

        let worlds = super::spatial::output_is_spatial(&self.spatial, &self.outputs[o])
            || !self.spatial.flat.is_empty()
            || self.spatial.scale.has_buffers()
            || self.spatial.worlds.iter().any(|w| w.gpu.is_some());
        if worlds && let super::gfx::Gfx::Vulkan(vk) = &mut self.gfx {
            let vk = &mut **vk;
            if vk.frames.pin_staging(WORLD_STAGING_BYTES, &mut vk.bindings).is_err() {
                self.defer(o, t_latch);
                return;
            }
        }

        self.on_mail();
        let timing = FrameTiming {
            #[cfg(feature = "measure")]
            scheduled: _scheduled,
            #[cfg(feature = "measure")]
            armed_class: _armed_class as u8,
            #[cfg(feature = "measure")]
            cpu_start,
            #[cfg(feature = "measure")]
            inputs: now_ns(),
        };
        #[cfg(feature = "measure")]
        {
            n.txns_applied = std::mem::take(&mut self.txns_since_frame);
        }

        let _poses_sampled = self.sample_dynamics(o, t_present, t_latch);
        self.present_orbit_pages(o, t_latch);
        #[cfg(feature = "measure")]
        {
            n.poses_sampled = _poses_sampled;
        }
        if !self.gliding.is_empty() && t_latch >= self.next_glide_scan {
            self.settle(t_latch);
        }

        self.latch_surfaces(t_present);

        self.atlas_begin_frame();
        self.place_doorways(o);

        let tier = self.outputs[o].governor.settings();
        let text_mode = self.config().text_mode as u32;
        let mut views: [Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT] = [None; MAX_VIEWS_PER_OUTPUT];
        let view_count = self.outputs[o]
            .views
            .len()
            .min(BASE_VIEWS_PER_OUTPUT + self.holes_on(o))
            .min(MAX_VIEWS_PER_OUTPUT);
        let order = holes_last(&self.outputs[o].views[..view_count], &self.shell.views);
        for &k in &order[..view_count] {
            let vi = self.outputs[o].views[k];
            if self.shell.views[vi as usize].is_hole() && !self.aim_hole(vi) {
                continue;
            }
            if self.is_spatial(vi) {
                if let Some((gpu, target)) = self.spatial_frame(o, vi, t_present, t_latch) {
                    let mut depth = 0;
                    if let Some((parent, mask)) = self.spatial.entrance_mask(vi) {
                        let Some(src) = views[..k].iter_mut().flatten().find(|vf| vf.id == parent)
                        else {
                            continue;
                        };
                        let Some(slot) = src.gpu.openings.iter_mut().find(|o| o[2][3] == 0.) else {
                            continue;
                        };
                        *slot = mask;
                        depth = src.depth + 1;
                    }
                    views[k] = Some(ViewFrame {
                        id: vi,
                        gpu,
                        grid: GridParams::default(),
                        target,
                        depth,
                    });
                }
                continue;
            }
            let sweep_x = self.sweep_centre(vi, t_present);
            let slide = self.slide_centre(vi, t_present);
            let view = &mut self.shell.views[vi as usize];
            if let Some(c) = slide {
                let steady =
                    t_present.saturating_sub(view.last_scale_change_ns) >= thresholds::SETTLE_NS;
                view.set_centre(c, t_latch, steady);
            }
            let (prev_cam, prev_flags): (FlatCamera, u32) = (view.camera, view.gpu_flags);
            if let Some(x) = sweep_x {
                let steady =
                    t_present.saturating_sub(view.last_scale_change_ns) >= thresholds::SETTLE_NS;
                let y = view.camera.centre[1];
                view.set_centre([x, y], t_latch, steady);
            }
            self.follow_camera(vi);
            let view = &mut self.shell.views[vi as usize];
            if view.live_bias != tier.live_bias {
                view.live_bias = tier.live_bias;
                view.placements_changed = true;
            }
            let extra = if tier.no_shadows {
                view_flags::NO_SHADOW
            } else {
                0
            };
            let mut gpu = view.view_gpu(t_present, extra);
            gpu.text_mode = text_mode;
            let mut redraw_flags = view_flags::SCALING | view_flags::NO_SHADOW;
            if view.camera.rot != 0.0 {
                redraw_flags |= view_flags::MOVING;
            }
            if view.camera != prev_cam
                || view.drawn_camera != Some(view.camera)
                || (gpu.flags ^ prev_flags) & redraw_flags != 0
            {
                self.outputs[o].damage.add_full();
            }
            self.demand_scratch.clear();
            if view.needs_update() || view.settled_off_scale() {
                #[cfg(feature = "measure")]
                {
                    n.view_updates += 1;
                }
                self.counters.view_updates += 1;
                let wsi = view.workspace as usize;
                let ws = &self.shell.workspaces[wsi];
                let items = &self.items;
                let pl = &self.shell.placements;
                let surfaces = &self.surfaces;
                let opaque = |row: Row| match pl.content[row as usize] {
                    ContentRef::Native(i) => items
                        .get(i as usize)
                        .and_then(|it| it.opaque)
                        .map(|r| owner_world_rect(pl, row, &r)),
                    ContentRef::Window(w) => surfaces
                        .windows
                        .get(w as usize)
                        .and_then(|win| win.occluder)
                        .and_then(|r| {
                            let i = row as usize;
                            let pose = &pl.resolved[i];
                            if pose.is_rotated()
                                || pl.opacity.get(i).is_none_or(|&a| a < 1.0)
                                || pl.flags.get(i).is_some_and(|f| {
                                    f & crate::shell::placements::pl_flags::HIDDEN != 0
                                })
                            {
                                return None;
                            }
                            let (origin, m0, m1) =
                                crate::shell::placements::frame_of(pose, pl.half_ext[row as usize]);
                            let (x0, y0) = (
                                origin[0] + (m0[0] * r[0]) as f64,
                                origin[1] + (m1[1] * r[1]) as f64,
                            );
                            Some(crate::geom::DRect {
                                x0,
                                y0,
                                x1: x0 + (m0[0] * r[2]) as f64,
                                y1: y0 + (m1[1] * r[3]) as f64,
                            })
                        }),
                    ContentRef::None => None,
                };
                view.update(
                    pl,
                    &ws.members,
                    &ws.z_list,
                    opaque,
                    &mut self.demand_scratch,
                );
            } else {
                view.promote_core(&self.shell.placements, &mut self.demand_scratch);
            }
            if !self.surfaces.windows.is_empty()
                && self.surfaces.window_zoom.get(vi as usize) != Some(&view.camera.zoom)
            {
                let zoom = view.camera.zoom;
                if self.surfaces.window_zoom.len() <= vi as usize {
                    self.surfaces.window_zoom.resize(vi as usize + 1, 0.0);
                }
                self.surfaces.window_zoom[vi as usize] = zoom;
                let visible = std::mem::take(&mut self.shell.views[vi as usize].visible);
                self.note_window_visibility(vi, &visible);
                self.shell.views[vi as usize].visible = visible;
            }
            self.apply_demand_changes();
            let view = &self.shell.views[vi as usize];
            let bg = &self.shell.workspaces[view.workspace as usize].background;
            let ppu = view.px_per_unit();
            let step = grid_step(bg.spacing, view.camera.zoom);
            let spacing_px = (step * ppu) as f32;
            let grid = GridParams {
                bg: bg.bg,
                line: bg.line,
                centre: [
                    view.target.x0 as f32 + view.target.width() as f32 * 0.5,
                    view.target.y0 as f32 + view.target.height() as f32 * 0.5,
                ],
                phase: [
                    (view.camera.centre[0] / step).rem_euclid(1.0) as f32,
                    (view.camera.centre[1] / step).rem_euclid(1.0) as f32,
                ],
                spacing_px,
                thickness_px: (bg.thickness * view.px_per_logical).max(1.0),
                strength: if bg.strength > 0.0 && spacing_px.is_finite() {
                    ((spacing_px - 2.0) * 0.5).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                reach: bg.strength.clamp(0.0, 1.0) * 0.5,
            };
            views[k] = Some(ViewFrame {
                id: vi,
                gpu,
                grid,
                target: view.target,
                depth: 0,
            });
            if gpu.flags & view_flags::SCALING != 0 {
                self.ensure_view_ladder(vi);
            } else if gpu.flags & view_flags::AXIS_ALIGNED != 0 {
                let ctx = self.text.ctx_for_scale(gpu.px_per_unit);
                if ctx != self.shell.views[vi as usize].exact_ctx {
                    self.shell.views[vi as usize].exact_ctx = ctx;
                    if let Some(f) = views[k].as_mut() {
                        f.gpu.exact_ctx = ctx;
                    }
                    self.ensure_view_exact(vi);
                }
            }
            self.flat_splats_frame(vi, t_latch);
        }
        self.report_doorways();
        for vf in views.iter().flatten() {
            let wsi = self.shell.views[vf.id as usize].workspace as usize;
            self.overlay_tick(wsi);
        }
        #[cfg(feature = "measure")]
        let _t_built_views = now_ns();

        self.media_frame(o, t_present);

        let continuous = self.continuous(o);
        let quiet = |s: &Self| {
            s.outputs[o].damage.current.is_empty()
                && !s.text.has_pending()
                && !s.surfaces.images.wants_frame(o)
                && !s.surfaces.captures.wants_frame(o)
        };
        if !self.session_locked
            && self.surfaces.planes.overlay_due(o)
            && quiet(self)
            && self.overlay_step(o, target_vblank, t_latch, timing, &views, continuous)
        {
            return;
        }
        if quiet(self) {
            if self.cursor_wants_commit(o) {
                let told = self.seat.cursor_sent.get(o).copied().unwrap_or_default();
                let cursor = self.take_cursor_update(o);
                let serial = self.serial + 1;
                let took = cursor != crate::host::CursorUpdate::Unchanged
                    && self.host.present_cursor(o, serial, target_vblank, cursor);
                if !took && let Some(s) = self.seat.cursor_sent.get_mut(o) {
                    *s = told;
                }
                if took {
                    self.serial = serial;
                    self.counters.cursor_commits += 1;
                    let action = self.outputs[o].clock.frame_submitted(continuous);
                    self.apply_timer(o, action);
                    self.status.idle[o].store(false, Ordering::Relaxed);
                    self.surfaces_frame_done(o, target_vblank);
                    return;
                }
            }
            let action = if continuous {
                let ctx = self.arm_ctx(o, t_latch);
                self.outputs[o].clock.compose_deferred(&ctx)
            } else {
                self.outputs[o].governor.on_idle();
                self.outputs[o].clock.compose_idle()
            };
            self.surfaces_frame_done(o, target_vblank);
            self.surfaces_shown(
                o,
                self.serial,
                target_vblank + self.outputs[o].desc.present_latency_ns,
                false,
                None,
            );
            self.apply_timer(o, action);
            self.frames_presented(o, target_vblank);
            self.status.idle[o].store(
                self.outputs[o].clock.state == ClockState::Idle,
                Ordering::Relaxed,
            );
            return;
        }

        if self.session_locked {
            self.outputs[o].damage.add_full();
        }
        if self.plane_step(o, target_vblank, t_latch, timing, &views, continuous) {
            return;
        }

        let Some(acquired) = self.host.acquire(o) else {
            self.defer(o, t_latch);
            return;
        };

        for vf in views.iter().flatten() {
            let wsi = self.shell.views[vf.id as usize].workspace as usize;
            self.encode_streams(wsi);
            if self.shell.views[vf.id as usize].list_dirty {
                self.rebuild_list(vf.id);
                #[cfg(feature = "measure")]
                {
                    n.list_rebuilds += 1;
                }
            }
            #[cfg(feature = "measure")]
            if let Some(cmd) = self.lists[vf.id as usize].cmds.first()
                && cmd.class() == crate::scene::types::CmdClass::Edges
            {
                n.list_edges = n.list_edges.saturating_add(cmd.instance_count);
            }
        }
        self.send_raster_requests();
        #[cfg(feature = "measure")]
        let t_built = now_ns();

        self.prepare_window_captures(o);
        let lock_view = if self.session_locked {
            let id = self.outputs[o]
                .lock
                .window
                .and_then(|w| self.surfaces.windows.get(w as usize))
                .filter(|w| w.mapped && !w.chunk.is_empty())
                .and_then(|w| self.view_of_row(o, w.row));
            for view in &mut views {
                if !view.is_some_and(|v| Some(v.id) == id && v.gpu.flags & view_flags::SPATIAL == 0)
                {
                    *view = None;
                }
            }
            views.iter().any(Option::is_some)
        } else {
            false
        };
        let serial = self.serial + 1;
        self.bind_scale_runs(o);
        let recorded = match self.record(
            o,
            serial,
            acquired.image,
            acquired.wait,
            &views,
            t_present,
            &mut n,
        ) {
            Ok(r) => r,
            Err(_) => {
                self.mark_tables_dirty();
                #[cfg(feature = "measure")]
                for scene in &mut self.spatial.worlds {
                    if let Some(p) = &mut scene.population {
                        p.finish(false);
                    }
                }
                self.surfaces.requeue_uploads(serial);
                self.images_rolled_back();
                self.captures_rolled_back();
                self.defer(o, t_latch);
                return;
            }
        };
        let t_submitted = now_ns();
        self.publish_atlas_stats();
        (self.counters.fast_replays, self.counters.fast_records) = self.gfx.fast_counts();
        self.serial = serial;
        if recorded.item_table_bytes != 0 {
            self.status
                .item_table_bytes
                .fetch_add(recorded.item_table_bytes, Ordering::Relaxed);
        }
        if recorded.surface_table_bytes != 0 {
            self.status
                .surface_table_bytes
                .fetch_add(recorded.surface_table_bytes, Ordering::Relaxed);
        }
        self.images_committed(serial);
        self.spatial.scale.committed(serial, t_latch);
        #[cfg(feature = "measure")]
        for scene in &mut self.spatial.worlds {
            if let Some(p) = &mut scene.population {
                p.finish(true);
            }
        }
        self.captures_committed(serial);
        self.status.submissions.fetch_add(1, Ordering::Relaxed);
        self.status.frames[o].fetch_add(1, Ordering::Relaxed);

        let spatial = super::spatial::output_is_spatial(&self.spatial, &self.outputs[o]);
        #[cfg(feature = "measure")]
        let spatial_tier = views
            .iter()
            .flatten()
            .find_map(|vf| self.spatial.view(vf.id).map(|sv| sv.tier as u8));
        let class = if spatial {
            FrameClass::Spatial
        } else if recorded.region.is_full() {
            FrameClass::FullFlat
        } else {
            FrameClass::Partial
        };
        let mut moving_world = false;
        for vf in views.iter().flatten() {
            let super::spatial::Spatial {
                worlds,
                views: spatial_views,
                ..
            } = &mut self.spatial;
            if let Some(sv) = spatial_views.iter_mut().find(|s| s.view == vf.id) {
                if sv.redraw_layer || sv.redraw_over {
                    sv.governor.submitted(serial, sv.predicted);
                }
                if sv.redraw_layer {
                    moving_world |= sv.drew_moving;
                    #[cfg(feature = "measure")]
                    if let Some((_, samples)) =
                        sv.layer.as_ref().and_then(|layer| layer.last_render)
                    {
                        self.status.world_draws[usize::from(vf.depth > 0)][sv.tier]
                            [usize::from(samples > 1)]
                        .fetch_add(1, Ordering::Relaxed);
                    }
                    sv.layer_shows = Some((
                        sv.camera,
                        sv.tier,
                        worlds
                            .get(sv.world)
                            .map(|w| w.world.serials)
                            .unwrap_or_default(),
                        sv.culled_uploads,
                    ));
                    sv.redraw_layer = false;
                }
            }
        }
        #[cfg(feature = "measure")]
        {
            let bounds = self.outputs[o].damage.bounds();
            n.commands = recorded.commands;
            n.prims_drawn = recorded.prims.min(u32::MAX as u64) as u32;
            n.damage_px = if recorded.region.is_full() {
                bounds.area() as u32
            } else {
                recorded
                    .region
                    .rects()
                    .iter()
                    .map(|d| d.rect.area())
                    .sum::<i64>() as u32
            };
            n.passes = 1;
            n.upload_bytes += recorded.submitted.staging_bytes as u32;
        }

        self.outputs[o].damage.frame_composed();
        for vf in views.iter().flatten() {
            let view = &mut self.shell.views[vf.id as usize];
            view.drawn_camera = Some(view.camera);
        }
        #[cfg(target_os = "linux")]
        self.gfx
            .fence_deadline(&recorded.submitted.fence, serial, target_vblank);
        #[cfg(target_os = "linux")]
        if let FrameFence::SyncFile(fd) = &recorded.submitted.fence {
            self.host
                .render_done(o, serial, std::os::fd::AsFd::as_fd(fd));
        }
        let cursor = if self.host.has_cursor_plane(o) {
            self.take_cursor_update(o)
        } else {
            crate::host::CursorUpdate::Unchanged
        };
        self.host.present(
            o,
            PresentInfo {
                serial,
                target_vblank,
                target: acquired.image,
                present_wait: recorded.submitted.present_wait,
            },
            &recorded.region,
            cursor,
        );
        self.media_submitted(o, serial);
        if lock_view {
            self.outputs[o].lock.first.get_or_insert(serial);
        } else if self.session_locked {
            self.outputs[o].lock.reset();
        }
        self.overlays_presented(o, serial);
        self.surfaces_frame_done(o, target_vblank);
        let t_committed = now_ns();

        let out = &mut self.outputs[o];
        let predicted = self
            .gpu_queue
            .submit_frame(t_committed, class, &out.clock.lead);
        if let ClockState::Armed { latch, target, .. } = out.clock.state {
            out.clock.state = ClockState::Armed {
                latch,
                target,
                class,
            };
        }
        out.last_class = class;
        let action = out.clock.frame_submitted(continuous);
        set_timer(&out.timer, action);
        out.clock
            .lead
            .record_cpu(class, (t_committed - t_latch).min(u32::MAX as u64) as u32);
        out.recent.push(super::Composed {
            serial,
            moving_world,
            covers_turn: self.covers_turn,
            target_vblank,
            t_submitted,
        });
        #[cfg(feature = "measure")]
        out.recs.push(FrameRec {
            output: o as u8,
            serial,
            covers_input: self.covers_input,
            covers_turn: self.covers_turn,
            target_vblank,
            t_scheduled: timing.scheduled,
            armed_class: timing.armed_class,
            class: class as u8,
            tier: spatial_tier.unwrap_or(out.governor.tier),
            target_age: acquired.image.age,
            t_latch,
            t_inputs: timing.inputs,
            t_built,
            t_recorded: recorded.t_recorded,
            t_submitted,
            t_committed,
            t_gpu_done: 0,
            t_flip: 0,
            t_presented: 0,
            gpu_ns: [0; 6],
            gpu_total_ns: 0,
            fragments: 0,
            gpu_req_mhz: 0,
            gpu_act_mhz: 0,
            gpu_throttled: false,
            cpu_ns: timing.cpu_ns(),
            n,
            late: false,
            continuous: false,
            why: MissReason::None,
        });
        let slot = recorded.submitted.slot;
        match recorded.submitted.fence {
            #[cfg(target_os = "linux")]
            FrameFence::SyncFile(fd) => {
                self.counters.fence_sync_files += 1;
                self.register_fence(slot, Some(fd), serial, o, class, predicted);
            }
            FrameFence::Timeline => {
                #[cfg(target_os = "linux")]
                {
                    self.counters.fence_eventfds += 1;
                    self.register_fence(slot, None, serial, o, class, predicted);
                }
                #[cfg(not(target_os = "linux"))]
                {
                    self.in_flight[slot] = Some(super::InFlight {
                        serial,
                        output: o,
                        class,
                        predicted_ns: predicted,
                    });
                }
            }
            FrameFence::Done => self.frame_completed(serial, slot, o, class, predicted),
        }

        self.effect_slice_after_frame(o, t_committed);

        if self.text.has_pending() {
            self.outputs[o].dirty = true;
        }
        if super::spatial::wants_frame(&self.spatial, &self.outputs[o]) {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
        self.backdrop_follow_up(o, &recorded.region);
        self.status
            .text_quiet
            .store(self.text.is_quiet(), Ordering::Relaxed);
        for vf in views.iter().flatten() {
            if vf.gpu.flags & view_flags::SCALING != 0
                && let Some(at) = self.shell.views[vf.id as usize].settle_at()
            {
                let action = self.outputs[o].clock.request_wake(t_committed, at);
                set_timer(&self.outputs[o].timer, action);
            }
        }
        if !self.gliding.is_empty() && self.next_glide_scan <= t_latch {
            self.schedule_settle(t_latch, 1 << o);
        }
    }

    pub(crate) fn cursor_wants_commit(&self, o: usize) -> bool {
        self.host.has_cursor_plane(o) && self.cursor_pending(o)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the frame's own values, passed down from compose"
    )]
    fn plane_step(
        &mut self,
        o: usize,
        target_vblank: Ns,
        t_latch: Ns,
        timing: FrameTiming,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
        continuous: bool,
    ) -> bool {
        if self.session_locked {
            self.plan_overlays(o, views);
            return false;
        }
        self.scanout_hint(o, views);
        if let Some((buffer, src, tearing)) = self.direct_candidate(o, views)
            && self.direct_step(
                o,
                buffer,
                src,
                tearing,
                target_vblank,
                t_latch,
                timing,
                views,
                continuous,
            )
        {
            return true;
        }
        self.plan_overlays(o, views);
        false
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the frame's own values, passed down from compose"
    )]
    fn direct_step(
        &mut self,
        o: usize,
        buffer: u64,
        src: [u32; 4],
        tearing: bool,
        target_vblank: Ns,
        t_latch: Ns,
        timing: FrameTiming,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
        continuous: bool,
    ) -> bool {
        #[cfg(not(feature = "measure"))]
        let _ = (t_latch, timing);
        let plan = {
            let crate::stage::Stage { host, surfaces, .. } = self;
            let Some(desc) = surfaces.dmabuf_desc(buffer) else {
                return false;
            };
            let c = crate::host::PlaneCandidate {
                buffer,
                dmabuf: desc,
                src,
                dst: [0, 0, src[2] as i32, src[3] as i32],
                opaque: true,
                tearing,
            };
            host.plan_planes(o, std::slice::from_ref(&c))
        };
        self.set_planned(o, true);
        if plan.direct != Some(buffer) {
            self.host.plan_planes(o, &[]);
            self.set_planned(o, false);
            return false;
        }
        let serial = self.serial + 1;
        let told = self.seat.cursor_sent.get(o).copied().unwrap_or_default();
        let cursor = if self.host.has_cursor_plane(o) {
            self.take_cursor_update(o)
        } else {
            crate::host::CursorUpdate::Unchanged
        };
        if !self.host.present_direct(o, serial, target_vblank, cursor) {
            if let Some(s) = self.seat.cursor_sent.get_mut(o) {
                *s = told;
            }
            self.host.plan_planes(o, &[]);
            self.set_planned(o, false);
            return false;
        }
        let t_committed = now_ns();
        self.serial = serial;
        self.surfaces_frame_done(o, target_vblank);
        self.plane_holds(o, buffer);
        if let Some(v) = self.surfaces.planes.overlays.get_mut(o) {
            v.clear();
        }
        self.surfaces.planes.set_overlay_due(o, false);
        self.counters.direct_frames += 1;
        self.status.frames[o].fetch_add(1, Ordering::Relaxed);
        self.outputs[o].damage.frame_scanned_out();
        for vf in views.iter().flatten() {
            let view = &mut self.shell.views[vf.id as usize];
            view.drawn_camera = Some(view.camera);
        }
        let out = &mut self.outputs[o];
        if let ClockState::Armed { latch, target, .. } = out.clock.state {
            out.clock.state = ClockState::Armed {
                latch,
                target,
                class: FrameClass::Partial,
            };
        }
        out.last_class = FrameClass::Partial;
        let action = out.clock.frame_submitted(continuous);
        set_timer(&out.timer, action);
        self.status.idle[o].store(false, Ordering::Relaxed);
        let out = &mut self.outputs[o];
        out.recent.push(super::Composed {
            serial,
            moving_world: false,
            covers_turn: self.covers_turn,
            target_vblank,
            t_submitted: t_committed,
        });
        #[cfg(feature = "measure")]
        out.recs.push(FrameRec {
            output: o as u8,
            serial,
            covers_input: self.covers_input,
            covers_turn: self.covers_turn,
            target_vblank,
            t_scheduled: timing.scheduled,
            armed_class: timing.armed_class,
            class: FrameClass::Partial as u8,
            tier: 0,
            target_age: 0,
            t_latch,
            t_inputs: timing.inputs,
            t_built: t_committed,
            t_recorded: t_committed,
            t_submitted: t_committed,
            t_committed,
            t_gpu_done: t_committed,
            t_flip: 0,
            t_presented: 0,
            gpu_ns: [0; 6],
            gpu_total_ns: 0,
            fragments: 0,
            gpu_req_mhz: 0,
            gpu_act_mhz: 0,
            gpu_throttled: false,
            cpu_ns: timing.cpu_ns(),
            n: FrameCounts {
                passes: 0,
                ..FrameCounts::default()
            },
            late: false,
            continuous: false,
            why: MissReason::None,
        });
        true
    }

    fn direct_candidate(
        &self,
        o: usize,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
    ) -> Option<(u64, [u32; 4], bool)> {
        if self.surfaces.captures.wants_frame(o)
            || self.surfaces.images.wants_frame(o)
            || self.text.has_pending()
        {
            return None;
        }
        let ts = self.covering_surface(o, views).ok()??;
        let (w, h) = (self.outputs[o].desc.width, self.outputs[o].desc.height);
        let (buffer, src, opaque) = self.surfaces.direct_buffer(ts.surface, ts.size)?;
        if !opaque || [src[2], src[3]] != [w, h] {
            return None;
        }
        Some((buffer, src, self.surfaces.tearing(ts.surface)))
    }

    fn covering_surface(
        &self,
        o: usize,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
    ) -> Result<Option<crate::surfaces::TreeSurface>, ()> {
        if self.surfaces.windows.is_empty() {
            return Ok(None);
        }
        let out = &self.outputs[o];
        let (w, h) = (out.desc.width, out.desc.height);
        let mut window = None;
        for (k, vf) in views.iter().flatten().enumerate() {
            if vf.gpu.flags & view_flags::SPATIAL != 0 {
                return Ok(None);
            }
            if self.shell.views[vf.id as usize].list_dirty {
                return Err(());
            }
            let list = &self.lists[vf.id as usize];
            if k == 0 {
                let Some(row) = list
                    .cmds
                    .len()
                    .checked_sub(1)
                    .and_then(|last| list.owner.get(last).copied())
                else {
                    return Ok(None);
                };
                let Some(ContentRef::Window(win)) =
                    self.shell.placements.content.get(row as usize).copied()
                else {
                    return Ok(None);
                };
                window = Some((vf.id, row, win));
            } else if !list.cmds.is_empty() {
                return Ok(None);
            }
        }
        let Some((vi, row, win)) = window else {
            return Ok(None);
        };
        Ok((|| {
            let wc = self
                .surfaces
                .windows
                .get(win as usize)
                .filter(|wc| wc.mapped)?;
            let ts = self.surfaces.single_shown(wc)?;
            let pl = &self.shell.placements;
            let r = row as usize;
            let pose = pl.resolved.get(r)?;
            if pose.is_rotated()
                || pl.opacity.get(r).is_none_or(|&a| a < 1.0)
                || pl
                    .flags
                    .get(r)
                    .is_some_and(|f| f & crate::shell::placements::pl_flags::HIDDEN != 0)
            {
                return None;
            }
            let view = &self.shell.views[vi as usize];
            if view.camera.rot != 0.0 || view.target != IRect::from_size(w, h) {
                return None;
            }
            let (origin, m0, m1) = crate::shell::placements::frame_of(pose, pl.half_ext[r]);
            let x0 = origin[0] + (m0[0] * ts.offset[0] + m1[0] * ts.offset[1]) as f64;
            let y0 = origin[1] + (m0[1] * ts.offset[0] + m1[1] * ts.offset[1]) as f64;
            let ppu = view.px_per_unit();
            let (cx, cy) = (
                view.target.width() as f64 * 0.5,
                view.target.height() as f64 * 0.5,
            );
            let dx0 = (x0 - view.camera.centre[0]) * ppu + cx;
            let dy0 = (y0 - view.camera.centre[1]) * ppu + cy;
            let dw = ts.size[0] as f64 * m0[0] as f64 * ppu;
            let dh = ts.size[1] as f64 * m1[1] as f64 * ppu;
            let close = |a: f64, b: f64| (a - b).abs() < 0.5;
            (close(dx0, 0.0) && close(dy0, 0.0) && close(dw, w as f64) && close(dh, h as f64))
                .then_some(ts)
        })())
    }

    fn scanout_hint(&mut self, o: usize, views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT]) {
        let Ok(now) = self
            .covering_surface(o, views)
            .map(|t| t.map(|t| t.surface))
        else {
            return;
        };
        let hints = &mut self.surfaces.planes.scanout_hint;
        if hints.len() <= o {
            hints.resize(o + 1, None);
        }
        let was = hints[o];
        if was == now || (now.is_some() && self.host.scanout_tranche(o).is_none()) {
            return;
        }
        self.surfaces.planes.scanout_hint[o] = now;
        if let Some(surface) = was {
            self.surfaces
                .events
                .push(crate::surfaces::SurfaceEvent::Scanout {
                    surface,
                    output: o,
                    candidate: false,
                });
        }
        if let Some(surface) = now {
            self.surfaces
                .events
                .push(crate::surfaces::SurfaceEvent::Scanout {
                    surface,
                    output: o,
                    candidate: true,
                });
        }
    }

    fn set_planned(&mut self, o: usize, on: bool) {
        let p = &mut self.surfaces.planes.planned;
        if p.len() <= o {
            p.resize(o + 1, false);
        }
        p[o] = on;
    }

    pub(crate) fn planes_flipped(&mut self, o: usize) {
        let released = self.host.take_released(o);
        if !released.is_empty() {
            self.planes_released(o, released);
        }
    }

    fn overlay_candidates(
        &self,
        o: usize,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
        out: &mut Vec<(OnOverlay, [u32; 4])>,
    ) {
        out.clear();
        if self.session_locked
            || self.surfaces.windows.is_empty()
            || self.surfaces.captures.wants_frame(o)
            || self.surfaces.captures.captures_output(o)
        {
            return;
        }
        let mut bottom = None;
        for (k, vf) in views.iter().enumerate() {
            let Some(vf) = vf else {
                continue;
            };
            if vf.gpu.flags & view_flags::SPATIAL != 0
                || self.shell.views[vf.id as usize].list_dirty
            {
                return;
            }
            if k == 0 {
                bottom = Some(vf.id);
            }
        }
        let Some(vi) = bottom.filter(|&v| v < 64) else {
            return;
        };
        let view = &self.shell.views[vi as usize];
        if view.camera.rot != 0.0 || view.is_overlay() {
            return;
        }
        let (w, h) = (
            self.outputs[o].desc.width as f64,
            self.outputs[o].desc.height as f64,
        );
        let list = &self.lists[vi as usize];
        let pl = &self.shell.placements;
        let ppu = view.px_per_unit();
        let (cx, cy) = (
            view.target.x0 as f64 + view.target.width() as f64 * 0.5,
            view.target.y0 as f64 + view.target.height() as f64 * 0.5,
        );
        let meets = |l: &crate::scene::drawlist::DrawList,
                     v: &crate::shell::view::View,
                     j: usize,
                     dst: &IRect| {
            let owner = l.owner[j];
            owner == crate::scene::drawlist::OWNER_MANY
                || v.device_rect(&owner_world_rect(pl, owner, &l.bounds[j]), 2)
                    .intersects(dst)
        };
        let mut found: [(usize, OnOverlay, [u32; 4]); MAX_OVERLAYS] = [(
            0,
            OnOverlay {
                window: 0,
                row: 0,
                buffer: 0,
                dst: IRect::default(),
            },
            [0; 4],
        ); MAX_OVERLAYS];
        let mut n = 0;
        let now = now_ns();
        for (wi, win) in self.surfaces.windows.iter().enumerate() {
            if n == MAX_OVERLAYS {
                break;
            }
            if !win.mapped || win.views & (1 << vi) == 0 {
                continue;
            }
            let Some(ts) = self.surfaces.single_shown(win) else {
                continue;
            };
            let staying = self.surfaces.planes.on_overlay(o, win.row);
            let Some((buffer, src)) = self
                .surfaces
                .overlay_buffer(ts.surface, ts.size, now, staying)
            else {
                continue;
            };
            let r = win.row as usize;
            let Some(pose) = pl.resolved.get(r) else {
                continue;
            };
            if pose.is_rotated()
                || pl.opacity.get(r).is_none_or(|&a| a < 1.0)
                || pl
                    .flags
                    .get(r)
                    .is_some_and(|f| f & crate::shell::placements::pl_flags::HIDDEN != 0)
            {
                continue;
            }
            let (origin, m0, m1) = crate::shell::placements::frame_of(pose, pl.half_ext[r]);
            let x0 = origin[0] + (m0[0] * ts.offset[0] + m1[0] * ts.offset[1]) as f64;
            let y0 = origin[1] + (m0[1] * ts.offset[0] + m1[1] * ts.offset[1]) as f64;
            let dx0 = ((x0 - view.camera.centre[0]) * ppu + cx).round();
            let dy0 = ((y0 - view.camera.centre[1]) * ppu + cy).round();
            let dw = (ts.size[0] as f64 * m0[0] as f64 * ppu).round();
            let dh = (ts.size[1] as f64 * m1[1] as f64 * ppu).round();
            let t = view.target;
            let inside = dw >= 1.0
                && dh >= 1.0
                && dx0 >= (t.x0 as f64).max(0.0)
                && dy0 >= (t.y0 as f64).max(0.0)
                && dx0 + dw <= (t.x1 as f64).min(w)
                && dy0 + dh <= (t.y1 as f64).min(h);
            if !inside {
                continue;
            }
            let dst = IRect {
                x0: dx0 as i32,
                y0: dy0 as i32,
                x1: (dx0 + dw) as i32,
                y1: (dy0 + dh) as i32,
            };
            let Some(at) = list.owner.iter().rposition(|&ow| ow == win.row) else {
                continue;
            };
            if (at + 1..list.cmds.len()).any(|j| meets(list, view, j, &dst)) {
                continue;
            }
            let layered = views.iter().skip(1).flatten().any(|vf| {
                let l = &self.lists[vf.id as usize];
                let v = &self.shell.views[vf.id as usize];
                (0..l.cmds.len()).any(|j| meets(l, v, j, &dst))
            });
            if layered {
                continue;
            }
            found[n] = (
                at,
                OnOverlay {
                    window: wi as u32,
                    row: win.row,
                    buffer,
                    dst,
                },
                src,
            );
            n += 1;
        }
        found[..n].sort_unstable_by_key(|f| f.0);
        out.extend(found[..n].iter().map(|f| (f.1, f.2)));
    }

    fn plan_overlay_candidates(
        &mut self,
        o: usize,
        cands: &[(OnOverlay, [u32; 4])],
    ) -> Option<crate::host::PlanePlan> {
        let plan = {
            let Stage { host, surfaces, .. } = self;
            let mut each = cands.iter().filter_map(|(c, src)| {
                surfaces
                    .dmabuf_desc(c.buffer)
                    .map(|dmabuf| crate::host::PlaneCandidate {
                        buffer: c.buffer,
                        dmabuf,
                        src: *src,
                        dst: [c.dst.x0, c.dst.y0, c.dst.width(), c.dst.height()],
                        opaque: true,
                        tearing: false,
                    })
            });
            each.next().map(|first| {
                let mut list = [first; MAX_OVERLAYS];
                let mut n = 1;
                for c in each.take(MAX_OVERLAYS - 1) {
                    list[n] = c;
                    n += 1;
                }
                host.plan_planes(o, &list[..n])
            })
        };
        match plan {
            Some(plan) if plan.direct.is_none() => {
                self.set_planned(o, true);
                Some(plan)
            }
            _ => {
                self.host.plan_planes(o, &[]);
                self.set_planned(o, false);
                None
            }
        }
    }

    fn plan_overlays(&mut self, o: usize, views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT]) {
        let planes = &mut self.surfaces.planes;
        if planes.overlays.len() <= o {
            planes.overlays.resize_with(o + 1, Vec::new);
        }
        let mut cands = std::mem::take(&mut planes.candidates);
        self.overlay_candidates(o, views, &mut cands);
        let mut was = std::mem::take(&mut self.surfaces.planes.overlays[o]);
        let mut now = std::mem::take(&mut self.surfaces.planes.overlays_spare);
        now.clear();
        if cands.is_empty() {
            if self
                .surfaces
                .planes
                .planned
                .get(o)
                .copied()
                .unwrap_or(false)
            {
                self.host.plan_planes(o, &[]);
                self.set_planned(o, false);
            }
        } else if let Some(plan) = self.plan_overlay_candidates(o, &cands) {
            now.extend(
                cands
                    .iter()
                    .map(|c| c.0)
                    .filter(|c| plan.overlays.iter().any(|&(b, _)| b == c.buffer)),
            );
        }
        for u in &was {
            if !now.iter().any(|n| n.window == u.window && n.dst == u.dst) {
                let rank = self
                    .shell
                    .placements
                    .z_rank
                    .get(u.row as usize)
                    .copied()
                    .unwrap_or(0);
                self.outputs[o].damage.add(u.dst, rank);
            }
        }
        was.clear();
        let quiet_at = now
            .iter()
            .filter_map(|u| {
                self.surfaces
                    .windows
                    .get(u.window as usize)
                    .and_then(|w| w.tree.first())
                    .and_then(|t| self.surfaces.rate_only(t.surface))
            })
            .min()
            .map(|last| last.saturating_add(crate::stage::windows::QUIET_NS));
        let planes = &mut self.surfaces.planes;
        planes.overlays[o] = now;
        planes.overlays_spare = was;
        planes.candidates = cands;
        planes.set_overlay_due(o, false);
        if let Some(at) = quiet_at {
            let out = &mut self.outputs[o];
            let action = out.clock.request_wake(now_ns(), at);
            set_timer(&out.timer, action);
        }
    }

    pub(crate) fn overlays_quiet(&mut self, o: usize, now: Ns) {
        let Some(v) = self
            .surfaces
            .planes
            .overlays
            .get(o)
            .filter(|v| !v.is_empty())
        else {
            return;
        };
        let mut quiet = [None; MAX_OVERLAYS];
        let mut next: Option<Ns> = None;
        for (q, u) in quiet.iter_mut().zip(v.iter()) {
            let Some(last) = self
                .surfaces
                .windows
                .get(u.window as usize)
                .and_then(|w| w.tree.first())
                .and_then(|t| self.surfaces.rate_only(t.surface))
            else {
                continue;
            };
            let due = last.saturating_add(crate::stage::windows::QUIET_NS);
            if due <= now {
                *q = Some((u.dst, u.row));
            } else {
                next = Some(next.map_or(due, |t: Ns| t.min(due)));
            }
        }
        for (dst, row) in quiet.into_iter().flatten() {
            let rank = self
                .shell
                .placements
                .z_rank
                .get(row as usize)
                .copied()
                .unwrap_or(0);
            self.outputs[o].damage.add(dst, rank);
            self.outputs[o].dirty = true;
        }
        if let Some(at) = next {
            let out = &mut self.outputs[o];
            let action = out.clock.request_wake(now, at);
            set_timer(&out.timer, action);
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the frame's own values, passed down from compose"
    )]
    fn overlay_step(
        &mut self,
        o: usize,
        target_vblank: Ns,
        t_latch: Ns,
        timing: FrameTiming,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
        continuous: bool,
    ) -> bool {
        #[cfg(not(feature = "measure"))]
        let _ = (t_latch, timing);
        self.surfaces.planes.set_overlay_due(o, false);
        let mut cands = std::mem::take(&mut self.surfaces.planes.candidates);
        self.overlay_candidates(o, views, &mut cands);
        let was = self
            .surfaces
            .planes
            .overlays
            .get(o)
            .map_or(&[][..], |v| v.as_slice());
        let same = !was.is_empty()
            && cands.len() == was.len()
            && cands
                .iter()
                .zip(was)
                .all(|((c, _), u)| c.window == u.window && c.dst == u.dst);
        let taken = same
            && self.plan_overlay_candidates(o, &cands).is_some_and(|plan| {
                cands
                    .iter()
                    .all(|(c, _)| plan.overlays.iter().any(|&(b, _)| b == c.buffer))
            });
        let serial = self.serial + 1;
        let told = self.seat.cursor_sent.get(o).copied().unwrap_or_default();
        let went = taken && {
            let cursor = if self.host.has_cursor_plane(o) {
                self.take_cursor_update(o)
            } else {
                crate::host::CursorUpdate::Unchanged
            };
            self.host.present_overlays(o, serial, target_vblank, cursor)
        };
        if !went {
            if taken && let Some(s) = self.seat.cursor_sent.get_mut(o) {
                *s = told;
            }
            if let Some(v) = self.surfaces.planes.overlays.get(o) {
                for u in v {
                    let rank = self
                        .shell
                        .placements
                        .z_rank
                        .get(u.row as usize)
                        .copied()
                        .unwrap_or(0);
                    self.outputs[o].damage.add(u.dst, rank);
                }
            }
            self.surfaces.planes.candidates = cands;
            return false;
        }
        let t_committed = now_ns();
        self.serial = serial;
        self.surfaces_frame_done(o, target_vblank);
        for (c, _) in &cands {
            self.plane_holds(o, c.buffer);
        }
        if let Some(v) = self.surfaces.planes.overlays.get_mut(o) {
            for (u, (c, _)) in v.iter_mut().zip(&cands) {
                u.buffer = c.buffer;
            }
        }
        self.surfaces.planes.candidates = cands;
        self.counters.overlay_frames += 1;
        self.status.frames[o].fetch_add(1, Ordering::Relaxed);
        let out = &mut self.outputs[o];
        if let ClockState::Armed { latch, target, .. } = out.clock.state {
            out.clock.state = ClockState::Armed {
                latch,
                target,
                class: FrameClass::Partial,
            };
        }
        out.last_class = FrameClass::Partial;
        let action = out.clock.frame_submitted(continuous);
        set_timer(&out.timer, action);
        self.status.idle[o].store(false, Ordering::Relaxed);
        let out = &mut self.outputs[o];
        out.recent.push(super::Composed {
            serial,
            moving_world: false,
            covers_turn: self.covers_turn,
            target_vblank,
            t_submitted: t_committed,
        });
        #[cfg(feature = "measure")]
        out.recs.push(FrameRec {
            output: o as u8,
            serial,
            covers_input: self.covers_input,
            covers_turn: self.covers_turn,
            target_vblank,
            t_scheduled: timing.scheduled,
            armed_class: timing.armed_class,
            class: FrameClass::Partial as u8,
            tier: 0,
            target_age: 0,
            t_latch,
            t_inputs: timing.inputs,
            t_built: t_committed,
            t_recorded: t_committed,
            t_submitted: t_committed,
            t_committed,
            t_gpu_done: t_committed,
            t_flip: 0,
            t_presented: 0,
            gpu_ns: [0; 6],
            gpu_total_ns: 0,
            fragments: 0,
            gpu_req_mhz: 0,
            gpu_act_mhz: 0,
            gpu_throttled: false,
            cpu_ns: timing.cpu_ns(),
            n: FrameCounts {
                passes: 0,
                ..FrameCounts::default()
            },
            late: false,
            continuous: false,
            why: MissReason::None,
        });
        true
    }

    fn overlays_presented(&mut self, o: usize, serial: u64) {
        let Some(v) = self
            .surfaces
            .planes
            .overlays
            .get(o)
            .filter(|v| !v.is_empty())
        else {
            return;
        };
        let bit = 1u32.checked_shl(o as u32).unwrap_or(0);
        let mut buffers = [0u64; MAX_OVERLAYS];
        let n = v.len().min(MAX_OVERLAYS);
        for (b, u) in buffers.iter_mut().zip(v.iter()) {
            *b = u.buffer;
        }
        for &b in &buffers[..n] {
            if self
                .surfaces
                .planes
                .held
                .get(&b)
                .is_none_or(|m| m & bit == 0)
            {
                self.surfaces.planes.overlay_flight.push((o, serial, b));
            }
            self.plane_holds(o, b);
        }
    }

    pub(crate) fn overlays_flipped(&mut self, o: usize, serial: u64, discarded: bool) {
        if self.surfaces.planes.overlay_flight.is_empty() {
            return;
        }
        let mut gone = Vec::new();
        self.surfaces.planes.overlay_flight.retain(|&(out, s, b)| {
            if out != o || s > serial {
                return true;
            }
            if discarded && s == serial {
                gone.push(b);
            }
            false
        });
        if !gone.is_empty() {
            self.planes_released(o, gone);
        }
    }

    fn defer(&mut self, o: usize, now: Ns) {
        self.counters.frames_skipped += 1;
        self.status.skipped.fetch_add(1, Ordering::Relaxed);
        let ctx = self.arm_ctx(o, now);
        let action = self.outputs[o].clock.compose_deferred(&ctx);
        self.apply_timer(o, action);
    }

    fn mark_tables_dirty(&mut self) {
        let t = &mut self.tables;
        t.roots.mark_all_dirty();
        t.inners.mark_all_dirty();
        t.clips.mark_all_dirty();
        t.surfaces.mark_all_dirty();
        t.exact_base.mark_all_dirty();
        t.ladder_base.mark_all_dirty();
        t.raster_entries.mark_all_dirty();
        t.curve_base.mark_all_dirty();
        t.curves.mark_all_dirty();
    }

    fn sample_dynamics(&mut self, o: usize, t_present: Ns, now: Ns) -> u32 {
        let mut fresh = false;
        if let Some(s) = self.links.snapshots.take() {
            self.area_watch_snapshot(&s.forces);
            if let Some(old) = self.snaps[0].take() {
                self.links.snapshots.give_back(old);
            }
            self.snaps[0] = self.snaps[1].take();
            self.snaps[1] = Some(s);
            fresh = true;
        }
        if fresh {
            self.snap_fresh = [true; MAX_OUTPUTS];
        }
        if !self.snap_fresh[o] {
            return 0;
        }
        let Some(s1) = self.snaps[1].take() else {
            return 0;
        };
        let s0 = self.snaps[0].take();

        let lead = match self.outputs[o].clock.state {
            ClockState::Armed { latch, target, .. } => target.saturating_sub(latch),
            _ => 0,
        };
        let t_r = t_present.saturating_sub(render_delay(lead));
        let blend = blend_for(t_r, s0.as_ref().map(|s| s.t_ns), s1.t_ns, s1.settled);
        let last = match blend {
            Blend::Hold => true,
            Blend::Extrapolate { .. } => t_r >= s1.t_ns + TICK_NS,
            Blend::Hermite { .. } => false,
        };

        let mut shown = [(u8::MAX, 0u32, 0i32); MAX_VIEWS_PER_OUTPUT];
        for (k, &vi) in self.outputs[o]
            .views
            .iter()
            .take(MAX_VIEWS_PER_OUTPUT)
            .enumerate()
        {
            let view = &self.shell.views[vi as usize];
            let extent = self
                .shell
                .workspaces
                .get(view.workspace as usize)
                .map_or(0.0, |w| w.overlay.shadow_extent);
            let pad = 2 + crate::scene::overlay::shadow_pad_px(extent, view.px_per_unit());
            shown[k] = (view.workspace, vi, pad);
        }
        if !self.outputs[o].damage.current.is_full()
            && let [vi] = self.outputs[o].views.as_slice()
            && old_boxes_fill_output(
                &self.shell.views[*vi as usize],
                &self.shell.placements,
                s0.as_deref(),
                &s1,
                blend,
                shown[0].2,
                self.outputs[o].damage.bounds(),
            )
        {
            self.outputs[o].damage.add_full();
        }
        let glide = self.config().glide == GlidePolicy::Glide;
        let edge_width = self.edge_width;
        let rows = self.shell.placements.len();
        let sampler = PoseSampler::new(blend);
        let (prefix, mut moved) =
            if self.outputs[o].damage.current.is_full() && self.outputs[o].views.len() == 1 {
                resolve_full_run(
                    &mut self.shell.placements,
                    &mut self.tables.roots,
                    s0.as_deref(),
                    &s1,
                    &sampler,
                    shown[0].0,
                    glide,
                    now,
                )
            } else {
                (0, 0)
            };
        let mut moved_ws = if moved == 0 {
            0
        } else {
            1u64 << (shown[0].0 & 63)
        };
        let mut started_gliding = std::mem::take(&mut self.rows_scratch);
        started_gliding.clear();
        for (k, b) in s1.poses.iter().enumerate().skip(prefix) {
            let row = b.0;
            if row >= rows {
                continue;
            }
            let i = row as usize;
            if self.shell.placements.authority[i] == Authority::Held
                || self.shell.placements.flags[i] & pl_flags::DEPARTING != 0
            {
                continue;
            }
            let wsi = self.shell.placements.workspace[i];
            let Some(&(_, vi, box_pad)) = shown.iter().find(|s| s.0 == wsi) else {
                if self
                    .shell
                    .workspaces
                    .get(wsi as usize)
                    .is_some_and(|w| w.shown_by.is_empty())
                    && self.shell.placements.resolved[i] != b.1
                {
                    let pl = &mut self.shell.placements;
                    self.tables.roots.write(row, pl.resolve_motion(row, b.1));
                }
                continue;
            };
            let pose = sampled_pose(s0.as_deref(), &s1, k, &sampler);
            let pl = &mut self.shell.placements;
            if pose == pl.resolved[i] {
                continue;
            }
            let out = &mut self.outputs[o];
            let view = &self.shell.views[vi as usize];
            let rank = pl.z_rank[i];
            if !out.damage.current.is_full() {
                if let Some(rect) = view.damage_rect(&pl.bounds(row), box_pad) {
                    out.damage.add(rect, rank);
                }
                damage_edges_in(&self.shell, &mut self.outputs, row, edge_width);
            }
            let pl = &mut self.shell.placements;
            pl.last_move_ns[i] = now;
            if glide
                && matches!(pl.authority[i], Authority::Physics | Authority::Spring)
                && pl.motion_flags[i] & root_flags::GLIDE == 0
            {
                pl.motion_flags[i] |= root_flags::GLIDE;
                self.gliding.push(row);
                started_gliding.push(row);
            }
            self.tables.roots.write(row, pl.resolve_motion(row, pose));
            let out = &mut self.outputs[o];
            if !out.damage.current.is_full() {
                let view = &self.shell.views[vi as usize];
                if let Some(rect) = view.damage_rect(&self.shell.placements.bounds(row), box_pad) {
                    out.damage.add(rect, rank);
                }
                damage_edges_in(&self.shell, &mut self.outputs, row, edge_width);
            }
            moved += 1;
            moved_ws |= 1u64 << (wsi & 63);
        }
        if moved > 0 {
            self.outputs[o].dirty = true;
            self.counters.poses_sampled += moved as u64;
            for wsi in 0..self.shell.workspaces.len().min(64) {
                if moved_ws & (1 << wsi) == 0 {
                    continue;
                }
                self.shell.mark_placements_changed(wsi as u8);
                for k in 0..self.shell.workspaces[wsi].shown_by.len() {
                    let v = self.shell.workspaces[wsi].shown_by[k];
                    let po = self.shell.views[v as usize].output as usize;
                    if po != o {
                        self.outputs[po].damage.add_full();
                        self.outputs[po].dirty = true;
                    }
                }
            }
        }
        for &row in &started_gliding {
            if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                self.ensure_item_text(item);
            }
            self.standin_glides(row);
        }
        self.rows_scratch = started_gliding;
        if last {
            self.snap_fresh[o] = false;
            if s1.settled {
                for ws in &mut self.shell.workspaces {
                    if ws.dynamics == DynState::Awake {
                        ws.dynamics = DynState::Settled;
                    }
                }
                self.status.set_dyn_awake(false);
            }
        }
        self.snaps = [s0, Some(s1)];
        moved
    }

    fn encode_streams(&mut self, wsi: usize) {
        let (proxies_dirty, edges_dirty, marks_dirty) = {
            let ws = &self.shell.workspaces[wsi];
            let edges_dirty = ws.edge_stream.dirty
                && ws.edges.len() <= BLOCK_PRIMS as usize
                && (self.gfx.can_add_block() || self.arena_alloc.can_fit(ws.edges.len() as u32));
            (ws.proxies.dirty, edges_dirty, ws.marks.dirty)
        };
        let shadows_dirty = self.shadows_stale(wsi, proxies_dirty);
        if !proxies_dirty && !edges_dirty && !marks_dirty && !shadows_dirty {
            return;
        }
        if shadows_dirty {
            self.encode_shadows(wsi);
        }
        if proxies_dirty {
            let ws = &self.shell.workspaces[wsi];
            encode_proxies(
                &self.shell.placements,
                &ws.z_list,
                StyleId(0),
                &mut self.scratch_prims,
            );
            if let Some(stream) = self.publish_stream(ws.proxies) {
                self.shell.workspaces[wsi].proxies = stream;
            }
        }
        if edges_dirty {
            let ws = &self.shell.workspaces[wsi];
            encode_edges(&self.shell.placements, &ws.edges, &mut self.scratch_prims);
            if let Some(stream) = self.publish_stream(ws.edge_stream) {
                let ws = &mut self.shell.workspaces[wsi];
                ws.edge_stream = stream;
                ws.published_edges(&self.scratch_prims);
            }
        }
        if marks_dirty {
            let rect_root = crate::scene::streams::RECT_ROOT_BASE + wsi as u32;
            if let Some([x0, y0, x1, y1]) = self.shell.workspaces[wsi].marks_src.rect {
                self.tables.roots.write(
                    rect_root,
                    crate::scene::streams::mark_root(x0.min(x1), y0.min(y1)),
                );
            }
            let ws = &self.shell.workspaces[wsi];
            crate::scene::streams::encode_marks(
                &self.shell.placements,
                &ws.marks_src,
                rect_root,
                &mut self.scratch_prims,
            );
            if let Some(stream) = self.publish_stream(ws.marks) {
                self.shell.workspaces[wsi].marks = stream;
            }
        }
        for k in 0..self.shell.workspaces[wsi].shown_by.len() {
            let v = self.shell.workspaces[wsi].shown_by[k];
            self.shell.views[v as usize].list_dirty = true;
        }
    }

    pub(super) fn publish_stream(&mut self, old: Stream) -> Option<Stream> {
        if self.scratch_prims.len() > BLOCK_PRIMS as usize {
            return None;
        }
        let count = self.scratch_prims.len() as u32;
        let range = self.arena_alloc.alloc(count).or_else(|| {
            self.grow_stage_arena().ok()?;
            self.arena_alloc.alloc(count)
        })?;
        if count > 0
            && self
                .arena
                .write(range.block, range.first, &self.scratch_prims)
                .is_err()
        {
            self.arena_alloc.free(range);
            return None;
        }
        if !old.range.is_empty() {
            let last = self.gfx.last_submitted();
            if last <= self.last_completed {
                self.arena_alloc.free(old.range);
            } else {
                self.stage_retire.push_back((last, old.range));
            }
        }
        self.counters.stream_encodes += 1;
        self.counters.arena_bytes += count as u64 * size_of::<crate::scene::types::Prim>() as u64;
        Some(Stream {
            range,
            dirty: false,
        })
    }

    fn atlas_begin_frame(&mut self) {
        let mut live = [crate::scene::types::NONE; 2 * super::MAX_OUTPUTS * MAX_VIEWS_PER_OUTPUT];
        let mut n = 0;
        for out in self.outputs.iter().take(super::MAX_OUTPUTS) {
            for &v in out.views.iter().take(MAX_VIEWS_PER_OUTPUT) {
                if let Some(view) = self.shell.views.get(v as usize) {
                    live[n] = view.exact_ctx;
                    live[n + 1] = view.label_ctx;
                    n += 2;
                }
            }
        }
        self.text
            .begin_frame(&live[..n], self.gfx.last_submitted(), self.last_completed);
    }

    fn publish_atlas_stats(&self) {
        let m = self.text.memory();
        self.status
            .atlas_pages
            .store(u64::from(m.pages), Ordering::Relaxed);
        self.status
            .atlas_entries
            .store(u64::from(m.entries), Ordering::Relaxed);
        self.status
            .atlas_ctxs
            .store(u64::from(m.ctxs), Ordering::Relaxed);
        self.status
            .atlas_evictions
            .store(m.evictions, Ordering::Relaxed);
    }

    fn rebuild_list(&mut self, vi: u32) {
        self.prepare_standins(vi);
        let view = &self.shell.views[vi as usize];
        let ws = &self.shell.workspaces[view.workspace as usize];
        let windows = &self.surfaces.windows;
        let window = |w: u32| {
            windows
                .get(w as usize)
                .filter(|w| w.mapped)
                .map(|w| (w.chunk, w.bounds))
        };
        self.lists[vi as usize].contiguous_runs = self.spatial.view(vi).is_some();
        let spatial = &self.spatial;
        let stage_row = |row: Row| super::spatial::flat_prims(spatial, vi, row);
        let mut drawn = self.titles.take_drawn();
        {
            let titles = &self.titles;
            let mut standin = |row: Row| {
                let s = titles.standin(row)?;
                drawn.push(row);
                Some(s)
            };
            self.lists[vi as usize].build(
                vi,
                &view.visible,
                &self.shell.placements,
                ws,
                &mut self.items,
                &window,
                &stage_row,
                &mut standin,
            );
        }
        self.counters.list_rebuilds += 1;
        self.standins_drawn(vi, drawn);
        let visible = std::mem::take(&mut self.shell.views[vi as usize].visible);
        self.note_window_visibility(vi, &visible);
        self.shell.views[vi as usize].visible = visible;
        for k in 0..self.shell.views[vi as usize].visible.len() {
            let v = self.shell.views[vi as usize].visible[k];
            if v.occluded {
                continue;
            }
            if let ContentRef::Native(item) = self.shell.placements.content[v.row as usize] {
                self.ensure_item_text(item);
            }
        }
        if self.config().pack_summaries {
            self.pack_summaries(vi);
        }
        self.shell.views[vi as usize].list_dirty = false;
    }

    fn pack_summaries(&mut self, vi: u32) {
        use crate::scene::drawlist::OWNER_MANY;
        use crate::scene::types::{BLOCK_SHIFT, Prim};
        let Stage {
            lists,
            items,
            shell,
            gfx,
            scratch_prims,
            ..
        } = self;
        let list = &mut lists[vi as usize];
        let pl = &shell.placements;
        let is_summary = |list: &crate::scene::drawlist::DrawList, i: usize| -> bool {
            let owner = list.owner[i];
            if owner == OWNER_MANY {
                return false;
            }
            match pl.content[owner as usize] {
                ContentRef::Native(item) => items[item as usize].span_for(vi).is_some_and(|s| {
                    s.level == crate::shell::view::Lod::Summary && s.first as usize == i
                }),
                ContentRef::Window(_) | ContentRef::None => false,
            }
        };
        scratch_prims.clear();
        let mut runs: Vec<(usize, usize, u32, u32)> = Vec::new();
        let mut i = 0;
        while i < list.cmds.len() {
            if !is_summary(list, i) {
                i += 1;
                continue;
            }
            let start = i;
            let first_prim = scratch_prims.len() as u32;
            while i < list.cmds.len() && is_summary(list, i) {
                let cmd = list.cmds[i];
                let (block, first, count) = (
                    (cmd.first_instance >> BLOCK_SHIFT) as u16,
                    cmd.first_instance & (BLOCK_PRIMS - 1),
                    cmd.instance_count as usize,
                );
                let at = scratch_prims.len();
                scratch_prims.resize(
                    at + count,
                    Prim::rect(
                        crate::scene::types::Kind::Rect,
                        [0.0; 4],
                        0,
                        0,
                        StyleId(0),
                        0,
                        0,
                    ),
                );
                if !gfx.read_prims(block, first, &mut scratch_prims[at..]) {
                    return;
                }
                i += 1;
            }
            runs.push((
                start,
                i - start,
                first_prim,
                scratch_prims.len() as u32 - first_prim,
            ));
        }
        if runs.is_empty() {
            return;
        }
        let old = Stream {
            range: self.packs[vi as usize],
            dirty: false,
        };
        let Some(stream) = self.publish_stream(old) else {
            return;
        };
        self.packs[vi as usize] = stream.range;
        let list = &mut self.lists[vi as usize];
        let (mut cmds, mut bounds, mut owner) = (
            Vec::with_capacity(list.cmds.len()),
            Vec::with_capacity(list.cmds.len()),
            Vec::with_capacity(list.cmds.len()),
        );
        let mut next = 0;
        for &(start, count, first_prim, prim_count) in &runs {
            cmds.extend_from_slice(&list.cmds[next..start]);
            bounds.extend_from_slice(&list.bounds[next..start]);
            owner.extend_from_slice(&list.owner[next..start]);
            cmds.push(DrawCmd::quads(
                stream.range.block,
                stream.range.first + first_prim,
                prim_count,
            ));
            bounds.push(crate::geom::Rect::EMPTY);
            owner.push(OWNER_MANY);
            next = start + count;
        }
        cmds.extend_from_slice(&list.cmds[next..]);
        bounds.extend_from_slice(&list.bounds[next..]);
        owner.extend_from_slice(&list.owner[next..]);
        list.cmds = cmds;
        list.bounds = bounds;
        list.owner = owner;
        list.segments.clear();
        list.segments.push(crate::scene::drawlist::Segment::Prims {
            first: 0,
            count: list.cmds.len() as u32,
        });
        for item in self.items.iter_mut() {
            item.clear_span(vi);
        }
    }

    #[allow(clippy::too_many_arguments, reason = "the parts of one frame")]
    fn record_null(
        &mut self,
        o: usize,
        serial: u64,
        target: TargetImage,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
        t_present: Ns,
        n: &mut FrameCounts,
    ) -> GpuResult<Recorded> {
        #[cfg(feature = "measure")]
        let filter_below = self.config().filter_below;
        #[cfg(not(feature = "measure"))]
        let _ = views;
        let Stage {
            gfx,
            tables,
            text,
            shell,
            #[cfg(feature = "measure")]
            lists,
            outputs,
            upload_scratch,
            rows_scratch,
            #[cfg(feature = "measure")]
            cmd_scratch,
            surfaces,
            items,
            spatial,
            ..
        } = self;
        let Gfx::Null(null) = gfx else {
            return Err(crate::gpu::GpuError::Missing("the null backend".into()));
        };
        null.sink.0.clear();
        upload_scratch.clear();
        rows_scratch.clear();
        text.take_uploads(
            &mut null.sink,
            TextTables {
                exact_base: &mut tables.exact_base,
                entries: &mut tables.raster_entries,
                curve_base: &mut tables.curve_base,
                curves: &mut tables.curves,
            },
            UPLOAD_BUDGET_BYTES,
            upload_scratch,
            rows_scratch,
        )?;
        for &row in rows_scratch.iter() {
            let h = shell.placements.half_ext[row as usize];
            damage_row_in(
                shell,
                spatial,
                outputs,
                row,
                &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
            );
        }
        super::overlay::text_landed(shell, outputs, rows_scratch);
        let _image_bytes = super::images::frame_step(
            &mut surfaces.images,
            tables,
            items,
            shell,
            spatial,
            outputs,
            &mut |_, _, _, _, _| Ok(()),
        )? as u32;
        #[cfg(feature = "measure")]
        {
            n.image_bytes = _image_bytes;
        }
        #[cfg(not(feature = "measure"))]
        let _ = n;
        let out = &mut outputs[o];
        let bounds = out.damage.bounds();
        let region = out.damage.for_age(target.age).for_drawing(bounds);
        let current = out.damage.current;
        super::capture::record_captures_null(
            &mut surfaces.captures,
            outputs,
            o,
            &current,
            t_present,
        );
        flush_table_null(&mut null.sink, &mut tables.roots, n)?;
        flush_table_null(&mut null.sink, &mut tables.inners, n)?;
        flush_table_null(&mut null.sink, &mut tables.clips, n)?;
        flush_table_null(&mut null.sink, &mut tables.surfaces, n)?;
        flush_table_null(&mut null.sink, &mut tables.exact_base, n)?;
        flush_table_null(&mut null.sink, &mut tables.ladder_base, n)?;
        flush_table_null(&mut null.sink, &mut tables.raster_entries, n)?;
        flush_table_null(&mut null.sink, &mut tables.curve_base, n)?;
        flush_table_null(&mut null.sink, &mut tables.curves, n)?;
        #[cfg(feature = "measure")]
        let partial = !region.is_full() && region.coverage(bounds) < filter_below;
        #[cfg(feature = "measure")]
        let (mut total_cmds, mut total_prims) = (0u32, 0u64);
        #[cfg(feature = "measure")]
        for vf in views.iter().flatten() {
            let list = &lists[vf.id as usize];
            if partial {
                cmd_scratch.resize(list.cmds.len(), DrawCmd::default());
                let kept = list.filter_into(
                    &region,
                    &shell.views[vf.id as usize],
                    &shell.placements,
                    cmd_scratch,
                );
                total_prims += cmd_scratch[..kept]
                    .iter()
                    .map(|c| c.instance_count as u64)
                    .sum::<u64>();
                total_cmds += kept as u32;
            } else {
                total_prims += list.prims;
                total_cmds += list.cmds.len() as u32;
            }
        }
        null.last_submitted = serial;
        let staging_bytes = null.sink.0.len() as u64;
        #[cfg(target_os = "linux")]
        let (slot, fence) = match null.gpu.next() {
            0 => (0, FrameFence::Done),
            ns => {
                let slot = (serial % crate::gpu::frame::FRAME_SLOTS as u64) as usize;
                let at = now_ns().saturating_add(ns);
                match simulated_fence(at) {
                    Some(fd) => {
                        null.gpu.done_at[slot] = at;
                        (slot, FrameFence::SyncFile(fd))
                    }
                    None => (0, FrameFence::Done),
                }
            }
        };
        #[cfg(not(target_os = "linux"))]
        let (slot, fence) = (0, FrameFence::Done);
        Ok(Recorded {
            item_table_bytes: 0,
            surface_table_bytes: 0,
            submitted: Submitted {
                serial,
                slot,
                fence,
                present_wait: None,
                staging_bytes,
            },
            region,
            #[cfg(feature = "measure")]
            commands: total_cmds,
            #[cfg(feature = "measure")]
            prims: total_prims,
            #[cfg(feature = "measure")]
            t_recorded: now_ns(),
        })
    }

    pub fn take_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    #[cfg(target_os = "linux")]
    pub fn simulate_gpu_ns(&mut self, script: &[u64], steady: u64) {
        if let Gfx::Null(null) = &mut self.gfx {
            null.gpu = super::gfx::NullGpu {
                script: script.iter().copied().collect(),
                steady,
                done_at: null.gpu.done_at,
            };
        }
    }

    pub(crate) fn virtual_due(&mut self, mut timers: u32, fences: u32) -> (u32, u32) {
        #[cfg(target_os = "linux")]
        let fences = self.simulated_fences(fences);
        if lince_wire::time::test_clock::current().is_none() {
            return (timers, fences);
        }
        let now = now_ns();
        for (o, out) in self.outputs.iter().enumerate() {
            let latch_due =
                matches!(out.clock.state, ClockState::Armed { latch, .. } if latch <= now);
            if latch_due || out.clock.wake_at.is_some_and(|w| w <= now) {
                timers |= 1 << o;
            }
        }
        (timers, fences)
    }

    pub(crate) fn start_clock_step(&mut self, ns: Ns, reply: std::sync::mpsc::Sender<()>) {
        if let Some(old) = self.clock_step.take() {
            let _ = old.reply.send(());
        }
        self.clock_step = Some(ClockStep {
            until: now_ns().saturating_add(ns),
            reply,
            again: 0,
        });
    }

    pub(crate) fn step_clock(&mut self) {
        let Some(until) = self.clock_step.as_ref().map(|s| s.until) else {
            return;
        };
        let now = now_ns();
        let again = self
            .clock_step
            .as_ref()
            .is_some_and(|s| s.again < CLOCK_STEP_AGAIN)
            && self.due_now(now);
        match lince_wire::time::test_clock::current() {
            Some(_) if again => {
                if let Some(s) = self.clock_step.as_mut() {
                    s.again += 1;
                }
            }
            Some(clock) if now < until => {
                #[cfg(feature = "measure")]
                self.heartbeat.end();
                clock.set(self.next_due(now).min(until));
                if let Some(s) = self.clock_step.as_mut() {
                    s.again = 0;
                }
            }
            _ => {
                if let Some(s) = self.clock_step.take() {
                    let _ = s.reply.send(());
                }
            }
        }
    }

    fn due_now(&self, now: Ns) -> bool {
        let fence = match &self.gfx {
            Gfx::Null(null) => null.gpu.done_at.iter().any(|&at| at != 0 && at <= now),
            Gfx::Vulkan(_) => false,
        };
        fence
            || self.host.wants_poll()
            || self.outputs.iter().any(|o| {
                matches!(o.clock.state, ClockState::Armed { latch, .. } if latch <= now)
                    || o.clock.wake_at.is_some_and(|w| w <= now)
            })
    }

    fn next_due(&self, now: Ns) -> Ns {
        let mut next = Ns::MAX;
        let mut take = |t: Ns| {
            if t > now {
                next = next.min(t);
            }
        };
        for out in &self.outputs {
            let c = &out.clock;
            if let ClockState::Armed { latch, .. } = c.state {
                take(latch);
            }
            if let Some(w) = c.wake_at {
                take(w);
            }
            if c.phase_known {
                take(c.next_vblank_after(now));
            }
        }
        if let Gfx::Null(null) = &self.gfx {
            null.gpu
                .done_at
                .iter()
                .copied()
                .filter(|&at| at != 0)
                .for_each(&mut take);
        }
        if let Some(d) = self.input_deadline() {
            take(d);
        }
        next
    }

    #[cfg(target_os = "linux")]
    fn simulated_fences(&mut self, mut fences: u32) -> u32 {
        let Gfx::Null(null) = &mut self.gfx else {
            return fences;
        };
        let now = now_ns();
        for (slot, at) in null.gpu.done_at.iter_mut().enumerate() {
            if *at == 0 {
                continue;
            }
            let fd = self.in_flight[slot].as_ref().and_then(|f| f.fd.as_ref());
            if *at <= now || fd.is_none() {
                if fd.is_some() {
                    fences |= 1 << slot;
                }
                *at = 0;
            } else if fences & (1 << slot) != 0 {
                fences &= !(1 << slot);
                if let Some(fd) = fd {
                    let mut buf = [0u8; 8];
                    let _ = rustix::io::read(fd, &mut buf);
                    arm_simulated_fence(fd, *at);
                }
            }
        }
        fences
    }

    pub(crate) fn ensure_stage_arena(&mut self) {
        if self.arena_alloc.free_prims() * 4 < self.arena_alloc.capacity() {
            let _ = self.grow_stage_arena();
        }
    }

    fn grow_stage_arena(&mut self) -> GpuResult<()> {
        let (block, grant) = self.gfx.new_block()?;
        let prims = grant.capacity();
        self.arena.attach(block, grant);
        self.arena_alloc.add_block_of(block, prims);
        Ok(())
    }

    #[allow(clippy::too_many_arguments, reason = "the parts of one frame")]
    fn record(
        &mut self,
        o: usize,
        serial: u64,
        target: TargetImage,
        wait: Option<AcquireWait>,
        views: &[Option<ViewFrame>; MAX_VIEWS_PER_OUTPUT],
        t_present: Ns,
        n: &mut FrameCounts,
    ) -> GpuResult<Recorded> {
        if self.gfx.is_null() {
            let r = self.record_null(o, serial, target, views, t_present, n);
            if r.is_ok() {
                self.surfaces.record_uploads_null(serial);
            }
            return r;
        }
        let filter_below = self.config().filter_below;
        let locked = self.session_locked;
        let blur_radius = if !locked && backdrop::enabled() {
            self.appearance().blur_radius
        } else {
            0.0
        };
        let Stage {
            gfx,
            tables,
            text,
            shell,
            lists,
            outputs,
            upload_scratch,
            rows_scratch,
            cmd_scratch,
            surfaces,
            items,
            summary_tails,
            spatial,
            ..
        } = self;
        let Gfx::Vulkan(vk) = gfx else {
            return Err(crate::gpu::GpuError::Missing("a Vulkan device".into()));
        };
        let VulkanGfx {
            frames,
            bindings,
            pipelines,
            gpu,
        } = &mut **vk;
        let mut blur = if !locked && (blur_radius > 0.0 || bindings.backdrops.holds(o)) {
            let last_submitted = frames.last_submitted();
            backdrop::plan(
                gpu,
                bindings,
                pipelines,
                last_submitted,
                o,
                blur_radius,
                &mut outputs[o],
                &target,
                views,
                shell,
                items,
                &surfaces.windows,
            )
        } else {
            None
        };
        let mut world_bytes = 0u64;
        for vf in views.iter().flatten() {
            let Some(sv) = spatial.views.iter_mut().find(|s| s.view == vf.id) else {
                continue;
            };
            let Some(scene) = spatial.worlds.get_mut(sv.world) else {
                continue;
            };
            if scene.gpu.is_none() || sv.layer.is_none() {
                continue;
            }
            world_bytes += super::spatial::WORLD_UPLOAD_BYTES
                + scene
                    .world
                    .objects
                    .dirty()
                    .ranges()
                    .iter()
                    .map(|r| (r.end - r.start) as u64 * 72)
                    .sum::<u64>()
                + scene
                    .world
                    .materials
                    .dirty()
                    .ranges()
                    .iter()
                    .map(|r| (r.end - r.start) as u64 * 64)
                    .sum::<u64>()
                + 64 * 1024;
        }

        let text_budget = if text.has_pending() {
            (frames.staging_free() / 4).clamp(256 << 10, UPLOAD_BUDGET_BYTES as u64)
        } else {
            0
        };
        let commands: u64 = views
            .iter()
            .flatten()
            .map(|v| lists[v.id as usize].cmds.len() as u64)
            .sum();
        let need = [
            tables.roots.dirty().slots() as u64 * 80,
            tables.inners.dirty().slots() as u64 * 40,
            tables.clips.dirty().slots() as u64 * 48,
            tables.raster_entries.dirty().slots() as u64 * 16,
        ]
        .iter()
        .sum::<u64>()
            + (tables.exact_base.dirty().slots()
                + tables.ladder_base.dirty().slots()
                + tables.surfaces.dirty().slots() * 8
                + tables.curve_base.dirty().slots()
                + tables.curves.dirty().slots()) as u64
                * 4
            + commands * size_of::<DrawCmd>() as u64
            + 1024 * MAX_VIEWS_PER_OUTPUT as u64
            + 2 * text_budget
            + world_bytes
            + 65_536;
        frames.fit_staging(need, t_present, bindings)?;

        let mut enc = frames.begin(serial, bindings, pipelines)?;

        upload_scratch.clear();
        rows_scratch.clear();
        let pages = text.take_uploads(
            &mut enc.staging(),
            TextTables {
                exact_base: &mut tables.exact_base,
                entries: &mut tables.raster_entries,
                curve_base: &mut tables.curve_base,
                curves: &mut tables.curves,
            },
            text_budget as u32,
            upload_scratch,
            rows_scratch,
        )?;
        if pages > enc.atlas_layers() {
            enc.grow_atlas(pages)?;
        }
        enc.upload_atlas(upload_scratch)?;
        for &row in rows_scratch.iter() {
            let h = shell.placements.half_ext[row as usize];
            damage_row_in(
                shell,
                spatial,
                outputs,
                row,
                &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
            );
        }
        super::overlay::text_landed(shell, outputs, rows_scratch);

        let _image_bytes = super::images::frame_step(
            &mut surfaces.images,
            tables,
            items,
            shell,
            spatial,
            outputs,
            &mut |tex, mem, bands, first, last| match mem {
                super::windows::UploadMem::Gpu(b) => enc.upload_image(tex, b, bands, first, last),
                super::windows::UploadMem::Plain(_) => Ok(()),
            },
        )? as u32;
        #[cfg(feature = "measure")]
        {
            n.image_bytes = _image_bytes;
        }
        #[cfg(not(feature = "measure"))]
        let _ = n;

        let out = &mut outputs[o];
        let bounds = out.damage.bounds();
        let region = match blur.as_ref().filter(|b| b.draw) {
            Some(b) => backdrop::shared_region(
                &out.damage,
                target.age,
                b.target.age,
                b.target.step,
                bounds,
            ),
            None => out.damage.for_age(target.age).for_drawing(bounds),
        };
        let current = out.damage.current;
        let present_wait = out.desc.needs_present_wait;

        super::spatial::scale::record(&mut enc, &mut spatial.scale, &mut tables.surfaces, o)?;
        let item_table_bytes = flush_table(&mut enc, &mut tables.roots, n)?
            + flush_table(&mut enc, &mut tables.inners, n)?
            + flush_table(&mut enc, &mut tables.clips, n)?;
        let surface_table_bytes = flush_table(&mut enc, &mut tables.surfaces, n)?;
        flush_table(&mut enc, &mut tables.exact_base, n)?;
        flush_table(&mut enc, &mut tables.ladder_base, n)?;
        flush_table(&mut enc, &mut tables.raster_entries, n)?;
        flush_table(&mut enc, &mut tables.curve_base, n)?;
        flush_table(&mut enc, &mut tables.curves, n)?;

        for vf in views.iter().flatten() {
            super::spatial::record_world(&mut enc, spatial, vf.id, vf.target)?;
        }

        let partial = !region.is_full() && region.coverage(bounds) < filter_below;
        let (scissors, scissor_count) = region.scissors(bounds);
        let damage_box = scissors[..scissor_count]
            .iter()
            .skip(1)
            .fold(scissors[0], |a, s| a.union(s));
        let mut holes = [[(IRect::default(), 0 as Row); MAX_HOLES]; MAX_VIEWS_PER_OUTPUT];
        let mut hole_count = [0usize; MAX_VIEWS_PER_OUTPUT];
        let mut cover: [Option<(IRect, Row)>; MAX_VIEWS_PER_OUTPUT] = [None; MAX_VIEWS_PER_OUTPUT];
        for (k, vf) in views.iter().enumerate() {
            let Some(vf) = vf else {
                continue;
            };
            let view = &shell.views[vf.id as usize];
            if vf.id >= 64 || vf.gpu.flags & view_flags::SPATIAL != 0 || view.is_overlay() {
                continue;
            }
            hole_count[k] = opaque_holes(
                view,
                1 << vf.id,
                &surfaces.windows,
                &shell.placements,
                &mut holes[k],
            );
            cover[k] = holes[k][..hole_count[k]]
                .iter()
                .copied()
                .filter(|(h, _)| h.intersects(&damage_box))
                .max_by_key(|(h, _)| h.intersect(&damage_box).area());
        }
        let mut skip_rows = [Row::MAX; MAX_OVERLAYS];
        let mut skip_count = 0;
        for (r, u) in skip_rows.iter_mut().zip(
            surfaces
                .planes
                .overlays
                .get(o)
                .map_or(&[][..], |v| v.as_slice()),
        ) {
            *r = u.row;
            skip_count += 1;
        }
        let skip_rows = &skip_rows[..skip_count];
        let mut split: [Option<usize>; MAX_VIEWS_PER_OUTPUT] = [None; MAX_VIEWS_PER_OUTPUT];
        let mut stream_below = [false; MAX_VIEWS_PER_OUTPUT];
        let mut staged: [(u32, u32, u32); MAX_VIEWS_PER_OUTPUT] = [(0, 0, 0); MAX_VIEWS_PER_OUTPUT];
        let mut filtered_at: [Option<usize>; MAX_VIEWS_PER_OUTPUT] = [None; MAX_VIEWS_PER_OUTPUT];
        cmd_scratch.clear();
        #[cfg(feature = "measure")]
        let mut total_cmds = 0u32;
        #[cfg(feature = "measure")]
        let mut total_prims = 0u64;
        for (k, vf) in views.iter().enumerate() {
            let Some(vf) = vf else {
                continue;
            };
            let view_off = enc.staging().push_pod(std::slice::from_ref(&vf.gpu), 256)?;
            if locked {
                if let Some(window) = out
                    .lock
                    .window
                    .and_then(|w| surfaces.windows.get(w as usize))
                {
                    let range = window.chunk;
                    let cmd = DrawCmd::quads(range.block, range.first, range.count);
                    let offset = enc.staging().push_pod(std::slice::from_ref(&cmd), 16)?;
                    staged[k] = (view_off, offset, 1);
                }
                continue;
            }
            let list = &lists[vf.id as usize];
            let spatial_view = vf.gpu.flags & view_flags::SPATIAL != 0;
            let clip_pan = vf.gpu.flags & view_flags::MOVING != 0
                && vf.gpu.flags & (view_flags::SPATIAL | view_flags::SCALING | view_flags::CAPTURE)
                    == 0
                && vf.gpu.flags & view_flags::AXIS_ALIGNED != 0
                && vf.gpu.root_base == 0
                && list.cmds.len() >= 64
                && list.prims >= 8192
                && region.is_full()
                && skip_rows.is_empty()
                && hole_count[k] == 0
                && blur.is_none()
                && !shell.views[vf.id as usize].is_overlay()
                && shell.views[vf.id as usize].target == vf.target;
            let clip_live = !list.live_spans.is_empty()
                && list.prims >= 4096
                && region.is_full()
                && !spatial_view
                && skip_rows.is_empty()
                && hole_count[k] == 0
                && blur.is_none();
            let (cmd_off, count) = if list.cmds.is_empty() {
                (0, 0)
            } else if partial && !spatial_view {
                let at = cmd_scratch.len();
                cmd_scratch.resize(
                    at + list.cmds.len() + 2 * crate::scene::drawlist::MAX_STREAM_RUNS,
                    DrawCmd::default(),
                );
                let cover_row = cover[k].map(|(_, row)| row);
                let (first, streams) = (&mut split[k], &mut stream_below[k]);
                let mut skipped = [usize::MAX; MAX_OVERLAYS];
                let mut skip_n = 0;
                let ws = &shell.workspaces[shell.views[vf.id as usize].workspace as usize];
                let from = cover[k]
                    .filter(|(hole, _)| {
                        scissors[..scissor_count]
                            .iter()
                            .map(|s| s.intersect(&vf.target))
                            .all(|c| {
                                c.is_empty()
                                    || (c.x0 >= hole.x0
                                        && c.y0 >= hole.y0
                                        && c.x1 <= hole.x1
                                        && c.y1 <= hole.y1)
                            })
                    })
                    .map(|(_, row)| row)
                    .filter(|row| list.owner.contains(row));
                let kept = list.filter_culled(
                    &region,
                    &shell.views[vf.id as usize],
                    &shell.placements,
                    ws,
                    from,
                    &mut cmd_scratch[at..],
                    |i, owner| {
                        if first.is_none() {
                            if Some(owner) == cover_row {
                                *first = Some(i);
                            } else if owner == crate::scene::drawlist::OWNER_MANY {
                                *streams = true;
                            }
                        }
                        if skip_n < MAX_OVERLAYS && skip_rows.contains(&owner) {
                            skipped[skip_n] = i;
                            skip_n += 1;
                        }
                        if let Some(b) = blur.as_mut() {
                            b.kept(k, i, owner);
                        }
                    },
                );
                cmd_scratch.truncate(at + kept);
                for &i in &skipped[..skip_n] {
                    cmd_scratch[at + i].instance_count = 0;
                }
                filtered_at[k] = Some(at);
                #[cfg(feature = "measure")]
                {
                    total_prims += cmd_scratch[at..]
                        .iter()
                        .map(|c| c.instance_count as u64)
                        .sum::<u64>();
                }
                (enc.staging().push_pod(&cmd_scratch[at..], 16)?, kept as u32)
            } else if clip_pan
                || clip_live
                || (!skip_rows.is_empty()
                    && !spatial_view
                    && list.owner.iter().any(|ow| skip_rows.contains(ow)))
            {
                let at = cmd_scratch.len();
                cmd_scratch.extend_from_slice(&list.cmds);
                if clip_live {
                    list.clip_live_rows(&vf.gpu, items, tables, &mut cmd_scratch[at..]);
                }
                if clip_pan {
                    list.clip_pan_summaries(
                        &shell.views[vf.id as usize],
                        &shell.placements,
                        items,
                        tables,
                        summary_tails.as_ref(),
                        &mut cmd_scratch[at..],
                    );
                } else if !skip_rows.is_empty() {
                    for (c, ow) in cmd_scratch[at..].iter_mut().zip(&list.owner) {
                        if skip_rows.contains(ow) {
                            c.instance_count = 0;
                        }
                    }
                }
                filtered_at[k] = Some(at);
                #[cfg(feature = "measure")]
                {
                    total_prims += cmd_scratch[at..]
                        .iter()
                        .map(|c| c.instance_count as u64)
                        .sum::<u64>();
                }
                (
                    enc.staging().push_pod(&cmd_scratch[at..], 16)?,
                    list.cmds.len() as u32,
                )
            } else {
                #[cfg(feature = "measure")]
                {
                    total_prims += list.prims;
                }
                (
                    enc.staging().push_pod(&list.cmds, 16)?,
                    list.cmds.len() as u32,
                )
            };
            if let Some(b) = blur.as_mut()
                && !(partial && !spatial_view)
            {
                b.listed(k, &list.owner);
            }
            staged[k] = (view_off, cmd_off, count);
            #[cfg(feature = "measure")]
            {
                total_cmds += count;
            }
        }

        let view_bits = views
            .iter()
            .flatten()
            .filter(|vf| vf.id < 64)
            .fold(0u64, |m, vf| m | 1 << vf.id);
        let all = surfaces.captures.wants_frame(o)
            || views
                .iter()
                .flatten()
                .any(|vf| vf.gpu.flags & view_flags::SPATIAL != 0);
        let mut foreign = std::mem::take(&mut surfaces.frame_foreign);
        {
            let (pl, shell_views) = (&shell.placements, &shell.views);
            surfaces.frame_foreign_into(&mut foreign, all, view_bits, |win| {
                !skip_rows.contains(&win.row)
                    && (!partial
                        || views.iter().flatten().any(|vf| {
                            vf.id < 64
                                && win.views & (1 << vf.id) != 0
                                && region.intersects(
                                    &shell_views[vf.id as usize].device_rect(
                                        &owner_world_rect(pl, win.row, &win.bounds),
                                        2,
                                    ),
                                )
                        }))
            });
        }
        let mut views_drawn = views
            .iter()
            .enumerate()
            .filter_map(|(k, v)| v.as_ref().map(|v| (k, v)));
        if let (Some((k, vf)), None) = (views_drawn.next(), views_drawn.next())
            && !locked
            && fast_path()
            && scissor_count == 1
            && vf.gpu.flags & view_flags::SPATIAL == 0
            && !surfaces.has_copies()
            && surfaces.captures.idle_for(o)
            && !shell.views[vf.id as usize].is_overlay()
            && blur.is_none()
        {
            let clip = scissors[0].intersect(&vf.target);
            let mut pieces = [IRect::default(); MAX_PIECES];
            let all = match filtered_at[k] {
                Some(at) => &cmd_scratch[at..at + staged[k].2 as usize],
                None => &lists[vf.id as usize].cmds[..],
            };
            let draws = match (split[k], cover[k]) {
                (Some(at), Some((hole, _))) if filtered_at[k].is_some() => {
                    let mut four = [IRect::default(); 4];
                    (at == 0 || subtract(clip, hole, &mut four) == 0).then(|| &all[at..])
                }
                _ if filtered_at[k].is_none() => {
                    Some(&all[covered_from(&lists[vf.id as usize], cover[k], clip)..])
                }
                _ => Some(all),
            };
            let dense_grid = region.is_full()
                && hole_count[k] == 0
                && filtered_at[k].is_none()
                && skip_rows.is_empty()
                && foreign.is_empty()
                && !shell.views[vf.id as usize].is_hole()
                && vf.gpu.flags & (view_flags::MOVING | view_flags::SCALING | view_flags::CAPTURE)
                    == 0;
            if let Some(cmds) = draws
                && !clip.is_empty()
                && (dense_grid || pieces_around(clip, &holes[k][..hole_count[k]], &mut pieces) == 0)
            {
                let frame = FastFrame {
                    target: &target,
                    load: if region.is_full() {
                        LoadKind::Discard
                    } else {
                        LoadKind::Load
                    },
                    textures: &foreign,
                    scissor: clip,
                    viewport: vf.target,
                    view: &vf.gpu,
                    cmds,
                    grid: dense_grid.then_some(&vf.grid),
                };
                let took = enc.fast(&frame);
                if !matches!(took, Ok(false)) {
                    surfaces.frame_foreign = foreign;
                    took?;
                    #[cfg(feature = "measure")]
                    let t_recorded = now_ns();
                    let submitted = enc.submit(SubmitInfo {
                        signal_present: present_wait,
                        wait_acquire: wait,
                        sync_file: target.foreign,
                    })?;
                    return Ok(Recorded {
                        item_table_bytes,
                        surface_table_bytes,
                        submitted,
                        region,
                        #[cfg(feature = "measure")]
                        commands: total_cmds,
                        #[cfg(feature = "measure")]
                        prims: total_prims,
                        #[cfg(feature = "measure")]
                        t_recorded,
                    });
                }
            }
        }
        if let Err(e) = surfaces.record_uploads(&mut enc, serial, &foreign) {
            surfaces.frame_foreign = foreign;
            return Err(e);
        }

        if let Some(b) = blur.as_mut() {
            b.record(
                &mut enc,
                !region.is_full(),
                &scissors[..scissor_count],
                views,
                &shell.views,
                &staged,
                &filtered_at,
                cmd_scratch,
                lists,
                &cover,
            );
        }

        enc.begin_pass(
            &target,
            if locked {
                LoadKind::Black
            } else if region.is_full() {
                LoadKind::Discard
            } else {
                LoadKind::Load
            },
        )?;
        let mut pieces = [IRect::default(); MAX_PIECES];
        let mut hole_views =
            [(IRect::default(), 0 as Row); crate::shell::holes::MAX_HOLES_PER_OUTPUT];
        let mut hole_view_count = 0;
        for vf in views.iter().flatten() {
            if hole_view_count < hole_views.len() && shell.views[vf.id as usize].is_hole() {
                hole_views[hole_view_count] = (vf.target, 0);
                hole_view_count += 1;
            }
        }
        for s in &scissors[..scissor_count] {
            let mut faces = PendingFaces::default();
            for (k, vf) in views.iter().enumerate() {
                let Some(vf) = vf else {
                    continue;
                };
                let bounds = spatial.door_bounds(vf.id).unwrap_or(vf.target);
                let clip = s.intersect(&bounds);
                if clip.is_empty() {
                    continue;
                }
                faces.flush(&mut enc, vf.depth);
                enc.set_scissor(clip);
                enc.set_view(staged[k].0, vf.target);
                if locked {
                    enc.draw_prims(staged[k].1, staged[k].2);
                    continue;
                }
                if vf.gpu.flags & view_flags::SPATIAL != 0 {
                    faces.draw_spatial(
                        vf,
                        &mut enc,
                        Some(spatial),
                        FacePass {
                            viewport: vf.target,
                            clip,
                            staged: staged[k],
                        },
                    );
                } else {
                    if shell.views[vf.id as usize].is_hole() {
                        enc.draw_grid(&vf.grid);
                    } else if !shell.views[vf.id as usize].is_overlay() {
                        let n = if hole_view_count == 0 {
                            pieces_around(clip, &holes[k][..hole_count[k]], &mut pieces)
                        } else {
                            let mut cut = [(IRect::default(), 0 as Row);
                                MAX_HOLES + crate::shell::holes::MAX_HOLES_PER_OUTPUT];
                            cut[..hole_view_count].copy_from_slice(&hole_views[..hole_view_count]);
                            cut[hole_view_count..hole_view_count + hole_count[k]]
                                .copy_from_slice(&holes[k][..hole_count[k]]);
                            pieces_around(
                                clip,
                                &cut[..hole_view_count + hole_count[k]],
                                &mut pieces,
                            )
                        };
                        for p in &pieces[..n] {
                            enc.set_scissor(*p);
                            enc.draw_grid(&vf.grid);
                        }
                    }
                    let cmds = match filtered_at[k] {
                        Some(at) => &cmd_scratch[at..at + staged[k].2 as usize],
                        None => &lists[vf.id as usize].cmds[..],
                    };
                    if let Some(b) = blur.as_ref().filter(|b| b.blits(k)) {
                        b.draw_layer(&mut enc, k, clip, staged[k].1, cmds);
                        continue;
                    }
                    match (split[k], cover[k]) {
                        (Some(at), Some((hole, _))) if filtered_at[k].is_some() => {
                            let (below, rest) = cmds.split_at(at);
                            let mut four = [IRect::default(); 4];
                            let n = subtract(clip, hole, &mut four);
                            if !below.is_empty() && n > 0 {
                                if stream_below[k] {
                                    enc.set_scissor(clip);
                                    enc.draw_prims_classed(staged[k].1, below);
                                } else {
                                    for p in &four[..n] {
                                        enc.set_scissor(*p);
                                        enc.draw_prims_classed(staged[k].1, below);
                                    }
                                }
                            }
                            enc.set_scissor(clip);
                            enc.draw_prims_classed(
                                staged[k].1 + (at * size_of::<DrawCmd>()) as u32,
                                rest,
                            );
                        }
                        _ => {
                            let at = if filtered_at[k].is_none() {
                                covered_from(&lists[vf.id as usize], cover[k], clip)
                            } else {
                                0
                            };
                            enc.set_scissor(clip);
                            enc.draw_prims_classed(
                                staged[k].1 + (at * size_of::<DrawCmd>()) as u32,
                                &cmds[at..],
                            );
                        }
                    }
                }
            }
            faces.flush(&mut enc, 0);
        }
        enc.end_pass();
        let captured = super::capture::record_captures(
            &mut enc,
            &mut surfaces.captures,
            outputs,
            o,
            &current,
            views,
            spatial,
            lists,
            shell,
            &self.screen,
            t_present,
        );
        let released = enc.release_foreign(&foreign);
        surfaces.frame_foreign = foreign;
        captured?;
        released?;

        #[cfg(feature = "measure")]
        let t_recorded = now_ns();
        let submitted = enc.submit(SubmitInfo {
            signal_present: present_wait,
            wait_acquire: wait,
            sync_file: target.foreign,
        })?;
        Ok(Recorded {
            item_table_bytes,
            surface_table_bytes,
            submitted,
            region,
            #[cfg(feature = "measure")]
            commands: total_cmds,
            #[cfg(feature = "measure")]
            prims: total_prims,
            #[cfg(feature = "measure")]
            t_recorded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::headless::HeadlessOutput;
    use crate::host::null::NullHost;
    use crate::present::sampling::sample_pose;

    fn stream_stage(rows: u32) -> (Stage<NullHost>, u8, u32) {
        stream_stage_on(rows, &[HeadlessOutput::reference_e()])
    }

    fn stream_stage_on(rows: u32, outputs: &[HeadlessOutput]) -> (Stage<NullHost>, u8, u32) {
        use crate::stage::appearance::AppearanceSettings;
        use crate::stage::{StageConfig, StageLinks, StageStatus};
        use crate::sync::{ThreadStats, mailbox};
        use std::sync::Arc;

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (tx, _requests) = mailbox(16, None);
        let (_done, rx) = mailbox(16, None);
        let (_ctl, ctl) = mailbox(16, None);
        let (mut stage, _grants) = Stage::new_null(
            NullHost::new(outputs).unwrap(),
            StageLinks::new(ends, tx, rx, ctl),
            StageConfig::default(),
            ThreadStats::new(),
            Arc::new(StageStatus::default()),
        )
        .unwrap();
        stage
            .set_appearance(AppearanceSettings {
                shadow_radius: 0.0,
                ..Default::default()
            })
            .unwrap();
        let ws = stage.add_workspace();
        let vi = stage.add_view(0, ws);
        for _ in 0..rows {
            stage
                .shell
                .add_placement(ws, Pose::flat(0., 0.), [1.; 3], 0, Authority::Physics)
                .unwrap();
        }
        (stage, ws, vi)
    }

    #[test]
    fn updating_an_item_after_a_workspace_switch_leaves_the_other_display_intact() {
        use crate::geom::Rect;
        use crate::scene::alloc::ArenaRange;
        use crate::shell::view::VisRow;
        use crate::stage::proto::ChunkPatch;

        let mut external = HeadlessOutput::reference_e();
        external.name = "External".into();
        let (mut stage, a, left) = stream_stage_on(0, &[HeadlessOutput::reference_e(), external]);
        let b = stage.add_workspace();
        let right = stage.add_view(1, a);
        let mut add = |ws| {
            let id = stage
                .add_item(ws, Pose::flat(0., 0.), [20.; 3], 0, Authority::Authored)
                .unwrap();
            (id, stage.item_row(id).unwrap())
        };
        let (item, row) = add(a);
        let (other, other_row) = add(b);

        for lod in [Lod::Live, Lod::Summary] {
            let patch = |first| {
                let range = ArenaRange {
                    block: 0,
                    first,
                    count: 1,
                };
                let bounds = Rect::from_xywh(0., 0., first as f32, 10.);
                if lod == Lod::Live {
                    ChunkPatch::Replace {
                        slot: 0,
                        range,
                        bounds,
                        flags: 0,
                        glyph_uses: None,
                    }
                } else {
                    ChunkPatch::Summary {
                        range,
                        bounds,
                        flags: 0,
                        glyph_uses: None,
                    }
                }
            };
            let show = |s: &mut Stage<NullHost>, view: u32, row| {
                s.shell.views[view as usize].visible = vec![VisRow {
                    row,
                    lod,
                    occluded: false,
                }];
                s.rebuild_list(view);
            };
            assert!(stage.apply_chunk_patch(item, row, patch(1)).is_none());
            assert!(
                stage
                    .apply_chunk_patch(other, other_row, patch(2))
                    .is_none()
            );
            stage.point_view(right, a);
            show(&mut stage, right, row);
            show(&mut stage, left, row);
            stage.point_view(right, b);
            show(&mut stage, right, other_row);
            let before = &stage.lists[right as usize];
            let (cmds, bounds) = (before.cmds.clone(), before.bounds.clone());
            for out in &mut stage.outputs {
                out.damage.current.clear();
            }

            assert!(stage.apply_chunk_patch(item, row, patch(3)).is_some());
            let content = &stage.items[item as usize];
            let index = content.span_for(left).unwrap().first as usize;
            assert_eq!(
                stage.lists[left as usize].cmds[index],
                DrawCmd::quads(0, 3, 1)
            );
            assert!(content.span_for(right).is_none());
            assert_eq!(stage.lists[right as usize].cmds, cmds);
            assert_eq!(stage.lists[right as usize].bounds, bounds);
            assert!(!stage.outputs[0].damage.current.is_empty());
            assert!(stage.outputs[1].damage.current.is_empty());
        }
    }

    #[test]
    fn lock_rejects_desktop_focus_and_only_sends_keys_to_the_locker() {
        use crate::stage::input::{ProgramEv, Target};
        let (mut stage, ws, _) = stream_stage(0);
        let window = stage
            .map_window(ws, Pose::flat(0., 0.), [120., 80.], &[])
            .unwrap();
        stage.set_session_locked(true);
        stage.set_focus(Target::Native(3), false);
        stage.set_focus(Target::Program(window), false);
        assert_eq!(stage.seat.router.focus(), Target::None);
        stage.key_event(97, 30, true, false, lince_wire::Mods(0), None, 1);
        assert!(stage.seat.program.is_empty());
        stage.set_lock_window(0, Some(window));
        stage.set_focus(Target::Program(window), false);
        stage.set_focus(Target::Native(3), false);
        stage.key_event(97, 30, true, false, lince_wire::Mods(0), None, 2);
        assert!(
            stage
                .seat
                .program
                .last()
                .is_some_and(|i| i.window == window && matches!(i.ev, ProgramEv::Key { .. }))
        );
        stage.set_lock_window(0, None);
        stage.seat.program.clear();
        stage.key_event(98, 48, true, false, lince_wire::Mods(0), None, 3);
        assert!(stage.seat.program.is_empty());
    }

    #[test]
    fn lock_waits_for_a_protected_presentation_and_resets_on_surface_loss() {
        let (mut stage, _, _) = stream_stage(0);
        stage.set_session_locked(true);
        assert!(!stage.lock_presented());
        stage.outputs[0].lock.window = Some(42);
        stage.outputs[0].lock.first = Some(12);
        stage.on_presented(0, 11, 100, None);
        assert!(!stage.lock_presented());
        stage.on_presented(0, 12, 120, None);
        assert!(stage.lock_presented());
        stage.set_lock_window(0, None);
        stage.on_presented(0, 13, 140, None);
        assert!(!stage.lock_presented());
        assert!(stage.session_locked);
        stage.set_session_locked(false);
        assert!(!stage.session_locked);
    }

    fn relation() -> crate::shell::EdgeRec {
        crate::shell::EdgeRec {
            a: 0,
            b: 1,
            style: StyleId(0),
            colour: !0,
            flags: 0,
        }
    }

    #[test]
    fn large_edge_stream_grows_once_and_stays_in_the_draw_list() {
        let (mut stage, ws, vi) = stream_stage(16_354);
        stage.set_edges(ws, vec![relation(); 32_708]);
        stage.encode_streams(ws as usize);
        let scene = &stage.shell.workspaces[ws as usize];
        assert_eq!(scene.proxies.range.count, 16_354);
        assert!(!scene.edge_stream.dirty);
        let e = scene.edge_stream.range;
        assert_eq!(e.count, 32_708);
        assert_ne!(e.block, scene.proxies.range.block);
        stage.rebuild_list(vi);
        assert_eq!(
            stage.lists[vi as usize].cmds[0],
            DrawCmd::edges(e.block, e.first, e.count)
        );
        let encodes = stage.counters.stream_encodes;
        stage.ensure_stage_arena();
        stage.encode_streams(ws as usize);
        assert!(!stage.shell.views[vi as usize].list_dirty);
        assert_eq!(stage.counters.stream_encodes, encodes);
        assert_eq!(stage.arena_alloc.blocks(), 2);
    }

    #[test]
    fn impossible_streams_do_not_grow_the_arena_or_rebuild_the_list() {
        use crate::scene::types::MAX_BLOCKS;

        let (mut stage, ws, vi) = stream_stage(2);
        stage.encode_streams(ws as usize);
        let left = stage.arena_alloc.free_prims() as u32;
        let held = stage.arena_alloc.alloc(left).unwrap();
        let scene = &mut stage.shell.workspaces[ws as usize];
        scene.edges = vec![relation(); BLOCK_PRIMS as usize + 1];
        scene.edge_stream.dirty = true;
        stage.shell.views[vi as usize].list_dirty = false;
        stage.encode_streams(ws as usize);
        assert!(stage.shell.workspaces[ws as usize].edge_stream.dirty);
        assert!(!stage.shell.views[vi as usize].list_dirty);
        assert_eq!(stage.arena_alloc.blocks(), 1);
        let Gfx::Null(gfx) = &mut stage.gfx else {
            unreachable!()
        };
        gfx.blocks
            .resize_with(MAX_BLOCKS as usize, || lince_wire::PlainBlock::new(1).0);
        stage.shell.workspaces[ws as usize].edges.truncate(1);
        stage.encode_streams(ws as usize);
        assert!(stage.shell.workspaces[ws as usize].edge_stream.dirty);
        assert!(!stage.shell.views[vi as usize].list_dirty);
        assert_eq!(stage.arena_alloc.blocks(), 1);
        stage.arena_alloc.free(held);
        stage.encode_streams(ws as usize);
        assert!(!stage.shell.workspaces[ws as usize].edge_stream.dirty);
        assert!(stage.shell.views[vi as usize].list_dirty);
        assert_eq!(stage.arena_alloc.blocks(), 1);
    }

    fn r(x0: i32, y0: i32, x1: i32, y1: i32) -> IRect {
        IRect { x0, y0, x1, y1 }
    }

    fn area(rs: &[IRect]) -> i64 {
        rs.iter().map(|r| r.area()).sum()
    }

    #[test]
    fn only_hermite_needs_the_matching_previous_row() {
        let mut old = PoseSnapshot::default();
        old.poses.push((9, Pose::flat(20., 5.), Default::default()));
        let mut next = PoseSnapshot::default();
        next.poses.push((4, Pose::flat(7., 8.), Default::default()));
        next.poses
            .push((9, Pose::flat(24., 7.), Default::default()));
        next.poses[1].2.lin = [3., -2., 1.];
        let blend = Blend::Hermite { u: 0.5, dt: 0.125 };
        assert_eq!(
            sampled_pose(Some(&old), &next, 0, &PoseSampler::new(blend)),
            next.poses[0].1
        );
        assert_eq!(
            sampled_pose(None, &next, 1, &PoseSampler::new(blend)),
            next.poses[1].1
        );
        for mode in [blend, Blend::Hold, Blend::Extrapolate { secs: 0.005 }] {
            assert_eq!(
                sampled_pose(Some(&old), &next, 1, &PoseSampler::new(mode)),
                sample_pose(Some(&old.poses[0]), &next.poses[1], mode),
            );
        }
    }

    #[test]
    fn full_motion_keeps_offscreen_rows_and_stops_before_new_glides_or_other_workspaces() {
        use crate::gpu::bindings::TableId;
        for blend in [
            Blend::Hold,
            Blend::Hermite { u: 0.39, dt: 0.01 },
            Blend::Extrapolate { secs: 0.003 },
        ] {
            let mut pl = Placements::default();
            let mut roots = Table::new(TableId::Roots, RootGpu::default(), 0, 0);
            let mut old = PoseSnapshot::default();
            let mut next = PoseSnapshot::default();
            for k in 0..8 {
                let authority = if k == 2 {
                    Authority::Held
                } else {
                    Authority::Physics
                };
                let row = pl
                    .push(
                        u8::from(k == 7),
                        Pose::flat(0., 0.),
                        [1.5, 3., 0.],
                        0,
                        authority,
                    )
                    .unwrap();
                pl.motion_flags[k] = root_flags::GLIDE;
                if k == 0 {
                    continue;
                }
                let mut pose = Pose::flat(10_000_000.0 + k as f64, -65.0);
                if k == 3 {
                    pose.rot = [0., 0., 1., 0.];
                    pose.scale = 1.2;
                }
                if k == 4 {
                    pose = Pose::flat(0., 0.);
                }
                next.poses.push((row, pose, Default::default()));
                if k != 1 {
                    old.poses.push((row, pose, Default::default()));
                }
            }
            next.poses[2].2.lin = [-7.0, 3.0, 0.0];
            old.poses[1].1.pos[0] -= 1.0;
            pl.motion_flags[5] = 0;
            pl.clip[1] = 17;
            let prepared = PoseSampler::new(blend);
            assert_eq!(
                resolve_full_run(
                    &mut pl,
                    &mut roots,
                    Some(&old),
                    &next,
                    &prepared,
                    0,
                    true,
                    19
                ),
                (0, 0)
            );
            for row in 0..pl.len() {
                roots.write(row, pl.root(row));
            }
            let initial = resolve_full_run(
                &mut pl,
                &mut roots,
                Some(&old),
                &next,
                &prepared,
                0,
                true,
                19,
            );
            assert_eq!(initial, (4, 2));
            for k in [1, 3] {
                let b = &next.poses[k - 1];
                let expected = sample_pose(old.poses.iter().find(|a| a.0 == b.0), b, blend);
                assert_eq!(pl.resolved[k], expected);
                assert_eq!(
                    pl.bounds(k as Row),
                    crate::shell::placements::bounds_of(&expected, pl.half_ext[k])
                );
                assert_eq!(roots.get(k as Row), pl.root(k as Row));
            }
            assert_eq!(pl.last_move_ns, [0, 19, 0, 19, 0, 0, 0, 0]);
            assert_eq!(pl.resolved[2], Pose::flat(0., 0.));
            let continued = resolve_full_run(
                &mut pl,
                &mut roots,
                Some(&old),
                &next,
                &prepared,
                0,
                false,
                31,
            );
            assert_eq!(continued, (6, 2));
            assert_eq!(pl.last_move_ns, [0, 19, 0, 19, 0, 31, 31, 0]);
            assert_eq!(pl.resolved[7], Pose::flat(0., 0.));
            next.poses.remove(1);
            assert_eq!(
                resolve_full_run(
                    &mut pl,
                    &mut roots,
                    Some(&old),
                    &next,
                    &prepared,
                    0,
                    false,
                    40
                ),
                (1, 0)
            );
        }
    }

    #[test]
    fn only_visible_boxes_that_really_move_count_toward_full_damage() {
        use crate::shell::view::VisRow;
        let output = IRect::from_size(800, 600);
        let mut view = View::new(0, 0, output, 1.);
        view.camera.centre = [400., 300.];
        let mut pl = Placements::default();
        let mut old = PoseSnapshot::default();
        let mut next = PoseSnapshot::default();
        for k in 0..=128 + MAX_DAMAGE_RECTS {
            let x = if k < 128 {
                -500.
            } else {
                20. * (k - 127) as f64
            };
            let p = Pose::flat(x, 300.);
            let row = pl.push(0, p, [5., 5., 0.], 0, Authority::Physics).unwrap();
            next.poses
                .push((row, Pose::flat(x + 1., 300.), Default::default()));
            if k >= 128 {
                old.poses.push((row, p, Default::default()));
                view.visible.push(VisRow {
                    row,
                    lod: Lod::Summary,
                    occluded: false,
                });
            }
        }
        let fills = |v: &View, pl: &Placements, next: &PoseSnapshot, blend| {
            old_boxes_fill_output(v, pl, Some(&old), next, blend, 2, output)
        };
        assert!(fills(&view, &pl, &next, Blend::Hold));
        assert!(!fills(
            &view,
            &pl,
            &next,
            Blend::Hermite { u: 0., dt: 0.01 }
        ));
        pl.authority[128] = Authority::Held;
        assert!(!fills(&view, &pl, &next, Blend::Hold));
        pl.authority[128] = Authority::Physics;
        view.camera.centre[0] += 1000.;
        assert!(!fills(&view, &pl, &next, Blend::Hold));
        view.camera.centre[0] -= 1000.;
        next.poses.remove(0);
        assert!(fills(&view, &pl, &next, Blend::Hold));
        next.poses.pop();
        assert!(!fills(&view, &pl, &next, Blend::Hold));
    }

    #[test]
    fn a_rectangle_without_a_hole_is_the_ring_around_it_and_nothing_overlaps() {
        let mut out = [IRect::default(); 4];
        let n = subtract(r(98, 98, 1002, 702), r(100, 100, 1000, 700), &mut out);
        assert_eq!(n, 4);
        assert_eq!(area(&out[..n]), 904 * 604 - 900 * 600);
        for (i, a) in out[..n].iter().enumerate() {
            assert!(
                !a.intersects(&r(100, 100, 1000, 700)),
                "piece {i} enters the hole: {a:?}"
            );
            for b in &out[i + 1..n] {
                assert!(!a.intersects(b), "{a:?} overlaps {b:?}");
            }
        }
        assert_eq!(
            (
                subtract(r(0, 0, 10, 10), r(20, 20, 30, 30), &mut out),
                out[0]
            ),
            (1, r(0, 0, 10, 10))
        );
        assert_eq!(subtract(r(10, 10, 20, 20), r(0, 0, 30, 30), &mut out), 0);
    }

    #[test]
    fn the_background_is_cut_around_several_holes_and_left_whole_past_the_piece_limit() {
        let mut pieces = [IRect::default(); MAX_PIECES];
        let clip = r(0, 0, 1920, 1080);
        let holes = [(r(100, 100, 900, 700), 1), (r(1000, 100, 1800, 700), 2)];
        let n = pieces_around(clip, &holes, &mut pieces);
        assert_eq!(
            area(&pieces[..n]),
            clip.area() - holes.iter().map(|(h, _)| h.area()).sum::<i64>()
        );
        assert!(
            pieces[..n]
                .iter()
                .all(|p| holes.iter().all(|(h, _)| !p.intersects(h)))
        );
        let many: Vec<(IRect, Row)> = (0..8)
            .map(|i| (r(10 + 200 * i, 10, 100 + 200 * i, 50), i as Row))
            .collect();
        let n = pieces_around(clip, &many, &mut pieces);
        assert!(n <= MAX_PIECES);
        assert!(
            area(&pieces[..n]) >= clip.area() - many.iter().map(|(h, _)| h.area()).sum::<i64>()
        );
    }

    #[test]
    fn a_surface_paints_the_pixels_whose_centres_it_covers() {
        let mut view = crate::shell::view::View::new(0, 0, IRect::from_size(800, 600), 1.0);
        view.camera.centre = [400.0, 300.0];
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| crate::geom::DRect { x0, y0, x1, y1 };
        assert_eq!(
            painted_box(&view, &rect(10.0, 20.0, 110.0, 70.0)),
            r(10, 20, 110, 70)
        );
        assert_eq!(
            painted_box(&view, &rect(10.3, 20.5, 110.6, 70.4)),
            r(10, 20, 111, 70)
        );
        assert_eq!(
            painted_box(&view, &rect(10.6, 20.49, 110.5, 70.51)),
            r(11, 20, 110, 71)
        );
        view.camera.zoom = 2.0;
        assert_eq!(
            painted_box(&view, &rect(400.0, 300.0, 410.25, 305.0)),
            r(400, 300, 420, 310)
        );
    }
}
