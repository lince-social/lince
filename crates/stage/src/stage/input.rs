//! Input on the Stage: hit testing, presses, gestures, the wheel, focus and the camera that
//! follows it (design: `04c` C12, `02e` Part 10, `05d` §1–9, `05u` #34–#35).
//!
//! ```text
//! pointer event (output, device px)
//!   → the view under it → world point
//!   → hit test, top to bottom over the view's visible rows: a window, an item's region (its
//!     hit map of the content that reached this screen, C12.3; an item is transparent where it
//!     has no region), or the background
//!   → by mode: content press | pan | move | resize | select (input::gesture)
//!   → ordered events (keys, buttons, scrolls) through the router (input::route): to Content as
//!     UiEvent, to programs as ProgramInput, held behind unanswered native input when they cross
//! ```

use super::Stage;
use crate::host::Host;
use crate::host::{CursorImage, CursorUpdate, HostConstraint, HostEvent, OutputDesc};
use crate::input::InputClass;
use crate::input::camera::{Slide, WHEEL_KEEP_NS, wheel_zoom};
use crate::input::gesture::{self, Gesture, Mode, Under};
use crate::input::held::{HeldBack, HeldKey, HeldOld};
use crate::input::hits::ItemHits;
use crate::input::keyboard::{KEY_ESCAPE, Keyboard, KeymapError};
#[cfg(feature = "measure")]
use crate::input::latency::{InputTrace, TRACES, Traced};
use crate::input::programs::confine;
pub use crate::input::programs::{PadGesture, PointerConstraint, TouchPhase};
pub use crate::input::route::Target;
use crate::input::route::{Delivery, Ordered, Router};
use crate::shell::placements::{ContentRef, Row};
use crate::shell::view::Lod;
use crate::time::{Ns, now_ns};
use lince_wire::{
    CursorShape, FocusRequest, HitMap, ImeState, InputSeq, ItemId, Mods, NodeRef, PenSample,
    PointerKind, PointerSource, UiEvent, WindowId, button, hit_flags,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Where a scroll comes from (`wl_pointer.axis_source`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AxisSource {
    /// A mouse wheel, in steps.
    #[default]
    Wheel,
    /// Fingers on a touchpad: continuous, with a stop when they lift.
    Finger,
    /// A continuous device without a stop (a trackpoint's scroll button).
    Continuous,
    /// A wheel tilted sideways.
    WheelTilt,
}

/// One scroll frame, both axes, as the device reported it (`wl_pointer.frame` with its axis
/// events). Positive values scroll right and down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AxisFrame {
    pub source: AxisSource,
    /// Distance in logical px (already inverted by the device's settings under natural
    /// scrolling).
    pub delta: [f32; 2],
    /// Wheel steps: `v120 / 120`, fractional for high-resolution wheels; 0 for fingers and
    /// continuous sources.
    pub steps: [f32; 2],
    /// The scroll stopped on this axis (fingers lifted): kinetic scrolling may start.
    pub stop: [bool; 2],
    /// Natural scrolling is on: the content follows the fingers (`axis_relative_direction`).
    pub inverted: bool,
}

impl AxisFrame {
    /// Logical px a wheel step stands for when a frame has no steps (and the delta of
    /// [`PointerCtl::Wheel`]): what the reference compositors report per notch.
    pub const PX_PER_STEP: f32 = 15.0;

    /// A plain wheel frame of `steps` per axis.
    pub fn wheel(steps: [f32; 2]) -> AxisFrame {
        AxisFrame {
            source: AxisSource::Wheel,
            delta: [steps[0] * Self::PX_PER_STEP, steps[1] * Self::PX_PER_STEP],
            steps,
            stop: [false; 2],
            inverted: false,
        }
    }

    /// Whether the source scrolls in steps.
    pub fn is_wheel(&self) -> bool {
        matches!(self.source, AxisSource::Wheel | AxisSource::WheelTilt)
    }

    /// Wheel steps; for a source without steps, the delta in steps of
    /// [`AxisFrame::PX_PER_STEP`] (`05d` §5: touchpads zoom proportionally).
    pub fn step_equiv(&self) -> [f32; 2] {
        if self.is_wheel() && self.steps != [0.0; 2] {
            self.steps
        } else {
            [
                self.delta[0] / Self::PX_PER_STEP,
                self.delta[1] / Self::PX_PER_STEP,
            ]
        }
    }
}

/// `ProgramInput::window` of drag events over the canvas, where no window is under the pointer.
pub const NO_WINDOW: WindowId = WindowId::MAX;

/// What a test or driver does with the pointer (`StageCtl::Pointer`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerCtl {
    Motion,
    Press {
        button: u32,
    },
    Release {
        button: u32,
    },
    /// Wheel steps along x and y (positive y: towards the user, i.e. scroll down / zoom out):
    /// shorthand for [`AxisFrame::wheel`].
    Wheel {
        steps: [f32; 2],
    },
    /// A full scroll frame.
    Axis(AxisFrame),
    /// Device motion with its relative deltas (logical px, accelerated and not); `pos` is where
    /// it would put the pointer. A lock keeps the cursor still and a confinement clamps it; the
    /// window under the pointer gets the deltas as `ProgramEv::RelativeMotion`.
    Relative {
        delta: [f64; 2],
        unaccel: [f64; 2],
    },
    /// A touchpad gesture at the pointer.
    Gesture(PadGesture),
    /// The pointer left every output (a nested host's parent moved it off the windows): hover
    /// ends, and the program window that had the pointer gets [`ProgramEv::Leave`]. The next
    /// motion finds what is under the pointer again.
    Leave,
}

/// What a program asked its pointer to show (`wl_pointer.set_cursor`, `wp_cursor_shape_v1`):
/// shown while its window has the pointer — under it, or holding it in an implicit grab
/// ([`Stage::set_program_cursor`], DS-40).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProgramCursor {
    /// No cursor (a game that holds the lock draws its own, or none).
    Hidden,
    /// A named shape ([`CursorShape::from_css_name`] maps the protocol's names).
    Shape(CursorShape),
    /// The program's own cursor surface (the Compositor's id): its image (DR-46, DR-47), or the
    /// default arrow while it has none the Stage can read.
    Surface(u64),
}

/// Input for a program window, for the Compositor to deliver on its seat.
///
/// Every `local` is in the window's own space, logical px: the space of the
/// [`crate::surfaces::TreeSurface`] offsets passed to `map_window` and `set_window_tree`, whose
/// origin is the top-left corner of the window's placement box. It is **not** relative to the
/// root surface's own origin: a point in the root surface is `local − root.offset` (when the
/// box is aligned with the window geometry and the root surface sits at `−frame` in the tree,
/// that adds the frame offset back exactly once, in the glue). The Compositor finds the
/// subsurface or popup under `local` from the same offsets (its `surface_under`) and keeps the
/// pressed surface during an implicit grab.
///
/// Masks are the Stage's xkb state `[depressed, latched, locked, group]`; the Stage's state is
/// the only one that interprets keys (the Compositor's I-09): the glue hands them to
/// `forward_key_masks` and `set_modifier_masks` and the keymap text ([`Stage::keymap`]) to
/// `set_keymap_string`.
///
/// The enum and its variants are `#[non_exhaustive]`: new events and fields are added without
/// breaking the glue, which keeps a wildcard arm and `..` in its patterns.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ProgramEv {
    /// A key; `masks` after it.
    #[non_exhaustive]
    Key {
        keysym: u32,
        code: u32,
        pressed: bool,
        mods: Mods,
        text: Option<Box<str>>,
        masks: [u32; 4],
    },
    #[non_exhaustive]
    Button {
        button: u32,
        pressed: bool,
        local: [f32; 2],
    },
    #[non_exhaustive]
    Motion { local: [f32; 2] },
    /// The pointer left the window: onto the canvas or an element, onto another window (whose
    /// first `Motion` follows), or off the outputs (`wl_pointer.leave`; DS-40). A window holding
    /// an implicit grab gets it after the grab's release. The glue leaves the pointer focus only
    /// while it is still in this window's surfaces.
    #[non_exhaustive]
    Leave {},
    /// A press landed on something that is not a program window (the canvas, an element) while
    /// this window has the keyboard: the glue dismisses the program's grabbing popups (its open
    /// menus), as a press on another window does by taking the focus (stage 026).
    #[non_exhaustive]
    PressOutside {},
    /// A scroll frame over the window.
    #[non_exhaustive]
    Axis { frame: AxisFrame, local: [f32; 2] },
    /// Keyboard focus came (`gained`, with the masks at that moment, to give before the first
    /// key) or went.
    #[non_exhaustive]
    Focus { gained: bool, masks: [u32; 4] },
    /// The modifiers of the focused window changed without a key of its own (a lock toggled or a
    /// layout switched by the parent compositor of a nested host).
    #[non_exhaustive]
    Modifiers { masks: [u32; 4] },
    /// Relative motion for the window under the pointer (or the one that holds it): logical px,
    /// accelerated and not, with the device time in µs (`pointer_relative_motion`).
    #[non_exhaustive]
    RelativeMotion {
        delta: [f64; 2],
        unaccel: [f64; 2],
        time_us: u64,
    },
    /// A touch point of this window: it went down on the window and stays its until it lifts.
    #[non_exhaustive]
    Touch {
        id: u32,
        phase: TouchPhase,
        local: [f32; 2],
    },
    /// The end of one set of touch events for this window (`wl_touch.frame`).
    #[non_exhaustive]
    TouchFrame {},
    /// A touchpad gesture the Stage does not keep, for the window under the pointer at its start.
    #[non_exhaustive]
    Gesture { gesture: PadGesture },
    /// While a program's drag is active: the pointer moved, over window `over` at `local` (the
    /// event's `window` is the same, or [`NO_WINDOW`] over the canvas), at `world` of the canvas
    /// view of output `output`.
    #[non_exhaustive]
    DragMotion {
        over: Option<WindowId>,
        local: [f32; 2],
        world: [f64; 2],
        output: usize,
    },
    /// The drag's release: where it ends, for a drop on a window or on the canvas at `world`
    /// (`05d` §11). The drag mode ends with it. `item`: off every window, the element the release
    /// lands on, if any (`Stage::item_at`: the Program mints a dropped file's read grant for it).
    #[non_exhaustive]
    DragRelease {
        over: Option<WindowId>,
        local: [f32; 2],
        world: [f64; 2],
        output: usize,
        button: u32,
        item: Option<ItemId>,
    },
    /// `Escape` during the drag: cancel it. The drag mode ends; the key goes nowhere else.
    #[non_exhaustive]
    DragCancel {},
    /// A drag of native content began (`ShellRequest::DragOut`, DS-43): start the Compositor's
    /// drag with this offer (`start_canvas_drag`); `DragMotion`, `DragRelease` and `DragCancel`
    /// follow as for a program's drag. Sent with [`NO_WINDOW`]. If the drag cannot start, the glue
    /// calls `set_program_drag(false)`.
    #[non_exhaustive]
    CanvasDrag {
        offer: Arc<[lince_wire::DragData]>,
        actions: lince_wire::DragActions,
    },
    /// The user asked to close the window (the delete dialog's Delete for a selected window;
    /// `ShellRequest::CloseWindows`, DS-48): ask its program to close (`close_toplevel`). It may ask
    /// to save first; the window goes when it unmaps.
    #[non_exhaustive]
    Close {},
    /// Native content holds the clipboard (`primary`: the primary selection) offering `mimes`
    /// (a copy in a field), or let go of it (`None`): announce it to programs (`set_selection`,
    /// `clear_selection`). A program that then pastes comes back through
    /// `Stage::selection_requested`. Sent with [`NO_WINDOW`], once the glue called
    /// `Stage::share_selections` (DS-90).
    #[non_exhaustive]
    Selection {
        primary: bool,
        mimes: Option<Arc<[Box<str>]>>,
    },
    /// Native content pastes what a program holds: ask the program for the clipboard (`primary`:
    /// the primary selection) as `mime` into a pipe (`request_selection`), read the pipe on a
    /// worker — `shell::clipboard::read_within`, at most `limit` bytes — and answer with
    /// `Stage::selection_read(ticket, …)`: the data, or `None` when the program has nothing, the
    /// read fails, passes the limit or runs out of time. Sent with [`NO_WINDOW`] (DS-90).
    #[non_exhaustive]
    SelectionRead {
        ticket: u64,
        primary: bool,
        mime: Box<str>,
        limit: usize,
    },
    /// The Stage asks the window's program for a size and tells it its states — a tile's slot, an
    /// edge the user drags, a fill (DS-91): configure the toplevel once with them
    /// (`configure_toplevel`; an X11 window through its window manager), and when the program's
    /// commit for that configure arrived — whatever size it chose; an X11 window's next commit —
    /// answer `Stage::window_configured(window, serial)`, after giving the Stage the window's new
    /// tree. A window that has what is asked already is answered at once. The Stage never
    /// stretches a window: until the answer it shows at the size it committed.
    #[non_exhaustive]
    Configure {
        serial: u32,
        size: [f32; 2],
        states: crate::shell::sizing::WindowStates,
    },
}

/// One event for a program window, in the order the Stage decided.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramInput {
    pub seq: InputSeq,
    pub window: WindowId,
    pub ev: ProgramEv,
    pub time: Ns,
}

/// An ordered event as the router carries it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RoutedEv {
    Key {
        keysym: u32,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        masks: [u32; 4],
    },
    Press {
        source: PointerSource,
        button: u32,
        node: NodeRef,
        bind_gen: u32,
        local: [f32; 2],
        window_local: [f32; 2],
        pen: Option<PenSample>,
    },
    Release {
        source: PointerSource,
        button: u32,
        node: NodeRef,
        bind_gen: u32,
        local: [f32; 2],
        window_local: [f32; 2],
        pen: Option<PenSample>,
    },
    /// A program's touch point going down or up (ordered like a button).
    Touch {
        id: u32,
        phase: TouchPhase,
        local: [f32; 2],
    },
    /// A scroll frame: to a program window, or to a native region that asked for the wheel
    /// (`node`, `bind_gen`, `local` in its space).
    Axis {
        frame: AxisFrame,
        local: [f32; 2],
        node: NodeRef,
        bind_gen: u32,
    },
}

/// What the pointer is doing between a press and its release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grab {
    None,
    /// Only a click opens the menu. A drag keeps the original canvas gesture.
    Context {
        hit: Hit,
        movable: bool,
    },
    /// A press went to a native control: motion and the release follow it (implicit grab).
    Content {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        button: u32,
    },
    /// A press went to a program window.
    Program {
        window: WindowId,
        button: u32,
    },
    /// The camera follows the pointer: `anchor` (world) stays under it.
    Pan {
        view: u32,
        anchor: [f64; 2],
    },
    /// A drag on the background of a canvas in 3D turns its camera (DS-68): the motion since
    /// `last` (device px) is the camera's look input.
    Look {
        view: u32,
        last: [f64; 2],
    },
    /// The item follows the pointer at the offset of the press; `start` is its centre then.
    /// Points are in the world of `view`, the view it was pressed in.
    Move {
        row: Row,
        view: u32,
        offset: [f64; 2],
        start: [f64; 2],
    },
    /// The named edges follow the pointer.
    Resize {
        row: Row,
        view: u32,
        edges: u8,
        start: [f64; 2],
        size: [f32; 2],
        pos: [f64; 2],
    },
    /// A selection press (`Ctrl` + right) from `start` (world), on the row `row` or the
    /// background: a click selects (DS-35); the live rectangle comes later.
    Select {
        view: u32,
        start: [f64; 2],
        row: Option<Row>,
    },
    /// A value control's track (`hit_flags::VALUE`): the value follows the pointer; `rect` and
    /// `space` are the region's, `last` the fraction last applied.
    Value {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        button: u32,
        track: lince_wire::ValueTrack,
        rect: [f32; 4],
        space: u32,
        last: [f32; 2],
    },
    /// A press on a control of `item` became a move between live previews
    /// (`ShellRequest::PreviewDrag`, DS-81): the rest is in `Seat::preview_drag`.
    PreviewDrag {
        item: ItemId,
        button: u32,
    },
}

/// How long a display mode being tried is shown before the mode before it comes back by itself
/// (DS-126; the product's display page: 15 s).
pub const MODE_TRIAL_NS: u64 = 15_000_000_000;

/// A display mode being tried (`Stage::try_output_mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModeTrial {
    pub output: usize,
    generation: u64,
    reverting: bool,
    /// The mode before: width, height, refresh in mHz.
    pub before: [u32; 3],
    /// When it comes back unless kept.
    pub deadline: Ns,
}

/// The seat: one pointer (the mouse) and the keyboard, with the routing state (C12.1).
#[derive(Debug)]
pub(crate) struct Seat {
    pub router: Router<RoutedEv>,
    pub mode: Mode,
    pub mods: Mods,
    pub output: usize,
    pub pos: [f64; 2],
    pub grab: Grab,
    /// The native region under the pointer that wants motion: (item, node).
    pub hover: Option<(ItemId, NodeRef)>,
    /// The `HOVER` region under the pointer: (item, node, binding generation). Content hears when
    /// it changes (`UiEvent::Hover`), never per motion (main's one-off for Content).
    pub hover_region: Option<(ItemId, NodeRef, u32)>,
    pub cursor: CursorShape,
    /// A started wheel zoom keeps the canvas: (view, until).
    pub wheel_keep: Option<(u32, Ns)>,
    /// The camera slide of each view, and the row it follows.
    pub slides: Vec<Option<(Slide, Row)>>,
    /// The newest input-method state from Content (`Txn::ime`).
    pub ime: Option<ImeState>,
    /// Program input decided this turn, for the protocol front end.
    pub program: Vec<ProgramInput>,
    /// Items that keep two hit maps (the older goes once every output has flipped past it).
    pub two_maps: Vec<ItemId>,
    /// The xkb state, keymap, compose and repeat: the only interpretation of keys (N3).
    pub keyboard: Keyboard,
    /// Active pointer constraints of program windows.
    pub constraints: std::collections::HashMap<WindowId, PointerConstraint>,
    /// Touch points down, and what each went down on.
    pub touches: Vec<(u32, TouchAt)>,
    /// The fingers moving a canvas's camera (DS-53).
    pub canvas_touch: Option<CanvasTouch>,
    /// Windows that got touch events since the last frame marker.
    pub touched: Vec<WindowId>,
    /// The touchpad gesture in progress and who has it.
    pub gesture: Option<GestureAt>,
    /// A program's drag is active (`set_program_drag`).
    pub program_drag: bool,
    /// The keyboard focus before the last change the Stage made (`ShellRequest::Dismiss` returns
    /// to it).
    pub before: Target,
    /// Tablet tools in proximity, and what each one's tip went down on.
    pub tools: Vec<(u64, ToolState)>,
    /// Pen samples for `WANTS_SAMPLES` regions, sent as one batch per turn (C12.4).
    pub samples: Vec<(ItemId, NodeRef, Vec<PenSample>)>,
    /// The keyboard LEDs last given to the host, `[caps, num, scroll]` (P-8).
    pub leds: [bool; 3],
    /// Outputs that cannot present now (P-1).
    pub unpresentable: Vec<bool>,
    /// Each output's magnification as the host took it (DS-125); 1 where none was set.
    pub magnification: Vec<f32>,
    /// The display mode being tried, with the deadline that puts the one before back (DS-126).
    pub mode_trial: Option<ModeTrial>,
    /// The display arrangement being tried, with what puts every display back (DS-133).
    pub arrangement_trial: Option<crate::stage::displays::ArrangementTrial>,
    /// Another virtual terminal has the displays (P-3).
    pub session_inactive: bool,
    /// The built-in panel's lid is closed (P-10).
    pub lid_closed: bool,
    /// Cursor images by shape, from the Program (P-6); without one the host's own arrow shows.
    pub cursor_images: std::collections::HashMap<CursorShape, CursorImage>,
    /// What each output's cursor plane was last given.
    pub cursor_sent: Vec<CursorSent>,
    /// Per output, the hit geometry the Stage changed since that output's last flip, with the
    /// values its screen still shows (C12.3).
    pub held: Vec<HeldBack>,
    /// Inputs with a visible reaction, newest last, for the latency split (`input::latency`).
    #[cfg(feature = "measure")]
    pub traces: std::collections::VecDeque<InputTrace>,
    /// The canvas workspace and zoom last reported to Content, per output (`UiEvent::CanvasZoom`).
    pub zoom_reported: Vec<(u8, f64)>,
    /// The newest fraction of a value drag not yet sent (coalesced to one per turn).
    pub value_move: Option<(ItemId, NodeRef, u32, [f32; 2])>,
    /// Clips Content declared (`PropPatch::AddClip`): inner node, rectangle in its space, corner
    /// radii. Hit testing applies them (a row scrolled out of its viewport is never hit).
    pub clips: std::collections::HashMap<u32, (u32, [f32; 4], [f32; 4])>,
    /// The Stage changed something visible for the input being handled (a camera, a scroll, a
    /// placement the pointer drags): which inputs the latency split traces.
    #[cfg(feature = "measure")]
    pub reacted: bool,
    /// What the user selected (`05al`, DS-35).
    pub selection: crate::shell::select::Selection,
    /// The chords the Stage runs itself (key order step 4, DS-35).
    pub bindings: crate::input::bindings::Bindings,
    /// Where the newest press of the mouse was, device px: a release within 4 px of it is a
    /// click.
    pub press_at: [f64; 2],
    /// The program window under the pointer and its box, while the screen shows it (DS-39): a
    /// motion inside it is that program's at the cost of a rectangle test.
    pub ptr_cache: Option<PointerCache>,
    /// The newest motion the interface has not handled yet (output, point, device time): its own
    /// hover work runs once per turn (DS-39).
    pub motion_due: Option<(usize, [f64; 2], Ns)>,
    /// The output and its flip count at the last full hover test that found no program window
    /// under the pointer: until that output flips again, a motion that misses the cache waits for
    /// the turn's end.
    pub hover_tested: Option<(usize, u64)>,
    /// The program window with the pointer, as the last full hover test found it.
    pub pointer_focus: Option<WindowId>,
    /// What each program asked its pointer to show (DS-40); none: the default arrow.
    pub program_cursors: std::collections::HashMap<WindowId, ProgramCursor>,
    /// The constraint the host was last asked to put on its parent's pointer (DS-40): the output
    /// and what, in device px.
    pub host_constraint: Option<(usize, HostConstraintSent)>,
    /// What a host that shows its parent's cursor was last given (DS-40, DR-47).
    pub host_cursor: Option<HostCursorSent>,
    /// Room for a confinement's rectangles, reused each turn.
    confine_scratch: Vec<[f64; 4]>,
    /// The element whose content the pointer drags out of the canvas (DS-43).
    pub canvas_drag: Option<ItemId>,
    /// The move between live previews under way (DS-81).
    pub preview_drag: Option<crate::shell::preview_drag::PreviewDrag>,
    /// What the user asked of the 3D camera of a canvas in 3D since its controller last took it
    /// (DS-68).
    pub camera3d: crate::input::camera3d::Camera3dInput,
    /// The program window that drag is over (DS-65): its program's answer
    /// (`Stage::canvas_drag_target`) sets the cursor while it is.
    pub canvas_drag_over: Option<WindowId>,
    /// The element whose content was released over a program window that has not finished with it
    /// yet (DS-65): Content hears `DragOutFinished` when it does.
    pub canvas_drop: Option<ItemId>,
    /// The companions of the row a move grab drags (`05al` §1, §5; DS-44): each with the view that
    /// shows it and where it started.
    pub moving: Vec<(Row, u32, [f64; 2])>,
    /// While a live rectangle selects (`05al` §4; DS-44): the selection before it, restored if the
    /// rectangle is interrupted.
    pub select_before: Option<Vec<Row>>,
    /// The companions of the row a resize grab drags (`05al` §6; DS-51): each with the view that
    /// shows it, its centre and its size when the resize began.
    pub resizing: Vec<(Row, u32, [f64; 2], [f32; 2])>,
    /// Companions resized without telling Content yet, and when it is told (DS-51): at most once a
    /// frame period, and at the release.
    pub configures: Vec<ItemId>,
    pub configure_at: Option<Ns>,
    /// The button whose press began the move or resize under way (DS-110): its release ends the
    /// gesture; another button pressed meanwhile is swallowed, press and release. `0`: the
    /// gesture was not begun by a press of its own (a program's own move), and any release ends it.
    pub drag_button: u32,
    hand_owner: Option<ItemId>,
    projected_grab: Option<(ItemId, Arc<std::sync::atomic::AtomicBool>)>,
    // A release is delivered on the physical worker. Focus loss can still
    // withdraw it until that worker makes the decision.
    projected_release: std::sync::Weak<std::sync::atomic::AtomicBool>,
    // A hand aims independently of the mouse. A physical pointer event gives
    // its own position and shape back to the cursor plane immediately.
    hand_cursor: Option<(ItemId, usize, [f32; 2])>,
    deliveries: Vec<Delivery<RoutedEv>>,
}

/// A host's constraint on its parent's pointer, as the Stage last asked for it (DS-40).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HostConstraintSent {
    Lock,
    /// Rectangles x0, y0, x1, y1 in device px of the output.
    Confine(Vec<[f64; 4]>),
}

/// A program window under the pointer, as a full hit test found it (DS-39).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PointerCache {
    pub output: usize,
    pub window: WindowId,
    pub row: Row,
    pub view: u32,
    /// The window's box on the output, device px, clipped to its view.
    pub rect: [f64; 4],
    /// Boxes of what lies above it there (rows above it in its view, rows of views above that
    /// one), device px: a point in one of them is not the window's.
    pub above: Vec<[f64; 4]>,
    /// The output's flip count when it was made: the next flip (the screen changed) ends it.
    pub flips: u64,
    /// The window's world bounds then: a move or a resize of it ends it at once.
    pub bounds: [f64; 4],
    /// Its view's camera then: a camera change ends it at once.
    pub camera: crate::shell::view::FlatCamera,
}

impl PointerCache {
    fn covers(&self, pos: [f64; 2]) -> bool {
        let inside =
            |r: &[f64; 4]| pos[0] >= r[0] && pos[1] >= r[1] && pos[0] < r[2] && pos[1] < r[3];
        inside(&self.rect) && !self.above.iter().any(inside)
    }
}

/// A tablet tool's state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ToolState {
    /// What its tip went down on; `None` while the tip is up.
    pub down: Option<TouchAt>,
    /// The region under the tip batches samples (`WANTS_SAMPLES`), and its inner node.
    pub samples: bool,
    pub slot: u32,
}

/// What an output's cursor plane shows, as the Stage last told the host.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CursorSent {
    /// The hotspot in device px, or `None`: hidden (or never told).
    pub pos: Option<[f32; 2]>,
    /// The shape whose image it shows; `None`: the host's own.
    pub shape: Option<CursorShape>,
    /// A program's own cursor image (`ProgramCursor::Surface`) shown instead of a shape's: its
    /// surface and the image's serial (`Stage::program_cursor_image`), so each new image is sent
    /// once (DR-47).
    pub image: Option<(u64, u64)>,
}

/// What a host that shows its parent's cursor was last given (DS-40): the output, the shape
/// (`None` hidden) and a program's own image, as surface and serial (DR-47).
pub type HostCursorSent = (usize, Option<CursorShape>, Option<(u64, u64)>);

/// What a touch point went down on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TouchAt {
    Window(WindowId),
    Native {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        focus_on_down: bool,
    },
    /// A canvas view, its background or an element's body: the fingers move its camera (DS-53).
    Canvas {
        view: u32,
    },
    /// In edit mode, an element's body or edge: the finger moves or resizes it as the left button
    /// does, through the pointer's gesture (DS-61).
    Pointer,
    /// Nothing that takes touch (an element pinned to the screen, outside its controls): the point
    /// is ignored until it lifts.
    Nothing,
}

/// Fingers on a canvas moving its camera (DS-53).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CanvasTouch {
    pub view: u32,
    /// The points, device px now, in the order they went down (the first two count).
    pub points: Vec<(u32, [f64; 2])>,
    /// The world point under the fingers' midpoint when the gesture last started.
    pub anchor: [f64; 2],
    /// The two fingers' distance (device px) and the zoom then; 0 with one finger.
    pub dist0: f64,
    pub zoom0: f64,
}

/// Who has the touchpad gesture in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GestureAt {
    Window(WindowId),
    /// A swipe of three or four fingers: the Stage's (`05d` §10). Its direction is undecided until
    /// one axis has travelled 12 units and one and a half times the other (`axis`: 0 undecided,
    /// 1 horizontal, 2 vertical); three fingers horizontally pan the canvas view under the pointer
    /// live (DS-53), vertically slide it to the neighbouring workspace, and four vertically open or
    /// close Overview (DS-55). `speed`: along the decided axis, logical px a second, as of `last`.
    Kept {
        fingers: u32,
        travel: [f32; 2],
        axis: u8,
        view: Option<u32>,
        speed: f32,
        last: Ns,
    },
    /// A pinch over the canvas zooms it about the pointer: (view, world point, zoom at the start).
    Pinch {
        view: u32,
        anchor: [f64; 2],
        zoom0: f64,
    },
    /// A pinch over a canvas in 3D: its scale as wheel steps for the camera (DS-68), `last` the
    /// scale already given.
    PinchSpatial {
        view: u32,
        last: f32,
    },
}

impl Seat {
    /// The Stage changed something visible for the input being handled (`moved`): the latency
    /// split traces it (`measure` feature; nothing without it).
    #[inline(always)]
    pub(crate) fn react(&mut self, moved: bool) {
        #[cfg(feature = "measure")]
        {
            self.reacted |= moved;
        }
        #[cfg(not(feature = "measure"))]
        let _ = moved;
    }
}

impl Default for Seat {
    fn default() -> Self {
        Seat {
            keyboard: Keyboard::new(),
            constraints: std::collections::HashMap::new(),
            touches: Vec::new(),
            canvas_touch: None,
            touched: Vec::new(),
            gesture: None,
            program_drag: false,
            before: Target::None,
            router: Router::default(),
            mode: Mode::Normal,
            mods: Mods::default(),
            output: 0,
            pos: [0.0, 0.0],
            grab: Grab::None,
            hover: None,
            hover_region: None,
            cursor: CursorShape::Default,
            wheel_keep: None,
            slides: Vec::new(),
            ime: None,
            program: Vec::new(),
            two_maps: Vec::new(),
            tools: Vec::new(),
            samples: Vec::new(),
            leds: [false; 3],
            unpresentable: Vec::new(),
            magnification: Vec::new(),
            mode_trial: None,
            arrangement_trial: None,
            session_inactive: false,
            lid_closed: false,
            cursor_images: std::collections::HashMap::new(),
            cursor_sent: Vec::new(),
            held: Vec::new(),
            #[cfg(feature = "measure")]
            traces: std::collections::VecDeque::new(),
            zoom_reported: Vec::new(),
            value_move: None,
            clips: std::collections::HashMap::new(),
            #[cfg(feature = "measure")]
            reacted: false,
            selection: Default::default(),
            bindings: Default::default(),
            press_at: [0.0, 0.0],
            ptr_cache: None,
            motion_due: None,
            hover_tested: None,
            pointer_focus: None,
            program_cursors: std::collections::HashMap::new(),
            host_constraint: None,
            host_cursor: None,
            confine_scratch: Vec::new(),
            canvas_drag: None,
            preview_drag: None,
            camera3d: crate::input::camera3d::Camera3dInput::default(),
            canvas_drag_over: None,
            canvas_drop: None,
            moving: Vec::new(),
            select_before: None,
            resizing: Vec::new(),
            configures: Vec::new(),
            configure_at: None,
            drag_button: 0,
            hand_owner: None,
            projected_grab: None,
            projected_release: std::sync::Weak::new(),
            hand_cursor: None,
            deliveries: Vec::new(),
        }
    }
}

/// Local Hand Camera input can manipulate a flat placement or pan its view. It never delivers
/// mouse buttons, keys, or touch events to a program or native control.
#[derive(Clone, Copy, Debug)]
pub enum HandMotion {
    Hover([f32; 2]),
    Pan([f32; 2]),
    Begin([f32; 2]),
    Move([f32; 2]),
    End([f32; 2]),
    Cancel,
}

/// What a hit test found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Hit {
    Background {
        view: u32,
        world: [f64; 2],
    },
    /// A native item: its region (if one is under the point) and the point in item space.
    /// `region`: (target, binding generation, flags, point in the region's space, cursor, the
    /// region's inner node).
    Item {
        view: u32,
        world: [f64; 2],
        row: Row,
        item: ItemId,
        region: Option<(NodeRef, u32, u32, [f32; 2], CursorShape, u32)>,
        local: [f32; 2],
    },
    Window {
        view: u32,
        world: [f64; 2],
        row: Row,
        window: WindowId,
        local: [f32; 2],
    },
}

impl Hit {
    fn view(&self) -> u32 {
        match *self {
            Hit::Background { view, .. } | Hit::Item { view, .. } | Hit::Window { view, .. } => {
                view
            }
        }
    }

    fn world(&self) -> [f64; 2] {
        match *self {
            Hit::Background { world, .. } | Hit::Item { world, .. } | Hit::Window { world, .. } => {
                world
            }
        }
    }
}

/// What the Stage holds about an item's hit maps and the input state (tests).
#[derive(Clone, Debug, Default)]
pub struct HitProbe {
    /// The item's hit maps with the Content turn of each, newest first.
    pub maps: Vec<(u64, Arc<HitMap>)>,
    /// Per output, the newest Content turn contained in the last frame that flipped.
    pub flipped_turn: Vec<u64>,
    /// The newest input-method state Content sent.
    pub ime: Option<ImeState>,
    /// Keyboard focus: a native item, a program window, or none.
    pub focus_item: Option<ItemId>,
    pub focus_window: Option<WindowId>,
    pub in_flight: usize,
    pub held: usize,
    pub overruns: u64,
    /// The keyboard's xkb masks `[depressed, latched, locked, group]` and its keymap's serial.
    pub masks: [u32; 4],
    pub keymap_serial: u64,
}

impl<H: Host> Stage<H> {
    /// The canvas view of output `o` under device point `pos`, and the world point there:
    /// what pans and zooms. Overlay views are skipped.
    pub(crate) fn view_at(&self, o: usize, pos: [f64; 2]) -> Option<(u32, [f64; 2])> {
        let out = self.outputs.get(o)?;
        for &v in out.views.iter().rev() {
            let view = &self.shell.views[v as usize];
            if view.is_overlay() || !view_contains(view, pos) {
                continue;
            }
            return Some((v, self.view_point(v, pos)));
        }
        None
    }

    /// Device point `pos` in the world of view `v`.
    pub(crate) fn view_point(&self, v: u32, pos: [f64; 2]) -> [f64; 2] {
        let view = &self.shell.views[v as usize];
        view_point_with(view, &view.camera, pos)
    }

    /// The topmost view of output `o` that shows the workspace of `row` (not a preview of it; a
    /// workspace hole that shows it does count, DR-110: its items take the pointer through it).
    fn view_of_row(&self, o: usize, row: Row) -> Option<u32> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        self.outputs.get(o)?.views.iter().rev().copied().find(|&v| {
            self.shell.views[v as usize].workspace == ws
                && (!self.shell.views[v as usize].preview || self.shell.views[v as usize].is_hole())
        })
    }

    /// An overlay view on `output` showing `workspace` (a screen layer: the bell, panels,
    /// toasts): one world unit is one logical px with the origin at the output's top-left, kept
    /// on resize; above the views added before it; no background; the pointer falls through
    /// wherever it shows no item.
    pub fn add_overlay_view(&mut self, output: usize, workspace: u8) -> u32 {
        let v = self.add_view(output, workspace);
        let view = &mut self.shell.views[v as usize];
        view.kind = crate::shell::view::ViewKind::Overlay;
        view.fit_overlay();
        self.note_screen_workspace(output, workspace);
        v
    }

    /// A world point in the item space of placement `row` (top-left origin, item units).
    pub(crate) fn world_to_item(&self, row: Row, world: [f64; 2]) -> Option<[f32; 2]> {
        let r = self.shell.placements.root(row);
        let origin = [
            r.cell[0] as f64 * 64.0 + r.off[0] as f64,
            r.cell[1] as f64 * 64.0 + r.off[1] as f64,
        ];
        let (a, b, c, d) = (
            r.m0[0] as f64,
            r.m0[1] as f64,
            r.m1[0] as f64,
            r.m1[1] as f64,
        );
        let det = a * d - c * b;
        if det.abs() < 1e-12 {
            return None;
        }
        let (dx, dy) = (world[0] - origin[0], world[1] - origin[1]);
        Some([
            ((d * dx - c * dy) / det) as f32,
            ((a * dy - b * dx) / det) as f32,
        ])
    }

    /// Whether row `row` is a program window with surfaces beyond its box: a popup (a menu that
    /// opens past the window's edge) or a subsurface. The window's root surface, the first of its
    /// tree, is left out: what of it lies outside the box is the program's shadow, not input.
    fn window_overhangs(&self, row: Row) -> bool {
        let ContentRef::Window(w) = self.shell.placements.content[row as usize] else {
            return false;
        };
        self.surfaces
            .windows
            .get(w as usize)
            .is_some_and(|win| win.mapped && win.tree.len() > 1)
    }

    /// Whether item-space point `local` of row `row`, outside its box, is on one of its window's
    /// surfaces beyond the box (`window_overhangs`): a popup drawn past the panel's edge takes
    /// the pointer there as it does inside (stage 026: an app's popup takes input). The glue finds
    /// the surface under the point from the same tree offsets.
    pub(crate) fn window_part_at(&self, row: Row, local: [f32; 2]) -> bool {
        let ContentRef::Window(w) = self.shell.placements.content[row as usize] else {
            return false;
        };
        let Some(win) = self.surfaces.windows.get(w as usize).filter(|w| w.mapped) else {
            return false;
        };
        win.tree.iter().skip(1).any(|t| {
            local[0] >= t.offset[0]
                && local[1] >= t.offset[1]
                && local[0] < t.offset[0] + t.size[0]
                && local[1] < t.offset[1] + t.size[1]
        })
    }

    /// Hit test at device point `pos` of output `o` (`05d` §1): top to bottom over the visible
    /// rows of the view under it. A native item is tested against its hit map of the content
    /// that has reached this output (C12.3).
    pub(crate) fn hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        self.hit_for(o, pos, false)
    }

    /// Hit test for the wheel (`wheel`) or for presses and hover. A region that scrolls
    /// (`SCROLL_X`/`SCROLL_Y`) catches the wheel only: it names the scroller node and covers its
    /// whole viewport, in the scroller's unscrolled viewport space (its parent's space), and
    /// presses and hover pass through it to the regions below. For the wheel, the topmost item
    /// under the pointer decides: a region of it that takes the wheel (scrolls, or asks with
    /// `WHEEL`), else the press region that makes it opaque there (the wheel ends on it); only an
    /// item transparent at the point lets the wheel through to what lies below.
    pub(crate) fn hit_for(&self, o: usize, pos: [f64; 2], wheel: bool) -> Option<Hit> {
        self.hit_with(o, pos, wheel, None)
    }

    /// Hit test for a press (C12.3): against what output `o` shows — the hit maps of the
    /// content that reached it and, for what the Stage changed since its last flip (placements it
    /// moved, scroll offsets, cameras), the values its screen still shows.
    pub(crate) fn hit_displayed(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        let held = self.seat.held.get(o).filter(|h| !h.is_empty());
        self.hit_with(o, pos, false, held)
    }

    fn hit_with(
        &self,
        o: usize,
        pos: [f64; 2],
        wheel: bool,
        held: Option<&HeldBack>,
    ) -> Option<Hit> {
        self.hit_skipping(o, pos, wheel, held, None)
    }

    pub(crate) fn card_drop_hit(
        &self,
        o: usize,
        pos: [f64; 2],
        view: u32,
        card: Row,
    ) -> Option<Hit> {
        let held = self.seat.held.get(o).filter(|h| !h.is_empty());
        self.confined_hit(o, pos)
            .or_else(|| self.hit_skipping(o, pos, false, held, Some((view, card))))
    }

    fn hit_skipping(
        &self,
        o: usize,
        pos: [f64; 2],
        wheel: bool,
        held: Option<&HeldBack>,
        skip: Option<(u32, Row)>,
    ) -> Option<Hit> {
        let out = self.outputs.get(o)?;
        if self.shell.switching.slide.is_some_and(|s| s.output == o) {
            return None;
        }
        for &v in out.views.iter().rev() {
            let view = &self.shell.views[v as usize];
            if !view_contains(view, pos) || view.preview {
                continue;
            }
            if held.is_some_and(|h| h.get(HeldKey::ViewWorkspace(v)).is_some()) {
                if view.is_overlay() {
                    continue;
                }
                return Some(Hit::Background {
                    view: v,
                    world: view_point_with(view, &view.camera, pos),
                });
            }
            if self.is_spatial(v) {
                if let Some((_, row)) = skip.filter(|s| s.0 == v) {
                    return Some(self.spatial_hit_inner(o, v, pos, wheel, held, Some(row)));
                }
                return Some(self.spatial_hit(o, v, pos, wheel, held));
            }
            let camera = match held.and_then(|h| h.get(HeldKey::Camera(v))) {
                Some(HeldOld::Camera(c)) => c,
                _ => view.camera,
            };
            let world = view_point_with(view, &camera, pos);
            if let Some(h) = self.hit_in_view(o, v, world, wheel, held) {
                return Some(h);
            }
            if !view.is_overlay() {
                if self.seat.mode == Mode::Normal
                    && let Some(hv) = self.hole_view_at(o, pos)
                    && let Some(h) = self.hit_in_view(o, hv, self.view_point(hv, pos), wheel, held)
                    && (!wheel
                        || matches!(
                            h,
                            Hit::Item {
                                region: Some(_),
                                ..
                            } | Hit::Window { .. }
                        ))
                {
                    return Some(h);
                }
                return Some(Hit::Background { view: v, world });
            }
        }
        None
    }

    /// The topmost item or window of view `view` at world point `world`, if any.
    fn hit_in_view(
        &self,
        o: usize,
        view: u32,
        world: [f64; 2],
        wheel: bool,
        held: Option<&HeldBack>,
    ) -> Option<Hit> {
        let pl = &self.shell.placements;
        let v = &self.shell.views[view as usize];
        for vr in v.visible.iter().rev() {
            if vr.lod == Lod::Hidden {
                continue;
            }
            let row = vr.row;
            let i = row as usize;
            if pl.flags[i] & crate::shell::placements::pl_flags::REMOVED != 0
                || pl.workspace[i] != v.workspace
            {
                continue;
            }
            let shown = match held.and_then(|hb| hb.get(HeldKey::Row(row))) {
                Some(HeldOld::Row { pose, half }) => Some((pose, half)),
                _ => None,
            };
            let held_row = shown.is_some();
            let (local, h) = match shown {
                Some((pose, half)) => {
                    let b = crate::shell::placements::bounds_of(&pose, half);
                    if world[0] < b.x0 || world[0] > b.x1 || world[1] < b.y0 || world[1] > b.y1 {
                        continue;
                    }
                    let Some(local) = item_point(&pose, half, world) else {
                        continue;
                    };
                    (local, half)
                }
                None => {
                    if (world[0] < pl.bx0[i]
                        || world[0] > pl.bx1[i]
                        || world[1] < pl.by0[i]
                        || world[1] > pl.by1[i])
                        && !self.window_overhangs(row)
                    {
                        continue;
                    }
                    let Some(local) = self.world_to_item(row, world) else {
                        continue;
                    };
                    (local, pl.half_ext[i])
                }
            };
            if (local[0] < 0.0 || local[1] < 0.0 || local[0] > 2.0 * h[0] || local[1] > 2.0 * h[1])
                && (held_row || !self.window_part_at(row, local))
            {
                continue;
            }
            if pl.clip[i] != 0 && !self.layout_shows(row, local) {
                continue;
            }
            if let Some(hit) = self.hit_content(
                o,
                view,
                world,
                row,
                local,
                self.shell.views[view as usize].level_of(row),
                wheel,
                held,
            ) {
                return Some(hit);
            }
        }
        None
    }

    /// What row `row` of view `view` takes at item-space point `local` inside its box, by its
    /// content, the row drawn at level `lod` (the flat test and the spatial one share it, DW-19):
    /// `None` where the row lets the point through to what lies below.
    #[allow(
        clippy::too_many_arguments,
        reason = "the inputs of one hit: where, what, at which level, for what"
    )]
    pub(crate) fn hit_content(
        &self,
        o: usize,
        view: u32,
        world: [f64; 2],
        row: Row,
        local: [f32; 2],
        lod: Lod,
        wheel: bool,
        held: Option<&HeldBack>,
    ) -> Option<Hit> {
        if self.shell.placements.flags[row as usize]
            & crate::shell::placements::pl_flags::PRESENTATION
            != 0
        {
            return None;
        }
        let flipped = self.outputs[o].flipped_turn;
        match self.shell.placements.content[row as usize] {
            ContentRef::Window(window)
                if !self
                    .surfaces
                    .windows
                    .get(window as usize)
                    .is_some_and(|w| w.mapped) =>
            {
                None
            }
            ContentRef::Window(window) => Some(Hit::Window {
                view,
                world,
                row,
                window,
                local,
            }),
            ContentRef::Native(item) => {
                let map = self
                    .items
                    .get(item as usize)
                    .and_then(|it| it.hits.for_flipped(flipped));
                let below_live = lod < Lod::Live;
                let picker = self.is_picker(item);
                let map = match map {
                    Some(map) if !below_live => map,
                    _ => {
                        if wheel && !picker {
                            return None;
                        }
                        let body = match map {
                            Some(map) if !map.is_empty() => {
                                self.region_at(map, local, false, held).is_some()
                            }
                            _ => true,
                        };
                        if !body {
                            return None;
                        }
                        return Some(Hit::Item {
                            view,
                            world,
                            row,
                            item,
                            region: None,
                            local,
                        });
                    }
                };
                let region = if wheel {
                    self.region_at(map, local, true, None)
                        .or_else(|| self.region_at(map, local, false, None))
                } else {
                    self.region_at(map, local, false, held)
                };
                if region.is_none() && !picker {
                    return None;
                }
                Some(Hit::Item {
                    view,
                    world,
                    row,
                    item,
                    region,
                    local,
                })
            }
            ContentRef::None => None,
        }
    }

    /// Whether item `item`'s hit map has an edit-mode body (`hit_flags::EDIT_BODY`): an element
    /// that keeps its controls' presses in edit mode (DS-38). Read once per press, from the map's
    /// flags together (no scan of its regions).
    fn has_edit_body(&self, o: usize, item: ItemId) -> bool {
        let flipped = self.outputs[o].flipped_turn;
        self.items
            .get(item as usize)
            .and_then(|it| it.hits.for_flipped(flipped))
            .is_some_and(|m| m.flags() & hit_flags::EDIT_BODY != 0)
    }

    /// Whether a move or resize begun on `hit` grabs a Sand or Castle in edit mode (not an
    /// element with an edit-mode body of its own): its content no longer has the keyboard, as the
    /// old edit mode cleared the focus when it took the press.
    fn edit_grab(&self, o: usize, hit: &Hit) -> bool {
        self.seat.mode == Mode::Edit
            && matches!(*hit, Hit::Item { item, .. } if !self.has_edit_body(o, item))
    }

    /// The topmost region of `map` under the item-space point `p` (later regions lie above
    /// earlier ones): for the wheel, one that scrolls or asks for it (`WHEEL`); else one that
    /// does not scroll (presses and hover).
    fn region_at(
        &self,
        map: &HitMap,
        p: [f32; 2],
        wheel: bool,
        held: Option<&HeldBack>,
    ) -> Option<(NodeRef, u32, u32, [f32; 2], CursorShape, u32)> {
        let scrolls_held = held.filter(|h| h.has_scrolls());
        use crate::scene::nodes::{apply, invert};
        let nodes = &self.nodes;
        let into = |slot: u32, p: [f32; 2]| -> Option<[f32; 2]> {
            if slot == 0 {
                return Some(p);
            }
            nodes
                .composed(slot)
                .and_then(|xf| invert(&xf))
                .map(|inv| apply(&inv, p))
        };
        let edit = self.seat.mode == Mode::Edit;
        for r in map.regions().iter().rev() {
            if r.flags & hit_flags::PASS != 0 {
                continue;
            }
            if r.flags & hit_flags::EDIT_BODY != 0 && !edit {
                continue;
            }
            let scrolls = r.flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0;
            let takes = if wheel {
                scrolls || r.flags & hit_flags::WHEEL != 0
            } else {
                !scrolls
            };
            if !takes {
                continue;
            }
            let space = if scrolls {
                nodes.parent_of(r.node).unwrap_or(0)
            } else {
                r.node
            };
            let p = match scrolls_held {
                Some(h) if space != 0 => self.displayed_point(space, p, h),
                _ => p,
            };
            let Some(q) = into(space, p) else {
                continue;
            };
            if r.contains(q) && self.region_unclipped(map, r, p, scrolls_held) {
                return Some((r.target, r.bind_gen, r.flags, q, r.cursor, r.node));
            }
        }
        None
    }

    /// Whether the item-space point `p` lies inside the clip of region `r` and of every region
    /// enclosing it (`HitRegion::clip`, `parent`): a row of a list is hit only where its viewport —
    /// and any viewport around that one — shows it.
    fn region_unclipped(
        &self,
        map: &HitMap,
        r: &lince_wire::HitRegion,
        p: [f32; 2],
        held: Option<&HeldBack>,
    ) -> bool {
        let mut at = Some(r);
        let mut guard = 0;
        while let Some(reg) = at {
            if reg.clip != 0 && !self.point_in_clip(reg.clip, p, held) {
                return false;
            }
            guard += 1;
            at = if reg.parent == lince_wire::hit::NO_PARENT || guard > 64 {
                None
            } else {
                map.regions().get(reg.parent as usize)
            };
        }
        true
    }

    /// Whether the item-space point `p` lies inside clip `slot` (its rectangle in its node's space,
    /// rounded corners included). A clip the Stage does not know clips nothing.
    fn point_in_clip(&self, slot: u32, p: [f32; 2], held: Option<&HeldBack>) -> bool {
        use crate::scene::nodes::{apply, invert};
        let Some(&(node, rect, radii)) = self.seat.clips.get(&slot) else {
            return true;
        };
        let p = match held {
            Some(h) if node != 0 => self.displayed_point(node, p, h),
            _ => p,
        };
        let q = if node == 0 {
            p
        } else {
            match self.nodes.composed(node).and_then(|xf| invert(&xf)) {
                Some(inv) => apply(&inv, p),
                None => return false,
            }
        };
        let r = radii.iter().fold(0.0f32, |a, &b| a.max(b));
        let shape = if r > 0.0 {
            lince_wire::HitShape::RRect(r)
        } else {
            lince_wire::HitShape::Rect
        };
        lince_wire::HitRegion {
            shape,
            ..lince_wire::HitRegion::rect(rect, NodeRef(0), 0, 0, CursorShape::Default)
        }
        .contains(q)
    }

    /// The gate can distinguish a pinch which hit a movable Sand from one
    /// in the background without exposing any private hit map.
    pub fn hand_dragging(&self, item: ItemId) -> bool {
        self.seat.hand_owner == Some(item)
    }

    pub fn hand_pointing(&self, item: ItemId) -> bool {
        self.seat.hand_cursor.is_some_and(|(owner, ..)| owner == item)
    }

    fn cancel_projected(&mut self) {
        self.end_projected_grab();
        if let Some(live) = std::mem::take(&mut self.seat.projected_release).upgrade() {
            live.store(false, Ordering::Release);
        }
    }

    fn end_projected_grab(&mut self) {
        if let Some((_, live)) = self.seat.projected_grab.take() {
            live.store(false, Ordering::Release);
        }
    }

    /// The physical surface owns its hit map. The seat still owns focus
    /// and Escape, including when a motion is waiting in the surface queue.
    pub fn projected_hand(&mut self, item: ItemId, motion: HandMotion) -> Arc<std::sync::atomic::AtomicBool> {
        use std::sync::atomic::AtomicBool;
        match motion {
            HandMotion::Begin(_) if self.seat.grab == Grab::None && self.session_active() => {
                self.cancel_projected();
                let held = Arc::new(AtomicBool::new(true));
                self.seat.projected_grab = Some((item, held.clone()));
                held
            }
            HandMotion::Move(_) | HandMotion::End(_) if self.seat.projected_grab.as_ref()
                .is_some_and(|(id,_)| *id==item) => {
                let live = self.seat.projected_grab.as_ref().unwrap().1.clone();
                if matches!(motion, HandMotion::End(_)) {
                    self.seat.projected_grab = None;
                    self.seat.projected_release = Arc::downgrade(&live);
                }
                live
            }
            HandMotion::Hover(_) => {
                self.end_projected_grab();
                Arc::new(AtomicBool::new(true))
            }
            HandMotion::Cancel => {
                self.cancel_projected();
                Arc::new(AtomicBool::new(true))
            }
            _ => Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn cancel_hand(&mut self) {
        self.cancel_projected();
        self.seat.hand_cursor = None;
        if self.seat.hand_owner.is_some() { self.cancel_manipulation(); }
    }

    pub fn hand_motion(&mut self, item: ItemId, output: usize, motion: HandMotion) {
        if self.hand_pointing(item) { self.seat.hand_cursor = None; }
        let mine = self.seat.hand_owner == Some(item);
        let Some((view, workspace)) = self.item_row(item).and_then(|r| {
            let ws = self.shell.placements.workspace[r as usize];
            self.shell
                .views
                .iter()
                .position(|v| {
                    usize::from(v.output) == output
                        && v.workspace == ws
                        && v.kind == crate::shell::view::ViewKind::Canvas
                })
                .map(|i| (i as u32, ws))
        }) else {
            if mine {
                self.cancel_manipulation();
            }
            return;
        };
        if !self.session_active()
            || self.is_spatial(view)
            || self.seat.program_drag
            || matches!(motion, HandMotion::Cancel)
        {
            if mine {
                self.cancel_manipulation();
            }
            return;
        }
        let v = &self.shell.views[view as usize];
        let target = v.target;
        let extent = [
            f64::from(target.x1 - target.x0),
            f64::from(target.y1 - target.y0),
        ];
        let point = match motion {
            HandMotion::Pan(d) => {
                if self.seat.grab == Grab::None && d.iter().all(|n| n.is_finite()) {
                    let ppu = v.px_per_unit().max(0.0001);
                    let c = v.camera.centre;
                    let z = v.camera.zoom;
                    self.user_camera(
                        view,
                        [
                            c[0] + f64::from(d[0]) * extent[0] / ppu,
                            c[1] + f64::from(d[1]) * extent[1] / ppu,
                        ],
                        z,
                    );
                }
                return;
            }
            HandMotion::Hover(p) | HandMotion::Begin(p) | HandMotion::Move(p) | HandMotion::End(p) => p,
            HandMotion::Cancel => return,
        };
        if !point
            .iter()
            .all(|n| n.is_finite() && (0.0..=1.0).contains(n))
        {
            if mine {
                self.cancel_manipulation();
            }
            return;
        }
        let pos = [
            f64::from(target.x0) + extent[0] * f64::from(point[0]),
            f64::from(target.y0) + extent[1] * f64::from(point[1]),
        ];
        if mine || self.seat.grab == Grab::None {
            self.seat.hand_cursor = Some((item, output, pos.map(|p| p as f32)));
            self.arm_dirty(now_ns());
        }
        match motion {
            HandMotion::Hover(_) if !mine => {}
            HandMotion::Begin(_) if self.seat.grab == Grab::None => {
                let Some(hit) = self.hit_displayed(output, pos) else {
                    return;
                };
                if !self.gate_allows(&hit, Gesture::Move) {
                    return;
                }
                let row = match hit {
                    Hit::Item { row, view: v, .. } | Hit::Window { row, view: v, .. }
                        if v == view =>
                    {
                        row
                    }
                    _ => return,
                };
                if self.shell.placements.workspace[row as usize] != workspace {
                    return;
                }
                let focus = match hit {
                    Hit::Item { item, .. } => Target::Native(item),
                    Hit::Window { window, .. } => Target::Program(window),
                    _ => return,
                };
                self.select_rows(&[row]);
                self.set_focus(focus, false);
                self.seat.hand_cursor = Some((item, output, pos.map(|p| p as f32)));
                let origin = self.shell.placements.resolved[row as usize].pos;
                let world = hit.world();
                self.seat.grab = Grab::Move {
                    row,
                    view,
                    offset: [world[0] - origin[0], world[1] - origin[1]],
                    start: [origin[0], origin[1]],
                };
                self.seat.hand_owner = Some(item);
                self.seat.drag_button = 0;
                self.seat.moving = self.companions(output, row);
                self.lift_result_rows(row);
                if self.is_graph_body(row) {
                    self.hold_body(row);
                }
                for k in 0..self.seat.moving.len() {
                    let r = self.seat.moving[k].0;
                    if self.is_graph_body(r) {
                        self.hold_body(r);
                    }
                }
            }
            HandMotion::Move(_) | HandMotion::End(_)
                if mine && matches!(self.seat.grab,Grab::Move{view:v,..} if v==view) =>
            {
                self.pointer_motion(output, pos, now_ns());
                if matches!(motion, HandMotion::End(_)) {
                    self.seat.hand_owner = None;
                    self.pointer_release(output, pos, 0, now_ns());
                }
            }
            _ => {
                if mine {
                    self.cancel_manipulation();
                }
            }
        }
    }

    /// A pointer event on output `o` at device point `pos` (`StageCtl::Pointer`, and the
    /// display-plane host's input).
    pub fn pointer(&mut self, o: usize, pos: [f64; 2], kind: PointerCtl, t_dev: Ns) {
        if o >= self.outputs.len() {
            return;
        }
        self.guest_host_input(now_ns());
        self.seat.hand_cursor = None;
        if matches!(kind, PointerCtl::Press { .. } | PointerCtl::Leave) { self.cancel_projected(); }
        if self.seat.hand_owner.is_some()
            && matches!(kind, PointerCtl::Press { .. } | PointerCtl::Leave)
        {
            self.cancel_manipulation();
        }
        if self.seat.hand_owner.is_some()
            && matches!(
                kind,
                PointerCtl::Motion | PointerCtl::Relative { .. } | PointerCtl::Release { .. }
            )
        {
            return;
        }
        if !matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. }) {
            self.flush_motion();
        }
        if matches!(kind, PointerCtl::Leave) {
            self.pointer_left(t_dev);
            self.flush_deliveries();
            self.arm_dirty(now_ns());
            return;
        }
        let pos = match kind {
            PointerCtl::Motion => match self.constrained_motion(o, pos) {
                Some(p) => p,
                None => return,
            },
            PointerCtl::Relative { delta, unaccel } => {
                match self.pointer_relative(o, pos, delta, unaccel, t_dev) {
                    Some(p) if o == self.seat.output && p == self.seat.pos => {
                        self.flush_deliveries();
                        return;
                    }
                    Some(p) => p,
                    None => {
                        self.flush_deliveries();
                        return;
                    }
                }
            }
            _ => pos,
        };
        if matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. })
            && (o != self.seat.output || pos != self.seat.pos)
        {
            self.pointer_moved_by_user();
        }
        self.seat.output = o;
        self.seat.pos = pos;
        #[cfg(feature = "measure")]
        let (t_stage, seq0, grab0) = (now_ns(), self.input_seq, self.seat.grab);
        #[cfg(feature = "measure")]
        {
            self.seat.reacted = false;
        }
        if matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. })
            && matches!(self.seat.grab, Grab::None | Grab::Program { .. })
            && !self.seat.program_drag
            && self.confined_motion(o, pos, t_dev)
        {
            self.arm_dirty(now_ns());
            return;
        }
        if matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. })
            && self.seat.grab == Grab::None
            && !self.seat.program_drag
            && self.hover_motion(o, pos, t_dev)
        {
            self.arm_dirty(now_ns());
            return;
        }
        if self.seat.program_drag {
            match kind {
                PointerCtl::Motion | PointerCtl::Relative { .. } => {
                    self.drag_event(o, pos, None, t_dev)
                }
                PointerCtl::Release { button } => self.drag_event(o, pos, Some(button), t_dev),
                _ => {}
            }
            self.arm_dirty(now_ns());
            return;
        }
        match kind {
            PointerCtl::Motion | PointerCtl::Relative { .. } => self.pointer_motion(o, pos, t_dev),
            PointerCtl::Press { button } => self.pointer_press(o, pos, button, t_dev),
            PointerCtl::Release { button } => self.pointer_release(o, pos, button, t_dev),
            PointerCtl::Wheel { steps } => {
                self.pointer_axis(o, pos, AxisFrame::wheel(steps), t_dev)
            }
            PointerCtl::Axis(frame) => self.pointer_axis(o, pos, frame, t_dev),
            PointerCtl::Gesture(g) => self.pointer_gesture(o, pos, g, t_dev),
            PointerCtl::Leave => {}
        }
        #[cfg(feature = "measure")]
        self.trace_pointer(o, kind, t_dev, t_stage, seq0, grab0);
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    /// The pointer input just handled, traced for the latency split if the Stage or Content
    /// reacted to it visibly.
    #[cfg(feature = "measure")]
    fn trace_pointer(
        &mut self,
        o: usize,
        kind: PointerCtl,
        t_dev: Ns,
        t_stage: Ns,
        seq0: InputSeq,
        grab0: Grab,
    ) {
        let traced = match kind {
            PointerCtl::Motion | PointerCtl::Relative { .. }
                if self.seat.reacted
                    && matches!(
                        grab0,
                        Grab::Pan { .. }
                            | Grab::Look { .. }
                            | Grab::Move { .. }
                            | Grab::Resize { .. }
                    ) =>
            {
                Some((InputClass::Motion, true))
            }
            PointerCtl::Wheel { .. } | PointerCtl::Axis(_) if self.seat.reacted => {
                Some((InputClass::Wheel, true))
            }
            PointerCtl::Press { .. }
                if self.input_seq > seq0 && matches!(self.seat.grab, Grab::Content { .. }) =>
            {
                Some((InputClass::Button, false))
            }
            _ => None,
        };
        if let Some((class, stage_only)) = traced {
            self.trace(InputTrace {
                seq: self.input_seq,
                class,
                stage_only,
                output: o as u8,
                t_dev,
                t_stage,
                t_routed: now_ns(),
                t_answered: 0,
            });
        }
    }

    /// The window that has the pointer now: the one an implicit grab holds, else the one under it.
    /// A motion with no grab (DS-39). Over the program window the cache holds, it is that
    /// program's at once, for a rectangle test whatever the canvas holds. Elsewhere the interface's
    /// own hover work runs once per turn, at the newest point — unless the screen changed since the
    /// last full test, which then runs now: it finds a window a program may have under the
    /// pointer, so that none of its motion waits. Returns whether the motion was handled.
    fn hover_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) -> bool {
        if let Some((window, local)) = self.cached_window_at(o, pos) {
            self.seat.motion_due = None;
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Motion { local },
                time: t_dev,
            });
            return true;
        }
        if self.seat.hover_tested == Some((o, self.status.flips[o].load(Ordering::Relaxed))) {
            self.seat.motion_due = Some((o, pos, t_dev));
            return true;
        }
        false
    }

    /// The interface's own hover work for the newest motion it has not handled (DS-39): once per
    /// turn, and before a button, the wheel or a gesture.
    pub(crate) fn flush_motion(&mut self) {
        if let Some((o, pos, t)) = self.seat.motion_due.take() {
            self.pointer_motion(o, pos, t);
            self.flush_deliveries();
            self.arm_dirty(now_ns());
        }
    }

    /// After a full hover test: the program window under the pointer has it, and is cached; or
    /// none has, as of this frame of the output. The window that had it before gets `Leave`
    /// (DS-40), before anything the new target gets.
    fn note_pointer_target(&mut self, o: usize, hit: Option<&Hit>, t_dev: Ns) {
        if self.seat.pointer_focus.is_some_and(|w| self.holds_lock(w)) {
            return;
        }
        let now = match hit {
            Some(&Hit::Window { window, .. }) => Some(window),
            _ => None,
        };
        if let Some(was) = self.seat.pointer_focus
            && now != Some(was)
        {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: was,
                ev: ProgramEv::Leave {},
                time: t_dev,
            });
        }
        match hit {
            Some(&Hit::Window {
                view, row, window, ..
            }) => {
                self.seat.pointer_focus = Some(window);
                self.seat.hover_tested = None;
                self.seat.ptr_cache = self.pointer_cache(o, view, row, window);
            }
            _ => {
                self.seat.pointer_focus = None;
                self.seat.ptr_cache = None;
                self.seat.hover_tested = Some((o, self.status.flips[o].load(Ordering::Relaxed)));
            }
        }
    }

    /// The window the cache holds, and the point in its space, when `pos` on output `o` is still
    /// its: same output and frame, inside its box and under nothing, the window where it was and
    /// its view's camera unchanged. O(boxes above it), whatever the canvas holds.
    fn cached_window_at(&self, o: usize, pos: [f64; 2]) -> Option<(WindowId, [f32; 2])> {
        let c = self.seat.ptr_cache.as_ref()?;
        if c.output != o
            || c.flips != self.status.flips[o].load(Ordering::Relaxed)
            || !c.covers(pos)
        {
            return None;
        }
        let pl = &self.shell.placements;
        let i = c.row as usize;
        if self.window_row(c.window) != Some(c.row)
            || pl.hidden(c.row)
            || [pl.bx0[i], pl.by0[i], pl.bx1[i], pl.by1[i]] != c.bounds
        {
            return None;
        }
        let v = &self.shell.views[c.view as usize];
        if v.camera != c.camera {
            return None;
        }
        let local = self.world_to_item(c.row, view_point_with(v, &v.camera, pos))?;
        Some((c.window, local))
    }

    /// The cache for window `window` (row `row`) of view `view` on output `o`: its box on the
    /// output and the boxes above it there — O(visible rows) once per frame at most. `None` where
    /// a box is no exact test: a rotated view or window, a spatial view.
    fn pointer_cache(
        &self,
        o: usize,
        view: u32,
        row: Row,
        window: WindowId,
    ) -> Option<PointerCache> {
        use crate::geom::DRect;
        let pl = &self.shell.placements;
        let v = &self.shell.views[view as usize];
        let i = row as usize;
        if v.camera.rot != 0.0 || pl.resolved[i].is_rotated() || self.is_spatial(view) {
            return None;
        }
        let device = |v: &crate::shell::view::View, j: usize| {
            let r = v.device_rect(
                &DRect {
                    x0: pl.bx0[j],
                    y0: pl.by0[j],
                    x1: pl.bx1[j],
                    y1: pl.by1[j],
                },
                0,
            );
            [r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64]
        };
        let meets =
            |a: &[f64; 4], b: &[f64; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        let t = v.target;
        let own = device(v, i);
        let rect = [
            own[0].max(t.x0 as f64),
            own[1].max(t.y0 as f64),
            own[2].min(t.x1 as f64),
            own[3].min(t.y1 as f64),
        ];
        let mut above = Vec::new();
        let k = v.visible.iter().position(|r| r.row == row)?;
        let takes = |r: &crate::shell::view::VisRow| {
            r.lod != Lod::Hidden && pl.content[r.row as usize] != ContentRef::None
        };
        for r in &v.visible[k + 1..] {
            let b = device(v, r.row as usize);
            if takes(r) && meets(&b, &rect) {
                above.push(b);
            }
        }
        let views = &self.outputs[o].views;
        let at = views.iter().position(|&x| x == view)?;
        for &w in &views[at + 1..] {
            let vw = &self.shell.views[w as usize];
            for r in &vw.visible {
                let b = device(vw, r.row as usize);
                if takes(r) && meets(&b, &rect) {
                    above.push(b);
                }
            }
        }
        Some(PointerCache {
            output: o,
            window,
            row,
            view,
            rect,
            above,
            flips: self.status.flips[o].load(Ordering::Relaxed),
            bounds: [pl.bx0[i], pl.by0[i], pl.bx1[i], pl.by1[i]],
            camera: v.camera,
        })
    }

    fn pointer_window(&self, o: usize, pos: [f64; 2]) -> Option<WindowId> {
        if let Grab::Program { window, .. } = self.seat.grab {
            return Some(window);
        }
        if let Some((window, _)) = self.cached_window_at(o, pos) {
            return Some(window);
        }
        if self.seat.hover_tested == Some((o, self.status.flips[o].load(Ordering::Relaxed))) {
            return None;
        }
        match self.hit(o, pos) {
            Some(Hit::Window { window, .. }) => Some(window),
            _ => None,
        }
    }

    /// Relative device motion: the window with the pointer gets the deltas; under its lock the
    /// cursor stays (`None`: no motion at all), under its confinement the new point is clamped
    /// into the region. Returns where the pointer goes.
    fn pointer_relative(
        &mut self,
        o: usize,
        pos: [f64; 2],
        delta: [f64; 2],
        unaccel: [f64; 2],
        t_dev: Ns,
    ) -> Option<[f64; 2]> {
        let window = match self
            .seat
            .pointer_focus
            .filter(|w| self.seat.constraints.contains_key(w))
        {
            Some(w) => Some(w),
            None => self.pointer_window(o, self.seat.pos),
        };
        if let Some(w) = window {
            let ev = ProgramEv::RelativeMotion {
                delta,
                unaccel,
                time_us: t_dev / 1_000,
            };
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: w,
                ev,
                time: t_dev,
            });
        }
        let Some(w) = window else {
            return Some(pos);
        };
        match self.seat.constraints.get(&w) {
            Some(PointerConstraint::Lock) => None,
            Some(PointerConstraint::Confine { region }) => self.confined_point(o, w, region, pos),
            None => Some(pos),
        }
    }

    /// The program window that has the pointer: the one holding an implicit grab, else the one
    /// the last full hover test found under it.
    fn pointer_program(&self) -> Option<WindowId> {
        match self.seat.grab {
            Grab::Program { window, .. } => Some(window),
            _ => self.seat.pointer_focus,
        }
    }

    /// The window that confines or locks the pointer and has it (DS-45, DS-73): while it does, the
    /// pointer is its own — motion, buttons and the wheel — whatever native content covers part
    /// of the window (a card above it must not take the pointer, which would end the constraint).
    fn confining_window(&self) -> Option<WindowId> {
        if self.seat.constraints.is_empty() {
            return None;
        }
        let w = self.pointer_program()?;
        self.seat.constraints.contains_key(&w).then_some(w)
    }

    /// Whether `window` holds a lock (DS-73): the pointer is its own and does not move.
    fn holds_lock(&self, window: WindowId) -> bool {
        matches!(
            self.seat.constraints.get(&window),
            Some(PointerConstraint::Lock)
        )
    }

    /// A motion to `pos` (clamped into the region already) while a window confines the pointer:
    /// that window's, at once, with no hit test. Returns whether it was.
    fn confined_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) -> bool {
        let Some(w) = self.confining_window() else {
            return false;
        };
        let Some(local) = self.window_local_at(o, pos, w) else {
            return false;
        };
        self.seat.motion_due = None;
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: w,
            ev: ProgramEv::Motion { local },
            time: t_dev,
        });
        true
    }

    /// What a press or the wheel at `pos` of output `o` reaches while a window confines or locks
    /// the pointer (DS-45, DS-73): that window, at the point in its space, when its box there
    /// contains it; under a lock wherever the held point is, clamped into the box (a locked
    /// program reads no position, and the point may have moved off the window before the lock was
    /// known).
    fn confined_hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        let window = self.confining_window()?;
        let row = self.window_row(window)?;
        let view = self.view_of_row(o, row)?;
        let world = self.view_point(view, pos);
        let local = self.world_to_item(row, world)?;
        let h = self.shell.placements.half_ext[row as usize];
        let inside =
            local[0] >= 0.0 && local[1] >= 0.0 && local[0] <= 2.0 * h[0] && local[1] <= 2.0 * h[1];
        if inside {
            return Some(Hit::Window {
                view,
                world,
                row,
                window,
                local,
            });
        }
        self.holds_lock(window).then(|| Hit::Window {
            view,
            world,
            row,
            window,
            local: [
                local[0].clamp(0.0, 2.0 * h[0]),
                local[1].clamp(0.0, 2.0 * h[1]),
            ],
        })
    }

    /// Whether the tutorial's gate lets a press with gesture `g` reach what `hit` found (TU26,
    /// DS-52): everything with no gate; with one, a listed element (only its node, when one is
    /// listed), a region flagged `NAVIGATE` on any element, a pan of the canvas, and a program
    /// window's own input.
    pub(crate) fn gate_allows(&self, hit: &Hit, g: Gesture) -> bool {
        let Some(allow) = &self.screen.gate else {
            return true;
        };
        match *hit {
            Hit::Window { .. } => g == Gesture::Content,
            Hit::Background { .. } => g == Gesture::Pan,
            Hit::Item { item, region, .. } => {
                if g == Gesture::Content && region.is_some_and(|r| r.2 & hit_flags::NAVIGATE != 0) {
                    return true;
                }
                match allow.iter().find(|(i, _)| *i == item) {
                    Some((_, None)) => true,
                    Some((_, Some(node))) => {
                        g == Gesture::Content && region.is_some_and(|r| r.0 == *node)
                    }
                    None => false,
                }
            }
        }
    }

    /// Where an absolute motion to `pos` puts the pointer under the constraint of the window that
    /// has it (DS-40): `None` under a lock (the cursor stays where it is), the nearest point of the
    /// region under a confinement, else `pos`. O(1): that window's constraint only.
    fn constrained_motion(&self, o: usize, pos: [f64; 2]) -> Option<[f64; 2]> {
        let Some(w) = self
            .pointer_program()
            .filter(|_| !self.seat.constraints.is_empty())
        else {
            return Some(pos);
        };
        match self.seat.constraints.get(&w) {
            Some(PointerConstraint::Lock) => None,
            Some(PointerConstraint::Confine { region }) => {
                Some(self.confined_point(o, w, region, pos).unwrap_or(pos))
            }
            None => Some(pos),
        }
    }

    /// The point of window `w`'s confinement `region` nearest to `pos` (device px of output `o`),
    /// in device px: `pos` itself when inside. `None` when the window is not shown there.
    fn confined_point(
        &self,
        o: usize,
        w: WindowId,
        region: &[[f32; 4]],
        pos: [f64; 2],
    ) -> Option<[f64; 2]> {
        let row = self.window_row(w)?;
        let view = self.view_of_row(o, row)?;
        let local = self.world_to_item(row, self.view_point(view, pos))?;
        let h = self.shell.placements.half_ext[row as usize];
        let q = confine(local, region, [2.0 * h[0], 2.0 * h[1]]);
        if q == local {
            return Some(pos);
        }
        Some(self.item_to_device(row, view, q))
    }

    /// A point of row `row`'s own space (logical px from its box's top-left corner) in device px
    /// of the output of view `view`: through the placement and the camera.
    fn item_to_device(&self, row: Row, view: u32, q: [f32; 2]) -> [f64; 2] {
        let r = self.shell.placements.root(row);
        let origin = [
            r.cell[0] as f64 * 64.0 + r.off[0] as f64,
            r.cell[1] as f64 * 64.0 + r.off[1] as f64,
        ];
        let world = [
            origin[0] + r.m0[0] as f64 * q[0] as f64 + r.m1[0] as f64 * q[1] as f64,
            origin[1] + r.m0[1] as f64 * q[0] as f64 + r.m1[1] as f64 * q[1] as f64,
        ];
        let v = &self.shell.views[view as usize];
        let t = v.target;
        let ppu = v.px_per_unit();
        let (s, c) = (v.camera.rot as f64).sin_cos();
        let (dx, dy) = (world[0] - v.camera.centre[0], world[1] - v.camera.centre[1]);
        [
            t.x0 as f64 + t.width() as f64 * 0.5 + (c * dx + s * dy) * ppu,
            t.y0 as f64 + t.height() as f64 * 0.5 + (-s * dx + c * dy) * ppu,
        ]
    }

    /// Window `w`'s confinement on output `o` in device px, as rectangles x0, y0, x1, y1: each
    /// rectangle of `region` (the whole window when it has none) through the placement and the
    /// camera — its bounds when either is rotated — cut to the window's box shown in its view.
    fn confine_device_rects(
        &self,
        o: usize,
        w: WindowId,
        region: &[[f32; 4]],
        out: &mut Vec<[f64; 4]>,
    ) {
        let (Some(row), Some(view)) = (
            self.window_row(w),
            self.window_row(w).and_then(|r| self.view_of_row(o, r)),
        ) else {
            return;
        };
        let h = self.shell.placements.half_ext[row as usize];
        let whole = [[0.0, 0.0, 2.0 * h[0], 2.0 * h[1]]];
        let rects: &[[f32; 4]] = if region.is_empty() { &whole } else { region };
        let bounds = |r: &[f32; 4]| {
            let corners = [
                [r[0], r[1]],
                [r[0] + r[2], r[1]],
                [r[0], r[1] + r[3]],
                [r[0] + r[2], r[1] + r[3]],
            ]
            .map(|q| self.item_to_device(row, view, q));
            let x = corners.map(|c| c[0]);
            let y = corners.map(|c| c[1]);
            [
                x.iter().copied().fold(f64::INFINITY, f64::min),
                y.iter().copied().fold(f64::INFINITY, f64::min),
                x.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                y.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ]
        };
        let shown = bounds(&whole[0]);
        let t = self.shell.views[view as usize].target;
        let clip = [
            shown[0].max(t.x0 as f64),
            shown[1].max(t.y0 as f64),
            shown[2].min(t.x1 as f64),
            shown[3].min(t.y1 as f64),
        ];
        for r in rects {
            let b = bounds(r);
            let b = [
                b[0].max(clip[0]),
                b[1].max(clip[1]),
                b[2].min(clip[2]),
                b[3].min(clip[3]),
            ];
            if b[2] > b[0] && b[3] > b[1] {
                out.push(b);
            }
        }
    }

    /// What the host should do to its parent's pointer now (DS-39, DS-40): lock or confine it
    /// while the window with the pointer holds a lock or a confinement, else nothing. Asks the host
    /// only when that changed. While a confinement is active it runs once per turn (the window or
    /// the camera may move it): a few rectangles mapped, nothing allocated.
    fn sync_host_constraint(&mut self) {
        let o = self.seat.output;
        let mut rects = std::mem::take(&mut self.seat.confine_scratch);
        rects.clear();
        let want = match self
            .pointer_program()
            .and_then(|w| self.seat.constraints.get(&w).map(|c| (w, c)))
        {
            Some((_, PointerConstraint::Lock)) => Some(false),
            Some((w, PointerConstraint::Confine { region })) => {
                self.confine_device_rects(o, w, region, &mut rects);
                Some(true)
            }
            None => None,
        };
        let same = match (&self.seat.host_constraint, want) {
            (None, None) => true,
            (Some((was, HostConstraintSent::Lock)), Some(false)) => *was == o,
            (Some((was, HostConstraintSent::Confine(r))), Some(true)) => *was == o && *r == rects,
            _ => false,
        };
        if !same {
            if let Some((was, _)) = self.seat.host_constraint.take()
                && (want.is_none() || was != o)
            {
                self.host.set_pointer_constraint(was, None);
            }
            self.seat.host_constraint = match want {
                Some(false) => {
                    self.host
                        .set_pointer_constraint(o, Some(HostConstraint::Lock));
                    Some((o, HostConstraintSent::Lock))
                }
                Some(true) => {
                    self.host
                        .set_pointer_constraint(o, Some(HostConstraint::Confine(&rects)));
                    Some((o, HostConstraintSent::Confine(rects.clone())))
                }
                None => None,
            };
        }
        self.seat.confine_scratch = rects;
    }

    /// A program's pointer constraint became active (`Some`) or ended (`None`), as the
    /// Compositor reports it (its I-04: while the window has the pointer and the keyboard). The
    /// host's parent pointer follows: locked, or confined to the region shown (DS-39, DS-40).
    pub fn set_pointer_constraint(
        &mut self,
        window: WindowId,
        constraint: Option<PointerConstraint>,
    ) {
        self.seat.ptr_cache = None;
        match constraint {
            Some(c) => {
                self.constrain_waiting_motion(window, &c);
                if matches!(c, PointerConstraint::Lock)
                    && matches!(self.seat.grab, Grab::None | Grab::Program { .. })
                {
                    self.seat.pointer_focus = Some(window);
                    if let Some((item, node)) = self.seat.hover.take() {
                        self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], now_ns());
                    }
                }
                self.seat.constraints.insert(window, c);
            }
            None => {
                self.seat.constraints.remove(&window);
            }
        }
        self.sync_host_constraint();
    }

    /// The absolute motion for `window` decided this turn and not yet handed to the glue, under the
    /// constraint `c` that just became active (DS-45): none under a lock (`zwp_locked_pointer_v1`:
    /// no `wl_pointer.motion` while locked), clamped into the region under a confinement.
    fn constrain_waiting_motion(&mut self, window: WindowId, c: &PointerConstraint) {
        match c {
            PointerConstraint::Lock => self.seat.program.retain(|i| {
                i.window != window
                    || !matches!(i.ev, ProgramEv::Motion { .. } | ProgramEv::Leave { .. })
            }),
            PointerConstraint::Confine { region } => {
                let Some(row) = self.window_row(window) else {
                    return;
                };
                let h = self.shell.placements.half_ext[row as usize];
                for i in self.seat.program.iter_mut().filter(|i| i.window == window) {
                    if let ProgramEv::Motion { local } = &mut i.ev {
                        *local = confine(*local, region, [2.0 * h[0], 2.0 * h[1]]);
                    }
                }
            }
        }
    }

    /// What window `window`'s program asked its pointer to show (DS-40): shown while the window
    /// has the pointer, on a cursor plane, or by a nested host's parent compositor.
    pub fn set_program_cursor(&mut self, window: WindowId, cursor: ProgramCursor) {
        self.seat.program_cursors.insert(window, cursor);
        self.sync_host_cursor();
    }

    /// The pointer is over `now` (a `HOVER` region) or over none: when that changes, Content
    /// hears the region left and the region entered, once each (a hover highlight). Nothing is
    /// sent for motion inside a region; the region comes from the hit test made for the cursor.
    fn hover_region(&mut self, now: Option<(ItemId, NodeRef, u32)>) {
        let was = self.seat.hover_region;
        if was.map(|(i, n, _)| (i, n)) == now.map(|(i, n, _)| (i, n)) {
            return;
        }
        if let Some((item, node, bind_gen)) = was {
            self.send_ui(UiEvent::Hover {
                item,
                node,
                bind_gen,
                on: false,
            });
        }
        if let Some((item, node, bind_gen)) = now {
            self.send_ui(UiEvent::Hover {
                item,
                node,
                bind_gen,
                on: true,
            });
        }
        self.seat.hover_region = now;
    }

    /// The pointer left every output (`PointerCtl::Leave`): native hover ends, the window that
    /// had the pointer gets `Leave`. A grab keeps everything until its release.
    fn pointer_left(&mut self, t_dev: Ns) {
        self.cancel_kanban_drag();
        self.cancel_live_rect();
        if self.seat.grab != Grab::None {
            return;
        }
        self.seat.motion_due = None;
        if let Some((item, node)) = self.seat.hover.take() {
            self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], t_dev);
        }
        self.reveal_hover(None, now_ns());
        self.tooltip_hover(None);
        self.hover_region(None);
        if self.seat.pointer_focus.is_some_and(|w| self.holds_lock(w)) {
            return;
        }
        self.seat.cursor = CursorShape::Default;
        if let Some(w) = self.seat.pointer_focus.take() {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: w,
                ev: ProgramEv::Leave {},
                time: t_dev,
            });
        }
        self.seat.ptr_cache = None;
        self.seat.hover_tested = None;
        self.sync_host_constraint();
    }

    /// Window `window` was unmapped (`Stage::unmap_window`): it no longer has the pointer, an
    /// implicit grab, a constraint or a cursor, and the host's parent pointer is let go if it held
    /// it (DS-40). The glue clears the constraint before; this is the Stage's own guarantee.
    pub(crate) fn input_window_unmapped(&mut self, window: WindowId) {
        self.guest_window_gone(window);
        if let Some(row) = self.window_row(window) {
            self.unselect_row(row);
            self.sizing_forget(row);
        }
        self.window_pins_unmapped(window);
        self.window_parents_unmapped(window);
        self.seat.constraints.remove(&window);
        self.seat.program_cursors.remove(&window);
        if matches!(self.seat.grab, Grab::Program { window: w, .. } if w == window) {
            self.seat.grab = Grab::None;
        }
        if self.seat.pointer_focus == Some(window) {
            self.seat.pointer_focus = None;
            self.seat.ptr_cache = None;
            self.seat.hover_tested = None;
        }
        self.sync_host_constraint();
        self.sync_host_cursor();
    }

    /// `ShellRequest::CloseWindows`: the user confirmed closing these program windows (the delete
    /// dialog's Delete, DS-48). Each mapped one's program is asked to close (`ProgramEv::Close`);
    /// it may ask to save first, and its window goes when it unmaps.
    pub fn close_windows(&mut self, windows: &[WindowId]) {
        for &window in windows {
            if self
                .surfaces
                .windows
                .get(window as usize)
                .is_some_and(|w| w.mapped)
            {
                self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Close {},
                    time: now_ns(),
                });
            } else {
                self.counters.requests_ignored += 1;
            }
        }
    }

    /// A program's drag started (`true`) or ended. While it lasts every pointer motion and the
    /// release go to the glue as `DragMotion` / `DragRelease`, `Escape` as `DragCancel`, and
    /// nothing native happens.
    pub fn set_program_drag(&mut self, on: bool) {
        self.seat.program_drag = on;
        if !on {
            self.end_canvas_drag(None);
            return;
        }
        self.seat.hover = None;
    }

    /// The rows that move with `row` (`05al` §1, companions): the rest of the selection when `row`
    /// is selected, else the rest of its group (DS-50), each with the view that shows it on output
    /// `o` and where it started.
    fn companions(&self, o: usize, row: Row) -> Vec<(Row, u32, [f64; 2])> {
        let rows: &[Row] = if self.seat.selection.contains(row) {
            self.seat.selection.rows()
        } else {
            match self.shell.groups.of(row) {
                Some(g) => self.shell.groups.members(g),
                None => return Vec::new(),
            }
        };
        let pl = &self.shell.placements;
        rows.iter()
            .copied()
            .filter(|&r| r != row && (r as usize) < pl.flags.len() && !pl.hidden(r))
            .filter_map(|r| {
                let v = self.view_of_row(o, r)?;
                let p = pl.resolved[r as usize].pos;
                Some((r, v, [p[0], p[1]]))
            })
            .collect()
    }

    /// The companions follow the dragged row by the same distance on screen (`05al` §1, §5): one
    /// pinned to the screen in screen terms, one on the canvas in its view's world units, through
    /// each view's zoom and rotation. O(companions) per motion; nothing re-encoded.
    fn move_companions(&mut self, row: Row, view: u32, start: [f64; 2]) {
        let p = self.shell.placements.resolved[row as usize].pos;
        let v = &self.shell.views[view as usize];
        let (s, c) = (v.camera.rot as f64).sin_cos();
        let k = v.px_per_unit();
        let (dx, dy) = ((p[0] - start[0]) * k, (p[1] - start[1]) * k);
        let dev = [c * dx + s * dy, -s * dx + c * dy];
        for i in 0..self.seat.moving.len() {
            let (r, cv, c0) = self.seat.moving[i];
            let w = &self.shell.views[cv as usize];
            let (s2, c2) = (w.camera.rot as f64).sin_cos();
            let k2 = w.px_per_unit().max(1e-12);
            self.move_row(
                r,
                c0[0] + (c2 * dev[0] - s2 * dev[1]) / k2,
                c0[1] + (s2 * dev[0] + c2 * dev[1]) / k2,
            );
            self.hold_moved(r);
        }
    }

    /// The companions of a resized row are scaled with it (`05al` §6, DS-51): its size went from
    /// `size0` to `size1` and its top-left from `tl0` to `tl1` (world units of `view`), so each
    /// axis that changed is scaled by `size1 / size0` about the point that stays put (its fixed
    /// edge); each companion's size and its distance from that point are scaled by the same
    /// factors — the figure is resized as a whole. A companion in another view (pinned to the
    /// screen) is scaled about the same point on screen. Content hears their sizes at most once a
    /// frame period (`flush_configures`). O(companions) per motion.
    fn resize_companions(
        &mut self,
        view: u32,
        tl0: [f64; 2],
        size0: [f32; 2],
        tl1: [f64; 2],
        size1: [f32; 2],
    ) {
        let f = [
            f64::from(size1[0]) / f64::from(size0[0]).max(1e-6),
            f64::from(size1[1]) / f64::from(size0[1]).max(1e-6),
        ];
        let fixed =
            |k: usize| ((1.0 - f[k]).abs() > 1e-9).then(|| (tl1[k] - tl0[k] * f[k]) / (1.0 - f[k]));
        let (fx, fy) = (fixed(0), fixed(1));
        let anchor = [fx.unwrap_or(tl0[0]), fy.unwrap_or(tl0[1])];
        let anchor_dev = self.world_to_device(view, anchor);
        let rot = f64::from(self.shell.views[view as usize].camera.rot);
        let now = now_ns();
        for i in 0..self.seat.resizing.len() {
            let (r, w, c0, s0) = self.seat.resizing[i];
            if self.shell.placements.flags[r as usize] & crate::shell::placements::pl_flags::REMOVED
                != 0
            {
                continue;
            }
            let a = if w == view {
                anchor
            } else {
                self.view_point(w, anchor_dev)
            };
            let m = figure_scaling(
                [fx.map_or(1.0, |_| f[0]), fy.map_or(1.0, |_| f[1])],
                f64::from(self.shell.views[w as usize].camera.rot) - rot,
            );
            let d = [c0[0] - a[0], c0[1] - a[1]];
            let c = [
                a[0] + m[0][0] * d[0] + m[0][1] * d[1],
                a[1] + m[1][0] * d[0] + m[1][1] * d[1],
            ];
            let (hw, hh) = (f64::from(s0[0]) * 0.5, f64::from(s0[1]) * 0.5);
            let size = [
                (2.0 * (m[0][0].abs() * hw + m[0][1].abs() * hh)).max(1.0) as f32,
                (2.0 * (m[1][0].abs() * hw + m[1][1].abs() * hh)).max(1.0) as f32,
            ];
            match self.shell.placements.content[r as usize] {
                ContentRef::Native(item) => self.resize_item_quietly(item, size, c, now),
                _ => self.resize_row(r, size, c),
            }
            self.hold_moved(r);
            self.hold_resized(r);
        }
    }

    /// An item's box takes `size` and `centre` without a `Configure` yet (DS-51): Content is told
    /// once a frame period at most, and at the release (`flush_configures`); until then its content
    /// is drawn as it was, from its top-left.
    fn resize_item_quietly(&mut self, item: ItemId, size: [f32; 2], centre: [f64; 2], now: Ns) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        self.hold_back_row(row);
        let old = self.row_text_bounds(row);
        self.damage_row(row, &old);
        let h = self.shell.placements.half_ext[row as usize];
        self.shell.placements.half_ext[row as usize] = [size[0] * 0.5, size[1] * 0.5, h[2]];
        self.move_item(item, centre[0], centre[1]);
        self.selected_resized(row);
        if !self.seat.configures.contains(&item) {
            self.seat.configures.push(item);
        }
        self.seat
            .configure_at
            .get_or_insert(now + CONFIGURE_EVERY_NS);
    }

    /// Tells Content the sizes of the items resized quietly (DS-51): once their frame period has
    /// passed, or at once with `now`.
    pub(crate) fn flush_configures(&mut self, now: bool) {
        let Some(at) = self.seat.configure_at else {
            return;
        };
        if !now && now_ns() < at {
            return;
        }
        self.seat.configure_at = None;
        for item in std::mem::take(&mut self.seat.configures) {
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let h = self.shell.placements.half_ext[row as usize];
            let it = &mut self.items[item as usize];
            it.size_serial += 1;
            let size_serial = it.size_serial;
            self.links.ui_tx.send(UiEvent::Configure {
                item,
                size_serial,
                size: [2.0 * h[0], 2.0 * h[1]],
                px_per_logical: 1.0,
            });
        }
    }

    /// World point `w` of view `view` in device px of its output.
    pub(crate) fn world_to_device(&self, view: u32, w: [f64; 2]) -> [f64; 2] {
        let v = &self.shell.views[view as usize];
        let t = v.target;
        let ppu = v.px_per_unit();
        let (s, c) = (v.camera.rot as f64).sin_cos();
        let (dx, dy) = (w[0] - v.camera.centre[0], w[1] - v.camera.centre[1]);
        [
            t.x0 as f64 + t.width() as f64 * 0.5 + (c * dx + s * dy) * ppu,
            t.y0 as f64 + t.height() as f64 * 0.5 + (-s * dx + c * dy) * ppu,
        ]
    }

    /// The rows of view `view`'s workspace whose boxes lie wholly inside world rectangle `r` (x0,
    /// y0, x1, y1): one pass over the bounds columns (`05al` §4). Hidden or removed rows and rows
    /// with no content are not selectable.
    fn rows_inside(&self, view: u32, r: [f64; 4]) -> Vec<Row> {
        let pl = &self.shell.placements;
        let Some(ws) = self
            .shell
            .workspaces
            .get(self.shell.views[view as usize].workspace as usize)
        else {
            return Vec::new();
        };
        ws.z_list
            .iter()
            .copied()
            .filter(|&row| {
                let i = row as usize;
                if pl.hidden(row) || pl.content[i] == ContentRef::None {
                    return false;
                }
                if ws.spatial.is_some() {
                    let [x, y, z] = pl.resolved[i].pos;
                    return (z - ws.view3d.working_plane).abs() <= ws.view3d.selection_depth * 0.5
                        && x >= r[0]
                        && x <= r[2]
                        && y >= r[1]
                        && y <= r[3];
                }
                pl.bx0[i] >= r[0] && pl.by0[i] >= r[1] && pl.bx1[i] <= r[2] && pl.by1[i] <= r[3]
            })
            .collect()
    }

    /// Damage over the border of world rectangle `r` of workspace `ws`, in every view of it: four
    /// strips 2 device px either side of each edge, above everything in the workspace.
    pub(crate) fn damage_world_border(&mut self, ws: u8, r: [f64; 4]) {
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        for &v in &w.shown_by {
            let view = &self.shell.views[v as usize];
            let d = view.device_rect(
                &crate::geom::DRect {
                    x0: r[0],
                    y0: r[1],
                    x1: r[2],
                    y1: r[3],
                },
                0,
            );
            let m = 2;
            let strips = [
                crate::geom::IRect {
                    x0: d.x0 - m,
                    y0: d.y0 - m,
                    x1: d.x1 + m,
                    y1: d.y0 + m,
                },
                crate::geom::IRect {
                    x0: d.x0 - m,
                    y0: d.y1 - m,
                    x1: d.x1 + m,
                    y1: d.y1 + m,
                },
                crate::geom::IRect {
                    x0: d.x0 - m,
                    y0: d.y0 - m,
                    x1: d.x0 + m,
                    y1: d.y1 + m,
                },
                crate::geom::IRect {
                    x0: d.x1 - m,
                    y0: d.y0 - m,
                    x1: d.x1 + m,
                    y1: d.y1 + m,
                },
            ];
            let o = view.output as usize;
            let target = view.target;
            let out = &mut self.outputs[o];
            for s in strips {
                out.damage.add(s.intersect(&target), u32::MAX);
            }
            out.dirty = true;
        }
    }

    /// A live rectangle interrupted (`Escape`, the pointer or the keyboard leaving): the selection
    /// it replaced comes back, and the rectangle's grab ends.
    pub(crate) fn cancel_live_rect(&mut self) {
        if let Some(before) = self.seat.select_before.take() {
            self.set_selected(&before);
            if let Grab::Select { view, .. } = self.seat.grab {
                self.set_live_rect(view, None);
                self.seat.grab = Grab::None;
            }
        }
    }

    /// `ShellRequest::DragOut` (DS-43): Content's press on `node` of `item` became a drag of
    /// content programs may take. Honoured only while the Stage holds that press's implicit grab:
    /// the press ends for Content as a `Cancel`, and the pointer drives the drag as a program's.
    pub fn drag_out(
        &mut self,
        item: ItemId,
        node: NodeRef,
        offer: Vec<lince_wire::DragData>,
        actions: lince_wire::DragActions,
    ) {
        let Grab::Content {
            item: held,
            node: pressed,
            bind_gen,
            ..
        } = self.seat.grab
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        if held != item || pressed != node || offer.is_empty() || self.seat.program_drag {
            self.counters.requests_ignored += 1;
            return;
        }
        let t = now_ns();
        self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], t);
        self.seat.grab = Grab::None;
        self.seat.hover = None;
        self.seat.program_drag = true;
        self.seat.canvas_drag = Some(item);
        self.seat.cursor = CursorShape::Grabbing;
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: NO_WINDOW,
            ev: ProgramEv::CanvasDrag {
                offer: offer.into(),
                actions,
            },
            time: t,
        });
    }

    /// The drag of native content ended with no program taking it (DS-43): Content hears where.
    fn end_canvas_drag(&mut self, dropped: Option<lince_wire::DropAt>) {
        if let Some(item) = self.seat.canvas_drag.take() {
            self.seat.canvas_drag_over = None;
            self.seat.cursor = CursorShape::Default;
            self.send_ui(UiEvent::DragOutEnded { item, dropped });
        }
    }

    /// The drag of native content was released over a program window (DS-65): the program has
    /// the drop now, and Content hears how it finished when it does (`canvas_drag_finished`). One
    /// at a time: a drop still waiting is given up on.
    fn hold_canvas_drop(&mut self) {
        let Some(item) = self.seat.canvas_drag.take() else {
            return;
        };
        self.seat.canvas_drag_over = None;
        self.seat.cursor = CursorShape::Default;
        if let Some(old) = self.seat.canvas_drop.replace(item) {
            self.send_ui(UiEvent::DragOutFinished {
                item: old,
                action: None,
            });
        }
    }

    /// The Compositor's `CanvasDragTarget`, from the glue (DS-65): the program under a drag of
    /// native content would take it as `action` (`None`: it refuses it, or accepts no type
    /// offered). While the drag is over that program's window the cursor says so: a copy keeps the
    /// grabbing hand (there is no copy cursor among the shapes), a move shows the move cursor, a
    /// refusal the not-allowed one; over the canvas it stays the grabbing hand. One comparison
    /// per event, nothing per frame. Ignored while no drag of native content is over a window.
    pub fn canvas_drag_target(&mut self, action: Option<lince_wire::DropAction>) {
        if self.seat.canvas_drag.is_none() || self.seat.canvas_drag_over.is_none() {
            self.counters.requests_ignored += 1;
            return;
        }
        let shape = match action {
            Some(lince_wire::DropAction::Copy) => CursorShape::Grabbing,
            Some(lince_wire::DropAction::Move) => CursorShape::Move,
            None => CursorShape::NotAllowed,
        };
        if self.seat.cursor != shape {
            self.seat.cursor = shape;
            self.arm_dirty(now_ns());
        }
    }

    /// The Compositor's `CanvasDragFinished`, from the glue (DS-65): the program the content was
    /// released over finished with it — `Some(Move)`: it took it away, and Content removes what
    /// moved; `Some(Copy)`: it kept a copy; `None`: it gave up, or the source went. Content hears
    /// `UiEvent::DragOutFinished`. Ignored when no drop waits.
    pub fn canvas_drag_finished(&mut self, action: Option<lince_wire::DropAction>) {
        let Some(item) = self.seat.canvas_drop.take() else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.send_ui(UiEvent::DragOutFinished { item, action });
    }

    /// One drag event at device point `pos`: the window under it (or none: the canvas), the
    /// world point of the canvas view there; a release ends the drag mode.
    fn drag_event(&mut self, o: usize, pos: [f64; 2], release: Option<u32>, t_dev: Ns) {
        let (over, local, under) = match self.hit(o, pos) {
            Some(Hit::Window { window, local, .. }) => (Some(window), local, None),
            Some(Hit::Item { item, .. }) => (None, [0.0, 0.0], Some(item)),
            _ => (None, [0.0, 0.0], None),
        };
        let world = self.view_at(o, pos).map_or([0.0, 0.0], |(_, w)| w);
        match release {
            None => self.drag_over_previews(o, pos),
            Some(_) => self.drag_left_previews(),
        }
        if self.seat.canvas_drag.is_some() && over != self.seat.canvas_drag_over {
            self.seat.canvas_drag_over = over;
            self.seat.cursor = CursorShape::Grabbing;
        }
        let ev = match release {
            Some(button) => {
                self.seat.program_drag = false;
                self.seat.grab = Grab::None;
                ProgramEv::DragRelease {
                    over,
                    local,
                    world,
                    output: o,
                    button,
                    item: under,
                }
            }
            None => ProgramEv::DragMotion {
                over,
                local,
                world,
                output: o,
            },
        };
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: over.unwrap_or(NO_WINDOW),
            ev,
            time: t_dev,
        });
        if release.is_some() {
            if over.is_some() {
                self.hold_canvas_drop();
            } else {
                self.end_canvas_drag(Some(lince_wire::DropAt {
                    over_item: under,
                    world,
                    output: o as u8,
                }));
            }
        }
    }

    /// A touchpad gesture: three- and four-finger swipes are the Stage's; others go to the
    /// window under the pointer at their start; a pinch over the canvas zooms it about the
    /// pointer.
    fn pointer_gesture(&mut self, o: usize, pos: [f64; 2], g: PadGesture, t_dev: Ns) {
        if g.is_begin() {
            self.seat.gesture = if let PadGesture::SwipeBegin { fingers } = g
                && g.kept_by_stage()
                && self.shell.switching.gestures.enabled
            {
                Some(GestureAt::Kept {
                    fingers,
                    travel: [0.0; 2],
                    axis: 0,
                    view: self.view_at(o, pos).map(|(v, _)| v),
                    speed: 0.0,
                    last: t_dev,
                })
            } else {
                match self.hit(o, pos) {
                    Some(Hit::Window { window, .. }) => Some(GestureAt::Window(window)),
                    Some(Hit::Background { view, .. })
                        if matches!(g, PadGesture::PinchBegin { .. }) && self.is_spatial(view) =>
                    {
                        Some(GestureAt::PinchSpatial { view, last: 1.0 })
                    }
                    Some(Hit::Background { view, world })
                        if matches!(g, PadGesture::PinchBegin { .. }) =>
                    {
                        Some(GestureAt::Pinch {
                            view,
                            anchor: world,
                            zoom0: self.shell.views[view as usize].camera.zoom,
                        })
                    }
                    _ => None,
                }
            };
        }
        match self.seat.gesture {
            Some(GestureAt::Window(window)) => self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Gesture { gesture: g },
                time: t_dev,
            }),
            Some(GestureAt::Pinch {
                view,
                anchor,
                zoom0,
            }) => {
                if let PadGesture::PinchUpdate { scale, .. } = g {
                    let v = &self.shell.views[view as usize];
                    let steps = (zoom0 * f64::from(scale.max(1e-3)) / v.camera.zoom).ln()
                        / crate::input::camera::WHEEL_STEP.ln();
                    let (centre, zoom) = wheel_zoom(v.camera.centre, v.camera.zoom, anchor, steps);
                    self.user_camera(view, centre, zoom);
                }
            }
            Some(GestureAt::PinchSpatial { view, last }) => {
                if let PadGesture::PinchUpdate { scale, .. } = g {
                    self.camera_pinch(view, last, scale);
                    self.seat.gesture = Some(GestureAt::PinchSpatial { view, last: scale });
                }
            }
            Some(GestureAt::Kept {
                fingers,
                travel,
                axis,
                view,
                speed,
                last,
            }) => {
                if let PadGesture::SwipeUpdate { delta } = g {
                    let k = self.shell.switching.gestures.sensitivity;
                    let delta = [delta[0] * k, delta[1] * k];
                    let t = [travel[0] + delta[0], travel[1] + delta[1]];
                    let decided = match axis {
                        0 if t[0].abs() >= SWIPE_DECIDE && t[0].abs() >= 1.5 * t[1].abs() => 1,
                        0 if t[1].abs() >= SWIPE_DECIDE && t[1].abs() >= 1.5 * t[0].abs() => 2,
                        a => a,
                    };
                    let along = if decided == 1 { delta[0] } else { delta[1] };
                    let dt = t_dev.saturating_sub(last) as f32 * 1e-9;
                    let speed = if dt > SWIPE_PAUSE_S {
                        0.0
                    } else if dt > 0.0 {
                        0.5 * speed + 0.5 * along / dt
                    } else {
                        speed
                    };
                    self.seat.gesture = Some(GestureAt::Kept {
                        fingers,
                        travel: t,
                        axis: decided,
                        view,
                        speed,
                        last: t_dev,
                    });
                    match (fingers, decided, view) {
                        (3, 1, Some(v)) => {
                            let dx = if axis == 0 { t[0] } else { delta[0] };
                            self.swipe_pan(v, pos, dx);
                        }
                        (3, 2, Some(v)) => self.slide_workspace(v, t[1], speed),
                        _ => {}
                    }
                }
            }
            None => {}
        }
        if g.is_end() {
            if let Some(GestureAt::Kept {
                fingers,
                travel,
                axis: 2,
                speed,
                last,
                ..
            }) = self.seat.gesture
            {
                let cancelled = matches!(g, PadGesture::SwipeEnd { cancelled: true });
                let speed = if t_dev.saturating_sub(last) as f32 * 1e-9 > SWIPE_PAUSE_S {
                    0.0
                } else {
                    speed
                };
                match fingers {
                    3 => self.slide_released(cancelled, speed),
                    4 if !cancelled => self.overview_swipe(o, travel[1], speed),
                    _ => {}
                }
            }
            self.seat.gesture = None;
        }
    }

    /// The canvas of view `v` follows a horizontal swipe of `dx` logical px (DS-53): the world
    /// point under the pointer moves with the fingers.
    fn swipe_pan(&mut self, v: u32, pos: [f64; 2], dx: f32) {
        let scale = f64::from(self.shell.views[v as usize].px_per_logical);
        let a = self.view_point(v, pos);
        let b = self.view_point(v, [pos[0] + f64::from(dx) * scale, pos[1]]);
        let cam = self.shell.views[v as usize].camera;
        self.user_camera(
            v,
            [cam.centre[0] - (b[0] - a[0]), cam.centre[1] - (b[1] - a[1])],
            cam.zoom,
        );
    }

    /// A touch point (`StageCtl::Touch`, a host's touch screen): down on a window it is that
    /// window's until it lifts; down on a native control it presses it with the touch as the
    /// source (C12.4: touch reaches native content too); anywhere else on a canvas — its
    /// background, an element's body — fingers pan the canvas, and two pinch it (DS-53). During
    /// a program's drag a touch moves and drops it.
    pub fn touch(&mut self, o: usize, id: u32, phase: TouchPhase, pos: [f64; 2], t_dev: Ns) {
        if o >= self.outputs.len() {
            return;
        }
        self.guest_host_input(now_ns());
        if self.seat.program_drag && phase != TouchPhase::Down {
            self.drag_event(
                o,
                pos,
                (phase == TouchPhase::Up).then_some(button::LEFT),
                t_dev,
            );
            self.arm_dirty(now_ns());
            return;
        }
        let now = now_ns();
        let at = match phase {
            TouchPhase::Down => {
                let at = match self.hit_displayed(o, pos) {
                    Some(Hit::Window { window, .. }) => TouchAt::Window(window),
                    Some(
                        h @ Hit::Item {
                            item,
                            region: Some((node, bind_gen, flags, ..)),
                            ..
                        },
                    ) if flags & TOUCH_CONTROL != 0 => {
                        if self.gate_allows(&h, Gesture::Content) {
                            TouchAt::Native {
                                item,
                                node,
                                bind_gen,
                                focus_on_down: native_press_focus(true, flags),
                            }
                        } else {
                            TouchAt::Nothing
                        }
                    }
                    Some(Hit::Item { .. })
                        if self.seat.mode == Mode::Edit
                            && self.seat.grab == Grab::None
                            && !self
                                .seat
                                .touches
                                .iter()
                                .any(|(_, a)| *a == TouchAt::Pointer) =>
                    {
                        TouchAt::Pointer
                    }
                    Some(h) if !self.shell.views[h.view() as usize].is_overlay() => {
                        TouchAt::Canvas { view: h.view() }
                    }
                    _ => TouchAt::Nothing,
                };
                self.seat.touches.retain(|(t, _)| *t != id);
                self.seat.touches.push((id, at));
                match at {
                    TouchAt::Canvas { view } => self.canvas_touch(view, id, Some(pos)),
                    TouchAt::Pointer => self.pointer_press(o, pos, button::LEFT, t_dev),
                    _ => {}
                }
                at
            }
            TouchPhase::Cancel => {
                for (tid, at) in std::mem::take(&mut self.seat.touches) {
                    match at {
                        TouchAt::Window(window) => {
                            self.seat.program.push(ProgramInput {
                                seq: self.input_seq,
                                window,
                                ev: ProgramEv::Touch {
                                    id: tid,
                                    phase: TouchPhase::Cancel,
                                    local: [0.0, 0.0],
                                },
                                time: t_dev,
                            });
                            if !self.seat.touched.contains(&window) {
                                self.seat.touched.push(window);
                            }
                        }
                        TouchAt::Native {
                            item,
                            node,
                            bind_gen,
                            ..
                        } => self.send_pointer_from(
                            PointerSource::Touch(tid),
                            item,
                            node,
                            bind_gen,
                            PointerKind::Cancel,
                            [0.0, 0.0],
                            t_dev,
                        ),
                        TouchAt::Pointer => self.pointer_release(o, pos, button::LEFT, t_dev),
                        TouchAt::Canvas { .. } | TouchAt::Nothing => {}
                    }
                }
                self.seat.canvas_touch = None;
                self.flush_deliveries();
                return;
            }
            _ => match self.seat.touches.iter().find(|(t, _)| *t == id) {
                Some(&(_, at)) => at,
                None => return,
            },
        };
        if phase == TouchPhase::Up {
            self.seat.touches.retain(|(t, _)| *t != id);
        }
        match at {
            TouchAt::Window(window) => {
                let local = self.window_local_at(o, pos, window).unwrap_or([0.0, 0.0]);
                if !self.seat.touched.contains(&window) {
                    self.seat.touched.push(window);
                }
                if phase == TouchPhase::Motion {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Touch { id, phase, local },
                        time: t_dev,
                    });
                } else {
                    if phase == TouchPhase::Down {
                        self.set_focus(Target::Program(window), false);
                    }
                    self.input_seq += 1;
                    let ev = Ordered {
                        seq: self.input_seq,
                        time: t_dev,
                        at: Some(Target::Program(window)),
                        ev: RoutedEv::Touch { id, phase, local },
                    };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                }
            }
            TouchAt::Native {
                item,
                node,
                bind_gen,
                focus_on_down,
            } => {
                let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                let source = PointerSource::Touch(id);
                match phase {
                    TouchPhase::Motion => self.send_pointer_from(
                        source,
                        item,
                        node,
                        bind_gen,
                        PointerKind::Motion,
                        local,
                        t_dev,
                    ),
                    TouchPhase::Down | TouchPhase::Up => {
                        if phase == TouchPhase::Down && focus_on_down {
                            self.set_focus(Target::Native(item), false);
                        }
                        self.input_seq += 1;
                        let routed = if phase == TouchPhase::Down {
                            RoutedEv::Press {
                                source,
                                button: button::LEFT,
                                node,
                                bind_gen,
                                local,
                                window_local: local,
                                pen: None,
                            }
                        } else {
                            RoutedEv::Release {
                                source,
                                button: button::LEFT,
                                node,
                                bind_gen,
                                local,
                                window_local: local,
                                pen: None,
                            }
                        };
                        let ev = Ordered {
                            seq: self.input_seq,
                            time: t_dev,
                            at: Some(Target::Native(item)),
                            ev: routed,
                        };
                        let mut out = std::mem::take(&mut self.seat.deliveries);
                        self.seat.router.route(ev, now, &mut out);
                        self.seat.deliveries = out;
                    }
                    TouchPhase::Cancel => {}
                }
            }
            TouchAt::Canvas { view } => match phase {
                TouchPhase::Motion => self.canvas_touch(view, id, Some(pos)),
                TouchPhase::Up => self.canvas_touch(view, id, None),
                _ => {}
            },
            TouchAt::Pointer => match phase {
                TouchPhase::Motion => self.pointer_motion(o, pos, t_dev),
                TouchPhase::Up => self.pointer_release(o, pos, button::LEFT, t_dev),
                _ => {}
            },
            TouchAt::Nothing => {}
        }
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    /// The fingers on a canvas move its camera (DS-53): touch point `id` is at `pos` now, or lifted
    /// (`None`). One finger pans — the world point it went down on stays under it; two pinch — the
    /// world point under their midpoint stays under it and the zoom follows their distance; a third
    /// is ignored. Whenever a finger goes down or lifts the gesture starts again from where the
    /// fingers are, so nothing jumps.
    fn canvas_touch(&mut self, view: u32, id: u32, pos: Option<[f64; 2]>) {
        let mut ct = self
            .seat
            .canvas_touch
            .take()
            .filter(|c| c.view == view)
            .unwrap_or(CanvasTouch {
                view,
                points: Vec::new(),
                anchor: [0.0; 2],
                dist0: 0.0,
                zoom0: 1.0,
            });
        let changed = match (ct.points.iter().position(|p| p.0 == id), pos) {
            (Some(k), Some(p)) => {
                ct.points[k].1 = p;
                false
            }
            (Some(k), None) => {
                ct.points.remove(k);
                true
            }
            (None, Some(p)) => {
                ct.points.push((id, p));
                true
            }
            (None, None) => false,
        };
        if ct.points.is_empty() {
            return;
        }
        let (mid, dist) = match ct.points.as_slice() {
            [(_, a)] => (*a, 0.0),
            [(_, a), (_, b), ..] => (
                [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
                (a[0] - b[0]).hypot(a[1] - b[1]),
            ),
            [] => return,
        };
        let cam = self.shell.views[view as usize].camera;
        if changed {
            ct.anchor = self.view_point(view, mid);
            ct.dist0 = dist;
            ct.zoom0 = cam.zoom;
        } else {
            let zoom = if ct.dist0 > 1.0 && dist > 0.0 {
                (ct.zoom0 * dist / ct.dist0).clamp(
                    crate::input::camera::ZOOM_MIN,
                    crate::input::camera::ZOOM_MAX,
                )
            } else {
                cam.zoom
            };
            let at_zero = crate::shell::view::FlatCamera {
                centre: [0.0, 0.0],
                zoom,
                ..cam
            };
            let off = view_point_with(&self.shell.views[view as usize], &at_zero, mid);
            let centre = [ct.anchor[0] - off[0], ct.anchor[1] - off[1]];
            if centre != cam.centre || zoom != cam.zoom {
                self.user_camera(view, centre, zoom);
            }
        }
        self.seat.canvas_touch = Some(ct);
    }

    /// The end of a set of touch events: each window that got some gets its frame marker.
    pub fn touch_frame(&mut self) {
        for window in std::mem::take(&mut self.seat.touched) {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::TouchFrame {},
                time: now_ns(),
            });
        }
    }

    fn pointer_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) {
        if let Grab::Context { hit, movable } = self.seat.grab {
            if self.released_as_click(pos) {
                return;
            }
            self.seat.grab = Grab::None;
            if !movable || !self.gate_allows(&hit, Gesture::Move) {
                return;
            }
            if let Hit::Item {
                item, row, view, ..
            } = hit
                && self.item_row(item) == Some(row)
                && self.view_of_row(o, row) == Some(view)
            {
                self.press_selection(
                    Gesture::Move,
                    Some(row),
                    self.shell.views[view as usize].is_overlay(),
                    button::RIGHT,
                );
                self.begin_item_move(o, hit, button::RIGHT);
            }
        }
        match self.seat.grab {
            Grab::Context { .. } => return,
            Grab::Look { view, last } => {
                self.camera_look(view, [pos[0] - last[0], pos[1] - last[1]]);
                self.seat.grab = Grab::Look { view, last: pos };
                self.seat.react(true);
            }
            Grab::Pan { view, anchor } => {
                let world = self.view_point(view, pos);
                let v = &self.shell.views[view as usize];
                let centre = [
                    v.camera.centre[0] + (anchor[0] - world[0]),
                    v.camera.centre[1] + (anchor[1] - world[1]),
                ];
                let zoom = v.camera.zoom;
                self.user_camera(view, centre, zoom);
            }
            Grab::Move {
                row,
                view,
                offset,
                start,
            } => {
                if self.move_kanban_plane(row, view, o, pos) {
                    return;
                }
                let world = self.view_point(view, pos);
                self.move_row(row, world[0] - offset[0], world[1] - offset[1]);
                self.hold_moved(row);
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                    self.anchors_ride(item);
                }
                if !self.seat.moving.is_empty() {
                    self.move_companions(row, view, start);
                }
            }
            Grab::Resize {
                row,
                view,
                edges,
                start,
                size,
                pos: p0,
            } => {
                let world = self.view_point(view, pos);
                let s = self.shell.placements.resolved[row as usize].scale.max(1e-6) as f64;
                let d = [
                    ((world[0] - start[0]) / s) as f32,
                    ((world[1] - start[1]) / s) as f32,
                ];
                let (shift, new) = gesture::resized(size, edges, d, [48.0, 24.0]);
                let tl = [
                    p0[0] - size[0] as f64 * 0.5 * s,
                    p0[1] - size[1] as f64 * 0.5 * s,
                ];
                let c = [
                    tl[0] + (shift[0] as f64 + new[0] as f64 * 0.5) * s,
                    tl[1] + (shift[1] as f64 + new[1] as f64 * 0.5) * s,
                ];
                self.resize_row(row, new, c);
                self.hold_moved(row);
                self.hold_resized(row);
                if !self.seat.resizing.is_empty() {
                    let tl1 = [tl[0] + shift[0] as f64 * s, tl[1] + shift[1] as f64 * s];
                    self.resize_companions(view, tl, size, tl1, new);
                }
            }
            Grab::Content {
                item,
                node,
                bind_gen,
                ..
            } => {
                if let Some(local) = self.item_local_at(o, pos, item) {
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq,
                        source: PointerSource::Mouse,
                        item,
                        node,
                        bind_gen,
                        kind: PointerKind::Motion,
                        local,
                        mods: self.seat.mods,
                        pen: None,
                        time: t_dev,
                    });
                }
            }
            Grab::Program { window, .. } => {
                if let Some(local) = self.window_local_at(o, pos, window) {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Motion { local },
                        time: t_dev,
                    });
                }
            }
            Grab::Select { view, start, .. } => {
                if self.seat.select_before.is_some() || !self.released_as_click(pos) {
                    if self.seat.select_before.is_none() {
                        self.seat.select_before = Some(self.seat.selection.rows().to_vec());
                        self.set_focus(Target::None, false);
                    }
                    let now = self.view_point(view, pos);
                    let rect = if self.spatial.view(view).is_some() {
                        let Some(rect) = self.working_rectangle(view, self.seat.press_at, pos)
                        else {
                            return;
                        };
                        rect
                    } else {
                        [
                            start[0].min(now[0]),
                            start[1].min(now[1]),
                            start[0].max(now[0]),
                            start[1].max(now[1]),
                        ]
                    };
                    let rows = self.with_groups(&self.rows_inside(view, rect));
                    self.set_selected(&rows);
                    self.set_live_rect(view, Some(rect));
                }
            }
            Grab::PreviewDrag { .. } => {}
            Grab::Value {
                item,
                node,
                bind_gen,
                button,
                track,
                rect,
                space,
                last,
            } => {
                let q = self.node_local_at(o, pos, item, space);
                let f = track.fraction(rect, q);
                if f != last {
                    self.seat.grab = Grab::Value {
                        item,
                        node,
                        bind_gen,
                        button,
                        track,
                        rect,
                        space,
                        last: f,
                    };
                    self.move_thumb(item, &track, f);
                    self.seat.value_move = Some((item, node, bind_gen, f));
                    self.seat.react(true);
                }
            }
            Grab::None => {
                let hit = self.hit(o, pos);
                self.seat.motion_due = None;
                self.note_pointer_target(o, hit.as_ref(), t_dev);
                self.pointer_over(match hit {
                    Some(Hit::Item { row, .. } | Hit::Window { row, .. }) => Some(row),
                    _ => None,
                });
                let hit_item = match hit {
                    Some(Hit::Item { item, .. }) => Some(item),
                    _ => None,
                };
                self.reveal_hover(hit_item, now_ns());
                let tip = match hit {
                    Some(Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, ..)),
                        ..
                    }) if flags & hit_flags::TOOLTIP != 0 => Some((item, node, bind_gen)),
                    _ => None,
                };
                self.tooltip_hover(tip);
                let hovered = match hit {
                    Some(Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, ..)),
                        ..
                    }) if flags & hit_flags::HOVER != 0 => Some((item, node, bind_gen)),
                    _ => None,
                };
                self.hover_region(hovered);
                let (hover, cursor) = match hit {
                    Some(Hit::Item {
                        item,
                        region: Some((node, _, flags, _, cursor, _)),
                        ..
                    }) => (
                        (flags & hit_flags::WANTS_MOTION != 0).then_some((item, node)),
                        cursor,
                    ),
                    _ => (None, CursorShape::Default),
                };
                self.seat.cursor = cursor;
                if hover != self.seat.hover {
                    if let Some((item, node)) = self.seat.hover {
                        self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], t_dev);
                    }
                    if let Some((item, node)) = hover {
                        let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                        self.send_pointer(item, node, 0, PointerKind::Enter, local, t_dev);
                    }
                    self.seat.hover = hover;
                } else if let (
                    Some((item, node)),
                    Some(Hit::Item {
                        region: Some((_, _, _, q, _, _)),
                        ..
                    }),
                ) = (hover, hit)
                {
                    self.send_pointer(item, node, 0, PointerKind::Motion, q, t_dev);
                }
                if let Some(Hit::Window { window, local, .. }) = hit {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Motion { local },
                        time: t_dev,
                    });
                }
            }
        }
    }

    pub(crate) fn send_pointer(
        &mut self,
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        kind: PointerKind,
        local: [f32; 2],
        t_dev: Ns,
    ) {
        self.send_pointer_from(
            PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local,
            t_dev,
        );
    }

    #[allow(clippy::too_many_arguments, reason = "the fields of one pointer event")]
    fn send_pointer_from(
        &mut self,
        source: PointerSource,
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        kind: PointerKind,
        local: [f32; 2],
        t_dev: Ns,
    ) {
        self.input_seq += 1;
        let seq = self.input_seq;
        self.links.ui_tx.send(UiEvent::Pointer {
            seq,
            source,
            item,
            node,
            bind_gen,
            kind,
            local,
            mods: self.seat.mods,
            pen: None,
            time: t_dev,
        });
    }

    pub(crate) fn item_local_at(&self, o: usize, pos: [f64; 2], item: ItemId) -> Option<[f32; 2]> {
        let row = self.item_row(item)?;
        let world = self.view_point(self.view_of_row(o, row)?, pos);
        self.world_to_item(row, world)
    }

    fn window_local_at(&self, o: usize, pos: [f64; 2], window: WindowId) -> Option<[f32; 2]> {
        let row = self.window_row(window)?;
        let world = self.view_point(self.view_of_row(o, row)?, pos);
        self.world_to_item(row, world)
    }

    pub(super) fn press_hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        self.confined_hit(o, pos)
            .or_else(|| self.hit_displayed(o, pos))
    }

    fn pointer_press(&mut self, o: usize, pos: [f64; 2], btn: u32, t_dev: Ns) {
        if matches!(self.seat.grab, Grab::Move { .. } | Grab::Resize { .. }) {
            return;
        }
        self.cancel_kanban_drag();
        self.seat.drag_button = 0;
        let Some(hit) = self.press_hit(o, pos) else {
            return;
        };
        let view = hit.view();
        let ppu = self.shell.views[view as usize].px_per_unit() as f32;
        let keep_selection = !self.seat.selection.rows().is_empty()
            && matches!(hit, Hit::Item { region: Some((_, _, flags, ..)), .. }
            if flags & hit_flags::KEEP_SELECTION != 0);
        let under = match hit {
            Hit::Background { .. } => Under::Background,
            Hit::Item { row, local, .. } | Hit::Window { row, local, .. } => {
                let h = self.shell.placements.half_ext[row as usize];
                let s = self.shell.placements.resolved[row as usize].scale;
                let control = matches!(hit, Hit::Item { item, region: Some((_, _, flags, ..)), .. } if flags & (hit_flags::CLICK | hit_flags::TEXT | hit_flags::FOCUSABLE) != 0 && (keep_selection || self.shell.views[view as usize].kind == crate::shell::view::ViewKind::Overlay || self.has_edit_body(o, item)));
                Under::Item {
                    size: [2.0 * h[0], 2.0 * h[1]],
                    at: local,
                    units_per_px: 1.0 / (ppu * s).max(1e-6),
                    tiled: self.shell.tiling.strip_rows.contains(&row),
                    window: matches!(hit, Hit::Window { .. }),
                    control,
                }
            }
        };
        let drag = self.seat.bindings.drag(self.seat.mods, btn);
        let g = gesture::decide(self.seat.mode, btn, self.seat.mods, under, drag);
        let menu = btn == button::RIGHT
            && drag.is_none()
            && self.seat.mods.0 & (Mods::CTRL | Mods::ALT | Mods::SHIFT | Mods::SUPER) == 0
            && matches!(hit, Hit::Item {region: Some((_, _, flags, ..)), ..} if flags & hit_flags::CONTEXT != 0);
        if !self.gate_allows(&hit, if menu { Gesture::Content } else { g }) {
            self.counters.inputs_dropped += 1;
            return;
        }
        let pick = match hit {
            Hit::Item {
                item,
                region: Some((node, _, flags, ..)),
                ..
            } if btn == button::LEFT => Some((item, node, flags)),
            _ => None,
        };
        self.pick_pressed(
            pick.map_or(0, |p| p.0),
            pick.map_or(NodeRef(0), |p| p.1),
            pick.map_or(0, |p| p.2),
        );
        self.seat.wheel_keep = None;
        let hit_item = match hit {
            Hit::Item { item, .. } => Some(item),
            _ => None,
        };
        self.press_dismisses_popups(hit_item);
        if !matches!(hit, Hit::Window { .. })
            && let Target::Program(window) = self.seat.router.focus()
        {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::PressOutside {},
                time: now_ns(),
            });
        }
        self.tooltips_pressed();
        self.seat.press_at = pos;
        if menu {
            self.input_seq += 1;
            self.seat.grab = Grab::Context {
                hit,
                movable: g == Gesture::Move,
            };
            return;
        }
        let pressed_row = match hit {
            Hit::Item { row, .. } | Hit::Window { row, .. } => Some(row),
            Hit::Background { .. } => None,
        };
        self.press_selection(
            g,
            pressed_row,
            self.shell.views[view as usize].is_overlay()
                || (keep_selection && matches!(g, Gesture::Content)),
            btn,
        );
        self.input_seq += 1;
        let seq = self.input_seq;
        match (g, hit) {
            (
                Gesture::Content,
                Hit::Item {
                    item,
                    region: Some((node, bind_gen, flags, q, _, space)),
                    ..
                },
            ) if flags & hit_flags::VALUE != 0 && self.value_track(item, node).is_some() => {
                self.set_focus(Target::Native(item), false);
                if let Some((track, rect)) = self.value_track(item, node) {
                    let f = track.fraction(rect, q);
                    self.seat.grab = Grab::Value {
                        item,
                        node,
                        bind_gen,
                        button: btn,
                        track,
                        rect,
                        space,
                        last: f,
                    };
                    self.move_thumb(item, &track, f);
                    self.links.ui_tx.send(UiEvent::Value {
                        item,
                        node,
                        bind_gen,
                        fraction: f,
                        phase: lince_wire::ValuePhase::Begin,
                    });
                }
            }
            (
                Gesture::Content,
                Hit::Item {
                    item,
                    region,
                    local,
                    ..
                },
            ) => {
                let flags = region.map_or(0, |(_, _, flags, ..)| flags);
                if native_press_focus(self.focus_policy().click, flags) {
                    self.set_focus(Target::Native(item), false);
                }
                let (node, bind_gen, q) = match region {
                    Some((node, bind_gen, _, q, _, _)) => (node, bind_gen, q),
                    None => (NodeRef(0), 0, local),
                };
                self.seat.grab = Grab::Content {
                    item,
                    node,
                    bind_gen,
                    button: btn,
                };
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Native(item)),
                    ev: RoutedEv::Press {
                        source: PointerSource::Mouse,
                        button: btn,
                        node,
                        bind_gen,
                        local: q,
                        window_local: local,
                        pen: None,
                    },
                };
                let now = now_ns();
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            (Gesture::Content, Hit::Window { window, local, .. }) => {
                if self.focus_policy().click {
                    self.set_focus(Target::Program(window), false);
                }
                self.note_pointer_target(o, Some(&hit), t_dev);
                self.seat.grab = Grab::Program {
                    window,
                    button: btn,
                };
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Program(window)),
                    ev: RoutedEv::Press {
                        source: PointerSource::Mouse,
                        button: btn,
                        node: NodeRef(0),
                        bind_gen: 0,
                        local,
                        window_local: local,
                        pen: None,
                    },
                };
                let now = now_ns();
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            (Gesture::Pan, _) if self.is_spatial(view) => {
                self.seat.grab = Grab::Look { view, last: pos };
                self.camera_looking(view, true);
            }
            (Gesture::Pan, _) => {
                self.seat.grab = Grab::Pan {
                    view,
                    anchor: hit.world(),
                };
            }
            (Gesture::Move, _) => self.begin_item_move(o, hit, btn),
            (
                Gesture::Resize(edges),
                Hit::Item { row, world, .. } | Hit::Window { row, world, .. },
            ) => {
                if self.edit_grab(o, &hit) {
                    self.set_focus(Target::None, false);
                }
                let h = self.shell.placements.half_ext[row as usize];
                let p = self.shell.placements.resolved[row as usize].pos;
                self.seat.grab = Grab::Resize {
                    row,
                    view,
                    edges,
                    start: world,
                    size: [2.0 * h[0], 2.0 * h[1]],
                    pos: [p[0], p[1]],
                };
                self.seat.drag_button = btn;
                let pl = &self.shell.placements;
                self.seat.resizing = self
                    .companions(o, row)
                    .into_iter()
                    .map(|(r, v, c0)| {
                        (
                            r,
                            v,
                            c0,
                            [
                                2.0 * pl.half_ext[r as usize][0],
                                2.0 * pl.half_ext[r as usize][1],
                            ],
                        )
                    })
                    .collect();
                self.lift_result_rows(row);
                if self.is_graph_body(row) {
                    self.hold_body(row);
                }
                for k in 0..self.seat.resizing.len() {
                    let r = self.seat.resizing[k].0;
                    if self.is_graph_body(r) {
                        self.hold_body(r);
                    }
                }
            }
            (Gesture::Select, _) => {
                self.seat.grab = Grab::Select {
                    view,
                    start: hit.world(),
                    row: pressed_row,
                };
            }
            _ => {}
        }
    }

    fn begin_item_move(&mut self, o: usize, hit: Hit, btn: u32) {
        let (Hit::Item {
            row, world, view, ..
        }
        | Hit::Window {
            row, world, view, ..
        }) = hit
        else {
            return;
        };
        if btn == button::RIGHT || self.edit_grab(o, &hit) {
            self.set_focus(Target::None, false);
        }
        let p = self.shell.placements.resolved[row as usize].pos;
        self.seat.grab = Grab::Move {
            row,
            view,
            offset: [world[0] - p[0], world[1] - p[1]],
            start: [p[0], p[1]],
        };
        self.seat.drag_button = btn;
        self.seat.moving = self.companions(o, row);
        if btn == button::LEFT {
            self.kanban_pressed(row, view, self.input_seq, self.seat.press_at);
        }
        self.lift_result_rows(row);
        if self.is_graph_body(row) {
            self.hold_body(row);
        }
        for k in 0..self.seat.moving.len() {
            let r = self.seat.moving[k].0;
            if self.is_graph_body(r) {
                self.hold_body(r);
            }
        }
    }

    pub(crate) fn pointer_release(&mut self, o: usize, pos: [f64; 2], btn: u32, t_dev: Ns) {
        if btn != 0
            && self.seat.drag_button != 0
            && btn != self.seat.drag_button
            && matches!(self.seat.grab, Grab::Move { .. } | Grab::Resize { .. })
        {
            return;
        }
        let grab = std::mem::replace(&mut self.seat.grab, Grab::None);
        self.input_seq += 1;
        let seq = self.input_seq;
        let now = now_ns();
        match grab {
            Grab::Context { hit, .. } if btn == button::RIGHT || btn == 0 => {
                if btn == button::RIGHT
                    && self.released_as_click(pos)
                    && let Hit::Item {
                        item,
                        region: Some((node, generation, ..)),
                        ..
                    } = hit
                    && let Some(
                        current @ Hit::Item {
                            item: owner,
                            region: Some((target, bind_gen, flags, q, ..)),
                            ..
                        },
                    ) = self.press_hit(o, pos)
                    && (item, node, generation) == (owner, target, bind_gen)
                    && flags & hit_flags::CONTEXT != 0
                    && self.gate_allows(&current, Gesture::Content)
                {
                    self.send_pointer(item, node, bind_gen, PointerKind::Context, q, t_dev);
                }
            }
            Grab::Content {
                item,
                node,
                bind_gen,
                button,
            } if button == btn => {
                let click = self.released_as_click(pos);
                self.pick_released(item, node, click);
                let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Native(item)),
                    ev: RoutedEv::Release {
                        source: PointerSource::Mouse,
                        button: btn,
                        node,
                        bind_gen,
                        local,
                        window_local: local,
                        pen: None,
                    },
                };
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            Grab::Program { window, button } if button == btn => {
                let local = self.window_local_at(o, pos, window).unwrap_or([0.0, 0.0]);
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Program(window)),
                    ev: RoutedEv::Release {
                        source: PointerSource::Mouse,
                        button: btn,
                        node: NodeRef(0),
                        bind_gen: 0,
                        local,
                        window_local: local,
                        pen: None,
                    },
                };
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
                if self.confining_window() != Some(window)
                    && !matches!(self.hit(o, pos), Some(Hit::Window { window: w, .. }) if w == window)
                {
                    self.flush_deliveries();
                    self.pointer_motion(o, pos, t_dev);
                }
            }
            Grab::Value {
                item,
                node,
                bind_gen,
                button,
                last,
                ..
            } if button == btn => {
                self.seat.value_move = None;
                self.links.ui_tx.send(UiEvent::Value {
                    item,
                    node,
                    bind_gen,
                    fraction: last,
                    phase: lince_wire::ValuePhase::End,
                });
            }
            Grab::PreviewDrag { button, .. } if button == btn => {
                self.preview_drag_released(o, pos);
                self.flush_deliveries();
                self.pointer_motion(o, pos, t_dev);
            }
            Grab::Move {
                row, view, start, ..
            } => {
                if btn == button::LEFT && self.seat.drag_button == btn {
                    self.kanban_released(row, view, o, pos);
                } else {
                    self.cancel_kanban_drag();
                }
                self.counters.gestures_ended += 1;
                if self.end_kanban_plane(row) {
                    self.drop_result_rows();
                    return;
                }
                self.release_body(row);
                if btn != 0 && self.seat.moving.is_empty() && !self.is_spatial(view) {
                    self.portal_sand_drop(row, [start[0], start[1]]);
                }
                for k in 0..self.seat.moving.len() {
                    let r = self.seat.moving[k].0;
                    self.release_body(r);
                }
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
                    && self.is_owner(item)
                {
                    self.owner_moved(item);
                }
                let p = self.shell.placements.resolved[row as usize].pos;
                let mut changed = Vec::new();
                if p[0] != start[0] || p[1] != start[1] {
                    changed.push((row, false));
                }
                for (r, _, c0) in std::mem::take(&mut self.seat.moving) {
                    let q = self.shell.placements.resolved[r as usize].pos;
                    if q[0] != c0[0] || q[1] != c0[1] {
                        if let ContentRef::Native(item) = self.shell.placements.content[r as usize]
                            && self.is_owner(item)
                        {
                            self.owner_moved(item);
                        }
                        changed.push((r, false));
                    }
                }
                let tiled: Vec<Row> = changed
                    .iter()
                    .map(|c| c.0)
                    .filter(|&r| r != row && self.tiled_member(r))
                    .collect();
                changed.retain(|c| !self.tiled_member(c.0));
                if self.tiled_member(row) {
                    self.tile_dropped(row);
                }
                self.tiles_disturbed(&tiled);
                self.placements_changed_by_user(&changed);
                self.drop_result_rows();
            }
            Grab::Resize {
                row,
                size,
                pos,
                edges,
                ..
            } => {
                self.counters.gestures_ended += 1;
                self.flush_configures(true);
                self.release_body(row);
                for k in 0..self.seat.resizing.len() {
                    let r = self.seat.resizing[k].0;
                    self.release_body(r);
                }
                let mut changed = Vec::new();
                let figure = std::iter::once((row, [pos[0], pos[1]], size)).chain(
                    std::mem::take(&mut self.seat.resizing)
                        .into_iter()
                        .map(|(r, _, c0, s0)| (r, c0, s0)),
                );
                let figure: Vec<_> = figure.collect();
                self.flush_window_asks(true);
                for &(r, ..) in &figure {
                    self.window_states_changed(r);
                }
                for (r, p0, s0) in figure {
                    let now = self.wanted_size(r);
                    let p = self.shell.placements.resolved[r as usize].pos;
                    if now == s0 && p[0] == p0[0] && p[1] == p0[1] {
                        continue;
                    }
                    if self.is_graph_body(r) {
                        self.body_resized(r);
                    }
                    if let ContentRef::Native(item) = self.shell.placements.content[r as usize]
                        && self.is_owner(item)
                    {
                        self.owner_moved(item);
                    }
                    changed.push((r, true));
                }
                let tiled: Vec<Row> = changed
                    .iter()
                    .map(|c| c.0)
                    .filter(|&r| r != row && self.tiled_member(r))
                    .collect();
                changed.retain(|c| !self.tiled_member(c.0));
                if self.tiled_member(row) {
                    self.tile_resized(row, edges);
                }
                self.tiles_disturbed(&tiled);
                self.placements_changed_by_user(&changed);
                self.drop_result_rows();
            }
            Grab::Select { row, view, .. } => {
                self.set_live_rect(view, None);
                if let Some(before) = self.seat.select_before.take() {
                    if before != self.seat.selection.rows() {
                        self.selection_changed();
                    }
                } else if self.released_as_click(pos) {
                    match row {
                        Some(r) => {
                            let rows = self.with_groups(&[r]);
                            self.select_rows(&rows);
                        }
                        None => self.clear_selection(),
                    }
                }
            }
            Grab::Look { view, .. } => self.camera_looking(view, false),
            Grab::Pan { .. } => {
                if btn == button::LEFT
                    && self.seat.mode == Mode::Edit
                    && self.released_as_click(pos)
                {
                    self.clear_selection();
                }
            }
            other => {
                if other != Grab::None {
                    self.seat.grab = other;
                }
            }
        }
    }

    /// `Escape` during a move or a resize (DS-110): the dragged element and its companions go back
    /// where and as large as they were, tiled members to their slots, held graph cards back to
    /// the layout; nothing is saved and nothing can be undone.
    fn cancel_manipulation(&mut self) {
        self.cancel_kanban_drag();
        self.seat.hand_cursor = None;
        self.seat.hand_owner = None;
        let mut rows: Vec<Row> = Vec::new();
        match std::mem::replace(&mut self.seat.grab, Grab::None) {
            Grab::Move {
                row, view, start, ..
            } => {
                if self.end_kanban_plane(row) {
                    self.counters.gestures_ended += 1;
                    self.drop_result_rows();
                    return;
                }
                self.move_row(row, start[0], start[1]);
                self.hold_moved(row);
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                    self.anchors_ride(item);
                }
                if !self.seat.moving.is_empty() {
                    self.move_companions(row, view, start);
                }
                rows.push(row);
                rows.extend(
                    std::mem::take(&mut self.seat.moving)
                        .into_iter()
                        .map(|m| m.0),
                );
            }
            Grab::Resize {
                row,
                view,
                size,
                pos,
                ..
            } => {
                self.resize_row(row, size, pos);
                self.hold_moved(row);
                self.hold_resized(row);
                if !self.seat.resizing.is_empty() {
                    let s = f64::from(self.shell.placements.resolved[row as usize].scale.max(1e-6));
                    let tl = [
                        pos[0] - f64::from(size[0]) * 0.5 * s,
                        pos[1] - f64::from(size[1]) * 0.5 * s,
                    ];
                    self.resize_companions(view, tl, size, tl, size);
                }
                self.flush_configures(true);
                rows.push(row);
                rows.extend(
                    std::mem::take(&mut self.seat.resizing)
                        .into_iter()
                        .map(|m| m.0),
                );
                self.flush_window_asks(true);
                for &r in &rows {
                    self.window_states_changed(r);
                }
            }
            other => {
                self.seat.grab = other;
                return;
            }
        }
        self.counters.gestures_ended += 1;
        self.seat.react(true);
        for &r in &rows {
            self.release_body(r);
        }
        self.tiles_disturbed(&rows);
        self.drop_result_rows();
    }

    /// A screen panel's placement can fill the output while its scroller only
    /// covers a column. Limit repaint and presentation damage to the clipped
    /// viewport when this placement is shown by a single, ordinary screen view.
    fn damage_panel_scroll(&mut self, row: Row, view_id: u32, slot: u32) -> bool {
        use crate::scene::nodes::IDENTITY;

        let pl = &self.shell.placements;
        let i = row as usize;
        let ws = &self.shell.workspaces[pl.workspace[i] as usize];
        let view = &self.shell.views[view_id as usize];
        if ws.shown_by.as_slice() != [view_id]
            || view.kind != crate::shell::view::ViewKind::Overlay
            || pl.resolved[i].is_rotated()
        {
            return false;
        }
        let Some(scroller) = self.nodes.scroller(slot) else {
            return false;
        };
        let parent = self.nodes.parent_of(slot).unwrap_or(0);
        let xf = self.nodes.composed(parent).unwrap_or(IDENTITY);
        if xf[..4] != IDENTITY[..4] {
            return false;
        }
        let [x, y, w, h] = scroller.viewport;
        let scale = f64::from(pl.resolved[i].scale);
        let x0 = pl.bx0[i] + f64::from(x + xf[4]) * scale;
        let y0 = pl.by0[i] + f64::from(y + xf[5]) * scale;
        let world = crate::geom::DRect {
            x0,
            y0,
            x1: x0 + f64::from(w) * scale,
            y1: y0 + f64::from(h) * scale,
        };
        let rect = view.device_rect(&world, 2).intersect(&view.target);
        let out = &mut self.outputs[view.output as usize];
        out.damage.add(rect, pl.z_rank[i]);
        out.dirty = true;
        true
    }

    /// A scroll frame (`05d` §5, §9; `02e` §10.2 wheel rule): a native scroll region scrolls,
    /// a program gets the frame, the background zooms.
    fn pointer_axis(&mut self, o: usize, pos: [f64; 2], frame: AxisFrame, t_dev: Ns) {
        let now = now_ns();
        let confined = self.confined_hit(o, pos);
        let kept = self
            .seat
            .wheel_keep
            .filter(|&(_, until)| now < until && confined.is_none())
            .map(|(v, _)| v);
        if frame.stop.iter().any(|&s| s) && frame.delta == [0.0; 2] {
            self.seat.wheel_keep = None;
        }
        let hit = confined.or_else(|| self.hit_for(o, pos, true));
        let shift = self.seat.mods.0 & Mods::SHIFT != 0;
        if kept.is_none() {
            match hit {
                Some(Hit::Item {
                    item,
                    view,
                    row,
                    region: Some((_, _, flags, _, _, scroller)),
                    ..
                }) if flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0 => {
                    let screen = &self.shell.views[view as usize];
                    let pose = &self.shell.placements.resolved[row as usize];
                    let pixel_scale = (screen.kind == crate::shell::view::ViewKind::Overlay
                        && !pose.is_rotated()
                        && pose.scale == 1.0)
                        .then_some(screen.px_per_logical);
                    let d = native_scroll(&frame, shift);
                    let mut moved = false;
                    let mut clipped = flags & hit_flags::CLIPPED_SCROLL != 0;
                    for (axis, &delta) in d.iter().enumerate() {
                        if delta == 0.0 {
                            continue;
                        }
                        if let Some(slot) = self.nodes.scroller_for(scroller, axis, delta) {
                            self.hold_back_scroll(item, slot);
                            let crate::stage::Stage { nodes, tables, .. } = self;
                            let mut write = |s: u32, v: crate::scene::types::InnerGpu| {
                                tables.inners.write(s, v)
                            };
                            if nodes
                                .scroll_by(slot, axis, delta, pixel_scale, &mut write)
                                .is_some()
                            {
                                clipped &= slot == scroller;
                                self.queue_scroll_event_pub(item, slot);
                                moved = true;
                            }
                        }
                    }
                    self.seat.react(moved);
                    if moved && !(clipped && self.damage_panel_scroll(row, view, scroller)) {
                        self.damage_row(row, &self.row_text_bounds(row));
                    }
                    return;
                }
                Some(
                    h @ Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, q, _, _)),
                        ..
                    },
                ) if flags & hit_flags::WHEEL != 0 => {
                    if !self.gate_allows(&h, Gesture::Content) {
                        return;
                    }
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    let ev = Ordered {
                        seq,
                        time: t_dev,
                        at: Some(Target::Native(item)),
                        ev: RoutedEv::Axis {
                            frame,
                            local: q,
                            node,
                            bind_gen,
                        },
                    };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                    return;
                }
                Some(Hit::Window { window, local, .. }) => {
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    let ev = Ordered {
                        seq,
                        time: t_dev,
                        at: Some(Target::Program(window)),
                        ev: RoutedEv::Axis {
                            frame,
                            local,
                            node: NodeRef(0),
                            bind_gen: 0,
                        },
                    };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                    return;
                }
                Some(Hit::Item { item, .. }) if self.layout_scrolls(item) => {
                    let moved = self.layout_scroll_by(item, native_scroll(&frame, shift));
                    self.seat.react(moved);
                    return;
                }
                Some(Hit::Item { .. }) => return,
                _ => {}
            }
        }
        if kept.is_none()
            && self.layout_has_scrollers()
            && let Some((view, world)) = self.view_at(o, pos)
            && !self.is_spatial(view)
            && let Some(moved) = self.layout_wheel_in(view, world, native_scroll(&frame, shift))
        {
            self.seat.react(moved);
            return;
        }
        let steps = frame.step_equiv()[1];
        if steps == 0.0 {
            return;
        }
        let Some((view, world)) = self.view_at(o, pos) else {
            return;
        };
        let view = kept.unwrap_or(view);
        if self.is_spatial(view) {
            self.camera_wheel(view, steps);
            self.seat.react(true);
            return;
        }
        let v = &self.shell.views[view as usize];
        let (centre, zoom) = wheel_zoom(v.camera.centre, v.camera.zoom, world, -(steps as f64));
        self.user_camera(view, centre, zoom);
        self.seat.wheel_keep = Some((view, now + WHEEL_KEEP_NS));
    }

    /// `ShellRequest::Camera`: a camera action on the canvas that shows element `item` — its own
    /// workspace's, or the canvas under the screen it is pinned to.
    pub fn camera_op_for(&mut self, item: ItemId, op: lince_wire::screen::CameraOp) {
        let Some(o) = self.item_row(item).and_then(|row| {
            self.output_of_workspace(self.shell.placements.workspace[row as usize])
        }) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.camera_op(o, op);
    }

    /// A camera action on output `o`'s canvas (its topmost canvas view), set at once (`05ac` §9,
    /// parity CC14–CC21); the Program's form. A user camera change: it ends a focus slide.
    pub fn camera_op(&mut self, o: usize, op: lince_wire::screen::CameraOp) {
        use lince_wire::screen::CameraOp;
        let Some(view) = self.outputs.get(o).and_then(|out| {
            out.views
                .iter()
                .rev()
                .copied()
                .find(|&v| !self.shell.views[v as usize].is_overlay())
        }) else {
            self.counters.requests_ignored += 1;
            return;
        };
        let cam = self.shell.views[view as usize].camera;
        let zoom = |z: f64| {
            if z.is_finite() {
                z.clamp(
                    crate::input::camera::ZOOM_MIN,
                    crate::input::camera::ZOOM_MAX,
                )
            } else {
                cam.zoom
            }
        };
        match op {
            CameraOp::Recenter => self.user_camera(view, [0.0, 0.0], cam.zoom),
            CameraOp::Zoom(f) => self.user_camera(view, cam.centre, zoom(cam.zoom * f)),
            CameraOp::ZoomTo(z) => self.user_camera(view, cam.centre, zoom(z)),
            CameraOp::ResetZoom => self.user_camera(view, cam.centre, 1.0),
            CameraOp::BringHere => self.bring_here(view),
            CameraOp::Frame {
                rect,
                margin,
                max_zoom,
            } => {
                let v = &self.shell.views[view as usize];
                let px = f64::from(v.px_per_logical.max(0.01));
                let size = [
                    f64::from(v.target.x1 - v.target.x0) / px,
                    f64::from(v.target.y1 - v.target.y0) / px,
                ];
                let fit = ((size[0] - 2.0 * margin) / rect[2])
                    .min((size[1] - 2.0 * margin) / rect[3])
                    .min(max_zoom);
                self.user_camera(
                    view,
                    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                    zoom(fit),
                );
            }
        }
        let v = &mut self.shell.views[view as usize];
        v.set_centre(
            v.camera.centre,
            now_ns(),
            !matches!(
                op,
                CameraOp::Zoom(_)
                    | CameraOp::ZoomTo(_)
                    | CameraOp::ResetZoom
                    | CameraOp::Frame { .. }
            ),
        );
    }

    /// Every element of the view's canvas workspace — not an owner's card, nothing without a
    /// size — gathered around the view's centre (`CameraOp::BringHere`), one undo step.
    fn bring_here(&mut self, view: u32) {
        let (ws, centre) = {
            let v = &self.shell.views[view as usize];
            (v.workspace, v.camera.centre)
        };
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        let pl = &self.shell.placements;
        let mut rows: Vec<Row> = w
            .z_list
            .iter()
            .copied()
            .filter(|&r| {
                let i = r as usize;
                let h = pl.half_ext[i];
                let card =
                    matches!(pl.content[i], ContentRef::Native(item) if self.cards.is_card(item));
                !pl.hidden(r)
                    && !matches!(pl.content[i], ContentRef::None)
                    && !card
                    && h[0] > 0.0
                    && h[1] > 0.0
                    && h[0].is_finite()
                    && h[1].is_finite()
            })
            .collect();
        rows.sort_unstable();
        let sizes: Vec<[f64; 2]> = rows
            .iter()
            .map(|&r| {
                let (h, s) = (
                    pl.half_ext[r as usize],
                    f64::from(pl.resolved[r as usize].scale),
                );
                [2.0 * f64::from(h[0]) * s, 2.0 * f64::from(h[1]) * s]
            })
            .collect();
        let offsets = crate::shell::arrange::gather_offsets(&sizes);
        let mut changed = Vec::with_capacity(rows.len());
        for (&row, off) in rows.iter().zip(&offsets) {
            let p = self.shell.placements.resolved[row as usize].pos;
            let to = [centre[0] + off[0], centre[1] + off[1]];
            if p[0] == to[0] && p[1] == to[1] {
                continue;
            }
            self.move_row(row, to[0], to[1]);
            changed.push((row, false));
            if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
                && self.is_owner(item)
            {
                self.owner_moved(item);
            }
        }
        self.placements_changed_by_user(&changed);
    }

    /// The canvas zoom of each output, reported to Content when it changed (the zoom percentage,
    /// CC17): once per turn, newest only.
    pub(crate) fn report_zoom(&mut self) {
        for o in 0..self.outputs.len() {
            let Some(view) = self.outputs[o]
                .views
                .iter()
                .rev()
                .copied()
                .find(|&v| !self.shell.views[v as usize].is_overlay())
            else {
                continue;
            };
            let (workspace, zoom) = (
                self.shell.views[view as usize].workspace,
                self.shell.views[view as usize].camera.zoom,
            );
            if self.seat.zoom_reported.len() <= o {
                self.seat.zoom_reported.resize(o + 1, (u8::MAX, f64::NAN));
            }
            if self.seat.zoom_reported[o] != (workspace, zoom) {
                self.seat.zoom_reported[o] = (workspace, zoom);
                self.links.ui_tx.send(UiEvent::CanvasZoom {
                    workspace,
                    output: o as u8,
                    zoom,
                });
            }
        }
    }

    /// A camera change that the user made: it ends a focus slide (the follow is released).
    /// Overlay cameras never move.
    fn user_camera(&mut self, view: u32, centre: [f64; 2], zoom: f64) {
        if self.shell.views[view as usize].is_overlay() {
            return;
        }
        self.hold_back_camera(view);
        self.seat.react(true);
        if let Some(s) = self.seat.slides.get_mut(view as usize) {
            *s = None;
        }
        let (centre, zoom) = self.tile_constrain(view, centre).unwrap_or((centre, zoom));
        let now = now_ns();
        let v = &mut self.shell.views[view as usize];
        v.set_zoom(zoom, now);
        v.set_centre(centre, now, false);
        let o = v.output as usize;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
    }

    /// Moves a placement so its centre is at (x, y): item or window.
    pub(crate) fn move_row(&mut self, row: Row, x: f64, y: f64) {
        self.seat.react(true);
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => self.move_item(item, x, y),
            _ => {
                self.window_moved(row, x, y);
                self.window_children_follow(row, x, y);
                self.hold_back_row(row);
                let h = self.shell.placements.half_ext[row as usize];
                let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
                self.damage_row(row, &b);
                let pl = &mut self.shell.placements;
                pl.resolved[row as usize].pos[0] = x;
                pl.resolved[row as usize].pos[1] = y;
                pl.refresh_bounds(row);
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                self.shell
                    .mark_placements_changed(self.shell.placements.workspace[row as usize]);
                self.damage_row(row, &b);
            }
        }
    }

    /// Gives a placement a new box size and centre: an item gets a `Configure`; a program
    /// window's program is asked for the size, the window keeping the size it committed with its
    /// top-left corner where the new box's is (DS-91).
    pub(crate) fn resize_row(&mut self, row: Row, size: [f32; 2], centre: [f64; 2]) {
        self.seat.react(true);
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => {
                self.resize_item(item, size);
                self.move_item(item, centre[0], centre[1]);
            }
            ContentRef::Window(_) => self.resize_window_row(row, size, centre),
            _ => {
                self.hold_back_row(row);
                let old = self.shell.placements.half_ext[row as usize];
                let b = crate::geom::Rect::from_xywh(
                    0.0,
                    0.0,
                    2.0 * old[0].max(size[0] * 0.5),
                    2.0 * old[1].max(size[1] * 0.5),
                );
                self.damage_row(row, &b);
                let pl = &mut self.shell.placements;
                pl.half_ext[row as usize] = [size[0] * 0.5, size[1] * 0.5, old[2]];
                pl.resolved[row as usize].pos[0] = centre[0];
                pl.resolved[row as usize].pos[1] = centre[1];
                pl.refresh_bounds(row);
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                let ws = self.shell.placements.workspace[row as usize];
                self.shell.mark_placements_changed(ws);
                self.selected_resized(row);
                if self.shell.placements.content[row as usize] == ContentRef::None
                    && let Some(w) = self.shell.workspaces.get_mut(ws as usize)
                {
                    w.proxies.dirty = true;
                }
                self.damage_row(row, &b);
            }
        }
    }

    /// A resolved key: to the keyboard focus, through the router (F1, F2, the barrier). The
    /// masks it carries are the keyboard's now: after the key, when it came through
    /// [`Stage::raw_key`].
    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one key event, as the keymap resolved it"
    )]
    pub(crate) fn key_event(
        &mut self,
        keysym: u32,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        t_dev: Ns,
    ) -> InputSeq {
        #[cfg(feature = "measure")]
        let t_stage = now_ns();
        self.guest_host_input(now_ns());
        self.seat.mods = mods;
        self.input_seq += 1;
        let seq = self.input_seq;
        if keysym == KEY_ESCAPE && pressed
            && (self.seat.projected_grab.is_some() || self.seat.projected_release.strong_count() > 0)
        {
            self.cancel_projected();
            return seq;
        }
        if self.seat.program_drag && keysym == KEY_ESCAPE {
            if pressed {
                self.seat.program_drag = false;
                self.seat.grab = Grab::None;
                self.seat.program.push(ProgramInput {
                    seq,
                    window: NO_WINDOW,
                    ev: ProgramEv::DragCancel {},
                    time: t_dev,
                });
                self.end_canvas_drag(None);
            }
            return seq;
        }
        if keysym == KEY_ESCAPE && matches!(self.seat.grab, Grab::Move { .. } | Grab::Resize { .. })
        {
            if pressed {
                self.cancel_manipulation();
            }
            return seq;
        }
        if self.seat.preview_drag.is_some() && keysym == KEY_ESCAPE {
            if pressed {
                self.end_preview_drag(None);
            }
            return seq;
        }
        let masks = self.seat.keyboard.masks();
        let at = self.key_owner().map(Target::Native);
        #[cfg(feature = "measure")]
        let native = at.is_some() || self.seat.router.focus().is_native();
        let to = match at.unwrap_or(self.seat.router.focus()) {
            Target::Native(item) => Some(item),
            _ => None,
        };
        self.pick_key(to, keysym, pressed, repeat);
        let ev = Ordered {
            seq,
            time: t_dev,
            at,
            ev: RoutedEv::Key {
                keysym,
                code,
                pressed,
                repeat,
                mods,
                text,
                masks,
            },
        };
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat.router.route(ev, now_ns(), &mut out);
        self.seat.deliveries = out;
        self.flush_deliveries();
        #[cfg(feature = "measure")]
        if pressed && native {
            let output = self.seat.output as u8;
            self.trace(InputTrace {
                seq,
                class: InputClass::Key,
                stage_only: false,
                output,
                t_dev,
                t_stage,
                t_routed: now_ns(),
                t_answered: 0,
            });
        }
        seq
    }

    /// A key from a device or a host, by evdev code: through the Stage's xkb state first (N3),
    /// then to the keyboard focus. A press bound to native content feeds the compose state and
    /// arms the repeat (programs repeat for themselves).
    pub fn raw_key(&mut self, code: u32, pressed: bool, t_dev: Ns) {
        let native = self.key_owner().is_some() || self.seat.router.focus().is_native();
        let r = self.seat.keyboard.key(code, pressed, native);
        if pressed && native {
            self.seat.keyboard.arm_repeat(code, now_ns());
        }
        self.seat.mods = r.mods;
        self.route_key(
            InputClass::Key,
            r.keysym,
            r.code,
            r.pressed,
            false,
            r.mods,
            r.text,
            t_dev,
        );
        self.update_leds();
    }

    /// The host's modifier state (a nested host's parent compositor, after a key or at keyboard
    /// enter): applied over the xkb state; a focused program hears of a change that no key of its
    /// own carried.
    pub fn host_modifiers(&mut self, masks: [u32; 4]) {
        if !self.seat.keyboard.set_masks(masks) {
            return;
        }
        self.seat.mods = self.seat.keyboard.mods();
        self.update_leds();
        if let Target::Program(window) = self.seat.router.focus() {
            let masks = self.seat.keyboard.masks();
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Modifiers { masks },
                time: now_ns(),
            });
        }
    }

    /// The host lost the keyboard (its window was unfocused): every held key is released to
    /// whoever has the focus, so nothing keeps repeating.
    pub fn host_keyboard_left(&mut self, t_dev: Ns) {
        self.cancel_hand();
        self.cancel_live_rect();
        self.switcher_end(false);
        for r in self.seat.keyboard.release_all() {
            self.seat.mods = r.mods;
            self.route_key(
                InputClass::Key,
                r.keysym,
                r.code,
                false,
                false,
                r.mods,
                None,
                t_dev,
            );
        }
    }

    /// Replaces the keymap of the Stage's xkb state with XKB text (v1): the parent compositor's
    /// when nested, the configured one on the displays. Programs get it through the glue
    /// ([`Stage::keymap`]).
    pub fn set_keymap_string(&mut self, text: &str) -> Result<(), KeymapError> {
        self.seat.keyboard.set_keymap(text)?;
        self.seat.mods = self.seat.keyboard.mods();
        Ok(())
    }

    /// The keymap as XKB text (v1) with a serial that changes with every keymap, for the glue
    /// to poll and hand to the Compositor's `set_keymap_string`. `None` without a keymap.
    pub fn keymap(&self) -> Option<(u64, Arc<str>)> {
        self.seat.keyboard.keymap()
    }

    /// The xkb masks `[depressed, latched, locked, group]` now.
    pub fn modifier_masks(&self) -> [u32; 4] {
        self.seat.keyboard.masks()
    }

    /// Delay and rate of key repeat for native content (a host's repeat information, or the
    /// configuration).
    pub fn set_repeat(&mut self, rate_hz: u32, delay_ms: u32) {
        self.seat.keyboard.repeat = crate::input::keyboard::RepeatInfo {
            rate_hz: rate_hz.min(100),
            delay_ms,
        };
        if rate_hz == 0 {
            self.seat.keyboard.cancel_repeat();
        }
    }

    /// The keyboard's settings (`01` "Keyboard settings"; DS-113): checked by the product's rules
    /// (`KeyboardSettings::validate`), then the keymap of those XKB names replaces the Stage's —
    /// programs get it as any new keymap — and the repeat takes the rate and delay. A refusal
    /// changes nothing and says why. A host that gets its keymap from a parent compositor sends
    /// that one again when the parent changes it: these settings are for a session of its own.
    pub fn set_keyboard_settings(
        &mut self,
        settings: &lince_wire::input::KeyboardSettings,
    ) -> Result<(), String> {
        settings.validate()?;
        self.seat
            .keyboard
            .set_names(&settings.layout, &settings.variant, &settings.options)
            .map_err(|_| "This system has no keyboard layout of that name.".to_string())?;
        self.seat.mods = self.seat.keyboard.mods();
        self.set_repeat(settings.repeat_rate, settings.repeat_delay_ms);
        Ok(())
    }

    /// The preferences of touch screens and tablets (`01` "Touch and tablets"; DS-117): checked by
    /// the product's rules (`validate_absolute`), then given to the host, which maps each device
    /// to its chosen output, calibrates its points and sends its tool buttons as the chosen ones.
    /// A refusal changes nothing and says why.
    pub fn set_absolute_preferences(
        &mut self,
        prefs: &lince_wire::input::AbsolutePreferences,
    ) -> Result<(), String> {
        lince_wire::input::validate_absolute(prefs)?;
        self.host.set_absolute_preferences(prefs);
        Ok(())
    }

    /// The touch screens and tablets the host reads now (the settings page that lists them);
    /// `None` where the host reads none of its own.
    pub fn absolute_devices(&self) -> Option<Vec<crate::host::AbsoluteDevice>> {
        self.host.absolute_devices()
    }

    /// When the input part of the loop must run next: the barrier's deadline or the next key
    /// repeat.
    pub(crate) fn input_deadline(&self) -> Option<Ns> {
        if !self.screen.grants.started {
            return Some(now_ns());
        }
        let d = match (self.seat.router.deadline(), self.seat.keyboard.repeat_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.seat.bindings.held_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = [
            self.reveal_deadline(),
            self.tooltip_deadline(),
            self.seat.configure_at,
            self.release_deadline(),
            self.clipboard_deadline(),
            self.shell.spins.next,
            self.appearance.next,
            self.sizing_deadline(),
            self.drag_hover_deadline(),
        ]
        .into_iter()
        .fold(d, |d, x| match (d, x) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        });
        let d = match (d, self.shell.slides.next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.shell.eases.next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.seat.mode_trial.map(|t| t.deadline)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.arrangement_trial()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.guests_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if self.links.ui_tx.spilled() > 0 || self.links.dyn_cmd.spilled() > 0 {
            let soon = now_ns() + 1_000_000;
            return Some(d.map_or(soon, |d| d.min(soon)));
        }
        d
    }

    /// Moves keyboard focus (the Stage decides: a click, a binding). With `follow`, the camera
    /// slides to the item on a spring and tracks it (`05u` #35).
    pub fn set_focus(&mut self, to: Target, follow: bool) {
        let old = self.seat.router.focus();
        if to != Target::None {
            self.camera_keys_released();
        }
        if old != to {
            if matches!(to, Target::Program(_)) {
                self.cancel_kanban_drag();
            }
            self.seat.before = old;
            self.note_focus_taken(old, to);
            self.seat.keyboard.reset_compose();
            self.seat.keyboard.cancel_repeat();
            match old {
                Target::Native(item) => self.links.ui_tx.send(UiEvent::Focus {
                    item,
                    gained: false,
                    by_keyboard: follow,
                }),
                Target::Program(window) => self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Focus {
                        gained: false,
                        masks: [0; 4],
                    },
                    time: now_ns(),
                }),
                Target::None => {}
            }
            self.seat.router.set_focus(to);
            if (old == Target::None) != (to == Target::None) {
                self.links.ui_tx.send(UiEvent::KeyboardHeld {
                    on: to != Target::None,
                });
            }
            match to {
                Target::Native(item) => self.links.ui_tx.send(UiEvent::Focus {
                    item,
                    gained: true,
                    by_keyboard: follow,
                }),
                Target::Program(window) => {
                    let masks = self.seat.keyboard.masks();
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Focus {
                            gained: true,
                            masks,
                        },
                        time: now_ns(),
                    });
                }
                Target::None => {}
            }
        }
        self.focus = match to {
            Target::Native(item) => Some(item),
            _ => None,
        };
        let row = match to {
            Target::Native(item) => self.item_row(item),
            Target::Program(w) => self.window_row(w),
            Target::None => None,
        };
        let tiled = row.is_some_and(|r| self.tile_focus(r));
        if (follow || tiled)
            && let Some(row) = row
        {
            self.follow_row(row);
        }
    }

    /// The views that show `row` slide to it.
    pub(crate) fn follow_row(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize] as usize;
        let now = now_ns();
        let Some(w) = self.shell.workspaces.get(ws) else {
            return;
        };
        for k in 0..w.shown_by.len() {
            let v = self.shell.workspaces[ws].shown_by[k];
            if self.shell.views[v as usize].is_overlay() {
                continue;
            }
            if self.is_spatial(v) {
                self.follow_row_3d(v, row);
                continue;
            }
            if self.seat.slides.len() <= v as usize {
                self.seat.slides.resize(v as usize + 1, None);
            }
            let from = self.shell.views[v as usize].camera.centre;
            let to = self.follow_target(v, row);
            self.seat.slides[v as usize] = Some((Slide::new(from, to, now), row));
            let o = self.shell.views[v as usize].output as usize;
            self.outputs[o].dirty = true;
        }
    }

    /// What a following camera aims at changed (the work rectangle): the outputs of the views
    /// that follow an item need frames to slide there.
    pub(crate) fn follows_moved(&mut self) {
        for v in 0..self.seat.slides.len() {
            if self.seat.slides[v].is_some()
                && let Some(view) = self.shell.views.get(v)
                && let Some(out) = self.outputs.get_mut(view.output as usize)
            {
                out.dirty = true;
            }
        }
    }

    /// Where the camera of view `v` goes to follow placement `row`: the item's centre, offset so
    /// it shows at the centre of the work rectangle. Recomputed every frame, so a zoom, the edit
    /// mode or a usable rectangle that changes moves the camera with it.
    fn follow_target(&self, v: u32, row: Row) -> [f64; 2] {
        if let Some(c) = self.tile_follow_target(v, row) {
            return c;
        }
        let p = self.shell.placements.resolved[row as usize].pos;
        let off = self.follow_offset(v);
        [p[0] + off[0], p[1] + off[1]]
    }

    /// Compose step 3 for a view's slide: the camera's centre at `t`, tracking the item.
    /// Returns `Some(centre)` while the slide moves the camera. For a screen layer — composed
    /// after the views below it took their cameras for the frame — the elements pinned to program
    /// windows are first placed against their windows, when something moved one (DS-74).
    pub(crate) fn slide_centre(&mut self, view: u32, t: Ns) -> Option<[f64; 2]> {
        if self.screen.pins_due
            && self
                .shell
                .views
                .get(view as usize)
                .is_some_and(|v| v.is_overlay())
        {
            self.place_window_pins();
        }
        if let Some(c) = self.workspace_slide_centre(view, t) {
            return Some(c);
        }
        let (mut slide, row) = (*self.seat.slides.get(view as usize)?)?;
        let to = self.follow_target(view, row);
        slide.track(t, to);
        let ppu = self.shell.views[view as usize].px_per_unit();
        let at = slide.at(t);
        let arrived = slide.arrived(t, ppu);
        if arrived {
            slide = Slide::rest(to, t);
        }
        self.seat.slides[view as usize] = Some((slide, row));
        let next = if arrived {
            [slide.x.to, slide.y.to]
        } else {
            at
        };
        if next != self.shell.views[view as usize].camera.centre {
            self.hold_back_camera(view);
        }
        if arrived {
            return Some([slide.x.to, slide.y.to]);
        }
        Some(at)
    }

    /// Whether a view's slide still moves (the output needs frames for it): until a frame showed
    /// it arrive (judged at that frame's presentation time, not at this turn's: a turn that runs
    /// after a frame's vblank must not end a slide the frame showed short of its target), or while
    /// the item it follows moves.
    pub(crate) fn sliding(&self, view: u32, _t: Ns) -> bool {
        if self.workspace_sliding(view) {
            return true;
        }
        match self.seat.slides.get(view as usize).copied().flatten() {
            Some((s, row)) => {
                let to = self.follow_target(view, row);
                !s.landed() || s.x.to != to[0] || s.y.to != to[1]
            }
            None => false,
        }
    }

    /// A transaction's input part (C12.2): hit maps, the focus Content reports, a hand-off of
    /// focus away from native content, the input-method state, and what it covers.
    pub(crate) fn apply_txn_input(&mut self, txn: &lince_wire::Txn) {
        #[cfg(feature = "measure")]
        {
            let now = now_ns();
            for t in self.seat.traces.iter_mut().rev() {
                if t.stage_only || t.seq > txn.covers_input {
                    continue;
                }
                if t.t_answered != 0 {
                    break;
                }
                t.t_answered = now;
            }
        }
        if let Some(focused) = txn.focused {
            let to = focused.map_or(Target::None, Target::Native);
            if self.seat.router.focus().is_native() || to.is_native() {
                let from = self.seat.router.focus();
                if from != to {
                    self.seat.keyboard.reset_compose();
                    if !to.is_native() {
                        self.seat.keyboard.cancel_repeat();
                    }
                    self.seat.before = from;
                    self.note_focus_taken(from, to);
                }
                self.seat.router.set_focus(to);
                self.focus = focused;
            }
        }
        if txn.focus_change.is_some() {
            self.seat.keyboard.reset_compose();
            self.seat.keyboard.cancel_repeat();
        }
        if let Some(ime) = &txn.ime {
            self.seat.ime = ime.clone();
        }
        let change = txn.focus_change.map(|fc| {
            let to = match fc.to {
                FocusRequest::Item(i) => Target::Native(i),
                FocusRequest::Window(w) => Target::Program(w),
                FocusRequest::Previous => self.seat.router.previous(),
                FocusRequest::None => Target::None,
            };
            (to, fc.at_seq)
        });
        if let Some((to, _)) = change {
            let from = self.seat.router.focus();
            self.note_focus_taken(from, to);
            self.focus = match to {
                Target::Native(i) => Some(i),
                _ => None,
            };
        }
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat
            .router
            .applied(txn.covers_input, change, now_ns(), &mut out);
        self.seat.deliveries = out;
        if let Some(t) = txn.tab_out {
            self.tab_out(t.item, t.back);
        }
        self.flush_deliveries();
    }

    /// A new hit map for an item, from Content's turn `turn`.
    pub(crate) fn push_hit_map(&mut self, item: ItemId, map: Arc<HitMap>, turn: u64) {
        self.seat.ptr_cache = None;
        let Some(it) = self.items.get_mut(item as usize) else {
            return;
        };
        if let Some(old) = it.hits.push(map, turn) {
            self.retire_hit_map(old);
        }
        if !self.seat.two_maps.contains(&item) {
            self.seat.two_maps.push(item);
        }
    }

    /// An output flipped: the older hit maps every output has flipped past go back to Content.
    pub(crate) fn hit_maps_flipped(&mut self) {
        if self.seat.two_maps.is_empty() {
            return;
        }
        let min = self
            .outputs
            .iter()
            .map(|o| o.flipped_turn)
            .min()
            .unwrap_or(0);
        let mut k = 0;
        while k < self.seat.two_maps.len() {
            let item = self.seat.two_maps[k];
            let dropped = self
                .items
                .get_mut(item as usize)
                .and_then(|it| it.hits.drop_older_than(min));
            if let Some(m) = dropped {
                self.retire_hit_map(m);
                self.seat.two_maps.swap_remove(k);
            } else {
                k += 1;
            }
        }
    }

    /// The barrier's 50 ms: held events go on without Content's answer (an overrun record). Then
    /// a key repeat that came due, for native content only.
    pub(crate) fn input_tick(&mut self) {
        self.flush_motion();
        self.guests_tick(now_ns());
        self.grant_first_items();
        self.slide_tick(now_ns());
        self.recycle_rows();
        self.tiling_tick();
        self.focus_tick();
        self.drag_hover_tick(now_ns());
        self.sizing_tick(now_ns());
        self.window_children_tick();
        self.release_hidden(now_ns());
        self.clipboard_tick(now_ns());
        self.mode_trial_tick(now_ns());
        self.arrangement_trial_tick(now_ns());
        self.switcher_tick();
        self.report_zoom();
        self.report_shown();
        if self.seat.router.deadline().is_some_and(|d| now_ns() >= d) {
            let mut out = std::mem::take(&mut self.seat.deliveries);
            if self.seat.router.tick(now_ns(), &mut out) {
                self.counters.input_overruns += 1;
            }
            self.seat.deliveries = out;
            self.flush_deliveries();
        }
        self.flush_hold();
        self.place_popups();
        if !self.shell.previews.list.is_empty() {
            self.place_previews();
        }
        if !self.shell.holes.list.is_empty() {
            self.place_holes();
        }
        if self.seat.preview_drag.is_some() {
            self.preview_drag_tick();
        }
        self.place_tooltips();
        self.place_highlight();
        if self.screen.files.open() {
            self.keep_pickers_on_top();
        }
        self.tooltip_tick(now_ns());
        self.update_reveals(now_ns());
        self.flush_value_move();
        self.flush_configures(false);
        if !self.seat.constraints.is_empty() || self.seat.host_constraint.is_some() {
            self.sync_host_constraint();
        }
        self.sync_host_cursor();
        for (item, node, samples) in std::mem::take(&mut self.seat.samples) {
            self.links.ui_tx.send(UiEvent::PenSamples {
                item,
                node,
                samples,
            });
        }
        self.links.ui_tx.flush();
        self.links.dyn_cmd.flush();
        if self
            .seat
            .keyboard
            .repeat_due()
            .is_some_and(|d| now_ns() >= d)
        {
            if self.key_owner().is_none() && !self.seat.router.focus().is_native() {
                self.seat.keyboard.cancel_repeat();
            } else if let Some((r, due)) = self.seat.keyboard.take_repeat(now_ns()) {
                self.route_key(
                    InputClass::Key,
                    r.keysym,
                    r.code,
                    true,
                    true,
                    r.mods,
                    r.text,
                    due,
                );
            }
        }
        if let Some(command) = self
            .seat
            .bindings
            .take_held(now_ns(), self.seat.keyboard.repeat.rate_hz)
        {
            let seq = self.next_input_seq();
            self.send_ui(UiEvent::Command {
                seq,
                item: None,
                command,
            });
        }
    }

    /// Sends what the router decided: native events to Content, program events to the
    /// protocol front end.
    pub(crate) fn flush_deliveries(&mut self) {
        let out = std::mem::take(&mut self.seat.deliveries);
        for d in &out {
            let Ordered { seq, time, ev, .. } = &d.event;
            match (d.to, ev) {
                (
                    Target::Native(item),
                    RoutedEv::Key {
                        keysym,
                        code,
                        pressed,
                        repeat,
                        mods,
                        text,
                        ..
                    },
                ) => {
                    self.links.ui_tx.send(UiEvent::Key {
                        seq: *seq,
                        item,
                        keysym: *keysym,
                        code: *code,
                        pressed: *pressed,
                        repeat: *repeat,
                        mods: *mods,
                        text: text.clone(),
                        time: *time,
                    });
                }
                (
                    Target::Native(item),
                    RoutedEv::Press {
                        source,
                        button,
                        node,
                        bind_gen,
                        local,
                        pen,
                        ..
                    },
                ) => {
                    self.button_reply.sent(*seq, now_ns());
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq: *seq,
                        source: *source,
                        item,
                        node: *node,
                        bind_gen: *bind_gen,
                        kind: PointerKind::Press {
                            button: *button,
                            clicks: 1,
                        },
                        local: *local,
                        mods: self.seat.mods,
                        pen: *pen,
                        time: *time,
                    });
                }
                (
                    Target::Native(item),
                    RoutedEv::Release {
                        source,
                        button,
                        node,
                        bind_gen,
                        local,
                        pen,
                        ..
                    },
                ) => {
                    self.button_reply.sent(*seq, now_ns());
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq: *seq,
                        source: *source,
                        item,
                        node: *node,
                        bind_gen: *bind_gen,
                        kind: PointerKind::Release { button: *button },
                        local: *local,
                        mods: self.seat.mods,
                        pen: *pen,
                        time: *time,
                    });
                }
                (Target::Native(_), RoutedEv::Touch { .. }) => {}
                (
                    Target::Native(item),
                    RoutedEv::Axis {
                        frame,
                        local,
                        node,
                        bind_gen,
                    },
                ) => {
                    let delta = native_scroll(frame, self.seat.mods.has(Mods::SHIFT));
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq: *seq,
                        source: PointerSource::Mouse,
                        item,
                        node: *node,
                        bind_gen: *bind_gen,
                        kind: PointerKind::Wheel {
                            delta,
                            steps: frame.steps,
                        },
                        local: *local,
                        mods: self.seat.mods,
                        pen: None,
                        time: *time,
                    });
                }
                (Target::Program(window), ev) => {
                    let pe = match ev {
                        RoutedEv::Key { repeat: true, .. } => continue,
                        RoutedEv::Key {
                            keysym,
                            code,
                            pressed,
                            mods,
                            text,
                            masks,
                            ..
                        } => ProgramEv::Key {
                            keysym: *keysym,
                            code: *code,
                            pressed: *pressed,
                            mods: *mods,
                            text: text.clone(),
                            masks: *masks,
                        },
                        RoutedEv::Press {
                            button,
                            window_local,
                            ..
                        } => ProgramEv::Button {
                            button: *button,
                            pressed: true,
                            local: *window_local,
                        },
                        RoutedEv::Release {
                            button,
                            window_local,
                            ..
                        } => ProgramEv::Button {
                            button: *button,
                            pressed: false,
                            local: *window_local,
                        },
                        RoutedEv::Axis { frame, local, .. } => ProgramEv::Axis {
                            frame: *frame,
                            local: *local,
                        },
                        RoutedEv::Touch { id, phase, local } => ProgramEv::Touch {
                            id: *id,
                            phase: *phase,
                            local: *local,
                        },
                    };
                    self.seat.program.push(ProgramInput {
                        seq: *seq,
                        window,
                        ev: pe,
                        time: *time,
                    });
                    if matches!(
                        ev,
                        RoutedEv::Release {
                            source: PointerSource::Mouse,
                            ..
                        }
                    ) && self.pointer_program() != Some(window)
                    {
                        self.seat.program.push(ProgramInput {
                            seq: *seq,
                            window,
                            ev: ProgramEv::Leave {},
                            time: *time,
                        });
                    }
                }
                (Target::None, _) => self.counters.inputs_dropped += 1,
            }
        }
        let mut out = out;
        out.clear();
        self.seat.deliveries = out;
    }

    /// What the Stage holds about an item's hit maps and the input state.
    pub fn hit_probe(&self, item: ItemId) -> HitProbe {
        let focus = self.seat.router.focus();
        HitProbe {
            maps: self
                .items
                .get(item as usize)
                .map(|it| it.hits.versions())
                .unwrap_or_default(),
            flipped_turn: self.outputs.iter().map(|o| o.flipped_turn).collect(),
            ime: self.seat.ime.clone(),
            focus_item: match focus {
                Target::Native(i) => Some(i),
                _ => None,
            },
            focus_window: match focus {
                Target::Program(w) => Some(w),
                _ => None,
            },
            in_flight: self.seat.router.in_flight(),
            held: self.seat.router.held(),
            overruns: self.seat.router.overruns,
            masks: self.seat.keyboard.masks(),
            keymap_serial: self.seat.keyboard.serial(),
        }
    }

    /// Takes the program input decided so far, for the protocol front end.
    pub fn take_program_input(&mut self, out: &mut Vec<ProgramInput>) {
        out.append(&mut self.seat.program);
    }

    /// Pushes what waits for room in the rings to Content, Dynamics and the raster worker: the
    /// harness calls it after `shutdown`, so the stop requests are not left behind.
    pub fn flush_links(&mut self) {
        self.links.ui_tx.flush();
        self.links.dyn_cmd.flush();
        self.links.raster_tx.flush();
    }

    /// Sends an event to Content (for the shell modules that hold no ring).
    pub(crate) fn send_ui(&mut self, ev: UiEvent) {
        self.links.ui_tx.send(ev);
    }

    /// The pointer mode of the canvas.
    pub fn set_mode(&mut self, mode: Mode) {
        self.seat.mode = mode;
    }

    /// The modifier state (from the keymap).
    pub fn set_mods(&mut self, mods: Mods) {
        self.seat.mods = mods;
    }
}

impl<H: Host> Stage<H> {
    /// One event a host reported (`Host::poll`), or a test played (`StageCtl::Host`).
    pub(crate) fn host_event(&mut self, ev: HostEvent) {
        let known = |o: usize, n: usize| o < n;
        let n = self.outputs.len();
        match ev {
            HostEvent::Flip { output, serial, ts } if known(output, n) => {
                self.on_flip(output, serial, ts, false)
            }
            HostEvent::Presented {
                output,
                serial,
                ts,
                seq,
            } if known(output, n) => self.on_presented(output, serial, ts, seq),
            HostEvent::Discarded { output, serial } if known(output, n) => {
                self.on_flip(output, serial, now_ns(), true)
            }
            HostEvent::TargetReady { output } if known(output, n) => {
                self.outputs[output].dirty = true
            }
            HostEvent::Resized {
                output,
                width,
                height,
            } if known(output, n) => self.on_resize(output, width, height),
            HostEvent::Input { class, code, t_dev } => self.on_input(class, code, t_dev),
            HostEvent::Key {
                code,
                pressed,
                t_dev,
            } => self.raw_key(code, pressed, t_dev),
            HostEvent::Modifiers { masks } => self.host_modifiers(masks),
            HostEvent::Keymap => {
                if let Some(text) = self.host.take_keymap()
                    && self.set_keymap_string(&text).is_err()
                {
                    self.counters.requests_ignored += 1;
                }
                self.update_leds();
            }
            HostEvent::Repeat { rate_hz, delay_ms } => self.set_repeat(rate_hz, delay_ms),
            HostEvent::KeyboardLeft => self.host_keyboard_left(now_ns()),
            HostEvent::Pointer {
                output,
                pos,
                kind,
                t_dev,
            } => self.pointer(output, pos, kind, t_dev),
            HostEvent::Close => self.status.close_requested.store(true, Ordering::Relaxed),
            HostEvent::Presentable {
                output,
                presentable,
            } if known(output, n) => self.host_presentable(output, presentable),
            HostEvent::OutputChanged { output } if known(output, n) => {
                self.host_output_changed(output)
            }
            HostEvent::Session { active } => self.host_session(active),
            HostEvent::Touch {
                output,
                id,
                phase,
                pos,
                t_dev,
            } => self.touch(output, id, phase, pos, t_dev),
            HostEvent::TouchFrame => self.touch_frame(),
            HostEvent::Tablet {
                output,
                tool,
                proximity,
                tip,
                pos,
                pressure,
                tilt,
                rotation,
                t_dev,
            } => self.tablet(
                output,
                tool,
                proximity,
                tip,
                pos,
                PenSample {
                    pos: [0.0, 0.0],
                    pressure,
                    tilt,
                    rotation,
                    time: t_dev,
                },
            ),
            HostEvent::Lid { closed } => self.seat.lid_closed = closed,
            _ => self.counters.requests_ignored += 1,
        }
    }

    /// Whether the host asked the session to end since this was last asked (`HostEvent::Close`:
    /// its window was closed, the physical session's exit chord). The Program decides what that
    /// means: closing to the tray, or the end of the run (DS-124). Asking takes the request.
    pub fn take_close_request(&mut self) -> bool {
        self.status.close_requested.swap(false, Ordering::Relaxed)
    }

    /// Takes the host's windows off the user's desktop or brings them back (`Host::set_shown`,
    /// DS-124), with the activation token the desktop gave for the user's click, if any; what
    /// the host did. A host that really hides them reports its outputs unpresentable until they
    /// are back, so nothing is composed for a window nobody sees.
    pub fn set_host_shown(&mut self, shown: bool, token: Option<&str>) -> crate::host::Shown {
        self.host.set_shown(shown, token)
    }

    /// Shows output `o` magnified by `factor` around the pointer (`Host::set_magnification`,
    /// DS-125; the rules are `lince_wire::magnify`). The Stage composes the same picture; the
    /// host shows the part around the cursor, so nothing of the layout, the input or the frame
    /// path changes here. The output is redrawn once so the host's next commit carries the part.
    /// `Err` says why the factor was not taken; the display then shows what it showed.
    pub fn set_output_magnification(&mut self, o: usize, factor: f32) -> Result<(), String> {
        if o >= self.outputs.len() {
            return Err("This display is not connected.".into());
        }
        if !lince_wire::magnify::valid(factor) {
            return Err(format!(
                "A display is magnified between {} and {} times.",
                lince_wire::magnify::MINIMUM,
                lince_wire::magnify::MAXIMUM
            ));
        }
        self.host.set_magnification(o, factor)?;
        if self.seat.magnification.len() <= o {
            self.seat
                .magnification
                .resize(o + 1, lince_wire::magnify::MINIMUM);
        }
        self.seat.magnification[o] = factor;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
        Ok(())
    }

    /// The factor output `o` is magnified by (1: not magnified).
    pub fn output_magnification(&self, o: usize) -> f32 {
        self.seat
            .magnification
            .get(o)
            .copied()
            .unwrap_or(lince_wire::magnify::MINIMUM)
    }

    /// The output the pointer is on.
    pub fn pointer_output(&self) -> usize {
        self.seat.output
    }

    /// The modes output `o`'s display offers, with the one it shows (`Host::output_modes`).
    pub fn output_modes(&self, o: usize) -> Vec<crate::host::OutputMode> {
        self.host.output_modes(o)
    }

    /// Shows another mode on output `o` for [`MODE_TRIAL_NS`]: the size asked for at the rate
    /// nearest `refresh_mhz` (`None`: the fastest at that size), which must be one the display
    /// offers (DS-126). **This is the only way a mode changes**, and the deadline that puts the
    /// mode before back is armed before the host is asked: kept with [`Stage::keep_output_mode`],
    /// else it goes back by itself (`mode_trial_tick`), whatever the display then shows or fails
    /// to show. One trial at a time. `Err` says why nothing changed.
    pub fn try_output_mode(
        &mut self,
        o: usize,
        width: u32,
        height: u32,
        refresh_mhz: Option<u32>,
    ) -> Result<crate::host::OutputMode, String> {
        if self.seat.mode_trial.is_some() || self.seat.arrangement_trial.is_some() {
            return Err("A display mode is being tried: keep it or revert it first.".into());
        }
        let modes = self.host.output_modes(o);
        let Some(before) = modes.iter().find(|m| m.current).copied() else {
            return Err("This display host sets no display mode.".into());
        };
        let nearest = |m: &&crate::host::OutputMode| match refresh_mhz {
            Some(rate) => m.refresh_mhz.abs_diff(rate),
            None => u32::MAX - m.refresh_mhz,
        };
        let Some(wanted) = modes
            .iter()
            .filter(|m| m.width == width && m.height == height)
            .min_by_key(nearest)
            .copied()
        else {
            return Err(format!("This display offers no {width}×{height} mode."));
        };
        if wanted.current {
            return Err("This display shows that mode already.".into());
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.seat.mode_trial = Some(ModeTrial {
            output: o,
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            reverting: false,
            before: [before.width, before.height, before.refresh_mhz],
            deadline: now_ns().saturating_add(MODE_TRIAL_NS),
        });
        if let Err(why) =
            self.host
                .set_output_mode(o, wanted.width, wanted.height, wanted.refresh_mhz)
        {
            self.seat.mode_trial = None;
            return Err(why);
        }
        Ok(wanted)
    }

    /// The mode being tried and when it goes back, if one is: the output and the deadline.
    pub fn output_mode_trial(&self) -> Option<(usize, Ns)> {
        self.seat.mode_trial.map(|t| (t.output, t.deadline))
    }

    /// A failed rollback or an elapsed deadline cannot be confirmed, even
    /// before the host has processed its next timer event.
    pub fn confirmable_mode_trial(&self) -> Option<(usize, u64, Ns)> {
        self.seat.mode_trial
            .filter(|t| !t.reverting && now_ns() < t.deadline)
            .map(|t| (t.output, t.generation, t.deadline))
    }

    /// Keeps the mode being tried: the deadline is disarmed. The output it was, if one was.
    pub fn keep_output_mode(&mut self) -> Option<usize> {
        self.mode_trial_tick(now_ns());
        self.confirmable_mode_trial()?;
        self.seat.mode_trial.take().map(|t| t.output)
    }

    /// Puts the mode before the trial back now. `Ok(None)`: no mode was being tried. When the
    /// host refuses, the trial stays and is tried again a second later, until the mode is back.
    pub fn revert_output_mode(&mut self) -> Result<Option<usize>, String> {
        let Some(trial) = self.seat.mode_trial.take() else {
            return Ok(None);
        };
        let [width, height, refresh_mhz] = trial.before;
        match self
            .host
            .set_output_mode(trial.output, width, height, refresh_mhz)
        {
            Ok(()) => Ok(Some(trial.output)),
            Err(why) => {
                self.seat.mode_trial = Some(ModeTrial {
                    reverting: true,
                    deadline: now_ns().saturating_add(crate::time::NS_PER_SEC),
                    ..trial
                });
                Err(why)
            }
        }
    }

    /// A mode tried past its deadline goes back (DS-126). One comparison a turn while none is
    /// tried.
    pub(crate) fn mode_trial_tick(&mut self, now: Ns) {
        if self.seat.mode_trial.is_some_and(|t| now >= t.deadline) {
            let _ = self.revert_output_mode();
        }
    }

    /// P-1: an output can or cannot present. While it cannot, its clock is disarmed and nothing
    /// arms it (no wake-up per period, C10); its damage is kept. When it can again, all of it is
    /// redrawn: its targets may be new, and what it showed is unknown.
    pub(crate) fn host_presentable(&mut self, o: usize, presentable: bool) {
        if self.seat.unpresentable.len() <= o {
            self.seat.unpresentable.resize(o + 1, false);
        }
        let could = !self.seat.unpresentable[o];
        self.seat.unpresentable[o] = !presentable;
        if !presentable {
            if matches!(
                self.outputs[o].clock.state,
                crate::present::clock::ClockState::Armed { .. }
            ) {
                let action = self.outputs[o].clock.compose_idle();
                self.apply_timer(o, action);
            }
            return;
        }
        if !could {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }

    /// Whether output `o` can show frames now (P-1).
    pub fn presentable(&self, o: usize) -> bool {
        !self.seat.unpresentable.get(o).copied().unwrap_or(false)
    }

    /// P-9: an idle clock takes the host's newest vblank as its phase before it arms, so a long
    /// idle does not drift it off the display's refresh.
    pub(crate) fn rephase_idle_clock(&mut self, o: usize) {
        if self.outputs[o].clock.state != crate::present::clock::ClockState::Idle {
            return;
        }
        if let Some(t) = self.host.vblank_time(o) {
            let c = &mut self.outputs[o].clock;
            if t > c.last_vblank || !c.phase_known {
                c.last_vblank = t;
                c.phase_known = true;
            }
        }
    }

    /// Arms an idle output, with nothing damaged, for its first vblank at or after `not_before`,
    /// because a frame callback is owed to an item it shows (DS-34): it composes at that vblank's
    /// late latch, finds nothing new unless something changed meanwhile, and that vblank answers
    /// the callback. Never at once (a host that shows a frame at once when idle, D-48): nothing
    /// is drawn for it, so there is nothing to show sooner, and an answer at once would name a
    /// vblank still ahead. An output that composes already, or cannot present, is left as it is.
    pub(crate) fn arm_idle_for_frame(&mut self, o: usize, not_before: Ns) {
        use crate::present::clock::{ClockState, TimerAction};
        if self.outputs[o].clock.state != ClockState::Idle || !self.presentable(o) {
            return;
        }
        let now = now_ns();
        self.rephase_idle_clock(o);
        let ctx = self.arm_ctx(o, now);
        let clock = &mut self.outputs[o].clock;
        let at_once = std::mem::replace(&mut clock.at_once_when_idle, false);
        let mut action = clock.on_damage(&ctx);
        clock.at_once_when_idle = at_once;
        for _ in 0..4 {
            match clock.state {
                ClockState::Armed { target, .. } if target < not_before => {
                    action = clock.compose_deferred(&ctx)
                }
                _ => break,
            }
        }
        self.apply_timer(o, action);
        self.status.idle[o].store(false, Ordering::Relaxed);
        if action != TimerAction::Keep {
            self.run_look_ahead(o, now);
        }
    }

    /// P-2: an output's description changed (a mode set, a hot-plug into its slot): its clock
    /// takes the new period, latency and phase, its views the new size and scale, and all of it
    /// is redrawn.
    pub(crate) fn host_output_changed(&mut self, o: usize) {
        let Some(desc) = self.host.outputs().get(o).cloned() else {
            return;
        };
        let out = &mut self.outputs[o];
        let resized = out.desc.width != desc.width || out.desc.height != desc.height;
        let rescaled = out.desc.scale != desc.scale;
        if out.desc.period_ns != desc.period_ns {
            out.governor = crate::present::governor::FlatGovernor::new(desc.period_ns, 1.0);
        }
        out.clock.period_ns = desc.period_ns.max(1);
        out.clock.present_latency_ns = desc.present_latency_ns;
        out.clock.at_once_when_idle = desc.shows_at_once_when_idle;
        if let Some(phase) = desc.phase {
            out.clock.last_vblank = phase;
            out.clock.phase_known = true;
        }
        let (w, h, scale) = (desc.width, desc.height, desc.scale);
        out.desc = OutputDesc {
            width: out.desc.width,
            height: out.desc.height,
            ..desc
        };
        if rescaled {
            for k in 0..self.outputs[o].views.len() {
                let v = self.outputs[o].views[k] as usize;
                let ctx = self.text.ctx_for_scale(scale);
                let view = &mut self.shell.views[v];
                view.px_per_logical = scale;
                view.label_ctx = ctx;
                view.placements_changed = true;
                view.list_dirty = true;
            }
        }
        if resized || rescaled {
            self.on_resize(o, w, h);
        } else {
            self.surfaces
                .events
                .push(crate::surfaces::SurfaceEvent::OutputChanged { output: o });
        }
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
    }

    /// P-3: the session became inactive (another virtual terminal) or active again. Going
    /// inactive ends what the pointer, the touch points and the tools held: a move or resize ends
    /// where it is (and is saved), except one a hand holds, which is cancelled back to its start, a native press is cancelled, a program gets its button back, a
    /// program's drag is cancelled. The host releases held keys and buttons itself.
    pub(crate) fn host_session(&mut self, active: bool) {
        if !active {
            self.cancel_kanban_drag();
        }
        self.seat.session_inactive = !active;
        if active {
            return;
        }
        // A drag a hand holds is cancelled, not ended where it is: losing the focus must not
        // commit a move nobody released (Ailuros 16, "Cancel a drag on … loss of focus").
        self.cancel_hand();
        let now = now_ns();
        let (o, pos) = (self.seat.output, self.seat.pos);
        match self.seat.grab {
            Grab::Move { .. } | Grab::Resize { .. } => self.pointer_release(o, pos, 0, now),
            Grab::Content {
                item,
                node,
                bind_gen,
                ..
            } => {
                self.seat.grab = Grab::None;
                self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now);
            }
            Grab::Program { window, button } => {
                self.seat.grab = Grab::None;
                self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Button {
                        button,
                        pressed: false,
                        local: [0.0, 0.0],
                    },
                    time: now,
                });
            }
            Grab::Value {
                item,
                node,
                bind_gen,
                last,
                ..
            } => {
                self.seat.grab = Grab::None;
                self.seat.value_move = None;
                self.links.ui_tx.send(UiEvent::Value {
                    item,
                    node,
                    bind_gen,
                    fraction: last,
                    phase: lince_wire::ValuePhase::End,
                });
            }
            Grab::Look { view, .. } => {
                self.camera_looking(view, false);
                self.seat.grab = Grab::None;
            }
            Grab::PreviewDrag { .. } => self.end_preview_drag(None),
            Grab::Context { .. } | Grab::Pan { .. } | Grab::Select { .. } | Grab::None => {
                self.seat.grab = Grab::None
            }
        }
        if self.seat.program_drag {
            self.seat.program_drag = false;
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: NO_WINDOW,
                ev: ProgramEv::DragCancel {},
                time: now,
            });
        }
        if !self.seat.touches.is_empty() && o < self.outputs.len() {
            self.touch(o, 0, TouchPhase::Cancel, pos, now);
        }
        for (_, t) in std::mem::take(&mut self.seat.tools) {
            match t.down {
                Some(TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                }) => self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now),
                Some(TouchAt::Window(window)) => self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Button {
                        button: button::LEFT,
                        pressed: false,
                        local: [0.0, 0.0],
                    },
                    time: now,
                }),
                _ => {}
            }
        }
        self.seat.gesture = None;
        self.seat.wheel_keep = None;
        if let Some((item, node)) = self.seat.hover.take() {
            self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], now);
        }
        self.reveal_hover(None, now);
        self.seat.keyboard.cancel_repeat();
        self.flush_deliveries();
    }

    /// View `view` shows another workspace now (DS-54): what the pointer, touch points and tools
    /// held there, or on what no view shows any more, lets go — a move or resize ends where it is
    /// (and is saved), a live rectangle gives back the selection it replaced, a pan ends, a native
    /// press is cancelled, a program gets its button or touch point back; fingers on that canvas
    /// stop moving it until they lift, and a gesture over it goes nowhere.
    pub(crate) fn release_switched(&mut self, view: u32) {
        let now = now_ns();
        let (o, pos) = (self.seat.output, self.seat.pos);
        let gone_item = |s: &Self, item: ItemId| s.item_row(item).is_some_and(|r| !s.row_shown(r));
        let gone_window = |s: &Self, w: WindowId| s.window_row(w).is_some_and(|r| !s.row_shown(r));
        match self.seat.grab {
            Grab::Move { view: v, row, .. } | Grab::Resize { view: v, row, .. }
                if v == view || !self.row_shown(row) =>
            {
                self.pointer_release(o, pos, 0, now)
            }
            Grab::Context { hit, .. } if hit.view() == view => self.seat.grab = Grab::None,
            Grab::Pan { view: v, .. } if v == view => self.seat.grab = Grab::None,
            Grab::Look { view: v, .. } if v == view => {
                self.camera_looking(v, false);
                self.seat.grab = Grab::None;
            }
            Grab::Select { view: v, .. } if v == view => {
                self.cancel_live_rect();
                self.seat.grab = Grab::None;
            }
            Grab::Content {
                item,
                node,
                bind_gen,
                ..
            } if gone_item(self, item) => {
                self.seat.grab = Grab::None;
                self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now);
            }
            Grab::Program { window, button } if gone_window(self, window) => {
                self.seat.grab = Grab::None;
                self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Button {
                        button,
                        pressed: false,
                        local: [0.0, 0.0],
                    },
                    time: now,
                });
            }
            Grab::Value {
                item,
                node,
                bind_gen,
                last,
                ..
            } if gone_item(self, item) => {
                self.seat.grab = Grab::None;
                self.seat.value_move = None;
                self.links.ui_tx.send(UiEvent::Value {
                    item,
                    node,
                    bind_gen,
                    fraction: last,
                    phase: lince_wire::ValuePhase::End,
                });
            }
            _ => {}
        }
        if self
            .seat
            .canvas_touch
            .as_ref()
            .is_some_and(|c| c.view == view)
        {
            self.seat.canvas_touch = None;
        }
        for k in 0..self.seat.touches.len() {
            let (id, at) = self.seat.touches[k];
            let gone = match at {
                TouchAt::Canvas { view: v } => v == view,
                TouchAt::Pointer => self.seat.grab == Grab::None,
                TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                } if gone_item(self, item) => {
                    self.send_pointer_from(
                        PointerSource::Touch(id),
                        item,
                        node,
                        bind_gen,
                        PointerKind::Cancel,
                        [0.0, 0.0],
                        now,
                    );
                    true
                }
                TouchAt::Window(window) if gone_window(self, window) => {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Touch {
                            id,
                            phase: TouchPhase::Cancel,
                            local: [0.0, 0.0],
                        },
                        time: now,
                    });
                    if !self.seat.touched.contains(&window) {
                        self.seat.touched.push(window);
                    }
                    true
                }
                _ => false,
            };
            if gone {
                self.seat.touches[k].1 = TouchAt::Nothing;
            }
        }
        for k in 0..self.seat.tools.len() {
            let gone = match self.seat.tools[k].1.down {
                Some(TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                }) if gone_item(self, item) => {
                    self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now);
                    true
                }
                Some(TouchAt::Window(window)) if gone_window(self, window) => {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Button {
                            button: button::LEFT,
                            pressed: false,
                            local: [0.0, 0.0],
                        },
                        time: now,
                    });
                    true
                }
                _ => false,
            };
            if gone {
                self.seat.tools[k].1.down = Some(TouchAt::Nothing);
            }
        }
        match self.seat.gesture {
            Some(GestureAt::Pinch { view: v, .. }) if v == view => self.seat.gesture = None,
            Some(GestureAt::Kept { view: Some(v), .. }) if v == view => {
                if let Some(GestureAt::Kept { view: kept, .. }) = self.seat.gesture.as_mut() {
                    *kept = None;
                }
            }
            _ => {}
        }
        if let Some((item, node)) = self.seat.hover
            && gone_item(self, item)
        {
            self.seat.hover = None;
            self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], now);
        }
        self.flush_deliveries();
    }

    /// The input sequence the next ordered input takes (a bound command's key, DS-56).
    pub(crate) fn next_input_seq(&self) -> InputSeq {
        self.input_seq + 1
    }

    /// An event for the glue that concerns no window (a selection, DS-90), after the input
    /// routed so far.
    pub(crate) fn tell_glue(&mut self, ev: ProgramEv) {
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: NO_WINDOW,
            ev,
            time: now_ns(),
        });
    }

    /// An event for the glue about program window `window` that is no input (a size asked of it,
    /// DS-91), after the input routed so far.
    pub(crate) fn tell_program(&mut self, window: WindowId, ev: ProgramEv) {
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window,
            ev,
            time: now_ns(),
        });
    }

    /// Output `o` is redrawn whole at its next frame.
    pub(crate) fn damage_output(&mut self, o: usize) {
        if let Some(out) = self.outputs.get_mut(o) {
            out.damage.add_full();
            out.dirty = true;
        }
    }

    /// Four fingers moved `travel` logical px down (negative: up), lifting at `speed` logical px a
    /// second, on output `o`: past the commit travel (a quarter of the output, or the user's
    /// threshold; DS-121), or released fast that way, they open Overview (down) or close it (up) — Content's commands, run when the gesture ends (`05d`
    /// §10). Overview is Content's element, so nothing follows the fingers meanwhile (DS-55).
    fn overview_swipe(&mut self, o: usize, travel: f32, speed: f32) {
        let Some(out) = self.outputs.get(o) else {
            return;
        };
        let h = f64::from(out.desc.height) / f64::from(out.desc.scale.max(1e-3));
        let (travel, speed) = (f64::from(travel), f64::from(speed));
        let fast = speed.abs() >= crate::shell::workspaces::FLING_LPX_S && speed * travel > 0.0;
        if travel == 0.0
            || (travel.abs() < self.shell.switching.gestures.commit_travel(h, 1.0) && !fast)
        {
            return;
        }
        let command = if travel > 0.0 {
            lince_wire::screen::command::OPEN_OVERVIEW
        } else {
            lince_wire::screen::command::CLOSE_OVERVIEW
        };
        self.input_seq += 1;
        self.links.ui_tx.send(UiEvent::Command {
            seq: self.input_seq,
            item: None,
            command,
        });
    }

    /// A tablet tool (P-5, C12.4): its tip pressed on a native control presses it with the tool
    /// as the source and a pen sample, and its motion while down reaches that control — batched
    /// once per turn in a `WANTS_SAMPLES` region (a drawing surface), as `Motion` with the
    /// sample elsewhere. On a program window it is the left button and the pointer's motion until
    /// programs get tablet events; elsewhere it does nothing yet. Leaving proximity lifts a tip
    /// that was down.
    #[allow(clippy::too_many_arguments, reason = "the fields of one tablet event")]
    pub fn tablet(
        &mut self,
        o: usize,
        tool: u64,
        proximity: Option<bool>,
        tip: Option<bool>,
        pos: [f64; 2],
        pen: PenSample,
    ) {
        if o >= self.outputs.len() || self.seat.session_inactive {
            return;
        }
        let source = PointerSource::Tablet((tool ^ (tool >> 32)) as u32);
        let k = match self.seat.tools.iter().position(|(t, _)| *t == tool) {
            Some(k) => k,
            None => {
                self.seat.tools.push((tool, ToolState::default()));
                self.seat.tools.len() - 1
            }
        };
        let state = self.seat.tools[k].1;
        let lift = tip == Some(false) || proximity == Some(false);
        if tip == Some(true) && state.down.is_none() {
            let (at, samples, slot) = match self.hit_displayed(o, pos) {
                Some(Hit::Window { window, .. }) => (TouchAt::Window(window), false, 0),
                Some(
                    h @ Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, _, _, slot)),
                        ..
                    },
                ) if self.gate_allows(&h, Gesture::Content) => (
                    TouchAt::Native {
                        item,
                        node,
                        bind_gen,
                        focus_on_down: native_press_focus(true, flags),
                    },
                    flags & hit_flags::WANTS_SAMPLES != 0,
                    slot,
                ),
                _ => (TouchAt::Nothing, false, 0),
            };
            self.seat.tools[k].1 = ToolState {
                down: Some(at),
                samples,
                slot,
            };
            self.tool_button(o, pos, at, slot, source, true, pen);
        } else if lift && let Some(at) = state.down {
            self.seat.tools[k].1.down = None;
            self.tool_button(o, pos, at, state.slot, source, false, pen);
        } else if let Some(at) = state.down {
            match at {
                TouchAt::Window(window) => {
                    if let Some(local) = self.window_local_at(o, pos, window) {
                        self.seat.program.push(ProgramInput {
                            seq: self.input_seq,
                            window,
                            ev: ProgramEv::Motion { local },
                            time: pen.time,
                        });
                    }
                }
                TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                } => {
                    let local = self.node_local_at(o, pos, item, state.slot);
                    let sample = PenSample { pos: local, ..pen };
                    if state.samples {
                        match self
                            .seat
                            .samples
                            .iter_mut()
                            .find(|(i, n, _)| *i == item && *n == node)
                        {
                            Some((_, _, v)) => v.push(sample),
                            None => self.seat.samples.push((item, node, vec![sample])),
                        }
                    } else {
                        self.input_seq += 1;
                        let seq = self.input_seq;
                        self.links.ui_tx.send(UiEvent::Pointer {
                            seq,
                            source,
                            item,
                            node,
                            bind_gen,
                            kind: PointerKind::Motion,
                            local,
                            mods: self.seat.mods,
                            pen: Some(sample),
                            time: pen.time,
                        });
                    }
                }
                TouchAt::Canvas { .. } | TouchAt::Pointer | TouchAt::Nothing => {}
            }
        }
        if proximity == Some(false) {
            self.seat.tools.retain(|(t, _)| *t != tool);
        }
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    /// A tool's tip went down (`down`) or up on `at`: ordered like a button.
    #[allow(clippy::too_many_arguments, reason = "the parts of one tool press")]
    fn tool_button(
        &mut self,
        o: usize,
        pos: [f64; 2],
        at: TouchAt,
        slot: u32,
        source: PointerSource,
        down: bool,
        pen: PenSample,
    ) {
        let (target, node, bind_gen, local, window_local, sample) = match at {
            TouchAt::Window(window) => {
                let local = self.window_local_at(o, pos, window).unwrap_or([0.0, 0.0]);
                (Target::Program(window), NodeRef(0), 0, local, local, None)
            }
            TouchAt::Native {
                item,
                node,
                bind_gen,
                ..
            } => {
                let local = self.node_local_at(o, pos, item, slot);
                let window_local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                (
                    Target::Native(item),
                    node,
                    bind_gen,
                    local,
                    window_local,
                    Some(PenSample { pos: local, ..pen }),
                )
            }
            TouchAt::Canvas { .. } | TouchAt::Pointer | TouchAt::Nothing => return,
        };
        if down && !matches!(at, TouchAt::Native { focus_on_down: false, .. }) {
            self.set_focus(target, false);
        }
        self.input_seq += 1;
        let routed = if down {
            RoutedEv::Press {
                source,
                button: button::LEFT,
                node,
                bind_gen,
                local,
                window_local,
                pen: sample,
            }
        } else {
            RoutedEv::Release {
                source,
                button: button::LEFT,
                node,
                bind_gen,
                local,
                window_local,
                pen: sample,
            }
        };
        let ev = Ordered {
            seq: self.input_seq,
            time: pen.time,
            at: Some(target),
            ev: routed,
        };
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat.router.route(ev, now_ns(), &mut out);
        self.seat.deliveries = out;
    }

    /// Device point `pos` in the space of inner node `slot` of `item` (0: the item's own space).
    fn node_local_at(&self, o: usize, pos: [f64; 2], item: ItemId, slot: u32) -> [f32; 2] {
        use crate::scene::nodes::{apply, invert};
        let p = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
        if slot == 0 {
            return p;
        }
        self.nodes
            .composed(slot)
            .and_then(|xf| invert(&xf))
            .map_or(p, |inv| apply(&inv, p))
    }

    /// P-7: switches to virtual terminal `vt` (the session scope's binding).
    pub fn switch_session(&mut self, vt: u32) {
        self.host.switch_session(vt);
    }

    /// P-8: the host's keyboard LEDs follow the xkb lock state.
    pub(crate) fn update_leds(&mut self) {
        let leds = self.seat.keyboard.leds();
        if leds != self.seat.leds {
            self.seat.leds = leds;
            self.host.set_leds(leds[0], leds[1], leds[2]);
        }
    }

    /// P-10: whether the built-in panel's lid is closed, as the host last said.
    pub fn lid_closed(&self) -> bool {
        self.seat.lid_closed
    }

    /// Whether the session is active (P-3).
    pub fn session_active(&self) -> bool {
        !self.seat.session_inactive
    }

    /// The image the cursor plane shows for `shape` (`None`: the host's own arrow). The Program
    /// loads them from the cursor theme; the Stage reads no files (I1).
    pub fn set_cursor_image(&mut self, shape: CursorShape, image: Option<CursorImage>) {
        match image {
            Some(i) => {
                self.seat.cursor_images.insert(shape, i);
            }
            None => {
                self.seat.cursor_images.remove(&shape);
            }
        }
        if let Some(s) = self.seat.cursor_sent.get_mut(self.seat.output) {
            s.shape = None;
        }
    }

    /// What output `o`'s cursor should show now: the hotspot where the Stage's pointer is (after
    /// grabs, locks and confinement), with the program's own image or the image of the shape
    /// under it; hidden on the other outputs and while the session is inactive.
    fn cursor_wanted(&self, o: usize) -> CursorSent {
        if let Some((_, output, point)) = self.seat.hand_cursor
            && !self.seat.session_inactive && o < self.outputs.len() && output == o {
            let shape = if self.seat.hand_owner.is_some() { CursorShape::Grabbing }
                else { CursorShape::Default };
            let shape = [shape, CursorShape::Default].into_iter()
                .find(|s| self.seat.cursor_images.contains_key(s));
            return CursorSent { pos: Some(point), shape, image: None };
        }
        if o != self.seat.output || self.seat.session_inactive || o >= self.outputs.len() {
            return CursorSent::default();
        }
        let pos = Some([self.seat.pos[0] as f32, self.seat.pos[1] as f32]);
        if let Some(image) = self.pointer_image() {
            return CursorSent {
                pos,
                shape: None,
                image: Some(image),
            };
        }
        let Some(want) = self.pointer_shape() else {
            return CursorSent::default();
        };
        let shape = if self.seat.cursor_images.contains_key(&want) {
            Some(want)
        } else if self.seat.cursor_images.contains_key(&CursorShape::Default) {
            Some(CursorShape::Default)
        } else {
            None
        };
        CursorSent {
            pos,
            shape,
            image: None,
        }
    }

    /// The program cursor image the pointer shows now (DR-47): while a program window has the
    /// pointer and its program's cursor is a surface of its own with an image (DR-46), that
    /// surface and the image's serial. O(1): two map lookups.
    fn pointer_image(&self) -> Option<(u64, u64)> {
        let w = self.pointer_program()?;
        let ProgramCursor::Surface(surface) = *self.seat.program_cursors.get(&w)? else {
            return None;
        };
        self.surfaces
            .program_cursor_image(surface)
            .map(|(serial, _)| (surface, serial))
    }

    /// The shape the pointer shows now (DS-40): while a program window has the pointer, what its
    /// program asked for (`None`: hidden; the default arrow when it asked for nothing yet, or for a
    /// surface of its own that has no image — none committed yet, a dmabuf, larger than 256 px:
    /// with one it shows that, `pointer_image`); elsewhere the cursor of what lies under it.
    fn pointer_shape(&self) -> Option<CursorShape> {
        match self.pointer_program() {
            Some(w) => match self.seat.program_cursors.get(&w) {
                Some(ProgramCursor::Hidden) => None,
                Some(ProgramCursor::Shape(s)) => Some(*s),
                Some(ProgramCursor::Surface(_)) | None => Some(CursorShape::Default),
            },
            None => Some(self.seat.cursor),
        }
    }

    /// Tells a host that shows its parent compositor's cursor (the nested host) what the pointer
    /// shows, on the output it is on, when that changed (DS-40): one comparison a turn. A
    /// program's own image goes to a host without a cursor plane through `set_cursor_image`, again
    /// at each new image (DR-47); a host with one takes it with its commits
    /// (`take_cursor_update`).
    fn sync_host_cursor(&mut self) {
        let o = self.seat.output;
        let want = (o, self.pointer_shape(), self.pointer_image());
        if self.seat.host_cursor == Some(want) {
            return;
        }
        let had_image = self
            .seat
            .host_cursor
            .is_some_and(|h| h.0 == o && h.2.is_some());
        self.seat.host_cursor = Some(want);
        if !self.host.has_cursor_plane(o) {
            if let Some((surface, _)) = want.2
                && let Some((_, image)) = self.surfaces.program_cursor_image(surface)
            {
                self.host.set_cursor_image(o, Some(image));
                return;
            }
            if had_image {
                self.host.set_cursor_image(o, None);
            }
        }
        self.host.set_cursor_shape(o, want.1);
    }

    /// Whether output `o`'s cursor plane must be told something: a cursor-only commit is due
    /// when nothing else on the output changed.
    pub fn cursor_pending(&self, o: usize) -> bool {
        self.cursor_wanted(o) != self.seat.cursor_sent.get(o).copied().unwrap_or_default()
    }

    /// The cursor change for output `o`'s next commit (a frame's `present`, or
    /// `Host::present_cursor`), counted as given: a new image with the position when the shape
    /// or the program's own image changed (DR-47), else a move, a hide, or nothing.
    pub fn take_cursor_update(&mut self, o: usize) -> CursorUpdate {
        let want = self.cursor_wanted(o);
        if self.seat.cursor_sent.len() <= o {
            self.seat.cursor_sent.resize(o + 1, CursorSent::default());
        }
        let sent = self.seat.cursor_sent[o];
        if want == sent {
            return CursorUpdate::Unchanged;
        }
        self.seat.cursor_sent[o] = want;
        let Some([x, y]) = want.pos else {
            return CursorUpdate::Hide;
        };
        if let Some((surface, _)) = want.image {
            return match self.surfaces.program_cursor_image(surface) {
                Some((_, i)) if want.image != sent.image || sent.pos.is_none() => {
                    CursorUpdate::Image {
                        width: i.width,
                        height: i.height,
                        hotspot: i.hotspot,
                        argb: i.argb.clone(),
                        x,
                        y,
                    }
                }
                _ => CursorUpdate::Move { x, y },
            };
        }
        match want.shape.and_then(|s| self.seat.cursor_images.get(&s)) {
            Some(i) if want.shape != sent.shape || sent.pos.is_none() => CursorUpdate::Image {
                width: i.width,
                height: i.height,
                hotspot: i.hotspot,
                argb: i.argb.clone(),
                x,
                y,
            },
            _ => CursorUpdate::Move { x, y },
        }
    }
}

impl<H: Host> Stage<H> {
    /// The outputs (bits) with a view of `workspace`.
    fn outputs_showing(&self, workspace: u8) -> u32 {
        let Some(w) = self.shell.workspaces.get(workspace as usize) else {
            return 0;
        };
        w.shown_by.iter().fold(0, |m, &v| {
            m | 1u32
                .checked_shl(u32::from(self.shell.views[v as usize].output))
                .unwrap_or(0)
        })
    }

    pub(crate) fn hold(&mut self, outputs: u32, key: HeldKey, old: HeldOld) {
        let serial = self.serial;
        for o in 0..self.outputs.len().min(32) {
            if outputs & (1 << o) == 0 {
                continue;
            }
            if self.seat.held.len() <= o {
                self.seat.held.resize_with(o + 1, HeldBack::default);
            }
            self.seat.held[o].record(serial, key, old);
        }
    }

    /// Before the Stage moves or resizes placement `row`: what the screens show is kept until a
    /// frame with the change flips there. A placement the pointer drags is exempt.
    pub(crate) fn hold_back_row(&mut self, row: Row) {
        if matches!(self.seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
        {
            return;
        }
        let Some(&ws) = self.shell.placements.workspace.get(row as usize) else {
            return;
        };
        let outputs = self.outputs_showing(ws);
        if outputs == 0 {
            return;
        }
        let pl = &self.shell.placements;
        let old = HeldOld::Row {
            pose: pl.resolved[row as usize],
            half: pl.half_ext[row as usize],
        };
        self.hold(outputs, HeldKey::Row(row), old);
    }

    /// Before a scroll offset of `item`'s scroller `slot` changes.
    pub(crate) fn hold_back_scroll(&mut self, item: ItemId, slot: u32) {
        let (Some(s), Some(row)) = (self.nodes.scroller(slot), self.item_row(item)) else {
            return;
        };
        let outputs = self.outputs_showing(self.shell.placements.workspace[row as usize]);
        if outputs != 0 {
            self.hold(outputs, HeldKey::Scroll(slot), HeldOld::Scroll(s.offset));
        }
    }

    /// Before Content's transaction moves scroll offsets of `item` (anchoring, sticking to the
    /// end, bringing a row into view): the patches name the scrollers.
    pub(crate) fn hold_back_scrolls(&mut self, item: ItemId, props: &[lince_wire::PropPatch]) {
        use lince_wire::PropPatch as P;
        for p in props {
            if let P::Scroll { slot, .. }
            | P::ScrollAdjust { slot, .. }
            | P::ScrollStickEnd { slot, .. }
            | P::ScrollTo { slot, .. } = *p
            {
                self.hold_back_scroll(item, slot);
            }
        }
    }

    /// Before a view's camera changes, unless the pointer is panning it. The elements pinned to
    /// the windows it shows follow it (DS-74).
    pub(crate) fn hold_back_camera(&mut self, view: u32) {
        let Some(v) = self.shell.views.get(view as usize) else {
            return;
        };
        let ws = v.workspace;
        self.window_pins_moved_in(ws);
        if matches!(self.seat.grab, Grab::Pan { view: v, .. } if v == view) {
            return;
        }
        let Some(v) = self.shell.views.get(view as usize) else {
            return;
        };
        let (output, camera) = (u32::from(v.output), v.camera);
        self.hold(
            1u32.checked_shl(output).unwrap_or(0),
            HeldKey::Camera(view),
            HeldOld::Camera(camera),
        );
    }

    /// Frame `serial` flipped on output `o`: what was applied before it was composed is shown.
    pub(crate) fn held_back_flipped(&mut self, o: usize, serial: u64) {
        if let Some(h) = self.seat.held.get_mut(o) {
            h.flipped(serial);
        }
    }

    /// An item-space point, corrected so that mapping it into node `space` with the current
    /// offsets lands where the held-back offsets of the scrollers above `space` put it on screen:
    /// for each such scroller, outermost first, the point moves by `old − now` in its parent's
    /// space.
    fn displayed_point(&self, space: u32, p: [f32; 2], held: &HeldBack) -> [f32; 2] {
        use crate::scene::nodes::{apply, invert};
        let mut chain = [0u32; 32];
        let (mut n, mut s) = (0, space);
        while s != 0 && n < chain.len() {
            chain[n] = s;
            n += 1;
            s = self.nodes.parent_of(s).unwrap_or(0);
        }
        let mut p = p;
        for &s in chain[..n].iter().rev() {
            let (Some(sc), Some(HeldOld::Scroll(old))) =
                (self.nodes.scroller(s), held.get(HeldKey::Scroll(s)))
            else {
                continue;
            };
            let parent = self.nodes.parent_of(s).unwrap_or(0);
            let to_parent = if parent == 0 {
                None
            } else {
                self.nodes.composed(parent)
            };
            let q = match to_parent.and_then(|xf| invert(&xf)) {
                Some(inv) => apply(&inv, p),
                None => p,
            };
            let q = [q[0] + old[0] - sc.offset[0], q[1] + old[1] - sc.offset[1]];
            p = to_parent.map_or(q, |xf| apply(&xf, q));
        }
        p
    }
}

/// A figure's scaling `f` (per axis of the view it is resized in) in the axes of a view turned
/// `theta` radians more (DS-71): `R(θ) · diag(f) · R(−θ)`. Views that turn alike give `diag(f)`;
/// a box takes the bounding extent of what the scaling makes of it.
pub(crate) fn figure_scaling(f: [f64; 2], theta: f64) -> [[f64; 2]; 2] {
    let (s, c) = theta.sin_cos();
    [
        [c * c * f[0] + s * s * f[1], c * s * (f[1] - f[0])],
        [c * s * (f[1] - f[0]), s * s * f[0] + c * c * f[1]],
    ]
}

/// Device point `pos` in the world of `view` seen through `camera`.
fn view_point_with(
    view: &crate::shell::view::View,
    camera: &crate::shell::view::FlatCamera,
    pos: [f64; 2],
) -> [f64; 2] {
    let t = view.target;
    let ppu = camera.zoom * view.px_per_logical as f64;
    let (cx, cy) = (
        t.x0 as f64 + t.width() as f64 * 0.5,
        t.y0 as f64 + t.height() as f64 * 0.5,
    );
    let (u, w) = ((pos[0] - cx) / ppu, (pos[1] - cy) / ppu);
    let (s, c) = (camera.rot as f64).sin_cos();
    [
        camera.centre[0] + c * u - s * w,
        camera.centre[1] + s * u + c * w,
    ]
}

/// A world point in the item space of a box of half extents `half` at `pose`.
fn item_point(
    pose: &crate::shell::placements::Pose,
    half: [f32; 3],
    world: [f64; 2],
) -> Option<[f32; 2]> {
    let (origin, m0, m1) = crate::shell::placements::frame_of(pose, half);
    let (a, b, c, d) = (m0[0] as f64, m0[1] as f64, m1[0] as f64, m1[1] as f64);
    let det = a * d - c * b;
    if det.abs() < 1e-12 {
        return None;
    }
    let (dx, dy) = (world[0] - origin[0], world[1] - origin[1]);
    Some([
        ((d * dx - c * dy) / det) as f32,
        ((a * dy - b * dx) / det) as f32,
    ])
}

impl<H: Host> Stage<H> {
    /// The value track of control `node` of `item` in the map its output shows, with the
    /// region's rectangle.
    fn value_track(
        &self,
        item: ItemId,
        node: NodeRef,
    ) -> Option<(lince_wire::ValueTrack, [f32; 4])> {
        let o = self.seat.output;
        let flipped = self.outputs.get(o)?.flipped_turn;
        let map = self.items.get(item as usize)?.hits.for_flipped(flipped)?;
        let track = *map.value_of(node)?;
        let r = map
            .regions()
            .iter()
            .find(|r| r.target == node && r.flags & hit_flags::VALUE != 0)?;
        Some((track, r.rect))
    }

    /// Puts a value control's thumb at fraction `f`: its local translation, written by the Stage.
    fn move_thumb(&mut self, item: ItemId, track: &lince_wire::ValueTrack, f: [f32; 2]) {
        use crate::scene::nodes::{compose, invert};
        if track.thumb == 0 {
            return;
        }
        let Some(own) = self.nodes.composed(track.thumb) else {
            return;
        };
        let parent = self.nodes.parent_of(track.thumb).unwrap_or(0);
        let local = if parent == 0 {
            Some(own)
        } else {
            self.nodes
                .composed(parent)
                .and_then(|p| invert(&p))
                .map(|inv| compose(&inv, &own))
        };
        let Some(local) = local else {
            return;
        };
        let t = track.thumb_at(f, [local[4], local[5]]);
        let xf = [local[0], local[1], local[2], local[3], t[0], t[1]];
        let crate::stage::Stage { nodes, tables, .. } = self;
        let mut write = |s: u32, v: crate::scene::types::InnerGpu| tables.inners.write(s, v);
        nodes.set_local(track.thumb, xf, &mut write);
        if let Some(row) = self.item_row(item) {
            let h = self.shell.placements.half_ext[row as usize];
            self.damage_row(
                row,
                &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
            );
        }
    }

    /// Sends the newest fraction of a value drag (once per turn).
    pub(crate) fn flush_value_move(&mut self) {
        if let Some((item, node, bind_gen, fraction)) = self.seat.value_move.take() {
            self.links.ui_tx.send(UiEvent::Value {
                item,
                node,
                bind_gen,
                fraction,
                phase: lince_wire::ValuePhase::Move,
            });
        }
    }

    #[cfg(feature = "measure")]
    fn trace(&mut self, t: InputTrace) {
        if self.seat.traces.len() >= TRACES {
            self.seat.traces.pop_front();
        }
        self.seat.traces.push_back(t);
    }

    /// Every traced input, oldest first, with where its time went once a frame that shows it has
    /// flipped (`input::latency`).
    #[cfg(feature = "measure")]
    pub fn input_latency(&self) -> Traced {
        let recs: Vec<Vec<crate::measure::FrameRec>> = self
            .outputs
            .iter()
            .map(|o| o.recs.iter().copied().collect())
            .collect();
        self.seat
            .traces
            .iter()
            .map(|t| (*t, recs.get(t.output as usize).and_then(|r| t.split(r))))
            .collect()
    }
}

/// Hit maps of an item: the field of `ItemContent`.
pub type Hits = ItemHits;

/// Whether device point `pos` lies in the view's rectangle.
fn view_contains(view: &crate::shell::view::View, pos: [f64; 2]) -> bool {
    let t = view.target;
    pos[0] >= t.x0 as f64 && pos[1] >= t.y0 as f64 && pos[0] < t.x1 as f64 && pos[1] < t.y1 as f64
}

/// Logical px of one wheel line in a native scroller (`05d` §9).
pub const LINE_PX: f32 = 24.0;

/// Units a swipe travels on one axis, one and a half times the other, before its direction is
/// decided (`05d` §10).
const SWIPE_DECIDE: f32 = 12.0;

/// Fingers that rested this long before moving on, or before lifting, have no speed (s).
const SWIPE_PAUSE_S: f32 = 0.1;

/// The regions a touch point presses (C12.4): controls. On anything else of a canvas — a body, a
/// drag handle, the background — fingers move the camera (DS-53).
const TOUCH_CONTROL: u32 = hit_flags::CLICK
    | hit_flags::TEXT
    | hit_flags::FOCUSABLE
    | hit_flags::VALUE
    | hit_flags::WANTS_SAMPLES
    | hit_flags::PICK;

/// Popup actions may belong to the current text field. Keep the displayed
/// binding's focus choice through the press, with real editors taking priority.
fn native_press_focus(click: bool, flags: u32) -> bool {
    flags & (hit_flags::TEXT | hit_flags::FOCUSABLE) != 0
        || (click && flags & hit_flags::KEEP_FOCUS == 0)
}

/// How often, at most, Content hears the sizes of the companions a resize scales (DS-51): a frame
/// period at 60 Hz.
const CONFIGURE_EVERY_NS: Ns = 16_666_667;

/// How far a frame scrolls a native scroller, per axis: wheels in lines of 24 px, `Shift`
/// turning a vertical wheel horizontal; fingers and continuous sources by their delta, as the
/// device reported it.
pub fn native_scroll(frame: &AxisFrame, shift: bool) -> [f32; 2] {
    if !frame.is_wheel() {
        return frame.delta;
    }
    let s = frame.step_equiv();
    let d = [s[0] * LINE_PX, s[1] * LINE_PX];
    if shift && d[1] != 0.0 { [d[1], 0.0] } else { d }
}

#[cfg(test)]
mod tests {
    use super::figure_scaling;

    #[test]
    fn pressing_a_completion_keeps_its_query_even_under_click_to_focus() {
        use super::native_press_focus;
        use lince_wire::hit_flags::{CLICK, FOCUSABLE, KEEP_FOCUS, TEXT};

        for click in [false, true] {
            assert!(!native_press_focus(click, CLICK | KEEP_FOCUS));
            assert_eq!(native_press_focus(click, CLICK), click);
            assert_eq!(native_press_focus(click, 0), click);
            assert!(native_press_focus(click, CLICK | FOCUSABLE));
            assert!(native_press_focus(click, TEXT));
        }
    }

    /// Ailuros 16, "Cancel a drag on … loss of focus": a move a hand holds goes back to where it
    /// started when the session loses the focus, instead of ending (and being saved) where it is.
    #[test]
    fn going_inactive_cancels_a_hand_drag_back_to_its_start() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, (ended, owner, pos)) =
            spawn_null(NullStageConfig::default(), ends, |s| {
                let ws = s.add_workspace();
                let view = s.add_view(0, ws);
                let item = s
                    .add_item(
                        ws,
                        Pose::flat(10.0, 20.0),
                        [100.0, 50.0, 0.0],
                        0,
                        Authority::Authored,
                    )
                    .unwrap();
                let row = s.item_row(item).unwrap();
                s.seat.grab = super::Grab::Move {
                    row,
                    view,
                    offset: [0.0, 0.0],
                    start: [10.0, 20.0],
                };
                s.seat.hand_owner = Some(item);
                s.move_row(row, 60.0, 70.0);
                s.host_session(false);
                let p = s.shell.placements.resolved[row as usize].pos;
                (
                    matches!(s.seat.grab, super::Grab::None),
                    s.seat.hand_owner,
                    [p[0], p[1]],
                )
            })
            .unwrap();
        stage.stop().unwrap();
        assert!(ended, "the grab ended");
        assert_eq!(owner, None, "no hand holds anything");
        assert_eq!(pos, [10.0, 20.0], "the item went back to where the hand took it");
    }

    #[test]
    fn keyboard_focus_loss_rejects_a_projected_release_and_clears_the_hand_cursor() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        use super::HandMotion::*;
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, results) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0,ws);
            let item=s.add_item(ws,Pose::flat(0.,0.),[10.,10.,0.],0,Authority::Authored).unwrap();
            let p=[0.5,0.45];
            s.hand_motion(item,0,Hover(p));
            let visible=s.hand_pointing(item);
            let begin=s.projected_hand(item, Begin(p));
            let accepted=begin.load(super::Ordering::Acquire);
            let queued = s.projected_hand(item, End(p));
            s.projected_hand(item, Hover(p));
            assert!(queued.load(super::Ordering::Acquire));
            s.host_keyboard_left(1);
            assert!(!queued.load(super::Ordering::Acquire));
            let release=s.projected_hand(item, End(p));
            (visible,accepted,s.hand_pointing(item),begin.load(super::Ordering::Acquire),release.load(super::Ordering::Acquire))
        }).unwrap();
        stage.stop().unwrap();
        assert_eq!(results,(true,true,false,false,false));
    }

    #[test]
    fn panel_scroll_damages_its_translated_viewport() {
        use crate::geom::IRect;
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::scene::{nodes::IDENTITY, types::NONE};
        use crate::shell::placements::{Authority, Pose};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, rects) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_overlay_view(0, ws);
            let item = s
                .add_item(
                    ws,
                    Pose::flat(400.0, 240.0),
                    [400.0, 240.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let row = s.item_row(item).unwrap();
            let mut parent = IDENTITY;
            parent[4..].copy_from_slice(&[16.0, 55.0]);
            let mut write = |_, _| {};
            s.nodes
                .add(300, item, row, NONE, parent, 0, 1.0, &mut write);
            s.nodes
                .add(301, item, row, 300, IDENTITY, 0, 1.0, &mut write);
            s.nodes
                .set_scroller(301, [4.0, 3.0, 380.0, 280.0], [380.0, 900.0], &mut write);
            s.outputs[0].damage.current.clear();
            s.damage_panel_scroll(row, view, 301);
            s.outputs[0].damage.current.rects().to_vec()
        })
        .unwrap();
        stage.stop().unwrap();
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].rect, IRect::new(18, 56, 402, 340));
    }

    fn close(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < 1e-12)
    }

    #[test]
    fn a_figures_scaling_turns_with_the_views_difference() {
        assert!(
            close(figure_scaling([2.0, 0.5], 0.0), [[2.0, 0.0], [0.0, 0.5]]),
            "views that turn alike"
        );
        assert!(
            close(
                figure_scaling([2.0, 0.5], std::f64::consts::FRAC_PI_2),
                [[0.5, 0.0], [0.0, 2.0]]
            ),
            "a quarter turn swaps the axes"
        );
        assert!(
            close(
                figure_scaling([2.0, 1.0], std::f64::consts::FRAC_PI_4),
                [[1.5, -0.5], [-0.5, 1.5]]
            ),
            "45°"
        );
    }
}
