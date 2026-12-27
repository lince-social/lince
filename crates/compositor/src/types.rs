use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BufferId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct CommitSerial(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CaptureSessionId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CaptureFrameId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabletId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabletToolId(pub u64);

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

    pub fn intersection(&self, other: &Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionOp {
    Add(Rect),
    Subtract(Rect),
}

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

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Region {
    pub ops: Vec<RegionOp>,
}

impl Region {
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

    pub const MAX_RECTS: usize = 32;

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

    pub fn bounds(&self) -> Rect {
        self.ops.iter().fold(Rect::default(), |acc, op| match op {
            RegionOp::Add(r) => acc.union(r),
            RegionOp::Subtract(_) => acc,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Damage {
    #[default]
    None,
    Full,
    Rects(Vec<Rect>),
}

impl Damage {
    pub const MAX_RECTS: usize = 16;

    pub fn is_none(&self) -> bool {
        matches!(self, Damage::None)
    }

    pub fn bounds(&self, full: Rect) -> Rect {
        match self {
            Damage::None => Rect::default(),
            Damage::Full => full,
            Damage::Rects(r) => r.iter().fold(Rect::default(), |acc, r| acc.union(r)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Edges {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputSource {
    Pointer,
    Touch,
    Keyboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecorationMode {
    ClientSide,
    ServerSide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum DecorationPolicy {
    #[default]
    ClientSide,
    ServerSide,
    FollowClient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct ToplevelStates {
    pub maximized: bool,
    pub fullscreen: bool,
    pub resizing: bool,
    pub activated: bool,
    pub tiled: Edges,
    pub suspended: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ToplevelConfigure {
    pub size: Option<[i32; 2]>,
    pub bounds: Option<[i32; 2]>,
    pub states: ToplevelStates,
    pub decoration: Option<DecorationMode>,
    pub fullscreen_output: Option<OutputId>,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    Background,
    Bottom,
    Top,
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyboardInteractivity {
    None,
    Exclusive,
    OnDemand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Positioner {
    pub size: [i32; 2],
    pub anchor_rect: Rect,
    pub anchor: u32,
    pub gravity: u32,
    pub constraint_adjustment: u32,
    pub offset: [i32; 2],
    pub reactive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CursorImage {
    Hidden,
    Named(&'static str),
    Surface(SurfaceId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionKind {
    Clipboard,
    Primary,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PointerConstraintKind {
    Lock { cursor_hint: Option<[f64; 2]> },
    Confine { region: Option<Region> },
}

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
    pub layout: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub code: u32,
    pub pressed: bool,
    pub keysym: u32,
    pub raw_keysym: u32,
    pub utf8: Option<String>,
    pub mods: Mods,
    pub(crate) mods_changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AxisSource {
    #[default]
    Wheel,
    Finger,
    Continuous,
    WheelTilt,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct AxisValue {
    pub value: f64,
    pub v120: Option<i32>,
    pub stop: bool,
    pub inverted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct AxisEvent {
    pub source: AxisSource,
    pub vertical: Option<AxisValue>,
    pub horizontal: Option<AxisValue>,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct PresentFlags {
    pub vsync: bool,
    pub hw_clock: bool,
    pub hw_completion: bool,
    pub zero_copy: bool,
}

impl PresentFlags {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentInfo {
    pub output: OutputId,
    pub time: std::time::Duration,
    pub refresh_ns: u32,
    pub variable_refresh: bool,
    pub seq: u64,
    pub flags: PresentFlags,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutputDesc {
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub physical_size_mm: [i32; 2],
    pub mode: [i32; 2],
    pub refresh_mhz: i32,
    pub scale: f64,
    pub transform: Transform,
    pub position: [i32; 2],
}

impl OutputDesc {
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

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TextFieldState {
    pub surrounding: Option<(String, u32, u32)>,
    pub changed_by_input_method: bool,
    pub hint: u32,
    pub purpose: u32,
    pub cursor_rect: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ImeUpdate {
    pub preedit: Option<(String, i32, i32)>,
    pub commit: Option<String>,
    pub delete_surrounding: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClientCaps {
    pub layer_shell: bool,
    pub session_lock: bool,
    pub input_method: bool,
    pub capture: bool,
    pub automation: Automation,
}

impl ClientCaps {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Automation(pub u8);

impl Automation {
    pub const NONE: Automation = Automation(0);
    pub const WINDOW_LIST: Automation = Automation(1);
    pub const WINDOW_CONTROL: Automation = Automation(1 << 1);
    pub const OUTPUT_CONTROL: Automation = Automation(1 << 2);
    pub const CAPTURE: Automation = Automation(1 << 3);
    pub const DESKTOP_CONTROL: Automation = Automation(1 << 4);
    pub const LAUNCH: Automation = Automation(1 << 5);
    pub const CLIPBOARD: Automation = Automation(1 << 6);

    pub const fn contains(self, other: Automation) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Automation) -> Automation {
        Automation(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AutomationRequest(pub u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutomationStatus {
    pub readers: u16,
    pub controllers: u16,
    pub pending: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabletDesc {
    pub name: String,
    pub usb_id: Option<(u32, u32)>,
    pub syspath: Option<std::path::PathBuf>,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolAxes {
    pub pressure: Option<f64>,
    pub distance: Option<f64>,
    pub tilt: Option<[f64; 2]>,
    pub rotation: Option<f64>,
    pub slider: Option<f64>,
    pub wheel: Option<(f64, i32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAction {
    Copy,
    Move,
    Ask,
}

#[derive(Clone, Debug)]
pub struct SyncPoint {
    pub timeline: std::sync::Arc<std::os::fd::OwnedFd>,
    pub point: u64,
}

#[derive(Clone, Debug)]
pub struct ExplicitSync {
    pub acquire: SyncPoint,
    pub release: SyncPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureSource {
    Output(OutputId),
    Window(SurfaceId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFailure {
    BufferConstraints,
    Stopped,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SocketConfig {
    #[default]
    None,
    Auto,
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardConfig {
    pub rules: String,
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
    pub repeat_delay_ms: i32,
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

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DmabufConfig {
    pub main_device: u64,
    pub formats: std::collections::BTreeMap<u32, Vec<u64>>,
    pub tranches: Vec<DmabufTranche>,
}

impl DmabufConfig {
    pub fn new(main_device: u64, formats: std::collections::BTreeMap<u32, Vec<u64>>) -> Self {
        Self {
            main_device,
            formats,
            tranches: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresentationHint {
    #[default]
    Vsync,
    Async,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContentType {
    #[default]
    None,
    Photo,
    Video,
    Game,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmabufTranche {
    pub target_device: u64,
    pub scanout: bool,
    pub formats: std::collections::BTreeMap<u32, Vec<u64>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub socket: SocketConfig,
    pub socket_caps: ClientCaps,
    pub seat_name: String,
    pub keyboard: KeyboardConfig,
    pub dmabuf: Option<DmabufConfig>,
    pub shm_formats: Vec<u32>,
    pub decoration: DecorationPolicy,
    pub default_scale: f64,
    pub explicit_sync: bool,
    pub content_timing: bool,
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

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Socket(String),
    Keymap(String),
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
