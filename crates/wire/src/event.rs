//! Stage → Content: input, demand and resources, in order (design: `02e` §10.1 `UiEvent`,
//! `04c` C12.1, C3 "demand"; `05n` §2), and the free ring.

use crate::dynamics::AreaChange;
use crate::gpu::{ArenaRange, GlyphUses};
use crate::hit::{HitMap, NodeRef};
use crate::mapped::BlockGrant;
use crate::time::{InputSeq, Ns};
use crate::txn::Txn;
use std::sync::Arc;

/// Slot of a native item in the Stage's item table. Allocated by the Stage when a placement with
/// native content is created; stable for the item's life.
pub type ItemId = u32;

/// Slot of a program window on the Stage.
pub type WindowId = u32;

/// XKB keysym.
pub type Keysym = u32;

/// A placement named by what it shows: an element or a program window (a tile's member, a
/// switcher entry, the target of `ShellRequest::Activate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Placed {
    Item(ItemId),
    Window(WindowId),
}

/// One entry of the most-recently-used switcher (`UiEvent::Switcher`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SwitchEntry {
    pub target: Placed,
    /// The canvas workspace it is in (the Stage's index; `UiEvent::WorkspaceShown` names them).
    pub workspace: u8,
}

/// The most-recently-used switcher's session, for the element that lists it
/// (`screen::command::SWITCH_RECENT`, stage DS-89). The Stage runs the session whether or not any
/// element shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherEvent {
    /// A session began: the entries, the one used last first (those never used after them, in
    /// stacking order), the entry chosen so far, and the output the user is at (the pointer's:
    /// the one that shows the chosen entry's workspace when no output shows it). Sent again while
    /// the session is open when its entries change — one went, or can no longer be shown — with
    /// the entries and the choice as they then stand: a refresh of the list.
    Opened {
        entries: Vec<SwitchEntry>,
        selected: u32,
        output: u8,
    },
    /// Another entry of the open session is chosen.
    Moved { selected: u32 },
    /// The session ended: `chosen` was shown and has the keyboard, or nothing changed (`Escape`,
    /// the session abandoned).
    Closed { chosen: Option<SwitchEntry> },
}

/// Modifier state at the time of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Mods(pub u32);

impl Mods {
    pub const SHIFT: u32 = 1;
    pub const CTRL: u32 = 2;
    pub const ALT: u32 = 4;
    /// The logo key (`Mod` in the default bindings).
    pub const SUPER: u32 = 8;
    pub const CAPS_LOCK: u32 = 16;
    pub const NUM_LOCK: u32 = 32;

    #[inline]
    pub fn has(self, bits: u32) -> bool {
        self.0 & bits == bits
    }
}

/// Which pointer an event comes from (R15: every source is first-class for native content).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PointerSource {
    #[default]
    Mouse,
    /// A touch point, by its slot.
    Touch(u32),
    /// A tablet tool, by its serial.
    Tablet(u32),
    /// The synthetic pointer of hand tracking.
    Hand,
}

/// Mouse buttons (evdev codes).
pub mod button {
    pub const LEFT: u32 = 0x110;
    pub const RIGHT: u32 = 0x111;
    pub const MIDDLE: u32 = 0x112;
    /// The thumb buttons: "back" is `BTN_SIDE` on most mice and `BTN_BACK` on some, "forward"
    /// `BTN_EXTRA` or `BTN_FORWARD` (a pointer chord may name either, DS-110).
    pub const SIDE: u32 = 0x113;
    pub const EXTRA: u32 = 0x114;
    pub const FORWARD: u32 = 0x115;
    pub const BACK: u32 = 0x116;
}

/// What happened to a pointer over a native control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerKind {
    Enter,
    Leave,
    /// Only inside regions that asked for it ([`crate::hit::hit_flags::WANTS_MOTION`]).
    Motion,
    /// `clicks`: 1, 2 or 3 (counted on the Stage: ≤ 400 ms and ≤ 4 px apart).
    Press {
        button: u32,
        clicks: u8,
    },
    Release {
        button: u32,
    },
    /// A wheel or touchpad scroll over a region that scrolls: `delta` in logical px, `steps` in
    /// wheel steps (fractional for fine steps).
    Wheel {
        delta: [f32; 2],
        steps: [f32; 2],
    },
    /// An unmodified secondary click on a region that provides a menu.
    Context,
    /// The press was taken over by a shell gesture (a drag that moves the item): forget it.
    Cancel,
}

/// One sample of a pen or touch point.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PenSample {
    /// In the node space of the region.
    pub pos: [f32; 2],
    pub pressure: f32,
    pub tilt: [f32; 2],
    pub rotation: f32,
    pub time: Ns,
}

/// Level of detail of a placement in a view (C3).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Lod {
    #[default]
    Hidden = 0,
    /// No room for a label: one flat quad from the placement row.
    Proxy = 1,
    /// Frame plus the title at a constant device size.
    Summary = 2,
    /// Full content.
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

/// Stage → Content, through one ordered ring.
///
/// Keys, buttons, scrolls and focus changes are never merged or dropped and arrive in device
/// order (N2); every variant that stems from a device event carries its [`InputSeq`]. Content
/// states the newest sequence whose effects a transaction contains in [`Txn::covers_input`].
#[derive(Debug)]
#[non_exhaustive]
pub enum UiEvent {
    /// A room application available to an opt-in local proxy. No input capability.
    MountedWindow {
        window: WindowId,
        workspace: Option<u8>,
    },
    /// A key for native content. Addressed to an item (a focus scope); Content delivers it to its
    /// own current focus inside native content, whatever item it is addressed to (C12.2).
    /// `text` is what the key types, from the keymap and the compose state, which live on the
    /// Stage: dead keys and compose sequences complete there (R8), and one key may yield several
    /// code points. Content uses `text` and never maps keysyms to characters itself.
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
    /// An input-method event for the focused native field, in the same ordered stream as keys
    /// (02e §10.2). The Stage plays the text-input side of the protocol.
    Ime {
        seq: InputSeq,
        item: ItemId,
        ev: ImeEvent,
        time: Ns,
    },
    /// A pointer event on a native control. For a press, `node` and `bind_gen` are those of the
    /// region the user saw: Content acts only if the node exists with that generation, else drops
    /// the press and its release (C12.3). `local` is in the region's node space.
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
    /// Pen or touch samples inside a [`crate::hit::hit_flags::WANTS_SAMPLES`] region: not
    /// coalesced, one batch per Content turn.
    PenSamples {
        item: ItemId,
        node: NodeRef,
        samples: Vec<PenSample>,
    },
    /// The Stage moved keyboard focus onto (`gained`) or away from a native item (a click, a
    /// binding, a workspace switch).
    Focus {
        item: ItemId,
        gained: bool,
        by_keyboard: bool,
    },
    /// The keyboard came to `item` by `Tab` from another element (`Txn::tab_out`, stage DS-58):
    /// focus its first focusable control, or its last when it came by `Shift+Tab` (`from_end`).
    /// Follows the `Focus` that gives it the keyboard.
    FocusEnter { item: ItemId, from_end: bool },
    /// Whether anything — a native item or a program's window — holds the keyboard, sent when that
    /// changes (the toolbar's "Focus" / "Unfocus": the old focus control's caption).
    KeyboardHeld { on: bool },
    /// A binding whose command Content runs.
    Command {
        seq: InputSeq,
        item: Option<ItemId>,
        command: u32,
    },
    /// A placement crossed Areas of Influence (from Dynamics, translated to the item).
    Area { item: ItemId, change: AreaChange },
    /// A placement's Areas changed without a crossing (`DynEvent::Membership`): membership only.
    AreaMembership { item: ItemId, change: AreaChange },
    /// What the views ask of an item's content: the maximum level over all views. `moving`: the
    /// change comes from motion in the frame that produced it — the view's camera moved (a pan, a
    /// zoom, a glide) or the item's placement did (a layout, physics). False for a reveal or a
    /// visibility change, a workspace switch, a pin, a newly declared element, an output resize,
    /// or an item shown again where it was (stage DS-31).
    Demand {
        item: ItemId,
        level: Lod,
        scale: f32,
        moving: bool,
    },
    /// The box an item is laid out for, in logical px. Content states the serial it laid out for
    /// in `ItemUpdate::size_serial`; until content for the newest serial arrives the Stage draws
    /// the old chunks, anchored (02c §6.2).
    Configure {
        item: ItemId,
        size_serial: u32,
        size: [f32; 2],
        px_per_logical: f32,
    },
    /// The offset of a Stage-owned scroll node changed (the wheel, a drag, an anchoring
    /// adjustment). Coalesced: only the newest per node is delivered. Content uses it to bring
    /// rows into existence ahead of the viewport, never to move what is drawn.
    Scroll {
        item: ItemId,
        slot: u32,
        offset: [f32; 2],
    },
    /// A program — or a native element that pastes — asks for native selection `id`
    /// (`ShellRequest::SetSelection`, `SetPrimary`) as `mime`, one of the types it offers: answer
    /// with one `ShellRequest::SelectionData` (stage DS-90).
    SelectionRequest { id: u32, mime: Box<str> },
    /// The answer to a paste Content asked for (`ShellRequest::Paste`, `PastePrimary`), exactly
    /// one per request: the data as `mime`, the type as the request named it — a program's read by
    /// a worker, at most 64 MiB. An empty `mime` with no data: nothing to paste (the selection is
    /// empty or offers none of the types asked, its owner did not answer in time, or the data is
    /// larger). `seq` is the input that asked.
    Paste {
        seq: InputSeq,
        item: ItemId,
        mime: Box<str>,
        data: Arc<[u8]>,
    },
    /// An assistive technology acts on a node (02f §16.2).
    Access {
        item: ItemId,
        node: NodeRef,
        action: AccessAction,
    },
    /// A further arena block for Content's allocator (answer to [`crate::ShellRequest::NeedBlock`]).
    Block { index: u16, grant: BlockGrant },
    /// The cards of a `ShellRequest::Spawn` exist: `(row key, item)` for each.
    Spawned {
        owner: ItemId,
        batch: u32,
        items: Vec<(u64, ItemId)>,
    },
    /// A `ShellRequest::Image` for `slot` was refused: a side above the device's limit (at most
    /// [`crate::gpu::slots::MAX_IMAGE_SIDE`]), malformed pixels, or no GPU memory or texture
    /// slot for it. The slot is left empty (its prims draw nothing); Content may retry smaller.
    ImageFailed { slot: u32 },
    /// Local texture `id` (a `Texture::Asset` a material names) could not be drawn: its file did
    /// not decode, the device cannot write it, or its World has no texture slot left. Its
    /// materials keep their colour until written again (the old "Retry missing texture"); Item
    /// controls show `why`.
    TextureFailed { id: Box<str>, why: Box<str> },
    /// Area `key` of `item` (0: the item's own Area) is `area` of `world` in Dynamics, so that
    /// Content can send it rules (`DynCmd::SetRules`) and resume it.
    AreaOf {
        item: ItemId,
        key: u32,
        world: crate::dynamics::WorldId,
        area: crate::dynamics::AreaId,
    },
    /// The named face was withdrawn before its owner was removed.
    CardPlaneGone {
        item: ItemId,
        area: crate::dynamics::AreaId,
    },
    /// Edit mode changed (by `ShellRequest::SetEditMode` or by the Stage).
    Mode { edit: bool },
    /// A press landed outside a popup's chain and its anchor: the popup was closed. Also sent when
    /// the Stage closes a popup on its own (its control went, or no view shows it after a switch),
    /// and when the window an element was pinned to unmaps (`ShellRequest::PinToWindow`): the
    /// element is hidden and its pin dropped (stage DS-74).
    PopupDismissed { popup: ItemId },
    /// A `TOOLTIP` region was dwelt on or reached by keyboard (`on`), or left.
    Tooltip {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        on: bool,
        by_keyboard: bool,
    },
    /// The pointer entered (`on`) or left a `HOVER` region; sent once each, when the hovered
    /// `HOVER` region changes (a press, a drag or a scroll under a still pointer changes nothing).
    Hover {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        on: bool,
    },
    /// Delete these items: the selection the Stage gathered when the user pressed `Delete` (the
    /// binding of `screen::command::DELETE_SELECTION`) or the command ran. The delete dialog asks;
    /// what the user confirms comes back as `ShellRequest::Remove` (stage DS-35, DS-36).
    /// `windows`: the program windows selected, in the order selected; the dialog's Delete closes
    /// them (`ShellRequest::CloseWindows`).
    DeleteRequest {
        items: Vec<ItemId>,
        windows: Vec<WindowId>,
    },
    /// The selection changed (`05al` §2): its items in the order they were selected, empty when it
    /// was cleared. For the edit panel: no element needs to know it is selected (stage DS-35).
    /// `windows`: the program windows selected, in the order selected (a window is selected by
    /// `Ctrl` + right click or by moving it in edit mode).
    Selection {
        items: Vec<ItemId>,
        windows: Vec<WindowId>,
    },
    /// A Stage command ([`crate::screen::command`]) was refused, for the user to read: `reason`
    /// names the rule that failed ("Select at least two items to group them.").
    CommandRefused { command: u32, reason: Box<str> },
    /// A value control's fraction while the pointer drags it (`hit_flags::VALUE`): `Begin` at
    /// the press (the value jumps to the pointer), `Move` at most once per Stage turn with the
    /// newest fraction, `End` at the release with the final one. Each axis 0–1 along the track's
    /// x and y; an axis the control does not follow is 0. Between `Begin` and `End` the thumb is
    /// the Stage's to move; Content acts only if the node exists with `bind_gen` (C12.3).
    Value {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        fraction: [f32; 2],
        phase: ValuePhase,
    },
    /// Item ids Content may give the elements it declares itself (`ShellRequest::Declare`: a
    /// popup, a toast, a tooltip), `first .. first + count`, so the handler that opens one builds
    /// it at once and the next key finds its rows (`05d` §7). Sent when the Stage starts and again
    /// whenever no more than half a block of the ids granted so far is left undeclared. Content
    /// keeps every block it was granted and uses the older ones first; a block is contiguous with
    /// the one before it only when the Stage made no other item in between.
    ItemBlock { first: ItemId, count: u32 },
    /// The zoom of the canvas of workspace `workspace`, shown on output `output`, whatever changed
    /// it (the wheel, a gesture, a button, the Program): sent at start and whenever it or the
    /// workspace an output's canvas shows changes, at most once per Stage turn, newest only (the
    /// zoom percentage, CC17). An element on that canvas, or pinned to the screen over it, shows
    /// this zoom.
    CanvasZoom {
        workspace: u8,
        output: u8,
        zoom: f64,
    },
    /// Output `output`'s canvas shows workspace `workspace` (the Stage's index; the Program maps it
    /// to its saved workspace): sent when the Stage starts and whenever the workspace an output's
    /// canvas shows changes, whoever changed it — the Program (`Stage::set_view_workspace`), a
    /// bound command, a three-finger swipe — at most once per Stage turn, newest only (stage
    /// DS-54).
    WorkspaceShown { output: u8, workspace: u8 },
    /// The answer to `ShellRequest::FrameRequest`: `output`, which shows `item`, presented a frame
    /// at `time` (its flip) and presents one every `interval` ns.
    ///
    /// `time` is a vblank of `output`: the newest one when the request was answered at once, else
    /// the flip (or the vblank that showed nothing new) that answered it; `time + interval` is the
    /// next one (stage DS-34).
    Frame {
        item: ItemId,
        output: u8,
        time: Ns,
        interval: Ns,
    },
    /// A frame containing the requested transaction was presented. When
    /// several updates coalesce, identify the newest one in that frame.
    Presented {
        item: ItemId,
        stamp: u64,
        time: Ns,
    },
    /// Shut down: finish the turn and exit.
    Stop,
    /// Files the user granted component `item` in the interface's picker (`05u` #40): the sources
    /// to fetch and save through, none naming a path (stage DS-42).
    FileGranted {
        item: ItemId,
        grants: Vec<crate::files::FileGrant>,
    },
    /// What the user chose for component `item` could not be granted (unreadable, not a file).
    FileRefused { item: ItemId, reason: Box<str> },
    /// The drag of `item`'s content (`ShellRequest::DragOut`) ended without a program taking it:
    /// cancelled, or the glue could not start it (`None`), or on the canvas (`Some`: where, and the
    /// element there, for a native drop) (stage DS-43). A release over a program window ends with
    /// [`UiEvent::DragOutFinished`] instead.
    DragOutEnded {
        item: ItemId,
        dropped: Option<crate::drag::DropAt>,
    },
    /// The drag of `item`'s content was released over a program window, and the program finished
    /// with it: `Some(Move)` — it took the content away, so Content removes what moved, as at a
    /// move's end; `Some(Copy)` — it kept a copy; `None` — it gave up, or the source went (stage
    /// DS-65). Each `DragOut` ends with exactly one of this and `DragOutEnded`.
    DragOutFinished {
        item: ItemId,
        action: Option<crate::drag::DropAction>,
    },
    /// Where a move between previews of `item` (`ShellRequest::PreviewDrag`) is: `over`, the live
    /// preview under the pointer (any element's; none between them), and `at`, the pointer in
    /// `item`'s space (logical px), for edge scrolling (OV33). Sent when the drag starts and
    /// whenever either changes, at most once per Stage turn, newest only; a list scrolling under a
    /// still pointer changes `over` (stage DS-81).
    PreviewDrag {
        item: ItemId,
        over: Option<crate::drag::PreviewAt>,
        at: [f32; 2],
    },
    /// The move between previews of `item` that carried element `carry` ended, exactly once per
    /// `ShellRequest::PreviewDrag`. `moved`: released over this preview of another workspace, and
    /// the move was asked of the Program, which may still refuse it (`CommandRefused` with
    /// `command::PREVIEW_MOVE`). `None`: released between previews or over `carry`'s own
    /// workspace, cancelled (`Escape`, the output resized, its canvas switched workspace, another
    /// element took the keyboard, `carry` or `item` went or hid), or not honoured (no press held).
    /// The follower is hidden (stage DS-81).
    PreviewDragEnded {
        item: ItemId,
        carry: ItemId,
        moved: Option<crate::drag::PreviewAt>,
    },
    /// The check of an effect's program finished (F5, `04c` C8; the 3D workstream's W-76; stage
    /// DS-83): `effect` is the effect as the Program names it (its record) and `revision` the
    /// source checked, as `effects::source_revision` names it (a hash of the text, so an editor
    /// showing that text recognises it). No `diagnostics`: the program passed and runs once its first
    /// image is ready. Otherwise every finding, each with its line and column where known; a program
    /// shown before keeps running. Content hands it to the components: the code editor showing that
    /// revision of the effect's source marks the lines, and drops a report for an older revision.
    EffectChecked {
        effect: u64,
        revision: u64,
        diagnostics: Vec<crate::effects::EffectDiagnostic>,
    },
    /// A compact group — a tile of workspace `workspace` with several members, one shown, as tabs
    /// (`05m` §3; stage DS-87): its members in order and the index of the one shown. Sent when a
    /// group forms and whenever its members, their order or the shown one change; `members` empty:
    /// the group ended (a tab strip placed for it is hidden, with `PopupDismissed`). `group` names
    /// it while it lasts. For the element that shows the tabs (`ShellRequest::TabStrip`); the
    /// group works without one.
    TileGroup {
        workspace: u8,
        group: u32,
        members: Vec<Placed>,
        active: u32,
    },
    /// The most-recently-used switcher's session (stage DS-89).
    Switcher(SwitcherEvent),
    /// The scratch items (stage DS-88): every element and program window marked as
    /// scratch, in the order they are called. Sent when one is marked or unmarked by any path (a
    /// command, a chord, an undo, a load) and when a marked one goes. For the element that lists
    /// them ("Show a scratch item here"); scratch items work without one.
    Scratch { items: Vec<Placed> },
    /// What the Stage holds of the placement of the element Content follows
    /// (`ShellRequest::Subject`): its saved flags (`lince_scene::PlacementFlags`), whether it or
    /// another selected element is in a group, and whether every selected element is in its group.
    Subject {
        item: ItemId,
        flags: u32,
        grouped: bool,
        one_group: bool,
    },
}

/// Where a value drag is (`UiEvent::Value`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValuePhase {
    Begin,
    Move,
    End,
}

/// What an input method sends to a native field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    /// Text being composed: shown in place, not yet part of the field. `cursor` is a byte range
    /// in `text`; `None` hides the caret.
    Preedit {
        text: Box<str>,
        cursor: Option<(u32, u32)>,
    },
    /// Text to insert at the caret, replacing any preedit (`insert_text`, R9).
    Commit { text: Box<str> },
    /// Delete `before` bytes before and `after` bytes after the caret.
    DeleteSurrounding { before: u32, after: u32 },
}

/// What an assistive technology asks of a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessAction {
    Click,
    Focus,
    Blur,
    SetValue(Box<str>),
    ScrollIntoView,
}

/// Stage → Content, through the free ring: things whose last frame has completed (G5). Not a
/// wake-up source; Content picks them up at the start of its next turn. The Stage frees no
/// memory of Content's on its own thread: lists and maps come back here to be dropped.
#[derive(Debug)]
#[non_exhaustive]
pub enum FreeMsg {
    /// An arena range no frame draws any more, with the glyph list of its chunk.
    Chunk {
        range: ArenaRange,
        glyph_uses: Option<GlyphUses>,
    },
    /// An inner-node slot no frame reads any more.
    Inner(u32),
    /// A clip slot no frame reads any more.
    Clip(u32),
    /// An image surface slot no frame samples any more; its texture is gone.
    Surface(u32),
    /// A hit map that was replaced and that no output still tests against.
    Hit(Arc<HitMap>),
    /// An applied transaction, emptied, for reuse.
    Txn(Box<Txn>),
}
