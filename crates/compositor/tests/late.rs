//! Objects a program makes after it already has the pointer or the keyboard hear the seat's state
//! at once, as wlroots tells them (DECISIONS V-01 item 5): a late `wl_pointer` its `enter`, a late
//! `wl_keyboard` its `enter` with the Stage's modifier masks, late selection devices the current
//! selections, a late text input its `enter`. Before, a program that made its pointer late heard
//! nothing until the pointer left its surface and came back, and a late keyboard was told
//! modifiers the Stage never gave (Num Lock, Caps Lock and the layout off).

mod common;

use std::os::fd::AsFd;

use common::*;
use lince_compositor::*;
use smithay::input::keyboard::xkb;
use wayland_client::Proxy;
use wayland_client::protocol::wl_surface;

fn mapped(h: &mut Harness, c: &mut Client) -> (wl_surface::WlSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    std::mem::forget(tl);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h.comp.configure_toplevel(id, &ToplevelConfigure::default()).expect("configure");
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

fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
    rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe")
}

#[test]
fn a_pointer_made_late_hears_enter_at_once() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let (s, id) = mapped(&mut h, &mut c);
    // The pointer reaches the window before its program has a `wl_pointer`.
    h.comp.pointer_motion(Some((id, [12.25, 40.5])), 1);
    h.deliver(&mut [&mut c]);
    assert!(c.state.ptr_enter.is_empty());

    // Made now, the pointer hears enter at once, at the pointer's point, then a frame.
    let ptr = c.pointer();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.ptr_enter.len(), 1, "{:?}", c.state.ptr_enter);
    let (surf, x, y, serial) = c.state.ptr_enter[0].clone();
    assert_eq!((surf, x, y), (s.id(), 12.25, 40.5));
    assert_eq!(c.state.ptr_enter_on, vec![ptr.id()]);
    assert_eq!(c.state.ptr_frames, 1);

    // Its serial is the enter's: the program sets its cursor with it.
    h.take();
    ptr.set_cursor(serial, None, 0, 0);
    h.roundtrip(&mut [&mut c]);
    assert!(h.take().iter().any(|e| matches!(e, Event::CursorChanged { image: CursorImage::Hidden, surface: Some(at) } if *at == id)));

    // Motion follows as usual.
    h.comp.pointer_motion(Some((id, [13.0, 41.0])), 2);
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.ptr_motion, vec![(13.0, 41.0)]);

    // A second pointer made late hears its own enter, where the pointer is now; the first hears
    // no second one.
    let second = c.pointer();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.ptr_enter_on, vec![ptr.id(), second.id()]);
    let (_, x, y, again) = c.state.ptr_enter[1].clone();
    assert_eq!((x, y, again), (13.0, 41.0, serial));

    // A program without the pointer hears nothing when it makes one.
    let mut d = h.client(ClientCaps::none());
    let (_sd, _idd) = mapped(&mut h, &mut d);
    let _pd = d.pointer();
    h.roundtrip(&mut [&mut c, &mut d]);
    assert!(d.state.ptr_enter.is_empty());
    assert_eq!(c.state.ptr_enter.len(), 2);
}

/// The Stage's keymap with two layouts, and its Caps Lock and Num Lock masks.
fn keymap_and_locks() -> (String, u32) {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(&ctx, "", "", "us,de", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS).expect("keymap");
    let locks = (1 << keymap.mod_get_index(xkb::MOD_NAME_CAPS)) | (1 << keymap.mod_get_index(xkb::MOD_NAME_NUM));
    (keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1), locks)
}

#[test]
fn a_keyboard_made_late_enters_with_the_stage_masks() {
    let mut h = Harness::new();
    let (keymap, locks) = keymap_and_locks();
    h.comp.set_keymap_string(keymap.clone()).expect("keymap");
    let mut c = h.client(ClientCaps::none());
    let (s, id) = mapped(&mut h, &mut c);
    // The window has the keyboard, Caps Lock and Num Lock are on and the second layout is
    // active, all before the program has a `wl_keyboard` or a text input.
    h.comp.set_keyboard_focus(Some(id));
    h.comp.set_modifier_masks([0, 0, locks, 1]);
    h.deliver(&mut [&mut c]);

    // Made now, the keyboard gets the Stage's keymap, enters the window and is told exactly
    // the Stage's masks; the text input enters too.
    let _kb = c.keyboard();
    let seat = c.state.g.seat.clone().expect("seat");
    let _ti = c.state.g.text_input.as_ref().expect("text input manager").get_text_input(&seat, &c.qh, ());
    h.roundtrip(&mut [&mut c]);
    assert_eq!(String::from_utf8_lossy(&c.state.keymap_text).trim_end_matches('\0'), keymap);
    assert_eq!(c.state.kb_enter, vec![s.id()]);
    assert_eq!(c.state.kb_mods, vec![[0, 0, locks, 1]]);
    assert_eq!(c.state.ti_events, vec!["enter"]);

    // Masks given later reach both the old keyboard and one made after them.
    h.comp.set_modifier_masks([0, 0, 0, 0]);
    let _kb2 = c.keyboard();
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.kb_mods[1..], [[0u32; 4]; 2]);
    assert_eq!(c.state.kb_enter.len(), 2);
}

#[test]
fn selection_devices_made_late_get_the_current_selections() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let mut d = h.client(ClientCaps::none());
    let (_s, id) = mapped(&mut h, &mut c);
    let (_sd, _idd) = mapped(&mut h, &mut d);
    h.comp.set_keyboard_focus(Some(id));
    // A native field's selection is the primary selection, and native text the clipboard.
    h.comp.set_selection(SelectionKind::Primary, vec!["text/plain".into()]);
    h.comp.set_selection(SelectionKind::Clipboard, vec!["text/plain;charset=utf-8".into()]);
    h.deliver(&mut [&mut c, &mut d]);

    // The program with the keyboard makes its devices now: both selections arrive at once.
    let seat = c.state.g.seat.clone().expect("seat");
    let _pd = c.state.g.primary.as_ref().expect("primary manager").get_device(&seat, &c.qh, ());
    let _dd = c.data_device();
    // Another program's devices get nothing: it does not have the keyboard.
    let seat_d = d.state.g.seat.clone().expect("seat");
    let _pdd = d.state.g.primary.as_ref().expect("primary manager").get_device(&seat_d, &d.qh, ());
    let _ddd = d.data_device();
    h.roundtrip(&mut [&mut c, &mut d]);
    let primary = c.state.primary_selection.clone().expect("the primary selection, at once");
    assert_eq!(c.state.primary_offers.get(&primary.id()), Some(&vec!["text/plain".to_string()]));
    let clipboard = c.state.selection.clone().expect("the clipboard, at once");
    assert_eq!(c.state.offers.get(&clipboard.id()), Some(&vec!["text/plain;charset=utf-8".to_string()]));
    assert!(d.state.primary_selection.is_none() && d.state.selection.is_none());

    // The late offer reads: a middle click pastes the native selection.
    h.take();
    let (r, w) = pipe();
    primary.receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut c, &mut d]);
    let fd = h.take().into_iter().find_map(|e| match e {
        Event::SelectionRequested { kind: SelectionKind::Primary, fd, .. } => Some(fd),
        _ => None,
    });
    write_all(fd.expect("primary requested"), b"native words");
    assert_eq!(read_all(r), b"native words");
}
