//! Plain public types: identities, geometry, configuration and call parameters.
//!
//! Nothing here names a Smithay or Wayland type, so the Stage, the Program and tests can hold
//! and compare these values without depending on the protocol library.

use std::fmt;

/// A connected client (one Wayland connection).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId(pub u64);

/// A `wl_surface`. Every role (window, popup, bar, lock surface, cursor, drag icon) is named by
/// the surface that carries it, so the Stage keeps one key per program surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(pub u64);

/// An output announced to clients (`wl_output` and `xdg_output`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub u64);

/// A client buffer (`wl_buffer`). Stable for the buffer's life: the Stage keys its import cache on
/// it and gives it back through [`crate::Compositor::release_buffer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BufferId(pub u64);

/// Per-surface counter of content updates that became current, starting at 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct CommitSerial(pub u64);

/// A capture session: an `ext-image-copy-capture` session, or one `wlr-screencopy` frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CaptureSessionId(pub u64);

/// One frame a capture client asked to have filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CaptureFrameId(pub u64);

/// A graphics tablet announced to programs (`zwp_tablet_v2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabletId(pub u64);

/// A tablet tool (pen, eraser, …) announced to programs (`zwp_tablet_tool_v2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabletToolId(pub u64);

/// The serial of a configure event sent to a client (xdg, layer or lock surface).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConfigureSerial(pub u32);

macro_rules! raw_id {
    ($($t:ty),*) => {$(
        impl From<$t> for u64 {
            fn from(id: $t) -> u64 {
                id.0
            }
        }
        impl From<u64> for $t {
            fn from(raw: u64) -> Self {
                Self(raw)
            }
        }
    )*};
}
raw_id!(
    ClientId,
    SurfaceId,
    OutputId,
    BufferId,
    CommitSerial,
    CaptureSessionId,
    CaptureFrameId,
    TabletId,
    TabletToolId
);

macro_rules! display_id {
    ($($t:ty => $p:literal),*) => {$(
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($p, "{}"), self.0)
            }
        }
    )*};
}
display_id!(ClientId => "c", SurfaceId => "s", OutputId => "o", BufferId => "b");

/// An integer rectangle. Which space it is in is stated where it is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.x) + f64::from(self.w)
            && y < f64::from(self.y) + f64::from(self.h)
    }

    /// The intersection, or `None` when it is empty.
    pub fn intersection(&self, other: &Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.w).max(other.x + other.w);
        let y1 = (self.y + self.h).max(other.y + other.h);
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// A rectangle with fractional coordinates (viewport source rectangles).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// How a client's buffer content is rotated or mirrored relative to the surface
/// (`wl_output.transform` values).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Transform {
    #[default]
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    /// True when width and height trade places.
    pub const fn swaps_axes(self) -> bool {
        matches!(
            self,
            Transform::Rotate90
                | Transform::Rotate270
                | Transform::Flipped90
                | Transform::Flipped270
        )
    }
}

/// One step of a region, in the order the client gave them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionOp {
    Add(Rect),
    Subtract(Rect),
}

/// `r` without `s`, as up to four rectangles: the bands above and below `s`, then its sides.
fn subtract_rect(r: Rect, s: Rect, out: &mut Vec<Rect>) {
    let Some(i) = r.intersection(&s) else {
        out.push(r);
        return;
    };
    if i.y > r.y {
        out.push(Rect::new(r.x, r.y, r.w, i.y - r.y));
    }
    if i.y + i.h < r.y + r.h {
        out.push(Rect::new(r.x, i.y + i.h, r.w, r.y + r.h - i.y - i.h));
    }
    if i.x > r.x {
        out.push(Rect::new(r.x, i.y, i.x - r.x, i.h));
    }
    if i.x + i.w < r.x + r.w {
        out.push(Rect::new(i.x + i.w, i.y, r.x + r.w - i.x - i.w, i.h));
    }
}

/// A `wl_region`: rectangles added and subtracted in order, surface-local logical units.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Region {
    pub ops: Vec<RegionOp>,
}

impl Region {
    /// The region as rectangles whose union is exactly it — each addition, minus the
    /// subtractions after it — for an occlusion test that takes a rectangle list. Past
    /// [`Region::MAX_RECTS`] pieces the smallest are dropped: the result may cover less than the
    /// region, never more, which is what may safely be treated as opaque.
    pub fn rects(&self) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for op in &self.ops {
            match op {
                RegionOp::Add(r) if !r.is_empty() => out.push(*r),
                RegionOp::Subtract(s) => {
                    let mut next = Vec::with_capacity(out.len() + 3);
                    for r in out.drain(..) {
                        subtract_rect(r, *s, &mut next);
                    }
                    out = next;
                }
                RegionOp::Add(_) => {}
            }
        }
        if out.len() > Self::MAX_RECTS {
            out.sort_by_key(|r| std::cmp::Reverse(i64::from(r.w) * i64::from(r.h)));
            out.truncate(Self::MAX_RECTS);
        }
        out
    }

    /// The most rectangles [`Region::rects`] returns.
    pub const MAX_RECTS: usize = 32;

    /// Whether a point lies inside: the last operation that covers the point decides.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let mut inside = false;
        for op in &self.ops {
            match op {
                RegionOp::Add(r) if r.contains(x, y) => inside = true,
                RegionOp::Subtract(r) if r.contains(x, y) => inside = false,
                _ => {}
            }
        }
        inside
    }

    /// The bounding box of everything added.
    pub fn bounds(&self) -> Rect {
        self.ops.iter().fold(Rect::default(), |acc, op| match op {
            RegionOp::Add(r) => acc.union(r),
            RegionOp::Subtract(_) => acc,
        })
    }
}

/// Changed pixels of one content update.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Damage {
    /// Nothing changed.
    #[default]
    None,
    /// Everything may have changed (new size, no history, or more than [`Damage::MAX_RECTS`]).
    Full,
    /// At most [`Damage::MAX_RECTS`] rectangles, clipped to the surface or buffer.
    Rects(Vec<Rect>),
}

impl Damage {
    /// Above this many rectangles a damage becomes [`Damage::Full`] (`02d` §9.2).
    pub const MAX_RECTS: usize = 16;

    pub fn is_none(&self) -> bool {
        matches!(self, Damage::None)
    }

    /// The bounding box, given the full extent for [`Damage::Full`].
    pub fn bounds(&self, full: Rect) -> Rect {
        match self {
            Damage::None => Rect::default(),
            Damage::Full => full,
            Damage::Rects(r) => r.iter().fold(Rect::default(), |acc, r| acc.union(r)),
        }
    }
}

/// Edges of a window, for resizing and tiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Edges {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

/// Which device started a request that must answer an input event (move, resize, popup grab).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputSource {
    Pointer,
    Touch,
    Keyboard,
}

/// Window decoration mode (`xdg-decoration`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecorationMode {
    /// The program draws its own title bar and borders.
    ClientSide,
    /// Lince draws them.
    ServerSide,
}

/// Which decoration mode to answer programs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum DecorationPolicy {
    /// Always client-side: the program draws its frame (the default; Lince draws shadows only).
    #[default]
    ClientSide,
    /// Always server-side.
    ServerSide,
    /// Whatever the program asks for; client-side when it asks for nothing.
    FollowClient,
}

/// The states of a toplevel told to its program in a configure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct ToplevelStates {
    pub maximized: bool,
    pub fullscreen: bool,
    pub resizing: bool,
    pub activated: bool,
    pub tiled: Edges,
    pub suspended: bool,
}

/// Everything a toplevel configure carries.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ToplevelConfigure {
    /// Size of the window geometry in logical units; `None` lets the program choose.
    pub size: Option<[i32; 2]>,
    /// The largest useful size (for example the usable area of the output).
    pub bounds: Option<[i32; 2]>,
    pub states: ToplevelStates,
    /// Overrides the decoration policy for this window when set.
    pub decoration: Option<DecorationMode>,
    /// The output a fullscreen window covers.
    pub fullscreen_output: Option<OutputId>,
}

/// The role of a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Toplevel,
    Popup,
    Subsurface,
    Layer,
    Lock,
    Cursor,
    DragIcon,
    InputMethodPopup,
}

/// Layer of a layer-shell surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    Background,
    Bottom,
    Top,
    Overlay,
}

/// Keyboard behaviour asked for by a layer-shell surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyboardInteractivity {
    None,
    Exclusive,
    OnDemand,
}

/// The positioner of a popup, as the client set it (for information; the placement is computed
/// by the compositor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Positioner {
    pub size: [i32; 2],
    pub anchor_rect: Rect,
    /// `xdg_positioner.anchor` value.
    pub anchor: u32,
    /// `xdg_positioner.gravity` value.
    pub gravity: u32,
    /// `xdg_positioner.constraint_adjustment` bits.
    pub constraint_adjustment: u32,
    pub offset: [i32; 2],
    pub reactive: bool,
}

/// Image the pointer should show, as the focused program asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CursorImage {
    Hidden,
    /// A named shape (CSS cursor names: "default", "text", "ew-resize", …).
    Named(&'static str),
    /// A cursor surface; its hotspot arrives with its commits.
    Surface(SurfaceId),
}

/// The two selections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionKind {
    Clipboard,
    Primary,
}

/// A pointer constraint of a surface.
#[derive(Clone, Debug, PartialEq)]
pub enum PointerConstraintKind {
    /// The pointer stays where it is; only relative motion is delivered. The hint is where the
    /// program would like the cursor shown when the lock ends (surface-local).
    Lock { cursor_hint: Option<[f64; 2]> },
    /// The pointer stays inside the region (surface-local); `None` means the whole surface.
    Confine { region: Option<Region> },
}

/// Modifier state after a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
    pub iso_level3_shift: bool,
    pub iso_level5_shift: bool,
    /// Index of the active layout.
    pub layout: u32,
}

/// A key, as interpreted by the keymap. Returned by [`crate::Compositor::key`]; hand it to
/// [`crate::Compositor::forward_key`] when the key goes to a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Linux evdev key code.
    pub code: u32,
    pub pressed: bool,
    /// Keysym with modifiers applied.
    pub keysym: u32,
    /// Keysym without modifiers (first level of the active layout).
    pub raw_keysym: u32,
    /// The text the key produces, if any.
    pub utf8: Option<String>,
    pub mods: Mods,
    pub(crate) mods_changed: bool,
}

/// Source of a scroll.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AxisSource {
    #[default]
    Wheel,
    Finger,
    Continuous,
    WheelTilt,
}

/// One axis of a scroll.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct AxisValue {
    /// Distance in surface-local logical units.
    pub value: f64,
    /// High-resolution wheel steps (120 per notch), when the device reports them.
    pub v120: Option<i32>,
    /// The scroll on this axis stopped (fingers lifted).
    pub stop: bool,
    /// Natural scrolling is on: the content follows the fingers.
    pub inverted: bool,
}

/// A scroll event (`wl_pointer.axis` frame).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct AxisEvent {
    pub source: AxisSource,
    pub vertical: Option<AxisValue>,
    pub horizontal: Option<AxisValue>,
}

/// A touchpad gesture for the program under the pointer (`zwp_pointer_gestures_v1`). Swipes of
/// three or four fingers that the Stage keeps for itself (`05d` §10) are never sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    SwipeBegin {
        fingers: u32,
    },
    SwipeUpdate {
        dx: f64,
        dy: f64,
    },
    SwipeEnd {
        cancelled: bool,
    },
    PinchBegin {
        fingers: u32,
    },
    PinchUpdate {
        dx: f64,
        dy: f64,
        scale: f64,
        rotation: f64,
    },
    PinchEnd {
        cancelled: bool,
    },
    HoldBegin {
        fingers: u32,
    },
    HoldEnd {
        cancelled: bool,
    },
}

/// Flags of a presentation (`wp_presentation_feedback.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct PresentFlags {
    pub vsync: bool,
    pub hw_clock: bool,
    pub hw_completion: bool,
    pub zero_copy: bool,
}

impl PresentFlags {
    /// From `wp_presentation_feedback.kind` bits (vsync 1, hw clock 2, hw completion 4, zero copy 8).
    pub const fn from_bits(bits: u32) -> Self {
        Self {
            vsync: bits & 1 != 0,
            hw_clock: bits & 2 != 0,
            hw_completion: bits & 4 != 0,
            zero_copy: bits & 8 != 0,
        }
    }

    pub const fn bits(self) -> u32 {
        (self.vsync as u32)
            | (self.hw_clock as u32) << 1
            | (self.hw_completion as u32) << 2
            | (self.zero_copy as u32) << 3
    }
}

/// When and how content was shown, for [`crate::Compositor::presented`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentInfo {
    /// The output it was shown on.
    pub output: OutputId,
    /// CLOCK_MONOTONIC time of the flip.
    pub time: std::time::Duration,
    /// Refresh period in nanoseconds; 0 when unknown.
    pub refresh_ns: u32,
    /// The output runs with variable refresh; `refresh_ns` is then its shortest period.
    pub variable_refresh: bool,
    /// Vertical blank counter of the output.
    pub seq: u64,
    pub flags: PresentFlags,
}

/// What an output looks like to clients.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputDesc {
    /// Connector name, e.g. "eDP-1".
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub physical_size_mm: [i32; 2],
    /// Current mode in device pixels.
    pub mode: [i32; 2],
    /// Refresh in millihertz.
    pub refresh_mhz: i32,
    /// Scale, 0.5–4 in steps of 1/120 (`01` §1).
    pub scale: f64,
    pub transform: Transform,
    /// Position in the logical output arrangement (told through `xdg_output`).
    pub position: [i32; 2],
}

impl OutputDesc {
    /// Logical size: the mode divided by the scale, rotated by the transform.
    pub fn logical_size(&self) -> [i32; 2] {
        let [w, h] = if self.transform.swaps_axes() {
            [self.mode[1], self.mode[0]]
        } else {
            self.mode
        };
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        [
            (f64::from(w) / s).round() as i32,
            (f64::from(h) / s).round() as i32,
        ]
    }
}

/// What a native text field tells the input method; the Stage plays the text-input side for
/// Content's fields (`02e` §10.2).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TextFieldState {
    /// Text around the caret, with caret and anchor as byte offsets into it. `None` for a secret
    /// field: the input method then receives no surrounding text (R10).
    pub surrounding: Option<(String, u32, u32)>,
    /// The last change came from the input method itself.
    pub changed_by_input_method: bool,
    /// `zwp_text_input_v3` content hint bits and purpose.
    pub hint: u32,
    pub purpose: u32,
    /// The caret rectangle, for placing the input method's candidate popup.
    pub cursor_rect: Option<Rect>,
}

/// One update of the input method for the native field, applied in this order: replace the
/// preedit, delete around the caret, insert the commit text, show the new preedit.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ImeUpdate {
    /// Preedit text with its cursor span (byte offsets); `None` clears the preedit.
    pub preedit: Option<(String, i32, i32)>,
    pub commit: Option<String>,
    /// Bytes to delete before and after the caret.
    pub delete_surrounding: Option<(u32, u32)>,
}

/// Which privileged globals a client may see (`02e` §10.2: helpers by granted capability).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClientCaps {
    /// Bars, backgrounds, launchers, notification daemons (`zwlr_layer_shell_v1`).
    pub layer_shell: bool,
    /// The external locker (`ext_session_lock_manager_v1`).
    pub session_lock: bool,
    /// The input method (`zwp_input_method_manager_v2`).
    pub input_method: bool,
    /// Screenshots and screen sharing (`ext-image-copy-capture-v1`, `wlr-screencopy-unstable-v1`)
    /// and the list of windows allowed for capture (`ext-foreign-toplevel-list-v1`).
    pub capture: bool,
    /// Desktop automation (`lince_park_control_v1`, X-11): what the session's owner granted this
    /// connection. Never part of [`ClientCaps::all`]: a helper gets it by name, one connection at
    /// a time ([`crate::Compositor::insert_client`]).
    pub automation: Automation,
}

impl ClientCaps {
    /// Every shell global; no desktop automation (see [`ClientCaps::automation`]).
    pub const fn all() -> Self {
        Self {
            layer_shell: true,
            session_lock: true,
            input_method: true,
            capture: true,
            automation: Automation::NONE,
        }
    }

    pub const fn none() -> Self {
        Self {
            layer_shell: false,
            session_lock: false,
            input_method: false,
            capture: false,
            automation: Automation::NONE,
        }
    }
}

/// What a helper's connection may do through desktop automation (the product's launch
/// capabilities that the control protocol reads).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Automation(pub u8);

impl Automation {
    pub const NONE: Automation = Automation(0);
    /// Read the desktop's state and subscribe to its changes.
    pub const WINDOW_LIST: Automation = Automation(1);
    /// Commands that act on windows and items.
    pub const WINDOW_CONTROL: Automation = Automation(1 << 1);
    /// Commands that act on outputs.
    pub const OUTPUT_CONTROL: Automation = Automation(1 << 2);
    /// Commands that capture the screen.
    pub const CAPTURE: Automation = Automation(1 << 3);
    /// Invoke commands at all.
    pub const DESKTOP_CONTROL: Automation = Automation(1 << 4);
    /// Commands that start programs.
    pub const LAUNCH: Automation = Automation(1 << 5);

    pub const fn contains(self, other: Automation) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Automation) -> Automation {
        Automation(self.0 | other.0)
    }
}

/// A helper's request the caller has to answer ([`crate::Compositor::automation_reply`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AutomationRequest(pub u64);

/// Who is connected for desktop automation: helpers that may read, helpers that may invoke
/// commands, and requests not yet answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutomationStatus {
    pub readers: u16,
    pub controllers: u16,
    pub pending: u16,
}

/// A graphics tablet as the host reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabletDesc {
    pub name: String,
    /// USB (vendor, product).
    pub usb_id: Option<(u32, u32)>,
    pub syspath: Option<std::path::PathBuf>,
}

/// The physical kind of a tablet tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Pen,
    Eraser,
    Brush,
    Pencil,
    Airbrush,
    Mouse,
    Lens,
    Totem,
}

/// A tablet tool and the axes it has beyond position and tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolDesc {
    pub kind: ToolKind,
    pub hardware_serial: u64,
    pub hardware_id_wacom: u64,
    pub tilt: bool,
    pub pressure: bool,
    pub distance: bool,
    pub rotation: bool,
    pub slider: bool,
    pub wheel: bool,
}

/// Axes of one tool sample: only the ones that changed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolAxes {
    /// 0 to 1.
    pub pressure: Option<f64>,
    /// 0 to 1.
    pub distance: Option<f64>,
    /// Degrees, x and y.
    pub tilt: Option<[f64; 2]>,
    /// Degrees.
    pub rotation: Option<f64>,
    /// -1 to 1.
    pub slider: Option<f64>,
    /// Degrees and clicks.
    pub wheel: Option<(f64, i32)>,
}

/// What a drop does with the data: the dragging program keeps it (copy), deletes it after the
/// drop (move), or the target asks the person (ask).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAction {
    Copy,
    Move,
    Ask,
}

/// A point on a DRM syncobj timeline (`linux-drm-syncobj-v1`): the client's timeline file
/// descriptor and the point's value. The Stage imports the descriptor into its DRM device.
#[derive(Clone, Debug)]
pub struct SyncPoint {
    pub timeline: std::sync::Arc<std::os::fd::OwnedFd>,
    pub point: u64,
}

/// Explicit synchronization of one commit's buffer.
#[derive(Clone, Debug)]
pub struct ExplicitSync {
    /// Wait until this point is signalled before reading the buffer.
    pub acquire: SyncPoint,
    /// Signal this point when this commit's buffer is no longer read (shown and replaced, or
    /// dropped unshown). Buffer release events are then not needed by the program.
    pub release: SyncPoint,
}

/// What a capture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureSource {
    /// A whole output (or a region of it): everything not allowed for capture is left out.
    Output(OutputId),
    /// One window: its root surface with its subsurfaces and popups. Only allowed windows.
    Window(SurfaceId),
}

/// Why the Stage could not fill a capture frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFailure {
    /// The buffer does not fit the source any more (it changed size): the client reallocates.
    BufferConstraints,
    /// The source is gone or capture was stopped.
    Stopped,
    Unknown,
}

/// Where the listening socket goes.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SocketConfig {
    /// No socket: clients are inserted with [`crate::Compositor::insert_client`] (tests, helpers).
    #[default]
    None,
    /// The first free `wayland-N` in `XDG_RUNTIME_DIR`.
    Auto,
    /// This name in `XDG_RUNTIME_DIR`.
    Named(String),
}

/// Keyboard layout and repeat (`01` §6: XKB, up to 4 layouts, repeat 0–100 Hz).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardConfig {
    pub rules: String,
    pub model: String,
    /// Comma-separated layouts, at most four.
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
    /// Delay before repeat, milliseconds.
    pub repeat_delay_ms: i32,
    /// Repeats per second; 0 disables repeat.
    pub repeat_rate: i32,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        Self {
            rules: String::new(),
            model: String::new(),
            layout: "us".into(),
            variant: String::new(),
            options: None,
            repeat_delay_ms: 600,
            repeat_rate: 25,
        }
    }
}

/// GPU buffer formats offered to programs, supplied by the Stage: exactly the formats and
/// modifiers its import and sampling paths verified at start-up (`04c` C7.4).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DmabufConfig {
    /// `dev_t` of the device programs should allocate on (the Stage's render node).
    pub main_device: u64,
    /// Verified formats: fourcc → modifiers.
    pub formats: std::collections::BTreeMap<u32, Vec<u64>>,
    /// Preferred subsets, best first (for example what a display plane can scan out).
    pub tranches: Vec<DmabufTranche>,
}

impl DmabufConfig {
    /// The Stage's verified formats on its main device, without preference tranches.
    pub fn new(main_device: u64, formats: std::collections::BTreeMap<u32, Vec<u64>>) -> Self {
        Self {
            main_device,
            formats,
            tranches: Vec::new(),
        }
    }
}

/// How a surface's content may be presented (`wp_tearing_control_v1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresentationHint {
    /// Synchronised to the vertical blank: no tearing (the default).
    #[default]
    Vsync,
    /// Shown as soon as possible; tearing is acceptable (a fullscreen game). The physical host
    /// may flip asynchronously while the surface is scanned out directly.
    Async,
}

/// What a surface shows, as its program says (`wp_content_type_v1`): the Stage and the display
/// host may favour overlay planes and direct scan-out for video and games.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContentType {
    #[default]
    None,
    Photo,
    Video,
    Game,
}

/// A preference tranche of the dmabuf feedback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmabufTranche {
    pub target_device: u64,
    pub scanout: bool,
    pub formats: std::collections::BTreeMap<u32, Vec<u64>>,
}

/// Construction parameters of a [`crate::Compositor`].
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub socket: SocketConfig,
    /// Capabilities of clients that connect through the socket.
    pub socket_caps: ClientCaps,
    pub seat_name: String,
    pub keyboard: KeyboardConfig,
    /// GPU buffers; `None` offers shared memory only until
    /// [`crate::Compositor::set_dmabuf_feedback`] is called.
    pub dmabuf: Option<DmabufConfig>,
    /// Shared-memory formats offered (DRM fourcc codes; ARGB8888 and XRGB8888 are always
    /// required by the protocol).
    pub shm_formats: Vec<u32>,
    pub decoration: DecorationPolicy,
    /// Preferred scale told to surfaces that the Stage has not given one yet.
    pub default_scale: f64,
    /// Offer explicit synchronization (`linux-drm-syncobj-v1`): only when the Stage waits on
    /// acquire points and signals release points ([`ExplicitSync`]).
    pub explicit_sync: bool,
    /// Offer content-update timing (`commit-timing-v1`, `fifo-v1`): only when the Stage honours
    /// [`crate::SurfaceCommit::target_time`] and the FIFO barriers when it latches content.
    pub content_timing: bool,
    /// dmabuf formats the Stage renders capture frames into (verified as colour attachments), on
    /// `dmabuf.main_device`. `None`: the 8-bit RGB subset of `dmabuf.formats`.
    pub capture_formats: Option<std::collections::BTreeMap<u32, Vec<u64>>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            socket: SocketConfig::None,
            socket_caps: ClientCaps::all(),
            seat_name: "seat0".into(),
            keyboard: KeyboardConfig::default(),
            dmabuf: None,
            shm_formats: [*b"AR24", *b"XR24", *b"AB24", *b"XB24"]
                .map(u32::from_le_bytes)
                .to_vec(),
            decoration: DecorationPolicy::default(),
            default_scale: 1.0,
            explicit_sync: false,
            content_timing: false,
            capture_formats: None,
        }
    }
}

/// Failures of construction and dispatch.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The listening socket could not be created.
    Socket(String),
    /// The keymap could not be compiled.
    Keymap(String),
    /// The dmabuf feedback could not be built.
    Dmabuf(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "i/o: {e}"),
            Error::Socket(e) => write!(f, "socket: {e}"),
            Error::Keymap(e) => write!(f, "keymap: {e}"),
            Error::Dmabuf(e) => write!(f, "dmabuf: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
