//! The nested host: one window per output in the running Wayland compositor, each with a
//! Vulkan swapchain (design: `02` §4 "Ordinary-window host", `02a` §1.1 `WindowHost`).
//!
//! The Stage runs on the thread that owns the window toolkit's event loop. It is the one reader of
//! the parent connection (render's DR-59): it holds the connection's read guard only while it is
//! blocked in `epoll_wait` (`Host::before_block`, `Host::after_wake`), reads the socket when it
//! wakes readable, and dispatches the tap's and the seat's queues and pumps the toolkit in
//! `poll` — one wake per batch of parent events, where a reader thread for the tap, one for the
//! seat and the toolkit's own descriptor each woke before. Each window has a present thread that
//! owns the swapchain (acquire and present never run on the Stage); the image it acquires ahead
//! wakes the Stage only while the Stage waits for one. The host compositor's protocol events give
//! the two instants the Stage needs:
//!
//! - the *frame callback* of a commit: the host compositor has taken the frame. This is the
//!   nested host's vblank: it re-arms the frame clock.
//! - the *presentation feedback*: the frame reached the screen, with the host output's vblank
//!   timestamp and refresh period. This gives the clock its phase and the records their
//!   presentation time.
//!
//! While frames follow each other, a frame composed for the host's vblank V is taken by the
//! host compositor at V and shown one host period later: `present_latency_ns` is that period.
//! Without a usable presentation clock the frame callback is the only observation and
//! counts as presentation, with zero additional latency.
//! Only the display-plane host shows a frame at the vblank it was composed for. A host
//! compositor with nothing pending, however, repaints as soon as a commit arrives, so the
//! first frame after idle is composed at once (`shows_at_once_when_idle`, DECISIONS.md D-48)
//! and reaches the screen at the next host refresh the host compositor can still make.
//!
//! DECISIONS.md D-22: partial redraw relies on swapchain images keeping their contents
//! between acquisitions, which Vulkan does not promise and Mesa's Wayland swapchain provides.
//!
//! Input comes from a seat of the host's own on the toolkit's connection ([`super::seat`]): the
//! parent compositor's keymap, keys by evdev code with its modifier state and repeat settings,
//! for the Stage's xkb state; the pointer with exact scroll frames. Should the parent have no
//! seat, the toolkit's typed characters stand in for keys.

use super::seat::{ParentConstraint, SeatEvent, SeatReader};
use super::{AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo};
use crate::gpu::swapchain::{PresentCmd, PresentEvt, PresentLinks, Swapchain, present_thread};
use crate::gpu::target::TargetFormat;
use crate::gpu::wsi::{WaylandTap, WaylandWindow, WlEvent};
use crate::gpu::{AcquireWait, Gpu, GpuError, GpuResult, TargetImage};
use crate::input::InputClass;
use crate::scene::damage::Region;
use crate::sync::{Receiver, Sender, ThreadStats, Wake, mailbox};
use crate::time::{NS_PER_SEC, Ns, now_ns};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::platform::wayland::EventLoopBuilderExtWayland;
use winit::window::{Fullscreen, Window, WindowId};

/// A frame the host compositor has not acknowledged for this long is taken as never shown
/// (the window is hidden): the clock must not wait for it forever.
const LATCH_TIMEOUT_NS: u64 = NS_PER_SEC;

/// Round trips with the parent between asking it to map the windows again and the first frame
/// presented (DS-124). The parent answers the commit that asks with a configure, which the
/// toolkit acknowledges when it is pumped; a buffer committed before that acknowledgement is a
/// protocol error. The toolkit tells nobody that it acknowledged, so the host counts round trips
/// instead: each is followed by a pump, and a parent sends that configure within one turn of its
/// own loop (niri, wlroots and KWin from an idle or zero timer of the turn that read the commit).
const REMAP_ROUND_TRIPS: u8 = 3;

fn window_output(
    index: usize,
    size: [u32; 2],
    period_ns: Ns,
    scale: f32,
    reports_presentation: bool,
) -> OutputDesc {
    OutputDesc {
        name: format!("window{index}"),
        width: size[0],
        height: size[1],
        period_ns,
        scale,
        phase: None,
        present_latency_ns: if reports_presentation { period_ns } else { 0 },
        needs_present_wait: true,
        reports_presentation,
        shows_at_once_when_idle: true,
    }
}

/// Window `i`'s new scale from the parent compositor: its description takes it, and the Stage is
/// told the output changed (it reads the description again, rescales its views and tells the
/// programs). The new size in device pixels follows as a resize, once the swapchain is made
/// again. Nothing for an unknown window, a scale that is not positive, or the scale it had.
fn rescale(descs: &mut [OutputDesc], i: usize, scale: f64) -> Option<HostEvent> {
    let scale = scale as f32;
    let desc = descs.get_mut(i)?;
    if !(scale.is_finite() && scale > 0.0) || desc.scale == scale {
        return None;
    }
    desc.scale = scale;
    Some(HostEvent::OutputChanged { output: i })
}

/// The title of window `i`.
fn window_title(i: usize) -> String {
    format!("Lince Stage — output {i}")
}

/// Whether the windows are on the user's desktop (DS-124).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Visibility {
    Shown,
    /// Asked to hide: the Stage is told that no output can present, then the windows are unmapped
    /// once no present is on its way to the window system.
    Hiding,
    /// Unmapped: no buffer attached, nothing presented.
    Hidden,
    /// Asked to map again: this many round trips have come back.
    Remapping {
        round_trips: u8,
    },
}

/// Device px rectangles (x0, y0, x1, y1) as the window's surface-local logical px (x, y, w, h),
/// rounded inwards so the parent never lets the pointer outside them; at least 1 × 1 each.
fn logical_rects(rects: &[[f64; 4]], scale: f64) -> Vec<[i32; 4]> {
    rects
        .iter()
        .map(|r| {
            let (x0, y0) = ((r[0] / scale).ceil() as i32, (r[1] / scale).ceil() as i32);
            let (x1, y1) = ((r[2] / scale).floor() as i32, (r[3] / scale).floor() as i32);
            [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)]
        })
        .collect()
}

/// The toolkit's name of a cursor shape.
fn cursor_icon(shape: lince_wire::CursorShape) -> winit::window::CursorIcon {
    use lince_wire::CursorShape as S;
    use winit::window::CursorIcon as I;
    match shape {
        S::Pointer => I::Pointer,
        S::Text => I::Text,
        S::Move => I::Move,
        S::Grab => I::Grab,
        S::Grabbing => I::Grabbing,
        S::Crosshair => I::Crosshair,
        S::NotAllowed => I::NotAllowed,
        S::Wait => I::Wait,
        S::ResizeN => I::NResize,
        S::ResizeS => I::SResize,
        S::ResizeE => I::EResize,
        S::ResizeW => I::WResize,
        S::ResizeNe => I::NeResize,
        S::ResizeNw => I::NwResize,
        S::ResizeSe => I::SeResize,
        S::ResizeSw => I::SwResize,
        _ => I::Default,
    }
}

/// A program's cursor image (premultiplied ARGB8888) as straight RGBA bytes, which the toolkit's
/// custom cursor takes (it premultiplies them again for its `wl_shm` buffer, DR-47).
fn straight_rgba(argb: &[u32]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(argb.len() * 4);
    for &p in argb {
        let a = p >> 24;
        let c = |shift: u32| {
            (((p >> shift) & 0xFF) * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |v| v.min(255) as u8)
        };
        rgba.extend_from_slice(&[c(16), c(8), c(0), a as u8]);
    }
    rgba
}

/// The toolkit's custom cursor for a program's cursor image, its hotspot kept inside the image;
/// `None` when the toolkit refuses it (larger than it takes).
fn custom_cursor(image: &super::CursorImage) -> Option<winit::window::CustomCursorSource> {
    let (w, h) = (
        u16::try_from(image.width).ok()?,
        u16::try_from(image.height).ok()?,
    );
    let hotspot =
        |v: i32, side: u16| u16::try_from(v.clamp(0, i32::from(side.max(1)) - 1)).unwrap_or(0);
    winit::window::CustomCursor::from_rgba(
        straight_rgba(&image.argb),
        w,
        h,
        hotspot(image.hotspot[0], w),
        hotspot(image.hotspot[1], h),
    )
    .ok()
}

/// Options of the nested host.
#[derive(Clone, Debug)]
pub struct NestedOptions {
    /// Number of windows (outputs).
    pub outputs: usize,
    /// Ask the host compositor for fullscreen windows, one per monitor while monitors last.
    pub fullscreen: bool,
    /// Requested size of the first window in device px.
    pub size: (u32, u32),
    /// Requested size of further windows.
    pub other_size: (u32, u32),
    /// Parent events a second made on purpose (`WaylandTap::noise`): measurements of the
    /// connection's readers. 0: none.
    pub parent_noise_hz: u32,
}

impl Default for NestedOptions {
    fn default() -> Self {
        NestedOptions {
            outputs: 1,
            fullscreen: false,
            size: (1920, 1080),
            other_size: (1366, 768),
            parent_noise_hz: 0,
        }
    }
}

enum AppEvent {
    Resized(usize, u32, u32),
    /// The parent compositor gave window `i` a new scale (its output's, or the window moved to
    /// another output).
    Rescaled(usize, f64),
    Key(u32),
    Close,
}

struct App {
    opts: NestedOptions,
    windows: Vec<Arc<Window>>,
    events: Vec<AppEvent>,
    error: Option<String>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if !self.windows.is_empty() || self.error.is_some() {
            return;
        }
        let monitors: Vec<_> = el.available_monitors().collect();
        for i in 0..self.opts.outputs {
            let (w, h) = if i == 0 {
                self.opts.size
            } else {
                self.opts.other_size
            };
            let mut attrs = Window::default_attributes()
                .with_title(window_title(i))
                .with_inner_size(PhysicalSize::new(w, h))
                .with_decorations(false);
            if self.opts.fullscreen && (i == 0 || i < monitors.len()) {
                let mut sorted = monitors.clone();
                sorted.sort_by_key(|m| {
                    std::cmp::Reverse(m.size().width as u64 * m.size().height as u64)
                });
                attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(sorted.get(i).cloned())));
            }
            match el.create_window(attrs) {
                Ok(win) => self.windows.push(Arc::new(win)),
                Err(e) => {
                    self.error = Some(format!("window {i}: {e}"));
                    return;
                }
            }
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(index) = self.windows.iter().position(|w| w.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => self.events.push(AppEvent::Close),
            WindowEvent::Resized(size) => {
                self.events
                    .push(AppEvent::Resized(index, size.width, size.height))
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.events.push(AppEvent::Rescaled(index, scale_factor))
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let Some(ch) = event.text.as_ref().and_then(|t| t.chars().next()) {
                    self.events.push(AppEvent::Key(ch as u32));
                }
            }
            _ => {}
        }
    }
}

struct Pending {
    serial: u64,
    since: Ns,
}

struct Out {
    tx: Sender<PresentCmd>,
    rx: Receiver<PresentEvt>,
    join: Option<JoinHandle<()>>,
    acquired: Option<(TargetImage, AcquireWait)>,
    generation: u32,
    /// Frames presented so far, and for each swapchain image the count at which it was last
    /// rendered (0 = never): buffer age is the difference.
    frame_no: u64,
    image_frame: Vec<u64>,
    /// Frame handed to the window system whose frame callback has not arrived.
    pending: Option<Pending>,
    /// Host vblank phase and period from presentation feedback.
    last_presented: Option<Ns>,
    period_ns: u64,
    stats: Arc<ThreadStats>,
    counts: OutCounts,
    acquire: Arc<crate::gpu::swapchain::AcquireStats>,
    /// The Stage asked for a target and there was none: the next acquisition wakes it (DR-59).
    awaiting: bool,
    /// Events of the present thread taken by `acquire` before `poll` could turn them into host
    /// events.
    later: Vec<PresentEvt>,
    /// A frame was handed to the present thread and its present call may not have been made yet:
    /// cleared by the acquisition that follows a present, or by its refusal (DS-124).
    in_present: bool,
}

/// What the Stage read of the parent connection (DR-59): batches read when it woke, and the
/// events of the tap's and the seat's queues among them.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
struct ParentCounts {
    reads: u64,
    events: u64,
    tap_events: u64,
    seat_events: u64,
}

/// What the host compositor did with the frames of one window.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
struct OutCounts {
    presented_calls: u64,
    /// Frame callbacks: the host compositor took the frame.
    latched: u64,
    /// Presentation feedback: the frame reached the screen.
    shown: u64,
    /// Presentation feedback: the frame was replaced or never shown.
    discarded: u64,
    /// No frame callback within a second: the window was not being shown.
    latch_timeouts: u64,
    refused: u64,
}

/// Facts about the nested host, for reports.
#[derive(Clone, Debug, serde::Serialize)]
pub struct NestedInfo {
    pub present_mode: String,
    pub swapchain_images: u32,
    pub presentation_feedback: bool,
    pub fullscreen: bool,
    /// Input comes from the host's own seat (else from the toolkit's typed characters).
    pub seat: bool,
}

/// Windows with swapchains in the running Wayland compositor.
pub struct NestedHost {
    outs: Vec<Out>,
    seat: Option<SeatReader>,
    /// Each window's surface on the toolkit's connection, for the parent's pointer lock.
    surface_taps: Vec<crate::gpu::wsi::SurfaceTap>,
    /// Per window, whether a program's own cursor image is its cursor now (DR-47).
    custom_cursor: Vec<bool>,
    /// The newest keymap from the seat, until the Stage takes it.
    keymap: Option<String>,
    /// The tap's queue, dispatched on the Stage (DR-59).
    tap: WaylandTap,
    /// The connection's read guard, held only while the Stage is blocked.
    read_guard: Option<wayland_client::backend::ReadEventsGuard>,
    /// The seat's and the tap's events dispatched and not yet turned into host events.
    seat_events: Vec<SeatEvent>,
    wl_events: Vec<WlEvent>,
    parent: ParentCounts,
    /// Wake of the Stage for the present threads' events it waits for (armed while it awaits a
    /// target; fired always for a refused frame, a new swapchain, a lost surface).
    wake: Arc<Wake>,
    /// One-shot timer for frames the host compositor never acknowledges.
    timer: OwnedFd,
    descs: Vec<OutputDesc>,
    format: TargetFormat,
    pub info: NestedInfo,
    pub helper_stats: Vec<(String, Arc<ThreadStats>)>,
    app: App,
    event_loop: EventLoop<()>,
    /// The parent events made on purpose for measurements (`NestedOptions::parent_noise_hz`).
    noise: Option<(Arc<std::sync::atomic::AtomicBool>, JoinHandle<()>)>,
    /// Whether the windows are on the user's desktop (DS-124).
    shown: Visibility,
    /// `Hiding`: the Stage was told in an earlier `poll` that no output can present.
    hide_told: bool,
    /// Events for the next `poll` that no source announces (`set_shown`'s, a frame refused while
    /// hidden).
    queued: Vec<HostEvent>,
    /// The activation token given with "show", used once the windows are mapped again.
    activation: Option<String>,
    /// A present thread reported its surface gone: nothing can be hidden or shown any more.
    lost: bool,
    /// A dead parent socket stays readable forever. Leave the Stage loop on this turn.
    disconnected: bool,
}

impl std::fmt::Debug for NestedHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NestedHost")
            .field("outputs", &self.descs)
            .field("info", &self.info)
            .finish()
    }
}

fn platform(e: impl std::fmt::Display) -> GpuError {
    GpuError::Platform(e.to_string())
}

fn pump_parent(event_loop: &mut EventLoop<()>, app: &mut App) -> GpuResult<()> {
    match event_loop.pump_app_events(None, app) {
        PumpStatus::Continue => Ok(()),
        PumpStatus::Exit(code) => Err(platform(format!(
            "nested Wayland event loop exited ({code})"
        ))),
    }
}

impl NestedHost {
    /// Opens the windows, creates their swapchains and starts their present threads. Must run
    /// on the thread that will run the Stage.
    pub fn new(gpu: &Gpu, opts: NestedOptions) -> GpuResult<NestedHost> {
        let mut builder = EventLoop::builder();
        builder.with_wayland().with_any_thread(true);
        let mut event_loop = builder.build().map_err(platform)?;
        let mut app = App {
            opts: opts.clone(),
            windows: Vec::new(),
            events: Vec::new(),
            error: None,
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while app.windows.len() < opts.outputs.max(1)
            && app.error.is_none()
            && std::time::Instant::now() < deadline
        {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                std::time::Instant::now() + Duration::from_millis(20),
            ));
            pump_parent(&mut event_loop, &mut app)?;
        }
        if let Some(e) = app.error.take() {
            return Err(platform(e));
        }
        if app.windows.len() < opts.outputs.max(1) {
            return Err(platform("the window toolkit did not create the windows"));
        }
        for _ in 0..10 {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                std::time::Instant::now() + Duration::from_millis(20),
            ));
            pump_parent(&mut event_loop, &mut app)?;
        }
        event_loop.set_control_flow(ControlFlow::Poll);
        app.events.clear();

        let wake = Wake::eventfd().map_err(platform)?;
        let timer = timerfd_create(
            TimerfdClockId::Monotonic,
            TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
        )
        .map_err(platform)?;
        let first = WaylandWindow::of(app.windows[0].clone())?;
        let tap = WaylandTap::new(&first)?;
        let has_presentation = tap.has_presentation_clock();

        let mut outs = Vec::new();
        let mut surface_taps = Vec::new();
        let mut descs = Vec::new();
        let mut helper_stats = Vec::new();
        let mut format = None;
        let mut info = NestedInfo {
            present_mode: String::new(),
            swapchain_images: 0,
            presentation_feedback: has_presentation,
            fullscreen: opts.fullscreen,
            seat: false,
        };
        for (i, window) in app.windows.iter().enumerate() {
            let ww = WaylandWindow::of(window.clone())?;
            let size = window.inner_size();
            let swapchain = Swapchain::new(gpu, ww.clone(), size.width.max(1), size.height.max(1))?;
            let sc = swapchain.info();
            if *format.get_or_insert(sc.format) != sc.format {
                return Err(GpuError::Missing(
                    "one swapchain format for all windows".into(),
                ));
            }
            info.present_mode = sc.present_mode.clone();
            info.swapchain_images = sc.images;
            let period_ns = window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz())
                .filter(|&mhz| mhz > 0)
                .map_or(16_666_667, |mhz| 1_000_000_000_000u64 / mhz as u64);
            descs.push(window_output(
                i,
                [sc.width, sc.height],
                period_ns,
                window.scale_factor() as f32,
                has_presentation,
            ));
            let surface_tap = tap.surface(&ww, i)?;
            surface_taps.push(surface_tap.clone());
            let stats = ThreadStats::new();
            let (evt_tx, rx) = mailbox::<PresentEvt>(64, None);
            let (start_tx, start_rx) = std::sync::mpsc::channel::<PresentLinks>();
            let thread_stats = stats.clone();
            let join = std::thread::Builder::new()
                .name(format!("present{i}"))
                .spawn(move || {
                    if let Ok(links) = start_rx.recv() {
                        present_thread(swapchain, surface_tap, links, thread_stats);
                    }
                })
                .map_err(platform)?;
            let present_wake = Wake::for_thread(join.thread().clone());
            let (tx, cmd_rx) = mailbox::<PresentCmd>(64, Some(present_wake.clone()));
            let acquire = Arc::new(crate::gpu::swapchain::AcquireStats::default());
            start_tx
                .send(PresentLinks {
                    wake: present_wake,
                    rx: cmd_rx,
                    tx: evt_tx,
                    stage: wake.clone(),
                    acquire: acquire.clone(),
                })
                .map_err(|_| platform("present thread did not start"))?;
            helper_stats.push((format!("present{i}"), stats.clone()));
            outs.push(Out {
                tx,
                rx,
                join: Some(join),
                acquired: None,
                generation: 0,
                frame_no: 0,
                image_frame: vec![0; sc.images as usize],
                pending: None,
                last_presented: None,
                period_ns,
                stats,
                counts: OutCounts::default(),
                acquire,
                awaiting: false,
                later: Vec::new(),
                in_present: false,
            });
        }

        let surfaces: Vec<usize> = app
            .windows
            .iter()
            .map(|w| match w.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Wayland(h)) => h.surface.as_ptr() as usize,
                _ => 0,
            })
            .collect();
        let mut seat_events = Vec::new();
        let seat = SeatReader::start(tap.connection(), surfaces, &mut seat_events).ok();
        info.seat = seat.is_some();

        let noise = if opts.parent_noise_hz > 0 {
            tap.noise(opts.parent_noise_hz).ok()
        } else {
            None
        };
        let custom_cursor = vec![false; surface_taps.len()];
        Ok(NestedHost {
            outs,
            seat,
            surface_taps,
            custom_cursor,
            keymap: None,
            tap,
            read_guard: None,
            seat_events,
            wl_events: Vec::new(),
            parent: ParentCounts::default(),
            wake,
            timer,
            descs,
            format: format.unwrap_or(crate::gpu::target::SDR_TARGET),
            info,
            helper_stats,
            app,
            event_loop,
            noise,
            shown: Visibility::Shown,
            hide_told: false,
            queued: Vec::new(),
            activation: None,
            lost: false,
            disconnected: false,
        })
    }

    fn dispatch_parent(&mut self) -> (usize, usize) {
        if self.disconnected {
            return (0, 0);
        }
        let seat = self
            .seat
            .as_mut()
            .map_or(0, |s| s.dispatch(&mut self.seat_events));
        let tap = self.tap.dispatch(&mut self.wl_events);
        self.disconnected = self.tap.disconnected();
        (seat, tap)
    }

    /// The present thread's events for output `o` (sent without a wake, DR-59): an acquired image
    /// is taken here; the rest wait in `later` for `poll`. Returns whether an image was taken.
    fn take_present(&mut self, o: OutputId) -> bool {
        let Some(out) = self.outs.get_mut(o) else {
            return false;
        };
        let mut took = false;
        while let Some(ev) = out.rx.recv() {
            match ev {
                PresentEvt::Acquired {
                    target,
                    wait,
                    generation,
                } if generation >= out.generation => {
                    out.generation = generation;
                    out.acquired = Some((target, wait));
                    out.in_present = false;
                    took = true;
                }
                PresentEvt::Acquired { .. } => {}
                other => out.later.push(other),
            }
        }
        took
    }

    /// Outputs that wait for an image are woken by the next acquisition: armed, then looked at
    /// again, so an image sent in between is not missed.
    fn await_targets(&mut self) {
        if !self.outs.iter().any(|o| o.awaiting && o.acquired.is_none()) {
            return;
        }
        self.wake.arm();
        for o in 0..self.outs.len() {
            if self.outs[o].awaiting && self.outs[o].acquired.is_none() && self.take_present(o) {
                self.wake.disarm();
            }
        }
    }

    fn arm_timeout(&self) {
        let earliest = self
            .outs
            .iter()
            .filter_map(|o| o.pending.as_ref().map(|p| p.since + LATCH_TIMEOUT_NS))
            .min();
        let at = earliest.unwrap_or(0);
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec {
                tv_sec: (at / NS_PER_SEC) as i64,
                tv_nsec: (at % NS_PER_SEC) as i64,
            },
        };
        let _ = timerfd_settime(&self.timer, TimerfdTimerFlags::ABSTIME, &spec);
    }

    /// `Hiding`: unmaps every window once the Stage has been told and no present is on its way
    /// (DS-124). Until then the present threads' next acquisitions wake the Stage (`awaiting`).
    fn unmap_when_drained(&mut self) {
        if self.shown != Visibility::Hiding || !self.hide_told {
            return;
        }
        if self.outs.iter().any(|o| o.in_present) {
            for out in self.outs.iter_mut().filter(|o| o.in_present) {
                out.awaiting = true;
            }
            return;
        }
        for tap in &self.surface_taps {
            tap.unmap();
        }
        self.shown = Visibility::Hidden;
    }

    /// One more round trip came back while the windows are mapped again (DS-124): after
    /// [`REMAP_ROUND_TRIPS`] of them the outputs can present, and the token given with "show"
    /// asks the parent to bring the first window to the user.
    fn remap_round_trip(&mut self, events: &mut Vec<HostEvent>) {
        let Visibility::Remapping { round_trips } = self.shown else {
            return;
        };
        if round_trips + 1 < REMAP_ROUND_TRIPS {
            self.shown = Visibility::Remapping {
                round_trips: round_trips + 1,
            };
            self.tap.sync(crate::gpu::wsi::FrameTag {
                output: crate::gpu::wsi::REMAP_OUTPUT,
                serial: 0,
            });
            return;
        }
        self.shown = Visibility::Shown;
        for o in 0..self.outs.len() {
            events.push(HostEvent::Presentable {
                output: o,
                presentable: true,
            });
        }
        if let (Some(token), Some(first)) = (self.activation.take(), self.surface_taps.first()) {
            self.tap.activate(&token, first.wl_surface());
        }
    }
}

impl Host for NestedHost {
    fn offer_clipboard(&mut self, id: u32, mimes: &[Box<str>]) {
        if let Some(seat) = self.seat.as_mut() {
            seat.offer_clipboard(id, mimes);
        }
    }

    fn clipboard_event(&mut self) -> Option<super::ClipboardEvent> {
        self.seat.as_mut()?.clipboard_event()
    }

    fn read_clipboard(&mut self, ticket: u64, mime: &str) -> bool {
        self.seat
            .as_mut()
            .is_some_and(|seat| seat.read_clipboard(ticket, mime))
    }

    fn outputs(&self) -> &[OutputDesc] {
        &self.descs
    }

    /// A program inside constrains the pointer on output `o`'s window: the parent's pointer is
    /// constrained there too (`zwp_pointer_constraints_v1`) — locked, so its cursor stays and only
    /// relative motion comes (DS-39), or confined to the program's region on the window, in the
    /// window's logical px, rounded inwards (DS-40).
    fn set_pointer_constraint(
        &mut self,
        o: OutputId,
        constraint: Option<super::HostConstraint<'_>>,
    ) {
        let Some(seat) = &self.seat else {
            return;
        };
        let surface = self.surface_taps.get(o).map(|t| t.wl_surface());
        let scale = self
            .descs
            .get(o)
            .map_or(1.0, |d| f64::from(d.scale).max(1e-3));
        let parent = match (constraint, surface) {
            (Some(super::HostConstraint::Lock), Some(s)) => Some((s, ParentConstraint::Lock)),
            (Some(super::HostConstraint::Confine(rects)), Some(s)) => {
                Some((s, ParentConstraint::Confine(logical_rects(rects, scale))))
            }
            _ => None,
        };
        seat.constrain(parent);
    }

    /// The parent compositor draws this window's cursor: the shape, or none, through the window
    /// toolkit (the cursor-shape protocol where the parent offers it, else the cursor theme).
    fn set_cursor_shape(&mut self, o: OutputId, shape: Option<lince_wire::CursorShape>) {
        let Some(window) = self.app.windows.get(o) else {
            return;
        };
        if let Some(c) = self.custom_cursor.get_mut(o) {
            *c = false;
        }
        match shape {
            None => window.set_cursor_visible(false),
            Some(s) => {
                window.set_cursor(cursor_icon(s));
                window.set_cursor_visible(true);
            }
        }
    }

    /// A program's own cursor image (DR-47) becomes the window's cursor through the toolkit's
    /// custom cursor: a `wl_shm` buffer on the toolkit's cursor surface, set with
    /// `wl_pointer.set_cursor`, the hotspot divided by the parent's scale (a viewport for a
    /// fractional one). The toolkit stays the only party that sets this window's cursor, and
    /// applies it again at each enter. `None`: nothing; the shape that follows replaces it.
    fn set_cursor_image(&mut self, o: OutputId, image: Option<&super::CursorImage>) {
        let (Some(window), Some(shown)) = (self.app.windows.get(o), self.custom_cursor.get_mut(o))
        else {
            return;
        };
        let Some(image) = image else {
            *shown = false;
            return;
        };
        match custom_cursor(image) {
            Some(source) => window.set_cursor(self.event_loop.create_custom_cursor(source)),
            None => window.set_cursor(winit::window::CursorIcon::Default),
        }
        if !*shown {
            window.set_cursor_visible(true);
            *shown = true;
        }
        if let Some(t) = self.surface_taps.get(o) {
            t.flush();
        }
    }

    /// Before the Stage blocks (DR-59): events another reader of the connection (a present
    /// thread's WSI) queued since the Stage's last read are dispatched, and handled at once if
    /// there are any; otherwise the connection's read guard is held for the wait.
    fn before_block(&mut self) -> bool {
        let mut queued = !self.seat_events.is_empty() || !self.wl_events.is_empty();
        queued |= !self.queued.is_empty()
            || (self.shown == Visibility::Hiding
                && self.hide_told
                && !self.outs.iter().any(|o| o.in_present));
        let (seat, tap) = self.dispatch_parent();
        if self.disconnected || queued || seat > 0 || tap > 0 {
            return true;
        }
        match self.tap.prepare_read() {
            Some(guard) => {
                self.read_guard = Some(guard);
                false
            }
            None => true,
        }
    }

    /// The Stage woke: the parent's socket is read if it is readable (bit 0, `sources`' first),
    /// else the guard is dropped so that another reader may read. While the guard was held no
    /// read could complete elsewhere, so what made the socket readable is all still there.
    fn after_wake(&mut self, ready: u32) {
        let Some(guard) = self.read_guard.take() else {
            return;
        };
        if ready & 1 != 0 {
            self.parent.reads += 1;
            match guard.read() {
                Ok(n) => self.parent.events += n as u64,
                Err(_) => self.disconnected = self.tap.disconnected(),
            }
        }
    }

    /// The parent connection's socket first (`after_wake` reads it when its bit is set), the
    /// timeout timer, the present threads' wake and clipboard reads. The toolkit's own fd is absent:
    /// the toolkit is pumped after each read (DR-59).
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        let mut fds = vec![self.tap.poll_fd(), self.timer.as_fd()];
        if let Some(fd) = self.wake.fd() {
            fds.push(fd);
        }
        if let Some(fd) = self.seat.as_ref().and_then(SeatReader::clipboard_fd) {
            fds.push(fd);
        }
        fds
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        vec![self.format]
    }

    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget> {
        self.take_present(o);
        if self.outs.get(o)?.acquired.is_none() {
            self.outs[o].awaiting = true;
            self.await_targets();
        }
        let out = self.outs.get_mut(o)?;
        let (mut image, wait) = out.acquired?;
        out.awaiting = false;
        let last = out
            .image_frame
            .get(image.index as usize)
            .copied()
            .unwrap_or(0);
        let age = if last == 0 {
            0
        } else {
            out.frame_no + 1 - last
        };
        image.age = if age > u8::MAX as u64 { 0 } else { age as u8 };
        Some(AcquiredTarget {
            image,
            wait: Some(wait),
        })
    }

    fn present(&mut self, o: OutputId, frame: PresentInfo, damage: &Region, _cursor: CursorUpdate) {
        let Some(out) = self.outs.get_mut(o) else {
            return;
        };
        let Some(wait) = frame.present_wait else {
            return;
        };
        if matches!(
            self.shown,
            Visibility::Hidden | Visibility::Remapping { .. }
        ) {
            out.counts.refused += 1;
            self.queued.push(HostEvent::Discarded {
                output: o,
                serial: frame.serial,
            });
            return;
        }
        out.in_present = true;
        out.acquired = None;
        out.frame_no += 1;
        if let Some(slot) = out.image_frame.get_mut(frame.target.index as usize) {
            *slot = out.frame_no;
        }
        let bounds = crate::geom::IRect::from_size(frame.target.width, frame.target.height);
        let (rects, count) = if damage.is_full() {
            ([crate::geom::IRect::default(); 4], 0)
        } else {
            damage.scissors(bounds)
        };
        out.tx.send(PresentCmd::Present {
            index: frame.target.index,
            serial: frame.serial,
            wait,
            damage: rects,
            damage_count: count as u8,
        });
        out.counts.presented_calls += 1;
        out.pending = Some(Pending {
            serial: frame.serial,
            since: now_ns(),
        });
        self.arm_timeout();
    }

    fn frame_completed(&mut self, _o: OutputId, _serial: u64, _t_done: Ns) {}

    /// Closing to the tray and coming back (DS-124).
    ///
    /// With the gate of unvalidated GPU paths open (`window-unmap`): hiding tells the Stage that
    /// no output can present, waits for the presents on their way and unmaps the windows (a
    /// commit with no buffer; the swapchains stay); showing asks the parent to map them again and
    /// lets the Stage present after [`REMAP_ROUND_TRIPS`] round trips.
    ///
    /// With the gate closed, the plain way: hiding asks the parent to minimise the windows (a
    /// parent without minimised windows leaves them where they are) and the Stage goes on
    /// presenting; showing passes the desktop's activation token on, or asks for the user's
    /// attention where there is none.
    fn set_shown(&mut self, shown: bool, token: Option<&str>) -> super::Shown {
        if self.lost {
            return super::Shown::Unsupported;
        }
        let unmap = lince_wire::unvalidated::allows(lince_wire::unvalidated::path::WINDOW_UNMAP);
        match (shown, self.shown) {
            (false, Visibility::Shown) if unmap => {
                self.shown = Visibility::Hiding;
                self.hide_told = false;
                for o in 0..self.outs.len() {
                    self.queued.push(HostEvent::Presentable {
                        output: o,
                        presentable: false,
                    });
                }
                super::Shown::Done
            }
            (false, Visibility::Remapping { .. }) => {
                self.shown = Visibility::Hidden;
                self.activation = None;
                super::Shown::Done
            }
            (false, Visibility::Hiding | Visibility::Hidden) => super::Shown::Done,
            (false, Visibility::Shown) => {
                for window in &self.app.windows {
                    window.set_minimized(true);
                }
                self.tap.flush();
                super::Shown::Asked
            }
            (true, Visibility::Hidden) => {
                for (i, tap) in self.surface_taps.iter().enumerate() {
                    if let Some(window) = self.app.windows.get(i) {
                        window.set_title(&window_title(i));
                    }
                    tap.remap();
                }
                self.activation = token.map(str::to_owned);
                self.shown = Visibility::Remapping { round_trips: 0 };
                self.tap.sync(crate::gpu::wsi::FrameTag {
                    output: crate::gpu::wsi::REMAP_OUTPUT,
                    serial: 0,
                });
                super::Shown::Done
            }
            (true, Visibility::Hiding) => {
                self.shown = Visibility::Shown;
                for o in 0..self.outs.len() {
                    self.queued.push(HostEvent::Presentable {
                        output: o,
                        presentable: true,
                    });
                }
                super::Shown::Done
            }
            (true, Visibility::Remapping { .. }) => super::Shown::Done,
            (true, Visibility::Shown) => {
                let activated = match (token, self.surface_taps.first()) {
                    (Some(token), Some(first)) => self.tap.activate(token, first.wl_surface()),
                    _ => false,
                };
                if !activated && let Some(window) = self.app.windows.first() {
                    window.request_user_attention(Some(
                        winit::window::UserAttentionType::Informational,
                    ));
                    self.tap.flush();
                }
                super::Shown::Asked
            }
        }
    }

    fn take_keymap(&mut self) -> Option<String> {
        self.keymap.take()
    }

    fn helper_threads(&self) -> Vec<(String, Arc<ThreadStats>)> {
        self.helper_stats.clone()
    }

    fn describe(&self) -> serde_json::Value {
        serde_json::to_value(&self.info).unwrap_or(serde_json::Value::Null)
    }

    fn stats(&self) -> serde_json::Value {
        let outputs: Vec<serde_json::Value> = self
            .outs
            .iter()
            .map(|o| {
                let mut v = serde_json::to_value(o.counts).unwrap_or(serde_json::Value::Null);
                if let Some(m) = v.as_object_mut() {
                    m.insert("acquire".into(), o.acquire.summary());
                }
                v
            })
            .collect();
        serde_json::json!({ "outputs": outputs, "parent_noise_hz": self.app.opts.parent_noise_hz, "parent": self.parent })
    }

    fn disconnected(&self) -> bool {
        self.disconnected
    }

    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        let (seat, tap) = self.dispatch_parent();
        self.parent.seat_events += seat as u64;
        self.parent.tap_events += tap as u64;
        if self.disconnected || pump_parent(&mut self.event_loop, &mut self.app).is_err() {
            self.disconnected = true;
            return;
        }
        let told_before = self.hide_told;
        events.append(&mut self.queued);
        self.hide_told = self.shown == Visibility::Hiding;
        for ev in self.app.events.drain(..) {
            match ev {
                AppEvent::Close => events.push(HostEvent::Close),
                AppEvent::Key(code) if self.seat.is_none() => events.push(HostEvent::Input {
                    class: InputClass::Key,
                    code,
                    t_dev: now,
                }),
                AppEvent::Key(_) => {}
                AppEvent::Rescaled(i, scale) => events.extend(rescale(&mut self.descs, i, scale)),
                AppEvent::Resized(i, w, h) => {
                    if let Some(out) = self.outs.get_mut(i)
                        && (w, h) != (self.descs[i].width, self.descs[i].height)
                        && w > 0
                        && h > 0
                    {
                        out.tx.send(PresentCmd::Resize {
                            width: w,
                            height: h,
                        });
                    }
                }
            }
        }
        self.wake.drain();
        if let Some(seat) = &self.seat {
            seat.drain_clipboard_wake();
        }
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.timer, &mut buf);

        for ev in std::mem::take(&mut self.seat_events) {
            match ev {
                SeatEvent::Keymap(text) => {
                    self.keymap = Some(text);
                    events.push(HostEvent::Keymap);
                }
                SeatEvent::Key { code, pressed, t } => events.push(HostEvent::Key {
                    code,
                    pressed,
                    t_dev: t,
                }),
                SeatEvent::Modifiers { masks } => events.push(HostEvent::Modifiers { masks }),
                SeatEvent::Repeat { rate_hz, delay_ms } => {
                    events.push(HostEvent::Repeat { rate_hz, delay_ms })
                }
                SeatEvent::KeyboardLeft => events.push(HostEvent::KeyboardLeft),
                SeatEvent::Pointer {
                    output,
                    pos,
                    kind,
                    t,
                } => {
                    let scale = self.descs.get(output).map_or(1.0, |d| f64::from(d.scale));
                    events.push(HostEvent::Pointer {
                        output,
                        pos: [pos[0] * scale, pos[1] * scale],
                        kind,
                        t_dev: t,
                    });
                }
                SeatEvent::Touch {
                    output,
                    id,
                    phase,
                    pos,
                    t,
                } => {
                    let scale = self.descs.get(output).map_or(1.0, |d| f64::from(d.scale));
                    events.push(HostEvent::Touch {
                        output,
                        id,
                        phase,
                        pos: [pos[0] * scale, pos[1] * scale],
                        t_dev: t,
                    });
                }
                SeatEvent::TouchFrame => events.push(HostEvent::TouchFrame),
            }
        }

        for (o, out) in self.outs.iter_mut().enumerate() {
            let mut later = std::mem::take(&mut out.later);
            while let Some(ev) = out.rx.recv() {
                later.push(ev);
            }
            for ev in later.drain(..) {
                match ev {
                    PresentEvt::Acquired {
                        target,
                        wait,
                        generation,
                    } => {
                        if generation >= out.generation {
                            out.generation = generation;
                            out.acquired = Some((target, wait));
                            out.awaiting = false;
                            out.in_present = false;
                            events.push(HostEvent::TargetReady { output: o });
                        }
                    }
                    PresentEvt::Queued { serial, ok, .. } => {
                        if !ok {
                            if out.pending.as_ref().is_some_and(|p| p.serial == serial) {
                                out.pending = None;
                            }
                            out.in_present = false;
                            out.counts.refused += 1;
                            events.push(HostEvent::Discarded { output: o, serial });
                        }
                    }
                    PresentEvt::Recreated {
                        width,
                        height,
                        generation,
                    } => {
                        out.generation = generation;
                        out.acquired = None;
                        out.image_frame.iter_mut().for_each(|f| *f = 0);
                        self.descs[o].width = width;
                        self.descs[o].height = height;
                        events.push(HostEvent::Resized {
                            output: o,
                            width,
                            height,
                        });
                    }
                    PresentEvt::Lost => {
                        self.lost = true;
                        out.in_present = false;
                        events.push(HostEvent::Close);
                    }
                }
            }
            out.later = later;
        }

        for ev in std::mem::take(&mut self.wl_events) {
            match ev {
                WlEvent::Latched { tag, .. } if tag.output == crate::gpu::wsi::REMAP_OUTPUT => {
                    self.remap_round_trip(events)
                }
                WlEvent::Latched { tag, t } => {
                    let Some(out) = self.outs.get_mut(tag.output) else {
                        continue;
                    };
                    if out.pending.as_ref().is_some_and(|p| p.serial == tag.serial) {
                        out.pending = None;
                    }
                    out.counts.latched += 1;
                    let ts = match out.last_presented {
                        Some(v) if t >= v => {
                            v + ((t - v + out.period_ns / 2) / out.period_ns) * out.period_ns
                        }
                        _ => t,
                    };
                    events.push(HostEvent::Flip {
                        output: tag.output,
                        serial: tag.serial,
                        ts,
                    });
                }
                WlEvent::Presented {
                    tag,
                    ts,
                    refresh_ns,
                    seq,
                } => {
                    if let Some(out) = self.outs.get_mut(tag.output) {
                        out.counts.shown += 1;
                        out.last_presented = Some(ts);
                        if refresh_ns > 1_000_000 {
                            out.period_ns = refresh_ns as u64;
                        }
                    }
                    events.push(HostEvent::Presented {
                        output: tag.output,
                        serial: tag.serial,
                        ts,
                        seq,
                    });
                }
                WlEvent::Discarded { tag } => {
                    if let Some(out) = self.outs.get_mut(tag.output) {
                        out.counts.discarded += 1;
                    }
                }
            }
        }

        for (o, out) in self.outs.iter_mut().enumerate() {
            if let Some(p) = &out.pending
                && now >= p.since + LATCH_TIMEOUT_NS
            {
                events.push(HostEvent::Discarded {
                    output: o,
                    serial: p.serial,
                });
                out.counts.latch_timeouts += 1;
                out.pending = None;
            }
        }
        self.arm_timeout();
        if told_before {
            self.unmap_when_drained();
        }
        self.await_targets();
    }
}

impl Drop for NestedHost {
    fn drop(&mut self) {
        for out in &mut self.outs {
            out.tx.send(PresentCmd::Stop);
        }
        for out in &mut self.outs {
            if let Some(j) = out.join.take() {
                let _ = j.join();
            }
            let _ = &out.stats;
        }
        if let Some((stop, join)) = self.noise.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = join.join();
        }
        drop(self.read_guard.take());
        drop(self.seat.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_separate_presentation_feedback_adds_a_period_after_flip() {
        let period = 16_666_667;
        let feedback = window_output(0, [1920, 1080], period, 1., true);
        assert!(feedback.reports_presentation);
        assert_eq!(feedback.present_latency_ns, period);
        let callback = window_output(0, [1920, 1080], period, 1., false);
        assert!(!callback.reports_presentation);
        assert_eq!(callback.present_latency_ns, 0);
    }

    #[test]
    fn a_new_scale_from_the_parent_tells_the_stage_its_output_changed() {
        let desc = |i| window_output(i, [1920, 1080], 16_666_667, 1., true);
        let mut descs = vec![desc(0), desc(1)];
        assert!(matches!(
            rescale(&mut descs, 1, 1.5),
            Some(HostEvent::OutputChanged { output: 1 })
        ));
        assert_eq!(descs[1].scale, 1.5, "the description takes the new scale");
        assert_eq!(
            (descs[1].width, descs[1].height),
            (1_920, 1_080),
            "the size changes with the swapchain, not here"
        );
        assert_eq!(descs[0].scale, 1.0, "the other window keeps its own");
        assert!(rescale(&mut descs, 1, 1.5).is_none(), "the scale it had");
        assert!(rescale(&mut descs, 2, 2.0).is_none(), "no such window");
        assert!(rescale(&mut descs, 0, 0.0).is_none());
        assert!(rescale(&mut descs, 0, f64::NAN).is_none());
        assert_eq!(descs[0].scale, 1.0);
    }

    #[test]
    fn a_premultiplied_cursor_becomes_straight_rgba() {
        let rgba = straight_rgba(&[0xFFFF_0000, 0x8000_0000, 0x4040_4040, 0x0000_0000]);
        assert_eq!(
            rgba,
            [255, 0, 0, 255, 0, 0, 0, 128, 255, 255, 255, 64, 0, 0, 0, 0]
        );
    }

    #[test]
    fn the_toolkits_cursor_keeps_its_hotspot_inside_and_refuses_what_it_cannot_take() {
        let image = |w: u32, h: u32, hotspot: [i32; 2]| super::super::CursorImage {
            width: w,
            height: h,
            hotspot,
            argb: vec![0xFF00_0000; (w * h) as usize].into(),
        };
        assert!(custom_cursor(&image(4, 4, [1, 2])).is_some());
        assert!(custom_cursor(&image(4, 4, [9, -3])).is_some());
        assert!(custom_cursor(&image(70_000, 1, [0, 0])).is_none());
    }
}
