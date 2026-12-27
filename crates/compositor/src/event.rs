use std::os::fd::OwnedFd;

use crate::buffer::Buffer;
use crate::types::*;

#[derive(Clone, Debug)]
pub enum BufferUpdate {
    Unchanged,
    Removed,
    New(Buffer),
}

#[derive(Clone, Debug)]
pub struct SurfaceCommit {
    pub surface: SurfaceId,
    pub serial: CommitSerial,
    pub role: Option<Role>,
    pub buffer: BufferUpdate,
    pub buffer_size: [i32; 2],
    pub buffer_scale: i32,
    pub buffer_transform: Transform,
    pub viewport_src: Option<RectF>,
    pub viewport_dst: Option<[i32; 2]>,
    pub size: [i32; 2],
    pub offset: [i32; 2],
    pub damage_surface: Damage,
    pub damage_buffer: Damage,
    pub opaque: Option<Region>,
    pub opaque_changed: bool,
    pub input: Option<Region>,
    pub input_changed: bool,
    pub wants_frame: bool,
    pub frame_callbacks: u32,
    pub wants_feedback: bool,
    pub window_geometry: Option<Rect>,
    pub acked_configure: Option<ConfigureSerial>,
    pub min_size: [i32; 2],
    pub max_size: [i32; 2],
    pub cursor_hotspot: Option<[i32; 2]>,
    pub sync: Option<ExplicitSync>,
    pub release_unused: Vec<SyncPoint>,
    pub target_time: Option<std::time::Duration>,
    pub fifo_barrier: bool,
    pub fifo_wait: bool,
    pub presentation_hint: PresentationHint,
    pub content_type: ContentType,
}

impl SurfaceCommit {
    fn geometry(&self) -> crate::geom::ContentGeometry {
        crate::geom::ContentGeometry {
            buffer: self.buffer_size,
            scale: self.buffer_scale,
            transform: self.buffer_transform,
            src: self.viewport_src,
            dst: self.viewport_dst,
        }
    }

    pub fn buffer_source(&self) -> Option<[f64; 4]> {
        self.geometry().buffer_source()
    }

    pub fn cursor_buffer_hotspot(&self) -> Option<[i32; 2]> {
        self.cursor_hotspot
            .map(|p| self.geometry().cursor_hotspot(p))
    }

    pub fn buffer_damage_rects(&self) -> Vec<[i32; 4]> {
        match &self.damage_buffer {
            Damage::None => Vec::new(),
            Damage::Full => vec![[0, 0, self.buffer_size[0], self.buffer_size[1]]],
            Damage::Rects(r) => r.iter().map(|r| [r.x, r.y, r.w, r.h]).collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub surfaces: Vec<SurfaceCommit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub surface: SurfaceId,
    pub offset: [i32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSurface {
    pub surface: SurfaceId,
    pub offset: [i32; 2],
    pub size: [i32; 2],
}

#[derive(Clone, Debug)]
pub struct CaptureFrame {
    pub frame: CaptureFrameId,
    pub session: CaptureSessionId,
    pub source: CaptureSource,
    pub region: Option<Rect>,
    pub buffer: Buffer,
    pub buffer_damage: Vec<[i32; 4]>,
    pub paint_cursors: bool,
    pub immediate: bool,
}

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
    Commit(Commit),
    TreeChanged {
        root: SurfaceId,
        entries: Vec<TreeEntry>,
    },
    WindowTreeChanged {
        root: SurfaceId,
        entries: Vec<WindowSurface>,
    },
    BufferDestroyed {
        buffer: BufferId,
    },

    ToplevelCreated {
        surface: SurfaceId,
        client: ClientId,
    },
    ToplevelNeedsConfigure {
        surface: SurfaceId,
        title: Option<String>,
        app_id: Option<String>,
        parent: Option<SurfaceId>,
        min_size: [i32; 2],
        max_size: [i32; 2],
    },
    Mapped {
        surface: SurfaceId,
        role: Role,
    },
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
    DecorationChanged {
        surface: SurfaceId,
        mode: DecorationMode,
    },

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
    PopupGrabbed {
        surface: SurfaceId,
    },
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
    UsableAreaChanged {
        output: OutputId,
        area: Rect,
    },

    TabletToolCursorChanged {
        tool: TabletToolId,
        image: CursorImage,
    },

    ClientUnresponsive {
        client: ClientId,
    },
    ClientResponsive {
        client: ClientId,
    },
    WindowUnresponsive {
        window: SurfaceId,
    },
    WindowResponsive {
        window: SurfaceId,
    },

    XwaylandReady {
        display: u32,
    },
    XwaylandExited,

    CaptureSessionStarted {
        session: CaptureSessionId,
        source: CaptureSource,
        client: ClientId,
        paint_cursors: bool,
    },
    CaptureSessionEnded {
        session: CaptureSessionId,
    },
    CaptureRefused {
        source: CaptureSource,
        client: ClientId,
    },
    CaptureFrame(CaptureFrame),
    CaptureFrameCancelled {
        frame: CaptureFrameId,
    },

    AutomationSnapshot {
        request: AutomationRequest,
        revision: u64,
        cursor: u32,
    },
    AutomationInvoke {
        request: AutomationRequest,
        grants: Automation,
        body: String,
    },
    AutomationStatusChanged {
        status: AutomationStatus,
    },

    LockRequested,
    LockSurfaceCreated {
        surface: SurfaceId,
        output: OutputId,
    },
    Unlocked,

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
    NativeIme(ImeUpdate),
    NativeImeKey(KeyEvent),
    TextInputCaret {
        surface: SurfaceId,
        rect: Rect,
    },
    InputMethodPopupDestroyed {
        surface: SurfaceId,
    },

    SelectionChanged {
        kind: SelectionKind,
        mime_types: Option<Vec<String>>,
    },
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
    DragEnded {
        target: Option<SurfaceId>,
        validated: bool,
    },
    CanvasDrop {
        mime_types: Vec<String>,
        mime_type: String,
        action: DropAction,
    },
    CanvasDragTarget {
        surface: Option<SurfaceId>,
        mime_type: Option<String>,
        action: Option<DropAction>,
    },
    CanvasDragSend {
        mime_type: String,
        fd: OwnedFd,
    },
    CanvasDragFinished {
        action: Option<DropAction>,
    },
}
