//! The protocol side of the interface core: other programs' windows, through Smithay, on the
//! Stage thread.
//!
//! A [`Compositor`] owns the Wayland display and every global. It is a library, not a loop: the
//! Stage puts [`Compositor::poll_fd`] in its own epoll set, calls [`Compositor::dispatch`] when it
//! is readable, takes the [`Event`]s that dispatch produced, answers with calls (configure, focus,
//! input in surface-local coordinates, frame done, presentation feedback, buffer release) and
//! ends its turn with [`Compositor::flush`]. Nothing here blocks, and nothing starts a thread
//! except Smithay's X11 reader while Xwayland runs: requests that need slow work (reading a
//! selection or a drop, copying shared memory, filling a capture) hand descriptors to the caller.
//!
//! Design: `04c` C7 and C12, `02d` Part 9, `02e` Part 10; the gaps this crate fills are in its
//! `DECISIONS.md`.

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

/// The Wayland server of the interface core. See the crate documentation.
pub struct Compositor {
    display: Display<State>,
    state: State,
    socket: Option<ListeningSocket>,
    epoll: OwnedFd,
    /// Runs Smithay's X11 window manager (its X11 reader and selection transfers).
    event_loop: smithay::reexports::calloop::EventLoop<'static, State>,
    /// The Xwayland server, while it starts and runs.
    xwayland: Option<smithay::xwayland::XWayland>,
    xwayland_starting: bool,
    /// The deadline of the earliest ping not yet answered (W-09): a one-shot timer in the
    /// pollable set, armed only while a ping is out and a timeout is set.
    ping_timer: OwnedFd,
    ping_armed: bool,
}

const EPOLL_DISPLAY: u64 = 0;
const EPOLL_SOCKET: u64 = 1;
const EPOLL_LOOP: u64 = 2;
const EPOLL_XWAYLAND: u64 = 3;
const EPOLL_PINGS: u64 = 4;

/// The ping timer fires this much after a deadline, so the ping it was armed for has run out
/// by the clock `check_pings` reads.
const PING_MARGIN: std::time::Duration = std::time::Duration::from_millis(2);

impl Compositor {
    /// Creates the display and every global. With [`SocketConfig::Auto`] or
    /// [`SocketConfig::Named`] it also listens for clients.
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

    /// Name of the listening socket in `XDG_RUNTIME_DIR` (the value for `WAYLAND_DISPLAY`).
    pub fn socket_name(&self) -> Option<String> {
        self.socket
            .as_ref()
            .and_then(|s| s.socket_name())
            .map(|n| n.to_string_lossy().into_owned())
    }

    /// A file descriptor that becomes readable when [`Compositor::dispatch`] has work: a client
    /// connected or sent requests.
    pub fn poll_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }

    /// Accepts new clients, handles every pending request, and sends what that produced.
    /// Never blocks.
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
                self.insert_client(stream, caps)?;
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

    /// Arms the ping timer for the earliest ping not yet reported, unless it is armed (pings go
    /// out in time order, so an armed timer is never later than a new deadline).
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

    /// Starts Xwayland for X11 programs (`Xwayland` is looked up in `xwayland_dir` first, then
    /// on `PATH`). Returns the X display number at once; [`Event::XwaylandReady`] follows when
    /// the server and its window manager run. X11 windows then arrive as ordinary windows.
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

    /// The client that is the Xwayland server.
    pub fn xwayland_client(&self) -> Option<ClientId> {
        self.state.xwayland_client.as_ref().map(|(_, id)| *id)
    }

    /// Whether a surface belongs to an X11 window.
    pub fn is_x11(&self, surface: SurfaceId) -> bool {
        self.state.is_x11_surface(surface)
    }

    /// Starts the X11 window manager once Xwayland is ready.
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

    /// Sends buffered events to clients. Call once at the end of each turn in which calls were
    /// made outside [`Compositor::dispatch`].
    pub fn flush(&mut self) {
        let _ = self.display.flush_clients();
    }

    /// Moves every event produced since the last call into `out`.
    pub fn take_events(&mut self, out: &mut Vec<Event>) {
        out.append(&mut self.state.events);
    }

    /// Adds a client connected through an already-open socket: a helper started by the Program
    /// (`WAYLAND_SOCKET`), or a test client. `caps` decides which privileged globals it sees.
    pub fn insert_client(
        &mut self,
        stream: UnixStream,
        caps: ClientCaps,
    ) -> Result<ClientId, Error> {
        let data = self.state.new_client_state(caps);
        let id = data.id;
        let client = self
            .display
            .handle()
            .insert_client(stream, Arc::new(data))?;
        self.state.clients.insert(id, client);
        self.state.emit(Event::ClientConnected { client: id });
        Ok(id)
    }

    /// Process id, user id and group id of a client, from its socket.
    pub fn client_credentials(&self, client: ClientId) -> Option<(i32, u32, u32)> {
        let c = self.state.clients.get(&client)?;
        let cred = c.get_credentials(&self.state.dh).ok()?;
        Some((cred.pid, cred.uid, cred.gid))
    }

    /// Announces a tablet to programs.
    pub fn add_tablet(&mut self, desc: &TabletDesc) -> TabletId {
        self.state.add_tablet(desc)
    }

    pub fn remove_tablet(&mut self, tablet: TabletId) {
        self.state.remove_tablet(tablet);
    }

    /// Announces a tool (it may be used with any tablet).
    pub fn add_tablet_tool(&mut self, desc: &ToolDesc) -> TabletToolId {
        self.state.add_tablet_tool(desc)
    }

    pub fn remove_tablet_tool(&mut self, tool: TabletToolId) {
        self.state.remove_tablet_tool(tool);
    }

    /// The tool moved over a program surface (surface-local position) or over nothing, with the
    /// axes that changed. Proximity in and out follow from the target.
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

    /// The tip touched the tablet, or left it.
    pub fn tablet_tool_tip(&mut self, tool: TabletToolId, down: bool, time_ms: u32) {
        self.state.tablet_tool_tip(tool, down, time_ms);
    }

    /// A button on the tool (evdev code: `BTN_STYLUS`, `BTN_STYLUS2`, …).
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

    /// The tool left the tablet's range.
    pub fn tablet_tool_proximity_out(&mut self, tool: TabletToolId, time_ms: u32) {
        self.state.tablet_tool_proximity_out(tool, time_ms);
    }

    /// Pings the program owning a window (`xdg_wm_base.ping`, or `_NET_WM_PING` for an X11
    /// window); false when it cannot be pinged (neither, or an X11 window that does not take part
    /// in the protocol). See [`Self::check_pings`].
    pub fn ping(&mut self, window: SurfaceId) -> bool {
        let sent = self.state.ping(window);
        if sent {
            self.arm_ping_timer();
        }
        sent
    }

    /// With a timeout, the compositor judges pings itself (W-09): each ping arms a one-shot timer
    /// in the pollable set for its deadline, and the `dispatch` it wakes reports a program that
    /// has not answered by then, exactly as [`Self::check_pings`] would. Nothing runs while no
    /// ping is out. `None` (the default): the caller checks.
    pub fn set_ping_timeout(&mut self, timeout: Option<std::time::Duration>) {
        self.state.ping_timeout = timeout;
        self.arm_ping_timer();
    }

    /// Reports, once each, programs that have not answered a ping within `timeout`
    /// ([`Event::ClientUnresponsive`], for X11 windows [`Event::WindowUnresponsive`]); a late
    /// answer gives [`Event::ClientResponsive`] / [`Event::WindowResponsive`]. The
    /// Stage owns the clock: it pings (say, every second while a program has input) and checks.
    pub fn check_pings(&mut self, timeout: std::time::Duration) {
        self.state.check_pings(timeout);
    }

    /// The process of an X11 window's program (`_NET_WM_PID`), when it said: Xwayland's client
    /// is every X11 program's, so one that stopped answering is ended by its pid.
    pub fn x11_pid(&self, window: SurfaceId) -> Option<u32> {
        self.state.x11_pid(window)
    }

    /// Ends the program that owns a window, for a user who closes it while it does not answer
    /// (W-09): its process is killed (SIGKILL) — a Wayland program by the pid its connection
    /// carries, an X11 program by the pid the X server knows for its window — and a Wayland
    /// program's connection is closed. Never the compositor's own process, nor Xwayland's.
    /// Returns whether anything was ended.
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

    /// Disconnects a client.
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

    /// Announces an output (`wl_output` and `xdg_output`).
    pub fn add_output(&mut self, desc: OutputDesc) -> OutputId {
        self.state.add_output(desc)
    }

    /// Changes an output's mode, scale, transform or position; re-arranges its layer surfaces.
    pub fn update_output(&mut self, output: OutputId, desc: OutputDesc) {
        self.state.update_output(output, desc);
    }

    /// Removes an output; its layer surfaces are closed.
    pub fn remove_output(&mut self, output: OutputId) {
        self.state.remove_output(output);
    }

    /// The output given to layer surfaces that name none (the focused output).
    pub fn set_active_output(&mut self, output: OutputId) {
        if self.state.outputs.contains_key(&output) {
            self.state.active_output = Some(output);
        }
    }

    /// What exclusive zones leave of an output, in its logical coordinates.
    pub fn usable_area(&self, output: OutputId) -> Option<Rect> {
        self.state.outputs.get(&output).map(|o| o.usable)
    }

    /// Configures a window: size, states, bounds, decoration. Returns the serial the window will
    /// ack (see [`SurfaceCommit::acked_configure`]), or `None` when nothing changed or the window
    /// has not made its initial commit yet (the configure is then sent at that commit).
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

    /// Asks a window to close (`xdg_toplevel.close`).
    pub fn close_toplevel(&mut self, surface: SurfaceId) {
        if self.state.close_x11(surface) {
            return;
        }
        if let Some(rec) = self.state.toplevels.get(&surface) {
            rec.toplevel.send_close();
        }
    }

    /// Where the popups of a window may go, in the window's window-geometry coordinates: the
    /// usable rectangle mapped into the window while it is axis-aligned, `None` otherwise
    /// (`02d` §9.2). Reactive popups are placed again.
    pub fn set_popup_constraint(&mut self, root: SurfaceId, rect: Option<Rect>) {
        match rect {
            Some(r) => self.state.popup_constraints.insert(root, r),
            None => self.state.popup_constraints.remove(&root),
        };
        self.state.reconstrain_popups(root);
    }

    /// The window (toplevel or layer surface) whose popups hold the running popup grab, if any.
    pub fn popup_grab_root(&self) -> Option<SurfaceId> {
        let first = *self.state.popup_grab.as_ref()?.stack.first()?;
        Some(self.state.popup_root(first))
    }

    /// Dismisses every popup of the running popup grab (`xdg_popup.popup_done`, newest first) and
    /// gives the keyboard back: the user pressed somewhere outside the grabbing program.
    pub fn dismiss_popup_grab(&mut self) {
        self.state.dismiss_popup_grab();
    }

    /// Dismisses a popup (and those above it in its grab).
    pub fn dismiss_popup(&mut self, popup: SurfaceId) {
        self.state.dismiss_popup(popup);
    }

    /// Placement of a popup relative to its parent's window geometry.
    pub fn popup_geometry(&self, popup: SurfaceId) -> Option<(SurfaceId, Rect)> {
        let p = self.state.popups.get(&popup)?;
        Some((p.parent?, p.geometry))
    }

    /// Asks a layer surface to close.
    pub fn close_layer(&mut self, surface: SurfaceId) {
        if let Some(l) = self.state.layers.get(&surface) {
            l.layer.send_close();
        }
    }

    /// The preferred scale of a window (`02d` D6, X-05): fractional where the program supports
    /// it, the integer above otherwise; to its subsurfaces and its open popups with theirs (new
    /// ones inherit it).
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

    /// During a drag, what the native canvas accepts: one of the MIME types the drag offers and
    /// an action, or `None` to refuse (the default). The dragging program sees the choice while
    /// the Stage's pointer target is the canvas (`None`); a release there gives
    /// [`Event::CanvasDrop`], a release over a refusing canvas cancels the drag.
    pub fn set_canvas_drop(&mut self, accept: Option<(String, DropAction)>) {
        self.state.set_canvas_accept(accept);
    }

    /// Starts a drag of native content (a card, a file, text) that programs may take (`05d` §11,
    /// the mirror of a drop on the canvas): the canvas offers `mime_types` with `actions`. From
    /// now the pointer — or the touch point `touch_slot` — drives it as it drives a program's
    /// drag: targets name program surfaces or nothing (the canvas), and programs see no pointer.
    /// A program the drag passes over gets an offer; its choice comes back as
    /// [`Event::CanvasDragTarget`]. A release over a program that accepted drops there
    /// ([`Event::DragEnded`], validated): it asks for the data with [`Event::CanvasDragSend`]
    /// and ends with [`Event::CanvasDragFinished`]. A release anywhere else ends the drag
    /// unvalidated, and the native drop is the Stage's. Returns false, starting nothing, while a
    /// drag runs, while locked, or when nothing is offered.
    pub fn start_canvas_drag(
        &mut self,
        mime_types: Vec<String>,
        actions: &[DropAction],
        touch_slot: Option<u32>,
    ) -> bool {
        self.state
            .start_canvas_drag(mime_types, actions, touch_slot)
    }

    /// Whether a drag runs: pointer and touch targets then name drop targets.
    pub fn drag_active(&self) -> bool {
        self.state.drag_active()
    }

    /// Reads the data of a drop on the canvas: the dragging program writes `mime_type` into `fd`
    /// (a pipe's write end; a worker reads the other end). More than one type may be read.
    pub fn read_canvas_drop(
        &mut self,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        self.state.canvas_drop_receive(mime_type, fd)
    }

    /// The Stage has the dropped data: the dragging program is told the drop finished.
    pub fn finish_canvas_drop(&mut self) {
        self.state.canvas_drop_finish();
    }

    /// Ends the drag now (Escape), or gives up a drop on the canvas not yet finished: the
    /// dragging program is told it was cancelled.
    pub fn cancel_drag(&mut self) {
        self.state.drag_cancel();
    }

    /// Answers a helper's request ([`Event::AutomationSnapshot`], [`Event::AutomationInvoke`])
    /// with the reply's JSON, at most [`control::RESPONSE_LIMIT`] bytes. A request that no longer
    /// waits (its helper left, it was cancelled) takes nothing.
    pub fn automation_reply(&mut self, request: AutomationRequest, json: &str) {
        self.state.automation_reply(request, json);
    }

    /// The desktop's state as helpers read it changed in `scope` (the contract's change bits) and
    /// is at `revision` now: subscribers are told.
    pub fn automation_changed(&mut self, revision: u64, scope: u32) {
        self.state.automation_changed(revision, scope);
    }

    /// Ends every helper's automation binding ("Revoke automation connections").
    pub fn automation_revoke(&mut self) {
        self.state.automation_revoke();
    }

    /// Helpers bound for automation now, and their unanswered requests.
    pub fn automation_status(&self) -> AutomationStatus {
        self.state.automation_status()
    }

    /// Allows or forbids capturing a window. Allowed windows are listed for capture clients;
    /// forbidding one unlists it and stops its sessions. Whole outputs need no permission: the
    /// Stage leaves out of them everything not allowed.
    pub fn set_capture_allowed(&mut self, surface: SurfaceId, allowed: bool) {
        self.state.set_capture_allowed(surface, allowed);
    }

    pub fn capture_allowed(&self, surface: SurfaceId) -> bool {
        self.state.capture_allowed(surface)
    }

    /// The Stage filled a frame. `damage` is what changed since the session's previous frame, in
    /// buffer coordinates (the first frame is always reported whole); `time` is when the content
    /// was presented (CLOCK_MONOTONIC); `transform` is how the picture lies in the buffer.
    pub fn capture_done(
        &mut self,
        frame: CaptureFrameId,
        damage: &[[i32; 4]],
        time: std::time::Duration,
        transform: Transform,
    ) {
        self.state.capture_done(frame, damage, time, transform);
    }

    /// The Stage could not fill a frame.
    pub fn capture_failed(&mut self, frame: CaptureFrameId, reason: CaptureFailure) {
        self.state.capture_failed(frame, reason);
    }

    /// The dmabuf formats the Stage can render capture frames into (verified colour
    /// attachments); running sessions get the new constraints. Also settable at start through
    /// [`Config::capture_formats`].
    pub fn set_capture_formats(&mut self, formats: std::collections::BTreeMap<u32, Vec<u64>>) {
        self.state.set_capture_formats(formats);
    }

    /// Ends a capture session (the person stopped sharing).
    pub fn stop_capture(&mut self, session: CaptureSessionId) {
        self.state.stop_capture(session);
    }

    /// Sessions running now, for a "being captured" indicator.
    pub fn capture_sessions(&self) -> Vec<(CaptureSessionId, CaptureSource, ClientId)> {
        self.state.capture_sessions()
    }

    /// Which outputs show a surface tree.
    pub fn set_surface_outputs(&mut self, root: SurfaceId, outputs: &[OutputId]) {
        self.state.set_surface_outputs(root, outputs);
    }

    /// Every visible surface of a window — subsurfaces, then popups with theirs — in paint order,
    /// offsets from the root surface's origin; as reported by [`Event::WindowTreeChanged`].
    pub fn window_tree(&self, root: SurfaceId) -> Vec<WindowSurface> {
        self.state.window_entries(root).into_owned()
    }

    /// The window a surface belongs to: the root surface of its toplevel (xdg or X11), bar or
    /// lock surface, through subsurfaces and popups.
    pub fn window_root(&self, surface: SurfaceId) -> Option<SurfaceId> {
        self.state.window_root_of(surface)
    }

    /// Offset of a surface inside its window (from the root surface's origin), for turning
    /// window-local coordinates into the surface's own during an implicit grab.
    pub fn surface_offset(&self, root: SurfaceId, surface: SurfaceId) -> Option<[i32; 2]> {
        self.state
            .window_entries(root)
            .iter()
            .find(|e| e.surface == surface)
            .map(|e| e.offset)
    }

    /// The flattened subsurface tree of a root, as last reported.
    pub fn tree(&self, root: SurfaceId) -> Option<&[TreeEntry]> {
        self.state.trees.get(&root).map(|v| v.as_slice())
    }

    /// The client that owns a surface.
    pub fn surface_client(&self, surface: SurfaceId) -> Option<ClientId> {
        self.state.client_of_surface(surface)
    }

    /// The role of a surface, once it has one.
    pub fn surface_role(&self, surface: SurfaceId) -> Option<Role> {
        self.state.surfaces.get(&surface).and_then(|r| r.role)
    }

    /// Which surface of a window takes input at a point given in the root surface's local
    /// coordinates — popups first, then subsurfaces top-down, honouring input regions — and the
    /// point in that surface's own coordinates.
    pub fn surface_under(&self, root: SurfaceId, point: [f64; 2]) -> Option<(SurfaceId, [f64; 2])> {
        self.state.surface_under(root, point)
    }

    /// Gives the keyboard to a surface, or to nobody. While locked only lock surfaces can have
    /// it; while a popup grab is active its newest popup does. Pointer constraints follow it: the
    /// window that loses the keyboard frees the pointer, and the one under the pointer that
    /// gains it may lock or confine it (I-04).
    pub fn set_keyboard_focus(&mut self, target: Option<SurfaceId>) {
        self.state.set_keyboard_focus(target);
    }

    /// The surface the pointer is on now, as the caller last moved it (none over the canvas,
    /// during a drag, or while locked away from programs).
    pub fn pointer_focus(&self) -> Option<SurfaceId> {
        self.state.pointer_target
    }

    /// The surface that receives keys now.
    pub fn keyboard_focus(&self) -> Option<SurfaceId> {
        self.state.effective_keyboard_focus()
    }

    /// Updates the keymap with a key (evdev code) and interprets it. Call for every key, whoever
    /// receives it; then [`Compositor::forward_key`] when it goes to a program.
    pub fn key(&mut self, code: u32, pressed: bool) -> KeyEvent {
        self.state.key(code, pressed)
    }

    /// Replaces the keymap (layouts, variant, options) and the repeat settings; programs receive
    /// the new keymap at once.
    pub fn set_keyboard_config(&mut self, config: KeyboardConfig) -> Result<(), Error> {
        self.state.set_keyboard_config(config)
    }

    /// A native field gained the text focus or changed (`Some`), or lost it (`None`). The input
    /// method is activated for it, and its updates arrive as [`Event::NativeIme`].
    pub fn set_native_text_field(&mut self, field: Option<TextFieldState>) {
        self.state.set_native_text_field(field);
    }

    /// The input method holds the keyboard for the active text field: route keys for a native
    /// field through [`Compositor::forward_key`] while this is true.
    pub fn ime_grabs_keys(&self) -> bool {
        self.state.ime_grabs_keys()
    }

    /// Replaces the keymap with XKB text: the Stage's host keymap (the parent compositor's when
    /// nested, the configured one on the displays). Programs receive it at once.
    pub fn set_keymap_string(&mut self, keymap: String) -> Result<(), Error> {
        self.state.set_keymap_string(keymap)
    }

    /// Takes the modifier state from the Stage's xkb masks `[depressed, latched, locked,
    /// layout]`; call before giving a program the keyboard so it enters with the right modifiers.
    pub fn set_modifier_masks(&mut self, masks: [u32; 4]) {
        if self.state.set_modifier_masks(masks) {
            self.state.send_modifiers_now();
        }
    }

    /// A key the Stage routed to the focused program, with the xkb masks after it. The Stage's
    /// xkb state is the only one that interprets keys; this sends the modifiers (when they
    /// changed) and the key, through the input method's grab when it holds the keyboard.
    pub fn forward_key_masks(&mut self, code: u32, pressed: bool, time_ms: u32, masks: [u32; 4]) {
        self.state.forward_key_masks(code, pressed, time_ms, masks);
    }

    /// Delivers an interpreted key to the focused program.
    pub fn forward_key(&mut self, key: &KeyEvent, time_ms: u32) {
        self.state.forward_key(key, time_ms);
    }

    /// The pointer is over `target` at a surface-local position, or over no program surface.
    /// Nothing reaches the surface that holds the active lock, and a confined pointer stays on
    /// its surface, clamped into the region (I-11).
    pub fn pointer_motion(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        self.state.pointer_motion(target, time_ms);
    }

    /// Puts the pointer where the button or scroll frame that follows is routed, as
    /// [`Self::pointer_motion`] does, except that nothing is sent when it is there already: a
    /// click is no motion (I-11).
    pub fn pointer_to(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        self.state.pointer_to(target, time_ms);
    }

    /// Relative motion (logical px, accelerated and not; the device time in µs) for the surface
    /// under the pointer, whose program reads it through `zwp_relative_pointer_v1` — with a lock
    /// it is all the program gets. Nothing during a drag.
    pub fn pointer_relative_motion(
        &mut self,
        delta: [f64; 2],
        unaccelerated: [f64; 2],
        time_us: u64,
    ) {
        self.state
            .pointer_relative_motion(delta, unaccelerated, time_us);
    }

    /// A button (evdev code, e.g. `BTN_LEFT` = 0x110) changed on the surface under the pointer.
    pub fn pointer_button(&mut self, button: u32, pressed: bool, time_ms: u32) {
        self.state.pointer_button(button, pressed, time_ms);
    }

    /// The caller takes the pointer for a gesture of its own: the interactive move or resize a
    /// program asked for ([`Event::MoveRequested`], [`Event::ResizeRequested`]). The program with
    /// the pointer hears `leave`; the buttons held are released on the seat's record, heard by no
    /// program (W-10). Motion and buttons go nowhere until the caller routes the pointer again.
    pub fn pointer_taken(&mut self, time_ms: u32) {
        self.state.pointer_taken(time_ms);
    }

    /// A scroll over the surface under the pointer.
    pub fn pointer_axis(&mut self, axis: &AxisEvent, time_ms: u32) {
        self.state.pointer_axis(axis, time_ms);
    }

    /// A touchpad gesture for the program under the pointer.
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

    /// Sends every waiting frame callback of a surface (`wl_callback.done`). For surfaces shown
    /// nowhere, at the reduced rate the Stage chooses (`02d` D14); visible ones use
    /// [`Compositor::presented`].
    pub fn frame_done(&mut self, surface: SurfaceId, time_ms: u32) {
        self.state.frame_done(surface, time_ms);
    }

    /// The surface's content up to commit `through` was shown at a flip: its frame callbacks are
    /// done and its presentation feedback is sent — presented for the newest commit, discarded for
    /// commits it superseded.
    pub fn presented(&mut self, surface: SurfaceId, through: CommitSerial, info: &PresentInfo) {
        self.state.presented(surface, through, info);
    }

    /// Content of the commits up to `through` will never be shown (the Stage replaced it before a
    /// flip): their presentation feedback is discarded. Frame callbacks wait for the next
    /// [`Compositor::presented`] or [`Compositor::frame_done`].
    pub fn discarded(&mut self, surface: SurfaceId, through: CommitSerial) {
        self.state.discarded(surface, through);
    }

    /// Gives back one hold on a buffer (one per [`BufferUpdate::New`]). The program gets
    /// `wl_buffer.release` when the last hold is gone.
    pub fn release_buffer(&mut self, buffer: BufferId) {
        self.state.buffers.release(buffer);
    }

    /// Holds the caller still has on a buffer.
    pub fn buffer_holds(&self, buffer: BufferId) -> u32 {
        self.state.buffers.holds(buffer)
    }

    /// Sets or replaces the GPU buffer formats offered to programs (linux-dmabuf v4 feedback),
    /// for a Stage that knows its device only after the compositor exists.
    pub fn set_dmabuf_feedback(&mut self, config: DmabufConfig) -> Result<(), Error> {
        self.state.set_dmabuf_feedback(config)
    }

    /// Per-surface dmabuf feedback for direct scan-out: `tranches` (a plane's formats, flagged
    /// scan-out, on the scan-out device) are preferred before the default ones while the Stage
    /// could put the surface on a plane; `None` returns it to the default feedback.
    pub fn set_surface_dmabuf_feedback(
        &mut self,
        surface: SurfaceId,
        tranches: Option<Vec<DmabufTranche>>,
    ) -> Result<(), Error> {
        self.state.set_surface_dmabuf_feedback(surface, tranches)
    }

    /// Makes the caller (a native editor) the owner of a selection, offering these types.
    pub fn set_selection(&mut self, kind: SelectionKind, mime_types: Vec<String>) {
        self.state.set_selection(kind, mime_types);
    }

    /// Clears a selection.
    pub fn clear_selection(&mut self, kind: SelectionKind) {
        self.state.clear_selection(kind);
    }

    /// Asks the program that owns a selection to write it as `mime_type` into `fd` (the write end
    /// of a pipe whose read end a worker reads).
    pub fn request_selection(
        &mut self,
        kind: SelectionKind,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        self.state.request_selection(kind, mime_type, fd)
    }

    /// Tells the locker the session is locked: call once every presentable output has shown a
    /// locked frame (`01b` R2).
    pub fn confirm_lock(&mut self) {
        self.state.confirm_lock();
    }

    pub fn is_locked(&self) -> bool {
        self.state.is_locked()
    }

    /// An activation token for a program the caller launches (`XDG_ACTIVATION_TOKEN`).
    pub fn create_activation_token(&mut self, app_id: Option<String>) -> String {
        self.state.create_activation_token(app_id)
    }
}

/// Startup diagnostics go to standard error; the crate has no logger of its own.
fn tracing_free_log(msg: &str) {
    eprintln!("lince-compositor: {msg}");
}
