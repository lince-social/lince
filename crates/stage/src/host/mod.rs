//! Hosts: where frames go (design: `02a` §1.1 `trait Host`).
//!
//! The Stage is the same code over every host. A host owns its outputs' targets, says when a
//! frame flipped, and delivers host-side input. Two hosts exist in this package:
//!
//! - [`headless::HeadlessHost`]: off-screen images and a virtual vblank, for automated
//!   measurement and tests. It behaves like a display plane: a submitted frame flips at the
//!   first vblank at or after its target at which its GPU work has completed.
//! - [`nested::NestedHost`]: windows in the running Wayland compositor, each with a Vulkan
//!   swapchain (the ordinary-window host of `02` §4).
//! - [`null::NullHost`]: virtual vblanks and no images, for a Stage with no GPU
//!   (`Stage::new_null`): the Stage and Content tested together without a device.
//!
//! The display-plane host on KMS is `lince-host-drm` (the Seat workstream); nothing in this
//! interface is specific to one host, and every method takes an output index. What only a
//! physical session has — outputs that come and go or cannot present, the session's activity,
//! touch screens and tablets, a cursor plane, virtual terminals, keyboard LEDs, the lid — is
//! additive: events a host may never send and methods with defaults (DS-20).

pub mod headless;
pub mod nested;
pub mod null;
pub mod seat;

use crate::gpu::{PresentWait, TargetImage};
use crate::input::InputClass;
use crate::scene::damage::Region;
use crate::time::Ns;
use std::os::fd::BorrowedFd;

/// The preferences of touch screens and tablets, for hosts (DS-117).
pub use lince_wire::input::{AbsolutePreference, AbsolutePreferences};

/// A touch screen or tablet a host reads now, as the settings page lists it (the desktop
/// components' "Touch and tablets"): data only, nothing is decided from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbsoluteDevice {
    /// The identity its preference is saved under: its name with its vendor and product ids.
    pub identity: String,
    /// It is a touch screen.
    pub touch: bool,
    /// It is a tablet (a tool or a pad).
    pub tablet: bool,
}

/// The rules of display magnification and rotation, for hosts (DS-125).
pub use lince_wire::magnify;

/// Index of an output within its host.
pub type OutputId = usize;

/// Description of one output.
#[derive(Clone, Debug)]
pub struct OutputDesc {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Nominal refresh period.
    pub period_ns: u64,
    /// Device px per logical px.
    pub scale: f32,
    /// Timestamp of a past vblank, if the host knows the phase before the first flip.
    pub phase: Option<Ns>,
    /// Time from the vblank a frame is targeted at to the moment the host shows it. Zero for a
    /// display plane; a nested host adds what the host compositor adds.
    pub present_latency_ns: u64,
    /// Frames for this output need a semaphore for the host's present call.
    pub needs_present_wait: bool,
    /// The host reports the moment a frame reached the screen separately from the flip
    /// (`HostEvent::Presented`). When false, the flip is that moment.
    pub reports_presentation: bool,
    /// While this output is idle the host shows a frame as soon as it is given one, so the
    /// first frame after idle is composed at once instead of at the late latch. True for a
    /// window in another compositor; false for a display plane, which flips only at a vblank.
    pub shows_at_once_when_idle: bool,
}

/// Cursor change that travels with a frame's commit or alone in a cursor-only commit
/// ([`Host::present_cursor`], C4 step 7, C7). Hosts without a cursor plane ignore it. Positions
/// are the hotspot's, in device px of the output.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CursorUpdate {
    #[default]
    Unchanged,
    Move {
        x: f32,
        y: f32,
    },
    /// No cursor on this output: the pointer is on another, or a program hid it.
    Hide,
    /// A new image, shown with its hotspot at (`x`, `y`): premultiplied ARGB8888 rows of
    /// `width` pixels, `hotspot` in its own pixels. Carrying the position makes a change of shape
    /// and a move one commit.
    Image {
        width: u32,
        height: u32,
        hotspot: [i32; 2],
        argb: std::sync::Arc<[u32]>,
        x: f32,
        y: f32,
    },
}

/// A constraint a host puts on its parent compositor's pointer while the window with the pointer
/// holds one ([`Host::set_pointer_constraint`], DS-39, DS-40).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostConstraint<'a> {
    /// The parent's cursor stays where it is; only relative motion comes.
    Lock,
    /// The parent's cursor stays inside these rectangles, x0, y0, x1, y1 in device px of the
    /// output: the program's region as the output shows it.
    Confine(&'a [[f64; 4]]),
}

/// What a host did when asked to hide or show its windows ([`Host::set_shown`], DS-124).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// The host has no window of its own to hide (the displays themselves, a host without
    /// pictures), or its window is gone: nothing was done.
    Unsupported,
    /// The parent compositor was asked — to minimise the windows, or to bring them to the user —
    /// and may not obey: the windows may still be where they were.
    Asked,
    /// Done for certain: the windows are off the user's desktop, or on their way back to it.
    Done,
}

/// A mode an output's display offers ([`Host::output_modes`], DS-126).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputMode {
    /// Device px.
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    /// The display's own preference.
    pub preferred: bool,
    /// The mode the output shows now.
    pub current: bool,
}

/// What an output shows beyond its description, from a host that can change it
/// ([`Host::output_state`], DS-133).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputState {
    /// The display is on. One turned off keeps its output index and its description.
    pub enabled: bool,
    /// Device px per logical px.
    pub scale: f32,
    /// Its top-left corner in the host's plane of outputs, logical px, when it was given one;
    /// `None`: the host puts the outputs side by side.
    pub position: Option<[i32; 2]>,
    /// Adaptive sync is on.
    pub adaptive_sync: bool,
    /// The display and its controller can do adaptive sync.
    pub adaptive_sync_capable: bool,
    /// How the picture is turned on the display.
    pub rotation: magnify::QuarterTurn,
}

/// One change to an output while the host runs ([`Host::change_output`], DS-133).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutputChange {
    /// The display turned on or off.
    Enabled(bool),
    /// The picture turned on the display.
    Rotation(magnify::QuarterTurn),
    AdaptiveSync(bool),
    /// Device px per logical px, 0.5 to 4.
    Scale(f32),
    /// The top-left corner among the outputs, logical px; `None`: side by side.
    Position(Option<[i32; 2]>),
}

impl OutputChange {
    /// The change can leave a display dark or unreadable, so it is made only inside the Stage's
    /// trial, whose deadline puts it back (`Stage::try_arrangement`). The others are the user's
    /// saved choices, which a host takes without setting a mode.
    pub fn needs_trial(self) -> bool {
        matches!(self, OutputChange::Enabled(_) | OutputChange::Rotation(_))
    }
}

/// A cursor image the Program loads from the cursor theme (`Stage::set_cursor_image`).
#[derive(Clone, Debug, PartialEq)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub hotspot: [i32; 2],
    /// Premultiplied ARGB8888, rows of `width` pixels.
    pub argb: std::sync::Arc<[u32]>,
}

/// A program buffer the Stage would rather put on a display plane than compose (P-11, the plane
/// step of C4 and C7): opaque wherever it is shown or not, axis-aligned, unscaled or scaled by the
/// plane, with nothing composed above it. Offered in paint order, bottom first.
#[derive(Clone, Copy, Debug)]
pub struct PlaneCandidate<'a> {
    /// The Stage's id of the buffer, stable while the program keeps it.
    pub buffer: u64,
    pub dmabuf: &'a crate::surfaces::DmabufDesc,
    /// The part of the buffer shown, buffer px: x, y, w, h.
    pub src: [u32; 4],
    /// Where it lands, output device px: x, y, w, h.
    pub dst: [i32; 4],
    /// Opaque wherever it is shown.
    pub opaque: bool,
    /// The program accepts tearing (`wp_tearing_control_v1`'s async hint): a direct buffer may be
    /// flipped at once instead of at the vblank, where the host can.
    pub tearing: bool,
}

/// What an output's primary plane scans out (P-11): told to a program whose surface covers the
/// output, so it can allocate buffers the plane takes (dmabuf feedback's scan-out tranche).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanoutTranche {
    /// The display device's `dev_t` (its primary node).
    pub device: u64,
    /// The plane's formats and, for each, its modifiers (`IN_FORMATS`).
    pub formats: Vec<(u32, Vec<u64>)>,
}

/// Which candidates the hardware takes for an output's next frame (P-11).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanePlan {
    /// The primary plane shows this buffer: the Stage composes nothing and calls
    /// [`Host::present_direct`].
    pub direct: Option<u64>,
    /// (buffer, plane) on overlay planes; the output's next commit carries them, and the Stage
    /// leaves those buffers out of its own pass.
    pub overlays: Vec<(u64, u32)>,
}

/// A frame handed to the host.
#[derive(Clone, Copy, Debug)]
pub struct PresentInfo {
    pub serial: u64,
    /// The vblank this frame was composed for.
    pub target_vblank: Ns,
    pub target: TargetImage,
    pub present_wait: Option<PresentWait>,
}

/// Something a host reports from `poll`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostEvent {
    /// The host took frame `serial` of `output` at its vblank `ts`: a page flip on a display
    /// plane, the host compositor's latch on a nested host. Drives the frame clock.
    Flip {
        output: OutputId,
        serial: u64,
        ts: Ns,
    },
    /// Frame `serial` reached the screen at `ts`. Only from hosts that say they report it. `seq`:
    /// the host's own vblank count of that presentation when it has one (the parent's
    /// `wp_presentation` sequence when nested, given only with its VSYNC flag); `None` lets the
    /// Stage count refreshes from the times (DR-34).
    Presented {
        output: OutputId,
        serial: u64,
        ts: Ns,
        seq: Option<u64>,
    },
    /// Frame `serial` will never be shown (replaced before it was displayed, or the output is
    /// not visible).
    Discarded { output: OutputId, serial: u64 },
    /// A target image is available again for `output`.
    TargetReady { output: OutputId },
    /// The output changed size; its targets were recreated.
    Resized {
        output: OutputId,
        width: u32,
        height: u32,
    },
    /// Host-window input.
    Input {
        class: InputClass,
        code: u32,
        t_dev: Ns,
    },
    /// A key of the host's keyboard by evdev code (a nested host's parent compositor), for the
    /// Stage's xkb state.
    Key { code: u32, pressed: bool, t_dev: Ns },
    /// The host keyboard's modifier state `[depressed, latched, locked, group]`, after a key or
    /// at enter. Authoritative over the Stage's own prediction.
    Modifiers { masks: [u32; 4] },
    /// The host's keymap changed: [`Host::take_keymap`] has its text.
    Keymap,
    /// The host's key repeat: repeats per second (0: off) and the delay.
    Repeat { rate_hz: u32, delay_ms: u32 },
    /// The host keyboard left every output of this host: held keys count as released.
    KeyboardLeft,
    /// The host's pointer on `output` at device point `pos`.
    Pointer {
        output: OutputId,
        pos: [f64; 2],
        kind: crate::stage::input::PointerCtl,
        t_dev: Ns,
    },
    /// The host asks the session to end (window closed).
    Close,
    /// Whether an output can show frames now (P-1): unplugged, powered off, in a mode set or a
    /// paused session make it unpresentable. While it is, the Stage arms no frame for it and
    /// keeps its damage; when it can present again, the Stage redraws all of it.
    Presentable { output: OutputId, presentable: bool },
    /// The description of an output changed (P-2: mode, period, phase, scale): the Stage reads
    /// [`Host::outputs`] again for it and updates its clock.
    OutputChanged { output: OutputId },
    /// The session became active or inactive (P-3: a switch to another virtual terminal). On
    /// inactive the Stage cancels its grabs, drags and touches; the host releases held keys and
    /// buttons itself.
    Session { active: bool },
    /// A touch point on `output` at device point `pos` (P-4).
    Touch {
        output: OutputId,
        id: u32,
        phase: crate::input::programs::TouchPhase,
        pos: [f64; 2],
        t_dev: Ns,
    },
    /// The end of one set of touch events (`wl_touch.frame`).
    TouchFrame,
    /// A tablet tool (P-5): `proximity` and `tip` when they change, its point on `output` in
    /// device px, pressure 0–1, tilt in degrees, rotation in degrees.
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
    /// The built-in panel's lid closed or opened (P-10).
    Lid { closed: bool },
}

/// Clipboard traffic with the desktop around a nested window. Kept separate
/// from the small, copyable frame and input events because these carry pipes.
#[derive(Debug)]
pub enum ClipboardEvent {
    Selection(Vec<Box<str>>),
    Cancelled(u32),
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

/// The interface between the Stage and whatever shows its frames.
pub trait Host {
    /// Only a window inside another desktop has a parent clipboard.
    fn offer_clipboard(&mut self, _id: u32, _mimes: &[Box<str>]) {}
    fn clipboard_event(&mut self) -> Option<ClipboardEvent> {
        None
    }
    fn read_clipboard(&mut self, _ticket: u64, _mime: &str) -> bool {
        false
    }

    fn outputs(&self) -> &[OutputDesc];

    /// File descriptors to add to the Stage's `epoll` set. The set is fixed for the host's
    /// life; `poll` is called when any becomes readable.
    fn sources(&self) -> Vec<BorrowedFd<'_>>;

    /// Opaque identifiers of the colour formats this host's targets use, so that every pipeline
    /// exists before the first frame.
    fn target_formats(&self) -> Vec<crate::gpu::target::TargetFormat>;

    /// The next target image of an output, with its age. `None` when none is available yet;
    /// the host then reports `TargetReady`. Asking again before presenting returns the same
    /// image.
    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget>;

    /// Hands a submitted frame to the host: swapchain present, or (later) an atomic commit.
    /// Never blocks.
    fn present(&mut self, o: OutputId, frame: PresentInfo, damage: &Region, cursor: CursorUpdate);

    /// The sync file that signals when frame `serial` of output `o` has finished rendering,
    /// handed over just before [`Host::present`] (a KMS host's `IN_FENCE_FD`). Duplicate it to
    /// keep it. Not called for a frame that had completed already when it was submitted.
    fn render_done(&mut self, o: OutputId, serial: u64, fence: std::os::fd::BorrowedFd<'_>) {
        let _ = (o, serial, fence);
    }

    /// The GPU work of frame `serial` has completed at `t_done`.
    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns);

    /// A cursor-only commit for the vblank at `target_vblank` (P-6, C4 step 7): the cursor
    /// moves, hides or changes shape while nothing else on the output changed, and no frame is
    /// composed. Returns whether the host took it; it then reports [`HostEvent::Flip`] (or
    /// `Discarded`) for `serial` like a frame's. Hosts without a cursor plane return `false`.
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

    /// Whether output `o` has a cursor plane (P-6): the Stage commits the cursor to it, alone or
    /// with a frame. A host without one shows the cursor its own way (the Program asks the Stage
    /// with `take_cursor_update`).
    fn has_cursor_plane(&self, o: OutputId) -> bool {
        let _ = o;
        false
    }

    /// The scan-out tranche of output `o`'s primary plane (P-11), for dmabuf feedback; `None` for
    /// a host without display planes.
    fn scanout_tranche(&self, o: OutputId) -> Option<ScanoutTranche> {
        let _ = o;
        None
    }

    /// The plane step for output `o`'s next frame (P-11): which of `candidates` the hardware takes.
    /// The plan holds until the next call; an empty `candidates` clears it. Hosts without planes
    /// take none.
    fn plan_planes(&mut self, o: OutputId, candidates: &[PlaneCandidate<'_>]) -> PlanePlan {
        let _ = (o, candidates);
        PlanePlan::default()
    }

    /// Frame `serial` of output `o`, planned with a direct buffer, for the vblank at
    /// `target_vblank`: the primary plane shows the program's buffer (with the planned overlays and
    /// the cursor) and nothing was composed. Reports [`HostEvent::Flip`] (or `Discarded`) for
    /// `serial` like a frame's. `false` when it cannot now: the Stage composes the frame instead.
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

    /// Frame `serial` of output `o`, planned with overlays and no direct buffer, that changed only
    /// what the overlay planes show (P-11): they are committed (with the cursor) and the primary
    /// plane keeps what it shows, so a video frame on an overlay needs no composition. Reports
    /// [`HostEvent::Flip`] (or `Discarded`) for `serial` like a frame's. `false` when it cannot now:
    /// the Stage composes the frame instead.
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

    /// Program buffers no plane of output `o` shows any more since the last call (P-11): the Stage
    /// may give them back to their programs.
    fn take_released(&mut self, o: OutputId) -> Vec<u64> {
        let _ = o;
        Vec::new()
    }

    /// The program destroyed buffer `buffer`: whatever the host made for it goes, now or once no
    /// plane shows it (P-11).
    fn forget_buffer(&mut self, buffer: u64) {
        let _ = buffer;
    }

    /// Switches to virtual terminal `vt` (P-7, the session scope's binding).
    fn switch_session(&mut self, vt: u32) {
        let _ = vt;
    }

    /// The keyboard LEDs, from the Stage's xkb lock state (P-8).
    fn set_leds(&mut self, caps: bool, num: bool, scroll: bool) {
        let _ = (caps, num, scroll);
    }

    /// The window with the pointer on output `o` holds a pointer constraint, or no longer does
    /// (`None`): a host whose pointer belongs to a parent compositor constrains it there too —
    /// locked, so only relative motion comes, or confined to the rectangles the program's region
    /// covers on the output — so the parent's cursor obeys the program (DS-39, DS-40). Called again
    /// when a confinement's rectangles move. Hosts that own the pointer need nothing.
    fn set_pointer_constraint(&mut self, o: OutputId, constraint: Option<HostConstraint<'_>>) {
        let _ = (o, constraint);
    }

    /// What the user chose for touch screens and tablets (DS-117): the output each is mapped to,
    /// its calibration and its tool buttons, by the device's identity. A host that reads such
    /// devices itself (the physical session) applies them from the next event; any other host has
    /// none (the default: nothing).
    fn set_absolute_preferences(&mut self, prefs: &AbsolutePreferences) {
        let _ = prefs;
    }

    /// The touch screens and tablets the host reads now, in the order they were connected, for
    /// the settings page that lists them. `None` (the default): the host reads no such device
    /// itself (a window host: they are its parent desktop's).
    fn absolute_devices(&self) -> Option<Vec<AbsoluteDevice>> {
        None
    }

    /// The top-left corner of output `o` in the host's plane of outputs, logical px, for a host
    /// that places its outputs (the physical session's layout): the monitor commands find the
    /// output on a side with it (DS-114). `None` (the default): the outputs are in a row, left to
    /// right, in their order.
    fn output_origin(&self, o: OutputId) -> Option<[f64; 2]> {
        let _ = o;
        None
    }

    /// Puts the pointer at `pos` (device px) of output `o`, for a host that owns the pointer (the
    /// physical session): `true` when it is there now — the Stage then treats it as a motion to
    /// that point. A host whose pointer is a parent compositor's cannot move it and answers
    /// `false` (the default), and nothing happens (DS-113).
    fn warp_pointer(&mut self, o: OutputId, pos: [f64; 2]) -> bool {
        let _ = (o, pos);
        false
    }

    /// The pointer on output `o` shows `shape` (`None`: no cursor, a program hid it): for a host
    /// whose cursor is a parent compositor's, which draws it (DS-40). Hosts with a cursor plane
    /// take images through [`CursorUpdate`] instead.
    fn set_cursor_shape(&mut self, o: OutputId, shape: Option<lince_wire::CursorShape>) {
        let _ = (o, shape);
    }

    /// The pointer on output `o` shows a program's own cursor image (`ProgramCursor::Surface`,
    /// DR-46), or no longer does (`None`; a [`Host::set_cursor_shape`] follows): for a host
    /// without a cursor plane whose cursor is a parent compositor's (DR-47). Called again at each
    /// new image. The hotspot is in the image's px. Hosts with a cursor plane take images through
    /// [`CursorUpdate`] instead.
    fn set_cursor_image(&mut self, o: OutputId, image: Option<&CursorImage>) {
        let _ = (o, image);
    }

    /// Takes the host's windows off the user's desktop, or brings them back (DS-124: the window
    /// closed to the tray, the tray's "Show", a second launch). `token`: an activation token the
    /// desktop gave with the user's click (`xdg-activation`), for a host that can pass it on when
    /// it shows. A host whose windows are hidden reports its outputs unpresentable
    /// ([`HostEvent::Presentable`]) until they are back. The default has no window: nothing.
    fn set_shown(&mut self, shown: bool, token: Option<&str>) -> Shown {
        let _ = (shown, token);
        Shown::Unsupported
    }

    /// Shows output `o` magnified by `factor` (1 to 4, [`magnify`]; 1: not magnified) around the
    /// pointer (DS-125): the host shows a part of the picture the Stage composes, enlarged, and
    /// keeps it around the cursor it is given. `Err` says why not, and nothing changed. The
    /// default cannot: a window's magnification is its parent compositor's.
    fn set_magnification(&mut self, o: OutputId, factor: f32) -> Result<(), String> {
        let _ = (o, factor);
        Err("This display host cannot magnify a display.".into())
    }

    /// The modes output `o`'s display offers, with the one it shows (DS-126). None from a host
    /// that sets no mode (a window's size is its parent's).
    fn output_modes(&self, o: OutputId) -> Vec<OutputMode> {
        let _ = o;
        Vec::new()
    }

    /// Changes output `o` to one of the modes [`Host::output_modes`] lists (DS-126). The host
    /// reports the output unpresentable while the mode is set, then its new description
    /// (`OutputChanged`) and presentable again. **Only the Stage's trials call this**
    /// (`Stage::try_output_mode` and `Stage::try_arrangement`, which arm the deadline that puts
    /// the mode before back): no mode changes without that deadline. `Err` says why not; nothing
    /// changed.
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

    /// What output `o` shows beyond its description: whether it is on, its scale and place, adaptive
    /// sync, its turn (DS-133). `None` (the default) from a host that changes no display: a
    /// window's displays are its parent desktop's.
    fn output_state(&self, o: OutputId) -> Option<OutputState> {
        let _ = o;
        None
    }

    /// Changes one thing about output `o` while the host runs (DS-133). `Err` says why not, and
    /// nothing changed; asking for what the output shows already is `Ok` and does nothing.
    /// - **A change that [`OutputChange::needs_trial`] is asked only by the Stage's arrangement
    ///   trial** (`Stage::try_arrangement`, which arms the deadline that puts it back first). A
    ///   host never turns off the last display that is on.
    /// - Scale, position and adaptive sync set no mode: the host lays its outputs out again and
    ///   reports the new description (`OutputChanged`), and takes adaptive sync only after the
    ///   display hardware accepted it.
    /// - An output turned off reports unpresentable and keeps its index; turned on, it reports
    ///   its description and presentable again, as after a mode set.
    fn change_output(&mut self, o: OutputId, change: OutputChange) -> Result<(), String> {
        let _ = (o, change);
        Err("This display host changes no display: the displays belong to the desktop that shows this window.".into())
    }

    /// The time of the output's most recent vblank, when the host can ask for it without a
    /// flip (P-9): the Stage re-phases a clock that was idle with it.
    fn vblank_time(&self, o: OutputId) -> Option<Ns> {
        let _ = o;
        None
    }

    /// Collects pending events. Never blocks.
    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>);

    /// The connection backing all outputs is permanently gone. The Stage must end its
    /// loop. Ordinary window closes and temporarily unavailable outputs remain events.
    fn disconnected(&self) -> bool {
        false
    }

    /// The Stage is about to block in its `epoll_wait` (render's DR-59, under main's one-off). A
    /// host whose sources hold events another thread has already read returns `true`: the Stage
    /// does not block and polls it. Otherwise the host may hold, for the wait alone, what must be
    /// held only while the Stage sleeps (the nested host's read guard of its parent connection).
    /// The host has events due that no file descriptor will announce (shell's DS-79: a null
    /// host's virtual vblank under a test's virtual clock): the Stage polls it this turn. Asked
    /// once a turn; the default is no.
    fn wants_poll(&self) -> bool {
        false
    }

    fn before_block(&mut self) -> bool {
        false
    }

    /// The Stage woke from that wait, before anything else of its turn; bit `i` of `ready` says
    /// that `sources()[i]` was readable. Called only after `before_block` returned `false`.
    fn after_wake(&mut self, _ready: u32) {}

    /// The newest keymap the host reported with [`HostEvent::Keymap`], as XKB text (v1).
    fn take_keymap(&mut self) -> Option<String> {
        None
    }

    /// Helper threads the host runs (present threads, protocol readers), for the wake-up
    /// counters.
    fn helper_threads(&self) -> Vec<(String, std::sync::Arc<crate::sync::ThreadStats>)> {
        Vec::new()
    }

    /// Host-specific facts for reports.
    fn describe(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// Host-specific counters at the end of a run.
    fn stats(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// Reads an output's current image back as tightly packed BGRA8 rows: (width, height,
    /// bytes). Blocks until the GPU is idle; tests and image dumps only. Hosts that cannot read
    /// back return `None`.
    fn read_back(&self, _gpu: &crate::gpu::Gpu, _o: OutputId) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
}

/// A target image plus what the submission must wait for before rendering to it.
#[derive(Clone, Copy, Debug)]
pub struct AcquiredTarget {
    pub image: TargetImage,
    pub wait: Option<crate::gpu::AcquireWait>,
}
