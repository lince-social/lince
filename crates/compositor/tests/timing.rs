//! Content-update timing (`commit-timing-v1`, `fifo-v1`): a commit's target time and FIFO
//! barriers reach the Stage with that commit, through a synchronised subsurface's cache too;
//! the protocols' errors are raised; neither global is offered unless the Stage honours them.

mod common;

use std::time::Duration;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::wl_surface;

fn config() -> Config {
    Config {
        content_timing: true,
        ..Config::default()
    }
}

fn window(h: &mut Harness, c: &mut Client) -> (wl_surface::WlSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    std::mem::forget((xdg, tl));
    (surface, id)
}

fn commit_of(events: &[Event], id: SurfaceId) -> Option<SurfaceCommit> {
    events.iter().rev().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.iter().find(|s| s.surface == id).cloned(),
        _ => None,
    })
}

fn protocol_error(h: &mut Harness, c: &mut Client) -> (String, u32) {
    for _ in 0..100 {
        let _ = c.conn.flush();
        h.pump();
        let _ = c.queue.dispatch_pending(&mut c.state);
        if let Some(guard) = c.queue.prepare_read() {
            let _ = guard.read();
        }
        if let Some(e) = c.conn.protocol_error() {
            return (e.object_interface, e.code);
        }
    }
    panic!("no protocol error");
}

#[test]
fn target_times_and_barriers_travel_with_their_commit() {
    let mut h = Harness::with_config(config());
    let mut c = h.client(ClientCaps::none());
    let (surface, id) = window(&mut h, &mut c);
    let timer = c
        .state
        .g
        .commit_timing
        .as_ref()
        .expect("commit timing")
        .get_timer(&surface, &c.qh, ());
    let fifo = c
        .state
        .g
        .fifo
        .as_ref()
        .expect("fifo")
        .get_fifo(&surface, &c.qh, ());

    let b = c.shm_buffer(64, 64, 0xff00_ff00, 1);
    timer.set_timestamp(0, 1234, 500_000_000);
    fifo.set_barrier();
    fifo.wait_barrier();
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = commit_of(&h.take(), id).expect("commit");
    assert_eq!(sc.target_time, Some(Duration::new(1234, 500_000_000)));
    assert!(sc.fifo_barrier && sc.fifo_wait);

    surface.damage(0, 0, 4, 4);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = commit_of(&h.take(), id).expect("commit");
    assert_eq!(
        (sc.target_time, sc.fifo_barrier, sc.fifo_wait),
        (None, false, false)
    );

    let child = c.surface();
    let _sub = c
        .state
        .g
        .subcompositor
        .as_ref()
        .expect("subcompositor")
        .get_subsurface(&child, &surface, &c.qh, ());
    let ctimer = c
        .state
        .g
        .commit_timing
        .as_ref()
        .expect("commit timing")
        .get_timer(&child, &c.qh, ());
    let cfifo = c
        .state
        .g
        .fifo
        .as_ref()
        .expect("fifo")
        .get_fifo(&child, &c.qh, ());
    let cb = c.shm_buffer(8, 8, 0xffff_0000, 2);
    ctimer.set_timestamp(0, 10, 0);
    cfifo.set_barrier();
    child.attach(Some(&cb), 0, 0);
    child.commit();
    ctimer.set_timestamp(0, 11, 0);
    cfifo.wait_barrier();
    child.commit();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let ev = h.take();
    let cc = ev
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::Commit(g) => g.surfaces.iter().find(|s| s.surface != id).cloned(),
            _ => None,
        })
        .expect("the child's commit");
    assert_eq!(cc.target_time, Some(Duration::from_secs(11)));
    assert!(cc.fifo_barrier && cc.fifo_wait);
}

#[test]
fn the_timing_rules_are_enforced() {
    let mut h = Harness::with_config(config());

    let mut c = h.client(ClientCaps::none());
    let (surface, _) = window(&mut h, &mut c);
    let timer = c
        .state
        .g
        .commit_timing
        .as_ref()
        .expect("commit timing")
        .get_timer(&surface, &c.qh, ());
    timer.set_timestamp(0, 1, 0);
    timer.set_timestamp(0, 2, 0);
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_commit_timer_v1".to_string(), 1)
    );

    let mut c = h.client(ClientCaps::none());
    let (surface, _) = window(&mut h, &mut c);
    let timer = c
        .state
        .g
        .commit_timing
        .as_ref()
        .expect("commit timing")
        .get_timer(&surface, &c.qh, ());
    timer.set_timestamp(0, 1, 1_000_000_000);
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_commit_timer_v1".to_string(), 0)
    );

    let mut c = h.client(ClientCaps::none());
    let (surface, _) = window(&mut h, &mut c);
    let _a = c
        .state
        .g
        .commit_timing
        .as_ref()
        .expect("commit timing")
        .get_timer(&surface, &c.qh, ());
    let _b = c
        .state
        .g
        .commit_timing
        .as_ref()
        .expect("commit timing")
        .get_timer(&surface, &c.qh, ());
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_commit_timing_manager_v1".to_string(), 0)
    );

    let mut c = h.client(ClientCaps::none());
    let (surface, _) = window(&mut h, &mut c);
    let _a = c
        .state
        .g
        .fifo
        .as_ref()
        .expect("fifo")
        .get_fifo(&surface, &c.qh, ());
    let _b = c
        .state
        .g
        .fifo
        .as_ref()
        .expect("fifo")
        .get_fifo(&surface, &c.qh, ());
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_fifo_manager_v1".to_string(), 0)
    );

    let mut c = h.client(ClientCaps::none());
    let s = c.surface();
    let fifo = c
        .state
        .g
        .fifo
        .as_ref()
        .expect("fifo")
        .get_fifo(&s, &c.qh, ());
    s.destroy();
    fifo.set_barrier();
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_fifo_v1".to_string(), 0)
    );

    let mut h2 = Harness::new();
    let c2 = h2.client(ClientCaps::none());
    assert!(c2.state.g.commit_timing.is_none() && c2.state.g.fifo.is_none());
}
