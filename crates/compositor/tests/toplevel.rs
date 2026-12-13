//! A window's life: initial commit, configure, a shared-memory buffer, damage, frame callbacks,
//! presentation feedback, buffer release, unmap.

mod common;

use std::time::Duration;

use common::*;
use lince_compositor::*;
use wayland_protocols::xdg::shell::client::xdg_toplevel;

fn commits(events: &[Event]) -> Vec<&SurfaceCommit> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Commit(c) => Some(c.surfaces.iter()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn present_info(output: OutputId, ms: u64) -> PresentInfo {
    PresentInfo {
        output,
        time: Duration::from_millis(ms),
        refresh_ns: 16_666_667,
        variable_refresh: false,
        seq: ms,
        flags: PresentFlags {
            vsync: true,
            hw_clock: true,
            hw_completion: true,
            zero_copy: false,
        },
    }
}

#[test]
fn toplevel_with_shm_buffer_configure_commit_and_frame_callbacks() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    assert!(
        c.state.shm_formats.contains(&0) && c.state.shm_formats.contains(&1),
        "ARGB and XRGB offered"
    );

    let (surface, xdg, toplevel) = c.toplevel();
    toplevel.set_title("Terminal".into());
    toplevel.set_app_id("org.example.term".into());
    toplevel.set_min_size(100, 50);
    surface.commit();
    h.roundtrip(&mut [&mut c]);

    let events = h.take();
    let id = newest_surface(&events, c.id).expect("surface created");
    let needs = events.iter().find_map(|e| match e {
        Event::ToplevelNeedsConfigure {
            surface,
            title,
            app_id,
            min_size,
            ..
        } if *surface == id => Some((title.clone(), app_id.clone(), *min_size)),
        _ => None,
    });
    assert_eq!(
        needs,
        Some((
            Some("Terminal".into()),
            Some("org.example.term".into()),
            [100, 50]
        ))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ToplevelCreated { surface, .. } if *surface == id))
    );
    assert!(
        c.state.surface_configures.is_empty(),
        "no configure before the caller decides"
    );
    assert!(events.iter().any(
        |e| matches!(e, Event::TreeChanged { root, entries } if *root == id && entries.len() == 1)
    ));

    let cfg = ToplevelConfigure {
        size: Some([200, 100]),
        states: ToplevelStates {
            activated: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let serial = h.comp.configure_toplevel(id, &cfg).expect("configure sent");
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.surface_configures, vec![serial.0]);
    let (w, hgt, states) = c
        .state
        .toplevel_configures
        .last()
        .cloned()
        .expect("toplevel configure");
    assert_eq!((w, hgt), (200, 100));
    assert!(states.contains(&(xdg_toplevel::State::Activated as u32)));
    assert!(c.state.preferred_scale.is_empty());

    xdg.ack_configure(serial.0);
    let buf1 = c.shm_buffer(200, 100, 0xff20_4080, 1);
    surface.attach(Some(&buf1), 0, 0);
    surface.damage_buffer(0, 0, 200, 100);
    surface.frame(&c.qh, FrameTag(1));
    surface.commit();
    h.roundtrip(&mut [&mut c]);

    let events = h.take();
    assert!(
        events.iter().any(
            |e| matches!(e, Event::Mapped { surface, role: Role::Toplevel } if *surface == id)
        )
    );
    let cs = commits(&events);
    assert_eq!(cs.len(), 1);
    let sc = cs[0];
    assert_eq!(sc.surface, id);
    assert_eq!(sc.role, Some(Role::Toplevel));
    assert_eq!(sc.size, [200, 100]);
    assert_eq!(sc.buffer_size, [200, 100]);
    assert_eq!(sc.acked_configure, Some(serial));
    assert!(sc.wants_frame);
    assert_eq!(
        sc.damage_buffer,
        Damage::Full,
        "first content is fully damaged"
    );
    assert_eq!(sc.buffer_damage_rects(), vec![[0, 0, 200, 100]]);
    let BufferUpdate::New(b1) = &sc.buffer else {
        panic!("new buffer expected, got {:?}", sc.buffer)
    };
    assert_eq!((b1.width, b1.height), (200, 100));
    let BufferContent::Shm(shm) = &b1.content else {
        panic!("shm expected")
    };
    assert_eq!(fourcc_name(shm.fourcc), "AR24");
    assert_eq!(shm.stride, 800);
    let mut px = vec![0u8; 4 * 3 * 2];
    assert!(shm.copy([10, 20, 3, 2], &mut px, 12));
    assert!(
        px.chunks(4)
            .all(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]) == 0xff20_4080)
    );
    assert!(
        !shm.copy([199, 0, 2, 1], &mut px, 12),
        "a rectangle outside the buffer is refused"
    );
    let first_serial = sc.serial;
    let b1_id = b1.id;

    h.comp
        .presented(id, first_serial, &present_info(h.output, 1_000));
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.frames_done, vec![(1, 1_000)]);

    let buf2 = c.shm_buffer(200, 100, 0xff00_ff00, 2);
    surface.attach(Some(&buf2), 0, 0);
    surface.damage_buffer(5, 6, 7, 8);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let cs = commits(&events);
    let sc = cs[0];
    assert_eq!(sc.damage_buffer, Damage::Rects(vec![Rect::new(5, 6, 7, 8)]));
    assert_eq!(
        sc.damage_surface,
        Damage::Rects(vec![Rect::new(5, 6, 7, 8)])
    );
    assert!(!sc.wants_frame);
    assert!(
        c.state.released.is_empty(),
        "nothing released before the caller gives it back"
    );
    assert_eq!(h.comp.buffer_holds(b1_id), 1);
    h.comp.release_buffer(b1_id);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.released, vec![1]);

    surface.damage(0, 0, 10, 10);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert!(matches!(
        commits(&events)[0].buffer,
        BufferUpdate::Unchanged
    ));

    surface.attach(None, 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Unmapped { surface, .. } if *surface == id))
    );
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ToplevelNeedsConfigure { surface, .. } if *surface == id))
    );

    toplevel.destroy();
    xdg.destroy();
    surface.destroy();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ToplevelDestroyed { surface } if *surface == id))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::SurfaceDestroyed { surface } if *surface == id))
    );
}

#[test]
fn presentation_feedback_presents_the_newest_and_discards_superseded() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, _tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);

    let pres = c.state.g.presentation.clone().expect("wp_presentation");
    let mut serials = Vec::new();
    for i in 0..3u32 {
        let b = c.shm_buffer(64, 64, 0xff00_0000 | i, 10 + i);
        surface.attach(Some(&b), 0, 0);
        surface.damage_buffer(0, 0, 64, 64);
        pres.feedback(&surface, &c.qh, FbTag(i));
        surface.commit();
        h.roundtrip(&mut [&mut c]);
        let events = h.take();
        let sc = commits(&events)[0].clone();
        assert!(sc.wants_feedback);
        serials.push(sc.serial);
    }
    h.comp.discarded(id, serials[0]);
    h.comp
        .presented(id, serials[2], &present_info(h.output, 2_500));
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.feedback.len(), 3);
    assert_eq!(c.state.feedback[0], (0, Feedback::Discarded));
    assert_eq!(c.state.feedback[1], (1, Feedback::Discarded));
    match &c.state.feedback[2] {
        (
            2,
            Feedback::Presented {
                sec,
                nsec,
                refresh,
                seq,
                flags,
            },
        ) => {
            assert_eq!((*sec, *nsec), (2, 500_000_000));
            assert_eq!(*refresh, 16_666_667);
            assert_eq!(*seq, 2_500);
            assert_eq!(*flags & 1, 1, "vsync flag");
        }
        other => panic!("expected presented, got {other:?}"),
    }
}

#[test]
fn scale_and_outputs_reach_the_program() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, _tl) = c.toplevel();
    let frac = c
        .state
        .g
        .fractional
        .clone()
        .expect("fractional scale manager");
    let _fs = frac.get_fractional_scale(&surface, &c.qh, ());
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    h.comp.set_surface_scale(id, 1.5);
    h.comp.set_surface_outputs(id, &[h.output]);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.fractional_scale.last(), Some(&180), "1.5 × 120");
    assert_eq!(
        c.state.preferred_scale.last(),
        Some(&2),
        "integer scale rounds up"
    );
    assert_eq!(c.state.entered_outputs, 0);
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(30, 20, 0xff00_0000, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.entered_outputs, 1);
}

#[test]
fn closing_a_window_and_activation_state() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, _xdg, _tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    h.comp.configure_toplevel(id, &ToplevelConfigure::default());
    h.comp.close_toplevel(id);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.closed, 1);
    assert!(
        h.comp
            .configure_toplevel(id, &ToplevelConfigure::default())
            .is_none()
    );
}

#[test]
fn unanswered_pings_are_reported_once_and_late_answers_too() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, _tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);

    assert!(h.comp.ping(id));
    h.deliver(&mut [&mut c]);
    h.comp.check_pings(Duration::ZERO);
    h.pump();
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::ClientUnresponsive { .. }))
    );

    c.state.ignore_pings = true;
    assert!(h.comp.ping(id));
    h.deliver(&mut [&mut c]);
    assert!(!h.comp.ping(id), "a ping is already pending");
    h.take();
    h.comp.check_pings(Duration::from_secs(3600));
    h.pump();
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::ClientUnresponsive { .. })),
        "not late yet"
    );
    h.comp.check_pings(Duration::ZERO);
    h.comp.check_pings(Duration::ZERO);
    h.pump();
    let late: Vec<_> = h
        .take()
        .into_iter()
        .filter(|e| matches!(e, Event::ClientUnresponsive { client } if *client == c.id))
        .collect();
    assert_eq!(late.len(), 1);

    let pending = *c.state.pings.last().expect("ping");
    c.state.g.wm_base.as_ref().expect("wm").pong(pending);
    h.roundtrip(&mut [&mut c]);
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::ClientResponsive { client } if *client == c.id))
    );
    assert!(h.comp.ping(id), "a new ping may go out");
}

/// Waits until the compositor's pollable descriptor is readable (its ping timer fired), then
/// dispatches; false after `patience`.
fn pump_when_ready(h: &mut Harness, patience: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec};
    let deadline = std::time::Instant::now() + patience;
    while std::time::Instant::now() < deadline {
        let fd = h.comp.poll_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let ready = rustix::event::poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 5_000_000,
            }),
        )
        .unwrap_or(0)
            > 0;
        if ready {
            h.pump();
            return true;
        }
    }
    false
}

/// With a timeout, the compositor judges pings on its own timer (W-09, round 5): a hung
/// program is reported at its deadline by the dispatch that timer wakes, with no check of the
/// caller's; one that answered in time is not reported, and nothing is armed while no ping is out.
#[test]
fn a_ping_timeout_reports_a_hung_program_on_the_compositors_own_timer() {
    let mut h = Harness::new();
    let timeout = Duration::from_millis(40);
    h.comp.set_ping_timeout(Some(timeout));
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, _tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);
    h.roundtrip(&mut [&mut c]);

    assert!(h.comp.ping(id));
    h.deliver(&mut [&mut c]);
    assert!(
        pump_when_ready(&mut h, Duration::from_secs(2)),
        "the deadline wakes the compositor"
    );
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::ClientUnresponsive { .. })),
        "it answered"
    );
    assert!(
        !pump_when_ready(&mut h, timeout * 3),
        "nothing armed while no ping is out"
    );

    c.state.ignore_pings = true;
    let sent = std::time::Instant::now();
    assert!(h.comp.ping(id));
    h.deliver(&mut [&mut c]);
    let mut reported = false;
    while !reported && sent.elapsed() < Duration::from_secs(2) {
        pump_when_ready(&mut h, Duration::from_millis(100));
        reported = h
            .take()
            .iter()
            .any(|e| matches!(e, Event::ClientUnresponsive { client } if *client == c.id));
    }
    assert!(reported, "reported without check_pings");
    assert!(sent.elapsed() >= timeout, "not before its deadline");
}

#[test]
fn abrupt_client_disconnect_retires_its_mapped_toplevel_once() {
    fn mapped(h: &mut Harness) -> (Client, SurfaceId) {
        let mut c = h.client(ClientCaps::none());
        let (surface, xdg, _tl) = c.toplevel();
        surface.commit();
        h.roundtrip(&mut [&mut c]);
        let id = newest_surface(&h.take(), c.id).expect("surface");
        let serial = h
            .comp
            .configure_toplevel(id, &ToplevelConfigure::default())
            .expect("configure");
        h.deliver(&mut [&mut c]);
        xdg.ack_configure(serial.0);
        let buffer = c.shm_buffer(80, 60, 0xff00_0000, 1);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        h.roundtrip(&mut [&mut c]);
        assert!(h.take().iter().any(
            |e| matches!(e, Event::Mapped { surface, role: Role::Toplevel } if *surface == id)
        ));
        assert_eq!(h.comp.window_root(id), Some(id));
        (c, id)
    }

    let mut h = Harness::new();
    let (gone, id) = mapped(&mut h);
    let (mut other, survivor) = mapped(&mut h);
    let owner = gone.id;
    // Lose the socket without sending any Wayland destructor requests.
    rustix::net::shutdown(&gone.conn, rustix::net::Shutdown::Both).expect("disconnect");
    drop(gone);
    assert!(pump_when_ready(&mut h, Duration::from_secs(5)));
    assert_eq!(h.comp.surface_client(id), None);
    assert_eq!(h.comp.surface_role(id), None);
    assert_eq!(h.comp.window_root(id), None);
    assert!(h.comp.tree(id).is_none());
    assert!(h.comp.window_tree(id).is_empty());

    // Another client still receives events. Include this extra dispatch in
    // the counts so a delayed duplicate teardown cannot pass unnoticed.
    assert_eq!(h.comp.surface_client(survivor), Some(other.id));
    assert_eq!(h.comp.window_root(survivor), Some(survivor));
    h.comp.close_toplevel(survivor);
    h.deliver(&mut [&mut other]);
    assert_eq!(other.state.closed, 1);
    let events = h.take();
    let count = |matches: &dyn Fn(&Event) -> bool| events.iter().filter(|e| matches(e)).count();
    assert_eq!(
        count(&|e| matches!(e, Event::ClientDisconnected { client } if *client == owner)),
        1
    );
    assert_eq!(
        count(&|e| matches!(e, Event::ToplevelDestroyed { surface } if *surface == id)),
        1
    );
    assert_eq!(
        count(&|e| matches!(e, Event::SurfaceDestroyed { surface } if *surface == id)),
        1
    );
}

/// Ending a program that stopped answering (W-09): its connection is closed, and the kill never
/// reaches the compositor's own process — here the test's, which holds both ends.
#[test]
fn ending_a_hung_program_closes_its_connection_and_spares_the_compositor() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, _tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);
    h.roundtrip(&mut [&mut c]);
    assert!(h.comp.end_program(id));
    for _ in 0..20 {
        h.pump();
    }
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::ClientDisconnected { client } if *client == c.id)),
        "its connection is closed"
    );
    let mut heard = false;
    for _ in 0..200 {
        if let Some(guard) = c.queue.prepare_read() {
            match guard.read() {
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => heard = true,
                Ok(_) => {}
            }
        }
        let _ = c.queue.dispatch_pending(&mut c.state);
        heard |= c.conn.protocol_error().is_some();
        if heard {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(heard, "the program hears it");
}
