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
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.contains("-xwayland-") && !n.ends_with(".drv"))
        })
        .map(|e| e.path().join("bin"))
        .filter(|b| b.join("Xwayland").is_file())
        .collect();
    found.sort();
    found.pop()
}

/// Plays the Stage: every commit is shown at once (frame callbacks done, the replaced buffer
/// released), so Xwayland keeps drawing.
fn present_all(
    h: &mut Harness,
    seen: &mut usize,
    shown: &mut std::collections::HashMap<SurfaceId, BufferId>,
) {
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
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}; events: {:#?}",
            h.events
        );
        std::thread::sleep(Duration::from_millis(2));
        h.pump();
        present_all(h, &mut seen, &mut shown);
    }
}

fn x11_buffer_size(events: &[Event], surface: SurfaceId) -> Option<[i32; 2]> {
    events.iter().rev().find_map(|e| match e {
        Event::Commit(c) => c
            .surfaces
            .iter()
            .rev()
            .find(|s| s.surface == surface && matches!(s.buffer, BufferUpdate::New(_)))
            .map(|s| s.buffer_size),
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
    pump_until(&mut h, "Xwayland ready", |ev| {
        ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. }))
    });
    assert!(
        h.events
            .iter()
            .any(|e| matches!(e, Event::XwaylandReady { display: d } if *d == display))
    );

    let (tx, rx) = mpsc::channel::<(u16, u16)>();
    let program = std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(Some(&format!(":{display}"))).expect("X11 connect");
        let root = conn.setup().roots[screen].root;
        let win = conn.generate_id().expect("id");
        let aux = xproto::CreateWindowAux::new()
            .background_pixel(0x00ff_8040)
            .event_mask(xproto::EventMask::STRUCTURE_NOTIFY | xproto::EventMask::EXPOSURE);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            root,
            0,
            0,
            160,
            120,
            0,
            xproto::WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .expect("create window");
        conn.change_property8(
            xproto::PropMode::REPLACE,
            win,
            xproto::AtomEnum::WM_NAME,
            xproto::AtomEnum::STRING,
            b"x11 window",
        )
        .expect("title");
        conn.change_property8(
            xproto::PropMode::REPLACE,
            win,
            xproto::AtomEnum::WM_CLASS,
            xproto::AtomEnum::STRING,
            b"xprog\0XProg\0",
        )
        .expect("class");
        conn.map_window(win).expect("map");
        conn.flush().expect("flush");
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

    pump_until(&mut h, "the X11 window", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
            && ev.iter().any(|e| {
                matches!(
                    e,
                    Event::Mapped {
                        role: Role::Toplevel,
                        ..
                    }
                )
            })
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
    assert!(
        h.events.iter().any(
            |e| matches!(e, Event::Mapped { surface: s, role: Role::Toplevel } if *s == surface)
        )
    );
    let first = h.events.iter().find_map(|e| match e {
        Event::Commit(c) => c
            .surfaces
            .iter()
            .find(|s| s.surface == surface)
            .and_then(|s| match &s.buffer {
                BufferUpdate::New(b) => Some(b.clone()),
                _ => None,
            }),
        _ => None,
    });
    let buffer = first.expect("a buffer from the X11 window");
    assert!(
        matches!(buffer.content, BufferContent::Shm(_)),
        "Xwayland draws into shared memory here"
    );
    assert_eq!([buffer.width, buffer.height], [160, 120]);
    assert_eq!(
        h.comp.window_tree(surface).first().map(|w| w.surface),
        Some(surface)
    );

    let serial = h.comp.configure_toplevel(
        surface,
        &ToplevelConfigure {
            size: Some([300, 200]),
            states: ToplevelStates {
                activated: true,
                ..Default::default()
            },
            ..Default::default()
        },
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
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the X11 program never saw 300x200"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    pump_until(&mut h, "a 300x200 buffer", |ev| {
        x11_buffer_size(ev, surface) == Some([300, 200])
    });

    h.comp.set_keyboard_focus(Some(surface));
    assert_eq!(h.comp.keyboard_focus(), Some(surface));

    h.comp.close_toplevel(surface);
    h.comp.flush();
    pump_until(&mut h, "the window's end", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelDestroyed { surface: s } if *s == surface))
    });
    let end = h
        .events
        .iter()
        .position(|e| matches!(e, Event::ToplevelDestroyed { surface: s } if *s == surface))
        .expect("destroyed");
    let unmapped = h
        .events
        .iter()
        .position(|e| matches!(e, Event::Unmapped { surface: s, .. } if *s == surface))
        .expect("unmapped");
    assert!(unmapped < end, "unmapped before destroyed");
    assert!(
        program.join().expect("program thread"),
        "the X11 program saw its window destroyed"
    );
}

/// What starting Xwayland costs a large compositor process: the call's duration, and the longest
/// stall another thread sees while it writes to its memory during the start (a fork copies the
/// page tables under the memory lock and write-protects every page; `posix_spawn` does neither).
/// A measurement: build with `--features measure` and run it with `--ignored` in an optimized
/// profile.
#[cfg(feature = "measure")]
#[test]
#[ignore = "measurement; build with --features measure and run with --ignored"]
fn bench_xwayland_start_in_a_large_process() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let Some(dir) = xwayland_dir() else {
        println!("skipped: no Xwayland");
        return;
    };
    const GIB: usize = 1 << 30;
    let resident_gib = std::env::var("LINCE_BENCH_GIB")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1usize);
    let mut big = vec![0u8; resident_gib * GIB];
    for i in (0..big.len()).step_by(4096) {
        big[i] = 1;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let worst = Arc::new(AtomicU64::new(0));
    let writer = {
        let (stop, worst) = (stop.clone(), worst.clone());
        std::thread::spawn(move || {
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
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !h
                .take()
                .iter()
                .any(|e| matches!(e, Event::XwaylandReady { .. }))
        {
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
    let ms = |v: &[Duration]| {
        v.iter()
            .map(|d| format!("{:.2}", d.as_secs_f64() * 1e3))
            .collect::<Vec<_>>()
            .join(" ")
    };
    println!(
        "Xwayland start with {resident_gib} GiB resident: call ms [{}], longest stall of a writing thread ms [{}]",
        ms(&times),
        ms(&stalls)
    );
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
    pump_until(&mut h, "Xwayland ready", |ev| {
        ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. }))
    });

    let (answer_tx, answer_rx) = mpsc::channel::<bool>();
    let (pong_tx, pong_rx) = mpsc::channel::<u32>();
    let program = std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(Some(&format!(":{display}"))).expect("X11 connect");
        let root = conn.setup().roots[screen].root;
        let atom = |name: &[u8]| {
            conn.intern_atom(false, name)
                .expect("atom")
                .reply()
                .expect("atom")
                .atom
        };
        let (protocols, ping, pid) = (
            atom(b"WM_PROTOCOLS"),
            atom(b"_NET_WM_PING"),
            atom(b"_NET_WM_PID"),
        );
        let win = conn.generate_id().expect("id");
        let aux = xproto::CreateWindowAux::new()
            .background_pixel(0x0040_8040)
            .event_mask(xproto::EventMask::STRUCTURE_NOTIFY);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            root,
            0,
            0,
            120,
            90,
            0,
            xproto::WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .expect("create window");
        conn.change_property32(
            xproto::PropMode::REPLACE,
            win,
            protocols,
            xproto::AtomEnum::ATOM,
            &[ping],
        )
        .expect("protocols");
        conn.change_property32(
            xproto::PropMode::REPLACE,
            win,
            pid,
            xproto::AtomEnum::CARDINAL,
            &[4242],
        )
        .expect("pid");
        conn.map_window(win).expect("map");
        conn.flush().expect("flush");
        let mut answering = true;
        let mut held: Vec<xproto::ClientMessageEvent> = Vec::new();
        loop {
            while let Ok(a) = answer_rx.try_recv() {
                answering = a;
            }
            let reply = |m: &xproto::ClientMessageEvent| {
                let mut back = *m;
                back.window = root;
                conn.send_event(
                    false,
                    root,
                    xproto::EventMask::SUBSTRUCTURE_NOTIFY
                        | xproto::EventMask::SUBSTRUCTURE_REDIRECT,
                    back,
                )
                .expect("pong");
                conn.flush().expect("flush");
                let _ = pong_tx.send(m.data.as_data32()[1]);
            };
            if answering {
                for m in held.drain(..) {
                    reply(&m);
                }
            }
            match conn.poll_for_event() {
                Ok(Some(x11rb::protocol::Event::ClientMessage(m)))
                    if m.type_ == protocols && m.data.as_data32()[0] == ping =>
                {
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
    pump_until(&mut h, "the X11 window", |ev| {
        ev.iter().any(|e| {
            matches!(
                e,
                Event::Mapped {
                    role: Role::Toplevel,
                    ..
                }
            )
        })
    });
    let surface = h
        .events
        .iter()
        .find_map(|e| match e {
            Event::Mapped {
                surface,
                role: Role::Toplevel,
            } => Some(*surface),
            _ => None,
        })
        .expect("the window");
    assert_eq!(h.comp.x11_pid(surface), Some(4242));

    assert!(
        h.comp.ping(surface),
        "the window takes part in _NET_WM_PING"
    );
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
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::WindowUnresponsive { .. })),
        "an answered ping is not reported"
    );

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
    let unresponsive = h
        .take()
        .iter()
        .filter(|e| matches!(e, Event::WindowUnresponsive { window } if *window == surface))
        .count();
    assert_eq!(unresponsive, 1, "reported once");
    answer_tx.send(true).expect("tell the program");
    pump_until(&mut h, "the late answer", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::WindowResponsive { window } if *window == surface))
    });

    h.comp.close_toplevel(surface);
    h.comp.flush();
    pump_until(&mut h, "the window's end", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelDestroyed { surface: s } if *s == surface))
    });
    let _ = program.join();
}

/// An X11 program that takes drops (XDND 5): its window lists `XdndAware`; it accepts what it is
/// offered as a copy, converts `XdndSelection` to its first type at the drop (reading `INCR`
/// pieces when the data comes so), and finishes — or, `silent`, does nothing at the drop.
/// What it hears goes to `tx`: `enter <types>`, `position`, `leave`, `data <text>` (`data <n>
/// bytes` past 64).
fn xdnd_target(
    display: u32,
    tx: mpsc::Sender<String>,
    silent: bool,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(Some(&format!(":{display}"))).expect("X11 connect");
        let root = conn.setup().roots[screen].root;
        let atom = |name: &str| {
            conn.intern_atom(false, name.as_bytes())
                .expect("intern")
                .reply()
                .expect("atom")
                .atom
        };
        let name = |a: u32| {
            String::from_utf8_lossy(
                &conn
                    .get_atom_name(a)
                    .expect("name")
                    .reply()
                    .expect("name")
                    .name,
            )
            .into_owned()
        };
        let [
            aware,
            enter,
            position,
            status,
            leave,
            drop,
            finished,
            selection,
            copy,
            type_list,
            data_prop,
            incr,
        ] = [
            "XdndAware",
            "XdndEnter",
            "XdndPosition",
            "XdndStatus",
            "XdndLeave",
            "XdndDrop",
            "XdndFinished",
            "XdndSelection",
            "XdndActionCopy",
            "XdndTypeList",
            "LINCE_TEST_DATA",
            "INCR",
        ]
        .map(atom);
        let win = conn.generate_id().expect("id");
        let aux = xproto::CreateWindowAux::new()
            .background_pixel(0x0040_80ff)
            .event_mask(xproto::EventMask::STRUCTURE_NOTIFY | xproto::EventMask::PROPERTY_CHANGE);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            root,
            0,
            0,
            200,
            150,
            0,
            xproto::WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .expect("window");
        conn.change_property32(
            xproto::PropMode::REPLACE,
            win,
            aware,
            xproto::AtomEnum::ATOM,
            &[5],
        )
        .expect("XdndAware");
        conn.change_property8(
            xproto::PropMode::REPLACE,
            win,
            xproto::AtomEnum::WM_NAME,
            xproto::AtomEnum::STRING,
            b"x11 drop target",
        )
        .expect("title");
        conn.map_window(win).expect("map");
        conn.flush().expect("flush");
        let (mut source, mut types, mut pieces): (u32, Vec<u32>, Option<Vec<u8>>) =
            (0, Vec::new(), None);
        let done = |data: &[u8], source: u32| {
            let text = if data.len() > 64 {
                format!("data {} bytes", data.len())
            } else {
                format!("data {}", String::from_utf8_lossy(data))
            };
            let _ = tx.send(text);
            conn.send_event(
                false,
                source,
                xproto::EventMask::NO_EVENT,
                xproto::ClientMessageEvent::new(32, source, finished, [win, 1, copy, 0, 0]),
            )
            .expect("send");
            conn.flush().expect("flush");
        };
        let reply = |to: u32, kind: u32, data: [u32; 5]| {
            conn.send_event(
                false,
                to,
                xproto::EventMask::NO_EVENT,
                xproto::ClientMessageEvent::new(32, to, kind, data),
            )
            .expect("send");
            conn.flush().expect("flush");
        };
        while let Ok(ev) = conn.wait_for_event() {
            match ev {
                x11rb::protocol::Event::ClientMessage(m) if m.type_ == enter => {
                    let d = m.data.as_data32();
                    source = d[0];
                    types = if d[1] & 1 == 1 {
                        let list = conn
                            .get_property(false, source, type_list, xproto::AtomEnum::ATOM, 0, 64)
                            .expect("types")
                            .reply()
                            .expect("types");
                        list.value32().map(|v| v.collect()).unwrap_or_default()
                    } else {
                        d[2..].iter().copied().filter(|a| *a != 0).collect()
                    };
                    let names: Vec<String> = types.iter().map(|a| name(*a)).collect();
                    let _ = tx.send(format!("enter {}", names.join(",")));
                }
                x11rb::protocol::Event::ClientMessage(m) if m.type_ == position => {
                    let _ = tx.send("position".into());
                    reply(source, status, [win, 1, 0, 0, copy]);
                }
                x11rb::protocol::Event::ClientMessage(m) if m.type_ == leave => {
                    let _ = tx.send("leave".into());
                }
                x11rb::protocol::Event::ClientMessage(m) if m.type_ == drop && !silent => {
                    let first = types.first().copied().unwrap_or(0);
                    conn.convert_selection(win, selection, first, data_prop, x11rb::CURRENT_TIME)
                        .expect("convert");
                    conn.flush().expect("flush");
                }
                x11rb::protocol::Event::SelectionNotify(n) if n.requestor == win => {
                    let data = conn
                        .get_property(true, win, data_prop, xproto::AtomEnum::ANY, 0, 1 << 20)
                        .expect("data")
                        .reply()
                        .expect("data");
                    conn.flush().expect("flush");
                    if data.type_ == incr {
                        pieces = Some(Vec::new());
                    } else {
                        done(&data.value, source);
                    }
                }
                x11rb::protocol::Event::PropertyNotify(n)
                    if n.window == win
                        && n.atom == data_prop
                        && n.state == xproto::Property::NEW_VALUE
                        && pieces.is_some() =>
                {
                    let piece = conn
                        .get_property(true, win, data_prop, xproto::AtomEnum::ANY, 0, 1 << 20)
                        .expect("piece")
                        .reply()
                        .expect("piece");
                    conn.flush().expect("flush");
                    if piece.value.is_empty() {
                        let data = pieces.take().unwrap_or_default();
                        done(&data, source);
                    } else if let Some(p) = pieces.as_mut() {
                        p.extend_from_slice(&piece.value);
                    }
                }
                x11rb::protocol::Event::DestroyNotify(d) if d.window == win => return,
                _ => {}
            }
        }
    })
}

/// A Wayland program's window, mapped (300 × 200).
fn wayland_window(
    h: &mut Harness,
    c: &mut Client,
) -> (wayland_client::protocol::wl_surface::WlSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(300, 200, 0xffff_ffff, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    std::mem::forget(xdg);
    (surface, id)
}

/// Pumps the compositor and delivers to `c` until `done` holds for what `rx` has said and what
/// `c` has seen.
fn pump_with(
    h: &mut Harness,
    c: &mut Client,
    rx: &mpsc::Receiver<String>,
    heard: &mut Vec<String>,
    what: &str,
    done: impl Fn(&[String], &Client) -> bool,
) {
    let start = Instant::now();
    loop {
        h.pump();
        h.deliver(&mut [&mut *c]);
        heard.extend(rx.try_iter());
        if done(heard, c) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}; heard {heard:?}, the source heard {:?}",
            c.state.source_events
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What a drag of `data` from a Wayland program into an X11 drop target gives: what the target
/// heard, what the dragging program's source heard, and how long the release took to end.
struct X11Drop {
    heard: Vec<String>,
    source_events: Vec<String>,
    source_sends: Vec<String>,
    ended: Vec<Event>,
    after_release: Duration,
}

/// A Wayland program drags `data` (plain text) over an X11 window that takes drops, and releases
/// it there; `silent`: the X11 program never reads the drop nor finishes it.
fn drop_into_x11(data: Vec<u8>, silent: bool) -> Option<X11Drop> {
    const BTN_LEFT: u32 = 0x110;
    const TEXT: &str = "text/plain;charset=utf-8";
    let Some(dir) = xwayland_dir() else {
        eprintln!("skipped: no Xwayland found (set LINCE_XWAYLAND_DIR)");
        return None;
    };
    let mut h = Harness::new();
    let display = h.comp.start_xwayland(Some(&dir)).expect("start Xwayland");
    let xclient = h.comp.xwayland_client().expect("Xwayland is a client");
    pump_until(&mut h, "Xwayland ready", |ev| {
        ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. }))
    });
    let (tx, rx) = mpsc::channel();
    let program = xdnd_target(display, tx, silent);
    pump_until(&mut h, "the X11 window", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
            && ev.iter().any(|e| {
                matches!(
                    e,
                    Event::Mapped {
                        role: Role::Toplevel,
                        ..
                    }
                )
            })
    });
    let x11 = h.events.iter().find_map(|e| match e {
        Event::ToplevelCreated { surface, client } if *client == xclient => Some(*surface),
        _ => None,
    });
    let x11 = x11.expect("the X11 window");

    let mut a = h.client(ClientCaps::none());
    let _pa = a.pointer();
    let (sa, ida) = wayland_window(&mut h, &mut a);
    let dda = a.data_device();
    h.comp.pointer_motion(Some((ida, [5.0, 5.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    h.deliver(&mut [&mut a]);
    let press = a.state.buttons.last().expect("press").0;
    let src = a
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&a.qh, ());
    src.offer(TEXT.into());
    src.set_actions(
        wayland_client::protocol::wl_data_device_manager::DndAction::Copy
            | wayland_client::protocol::wl_data_device_manager::DndAction::Move,
    );
    a.state.source_data = data;
    dda.start_drag(Some(&src), &sa, None, press);
    h.roundtrip(&mut [&mut a]);

    let mut heard = Vec::new();
    h.comp.pointer_motion(Some((x11, [20.0, 30.0])), 3);
    pump_with(
        &mut h,
        &mut a,
        &rx,
        &mut heard,
        "the program's acceptance",
        |heard, a| {
            heard.iter().any(|s| s == "position")
                && a.state.source_events.iter().any(|e| e == "action 1")
        },
    );
    assert_eq!(
        heard.first().map(String::as_str),
        Some("enter text/plain;charset=utf-8,UTF8_STRING,TEXT")
    );
    assert!(
        a.state
            .source_events
            .iter()
            .any(|e| e == &format!("target Some({TEXT:?})")),
        "{:?}",
        a.state.source_events
    );

    h.take();
    let released = Instant::now();
    h.comp.pointer_button(BTN_LEFT, false, 4);
    pump_with(&mut h, &mut a, &rx, &mut heard, "the drop's end", |_, a| {
        a.state
            .source_events
            .iter()
            .any(|e| e == "finished" || e == "cancelled")
    });
    let after_release = released.elapsed();
    let ended = h.take();
    assert!(!h.comp.drag_active());

    h.comp.close_toplevel(x11);
    h.comp.flush();
    pump_until(&mut h, "the X11 window's end", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelDestroyed { surface } if *surface == x11))
    });
    program.join().expect("the X11 program");
    let ended = ended
        .into_iter()
        .filter(|e| matches!(e, Event::DragEnded { .. }))
        .collect();
    Some(X11Drop {
        heard,
        source_events: a.state.source_events.clone(),
        source_sends: a.state.source_sends.clone(),
        ended,
        after_release,
    })
}

/// A Wayland program's drag dropped into an X11 program (XDND, X-10): over its window the
/// compositor enters it as the XDND source with the drag's types; the program accepts a copy
/// and the dragging program hears it as from a Wayland target; released, the X11 program reads
/// the text from the dragging program and finishes, and the drag ends as a drop on that window.
#[test]
fn a_wayland_drag_drops_into_an_x11_program() {
    let Some(d) = drop_into_x11(b"dragged from Wayland".to_vec(), false) else {
        return;
    };
    assert!(
        d.heard.iter().any(|s| s == "data dragged from Wayland"),
        "{:?}",
        d.heard
    );
    assert_eq!(d.source_sends, ["text/plain;charset=utf-8"]);
    assert!(
        d.source_events.iter().any(|e| e == "drop performed")
            && d.source_events.iter().any(|e| e == "finished"),
        "{:?}",
        d.source_events
    );
    assert!(!d.source_events.iter().any(|e| e == "cancelled"));
    assert!(
        matches!(
            d.ended.as_slice(),
            [Event::DragEnded {
                target: Some(_),
                validated: true
            }]
        ),
        "{:?}",
        d.ended
    );
}

/// Data larger than one property reaches the X11 program in `INCR` pieces (X-10).
#[test]
fn a_large_drag_reaches_an_x11_program_in_pieces() {
    let data: Vec<u8> = (0..700_000u32).map(|i| b'a' + (i % 26) as u8).collect();
    let Some(d) = drop_into_x11(data, false) else {
        return;
    };
    assert!(
        d.heard.iter().any(|s| s == "data 700000 bytes"),
        "{:?}",
        d.heard
    );
    assert!(
        d.source_events.iter().any(|e| e == "finished"),
        "{:?}",
        d.source_events
    );
}

/// An X11 program that accepts a drop and then never reads it nor finishes holds nothing: after
/// the compositor's patience the drop ends, and the dragging program hears it as refused (X-10).
#[test]
fn an_x11_program_that_never_finishes_a_drop_is_given_up() {
    let Some(d) = drop_into_x11(b"never read".to_vec(), true) else {
        return;
    };
    assert!(
        d.source_events.iter().any(|e| e == "drop performed")
            && d.source_events.iter().any(|e| e == "cancelled"),
        "{:?}",
        d.source_events
    );
    assert!(d.source_sends.is_empty());
    assert!(
        d.after_release >= Duration::from_millis(4_500)
            && d.after_release < Duration::from_secs(15),
        "{:?}",
        d.after_release
    );
}

/// An X11 program that drags text (XDND 5): a press on its window takes `XdndSelection`; each
/// motion looks for the window under the pointer that takes drops (from the root down, the first
/// with `XdndAware`), enters it and tells the position; the release drops there when the target
/// accepted, else leaves; it serves `XdndSelection`. What it hears goes to `tx`: `pressed`,
/// `entered`, `status <0|1>`, `dropped`, `left`, `sent`, `finished <0|1>`.
fn xdnd_source(
    display: u32,
    tx: mpsc::Sender<String>,
    text: &'static [u8],
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(Some(&format!(":{display}"))).expect("X11 connect");
        let root = conn.setup().roots[screen].root;
        let atom = |name: &str| {
            conn.intern_atom(false, name.as_bytes())
                .expect("intern")
                .reply()
                .expect("atom")
                .atom
        };
        let [
            aware,
            enter,
            position,
            status,
            leave,
            drop,
            finished,
            selection,
            copy,
            plain,
        ] = [
            "XdndAware",
            "XdndEnter",
            "XdndPosition",
            "XdndStatus",
            "XdndLeave",
            "XdndDrop",
            "XdndFinished",
            "XdndSelection",
            "XdndActionCopy",
            "text/plain;charset=utf-8",
        ]
        .map(atom);
        let win = conn.generate_id().expect("id");
        let mask = xproto::EventMask::BUTTON_PRESS
            | xproto::EventMask::BUTTON_RELEASE
            | xproto::EventMask::POINTER_MOTION
            | xproto::EventMask::STRUCTURE_NOTIFY;
        let aux = xproto::CreateWindowAux::new()
            .background_pixel(0x0080_4020)
            .event_mask(mask);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            root,
            0,
            0,
            200,
            150,
            0,
            xproto::WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .expect("window");
        conn.change_property8(
            xproto::PropMode::REPLACE,
            win,
            xproto::AtomEnum::WM_NAME,
            xproto::AtomEnum::STRING,
            b"x11 drag source",
        )
        .expect("title");
        conn.map_window(win).expect("map");
        conn.flush().expect("flush");
        let send = |to: u32, kind: u32, data: [u32; 5]| {
            conn.send_event(
                false,
                to,
                xproto::EventMask::NO_EVENT,
                xproto::ClientMessageEvent::new(32, to, kind, data),
            )
            .expect("send");
            conn.flush().expect("flush");
        };
        let under = || {
            let mut w = root;
            loop {
                let q = conn
                    .query_pointer(w)
                    .expect("query")
                    .reply()
                    .expect("pointer");
                if q.child == x11rb::NONE {
                    return None;
                }
                w = q.child;
                let p = conn
                    .get_property(false, w, aware, xproto::AtomEnum::ATOM, 0, 1)
                    .expect("aware")
                    .reply()
                    .expect("aware");
                if p.value32().and_then(|mut v| v.next()).is_some() {
                    return Some(w);
                }
            }
        };
        let (mut pressed, mut target, mut accepted) = (false, None::<u32>, false);
        while let Ok(ev) = conn.wait_for_event() {
            match ev {
                x11rb::protocol::Event::ButtonPress(b) if b.event == win => {
                    pressed = true;
                    conn.set_selection_owner(win, selection, b.time)
                        .expect("owner");
                    conn.flush().expect("flush");
                    let _ = tx.send("pressed".into());
                }
                x11rb::protocol::Event::MotionNotify(m) if pressed => {
                    let found = under();
                    if found != target {
                        if let Some(t) = target {
                            send(t, leave, [win, 0, 0, 0, 0]);
                        }
                        target = found;
                        accepted = false;
                        if let Some(t) = target {
                            send(t, enter, [win, 5 << 24, plain, 0, 0]);
                            let _ = tx.send("entered".into());
                        }
                    }
                    if let Some(t) = target {
                        let at = ((m.root_x as u16 as u32) << 16) | (m.root_y as u16 as u32);
                        send(t, position, [win, 0, at, m.time, copy]);
                    }
                }
                x11rb::protocol::Event::ClientMessage(m) if m.type_ == status => {
                    accepted = m.data.as_data32()[1] & 1 == 1;
                    let _ = tx.send(format!("status {}", u8::from(accepted)));
                }
                x11rb::protocol::Event::ButtonRelease(b) if pressed => {
                    pressed = false;
                    if let Some(t) = target {
                        if accepted {
                            send(t, drop, [win, 0, b.time, 0, 0]);
                            let _ = tx.send("dropped".into());
                        } else {
                            send(t, leave, [win, 0, 0, 0, 0]);
                            let _ = tx.send("left".into());
                        }
                    }
                }
                x11rb::protocol::Event::SelectionRequest(r) if r.selection == selection => {
                    conn.change_property8(
                        xproto::PropMode::REPLACE,
                        r.requestor,
                        r.property,
                        r.target,
                        text,
                    )
                    .expect("data");
                    let notify = xproto::SelectionNotifyEvent {
                        response_type: xproto::SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: r.time,
                        requestor: r.requestor,
                        selection: r.selection,
                        target: r.target,
                        property: r.property,
                    };
                    conn.send_event(false, r.requestor, xproto::EventMask::NO_EVENT, notify)
                        .expect("notify");
                    conn.flush().expect("flush");
                    let _ = tx.send("sent".into());
                }
                x11rb::protocol::Event::ClientMessage(m) if m.type_ == finished => {
                    let _ = tx.send(format!("finished {}", m.data.as_data32()[1] & 1));
                }
                x11rb::protocol::Event::DestroyNotify(d) if d.window == win => return,
                _ => {}
            }
        }
    })
}

/// An X11 program's drag dropped into a Wayland program (XDND, X-10): at the press the X11
/// program takes `XdndSelection` and the compositor's proxy goes over the X screen; its next
/// motion enters the proxy and the drag becomes the Stage's (`DragStarted` with its types); over
/// a Wayland program, the program is offered the X11 types and its acceptance reaches the X11
/// source as `XdndStatus`; released, it is dropped there, reads the text converted from the
/// source, and its finish reaches the source as `XdndFinished`.
#[test]
fn an_x11_drag_drops_into_a_wayland_program() {
    const BTN_LEFT: u32 = 0x110;
    const TEXT: &str = "text/plain;charset=utf-8";
    let Some(dir) = xwayland_dir() else {
        eprintln!("skipped: no Xwayland found (set LINCE_XWAYLAND_DIR)");
        return;
    };
    let mut h = Harness::new();
    let display = h.comp.start_xwayland(Some(&dir)).expect("start Xwayland");
    let xclient = h.comp.xwayland_client().expect("Xwayland is a client");
    pump_until(&mut h, "Xwayland ready", |ev| {
        ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. }))
    });
    let (tx, rx) = mpsc::channel();
    let program = xdnd_source(display, tx, b"dragged from X11");
    pump_until(&mut h, "the X11 window", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
            && ev.iter().any(|e| {
                matches!(
                    e,
                    Event::Mapped {
                        role: Role::Toplevel,
                        ..
                    }
                )
            })
    });
    let xs = h.events.iter().find_map(|e| match e {
        Event::ToplevelCreated { surface, client } if *client == xclient => Some(*surface),
        _ => None,
    });
    let xs = xs.expect("the X11 window");
    let mut b = h.client(ClientCaps::none());
    let _pb = b.pointer();
    let (_sb, ib) = wayland_window(&mut h, &mut b);
    let _ddb = b.data_device();
    h.roundtrip(&mut [&mut b]);

    let mut heard = Vec::new();
    h.comp.pointer_motion(Some((xs, [20.0, 20.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    pump_with(&mut h, &mut b, &rx, &mut heard, "the press", |heard, _| {
        heard.iter().any(|s| s == "pressed")
    });
    for _ in 0..20 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.comp.pointer_motion(Some((xs, [40.0, 20.0])), 3);
    pump_with(
        &mut h,
        &mut b,
        &rx,
        &mut heard,
        "the drag's start",
        |heard, _| heard.iter().any(|s| s == "entered"),
    );
    pump_until(&mut h, "DragStarted", |ev| {
        ev.iter().any(|e| matches!(e, Event::DragStarted { .. }))
    });
    let started = h.events.iter().find_map(|e| match e {
        Event::DragStarted {
            mime_types, origin, ..
        } => Some((mime_types.clone(), *origin)),
        _ => None,
    });
    assert_eq!(started, Some((vec![TEXT.to_string()], Some(xs))));

    h.comp.pointer_motion(Some((ib, [20.0, 30.0])), 4);
    pump_with(&mut h, &mut b, &rx, &mut heard, "the offer", |_, b| {
        b.state.dnd_offer.is_some()
    });
    let offer = b.state.dnd_offer.clone().expect("an offer");
    use wayland_client::Proxy;
    assert_eq!(
        b.state.offers.get(&offer.id()),
        Some(&vec![TEXT.to_string()])
    );
    offer.accept(b.state.dnd_serial, Some(TEXT.into()));
    offer.set_actions(
        wayland_client::protocol::wl_data_device_manager::DndAction::Copy,
        wayland_client::protocol::wl_data_device_manager::DndAction::Copy,
    );
    pump_with(
        &mut h,
        &mut b,
        &rx,
        &mut heard,
        "the source hearing the acceptance",
        |heard, _| heard.iter().any(|s| s == "status 1"),
    );

    h.comp.pointer_button(BTN_LEFT, false, 5);
    pump_with(&mut h, &mut b, &rx, &mut heard, "the drop", |heard, b| {
        heard.iter().any(|s| s == "dropped") && b.state.dnd_events.iter().any(|e| e == "drop")
    });
    assert!(
        h.events.iter().any(
            |e| matches!(e, Event::DragEnded { target: Some(t), validated: true } if *t == ib)
        )
    );
    let (r, w) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe");
    offer.receive(TEXT.into(), std::os::fd::AsFd::as_fd(&w));
    h.roundtrip(&mut [&mut b]);
    drop(w);
    pump_with(
        &mut h,
        &mut b,
        &rx,
        &mut heard,
        "the source sending",
        |heard, _| heard.iter().any(|s| s == "sent"),
    );
    for _ in 0..50 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(read_all(r), b"dragged from X11");
    offer.finish();
    pump_with(
        &mut h,
        &mut b,
        &rx,
        &mut heard,
        "the source hearing the end",
        |heard, _| heard.iter().any(|s| s == "finished 1"),
    );
    assert!(!h.comp.drag_active());

    h.comp.close_toplevel(xs);
    h.comp.flush();
    pump_until(&mut h, "the X11 window's end", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelDestroyed { surface } if *surface == xs))
    });
    program.join().expect("the X11 program");
}

/// Xwayland with an X11 drag source (`xdnd_source`) whose drag has begun: pressed on its window
/// and entered the compositor's proxy (`DragStarted`). Returns its surface and the X11 thread.
fn x11_drag_begun(
    h: &mut Harness,
    c: &mut Client,
    rx_tx: (mpsc::Receiver<String>, mpsc::Sender<String>),
    heard: &mut Vec<String>,
    display: u32,
) -> (
    SurfaceId,
    mpsc::Receiver<String>,
    std::thread::JoinHandle<()>,
) {
    const BTN_LEFT: u32 = 0x110;
    let xclient = h.comp.xwayland_client().expect("Xwayland is a client");
    let (rx, tx) = rx_tx;
    let before = h
        .events
        .iter()
        .filter(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
        .count();
    let program = xdnd_source(display, tx, b"dragged from X11");
    pump_until(h, "the X11 source's window", |ev| {
        ev.iter()
            .filter(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
            .count()
            > before
    });
    let xs = h.events.iter().rev().find_map(|e| match e {
        Event::ToplevelCreated { surface, client } if *client == xclient => Some(*surface),
        _ => None,
    });
    let xs = xs.expect("the X11 source's window");
    pump_until(h, "its map", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::Mapped { surface, .. } if *surface == xs))
    });
    h.comp.pointer_motion(Some((xs, [20.0, 20.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    pump_with(h, c, &rx, heard, "the press", |heard, _| {
        heard.iter().any(|s| s == "pressed")
    });
    for _ in 0..20 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.comp.pointer_motion(Some((xs, [40.0, 20.0])), 3);
    pump_with(h, c, &rx, heard, "the drag's start", |heard, _| {
        heard.iter().any(|s| s == "entered")
    });
    pump_until(h, "DragStarted", |ev| {
        ev.iter().any(|e| matches!(e, Event::DragStarted { .. }))
    });
    (xs, rx, program)
}

/// An X11 program's drag dropped on the native canvas (XDND, X-10): the canvas takes text, the
/// source hears it accepted; released there, the Stage reads the text converted from the source
/// and finishes, and the source hears the end.
#[test]
fn an_x11_drag_drops_on_the_canvas() {
    const BTN_LEFT: u32 = 0x110;
    const TEXT: &str = "text/plain;charset=utf-8";
    let Some(dir) = xwayland_dir() else {
        eprintln!("skipped: no Xwayland found (set LINCE_XWAYLAND_DIR)");
        return;
    };
    let mut h = Harness::new();
    let display = h.comp.start_xwayland(Some(&dir)).expect("start Xwayland");
    pump_until(&mut h, "Xwayland ready", |ev| {
        ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. }))
    });
    let mut c = h.client(ClientCaps::none());
    let mut heard = Vec::new();
    let (tx, rx) = mpsc::channel();
    let (xs, rx, program) = x11_drag_begun(&mut h, &mut c, (rx, tx), &mut heard, display);
    h.comp
        .set_canvas_drop(Some((TEXT.into(), DropAction::Copy)));
    h.comp.pointer_motion(None, 4);
    pump_with(
        &mut h,
        &mut c,
        &rx,
        &mut heard,
        "the acceptance",
        |heard, _| heard.iter().any(|s| s == "status 1"),
    );
    h.comp.pointer_button(BTN_LEFT, false, 5);
    pump_with(&mut h, &mut c, &rx, &mut heard, "the drop", |heard, _| {
        heard.iter().any(|s| s == "dropped")
    });
    let dropped = h.events.iter().find_map(|e| match e {
        Event::CanvasDrop {
            mime_types,
            mime_type,
            action,
        } => Some((mime_types.clone(), mime_type.clone(), *action)),
        _ => None,
    });
    assert_eq!(
        dropped,
        Some((vec![TEXT.to_string()], TEXT.to_string(), DropAction::Copy))
    );
    let (r, w) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe");
    h.comp.read_canvas_drop(TEXT.into(), w).expect("readable");
    pump_with(
        &mut h,
        &mut c,
        &rx,
        &mut heard,
        "the source sending",
        |heard, _| heard.iter().any(|s| s == "sent"),
    );
    for _ in 0..50 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(read_all(r), b"dragged from X11");
    h.comp.finish_canvas_drop();
    pump_with(
        &mut h,
        &mut c,
        &rx,
        &mut heard,
        "the source hearing the end",
        |heard, _| heard.iter().any(|s| s == "finished 1"),
    );
    h.comp.close_toplevel(xs);
    h.comp.flush();
    pump_until(&mut h, "the X11 window's end", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelDestroyed { surface } if *surface == xs))
    });
    program.join().expect("the X11 program");
}

/// An X11 program's drag dropped into another X11 program (XDND, X-10): the compositor enters the
/// target as the source's go-between, without taking `XdndSelection`; the target's acceptance
/// reaches the source, the target reads the text from the source itself, and its finish reaches
/// the source.
#[test]
fn an_x11_drag_drops_into_another_x11_program() {
    const BTN_LEFT: u32 = 0x110;
    let Some(dir) = xwayland_dir() else {
        eprintln!("skipped: no Xwayland found (set LINCE_XWAYLAND_DIR)");
        return;
    };
    let mut h = Harness::new();
    let display = h.comp.start_xwayland(Some(&dir)).expect("start Xwayland");
    let xclient = h.comp.xwayland_client().expect("Xwayland is a client");
    pump_until(&mut h, "Xwayland ready", |ev| {
        ev.iter().any(|e| matches!(e, Event::XwaylandReady { .. }))
    });
    let (ttx, trx) = mpsc::channel();
    let target = xdnd_target(display, ttx, false);
    pump_until(&mut h, "the X11 target", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::ToplevelCreated { client, .. } if *client == xclient))
    });
    let xt = h.events.iter().find_map(|e| match e {
        Event::ToplevelCreated { surface, client } if *client == xclient => Some(*surface),
        _ => None,
    });
    let xt = xt.expect("the X11 target");
    pump_until(&mut h, "its map", |ev| {
        ev.iter()
            .any(|e| matches!(e, Event::Mapped { surface, .. } if *surface == xt))
    });
    let mut c = h.client(ClientCaps::none());
    let mut heard = Vec::new();
    let (tx, rx) = mpsc::channel();
    let (xs, rx, program) = x11_drag_begun(&mut h, &mut c, (rx, tx), &mut heard, display);
    h.comp.pointer_motion(Some((xt, [20.0, 30.0])), 4);
    pump_with(
        &mut h,
        &mut c,
        &rx,
        &mut heard,
        "the source hearing the acceptance",
        |heard, _| heard.iter().any(|s| s == "status 1"),
    );
    let target_heard: Vec<String> = trx.try_iter().collect();
    assert_eq!(
        target_heard.first().map(String::as_str),
        Some("enter text/plain;charset=utf-8,UTF8_STRING,TEXT"),
        "{target_heard:?}"
    );
    h.comp.pointer_button(BTN_LEFT, false, 5);
    pump_with(
        &mut h,
        &mut c,
        &rx,
        &mut heard,
        "the source hearing the end",
        |heard, _| heard.iter().any(|s| s == "finished 1"),
    );
    assert!(
        heard.iter().any(|s| s == "sent"),
        "the target read from the source: {heard:?}"
    );
    let target_heard: Vec<String> = trx.try_iter().collect();
    assert!(
        target_heard.iter().any(|s| s == "data dragged from X11"),
        "{target_heard:?}"
    );
    assert!(
        h.events.iter().any(
            |e| matches!(e, Event::DragEnded { target: Some(t), validated: true } if *t == xt)
        )
    );
    for s in [xs, xt] {
        h.comp.close_toplevel(s);
    }
    h.comp.flush();
    pump_until(&mut h, "the X11 windows' end", |ev| {
        [xs, xt].iter().all(|s| {
            ev.iter()
                .any(|e| matches!(e, Event::ToplevelDestroyed { surface } if surface == s))
        })
    });
    program.join().expect("the X11 source");
    target.join().expect("the X11 target");
}
