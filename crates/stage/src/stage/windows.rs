//! Other programs' surfaces and windows on the Stage (design: `04c` C7, `02d` §9.1–9.2,
//! `05c` §1–2). The types the Compositor passes are in [`crate::surfaces`].
//!
//! ```text
//! commit (attach B, ready R)      dmabuf: R joins the epoll set            shm: a worker copies the
//!         │                                                                damaged rows of B into
//!         ▼                                                                the surface's upload
//! R readable / copy done ────────► the window's damage, mapped through     buffer; B is released
//!         │                        its placement; the output arms          at once
//!         ▼
//! latch (compose step 4)          the surface record names B's texture (32 bytes in the shadow
//!         │                       table); the previous dmabuf is released once the last frame
//!         ▼                       that sampled it has completed
//! frame submitted                 FrameDone for surfaces visible on that output (DR-37)
//!         ▼
//! flip                            Presented for the commits that frame showed
//! ```
//!
//! A buffer whose rendering has not finished is never sampled and never waited for: until its
//! fence signals, the previous buffer stays on screen (K2). Programs' surfaces are drawn by
//! `Surface` prims the Stage encodes into its own arena, one per surface of a window's tree,
//! pointing straight at the window's placement (`05c` §1).

use super::Stage;
use crate::geom::Rect;
use crate::gpu::{FrameEncoder, GpuResult, TexCopy, UploadBuffer};
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::scene::types::{Kind, Prim, SurfaceGpu, prim_flags, surface_flags};
use crate::shell::placements::{Authority, ContentRef, Pose, Row};
use crate::shell::view::{Lod, VisRow};
use crate::surfaces::{
    Attach, Commit, ContentType, DmabufDesc, DmabufFormats, ExplicitSync, ImportError,
    PresentationHint, ShmCopy, ShmDesc, SurfaceEvent, SurfaceView, SyncPoint, TreeSurface,
    drm_format, presentation_flags,
};
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
use rustix::event::epoll;
use std::collections::{HashMap, VecDeque};
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// epoll tokens of buffers' readiness fences: `TOK_READY + watch index`.
pub(crate) const TOK_READY: u64 = 0x400;
/// Readiness fences watched at once, over all surfaces.
pub(crate) const MAX_WATCHES: usize = 1024;
/// epoll tokens of the extension's sources: `TOK_EXT + index`.
pub(crate) const TOK_EXT: u64 = 0x1_0000;

/// Host memory a shared-memory window's rows are copied into: mapped GPU memory, or plain
/// memory on the null host.
#[derive(Debug)]
pub(crate) enum UploadMem {
    Gpu(UploadBuffer),
    Plain(Vec<u8>),
}

impl UploadMem {
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        match self {
            UploadMem::Gpu(b) => b.bytes_mut(),
            UploadMem::Plain(v) => v,
        }
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            UploadMem::Gpu(b) => b.len(),
            UploadMem::Plain(v) => v.len(),
        }
    }
}

/// A copy of damaged rows for the upload worker.
pub(crate) struct UploadJob {
    surface: u64,
    serial: u64,
    mem: UploadMem,
    copy: ShmCopy,
    /// Rectangles in buffer px, clipped to the buffer.
    rects: Vec<[i32; 4]>,
    /// Row length of the upload buffer, in texels: the buffer's width.
    width: u32,
}

pub(crate) struct UploadDone {
    surface: u64,
    serial: u64,
    mem: UploadMem,
    rects: Vec<[i32; 4]>,
    ok: bool,
}

/// The upload worker: copies damaged rows out of programs' shared-memory pools (02d §9.2). Runs
/// until its ring closes.
fn upload_worker(wake: Arc<Wake>, mut rx: Receiver<UploadJob>, mut tx: Sender<UploadDone>) {
    loop {
        wake.arm();
        let Some(mut job) = rx.recv() else {
            if rx.is_abandoned() {
                return;
            }
            std::thread::park();
            wake.disarm();
            continue;
        };
        wake.disarm();
        let stride = job.width as usize * 4;
        let mut ok = true;
        for r in &job.rects {
            let at = (r[1] as usize * job.width as usize + r[0] as usize) * 4;
            let bytes = job.mem.bytes_mut();
            if at >= bytes.len() {
                ok = false;
                continue;
            }
            ok &= (job.copy)(*r, &mut bytes[at..], stride);
        }
        tx.send(UploadDone {
            surface: job.surface,
            serial: job.serial,
            mem: job.mem,
            rects: std::mem::take(&mut job.rects),
            ok,
        });
        tx.flush();
    }
}

#[derive(Debug)]
enum BufKind {
    /// `desc`: the program's description with the Stage's own copies of its fds, for the display
    /// planes (P-11); `None` when they could not be duplicated (never offered to a plane).
    Dmabuf {
        tex: u32,
        desc: Option<Box<DmabufDesc>>,
    },
    Shm(ShmDesc),
}

#[derive(Debug)]
struct BufferEntry {
    kind: BufKind,
    size: [u32; 2],
    y_inverted: bool,
    /// The program destroyed the `wl_buffer`; the texture goes once no surface holds it.
    destroyed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendState {
    /// The readiness fence had not signalled at the commit: held aside (`watches[index]`, not in
    /// the epoll set) for the next latch to look at once more (render's DR-61).
    Held(usize),
    /// The readiness fence is in the epoll set (`watches[index]`).
    Waiting(usize),
    /// The buffer may be sampled: latched at the next compose.
    Ready,
    /// Shared memory: the copy waits for the surface's upload buffer to come back.
    Queued,
    /// Shared memory: the worker is copying.
    Uploading,
    /// Shared memory: rows copied; the GPU copy is recorded at the next compose.
    Copied,
}

#[derive(Debug)]
struct Pending {
    serial: u64,
    buffer: u64,
    damage: Vec<[i32; 4]>,
    state: PendState,
    wants_frame: bool,
    wants_feedback: bool,
    /// Explicit sync: the point to signal once nothing reads this commit's buffer any more.
    release: Option<SyncPoint>,
    /// The part of the buffer shown and its transform, from this commit.
    view: SurfaceView,
    /// `fifo-v1`: latching this commit sets the surface's barrier.
    fifo_barrier: bool,
}

/// A commit held back by `fifo-v1` or `commit-timing-v1` (S-10), in order behind the earlier
/// ones: it becomes the surface's pending commit once nothing it waits for stands.
#[derive(Debug)]
struct Queued {
    serial: u64,
    buffer: u64,
    damage: Vec<[i32; 4]>,
    ready: Option<OwnedFd>,
    wants_frame: bool,
    wants_feedback: bool,
    release: Option<SyncPoint>,
    view: SurfaceView,
    fifo_barrier: bool,
    fifo_wait: bool,
    target_time: Option<Ns>,
}

/// A timed commit is due for a frame presented up to this much before its time (rounding in the
/// program's arithmetic on presentation times must not cost it a refresh).
const TIMING_SLACK_NS: Ns = 1_000_000;

/// One program surface (02d §9.1 `SurfaceEntry`).
#[derive(Debug)]
pub(crate) struct SurfaceEntry {
    /// Its record in the `surfaces` table.
    slot: u32,
    /// The buffer latched now.
    current: Option<u64>,
    /// The texture shown now (0: nothing).
    tex: u32,
    size: [u32; 2],
    pending: Option<Pending>,
    /// Shared memory: the surface's own texture, its size, and the upload buffer when it is
    /// home (`None` while at the worker or read by a frame in flight).
    shm_tex: u32,
    shm_size: [u32; 2],
    mem: Option<UploadMem>,
    /// Frame whose copy reads `busy_mem`; the buffer comes home when that frame completes.
    busy: Option<(u64, UploadMem)>,
    /// Damage not yet copied into the texture (commits that were replaced before their copy).
    shm_damage: Vec<[i32; 4]>,
    /// Copies the next frame records: (rectangles, upload buffer).
    copies: Option<(Vec<[i32; 4]>, UploadMem)>,
    /// The rectangles of the copy in `busy`, kept until that frame is submitted.
    recorded_rects: Option<Vec<[i32; 4]>>,
    frame_requested: bool,
    /// Latched commits that asked for presentation feedback: (commit serial, frame).
    feedback: Vec<(u64, u64)>,
    window: Option<u32>,
    /// Explicit sync: the release point of the commit shown now.
    current_release: Option<SyncPoint>,
    /// The part of the current buffer shown and its transform (viewport source, buffer
    /// transform), latched with it.
    view: SurfaceView,
    /// Whether the current buffer's rows run bottom to top.
    y_inverted: bool,
    /// Commits held back by `fifo-v1` or `commit-timing-v1`, oldest first (S-10).
    queue: std::collections::VecDeque<Queued>,
    /// `fifo-v1`: a commit with a barrier was latched by the latch running now.
    barrier: bool,
    /// `wp_tearing_control_v1` and `wp_content_type_v1`, from the latest commit.
    presentation_hint: PresentationHint,
    content_type: ContentType,
    /// The dmabuf texture this surface adds to `foreign` (its current buffer's).
    foreign_tex: Option<u32>,
    /// Its record's flags (`surface_flags`): `OPAQUE` while its opaque region covers it as its
    /// window shows it (render's DR-84; `refresh_surface_flags`).
    flags: u32,
    /// When its last `LATCH_HISTORY` buffers were latched (a ring), and how many it latched: a
    /// window drawing at the display's rate goes on an overlay plane (render's DR-86).
    latched_at: [Ns; LATCH_HISTORY],
    latches: u64,
}

/// Latches a window must make within `ANIMATING_NS` to become an overlay candidate by its rate
/// alone (render's DR-86): 16 in half a second, 32 a second or more, kept up for a quarter of a
/// second at 60 Hz.
pub(crate) const LATCH_HISTORY: usize = 16;
pub(crate) const ANIMATING_NS: Ns = 500_000_000;
/// A window on an overlay plane by its rate leaves it once it has latched nothing for this long:
/// the plane then costs display bandwidth for a picture the composed frame holds for nothing.
pub(crate) const QUIET_NS: Ns = 1_000_000_000;

/// What the Stage holds for a surface (`Stage::surface_probe`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceProbe {
    /// Its record in the `surfaces` table.
    pub slot: u32,
    /// The buffer shown now (dmabufs; a shared-memory surface shows its own copy).
    pub current: Option<u64>,
    /// The texture shown now; 0 for none.
    pub tex: u32,
    pub size: [u32; 2],
    /// A committed buffer not shown yet.
    pub pending: Option<u64>,
    pub window: Option<u32>,
    /// Programs' timelines the Stage holds imported (all surfaces'), and the imports made since
    /// the start: explicit sync imports a timeline once, not per point (DR-38).
    pub timelines: u32,
    pub timeline_imports: u64,
    /// Commits whose buffer was not ready at the commit (all surfaces'): found ready by the latch
    /// that looked at them again, with no wake of their own, and put in the epoll set by it, still
    /// not ready (DR-61).
    pub held_latched: u64,
    pub held_watched: u64,
    /// Its record's flags (`scene::types::surface_flags`): `OPAQUE` while its opaque region
    /// covers it as its window shows it (render's DR-84).
    pub flags: u32,
}

/// A program window: a placement whose content is a surface tree (02d §9.1 `WindowContent`).
#[derive(Debug)]
pub(crate) struct WindowContent {
    /// Before an operator mounted this program. Restoring is possible even in flat mode.
    before_mount: Option<Pose>,
    pub row: Row,
    pub tree: Vec<TreeSurface>,
    /// The Surface prims, Stage-encoded; rebuilt only when the tree's geometry changes.
    pub chunk: ArenaRange,
    pub bounds: Rect,
    /// Views whose draw list includes the window (bit per view id below 64).
    pub views: u64,
    /// Uncovered, front-facing live views asking the client to produce frames.
    pub frame_views: u64,
    /// Views whose visible set holds the window, covered or not (bit per view id below 64): the
    /// outputs that show it, for `SurfaceEvent::WindowOutputs` (DR-48).
    pub shown_in: u64,
    /// The outputs (bits) and the scale (1/120) last told to the glue (DR-48).
    pub told: (u32, u32),
    pub mapped: bool,
    /// What of the window hides what lies below it, window-local logical px (x, y, w, h): its
    /// root surface while that is shown and opaque (`Surfaces::window_opaque`). Kept by
    /// `refresh_occluder`; a change re-runs the views' occlusion (02a §2.2).
    pub occluder: Option<[f32; 4]>,
}

/// Program surfaces, their buffers and windows.
#[derive(Default)]
pub(crate) struct Surfaces {
    buffers: HashMap<u64, BufferEntry>,
    surfaces: HashMap<u64, SurfaceEntry>,
    pub windows: Vec<WindowContent>,
    /// Flat-view zoom used for its last window output and preferred scale report.
    pub(crate) window_zoom: Vec<f64>,
    free_slots: Vec<u32>,
    next_slot: u32,
    /// Readiness fences, (surface, fence): in the epoll set for a `Waiting` commit, held aside for
    /// the next latch for a `Held` one (DR-61).
    watches: Vec<Option<(u64, OwnedFd)>>,
    /// Held commits the latch found ready (no wake of their own), and those it put in the epoll
    /// set (DR-61): tests and the proof.
    held_latched: u64,
    held_watched: u64,
    /// Surfaces with a pending buffer that may be latched.
    pub(crate) to_latch: Vec<u64>,
    /// Events for the Compositor, delivered after the turn.
    pub events: Vec<SurfaceEvent>,
    /// Releases that wait for a frame to complete: (frame, buffer).
    retire: VecDeque<(u64, u64)>,
    /// Dmabuf textures latched now. A frame acquires from and releases to their producers only
    /// those it samples (`frame_foreign_into`, DR-39); all of them when it carries a capture or
    /// draws a spatial view.
    pub foreign: Vec<u32>,
    /// The textures the frame being recorded samples (kept for its capacity).
    pub(crate) frame_foreign: Vec<u32>,
    upload_tx: Option<Sender<UploadJob>>,
    upload_rx: Option<Receiver<UploadDone>>,
    upload_join: Option<std::thread::JoinHandle<()>>,
    /// Content's pictures (`stage::images`): they share the texture array and the records.
    pub(crate) images: super::images::Images,
    /// Capture of outputs and windows (`stage::capture`).
    pub(crate) captures: super::capture::Captures,
    /// Media streams shown in image slots (`stage::media`).
    pub(crate) media: super::media::Streams,
    /// The DRM render node for programs' syncobjs, opened at the first explicit commit.
    drm: Option<crate::gpu::syncobj::DrmSync>,
    /// Programs' timelines imported into `drm` once each, by the address of the `Arc` the
    /// Compositor keeps per timeline object (every point clones it). The entry holds a clone, so
    /// the address stays unique while it lives; its handle goes once only the entry holds the
    /// `Arc`: the timeline object is gone and no point on it is pending anywhere (DR-38).
    timelines: HashMap<usize, (Arc<OwnedFd>, u32)>,
    /// Timelines imported since the start (tests and the proof: one per timeline, not per point).
    timeline_imports: u64,
    /// Release points that wait for a frame to complete: (frame, point).
    release_points: VecDeque<(u64, SyncPoint)>,
    /// Syncobj calls that failed (a timeline that would not import, a signal refused).
    pub(crate) sync_errors: u64,
    /// Program buffers on the host's display planes (P-11).
    pub(crate) planes: Planes,
    /// Each surface's opaque region (`wl_surface.set_opaque_region`), surface-local logical px:
    /// a surface whose region covers it is opaque whatever its format (occlusion, direct scan-out).
    opaque: HashMap<u64, Vec<[i32; 4]>>,
    /// Regions set since the surface's last commit: double-buffered as Wayland's, they take
    /// effect when that commit's buffer is latched (an empty one: nothing opaque).
    opaque_pending: HashMap<u64, Vec<[i32; 4]>>,
    /// Surfaces with commits held back (S-10), and those whose barrier the running latch set.
    queued: Vec<u64>,
    barriers: Vec<u64>,
    /// Per output: the vblank time and sequence of the last presentation reported (MSC).
    msc: Vec<(Ns, u64)>,
    /// Surfaces that may owe a frame callback or presentation feedback, pushed when one is asked
    /// (duplicates allowed): a frame or a flip looks at these, not at every surface.
    owing: Vec<u64>,
    /// The list being walked while `owing` takes the surfaces still owing (kept for its capacity:
    /// no allocation per frame).
    owing_walk: Vec<u64>,
    /// Surfaces with copies for the next frame, and those whose copies a frame in flight reads.
    copying: Vec<u64>,
    reading: Vec<u64>,
    /// Each dmabuf texture shown: how many surfaces show it, and its place in `foreign`.
    foreign_refs: HashMap<u32, (u32, usize)>,
    /// Free entries of `watches`.
    free_watches: Vec<usize>,
    /// Programs' cursor surfaces with a shared-memory image: (serial, image), the serial new with
    /// every image or hotspot (`program_cursor_image`).
    cursors: HashMap<u64, (u64, crate::host::CursorImage)>,
    cursor_serial: u64,
    /// Per output, the vblank its programs' frame callbacks were last answered for: a commit that
    /// only asks for a callback waits for a later one (DR-52).
    answered: Vec<Ns>,
}

/// The largest cursor image read from a program's buffer (a cursor plane takes 256 × 256 at most).
const MAX_CURSOR_PX: u32 = 256;

/// A program's cursor image from its shared-memory buffer: premultiplied ARGB8888 rows (an XRGB
/// buffer made opaque), the hotspot in its pixels. `None` past `MAX_CURSOR_PX` or when the copy
/// fails.
fn read_cursor(desc: &ShmDesc, hotspot: [i32; 2]) -> Option<crate::host::CursorImage> {
    let (w, h) = (desc.width, desc.height);
    if w == 0 || h == 0 || w > MAX_CURSOR_PX || h > MAX_CURSOR_PX || desc.bytes_per_pixel != 4 {
        return None;
    }
    let opaque = drm_format::info(desc.fourcc)?.1;
    let mut bytes = vec![0u8; w as usize * h as usize * 4];
    if !(desc.copy)([0, 0, w as i32, h as i32], &mut bytes, w as usize * 4) {
        return None;
    }
    let argb: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u32::from_le_bytes(*p) | if opaque { 0xFF00_0000 } else { 0 })
        .collect();
    Some(crate::host::CursorImage {
        width: w,
        height: h,
        hotspot,
        argb: argb.into(),
    })
}

/// Program buffers on the host's display planes (P-11): a buffer a plane shows is given back to its
/// program only once the host gives it up, after the flip that replaced it.
#[derive(Debug, Default)]
pub(crate) struct Planes {
    /// Per output: the host holds a plan from the last frame (cleared by an empty one).
    pub planned: Vec<bool>,
    /// Buffers a plane shows, or showed until the host gives them up: a bit per output.
    pub held: HashMap<u64, u32>,
    /// Buffers whose release waits for the host.
    pub deferred: Vec<u64>,
    /// Release points (explicit sync) whose buffer a plane still shows.
    pub deferred_points: Vec<(u64, SyncPoint)>,
    /// Per output: the surface told it covers the output (`SurfaceEvent::Scanout`).
    pub scanout_hint: Vec<Option<u64>>,
    /// Per output: the windows its overlay planes show since the last plan, bottom first. The
    /// composed frame leaves them out; their surface damage makes an overlay-only commit instead.
    pub overlays: Vec<Vec<OnOverlay>>,
    /// Per output: a window on an overlay plane latched new pixels: the overlays alone are
    /// committed (`Host::present_overlays`) when nothing else changed.
    pub overlay_due: Vec<bool>,
    /// Buffers a composed frame in flight was the first to put on an overlay plane: (output,
    /// serial, buffer). They are held from the plan on; if that frame is discarded the display
    /// never showed them and the host never gives them back, so the Stage does.
    pub overlay_flight: Vec<(usize, u64, u64)>,
    /// The frame's overlay candidates, and the previous plan's list (kept for their capacity: no
    /// allocation per frame).
    pub candidates: Vec<(OnOverlay, [u32; 4])>,
    pub overlays_spare: Vec<OnOverlay>,
}

/// A program window on an overlay plane of an output (P-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OnOverlay {
    pub window: u32,
    pub row: Row,
    pub buffer: u64,
    /// Where it lands, output device px.
    pub dst: crate::geom::IRect,
}

impl Planes {
    /// Whether the window at placement `row` is on an overlay plane of output `o`.
    pub(crate) fn on_overlay(&self, o: usize, row: Row) -> bool {
        self.overlays
            .get(o)
            .is_some_and(|v| v.iter().any(|u| u.row == row))
    }

    pub(crate) fn set_overlay_due(&mut self, o: usize, due: bool) {
        if self.overlay_due.len() <= o {
            self.overlay_due.resize(o + 1, false);
        }
        self.overlay_due[o] = due;
    }

    pub(crate) fn overlay_due(&self, o: usize) -> bool {
        self.overlay_due.get(o).copied().unwrap_or(false)
    }
}

impl Surfaces {
    /// The kept description of dmabuf `buffer`, for the display planes (P-11).
    pub(crate) fn dmabuf_desc(&self, buffer: u64) -> Option<&DmabufDesc> {
        match &self.buffers.get(&buffer)?.kind {
            BufKind::Dmabuf { desc, .. } => desc.as_deref(),
            BufKind::Shm(_) => None,
        }
    }

    /// The dmabuf surface `surface` shows now, its size and whether it is opaque (a format
    /// without alpha, or an opaque region over all of `size`, its logical size): what the plane
    /// step may put on a plane (P-11). `None` for a shared-memory surface, an inverted buffer or one
    /// whose description was not kept.
    pub(crate) fn direct_buffer(
        &self,
        surface: u64,
        size: [f32; 2],
    ) -> Option<(u64, [u32; 4], bool)> {
        let s = self.surfaces.get(&surface)?;
        let buffer = s.current?;
        let b = self.buffers.get(&buffer)?;
        let BufKind::Dmabuf {
            desc: Some(desc), ..
        } = &b.kind
        else {
            return None;
        };
        if b.y_inverted {
            return None;
        }
        let src = s.view.plane_source(b.size)?;
        let opaque = matches!(desc.fourcc, drm_format::XRGB8888 | drm_format::XBGR8888)
            || self.region_covers(surface, size);
        Some((buffer, src, opaque))
    }

    /// The dmabuf surface `surface` shows now and its source rectangle, when it may go on an
    /// overlay plane (P-11): what `direct_buffer` allows, its program said it shows a video or a
    /// game (`wp_content_type_v1`), and it is opaque — a format without alpha, or one with alpha
    /// (ARGB, as most Vulkan and EGL programs' buffers are) whose opaque region covers the surface
    /// (render's DR-84). It is offered as opaque: a host shows it with its alpha ignored (the
    /// plane's blend mode None, host-drm's H-25), or keeps it composed where no plane can, and the
    /// composed frame ignores that alpha too (`surface_flags::OPAQUE`). A format the Stage cannot
    /// sample is never offered: a host may give the plane back at any frame.
    ///
    /// Or, whatever it says it shows, it draws at the display's rate (render's DR-86): it latched
    /// `LATCH_HISTORY` buffers within `ANIMATING_NS` to come onto a plane, and stays (`staying`:
    /// it is on one now) until it has latched nothing for `QUIET_NS`; the gap between the two keeps
    /// a window that draws in bursts from moving onto a plane and off it again and again.
    pub(crate) fn overlay_buffer(
        &self,
        surface: u64,
        size: [f32; 2],
        now: Ns,
        staying: bool,
    ) -> Option<(u64, [u32; 4])> {
        let s = self.surfaces.get(&surface)?;
        if !matches!(s.content_type, ContentType::Video | ContentType::Game)
            && !Self::animating(s, now, staying)
        {
            return None;
        }
        let (buffer, src, opaque) = self.direct_buffer(surface, size)?;
        let desc = self.dmabuf_desc(buffer)?;
        (opaque && drm_format::info(desc.fourcc).is_some()).then_some((buffer, src))
    }

    /// Whether surface entry `s` draws at the display's rate (DR-86; see `overlay_buffer`).
    fn animating(s: &SurfaceEntry, now: Ns, staying: bool) -> bool {
        let n = s.latches;
        if staying {
            n > 0
                && now.saturating_sub(s.latched_at[((n - 1) % LATCH_HISTORY as u64) as usize])
                    < QUIET_NS
        } else {
            n >= LATCH_HISTORY as u64
                && now.saturating_sub(s.latched_at[(n % LATCH_HISTORY as u64) as usize])
                    <= ANIMATING_NS
        }
    }

    /// When surface `surface` last latched a buffer, and whether it is on a plane only for its rate
    /// (no content type that keeps it there): what the quiet check of a window on an overlay plane
    /// needs (DR-86).
    pub(crate) fn rate_only(&self, surface: u64) -> Option<Ns> {
        let s = self.surfaces.get(&surface)?;
        let n = s.latches.checked_sub(1)?;
        (!matches!(s.content_type, ContentType::Video | ContentType::Game))
            .then(|| s.latched_at[(n % LATCH_HISTORY as u64) as usize])
    }

    /// The one surface of window `win` that shows something, when it is its root: the others
    /// (empty subsurfaces, as mpv keeps two) draw nothing, so a plane showing the root shows the
    /// window as the composed frame would (DR-86).
    pub(crate) fn single_shown(&self, win: &WindowContent) -> Option<TreeSurface> {
        let root = *win.tree.first()?;
        win.tree[1..]
            .iter()
            .all(|t| self.surfaces.get(&t.surface).is_none_or(|s| s.tex == 0))
            .then_some(root)
    }

    /// Whether surface `surface`'s program accepts tearing (`presentation_hint` Async).
    pub(crate) fn tearing(&self, surface: u64) -> bool {
        self.surfaces
            .get(&surface)
            .is_some_and(|s| s.presentation_hint == PresentationHint::Async)
    }

    /// Whether surface `surface`'s opaque region covers a surface of logical `size`.
    fn region_covers(&self, surface: u64, size: [f32; 2]) -> bool {
        self.opaque.get(&surface).is_some_and(|rects| {
            rects.iter().any(|r| {
                r[0] <= 0
                    && r[1] <= 0
                    && (r[0] + r[2]) as f32 >= size[0]
                    && (r[1] + r[3]) as f32 >= size[1]
            })
        })
    }

    /// The image of program cursor surface `surface` (`ProgramCursor::Surface`), with a serial that
    /// changes with every new image or hotspot: its shared-memory buffer as premultiplied ARGB,
    /// read when it was committed. `None` while it has none, past 256 × 256, or for a dmabuf (not
    /// read back): the default arrow stands in.
    pub(crate) fn program_cursor_image(
        &self,
        surface: u64,
    ) -> Option<(u64, &crate::host::CursorImage)> {
        self.cursors
            .get(&surface)
            .map(|(serial, image)| (*serial, image))
    }

    /// The rectangle of window `w` (window-local logical px: x, y, w, h) that is opaque and shown:
    /// its root surface, when that surface shows something and is opaque by format or region. An
    /// occluder for what lies below it (02a §2.2).
    pub(crate) fn window_opaque(&self, w: u32) -> Option<[f32; 4]> {
        let win = self.windows.get(w as usize).filter(|win| win.mapped)?;
        let t = win.tree.first()?;
        let s = self.surfaces.get(&t.surface)?;
        if s.tex == 0 {
            return None;
        }
        let format_opaque = s
            .current
            .and_then(|b| self.buffers.get(&b))
            .is_some_and(|b| match &b.kind {
                BufKind::Dmabuf {
                    desc: Some(desc), ..
                } => matches!(desc.fourcc, drm_format::XRGB8888 | drm_format::XBGR8888),
                BufKind::Shm(d) => matches!(d.fourcc, drm_format::XRGB8888 | drm_format::XBGR8888),
                _ => false,
            });
        (format_opaque || self.region_covers(t.surface, t.size)).then_some([
            t.offset[0],
            t.offset[1],
            t.size[0],
            t.size[1],
        ])
    }
}

/// A copy of a dmabuf description with the Stage's own duplicates of its fds.
fn dup_desc(desc: &DmabufDesc) -> Option<DmabufDesc> {
    let mut planes = Vec::with_capacity(desc.planes.len());
    for p in &desc.planes {
        planes.push(crate::surfaces::DmabufPlane {
            fd: p.fd.try_clone().ok()?,
            offset: p.offset,
            stride: p.stride,
        });
    }
    Some(DmabufDesc {
        fourcc: desc.fourcc,
        width: desc.width,
        height: desc.height,
        modifier: desc.modifier,
        y_inverted: desc.y_inverted,
        planes,
    })
}

impl std::fmt::Debug for Surfaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surfaces")
            .field("buffers", &self.buffers.len())
            .field("surfaces", &self.surfaces.len())
            .field("windows", &self.windows.len())
            .finish_non_exhaustive()
    }
}

impl Surfaces {
    /// One of the Stage's own workers (shared-memory copies, pictures, capture writes) has
    /// results the Stage has not taken yet. Part of the loop's re-check after arming its wake.
    pub(crate) fn has_mail(&self) -> bool {
        self.upload_rx.as_ref().is_some_and(|rx| !rx.is_empty())
            || self.images.has_mail()
            || self.captures.has_mail()
            || self.media.has_mail()
    }

    /// The window a surface belongs to.
    pub(crate) fn window_of(&self, surface: u64) -> Option<u32> {
        self.surfaces.get(&surface)?.window
    }

    /// Whether `surface` shows a buffer and its pending one has another size: its program is
    /// resizing it (shell's DS-92, which holds such a commit while a layout waits).
    pub(crate) fn pending_resizes(&self, surface: u64) -> bool {
        let Some(s) = self.surfaces.get(&surface) else {
            return false;
        };
        s.tex != 0
            && s.pending
                .as_ref()
                .and_then(|p| self.buffers.get(&p.buffer))
                .is_some_and(|b| b.size != s.size)
    }

    /// A surface's record slot.
    pub(crate) fn slot_of(&self, surface: u64) -> Option<u32> {
        self.surfaces.get(&surface).map(|s| s.slot)
    }

    pub(crate) fn alloc_slot(&mut self) -> Option<u32> {
        if let Some(s) = self.free_slots.pop() {
            return Some(s);
        }
        self.next_slot = self.next_slot.max(1);
        (self.next_slot < crate::scene::STAGE_SURFACE_SLOTS).then(|| {
            self.next_slot += 1;
            self.next_slot - 1
        })
    }

    /// Gives a slot back once no frame reads its record (a Stage-owned record: a flat splat image's,
    /// DW-11).
    pub(crate) fn release_slot(&mut self, slot: u32) {
        self.free_slots.push(slot);
    }

    /// A surface's shown dmabuf texture changed from `old` to `new`: `foreign` (the textures every
    /// frame takes from their producers) follows in O(1).
    fn foreign_update(&mut self, old: Option<u32>, new: Option<u32>) {
        if old == new {
            return;
        }
        if let Some(t) = new {
            let n = self.foreign.len();
            let e = self.foreign_refs.entry(t).or_insert((0, n));
            if e.0 == 0 {
                e.1 = n;
                self.foreign.push(t);
            }
            e.0 += 1;
        }
        if let Some(t) = old
            && let Some(e) = self.foreign_refs.get_mut(&t)
        {
            e.0 -= 1;
            if e.0 == 0 {
                let i = e.1;
                self.foreign_refs.remove(&t);
                self.foreign.swap_remove(i);
                if let Some(&moved) = self.foreign.get(i)
                    && let Some(m) = self.foreign_refs.get_mut(&moved)
                {
                    m.1 = i;
                }
            }
        }
    }

    /// The record of a surface showing texture `tex` of a buffer of `size` (single level,
    /// sampled as its bytes are: program buffers are composed in encoded space as they are).
    /// `view` (crop, transform) and the rows' order fold into the record's uv transform; `flags`
    /// are the surface's (`SurfaceEntry::flags`).
    fn record(
        tex: u32,
        size: [u32; 2],
        y_inverted: bool,
        view: &SurfaceView,
        flags: u32,
    ) -> SurfaceGpu {
        SurfaceGpu::new(tex, flags, size, 1, view.uv_xf(size, y_inverted))
    }

    /// Records this frame's texture copies and takes the program buffers it samples. Before
    /// the pass. Copied upload buffers are busy until `serial` completes.
    /// The dmabuf textures a frame samples, into `out`: every shown one when `all` (the frame
    /// carries a capture or draws a spatial view), else those of the mapped windows whose bit is in
    /// `views` and that `meets` (the frame's damage, for a damage-filtered frame); a texture two
    /// surfaces show is named once. O(windows) on the CPU instead of a barrier per shown texture on
    /// the GPU (DR-39).
    pub(crate) fn frame_foreign_into(
        &self,
        out: &mut Vec<u32>,
        all: bool,
        views: u64,
        meets: impl Fn(&WindowContent) -> bool,
    ) {
        out.clear();
        if all {
            out.extend_from_slice(&self.foreign);
            return;
        }
        if self.foreign.is_empty() {
            return;
        }
        for win in &self.windows {
            if !win.mapped || win.views & views == 0 || !meets(win) {
                continue;
            }
            out.extend(
                win.tree
                    .iter()
                    .filter_map(|t| self.surfaces.get(&t.surface).and_then(|s| s.foreign_tex)),
            );
        }
        out.sort_unstable();
        out.dedup();
    }

    pub(crate) fn record_uploads(
        &mut self,
        enc: &mut FrameEncoder<'_>,
        serial: u64,
        foreign: &[u32],
    ) -> GpuResult<()> {
        let ids = std::mem::take(&mut self.copying);
        for (k, &id) in ids.iter().enumerate() {
            let Some(s) = self.surfaces.get_mut(&id) else {
                continue;
            };
            let Some((rects, mem)) = s.copies.take() else {
                continue;
            };
            if let UploadMem::Gpu(buf) = &mem {
                let width = s.shm_size[0];
                let copies: Vec<TexCopy> = rects
                    .iter()
                    .map(|r| TexCopy {
                        src: (r[1] as u64 * width as u64 + r[0] as u64) * 4,
                        row_texels: width,
                        x: r[0] as u32,
                        y: r[1] as u32,
                        w: r[2] as u32,
                        h: r[3] as u32,
                    })
                    .collect();
                if let Err(e) = enc.upload_texture(s.shm_tex, buf, &copies) {
                    s.copies = Some((rects, mem));
                    self.copying.extend_from_slice(&ids[k..]);
                    return Err(e);
                }
            }
            s.recorded_rects = Some(rects);
            s.busy = Some((serial, mem));
            self.reading.push(id);
        }
        self.media.record(enc, serial)?;
        enc.acquire_foreign(foreign)
    }

    /// Whether a frame has shared-memory rows to copy into textures.
    pub(crate) fn has_copies(&self) -> bool {
        !self.copying.is_empty() || self.media.has_copies()
    }

    /// A frame that recorded copies was abandoned before submission: its copies go back to be
    /// recorded by the next frame (the GPU never ran them).
    pub(crate) fn requeue_uploads(&mut self, serial: u64) {
        self.media.requeue(serial);
        let Surfaces {
            surfaces,
            copying,
            reading,
            ..
        } = self;
        reading.retain(|id| {
            let Some(s) = surfaces.get_mut(id) else {
                return false;
            };
            if s.busy.as_ref().is_some_and(|(f, _)| *f == serial)
                && let Some((_, mem)) = s.busy.take()
            {
                let rects = s.recorded_rects.take().unwrap_or_default();
                s.copies = Some((rects, mem));
                copying.push(*id);
                return false;
            }
            s.busy.is_some()
        });
    }

    /// With no GPU: the copies "happen" at once; the upload buffers are busy until `serial`.
    pub(crate) fn record_uploads_null(&mut self, serial: u64) {
        self.media.record_null(serial);
        for id in std::mem::take(&mut self.copying) {
            if let Some(s) = self.surfaces.get_mut(&id)
                && let Some((_, mem)) = s.copies.take()
            {
                s.busy = Some((serial, mem));
                self.reading.push(id);
            }
        }
    }
}

/// Whether a fence (a sync file or an eventfd) has signalled already: readable at once.
/// Measurement only: `LINCE_STAGE_FRAME_CALLBACKS=flip` sends programs' frame callbacks at the
/// flip, as before DR-37, for before-and-after runs with one binary. Read once.
fn callbacks_at_flip() -> bool {
    static FLIP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLIP.get_or_init(|| std::env::var("LINCE_STAGE_FRAME_CALLBACKS").is_ok_and(|v| v == "flip"))
}

/// Whether programs' frame callbacks are answered at the phase of the output's frames (render's
/// DR-62); `LINCE_STAGE_CALLBACK_PHASE=late` restores the late latch of a quiet arm.
pub(crate) fn callbacks_at_frames_phase() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_CALLBACK_PHASE").map_or(true, |v| v != "late"))
}

fn fence_signalled(fd: &OwnedFd) -> bool {
    use rustix::event::{PollFd, PollFlags, poll};
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    let zero = rustix::time::Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    matches!(poll(&mut fds, Some(&zero)), Ok(n) if n > 0)
        && fds[0].revents().contains(PollFlags::IN)
}

/// The part of the buffer a commit shows and its transform.
fn commit_view(commit: &Commit) -> SurfaceView {
    SurfaceView {
        source: commit.source,
        transform: commit.transform,
    }
}

/// A commit's damage rectangles reach the outputs one by one up to this many; more are their
/// bounding box (an output keeps a handful of rectangles before it redraws their box anyway).
const MAX_SEPARATE_DAMAGE: usize = 4;

/// The whole of a `size` buffer as one rectangle.
fn full(size: [u32; 2]) -> [i32; 4] {
    [0, 0, size[0] as i32, size[1] as i32]
}

/// Clips `[x, y, w, h]` rectangles to a `size` buffer. Empty damage stays empty: no pixels
/// changed.
fn clip_rects(rects: &[[i32; 4]], size: [u32; 2]) -> Vec<[i32; 4]> {
    let (bw, bh) = (size[0] as i32, size[1] as i32);
    rects
        .iter()
        .filter_map(|r| {
            let (x0, y0) = (r[0].max(0), r[1].max(0));
            let (x1, y1) = (
                r[0].saturating_add(r[2]).min(bw),
                r[1].saturating_add(r[3]).min(bh),
            );
            (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
        })
        .collect()
}

/// More than eight rectangles become their bounding box (the copy is one region then).
fn merge_rects(into: &mut Vec<[i32; 4]>, more: &[[i32; 4]]) {
    into.extend_from_slice(more);
    if into.len() > 8 {
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for r in into.iter() {
            x0 = x0.min(r[0]);
            y0 = y0.min(r[1]);
            x1 = x1.max(r[0] + r[2]);
            y1 = y1.max(r[1] + r[3]);
        }
        into.clear();
        into.push([x0, y0, x1 - x0, y1 - y0]);
    }
}

impl<H: Host> Stage<H> {
    /// The dmabuf formats and modifiers this Stage samples, for linux-dmabuf feedback: the only
    /// ones to advertise (C7 point 4).
    pub fn dmabuf_formats(&self) -> DmabufFormats {
        self.gfx.dmabuf_formats()
    }

    /// Imports a program's dmabuf as buffer `buffer` (the Compositor's id). Once per
    /// `wl_buffer`: the import is cached until [`Stage::destroy_buffer`].
    pub fn import_dmabuf(&mut self, buffer: u64, desc: &DmabufDesc) -> Result<(), ImportError> {
        if self.surfaces.buffers.contains_key(&buffer) {
            return Err(ImportError::Duplicate);
        }
        let tex = self.gfx.import_dmabuf(desc)?;
        let kept = dup_desc(desc).map(Box::new);
        self.surfaces.buffers.insert(
            buffer,
            BufferEntry {
                kind: BufKind::Dmabuf { tex, desc: kept },
                size: [desc.width, desc.height],
                y_inverted: desc.y_inverted,
                destroyed: false,
            },
        );
        Ok(())
    }

    /// Registers a shared-memory buffer. Its rows are copied by a worker when a commit shows it.
    pub fn import_shm(&mut self, buffer: u64, desc: ShmDesc) -> Result<(), ImportError> {
        if self.surfaces.buffers.contains_key(&buffer) {
            return Err(ImportError::Duplicate);
        }
        if drm_format::info(desc.fourcc).is_none() {
            return Err(ImportError::Unsupported {
                fourcc: desc.fourcc,
                modifier: drm_format::MOD_LINEAR,
            });
        }
        if desc.width == 0
            || desc.height == 0
            || desc.width > 16_384
            || desc.height > 16_384
            || desc.stride < desc.width * 4
        {
            return Err(ImportError::Malformed(format!(
                "{}x{} with stride {}",
                desc.width, desc.height, desc.stride
            )));
        }
        let size = [desc.width, desc.height];
        self.surfaces.buffers.insert(
            buffer,
            BufferEntry {
                kind: BufKind::Shm(desc),
                size,
                y_inverted: false,
                destroyed: false,
            },
        );
        Ok(())
    }

    /// The program destroyed a `wl_buffer`. A buffer still shown stays until it is replaced.
    pub fn destroy_buffer(&mut self, buffer: u64) {
        self.forget_capture_buffer(buffer);
        let held = self.surfaces.surfaces.values().any(|s| {
            s.current == Some(buffer) || s.pending.as_ref().is_some_and(|p| p.buffer == buffer)
        });
        if held {
            if let Some(b) = self.surfaces.buffers.get_mut(&buffer) {
                b.destroyed = true;
            }
        } else {
            self.forget_buffer(buffer);
        }
    }

    fn forget_buffer(&mut self, buffer: u64) {
        if let Some(b) = self.surfaces.buffers.remove(&buffer)
            && let BufKind::Dmabuf { tex, .. } = b.kind
        {
            self.gfx.drop_texture(tex);
            self.host.forget_buffer(buffer);
        }
    }

    /// Gives buffer `buffer` back to its program, unless a display plane still shows it: then it
    /// goes back when the host gives it up (P-11, `planes_released`).
    fn give_back(&mut self, buffer: u64) {
        if self.surfaces.planes.held.contains_key(&buffer) {
            if !self.surfaces.planes.deferred.contains(&buffer) {
                self.surfaces.planes.deferred.push(buffer);
            }
            return;
        }
        self.surfaces.events.push(SurfaceEvent::Release { buffer });
        if self
            .surfaces
            .buffers
            .get(&buffer)
            .is_some_and(|b| b.destroyed)
        {
            self.forget_buffer(buffer);
        }
    }

    /// Program buffer `buffer` is on a display plane of output `o` (P-11): it stays the program's
    /// to keep until the host gives it up.
    pub(crate) fn plane_holds(&mut self, o: usize, buffer: u64) {
        *self.surfaces.planes.held.entry(buffer).or_insert(0) |=
            1u32.checked_shl(o as u32).unwrap_or(0);
    }

    /// The host gave up `released`, which output `o`'s planes showed: a buffer no plane holds any
    /// more goes back to its program, with the release points that waited for it.
    pub(crate) fn planes_released(&mut self, o: usize, released: Vec<u64>) {
        for buffer in released {
            let bit = 1u32.checked_shl(o as u32).unwrap_or(0);
            let free = match self.surfaces.planes.held.get_mut(&buffer) {
                Some(m) => {
                    *m &= !bit;
                    *m == 0
                }
                None => false,
            };
            if !free {
                continue;
            }
            self.surfaces.planes.held.remove(&buffer);
            if let Some(i) = self
                .surfaces
                .planes
                .deferred
                .iter()
                .position(|&b| b == buffer)
            {
                self.surfaces.planes.deferred.swap_remove(i);
                self.give_back(buffer);
            }
            let mut k = 0;
            while k < self.surfaces.planes.deferred_points.len() {
                if self.surfaces.planes.deferred_points[k].0 == buffer {
                    let (_, p) = self.surfaces.planes.deferred_points.swap_remove(k);
                    self.signal_release(&p);
                } else {
                    k += 1;
                }
            }
        }
    }

    /// `wl_surface.set_opaque_region` of surface `surface`, in surface-local logical px; call it
    /// before the commit it belongs to (an empty region: nothing opaque). A surface whose region
    /// covers it is opaque whatever its buffer's format: it hides what lies below it, and a
    /// fullscreen one may be scanned out directly (P-11).
    pub fn set_opaque_region(&mut self, surface: u64, rects: &[[i32; 4]]) {
        self.surfaces.opaque_pending.insert(surface, rects.to_vec());
    }

    /// The region set before surface `surface`'s commit takes effect with it.
    fn apply_opaque_region(&mut self, surface: u64) {
        if let Some(rects) = self.surfaces.opaque_pending.remove(&surface) {
            if rects.is_empty() {
                self.surfaces.opaque.remove(&surface);
            } else {
                self.surfaces.opaque.insert(surface, rects);
            }
        }
    }

    /// Re-derives window `w`'s occluder. When it changed, the views showing its workspace re-run
    /// their occlusion and the window's box is redrawn (what it hid may show now). O(1).
    fn refresh_occluder(&mut self, w: u32) {
        let now = self.surfaces.window_opaque(w);
        let Some(win) = self.surfaces.windows.get_mut(w as usize) else {
            return;
        };
        if win.occluder == now {
            return;
        }
        win.occluder = now;
        let (row, bounds) = (win.row, win.bounds);
        let ws = self.shell.placements.workspace[row as usize];
        self.shell.mark_placements_changed(ws);
        self.damage_row(row, &bounds);
    }

    /// Re-derives surface `surface`'s record flags (render's DR-84): `OPAQUE` while its opaque
    /// region covers it as its window shows it, so the composed frame shows its colour whatever its
    /// alpha holds, as a display plane does with blend mode None (host-drm's H-25): a window looks
    /// the same composed and on a plane. A change rewrites its record and redraws it. O(the
    /// window's surfaces).
    fn refresh_surface_flags(&mut self, surface: u64) {
        let size = self
            .surfaces
            .window_of(surface)
            .and_then(|w| self.surfaces.windows.get(w as usize))
            .and_then(|win| win.tree.iter().find(|t| t.surface == surface))
            .map(|t| t.size);
        let flags = if size.is_some_and(|size| self.surfaces.region_covers(surface, size)) {
            surface_flags::OPAQUE
        } else {
            0
        };
        let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
            return;
        };
        if s.flags == flags {
            return;
        }
        s.flags = flags;
        if s.tex != 0 {
            let (slot, rec) = (
                s.slot,
                Surfaces::record(s.tex, s.size, s.y_inverted, &s.view, flags),
            );
            self.tables.surfaces.write(slot, rec);
            self.damage_surface_whole(surface);
        }
    }

    /// `wl_surface.commit` of surface `surface` (the Compositor's id). Never blocks: a buffer
    /// with a readiness fence is shown once the fence signals; until then the previous one stays.
    pub fn commit(&mut self, surface: u64, commit: Commit) {
        self.commit_with_release(surface, commit, None);
    }

    /// A commit with explicit synchronisation (`linux-drm-syncobj-v1`, DR-11): the buffer is read
    /// only once `sync.acquire` has signalled (that point replaces `commit.ready`), and
    /// `sync.release` is signalled once nothing reads the buffer for this commit. Each point of
    /// `release_unused` (commits replaced before they ever applied) is signalled at once.
    pub fn commit_explicit(
        &mut self,
        surface: u64,
        mut commit: Commit,
        sync: Option<ExplicitSync>,
        release_unused: Vec<SyncPoint>,
    ) {
        for p in release_unused {
            self.signal_release(&p);
        }
        let mut release = None;
        if let Some(sync) = sync {
            if matches!(commit.attach, Attach::Buffer(_)) {
                let acquire = sync.acquire;
                let fd = self.timeline_handle(&acquire.timeline).and_then(|h| {
                    self.surfaces
                        .drm
                        .as_ref()
                        .map(|d| d.eventfd(h, acquire.point))
                });
                match fd {
                    Some(Ok(fd)) => commit.ready = Some(fd),
                    _ => self.surfaces.sync_errors += 1,
                }
                release = Some(sync.release);
            } else {
                self.signal_release(&sync.release);
            }
        }
        self.commit_with_release(surface, commit, release);
    }

    /// The DRM render node of the Stage's device, opened on first use.
    fn sync_device(&mut self) -> Option<&crate::gpu::syncobj::DrmSync> {
        if self.surfaces.drm.is_none() {
            let minor = self
                .gfx
                .gpu()
                .and_then(|g| g.info().drm_render)
                .map(|(_, m)| m);
            match crate::gpu::syncobj::DrmSync::open(minor) {
                Ok(d) => self.surfaces.drm = Some(d),
                Err(_) => self.surfaces.sync_errors += 1,
            }
        }
        self.surfaces.drm.as_ref()
    }

    /// The Stage's handle of a program's timeline: imported at its first point and kept (one ioctl
    /// per point after that instead of three, DR-38). A miss first lets go of the timelines nobody
    /// holds any more.
    fn timeline_handle(&mut self, timeline: &Arc<OwnedFd>) -> Option<u32> {
        let key = Arc::as_ptr(timeline) as usize;
        if let Some(&(_, handle)) = self.surfaces.timelines.get(&key) {
            return Some(handle);
        }
        self.sweep_timelines();
        let handle = self
            .sync_device()?
            .import(std::os::fd::AsFd::as_fd(&**timeline))
            .ok()?;
        self.surfaces
            .timelines
            .insert(key, (timeline.clone(), handle));
        self.surfaces.timeline_imports += 1;
        Some(handle)
    }

    /// Lets go of the timelines only the cache holds: their objects are gone (the Compositor
    /// dropped its `Arc`) and no point on them is pending — queued, pending, shown or waiting for a
    /// frame or a plane (each holds a clone). O(timelines held), on a miss and when a surface goes.
    fn sweep_timelines(&mut self) {
        let Surfaces { timelines, drm, .. } = &mut self.surfaces;
        let Some(drm) = drm.as_ref() else {
            return;
        };
        timelines.retain(|_, (arc, handle)| {
            if Arc::strong_count(arc) > 1 {
                return true;
            }
            drm.destroy(*handle);
            false
        });
    }

    /// Signals a program's release point now. The last point of a timeline whose object is gone
    /// lets go of its handle at once (only the cache and this point hold its `Arc`).
    fn signal_release(&mut self, p: &SyncPoint) {
        let ok = self.timeline_handle(&p.timeline).is_some_and(|h| {
            self.surfaces
                .drm
                .as_ref()
                .is_some_and(|d| d.signal(h, p.point).is_ok())
        });
        if !ok {
            self.surfaces.sync_errors += 1;
        }
        if Arc::strong_count(&p.timeline) == 2
            && let Some((_, handle)) = self
                .surfaces
                .timelines
                .remove(&(Arc::as_ptr(&p.timeline) as usize))
            && let Some(drm) = self.surfaces.drm.as_ref()
        {
            drm.destroy(handle);
        }
    }

    /// Signals a release point once frame `last` (the newest that may read its buffer) has
    /// completed.
    fn release_point_after(&mut self, p: SyncPoint, last: u64) {
        if last <= self.last_completed {
            self.signal_release(&p);
        } else {
            self.surfaces.release_points.push_back((last, p));
        }
    }

    fn commit_with_release(&mut self, surface: u64, commit: Commit, release: Option<SyncPoint>) {
        if !self.surfaces.surfaces.contains_key(&surface) {
            let Some(slot) = self.surfaces.alloc_slot() else {
                self.counters.requests_ignored += 1;
                return;
            };
            self.tables.surfaces.write(slot, SurfaceGpu::default());
            let entry = SurfaceEntry {
                slot,
                current: None,
                tex: 0,
                size: [0, 0],
                pending: None,
                shm_tex: 0,
                shm_size: [0, 0],
                mem: None,
                busy: None,
                shm_damage: Vec::new(),
                copies: None,
                recorded_rects: None,
                frame_requested: false,
                feedback: Vec::new(),
                window: None,
                current_release: None,
                view: SurfaceView::default(),
                y_inverted: false,
                queue: std::collections::VecDeque::new(),
                barrier: false,
                presentation_hint: PresentationHint::Vsync,
                content_type: ContentType::None,
                foreign_tex: None,
                flags: 0,
                latched_at: [0; LATCH_HISTORY],
                latches: 0,
            };
            self.surfaces.surfaces.insert(surface, entry);
        }
        let view = commit_view(&commit);
        if let Some(hotspot) = commit.cursor_hotspot {
            self.cursor_committed(surface, commit.attach, hotspot);
        }
        let Commit {
            serial,
            attach,
            damage,
            ready,
            wants_frame,
            wants_feedback,
            fifo_barrier,
            fifo_wait,
            target_time,
            presentation_hint,
            content_type,
            ..
        } = commit;
        if let Some(s) = self.surfaces.surfaces.get_mut(&surface) {
            s.presentation_hint = presentation_hint;
            s.content_type = content_type;
        }
        match attach {
            Attach::Buffer(buffer) => {
                if !self.surfaces.buffers.contains_key(&buffer) {
                    self.counters.requests_ignored += 1;
                    return;
                }
                let q = Queued {
                    serial,
                    buffer,
                    damage,
                    ready,
                    wants_frame,
                    wants_feedback,
                    release,
                    view,
                    fifo_barrier,
                    fifo_wait,
                    target_time,
                };
                let s = self
                    .surfaces
                    .surfaces
                    .get_mut(&surface)
                    .expect("inserted above");
                if s.queue.is_empty() && !fifo_wait && target_time.is_none() {
                    self.start_pending(surface, q);
                } else {
                    s.queue.push_back(q);
                    if s.queue.len() == 1 {
                        self.surfaces.queued.push(surface);
                    }
                    self.admit(surface, now_ns());
                    self.wake_for_timed();
                }
            }
            Attach::Unchanged => {
                let s = self
                    .surfaces
                    .surfaces
                    .get_mut(&surface)
                    .expect("inserted above");
                if wants_frame {
                    s.frame_requested = true;
                }
                if wants_feedback {
                    s.feedback.push((serial, self.serial + 1));
                }
                if wants_frame || wants_feedback {
                    self.surfaces.owing.push(surface);
                }
                let size = s.size;
                if s.view != view {
                    s.view = view;
                    if s.tex != 0 {
                        let rec = Surfaces::record(s.tex, size, s.y_inverted, &view, s.flags);
                        let slot = s.slot;
                        self.tables.surfaces.write(slot, rec);
                        self.damage_surface_whole(surface);
                    }
                } else if !damage.is_empty() {
                    self.damage_surface(surface, &clip_rects(&damage, size));
                } else if wants_frame {
                    self.dirty_surface_outputs(surface);
                }
                self.apply_opaque_region(surface);
                self.refresh_surface_flags(surface);
                if let Some(w) = self.surfaces.window_of(surface) {
                    self.refresh_occluder(w);
                }
            }
            Attach::Detach => {
                self.drain_queue(surface);
                self.supersede_pending(surface, None);
                let last = self.gfx.last_submitted();
                let s = self
                    .surfaces
                    .surfaces
                    .get_mut(&surface)
                    .expect("inserted above");
                let old_release = s.current_release.take();
                let old = s.current.take();
                s.tex = 0;
                let slot = s.slot;
                if wants_frame {
                    s.frame_requested = true;
                    self.surfaces.owing.push(surface);
                }
                let old_foreign = s.foreign_tex.take();
                self.tables.surfaces.write(slot, SurfaceGpu::default());
                if let Some(old) = old {
                    self.release_after(old, last);
                }
                if let Some(r) = old_release {
                    self.release_point_after(r, last);
                }
                self.surfaces.foreign_update(old_foreign, None);
                self.damage_surface_whole(surface);
                self.apply_opaque_region(surface);
                if let Some(w) = self.surfaces.window_of(surface) {
                    self.refresh_occluder(w);
                }
            }
        }
        self.arm_dirty(now_ns());
    }

    /// A commit with a buffer becomes the surface's pending one (replacing a pending commit not
    /// yet latched): ready now, waiting for its fence, or queued for its copy.
    fn start_pending(&mut self, surface: u64, q: Queued) {
        let Queued {
            serial,
            buffer,
            damage,
            ready,
            wants_frame,
            wants_feedback,
            release,
            view,
            fifo_barrier,
            ..
        } = q;
        let Some(b) = self.surfaces.buffers.get(&buffer) else {
            if let Some(r) = release {
                self.signal_release(&r);
            }
            return;
        };
        let is_shm = matches!(b.kind, BufKind::Shm(_));
        let size = b.size;
        self.supersede_pending(surface, Some(buffer));
        let state = if is_shm {
            let s = self
                .surfaces
                .surfaces
                .get_mut(&surface)
                .expect("inserted above");
            let whole = s.shm_size != size || s.shm_tex == 0;
            let rects = if whole {
                vec![[0, 0, size[0] as i32, size[1] as i32]]
            } else {
                clip_rects(&damage, size)
            };
            merge_rects(&mut s.shm_damage, &rects);
            PendState::Queued
        } else {
            let shown = self
                .surfaces
                .surfaces
                .get(&surface)
                .and_then(|s| s.window)
                .and_then(|w| self.surfaces.windows.get(w as usize))
                .is_some_and(|w| w.mapped && w.views != 0);
            match ready {
                Some(fd) if fence_signalled(&fd) => PendState::Ready,
                Some(fd) if shown => match self.hold_fence(surface, fd) {
                    Some(i) => PendState::Held(i),
                    None => PendState::Ready,
                },
                Some(fd) => match self.watch(surface, fd) {
                    Some(i) => PendState::Waiting(i),
                    None => PendState::Ready,
                },
                None => PendState::Ready,
            }
        };
        let s = self
            .surfaces
            .surfaces
            .get_mut(&surface)
            .expect("inserted above");
        s.pending = Some(Pending {
            serial,
            buffer,
            damage,
            state,
            wants_frame,
            wants_feedback,
            release,
            view,
            fifo_barrier,
        });
        match state {
            PendState::Ready => {
                self.surfaces.to_latch.push(surface);
                self.damage_surface_pending(surface);
            }
            PendState::Held(_) => {
                self.surfaces.to_latch.push(surface);
                self.dirty_surface_outputs(surface);
            }
            PendState::Queued => self.start_upload(surface),
            _ => {}
        }
    }

    /// Moves `surface`'s held-back commits that may be shown now into its pending slot, in order
    /// (S-10): a `fifo_wait` commit once nothing is pending and no barrier stands, a timed one once
    /// the frame being made is presented (at `t_present`) no earlier than its time. While some stay
    /// held back the outputs keep composing, so a timed commit is shown at its frame.
    fn admit(&mut self, surface: u64, t_present: Ns) {
        loop {
            let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
                return;
            };
            let Some(head) = s.queue.front() else {
                break;
            };
            if head.fifo_wait && (s.barrier || s.pending.is_some()) {
                break;
            }
            if head
                .target_time
                .is_some_and(|t| t > t_present.saturating_add(TIMING_SLACK_NS))
            {
                break;
            }
            let q = s.queue.pop_front().expect("a head");
            self.start_pending(surface, q);
        }
        if self
            .surfaces
            .surfaces
            .get(&surface)
            .is_none_or(|s| s.queue.is_empty())
        {
            self.surfaces.queued.retain(|&x| x != surface);
        }
    }

    /// A wake fired on output `o`: a held-back timed commit due by the frame after next makes the
    /// output compose, and its latch admits it when its frame comes (S-10).
    pub(crate) fn timed_wake(&mut self, o: usize, now: Ns) {
        self.media_wake(o, now);
        if self.surfaces.queued.is_empty() {
            return;
        }
        let horizon = now.saturating_add(2 * self.outputs[o].desc.period_ns);
        let Surfaces {
            queued,
            surfaces,
            to_latch,
            ..
        } = &mut self.surfaces;
        if queued
            .iter()
            .filter_map(|id| surfaces.get(id))
            .filter_map(|s| s.queue.front().and_then(|q| q.target_time))
            .any(|t| t <= horizon)
        {
            to_latch.extend_from_slice(queued);
            self.outputs[o].dirty = true;
        }
    }

    /// Held-back timed commits wake the outputs for the frame before their time (S-10): the frame
    /// composed then, or the one after it, is the first presented at or after that time.
    fn wake_for_timed(&mut self) {
        let Surfaces {
            queued, surfaces, ..
        } = &self.surfaces;
        let Some(t) = queued
            .iter()
            .filter_map(|id| surfaces.get(id))
            .filter_map(|s| s.queue.front().and_then(|q| q.target_time))
            .min()
        else {
            return;
        };
        let now = now_ns();
        for o in 0..self.outputs.len() {
            let period = self.outputs[o].desc.period_ns;
            let action = self.outputs[o]
                .clock
                .request_wake(now, t.saturating_sub(period + period / 2));
            super::set_timer(&self.outputs[o].timer, action);
        }
    }

    /// The surface's held-back commits are dropped (detached, destroyed): discarded, their buffers
    /// and release points given back.
    fn drain_queue(&mut self, surface: u64) {
        let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
            return;
        };
        if s.queue.is_empty() {
            return;
        }
        let queue = std::mem::take(&mut s.queue);
        s.barrier = false;
        let keep = [s.current, s.pending.as_ref().map(|p| p.buffer)];
        if queue.iter().any(|q| q.wants_frame) {
            s.frame_requested = true;
            self.surfaces.owing.push(surface);
        }
        for q in queue {
            if q.wants_feedback {
                self.surfaces.events.push(SurfaceEvent::Discarded {
                    surface,
                    through: q.serial,
                });
            }
            if !keep.contains(&Some(q.buffer)) {
                self.surfaces
                    .events
                    .push(SurfaceEvent::Release { buffer: q.buffer });
                if self
                    .surfaces
                    .buffers
                    .get(&q.buffer)
                    .is_some_and(|b| b.destroyed)
                {
                    self.forget_buffer(q.buffer);
                }
            }
            if let Some(r) = q.release {
                self.signal_release(&r);
            }
        }
        self.surfaces.queued.retain(|&x| x != surface);
    }

    /// The program destroyed a surface: its buffers are released once no frame samples them.
    pub fn destroy_surface(&mut self, surface: u64) {
        self.capture_window_gone(surface);
        self.surfaces.cursors.remove(&surface);
        self.surfaces.opaque.remove(&surface);
        self.surfaces.opaque_pending.remove(&surface);
        self.drain_queue(surface);
        self.supersede_pending(surface, None);
        let last = self.gfx.last_submitted();
        let Some(s) = self.surfaces.surfaces.remove(&surface) else {
            return;
        };
        self.tables.surfaces.write(s.slot, SurfaceGpu::default());
        self.surfaces.free_slots.push(s.slot);
        if let Some(old) = s.current {
            self.release_after(old, last);
        }
        if let Some(r) = s.current_release {
            self.release_point_after(r, last);
        }
        if s.shm_tex != 0 {
            self.gfx.drop_texture(s.shm_tex);
        }
        self.surfaces.foreign_update(s.foreign_tex, None);
        if let Some(w) = s.window
            && let Some(win) = self.surfaces.windows.get(w as usize)
        {
            let tree: Vec<TreeSurface> = win
                .tree
                .iter()
                .copied()
                .filter(|t| t.surface != surface)
                .collect();
            let h = self.shell.placements.half_ext[win.row as usize];
            self.set_window_tree(w, [2.0 * h[0], 2.0 * h[1]], &tree);
        }
        self.sweep_timelines();
    }

    /// Maps a program window: a placement in `workspace` at `pose` whose content is the surface
    /// tree `tree` (window-local logical px, paint order). Returns the window's id.
    pub fn map_window(
        &mut self,
        workspace: u8,
        pose: Pose,
        size: [f32; 2],
        tree: &[TreeSurface],
    ) -> Option<u32> {
        let row = self.shell.add_placement(
            workspace,
            pose,
            [size[0] * 0.5, size[1] * 0.5, 0.0],
            0,
            Authority::Authored,
        )?;
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        let id = self.surfaces.windows.len() as u32;
        self.surfaces.windows.push(WindowContent {
            before_mount: None,
            row,
            tree: Vec::new(),
            chunk: ArenaRange::EMPTY,
            bounds: Rect::from_xywh(0.0, 0.0, size[0], size[1]),
            views: 0,
            shown_in: 0,
            frame_views: 0,
            told: (0, 0),
            mapped: true,
            occluder: None,
        });
        self.shell.placements.content[row as usize] = ContentRef::Window(id);
        self.set_window_tree(id, size, tree);
        self.row_appeared(row);
        Some(id)
    }

    pub(crate) fn window_mounted(&self, window: u32) -> bool {
        self.surfaces
            .windows
            .get(window as usize)
            .is_some_and(|w| w.before_mount.is_some())
    }

    /// Move the actual surface tree, keeping the window id and the client input
    /// and callback paths. The panel occupies 70% of the limiting dimension.
    pub fn mount_window(&mut self, window: u32, turn: Option<i8>) {
        use lince_world::math::{Quat, Vec3};
        let Some(row) = self
            .surfaces
            .windows
            .get(window as usize)
            .filter(|w| w.mapped)
            .map(|w| w.row)
        else {
            return;
        };
        let i = row as usize;
        let workspace = self.shell.placements.workspace[i];
        let current = self.shell.placements.resolved[i];
        let half = self.shell.placements.half_ext[i];
        let old = &mut self.surfaces.windows[window as usize].before_mount;
        let pose = if let Some(steps) = turn {
            let Some(camera) = self
                .shell
                .views
                .iter()
                .enumerate()
                .filter(|(_, v)| v.workspace == workspace)
                .find_map(|(v, _)| self.spatial.view(v as u32).map(|s| s.camera))
            else {
                return;
            };
            let mut pose = current;
            if old.is_none() || steps == 0 {
                old.get_or_insert(current);
                let distance = 150.0f64.max(4.0 * camera.near as f64);
                pose.pos = (camera.pos + camera.forward().as_dvec3() * distance).to_array();
                pose.rot = camera.orient.to_array();
                pose.scale = 0.7 * distance as f32
                    / (camera.focal() * half[1].max(half[0] / camera.aspect).max(1.));
            }
            let yaw = Quat::from_axis_angle(Vec3::Y, f32::from(steps) * std::f32::consts::PI / 12.);
            pose.rot = (Quat::from_array(pose.rot) * yaw).normalize().to_array();
            pose
        } else {
            let Some(pose) = old.take() else {
                return;
            };
            pose
        };
        self.links.ui_tx.send(lince_wire::UiEvent::MountedWindow {
            window,
            workspace: turn.map(|_| workspace),
        });
        let bounds = self.surfaces.windows[window as usize].bounds;
        self.hold_back_row(row);
        self.damage_row(row, &bounds);
        self.shell.placements.resolved[i] = pose;
        self.shell.placements.refresh_bounds(row);
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell.mark_placements_changed(workspace);
        self.damage_row(row, &bounds);
    }

    /// Replaces a window's surface tree (a popup opened, a subsurface moved) and its size.
    /// Re-encodes its Surface prims: O(surfaces of the tree).
    pub fn set_window_tree(&mut self, window: u32, size: [f32; 2], tree: &[TreeSurface]) {
        if self.shell.sizing.transacting() && self.hold_window_tree(window, size, tree) {
            return;
        }
        let Some(win) = self.surfaces.windows.get(window as usize) else {
            return;
        };
        let row = win.row;
        let old_bounds = win.bounds;
        let old_tree = win.tree.clone();
        for t in &old_tree {
            if let Some(s) = self.surfaces.surfaces.get_mut(&t.surface) {
                s.window = None;
            }
        }
        let mut prims = std::mem::take(&mut self.scratch_prims);
        prims.clear();
        for t in tree {
            if !self.surfaces.surfaces.contains_key(&t.surface) {
                self.commit(
                    t.surface,
                    Commit {
                        attach: Attach::Unchanged,
                        ..Default::default()
                    },
                );
            }
            if let Some(s) = self.surfaces.surfaces.get_mut(&t.surface) {
                s.window = Some(window);
                prims.push(Prim::surface(
                    Kind::Surface,
                    [t.offset[0], t.offset[1], t.size[0], t.size[1]],
                    s.slot,
                    0xFFFF_FFFF,
                    prim_flags::ROOT_DIRECT,
                    row,
                    0,
                ));
            }
        }
        let count = prims.len() as u32;
        let chunk = match self.arena_alloc.alloc(count) {
            Some(range)
                if count == 0 || self.arena.write(range.block, range.first, &prims).is_ok() =>
            {
                range
            }
            Some(range) => {
                self.arena_alloc.free(range);
                ArenaRange::EMPTY
            }
            None => ArenaRange::EMPTY,
        };
        self.scratch_prims = prims;
        let bounds = tree
            .iter()
            .fold(Rect::from_xywh(0.0, 0.0, size[0], size[1]), |b, t| {
                b.union(&Rect::from_xywh(
                    t.offset[0],
                    t.offset[1],
                    t.size[0],
                    t.size[1],
                ))
            });
        let old_chunk = std::mem::replace(&mut self.surfaces.windows[window as usize].chunk, chunk);
        {
            let win = &mut self.surfaces.windows[window as usize];
            win.tree = tree.to_vec();
            win.bounds = bounds;
        }
        if !old_chunk.is_empty() {
            self.retire_stage_range(old_chunk);
        }
        for t in tree {
            self.refresh_surface_flags(t.surface);
        }
        let half = [size[0] * 0.5, size[1] * 0.5];
        let pl = &mut self.shell.placements;
        if pl.half_ext[row as usize][0] != half[0] || pl.half_ext[row as usize][1] != half[1] {
            pl.half_ext[row as usize] = [half[0], half[1], 0.0];
            pl.refresh_bounds(row);
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
        }
        let ws = self.shell.placements.workspace[row as usize];
        self.shell.mark_placements_changed(ws);
        if let Some(w) = self.shell.workspaces.get(ws as usize) {
            for &v in &w.shown_by {
                self.shell.views[v as usize].list_dirty = true;
            }
        }
        self.damage_row(row, &old_bounds.union(&bounds));
        self.refresh_occluder(window);
        self.capture_window_changed(window);
        self.arm_dirty(now_ns());
    }

    /// Unmaps a window: its placement is hidden and its prims are no longer drawn.
    pub fn unmap_window(&mut self, window: u32) {
        let Some(win) = self.surfaces.windows.get_mut(window as usize) else {
            return;
        };
        if !win.mapped {
            return;
        }
        if win.before_mount.take().is_some() {
            self.links.ui_tx.send(lince_wire::UiEvent::MountedWindow {
                window,
                workspace: None,
            });
        }
        win.mapped = false;
        let row = win.row;
        let roots: Vec<u64> = win.tree.iter().map(|t| t.surface).collect();
        for root in roots {
            self.capture_window_gone(root);
        }
        self.set_hidden(row, true);
        self.refresh_occluder(window);
        self.refresh_window_views(window);
        self.input_window_unmapped(window);
        self.arm_dirty(now_ns());
    }

    /// The placement of a window.
    pub fn window_row(&self, window: u32) -> Option<Row> {
        self.surfaces.windows.get(window as usize).map(|w| w.row)
    }

    /// Takes the surface events produced so far (releases, frame callbacks, presentation).
    pub fn take_surface_events(&mut self, out: &mut Vec<SurfaceEvent>) {
        out.append(&mut self.surfaces.events);
    }

    /// The surface API through the control ring (tests, synthetic producers).
    pub(crate) fn on_surface_ctl(&mut self, op: crate::stage::proto::SurfaceCtl) {
        use crate::stage::proto::SurfaceCtl as C;
        match op {
            C::ImportDmabuf {
                buffer,
                desc,
                reply,
            } => {
                let r = self.import_dmabuf(buffer, &desc);
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            C::ImportShm {
                buffer,
                desc,
                reply,
            } => {
                let r = self.import_shm(buffer, desc);
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            C::DestroyBuffer { buffer } => self.destroy_buffer(buffer),
            C::Commit { surface, commit } => self.commit(surface, commit),
            C::CommitExplicit {
                surface,
                commit,
                sync,
                release_unused,
            } => self.commit_explicit(surface, commit, sync, release_unused),
            C::DestroySurface { surface } => self.destroy_surface(surface),
            C::MapWindow {
                workspace,
                pose,
                size,
                tree,
                reply,
            } => {
                let _ = reply.send(self.map_window(workspace, pose, size, &tree));
            }
            C::SetWindowTree { window, size, tree } => self.set_window_tree(window, size, &tree),
            C::UnmapWindow { window } => self.unmap_window(window),
            C::Formats { reply } => {
                let _ = reply.send(self.dmabuf_formats());
            }
            C::Probe { surface, reply } => {
                let _ = reply.send(self.surface_probe(surface));
            }
            C::StreamProbe { slot, reply } => {
                let _ = reply.send(self.stream_probe(slot));
            }
            C::StreamsLost => self.surfaces.media.lose(),
            C::ImportCaptureDmabuf {
                buffer,
                desc,
                reply,
            } => {
                let r = self.import_capture_dmabuf(buffer, &desc);
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            C::Capture {
                frame,
                session,
                target,
                dst,
                damage,
                immediate,
            } => self.capture(frame, session, target, dst, &damage, false, immediate),
            C::CancelCapture { frame } => self.cancel_capture(frame),
            C::AllowWindowCapture { window, allowed } => {
                self.set_window_capture_allowed(window, allowed)
            }
            C::OpaqueRegion { surface, rects } => self.set_opaque_region(surface, &rects),
            C::ScanoutTranche { output, reply } => {
                let _ = reply.send(if output < self.outputs.len() {
                    self.host.scanout_tranche(output)
                } else {
                    None
                });
            }
        }
    }

    /// Puts a readiness fence into the epoll set. `None` if it cannot be watched (then the
    /// buffer is treated as ready: an fd that cannot be polled cannot be waited for either).
    fn watch(&mut self, surface: u64, fd: OwnedFd) -> Option<usize> {
        let w = &mut self.surfaces.watches;
        let i = match self.surfaces.free_watches.pop() {
            Some(i) => i,
            None if w.len() < MAX_WATCHES => {
                w.push(None);
                w.len() - 1
            }
            None => return None,
        };
        if epoll::add(
            &self.epoll,
            &fd,
            epoll::EventData::new_u64(TOK_READY + i as u64),
            epoll::EventFlags::IN,
        )
        .is_err()
        {
            self.surfaces.free_watches.push(i);
            return None;
        }
        self.surfaces.watches[i] = Some((surface, fd));
        Some(i)
    }

    /// Keeps a readiness fence aside, out of the epoll set, for the next latch (DR-61). `None` if
    /// no entry is free (the buffer is then treated as ready, as `watch` does).
    fn hold_fence(&mut self, surface: u64, fd: OwnedFd) -> Option<usize> {
        let w = &mut self.surfaces.watches;
        let i = match self.surfaces.free_watches.pop() {
            Some(i) => i,
            None if w.len() < MAX_WATCHES => {
                w.push(None);
                w.len() - 1
            }
            None => return None,
        };
        self.surfaces.watches[i] = Some((surface, fd));
        Some(i)
    }

    /// The latch looks at a held commit's fence again (DR-61): signalled, the commit is ready and
    /// latched by this latch; not yet, its fence joins the epoll set and the frame after it signals
    /// shows the buffer.
    fn recheck_held(&mut self, surface: u64, i: usize) {
        let Some(Some((_, fd))) = self.surfaces.watches.get(i) else {
            return;
        };
        let state = if fence_signalled(fd) {
            self.surfaces.held_latched += 1;
            None
        } else if epoll::add(
            &self.epoll,
            fd,
            epoll::EventData::new_u64(TOK_READY + i as u64),
            epoll::EventFlags::IN,
        )
        .is_ok()
        {
            self.surfaces.held_watched += 1;
            Some(PendState::Waiting(i))
        } else {
            None
        };
        if state.is_none() {
            self.surfaces.watches[i] = None;
            self.surfaces.free_watches.push(i);
        }
        if let Some(p) = self
            .surfaces
            .surfaces
            .get_mut(&surface)
            .and_then(|s| s.pending.as_mut())
            && p.state == PendState::Held(i)
        {
            p.state = state.unwrap_or(PendState::Ready);
        }
    }

    /// Lets go of a held commit's fence (DR-61): it is in no epoll set.
    fn release_hold(&mut self, i: usize) {
        if let Some(entry) = self.surfaces.watches.get_mut(i)
            && entry.take().is_some()
        {
            self.surfaces.free_watches.push(i);
        }
    }

    fn unwatch(&mut self, i: usize) {
        if let Some((_, fd)) = self.surfaces.watches.get_mut(i).and_then(Option::take) {
            let _ = epoll::delete(&self.epoll, &fd);
            self.surfaces.free_watches.push(i);
        }
    }

    /// A readiness fence signalled: the buffer may be shown. Damage follows at the latch.
    pub(crate) fn on_surface_ready(&mut self, i: usize) {
        let Some((surface, fd)) = self.surfaces.watches.get_mut(i).and_then(Option::take) else {
            return;
        };
        let _ = epoll::delete(&self.epoll, &fd);
        self.surfaces.free_watches.push(i);
        if let Some(p) = self
            .surfaces
            .surfaces
            .get_mut(&surface)
            .and_then(|s| s.pending.as_mut())
            && p.state == PendState::Waiting(i)
        {
            p.state = PendState::Ready;
            self.surfaces.to_latch.push(surface);
            self.damage_surface_pending(surface);
        }
    }

    /// A pending commit is replaced (or the surface goes): its buffer goes back to the program
    /// unless it is shown, and its feedback is discarded.
    fn supersede_pending(&mut self, surface: u64, next: Option<u64>) {
        let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
            return;
        };
        let Some(p) = s.pending.take() else {
            return;
        };
        let current = s.current;
        if p.wants_feedback {
            self.surfaces.events.push(SurfaceEvent::Discarded {
                surface,
                through: p.serial,
            });
        }
        if p.wants_frame {
            s.frame_requested = true;
            self.surfaces.owing.push(surface);
        }
        match p.state {
            PendState::Waiting(i) => self.unwatch(i),
            PendState::Held(i) => self.release_hold(i),
            _ => {}
        }
        if p.buffer != current.unwrap_or(u64::MAX)
            && Some(p.buffer) != next
            && !matches!(p.state, PendState::Copied)
        {
            self.surfaces
                .events
                .push(SurfaceEvent::Release { buffer: p.buffer });
            if self
                .surfaces
                .buffers
                .get(&p.buffer)
                .is_some_and(|b| b.destroyed)
            {
                self.forget_buffer(p.buffer);
            }
        }
        if let Some(r) = p.release {
            self.signal_release(&r);
        }
    }

    /// Buffer `buffer` goes back to its program once frame `last` has completed.
    fn release_after(&mut self, buffer: u64, last: u64) {
        if last <= self.last_completed {
            self.give_back(buffer);
        } else {
            self.surfaces.retire.push_back((last, buffer));
        }
    }

    /// Hands a shared-memory commit to the upload worker if the surface's upload buffer is home.
    fn start_upload(&mut self, surface: u64) {
        let Some(s) = self.surfaces.surfaces.get(&surface) else {
            return;
        };
        let Some(p) = s.pending.as_ref() else {
            return;
        };
        if p.state != PendState::Queued || s.busy.is_some() {
            return;
        }
        let Some(BufferEntry {
            kind: BufKind::Shm(desc),
            size,
            ..
        }) = self.surfaces.buffers.get(&p.buffer)
        else {
            return;
        };
        let (size, copy, fourcc) = (*size, desc.copy.clone(), desc.fourcc);
        let serial = p.serial;
        if s.shm_size != size || s.shm_tex == 0 {
            let old_tex = s.shm_tex;
            let tex = match self.gfx.create_owned(size[0], size[1], fourcc) {
                Ok(t) => t,
                Err(_) => {
                    self.counters.frames_skipped += 1;
                    return;
                }
            };
            if old_tex != 0 {
                self.gfx.drop_texture(old_tex);
            }
            let s = self
                .surfaces
                .surfaces
                .get_mut(&surface)
                .expect("checked above");
            s.shm_tex = tex;
            s.shm_size = size;
            s.mem = None;
        }
        let need = size[0] as usize * size[1] as usize * 4;
        let mem = match self
            .surfaces
            .surfaces
            .get_mut(&surface)
            .and_then(|s| s.mem.take())
        {
            Some(m) if m.len() >= need => m,
            _ => match self.gfx.upload_mem(need) {
                Ok(m) => m,
                Err(_) => {
                    self.counters.frames_skipped += 1;
                    return;
                }
            },
        };
        self.ensure_upload_worker();
        let s = self
            .surfaces
            .surfaces
            .get_mut(&surface)
            .expect("checked above");
        let rects = std::mem::take(&mut s.shm_damage);
        if let Some(p) = s.pending.as_mut() {
            p.state = PendState::Uploading;
        }
        if let Some(tx) = self.surfaces.upload_tx.as_mut() {
            tx.send(UploadJob {
                surface,
                serial,
                mem,
                copy,
                rects,
                width: size[0],
            });
            tx.flush();
        }
    }

    fn ensure_upload_worker(&mut self) {
        if self.surfaces.upload_tx.is_some() {
            return;
        }
        let wake = Wake::parked();
        let (tx, worker_rx) = mailbox::<UploadJob>(64, Some(wake.clone()));
        let (worker_tx, rx) = mailbox::<UploadDone>(64, Some(self.links.wake.clone()));
        if let Ok(join) = std::thread::Builder::new()
            .name("upload".into())
            .spawn(move || upload_worker(wake, worker_rx, worker_tx))
        {
            self.surfaces.upload_tx = Some(tx);
            self.surfaces.upload_rx = Some(rx);
            self.surfaces.upload_join = Some(join);
        }
    }

    /// Copies the worker finished: the shm buffer goes back to its program at once; the GPU copy
    /// and the latch happen at the next compose. Returns whether anything arrived.
    pub(crate) fn on_uploads(&mut self) -> bool {
        let pictures = self.on_image_results() | self.on_capture_results() | self.on_media();
        let mut done = Vec::new();
        if let Some(rx) = self.surfaces.upload_rx.as_mut() {
            while let Some(d) = rx.recv() {
                done.push(d);
            }
        }
        let any = pictures || !done.is_empty();
        for d in done {
            let UploadDone {
                surface,
                serial,
                mem,
                rects,
                ok,
            } = d;
            let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
                continue;
            };
            let current_pending = s
                .pending
                .as_ref()
                .is_some_and(|p| p.serial == serial && p.state == PendState::Uploading);
            if !current_pending || !ok {
                merge_rects(&mut s.shm_damage, &rects);
                s.mem = Some(mem);
                if let Some(p) = s.pending.as_mut()
                    && p.state == PendState::Uploading
                {
                    p.state = PendState::Queued;
                }
                self.start_upload(surface);
                continue;
            }
            s.copies = Some((rects, mem));
            self.surfaces.copying.push(surface);
            if let Some(p) = s.pending.as_mut() {
                p.state = PendState::Copied;
                let buffer = p.buffer;
                self.surfaces.events.push(SurfaceEvent::Release { buffer });
            }
            self.surfaces.to_latch.push(surface);
            self.damage_surface_pending(surface);
        }
        any
    }

    /// Compose step 4: every pending buffer that may be shown becomes current. O(commits).
    pub(crate) fn latch_surfaces(&mut self, t_present: Ns) {
        if !self.surfaces.queued.is_empty() {
            for surface in self.surfaces.queued.clone() {
                self.admit(surface, t_present);
            }
        }
        if self.surfaces.to_latch.is_empty() {
            if !self.surfaces.queued.is_empty() {
                self.wake_for_timed();
            }
            return;
        }
        let frame = self.serial + 1;
        let last = self.gfx.last_submitted();
        let mut latched = std::mem::take(&mut self.surfaces.to_latch);
        latched.sort_unstable();
        latched.dedup();
        let holding = self.shell.sizing.transacting();
        for &surface in &latched {
            if holding && self.latch_held(surface) {
                continue;
            }
            if let Some(PendState::Held(i)) = self
                .surfaces
                .surfaces
                .get(&surface)
                .and_then(|s| s.pending.as_ref())
                .map(|p| p.state)
            {
                self.recheck_held(surface, i);
            }
            let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
                continue;
            };
            let Some(p) = s
                .pending
                .take_if(|p| matches!(p.state, PendState::Ready | PendState::Copied))
            else {
                continue;
            };
            let Some(b) = self.surfaces.buffers.get(&p.buffer) else {
                continue;
            };
            let (tex, y_inverted, size, foreign) = match b.kind {
                BufKind::Dmabuf { tex, .. } => (tex, b.y_inverted, b.size, Some(tex)),
                BufKind::Shm(_) => (s.shm_tex, false, b.size, None),
            };
            let old_foreign = std::mem::replace(&mut s.foreign_tex, foreign);
            s.latched_at[(s.latches % LATCH_HISTORY as u64) as usize] = now_ns();
            s.latches += 1;
            let old = if matches!(b.kind, BufKind::Dmabuf { .. }) {
                s.current.replace(p.buffer)
            } else {
                s.current.take()
            };
            let first_or_resized =
                s.tex == 0 || s.size != size || s.view != p.view || s.y_inverted != y_inverted;
            s.tex = tex;
            s.size = size;
            s.view = p.view;
            s.y_inverted = y_inverted;
            let old_release = std::mem::replace(&mut s.current_release, p.release.clone());
            if p.wants_frame {
                s.frame_requested = true;
            }
            if p.wants_feedback {
                s.feedback.push((p.serial, frame));
            }
            if p.wants_frame || p.wants_feedback {
                self.surfaces.owing.push(surface);
            }
            if p.fifo_barrier {
                s.barrier = true;
                self.surfaces.barriers.push(surface);
            }
            let slot = s.slot;
            let damage = if first_or_resized {
                vec![full(size)]
            } else {
                clip_rects(&p.damage, size)
            };
            self.tables.surfaces.write(
                slot,
                Surfaces::record(tex, size, y_inverted, &p.view, s.flags),
            );
            if let Some(old) = old
                && old != p.buffer
                && matches!(
                    self.surfaces.buffers.get(&old).map(|b| &b.kind),
                    Some(BufKind::Dmabuf { .. })
                )
            {
                self.release_after(old, last);
            }
            if let Some(r) = old_release {
                match old.filter(|b| self.surfaces.planes.held.contains_key(b)) {
                    Some(b) => self.surfaces.planes.deferred_points.push((b, r)),
                    None => self.release_point_after(r, last),
                }
            }
            self.surfaces.foreign_update(old_foreign, foreign);
            self.damage_surface(surface, &damage);
            self.apply_opaque_region(surface);
            self.refresh_surface_flags(surface);
            if let Some(w) = self.surfaces.window_of(surface) {
                self.refresh_occluder(w);
                self.capture_window_changed(w);
            }
        }
        self.surfaces.to_latch = latched;
        self.surfaces.to_latch.clear();
        for surface in std::mem::take(&mut self.surfaces.barriers) {
            if let Some(s) = self.surfaces.surfaces.get_mut(&surface) {
                s.barrier = false;
            }
            self.admit(surface, now_ns());
        }
        if !self.surfaces.queued.is_empty() {
            self.wake_for_timed();
        }
    }

    /// A commit of a program's cursor surface (`Commit::cursor_hotspot`): a shared-memory buffer is
    /// read into its cursor image now, while the program may not touch it (≤ 256 × 256, once per
    /// commit); a commit without a buffer moves the hotspot; a dmabuf drops the image (the default
    /// arrow). The pointer's cursor picks it up at the next cursor commit.
    fn cursor_committed(&mut self, surface: u64, attach: Attach, hotspot: [i32; 2]) {
        let image = match attach {
            Attach::Buffer(b) => match self.surfaces.buffers.get(&b).map(|e| &e.kind) {
                Some(BufKind::Shm(desc)) => read_cursor(desc, hotspot),
                _ => None,
            },
            Attach::Unchanged => {
                self.surfaces
                    .cursors
                    .get(&surface)
                    .map(|(_, i)| crate::host::CursorImage {
                        hotspot,
                        ..i.clone()
                    })
            }
            _ => None,
        };
        match image {
            Some(image) => {
                self.surfaces.cursor_serial += 1;
                self.surfaces
                    .cursors
                    .insert(surface, (self.surfaces.cursor_serial, image));
            }
            None => {
                self.surfaces.cursors.remove(&surface);
            }
        }
    }

    /// Marks the outputs that show a surface's window as needing a look (a frame callback is owed).
    fn dirty_surface_outputs(&mut self, surface: u64) {
        let Some(row) = self
            .surfaces
            .surfaces
            .get(&surface)
            .and_then(|s| s.window)
            .and_then(|w| self.surfaces.windows.get(w as usize))
            .map(|w| w.row)
        else {
            return;
        };
        let ws = self.shell.placements.workspace[row as usize] as usize;
        if let Some(w) = self.shell.workspaces.get(ws) {
            for &v in &w.shown_by {
                let o = self.shell.views[v as usize].output as usize;
                self.outputs[o].dirty = true;
            }
        }
    }

    /// The cursor image of a program's cursor surface (`Commit::cursor_hotspot`) and its serial,
    /// new with every image or hotspot: what the pointer shows while that program's cursor is its
    /// surface (`ProgramCursor::Surface`). `None`: no shared-memory image (the default arrow).
    pub fn program_cursor_image(&self, surface: u64) -> Option<(u64, &crate::host::CursorImage)> {
        self.surfaces.program_cursor_image(surface)
    }

    /// What the Stage holds for a surface: tests and the proof.
    pub fn surface_probe(&self, surface: u64) -> Option<SurfaceProbe> {
        let s = self.surfaces.surfaces.get(&surface)?;
        Some(SurfaceProbe {
            slot: s.slot,
            current: s.current,
            tex: s.tex,
            size: s.size,
            pending: s.pending.as_ref().map(|p| p.buffer),
            window: s.window,
            timelines: self.surfaces.timelines.len() as u32,
            timeline_imports: self.surfaces.timeline_imports,
            held_latched: self.surfaces.held_latched,
            held_watched: self.surfaces.held_watched,
            flags: s.flags,
        })
    }

    /// Damages rectangles of a surface (buffer px), mapped into its window's placement.
    fn damage_surface(&mut self, surface: u64, rects: &[[i32; 4]]) {
        let Some(s) = self.surfaces.surfaces.get(&surface) else {
            return;
        };
        let Some(win) = s.window.and_then(|w| self.surfaces.windows.get(w as usize)) else {
            return;
        };
        let Some(t) = win.tree.iter().find(|t| t.surface == surface) else {
            return;
        };
        let (row, exact) = (win.row, win.occluder.is_some());
        let size = s.size;
        let view = s.view;
        if rects.is_empty() || size[0] == 0 || size[1] == 0 {
            return;
        }
        let ([ox, oy], [tw, th]) = (t.offset, t.size);
        let local = |r: &[i32; 4]| {
            view.unit_rect(size, r).map(|[s0, t0, s1, t1]| {
                Rect::from_xywh(ox + s0 * tw, oy + t0 * th, (s1 - s0) * tw, (t1 - t0) * th)
            })
        };
        let areas: Vec<Rect> = if rects.len() <= MAX_SEPARATE_DAMAGE {
            rects.iter().filter_map(local).collect()
        } else {
            vec![
                rects
                    .iter()
                    .filter_map(local)
                    .fold(Rect::EMPTY, |a, r| a.union(&r)),
            ]
        };
        let whole = Rect::from_xywh(ox, oy, tw, th);
        for area in &areas {
            self.damage_in_window(row, exact, &whole, area);
        }
    }

    /// Damages `area` (window-local logical px) of `surface` (its rectangle in the window) in the
    /// window at placement `row` on every output that shows it: that rectangle mapped through the
    /// placement, not the whole window (`damage_row` grows to the placement's box, right for items,
    /// too much for a video in a browser). Exact for a window that hides what lies below it (its
    /// pixels are its buffer's, with nothing blended at its edges) and cut to the px its surface
    /// paints (`compose::painted_box`: the quad has hard edges), so a frame that changed only such
    /// a window lies inside its hole and leaves everything below it out (DR-40); 2 px of margin
    /// otherwise.
    fn damage_in_window(&mut self, row: Row, exact: bool, surface: &Rect, area: &Rect) {
        let pl = &self.shell.placements;
        let i = row as usize;
        let (Some(pose), Some(&h)) = (pl.resolved.get(i), pl.half_ext.get(i)) else {
            return;
        };
        let (origin, m0, m1) = crate::shell::placements::frame_of(pose, h);
        let map = |r: &Rect| {
            let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)];
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for (x, y) in corners {
                let wx = origin[0] + (m0[0] * x + m1[0] * y) as f64;
                let wy = origin[1] + (m0[1] * x + m1[1] * y) as f64;
                (x0, y0, x1, y1) = (x0.min(wx), y0.min(wy), x1.max(wx), y1.max(wy));
            }
            crate::geom::DRect { x0, y0, x1, y1 }
        };
        let world = map(area);
        let exact = exact && !pose.is_rotated();
        let painted = exact.then(|| map(surface));
        let pad = if exact { 0 } else { 2 };
        let rank = pl.z_rank[i];
        let Some(ws) = self.shell.workspaces.get(pl.workspace[i] as usize) else {
            return;
        };
        for &v in &ws.shown_by {
            let view = &self.shell.views[v as usize];
            let o = view.output as usize;
            if self.surfaces.planes.on_overlay(o, row) {
                self.surfaces.planes.set_overlay_due(o, true);
                self.outputs[o].dirty = true;
                continue;
            }
            let mut r = view.device_rect(&world, pad).intersect(&view.target);
            if let Some(s) = painted.as_ref().filter(|_| view.camera.rot == 0.0) {
                r = r.intersect(&super::compose::painted_box(view, s));
            }
            let out = &mut self.outputs[o];
            out.damage.add(r, rank);
            out.dirty = true;
        }
    }

    /// Damages a surface's whole box in its window.
    fn damage_surface_whole(&mut self, surface: u64) {
        let Some(s) = self.surfaces.surfaces.get(&surface) else {
            return;
        };
        let Some(t) = s
            .window
            .and_then(|w| self.surfaces.windows.get(w as usize))
            .and_then(|win| {
                win.tree
                    .iter()
                    .find(|t| t.surface == surface)
                    .map(|t| (win.row, win.occluder.is_some(), *t))
            })
        else {
            return;
        };
        let (row, exact, t) = t;
        let whole = Rect::from_xywh(t.offset[0], t.offset[1], t.size[0], t.size[1]);
        self.damage_in_window(row, exact, &whole, &whole);
    }

    /// Damage for a pending buffer that became ready: its whole surface when its size differs.
    fn damage_surface_pending(&mut self, surface: u64) {
        let Some(s) = self.surfaces.surfaces.get(&surface) else {
            return;
        };
        let damage = s
            .pending
            .as_ref()
            .map(|p| p.damage.clone())
            .unwrap_or_default();
        let new_size = s
            .pending
            .as_ref()
            .and_then(|p| self.surfaces.buffers.get(&p.buffer))
            .map(|b| b.size);
        let visible = s
            .window
            .and_then(|w| self.surfaces.windows.get(w as usize))
            .is_some_and(|w| w.mapped && w.views != 0);
        if !visible {
            self.latch_surfaces(now_ns());
            return;
        }
        if s.tex == 0 || new_size.is_some_and(|n| n != s.size) {
            self.damage_surface_whole(surface);
        } else {
            let rects = clip_rects(&damage, s.size);
            self.damage_surface(surface, &rects);
        }
        self.dirty_surface_outputs(surface);
    }

    /// A frame of output `o` went out — composed and submitted, scanned out directly, a cursor-only
    /// commit, or found to need nothing — for the vblank `target`: frame callbacks owed to the
    /// surfaces of windows visible there (`wl_callback.done`). Sent now rather than at the flip, so
    /// a program's next commit has a whole refresh until the latch of the frame after, whatever this
    /// output's lead (DR-37); its timestamp is the vblank before `target`, never later than now.
    /// Presentation feedback stays at the flip (`surfaces_shown`).
    pub(crate) fn surfaces_frame_done(&mut self, o: usize, target: Ns) {
        if self.surfaces.answered.len() <= o {
            self.surfaces.answered.resize(o + 1, 0);
        }
        self.surfaces.answered[o] = self.surfaces.answered[o].max(target);
        if self.surfaces.owing.is_empty() || callbacks_at_flip() {
            return;
        }
        let views: u64 = self.outputs[o]
            .views
            .iter()
            .filter(|&&v| v < 64)
            .fold(0, |m, &v| m | 1 << v);
        let period = self.outputs[o].desc.period_ns;
        let time_ms = (target.saturating_sub(period).min(now_ns()) / 1_000_000) as u32;
        let Surfaces {
            surfaces,
            windows,
            events,
            owing,
            owing_walk,
            ..
        } = &mut self.surfaces;
        std::mem::swap(owing, owing_walk);
        owing_walk.sort_unstable();
        owing_walk.dedup();
        for &id in owing_walk.iter() {
            let Some(s) = surfaces.get_mut(&id) else {
                continue;
            };
            if s.frame_requested
                && s.window
                    .and_then(|w| windows.get(w as usize))
                    .is_some_and(|w| w.mapped && w.frame_views & views != 0)
            {
                s.frame_requested = false;
                events.push(SurfaceEvent::FrameDone {
                    surface: id,
                    time_ms,
                });
            }
            if s.frame_requested || !s.feedback.is_empty() {
                owing.push(id);
            }
        }
        owing_walk.clear();
    }

    /// Frame `serial` of output `o` was shown at `ts` (or, with `presented == false`, the
    /// output went idle without a frame): presentation feedback for the surfaces of windows
    /// visible there. Called when the frame reached the screen: at the flip on a display plane, at
    /// the parent's presentation report on a nested host (DR-41), so a program's timing follows the
    /// light, not the moment the parent took the frame. Their frame callbacks went out with the
    /// frame (`surfaces_frame_done`).
    pub(crate) fn surfaces_shown(
        &mut self,
        o: usize,
        serial: u64,
        ts: Ns,
        presented: bool,
        host_seq: Option<u64>,
    ) {
        if presented {
            self.media_presented(o, serial, ts);
        }
        if self.surfaces.owing.is_empty() {
            return;
        }
        let views: u64 = self.outputs[o]
            .views
            .iter()
            .filter(|&&v| v < 64)
            .fold(0, |m, &v| m | 1 << v);
        let period = self.outputs[o].desc.period_ns;
        let seq = match host_seq {
            Some(s) => {
                let m = &mut self.surfaces.msc;
                if m.len() <= o {
                    m.resize(o + 1, (0, 0));
                }
                m[o] = (ts, s);
                s
            }
            None => self.vblank_seq(o, ts, period),
        };
        let Surfaces {
            surfaces,
            windows,
            events,
            owing,
            owing_walk,
            ..
        } = &mut self.surfaces;
        std::mem::swap(owing, owing_walk);
        owing_walk.sort_unstable();
        owing_walk.dedup();
        for &id in owing_walk.iter() {
            let Some(s) = surfaces.get_mut(&id) else {
                continue;
            };
            if !s.frame_requested && s.feedback.is_empty() {
                continue;
            }
            let Some(window) = s.window.and_then(|w| windows.get(w as usize)) else {
                owing.push(id);
                continue;
            };
            let visible = window.mapped && window.views & views != 0;
            if !visible {
                owing.push(id);
                continue;
            }
            if s.frame_requested && callbacks_at_flip() && window.frame_views & views != 0 {
                s.frame_requested = false;
                events.push(SurfaceEvent::FrameDone {
                    surface: id,
                    time_ms: (ts / 1_000_000) as u32,
                });
            }
            let limit = if presented { serial } else { serial + 1 };
            let flags = if presented {
                presentation_flags::VSYNC | presentation_flags::HW_COMPLETION
            } else {
                presentation_flags::VSYNC
            };
            if !s.feedback.is_empty() {
                let mut through = None;
                s.feedback.retain(|&(commit, frame)| {
                    if frame <= limit {
                        through = Some(through.map_or(commit, |t: u64| t.max(commit)));
                        false
                    } else {
                        true
                    }
                });
                if let Some(through) = through {
                    events.push(SurfaceEvent::Presented {
                        surface: id,
                        through,
                        output: o,
                        time_ns: ts,
                        refresh_ns: period,
                        variable_refresh: false,
                        seq,
                        flags,
                    });
                }
            }
            if s.frame_requested || !s.feedback.is_empty() {
                owing.push(id);
            }
        }
        owing_walk.clear();
    }

    /// Output `o`'s vblank sequence (MSC) for a presentation at vblank `ts`: the last one reported
    /// plus the refreshes since, at least one; so a gap of two means one refresh was missed, as
    /// programs that pace on presentation feedback expect (wp_presentation's `seq`). Derived from
    /// the output's period; hosts do not report their own counter yet.
    fn vblank_seq(&mut self, o: usize, ts: Ns, period: u64) -> u64 {
        let m = &mut self.surfaces.msc;
        if m.len() <= o {
            m.resize(o + 1, (0, 0));
        }
        let period = period.max(1);
        let (last_ts, last_seq) = m[o];
        let seq = if last_ts == 0 {
            ts / period
        } else if ts <= last_ts {
            return last_seq;
        } else {
            last_seq + ((ts - last_ts + period / 2) / period).max(1)
        };
        m[o] = (ts, seq);
        seq
    }

    /// Whether an output must compose (or at least latch) for surfaces: a frame callback is
    /// owed to a surface visible there.
    /// The vblank output `o` last answered programs' frame callbacks for (DR-52): 0 before any.
    pub(crate) fn callbacks_answered(&self, o: usize) -> Ns {
        self.surfaces.answered.get(o).copied().unwrap_or(0)
    }

    pub(crate) fn surfaces_want_frame(&self, o: usize) -> bool {
        self.surfaces.images.wants_frame(o)
            || self.surfaces.captures.wants_frame(o)
            || self.program_callbacks_owed(o)
    }

    /// A program waits for its next frame on output `o`: a frame callback owed to a surface shown
    /// there, or a commit waiting for the latch (render's DR-62). Its arm takes the class of the
    /// output's frames, so its callbacks come at one phase every refresh and a buffer drawn on one
    /// makes the next latch. `LINCE_STAGE_CALLBACK_PHASE=late` restores the rule before (a quiet
    /// arm's class: Partial's late latch) for before-and-after runs.
    pub(crate) fn program_frame_due(&self, o: usize) -> bool {
        callbacks_at_frames_phase()
            && (!self.surfaces.to_latch.is_empty() || self.program_callbacks_owed(o))
    }

    /// A frame callback is owed to a program surface shown on output `o`.
    pub(crate) fn program_callbacks_owed(&self, o: usize) -> bool {
        if self.surfaces.owing.is_empty() {
            return false;
        }
        let views: u64 = self.outputs[o]
            .views
            .iter()
            .filter(|&&v| v < 64)
            .fold(0, |m, &v| m | 1 << v);
        let Surfaces {
            surfaces,
            windows,
            owing,
            ..
        } = &self.surfaces;
        owing.iter().any(|id| {
            surfaces.get(id).is_some_and(|s| {
                s.frame_requested
                    && s.window
                        .and_then(|w| windows.get(w as usize))
                        .is_some_and(|w| w.mapped && w.frame_views & views != 0)
            })
        })
    }

    /// Frame `serial` completed: releases that waited for it, upload buffers it read.
    pub(crate) fn surfaces_completed(&mut self, serial: u64) {
        self.images_completed(serial);
        self.captures_completed(serial);
        self.media_completed(serial);
        while self
            .surfaces
            .release_points
            .front()
            .is_some_and(|(f, _)| *f <= serial)
        {
            if let Some((_, p)) = self.surfaces.release_points.pop_front() {
                self.signal_release(&p);
            }
        }
        while let Some(&(s, buffer)) = self.surfaces.retire.front() {
            if s > serial {
                break;
            }
            self.surfaces.retire.pop_front();
            self.give_back(buffer);
        }
        let mut waiting = Vec::new();
        let Surfaces {
            surfaces, reading, ..
        } = &mut self.surfaces;
        reading.retain(|&id| {
            let Some(s) = surfaces.get_mut(&id) else {
                return false;
            };
            if s.busy.as_ref().is_some_and(|(f, _)| *f <= serial) {
                s.mem = s.busy.take().map(|(_, m)| m);
                if s.pending
                    .as_ref()
                    .is_some_and(|p| p.state == PendState::Queued)
                {
                    waiting.push(id);
                }
                return false;
            }
            s.busy.is_some()
        });
        for id in waiting {
            self.start_upload(id);
        }
    }

    /// Which views draw which windows: called when a view's list is rebuilt.
    pub(crate) fn note_window_visibility(&mut self, view: u32, visible: &[VisRow]) {
        if view >= 64 || self.surfaces.windows.is_empty() {
            return;
        }
        let bit = 1u64 << view;
        for w in &mut self.surfaces.windows {
            w.views &= !bit;
            w.frame_views &= !bit;
            w.shown_in &= !bit;
        }
        for v in visible {
            if v.lod == Lod::Hidden {
                continue;
            }
            if let ContentRef::Window(w) = self.shell.placements.content[v.row as usize]
                && let Some(win) = self.surfaces.windows.get_mut(w as usize)
            {
                win.shown_in |= bit;
                if !v.occluded {
                    win.views |= bit;
                }
            }
        }
        self.note_window_facing(view, visible);
    }

    /// Which of the windows view `view` draws uncovered at Live show it their front, so their
    /// programs are asked to draw (`frame_views`, D07.9: a back-facing panel's program gets no
    /// frame callbacks). Called with the view's list, and by a spatial view each frame its set
    /// stays the same, since its camera turning round a panel changes no list. O(visible rows).
    pub(crate) fn note_window_facing(&mut self, view: u32, visible: &[VisRow]) {
        if view >= 64 || self.surfaces.windows.is_empty() {
            return;
        }
        let bit = 1u64 << view;
        let eye = self.spatial.view(view).map(|s| s.camera.pos);
        for v in visible {
            let ContentRef::Window(w) = self.shell.placements.content[v.row as usize] else {
                continue;
            };
            let row = v.row as usize;
            let faces = !v.occluded
                && v.lod == Lod::Live
                && faces_viewer(
                    &self.shell.placements.resolved[row],
                    self.shell.placements.half_ext[row],
                    eye,
                );
            if let Some(win) = self.surfaces.windows.get_mut(w as usize) {
                if faces && win.views & bit != 0 {
                    win.frame_views |= bit;
                } else {
                    win.frame_views &= !bit;
                }
            }
        }
        // Camera motion can change density without changing a visible row or LOD.
        self.tell_window_outputs();
    }

    /// `SurfaceEvent::WindowOutputs` for each mapped window whose outputs or preferred scale
    /// changed (DR-48): the outputs of the views whose visible set holds it, covered or not, and the
    /// largest scale among them (kept while it is on none). O(windows); runs when a view's list is
    /// rebuilt.
    fn tell_window_outputs(&mut self) {
        let (views, outputs) = (&self.shell.views, &self.outputs);
        for (id, win) in self.surfaces.windows.iter_mut().enumerate() {
            if !win.mapped {
                continue;
            }
            let (mut on, mut scale) = (0u32, 0.0f32);
            let mut bits = win.shown_in;
            while bits != 0 {
                let v = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let Some(o) = views.get(v).map(|v| v.output as usize).filter(|&o| o < 32) else {
                    continue;
                };
                on |= 1 << o;
                // Bound the requested buffer by the compositor's supported dimensions.
                let h = self.shell.placements.half_ext[win.row as usize];
                let extent = (2.0 * h[0].max(h[1])).max(1.0);
                let pose = &self.shell.placements.resolved[win.row as usize];
                let projected = if let Some(room) = self.spatial.view(v as u32) {
                    room_density(&room.camera, views[v].target.height() as f32, pose)
                } else {
                    views[v].camera.zoom as f32
                        * pose.scale
                        * outputs.get(o).map_or(1.0, |out| out.desc.scale)
                };
                scale = scale.max(projected.min(16384.0 / extent));
            }
            let scale_120 = if on == 0 {
                win.told.1
            } else {
                (scale * 120.0).round().max(1.0) as u32
            };
            if (on, scale_120) != win.told {
                win.told = (on, scale_120);
                self.surfaces.events.push(SurfaceEvent::WindowOutputs {
                    window: id as u32,
                    outputs: on,
                    scale_120,
                });
            }
        }
    }

    /// Stops the upload worker. Called at shutdown.
    pub(crate) fn stop_surfaces(&mut self) {
        self.stop_media();
        self.surfaces.upload_tx = None;
        if let Some(j) = self.surfaces.upload_join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

/// Whether a panel posed at `pose` shows its front (its pose's +Z, the side its content is drawn
/// for) to a viewer: a flat view looks down on the canvas from +Z, so the panel's normal must point
/// up (the turn of its x and y axes as the view draws them is not mirrored); a spatial view's
/// camera at `eye` must be on the side its normal points to (as `spatial::pick::face_hit` hits
/// only that side).
pub(crate) fn faces_viewer(
    pose: &Pose,
    half: [f32; 3],
    eye: Option<lince_world::math::DVec3>,
) -> bool {
    match eye {
        None => {
            let (_, x, y) = crate::shell::placements::frame_of(pose, half);
            x[0] * y[1] > x[1] * y[0]
        }
        Some(eye) => {
            let n = lince_world::math::Quat::from_array(pose.rot)
                .normalize()
                .rotate(lince_world::math::Vec3::Z)
                .as_dvec3();
            let to_eye = eye - lince_world::math::DVec3::new(pose.pos[0], pose.pos[1], pose.pos[2]);
            to_eye.dot(n) > 0.0
        }
    }
}

/// Maximum device pixels per window pixel at the panel centre. Differentiate
/// x/z and y/z along each rotated local axis and take the largest singular
/// value. Target height is already in device pixels, including output scale.
fn room_density(camera: &lince_world::camera::Camera, height: f32, pose: &Pose) -> f32 {
    use lince_world::math::{DVec3, Quat, Vec3};
    let [r, d, f] = camera.view_rows();
    let rel = (DVec3::from_array(pose.pos) - camera.pos).as_vec3();
    let z = rel.dot(f).max(camera.near).max(1e-6);
    let rot = Quat::from_array(pose.rot).normalize();
    let axis = |v| {
        let a = rot.rotate(v);
        let tangent = a - rel * (a.dot(f) / z);
        [r.dot(tangent), d.dot(tangent)]
    };
    let [a, c] = axis(Vec3::X);
    let [b, d] = axis(Vec3::Y);
    let stretch = 0.5 * ((a + d).hypot(c - b) + (a - d).hypot(c + b));
    let density = stretch * pose.scale * camera.focal_px(height) / z;
    2.0_f32.powf((density.clamp(0.125, 8.0).log2() * 8.0).round() / 8.0)
}
