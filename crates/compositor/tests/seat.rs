//! The seat as the Stage drives it: keys interpreted by xkbcommon for every key and forwarded
//! only on request, pointer and touch in surface-local coordinates, cursor shapes, pointer lock
//! with relative motion, activation tokens, decorations, idle inhibition.

mod common;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::{wl_pointer, wl_surface};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1;
use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1;
use wayland_protocols::xdg::decoration::zv1::client::zxdg_toplevel_decoration_v1;

const KEY_A: u32 = 30;
const KEY_LEFTSHIFT: u32 = 42;
const BTN_LEFT: u32 = 0x110;

fn mapped(h: &mut Harness, c: &mut Client) -> (wl_surface::WlSurface, SurfaceId) {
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
    h.take();
    std::mem::forget(xdg);
    (surface, id)
}

#[test]
fn keys_are_interpreted_for_everyone_and_forwarded_on_request() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let _kb = c.keyboard();
    let (_s, id) = mapped(&mut h, &mut c);
    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut c]);
    assert!(c.state.keymap_size > 0, "the program received the keymap");

    let a = h.comp.key(KEY_A, true);
    assert_eq!(a.keysym, 0x61);
    assert_eq!(a.utf8.as_deref(), Some("a"));
    h.comp.forward_key(&a, 5);
    let a_up = h.comp.key(KEY_A, false);
    h.comp.forward_key(&a_up, 6);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.keys.iter().map(|k| (k.0, k.1)).collect::<Vec<_>>(),
        vec![(KEY_A, 1), (KEY_A, 0)]
    );

    let shift = h.comp.key(KEY_LEFTSHIFT, true);
    assert!(shift.mods.shift);
    let big = h.comp.key(KEY_A, true);
    assert_eq!(big.keysym, 0x41);
    assert_eq!(big.raw_keysym, 0x61);
    assert_eq!(big.utf8.as_deref(), Some("A"));
    assert!(big.mods.shift);
    h.comp.key(KEY_A, false);
    let released = h.comp.key(KEY_LEFTSHIFT, false);
    assert!(!released.mods.shift);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.keys.len(),
        2,
        "keys the Stage kept never reached the program"
    );
}

#[test]
fn pointer_and_touch_arrive_in_surface_coordinates() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let _ptr = c.pointer();
    let _touch = c.touch();
    let (s, id) = mapped(&mut h, &mut c);
    use wayland_client::Proxy;

    h.comp.pointer_motion(Some((id, [12.25, 40.5])), 1);
    h.comp.pointer_motion(Some((id, [13.0, 41.0])), 2);
    h.comp.pointer_button(BTN_LEFT, true, 3);
    h.comp.pointer_button(BTN_LEFT, false, 4);
    h.comp.pointer_axis(
        &AxisEvent {
            source: AxisSource::Wheel,
            vertical: Some(AxisValue {
                value: 24.0,
                v120: Some(120),
                stop: false,
                inverted: false,
            }),
            horizontal: None,
        },
        5,
    );
    h.deliver(&mut [&mut c]);
    let (surf, x, y, _) = c.state.ptr_enter[0].clone();
    assert_eq!((surf, x, y), (s.id(), 12.25, 40.5));
    assert_eq!(c.state.ptr_motion, vec![(13.0, 41.0)]);
    assert_eq!(
        c.state
            .buttons
            .iter()
            .map(|b| (b.1, b.2))
            .collect::<Vec<_>>(),
        vec![(BTN_LEFT, 1), (BTN_LEFT, 0)]
    );
    assert_eq!(
        c.state.axis,
        vec![(wl_pointer::Axis::VerticalScroll as u32, 24.0)]
    );
    assert_eq!(
        c.state.axis_v120,
        vec![(wl_pointer::Axis::VerticalScroll as u32, 120)]
    );

    h.comp.pointer_motion(None, 6);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.ptr_leave, 1);

    h.comp.touch_down(Some((id, [3.0, 4.0])), 0, 7);
    h.comp.touch_frame();
    h.comp.touch_motion(Some((id, [5.0, 6.0])), 0, 8);
    h.comp.touch_frame();
    h.comp.touch_up(0, 9);
    h.comp.touch_frame();
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.touches,
        vec![
            ("down", 0, 3.0, 4.0),
            ("frame", -1, 0.0, 0.0),
            ("motion", 0, 5.0, 6.0),
            ("frame", -1, 0.0, 0.0),
            ("up", 0, 0.0, 0.0),
            ("frame", -1, 0.0, 0.0)
        ]
    );
}

#[test]
fn cursor_shapes_and_cursor_surfaces_are_reported() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (_s, id) = mapped(&mut h, &mut c);
    h.comp.pointer_motion(Some((id, [1.0, 1.0])), 1);
    h.deliver(&mut [&mut c]);
    let enter_serial = c.state.ptr_enter[0].3;
    h.take();

    let device = c
        .state
        .g
        .cursor_shape
        .as_ref()
        .expect("cursor shape")
        .get_pointer(&ptr, &c.qh, ());
    device.set_shape(enter_serial, wp_cursor_shape_device_v1::Shape::Text);
    h.roundtrip(&mut [&mut c]);
    assert!(h.take().iter().any(|e| matches!(e, Event::CursorChanged { image: CursorImage::Named("text"), surface: Some(s) } if *s == id)));

    let cursor = c.surface();
    ptr.set_cursor(enter_serial, Some(&cursor), 4, 5);
    let cb = c.shm_buffer(24, 24, 0xff00_0000, 9);
    cursor.attach(Some(&cb), 0, 0);
    cursor.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let cid = newest_surface(&events, c.id).expect("cursor surface");
    assert!(events.iter().any(|e| matches!(e, Event::CursorChanged { image: CursorImage::Surface(s), surface: Some(at) } if *s == cid && *at == id)));
    let hotspot = events.iter().find_map(|e| match e {
        Event::Commit(c) => c
            .surfaces
            .iter()
            .find(|s| s.surface == cid)
            .and_then(|s| s.cursor_hotspot),
        _ => None,
    });
    assert_eq!(hotspot, Some([4, 5]));
    assert_eq!(h.comp.surface_role(cid), Some(Role::Cursor));
}

/// A lock holds the pointer on its surface (I-11): relative motion only, and a motion the caller
/// routes elsewhere — stale, or its own pointer over native content covering the window — neither
/// moves it nor ends the lock; the keyboard leaving does.
#[test]
fn a_locked_pointer_gets_relative_motion_until_the_keyboard_leaves() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    let _rel = c
        .state
        .g
        .relative
        .as_ref()
        .expect("relative pointer")
        .get_relative_pointer(&ptr, &c.qh, ());
    h.comp.set_keyboard_focus(Some(id));
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    h.take();

    let _lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    assert!(h.take().iter().any(|e| matches!(e,
        Event::PointerConstraintChanged { surface, kind: PointerConstraintKind::Lock { .. }, active: true } if *surface == id)));

    h.comp
        .pointer_relative_motion([3.0, -2.0], [2.5, -1.5], 1_000);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.relative, vec![(3.0, -2.0, 2.5, -1.5)]);

    h.comp.pointer_motion(None, 2);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.locked_events,
        vec![true],
        "routed elsewhere, the pointer stays locked"
    );
    assert_eq!(c.state.ptr_leave, 0);
    h.comp
        .pointer_relative_motion([1.0, 1.0], [1.0, 1.0], 2_000);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.relative.len(), 2, "and still reads relative motion");

    h.comp.set_keyboard_focus(None);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false]);
    assert!(h.take().iter().any(|e| matches!(e, Event::PointerConstraintChanged { surface, active: false, .. } if *surface == id)));
}

/// A lock whose surface loses its content (the window unmaps) ends: it never keeps the pointer on
/// a window that went away.
#[test]
fn a_lock_ends_when_its_window_unmaps() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    h.comp.set_keyboard_focus(Some(id));
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    let _lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    h.take();
    s.attach(None, 0, 0);
    s.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false]);
    assert!(h.take().iter().any(|e| matches!(e, Event::PointerConstraintChanged { surface, active: false, .. } if *surface == id)));
}

/// What the glue sends for one button or scroll frame: the pointer put at the point it is routed
/// to, then the button or the frame.
fn click_as_the_glue_does(h: &mut Harness, id: SurfaceId, at: [f64; 2], time: u32) {
    h.comp.pointer_to(Some((id, at)), time);
    h.comp.pointer_button(BTN_LEFT, true, time);
    h.comp.pointer_to(Some((id, at)), time + 1);
    h.comp.pointer_button(BTN_LEFT, false, time + 1);
}

fn wheel_as_the_glue_does(h: &mut Harness, id: SurfaceId, at: [f64; 2], time: u32) {
    h.comp.pointer_to(Some((id, at)), time);
    h.comp.pointer_axis(
        &AxisEvent {
            source: AxisSource::Wheel,
            vertical: Some(AxisValue {
                value: 15.0,
                v120: Some(120),
                stop: false,
                inverted: false,
            }),
            horizontal: None,
        },
        time,
    );
}

/// A locked pointer stays where it is (I-11): clicks and the wheel reach the game, the motion
/// the glue sends before each of them does not — a game reading absolute motion would see the
/// cursor jump at every click — and relative motion arrives exactly.
#[test]
fn a_locked_pointer_hears_no_motion_across_clicks_and_the_wheel() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    let _rel = c
        .state
        .g
        .relative
        .as_ref()
        .expect("relative pointer")
        .get_relative_pointer(&ptr, &c.qh, ());
    h.comp.set_keyboard_focus(Some(id));
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    let _lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    let motions = c.state.ptr_motion.len();

    for k in 0..3u32 {
        click_as_the_glue_does(&mut h, id, [52.0, 51.0], 10 + 4 * k);
        h.comp
            .pointer_relative_motion([3.0, 1.0], [2.0, 0.5], 1_000 * u64::from(k));
        wheel_as_the_glue_does(&mut h, id, [52.0, 51.0], 12 + 4 * k);
    }
    h.comp.pointer_motion(Some((id, [80.0, 20.0])), 30);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.ptr_motion.len(),
        motions,
        "no absolute motion while locked: {:?}",
        &c.state.ptr_motion[motions..]
    );
    assert_eq!(
        c.state
            .buttons
            .iter()
            .map(|b| (b.1, b.2))
            .collect::<Vec<_>>(),
        [(BTN_LEFT, 1), (BTN_LEFT, 0)].repeat(3)
    );
    assert_eq!(c.state.axis_v120.len(), 3, "every wheel step");
    assert_eq!(c.state.relative, vec![(3.0, 1.0, 2.0, 0.5); 3]);
    assert_eq!(c.state.locked_events, vec![true], "the lock holds");

    h.comp.set_keyboard_focus(None);
    h.comp.pointer_motion(Some((id, [80.0, 20.0])), 31);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false]);
    assert_eq!(&c.state.ptr_motion[motions..], &[(80.0, 20.0)]);
}

/// A lock that activates in the middle of one batch of input (I-11): the motion that brought
/// the pointer onto the surface is delivered before `locked`, and nothing after it — the rest
/// of the batch was routed before the caller heard of the lock. The same when the keyboard
/// arriving activates it (a click: focus, then the press).
#[test]
fn a_lock_activated_within_a_batch_stops_the_rest_of_its_motion() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    let _rel = c
        .state
        .g
        .relative
        .as_ref()
        .expect("relative pointer")
        .get_relative_pointer(&ptr, &c.qh, ());
    h.comp.set_keyboard_focus(Some(id));
    let lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert!(c.state.locked_events.is_empty());

    h.comp.pointer_motion(Some((id, [10.0, 10.0])), 1);
    for k in 1..=5u32 {
        h.comp
            .pointer_motion(Some((id, [10.0 + f64::from(k), 10.0])), 1 + k);
        h.comp
            .pointer_relative_motion([1.0, 0.0], [1.0, 0.0], u64::from(k) * 1_000);
    }
    click_as_the_glue_does(&mut h, id, [15.0, 10.0], 10);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    assert_eq!(
        c.state.ptr_enter.last().map(|e| (e.1, e.2)),
        Some((10.0, 10.0))
    );
    assert!(
        c.state.ptr_motion.is_empty(),
        "no motion after the lock: {:?}",
        c.state.ptr_motion
    );
    assert_eq!(c.state.relative.len(), 5);
    assert_eq!(c.state.relative.iter().map(|r| r.0).sum::<f64>(), 5.0);
    assert_eq!(c.state.buttons.len(), 2);

    h.comp.set_keyboard_focus(None);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false]);
    h.comp.set_keyboard_focus(Some(id));
    click_as_the_glue_does(&mut h, id, [15.0, 10.0], 20);
    h.comp.pointer_motion(Some((id, [40.0, 30.0])), 22);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false, true]);
    assert!(
        c.state.ptr_motion.is_empty(),
        "no motion after the lock: {:?}",
        c.state.ptr_motion
    );
    assert_eq!(c.state.buttons.len(), 4);

    lock.destroy();
    h.roundtrip(&mut [&mut c]);
    h.comp.pointer_motion(Some((id, [41.0, 30.0])), 23);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.ptr_motion, vec![(41.0, 30.0)]);
}

/// A confinement that activates in the middle of one batch of input (I-11): the rest of the
/// batch, routed before the caller heard of it, stays inside the region. Motion past the edge
/// lands on the region's nearest point, once (pressing against the edge moves nothing); a leave
/// over native content and a motion onto another window are dropped. The keyboard leaving frees
/// the pointer.
#[test]
fn a_confinement_activated_within_a_batch_keeps_the_rest_of_its_motion_inside() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    let mut other = h.client(ClientCaps::none());
    let _other_ptr = other.pointer();
    let (_so, ido) = mapped(&mut h, &mut other);
    h.comp.set_keyboard_focus(Some(id));
    let region = c
        .state
        .g
        .compositor
        .clone()
        .expect("wl_compositor")
        .create_region(&c.qh, ());
    region.add(50, 50, 100, 80);
    let _confine = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .confine_pointer(
            &s,
            &ptr,
            Some(&region),
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c, &mut other]);
    assert!(c.state.confined_events.is_empty());

    h.comp.pointer_motion(Some((id, [100.0, 100.0])), 1);
    for k in 1..=5u32 {
        h.comp
            .pointer_motion(Some((id, [100.0 + 20.0 * f64::from(k), 100.0])), 1 + k);
    }
    h.comp.pointer_motion(None, 7);
    h.comp.pointer_motion(Some((ido, [5.0, 5.0])), 8);
    h.comp.pointer_motion(Some((id, [10.0, 200.0])), 9);
    click_as_the_glue_does(&mut h, id, [10.0, 200.0], 10);
    h.deliver(&mut [&mut c, &mut other]);
    assert_eq!(c.state.confined_events, vec![true]);
    assert_eq!(
        c.state.ptr_enter.last().map(|e| (e.1, e.2)),
        Some((100.0, 100.0))
    );
    assert_eq!(
        c.state.ptr_motion,
        vec![
            (120.0, 100.0),
            (140.0, 100.0),
            (149.5, 100.0),
            (50.0, 129.5)
        ]
    );
    assert_eq!(c.state.ptr_leave, 0);
    assert!(
        other.state.ptr_enter.is_empty(),
        "the other window never had the pointer"
    );
    assert_eq!(
        c.state.buttons.len(),
        2,
        "the click reached the confining window"
    );

    h.comp.set_keyboard_focus(None);
    h.comp.pointer_motion(Some((ido, [5.0, 5.0])), 12);
    h.deliver(&mut [&mut c, &mut other]);
    assert_eq!(c.state.confined_events, vec![true, false]);
    assert_eq!(c.state.ptr_leave, 1);
    assert_eq!(other.state.ptr_enter.len(), 1);
}

/// A constraint that is not active hears nothing when the pointer leaves its surface (V-01
/// item 6): a lock waiting for the keyboard is never told `unlocked` without having been
/// `locked`, and one the keyboard ended is not told twice. Chromium and Firefox drop their
/// pointer lock at `unlocked`.
#[test]
fn an_inactive_lock_hears_nothing_when_the_pointer_leaves() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    let _lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.comp.pointer_motion(None, 2);
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 3);
    h.deliver(&mut [&mut c]);
    assert!(
        c.state.locked_events.is_empty(),
        "{:?}",
        c.state.locked_events
    );
    h.comp.set_keyboard_focus(Some(id));
    h.comp.set_keyboard_focus(None);
    h.comp.pointer_motion(None, 4);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false]);
}

/// A click where the pointer already is sends no motion (I-11), as a native compositor sends
/// none: only a point the program would read as different is a motion.
#[test]
fn a_click_where_the_pointer_is_sends_no_motion() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let _ptr = c.pointer();
    let (_s, id) = mapped(&mut h, &mut c);
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    click_as_the_glue_does(&mut h, id, [50.0, 50.0], 2);
    wheel_as_the_glue_does(&mut h, id, [50.0, 50.0], 4);
    click_as_the_glue_does(&mut h, id, [50.001, 50.0], 5);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.ptr_enter.len(), 1);
    assert!(c.state.ptr_motion.is_empty(), "{:?}", c.state.ptr_motion);
    assert_eq!(c.state.buttons.len(), 4);
    assert_eq!(c.state.axis_v120.len(), 1);
    click_as_the_glue_does(&mut h, id, [50.5, 50.0], 7);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.ptr_motion, vec![(50.5, 50.0)]);
    h.comp.pointer_motion(Some((id, [50.5, 50.0])), 9);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.ptr_motion, vec![(50.5, 50.0), (50.5, 50.0)]);
}

/// A constraint holds only while its window has the keyboard (I-04, as Mutter, KWin and sway
/// do): a lock asked for over an unfocused window waits for the keyboard, and moving the
/// keyboard away frees the pointer — the way out of a game that holds it.
#[test]
fn a_lock_follows_the_keyboard() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    h.take();
    let _lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    h.comp.pointer_motion(Some((id, [60.0, 50.0])), 2);
    h.deliver(&mut [&mut c]);
    assert!(
        c.state.locked_events.is_empty(),
        "no lock without the keyboard"
    );
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::PointerConstraintChanged { .. }))
    );

    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    assert!(h.take().iter().any(|e| matches!(e, Event::PointerConstraintChanged { surface, active: true, .. } if *surface == id)));

    h.comp.set_keyboard_focus(None);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false]);
    assert!(h.take().iter().any(|e| matches!(e, Event::PointerConstraintChanged { surface, active: false, .. } if *surface == id)));

    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true, false, true]);
}

/// A program that lets go of an active lock (a game opening its menu) destroys the object, of
/// which Smithay says nothing: the end is still reported after the dispatch, or the Stage would
/// hold the cursor for nobody.
#[test]
fn a_released_lock_is_reported() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    h.comp.set_keyboard_focus(Some(id));
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    let lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    h.take();
    lock.destroy();
    h.roundtrip(&mut [&mut c]);
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::PointerConstraintRemoved { surface } if *surface == id))
    );

    let _again = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert!(h.take().iter().any(|e| matches!(e, Event::PointerConstraintChanged { surface, active: true, .. } if *surface == id)));
}

/// A confinement's region reaches the Stage, and again when the program changes it.
#[test]
fn a_confinement_reports_its_region_and_its_changes() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    h.comp.set_keyboard_focus(Some(id));
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    h.take();
    let compositor = c.state.g.compositor.clone().expect("wl_compositor");
    let region = compositor.create_region(&c.qh, ());
    region.add(10, 10, 100, 80);
    let confine = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .confine_pointer(
            &s,
            &ptr,
            Some(&region),
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.confined_events, vec![true]);
    let rects = |events: &[Event]| {
        events.iter().find_map(|e| match e {
            Event::PointerConstraintChanged {
                surface,
                kind: PointerConstraintKind::Confine { region },
                active: true,
            } if *surface == id => Some(region.as_ref().map(|r| r.rects())),
            _ => None,
        })
    };
    assert_eq!(
        rects(&h.take()),
        Some(Some(vec![Rect::new(10, 10, 100, 80)]))
    );

    let narrower = compositor.create_region(&c.qh, ());
    narrower.add(20, 20, 50, 40);
    confine.set_region(Some(&narrower));
    s.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(
        rects(&h.take()),
        Some(Some(vec![Rect::new(20, 20, 50, 40)]))
    );
}

/// A window destroyed while it holds the pointer frees it.
#[test]
fn a_destroyed_surface_ends_its_lock() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (s, id) = mapped(&mut h, &mut c);
    h.comp.set_keyboard_focus(Some(id));
    h.comp.pointer_motion(Some((id, [50.0, 50.0])), 1);
    h.deliver(&mut [&mut c]);
    let lock = c
        .state
        .g
        .constraints
        .as_ref()
        .expect("constraints")
        .lock_pointer(
            &s,
            &ptr,
            None,
            zwp_pointer_constraints_v1::Lifetime::Persistent,
            &c.qh,
            (),
        );
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.locked_events, vec![true]);
    h.take();
    drop((lock, s, ptr, c));
    for _ in 0..20 {
        h.pump();
    }
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::PointerConstraintRemoved { surface } if *surface == id)),
        "{events:?}"
    );
}

#[test]
fn activation_tokens_from_focused_programs_are_valid() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_ka, _kb) = (a.keyboard(), b.keyboard());
    let (sa, ida) = mapped(&mut h, &mut a);
    let (sb, idb) = mapped(&mut h, &mut b);
    h.comp.set_keyboard_focus(Some(ida));
    let k = h.comp.key(KEY_A, true);
    h.comp.forward_key(&k, 1);
    h.deliver(&mut [&mut a, &mut b]);
    let serial = a.state.keys.last().expect("key").2;

    let token = a
        .state
        .g
        .activation
        .as_ref()
        .expect("activation")
        .get_activation_token(&a.qh, ());
    token.set_serial(serial, a.state.g.seat.as_ref().expect("seat"));
    token.set_surface(&sa);
    token.commit();
    h.roundtrip(&mut [&mut a, &mut b]);
    let t = a.state.activation_tokens.last().cloned().expect("token");
    b.state
        .g
        .activation
        .as_ref()
        .expect("activation")
        .activate(t, &sb);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(h.take().iter().any(|e| matches!(e, Event::ActivationRequested { surface, token_valid: true, .. } if *surface == idb)));

    let token = b
        .state
        .g
        .activation
        .as_ref()
        .expect("activation")
        .get_activation_token(&b.qh, ());
    token.commit();
    h.roundtrip(&mut [&mut a, &mut b]);
    let t = b.state.activation_tokens.last().cloned().expect("token");
    b.state
        .g
        .activation
        .as_ref()
        .expect("activation")
        .activate(t, &sb);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(h.take().iter().any(|e| matches!(e, Event::ActivationRequested { surface, token_valid: false, .. } if *surface == idb)));

    let t = h
        .comp
        .create_activation_token(Some("org.example.app".into()));
    a.state
        .g
        .activation
        .as_ref()
        .expect("activation")
        .activate(t, &sa);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(h.take().iter().any(|e| matches!(e, Event::ActivationRequested { surface, token_valid: true, .. } if *surface == ida)));
}

fn decoration_mode_for(policy: DecorationPolicy) -> Vec<u32> {
    let mut h = Harness::with_config(Config {
        decoration: policy,
        ..Config::default()
    });
    let mut c = h.client(ClientCaps::none());
    let (surface, _xdg, tl) = c.toplevel();
    let deco = c
        .state
        .g
        .decoration
        .as_ref()
        .expect("decoration manager")
        .get_toplevel_decoration(&tl, &c.qh, ());
    deco.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    h.comp.configure_toplevel(id, &ToplevelConfigure::default());
    h.deliver(&mut [&mut c]);
    c.state.decoration_modes.clone()
}

#[test]
fn decoration_mode_follows_the_policy() {
    const CLIENT_SIDE: u32 = 1;
    const SERVER_SIDE: u32 = 2;
    assert_eq!(
        decoration_mode_for(DecorationPolicy::ClientSide).last(),
        Some(&CLIENT_SIDE)
    );
    assert_eq!(
        decoration_mode_for(DecorationPolicy::FollowClient).last(),
        Some(&SERVER_SIDE)
    );
    assert_eq!(
        decoration_mode_for(DecorationPolicy::ServerSide).last(),
        Some(&SERVER_SIDE)
    );
}

#[test]
fn idle_inhibitors_are_reported() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (s, id) = mapped(&mut h, &mut c);
    let inhibitor = c
        .state
        .g
        .idle_inhibit
        .as_ref()
        .expect("idle inhibit")
        .create_inhibitor(&s, &c.qh, ());
    h.roundtrip(&mut [&mut c]);
    assert!(h.take().iter().any(
        |e| matches!(e, Event::IdleInhibitChanged { surface, inhibit: true } if *surface == id)
    ));
    inhibitor.destroy();
    h.roundtrip(&mut [&mut c]);
    assert!(h.take().iter().any(
        |e| matches!(e, Event::IdleInhibitChanged { surface, inhibit: false } if *surface == id)
    ));
}

#[test]
fn touchpad_gestures_reach_the_program_under_the_pointer() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let ptr = c.pointer();
    let (_s, id) = mapped(&mut h, &mut c);
    let g = c.state.g.gestures.clone().expect("pointer gestures");
    let _swipe = g.get_swipe_gesture(&ptr, &c.qh, ());
    let _pinch = g.get_pinch_gesture(&ptr, &c.qh, ());
    let _hold = g.get_hold_gesture(&ptr, &c.qh, ());
    h.comp.pointer_motion(Some((id, [10.0, 10.0])), 1);
    h.deliver(&mut [&mut c]);
    for (i, ev) in [
        Gesture::SwipeBegin { fingers: 2 },
        Gesture::SwipeUpdate { dx: 5.0, dy: -1.5 },
        Gesture::SwipeEnd { cancelled: false },
        Gesture::PinchBegin { fingers: 2 },
        Gesture::PinchUpdate {
            dx: 0.0,
            dy: 0.0,
            scale: 1.5,
            rotation: 10.0,
        },
        Gesture::PinchEnd { cancelled: true },
        Gesture::HoldBegin { fingers: 3 },
        Gesture::HoldEnd { cancelled: false },
    ]
    .iter()
    .enumerate()
    {
        h.comp.pointer_gesture(ev, 2 + i as u32);
    }
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.gesture_events,
        vec![
            "swipe begin 2",
            "swipe update 5 -1.5",
            "swipe end 0",
            "pinch begin 2",
            "pinch update 0 0 1.5 10",
            "pinch end 1",
            "hold begin 3",
            "hold end 0",
        ]
    );
}

/// The Stage's host keymap as text, with two layouts so the group shows.
fn two_layout_keymap() -> String {
    use smithay::input::keyboard::xkb;
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(
        &ctx,
        "",
        "",
        "us,de",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("keymap");
    keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
}

#[test]
fn the_stage_xkb_masks_are_the_only_modifier_state() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let _kb = c.keyboard();
    let (_s, id) = mapped(&mut h, &mut c);

    let keymap = two_layout_keymap();
    h.comp.set_keymap_string(keymap.clone()).expect("keymap");
    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut c]);
    let received = String::from_utf8_lossy(&c.state.keymap_text);
    assert_eq!(received.trim_end_matches('\0'), keymap);
    assert!(h.comp.set_keymap_string("not a keymap".into()).is_err());

    h.comp.set_modifier_masks([1, 0, 0, 1]);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.kb_mods.last(), Some(&[1, 0, 0, 1]));

    let before = c.state.kb_mods.len();
    h.comp.forward_key_masks(KEY_A, true, 7, [0, 4, 2, 1]);
    h.comp.forward_key_masks(KEY_A, false, 8, [0, 4, 2, 1]);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.keys.iter().map(|k| (k.0, k.1)).collect::<Vec<_>>(),
        vec![(KEY_A, 1), (KEY_A, 0)]
    );
    assert_eq!(c.state.kb_mods.len(), before + 1);
    assert_eq!(c.state.kb_mods.last(), Some(&[0, 4, 2, 1]));

    let mut d = h.client(ClientCaps::none());
    let _kb2 = d.keyboard();
    let (_s2, id2) = mapped(&mut h, &mut d);
    h.comp.set_keyboard_focus(Some(id2));
    h.deliver(&mut [&mut c, &mut d]);
    assert_eq!(d.state.kb_mods.last(), Some(&[0, 4, 2, 1]));
}

#[test]
fn tablet_tools_reach_programs_with_their_axes() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let seat = c.state.g.seat.clone().expect("seat");
    let _tseat = c
        .state
        .g
        .tablet_manager
        .as_ref()
        .expect("zwp_tablet_manager_v2")
        .get_tablet_seat(&seat, &c.qh, ());
    let (_s, id) = mapped(&mut h, &mut c);
    let tablet = h.comp.add_tablet(&TabletDesc {
        name: "Test Tablet".into(),
        usb_id: Some((0x056a, 0x0357)),
        syspath: None,
    });
    let pen = h.comp.add_tablet_tool(&ToolDesc {
        kind: ToolKind::Pen,
        hardware_serial: 42,
        hardware_id_wacom: 0x802,
        tilt: true,
        pressure: true,
        distance: false,
        rotation: false,
        slider: false,
        wheel: false,
    });
    h.deliver(&mut [&mut c]);
    assert_eq!((c.state.tablets.len(), c.state.tools.len()), (1, 1));
    assert!(c.state.tool_events.iter().any(|e| e == "serial 42"));

    c.state.tool_events.clear();
    h.comp.tablet_tool_motion(
        pen,
        tablet,
        Some((id, [10.0, 20.0])),
        &ToolAxes {
            tilt: Some([5.0, -5.0]),
            ..ToolAxes::default()
        },
        1,
    );
    h.comp.tablet_tool_tip(pen, true, 2);
    h.comp.tablet_tool_motion(
        pen,
        tablet,
        Some((id, [11.0, 21.0])),
        &ToolAxes {
            pressure: Some(0.5),
            ..ToolAxes::default()
        },
        3,
    );
    h.comp.tablet_tool_button(pen, 0x14b, true, 4);
    h.comp.tablet_tool_tip(pen, false, 5);
    h.comp
        .tablet_tool_motion(pen, tablet, None, &ToolAxes::default(), 6);
    h.deliver(&mut [&mut c]);
    let ev = &c.state.tool_events;
    let at = |name: &str| {
        ev.iter()
            .position(|e| e == name)
            .unwrap_or_else(|| panic!("no {name} in {ev:?}"))
    };
    assert!(
        at("in") < at("down")
            && at("down") < at("motion 11 21")
            && at("motion 11 21") < at("up")
            && at("up") < at("out"),
        "{ev:?}"
    );
    assert!(ev.iter().any(|e| e == "motion 10 20"));
    assert!(
        ev.iter().any(|e| e.starts_with("pressure 32")),
        "half pressure: {ev:?}"
    );
    assert!(ev.iter().any(|e| e == "tilt 5 -5"), "{ev:?}");
    assert!(ev.iter().any(|e| e == "button 331 1"), "{ev:?}");

    h.comp.remove_tablet_tool(pen);
    h.comp.remove_tablet(tablet);
    h.deliver(&mut [&mut c]);
}
