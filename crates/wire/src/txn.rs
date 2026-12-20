//! Content → Stage: transactions (design: `02b` §4.1 `Txn`, `04c` C2.3, C3, C12.1–C12.2;
//! DECISIONS.md D-31, D-45 of the Stage).
//!
//! A transaction is applied whole, between two frames: an item is never shown with chunks from
//! one layout and tables from another, and a hit map is swapped with the chunks it describes
//! (N1).

use crate::cards::{AreaDef, Arrangement, SpawnMode, SpawnRow};
use crate::event::{ItemId, WindowId};
use crate::geom::Rect;
use crate::gpu::{ArenaRange, GlyphUses, StyleId};
use crate::hit::HitMap;
use crate::time::{InputSeq, Ns};
use std::sync::Arc;

/// Index of a font face in the process's font database.
pub type FaceId = u16;

/// One atomic change of content.
#[derive(Debug, Default)]
pub struct Txn {
    /// Content's turn counter.
    pub turn: u64,
    /// Newest input whose effects are included. Input that changed nothing is still acknowledged
    /// by a transaction that only raises this.
    pub covers_input: InputSeq,
    pub items: Vec<ItemUpdate>,
    pub shell: Vec<ShellRequest>,
    /// Append-only table entries this transaction is the first to use, so the Stage can ask
    /// workers for rasters without touching font data.
    pub font_defs: Vec<FontDef>,
    pub glyph_defs: Vec<GlyphDef>,
    /// Content's native keyboard focus changed inside native content: the item that now holds
    /// it (`Some(None)`: no native item). The Stage's focus record follows (C12.2).
    pub focused: Option<Option<ItemId>>,
    /// Focus leaves native content (a program window, the previous target). See
    /// [`FocusChange`].
    pub focus_change: Option<FocusChange>,
    /// The input-method state of the focused native field changed: `Some(Some(state))`
    /// activates or updates the input method, `Some(None)` deactivates it (no native field has
    /// focus).
    pub ime: Option<Option<ImeState>>,
    /// Clicks of assistive technology Content's core ran this turn, as it resolved them from the
    /// accessibility bridge (the AccessKit adapter's actions): the item and the node, in order.
    /// Filled only by Content's core, never through `World`, so no component can write it: the
    /// Stage takes a click on an open file picker's `hit_flags::PICK` control as a confirm gesture,
    /// as a click released on it (stage DS-47). Applied before the transaction's shell requests.
    pub access: Vec<(ItemId, crate::hit::NodeRef)>,
    /// `Tab` (or `Shift+Tab`) passed the last (first) focusable control of an item in this turn:
    /// the keyboard leaves the item, and the Stage moves it to the next (previous) element in
    /// reading order, telling Content where to land with `UiEvent::FocusEnter` (`05d` §14; stage
    /// DS-58). Content does not wrap inside the item.
    pub tab_out: Option<TabOut>,
}

/// Where `Tab` left an item's controls (`Txn::tab_out`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabOut {
    pub item: ItemId,
    /// `Shift+Tab`: past the first control, towards the previous element.
    pub back: bool,
    /// The `Tab` key's input sequence.
    pub seq: InputSeq,
}

/// What the input method needs to know about the focused native field (02e §10.2, R10).
#[derive(Clone, Debug, PartialEq)]
pub struct ImeState {
    pub item: ItemId,
    /// Inner-node slot the caret rectangle lives in (a scroll content node, a row), or 0 for the
    /// item's own space. The Stage maps it to output coordinates through the node, so the
    /// rectangle stays right while the Stage scrolls.
    pub node: u32,
    /// x, y, w, h of the caret in that space, logical px.
    pub caret: [f32; 4],
    /// The field's text with the caret and anchor byte offsets. `None` for a secret field: the
    /// input method is given no surrounding text (R10).
    pub surrounding: Option<(Arc<str>, u32, u32)>,
    pub multiline: bool,
    pub secret: bool,
}

impl Txn {
    /// Empties the transaction for reuse, keeping its allocations.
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

    /// Whether the transaction changes nothing (it may still acknowledge input).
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

/// Focus leaving native content, decided by Content (C12.2). `at_seq` is the last input Content
/// handled under the old focus; Content acts on no native key, button or scroll after it until
/// focus returns. The Stage re-delivers the input it had already sent with a later sequence to the
/// new target, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusChange {
    pub to: FocusRequest,
    pub at_seq: InputSeq,
}

/// Where focus goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusRequest {
    Item(ItemId),
    Window(WindowId),
    /// The target that had focus before the current native item took it.
    Previous,
    None,
}

/// The vertical ink extent of a live chunk in one inner node under one clip.
/// The slot is in the final order, after this update's inserts and removals.
#[derive(Clone, Copy, Debug)]
pub struct ChunkBand {
    pub slot: u32,
    pub range: ArenaRange,
    pub node: u32,
    pub clip: u32,
    pub top: f32,
    pub bottom: f32,
}

/// Changes to one item.
#[derive(Debug, Default)]
pub struct ItemUpdate {
    pub item: ItemId,
    pub chunks: Vec<ChunkPatch>,
    /// Optional bounds for skipping whole rows outside a scroll viewport.
    pub bands: Vec<ChunkBand>,
    pub props: Vec<PropPatch>,
    /// `Some(x)` replaces the item's opaque rectangle (item-local) by `x`.
    pub opaque: Option<Option<Rect>>,
    /// `Some(map)` replaces the item's hit regions; swapped together with the chunks of this
    /// update. The Stage keeps the two newest maps and tests a press against the one whose
    /// content has reached that screen (C12.3).
    pub hit: Option<Arc<HitMap>>,
    /// The `Configure` serial this content was laid out for; 0 before any.
    pub size_serial: u32,
    /// The content grew or shrank by itself (its natural size changed), logical px.
    pub natural: Option<[f32; 2]>,
}

/// A change to an item's chunk list. Ranges are in Content's arena blocks, fully written before
/// the transaction is pushed; the replaced range comes back through the free ring.
#[derive(Debug)]
pub enum ChunkPatch {
    /// Sets or replaces the summary chunk (frame plus title, C3).
    Summary {
        range: ArenaRange,
        bounds: Rect,
        flags: u32,
        glyph_uses: Option<GlyphUses>,
    },
    /// Replaces Live chunk `slot`; the chunk count is unchanged (the Stage patches one command).
    Replace {
        slot: u32,
        range: ArenaRange,
        bounds: Rect,
        flags: u32,
        glyph_uses: Option<GlyphUses>,
    },
    /// Inserts a Live chunk at `at`.
    Insert {
        at: u32,
        range: ArenaRange,
        bounds: Rect,
        flags: u32,
        glyph_uses: Option<GlyphUses>,
    },
    /// Removes Live chunk `slot`.
    Remove { slot: u32 },
}

/// A change to an item's inner nodes and clips. Content allocates the slot (at or above the
/// fixed boundary of [`crate::gpu::slots`]), writes that number into the prims it encodes, and
/// describes the node here; the Stage composes the transform with the node's parents, sets the
/// owning root and writes the table entry (C2.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropPatch {
    /// A new inner node under `parent` (an inner slot of the same item, or [`crate::gpu::NONE`]
    /// for the item's own space): `xf` is the 2×3 affine node-local → parent-local, column major
    /// `[c0.x, c0.y, c1.x, c1.y, t.x, t.y]`; `flags` from [`crate::gpu::inner_flags`]. A parent is
    /// added before its children (in the same or an earlier transaction).
    Add {
        slot: u32,
        parent: u32,
        xf: [f32; 6],
        flags: u32,
        opacity: f32,
    },
    /// New local transform of an existing node.
    SetLocal {
        slot: u32,
        xf: [f32; 6],
    },
    /// The Stage turns node `slot` at a constant rate (stage DS-94): at time `t` its local
    /// transform is `xf` — the transform at `epoch`, as [`PropPatch::SetLocal`]'s — turned by
    /// `rate` × (`t` − `epoch`) radians about `pivot` (in the parent node's space; a positive
    /// angle turns x towards y, clockwise on a screen whose y grows downwards). `epoch` is on the
    /// clock both threads read ([`crate::time::now_ns`]) and may lie in the past or the future.
    ///
    /// The Stage writes the node, and composes a frame, only when a point `radius` px from the
    /// pivot (in the parent node's space) would have moved `step_px` device pixels since the last
    /// write on a view that shows the item at Live, and no more often than that view's output
    /// refreshes; nothing runs between two writes, and nothing while no view shows the item — it
    /// has the angle of now in the frame that shows it again. The angle is computed from the
    /// rate and the time each time, never accumulated. Hit regions in the node turn with it.
    /// `upright`: only the node's origin goes round the pivot and its axes stay `xf`'s, so what it
    /// holds is never drawn turned (a dial's labels: nodes beside the dial with its rate, epoch
    /// and radius are written in the dial's turn and are always exactly upright).
    /// A `rate` of 0 (or one that is no number) leaves the node at `xf`. A later `SetLocal`,
    /// `Spin` or `Remove` of the slot replaces it.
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
    /// The Stage eases node `slot` to its place (stage DS-131): its local transform goes from
    /// `from` to `to` (each as [`PropPatch::SetLocal`]'s) and its opacity from `opacity[0]` to
    /// `opacity[1]`, on a critically damped spring of frequency `omega` (per second, 1–120) that
    /// starts at rest at `epoch`, on the clock both threads read ([`crate::time::now_ns`]); the
    /// transform is weighed entry by entry, so a move and a uniform scale about a point are
    /// exact. `reach`: how far outside its item's box the node's content may show on the way,
    /// px of the item (the Stage damages that much).
    ///
    /// The Stage writes the node at most once per refresh of an output that shows the item,
    /// from the clock each time; nothing is encoded again, nothing runs once it has arrived,
    /// and a node nobody can see takes its end at once. A later `SetLocal`, `Spin`, `Ease` or
    /// `Remove` of the slot replaces it; the node keeps `opacity[1]` afterwards.
    Ease {
        slot: u32,
        from: [f32; 6],
        to: [f32; 6],
        opacity: [f32; 2],
        omega: f32,
        epoch: Ns,
        reach: f32,
    },
    /// New opacity of an existing node.
    SetOpacity {
        slot: u32,
        opacity: f32,
    },
    Remove {
        slot: u32,
    },
    /// An item-level clip: a rectangle (x, y, w, h) in the space of inner node `node`, with
    /// corner radii (top-left, top-right, bottom-right, bottom-left). `parent`: the clip around
    /// it (0: none) — a box that clips inside a scroll area names the area's viewport — so what
    /// it cuts is also cut by every clip further out. Sent again for the same slot to give it
    /// another parent.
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
    /// Makes node `slot` the content of a Stage-owned scroller (02c §6.2, L4): its translation is
    /// its local one minus the scroll offset, which the Stage owns, clamps to
    /// `[0, content − viewport size]`, quantises to device pixels and changes for the wheel over
    /// `viewport` (x, y, w, h in the parent node's space). `content` is the scrollable size.
    /// Sent again to change the viewport or the content size.
    Scroll {
        slot: u32,
        viewport: [f32; 4],
        content: [f32; 2],
    },
    /// Where content chunks of the scroller exist (x, y, w, h in content space). Outside it the
    /// Stage shows the item's background while scrolling and never waits for Content.
    ScrollPainted {
        slot: u32,
        rect: [f32; 4],
    },
    /// The content grew by `delta` at content y `at` (rows inserted above or below): if `at` is
    /// above the offset, the offset moves by `delta`, so what is on screen stays put (anchoring).
    ScrollAdjust {
        slot: u32,
        at: f32,
        delta: f32,
    },
    /// Keep the scroller at the end of its content as the content grows (a log, a chat).
    ScrollStickEnd {
        slot: u32,
        on: bool,
    },
    /// Bring this content rectangle into view with the smallest move.
    ScrollTo {
        slot: u32,
        rect: [f32; 4],
    },
}

/// A relation arrow of a data-bound view: one `Edge` prim between the boxes of two items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSpec {
    pub a: ItemId,
    pub b: ItemId,
    pub style: StyleId,
    /// Premultiplied literal.
    pub colour: u32,
    /// `prim_flags::ARROW_A | ARROW_B`.
    pub flags: u32,
}

/// Requests to the Stage's shell.
#[derive(Debug)]
#[non_exhaustive]
pub enum ShellRequest {
    /// Replaces the edge set owned by item `owner` (a relation view). The edges are drawn in
    /// the owner's workspace, under the items.
    SetEdges {
        owner: ItemId,
        edges: Vec<EdgeSpec>,
    },
    /// Replaces the overlay shapes owned by item `owner` (render's DR-101: a relation's names on
    /// its arrows, Inspection's marks), drawn in workspace `workspace` — `None`: the workspace of
    /// the first item the shapes name, else the owner's. An empty list takes them away.
    SetOverlay {
        owner: ItemId,
        workspace: Option<u8>,
        shapes: Vec<crate::overlay::OverlayShape>,
    },
    /// Content's arena is full: answered by [`crate::UiEvent::Block`].
    NeedBlock,
    /// A picture for image slot `slot` (at or above `slots::SURFACE`): premultiplied RGBA8,
    /// sRGB-encoded, rows of `width × 4` bytes, `height` rows. `Image` prims that name the slot
    /// draw nothing until the texture is ready, then the Stage damages them.
    Image {
        slot: u32,
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
    },
    /// The image of `slot` is no longer used; the slot comes back as [`crate::FreeMsg::Surface`].
    DropImage {
        slot: u32,
    },
    /// Replace the World picture of an embedded view. DropImage releases its layer.
    ScaleView {
        slot: u32,
        view: std::sync::Arc<crate::scale::ScaleView>,
        timing: Option<std::sync::Arc<crate::scale::ScaleDeadline>>,
    },
    /// The frames of a media stream are shown in image slot `slot` from now on (a slot Content
    /// allocated, at or above `slots::SURFACE`, named by `Image` prims as a picture's is): the
    /// Stage takes the frame to show from `source` at each latch, by the source's clock, and
    /// tells the producer whether anything shows the slot. `DropImage` ends it; a second
    /// `Stream` for the slot replaces the first.
    Stream {
        slot: u32,
        source: crate::media::StreamSource,
    },
    /// Image slot `slot` shows the images of a shader effect from now on (render's DR-94: a live
    /// preview inside an item, where `Image` prims name the slot): `source` is the program the
    /// Stage checks (`fn shade(uv: vec2<f32>, t: f32) -> vec4<f32>`, or for a volume
    /// `fn shade(p: vec3<f32>, t: f32) -> vec4<f32>`), `steps` the volume's march (16, 32 or 64;
    /// 0: a flat effect), `size` the preview's box in logical px (the image is sized from it and
    /// the view's scale), `frozen` one image and no more. `item` is the item whose chunks name
    /// the slot; with `report`, Content hears the check's findings (`UiEvent::EffectChecked`).
    /// `DropImage` ends it; a second request for the slot changes its program. Taken only behind
    /// the Stage's gate of unvalidated GPU paths (`crate::unvalidated`, `embedded-effect`).
    EffectPreview {
        slot: u32,
        item: ItemId,
        source: Box<str>,
        steps: u32,
        size: [f32; 2],
        frozen: bool,
        report: Option<(u64, u64)>,
    },
    /// Content decided that a press on `node` became a drag (5 px of travel): the item follows
    /// the pointer until the release (`Grab::ContentDrag`).
    StartDrag {
        item: ItemId,
    },
    /// A native copy or cut: native content holds the clipboard as Content's `id`, offering it
    /// as `mimes` to programs and to native elements alike. Whoever pastes it asks for the data
    /// with `UiEvent::SelectionRequest { id, mime }` (stage DS-90).
    SetSelection {
        id: u32,
        mimes: Vec<Box<str>>,
    },
    /// The data of selection `id` as `mime`, answering one `SelectionRequest` (the one that has
    /// waited longest for that id and type): a worker writes it to the pipe of the program that
    /// pasted, or it comes back as the `UiEvent::Paste` of the native element that did. A request
    /// not answered within 2 s is given up (the program reads an empty pipe, the element an empty
    /// paste).
    SelectionData {
        id: u32,
        mime: Box<str>,
        data: Arc<[u8]>,
    },
    /// Paste into native item `item` for input `seq` (Ctrl+V in a field, a "Paste image"
    /// button): the clipboard as the first of `mimes` — in the order preferred, compared without
    /// case — that its owner offers; no type named means text (`text/plain;charset=utf-8`,
    /// `text/plain`, `UTF8_STRING`, `STRING`, `TEXT`). Answered exactly once with
    /// `UiEvent::Paste { seq, item, mime, data }`, `mime` as this request named it; with an empty
    /// `mime` and no data when the clipboard is empty or offers none of the types, its owner does
    /// not answer in time, or the data passes 64 MiB. A program's data is read through a pipe on a
    /// worker, never on the Stage thread; native content's comes from Content itself, with no pipe
    /// (stage DS-90).
    Paste {
        item: ItemId,
        seq: InputSeq,
        mimes: Vec<Box<str>>,
    },
    /// Cards for result rows of `owner` (`crate::cards`): a placement per row, answered by
    /// `UiEvent::Spawned` with the new items, then `Configure` and `Demand` per item.
    Spawn {
        owner: ItemId,
        batch: u32,
        rows: Vec<SpawnRow>,
        mode: SpawnMode,
    },
    /// Rows that left the result: their cards go.
    Despawn {
        owner: ItemId,
        keys: Vec<u64>,
    },
    /// New order and groups of rows already spawned: `(key, order, group)`.
    Reorder {
        owner: ItemId,
        rows: Vec<(u64, u32, [u32; 2])>,
    },
    /// How the owner's cards are laid out from now on.
    Arrange {
        owner: ItemId,
        arrangement: Arrangement,
    },
    /// A dormant card's stored summary changed (`05f` §11).
    SetSummary {
        item: ItemId,
        title: Arc<str>,
        colour: u32,
    },
    /// The Areas inside `owner`, replaced whole; each is answered by `UiEvent::AreaOf`.
    Areas {
        owner: ItemId,
        areas: Vec<AreaDef>,
    },
    /// A drawn Kanban column whose materialized cards inhabit its oriented face.
    KanbanArea {
        owner: ItemId,
        area: Box<AreaDef>,
        exclude_right_edge: bool,
        oriented: bool,
    },
    /// Shorthand of `Pin` (when the element is not pinned yet), `Fill { Some(rect) }` and
    /// `Layer`; `output` is not used: an element fills the screen of the output that shows its
    /// workspace. Kept until Content's callers move to the three requests.
    Cover {
        item: ItemId,
        output: u8,
        rect: crate::screen::CoverRect,
        layer: u8,
    },
    /// When an element is shown (any element, `05u` #38).
    Visible {
        item: ItemId,
        visible: crate::screen::Visible,
    },
    /// Shown while the pointer is over `trigger` or the item's regions, hidden `hide_ms` after it
    /// leaves both; kept while edit mode is on or keyboard focus is on the item or the trigger
    /// (the corner toolbar). Replaces the item's `Visible` rule, and a `Visible` replaces it.
    Reveal {
        item: ItemId,
        trigger: ItemId,
        hide_ms: u32,
    },
    /// Places item `popup` against a control of `anchor` (inner slot `slot`, `rect` in its space,
    /// as the control's hit region names it), following it while it moves.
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
    /// Edit mode on or off; answered with `UiEvent::Mode` (also when the Stage changes it).
    SetEditMode(bool),
    /// Hides a shown item and gives keyboard focus back to what had it before.
    Dismiss {
        item: ItemId,
    },
    /// A modal item (dialog, Overview) takes the keys (`05d` §6 step 5) while `on`.
    Modal {
        item: ItemId,
        on: bool,
    },
    /// The item takes every key first (`05d` §6 step 1, the shortcut editor) while `on`.
    CaptureKeys {
        item: ItemId,
        on: bool,
    },
    /// Places an element Content declares itself, with no round trip: `item` is an id of a
    /// [`crate::UiEvent::ItemBlock`] grant; its placement is made in `workspace`, centred at
    /// `pose`, `size` logical px (its size serial is 1: Content lays it out for `size` and states
    /// serial 1, no `Configure` comes for it), stacked by `layer` ([`crate::screen::layer`]; 0 for
    /// the canvas), shown. Shell requests are applied before the transaction's item updates, so
    /// the same transaction carries its content and the requests that pin, anchor or show it.
    /// Declaring an id again places the same element anew (pose, size, workspace, layer) and
    /// shows it: keep the ids of closed popups for the next ones rather than taking fresh ones.
    /// An id that was never granted is ignored.
    Declare {
        item: ItemId,
        workspace: u8,
        pose: crate::dynamics::Pose,
        size: [f32; 2],
        layer: u8,
    },
    /// [`ShellRequest::Declare`] in the workspace element `beside` is in (a question over the
    /// output that shows the element it is about); `workspace` when `beside` has no placement.
    DeclareBeside {
        item: ItemId,
        beside: ItemId,
        workspace: u8,
        pose: crate::dynamics::Pose,
        size: [f32; 2],
        layer: u8,
    },
    /// Pins an element to the screen (`Some`: drawn in the screen layer of the output that shows
    /// its workspace, placed by the pin, not scaled by the canvas) or lets it go back to the canvas
    /// (`None`: at the world point under where it shows). Applied, not saved: the element's UI
    /// saves the scene's `Pin` itself; the Stage saves only its own gestures (`05u` #38).
    Pin {
        item: ItemId,
        pin: Option<crate::screen::ScreenPin>,
    },
    /// The element's box fills the usable rectangle or the whole output of its screen, with a
    /// `Configure` on every change (`Some` pins it first if it is not pinned); `None` lets its
    /// box be its own again.
    Fill {
        item: ItemId,
        fill: Option<crate::screen::CoverRect>,
    },
    /// The element's stacking layer ([`crate::screen::layer`]): above every element of a lower
    /// layer in its workspace (or in its screen), below every element of a higher one.
    Layer {
        item: ItemId,
        layer: u8,
    },
    /// A camera action on the canvas that shows element `item`: the canvas of its workspace, or,
    /// for an element pinned to the screen, the canvas under that screen (`05u` #38: an element
    /// does not know its output; the Stage finds it).
    Camera {
        item: ItemId,
        op: crate::screen::CameraOp,
    },
    /// The influence report of element `item` (`05z` §3): the Stage asks Dynamics for the body at
    /// the item's placement ([`crate::DynCmd::Explain`]), which answers Content with
    /// [`crate::DynContentEvent::Influence`] naming `query`; no lines for an item that is no body.
    Explain {
        item: ItemId,
        query: u32,
    },
    /// Shows element `item` as the tooltip of control `node` of `anchor` (`slot` and `rect` as
    /// its hit region names it): in the screen layer of the output that shows the control,
    /// centred above it by [`crate::screen::place_tooltip`] and following it, in the tooltip
    /// layer. The Stage hides it — and sends `UiEvent::Tooltip { on: false }` for the control —
    /// on any press, when the pointer leaves the control, when the control's element hides, and
    /// [`crate::screen::TOOLTIP_NS`] after it was shown unless `anchored`; a new request for the
    /// same tooltip starts the time again. It never takes the pointer: give it no regions.
    Tooltip {
        item: ItemId,
        anchor: ItemId,
        node: crate::hit::NodeRef,
        slot: u32,
        rect: [f32; 4],
        size: [f32; 2],
        anchored: bool,
    },
    /// Wake Content once, with `UiEvent::Frame`, when an output that shows `item` at Live has
    /// presented a frame: the moment to take what changed outside a turn (a terminal's emulator
    /// wrote) and draw it, at the display's rate and no faster. Held while no output shows the item
    /// (hidden, below Live on every view, occluded) and answered once one does. A second request
    /// before the answer is the same request. A request for an item that goes away is dropped.
    ///
    /// The Stage answers at once when the output has not answered the item for its newest vblank
    /// yet (an idle output: Content draws in time for the next one), else at the output's next
    /// presented vblank; at most once per vblank (stage DS-34).
    FrameRequest {
        item: ItemId,
    },
    /// Report the actual presentation of the transaction carrying this
    /// update. Unlike a pacing callback, a prior vblank cannot answer it.
    /// `stamp` is the Content owner's identity for the update.
    WatchPresentation {
        item: ItemId,
        stamp: u64,
    },
    /// The user removed these elements (the delete dialog's Delete, an element's own close). The
    /// Stage hides their placements for good: out of drawing, hit testing, keyboard focus,
    /// reveals, popups, tooltips, the selection, frame callbacks and Dynamics; a removed owner's
    /// cards go with it. It saves one batch with `RemovePlacement` for each saved placement, as one
    /// undo group (J-21). Content frees its own rows. An id with no placement, or one removed
    /// already, is ignored (stage DS-36).
    Remove {
        items: Vec<ItemId>,
    },
    /// Runs a Stage command ([`crate::screen::command`]) as its key binding would, for a button or
    /// the palette: `DELETE_SELECTION` gathers the selection and answers
    /// `UiEvent::DeleteRequest`. A command the Stage does not run is ignored (stage DS-35).
    Command {
        command: u32,
    },
    /// The tutorial's cut-out (`05ac` §8): the output that shows control `rect` of inner slot
    /// `slot` of item `anchor` (as its hit region names it) is dimmed except over what shows of the
    /// control — cut by its clip, its view and the output — following it every turn (pans, drags,
    /// scrolls), at the bottom of the tutorial layer: above every element of a lower layer, below
    /// the tutorial's own elements and the call UI. The dim takes no input. While nothing of the
    /// control shows there is no dim. `None` takes it away; a new target replaces the old
    /// (stage DS-41).
    Highlight {
        target: Option<(ItemId, u32, [f32; 4])>,
    },
    /// Hides every tooltip shown (`Tooltip`), as a press does: the one of the control under the
    /// pointer comes back only once the pointer has left the control and returned. Content asked,
    /// so no `UiEvent::Tooltip { on: false }` comes back (stage DS-41).
    HideTooltip,
    /// Content opened the interface's file picker, element `picker`, for component `requester`
    /// (`05u` #40): `name` is the requester as Content's registry names it, for the picker to show
    /// who asks and for what ("Code editor wants to read and write a file"); `keep` asks that a
    /// requester pinned to the screen keep the grant across restarts. Until `FilePickerClosed` the
    /// Stage keeps the picker in the screen layer of the output that shows the requester (pinned
    /// at its centre unless pinned already), above every other element but the call UI, opaque to
    /// the pointer over its whole box, and taking the keys (stage DS-42).
    FilePicker {
        picker: ItemId,
        requester: ItemId,
        name: Box<str>,
        mode: crate::files::FileMode,
        scope: crate::files::FileScope,
        keep: bool,
    },
    /// What the user chose in picker `picker`. Honoured only within
    /// [`crate::files::PICK_WINDOW_NS`] of a confirm gesture the Stage saw on that picker — a
    /// click on one of its [`crate::hit_flags::PICK`] regions, or `Return` while it takes the keys
    /// — and once per gesture; the Program then mints the grants and the requester hears
    /// `UiEvent::FileGranted` or `FileRefused`. The requester never sees the paths.
    FilePicked {
        picker: ItemId,
        paths: Vec<std::path::PathBuf>,
    },
    /// Picker `picker` closed (done or cancelled): its session ends.
    FilePickerClosed {
        picker: ItemId,
    },
    /// Content's press on control `node` of `item` became a drag of content that may leave the
    /// canvas (Content's 5 px rule): programs the drag passes over are offered `offer`. Honoured
    /// only while the Stage still holds that press's implicit grab — a drag the user is really
    /// doing; the press then ends for Content as a `Cancel`, and the pointer drives the drag as it
    /// drives a program's (stage DS-14, DS-43). Content hears `UiEvent::DragOutEnded` at its end.
    DragOut {
        item: ItemId,
        node: crate::hit::NodeRef,
        offer: Vec<crate::drag::DragData>,
        actions: crate::drag::DragActions,
    },
    /// Temporarily reposition a live pinned panel. None restores its previous pin.
    TrialHud {
        owner: ItemId,
        panel: Option<ItemId>,
    },
    /// Mount a program on a room surface facing the current camera (zero),
    /// rotate it in 15-degree steps, or restore its previous pose (None).
    MountWindow {
        window: WindowId,
        turn: Option<i8>,
    },
    /// The user confirmed closing these program windows (the delete dialog's Delete for the
    /// windows of `UiEvent::DeleteRequest`): each program is asked to close; it may ask to save
    /// first, and its window goes when it unmaps. An unmapped window is ignored (stage DS-48).
    CloseWindows {
        windows: Vec<WindowId>,
    },
    /// The tutorial's Assisted gating (TU26–TU28; stage DS-52). While `Some`, only these elements
    /// take presses — a listed element with a node only on that node — and anywhere a region
    /// flagged [`crate::hit_flags::NAVIGATE`], a scroller, a pan of the canvas, a zoom and program
    /// windows; everything else is swallowed whole (no press, no gesture, no selection). Keyboard
    /// focus on an unlisted element is cleared, and the selection keeps only listed elements.
    /// `None` lifts it.
    Gate {
        allow: Option<Vec<(ItemId, Option<crate::hit::NodeRef>)>>,
    },
    /// Places element `item` against program window `window` (any element, `05u` #38): the point
    /// at fraction `anchor` of the element's box sits at fraction `anchor` of the window's box as
    /// the window shows on its output, plus `offset` logical px (as
    /// [`crate::screen::ScreenPin`] places an element in the usable rectangle), the box kept
    /// inside that output. Anchor `[0.5, 0]` with offset `[0, -h / 2]` centres an element `h` px
    /// tall on the window's top edge. The element keeps its own size and stacking layer and is
    /// drawn in the screen layer of the output that shows the window, above the canvas and not
    /// scaled by it. It follows the window as it moves and resizes and as the canvas under it pans
    /// and zooms, and hides while the window is hidden. When the window unmaps — or the request
    /// names no mapped window — the pin is dropped and the element hidden: Content hears
    /// [`crate::UiEvent::PopupDismissed`] for it, as for a popup the Stage closed. A `Pin`, `Fill`,
    /// `Popup`, `Tooltip` or another `PinToWindow` of the element replaces it (`Pin` with `None`
    /// lets it go back to the canvas); a drag of it in edit mode moves it against the window. Not
    /// saved: the scene keeps no pin to a window. Nothing runs for a pin while its window and the
    /// views that show it stay still (stage DS-74).
    PinToWindow {
        item: ItemId,
        window: WindowId,
        anchor: [f32; 2],
        offset: [f32; 2],
    },
    /// A live preview of canvas workspace `workspace` in the rectangle `rect` of inner slot `slot`
    /// of element `item` (as a hit region names them), cut by clip slot `clip` (0: none):
    /// Overview's card (`05ac` §3, `05t` §8). The Stage shows it with a view of the workspace
    /// fitted into the rectangle (its whole content with a margin, fitted again when the
    /// rectangle's size changes; rows that move, move in it), drawn over the element where the
    /// element shows that rectangle, following it as it moves and scrolls, taken off while nothing
    /// of it shows and while the element is hidden. Nothing is built for it: its view asks Content
    /// for nothing (no `Demand`), so rows are drawn as they are (built content, summaries, the
    /// Stage's labelled boxes). It never takes the pointer: presses reach the element under it.
    /// `key` tells an element's previews apart; `workspace: None` takes that preview away; a
    /// removed element's previews go. Refused for a workspace the Stage does not have or a screen
    /// workspace (stage DS-76).
    Preview {
        item: ItemId,
        key: u32,
        slot: u32,
        rect: [f32; 4],
        clip: u32,
        workspace: Option<u8>,
    },
    /// Preview `key` of element `item` (`Preview`, sent before it) shows only `part` of its
    /// workspace (x, y, w, h in world units): fitted to it with no margin and never enlarged past
    /// zoom 1, and the rows it shows are built (asked of Content Live, whatever their scale), so
    /// it draws them as a canvas would (the store's miniatures of a gallery workspace's items).
    /// Ignored for a preview not asked for. Kept until the preview goes.
    PreviewPart {
        item: ItemId,
        key: u32,
        part: [f32; 4],
    },
    /// A workspace hole (render's DR-110; the old `topology/holes.rs`): the part `part` of
    /// element `item`'s box (x, y, w, h as fractions of the box, each 0 to 1) shows canvas
    /// workspace `workspace` behind the workspace the element is on — its background and its
    /// items, at the same world coordinates and zoom as the canvas around it, drawn below that
    /// canvas's own items. An item seen through it takes the pointer where nothing of the upper
    /// workspace does (never in edit mode); its empty background is the canvas above, as before.
    /// The Stage asks Content for the lower workspace's items there as for any shown item
    /// (`Demand`). `workspace: None` closes it; a removed element's hole goes. Refused for a
    /// workspace the Stage does not have, a screen workspace and the element's own workspace;
    /// not shown while the element is hidden or rotated, or its canvas is rotated or shown in 3D.
    Hole {
        item: ItemId,
        workspace: Option<u8>,
        part: [f32; 4],
    },
    /// Content's press on control `node` of `item` became a drag that moves element `carry` to
    /// the workspace of the live preview (`Preview`) it is released over: Overview's item button
    /// (`05ac` §3, OV24–OV32). Honoured only while the Stage holds that press's implicit grab —
    /// the press then ends for Content as a `Cancel`, so its release is no click. Until the drag
    /// ends the Stage shows element `follower`, if any (the floating card Content declared),
    /// pinned in the screen layer with its top-left 12 px below and right of the pointer, kept
    /// inside `item`'s box as it shows and moved in the frame the pointer moves; reports the
    /// preview under the pointer and where the pointer is ([`crate::UiEvent::PreviewDrag`]);
    /// takes `Escape`, which cancels the drag only. A release over a preview of another workspace
    /// asks the Program for the move, as "Move item to workspace N" does, under
    /// [`crate::screen::command::PREVIEW_MOVE`] (a refusal comes back as
    /// `UiEvent::CommandRefused` with it). Every request ends with exactly one
    /// [`crate::UiEvent::PreviewDragEnded`] — at once when it is not honoured — and the follower
    /// is hidden then (stage DS-81).
    PreviewDrag {
        item: ItemId,
        node: crate::hit::NodeRef,
        carry: ItemId,
        follower: Option<ItemId>,
    },
    /// Element `item` is the tab strip of compact group `group` (`UiEvent::TileGroup`; any
    /// element, `05u` #38): the Stage keeps it in a band `height` logical px tall (at most half the
    /// tile) at the top of the group's tile, as wide as the tile, in the group's workspace, the
    /// shown member taking the rest of the tile; it follows the tile and scrolls with the strip
    /// (nothing per frame), is hidden while the tile is not arranged, and when the group ends it
    /// is hidden for good and Content hears `UiEvent::PopupDismissed` for it. One strip per
    /// group: a new request replaces the old one's. A group the Stage does not have: ignored
    /// (stage DS-87).
    TabStrip {
        item: ItemId,
        group: u32,
        height: f32,
    },
    /// Joins tiles into one compact group (stage DS-87): each of `members` that is a tiled member
    /// of `into`'s workspace leaves its tile and joins `into`'s after the members it has, in the
    /// order given; that tile keeps showing the member it shows. One saved action. What is
    /// listed and is no tile of that workspace (floating, minimised, elsewhere, `into` itself) is
    /// skipped; a request that moves nothing saves nothing.
    JoinTile {
        members: Vec<crate::event::Placed>,
        into: crate::event::Placed,
    },
    /// Shows this element or program window and gives it the keyboard, as choosing it in the
    /// most-recently-used switcher does: a minimised one is shown again, a parked scratch item
    /// called, a compact group's member made the shown one, its workspace shown on the output with
    /// the pointer, its column scrolled into view, the camera following. For a tab, a switcher
    /// row, a dock or a window list (stage DS-89). An open switcher session ends with it.
    Activate {
        target: crate::event::Placed,
    },
    /// What is selected now in native content is the primary selection, as Content's `id` (of the
    /// same ids as `SetSelection`) offering `mimes`: a middle click in a program pastes it, the
    /// data asked for with `UiEvent::SelectionRequest`. No types: nothing is selected any more
    /// (stage DS-90).
    SetPrimary {
        id: u32,
        mimes: Vec<Box<str>>,
    },
    /// As `Paste`, from the primary selection: a middle click in a field.
    PastePrimary {
        item: ItemId,
        seq: InputSeq,
        mimes: Vec<Box<str>>,
    },
    /// The points of `owner`'s anchored cards (`Arrangement::Anchored`), replaced whole: each
    /// spawned card rests beside its point; a card with none is hidden, a point with no card waits
    /// for it. Sent again when points move in their node's space, not when the node itself moves
    /// (stage DS-93).
    CardAnchors {
        owner: ItemId,
        points: Vec<crate::cards::CardPoint>,
    },
    /// The Record element `item` shows (`None`: none any more): what a drawn Area's filter is
    /// asked about before its forces move the element (R44; stage DS-130). A card's Record comes
    /// with its `Spawn` row; this is for an element the user placed himself, such as a Record
    /// view. Kept by the Stage until the element is removed.
    ItemRecord {
        item: ItemId,
        record: Option<crate::dynamics::RecordKey>,
    },
    /// The selection becomes these elements (an element a component just made, as the old "Add square"
    /// selected its Area); ids with no placement are skipped.
    Select {
        items: Vec<ItemId>,
    },
    /// The element whose placement Content follows (Item controls, the item action bar), or none:
    /// the Stage answers with `UiEvent::Subject` at once and again whenever its flags or its group
    /// change, by any path.
    Subject {
        item: Option<ItemId>,
    },
}

/// A font instance the Stage must learn about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontDef {
    pub font_inst: u32,
    pub face: FaceId,
    /// Logical px per em.
    pub size: f32,
}

/// A glyph slot the Stage must learn about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphDef {
    pub slot: u32,
    pub face: FaceId,
    /// Glyph id in its face.
    pub gid: u16,
    /// Dense index among the used glyphs of the face.
    pub g_local: u32,
}
