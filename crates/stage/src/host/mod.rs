#[cfg(target_os = "linux")]
pub mod headless;
#[cfg(not(target_os = "linux"))]
pub mod native;
#[cfg(target_os = "linux")]
pub mod nested;
#[cfg(target_os = "linux")]
pub mod null;
#[cfg(target_os = "linux")]
pub mod seat;

use crate::gpu::{PresentWait, TargetImage};
use crate::input::InputClass;
use crate::scene::damage::Region;
use crate::time::Ns;
#[cfg(target_os = "linux")]
use std::os::fd::BorrowedFd;

pub use lince_wire::input::{AbsolutePreference, AbsolutePreferences};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbsoluteDevice {
    pub identity: String,
    pub touch: bool,
    pub tablet: bool,
}

pub use lince_wire::magnify;

pub type OutputId = usize;

#[derive(Clone, Debug)]
pub struct OutputDesc {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub period_ns: u64,
    pub scale: f32,
    pub phase: Option<Ns>,
    pub present_latency_ns: u64,
    pub needs_present_wait: bool,
    pub reports_presentation: bool,
    pub shows_at_once_when_idle: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum CursorUpdate {
    #[default]
    Unchanged,
    Move {
        x: f32,
        y: f32,
    },
    Hide,
    Image {
        width: u32,
        height: u32,
        hotspot: [i32; 2],
        argb: std::sync::Arc<[u32]>,
        x: f32,
        y: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostConstraint<'a> {
    Lock,
    Confine(&'a [[f64; 4]]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Unsupported,
    Asked,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputMode {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub preferred: bool,
    pub current: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputState {
    pub enabled: bool,
    pub scale: f32,
    pub position: Option<[i32; 2]>,
    pub adaptive_sync: bool,
    pub adaptive_sync_capable: bool,
    pub rotation: magnify::QuarterTurn,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutputChange {
    Enabled(bool),
    Rotation(magnify::QuarterTurn),
    AdaptiveSync(bool),
    Scale(f32),
    Position(Option<[i32; 2]>),
}

impl OutputChange {
    pub fn needs_trial(self) -> bool {
        matches!(self, OutputChange::Enabled(_) | OutputChange::Rotation(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub hotspot: [i32; 2],
    pub argb: std::sync::Arc<[u32]>,
}

#[derive(Clone, Copy, Debug)]
pub struct PlaneCandidate<'a> {
    pub buffer: u64,
    pub dmabuf: &'a crate::surfaces::DmabufDesc,
    pub src: [u32; 4],
    pub dst: [i32; 4],
    pub opaque: bool,
    pub tearing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanoutTranche {
    pub device: u64,
    pub formats: Vec<(u32, Vec<u64>)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanePlan {
    pub direct: Option<u64>,
    pub overlays: Vec<(u64, u32)>,
}

#[derive(Clone, Copy, Debug)]
pub struct PresentInfo {
    pub serial: u64,
    pub target_vblank: Ns,
    pub target: TargetImage,
    pub present_wait: Option<PresentWait>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostEvent {
    Flip {
        output: OutputId,
        serial: u64,
        ts: Ns,
    },
    Presented {
        output: OutputId,
        serial: u64,
        ts: Ns,
        seq: Option<u64>,
    },
    Discarded { output: OutputId, serial: u64 },
    TargetReady { output: OutputId },
    Resized {
        output: OutputId,
        width: u32,
        height: u32,
    },
    Input {
        class: InputClass,
        code: u32,
        t_dev: Ns,
    },
    #[cfg(not(target_os = "linux"))]
    NativeKey {
        code: u32,
        symbol: u32,
        pressed: bool,
        repeat: bool,
        text: Option<char>,
        t_dev: Ns,
    },
    Key { code: u32, pressed: bool, t_dev: Ns },
    Modifiers { masks: [u32; 4] },
    Keymap,
    Repeat { rate_hz: u32, delay_ms: u32 },
    KeyboardLeft,
    Pointer {
        output: OutputId,
        pos: [f64; 2],
        kind: crate::stage::input::PointerCtl,
        t_dev: Ns,
    },
    Close,
    Presentable { output: OutputId, presentable: bool },
    OutputChanged { output: OutputId },
    Session { active: bool },
    Touch {
        output: OutputId,
        id: u32,
        phase: crate::input::programs::TouchPhase,
        pos: [f64; 2],
        t_dev: Ns,
    },
    TouchFrame,
    Tablet {
        output: OutputId,
        tool: u64,
        proximity: Option<bool>,
        tip: Option<bool>,
        pos: [f64; 2],
        pressure: f32,
        tilt: [f32; 2],
        rotation: f32,
        t_dev: Ns,
    },
    Lid { closed: bool },
}

#[derive(Debug)]
pub enum ClipboardEvent {
    Selection(Vec<Box<str>>),
    Cancelled(u32),
    #[cfg(target_os = "linux")]
    Send {
        id: u32,
        mime: Box<str>,
        fd: std::os::fd::OwnedFd,
    },
    Read {
        ticket: u64,
        data: Option<std::sync::Arc<[u8]>>,
    },
}

pub trait Host {
    #[cfg(not(target_os = "linux"))]
    fn set_clipboard_text(&mut self, text: &str);
    #[cfg(not(target_os = "linux"))]
    fn wake_deadline(&self) -> Option<Ns>;
    fn offer_clipboard(&mut self, _id: u32, _mimes: &[Box<str>]) {}
    fn clipboard_event(&mut self) -> Option<ClipboardEvent> {
        None
    }
    fn read_clipboard(&mut self, _ticket: u64, _mime: &str) -> bool {
        false
    }

    fn outputs(&self) -> &[OutputDesc];

    #[cfg(target_os = "linux")]
    fn sources(&self) -> Vec<BorrowedFd<'_>>;

    fn target_formats(&self) -> Vec<crate::gpu::target::TargetFormat>;

    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget>;

    fn present(&mut self, o: OutputId, frame: PresentInfo, damage: &Region, cursor: CursorUpdate);

    #[cfg(target_os = "linux")]
    fn render_done(&mut self, o: OutputId, serial: u64, fence: std::os::fd::BorrowedFd<'_>) {
        let _ = (o, serial, fence);
    }

    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns);

    fn present_cursor(
        &mut self,
        o: OutputId,
        serial: u64,
        target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        let _ = (o, serial, target_vblank, cursor);
        false
    }

    fn has_cursor_plane(&self, o: OutputId) -> bool {
        let _ = o;
        false
    }

    fn scanout_tranche(&self, o: OutputId) -> Option<ScanoutTranche> {
        let _ = o;
        None
    }

    fn plan_planes(&mut self, o: OutputId, candidates: &[PlaneCandidate<'_>]) -> PlanePlan {
        let _ = (o, candidates);
        PlanePlan::default()
    }

    fn present_direct(
        &mut self,
        o: OutputId,
        serial: u64,
        target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        let _ = (o, serial, target_vblank, cursor);
        false
    }

    fn present_overlays(
        &mut self,
        o: OutputId,
        serial: u64,
        target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        let _ = (o, serial, target_vblank, cursor);
        false
    }

    fn take_released(&mut self, o: OutputId) -> Vec<u64> {
        let _ = o;
        Vec::new()
    }

    fn forget_buffer(&mut self, buffer: u64) {
        let _ = buffer;
    }

    fn switch_session(&mut self, vt: u32) {
        let _ = vt;
    }

    fn set_leds(&mut self, caps: bool, num: bool, scroll: bool) {
        let _ = (caps, num, scroll);
    }

    fn set_pointer_constraint(&mut self, o: OutputId, constraint: Option<HostConstraint<'_>>) {
        let _ = (o, constraint);
    }

    fn set_absolute_preferences(&mut self, prefs: &AbsolutePreferences) {
        let _ = prefs;
    }

    fn absolute_devices(&self) -> Option<Vec<AbsoluteDevice>> {
        None
    }

    fn output_origin(&self, o: OutputId) -> Option<[f64; 2]> {
        let _ = o;
        None
    }

    fn warp_pointer(&mut self, o: OutputId, pos: [f64; 2]) -> bool {
        let _ = (o, pos);
        false
    }

    fn set_cursor_shape(&mut self, o: OutputId, shape: Option<lince_wire::CursorShape>) {
        let _ = (o, shape);
    }

    fn set_cursor_image(&mut self, o: OutputId, image: Option<&CursorImage>) {
        let _ = (o, image);
    }

    fn set_shown(&mut self, shown: bool, token: Option<&str>) -> Shown {
        let _ = (shown, token);
        Shown::Unsupported
    }

    fn set_magnification(&mut self, o: OutputId, factor: f32) -> Result<(), String> {
        let _ = (o, factor);
        Err("This display host cannot magnify a display.".into())
    }

    fn output_modes(&self, o: OutputId) -> Vec<OutputMode> {
        let _ = o;
        Vec::new()
    }

    fn set_output_mode(
        &mut self,
        o: OutputId,
        width: u32,
        height: u32,
        refresh_mhz: u32,
    ) -> Result<(), String> {
        let _ = (o, width, height, refresh_mhz);
        Err(
            "This display host sets no display mode: the display's size is its parent desktop's."
                .into(),
        )
    }

    fn output_state(&self, o: OutputId) -> Option<OutputState> {
        let _ = o;
        None
    }

    fn change_output(&mut self, o: OutputId, change: OutputChange) -> Result<(), String> {
        let _ = (o, change);
        Err("This display host changes no display: the displays belong to the desktop that shows this window.".into())
    }

    fn vblank_time(&self, o: OutputId) -> Option<Ns> {
        let _ = o;
        None
    }

    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>);

    fn disconnected(&self) -> bool {
        false
    }

    fn wants_poll(&self) -> bool {
        false
    }

    fn before_block(&mut self) -> bool {
        false
    }

    fn after_wake(&mut self, _ready: u32) {}

    fn take_keymap(&mut self) -> Option<String> {
        None
    }

    fn helper_threads(&self) -> Vec<(String, std::sync::Arc<crate::sync::ThreadStats>)> {
        Vec::new()
    }

    fn describe(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn stats(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn read_back(&self, _gpu: &crate::gpu::Gpu, _o: OutputId) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AcquiredTarget {
    pub image: TargetImage,
    pub wait: Option<crate::gpu::AcquireWait>,
}
