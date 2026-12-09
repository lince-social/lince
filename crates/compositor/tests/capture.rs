//! Capture under the privacy rule: nothing is captured until allowed (`05u` #14, `01b` R5).
//! A window is listed and capturable only once allowed; forbidding it stops its sessions; a whole
//! output is captured (the Stage leaves out what is not allowed); nothing runs while locked. The
//! test plays the Stage: it fills each frame's buffer and answers. Real clients: grim.

mod common;

use std::collections::HashMap;
use std::io::Read;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use lince_compositor::*;
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as handle_v1, ext_foreign_toplevel_list_v1 as list_v1,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1 as toplevel_src,
    ext_image_capture_source_v1 as source_v1,
    ext_output_image_capture_source_manager_v1 as output_src,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1 as frame_v1, ext_image_copy_capture_manager_v1 as copy_v1,
    ext_image_copy_capture_session_v1 as session_v1,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1 as wlr_frame, zwlr_screencopy_manager_v1 as wlr_manager,
};

const AR24: u32 = u32::from_le_bytes(*b"AR24");
const XR24: u32 = u32::from_le_bytes(*b"XR24");
/// How long one test may take before it fails instead of hanging the run.
const LIMIT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Handle {
    obj: Option<handle_v1::ExtForeignToplevelHandleV1>,
    identifier: String,
    title: String,
    done: u32,
    closed: bool,
}

#[derive(Default, Debug)]
struct Session {
    size: Option<(u32, u32)>,
    shm_formats: Vec<u32>,
    dmabuf_formats: Vec<(u32, Vec<u64>)>,
    done: u32,
    stopped: bool,
}

#[derive(Default, Debug)]
struct Frame {
    transform: Option<u32>,
    damage: Vec<[i32; 4]>,
    time: bool,
    ready: bool,
    failed: Option<u32>,
    /// wlr-screencopy: the advertised shared-memory buffer (format, width, height, stride).
    buffer: Option<(u32, u32, u32, u32)>,
    buffer_done: bool,
}

#[derive(Default)]
struct Cap {
    names: Vec<String>,
    list: Option<list_v1::ExtForeignToplevelListV1>,
    copy: Option<copy_v1::ExtImageCopyCaptureManagerV1>,
    out_src: Option<output_src::ExtOutputImageCaptureSourceManagerV1>,
    top_src: Option<toplevel_src::ExtForeignToplevelImageCaptureSourceManagerV1>,
    wlr: Option<wlr_manager::ZwlrScreencopyManagerV1>,
    shm: Option<wl_shm::WlShm>,
    output: Option<wl_output::WlOutput>,
    handles: Vec<Handle>,
    sessions: HashMap<u32, Session>,
    frames: HashMap<u32, Frame>,
    synced: u32,
}

#[derive(Clone, Copy)]
struct Tag(u32);
struct CapSync(u32);

struct CapClient {
    conn: Connection,
    queue: EventQueue<Cap>,
    qh: QueueHandle<Cap>,
    st: Cap,
    seq: u32,
}

impl CapClient {
    fn new(h: &mut Harness, caps: ClientCaps) -> Self {
        let (server, client) = UnixStream::pair().expect("socketpair");
        server.set_nonblocking(true).expect("nonblocking");
        client.set_nonblocking(true).expect("nonblocking");
        h.comp.insert_client(server, caps).expect("insert client");
        let conn = Connection::from_socket(client).expect("connection");
        let queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut c = CapClient {
            conn,
            queue,
            qh,
            st: Cap::default(),
            seq: 0,
        };
        c.sync(h);
        c.sync(h);
        c
    }

    fn read(&mut self) {
        read_queue(&mut self.queue, &mut self.st);
    }

    /// Round trip with the compositor (its events land in `h.events`).
    fn sync(&mut self, h: &mut Harness) {
        self.seq += 1;
        let seq = self.seq;
        self.conn.display().sync(&self.qh, CapSync(seq));
        for _ in 0..500 {
            self.conn.flush().expect("flush");
            h.pump();
            self.read();
            if self.st.synced >= seq {
                break;
            }
        }
        self.conn.flush().expect("flush");
        h.pump();
        self.read();
    }

    /// An XRGB shared-memory buffer and its backing file.
    fn buffer(&self, w: u32, h: u32) -> (wl_buffer::WlBuffer, std::fs::File) {
        let size = (w * h * 4) as i32;
        let fd = rustix::fs::memfd_create("capture-target", rustix::fs::MemfdFlags::CLOEXEC)
            .expect("memfd");
        rustix::fs::ftruncate(&fd, size as u64).expect("ftruncate");
        let file = std::fs::File::from(fd);
        let pool =
            self.st
                .shm
                .as_ref()
                .expect("wl_shm")
                .create_pool(file.as_fd(), size, &self.qh, ());
        let buffer = pool.create_buffer(
            0,
            w as i32,
            h as i32,
            (w * 4) as i32,
            wl_shm::Format::Xrgb8888,
            &self.qh,
            (),
        );
        pool.destroy();
        (buffer, file)
    }

    fn handle_of(&self, title: &str) -> Option<&Handle> {
        self.st
            .handles
            .iter()
            .find(|h| h.title == title && !h.closed)
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for Cap {
    fn event(
        st: &mut Self,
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
        st.names.push(interface.clone());
        match interface.as_str() {
            "ext_foreign_toplevel_list_v1" => st.list = Some(reg.bind(name, 1, qh, ())),
            "ext_image_copy_capture_manager_v1" => st.copy = Some(reg.bind(name, 1, qh, ())),
            "ext_output_image_capture_source_manager_v1" => {
                st.out_src = Some(reg.bind(name, 1, qh, ()))
            }
            "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                st.top_src = Some(reg.bind(name, 1, qh, ()))
            }
            "zwlr_screencopy_manager_v1" => st.wlr = Some(reg.bind(name, version.min(3), qh, ())),
            "wl_shm" => st.shm = Some(reg.bind(name, 1, qh, ())),
            "wl_output" if st.output.is_none() => {
                st.output = Some(reg.bind(name, version.min(4), qh, ()))
            }
            _ => {}
        }
    }
}

impl Dispatch<wayland_client::protocol::wl_callback::WlCallback, CapSync> for Cap {
    fn event(
        st: &mut Self,
        _: &wayland_client::protocol::wl_callback::WlCallback,
        _: wayland_client::protocol::wl_callback::Event,
        tag: &CapSync,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        st.synced = st.synced.max(tag.0);
    }
}

impl Dispatch<list_v1::ExtForeignToplevelListV1, ()> for Cap {
    fn event(
        st: &mut Self,
        _: &list_v1::ExtForeignToplevelListV1,
        event: list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let list_v1::Event::Toplevel { toplevel } = event {
            st.handles.push(Handle {
                obj: Some(toplevel),
                ..Handle::default()
            });
        }
    }

    event_created_child!(Cap, list_v1::ExtForeignToplevelListV1, [
        list_v1::EVT_TOPLEVEL_OPCODE => (handle_v1::ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<handle_v1::ExtForeignToplevelHandleV1, ()> for Cap {
    fn event(
        st: &mut Self,
        obj: &handle_v1::ExtForeignToplevelHandleV1,
        event: handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(h) = st
            .handles
            .iter_mut()
            .find(|h| h.obj.as_ref().is_some_and(|o| o.id() == obj.id()))
        else {
            return;
        };
        match event {
            handle_v1::Event::Identifier { identifier } => h.identifier = identifier,
            handle_v1::Event::Title { title } => h.title = title,
            handle_v1::Event::Done => h.done += 1,
            handle_v1::Event::Closed => h.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<session_v1::ExtImageCopyCaptureSessionV1, Tag> for Cap {
    fn event(
        st: &mut Self,
        _: &session_v1::ExtImageCopyCaptureSessionV1,
        event: session_v1::Event,
        tag: &Tag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let s = st.sessions.entry(tag.0).or_default();
        match event {
            session_v1::Event::BufferSize { width, height } => s.size = Some((width, height)),
            session_v1::Event::ShmFormat { format } => s.shm_formats.push(match format {
                wayland_client::WEnum::Value(f) => f as u32,
                wayland_client::WEnum::Unknown(f) => f,
            }),
            session_v1::Event::DmabufFormat { format, modifiers } => s.dmabuf_formats.push((
                format,
                modifiers
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|m| u64::from_ne_bytes(*m))
                    .collect(),
            )),
            session_v1::Event::Done => s.done += 1,
            session_v1::Event::Stopped => s.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<frame_v1::ExtImageCopyCaptureFrameV1, Tag> for Cap {
    fn event(
        st: &mut Self,
        _: &frame_v1::ExtImageCopyCaptureFrameV1,
        event: frame_v1::Event,
        tag: &Tag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let f = st.frames.entry(tag.0).or_default();
        match event {
            frame_v1::Event::Transform { transform } => f.transform = Some(u32::from(transform)),
            frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => f.damage.push([x, y, width, height]),
            frame_v1::Event::PresentationTime { .. } => f.time = true,
            frame_v1::Event::Ready => f.ready = true,
            frame_v1::Event::Failed { reason } => f.failed = Some(u32::from(reason)),
            _ => {}
        }
    }
}

impl Dispatch<wlr_frame::ZwlrScreencopyFrameV1, Tag> for Cap {
    fn event(
        st: &mut Self,
        _: &wlr_frame::ZwlrScreencopyFrameV1,
        event: wlr_frame::Event,
        tag: &Tag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let f = st.frames.entry(tag.0).or_default();
        match event {
            wlr_frame::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => f.buffer = Some((u32::from(format), width, height, stride)),
            wlr_frame::Event::BufferDone => f.buffer_done = true,
            wlr_frame::Event::Damage {
                x,
                y,
                width,
                height,
            } => f
                .damage
                .push([x as i32, y as i32, width as i32, height as i32]),
            wlr_frame::Event::Ready { .. } => f.ready = true,
            wlr_frame::Event::Failed => f.failed = Some(0),
            _ => {}
        }
    }
}

macro_rules! ignore {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for Cap {
            fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore!(
    copy_v1::ExtImageCopyCaptureManagerV1,
    output_src::ExtOutputImageCaptureSourceManagerV1,
    toplevel_src::ExtForeignToplevelImageCaptureSourceManagerV1,
    source_v1::ExtImageCaptureSourceV1,
    wlr_manager::ZwlrScreencopyManagerV1,
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_buffer::WlBuffer,
    wl_output::WlOutput
);

/// Fills a capture target with one colour, as the Stage would after rendering.
fn fill(frame: &CaptureFrame, rgb: [u8; 3]) {
    let BufferContent::Shm(s) = &frame.buffer.content else {
        panic!("a shared-memory target")
    };
    let px = if s.fourcc == AR24 || s.fourcc == XR24 {
        [rgb[2], rgb[1], rgb[0], 0xff]
    } else {
        [rgb[0], rgb[1], rgb[2], 0xff]
    };
    let row: Vec<u8> = px
        .iter()
        .copied()
        .cycle()
        .take(s.width as usize * 4)
        .collect();
    let all: Vec<u8> = row
        .iter()
        .copied()
        .cycle()
        .take(row.len() * s.height as usize)
        .collect();
    s.write_rect(
        Rect::new(0, 0, s.width as i32, s.height as i32),
        &all,
        s.width as usize * 4,
    )
    .expect("write the target");
}

fn frames(events: &[Event]) -> Vec<CaptureFrame> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::CaptureFrame(f) => Some(f.clone()),
            _ => None,
        })
        .collect()
}

/// A mapped 300×200 toplevel with a title.
fn window(h: &mut Harness, c: &mut Client, title: &str) -> SurfaceId {
    let (surface, xdg, tl) = c.toplevel();
    tl.set_title(title.into());
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(300, 200, 0xff20_4060, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    std::mem::forget((xdg, tl));
    id
}

fn capture_caps() -> ClientCaps {
    ClientCaps {
        capture: true,
        ..ClientCaps::none()
    }
}

#[test]
fn nothing_is_captured_until_allowed() {
    bounded(LIMIT, || {
        let mut h = Harness::new();
        let mut app = h.client(ClientCaps::none());
        let id = window(&mut h, &mut app, "secret mail");

        let plain = CapClient::new(&mut h, ClientCaps::none());
        assert!(plain.st.copy.is_none() && plain.st.list.is_none() && plain.st.wlr.is_none());

        let mut cap = CapClient::new(&mut h, capture_caps());
        assert!(cap.st.copy.is_some() && cap.st.list.is_some() && cap.st.top_src.is_some());
        assert!(
            cap.st.handles.is_empty(),
            "no window is listed before it is allowed"
        );

        h.comp.set_capture_allowed(id, true);
        assert!(h.comp.capture_allowed(id));
        cap.sync(&mut h);
        let handle = cap.handle_of("secret mail").expect("listed once allowed");
        assert!(handle.done >= 1 && !handle.identifier.is_empty());
        let handle_obj = handle.obj.clone().expect("handle");

        let source = cap
            .st
            .top_src
            .as_ref()
            .expect("source manager")
            .create_source(&handle_obj, &cap.qh, ());
        let session = cap.st.copy.as_ref().expect("copy").create_session(
            &source,
            copy_v1::Options::empty(),
            &cap.qh,
            Tag(1),
        );
        cap.sync(&mut h);
        let s = &cap.st.sessions[&1];
        assert_eq!(s.size, Some((300, 200)));
        assert!(s.shm_formats.contains(&(wl_shm::Format::Xrgb8888 as u32)));
        assert_eq!(s.done, 1);
        let started = h.take();
        assert!(started.iter().any(|e| matches!(e, Event::CaptureSessionStarted { source: CaptureSource::Window(w), .. } if *w == id)));

        let (buffer, file) = cap.buffer(300, 200);
        let frame = session.create_frame(&cap.qh, Tag(10));
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, 300, 200);
        frame.capture();
        cap.sync(&mut h);
        let work = frames(&h.take());
        assert_eq!(work.len(), 1);
        let f = &work[0];
        assert_eq!(f.source, CaptureSource::Window(id));
        assert!(
            f.immediate,
            "the first frame of a session is captured at once"
        );
        assert_eq!([f.buffer.width, f.buffer.height], [300, 200]);
        assert!(f.buffer.first);
        fill(f, [0x12, 0x34, 0x56]);
        h.comp
            .capture_done(f.frame, &[], Duration::from_millis(1234), Transform::Normal);
        cap.sync(&mut h);
        let got = &cap.st.frames[&10];
        assert!(got.ready && got.time);
        assert_eq!(
            got.damage,
            vec![[0, 0, 300, 200]],
            "a session's first frame carries full damage"
        );
        let mut px = [0u8; 4];
        file.read_exact_at(&mut px, 4 * (300 * 100 + 150))
            .expect("read");
        assert_eq!(
            px,
            [0x56, 0x34, 0x12, 0xff],
            "the Stage's pixels reached the client"
        );

        h.comp.set_capture_allowed(id, false);
        cap.sync(&mut h);
        assert!(cap.st.handles.iter().all(|h| h.closed));
        assert!(cap.st.sessions[&1].stopped);
        assert!(
            h.take()
                .iter()
                .any(|e| matches!(e, Event::CaptureSessionEnded { .. }))
        );

        let source2 = cap
            .st
            .top_src
            .as_ref()
            .expect("source manager")
            .create_source(&handle_obj, &cap.qh, ());
        let _s2 = cap.st.copy.as_ref().expect("copy").create_session(
            &source2,
            copy_v1::Options::empty(),
            &cap.qh,
            Tag(2),
        );
        cap.sync(&mut h);
        assert!(cap.st.sessions[&2].stopped);
        assert!(cap.st.sessions[&2].size.is_none());
        assert!(frames(&h.take()).is_empty());
    });
}

#[test]
fn outputs_are_captured_and_capture_stops_when_locking() {
    bounded(LIMIT, || {
        let mut h = Harness::new();
        let mut cap = CapClient::new(&mut h, capture_caps());
        let output = cap.st.output.clone().expect("output");
        let source = cap
            .st
            .out_src
            .as_ref()
            .expect("output sources")
            .create_source(&output, &cap.qh, ());
        let session = cap.st.copy.as_ref().expect("copy").create_session(
            &source,
            copy_v1::Options::PaintCursors,
            &cap.qh,
            Tag(1),
        );
        cap.sync(&mut h);
        assert_eq!(cap.st.sessions[&1].size, Some((1920, 1080)));
        let o = h.output;
        assert!(h.take().iter().any(|e| matches!(e, Event::CaptureSessionStarted { source: CaptureSource::Output(x), paint_cursors: true, .. } if *x == o)));

        let (buffer, _file) = cap.buffer(1920, 1080);
        for (tag, damage) in [
            (10u32, vec![[5, 5, 10, 10]]),
            (11, vec![[100, 200, 30, 40]]),
        ] {
            let frame = session.create_frame(&cap.qh, Tag(tag));
            frame.attach_buffer(&buffer);
            frame.damage_buffer(0, 0, 1920, 1080);
            frame.capture();
            cap.sync(&mut h);
            let work = frames(&h.take());
            assert_eq!(work.len(), 1);
            assert_eq!(work[0].source, CaptureSource::Output(o));
            assert!(work[0].paint_cursors);
            assert_eq!(work[0].immediate, tag == 10);
            assert_eq!(
                work[0].buffer.first,
                tag == 10,
                "the target keeps its id across frames"
            );
            h.comp.capture_done(
                work[0].frame,
                &damage,
                Duration::from_secs(7),
                Transform::Normal,
            );
            cap.sync(&mut h);
            frame.destroy();
        }
        assert_eq!(cap.st.frames[&10].damage, vec![[0, 0, 1920, 1080]]);
        assert_eq!(cap.st.frames[&11].damage, vec![[100, 200, 30, 40]]);

        let frame = session.create_frame(&cap.qh, Tag(12));
        frame.attach_buffer(&buffer);
        frame.capture();
        cap.sync(&mut h);
        let pending = frames(&h.take());
        assert_eq!(pending.len(), 1);
        let mut locker = h.client(ClientCaps {
            session_lock: true,
            ..ClientCaps::none()
        });
        let _lock = locker
            .state
            .g
            .lock_manager
            .clone()
            .expect("lock manager")
            .lock(&locker.qh, ());
        h.roundtrip(&mut [&mut locker]);
        cap.sync(&mut h);
        assert_eq!(
            cap.st.frames[&12].failed,
            Some(frame_v1::FailureReason::Stopped as u32)
        );
        assert!(cap.st.sessions[&1].stopped);
        let ev = h.take();
        assert!(ev.iter().any(
            |e| matches!(e, Event::CaptureFrameCancelled { frame } if *frame == pending[0].frame)
        ));
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::CaptureSessionEnded { .. }))
        );
        h.comp
            .capture_done(pending[0].frame, &[], Duration::ZERO, Transform::Normal);

        let source2 = cap
            .st
            .out_src
            .as_ref()
            .expect("output sources")
            .create_source(&output, &cap.qh, ());
        let _s2 = cap.st.copy.as_ref().expect("copy").create_session(
            &source2,
            copy_v1::Options::empty(),
            &cap.qh,
            Tag(2),
        );
        cap.sync(&mut h);
        assert!(cap.st.sessions[&2].stopped);
        assert!(h.take().iter().any(|e| matches!(
            e,
            Event::CaptureRefused {
                source: CaptureSource::Output(_),
                ..
            }
        )));
    });
}

#[test]
fn screencopy_regions_and_resized_outputs() {
    bounded(LIMIT, || {
        let mut h = Harness::new();
        let mut cap = CapClient::new(&mut h, capture_caps());
        let output = cap.st.output.clone().expect("output");
        let wlr = cap.st.wlr.clone().expect("wlr-screencopy");

        let mut desc = output_desc();
        desc.scale = 2.0;
        h.comp.update_output(h.output, desc);
        cap.sync(&mut h);
        let frame = wlr.capture_output_region(1, &output, 10, 20, 100, 50, &cap.qh, Tag(1));
        cap.sync(&mut h);
        let f = &cap.st.frames[&1];
        assert_eq!(
            f.buffer,
            Some((wl_shm::Format::Xrgb8888 as u32, 200, 100, 800))
        );
        assert!(f.buffer_done);
        let (buffer, file) = cap.buffer(200, 100);
        frame.copy(&buffer);
        cap.sync(&mut h);
        let work = frames(&h.take());
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].region, Some(Rect::new(10, 20, 100, 50)));
        assert!(work[0].immediate && work[0].paint_cursors);
        fill(&work[0], [1, 2, 3]);
        h.comp.capture_done(
            work[0].frame,
            &[],
            Duration::from_millis(5),
            Transform::Normal,
        );
        cap.sync(&mut h);
        assert!(cap.st.frames[&1].ready);
        let mut px = [0u8; 4];
        file.read_exact_at(&mut px, 0).expect("read");
        assert_eq!(px, [3, 2, 1, 0xff]);

        let frame2 = wlr.capture_output(0, &output, &cap.qh, Tag(2));
        cap.sync(&mut h);
        let (w, hh) = cap.st.frames[&2]
            .buffer
            .map(|b| (b.1, b.2))
            .expect("buffer");
        let (buffer2, _f2) = cap.buffer(w, hh);
        frame2.copy_with_damage(&buffer2);
        cap.sync(&mut h);
        let work = frames(&h.take());
        assert_eq!(work.len(), 1);
        assert!(!work[0].immediate, "copy_with_damage waits for new content");
        let mut desc = output_desc();
        desc.mode = [1280, 720];
        h.comp.update_output(h.output, desc);
        cap.sync(&mut h);
        assert_eq!(cap.st.frames[&2].failed, Some(0));
        assert!(h.take().iter().any(
            |e| matches!(e, Event::CaptureFrameCancelled { frame } if *frame == work[0].frame)
        ));
    });
}

fn grim_available() -> bool {
    Command::new("grim")
        .arg("-h")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// Runs grim on its own connection (`WAYLAND_SOCKET`), playing the Stage for every frame.
fn run_grim(h: &mut Harness, args: &[&str], rgb: [u8; 3]) -> (bool, Vec<u8>, String) {
    let (server, client) = UnixStream::pair().expect("socketpair");
    server.set_nonblocking(true).expect("nonblocking");
    h.comp
        .insert_client(server, capture_caps())
        .expect("insert grim");
    rustix::io::fcntl_setfd(&client, rustix::io::FdFlags::empty()).expect("inheritable");
    let mut child = Command::new("grim")
        .args(args)
        .env("WAYLAND_SOCKET", client.as_raw_fd().to_string())
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn grim");
    drop(client);
    let mut out = child.stdout.take().expect("stdout");
    let mut err = child.stderr.take().expect("stderr");
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = out.read_to_end(&mut v);
        v
    });
    let start = Instant::now();
    let status = loop {
        h.pump();
        for f in frames(&h.take()) {
            fill(&f, rgb);
            h.comp
                .capture_done(f.frame, &[], Duration::from_millis(16), Transform::Normal);
        }
        h.comp.flush();
        if let Some(status) = child.try_wait().expect("wait grim") {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "grim did not finish"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    let mut stderr = String::new();
    let _ = err.read_to_string(&mut stderr);
    (status.success(), reader.join().expect("reader"), stderr)
}

/// Width, height and the first pixel of a binary PPM.
fn ppm(bytes: &[u8]) -> (u32, u32, [u8; 3]) {
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
        while bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..i]).to_string());
    }
    i += 1;
    assert_eq!(fields[0], "P6");
    (
        fields[1].parse().expect("width"),
        fields[2].parse().expect("height"),
        [bytes[i], bytes[i + 1], bytes[i + 2]],
    )
}

#[test]
fn grim_captures_the_output_and_only_allowed_windows() {
    if !grim_available() {
        eprintln!("skipped: grim not found");
        return;
    }
    let mut h = Harness::new();
    let (ok, image, err) = run_grim(&mut h, &["-t", "ppm", "-"], [0x10, 0x80, 0xf0]);
    assert!(ok, "grim failed: {err}");
    assert_eq!(ppm(&image), (1920, 1080, [0x10, 0x80, 0xf0]));

    let mut app = h.client(ClientCaps::none());
    let id = window(&mut h, &mut app, "editor");
    h.comp.set_capture_allowed(id, true);
    let mut cap = CapClient::new(&mut h, capture_caps());
    let ident = cap.handle_of("editor").expect("listed").identifier.clone();
    let (ok, image, err) = run_grim(
        &mut h,
        &["-T", &ident, "-t", "ppm", "-"],
        [0xaa, 0xbb, 0xcc],
    );
    assert!(ok, "grim failed: {err}");
    assert_eq!(ppm(&image), (300, 200, [0xaa, 0xbb, 0xcc]));

    h.comp.set_capture_allowed(id, false);
    cap.sync(&mut h);
    let (ok, image, _) = run_grim(&mut h, &["-T", &ident, "-t", "ppm", "-"], [0, 0, 0]);
    assert!(!ok && image.is_empty());
}

#[test]
fn capture_targets_use_the_stages_render_formats() {
    bounded(LIMIT, || {
        let ab24 = u32::from_le_bytes(*b"AB24");
        let nv12 = u32::from_le_bytes(*b"NV12");
        let mut sampling = std::collections::BTreeMap::new();
        sampling.insert(XR24, vec![0u64, 0x0100_0000_0000_0001]);
        sampling.insert(nv12, vec![0u64]);
        let mut render = std::collections::BTreeMap::new();
        render.insert(XR24, vec![0u64]);
        let config = Config {
            dmabuf: Some(DmabufConfig::new((226 << 8) | 128, sampling)),
            capture_formats: Some(render),
            ..Config::default()
        };
        let mut h = Harness::with_config(config);
        let mut cap = CapClient::new(&mut h, capture_caps());
        let output = cap.st.output.clone().expect("output");
        let source = cap
            .st
            .out_src
            .as_ref()
            .expect("output sources")
            .create_source(&output, &cap.qh, ());
        let _session = cap.st.copy.as_ref().expect("copy").create_session(
            &source,
            copy_v1::Options::empty(),
            &cap.qh,
            Tag(1),
        );
        cap.sync(&mut h);
        assert_eq!(cap.st.sessions[&1].dmabuf_formats, vec![(XR24, vec![0])]);

        let mut render = std::collections::BTreeMap::new();
        render.insert(ab24, vec![0u64]);
        h.comp.set_capture_formats(render);
        cap.sync(&mut h);
        let s = &cap.st.sessions[&1];
        assert_eq!(s.done, 2);
        assert_eq!(s.dmabuf_formats.last(), Some(&(ab24, vec![0])));
    });
}
