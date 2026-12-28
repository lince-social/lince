use super::Stage;
use crate::geom::Rect;
use crate::gpu::{FrameEncoder, GpuResult, TexCopy, UploadBuffer};
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::scene::types::{Kind, Prim, SurfaceGpu, prim_flags, surface_flags};
use crate::shell::placements::{Authority, ContentRef, Pose, Row};
use crate::shell::view::{Lod, VisRow};
#[cfg(target_os = "linux")]
use crate::surfaces::ExplicitSync;
use crate::surfaces::{
    Attach, Commit, ContentType, DmabufDesc, DmabufFormats, ImportError, InputRect,
    PresentationHint, ShmCopy, ShmDesc, SurfaceEvent, SurfaceView, SyncPoint, TreeSurface,
    drm_format, presentation_flags,
};
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
#[cfg(target_os = "linux")]
use rustix::event::epoll;
use std::collections::{HashMap, VecDeque};
#[cfg(not(target_os = "linux"))]
use std::fs::File as OwnedFd;
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
use std::sync::Arc;

#[cfg(target_os = "linux")]
pub(crate) const TOK_READY: u64 = 0x400;
#[cfg(target_os = "linux")]
pub(crate) const MAX_WATCHES: usize = 1024;
#[cfg(target_os = "linux")]
pub(crate) const TOK_EXT: u64 = 0x1_0000;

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

pub(crate) struct UploadJob {
    surface: u64,
    buffer: u64,
    serial: u64,
    mem: UploadMem,
    copy: ShmCopy,
    rects: Vec<[i32; 4]>,
    width: u32,
}

pub(crate) struct UploadDone {
    surface: u64,
    buffer: u64,
    serial: u64,
    mem: UploadMem,
    ok: bool,
}

struct RecordedUpload {
    frame: u64,
    surface: u64,
    rects: Vec<[i32; 4]>,
    mem: UploadMem,
}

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
            buffer: job.buffer,
            serial: job.serial,
            mem: job.mem,
            ok,
        });
        tx.flush();
    }
}

#[derive(Debug)]
enum BufKind {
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
    destroyed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendState {
    #[cfg(target_os = "linux")]
    Held(usize),
    #[cfg(target_os = "linux")]
    Waiting(usize),
    Ready,
    Queued,
    Uploading,
    Copied,
}

type OpaqueRegion = Arc<[[i32; 4]]>;

#[derive(Debug)]
struct Pending {
    serial: u64,
    buffer: u64,
    damage: Vec<[i32; 4]>,
    state: PendState,
    upload: Option<UploadMem>,
    wants_frame: bool,
    wants_feedback: bool,
    release: Option<SyncPoint>,
    view: SurfaceView,
    opaque: Option<OpaqueRegion>,
    fifo_barrier: bool,
}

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
    opaque: Option<OpaqueRegion>,
    fifo_barrier: bool,
    fifo_wait: bool,
    target_time: Option<Ns>,
}

const TIMING_SLACK_NS: Ns = 1_000_000;

#[derive(Debug)]
pub(crate) struct SurfaceEntry {
    slot: u32,
    current: Option<u64>,
    tex: u32,
    size: [u32; 2],
    pending: Option<Pending>,
    shm_tex: u32,
    shm_size: [u32; 2],
    shm_format: u32,
    mem: Option<UploadMem>,
    uploading: Option<u64>,
    copies: Option<(Vec<[i32; 4]>, UploadMem)>,
    frame_requested: bool,
    feedback: Vec<(u64, u64)>,
    window: Option<u32>,
    current_release: Option<SyncPoint>,
    view: SurfaceView,
    opaque: Option<OpaqueRegion>,
    input: Option<Box<[InputRect]>>,
    y_inverted: bool,
    queue: std::collections::VecDeque<Queued>,
    barrier: bool,
    presentation_hint: PresentationHint,
    content_type: ContentType,
    foreign_tex: Option<u32>,
    flags: u32,
    latched_at: [Ns; LATCH_HISTORY],
    latches: u64,
}

pub(crate) const LATCH_HISTORY: usize = 16;
pub(crate) const ANIMATING_NS: Ns = 500_000_000;
pub(crate) const QUIET_NS: Ns = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceProbe {
    pub slot: u32,
    pub current: Option<u64>,
    pub tex: u32,
    pub size: [u32; 2],
    pub pending: Option<u64>,
    pub window: Option<u32>,
    pub timelines: u32,
    pub timeline_imports: u64,
    pub held_latched: u64,
    pub held_watched: u64,
    pub flags: u32,
}

#[derive(Debug)]
pub(crate) struct WindowContent {
    before_mount: Option<Pose>,
    pub row: Row,
    pub limits: [[i32; 2]; 2],
    pub tree: Vec<TreeSurface>,
    pub chunk: ArenaRange,
    pub bounds: Rect,
    pub views: u64,
    pub frame_views: u64,
    pub shown_in: u64,
    pub told: (u32, u32),
    pub mapped: bool,
    pub occluder: Option<[f32; 4]>,
}

#[derive(Default)]
pub(crate) struct Surfaces {
    buffers: HashMap<u64, BufferEntry>,
    surfaces: HashMap<u64, SurfaceEntry>,
    pub windows: Vec<WindowContent>,
    pub(crate) window_zoom: Vec<f64>,
    outputs_dirty: bool,
    free_slots: Vec<u32>,
    next_slot: u32,
    #[cfg(target_os = "linux")]
    watches: Vec<Option<(u64, OwnedFd)>>,
    held_latched: u64,
    held_watched: u64,
    pub(crate) to_latch: Vec<u64>,
    pub events: Vec<SurfaceEvent>,
    retire: VecDeque<(u64, u64)>,
    pub foreign: Vec<u32>,
    pub(crate) frame_foreign: Vec<u32>,
    upload_tx: Option<Sender<UploadJob>>,
    upload_rx: Option<Receiver<UploadDone>>,
    upload_join: Option<std::thread::JoinHandle<()>>,
    pub(crate) images: super::images::Images,
    pub(crate) captures: super::capture::Captures,
    pub(crate) media: super::media::Streams,
    #[cfg(target_os = "linux")]
    drm: Option<crate::gpu::syncobj::DrmSync>,
    timelines: HashMap<usize, (Arc<OwnedFd>, u32)>,
    timeline_imports: u64,
    release_points: VecDeque<(u64, SyncPoint)>,
    pub(crate) sync_errors: u64,
    pub(crate) planes: Planes,
    client_opaque: HashMap<u64, OpaqueRegion>,
    queued: Vec<u64>,
    barriers: Vec<u64>,
    msc: Vec<(Ns, u64)>,
    owing: Vec<u64>,
    owing_walk: Vec<u64>,
    copying: Vec<u64>,
    reading: VecDeque<RecordedUpload>,
    foreign_refs: HashMap<u32, (u32, usize)>,
    #[cfg(target_os = "linux")]
    free_watches: Vec<usize>,
    cursors: HashMap<u64, (u64, crate::host::CursorImage)>,
    cursor_serial: u64,
    answered: Vec<Ns>,
}

const MAX_CURSOR_PX: u32 = 256;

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

#[derive(Debug, Default)]
pub(crate) struct Planes {
    pub planned: Vec<bool>,
    pub held: HashMap<u64, u32>,
    pub deferred: Vec<u64>,
    pub deferred_points: Vec<(u64, SyncPoint)>,
    pub scanout_hint: Vec<Option<u64>>,
    pub overlays: Vec<Vec<OnOverlay>>,
    pub overlay_due: Vec<bool>,
    pub overlay_flight: Vec<(usize, u64, u64)>,
    pub candidates: Vec<(OnOverlay, [u32; 4])>,
    pub overlays_spare: Vec<OnOverlay>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OnOverlay {
    pub window: u32,
    pub row: Row,
    pub buffer: u64,
    pub dst: crate::geom::IRect,
}

impl Planes {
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
    pub(crate) fn dmabuf_desc(&self, buffer: u64) -> Option<&DmabufDesc> {
        match &self.buffers.get(&buffer)?.kind {
            BufKind::Dmabuf { desc, .. } => desc.as_deref(),
            BufKind::Shm(_) => None,
        }
    }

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

    pub(crate) fn rate_only(&self, surface: u64) -> Option<Ns> {
        let s = self.surfaces.get(&surface)?;
        let n = s.latches.checked_sub(1)?;
        (!matches!(s.content_type, ContentType::Video | ContentType::Game))
            .then(|| s.latched_at[(n % LATCH_HISTORY as u64) as usize])
    }

    pub(crate) fn single_shown(&self, win: &WindowContent) -> Option<TreeSurface> {
        let root = *win.tree.first()?;
        win.tree[1..]
            .iter()
            .all(|t| self.surfaces.get(&t.surface).is_none_or(|s| s.tex == 0))
            .then_some(root)
    }

    pub(crate) fn tearing(&self, surface: u64) -> bool {
        self.surfaces
            .get(&surface)
            .is_some_and(|s| s.presentation_hint == PresentationHint::Async)
    }

    fn region_covers(&self, surface: u64, size: [f32; 2]) -> bool {
        self.surfaces
            .get(&surface)
            .and_then(|s| s.opaque.as_ref())
            .is_some_and(|rects| {
                rects.iter().any(|r| {
                    r[0] <= 0
                        && r[1] <= 0
                        && (r[0] + r[2]) as f32 >= size[0]
                        && (r[1] + r[3]) as f32 >= size[1]
                })
            })
    }

    pub(crate) fn program_cursor_image(
        &self,
        surface: u64,
    ) -> Option<(u64, &crate::host::CursorImage)> {
        self.cursors
            .get(&surface)
            .map(|(serial, image)| (*serial, image))
    }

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
    pub(crate) fn has_mail(&self) -> bool {
        self.upload_rx.as_ref().is_some_and(|rx| !rx.is_empty())
            || self.images.has_mail()
            || self.captures.has_mail()
            || self.media.has_mail()
    }

    pub(crate) fn accepts_input(&self, window: u32, local: [f32; 2]) -> bool {
        let Some(win) = self.windows.get(window as usize).filter(|w| w.mapped) else {
            return false;
        };
        win.tree.is_empty()
            || win.tree.iter().rev().any(|part| {
                let x = f64::from(local[0]) - f64::from(part.offset[0]);
                let y = f64::from(local[1]) - f64::from(part.offset[1]);
                if !(0.0..f64::from(part.size[0])).contains(&x)
                    || !(0.0..f64::from(part.size[1])).contains(&y)
                {
                    return false;
                }
                let Some(region) = self
                    .surfaces
                    .get(&part.surface)
                    .and_then(|s| s.input.as_deref())
                else {
                    return true;
                };
                region
                    .iter()
                    .rev()
                    .find_map(|op| {
                        let [left, top, width, height] = op.rect.map(f64::from);
                        (x >= left && y >= top && x < left + width && y < top + height)
                            .then_some(op.add)
                    })
                    .unwrap_or(false)
            })
    }

    pub(crate) fn window_of(&self, surface: u64) -> Option<u32> {
        self.surfaces.get(&surface)?.window
    }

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

    pub(crate) fn release_slot(&mut self, slot: u32) {
        self.free_slots.push(slot);
    }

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

    fn record(
        tex: u32,
        size: [u32; 2],
        y_inverted: bool,
        view: &SurfaceView,
        flags: u32,
    ) -> SurfaceGpu {
        SurfaceGpu::new(tex, flags, size, 1, view.uv_xf(size, y_inverted))
    }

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
            self.reading.push_back(RecordedUpload {
                frame: serial,
                surface: id,
                rects,
                mem,
            });
        }
        self.media.record(enc, serial)?;
        enc.acquire_foreign(foreign)
    }

    pub(crate) fn has_copies(&self) -> bool {
        !self.copying.is_empty() || self.media.has_copies()
    }

    pub(crate) fn requeue_uploads(&mut self, serial: u64) {
        self.media.requeue(serial);
        while self.reading.back().is_some_and(|u| u.frame == serial) {
            let u = self.reading.pop_back().expect("recorded upload");
            if let Some(s) = self.surfaces.get_mut(&u.surface) {
                s.copies = Some((u.rects, u.mem));
                self.copying.push(u.surface);
            }
        }
    }

    pub(crate) fn record_uploads_null(&mut self, serial: u64) {
        self.media.record_null(serial);
        for id in std::mem::take(&mut self.copying) {
            if let Some(s) = self.surfaces.get_mut(&id)
                && let Some((rects, mem)) = s.copies.take()
            {
                self.reading.push_back(RecordedUpload {
                    frame: serial,
                    surface: id,
                    rects,
                    mem,
                });
            }
        }
    }
}

fn callbacks_at_flip() -> bool {
    static FLIP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLIP.get_or_init(|| std::env::var("LINCE_STAGE_FRAME_CALLBACKS").is_ok_and(|v| v == "flip"))
}

pub(crate) fn callbacks_at_frames_phase() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINCE_STAGE_CALLBACK_PHASE").map_or(true, |v| v != "late"))
}

#[cfg(target_os = "linux")]
fn fence_signalled(fd: &OwnedFd) -> bool {
    #[cfg(target_os = "linux")]
    use rustix::event::{PollFd, PollFlags, poll};
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    let zero = rustix::time::Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    matches!(poll(&mut fds, Some(&zero)), Ok(n) if n > 0)
        && fds[0].revents().contains(PollFlags::IN)
}

fn commit_view(commit: &Commit) -> SurfaceView {
    SurfaceView {
        source: commit.source,
        transform: commit.transform,
    }
}

const MAX_SEPARATE_DAMAGE: usize = 4;

fn full(size: [u32; 2]) -> [i32; 4] {
    [0, 0, size[0] as i32, size[1] as i32]
}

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

fn merge_rects(into: &mut Vec<[i32; 4]>, more: &[[i32; 4]]) {
    if into.len() + more.len() <= 8 {
        let covers = |a: &[i32; 4], b: &[i32; 4]| {
            a[0] <= b[0] && a[1] <= b[1] && a[0] + a[2] >= b[0] + b[2] && a[1] + a[3] >= b[1] + b[3]
        };
        for r in more {
            if !into.iter().any(|old| covers(old, r)) {
                into.retain(|old| !covers(r, old));
                into.push(*r);
            }
        }
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for r in into.iter().chain(more) {
        x0 = x0.min(r[0]);
        y0 = y0.min(r[1]);
        x1 = x1.max(r[0] + r[2]);
        y1 = y1.max(r[1] + r[3]);
    }
    into.clear();
    into.push([x0, y0, x1 - x0, y1 - y0]);
}

impl<H: Host> Stage<H> {
    pub fn dmabuf_formats(&self) -> DmabufFormats {
        self.gfx.dmabuf_formats()
    }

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

    pub fn destroy_buffer(&mut self, buffer: u64) {
        self.forget_capture_buffer(buffer);
        if let Some(b) = self.surfaces.buffers.get_mut(&buffer) {
            b.destroyed = true;
            self.forget_destroyed_buffer(buffer);
        }
    }

    fn forget_destroyed_buffer(&mut self, buffer: u64) {
        if !self
            .surfaces
            .buffers
            .get(&buffer)
            .is_some_and(|b| b.destroyed)
        {
            return;
        }
        if self.surfaces.surfaces.values().any(|s| {
            s.current == Some(buffer)
                || s.pending.as_ref().is_some_and(|p| p.buffer == buffer)
                || s.queue.iter().any(|q| q.buffer == buffer)
        }) {
            return;
        }
        if let Some(b) = self.surfaces.buffers.remove(&buffer)
            && let BufKind::Dmabuf { tex, .. } = b.kind
        {
            self.gfx.drop_texture(tex);
            self.host.forget_buffer(buffer);
        }
    }

    fn give_back(&mut self, buffer: u64) {
        if self.surfaces.planes.held.contains_key(&buffer) {
            if !self.surfaces.planes.deferred.contains(&buffer) {
                self.surfaces.planes.deferred.push(buffer);
            }
            return;
        }
        self.surfaces.events.push(SurfaceEvent::Release { buffer });
        self.forget_destroyed_buffer(buffer);
    }

    pub(crate) fn plane_holds(&mut self, o: usize, buffer: u64) {
        *self.surfaces.planes.held.entry(buffer).or_insert(0) |=
            1u32.checked_shl(o as u32).unwrap_or(0);
    }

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

    pub fn set_input_region(&mut self, surface: u64, region: Option<Box<[InputRect]>>) {
        if let Some(entry) = self.surfaces.surfaces.get_mut(&surface) {
            entry.input = region;
        }
    }

    pub fn set_opaque_region(&mut self, surface: u64, rects: &[[i32; 4]]) {
        if rects.is_empty() {
            self.surfaces.client_opaque.remove(&surface);
        } else {
            self.surfaces
                .client_opaque
                .insert(surface, Arc::from(rects));
        }
    }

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

    pub fn commit(&mut self, surface: u64, commit: Commit) {
        self.commit_with_release(surface, commit, None);
    }

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
    fn timeline_handle(&mut self, timeline: &Arc<OwnedFd>) -> Option<u32> {
        let key = Arc::as_ptr(timeline) as usize;
        if let Some(&(_, handle)) = self.surfaces.timelines.get(&key) {
            return Some(handle);
        }
        #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(not(target_os = "linux"))]
    fn signal_release(&mut self, _: &SyncPoint) {
        self.surfaces.sync_errors += 1;
    }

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
                shm_format: 0,
                mem: None,
                uploading: None,
                copies: None,
                frame_requested: false,
                feedback: Vec::new(),
                window: None,
                current_release: None,
                view: SurfaceView::default(),
                opaque: None,
                input: None,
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
        let opaque = self.surfaces.client_opaque.get(&surface).cloned();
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
                    opaque,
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
                if let Some(q) = s.queue.back_mut() {
                    q.view = view;
                    q.opaque = opaque;
                } else if let Some(p) = s.pending.as_mut() {
                    p.view = view;
                    p.opaque = opaque;
                } else {
                    s.opaque = opaque;
                    if s.view != view {
                        s.view = view;
                        if s.tex != 0 {
                            let rec = Surfaces::record(s.tex, size, s.y_inverted, &view, s.flags);
                            self.tables.surfaces.write(s.slot, rec);
                            self.damage_surface_whole(surface);
                        }
                    }
                    self.refresh_surface_flags(surface);
                    if let Some(w) = self.surfaces.window_of(surface) {
                        self.refresh_occluder(w);
                    }
                }
                if !damage.is_empty() {
                    self.damage_surface(surface, &clip_rects(&damage, size));
                } else if wants_frame {
                    self.dirty_surface_outputs(surface);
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
                s.opaque = opaque;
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
                if let Some(w) = self.surfaces.window_of(surface) {
                    self.refresh_occluder(w);
                }
            }
        }
        self.arm_dirty(now_ns());
    }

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
            opaque,
            fifo_barrier,
            ..
        } = q;
        let Some(b) = self.surfaces.buffers.get(&buffer) else {
            if let Some(r) = release {
                self.signal_release(&r);
            }
            return;
        };
        let size = b.size;
        let s = &self.surfaces.surfaces[&surface];
        let format = match &b.kind {
            BufKind::Shm(desc) => Some(desc.fourcc),
            BufKind::Dmabuf { .. } => None,
        };
        let replace = format.is_some_and(|f| {
            s.shm_tex == 0 || s.tex != s.shm_tex || s.shm_size != size || s.shm_format != f
        }) || s.pending.as_ref().is_some_and(|p| {
            p.view != view
                || self
                    .surfaces
                    .buffers
                    .get(&p.buffer)
                    .is_none_or(|b| b.size != size)
        });
        let damage = if replace {
            vec![full(size)]
        } else if s.pending.is_some() || s.copies.is_some() {
            let mut rects = clip_rects(&damage, size);
            if let Some(p) = &s.pending {
                merge_rects(&mut rects, &clip_rects(&p.damage, size));
            }
            if let Some((copies, _)) = &s.copies {
                merge_rects(&mut rects, &clip_rects(copies, size));
            }
            rects
        } else {
            damage
        };
        self.supersede_pending(surface, Some(buffer));
        let state = if format.is_some() {
            PendState::Queued
        } else {
            #[cfg(target_os = "linux")]
            {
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
            }
            #[cfg(not(target_os = "linux"))]
            {
                debug_assert!(ready.is_none());
                PendState::Ready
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
            upload: None,
            wants_frame,
            wants_feedback,
            release,
            view,
            opaque,
            fifo_barrier,
        });
        match state {
            PendState::Ready => {
                self.surfaces.to_latch.push(surface);
                self.damage_surface_pending(surface);
            }
            #[cfg(target_os = "linux")]
            PendState::Held(_) => {
                self.surfaces.to_latch.push(surface);
                self.dirty_surface_outputs(surface);
            }
            PendState::Queued => self.start_upload(surface),
            _ => {}
        }
    }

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
                self.forget_destroyed_buffer(q.buffer);
            }
            if let Some(r) = q.release {
                self.signal_release(&r);
            }
        }
        self.surfaces.queued.retain(|&x| x != surface);
    }

    pub fn destroy_surface(&mut self, surface: u64) {
        self.capture_window_gone(surface);
        self.surfaces.cursors.remove(&surface);
        self.surfaces.client_opaque.remove(&surface);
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
        #[cfg(target_os = "linux")]
        self.sweep_timelines();
    }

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
            limits: [[0; 2]; 2],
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
            self.selected_resized(row);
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

    pub fn window_row(&self, window: u32) -> Option<Row> {
        self.surfaces.windows.get(window as usize).map(|w| w.row)
    }

    pub fn take_surface_events(&mut self, out: &mut Vec<SurfaceEvent>) {
        self.tell_window_outputs();
        out.append(&mut self.surfaces.events);
    }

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
            #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
    fn release_hold(&mut self, i: usize) {
        if let Some(entry) = self.surfaces.watches.get_mut(i)
            && entry.take().is_some()
        {
            self.surfaces.free_watches.push(i);
        }
    }

    #[cfg(target_os = "linux")]
    fn unwatch(&mut self, i: usize) {
        if let Some((_, fd)) = self.surfaces.watches.get_mut(i).and_then(Option::take) {
            let _ = epoll::delete(&self.epoll, &fd);
            self.surfaces.free_watches.push(i);
        }
    }

    #[cfg(target_os = "linux")]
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

    fn supersede_pending(&mut self, surface: u64, next: Option<u64>) {
        let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
            return;
        };
        let Some(p) = s.pending.take() else {
            return;
        };
        if let Some(mem) = p.upload {
            s.mem = Some(mem);
        }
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
            #[cfg(target_os = "linux")]
            PendState::Waiting(i) => self.unwatch(i),
            #[cfg(target_os = "linux")]
            PendState::Held(i) => self.release_hold(i),
            _ => {}
        }
        if p.buffer != current.unwrap_or(u64::MAX)
            && Some(p.buffer) != next
            && !matches!(p.state, PendState::Copied | PendState::Uploading)
        {
            self.surfaces
                .events
                .push(SurfaceEvent::Release { buffer: p.buffer });
        }
        if Some(p.buffer) != next {
            self.forget_destroyed_buffer(p.buffer);
        }
        if let Some(r) = p.release {
            self.signal_release(&r);
        }
    }

    fn release_after(&mut self, buffer: u64, last: u64) {
        if last <= self.last_completed {
            self.give_back(buffer);
        } else {
            self.surfaces.retire.push_back((last, buffer));
        }
    }

    fn start_upload(&mut self, surface: u64) {
        let Some(s) = self.surfaces.surfaces.get(&surface) else {
            return;
        };
        let Some(p) = s.pending.as_ref() else {
            return;
        };
        if p.state != PendState::Queued || s.uploading.is_some() {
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
        let (size, copy) = (*size, desc.copy.clone());
        let (serial, buffer) = (p.serial, p.buffer);
        let rects = clip_rects(&p.damage, size);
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
                    self.supersede_pending(surface, None);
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
        if let Some(tx) = self.surfaces.upload_tx.as_mut() {
            s.uploading = Some(serial);
            if let Some(p) = s.pending.as_mut() {
                p.state = PendState::Uploading;
            }
            tx.send(UploadJob {
                surface,
                buffer,
                serial,
                mem,
                copy,
                rects,
                width: size[0],
            });
            tx.flush();
        } else {
            self.supersede_pending(surface, None);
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
                buffer,
                serial,
                mem,
                ok,
            } = d;
            self.surfaces.events.push(SurfaceEvent::Release { buffer });
            let Some(s) = self.surfaces.surfaces.get_mut(&surface) else {
                continue;
            };
            if s.uploading != Some(serial) {
                continue;
            }
            s.uploading = None;
            let current_pending = s
                .pending
                .as_ref()
                .is_some_and(|p| p.serial == serial && p.state == PendState::Uploading);
            if !current_pending || !ok {
                s.mem = Some(mem);
                if current_pending {
                    s.shm_format = 0;
                    self.supersede_pending(surface, None);
                    self.dirty_surface_outputs(surface);
                } else {
                    self.start_upload(surface);
                }
                continue;
            }
            if let Some(p) = s.pending.as_mut() {
                p.state = PendState::Copied;
                p.upload = Some(mem);
            }
            self.surfaces.to_latch.push(surface);
            self.damage_surface_pending(surface);
        }
        any
    }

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
            #[cfg(target_os = "linux")]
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
            let Some(mut p) = s
                .pending
                .take_if(|p| matches!(p.state, PendState::Ready | PendState::Copied))
            else {
                continue;
            };
            let Some(b) = self.surfaces.buffers.get(&p.buffer) else {
                continue;
            };
            let destroyed_shm = b.destroyed && matches!(b.kind, BufKind::Shm(_));
            let (tex, y_inverted, size, foreign) = match &b.kind {
                BufKind::Dmabuf { tex, .. } => (*tex, b.y_inverted, b.size, Some(*tex)),
                BufKind::Shm(desc) => {
                    let Some(mem) = p.upload.take() else {
                        continue;
                    };
                    if s.shm_tex == 0 || s.shm_size != b.size || s.shm_format != desc.fourcc {
                        let Ok(tex) = self.gfx.create_owned(b.size[0], b.size[1], desc.fourcc)
                        else {
                            self.counters.frames_skipped += 1;
                            p.upload = Some(mem);
                            s.pending = Some(p);
                            self.supersede_pending(surface, None);
                            continue;
                        };
                        self.gfx.drop_texture(s.shm_tex);
                        s.shm_tex = tex;
                        s.shm_size = b.size;
                        s.shm_format = desc.fourcc;
                    }
                    if s.copies
                        .replace((clip_rects(&p.damage, b.size), mem))
                        .is_none()
                    {
                        self.surfaces.copying.push(surface);
                    }
                    (s.shm_tex, false, b.size, None)
                }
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
            s.opaque = p.opaque;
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
            if destroyed_shm {
                self.forget_destroyed_buffer(p.buffer);
            }
            self.damage_surface(surface, &damage);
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

    fn cursor_committed(&mut self, surface: u64, attach: Attach, hotspot: [i32; 2]) {
        let image = match attach {
            Attach::Buffer(b) => match self.surfaces.buffers.get(&b).map(|e| &e.kind) {
                Some(BufKind::Shm(desc)) => read_cursor(desc, hotspot),
                _ => None,
            },
            Attach::Unchanged => {
                self.set_program_cursor_hotspot(surface, hotspot);
                return;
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

    pub fn set_program_cursor_hotspot(&mut self, surface: u64, hotspot: [i32; 2]) {
        if let Some((serial, image)) = self.surfaces.cursors.get_mut(&surface)
            && image.hotspot != hotspot
        {
            self.surfaces.cursor_serial += 1;
            *serial = self.surfaces.cursor_serial;
            image.hotspot = hotspot;
        }
    }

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

    pub fn program_cursor_image(&self, surface: u64) -> Option<(u64, &crate::host::CursorImage)> {
        self.surfaces.program_cursor_image(surface)
    }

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
            let r = if let Some(room) = self.spatial.view(v) {
                room.face_damage(view, pose, h, area, 2)
            } else {
                let r = view.device_rect(&world, pad).intersect(&view.target);
                match painted.as_ref().filter(|_| view.camera.rot == 0.0) {
                    Some(s) => r.intersect(&super::compose::painted_box(view, s)),
                    None => r,
                }
            };
            let out = &mut self.outputs[o];
            out.damage.add(r, rank);
            out.dirty = true;
        }
    }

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

    pub(crate) fn callbacks_answered(&self, o: usize) -> Ns {
        self.surfaces.answered.get(o).copied().unwrap_or(0)
    }

    pub(crate) fn surfaces_want_frame(&self, o: usize) -> bool {
        self.surfaces.images.wants_frame(o)
            || self.surfaces.captures.wants_frame(o)
            || self.program_callbacks_owed(o)
    }

    pub(crate) fn program_frame_due(&self, o: usize) -> bool {
        callbacks_at_frames_phase()
            && (!self.surfaces.to_latch.is_empty() || self.program_callbacks_owed(o))
    }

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
        while self
            .surfaces
            .reading
            .front()
            .is_some_and(|u| u.frame <= serial)
        {
            let u = self.surfaces.reading.pop_front().expect("recorded upload");
            if let Some(s) = self.surfaces.surfaces.get_mut(&u.surface) {
                s.mem = Some(u.mem);
            }
        }
    }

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
        self.surfaces.outputs_dirty = true;
    }

    pub(super) fn tell_window_outputs(&mut self) {
        if !std::mem::take(&mut self.surfaces.outputs_dirty) {
            return;
        }
        let (views, outputs) = (&self.shell.views, &self.outputs);
        for (id, win) in self.surfaces.windows.iter_mut().enumerate() {
            if !win.mapped {
                continue;
            }
            let (mut on, mut scale) = (0u32, 1.0f32);
            let mut bits = win.shown_in;
            while bits != 0 {
                let v = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let Some(view) = views.get(v) else {
                    continue;
                };
                let o = view.output as usize;
                if o >= 32
                    || view.preview && !view.is_hole()
                    || view.workspace != self.shell.placements.workspace[win.row as usize]
                    || !outputs
                        .get(o)
                        .is_some_and(|out| out.views.contains(&(v as u32)))
                {
                    continue;
                }
                on |= 1 << o;
                let pose = &self.shell.placements.resolved[win.row as usize];
                let projected = if let Some(room) = self.spatial.view(v as u32) {
                    room_density(&room.camera, view.target.height() as f32, pose)
                } else {
                    view.camera.zoom as f32 * pose.scale * outputs[o].desc.scale
                };
                scale = scale.max(projected);
            }
            let scale_120 = if on == 0 {
                win.told.1
            } else {
                let h = self.shell.placements.half_ext[win.row as usize];
                let extent = (2.0 * h[0].max(h[1])).max(1.0);
                let limit = (16_384.0 * 120.0 / extent).floor();
                (scale * 120.0).round().min(limit).max(1.0) as u32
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

    pub(crate) fn stop_surfaces(&mut self) {
        self.stop_media();
        self.surfaces.upload_tx = None;
        if let Some(j) = self.surfaces.upload_join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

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

#[cfg(all(test, target_os = "linux"))]
mod spatial_gpu;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::harness::{NullStageConfig, spawn_null};

    fn buffer() -> DmabufDesc {
        DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: 200,
            height: 100,
            modifier: drm_format::MOD_LINEAR,
            y_inverted: false,
            planes: vec![crate::surfaces::DmabufPlane {
                fd: rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC).unwrap(),
                offset: 0,
                stride: 800,
            }],
        }
    }

    #[test]
    fn a_destroyed_buffer_stays_imported_through_the_last_surface_using_it() {
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            s.import_dmabuf(1, &buffer()).unwrap();
            for surface in [10, 20] {
                s.commit(
                    surface,
                    Commit {
                        attach: Attach::Buffer(1),
                        ..Default::default()
                    },
                );
            }
            let tex = s.surface_probe(20).unwrap().tex;
            assert_ne!(tex, 0);
            s.destroy_buffer(1);
            s.destroy_surface(10);
            assert!(s.surfaces.buffers.contains_key(&1));
            assert_eq!(s.surfaces.foreign, [tex]);
            assert_eq!(s.surface_probe(20).unwrap().current, Some(1));
            s.destroy_surface(20);
            assert!(!s.surfaces.buffers.contains_key(&1));
            assert!(s.surfaces.foreign.is_empty());
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn viewport_and_opacity_latch_with_their_fenced_or_timed_buffers() {
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            for b in 1..=3 {
                s.import_dmabuf(b, &buffer()).unwrap();
            }
            s.commit(
                10,
                Commit {
                    attach: Attach::Buffer(1),
                    ..Default::default()
                },
            );
            let size = [200., 100.];
            let tree = [TreeSurface {
                surface: 10,
                offset: [0.; 2],
                size,
            }];
            let window = s.map_window(ws, Pose::flat(0., 0.), size, &tree).unwrap();
            s.surfaces.windows[window as usize].views = 1 << view;
            let gate = rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC).unwrap();
            s.commit(
                10,
                Commit {
                    attach: Attach::Buffer(2),
                    ready: Some(gate.try_clone().unwrap()),
                    ..Default::default()
                },
            );
            let crop = Some([10., 0., 100., 80.]);
            s.set_opaque_region(10, &[[0, 0, 200, 100]]);
            s.commit(
                10,
                Commit {
                    source: crop,
                    ..Default::default()
                },
            );
            let old = &s.surfaces.surfaces[&10];
            assert_eq!(old.current, Some(1));
            assert_eq!(old.view.source, None);
            assert_eq!(old.flags, 0);
            let later = now_ns() + 10_000_000_000;
            s.commit(
                10,
                Commit {
                    attach: Attach::Buffer(3),
                    target_time: Some(later),
                    source: crop,
                    ..Default::default()
                },
            );
            s.set_opaque_region(10, &[]);
            s.commit(10, Commit::default());
            rustix::io::write(&gate, &1u64.to_ne_bytes()).unwrap();
            s.latch_surfaces(now_ns());
            let second = &s.surfaces.surfaces[&10];
            assert_eq!(second.current, Some(2));
            assert_eq!(second.view.source, crop);
            assert_eq!(second.flags, surface_flags::OPAQUE);
            s.latch_surfaces(later);
            let third = &s.surfaces.surfaces[&10];
            assert_eq!(third.current, Some(3));
            assert_eq!(third.view.source, None);
            assert_eq!(third.flags, 0);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn a_panel_shield_leaves_the_bar_clickable_and_an_empty_overlay_allows_external_panning() {
        use crate::stage::PointerCtl;
        use lince_wire::button;

        let mut cfg = NullStageConfig::default();
        let mut second = cfg.outputs[0].clone();
        second.name = "External".into();
        cfg.outputs.push(second);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b, overlay) = (s.add_workspace(), s.add_workspace(), s.add_workspace());
            let (left, right) = (s.add_view(0, a), s.add_view(1, b));
            let top = s.add_overlay_view(1, overlay);
            let mut panel = |surface, height: f32| {
                let size = [800., height];
                let pose = Pose::flat(400., f64::from(height) * 0.5);
                let tree = [TreeSurface {
                    surface,
                    offset: [0.; 2],
                    size,
                }];
                let id = s.map_window(overlay, pose, size, &tree).unwrap();
                let row = s.window_row(id).unwrap();
                s.shell.views[top as usize].visible.push(VisRow {
                    row,
                    lod: Lod::Live,
                    occluded: false,
                });
                id
            };
            let bar = panel(1, 32.);
            let shield = panel(2, 480.);
            s.set_input_region(
                2,
                Some(Box::new([
                    InputRect {
                        rect: [0, 0, 800, 480],
                        add: true,
                    },
                    InputRect {
                        rect: [0, 0, 800, 32],
                        add: false,
                    },
                ])),
            );
            s.pointer(1, [400., 160.], PointerCtl::Motion, 1);
            assert_eq!(s.seat.pointer_focus, Some(shield));
            s.pointer(1, [400., 16.], PointerCtl::Motion, 2);
            assert_eq!(s.seat.pointer_focus, Some(bar));
            let button = button::LEFT;
            s.pointer(1, [400., 16.], PointerCtl::Press { button }, 3);
            assert_eq!(s.seat.pointer_focus, Some(bar));
            s.pointer(1, [400., 16.], PointerCtl::Release { button }, 4);
            s.set_input_region(2, Some(Box::new([])));
            s.pointer(1, [400., 160.], PointerCtl::Press { button }, 5);
            s.pointer(1, [440., 180.], PointerCtl::Motion, 6);
            s.pointer(1, [440., 180.], PointerCtl::Release { button }, 7);
            assert_eq!(s.view_camera(right).unwrap().0, [-40., -20.]);
            assert_eq!(s.view_camera(left).unwrap().0, [0., 0.]);
            s.set_input_region(2, None);
            s.pointer(1, [400., 16.], PointerCtl::Motion, 8);
            s.flush_motion();
            assert_eq!(s.seat.pointer_focus, Some(shield));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn damage_on_a_mounted_window_follows_the_surface_and_stays_local() {
        use crate::geom::IRect;
        use lince_world::camera::Camera;
        use lince_world::math::DVec3;

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            s.set_camera(view, [-2000.0, 1000.0], 0.5);
            let world = s.add_world(Default::default(), Default::default());
            let camera = Camera::from_yaw_pitch(
                DVec3::new(0.0, 240.0, 100.0),
                0.0,
                0.0,
                std::f32::consts::FRAC_PI_2,
                0.5,
                800.0 / 480.0,
            );
            s.set_spatial(view, world, camera);
            let pose = Pose {
                pos: [0.0, 0.0, 100.0],
                rot: camera.orient.to_array(),
                scale: 1.0,
            };
            let w = s.map_window(ws, pose, [200.0, 100.0], &[]).unwrap();
            let row = s.window_row(w).unwrap();
            let surface = Rect::from_xywh(0., 0., 200., 100.);
            s.outputs[0].damage.current.clear();
            s.damage_in_window(row, true, &surface, &Rect::from_xywh(20., 70., 10., 15.));
            let damage = &s.outputs[0].damage;
            let r = damage.current.bounding_box(damage.bounds());
            assert!(r.contains_rect(&IRect::new(320, 260, 330, 275)), "{r:?}");
            assert!(r.width() <= 16 && r.height() <= 21, "{r:?}");
            s.damage_row(row, &surface);
            let damage = &s.outputs[0].damage;
            let r = damage.current.bounding_box(damage.bounds());
            assert!(r.contains_rect(&IRect::new(300, 190, 500, 290)), "{r:?}");
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn an_unsubmitted_full_copy_covers_later_partial_damage_once() {
        let whole = [0, 0, 200, 100];
        let mut damage = vec![[190, 90, 10, 10]];
        merge_rects(&mut damage, &[whole]);
        assert_eq!(damage, [whole]);
        merge_rects(&mut damage, &[[5, 8, 10, 10], whole]);
        assert_eq!(damage, [whole]);
    }

    #[test]
    fn previews_view_rebuilds_and_zooming_out_keep_native_density_within_buffer_limits() {
        let (ends, _content, _dynamics) = lince_wire::channels().expect("channels");
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let preview = s.add_view(0, ws);
            s.set_camera(view, [0.0; 2], 1.0);
            s.set_camera(preview, [0.0; 2], 4.0);
            s.shell.views[preview as usize].preview = true;
            let window = s
                .map_window(ws, Pose::flat(0.0, 0.0), [100.0; 2], &[])
                .unwrap();
            let row = s.window_row(window).unwrap();
            let visible = [VisRow {
                row,
                lod: Lod::Live,
                occluded: false,
            }];
            s.note_window_visibility(view, &visible);
            s.note_window_visibility(preview, &visible);
            let mut events = Vec::new();
            s.take_surface_events(&mut events);
            assert_eq!(s.surfaces.windows[window as usize].told, (1, 120));
            events.clear();
            s.note_window_visibility(view, &[]);
            s.note_window_visibility(preview, &[]);
            s.note_window_visibility(view, &visible);
            s.take_surface_events(&mut events);
            for zoom in [1.0 / 1.2, 1.0 / 1.44, 0.25, 1.0] {
                s.set_camera(view, [0.0; 2], zoom);
                s.note_window_visibility(view, &visible);
                s.take_surface_events(&mut events);
            }
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, SurfaceEvent::WindowOutputs { .. }))
            );
            s.set_window_tree(window, [16_385.0, 500.0], &[]);
            s.note_window_visibility(view, &visible);
            s.take_surface_events(&mut events);
            assert_eq!(s.surfaces.windows[window as usize].told, (1, 119));
        })
        .expect("stage");
        stage.stop().expect("clean stop");
    }
}
