//! An X11 program as an ordinary window: Xwayland starts, an X11 client maps a window, and the
//! compositor reports it with the same events and buffer path as a Wayland window. The caller's
//! configure resizes it, and closing it ends it like any toplevel.

mod common;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::*;
use lince_compositor::*;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::wrapper::ConnectionExt as _;

/// Where `Xwayland` is: `LINCE_XWAYLAND_DIR`, then `PATH`, then an installed Nix package.
fn xwayland_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("LINCE_XWAYLAND_DIR") {
        return Some(d.into());
    }
    if let Some(path) = std::env::var_os("PATH")
        && let Some(d) = std::env::split_paths(&path).find(|d| d.join("Xwayland").is_file())
    {
        return Some(d);
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir("/nix/store")
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.contains("-xwayland-") && !n.ends_with(".drv")))
        .map(|e| e.path().join("bin"))
        .filter(|b| b.join("Xwayland").is_file())
        .collect();
    found.sort();
    found.pop()
}

/// Plays the Stage: every commit is shown at once (frame callbacks done, the replaced buffer
/// released), so Xwayland keeps drawing.
fn present_all(h: &mut Harness, seen: &mut usize, shown: &mut std::collections::HashMap<SurfaceId, BufferId>) {
    let mut done = Vec::new();
    for e in &h.events[*seen..] {
        if let Event::Commit(c) = e {
            for s in &c.surfaces {
                if let BufferUpdate::New(b) = &s.buffer
                    && let Some(old) = shown.insert(s.surface, b.id)
                {
                    done.push((None, Some(old)));
                }
                if s.wants_frame {
                    done.push((Some(s.surface), None));
                }
            }
        }
    }
    *seen = h.events.len();
    for (surface, buffer) in done {
        if let Some(s) = surface {
            h.comp.frame_done(s, 0);
        }
        if let Some(b) = buffer {
            h.comp.release_buffer(b);
        }
    }
    h.comp.flush();
}

/// Pumps the compositor until `done` holds for the events gathered so far.
fn pump_until(h: &mut Harness, what: &str, mut done: impl FnMut(&[Event]) -> bool) {
    let start = Instant::now();
    let (mut seen, mut shown) = (0, std::collections::HashMap::new());
    while !done(&h.events) {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}; events: {:#?}", h.events);
        std::thread::sleep(Duration::from_millis(2));
        h.pump();
        present_all(h, &mut seen, &mut shown);
    }
}

fn x11_buffer_size(events: &[Event], surface: SurfaceId) -> Option<[i32; 2]> {
    events.iter().rev().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.iter().rev().find(|s| s.surface == surface && matches!(s.buffer, BufferUpdate::New(_))).map(|s| s.buffer_size),
        _ => None,
    })
}

#[test]
fn x11_window_is_an_ordinary_window() {
    let Some(dir) = xwayland_dir() else {
        eprintln!("skipped: no Xwayland found (set LINCE_XWAYLAND_DIR)");
        return;
    };
    let mut h = Harness::new();
    let display = h.comp.start_xwayland(Some(&dir)).expect("start Xwayland");
    let xclient = h.comp.xwayland_client().expect("Xwayland is a client");
    pump_until(&mut h, "Xwayland ready", |ev| ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. })));
    assert!(h.events.iter().any(|e| matches!(e, Event::XwaylandReady { display: d } if *d == display)));

    // An X11 program in its own thread: one window, a title, a class; it reports configures.
    let (tx, rx) = mpsc::channel::<(u16, u16)>();
    let program = std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(Some(&format!(":{display}"))).expect("X11 connect");
        let root = conn.setup().roots[screen].root;
        let win = conn.generate_id().expect("id");
        let aux = xproto::CreateWindowAux::new()
            .background_pixel(0x00ff_8040)
            .event_mask(xproto::EventMask::STRUCTURE_NOTIFY | xproto::EventMask::EXPOSURE);
        conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, win, root, 0, 0, 160, 120, 0, xproto::WindowClass::INPUT_OUTPUT, 0, &aux)
            .expect("create window");
        conn.change_property8(xproto::PropMode::REPLACE, win, xproto::AtomEnum::WM_NAME, xproto::AtomEnum::STRING, b"x11 window")
            .expect("title");
        conn.change_property8(xproto::PropMode::REPLACE, win, xproto::AtomEnum::WM_CLASS, xproto::AtomEnum::STRING, b"xprog\0XProg\0")
            .expect("class");
        conn.map_window(win).expect("map");
        conn.flush().expect("flush");
        // Report every size the window is given, until the window manager destroys the window
        // (this program has no WM_DELETE_WINDOW, so closing destroys it).
        while let Ok(ev) = conn.wait_for_event() {
            match ev {
                x11rb::protocol::Event::ConfigureNotify(c) if c.window == win => {
                    let _ = tx.send((c.width, c.height));
                }
                x11rb::protocol::Event::DestroyNotify(d) if d.window == win => return true,
                _ => {}
            }
        }
        false
    });

    // The same events as a Wayland toplevel: created, needs a configure (title and class), mapped,
    // and a commit whose buffer is ordinary shared memory.
    pump_until(&mut h, "the X11 window", |ev| {
        ev.iter().any(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
            && ev.iter().any(|e| matches!(e, Event::Mapped { role: Role::Toplevel, .. }))
    });
    let surface = h
        .events
        .iter()
        .find_map(|e| match e {
            Event::ToplevelCreated { surface, client } if *client == xclient => Some(*surface),
            _ => None,
        })
        .expect("toplevel");
    assert!(h.comp.is_x11(surface));
    assert!(h.events.iter().any(|e| matches!(e, Event::ToplevelNeedsConfigure { surface: s, title: Some(t), app_id: Some(a), .. }
        if *s == surface && t == "x11 window" && a == "XProg")));
    assert!(h.events.iter().any(|e| matches!(e, Event::Mapped { surface: s, role: Role::Toplevel } if *s == surface)));
    let first = h.events.iter().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.iter().find(|s| s.surface == surface).and_then(|s| match &s.buffer {
            BufferUpdate::New(b) => Some(b.clone()),
            _ => None,
        }),
        _ => None,
    });
    let buffer = first.expect("a buffer from the X11 window");
    assert!(matches!(buffer.content, BufferContent::Shm(_)), "Xwayland draws into shared memory here");
    assert_eq!([buffer.width, buffer.height], [160, 120]);
    assert_eq!(h.comp.window_tree(surface).first().map(|w| w.surface), Some(surface));

    // The caller sizes it like any toplevel: X11 has no configure serial, the next buffer shows it.
    let serial = h.comp.configure_toplevel(
        surface,
        &ToplevelConfigure { size: Some([300, 200]), states: ToplevelStates { activated: true, ..Default::default() }, ..Default::default() },
    );
    assert_eq!(serial, None);
    h.comp.flush();
    let start = Instant::now();
    loop {
        h.pump();
        if let Ok((w, hh)) = rx.try_recv()
            && (w, hh) == (300, 200)
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the X11 program never saw 300x200");
        std::thread::sleep(Duration::from_millis(2));
    }
    pump_until(&mut h, "a 300x200 buffer", |ev| x11_buffer_size(ev, surface) == Some([300, 200]));

    // Keyboard focus reaches the X11 window through its surface.
    h.comp.set_keyboard_focus(Some(surface));
    assert_eq!(h.comp.keyboard_focus(), Some(surface));

    // Closing ends it like any toplevel.
    h.comp.close_toplevel(surface);
    h.comp.flush();
    pump_until(&mut h, "the window's end", |ev| ev.iter().any(|e| matches!(e, Event::ToplevelDestroyed { surface: s } if *s == surface)));
    let end = h.events.iter().position(|e| matches!(e, Event::ToplevelDestroyed { surface: s } if *s == surface)).expect("destroyed");
    let unmapped = h.events.iter().position(|e| matches!(e, Event::Unmapped { surface: s, .. } if *s == surface)).expect("unmapped");
    assert!(unmapped < end, "unmapped before destroyed");
    assert!(program.join().expect("program thread"), "the X11 program saw its window destroyed");
}

/// What starting Xwayland costs a large compositor process: the call's duration, and the longest
/// stall another thread sees while it writes to its memory during the start (a fork copies the
/// page tables under the memory lock and write-protects every page; `posix_spawn` does neither).
/// Ignored by default; run in an optimized profile under the measuring lock.
#[test]
#[ignore = "measurement; run under the measuring lock"]
fn bench_xwayland_start_in_a_large_process() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let Some(dir) = xwayland_dir() else {
        println!("skipped: no Xwayland");
        return;
    };
    const GIB: usize = 1 << 30;
    let resident_gib = std::env::var("LINCE_BENCH_GIB").ok().and_then(|s| s.parse().ok()).unwrap_or(1usize);
    // Resident memory, as a running Stage holds.
    let mut big = vec![0u8; resident_gib * GIB];
    for i in (0..big.len()).step_by(4096) {
        big[i] = 1;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let worst = Arc::new(AtomicU64::new(0));
    let writer = {
        let (stop, worst) = (stop.clone(), worst.clone());
        std::thread::spawn(move || {
            // A thread that keeps writing to its own pages, as the Stage's threads do.
            let mut mine = vec![0u8; 256 << 20];
            let mut last = Instant::now();
            let mut i = 0usize;
            while !stop.load(Ordering::Relaxed) {
                mine[i] = mine[i].wrapping_add(1);
                i = (i + 4096) % mine.len();
                let now = Instant::now();
                worst.fetch_max((now - last).as_nanos() as u64, Ordering::Relaxed);
                last = now;
            }
            std::hint::black_box(&mine);
        })
    };
    let mut times = Vec::new();
    let mut stalls = Vec::new();
    for _ in 0..5 {
        let mut h = Harness::new();
        std::thread::sleep(Duration::from_millis(50));
        worst.store(0, Ordering::Relaxed);
        let t0 = Instant::now();
        h.comp.start_xwayland(Some(&dir)).expect("Xwayland");
        times.push(t0.elapsed());
        std::thread::sleep(Duration::from_millis(20));
        stalls.push(Duration::from_nanos(worst.load(Ordering::Relaxed)));
        // Let it come up, then end it with the compositor.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !h.take().iter().any(|e| matches!(e, Event::XwaylandReady { .. })) {
            h.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(h);
        std::thread::sleep(Duration::from_millis(200));
    }
    stop.store(true, Ordering::Relaxed);
    let _ = writer.join();
    std::hint::black_box(&big);
    big.clear();
    let ms = |v: &[Duration]| v.iter().map(|d| format!("{:.2}", d.as_secs_f64() * 1e3)).collect::<Vec<_>>().join(" ");
    println!("Xwayland start with {resident_gib} GiB resident: call ms [{}], longest stall of a writing thread ms [{}]", ms(&times), ms(&stalls));
}

/// X11 programs are pinged too (`_NET_WM_PING`, W-09): one that answers is never reported; one
/// that stops answering is reported by window (X11 programs share Xwayland's client), and again
/// as responsive when it answers late; its pid comes from `_NET_WM_PID`.
#[test]
fn x11_programs_are_pinged() {
    let Some(dir) = xwayland_dir() else {
        eprintln!("skipped: no Xwayland found (set LINCE_XWAYLAND_DIR)");
        return;
    };
    let mut h = Harness::new();
    let display = h.comp.start_xwayland(Some(&dir)).expect("start Xwayland");
    pump_until(&mut h, "Xwayland ready", |ev| ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. })));

    // An X11 program that answers pings while `answer` says so, and tells when it answered.
    let (answer_tx, answer_rx) = mpsc::channel::<bool>();
    let (pong_tx, pong_rx) = mpsc::channel::<u32>();
    let program = std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(Some(&format!(":{display}"))).expect("X11 connect");
        let root = conn.setup().roots[screen].root;
        let atom = |name: &[u8]| conn.intern_atom(false, name).expect("atom").reply().expect("atom").atom;
        let (protocols, ping, pid) = (atom(b"WM_PROTOCOLS"), atom(b"_NET_WM_PING"), atom(b"_NET_WM_PID"));
        let win = conn.generate_id().expect("id");
        let aux = xproto::CreateWindowAux::new().background_pixel(0x0040_8040).event_mask(xproto::EventMask::STRUCTURE_NOTIFY);
        conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, win, root, 0, 0, 120, 90, 0, xproto::WindowClass::INPUT_OUTPUT, 0, &aux)
            .expect("create window");
        conn.change_property32(xproto::PropMode::REPLACE, win, protocols, xproto::AtomEnum::ATOM, &[ping]).expect("protocols");
        conn.change_property32(xproto::PropMode::REPLACE, win, pid, xproto::AtomEnum::CARDINAL, &[4242]).expect("pid");
        conn.map_window(win).expect("map");
        conn.flush().expect("flush");
        let mut answering = true;
        let mut held: Vec<xproto::ClientMessageEvent> = Vec::new();
        loop {
            while let Ok(a) = answer_rx.try_recv() {
                answering = a;
            }
            let reply = |m: &xproto::ClientMessageEvent| {
                // EWMH: the answer goes back to the root window.
                let mut back = *m;
                back.window = root;
                conn.send_event(false, root, xproto::EventMask::SUBSTRUCTURE_NOTIFY | xproto::EventMask::SUBSTRUCTURE_REDIRECT, back).expect("pong");
                conn.flush().expect("flush");
                let _ = pong_tx.send(m.data.as_data32()[1]);
            };
            if answering {
                for m in held.drain(..) {
                    reply(&m);
                }
            }
            match conn.poll_for_event() {
                Ok(Some(x11rb::protocol::Event::ClientMessage(m))) if m.type_ == protocols && m.data.as_data32()[0] == ping => {
                    if answering {
                        reply(&m);
                    } else {
                        held.push(m);
                    }
                }
                Ok(Some(x11rb::protocol::Event::DestroyNotify(d))) if d.window == win => return,
                Ok(Some(_)) => {}
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(_) => return,
            }
        }
    });
    pump_until(&mut h, "the X11 window", |ev| ev.iter().any(|e| matches!(e, Event::Mapped { role: Role::Toplevel, .. })));
    let surface = h
        .events
        .iter()
        .find_map(|e| match e {
            Event::Mapped { surface, role: Role::Toplevel } => Some(*surface),
            _ => None,
        })
        .expect("the window");
    assert_eq!(h.comp.x11_pid(surface), Some(4242));

    // It answers: never reported.
    assert!(h.comp.ping(surface), "the window takes part in _NET_WM_PING");
    h.comp.flush();
    let deadline = Instant::now() + Duration::from_secs(10);
    while pong_rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "the program saw the ping");
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..50 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.comp.check_pings(Duration::ZERO);
    h.pump();
    assert!(!h.take().iter().any(|e| matches!(e, Event::WindowUnresponsive { .. })), "an answered ping is not reported");

    // It stops answering: reported once, by window; then it answers late.
    answer_tx.send(false).expect("tell the program");
    std::thread::sleep(Duration::from_millis(20));
    assert!(h.comp.ping(surface));
    h.comp.flush();
    for _ in 0..20 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.comp.check_pings(Duration::ZERO);
    h.comp.check_pings(Duration::ZERO);
    h.pump();
    let unresponsive = h.take().iter().filter(|e| matches!(e, Event::WindowUnresponsive { window } if *window == surface)).count();
    assert_eq!(unresponsive, 1, "reported once");
    answer_tx.send(true).expect("tell the program");
    pump_until(&mut h, "the late answer", |ev| ev.iter().any(|e| matches!(e, Event::WindowResponsive { window } if *window == surface)));

    h.comp.close_toplevel(surface);
    h.comp.flush();
    pump_until(&mut h, "the window's end", |ev| ev.iter().any(|e| matches!(e, Event::ToplevelDestroyed { surface: s } if *s == surface)));
    let _ = program.join();
}
