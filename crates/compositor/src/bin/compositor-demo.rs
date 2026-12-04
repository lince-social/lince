//! Hosts one real Wayland program on a compositor socket of its own, shows its window inside the
//! running compositor (Niri) and logs every commit.
//!
//! ```text
//! compositor-demo [--no-window] [--] PROGRAM [ARGS…]      default program: foot
//! ```
//!
//! The demo plays the Stage's part in the smallest way: it answers configure requests with the
//! size Niri gives its window, copies the program's damaged shared-memory rows through
//! `ShmDesc::copy_rect` into a frame of its own, shows that frame in a Niri window (written into
//! Niri's pool with `pwrite`), releases each program buffer as soon as it is copied, reports
//! presentation at Niri's frame callbacks, and forwards Niri's keyboard and pointer input in
//! surface-local coordinates. Only shared-memory programs are shown; GPU buffers are logged.

use std::os::fd::{AsFd, OwnedFd};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use lince_compositor::*;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const FOOT: &str = "/nix/store/6zh8ihkd4986785dlhgvi1rpq3402c9d-foot-1.28.0/bin/foot";

macro_rules! log {
    ($app:expr, $($arg:tt)*) => {
        eprintln!("[{:8.3}s] {}", $app.started.elapsed().as_secs_f64(), format!($($arg)*))
    };
}

/// A CPU copy of one hosted surface's buffer (premultiplied ARGB or XRGB, 4 bytes a pixel).
struct Image {
    width: i32,
    height: i32,
    opaque: bool,
    data: Vec<u8>,
}

/// The composed window: every surface of the hosted tree, in paint order.
struct Frame {
    width: i32,
    height: i32,
    /// Where the root surface's origin lies in the frame.
    origin: [i32; 2],
    data: Vec<u8>,
}

/// Buffers in a pool of Niri's, written with `pwrite`.
struct NiriBuffers {
    pool_fd: OwnedFd,
    _pool: wl_shm_pool::WlShmPool,
    buffers: Vec<(wl_buffer::WlBuffer, bool)>,
    width: i32,
    height: i32,
    generation: u32,
}

/// Niri's dmabuf feedback, as it arrives.
#[derive(Default)]
struct Feedback {
    main_device: Option<u64>,
    table: Vec<(u32, u64)>,
    formats: std::collections::BTreeMap<u32, Vec<u64>>,
    done: bool,
}

/// Which kind of content the window shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Shm,
    Dmabuf,
}

/// Tag of a Niri buffer made from one of the program's dmabufs.
struct Passthrough(BufferId);

#[derive(Default)]
struct Stats {
    commits: u64,
    bytes: u64,
    last: Option<Instant>,
}

struct App {
    started: Instant,
    comp: Compositor,
    output: OutputId,
    hosted: Option<SurfaceId>,
    hosted_serial: CommitSerial,
    images: std::collections::HashMap<SurfaceId, Image>,
    frame: Option<Frame>,
    typing: Vec<(Instant, u32, bool)>,
    deadline: Option<Instant>,
    dump: Option<String>,
    dirty: bool,
    stats: Stats,
    qh: QueueHandle<App>,
    window: bool,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    cursor_shape: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    configured: bool,
    niri_size: Option<[i32; 2]>,
    frame_pending: bool,
    buffers: Option<NiriBuffers>,
    pointer_device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    frames_shown: u64,
    quit: bool,
    niri_dmabuf: Option<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
    feedback: Feedback,
    mode: Mode,
    passthrough: std::collections::HashMap<BufferId, wl_buffer::WlBuffer>,
    pending_dmabuf: Option<BufferId>,
    attached_holds: std::collections::HashMap<BufferId, u32>,
}

impl App {
    /// Handles what the hosted program did.
    fn handle_compositor_events(&mut self) {
        let mut events = Vec::new();
        self.comp.take_events(&mut events);
        for ev in events {
            match ev {
                Event::ClientConnected { client } => {
                    let cred = self.comp.client_credentials(client);
                    log!(
                        self,
                        "client {client} connected (pid {:?})",
                        cred.map(|c| c.0)
                    );
                }
                Event::ClientDisconnected { client } => log!(self, "client {client} disconnected"),
                Event::ToplevelCreated { surface, client } => {
                    log!(self, "toplevel {surface} created by {client}")
                }
                Event::ToplevelNeedsConfigure {
                    surface,
                    title,
                    app_id,
                    min_size,
                    ..
                } => {
                    log!(
                        self,
                        "toplevel {surface} waits for a configure (title {title:?}, app id {app_id:?}, min {min_size:?})"
                    );
                    if self.hosted.is_none() {
                        self.hosted = Some(surface);
                    }
                    self.comp.set_surface_outputs(surface, &[self.output]);
                    let cfg = ToplevelConfigure {
                        size: self.niri_size,
                        states: ToplevelStates {
                            activated: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let serial = self.comp.configure_toplevel(surface, &cfg);
                    log!(
                        self,
                        "configure {surface} size {:?} → serial {serial:?}",
                        cfg.size
                    );
                    self.comp.set_keyboard_focus(Some(surface));
                }
                Event::TitleChanged { surface, title } => {
                    log!(self, "title of {surface}: {title}");
                    if Some(surface) == self.hosted
                        && let Some(t) = &self.toplevel
                    {
                        t.set_title(format!("Lince compositor demo — {title}"));
                    }
                }
                Event::AppIdChanged { surface, app_id } => {
                    log!(self, "app id of {surface}: {app_id}")
                }
                Event::Mapped { surface, role } => log!(self, "{role:?} {surface} mapped"),
                Event::Unmapped { surface, role } => log!(self, "{role:?} {surface} unmapped"),
                Event::Commit(group) => {
                    for sc in &group.surfaces {
                        self.on_commit(sc);
                    }
                }
                Event::BufferDestroyed { buffer } => {
                    log!(self, "buffer {buffer} destroyed");
                    if let Some(nb) = self.passthrough.remove(&buffer) {
                        nb.destroy();
                    }
                }
                Event::ToplevelDestroyed { surface } => {
                    log!(self, "toplevel {surface} destroyed");
                    if Some(surface) == self.hosted {
                        self.hosted = None;
                    }
                }
                Event::CursorChanged { image, .. } => log!(self, "cursor: {image:?}"),
                Event::SurfaceCreated { .. }
                | Event::SurfaceDestroyed { .. }
                | Event::TreeChanged { .. } => {}
                other => log!(self, "{other:?}"),
            }
        }
    }

    fn on_commit(&mut self, sc: &SurfaceCommit) {
        self.stats.commits += 1;
        let buffer = match &sc.buffer {
            BufferUpdate::Unchanged => "unchanged".to_string(),
            BufferUpdate::Removed => "removed".to_string(),
            BufferUpdate::New(b) => match &b.content {
                BufferContent::Shm(s) => format!(
                    "new {} shm {}x{} {} stride {}",
                    b.id,
                    b.width,
                    b.height,
                    fourcc_name(s.fourcc),
                    s.stride
                ),
                BufferContent::Dmabuf(d) => format!(
                    "new {} dmabuf {}x{} {} modifier {:#x} planes {}",
                    b.id,
                    b.width,
                    b.height,
                    fourcc_name(d.fourcc),
                    d.modifier,
                    d.planes.len()
                ),
                BufferContent::SinglePixel(c) => format!("new {} single pixel {c:?}", b.id),
            },
        };
        let rects = sc.buffer_damage_rects();
        let bbox = rects.iter().fold(Rect::default(), |acc, r| {
            acc.union(&Rect::new(r[0], r[1], r[2], r[3]))
        });
        log!(
            self,
            "commit {} #{} {:?} size {:?} buffer {buffer}; damage {} rect(s) bbox {},{} {}x{}; frame {} feedback {}",
            sc.surface,
            sc.serial.0,
            sc.role,
            sc.size,
            rects.len(),
            bbox.x,
            bbox.y,
            bbox.w,
            bbox.h,
            if sc.wants_frame { "yes" } else { "no" },
            if sc.wants_feedback { "yes" } else { "no" },
        );
        let in_window = self.hosted.is_some_and(|root| {
            self.comp
                .tree(root)
                .is_some_and(|t| t.iter().any(|e| e.surface == sc.surface))
        });
        match &sc.buffer {
            BufferUpdate::New(b)
                if Some(sc.surface) == self.hosted
                    && matches!(b.content, BufferContent::Dmabuf(_)) =>
            {
                if !self.pass_dmabuf(b) {
                    self.comp.release_buffer(b.id);
                }
            }
            BufferUpdate::New(b) => {
                if let BufferContent::Shm(shm) = &b.content {
                    self.copy_from(sc.surface, shm, b.width as i32, b.height as i32, &rects);
                    if Some(sc.surface) == self.hosted {
                        self.mode = Mode::Shm;
                    }
                }
                self.comp.release_buffer(b.id);
            }
            BufferUpdate::Removed => {
                self.images.remove(&sc.surface);
                self.dirty = true;
            }
            BufferUpdate::Unchanged => {}
        }
        if Some(sc.surface) == self.hosted {
            self.hosted_serial = sc.serial;
        }
        if !in_window && Some(sc.surface) != self.hosted {
            let ms = self.started.elapsed().as_millis() as u32;
            self.comp.frame_done(sc.surface, ms);
        }
    }

    /// Makes (once per buffer) a Niri buffer from the program's dmabuf planes and queues it.
    /// The program's hold is kept until Niri releases the buffer.
    fn pass_dmabuf(&mut self, b: &Buffer) -> bool {
        let BufferContent::Dmabuf(d) = &b.content else {
            return false;
        };
        let Some(dmabuf) = self.niri_dmabuf.clone() else {
            return false;
        };
        if !self.window {
            return false;
        }
        if !self.passthrough.contains_key(&b.id) {
            let params = dmabuf.create_params(&self.qh, ());
            for (i, p) in d.planes.iter().enumerate() {
                params.add(
                    p.fd.as_fd(),
                    i as u32,
                    p.offset,
                    p.stride,
                    (d.modifier >> 32) as u32,
                    d.modifier as u32,
                );
            }
            let flags = if d.y_inverted {
                zwp_linux_buffer_params_v1::Flags::YInvert
            } else {
                zwp_linux_buffer_params_v1::Flags::empty()
            };
            let nb = params.create_immed(
                d.width as i32,
                d.height as i32,
                d.fourcc,
                flags,
                &self.qh,
                Passthrough(b.id),
            );
            params.destroy();
            log!(
                self,
                "dmabuf {} handed to Niri unchanged ({}x{} {} modifier {:#x})",
                b.id,
                d.width,
                d.height,
                fourcc_name(d.fourcc),
                d.modifier
            );
            self.passthrough.insert(b.id, nb);
        }
        if let Some(old) = self.pending_dmabuf.replace(b.id) {
            self.comp.release_buffer(old);
        }
        self.mode = Mode::Dmabuf;
        self.dirty = true;
        true
    }

    /// Copies the damaged rows of a program buffer into the surface's image.
    fn copy_from(&mut self, surface: SurfaceId, shm: &ShmDesc, w: i32, h: i32, rects: &[[i32; 4]]) {
        let opaque = shm.fourcc == u32::from_le_bytes(*b"XR24");
        let resized = self
            .images
            .get(&surface)
            .is_none_or(|i| i.width != w || i.height != h);
        if resized {
            self.images.insert(
                surface,
                Image {
                    width: w,
                    height: h,
                    opaque,
                    data: vec![0; (w * h * 4) as usize],
                },
            );
        }
        let Some(img) = self.images.get_mut(&surface) else {
            return;
        };
        img.opaque = opaque;
        let full = [[0, 0, w, h]];
        let rects: &[[i32; 4]] = if resized { &full } else { rects };
        for r in rects {
            let start = ((r[1] * w + r[0]) * 4) as usize;
            if !shm.copy(*r, &mut img.data[start..], (w * 4) as usize) {
                eprintln!("copy of {r:?} failed");
            }
            self.stats.bytes += (r[2] * r[3] * 4) as u64;
        }
        self.dirty = true;
    }

    /// Composes the hosted tree into one frame ("over", premultiplied).
    fn compose(&mut self) {
        let Some(root) = self.hosted else { return };
        let entries: Vec<TreeEntry> = self.comp.tree(root).map(|t| t.to_vec()).unwrap_or_default();
        let mut bounds: Option<Rect> = None;
        for e in &entries {
            if let Some(img) = self.images.get(&e.surface) {
                let r = Rect::new(e.offset[0], e.offset[1], img.width, img.height);
                bounds = Some(bounds.map_or(r, |b| b.union(&r)));
            }
        }
        let Some(b) = bounds else { return };
        let mut data = vec![0u8; (b.w * b.h * 4) as usize];
        for e in &entries {
            let Some(img) = self.images.get(&e.surface) else {
                continue;
            };
            let (ox, oy) = (e.offset[0] - b.x, e.offset[1] - b.y);
            for y in 0..img.height {
                let src =
                    &img.data[(y * img.width * 4) as usize..((y + 1) * img.width * 4) as usize];
                let d0 = (((oy + y) * b.w + ox) * 4) as usize;
                let dst = &mut data[d0..d0 + src.len()];
                if img.opaque {
                    dst.copy_from_slice(src);
                    for px in dst.as_chunks_mut::<4>().0 {
                        px[3] = 0xff;
                    }
                    continue;
                }
                for (d, s) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0)
                {
                    let a = u32::from(s[3]);
                    if a == 255 {
                        d.copy_from_slice(s);
                    } else if a > 0 {
                        for c in 0..4 {
                            d[c] = (u32::from(s[c]) + u32::from(d[c]) * (255 - a) / 255) as u8;
                        }
                    }
                }
            }
        }
        self.frame = Some(Frame {
            width: b.w,
            height: b.h,
            origin: [-b.x, -b.y],
            data,
        });
    }

    fn dump_frame(&self, path: &str) {
        let Some(f) = &self.frame else { return };
        let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
        for px in f.data.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        match std::fs::write(path, out) {
            Ok(()) => log!(self, "frame {}x{} written to {path}", f.width, f.height),
            Err(e) => eprintln!("cannot write {path}: {e}"),
        }
    }

    /// Shows the frame in the Niri window when Niri is ready for one.
    fn present(&mut self) {
        if !self.window || !self.configured || self.frame_pending {
            return;
        }
        let Some(surface) = self.surface.clone() else {
            return;
        };
        if self.mode == Mode::Dmabuf {
            let Some(id) = self.pending_dmabuf.take() else {
                return;
            };
            let Some(nb) = self.passthrough.get(&id) else {
                return;
            };
            surface.attach(Some(nb), 0, 0);
            surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            surface.frame(&self.qh, ());
            surface.commit();
            *self.attached_holds.entry(id).or_insert(0) += 1;
            self.frame_pending = true;
            self.dirty = false;
            return;
        }
        if self.dirty {
            self.compose();
        }
        let (w, h, stride, fourcc) = match &self.frame {
            Some(f) => (f.width, f.height, f.width * 4, u32::from_le_bytes(*b"AR24")),
            None => {
                if self.buffers.is_some() {
                    return;
                }
                (640, 400, 640 * 4, u32::from_le_bytes(*b"XR24"))
            }
        };
        if !self.dirty && self.buffers.is_some() {
            return;
        }
        if self
            .buffers
            .as_ref()
            .is_none_or(|b| b.width != w || b.height != h)
        {
            self.buffers = self.make_buffers(w, h, stride, fourcc);
        }
        let Some(bufs) = self.buffers.as_mut() else {
            return;
        };
        let Some(i) = bufs.buffers.iter().position(|(_, busy)| !busy) else {
            return;
        };
        let offset = (i as i32 * stride * h) as u64;
        let data = self.frame.as_ref().map(|f| f.data.as_slice());
        let placeholder;
        let bytes = match data {
            Some(d) => d,
            None => {
                placeholder = vec![0x20u8; (stride * h) as usize];
                &placeholder
            }
        };
        if rustix::io::pwrite(bufs.pool_fd.as_fd(), bytes, offset).is_err() {
            eprintln!("pwrite into the window's pool failed");
            return;
        }
        bufs.buffers[i].1 = true;
        surface.attach(Some(&bufs.buffers[i].0), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.frame(&self.qh, ());
        surface.commit();
        self.frame_pending = true;
        self.dirty = false;
    }

    fn make_buffers(&mut self, w: i32, h: i32, stride: i32, fourcc: u32) -> Option<NiriBuffers> {
        let shm = self.shm.as_ref()?;
        let count = 3;
        let size = stride * h * count;
        let fd = rustix::fs::memfd_create("lince-demo", rustix::fs::MemfdFlags::CLOEXEC).ok()?;
        rustix::fs::ftruncate(&fd, size as u64).ok()?;
        let pool = shm.create_pool(fd.as_fd(), size, &self.qh, ());
        let generation = self.buffers.as_ref().map(|b| b.generation + 1).unwrap_or(0);
        let format = if fourcc == u32::from_le_bytes(*b"AR24") {
            wl_shm::Format::Argb8888
        } else {
            wl_shm::Format::Xrgb8888
        };
        let buffers = (0..count)
            .map(|i| {
                (
                    pool.create_buffer(
                        i * stride * h,
                        w,
                        h,
                        stride,
                        format,
                        &self.qh,
                        (generation, i as usize),
                    ),
                    false,
                )
            })
            .collect();
        if let Some(old) = self.buffers.take() {
            for (b, _) in old.buffers {
                b.destroy();
            }
        }
        log!(
            self,
            "window buffers {w}x{h} ({} frames in one pool)",
            count
        );
        Some(NiriBuffers {
            pool_fd: fd,
            _pool: pool,
            buffers,
            width: w,
            height: h,
            generation,
        })
    }

    /// Niri showed our frame: tell the program its content was presented.
    fn on_niri_frame(&mut self, time_ms: u32) {
        self.frame_pending = false;
        self.frames_shown += 1;
        if let Some(id) = self.hosted {
            let info = PresentInfo {
                output: self.output,
                time: Duration::from_millis(u64::from(time_ms)),
                refresh_ns: 16_666_667,
                variable_refresh: false,
                seq: self.frames_shown,
                flags: PresentFlags {
                    vsync: true,
                    ..Default::default()
                },
            };
            self.comp.presented(id, self.hosted_serial, &info);
        }
        let now = Instant::now();
        let last = *self.stats.last.get_or_insert(now);
        if now.duration_since(last) >= Duration::from_secs(5) {
            log!(
                self,
                "stats: {} commits, {:.1} MiB copied, {} frames shown",
                self.stats.commits,
                self.stats.bytes as f64 / 1048576.0,
                self.frames_shown
            );
            self.stats.last = Some(now);
        }
    }

    /// Without a Niri window: every frame is "presented" at once.
    fn present_headless(&mut self) {
        if self.dirty {
            self.compose();
            self.dirty = false;
        }
        if let Some(id) = self.hosted {
            let t = self.started.elapsed();
            let info = PresentInfo {
                output: self.output,
                time: t,
                refresh_ns: 16_666_667,
                variable_refresh: false,
                seq: 0,
                flags: PresentFlags::default(),
            };
            self.comp.presented(id, self.hosted_serial, &info);
        }
    }
}

/// US-layout evdev code of a character, and whether it needs Shift.
fn us_key(c: char) -> Option<(u32, bool)> {
    const LETTERS: &[u32] = &[
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17,
        45, 21, 44,
    ];
    Some(match c {
        'a'..='z' => (LETTERS[(c as u8 - b'a') as usize], false),
        'A'..='Z' => (LETTERS[(c as u8 - b'A') as usize], true),
        '1'..='9' => (2 + (c as u8 - b'1') as u32, false),
        '0' => (11, false),
        ' ' => (57, false),
        '\n' => (28, false),
        '-' => (12, false),
        '=' => (13, false),
        '.' => (52, false),
        ',' => (51, false),
        '/' => (53, false),
        ';' => (39, false),
        ':' => (39, true),
        '\'' => (40, false),
        '"' => (40, true),
        '!' => (2, true),
        '|' => (43, true),
        '_' => (12, true),
        _ => return None,
    })
}

/// Key presses and releases that type `text`, starting at `start`, 25 ms apart.
fn typing_script(text: &str, start: Instant) -> Vec<(Instant, u32, bool)> {
    const SHIFT: u32 = 42;
    let mut out = Vec::new();
    let mut t = start;
    let step = Duration::from_millis(25);
    for c in text.chars() {
        let Some((code, shift)) = us_key(c) else {
            continue;
        };
        if shift {
            out.push((t, SHIFT, true));
        }
        out.push((t, code, true));
        t += step;
        out.push((t, code, false));
        if shift {
            out.push((t, SHIFT, false));
        }
        t += step;
    }
    out
}

fn keyboard_from_env() -> KeyboardConfig {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    KeyboardConfig {
        rules: var("XKB_DEFAULT_RULES").unwrap_or_default(),
        model: var("XKB_DEFAULT_MODEL").unwrap_or_default(),
        layout: var("XKB_DEFAULT_LAYOUT").unwrap_or_else(|| "us".into()),
        variant: var("XKB_DEFAULT_VARIANT").unwrap_or_default(),
        options: var("XKB_DEFAULT_OPTIONS"),
        ..KeyboardConfig::default()
    }
}

fn main() {
    let mut window = true;
    let mut type_text: Option<String> = None;
    let mut seconds: Option<f64> = None;
    let mut dump: Option<String> = None;
    let mut args: Vec<String> = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-window" => window = false,
            "--type" => type_text = it.next().map(|t| t.replace("\\n", "\n")),
            "--seconds" => seconds = it.next().and_then(|s| s.parse().ok()),
            "--dump" => dump = it.next(),
            "--" => args.extend(it.by_ref()),
            _ => args.push(a),
        }
    }
    if args.is_empty() {
        args.push(FOOT.into());
    }
    let keyboard = if type_text.is_some() {
        KeyboardConfig::default()
    } else {
        keyboard_from_env()
    };

    let config = Config {
        socket: SocketConfig::Auto,
        keyboard,
        decoration: DecorationPolicy::FollowClient,
        shm_formats: vec![u32::from_le_bytes(*b"AR24"), u32::from_le_bytes(*b"XR24")],
        ..Config::default()
    };
    let mut comp = Compositor::new(config).unwrap_or_else(|e| panic!("compositor: {e}"));
    let socket = comp.socket_name().unwrap_or_default();
    let output = comp.add_output(OutputDesc {
        name: "DEMO-1".into(),
        description: "Lince compositor demo output".into(),
        make: "Lince".into(),
        model: "Demo".into(),
        physical_size_mm: [527, 296],
        mode: [1920, 1080],
        refresh_mhz: 60_000,
        scale: 1.0,
        transform: Transform::Normal,
        position: [0, 0],
    });

    let conn = if window {
        Connection::connect_to_env().ok()
    } else {
        None
    };
    let window = window && conn.is_some();
    let (conn, mut queue) = match conn {
        Some(c) => {
            let q: EventQueue<App> = c.new_event_queue();
            (Some(c), Some(q))
        }
        None => (None, None),
    };
    let qh = match &queue {
        Some(q) => q.handle(),
        None => {
            eprintln!("no window: running headless");
            let c = Connection::from_socket(
                std::os::unix::net::UnixStream::pair()
                    .expect("socketpair")
                    .0,
            )
            .expect("dummy");
            let q: EventQueue<App> = c.new_event_queue();
            let h = q.handle();
            std::mem::forget(q);
            std::mem::forget(c);
            h
        }
    };

    let mut app = App {
        started: Instant::now(),
        comp,
        output,
        hosted: None,
        hosted_serial: CommitSerial(0),
        images: std::collections::HashMap::new(),
        frame: None,
        typing: Vec::new(),
        deadline: None,
        dump: None,
        dirty: false,
        stats: Stats::default(),
        qh: qh.clone(),
        window,
        compositor: None,
        shm: None,
        wm_base: None,
        seat: None,
        cursor_shape: None,
        surface: None,
        xdg_surface: None,
        toplevel: None,
        configured: false,
        niri_size: None,
        frame_pending: false,
        buffers: None,
        pointer_device: None,
        frames_shown: 0,
        quit: false,
        niri_dmabuf: None,
        feedback: Feedback::default(),
        mode: Mode::Shm,
        passthrough: std::collections::HashMap::new(),
        pending_dmabuf: None,
        attached_holds: std::collections::HashMap::new(),
    };
    log!(app, "compositor listening on WAYLAND_DISPLAY={socket}");

    if let (Some(conn), Some(queue)) = (&conn, &mut queue) {
        conn.display().get_registry(&qh, ());
        queue.roundtrip(&mut app).expect("registry roundtrip");
        if let Some(d) = &app.niri_dmabuf {
            d.get_default_feedback(&qh, ());
            queue.roundtrip(&mut app).expect("feedback roundtrip");
        }
        if let (Some(dev), true) = (app.feedback.main_device, app.feedback.done) {
            let formats = std::mem::take(&mut app.feedback.formats);
            let n: usize = formats.values().map(|m| m.len()).sum();
            match app
                .comp
                .set_dmabuf_feedback(DmabufConfig::new(dev, formats))
            {
                Ok(()) => log!(
                    app,
                    "GPU buffers offered: Niri's {n} format/modifier pairs on device {}:{}",
                    dev >> 8,
                    dev & 0xff
                ),
                Err(e) => eprintln!("dmabuf feedback: {e}"),
            }
        }
        let (Some(compositor), Some(wm)) = (app.compositor.clone(), app.wm_base.clone()) else {
            panic!("the parent compositor lacks wl_compositor or xdg_wm_base");
        };
        let surface = compositor.create_surface(&qh, ());
        let xs = wm.get_xdg_surface(&surface, &qh, ());
        let tl = xs.get_toplevel(&qh, ());
        tl.set_title("Lince compositor demo".into());
        tl.set_app_id("social.lince.compositor-demo".into());
        surface.commit();
        app.surface = Some(surface);
        app.xdg_surface = Some(xs);
        app.toplevel = Some(tl);
        queue.roundtrip(&mut app).expect("window roundtrip");
    }

    app.dump = dump;
    app.deadline = seconds.map(|s| app.started + Duration::from_secs_f64(s));
    if let Some(text) = &type_text {
        app.typing = typing_script(text, app.started + Duration::from_millis(1500));
    }
    log!(app, "starting {}", args.join(" "));
    let mut child: Child = Command::new(&args[0])
        .args(&args[1..])
        .env("WAYLAND_DISPLAY", &socket)
        .env_remove("DISPLAY")
        .spawn()
        .unwrap_or_else(|e| panic!("cannot start {}: {e}", args[0]));

    loop {
        if let Some(queue) = &mut queue {
            queue.dispatch_pending(&mut app).expect("dispatch");
        }
        if let Some(conn) = &conn {
            let _ = conn.flush();
        }
        let guard = queue.as_ref().and_then(|q| q.prepare_read());
        let (comp_ready, niri_ready) = {
            let comp_fd = app.comp.poll_fd();
            let mut fds = vec![rustix::event::PollFd::from_borrowed_fd(
                comp_fd,
                rustix::event::PollFlags::IN,
            )];
            if let Some(g) = &guard {
                fds.push(rustix::event::PollFd::from_borrowed_fd(
                    g.connection_fd(),
                    rustix::event::PollFlags::IN,
                ));
            }
            let ns = if app.typing.is_empty() {
                100_000_000
            } else {
                10_000_000
            };
            let timeout = rustix::event::Timespec {
                tv_sec: 0,
                tv_nsec: ns,
            };
            let _ = rustix::event::poll(&mut fds, Some(&timeout));
            let ready = |i: usize| fds.get(i).is_some_and(|f| !f.revents().is_empty());
            (ready(0), ready(1))
        };
        if let Some(g) = guard
            && niri_ready
        {
            let _ = g.read();
        }
        if let Some(queue) = &mut queue {
            queue.dispatch_pending(&mut app).expect("dispatch");
        }
        if comp_ready && let Err(e) = app.comp.dispatch() {
            eprintln!("dispatch: {e}");
        }
        app.handle_compositor_events();
        let now = Instant::now();
        while app.typing.first().is_some_and(|k| k.0 <= now) {
            let (_, code, pressed) = app.typing.remove(0);
            if app.comp.keyboard_focus().is_none() {
                app.comp.set_keyboard_focus(app.hosted);
            }
            let k = app.comp.key(code, pressed);
            app.comp
                .forward_key(&k, app.started.elapsed().as_millis() as u32);
            if app.typing.is_empty() {
                log!(app, "typed the scripted text");
            }
        }
        if app.deadline.is_some_and(|d| now >= d) {
            if app.dirty {
                app.compose();
            }
            if let Some(path) = app.dump.clone() {
                app.dump_frame(&path);
            }
            app.quit = true;
        }
        if app.window {
            app.present();
        } else {
            app.present_headless();
        }
        app.comp.flush();
        if app.quit {
            let _ = child.kill();
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            log!(app, "{} exited: {status}", args[0]);
            break;
        }
    }
    let _ = child.wait();
    log!(
        app,
        "done: {} commits, {} frames shown",
        app.stats.commits,
        app.frames_shown
    );
}

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        app: &mut Self,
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
        match interface.as_str() {
            "wl_compositor" => app.compositor = Some(reg.bind(name, version.min(5), qh, ())),
            "wl_shm" => app.shm = Some(reg.bind(name, 1, qh, ())),
            "xdg_wm_base" => app.wm_base = Some(reg.bind(name, version.min(5), qh, ())),
            "wl_seat" => app.seat = Some(reg.bind(name, version.min(7), qh, ())),
            "wp_cursor_shape_manager_v1" => app.cursor_shape = Some(reg.bind(name, 1, qh, ())),
            "zwp_linux_dmabuf_v1" if version >= 4 => {
                app.niri_dmabuf = Some(reg.bind(name, 4, qh, ()))
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(
        app: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Keyboard) {
                seat.get_keyboard(qh, ());
            }
            if caps.contains(wl_seat::Capability::Pointer) {
                let p = seat.get_pointer(qh, ());
                if let Some(m) = &app.cursor_shape {
                    app.pointer_device = Some(m.get_pointer(&p, qh, ()));
                }
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { .. } => app.comp.set_keyboard_focus(app.hosted),
            wl_keyboard::Event::Leave { .. } => app.comp.set_keyboard_focus(None),
            wl_keyboard::Event::Key {
                key, state, time, ..
            } => {
                let pressed = matches!(state, WEnum::Value(wl_keyboard::KeyState::Pressed));
                let k = app.comp.key(key, pressed);
                app.comp.forward_key(&k, time);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let target = |app: &App, x: f64, y: f64| -> Option<(SurfaceId, [f64; 2])> {
            let root = app.hosted?;
            let o = app.frame.as_ref().map(|f| f.origin).unwrap_or([0, 0]);
            app.comp
                .surface_under(root, [x - f64::from(o[0]), y - f64::from(o[1])])
        };
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface_x,
                surface_y,
                ..
            } => {
                if let Some(d) = &app.pointer_device {
                    d.set_shape(serial, wp_cursor_shape_device_v1::Shape::Default);
                }
                let t = target(app, surface_x, surface_y);
                app.comp.pointer_motion(t, 0);
            }
            wl_pointer::Event::Leave { .. } => app.comp.pointer_motion(None, 0),
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                let t = target(app, surface_x, surface_y);
                app.comp.pointer_motion(t, time);
            }
            wl_pointer::Event::Button {
                time,
                button,
                state,
                ..
            } => {
                let pressed = matches!(state, WEnum::Value(wl_pointer::ButtonState::Pressed));
                app.comp.pointer_button(button, pressed, time);
            }
            wl_pointer::Event::Axis { time, axis, value } => {
                let v = AxisValue {
                    value,
                    ..Default::default()
                };
                let ev = match axis {
                    WEnum::Value(wl_pointer::Axis::HorizontalScroll) => AxisEvent {
                        horizontal: Some(v),
                        ..Default::default()
                    },
                    _ => AxisEvent {
                        vertical: Some(v),
                        ..Default::default()
                    },
                };
                app.comp.pointer_axis(&ev, time);
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for App {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for App {
    fn event(
        app: &mut Self,
        xs: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xs.ack_configure(serial);
            app.configured = true;
            app.dirty = true;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for App {
    fn event(
        app: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                let size = (width > 0 && height > 0).then_some([width, height]);
                if size != app.niri_size {
                    app.niri_size = size;
                    log!(app, "Niri sized the window {size:?}");
                    if let Some(id) = app.hosted {
                        let cfg = ToplevelConfigure {
                            size,
                            states: ToplevelStates {
                                activated: true,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        let serial = app.comp.configure_toplevel(id, &cfg);
                        log!(app, "configure {id} size {size:?} → serial {serial:?}");
                    }
                }
            }
            xdg_toplevel::Event::Close => {
                log!(app, "Niri asked the window to close");
                if let Some(id) = app.hosted {
                    app.comp.close_toplevel(id);
                } else {
                    app.quit = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data } = event {
            app.on_niri_frame(callback_data);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (u32, usize)> for App {
    fn event(
        app: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        tag: &(u32, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(b) = app.buffers.as_mut().filter(|b| b.generation == tag.0)
            && let Some(slot) = b.buffers.get_mut(tag.1)
        {
            slot.1 = false;
        }
    }
}

impl Dispatch<zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_linux_dmabuf_feedback_v1::Event as E;
        match event {
            E::MainDevice { device } => {
                if let Ok(b) = <[u8; 8]>::try_from(device.as_slice()) {
                    app.feedback.main_device = Some(u64::from_ne_bytes(b));
                }
            }
            E::FormatTable { fd, size } => {
                let mut buf = vec![0u8; size as usize];
                if rustix::io::pread(fd.as_fd(), &mut buf, 0).is_ok() {
                    app.feedback.table = buf
                        .as_chunks::<16>()
                        .0
                        .iter()
                        .map(|e| {
                            (
                                u32::from_ne_bytes([e[0], e[1], e[2], e[3]]),
                                u64::from_ne_bytes([
                                    e[8], e[9], e[10], e[11], e[12], e[13], e[14], e[15],
                                ]),
                            )
                        })
                        .collect();
                }
            }
            E::TrancheFormats { indices } => {
                for i in indices.as_chunks::<2>().0 {
                    if let Some(&(fourcc, modifier)) =
                        app.feedback.table.get(u16::from_ne_bytes(*i) as usize)
                    {
                        let mods = app.feedback.formats.entry(fourcc).or_default();
                        if !mods.contains(&modifier) {
                            mods.push(modifier);
                        }
                    }
                }
            }
            E::Done => app.feedback.done = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Passthrough> for App {
    fn event(
        app: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        tag: &Passthrough,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            for _ in 0..app.attached_holds.remove(&tag.0).unwrap_or(0) {
                app.comp.release_buffer(tag.0);
            }
        }
    }
}

impl Dispatch<zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        event: zwp_linux_buffer_params_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_buffer_params_v1::Event::Failed = event {
            log!(app, "Niri refused a passed-through dmabuf");
        }
    }
}

wayland_client::delegate_noop!(App: ignore zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1);
wayland_client::delegate_noop!(App: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(App: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(App: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(App: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
wayland_client::delegate_noop!(App: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
