//! Messages between the Stage and the other threads (design: `02b` §4.1 `Txn`, `02e` §10.1
//! `UiEvent`, `04c` C2.3, C10).
//!
//! No serialisation: plain values through wait-free rings. A transaction is applied whole,
//! between two frames; an item is never shown with chunks from one layout and tables from
//! another. Everything that crosses to Content or Dynamics is defined in `lince-wire`; what
//! remains here is the proof driver's control of the Stage.

use crate::shell::placements::Pose;
use crate::surfaces::{Commit, DmabufDesc, DmabufFormats, ImportError, ShmDesc, TreeSurface};
use crate::time::Ns;
use lince_wire::{ImeEvent, Keysym, Mods};
use std::sync::mpsc;

/// The messages between the Stage, Content and Dynamics are the contract of `lince-wire`.
pub use lince_wire::{
    AreaChange, ChunkPatch, DynCmd, DynEvent, EdgeSpec, FocusChange, FocusRequest, FreeMsg, ItemId,
    ItemUpdate, PropPatch, ShellRequest, Txn, UiEvent, WindowId,
};

/// A single observation between frames. ScaleView clones share their geometry.
#[derive(Debug)]
pub struct ScaleProbe {
    /// Slot, submission serial, frame count, submitted camera and geometry.
    pub views: Vec<(u32, u64, u64, lince_wire::scale::ScaleView)>,
    /// Slot, positioned atoms, indexed references and allocated buffer bytes.
    pub atoms: Vec<(u32, u32, u64, u64)>,
    /// Recent frame serials and the packed tile bytes actually submitted.
    pub tile_uploads: Vec<(u64, usize)>,
    /// Allocation count, shared World bytes, camera count and target bytes.
    pub memory: (u64, u64, usize, u64),
}

/// What a view draws, as the Stage holds it: for tests on any host (DECISIONS.md D-60).
#[derive(Clone, Debug, Default)]
pub struct ViewProbe {
    pub view: u32,
    pub output: usize,
    /// Frames composed on the view's output so far.
    pub frames: u64,
    /// The view's visible rows, bottom to top, with their level of detail.
    pub visible: Vec<(crate::shell::placements::Row, lince_wire::Lod)>,
    /// The draw list.
    pub commands: Vec<crate::scene::types::DrawCmd>,
    /// Every prim the list draws, in draw order, read back from the arena.
    pub prims: Vec<lince_wire::Prim>,
    pub centre: [f64; 2],
    pub zoom: f64,
    /// What the marks stream of the view's workspace shows (DS-49): the outlined rows and the
    /// live rectangle.
    pub marks: crate::shell::MarksSrc,
}

/// Driver → Stage: the surface API of [`crate::surfaces`], for tests and synthetic producers
/// (the Compositor calls the same `Stage` methods from its extension). Replies, where there
/// are any, come back on the channel given.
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
    /// Maps a window; the reply is its id.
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
    /// What the Stage holds for a surface.
    Probe {
        surface: u64,
        reply: mpsc::Sender<Option<crate::stage::SurfaceProbe>>,
    },
    /// What the Stage holds for the media stream of image slot `slot` (`Stage::stream_probe`).
    StreamProbe {
        slot: u32,
        reply: mpsc::Sender<Option<crate::stage::media::StreamProbe>>,
    },
    /// The device was lost, as a frame's copy would report it: every media stream ends.
    StreamsLost,
    /// `Stage::import_capture_dmabuf`.
    ImportCaptureDmabuf {
        buffer: u64,
        desc: DmabufDesc,
        reply: Option<mpsc::Sender<Result<(), ImportError>>>,
    },
    /// `Stage::capture`.
    Capture {
        frame: u64,
        session: u64,
        target: crate::surfaces::CaptureTarget,
        dst: crate::surfaces::CaptureDst,
        damage: Vec<[i32; 4]>,
        immediate: bool,
    },
    /// `Stage::cancel_capture`.
    CancelCapture {
        frame: u64,
    },
    /// `Stage::commit_explicit`.
    CommitExplicit {
        surface: u64,
        commit: Commit,
        sync: Option<crate::surfaces::ExplicitSync>,
        release_unused: Vec<crate::surfaces::SyncPoint>,
    },
    /// `Stage::set_window_capture_allowed`.
    AllowWindowCapture {
        window: u32,
        allowed: bool,
    },
    /// `Stage::set_opaque_region`.
    OpaqueRegion {
        surface: u64,
        rects: Vec<[i32; 4]>,
    },
    /// What output `output`'s primary plane scans out (`Host::scanout_tranche`), for a program
    /// told it covers that output (`SurfaceEvent::Scanout`); `None` without display planes.
    ScanoutTranche {
        output: usize,
        reply: std::sync::mpsc::Sender<Option<crate::host::ScanoutTranche>>,
    },
}

/// Remote call guests' grants through the control ring: what the glue calls on the Stage
/// directly (`Stage::grant_guest_media` and the rest), for tests and other drivers.
#[derive(Debug)]
pub enum GuestCtl {
    /// `Stage::grant_guest_media` (`Some`: the feed, the rate asked for, the lifetime) or
    /// `Stage::revoke_guest_media` (`None`); the reply has the admitted rate (0 for a revoke).
    Media {
        window: WindowId,
        grant: Option<(crate::stage::guests::GuestFeed, u32, Ns)>,
        reply: Option<mpsc::Sender<Result<u32, crate::stage::guests::GuestError>>>,
    },
    /// `Stage::grant_guest_input` or `Stage::revoke_guest_input`.
    Input {
        window: WindowId,
        guest: std::sync::Arc<str>,
        granted: bool,
        reply: Option<mpsc::Sender<Result<(), crate::stage::guests::GuestError>>>,
    },
    /// `Stage::guest_input`.
    Event {
        window: WindowId,
        guest: std::sync::Arc<str>,
        ev: crate::stage::guests::GuestEvent,
        reply: Option<mpsc::Sender<Result<(), crate::stage::guests::GuestRefusal>>>,
    },
    /// `Stage::withdraw_guest_grants`.
    Withdraw {
        why: crate::stage::guests::Withdrawal,
    },
    /// What the Stage holds: `Stage::guest_shares` and `Stage::guest_counts`.
    Probe {
        reply: mpsc::Sender<(
            Vec<crate::stage::guests::GuestShare>,
            crate::stage::guests::GuestCounts,
        )>,
    },
}

/// A single observation after a measured workload, from the primary output.
/// Read the existing measurement rings together so they refer to the same frame.
#[cfg(feature = "measure")]
#[derive(Debug)]
pub struct FrameEvidence {
    pub period_ns: Ns,
    pub frames: Vec<crate::measure::FrameRec>,
    pub composed: u64,
    pub traces: crate::input::latency::Traced,
    pub continuous: bool,
}

/// Driver → Stage: what the proof's scenarios and tests do to the Stage. Stands in for device
/// input and shell commands.
#[derive(Debug)]
pub enum StageCtl {
    /// A key press from a device, with its device timestamp. The key's text is the character
    /// `code` names (the proof's driver types characters).
    Key {
        code: u32,
        t_dev: Ns,
    },
    /// A key as the keymap and compose state resolved it (C12.2): to the focused item, in the
    /// ordered stream.
    KeyEvent {
        keysym: Keysym,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        t_dev: Ns,
    },
    /// A key by its evdev code, through the Stage's xkb state (N3) as a host's keys go:
    /// keysym, text, compose and masks come from the keymap.
    RawKey {
        code: u32,
        pressed: bool,
        t_dev: Ns,
    },
    /// The keymap of the Stage's xkb state, as XKB text (v1).
    Keymap {
        text: String,
    },
    /// Key repeat for native content: rate (0 turns it off) and delay.
    Repeat {
        rate_hz: u32,
        delay_ms: u32,
    },
    /// A host's modifier state `[depressed, latched, locked, group]`, as a nested host's
    /// parent compositor reports it.
    HostModifiers {
        masks: [u32; 4],
    },
    /// The host lost the keyboard: held keys are released.
    KeyboardLeft,
    /// A touch point on output `output` at device point `pos`.
    Touch {
        output: u8,
        id: u32,
        phase: crate::stage::input::TouchPhase,
        pos: [f64; 2],
    },
    /// The end of a set of touch events.
    TouchFrame,
    /// A program's pointer constraint became active (`Some`) or ended.
    Constraint {
        window: WindowId,
        constraint: Option<crate::stage::input::PointerConstraint>,
    },
    /// What a program asked its pointer to show (`Stage::set_program_cursor`).
    ProgramCursor {
        window: WindowId,
        cursor: crate::stage::input::ProgramCursor,
    },
    /// The Program's part of the file picker (`shell::files`), played by a test.
    Files(crate::shell::files::FilesCtl),
    /// The Program's part of switching workspaces (`shell::workspaces`), played by a test.
    Workspaces(crate::shell::workspaces::WorkspacesCtl),
    /// The 3D camera's input, as its controller takes it (`input::camera3d`, DS-68).
    Camera3d(crate::input::camera3d::Camera3dCtl),
    /// A spatial workspace's World from its saved records (`stage::spatial::WorldCtl`, DW-9).
    World(crate::stage::spatial::WorldCtl),
    /// A program's drag started or ended (`Stage::set_program_drag`).
    ProgramDrag {
        on: bool,
    },
    /// The program under a drag of native content would take it so (`Stage::canvas_drag_target`),
    /// as the glue reports the Compositor's `CanvasDragTarget`.
    CanvasDragTarget {
        action: Option<lince_wire::DropAction>,
    },
    /// The program a drag of native content was released over finished with it
    /// (`Stage::canvas_drag_finished`), as the glue reports `CanvasDragFinished`.
    CanvasDragFinished {
        action: Option<lince_wire::DropAction>,
    },
    /// An input-method event for the focused native field.
    Ime {
        ev: ImeEvent,
        t_dev: Ns,
    },
    /// An item's box changes size (a resize handle, an arrangement): a new size serial and a
    /// `UiEvent::Configure`. Until content for the new serial arrives, the old chunks stay.
    Resize {
        item: ItemId,
        size: [f32; 2],
    },
    /// The surface API.
    Surface(SurfaceCtl),
    /// Remote call guests' grants on program windows (`stage::guests`, stage 026).
    Guest(GuestCtl),
    /// The pointer on output `output` at device point `pos` (C12: hit testing, presses by mode,
    /// the wheel). Content's real-Stage tests drive input with it.
    Pointer {
        output: u8,
        pos: [f64; 2],
        kind: crate::stage::PointerCtl,
    },
    /// The modifier state from the keymap.
    Modifiers {
        mods: Mods,
    },
    /// Edit mode on or off (pointer gestures, `05d` §3).
    EditMode {
        on: bool,
    },
    /// The usable rectangle of an output, logical px (`Stage::set_usable`); `None`: all of it.
    Usable {
        output: u8,
        rect: Option<[f32; 4]>,
    },
    /// A host event, as if the host had reported it (tests of the session's events).
    Host(crate::host::HostEvent),
    /// The outputs as the Stage describes them now.
    Outputs {
        reply: mpsc::Sender<Vec<crate::host::OutputDesc>>,
    },
    /// Takes the cursor change for an output's next commit (`Stage::take_cursor_update`).
    Cursor {
        output: u8,
        reply: mpsc::Sender<crate::host::CursorUpdate>,
    },
    /// Every traced input with its latency split (`Stage::input_latency`).
    #[cfg(feature = "measure")]
    Latency {
        reply: mpsc::Sender<crate::input::latency::Traced>,
    },
    /// Primary output evidence after an interval, with no polling during the run.
    #[cfg(feature = "measure")]
    FrameEvidence {
        reply: mpsc::Sender<Option<FrameEvidence>>,
    },
    /// Keyboard focus to an item, the camera sliding to it and tracking it (`05u` #35).
    FocusFollow {
        item: ItemId,
    },
    /// What the Stage holds about an item's hit maps, the focus and the newest `Txn::ime`.
    HitProbe {
        item: ItemId,
        reply: mpsc::Sender<crate::stage::HitProbe>,
    },
    /// Native receiver of a press at this device point in the displayed frame.
    DisplayedControl {
        output: u8,
        pos: [f64; 2],
        reply: mpsc::Sender<Option<(ItemId, lince_wire::NodeRef, u32)>>,
    },
    /// An item's placement: its centre (world) and its box size, or `None`.
    ItemBox {
        item: ItemId,
        reply: mpsc::Sender<Option<([f64; 2], [f32; 2])>>,
    },
    /// Keyboard focus to an item.
    Focus {
        item: ItemId,
    },
    /// Camera of a view.
    Camera {
        view: u32,
        centre: [f64; 2],
        zoom: f64,
    },
    /// Continuous pan: the centre moves back and forth along x between `x0` and `x1` at
    /// `speed` units per second. Stage-driven, like held navigation keys.
    Sweep {
        view: u32,
        x0: f64,
        x1: f64,
        speed: f64,
    },
    SweepStop {
        view: u32,
    },
    /// Wake or settle the workspace's dynamics.
    Dynamics {
        awake: bool,
    },
    /// Mark an output fully damaged (a forced redraw).
    Redraw {
        output: u8,
    },
    /// Move an authored placement: the Stage writes one root and damages old ∪ new.
    Move {
        item: ItemId,
        x: f64,
        y: f64,
    },
    /// Read an output's image back into the shared status. Blocks the Stage until the GPU is
    /// idle: tests and image dumps only.
    Snapshot {
        output: u8,
    },
    ProbeScale {
        reply: mpsc::Sender<ScaleProbe>,
    },
    /// Answer with what a view draws.
    Probe {
        view: u32,
        reply: std::sync::mpsc::Sender<ViewProbe>,
    },
    /// A test's virtual clock (shell's DS-79) moves on by `ns`, on the Stage thread and between
    /// its turns: to each thing due before then in order (a latch, a wake, a vblank, a simulated
    /// frame's completion, an input deadline) with a turn at each, then a turn at the end; then
    /// `reply` answers (render's DR-78). Without a virtual clock it only answers.
    StepClock {
        ns: Ns,
        reply: mpsc::Sender<()>,
    },
    Stop,
}
