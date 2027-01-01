use crate::cards::{AreaDef, Arrangement, SpawnMode, SpawnRow};
use crate::event::{ItemId, WindowId};
use crate::geom::Rect;
use crate::gpu::{ArenaRange, GlyphUses, StyleId};
use crate::hit::HitMap;
use crate::time::{InputSeq, Ns};
use std::sync::Arc;

pub type FaceId = u16;

#[derive(Debug, Default)]
pub struct Txn {
    pub turn: u64,
    pub covers_input: InputSeq,
    pub items: Vec<ItemUpdate>,
    pub shell: Vec<ShellRequest>,
    pub font_defs: Vec<FontDef>,
    pub glyph_defs: Vec<GlyphDef>,
    pub focused: Option<Option<ItemId>>,
    pub focus_change: Option<FocusChange>,
    pub ime: Option<Option<ImeState>>,
    pub access: Vec<(ItemId, crate::hit::NodeRef)>,
    pub tab_out: Option<TabOut>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabOut {
    pub item: ItemId,
    pub back: bool,
    pub seq: InputSeq,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImeState {
    pub item: ItemId,
    pub node: u32,
    pub caret: [f32; 4],
    pub surrounding: Option<(Arc<str>, u32, u32)>,
    pub multiline: bool,
    pub secret: bool,
}

impl Txn {
    pub fn clear(&mut self) {
        self.turn = 0;
        self.covers_input = 0;
        self.items.clear();
        self.shell.clear();
        self.font_defs.clear();
        self.glyph_defs.clear();
        self.focused = None;
        self.focus_change = None;
        self.ime = None;
        self.access.clear();
        self.tab_out = None;
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
            && self.shell.is_empty()
            && self.font_defs.is_empty()
            && self.glyph_defs.is_empty()
            && self.focused.is_none()
            && self.focus_change.is_none()
            && self.ime.is_none()
            && self.access.is_empty()
            && self.tab_out.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusChange {
    pub to: FocusRequest,
    pub at_seq: InputSeq,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusRequest {
    Item(ItemId),
    Window(WindowId),
    Previous,
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct ChunkBand {
    pub slot: u32,
    pub range: ArenaRange,
    pub node: u32,
    pub clip: u32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Default)]
pub struct ItemUpdate {
    pub item: ItemId,
    pub chunks: Vec<ChunkPatch>,
    pub bands: Vec<ChunkBand>,
    pub props: Vec<PropPatch>,
    pub opaque: Option<Option<Rect>>,
    pub hit: Option<Arc<HitMap>>,
    pub size_serial: u32,
    pub natural: Option<[f32; 2]>,
}

#[derive(Debug)]
pub enum ChunkPatch {
    Summary {
        range: ArenaRange,
        bounds: Rect,
        flags: u32,
        glyph_uses: Option<GlyphUses>,
    },
    Replace {
        slot: u32,
        range: ArenaRange,
        bounds: Rect,
        flags: u32,
        glyph_uses: Option<GlyphUses>,
    },
    Insert {
        at: u32,
        range: ArenaRange,
        bounds: Rect,
        flags: u32,
        glyph_uses: Option<GlyphUses>,
    },
    Remove { slot: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropPatch {
    Add {
        slot: u32,
        parent: u32,
        xf: [f32; 6],
        flags: u32,
        opacity: f32,
    },
    SetLocal {
        slot: u32,
        xf: [f32; 6],
    },
    Spin {
        slot: u32,
        xf: [f32; 6],
        pivot: [f32; 2],
        rate: f64,
        epoch: Ns,
        radius: f32,
        step_px: f32,
        upright: bool,
    },
    Ease {
        slot: u32,
        from: [f32; 6],
        to: [f32; 6],
        opacity: [f32; 2],
        omega: f32,
        epoch: Ns,
        reach: f32,
    },
    SetOpacity {
        slot: u32,
        opacity: f32,
    },
    Remove {
        slot: u32,
    },
    AddClip {
        slot: u32,
        node: u32,
        rect: [f32; 4],
        radii: [f32; 4],
        parent: u32,
    },
    RemoveClip {
        slot: u32,
    },
    Scroll {
        slot: u32,
        viewport: [f32; 4],
        content: [f32; 2],
    },
    ScrollPainted {
        slot: u32,
        rect: [f32; 4],
    },
    ScrollAdjust {
        slot: u32,
        at: f32,
        delta: f32,
    },
    ScrollStickEnd {
        slot: u32,
        on: bool,
    },
    ScrollTo {
        slot: u32,
        rect: [f32; 4],
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSpec {
    pub a: ItemId,
    pub b: ItemId,
    pub style: StyleId,
    pub colour: u32,
    pub flags: u32,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ShellRequest {
    SetEdges {
        owner: ItemId,
        edges: Vec<EdgeSpec>,
    },
    SetOverlay {
        owner: ItemId,
        workspace: Option<u8>,
        shapes: Vec<crate::overlay::OverlayShape>,
    },
    NeedBlock,
    Image {
        slot: u32,
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
    },
    DropImage {
        slot: u32,
    },
    ScaleView {
        slot: u32,
        view: std::sync::Arc<crate::scale::ScaleView>,
        timing: Option<std::sync::Arc<crate::scale::ScaleDeadline>>,
    },
    Stream {
        slot: u32,
        source: crate::media::StreamSource,
    },
    EffectPreview {
        slot: u32,
        item: ItemId,
        source: Box<str>,
        steps: u32,
        size: [f32; 2],
        frozen: bool,
        report: Option<(u64, u64)>,
    },
    StartDrag {
        item: ItemId,
    },
    SetSelection {
        id: u32,
        mimes: Vec<Box<str>>,
    },
    SelectionData {
        id: u32,
        mime: Box<str>,
        data: Arc<[u8]>,
    },
    Paste {
        item: ItemId,
        seq: InputSeq,
        mimes: Vec<Box<str>>,
    },
    Spawn {
        owner: ItemId,
        batch: u32,
        rows: Vec<SpawnRow>,
        mode: SpawnMode,
    },
    OrbitPage {
        owner: ItemId,
        batch: u32,
        page: Box<crate::cards::OrbitPage>,
    },
    Despawn {
        owner: ItemId,
        keys: Vec<u64>,
    },
    Reorder {
        owner: ItemId,
        rows: Vec<(u64, u32, [u32; 2])>,
    },
    Arrange {
        owner: ItemId,
        arrangement: Arrangement,
    },
    SetSummary {
        item: ItemId,
        title: Arc<str>,
        colour: u32,
    },
    Areas {
        owner: ItemId,
        areas: Vec<AreaDef>,
    },
    KanbanArea {
        owner: ItemId,
        area: Box<AreaDef>,
        exclude_right_edge: bool,
        oriented: bool,
    },
    Cover {
        item: ItemId,
        output: u8,
        rect: crate::screen::CoverRect,
        layer: u8,
    },
    Visible {
        item: ItemId,
        visible: crate::screen::Visible,
    },
    Reveal {
        item: ItemId,
        trigger: ItemId,
        hide_ms: u32,
    },
    Popup {
        popup: ItemId,
        anchor: ItemId,
        slot: u32,
        rect: [f32; 4],
        size: [f32; 2],
        side: crate::screen::PopupSide,
        layer: u8,
    },
    ClosePopup {
        popup: ItemId,
    },
    SetEditMode {
        workspace: u8,
        on: bool,
    },
    WorkspaceSurface { workspace:u8, surface:Option<Arc<crate::scale::WorkspaceSurface>> },
    ControlSize { item: ItemId, size: [f32; 2] },
    WorkspaceControl {
        item: ItemId,
        control: crate::screen::WorkspaceControl,
    },
    EditWorkspaceControls(Option<u8>),
    Dismiss {
        item: ItemId,
    },
    Modal {
        item: ItemId,
        on: bool,
    },
    CaptureKeys {
        item: ItemId,
        on: bool,
    },
    Declare {
        item: ItemId,
        workspace: u8,
        pose: crate::dynamics::Pose,
        size: [f32; 2],
        layer: u8,
    },
    DeclareBeside {
        item: ItemId,
        beside: ItemId,
        workspace: u8,
        pose: crate::dynamics::Pose,
        size: [f32; 2],
        layer: u8,
    },
    Pin {
        item: ItemId,
        pin: Option<crate::screen::ScreenPin>,
    },
    Fill {
        item: ItemId,
        fill: Option<crate::screen::CoverRect>,
    },
    Layer {
        item: ItemId,
        layer: u8,
    },
    Camera {
        item: ItemId,
        op: crate::screen::CameraOp,
    },
    Explain {
        item: ItemId,
        query: u32,
    },
    Tooltip {
        item: ItemId,
        anchor: ItemId,
        node: crate::hit::NodeRef,
        slot: u32,
        rect: [f32; 4],
        size: [f32; 2],
        anchored: bool,
    },
    FrameRequest {
        item: ItemId,
    },
    WatchPresentation {
        item: ItemId,
        stamp: u64,
    },
    Remove {
        items: Vec<ItemId>,
    },
    Command {
        command: u32,
    },
    Highlight {
        target: Option<(ItemId, u32, [f32; 4])>,
    },
    HideTooltip,
    FilePicker {
        picker: ItemId,
        requester: ItemId,
        name: Box<str>,
        mode: crate::files::FileMode,
        scope: crate::files::FileScope,
        keep: bool,
    },
    FilePicked {
        picker: ItemId,
        paths: Vec<std::path::PathBuf>,
    },
    FilePickerClosed {
        picker: ItemId,
    },
    DragOut {
        item: ItemId,
        node: crate::hit::NodeRef,
        offer: Vec<crate::drag::DragData>,
        actions: crate::drag::DragActions,
    },
    TrialHud {
        owner: ItemId,
        panel: Option<ItemId>,
    },
    MountWindow {
        window: WindowId,
        turn: Option<i8>,
    },
    CloseWindows {
        windows: Vec<WindowId>,
    },
    Gate {
        allow: Option<Vec<(ItemId, Option<crate::hit::NodeRef>)>>,
    },
    PinToWindow {
        item: ItemId,
        window: WindowId,
        anchor: [f32; 2],
        offset: [f32; 2],
    },
    Preview {
        item: ItemId,
        key: u32,
        slot: u32,
        rect: [f32; 4],
        clip: u32,
        workspace: Option<u8>,
    },
    PreviewPart {
        interactive: bool,
        item: ItemId,
        key: u32,
        part: [f32; 4],
    },
    Hole {
        item: ItemId,
        workspace: Option<u8>,
        part: [f32; 4],
    },
    PreviewDrag {
        item: ItemId,
        node: crate::hit::NodeRef,
        carry: ItemId,
        follower: Option<ItemId>,
    },
    TabStrip {
        item: ItemId,
        group: u32,
        height: f32,
    },
    JoinTile {
        members: Vec<crate::event::Placed>,
        into: crate::event::Placed,
    },
    Activate {
        target: crate::event::Placed,
    },
    SetPrimary {
        id: u32,
        mimes: Vec<Box<str>>,
    },
    PastePrimary {
        item: ItemId,
        seq: InputSeq,
        mimes: Vec<Box<str>>,
    },
    CardAnchors {
        owner: ItemId,
        points: Vec<crate::cards::CardPoint>,
    },
    ItemRecord {
        item: ItemId,
        record: Option<crate::dynamics::RecordKey>,
    },
    Select {
        items: Vec<ItemId>,
    },
    Subject {
        item: Option<ItemId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontDef {
    pub font_inst: u32,
    pub face: FaceId,
    pub size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphDef {
    pub slot: u32,
    pub face: FaceId,
    pub gid: u16,
    pub g_local: u32,
}
