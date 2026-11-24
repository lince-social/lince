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
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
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

    // A press on program A starts the implicit grab the drag answers.
    h.comp.pointer_motion(Some((ida, [10.0, 10.0])), 1);
    h.comp.pointer_button(BTN_LEFT, true, 2);
    h.deliver(&mut [&mut a, &mut b]);
    let press = a.state.buttons.last().expect("press").0;
    let src = a.state.g.ddm.as_ref().expect("ddm").create_data_source(&a.qh, ());
    src.offer("text/plain".into());
    src.set_actions(wl_data_device_manager::DndAction::Copy | wl_data_device_manager::DndAction::Move);
    a.state.source_data = b"dragged text".to_vec();
    dda.start_drag(Some(&src), &sa, None, press);
    h.roundtrip(&mut [&mut a, &mut b]);
    let started = h.take().into_iter().find_map(|e| match e {
        Event::DragStarted { mime_types, icon, origin } => Some((mime_types, icon, origin)),
        _ => None,
    });
    assert_eq!(started, Some((vec!["text/plain".to_string()], None, Some(ida))));

    // Over program B: it is offered the drag at the surface-local position.
    h.comp.pointer_motion(Some((idb, [20.0, 30.0])), 3);
    h.comp.pointer_motion(Some((idb, [22.0, 31.0])), 4);
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(b.state.dnd_events, vec!["enter 20 30", "motion 22 31"]);
    let offer = b.state.dnd_offer.clone().expect("drag offer");
    use wayland_client::Proxy;
    assert_eq!(b.state.offers.get(&offer.id()), Some(&vec!["text/plain".to_string()]));
    offer.accept(b.state.dnd_serial, Some("text/plain".into()));
    offer.set_actions(wl_data_device_manager::DndAction::Copy, wl_data_device_manager::DndAction::Copy);
    h.roundtrip(&mut [&mut b, &mut a]);
    // Smithay 0.7 tells the source the chosen action, not the accepted type (no `target` event).
    assert!(a.state.source_events.iter().any(|e| e == "action 1"), "copy chosen: {:?}", a.state.source_events);

    // Released over B: dropped there; B reads the data and finishes.
    h.comp.pointer_button(BTN_LEFT, false, 5);
    h.deliver(&mut [&mut a, &mut b]);
    assert!(b.state.dnd_events.iter().any(|e| e == "drop"));
    assert!(h.take().iter().any(|e| matches!(e, Event::DragEnded { target: Some(t), validated: true } if *t == idb)));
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
    let src = a.state.g.ddm.as_ref().expect("ddm").create_data_source(&a.qh, ());
    src.offer("text/uri-list".into());
    src.set_actions(wl_data_device_manager::DndAction::Copy);
    dda.start_drag(Some(&src), &sa, None, press);
    h.roundtrip(&mut [&mut a]);
    // Over the native canvas (no program surface), then released.
    h.comp.pointer_motion(None, 3);
    h.comp.pointer_button(BTN_LEFT, false, 4);
    h.deliver(&mut [&mut a]);
    assert!(a.state.source_events.iter().any(|e| e == "cancelled"));
    assert!(h.take().iter().any(|e| matches!(e, Event::DragEnded { target: None, validated: false })));
}

#[test]
fn primary_selection_round_trips() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_ka, _kb) = (a.keyboard(), b.keyboard());
    let seat_a = a.state.g.seat.clone().expect("seat");
    let seat_b = b.state.g.seat.clone().expect("seat");
    let pda = a.state.g.primary.as_ref().expect("primary manager").get_device(&seat_a, &a.qh, ());
    let _pdb = b.state.g.primary.as_ref().expect("primary manager").get_device(&seat_b, &b.qh, ());
    let (_sa, ida) = mapped(&mut h, &mut a);
    let (_sb, idb) = mapped(&mut h, &mut b);

    h.comp.set_keyboard_focus(Some(ida));
    let k = h.comp.key(KEY_A, true);
    h.comp.forward_key(&k, 1);
    h.deliver(&mut [&mut a, &mut b]);
    let serial = a.state.keys.last().expect("key").2;
    let src = a.state.g.primary.as_ref().expect("primary manager").create_source(&a.qh, ());
    src.offer("text/plain".into());
    a.state.source_data = b"selected by A".to_vec();
    pda.set_selection(Some(&src), serial);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(h.take().iter().any(|e| matches!(e,
        Event::SelectionChanged { kind: SelectionKind::Primary, mime_types: Some(m) } if m == &vec!["text/plain".to_string()])));

    // B middle-clicks: it holds the keyboard now and pastes A's primary selection.
    h.comp.set_keyboard_focus(Some(idb));
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.primary_selection.clone().expect("primary offer");
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    assert_eq!(read_all(r), b"selected by A");

    // A native selection becomes the primary selection.
    h.comp.set_selection(SelectionKind::Primary, vec!["text/plain".into()]);
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.primary_selection.clone().expect("native primary offer");
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    let fd = h.take().into_iter().find_map(|e| match e {
        Event::SelectionRequested { kind: SelectionKind::Primary, fd, .. } => Some(fd),
        _ => None,
    });
    write_all(fd.expect("primary requested"), b"native words");
    assert_eq!(read_all(r), b"native words");
}
