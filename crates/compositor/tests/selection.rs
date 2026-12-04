//! Clipboard round trips: program to program, the compositor's own selection to a program, and a
//! program's selection read by the compositor. Data always travels through pipes the readers own.

mod common;

use std::os::fd::AsFd;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::wl_surface;
use wayland_protocols::xdg::shell::client::xdg_surface;

const KEY_A: u32 = 30;
const TEXT: &str = "text/plain;charset=utf-8";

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
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    let b = c.shm_buffer(100, 100, 0xffff_ffff, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    (surface, xdg, id)
}

/// A key delivered to the focused program; returns its serial as the program saw it.
fn key_serial(h: &mut Harness, c: &mut Client, others: &mut Client) -> u32 {
    let down = h.comp.key(KEY_A, true);
    h.comp.forward_key(&down, 10);
    let up = h.comp.key(KEY_A, false);
    h.comp.forward_key(&up, 11);
    h.deliver(&mut [&mut *c, &mut *others]);
    c.state.keys.iter().rev().nth(1).expect("key press").2
}

fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
    rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe")
}

#[test]
fn clipboard_round_trips() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_ka, _kb) = (a.keyboard(), b.keyboard());
    let (dda, ddb) = (a.data_device(), b.data_device());
    let (_sa, _xa, ida) = mapped_window(&mut h, &mut a);
    let (_sb, _xb, idb) = mapped_window(&mut h, &mut b);

    h.comp.set_keyboard_focus(Some(ida));
    h.deliver(&mut [&mut a, &mut b]);
    let serial = key_serial(&mut h, &mut a, &mut b);
    let src = a
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&a.qh, ());
    src.offer(TEXT.into());
    src.offer("UTF8_STRING".into());
    a.state.source_data = b"hello from A".to_vec();
    dda.set_selection(Some(&src), serial);
    h.roundtrip(&mut [&mut a, &mut b]);
    let changed = h.take().into_iter().find_map(|e| match e {
        Event::SelectionChanged {
            kind: SelectionKind::Clipboard,
            mime_types,
        } => Some(mime_types),
        _ => None,
    });
    assert_eq!(
        changed,
        Some(Some(vec![TEXT.to_string(), "UTF8_STRING".to_string()]))
    );

    h.comp.set_keyboard_focus(Some(idb));
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.selection.clone().expect("selection offer");
    use wayland_client::Proxy;
    assert_eq!(
        b.state.offers.get(&offer.id()),
        Some(&vec![TEXT.to_string(), "UTF8_STRING".to_string()])
    );
    let (r, w) = pipe();
    offer.receive(TEXT.into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    assert_eq!(a.state.source_sends, vec![TEXT.to_string()]);
    assert_eq!(read_all(r), b"hello from A");

    h.comp
        .set_selection(SelectionKind::Clipboard, vec!["text/plain".into()]);
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.selection.clone().expect("native offer");
    assert_eq!(
        b.state.offers.get(&offer.id()),
        Some(&vec!["text/plain".to_string()])
    );
    let (r, w) = pipe();
    offer.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    let req = h.take().into_iter().find_map(|e| match e {
        Event::SelectionRequested {
            kind: SelectionKind::Clipboard,
            mime_type,
            fd,
        } => Some((mime_type, fd)),
        _ => None,
    });
    let (mime, fd) = req.expect("selection requested");
    assert_eq!(mime, "text/plain");
    write_all(fd, b"from a native field");
    assert_eq!(read_all(r), b"from a native field");

    let serial = key_serial(&mut h, &mut b, &mut a);
    let src_b = b
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&b.qh, ());
    src_b.offer(TEXT.into());
    b.state.source_data = "B’s text".as_bytes().to_vec();
    ddb.set_selection(Some(&src_b), serial);
    h.roundtrip(&mut [&mut a, &mut b]);
    let (r, w) = pipe();
    h.comp
        .request_selection(SelectionKind::Clipboard, TEXT.into(), w)
        .expect("selection available");
    h.deliver(&mut [&mut a, &mut b]);
    assert_eq!(read_all(r), "B’s text".as_bytes());
    let (_r, w) = pipe();
    assert_eq!(
        h.comp
            .request_selection(SelectionKind::Clipboard, "image/png".into(), w),
        Err(SelectionError::Unavailable)
    );
}

#[test]
fn an_unfocused_program_cannot_take_the_clipboard() {
    let mut h = Harness::new();
    let mut a = h.client(ClientCaps::none());
    let mut b = h.client(ClientCaps::none());
    let (_ka, _kb) = (a.keyboard(), b.keyboard());
    let dda = a.data_device();
    let _ddb = b.data_device();
    let (_sa, _xa, _ida) = mapped_window(&mut h, &mut a);
    let (_sb, _xb, idb) = mapped_window(&mut h, &mut b);
    h.comp.set_keyboard_focus(Some(idb));
    h.deliver(&mut [&mut a, &mut b]);
    let src = a
        .state
        .g
        .ddm
        .as_ref()
        .expect("ddm")
        .create_data_source(&a.qh, ());
    src.offer(TEXT.into());
    dda.set_selection(Some(&src), 1);
    h.roundtrip(&mut [&mut a, &mut b]);
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::SelectionChanged { .. }))
    );
    assert!(b.state.selection.is_none());
}
