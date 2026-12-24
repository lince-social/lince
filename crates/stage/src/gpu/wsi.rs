use super::{Gpu, GpuError, GpuResult, VkCtx};
use crate::time::{NS_PER_SEC, Ns, now_ns, real_ns};
use ash::vk;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use rustix::time::{ClockId, clock_gettime};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;
use wayland_backend::sys::client::{Backend, ObjectId};
use wayland_client::protocol::{wl_callback, wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1;
use winit::window::Window;

#[derive(Clone)]
pub struct WaylandWindow {
    window: Arc<Window>,
    display: NonNull<c_void>,
    surface: NonNull<c_void>,
}

// SAFETY: the pointers are libwayland objects, which may be used from any thread (libwayland
// serialises access internally); the window they belong to is kept alive by the `Arc`.
unsafe impl Send for WaylandWindow {}
// SAFETY: as above; no interior mutation through `&WaylandWindow`.
unsafe impl Sync for WaylandWindow {}

impl std::fmt::Debug for WaylandWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaylandWindow")
            .field("id", &self.window.id())
            .finish()
    }
}

impl WaylandWindow {
    pub fn of(window: Arc<Window>) -> GpuResult<WaylandWindow> {
        let display = match window.display_handle().map(|h| h.as_raw()) {
            Ok(RawDisplayHandle::Wayland(h)) => h.display,
            _ => {
                return Err(GpuError::Platform(
                    "the window is not on a Wayland display".into(),
                ));
            }
        };
        let surface = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Wayland(h)) => h.surface,
            _ => {
                return Err(GpuError::Platform(
                    "the window has no Wayland surface".into(),
                ));
            }
        };
        Ok(WaylandWindow {
            window,
            display,
            surface,
        })
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub(crate) fn create_surface(&self, gpu: &Gpu) -> GpuResult<vk::SurfaceKHR> {
        let Some(ext) = gpu.shared.wayland_ext.as_ref() else {
            return Err(GpuError::Missing(
                "device created without window-system extensions".into(),
            ));
        };
        let info = vk::WaylandSurfaceCreateInfoKHR::default()
            .display(self.display.as_ptr())
            .surface(self.surface.as_ptr());
        // SAFETY: `display` and `surface` are the live wl_display and wl_surface of `window`,
        // which this value keeps alive; the surface is destroyed by its swapchain owner before
        // the last `WaylandWindow` clone it holds is dropped.
        unsafe { ext.create_wayland_surface(&info, None) }.ctx("vkCreateWaylandSurfaceKHR")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTag {
    pub output: usize,
    pub serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WlEvent {
    Latched { tag: FrameTag, t: Ns },
    Presented {
        tag: FrameTag,
        ts: Ns,
        refresh_ns: u32,
        seq: Option<u64>,
    },
    Discarded { tag: FrameTag },
}

#[derive(Debug, Default)]
pub struct WlState {
    pub events: Vec<WlEvent>,
    presentation: Option<wp_presentation::WpPresentation>,
    pub clock_id: Option<u32>,
    activation: Option<xdg_activation_v1::XdgActivationV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresentationClock {
    Monotonic,
    Raw,
}

impl PresentationClock {
    fn from_id(id: Option<u32>) -> Option<Self> {
        match id? {
            id if id == ClockId::Monotonic as u32 => Some(Self::Monotonic),
            id if id == ClockId::MonotonicRaw as u32 => Some(Self::Raw),
            _ => None,
        }
    }

    fn timestamp(self, ts: Ns, sample: impl FnOnce() -> (Ns, Ns)) -> Ns {
        match self {
            Self::Monotonic => ts,
            Self::Raw => {
                let (raw, monotonic) = sample();
                monotonic.saturating_sub(raw.saturating_sub(ts))
            }
        }
    }
}

fn raw_and_monotonic() -> (Ns, Ns) {
    let raw = clock_gettime(ClockId::MonotonicRaw);
    let monotonic = real_ns();
    (raw.tv_sec as Ns * NS_PER_SEC + raw.tv_nsec as Ns, monotonic)
}

impl Dispatch<wl_registry::WlRegistry, ()> for WlState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            if interface == "wp_presentation" && state.presentation.is_none() {
                state.presentation =
                    Some(registry.bind::<wp_presentation::WpPresentation, _, _>(name, 1, qh, ()));
            } else if interface == "xdg_activation_v1" && state.activation.is_none() {
                state.activation = Some(registry.bind::<xdg_activation_v1::XdgActivationV1, _, _>(
                    name,
                    1,
                    qh,
                    (),
                ));
            }
        }
    }
}

impl Dispatch<xdg_activation_v1::XdgActivationV1, ()> for WlState {
    fn event(
        _: &mut Self,
        _: &xdg_activation_v1::XdgActivationV1,
        _: xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wp_presentation::WpPresentation, ()> for WlState {
    fn event(
        state: &mut Self,
        _: &wp_presentation::WpPresentation,
        event: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            state.clock_id = Some(clk_id);
        }
    }
}

impl Dispatch<wl_callback::WlCallback, FrameTag> for WlState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        tag: &FrameTag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event
            && tag.output != STOP_OUTPUT
        {
            state.events.push(WlEvent::Latched {
                tag: *tag,
                t: now_ns(),
            });
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, FrameTag> for WlState {
    fn event(
        state: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        tag: &FrameTag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi,
                seq_lo,
                flags,
            } => {
                let secs = ((tv_sec_hi as u64) << 32) | tv_sec_lo as u64;
                let Some(clock) = PresentationClock::from_id(state.clock_id) else {
                    return;
                };
                let ts = clock.timestamp(
                    secs.saturating_mul(NS_PER_SEC)
                        .saturating_add(tv_nsec as u64),
                    raw_and_monotonic,
                );
                let vsync = matches!(flags, wayland_client::WEnum::Value(k) if k.contains(wp_presentation_feedback::Kind::Vsync));
                let seq = vsync.then_some(((seq_hi as u64) << 32) | seq_lo as u64);
                state.events.push(WlEvent::Presented {
                    tag: *tag,
                    ts,
                    refresh_ns: refresh,
                    seq,
                });
            }
            wp_presentation_feedback::Event::Discarded => {
                state.events.push(WlEvent::Discarded { tag: *tag })
            }
            _ => {}
        }
    }
}

pub struct WaylandTap {
    conn: Connection,
    queue: EventQueue<WlState>,
    pub state: WlState,
}

impl std::fmt::Debug for WaylandTap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaylandTap")
            .field("clock_id", &self.state.clock_id)
            .field("has_presentation", &self.state.presentation.is_some())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct SurfaceTap {
    conn: Connection,
    surface: wl_surface::WlSurface,
    presentation: Option<wp_presentation::WpPresentation>,
    qh: QueueHandle<WlState>,
    output: usize,
}

impl SurfaceTap {
    pub fn wl_surface(&self) -> &wl_surface::WlSurface {
        &self.surface
    }
}

const STOP_OUTPUT: usize = usize::MAX;

pub const REMAP_OUTPUT: usize = usize::MAX - 1;

impl WaylandTap {
    pub fn new(window: &WaylandWindow) -> GpuResult<WaylandTap> {
        // SAFETY: `window.display` is the live wl_display of a window that outlives this tap
        // (the nested host joins the tap thread before it drops its windows). A guest backend
        // never closes the display.
        let backend = unsafe { Backend::from_foreign_display(window.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let mut queue = conn.new_event_queue::<WlState>();
        let qh = queue.handle();
        let _registry = conn.display().get_registry(&qh, ());
        let mut state = WlState::default();
        for _ in 0..2 {
            queue
                .roundtrip(&mut state)
                .map_err(|e| GpuError::Platform(format!("wayland roundtrip: {e}")))?;
        }
        Ok(WaylandTap { conn, queue, state })
    }

    fn presentation(&self) -> Option<&wp_presentation::WpPresentation> {
        PresentationClock::from_id(self.state.clock_id)?;
        self.state.presentation.as_ref()
    }

    pub fn has_presentation_clock(&self) -> bool {
        self.presentation().is_some()
    }

    pub fn surface(&self, window: &WaylandWindow, output: usize) -> GpuResult<SurfaceTap> {
        // SAFETY: `window.surface` is the live wl_surface of a window that the caller keeps
        // alive for as long as the returned tap is used; the interface matches.
        let id = unsafe {
            ObjectId::from_ptr(
                wl_surface::WlSurface::interface(),
                window.surface.as_ptr().cast(),
            )
        }
        .map_err(|_| GpuError::Platform("foreign wl_surface".into()))?;
        let surface = wl_surface::WlSurface::from_id(&self.conn, id)
            .map_err(|_| GpuError::Platform("foreign wl_surface".into()))?;
        Ok(SurfaceTap {
            conn: self.conn.clone(),
            surface,
            presentation: self.presentation().cloned(),
            qh: self.queue.handle(),
            output,
        })
    }

    pub fn noise(
        &self,
        hz: u32,
    ) -> std::io::Result<(
        Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<()>,
    )> {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (conn, qh, flag) = (self.conn.clone(), self.queue.handle(), stop.clone());
        let period = std::time::Duration::from_secs_f64(1.0 / f64::from(hz.max(1)));
        let join = std::thread::Builder::new()
            .name("wl-noise".into())
            .spawn(move || {
                let mut next = std::time::Instant::now();
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    next += period;
                    std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()));
                    let _ = conn.display().sync(
                        &qh,
                        FrameTag {
                            output: STOP_OUTPUT,
                            serial: 0,
                        },
                    );
                    let _ = conn.flush();
                }
            })?;
        Ok((stop, join))
    }

    pub fn connection(&self) -> Connection {
        self.conn.clone()
    }

    pub(crate) fn disconnected(&self) -> bool {
        self.conn.backend().last_error().is_some()
    }

    pub fn dispatch(&mut self, out: &mut Vec<WlEvent>) -> usize {
        let _ = self.queue.dispatch_pending(&mut self.state);
        let n = self.state.events.len();
        out.append(&mut self.state.events);
        n
    }

    pub fn prepare_read(&self) -> Option<wayland_client::backend::ReadEventsGuard> {
        self.conn.prepare_read()
    }

    pub fn poll_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(&self.conn)
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }

    pub fn sync(&self, tag: FrameTag) {
        let _ = self.conn.display().sync(&self.queue.handle(), tag);
        let _ = self.conn.flush();
    }

    pub fn activate(&self, token: &str, surface: &wl_surface::WlSurface) -> bool {
        let Some(activation) = &self.state.activation else {
            return false;
        };
        activation.activate(token.to_owned(), surface);
        let _ = self.conn.flush();
        true
    }
}

impl SurfaceTap {
    pub fn before_present(&self, serial: u64) {
        let tag = FrameTag {
            output: self.output,
            serial,
        };
        self.surface.frame(&self.qh, tag);
        if let Some(p) = &self.presentation {
            p.feedback(&self.surface, &self.qh, tag);
        }
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }

    pub fn unmap(&self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        let _ = self.conn.flush();
    }

    pub fn remap(&self) {
        self.surface.commit();
        let _ = self.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_queue_after_parent_eof_is_not_an_idle_connection() {
        let (socket, parent) = std::os::unix::net::UnixStream::pair().unwrap();
        let conn = Connection::from_socket(socket).unwrap();
        let mut tap = WaylandTap {
            queue: conn.new_event_queue(),
            conn,
            state: WlState::default(),
        };
        let mut events = Vec::new();
        assert_eq!(tap.dispatch(&mut events), 0);
        assert!(!tap.disconnected());
        let guard = tap.prepare_read().unwrap();
        drop(parent);
        assert!(guard.read().is_err());
        assert!(tap.disconnected());
        assert_eq!(tap.dispatch(&mut events), 0);
        assert!(tap.disconnected());
    }

    #[test]
    fn presentation_feedback_requires_a_supported_clock() {
        assert_eq!(PresentationClock::from_id(None), None);
        assert_eq!(PresentationClock::from_id(Some(0)), None);
        assert_eq!(PresentationClock::from_id(Some(u32::MAX)), None);
        let clock = PresentationClock::from_id(Some(1)).unwrap();
        assert_eq!(clock.timestamp(123, || panic!("no conversion needed")), 123);
    }

    #[test]
    fn raw_presentation_keeps_its_age_across_offsets_and_drift() {
        let clock = PresentationClock::from_id(Some(4)).unwrap();
        assert_eq!(clock.timestamp(970, || (1_000, 1_500)), 1_470);
        assert_eq!(clock.timestamp(1_970, || (2_000, 1_900)), 1_870);
        assert_eq!(clock.timestamp(1_001, || (1_000, 500)), 500);
        assert_eq!(clock.timestamp(1, || (1_000, 500)), 0);
    }
}
