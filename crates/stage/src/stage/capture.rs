//! Capture of outputs and windows (design: `04c` C7 point 5, C4 step 10, `05c` §12, `01b` R5;
//! the Compositor's DECISIONS.md C-01–C-03; this crate's DR-7–DR-10).
//!
//! ```text
//! capture(frame, session, target, dst, damage, cursor, immediate)
//!     │  checked: the source exists and is allowed, the buffer fits it (size, 8-bit RGB format)
//!     ▼
//! queued        immediate: its carrier output composes at its next vblank, damage or not;
//!     │         otherwise an output's next frame with damage, or a window's next change
//!     ▼
//! the carrier's frame records a scene pass of its own after the output pass, with the view's
//!     │         CAPTURE flag (every root without CAPTURE_OK culled), into the client's dmabuf, or
//!     │         into the Stage's image for a shared-memory client (copied into a mapped buffer)
//!     ▼
//! frame completes   dmabuf: CaptureEvent::Done; shared memory: a worker writes the damaged
//!                   rectangles into the client's pool, then Done
//! ```
//!
//! A window is captured alone, unrotated, unfaded, at the scale its buffer asks for: its surfaces
//! are drawn through a root of the Stage's own, above the placement rows, at the origin, so its
//! placement's pose and whether any output shows it do not matter.

use super::compose::ViewFrame;
use super::{OutputState, Stage};
use crate::geom::{IRect, split_cell};
use crate::gpu::capture::{
    CAPTURE_FOURCCS, CaptureImage, OffscreenCapture, capture_error, capture_format,
};
use crate::gpu::{FrameEncoder, GpuResult};
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::scene::damage::Region;
use crate::scene::drawlist::DrawList;
use crate::scene::types::{
    DrawCmd, Kind, NONE, Prim, RootGpu, ViewGpu, prim_flags, root_flags, view_flags,
};
use crate::shell::placements::{Row, pl_flags};
use crate::surfaces::{
    CaptureDst, CaptureEvent, CaptureFailure, CaptureTarget, DmabufDesc, DmabufFormats,
    ImportError, ShmWrite,
};
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::Ns;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// The root window captures draw through: the first slot above the placement rows (C2.4).
const CAPTURE_ROOT: u32 = crate::shell::placements::ROW_CAPACITY;
/// Damage rectangles a session keeps; more collapse to their bounding box.
const MAX_SESSION_RECTS: usize = 16;
/// Rectangles one shared-memory write takes; more collapse to their bounding box.
const MAX_WRITES: usize = 8;

/// What a capture is copied into.
#[derive(Clone)]
enum Dst {
    Dmabuf(Arc<CaptureImage>),
    Shm {
        write: ShmWrite,
        size: [u32; 2],
        fourcc: u32,
    },
}

impl Dst {
    fn size(&self) -> [u32; 2] {
        match self {
            Dst::Dmabuf(img) => img.size(),
            Dst::Shm { size, .. } => *size,
        }
    }
}

/// A window capture's pass, prepared before the frame that carries it is recorded.
#[derive(Clone, Copy, Debug)]
struct WindowPass {
    view: ViewGpu,
    cmd: DrawCmd,
    chunk: ArenaRange,
}

/// A capture frame not yet recorded.
struct Request {
    frame: u64,
    session: u64,
    target: CaptureTarget,
    dst: Dst,
    /// What the client says its buffer needs rewritten at least (buffer px).
    client_damage: Vec<[i32; 4]>,
    /// Record at the carrier's next frame, damage or not.
    ready: bool,
    /// The output whose frames carry it.
    carrier: usize,
    window: Option<WindowPass>,
    /// An operator-approved one-shot sketch. Never draw shared streams,
    /// background, unrelated placements or program windows into this image.
    sketch: Option<std::collections::BTreeSet<u32>>,
}

/// A capture recorded in a frame, waiting for the frame to complete.
struct Recorded {
    serial: u64,
    frame: u64,
    session: u64,
    dst: Dst,
    image: Option<Arc<CaptureImage>>,
    damage: Vec<[i32; 4]>,
    /// Shared memory: the rectangles to write.
    writes: Vec<[i32; 4]>,
    time_ns: Ns,
    cancelled: bool,
    chunk: ArenaRange,
    /// The request, to queue again if the frame is abandoned.
    request: Option<Request>,
}

/// Per capture session.
#[derive(Default)]
struct Session {
    /// A frame of this session was filled before (a session's first frame reports full damage).
    started: bool,
    /// Output damage (device px) since the session's last frame.
    damage: Vec<IRect>,
    full: bool,
    /// The output it captures, for its damage.
    output: Option<usize>,
    /// Shared memory: the Stage's image, and whether a frame of it is in flight or being written.
    offscreen: Option<(Arc<CaptureImage>, u32)>,
    busy: bool,
}

/// One job for the capture worker: write a finished picture into a client's pool.
struct WriteJob {
    frame: u64,
    session: u64,
    image: Arc<CaptureImage>,
    write: ShmWrite,
    rects: Vec<[i32; 4]>,
    damage: Vec<[i32; 4]>,
    time_ns: Ns,
}

struct WriteDone {
    frame: u64,
    session: u64,
    ok: bool,
    damage: Vec<[i32; 4]>,
    time_ns: Ns,
}

struct Worker {
    tx: Sender<WriteJob>,
    rx: Receiver<WriteDone>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (tx, _) = mailbox::<WriteJob>(1, None);
        drop(std::mem::replace(&mut self.tx, tx));
        if let Some(j) = self.join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

fn worker_main(wake: Arc<Wake>, mut rx: Receiver<WriteJob>, mut tx: Sender<WriteDone>) {
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        wake.arm();
        let Some(job) = rx.recv() else {
            if rx.is_abandoned() {
                return;
            }
            std::thread::park();
            wake.disarm();
            continue;
        };
        wake.disarm();
        let mut ok = false;
        if let CaptureImage::Offscreen(img) = &*job.image {
            let [w, h] = img.size();
            bytes.resize(w as usize * h as usize * 4, 0);
            if img.read(&mut bytes).is_ok() {
                ok = true;
                for r in &job.rects {
                    let at = (r[1] as usize * w as usize + r[0] as usize) * 4;
                    ok &= at < bytes.len() && (job.write)(*r, &bytes[at..], w as usize * 4);
                }
            }
        }
        tx.send(WriteDone {
            frame: job.frame,
            session: job.session,
            ok,
            damage: job.damage,
            time_ns: job.time_ns,
        });
        tx.flush();
        while tx.spilled() > 0 && !rx.is_abandoned() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

/// Capture state of the Stage.
#[derive(Default)]
pub(crate) struct Captures {
    /// Capture clients' dmabufs by buffer id.
    buffers: HashMap<u64, Arc<CaptureImage>>,
    sessions: HashMap<u64, Session>,
    queued: Vec<Request>,
    /// Recorded by the frame being recorded: committed once it is submitted.
    recording: Vec<Recorded>,
    in_flight: Vec<Recorded>,
    /// Images a frame in flight may still write: (last frame, image).
    retire: VecDeque<(u64, Arc<CaptureImage>)>,
    pub(crate) events: Vec<CaptureEvent>,
    worker: Option<Worker>,
    /// The capture root's record has been written.
    root_written: bool,
}

impl std::fmt::Debug for Captures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Captures")
            .field("queued", &self.queued.len())
            .field("in_flight", &self.in_flight.len())
            .finish_non_exhaustive()
    }
}

impl Captures {
    /// The worker finished writes the Stage has not taken yet (see `Images::has_mail`).
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    /// Whether output `o` must compose for a capture, damage or not.
    pub(crate) fn wants_frame(&self, o: usize) -> bool {
        self.queued
            .iter()
            .any(|r| r.ready && r.carrier == o && !self.shm_busy(r))
    }

    /// Whether a capture of output `o` itself runs: it reads the composed image, so nothing of
    /// that output goes on an overlay plane meanwhile (P-11).
    pub(crate) fn captures_output(&self, o: usize) -> bool {
        self.sessions.values().any(|s| s.output == Some(o))
    }

    fn shm_busy(&self, r: &Request) -> bool {
        matches!(r.dst, Dst::Shm { .. }) && self.sessions.get(&r.session).is_some_and(|s| s.busy)
    }

    /// This frame of output `o` changed `current` (device px): every session on `o` remembers it.
    /// Whether a frame of output `o` has nothing to do here: no capture request it carries and no
    /// session that keeps its damage (render's DR-58: the fast path records no capture step).
    pub(crate) fn idle_for(&self, o: usize) -> bool {
        !self.queued.iter().any(|r| r.carrier == o)
            && !self
                .sessions
                .values()
                .any(|s| s.output == Some(o) && s.started)
    }

    fn note_damage(&mut self, o: usize, current: &Region) {
        if current.is_empty() {
            return;
        }
        for s in self
            .sessions
            .values_mut()
            .filter(|s| s.output == Some(o) && s.started)
        {
            if s.full {
                continue;
            }
            if current.is_full() {
                s.full = true;
                s.damage.clear();
                continue;
            }
            s.damage.extend(current.rects().iter().map(|d| d.rect));
            if s.damage.len() > MAX_SESSION_RECTS {
                let b = s
                    .damage
                    .iter()
                    .fold(IRect::new(0, 0, 0, 0), |a, r| a.union(r));
                s.damage.clear();
                s.damage.push(b);
            }
        }
    }

    /// The requests output `o`'s frame records: those it carries that are ready, or wait for an
    /// output frame with damage (`changed`), and whose shared-memory image is free.
    fn take_due(&mut self, o: usize, changed: bool) -> Vec<Request> {
        let mut due = Vec::new();
        let mut k = 0;
        while k < self.queued.len() {
            let r = &self.queued[k];
            let output_frame = matches!(r.target, CaptureTarget::Output { .. });
            let window_ready = r.window.is_some() || output_frame;
            if r.carrier == o
                && (r.ready || (changed && output_frame))
                && window_ready
                && !self.shm_busy(r)
            {
                due.push(self.queued.remove(k));
            } else {
                k += 1;
            }
        }
        due
    }

    /// Damage to report for session `session` of a capture of `area` (device px) into a buffer
    /// `full`; resets the session's damage.
    fn take_session_damage(
        &mut self,
        session: u64,
        area: Option<IRect>,
        full: IRect,
    ) -> Vec<[i32; 4]> {
        let s = self.sessions.entry(session).or_default();
        let damage = match area {
            Some(area) if s.started && !s.full => s
                .damage
                .iter()
                .map(|d| {
                    IRect::new(
                        d.x0 - area.x0,
                        d.y0 - area.y0,
                        d.x1 - area.x0,
                        d.y1 - area.y0,
                    )
                    .intersect(&full)
                })
                .filter(|d| !d.is_empty())
                .map(xywh)
                .collect(),
            _ => vec![xywh(full)],
        };
        s.started = true;
        s.full = false;
        s.damage.clear();
        damage
    }

    /// The frame being recorded carries `r`, drawn into `image`.
    fn note_recorded(
        &mut self,
        r: Request,
        image: Option<Arc<CaptureImage>>,
        damage: Vec<[i32; 4]>,
        time_ns: Ns,
    ) {
        let full = IRect::from_size(r.dst.size()[0], r.dst.size()[1]);
        let writes = match &r.dst {
            Dst::Shm { .. } => {
                let mut v: Vec<[i32; 4]> = r
                    .client_damage
                    .iter()
                    .chain(damage.iter())
                    .map(|d| rect_of(*d).intersect(&full))
                    .filter(|d| !d.is_empty())
                    .map(xywh)
                    .collect();
                if v.len() > MAX_WRITES {
                    let b = v
                        .iter()
                        .fold(IRect::new(0, 0, 0, 0), |a, d| a.union(&rect_of(*d)));
                    v = vec![xywh(b)];
                }
                if let Some(s) = self.sessions.get_mut(&r.session) {
                    s.busy = true;
                }
                v
            }
            Dst::Dmabuf(_) => Vec::new(),
        };
        let chunk = r.window.map_or(ArenaRange::EMPTY, |w| w.chunk);
        self.recording.push(Recorded {
            serial: 0,
            frame: r.frame,
            session: r.session,
            dst: r.dst.clone(),
            image,
            damage,
            writes,
            time_ns,
            cancelled: false,
            chunk,
            request: Some(r),
        });
    }
}

fn xywh(r: IRect) -> [i32; 4] {
    [r.x0, r.y0, r.width(), r.height()]
}

fn rect_of(d: [i32; 4]) -> IRect {
    IRect::new(
        d[0],
        d[1],
        d[0].saturating_add(d[2]),
        d[1].saturating_add(d[3]),
    )
}

/// The device rectangle of an output capture: the whole output, or its logical `region` at the
/// output's scale, clipped to it.
fn output_rect(out: &OutputState, region: Option<[i32; 4]>) -> IRect {
    let full = IRect::from_size(out.desc.width, out.desc.height);
    match region {
        None => full,
        Some([x, y, w, h]) => {
            let s = out.desc.scale as f64;
            let r = IRect::new(
                (x as f64 * s).round() as i32,
                (y as f64 * s).round() as i32,
                ((x as f64 + w as f64) * s).round() as i32,
                ((y as f64 + h as f64) * s).round() as i32,
            );
            r.intersect(&full)
        }
    }
}

/// The view that maps `rect` (window space, logical px; the capture root's origin at its
/// top-left) onto a `w × h` buffer.
fn window_view(rect: [f32; 4], w: u32, h: u32) -> ViewGpu {
    let s = w as f32 / rect[2].max(1e-3);
    let (cx, ox) = split_cell(rect[2] as f64 * 0.5);
    let (cy, oy) = split_cell(rect[3] as f64 * 0.5);
    let (kx, ky) = (2.0 * s / w as f32, 2.0 * s / h as f32);
    ViewGpu {
        cell: [cx, cy, 0],
        flags: view_flags::AXIS_ALIGNED | view_flags::CAPTURE,
        off: [ox, oy, 0.0],
        rel_to_clip: [
            [kx, 0.0, 0.0, 0.0],
            [0.0, ky, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        viewport: [0.0, 0.0, w as f32, h as f32],
        px_per_unit: s,
        px_per_logical: s,
        exact_ctx: NONE,
        label_ctx: NONE,
        ..ViewGpu::default()
    }
}

/// Records the capture passes output `o`'s frame carries, after its output pass (C4 step 10).
/// `current`: what this frame changed (device px); `views`: the output's views as this frame drew
/// them; `time_ns`: when the frame is to be shown.
#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one frame a capture pass reads"
)]
pub(super) fn record_captures(
    enc: &mut FrameEncoder<'_>,
    caps: &mut Captures,
    outputs: &[OutputState],
    o: usize,
    current: &Region,
    views: &[Option<ViewFrame>],
    overlays: &[bool],
    lists: &[DrawList],
    owners: &[crate::shell::placements::ContentRef],
    screen: &crate::shell::screen::Screen,
    time_ns: Ns,
) -> GpuResult<()> {
    caps.note_damage(o, current);
    if !enc.capture_pipelines_ready() {
        return Ok(());
    }
    for mut r in caps.take_due(o, !current.is_empty()) {
        if let Some(roots) = &mut r.sketch {
            screen.include_popups(roots);
        }
        let image = match &r.dst {
            Dst::Dmabuf(img) => img.clone(),
            Dst::Shm { size, fourcc, .. } => {
                let s = caps.sessions.entry(r.session).or_default();
                let fits = s
                    .offscreen
                    .as_ref()
                    .is_some_and(|(img, f)| img.size() == *size && f == fourcc);
                if !fits {
                    let format = capture_format(*fourcc).ok_or(capture_error("format"))?;
                    let img = OffscreenCapture::new(enc.gpu(), size[0], size[1], format)?;
                    if let Some((old, _)) = s
                        .offscreen
                        .replace((Arc::new(CaptureImage::Offscreen(Arc::new(img))), *fourcc))
                    {
                        caps.retire.push_back((enc.serial(), old));
                    }
                }
                caps.sessions
                    .get(&r.session)
                    .and_then(|s| s.offscreen.as_ref())
                    .map(|(i, _)| i.clone())
                    .ok_or(capture_error("offscreen"))?
            }
        };
        let [w, h] = image.size();
        let full = IRect::from_size(w, h);
        let damage = match (r.target, r.window) {
            (CaptureTarget::Output { region, .. }, _) => {
                let area = output_rect(&outputs[o], region);
                enc.begin_capture(
                    &image,
                    [0.0, 0.0, 0.0, if r.sketch.is_some() { 0.0 } else { 1.0 }],
                )?;
                for (k, vf) in views
                    .iter()
                    .enumerate()
                    .filter_map(|(k, v)| v.as_ref().map(|v| (k, v)))
                {
                    let mut gpu = vf.gpu;
                    // Ordinary sharing remains subject to CAPTURE_OK. A
                    // sketch has its own, narrower, one-frame authorization.
                    if r.sketch.is_none() {
                        gpu.flags |= view_flags::CAPTURE;
                    }
                    let view_off = enc.staging().push_pod(std::slice::from_ref(&gpu), 256)?;
                    let list = &lists[vf.id as usize];
                    let filtered: Vec<_>;
                    let commands = if let Some(ids) = &r.sketch {
                        filtered = list
                            .cmds
                            .iter()
                            .zip(&list.owner)
                            .filter_map(|(cmd, &row)| match owners.get(row as usize) {
                                Some(crate::shell::placements::ContentRef::Native(id))
                                    if ids.contains(id) =>
                                {
                                    Some(*cmd)
                                }
                                _ => None,
                            })
                            .collect();
                        &filtered
                    } else {
                        &list.cmds
                    };
                    let cmd_off = if commands.is_empty() {
                        0
                    } else {
                        enc.staging().push_pod(commands, 16)?
                    };
                    let vp = IRect::new(
                        vf.target.x0 - area.x0,
                        vf.target.y0 - area.y0,
                        vf.target.x1 - area.x0,
                        vf.target.y1 - area.y0,
                    );
                    let clip = vp.intersect(&full);
                    if clip.is_empty() {
                        continue;
                    }
                    enc.set_scissor(clip);
                    enc.set_view(view_off, vp);
                    let mut grid = vf.grid;
                    grid.centre = [
                        grid.centre[0] - area.x0 as f32,
                        grid.centre[1] - area.y0 as f32,
                    ];
                    if r.sketch.is_none() && !overlays[k] {
                        enc.draw_grid(&grid);
                    }
                    enc.draw_prims_classed(cmd_off, commands);
                }
                enc.end_capture(&image);
                caps.take_session_damage(r.session, Some(area), full)
            }
            (CaptureTarget::Window { .. }, Some(pass)) => {
                enc.begin_capture(&image, [0.0; 4])?;
                let view_off = enc
                    .staging()
                    .push_pod(std::slice::from_ref(&pass.view), 256)?;
                let cmd_off = enc
                    .staging()
                    .push_pod(std::slice::from_ref(&pass.cmd), 16)?;
                enc.set_scissor(full);
                enc.set_view(view_off, full);
                enc.draw_prims(cmd_off, 1);
                enc.end_capture(&image);
                caps.take_session_damage(r.session, None, full)
            }
            (CaptureTarget::Window { .. }, None) => continue,
        };
        caps.note_recorded(r, Some(image), damage, time_ns);
    }
    Ok(())
}

/// With no GPU: the captures that are due are "recorded" (no picture is drawn); they complete
/// with their frame.
pub(super) fn record_captures_null(
    caps: &mut Captures,
    outputs: &[OutputState],
    o: usize,
    current: &Region,
    time_ns: Ns,
) {
    caps.note_damage(o, current);
    for r in caps.take_due(o, !current.is_empty()) {
        let [w, h] = r.dst.size();
        let full = IRect::from_size(w, h);
        let area = match r.target {
            CaptureTarget::Output { region, .. } => Some(output_rect(&outputs[o], region)),
            CaptureTarget::Window { .. } => None,
        };
        let damage = caps.take_session_damage(r.session, area, full);
        caps.note_recorded(r, None, damage, time_ns);
    }
}

impl<H: Host> Stage<H> {
    fn captures(&mut self) -> &mut Captures {
        &mut self.surfaces.captures
    }

    /// The dmabuf formats and modifiers a capture client's buffer may have: those that render as
    /// colour attachments here (the capture constraints to advertise).
    pub fn capture_dmabuf_formats(&self) -> DmabufFormats {
        match &self.gfx {
            super::gfx::Gfx::Vulkan(v) => v.bindings.captures.formats(),
            super::gfx::Gfx::Null(_) => {
                use crate::surfaces::drm_format as f;
                DmabufFormats {
                    main_device: 0,
                    formats: [f::ARGB8888, f::XRGB8888, f::ABGR8888, f::XBGR8888]
                        .into_iter()
                        .map(|c| (c, vec![f::MOD_LINEAR]))
                        .collect(),
                }
            }
        }
    }

    /// Imports a capture client's dmabuf as buffer `buffer` (the Compositor's id; `first` in its
    /// capture frame). Kept until [`Stage::destroy_buffer`].
    pub fn import_capture_dmabuf(
        &mut self,
        buffer: u64,
        desc: &DmabufDesc,
    ) -> Result<(), ImportError> {
        if self.surfaces.captures.buffers.contains_key(&buffer) {
            return Err(ImportError::Duplicate);
        }
        let image = match &self.gfx {
            super::gfx::Gfx::Vulkan(v) => CaptureImage::Dmabuf(v.bindings.captures.import(desc)?),
            super::gfx::Gfx::Null(_) => {
                if crate::gpu::capture::capture_format(desc.fourcc).is_none()
                    || desc.planes.is_empty()
                {
                    return Err(ImportError::Unsupported {
                        fourcc: desc.fourcc,
                        modifier: desc.modifier,
                    });
                }
                CaptureImage::Null([desc.width, desc.height])
            }
        };
        self.surfaces
            .captures
            .buffers
            .insert(buffer, Arc::new(image));
        Ok(())
    }

    /// Forgets a capture client's dmabuf (its `wl_buffer` was destroyed). Frames that still write
    /// it keep it until they complete; queued frames into it fail.
    pub(crate) fn forget_capture_buffer(&mut self, buffer: u64) {
        let Some(img) = self.surfaces.captures.buffers.remove(&buffer) else {
            return;
        };
        let caps = &mut self.surfaces.captures;
        let mut k = 0;
        while k < caps.queued.len() {
            if matches!(&caps.queued[k].dst, Dst::Dmabuf(i) if Arc::ptr_eq(i, &img)) {
                let r = caps.queued.remove(k);
                caps.events.push(CaptureEvent::Failed {
                    frame: r.frame,
                    reason: CaptureFailure::Unknown,
                });
            } else {
                k += 1;
            }
        }
        let last = self.gfx.last_submitted();
        self.surfaces.captures.retire.push_back((last, img));
    }

    /// Allows or forbids capture of a placement (`CAPTURE_OK`, clear by default: R5, `05u` #14).
    pub fn set_capture_allowed(&mut self, row: Row, allowed: bool) {
        let Some(f) = self.shell.placements.flags.get_mut(row as usize) else {
            return;
        };
        let was = *f & pl_flags::CAPTURE_OK != 0;
        if was == allowed {
            return;
        }
        if allowed {
            *f |= pl_flags::CAPTURE_OK;
        } else {
            *f &= !pl_flags::CAPTURE_OK;
        }
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        if !allowed {
            let windows: Vec<u64> = self
                .surfaces
                .captures
                .queued
                .iter()
                .filter_map(|r| {
                    if let CaptureTarget::Window { root } = r.target {
                        Some(root)
                    } else {
                        None
                    }
                })
                .collect();
            for root in windows {
                if self
                    .window_of_root(root)
                    .is_some_and(|(_, w)| self.surfaces.windows[w as usize].row == row)
                {
                    self.stop_window_captures(root, false);
                }
            }
        }
        let bounds = crate::geom::Rect::from_xywh(
            0.0,
            0.0,
            2.0 * self.shell.placements.half_ext[row as usize][0],
            2.0 * self.shell.placements.half_ext[row as usize][1],
        );
        self.damage_row(row, &bounds);
    }

    /// Allows or forbids capture of a program window.
    pub fn set_window_capture_allowed(&mut self, window: u32, allowed: bool) {
        if let Some(row) = self.window_row(window) {
            self.set_capture_allowed(row, allowed);
        }
    }

    /// The window whose tree has `root` as its root surface: (its rectangle in window space,
    /// the window's id).
    fn window_of_root(&self, root: u64) -> Option<([f32; 4], u32)> {
        let w = self.surfaces.window_of(root)?;
        let win = self.surfaces.windows.get(w as usize).filter(|w| w.mapped)?;
        let t = win.tree.iter().find(|t| t.surface == root)?;
        Some(([t.offset[0], t.offset[1], t.size[0], t.size[1]], w))
    }

    /// The output whose frames carry captures of window `w`: one that shows it, else the first.
    fn window_carrier(&self, w: u32) -> usize {
        let views = self.surfaces.windows.get(w as usize).map_or(0, |w| w.views);
        (0..self.outputs.len())
            .find(|&o| {
                self.outputs[o]
                    .views
                    .iter()
                    .any(|&v| v < 64 && views & (1 << v) != 0)
            })
            .unwrap_or(0)
    }

    /// Fails every queued frame of the window whose root surface is `root`; with `guests` false,
    /// only those of capture clients (a guest grant does not depend on the local capture grant).
    fn stop_window_captures(&mut self, root: u64, guests: bool) {
        let caps = &mut self.surfaces.captures;
        let mut k = 0;
        while k < caps.queued.len() {
            if caps.queued[k].target == (CaptureTarget::Window { root })
                && (guests || caps.queued[k].session & super::guests::GUEST_SESSION == 0)
            {
                let r = caps.queued.remove(k);
                caps.events.push(CaptureEvent::Failed {
                    frame: r.frame,
                    reason: CaptureFailure::Stopped,
                });
            } else {
                k += 1;
            }
        }
    }

    /// A capture frame (C7 point 5): fill `dst` with `target` — at once (`immediate`: at the
    /// carrier's next vblank), or at the source's next change. `damage`: what the client says its
    /// buffer needs rewritten at least, buffer px. Answered by `CaptureEvent::Done` or `Failed`.
    /// The cursor is not drawn into pictures: the Stage draws no cursor of its own yet.
    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one capture frame, as the protocols give them"
    )]
    pub fn capture(
        &mut self,
        frame: u64,
        session: u64,
        target: CaptureTarget,
        dst: CaptureDst,
        damage: &[[i32; 4]],
        cursor: bool,
        immediate: bool,
    ) {
        self.gfx.want_capture_pipelines();
        let _ = cursor;
        let fail = |this: &mut Self, reason: CaptureFailure| {
            this.captures()
                .events
                .push(CaptureEvent::Failed { frame, reason })
        };
        let dst = match dst {
            CaptureDst::Dmabuf { buffer } => match self.surfaces.captures.buffers.get(&buffer) {
                Some(img) => Dst::Dmabuf(img.clone()),
                None => return fail(self, CaptureFailure::BufferConstraints),
            },
            CaptureDst::Shm {
                width,
                height,
                stride,
                fourcc,
                write,
            } => {
                if !CAPTURE_FOURCCS.contains(&fourcc)
                    || width == 0
                    || height == 0
                    || stride < width * 4
                {
                    return fail(self, CaptureFailure::BufferConstraints);
                }
                Dst::Shm {
                    write,
                    size: [width, height],
                    fourcc,
                }
            }
        };
        let [w, h] = dst.size();
        let (carrier, ready) = match target {
            CaptureTarget::Output { output, region } => {
                let Some(out) = self.outputs.get(output) else {
                    return fail(self, CaptureFailure::Stopped);
                };
                let area = output_rect(out, region);
                if area.is_empty()
                    || (area.width() - w as i32).abs() > 1
                    || (area.height() - h as i32).abs() > 1
                {
                    return fail(self, CaptureFailure::BufferConstraints);
                }
                self.surfaces
                    .captures
                    .sessions
                    .entry(session)
                    .or_default()
                    .output = Some(output);
                (output, immediate)
            }
            CaptureTarget::Window { root } => {
                let Some((rect, window)) = self.window_of_root(root) else {
                    return fail(self, CaptureFailure::Stopped);
                };
                let row = self.surfaces.windows[window as usize].row;
                if self.shell.placements.flags[row as usize] & pl_flags::CAPTURE_OK == 0
                    && !self.guest_capture_admitted(session, window)
                {
                    return fail(self, CaptureFailure::Stopped);
                }
                let s = w as f32 / rect[2].max(1e-3);
                if rect[2] <= 0.0 || (rect[3] * s - h as f32).abs() > 1.5 {
                    return fail(self, CaptureFailure::BufferConstraints);
                }
                (self.window_carrier(window), immediate)
            }
        };
        let caps = self.captures();
        caps.queued.retain(|r| r.frame != frame);
        caps.queued.push(Request {
            frame,
            session,
            target,
            dst,
            client_damage: damage.to_vec(),
            ready,
            carrier,
            window: None,
            sketch: None,
        });
        if ready && let Some(out) = self.outputs.get_mut(carrier) {
            out.dirty = true;
        }
        self.arm_dirty(crate::time::now_ns());
    }

    /// Render only the native pieces covered by a local sketch grant. The
    /// caller ends this session after delivery, including on timeout.
    pub fn capture_sketch(
        &mut self,
        frame: u64,
        items: std::collections::BTreeSet<u32>,
        write: ShmWrite,
    ) -> bool {
        let Some(out) = self.outputs.first() else {
            return false;
        };
        let (width, height) = (out.desc.width, out.desc.height);
        if items.is_empty() || width as u64 * height as u64 > 16_777_216 {
            return false;
        }
        self.capture(
            frame,
            frame,
            CaptureTarget::Output {
                output: 0,
                region: None,
            },
            CaptureDst::Shm {
                width,
                height,
                stride: width * 4,
                fourcc: crate::surfaces::drm_format::ABGR8888,
                write,
            },
            &[],
            false,
            true,
        );
        let Some(req) = self
            .captures()
            .queued
            .last_mut()
            .filter(|r| r.frame == frame)
        else {
            return false;
        };
        req.sketch = Some(items);
        true
    }

    /// The client let go of capture frame `frame`: it is never filled, and no event follows.
    pub fn cancel_capture(&mut self, frame: u64) {
        let caps = self.captures();
        caps.queued.retain(|r| r.frame != frame);
        for r in caps.recording.iter_mut().chain(caps.in_flight.iter_mut()) {
            if r.frame == frame {
                r.cancelled = true;
            }
        }
    }

    /// A capture session ended: its state (its image, for shared memory) goes once no frame
    /// writes it.
    pub fn end_capture_session(&mut self, session: u64) {
        let last = self.gfx.last_submitted();
        let caps = self.captures();
        caps.queued.retain(|r| r.session != session);
        if let Some(s) = caps.sessions.remove(&session)
            && let Some((img, _)) = s.offscreen
        {
            caps.retire.push_back((last, img));
        }
    }

    /// Window `window` changed (a buffer latched, its tree changed): its captures waiting for a
    /// change become due.
    pub(crate) fn capture_window_changed(&mut self, window: u32) {
        if self.surfaces.captures.queued.is_empty() {
            return;
        }
        let roots: Vec<u64> = self
            .surfaces
            .windows
            .get(window as usize)
            .map(|w| w.tree.iter().map(|t| t.surface).collect())
            .unwrap_or_default();
        let mut carriers = 0u32;
        for r in self.surfaces.captures.queued.iter_mut() {
            if let CaptureTarget::Window { root } = r.target
                && roots.contains(&root)
                && !r.ready
            {
                r.ready = true;
                carriers |= 1 << r.carrier;
            }
        }
        for (o, out) in self.outputs.iter_mut().enumerate() {
            if carriers & (1 << o) != 0 {
                out.dirty = true;
            }
        }
    }

    /// The window whose root surface is `root` went away: its queued captures stop.
    pub(crate) fn capture_window_gone(&mut self, root: u64) {
        self.stop_window_captures(root, true);
    }

    /// Before output `o` records its frame: the window captures it carries get their pass (the
    /// capture root's record, a chunk of the window's surfaces, the view).
    pub(super) fn prepare_window_captures(&mut self, o: usize) {
        let due: Vec<usize> = (0..self.surfaces.captures.queued.len())
            .filter(|&k| {
                let r = &self.surfaces.captures.queued[k];
                r.carrier == o
                    && r.ready
                    && r.window.is_none()
                    && matches!(r.target, CaptureTarget::Window { .. })
            })
            .collect();
        for k in due {
            let (target, size) = {
                let r = &self.surfaces.captures.queued[k];
                (r.target, r.dst.size())
            };
            let CaptureTarget::Window { root } = target else {
                continue;
            };
            let Some((rect, window)) = self.window_of_root(root) else {
                continue;
            };
            if !self.surfaces.captures.root_written {
                self.tables.roots.write(
                    CAPTURE_ROOT,
                    RootGpu {
                        flags: root_flags::CAPTURE_OK,
                        opacity: 1.0,
                        m0: [1.0, 0.0, 0.0, 0.0],
                        m1: [0.0, 1.0, 0.0, 1.0],
                        m2: [0.0, 0.0, 1.0, 0.0],
                        ..Default::default()
                    },
                );
                self.surfaces.captures.root_written = true;
            }
            let mut prims = std::mem::take(&mut self.scratch_prims);
            prims.clear();
            for t in &self.surfaces.windows[window as usize].tree {
                if let Some(slot) = self.surfaces.slot_of(t.surface) {
                    prims.push(Prim::surface(
                        Kind::Surface,
                        [
                            t.offset[0] - rect[0],
                            t.offset[1] - rect[1],
                            t.size[0],
                            t.size[1],
                        ],
                        slot,
                        0xFFFF_FFFF,
                        prim_flags::ROOT_DIRECT,
                        CAPTURE_ROOT,
                        0,
                    ));
                }
            }
            let count = prims.len() as u32;
            let chunk = match self.arena_alloc.alloc(count) {
                Some(range)
                    if count > 0 && self.arena.write(range.block, range.first, &prims).is_ok() =>
                {
                    Some(range)
                }
                Some(range) => {
                    self.arena_alloc.free(range);
                    None
                }
                None => None,
            };
            self.scratch_prims = prims;
            let Some(chunk) = chunk else {
                continue;
            };
            let pass = WindowPass {
                view: window_view(rect, size[0], size[1]),
                cmd: DrawCmd::quads(chunk.block, chunk.first, chunk.count),
                chunk,
            };
            self.surfaces.captures.queued[k].window = Some(pass);
        }
    }

    /// The frame `serial` that recorded this turn's capture passes was submitted.
    pub(crate) fn captures_committed(&mut self, serial: u64) {
        let caps = &mut self.surfaces.captures;
        for mut r in caps.recording.drain(..) {
            r.serial = serial;
            r.request = None;
            caps.in_flight.push(r);
        }
    }

    /// The frame that recorded capture passes was abandoned: they are queued again.
    pub(crate) fn captures_rolled_back(&mut self) {
        let caps = &mut self.surfaces.captures;
        for r in caps.recording.drain(..).rev() {
            if let Some(s) = caps.sessions.get_mut(&r.session) {
                s.busy = false;
            }
            if let Some(req) = r.request
                && !r.cancelled
            {
                caps.queued.insert(0, req);
            }
        }
    }

    /// Frame `serial` completed: its captures are done (a shared-memory one once its rows are
    /// written by the worker); images it was the last to write go.
    pub(crate) fn captures_completed(&mut self, serial: u64) {
        while self
            .surfaces
            .captures
            .retire
            .front()
            .is_some_and(|(s, _)| *s <= serial)
        {
            self.surfaces.captures.retire.pop_front();
        }
        if self
            .surfaces
            .captures
            .in_flight
            .iter()
            .all(|r| r.serial > serial)
        {
            return;
        }
        let mut done = Vec::new();
        let caps = &mut self.surfaces.captures;
        let mut k = 0;
        while k < caps.in_flight.len() {
            if caps.in_flight[k].serial <= serial {
                done.push(caps.in_flight.remove(k));
            } else {
                k += 1;
            }
        }
        for r in done {
            if !r.chunk.is_empty() {
                self.retire_stage_range(r.chunk);
            }
            if r.cancelled {
                if let Some(s) = self.surfaces.captures.sessions.get_mut(&r.session) {
                    s.busy = false;
                }
                continue;
            }
            match (&r.dst, r.image) {
                (Dst::Shm { write, .. }, Some(image))
                    if matches!(*image, CaptureImage::Offscreen(_)) =>
                {
                    self.ensure_capture_worker();
                    if let Some(w) = self.surfaces.captures.worker.as_mut() {
                        w.tx.send(WriteJob {
                            frame: r.frame,
                            session: r.session,
                            image,
                            write: write.clone(),
                            rects: r.writes,
                            damage: r.damage,
                            time_ns: r.time_ns,
                        });
                        w.tx.flush();
                    }
                }
                _ => {
                    if let Some(s) = self.surfaces.captures.sessions.get_mut(&r.session) {
                        s.busy = false;
                    }
                    self.surfaces.captures.events.push(CaptureEvent::Done {
                        frame: r.frame,
                        damage: r.damage,
                        time_ns: r.time_ns,
                        transform: 0,
                    });
                }
            }
        }
    }

    fn ensure_capture_worker(&mut self) {
        if self.surfaces.captures.worker.is_some() {
            return;
        }
        let wake = Wake::parked();
        let (tx, worker_rx) = mailbox::<WriteJob>(64, Some(wake.clone()));
        let (worker_tx, rx) = mailbox::<WriteDone>(64, Some(self.links.wake.clone()));
        if let Ok(join) = std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || worker_main(wake, worker_rx, worker_tx))
        {
            self.surfaces.captures.worker = Some(Worker {
                tx,
                rx,
                join: Some(join),
            });
        }
    }

    /// The worker wrote pictures into clients' pools: their frames are done. Returns whether
    /// anything arrived.
    pub(crate) fn on_capture_results(&mut self) -> bool {
        let mut done = Vec::new();
        if let Some(w) = self.surfaces.captures.worker.as_mut() {
            w.tx.flush();
            while let Some(d) = w.rx.recv() {
                done.push(d);
            }
        }
        let any = !done.is_empty();
        let mut frees = 0u32;
        let caps = &mut self.surfaces.captures;
        for d in done {
            if let Some(s) = caps.sessions.get_mut(&d.session) {
                s.busy = false;
                frees += 1;
            }
            caps.events.push(if d.ok {
                CaptureEvent::Done {
                    frame: d.frame,
                    damage: d.damage,
                    time_ns: d.time_ns,
                    transform: 0,
                }
            } else {
                CaptureEvent::Failed {
                    frame: d.frame,
                    reason: CaptureFailure::Unknown,
                }
            });
        }
        if frees > 0 {
            let carriers: Vec<usize> = self
                .surfaces
                .captures
                .queued
                .iter()
                .filter(|r| r.ready)
                .map(|r| r.carrier)
                .collect();
            for o in carriers {
                if let Some(out) = self.outputs.get_mut(o) {
                    out.dirty = true;
                }
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_view_maps_its_rectangle_onto_the_buffer() {
        let v = window_view([-10.0, -5.0, 200.0, 100.0], 400, 200);
        let clip = |p: [f32; 2]| {
            let rel = [
                (0 - v.cell[0]) as f32 * 64.0 + p[0] - v.off[0],
                (0 - v.cell[1]) as f32 * 64.0 + p[1] - v.off[1],
            ];
            [
                v.rel_to_clip[0][0] * rel[0] + v.rel_to_clip[1][0] * rel[1],
                v.rel_to_clip[0][1] * rel[0] + v.rel_to_clip[1][1] * rel[1],
            ]
        };
        let a = clip([0.0, 0.0]);
        let b = clip([200.0, 100.0]);
        assert!(
            (a[0] + 1.0).abs() < 1e-5 && (a[1] + 1.0).abs() < 1e-5,
            "{a:?}"
        );
        assert!(
            (b[0] - 1.0).abs() < 1e-5 && (b[1] - 1.0).abs() < 1e-5,
            "{b:?}"
        );
        assert_eq!(v.px_per_unit, 2.0);
        assert_ne!(v.flags & view_flags::CAPTURE, 0);
    }

    #[test]
    fn session_damage_is_kept_per_output_and_whole_at_first() {
        let mut caps = Captures::default();
        let full = IRect::from_size(100, 50);
        assert_eq!(
            caps.take_session_damage(7, Some(IRect::from_size(100, 50)), full),
            vec![[0, 0, 100, 50]],
            "a session's first frame is whole"
        );
        caps.sessions.get_mut(&7).unwrap().output = Some(0);
        let mut r = Region::default();
        r.add(IRect::new(10, 10, 20, 20), 0, full);
        caps.note_damage(1, &r);
        assert_eq!(
            caps.take_session_damage(7, Some(full), full),
            Vec::<[i32; 4]>::new(),
            "another output's damage is not this session's"
        );
        caps.note_damage(0, &r);
        assert_eq!(
            caps.take_session_damage(7, Some(IRect::new(5, 5, 105, 55)), full),
            vec![[5, 5, 10, 10]]
        );
        assert!(
            caps.take_session_damage(7, Some(full), full).is_empty(),
            "taken once"
        );
    }
}
