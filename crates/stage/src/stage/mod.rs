//! The Stage thread (design: `04c` C1, C4; `02a` §1.1–1.2).
//!
//! The Stage owns the scene, the shell, the frame clocks and every GPU submission. Its loop has
//! one blocking call, `epoll_wait`, over: the wake eventfd of its mailboxes, one timer per
//! output, the host's sources and the fence of every frame in flight. Sources are handled in a
//! fixed order — completed frames, flips, expired latches, input, transactions — and after
//! every source any latch that came due is composed first (deadline first).
//!
//! Invariants (02a §1.1):
//! - I1: no call here waits on a lock held across work, on a file, or on another thread. The
//!   one lock is the queue mutex (uncontended except by the nested host's present thread).
//! - I3: every piece of mutable state here has this thread as its only writer.
//! - I4: no timer is armed for an output that has no damage and no visible continuous source.

/// The Stage's heartbeat begins a unit of work (the watchdog's, `measure` feature); nothing
/// without it.
macro_rules! beat {
    ($stage:expr, $unit:ident) => {
        #[cfg(feature = "measure")]
        $stage
            .heartbeat
            .begin($stage.hb.$unit, crate::time::now_ns());
    };
    ($stage:expr, $unit:ident, $now:expr) => {
        #[cfg(feature = "measure")]
        $stage.heartbeat.begin($stage.hb.$unit, $now);
    };
}

pub mod appearance;
pub mod capture;
pub(crate) mod cards;
pub mod compose;
pub(crate) mod gfx;
pub mod guests;
pub mod images;
pub mod media;
pub mod presentation_meter;
pub mod proto;
pub mod spatial;
pub(crate) mod windows;
pub use cards::kanban::{
    CardGesture as KanbanGesture, CardPoint as KanbanPoint, ColumnArea as KanbanColumnArea,
    Observer as KanbanObserver,
};
pub(crate) mod area_watch;
pub mod displays;
pub mod input;
pub mod overlay;
pub(crate) mod titles;

pub use input::{
    AxisFrame, AxisSource, HitProbe, NO_WINDOW, PadGesture, PointerConstraint, PointerCtl,
    ProgramCursor, ProgramEv, ProgramInput, TouchPhase,
};
pub use windows::SurfaceProbe;

use crate::geom::IRect;
use crate::gpu::bindings::MappedTables;
use crate::gpu::frame::FRAME_SLOTS;
use crate::gpu::{
    ArenaWriter, FramePool, Gpu, GpuError, GpuResult, PipelineSet, SceneBindings, TableWriter,
};
use crate::host::{Host, HostEvent, OutputDesc};
use crate::input::InputClass;
#[cfg(feature = "measure")]
use crate::measure::{FrameRec, InputRec, Ring};
use crate::present::clock::{
    ArmCtx, ClockState, FrameClass, FrameClock, GpuQueue, TimerAction, look_ahead,
};
use crate::present::governor::FlatGovernor;
use crate::present::sampling::PoseSnapshot;
use crate::scene::alloc::{ArenaRange, RangeAlloc};
use crate::scene::chunk::{Chunk, ChunkKind, ItemContent};
use crate::scene::damage::OutputDamage;
use crate::scene::drawlist::{DrawList, owner_world_rect};
use crate::scene::summary::SummaryTails;
use crate::scene::types::{
    ClipGpu, DrawCmd, FontInstGpu, GlyphInfo, InnerGpu, Prim, Style, StyleId, root_flags,
};
use crate::scene::{STAGE_STYLE_SLOTS, Tables};
use crate::shell::placements::{Authority, ContentRef, Pose, Row};
use crate::shell::view::{DemandChange, Lod, View, thresholds};
use crate::shell::{DynState, EdgeRec, Shell};
use crate::sync::{Receiver, Sender, ThreadStats, Wake};
use crate::text::exact::{ExactAtlas, GlyphMeta};
use crate::text::raster::{RasterDone, RasterRequest};
use crate::time::{NS_PER_SEC, Ns, now_ns};
#[cfg(feature = "measure")]
use lince_wire::Heartbeat;
use lince_wire::{ContentGrants, InputSeq, StageEnds};
use proto::{
    ChunkPatch, DynCmd, DynEvent, FreeMsg, ItemId, PropPatch, ShellRequest, StageCtl, Txn, UiEvent,
    ViewProbe,
};
use rustix::event::epoll;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Outputs the shared status has room for.
pub const MAX_OUTPUTS: usize = 4;

/// How placements driven by physics or springs move on screen (C6.4; `04d` §8 item 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GlidePolicy {
    /// The design: sub-pixel smooth motion; the root carries `GLIDE` while it moves.
    #[default]
    Glide,
    /// The alternative to judge by eye: everything moves in whole pixels with exact text.
    Snap,
}

/// Which text path the vertex stage may take (C6). `Auto` is the design; the others force one
/// path for every glyph, to measure the paths against each other (P0's decision rule).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextMode {
    #[default]
    Auto,
    Exact,
    Ladder,
    Curve,
    /// No glyph is drawn: the baseline of the text measurements.
    None,
}

/// Stage settings.
#[derive(Clone, Copy, Debug)]
pub struct StageConfig {
    pub glide: GlidePolicy,
    pub text_mode: TextMode,
    /// Below this fraction of the output, the damage-filtered command subset is used (C4 step 9).
    pub filter_below: f32,
    /// The fallback of `04d` §8 item 5: pack the Summary items of a view into one Stage-owned
    /// stream (one sub-draw instead of one per item), repacked when the list is rebuilt. Off:
    /// the design's default, one command per summary chunk.
    pub pack_summaries: bool,
    /// Measurement only (DR-29): every clock composes back to back (`FrameClock::unpaced`), so
    /// the frame rate is the Stage's headroom. Off in the product.
    pub unpaced: bool,
    /// The glyph atlas's page budget (C6.2: 4 exact and 2 ladder pages of 4 MiB) and whether a full
    /// atlas evicts its least recently used exact set (render's DR-64; off: the rule before, a
    /// glyph with no room stays undrawn). Tests lower the budget.
    pub atlas_pages: u32,
    pub atlas_evict: bool,
}

impl Default for StageConfig {
    fn default() -> Self {
        StageConfig {
            glide: GlidePolicy::Glide,
            text_mode: TextMode::Auto,
            filter_below: 0.25,
            pack_summaries: false,
            unpaced: false,
            atlas_pages: crate::text::exact::EXACT_MAX_PAGES,
            atlas_evict: true,
        }
    }
}

/// The Stage's ends of every ring.
#[derive(Debug)]
pub struct StageLinks {
    /// Wake of the Stage: an eventfd in its epoll set, shared by every mailbox it consumes.
    pub wake: Arc<Wake>,
    pub txn_rx: Receiver<Box<Txn>>,
    pub ui_tx: Sender<UiEvent>,
    pub free_tx: Sender<FreeMsg>,
    /// The newest pose snapshot (an exchange slot); the previous one is given back.
    pub snapshots: lince_wire::SnapshotReader,
    pub dyn_cmd: Sender<DynCmd>,
    pub dyn_evt: Receiver<DynEvent>,
    /// Content's heartbeat, for the watchdog.
    pub content_heartbeat: Arc<lince_wire::Heartbeat>,
    pub raster_tx: Sender<RasterRequest>,
    pub raster_rx: Receiver<RasterDone>,
    pub ctl_rx: Receiver<StageCtl>,
}

impl StageLinks {
    /// The Stage's ends: those of `lince_wire::channels` plus the Stage's own rings (raster
    /// workers, control).
    pub fn new(
        ends: StageEnds,
        raster_tx: Sender<RasterRequest>,
        raster_rx: Receiver<RasterDone>,
        ctl_rx: Receiver<StageCtl>,
    ) -> StageLinks {
        let StageEnds {
            wake,
            txn_rx,
            ui_tx,
            free_tx,
            snapshots,
            dyn_cmd,
            dyn_evt,
            content_heartbeat,
        } = ends;
        StageLinks {
            wake,
            txn_rx,
            ui_tx,
            free_tx,
            snapshots,
            dyn_cmd,
            dyn_evt,
            content_heartbeat,
            raster_tx,
            raster_rx,
            ctl_rx,
        }
    }
}

/// An output image read back on request: tightly packed BGRA8 rows.
#[derive(Clone, Debug)]
pub struct SnapshotImage {
    pub output: usize,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// State readable by the proof's driver while the Stage runs.
#[derive(Debug, Default)]
pub struct StageStatus {
    /// Frames submitted, per output.
    pub frames: [AtomicU64; MAX_OUTPUTS],
    /// Flips received, per output.
    pub flips: [AtomicU64; MAX_OUTPUTS],
    /// Frames the host reported on screen, per output.
    pub shown: [AtomicU64; MAX_OUTPUTS],
    /// Clock idle, per output.
    pub idle: [AtomicBool; MAX_OUTPUTS],
    /// GPU submissions in total.
    pub submissions: AtomicU64,
    pub txns: AtomicU64,
    content_requests: AtomicU64,
    item_table_bytes: AtomicU64,
    surface_table_bytes: AtomicU64,
    embedded_time_pushes: AtomicU64,
    embedded_images: AtomicU64,
    /// Items whose summary chunk has arrived.
    pub summaries: AtomicU64,
    /// Items whose content is demanded at Summary level or above now.
    pub demanded: AtomicU64,
    /// No raster request in flight and no upload pending.
    pub text_quiet: AtomicBool,
    /// Raster requests sent to workers.
    pub raster_requests: AtomicU64,
    pub dyn_awake: AtomicBool,
    /// Turns in which a spin's node was written ([`crate::shell::spin`]): each damages its item
    /// and draws a frame, so a program's rest watch can tell a clock hand's step from other work.
    pub spin_writes: AtomicU64,
    /// Frames skipped because of a GPU error or an exhausted resource.
    pub skipped: AtomicU64,
    pub fatal: AtomicBool,
    /// The host asked to close.
    pub close_requested: AtomicBool,
    /// Images read back on request. Test and dump path only; never touched by `compose`.
    pub snapshots: std::sync::Mutex<Vec<SnapshotImage>>,
    /// Snapshot requests served, whether or not an image could be read.
    pub snapshot_count: AtomicU64,
    /// Surface events of a Stage that runs without a protocol front end ([`Stage::run`]): the
    /// releases, frame callbacks and presentation of the surfaces a test or a synthetic
    /// producer committed through `StageCtl::Surface`.
    pub surface_events: std::sync::Mutex<Vec<crate::surfaces::SurfaceEvent>>,
    /// Input routed to program windows, for a Stage with no protocol front end.
    pub program_input: std::sync::Mutex<Vec<input::ProgramInput>>,
    /// Bytes of Content's picture textures allocated and not yet dropped, mips included
    /// (`stage::images`).
    pub image_bytes: AtomicU64,
    /// Pictures refused (answered with `UiEvent::ImageFailed`).
    pub images_failed: AtomicU64,
    /// Pictures that landed: their slot's record names their texture.
    pub images_landed: AtomicU64,
    /// Pictures the image worker prepared, and the CPU it spent on them (render's DR-81).
    pub images_prepared: AtomicU64,
    #[cfg(feature = "measure")]
    pub images_worker_cpu_ns: AtomicU64,
    /// From each landed picture's request to the frame that shows it: the sum and the longest.
    pub images_landing_ns_total: AtomicU64,
    pub images_landing_ns_max: AtomicU64,
    /// Bytes of frame memory made for media streams and not yet let go (`stage::media`).
    pub stream_bytes: Arc<AtomicU64>,
    /// Capture events of a Stage with no protocol front end.
    pub capture_events: std::sync::Mutex<Vec<crate::surfaces::CaptureEvent>>,
    /// A thread to unpark whenever `dyn_awake` changes value (a program's rest watch), so it
    /// parks instead of polling.
    pub dyn_watch: std::sync::Mutex<Option<std::thread::Thread>>,
    /// The Stage's summaries of dormant cards (render's DR-63), for measurements: its thread's
    /// time in that work so far (ns), the list rebuilds that prepared stand-ins, and the
    /// stand-ins it holds now (the time with the `measure` feature only).
    #[cfg(feature = "measure")]
    pub standin_ns: AtomicU64,
    pub standin_passes: AtomicU64,
    pub standins: AtomicU64,
    /// The glyph atlas now (render's DR-64), for measurements: its pages, the entries of
    /// `raster_entries` handed out, its exact contexts, and the exact sets evicted so far.
    pub atlas_pages: AtomicU64,
    pub atlas_entries: AtomicU64,
    pub atlas_ctxs: AtomicU64,
    pub atlas_evictions: AtomicU64,
}

impl StageStatus {
    /// Sets `dyn_awake`. Lock-free unless the value changes; then the thread in `dyn_watch`, if
    /// any, is unparked.
    pub fn set_dyn_awake(&self, awake: bool) {
        if self.dyn_awake.swap(awake, Ordering::Relaxed) != awake
            && let Ok(w) = self.dyn_watch.lock()
            && let Some(t) = w.as_ref()
        {
            t.unpark();
        }
    }
}

struct InFlight {
    /// The frame's sync file; `None`: watched on the frames' timeline, whose eventfd is always in
    /// the `epoll` set (render's DR-60).
    fd: Option<OwnedFd>,
    serial: u64,
    output: usize,
    class: FrameClass,
    predicted_ns: u32,
}

/// A continuous camera motion driven by the Stage (stands in for held navigation keys).
#[derive(Clone, Copy, Debug)]
struct Sweep {
    x0: f64,
    x1: f64,
    speed: f64,
    /// Start time and the phase (distance travelled along the back-and-forth path) at start.
    t0: Ns,
    phase0: f64,
}

impl Sweep {
    /// Centre x at time `t`: back and forth between `x0` and `x1`.
    fn at(&self, t: Ns) -> f64 {
        let span = (self.x1 - self.x0).abs().max(1e-9);
        let d = self.phase0 + self.speed * (t.saturating_sub(self.t0)) as f64 * 1e-9;
        let m = d.rem_euclid(2.0 * span);
        let along = if m <= span { m } else { 2.0 * span - m };
        self.x0.min(self.x1) + along
    }
}

/// What later events of a composed frame need — its completion (the lead estimator), its flip
/// (the newest Content turn on screen) and its presentation (the frame clock's lateness) — kept
/// whether or not frames are measured.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Composed {
    pub serial: u64,
    pub covers_turn: u64,
    pub target_vblank: Ns,
    pub t_submitted: Ns,
}

/// How many of an output's newest frames [`RecentFrames`] keeps: as deep as any event looks back.
pub(crate) const RECENT_FRAMES: usize = 32;

/// Only the first Content turn covering a native button edge can advance
/// an existing latch. Each output retires that turn at its own flip.
#[derive(Clone, Copy, Default)]
struct ButtonReply {
    seq: InputSeq,
    sent_at: Ns,
    turn: u64,
}

impl ButtonReply {
    fn sent(&mut self, seq: InputSeq, now: Ns) {
        if seq > self.seq {
            *self = Self {
                seq,
                sent_at: now,
                turn: 0,
            };
        }
    }

    fn answered(&mut self, covered: InputSeq, turn: u64) {
        if self.seq != 0 && self.turn == 0 && covered >= self.seq {
            self.turn = turn;
        }
    }

    fn waiting(self, now: Ns, period: Ns) -> bool {
        self.seq != 0 && self.turn == 0 && now.saturating_sub(self.sent_at) < period / 4
    }

    fn ready(self, now: Ns, period: Ns, flipped: u64) -> bool {
        self.turn > flipped && now.saturating_sub(self.sent_at) < period.saturating_mul(2)
    }
}

/// An output's newest composed frames, and how many it composed in all.
#[derive(Clone, Debug, Default)]
pub(crate) struct RecentFrames {
    buf: [Composed; RECENT_FRAMES],
    next: usize,
    total: u64,
}

impl RecentFrames {
    pub(crate) fn push(&mut self, c: Composed) {
        self.buf[self.next] = c;
        self.next = (self.next + 1) % RECENT_FRAMES;
        self.total += 1;
    }

    /// The frame with `serial` among the newest `depth`.
    pub(crate) fn find(&self, depth: usize, serial: u64) -> Option<Composed> {
        let kept = (self.total.min(RECENT_FRAMES as u64) as usize).min(depth);
        (1..=kept)
            .map(|back| self.buf[(self.next + RECENT_FRAMES - back) % RECENT_FRAMES])
            .find(|c| c.serial == serial)
    }

    /// Frames ever composed.
    pub(crate) fn total(&self) -> u64 {
        self.total
    }
}

/// Per-output state of the Stage.
pub struct OutputState {
    pub desc: OutputDesc,
    pub clock: FrameClock,
    timer: OwnedFd,
    pub damage: OutputDamage,
    pub views: Vec<u32>,
    pub governor: FlatGovernor,
    /// What the clock, the lead estimator and the flipped turn need of the newest frames.
    pub(crate) recent: RecentFrames,
    #[cfg(feature = "measure")]
    pub recs: Ring<FrameRec>,
    #[cfg(feature = "measure")]
    local_latch: Option<(Ns, crate::measure::LocalLatch)>,
    /// Damage was added since the clock last looked.
    dirty: bool,
    /// Class of the last composed frame: the prediction for the next one while a continuous
    /// source is visible, whose damage only appears when the frame is composed.
    last_class: FrameClass,
    /// The newest Content turn contained in the last frame that flipped (C12.3).
    pub flipped_turn: u64,
}

impl OutputState {
    fn new(desc: &OutputDesc, timer: OwnedFd, unpaced: bool) -> Self {
        let mut clock = FrameClock::new(desc.period_ns, desc.phase);
        clock.present_latency_ns = desc.present_latency_ns;
        clock.at_once_when_idle = desc.shows_at_once_when_idle;
        clock.unpaced = unpaced;
        Self {
            desc: desc.clone(),
            clock,
            timer,
            damage: OutputDamage::new(desc.width, desc.height),
            views: Vec::new(),
            #[cfg(feature = "measure")]
            local_latch: None,
            governor: FlatGovernor::new(desc.period_ns, 1.0),
            recent: RecentFrames::default(),
            #[cfg(feature = "measure")]
            recs: Ring::new(8192),
            dirty: true,
            last_class: FrameClass::FullFlat,
            flipped_turn: 0,
        }
    }

    fn repeats(&self, turn: u64) -> bool {
        self.flipped_turn != 0 && self.flipped_turn == turn
    }

    /// A scroll or invalidation can require a fresh full redraw even when
    /// Content hasn't rebuilt its rows. Keep the usual late latch for such
    /// repaints until full redraws are missing their GPU deadlines.
    fn ready_pixels(&self, turn: u64, class: FrameClass) -> bool {
        turn > self.flipped_turn
            || (self.repeats(turn) && self.clock.lead.reuse_redraw_slack(class))
    }

    /// Preserve an unanswered button's original coalescing window.
    fn ready_turn(
        &mut self,
        ctx: &ArmCtx,
        action: TimerAction,
        turn: u64,
        button: ButtonReply,
    ) -> TimerAction {
        if !self.ready_pixels(turn, ctx.class) || self.damage.current.is_empty() {
            return action;
        }
        let period = self.clock.period_ns;
        let until = button.waiting(ctx.now, period)
            .then(|| button.sent_at.saturating_add(period / 4));
        self.clock.ready_turn_latch(ctx, action, until)
    }

    /// A button reply, a first picture or more damage to a turn already
    /// on screen can arrive on either side of the parent callback. A late
    /// repaint can block a new button for one whole extra parent refresh.
    fn latch_local(
        &mut self,
        ctx: &ArmCtx,
        action: TimerAction,
        button: ButtonReply,
        first_upload: bool,
        repeat: bool,
        local: bool,
    ) -> TimerAction {
        let waiting = button.waiting(ctx.now, self.clock.period_ns);
        let answered = button.ready(ctx.now, self.clock.period_ns, self.flipped_turn);
        if !(waiting || answered || first_upload || (local && repeat)) {
            return action;
        }
        // Texture uploads add their damage during recording. An already
        // armed first picture therefore need not have a rectangle yet.
        let damaged = !self.damage.current.is_empty();
        let eligible = local && (damaged || first_upload);
        #[cfg(feature = "measure")]
        let before = self.clock.state;
        let action = if eligible {
            self.clock.local_latch(ctx, action, answered)
        } else {
            action
        };
        #[cfg(feature = "measure")]
        if let ClockState::Armed { latch, target, .. } = before
            && let ClockState::Armed {
                latch: requested, ..
            } = self.clock.state
            && (self.local_latch.is_none_or(|(at, _)| at != target)
                || action != TimerAction::Keep)
        {
            let wait = |at: Ns| at.saturating_sub(ctx.now).min(u64::from(u32::MAX)) as u32;
            self.local_latch = Some((
                target,
                crate::measure::LocalLatch {
                    decided_ns: ctx.now,
                    original_ns: latch,
                    requested_ns: requested,
                    gpu_wait_ns: wait(ctx.gpu_free_at),
                    pacing_wait_ns: wait(ctx.paced_until),
                    gpu_hint_ns: ctx.governor_predicted,
                    waiting,
                    answered,
                    first_upload,
                    repeat,
                    damaged,
                    eligible,
                },
            ));
        }
        action
    }
}

impl std::fmt::Debug for OutputState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutputState")
            .field("name", &self.desc.name)
            .field("clock", &self.clock.state)
            .finish_non_exhaustive()
    }
}

/// Counters of the Stage over its whole run.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct StageCounters {
    pub txns_applied: u64,
    pub chunk_patches: u64,
    pub list_rebuilds: u64,
    pub view_updates: u64,
    pub stream_encodes: u64,
    pub demand_events: u64,
    pub poses_sampled: u64,
    pub settle_scans: u64,
    pub frames_skipped: u64,
    pub arena_bytes: u64,
    pub inputs_dropped: u64,
    /// Move and resize gestures that ended.
    pub gestures_ended: u64,
    /// The input barrier gave up waiting for Content (50 ms).
    pub input_overruns: u64,
    /// Shell requests this build does not handle yet.
    pub requests_ignored: u64,
    /// Cursor-only commits: the cursor plane moved with nothing composed (P-6).
    pub cursor_commits: u64,
    /// Frames scanned out directly: a program's buffer on the primary plane, nothing composed
    /// (P-11).
    pub direct_frames: u64,
    /// Overlay-only commits: windows on overlay planes showed new buffers, nothing composed
    /// (P-11, DR-42).
    pub overlay_frames: u64,
    /// Turns of the loop that slept and were woken, and by what (render's fast-path work; a turn
    /// may have several causes): frame-clock timers, the host (flips, presentation, input, a
    /// target ready), frame fences, program buffers made ready, programs' requests, and the
    /// shared wake of the rings (control, transactions, rasters, Dynamics).
    pub turns_woken: u64,
    pub woken_by_timer: u64,
    pub woken_by_host: u64,
    pub woken_by_fence: u64,
    pub woken_by_buffer_ready: u64,
    pub woken_by_programs: u64,
    pub woken_by_rings: u64,
    /// Turns woken by each of the host's sources, in its `sources()` order (the nested host: the
    /// parent connection, latch timeout, present threads and clipboard), and the turns woken by the
    /// host that brought no host event (the nested host: what the parent sent was for another
    /// queue, the WSI's) — render's round 12, the wake-ups per program frame.
    pub woken_by_host_source: [u64; 4],
    pub host_turns_empty: u64,
    /// Turns woken by the rings' shared wake, by which ring held mail as the turn began: control,
    /// Content's transactions, Dynamics, rasters, the surfaces' workers (uploads, pictures,
    /// captures), the spatial workers (render's round 12).
    pub woken_rings_with: [u64; 6],
    /// Frames submitted through the fast path's recorded command buffers (render's DR-58):
    /// replayed as recorded, and recorded for it.
    pub fast_replays: u64,
    pub fast_records: u64,
    /// The watchdog's wake-ups over the run (render's DR-59: none for units that end in time).
    #[cfg(feature = "measure")]
    pub watchdog_wakes: u64,
    /// Frames whose completion came through the frames' timeline's eventfd, and through a sync
    /// file (render's DR-60).
    pub fence_eventfds: u64,
    pub fence_sync_files: u64,
    /// Passes placing the elements pinned to program windows (shell's DS-74): one per change that
    /// can move such a window as it shows, none at rest or for frames that move none.
    pub window_pin_passes: u64,
}

/// What the Stage hands back when it stops.
#[derive(Debug)]
pub struct StageReport {
    pub outputs: Vec<OutputDesc>,
    /// Frame records per output, oldest first.
    #[cfg(feature = "measure")]
    pub frames: Vec<Vec<FrameRec>>,
    #[cfg(feature = "measure")]
    pub populations: Vec<serde_json::Value>,
    /// Totals per output: frames ever composed.
    pub frame_totals: Vec<u64>,
    #[cfg(feature = "measure")]
    pub inputs: Vec<InputRec>,
    pub counters: StageCounters,
    pub text: crate::text::exact::ExactStats,
    pub wakes_sent_to_stage: u64,
    /// Host-specific counters.
    pub host: serde_json::Value,
    /// Units of work of the Stage and Content that ran over their limits (`05n` §8).
    #[cfg(feature = "measure")]
    pub overruns: Vec<crate::watchdog::Overrun>,
    /// The global priority the Stage's GPU queue was granted (D-83); "none" without a device.
    pub queue_priority: String,
}

/// The Stage.
pub struct Stage<H: Host> {
    pub(crate) gfx: gfx::Gfx,
    pub(crate) host: H,
    cfg: StageConfig,

    pub(crate) arena: ArenaWriter,
    pub(crate) arena_alloc: RangeAlloc,
    styles: TableWriter<Style>,
    /// Widest line width among the Stage's edge styles, in units: bounds the damage of arrows.
    pub(crate) edge_width: f32,
    pub(crate) scratch_prims: Vec<Prim>,
    /// Stage-owned arena ranges waiting for their last frame: (serial, range).
    stage_retire: VecDeque<(u64, ArenaRange)>,
    /// Things to return to Content once their last frame has completed.
    content_retire: VecDeque<(u64, FreeMsg)>,

    pub(crate) tables: Tables,
    /// Inner nodes as a tree: composition with parents, Stage-owned scrollers.
    pub(crate) nodes: crate::scene::nodes::NodeTree,
    /// Scroll offsets that changed and are not yet reported to Content: (item, slot).
    scroll_events: Vec<(ItemId, u32)>,
    pub(crate) items: Vec<ItemContent>,
    pub(crate) lists: Vec<DrawList>,
    summary_tails: Option<SummaryTails>,
    /// Packed summary stream of each view (only with `pack_summaries`).
    pub(crate) packs: Vec<ArenaRange>,
    pub(crate) text: ExactAtlas,
    /// The Stage's summaries of dormant cards: its glyphs, shaped titles and stand-ins (DR-63).
    pub(crate) titles: titles::Titles,
    pub(crate) shell: Shell,
    pub(crate) outputs: Vec<OutputState>,
    pub(crate) gpu_queue: GpuQueue,
    sweeps: Vec<Option<Sweep>>,
    /// Other programs' buffers, surfaces and windows (C7).
    pub(crate) surfaces: windows::Surfaces,
    /// The pointer, the keyboard focus and the routing of ordered input (C12).
    pub(crate) seat: input::Seat,
    /// Cards placed for owner items (`05y`).
    pub(crate) cards: cards::Cards,
    /// Worlds and spatial views (C9).
    pub(crate) spatial: spatial::Spatial,
    /// The user's appearance settings and the fades under way (render's DR-91).
    pub(crate) appearance: appearance::Appearance,
    /// The user's changes saved as scene operations (J-21): persistent ids and the batch sink.
    pub(crate) saved: crate::shell::saved::Saved,
    /// The shell's own items in screen layers (Chrome's rules).
    pub(crate) screen: crate::shell::screen::Screen,
    /// Content's one-shot frame callbacks (`ShellRequest::FrameRequest`, DS-34).
    pub(crate) frames: crate::shell::frames::FrameRequests,
    /// Remote call guests' media and input grants on program windows (stage 026).
    pub(crate) guests: guests::Guests,
    /// "Running since, in what" for the watchdog (`05n` §8), with the names of the handlers.
    #[cfg(feature = "measure")]
    heartbeat: Arc<Heartbeat>,
    #[cfg(feature = "measure")]
    hb: HbLabels,
    #[cfg(feature = "measure")]
    overruns: Vec<crate::watchdog::Overrun>,

    links: StageLinks,

    epoll: OwnedFd,
    in_flight: [Option<InFlight>; FRAME_SLOTS],
    host_source_count: usize,
    /// A test's step of its virtual clock under way (render's DR-78).
    clock_step: Option<compose::ClockStep>,

    pub(crate) snaps: [Option<Box<PoseSnapshot>>; 2],
    /// A snapshot arrived that no frame has sampled yet, per output.
    pub(crate) snap_fresh: [bool; MAX_OUTPUTS],
    /// Rows that carry `GLIDE`.
    pub(crate) gliding: Vec<Row>,
    pub(crate) next_glide_scan: Ns,
    /// Demand last sent to Content per row: the maximum over the views that show it.
    pub(crate) row_demand: Vec<u8>,

    input_seq: InputSeq,
    button_reply: ButtonReply,
    #[cfg(feature = "measure")]
    pending_inputs: VecDeque<InputRec>,
    #[cfg(feature = "measure")]
    inputs: Ring<InputRec>,
    pub(crate) covers_input: InputSeq,
    pub(crate) covers_turn: u64,
    focus: Option<ItemId>,

    pub(crate) serial: u64,
    last_completed: u64,
    /// When the newest completed frame completed.
    last_done_at: Ns,
    pub(crate) counters: StageCounters,
    #[cfg(feature = "measure")]
    pub(crate) txns_since_frame: u32,
    stats: Arc<ThreadStats>,
    pub(crate) status: Arc<StageStatus>,
    stop: bool,

    pub(crate) demand_scratch: Vec<DemandChange>,
    pub(crate) raster_scratch: Vec<RasterRequest>,
    pub(crate) upload_scratch: Vec<crate::gpu::AtlasUpload>,
    pub(crate) rows_scratch: Vec<Row>,
    pub(crate) cmd_scratch: Vec<DrawCmd>,
    host_events: Vec<HostEvent>,
}

impl<H: Host> std::fmt::Debug for Stage<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stage")
            .field("outputs", &self.outputs)
            .field("serial", &self.serial)
            .finish_non_exhaustive()
    }
}

/// The Stage's units of work, as the watchdog names them.
#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug)]
struct HbLabels {
    fences: lince_wire::Label,
    host: lince_wire::Label,
    timers: lince_wire::Label,
    input: lince_wire::Label,
    programs: lince_wire::Label,
    mail: lince_wire::Label,
    compose: lince_wire::Label,
    ready: lince_wire::Label,
}

#[cfg(feature = "measure")]
impl HbLabels {
    fn new(hb: &Heartbeat) -> HbLabels {
        HbLabels {
            fences: hb.label("completed frames"),
            host: hb.label("flips and host events"),
            timers: hb.label("frame-clock timers"),
            input: hb.label("input"),
            programs: hb.label("program requests"),
            mail: hb.label("transactions and replies"),
            compose: hb.label("compose"),
            ready: hb.label("program buffers ready"),
        }
    }
}

const TOK_WAKE: u64 = 1;
const TOK_TIMER: u64 = 0x100;
const TOK_HOST: u64 = 0x200;
const TOK_FENCE: u64 = 0x300;
/// The frames' timeline's eventfd (render's DR-60).
const TOK_TIMELINE: u64 = 0x380;
/// In `on_fences`' mask: the timeline's eventfd rang.
const TIMELINE_RANG: u32 = 1 << 16;

/// Capacities of the append-only tables. Fixed in this package; DECISIONS.md D-11.
const STYLE_CAPACITY: u32 = 4096;
const FONT_INST_CAPACITY: u32 = crate::scene::types::MAX_FONT_INST;
/// Content's glyph slots; the Stage's own follow them (render's DR-63).
const CONTENT_GLYPHS: u32 = 16_384;
const GLYPH_CAPACITY: u32 = CONTENT_GLYPHS + titles::STAGE_GLYPHS;

fn set_timer(fd: &OwnedFd, action: TimerAction) {
    let at = match action {
        TimerAction::Keep => return,
        TimerAction::Clear => 0,
        TimerAction::Set(t) => crate::time::timer_ns(t).max(1),
    };
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: (at / NS_PER_SEC) as i64,
            tv_nsec: (at % NS_PER_SEC) as i64,
        },
    };
    let _ = timerfd_settime(fd, TimerfdTimerFlags::ABSTIME, &spec);
}

fn io_err(what: &str, e: rustix::io::Errno) -> GpuError {
    GpuError::Platform(format!("{what}: {e}"))
}

impl<H: Host> Stage<H> {
    /// Builds the Stage on the calling thread: GPU objects, the closed pipeline set (translated
    /// and created on a Prep thread, before the first frame), tables, clocks and the epoll set.
    /// Returns the Stage and what Content needs to write GPU memory.
    pub fn new(
        gpu: Gpu,
        host: H,
        links: StageLinks,
        cfg: StageConfig,
        stats: Arc<ThreadStats>,
        status: Arc<StageStatus>,
    ) -> GpuResult<(Stage<H>, ContentGrants)> {
        let frames = FramePool::new(&gpu)?;
        let (styles_table, styles_writer) = gpu.create_mapped_table::<Style>(STYLE_CAPACITY)?;
        let tails =
            (!cfg.pack_summaries).then(|| SummaryTails::new(FONT_INST_CAPACITY, GLYPH_CAPACITY));
        let (font_table, font_writer) = gpu.create_table_with_copy::<FontInstGpu>(
            FONT_INST_CAPACITY,
            tails.as_ref().map(|t| t.fonts.clone()),
        )?;
        let (glyph_table, glyph_writer) = gpu.create_table_with_copy::<GlyphInfo>(
            GLYPH_CAPACITY,
            tails.as_ref().map(|t| t.glyphs.clone()),
        )?;

        let (stage_block, stage_grant) =
            gpu.create_arena_block_of(crate::gpu::arena::STAGE_FIRST_BLOCK_PRIMS)?;
        let (content_block, content_grant) =
            gpu.create_arena_block_of(crate::gpu::arena::CONTENT_FIRST_BLOCK_PRIMS)?;
        let mapped = MappedTables {
            styles: styles_table,
            font_insts: font_table,
            glyph_info: glyph_table,
        };
        let mut bindings = SceneBindings::new(
            &gpu,
            frames.staging_ring(),
            stage_block,
            mapped,
            [0; crate::gpu::bindings::TABLE_COUNT],
        )?;
        let content_index = bindings.add_block(content_block)?;

        let formats = host.target_formats();
        let pipelines = std::thread::scope(|s| {
            let handle = std::thread::Builder::new()
                .name("prep".into())
                .spawn_scoped(s, || {
                    let shaders = crate::gpu::shaders::translate_first_frame()?;
                    PipelineSet::create(&gpu, &bindings, &shaders, &formats)
                });
            match handle {
                Ok(h) => h
                    .join()
                    .unwrap_or_else(|_| Err(GpuError::Platform("prep thread panicked".into()))),
                Err(e) => Err(GpuError::Platform(format!("spawn prep: {e}"))),
            }
        })?;

        let gfx = gfx::Gfx::Vulkan(Box::new(gfx::VulkanGfx {
            frames,
            pipelines,
            bindings,
            gpu,
        }));
        let grants = ContentGrants {
            block_index: content_index,
            block: content_grant,
            styles: styles_writer,
            font_insts: font_writer,
            glyph_info: glyph_writer,
        };
        Self::assemble(
            gfx,
            host,
            links,
            cfg,
            stats,
            status,
            stage_grant,
            grants,
            tails,
        )
    }

    /// Builds the Stage with no GPU, for the null host: the same loop, scene, clocks and input
    /// routing; frames complete as soon as they are composed, at their virtual vblank, and Content
    /// writes into plain memory the Stage can read back (DECISIONS.md D-60).
    pub fn new_null(
        host: H,
        links: StageLinks,
        cfg: StageConfig,
        stats: Arc<ThreadStats>,
        status: Arc<StageStatus>,
    ) -> GpuResult<(Stage<H>, ContentGrants)> {
        let (styles_table, styles_writer) = lince_wire::PlainTable::new::<Style>(STYLE_CAPACITY);
        let (font_table, font_writer) =
            lince_wire::PlainTable::new::<FontInstGpu>(FONT_INST_CAPACITY);
        let (glyph_table, glyph_writer) = lince_wire::PlainTable::new::<GlyphInfo>(GLYPH_CAPACITY);
        let (stage_block, stage_grant) =
            lince_wire::PlainBlock::new(crate::gpu::arena::STAGE_FIRST_BLOCK_PRIMS);
        let (content_block, content_grant) =
            lince_wire::PlainBlock::new(crate::gpu::arena::CONTENT_FIRST_BLOCK_PRIMS);
        let gfx = gfx::Gfx::Null(gfx::NullGfx {
            blocks: vec![stage_block, content_block],
            tables: [styles_table, font_table, glyph_table],
            last_submitted: 0,
            sink: Default::default(),
            next_tex: 0,
            gpu: Default::default(),
        });
        let grants = ContentGrants {
            block_index: 1,
            block: content_grant,
            styles: styles_writer,
            font_insts: font_writer,
            glyph_info: glyph_writer,
        };
        Self::assemble(
            gfx,
            host,
            links,
            cfg,
            stats,
            status,
            stage_grant,
            grants,
            None,
        )
    }

    /// The part of construction that does not depend on the GPU backend. `grants.styles` is the
    /// whole style table; the Stage keeps the ids below the boundary.
    #[allow(
        clippy::too_many_arguments,
        reason = "the two constructors hand over everything they built"
    )]
    fn assemble(
        gfx: gfx::Gfx,
        host: H,
        links: StageLinks,
        cfg: StageConfig,
        stats: Arc<ThreadStats>,
        status: Arc<StageStatus>,
        stage_grant: lince_wire::BlockGrant,
        grants: ContentGrants,
        summary_tails: Option<SummaryTails>,
    ) -> GpuResult<(Stage<H>, ContentGrants)> {
        let ContentGrants {
            block_index,
            block,
            styles,
            font_insts,
            glyph_info,
        } = grants;
        let (font_insts, stage_fonts) =
            font_insts.split_at(FONT_INST_CAPACITY - titles::STAGE_FONT_INSTS);
        let (glyph_info, stage_glyphs) = glyph_info.split_at(CONTENT_GLYPHS);
        let (mut stage_styles, content_styles) = styles.split_at(STAGE_STYLE_SLOTS);
        stage_styles
            .write(0, &Style::default())
            .map_err(GpuError::from)?;
        stage_styles
            .write(
                crate::scene::streams::OUTLINE_STYLE.0,
                &crate::scene::streams::outline_style(),
            )
            .map_err(GpuError::from)?;

        let mut arena = ArenaWriter::new();
        let stage_prims = stage_grant.capacity();
        arena.attach(0, stage_grant);
        let mut arena_alloc = RangeAlloc::new();
        arena_alloc.add_block_of(0, stage_prims);

        let epoll =
            epoll::create(epoll::CreateFlags::CLOEXEC).map_err(|e| io_err("epoll_create", e))?;
        if let Some(fd) = links.wake.fd() {
            epoll::add(
                &epoll,
                fd,
                epoll::EventData::new_u64(TOK_WAKE),
                epoll::EventFlags::IN,
            )
            .map_err(|e| io_err("epoll_ctl", e))?;
        }
        let sources = host.sources();
        let host_source_count = sources.len();
        for (i, fd) in sources.into_iter().enumerate() {
            epoll::add(
                &epoll,
                fd,
                epoll::EventData::new_u64(TOK_HOST + i as u64),
                epoll::EventFlags::IN,
            )
            .map_err(|e| io_err("epoll_ctl", e))?;
        }
        if let Some(fd) = gfx.fence_fd() {
            epoll::add(
                &epoll,
                fd,
                epoll::EventData::new_u64(TOK_TIMELINE),
                epoll::EventFlags::IN | epoll::EventFlags::ET,
            )
            .map_err(|e| io_err("epoll_ctl", e))?;
        }

        let mut outputs = Vec::new();
        for (i, desc) in host.outputs().iter().enumerate() {
            let timer = timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )
            .map_err(|e| io_err("timerfd_create", e))?;
            epoll::add(
                &epoll,
                &timer,
                epoll::EventData::new_u64(TOK_TIMER + i as u64),
                epoll::EventFlags::IN,
            )
            .map_err(|e| io_err("epoll_ctl", e))?;
            outputs.push(OutputState::new(desc, timer, cfg.unpaced));
            if let Some(idle) = status.idle.get(i) {
                idle.store(true, Ordering::Relaxed);
            }
        }
        if outputs.len() > MAX_OUTPUTS {
            return Err(GpuError::Exhausted("outputs"));
        }

        #[cfg(feature = "measure")]
        let heartbeat = Heartbeat::new("stage");
        let stage = Stage {
            gfx,
            host,
            cfg,
            arena,
            arena_alloc,
            styles: stage_styles,
            edge_width: 1.0,
            scratch_prims: Vec::new(),
            stage_retire: VecDeque::new(),
            content_retire: VecDeque::new(),
            tables: Tables::new(),
            nodes: Default::default(),
            scroll_events: Vec::new(),
            items: Vec::new(),
            lists: Vec::new(),
            summary_tails,
            packs: Vec::new(),
            text: ExactAtlas::with_budget(cfg.atlas_pages, cfg.atlas_evict),
            titles: titles::Titles::new(stage_fonts, stage_glyphs),
            shell: Shell::default(),
            outputs,
            gpu_queue: GpuQueue::default(),
            sweeps: Vec::new(),
            surfaces: Default::default(),
            seat: Default::default(),
            cards: Default::default(),
            spatial: Default::default(),
            appearance: Default::default(),
            saved: Default::default(),
            screen: Default::default(),
            frames: Default::default(),
            guests: Default::default(),
            #[cfg(feature = "measure")]
            hb: HbLabels::new(&heartbeat),
            #[cfg(feature = "measure")]
            heartbeat,
            #[cfg(feature = "measure")]
            overruns: Vec::new(),
            links,
            epoll,
            in_flight: std::array::from_fn(|_| None),
            host_source_count,
            clock_step: None,
            snaps: [None, None],
            snap_fresh: [false; MAX_OUTPUTS],
            gliding: Vec::new(),
            next_glide_scan: 0,
            row_demand: Vec::new(),
            input_seq: 0,
            button_reply: ButtonReply::default(),
            #[cfg(feature = "measure")]
            pending_inputs: VecDeque::with_capacity(64),
            #[cfg(feature = "measure")]
            inputs: Ring::new(8192),
            covers_input: 0,
            covers_turn: 0,
            focus: None,
            serial: 0,
            last_completed: 0,
            last_done_at: 0,
            counters: StageCounters::default(),
            #[cfg(feature = "measure")]
            txns_since_frame: 0,
            stats,
            status,
            stop: false,
            demand_scratch: Vec::with_capacity(1024),
            raster_scratch: Vec::with_capacity(16),
            upload_scratch: Vec::with_capacity(256),
            rows_scratch: Vec::with_capacity(64),
            cmd_scratch: Vec::with_capacity(4096),
            host_events: Vec::with_capacity(16),
        };
        let grants = ContentGrants {
            block_index,
            block,
            styles: content_styles,
            font_insts,
            glyph_info,
        };
        Ok((stage, grants))
    }

    /// Defines a Stage-owned style (id below the fixed boundary). Append-only: once per id.
    pub fn define_style(&mut self, id: StyleId, style: Style) -> GpuResult<()> {
        self.edge_width = self.edge_width.max(style.params[0]);
        self.styles.write(id.0, &style).map_err(GpuError::from)
    }

    pub fn add_workspace(&mut self) -> u8 {
        self.shell.add_workspace()
    }

    /// Adds a view that fills an output and looks at a workspace.
    pub fn add_view(&mut self, output: usize, workspace: u8) -> u32 {
        let desc = &self.outputs[output].desc;
        let mut view = View::new(
            workspace,
            output as u8,
            IRect::from_size(desc.width, desc.height),
            desc.scale,
        );
        view.label_ctx = self.text.ctx_for_scale(desc.scale);
        let id = self.shell.add_view(view);
        self.outputs[output].views.push(id);
        self.lists.push(DrawList::default());
        self.packs.push(ArenaRange::EMPTY);
        self.sweeps.push(None);
        id
    }

    /// Adds a placement with native content: a placement row, its root and an item. Tells
    /// Content the box it lays out for.
    pub fn add_item(
        &mut self,
        workspace: u8,
        pose: Pose,
        half_ext: [f32; 3],
        colour: u32,
        authority: Authority,
    ) -> Option<ItemId> {
        let item = self.add_item_quiet(workspace, pose, half_ext, colour, authority)?;
        self.send_configure(item);
        Some(item)
    }

    /// [`Stage::add_item`] without the `Configure`, for callers that announce the item first
    /// (cards: `Spawned`, then `Configure`).
    pub(crate) fn add_item_quiet(
        &mut self,
        workspace: u8,
        pose: Pose,
        half_ext: [f32; 3],
        colour: u32,
        authority: Authority,
    ) -> Option<ItemId> {
        let row = self
            .shell
            .add_placement(workspace, pose, half_ext, colour, authority)?;
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        let item = self.items.len() as ItemId;
        self.items.push(ItemContent {
            row,
            ..Default::default()
        });
        self.shell.placements.content[row as usize] = ContentRef::Native(item);
        self.items[item as usize].size_serial = 1;
        self.row_appeared(row);
        self.damage_row(
            row,
            &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * half_ext[0], 2.0 * half_ext[1]),
        );
        Some(item)
    }

    /// Tells Content the box an item is laid out for, at its current size serial.
    pub(crate) fn send_configure(&mut self, item: ItemId) {
        let Some(it) = self.items.get(item as usize) else {
            return;
        };
        let h = self.shell.placements.half_ext[it.row as usize];
        self.links.ui_tx.send(UiEvent::Configure {
            item,
            size_serial: it.size_serial,
            size: [2.0 * h[0], 2.0 * h[1]],
            px_per_logical: 1.0,
        });
    }

    /// Replaces the Stage-owned edge set of a workspace (rows given directly).
    pub fn set_edges(&mut self, workspace: u8, edges: Vec<EdgeRec>) {
        self.shell.set_edge_set(workspace, None, edges);
        self.damage_workspace(workspace);
    }

    /// `ShellRequest::SetEdges`: replaces the edge set that item `owner` (a relation view)
    /// supplies, in the owner's workspace. Ends that are not items of that workspace are left out.
    pub fn set_edges_of(&mut self, owner: ItemId, edges: &[lince_wire::EdgeSpec]) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let workspace = self.shell.placements.workspace[owner_row as usize];
        let rows: Vec<EdgeRec> = edges
            .iter()
            .filter_map(|e| {
                let (a, b) = (self.item_row(e.a)?, self.item_row(e.b)?);
                let pl = &self.shell.placements;
                (pl.workspace[a as usize] == workspace && pl.workspace[b as usize] == workspace)
                    .then_some(EdgeRec {
                        a,
                        b,
                        style: e.style,
                        colour: e.colour,
                        flags: e.flags,
                    })
            })
            .collect();
        self.shell.set_edge_set(workspace, Some(owner), rows);
        self.damage_workspace(workspace);
        self.graph_edges_changed(owner);
    }

    pub fn set_camera(&mut self, view: u32, centre: [f64; 2], zoom: f64) {
        self.hold_back_camera(view);
        let now = now_ns();
        let v = &mut self.shell.views[view as usize];
        v.set_zoom(zoom, now);
        let steady = now.saturating_sub(v.last_scale_change_ns) >= thresholds::SETTLE_NS;
        v.set_centre(centre, now, steady);
        let o = v.output as usize;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
    }

    /// A view's camera: its centre (world units) and zoom; `None` for a view that does not exist.
    /// The Program places what the user adds (a store item, a custom Castle) at the view's centre.
    pub fn view_camera(&self, view: u32) -> Option<([f64; 2], f64)> {
        self.shell
            .views
            .get(view as usize)
            .map(|v| (v.camera.centre, v.camera.zoom))
    }

    /// Whether a workspace has dynamics, and their state.
    pub fn set_dynamics(&mut self, workspace: u8, state: DynState) {
        if let Some(ws) = self.shell.workspaces.get_mut(workspace as usize) {
            ws.dynamics = state;
        }
    }

    pub fn output_count(&self) -> usize {
        self.outputs.len()
    }

    pub fn output_descs(&self) -> Vec<OutputDesc> {
        self.outputs.iter().map(|o| o.desc.clone()).collect()
    }

    /// The placement of an item; `None` for an id granted to Content that has none yet.
    pub fn item_row(&self, item: ItemId) -> Option<Row> {
        self.items
            .get(item as usize)
            .map(|i| i.row)
            .filter(|&r| r != crate::shell::placements::NO_ROW)
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// The Vulkan device; `None` on the null host.
    pub fn gpu(&self) -> Option<&Gpu> {
        self.gfx.gpu()
    }

    /// With no GPU: entry `slot` of an append-only table as Content wrote it (0 styles, 1 font
    /// instances, 2 glyph info). `None` on a GPU host. For tests of what Content publishes.
    pub fn plain_table_entry<T: bytemuck::Pod>(&self, table: usize, slot: u32) -> Option<T> {
        match &self.gfx {
            gfx::Gfx::Null(n) => n.tables.get(table)?.read::<T>(slot),
            gfx::Gfx::Vulkan(_) => None,
        }
    }

    pub fn shell(&self) -> &Shell {
        &self.shell
    }

    /// Sets the canvas background of `workspace` (the grid's spacing and thickness, the two
    /// colours) and redraws every output that shows
    /// it. A spacing or thickness that is no positive finite number keeps the value it has, and
    /// so does a colour with a component that is not finite: the grid divides by the spacing.
    /// False for a workspace the Stage does not hold. The grid's pattern strength (0 to 1) is
    /// taken when it is finite, brought inside its bounds.
    pub fn set_background(&mut self, workspace: u8, background: crate::shell::Background) -> bool {
        let Some(ws) = self.shell.workspaces.get_mut(workspace as usize) else {
            return false;
        };
        let mut new = ws.background;
        if background.spacing.is_finite() && background.spacing > 0.0 {
            new.spacing = background.spacing;
        }
        if background.thickness.is_finite() && background.thickness > 0.0 {
            new.thickness = background.thickness;
        }
        if background.bg.iter().all(|c| c.is_finite()) {
            new.bg = background.bg;
        }
        if background.line.iter().all(|c| c.is_finite()) {
            new.line = background.line;
        }
        if background.strength.is_finite() {
            new.strength = background.strength.clamp(0.0, 1.0);
        }
        if new != ws.background {
            ws.background = new;
            self.damage_workspace(workspace);
        }
        true
    }

    /// Sets the colour of the selection's outlines and of the live rectangle: the theme's "Accent
    /// and focus", which the Program gives at start and at every change of theme, as the old
    /// interface drew them (premultiplied RGBA8, R in the least significant byte). The marks'
    /// style record is written again with only its colour changed (an aligned word: a frame
    /// reading it sees the old colour or the new one), and every output is redrawn.
    pub fn set_outline_colour(&mut self, colour: u32) -> bool {
        if self
            .styles
            .write(
                crate::scene::streams::OUTLINE_STYLE.0,
                &crate::scene::streams::outline_style_in(colour),
            )
            .is_err()
        {
            return false;
        }
        self.cards.watch.colour = colour;
        for ws in 0..self.shell.workspaces.len() {
            self.damage_workspace(ws as u8);
        }
        true
    }

    pub fn counters(&self) -> &StageCounters {
        &self.counters
    }

    #[cfg(feature = "measure")]
    pub fn frame_records(&self, output: usize) -> Vec<FrameRec> {
        self.outputs[output].recs.to_vec()
    }

    /// Frames output `output` has composed (or scanned out directly) so far.
    pub fn frames_composed(&self, output: usize) -> u64 {
        self.outputs.get(output).map_or(0, |o| o.recent.total())
    }

    /// Marks every output that shows `workspace` fully damaged.
    pub(crate) fn damage_workspace(&mut self, workspace: u8) {
        if let Some(ws) = self.shell.workspaces.get(workspace as usize) {
            for &v in &ws.shown_by {
                let o = self.shell.views[v as usize].output as usize;
                self.outputs[o].damage.add_full();
                self.outputs[o].dirty = true;
            }
        }
    }

    /// Damages the box of a placement, grown to `bounds` (item-local), on every output that
    /// shows it.
    pub(crate) fn damage_row(&mut self, row: Row, bounds: &crate::geom::Rect) {
        let pl = &self.shell.placements;
        if pl.flags[row as usize] & crate::shell::placements::pl_flags::ANCHORED != 0 {
            self.screen.pins_due = true;
        }
        let world = owner_world_rect(pl, row, bounds);
        let rank = pl.z_rank[row as usize];
        let wsi = pl.workspace[row as usize] as usize;
        let Some(ws) = self.shell.workspaces.get(wsi) else {
            return;
        };
        for &v in &ws.shown_by {
            let view = &self.shell.views[v as usize];
            let o = view.output as usize;
            let out = &mut self.outputs[o];
            let pad = 2 + crate::scene::overlay::shadow_pad_px(
                ws.overlay.shadow_extent,
                view.px_per_unit(),
            );
            out.damage
                .add(view.device_rect(&world, pad).intersect(&view.target), rank);
            out.dirty = true;
        }
    }

    fn arm_ctx(&self, o: usize, now: Ns) -> ArmCtx {
        let out = &self.outputs[o];
        let spatial = spatial::output_is_spatial(&self.spatial, out);
        let class = if spatial {
            FrameClass::Spatial
        } else if out.damage.current_draw_is_full() {
            FrameClass::FullFlat
        } else if self.continuous(o) {
            out.last_class
        } else {
            FrameClass::Partial
        };
        let class = if (class as usize) < (out.last_class as usize) && self.program_frame_due(o) {
            out.last_class
        } else {
            class
        };
        let mut other = 0;
        for (p, po) in self.outputs.iter().enumerate() {
            if p != o && po.clock.state != ClockState::Idle {
                other = other.max(po.clock.lead.compose_cpu_p95());
            }
        }
        let governor_predicted = spatial::gpu_hint_ns(&self.spatial, out, o);
        let paced_until = if windows::callbacks_at_frames_phase() {
            self.callbacks_answered(o)
        } else {
            0
        };
        ArmCtx {
            now,
            class,
            orbit_phase: self.spatial.scale.orbit_phase(o, out.clock.period_ns),
            governor_predicted,
            other_outputs_cpu: other,
            gpu_free_at: self.gpu_queue.free_at,
            paced_until,
        }
    }

    /// Whether a visible continuous source wants a frame on every vblank of this output.
    pub(crate) fn continuous(&self, o: usize) -> bool {
        let now = now_ns();
        self.outputs[o].views.iter().any(|&v| {
            let view = &self.shell.views[v as usize];
            self.sweeps[v as usize].is_some()
                || self.shell.workspaces[view.workspace as usize].dynamics == DynState::Awake
                || self.sliding(v, now)
                || self.spatial.moving(v, now)
                || self.spatial.rest_pending(v)
                || self.camera_input_active(v)
                || self.spatial.motion.animates(v)
        })
    }

    /// `on_damage` for every output that gathered damage since the last call, then the
    /// look-ahead across outputs.
    pub(crate) fn arm_dirty(&mut self, now: Ns) {
        for o in 0..self.outputs.len() {
            let cursor =
                self.outputs[o].clock.state == ClockState::Idle && self.cursor_wants_commit(o);
            if !(self.outputs[o].dirty || cursor) || !self.presentable(o) {
                continue;
            }
            self.outputs[o].dirty = false;
            if !cursor
                && self.outputs[o].damage.current.is_empty()
                && !self.continuous(o)
                && !self.text.has_pending()
                && !self.surfaces_want_frame(o)
                && self.surfaces.to_latch.is_empty()
            {
                continue;
            }
            if !cursor
                && self.outputs[o].damage.current.is_empty()
                && !self.continuous(o)
                && !self.text.has_pending()
                && self.surfaces.to_latch.is_empty()
            {
                let not_before = self.callbacks_answered(o).saturating_add(1);
                self.arm_idle_for_frame(o, not_before);
                continue;
            }
            self.rephase_idle_clock(o);
            let ctx = self.arm_ctx(o, now);
            // A local repaint can be armed at several points in a turn, including
            // input dispatch before Content has replied. Classify it per output
            // using what actually flipped, independently of which timer woke us.
            let out = &self.outputs[o];
            let period = out.clock.period_ns;
            let nested = out.clock.present_latency_ns != 0;
            let first_upload = nested && self.spatial.scale.first_upload();
            let waiting = self.button_reply.waiting(now, period);
            let idle = out.clock.state == ClockState::Idle && out.flipped_turn != 0;
            let repeat = out.repeats(self.covers_turn);
            let turn = if nested {
                repeat || waiting || first_upload
                    || self.button_reply.ready(now, period, out.flipped_turn)
            } else {
                out.ready_pixels(self.covers_turn, ctx.class)
            };
            let local = turn
                && !cursor
                && matches!(self.seat.grab, input::Grab::None | input::Grab::Content { .. })
                && self.surfaces.to_latch.is_empty()
                && !self.program_callbacks_owed(o)
                && !self.surfaces.captures.wants_frame(o)
                && (first_upload || !self.surfaces.images.wants_frame(o))
                && !self.continuous(o);
            let button_until = (nested && local && idle && waiting)
                .then(|| self.button_reply.sent_at.saturating_add(period / 4));
            let out = &mut self.outputs[o];
            let mut action = out.clock.on_turn_damage(&ctx, local && repeat, button_until);
            if nested {
                action = out.latch_local(&ctx, action, self.button_reply, first_upload, repeat, local);
            } else if local {
                action = out.ready_turn(&ctx, action, self.covers_turn, self.button_reply);
            }
            set_timer(&out.timer, action);
            self.status.idle[o].store(false, Ordering::Relaxed);
            if action != TimerAction::Keep {
                self.run_look_ahead(o, now);
            }
        }
    }

    /// One frame of look-ahead across outputs after output `o` was armed (C10).
    fn run_look_ahead(&mut self, o: usize, now: Ns) {
        if self.outputs.len() < 2 {
            return;
        }
        let mut predicted = [0u32; MAX_OUTPUTS];
        for (p, out) in self.outputs.iter().enumerate().take(MAX_OUTPUTS) {
            predicted[p] = spatial::gpu_hint_ns(&self.spatial, out, p);
        }
        let moved = look_ahead(&mut self.outputs, |out| &mut out.clock, o, now, &predicted);
        for (p, out) in self.outputs.iter().enumerate() {
            if moved & (1 << p) != 0
                && let ClockState::Armed { latch, .. } = out.clock.state
            {
                set_timer(&out.timer, TimerAction::Set(latch));
            }
        }
    }

    pub(crate) fn apply_timer(&mut self, o: usize, action: TimerAction) {
        set_timer(&self.outputs[o].timer, action);
        if action == TimerAction::Clear {
            self.status.idle[o].store(
                self.outputs[o].clock.state == ClockState::Idle,
                Ordering::Relaxed,
            );
        }
    }

    fn has_mail(&self) -> bool {
        !self.links.txn_rx.is_empty()
            || !self.links.dyn_evt.is_empty()
            || !self.links.raster_rx.is_empty()
            || !self.links.ctl_rx.is_empty()
            || self.surfaces.has_mail()
            || self.spatial.has_mail()
    }

    /// Runs until `StageCtl::Stop`, with no protocol front end: surface events go to the shared
    /// status. The only blocking call is `epoll_wait`.
    pub fn run(&mut self) -> StageReport {
        self.run_with(&mut crate::surfaces::NoExtension)
    }

    /// Runs until `StageCtl::Stop` with a protocol front end in the loop (the Compositor): its
    /// sources join the epoll set, it is dispatched at step 4 ("other programs' requests"), and
    /// it receives the surface events after every turn that produced some.
    pub fn run_with<E: crate::surfaces::StageExtension<H>>(&mut self, ext: &mut E) -> StageReport {
        self.stats.register();
        let ext_count = {
            let sources = ext.sources();
            for (i, fd) in sources.iter().enumerate() {
                if epoll::add(
                    &self.epoll,
                    fd,
                    epoll::EventData::new_u64(windows::TOK_EXT + i as u64),
                    epoll::EventFlags::IN,
                )
                .is_err()
                {
                    self.status.fatal.store(true, Ordering::Relaxed);
                }
            }
            sources.len() as u64
        };
        let mut surface_events: Vec<crate::surfaces::SurfaceEvent> = Vec::new();
        let mut program_input: Vec<input::ProgramInput> = Vec::new();
        #[cfg(feature = "measure")]
        let (watchdog, mut deadline) = match crate::watchdog::Watchdog::start_with(
            vec![(
                self.links.content_heartbeat.clone(),
                crate::watchdog::CONTENT_LIMIT_NS,
            )],
            vec![(self.heartbeat.clone(), crate::watchdog::STAGE_LIMIT_NS)],
        ) {
            Ok((w, mut d)) => (Some(w), d.pop()),
            Err(_) => (None, None),
        };
        let mut events = [epoll::Event {
            flags: epoll::EventFlags::empty(),
            data: epoll::EventData::new_u64(0),
        }; 32];
        self.arm_dirty(now_ns());
        while !self.stop {
            self.links.wake.arm();
            let mut block = !self.has_mail() && self.clock_step.is_none();
            let host_queued = block && self.host.before_block();
            block &= !host_queued;
            let zero = Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // A scale image can be the only World consumer on a flat canvas.
            // Late pipeline preparation has no wake of its own. Poll at most
            // one frame apart while it is outstanding, even if the canvas
            // has already drawn once and there is no further user input.
            let mut next = self.input_deadline();
            if !self.spatial.scale.views.is_empty() && !self.gfx.world_pipelines_made() {
                let poll = now_ns().saturating_add(NS_PER_SEC / 60);
                next = Some(next.map_or(poll, |due| due.min(poll)));
            }
            let until = next.map(|d| {
                let left = d.saturating_sub(now_ns());
                Timespec {
                    tv_sec: (left / NS_PER_SEC) as i64,
                    tv_nsec: (left % NS_PER_SEC) as i64,
                }
            });
            let timeout = if !block { Some(&zero) } else { until.as_ref() };
            #[cfg(feature = "measure")]
            {
                self.heartbeat.end();
                if block && let Some(d) = deadline.as_mut() {
                    d.disarm();
                }
            }
            let n = match epoll::wait(&self.epoll, &mut events[..], timeout) {
                Ok(n) => n,
                Err(rustix::io::Errno::INTR) => 0,
                Err(_) => {
                    self.status.fatal.store(true, Ordering::Relaxed);
                    break;
                }
            };
            self.links.wake.disarm();
            if block {
                self.stats.woke();
                #[cfg(feature = "measure")]
                if let Some(d) = deadline.as_mut() {
                    d.arm(now_ns());
                }
            }

            let mut timers = 0u32;
            let mut fences = 0u32;
            let mut host_ready = host_queued;
            let mut host_bits = 0u32;
            let mut ext_ready = false;
            let mut ready: [usize; 32] = [0; 32];
            let mut n_ready = 0;
            let mut rings = false;
            for ev in &events[..n] {
                let token = ev.data.u64();
                if token == TOK_WAKE {
                    self.links.wake.drain();
                    rings = true;
                } else if (TOK_TIMER..TOK_TIMER + MAX_OUTPUTS as u64).contains(&token) {
                    timers |= 1 << (token - TOK_TIMER);
                } else if (TOK_HOST..TOK_HOST + self.host_source_count as u64).contains(&token) {
                    host_ready = true;
                    host_bits |= 1 << ((token - TOK_HOST) & 31);
                } else if (TOK_FENCE..TOK_FENCE + FRAME_SLOTS as u64).contains(&token) {
                    fences |= 1 << (token - TOK_FENCE);
                } else if token == TOK_TIMELINE {
                    fences |= TIMELINE_RANG;
                } else if (windows::TOK_READY..windows::TOK_READY + windows::MAX_WATCHES as u64)
                    .contains(&token)
                {
                    ready[n_ready] = (token - windows::TOK_READY) as usize;
                    n_ready += 1;
                } else if (windows::TOK_EXT..windows::TOK_EXT + ext_count).contains(&token) {
                    ext_ready = true;
                }
            }

            if block {
                self.host.after_wake(host_bits);
            }
            if host_ready && self.host.disconnected() {
                self.status.fatal.store(true, Ordering::Relaxed);
                break;
            }
            if block && n > 0 {
                let c = &mut self.counters;
                c.turns_woken += 1;
                c.woken_by_timer += u64::from(timers != 0);
                c.woken_by_host += u64::from(host_ready);
                c.woken_by_fence += u64::from(fences != 0);
                c.woken_by_buffer_ready += u64::from(n_ready > 0);
                c.woken_by_programs += u64::from(ext_ready);
                c.woken_by_rings += u64::from(rings);
                for (k, n) in c.woken_by_host_source.iter_mut().enumerate() {
                    *n += u64::from(host_bits & (1 << k) != 0);
                }
                if rings {
                    let l = &self.links;
                    let with = [
                        !l.ctl_rx.is_empty(),
                        !l.txn_rx.is_empty(),
                        !l.dyn_evt.is_empty(),
                        !l.raster_rx.is_empty(),
                        self.surfaces.has_mail(),
                        self.spatial.has_mail(),
                    ];
                    for (n, w) in self.counters.woken_rings_with.iter_mut().zip(with) {
                        *n += u64::from(w);
                    }
                }
            }
            let (timers, fences) = self.virtual_due(timers, fences);
            if fences != 0 {
                beat!(self, fences);
                self.on_fences(fences);
                self.compose_due();
            }
            if n_ready > 0 {
                beat!(self, ready);
                for &i in &ready[..n_ready] {
                    self.on_surface_ready(i);
                }
                self.arm_dirty(now_ns());
            }
            if host_ready || self.host_wants_poll() {
                beat!(self, host);
                self.on_host();
                if self.host.disconnected() {
                    self.status.fatal.store(true, Ordering::Relaxed);
                    break;
                }
                self.compose_due();
            }
            if timers != 0 {
                beat!(self, timers);
                self.on_timers(timers);
            }
            beat!(self, input);
            self.on_ctl();
            self.input_tick();
            self.compose_due();
            if ext_ready {
                beat!(self, programs);
                ext.dispatch(self, now_ns());
                self.arm_dirty(now_ns());
                self.compose_due();
            }
            beat!(self, mail);
            self.on_mail();
            self.compose_due();
            if !self.surfaces.events.is_empty() {
                surface_events.clear();
                std::mem::swap(&mut surface_events, &mut self.surfaces.events);
                ext.surface_events(self, &surface_events);
            }
            if !self.seat.program.is_empty() {
                program_input.clear();
                std::mem::swap(&mut program_input, &mut self.seat.program);
                ext.program_input(self, &program_input);
            }
            self.guest_capture_events();
            if !self.surfaces.captures.events.is_empty() {
                let events = std::mem::take(&mut self.surfaces.captures.events);
                ext.capture_events(self, &events);
            }
            ext.file_gestures(self);
            self.pump_batches();
            self.stats.worked();
            self.step_clock();
        }
        #[cfg(feature = "measure")]
        {
            self.heartbeat.end();
            self.counters.watchdog_wakes = watchdog.as_ref().map_or(0, |w| w.wakes());
            self.overruns = watchdog.map(|w| w.stop()).unwrap_or_default();
        }
        self.report()
    }

    /// Hosts whose events do not all arrive through a file descriptor ask to be polled.
    fn host_wants_poll(&self) -> bool {
        self.host.wants_poll()
    }

    /// Composes every output whose latch has come due: deadline first.
    fn compose_due(&mut self) {
        let now = now_ns();
        for o in 0..self.outputs.len() {
            if let ClockState::Armed { latch, .. } = self.outputs[o].clock.state
                && now >= latch
            {
                self.compose(o);
            }
        }
    }

    fn on_timers(&mut self, timers: u32) {
        for o in 0..self.outputs.len() {
            if timers & (1 << o) == 0 {
                continue;
            }
            let mut buf = [0u8; 8];
            let _ = rustix::io::read(&self.outputs[o].timer, &mut buf);
            let now = now_ns();
            if self.outputs[o].clock.on_timer(now) {
                self.compose(o);
            } else if self.outputs[o].clock.take_due_wake(now) {
                self.settle(now);
                let settles = self.outputs[o].views.iter().any(|&v| {
                    self.shell.views.get(v as usize).is_some_and(|view| {
                        use crate::scene::types::view_flags::{MOVING, SCALING};
                        let redraw = SCALING | if view.camera.rot != 0.0 { MOVING } else { 0 };
                        view.gpu_flags & redraw != 0 && view.settle_at().is_some_and(|t| t <= now)
                    })
                });
                if settles {
                    self.outputs[o].damage.add_full();
                    self.outputs[o].dirty = true;
                }
                self.timed_wake(o, now);
                self.motion_wake(o, now);
                self.effects_wake(now);
                self.overlays_quiet(o, now);
                self.arm_dirty(now);
                if self.outputs[o].clock.state == ClockState::Idle {
                    let action = self.outputs[o].clock.compose_idle();
                    self.apply_timer(o, action);
                }
            }
        }
    }

    fn on_host(&mut self) {
        let now = now_ns();
        self.host_events.clear();
        let mut events = std::mem::take(&mut self.host_events);
        self.host.poll(now, &mut events);
        while let Some(event) = self.host.clipboard_event() {
            self.desktop_clipboard_event(event);
        }
        self.counters.host_turns_empty += u64::from(events.is_empty());
        for ev in &events {
            self.host_event(*ev);
        }
        self.host_events = events;
        if !self.surfaces.planes.held.is_empty() {
            for o in 0..self.outputs.len() {
                self.planes_flipped(o);
            }
        }
        self.arm_dirty(now_ns());
    }

    fn on_resize(&mut self, output: usize, width: u32, height: u32) {
        let out = &mut self.outputs[output];
        out.desc.width = width;
        out.desc.height = height;
        out.damage.resize(width, height);
        out.dirty = true;
        for &v in &out.views {
            let view = &mut self.shell.views[v as usize];
            view.target = IRect::from_size(width, height);
            view.placements_changed = true;
            if view.is_overlay() {
                view.fit_overlay();
            }
        }
        self.screen_resized(output);
        self.surfaces
            .events
            .push(crate::surfaces::SurfaceEvent::OutputChanged { output });
    }

    /// The host took the pending frame of output `o` at its vblank `ts`: the clock re-arms or
    /// goes idle. On a host that does not report presentation separately, this is also the
    /// moment the frame reached the screen.
    fn on_flip(&mut self, o: usize, serial: u64, ts: Ns, discarded: bool) {
        self.scale_flipped(o, serial, discarded);
        let now = now_ns();
        let ctx = self.arm_ctx(o, now);
        let continuous = self.continuous(o);
        let presentable = self.presentable(o);
        let external = self.program_callbacks_owed(o) || self.surfaces.captures.wants_frame(o);
        let callbacks = external || self.surfaces.images.wants_frame(o);
        let out = &mut self.outputs[o];
        if !matches!(out.clock.state, ClockState::FlipPending { .. }) {
            return;
        }
        #[cfg(feature = "measure")]
        let previous_latch = out.local_latch.take();
        if !discarded && let Some(c) = out.recent.find(16, serial) {
            out.flipped_turn = out.flipped_turn.max(c.covers_turn);
        }
        out.clock.needs_frame =
            out.clock.needs_frame || continuous || callbacks || !out.damage.current.is_empty();
        let mut action = out.clock.on_flip(ts, &ctx);
        if !presentable {
            action = out.clock.compose_idle();
        } else if !discarded {
            let nested = out.clock.present_latency_ns != 0;
            let first_upload = nested && self.spatial.scale.first_upload();
            let repeat = out.repeats(self.covers_turn);
            let local = !continuous
                && !external
                && (first_upload || !callbacks)
                && self.surfaces.to_latch.is_empty()
                && matches!(self.seat.grab, input::Grab::None | input::Grab::Content { .. });
            if nested {
                action = out.latch_local(&ctx, action, self.button_reply, first_upload, repeat, local);
            } else if local {
                action = out.ready_turn(&ctx, action, self.covers_turn, self.button_reply);
            }
        }
        set_timer(&out.timer, action);
        self.status.flips[o].fetch_add(1, Ordering::Relaxed);
        self.status.idle[o].store(out.clock.state == ClockState::Idle, Ordering::Relaxed);
        #[cfg(feature = "measure")]
        if let Some(rec) = out.recs.find_recent_mut(16, |r| r.serial == serial) {
            rec.t_flip = ts;
            rec.continuous = continuous && presentable && !discarded;
            if let Some((at, latch)) = previous_latch
                && at == rec.target_vblank
                && latch.decided_ns <= rec.t_latch
            {
                rec.n.local_latch = Some(latch);
            }
        }
        if out.clock.state == ClockState::Idle {
            out.governor.on_idle();
        }
        if action != TimerAction::Clear {
            self.run_look_ahead(o, now);
        }
        if !self.outputs[o].desc.reports_presentation && !discarded {
            self.on_presented(o, serial, ts, None);
        }
        self.planes_flipped(o);
        self.overlays_flipped(o, serial, discarded);
        if !discarded {
            self.hit_maps_flipped();
            self.held_back_flipped(o, serial);
        }
        self.frames_presented(o, ts);
    }

    /// Frame `serial` of output `o` reached the screen at `ts`: lateness, the safety margin,
    /// and the scan-out latency of the inputs it answered.
    fn on_presented(&mut self, o: usize, serial: u64, ts: Ns, seq: Option<u64>) {
        self.status.shown[o].fetch_add(1, Ordering::Relaxed);
        let out = &mut self.outputs[o];
        let late = out
            .recent
            .find(32, serial)
            .map(|c| out.clock.on_presented(c.target_vblank, ts));
        #[cfg(feature = "measure")]
        self.presented_records(o, serial, ts, late);
        presentation_meter::presented(late);
        if self.frames.watching()
            && let Some(frame) = self.outputs[o].recent.find(RECENT_FRAMES, serial)
        {
            self.turn_presented(o, frame.covers_turn, ts);
        }
        self.spatial
            .scale
            .presented(serial, ts, late, self.outputs[o].desc.period_ns);
        self.surfaces_shown(o, serial, ts, true, seq);
    }

    /// The measurement of a frame that reached the screen: its record's presentation, lateness and
    /// cause, and the scan-out of the inputs it answered.
    #[cfg(feature = "measure")]
    fn presented_records(&mut self, o: usize, serial: u64, ts: Ns, late: Option<bool>) {
        let out = &mut self.outputs[o];
        let cpu_p95 = out.clock.lead.cpu_p95;
        let safety = out.clock.lead.safety_ns as u64;
        if let Some(rec) = out.recs.find_recent_mut(32, |r| r.serial == serial) {
            rec.t_presented = ts;
            let late = late.unwrap_or(false);
            rec.late = late;
            if late {
                let cpu = u64::from(cpu_p95[(rec.class as usize).min(2)]);
                rec.why = rec.miss_reason((cpu + safety / 2).max(1_000_000));
            }
        }
        for rec in self.pending_inputs.iter_mut() {
            if rec.frame == serial && rec.t_flip == 0 && rec.t_completed != 0 {
                rec.t_flip = ts;
            }
        }
        while let Some(front) = self.pending_inputs.front() {
            if front.t_flip == 0 {
                break;
            }
            self.inputs.push(*front);
            self.pending_inputs.pop_front();
        }
    }

    /// `fences`: bit `slot` for a readable sync file, `TIMELINE_RANG` when the timeline's eventfd
    /// rang.
    fn on_fences(&mut self, fences: u32) {
        let reached = if fences & TIMELINE_RANG != 0 {
            self.gfx.timeline_reached()
        } else {
            0
        };
        let mut ready: [(u64, usize); FRAME_SLOTS] = [(u64::MAX, 0); FRAME_SLOTS];
        let mut n = 0;
        for (slot, f) in self.in_flight.iter().enumerate() {
            if let Some(f) = f
                && (if f.fd.is_some() {
                    fences & (1 << slot) != 0
                } else {
                    f.serial <= reached
                })
            {
                ready[n] = (f.serial, slot);
                n += 1;
            }
        }
        ready[..n].sort_unstable();
        for &(_, slot) in &ready[..n] {
            if let Some(f) = self.in_flight[slot].take() {
                if let Some(fd) = &f.fd {
                    let _ = epoll::delete(&self.epoll, fd);
                }
                self.frame_completed(f.serial, slot, f.output, f.class, f.predicted_ns);
            }
        }
    }

    /// The GPU work of a frame has completed.
    pub(crate) fn frame_completed(
        &mut self,
        serial: u64,
        slot: usize,
        o: usize,
        class: FrameClass,
        predicted_ns: u32,
    ) {
        let now = now_ns();
        let times = self.gfx.complete(serial, slot);
        self.spatial
            .scale
            .completed(serial, times.valid.then_some(times.total_ns));
        self.last_completed = self.last_completed.max(serial);
        self.gfx.reclaim(serial);
        self.tables.reclaim(serial);
        while let Some(&(s, range)) = self.stage_retire.front() {
            if s > serial {
                break;
            }
            self.arena_alloc.free(range);
            self.stage_retire.pop_front();
        }
        while self
            .content_retire
            .front()
            .is_some_and(|(s, _)| *s <= serial)
        {
            if let Some((_, msg)) = self.content_retire.pop_front() {
                self.links.free_tx.send(msg);
            }
        }
        self.surfaces_completed(serial);
        self.host.frame_completed(o, serial, now);
        self.gpu_queue.completed(now, predicted_ns);
        let out = &mut self.outputs[o];
        let (t_submitted, target) = out
            .recent
            .find(16, serial)
            .map_or((now, 0), |c| (c.t_submitted, c.target_vblank));
        #[cfg(feature = "measure")]
        let mut covers = 0;
        #[cfg(feature = "measure")]
        if let Some(rec) = out.recs.find_recent_mut(16, |r| r.serial == serial) {
            rec.t_gpu_done = now;
            rec.gpu_ns = [times.gpu_ns[0], times.gpu_ns[1], 0, 0, 0, 0];
            rec.gpu_total_ns = times.total_ns;
            rec.fragments = times.fragments;
            (rec.gpu_req_mhz, rec.gpu_act_mhz, rec.gpu_throttled) =
                (times.req_mhz, times.act_mhz, times.throttled);
            covers = rec.covers_input;
        }
        let latency = now.saturating_sub(t_submitted.max(self.last_done_at));
        self.last_done_at = now;
        out.clock
            .lead
            .record_gpu(class, latency.min(u32::MAX as u64) as u32);
        if target != 0 && now > target {
            out.clock
                .lead
                .record_late_gpu(class, latency.min(u32::MAX as u64) as u32);
        }
        if times.valid && class == FrameClass::FullFlat {
            out.governor.observe(times.total_ns);
        }
        if times.valid && class == FrameClass::Spatial {
            self.spatial_observe(o, serial, times.total_ns);
        }
        #[cfg(feature = "measure")]
        for rec in self.pending_inputs.iter_mut() {
            if rec.seq <= covers && rec.t_completed == 0 {
                rec.t_completed = now;
                rec.frame = serial;
                rec.output = o as u8;
            }
        }
    }

    fn on_input(&mut self, class: InputClass, code: u32, t_dev: Ns) {
        let text = char::from_u32(code)
            .filter(|c| !c.is_control())
            .map(|c| c.to_string().into_boxed_str());
        self.route_key(
            class,
            code,
            code,
            true,
            false,
            lince_wire::Mods::default(),
            text,
            t_dev,
        );
    }

    /// A resolved key to the keyboard focus, through the router: one input sequence, one target
    /// (F1), decided after every earlier focus effect (F2).
    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one key event, as the keymap resolved it"
    )]
    fn route_key(
        &mut self,
        class: InputClass,
        keysym: lince_wire::Keysym,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: lince_wire::Mods,
        text: Option<Box<str>>,
        t_dev: Ns,
    ) {
        #[cfg(feature = "measure")]
        let t_stage = now_ns();
        if self.bound_key(keysym, pressed, mods) {
            self.input_seq += 1;
            return;
        }
        if self.seat.router.focus() == input::Target::None && self.key_owner().is_none() {
            self.input_seq += 1;
            self.counters.inputs_dropped += 1;
            return;
        }
        let seq = self.key_event(keysym, code, pressed, repeat, mods, text, t_dev);
        #[cfg(feature = "measure")]
        self.input_record(InputRec {
            seq,
            class,
            t_dev,
            t_stage,
            t_routed: now_ns(),
            t_completed: 0,
            t_flip: 0,
            output: 0,
            frame: 0,
        });
        #[cfg(not(feature = "measure"))]
        let _ = (class, seq);
    }

    /// A routed input waits for the frames that answer it (its latency record).
    #[cfg(feature = "measure")]
    fn input_record(&mut self, rec: InputRec) {
        if self.pending_inputs.len() < 4096 {
            self.pending_inputs.push_back(rec);
        }
    }

    /// An input-method event to the focused item, in the same ordered stream as keys.
    fn route_ime(&mut self, ev: lince_wire::ImeEvent, t_dev: Ns) {
        self.input_seq += 1;
        let seq = self.input_seq;
        let input::Target::Native(item) = self.seat.router.focus() else {
            self.counters.inputs_dropped += 1;
            return;
        };
        self.links.ui_tx.send(UiEvent::Ime {
            seq,
            item,
            ev,
            time: t_dev,
        });
    }

    /// An item's box changes size: the placement's box, a new size serial and a `Configure`.
    /// The old chunks are drawn, anchored at the top left, until content for the new serial
    /// arrives (02c §6.2).
    pub fn resize_item(&mut self, item: ItemId, size: [f32; 2]) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        if !(size[0] > 0.0 && size[1] > 0.0 && size[0].is_finite() && size[1].is_finite()) {
            return;
        }
        self.hold_back_row(row);
        let old = self.row_text_bounds(row);
        self.damage_row(row, &old);
        let pl = &mut self.shell.placements;
        let h = pl.half_ext[row as usize];
        let (dx, dy) = ((size[0] * 0.5 - h[0]) as f64, (size[1] * 0.5 - h[1]) as f64);
        let s = pl.resolved[row as usize].scale as f64;
        pl.resolved[row as usize].pos[0] += dx * s;
        pl.resolved[row as usize].pos[1] += dy * s;
        pl.half_ext[row as usize] = [size[0] * 0.5, size[1] * 0.5, h[2]];
        pl.refresh_bounds(row);
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[row as usize]);
        if let Some(w) = self
            .shell
            .workspaces
            .get_mut(self.shell.placements.workspace[row as usize] as usize)
        {
            w.proxies.dirty = true;
        }
        let new = self.row_text_bounds(row);
        self.damage_row(row, &new);
        let it = &mut self.items[item as usize];
        it.size_serial += 1;
        let size_serial = it.size_serial;
        self.links.ui_tx.send(UiEvent::Configure {
            item,
            size_serial,
            size,
            px_per_logical: 1.0,
        });
        self.selected_resized(row);
    }

    fn on_ctl(&mut self) {
        let mut any = false;
        while let Some(ctl) = self.links.ctl_rx.recv() {
            any = true;
            match ctl {
                StageCtl::Key { code, t_dev } => self.on_input(InputClass::Key, code, t_dev),
                StageCtl::KeyEvent {
                    keysym,
                    code,
                    pressed,
                    repeat,
                    mods,
                    text,
                    t_dev,
                } => self.route_key(
                    InputClass::Key,
                    keysym,
                    code,
                    pressed,
                    repeat,
                    mods,
                    text,
                    t_dev,
                ),
                StageCtl::RawKey {
                    code,
                    pressed,
                    t_dev,
                } => self.raw_key(code, pressed, t_dev),
                StageCtl::Keymap { text } => {
                    if self.set_keymap_string(&text).is_err() {
                        self.counters.requests_ignored += 1;
                    }
                }
                StageCtl::Repeat { rate_hz, delay_ms } => self.set_repeat(rate_hz, delay_ms),
                StageCtl::HostModifiers { masks } => self.host_modifiers(masks),
                StageCtl::KeyboardLeft => self.host_keyboard_left(now_ns()),
                StageCtl::Touch {
                    output,
                    id,
                    phase,
                    pos,
                } => self.touch(output as usize, id, phase, pos, now_ns()),
                StageCtl::TouchFrame => self.touch_frame(),
                StageCtl::Constraint { window, constraint } => {
                    self.set_pointer_constraint(window, constraint)
                }
                StageCtl::ProgramCursor { window, cursor } => {
                    self.set_program_cursor(window, cursor)
                }
                StageCtl::Files(ctl) => self.on_files_ctl(ctl),
                StageCtl::Workspaces(ctl) => self.on_workspaces_ctl(ctl),
                StageCtl::Camera3d(ctl) => self.on_camera3d_ctl(ctl),
                StageCtl::World(ctl) => self.on_world_ctl(ctl),
                StageCtl::ProgramDrag { on } => self.set_program_drag(on),
                StageCtl::CanvasDragTarget { action } => self.canvas_drag_target(action),
                StageCtl::CanvasDragFinished { action } => self.canvas_drag_finished(action),
                StageCtl::Ime { ev, t_dev } => self.route_ime(ev, t_dev),
                StageCtl::Resize { item, size } => self.resize_item(item, size),
                StageCtl::Surface(op) => self.on_surface_ctl(op),
                StageCtl::Guest(op) => self.on_guest_ctl(op),
                StageCtl::Focus { item } => self.set_focus(input::Target::Native(item), false),
                StageCtl::FocusFollow { item } => self.set_focus(input::Target::Native(item), true),
                StageCtl::Pointer { output, pos, kind } => {
                    self.pointer(output as usize, pos, kind, now_ns())
                }
                StageCtl::Modifiers { mods } => self.set_mods(mods),
                StageCtl::EditMode { on } => self.set_edit_mode(on),
                StageCtl::Usable { output, rect } => self.set_usable(output as usize, rect),
                StageCtl::Host(ev) => self.host_event(ev),
                StageCtl::Outputs { reply } => {
                    let _ = reply.send(self.output_descs());
                }
                StageCtl::Cursor { output, reply } => {
                    let _ = reply.send(self.take_cursor_update(output as usize));
                }
                #[cfg(feature = "measure")]
                StageCtl::Latency { reply } => {
                    let _ = reply.send(self.input_latency());
                }
                #[cfg(feature = "measure")]
                StageCtl::FrameEvidence { reply } => {
                    let _ = reply.send(self.outputs.first().map(|output| proto::FrameEvidence {
                        period_ns: output.desc.period_ns,
                        continuous: self.continuous(0),
                        composed: output.recent.total(),
                        frames: self.frame_records(0),
                        traces: self.input_latency(),
                    }));
                }
                StageCtl::HitProbe { item, reply } => {
                    let _ = reply.send(self.hit_probe(item));
                }
                StageCtl::DisplayedControl { output, pos, reply } => {
                    let target = match self.press_hit(output as usize, pos) {
                        Some(input::Hit::Item {
                            item,
                            region: Some((node, binding, ..)),
                            ..
                        }) => Some((item, node, binding)),
                        _ => None,
                    };
                    let _ = reply.send(target);
                }
                StageCtl::ItemBox { item, reply } => {
                    let b = self.item_row(item).map(|row| {
                        let pl = &self.shell.placements;
                        let p = pl.resolved[row as usize].pos;
                        let h = pl.half_ext[row as usize];
                        ([p[0], p[1]], [2.0 * h[0], 2.0 * h[1]])
                    });
                    let _ = reply.send(b);
                }
                StageCtl::Camera { view, centre, zoom } => self.set_camera(view, centre, zoom),
                StageCtl::Sweep {
                    view,
                    x0,
                    x1,
                    speed,
                } => {
                    let now = now_ns();
                    if let Some(v) = self.shell.views.get(view as usize) {
                        let span = (x1 - x0).abs();
                        let phase0 = (v.camera.centre[0] - x0.min(x1)).clamp(0.0, span);
                        self.sweeps[view as usize] = Some(Sweep {
                            x0,
                            x1,
                            speed,
                            t0: now,
                            phase0,
                        });
                        self.outputs[v.output as usize].dirty = true;
                    }
                }
                StageCtl::SweepStop { view } => {
                    if let Some(s) = self.sweeps.get_mut(view as usize) {
                        *s = None;
                    }
                }
                StageCtl::Dynamics { awake } => {
                    self.links
                        .dyn_cmd
                        .send(if awake { DynCmd::Wake } else { DynCmd::Settle });
                }
                StageCtl::Redraw { output } => {
                    if let Some(out) = self.outputs.get_mut(output as usize) {
                        out.damage.add_full();
                        out.dirty = true;
                    }
                }
                StageCtl::Move { item, x, y } => self.move_item(item, x, y),
                StageCtl::Snapshot { output } => self.snapshot(output as usize),
                StageCtl::ProbeScale { reply } => {
                    let _ = reply.send(proto::ScaleProbe {
                        views: self
                            .submitted_scale_views()
                            .map(|(slot, serial, frames, view)| {
                                (slot, serial, frames, view.clone())
                            })
                            .collect(),
                        atoms: self.submitted_atoms().collect(),
                        tile_uploads: self.tile_uploads().to_vec(),
                        memory: self.scale_geometry_memory(),
                    });
                }
                StageCtl::StepClock { ns, reply } => self.start_clock_step(ns, reply),
                StageCtl::Probe { view, reply } => {
                    let _ = reply.send(self.probe(view));
                }
                StageCtl::Stop => self.stop = true,
            }
        }
        if any {
            self.arm_dirty(now_ns());
        }
    }

    /// Moves an authored placement (an item dragged or placed): one root record, damage of the
    /// old and the new box. No content is touched (`04d` §5 "Item dragged").
    pub fn move_item(&mut self, item: ItemId, x: f64, y: f64) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        self.hold_back_row(row);
        let bounds = self.row_text_bounds(row);
        let extent = self.items[item as usize]
            .summary_chunk
            .as_ref()
            .map_or(bounds, |c| c.bounds.union(&bounds));
        self.damage_row(row, &extent);
        compose::damage_edges_in(&self.shell, &mut self.outputs, row, self.edge_width);
        let pl = &mut self.shell.placements;
        pl.resolved[row as usize].pos[0] = x;
        pl.resolved[row as usize].pos[1] = y;
        pl.refresh_bounds(row);
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[row as usize]);
        self.damage_row(row, &extent);
        compose::damage_edges_in(&self.shell, &mut self.outputs, row, self.edge_width);
    }

    /// What a view draws: its visible rows, its draw list and every prim the list names, read
    /// back from the arena. Test path; allocates.
    pub fn probe(&self, view: u32) -> ViewProbe {
        use crate::scene::types::{BLOCK_PRIMS, BLOCK_SHIFT, Kind, Prim, StyleId};
        let Some(v) = self.shell.views.get(view as usize) else {
            return ViewProbe {
                view,
                ..Default::default()
            };
        };
        let o = v.output as usize;
        let commands = self
            .lists
            .get(view as usize)
            .map(|l| l.cmds.clone())
            .unwrap_or_default();
        let mut prims = Vec::new();
        for c in &commands {
            let (block, first) = (
                (c.first_instance >> BLOCK_SHIFT) as u16,
                c.first_instance & (BLOCK_PRIMS - 1),
            );
            let at = prims.len();
            prims.resize(
                at + c.instance_count as usize,
                Prim::rect(Kind::Rect, [0.0; 4], 0, 0, StyleId(0), 0, 0),
            );
            if !self.gfx.read_prims(block, first, &mut prims[at..]) {
                prims.truncate(at);
            }
        }
        ViewProbe {
            view,
            output: o,
            frames: self.outputs.get(o).map_or(0, |out| out.recent.total()),
            visible: v.visible.iter().map(|r| (r.row, r.lod)).collect(),
            commands,
            prims,
            centre: v.camera.centre,
            zoom: v.camera.zoom,
            marks: self
                .shell
                .workspaces
                .get(v.workspace as usize)
                .map(|w| w.marks_src.clone())
                .unwrap_or_default(),
        }
    }

    /// An Area's scale for a placement (`DynEvent::Scale`): the root's uniform scale. Applied at
    /// once; the spring of `02f` §12.2 that eases it comes with the Stage animations.
    pub fn set_area_scale(&mut self, row: Row, scale: f32) {
        if row >= self.shell.placements.len() || !(0.05..=20.0).contains(&scale) {
            return;
        }
        let bounds = self.row_text_bounds(row);
        self.damage_row(row, &bounds);
        self.shell.placements.resolved[row as usize].scale = scale;
        self.shell.placements.refresh_bounds(row);
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[row as usize]);
        self.damage_row(row, &bounds);
        if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
            && self.card_plane_layout(item).is_some()
        {
            self.layout_carry(item);
        }
    }

    /// Hides or shows a placement (minimised, a batch not yet placed). One root write.
    pub fn set_hidden(&mut self, row: Row, hidden: bool) {
        use crate::shell::placements::pl_flags;
        let Some(f) = self.shell.placements.flags.get_mut(row as usize) else {
            return;
        };
        let was = *f & pl_flags::HIDDEN != 0;
        if was == hidden {
            return;
        }
        if hidden {
            *f |= pl_flags::HIDDEN;
        } else {
            *f &= !pl_flags::HIDDEN;
        }
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[row as usize]);
        self.shell
            .tiling
            .touch(self.shell.placements.workspace[row as usize]);
        self.shell
            .area_bodies
            .touch(self.shell.placements.workspace[row as usize]);
        let bounds = self.row_text_bounds(row);
        self.damage_row(row, &bounds);
        if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
            && self.card_plane_layout(item).is_some()
        {
            self.layout_carry(item);
        }
    }

    /// Reads an output's image back into the shared status. Test and dump path: blocks.
    fn snapshot(&mut self, output: usize) {
        self.gfx.wait_idle();
        if let Some(gpu) = self.gfx.gpu()
            && let Some((width, height, bgra)) = self.host.read_back(gpu, output)
            && let Ok(mut snaps) = self.status.snapshots.lock()
        {
            snaps.push(SnapshotImage {
                output,
                width,
                height,
                bgra,
            });
        }
        self.status.snapshot_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Tells the stand-in threads to stop. Call after `run` has returned.
    pub fn shutdown(&mut self) {
        self.stop_surfaces();
        self.links.ui_tx.send(UiEvent::Stop);
        self.links.dyn_cmd.send(DynCmd::Stop);
        self.links.raster_tx.send(RasterRequest {
            set: u32::MAX,
            ..Default::default()
        });
    }

    /// Camera position of a swept view at time `t`.
    pub(crate) fn sweep_centre(&self, view: u32, t: Ns) -> Option<f64> {
        self.sweeps
            .get(view as usize)
            .copied()
            .flatten()
            .map(|s| s.at(t))
    }

    /// Dynamics came to rest (`DynEvent::Settled`). A workspace a view shows and that is awake
    /// keeps its outputs drawing (`continuous`): the frame that samples the settled snapshot draws
    /// its last poses and settles it. A workspace no view shows is sampled by no frame, so it is
    /// settled here; when none awake is shown, the program's "awake" state clears now, with no
    /// frame and no timer (before this, it stayed set until that workspace was shown again).
    fn dynamics_settled(&mut self) {
        let mut shown_awake = false;
        for ws in self.shell.workspaces.iter_mut() {
            if ws.dynamics == DynState::Awake {
                if ws.shown_by.is_empty() {
                    ws.dynamics = DynState::Settled;
                } else {
                    shown_awake = true;
                }
            }
        }
        if !shown_awake {
            self.status.set_dyn_awake(false);
        }
    }

    /// Applies, now, everything that has arrived (Content's transactions among it), as the loop
    /// does after the programs' requests: a program's request that must follow what Content asked
    /// before it (a scene read after an undo Content asked for) calls this first.
    pub fn apply_arrived(&mut self) {
        self.on_mail();
    }

    /// Applies everything that arrived. Also called at the head of `compose` (C4 step 1).
    pub(crate) fn on_mail(&mut self) {
        let mut any = false;
        while let Some(txn) = self.links.txn_rx.recv() {
            self.apply_txn(txn);
            any = true;
        }
        while let Some(ev) = self.links.dyn_evt.recv() {
            match ev {
                DynEvent::Awake => {
                    for ws in self.shell.workspaces.iter_mut() {
                        if ws.dynamics != DynState::Off {
                            ws.dynamics = DynState::Awake;
                            for &v in &ws.shown_by {
                                let o = self.shell.views[v as usize].output as usize;
                                self.outputs[o].dirty = true;
                            }
                        }
                    }
                    self.status.set_dyn_awake(true);
                }
                DynEvent::Settled => self.dynamics_settled(),
                DynEvent::Area(change) => {
                    if let Some(ContentRef::Native(item)) = self
                        .shell
                        .placements
                        .content
                        .get(change.row as usize)
                        .copied()
                    {
                        self.links.ui_tx.send(UiEvent::Area { item, change });
                    }
                }
                DynEvent::Membership(change) => {
                    if let Some(ContentRef::Native(item)) = self
                        .shell
                        .placements
                        .content
                        .get(change.row as usize)
                        .copied()
                    {
                        self.links
                            .ui_tx
                            .send(UiEvent::AreaMembership { item, change });
                    }
                }
                DynEvent::Scale { row, scale } => self.set_area_scale(row, scale),
                DynEvent::Removed { rows } => self.bodies_removed(&rows),
                DynEvent::Placed { batch, rows } => {
                    self.batch_placed(batch, &rows);
                }
                _ => {}
            }
            any = true;
        }
        any |= self.on_uploads();
        any |= self.on_splat_results();
        while let Some(mut done) = self.links.raster_rx.recv() {
            if done.set == crate::text::exact::TITLE_SET {
                #[cfg(feature = "measure")]
                {
                    self.text.stats.title_worker_ns += done.worker_ns;
                }
                self.titles_shaped(std::mem::take(&mut done.titles));
                any = true;
                continue;
            }
            for &row in &done.rows {
                let bounds = self.row_text_bounds(row);
                self.damage_row(row, &bounds);
            }
            if done.rows.is_empty()
                && let Some(out) = self.outputs.first_mut()
            {
                out.dirty = true;
            }
            self.text.raster_done(done);
            any = true;
        }
        if !self.scroll_events.is_empty() {
            self.flush_scroll_events();
        }
        any |= self.spins_due();
        any |= self.fades_due();
        any |= self.row_slides_due();
        any |= self.eases_due();
        any |= self.area_bodies_due();
        any |= self.area_targets_due();
        any |= self.player_area_jumps_due();
        self.subject_due();
        if any {
            self.status
                .text_quiet
                .store(self.text.is_quiet(), Ordering::Relaxed);
            self.arm_dirty(now_ns());
        }
    }

    /// Notes that a scroller's offset changed; reported once per turn, newest offset only.
    pub(crate) fn queue_scroll_event_pub(&mut self, item: ItemId, slot: u32) {
        self.queue_scroll_event(item, slot);
    }

    fn queue_scroll_event(&mut self, item: ItemId, slot: u32) {
        if !self.scroll_events.contains(&(item, slot)) {
            self.scroll_events.push((item, slot));
        }
    }

    /// Reports the newest offset of every scroller that moved (coalesced: one event per node).
    pub(crate) fn flush_scroll_events(&mut self) {
        for k in 0..self.scroll_events.len() {
            let (item, slot) = self.scroll_events[k];
            if let Some(s) = self.nodes.scroller(slot) {
                self.links.ui_tx.send(UiEvent::Scroll {
                    item,
                    slot,
                    offset: s.offset,
                });
            }
        }
        self.scroll_events.clear();
    }

    fn row_text_bounds(&self, row: Row) -> crate::geom::Rect {
        let h = self.shell.placements.half_ext[row as usize];
        crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1])
    }

    /// A hit map no press can be tested against any more goes back to Content (G5 for maps).
    pub(crate) fn retire_hit_map(&mut self, map: Arc<lince_wire::HitMap>) {
        self.retire_to_content(FreeMsg::Hit(map));
    }

    /// Queues something for Content until the frames that may still use it have completed.
    fn retire_to_content(&mut self, msg: FreeMsg) {
        let last = self.gfx.last_submitted();
        if last <= self.last_completed {
            self.links.free_tx.send(msg);
        } else {
            self.content_retire.push_back((last, msg));
        }
    }

    /// Applies one transaction whole (C4 step 1): swaps chunk ranges, patches draw lists,
    /// writes inner shadows, derives damage. O(updates).
    fn apply_txn(&mut self, mut txn: Box<Txn>) {
        for d in &txn.font_defs {
            self.text.define_font(d.font_inst, d.face, d.size);
        }
        for d in &txn.glyph_defs {
            self.text.define_glyph(
                d.slot,
                GlyphMeta {
                    face: d.face,
                    gid: d.gid,
                    g_local: d.g_local,
                },
            );
        }
        if !txn.glyph_defs.is_empty() {
            let slots: Vec<u32> = txn.glyph_defs.iter().map(|d| d.slot).collect();
            self.text.ensure_curves(&slots, &mut self.raster_scratch);
        }
        if !txn.access.is_empty() {
            self.access_clicks(&txn.access);
        }
        if !txn.shell.is_empty() {
            self.status
                .content_requests
                .fetch_add(txn.shell.len() as u64, Ordering::Relaxed);
        }
        for req in txn.shell.drain(..) {
            match req {
                ShellRequest::SetEdges { owner, edges } => self.set_edges_of(owner, &edges),
                ShellRequest::SetOverlay {
                    owner,
                    workspace,
                    shapes,
                } => self.set_overlay_of(owner, workspace, shapes),
                ShellRequest::NeedBlock => self.grant_block(),
                ShellRequest::Spawn {
                    owner,
                    batch,
                    rows,
                    mode,
                } => self.spawn_cards(owner, batch, &rows, &mode),
                ShellRequest::Despawn { owner, keys } => self.despawn_cards(owner, &keys),
                ShellRequest::Reorder { owner, rows } => self.reorder_cards(owner, &rows),
                ShellRequest::Arrange { owner, arrangement } => {
                    self.arrange_cards(owner, arrangement)
                }
                ShellRequest::KanbanArea {
                    owner,
                    area,
                    exclude_right_edge,
                    oriented,
                } => self.set_kanban_area(owner, *area, exclude_right_edge, oriented),
                ShellRequest::Areas { owner, areas } => {
                    self.clear_kanban_edge(owner);
                    self.set_owner_areas(owner, &areas);
                }
                ShellRequest::SetSummary {
                    item,
                    title,
                    colour,
                } => self.set_card_summary(item, title, colour),
                ShellRequest::Cover {
                    item,
                    output,
                    rect,
                    layer,
                } => self.cover(item, output, rect, layer),
                ShellRequest::Visible { item, visible } => self.set_visible(item, visible),
                ShellRequest::Popup {
                    popup,
                    anchor,
                    slot,
                    rect,
                    size,
                    side,
                    layer,
                } => self.open_popup(popup, anchor, slot, rect, size, side, layer),
                ShellRequest::ClosePopup { popup } => self.close_popup(popup),
                ShellRequest::SetEditMode(on) => self.set_edit_mode(on),
                ShellRequest::Dismiss { item } => self.dismiss(item),
                ShellRequest::Modal { item, on } => {
                    self.screen.modal = if on {
                        Some(item)
                    } else {
                        self.screen.modal.filter(|&m| m != item)
                    }
                }
                ShellRequest::CaptureKeys { item, on } => {
                    self.screen.capture = if on {
                        Some(item)
                    } else {
                        self.screen.capture.filter(|&m| m != item)
                    }
                }
                ShellRequest::Declare {
                    item,
                    workspace,
                    pose,
                    size,
                    layer,
                } => self.declare_item(item, workspace, pose, size, layer),
                ShellRequest::DeclareBeside {
                    item,
                    beside,
                    workspace,
                    pose,
                    size,
                    layer,
                } => self.declare_item_beside(item, beside, workspace, pose, size, layer),
                ShellRequest::Reveal {
                    item,
                    trigger,
                    hide_ms,
                } => self.set_reveal(item, trigger, hide_ms),
                ShellRequest::Pin { item, pin } => self.set_item_pin(item, pin),
                ShellRequest::Fill { item, fill } => self.set_item_fill(item, fill),
                ShellRequest::Layer { item, layer } => self.set_layer(item, layer),
                ShellRequest::Camera { item, op } => self.camera_op_for(item, op),
                ShellRequest::Explain { item, query } => {
                    let row = self
                        .item_row(item)
                        .unwrap_or(crate::shell::placements::NO_ROW);
                    self.links.dyn_cmd.send(DynCmd::Explain { row, query });
                }
                ShellRequest::Tooltip {
                    item,
                    anchor,
                    node,
                    slot,
                    rect,
                    size,
                    anchored,
                } => self.show_tooltip(item, anchor, node, slot, rect, size, anchored),
                ShellRequest::Image {
                    slot,
                    width,
                    height,
                    pixels,
                } => self.request_image(slot, width, height, pixels),
                ShellRequest::DropImage { slot } => self.drop_image(slot),
                ShellRequest::ScaleView { slot, view, timing } => {
                    self.show_scale_view(slot, view, timing)
                }
                ShellRequest::Stream { slot, source } => self.attach_stream(slot, source),
                ShellRequest::EffectPreview {
                    slot,
                    item,
                    source,
                    steps,
                    size,
                    frozen,
                    report,
                } => {
                    self.show_embedded_effect(slot, item, &source, steps, size, frozen, report);
                }
                ShellRequest::FrameRequest { item } => self.request_frame(item),
                ShellRequest::WatchPresentation { item, stamp } => {
                    if let Some(row) = self.item_row(item) {
                        self.frames.watch(item, txn.turn, stamp);
                        // A coalesced text update can leave an otherwise
                        // idle output without damage for the watched turn.
                        // Schedule a draw. Only on_presented can answer it.
                        let bounds = self.row_text_bounds(row);
                        self.damage_row(row, &bounds);
                    }
                }
                ShellRequest::Remove { items } => self.remove_items(&items),
                ShellRequest::Highlight { target } => self.set_highlight(target),
                ShellRequest::HideTooltip => self.hide_tooltips(),
                ShellRequest::FilePicker {
                    picker,
                    requester,
                    name,
                    mode,
                    scope,
                    keep,
                } => self.open_file_picker(picker, requester, name, mode, scope, keep),
                ShellRequest::FilePicked { picker, paths } => self.file_picked(picker, paths),
                ShellRequest::FilePickerClosed { picker } => self.close_file_picker(picker),
                ShellRequest::DragOut {
                    item,
                    node,
                    offer,
                    actions,
                } => self.drag_out(item, node, offer, actions),
                ShellRequest::TrialHud { owner, panel } => self.trial_hud(owner, panel),
                ShellRequest::MountWindow { window, turn } => self.mount_window(window, turn),
                ShellRequest::CloseWindows { windows } => self.close_windows(&windows),
                ShellRequest::Gate { allow } => self.set_gate(allow),
                ShellRequest::PinToWindow {
                    item,
                    window,
                    anchor,
                    offset,
                } => self.pin_to_window(item, window, anchor, offset),
                ShellRequest::Preview {
                    item,
                    key,
                    slot,
                    rect,
                    clip,
                    workspace,
                } => self.set_preview(item, key, slot, rect, clip, workspace),
                ShellRequest::PreviewPart { item, key, part } => {
                    self.set_preview_part(item, key, part)
                }
                ShellRequest::Hole {
                    item,
                    workspace,
                    part,
                } => self.set_hole(item, workspace, part),
                ShellRequest::PreviewDrag {
                    item,
                    node,
                    carry,
                    follower,
                } => self.preview_drag(item, node, carry, follower),
                ShellRequest::TabStrip {
                    item,
                    group,
                    height,
                } => self.set_tab_strip(item, group, height),
                ShellRequest::Activate { target } => self.activate(target),
                ShellRequest::JoinTile { members, into } => self.join_tile(&members, into),
                ShellRequest::CardAnchors { owner, points } => {
                    self.set_card_anchors(owner, &points)
                }
                ShellRequest::SetSelection { id, mimes } => {
                    self.set_native_selection(false, id, mimes)
                }
                ShellRequest::SetPrimary { id, mimes } => {
                    self.set_native_selection(true, id, mimes)
                }
                ShellRequest::SelectionData { id, mime, data } => {
                    self.selection_data(id, &mime, data)
                }
                ShellRequest::Paste { item, seq, mimes } => self.paste(false, item, seq, &mimes),
                ShellRequest::PastePrimary { item, seq, mimes } => {
                    self.paste(true, item, seq, &mimes)
                }
                ShellRequest::ItemRecord { item, record } => self.set_item_record(item, record),
                ShellRequest::Select { items } => self.select_items(&items),
                ShellRequest::Subject { item } => self.set_subject(item),
                ShellRequest::Command { command } => {
                    if !self.run_command(command) {
                        self.counters.requests_ignored += 1;
                    }
                }
                _ => self.counters.requests_ignored += 1,
            }
        }
        let mut updates = std::mem::take(&mut txn.items);
        for upd in updates.drain(..) {
            let Some(row) = self.item_row(upd.item) else {
                continue;
            };
            self.hold_back_scrolls(upd.item, &upd.props);
            let mut scrolled = false;
            for p in &upd.props {
                let Stage {
                    nodes,
                    tables,
                    items,
                    seat,
                    ..
                } = self;
                let mut write = |s: u32, v: InnerGpu| tables.inners.write(s, v);
                match *p {
                    PropPatch::Add {
                        slot,
                        parent,
                        xf,
                        flags,
                        opacity,
                    } => {
                        nodes.add(slot, upd.item, row, parent, xf, flags, opacity, &mut write);
                        items[upd.item as usize].inner_slots.push(slot);
                    }
                    PropPatch::SetLocal { slot, xf } => {
                        nodes.set_local(slot, xf, &mut write);
                        self.shell.spins.forget(slot);
                        self.shell.eases.forget(slot);
                    }
                    PropPatch::Spin {
                        slot,
                        xf,
                        pivot,
                        rate,
                        epoch,
                        radius,
                        step_px,
                        upright,
                    } => {
                        self.shell.eases.forget(slot);
                        self.set_spin(
                            upd.item, slot, xf, pivot, rate, epoch, radius, step_px, upright,
                        );
                    }
                    PropPatch::Ease {
                        slot,
                        from,
                        to,
                        opacity,
                        omega,
                        epoch,
                        reach,
                    } => self.set_ease(upd.item, slot, from, to, opacity, omega, epoch, reach),
                    PropPatch::SetOpacity { slot, opacity } => {
                        nodes.set_opacity(slot, opacity, &mut write)
                    }
                    PropPatch::Remove { slot } => {
                        nodes.remove(slot);
                        self.shell.spins.forget(slot);
                        self.shell.eases.forget(slot);
                        items[upd.item as usize].inner_slots.retain(|&s| s != slot);
                        self.retire_to_content(FreeMsg::Inner(slot));
                    }
                    PropPatch::AddClip {
                        slot,
                        node,
                        rect,
                        radii,
                        parent,
                    } => {
                        let kind = u32::from(radii.iter().any(|&r| r > 0.0));
                        tables.clips.write(
                            slot,
                            ClipGpu {
                                rect,
                                radii,
                                node,
                                parent,
                                kind,
                                mask: 0,
                            },
                        );
                        seat.clips.insert(slot, (node, rect, radii));
                    }
                    PropPatch::RemoveClip { slot } => {
                        self.seat.clips.remove(&slot);
                        self.retire_to_content(FreeMsg::Clip(slot));
                    }
                    PropPatch::Scroll {
                        slot,
                        viewport,
                        content,
                    } => {
                        let before = nodes.scroller(slot).map(|s| s.offset);
                        nodes.set_scroller(slot, viewport, content, &mut write);
                        let after = nodes.scroller(slot).map(|s| s.offset);
                        if before.is_some() && after != before {
                            scrolled = true;
                            self.queue_scroll_event(upd.item, slot);
                        }
                    }
                    PropPatch::ScrollPainted { slot, rect } => {
                        nodes.update_scroller(slot, |s| s.painted = rect, &mut write);
                    }
                    PropPatch::ScrollAdjust { slot, at, delta } => {
                        if nodes
                            .update_scroller(
                                slot,
                                |s| {
                                    if at < s.offset[1] {
                                        s.offset[1] += delta
                                    }
                                },
                                &mut write,
                            )
                            .is_some()
                        {
                            scrolled = true;
                            self.queue_scroll_event(upd.item, slot);
                        }
                    }
                    PropPatch::ScrollStickEnd { slot, on } => {
                        let moved = nodes.update_scroller(
                            slot,
                            |s| {
                                s.stick_end = on;
                                if on {
                                    s.offset = s.max_offset();
                                }
                            },
                            &mut write,
                        );
                        if moved.is_some() {
                            scrolled = true;
                            self.queue_scroll_event(upd.item, slot);
                        }
                    }
                    PropPatch::ScrollTo { slot, rect } => {
                        let moved = nodes.update_scroller(
                            slot,
                            |s| {
                                for k in 0..2 {
                                    let (lo, len, view) = (rect[k], rect[k + 2], s.viewport[k + 2]);
                                    if lo < s.offset[k] {
                                        s.offset[k] = lo;
                                    } else if lo + len > s.offset[k] + view {
                                        s.offset[k] = lo + len - view;
                                    }
                                }
                            },
                            &mut write,
                        );
                        if moved.is_some() {
                            scrolled = true;
                            self.queue_scroll_event(upd.item, slot);
                        }
                    }
                }
            }
            if scrolled {
                let bounds = self.row_text_bounds(row);
                self.damage_row(row, &bounds);
            }
            if !upd.props.is_empty() {
                self.anchors_follow(upd.item);
            }
            let it = &mut self.items[upd.item as usize];
            if upd.size_serial != 0 {
                it.size_serial_drawn = upd.size_serial;
            }
            let natural = upd.natural;
            if natural.is_some() {
                it.natural = natural;
            }
            if let Some(opaque) = upd.opaque {
                self.items[upd.item as usize].opaque = opaque;
                self.shell
                    .mark_placements_changed(self.shell.placements.workspace[row as usize]);
            }
            if let Some(map) = upd.hit {
                self.push_hit_map(upd.item, map, txn.turn);
            }
            self.note_image_chunks(upd.item, &upd.chunks);
            let (mut rebuilt, mut summary, mut slots) = (false, false, Vec::new());
            for patch in upd.chunks {
                match self.apply_chunk_patch(upd.item, row, patch) {
                    Some(TextPatched::Summary) => summary = true,
                    Some(TextPatched::Chunk(slot)) => slots.push(slot),
                    None => rebuilt = true,
                }
            }
            for band in upd.bands {
                if let Some(chunk) = self.items[upd.item as usize]
                    .chunks
                    .get_mut(band.slot as usize)
                    && chunk.range == band.range
                {
                    chunk.band = Some(band);
                }
            }
            if !rebuilt && (summary || !slots.is_empty()) {
                self.ensure_text(
                    upd.item,
                    TextScope::Patched {
                        summary,
                        slots: &slots,
                    },
                );
            }
            if let Some(n) = natural {
                self.card_natural_size(upd.item, n);
            }
            self.items[upd.item as usize].serial += 1;
        }
        txn.items = updates;
        self.apply_txn_input(&txn);
        self.button_reply.answered(txn.covers_input, txn.turn);
        self.covers_input = self.covers_input.max(txn.covers_input);
        self.covers_turn = self.covers_turn.max(txn.turn);
        self.counters.txns_applied += 1;
        #[cfg(feature = "measure")]
        {
            self.txns_since_frame += 1;
        }
        self.status.txns.fetch_add(1, Ordering::Relaxed);
        self.send_raster_requests();
        txn.clear();
        self.links.free_tx.send(FreeMsg::Txn(txn));
    }

    /// Applies one chunk patch. Returns the chunk replaced in place, whose glyphs the caller
    /// ensures with the rest of the update's (DR-49); `None` when the lists that show the item are
    /// rebuilt instead.
    fn apply_chunk_patch(
        &mut self,
        item_id: ItemId,
        row: Row,
        patch: ChunkPatch,
    ) -> Option<TextPatched> {
        let wsi = self.shell.placements.workspace[row as usize] as usize;
        let item = &mut self.items[item_id as usize];
        let (new_bounds, old_bounds);
        let mut old: Option<Chunk> = None;
        let rebuild;
        let patched;
        match patch {
            ChunkPatch::Summary {
                range,
                bounds,
                flags,
                glyph_uses,
            } => {
                patched = TextPatched::Summary;
                if let Some(tails) = &mut self.summary_tails {
                    tails.publish(item_id, range, flags, |out| {
                        self.gfx.read_prims(range.block, range.first, out)
                    });
                }
                let new = Chunk {
                    range,
                    kind: ChunkKind::Prims,
                    bounds,
                    flags,
                    glyph_uses,
                    generation: item.serial as u32 + 1,
                    band: None,
                };
                new_bounds = bounds;
                old = item.summary_chunk.replace(new);
                old_bounds = old.as_ref().map(|c| c.bounds);
                if old.is_none() {
                    self.status.summaries.fetch_add(1, Ordering::Relaxed);
                }
                let mut patched_all = old.is_some() && !self.cfg.pack_summaries;
                if patched_all {
                    for &span in &item.spans {
                        if span.level == Lod::Summary {
                            patched_all &= self.lists[span.view as usize].patch(
                                span,
                                0,
                                DrawCmd::quads(range.block, range.first, range.count),
                                bounds,
                            );
                            self.counters.chunk_patches += 1;
                        }
                    }
                }
                rebuild = !patched_all;
            }
            ChunkPatch::Replace {
                slot,
                range,
                bounds,
                flags,
                glyph_uses,
            } => {
                patched = TextPatched::Chunk(slot);
                new_bounds = bounds;
                let generation = item.serial as u32 + 1;
                match item.chunks.get_mut(slot as usize) {
                    Some(c) => {
                        old = Some(std::mem::replace(
                            c,
                            Chunk {
                                range,
                                kind: ChunkKind::Prims,
                                bounds,
                                flags,
                                glyph_uses,
                                generation,
                                band: None,
                            },
                        ));
                        old_bounds = old.as_ref().map(|c| c.bounds);
                        let mut patched_all = true;
                        for &span in &item.spans {
                            if span.level == Lod::Live {
                                patched_all &= self.lists[span.view as usize].patch(
                                    span,
                                    slot,
                                    DrawCmd::quads(range.block, range.first, range.count),
                                    bounds,
                                );
                                self.counters.chunk_patches += 1;
                            }
                        }
                        rebuild = !patched_all
                            || old.as_ref().is_some_and(|o| {
                                (o.flags ^ flags) & lince_wire::chunk_flags::OVER_EFFECT != 0
                            });
                    }
                    None => {
                        item.chunks.push(Chunk {
                            range,
                            kind: ChunkKind::Prims,
                            bounds,
                            flags,
                            glyph_uses,
                            generation,
                            band: None,
                        });
                        old_bounds = None;
                        rebuild = true;
                    }
                }
            }
            ChunkPatch::Insert {
                at,
                range,
                bounds,
                flags,
                glyph_uses,
            } => {
                patched = TextPatched::Chunk(at);
                new_bounds = bounds;
                old_bounds = None;
                let at = (at as usize).min(item.chunks.len());
                item.chunks.insert(
                    at,
                    Chunk {
                        range,
                        kind: ChunkKind::Prims,
                        bounds,
                        flags,
                        glyph_uses,
                        generation: item.serial as u32 + 1,
                        band: None,
                    },
                );
                rebuild = true;
            }
            ChunkPatch::Remove { slot } => {
                patched = TextPatched::Chunk(slot);
                new_bounds = crate::geom::Rect::EMPTY;
                if (slot as usize) < item.chunks.len() {
                    old = Some(item.chunks.remove(slot as usize));
                }
                old_bounds = old.as_ref().map(|c| c.bounds);
                rebuild = true;
            }
        }
        if rebuild && let Some(ws) = self.shell.workspaces.get(wsi) {
            for &v in &ws.shown_by {
                self.shell.views[v as usize].list_dirty = true;
            }
        }
        let bounds = old_bounds.map_or(new_bounds, |o| o.union(&new_bounds));
        if !self.shell.placements.hidden(row) {
            self.damage_row(row, &bounds);
        }
        if let Some(c) = old {
            self.retire_to_content(FreeMsg::Chunk {
                range: c.range,
                glyph_uses: c.glyph_uses,
            });
        }
        (!rebuild).then_some(patched)
    }

    /// C6.5 `ensure_text` for one item, in every view that shows it: the exact sets of its
    /// resting text; the ladder sets of text that scales or glides (or of all text, when the
    /// ladder path is forced for measurement); and a wait for glyphs whose curves are not built.
    pub(crate) fn ensure_item_text(&mut self, item_id: ItemId) {
        self.ensure_text(item_id, TextScope::All);
    }

    /// [`Stage::ensure_item_text`] for the chunks `scope` names: all of the item's, or the ones a
    /// transaction replaced in place, whose glyphs are the only new ones (DR-49). O(the glyphs of
    /// those chunks × the views that show the item).
    fn ensure_text(&mut self, item_id: ItemId, scope: TextScope<'_>) {
        use crate::scene::types::view_flags;
        let item = &self.items[item_id as usize];
        let row = item.row;
        let wsi = self.shell.placements.workspace[row as usize] as usize;
        let Some(ws) = self.shell.workspaces.get(wsi) else {
            return;
        };
        let force_ladder = self.cfg.text_mode == TextMode::Ladder;
        let gliding = self.shell.placements.motion_flags[row as usize]
            & (root_flags::GLIDE | root_flags::SCALING)
            != 0;
        let item_scale = self.shell.placements.resolved[row as usize].scale;
        let (summary, slots) = match scope {
            TextScope::All => (true, None),
            TextScope::Patched { summary, slots } => (summary, Some(slots)),
        };
        let count = slots.map_or(item.chunks.len(), <[u32]>::len);
        let uses_of = |i: usize| match slots {
            None => item.chunks[i].glyph_uses.as_ref(),
            Some(s) => item
                .chunks
                .get(s[i] as usize)
                .and_then(|c| c.glyph_uses.as_ref()),
        };
        let summary_uses = item
            .summary_chunk
            .as_ref()
            .and_then(|c| c.glyph_uses.as_ref())
            .filter(|_| summary);
        for &v in &ws.shown_by {
            let view = &self.shell.views[v as usize];
            let view_moving = view.gpu_flags & view_flags::SCALING != 0
                || (view.gpu_flags & view_flags::MOVING != 0 && view.camera.rot != 0.0);
            if let Some(uses) = summary_uses {
                self.text.ensure(
                    view.label_ctx,
                    uses,
                    row,
                    &mut self.tables.exact_base,
                    &mut self.tables.raster_entries,
                    &mut self.raster_scratch,
                );
                if gliding || force_ladder {
                    self.text.ensure_ladder(
                        view.px_per_logical,
                        uses,
                        row,
                        &mut self.tables.ladder_base,
                        &mut self.tables.raster_entries,
                        &mut self.raster_scratch,
                    );
                }
            }
            for i in 0..count {
                let Some(uses) = uses_of(i) else {
                    continue;
                };
                if view.exact_ctx != crate::scene::types::NONE {
                    self.text.ensure(
                        view.exact_ctx,
                        uses,
                        row,
                        &mut self.tables.exact_base,
                        &mut self.tables.raster_entries,
                        &mut self.raster_scratch,
                    );
                }
                if gliding || view_moving || force_ladder {
                    let scale = view.px_per_unit() as f32 * item_scale;
                    self.text.ensure_ladder(
                        scale,
                        uses,
                        row,
                        &mut self.tables.ladder_base,
                        &mut self.tables.raster_entries,
                        &mut self.raster_scratch,
                    );
                } else if view.gpu_flags & view_flags::PREVIEW_TEXT != 0 {
                    let scale = view.px_per_unit() as f32 * item_scale;
                    self.text.ensure_ladder_from(
                        crate::text::exact::PREVIEW_MIN_PPEM,
                        scale,
                        uses,
                        row,
                        &mut self.tables.ladder_base,
                        &mut self.tables.raster_entries,
                        &mut self.raster_scratch,
                    );
                }
            }
        }
        let waits = summary_uses
            .into_iter()
            .chain((0..count).filter_map(uses_of))
            .any(|u| {
                u.iter()
                    .any(|(_, slots)| slots.iter().any(|&s| !self.text.has_curves(s)))
            });
        if waits {
            self.text.wait_for_curves(row);
        }
    }

    /// The ladder sets a view needs while its scale changes (C6.5: when `SCALING` begins, and at
    /// every bucket the zoom crosses): its visible Live text. O(visible text chunks); runs only
    /// when the zoom enters a new half-octave.
    pub(crate) fn ensure_view_ladder(&mut self, vi: u32) {
        let view = &self.shell.views[vi as usize];
        let key = (2.0 * view.px_per_unit().log2()).round() as i32;
        if view.ladder_key == Some(key) {
            return;
        }
        self.shell.views[vi as usize].ladder_key = Some(key);
        for k in 0..self.shell.views[vi as usize].visible.len() {
            let r = self.shell.views[vi as usize].visible[k];
            if r.occluded || r.lod != lince_wire::Lod::Live {
                continue;
            }
            if let ContentRef::Native(item) = self.shell.placements.content[r.row as usize] {
                self.ensure_item_text(item);
            }
        }
    }

    /// The exact sets a view's visible Live text needs at its context (C6.5 "kind = Exact: when
    /// v.SCALING clears"; DR-50): run when the view's exact context changes. O(visible text
    /// chunks).
    pub(crate) fn ensure_view_exact(&mut self, vi: u32) {
        for k in 0..self.shell.views[vi as usize].visible.len() {
            let r = self.shell.views[vi as usize].visible[k];
            if r.occluded || r.lod != lince_wire::Lod::Live {
                continue;
            }
            if let ContentRef::Native(item) = self.shell.placements.content[r.row as usize] {
                self.ensure_item_text(item);
            }
        }
    }

    pub(crate) fn send_raster_requests(&mut self) {
        if self.raster_scratch.is_empty() {
            return;
        }
        for req in self.raster_scratch.drain(..) {
            self.links.raster_tx.send(req);
            self.status.raster_requests.fetch_add(1, Ordering::Relaxed);
        }
        self.status.text_quiet.store(false, Ordering::Relaxed);
    }

    /// A Stage-owned arena range is no longer drawn: freed once the frames that may still read it
    /// have completed (G5).
    pub(crate) fn retire_stage_range(&mut self, range: ArenaRange) {
        let last = self.gfx.last_submitted();
        if last <= self.last_completed {
            self.arena_alloc.free(range);
        } else {
            self.stage_retire.push_back((last, range));
        }
    }

    /// Content's arena is full: create a block and hand it over.
    fn grant_block(&mut self) {
        match self.gfx.new_block() {
            Ok((index, grant)) => self.links.ui_tx.send(UiEvent::Block { index, grant }),
            Err(_) => self.counters.frames_skipped += 1,
        }
    }

    /// Clears `GLIDE` on rows that have rested for 150 ms and damages their bounds once.
    /// O(gliding rows); runs at most every 150 ms.
    pub(crate) fn settle(&mut self, now: Ns) {
        if self.gliding.is_empty() {
            return;
        }
        self.counters.settle_scans += 1;
        let mut outputs_with_glide = 0u32;
        let mut k = 0;
        while k < self.gliding.len() {
            let row = self.gliding[k];
            let i = row as usize;
            if now.saturating_sub(self.shell.placements.last_move_ns[i]) >= thresholds::SETTLE_NS {
                self.shell.placements.motion_flags[i] &= !root_flags::GLIDE;
                self.shell
                    .mark_placements_changed(self.shell.placements.workspace[i]);
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                let bounds = self.row_text_bounds(row);
                self.damage_row(row, &bounds);
                self.gliding.swap_remove(k);
            } else {
                if let Some(ws) = self
                    .shell
                    .workspaces
                    .get(self.shell.placements.workspace[i] as usize)
                {
                    for &v in &ws.shown_by {
                        outputs_with_glide |= 1 << self.shell.views[v as usize].output;
                    }
                }
                k += 1;
            }
        }
        self.schedule_settle(now, outputs_with_glide);
    }

    /// While rows glide, one wake 150 ms ahead on the outputs that show them keeps the settle
    /// scan coming even if nothing else causes frames. An output that shows no gliding row
    /// gets no timer (I4).
    pub(crate) fn schedule_settle(&mut self, now: Ns, outputs: u32) {
        if self.gliding.is_empty() || outputs == 0 {
            return;
        }
        self.next_glide_scan = now + thresholds::SETTLE_NS;
        for o in 0..self.outputs.len() {
            if outputs & (1 << o) != 0 {
                let action = self.outputs[o]
                    .clock
                    .request_wake(now, self.next_glide_scan);
                set_timer(&self.outputs[o].timer, action);
            }
        }
    }

    fn report(&mut self) -> StageReport {
        self.gfx.wait_idle();
        for slot in 0..FRAME_SLOTS {
            if let Some(f) = self.in_flight[slot].take() {
                if let Some(fd) = &f.fd {
                    let _ = epoll::delete(&self.epoll, fd);
                }
                self.frame_completed(f.serial, slot, f.output, f.class, f.predicted_ns);
            }
        }
        #[cfg(feature = "measure")]
        let mut inputs = self.inputs.to_vec();
        #[cfg(feature = "measure")]
        inputs.extend(self.pending_inputs.iter().copied());
        StageReport {
            outputs: self.outputs.iter().map(|o| o.desc.clone()).collect(),
            #[cfg(feature = "measure")]
            frames: self.outputs.iter().map(|o| o.recs.to_vec()).collect(),
            #[cfg(feature = "measure")]
            populations: self
                .spatial
                .worlds
                .iter()
                .filter_map(spatial::WorldScene::population_report)
                .collect(),
            frame_totals: self.outputs.iter().map(|o| o.recent.total()).collect(),
            #[cfg(feature = "measure")]
            inputs,
            counters: self.counters,
            text: self.text.stats,
            wakes_sent_to_stage: self.links.wake.wakes_sent(),
            host: self.host.stats(),
            #[cfg(feature = "measure")]
            overruns: std::mem::take(&mut self.overruns),
            queue_priority: self
                .gfx
                .gpu()
                .map_or_else(|| "none".to_string(), |g| g.info().queue_priority.clone()),
        }
    }

    /// A submitted frame's completion, watched through its sync file `fd`, or on the frames'
    /// timeline when `None` (render's DR-60).
    pub(crate) fn register_fence(
        &mut self,
        slot: usize,
        fd: Option<OwnedFd>,
        serial: u64,
        output: usize,
        class: FrameClass,
        predicted_ns: u32,
    ) {
        let Some(fd) = fd else {
            self.in_flight[slot] = Some(InFlight {
                fd: None,
                serial,
                output,
                class,
                predicted_ns,
            });
            return;
        };
        match epoll::add(
            &self.epoll,
            &fd,
            epoll::EventData::new_u64(TOK_FENCE + slot as u64),
            epoll::EventFlags::IN,
        ) {
            Ok(()) => {
                self.in_flight[slot] = Some(InFlight {
                    fd: Some(fd),
                    serial,
                    output,
                    class,
                    predicted_ns,
                })
            }
            Err(_) => {
                self.gfx.wait_idle();
                self.frame_completed(serial, slot, output, class, predicted_ns);
            }
        }
    }

    pub(crate) fn config(&self) -> StageConfig {
        self.cfg
    }
}

#[cfg(test)]
mod tests {
    use super::{ButtonReply, Sweep};

    #[test]
    fn a_damaged_same_turn_reuses_slack_only_under_full_redraw_pressure() {
        use super::{ArmCtx, FrameClass, OutputDesc, OutputState, TimerAction};
        use rustix::time::{TimerfdClockId, TimerfdFlags, timerfd_create};

        const P: u64 = 16_666_667;
        let desc = OutputDesc {
            name: "flat".into(),
            width: 1600,
            height: 900,
            period_ns: P,
            scale: 1.0,
            phase: Some(100 * P),
            present_latency_ns: 0,
            needs_present_wait: false,
            reports_presentation: true,
            shows_at_once_when_idle: false,
        };
        let timer = timerfd_create(TimerfdClockId::Monotonic, TimerfdFlags::CLOEXEC).unwrap();
        let mut out = OutputState::new(&desc, timer, false);
        out.flipped_turn = 37;
        let mut ctx = ArmCtx {
            now: 100 * P,
            class: FrameClass::FullFlat,
            orbit_phase: None,
            governor_predicted: 0,
            other_outputs_cpu: 0,
            gpu_free_at: 0,
            paced_until: 0,
        };
        let action = out.clock.on_damage(&ctx);
        let TimerAction::Set(late) = action else { panic!("unarmed redraw") };
        let target = out.clock.target();
        let mut button = ButtonReply::default();
        button.sent(1, ctx.now);
        out.damage.add_full();
        assert_eq!(out.ready_turn(&ctx, action, 37, button), action);
        // After the first missed full redraw, a follow-up scroll can use
        // the remaining time without waiting for the safety margin to max out.
        let initial = out.clock.clone();
        out.clock.lead.record_flip(true);
        out.clock.lead.record_late_gpu(FrameClass::Partial, 6_700_000);
        assert_eq!(out.ready_turn(&ctx, action, 37, button), action);
        out.clock.lead.record_late_gpu(ctx.class, 6_700_000);
        assert_eq!(
            out.ready_turn(&ctx, action, 37, button),
            TimerAction::Set(ctx.now + P / 4)
        );
        assert_eq!(out.clock.target(), target);
        assert!(!out.ready_pixels(37, FrameClass::Partial));
        assert!(!out.ready_pixels(37, FrameClass::Spatial));
        for _ in 0..60 {
            out.clock.lead.record_gpu(ctx.class, 1_000_000);
        }
        assert!(!out.ready_pixels(37, ctx.class));
        out.clock = initial;
        for _ in 0..4 {
            out.clock.lead.record_flip(true);
        }
        assert_eq!(out.ready_turn(&ctx, action, 37, button), action);
        out.clock.lead.record_late_gpu(ctx.class, 6_700_000);
        out.damage.current.clear();
        assert_eq!(out.ready_turn(&ctx, action, 37, button), action);
        out.damage.add_full();
        assert_eq!(out.ready_turn(&ctx, action, 36, button), action);
        ctx.class = FrameClass::Partial;
        assert_eq!(out.ready_turn(&ctx, action, 37, button), action);
        ctx.class = FrameClass::FullFlat;
        let until = ctx.now + P / 4;
        assert!(until < late);
        assert_eq!(out.ready_turn(&ctx, action, 37, button), TimerAction::Set(until));
        assert_eq!(out.clock.target(), target);
        assert_eq!(out.ready_turn(&ctx, TimerAction::Keep, 37, button), TimerAction::Keep);
    }

    #[test]
    fn a_pending_same_turn_repaint_reserves_the_parent_slot_without_a_press() {
        use super::{ArmCtx, FrameClass, OutputDesc, OutputState, TimerAction};
        use rustix::time::{TimerfdClockId, TimerfdFlags, timerfd_create};

        const P: u64 = 16_666_667;
        let desc = OutputDesc {
            name: "nested".into(),
            width: 1920,
            height: 1080,
            period_ns: P,
            scale: 1.0,
            phase: Some(100 * P),
            present_latency_ns: P,
            needs_present_wait: false,
            reports_presentation: true,
            shows_at_once_when_idle: true,
        };
        for after_flip in [false, true] {
            let timer = timerfd_create(TimerfdClockId::Monotonic, TimerfdFlags::CLOEXEC).unwrap();
            let mut out = OutputState::new(&desc, timer, false);
            assert!(!out.repeats(0));
            let mut ctx = ArmCtx {
                now: 100 * P,
                class: FrameClass::FullFlat,
                orbit_phase: None,
                governor_predicted: 0,
                other_outputs_cpu: 0,
                gpu_free_at: 0,
                paced_until: 0,
            };
            out.clock.on_damage(&ctx);
            let ts = out.clock.target().unwrap();
            out.clock.frame_submitted(true);
            out.flipped_turn = 37;
            ctx.now = ts + 1_000_000;
            let mut action = out.clock.on_flip(ts, &ctx);
            let TimerAction::Set(late) = action else { panic!("unarmed repaint") };
            let early = ts + P / 4;
            assert!(late > early);
            if after_flip {
                action = out.clock.on_turn_damage(&ctx, true, None);
                assert_eq!(action, TimerAction::Keep);
            }
            let none = ButtonReply::default();
            let next = out.repeats(38);
            let same = out.repeats(37);
            assert_eq!(out.latch_local(&ctx, action, none, false, next, true), action);
            assert_eq!(out.latch_local(&ctx, action, none, false, same, false), action);
            out.damage.current = Default::default();
            assert_eq!(out.latch_local(&ctx, action, none, false, same, true), action);
            out.damage.add_full();
            assert_eq!(
                out.latch_local(&ctx, action, none, false, same, true),
                TimerAction::Set(early)
            );
            assert_eq!(out.clock.target(), Some(ts + P));
            assert!(out.clock.on_timer(early));
        }
    }

    #[test]
    fn native_button_reply_tracks_only_its_first_turn_until_each_flip() {
        let mut reply = ButtonReply::default();
        assert!(!reply.waiting(0, 16));
        reply.sent(7, 100);
        reply.answered(6, 39);
        assert!(reply.waiting(103, 16));
        assert!(!reply.waiting(104, 16));
        assert!(!reply.ready(105, 16, 39));
        reply.answered(8, 40);
        reply.answered(9, 41);
        assert!(reply.ready(107, 16, 39));
        assert!(!reply.ready(108, 16, 40));
        assert!(!reply.ready(132, 16, 39));
        reply.sent(10, 133);
        assert!(!reply.ready(134, 16, 39));
        reply.answered(9, 42);
        assert!(reply.waiting(135, 16));
    }

    #[test]
    fn sweep_goes_back_and_forth_at_constant_speed() {
        let s = Sweep {
            x0: 100.0,
            x1: 500.0,
            speed: 200.0,
            t0: 1_000_000_000,
            phase0: 0.0,
        };
        let at = |secs: f64| s.at(1_000_000_000 + (secs * 1e9) as u64);
        assert_eq!(at(0.0), 100.0);
        assert!((at(1.0) - 300.0).abs() < 1e-6);
        assert!((at(2.0) - 500.0).abs() < 1e-6, "reaches the far end");
        assert!((at(3.0) - 300.0).abs() < 1e-6, "and comes back");
        assert!((at(4.0) - 100.0).abs() < 1e-6);
        assert!((at(4.5) - 200.0).abs() < 1e-6);
        let m = Sweep { phase0: 150.0, ..s };
        assert!((m.at(1_000_000_000) - 250.0).abs() < 1e-6);
        assert_eq!(s.at(0), 100.0);
    }
}

/// What one chunk patch replaced in place, for the text ensure after its update (DR-49).
#[derive(Clone, Copy, Debug)]
enum TextPatched {
    Summary,
    Chunk(u32),
}

/// Which of an item's chunks the text ensure looks at (C6.5).
#[derive(Clone, Copy, Debug)]
enum TextScope<'a> {
    /// All of them and the Summary chunk: a list rebuild, a zoom bucket, a glide.
    All,
    /// Those a transaction replaced in place (DR-49): their glyphs are the only new ones.
    Patched { summary: bool, slots: &'a [u32] },
}
