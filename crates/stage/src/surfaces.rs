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
        f.debug_struct("ShmDesc").field("width", &self.width).field("height", &self.height).field("stride", &self.stride).field("fourcc", &self.fourcc).finish_non_exhaustive()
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
    /// `wl_callback.done`: a frame that shows the surface flipped (or, for a hidden surface,
    /// the program may draw again).
    FrameDone { surface: u64, time_ms: u32 },
    /// `wp_presentation_feedback.presented` for commits up to `through`.
    Presented { surface: u64, through: u64, output: usize, time_ns: Ns, refresh_ns: u64, variable_refresh: bool, seq: u64, flags: u32 },
    /// `wp_presentation_feedback.discarded`: the commit was replaced before it was shown.
    Discarded { surface: u64, through: u64 },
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
    Output { output: usize, region: Option<[i32; 4]> },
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
    Shm { width: u32, height: u32, stride: u32, fourcc: u32, write: ShmWrite },
}

impl std::fmt::Debug for CaptureDst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureDst::Dmabuf { buffer } => f.debug_struct("Dmabuf").field("buffer", buffer).finish(),
            CaptureDst::Shm { width, height, stride, fourcc, .. } => f.debug_struct("Shm").field("width", width).field("height", height).field("stride", stride).field("fourcc", fourcc).finish_non_exhaustive(),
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
    Done { frame: u64, damage: Vec<[i32; 4]>, time_ns: Ns, transform: u32 },
    Failed { frame: u64, reason: CaptureFailure },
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
            ImportError::Unsupported { fourcc, modifier } => write!(f, "unsupported format {fourcc:#010x} with modifier {modifier:#x}"),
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
