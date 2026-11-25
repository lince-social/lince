//! Subsurfaces: a synchronised child's update arrives in one group with its parent's; the
//! flattened tree follows positions and stacking; `surface_under` honours order and input
//! regions; viewports map damage.

mod common;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::wl_surface;

fn groups(events: &[Event]) -> Vec<Vec<SurfaceId>> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Commit(c) => Some(c.surfaces.iter().map(|s| s.surface).collect()),
            _ => None,
        })
        .collect()
}

fn tree_of(events: &[Event], root: SurfaceId) -> Option<Vec<(SurfaceId, [i32; 2])>> {
    events.iter().rev().find_map(|e| match e {
        Event::TreeChanged { root: r, entries } if *r == root => Some(entries.iter().map(|t| (t.surface, t.offset)).collect()),
        _ => None,
    })
}

fn mapped(h: &mut Harness, c: &mut Client, size: (i32, i32)) -> (wl_surface::WlSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    std::mem::forget(xdg.clone());
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(size.0, size.1, 0xffff_ffff, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    (surface, id)
}

#[test]
fn synchronised_children_arrive_with_their_parent() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (parent, pid) = mapped(&mut h, &mut c, (400, 300));
    let child = c.surface();
    let sub = c.state.g.subcompositor.as_ref().expect("subcompositor").get_subsurface(&child, &parent, &c.qh, ());
    sub.set_position(10, 20);
    let cb = c.shm_buffer(50, 40, 0xff00_00ff, 2);
    child.attach(Some(&cb), 0, 0);
    child.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let cid = newest_surface(&events, c.id).expect("child");
    assert!(groups(&events).is_empty(), "a synchronised child waits for its parent");

    parent.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert_eq!(groups(&events), vec![vec![cid, pid]], "one group, child first");
    assert_eq!(tree_of(&events, pid), Some(vec![(pid, [0, 0]), (cid, [10, 20])]));
    assert_eq!(h.comp.surface_role(cid), Some(Role::Subsurface));

    // Desynchronised, the child updates alone.
    sub.set_desync();
    let cb2 = c.shm_buffer(50, 40, 0xff00_ff00, 3);
    child.attach(Some(&cb2), 0, 0);
    child.damage_buffer(0, 0, 5, 5);
    child.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert_eq!(groups(&events), vec![vec![cid]]);

    // The pointer over the child hits the child, in its own coordinates.
    assert_eq!(h.comp.surface_under(pid, [15.0, 25.0]), Some((cid, [5.0, 5.0])));
    assert_eq!(h.comp.surface_under(pid, [100.0, 100.0]), Some((pid, [100.0, 100.0])));
    assert_eq!(h.comp.surface_under(pid, [500.0, 500.0]), None);

    // An empty input region lets presses fall through to the parent.
    let region = c.compositor().create_region(&c.qh, ());
    child.set_input_region(Some(&region));
    child.commit();
    h.roundtrip(&mut [&mut c]);
    h.take();
    assert_eq!(h.comp.surface_under(pid, [15.0, 25.0]), Some((pid, [15.0, 25.0])));

    // Restacked below its parent: the tree reports the new order.
    child.set_input_region(None);
    sub.place_below(&parent);
    child.commit();
    parent.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert_eq!(tree_of(&events, pid), Some(vec![(cid, [10, 20]), (pid, [0, 0])]));
    assert_eq!(h.comp.surface_under(pid, [15.0, 25.0]), Some((pid, [15.0, 25.0])), "the parent is on top now");

    // The child goes away: the tree shrinks.
    sub.destroy();
    child.destroy();
    parent.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert_eq!(tree_of(&events, pid), Some(vec![(pid, [0, 0])]));
}

#[test]
fn viewport_and_scale_shape_the_surface_and_its_damage() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, _xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
    h.deliver(&mut [&mut c]);
    _xdg.ack_configure(serial.0);

    // A 200×200 buffer at scale 2 is a 100×100 surface.
    let b = c.shm_buffer(200, 200, 0xff00_0000, 1);
    surface.set_buffer_scale(2);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let sc = events.iter().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.first().cloned(),
        _ => None,
    });
    let sc = sc.expect("commit");
    assert_eq!(sc.size, [100, 100]);
    assert_eq!(sc.buffer_scale, 2);

    // Surface damage converts to buffer pixels at twice the size.
    surface.damage(10, 10, 5, 5);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = h.take().into_iter().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.first().cloned(),
        _ => None,
    });
    let sc = sc.expect("commit");
    assert_eq!(sc.damage_buffer, Damage::Rects(vec![Rect::new(20, 20, 10, 10)]));
    assert_eq!(sc.damage_surface, Damage::Rects(vec![Rect::new(10, 10, 5, 5)]));

    // A viewport crops the right half of the buffer and stretches it to 300×150.
    let vp = c.state.g.viewporter.as_ref().expect("viewporter").get_viewport(&surface, &c.qh, ());
    vp.set_source(50.0, 0.0, 50.0, 100.0);
    vp.set_destination(300, 150);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = h.take().into_iter().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.first().cloned(),
        _ => None,
    });
    let sc = sc.expect("commit");
    assert_eq!(sc.size, [300, 150]);
    assert_eq!(sc.viewport_dst, Some([300, 150]));
    assert_eq!(sc.damage_buffer, Damage::Full, "a new viewport damages everything");
    // Buffer damage in the cropped-away half maps to nothing on the surface.
    surface.damage_buffer(0, 0, 50, 50);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = h.take().into_iter().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.first().cloned(),
        _ => None,
    });
    let sc = sc.expect("commit");
    assert_eq!(sc.damage_surface, Damage::None);
    assert_eq!(sc.damage_buffer, Damage::Rects(vec![Rect::new(0, 0, 50, 50)]));
}

#[test]
fn the_whole_window_is_reported_in_paint_order() {
    use wayland_protocols::xdg::shell::client::xdg_positioner;
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    // Client-side shadows: the window's frame starts 10 px inside the surface.
    xdg.set_window_geometry(10, 10, 380, 280);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(400, 300, 0xffff_ffff, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);

    let child = c.surface();
    let sub = c.state.g.subcompositor.as_ref().expect("subcompositor").get_subsurface(&child, &surface, &c.qh, ());
    sub.set_position(5, 6);
    let cb = c.shm_buffer(20, 20, 0xff00_00ff, 2);
    child.attach(Some(&cb), 0, 0);
    child.commit();
    surface.commit();
    h.roundtrip(&mut [&mut c]);

    // A menu at the window frame's corner: its surface sits at the frame's origin, (10, 10).
    let p = c.state.g.wm_base.as_ref().expect("wm").create_positioner(&c.qh, ());
    p.set_size(100, 50);
    p.set_anchor_rect(0, 0, 1, 1);
    p.set_anchor(xdg_positioner::Anchor::TopLeft);
    p.set_gravity(xdg_positioner::Gravity::BottomRight);
    let ps = c.surface();
    let pxs = c.state.g.wm_base.as_ref().expect("wm").get_xdg_surface(&ps, &c.qh, ());
    let _pp = pxs.get_popup(Some(&xdg), &p, &c.qh, ());
    ps.commit();
    h.roundtrip(&mut [&mut c]);
    pxs.ack_configure(*c.state.surface_configures.last().expect("serial"));
    let pb = c.shm_buffer(100, 50, 0xff80_8080, 3);
    ps.attach(Some(&pb), 0, 0);
    ps.commit();
    h.roundtrip(&mut [&mut c]);

    let events = h.take();
    let last = events.iter().rev().find_map(|e| match e {
        Event::WindowTreeChanged { root, entries } if *root == id => Some(entries.clone()),
        _ => None,
    });
    let entries = last.expect("window tree");
    let shape: Vec<([i32; 2], [i32; 2])> = entries.iter().map(|e| (e.offset, e.size)).collect();
    assert_eq!(shape, vec![([0, 0], [400, 300]), ([5, 6], [20, 20]), ([10, 10], [100, 50])]);
    assert_eq!(h.comp.window_tree(id), entries);
    // Each surface's place inside its window, for implicit grabs.
    for e in &entries {
        assert_eq!(h.comp.surface_offset(id, e.surface), Some(e.offset));
    }
    assert_eq!(h.comp.surface_offset(id, SurfaceId(u64::MAX)), None);
    // Input finds the menu first, then the subsurface, then the window.
    assert_eq!(h.comp.surface_under(id, [12.0, 12.0]).map(|(_, p)| p), Some([2.0, 2.0]));
    assert_eq!(h.comp.surface_under(id, [6.0, 7.0]).map(|(_, p)| p), Some([1.0, 1.0]));
}

fn last_commit(events: &[Event]) -> Option<SurfaceCommit> {
    events.iter().rev().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.last().cloned(),
        _ => None,
    })
}

/// A program's ordinary frame — a new buffer of the same size — changes no tree, so the commit
/// path never recomputes or reports one; a new size does.
#[test]
fn a_new_frame_of_the_same_size_changes_no_tree() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, id) = mapped(&mut h, &mut c, (300, 200));
    h.take();
    let trees = |events: &[Event]| events.iter().filter(|e| matches!(e, Event::TreeChanged { .. } | Event::WindowTreeChanged { .. })).count();
    for i in 0..3 {
        let b = c.shm_buffer(300, 200, 0xff00_ff00, 10 + i);
        surface.attach(Some(&b), 0, 0);
        surface.damage_buffer(0, 0, 16, 16);
        surface.commit();
        h.roundtrip(&mut [&mut c]);
        let events = h.take();
        assert!(last_commit(&events).is_some(), "the frame is reported");
        assert_eq!(trees(&events), 0, "frame {i} changed no tree");
    }
    let b = c.shm_buffer(320, 200, 0xff00_ff00, 20);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let reported = events.iter().find_map(|e| match e {
        Event::WindowTreeChanged { root, entries } if *root == id => Some(entries.clone()),
        _ => None,
    });
    assert_eq!(reported, Some(vec![WindowSurface { surface: id, offset: [0, 0], size: [320, 200] }]));
    assert_eq!(h.comp.window_tree(id), reported.unwrap_or_default());
}

/// A viewport's source reaches the Stage in buffer pixels; one outside the buffer is the
/// protocol's `out_of_buffer` error.
#[test]
fn a_viewport_source_is_given_in_buffer_pixels_and_checked() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (surface, _id) = mapped(&mut h, &mut c, (1920, 1088));
    h.take();
    // A decoder's buffer with 8 padding rows, cropped to its 1080 visible rows and shown at
    // 1280 × 720.
    let vp = c.state.g.viewporter.as_ref().expect("viewporter").get_viewport(&surface, &c.qh, ());
    vp.set_source(0.0, 0.0, 1920.0, 1080.0);
    vp.set_destination(1280, 720);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = last_commit(&h.take()).expect("commit");
    assert_eq!(sc.size, [1280, 720]);
    assert_eq!(sc.buffer_source(), Some([0.0, 0.0, 1920.0, 1080.0]));
    // Without a source the whole buffer is shown.
    vp.set_source(-1.0, -1.0, -1.0, -1.0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = last_commit(&h.take()).expect("commit");
    assert_eq!(sc.buffer_source(), None);
    assert_eq!(sc.size, [1280, 720]);
    // Past the buffer's last row.
    vp.set_source(0.0, 8.0, 1920.0, 1088.0);
    surface.commit();
    let (interface, code) = client_protocol_error(&mut h, &mut c);
    assert_eq!((interface.as_str(), code), ("wp_viewport", 2), "out_of_buffer");
}
