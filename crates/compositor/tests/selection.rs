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

fn clipboard_helper(h: &mut Harness) -> Client {
    h.client(ClientCaps {
        automation: Automation::CLIPBOARD,
        ..ClientCaps::none()
    })
}

#[test]
fn a_background_clipboard_helper_can_read_app_text_and_screenshots_and_restore_a_selection() {
    use wayland_client::Proxy;
    let mut h = Harness::new();
    let mut app = h.client(ClientCaps::all());
    assert!(app.state.g.control.is_none());
    let _keyboard = app.keyboard();
    let device = app.data_device();
    let (_surface, _xdg, id) = mapped_window(&mut h, &mut app);
    let mut helper = clipboard_helper(&mut h);
    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut app, &mut helper]);
    let serial = key_serial(&mut h, &mut app, &mut helper);
    let src = app
        .state
        .g
        .ddm
        .as_ref()
        .unwrap()
        .create_data_source(&app.qh, ());
    src.offer(TEXT.into());
    app.state.source_data = b"earlier text".to_vec();
    device.set_selection(Some(&src), serial);
    h.roundtrip(&mut [&mut app, &mut helper]);

    let manager = helper.state.g.control.clone().unwrap();
    let history = manager.get_data_device(helper.state.g.seat.as_ref().unwrap(), &helper.qh, ());
    h.roundtrip(&mut [&mut app, &mut helper]);
    let text = helper.state.control_selection.clone().unwrap();
    assert_eq!(helper.state.offers[&text.id()], [TEXT]);
    device.set_selection(Some(&src), serial);
    let (r, w) = pipe();
    text.receive(TEXT.into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut helper, &mut app]);
    assert_eq!(
        helper.state.control_selection.as_ref().unwrap().id(),
        text.id()
    );
    assert!(app.state.source_events.is_empty());
    assert_eq!(read_all(r), b"earlier text");

    h.comp
        .set_selection(SelectionKind::Clipboard, vec!["image/png".into()]);
    h.deliver(&mut [&mut app, &mut helper]);
    assert_eq!(app.state.source_events, ["cancelled"]);
    let png = helper.state.control_selection.clone().unwrap();
    assert_eq!(helper.state.offers[&png.id()], ["image/png"]);
    assert_eq!(
        app.state.offers[&app.state.selection.as_ref().unwrap().id()],
        ["image/png"]
    );
    let (r, w) = pipe();
    png.receive("image/png".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut helper]);
    let output = h
        .take()
        .into_iter()
        .find_map(|event| match event {
            Event::SelectionRequested {
                kind: SelectionKind::Clipboard,
                mime_type,
                fd,
            } if mime_type == "image/png" => Some(fd),
            _ => None,
        })
        .unwrap();
    write_all(output, b"\x89PNG\r\n\x1a\n");
    assert_eq!(read_all(r), b"\x89PNG\r\n\x1a\n");

    let restored = manager.create_data_source(&helper.qh, ());
    restored.offer(TEXT.into());
    helper.state.source_data = b"restored".to_vec();
    history.set_selection(Some(&restored));
    h.roundtrip(&mut [&mut app, &mut helper]);
    let (r, w) = pipe();
    app.state
        .selection
        .as_ref()
        .unwrap()
        .receive(TEXT.into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut app, &mut helper]);
    assert_eq!(read_all(r), b"restored");
    let (r, w) = pipe();
    text.receive(TEXT.into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut app, &mut helper]);
    assert!(read_all(r).is_empty());
    restored.destroy();
    h.roundtrip(&mut [&mut app, &mut helper]);
    assert!(app.state.selection.is_none());
}

#[test]
fn background_clipboard_access_stops_at_lock_and_resumes_with_the_current_offer() {
    use wayland_client::Proxy;
    let mut h = Harness::new();
    let mut helper = clipboard_helper(&mut h);
    let mut locker = h.client(ClientCaps::all());
    let manager = helper.state.g.control.clone().unwrap();
    let history = manager.get_data_device(helper.state.g.seat.as_ref().unwrap(), &helper.qh, ());
    h.comp
        .set_selection(SelectionKind::Clipboard, vec![TEXT.into()]);
    h.deliver(&mut [&mut helper]);
    let old = helper.state.control_selection.clone().unwrap();
    let lock = locker
        .state
        .g
        .lock_manager
        .as_ref()
        .unwrap()
        .lock(&locker.qh, ());
    h.roundtrip(&mut [&mut locker]);
    assert!(h.comp.is_locked());
    let (r, w) = pipe();
    old.receive(TEXT.into(), w.as_fd());
    drop(w);
    history.set_selection(None);
    h.roundtrip(&mut [&mut helper]);
    assert!(!h.take().iter().any(|e| matches!(
        e,
        Event::SelectionChanged { .. } | Event::SelectionRequested { .. }
    )));
    assert!(read_all(r).is_empty());
    h.comp.confirm_lock();
    h.comp
        .set_selection(SelectionKind::Clipboard, vec!["image/png".into()]);
    h.deliver(&mut [&mut helper, &mut locker]);
    assert_eq!(
        helper.state.control_selection.as_ref().unwrap().id(),
        old.id()
    );
    lock.unlock_and_destroy();
    h.roundtrip(&mut [&mut locker, &mut helper]);
    let new = helper.state.control_selection.as_ref().unwrap();
    assert_eq!(helper.state.offers[&new.id()], ["image/png"]);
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
    src.offer("SAVE_TARGETS".into());
    dda.set_selection(Some(&src), serial);
    h.roundtrip(&mut [&mut a, &mut b]);
    let mut changes = h.take().into_iter().filter_map(|e| match e {
        Event::SelectionChanged {
            kind: SelectionKind::Clipboard,
            mime_types,
        } => Some(mime_types),
        _ => None,
    });
    assert_eq!(
        changes.next(),
        Some(Some(vec![TEXT.to_string(), "UTF8_STRING".to_string()]))
    );
    assert_eq!(changes.next(), None);
    assert!(a.state.source_events.is_empty());

    h.comp.set_keyboard_focus(Some(idb));
    h.deliver(&mut [&mut a, &mut b]);
    let offer = b.state.selection.clone().expect("selection offer");
    use wayland_client::Proxy;
    assert_eq!(
        b.state.offers[&offer.id()],
        [TEXT, "UTF8_STRING", "SAVE_TARGETS"]
    );
    dda.set_selection(Some(&src), serial);
    let (r, w) = pipe();
    offer.receive(TEXT.into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut b, &mut a]);
    assert_eq!(a.state.source_sends, vec![TEXT.to_string()]);
    assert!(a.state.source_events.is_empty());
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
