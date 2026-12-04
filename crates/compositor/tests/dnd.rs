//! Drag-and-drop between programs, and the primary selection.

mod common;

use std::os::fd::AsFd;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::{wl_data_device_manager, wl_surface};

const BTN_LEFT: u32 = 0x110;
const KEY_A: u32 = 30;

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
    let b = c.shm_buffer(200, 100, 0xffff_ffff, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    std::mem::forget(xdg);
    (surface, id)
}

fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
    rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe")
}

#[test]
fn drag_from_one_program_and_drop_on_another() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_pa, _pb) = (a.pointer(), b.pointer());
    let (dda, _ddb) = (a.data_device(), b.data_device());
    let (sa, ida) = mapped(&mut h, &mut a);
    let (_sb, idb) = mapped(&mut h, &mut b);

    h.comp.pointer_motion(Some((ida, [10.0, 10.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    h.deliver(&mut [&mut a, &mut b]);
    let press = a.state.buttons.last().expect("press").0;
    let src = a
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&a.qh, ());
    src.offer("text/plain".into());
    src.set_actions(
        wl_data_device_manager::DndAction::Copy | wl_data_device_manager::DndAction::Move,
    );
    a.state.source_data = b"dragged text".to_vec();
    dda.start_drag(Some(&src), &sa, None, press);
    h.roundtrip(&mut [&mut a, &mut b]);
    let started = h.take().into_iter().find_map(|e| match e {
        Event::DragStarted {
            mime_types,
            icon,
            origin,
        } => Some((mime_types, icon, origin)),
        _ => None,
    });
    assert_eq!(
        started,
        Some((vec!["text/plain".to_string()], None, Some(ida)))
    );

    h.comp.pointer_motion(Some((idb, [20.0, 30.0])), 3);
    h.comp.pointer_motion(Some((idb, [22.0, 31.0])), 4);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(b.state.dnd_events, vec!["enter 20 30", "motion 22 31"]);
    let offer = b.state.dnd_offer.clone().expect("drag offer");
    use wayland_client::Proxy;
    assert_eq!(
        b.state.offers.get(&offer.id()),
        Some(&vec!["text/plain".to_string()])
    );
    offer.accept(b.state.dnd_serial, Some("text/plain".into()));
    offer.set_actions(
        wl_data_device_manager::DndAction::Copy,
        wl_data_device_manager::DndAction::Copy,
    );
    h.roundtrip(&mut [&mut b, &mut a]);
    assert!(
        a.state
            .source_events
            .iter()
            .any(|e| e == "target Some(\"text/plain\")"),
        "{:?}",
        a.state.source_events
    );
    assert!(
        a.state.source_events.iter().any(|e| e == "action 1"),
        "copy chosen: {:?}",
        a.state.source_events
    );

    h.comp.pointer_button(BTN_LEFT, false, 5);
    h.deliver(&mut [&mut a, &mut b]);
    assert!(b.state.dnd_events.iter().any(|e| e == "drop"));
    assert!(
        h.take().iter().any(
            |e| matches!(e, Event::DragEnded { target: Some(t), validated: true } if *t == idb)
        )
    );
    assert!(a.state.source_events.iter().any(|e| e == "drop performed"));
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    offer.finish();
    h.roundtrip(&mut [&mut b, &mut a]);
    assert_eq!(read_all(r), b"dragged text");
    assert!(a.state.source_events.iter().any(|e| e == "finished"));
}

#[test]
fn a_drag_released_over_no_program_is_cancelled() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let _pa = a.pointer();
    let dda = a.data_device();
    let (sa, ida) = mapped(&mut h, &mut a);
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
    src.offer("text/uri-list".into());
    src.set_actions(wl_data_device_manager::DndAction::Copy);
    dda.start_drag(Some(&src), &sa, None, press);
    h.roundtrip(&mut [&mut a]);
    h.comp.pointer_motion(None, 3);
    h.comp.pointer_button(BTN_LEFT, false, 4);
    h.deliver(&mut [&mut a]);
    assert!(a.state.source_events.iter().any(|e| e == "cancelled"));
    assert!(h.take().iter().any(|e| matches!(
        e,
        Event::DragEnded {
            target: None,
            validated: false
        }
    )));
}

#[test]
fn primary_selection_round_trips() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_ka, _kb) = (a.keyboard(), b.keyboard());
    let seat_a = a.state.g.seat.clone().expect("seat");
    let seat_b = b.state.g.seat.clone().expect("seat");
    let pda = a
        .state
        .g
        .primary
        .as_ref()
        .expect("primary manager")
        .get_device(&seat_a, &a.qh, ());
    let _pdb = b
        .state
        .g
        .primary
        .as_ref()
        .expect("primary manager")
        .get_device(&seat_b, &b.qh, ());
    let (_sa, ida) = mapped(&mut h, &mut a);
    let (_sb, idb) = mapped(&mut h, &mut b);

    h.comp.set_keyboard_focus(Some(ida));
    let k = h.comp.key(KEY_A, true);
    h.comp.forward_key(&k, 1);
    h.deliver(&mut [&mut a, &mut b]);
    let serial = a.state.keys.last().expect("key").2;
    let src = a
        .state
        .g
        .primary
        .as_ref()
        .expect("primary manager")
        .create_source(&a.qh, ());
    src.offer("text/plain".into());
    a.state.source_data = b"selected by A".to_vec();
    pda.set_selection(Some(&src), serial);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(h.take().iter().any(|e| matches!(e,
        Event::SelectionChanged { kind: SelectionKind::Primary, mime_types: Some(m) } if m == &vec!["text/plain".to_string()])));

    h.comp.set_keyboard_focus(Some(idb));
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.primary_selection.clone().expect("primary offer");
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    assert_eq!(read_all(r), b"selected by A");

    h.comp
        .set_selection(SelectionKind::Primary, vec!["text/plain".into()]);
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b
        .state
        .primary_selection
        .clone()
        .expect("native primary offer");
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    let fd = h.take().into_iter().find_map(|e| match e {
        Event::SelectionRequested {
            kind: SelectionKind::Primary,
            fd,
            ..
        } => Some(fd),
        _ => None,
    });
    write_all(fd.expect("primary requested"), b"native words");
    assert_eq!(read_all(r), b"native words");
}

/// A drag begun on program A with a press, offering URIs and text.
fn drag_from(
    h: &mut Harness,
    a: &mut Client,
    sa: &wl_surface::WlSurface,
    ida: SurfaceId,
) -> wayland_client::protocol::wl_data_source::WlDataSource {
    let dda = a.data_device();
    h.comp.pointer_motion(Some((ida, [5.0, 5.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    h.deliver(&mut [&mut *a]);
    let press = a.state.buttons.last().expect("press").0;
    let src = a
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&a.qh, ());
    src.offer("text/uri-list".into());
    src.offer("text/plain".into());
    src.set_actions(
        wl_data_device_manager::DndAction::Copy | wl_data_device_manager::DndAction::Move,
    );
    a.state.source_data = b"file:///home/user/photo.png\r\n".to_vec();
    dda.start_drag(Some(&src), sa, None, press);
    h.roundtrip(&mut [&mut *a]);
    src
}

#[test]
fn a_drop_on_the_canvas_reaches_the_stage() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_pa, _pb) = (a.pointer(), b.pointer());
    let _ddb = b.data_device();
    let (sa, ida) = mapped(&mut h, &mut a);
    let (sb, idb) = mapped(&mut h, &mut b);
    let _src = drag_from(&mut h, &mut a, &sa, ida);
    assert!(h.comp.drag_active());
    let started = h.take().into_iter().find_map(|e| match e {
        Event::DragStarted { mime_types, .. } => Some(mime_types),
        _ => None,
    });
    assert_eq!(
        started,
        Some(vec!["text/uri-list".to_string(), "text/plain".to_string()])
    );
    h.comp
        .set_canvas_drop(Some(("text/uri-list".into(), DropAction::Copy)));

    h.comp.pointer_motion(Some((idb, [20.0, 30.0])), 3);
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.dnd_offer.clone().expect("drag offer");
    offer.accept(b.state.dnd_serial, Some("text/plain".into()));
    offer.set_actions(
        wl_data_device_manager::DndAction::Copy,
        wl_data_device_manager::DndAction::Copy,
    );
    h.roundtrip(&mut [&mut b, &mut a]);
    assert!(
        a.state
            .source_events
            .iter()
            .any(|e| e == "target Some(\"text/plain\")")
    );

    a.state.source_events.clear();
    h.comp.pointer_motion(None, 4);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(b.state.dnd_events.last().map(String::as_str), Some("leave"));
    assert_eq!(
        a.state.source_events,
        vec![
            "target Some(\"text/uri-list\")".to_string(),
            "action 1".to_string()
        ]
    );

    h.comp.pointer_button(BTN_LEFT, false, 5);
    h.deliver(&mut [&mut a, &mut b]);
    let ev = h.take();
    assert!(ev.iter().any(|e| matches!(
        e,
        Event::DragEnded {
            target: None,
            validated: true
        }
    )));
    let dropped = ev.iter().find_map(|e| match e {
        Event::CanvasDrop {
            mime_types,
            mime_type,
            action,
        } => Some((mime_types.clone(), mime_type.clone(), *action)),
        _ => None,
    });
    assert_eq!(
        dropped,
        Some((
            vec!["text/uri-list".to_string(), "text/plain".to_string()],
            "text/uri-list".to_string(),
            DropAction::Copy
        ))
    );
    assert!(a.state.source_events.iter().any(|e| e == "drop performed"));
    assert!(!b.state.dnd_events.iter().any(|e| e == "drop"));
    assert!(!h.comp.drag_active());

    let (r, w) = pipe();
    h.comp
        .read_canvas_drop("text/uri-list".into(), w)
        .expect("readable");
    assert_eq!(
        h.comp.read_canvas_drop("image/png".into(), pipe().1),
        Err(SelectionError::Unavailable)
    );
    h.deliver(&mut [&mut a]);
    assert_eq!(read_all(r), b"file:///home/user/photo.png\r\n");
    h.comp.finish_canvas_drop();
    h.deliver(&mut [&mut a]);
    assert!(a.state.source_events.iter().any(|e| e == "finished"));

    use wayland_client::Proxy;
    let entered = b.state.ptr_enter.len();
    h.comp.pointer_motion(Some((idb, [1.0, 2.0])), 6);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(b.state.ptr_enter.len(), entered + 1);
    assert_eq!(b.state.ptr_enter.last().map(|e| e.0.clone()), Some(sb.id()));
}

#[test]
fn a_refusing_canvas_cancels_and_touch_drags_drop_too() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let _pa = a.pointer();
    let (sa, ida) = mapped(&mut h, &mut a);

    let _src = drag_from(&mut h, &mut a, &sa, ida);
    h.comp
        .set_canvas_drop(Some(("image/png".into(), DropAction::Copy)));
    h.comp.pointer_motion(None, 3);
    h.deliver(&mut [&mut a]);
    assert!(a.state.source_events.iter().any(|e| e == "target None"));
    h.comp.pointer_button(BTN_LEFT, false, 4);
    h.deliver(&mut [&mut a]);
    assert!(a.state.source_events.iter().any(|e| e == "cancelled"));
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::CanvasDrop { .. }))
    );

    let _touch = a.touch();
    let dda = a.data_device();
    h.roundtrip(&mut [&mut a]);
    h.comp.touch_down(Some((ida, [8.0, 8.0])), 3, 10);
    h.comp.touch_frame();
    h.deliver(&mut [&mut a]);
    let serial = *a.state.touch_serials.last().expect("touch serial");
    let src = a
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&a.qh, ());
    src.offer("text/plain".into());
    src.set_actions(wl_data_device_manager::DndAction::Copy);
    a.state.source_events.clear();
    dda.start_drag(Some(&src), &sa, None, serial);
    h.roundtrip(&mut [&mut a]);
    assert!(h.comp.drag_active());
    h.comp
        .set_canvas_drop(Some(("text/plain".into(), DropAction::Copy)));
    h.comp.touch_motion(None, 3, 11);
    h.comp.touch_up(3, 12);
    h.deliver(&mut [&mut a]);
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::CanvasDrop { mime_type, .. } if mime_type == "text/plain"))
    );
    assert!(a.state.source_events.iter().any(|e| e == "drop performed"));
    h.comp.cancel_drag();
    h.deliver(&mut [&mut a]);
    assert!(a.state.source_events.iter().any(|e| e == "cancelled"));
    assert!(!a.state.source_events.iter().any(|e| e == "finished"));
    assert_eq!(
        h.comp.read_canvas_drop("text/plain".into(), pipe().1),
        Err(SelectionError::Unavailable)
    );
}

/// Native content dragged into a program (`05d` §11): the program over which it passes gets an
/// offer of the canvas's types; its choice reaches the Stage; dropped there, the program asks
/// for the data, which the Stage writes, and finishes.
#[test]
fn native_content_dragged_into_a_program() {
    let mut h = Harness::new();
    let mut b = h.client(ClientCaps::none());
    let _pb = b.pointer();
    let _ddb = b.data_device();
    let (_sb, idb) = mapped(&mut h, &mut b);
    h.comp.pointer_motion(Some((idb, [5.0, 5.0])), 1);
    h.deliver(&mut [&mut b]);
    assert!(h.comp.start_canvas_drag(
        vec!["text/plain".into(), "text/uri-list".into()],
        &[DropAction::Copy, DropAction::Move],
        None
    ));
    assert!(
        !h.comp
            .start_canvas_drag(vec!["text/plain".into()], &[DropAction::Copy], None),
        "one drag at a time"
    );
    assert!(h.comp.drag_active());

    h.comp.pointer_motion(Some((idb, [40.0, 30.0])), 2);
    h.deliver(&mut [&mut b]);
    assert_eq!(
        b.state.dnd_events.last().map(String::as_str),
        Some("enter 40 30")
    );
    let offer = b.state.dnd_offer.clone().expect("an offer");
    use wayland_client::Proxy;
    assert_eq!(
        b.state.offers.get(&offer.id()),
        Some(&vec!["text/plain".to_string(), "text/uri-list".to_string()])
    );
    assert!(h.take().iter().any(|e| matches!(e, Event::CanvasDragTarget { surface: Some(s), mime_type: None, action: None } if *s == idb)));
    offer.accept(b.state.dnd_serial, Some("text/plain".into()));
    offer.set_actions(
        wl_data_device_manager::DndAction::Copy | wl_data_device_manager::DndAction::Move,
        wl_data_device_manager::DndAction::Move,
    );
    h.roundtrip(&mut [&mut b]);
    let last_target = h.take().into_iter().rev().find_map(|e| match e {
        Event::CanvasDragTarget {
            surface,
            mime_type,
            action,
        } => Some((surface, mime_type, action)),
        _ => None,
    });
    assert_eq!(
        last_target,
        Some((
            Some(idb),
            Some("text/plain".to_string()),
            Some(DropAction::Move)
        )),
        "the program takes text, moved"
    );

    h.comp.pointer_button(BTN_LEFT, false, 3);
    h.deliver(&mut [&mut b]);
    assert!(b.state.dnd_events.iter().any(|e| e == "drop"));
    assert!(
        h.take().iter().any(
            |e| matches!(e, Event::DragEnded { target: Some(t), validated: true } if *t == idb)
        )
    );
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b]);
    let fd = h.take().into_iter().find_map(|e| match e {
        Event::CanvasDragSend { mime_type, fd } if mime_type == "text/plain" => Some(fd),
        _ => None,
    });
    let mut f = std::fs::File::from(fd.expect("the program asked for the data"));
    std::io::Write::write_all(&mut f, b"a card's text").expect("write");
    drop(f);
    assert_eq!(read_all(r), b"a card's text");
    offer.finish();
    h.roundtrip(&mut [&mut b]);
    assert!(h.take().iter().any(|e| matches!(
        e,
        Event::CanvasDragFinished {
            action: Some(DropAction::Move)
        }
    )));
    assert!(!h.comp.drag_active());
}

/// Native content that goes back to the canvas: the program hears it leave, nothing is dropped
/// on it, and the drop is the Stage's.
#[test]
fn native_content_dragged_back_to_the_canvas() {
    let mut h = Harness::new();
    let mut b = h.client(ClientCaps::none());
    let _pb = b.pointer();
    let _ddb = b.data_device();
    let (_sb, idb) = mapped(&mut h, &mut b);
    assert!(
        h.comp
            .start_canvas_drag(vec!["image/png".into()], &[DropAction::Copy], None)
    );
    h.comp.pointer_motion(Some((idb, [10.0, 10.0])), 1);
    h.deliver(&mut [&mut b]);
    let offer = b.state.dnd_offer.clone().expect("an offer");
    offer.accept(b.state.dnd_serial, Some("image/png".into()));
    offer.set_actions(
        wl_data_device_manager::DndAction::Copy,
        wl_data_device_manager::DndAction::Copy,
    );
    h.roundtrip(&mut [&mut b]);
    h.take();
    h.comp.pointer_motion(None, 2);
    h.comp.pointer_button(BTN_LEFT, false, 3);
    h.deliver(&mut [&mut b]);
    assert_eq!(b.state.dnd_events.last().map(String::as_str), Some("leave"));
    assert!(!b.state.dnd_events.iter().any(|e| e == "drop"));
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CanvasDragTarget { surface: None, .. }))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::DragEnded {
            target: None,
            validated: false
        }
    )));
    let (_r, w) = pipe();
    offer.receive("image/png".into(), w.as_fd());
    h.roundtrip(&mut [&mut b]);
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::CanvasDragSend { .. }))
    );
}
