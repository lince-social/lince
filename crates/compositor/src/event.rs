//! What the compositor tells its caller. Collected during [`crate::Compositor::dispatch`] and the
//! calls that cause protocol traffic; taken with [`crate::Compositor::take_events`].

use std::os::fd::OwnedFd;

use crate::buffer::Buffer;
use crate::types::*;

/// What a commit did to the surface's buffer.
#[derive(Clone, Debug)]
pub enum BufferUpdate {
    /// No buffer was attached: the previous one stays.
    Unchanged,
    /// A null buffer was attached: the surface shows nothing (a window unmaps).
    Removed,
    /// A new buffer, holding one hold for the caller to give back with
    /// [`crate::Compositor::release_buffer`].
    New(Buffer),
}

/// One surface's state as it became current.
#[derive(Clone, Debug)]
pub struct SurfaceCommit {
    pub surface: SurfaceId,
    pub serial: CommitSerial,
    pub role: Option<Role>,
    pub buffer: BufferUpdate,
    /// Size of the current buffer in pixels; `[0, 0]` without a buffer.
    pub buffer_size: [i32; 2],
    pub buffer_scale: i32,
    pub buffer_transform: Transform,
    pub viewport_src: Option<RectF>,
    pub viewport_dst: Option<[i32; 2]>,
    /// Size in surface-local logical units, after scale, transform and viewport; `[0, 0]` without a
    /// buffer.
    pub size: [i32; 2],
    /// `wl_surface.offset` of this commit (the new content's origin relative to the old one).
    pub offset: [i32; 2],
    /// Changed area in surface-local logical units.
    pub damage_surface: Damage,
    /// Changed area in buffer pixels (what a shared-memory copy needs).
    pub damage_buffer: Damage,
    /// Area guaranteed opaque; `None` means none of it.
    pub opaque: Option<Region>,
    /// The opaque region differs from the previous commit's (give it to the Stage then, as
    /// [`Region::rects`]).
    pub opaque_changed: bool,
    /// Area that takes input; `None` means all of it.
    pub input: Option<Region>,
    /// This commit asked for a frame callback.
    pub wants_frame: bool,
    /// Frame callbacks waiting on this surface after this commit (this one's and older ones').
    pub frame_callbacks: u32,
    /// Presentation feedback was asked for this content update.
    pub wants_feedback: bool,
    /// xdg surfaces: the window geometry (the visible frame without client-side shadows), in
    /// surface-local units.
    pub window_geometry: Option<Rect>,
    /// xdg, layer and lock surfaces: the configure this content answers.
    pub acked_configure: Option<ConfigureSerial>,
    /// Toplevels: minimum and maximum size (0 = unconstrained).
    pub min_size: [i32; 2],
    pub max_size: [i32; 2],
    /// Cursor surfaces: the hotspot.
    pub cursor_hotspot: Option<[i32; 2]>,
    /// Explicit synchronization of this commit's new buffer (`linux-drm-syncobj-v1`).
    pub sync: Option<ExplicitSync>,
    /// Release points of earlier commits whose buffers were replaced before they ever applied
    /// (a synchronised subsurface committed twice): signal them now.
    pub release_unused: Vec<SyncPoint>,
    /// Do not show this content before this time (`commit-timing-v1`, CLOCK_MONOTONIC).
    pub target_time: Option<std::time::Duration>,
    /// `fifo-v1`: this content sets a barrier, cleared when it is presented (or, while the surface
    /// is not visible, at a refresh); and it may not be latched before the barrier set by earlier
    /// content is cleared. Together they make one frame per refresh, in order.
    pub fifo_barrier: bool,
    pub fifo_wait: bool,
    /// `wp_tearing_control_v1`: whether this content may be shown with tearing.
    pub presentation_hint: PresentationHint,
    /// `wp_content_type_v1`: what the content is (video, game, photo), as the program says.
    pub content_type: ContentType,
}

impl SurfaceCommit {
    /// The part of the buffer this surface shows, `[x, y, width, height]` in buffer pixels, as
    /// the client drew it (before [`SurfaceCommit::buffer_transform`] is undone); `None` for the
    /// whole buffer. A viewport source crops it (a video decoder's padding rows, a player's
    /// crop); the Stage samples exactly this rectangle, stretched to [`SurfaceCommit::size`].
    pub fn buffer_source(&self) -> Option<[f64; 4]> {
        crate::geom::ContentGeometry {
            buffer: self.buffer_size,
            scale: self.buffer_scale,
            transform: self.buffer_transform,
            src: self.viewport_src,
            dst: self.viewport_dst,
        }
        .buffer_source()
    }

    /// Damage in buffer pixels as `[x, y, width, height]` rectangles; a full damage is the whole
    /// buffer, no buffer gives none.
    pub fn buffer_damage_rects(&self) -> Vec<[i32; 4]> {
        match &self.damage_buffer {
            Damage::None => Vec::new(),
            Damage::Full => vec![[0, 0, self.buffer_size[0], self.buffer_size[1]]],
            Damage::Rects(r) => r.iter().map(|r| [r.x, r.y, r.w, r.h]).collect(),
        }
    }
}

/// Surfaces whose state became current together: synchronised subsurfaces first, the surface
/// the client committed last. Apply the group as one update.
#[derive(Clone, Debug)]
pub struct Commit {
    pub surfaces: Vec<SurfaceCommit>,
}

/// One surface of a flattened surface tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub surface: SurfaceId,
    /// Origin of this surface relative to the root surface's origin, logical units.
    pub offset: [i32; 2],
}

/// One surface of a whole window (see [`Event::WindowTreeChanged`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSurface {
    pub surface: SurfaceId,
    /// Origin relative to the window's root surface origin, logical units.
    pub offset: [i32; 2],
    /// Size in logical units.
    pub size: [i32; 2],
}

/// A frame for the Stage to fill ([`Event::CaptureFrame`]).
#[derive(Clone, Debug)]
pub struct CaptureFrame {
    pub frame: CaptureFrameId,
    pub session: CaptureSessionId,
    pub source: CaptureSource,
    /// Part of the output to show, in the output's logical coordinates (`wlr-screencopy`).
    pub region: Option<Rect>,
    /// The client's buffer, described as for commits; `first` means not seen before (import it).
    /// No `wl_buffer.release` follows; a destroyed buffer gives [`Event::BufferDestroyed`].
    pub buffer: Buffer,
    /// Pixels the client needs rewritten at least, in buffer coordinates.
    pub buffer_damage: Vec<[i32; 4]>,
    /// Draw the cursor into the picture.
    pub paint_cursors: bool,
    /// Fill it now; otherwise at the source's next change (the protocols let capture wait).
    pub immediate: bool,
}

/// Everything the compositor reports.
#[derive(Debug)]
pub enum Event {
    ClientConnected {
        client: ClientId,
    },
    ClientDisconnected {
        client: ClientId,
    },

    SurfaceCreated {
        surface: SurfaceId,
        client: ClientId,
    },
    SurfaceDestroyed {
        surface: SurfaceId,
    },
    /// A content update (see [`Commit`]).
    Commit(Commit),
    /// The subsurface tree of `root` changed: every surface of it in paint order, bottom to top,
    /// the root included. Popups are separate roots.
    TreeChanged {
        root: SurfaceId,
        entries: Vec<TreeEntry>,
    },
    /// Every visible surface of a window (toplevel, bar or lock surface) — its subsurface tree,
    /// then its popups with theirs — in paint order, with offsets from the root surface's origin
    /// and sizes. Sent whenever any of it changes; what the Stage's window tree needs.
    WindowTreeChanged {
        root: SurfaceId,
        entries: Vec<WindowSurface>,
    },
    /// The client destroyed a buffer; drop its import once no frame reads it.
    BufferDestroyed {
        buffer: BufferId,
    },

    ToplevelCreated {
        surface: SurfaceId,
        client: ClientId,
    },
    /// The window's initial commit (or its first after an unmap): it waits for a configure.
    /// Answer with [`crate::Compositor::configure_toplevel`].
    ToplevelNeedsConfigure {
        surface: SurfaceId,
        title: Option<String>,
        app_id: Option<String>,
        parent: Option<SurfaceId>,
        min_size: [i32; 2],
        max_size: [i32; 2],
    },
    /// The window committed its first buffer after a configure: it is shown.
    Mapped {
        surface: SurfaceId,
        role: Role,
    },
    /// The window attached a null buffer, or its role object was destroyed.
    Unmapped {
        surface: SurfaceId,
        role: Role,
    },
    ToplevelDestroyed {
        surface: SurfaceId,
    },
    TitleChanged {
        surface: SurfaceId,
        title: String,
    },
    AppIdChanged {
        surface: SurfaceId,
        app_id: String,
    },
    ParentChanged {
        surface: SurfaceId,
        parent: Option<SurfaceId>,
    },
    /// An interactive move answering a press the window received.
    MoveRequested {
        surface: SurfaceId,
        source: InputSource,
    },
    ResizeRequested {
        surface: SurfaceId,
        edges: Edges,
        source: InputSource,
    },
    MaximizeRequested {
        surface: SurfaceId,
        maximized: bool,
    },
    FullscreenRequested {
        surface: SurfaceId,
        fullscreen: bool,
        output: Option<OutputId>,
    },
    MinimizeRequested {
        surface: SurfaceId,
    },
    WindowMenuRequested {
        surface: SurfaceId,
        at: [i32; 2],
    },
    /// The decoration mode told to the window changed.
    DecorationChanged {
        surface: SurfaceId,
        mode: DecorationMode,
    },

    /// A popup was placed. `geometry` is relative to the parent's window geometry; the root is
    /// the toplevel or layer surface at the top of the popup chain.
    PopupCreated {
        surface: SurfaceId,
        parent: SurfaceId,
        root: SurfaceId,
        geometry: Rect,
        positioner: Positioner,
    },
    PopupRepositioned {
        surface: SurfaceId,
        geometry: Rect,
    },
    /// The popup took an explicit grab: it has the keyboard until dismissed.
    PopupGrabbed {
        surface: SurfaceId,
    },
    /// The compositor dismissed the popup (a press outside its program, or a focus change).
    PopupDismissed {
        surface: SurfaceId,
    },
    PopupDestroyed {
        surface: SurfaceId,
    },

    LayerCreated {
        surface: SurfaceId,
        output: OutputId,
        layer: Layer,
        namespace: String,
    },
    /// Where a layer surface goes, in output-local logical coordinates.
    LayerPlaced {
        surface: SurfaceId,
        output: OutputId,
        layer: Layer,
        rect: Rect,
        keyboard: KeyboardInteractivity,
        exclusive_zone: i32,
    },
    LayerDestroyed {
        surface: SurfaceId,
    },
    /// The output's area left after exclusive zones: what tiling and camera-follow may use.
    UsableAreaChanged {
        output: OutputId,
        area: Rect,
    },

    /// A program set the cursor of one tablet tool (each tool has its own cursor, R13).
    TabletToolCursorChanged {
        tool: TabletToolId,
        image: CursorImage,
    },

    /// A program did not answer a ping in time ([`crate::Compositor::check_pings`]): show it
    /// as not responding, and offer to end it ([`crate::Compositor::kill_client`]).
    ClientUnresponsive {
        client: ClientId,
    },
    /// A program reported unresponsive answered after all.
    ClientResponsive {
        client: ClientId,
    },
    /// An X11 window's program did not answer a ping (`_NET_WM_PING`) in time. X11 programs share
    /// Xwayland's client, so the window is named; end the program with the pid from
    /// [`crate::Compositor::x11_pid`].
    WindowUnresponsive {
        window: SurfaceId,
    },
    /// An X11 window reported unresponsive answered after all.
    WindowResponsive {
        window: SurfaceId,
    },

    /// Xwayland is running: X11 programs can be started with `DISPLAY=:{display}`. Their windows
    /// arrive as toplevels and popups like any other.
    XwaylandReady {
        display: u32,
    },
    /// Xwayland failed to start, or exited.
    XwaylandExited,

    /// A program started capturing: show that the screen or a window is being shared.
    CaptureSessionStarted {
        session: CaptureSessionId,
        source: CaptureSource,
        client: ClientId,
        paint_cursors: bool,
    },
    /// The session ended: the program stopped, the source went away, capture was forbidden, or
    /// the session is locking.
    CaptureSessionEnded {
        session: CaptureSessionId,
    },
    /// A program asked to capture a window not allowed, or anything while locked. Nothing was
    /// captured; the shell may ask the person.
    CaptureRefused {
        source: CaptureSource,
        client: ClientId,
    },
    /// Fill this frame, then call [`crate::Compositor::capture_done`] or
    /// [`crate::Compositor::capture_failed`]. An output leaves out what is not allowed.
    CaptureFrame(CaptureFrame),
    /// A frame given earlier is no longer wanted: drop it without answering.
    CaptureFrameCancelled {
        frame: CaptureFrameId,
    },

    /// A helper asks for a page of the desktop's state: `revision` 0 starts anew, else the one a
    /// page before gave; `cursor` is where that page ended. Answer with
    /// [`crate::Compositor::automation_reply`].
    AutomationSnapshot {
        request: AutomationRequest,
        revision: u64,
        cursor: u32,
    },
    /// A helper invokes a command: `body` is the invocation's JSON (at most 16 KiB, not yet
    /// parsed), `grants` what its connection may do. The session is not locked, and no program's
    /// popup or input method holds the keyboard. Answer with
    /// [`crate::Compositor::automation_reply`] in this turn: a request unanswered for 10 s is
    /// cancelled.
    AutomationInvoke {
        request: AutomationRequest,
        grants: Automation,
        body: String,
    },
    /// Helpers connected or left, or requests wait: what the session's owner is shown.
    AutomationStatusChanged {
        status: AutomationStatus,
    },

    /// A locker asks to lock. Show lock surfaces (or black) on every presentable output, then
    /// call [`crate::Compositor::confirm_lock`] (`01b` R2).
    LockRequested,
    LockSurfaceCreated {
        surface: SurfaceId,
        output: OutputId,
    },
    /// The locker unlocked.
    Unlocked,

    /// The program with the pointer set its cursor: `surface` is the surface that had the pointer
    /// then (`None` when none did). The image holds while the pointer stays on that program; a
    /// program sets it again after each `wl_pointer.enter`.
    CursorChanged {
        image: CursorImage,
        surface: Option<SurfaceId>,
    },
    PointerConstraintChanged {
        surface: SurfaceId,
        kind: PointerConstraintKind,
        active: bool,
    },
    PointerConstraintRemoved {
        surface: SurfaceId,
    },
    /// A program asks for a window to be focused. `token_valid` says whether the token answers a
    /// recent input event of a focused program (or was made by the caller).
    ActivationRequested {
        surface: SurfaceId,
        token_valid: bool,
        app_id: Option<String>,
    },
    IdleInhibitChanged {
        surface: SurfaceId,
        inhibit: bool,
    },
    ShortcutsInhibitChanged {
        surface: SurfaceId,
        inhibit: bool,
    },
    InputMethodPopupCreated {
        surface: SurfaceId,
        parent: Option<SurfaceId>,
    },
    /// The input method's update for the native field (see [`ImeUpdate`]).
    NativeIme(ImeUpdate),
    /// A key the input method passed back while a native field had it; deliver it to the field
    /// like a key that bypasses the input method.
    NativeImeKey(KeyEvent),
    /// A program's text field moved its caret (surface-local): the magnifier may follow (R12).
    TextInputCaret {
        surface: SurfaceId,
        rect: Rect,
    },
    InputMethodPopupDestroyed {
        surface: SurfaceId,
    },

    /// A program set a selection (`None`: cleared). The compositor's own selection, set with
    /// [`crate::Compositor::set_selection`], is not reported.
    SelectionChanged {
        kind: SelectionKind,
        mime_types: Option<Vec<String>>,
    },
    /// A program wants the compositor's own selection: write the data for `mime_type` into `fd`
    /// on a worker, then close it.
    SelectionRequested {
        kind: SelectionKind,
        mime_type: String,
        fd: OwnedFd,
    },
    DragStarted {
        mime_types: Vec<String>,
        icon: Option<SurfaceId>,
        origin: Option<SurfaceId>,
    },
    /// The drag ended over `target` (a program surface) or over nothing a program owns.
    DragEnded {
        target: Option<SurfaceId>,
        validated: bool,
    },
    /// A drag was released over the native canvas, which accepted it
    /// ([`crate::Compositor::set_canvas_drop`]); `DragEnded { target: None, validated: true }`
    /// comes with it. Read the data with [`crate::Compositor::read_canvas_drop`] (a worker reads
    /// the pipe, size-capped), then call [`crate::Compositor::finish_canvas_drop`] (`05d` §11).
    CanvasDrop {
        mime_types: Vec<String>,
        mime_type: String,
        action: DropAction,
    },
    /// During a drag of native content ([`crate::Compositor::start_canvas_drag`]): what the
    /// program under the pointer would take if dropped there — a type and an action, or nothing
    /// yet — for the Stage's feedback. `surface: None` is the canvas again.
    CanvasDragTarget {
        surface: Option<SurfaceId>,
        mime_type: Option<String>,
        action: Option<DropAction>,
    },
    /// The program native content was dropped on asks for it as `mime_type` (more than one type
    /// may be asked): a worker writes the data to `fd`, then closes it (`05d` §11).
    CanvasDragSend {
        mime_type: String,
        fd: OwnedFd,
    },
    /// That program has the data: `Some(action)` it took it (a move lets the Stage remove the
    /// original), `None` it gave up.
    CanvasDragFinished {
        action: Option<DropAction>,
    },
}
