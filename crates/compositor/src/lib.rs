mod buffer;
mod capture;
pub mod control;
mod datadevice;
mod event;
mod geom;
mod ime;
mod layer;
mod seat;
mod selection;
mod session;
mod shell;
mod shm;
mod state;
mod surface;
mod syncobj;
mod tablet;
mod tearing;
mod timing;
mod types;
mod window;
mod xdnd;
mod xwayland;

use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use rustix::event::epoll;
use smithay::reexports::wayland_server::{Display, ListeningSocket};

pub use buffer::{
    Buffer, BufferContent, DmabufDesc, DmabufPlane, ShmAccessError, ShmDesc, fourcc_name,
};
pub use event::{
    BufferUpdate, CaptureFrame, Commit, Event, SurfaceCommit, TreeEntry, WindowSurface,
};
pub use geom::ContentGeometry;
pub use layer::{LayerWish, arrange as arrange_layers};
pub use selection::SelectionError;
pub use shm::bytes_per_pixel;
pub use types::*;

use state::State;

pub struct Compositor {
    display: Display<State>,
    state: State,
    socket: Option<ListeningSocket>,
    epoll: OwnedFd,
    event_loop: smithay::reexports::calloop::EventLoop<'static, State>,
    xwayland: Option<smithay::xwayland::XWayland>,
    xwayland_starting: bool,
    ping_timer: OwnedFd,
    ping_armed: bool,
}

const EPOLL_DISPLAY: u64 = 0;
const EPOLL_SOCKET: u64 = 1;
const EPOLL_LOOP: u64 = 2;
const EPOLL_XWAYLAND: u64 = 3;
const EPOLL_PINGS: u64 = 4;

const PING_MARGIN: std::time::Duration = std::time::Duration::from_millis(2);

impl Compositor {
    pub fn new(config: Config) -> Result<Self, Error> {
        let display =
            Display::<State>::new().map_err(|e| Error::Io(io::Error::other(e.to_string())))?;
        let socket = match &config.socket {
            SocketConfig::None => None,
            SocketConfig::Auto => Some(
                ListeningSocket::bind_auto("wayland", 1..33)
                    .map_err(|e| Error::Socket(e.to_string()))?,
            ),
            SocketConfig::Named(name) => {
                Some(ListeningSocket::bind(name).map_err(|e| Error::Socket(e.to_string()))?)
            }
        };
        let event_loop = smithay::reexports::calloop::EventLoop::try_new()
            .map_err(|e| Error::Io(io::Error::other(e.to_string())))?;
        let state = State::new(display.handle(), config, event_loop.handle())?;
        let epoll_fd = epoll::create(epoll::CreateFlags::CLOEXEC).map_err(io::Error::from)?;
        let mut display = display;
        epoll::add(
            &epoll_fd,
            display.backend().poll_fd(),
            epoll::EventData::new_u64(EPOLL_DISPLAY),
            epoll::EventFlags::IN,
        )
        .map_err(io::Error::from)?;
        if let Some(s) = &socket {
            epoll::add(
                &epoll_fd,
                s,
                epoll::EventData::new_u64(EPOLL_SOCKET),
                epoll::EventFlags::IN,
            )
            .map_err(io::Error::from)?;
        }
        epoll::add(
            &epoll_fd,
            event_loop.as_fd(),
            epoll::EventData::new_u64(EPOLL_LOOP),
            epoll::EventFlags::IN,
        )
        .map_err(io::Error::from)?;
        use rustix::time::{TimerfdClockId, TimerfdFlags};
        let ping_timer = rustix::time::timerfd_create(
            TimerfdClockId::Monotonic,
            TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
        )
        .map_err(io::Error::from)?;
        epoll::add(
            &epoll_fd,
            &ping_timer,
            epoll::EventData::new_u64(EPOLL_PINGS),
            epoll::EventFlags::IN,
        )
        .map_err(io::Error::from)?;
        Ok(Compositor {
            display,
            state,
            socket,
            epoll: epoll_fd,
            event_loop,
            xwayland: None,
            xwayland_starting: false,
            ping_timer,
            ping_armed: false,
        })
    }

    pub fn socket_name(&self) -> Option<String> {
        self.socket
            .as_ref()
            .and_then(|s| s.socket_name())
            .map(|n| n.to_string_lossy().into_owned())
    }

    pub fn poll_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }

    pub fn dispatch(&mut self) -> Result<(), Error> {
        let mut ready = [MaybeUninit::<epoll::Event>::uninit(); 8];
        let (mut socket_ready, mut display_ready, mut loop_ready, mut pings_due) =
            (false, false, false, false);
        match epoll::wait(
            &self.epoll,
            &mut ready,
            Some(&rustix::event::Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        ) {
            Ok((events, _)) => {
                for e in events.iter() {
                    match e.data.u64() {
                        EPOLL_SOCKET => socket_ready = true,
                        EPOLL_DISPLAY => display_ready = true,
                        EPOLL_LOOP => loop_ready = true,
                        EPOLL_PINGS => pings_due = true,
                        _ => {}
                    }
                }
            }
            Err(_) => (socket_ready, display_ready, loop_ready) = (true, true, true),
        }
        if socket_ready && let Some(socket) = &self.socket {
            let mut accepted = Vec::new();
            while let Some(stream) = socket.accept()? {
                accepted.push(stream);
            }
            let caps = self.state.config.socket_caps;
            for stream in accepted {
                let snapshot = self.state.clipboard_snapshot(&stream);
                self.connect_client(stream, caps, snapshot)?;
                display_ready = true;
            }
        }
        if display_ready {
            self.display.dispatch_clients(&mut self.state)?;
        }
        self.poll_xwayland();
        if loop_ready {
            let _ = self
                .event_loop
                .dispatch(Some(std::time::Duration::ZERO), &mut self.state);
        }
        if pings_due {
            let mut tick = [0u8; 8];
            let _ = rustix::io::read(&self.ping_timer, &mut tick);
            self.ping_armed = false;
            if let Some(timeout) = self.state.ping_timeout {
                self.state.check_pings(timeout);
            }
            self.arm_ping_timer();
        }
        self.after_dispatch();
        self.flush();
        Ok(())
    }

    fn arm_ping_timer(&mut self) {
        let Some(timeout) = self.state.ping_timeout else {
            return;
        };
        if self.ping_armed {
            return;
        }
        let Some(due) = self.state.next_ping_due(timeout) else {
            return;
        };
        let wait = due.saturating_duration_since(std::time::Instant::now()) + PING_MARGIN;
        let value = rustix::time::Timespec {
            tv_sec: wait.as_secs() as i64,
            tv_nsec: i64::from(wait.subsec_nanos()),
        };
        let spec = rustix::time::Itimerspec {
            it_interval: rustix::time::Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: value,
        };
        self.ping_armed = rustix::time::timerfd_settime(
            &self.ping_timer,
            rustix::time::TimerfdTimerFlags::empty(),
            &spec,
        )
        .is_ok();
    }

    pub fn start_xwayland(&mut self, xwayland_dir: Option<&std::path::Path>) -> Result<u32, Error> {
        if self.xwayland.is_some() {
            return Err(Error::Io(io::Error::from(io::ErrorKind::AlreadyExists)));
        }
        let mut envs: Vec<(String, String)> = Vec::new();
        if let Some(dir) = xwayland_dir {
            let path = std::env::var("PATH").unwrap_or_default();
            envs.push(("PATH".into(), format!("{}:{path}", dir.display())));
        }
        let (xw, client) = smithay::xwayland::XWayland::spawn(
            &self.state.dh,
            None,
            envs,
            true,
            None,
            None,
            |_| {},
        )?;
        let id = ClientId(self.state.next_id());
        self.state.xwayland_client = Some((client.clone(), id));
        self.state.clients.insert(id, client);
        self.state.emit(Event::ClientConnected { client: id });
        epoll::add(
            &self.epoll,
            xw.poll_fd(),
            epoll::EventData::new_u64(EPOLL_XWAYLAND),
            epoll::EventFlags::IN,
        )
        .map_err(io::Error::from)?;
        let display = xw.display_number();
        self.xwayland = Some(xw);
        self.xwayland_starting = true;
        Ok(display)
    }

    pub fn xwayland_client(&self) -> Option<ClientId> {
        self.state.xwayland_client.as_ref().map(|(_, id)| *id)
    }

    pub fn is_x11(&self, surface: SurfaceId) -> bool {
        self.state.is_x11_surface(surface)
    }

    fn poll_xwayland(&mut self) {
        if !self.xwayland_starting {
            return;
        }
        let Some(xw) = self.xwayland.as_mut() else {
            return;
        };
        let ready = match xw.take_socket() {
            Ok(None) => return,
            Ok(Some(socket)) => Some(socket),
            Err(_) => None,
        };
        let _ = epoll::delete(&self.epoll, xw.poll_fd());
        self.xwayland_starting = false;
        let display = xw.display_number();
        let client = self.state.xwayland_client.as_ref().map(|(c, _)| c.clone());
        match (ready, client) {
            (Some(socket), Some(client)) => {
                match smithay::xwayland::X11Wm::start_wm(self.event_loop.handle(), socket, client) {
                    Ok(wm) => {
                        self.state.xwm = Some(wm);
                        self.state.xdnd_start();
                        self.state.emit(Event::XwaylandReady { display });
                    }
                    Err(e) => {
                        tracing_free_log(&format!("X11 window manager failed to start: {e}"));
                        self.state.emit(Event::XwaylandExited);
                    }
                }
            }
            _ => self.state.emit(Event::XwaylandExited),
        }
    }

    pub fn flush(&mut self) {
        let _ = self.display.flush_clients();
    }

    pub fn take_events(&mut self, out: &mut Vec<Event>) {
        out.append(&mut self.state.events);
    }

    pub fn insert_client(
        &mut self,
        stream: UnixStream,
        caps: ClientCaps,
    ) -> Result<ClientId, Error> {
        self.connect_client(stream, caps, None)
    }

    fn connect_client(
        &mut self,
        stream: UnixStream,
        caps: ClientCaps,
        snapshot: Option<u64>,
    ) -> Result<ClientId, Error> {
        let data = self.state.new_client_state(caps, snapshot);
        let id = data.id;
        let client = self
            .display
            .handle()
            .insert_client(stream, Arc::new(data))?;
        self.state.clients.insert(id, client);
        self.state.emit(Event::ClientConnected { client: id });
        Ok(id)
    }

    pub fn client_credentials(&self, client: ClientId) -> Option<(i32, u32, u32)> {
        let c = self.state.clients.get(&client)?;
        let cred = c.get_credentials(&self.state.dh).ok()?;
        Some((cred.pid, cred.uid, cred.gid))
    }

    pub fn add_tablet(&mut self, desc: &TabletDesc) -> TabletId {
        self.state.add_tablet(desc)
    }

    pub fn remove_tablet(&mut self, tablet: TabletId) {
        self.state.remove_tablet(tablet);
    }

    pub fn add_tablet_tool(&mut self, desc: &ToolDesc) -> TabletToolId {
        self.state.add_tablet_tool(desc)
    }

    pub fn remove_tablet_tool(&mut self, tool: TabletToolId) {
        self.state.remove_tablet_tool(tool);
    }

    pub fn tablet_tool_motion(
        &mut self,
        tool: TabletToolId,
        tablet: TabletId,
        target: Option<(SurfaceId, [f64; 2])>,
        axes: &ToolAxes,
        time_ms: u32,
    ) {
        self.state
            .tablet_tool_motion(tool, tablet, target, axes, time_ms);
    }

    pub fn tablet_tool_tip(&mut self, tool: TabletToolId, down: bool, time_ms: u32) {
        self.state.tablet_tool_tip(tool, down, time_ms);
    }

    pub fn tablet_tool_button(
        &mut self,
        tool: TabletToolId,
        button: u32,
        pressed: bool,
        time_ms: u32,
    ) {
        self.state
            .tablet_tool_button(tool, button, pressed, time_ms);
    }

    pub fn tablet_tool_proximity_out(&mut self, tool: TabletToolId, time_ms: u32) {
        self.state.tablet_tool_proximity_out(tool, time_ms);
    }

    pub fn ping(&mut self, window: SurfaceId) -> bool {
        let sent = self.state.ping(window);
        if sent {
            self.arm_ping_timer();
        }
        sent
    }

    pub fn set_ping_timeout(&mut self, timeout: Option<std::time::Duration>) {
        self.state.ping_timeout = timeout;
        self.arm_ping_timer();
    }

    pub fn check_pings(&mut self, timeout: std::time::Duration) {
        self.state.check_pings(timeout);
    }

    pub fn x11_pid(&self, window: SurfaceId) -> Option<u32> {
        self.state.x11_pid(window)
    }

    pub fn end_program(&mut self, window: SurfaceId) -> bool {
        let own = std::process::id();
        let xwayland = self
            .xwayland_client()
            .and_then(|c| self.client_credentials(c))
            .map(|(pid, ..)| pid as u32);
        let kill = |pid: u32| {
            pid > 1
                && pid != own
                && Some(pid) != xwayland
                && rustix::process::Pid::from_raw(pid as i32).is_some_and(|p| {
                    rustix::process::kill_process(p, rustix::process::Signal::KILL).is_ok()
                })
        };
        if self.state.is_x11_surface(window) {
            return self.state.x11_client_pid(window).is_some_and(kill);
        }
        let Some(client) = self.state.client_of_surface(window) else {
            return false;
        };
        if let Some((pid, ..)) = self.client_credentials(client) {
            kill(pid as u32);
        }
        self.kill_client(client);
        true
    }

    pub fn kill_client(&mut self, client: ClientId) {
        let Some(c) = self.state.clients.get(&client) else {
            return;
        };
        let backend_id = c.id();
        c.kill(
            &self.state.dh,
            smithay::reexports::wayland_server::backend::protocol::ProtocolError {
                code: 0,
                object_id: 1,
                object_interface: "wl_display".into(),
                message: "killed by the compositor".into(),
            },
        );
        let _ = self
            .display
            .backend()
            .dispatch_single_client(&mut self.state, backend_id);
        self.after_dispatch();
    }

    fn after_dispatch(&mut self) {
        let gone: Vec<ClientId> = match self.state.disconnected.lock() {
            Ok(mut l) => std::mem::take(&mut *l),
            Err(e) => std::mem::take(&mut *e.into_inner()),
        };
        for c in gone {
            self.state.clients.remove(&c);
            self.state.pings.remove(&c);
            if self
                .state
                .popup_grab
                .as_ref()
                .is_some_and(|g| g.client == c)
            {
                self.state.popup_grab = None;
            }
            self.state.emit(Event::ClientDisconnected { client: c });
        }
        self.state.close_group();
        let trees: Vec<SurfaceId> = self.state.dirty_trees.drain().collect();
        for root in trees {
            self.state.refresh_tree(root);
        }
        let outputs: Vec<OutputId> = self.state.dirty_outputs.drain().collect();
        for o in outputs {
            self.state.arrange_output(o);
        }
        self.state.refresh_windows();
        self.state.refresh_constraints();
    }

    pub fn add_output(&mut self, desc: OutputDesc) -> OutputId {
        self.state.add_output(desc)
    }

    pub fn update_output(&mut self, output: OutputId, desc: OutputDesc) {
        self.state.update_output(output, desc);
    }

    pub fn remove_output(&mut self, output: OutputId) {
        self.state.remove_output(output);
    }

    pub fn set_active_output(&mut self, output: OutputId) {
        if self.state.outputs.contains_key(&output) {
            self.state.active_output = Some(output);
        }
    }

    pub fn usable_area(&self, output: OutputId) -> Option<Rect> {
        self.state.outputs.get(&output).map(|o| o.usable)
    }

    pub fn configure_toplevel(
        &mut self,
        surface: SurfaceId,
        configure: &ToplevelConfigure,
    ) -> Option<ConfigureSerial> {
        if self.state.configure_x11(surface, configure) {
            return None;
        }
        self.state.configure_toplevel(surface, configure)
    }

    pub fn repeat_toplevel_configure(&self, surface: SurfaceId) -> Option<ConfigureSerial> {
        let top = &self.state.toplevels.get(&surface)?.toplevel;
        top.is_initial_configure_sent()
            .then(|| ConfigureSerial(top.send_configure().into()))
    }

    pub fn close_toplevel(&mut self, surface: SurfaceId) {
        if self.state.close_x11(surface) {
            return;
        }
        if let Some(rec) = self.state.toplevels.get(&surface) {
            rec.toplevel.send_close();
        }
    }

    pub fn set_popup_constraint(&mut self, root: SurfaceId, rect: Option<Rect>) {
        match rect {
            Some(r) => self.state.popup_constraints.insert(root, r),
            None => self.state.popup_constraints.remove(&root),
        };
        self.state.reconstrain_popups(root);
    }

    pub fn popup_grab_root(&self) -> Option<SurfaceId> {
        let first = *self.state.popup_grab.as_ref()?.stack.first()?;
        Some(self.state.popup_root(first))
    }

    pub fn dismiss_popup_grab(&mut self) {
        self.state.dismiss_popup_grab();
    }

    pub fn dismiss_popup(&mut self, popup: SurfaceId) {
        self.state.dismiss_popup(popup);
    }

    pub fn popup_geometry(&self, popup: SurfaceId) -> Option<(SurfaceId, Rect)> {
        let p = self.state.popups.get(&popup)?;
        Some((p.parent?, p.geometry))
    }

    pub fn close_layer(&mut self, surface: SurfaceId) {
        if let Some(l) = self.state.layers.get(&surface) {
            l.layer.send_close();
        }
    }

    pub fn set_surface_scale(&mut self, root: SurfaceId, scale: f64) {
        self.state.send_scale(root, scale);
        let popups = self
            .state
            .window_popups
            .get(&root)
            .cloned()
            .unwrap_or_default();
        for p in popups {
            self.state.send_scale(p, scale);
        }
        if self.state.capture.active() {
            self.state
                .capture_source_changed(CaptureSource::Window(root));
        }
    }

    pub fn set_canvas_drop(&mut self, accept: Option<(String, DropAction)>) {
        self.state.set_canvas_accept(accept);
    }

    pub fn start_canvas_drag(
        &mut self,
        mime_types: Vec<String>,
        actions: &[DropAction],
        touch_slot: Option<u32>,
    ) -> bool {
        self.state
            .start_canvas_drag(mime_types, actions, touch_slot)
    }

    pub fn drag_active(&self) -> bool {
        self.state.drag_active()
    }

    pub fn read_canvas_drop(
        &mut self,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        self.state.canvas_drop_receive(mime_type, fd)
    }

    pub fn finish_canvas_drop(&mut self) {
        self.state.canvas_drop_finish();
    }

    pub fn cancel_drag(&mut self) {
        self.state.drag_cancel();
    }

    pub fn automation_reply(&mut self, request: AutomationRequest, json: &str) {
        self.state.automation_reply(request, json);
    }

    pub fn automation_changed(&mut self, revision: u64, scope: u32) {
        self.state.automation_changed(revision, scope);
    }

    pub fn automation_revoke(&mut self) {
        self.state.automation_revoke();
    }

    pub fn automation_status(&self) -> AutomationStatus {
        self.state.automation_status()
    }

    pub fn set_capture_allowed(&mut self, surface: SurfaceId, allowed: bool) {
        self.state.set_capture_allowed(surface, allowed);
    }

    pub fn capture_allowed(&self, surface: SurfaceId) -> bool {
        self.state.capture_allowed(surface)
    }

    pub fn capture_done(
        &mut self,
        frame: CaptureFrameId,
        damage: &[[i32; 4]],
        time: std::time::Duration,
        transform: Transform,
    ) {
        self.state.capture_done(frame, damage, time, transform);
    }

    pub fn capture_failed(&mut self, frame: CaptureFrameId, reason: CaptureFailure) {
        self.state.capture_failed(frame, reason);
    }

    pub fn set_capture_formats(&mut self, formats: std::collections::BTreeMap<u32, Vec<u64>>) {
        self.state.set_capture_formats(formats);
    }

    pub fn stop_capture(&mut self, session: CaptureSessionId) {
        self.state.stop_capture(session);
    }

    pub fn capture_sessions(&self) -> Vec<(CaptureSessionId, CaptureSource, ClientId)> {
        self.state.capture_sessions()
    }

    pub fn set_surface_outputs(&mut self, root: SurfaceId, outputs: &[OutputId]) {
        self.state.set_surface_outputs(root, outputs);
    }

    pub fn window_tree(&self, root: SurfaceId) -> Vec<WindowSurface> {
        self.state.window_entries(root).into_owned()
    }

    pub fn window_root(&self, surface: SurfaceId) -> Option<SurfaceId> {
        self.state.window_root_of(surface)
    }

    pub fn surface_offset(&self, root: SurfaceId, surface: SurfaceId) -> Option<[i32; 2]> {
        self.state
            .window_entries(root)
            .iter()
            .find(|e| e.surface == surface)
            .map(|e| e.offset)
    }

    pub fn tree(&self, root: SurfaceId) -> Option<&[TreeEntry]> {
        self.state.trees.get(&root).map(|v| v.as_slice())
    }

    pub fn surface_client(&self, surface: SurfaceId) -> Option<ClientId> {
        self.state.client_of_surface(surface)
    }

    pub fn surface_role(&self, surface: SurfaceId) -> Option<Role> {
        self.state.surfaces.get(&surface).and_then(|r| r.role)
    }

    pub fn cursor_buffer_hotspot(&self, surface: SurfaceId) -> Option<[i32; 2]> {
        self.state.surfaces.get(&surface)?.cursor_buffer_hotspot()
    }

    pub fn surface_under(&self, root: SurfaceId, point: [f64; 2]) -> Option<(SurfaceId, [f64; 2])> {
        self.state.surface_under(root, point)
    }

    pub fn set_keyboard_focus(&mut self, target: Option<SurfaceId>) {
        self.state.set_keyboard_focus(target);
    }

    pub fn pointer_focus(&self) -> Option<SurfaceId> {
        self.state.pointer_target
    }

    pub fn keyboard_focus(&self) -> Option<SurfaceId> {
        self.state.effective_keyboard_focus()
    }

    pub fn key(&mut self, code: u32, pressed: bool) -> KeyEvent {
        self.state.key(code, pressed)
    }

    pub fn set_keyboard_config(&mut self, config: KeyboardConfig) -> Result<(), Error> {
        self.state.set_keyboard_config(config)
    }

    pub fn set_native_text_field(&mut self, field: Option<TextFieldState>) {
        self.state.set_native_text_field(field);
    }

    pub fn ime_grabs_keys(&self) -> bool {
        self.state.ime_grabs_keys()
    }

    pub fn set_keymap_string(&mut self, keymap: String) -> Result<(), Error> {
        self.state.set_keymap_string(keymap)
    }

    pub fn set_modifier_masks(&mut self, masks: [u32; 4]) {
        if self.state.set_modifier_masks(masks) {
            self.state.send_modifiers_now();
        }
    }

    pub fn forward_key_masks(&mut self, code: u32, pressed: bool, time_ms: u32, masks: [u32; 4]) {
        self.state.forward_key_masks(code, pressed, time_ms, masks);
    }

    pub fn forward_key(&mut self, key: &KeyEvent, time_ms: u32) {
        self.state.forward_key(key, time_ms);
    }

    pub fn pointer_motion(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        self.state.pointer_motion(target, time_ms);
    }

    pub fn pointer_to(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        self.state.pointer_to(target, time_ms);
    }

    pub fn pointer_relative_motion(
        &mut self,
        delta: [f64; 2],
        unaccelerated: [f64; 2],
        time_us: u64,
    ) {
        self.state
            .pointer_relative_motion(delta, unaccelerated, time_us);
    }

    pub fn pointer_button(&mut self, button: u32, pressed: bool, time_ms: u32) {
        self.state.pointer_button(button, pressed, time_ms);
    }

    pub fn pointer_taken(&mut self, time_ms: u32) {
        self.state.pointer_taken(time_ms);
    }

    pub fn pointer_axis(&mut self, axis: &AxisEvent, time_ms: u32) {
        self.state.pointer_axis(axis, time_ms);
    }

    pub fn pointer_gesture(&mut self, gesture: &Gesture, time_ms: u32) {
        self.state.pointer_gesture(gesture, time_ms);
    }

    pub fn touch_down(&mut self, target: Option<(SurfaceId, [f64; 2])>, slot: u32, time_ms: u32) {
        self.state.touch_down(target, slot, time_ms);
    }

    pub fn touch_motion(&mut self, target: Option<(SurfaceId, [f64; 2])>, slot: u32, time_ms: u32) {
        self.state.touch_motion(target, slot, time_ms);
    }

    pub fn touch_up(&mut self, slot: u32, time_ms: u32) {
        self.state.touch_up(slot, time_ms);
    }

    pub fn touch_frame(&mut self) {
        self.state.touch_frame();
    }

    pub fn touch_cancel(&mut self) {
        self.state.touch_cancel();
    }

    pub fn frame_done(&mut self, surface: SurfaceId, time_ms: u32) {
        self.state.frame_done(surface, time_ms);
    }

    pub fn presented(&mut self, surface: SurfaceId, through: CommitSerial, info: &PresentInfo) {
        self.state.presented(surface, through, info);
    }

    pub fn discarded(&mut self, surface: SurfaceId, through: CommitSerial) {
        self.state.discarded(surface, through);
    }

    pub fn release_buffer(&mut self, buffer: BufferId) {
        self.state.buffers.release(buffer);
    }

    pub fn buffer_holds(&self, buffer: BufferId) -> u32 {
        self.state.buffers.holds(buffer)
    }

    pub fn set_dmabuf_feedback(&mut self, config: DmabufConfig) -> Result<(), Error> {
        self.state.set_dmabuf_feedback(config)
    }

    pub fn set_surface_dmabuf_feedback(
        &mut self,
        surface: SurfaceId,
        tranches: Option<Vec<DmabufTranche>>,
    ) -> Result<(), Error> {
        self.state.set_surface_dmabuf_feedback(surface, tranches)
    }

    pub fn set_selection(&mut self, kind: SelectionKind, mime_types: Vec<String>) {
        self.state.set_selection(kind, mime_types);
    }

    pub fn clear_selection(&mut self, kind: SelectionKind) {
        self.state.clear_selection(kind);
    }

    pub fn request_selection(
        &mut self,
        kind: SelectionKind,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        self.state.request_selection(kind, mime_type, fd)
    }

    pub fn confirm_lock(&mut self) {
        self.state.confirm_lock();
    }

    pub fn is_locked(&self) -> bool {
        self.state.is_locked()
    }

    pub fn create_activation_token(&mut self, app_id: Option<String>) -> String {
        self.state.create_activation_token(app_id)
    }
}

fn tracing_free_log(msg: &str) {
    eprintln!("lince-compositor: {msg}");
}
