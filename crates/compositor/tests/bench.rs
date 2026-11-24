//! Cost of the protocol side on the Stage thread, measured in process with real clients.
//! Ignored by default; run in an optimized profile under the measuring lock:
//!
//! ```text
//! cargo test --profile fast -p lince-compositor --test bench -- --ignored --nocapture --test-threads 1
//! ```
//!
//! Only the compositor's side is timed: `dispatch()` (with `take_events`) for a commit, the
//! result calls the Stage makes back (`presented`, `release_buffer`, `flush`), and input calls.

mod common;

use std::time::{Duration, Instant};

use common::*;
use lince_compositor::*;
use wayland_client::protocol::wl_surface;

fn pct(mut v: Vec<Duration>) -> String {
    v.sort();
    let at = |p: f64| v[((v.len() as f64 - 1.0) * p).round() as usize].as_secs_f64() * 1e6;
    format!(
        "n {:5}  p50 {:7.2} µs  p95 {:7.2} µs  p99 {:7.2} µs  max {:8.2} µs",
        v.len(),
        at(0.50),
        at(0.95),
        at(0.99),
        v[v.len() - 1].as_secs_f64() * 1e6
    )
}

fn mapped(h: &mut Harness, c: &mut Client, w: i32, hh: i32) -> (wl_surface::WlSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(w, hh, 0xff00_0000, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    std::mem::forget(xdg);
    (surface, id)
}

/// A window committing `n` frames, two buffers in turn, `damage` each, with a frame callback;
/// the Stage answers each with presented + release, as on a flip.
fn commit_loop(label: &str, w: i32, hh: i32, damage: (i32, i32, i32, i32), extra_clients: usize, n: usize) {
    let mut h = Harness::new();
    let mut others: Vec<Client> = Vec::new();
    for _ in 0..extra_clients {
        let mut o = h.client(ClientCaps::none());
        mapped(&mut h, &mut o, 400, 300);
        others.push(o);
    }
    let mut c = h.client(ClientCaps::none());
    let (surface, id) = mapped(&mut h, &mut c, w, hh);
    let bufs = [c.shm_buffer(w, hh, 0xff11_2233, 2), c.shm_buffer(w, hh, 0xff44_5566, 3)];
    let info = PresentInfo {
        output: h.output,
        time: Duration::from_millis(1),
        refresh_ns: 16_666_667,
        variable_refresh: false,
        seq: 1,
        flags: PresentFlags::default(),
    };
    let mut t_dispatch = Vec::with_capacity(n);
    let mut t_results = Vec::with_capacity(n);
    let mut events = Vec::new();
    for i in 0..n {
        surface.attach(Some(&bufs[i % 2]), 0, 0);
        surface.damage_buffer(damage.0, damage.1, damage.2, damage.3);
        surface.frame(&c.qh, FrameTag(i as u32));
        surface.commit();
        c.conn.flush().expect("flush");
        let t0 = Instant::now();
        h.comp.dispatch().expect("dispatch");
        h.comp.take_events(&mut events);
        let t1 = Instant::now();
        let mut serial = CommitSerial(0);
        let mut buffer = None;
        for e in events.drain(..) {
            if let Event::Commit(g) = e {
                for sc in g.surfaces {
                    serial = sc.serial;
                    if let BufferUpdate::New(b) = sc.buffer {
                        buffer = Some(b.id);
                    }
                }
            }
        }
        let t2 = Instant::now();
        h.comp.presented(id, serial, &info);
        if let Some(b) = buffer {
            h.comp.release_buffer(b);
        }
        h.comp.flush();
        let t3 = Instant::now();
        t_dispatch.push(t1 - t0);
        t_results.push(t3 - t2);
        c.read();
    }
    println!("{label}");
    println!("  dispatch of one commit      {}", pct(t_dispatch));
    println!("  presented + release + flush {}", pct(t_results));
}

#[test]
#[ignore = "measurement; run under the measuring lock"]
fn bench_commits() {
    commit_loop("terminal 800×600, one character cell damaged", 800, 600, (96, 26, 12, 13), 0, 4000);
    commit_loop("video 1920×1080, full damage", 1920, 1080, (0, 0, 1920, 1080), 0, 4000);
    commit_loop("terminal among 30 other windows", 800, 600, (96, 26, 12, 13), 30, 4000);
}

#[test]
#[ignore = "measurement; run under the measuring lock"]
fn bench_input() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let _kb = c.keyboard();
    let _ptr = c.pointer();
    let (_s, id) = mapped(&mut h, &mut c, 800, 600);
    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut c]);

    let n = 20_000;
    let mut t_motion = Vec::with_capacity(n);
    for i in 0..n {
        let p = [(i % 700) as f64 + 0.5, (i % 500) as f64 + 0.25];
        let t0 = Instant::now();
        h.comp.pointer_motion(Some((id, p)), i as u32);
        t_motion.push(t0.elapsed());
        if i % 64 == 0 {
            h.comp.flush();
            c.read();
        }
    }
    let mut t_key = Vec::with_capacity(n);
    for i in 0..n {
        let t0 = Instant::now();
        let k = h.comp.key(30, i % 2 == 0);
        h.comp.forward_key(&k, i as u32);
        t_key.push(t0.elapsed());
        if i % 64 == 0 {
            h.comp.flush();
            c.read();
        }
    }
    let mut t_idle = Vec::with_capacity(n);
    for _ in 0..n {
        let t0 = Instant::now();
        h.comp.dispatch().expect("dispatch");
        t_idle.push(t0.elapsed());
    }
    // Keys with the Stage's masks: the masks stay, or change every other key (Shift).
    let mut t_masks = Vec::with_capacity(n);
    for i in 0..n {
        let t0 = Instant::now();
        h.comp.forward_key_masks(30, i % 2 == 0, i as u32, [0, 0, 0, 0]);
        t_masks.push(t0.elapsed());
        if i % 64 == 0 {
            h.comp.flush();
            c.read();
        }
    }
    let mut t_masks_mod = Vec::with_capacity(n);
    for i in 0..n {
        let t0 = Instant::now();
        h.comp.forward_key_masks(42, i % 2 == 0, i as u32, [if i % 2 == 0 { 1 } else { 0 }, 0, 0, 0]);
        t_masks_mod.push(t0.elapsed());
        if i % 64 == 0 {
            h.comp.flush();
            c.read();
        }
    }
    println!("input");
    println!("  pointer motion (enter, then motion + frame) {}", pct(t_motion));
    println!("  key interpreted + forwarded                 {}", pct(t_key));
    println!("  key with the Stage's masks, unchanged       {}", pct(t_masks));
    println!("  key with the Stage's masks, Shift changing  {}", pct(t_masks_mod));
    println!("  dispatch with nothing pending               {}", pct(t_idle));
}

#[test]
#[ignore = "measurement; run under the measuring lock"]
fn bench_drag_and_capture() {
    const BTN_LEFT: u32 = 0x110;
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_pa, _pb) = (a.pointer(), b.pointer());
    let (dda, _ddb) = (a.data_device(), b.data_device());
    let (sa, ida) = mapped(&mut h, &mut a, 400, 300);
    let (_sb, idb) = mapped(&mut h, &mut b, 400, 300);
    h.comp.pointer_motion(Some((ida, [5.0, 5.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    h.deliver(&mut [&mut a, &mut b]);
    let press = a.state.buttons.last().expect("press").0;
    let src = a.state.g.ddm.as_ref().expect("ddm").create_data_source(&a.qh, ());
    src.offer("text/uri-list".into());
    dda.start_drag(Some(&src), &sa, None, press);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(h.comp.drag_active());
    h.comp.pointer_motion(Some((idb, [1.0, 1.0])), 3);
    let n = 20_000;
    let mut t_drag = Vec::with_capacity(n);
    for i in 0..n {
        let p = [(i % 390) as f64 + 0.5, (i % 290) as f64 + 0.25];
        let t0 = Instant::now();
        h.comp.pointer_motion(Some((idb, p)), i as u32);
        t_drag.push(t0.elapsed());
        if i % 64 == 0 {
            h.comp.flush();
            b.read();
        }
    }
    h.comp.cancel_drag();

    // Screen sharing: one output frame after another, the Stage answering each at once.
    let mut cap = h.client(ClientCaps { capture: true, ..ClientCaps::none() });
    let output = cap.state.g.output.clone().expect("output");
    let source = cap.state.g.output_capture.as_ref().expect("output sources").create_source(&output, &cap.qh, ());
    let session = cap.state.g.copy_capture.as_ref().expect("copy").create_session(&source, ext_copy_options(), &cap.qh, ());
    h.roundtrip(&mut [&mut cap]);
    let (w, hh) = cap.state.capture_size.expect("constraints");
    let buffer = cap.shm_buffer(w as i32, hh as i32, 0, 9);
    h.take();
    let frames = 2_000;
    let mut t_req = Vec::with_capacity(frames);
    let mut t_done = Vec::with_capacity(frames);
    let mut events = Vec::new();
    for _ in 0..frames {
        let frame = session.create_frame(&cap.qh, ());
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, w as i32, hh as i32);
        frame.capture();
        cap.conn.flush().expect("flush");
        let t0 = Instant::now();
        h.comp.dispatch().expect("dispatch");
        h.comp.take_events(&mut events);
        t_req.push(t0.elapsed());
        let id = events.drain(..).find_map(|e| match e {
            Event::CaptureFrame(f) => Some(f.frame),
            _ => None,
        });
        let t1 = Instant::now();
        if let Some(id) = id {
            h.comp.capture_done(id, &[[0, 0, 64, 64]], Duration::from_millis(16), Transform::Normal);
        }
        h.comp.flush();
        t_done.push(t1.elapsed());
        cap.read();
        frame.destroy();
    }
    assert_eq!(cap.state.capture_ready as usize, frames);
    println!("drag and capture");
    println!("  pointer motion during a drag, over a program {}", pct(t_drag));
    println!("  capture request handled (dispatch)           {}", pct(t_req));
    println!("  capture_done + flush                         {}", pct(t_done));
}

fn ext_copy_options() -> wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Options {
    wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Options::empty()
}

struct RenderNode(std::fs::File);
impl std::os::fd::AsFd for RenderNode {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for RenderNode {}
impl drm::control::Device for RenderNode {}

/// Commits that use explicit sync and commit timing: the extra per-commit work (checks before
/// the commit applies, points and time delivered with it).
#[test]
#[ignore = "measurement; run under the measuring lock"]
fn bench_commits_explicit_sync() {
    use drm::control::Device as _;
    use std::os::fd::AsFd;
    use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;
    let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128") else {
        println!("skipped: no render node");
        return;
    };
    let node = RenderNode(file);
    let handle = node.create_syncobj(false).expect("syncobj");
    let tl_fd = node.syncobj_to_fd(handle, false).expect("syncobj fd");
    let ar24 = u32::from_le_bytes(*b"AR24");
    let mut formats = std::collections::BTreeMap::new();
    formats.insert(ar24, vec![0u64]);
    let config = Config {
        dmabuf: Some(DmabufConfig::new((226 << 8) | 128, formats)),
        explicit_sync: true,
        content_timing: true,
        ..Config::default()
    };
    let mut h = Harness::with_config(config);
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);
    std::mem::forget((xdg, tl));
    let manager = c.state.g.syncobj.clone().expect("syncobj manager");
    let timeline = manager.import_timeline(tl_fd.as_fd(), &c.qh, ());
    let sync = manager.get_surface(&surface, &c.qh, ());
    let timer = c.state.g.commit_timing.as_ref().expect("commit timing").get_timer(&surface, &c.qh, ());
    let fifo = c.state.g.fifo.as_ref().expect("fifo").get_fifo(&surface, &c.qh, ());
    let bufs: Vec<_> = (0..2)
        .map(|_| {
            let fd = rustix::fs::memfd_create("fake-dmabuf", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
            rustix::fs::ftruncate(&fd, 800 * 600 * 4).expect("ftruncate");
            let params = c.state.g.dmabuf.as_ref().expect("dmabuf").create_params(&c.qh, ());
            params.add(fd.as_fd(), 0, 0, 800 * 4, 0, 0);
            params.create_immed(800, 600, ar24, zwp_linux_buffer_params_v1::Flags::empty(), &c.qh, BufTag(5))
        })
        .collect();
    h.roundtrip(&mut [&mut c]);
    h.take();
    let n = 4000;
    let mut t_dispatch = Vec::with_capacity(n);
    let mut events = Vec::new();
    for i in 0..n {
        let point = 2 * i as u64 + 1;
        sync.set_acquire_point(&timeline, (point >> 32) as u32, point as u32);
        sync.set_release_point(&timeline, ((point + 1) >> 32) as u32, (point + 1) as u32);
        timer.set_timestamp(0, 100 + i as u32, 0);
        fifo.set_barrier();
        fifo.wait_barrier();
        surface.attach(Some(&bufs[i % 2]), 0, 0);
        surface.damage_buffer(0, 0, 800, 600);
        surface.commit();
        c.conn.flush().expect("flush");
        let t0 = Instant::now();
        h.comp.dispatch().expect("dispatch");
        h.comp.take_events(&mut events);
        t_dispatch.push(t0.elapsed());
        for e in events.drain(..) {
            if let Event::Commit(g) = e {
                for sc in g.surfaces {
                    assert!(sc.sync.is_some() && sc.target_time.is_some());
                    if let BufferUpdate::New(b) = sc.buffer {
                        h.comp.release_buffer(b.id);
                    }
                }
            }
        }
        h.comp.flush();
        c.read();
    }
    let _ = node.destroy_syncobj(handle);
    println!("explicit sync and commit timing in use (800×600 dmabuf, full damage)");
    println!("  dispatch of one commit      {}", pct(t_dispatch));
}

