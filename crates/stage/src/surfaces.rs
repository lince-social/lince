//! Other programs' windows: buffers, surfaces and their commits, as the Compositor hands them to
//! the Stage (design: `04c` C7, `02d` §9.1–9.2 "Program surfaces", `05c` §1–2).
//!
//! The Compositor speaks the Wayland protocols on the Stage thread and calls the Stage with plain
//! data: the descriptors below use std types only, and every id is the Compositor's own (a
//! `BufferId`, a `SurfaceId`, a `CommitSerial`, all `u64` here), so the Program passes them
//! through unchanged.
//!
//! ```text
//! import_dmabuf / import_shm (buffer id)      once per wl_buffer: the import is cached
//! commit(surface id, Commit { attach, damage, ready, ... })
//!     ready = the buffer's "rendering finished" fence (a sync file): the Stage waits for it in
//!             its epoll set and never samples an unfinished buffer, never waits for one —
//!             until it signals, the previous buffer stays on screen (K2)
//!     latch, at the frame: the surface's texture switches, its damage is redrawn
//! map_window(workspace, pose, size, tree)     a placement whose content is a surface tree
//! take_surface_events(&mut out)               Release { buffer }, FrameDone, Presented, Discarded
//! ```
//!
//! A shared-memory buffer is copied by a worker, damaged rows only, into the surface's own
//! texture (one per surface: each commit's damage is relative to the surface's previous
//! content), and released as soon as the copy is done. A dmabuf is imported once per buffer and
//! sampled in place; it is released when a newer buffer has been latched and the last frame
//! that sampled it has completed (G5).
//!
//! The Compositor runs inside the Stage's loop through [`StageExtension`]: its event loop's fd is
//! in the Stage's `epoll` set, and it is dispatched at step 4 of the loop ("other programs'
//! requests", `05n` §3).

use crate::host::Host;
use crate::stage::Stage;
use crate::time::Ns;
use std::collections::BTreeMap;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Arc;

/// `fourcc_code('A', 'R', '2', '4')` and friends: the DRM formats the Stage samples.
pub mod drm_format {
    const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
        a as u32 | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24
    }
    pub const ARGB8888: u32 = fourcc(b'A', b'R', b'2', b'4');
    pub const XRGB8888: u32 = fourcc(b'X', b'R', b'2', b'4');
    pub const ABGR8888: u32 = fourcc(b'A', b'B', b'2', b'4');
    pub const XBGR8888: u32 = fourcc(b'X', b'B', b'2', b'4');
    /// `DRM_FORMAT_MOD_LINEAR`.
    pub const MOD_LINEAR: u64 = 0;
    /// `DRM_FORMAT_MOD_INVALID`: the buffer's layout is implicit.
    pub const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

    /// Bytes per pixel of a format the Stage samples, and whether its alpha is ignored.
    pub fn info(fourcc: u32) -> Option<(u32, bool)> {
        match fourcc {
            ARGB8888 | ABGR8888 => Some((4, false)),
            XRGB8888 | XBGR8888 => Some((4, true)),
            _ => None,
        }
    }
}

/// One memory plane of a dmabuf.
#[derive(Debug)]
pub struct DmabufPlane {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// A program's GPU buffer, as linux-dmabuf describes it. The Stage duplicates the plane fds it
/// keeps.
#[derive(Debug)]
pub struct DmabufDesc {
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    pub modifier: u64,
    /// The buffer's rows run bottom to top.
    pub y_inverted: bool,
    pub planes: Vec<DmabufPlane>,
}

/// Copies a rectangle `[x, y, w, h]` (buffer pixels) of a shared-memory buffer into `dst`, row by
/// row, row `r` at `dst[r * dst_stride..]`; `false` if the pool can no longer be read. Called on
/// the Stage's upload worker, so it must be callable from any thread.
pub type ShmCopy = Arc<dyn Fn([i32; 4], &mut [u8], usize) -> bool + Send + Sync>;

/// A program's shared-memory buffer.
#[derive(Clone)]
pub struct ShmDesc {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub fourcc: u32,
    pub bytes_per_pixel: u32,
    pub copy: ShmCopy,
}

impl std::fmt::Debug for ShmDesc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShmDesc")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("stride", &self.stride)
            .field("fourcc", &self.fourcc)
            .finish_non_exhaustive()
    }
}

/// What a commit does to the surface's buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attach {
    /// No `wl_surface.attach` since the last commit: the current buffer stays.
    #[default]
    Unchanged,
    /// A buffer was attached (it may be the current one again).
    Buffer(u64),
    /// A null buffer was attached: the surface shows nothing.
    Detach,
}

/// One `wl_surface.commit`.
#[derive(Debug, Default)]
pub struct Commit {
    /// The Compositor's commit serial for this surface.
    pub serial: u64,
    pub attach: Attach,
    /// Damaged rectangles `[x, y, w, h]` in buffer pixels. Empty means no pixels changed (a
    /// commit for a frame callback, feedback or state only, or a buffer whose program damaged
    /// nothing); the whole buffer is `[[0, 0, w, h]]`. The Stage redraws the whole surface by
    /// itself on its first content and when the buffer's size changes.
    pub damage: Vec<[i32; 4]>,
    /// The buffer's "rendering finished" fence, a sync file (`export_read_fence`, or an explicit
    /// acquire point); `None` when the buffer is ready now (shared memory).
    pub ready: Option<OwnedFd>,
    /// The program asked for a frame callback.
    pub wants_frame: bool,
    /// The program asked for presentation feedback of this commit.
    pub wants_feedback: bool,
    /// The part of the buffer shown, `[x, y, w, h]` in buffer px as the program drew it (before
    /// the transform is undone): the viewport's source, stretched to the surface's size. `None`:
    /// all of the buffer. Double-buffered: it changes with this commit.
    pub source: Option<[f32; 4]>,
    /// How the program rotated or flipped its buffer.
    pub transform: BufferTransform,
    /// `commit-timing-v1`: not shown before this time (CLOCK_MONOTONIC ns).
    pub target_time: Option<Ns>,
    /// `fifo-v1`: this content sets a barrier, cleared once it has been shown for a refresh (or
    /// at a refresh while no output shows the surface).
    pub fifo_barrier: bool,
    /// `fifo-v1`: this content waits until the barrier set by earlier content is cleared.
    pub fifo_wait: bool,
    /// `wp_tearing_control_v1`.
    pub presentation_hint: PresentationHint,
    /// `wp_content_type_v1`.
    pub content_type: ContentType,
    /// Cursor surfaces (`wl_pointer.set_cursor`): the hotspot in the buffer's px — the
    /// Compositor's surface-local one (set_cursor's, moved by the surface's attach offsets) times
    /// the buffer scale; `None` for any other surface. A program's cursor surface goes to a
    /// cursor plane, or a nested host's parent, with it (`Surfaces::program_cursor_image`, DR-47).
    pub cursor_hotspot: Option<[i32; 2]>,
}

/// How a program rotated or flipped its buffer (`wl_surface.set_buffer_transform`, numbered as
/// `wl_output.transform`); the Stage undoes it when it samples the buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BufferTransform {
    #[default]
    Normal,
    R90,
    R180,
    R270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl BufferTransform {
    /// From `wl_output.transform`'s number; an unknown one is `Normal`.
    pub fn from_wl(v: u32) -> BufferTransform {
        use BufferTransform::*;
        [
            Normal, R90, R180, R270, Flipped, Flipped90, Flipped180, Flipped270,
        ]
        .get(v as usize)
        .copied()
        .unwrap_or(Normal)
    }

    /// Where a point `(s, t)` of the surface's unit square lies in the buffer's unit square (as
    /// the program drew it): `s · col_s + t · col_t + offset`, returned as `(col_s, col_t, offset)`.
    pub fn affine(self) -> ([f32; 2], [f32; 2], [f32; 2]) {
        use BufferTransform::*;
        match self {
            Normal => ([1.0, 0.0], [0.0, 1.0], [0.0, 0.0]),
            R90 => ([0.0, -1.0], [1.0, 0.0], [0.0, 1.0]),
            R180 => ([-1.0, 0.0], [0.0, -1.0], [1.0, 1.0]),
            R270 => ([0.0, 1.0], [-1.0, 0.0], [1.0, 0.0]),
            Flipped => ([-1.0, 0.0], [0.0, 1.0], [1.0, 0.0]),
            Flipped90 => ([0.0, 1.0], [1.0, 0.0], [0.0, 0.0]),
            Flipped180 => ([1.0, 0.0], [0.0, -1.0], [0.0, 1.0]),
            Flipped270 => ([0.0, -1.0], [-1.0, 0.0], [1.0, 1.0]),
        }
    }

    /// The transform that maps the buffer's unit square back onto the surface's.
    pub fn inverse(self) -> BufferTransform {
        match self {
            BufferTransform::R90 => BufferTransform::R270,
            BufferTransform::R270 => BufferTransform::R90,
            t => t,
        }
    }

    /// Maps a point with [`BufferTransform::affine`].
    pub fn apply(self, p: [f32; 2]) -> [f32; 2] {
        let (a, b, c) = self.affine();
        [
            a[0] * p[0] + b[0] * p[1] + c[0],
            a[1] * p[0] + b[1] * p[1] + c[1],
        ]
    }
}

/// How a commit may be presented (`wp_tearing_control_v1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresentationHint {
    /// At a vertical blank, never torn (the default).
    #[default]
    Vsync,
    /// As soon as possible, tearing accepted (a fullscreen game): the host may flip at once while
    /// the surface is scanned out directly.
    Async,
}

/// What a surface shows, as its program says (`wp_content_type_v1`): video and games prefer
/// display planes (overlays, direct scan-out).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContentType {
    #[default]
    None,
    Photo,
    Video,
    Game,
}

/// The part of a buffer a surface shows and how: the viewport's source (buffer px, as the program
/// drew it: `[x, y, w, h]`; `None` for all of it) and the buffer transform. Stretched to the
/// surface's size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceView {
    pub source: Option<[f32; 4]>,
    pub transform: BufferTransform,
}

impl SurfaceView {
    /// The source rectangle in a buffer of `size`, clamped to it; all of it when there is none or
    /// it is empty.
    pub fn source_in(&self, size: [u32; 2]) -> [f32; 4] {
        let (bw, bh) = (size[0] as f32, size[1] as f32);
        match self.source {
            Some([x, y, w, h])
                if w > 0.0
                    && h > 0.0
                    && x.is_finite()
                    && y.is_finite()
                    && w.is_finite()
                    && h.is_finite() =>
            {
                let x0 = x.clamp(0.0, bw);
                let y0 = y.clamp(0.0, bh);
                let x1 = (x + w).clamp(x0, bw);
                let y1 = (y + h).clamp(y0, bh);
                if x1 > x0 && y1 > y0 {
                    [x0, y0, x1 - x0, y1 - y0]
                } else {
                    [0.0, 0.0, bw, bh]
                }
            }
            _ => [0.0, 0.0, bw, bh],
        }
    }

    /// Surface unit square → texture coordinates of a buffer of `size` (the `uv_xf` of
    /// `SurfaceGpu`): the transform, then the source, then the rows' order.
    pub fn uv_xf(&self, size: [u32; 2], y_inverted: bool) -> [f32; 6] {
        let (bw, bh) = (size[0].max(1) as f32, size[1].max(1) as f32);
        let [sx, sy, sw, sh] = self.source_in(size);
        let (ku, kv, ou, ov) = (sw / bw, sh / bh, sx / bw, sy / bh);
        let (a, b, c) = self.transform.affine();
        let mut uv = [
            ku * a[0],
            kv * a[1],
            ku * b[0],
            kv * b[1],
            ou + ku * c[0],
            ov + kv * c[1],
        ];
        if y_inverted {
            uv[1] = -uv[1];
            uv[3] = -uv[3];
            uv[5] = 1.0 - uv[5];
        }
        uv
    }

    /// A rectangle of a buffer of `size` (buffer px `[x, y, w, h]`) as a rectangle of the
    /// surface's unit square `[s0, t0, s1, t1]`, clipped to it; `None` when it misses the source.
    pub fn unit_rect(&self, size: [u32; 2], r: &[i32; 4]) -> Option<[f32; 4]> {
        let [sx, sy, sw, sh] = self.source_in(size);
        let u0 = ((r[0] as f32 - sx) / sw).clamp(0.0, 1.0);
        let v0 = ((r[1] as f32 - sy) / sh).clamp(0.0, 1.0);
        let u1 = ((r[0] as f32 + r[2] as f32 - sx) / sw).clamp(0.0, 1.0);
        let v1 = ((r[1] as f32 + r[3] as f32 - sy) / sh).clamp(0.0, 1.0);
        if u1 <= u0 || v1 <= v0 {
            return None;
        }
        let inv = self.transform.inverse();
        let p = inv.apply([u0, v0]);
        let q = inv.apply([u1, v1]);
        Some([
            p[0].min(q[0]),
            p[1].min(q[1]),
            p[0].max(q[0]),
            p[1].max(q[1]),
        ])
    }

    /// Whether the buffer is shown as it is: no transform, and a source of whole pixels (`size`
    /// px of it): what a display plane may take unchanged. The source in whole pixels.
    pub fn plane_source(&self, size: [u32; 2]) -> Option<[u32; 4]> {
        if self.transform != BufferTransform::Normal {
            return None;
        }
        let s = self.source_in(size);
        s.iter()
            .all(|v| v.fract() == 0.0)
            .then(|| [s[0] as u32, s[1] as u32, s[2] as u32, s[3] as u32])
    }
}

/// One surface of a window's tree, in paint order: the toplevel first, then subsurfaces, then
/// popups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeSurface {
    pub surface: u64,
    /// Top-left in the window's own space, logical px.
    pub offset: [f32; 2],
    /// Size in the window's own space, logical px (the buffer is scaled to it).
    pub size: [f32; 2],
}

/// What the Stage reports back to the Compositor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceEvent {
    /// The program may reuse this buffer.
    Release { buffer: u64 },
    /// `wl_callback.done`: a frame of an output that shows the surface went out (composed and
    /// submitted, scanned out, or found to need nothing), so the program's next commit has a whole
    /// refresh until the latch of the frame after (DR-37). `time_ms` is the vblank before that
    /// frame's target.
    FrameDone { surface: u64, time_ms: u32 },
    /// `wp_presentation_feedback.presented` for commits up to `through`.
    Presented {
        surface: u64,
        through: u64,
        output: usize,
        time_ns: Ns,
        refresh_ns: u64,
        variable_refresh: bool,
        seq: u64,
        flags: u32,
    },
    /// `wp_presentation_feedback.discarded`: the commit was replaced before it was shown.
    Discarded { surface: u64, through: u64 },
    /// Surface `surface` now covers output `output` exactly (`candidate`), or no longer does: the
    /// glue tells the program, through dmabuf feedback, what that output's primary plane scans out
    /// (`SurfaceCtl::ScanoutTranche`), or withdraws it, so it can allocate buffers the plane takes
    /// (P-11).
    Scanout {
        surface: u64,
        output: usize,
        candidate: bool,
    },
    /// The outputs that show window `window` changed (bit per output index), or the scale its
    /// program should draw at (`scale_120` / 120: the largest scale of those outputs, kept while
    /// it is on none): the glue sends `wl_surface.enter`/`leave` and the preferred scale
    /// (`02d` §9.2, D6; DR-48). Shown means inside a view's visible set and not hidden, covered
    /// or not.
    WindowOutputs {
        window: u32,
        outputs: u32,
        scale_120: u32,
    },
    /// What output `output` describes changed: its size (the nested host's window resized, a
    /// mode set), its scale or its refresh. The glue reads `Stage::output_descs` again and tells
    /// the programs (`wl_output` mode, scale and done; `xdg_output` logical size).
    OutputChanged { output: usize },
}

/// A point on a program's DRM syncobj timeline (`linux-drm-syncobj-v1`): the timeline's file
/// descriptor, as the program handed it over, and the point's value.
#[derive(Clone, Debug)]
pub struct SyncPoint {
    pub timeline: Arc<OwnedFd>,
    pub point: u64,
}

/// Explicit synchronisation of one commit's buffer: the Stage reads the buffer only once
/// `acquire` has signalled, and signals `release` once nothing reads it for this commit any more
/// (replaced after it was shown, replaced unshown, or its surface destroyed). DECISIONS.md DR-11.
#[derive(Clone, Debug)]
pub struct ExplicitSync {
    pub acquire: SyncPoint,
    pub release: SyncPoint,
}

/// What a capture frame shows (`04c` C7 point 5, `05c` §12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTarget {
    /// The Stage's output `output` (its index), or the part `region` of it: `[x, y, w, h]` in the
    /// output's logical px. Every root without `CAPTURE_OK` is left out (R5).
    Output {
        output: usize,
        region: Option<[i32; 4]>,
    },
    /// The program window whose root surface is `root` (the Compositor's id), alone: its root
    /// surface's rectangle with every subsurface and popup over it. Refused unless the window is
    /// allowed for capture.
    Window { root: u64 },
}

/// Writes a rectangle of a capture into a client's shared-memory buffer: `[x, y, w, h]` in buffer
/// px, its rows starting at `bytes[0]`, `stride` bytes apart. `false` if the pool can no longer
/// be written. Called on the Stage's capture worker, so it must be callable from any thread.
pub type ShmWrite = Arc<dyn Fn([i32; 4], &[u8], usize) -> bool + Send + Sync>;

/// Where a capture frame goes.
#[derive(Clone)]
pub enum CaptureDst {
    /// A client's dmabuf, imported with [`Stage::import_capture_dmabuf`].
    Dmabuf { buffer: u64 },
    /// A client's shared-memory buffer in one of the 8-bit RGB formats.
    Shm {
        width: u32,
        height: u32,
        stride: u32,
        fourcc: u32,
        write: ShmWrite,
    },
}

impl std::fmt::Debug for CaptureDst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureDst::Dmabuf { buffer } => {
                f.debug_struct("Dmabuf").field("buffer", buffer).finish()
            }
            CaptureDst::Shm {
                width,
                height,
                stride,
                fourcc,
                ..
            } => f
                .debug_struct("Shm")
                .field("width", width)
                .field("height", height)
                .field("stride", stride)
                .field("fourcc", fourcc)
                .finish_non_exhaustive(),
        }
    }
}

/// Why a capture frame was not filled.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFailure {
    Unknown = 0,
    /// The buffer does not fit the source (size or format): the client reallocates.
    BufferConstraints = 1,
    /// The source is gone, or no longer allowed for capture.
    Stopped = 2,
}

/// What the Stage reports about capture frames, after the turn that produced it.
#[derive(Clone, Debug, PartialEq)]
pub enum CaptureEvent {
    /// The frame's buffer holds the picture. `damage`: what changed since the session's previous
    /// frame, in buffer px (everything for a session's first frame); `time_ns`: when the picture
    /// was to be shown on its output; `transform`: `wl_output.transform` of the picture.
    Done {
        frame: u64,
        damage: Vec<[i32; 4]>,
        time_ns: Ns,
        transform: u32,
    },
    Failed {
        frame: u64,
        reason: CaptureFailure,
    },
}

/// `wp_presentation_feedback` flags.
pub mod presentation_flags {
    pub const VSYNC: u32 = 0x1;
    pub const HW_CLOCK: u32 = 0x2;
    pub const HW_COMPLETION: u32 = 0x4;
    pub const ZERO_COPY: u32 = 0x8;
}

/// The dmabuf formats and modifiers the Stage verified at start-up, in the shape of the
/// linux-dmabuf v4 feedback: only these are ever advertised, so an import that fails is the
/// exception (C7 point 4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DmabufFormats {
    /// `dev_t` of the device's render node (or primary node), 0 when unknown.
    pub main_device: u64,
    /// fourcc → modifiers.
    pub formats: BTreeMap<u32, Vec<u64>>,
}

/// Why a buffer could not be imported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    /// The format or modifier is not one the Stage verified.
    Unsupported { fourcc: u32, modifier: u64 },
    /// Planes, sizes or strides do not describe a buffer of this format.
    Malformed(String),
    /// The id is already a buffer.
    Duplicate,
    /// The device refused the import.
    Device(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Unsupported { fourcc, modifier } => write!(
                f,
                "unsupported format {fourcc:#010x} with modifier {modifier:#x}"
            ),
            ImportError::Malformed(s) => write!(f, "malformed buffer: {s}"),
            ImportError::Duplicate => f.write_str("buffer id already imported"),
            ImportError::Device(s) => write!(f, "device: {s}"),
        }
    }
}

impl std::error::Error for ImportError {}

/// A protocol front end (the Compositor) inside the Stage's loop.
pub trait StageExtension<H: Host> {
    /// File descriptors to add to the Stage's `epoll` set: when one is readable, `dispatch`
    /// runs. Asked once, when the loop starts; they must stay open while the Stage runs.
    fn sources(&self) -> Vec<BorrowedFd<'_>>;

    /// Handles programs' requests (step 4 of the loop). Calls the Stage's surface API.
    fn dispatch(&mut self, stage: &mut Stage<H>, now: Ns);

    /// The Stage produced surface events (a flip, a release, a presentation): send them to the
    /// programs and flush. Called after a turn of the loop that produced any.
    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[SurfaceEvent]);

    /// Input the Stage routed to program windows, in order (C12: keys after a focus hand-off,
    /// presses, wheels, focus changes): deliver it on the seat. Called after a turn that
    /// produced any.
    fn program_input(&mut self, stage: &mut Stage<H>, input: &[crate::stage::ProgramInput]) {
        let _ = (stage, input);
    }

    /// Capture frames the Stage filled or gave up on (`Stage::capture`): tell their clients.
    /// Called after a turn that produced any.
    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[CaptureEvent]) {
        let _ = (stage, events);
    }

    /// The user chose files by a gesture no component can fake (`Stage::take_file_gestures`
    /// holds them): mint off this thread and answer. Called after every turn of the loop (never
    /// at rest); take what is there, usually nothing.
    fn file_gestures(&mut self, stage: &mut Stage<H>) {
        let _ = stage;
    }
}

/// The extension of a Stage with no protocol front end ([`Stage::run`]): surface events go to
/// the shared status (`StageStatus::surface_events`), for tests and synthetic producers that
/// commit through `StageCtl::Surface`.
#[derive(Debug, Default)]
pub struct NoExtension;

impl<H: Host> StageExtension<H> for NoExtension {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        Vec::new()
    }

    fn dispatch(&mut self, _stage: &mut Stage<H>, _now: Ns) {}

    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[SurfaceEvent]) {
        if let Ok(mut out) = stage.status.surface_events.lock() {
            out.extend_from_slice(events);
        }
    }

    fn program_input(&mut self, stage: &mut Stage<H>, input: &[crate::stage::ProgramInput]) {
        if let Ok(mut out) = stage.status.program_input.lock() {
            out.extend_from_slice(input);
        }
    }

    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[CaptureEvent]) {
        if let Ok(mut out) = stage.status.capture_events.lock() {
            out.extend_from_slice(events);
        }
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn each_transform_maps_the_surface_corners_onto_the_buffer_as_weston_does() {
        let cases = [
            (BufferTransform::Normal, [0.25, 0.75], [0.25, 0.75]),
            (BufferTransform::R90, [0.25, 0.75], [0.75, 0.75]),
            (BufferTransform::R180, [0.25, 0.75], [0.75, 0.25]),
            (BufferTransform::R270, [0.25, 0.75], [0.25, 0.25]),
            (BufferTransform::Flipped, [0.25, 0.75], [0.75, 0.75]),
            (BufferTransform::Flipped90, [0.25, 0.75], [0.75, 0.25]),
            (BufferTransform::Flipped180, [0.25, 0.75], [0.25, 0.25]),
            (BufferTransform::Flipped270, [0.25, 0.75], [0.25, 0.75]),
        ];
        for (t, p, want) in cases {
            assert_eq!(t.apply(p), want, "{t:?}");
            assert_eq!(t.inverse().apply(t.apply(p)), p, "{t:?} undone");
        }
        for v in 0..8 {
            assert_eq!(BufferTransform::from_wl(v) as u32, v);
        }
    }

    #[test]
    fn a_crop_of_a_decoder_buffer_samples_only_its_rows() {
        let v = SurfaceView {
            source: Some([0.0, 0.0, 1920.0, 1080.0]),
            transform: BufferTransform::Normal,
        };
        let uv = v.uv_xf([1920, 1088], false);
        assert_eq!(uv, [1.0, 0.0, 0.0, 1080.0 / 1088.0, 0.0, 0.0]);
        assert_eq!(v.plane_source([1920, 1088]), Some([0, 0, 1920, 1080]));
        assert_eq!(v.unit_rect([1920, 1088], &[0, 1080, 1920, 8]), None);
        assert_eq!(
            v.unit_rect([1920, 1088], &[0, 540, 960, 600]),
            Some([0.0, 0.5, 0.5, 1.0])
        );
        assert_eq!(
            SurfaceView::default().uv_xf([64, 32], false),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
        );
        assert_eq!(
            SurfaceView::default().uv_xf([64, 32], true),
            [1.0, 0.0, 0.0, -1.0, 0.0, 1.0]
        );
    }

    #[test]
    fn a_rotated_buffer_maps_its_damage_back_onto_the_surface() {
        let v = SurfaceView {
            source: None,
            transform: BufferTransform::R90,
        };
        assert_eq!(
            v.unit_rect([100, 200], &[0, 0, 50, 100]),
            Some([0.5, 0.0, 1.0, 0.5])
        );
        assert_eq!(v.plane_source([100, 200]), None);
        let uv = v.uv_xf([100, 200], false);
        assert_eq!([uv[4], uv[5]], [0.0, 1.0]);
    }
}
