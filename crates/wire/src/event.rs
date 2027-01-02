use crate::dynamics::AreaChange;
use crate::gpu::{ArenaRange, GlyphUses};
use crate::hit::{HitMap, NodeRef};
use crate::mapped::BlockGrant;
use crate::time::{InputSeq, Ns};
use crate::txn::Txn;
use std::sync::Arc;

pub type ItemId = u32;

pub type WindowId = u32;

pub type Keysym = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Placed {
    Item(ItemId),
    Window(WindowId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SwitchEntry {
    pub target: Placed,
    pub workspace: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherEvent {
    Opened {
        entries: Vec<SwitchEntry>,
        selected: u32,
        output: u8,
    },
    Moved { selected: u32 },
    Closed { chosen: Option<SwitchEntry> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Mods(pub u32);

impl Mods {
    pub const SHIFT: u32 = 1;
    pub const CTRL: u32 = 2;
    pub const ALT: u32 = 4;
    pub const SUPER: u32 = 8;
    pub const CAPS_LOCK: u32 = 16;
    pub const NUM_LOCK: u32 = 32;

    #[inline]
    pub fn has(self, bits: u32) -> bool {
        self.0 & bits == bits
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PointerSource {
    #[default]
    Mouse,
    Touch(u32),
    Tablet(u32),
    Hand,
}

pub mod button {
    pub const LEFT: u32 = 0x110;
    pub const RIGHT: u32 = 0x111;
    pub const MIDDLE: u32 = 0x112;
    pub const SIDE: u32 = 0x113;
    pub const EXTRA: u32 = 0x114;
    pub const FORWARD: u32 = 0x115;
    pub const BACK: u32 = 0x116;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerKind {
    Enter,
    Leave,
    Motion,
    Press {
        button: u32,
        clicks: u8,
    },
    Release {
        button: u32,
    },
    Wheel {
        delta: [f32; 2],
        steps: [f32; 2],
    },
    Context,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PenSample {
    pub pos: [f32; 2],
    pub pressure: f32,
    pub tilt: [f32; 2],
    pub rotation: f32,
    pub time: Ns,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Lod {
    #[default]
    Hidden = 0,
    Proxy = 1,
    Summary = 2,
    Live = 3,
}

impl Lod {
    #[inline]
    pub fn from_u8(v: u8) -> Lod {
        match v {
            1 => Lod::Proxy,
            2 => Lod::Summary,
            3 => Lod::Live,
            _ => Lod::Hidden,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecordInput {
    Quantity {
        items: Vec<ItemId>,
        value: String,
        commit: bool,
    },
    Cancel,
    Link {
        items: Vec<ItemId>,
        target: Option<ItemId>,
    },
    Cut {
        pairs: Vec<(ItemId, ItemId)>,
    },
}

#[derive(Debug)]
#[non_exhaustive]
pub enum UiEvent {
    RecordInput(RecordInput),
    MountedWindow {
        window: WindowId,
        workspace: Option<u8>,
    },
    Key {
        seq: InputSeq,
        item: ItemId,
        keysym: Keysym,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        time: Ns,
    },
    Ime {
        seq: InputSeq,
        item: ItemId,
        ev: ImeEvent,
        time: Ns,
    },
    Pointer {
        seq: InputSeq,
        source: PointerSource,
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        kind: PointerKind,
        local: [f32; 2],
        mods: Mods,
        pen: Option<PenSample>,
        time: Ns,
    },
    PenSamples {
        item: ItemId,
        node: NodeRef,
        samples: Vec<PenSample>,
    },
    Focus {
        item: ItemId,
        gained: bool,
        by_keyboard: bool,
    },
    FocusEnter { item: ItemId, from_end: bool },
    KeyboardHeld { on: bool },
    Command {
        seq: InputSeq,
        item: Option<ItemId>,
        command: u32,
    },
    Area { item: ItemId, change: AreaChange },
    AreaMembership { item: ItemId, change: AreaChange },
    Demand {
        item: ItemId,
        level: Lod,
        scale: f32,
        moving: bool,
    },
    Configure {
        item: ItemId,
        size_serial: u32,
        size: [f32; 2],
        px_per_logical: f32,
    },
    Scroll {
        item: ItemId,
        slot: u32,
        offset: [f32; 2],
    },
    SelectionRequest { id: u32, mime: Box<str> },
    Paste {
        seq: InputSeq,
        item: ItemId,
        mime: Box<str>,
        data: Arc<[u8]>,
    },
    Access {
        item: ItemId,
        node: NodeRef,
        action: AccessAction,
    },
    Block { index: u16, grant: BlockGrant },
    Spawned {
        owner: ItemId,
        batch: u32,
        items: Vec<(u64, ItemId)>,
    },
    PickRecord { item: ItemId },
    ImageFailed { slot: u32 },
    TextureFailed { id: Box<str>, why: Box<str> },
    AreaOf {
        item: ItemId,
        key: u32,
        world: crate::dynamics::WorldId,
        area: crate::dynamics::AreaId,
    },
    CardPlaneGone {
        item: ItemId,
        area: crate::dynamics::AreaId,
    },
    Mode {
        workspace: u8,
        edit: bool,
    },
    PopupDismissed {
        popup: ItemId,
    },
    Tooltip {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        on: bool,
        by_keyboard: bool,
    },
    Hover {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        on: bool,
    },
    DeleteRequest {
        items: Vec<ItemId>,
        windows: Vec<WindowId>,
    },
    Selection {
        items: Vec<ItemId>,
        windows: Vec<WindowId>,
        workspace: Option<u8>,
    },
    CommandRefused { command: u32, reason: Box<str> },
    Value {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        fraction: [f32; 2],
        phase: ValuePhase,
    },
    ItemBlock { first: ItemId, count: u32 },
    CanvasView {
        workspace: u8,
        output: u8,
        zoom: f64,
        tiled: bool,
    },
    DoorReturn {
        output: u8,
        workspace: u8,
        index: usize,
        from: u8,
        pose: crate::scale::SurfacePose,
    },
    DoorObservers {
        workspace: u8,
        views: std::sync::Arc<[crate::scale::SurfaceObserver]>,
    },
    SurfaceAim {workspace:u8, target:Option<[f32;2]>},
    SurfaceObservers { workspace:u8, views: std::sync::Arc<[crate::scale::SurfaceObserver]> },
    SurfaceView { workspace:u8, pose: Option<crate::scale::SurfacePose>, centre:[f64;2], zoom:f64 },
    TravelChanged { workspace: u8, mode: crate::screen::SpatialTravel, speed: f64 },
    VisitWorkspace { workspace: u8, target: Arc<crate::cards::HostedArrival> },
    WorkspaceShown { output: u8, workspace: u8 },
    WorkspaceActive { output: u8, workspace: u8 },
    Frame {
        item: ItemId,
        output: u8,
        time: Ns,
        interval: Ns,
    },
    Presented {
        item: ItemId,
        stamp: u64,
        time: Ns,
    },
    Stop,
    FileGranted {
        item: ItemId,
        grants: Vec<crate::files::FileGrant>,
    },
    FileRefused { item: ItemId, reason: Box<str> },
    DragOutEnded {
        item: ItemId,
        dropped: Option<crate::drag::DropAt>,
    },
    DragOutFinished {
        item: ItemId,
        action: Option<crate::drag::DropAction>,
    },
    PreviewDrag {
        item: ItemId,
        over: Option<crate::drag::PreviewAt>,
        at: [f32; 2],
    },
    PreviewDragEnded {
        item: ItemId,
        carry: ItemId,
        moved: Option<crate::drag::PreviewAt>,
    },
    EffectChecked {
        effect: u64,
        revision: u64,
        diagnostics: Vec<crate::effects::EffectDiagnostic>,
    },
    TileGroup {
        workspace: u8,
        group: u32,
        members: Vec<Placed>,
        active: u32,
    },
    Switcher(SwitcherEvent),
    Scratch { items: Vec<Placed> },
    Subject {
        item: ItemId,
        flags: u32,
        grouped: bool,
        one_group: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValuePhase {
    Begin,
    Move,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Preedit {
        text: Box<str>,
        cursor: Option<(u32, u32)>,
    },
    Commit { text: Box<str> },
    DeleteSurrounding { before: u32, after: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessAction {
    Click,
    Focus,
    Blur,
    SetValue(Box<str>),
    ScrollIntoView,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum FreeMsg {
    Chunk {
        range: ArenaRange,
        glyph_uses: Option<GlyphUses>,
    },
    Inner(u32),
    Clip(u32),
    Surface(u32),
    Hit(Arc<HitMap>),
    Txn(Box<Txn>),
}
