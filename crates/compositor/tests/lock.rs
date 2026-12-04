//! Session lock (`02d` §9.2, `01b` R2): locked only after the caller confirms; nothing but lock
//! surfaces gets input; a dead locker leaves the session locked and a new one may take over.

mod common;

use common::*;
use lince_compositor::*;

fn locker_caps() -> ClientCaps {
    ClientCaps {
        session_lock: true,
        ..ClientCaps::none()
    }
}

#[test]
fn lock_confirm_input_and_unlock() {
    let mut h = Harness::new();
    let mut app = h.client(ClientCaps::none());
    assert!(
        !app.state
            .g
            .names
            .iter()
            .any(|n| n == "ext_session_lock_manager_v1")
    );
    let _kb = app.keyboard();
    let (s, xdg, _tl) = app.toplevel();
    s.commit();
    h.roundtrip(&mut [&mut app]);
    let app_id = newest_surface(&h.take(), app.id).expect("app surface");
    let serial = h
        .comp
        .configure_toplevel(app_id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut app]);
    xdg.ack_configure(serial.0);
    h.comp.set_keyboard_focus(Some(app_id));
    h.deliver(&mut [&mut app]);
    assert_eq!(app.state.kb_enter.len(), 1);

    let mut locker = h.client(locker_caps());
    let manager = locker.state.g.lock_manager.clone().expect("lock manager");
    let output = locker.state.g.output.clone().expect("output");
    let lock = manager.lock(&locker.qh, ());
    h.roundtrip(&mut [&mut locker, &mut app]);
    assert!(h.take().iter().any(|e| matches!(e, Event::LockRequested)));
    assert!(h.comp.is_locked());
    assert!(
        !locker.state.locked,
        "not locked before the caller has shown locked frames"
    );
    assert_eq!(app.state.kb_leave, 1);

    let ls = locker.surface();
    let _lsurf = lock.get_lock_surface(&ls, &output, &locker.qh, ());
    h.roundtrip(&mut [&mut locker, &mut app]);
    let events = h.take();
    let lock_id = newest_surface(&events, locker.id).expect("lock surface");
    assert!(events.iter().any(|e| matches!(e, Event::LockSurfaceCreated { surface, output } if *surface == lock_id && *output == h.output)));
    assert_eq!(
        locker.state.lock_configures.last().map(|c| (c.1, c.2)),
        Some((1920, 1080))
    );

    h.comp.set_keyboard_focus(Some(app_id));
    assert_eq!(h.comp.keyboard_focus(), None);
    h.comp.set_keyboard_focus(Some(lock_id));
    assert_eq!(h.comp.keyboard_focus(), Some(lock_id));
    let _ptr = app.pointer();
    h.roundtrip(&mut [&mut locker, &mut app]);
    h.comp.pointer_motion(Some((app_id, [1.0, 1.0])), 1);
    h.deliver(&mut [&mut locker, &mut app]);
    assert!(app.state.ptr_enter.is_empty());

    h.comp.confirm_lock();
    h.deliver(&mut [&mut locker, &mut app]);
    assert!(locker.state.locked);

    lock.unlock_and_destroy();
    h.roundtrip(&mut [&mut locker, &mut app]);
    assert!(h.take().iter().any(|e| matches!(e, Event::Unlocked)));
    assert!(!h.comp.is_locked());
    h.comp.set_keyboard_focus(Some(app_id));
    assert_eq!(h.comp.keyboard_focus(), Some(app_id));
}

#[test]
fn a_dead_locker_leaves_the_session_locked() {
    let mut h = Harness::new();
    let mut locker = h.client(locker_caps());
    let manager = locker.state.g.lock_manager.clone().expect("lock manager");
    let _lock = manager.lock(&locker.qh, ());
    h.roundtrip(&mut [&mut locker]);
    h.comp.confirm_lock();
    h.deliver(&mut [&mut locker]);
    assert!(locker.state.locked);

    h.comp.kill_client(locker.id);
    h.pump();
    assert!(
        h.take()
            .iter()
            .any(|e| matches!(e, Event::ClientDisconnected { client } if *client == locker.id))
    );
    assert!(h.comp.is_locked(), "still locked after the locker died");

    let mut second = h.client(locker_caps());
    let manager = second.state.g.lock_manager.clone().expect("lock manager");
    let lock = manager.lock(&second.qh, ());
    h.roundtrip(&mut [&mut second]);
    assert!(second.state.locked);
    lock.unlock_and_destroy();
    h.roundtrip(&mut [&mut second]);
    assert!(!h.comp.is_locked());
}
