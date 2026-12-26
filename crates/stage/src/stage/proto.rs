use crate::shell::placements::Pose;
use crate::surfaces::{Commit, DmabufDesc, DmabufFormats, ImportError, ShmDesc, TreeSurface};
use crate::time::Ns;
use lince_wire::{ImeEvent, Keysym, Mods};
use std::sync::mpsc;

pub use lince_wire::{
    AreaChange, ChunkPatch, DynCmd, DynEvent, EdgeSpec, FocusChange, FocusRequest, FreeMsg, ItemId,
    ItemUpdate, PropPatch, ShellRequest, Txn, UiEvent, WindowId,
};

#[derive(Debug)]
pub struct ScaleProbe {
    pub views: Vec<(u32, u64, u64, lince_wire::scale::ScaleView)>,
    pub atoms: Vec<(u32, u32, u64, u64)>,
    pub tile_uploads: Vec<(u64, usize)>,
    pub memory: (u64, u64, usize, u64),
}

#[derive(Clone, Debug, Default)]
pub struct ViewProbe {
    pub view: u32,
    pub output: usize,
    pub frames: u64,
    pub visible: Vec<(crate::shell::placements::Row, lince_wire::Lod)>,
    pub commands: Vec<crate::scene::types::DrawCmd>,
    pub prims: Vec<lince_wire::Prim>,
    pub centre: [f64; 2],
    pub zoom: f64,
    pub marks: crate::shell::MarksSrc,
}

#[derive(Debug)]
pub enum SurfaceCtl {
    ImportDmabuf {
        buffer: u64,
        desc: DmabufDesc,
        reply: Option<mpsc::Sender<Result<(), ImportError>>>,
    },
    ImportShm {
        buffer: u64,
        desc: ShmDesc,
        reply: Option<mpsc::Sender<Result<(), ImportError>>>,
    },
    DestroyBuffer {
        buffer: u64,
    },
    Commit {
        surface: u64,
        commit: Commit,
    },
    DestroySurface {
        surface: u64,
    },
    MapWindow {
        workspace: u8,
        pose: Pose,
        size: [f32; 2],
        tree: Vec<TreeSurface>,
        reply: mpsc::Sender<Option<u32>>,
    },
    SetWindowTree {
        window: u32,
        size: [f32; 2],
        tree: Vec<TreeSurface>,
    },
    UnmapWindow {
        window: u32,
    },
    Formats {
        reply: mpsc::Sender<DmabufFormats>,
    },
    Probe {
        surface: u64,
        reply: mpsc::Sender<Option<crate::stage::SurfaceProbe>>,
    },
    StreamProbe {
        slot: u32,
        reply: mpsc::Sender<Option<crate::stage::media::StreamProbe>>,
    },
    StreamsLost,
    ImportCaptureDmabuf {
        buffer: u64,
        desc: DmabufDesc,
        reply: Option<mpsc::Sender<Result<(), ImportError>>>,
    },
    Capture {
        frame: u64,
        session: u64,
        target: crate::surfaces::CaptureTarget,
        dst: crate::surfaces::CaptureDst,
        damage: Vec<[i32; 4]>,
        immediate: bool,
    },
    CancelCapture {
        frame: u64,
    },
    #[cfg(target_os = "linux")]
    CommitExplicit {
        surface: u64,
        commit: Commit,
        sync: Option<crate::surfaces::ExplicitSync>,
        release_unused: Vec<crate::surfaces::SyncPoint>,
    },
    AllowWindowCapture {
        window: u32,
        allowed: bool,
    },
    OpaqueRegion {
        surface: u64,
        rects: Vec<[i32; 4]>,
    },
    ScanoutTranche {
        output: usize,
        reply: std::sync::mpsc::Sender<Option<crate::host::ScanoutTranche>>,
    },
}

#[derive(Debug)]
pub enum GuestCtl {
    Media {
        window: WindowId,
        grant: Option<(crate::stage::guests::GuestFeed, u32, Ns)>,
        reply: Option<mpsc::Sender<Result<u32, crate::stage::guests::GuestError>>>,
    },
    Input {
        window: WindowId,
        guest: std::sync::Arc<str>,
        granted: bool,
        reply: Option<mpsc::Sender<Result<(), crate::stage::guests::GuestError>>>,
    },
    Event {
        window: WindowId,
        guest: std::sync::Arc<str>,
        ev: crate::stage::guests::GuestEvent,
        reply: Option<mpsc::Sender<Result<(), crate::stage::guests::GuestRefusal>>>,
    },
    Withdraw {
        why: crate::stage::guests::Withdrawal,
    },
    Probe {
        reply: mpsc::Sender<(
            Vec<crate::stage::guests::GuestShare>,
            crate::stage::guests::GuestCounts,
        )>,
    },
}

#[cfg(feature = "measure")]
#[derive(Debug)]
pub struct FrameEvidence {
    pub period_ns: Ns,
    pub frames: Vec<crate::measure::FrameRec>,
    pub composed: u64,
    pub traces: crate::input::latency::Traced,
    pub continuous: bool,
}

#[derive(Debug)]
pub enum StageCtl {
    Key {
        code: u32,
        t_dev: Ns,
    },
    KeyEvent {
        keysym: Keysym,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        t_dev: Ns,
    },
    RawKey {
        code: u32,
        pressed: bool,
        t_dev: Ns,
    },
    Keymap {
        text: String,
    },
    Repeat {
        rate_hz: u32,
        delay_ms: u32,
    },
    HostModifiers {
        masks: [u32; 4],
    },
    KeyboardLeft,
    Touch {
        output: u8,
        id: u32,
        phase: crate::stage::input::TouchPhase,
        pos: [f64; 2],
    },
    TouchFrame,
    Constraint {
        window: WindowId,
        constraint: Option<crate::stage::input::PointerConstraint>,
    },
    ProgramCursor {
        window: WindowId,
        cursor: crate::stage::input::ProgramCursor,
    },
    Files(crate::shell::files::FilesCtl),
    Workspaces(crate::shell::workspaces::WorkspacesCtl),
    Camera3d(crate::input::camera3d::Camera3dCtl),
    World(crate::stage::spatial::WorldCtl),
    ProgramDrag {
        on: bool,
    },
    CanvasDragTarget {
        action: Option<lince_wire::DropAction>,
    },
    CanvasDragFinished {
        action: Option<lince_wire::DropAction>,
    },
    Ime {
        ev: ImeEvent,
        t_dev: Ns,
    },
    Resize {
        item: ItemId,
        size: [f32; 2],
    },
    Surface(SurfaceCtl),
    Guest(GuestCtl),
    Pointer {
        output: u8,
        pos: [f64; 2],
        kind: crate::stage::PointerCtl,
    },
    Modifiers {
        mods: Mods,
    },
    EditMode {
        on: bool,
    },
    Usable {
        output: u8,
        rect: Option<[f32; 4]>,
    },
    Host(crate::host::HostEvent),
    Outputs {
        reply: mpsc::Sender<Vec<crate::host::OutputDesc>>,
    },
    Cursor {
        output: u8,
        reply: mpsc::Sender<crate::host::CursorUpdate>,
    },
    #[cfg(feature = "measure")]
    Latency {
        reply: mpsc::Sender<crate::input::latency::Traced>,
    },
    #[cfg(feature = "measure")]
    FrameEvidence {
        reply: mpsc::Sender<Option<FrameEvidence>>,
    },
    FocusFollow {
        item: ItemId,
    },
    HitProbe {
        item: ItemId,
        reply: mpsc::Sender<crate::stage::HitProbe>,
    },
    DisplayedControl {
        output: u8,
        pos: [f64; 2],
        reply: mpsc::Sender<Option<(ItemId, lince_wire::NodeRef, u32)>>,
    },
    ItemBox {
        item: ItemId,
        reply: mpsc::Sender<Option<([f64; 2], [f32; 2])>>,
    },
    Focus {
        item: ItemId,
    },
    Camera {
        view: u32,
        centre: [f64; 2],
        zoom: f64,
    },
    Sweep {
        view: u32,
        x0: f64,
        x1: f64,
        speed: f64,
    },
    SweepStop {
        view: u32,
    },
    Dynamics {
        awake: bool,
    },
    Redraw {
        output: u8,
    },
    Move {
        item: ItemId,
        x: f64,
        y: f64,
    },
    Snapshot {
        output: u8,
    },
    ProbeScale {
        reply: mpsc::Sender<ScaleProbe>,
    },
    Probe {
        view: u32,
        reply: std::sync::mpsc::Sender<ViewProbe>,
    },
    StepClock {
        ns: Ns,
        reply: mpsc::Sender<()>,
    },
    Stop,
}
