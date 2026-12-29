#![allow(
    dead_code,
    reason = "each test file uses a different part of the shared harness"
)]

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;

use lince_compositor::{
    ClientCaps, ClientId, Compositor, Config, Event, OutputDesc, OutputId, SurfaceId, Transform,
};
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
    wl_data_source, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface, wl_touch,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1, ext_data_control_manager_v1, ext_data_control_offer_v1,
    ext_data_control_source_v1,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1, ext_output_image_capture_source_manager_v1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
    ext_image_copy_capture_session_v1,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
};
use wayland_protocols::wp::commit_timing::v1::client::{
    wp_commit_timer_v1, wp_commit_timing_manager_v1,
};
use wayland_protocols::wp::content_type::v1::client::{
    wp_content_type_manager_v1, wp_content_type_v1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::fifo::v1::client::{wp_fifo_manager_v1, wp_fifo_v1};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
};
use wayland_protocols::wp::linux_drm_syncobj::v1::client::{
    wp_linux_drm_syncobj_manager_v1, wp_linux_drm_syncobj_surface_v1,
    wp_linux_drm_syncobj_timeline_v1,
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1, zwp_pointer_gesture_pinch_v1, zwp_pointer_gesture_swipe_v1,
    zwp_pointer_gestures_v1,
};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1, zwp_primary_selection_device_v1,
    zwp_primary_selection_offer_v1, zwp_primary_selection_source_v1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2, zwp_tablet_pad_v2, zwp_tablet_seat_v2, zwp_tablet_tool_v2, zwp_tablet_v2,
};
use wayland_protocols::wp::tearing_control::v1::client::{
    wp_tearing_control_manager_v1, wp_tearing_control_v1,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3, zwp_text_input_v3,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2, zwp_input_method_manager_v2, zwp_input_method_v2,
    zwp_input_popup_surface_v2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1,
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufTag(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTag(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FbTag(pub u32);
pub struct SyncTag(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub enum Feedback {
    Presented {
        sec: u64,
        nsec: u32,
        refresh: u32,
        seq: u64,
        flags: u32,
    },
    Discarded,
}

#[derive(Default)]
pub struct Globals {
    pub compositor: Option<wl_compositor::WlCompositor>,
    pub subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    pub shm: Option<wl_shm::WlShm>,
    pub wm_base: Option<xdg_wm_base::XdgWmBase>,
    pub seat: Option<wl_seat::WlSeat>,
    pub ddm: Option<wl_data_device_manager::WlDataDeviceManager>,
    pub control: Option<ext_data_control_manager_v1::ExtDataControlManagerV1>,
    pub output: Option<wl_output::WlOutput>,
    pub layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    pub lock_manager: Option<ext_session_lock_manager_v1::ExtSessionLockManagerV1>,
    pub presentation: Option<wp_presentation::WpPresentation>,
    pub viewporter: Option<wp_viewporter::WpViewporter>,
    pub fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    pub cursor_shape: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    pub constraints: Option<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
    pub relative: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
    pub activation: Option<xdg_activation_v1::XdgActivationV1>,
    pub decoration: Option<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1>,
    pub idle_inhibit: Option<zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1>,
    pub dmabuf: Option<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
    pub text_input: Option<zwp_text_input_manager_v3::ZwpTextInputManagerV3>,
    pub input_method: Option<zwp_input_method_manager_v2::ZwpInputMethodManagerV2>,
    pub virtual_keyboard: Option<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
    pub primary:
        Option<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1>,
    pub gestures: Option<zwp_pointer_gestures_v1::ZwpPointerGesturesV1>,
    pub syncobj: Option<wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1>,
    pub commit_timing: Option<wp_commit_timing_manager_v1::WpCommitTimingManagerV1>,
    pub fifo: Option<wp_fifo_manager_v1::WpFifoManagerV1>,
    pub tablet_manager: Option<zwp_tablet_manager_v2::ZwpTabletManagerV2>,
    pub copy_capture: Option<ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1>,
    pub output_capture:
        Option<ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1>,
    pub tearing: Option<wp_tearing_control_manager_v1::WpTearingControlManagerV1>,
    pub content_type: Option<wp_content_type_manager_v1::WpContentTypeManagerV1>,
    pub names: Vec<String>,
}

#[derive(Default)]
pub struct TestState {
    pub g: Globals,
    pub synced: u32,
    pub sync_seq: u32,
    pub shm_formats: Vec<u32>,
    pub surface_configures: Vec<u32>,
    pub toplevel_configures: Vec<(i32, i32, Vec<u32>)>,
    pub popup_configures: Vec<(i32, i32, i32, i32)>,
    pub popup_done: u32,
    pub repositioned: Vec<u32>,
    pub closed: u32,
    pub frames_done: Vec<(u32, u32)>,
    pub released: Vec<u32>,
    pub feedback: Vec<(u32, Feedback)>,
    pub preferred_scale: Vec<i32>,
    pub fractional_scale: Vec<u32>,
    pub entered_outputs: u32,
    pub kb_enter: Vec<ObjectId>,
    pub kb_leave: u32,
    pub keymap_size: u32,
    pub keymap_text: Vec<u8>,
    pub kb_mods: Vec<[u32; 4]>,
    pub key_mods: Vec<[u32; 4]>,
    pub keys: Vec<(u32, u32, u32)>,
    pub ptr_enter: Vec<(ObjectId, f64, f64, u32)>,
    pub ptr_enter_on: Vec<ObjectId>,
    pub ptr_frames: u32,
    pub ptr_leave: u32,
    pub ptr_motion: Vec<(f64, f64)>,
    pub buttons: Vec<(u32, u32, u32)>,
    pub axis: Vec<(u32, f64)>,
    pub axis_v120: Vec<(u32, i32)>,
    pub touches: Vec<(&'static str, i32, f64, f64)>,
    pub touch_serials: Vec<u32>,
    pub tablets: Vec<zwp_tablet_v2::ZwpTabletV2>,
    pub tools: Vec<zwp_tablet_tool_v2::ZwpTabletToolV2>,
    pub tool_events: Vec<String>,
    pub capture_size: Option<(u32, u32)>,
    pub capture_done: u32,
    pub capture_ready: u32,
    pub capture_failed: u32,
    pub relative: Vec<(f64, f64, f64, f64)>,
    pub locked_events: Vec<bool>,
    pub confined_events: Vec<bool>,
    pub activation_tokens: Vec<String>,
    pub decoration_modes: Vec<u32>,
    pub gesture_events: Vec<String>,
    pub fb_main_device: Vec<u8>,
    pub fb_format_table: Option<(OwnedFd, u32)>,
    pub fb_tranches: Vec<Vec<u16>>,
    pub fb_done: u32,
    pub fb_tranche_flags: Vec<(u32, u32)>,
    pub ignore_pings: bool,
    pub pings: Vec<u32>,
    pub dmabuf_created: Vec<wl_buffer::WlBuffer>,
    pub dmabuf_failed: u32,
    pub ti_events: Vec<String>,
    pub im_events: Vec<String>,
    pub im_dones: u32,
    pub grab_keymap: Option<(OwnedFd, u32)>,
    pub grab_keys: Vec<(u32, u32)>,
    pub popup_rects: Vec<(i32, i32, i32, i32)>,
    pub offers: HashMap<ObjectId, Vec<String>>,
    pub selection: Option<wl_data_offer::WlDataOffer>,
    pub control_selection: Option<ext_data_control_offer_v1::ExtDataControlOfferV1>,
    pub source_data: Vec<u8>,
    pub source_sends: Vec<String>,
    pub source_events: Vec<String>,
    pub dnd_events: Vec<String>,
    pub dnd_offer: Option<wl_data_offer::WlDataOffer>,
    pub dnd_serial: u32,
    pub primary_offers: HashMap<ObjectId, Vec<String>>,
    pub primary_selection: Option<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1>,
    pub layer_configures: Vec<(u32, u32, u32)>,
    pub layer_closed: u32,
    pub locked: bool,
    pub lock_finished: bool,
    pub lock_configures: Vec<(u32, u32, u32)>,
}

pub struct Client {
    pub conn: Connection,
    pub queue: EventQueue<TestState>,
    pub qh: QueueHandle<TestState>,
    pub state: TestState,
    pub id: ClientId,
}

pub struct Harness {
    pub comp: Compositor,
    pub events: Vec<Event>,
    pub output: OutputId,
}

pub fn output_desc() -> OutputDesc {
    OutputDesc {
        name: "TEST-1".into(),
        description: "test output".into(),
        make: "Lince".into(),
        model: "Headless".into(),
        physical_size_mm: [527, 296],
        mode: [1920, 1080],
        refresh_mhz: 60_000,
        scale: 1.0,
        transform: Transform::Normal,
        position: [0, 0],
    }
}

impl Harness {
    pub fn new() -> Self {
        Self::with_config(Config::default())
    }

    pub fn with_config(config: Config) -> Self {
        let mut comp = Compositor::new(config).expect("compositor");
        let output = comp.add_output(output_desc());
        let mut h = Harness {
            comp,
            events: Vec::new(),
            output,
        };
        h.pump();
        h
    }

    pub fn pump(&mut self) {
        self.comp.dispatch().expect("dispatch");
        self.comp.take_events(&mut self.events);
    }

    pub fn client(&mut self, caps: ClientCaps) -> Client {
        let (server, client) = UnixStream::pair().expect("socketpair");
        server.set_nonblocking(true).expect("nonblocking");
        client.set_nonblocking(true).expect("nonblocking");
        let id = self
            .comp
            .insert_client(server, caps)
            .expect("insert client");
        self.connected_client(client, id)
    }

    pub fn connected_client(&mut self, client: UnixStream, id: ClientId) -> Client {
        let conn = Connection::from_socket(client).expect("connection");
        let queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut c = Client {
            conn,
            queue,
            qh,
            state: TestState::default(),
            id,
        };
        self.roundtrip(&mut [&mut c]);
        self.roundtrip(&mut [&mut c]);
        c
    }

    pub fn roundtrip(&mut self, clients: &mut [&mut Client]) {
        for c in clients.iter_mut() {
            c.state.sync_seq += 1;
            let seq = c.state.sync_seq;
            c.conn.display().sync(&c.qh, SyncTag(seq));
        }
        for _ in 0..500 {
            for c in clients.iter_mut() {
                c.conn.flush().expect("client flush");
            }
            self.comp.dispatch().expect("dispatch");
            self.comp.take_events(&mut self.events);
            for c in clients.iter_mut() {
                c.read();
            }
            if clients.iter().all(|c| c.state.synced >= c.state.sync_seq) {
                break;
            }
        }
        for c in clients.iter_mut() {
            c.conn.flush().expect("client flush");
        }
        self.comp.dispatch().expect("dispatch");
        self.comp.take_events(&mut self.events);
        for c in clients.iter_mut() {
            c.read();
        }
    }

    pub fn deliver(&mut self, clients: &mut [&mut Client]) {
        self.comp.flush();
        self.roundtrip(clients);
    }

    pub fn take(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
}

pub fn read_queue<S>(queue: &mut EventQueue<S>, state: &mut S) {
    for _ in 0..100_000 {
        queue.dispatch_pending(state).expect("dispatch pending");
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        match guard.read() {
            Ok(0) => break,
            Ok(_) => {}
            Err(wayland_client::backend::WaylandError::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock =>
            {
                break;
            }
            Err(e) => panic!("client read failed: {e}"),
        }
    }
    queue.dispatch_pending(state).expect("dispatch pending");
}

pub fn bounded(limit: std::time::Duration, body: impl FnOnce() + Send + 'static) {
    let name = std::thread::current()
        .name()
        .unwrap_or("bounded test")
        .to_owned();
    let (done, finished) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new()
        .name(name.clone())
        .spawn(move || {
            body();
            let _ = done.send(());
        })
        .expect("spawn the test's thread");
    match finished.recv_timeout(limit) {
        Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            if let Err(panic) = worker.join() {
                std::panic::resume_unwind(panic);
            }
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("{name} did not finish within {limit:?}")
        }
    }
}

impl Client {
    pub fn read(&mut self) {
        read_queue(&mut self.queue, &mut self.state);
    }

    pub fn compositor(&self) -> &wl_compositor::WlCompositor {
        self.state.g.compositor.as_ref().expect("wl_compositor")
    }

    pub fn surface(&self) -> wl_surface::WlSurface {
        self.compositor().create_surface(&self.qh, ())
    }

    pub fn shm_buffer(&self, w: i32, h: i32, argb: u32, tag: u32) -> wl_buffer::WlBuffer {
        let stride = w * 4;
        let size = stride * h;
        let fd =
            rustix::fs::memfd_create("lince-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
        rustix::fs::ftruncate(&fd, size as u64).expect("ftruncate");
        let file = std::fs::File::from(fd);
        let mut bytes = Vec::with_capacity(size as usize);
        for _ in 0..(w * h) {
            bytes.extend_from_slice(&argb.to_le_bytes());
        }
        file.write_all_at(&bytes, 0).expect("write pixels");
        let shm = self.state.g.shm.as_ref().expect("wl_shm");
        let pool = shm.create_pool(file.as_fd(), size, &self.qh, ());
        let buffer = pool.create_buffer(
            0,
            w,
            h,
            stride,
            wl_shm::Format::Argb8888,
            &self.qh,
            BufTag(tag),
        );
        pool.destroy();
        buffer
    }

    pub fn toplevel(
        &self,
    ) -> (
        wl_surface::WlSurface,
        xdg_surface::XdgSurface,
        xdg_toplevel::XdgToplevel,
    ) {
        let surface = self.surface();
        let wm = self.state.g.wm_base.as_ref().expect("xdg_wm_base");
        let xs = wm.get_xdg_surface(&surface, &self.qh, ());
        let tl = xs.get_toplevel(&self.qh, ());
        (surface, xs, tl)
    }

    pub fn keyboard(&self) -> wl_keyboard::WlKeyboard {
        self.state
            .g
            .seat
            .as_ref()
            .expect("wl_seat")
            .get_keyboard(&self.qh, ())
    }

    pub fn pointer(&self) -> wl_pointer::WlPointer {
        self.state
            .g
            .seat
            .as_ref()
            .expect("wl_seat")
            .get_pointer(&self.qh, ())
    }

    pub fn touch(&self) -> wl_touch::WlTouch {
        self.state
            .g
            .seat
            .as_ref()
            .expect("wl_seat")
            .get_touch(&self.qh, ())
    }

    pub fn data_source(&self) -> wl_data_source::WlDataSource {
        self.state
            .g
            .ddm
            .as_ref()
            .expect("wl_data_device_manager")
            .create_data_source(&self.qh, ())
    }

    pub fn control_device(&self) -> ext_data_control_device_v1::ExtDataControlDeviceV1 {
        let seat = self.state.g.seat.as_ref().expect("wl_seat");
        self.state
            .g
            .control
            .as_ref()
            .expect("clipboard access")
            .get_data_device(seat, &self.qh, ())
    }

    pub fn control_source(&self) -> ext_data_control_source_v1::ExtDataControlSourceV1 {
        self.state
            .g
            .control
            .as_ref()
            .expect("clipboard access")
            .create_data_source(&self.qh, ())
    }

    pub fn data_device(&self) -> wl_data_device::WlDataDevice {
        let seat = self.state.g.seat.as_ref().expect("wl_seat");
        self.state
            .g
            .ddm
            .as_ref()
            .expect("wl_data_device_manager")
            .get_data_device(seat, &self.qh, ())
    }
}

pub fn client_protocol_error(h: &mut Harness, c: &mut Client) -> (String, u32) {
    for _ in 0..100 {
        let _ = c.conn.flush();
        h.pump();
        let _ = c.queue.dispatch_pending(&mut c.state);
        if let Some(guard) = c.queue.prepare_read() {
            let _ = guard.read();
        }
        if let Some(e) = c.conn.protocol_error() {
            return (e.object_interface, e.code);
        }
    }
    panic!("no protocol error");
}

pub fn newest_surface(events: &[Event], client: ClientId) -> Option<SurfaceId> {
    events.iter().rev().find_map(|e| match e {
        Event::SurfaceCreated { surface, client: c } if *c == client => Some(*surface),
        _ => None,
    })
}

pub fn read_all(fd: OwnedFd) -> Vec<u8> {
    use std::io::Read;
    let mut f = std::fs::File::from(fd);
    let mut out = Vec::new();
    f.read_to_end(&mut out).expect("read pipe");
    out
}

pub fn write_all(fd: OwnedFd, data: &[u8]) {
    let mut f = std::fs::File::from(fd);
    f.write_all(data).expect("write pipe");
}

impl Dispatch<wl_registry::WlRegistry, ()> for TestState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        state.g.names.push(interface.clone());
        let g = &mut state.g;
        match interface.as_str() {
            "wl_compositor" => g.compositor = Some(reg.bind(name, version.min(6), qh, ())),
            "wl_subcompositor" => g.subcompositor = Some(reg.bind(name, 1, qh, ())),
            "wl_shm" => g.shm = Some(reg.bind(name, 1, qh, ())),
            "xdg_wm_base" => g.wm_base = Some(reg.bind(name, version.min(6), qh, ())),
            "wl_seat" => g.seat = Some(reg.bind(name, version.min(8), qh, ())),
            "wl_data_device_manager" => g.ddm = Some(reg.bind(name, version.min(3), qh, ())),
            "ext_data_control_manager_v1" => g.control = Some(reg.bind(name, 1, qh, ())),
            "wl_output" if g.output.is_none() => {
                g.output = Some(reg.bind(name, version.min(4), qh, ()))
            }
            "zwlr_layer_shell_v1" => g.layer_shell = Some(reg.bind(name, version.min(4), qh, ())),
            "ext_session_lock_manager_v1" => g.lock_manager = Some(reg.bind(name, 1, qh, ())),
            "wp_presentation" => g.presentation = Some(reg.bind(name, version.min(2), qh, ())),
            "wp_viewporter" => g.viewporter = Some(reg.bind(name, 1, qh, ())),
            "wp_fractional_scale_manager_v1" => g.fractional = Some(reg.bind(name, 1, qh, ())),
            "wp_cursor_shape_manager_v1" => g.cursor_shape = Some(reg.bind(name, 1, qh, ())),
            "zwp_pointer_constraints_v1" => g.constraints = Some(reg.bind(name, 1, qh, ())),
            "zwp_relative_pointer_manager_v1" => g.relative = Some(reg.bind(name, 1, qh, ())),
            "xdg_activation_v1" => g.activation = Some(reg.bind(name, 1, qh, ())),
            "zxdg_decoration_manager_v1" => g.decoration = Some(reg.bind(name, 1, qh, ())),
            "zwp_idle_inhibit_manager_v1" => g.idle_inhibit = Some(reg.bind(name, 1, qh, ())),
            "zwp_linux_dmabuf_v1" => g.dmabuf = Some(reg.bind(name, version.min(4), qh, ())),
            "zwp_text_input_manager_v3" => g.text_input = Some(reg.bind(name, 1, qh, ())),
            "zwp_input_method_manager_v2" => g.input_method = Some(reg.bind(name, 1, qh, ())),
            "zwp_virtual_keyboard_manager_v1" => {
                g.virtual_keyboard = Some(reg.bind(name, 1, qh, ()))
            }
            "zwp_primary_selection_device_manager_v1" => {
                g.primary = Some(reg.bind(name, 1, qh, ()))
            }
            "zwp_pointer_gestures_v1" => g.gestures = Some(reg.bind(name, version.min(3), qh, ())),
            "wp_linux_drm_syncobj_manager_v1" => g.syncobj = Some(reg.bind(name, 1, qh, ())),
            "wp_commit_timing_manager_v1" => g.commit_timing = Some(reg.bind(name, 1, qh, ())),
            "wp_fifo_manager_v1" => g.fifo = Some(reg.bind(name, 1, qh, ())),
            "zwp_tablet_manager_v2" => g.tablet_manager = Some(reg.bind(name, 1, qh, ())),
            "ext_image_copy_capture_manager_v1" => g.copy_capture = Some(reg.bind(name, 1, qh, ())),
            "ext_output_image_capture_source_manager_v1" => {
                g.output_capture = Some(reg.bind(name, 1, qh, ()))
            }
            "wp_tearing_control_manager_v1" => g.tearing = Some(reg.bind(name, 1, qh, ())),
            "wp_content_type_manager_v1" => g.content_type = Some(reg.bind(name, 1, qh, ())),
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, SyncTag> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        tag: &SyncTag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.synced = state.synced.max(tag.0);
        }
    }
}

impl Dispatch<wl_callback::WlCallback, FrameTag> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        tag: &FrameTag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data } = event {
            state.frames_done.push((tag.0, callback_data));
        }
    }
}

impl Dispatch<wl_shm::WlShm, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_shm::WlShm,
        event: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_shm::Event::Format { format } = event {
            state.shm_formats.push(match format {
                WEnum::Value(f) => f as u32,
                WEnum::Unknown(c) => c,
            });
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, BufTag> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        tag: &BufTag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.released.push(tag.0);
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_surface::Event::Enter { .. } => state.entered_outputs += 1,
            wl_surface::Event::PreferredBufferScale { factor } => {
                state.preferred_scale.push(factor)
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for TestState {
    fn event(
        state: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            state.pings.push(serial);
            if !state.ignore_pings {
                wm.pong(serial);
            }
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            state.surface_configures.push(serial);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                let states = states
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_ne_bytes(*c))
                    .collect();
                state.toplevel_configures.push((width, height, states));
            }
            xdg_toplevel::Event::Close => state.closed += 1,
            _ => {}
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => state.popup_configures.push((x, y, width, height)),
            xdg_popup::Event::PopupDone => state.popup_done += 1,
            xdg_popup::Event::Repositioned { token } => state.repositioned.push(token),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for TestState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { size, fd, .. } => {
                state.keymap_size = size;
                state.keymap_text = read_all(fd);
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                state
                    .kb_mods
                    .push([mods_depressed, mods_latched, mods_locked, group]);
            }
            wl_keyboard::Event::Enter { surface, .. } => state.kb_enter.push(surface.id()),
            wl_keyboard::Event::Leave { .. } => state.kb_leave += 1,
            wl_keyboard::Event::Key {
                serial,
                key,
                state: s,
                ..
            } => {
                let s = match s {
                    WEnum::Value(v) => v as u32,
                    WEnum::Unknown(v) => v,
                };
                state.keys.push((key, s, serial));
                state
                    .key_mods
                    .push(state.kb_mods.last().copied().unwrap_or_default());
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for TestState {
    fn event(
        state: &mut Self,
        ptr: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state
                    .ptr_enter
                    .push((surface.id(), surface_x, surface_y, serial));
                state.ptr_enter_on.push(ptr.id());
            }
            wl_pointer::Event::Frame => state.ptr_frames += 1,
            wl_pointer::Event::Leave { .. } => state.ptr_leave += 1,
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => state.ptr_motion.push((surface_x, surface_y)),
            wl_pointer::Event::Button {
                serial,
                button,
                state: s,
                ..
            } => {
                let s = match s {
                    WEnum::Value(v) => v as u32,
                    WEnum::Unknown(v) => v,
                };
                state.buttons.push((serial, button, s));
            }
            wl_pointer::Event::Axis { axis, value, .. } => {
                let axis = match axis {
                    WEnum::Value(a) => a as u32,
                    WEnum::Unknown(a) => a,
                };
                state.axis.push((axis, value));
            }
            wl_pointer::Event::AxisValue120 { axis, value120 } => {
                let axis = match axis {
                    WEnum::Value(a) => a as u32,
                    WEnum::Unknown(a) => a,
                };
                state.axis_v120.push((axis, value120));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down {
                id, x, y, serial, ..
            } => {
                state.touches.push(("down", id, x, y));
                state.touch_serials.push(serial);
            }
            wl_touch::Event::Motion { id, x, y, .. } => state.touches.push(("motion", id, x, y)),
            wl_touch::Event::Up { id, .. } => state.touches.push(("up", id, 0.0, 0.0)),
            wl_touch::Event::Frame => state.touches.push(("frame", -1, 0.0, 0.0)),
            wl_touch::Event::Cancel => state.touches.push(("cancel", -1, 0.0, 0.0)),
            _ => {}
        }
    }
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            state.relative.push((dx, dy, dx_unaccel, dy_unaccel));
        }
    }
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => state.locked_events.push(true),
            zwp_locked_pointer_v1::Event::Unlocked => state.locked_events.push(false),
            _ => {}
        }
    }
}

impl Dispatch<zwp_confined_pointer_v1::ZwpConfinedPointerV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1,
        event: zwp_confined_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_confined_pointer_v1::Event::Confined => state.confined_events.push(true),
            zwp_confined_pointer_v1::Event::Unconfined => state.confined_events.push(false),
            _ => {}
        }
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.activation_tokens.push(token);
        }
    }
}

impl Dispatch<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
        event: zxdg_toplevel_decoration_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_toplevel_decoration_v1::Event::Configure { mode } = event {
            state.decoration_modes.push(match mode {
                WEnum::Value(m) => m as u32,
                WEnum::Unknown(m) => m,
            });
        }
    }
}

impl Dispatch<zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_linux_dmabuf_feedback_v1::Event as E;
        match event {
            E::MainDevice { device } => state.fb_main_device = device,
            E::FormatTable { fd, size } => state.fb_format_table = Some((fd, size)),
            E::TrancheFormats { indices } => state.fb_tranches.push(
                indices
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_ne_bytes(*c))
                    .collect(),
            ),
            E::TrancheFlags { flags } => {
                let f = match flags {
                    WEnum::Value(f) => f.bits(),
                    WEnum::Unknown(f) => f,
                };
                state.fb_tranche_flags.push((state.fb_done, f));
            }
            E::Done => state.fb_done += 1,
            _ => {}
        }
    }
}

impl Dispatch<zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        event: zwp_linux_buffer_params_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_linux_buffer_params_v1::Event::Created { buffer } => {
                state.dmabuf_created.push(buffer)
            }
            zwp_linux_buffer_params_v1::Event::Failed => state.dmabuf_failed += 1,
            _ => {}
        }
    }

    event_created_child!(TestState, zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, [
        zwp_linux_buffer_params_v1::EVT_CREATED_OPCODE => (wl_buffer::WlBuffer, BufTag(9999)),
    ]);
}

impl Dispatch<zwp_text_input_v3::ZwpTextInputV3, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_text_input_v3::ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event as E;
        state.ti_events.push(match event {
            E::Enter { .. } => "enter".into(),
            E::Leave { .. } => "leave".into(),
            E::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => format!("preedit {text:?} {cursor_begin} {cursor_end}"),
            E::CommitString { text } => format!("commit {text:?}"),
            E::DeleteSurroundingText {
                before_length,
                after_length,
            } => format!("delete {before_length} {after_length}"),
            E::Done { serial } => format!("done {serial}"),
            _ => "other".into(),
        });
    }
}

impl Dispatch<zwp_input_method_v2::ZwpInputMethodV2, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_input_method_v2::ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_v2::Event as E;
        let e = match event {
            E::Activate => "activate".to_string(),
            E::Deactivate => "deactivate".into(),
            E::SurroundingText {
                text,
                cursor,
                anchor,
            } => format!("surrounding {text:?} {cursor} {anchor}"),
            E::TextChangeCause { .. } => "cause".into(),
            E::ContentType { purpose, .. } => format!(
                "content {}",
                match purpose {
                    WEnum::Value(p) => p as u32,
                    WEnum::Unknown(p) => p,
                }
            ),
            E::Done => {
                state.im_dones += 1;
                "done".into()
            }
            E::Unavailable => "unavailable".into(),
            _ => "other".into(),
        };
        state.im_events.push(e);
    }
}

impl Dispatch<zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_keyboard_grab_v2::Event as E;
        match event {
            E::Keymap { fd, size, .. } => state.grab_keymap = Some((fd, size)),
            E::Key { key, state: s, .. } => {
                let s = match s {
                    WEnum::Value(v) => v as u32,
                    WEnum::Unknown(v) => v,
                };
                state.grab_keys.push((key, s));
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
        event: zwp_input_popup_surface_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_input_popup_surface_v2::Event::TextInputRectangle {
            x,
            y,
            width,
            height,
        } = event
        {
            state.popup_rects.push((x, y, width, height));
        }
    }
}

impl Dispatch<zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1,
        event: zwp_pointer_gesture_swipe_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_swipe_v1::Event as E;
        state.gesture_events.push(match event {
            E::Begin { fingers, .. } => format!("swipe begin {fingers}"),
            E::Update { dx, dy, .. } => format!("swipe update {dx} {dy}"),
            E::End { cancelled, .. } => format!("swipe end {cancelled}"),
            _ => "swipe other".into(),
        });
    }
}

impl Dispatch<zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event as E;
        state.gesture_events.push(match event {
            E::Begin { fingers, .. } => format!("pinch begin {fingers}"),
            E::Update {
                dx,
                dy,
                scale,
                rotation,
                ..
            } => format!("pinch update {dx} {dy} {scale} {rotation}"),
            E::End { cancelled, .. } => format!("pinch end {cancelled}"),
            _ => "pinch other".into(),
        });
    }
}

impl Dispatch<zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1,
        event: zwp_pointer_gesture_hold_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_hold_v1::Event as E;
        state.gesture_events.push(match event {
            E::Begin { fingers, .. } => format!("hold begin {fingers}"),
            E::End { cancelled, .. } => format!("hold end {cancelled}"),
            _ => "hold other".into(),
        });
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            wl_data_device::Event::Selection { id } => state.selection = id,
            wl_data_device::Event::Enter {
                serial, x, y, id, ..
            } => {
                state.dnd_serial = serial;
                state.dnd_offer = id;
                state.dnd_events.push(format!("enter {x} {y}"));
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                state.dnd_events.push(format!("motion {x} {y}"))
            }
            wl_data_device::Event::Leave => state.dnd_events.push("leave".into()),
            wl_data_device::Event::Drop => state.dnd_events.push("drop".into()),
            _ => {}
        }
    }

    event_created_child!(TestState, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

wayland_client::delegate_noop!(TestState: ignore ext_data_control_manager_v1::ExtDataControlManagerV1);

impl Dispatch<ext_data_control_device_v1::ExtDataControlDeviceV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &ext_data_control_device_v1::ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_device_v1::Event::Selection { id } = event {
            state.control_selection = id;
        }
    }

    event_created_child!(TestState, ext_data_control_device_v1::ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ext_data_control_offer_v1::ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ext_data_control_offer_v1::ExtDataControlOfferV1, ()> for TestState {
    fn event(
        state: &mut Self,
        offer: &ext_data_control_offer_v1::ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            state.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<ext_data_control_source_v1::ExtDataControlSourceV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &ext_data_control_source_v1::ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.source_sends.push(mime_type);
                write_all(fd, &state.source_data);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                state.source_events.push("cancelled".into());
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_primary_selection_device_v1::Event::DataOffer { offer } => {
                state.primary_offers.insert(offer.id(), Vec::new());
            }
            zwp_primary_selection_device_v1::Event::Selection { id } => {
                state.primary_selection = id
            }
            _ => {}
        }
    }

    event_created_child!(TestState, zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()),
    ]);
}

impl Dispatch<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()> for TestState {
    fn event(
        state: &mut Self,
        offer: &zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
        event: zwp_primary_selection_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
            state
                .primary_offers
                .entry(offer.id())
                .or_default()
                .push(mime_type);
        }
    }
}

impl Dispatch<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_source_v1::Event::Send { mime_type, fd } = event {
            state.source_sends.push(mime_type);
            write_all(fd, &state.source_data);
        }
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for TestState {
    fn event(
        state: &mut Self,
        offer: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            state.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_source::Event as E;
        match event {
            E::Send { mime_type, fd } => {
                state.source_sends.push(mime_type);
                if state.source_data.len() > 32 * 1024 {
                    let data = state.source_data.clone();
                    std::thread::spawn(move || write_all(fd, &data));
                } else {
                    write_all(fd, &state.source_data);
                }
            }
            E::Target { mime_type } => state.source_events.push(format!("target {mime_type:?}")),
            E::Action { dnd_action } => {
                let a = match dnd_action {
                    WEnum::Value(a) => a.bits(),
                    WEnum::Unknown(a) => a,
                };
                state.source_events.push(format!("action {a}"));
            }
            E::DndDropPerformed => state.source_events.push("drop performed".into()),
            E::DndFinished => state.source_events.push("finished".into()),
            E::Cancelled => state.source_events.push("cancelled".into()),
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => state.layer_configures.push((serial, width, height)),
            zwlr_layer_surface_v1::Event::Closed => state.layer_closed += 1,
            _ => {}
        }
    }
}

impl Dispatch<ext_session_lock_v1::ExtSessionLockV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &ext_session_lock_v1::ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => state.locked = true,
            ext_session_lock_v1::Event::Finished => state.lock_finished = true,
            _ => {}
        }
    }
}

impl Dispatch<ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            state.lock_configures.push((serial, width, height));
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, FbTag> for TestState {
    fn event(
        state: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        tag: &FbTag,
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
                let flags = match flags {
                    WEnum::Value(f) => f.bits(),
                    WEnum::Unknown(v) => v,
                };
                state.feedback.push((
                    tag.0,
                    Feedback::Presented {
                        sec: (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo),
                        nsec: tv_nsec,
                        refresh,
                        seq: (u64::from(seq_hi) << 32) | u64::from(seq_lo),
                        flags,
                    },
                ));
            }
            wp_presentation_feedback::Event::Discarded => {
                state.feedback.push((tag.0, Feedback::Discarded))
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.fractional_scale.push(scale);
        }
    }
}

wayland_client::delegate_noop!(TestState: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(TestState: ignore wl_subcompositor::WlSubcompositor);
wayland_client::delegate_noop!(TestState: ignore wl_subsurface::WlSubsurface);
wayland_client::delegate_noop!(TestState: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(TestState: ignore wl_region::WlRegion);
wayland_client::delegate_noop!(TestState: ignore wl_output::WlOutput);
wayland_client::delegate_noop!(TestState: ignore wl_data_device_manager::WlDataDeviceManager);
wayland_client::delegate_noop!(TestState: ignore xdg_positioner::XdgPositioner);
wayland_client::delegate_noop!(TestState: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
wayland_client::delegate_noop!(TestState: ignore ext_session_lock_manager_v1::ExtSessionLockManagerV1);
wayland_client::delegate_noop!(TestState: ignore wp_presentation::WpPresentation);
wayland_client::delegate_noop!(TestState: ignore wp_viewporter::WpViewporter);
wayland_client::delegate_noop!(TestState: ignore wp_viewport::WpViewport);
wayland_client::delegate_noop!(TestState: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
wayland_client::delegate_noop!(TestState: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
wayland_client::delegate_noop!(TestState: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
wayland_client::delegate_noop!(TestState: ignore zwp_pointer_constraints_v1::ZwpPointerConstraintsV1);
wayland_client::delegate_noop!(TestState: ignore zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1);
wayland_client::delegate_noop!(TestState: ignore xdg_activation_v1::XdgActivationV1);
wayland_client::delegate_noop!(TestState: ignore zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
wayland_client::delegate_noop!(TestState: ignore zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1);
wayland_client::delegate_noop!(TestState: ignore zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1);
wayland_client::delegate_noop!(TestState: ignore zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1);
wayland_client::delegate_noop!(TestState: ignore zwp_text_input_manager_v3::ZwpTextInputManagerV3);
wayland_client::delegate_noop!(TestState: ignore zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1);
wayland_client::delegate_noop!(TestState: ignore zwp_pointer_gestures_v1::ZwpPointerGesturesV1);
wayland_client::delegate_noop!(TestState: ignore zwp_input_method_manager_v2::ZwpInputMethodManagerV2);
wayland_client::delegate_noop!(TestState: ignore zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
wayland_client::delegate_noop!(TestState: ignore zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);
wayland_client::delegate_noop!(TestState: ignore wp_tearing_control_manager_v1::WpTearingControlManagerV1);
wayland_client::delegate_noop!(TestState: ignore wp_tearing_control_v1::WpTearingControlV1);
wayland_client::delegate_noop!(TestState: ignore wp_content_type_manager_v1::WpContentTypeManagerV1);
wayland_client::delegate_noop!(TestState: ignore wp_content_type_v1::WpContentTypeV1);

macro_rules! no_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for TestState {
            fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
no_events!(
    wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
    wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
    wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
    wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
    wp_commit_timer_v1::WpCommitTimerV1,
    wp_fifo_manager_v1::WpFifoManagerV1,
    wp_fifo_v1::WpFifoV1,
    zwp_tablet_manager_v2::ZwpTabletManagerV2,
    zwp_tablet_v2::ZwpTabletV2,
    zwp_tablet_pad_v2::ZwpTabletPadV2,
    ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1
);

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                state.capture_size = Some((width, height))
            }
            ext_image_copy_capture_session_v1::Event::Done => state.capture_done += 1,
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => state.capture_ready += 1,
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => state.capture_failed += 1,
            _ => {}
        }
    }
}

impl Dispatch<zwp_tablet_seat_v2::ZwpTabletSeatV2, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_tablet_seat_v2::ZwpTabletSeatV2,
        event: zwp_tablet_seat_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_tablet_seat_v2::Event::TabletAdded { id } => state.tablets.push(id),
            zwp_tablet_seat_v2::Event::ToolAdded { id } => state.tools.push(id),
            _ => {}
        }
    }

    event_created_child!(TestState, zwp_tablet_seat_v2::ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (zwp_tablet_v2::ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (zwp_tablet_tool_v2::ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (zwp_tablet_pad_v2::ZwpTabletPadV2, ()),
    ]);
}

impl Dispatch<zwp_tablet_tool_v2::ZwpTabletToolV2, ()> for TestState {
    fn event(
        state: &mut Self,
        _: &zwp_tablet_tool_v2::ZwpTabletToolV2,
        event: zwp_tablet_tool_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_tablet_tool_v2::Event as E;
        let s = match event {
            E::HardwareSerial {
                hardware_serial_lo, ..
            } => format!("serial {hardware_serial_lo}"),
            E::ProximityIn { .. } => "in".into(),
            E::ProximityOut => "out".into(),
            E::Down { .. } => "down".into(),
            E::Up => "up".into(),
            E::Motion { x, y } => format!("motion {x} {y}"),
            E::Pressure { pressure } => format!("pressure {pressure}"),
            E::Tilt { tilt_x, tilt_y } => format!("tilt {tilt_x} {tilt_y}"),
            E::Button {
                button, state: s, ..
            } => format!("button {button} {}", u32::from(s)),
            E::Frame { .. } => "frame".into(),
            _ => return,
        };
        state.tool_events.push(s);
    }
}
