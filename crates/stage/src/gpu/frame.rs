//! Recording and submitting one frame (design: `04c` C4 steps 9–12, C2.3 "record").
//!
//! A frame's command buffer is, in order:
//!
//! 1. atlas maintenance, if the atlas image was just (re)created;
//! 2. table copies: one `vkCmdCopyBuffer` per table with its regions (invariant G3), and atlas
//!    uploads;
//! 3. the output pass, under the damage scissor: background, then the multi-draw of the list;
//! 4. the return of the target to its rest layout.
//!
//! Between steps 2 and 3, only in a frame that shows a blurred row and only behind the gate of
//! unvalidated GPU paths: the backdrop pass (`begin_backdrop`, render's DR-111 and DR-112).
//!
//! Three timestamps bracket steps 1–2 and step 3. The submission signals the frames' timeline
//! semaphore at the frame's serial, and the frame's completion reaches the Stage's `epoll` through
//! the timeline's eventfd (`fence`, DR-60) or as a sync file exported from its slot's fence.
//!
//! Nothing here panics on a Vulkan error: every fallible call returns [`GpuError`]. Dropping a
//! [`FrameEncoder`] without submitting abandons the frame and releases what it reserved.

use super::bindings::{SceneBindings, TableId};
use super::device::DeviceShared;
use super::pipelines::{FormatPipelines, PipelineSet};
use super::staging::{StagingRing, StagingSlice};
use super::target::TargetImage;
use super::{Gpu, GpuError, GpuResult, VkCtx};
use crate::geom::IRect;
use crate::scene::types::DrawCmd;
use ash::vk;
use bytemuck::{Pod, Zeroable};
use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd};
use std::sync::Arc;

/// Frames that may be in flight at once. A frame that finds no free slot is skipped.
pub const FRAME_SLOTS: usize = 8;
const QUERIES_PER_FRAME: u32 = 3;

/// Recorded command buffers the fast path keeps (render's DR-58): enough for every pairing of a
/// host's targets (a swapchain's 3 or 4 images) with one program's buffers (3 or 4).
const WINDOW_ENTRIES: usize = 16;
/// Four separate entries cover a swapchain's images without evicting window frames.
const FAST_ENTRIES: usize = WINDOW_ENTRIES + 4;
/// Bytes of each fixed staging region: its view block, then its commands.
const WINDOW_BYTES: usize = 1024;
const DENSE_BYTES: usize = 32 << 10;
/// Where an entry's commands begin in its region.
const FAST_CMDS_AT: usize = 256;
/// Most commands, runs of one pipeline and program buffers a frame of the fast path has.
const MAX_WINDOW_CMDS: usize = (WINDOW_BYTES - FAST_CMDS_AT) / size_of::<DrawCmd>();
const MAX_DENSE_CMDS: usize = (DENSE_BYTES - FAST_CMDS_AT) / size_of::<DrawCmd>();
const MAX_FAST_RUNS: usize = 8;
const MAX_FAST_TEXTURES: usize = 4;
const _: () = assert!(size_of::<crate::scene::types::ViewGpu>() <= FAST_CMDS_AT);
const _: () = assert!(MAX_DENSE_CMDS <= u16::MAX as usize);
const _: () = assert!(fast_base(FAST_ENTRIES) == super::staging::FIXED_BYTES as usize);

const fn fast_base(entry: usize) -> usize {
    if entry < WINDOW_ENTRIES {
        entry * WINDOW_BYTES
    } else {
        WINDOW_ENTRIES * WINDOW_BYTES + (entry - WINDOW_ENTRIES) * DENSE_BYTES
    }
}

fn fast_entries(grid: bool, draws: usize) -> Option<std::ops::Range<usize>> {
    match (grid, draws) {
        (false, 1..=MAX_WINDOW_CMDS) => Some(0..WINDOW_ENTRIES),
        (true, n) if n > MAX_WINDOW_CMDS && n <= MAX_DENSE_CMDS => {
            Some(WINDOW_ENTRIES..FAST_ENTRIES)
        }
        _ => None,
    }
}

/// Parameters of the procedural background; mirrors `GridParams` in `shaders/grid.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GridParams {
    pub bg: [f32; 4],
    pub line: [f32; 4],
    pub centre: [f32; 2],
    pub phase: [f32; 2],
    pub spacing_px: f32,
    pub thickness_px: f32,
    pub strength: f32,
    /// Each arm's length from a crossing, in cells: 0.5 and over draws full lines, less the old
    /// themes' crosses (the `CanvasPattern` token ÷ 200).
    pub reach: f32,
}

/// One region of a staged table update: `len` bytes from staging offset `src` to byte `dst` of
/// the table's GPU buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyRegion {
    pub src: u32,
    pub dst: u64,
    pub len: u32,
}

/// What the 3D workstream's world passes (`gpu/world.rs`) record with, outside any pass
/// ([`FrameEncoder::world_recorder`]).
pub(crate) struct WorldRecorder<'e> {
    pub(crate) dev: &'e ash::Device,
    pub(crate) cb: vk::CommandBuffer,
    /// The staging buffer: view blocks and indirect commands at this frame's offsets.
    pub(crate) staging: vk::Buffer,
    /// Draws one multi-draw call may carry: the device's limit, at most `MULTI_DRAW_RUN`.
    pub(crate) max_draws: u32,
    pub(crate) pipelines: &'e super::world::WorldPipelines,
}

/// One glyph image to copy from staging into an atlas page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasUpload {
    pub src: u32,
    pub page: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// One rectangle to copy from an upload buffer into a texture: rows of `row_texels` texels
/// starting at byte `src`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexCopy {
    pub src: u64,
    pub row_texels: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// One band of rows of one mip level of a picture, copied from its upload buffer: rows
/// `y .. y + rows` of level `level`, which is `width` texels wide and starts at byte `src`
/// (tightly packed RGBA8 rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelCopy {
    pub src: u64,
    pub level: u32,
    pub width: u32,
    pub y: u32,
    pub rows: u32,
}

/// What the output pass does with the target's previous contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadKind {
    /// Keep them: a partial redraw under a damage scissor.
    Load,
    /// Ignore them: the frame redraws every pixel.
    Discard,
}

/// A binary semaphore the swapchain present must wait on.
#[derive(Clone, Copy, Debug)]
pub struct PresentWait(pub(crate) vk::Semaphore);

/// A binary semaphore signalled when an acquired swapchain image is ready to be rendered to.
#[derive(Clone, Copy, Debug)]
pub struct AcquireWait(pub(crate) vk::Semaphore);

/// Options of a submission.
#[derive(Clone, Copy, Debug, Default)]
pub struct SubmitInfo {
    /// Signal a semaphore for the present that follows.
    pub signal_present: bool,
    /// Wait for a swapchain acquisition before the colour output.
    pub wait_acquire: Option<AcquireWait>,
    /// The frame's host takes its completion as a sync file (a KMS host's in-fence for a scan-out
    /// buffer, `Host::render_done`): its fence is exported (DR-60).
    pub sync_file: bool,
}

/// How the Stage learns that a submitted frame has completed (render's DR-60).
#[derive(Debug)]
pub enum FrameFence {
    /// It had completed already.
    Done,
    /// A sync file that becomes readable when it completes: for a host that takes one
    /// ([`SubmitInfo::sync_file`]), or where there is no timeline.
    SyncFile(OwnedFd),
    /// Its point on the frames' timeline: the timeline's eventfd ([`FramePool::fence_fd`]) rings
    /// when it signals, and the frame is done once [`FramePool::timeline_reached`] reaches its
    /// serial.
    Timeline,
}

/// A submitted frame.
#[derive(Debug)]
pub struct Submitted {
    pub serial: u64,
    pub slot: usize,
    /// How the Stage learns that the frame has completed on the GPU.
    pub fence: FrameFence,
    pub present_wait: Option<PresentWait>,
    /// Bytes this frame wrote into the staging ring.
    pub staging_bytes: u64,
}

/// Most draw commands handed to the driver in one multi-draw call.
///
/// The design draws a view's list as one multi-draw. On the reference driver (Mesa ANV) a
/// multi-draw of 100 commands or more takes a path that builds the draws in a ring buffer of
/// 512 KiB belonging to the command buffer: that buffer is unmapped and mapped again on every
/// frame, and every eighth frame its allocator creates a fresh 4 MiB block, which costs the
/// recording thread about a millisecond. Runs below the driver's threshold avoid the path at
/// no measurable cost (DECISIONS.md D-46). Other drivers see a few more calls.
pub const MULTI_DRAW_RUN: u32 = 96;

/// GPU time of a completed frame, from timestamp queries.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTimes {
    pub serial: u64,
    /// Table copies and uploads; the output pass.
    pub gpu_ns: [u32; 2],
    pub total_ns: u32,
    /// False when the queries were not available (never expected once the fence has signalled).
    pub valid: bool,
    /// Fragment-shader invocations of the frame's passes; 0 without pipeline statistics.
    pub fragments: u64,
    /// The GPU's clock when it is recorded (measurements, DR-53; 0 otherwise): the clock its driver
    /// requested just before the frame was submitted, MHz.
    pub req_mhz: u16,
    /// The GPU's actual clock when the frame was found complete, MHz; 0 when it had gone idle.
    pub act_mhz: u16,
    /// A power or thermal limit held the GPU's clock down when the frame was found complete.
    pub throttled: bool,
}

struct Slot {
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    semaphore: vk::Semaphore,
    serial: u64,
    busy: bool,
    /// The clock requested when this slot's frame was submitted (DR-53; 0 when not recorded).
    req_mhz: u16,
    /// The queries its frame wrote: its own block, or a fast entry's (DR-58).
    query_block: u32,
    /// The fast entry whose command buffer its frame submitted.
    fast: Option<usize>,
    /// Its fence was submitted and not reset by an export: `complete` resets it (DR-60).
    reset_due: bool,
}

/// What a recorded command buffer of the fast path was recorded for (render's DR-58): equal keys
/// record equal commands. What each submission rewrites in the entry's fixed region (the view
/// block, the commands' contents) is not in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FastKey {
    target: vk::Image,
    view: vk::ImageView,
    format: vk::Format,
    rest_layout: vk::ImageLayout,
    extent: [u32; 2],
    keep: bool,
    foreign_target: bool,
    textures: [u32; MAX_FAST_TEXTURES],
    texture_count: u8,
    scissor: IRect,
    viewport: IRect,
    set_generation: u64,
    targets_gone: u64,
    /// The grid draw embeds these push constants. Compare every bit, including signed zero.
    grid: Option<(vk::Pipeline, [u32; 16])>,
    /// The draws: runs of one pipeline and their lengths.
    runs: [(vk::Pipeline, u16); MAX_FAST_RUNS],
    run_count: u8,
}

/// One recorded command buffer of the fast path.
struct FastEntry {
    cb: vk::CommandBuffer,
    /// What it holds; `None` while it holds nothing whole.
    key: Option<FastKey>,
    /// The serial of its last submission, until that frame is complete: its region and its
    /// command buffer are left alone until then.
    pending: Option<u64>,
    /// The serial of its last use, for the least recently used choice.
    used: u64,
}

/// A frame of the fast path (render's DR-58): one flat view under one scissor.
/// A dense canvas draws the grid once under the whole list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FastFrame<'f> {
    pub(crate) target: &'f TargetImage,
    pub(crate) load: LoadKind,
    /// The program buffers it samples (dmabuf textures), taken and given back around the pass.
    pub(crate) textures: &'f [u32],
    pub(crate) scissor: IRect,
    pub(crate) viewport: IRect,
    pub(crate) view: &'f crate::scene::types::ViewGpu,
    pub(crate) cmds: &'f [DrawCmd],
    pub(crate) grid: Option<&'f GridParams>,
}

/// Commands themselves are rewritten in staging, but the pipeline order and
/// number of draws in each indirect call are baked into the command buffer.
fn fast_runs(
    cmds: &[DrawCmd],
    fmt: &FormatPipelines,
) -> Option<([(vk::Pipeline, u16); MAX_FAST_RUNS], u8)> {
    let mut runs = [(vk::Pipeline::null(), 0u16); MAX_FAST_RUNS];
    let mut count = 0usize;
    for c in cmds {
        let p = fmt.for_class(c.class());
        if count > 0 && runs[count - 1].0 == p {
            runs[count - 1].1 += 1;
        } else {
            *runs.get_mut(count)? = (p, 1);
            count += 1;
        }
    }
    Some((runs, count as u8))
}

fn fast_grid(grid: &GridParams, pipeline: vk::Pipeline) -> (vk::Pipeline, [u32; 16]) {
    (pipeline, bytemuck::cast(*grid))
}

/// How a frame uses a fast entry.
#[derive(Clone, Copy, Debug)]
struct FastUse {
    entry: usize,
    /// Its command buffer is submitted as it was recorded for an earlier frame.
    replay: bool,
}

/// Command buffers, fences, timestamp queries and the staging ring of the frames in flight.
pub struct FramePool {
    gpu: Gpu,
    shared: Arc<DeviceShared>,
    cmd_pool: vk::CommandPool,
    slots: Vec<Slot>,
    queries: vk::QueryPool,
    /// One pipeline-statistics query per slot (fragment invocations), when the device has them.
    stats: vk::QueryPool,
    staging: StagingRing,
    last_submitted: u64,
    ns_per_tick: f64,
    max_draw_count: u32,
    /// The GPU's clock files, when a measurement records the clock per frame (DR-53).
    freq: Option<super::freq::GpuFreq>,
    /// The fast path's recorded command buffers (DR-58).
    fast: Vec<FastEntry>,
    /// Frames submitted through the fast path: replayed as recorded, and recorded for it.
    fast_replays: u64,
    fast_records: u64,
    /// The frames' timeline and its eventfd (DR-60); `None`: every frame exports its fence as a
    /// sync file.
    watch: Option<super::fence::FenceWatch>,
    /// Whether a frame's sync file gets its vblank as a deadline (DR-25).
    deadlines: bool,
    /// The newest slice waited for at its submission, on a CPU device without the timeline
    /// (lavapipe: `begin_slice` refuses on a GPU without it).
    waited_through: u64,
}

impl std::fmt::Debug for FramePool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FramePool")
            .field("last_submitted", &self.last_submitted)
            .field("in_flight", &self.slots.iter().filter(|s| s.busy).count())
            .finish()
    }
}

impl FramePool {
    pub fn new(gpu: &Gpu) -> GpuResult<FramePool> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let staging = StagingRing::new(gpu)?;
        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(shared.queue_family)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: valid create info; the pool is used by the Stage thread only.
        let cmd_pool =
            unsafe { dev.create_command_pool(&pool_info, None) }.ctx("vkCreateCommandPool")?;
        let watch = super::fence::FenceWatch::new(&shared);
        let deadlines = watch
            .as_ref()
            .map_or_else(|| super::fence::deadlines_for(None), |w| w.deadlines);
        let mut this = FramePool {
            gpu: gpu.clone(),
            shared: shared.clone(),
            cmd_pool,
            slots: Vec::with_capacity(FRAME_SLOTS),
            queries: vk::QueryPool::null(),
            stats: vk::QueryPool::null(),
            staging,
            last_submitted: 0,
            ns_per_tick: shared.info.timestamp_period_ns as f64,
            max_draw_count: shared.info.max_draw_indirect_count.max(1),
            freq: super::freq::GpuFreq::open_if_recording(shared.info.drm_primary),
            fast: Vec::with_capacity(FAST_ENTRIES),
            fast_replays: 0,
            fast_records: 0,
            watch,
            deadlines,
            waited_through: 0,
        };
        let blocks = (FRAME_SLOTS + FAST_ENTRIES) as u32;
        let q_info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(blocks * QUERIES_PER_FRAME);
        // SAFETY: valid create info.
        this.queries = unsafe { dev.create_query_pool(&q_info, None) }.ctx("vkCreateQueryPool")?;
        if shared.info.pipeline_statistics && super::freq::recording() {
            let s_info = vk::QueryPoolCreateInfo::default()
                .query_type(vk::QueryType::PIPELINE_STATISTICS)
                .query_count(blocks)
                .pipeline_statistics(vk::QueryPipelineStatisticFlags::FRAGMENT_SHADER_INVOCATIONS);
            // SAFETY: valid create info; the feature was enabled at device creation.
            this.stats = unsafe { dev.create_query_pool(&s_info, None) }
                .ctx("vkCreateQueryPool(statistics)")?;
        }
        let alloc = vk::CommandBufferAllocateInfo::default()
            .command_pool(cmd_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(blocks);
        // SAFETY: the pool is live.
        let mut cbs =
            unsafe { dev.allocate_command_buffers(&alloc) }.ctx("vkAllocateCommandBuffers")?;
        for cb in cbs.drain(FRAME_SLOTS..) {
            this.fast.push(FastEntry {
                cb,
                key: None,
                pending: None,
                used: 0,
            });
        }
        for cb in cbs {
            let mut export = vk::ExportFenceCreateInfo::default()
                .handle_types(vk::ExternalFenceHandleTypeFlags::SYNC_FD);
            let fence_info = vk::FenceCreateInfo::default().push_next(&mut export);
            // SAFETY: valid create info; SYNC_FD export was verified at device selection.
            let fence = unsafe { dev.create_fence(&fence_info, None) }.ctx("vkCreateFence")?;
            // SAFETY: valid create info.
            let semaphore =
                match unsafe { dev.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) } {
                    Ok(s) => s,
                    Err(e) => {
                        // SAFETY: the fence is unused.
                        unsafe { dev.destroy_fence(fence, None) };
                        return Err(GpuError::Vk(e, "vkCreateSemaphore"));
                    }
                };
            let query_block = this.slots.len() as u32;
            this.slots.push(Slot {
                cb,
                fence,
                semaphore,
                serial: 0,
                busy: false,
                req_mhz: 0,
                query_block,
                fast: None,
                reset_due: false,
            });
        }
        Ok(this)
    }

    /// Serial of the newest submitted frame; 0 before the first.
    pub fn last_submitted(&self) -> u64 {
        self.last_submitted
    }

    pub fn in_flight(&self) -> usize {
        self.slots.iter().filter(|s| s.busy).count()
    }

    pub fn staging_in_use(&self) -> u64 {
        self.staging.in_use()
    }

    pub(crate) fn staging_ring(&self) -> &StagingRing {
        &self.staging
    }

    /// Bytes of the staging ring not held by frames in flight.
    pub fn staging_free(&self) -> u64 {
        self.staging.free()
    }

    /// Makes room in the staging ring for a frame that needs at most `need` bytes (render's
    /// DR-70); the scene set names a new ring from the next frame. A frame whose need no ring can
    /// hold is skipped before it changes any state.
    pub fn fit_staging(
        &mut self,
        need: u64,
        now_ns: u64,
        bindings: &mut SceneBindings,
    ) -> GpuResult<()> {
        if self.staging.fit(need, now_ns)? {
            bindings.set_staging(self.staging.buffer.handle);
        }
        Ok(())
    }

    /// Makes the staging ring at least `bytes` large and keeps it (`StagingRing::pin`): before the
    /// 3D world's descriptor sets name it.
    pub fn pin_staging(&mut self, bytes: u64, bindings: &mut SceneBindings) -> GpuResult<()> {
        if self.staging.pin(bytes)? {
            bindings.set_staging(self.staging.buffer.handle);
        }
        Ok(())
    }

    /// [`FramePool::pin_staging`] with a ring buffer made ahead on a worker
    /// ([`super::staging::ring_buffer`]: the 3D workstream's DW-26), so nothing is allocated or
    /// pre-faulted on the Stage thread. A ring already pinned drops the buffer and changes nothing.
    pub fn pin_staging_with(
        &mut self,
        buffer: super::memory::Buffer,
        bindings: &mut SceneBindings,
    ) {
        if self.staging.pin_with(buffer) {
            bindings.set_staging(self.staging.buffer.handle);
        }
    }

    /// Starts recording frame `serial`. Serials must increase.
    pub fn begin<'a>(
        &'a mut self,
        serial: u64,
        bindings: &'a mut SceneBindings,
        pipelines: &'a PipelineSet,
    ) -> GpuResult<FrameEncoder<'a>> {
        let Some(slot) = self.slots.iter().position(|s| !s.busy) else {
            return Err(GpuError::Exhausted("frame slots"));
        };
        let set = bindings.prepare(self.last_submitted)?;
        let cb = self.slots[slot].cb;
        self.staging.begin_frame();
        let mut enc = FrameEncoder {
            pool: self,
            bindings,
            pipelines,
            slot,
            serial,
            cb,
            query_block: slot as u32,
            begun: false,
            ended: false,
            sealed: false,
            fast: None,
            fast_key: None,
            set,
            copies_pending: false,
            in_pass: None,
            fmt: None,
            bound: vk::Pipeline::null(),
            atlas_prepared: false,
            submitted: false,
            world_copies_pending: false,
        };
        enc.prepare_atlas()?;
        enc.prepare_textures()?;
        Ok(enc)
    }

    /// Frames submitted through the fast path (DR-58): replayed as recorded, and recorded for it.
    pub fn fast_counts(&self) -> (u64, u64) {
        (self.fast_replays, self.fast_records)
    }

    /// The frames' timeline's eventfd, for the Stage's `epoll` set, edge-triggered (DR-60); `None`
    /// when every frame exports a sync file.
    pub fn fence_fd(&self) -> Option<BorrowedFd<'_>> {
        self.watch.as_ref().map(|w| w.fd())
    }

    /// The highest serial whose frame is done, of those watched on the timeline (DR-60): read when
    /// its eventfd rang. 0 with no timeline.
    pub fn timeline_reached(&mut self) -> u64 {
        self.watch.as_mut().map_or(0, |w| w.reached())
    }

    /// Frame `serial`, watched on the timeline, is needed by `deadline_ns` (DR-25).
    pub fn fence_deadline(&self, serial: u64, deadline_ns: u64) {
        if let Some(w) = &self.watch {
            w.set_deadline(serial, deadline_ns);
        }
    }

    /// Whether a frame's sync file gets its vblank as a deadline (DR-25): not where the driver
    /// ignores deadlines.
    pub fn fence_deadlines(&self) -> bool {
        self.deadlines
    }

    /// Eventfd arms that failed, whose frames were waited for (DR-60); `None`: no timeline.
    pub fn fence_failures(&self) -> Option<u64> {
        self.watch.as_ref().map(|w| w.failures)
    }

    /// The fence of frame `serial` in `slot` has signalled: frees the slot, releases the
    /// frame's staging data and reads its timestamps.
    pub fn complete(&mut self, serial: u64, slot: usize) -> FrameTimes {
        let mut times = FrameTimes {
            serial,
            ..Default::default()
        };
        if let Some(f) = &self.freq {
            (times.act_mhz, times.throttled) = (f.actual(), f.throttled());
        }
        let Some(s) = self.slots.get_mut(slot) else {
            return times;
        };
        if !s.busy || s.serial != serial {
            return times;
        }
        s.busy = false;
        times.req_mhz = s.req_mhz;
        let block = s.query_block;
        if let Some(e) = s.fast.take()
            && let Some(entry) = self.fast.get_mut(e)
            && entry.pending == Some(serial)
        {
            entry.pending = None;
        }
        if std::mem::take(&mut s.reset_due) {
            let fence = s.fence;
            // SAFETY: the frame that used this fence has completed, so no queue operation refers
            // to it. (A fence whose sync file was exported was reset by the export, copy
            // transference; a frame watched on the timeline submitted none: DR-60.)
            unsafe {
                let _ = self.shared.device.reset_fences(&[fence]);
            }
        }
        self.staging.complete_through(serial);
        let mut data = [[0u64; 2]; QUERIES_PER_FRAME as usize];
        // SAFETY: the query range is the one this frame wrote (its slot's or its fast entry's),
        // reset by it and not by another frame since; the call does not wait (no WAIT flag) and
        // writes at most `data`'s size.
        let ok = unsafe {
            self.shared.device.get_query_pool_results(
                self.queries,
                block * QUERIES_PER_FRAME,
                &mut data,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY,
            )
        };
        if ok.is_ok() && data.iter().all(|d| d[1] != 0) {
            let ns = |a: u64, b: u64| {
                (b.wrapping_sub(a) as f64 * self.ns_per_tick).min(u32::MAX as f64) as u32
            };
            times.gpu_ns = [ns(data[0][0], data[1][0]), ns(data[1][0], data[2][0])];
            times.total_ns = ns(data[0][0], data[2][0]);
            times.valid = true;
        }
        if self.stats != vk::QueryPool::null() {
            let mut st = [[0u64; 2]; 1];
            // SAFETY: the query is the one this frame wrote, which has completed; no WAIT flag.
            let ok = unsafe {
                self.shared.device.get_query_pool_results(
                    self.stats,
                    block,
                    &mut st,
                    vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY,
                )
            };
            if ok.is_ok() && st[0][1] != 0 {
                times.fragments = st[0][0];
            }
        }
        times
    }

    /// Starts an effect slice (the 3D workstream's F5, `04c` C8; render's DR-80): a submission of
    /// its own in the frames' sequence, at `serial` (the Stage's next serial, `Stage::take_serial`),
    /// in a free frame slot. Its command buffer is begun with its first timestamp; the caller
    /// records its work and submits it ([`SliceEncoder::submit`]). It signals the frames' timeline
    /// at its serial, so it needs the timeline (DR-60): `Missing` without one on a GPU,
    /// `Exhausted` with no free slot. A CPU device (lavapipe) without the timeline may begin one,
    /// waited for at its submission, so every slice path runs there under validation first.
    pub fn begin_slice(&mut self, serial: u64) -> GpuResult<SliceEncoder<'_>> {
        if self.watch.is_none() && self.shared.info.device_type != "CPU" {
            return Err(GpuError::Missing(
                "the frames' timeline for an effect slice".into(),
            ));
        }
        if serial <= self.last_submitted {
            return Err(GpuError::Platform(format!(
                "slice serial {serial} not above {}",
                self.last_submitted
            )));
        }
        let Some(slot) = self.slots.iter().position(|s| !s.busy) else {
            return Err(GpuError::Exhausted("frame slots"));
        };
        let (cb, block) = (self.slots[slot].cb, slot as u32);
        let dev = &self.shared.device;
        // SAFETY: the slot is free, so its command buffer is neither pending nor recording (an
        // abandoned frame or slice ended it); beginning it resets it (the pool allows per-buffer
        // reset). Its queries are not in use for the same reason. Only the Stage thread uses this
        // pool.
        unsafe {
            dev.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .ctx("vkBeginCommandBuffer")?;
            dev.cmd_reset_query_pool(
                cb,
                self.queries,
                block * QUERIES_PER_FRAME,
                QUERIES_PER_FRAME,
            );
            dev.cmd_write_timestamp2(
                cb,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                self.queries,
                block * QUERIES_PER_FRAME,
            );
        }
        self.staging.begin_frame();
        Ok(SliceEncoder {
            pool: self,
            slot,
            serial,
            cb,
            ended: false,
            submitted: false,
        })
    }

    /// The GPU time of slice `t` once the frames' timeline has reached its serial (as last read
    /// when the timeline's eventfd rang: no system call), freeing its slot and its staging; `None`
    /// while it runs. A ticket already answered gives `None`.
    pub fn slice_done(&mut self, t: SliceTicket) -> Option<u32> {
        let reached = self
            .watch
            .as_ref()
            .map_or(self.waited_through, |w| w.last_reached());
        let s = self.slots.get_mut(t.slot)?;
        if reached < t.serial || !s.busy || s.serial != t.serial {
            return None;
        }
        s.busy = false;
        let block = s.query_block;
        self.staging.complete_through(t.serial);
        let mut data = [[0u64; 2]; QUERIES_PER_FRAME as usize];
        // SAFETY: the query range is the one this slice wrote (its slot's), reset by it and not by
        // another submission since; the call does not wait (no WAIT flag) and writes at most
        // `data`'s size.
        let ok = unsafe {
            self.shared.device.get_query_pool_results(
                self.queries,
                block * QUERIES_PER_FRAME,
                &mut data,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY,
            )
        };
        let ns = if ok.is_ok() && data.iter().all(|d| d[1] != 0) {
            (data[2][0].wrapping_sub(data[0][0]) as f64 * self.ns_per_tick).min(u32::MAX as f64)
                as u32
        } else {
            0
        };
        Some(ns)
    }
}

/// A submitted effect slice: its serial on the frames' timeline and its frame slot
/// ([`FramePool::begin_slice`], [`FramePool::slice_done`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceTicket {
    pub serial: u64,
    pub slot: usize,
}

/// An effect slice being recorded ([`FramePool::begin_slice`]). Dropped without
/// [`SliceEncoder::submit`], nothing was submitted: its command buffer is ended and its staging
/// given back.
pub struct SliceEncoder<'a> {
    pool: &'a mut FramePool,
    slot: usize,
    serial: u64,
    cb: vk::CommandBuffer,
    ended: bool,
    submitted: bool,
}

impl std::fmt::Debug for SliceEncoder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SliceEncoder")
            .field("serial", &self.serial)
            .field("slot", &self.slot)
            .finish()
    }
}

impl SliceEncoder<'_> {
    pub fn device(&self) -> &ash::Device {
        &self.pool.shared.device
    }

    pub fn gpu(&self) -> &Gpu {
        &self.pool.gpu
    }

    /// The command buffer to record the slice's work into (begun; ended by `submit`).
    pub fn cb(&self) -> vk::CommandBuffer {
        self.cb
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The slice's part of the staging ring, released when it completes.
    pub fn staging(&mut self) -> StagingSlice<'_> {
        self.pool.staging.slice()
    }

    /// Writes the last timestamp, ends the command buffer and submits it on the one queue,
    /// signalling the frames' timeline at the slice's serial with the timeline's eventfd armed for
    /// that point (DR-60), so its completion wakes the Stage like a frame's.
    pub fn submit(mut self) -> GpuResult<SliceTicket> {
        let dev = &self.pool.shared.device;
        let block = self.slot as u32;
        // SAFETY: recording into the slice's command buffer, then ending it. Its block's middle
        // query is written too, so the block reads back whole (`slice_done`).
        unsafe {
            dev.cmd_write_timestamp2(
                self.cb,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                self.pool.queries,
                block * QUERIES_PER_FRAME + 1,
            );
            dev.cmd_write_timestamp2(
                self.cb,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                self.pool.queries,
                block * QUERIES_PER_FRAME + 2,
            );
            self.ended = true;
            dev.end_command_buffer(self.cb).ctx("vkEndCommandBuffer")?;
        }
        let timeline = self.pool.watch.as_ref().map(|w| w.timeline());
        let fence = self.pool.slots[self.slot].fence;
        let cbs = [vk::CommandBufferSubmitInfo::default().command_buffer(self.cb)];
        let signals = [vk::SemaphoreSubmitInfo::default()
            .semaphore(timeline.unwrap_or_default())
            .value(self.serial)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let submit = vk::SubmitInfo2::default()
            .command_buffer_infos(&cbs)
            .signal_semaphore_infos(if timeline.is_some() {
                &signals[..]
            } else {
                &[]
            });
        {
            let queue = self
                .pool
                .shared
                .queue
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            // SAFETY: the queue lock is held; the command buffer is complete; the timeline's value
            // is this slice's serial, above every serial submitted before (`begin_slice`); without
            // a timeline (lavapipe) the slot's fence is unsignalled and unused (its slot was free).
            unsafe {
                dev.queue_submit2(
                    *queue,
                    &[submit],
                    if timeline.is_some() {
                        vk::Fence::null()
                    } else {
                        fence
                    },
                )
            }
            .ctx("vkQueueSubmit2")?;
        }
        self.submitted = true;
        let serial = self.serial;
        self.pool.staging.commit_frame(serial);
        self.pool.last_submitted = serial;
        let s = &mut self.pool.slots[self.slot];
        s.busy = true;
        s.serial = serial;
        s.req_mhz = 0;
        s.query_block = block;
        s.fast = None;
        s.reset_due = false;
        match self.pool.watch.as_mut() {
            Some(w) => {
                if !w.arm(serial) {
                    w.wait(serial);
                    w.reached();
                }
            }
            None => {
                // SAFETY: the fence belongs to this device and has the pending signal of the
                // submission above; once it signalled nothing refers to it, so it may be reset.
                unsafe {
                    let _ = self
                        .pool
                        .shared
                        .device
                        .wait_for_fences(&[fence], true, u64::MAX);
                    let _ = self.pool.shared.device.reset_fences(&[fence]);
                }
                self.pool.waited_through = serial;
            }
        }
        Ok(SliceTicket {
            serial,
            slot: self.slot,
        })
    }
}

impl Drop for SliceEncoder<'_> {
    fn drop(&mut self) {
        if !self.submitted {
            if !self.ended {
                // SAFETY: the command buffer is recording (begun by `begin_slice`, not ended) and
                // no pass is open in it.
                unsafe {
                    let _ = self.pool.shared.device.end_command_buffer(self.cb);
                }
            }
            self.pool.staging.abort_frame();
        }
    }
}

impl Drop for FramePool {
    fn drop(&mut self) {
        self.shared.wait_idle();
        // SAFETY: the queue is idle, so no command buffer, fence, semaphore or query is in use.
        unsafe {
            let dev = &self.shared.device;
            for s in &self.slots {
                dev.destroy_fence(s.fence, None);
                dev.destroy_semaphore(s.semaphore, None);
            }
            if self.queries != vk::QueryPool::null() {
                dev.destroy_query_pool(self.queries, None);
            }
            if self.stats != vk::QueryPool::null() {
                dev.destroy_query_pool(self.stats, None);
            }
            dev.destroy_command_pool(self.cmd_pool, None);
        }
    }
}

struct PassState {
    image: vk::Image,
    rest_layout: vk::ImageLayout,
    /// The frame's fragment-statistics query is open inside this pass (the output pass only).
    query: bool,
    /// A scan-out buffer: released to the foreign queue family after the pass.
    foreign: bool,
}

/// Records one frame. Obtain with [`FramePool::begin`]; finish with [`FrameEncoder::submit`].
pub struct FrameEncoder<'a> {
    pool: &'a mut FramePool,
    bindings: &'a mut SceneBindings,
    pipelines: &'a PipelineSet,
    slot: usize,
    serial: u64,
    /// What this frame records into and submits: its slot's command buffer, or a fast entry's.
    cb: vk::CommandBuffer,
    /// The block of queries its commands write.
    query_block: u32,
    /// The command buffer has been begun, and ended.
    begun: bool,
    ended: bool,
    /// The fast path took the frame: nothing more is recorded (DR-58).
    sealed: bool,
    fast: Option<FastUse>,
    /// What a fast entry recorded in this frame holds, once submitted.
    fast_key: Option<FastKey>,
    set: vk::DescriptorSet,
    copies_pending: bool,
    in_pass: Option<PassState>,
    fmt: Option<FormatPipelines>,
    bound: vk::Pipeline,
    atlas_prepared: bool,
    submitted: bool,
    /// Staged copies into world buffers were recorded and are not yet made visible.
    world_copies_pending: bool,
}

/// What a blit reads (`shaders/blit.wgsl` `BlitParams`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct BlitParams {
    tex: u32,
    pad: [u32; 3],
    viewport: [f32; 4],
    uv_max: [f32; 2],
    pad2: [f32; 2],
}

impl std::fmt::Debug for FrameEncoder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameEncoder")
            .field("serial", &self.serial)
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}

/// Every level and layer of a colour image.
const COLOR_RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: vk::REMAINING_MIP_LEVELS,
    base_array_layer: 0,
    layer_count: vk::REMAINING_ARRAY_LAYERS,
};

impl<'a> FrameEncoder<'a> {
    #[inline]
    fn dev(&self) -> &ash::Device {
        &self.pool.shared.device
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Begins the command buffer before its first command: resets this frame's queries and
    /// writes its first timestamp. A fast entry's command buffer is begun for any number of
    /// submissions (DR-58), a slot's for one.
    fn ensure_begun(&mut self) -> GpuResult<()> {
        if self.sealed {
            return Err(GpuError::Exhausted(
                "recording into a frame the fast path took",
            ));
        }
        if self.begun {
            return Ok(());
        }
        let flags = if self.fast.is_some() {
            vk::CommandBufferUsageFlags::empty()
        } else {
            vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT
        };
        let first_query = self.query_block * QUERIES_PER_FRAME;
        let dev = &self.pool.shared.device;
        // SAFETY: the command buffer is not pending (its slot is free, or its fast entry's last
        // submission has completed) and not recording; beginning it resets it (the pool allows
        // per-buffer reset). Its queries are not in use for the same reason. Only the Stage
        // thread touches this pool.
        unsafe {
            dev.begin_command_buffer(self.cb, &vk::CommandBufferBeginInfo::default().flags(flags))
                .ctx("vkBeginCommandBuffer")?;
            dev.cmd_reset_query_pool(self.cb, self.pool.queries, first_query, QUERIES_PER_FRAME);
            if self.pool.stats != vk::QueryPool::null() {
                dev.cmd_reset_query_pool(self.cb, self.pool.stats, self.query_block, 1);
            }
            dev.cmd_write_timestamp2(
                self.cb,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                self.pool.queries,
                first_query,
            );
        }
        self.begun = true;
        Ok(())
    }

    /// The device, for images a pass needs that are made on first use (a capture's image).
    pub fn gpu(&self) -> &Gpu {
        &self.pool.gpu
    }

    /// The frame's part of the staging ring.
    pub fn staging(&mut self) -> StagingSlice<'_> {
        self.pool.staging.slice()
    }

    /// Pages the atlas image has.
    pub fn atlas_layers(&self) -> u32 {
        self.bindings.atlas_layers()
    }

    /// The bytes of the GPU buffer behind table `id`.
    pub fn table_bytes(&self, id: TableId) -> u64 {
        self.bindings.table_bytes(id)
    }

    /// Whether table `id`'s buffer has never been written since the bindings made it: its first
    /// flush writes all of it, then [`FrameEncoder::table_filled`].
    pub fn table_unfilled(&self, id: TableId) -> bool {
        self.bindings.unfilled(id)
    }

    /// Table `id`'s buffer has been written whole.
    pub fn table_filled(&mut self, id: TableId) {
        self.bindings.filled(id);
    }

    /// Size of the GPU buffer behind a table, growing it first if `bytes` no longer fit.
    /// Returns `true` when the buffer was replaced and needs a full copy.
    pub fn ensure_table_bytes(&mut self, id: TableId, bytes: u64) -> GpuResult<bool> {
        let grown = self.bindings.ensure_table_bytes(
            &self.pool.gpu,
            id,
            bytes,
            self.pool.last_submitted,
        )?;
        if grown {
            self.set = self.bindings.prepare(self.pool.last_submitted)?;
        }
        Ok(grown)
    }

    /// The bytes of table `id`'s buffer, to write its changes straight into (render's DR-57): when
    /// the buffer is mapped and no submitted frame can read it — none is in flight, or `fresh`
    /// (the buffer was made for this frame). `None`: stage and copy them instead. Host writes made
    /// before the submission are visible to it (the memory is host-coherent), so the frame needs
    /// neither the copy nor its barriers.
    pub fn table_mapping(&mut self, id: TableId, fresh: bool) -> Option<&mut [u8]> {
        if !fresh && self.pool.in_flight() > 0 {
            return None;
        }
        // SAFETY: no frame that may read this buffer is pending on the GPU: every slot is free
        // (its fence seen), or the buffer was made after the last submission (`fresh`).
        unsafe { self.bindings.table_mapping(id) }
    }

    /// Grows the atlas to `layers` pages; existing pages are copied at the head of this frame.
    pub fn grow_atlas(&mut self, layers: u32) -> GpuResult<()> {
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("atlas growth inside a pass"));
        }
        self.bindings
            .grow_atlas(&self.pool.gpu, layers, self.pool.last_submitted)?;
        self.set = self.bindings.prepare(self.pool.last_submitted)?;
        self.atlas_prepared = false;
        self.prepare_atlas()
    }

    fn barrier_image(
        &self,
        image: vk::Image,
        old: vk::ImageLayout,
        new: vk::ImageLayout,
        src: (vk::PipelineStageFlags2, vk::AccessFlags2),
        dst: (vk::PipelineStageFlags2, vk::AccessFlags2),
    ) {
        let b = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src.0)
            .src_access_mask(src.1)
            .dst_stage_mask(dst.0)
            .dst_access_mask(dst.1)
            .old_layout(old)
            .new_layout(new)
            .image(image)
            .subresource_range(COLOR_RANGE)];
        // SAFETY: recording into this frame's command buffer, which only this thread touches;
        // `image` is alive for the frame (its owner retires it past this frame's completion).
        unsafe {
            self.dev().cmd_pipeline_barrier2(
                self.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            )
        };
    }

    /// A fresh atlas image is cleared (and, after growth, receives the old pages) before
    /// anything can sample it.
    fn prepare_atlas(&mut self) -> GpuResult<()> {
        if self.atlas_prepared || !self.bindings.atlas_fresh {
            self.atlas_prepared = true;
            return Ok(());
        }
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let image = self.bindings.atlas_image();
        self.barrier_image(
            image,
            L::UNDEFINED,
            L::TRANSFER_DST_OPTIMAL,
            (S::NONE, A::NONE),
            (S::CLEAR | S::COPY, A::TRANSFER_WRITE),
        );
        let clear = vk::ClearColorValue { float32: [0.0; 4] };
        // SAFETY: the image is in TRANSFER_DST_OPTIMAL (barrier above) and has TRANSFER_DST usage.
        unsafe {
            self.dev().cmd_clear_color_image(
                self.cb,
                image,
                L::TRANSFER_DST_OPTIMAL,
                &clear,
                &[COLOR_RANGE],
            )
        };
        if let Some((old, layers)) = self.bindings.atlas_copy_from {
            self.barrier_image(
                old,
                L::SHADER_READ_ONLY_OPTIMAL,
                L::TRANSFER_SRC_OPTIMAL,
                (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
                (S::COPY, A::TRANSFER_READ),
            );
            let sub = vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: layers,
            };
            let size = super::bindings::ATLAS_SIZE;
            let region = [vk::ImageCopy::default()
                .src_subresource(sub)
                .dst_subresource(sub)
                .extent(vk::Extent3D {
                    width: size,
                    height: size,
                    depth: 1,
                })];
            // SAFETY: both images are in the layouts named; the old image has `layers` layers
            // and the new one at least as many; both are ATLAS_SIZE square.
            unsafe {
                self.dev().cmd_copy_image(
                    self.cb,
                    old,
                    L::TRANSFER_SRC_OPTIMAL,
                    image,
                    L::TRANSFER_DST_OPTIMAL,
                    &region,
                )
            };
        }
        self.barrier_image(
            image,
            L::TRANSFER_DST_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (S::CLEAR | S::COPY, A::TRANSFER_WRITE),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        self.atlas_prepared = true;
        Ok(())
    }

    /// The empty texture (index 0 of the texture array, and every unused element) is cleared and
    /// made readable before the first frame binds it.
    fn prepare_textures(&mut self) -> GpuResult<()> {
        if !self.bindings.textures.empty_fresh {
            return Ok(());
        }
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let image = self.bindings.textures.empty_image();
        self.barrier_image(
            image,
            L::UNDEFINED,
            L::TRANSFER_DST_OPTIMAL,
            (S::NONE, A::NONE),
            (S::CLEAR, A::TRANSFER_WRITE),
        );
        let clear = vk::ClearColorValue { float32: [0.0; 4] };
        // SAFETY: the image is in TRANSFER_DST_OPTIMAL (barrier above) and has TRANSFER_DST usage.
        unsafe {
            self.dev().cmd_clear_color_image(
                self.cb,
                image,
                L::TRANSFER_DST_OPTIMAL,
                &clear,
                &[COLOR_RANGE],
            )
        };
        self.barrier_image(
            image,
            L::TRANSFER_DST_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (S::CLEAR, A::TRANSFER_WRITE),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        self.bindings.textures.empty_fresh = false;
        Ok(())
    }

    /// Copies rectangles of `src` into the owned texture `tex` (a shared-memory window, an
    /// image). `src` must stay alive and unwritten until this frame has completed. The first
    /// copy into a texture must cover all of it. Before the pass only.
    pub fn upload_texture(
        &mut self,
        tex: u32,
        src: &super::textures::UploadBuffer,
        copies: &[TexCopy],
    ) -> GpuResult<()> {
        if copies.is_empty() {
            return Ok(());
        }
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("texture upload inside a pass"));
        }
        let Some((image, kind, initialised)) = self.bindings.textures.image(tex) else {
            return Err(GpuError::Missing(format!("texture {tex}")));
        };
        if kind != super::textures::TexKind::Owned {
            return Err(GpuError::Missing("an owned texture to copy into".into()));
        }
        self.ensure_begun()?;
        let size = self.bindings.textures.size(tex).unwrap_or([0, 0]);
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let old = if initialised {
            L::SHADER_READ_ONLY_OPTIMAL
        } else {
            L::UNDEFINED
        };
        self.barrier_image(
            image,
            old,
            L::TRANSFER_DST_OPTIMAL,
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
            (S::COPY, A::TRANSFER_WRITE),
        );
        for chunk in copies.chunks(16) {
            let mut regions = [vk::BufferImageCopy::default(); 16];
            for (dst, c) in regions.iter_mut().zip(chunk) {
                if c.x + c.w > size[0]
                    || c.y + c.h > size[1]
                    || (c.src + (c.row_texels as u64 * (c.h.max(1) as u64 - 1) + c.w as u64) * 4)
                        > src.len() as u64
                {
                    return Err(GpuError::Exhausted(
                        "texture copy outside its image or buffer",
                    ));
                }
                *dst = vk::BufferImageCopy::default()
                    .buffer_offset(c.src)
                    .buffer_row_length(c.row_texels)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D {
                        x: c.x as i32,
                        y: c.y as i32,
                        z: 0,
                    })
                    .image_extent(vk::Extent3D {
                        width: c.w,
                        height: c.h,
                        depth: 1,
                    });
            }
            // SAFETY: the image is in TRANSFER_DST_OPTIMAL; every region was checked against the
            // image and the buffer; the caller keeps `src` alive past this frame.
            unsafe {
                self.dev().cmd_copy_buffer_to_image(
                    self.cb,
                    src.handle(),
                    image,
                    L::TRANSFER_DST_OPTIMAL,
                    &regions[..chunk.len()],
                )
            };
        }
        self.barrier_image(
            image,
            L::TRANSFER_DST_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (S::COPY, A::TRANSFER_WRITE),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        self.bindings.textures.set_initialised(tex);
        Ok(())
    }

    /// Copies bands of one of Content's pictures from its upload buffer (C7 point 3: one-off
    /// uploads paced under the frame's budget). `first`: the picture's first copies, which take it
    /// out of UNDEFINED (every level). `last`: its final copies, after which every level is made
    /// readable; until then nothing samples it, and the copies of later frames continue in
    /// TRANSFER_DST. `src` must stay alive and unwritten until this frame has completed. Before
    /// the pass only.
    pub fn upload_image(
        &mut self,
        tex: u32,
        src: &super::textures::UploadBuffer,
        copies: &[LevelCopy],
        first: bool,
        last: bool,
    ) -> GpuResult<()> {
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("image upload inside a pass"));
        }
        let Some((image, kind, _)) = self.bindings.textures.image(tex) else {
            return Err(GpuError::Missing(format!("texture {tex}")));
        };
        if kind != super::textures::TexKind::Owned {
            return Err(GpuError::Missing("an owned texture to copy into".into()));
        }
        let size = self.bindings.textures.size(tex).unwrap_or([0, 0]);
        let levels = self.bindings.textures.levels(tex).unwrap_or(1);
        for c in copies {
            let [lw, lh] = super::textures::level_size(size[0], size[1], c.level);
            if c.level >= levels
                || c.width != lw
                || c.y + c.rows > lh
                || c.src + c.width as u64 * c.rows as u64 * 4 > src.len() as u64
            {
                return Err(GpuError::Exhausted(
                    "image copy outside its level or buffer",
                ));
            }
        }
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        if first {
            self.barrier_image(
                image,
                L::UNDEFINED,
                L::TRANSFER_DST_OPTIMAL,
                (S::NONE, A::NONE),
                (S::COPY, A::TRANSFER_WRITE),
            );
        }
        for chunk in copies.chunks(16) {
            let mut regions = [vk::BufferImageCopy::default(); 16];
            for (dst, c) in regions.iter_mut().zip(chunk) {
                *dst = vk::BufferImageCopy::default()
                    .buffer_offset(c.src)
                    .buffer_row_length(c.width)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: c.level,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D {
                        x: 0,
                        y: c.y as i32,
                        z: 0,
                    })
                    .image_extent(vk::Extent3D {
                        width: c.width,
                        height: c.rows,
                        depth: 1,
                    });
            }
            // SAFETY: the image is in TRANSFER_DST_OPTIMAL (this frame's barrier above, or an
            // earlier frame's, executed before this one on the one queue); every region was checked
            // against its level and the buffer; the caller keeps `src` alive past this frame.
            unsafe {
                self.dev().cmd_copy_buffer_to_image(
                    self.cb,
                    src.handle(),
                    image,
                    L::TRANSFER_DST_OPTIMAL,
                    &regions[..chunk.len()],
                )
            };
        }
        if last {
            self.barrier_image(
                image,
                L::TRANSFER_DST_OPTIMAL,
                L::SHADER_READ_ONLY_OPTIMAL,
                (S::COPY, A::TRANSFER_WRITE),
                (
                    S::VERTEX_SHADER | S::FRAGMENT_SHADER,
                    A::SHADER_SAMPLED_READ,
                ),
            );
            self.bindings.textures.set_initialised(tex);
        }
        Ok(())
    }

    /// Takes the program buffers this frame samples from their producers: a queue family
    /// ownership transfer from the foreign family, into a readable layout. Before the pass.
    pub fn acquire_foreign(&mut self, texs: &[u32]) -> GpuResult<()> {
        let family = self.pool.shared.queue_family;
        let mut barriers: Vec<vk::ImageMemoryBarrier2> = Vec::with_capacity(texs.len());
        for &t in texs {
            let Some((image, super::textures::TexKind::Foreign, initialised)) =
                self.bindings.textures.image(t)
            else {
                continue;
            };
            let old = if initialised {
                vk::ImageLayout::GENERAL
            } else {
                vk::ImageLayout::PREINITIALIZED
            };
            barriers.push(
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::NONE)
                    .src_access_mask(vk::AccessFlags2::NONE)
                    .dst_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                    .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                    .old_layout(old)
                    .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                    .dst_queue_family_index(family)
                    .image(image)
                    .subresource_range(COLOR_RANGE),
            );
            self.bindings.textures.set_initialised(t);
        }
        if barriers.is_empty() {
            return Ok(());
        }
        self.ensure_begun()?;
        // SAFETY: recording into this frame's command buffer; the images are alive past this
        // frame (dropped textures are retired), and their producers committed them and do not
        // write them until released.
        unsafe {
            self.dev().cmd_pipeline_barrier2(
                self.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&barriers),
            )
        };
        Ok(())
    }

    /// Gives the program buffers back to their producers after the pass.
    pub fn release_foreign(&mut self, texs: &[u32]) -> GpuResult<()> {
        let family = self.pool.shared.queue_family;
        let mut barriers: Vec<vk::ImageMemoryBarrier2> = Vec::with_capacity(texs.len());
        for &t in texs {
            let Some((image, super::textures::TexKind::Foreign, _)) =
                self.bindings.textures.image(t)
            else {
                continue;
            };
            barriers.push(
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                    .src_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                    .dst_stage_mask(vk::PipelineStageFlags2::NONE)
                    .dst_access_mask(vk::AccessFlags2::NONE)
                    .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(family)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                    .image(image)
                    .subresource_range(COLOR_RANGE),
            );
        }
        if barriers.is_empty() {
            return Ok(());
        }
        self.ensure_begun()?;
        // SAFETY: as for `acquire_foreign`; each image was acquired earlier in this frame.
        unsafe {
            self.dev().cmd_pipeline_barrier2(
                self.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&barriers),
            )
        };
        Ok(())
    }

    /// Staged update of one mutable table (invariant G3). Before the pass only.
    pub fn copy_table(&mut self, id: TableId, regions: &[CopyRegion]) -> GpuResult<()> {
        if regions.is_empty() {
            return Ok(());
        }
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("table copy inside a pass"));
        }
        self.ensure_begun()?;
        let table_bytes = self.bindings.table_bytes(id);
        let mut vk_regions = [vk::BufferCopy::default(); crate::scene::table::MAX_DIRTY_RANGES];
        if regions.len() > vk_regions.len() {
            return Err(GpuError::Exhausted("copy regions per table"));
        }
        for (dst, r) in vk_regions.iter_mut().zip(regions) {
            if r.dst + r.len as u64 > table_bytes {
                return Err(GpuError::Exhausted("table copy past the end of its buffer"));
            }
            *dst = vk::BufferCopy {
                src_offset: r.src as u64,
                dst_offset: r.dst,
                size: r.len as u64,
            };
        }
        if !self.copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::VERTEX_SHADER)
                .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_READ)
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
            // SAFETY: recording into this frame's command buffer.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.copies_pending = true;
        }
        // SAFETY: source ranges were allocated from the staging ring by this frame and lie
        // inside it; destination ranges were checked against the table buffer's size above.
        unsafe {
            self.dev().cmd_copy_buffer(
                self.cb,
                self.pool.staging.buffer.handle,
                self.bindings.table_buffer(id),
                &vk_regions[..regions.len()],
            )
        };
        Ok(())
    }

    /// Copies glyph images from staging into atlas pages. Before the pass only.
    pub fn upload_atlas(&mut self, uploads: &[AtlasUpload]) -> GpuResult<()> {
        if uploads.is_empty() {
            return Ok(());
        }
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("atlas upload inside a pass"));
        }
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let image = self.bindings.atlas_image();
        let layers = self.bindings.atlas_layers();
        let size = super::bindings::ATLAS_SIZE;
        self.barrier_image(
            image,
            L::SHADER_READ_ONLY_OPTIMAL,
            L::TRANSFER_DST_OPTIMAL,
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
            (S::COPY, A::TRANSFER_WRITE),
        );
        for chunk in uploads.chunks(64) {
            let mut regions = [vk::BufferImageCopy::default(); 64];
            for (dst, u) in regions.iter_mut().zip(chunk) {
                if u.page >= layers || u.x + u.w > size || u.y + u.h > size {
                    return Err(GpuError::Exhausted("atlas upload outside its page"));
                }
                *dst = vk::BufferImageCopy::default()
                    .buffer_offset(u.src as u64)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: u.page,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D {
                        x: u.x as i32,
                        y: u.y as i32,
                        z: 0,
                    })
                    .image_extent(vk::Extent3D {
                        width: u.w,
                        height: u.h,
                        depth: 1,
                    });
            }
            // SAFETY: the image is in TRANSFER_DST_OPTIMAL; every region was checked to lie in
            // an existing page; the staging ranges belong to this frame.
            unsafe {
                self.dev().cmd_copy_buffer_to_image(
                    self.cb,
                    self.pool.staging.buffer.handle,
                    image,
                    L::TRANSFER_DST_OPTIMAL,
                    &regions[..chunk.len()],
                )
            };
        }
        self.barrier_image(
            image,
            L::TRANSFER_DST_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (S::COPY, A::TRANSFER_WRITE),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        Ok(())
    }

    /// Begins the output pass on `target`.
    pub fn begin_pass(&mut self, target: &TargetImage, load: LoadKind) -> GpuResult<()> {
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("nested pass"));
        }
        let Some(fmt) = self.pipelines.for_format(target.format) else {
            return Err(GpuError::Missing(format!(
                "pipelines for {:?}",
                target.format
            )));
        };
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::PipelineStageFlags2 as S;
        if self.copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(S::COPY)
                .src_access_mask(A::TRANSFER_WRITE)
                .dst_stage_mask(S::VERTEX_SHADER)
                .dst_access_mask(A::SHADER_STORAGE_READ)];
            // SAFETY: recording into this frame's command buffer.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.copies_pending = false;
        }
        let first_query = self.query_block * QUERIES_PER_FRAME;
        // SAFETY: recording into this frame's command buffer; the query is this frame's.
        unsafe {
            self.dev().cmd_write_timestamp2(
                self.cb,
                S::ALL_COMMANDS,
                self.pool.queries,
                first_query + 1,
            )
        };

        let keep = load == LoadKind::Load && target.age > 0;
        let old = if keep {
            target.rest_layout
        } else {
            vk::ImageLayout::UNDEFINED
        };
        if target.foreign {
            let family = self.pool.shared.queue_family;
            let b = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(S::NONE)
                .src_access_mask(A::NONE)
                .dst_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ)
                .old_layout(old)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .dst_queue_family_index(family)
                .image(target.image)
                .subresource_range(COLOR_RANGE)];
            // SAFETY: recording into this frame's command buffer; the display does not read the
            // buffer between handing it back and this frame's release.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().image_memory_barriers(&b),
                )
            };
        } else {
            self.barrier_image(
                target.image,
                old,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                (S::COLOR_ATTACHMENT_OUTPUT, A::NONE),
                (
                    S::COLOR_ATTACHMENT_OUTPUT,
                    A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ,
                ),
            );
        }
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(target.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(if keep {
                vk::AttachmentLoadOp::LOAD
            } else {
                vk::AttachmentLoadOp::DONT_CARE
            })
            .store_op(vk::AttachmentStoreOp::STORE)];
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: target.width,
                height: target.height,
            },
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&attachments);
        if self.pool.stats != vk::QueryPool::null() {
            // SAFETY: the query was reset at the head of this command buffer and is not active.
            unsafe {
                self.dev().cmd_begin_query(
                    self.cb,
                    self.pool.stats,
                    self.query_block,
                    vk::QueryControlFlags::empty(),
                )
            };
        }
        // SAFETY: the view belongs to a live image in COLOR_ATTACHMENT_OPTIMAL (barrier above).
        unsafe { self.dev().cmd_begin_rendering(self.cb, &info) };
        self.in_pass = Some(PassState {
            image: target.image,
            rest_layout: target.rest_layout,
            query: self.pool.stats != vk::QueryPool::null(),
            foreign: target.foreign,
        });
        self.fmt = Some(fmt);
        self.bound = vk::Pipeline::null();
        Ok(())
    }

    /// Whether capture passes can be recorded now: their formats' pipelines exist (the late Prep
    /// step makes those that are not the host's, DR-24).
    pub fn capture_pipelines_ready(&self) -> bool {
        self.pipelines.capture_ready()
    }

    /// Begins a capture pass into `cap` (C7 point 5), cleared to `clear` (premultiplied). A
    /// client's dmabuf is taken from the foreign queue family, its old contents discarded. After
    /// the output pass and before `release_foreign`, so the program buffers it samples are still
    /// this frame's.
    pub fn begin_capture(
        &mut self,
        cap: &super::capture::CaptureImage,
        clear: [f32; 4],
    ) -> GpuResult<()> {
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("nested pass"));
        }
        let (image, view, format) = cap.handles();
        let Some(fmt) = self.pipelines.for_format(format) else {
            return Err(GpuError::Missing(format!("pipelines for {format:?}")));
        };
        self.ensure_begun()?;
        if self.copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::VERTEX_SHADER)
                .dst_access_mask(vk::AccessFlags2::SHADER_STORAGE_READ)];
            // SAFETY: recording into this frame's command buffer.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.copies_pending = false;
        }
        let foreign = matches!(cap, super::capture::CaptureImage::Dmabuf(_));
        let family = self.pool.shared.queue_family;
        let b = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::NONE)
            .src_access_mask(vk::AccessFlags2::NONE)
            .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .src_queue_family_index(if foreign {
                vk::QUEUE_FAMILY_FOREIGN_EXT
            } else {
                vk::QUEUE_FAMILY_IGNORED
            })
            .dst_queue_family_index(if foreign {
                family
            } else {
                vk::QUEUE_FAMILY_IGNORED
            })
            .image(image)
            .subresource_range(COLOR_RANGE)];
        // SAFETY: recording into this frame's command buffer; the image is alive past this frame
        // (capture targets are retired after their last frame); a client's buffer is not written
        // by its client between its capture request and the capture's completion.
        unsafe {
            self.dev().cmd_pipeline_barrier2(
                self.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            )
        };
        let [w, h] = cap.size();
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue { float32: clear },
            })
            .store_op(vk::AttachmentStoreOp::STORE)];
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: w,
                height: h,
            },
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&attachments);
        // SAFETY: the view belongs to a live image in COLOR_ATTACHMENT_OPTIMAL (barrier above).
        unsafe { self.dev().cmd_begin_rendering(self.cb, &info) };
        self.in_pass = Some(PassState {
            image,
            rest_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            query: false,
            foreign: false,
        });
        self.fmt = Some(fmt);
        self.bound = vk::Pipeline::null();
        Ok(())
    }

    /// Ends a capture pass: a client's dmabuf goes back to the foreign queue family; a
    /// shared-memory capture is copied into its mapped buffer, readable once the frame completes.
    pub fn end_capture(&mut self, cap: &super::capture::CaptureImage) {
        if self.in_pass.take().is_none() {
            return;
        }
        // SAFETY: a capture pass is open on this command buffer.
        unsafe { self.dev().cmd_end_rendering(self.cb) };
        let (image, _, _) = cap.handles();
        let [w, h] = cap.size();
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        match cap.readback() {
            None => {
                let family = self.pool.shared.queue_family;
                let b = [vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
                    .src_access_mask(A::COLOR_ATTACHMENT_WRITE)
                    .dst_stage_mask(S::NONE)
                    .dst_access_mask(A::NONE)
                    .old_layout(L::COLOR_ATTACHMENT_OPTIMAL)
                    .new_layout(L::GENERAL)
                    .src_queue_family_index(family)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                    .image(image)
                    .subresource_range(COLOR_RANGE)];
                // SAFETY: recording into this frame's command buffer; the image was acquired by
                // `begin_capture` in this frame.
                unsafe {
                    self.dev().cmd_pipeline_barrier2(
                        self.cb,
                        &vk::DependencyInfo::default().image_memory_barriers(&b),
                    )
                };
            }
            Some(buffer) => {
                self.barrier_image(
                    image,
                    L::COLOR_ATTACHMENT_OPTIMAL,
                    L::TRANSFER_SRC_OPTIMAL,
                    (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
                    (S::COPY, A::TRANSFER_READ),
                );
                let region = [vk::BufferImageCopy::default()
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .image_extent(vk::Extent3D {
                        width: w,
                        height: h,
                        depth: 1,
                    })];
                let host = [vk::BufferMemoryBarrier2::default()
                    .src_stage_mask(S::COPY)
                    .src_access_mask(A::TRANSFER_WRITE)
                    .dst_stage_mask(S::HOST)
                    .dst_access_mask(A::HOST_READ)
                    .buffer(buffer)
                    .offset(0)
                    .size(vk::WHOLE_SIZE)];
                // SAFETY: the image is in TRANSFER_SRC_OPTIMAL (barrier above) and the buffer holds
                // w × h × 4 bytes (made with the image); the Stage reads it only after this frame
                // has completed and records no other pass into it before then.
                unsafe {
                    self.dev().cmd_copy_image_to_buffer(
                        self.cb,
                        image,
                        L::TRANSFER_SRC_OPTIMAL,
                        buffer,
                        &region,
                    );
                    self.dev().cmd_pipeline_barrier2(
                        self.cb,
                        &vk::DependencyInfo::default().buffer_memory_barriers(&host),
                    );
                }
            }
        }
    }

    /// Begins the backdrop pass of an output (render's DR-111, DR-112): the pass that draws the
    /// output's canvas views small into `target`, before the output pass, with the frame's own
    /// pipelines, set and commands under viewports and scissors scaled down by the caller. `keep`:
    /// the image holds the backdrop a composed frame left (`target.age` above 0) and only the
    /// scissored part is drawn again; else its contents are discarded and it is cleared to `clear`
    /// (premultiplied). Before the output pass and after the frame's copies and uploads, so the
    /// tables and the program buffers the views sample are this frame's.
    ///
    /// Gated (`lince_wire::unvalidated`, path `backdrop-blur`): refused with the gate closed, and
    /// every refusal comes before the first command, so a refused pass leaves the frame as it was.
    pub(crate) fn begin_backdrop(
        &mut self,
        target: &super::backdrop::BackdropTarget,
        keep: bool,
        clear: [f32; 4],
    ) -> GpuResult<()> {
        if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::BACKDROP_BLUR) {
            return Err(GpuError::Missing(
                "the backdrop pass (gated: never validated)".into(),
            ));
        }
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("nested pass"));
        }
        let [w, h] = target.size;
        if w == 0
            || h == 0
            || target.image == vk::Image::null()
            || target.view == vk::ImageView::null()
        {
            return Err(GpuError::Exhausted("an empty backdrop"));
        }
        let Some(fmt) = self.pipelines.for_format(target.format) else {
            return Err(GpuError::Missing(format!(
                "pipelines for {:?}",
                target.format
            )));
        };
        if fmt.prims == vk::Pipeline::null() || fmt.grid == vk::Pipeline::null() {
            return Err(GpuError::Missing(format!(
                "pipelines for {:?} (still being made)",
                target.format
            )));
        }
        let keep = keep && target.age > 0;
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        if self.copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(S::COPY)
                .src_access_mask(A::TRANSFER_WRITE)
                .dst_stage_mask(S::VERTEX_SHADER)
                .dst_access_mask(A::SHADER_STORAGE_READ)];
            // SAFETY: recording into this frame's command buffer.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.copies_pending = false;
        }
        let (old, src) = if keep {
            (
                L::SHADER_READ_ONLY_OPTIMAL,
                (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
            )
        } else {
            (L::UNDEFINED, (S::FRAGMENT_SHADER, A::NONE))
        };
        self.barrier_image(
            target.image,
            old,
            L::COLOR_ATTACHMENT_OPTIMAL,
            src,
            (
                S::COLOR_ATTACHMENT_OUTPUT,
                A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ,
            ),
        );
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(target.view)
            .image_layout(L::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(if keep {
                vk::AttachmentLoadOp::LOAD
            } else {
                vk::AttachmentLoadOp::CLEAR
            })
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue { float32: clear },
            })
            .store_op(vk::AttachmentStoreOp::STORE)];
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: w,
                height: h,
            },
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&attachments);
        // SAFETY: the view belongs to a live image in COLOR_ATTACHMENT_OPTIMAL (barrier above), made
        // with COLOR_ATTACHMENT usage in `target.format`, `w × h` texels; its owner keeps it alive
        // past this frame (`Backdrops`: retired past the last frame that names it).
        unsafe { self.dev().cmd_begin_rendering(self.cb, &info) };
        self.in_pass = Some(PassState {
            image: target.image,
            rest_layout: L::SHADER_READ_ONLY_OPTIMAL,
            query: false,
            foreign: false,
        });
        self.fmt = Some(fmt);
        self.bound = vk::Pipeline::null();
        Ok(())
    }

    /// Ends the backdrop pass on `target`: the image is left readable by the blits of the output
    /// pass (`SHADER_READ_ONLY_OPTIMAL`), and its owner is told a pass drew into it. Nothing when
    /// the open pass is not that image's.
    pub(crate) fn end_backdrop(&mut self, target: &super::backdrop::BackdropTarget) {
        if !self
            .in_pass
            .as_ref()
            .is_some_and(|p| p.image == target.image)
        {
            return;
        }
        self.in_pass = None;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        // SAFETY: the backdrop pass is open on this command buffer (`begin_backdrop`).
        unsafe { self.dev().cmd_end_rendering(self.cb) };
        self.barrier_image(
            target.image,
            L::COLOR_ATTACHMENT_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        self.bound = vk::Pipeline::null();
        self.bindings.backdrops.drawn(target);
    }

    /// Nothing of the output changed since the backdrop in `target` was drawn: it stays as current
    /// as it was, with no pass recorded.
    pub(crate) fn backdrop_kept(&mut self, target: &super::backdrop::BackdropTarget) {
        if target.age > 0 {
            self.bindings.backdrops.drawn(target);
        }
    }

    /// The backdrop pass of `target`'s output could not be recorded: its rows are drawn without
    /// their backdrop in this frame and count as new in the next.
    pub(crate) fn backdrop_failed(&mut self, target: &super::backdrop::BackdropTarget) {
        self.bindings.backdrops.forget_rows(target.output);
    }

    /// Staged copies into one of the world's buffers (its tables, its mesh arenas): `regions`
    /// address this frame's staging slice. Before any pass (G3).
    pub fn copy_into(&mut self, dst: &super::Buffer, regions: &[CopyRegion]) -> GpuResult<()> {
        if regions.is_empty() {
            return Ok(());
        }
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("world copy inside a pass"));
        }
        self.ensure_begun()?;
        if !self.world_copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(
                    vk::PipelineStageFlags2::VERTEX_SHADER
                        | vk::PipelineStageFlags2::FRAGMENT_SHADER
                        | vk::PipelineStageFlags2::INDEX_INPUT,
                )
                .src_access_mask(
                    vk::AccessFlags2::SHADER_STORAGE_READ | vk::AccessFlags2::INDEX_READ,
                )
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
            // SAFETY: recording into this frame's command buffer.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.world_copies_pending = true;
        }
        let mut vk_regions = Vec::with_capacity(regions.len());
        for r in regions {
            if r.dst + r.len as u64 > dst.size() {
                return Err(GpuError::Exhausted("world copy past the end of its buffer"));
            }
            vk_regions.push(vk::BufferCopy {
                src_offset: r.src as u64,
                dst_offset: r.dst,
                size: r.len as u64,
            });
        }
        // SAFETY: the sources lie in this frame's staging slice; the destinations were checked
        // against the buffer.
        unsafe {
            self.dev().cmd_copy_buffer(
                self.cb,
                self.pool.staging.buffer.handle,
                dst.handle,
                &vk_regions,
            )
        };
        Ok(())
    }

    fn depth_barrier(
        &self,
        image: vk::Image,
        layers: u32,
        old: vk::ImageLayout,
        new: vk::ImageLayout,
        src: (vk::PipelineStageFlags2, vk::AccessFlags2),
        dst: (vk::PipelineStageFlags2, vk::AccessFlags2),
    ) {
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::DEPTH,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: layers,
        };
        let b = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src.0)
            .src_access_mask(src.1)
            .dst_stage_mask(dst.0)
            .dst_access_mask(dst.1)
            .old_layout(old)
            .new_layout(new)
            .image(image)
            .subresource_range(range)];
        // SAFETY: recording into this frame's command buffer; the image lives past this frame.
        unsafe {
            self.dev().cmd_pipeline_barrier2(
                self.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            )
        };
    }

    /// The opaque pass of a spatial view's world layer (C9.2 OPAQUE): every opaque draw of the
    /// world list (`count` indexed indirect commands at `cmds_off` in staging), then the ground,
    /// into the layer's colour and depth over `extent` (its sub-rectangle at scale `s`). The view
    /// block is at `view_off` in staging. Afterwards both images are readable by the output pass.
    #[allow(clippy::too_many_arguments, reason = "the parts of one world pass")]
    pub fn world_pass(
        &mut self,
        wb: &mut super::world::WorldBuffers,
        layer: &mut super::world::WorldLayerGpu,
        view_off: u32,
        cmds_off: u32,
        count: u32,
        extent: [u32; 2],
    ) -> GpuResult<()> {
        self.world_pass_with_overlay(
            wb,
            layer,
            view_off,
            cmds_off,
            count,
            count,
            false,
            extent,
            super::world::OpaquePass::World,
        )
    }

    /// Draw the translucent suffix after the opaque geometry and ground.
    #[allow(clippy::too_many_arguments, reason = "the parts of one world pass")]
    pub(crate) fn world_pass_with_overlay(
        &mut self,
        wb: &mut super::world::WorldBuffers,
        layer: &mut super::world::WorldLayerGpu,
        view_off: u32,
        cmds_off: u32,
        count: u32,
        opaque_count: u32,
        short_indices: bool,
        extent: [u32; 2],
        pass: super::world::OpaquePass,
    ) -> GpuResult<()> {
        use super::world::OpaquePass;
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("world pass inside a pass"));
        }
        if self.pipelines.world.is_none() {
            return Err(GpuError::Missing(
                "the world pipelines (still being made)".into(),
            ));
        }
        self.ensure_begun()?;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        if self.world_copies_pending || self.copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(S::COPY)
                .src_access_mask(A::TRANSFER_WRITE)
                .dst_stage_mask(S::VERTEX_SHADER | S::FRAGMENT_SHADER | S::INDEX_INPUT)
                .dst_access_mask(A::SHADER_STORAGE_READ | A::INDEX_READ)];
            // SAFETY: recording into this frame's command buffer.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.world_copies_pending = false;
        }
        let layers = lince_world::gpu::MAX_SHADOWS as u32;
        if !wb.shadows_ready {
            self.depth_barrier(
                wb.shadow_image,
                layers,
                L::UNDEFINED,
                L::TRANSFER_DST_OPTIMAL,
                (S::NONE, A::NONE),
                (S::CLEAR, A::TRANSFER_WRITE),
            );
            let range = [vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::DEPTH,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: layers,
            }];
            // SAFETY: the image is in TRANSFER_DST_OPTIMAL (barrier above) and has TRANSFER_DST usage.
            unsafe {
                self.dev().cmd_clear_depth_stencil_image(
                    self.cb,
                    wb.shadow_image,
                    L::TRANSFER_DST_OPTIMAL,
                    &vk::ClearDepthStencilValue {
                        depth: 0.0,
                        stencil: 0,
                    },
                    &range,
                )
            };
            self.depth_barrier(
                wb.shadow_image,
                layers,
                L::TRANSFER_DST_OPTIMAL,
                L::SHADER_READ_ONLY_OPTIMAL,
                (S::CLEAR, A::TRANSFER_WRITE),
                (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
            );
            wb.shadows_ready = true;
        }
        self.barrier_image(
            layer.colour_image(),
            L::UNDEFINED,
            L::COLOR_ATTACHMENT_OPTIMAL,
            (S::FRAGMENT_SHADER, A::NONE),
            (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
        );
        self.depth_barrier(
            layer.depth_image(),
            1,
            L::UNDEFINED,
            L::DEPTH_ATTACHMENT_OPTIMAL,
            (S::FRAGMENT_SHADER, A::NONE),
            (
                S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
                A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_READ,
            ),
        );
        let sky = super::world::SKY;
        let colour = [vk::RenderingAttachmentInfo::default()
            .image_view(layer.colour_attach())
            .image_layout(L::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue { float32: sky },
            })
            .store_op(vk::AttachmentStoreOp::STORE)];
        let depth = vk::RenderingAttachmentInfo::default()
            .image_view(layer.depth_attach())
            .image_layout(L::DEPTH_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .clear_value(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 0.0,
                    stencil: 0,
                },
            })
            .store_op(vk::AttachmentStoreOp::STORE);
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: extent[0].max(1),
                height: extent[1].max(1),
            },
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&colour)
            .depth_attachment(&depth);
        let Some(world) = self.pipelines.world.as_ref() else {
            return Err(GpuError::Missing(
                "the world pipelines (still being made)".into(),
            ));
        };
        let vp = [vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: area.extent.width as f32,
            height: area.extent.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        }];
        let stride = size_of::<lince_world::gpu::DrawIndexed>() as u32;
        // SAFETY: the views belong to live images in the layouts named (barriers above); the
        // pipelines were made for these formats; the set names live buffers and images; the
        // commands and the view block lie in this frame's staging slice.
        unsafe {
            let dev = &self.pool.shared.device;
            dev.cmd_begin_rendering(self.cb, &info);
            dev.cmd_set_viewport(self.cb, 0, &vp);
            dev.cmd_set_scissor(self.cb, 0, &[area]);
            let opaque = match pass {
                OpaquePass::World => world.opaque,
                OpaquePass::Scale => world.scale_opaque,
                OpaquePass::Atoms => world.atoms,
            };
            dev.cmd_bind_pipeline(self.cb, vk::PipelineBindPoint::GRAPHICS, opaque);
            dev.cmd_bind_descriptor_sets(
                self.cb,
                vk::PipelineBindPoint::GRAPHICS,
                world.layout,
                0,
                &[wb.set],
                &[view_off],
            );
            dev.cmd_bind_index_buffer(
                self.cb,
                wb.indices.handle,
                0,
                if short_indices {
                    vk::IndexType::UINT16
                } else {
                    vk::IndexType::UINT32
                },
            );
            let mut done = 0;
            while done < opaque_count {
                let n = (opaque_count - done)
                    .min(self.pool.max_draw_count)
                    .min(MULTI_DRAW_RUN);
                dev.cmd_draw_indexed_indirect(
                    self.cb,
                    self.pool.staging.buffer.handle,
                    cmds_off as u64 + done as u64 * stride as u64,
                    n,
                    stride,
                );
                done += n;
            }
            if matches!(pass, OpaquePass::World) {
                dev.cmd_bind_pipeline(self.cb, vk::PipelineBindPoint::GRAPHICS, world.ground);
                dev.cmd_draw(self.cb, 6, 1, 0, 0);
            }
            if done < count {
                dev.cmd_bind_pipeline(self.cb, vk::PipelineBindPoint::GRAPHICS, world.translucent);
                while done < count {
                    let n = (count - done)
                        .min(self.pool.max_draw_count)
                        .min(MULTI_DRAW_RUN);
                    dev.cmd_draw_indexed_indirect(
                        self.cb,
                        self.pool.staging.buffer.handle,
                        cmds_off as u64 + done as u64 * stride as u64,
                        n,
                        stride,
                    );
                    done += n;
                }
            }
            dev.cmd_end_rendering(self.cb);
        }
        self.barrier_image(
            layer.colour_image(),
            L::COLOR_ATTACHMENT_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        self.depth_barrier(
            layer.depth_image(),
            1,
            L::DEPTH_ATTACHMENT_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
            (
                S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
                A::DEPTH_STENCIL_ATTACHMENT_WRITE,
            ),
            (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        );
        layer.ready = true;
        self.bound = vk::Pipeline::null();
        Ok(())
    }

    /// The recorder of the world passes `gpu/world.rs` records (the 3D workstream's: shadow maps,
    /// the splats' `over` pass, flat splat tiles): outside any pass, with this frame's staged
    /// copies already visible to the vertex, fragment and index stages. `Missing` until the late
    /// Prep step has made the world pipelines (DR-24).
    pub(crate) fn world_recorder(&mut self) -> GpuResult<WorldRecorder<'_>> {
        if self.in_pass.is_some() {
            return Err(GpuError::Exhausted("world pass inside a pass"));
        }
        if self.pipelines.world.is_none() {
            return Err(GpuError::Missing(
                "the world pipelines (still being made)".into(),
            ));
        }
        self.ensure_begun()?;
        let Some(pipelines) = self.pipelines.world.as_ref() else {
            return Err(GpuError::Missing(
                "the world pipelines (still being made)".into(),
            ));
        };
        if self.world_copies_pending || self.copies_pending {
            let b = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(
                    vk::PipelineStageFlags2::VERTEX_SHADER
                        | vk::PipelineStageFlags2::FRAGMENT_SHADER
                        | vk::PipelineStageFlags2::INDEX_INPUT,
                )
                .dst_access_mask(
                    vk::AccessFlags2::SHADER_STORAGE_READ | vk::AccessFlags2::INDEX_READ,
                )];
            // SAFETY: recording into this frame's command buffer, outside any pass.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().memory_barriers(&b),
                )
            };
            self.world_copies_pending = false;
        }
        self.bound = vk::Pipeline::null();
        Ok(WorldRecorder {
            dev: &self.pool.shared.device,
            cb: self.cb,
            staging: self.pool.staging.buffer.handle,
            max_draws: self.pool.max_draw_count.min(MULTI_DRAW_RUN),
            pipelines,
        })
    }

    /// WorldBlit or OverBlit (C9.2): texture `tex` over the view's device rectangle `viewport`,
    /// read from its sub-rectangle `[0, uv_max]`, premultiplied over. Inside the output pass, with
    /// the view's scene set bound (`set_view`).
    pub fn blit(&mut self, tex: u32, viewport: IRect, uv_max: [f32; 2]) {
        let (Some(_), Some(fmt)) = (&self.in_pass, self.fmt) else {
            return;
        };
        if fmt.blit == vk::Pipeline::null() {
            return;
        }
        self.bind(fmt.blit);
        let params = BlitParams {
            tex,
            viewport: [
                viewport.x0 as f32,
                viewport.y0 as f32,
                viewport.width() as f32,
                viewport.height() as f32,
            ],
            uv_max,
            ..Default::default()
        };
        // SAFETY: recording inside the pass with the blit pipeline bound; the push-constant range
        // (64 bytes, fragment) covers `BlitParams`.
        unsafe {
            self.dev().cmd_push_constants(
                self.cb,
                self.pipelines.layout,
                vk::ShaderStageFlags::FRAGMENT,
                0,
                bytemuck::bytes_of(&params),
            );
            self.dev().cmd_draw(self.cb, 3, 1, 0, 0);
        }
    }

    /// As [`FrameEncoder::draw_prims`], through the spatial ubershader (faces in 3D, C9.2).
    pub fn draw_prims_spatial(&mut self, offset: u32, count: u32) {
        let (Some(_), Some(fmt)) = (&self.in_pass, self.fmt) else {
            return;
        };
        if count == 0 || fmt.spatial == vk::Pipeline::null() {
            return;
        }
        self.bind(fmt.spatial);
        let stride = size_of::<DrawCmd>() as u32;
        let mut done = 0;
        while done < count {
            let n = (count - done)
                .min(self.pool.max_draw_count)
                .min(MULTI_DRAW_RUN);
            // SAFETY: as `draw_prims`, with the spatial pipeline bound.
            unsafe {
                self.dev().cmd_draw_indirect(
                    self.cb,
                    self.pool.staging.buffer.handle,
                    offset as u64 + done as u64 * stride as u64,
                    n,
                    stride,
                )
            };
            done += n;
        }
    }

    /// Selects the view whose uniform is at `view_offset` in staging and whose device
    /// rectangle on the target is `viewport`.
    pub fn set_view(&mut self, view_offset: u32, viewport: IRect) {
        if self.in_pass.is_none() {
            return;
        }
        let vp = [vk::Viewport {
            x: viewport.x0 as f32,
            y: viewport.y0 as f32,
            width: viewport.width() as f32,
            height: viewport.height() as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        }];
        // SAFETY: recording inside the pass; the set is alive for the frame; the dynamic offset
        // addresses a `ViewGpu` this frame wrote into the staging buffer.
        unsafe {
            self.dev().cmd_set_viewport(self.cb, 0, &vp);
            self.dev().cmd_bind_descriptor_sets(
                self.cb,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.layout,
                0,
                &[self.set],
                &[view_offset],
            );
        }
    }

    /// As [`FrameEncoder::set_view`] for the backdrop pass (render's DR-112), where a view's
    /// rectangle divided by the backdrop's step is not on whole texels: `viewport` is x, y, width
    /// and height in texels. Whether the view was selected: not outside a pass, and not for a
    /// rectangle that is empty, not a number, or past what every device takes as a viewport (4,096
    /// texels a side, its corner within as many of the origin); the caller then draws nothing of
    /// that view.
    pub(crate) fn set_view_scaled(&mut self, view_offset: u32, viewport: [f32; 4]) -> bool {
        let [x, y, w, h] = viewport;
        let fits = viewport.iter().all(|v| v.is_finite())
            && w > 0.0
            && h > 0.0
            && w <= 4096.0
            && h <= 4096.0
            && x.abs() <= 4095.0
            && y.abs() <= 4095.0;
        if self.in_pass.is_none() || !fits {
            return false;
        }
        let vp = [vk::Viewport {
            x,
            y,
            width: w,
            height: h,
            min_depth: 0.0,
            max_depth: 1.0,
        }];
        // SAFETY: recording inside the pass; the viewport is inside the limits every Vulkan device
        // has (checked above); the set is alive for the frame; the dynamic offset addresses a
        // `ViewGpu` this frame wrote into the staging buffer.
        unsafe {
            self.dev().cmd_set_viewport(self.cb, 0, &vp);
            self.dev().cmd_bind_descriptor_sets(
                self.cb,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.layout,
                0,
                &[self.set],
                &[view_offset],
            );
        }
        true
    }

    /// Restricts drawing to `rect` (the damage).
    pub fn set_scissor(&mut self, rect: IRect) {
        if self.in_pass.is_none() {
            return;
        }
        let (w, h) = if probe_vertex() {
            (1, 1)
        } else {
            (rect.width() as u32, rect.height() as u32)
        };
        let sc = [vk::Rect2D {
            offset: vk::Offset2D {
                x: rect.x0.max(0),
                y: rect.y0.max(0),
            },
            extent: vk::Extent2D {
                width: w,
                height: h,
            },
        }];
        // SAFETY: recording inside the pass.
        unsafe { self.dev().cmd_set_scissor(self.cb, 0, &sc) };
    }

    fn bind(&mut self, pipeline: vk::Pipeline) {
        if self.bound != pipeline {
            // SAFETY: recording inside the pass; the pipeline was created for this format.
            unsafe {
                self.dev()
                    .cmd_bind_pipeline(self.cb, vk::PipelineBindPoint::GRAPHICS, pipeline)
            };
            self.bound = pipeline;
        }
    }

    /// Draws the procedural background over the current scissor.
    pub fn draw_grid(&mut self, params: &GridParams) {
        let (Some(_), Some(fmt)) = (&self.in_pass, self.fmt) else {
            return;
        };
        self.bind(fmt.grid);
        // SAFETY: recording inside the pass with the grid pipeline bound; the push-constant
        // range matches the pipeline layout.
        unsafe {
            self.dev().cmd_push_constants(
                self.cb,
                self.pipelines.layout,
                vk::ShaderStageFlags::FRAGMENT,
                0,
                bytemuck::bytes_of(params),
            );
            self.dev().cmd_draw(self.cb, 3, 1, 0, 0);
        }
    }

    /// Replays the draw commands `cmds` that this frame wrote at `offset` in staging, each run of
    /// one class (`DrawCmd::class`) through its pipeline: the ubershader, or the one specialised to
    /// the edge stream or the proxy stream once the late step made it (DR-30). Multi-draws of at
    /// most [`MULTI_DRAW_RUN`] commands; the order of the commands is kept.
    pub fn draw_prims_classed(&mut self, offset: u32, cmds: &[DrawCmd]) {
        let (Some(_), Some(fmt)) = (&self.in_pass, self.fmt) else {
            return;
        };
        let stride = size_of::<DrawCmd>() as u32;
        let mut start = 0usize;
        while start < cmds.len() {
            let pipeline = fmt.for_class(cmds[start].class());
            let mut end = start + 1;
            while end < cmds.len() && fmt.for_class(cmds[end].class()) == pipeline {
                end += 1;
            }
            self.bind(pipeline);
            // A cached command buffer reads the next frame's commands from staging.
            // Only embed CPU draw arguments when recording a one-use command buffer.
            if self.fast.is_none() && cmds.len() <= 8 {
                for cmd in &cmds[start..end] {
                    // SAFETY: same active pass, bound pipeline, scene set and DrawCmd
                    // values as the indirect path. The shaders read vertex and instance
                    // indices and do not use a per-draw ID.
                    unsafe {
                        self.dev().cmd_draw(
                            self.cb,
                            cmd.vertex_count,
                            cmd.instance_count,
                            cmd.first_vertex,
                            cmd.first_instance,
                        )
                    };
                }
                start = end;
                continue;
            }
            let mut done = start;
            while done < end {
                let n = (end - done)
                    .min(self.pool.max_draw_count as usize)
                    .min(MULTI_DRAW_RUN as usize);
                // SAFETY: recording inside the pass with an ubershader bound and the scene set bound
                // by `set_view`; the commands lie in this frame's staging range.
                unsafe {
                    self.dev().cmd_draw_indirect(
                        self.cb,
                        self.pool.staging.buffer.handle,
                        offset as u64 + done as u64 * stride as u64,
                        n as u32,
                        stride,
                    )
                };
                done += n;
            }
            start = end;
        }
    }

    /// Replays `count` draw commands that this frame wrote at `offset` in staging, whatever
    /// arena blocks the commands address: multi-draws of at most [`MULTI_DRAW_RUN`] commands.
    pub fn draw_prims(&mut self, offset: u32, count: u32) {
        let (Some(_), Some(fmt)) = (&self.in_pass, self.fmt) else {
            return;
        };
        if count == 0 {
            return;
        }
        self.bind(fmt.prims);
        let stride = size_of::<DrawCmd>() as u32;
        let mut done = 0;
        while done < count {
            let n = (count - done)
                .min(self.pool.max_draw_count)
                .min(MULTI_DRAW_RUN);
            // SAFETY: recording inside the pass with the ubershader bound and the scene set
            // bound by `set_view`; the commands lie in this frame's staging range.
            unsafe {
                self.dev().cmd_draw_indirect(
                    self.cb,
                    self.pool.staging.buffer.handle,
                    offset as u64 + done as u64 * stride as u64,
                    n,
                    stride,
                )
            };
            done += n;
        }
    }

    /// Ends the output pass and returns the target to its rest layout.
    pub fn end_pass(&mut self) {
        let Some(pass) = self.in_pass.take() else {
            return;
        };
        // SAFETY: a pass is open on this command buffer.
        unsafe { self.dev().cmd_end_rendering(self.cb) };
        if pass.query {
            // SAFETY: the query was begun with the pass, outside the rendering instance.
            unsafe {
                self.dev()
                    .cmd_end_query(self.cb, self.pool.stats, self.query_block)
            };
        }
        if pass.foreign {
            use vk::AccessFlags2 as A;
            use vk::PipelineStageFlags2 as S;
            let family = self.pool.shared.queue_family;
            let b = [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(A::COLOR_ATTACHMENT_WRITE)
                .dst_stage_mask(S::NONE)
                .dst_access_mask(A::NONE)
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(pass.rest_layout)
                .src_queue_family_index(family)
                .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .image(pass.image)
                .subresource_range(COLOR_RANGE)];
            // SAFETY: recording into this frame's command buffer; the image was acquired by
            // `begin_pass` in this frame.
            unsafe {
                self.dev().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default().image_memory_barriers(&b),
                )
            };
        } else if pass.rest_layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL {
            use vk::AccessFlags2 as A;
            use vk::PipelineStageFlags2 as S;
            self.barrier_image(
                pass.image,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                pass.rest_layout,
                (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
                (S::NONE, A::NONE),
            );
        }
    }

    /// The single-view fast path (render's DR-58): when this frame has recorded nothing yet and is
    /// `f` alone — one flat view's commands under one scissor, the program buffers they sample
    /// taken and given back around the pass — it is submitted through a command buffer recorded
    /// for an equal frame before, with only this frame's view block and commands written into
    /// that command buffer's fixed staging region; or, the first time, one is recorded for it.
    /// Returns whether the fast path took the frame: then nothing more may be recorded, and
    /// [`FrameEncoder::submit`] submits it. `Ok(false)`: record the frame as usual.
    pub(crate) fn fast(&mut self, f: &FastFrame<'_>) -> GpuResult<bool> {
        if self.begun || self.sealed || f.textures.len() > MAX_FAST_TEXTURES {
            return Ok(false);
        }
        let Some(entries) = fast_entries(f.grid.is_some(), f.cmds.len()) else {
            return Ok(false);
        };
        let Some(fmt) = self.pipelines.for_format(f.target.format) else {
            return Ok(false);
        };
        let Some((runs, run_count)) = fast_runs(f.cmds, &fmt) else {
            return Ok(false);
        };
        let mut textures = [0u32; MAX_FAST_TEXTURES];
        for (slot, &t) in textures.iter_mut().zip(f.textures) {
            if !matches!(
                self.bindings.textures.image(t),
                Some((_, super::textures::TexKind::Foreign, true))
            ) {
                return Ok(false);
            }
            *slot = t;
        }
        let key = FastKey {
            target: f.target.image,
            view: f.target.view,
            format: f.target.format,
            rest_layout: f.target.rest_layout,
            extent: [f.target.width, f.target.height],
            keep: f.load == LoadKind::Load && f.target.age > 0,
            foreign_target: f.target.foreign,
            textures,
            texture_count: f.textures.len() as u8,
            scissor: f.scissor,
            viewport: f.viewport,
            set_generation: self.bindings.generation(),
            targets_gone: self
                .pool
                .shared
                .targets_gone
                .load(std::sync::atomic::Ordering::Relaxed),
            grid: f.grid.map(|g| fast_grid(g, fmt.grid)),
            runs,
            run_count,
        };
        let pool = &mut *self.pool;
        let (entry, replay) = match entries.clone().find(|&i| pool.fast[i].key == Some(key)) {
            Some(e) if pool.fast[e].pending.is_none() => (e, true),
            Some(_) => return Ok(false),
            None => match entries
                .filter(|&i| pool.fast[i].pending.is_none())
                .min_by_key(|&i| pool.fast[i].used)
            {
                Some(i) => (i, false),
                None => return Ok(false),
            },
        };
        let base = fast_base(entry);
        let (view_off, bytes) = pool.staging.fixed(
            base as u32,
            size_of::<crate::scene::types::ViewGpu>() as u32,
        )?;
        bytes.copy_from_slice(bytemuck::bytes_of(f.view));
        let cmd_bytes: &[u8] = bytemuck::cast_slice(f.cmds);
        let (cmds_off, bytes) = pool
            .staging
            .fixed((base + FAST_CMDS_AT) as u32, cmd_bytes.len() as u32)?;
        bytes.copy_from_slice(cmd_bytes);
        self.cb = pool.fast[entry].cb;
        self.query_block = (FRAME_SLOTS + entry) as u32;
        self.fast = Some(FastUse { entry, replay });
        if !replay {
            pool.fast[entry].key = None;
            self.acquire_foreign(f.textures)?;
            self.begin_pass(f.target, f.load)?;
            self.set_scissor(f.scissor);
            self.set_view(view_off, f.viewport);
            if let Some(grid) = f.grid {
                self.draw_grid(grid);
            }
            self.draw_prims_classed(cmds_off, f.cmds);
            self.end_pass();
            self.release_foreign(f.textures)?;
            self.fast_key = Some(key);
        }
        self.sealed = true;
        Ok(true)
    }

    /// Ends recording and submits. On success the frame is in flight.
    pub fn submit(mut self, info: SubmitInfo) -> GpuResult<Submitted> {
        let replay = self.fast.is_some_and(|f| f.replay);
        if !replay {
            if self.fast.is_none() {
                self.ensure_begun()?;
            }
            self.end_pass();
            let first_query = self.query_block * QUERIES_PER_FRAME;
            let dev = &self.pool.shared.device;
            // SAFETY: recording into this frame's command buffer, then ending it.
            unsafe {
                dev.cmd_write_timestamp2(
                    self.cb,
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                    self.pool.queries,
                    first_query + 2,
                );
                dev.end_command_buffer(self.cb).ctx("vkEndCommandBuffer")?;
            }
            self.ended = true;
        }
        let dev = &self.pool.shared.device;
        let slot = &self.pool.slots[self.slot];
        let (fence, semaphore) = (slot.fence, slot.semaphore);
        let timeline = self.pool.watch.as_ref().map(|w| w.timeline());
        let by_eventfd = timeline.is_some() && !info.sync_file;
        let cbs = [vk::CommandBufferSubmitInfo::default().command_buffer(self.cb)];
        let mut signals = [vk::SemaphoreSubmitInfo::default(); 2];
        let mut signal_count = 0;
        if info.signal_present {
            signals[signal_count] = vk::SemaphoreSubmitInfo::default()
                .semaphore(semaphore)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS);
            signal_count += 1;
        }
        if let Some(t) = timeline {
            signals[signal_count] = vk::SemaphoreSubmitInfo::default()
                .semaphore(t)
                .value(self.serial)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS);
            signal_count += 1;
        }
        let waits = [vk::SemaphoreSubmitInfo::default()
            .semaphore(info.wait_acquire.map_or(vk::Semaphore::null(), |w| w.0))
            .stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)];
        let mut submit = vk::SubmitInfo2::default()
            .command_buffer_infos(&cbs)
            .signal_semaphore_infos(&signals[..signal_count]);
        if info.wait_acquire.is_some() {
            submit = submit.wait_semaphore_infos(&waits);
        }
        let req_mhz = self.pool.freq.as_ref().map_or(0, |f| f.requested());
        {
            let queue = self
                .pool
                .shared
                .queue
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            // SAFETY: the queue lock is held; the command buffer is complete; the fence, when one is
            // given, is unsignalled and unused (its slot was free, its last use reset); the binary
            // semaphores are unsignalled (present consumed the previous signal) or signalled by
            // the acquire; the timeline's value is this frame's serial, above every serial
            // submitted before (serials increase, `begin`).
            unsafe {
                dev.queue_submit2(
                    *queue,
                    &[submit],
                    if by_eventfd { vk::Fence::null() } else { fence },
                )
            }
            .ctx("vkQueueSubmit2")?;
        }
        self.submitted = true;
        let staging_bytes = self.pool.staging.frame_bytes();
        self.pool.staging.commit_frame(self.serial);
        self.pool.last_submitted = self.serial;
        let s = &mut self.pool.slots[self.slot];
        s.busy = true;
        s.serial = self.serial;
        s.req_mhz = req_mhz;
        s.query_block = self.query_block;
        s.fast = self.fast.map(|f| f.entry);
        s.reset_due = false;
        if let Some(f) = self.fast
            && let Some(e) = self.pool.fast.get_mut(f.entry)
        {
            e.pending = Some(self.serial);
            e.used = self.serial;
            if f.replay {
                self.pool.fast_replays += 1;
            } else {
                e.key = self.fast_key;
                self.pool.fast_records += 1;
            }
        }
        if self.bindings.atlas_fresh {
            self.bindings.atlas_fresh = false;
            self.bindings.atlas_copy_from = None;
        }

        let fence = match self.pool.watch.as_mut() {
            Some(w) if by_eventfd => {
                if w.arm(self.serial) {
                    FrameFence::Timeline
                } else {
                    w.wait(self.serial);
                    FrameFence::Done
                }
            }
            _ => {
                let get = vk::FenceGetFdInfoKHR::default()
                    .fence(fence)
                    .handle_type(vk::ExternalFenceHandleTypeFlags::SYNC_FD);
                // SAFETY: the fence has a pending signal operation from the submit above, which is
                // what SYNC_FD export requires. Export copies the payload and resets the fence.
                match unsafe { self.pool.shared.fence_fd.get_fence_fd(&get) } {
                    // SAFETY: the driver returned a new file descriptor that this process now owns.
                    Ok(fd) if fd >= 0 => FrameFence::SyncFile(unsafe { OwnedFd::from_raw_fd(fd) }),
                    Ok(_) => FrameFence::Done,
                    Err(_) => {
                        // SAFETY: the fence belongs to this device and has a pending signal.
                        unsafe {
                            let _ =
                                self.pool
                                    .shared
                                    .device
                                    .wait_for_fences(&[fence], true, u64::MAX);
                        }
                        self.pool.slots[self.slot].reset_due = true;
                        FrameFence::Done
                    }
                }
            }
        };
        Ok(Submitted {
            serial: self.serial,
            slot: self.slot,
            fence,
            present_wait: info.signal_present.then_some(PresentWait(semaphore)),
            staging_bytes,
        })
    }
}

impl Drop for FrameEncoder<'_> {
    fn drop(&mut self) {
        if !self.submitted {
            if let Some(pass) = self.in_pass.take() {
                // SAFETY: a pass is open on this command buffer; closing it (and its query, when
                // it has one) keeps the buffer in a valid recording state.
                unsafe {
                    self.pool.shared.device.cmd_end_rendering(self.cb);
                    if pass.query {
                        self.pool.shared.device.cmd_end_query(
                            self.cb,
                            self.pool.stats,
                            self.query_block,
                        );
                    }
                }
            }
            if self.begun && !self.ended {
                // SAFETY: the command buffer is recording (begun, not ended) and no pass or query
                // is open in it.
                unsafe {
                    let _ = self.pool.shared.device.end_command_buffer(self.cb);
                }
            }
            self.pool.staging.abort_frame();
        }
    }
}

/// Whether the vertex-only profiling scissor is on (`LINCE_STAGE_PROBE_VERTEX=1`; read once).
fn probe_vertex() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_PROBE_VERTEX").is_ok_and(|v| v == "1"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::ledger::Owner;
    use crate::gpu::memory::{Buffer, MemoryKind};

    #[test]
    fn recorded_windows_and_dense_views_have_disjoint_aligned_regions() {
        let windows = fast_entries(false, MAX_WINDOW_CMDS).unwrap();
        let dense = fast_entries(true, MAX_DENSE_CMDS).unwrap();
        assert_eq!(windows, 0..16);
        assert_eq!(dense, 16..20);
        assert!(fast_entries(false, 0).is_none());
        assert!(fast_entries(false, MAX_WINDOW_CMDS + 1).is_none());
        assert!(fast_entries(true, MAX_WINDOW_CMDS).is_none());
        assert!(fast_entries(true, MAX_DENSE_CMDS + 1).is_none());
        for i in windows.chain(dense) {
            let n = if i < WINDOW_ENTRIES {
                MAX_WINDOW_CMDS
            } else {
                MAX_DENSE_CMDS
            };
            assert_eq!(fast_base(i) % 256, 0);
            let end = fast_base(i) + FAST_CMDS_AT + n * size_of::<DrawCmd>();
            assert_eq!(end, fast_base(i + 1));
            assert!(end <= super::super::staging::FIXED_BYTES as usize);
        }
    }

    #[test]
    fn replay_keys_distinguish_long_runs_new_pipelines_and_grid_bits() {
        use ash::vk::Handle;
        let prims = vk::Pipeline::from_raw(1);
        let edges = vk::Pipeline::from_raw(2);
        let mut fmt = FormatPipelines {
            format: vk::Format::UNDEFINED,
            prims,
            grid: vk::Pipeline::null(),
            spatial: vk::Pipeline::null(),
            blit: vk::Pipeline::null(),
            edges,
            rects: vk::Pipeline::null(),
        };
        let mut cmds = vec![DrawCmd::quads(1, 0, 1); MAX_DENSE_CMDS];
        cmds[0] = DrawCmd::edges(0, 0, 32_768);
        let key = fast_runs(&cmds, &fmt).unwrap();
        assert_eq!(key.1, 2);
        assert_eq!(key.0[0], (edges, 1));
        assert_eq!(key.0[1], (prims, (MAX_DENSE_CMDS - 1) as u16));
        cmds[1].instance_count = 99;
        assert_eq!(key, fast_runs(&cmds, &fmt).unwrap());
        assert_ne!(key, fast_runs(&cmds[1..], &fmt).unwrap());
        fmt.edges = vk::Pipeline::null();
        assert_ne!(key, fast_runs(&cmds, &fmt).unwrap());
        fmt.edges = edges;
        for i in (2..=MAX_FAST_RUNS).step_by(2) {
            cmds[i] = cmds[0];
        }
        assert!(fast_runs(&cmds, &fmt).is_none());

        let mut grid = GridParams::default();
        let initial = fast_grid(&grid, prims);
        grid.phase[0] = -0.0;
        assert_ne!(initial, fast_grid(&grid, prims));
        grid.phase[0] = 0.0;
        grid.bg[2] = 0.5;
        assert_ne!(initial, fast_grid(&grid, prims));
        assert_ne!(fast_grid(&grid, prims), fast_grid(&grid, edges));
    }

    /// Effect slices (render's DR-80) on a device: each is its own submission in the frames'
    /// sequence, in a frame slot, with its timestamps; answered once; an abandoned one gives its slot
    /// back; a serial not above the last is refused, and so is a slice with every slot taken.
    /// Ignored: it needs a device (lavapipe with validation and GPU-assisted validation, where the
    /// slices are waited for at their submission; then the GPU under the hang watcher, on the
    /// frames' timeline: `--ignored a_slice_is_its_own_submission`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn a_slice_is_its_own_submission_in_the_frames_sequence() {
        let gpu = Gpu::new(super::super::DeviceConfig::default()).expect("a device");
        let mut pool = FramePool::new(&gpu).expect("frames");
        let watched = pool.watch.is_some();
        println!("frames' timeline: {watched}");
        let out = Buffer::with_owner(
            &gpu,
            64 << 10,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::HostRead,
            Owner::Other,
        )
        .expect("buffer");
        let dev = gpu.shared.device.clone();
        fn begin(pool: &mut FramePool, serial: u64) -> GpuResult<SliceEncoder<'_>> {
            pool.begin_slice(serial)
        }
        let wait = |pool: &mut FramePool, serial: u64| {
            let t0 = std::time::Instant::now();
            while watched && pool.timeline_reached() < serial {
                assert!(
                    t0.elapsed() < std::time::Duration::from_secs(10),
                    "slice {serial} completes"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        let enc = begin(&mut pool, 1).expect("slice");
        // SAFETY: recording into the slice's begun command buffer; the buffer is live and
        // TRANSFER_DST, the range whole and a multiple of four.
        unsafe { dev.cmd_fill_buffer(enc.cb(), out.handle, 0, vk::WHOLE_SIZE, 0x5A5A_5A5A) };
        let t = enc.submit().expect("submit");
        assert_eq!((t.serial, pool.last_submitted()), (1, 1));
        assert_eq!(pool.in_flight(), 1, "in a frame slot");
        wait(&mut pool, 1);
        let ns = pool.slice_done(t).expect("done");
        println!("slice GPU time {ns} ns");
        assert!(ns > 0, "the slice's timestamps read back");
        assert!(pool.slice_done(t).is_none(), "answered once");
        assert_eq!(pool.in_flight(), 0, "its slot free");
        let mut back = [0u8; 16];
        out.read_into(0, &mut back).expect("read back");
        assert_eq!(back, [0x5A; 16], "the slice's work done");
        assert!(begin(&mut pool, 1).is_err());
        drop(begin(&mut pool, 2).expect("slice"));
        assert_eq!((pool.in_flight(), pool.last_submitted()), (0, 1));
        let mut enc = begin(&mut pool, 2).expect("slice");
        let _ = enc.staging().push_pod(&[1u32; 64], 64).expect("staging");
        let t = enc.submit().expect("submit");
        wait(&mut pool, 2);
        assert!(pool.slice_done(t).is_some());
        assert_eq!(pool.staging_in_use(), 0, "its staging given back");
        let mut held = Vec::new();
        for serial in 3..3 + FRAME_SLOTS as u64 {
            held.push(
                begin(&mut pool, serial)
                    .expect("slice")
                    .submit()
                    .expect("submit"),
            );
        }
        assert!(matches!(begin(&mut pool, 100), Err(GpuError::Exhausted(_))));
        wait(&mut pool, 2 + FRAME_SLOTS as u64);
        for t in held {
            assert!(pool.slice_done(t).is_some());
        }
        assert_eq!(pool.in_flight(), 0);
    }
}
