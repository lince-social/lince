mod common;

use std::os::fd::AsFd;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::wl_surface;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3;

const KEY_A: u32 = 30;
const PURPOSE_NORMAL: u32 = 0;
const PURPOSE_PASSWORD: u32 = 8;

fn im_caps() -> ClientCaps {
    ClientCaps {
        input_method: true,
        ..ClientCaps::none()
    }
}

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

#[test]
fn a_program_field_and_the_input_method() {
    let mut h = Harness::new();
    let mut app = h.client(ClientCaps::none());
    assert!(
        !app.state
            .g
            .names
            .iter()
            .any(|n| n == "zwp_input_method_manager_v2"),
        "privileged"
    );
    let mut imc = h.client(im_caps());
    let _kb = app.keyboard();
    let (_s, id) = mapped(&mut h, &mut app);
    let seat = app.state.g.seat.clone().expect("seat");
    let ti = app
        .state
        .g
        .text_input
        .as_ref()
        .expect("text input manager")
        .get_text_input(&seat, &app.qh, ());
    let im_seat = imc.state.g.seat.clone().expect("seat");
    let im = imc
        .state
        .g
        .input_method
        .as_ref()
        .expect("input method manager")
        .get_input_method(&im_seat, &imc.qh, ());
    h.roundtrip(&mut [&mut app, &mut imc]);

    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut app, &mut imc]);
    assert_eq!(app.state.ti_events, vec!["enter"]);

    ti.enable();
    ti.set_surrounding_text("hello wor".into(), 9, 9);
    ti.set_content_type(
        zwp_text_input_v3::ContentHint::None,
        zwp_text_input_v3::ContentPurpose::Normal,
    );
    ti.set_cursor_rectangle(10, 20, 2, 16);
    ti.commit();
    h.roundtrip(&mut [&mut app, &mut imc]);
    assert_eq!(
        imc.state.im_events,
        vec![
            "activate",
            "surrounding \"hello wor\" 9 9",
            "cause",
            "content 0",
            "done"
        ]
    );
    assert!(h.take().iter().any(|e| matches!(e, Event::TextInputCaret { surface, rect } if *surface == id && *rect == Rect::new(10, 20, 2, 16))));

    im.set_preedit_string("ld".into(), 2, 2);
    im.commit(imc.state.im_dones);
    h.roundtrip(&mut [&mut imc, &mut app]);
    assert_eq!(
        &app.state.ti_events[1..],
        &["preedit Some(\"ld\") 2 2", "done 1"]
    );
    im.delete_surrounding_text(3, 0);
    im.commit_string("world".into());
    im.commit(imc.state.im_dones);
    h.roundtrip(&mut [&mut imc, &mut app]);
    assert_eq!(
        &app.state.ti_events[3..],
        &["delete 3 0", "commit Some(\"world\")", "done 1"]
    );

    im.commit_string("stale".into());
    im.commit(imc.state.im_dones + 7);
    h.roundtrip(&mut [&mut imc, &mut app]);
    assert_eq!(app.state.ti_events.len(), 6);

    let ps = imc.surface();
    let _popup = im.get_input_popup_surface(&ps, &imc.qh, ());
    h.roundtrip(&mut [&mut imc, &mut app]);
    assert_eq!(imc.state.popup_rects, vec![(10, 20, 2, 16)]);
    let events = h.take();
    let psid = newest_surface(&events, imc.id).expect("popup surface");
    assert!(events.iter().any(|e| matches!(e, Event::InputMethodPopupCreated { surface, parent } if *surface == psid && *parent == Some(id))));

    let grab = im.grab_keyboard(&imc.qh, ());
    h.roundtrip(&mut [&mut imc, &mut app]);
    assert!(
        imc.state.grab_keymap.as_ref().is_some_and(|k| k.1 > 0),
        "the grab received the keymap"
    );
    assert!(h.comp.ime_grabs_keys());
    let k = h.comp.key(KEY_A, true);
    h.comp.forward_key(&k, 5);
    h.deliver(&mut [&mut imc, &mut app]);
    assert_eq!(imc.state.grab_keys, vec![(KEY_A, 1)]);
    assert!(app.state.keys.is_empty());

    let vk = imc
        .state
        .g
        .virtual_keyboard
        .as_ref()
        .expect("virtual keyboard")
        .create_virtual_keyboard(&im_seat, &imc.qh, ());
    let (fd, size) = imc.state.grab_keymap.take().expect("keymap");
    vk.keymap(1, fd.as_fd(), size);
    vk.key(6, KEY_A, 1);
    h.roundtrip(&mut [&mut imc, &mut app]);
    assert_eq!(
        app.state
            .keys
            .iter()
            .map(|k| (k.0, k.1))
            .collect::<Vec<_>>(),
        vec![(KEY_A, 1)]
    );

    ti.disable();
    ti.commit();
    h.roundtrip(&mut [&mut app, &mut imc]);
    assert_eq!(
        &imc.state.im_events[imc.state.im_events.len() - 2..],
        &["deactivate", "done"]
    );
    assert!(!h.comp.ime_grabs_keys());
    let k = h.comp.key(KEY_A, false);
    h.comp.forward_key(&k, 7);
    h.deliver(&mut [&mut app, &mut imc]);
    assert_eq!(app.state.keys.last().map(|k| (k.0, k.1)), Some((KEY_A, 0)));
    drop(grab);

    h.comp.set_keyboard_focus(None);
    h.deliver(&mut [&mut app, &mut imc]);
    assert_eq!(
        app.state.ti_events.last().map(String::as_str),
        Some("leave")
    );
}

#[test]
fn virtual_paste_chords_deliver_modifiers_before_v_and_restore_physical_keys() {
    use std::io::Write;

    let mut h = Harness::new();
    let mut app = h.client(ClientCaps::none());
    let mut imc = h.client(im_caps());
    let _kb = app.keyboard();
    let (_s, id) = mapped(&mut h, &mut app);
    h.comp.set_keyboard_focus(Some(id));
    h.comp.set_modifier_masks([0; 4]);
    h.deliver(&mut [&mut app]);
    let seat = imc.state.g.seat.as_ref().unwrap();
    let vk = imc
        .state
        .g
        .virtual_keyboard
        .as_ref()
        .unwrap()
        .create_virtual_keyboard(seat, &imc.qh, ());
    let fd = rustix::fs::memfd_create("keymap", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
    let mut file = std::fs::File::from(fd);
    file.write_all(&app.state.keymap_text).unwrap();
    vk.keymap(1, file.as_fd(), app.state.keymap_size);
    for shift in [false, true] {
        vk.key(1, 29, 1);
        if shift {
            vk.key(2, 42, 1);
        }
        vk.modifiers(4 | u32::from(shift), 0, 0, 0);
        vk.key(3, 47, 1);
        vk.key(4, 47, 0);
        if shift {
            vk.key(5, 42, 0);
        }
        vk.key(6, 29, 0);
        vk.modifiers(0, 0, 0, 0);
    }
    h.roundtrip(&mut [&mut imc, &mut app]);
    let masks: Vec<_> = app
        .state
        .keys
        .iter()
        .zip(&app.state.key_mods)
        .filter_map(|(key, mods)| (key.0 == 47).then_some(mods[0]))
        .collect();
    assert_eq!(masks, [4, 4, 5, 5]);
    assert_eq!(app.state.kb_mods.last(), Some(&[0; 4]));

    h.comp.set_modifier_masks([1, 0, 0, 0]);
    vk.modifiers(4, 0, 0, 0);
    vk.destroy();
    h.roundtrip(&mut [&mut imc, &mut app]);
    h.comp.forward_key_masks(KEY_A, true, 7, [1, 0, 0, 0]);
    h.deliver(&mut [&mut app]);
    assert_eq!(app.state.key_mods.last(), Some(&[1, 0, 0, 0]));
}

#[test]
fn a_native_field_and_the_input_method() {
    let mut h = Harness::new();
    let mut imc = h.client(im_caps());
    let seat = imc.state.g.seat.clone().expect("seat");
    let im = imc
        .state
        .g
        .input_method
        .as_ref()
        .expect("input method")
        .get_input_method(&seat, &imc.qh, ());
    h.roundtrip(&mut [&mut imc]);

    h.comp.set_native_text_field(Some(TextFieldState {
        surrounding: Some(("abc".into(), 3, 3)),
        changed_by_input_method: false,
        hint: 0,
        purpose: PURPOSE_NORMAL,
        cursor_rect: Some(Rect::new(100, 50, 2, 18)),
    }));
    h.deliver(&mut [&mut imc]);
    assert_eq!(
        imc.state.im_events,
        vec![
            "activate",
            "surrounding \"abc\" 3 3",
            "cause",
            "content 0",
            "done"
        ]
    );

    im.set_preedit_string("ü".into(), 2, 2);
    im.commit(imc.state.im_dones);
    im.commit_string("é".into());
    im.commit(imc.state.im_dones);
    h.roundtrip(&mut [&mut imc]);
    let updates: Vec<ImeUpdate> = h
        .take()
        .into_iter()
        .filter_map(|e| match e {
            Event::NativeIme(u) => Some(u),
            _ => None,
        })
        .collect();
    assert_eq!(
        updates,
        vec![
            ImeUpdate {
                preedit: Some(("ü".into(), 2, 2)),
                commit: None,
                delete_surrounding: None
            },
            ImeUpdate {
                preedit: None,
                commit: Some("é".into()),
                delete_surrounding: None
            },
        ]
    );

    let grab = im.grab_keyboard(&imc.qh, ());
    h.roundtrip(&mut [&mut imc]);
    assert!(h.comp.ime_grabs_keys());
    let vk = imc
        .state
        .g
        .virtual_keyboard
        .as_ref()
        .expect("virtual keyboard")
        .create_virtual_keyboard(&seat, &imc.qh, ());
    let (fd, size) = imc.state.grab_keymap.take().expect("keymap");
    vk.keymap(1, fd.as_fd(), size);
    vk.key(1, KEY_A, 1);
    h.roundtrip(&mut [&mut imc]);
    let key = h.take().into_iter().find_map(|e| match e {
        Event::NativeImeKey(k) => Some(k),
        _ => None,
    });
    let key = key.expect("passed-back key");
    assert_eq!(
        (key.code, key.pressed, key.keysym, key.utf8.as_deref()),
        (KEY_A, true, 0x61, Some("a"))
    );
    drop(grab);

    let before = imc.state.im_events.len();
    h.comp.set_native_text_field(Some(TextFieldState {
        surrounding: None,
        changed_by_input_method: false,
        hint: 0,
        purpose: PURPOSE_PASSWORD,
        cursor_rect: None,
    }));
    h.deliver(&mut [&mut imc]);
    let new: Vec<&String> = imc.state.im_events[before..].iter().collect();
    assert!(
        !new.iter().any(|e| e.starts_with("surrounding")),
        "no surrounding text for a secret field: {new:?}"
    );
    assert!(new.iter().any(|e| *e == "content 8"));

    h.comp.set_native_text_field(None);
    h.deliver(&mut [&mut imc]);
    assert_eq!(
        &imc.state.im_events[imc.state.im_events.len() - 2..],
        &["deactivate", "done"]
    );
    assert!(!h.comp.ime_grabs_keys());
}

#[test]
fn a_second_input_method_is_unavailable() {
    let mut h = Harness::new();
    let mut a = h.client(im_caps());
    let mut b = h.client(im_caps());
    let sa = a.state.g.seat.clone().expect("seat");
    let sb = b.state.g.seat.clone().expect("seat");
    let _ia = a
        .state
        .g
        .input_method
        .as_ref()
        .expect("im")
        .get_input_method(&sa, &a.qh, ());
    h.roundtrip(&mut [&mut a, &mut b]);
    let _ib = b
        .state
        .g
        .input_method
        .as_ref()
        .expect("im")
        .get_input_method(&sb, &b.qh, ());
    h.roundtrip(&mut [&mut a, &mut b]);
    assert_eq!(b.state.im_events, vec!["unavailable"]);
    assert!(a.state.im_events.is_empty());
}
