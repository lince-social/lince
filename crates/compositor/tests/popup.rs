//! Popups: placement from the positioner inside the caller's constraint rectangle (flip, slide,
//! nested chains), and explicit grabs (keyboard to the popup, dismissal on a press elsewhere).

mod common;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::{wl_seat, wl_surface};
use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner, xdg_surface};

const BTN_LEFT: u32 = 0x110;

/// A mapped 400×300 window; returns its surfaces and the compositor's id.
fn mapped_window(
    h: &mut Harness,
    c: &mut Client,
) -> (wl_surface::WlSurface, xdg_surface::XdgSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(
            id,
            &ToplevelConfigure {
                size: Some([400, 300]),
                ..Default::default()
            },
        )
        .expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(400, 300, 0xffff_ffff, 100);
    surface.attach(Some(&b), 0, 0);
    surface.damage_buffer(0, 0, 400, 300);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    (surface, xdg, id)
}

fn positioner(
    c: &Client,
    size: (i32, i32),
    anchor_rect: (i32, i32, i32, i32),
    anchor: xdg_positioner::Anchor,
    gravity: xdg_positioner::Gravity,
    adjust: xdg_positioner::ConstraintAdjustment,
) -> xdg_positioner::XdgPositioner {
    let p = c
        .state
        .g
        .wm_base
        .as_ref()
        .expect("wm")
        .create_positioner(&c.qh, ());
    p.set_size(size.0, size.1);
    p.set_anchor_rect(anchor_rect.0, anchor_rect.1, anchor_rect.2, anchor_rect.3);
    p.set_anchor(anchor);
    p.set_gravity(gravity);
    p.set_constraint_adjustment(adjust);
    p
}

fn popup(
    c: &Client,
    parent: &xdg_surface::XdgSurface,
    p: &xdg_positioner::XdgPositioner,
) -> (
    wl_surface::WlSurface,
    xdg_surface::XdgSurface,
    xdg_popup::XdgPopup,
) {
    let s = c.surface();
    let xs = c
        .state
        .g
        .wm_base
        .as_ref()
        .expect("wm")
        .get_xdg_surface(&s, &c.qh, ());
    let pp = xs.get_popup(Some(parent), p, &c.qh, ());
    (s, xs, pp)
}

#[test]
fn popups_flip_slide_and_nest_inside_the_constraint() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (_surface, xdg, id) = mapped_window(&mut h, &mut c);
    h.comp
        .set_popup_constraint(id, Some(Rect::new(0, 0, 450, 400)));

    use xdg_positioner::{Anchor, ConstraintAdjustment as Adj, Gravity};
    let p1 = positioner(
        &c,
        (100, 80),
        (380, 10, 20, 20),
        Anchor::BottomRight,
        Gravity::BottomRight,
        Adj::FlipX | Adj::SlideY,
    );
    let (s1, xs1, _pp1) = popup(&c, &xdg, &p1);
    s1.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.popup_configures, vec![(280, 30, 100, 80)]);
    let events = h.take();
    let id1 = newest_surface(&events, c.id).expect("popup surface");
    let created = events.iter().find_map(|e| match e {
        Event::PopupCreated {
            surface,
            parent,
            root,
            geometry,
            ..
        } if *surface == id1 => Some((*parent, *root, *geometry)),
        _ => None,
    });
    assert_eq!(created, Some((id, id, Rect::new(280, 30, 100, 80))));
    xs1.ack_configure(*c.state.surface_configures.last().expect("serial"));

    let p2 = positioner(
        &c,
        (100, 80),
        (380, 10, 20, 20),
        Anchor::BottomRight,
        Gravity::BottomRight,
        Adj::SlideX,
    );
    let (s2, _xs2, _pp2) = popup(&c, &xdg, &p2);
    s2.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.popup_configures.last(), Some(&(350, 30, 100, 80)));

    let p3 = positioner(
        &c,
        (100, 50),
        (90, 0, 10, 10),
        Anchor::TopRight,
        Gravity::BottomRight,
        Adj::FlipX,
    );
    let (s3, _xs3, _pp3) = popup(&c, &xs1, &p3);
    s3.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.popup_configures.last(), Some(&(-10, 0, 100, 50)));
    let events = h.take();
    let id3 = newest_surface(&events, c.id).expect("submenu");
    assert!(events.iter().any(|e| matches!(e, Event::PopupCreated { surface, parent, root, .. } if *surface == id3 && *parent == id1 && *root == id)));

    h.comp.set_popup_constraint(id, None);
    let p4 = positioner(
        &c,
        (100, 80),
        (380, 10, 20, 20),
        Anchor::BottomRight,
        Gravity::BottomRight,
        Adj::FlipX,
    );
    let (s4, _xs4, _pp4) = popup(&c, &xdg, &p4);
    s4.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.popup_configures.last(), Some(&(400, 30, 100, 80)));
}

#[test]
fn explicit_grab_takes_the_keyboard_and_a_press_elsewhere_dismisses() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let _kb = a.keyboard();
    let _ptr = a.pointer();
    let _bptr = b.pointer();
    let (surface_a, xdg_a, id_a) = mapped_window(&mut h, &mut a);
    let (_surface_b, _xdg_b, id_b) = mapped_window(&mut h, &mut b);
    h.roundtrip(&mut [&mut a, &mut b]);

    h.comp.set_keyboard_focus(Some(id_a));
    h.comp.pointer_motion(Some((id_a, [10.0, 12.5])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(a.state.kb_enter, vec![surface_a.id()]);
    let (enter_surface, x, y, _) = a.state.ptr_enter.last().cloned().expect("pointer enter");
    assert_eq!((enter_surface, x, y), (surface_a.id(), 10.0, 12.5));
    let press_serial = a.state.buttons.last().expect("button").0;

    use wayland_client::Proxy;
    use xdg_positioner::{Anchor, ConstraintAdjustment as Adj, Gravity};
    let p = positioner(
        &a,
        (120, 90),
        (10, 12, 1, 1),
        Anchor::BottomRight,
        Gravity::BottomRight,
        Adj::empty(),
    );
    let (ps, pxs, pp) = popup(&a, &xdg_a, &p);
    let seat: &wl_seat::WlSeat = a.state.g.seat.as_ref().expect("seat");
    pp.grab(seat, press_serial);
    ps.commit();
    h.roundtrip(&mut [&mut a, &mut b]);
    let events = h.take();
    let pid = newest_surface(&events, a.id).expect("popup");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::PopupGrabbed { surface } if *surface == pid))
    );
    pxs.ack_configure(*a.state.surface_configures.last().expect("serial"));
    let pb = a.shm_buffer(120, 90, 0xff80_8080, 200);
    ps.attach(Some(&pb), 0, 0);
    ps.damage_buffer(0, 0, 120, 90);
    ps.commit();
    h.roundtrip(&mut [&mut a, &mut b]);
    assert_eq!(a.state.kb_enter.last(), Some(&ps.id()));
    assert_eq!(h.comp.keyboard_focus(), Some(pid));
    h.comp.pointer_button(BTN_LEFT, false, 3);

    h.comp.pointer_motion(Some((id_b, [5.0, 5.0])), 4);
    h.deliver(&mut [&mut a, &mut b]);
    assert!(b.state.ptr_enter.is_empty());
    assert_eq!(a.state.popup_done, 0);

    h.comp.pointer_button(BTN_LEFT, true, 5);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(a.state.popup_done, 1);
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::PopupDismissed { surface } if *surface == pid))
    );
    assert_eq!(h.comp.keyboard_focus(), Some(id_a));
    assert_eq!(a.state.kb_enter.last(), Some(&surface_a.id()));
    h.comp.pointer_button(BTN_LEFT, false, 6);
    h.comp.pointer_motion(Some((id_b, [6.0, 6.0])), 7);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(b.state.ptr_enter.len(), 1);
}

#[test]
fn a_grab_with_a_stale_serial_is_refused() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (_s, xdg, _id) = mapped_window(&mut h, &mut c);
    use xdg_positioner::{Anchor, ConstraintAdjustment as Adj, Gravity};
    let p = positioner(
        &c,
        (50, 50),
        (0, 0, 1, 1),
        Anchor::BottomRight,
        Gravity::BottomRight,
        Adj::empty(),
    );
    let (ps, _pxs, pp) = popup(&c, &xdg, &p);
    pp.grab(c.state.g.seat.as_ref().expect("seat"), 424_242);
    ps.commit();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.popup_done, 1);
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::PopupDismissed { .. }))
    );
}

/// Each window's tree holds its own popups only: one program's menu closing touches nothing of
/// another's, and the Stage's hit test over a window looks only at that window.
#[test]
fn a_windows_tree_holds_only_its_own_popups() {
    use xdg_positioner::{Anchor, ConstraintAdjustment as Adj, Gravity};
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_sa, xa, ida) = mapped_window(&mut h, &mut a);
    let (_sb, xb, idb) = mapped_window(&mut h, &mut b);
    let open = |h: &mut Harness, c: &mut Client, parent: &xdg_surface::XdgSurface| {
        let p = positioner(
            c,
            (100, 80),
            (10, 10, 20, 20),
            Anchor::BottomRight,
            Gravity::BottomRight,
            Adj::empty(),
        );
        let (s, xs, pp) = popup(c, parent, &p);
        s.commit();
        h.roundtrip(&mut [&mut *c]);
        xs.ack_configure(*c.state.surface_configures.last().expect("serial"));
        let buf = c.shm_buffer(100, 80, 0xff00_00ff, 200);
        s.attach(Some(&buf), 0, 0);
        s.commit();
        h.roundtrip(&mut [&mut *c]);
        (s, xs, pp)
    };
    let (spa, xspa, ppa) = open(&mut h, &mut a, &xa);
    let _b_popup = open(&mut h, &mut b, &xb);
    h.take();
    assert_eq!(h.comp.window_tree(ida).len(), 2, "A's window and its menu");
    assert_eq!(h.comp.window_tree(idb).len(), 2, "B's window and its menu");
    let menu = h.comp.window_tree(ida)[1];
    assert_eq!(menu.offset, [30, 30]);
    assert_eq!(
        h.comp.surface_under(ida, [40.0, 40.0]).map(|(s, _)| s),
        Some(menu.surface)
    );

    ppa.destroy();
    xspa.destroy();
    spa.destroy();
    h.roundtrip(&mut [&mut a]);
    let changed: Vec<SurfaceId> = h
        .take()
        .iter()
        .filter_map(|e| match e {
            Event::WindowTreeChanged { root, .. } => Some(*root),
            _ => None,
        })
        .collect();
    assert_eq!(changed, vec![ida]);
    assert_eq!(h.comp.window_tree(ida).len(), 1);
    assert_eq!(h.comp.window_tree(idb).len(), 2);
    assert_eq!(
        h.comp.surface_under(ida, [40.0, 40.0]).map(|(s, _)| s),
        Some(ida),
        "the window is under the closed menu's place"
    );
}

/// A window's new scale (another output, a zoom bucket) reaches its open menu too, not only the
/// menus opened later (X-05).
#[test]
fn an_open_popup_follows_its_windows_scale() {
    use xdg_positioner::{Anchor, ConstraintAdjustment as Adj, Gravity};
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (_s, xdg, id) = mapped_window(&mut h, &mut c);
    let p = positioner(
        &c,
        (100, 80),
        (10, 10, 20, 20),
        Anchor::BottomRight,
        Gravity::BottomRight,
        Adj::empty(),
    );
    let (ps, pxs, _pp) = popup(&c, &xdg, &p);
    let frac = c
        .state
        .g
        .fractional
        .clone()
        .expect("fractional scale manager");
    let _fs = frac.get_fractional_scale(&ps, &c.qh, ());
    ps.commit();
    h.roundtrip(&mut [&mut c]);
    pxs.ack_configure(*c.state.surface_configures.last().expect("serial"));
    let buf = c.shm_buffer(100, 80, 0xff00_00ff, 200);
    ps.attach(Some(&buf), 0, 0);
    ps.commit();
    h.roundtrip(&mut [&mut c]);
    h.take();
    c.state.fractional_scale.clear();
    h.comp.set_surface_scale(id, 1.75);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.fractional_scale.last(),
        Some(&210),
        "1.75 × 120, to the menu's own scale object"
    );
}
