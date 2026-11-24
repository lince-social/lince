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
    println!("input");
    println!("  pointer motion (enter, then motion + frame) {}", pct(t_motion));
    println!("  key interpreted + forwarded                 {}", pct(t_key));
    println!("  dispatch with nothing pending               {}", pct(t_idle));
}
