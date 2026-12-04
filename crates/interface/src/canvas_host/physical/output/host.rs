//! A dedicated xdg-shell toplevel for a calibrated surface. The compositor
//! receives only the opaque image supplied by the installation. A separate,
//! permanently black shm buffer remains available while both image buffers are busy.
use lince_wire::Wake;
use rustix::event::{PollFd, PollFlags, poll};
use std::{
    env,
    fs::File,
    io,
    net::Shutdown,
    os::{
        fd::AsFd,
        unix::{fs::FileExt, net::UnixStream},
    },
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
        viewporter::client::{wp_viewport, wp_viewporter},
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

#[derive(Clone, Debug)]
pub(crate) enum Display {
    /// A sibling window of the nested Stage on its parent desktop.
    Nested,
    /// The name or path of the Stage compositor's listening socket in a direct session.
    Direct(String),
}

impl Display {
    fn path(&self) -> Result<PathBuf, String> {
        let socket = match self {
            Self::Nested => PathBuf::from(env::var_os("WAYLAND_DISPLAY").ok_or(
                "The parent desktop has no named Wayland display for a projection window.",
            )?),
            Self::Direct(socket) => PathBuf::from(socket),
        };
        if socket.as_os_str().is_empty() {
            return Err("The projection display has no socket name.".into());
        }
        if socket.is_absolute() {
            return Ok(socket);
        }
        let runtime = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("The projection display needs its Wayland runtime directory.")?;
        Ok(runtime.join(socket))
    }
}

const WAIT: Duration = Duration::from_secs(4);

struct Mail {
    sequence: u64,
    blank: u64,
    confirmed: u64,
    latest: Option<(u64, Arc<[u8]>)>,
    error: Option<String>,
}

struct Shared {
    mail: Mutex<Mail>,
    changed: Condvar,
    wake: Arc<Wake>,
    socket: UnixStream,
}

impl Shared {
    fn mail(&self) -> MutexGuard<'_, Mail> {
        self.mail.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self, reason: String) {
        {
            let mut mail = self.mail();
            mail.error.get_or_insert(reason);
            mail.latest = None;
        }
        let _ = self.socket.shutdown(Shutdown::Both);
        self.changed.notify_all();
        self.wake.notify_always();
    }

    fn wait_black(&self, sequence: u64) -> Result<(), String> {
        let (mail, _) = self
            .changed
            .wait_timeout_while(self.mail(), WAIT, |m| {
                m.error.is_none() && m.confirmed < sequence
            })
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(error) = &mail.error {
            return Err(error.clone());
        }
        if mail.confirmed >= sequence {
            return Ok(());
        }
        drop(mail);
        let error = "The projector compositor did not acknowledge the black window.".to_string();
        self.finish(error.clone());
        Err(error)
    }
}

pub(crate) struct Window {
    shared: Arc<Shared>,
    bytes: usize,
}

impl Window {
    /// Returns after the compositor processed the first, black commit.
    pub(crate) fn open(display: &Display, title: &str, size: [u32; 2]) -> Result<Self, String> {
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        if !size.iter().all(|n| (1..=8192).contains(n)) || pixels > 16_777_216 {
            return Err(
                "The projector's configured resolution is outside the window budget.".into(),
            );
        }
        if title.trim().is_empty() || title.len() > 512 || title.contains('\0') {
            return Err("Choose a displayable surface name.".into());
        }
        let stream = UnixStream::connect(display.path()?)
            .map_err(|e| format!("Opening the projection display: {e}"))?;
        let conn = Connection::from_socket(stream.try_clone().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let wake = Wake::eventfd_always().map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared {
            mail: Mutex::new(Mail {
                sequence: 1,
                blank: 1,
                confirmed: 0,
                latest: None,
                error: None,
            }),
            changed: Condvar::new(),
            wake,
            socket: stream,
        });
        let thread_shared = shared.clone();
        let title = title.to_owned();
        thread::Builder::new()
            .name("projection-window".into())
            .spawn(move || {
                if let Err(e) = serve(conn, &thread_shared, title, size) {
                    thread_shared.finish(e);
                }
            })
            .map_err(|e| e.to_string())?;
        let window = Self {
            shared,
            bytes: pixels as usize * 4,
        };
        window.shared.wait_black(1)?;
        Ok(window)
    }

    /// Replaces any queued picture. The image is packed RGBA8, one opaque output pixel per texel.
    pub(crate) fn present(&self, pixels: Arc<[u8]>) -> Result<(), String> {
        if pixels.len() != self.bytes {
            return Err("The projection image does not match this window’s resolution.".into());
        }
        let mut mail = self.shared.mail();
        if let Some(error) = &mail.error {
            return Err(error.clone());
        }
        mail.sequence += 1;
        mail.latest = Some((mail.sequence, pixels));
        drop(mail);
        self.shared.wake.notify();
        Ok(())
    }

    /// A blank is a barrier. Later pictures can be published only after the compositor
    /// acknowledged that blank. Closing the connection removes an unresponsive window.
    pub(crate) fn blank(&self) -> Result<(), String> {
        let sequence = {
            let mut mail = self.shared.mail();
            if let Some(error) = &mail.error {
                return Err(error.clone());
            }
            if mail.sequence != mail.blank {
                mail.sequence += 1;
                mail.blank = mail.sequence;
                mail.latest = None;
            }
            mail.sequence
        };
        self.shared.wake.notify();
        self.shared.wait_black(sequence)
    }

    pub(crate) fn status(&self) -> Result<(), String> {
        self.shared.mail().error.clone().map_or(Ok(()), Err)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.shared.finish("Projection window closed.".into());
    }
}

struct Buffer {
    file: File,
    proxy: wl_buffer::WlBuffer,
}

impl Buffer {
    fn create(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<State>,
        size: [u32; 2],
        slot: usize,
    ) -> Result<Self, String> {
        let fd = rustix::fs::memfd_create(c"lince-projection", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(|e| e.to_string())?;
        let file = File::from(fd);
        let [width, height] = size.map(|n| n as i32);
        let len = width * height * 4;
        file.set_len(len as u64).map_err(|e| e.to_string())?;
        let pool = shm.create_pool(file.as_fd(), len, qh, ());
        let proxy = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Xrgb8888,
            qh,
            slot,
        );
        pool.destroy();
        Ok(Self { file, proxy })
    }

    fn write(&self, rgba: &[u8], scratch: &mut [u8]) -> io::Result<()> {
        let block = scratch.len();
        for (index, source) in rgba.chunks(block).enumerate() {
            let dest = &mut scratch[..source.len()];
            for (src, dst) in source.chunks_exact(4).zip(dest.chunks_exact_mut(4)) {
                let xrgb = u32::from_be_bytes([0, src[0], src[1], src[2]]);
                dst.copy_from_slice(&xrgb.to_ne_bytes());
            }
            self.file.write_all_at(dest, (index * block) as u64)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct State {
    configured: bool,
    new_configure: bool,
    closed: bool,
    confirmed: u64,
    busy: [bool; 2],
    preferred_scale: i32,
    fractional_scale: Option<u32>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        e: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            shell.pong(serial);
        }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        s: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        e: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Close = e {
            s.closed = true;
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        s: &mut Self,
        surface: &xdg_surface::XdgSurface,
        e: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = e {
            surface.ack_configure(serial);
            s.configured = true;
            s.new_configure = true;
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, usize> for State {
    fn event(
        s: &mut Self,
        _: &wl_buffer::WlBuffer,
        e: wl_buffer::Event,
        slot: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = e
            && let Some(busy) = s.busy.get_mut(*slot)
        {
            *busy = false;
        }
    }
}
impl Dispatch<wl_callback::WlCallback, u64> for State {
    fn event(
        s: &mut Self,
        _: &wl_callback::WlCallback,
        e: wl_callback::Event,
        seq: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = e {
            s.confirmed = s.confirmed.max(*seq);
        }
    }
}
delegate_noop!(State: ignore wl_compositor::WlCompositor);
impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_surface::WlSurface,
        e: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::PreferredBufferScale { factor } = e {
            s.preferred_scale = factor.max(1);
        }
    }
}
impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        e: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e {
            s.fractional_scale = Some(scale.max(1));
        }
    }
}
delegate_noop!(State: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);

fn serve(conn: Connection, shared: &Shared, title: String, size: [u32; 2]) -> Result<(), String> {
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor =
        globals.bind(&qh, 1..=6, ()).map_err(|e| e.to_string())?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let surface = compositor.create_surface(&qh, ());
    let role = shell.get_xdg_surface(&surface, &qh, ());
    let top = role.get_toplevel(&qh, ());
    let viewport = globals
        .bind::<wp_viewporter::WpViewporter, _, _>(&qh, 1..=1, ())
        .ok()
        .map(|v| v.get_viewport(&surface, &qh, ()));
    let _fractional = viewport
        .as_ref()
        .and_then(|_| {
            globals
                .bind::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, _, _>(
                    &qh,
                    1..=1,
                    (),
                )
                .ok()
        })
        .map(|m| m.get_fractional_scale(&surface, &qh, ()));
    top.set_title(title);
    top.set_app_id("social.lince.Projector".into());
    let [width, height] = size.map(|n| n as i32);
    top.set_min_size(width, height);
    top.set_max_size(width, height);
    role.set_window_geometry(0, 0, width, height);
    surface.commit();

    let black = Buffer::create(&shm, &qh, size, 2)?;
    let buffers = [
        Buffer::create(&shm, &qh, size, 0)?,
        Buffer::create(&shm, &qh, size, 1)?,
    ];
    let mut scratch = vec![0; 65536];
    let mut state = State::default();
    let mut sent_blank = 0;
    let mut logical = [width, height];
    let attach = |b: &Buffer, [w, h]: [i32; 2]| {
        surface.attach(Some(&b.proxy), 0, 0);
        surface.damage(0, 0, w, h);
        surface.commit();
    };
    loop {
        queue
            .dispatch_pending(&mut state)
            .map_err(|e| e.to_string())?;
        if state.closed {
            return Err("The projector window was closed.".into());
        }
        if state.configured {
            let integer = state.preferred_scale.max(1);
            let scaled = if viewport.is_some() {
                let per_120 = state
                    .fractional_scale
                    .map(f64::from)
                    .unwrap_or_else(|| 120. * f64::from(integer));
                size.map(|n| (120. * f64::from(n) / per_120).round().max(1.) as i32)
            } else if width % integer == 0 && height % integer == 0 {
                [width / integer, height / integer]
            } else {
                [width, height]
            };
            if scaled != logical {
                logical = scaled;
                let [w, h] = scaled;
                if let Some(v) = &viewport {
                    v.set_destination(w, h);
                } else {
                    surface.set_buffer_scale(width / w);
                }
                top.set_min_size(w, h);
                top.set_max_size(w, h);
                role.set_window_geometry(0, 0, w, h);
                surface.commit();
            } else if state.new_configure && sent_blank != 0 {
                surface.commit();
            }
            state.new_configure = false;
        }
        let mut mail = shared.mail();
        if let Some(reason) = &mail.error {
            return Err(reason.clone());
        }
        if state.confirmed > mail.confirmed {
            mail.confirmed = state.confirmed;
            shared.changed.notify_all();
        }
        if state.configured && mail.blank > sent_blank {
            attach(&black, logical);
            sent_blank = mail.blank;
            conn.display().sync(&qh, sent_blank);
        }
        let image = if state.configured && state.confirmed >= mail.blank {
            state
                .busy
                .iter()
                .position(|b| !*b)
                .and_then(|slot| mail.latest.take().map(|(seq, rgba)| (slot, seq, rgba)))
        } else {
            None
        };
        drop(mail);
        if let Some((slot, seq, rgba)) = image {
            buffers[slot]
                .write(&rgba, &mut scratch)
                .map_err(|e| e.to_string())?;
            let mail = shared.mail();
            if mail.error.is_none() && seq > mail.blank {
                attach(&buffers[slot], logical);
                state.busy[slot] = true;
            }
        }

        let mut events = PollFlags::IN;
        match queue.flush() {
            Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {
                events |= PollFlags::OUT
            }
            other => other.map_err(|e| e.to_string())?,
        }
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let wake_fd = shared
            .wake
            .fd()
            .ok_or("The projection worker has no wake descriptor.")?;
        let mut fds = [
            PollFd::from_borrowed_fd(read.connection_fd(), events),
            PollFd::from_borrowed_fd(wake_fd, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            other => {
                other.map_err(|e| e.to_string())?;
            }
        }
        let server = fds[0].revents();
        let wake = fds[1].revents().contains(PollFlags::IN);
        if server.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
            return Err("The projection display disconnected.".into());
        }
        if wake {
            shared.wake.drain();
        }
        if server.contains(PollFlags::IN) {
            match read.read() {
                Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => (),
                other => {
                    other.map_err(|e| e.to_string())?;
                }
            }
        }
    }
}
